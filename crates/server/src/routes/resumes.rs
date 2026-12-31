use std::path::{Path, PathBuf};

use axum::extract::{Multipart, Path as AxumPath, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::Json;
use localats_core::db::now_sync_timestamp;
use localats_core::services::ats::{self, CandidateDetails, IngestBatchResult};
use localats_core::services::files::sanitize_filename;
use localats_core::services::resume::{
    self, resolve_ocr_engine, CommitIngestResult, CommitResumeItem, OcrEngine, PreviewIngestResult,
};
use localats_core::services::storage::{compute_file_sha256, resolve_stored_blob_path, FileKind};
use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::common::{
    acquire_heavy_work_permit, check_staging_quota_with_limits, ensure_dir_staging_quota,
    map_db_err, mark_file_server_stored_with_retry, redact_response_error, run_blocking,
    run_heavy_blocking, serve_managed_file, ApiError, ServerState, TempDirGuard,
    MAX_STAGING_TOTAL_BYTES, MAX_STAGING_TOTAL_FILES,
};

pub(crate) const MAX_UPLOAD_BODY_BYTES: usize = 100 * 1024 * 1024;
const MAX_UPLOAD_FILE_BYTES: usize = 25 * 1024 * 1024;
const MAX_UPLOAD_FILES: usize = 50;
const MAX_MULTIPART_FIELDS: usize = 100;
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
    job_id: Option<String>,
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
    AxumPath((candidate_id, resume_id)): AxumPath<(String, String)>,
    Json(body): Json<ReparseCandidateBody>,
) -> Result<Json<CandidateDetails>, ApiError> {
    let res = run_heavy_blocking(&state.db, move |db| {
        resume::reparse_candidate_resume(&db, &candidate_id, &resume_id, &body.ocr_engine)
            .map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_candidate_resume_text_handler(
    State(state): State<ServerState>,
    AxumPath((candidate_id, resume_id)): AxumPath<(String, String)>,
    Json(body): Json<UpdateResumeTextRequest>,
) -> Result<Json<CandidateDetails>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::update_candidate_resume_text(&db, &candidate_id, &resume_id, &body.raw_text)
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
    AxumPath(resume_id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        ats::delete_candidate_resume(&db, &resume_id).map_err(ApiError::from)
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

async fn ensure_staging_quota(strict_at_limit: bool) -> Result<(u64, usize), ApiError> {
    ensure_dir_staging_quota(resume::get_resume_staging_dir, strict_at_limit).await
}

fn cleanup_staged_preview_items(items: &[resume::ResumePreviewItem]) {
    for item in items {
        let path = Path::new(&item.staged_path);
        if !resume::is_in_staging_dir(path) {
            continue;
        }
        let _ = std::fs::remove_file(path);
        if let Some(parent) = path.parent() {
            let _ = std::fs::remove_dir(parent);
            if let Some(grandparent) = parent.parent() {
                if resume::is_in_staging_dir(grandparent) {
                    let _ = std::fs::remove_dir(grandparent);
                }
            }
        }
    }
}

fn redact_error_list(errors: &mut [String]) {
    for err in errors.iter_mut() {
        *err = redact_response_error(err);
    }
}
async fn stage_multipart_uploads(
    mut multipart: Multipart,
    initial_usage: (u64, usize),
) -> Result<(PathBuf, Vec<String>), ApiError> {
    let (initial_bytes, initial_files) = initial_usage;
    let batch_dir = tokio::task::spawn_blocking(|| {
        let dir = resume::get_resume_staging_dir()
            .map_err(|e| ApiError::internal(e.to_string()))?
            .join(Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir)
            .map_err(|e| ApiError::internal(format!("Failed to create staging dir: {e}")))?;
        Ok::<PathBuf, ApiError>(dir)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))??;
    let mut guard = TempDirGuard::new(batch_dir.clone());

    let mut staged_paths = Vec::new();
    let mut index = 0usize;
    let mut field_count = 0usize;
    let mut batch_bytes: u64 = 0;

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("Invalid multipart payload: {e}")))?
    {
        field_count += 1;
        if field_count > MAX_MULTIPART_FIELDS {
            return Err(ApiError::bad_request(format!(
                "Too many multipart fields (maximum {MAX_MULTIPART_FIELDS})"
            )));
        }
        let Some(raw_name) = field.file_name().map(str::to_string) else {
            continue;
        };
        if index >= MAX_UPLOAD_FILES {
            return Err(ApiError::bad_request(format!(
                "Too many files uploaded (maximum {MAX_UPLOAD_FILES} per request)"
            )));
        }
        if initial_files.saturating_add(index.saturating_add(1)) > MAX_STAGING_TOTAL_FILES {
            return Err(ApiError::insufficient_storage(
                "Staging storage quota exceeded. Please commit or wait for pending uploads to expire and retry.",
            ));
        }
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
            written = written.saturating_add(chunk.len());
            if written > MAX_UPLOAD_FILE_BYTES {
                return Err(ApiError::bad_request(format!(
                    "{safe_name} exceeds the 25 MB per-file limit"
                )));
            }
            batch_bytes = batch_bytes.saturating_add(chunk.len() as u64);
            if initial_bytes.saturating_add(batch_bytes) > MAX_STAGING_TOTAL_BYTES {
                return Err(ApiError::insufficient_storage(
                    "Staging storage quota exceeded. Please commit or wait for pending uploads to expire and retry.",
                ));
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

/// Mark every committed resume as server-stored without short-circuiting on failure.
///
/// Logs full diagnostics on error and returns client-safe warning strings so callers
/// can surface partial failures in `errors` without discarding committed results.
fn mark_resumes_server_stored(
    db: &localats_core::db::Database,
    resumes: &[(&str, &str)],
) -> Vec<String> {
    let verified_at = now_sync_timestamp();
    let mut warnings = Vec::new();
    for &(id, file_path) in resumes {
        let sha = match compute_file_sha256(Path::new(file_path)) {
            Ok(sha) => sha,
            Err(e) => {
                eprintln!("[localats-server] Failed to hash resume {id} at {file_path}: {e}");
                warnings.push(format!(
                    "Resume {id}: saved but failed to compute storage checksum"
                ));
                continue;
            }
        };
        if let Err(e) =
            mark_file_server_stored_with_retry(db, FileKind::Resume, id, &sha, &verified_at)
        {
            eprintln!("[localats-server] Failed to mark resume {id} as server-stored: {e}");
            warnings.push(format!(
                "Resume {id}: saved but failed to mark as server-stored"
            ));
        }
    }
    warnings
}

pub(crate) async fn ingest_resumes_multipart(
    State(state): State<ServerState>,
    multipart: Multipart,
) -> Result<Json<IngestBatchResult>, ApiError> {
    let permit = acquire_heavy_work_permit().await?;
    let initial_usage = ensure_staging_quota(true).await?;
    let (batch_dir, staged_paths) = stage_multipart_uploads(multipart, initial_usage).await?;
    let mut batch_guard = TempDirGuard::new(batch_dir);
    ensure_staging_quota(false).await?;
    let batch_dir = batch_guard.disarm();
    let db = state.db.clone();
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mut inner_guard = TempDirGuard::new(batch_dir);
        let mut out = ats::ingest_resumes(&db, &staged_paths);
        let batch_dir = inner_guard.disarm();
        let _ = std::fs::remove_dir_all(&batch_dir);
        let stored: Vec<(&str, &str)> = out
            .ingested
            .iter()
            .map(|item| (item.resume.id.as_str(), item.resume.file_path.as_str()))
            .collect();
        let mark_warnings = mark_resumes_server_stored(&db, &stored);
        out.errors.extend(mark_warnings);
        redact_error_list(&mut out.errors);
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
    let permit = acquire_heavy_work_permit().await?;
    let initial_usage = ensure_staging_quota(true).await?;
    let (batch_dir, staged_paths) = stage_multipart_uploads(multipart, initial_usage).await?;
    let mut batch_guard = TempDirGuard::new(batch_dir);
    ensure_staging_quota(false).await?;
    let batch_dir = batch_guard.disarm();
    let has_zip = staged_paths
        .iter()
        .any(|p| p.to_ascii_lowercase().ends_with(".zip"));
    let db = state.db.clone();
    let res = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mut out = resume::preview_resume_files(&db, &staged_paths);
        if out.items.is_empty() {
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
        if !out.items.is_empty() {
            if let Ok(staging_dir) = resume::get_resume_staging_dir() {
                if let Err(err) = check_staging_quota_with_limits(
                    &staging_dir,
                    MAX_STAGING_TOTAL_BYTES,
                    MAX_STAGING_TOTAL_FILES,
                    false,
                ) {
                    let _ = std::fs::remove_dir_all(&batch_dir);
                    cleanup_staged_preview_items(&out.items);
                    return Err(err);
                }
            }
        }
        redact_error_list(&mut out.errors);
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
        let mut out = resume::commit_reviewed_resumes_checked(
            &db,
            &body.items,
            body.source.as_deref(),
            body.job_id.as_deref(),
            true,
        );
        let stored: Vec<(&str, &str)> = out
            .ingested
            .iter()
            .map(|item| (item.resume.id.as_str(), item.resume.file_path.as_str()))
            .collect();
        let mark_warnings = mark_resumes_server_stored(&db, &stored);
        out.errors.extend(mark_warnings);
        redact_error_list(&mut out.errors);
        Ok(out)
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
        "rtf" => ("application/rtf", "attachment"),
        _ => ("application/octet-stream", "attachment"),
    }
}

pub(crate) async fn serve_resume_file(
    State(state): State<ServerState>,
    AxumPath(resume_id): AxumPath<String>,
) -> Result<Response, ApiError> {
    let resume_id_for_db = resume_id.clone();
    let record = run_blocking(&state.db, move |db| {
        db.get_resume_by_id(&resume_id_for_db).map_err(map_db_err)
    })
    .await?
    .ok_or_else(|| ApiError::not_found(format!("Resume #{resume_id} not found")))?;

    let record_id = record.id;
    let record_file_name = record.file_name;
    let record_file_name_for_task = record_file_name.clone();
    let record_file_path = record.file_path;
    let (resolved_path, storage_dir) = tokio::task::spawn_blocking(move || {
        let storage_dir =
            resume::get_resume_storage_dir().map_err(|e| ApiError::internal(e.to_string()))?;
        let resolved_path = resolve_stored_blob_path(
            &storage_dir,
            FileKind::Resume,
            &record_id,
            &record_file_name_for_task,
            Path::new(&record_file_path),
        );
        Ok::<_, ApiError>((resolved_path, storage_dir))
    })
    .await
    .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))??;
    let (content_type, disposition_type) = content_disposition_for_resume(&record_file_name);
    let safe_name = sanitize_filename(&record_file_name, "resume.pdf", false);

    serve_managed_file(
        resolved_path,
        move || Ok(storage_dir),
        "Resume file is missing from disk",
        "Resume file path is outside storage directory",
        content_type,
        disposition_type,
        &safe_name,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use localats_core::db::Database;
    use localats_core::models::NewCandidateProfile;

    #[test]
    fn test_mark_resumes_server_stored_continues_past_failures() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open_in_memory().expect("in-memory db");
        let (profile, resume_ok, _did_submit) = db
            .create_candidate_with_resume_tx(
                &NewCandidateProfile {
                    first_name: "Alice".to_string(),
                    last_name: "Smith".to_string(),
                    email: Some("alice@example.com".to_string()),
                    phone: None,
                    linkedin_url: None,
                    current_company: None,
                    current_title: None,
                    location: None,
                    highest_education: None,
                    educations_json: None,
                    total_experience_years: None,
                    experiences_json: None,
                    additional_links_json: None,
                    certifications_json: None,
                    languages_json: None,
                    source: None,
                    tags: None,
                    notes: None,
                },
                "alice.pdf",
                &dir.path().join("alice.pdf").to_string_lossy(),
                Some(12),
                Some("Alice resume"),
                Some("text"),
                None,
            )
            .expect("create candidate");
        let ok_path = PathBuf::from(&resume_ok.file_path);
        std::fs::write(&ok_path, b"%PDF-1.4\nok!").expect("write ok pdf");
        let missing_path = dir.path().join("missing.pdf");
        let missing_path_str = missing_path.to_string_lossy().to_string();

        // First entry fails hashing, second fails DB lookup, third must still succeed.
        let warnings = mark_resumes_server_stored(
            &db,
            &[
                ("missing-file-id", &missing_path_str),
                ("missing-db-id", &resume_ok.file_path),
                (&resume_ok.id, &resume_ok.file_path),
            ],
        );
        assert_eq!(warnings.len(), 2);
        assert!(warnings[0].contains("compute storage checksum"));
        assert!(warnings[1].contains("mark as server-stored"));
        for w in &warnings {
            assert!(!w.contains('/'), "warning must not leak server paths: {w}");
        }

        let item = db
            .get_storage_item(FileKind::Resume, &resume_ok.id)
            .expect("get storage item")
            .expect("resume storage item exists");
        assert!(item.has_remote);
        assert!(!item.has_local);
        assert_eq!(profile.email.as_deref(), Some("alice@example.com"));
    }

    #[test]
    fn test_redact_error_list() {
        let mut errors = vec![
            "/tmp/staging/batch/0/cv.pdf: No such file or directory (os error 2)".to_string(),
            "cv.pdf: exceeds 25 MB limit".to_string(),
        ];
        redact_error_list(&mut errors);
        assert_eq!(
            errors,
            vec![
                "cv.pdf: File operation failed".to_string(),
                "cv.pdf: exceeds 25 MB limit".to_string(),
            ]
        );
    }
}
