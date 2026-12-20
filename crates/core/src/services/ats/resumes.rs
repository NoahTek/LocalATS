use std::path::Path;

use serde::Serialize;

use super::{err_str, get_candidate_details, map_db_err, AtsError, CandidateDetails};
use crate::db::Database;
use crate::models::{CandidateProfile, CandidateResume};
use crate::services::resume::{
    self, CommitIngestResult, CommitResumeItem, OcrEngine, PreviewIngestResult,
};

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
