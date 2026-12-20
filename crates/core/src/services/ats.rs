use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::db::Database;
use crate::models::{
    CalendarEventFilter, CalendarEventItem, CandidateBoardCard, CandidateNote, CandidatePoolEntry,
    CandidateProfile, CandidateResume, CandidateSource, Client, ClientNote, EmploymentType,
    EventNote, Job, JobApplication, JobNote, JobStatus, NewCalendarEvent, NewCandidateProfile,
    NewClient, NewJob, NewJobApplication, PipelineStage, SubmissionDetail, TagRecord,
    UpdateCalendarEvent, UpdateCandidateProfile, UpdateClient, UpdateJob, UpdateJobPipeline,
};
use crate::services::resume::{
    self, CommitIngestResult, CommitResumeItem, OcrEngine, PreviewIngestResult,
};
use crate::services::skills::{
    self, CustomSkillAlias, SkillCategory, SkillTaxonomy,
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

/// Classify an `anyhow::Error` from `Database` or `services::resume` into `AtsError`.
pub fn map_db_err(err: anyhow::Error) -> AtsError {
    if let Some(sqlite_err) = err.downcast_ref::<rusqlite::Error>() {
        match sqlite_err {
            rusqlite::Error::QueryReturnedNoRows => {
                return AtsError::NotFound(format!("{err:#}"));
            }
            rusqlite::Error::SqliteFailure(ffi_err, _)
                if ffi_err.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                return AtsError::Validation(format!("{err:#}"));
            }
            _ => {}
        }
    }
    map_ats_err_str(&format!("{err:#}"))
}

/// Classify a string error message into `AtsError`.
pub fn map_ats_err_str(msg: &str) -> AtsError {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("not found") {
        AtsError::NotFound(msg.to_string())
    } else if lower.contains("cannot be empty")
        || lower.contains("must not be empty")
        || lower.contains("invalid")
        || lower.contains("must be between")
        || lower.contains("cannot be before")
        || lower.contains("cannot be deleted")
        || lower.contains("duplicate")
        || lower.contains("already exists")
        || lower.contains("unique constraint")
        || lower.contains("foreign key constraint")
        || lower.contains("check constraint")
    {
        AtsError::Validation(msg.to_string())
    } else {
        AtsError::Internal(msg.to_string())
    }
}

fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

