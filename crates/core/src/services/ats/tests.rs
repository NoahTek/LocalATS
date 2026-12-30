use super::*;
use crate::db::Database;
use crate::models::{
    EmploymentType, JobStatus, NewCalendarEvent, NewCandidateProfile, NewClient, NewJob,
    NewJobApplication,
};
use crate::seed::seed_sample_data_if_empty;
use crate::services::resume::OcrEngine;

#[test]
fn test_get_overview_data_matches_job_boards() {
    let db = Database::open_in_memory().expect("in-memory db");
    seed_sample_data_if_empty(&db).expect("seed");

    let overview = get_overview_data(&db).expect("overview");
    assert_eq!(overview.jobs.len(), 2);
    assert_eq!(overview.boards.len(), 2);

    for job in &overview.jobs {
        let expected = get_job_board(&db, &job.id).expect("job board");
        let actual = overview.boards.get(&job.id).expect("batched board");
        assert_eq!(actual.stages.len(), expected.stages.len());
        assert_eq!(actual.cards.len(), expected.cards.len());
        for (a, e) in actual.cards.iter().zip(expected.cards.iter()) {
            assert_eq!(a.application_id, e.application_id);
            assert_eq!(a.notes.len(), e.notes.len());
        }
    }
}

#[test]
fn test_update_candidate_resume_text_ownership_and_not_found() {
    let db = Database::open_in_memory().expect("in-memory db");
    seed_sample_data_if_empty(&db).expect("seed");

    let candidates = db.list_candidate_profiles(None).expect("list candidates");
    assert!(candidates.len() >= 2);
    let details = candidates
        .iter()
        .find_map(|c| {
            let d = get_candidate_details(&db, &c.id).expect("get details")?;
            if d.resumes.is_empty() {
                None
            } else {
                Some(d)
            }
        })
        .expect("at least one seeded candidate has a resume");
    let cand_id = &details.profile.id;
    let other_cand_id = &candidates
        .iter()
        .find(|c| c.id != *cand_id)
        .expect("another candidate exists")
        .id;
    let resume_id = &details.resumes[0].id;

    let updated = update_candidate_resume_text(&db, cand_id, resume_id, "Updated resume text")
        .expect("update succeeds");
    let updated_resume = updated
        .resumes
        .iter()
        .find(|r| r.id == *resume_id)
        .expect("resume present");
    assert_eq!(
        updated_resume.raw_text.as_deref(),
        Some("Updated resume text")
    );
    assert_eq!(updated_resume.parse_method, "manual");

    assert!(matches!(
        update_candidate_resume_text(&db, "missing-id", resume_id, "x"),
        Err(AtsError::NotFound(_))
    ));
    assert!(matches!(
        update_candidate_resume_text(&db, other_cand_id, resume_id, "x"),
        Err(AtsError::NotFound(_))
    ));
}

#[test]
fn test_map_db_err_classification() {
    let not_found_row: anyhow::Error = rusqlite::Error::QueryReturnedNoRows.into();
    assert!(matches!(map_db_err(not_found_row), AtsError::NotFound(_)));

    let unique_err: anyhow::Error = rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error {
            code: rusqlite::ErrorCode::ConstraintViolation,
            extended_code: std::num::NonZero::new(2067).expect("non-zero"),
        },
        Some("UNIQUE constraint failed: candidate_profiles.email".to_string()),
    )
    .into();
    assert!(matches!(map_db_err(unique_err), AtsError::Validation(_)));

    let fk_err: anyhow::Error = rusqlite::Error::SqliteFailure(
        rusqlite::ffi::Error {
            code: rusqlite::ErrorCode::ConstraintViolation,
            extended_code: std::num::NonZero::new(787).expect("non-zero"),
        },
        Some("FOREIGN KEY constraint failed".to_string()),
    )
    .into();
    assert!(matches!(map_db_err(fk_err), AtsError::Validation(_)));

    assert!(matches!(
        map_db_err(anyhow::anyhow!("Job 42 not found")),
        AtsError::NotFound(_)
    ));
    assert!(matches!(
        map_db_err(anyhow::anyhow!("Rating must be between 1 and 5")),
        AtsError::Validation(_)
    ));
    assert!(matches!(
        map_db_err(anyhow::anyhow!("Unexpected disk I/O error")),
        AtsError::Internal(_)
    ));
}

