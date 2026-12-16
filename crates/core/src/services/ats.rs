use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;

use crate::db::Database;
use crate::models::{
    CandidateBoardCard, CandidateNote, CandidateProfile, CandidateResume, Client, ClientNote, Job,
    JobNote, JobStatus, PipelineStage, SubmissionDetail, UpdateCandidateProfile, UpdateClient,
    UpdateJob,
};
use crate::services::resume;

fn err_str(err: anyhow::Error) -> String {
    err.to_string()
}

#[derive(Debug, Clone, Serialize)]
pub struct JobBoardData {
    pub stages: Vec<PipelineStage>,
    pub cards: Vec<CandidateBoardCard>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OverviewData {
    pub jobs: Vec<Job>,
    pub boards: HashMap<i64, JobBoardData>,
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

/// Build a safe SQLite FTS5 boolean query from user input.
pub fn sanitize_fts_query(query: &str) -> String {
    Database::build_fts_query(query).unwrap_or_default()
}

/// Search candidates using FTS5, falling back to listing all candidates when the sanitized query is empty.
pub fn search_candidates(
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

/// Fetch a candidate's job board stages and cards.
pub fn get_job_board(db: &Database, job_id: i64) -> Result<JobBoardData, String> {
    let stages = db.list_stages_for_job(job_id).map_err(err_str)?;
    let cards = db.list_board_cards_for_job(job_id).map_err(err_str)?;
    Ok(JobBoardData { stages, cards })
}

/// Fetch all jobs and board data for up to 24 open jobs in a single call.
pub fn get_overview_data(db: &Database) -> Result<OverviewData, String> {
    let jobs = db.list_jobs(None).map_err(err_str)?;
    let mut boards = HashMap::new();
    for job in jobs.iter().filter(|j| j.status == JobStatus::Open).take(24) {
        boards.insert(job.id, get_job_board(db, job.id)?);
    }
    Ok(OverviewData { jobs, boards })
}

/// Fetch a candidate's profile, submissions, notes, and attached resumes.
pub fn get_candidate_details(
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

fn validate_note_content(content: &str) -> Result<&str, String> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err("Note content cannot be empty.".to_string());
    }
    Ok(trimmed)
}

/// Validate and append a recruiter note for a candidate.
pub fn add_note(
    db: &Database,
    candidate_id: i64,
    job_application_id: Option<i64>,
    content: &str,
    pinned: bool,
) -> Result<CandidateNote, String> {
    let trimmed = validate_note_content(content)?;
    db.add_note(candidate_id, job_application_id, trimmed, pinned)
        .map_err(err_str)
}

/// Validate and update an existing recruiter note.
pub fn update_note(
    db: &Database,
    note_id: i64,
    content: &str,
    job_application_id: Option<i64>,
    pinned: bool,
) -> Result<CandidateNote, String> {
    let trimmed = validate_note_content(content)?;
    db.update_note(note_id, trimmed, job_application_id, pinned)
        .map_err(err_str)
}

/// Validate and append a timestamped note for a client account.
pub fn add_client_note(
    db: &Database,
    client_id: i64,
    content: &str,
    pinned: bool,
) -> Result<ClientNote, String> {
    let trimmed = validate_note_content(content)?;
    db.add_client_note(client_id, trimmed, pinned).map_err(err_str)
}

/// Validate and update an existing client note.
pub fn update_client_note(
    db: &Database,
    note_id: i64,
    content: &str,
    pinned: bool,
) -> Result<ClientNote, String> {
    let trimmed = validate_note_content(content)?;
    db.update_client_note(note_id, trimmed, pinned).map_err(err_str)
}

/// Validate and append a timestamped note for a job requisition.
pub fn add_job_note(
    db: &Database,
    job_id: i64,
    content: &str,
    pinned: bool,
) -> Result<JobNote, String> {
    let trimmed = validate_note_content(content)?;
    db.add_job_note(job_id, trimmed, pinned).map_err(err_str)
}

/// Validate and update an existing job note.
pub fn update_job_note(
    db: &Database,
    note_id: i64,
    content: &str,
    pinned: bool,
) -> Result<JobNote, String> {
    let trimmed = validate_note_content(content)?;
    db.update_job_note(note_id, trimmed, pinned).map_err(err_str)
}

/// Normalize and update a client account.
pub fn update_client(
    db: &Database,
    client_id: i64,
    mut client: UpdateClient,
) -> Result<Client, String> {
    client.name = client.name.trim().to_string();
    if client.name.is_empty() {
        return Err("Client name cannot be empty.".to_string());
    }
    if let Some(status) = client.status.take() {
        let trimmed = status.trim().to_ascii_lowercase();
        if !trimmed.is_empty() {
            if !matches!(trimmed.as_str(), "active" | "archived") {
                return Err(format!("Invalid client status: {status}"));
            }
            client.status = Some(trimmed);
        }
    }
    db.update_client(client_id, &client).map_err(err_str)
}

/// Delete a client account and cascade-delete its jobs and applications.
pub fn delete_client(db: &Database, client_id: i64) -> Result<(), String> {
    db.delete_client(client_id).map_err(err_str)
}

/// Normalize and update a job requisition.
pub fn update_job(db: &Database, job_id: i64, mut job: UpdateJob) -> Result<Job, String> {
    job.title = job.title.trim().to_string();
    if job.title.is_empty() {
        return Err("Job title cannot be empty.".to_string());
    }
    job.currency = job
        .currency
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    db.update_job(job_id, &job).map_err(err_str)
}

/// Delete a job requisition and cascade-delete its stages and applications.
pub fn delete_job(db: &Database, job_id: i64) -> Result<(), String> {
    db.delete_job(job_id).map_err(err_str)
}

/// Normalize and update a candidate profile.
pub fn update_candidate(
    db: &Database,
    candidate_id: i64,
    mut profile: UpdateCandidateProfile,
) -> Result<CandidateProfile, String> {
    profile.first_name = profile.first_name.trim().to_string();
    profile.last_name = profile.last_name.trim().to_string();
    if profile.first_name.is_empty() {
        return Err("First name cannot be empty.".to_string());
    }
    if let Some(status) = profile.status.take() {
        let trimmed = status.trim().to_ascii_lowercase();
        if !trimmed.is_empty() {
            if !matches!(trimmed.as_str(), "active" | "archived") {
                return Err(format!("Invalid candidate status: {status}"));
            }
            profile.status = Some(trimmed);
        }
    }
    db.update_candidate_profile(candidate_id, &profile)
        .map_err(err_str)
}

/// Delete a candidate profile and clean up any managed resume files on disk.
pub fn delete_candidate(db: &Database, candidate_id: i64) -> Result<(), String> {
    let paths = db.delete_candidate_profile(candidate_id).map_err(err_str)?;
    resume::delete_stored_resume_files(&paths);
    Ok(())
}

/// Delete a job application (undo/remove a candidate's submission).
pub fn delete_job_application(db: &Database, application_id: i64) -> Result<(), String> {
    db.delete_job_application(application_id).map_err(err_str)
}

/// Delete a single candidate resume and clean up its managed file on disk.
pub fn delete_candidate_resume(db: &Database, resume_id: i64) -> Result<(), String> {
    let path = db.delete_candidate_resume(resume_id).map_err(err_str)?;
    resume::delete_stored_resume_files(&[path]);
    Ok(())
}

/// Ingest a batch of resume files directly into the database.
pub fn ingest_resumes(db: &Database, paths: &[String]) -> IngestBatchResult {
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
