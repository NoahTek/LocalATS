use std::path::Path;

use serde::Serialize;

use crate::db::Database;
use crate::models::{
    CandidateBoardCard, CandidateNote, CandidateProfile, CandidateResume, PipelineStage,
    SubmissionDetail, UpdateCandidateProfile,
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

/// Normalize and strip punctuation from a user query before passing it to SQLite FTS5.
pub fn sanitize_fts_query(query: &str) -> String {
    let normalized = resume::normalize_for_search(query);
    normalized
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

/// Validate and append a recruiter note for a candidate.
pub fn add_note(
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

/// Validate and update an existing recruiter note.
pub fn update_note(
    db: &Database,
    note_id: i64,
    content: &str,
) -> Result<CandidateNote, String> {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Err("Note content cannot be empty.".to_string());
    }
    db.update_note(note_id, trimmed).map_err(err_str)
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
    db.update_candidate_profile(candidate_id, &profile)
        .map_err(err_str)
}

/// Delete a candidate profile and clean up any managed resume files on disk.
pub fn delete_candidate(db: &Database, candidate_id: i64) -> Result<(), String> {
    let paths = db.delete_candidate_profile(candidate_id).map_err(err_str)?;
    resume::delete_stored_resume_files(&paths);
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
