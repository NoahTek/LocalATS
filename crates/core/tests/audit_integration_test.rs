use std::fs;
use std::path::PathBuf;

use anyhow::Result;
use chrono::{Duration, Utc};
use localats_core::db::Database;
use localats_core::models::{
    CalendarEventStatus, CalendarEventType, NewCalendarEvent, NewCandidateProfile, NewClient,
    NewJob,
};
use localats_core::services::ats;
use localats_core::services::job_attachments::{
    attach_job_file_from_path, MAX_JOB_ATTACHMENT_BYTES,
};
use localats_core::services::resume::get_resume_storage_dir;
use uuid::Uuid;

struct CleanupGuard(Vec<PathBuf>);

impl CleanupGuard {
    fn new() -> Self {
        Self(Vec::new())
    }

    fn track(&mut self, path: PathBuf) {
        self.0.push(path);
    }
}

impl Drop for CleanupGuard {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

fn create_test_candidate(db: &Database, email: &str) -> Result<String> {
    let profile = db.create_candidate_profile(&NewCandidateProfile {
        first_name: "Ada".to_string(),
        last_name: "Lovelace".to_string(),
        email: Some(email.to_string()),
        phone: None,
        linkedin_url: None,
        current_company: Some("OldCo".to_string()),
        current_title: Some("Junior Analyst".to_string()),
        location: None,
        highest_education: None,
        educations_json: None,
        total_experience_years: None,
        experiences_json: None,
        additional_links_json: None,
        certifications_json: None,
        languages_json: None,
        source: Some("test".to_string()),
        tags: None,
        notes: None,
    })?;
    Ok(profile.id)
}

fn create_test_client_and_job(
    db: &Database,
    client_name: &str,
    job_title: &str,
) -> Result<(String, String)> {
    let client = db.create_client(&NewClient {
        name: client_name.to_string(),
        website: None,
        contact_name: None,
        contact_email: None,
        contact_phone: None,
        fee_percentage: None,
        notes: None,
    })?;
    let job = db.create_job(&NewJob {
        client_id: client.id.clone(),
        title: job_title.to_string(),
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
    })?;
    Ok((client.id, job.id))
}

#[test]
fn reparse_candidate_resume_happy_path_updates_text_and_profile() -> Result<()> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    use zip::ZipWriter;

    let db = Database::open_in_memory()?;
    let candidate_id = create_test_candidate(&db, "ada.reparse@example.com")?;

    let storage_dir = get_resume_storage_dir()?;
    let file_name = format!("audit_reparse_{}.docx", Uuid::new_v4());
    let file_path = storage_dir.join(&file_name);
    let mut guard = CleanupGuard::new();
    guard.track(file_path.clone());

    let docx_file = fs::File::create(&file_path)?;
    let mut zip = ZipWriter::new(docx_file);
    let opts = SimpleFileOptions::default();

    zip.start_file("[Content_Types].xml", opts)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#,
    )?;

    zip.start_file("_rels/.rels", opts)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#,
    )?;

    zip.start_file("word/document.xml", opts)?;
    zip.write_all(
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:r><w:t>Grace Hopper</w:t></w:r></w:p>
    <w:p><w:r><w:t>grace.hopper@example.com</w:t></w:r></w:p>
    <w:p><w:r><w:t>+1 555 234 5678</w:t></w:r></w:p>
    <w:p><w:r><w:t>San Francisco, CA</w:t></w:r></w:p>
    <w:p><w:r><w:t>Experience</w:t></w:r></w:p>
    <w:p><w:r><w:t>Rear Admiral at US Navy</w:t></w:r></w:p>
    <w:p><w:r><w:t>2020 - Present</w:t></w:r></w:p>
  </w:body>
</w:document>"#,
    )?;
    zip.finish()?;

    let file_size = fs::metadata(&file_path)?.len() as i64;
    let resume = db.add_resume(
        &candidate_id,
        &file_name,
        &file_path.to_string_lossy(),
        Some(file_size),
        Some("stale old text"),
    )?;

    let updated = ats::reparse_candidate_resume(&db, &candidate_id, &resume.id, "off")?;
    let updated_resume = updated
        .resumes
        .iter()
        .find(|r| r.id == resume.id)
        .expect("resume should still exist after reparse");

    let raw_text = updated_resume.raw_text.as_deref().unwrap_or("");
    assert!(raw_text.contains("Grace Hopper"));
    assert!(raw_text.contains("grace.hopper@example.com"));
    assert_eq!(updated_resume.parse_method, "digital");
    assert_eq!(
        updated.profile.email.as_deref(),
        Some("grace.hopper@example.com")
    );
    Ok(())
}

