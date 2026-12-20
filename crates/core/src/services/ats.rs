use std::collections::HashMap;
use std::fmt;
use std::path::Path;

use serde::Serialize;

use crate::db::Database;
use crate::models::{
    CandidateBoardCard, CandidateNote, CandidateProfile, CandidateResume, Client, ClientNote, Job,
    JobNote, JobStatus, PipelineStage, SubmissionDetail, UpdateCandidateProfile, UpdateClient,
    UpdateJob,
};
use crate::services::{job_attachments, resume};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AtsError {
    NotFound(String),
    Validation(String),
    Internal(String),
}

impl fmt::Display for AtsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(msg) | Self::Validation(msg) | Self::Internal(msg) => {
                f.write_str(msg)
            }
        }
    }
}

impl std::error::Error for AtsError {}

impl From<AtsError> for String {
    fn from(err: AtsError) -> Self {
        err.to_string()
    }
}

fn err_str(err: anyhow::Error) -> String {
    format!("{err:#}")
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

/// Fetch all jobs and board data for up to 24 open jobs in a batched query.
pub fn get_overview_data(db: &Database) -> Result<OverviewData, String> {
    let jobs = db.list_jobs(None).map_err(err_str)?;
    let open_job_ids: Vec<i64> = jobs
        .iter()
        .filter(|j| j.status == JobStatus::Open)
        .take(24)
        .map(|j| j.id)
        .collect();

    let mut stages_by_job = db.list_stages_for_jobs(&open_job_ids).map_err(err_str)?;
    let mut cards_by_job = db
        .list_board_cards_for_jobs(&open_job_ids)
        .map_err(err_str)?;

    let mut boards = HashMap::with_capacity(open_job_ids.len());
    for job_id in open_job_ids {
        boards.insert(
            job_id,
            JobBoardData {
                stages: stages_by_job.remove(&job_id).unwrap_or_default(),
                cards: cards_by_job.remove(&job_id).unwrap_or_default(),
            },
        );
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

/// Delete a client account, cascade-delete its jobs and applications, and clean up managed job description files.
pub fn delete_client(db: &Database, client_id: i64) -> Result<(), String> {
    let paths = db.delete_client(client_id).map_err(err_str)?;
    job_attachments::delete_stored_job_files(&paths);
    Ok(())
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

/// Delete a job requisition, cascade-delete its stages and applications, and clean up managed job description files.
pub fn delete_job(db: &Database, job_id: i64) -> Result<(), String> {
    let paths = db.delete_job(job_id).map_err(err_str)?;
    job_attachments::delete_stored_job_files(&paths);
    Ok(())
}

/// Delete a single job attachment and clean up its managed file on disk.
pub fn delete_job_attachment(db: &Database, attachment_id: i64) -> Result<(), String> {
    let path = db.delete_job_attachment(attachment_id).map_err(err_str)?;
    job_attachments::delete_stored_job_files(&[path]);
    Ok(())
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

/// Verify resume ownership, update its raw text as a manual edit, and return refreshed candidate details.
pub fn update_candidate_resume_text(
    db: &Database,
    candidate_id: i64,
    resume_id: i64,
    raw_text: &str,
) -> Result<CandidateDetails, AtsError> {
    let details = get_candidate_details(db, candidate_id)
        .map_err(AtsError::Internal)?
        .ok_or_else(|| AtsError::NotFound("Candidate not found".to_string()))?;
    if !details.resumes.iter().any(|r| r.id == resume_id) {
        return Err(AtsError::NotFound(
            "Resume not found for candidate".to_string(),
        ));
    }

    db.update_resume_raw_text(resume_id, raw_text, "manual")
        .map_err(|e| AtsError::Validation(err_str(e)))?;

    get_candidate_details(db, candidate_id)
        .map_err(AtsError::Internal)?
        .ok_or_else(|| AtsError::NotFound("Candidate not found".to_string()))
}

/// Ingest a batch of resume files directly into the database.
pub fn ingest_resumes(db: &Database, paths: &[String]) -> IngestBatchResult {
    let mut ingested = Vec::new();
    let mut errors = Vec::new();

    for path_str in paths {
        match resume::ingest_resume_file(db, Path::new(path_str)) {
            Ok((profile, resume)) => ingested.push(IngestedResumeItem { profile, resume }),
            Err(err) => errors.push(format!("{path_str}: {err:#}")),
        }
    }

    IngestBatchResult { ingested, errors }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seed::seed_sample_data_if_empty;

    #[test]
    fn test_get_overview_data_matches_job_boards() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let overview = get_overview_data(&db).expect("overview");
        assert_eq!(overview.jobs.len(), 2);
        assert_eq!(overview.boards.len(), 2);

        for job in &overview.jobs {
            let expected = get_job_board(&db, job.id).expect("job board");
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
        let cand_id = candidates[0].id;
        let other_cand_id = candidates[1].id;

        let details = get_candidate_details(&db, cand_id)
            .expect("get details")
            .expect("candidate exists");
        let resume_id = details.resumes[0].id;

        let updated = update_candidate_resume_text(&db, cand_id, resume_id, "Updated resume text")
            .expect("update succeeds");
        let updated_resume = updated
            .resumes
            .iter()
            .find(|r| r.id == resume_id)
            .expect("resume present");
        assert_eq!(
            updated_resume.raw_text.as_deref(),
            Some("Updated resume text")
        );
        assert_eq!(updated_resume.parse_method, "manual");

        assert!(matches!(
            update_candidate_resume_text(&db, 999_999, resume_id, "x"),
            Err(AtsError::NotFound(_))
        ));
        assert!(matches!(
            update_candidate_resume_text(&db, other_cand_id, resume_id, "x"),
            Err(AtsError::NotFound(_))
        ));
    }
}
