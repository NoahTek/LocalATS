use std::path::Path;

use localats_core::db::Database;
use localats_core::models::{
    CalendarEventFilter, CalendarEventItem, CandidateNote, CandidatePoolEntry, CandidateProfile,
    Client, ClientNote, EventNote, Job, JobApplication, JobNote, NewCalendarEvent,
    NewCandidateProfile, NewClient, NewJob, NewJobApplication, UpdateCalendarEvent,
    UpdateCandidateProfile, UpdateClient, UpdateJob,
};
use localats_core::services::ats::{
    self, CandidateDetails, IngestBatchResult, JobBoardData, OverviewData,
};
use localats_core::services::resume::{
    self, CommitIngestResult, CommitResumeItem, PreviewIngestResult, ResumePreviewItem,
};
use tauri::State;

fn err_str(err: anyhow::Error) -> String {
    err.to_string()
}

async fn run_db<F, T>(db: State<'_, Database>, f: F) -> Result<T, String>
where
    F: FnOnce(&Database) -> Result<T, String> + Send + 'static,
    T: Send + 'static,
{
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || f(&db))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn list_clients(db: State<'_, Database>) -> Result<Vec<Client>, String> {
    run_db(db, |db| db.list_clients().map_err(err_str)).await
}

#[tauri::command]
pub async fn list_archived_clients(db: State<'_, Database>) -> Result<Vec<Client>, String> {
    run_db(db, |db| db.list_archived_clients().map_err(err_str)).await
}

#[tauri::command]
pub async fn create_client(db: State<'_, Database>, client: NewClient) -> Result<Client, String> {
    run_db(db, move |db| db.create_client(&client).map_err(err_str)).await
}

#[tauri::command]
pub async fn update_client(
    db: State<'_, Database>,
    client_id: i64,
    client: UpdateClient,
) -> Result<Client, String> {
    run_db(db, move |db| ats::update_client(db, client_id, client)).await
}

#[tauri::command]
pub async fn delete_client(db: State<'_, Database>, client_id: i64) -> Result<(), String> {
    run_db(db, move |db| ats::delete_client(db, client_id)).await
}

#[tauri::command]
pub async fn list_jobs(db: State<'_, Database>, client_id: Option<i64>) -> Result<Vec<Job>, String> {
    run_db(db, move |db| db.list_jobs(client_id).map_err(err_str)).await
}

#[tauri::command]
pub async fn create_job(db: State<'_, Database>, job: NewJob) -> Result<Job, String> {
    run_db(db, move |db| db.create_job(&job).map_err(err_str)).await
}

#[tauri::command]
pub async fn update_job(
    db: State<'_, Database>,
    job_id: i64,
    job: UpdateJob,
) -> Result<Job, String> {
    run_db(db, move |db| ats::update_job(db, job_id, job)).await
}

#[tauri::command]
pub async fn delete_job(db: State<'_, Database>, job_id: i64) -> Result<(), String> {
    run_db(db, move |db| ats::delete_job(db, job_id)).await
}

#[tauri::command]
pub async fn get_job_board(db: State<'_, Database>, job_id: i64) -> Result<JobBoardData, String> {
    run_db(db, move |db| ats::get_job_board(db, job_id)).await
}

#[tauri::command]
pub async fn get_overview_data(db: State<'_, Database>) -> Result<OverviewData, String> {
    run_db(db, |db| ats::get_overview_data(db)).await
}

#[tauri::command]
pub async fn update_job_pipeline(
    db: State<'_, Database>,
    job_id: i64,
    payload: localats_core::models::UpdateJobPipeline,
) -> Result<Vec<localats_core::models::PipelineStage>, String> {
    run_db(db, move |db| db.update_job_pipeline(job_id, &payload).map_err(err_str)).await
}

#[tauri::command]
pub async fn move_candidate_stage(
    db: State<'_, Database>,
    application_id: i64,
    target_stage_id: i64,
    new_position: i32,
) -> Result<(), String> {
    run_db(db, move |db| {
        db.move_candidate_stage(application_id, target_stage_id, new_position)
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn submit_candidate_to_job(
    db: State<'_, Database>,
    application: NewJobApplication,
) -> Result<JobApplication, String> {
    run_db(db, move |db| db.submit_candidate_to_job(&application).map_err(err_str)).await
}

#[tauri::command]
pub async fn list_candidates(
    db: State<'_, Database>,
    source_filter: Option<String>,
) -> Result<Vec<CandidateProfile>, String> {
    run_db(db, move |db| {
        db.list_candidate_profiles(source_filter.as_deref())
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn search_candidates(
    db: State<'_, Database>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<CandidateProfile>, String> {
    run_db(db, move |db| ats::search_candidates(db, &query, limit)).await
}

#[tauri::command]
pub async fn query_talent_pool(
    db: State<'_, Database>,
    query: String,
    source_filter: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<CandidatePoolEntry>, String> {
    run_db(db, move |db| {
        db.query_talent_pool(&query, source_filter.as_deref(), limit.unwrap_or(200))
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn create_candidate(
    db: State<'_, Database>,
    profile: NewCandidateProfile,
) -> Result<CandidateProfile, String> {
    run_db(db, move |db| db.create_candidate_profile(&profile).map_err(err_str)).await
}

#[tauri::command]
pub async fn update_candidate(
    db: State<'_, Database>,
    candidate_id: i64,
    profile: UpdateCandidateProfile,
) -> Result<CandidateProfile, String> {
    run_db(db, move |db| ats::update_candidate(db, candidate_id, profile)).await
}

#[tauri::command]
pub async fn delete_candidate(db: State<'_, Database>, candidate_id: i64) -> Result<(), String> {
    run_db(db, move |db| ats::delete_candidate(db, candidate_id)).await
}

#[tauri::command]
pub async fn retag_all_candidates(db: State<'_, Database>) -> Result<usize, String> {
    run_db(db, |db| db.retag_all_candidates().map_err(err_str)).await
}

#[tauri::command]
pub async fn update_application_rating(
    db: State<'_, Database>,
    application_id: i64,
    rating: Option<i32>,
) -> Result<(), String> {
    run_db(db, move |db| {
        db.update_application_rating(application_id, rating)
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn update_application_status(
    db: State<'_, Database>,
    application_id: i64,
    status: String,
) -> Result<(), String> {
    run_db(db, move |db| {
        db.update_application_status(application_id, &status)
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn delete_job_application(
    db: State<'_, Database>,
    application_id: i64,
) -> Result<(), String> {
    run_db(db, move |db| ats::delete_job_application(db, application_id)).await
}

#[tauri::command]
pub async fn delete_candidate_resume(
    db: State<'_, Database>,
    resume_id: i64,
) -> Result<(), String> {
    run_db(db, move |db| ats::delete_candidate_resume(db, resume_id)).await
}

#[tauri::command]
pub async fn save_text_file(path: String, contents: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || std::fs::write(&path, contents).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn list_sources(
    db: State<'_, Database>,
) -> Result<Vec<localats_core::models::CandidateSource>, String> {
    run_db(db, |db| db.list_candidate_sources().map_err(err_str)).await
}

#[tauri::command]
pub async fn create_source(
    db: State<'_, Database>,
    label: String,
) -> Result<localats_core::models::CandidateSource, String> {
    run_db(db, move |db| db.create_candidate_source(&label).map_err(err_str)).await
}

#[tauri::command]
pub async fn update_source(
    db: State<'_, Database>,
    source_id: i64,
    label: String,
) -> Result<localats_core::models::CandidateSource, String> {
    run_db(db, move |db| db.update_candidate_source(source_id, &label).map_err(err_str)).await
}

#[tauri::command]
pub async fn delete_source(db: State<'_, Database>, source_id: i64) -> Result<(), String> {
    run_db(db, move |db| db.delete_candidate_source(source_id).map_err(err_str)).await
}

#[tauri::command]
pub async fn list_tags(
    db: State<'_, Database>,
) -> Result<Vec<localats_core::models::TagRecord>, String> {
    run_db(db, |db| db.list_tags().map_err(err_str)).await
}

#[tauri::command]
pub async fn create_tag(
    db: State<'_, Database>,
    name: String,
) -> Result<localats_core::models::TagRecord, String> {
    run_db(db, move |db| db.create_tag(&name).map_err(err_str)).await
}

#[tauri::command]
pub async fn update_tag(
    db: State<'_, Database>,
    tag_id: i64,
    name: String,
) -> Result<localats_core::models::TagRecord, String> {
    run_db(db, move |db| db.update_tag(tag_id, &name).map_err(err_str)).await
}

#[tauri::command]
pub async fn delete_tag(db: State<'_, Database>, tag_id: i64) -> Result<(), String> {
    run_db(db, move |db| db.delete_tag(tag_id).map_err(err_str)).await
}

#[tauri::command]
pub async fn get_candidate_details(
    db: State<'_, Database>,
    candidate_id: i64,
) -> Result<Option<CandidateDetails>, String> {
    run_db(db, move |db| ats::get_candidate_details(db, candidate_id)).await
}

#[tauri::command]
pub async fn add_note(
    db: State<'_, Database>,
    candidate_id: i64,
    job_application_id: Option<i64>,
    content: String,
    pinned: Option<bool>,
) -> Result<CandidateNote, String> {
    run_db(db, move |db| {
        ats::add_note(
            db,
            candidate_id,
            job_application_id,
            &content,
            pinned.unwrap_or(false),
        )
    })
    .await
}

#[tauri::command]
pub async fn update_note(
    db: State<'_, Database>,
    note_id: i64,
    content: String,
    job_application_id: Option<i64>,
    pinned: Option<bool>,
) -> Result<CandidateNote, String> {
    run_db(db, move |db| {
        ats::update_note(
            db,
            note_id,
            &content,
            job_application_id,
            pinned.unwrap_or(false),
        )
    })
    .await
}

#[tauri::command]
pub async fn delete_note(db: State<'_, Database>, note_id: i64) -> Result<(), String> {
    run_db(db, move |db| db.delete_note(note_id).map_err(err_str)).await
}

#[tauri::command]
pub async fn list_client_notes(
    db: State<'_, Database>,
    client_id: i64,
) -> Result<Vec<ClientNote>, String> {
    run_db(db, move |db| db.list_client_notes(client_id).map_err(err_str)).await
}

#[tauri::command]
pub async fn add_client_note(
    db: State<'_, Database>,
    client_id: i64,
    content: String,
    pinned: Option<bool>,
) -> Result<ClientNote, String> {
    run_db(db, move |db| ats::add_client_note(db, client_id, &content, pinned.unwrap_or(false))).await
}

#[tauri::command]
pub async fn update_client_note(
    db: State<'_, Database>,
    note_id: i64,
    content: String,
    pinned: Option<bool>,
) -> Result<ClientNote, String> {
    run_db(db, move |db| ats::update_client_note(db, note_id, &content, pinned.unwrap_or(false))).await
}

#[tauri::command]
pub async fn delete_client_note(db: State<'_, Database>, note_id: i64) -> Result<(), String> {
    run_db(db, move |db| db.delete_client_note(note_id).map_err(err_str)).await
}

#[tauri::command]
pub async fn list_job_notes(db: State<'_, Database>, job_id: i64) -> Result<Vec<JobNote>, String> {
    run_db(db, move |db| db.list_job_notes(job_id).map_err(err_str)).await
}

#[tauri::command]
pub async fn add_job_note(
    db: State<'_, Database>,
    job_id: i64,
    content: String,
    pinned: Option<bool>,
) -> Result<JobNote, String> {
    run_db(db, move |db| ats::add_job_note(db, job_id, &content, pinned.unwrap_or(false))).await
}

#[tauri::command]
pub async fn update_job_note(
    db: State<'_, Database>,
    note_id: i64,
    content: String,
    pinned: Option<bool>,
) -> Result<JobNote, String> {
    run_db(db, move |db| ats::update_job_note(db, note_id, &content, pinned.unwrap_or(false))).await
}

#[tauri::command]
pub async fn delete_job_note(db: State<'_, Database>, note_id: i64) -> Result<(), String> {
    run_db(db, move |db| db.delete_job_note(note_id).map_err(err_str)).await
}

#[tauri::command]
pub async fn ingest_resumes(
    db: State<'_, Database>,
    paths: Vec<String>,
) -> Result<IngestBatchResult, String> {
    run_db(db, move |db| Ok(ats::ingest_resumes(db, &paths))).await
}

#[tauri::command]
pub async fn preview_ingest_resumes(
    db: State<'_, Database>,
    paths: Vec<String>,
) -> Result<PreviewIngestResult, String> {
    run_db(db, move |db| Ok(resume::preview_resume_files(db, &paths))).await
}

#[tauri::command]
pub async fn reparse_staged_resume(
    db: State<'_, Database>,
    staged_path: String,
    file_name: String,
    ocr_engine: String,
) -> Result<ResumePreviewItem, String> {
    run_db(db, move |db| {
        Ok(resume::reparse_staged_resume(
            db,
            &staged_path,
            &file_name,
            &ocr_engine,
        ))
    })
    .await
}

#[tauri::command]
pub async fn reparse_candidate_resume(
    db: State<'_, Database>,
    candidate_id: i64,
    resume_id: i64,
    ocr_engine: String,
) -> Result<CandidateDetails, String> {
    run_db(db, move |db| {
        resume::reparse_candidate_resume(db, candidate_id, resume_id, &ocr_engine).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn commit_ingest_resumes(
    db: State<'_, Database>,
    items: Vec<CommitResumeItem>,
    source: Option<String>,
    job_id: Option<i64>,
) -> Result<CommitIngestResult, String> {
    run_db(db, move |db| {
        Ok(resume::commit_reviewed_resumes(
            db,
            &items,
            source.as_deref(),
            job_id,
        ))
    })
    .await
}

#[tauri::command]
pub async fn open_resume_external(file_path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        resume::open_resume_in_external_viewer(Path::new(&file_path)).map_err(err_str)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_ocr_engine(db: State<'_, Database>) -> Result<String, String> {
    run_db(db, |db| Ok(resume::resolve_ocr_engine(db).as_str().to_string())).await
}

#[tauri::command]
pub async fn set_ocr_engine(db: State<'_, Database>, engine: String) -> Result<String, String> {
    run_db(db, move |db| {
        let parsed = resume::OcrEngine::from_str_lossy(&engine);
        db.set_setting("ocr_engine", parsed.as_str())
            .map_err(err_str)?;
        Ok(parsed.as_str().to_string())
    })
    .await
}

#[tauri::command]
pub async fn list_calendar_events(
    db: State<'_, Database>,
    filter: Option<CalendarEventFilter>,
) -> Result<Vec<CalendarEventItem>, String> {
    run_db(db, move |db| {
        db.list_calendar_events(&filter.unwrap_or_default())
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn create_calendar_event(
    db: State<'_, Database>,
    event: NewCalendarEvent,
) -> Result<CalendarEventItem, String> {
    run_db(db, move |db| db.create_calendar_event(&event).map_err(err_str)).await
}

#[tauri::command]
pub async fn update_calendar_event(
    db: State<'_, Database>,
    event_id: i64,
    patch: UpdateCalendarEvent,
) -> Result<CalendarEventItem, String> {
    run_db(db, move |db| {
        db.update_calendar_event(event_id, &patch).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn delete_calendar_event(db: State<'_, Database>, event_id: i64) -> Result<(), String> {
    run_db(db, move |db| db.delete_calendar_event(event_id).map_err(err_str)).await
}

#[tauri::command]
pub async fn list_event_notes(
    db: State<'_, Database>,
    event_id: i64,
) -> Result<Vec<EventNote>, String> {
    run_db(db, move |db| db.list_event_notes(event_id).map_err(err_str)).await
}

#[tauri::command]
pub async fn add_event_note(
    db: State<'_, Database>,
    event_id: i64,
    content: String,
    pinned: Option<bool>,
) -> Result<EventNote, String> {
    run_db(db, move |db| {
        db.add_event_note(event_id, &content, pinned.unwrap_or(false)).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn update_event_note(
    db: State<'_, Database>,
    note_id: i64,
    content: String,
    pinned: Option<bool>,
) -> Result<EventNote, String> {
    run_db(db, move |db| {
        db.update_event_note(note_id, &content, pinned.unwrap_or(false)).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn delete_event_note(db: State<'_, Database>, note_id: i64) -> Result<(), String> {
    run_db(db, move |db| db.delete_event_note(note_id).map_err(err_str)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use localats_core::seed::seed_sample_data_if_empty;

    #[test]
    fn test_sanitize_fts_query_handles_special_chars() {
        assert_eq!(
            ats::sanitize_fts_query("  rust, c++ (aws)-2025! "),
            "rust* cplusplus* AND (aws*) AND 2025*"
        );
        assert_eq!(
            ats::sanitize_fts_query("C# .NET Node.js"),
            "csharp* dotnet* Node* Nodejs*"
        );
        assert_eq!(ats::sanitize_fts_query("---   ..."), "");
        assert_eq!(ats::sanitize_fts_query("bulk_sourcing"), "bulk_sourcing*");
    }

    #[test]
    fn test_seed_is_idempotent_and_search_handles_punctuation() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("first seed");
        seed_sample_data_if_empty(&db).expect("second seed");

        assert_eq!(db.list_clients().unwrap().len(), 2);
        assert_eq!(db.list_jobs(None).unwrap().len(), 2);

        let all = ats::search_candidates(&db, "   ", None).unwrap();
        assert_eq!(all.len(), 5);

        let rust_hits = ats::search_candidates(&db, "Rust! (distributed)", Some(10)).unwrap();
        assert!(!rust_hits.is_empty());
        assert_eq!(rust_hits[0].first_name, "Saurabh");
    }

    #[test]
    fn test_notes_details_and_batch_ingest_errors() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let candidates = db.list_candidate_profiles(None).unwrap();
        let cand_id = candidates[0].id;

        assert!(ats::add_note(&db, cand_id, None, "   ", false).is_err());
        let note = ats::add_note(&db, cand_id, None, "  Strong fit  ", false).unwrap();
        assert_eq!(note.content, "Strong fit");

        let details = ats::get_candidate_details(&db, cand_id).unwrap().unwrap();
        assert!(details.notes.iter().any(|n| n.content == "Strong fit"));

        let batch = ats::ingest_resumes(&db, &["/nonexistent/resume.pdf".to_string()]);
        assert!(batch.ingested.is_empty());
        assert_eq!(batch.errors.len(), 1);
    }

    #[test]
    fn test_candidate_profile_notes_rating_and_status_updates() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let candidates = db.list_candidate_profiles(None).unwrap();
        let target = &candidates[0];

        // Update candidate profile and verify FTS reflects new skills/title
        let updated = ats::update_candidate(
            &db,
            target.id,
            UpdateCandidateProfile {
                first_name: target.first_name.clone(),
                last_name: target.last_name.clone(),
                email: target.email.clone(),
                phone: target.phone.clone(),
                linkedin_url: target.linkedin_url.clone(),
                current_company: Some("Updated Co".to_string()),
                current_title: Some("Principal Architect".to_string()),
                source: Some(target.source.clone()),
                tags: Some("Rust, Svelte, Tauri".to_string()),
                notes: Some("Updated summary".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(updated.current_company.as_deref(), Some("Updated Co"));
        let hits = ats::search_candidates(&db, "Tauri", Some(10)).unwrap();
        assert!(hits.iter().any(|c| c.id == target.id));

        // Note edit and delete
        let note = ats::add_note(&db, target.id, None, "Initial note", false).unwrap();
        let edited_note = ats::update_note(&db, note.id, "Edited note", None, false).unwrap();
        assert_eq!(edited_note.content, "Edited note");
        db.delete_note(note.id).unwrap();
        let details = ats::get_candidate_details(&db, target.id).unwrap().unwrap();
        assert!(!details.notes.iter().any(|n| n.id == note.id));

        // Rating and status on submission
        if let Some(sub) = details.submissions.first() {
            db.update_application_rating(sub.application_id, Some(3)).unwrap();
            db.update_application_status(sub.application_id, "rejected").unwrap();
            let refreshed = ats::get_candidate_details(&db, target.id).unwrap().unwrap();
            assert_eq!(refreshed.submissions[0].rating, Some(3));
            assert_eq!(refreshed.submissions[0].status, "rejected");
        }

        // Delete candidate
        ats::delete_candidate(&db, target.id).unwrap();
        assert!(ats::get_candidate_details(&db, target.id).unwrap().is_none());
    }

    #[test]
    fn test_client_and_job_update_and_delete() {
        use localats_core::models::{EmploymentType, JobStatus, UpdateClient, UpdateJob};

        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let clients = db.list_clients().unwrap();
        let client = &clients[0];

        // Blank client name rejected
        assert!(ats::update_client(
            &db,
            client.id,
            UpdateClient {
                name: "   ".to_string(),
                website: None,
                contact_name: None,
                contact_email: None,
                contact_phone: None,
                fee_percentage: None,
                notes: None,
                status: None,
            },
        )
        .is_err());

        let updated_client = ats::update_client(
            &db,
            client.id,
            UpdateClient {
                name: "  Renamed Client  ".to_string(),
                website: Some("https://renamed.example.com".to_string()),
                contact_name: Some("Priya".to_string()),
                contact_email: Some("priya@renamed.example.com".to_string()),
                contact_phone: Some("+91 99999 00000".to_string()),
                fee_percentage: Some(22.5),
                notes: Some("Updated notes".to_string()),
                status: None,
            },
        )
        .unwrap();
        assert_eq!(updated_client.name, "Renamed Client");
        assert_eq!(updated_client.fee_percentage, Some(22.5));

        let jobs = db.list_jobs(Some(client.id)).unwrap();
        let job = &jobs[0];

        // Blank job title rejected
        assert!(ats::update_job(
            &db,
            job.id,
            UpdateJob {
                client_id: None,
                title: "  ".to_string(),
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
            },
        )
        .is_err());

        let updated_job = ats::update_job(
            &db,
            job.id,
            UpdateJob {
                client_id: Some(client.id),
                title: "  Principal Engineer  ".to_string(),
                department: Some("Platform".to_string()),
                location: Some("Remote".to_string()),
                employment_type: Some(EmploymentType::Contract),
                salary_min: Some(4000000.0),
                salary_max: Some(6000000.0),
                currency: Some("USD".to_string()),
                fee_percentage: None,
                save_fee_as_client_default: None,
                status: Some(JobStatus::Draft),
                description: Some("Updated role summary".to_string()),
            },
        )
        .unwrap();
        assert_eq!(updated_job.title, "Principal Engineer");
        assert_eq!(updated_job.employment_type, EmploymentType::Contract);
        assert_eq!(updated_job.status, JobStatus::Draft);
        assert_eq!(updated_job.currency, "USD");

        // Deleting a job removes it and its stages while keeping candidates
        let cand_count_before = db.list_candidate_profiles(None).unwrap().len();
        ats::delete_job(&db, job.id).unwrap();
        assert!(db.get_job(job.id).unwrap().is_none());
        assert!(db.list_stages_for_job(job.id).unwrap().is_empty());

        // Deleting a client cascades remaining jobs while keeping candidates
        ats::delete_client(&db, client.id).unwrap();
        assert!(db.get_client(client.id).unwrap().is_none());
        assert!(db.list_jobs(Some(client.id)).unwrap().is_empty());
        assert_eq!(db.list_candidate_profiles(None).unwrap().len(), cand_count_before);
    }

    #[test]
    fn test_client_and_job_notes_crud_and_cascade() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let client = db.list_clients().unwrap().into_iter().next().unwrap();
        let job = db.list_jobs(Some(client.id)).unwrap().into_iter().next().unwrap();

        assert!(ats::add_client_note(&db, client.id, "   ", false).is_err());
        let c_note = ats::add_client_note(&db, client.id, "  Fee agreed at 18%  ", false).unwrap();
        assert_eq!(c_note.content, "Fee agreed at 18%");
        let c_edited = ats::update_client_note(&db, c_note.id, "Fee updated to 20%", true).unwrap();
        assert_eq!(c_edited.content, "Fee updated to 20%");
        assert!(c_edited.pinned);
        assert_eq!(db.list_client_notes(client.id).unwrap().len(), 1);

        assert!(ats::add_job_note(&db, job.id, "   ", false).is_err());
        let j_note = ats::add_job_note(&db, job.id, "  Prioritize Rust + SQLite  ", false).unwrap();
        assert_eq!(j_note.content, "Prioritize Rust + SQLite");
        let j_edited = ats::update_job_note(&db, j_note.id, "Prioritize distributed systems", true).unwrap();
        assert_eq!(j_edited.content, "Prioritize distributed systems");
        assert!(j_edited.pinned);
        assert_eq!(db.list_job_notes(job.id).unwrap().len(), 1);

        db.delete_job_note(j_note.id).unwrap();
        assert!(db.list_job_notes(job.id).unwrap().is_empty());

        let j_note_2 = ats::add_job_note(&db, job.id, "Cascade check", false).unwrap();
        assert_eq!(db.list_job_notes(job.id).unwrap().len(), 1);
        ats::delete_job(&db, job.id).unwrap();
        assert!(db.list_job_notes(job.id).unwrap().is_empty());
        assert!(db.delete_job_note(j_note_2.id).is_err());

        ats::delete_client(&db, client.id).unwrap();
        assert!(db.list_client_notes(client.id).unwrap().is_empty());
    }
}
