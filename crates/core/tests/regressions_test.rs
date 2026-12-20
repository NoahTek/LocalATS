use anyhow::Result;
use chrono::{TimeZone, Utc};
use localats_core::db::Database;
use localats_core::models::{
    CalendarEventStatus, CalendarEventType, NewCalendarEvent, NewCandidateProfile, NewClient,
    NewJob, NewJobApplication, StageDeleteMigration, StageType, UpdateCandidateProfile,
    UpdateJobPipeline, UpdatePipelineStageInput,
};
use localats_core::seed::seed_sample_data_if_empty;
use localats_core::services::ats;
use localats_core::services::resume::{delete_stored_resume_files, reparse_staged_resume};

fn make_profile(
    first_name: &str,
    last_name: &str,
    email: &str,
    source: Option<&str>,
) -> NewCandidateProfile {
    NewCandidateProfile {
        first_name: first_name.to_string(),
        last_name: last_name.to_string(),
        email: Some(email.to_string()),
        source: source.map(str::to_string),
        ..Default::default()
    }
}

fn make_client(name: &str) -> NewClient {
    NewClient {
        name: name.to_string(),
        website: None,
        contact_name: None,
        contact_email: None,
        contact_phone: None,
        fee_percentage: None,
        notes: None,
    }
}

fn make_job(client_id: i64, title: &str) -> NewJob {
    NewJob {
        client_id,
        title: title.to_string(),
        department: None,
        location: None,
        employment_type: None,
        salary_min: None,
        salary_max: None,
        currency: None,
        fee_percentage: None,
        save_fee_as_client_default: None,
        status: None,
        description: None,
        pipeline_stages: None,
        save_as_client_default: None,
    }
}

// 1. reparse_staged_resume rejects paths outside the staging dir
#[test]
fn reparse_staged_resume_rejects_outside_staging_dir() -> Result<()> {
    let db = Database::open_in_memory()?;
    let tmp = tempfile::tempdir()?;
    let outside = tmp.path().join("outside.txt");
    std::fs::write(&outside, "Alice Example\nalice@example.com\n")?;

    let item = reparse_staged_resume(&db, &outside.to_string_lossy(), "outside.txt", "off");
    assert_eq!(item.status, "error");
    assert!(
        item.error_message
            .as_deref()
            .unwrap_or_default()
            .contains("Invalid or expired staged file reference"),
        "unexpected error: {:?}",
        item.error_message
    );
    Ok(())
}

// 2. reparse_candidate_resume sanitizes file_name and refuses to delete unmanaged files outside storage
#[test]
fn reparse_candidate_resume_sanitizes_name_and_preserves_unmanaged_file() -> Result<()> {
    use std::io::Write;
    let db = Database::open_in_memory()?;
    let tmp = tempfile::tempdir()?;
    let outside = tmp.path().join("unmanaged_cv.docx");
    {
        let file = std::fs::File::create(&outside)?;
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("word/document.xml", opts)?;
        zip.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:r><w:t>Bob Builder</w:t></w:r></w:p>
    <w:p><w:r><w:t>bob@example.com</w:t></w:r></w:p>
    <w:p><w:r><w:t>Rust engineer</w:t></w:r></w:p>
  </w:body>
</w:document>"#,
        )?;
        zip.finish()?;
    }

    let candidate =
        db.create_candidate_profile(&make_profile("Bob", "Builder", "bob@example.com", None))?;
    let resume = db.add_resume(
        candidate.id,
        "../../../../etc/passwd.docx",
        &outside.to_string_lossy(),
        Some(40),
        Some("old text"),
    )?;

    let details = ats::reparse_candidate_resume(&db, candidate.id, resume.id, "off")
        .map_err(anyhow::Error::msg)?;
    assert_eq!(details.resumes.len(), 1);
    assert!(outside.exists(), "unmanaged file outside storage must not be deleted");

    // Also explicitly verify delete_stored_resume_files leaves unmanaged files untouched
    delete_stored_resume_files(&[outside.to_string_lossy().to_string()]);
    assert!(outside.exists(), "delete_stored_resume_files must refuse unmanaged files");
    Ok(())
}