#[test]
fn test_patch_client_job_candidate_semantics() {
    let db = Database::open_in_memory().expect("in-memory db");

    let client = create_client(
        &db,
        NewClient {
            name: "Acme Recruiting".into(),
            website: Some("https://acme.example".into()),
            contact_name: Some("Jane".into()),
            contact_email: Some("jane@acme.example".into()),
            contact_phone: Some("555-0100".into()),
            fee_percentage: Some(18.5),
            notes: Some("VIP client".into()),
        },
    )
    .expect("create client");

    // JSON double-option: omitted field preserves, explicit null clears, non-null updates
    let patch_json: PatchClient =
        serde_json::from_str(r#"{"website": null, "fee_percentage": 20.0}"#)
            .expect("deserialize patch");
    let patched_client = patch_client(&db, &client.id, patch_json).expect("patch client");
    assert_eq!(patched_client.name, "Acme Recruiting");
    assert_eq!(patched_client.website, None);
    assert_eq!(patched_client.contact_name.as_deref(), Some("Jane"));
    assert_eq!(patched_client.fee_percentage, Some(20.0));

    // Empty required name -> Validation
    assert!(matches!(
        patch_client(
            &db,
            &client.id,
            PatchClient {
                name: Some("   ".into()),
                ..Default::default()
            }
        ),
        Err(AtsError::Validation(_))
    ));
    assert!(matches!(
        patch_client(&db, "missing-id", PatchClient::default()),
        Err(AtsError::NotFound(_))
    ));

    let job = create_job(
        &db,
        NewJob {
            client_id: client.id.clone(),
            title: "Staff Rust Engineer".into(),
            department: Some("Platform".into()),
            location: Some("Remote".into()),
            employment_type: Some(EmploymentType::FullTime),
            salary_min: Some(120_000.0),
            salary_max: Some(160_000.0),
            currency: Some("USD".into()),
            fee_percentage: Some(20.0),
            save_fee_as_client_default: None,
            status: Some(JobStatus::Open),
            description: Some("Build MCP servers".into()),
            pipeline_stages: None,
            save_as_client_default: None,
        },
    )
    .expect("create job");

    let patched_job = patch_job(
        &db,
        &job.id,
        PatchJob {
            department: Some(None),
            salary_max: Some(Some(175_000.0)),
            status: Some(JobStatus::Closed),
            ..Default::default()
        },
    )
    .expect("patch job");
    assert_eq!(patched_job.title, "Staff Rust Engineer");
    assert_eq!(patched_job.department, None);
    assert_eq!(patched_job.location.as_deref(), Some("Remote"));
    assert_eq!(patched_job.salary_min, Some(120_000.0));
    assert_eq!(patched_job.salary_max, Some(175_000.0));
    assert_eq!(patched_job.currency, "USD");
    assert_eq!(patched_job.status, JobStatus::Closed);

    let cand = create_candidate(
        &db,
        NewCandidateProfile {
            first_name: "Alice".into(),
            last_name: "Wong".into(),
            email: Some("alice@example.com".into()),
            current_title: Some("Backend Engineer".into()),
            tags: Some("rust, sqlite".into()),
            ..Default::default()
        },
    )
    .expect("create candidate");

    let patched_cand = patch_candidate(
        &db,
        &cand.id,
        PatchCandidateProfile {
            current_title: Some(None),
            location: Some(Some("Bengaluru".into())),
            ..Default::default()
        },
    )
    .expect("patch candidate");
    assert_eq!(patched_cand.first_name, "Alice");
    assert_eq!(patched_cand.email.as_deref(), Some("alice@example.com"));
    assert_eq!(patched_cand.current_title, None);
    assert_eq!(patched_cand.location.as_deref(), Some("Bengaluru"));

    // Empty required first_name -> Validation
    assert!(matches!(
        patch_candidate(
            &db,
            &cand.id,
            PatchCandidateProfile {
                first_name: Some("  ".into()),
                ..Default::default()
            }
        ),
        Err(AtsError::Validation(_))
    ));
}

#[test]
fn test_query_talent_pool_paged() {
    let db = Database::open_in_memory().expect("in-memory db");
    for i in 1..=5 {
        create_candidate(
            &db,
            NewCandidateProfile {
                first_name: format!("Candidate{i}"),
                last_name: "Tester".into(),
                email: Some(format!("cand{i}@example.com")),
                tags: Some("rust".into()),
                ..Default::default()
            },
        )
        .expect("create candidate");
    }

    assert!(matches!(
        query_talent_pool_paged(&db, "", None, None, None, 0, 0),
        Err(AtsError::Validation(_))
    ));

    let (page1, more1) = query_talent_pool_paged(&db, "", None, None, None, 2, 0).expect("page 1");
    assert_eq!(page1.len(), 2);
    assert!(more1);

    let (page2, more2) = query_talent_pool_paged(&db, "", None, None, None, 2, 2).expect("page 2");
    assert_eq!(page2.len(), 2);
    assert!(more2);

    let (page3, more3) = query_talent_pool_paged(&db, "", None, None, None, 2, 4).expect("page 3");
    assert_eq!(page3.len(), 1);
    assert!(!more3);

    let mut ids: Vec<String> = page1
        .into_iter()
        .chain(page2)
        .chain(page3)
        .map(|e| e.profile.id)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 5);

    let (fts_page, fts_more) =
        query_talent_pool_paged(&db, "rust", None, None, None, 3, 2).expect("fts page");
    assert_eq!(fts_page.len(), 3);
    assert!(!fts_more);

    let (tag_page, tag_more) =
        query_talent_pool_paged(&db, "", None, None, Some(" RUST "), 3, 0).expect("tag page");
    assert_eq!(tag_page.len(), 3);
    assert!(tag_more);

    let (no_tag_page, _) = query_talent_pool_paged(&db, "", None, None, Some("nonexistent"), 3, 0)
        .expect("empty tag page");
    assert!(no_tag_page.is_empty());
}