#[test]
fn reparse_candidate_resume_failure_leaves_existing_data_intact() -> Result<()> {
    let db = Database::open_in_memory()?;
    let candidate_id = create_test_candidate(&db, "ada.rollback@example.com")?;

    let storage_dir = get_resume_storage_dir()?;
    let missing_file_name = format!("audit_missing_{}.txt", Uuid::new_v4());
    let missing_path = storage_dir.join(&missing_file_name);
    // Intentionally do not create the file on disk.

    let resume = db.add_resume(
        &candidate_id,
        &missing_file_name,
        &missing_path.to_string_lossy(),
        Some(42),
        Some("original intact text"),
    )?;

    let err = ats::reparse_candidate_resume(&db, &candidate_id, &resume.id, "off");
    assert!(err.is_err(), "reparsing a missing file must fail");

    let after =
        ats::get_candidate_details(&db, &candidate_id)?.expect("candidate should still exist");
    let after_resume = after
        .resumes
        .iter()
        .find(|r| r.id == resume.id)
        .expect("resume should still exist");

    assert_eq!(
        after_resume.raw_text.as_deref(),
        Some("original intact text")
    );
    assert_eq!(after.profile.current_company.as_deref(), Some("OldCo"));
    assert_eq!(
        after.profile.current_title.as_deref(),
        Some("Junior Analyst")
    );
    Ok(())
}

#[test]
fn delete_job_cascades_notes_events_and_attachments() -> Result<()> {
    let db = Database::open_in_memory()?;
    let (client_id, job_id) = create_test_client_and_job(&db, "Acme Corp", "Rust Engineer")?;

    let client_note = db.add_client_note(&client_id, "client stays intact", false)?;
    let job_note = db.add_job_note(&job_id, "job note to delete", false)?;
    let starts_at = Utc::now() + Duration::hours(1);
    let event = db.create_calendar_event(&NewCalendarEvent {
        title: "Tech Screen".to_string(),
        event_type: CalendarEventType::Interview,
        status: CalendarEventStatus::default(),
        starts_at: Some(starts_at),
        ends_at: Some(starts_at + Duration::hours(1)),
        all_day: false,
        location: None,
        description: None,
        candidate_profile_id: None,
        job_id: Some(job_id.clone()),
        job_application_id: None,
        client_id: Some(client_id.clone()),
    })?;
    let event_note = db.add_event_note(&event.id, "event note to delete", false)?;
    let _attachment = db.add_job_attachment(
        &job_id,
        "jd.txt",
        "/managed/jd_delete_job.txt",
        Some(12),
        Some("text/plain; charset=utf-8"),
    )?;

    let returned_paths = db.delete_job(&job_id)?;
    assert_eq!(
        returned_paths,
        vec!["/managed/jd_delete_job.txt".to_string()]
    );
    assert!(db.get_job(&job_id)?.is_none());

    assert!(
        db.list_job_notes(&job_id)?.is_empty(),
        "job note should be deleted"
    );
    assert!(!db
        .list_job_notes(&job_id)?
        .iter()
        .any(|n| n.id == job_note.id));
    assert!(
        db.get_calendar_event(&event.id).is_err(),
        "job calendar event should be deleted"
    );
    assert!(
        !db.list_event_notes(&event.id)?
            .iter()
            .any(|n| n.id == event_note.id),
        "event note should be deleted"
    );
    assert!(
        db.list_job_attachments(&job_id)?.is_empty(),
        "job attachment should be deleted"
    );
    assert!(
        db.list_client_notes(&client_id)?
            .iter()
            .any(|n| n.id == client_note.id),
        "parent client note must remain active"
    );
    Ok(())
}