fn merge_opt_text(existing: Option<String>, patch: Option<Option<String>>) -> Option<String> {
    match patch {
        None => existing,
        Some(None) => None,
        Some(Some(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
    }
}

fn merge_opt_copy<T>(existing: Option<T>, patch: Option<Option<T>>) -> Option<T> {
    match patch {
        None => existing,
        Some(val) => val,
    }
}

pub type PatchCalendarEvent = UpdateCalendarEvent;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PatchClient {
    pub name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub website: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub contact_name: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub contact_email: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub contact_phone: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub fee_percentage: Option<Option<f64>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub notes: Option<Option<String>>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PatchJob {
    pub client_id: Option<i64>,
    pub title: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub department: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub location: Option<Option<String>>,
    pub employment_type: Option<EmploymentType>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub salary_min: Option<Option<f64>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub salary_max: Option<Option<f64>>,
    pub currency: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub fee_percentage: Option<Option<f64>>,
    pub save_fee_as_client_default: Option<bool>,
    pub status: Option<JobStatus>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub description: Option<Option<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PatchCandidateProfile {
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub email: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub phone: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub linkedin_url: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub current_company: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub current_title: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub location: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub highest_education: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub educations_json: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub total_experience_years: Option<Option<f32>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub experiences_json: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub additional_links_json: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub certifications_json: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub languages_json: Option<Option<String>>,
    pub source: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub tags: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub notes: Option<Option<String>>,
    pub status: Option<String>,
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
        let mut profiles = db.list_candidate_profiles(None).map_err(err_str)?;
        if let Some(lim) = limit {
            profiles.truncate(lim);
        }
        return Ok(profiles);
    }

    db.search_candidates_fts(&clean_query, limit.unwrap_or(50))
        .map_err(err_str)
}

/// Fetch a job's board stages and cards, returning an error if the job does not exist.
pub fn get_job_board(db: &Database, job_id: i64) -> Result<JobBoardData, String> {
    if db.get_job(job_id).map_err(err_str)?.is_none() {
        return Err(format!("Job {job_id} not found"));
    }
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

/// Validate and partially update an existing recruiter note, preserving omitted fields.
pub fn patch_note(
    db: &Database,
    note_id: i64,
    content: Option<&str>,
    job_application_id: Option<Option<i64>>,
    pinned: Option<bool>,
) -> Result<CandidateNote, AtsError> {
    let trimmed = match content {
        Some(c) => Some(validate_note_content(c).map_err(AtsError::Validation)?),
        None => None,
    };
    db.patch_candidate_note_tx(note_id, trimmed, job_application_id, pinned, map_db_err)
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

/// Validate and partially update an existing client note, preserving omitted fields.
pub fn patch_client_note(
    db: &Database,
    note_id: i64,
    content: Option<&str>,
    pinned: Option<bool>,
) -> Result<ClientNote, AtsError> {
    let trimmed = match content {
        Some(c) => Some(validate_note_content(c).map_err(AtsError::Validation)?),
        None => None,
    };
    db.patch_client_note_tx(note_id, trimmed, pinned, map_db_err)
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

/// Validate and partially update an existing job note, preserving omitted fields.
pub fn patch_job_note(
    db: &Database,
    note_id: i64,
    content: Option<&str>,
    pinned: Option<bool>,
) -> Result<JobNote, AtsError> {
    let trimmed = match content {
        Some(c) => Some(validate_note_content(c).map_err(AtsError::Validation)?),
        None => None,
    };
    db.patch_job_note_tx(note_id, trimmed, pinned, map_db_err)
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

// ─────────────────────────────────────────────────────────────
// Partial-Update (Patch) Helpers
// ─────────────────────────────────────────────────────────────

/// Partially update a client account, preserving omitted fields and clearing `Some(None)` nullable fields.
pub fn patch_client(
    db: &Database,
    client_id: i64,
    patch: PatchClient,
) -> Result<Client, AtsError> {
    db.patch_client_tx(
        client_id,
        |existing| {
            let existing =
                existing.ok_or_else(|| AtsError::NotFound(format!("Client {client_id} not found")))?;

            let name = match patch.name {
                Some(n) => {
                    let trimmed = n.trim();
                    if trimmed.is_empty() {
                        return Err(AtsError::Validation(
                            "Client name cannot be empty.".to_string(),
                        ));
                    }
                    trimmed.to_string()
                }
                None => existing.name,
            };

            let status = match patch.status {
                Some(s) => {
                    let trimmed = s.trim().to_ascii_lowercase();
                    if !matches!(trimmed.as_str(), "active" | "archived") {
                        return Err(AtsError::Validation(format!("Invalid client status: {s}")));
                    }
                    Some(trimmed)
                }
                None => Some(existing.status),
            };

            Ok(UpdateClient {
                name,
                website: merge_opt_text(existing.website, patch.website),
                contact_name: merge_opt_text(existing.contact_name, patch.contact_name),
                contact_email: merge_opt_text(existing.contact_email, patch.contact_email),
                contact_phone: merge_opt_text(existing.contact_phone, patch.contact_phone),
                fee_percentage: merge_opt_copy(existing.fee_percentage, patch.fee_percentage),
                notes: merge_opt_text(existing.notes, patch.notes),
                status,
            })
        },
        map_db_err,
    )
}

/// Partially update a job requisition, preserving omitted fields and clearing `Some(None)` nullable fields.
pub fn patch_job(db: &Database, job_id: i64, patch: PatchJob) -> Result<Job, AtsError> {
    db.patch_job_tx(
        job_id,
        |existing| {
            let existing =
                existing.ok_or_else(|| AtsError::NotFound(format!("Job {job_id} not found")))?;

            let title = match patch.title {
                Some(t) => {
                    let trimmed = t.trim();
                    if trimmed.is_empty() {
                        return Err(AtsError::Validation(
                            "Job title cannot be empty.".to_string(),
                        ));
                    }
                    trimmed.to_string()
                }
                None => existing.title,
            };

            let currency = match patch.currency {
                Some(c) => {
                    let trimmed = c.trim();
                    if trimmed.is_empty() {
                        return Err(AtsError::Validation(
                            "Currency cannot be empty.".to_string(),
                        ));
                    }
                    Some(trimmed.to_string())
                }
                None => Some(existing.currency),
            };

            Ok(UpdateJob {
                client_id: Some(patch.client_id.unwrap_or(existing.client_id)),
                title,
                department: merge_opt_text(existing.department, patch.department),
                location: merge_opt_text(existing.location, patch.location),
                employment_type: Some(patch.employment_type.unwrap_or(existing.employment_type)),
                salary_min: merge_opt_copy(existing.salary_min, patch.salary_min),
                salary_max: merge_opt_copy(existing.salary_max, patch.salary_max),
                currency,
                fee_percentage: merge_opt_copy(existing.fee_percentage, patch.fee_percentage),
                save_fee_as_client_default: patch.save_fee_as_client_default,
                status: Some(patch.status.unwrap_or(existing.status)),
                description: merge_opt_text(existing.description, patch.description),
            })
        },
        map_db_err,
    )
}

/// Partially update a candidate profile, preserving omitted fields and clearing `Some(None)` nullable fields.
pub fn patch_candidate(
    db: &Database,
    candidate_id: i64,
    patch: PatchCandidateProfile,
) -> Result<CandidateProfile, AtsError> {
    db.patch_candidate_tx(
        candidate_id,
        |existing| {
            let existing = existing
                .ok_or_else(|| AtsError::NotFound(format!("Candidate {candidate_id} not found")))?;

            let first_name = match patch.first_name {
                Some(f) => {
                    let trimmed = f.trim();
                    if trimmed.is_empty() {
                        return Err(AtsError::Validation(
                            "First name cannot be empty.".to_string(),
                        ));
                    }
                    trimmed.to_string()
                }
                None => existing.first_name,
            };

            let last_name = match patch.last_name {
                Some(l) => l.trim().to_string(),
                None => existing.last_name,
            };

            let source = match patch.source {
                Some(s) => {
                    let trimmed = s.trim();
                    if trimmed.is_empty() {
                        return Err(AtsError::Validation("Source cannot be empty.".to_string()));
                    }
                    Some(trimmed.to_string())
                }
                None => Some(existing.source),
            };

            let status = match patch.status {
                Some(s) => {
                    let trimmed = s.trim().to_ascii_lowercase();
                    if !matches!(trimmed.as_str(), "active" | "archived") {
                        return Err(AtsError::Validation(format!(
                            "Invalid candidate status: {s}"
                        )));
                    }
                    Some(trimmed)
                }
                None => Some(existing.status),
            };

            Ok(UpdateCandidateProfile {
                first_name,
                last_name,
                email: merge_opt_text(existing.email, patch.email),
                phone: merge_opt_text(existing.phone, patch.phone),
                linkedin_url: merge_opt_text(existing.linkedin_url, patch.linkedin_url),
                current_company: merge_opt_text(existing.current_company, patch.current_company),
                current_title: merge_opt_text(existing.current_title, patch.current_title),
                location: merge_opt_text(existing.location, patch.location),
                highest_education: merge_opt_text(
                    existing.highest_education,
                    patch.highest_education,
                ),
                educations_json: merge_opt_text(existing.educations_json, patch.educations_json),
                total_experience_years: merge_opt_copy(
                    existing.total_experience_years,
                    patch.total_experience_years,
                ),
                experiences_json: merge_opt_text(existing.experiences_json, patch.experiences_json),
                additional_links_json: merge_opt_text(
                    existing.additional_links_json,
                    patch.additional_links_json,
                ),
                certifications_json: merge_opt_text(
                    existing.certifications_json,
                    patch.certifications_json,
                ),
                languages_json: merge_opt_text(existing.languages_json, patch.languages_json),
                source,
                tags: merge_opt_text(existing.tags, patch.tags),
                notes: merge_opt_text(existing.notes, patch.notes),
                status,
            })
        },
        map_db_err,
    )
}

/// Partially update a calendar event.
pub fn patch_calendar_event(
    db: &Database,
    event_id: i64,
    patch: PatchCalendarEvent,
) -> Result<CalendarEventItem, AtsError> {
    db.update_calendar_event(event_id, &patch)
        .map_err(map_db_err)
}

// ─────────────────────────────────────────────────────────────
// Clients, Jobs & Pipeline Facade
// ─────────────────────────────────────────────────────────────

pub fn list_clients(
    db: &Database,
    status_filter: Option<&str>,
) -> Result<Vec<Client>, AtsError> {
    match status_filter.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        None | Some("active") => db.list_clients().map_err(map_db_err),
        Some("archived") => db.list_archived_clients().map_err(map_db_err),
        Some("all") => {
            let mut clients = db.list_clients().map_err(map_db_err)?;
            clients.extend(db.list_archived_clients().map_err(map_db_err)?);
            Ok(clients)
        }
        Some(other) => Err(AtsError::Validation(format!(
            "Invalid client status filter: {other}"
        ))),
    }
}

pub fn get_client(db: &Database, client_id: i64) -> Result<Client, AtsError> {
    db.get_client(client_id)
        .map_err(map_db_err)?
        .ok_or_else(|| AtsError::NotFound(format!("Client {client_id} not found")))
}

pub fn create_client(db: &Database, mut client: NewClient) -> Result<Client, AtsError> {
    client.name = client.name.trim().to_string();
    if client.name.is_empty() {
        return Err(AtsError::Validation(
            "Client name cannot be empty.".to_string(),
        ));
    }
    db.create_client(&client).map_err(map_db_err)
}

pub fn list_jobs(
    db: &Database,
    client_id: Option<i64>,
    status_filter: Option<&str>,
) -> Result<Vec<Job>, AtsError> {
    match status_filter.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        None | Some("active") => db.list_jobs(client_id).map_err(map_db_err),
        Some("archived") => db.list_archived_jobs(client_id).map_err(map_db_err),
        Some("all") => {
            let mut jobs = db.list_jobs(client_id).map_err(map_db_err)?;
            jobs.extend(db.list_archived_jobs(client_id).map_err(map_db_err)?);
            Ok(jobs)
        }
        Some(status @ ("open" | "closed" | "draft")) => {
            let jobs = db.list_jobs(client_id).map_err(map_db_err)?;
            Ok(jobs
                .into_iter()
                .filter(|j| j.status.to_string() == status)
                .collect())
        }
        Some(other) => Err(AtsError::Validation(format!(
            "Invalid job status filter: {other}"
        ))),
    }
}

pub fn get_job(db: &Database, job_id: i64) -> Result<Job, AtsError> {
    db.get_job(job_id)
        .map_err(map_db_err)?
        .ok_or_else(|| AtsError::NotFound(format!("Job {job_id} not found")))
}

pub fn create_job(db: &Database, mut job: NewJob) -> Result<Job, AtsError> {
    job.title = job.title.trim().to_string();
    if job.title.is_empty() {
        return Err(AtsError::Validation(
            "Job title cannot be empty.".to_string(),
        ));
    }
    if db.get_client(job.client_id).map_err(map_db_err)?.is_none() {
        return Err(AtsError::NotFound(format!(
            "Client {} not found",
            job.client_id
        )));
    }
    db.create_job(&job).map_err(map_db_err)
}

pub fn update_job_pipeline(
    db: &Database,
    job_id: i64,
    pipeline: UpdateJobPipeline,
) -> Result<Vec<PipelineStage>, AtsError> {
    db.update_job_pipeline(job_id, &pipeline).map_err(map_db_err)
}

// ─────────────────────────────────────────────────────────────
// Candidates, Applications & Resumes Facade
// ─────────────────────────────────────────────────────────────

pub fn create_candidate(
    db: &Database,
    mut profile: NewCandidateProfile,
) -> Result<CandidateProfile, AtsError> {
    profile.first_name = profile.first_name.trim().to_string();
    profile.last_name = profile.last_name.trim().to_string();
    if profile.first_name.is_empty() {
        return Err(AtsError::Validation(
            "First name cannot be empty.".to_string(),
        ));
    }
    db.create_candidate_profile(&profile).map_err(map_db_err)
}

pub fn query_talent_pool_paged(
    db: &Database,
    query: &str,
    source: Option<&str>,
    status: Option<&str>,
    limit: usize,
    offset: usize,
) -> Result<(Vec<CandidatePoolEntry>, bool), AtsError> {
    if limit == 0 {
        return Err(AtsError::Validation(
            "Limit must be at least 1.".to_string(),
        ));
    }
    if let Some(st) = status {
        let normalized = st.trim().to_ascii_lowercase();
        if !matches!(normalized.as_str(), "active" | "archived") {
            return Err(AtsError::Validation(format!(
                "Invalid candidate status filter: {st}"
            )));
        }
    }
    db.query_talent_pool_paged(query, source, status, limit, offset)
        .map_err(map_db_err)
}

pub fn get_resume(db: &Database, resume_id: i64) -> Result<CandidateResume, AtsError> {
    db.get_resume_by_id(resume_id)
        .map_err(map_db_err)?
        .ok_or_else(|| AtsError::NotFound(format!("Resume {resume_id} not found")))
}

pub fn get_latest_resume_for_candidate(
    db: &Database,
    candidate_id: i64,
) -> Result<CandidateResume, AtsError> {
    if db
        .get_candidate_profile(candidate_id)
        .map_err(map_db_err)?
        .is_none()
    {
        return Err(AtsError::NotFound(format!(
            "Candidate {candidate_id} not found"
        )));
    }
    db.get_latest_resume_for_candidate(candidate_id)
        .map_err(map_db_err)?
        .ok_or_else(|| {
            AtsError::NotFound(format!("No resumes found for candidate {candidate_id}"))
        })
}

pub fn submit_candidate_to_job(
    db: &Database,
    app: NewJobApplication,
) -> Result<JobApplication, AtsError> {
    db.submit_candidate_to_job(&app).map_err(map_db_err)
}

pub fn move_candidate_stage(
    db: &Database,
    application_id: i64,
    target_stage_id: i64,
    new_position: i32,
) -> Result<(), AtsError> {
    db.move_candidate_stage(application_id, target_stage_id, new_position)
        .map_err(map_db_err)
}

pub fn update_application_rating(
    db: &Database,
    application_id: i64,
    rating: Option<i32>,
) -> Result<(), AtsError> {
    db.update_application_rating(application_id, rating)
        .map_err(map_db_err)
}

pub fn update_application_status(
    db: &Database,
    application_id: i64,
    status: &str,
) -> Result<(), AtsError> {
    db.update_application_status(application_id, status)
        .map_err(map_db_err)
}

pub fn preview_ingest_resumes(db: &Database, paths: &[String]) -> PreviewIngestResult {
    resume::preview_resume_files(db, paths)
}

pub fn commit_ingest_resumes(
    db: &Database,
    items: &[CommitResumeItem],
    source: Option<&str>,
    job_id: Option<i64>,
    require_staged_dir: bool,
) -> CommitIngestResult {
    resume::commit_reviewed_resumes_checked(db, items, source, job_id, require_staged_dir)
}

pub fn reparse_candidate_resume(
    db: &Database,
    candidate_id: i64,
    resume_id: i64,
    ocr_engine: &str,
) -> Result<CandidateDetails, AtsError> {
    resume::reparse_candidate_resume(db, candidate_id, resume_id, ocr_engine).map_err(map_db_err)
}

// ─────────────────────────────────────────────────────────────
// Notes Facade
// ─────────────────────────────────────────────────────────────

pub fn list_candidate_notes(
    db: &Database,
    candidate_id: i64,
) -> Result<Vec<CandidateNote>, AtsError> {
    db.list_notes_for_candidate(candidate_id).map_err(map_db_err)
}

pub fn delete_candidate_note(db: &Database, note_id: i64) -> Result<(), AtsError> {
    db.delete_note(note_id).map_err(map_db_err)
}

pub fn list_client_notes(db: &Database, client_id: i64) -> Result<Vec<ClientNote>, AtsError> {
    db.list_client_notes(client_id).map_err(map_db_err)
}

pub fn delete_client_note(db: &Database, note_id: i64) -> Result<(), AtsError> {
    db.delete_client_note(note_id).map_err(map_db_err)
}

pub fn list_job_notes(db: &Database, job_id: i64) -> Result<Vec<JobNote>, AtsError> {
    db.list_job_notes(job_id).map_err(map_db_err)
}

pub fn delete_job_note(db: &Database, note_id: i64) -> Result<(), AtsError> {
    db.delete_job_note(note_id).map_err(map_db_err)
}

pub fn list_event_notes(db: &Database, event_id: i64) -> Result<Vec<EventNote>, AtsError> {
    db.list_event_notes(event_id).map_err(map_db_err)
}

pub fn add_event_note(
    db: &Database,
    event_id: i64,
    content: &str,
    pinned: bool,
) -> Result<EventNote, AtsError> {
    let trimmed = validate_note_content(content).map_err(AtsError::Validation)?;
    db.add_event_note(event_id, trimmed, pinned)
        .map_err(map_db_err)
}

pub fn update_event_note(
    db: &Database,
    note_id: i64,
    content: &str,
    pinned: bool,
) -> Result<EventNote, AtsError> {
    let trimmed = validate_note_content(content).map_err(AtsError::Validation)?;
    db.update_event_note(note_id, trimmed, pinned)
        .map_err(map_db_err)
}

/// Validate and partially update an existing calendar event note, preserving omitted fields.
pub fn patch_event_note(
    db: &Database,
    note_id: i64,
    content: Option<&str>,
    pinned: Option<bool>,
) -> Result<EventNote, AtsError> {
    let trimmed = match content {
        Some(c) => Some(validate_note_content(c).map_err(AtsError::Validation)?),
        None => None,
    };
    db.patch_event_note_tx(note_id, trimmed, pinned, map_db_err)
}

pub fn delete_event_note(db: &Database, note_id: i64) -> Result<(), AtsError> {
    db.delete_event_note(note_id).map_err(map_db_err)
}

// ─────────────────────────────────────────────────────────────
// Taxonomy, Sources, Tags & Skill Aliases Facade
// ─────────────────────────────────────────────────────────────

pub fn list_sources(db: &Database) -> Result<Vec<CandidateSource>, AtsError> {
    db.list_candidate_sources().map_err(map_db_err)
}

pub fn create_source(db: &Database, label: &str) -> Result<CandidateSource, AtsError> {
    db.create_candidate_source(label).map_err(map_db_err)
}

pub fn update_source(db: &Database, id: i64, label: &str) -> Result<CandidateSource, AtsError> {
    db.update_candidate_source(id, label).map_err(map_db_err)
}

pub fn delete_source(db: &Database, id: i64) -> Result<(), AtsError> {
    db.delete_candidate_source(id).map_err(map_db_err)
}

pub fn list_tags(db: &Database) -> Result<Vec<TagRecord>, AtsError> {
    db.list_tags().map_err(map_db_err)
}

pub fn create_tag(db: &Database, name: &str) -> Result<TagRecord, AtsError> {
    db.create_tag(name).map_err(map_db_err)
}

pub fn update_tag(db: &Database, id: i64, name: &str) -> Result<TagRecord, AtsError> {
    db.update_tag(id, name).map_err(map_db_err)
}

pub fn delete_tag(db: &Database, id: i64) -> Result<(), AtsError> {
    db.delete_tag(id).map_err(map_db_err)
}

pub fn list_skill_aliases(db: &Database) -> Result<Vec<CustomSkillAlias>, AtsError> {
    db.list_skill_aliases().map_err(map_db_err)
}

pub fn upsert_skill_alias(
    db: &Database,
    surface_form: &str,
    canonical_name: &str,
    category: SkillCategory,
) -> Result<(), AtsError> {
    db.upsert_skill_alias(surface_form, canonical_name, category)
        .map_err(map_db_err)
}

pub fn delete_skill_alias(db: &Database, surface_form: &str) -> Result<bool, AtsError> {
    db.delete_skill_alias(surface_form).map_err(map_db_err)
}

/// Normalize raw skill strings and/or extract skills from text using the global taxonomy and custom aliases.
pub fn normalize_skills(
    db: &Database,
    skills: &[String],
    text: Option<&str>,
) -> Result<Vec<String>, AtsError> {
    let aliases = db.list_skill_aliases().map_err(map_db_err)?;
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    for raw in skills {
        for part in raw.split(',') {
            let norm = skills::normalize_skill_tag_with_aliases(part, &aliases);
            if norm.is_empty() {
                continue;
            }
            if seen.insert(norm.to_lowercase()) {
                out.push(norm);
            }
        }
    }

    if let Some(body) = text {
        if !body.trim().is_empty() {
            let extracted = SkillTaxonomy::global().extract_skills_with_aliases(body, &aliases);
            for norm in extracted {
                if seen.insert(norm.to_lowercase()) {
                    out.push(norm);
                }
            }
        }
    }

    Ok(out)
}

pub fn retag_all_candidates(db: &Database) -> Result<usize, AtsError> {
    db.retag_all_candidates().map_err(map_db_err)
}

// ─────────────────────────────────────────────────────────────
// Calendar & Settings Facade
// ─────────────────────────────────────────────────────────────

pub fn list_calendar_events(
    db: &Database,
    filter: &CalendarEventFilter,
) -> Result<Vec<CalendarEventItem>, AtsError> {
    db.list_calendar_events(filter).map_err(map_db_err)
}

pub fn get_calendar_event(db: &Database, event_id: i64) -> Result<CalendarEventItem, AtsError> {
    db.get_calendar_event(event_id).map_err(map_db_err)
}

pub fn create_calendar_event(
    db: &Database,
    input: &NewCalendarEvent,
) -> Result<CalendarEventItem, AtsError> {
    db.create_calendar_event(input).map_err(map_db_err)
}

pub fn update_calendar_event(
    db: &Database,
    event_id: i64,
    patch: &UpdateCalendarEvent,
) -> Result<CalendarEventItem, AtsError> {
    db.update_calendar_event(event_id, patch).map_err(map_db_err)
}

pub fn delete_calendar_event(db: &Database, event_id: i64) -> Result<(), AtsError> {
    db.delete_calendar_event(event_id).map_err(map_db_err)
}

pub fn get_ocr_engine(db: &Database) -> OcrEngine {
    resume::resolve_ocr_engine(db)
}

/// Strictly validate and persist the OCR engine setting.
pub fn set_ocr_engine(db: &Database, engine: &str) -> Result<OcrEngine, AtsError> {
    let normalized = engine.trim().to_ascii_lowercase();
    let parsed = match normalized.as_str() {
        "ocria-nano" => OcrEngine::OcriaNano,
        "tesseract" => OcrEngine::Tesseract,
        "indra-ocr" => OcrEngine::IndraOcr,
        "off" => OcrEngine::Off,
        _ => {
            return Err(AtsError::Validation(format!(
                "Invalid OCR engine '{engine}'. Expected one of: ocria-nano, tesseract, indra-ocr, off."
            )));
        }
    };
    db.set_setting("ocr_engine", parsed.as_str())
        .map_err(map_db_err)?;
    Ok(parsed)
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
        let details = candidates
            .iter()
            .find_map(|c| {
                let d = get_candidate_details(&db, c.id).expect("get details")?;
                if d.resumes.is_empty() {
                    None
                } else {
                    Some(d)
                }
            })
            .expect("at least one seeded candidate has a resume");
        let cand_id = details.profile.id;
        let other_cand_id = candidates
            .iter()
            .find(|c| c.id != cand_id)
            .expect("another candidate exists")
            .id;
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

    #[test]
    fn test_map_db_err_classification() {
        let not_found_row: anyhow::Error = rusqlite::Error::QueryReturnedNoRows.into();
        assert!(matches!(map_db_err(not_found_row), AtsError::NotFound(_)));

        let unique_err: anyhow::Error = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ErrorCode::ConstraintViolation,
                extended_code: 2067,
            },
            Some("UNIQUE constraint failed: candidate_profiles.email".to_string()),
        )
        .into();
        assert!(matches!(map_db_err(unique_err), AtsError::Validation(_)));

        let fk_err: anyhow::Error = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error {
                code: rusqlite::ErrorCode::ConstraintViolation,
                extended_code: 787,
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
        let patched_client = patch_client(&db, client.id, patch_json).expect("patch client");
        assert_eq!(patched_client.name, "Acme Recruiting");
        assert_eq!(patched_client.website, None);
        assert_eq!(patched_client.contact_name.as_deref(), Some("Jane"));
        assert_eq!(patched_client.fee_percentage, Some(20.0));

        // Empty required name -> Validation
        assert!(matches!(
            patch_client(
                &db,
                client.id,
                PatchClient {
                    name: Some("   ".into()),
                    ..Default::default()
                }
            ),
            Err(AtsError::Validation(_))
        ));
        assert!(matches!(
            patch_client(&db, 999_999, PatchClient::default()),
            Err(AtsError::NotFound(_))
        ));

        let job = create_job(
            &db,
            NewJob {
                client_id: client.id,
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
            job.id,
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
            cand.id,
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
                cand.id,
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
            query_talent_pool_paged(&db, "", None, None, 0, 0),
            Err(AtsError::Validation(_))
        ));

        let (page1, more1) =
            query_talent_pool_paged(&db, "", None, None, 2, 0).expect("page 1");
        assert_eq!(page1.len(), 2);
        assert!(more1);

        let (page2, more2) =
            query_talent_pool_paged(&db, "", None, None, 2, 2).expect("page 2");
        assert_eq!(page2.len(), 2);
        assert!(more2);

        let (page3, more3) =
            query_talent_pool_paged(&db, "", None, None, 2, 4).expect("page 3");
        assert_eq!(page3.len(), 1);
        assert!(!more3);

        let mut ids: Vec<i64> = page1
            .into_iter()
            .chain(page2)
            .chain(page3)
            .map(|e| e.profile.id)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 5);

        let (fts_page, fts_more) =
            query_talent_pool_paged(&db, "rust", None, None, 3, 2).expect("fts page");
        assert_eq!(fts_page.len(), 3);
        assert!(!fts_more);
    }

    #[test]
    fn test_stage_ownership_validation_and_ocr_setting() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let jobs = list_jobs(&db, None, None).expect("list jobs");
        assert!(jobs.len() >= 2);
        let job_a = &jobs[0];
        let job_b = &jobs[1];

        let stages_a = db.list_stages_for_job(job_a.id).expect("stages a");
        let stages_b = db.list_stages_for_job(job_b.id).expect("stages b");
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
                job_id: job_a.id,
                candidate_profile_id: cand.id,
                current_stage_id: Some(stages_b[0].id),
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
                job_id: job_a.id,
                candidate_profile_id: cand.id,
                current_stage_id: Some(stages_a[0].id),
                stage_position: None,
                rating: None,
                status: None,
            },
        )
        .expect("valid submit");

        // Moving application on job A to a stage on job B must fail with Validation
        let bad_move = move_candidate_stage(&db, app.id, stages_b[0].id, 0);
        assert!(matches!(bad_move, Err(AtsError::Validation(_))));

        // Missing job board returns error
        assert!(get_job_board(&db, 999_999).is_err());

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
                let d = get_candidate_details(&db, c.id).expect("details")?;
                if d.submissions.is_empty() {
                    None
                } else {
                    Some(d)
                }
            })
            .expect("at least one seeded candidate has a submission");
        let cand_id = details.profile.id;
        let app_id = details.submissions[0].application_id;

        // Candidate note partial update
        let cn = add_note(&db, cand_id, Some(app_id), "Initial note", true).expect("add note");
        let cn_pin_kept =
            patch_note(&db, cn.id, Some("Updated text"), None, None).expect("patch content");
        assert_eq!(cn_pin_kept.content, "Updated text");
        assert_eq!(cn_pin_kept.job_application_id, Some(app_id));
        assert!(cn_pin_kept.pinned);

        let cn_cleared =
            patch_note(&db, cn.id, None, Some(None), Some(false)).expect("clear app_id");
        assert_eq!(cn_cleared.content, "Updated text");
        assert_eq!(cn_cleared.job_application_id, None);
        assert!(!cn_cleared.pinned);

        assert!(matches!(
            patch_note(&db, cn.id, Some("   "), None, None),
            Err(AtsError::Validation(_))
        ));
        assert!(matches!(
            patch_note(&db, 999_999, None, None, Some(true)),
            Err(AtsError::NotFound(_))
        ));

        // Client note partial update
        let cln = add_client_note(&db, clients[0].id, "Client note", true).expect("add client note");
        let cln_patched =
            patch_client_note(&db, cln.id, Some("Client note 2"), None).expect("patch client note");
        assert_eq!(cln_patched.content, "Client note 2");
        assert!(cln_patched.pinned);

        // Job note partial update
        let jn = add_job_note(&db, jobs[0].id, "Job note", true).expect("add job note");
        let jn_patched =
            patch_job_note(&db, jn.id, None, Some(false)).expect("patch job note");
        assert_eq!(jn_patched.content, "Job note");
        assert!(!jn_patched.pinned);

        // Event note partial update
        let ev = create_calendar_event(
            &db,
            &NewCalendarEvent {
                title: "Sync".into(),
                event_type: crate::models::CalendarEventType::Interview,
                status: crate::models::CalendarEventStatus::Scheduled,
                starts_at: chrono::Utc::now(),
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
        let en = add_event_note(&db, ev.id, "Event note", true).expect("add event note");
        let en_patched =
            patch_event_note(&db, en.id, Some("Event note 2"), None).expect("patch event note");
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
}