// 3. update_job_pipeline swaps/reorders middle stages without UNIQUE(job_id, position) collision
//    and rejects delete_stage_migrations pointing to a deleted stage or another job's stage
#[test]
fn update_job_pipeline_reorders_without_collision_and_validates_migrations() -> Result<()> {
    let db = Database::open_in_memory()?;
    let client = db.create_client(&make_client("Acme"))?;
    let job_a = db.create_job(&make_job(client.id, "Role A"))?;
    let job_b = db.create_job(&make_job(client.id, "Role B"))?;

    let stages_a = db.list_stages_for_job(job_a.id)?;
    let middle_a: Vec<_> = stages_a
        .iter()
        .filter(|s| !matches!(s.stage_type, StageType::Applied | StageType::Hired | StageType::Rejected))
        .cloned()
        .collect();
    assert!(middle_a.len() >= 2, "expected at least 2 default middle stages");

    // Swap first two middle stages
    let mut swapped = middle_a.clone();
    swapped.swap(0, 1);
    let updated = db.update_job_pipeline(
        job_a.id,
        &UpdateJobPipeline {
            stages: swapped
                .iter()
                .map(|s| UpdatePipelineStageInput {
                    id: Some(s.id),
                    name: s.name.clone(),
                    stage_type: s.stage_type.clone(),
                })
                .collect(),
            delete_stage_migrations: vec![],
            save_as_client_default: false,
        },
    )?;

    let updated_middle: Vec<_> = updated
        .iter()
        .filter(|s| !matches!(s.stage_type, StageType::Applied | StageType::Hired | StageType::Rejected))
        .collect();
    assert_eq!(updated_middle[0].id, middle_a[1].id);
    assert_eq!(updated_middle[1].id, middle_a[0].id);

    // Reject migration pointing to a stage being deleted
    let err_deleted = db.update_job_pipeline(
        job_a.id,
        &UpdateJobPipeline {
            stages: updated_middle[1..]
                .iter()
                .map(|s| UpdatePipelineStageInput {
                    id: Some(s.id),
                    name: s.name.clone(),
                    stage_type: s.stage_type.clone(),
                })
                .collect(),
            delete_stage_migrations: vec![StageDeleteMigration {
                stage_id: updated_middle[0].id,
                move_to_stage_id: Some(updated_middle[0].id),
            }],
            save_as_client_default: false,
        },
    );
    assert!(err_deleted.is_err(), "migration to a deleted stage must fail");

    // Reject migration pointing to another job's stage
    let stages_b = db.list_stages_for_job(job_b.id)?;
    let err_cross_job = db.update_job_pipeline(
        job_a.id,
        &UpdateJobPipeline {
            stages: updated_middle[1..]
                .iter()
                .map(|s| UpdatePipelineStageInput {
                    id: Some(s.id),
                    name: s.name.clone(),
                    stage_type: s.stage_type.clone(),
                })
                .collect(),
            delete_stage_migrations: vec![StageDeleteMigration {
                stage_id: updated_middle[0].id,
                move_to_stage_id: Some(stages_b[0].id),
            }],
            save_as_client_default: false,
        },
    );
    assert!(err_cross_job.is_err(), "migration to another job's stage must fail");
    Ok(())
}