#[test]
fn test_stage_ownership_validation_and_ocr_setting() {
    let db = Database::open_in_memory().expect("in-memory db");
    seed_sample_data_if_empty(&db).expect("seed");

    let jobs = list_jobs(&db, None, None).expect("list jobs");
    assert!(jobs.len() >= 2);
    let job_a = &jobs[0];
    let job_b = &jobs[1];

    let stages_a = db.list_stages_for_job(&job_a.id).expect("stages a");
    let stages_b = db.list_stages_for_job(&job_b.id).expect("stages b");
    assert!(!stages_a.is_empty() && !stages_b.is_empty());

    let cand = create_candidate(
        &db,
        NewCandidateProfile {
            first_name: "StageCheck".into(),
            last_name: "Candidate".into(),
            email: Some("stagecheck@example.com".into()),
            ..Default::default()
        },
    )
    .expect("create candidate");

    // Submitting to job A with a stage from job B must fail with Validation
    let bad_submit = submit_candidate_to_job(
        &db,
        NewJobApplication {
            job_id: job_a.id.clone(),
            candidate_profile_id: cand.id.clone(),
            current_stage_id: Some(stages_b[0].id.clone()),
            stage_position: None,
            rating: None,
            status: None,
        },
    );
    assert!(matches!(bad_submit, Err(AtsError::Validation(_))));

    // Valid submit to job A
    let app = submit_candidate_to_job(
        &db,
        NewJobApplication {
            job_id: job_a.id.clone(),
            candidate_profile_id: cand.id.clone(),
            current_stage_id: Some(stages_a[0].id.clone()),
            stage_position: None,
            rating: None,
            status: None,
        },
    )
    .expect("valid submit");

    // Moving application on job A to a stage on job B must fail with Validation
    let bad_move = move_candidate_stage(&db, &app.id, &stages_b[0].id, 0);
    assert!(matches!(bad_move, Err(AtsError::Validation(_))));

    // Missing job board returns error
    assert!(get_job_board(&db, "missing-job").is_err());

    // OCR engine strict validation
    assert!(matches!(
        set_ocr_engine(&db, "unknown-engine"),
        Err(AtsError::Validation(_))
    ));
    assert_eq!(
        set_ocr_engine(&db, "tesseract").expect("set tesseract"),
        OcrEngine::Tesseract
    );
    assert_eq!(get_ocr_engine(&db), OcrEngine::Tesseract);
}

