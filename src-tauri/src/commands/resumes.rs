use std::path::Path;

use localats_core::db::Database;
use localats_core::services::ats::{self, CandidateDetails, IngestBatchResult};
use localats_core::services::resume::{
    self, CommitIngestResult, CommitResumeItem, PreviewIngestResult, ResumePreviewItem,
};
use tauri::State;

use super::{err_str, run_db};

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
pub async fn update_candidate_resume_text(
    db: State<'_, Database>,
    candidate_id: i64,
    resume_id: i64,
    raw_text: String,
) -> Result<CandidateDetails, String> {
    run_db(db, move |db| {
        let details = ats::get_candidate_details(db, candidate_id)?
            .ok_or_else(|| "Candidate not found".to_string())?;
        if !details.resumes.iter().any(|r| r.id == resume_id) {
            return Err("Resume not found for candidate".to_string());
        }

        db.update_resume_raw_text(resume_id, &raw_text, "manual")
            .map_err(err_str)?;

        ats::get_candidate_details(db, candidate_id)?
            .ok_or_else(|| "Candidate not found".to_string())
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