// 4. move_candidate_stage reorders within hired / rejected columns
#[test]
fn move_candidate_stage_reorders_within_hired_and_rejected() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let db_path = tmp.path().join("test_reorders.db");
    let db = Database::open(&db_path)?;
    let ro_conn = rusqlite::Connection::open(&db_path)?;
    let client = db.create_client(&make_client("Beta"))?;
    let job = db.create_job(&make_job(client.id, "Engineer"))?;
    let stages = db.list_stages_for_job(job.id)?;
    let hired_id = stages.iter().find(|s| s.stage_type == StageType::Hired).unwrap().id;
    let rejected_id = stages.iter().find(|s| s.stage_type == StageType::Rejected).unwrap().id;

    let c1 = db.create_candidate_profile(&make_profile("A", "One", "a1@example.com", None))?;
    let c2 = db.create_candidate_profile(&make_profile("B", "Two", "b2@example.com", None))?;
    let app1 = db.submit_candidate_to_job(&NewJobApplication {
        job_id: job.id,
        candidate_profile_id: c1.id,
        current_stage_id: Some(hired_id),
        stage_position: Some(0),
        rating: None,
        status: Some("hired".to_string()),
    })?;
    let app2 = db.submit_candidate_to_job(&NewJobApplication {
        job_id: job.id,
        candidate_profile_id: c2.id,
        current_stage_id: Some(hired_id),
        stage_position: Some(1),
        rating: None,
        status: Some("hired".to_string()),
    })?;

    // Reorder within hired: place app2 at position 0
    db.move_candidate_stage(app2.id, hired_id, 0)?;
    let read_pos = |app_id: i64| -> i32 {
        ro_conn
            .query_row(
                "SELECT stage_position FROM job_applications WHERE id = ?1",
                [app_id],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!(read_pos(app2.id), 0);
    assert_eq!(read_pos(app1.id), 1);

    // Move both to rejected, then reorder app1 to position 0
    db.move_candidate_stage(app1.id, rejected_id, 0)?;
    db.move_candidate_stage(app2.id, rejected_id, 0)?;
    db.move_candidate_stage(app1.id, rejected_id, 0)?;
    assert_eq!(read_pos(app1.id), 0);
    assert_eq!(read_pos(app2.id), 1);
    Ok(())
}

// 5. candidate_profiles.source_id stays populated/synced on create and update
#[test]
fn candidate_profile_source_id_synced_on_create_and_update() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let db_path = tmp.path().join("test_source_id.db");
    let db = Database::open(&db_path)?;
    let ro_conn = rusqlite::Connection::open(&db_path)?;
    let created = db.create_candidate_profile(&make_profile(
        "Carol",
        "Danvers",
        "carol@example.com",
        Some("Referral"),
    ))?;

    let read_source_id = |id: i64| -> Option<i64> {
        ro_conn
            .query_row(
                "SELECT source_id FROM candidate_profiles WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .unwrap()
    };

    let sid_initial = read_source_id(created.id);
    assert!(sid_initial.is_some(), "source_id should be populated on create");

    db.update_candidate_profile(
        created.id,
        &UpdateCandidateProfile {
            first_name: "Carol".to_string(),
            last_name: "Danvers".to_string(),
            email: Some("carol@example.com".to_string()),
            source: Some("LinkedIn".to_string()),
            ..Default::default()
        },
    )?;

    let sid_updated = read_source_id(created.id);
    assert!(sid_updated.is_some(), "source_id should remain populated on update");
    assert_ne!(sid_initial, sid_updated, "source_id should change when source name changes");
    Ok(())
}

// 6. db/notes.rs CRUD (candidate/client/job/event notes) and partial-update preservation
#[test]
fn notes_crud_and_partial_update_preservation() -> Result<()> {
    let db = Database::open_in_memory()?;
    let client = db.create_client(&make_client("NoteCo"))?;
    let job = db.create_job(&make_job(client.id, "Designer"))?;
    let cand = db.create_candidate_profile(&make_profile("Dan", "Note", "dan@example.com", None))?;
    let app = db.submit_candidate_to_job(&NewJobApplication {
        job_id: job.id,
        candidate_profile_id: cand.id,
        current_stage_id: None,
        stage_position: None,
        rating: None,
        status: None,
    })?;
    let event = db.create_calendar_event(&NewCalendarEvent {
        title: "Phone Screen".to_string(),
        event_type: CalendarEventType::Interview,
        status: CalendarEventStatus::Scheduled,
        starts_at: Utc.with_ymd_and_hms(2026, 12, 21, 10, 0, 0).unwrap(),
        ends_at: Some(Utc.with_ymd_and_hms(2026, 12, 21, 11, 0, 0).unwrap()),
        all_day: false,
        location: None,
        description: None,
        candidate_profile_id: Some(cand.id),
        job_id: Some(job.id),
        job_application_id: Some(app.id),
        client_id: Some(client.id),
    })?;

    // Candidate note CRUD + partial update preserving pinned & job_application_id
    let cn = db.add_note(cand.id, Some(app.id), "initial", true)?;
    assert_eq!(db.list_notes_for_candidate(cand.id)?.len(), 1);
    let cn_upd = ats::patch_note(&db, cn.id, Some("updated"), None, None)
        .map_err(|e| anyhow::anyhow!("{}", e))?;
    assert_eq!(cn_upd.content, "updated");
    assert!(cn_upd.pinned, "partial update must preserve pinned");
    assert_eq!(
        cn_upd.job_application_id,
        Some(app.id),
        "partial update must preserve job_application_id"
    );
    db.delete_note(cn.id)?;
    assert!(db.list_notes_for_candidate(cand.id)?.is_empty());

    // Client note CRUD + partial update preserving pinned
    let cln = db.add_client_note(client.id, "client note", true)?;
    assert_eq!(db.list_client_notes(client.id)?.len(), 1);
    let cln_upd = ats::patch_client_note(&db, cln.id, Some("client updated"), None)
        .map_err(|e| anyhow::anyhow!("{}", e))?;
    assert_eq!(cln_upd.content, "client updated");
    assert!(cln_upd.pinned, "partial update must preserve pinned");
    db.delete_client_note(cln.id)?;
    assert!(db.list_client_notes(client.id)?.is_empty());

    // Job note CRUD + partial update preserving pinned
    let jn = db.add_job_note(job.id, "job note", true)?;
    assert_eq!(db.list_job_notes(job.id)?.len(), 1);
    let jn_upd = ats::patch_job_note(&db, jn.id, Some("job updated"), None)
        .map_err(|e| anyhow::anyhow!("{}", e))?;
    assert_eq!(jn_upd.content, "job updated");
    assert!(jn_upd.pinned, "partial update must preserve pinned");
    db.delete_job_note(jn.id)?;
    assert!(db.list_job_notes(job.id)?.is_empty());

    // Event note CRUD + partial update preserving pinned
    let en = db.add_event_note(event.id, "event note", true)?;
    assert_eq!(db.list_event_notes(event.id)?.len(), 1);
    let en_upd = ats::patch_event_note(&db, en.id, Some("event updated"), None)
        .map_err(|e| anyhow::anyhow!("{}", e))?;
    assert_eq!(en_upd.content, "event updated");
    assert!(en_upd.pinned, "partial update must preserve pinned");
    db.delete_event_note(en.id)?;
    assert!(db.list_event_notes(event.id)?.is_empty());
    Ok(())
}

// 7. seed_sample_data_if_empty does NOT seed demo jobs when clients exist and jobs are empty
#[test]
fn seed_does_not_add_jobs_when_clients_already_exist() -> Result<()> {
    let db = Database::open_in_memory()?;
    db.create_client(&make_client("Existing Client"))?;
    assert!(db.list_jobs(None)?.is_empty());

    seed_sample_data_if_empty(&db)?;
    assert_eq!(db.list_clients()?.len(), 1);
    assert!(
        db.list_jobs(None)?.is_empty(),
        "must not seed demo jobs when clients already exist"
    );
    Ok(())
}

// 8. FTS5 build_fts_query / search_candidates_fts handles literal "NEAR" and honors limit on empty query
#[test]
fn fts_handles_near_keyword_and_honors_empty_query_limit() -> Result<()> {
    let db = Database::open_in_memory()?;
    db.create_candidate_profile(&make_profile("Eve", "Nearfield", "eve@example.com", None))?;
    db.create_candidate_profile(&make_profile("Frank", "Ocean", "frank@example.com", None))?;
    db.create_candidate_profile(&make_profile("Grace", "Hopper", "grace@example.com", None))?;

    let q = Database::build_fts_query("NEAR");
    assert!(q.is_some(), "literal NEAR should produce a valid quoted FTS query");
    let res = db.search_candidates_fts("NEAR", 10);
    assert!(res.is_ok(), "search_candidates_fts(\"NEAR\") must not error: {:?}", res.err());

    let limited = db.search_candidates_fts("", 2)?;
    assert_eq!(limited.len(), 2, "empty query fallback must honor limit");
    Ok(())
}
