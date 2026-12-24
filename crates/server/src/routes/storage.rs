use std::path::{Path, PathBuf};
use std::str::FromStr;

use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Bytes;
use axum::extract::{FromRequest, Multipart, Path as AxumPath, Query, Request, State};
use axum::http::{header, HeaderMap};
use axum::response::Response;
use axum::Json;
use localats_core::services::files::sanitize_filename;
use localats_core::services::job_attachments;
use localats_core::services::resume;
use localats_core::services::storage::{
    compute_bytes_sha256, FileKind, StorageItem, StorageLocation, StorageSummary,
};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::common::{map_db_err, run_blocking, serve_managed_file, ApiError, ServerState};

#[derive(Deserialize)]
pub(crate) struct ListStorageItemsQuery {
    kind: Option<String>,
    location: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct StorageUploadResponse {
    id: String,
    kind: FileKind,
    sha256: String,
    file_size: i64,
    verified_at: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct StorageDeleteResponse {
    ok: bool,
}

struct StoredRecordInfo {
    file_name: String,
    file_path: PathBuf,
}

fn utc_now_rfc3339() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs() as i64;
    let micros = dur.subsec_micros();

    let days = secs.div_euclid(86_400);
    let secs_of_day = secs.rem_euclid(86_400);
    let hour = secs_of_day / 3_600;
    let minute = (secs_of_day % 3_600) / 60;
    let second = secs_of_day % 60;

    // Howard Hinnant's civil_from_days algorithm (UTC proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };

    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{micros:06}Z")
}

fn parse_file_kind(raw: &str) -> Result<FileKind, ApiError> {
    FileKind::from_str(raw).map_err(|e| ApiError::bad_request(e.to_string()))
}

fn parse_storage_location(raw: &str) -> Result<StorageLocation, ApiError> {
    StorageLocation::from_str(raw).map_err(|e| ApiError::bad_request(e.to_string()))
}

fn validate_file_id(id: &str) -> Result<&str, ApiError> {
    let trimmed = id.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed.contains("..")
    {
        return Err(ApiError::bad_request("Invalid file id"));
    }
    Ok(trimmed)
}

fn storage_dir_for_kind(kind: FileKind) -> anyhow::Result<PathBuf> {
    match kind {
        FileKind::Resume => resume::get_resume_storage_dir(),
        FileKind::JobAttachment => job_attachments::get_job_description_storage_dir(),
    }
}

fn safe_name_for_kind(kind: FileKind, file_name: &str) -> String {
    match kind {
        FileKind::Resume => sanitize_filename(file_name, "resume.pdf", false),
        FileKind::JobAttachment => job_attachments::sanitize_job_filename(file_name),
    }
}

fn storage_blob_path(storage_dir: &Path, kind: FileKind, id: &str, file_name: &str) -> PathBuf {
    let safe_name = safe_name_for_kind(kind, file_name);
    storage_dir.join(format!("{id}_{safe_name}"))
}

fn content_disposition_for_kind(kind: FileKind, file_name: &str) -> (&'static str, &'static str) {
    match kind {
        FileKind::Resume => {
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
        FileKind::JobAttachment => job_attachments::content_disposition_for_job_attachment(file_name),
    }
}

async fn lookup_record(
    state: &ServerState,
    kind: FileKind,
    id: &str,
) -> Result<StoredRecordInfo, ApiError> {
    let id_owned = id.to_string();
    let record = run_blocking(&state.db, move |db| match kind {
        FileKind::Resume => {
            let r = db.get_resume_by_id(&id_owned).map_err(map_db_err)?;
            Ok(r.map(|x| StoredRecordInfo {
                file_name: x.file_name,
                file_path: PathBuf::from(x.file_path),
            }))
        }
        FileKind::JobAttachment => {
            let r = db.get_job_attachment(&id_owned).map_err(map_db_err)?;
            Ok(r.map(|x| StoredRecordInfo {
                file_name: x.file_name,
                file_path: PathBuf::from(x.file_path),
            }))
        }
    })
    .await?;

    record.ok_or_else(|| ApiError::not_found(format!("{kind} '{id}' not found")))
}

fn is_multipart(headers: &HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_ascii_lowercase().starts_with("multipart/form-data"))
        .unwrap_or(false)
}

async fn read_upload_bytes(req: Request) -> Result<Bytes, ApiError> {
    if is_multipart(req.headers()) {
        let mut multipart = Multipart::from_request(req, &())
            .await
            .map_err(|e| ApiError::bad_request(format!("Invalid multipart payload: {e}")))?;
        while let Some(field) = multipart
            .next_field()
            .await
            .map_err(|e| ApiError::bad_request(format!("Invalid multipart field: {e}")))?
        {
            if field.file_name().is_some() || field.name() == Some("file") {
                let data = field
                    .bytes()
                    .await
                    .map_err(|e| ApiError::bad_request(format!("Upload stream error: {e}")))?;
                return Ok(data);
            }
        }
        Err(ApiError::bad_request("No file provided in multipart upload"))
    } else {
        Bytes::from_request(req, &())
            .await
            .map_err(|e| ApiError::bad_request(format!("Failed to read upload body: {e}")))
    }
}

pub(crate) async fn list_storage_items(
    State(state): State<ServerState>,
    Query(query): Query<ListStorageItemsQuery>,
) -> Result<Json<Vec<StorageItem>>, ApiError> {
    let kind_filter = match query.kind.as_deref() {
        Some(raw) if !raw.trim().is_empty() => Some(parse_file_kind(raw)?),
        _ => None,
    };
    let location_filter = match query.location.as_deref() {
        Some(raw) if !raw.trim().is_empty() => Some(parse_storage_location(raw)?),
        _ => None,
    };
    let items = run_blocking(&state.db, move |db| {
        db.list_storage_items(kind_filter, location_filter)
            .map_err(map_db_err)
    })
    .await?;
    Ok(Json(items))
}

pub(crate) async fn get_storage_summary(
    State(state): State<ServerState>,
) -> Result<Json<StorageSummary>, ApiError> {
    let summary =
        run_blocking(&state.db, |db| db.get_storage_summary().map_err(map_db_err)).await?;
    Ok(Json(summary))
}

pub(crate) async fn upload_storage_file(
    State(state): State<ServerState>,
    AxumPath((kind_raw, id_raw)): AxumPath<(String, String)>,
    req: Request,
) -> Result<Json<StorageUploadResponse>, ApiError> {
    let kind = parse_file_kind(&kind_raw)?;
    let id = validate_file_id(&id_raw)?.to_string();
    let record = lookup_record(&state, kind, &id).await?;

    let bytes = read_upload_bytes(req).await?;
    if bytes.is_empty() {
        return Err(ApiError::bad_request("Uploaded file body is empty"));
    }

    let file_size = bytes.len() as i64;
    let sha256 = compute_bytes_sha256(&bytes);
    let verified_at = utc_now_rfc3339();

    let storage_dir = storage_dir_for_kind(kind).map_err(|e| ApiError::internal(e.to_string()))?;
    let canonical_storage = tokio::fs::canonicalize(&storage_dir)
        .await
        .map_err(|e| ApiError::internal(format!("Failed to resolve storage directory: {e}")))?;
    let dest = storage_blob_path(&canonical_storage, kind, &id, &record.file_name);
    if !dest.starts_with(&canonical_storage) {
        return Err(ApiError::forbidden("Target path is outside managed storage"));
    }

    let tmp_path = canonical_storage.join(format!(".upload-{}.tmp", Uuid::new_v4()));
    let mut file = tokio::fs::File::create(&tmp_path)
        .await
        .map_err(|e| ApiError::internal(format!("Failed to create temp upload file: {e}")))?;
    if let Err(e) = file.write_all(&bytes).await {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(ApiError::internal(format!("Failed to write upload file: {e}")));
    }
    if let Err(e) = file.flush().await {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(ApiError::internal(format!("Failed to flush upload file: {e}")));
    }
    drop(file);

    if let Err(e) = tokio::fs::rename(&tmp_path, &dest).await {
        let _ = tokio::fs::remove_file(&tmp_path).await;
        return Err(ApiError::internal(format!("Failed to finalize upload file: {e}")));
    }

    let id_for_db = id.clone();
    let sha_for_db = sha256.clone();
    let verified_for_db = verified_at.clone();
    let db_res = run_blocking(&state.db, move |db| {
        db.mark_file_uploaded(kind, &id_for_db, &sha_for_db, &verified_for_db)
            .map_err(map_db_err)
    })
    .await;

    if let Err(err) = db_res {
        let _ = tokio::fs::remove_file(&dest).await;
        return Err(err);
    }

    Ok(Json(StorageUploadResponse {
        id,
        kind,
        sha256,
        file_size,
        verified_at,
    }))
}

pub(crate) async fn download_storage_file(
    State(state): State<ServerState>,
    AxumPath((kind_raw, id_raw)): AxumPath<(String, String)>,
) -> Result<Response, ApiError> {
    let kind = parse_file_kind(&kind_raw)?;
    let id = validate_file_id(&id_raw)?.to_string();
    let record = lookup_record(&state, kind, &id).await?;

    let storage_dir = storage_dir_for_kind(kind).map_err(|e| ApiError::internal(e.to_string()))?;
    let managed_path = storage_blob_path(&storage_dir, kind, &id, &record.file_name);
    let raw_path = if tokio::fs::try_exists(&managed_path).await.unwrap_or(false) {
        managed_path
    } else {
        record.file_path
    };

    let (content_type, disposition_type) = content_disposition_for_kind(kind, &record.file_name);
    let safe_name = safe_name_for_kind(kind, &record.file_name);

    serve_managed_file(
        raw_path,
        move || storage_dir_for_kind(kind),
        "Stored file is missing from disk",
        "Stored file is outside managed storage",
        content_type,
        disposition_type,
        &safe_name,
    )
    .await
}

pub(crate) async fn delete_storage_file(
    State(state): State<ServerState>,
    AxumPath((kind_raw, id_raw)): AxumPath<(String, String)>,
) -> Result<Json<StorageDeleteResponse>, ApiError> {
    let kind = parse_file_kind(&kind_raw)?;
    let id = validate_file_id(&id_raw)?.to_string();
    let record = lookup_record(&state, kind, &id).await?;

    let id_for_db = id.clone();
    run_blocking(&state.db, move |db| {
        db.mark_file_remote_removed(kind, &id_for_db).map_err(|err| {
            let msg = err.to_string();
            let lower = msg.to_ascii_lowercase();
            if lower.contains("no local copy") {
                ApiError::conflict(msg)
            } else if lower.contains("not found") {
                ApiError::not_found(msg)
            } else {
                map_db_err(err)
            }
        })
    })
    .await?;

    if let Ok(storage_dir) = storage_dir_for_kind(kind) {
        if let Ok(canonical_storage) = tokio::fs::canonicalize(&storage_dir).await {
            let managed_path = storage_blob_path(&canonical_storage, kind, &id, &record.file_name);
            if managed_path.starts_with(&canonical_storage) {
                let _ = tokio::fs::remove_file(&managed_path).await;
            }
            if let Ok(canonical_record) = tokio::fs::canonicalize(&record.file_path).await {
                if canonical_record.starts_with(&canonical_storage)
                    && canonical_record != managed_path
                {
                    let _ = tokio::fs::remove_file(&canonical_record).await;
                }
            }
        }
    }

    Ok(Json(StorageDeleteResponse { ok: true }))
}