#[test]
fn delete_client_cascades_notes_jobs_events_and_attachments() -> Result<()> {
    let db = Database::open_in_memory()?;
    let (client_id, job_id) = create_test_client_and_job(&db, "Globex", "Platform Lead")?;

    let client_note = db.add_client_note(&client_id, "client note to delete", false)?;
    let job_note = db.add_job_note(&job_id, "job note to delete", false)?;
    let starts_at = Utc::now() + Duration::hours(2);
    let event = db.create_calendar_event(&NewCalendarEvent {
        title: "Hiring Kickoff".to_string(),
        event_type: CalendarEventType::FollowUp,
        status: CalendarEventStatus::default(),
        starts_at: Some(starts_at),
        ends_at: Some(starts_at + Duration::hours(1)),
        all_day: false,
        location: None,
        description: None,
        candidate_profile_id: None,
        job_id: None,
        job_application_id: None,
        client_id: Some(client_id.clone()),
    })?;
    let event_note = db.add_event_note(&event.id, "client event note to delete", false)?;
    let _attachment = db.add_job_attachment(
        &job_id,
        "spec.txt",
        "/managed/spec_delete_client.txt",
        Some(24),
        Some("text/plain; charset=utf-8"),
    )?;

    let returned_paths = db.delete_client(&client_id)?;
    assert_eq!(
        returned_paths,
        vec!["/managed/spec_delete_client.txt".to_string()]
    );
    assert!(db.get_client(&client_id)?.is_none());
    assert!(db.get_job(&job_id)?.is_none());

    assert!(
        !db.list_client_notes(&client_id)?
            .iter()
            .any(|n| n.id == client_note.id),
        "client note should be deleted"
    );
    assert!(
        !db.list_job_notes(&job_id)?
            .iter()
            .any(|n| n.id == job_note.id),
        "job note should be deleted"
    );
    assert!(
        db.get_calendar_event(&event.id).is_err(),
        "client calendar event should be deleted"
    );
    assert!(
        !db.list_event_notes(&event.id)?
            .iter()
            .any(|n| n.id == event_note.id),
        "event note should be deleted"
    );
    assert!(
        db.list_job_attachments(&job_id)?.is_empty(),
        "job attachment should be deleted"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn attach_job_file_rejects_symlink() -> Result<()> {
    let db = Database::open_in_memory()?;
    let (_client_id, job_id) = create_test_client_and_job(&db, "Initech", "QA Engineer")?;

    let tmp = tempfile::tempdir()?;
    let real_file = tmp.path().join("real_jd.txt");
    fs::write(&real_file, b"legit job description")?;
    let symlink_path = tmp.path().join("link_jd.txt");
    std::os::unix::fs::symlink(&real_file, &symlink_path)?;

    let err =
        attach_job_file_from_path(&db, &job_id, &symlink_path, Some("link_jd.txt")).unwrap_err();
    assert!(
        err.to_string().contains("not a regular file"),
        "expected symlink rejection, got: {err}"
    );
    Ok(())
}

#[test]
fn attach_job_file_rejects_oversized_file_over_25_mib() -> Result<()> {
    let db = Database::open_in_memory()?;
    let (_client_id, job_id) = create_test_client_and_job(&db, "Stark Industries", "Staff Eng")?;

    let tmp = tempfile::tempdir()?;
    let oversized_path = tmp.path().join("oversized.txt");
    let file = fs::File::create(&oversized_path)?;
    file.set_len(MAX_JOB_ATTACHMENT_BYTES as u64 + 1)?;
    drop(file);

    let err = attach_job_file_from_path(&db, &job_id, &oversized_path, Some("oversized.txt"))
        .unwrap_err();
    assert!(
        err.to_string().contains("exceeds maximum allowed size"),
        "expected size-cap rejection, got: {err}"
    );
    Ok(())
}
