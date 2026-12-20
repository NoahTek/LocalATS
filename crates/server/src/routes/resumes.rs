use std::path::{Path, PathBuf};

use axum::extract::{Multipart, Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;
use localats_core::services::ats::{self, CandidateDetails, IngestBatchResult};
use localats_core::services::files::sanitize_filename;
use localats_core::services::resume::{
    self, resolve_ocr_engine, CommitIngestResult, CommitResumeItem, OcrEngine, PreviewIngestResult,
};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::common::{
    acquire_heavy_work_permit, map_ats_err, map_db_err, run_blocking, run_heavy_blocking,
    serve_file_response, ApiError, ServerState,
};

pub(crate) const MAX_UPLOAD_BODY_BYTES: usize = 100 * 1024 * 1024;
const MAX_UPLOAD_FILE_BYTES: usize = 25 * 1024 * 1024;
const MAX_FILENAME_BYTES: usize = 255;
const ALLOWED_UPLOAD_EXTENSIONS: &[&str] = &["pdf", "doc", "docx", "rtf", "zip"];

#[derive(Deserialize)]
pub(crate) struct SetOcrEngineBody {
    engine: String,
}

#[derive(Deserialize)]
pub(crate) struct ReparseStagedBody {
    staged_path: String,
    file_name: String,
    ocr_engine: String,
}

#[derive(Deserialize)]
pub(crate) struct ReparseCandidateBody {
    ocr_engine: String,
}

#[derive(Deserialize)]
pub(crate) struct UpdateResumeTextRequest {
    raw_text: String,
}

#[derive(Deserialize)]
pub(crate) struct CommitResumesBody {
    items: Vec<CommitResumeItem>,
    source: Option<String>,
    job_id: Option<i64>,
}

pub(crate) async fn reparse_staged_resume_handler(
    State(state): State<ServerState>,
    Json(body): Json<ReparseStagedBody>,
) -> Result<Json<resume::ResumePreviewItem>, ApiError> {
    let res = run_heavy_blocking(&state.db, move |db| {
        if !resume::is_in_staging_dir(Path::new(&body.staged_path)) {
            return Err(ApiError::bad_request(
                "Invalid or expired staged file reference",
            ));
        }
        Ok(resume::reparse_staged_resume(
            &db,
            &body.staged_path,
            &body.file_name,
            &body.ocr_engine,
        ))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn reparse_candidate_resume_handler(
    State(state): State<ServerState>,
    AxumPath((candidate_id, resume_id)): AxumPath<(i64, i64)>,
    Json(body): Json<ReparseCandidateBody>,
) -> Result<Json<CandidateDetails>, ApiError> {
    let res = run_heavy_blocking(&state.db, move |db| {
        resume::reparse_candidate_resume(&db, candidate_id, resume_id, &body.ocr_engine)
            .map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_candidate_resume_text_handler(
    State(state): State<ServerState>,
    AxumPath((candidate_id, resume_id)): AxumPath<(i64, i64)>,
    Json(body): Json<UpdateResumeTextRequest>,
) -> Result<Json<CandidateDetails>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::update_candidate_resume_text(&db, candidate_id, resume_id, &body.raw_text)
            .map_err(ApiError::from)
    })
    .await?;

    Ok(Json(res))
}

pub(crate) async fn get_ocr_engine(
    State(state): State<ServerState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let engine = run_blocking(&state.db, move |db| {
        Ok(resolve_ocr_engine(&db).as_str().to_string())
    })
    .await?;
    Ok(Json(serde_json::json!({ "engine": engine })))
}

pub(crate) async fn set_ocr_engine(
    State(state): State<ServerState>,
    Json(body): Json<SetOcrEngineBody>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let parsed = OcrEngine::from_str_lossy(&body.engine);
    let engine = parsed.as_str().to_string();
    let engine_for_db = engine.clone();
    run_blocking(&state.db, move |db| {
        db.set_setting("ocr_engine", &engine_for_db)
            .map_err(map_db_err)
    })
    .await?;
    Ok(Json(serde_json::json!({ "engine": engine })))
}

pub(crate) async fn delete_candidate_resume(
    State(state): State<ServerState>,
    AxumPath(resume_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        ats::delete_candidate_resume(&db, resume_id).map_err(map_ats_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

fn has_allowed_upload_extension(name: &str) -> bool {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    ALLOWED_UPLOAD_EXTENSIONS.contains(&ext.as_str())
}
struct StagingDirGuard {
    path: Option<PathBuf>,
}

impl StagingDirGuard {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn disarm(&mut self) -> PathBuf {
        self.path.take().expect("staging dir already disarmed")
    }
}

impl Drop for StagingDirGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn_blocking(move || {
                    let _ = std::fs::remove_dir_all(path);
                });
            } else {
                let _ = std::fs::remove_dir_all(path);
            }
        }
    }
}

async fn stage_multipart_uploads(
    mut multipart: Multipart,
) -> Result<(PathBuf, Vec<String>), ApiError> {
    let batch_dir = resume::get_resume_staging_dir()
        .map_err(|e| ApiError::internal(e.to_string()))?
        .join(Uuid::new_v4().to_string());
    tokio::fs::create_dir_all(&batch_dir)
        .await
        .map_err(|e| ApiError::internal(format!("Failed to create staging dir: {e}")))?;
    let mut guard = StagingDirGuard::new(batch_dir.clone());

    let mut staged_paths = Vec::new();
    let mut index = 0usize;

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("Invalid multipart payload: {e}")))?
    {
        let Some(raw_name) = field.file_name().map(str::to_string) else {
            continue;
        };
        let safe_name = sanitize_filename(&raw_name, "resume.pdf", false);
        if !has_allowed_upload_extension(&safe_name) {
            return Err(ApiError::bad_request(format!(
                "Unsupported file type for {safe_name}. Allowed: .pdf, .doc, .docx, .rtf, .zip"
            )));
        }
        let item_dir = batch_dir.join(index.to_string());
        tokio::fs::create_dir_all(&item_dir)
            .await
            .map_err(|e| ApiError::internal(format!("Failed to create item staging dir: {e}")))?;
        let dest = item_dir.join(&safe_name);
        index += 1;

        let mut file = tokio::fs::File::create(&dest)
            .await
            .map_err(|e| ApiError::internal(format!("Failed to create staged file: {e}")))?;
        let mut written: usize = 0;

        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|e| ApiError::bad_request(format!("Upload stream error: {e}")))?
        {
            written += chunk.len();
            if written > MAX_UPLOAD_FILE_BYTES {
                return Err(ApiError::bad_request(format!(
                    "{safe_name} exceeds the 25 MB per-file limit"
                )));
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| ApiError::internal(format!("Failed to write staged file: {e}")))?;
        }
        file.flush()
            .await
            .map_err(|e| ApiError::internal(format!("Failed to flush staged file: {e}")))?;

        staged_paths.push(dest.to_string_lossy().to_string());
    }

    if staged_paths.is_empty() {
        return Err(ApiError::bad_request("No files uploaded."));
    }

    Ok((guard.disarm(), staged_paths))
}

