use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::{Arc, OnceLock, Weak};

use axum::body::HttpBody;
use axum::extract::{FromRequest, Multipart, Path as AxumPath, Query, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use localats_core::db::now_sync_timestamp;
use localats_core::services::job_attachments;
use localats_core::services::resume;
use localats_core::services::storage::{
    compute_file_sha256, resolve_stored_blob_path, safe_name_for_kind, storage_blob_path, FileKind,
    StorageAuditReport, StorageAuditScope, StorageItem, StorageLocation,
    StorageOrphanCleanupReport, StorageOrphanCleanupRequest, StorageSummary,
};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};
use uuid::Uuid;

use crate::common::{map_db_err, run_blocking, serve_managed_file, ApiError, ServerState};

/// Maximum allowed size for a single managed storage file upload (25 MiB).
pub(crate) const MAX_STORAGE_UPLOAD_BYTES: usize = 25 * 1024 * 1024;

type StorageLockKey = (FileKind, String);

fn storage_file_locks() -> &'static std::sync::Mutex<HashMap<StorageLockKey, Weak<AsyncMutex<()>>>>
{
    static LOCKS: OnceLock<std::sync::Mutex<HashMap<StorageLockKey, Weak<AsyncMutex<()>>>>> =
        OnceLock::new();
    LOCKS.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

async fn acquire_storage_file_lock(kind: FileKind, id: &str) -> OwnedMutexGuard<()> {
    let key = (kind, id.to_string());
    let mutex = {
        let mut map = storage_file_locks()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = map.get(&key).and_then(Weak::upgrade) {
            existing
        } else {
            let created = Arc::new(AsyncMutex::new(()));
            map.insert(key, Arc::downgrade(&created));
            if map.len() > 256 {
                map.retain(|_, v| v.strong_count() > 0);
            }
            created
        }
    };
    mutex.lock_owned().await
}

#[derive(Deserialize)]
pub(crate) struct ListStorageItemsQuery {
    kind: Option<String>,
    location: Option<String>,
}

#[derive(Deserialize, Default)]
pub(crate) struct DeleteStorageFileQuery {
    force: Option<bool>,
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
        FileKind::JobAttachment => {
            job_attachments::content_disposition_for_job_attachment(file_name)
        }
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

async fn stream_upload_to_temp_file(req: Request, tmp_path: &Path) -> Result<i64, ApiError> {
    let mut file = tokio::fs::File::create(tmp_path)
        .await
        .map_err(|e| ApiError::internal(format!("Failed to create temp upload file: {e}")))?;

    let write_res: Result<i64, ApiError> = if is_multipart(req.headers()) {
        let mut multipart = Multipart::from_request(req, &())
            .await
            .map_err(|e| ApiError::bad_request(format!("Invalid multipart payload: {e}")))?;
        let mut found = false;
        let mut written: usize = 0;
        while let Some(mut field) = multipart
            .next_field()
            .await
            .map_err(|e| ApiError::bad_request(format!("Invalid multipart field: {e}")))?
        {
            if field.file_name().is_some() || field.name() == Some("file") {
                found = true;
                while let Some(chunk) = field
                    .chunk()
                    .await
                    .map_err(|e| ApiError::bad_request(format!("Upload stream error: {e}")))?
                {
                    written = written.saturating_add(chunk.len());
                    if written > MAX_STORAGE_UPLOAD_BYTES {
                        return Err(ApiError {
                            status: StatusCode::PAYLOAD_TOO_LARGE,
                            message: "Uploaded file exceeds the 25 MiB per-file limit".to_string(),
                        });
                    }
                    file.write_all(&chunk).await.map_err(|e| {
                        ApiError::internal(format!("Failed to write upload file: {e}"))
                    })?;
                }
                break;
            }
        }
        if !found {
            return Err(ApiError::bad_request(
                "No file provided in multipart upload",
            ));
        }
        Ok(written as i64)
    } else {
        let mut body = req.into_body();
        let mut written: usize = 0;
        while let Some(frame_res) =
            std::future::poll_fn(|cx| std::pin::Pin::new(&mut body).poll_frame(cx)).await
        {
            let frame = frame_res
                .map_err(|e| ApiError::bad_request(format!("Failed to read upload body: {e}")))?;
            if let Ok(chunk) = frame.into_data() {
                written = written.saturating_add(chunk.len());
                if written > MAX_STORAGE_UPLOAD_BYTES {
                    return Err(ApiError {
                        status: StatusCode::PAYLOAD_TOO_LARGE,
                        message: "Uploaded file exceeds the 25 MiB per-file limit".to_string(),
                    });
                }
                file.write_all(&chunk)
                    .await
                    .map_err(|e| ApiError::internal(format!("Failed to write upload file: {e}")))?;
            }
        }
        Ok(written as i64)
    };

    let file_size = match write_res {
        Ok(n) => n,
        Err(err) => {
            drop(file);
            let _ = tokio::fs::remove_file(tmp_path).await;
            return Err(err);
        }
    };

    if file_size == 0 {
        drop(file);
        let _ = tokio::fs::remove_file(tmp_path).await;
        return Err(ApiError::bad_request("Uploaded file body is empty"));
    }
    if let Err(e) = file.flush().await {
        drop(file);
        let _ = tokio::fs::remove_file(tmp_path).await;
        return Err(ApiError::internal(format!(
            "Failed to flush upload file: {e}"
        )));
    }
    if let Err(e) = file.sync_all().await {
        drop(file);
        let _ = tokio::fs::remove_file(tmp_path).await;
        return Err(ApiError::internal(format!(
            "Failed to sync upload file: {e}"
        )));
    }
    drop(file);
    Ok(file_size)
}

fn redact_orphan_error(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("os error")
        || lower.contains("permission denied")
        || lower.contains("no such file or directory")
        || lower.contains('/')
        || lower.contains('\\')
    {
        eprintln!("[localats-server] Storage orphan cleanup error: {raw}");
        "Filesystem operation failed".to_string()
    } else {
        raw.to_string()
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

fn parse_local_sha256_header(headers: &HeaderMap) -> Result<Option<String>, ApiError> {
    let Some(value) = headers.get("x-localats-local-sha256") else {
        return Ok(None);
    };
    let raw = value.to_str().map_err(|_| {
        ApiError::bad_request(
            "Invalid X-LocalATS-Local-Sha256 header: expected 64 hexadecimal characters",
        )
    })?;
    let trimmed = raw.trim();
    if trimmed.len() != 64 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ApiError::bad_request(
            "Invalid X-LocalATS-Local-Sha256 header: expected 64 hexadecimal characters",
        ));
    }
    Ok(Some(trimmed.to_ascii_lowercase()))
}

fn redact_storage_path(
    path_str: &str,
    kind: FileKind,
    resume_dir: &Path,
    job_attachment_dir: &Path,
) -> String {
    let (bucket, base_dir) = match kind {
        FileKind::Resume => ("resumes", resume_dir),
        FileKind::JobAttachment => ("job_descriptions", job_attachment_dir),
    };
    let path = Path::new(path_str);
    if let Ok(rel) = path.strip_prefix(base_dir) {
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if !rel_str.is_empty() {
            return format!("{bucket}/{rel_str}");
        }
    }
    if let (Ok(canon_base), Ok(canon_path)) =
        (std::fs::canonicalize(base_dir), std::fs::canonicalize(path))
    {
        if let Ok(rel) = canon_path.strip_prefix(&canon_base) {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if !rel_str.is_empty() {
                return format!("{bucket}/{rel_str}");
            }
        }
    }
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path_str.to_string())
}

pub(crate) async fn audit_storage_files(
    State(state): State<ServerState>,
) -> Result<Json<StorageAuditReport>, ApiError> {
    let report = run_blocking(&state.db, |db| {
        let resume_dir =
            resume::get_resume_storage_dir().map_err(|e| ApiError::internal(e.to_string()))?;
        let job_attachment_dir = job_attachments::get_job_description_storage_dir()
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let mut report = db
            .audit_storage(StorageAuditScope::Server, &resume_dir, &job_attachment_dir)
            .map_err(map_db_err)?;
        for entry in &mut report.entries {
            entry.resolved_path = redact_storage_path(
                &entry.resolved_path,
                entry.kind,
                &resume_dir,
                &job_attachment_dir,
            );
        }
        for orphan in &mut report.orphaned_files {
            orphan.path =
                redact_storage_path(&orphan.path, orphan.kind, &resume_dir, &job_attachment_dir);
        }
        Ok(report)
    })
    .await?;
    Ok(Json(report))
}

pub(crate) async fn cleanup_storage_orphans(
    State(state): State<ServerState>,
    Json(payload): Json<StorageOrphanCleanupRequest>,
) -> Result<Json<StorageOrphanCleanupReport>, ApiError> {
    let report = run_blocking(&state.db, move |db| {
        let resume_dir =
            resume::get_resume_storage_dir().map_err(|e| ApiError::internal(e.to_string()))?;
        let job_attachment_dir = job_attachments::get_job_description_storage_dir()
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let mut report = db
            .delete_orphaned_storage_files(
                StorageAuditScope::Server,
                &resume_dir,
                &job_attachment_dir,
                &payload.orphans,
                payload.dry_run.unwrap_or(false),
            )
            .map_err(map_db_err)?;
        for entry in &mut report.entries {
            if let Some(err) = entry.error.as_deref() {
                entry.error = Some(redact_orphan_error(err));
            }
        }
        Ok(report)
    })
    .await?;
    Ok(Json(report))
}

struct StorageUploadGuard {
    tmp_path: Option<PathBuf>,
    backup: Option<(PathBuf, PathBuf)>,
    dest_created: Option<PathBuf>,
    file_lock: Option<OwnedMutexGuard<()>>,
}

impl StorageUploadGuard {
    fn new(tmp_path: PathBuf) -> Self {
        Self {
            tmp_path: Some(tmp_path),
            backup: None,
            dest_created: None,
            file_lock: None,
        }
    }

    fn set_file_lock(&mut self, lock: OwnedMutexGuard<()>) {
        self.file_lock = Some(lock);
    }

    fn set_backup(&mut self, backup_path: PathBuf, dest_path: PathBuf) {
        self.backup = Some((backup_path, dest_path));
    }

    fn mark_tmp_renamed(&mut self, dest_path: &Path) {
        self.tmp_path = None;
        if self.backup.is_none() {
            self.dest_created = Some(dest_path.to_path_buf());
        }
    }

    fn commit(&mut self) -> Option<PathBuf> {
        self.tmp_path = None;
        self.dest_created = None;
        self.backup.take().map(|(bp, _)| bp)
    }

    async fn rollback(&mut self) {
        if let Some(tmp) = self.tmp_path.take() {
            let _ = tokio::fs::remove_file(&tmp).await;
        }
        if let Some((bp, dest)) = self.backup.clone() {
            if let Err(restore_err) = tokio::fs::rename(&bp, &dest).await {
                eprintln!(
                    "[localats-server] Failed to restore previous blob after DB error: {restore_err}"
                );
            }
            self.backup = None;
        } else if let Some(dest) = self.dest_created.take() {
            let _ = tokio::fs::remove_file(&dest).await;
        }
    }
}

impl Drop for StorageUploadGuard {
    fn drop(&mut self) {
        let tmp_path = self.tmp_path.take();
        let backup = self.backup.take();
        let dest_created = self.dest_created.take();
        let file_lock = self.file_lock.take();
        if tmp_path.is_none() && backup.is_none() && dest_created.is_none() {
            return;
        }
        let cleanup = move || {
            let _lock = file_lock;
            if let Some(tmp) = tmp_path {
                let _ = std::fs::remove_file(&tmp);
            }
            if let Some((bp, dest)) = backup {
                if let Err(err) = std::fs::rename(&bp, &dest) {
                    eprintln!(
                        "[localats-server] Failed to restore previous blob during upload cleanup: {err}"
                    );
                }
            } else if let Some(dest) = dest_created {
                let _ = std::fs::remove_file(&dest);
            }
        };
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn_blocking(cleanup);
        } else {
            cleanup();
        }
    }
}

