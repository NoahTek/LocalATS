use std::path::Path;

use localats_core::db::Database;
use localats_core::models::{
    CandidateBoardCard, CandidateNote, CandidateProfile, CandidateResume, Client, Job,
    JobApplication, NewCandidateProfile, NewClient, NewJob, NewJobApplication, PipelineStage,
    SubmissionDetail,
};
use localats_core::services::resume;
use serde::Serialize;
use tauri::State;

fn err_str(err: anyhow::Error) -> String {
    err.to_string()
}

#[derive(Debug, Clone, Serialize)]
pub struct JobBoardData {
    pub stages: Vec<PipelineStage>,
    pub cards: Vec<CandidateBoardCard>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CandidateDetails {
    pub profile: CandidateProfile,
    pub submissions: Vec<SubmissionDetail>,
    pub notes: Vec<CandidateNote>,
    pub resumes: Vec<CandidateResume>,
}

#[derive(Debug, Clone, Serialize)]
pub struct IngestedResumeItem {
    pub profile: CandidateProfile,
    pub resume: CandidateResume,
}

#[derive(Debug, Clone, Serialize)]
pub struct IngestBatchResult {
    pub ingested: Vec<IngestedResumeItem>,
    pub errors: Vec<String>,
}

pub(crate) fn sanitize_fts_query(query: &str) -> String {
    query
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '_' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn search_candidates_impl(
    db: &Database,
    query: &str,
    limit: Option<usize>,
) -> Result<Vec<CandidateProfile>, String> {
    let clean_query = sanitize_fts_query(query);
    if clean_query.is_empty() {
        return db.list_candidate_profiles(None).map_err(err_str);
    }

    db.search_candidates_fts(&clean_query, limit.unwrap_or(50))
        .map_err(err_str)
}

pub(crate) fn get_candidate_details_impl(
    db: &Database,
    candidate_id: i64,
) -> Result<Option<CandidateDetails>, String> {
    let Some(profile) = db.get_candidate_profile(candidate_id).map_err(err_str)? else {
        return Ok(None);
    };

    let submissions = db
        .list_submissions_for_candidate(candidate_id)
        .map_err(err_str)?;
    let notes = db
        .list_notes_for_candidate(candidate_id)
        .map_err(err_str)?;
    let resumes = db
        .list_resumes_for_candidate(candidate_id)
        .map_err(err_str)?;

    Ok(Some(CandidateDetails {
        profile,
        submissions,
        notes,
        resumes,
    }))
}

pub(crate) fn add_note_impl(
    db: &Database,
    candidate_id: i64,
    job_application_id: Option<i64>,
    content: &str,
) -> Result<CandidateNote, String> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err("Note content cannot be empty.".to_string());
    }
    db.add_note(candidate_id, job_application_id, trimmed)
        .map_err(err_str)
}

pub(crate) fn ingest_resumes_impl(db: &Database, paths: &[String]) -> IngestBatchResult {
    let mut ingested = Vec::new();
    let mut errors = Vec::new();

    for path_str in paths {
        match resume::ingest_resume_file(db, Path::new(path_str)) {
            Ok((profile, resume)) => ingested.push(IngestedResumeItem { profile, resume }),
            Err(err) => errors.push(format!("{path_str}: {err}")),
        }
    }

    IngestBatchResult { ingested, errors }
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
    let stages = db.list_stages_for_job(job_id).map_err(err_str)?;
    let cards = db.list_board_cards_for_job(job_id).map_err(err_str)?;
    Ok(JobBoardData { stages, cards })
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
    search_candidates_impl(&db, &query, limit)
}

#[tauri::command]
pub fn create_candidate(
    db: State<'_, Database>,
    profile: NewCandidateProfile,
) -> Result<CandidateProfile, String> {
    db.create_candidate_profile(&profile).map_err(err_str)
}

#[tauri::command]
pub fn get_candidate_details(
    db: State<'_, Database>,
    candidate_id: i64,
) -> Result<Option<CandidateDetails>, String> {
    get_candidate_details_impl(&db, candidate_id)
}

#[tauri::command]
pub fn add_note(
    db: State<'_, Database>,
    candidate_id: i64,
    job_application_id: Option<i64>,
    content: String,
) -> Result<CandidateNote, String> {
    add_note_impl(&db, candidate_id, job_application_id, &content)
}

#[tauri::command]
pub fn ingest_resumes(
    db: State<'_, Database>,
    paths: Vec<String>,
) -> Result<IngestBatchResult, String> {
    Ok(ingest_resumes_impl(&db, &paths))
}

#[tauri::command]
pub fn open_resume_external(file_path: String) -> Result<(), String> {
    resume::open_resume_in_external_viewer(Path::new(&file_path)).map_err(err_str)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seed::seed_sample_data_if_empty;

    #[test]
    fn test_sanitize_fts_query_handles_special_chars() {
        assert_eq!(sanitize_fts_query("  rust, c++ (aws)-2025! "), "rust c aws 2025");
        assert_eq!(sanitize_fts_query("---   ..."), "");
        assert_eq!(sanitize_fts_query("bulk_sourcing"), "bulk_sourcing");
    }

    #[test]
    fn test_seed_is_idempotent_and_search_handles_punctuation() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("first seed");
        seed_sample_data_if_empty(&db).expect("second seed");

        assert_eq!(db.list_clients().unwrap().len(), 2);
        assert_eq!(db.list_jobs(None).unwrap().len(), 2);

        let all = search_candidates_impl(&db, "   ", None).unwrap();
        assert_eq!(all.len(), 5);

        let rust_hits = search_candidates_impl(&db, "Rust! (distributed)", Some(10)).unwrap();
        assert!(!rust_hits.is_empty());
        assert_eq!(rust_hits[0].first_name, "Saurabh");
    }

    #[test]
    fn test_notes_details_and_batch_ingest_errors() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let candidates = db.list_candidate_profiles(None).unwrap();
        let cand_id = candidates[0].id;

        assert!(add_note_impl(&db, cand_id, None, "   ").is_err());
        let note = add_note_impl(&db, cand_id, None, "  Strong fit  ").unwrap();
        assert_eq!(note.content, "Strong fit");

        let details = get_candidate_details_impl(&db, cand_id).unwrap().unwrap();
        assert!(details.notes.iter().any(|n| n.content == "Strong fit"));

        let batch = ingest_resumes_impl(&db, &["/nonexistent/resume.pdf".to_string()]);
        assert!(batch.ingested.is_empty());
        assert_eq!(batch.errors.len(), 1);
    }
}