#[test]
fn test_patch_note_helpers_and_empty_search_limit() {
    let db = Database::open_in_memory().expect("in-memory db");
    seed_sample_data_if_empty(&db).expect("seed");

    // Empty search respects limit
    let limited = search_candidates(&db, "", Some(2)).expect("limited search");
    assert_eq!(limited.len(), 2);

    let clients = list_clients(&db, None).expect("clients");
    let jobs = list_jobs(&db, None, None).expect("jobs");
    let cands = db.list_candidate_profiles(None).expect("candidates");
    let details = cands
        .iter()
        .find_map(|c| {
            let d = get_candidate_details(&db, &c.id).expect("details")?;
            if d.submissions.is_empty() {
                None
            } else {
                Some(d)
            }
        })
        .expect("at least one seeded candidate has a submission");
    let cand_id = &details.profile.id;
    let app_id = &details.submissions[0].application_id;

    // Candidate note partial update
    let cn = add_note(&db, cand_id, Some(app_id), "Initial note", true).expect("add note");
    let cn_pin_kept =
        patch_note(&db, &cn.id, Some("Updated text"), None, None).expect("patch content");
    assert_eq!(cn_pin_kept.content, "Updated text");
    assert_eq!(
        cn_pin_kept.job_application_id.as_deref(),
        Some(app_id.as_str())
    );
    assert!(cn_pin_kept.pinned);

    let cn_cleared = patch_note(&db, &cn.id, None, Some(None), Some(false)).expect("clear app_id");
    assert_eq!(cn_cleared.content, "Updated text");
    assert_eq!(cn_cleared.job_application_id, None);
    assert!(!cn_cleared.pinned);

    assert!(matches!(
        patch_note(&db, &cn.id, Some("   "), None, None),
        Err(AtsError::Validation(_))
    ));
    assert!(matches!(
        patch_note(&db, "missing-note", None, None, Some(true)),
        Err(AtsError::NotFound(_))
    ));

    // Client note partial update
    let cln = add_client_note(&db, &clients[0].id, "Client note", true).expect("add client note");
    let cln_patched =
        patch_client_note(&db, &cln.id, Some("Client note 2"), None).expect("patch client note");
    assert_eq!(cln_patched.content, "Client note 2");
    assert!(cln_patched.pinned);

    // Job note partial update
    let jn = add_job_note(&db, &jobs[0].id, "Job note", true).expect("add job note");
    let jn_patched = patch_job_note(&db, &jn.id, None, Some(false)).expect("patch job note");
    assert_eq!(jn_patched.content, "Job note");
    assert!(!jn_patched.pinned);

    // Event note partial update
    let ev = create_calendar_event(
        &db,
        &NewCalendarEvent {
            title: "Sync".into(),
            event_type: crate::models::CalendarEventType::Interview,
            status: crate::models::CalendarEventStatus::Scheduled,
            starts_at: Some(chrono::Utc::now()),
            ends_at: None,
            all_day: false,
            location: None,
            description: None,
            candidate_profile_id: None,
            job_id: None,
            job_application_id: None,
            client_id: None,
        },
    )
    .expect("create event");
    let en = add_event_note(&db, &ev.id, "Event note", true).expect("add event note");
    let en_patched =
        patch_event_note(&db, &en.id, Some("Event note 2"), None).expect("patch event note");
    assert_eq!(en_patched.content, "Event note 2");
    assert!(en_patched.pinned);
}

#[test]
fn test_seed_skips_when_only_clients_exist() {
    let db = Database::open_in_memory().expect("in-memory db");
    create_client(
        &db,
        NewClient {
            name: "Existing Client".into(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        },
    )
    .expect("create client");

    seed_sample_data_if_empty(&db).expect("seed");
    assert_eq!(list_clients(&db, None).expect("clients").len(), 1);
    assert!(list_jobs(&db, None, None).expect("jobs").is_empty());
}