pub(crate) async fn upload_storage_file(
    State(state): State<ServerState>,
    AxumPath((kind_raw, id_raw)): AxumPath<(String, String)>,
    req: Request,
) -> Result<Json<StorageUploadResponse>, ApiError> {
    let kind = parse_file_kind(&kind_raw)?;
    let id = validate_file_id(&id_raw)?.to_string();
    let record = lookup_record(&state, kind, &id).await?;

    let storage_dir = storage_dir_for_kind(kind).map_err(|e| ApiError::internal(e.to_string()))?;
    let canonical_storage = tokio::fs::canonicalize(&storage_dir)
        .await
        .map_err(|e| ApiError::internal(format!("Failed to resolve storage directory: {e}")))?;
    let dest = storage_blob_path(&canonical_storage, kind, &id, &record.file_name);
    if !dest.starts_with(&canonical_storage) {
        return Err(ApiError::forbidden(
            "Target path is outside managed storage",
        ));
    }

    let tmp_path = canonical_storage.join(format!(".upload-{}.tmp", Uuid::new_v4()));
    let mut upload_guard = StorageUploadGuard::new(tmp_path.clone());
    let file_size = stream_upload_to_temp_file(req, &tmp_path).await?;

    let tmp_for_hash = tmp_path.clone();
    let sha256 = tokio::task::spawn_blocking(move || compute_file_sha256(&tmp_for_hash))
        .await
        .map_err(|e| ApiError::internal(format!("Hash worker failed: {e}")))?
        .map_err(|e| ApiError::internal(format!("Failed to hash uploaded file: {e}")))?;
    let verified_at = now_sync_timestamp();

    // Serialize finalizing this (kind, id) blob with concurrent PUT/DELETE operations.
    upload_guard.set_file_lock(acquire_storage_file_lock(kind, &id).await);

    // Preserve any existing blob on overwrite until the DB update commits.
    if tokio::fs::try_exists(&dest).await.unwrap_or(false) {
        let bp = canonical_storage.join(format!(".backup-{}.tmp", Uuid::new_v4()));
        tokio::fs::rename(&dest, &bp).await.map_err(|e| {
            ApiError::internal(format!(
                "Failed to back up existing file before overwrite: {e}"
            ))
        })?;
        upload_guard.set_backup(bp, dest.clone());
    }

    tokio::fs::rename(&tmp_path, &dest)
        .await
        .map_err(|e| ApiError::internal(format!("Failed to finalize upload file: {e}")))?;
    upload_guard.mark_tmp_renamed(&dest);

    let id_for_db = id.clone();
    let sha_for_db = sha256.clone();
    let verified_for_db = verified_at.clone();
    let db_res = run_blocking(&state.db, move |db| {
        db.mark_file_uploaded_with_size(kind, &id_for_db, &sha_for_db, &verified_for_db, file_size)
            .map_err(map_db_err)
    })
    .await;

    if let Err(err) = db_res {
        upload_guard.rollback().await;
        return Err(err);
    }

    if let Some(bp) = upload_guard.commit() {
        let _ = tokio::fs::remove_file(&bp).await;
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
    let raw_path = resolve_stored_blob_path(
        &storage_dir,
        kind,
        &id,
        &record.file_name,
        &record.file_path,
    );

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
    Query(query): Query<DeleteStorageFileQuery>,
    headers: HeaderMap,
) -> Result<Json<StorageDeleteResponse>, ApiError> {
    let kind = parse_file_kind(&kind_raw)?;
    let id = validate_file_id(&id_raw)?.to_string();
    let local_sha_header = parse_local_sha256_header(&headers)?;

    // Serialize mark + re-check + unlink with concurrent PUT/DELETE operations for this (kind, id).
    let _file_lock = acquire_storage_file_lock(kind, &id).await;

    let record = lookup_record(&state, kind, &id).await?;

    let force = query.force.unwrap_or(false);

    let id_for_db = id.clone();
    run_blocking(&state.db, move |db| {
        let item = db
            .get_storage_item(kind, &id_for_db)
            .map_err(map_db_err)?
            .ok_or_else(|| ApiError::not_found(format!("{kind} '{id_for_db}' not found")))?;

        if let Some(provided) = &local_sha_header {
            let matches = item
                .sha256
                .as_deref()
                .is_some_and(|stored| provided == &stored.trim().to_ascii_lowercase());
            if !matches {
                return Err(ApiError::conflict(
                    "X-LocalATS-Local-Sha256 does not match the stored file digest",
                ));
            }
        }

        if !item.has_local && force {
            // Require explicit ?force=true when server has_local == 0 without mutating
            // has_local = 1 on the server database.
            db.force_mark_file_remote_removed(kind, &id_for_db)
                .map_err(map_db_err)?;
            return Ok(());
        }

        db.mark_file_remote_removed(kind, &id_for_db)
            .map_err(|err| {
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

    let storage_dir = storage_dir_for_kind(kind).map_err(|e| ApiError::internal(e.to_string()))?;
    let canonical_storage = tokio::fs::canonicalize(&storage_dir)
        .await
        .map_err(|e| ApiError::internal(format!("Failed to resolve storage directory: {e}")))?;
    let managed_path = storage_blob_path(&canonical_storage, kind, &id, &record.file_name);
    if managed_path.parent() != Some(canonical_storage.as_path()) {
        return Err(ApiError::forbidden(
            "Target path is outside managed storage",
        ));
    }

    let managed_for_check = managed_path.clone();
    let storage_for_check = canonical_storage.clone();
    let id_for_check = id.clone();
    let should_unlink = run_blocking(&state.db, move |db| {
        let has_remote = db
            .get_storage_item(kind, &id_for_check)
            .map_err(map_db_err)?
            .map(|item| item.has_remote)
            .unwrap_or(false);
        if has_remote {
            // A concurrent upload restored has_remote = 1; do not unlink the new blob.
            return Ok(false);
        }
        let referenced = db
            .is_storage_path_referenced(kind, &managed_for_check, &storage_for_check, &id_for_check)
            .map_err(map_db_err)?;
        Ok(!referenced)
    })
    .await?;

    if should_unlink {
        match tokio::fs::symlink_metadata(&managed_path).await {
            Ok(meta) if !meta.file_type().is_symlink() && meta.is_file() => {
                match tokio::fs::remove_file(&managed_path).await {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        return Err(ApiError::internal(format!(
                            "Failed to delete stored file from disk: {e}"
                        )));
                    }
                }
            }
            Ok(_) => {
                return Err(ApiError::forbidden(
                    "Refusing to delete non-regular file from managed storage",
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(ApiError::internal(format!(
                    "Failed to inspect stored file before deletion: {e}"
                )));
            }
        }
    }

    Ok(Json(StorageDeleteResponse { ok: true }))
}
