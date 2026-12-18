use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::extract::{Multipart, Path as AxumPath, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use localats_core::services::ats::{self, IngestBatchResult};
use localats_core::services::resume::{
    self, resolve_ocr_engine, CommitIngestResult, CommitResumeItem, OcrEngine, PreviewIngestResult,
};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;
use uuid::Uuid;

use crate::common::{run_blocking, ApiError, ServerState};

pub(crate) const MAX_UPLOAD_BODY_BYTES: usize = 100 * 1024 * 1024;
const MAX_UPLOAD_FILE_BYTES: usize = 25 * 1024 * 1024;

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
    let db = state.db.clone();
    let res = run_blocking(move || {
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
) -> Result<impl IntoResponse, (StatusCode, String)> {
    let db = state.db.clone();
    let res = tokio::task::spawn_blocking(move || {
        resume::reparse_candidate_resume(&db, candidate_id, resume_id, &body.ocr_engine)
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(res))
}

pub(crate) async fn update_candidate_resume_text_handler(
    State(state): State<ServerState>,
    AxumPath((candidate_id, resume_id)): AxumPath<(i64, i64)>,
    Json(body): Json<UpdateResumeTextRequest>,
) -> Result<impl IntoResponse, (StatusCode, String)> {
    let db = state.db.clone();
    let res = tokio::task::spawn_blocking(move || -> Result<ats::CandidateDetails, (StatusCode, String)> {
        let details = ats::get_candidate_details(&db, candidate_id)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
            .ok_or_else(|| (StatusCode::NOT_FOUND, "Candidate not found".to_string()))?;
        if !details.resumes.iter().any(|r| r.id == resume_id) {
            return Err((
                StatusCode::NOT_FOUND,
                "Resume not found for candidate".to_string(),
            ));
        }

        db.update_resume_raw_text(resume_id, &body.raw_text, "manual")
            .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;

        let updated = ats::get_candidate_details(&db, candidate_id)
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?
            .ok_or_else(|| (StatusCode::NOT_FOUND, "Candidate not found".to_string()))?;
        Ok(updated)
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;

    Ok(Json(res))
}

pub(crate) async fn get_ocr_engine(State(state): State<ServerState>) -> impl IntoResponse {
    let engine = resolve_ocr_engine(&state.db).as_str().to_string();
    Json(serde_json::json!({ "engine": engine }))
}

pub(crate) async fn set_ocr_engine(
    State(state): State<ServerState>,
    Json(body): Json<SetOcrEngineBody>,
) -> Result<impl IntoResponse, (StatusCode, String)> {
    let parsed = OcrEngine::from_str_lossy(&body.engine);
    state
        .db
        .set_setting("ocr_engine", parsed.as_str())
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(serde_json::json!({ "engine": parsed.as_str() })))
}

pub(crate) async fn delete_candidate_resume(
    State(state): State<ServerState>,
    AxumPath(resume_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || {
        ats::delete_candidate_resume(&db, resume_id).map_err(ApiError::bad_request)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

fn sanitize_upload_filename(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("resume.pdf");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' ' | '[' | ']') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.');
    if trimmed.is_empty() {
        "resume.pdf".to_string()
    } else {
        trimmed.to_string()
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
        let safe_name = sanitize_upload_filename(&raw_name);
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
                drop(file);
                let _ = tokio::fs::remove_dir_all(&batch_dir).await;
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
        let _ = tokio::fs::remove_dir_all(&batch_dir).await;
        return Err(ApiError::bad_request("No files uploaded."));
    }

    Ok((batch_dir, staged_paths))
}

pub(crate) async fn ingest_resumes_multipart(
    State(state): State<ServerState>,
    multipart: Multipart,
) -> Result<Json<IngestBatchResult>, ApiError> {
    let (batch_dir, staged_paths) = stage_multipart_uploads(multipart).await?;
    let db = state.db.clone();
    let res = run_blocking(move || {
        let out = ats::ingest_resumes(&db, &staged_paths);
        let _ = std::fs::remove_dir_all(&batch_dir);
        Ok(out)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn preview_ingest_resumes_multipart(
    State(state): State<ServerState>,
    multipart: Multipart,
) -> Result<Json<PreviewIngestResult>, ApiError> {
    let (batch_dir, staged_paths) = stage_multipart_uploads(multipart).await?;
    let has_zip = staged_paths
        .iter()
        .any(|p| p.to_ascii_lowercase().ends_with(".zip"));
    let db = state.db.clone();
    let res = run_blocking(move || {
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
        Ok(out)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn commit_ingest_resumes(
    State(state): State<ServerState>,
    Json(body): Json<CommitResumesBody>,
) -> Result<Json<CommitIngestResult>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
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
    let db = state.db.clone();
    let record = run_blocking(move || {
        db.get_resume_by_id(resume_id)
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?
    .ok_or_else(|| ApiError::not_found(format!("Resume #{resume_id} not found")))?;

    let path = PathBuf::from(&record.file_path);
    let file = tokio::fs::File::open(&path)
        .await
        .map_err(|_| ApiError::not_found("Resume file is missing from disk"))?;

    let (content_type, disposition_type) = content_disposition_for_resume(&record.file_name);
    let safe_name = sanitize_upload_filename(&record.file_name).replace('"', "");
    let disposition = format!("{disposition_type}; filename=\"{safe_name}\"");

    let stream = ReaderStream::new(file);
    let body = Body::from_stream(stream);

    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition)
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );

    Ok((headers, body).into_response())
}
