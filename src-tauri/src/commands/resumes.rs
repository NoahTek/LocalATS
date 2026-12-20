use std::path::Path;

use localats_core::db::Database;
use localats_core::services::ats::{self, CandidateDetails, IngestBatchResult};
use localats_core::services::resume::{
    self, CommitIngestResult, CommitResumeItem, PreviewIngestResult, ResumePreviewItem,
};
use tauri::State;

use super::{err_str, run_db};

// Security: desktop-only IPC command; accepts raw local paths selected via the native file dialog or drag-and-drop.
#[tauri::command]
pub async fn ingest_resumes(
    db: State<'_, Database>,
    paths: Vec<String>,
) -> Result<IngestBatchResult, String> {
    run_db(db, move |db| Ok(ats::ingest_resumes(db, &paths))).await
}

// Security: desktop-only IPC command; accepts raw local paths selected via the native file dialog or drag-and-drop.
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
        if !resume::is_in_staging_dir(Path::new(&staged_path)) {
            return Err("Invalid or expired staged file reference".to_string());
        }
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
pub async fn update_candidate_resume_text(
    db: State<'_, Database>,
    candidate_id: i64,
    resume_id: i64,
    raw_text: String,
) -> Result<CandidateDetails, String> {
    run_db(db, move |db| {
        ats::update_candidate_resume_text(db, candidate_id, resume_id, &raw_text)
            .map_err(String::from)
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
        Ok(resume::commit_reviewed_resumes_checked(
            db,
            &items,
            source.as_deref(),
            job_id,
            true,
        ))
    })
    .await
}

#[tauri::command]
pub async fn open_resume_external(
    db: State<'_, Database>,
    resume_id: i64,
) -> Result<(), String> {
    run_db(db, move |db| {
        let record = db
            .get_resume_by_id(resume_id)
            .map_err(err_str)?
            .ok_or_else(|| format!("Resume #{resume_id} not found"))?;
        let storage_dir = resume::get_resume_storage_dir().map_err(err_str)?;
        let canonical_storage = storage_dir
            .canonicalize()
            .map_err(|e| format!("Failed to resolve resume storage directory: {e}"))?;
        let canonical_path = Path::new(&record.file_path)
            .canonicalize()
            .map_err(|e| format!("Failed to resolve resume path: {e}"))?;
        if !canonical_path.starts_with(&canonical_storage) {
            return Err("Refusing to open file outside managed resume storage directory".to_string());
        }
        resume::open_resume_in_external_viewer(&canonical_path).map_err(err_str)
    })
    .await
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