pub(crate) async fn ingest_resumes_multipart(
    State(state): State<ServerState>,
    multipart: Multipart,
) -> Result<Json<IngestBatchResult>, ApiError> {
    let _permit = acquire_heavy_work_permit().await?;
    let (batch_dir, staged_paths) = stage_multipart_uploads(multipart).await?;
    let db = state.db.clone();
    let res = tokio::task::spawn_blocking(move || {
        let out = ats::ingest_resumes(&db, &staged_paths);
        let _ = std::fs::remove_dir_all(&batch_dir);
        Ok::<_, ApiError>(out)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))??;
    Ok(Json(res))
}

pub(crate) async fn preview_ingest_resumes_multipart(
    State(state): State<ServerState>,
    multipart: Multipart,
) -> Result<Json<PreviewIngestResult>, ApiError> {
    let _permit = acquire_heavy_work_permit().await?;
    let (batch_dir, staged_paths) = stage_multipart_uploads(multipart).await?;
    let has_zip = staged_paths
        .iter()
        .any(|p| p.to_ascii_lowercase().ends_with(".zip"));
    let db = state.db.clone();
    let res = tokio::task::spawn_blocking(move || {
        let out = resume::preview_resume_files(&db, &staged_paths);
        if has_zip && out.items.is_empty() {
            let _ = std::fs::remove_dir_all(&batch_dir);
        } else if has_zip {
            // ZIP entries are extracted into their own staging UUID directories, so raw ZIPs can be removed immediately.
            for p in &staged_paths {
                if p.to_ascii_lowercase().ends_with(".zip") {
                    let path = Path::new(p);
                    let _ = std::fs::remove_file(path);
                    if let Some(parent) = path.parent() {
                        let _ = std::fs::remove_dir(parent);
                    }
                }
            }
            let _ = std::fs::remove_dir(&batch_dir);
        }
        Ok::<_, ApiError>(out)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))??;
    Ok(Json(res))
}

pub(crate) async fn commit_ingest_resumes(
    State(state): State<ServerState>,
    Json(body): Json<CommitResumesBody>,
) -> Result<Json<CommitIngestResult>, ApiError> {
    let res = run_heavy_blocking(&state.db, move |db| {
        Ok(resume::commit_reviewed_resumes_checked(
            &db,
            &body.items,
            body.source.as_deref(),
            body.job_id,
            true,
        ))
    })
    .await?;
    Ok(Json(res))
}

fn content_disposition_for_resume(file_name: &str) -> (&'static str, &'static str) {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => ("application/pdf", "inline"),
        "docx" => (
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "attachment",
        ),
        "doc" => ("application/msword", "attachment"),
        _ => ("application/octet-stream", "attachment"),
    }
}

pub(crate) async fn serve_resume_file(
    State(state): State<ServerState>,
    AxumPath(resume_id): AxumPath<i64>,
) -> Result<Response, ApiError> {
    let record = run_blocking(&state.db, move |db| {
        db.get_resume_by_id(resume_id).map_err(map_db_err)
    })
    .await?
    .ok_or_else(|| ApiError::not_found(format!("Resume #{resume_id} not found")))?;

    let raw_path = PathBuf::from(&record.file_path);
    let canonical_path = tokio::task::spawn_blocking(move || {
        let storage_dir = resume::get_resume_storage_dir()
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let canonical_storage = std::fs::canonicalize(&storage_dir)
            .map_err(|_| ApiError::not_found("Resume file is missing from disk"))?;
        let canonical_file = std::fs::canonicalize(&raw_path)
            .map_err(|_| ApiError::not_found("Resume file is missing from disk"))?;
        if !canonical_file.starts_with(&canonical_storage) {
            return Err(ApiError::forbidden("Resume file path is outside storage directory"));
        }
        Ok::<PathBuf, ApiError>(canonical_file)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))??;

    let (content_type, disposition_type) = content_disposition_for_resume(&record.file_name);
    let safe_name = sanitize_filename(&record.file_name, "resume.pdf", false).replace('"', "");

    serve_file_response(&canonical_path, content_type, disposition_type, &safe_name).await
}
