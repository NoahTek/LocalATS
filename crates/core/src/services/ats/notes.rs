use super::{err_str, map_db_err, AtsError};
use crate::db::Database;
use crate::models::{CandidateNote, ClientNote, EventNote, JobNote};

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

pub fn list_candidate_notes(
    db: &Database,
    candidate_id: i64,
) -> Result<Vec<CandidateNote>, AtsError> {
    db.list_notes_for_candidate(candidate_id)
        .map_err(map_db_err)
}

pub fn delete_candidate_note(db: &Database, note_id: i64) -> Result<(), AtsError> {
    db.delete_note(note_id).map_err(map_db_err)
}

/// Validate and append a timestamped note for a client account.
pub fn add_client_note(
    db: &Database,
    client_id: i64,
    content: &str,
    pinned: bool,
) -> Result<ClientNote, String> {
    let trimmed = validate_note_content(content)?;
    db.add_client_note(client_id, trimmed, pinned)
        .map_err(err_str)
}

/// Validate and update an existing client note.
pub fn update_client_note(
    db: &Database,
    note_id: i64,
    content: &str,
    pinned: bool,
) -> Result<ClientNote, String> {
    let trimmed = validate_note_content(content)?;
    db.update_client_note(note_id, trimmed, pinned)
        .map_err(err_str)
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

pub fn list_client_notes(db: &Database, client_id: i64) -> Result<Vec<ClientNote>, AtsError> {
    db.list_client_notes(client_id).map_err(map_db_err)
}

pub fn delete_client_note(db: &Database, note_id: i64) -> Result<(), AtsError> {
    db.delete_client_note(note_id).map_err(map_db_err)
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
    db.update_job_note(note_id, trimmed, pinned)
        .map_err(err_str)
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
