use std::path::Path;

use localats_core::db::Database;
use localats_core::models::{
    CandidateNote, CandidatePoolEntry, CandidateProfile, Client, Job, JobApplication,
    NewCandidateProfile, NewClient, NewJob, NewJobApplication, UpdateCandidateProfile,
};
use localats_core::services::ats::{
    self, CandidateDetails, IngestBatchResult, JobBoardData,
};
use localats_core::services::resume::{
    self, CommitIngestResult, CommitResumeItem, PreviewIngestResult,
};
use tauri::State;

fn err_str(err: anyhow::Error) -> String {
    err.to_string()
}

#[tauri::command]
pub fn list_clients(db: State<'_, Database>) -> Result<Vec<Client>, String> {
    db.list_clients().map_err(err_str)
}

#[tauri::command]
pub fn create_client(db: State<'_, Database>, client: NewClient) -> Result<Client, String> {
    db.create_client(&client).map_err(err_str)
}

#[tauri::command]
pub fn list_jobs(db: State<'_, Database>, client_id: Option<i64>) -> Result<Vec<Job>, String> {
    db.list_jobs(client_id).map_err(err_str)
}

#[tauri::command]
pub fn create_job(db: State<'_, Database>, job: NewJob) -> Result<Job, String> {
    db.create_job(&job).map_err(err_str)
}

#[tauri::command]
pub fn get_job_board(db: State<'_, Database>, job_id: i64) -> Result<JobBoardData, String> {
    ats::get_job_board(&db, job_id)
}

#[tauri::command]
pub fn move_candidate_stage(
    db: State<'_, Database>,
    application_id: i64,
    target_stage_id: i64,
    new_position: i32,
) -> Result<(), String> {
    db.move_candidate_stage(application_id, target_stage_id, new_position)
        .map_err(err_str)
}

#[tauri::command]
pub fn submit_candidate_to_job(
    db: State<'_, Database>,
    application: NewJobApplication,
) -> Result<JobApplication, String> {
    db.submit_candidate_to_job(&application).map_err(err_str)
}

#[tauri::command]
pub fn list_candidates(
    db: State<'_, Database>,
    source_filter: Option<String>,
) -> Result<Vec<CandidateProfile>, String> {
    db.list_candidate_profiles(source_filter.as_deref())
        .map_err(err_str)
}

#[tauri::command]
pub fn search_candidates(
    db: State<'_, Database>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<CandidateProfile>, String> {
    ats::search_candidates(&db, &query, limit)
}

#[tauri::command]
pub fn query_talent_pool(
    db: State<'_, Database>,
    query: String,
    source_filter: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<CandidatePoolEntry>, String> {
    db.query_talent_pool(&query, source_filter.as_deref(), limit.unwrap_or(200))
        .map_err(err_str)
}

#[tauri::command]
pub fn create_candidate(
    db: State<'_, Database>,
    profile: NewCandidateProfile,
) -> Result<CandidateProfile, String> {
    db.create_candidate_profile(&profile).map_err(err_str)
}

#[tauri::command]
pub fn update_candidate(
    db: State<'_, Database>,
    candidate_id: i64,
    profile: UpdateCandidateProfile,
) -> Result<CandidateProfile, String> {
    ats::update_candidate(&db, candidate_id, profile)
}

#[tauri::command]
pub fn delete_candidate(db: State<'_, Database>, candidate_id: i64) -> Result<(), String> {
    ats::delete_candidate(&db, candidate_id)
}

#[tauri::command]
pub fn update_application_rating(
    db: State<'_, Database>,
    application_id: i64,
    rating: Option<i32>,
) -> Result<(), String> {
    db.update_application_rating(application_id, rating)
        .map_err(err_str)
}

#[tauri::command]
pub fn update_application_status(
    db: State<'_, Database>,
    application_id: i64,
    status: String,
) -> Result<(), String> {
    db.update_application_status(application_id, &status)
        .map_err(err_str)
}

#[tauri::command]
pub fn get_candidate_details(
    db: State<'_, Database>,
    candidate_id: i64,
) -> Result<Option<CandidateDetails>, String> {
    ats::get_candidate_details(&db, candidate_id)
}

#[tauri::command]
pub fn add_note(
    db: State<'_, Database>,
    candidate_id: i64,
    job_application_id: Option<i64>,
    content: String,
) -> Result<CandidateNote, String> {
    ats::add_note(&db, candidate_id, job_application_id, &content)
}

#[tauri::command]
pub fn update_note(
    db: State<'_, Database>,
    note_id: i64,
    content: String,
) -> Result<CandidateNote, String> {
    ats::update_note(&db, note_id, &content)
}

#[tauri::command]
pub fn delete_note(db: State<'_, Database>, note_id: i64) -> Result<(), String> {
    db.delete_note(note_id).map_err(err_str)
}

#[tauri::command]
pub fn ingest_resumes(
    db: State<'_, Database>,
    paths: Vec<String>,
) -> Result<IngestBatchResult, String> {
    Ok(ats::ingest_resumes(&db, &paths))
}

#[tauri::command]
pub fn preview_ingest_resumes(
    db: State<'_, Database>,
    paths: Vec<String>,
) -> Result<PreviewIngestResult, String> {
    Ok(resume::preview_resume_files(&db, &paths))
}

#[tauri::command]
pub fn commit_ingest_resumes(
    db: State<'_, Database>,
    items: Vec<CommitResumeItem>,
    source: Option<String>,
    job_id: Option<i64>,
) -> Result<CommitIngestResult, String> {
    Ok(resume::commit_reviewed_resumes(
        &db,
        &items,
        source.as_deref(),
        job_id,
    ))
}

#[tauri::command]
pub fn open_resume_external(file_path: String) -> Result<(), String> {
    resume::open_resume_in_external_viewer(Path::new(&file_path)).map_err(err_str)
}

#[cfg(test)]
mod tests {
    use super::*;
    use localats_core::seed::seed_sample_data_if_empty;

    #[test]
    fn test_sanitize_fts_query_handles_special_chars() {
        assert_eq!(ats::sanitize_fts_query("  rust, c++ (aws)-2025! "), "rust cplusplus aws 2025");
        assert_eq!(ats::sanitize_fts_query("C# .NET Node.js"), "csharp dotnet Node Nodejs");
        assert_eq!(ats::sanitize_fts_query("---   ..."), "");
        assert_eq!(ats::sanitize_fts_query("bulk_sourcing"), "bulk_sourcing");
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

        assert!(ats::add_note(&db, cand_id, None, "   ").is_err());
        let note = ats::add_note(&db, cand_id, None, "  Strong fit  ").unwrap();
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
            },
        )
        .unwrap();
        assert_eq!(updated.current_company.as_deref(), Some("Updated Co"));
        let hits = ats::search_candidates(&db, "Tauri", Some(10)).unwrap();
        assert!(hits.iter().any(|c| c.id == target.id));

        // Note edit and delete
        let note = ats::add_note(&db, target.id, None, "Initial note").unwrap();
        let edited_note = ats::update_note(&db, note.id, "Edited note").unwrap();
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
}
