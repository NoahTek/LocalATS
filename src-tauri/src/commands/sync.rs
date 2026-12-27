use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use localats_core::db::Database;
use localats_core::models::sync::{SyncConflictRecord, SyncTable};
use localats_core::services::job_attachments::get_job_description_storage_dir;
use localats_core::services::resume::get_resume_storage_dir;
use localats_core::services::storage::{
    compute_file_sha256, resolve_stored_blob_path, storage_blob_path, validate_file_id, FileKind,
    OrphanFileTarget, StorageAuditReport, StorageAuditScope, StorageAuditStatus, StorageItem,
    StorageLocation, StorageRepairEntry, StorageRepairOutcome, StorageRepairReport, StorageSummary,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::sync::client::SyncClient;
use crate::sync::config::{
    load_auth_token, load_sync_config, load_sync_config_without_token,
    update_sync_config_and_token, validate_sync_config_inputs, DefaultStorageMode, SyncConfig,
    TokenUpdate,
};
use crate::sync::worker::{
    managed_download_path, normalize_server_url, remove_local_file_if_exists,
    resolve_local_file_record, run_sync_cycle, SyncManager,
};
use crate::sync::SyncRuntimeStatus;

use super::{err_str, run_db};

/// Reference to a single managed file (resume or job attachment) for bulk actions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkFileRef {
    pub kind: FileKind,
    pub id: String,
}

/// Entry skipped during a bulk file action (already in desired state or not eligible).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkSkip {
    pub kind: FileKind,
    pub id: String,
    pub reason: String,
}

/// Entry that failed during a bulk file action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkError {
    pub kind: FileKind,
    pub id: String,
    pub error: String,
}

/// Per-item summary returned by bulk storage commands.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkFileResult {
    pub succeeded: Vec<String>,
    pub skipped: Vec<BulkSkip>,
    pub failed: Vec<BulkError>,
}

impl BulkFileResult {
    fn skip(&mut self, file_ref: &BulkFileRef, reason: impl Into<String>) {
        self.skipped.push(BulkSkip {
            kind: file_ref.kind,
            id: file_ref.id.clone(),
            reason: reason.into(),
        });
    }

    fn fail(&mut self, file_ref: &BulkFileRef, error: impl Into<String>) {
        self.failed.push(BulkError {
            kind: file_ref.kind,
            id: file_ref.id.clone(),
            error: error.into(),
        });
    }
}

type DestOverrideFn = dyn Fn(FileKind, &str, &str) -> anyhow::Result<PathBuf> + Send + Sync;

/// Diagnostic payload returned by `test_server_connection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerConnectionTestResult {
    pub server_seq: i64,
    pub pending_local_changes: usize,
}

fn index_storage_items(db: &Database) -> Result<HashMap<(FileKind, String), StorageItem>, String> {
    let items = db.list_storage_items(None, None).map_err(err_str)?;
    Ok(items
        .into_iter()
        .map(|item| ((item.kind, item.id.clone()), item))
        .collect())
}

async fn build_sync_client_from_config() -> Result<SyncClient, String> {
    let cfg = tauri::async_runtime::spawn_blocking(|| load_sync_config().map_err(err_str))
        .await
        .map_err(|e| e.to_string())??;
    if cfg.server_url.trim().is_empty() {
        return Err("Sync server URL is not configured".to_string());
    }
    SyncClient::from_config(&cfg).map_err(err_str)
}

/// Input payload accepted by `save_sync_config`.
///
/// Leaves `last_sync_seq` and `last_synced_at` untouched so saving settings cannot
/// clobber concurrent background worker cursor updates.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct SaveSyncConfigRequest {
    pub enabled: bool,
    pub server_url: String,
    /// When `Some(non_empty)`, stores/replaces the bearer token.
    /// When `None` or empty/whitespace (and `clear_auth_token` is not `true`),
    /// preserves the currently stored token.
    #[serde(default)]
    pub auth_token: Option<String>,
    /// When `Some(true)`, deletes the stored bearer token from the keychain/fallback file.
    #[serde(default)]
    pub clear_auth_token: Option<bool>,
    #[serde(default)]
    pub device_id: Option<String>,
    pub sync_interval_secs: u64,
    pub default_storage_mode: DefaultStorageMode,
}

/// Redacted sync configuration view returned to the WebView.
///
/// Never exposes the raw bearer `auth_token`; reports `has_auth_token` instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SyncConfigView {
    pub enabled: bool,
    pub server_url: String,
    pub has_auth_token: bool,
    pub device_id: String,
    pub sync_interval_secs: u64,
    pub default_storage_mode: DefaultStorageMode,
    pub last_sync_seq: i64,
    pub last_synced_at: Option<String>,
}

impl SyncConfigView {
    fn from_config(cfg: SyncConfig, has_token: bool) -> Self {
        Self {
            enabled: cfg.enabled,
            server_url: cfg.server_url,
            has_auth_token: has_token,
            device_id: cfg.device_id,
            sync_interval_secs: cfg.sync_interval_secs,
            default_storage_mode: cfg.default_storage_mode,
            last_sync_seq: cfg.last_sync_seq,
            last_synced_at: cfg.last_synced_at,
        }
    }
}

#[tauri::command]
pub async fn get_sync_config() -> Result<SyncConfigView, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let cfg = load_sync_config().map_err(err_str)?;
        let has_token = cfg
            .auth_token
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());
        Ok(SyncConfigView::from_config(cfg, has_token))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn save_sync_config(
    manager: State<'_, SyncManager>,
    config: SaveSyncConfigRequest,
) -> Result<SyncConfigView, String> {
    let saved = tauri::async_runtime::spawn_blocking(move || -> Result<SyncConfigView, String> {
        let trimmed_url = config.server_url.trim().to_string();
        validate_sync_config_inputs(&trimmed_url, config.sync_interval_secs).map_err(err_str)?;

        let token_update = if config.clear_auth_token == Some(true) {
            TokenUpdate::Clear
        } else if let Some(tok) = config
            .auth_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            TokenUpdate::Set(tok)
        } else {
            TokenUpdate::Keep
        };

        let (updated, has_token) = update_sync_config_and_token(token_update, |cfg| {
            cfg.enabled = config.enabled;
            cfg.server_url = trimmed_url;
            if let Some(ref device_id) = config.device_id {
                let trimmed = device_id.trim();
                if !trimmed.is_empty() {
                    cfg.device_id = trimmed.to_string();
                }
            }
            cfg.sync_interval_secs = config.sync_interval_secs;
            cfg.default_storage_mode = config.default_storage_mode;
            // Intentionally preserve cfg.last_sync_seq and cfg.last_synced_at so
            // saving settings never clobbers worker.rs cursor updates.
            true
        })
        .map_err(err_str)?;

        Ok(SyncConfigView::from_config(updated, has_token))
    })
    .await
    .map_err(|e| e.to_string())??;

    manager.trigger();
    Ok(saved)
}

fn should_reuse_stored_token(saved_url: Option<&str>, target_url: &str) -> bool {
    let target = normalize_server_url(target_url);
    if target.is_empty() {
        return false;
    }
    saved_url
        .map(normalize_server_url)
        .filter(|s| !s.is_empty())
        .is_some_and(|saved| saved == target)
}

#[tauri::command]
pub async fn test_server_connection(
    server_url: String,
    auth_token: Option<String>,
) -> Result<ServerConnectionTestResult, String> {
    let resolved_token = match auth_token
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
    {
        Some(token) => Some(token),
        None => {
            let target_url = server_url.clone();
            tauri::async_runtime::spawn_blocking(move || -> Result<Option<String>, String> {
                let cfg = load_sync_config_without_token().map_err(err_str)?;
                if should_reuse_stored_token(Some(cfg.server_url.as_str()), &target_url) {
                    load_auth_token().map_err(err_str)
                } else {
                    Ok(None)
                }
            })
            .await
            .map_err(|e| e.to_string())??
        }
    };
    let client = SyncClient::new(&server_url, resolved_token).map_err(err_str)?;
    client.health_check().await.map_err(err_str)?;
    let status = client.get_status().await.map_err(err_str)?;
    Ok(ServerConnectionTestResult {
        server_seq: status.server_seq,
        pending_local_changes: status.pending_local_changes,
    })
}

#[tauri::command]
pub async fn list_sync_conflicts(
    db: State<'_, Database>,
) -> Result<Vec<SyncConflictRecord>, String> {
    run_db(db, |db| db.list_sync_conflicts().map_err(err_str)).await
}

#[tauri::command]
pub async fn retry_sync_conflict(
    db: State<'_, Database>,
    manager: State<'_, SyncManager>,
    table: SyncTable,
    record_id: String,
) -> Result<bool, String> {
    let retried = run_db(db, move |db| {
        db.retry_sync_conflict(table, &record_id).map_err(err_str)
    })
    .await?;
    if retried {
        manager.trigger();
    }
    Ok(retried)
}

#[tauri::command]
pub async fn trigger_sync_now(
    app: AppHandle,
    db: State<'_, Database>,
) -> Result<SyncRuntimeStatus, String> {
    let config = tauri::async_runtime::spawn_blocking(|| load_sync_config().map_err(err_str))
        .await
        .map_err(|e| e.to_string())??;
    Ok(run_sync_cycle(&app, db.inner(), &config).await)
}

#[tauri::command]
pub async fn get_sync_status(manager: State<'_, SyncManager>) -> Result<SyncRuntimeStatus, String> {
    Ok(manager.status())
}

#[tauri::command]
pub async fn list_storage_items(
    db: State<'_, Database>,
    kind: Option<FileKind>,
    location: Option<StorageLocation>,
) -> Result<Vec<StorageItem>, String> {
    run_db(db, move |db| {
        db.list_storage_items(kind, location).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn get_storage_summary(db: State<'_, Database>) -> Result<StorageSummary, String> {
    run_db(db, |db| db.get_storage_summary().map_err(err_str)).await
}

#[tauri::command]
pub async fn audit_local_storage(db: State<'_, Database>) -> Result<StorageAuditReport, String> {
    run_db(db, |db| {
        let resume_dir = get_resume_storage_dir().map_err(err_str)?;
        let att_dir = get_job_description_storage_dir().map_err(err_str)?;
        db.audit_storage(StorageAuditScope::Local, &resume_dir, &att_dir)
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn audit_server_storage() -> Result<StorageAuditReport, String> {
    let client = build_sync_client_from_config().await?;
    client.audit_remote_storage().await.map_err(err_str)
}

/// Core implementation for `bulk_backup_files`, testable with any `SyncClient`.
pub(crate) async fn run_bulk_backup(
    db: &Database,
    client: &SyncClient,
    items: &[BulkFileRef],
) -> Result<BulkFileResult, String> {
    let db_idx = db.clone();
    let index = tauri::async_runtime::spawn_blocking(move || index_storage_items(&db_idx))
        .await
        .map_err(|e| e.to_string())??;

    let mut result = BulkFileResult::default();
    for file_ref in items {
        let key = (file_ref.kind, file_ref.id.clone());
        let Some(meta) = index.get(&key) else {
            result.fail(
                file_ref,
                format!("{} '{}' not found", file_ref.kind, file_ref.id),
            );
            continue;
        };

        if meta.has_remote {
            result.skip(file_ref, "Already backed up on server");
            continue;
        }
        if !meta.has_local {
            result.skip(file_ref, "No local copy available to upload");
            continue;
        }

        let db_path = db.clone();
        let kind = file_ref.kind;
        let id = file_ref.id.clone();
        let prep =
            tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<(PathBuf, String)> {
                let (_, path) = resolve_local_file_record(&db_path, kind, &id)?;
                if !path.exists() {
                    anyhow::bail!("Local file not found at {:?}", path);
                }
                let sha = compute_file_sha256(&path)?;
                db_path.mark_file_pending_upload(kind, &id, &sha)?;
                Ok((path, sha))
            })
            .await
            .map_err(|e| e.to_string())?;

        let (file_path, local_sha) = match prep {
            Ok(pair) => pair,
            Err(err) => {
                result.fail(file_ref, err.to_string());
                continue;
            }
        };

        let uploaded = match client
            .upload_file(file_ref.kind, &file_ref.id, &file_path, &local_sha)
            .await
        {
            Ok(resp) => resp,
            Err(err) => {
                result.fail(file_ref, err.to_string());
                continue;
            }
        };

        let db_mark = db.clone();
        let id_mark = file_ref.id.clone();
        let sha_mark = uploaded.sha256;
        let verified_at = uploaded.verified_at;
        let mark_res = tauri::async_runtime::spawn_blocking(move || {
            db_mark.mark_file_uploaded(kind, &id_mark, &sha_mark, &verified_at)
        })
        .await
        .map_err(|e| e.to_string())?;

        match mark_res {
            Ok(()) => result.succeeded.push(file_ref.id.clone()),
            Err(err) => result.fail(file_ref, err.to_string()),
        }
    }

    Ok(result)
}

#[tauri::command]
pub async fn bulk_backup_files(
    db: State<'_, Database>,
    manager: State<'_, SyncManager>,
    items: Vec<BulkFileRef>,
) -> Result<BulkFileResult, String> {
    let _guard = manager.cycle_lock().lock().await;
    let client = build_sync_client_from_config().await?;
    run_bulk_backup(db.inner(), &client, &items).await
}

/// Core implementation for `bulk_download_files`, testable with any `SyncClient`.
pub(crate) async fn run_bulk_download(
    db: &Database,
    client: &SyncClient,
    items: &[BulkFileRef],
    dest_override_fn: Option<&DestOverrideFn>,
) -> Result<BulkFileResult, String> {
    let db_idx = db.clone();
    let index = tauri::async_runtime::spawn_blocking(move || index_storage_items(&db_idx))
        .await
        .map_err(|e| e.to_string())??;

    let mut result = BulkFileResult::default();
    for file_ref in items {
        let key = (file_ref.kind, file_ref.id.clone());
        let Some(meta) = index.get(&key) else {
            result.fail(
                file_ref,
                format!("{} '{}' not found", file_ref.kind, file_ref.id),
            );
            continue;
        };

        if !meta.has_remote {
            result.skip(file_ref, "No remote copy available to download");
            continue;
        }

        if meta.has_local {
            let db_chk = db.clone();
            let kind = file_ref.kind;
            let id = file_ref.id.clone();
            let exists = tauri::async_runtime::spawn_blocking(move || {
                resolve_local_file_record(&db_chk, kind, &id)
                    .map(|(_, p)| p.exists())
                    .unwrap_or(false)
            })
            .await
            .unwrap_or(false);
            if exists {
                result.skip(file_ref, "Local copy already exists");
                continue;
            }
        }

        let dest = match dest_override_fn {
            Some(f) => f(file_ref.kind, &file_ref.id, &meta.file_name),
            None => {
                let kind = file_ref.kind;
                let id = file_ref.id.clone();
                let name = meta.file_name.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    managed_download_path(kind, &id, &name)
                })
                .await
                .map_err(|e| e.to_string())?
            }
        };
        let dest_path = match dest {
            Ok(p) => p,
            Err(err) => {
                result.fail(file_ref, err.to_string());
                continue;
            }
        };

        let bytes_len = match client
            .download_file(file_ref.kind, &file_ref.id, &dest_path)
            .await
        {
            Ok(n) => n,
            Err(err) => {
                result.fail(file_ref, err.to_string());
                continue;
            }
        };

        let expected_sha = normalize_expected_sha(meta.sha256.as_deref());
        let db_mark = db.clone();
        let kind = file_ref.kind;
        let id = file_ref.id.clone();
        let dest_for_hash = dest_path.clone();
        let mark_res = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<()> {
            let actual_sha = compute_file_sha256(&dest_for_hash)?;
            if let Some(expected) = expected_sha {
                if actual_sha != expected {
                    let _ = fs::remove_file(&dest_for_hash);
                    anyhow::bail!(
                        "SHA-256 mismatch after download: expected {expected}, got {actual_sha}"
                    );
                }
            }
            let path_str = dest_for_hash.to_string_lossy().into_owned();
            db_mark.mark_file_local_present(kind, &id, &path_str, bytes_len as i64, &actual_sha)
        })
        .await
        .map_err(|e| e.to_string())?;

        match mark_res {
            Ok(()) => result.succeeded.push(file_ref.id.clone()),
            Err(err) => result.fail(file_ref, err.to_string()),
        }
    }

    Ok(result)
}

#[tauri::command]
pub async fn bulk_download_files(
    db: State<'_, Database>,
    manager: State<'_, SyncManager>,
    items: Vec<BulkFileRef>,
) -> Result<BulkFileResult, String> {
    let _guard = manager.cycle_lock().lock().await;
    let client = build_sync_client_from_config().await?;
    run_bulk_download(db.inner(), &client, &items, None).await
}

/// Core implementation for `bulk_remove_local_files`, enforcing the last-copy guard
/// via `Database::mark_file_local_removed` before deleting the file on disk.
pub(crate) fn run_bulk_remove_local(
    db: &Database,
    items: &[BulkFileRef],
) -> Result<BulkFileResult, String> {
    let index = index_storage_items(db)?;
    let mut result = BulkFileResult::default();

    for file_ref in items {
        let key = (file_ref.kind, file_ref.id.clone());
        let Some(meta) = index.get(&key) else {
            result.fail(
                file_ref,
                format!("{} '{}' not found", file_ref.kind, file_ref.id),
            );
            continue;
        };

        if !meta.has_local {
            result.skip(file_ref, "Local copy already removed");
            continue;
        }

        let (_, local_path) = match resolve_local_file_record(db, file_ref.kind, &file_ref.id) {
            Ok(rec) => rec,
            Err(err) => {
                result.fail(file_ref, err.to_string());
                continue;
            }
        };

        // Enforce last-copy guard in SQLite BEFORE removing the disk file.
        if let Err(err) = db.mark_file_local_removed(file_ref.kind, &file_ref.id) {
            result.fail(file_ref, err.to_string());
            continue;
        }

        if let Err(err) = remove_local_file_if_exists(&local_path) {
            result.fail(
                file_ref,
                format!(
                    "Database record marked local copy removed, but deleting {:?} failed ({err}). Run a storage audit to reconcile.",
                    local_path
                ),
            );
            continue;
        }

        result.succeeded.push(file_ref.id.clone());
    }

    Ok(result)
}

#[tauri::command]
pub async fn bulk_remove_local_files(
    db: State<'_, Database>,
    manager: State<'_, SyncManager>,
    items: Vec<BulkFileRef>,
) -> Result<BulkFileResult, String> {
    let _guard = manager.cycle_lock().lock().await;
    run_db(db, move |db| run_bulk_remove_local(db, &items)).await
}

/// Core implementation for `bulk_remove_remote_files`, enforcing the last-copy guard
/// both locally and via the server's `DELETE /api/storage/files/{kind}/{id}` endpoint.
pub(crate) async fn run_bulk_remove_remote(
    db: &Database,
    client: &SyncClient,
    items: &[BulkFileRef],
) -> Result<BulkFileResult, String> {
    let db_idx = db.clone();
    let index = tauri::async_runtime::spawn_blocking(move || index_storage_items(&db_idx))
        .await
        .map_err(|e| e.to_string())??;

    let mut result = BulkFileResult::default();
    for file_ref in items {
        let key = (file_ref.kind, file_ref.id.clone());
        let Some(meta) = index.get(&key) else {
            result.fail(
                file_ref,
                format!("{} '{}' not found", file_ref.kind, file_ref.id),
            );
            continue;
        };

        if !meta.has_remote {
            result.skip(file_ref, "No remote copy exists");
            continue;
        }

        if !meta.has_local {
            result.fail(
                file_ref,
                format!(
                    "Cannot remove remote copy of {} '{}': no local copy exists",
                    file_ref.kind, file_ref.id
                ),
            );
            continue;
        }

        let db_sha = db.clone();
        let kind = file_ref.kind;
        let id = file_ref.id.clone();
        let local_sha =
            tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<Option<String>> {
                let (_, path) = resolve_local_file_record(&db_sha, kind, &id)?;
                if !path.exists() {
                    return Ok(None);
                }
                Ok(Some(compute_file_sha256(&path)?))
            })
            .await
            .map_err(|e| e.to_string())?;

        let local_sha = match local_sha {
            Ok(Some(sha)) => sha,
            Ok(None) => {
                result.fail(
                    file_ref,
                    format!(
                        "Cannot remove remote copy of {} '{}': local file is missing on disk",
                        file_ref.kind, file_ref.id
                    ),
                );
                continue;
            }
            Err(err) => {
                result.fail(file_ref, err.to_string());
                continue;
            }
        };

        if let Err(err) = client
            .delete_remote_file(file_ref.kind, &file_ref.id, Some(local_sha.as_str()), true)
            .await
        {
            result.fail(file_ref, err.to_string());
            continue;
        }

        let db_mark = db.clone();
        let kind = file_ref.kind;
        let id = file_ref.id.clone();
        let mark_res = tauri::async_runtime::spawn_blocking(move || {
            db_mark.mark_file_remote_removed(kind, &id)
        })
        .await
        .map_err(|e| e.to_string())?;

        match mark_res {
            Ok(()) => result.succeeded.push(file_ref.id.clone()),
            Err(err) => result.fail(file_ref, err.to_string()),
        }
    }

    Ok(result)
}

#[tauri::command]
pub async fn bulk_remove_remote_files(
    db: State<'_, Database>,
    manager: State<'_, SyncManager>,
    items: Vec<BulkFileRef>,
) -> Result<BulkFileResult, String> {
    let _guard = manager.cycle_lock().lock().await;
    let client = build_sync_client_from_config().await?;
    run_bulk_remove_remote(db.inner(), &client, &items).await
}

fn push_repair_entry(report: &mut StorageRepairReport, entry: StorageRepairEntry) {
    match entry.outcome {
        StorageRepairOutcome::Repaired => report.repaired.push(entry),
        StorageRepairOutcome::Skipped => report.skipped.push(entry),
        StorageRepairOutcome::Unrepairable => report.unrepairable.push(entry),
        StorageRepairOutcome::Failed => report.failed.push(entry),
    }
}

fn repair_temp_path(dir: &Path, id: &str) -> Result<PathBuf, String> {
    let valid_id = validate_file_id(id).map_err(err_str)?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Ok(dir.join(format!(
        ".repair_{valid_id}_{}_{nanos}.tmp",
        std::process::id()
    )))
}

fn normalize_expected_sha(sha: Option<&str>) -> Option<String> {
    sha.map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
}

fn verify_file_size_and_sha(
    path: &Path,
    actual_size: i64,
    expected_size: i64,
    expected_sha: Option<&str>,
    label: &str,
    hash_error_outcome: StorageRepairOutcome,
) -> Result<String, (StorageRepairOutcome, String)> {
    if expected_size > 0 && actual_size != expected_size {
        return Err((
            StorageRepairOutcome::Unrepairable,
            format!(
                "{label} size mismatch: expected {expected_size} bytes, got {actual_size} bytes"
            ),
        ));
    }
    let actual_sha = compute_file_sha256(path).map_err(|e| {
        (
            hash_error_outcome,
            format!("Failed to hash {label} {:?}: {e}", path),
        )
    })?;
    if let Some(exp) = expected_sha {
        if actual_sha != exp {
            return Err((
                StorageRepairOutcome::Unrepairable,
                format!("{label} SHA-256 mismatch: expected {exp}, got {actual_sha}"),
            ));
        }
    }
    Ok(actual_sha)
}

async fn repair_local_storage(
    db: &Database,
    client: &SyncClient,
    resume_dir: &Path,
    att_dir: &Path,
    delete_orphans: bool,
    report: &mut StorageRepairReport,
) -> Result<(), String> {
    let db_audit = db.clone();
    let rdir = resume_dir.to_path_buf();
    let adir = att_dir.to_path_buf();
    let local_audit = tauri::async_runtime::spawn_blocking(move || {
        db_audit
            .audit_storage(StorageAuditScope::Local, &rdir, &adir)
            .map_err(err_str)
    })
    .await
    .map_err(|e| e.to_string())??;

    for entry in local_audit.entries {
        if entry.status == StorageAuditStatus::Present {
            continue;
        }
        let valid_id = match validate_file_id(&entry.id) {
            Ok(id) => id.to_string(),
            Err(err) => {
                report.unrepairable.push(StorageRepairEntry {
                    kind: entry.kind,
                    id: Some(entry.id),
                    file_name: entry.file_name,
                    scope: StorageAuditScope::Local,
                    action: "download_from_server".to_string(),
                    reason: Some(format!("Invalid file id: {err}")),
                    outcome: StorageRepairOutcome::Unrepairable,
                    error: None,
                });
                continue;
            }
        };
        let target_dir = match entry.kind {
            FileKind::Resume => resume_dir,
            FileKind::JobAttachment => att_dir,
        };
        let target_path = storage_blob_path(target_dir, entry.kind, &valid_id, &entry.file_name);
        let tmp_path = match repair_temp_path(target_dir, &valid_id) {
            Ok(path) => path,
            Err(err) => {
                report.unrepairable.push(StorageRepairEntry {
                    kind: entry.kind,
                    id: Some(valid_id),
                    file_name: entry.file_name,
                    scope: StorageAuditScope::Local,
                    action: "download_from_server".to_string(),
                    reason: Some(err),
                    outcome: StorageRepairOutcome::Unrepairable,
                    error: None,
                });
                continue;
            }
        };

        let dl_size = match client.download_file(entry.kind, &entry.id, &tmp_path).await {
            Ok(n) => n as i64,
            Err(err) => {
                let _ = fs::remove_file(&tmp_path);
                report.unrepairable.push(StorageRepairEntry {
                    kind: entry.kind,
                    id: Some(entry.id),
                    file_name: entry.file_name,
                    scope: StorageAuditScope::Local,
                    action: "download_from_server".to_string(),
                    reason: Some(format!("Failed to download from server: {err}")),
                    outcome: StorageRepairOutcome::Unrepairable,
                    error: None,
                });
                continue;
            }
        };

        let expected_size = entry.expected_size;
        let expected_sha = normalize_expected_sha(entry.expected_sha256.as_deref());
        let db_mark = db.clone();
        let kind = entry.kind;
        let id = entry.id.clone();
        let file_name = entry.file_name.clone();
        let tmp_for_verify = tmp_path.clone();
        let target_for_rename = target_path.clone();

        let verify_and_install = tauri::async_runtime::spawn_blocking(
            move || -> Result<(), (StorageRepairOutcome, String)> {
                let actual_sha = match verify_file_size_and_sha(
                    &tmp_for_verify,
                    dl_size,
                    expected_size,
                    expected_sha.as_deref(),
                    "Downloaded file",
                    StorageRepairOutcome::Failed,
                ) {
                    Ok(sha) => sha,
                    Err(err) => {
                        let _ = fs::remove_file(&tmp_for_verify);
                        return Err(err);
                    }
                };

                if let Some(parent) = target_for_rename.parent() {
                    if let Err(e) = fs::create_dir_all(parent) {
                        let _ = fs::remove_file(&tmp_for_verify);
                        return Err((
                            StorageRepairOutcome::Failed,
                            format!("Failed to create target directory {:?}: {e}", parent),
                        ));
                    }
                }
                if let Err(e) = fs::rename(&tmp_for_verify, &target_for_rename) {
                    let _ = fs::remove_file(&tmp_for_verify);
                    return Err((
                        StorageRepairOutcome::Failed,
                        format!(
                            "Failed to move repaired file into {:?}: {e}",
                            target_for_rename
                        ),
                    ));
                }

                let path_str = target_for_rename.to_string_lossy().into_owned();
                db_mark
                    .mark_file_local_present(kind, &id, &path_str, dl_size, &actual_sha)
                    .map_err(|e| {
                        (
                            StorageRepairOutcome::Failed,
                            format!("Failed to update database record: {e}"),
                        )
                    })?;
                Ok(())
            },
        )
        .await
        .map_err(|e| e.to_string())?;

        match verify_and_install {
            Ok(()) => report.repaired.push(StorageRepairEntry {
                kind,
                id: Some(entry.id),
                file_name,
                scope: StorageAuditScope::Local,
                action: "download_from_server".to_string(),
                reason: None,
                outcome: StorageRepairOutcome::Repaired,
                error: None,
            }),
            Err((outcome, msg)) => {
                let (reason, error) = match outcome {
                    StorageRepairOutcome::Unrepairable => (Some(msg), None),
                    _ => (None, Some(msg)),
                };
                push_repair_entry(
                    report,
                    StorageRepairEntry {
                        kind,
                        id: Some(entry.id),
                        file_name,
                        scope: StorageAuditScope::Local,
                        action: "download_from_server".to_string(),
                        reason,
                        outcome,
                        error,
                    },
                );
            }
        }
    }

    if !local_audit.orphaned_files.is_empty() {
        if delete_orphans {
            let targets: Vec<OrphanFileTarget> = local_audit
                .orphaned_files
                .into_iter()
                .map(|o| OrphanFileTarget {
                    kind: o.kind,
                    file_name: o.file_name,
                })
                .collect();
            let db_clean = db.clone();
            let rdir = resume_dir.to_path_buf();
            let adir = att_dir.to_path_buf();
            let cleanup = tauri::async_runtime::spawn_blocking(move || {
                db_clean
                    .delete_orphaned_storage_files(
                        StorageAuditScope::Local,
                        &rdir,
                        &adir,
                        &targets,
                        false,
                    )
                    .map_err(err_str)
            })
            .await
            .map_err(|e| e.to_string())??;
            for entry in cleanup.entries {
                push_repair_entry(report, entry);
            }
        } else {
            for orphan in local_audit.orphaned_files {
                report.skipped.push(StorageRepairEntry {
                    kind: orphan.kind,
                    id: None,
                    file_name: orphan.file_name,
                    scope: StorageAuditScope::Local,
                    action: "delete_orphan".to_string(),
                    reason: Some("Orphan deletion not selected".to_string()),
                    outcome: StorageRepairOutcome::Skipped,
                    error: None,
                });
            }
        }
    }

    Ok(())
}

async fn repair_server_storage(
    db: &Database,
    client: &SyncClient,
    resume_dir: &Path,
    att_dir: &Path,
    delete_orphans: bool,
    fail_soft: bool,
    report: &mut StorageRepairReport,
) -> Result<(), String> {
    let server_audit = match client.audit_remote_storage().await {
        Ok(audit) => audit,
        Err(e) if fail_soft => {
            report.failed.push(StorageRepairEntry {
                kind: FileKind::Resume,
                id: None,
                file_name: "(server audit)".to_string(),
                scope: StorageAuditScope::Server,
                action: "audit_server".to_string(),
                reason: Some(
                    "Remote server audit failed (ensure localats-server is rebuilt/restarted)"
                        .to_string(),
                ),
                outcome: StorageRepairOutcome::Failed,
                error: Some(err_str(e)),
            });
            return Ok(());
        }
        Err(e) => return Err(err_str(e)),
    };

    for entry in server_audit.entries {
        if entry.status == StorageAuditStatus::Present {
            continue;
        }
        let valid_id = match validate_file_id(&entry.id) {
            Ok(id) => id.to_string(),
            Err(err) => {
                report.unrepairable.push(StorageRepairEntry {
                    kind: entry.kind,
                    id: Some(entry.id),
                    file_name: entry.file_name,
                    scope: StorageAuditScope::Server,
                    action: "upload_from_local".to_string(),
                    reason: Some(format!("Invalid file id: {err}")),
                    outcome: StorageRepairOutcome::Unrepairable,
                    error: None,
                });
                continue;
            }
        };
        let target_dir = match entry.kind {
            FileKind::Resume => resume_dir.to_path_buf(),
            FileKind::JobAttachment => att_dir.to_path_buf(),
        };
        let db_chk = db.clone();
        let kind = entry.kind;
        let id = valid_id;
        let file_name = entry.file_name.clone();
        let expected_size = entry.expected_size;
        let expected_sha = normalize_expected_sha(entry.expected_sha256.as_deref());

        let local_check = tauri::async_runtime::spawn_blocking(
            move || -> Result<(PathBuf, String), (StorageRepairOutcome, String)> {
                let record_path = match resolve_local_file_record(&db_chk, kind, &id) {
                    Ok((_, p)) => p,
                    Err(e) => {
                        return Err((
                            StorageRepairOutcome::Unrepairable,
                            format!("Local file record not found: {e}"),
                        ));
                    }
                };
                let local_path =
                    resolve_stored_blob_path(&target_dir, kind, &id, &file_name, &record_path);
                if !local_path.is_file() {
                    return Err((
                        StorageRepairOutcome::Unrepairable,
                        format!("Local copy not found at {:?}", local_path),
                    ));
                }
                let meta = fs::metadata(&local_path).map_err(|e| {
                    (
                        StorageRepairOutcome::Unrepairable,
                        format!("Failed to stat local copy {:?}: {e}", local_path),
                    )
                })?;
                let actual_sha = verify_file_size_and_sha(
                    &local_path,
                    meta.len() as i64,
                    expected_size,
                    expected_sha.as_deref(),
                    "Local copy",
                    StorageRepairOutcome::Unrepairable,
                )?;
                Ok((local_path, actual_sha))
            },
        )
        .await
        .map_err(|e| e.to_string())?;

        let (local_path, local_sha) = match local_check {
            Ok(pair) => pair,
            Err((outcome, msg)) => {
                push_repair_entry(
                    report,
                    StorageRepairEntry {
                        kind: entry.kind,
                        id: Some(entry.id),
                        file_name: entry.file_name,
                        scope: StorageAuditScope::Server,
                        action: "upload_from_local".to_string(),
                        reason: Some(msg),
                        outcome,
                        error: None,
                    },
                );
                continue;
            }
        };

        let uploaded = match client
            .upload_file(entry.kind, &entry.id, &local_path, &local_sha)
            .await
        {
            Ok(resp) => resp,
            Err(err) => {
                report.failed.push(StorageRepairEntry {
                    kind: entry.kind,
                    id: Some(entry.id),
                    file_name: entry.file_name,
                    scope: StorageAuditScope::Server,
                    action: "upload_from_local".to_string(),
                    reason: None,
                    outcome: StorageRepairOutcome::Failed,
                    error: Some(err.to_string()),
                });
                continue;
            }
        };

        let db_mark = db.clone();
        let id_mark = entry.id.clone();
        let sha_mark = uploaded.sha256;
        let verified_at = uploaded.verified_at;
        let mark_res = tauri::async_runtime::spawn_blocking(move || {
            db_mark.mark_file_uploaded(kind, &id_mark, &sha_mark, &verified_at)
        })
        .await
        .map_err(|e| e.to_string())?;

        match mark_res {
            Ok(()) => report.repaired.push(StorageRepairEntry {
                kind: entry.kind,
                id: Some(entry.id),
                file_name: entry.file_name,
                scope: StorageAuditScope::Server,
                action: "upload_from_local".to_string(),
                reason: None,
                outcome: StorageRepairOutcome::Repaired,
                error: None,
            }),
            Err(err) => report.failed.push(StorageRepairEntry {
                kind: entry.kind,
                id: Some(entry.id),
                file_name: entry.file_name,
                scope: StorageAuditScope::Server,
                action: "upload_from_local".to_string(),
                reason: None,
                outcome: StorageRepairOutcome::Failed,
                error: Some(err.to_string()),
            }),
        }
    }

    if !server_audit.orphaned_files.is_empty() {
        if delete_orphans {
            let targets: Vec<OrphanFileTarget> = server_audit
                .orphaned_files
                .into_iter()
                .map(|o| OrphanFileTarget {
                    kind: o.kind,
                    file_name: o.file_name,
                })
                .collect();
            match client.cleanup_remote_orphans(&targets, false).await {
                Ok(cleanup) => {
                    for entry in cleanup.entries {
                        push_repair_entry(report, entry);
                    }
                }
                Err(err) => {
                    let msg = err.to_string();
                    for target in targets {
                        report.failed.push(StorageRepairEntry {
                            kind: target.kind,
                            id: None,
                            file_name: target.file_name,
                            scope: StorageAuditScope::Server,
                            action: "delete_orphan".to_string(),
                            reason: None,
                            outcome: StorageRepairOutcome::Failed,
                            error: Some(msg.clone()),
                        });
                    }
                }
            }
        } else {
            for orphan in server_audit.orphaned_files {
                report.skipped.push(StorageRepairEntry {
                    kind: orphan.kind,
                    id: None,
                    file_name: orphan.file_name,
                    scope: StorageAuditScope::Server,
                    action: "delete_orphan".to_string(),
                    reason: Some("Orphan deletion not selected".to_string()),
                    outcome: StorageRepairOutcome::Skipped,
                    error: None,
                });
            }
        }
    }

    Ok(())
}

/// Core implementation for `repair_storage`, testable with any `SyncClient` and directories.
pub(crate) async fn run_storage_repair(
    db: &Database,
    client: &SyncClient,
    resume_dir: &Path,
    att_dir: &Path,
    scope: &str,
    delete_orphans: bool,
) -> Result<StorageRepairReport, String> {
    let normalized_scope = scope.trim().to_ascii_lowercase();
    let (do_local, do_server) = match normalized_scope.as_str() {
        "local" => (true, false),
        "server" => (false, true),
        "both" => (true, true),
        other => {
            return Err(format!(
                "Invalid repair scope '{other}': expected 'local', 'server', or 'both'"
            ));
        }
    };

    let mut report = StorageRepairReport::default();

    if do_local {
        repair_local_storage(db, client, resume_dir, att_dir, delete_orphans, &mut report).await?;
    }

    if do_server {
        repair_server_storage(
            db,
            client,
            resume_dir,
            att_dir,
            delete_orphans,
            do_local,
            &mut report,
        )
        .await?;
    }

    Ok(report)
}

#[tauri::command]
pub async fn repair_storage(
    db: State<'_, Database>,
    manager: State<'_, SyncManager>,
    scope: Option<String>,
    delete_orphans: Option<bool>,
) -> Result<StorageRepairReport, String> {
    let scope = scope.unwrap_or_else(|| "both".to_string());
    let delete_orphans = delete_orphans.unwrap_or(false);
    let _guard = manager.cycle_lock().lock().await;
    let client = build_sync_client_from_config().await?;
    let (resume_dir, att_dir) = tauri::async_runtime::spawn_blocking(|| {
        let resume_dir = get_resume_storage_dir().map_err(err_str)?;
        let att_dir = get_job_description_storage_dir().map_err(err_str)?;
        Ok::<_, String>((resume_dir, att_dir))
    })
    .await
    .map_err(|e| e.to_string())??;
    run_storage_repair(
        db.inner(),
        &client,
        &resume_dir,
        &att_dir,
        &scope,
        delete_orphans,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use localats_core::models::{NewCandidateProfile, NewClient, NewJob};
    use localats_core::services::storage::compute_bytes_sha256;

    fn spawn_capturing_mock_server(
        status_line: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let status_line = status_line.to_string();
        let content_type = content_type.to_string();

        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut header_end = None;
            let mut content_len = 0usize;
            loop {
                let n = stream.read(&mut chunk).expect("read");
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none() {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = Some(pos + 4);
                        for line in String::from_utf8_lossy(&buf[..pos]).lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.eq_ignore_ascii_case("content-length") {
                                    content_len = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                    }
                }
                if let Some(end) = header_end {
                    if buf.len() >= end + content_len {
                        break;
                    }
                }
            }
            let captured_headers = header_end
                .map(|end| String::from_utf8_lossy(&buf[..end]).into_owned())
                .unwrap_or_else(|| String::from_utf8_lossy(&buf).into_owned());
            let resp = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
            captured_headers
        });

        (format!("http://{addr}"), handle)
    }

    fn spawn_mock_server(
        status_line: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> (String, thread::JoinHandle<()>) {
        let (url, handle) = spawn_capturing_mock_server(status_line, content_type, body);
        let unit_handle = thread::spawn(move || {
            let _ = handle.join().expect("mock server thread");
        });
        (url, unit_handle)
    }

    fn seed_with_files(dir: &std::path::Path) -> (Database, String, PathBuf, String, PathBuf) {
        let db = Database::open_in_memory().expect("in-memory db");
        let client = db
            .create_client(&NewClient {
                name: "Sync Test Co".to_string(),
                website: None,
                contact_name: None,
                contact_email: None,
                contact_phone: None,
                notes: None,
                fee_percentage: None,
            })
            .unwrap();
        let job = db
            .create_job(&NewJob {
                client_id: client.id,
                title: "Sync Engineer".to_string(),
                department: None,
                location: None,
                employment_type: None,
                salary_min: None,
                salary_max: None,
                currency: None,
                fee_percentage: None,
                save_fee_as_client_default: None,
                status: None,
                description: None,
                pipeline_stages: None,
                save_as_client_default: None,
            })
            .unwrap();
        let cand = db
            .create_candidate_profile(&NewCandidateProfile {
                first_name: "Grace".to_string(),
                last_name: "Hopper".to_string(),
                email: None,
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
            })
            .unwrap();

        let resume_path = dir.join("grace.pdf");
        fs::write(&resume_path, b"grace resume bytes").unwrap();
        let resume = db
            .add_resume(
                &cand.id,
                "grace.pdf",
                &resume_path.to_string_lossy(),
                Some(18),
                Some("grace"),
            )
            .unwrap();

        let att_path = dir.join("jd.txt");
        fs::write(&att_path, b"job desc bytes").unwrap();
        let att = db
            .add_job_attachment(
                &job.id,
                "jd.txt",
                &att_path.to_string_lossy(),
                Some(14),
                Some("text/plain"),
            )
            .unwrap();

        (db, resume.id, resume_path, att.id, att_path)
    }

    #[test]
    fn bulk_remove_local_enforces_last_copy_guard_and_summarizes() {
        let dir = tempfile::tempdir().unwrap();
        let (db, resume_id, resume_path, att_id, att_path) = seed_with_files(dir.path());

        // Only attachment is verified remotely; resume is local-only.
        let att_sha = compute_bytes_sha256(b"job desc bytes");
        db.mark_file_uploaded(
            FileKind::JobAttachment,
            &att_id,
            &att_sha,
            "2026-12-24T10:00:00Z",
        )
        .unwrap();

        let res = run_bulk_remove_local(
            &db,
            &[
                BulkFileRef {
                    kind: FileKind::JobAttachment,
                    id: att_id.clone(),
                },
                BulkFileRef {
                    kind: FileKind::Resume,
                    id: resume_id.clone(),
                },
                BulkFileRef {
                    kind: FileKind::Resume,
                    id: "missing-id".to_string(),
                },
            ],
        )
        .unwrap();

        assert_eq!(res.succeeded, vec![att_id.clone()]);
        assert!(!att_path.exists());
        assert!(resume_path.exists());
        assert_eq!(res.failed.len(), 2);
        assert!(res.failed[0].error.contains("no remote copy"));
        assert!(res.failed[1].error.contains("not found"));

        // Re-running on the already-removed attachment skips it.
        let res2 = run_bulk_remove_local(
            &db,
            &[BulkFileRef {
                kind: FileKind::JobAttachment,
                id: att_id,
            }],
        )
        .unwrap();
        assert!(res2.succeeded.is_empty());
        assert!(res2.failed.is_empty());
        assert_eq!(res2.skipped.len(), 1);
    }

    #[test]
    fn bulk_backup_and_remove_remote_with_mock_server() {
        let dir = tempfile::tempdir().unwrap();
        let (db, resume_id, _, att_id, _) = seed_with_files(dir.path());
        let resume_sha = compute_bytes_sha256(b"grace resume bytes");

        // Pre-mark attachment as already remote so backup skips it.
        db.mark_file_uploaded(
            FileKind::JobAttachment,
            &att_id,
            &compute_bytes_sha256(b"job desc bytes"),
            "2026-12-24T10:00:00Z",
        )
        .unwrap();

        let ok_body = serde_json::json!({
            "id": resume_id,
            "kind": "resume",
            "sha256": resume_sha,
            "file_size": 18,
            "verified_at": "2026-12-24T12:00:00Z"
        })
        .to_string();
        let (url, handle) = spawn_mock_server("200 OK", "application/json", ok_body.into_bytes());
        let client = SyncClient::new(&url, None).unwrap();

        let backup_res = tauri::async_runtime::block_on(run_bulk_backup(
            &db,
            &client,
            &[
                BulkFileRef {
                    kind: FileKind::Resume,
                    id: resume_id.clone(),
                },
                BulkFileRef {
                    kind: FileKind::JobAttachment,
                    id: att_id.clone(),
                },
            ],
        ))
        .unwrap();
        handle.join().unwrap();

        assert_eq!(backup_res.succeeded, vec![resume_id.clone()]);
        assert_eq!(backup_res.skipped.len(), 1);
        assert!(backup_res.failed.is_empty());

        // Remove local copy of attachment so remove_remote must reject it locally.
        db.mark_file_local_removed(FileKind::JobAttachment, &att_id)
            .unwrap();

        let (del_url, del_handle) = spawn_capturing_mock_server(
            "200 OK",
            "application/json",
            br#"{"deleted":true}"#.to_vec(),
        );
        let del_client = SyncClient::new(&del_url, None).unwrap();
        let rm_res = tauri::async_runtime::block_on(run_bulk_remove_remote(
            &db,
            &del_client,
            &[
                BulkFileRef {
                    kind: FileKind::Resume,
                    id: resume_id.clone(),
                },
                BulkFileRef {
                    kind: FileKind::JobAttachment,
                    id: att_id.clone(),
                },
            ],
        ))
        .unwrap();
        let del_req = del_handle.join().unwrap();
        let first_line = del_req.lines().next().unwrap_or_default();
        assert_eq!(
            first_line,
            format!("DELETE /api/storage/files/resume/{resume_id}?force=true HTTP/1.1")
        );
        let sha_header = del_req.lines().find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.eq_ignore_ascii_case("X-LocalATS-Local-Sha256")
                .then(|| v.trim().to_ascii_lowercase())
        });
        assert_eq!(sha_header.as_deref(), Some(resume_sha.as_str()));

        assert_eq!(rm_res.succeeded, vec![resume_id]);
        assert_eq!(rm_res.failed.len(), 1);
        assert!(rm_res.failed[0].error.contains("no local copy"));
    }

    #[test]
    fn bulk_remove_remote_refuses_when_local_file_missing_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let (db, resume_id, resume_path, _, _) = seed_with_files(dir.path());
        let bytes = fs::read(&resume_path).unwrap();
        let sha = compute_bytes_sha256(&bytes);

        db.mark_file_uploaded(FileKind::Resume, &resume_id, &sha, "2026-01-01T00:00:00Z")
            .unwrap();
        // Keep has_local = 1 in SQLite, but remove the file from disk.
        fs::remove_file(&resume_path).unwrap();

        let client = SyncClient::new("http://127.0.0.1:9", None).unwrap();
        let rm_res = tauri::async_runtime::block_on(run_bulk_remove_remote(
            &db,
            &client,
            &[BulkFileRef {
                kind: FileKind::Resume,
                id: resume_id,
            }],
        ))
        .unwrap();

        assert!(rm_res.succeeded.is_empty());
        assert_eq!(rm_res.failed.len(), 1);
        assert!(rm_res.failed[0].error.contains("local file is missing"));
    }

    #[test]
    fn bulk_download_restores_server_only_file_and_verifies_sha256() {
        let dir = tempfile::tempdir().unwrap();
        let (db, _, _, att_id, att_path) = seed_with_files(dir.path());
        let payload = b"job desc bytes".to_vec();
        let att_sha = compute_bytes_sha256(&payload);

        db.mark_file_uploaded(
            FileKind::JobAttachment,
            &att_id,
            &att_sha,
            "2026-12-24T10:00:00Z",
        )
        .unwrap();
        db.mark_file_local_removed(FileKind::JobAttachment, &att_id)
            .unwrap();
        fs::remove_file(&att_path).unwrap();

        let restored_path = dir.path().join("restored_jd.txt");
        let restored_clone = restored_path.clone();
        let dest_fn = move |_: FileKind, _: &str, _: &str| Ok(restored_clone.clone());

        let (url, handle) =
            spawn_mock_server("200 OK", "application/octet-stream", payload.clone());
        let client = SyncClient::new(&url, None).unwrap();

        let dl_res = tauri::async_runtime::block_on(run_bulk_download(
            &db,
            &client,
            &[BulkFileRef {
                kind: FileKind::JobAttachment,
                id: att_id.clone(),
            }],
            Some(&dest_fn),
        ))
        .unwrap();
        handle.join().unwrap();

        assert_eq!(dl_res.succeeded, vec![att_id]);
        assert!(dl_res.failed.is_empty());
        assert_eq!(fs::read(&restored_path).unwrap(), payload);
    }

    fn spawn_mock_server_sequence(
        responses: Vec<(&str, &str, Vec<u8>)>,
    ) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let owned: Vec<(String, String, Vec<u8>)> = responses
            .into_iter()
            .map(|(s, c, b)| (s.to_string(), c.to_string(), b))
            .collect();

        let handle = thread::spawn(move || {
            for (status_line, content_type, body) in owned {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    let n = stream.read(&mut chunk).expect("read");
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            for line in String::from_utf8_lossy(&buf[..pos]).lines() {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.eq_ignore_ascii_case("content-length") {
                                        content_len = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(end) = header_end {
                        if buf.len() >= end + content_len {
                            break;
                        }
                    }
                }
                let resp = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            }
        });

        (format!("http://{addr}"), handle)
    }

    #[test]
    fn repair_downloads_missing_local_file() {
        let dir = tempfile::tempdir().unwrap();
        let resume_dir = dir.path().join("resumes");
        let att_dir = dir.path().join("attachments");
        fs::create_dir_all(&resume_dir).unwrap();
        fs::create_dir_all(&att_dir).unwrap();

        let (db, resume_id, resume_path, att_id, att_path) = seed_with_files(dir.path());
        // Keep attachment present at expected blob path so only resume is missing.
        let att_blob = storage_blob_path(&att_dir, FileKind::JobAttachment, &att_id, "jd.txt");
        fs::copy(&att_path, &att_blob).unwrap();

        // Remove local resume file so local audit flags it as missing.
        let resume_bytes = b"grace resume bytes".to_vec();
        let resume_sha = compute_bytes_sha256(&resume_bytes);
        db.mark_file_uploaded(
            FileKind::Resume,
            &resume_id,
            &resume_sha,
            "2026-12-24T10:00:00Z",
        )
        .unwrap();
        fs::remove_file(&resume_path).unwrap();

        let (url, handle) =
            spawn_mock_server("200 OK", "application/octet-stream", resume_bytes.clone());
        let client = SyncClient::new(&url, None).unwrap();

        let report = tauri::async_runtime::block_on(run_storage_repair(
            &db,
            &client,
            &resume_dir,
            &att_dir,
            "local",
            false,
        ))
        .unwrap();
        handle.join().unwrap();

        assert_eq!(report.repaired.len(), 1);
        assert_eq!(report.repaired[0].action, "download_from_server");
        assert_eq!(report.repaired[0].id.as_deref(), Some(resume_id.as_str()));
        assert!(report.unrepairable.is_empty());
        assert!(report.failed.is_empty());

        let expected_path =
            storage_blob_path(&resume_dir, FileKind::Resume, &resume_id, "grace.pdf");
        assert!(expected_path.exists());
        assert_eq!(fs::read(&expected_path).unwrap(), resume_bytes);
    }

    #[test]
    fn repair_uploads_missing_server_file() {
        let dir = tempfile::tempdir().unwrap();
        let resume_dir = dir.path().join("resumes");
        let att_dir = dir.path().join("attachments");
        fs::create_dir_all(&resume_dir).unwrap();
        fs::create_dir_all(&att_dir).unwrap();

        let (db, resume_id, resume_path, _att_id, _att_path) = seed_with_files(dir.path());
        let resume_bytes = b"grace resume bytes".to_vec();
        let resume_sha = compute_bytes_sha256(&resume_bytes);

        let resume_blob = storage_blob_path(&resume_dir, FileKind::Resume, &resume_id, "grace.pdf");
        fs::copy(&resume_path, &resume_blob).unwrap();

        let server_audit_body = serde_json::json!({
            "scope": "server",
            "present_count": 0,
            "missing_count": 1,
            "mismatch_count": 0,
            "orphaned_count": 0,
            "entries": [{
                "id": resume_id,
                "kind": "resume",
                "file_name": "grace.pdf",
                "parent_id": "cand-1",
                "parent_label": "Grace Hopper",
                "status": "missing",
                "expected_size": resume_bytes.len(),
                "actual_size": null,
                "expected_sha256": resume_sha,
                "actual_sha256": null,
                "resolved_path": format!("/server/resumes/{resume_id}_grace.pdf")
            }],
            "orphaned_files": []
        })
        .to_string();

        let upload_body = serde_json::json!({
            "id": resume_id,
            "kind": "resume",
            "sha256": resume_sha,
            "file_size": resume_bytes.len(),
            "verified_at": "2026-12-24T12:05:00Z"
        })
        .to_string();

        let (url, handle) = spawn_mock_server_sequence(vec![
            ("200 OK", "application/json", server_audit_body.into_bytes()),
            ("200 OK", "application/json", upload_body.into_bytes()),
        ]);
        let client = SyncClient::new(&url, None).unwrap();

        let report = tauri::async_runtime::block_on(run_storage_repair(
            &db,
            &client,
            &resume_dir,
            &att_dir,
            "server",
            false,
        ))
        .unwrap();
        handle.join().unwrap();

        assert_eq!(report.repaired.len(), 1);
        assert_eq!(report.repaired[0].action, "upload_from_local");
        assert_eq!(report.repaired[0].id.as_deref(), Some(resume_id.as_str()));
        assert!(report.unrepairable.is_empty());
        assert!(report.failed.is_empty());
    }

    #[test]
    fn repair_marks_double_missing_file_unrepairable() {
        let dir = tempfile::tempdir().unwrap();
        let resume_dir = dir.path().join("resumes");
        let att_dir = dir.path().join("attachments");
        fs::create_dir_all(&resume_dir).unwrap();
        fs::create_dir_all(&att_dir).unwrap();

        let (db, resume_id, resume_path, att_id, att_path) = seed_with_files(dir.path());
        let att_blob = storage_blob_path(&att_dir, FileKind::JobAttachment, &att_id, "jd.txt");
        fs::copy(&att_path, &att_blob).unwrap();

        // Delete resume locally and return 404 from server.
        fs::remove_file(&resume_path).unwrap();

        let (url, handle) = spawn_mock_server(
            "404 Not Found",
            "application/json",
            br#"{"error":"not found"}"#.to_vec(),
        );
        let client = SyncClient::new(&url, None).unwrap();

        let report = tauri::async_runtime::block_on(run_storage_repair(
            &db,
            &client,
            &resume_dir,
            &att_dir,
            "local",
            false,
        ))
        .unwrap();
        handle.join().unwrap();

        assert!(report.repaired.is_empty());
        assert_eq!(report.unrepairable.len(), 1);
        assert_eq!(
            report.unrepairable[0].id.as_deref(),
            Some(resume_id.as_str())
        );
        assert_eq!(report.unrepairable[0].action, "download_from_server");
        assert!(report.failed.is_empty());
        // Record remains intact in DB.
        assert!(db
            .list_storage_items(None, None)
            .unwrap()
            .iter()
            .any(|i| i.id == resume_id));
    }

    #[test]
    fn repair_handles_local_orphans_based_on_flag() {
        let dir = tempfile::tempdir().unwrap();
        let resume_dir = dir.path().join("resumes");
        let att_dir = dir.path().join("attachments");
        fs::create_dir_all(&resume_dir).unwrap();
        fs::create_dir_all(&att_dir).unwrap();

        let (db, resume_id, resume_path, att_id, att_path) = seed_with_files(dir.path());
        fs::copy(
            &resume_path,
            storage_blob_path(&resume_dir, FileKind::Resume, &resume_id, "grace.pdf"),
        )
        .unwrap();
        fs::copy(
            &att_path,
            storage_blob_path(&att_dir, FileKind::JobAttachment, &att_id, "jd.txt"),
        )
        .unwrap();

        let orphan_path = resume_dir.join("stray_orphan.pdf");
        fs::write(&orphan_path, b"orphan data").unwrap();

        let client = SyncClient::new("http://127.0.0.1:9", None).unwrap();

        // delete_orphans == false: orphan is skipped and left on disk.
        let report_skip = tauri::async_runtime::block_on(run_storage_repair(
            &db,
            &client,
            &resume_dir,
            &att_dir,
            "local",
            false,
        ))
        .unwrap();
        assert!(report_skip.repaired.is_empty());
        assert_eq!(report_skip.skipped.len(), 1);
        assert_eq!(report_skip.skipped[0].file_name, "stray_orphan.pdf");
        assert!(orphan_path.exists());

        // delete_orphans == true: orphan is deleted and placed in repaired.
        let report_del = tauri::async_runtime::block_on(run_storage_repair(
            &db,
            &client,
            &resume_dir,
            &att_dir,
            "local",
            true,
        ))
        .unwrap();
        assert_eq!(report_del.repaired.len(), 1);
        assert_eq!(report_del.repaired[0].file_name, "stray_orphan.pdf");
        assert!(report_del.skipped.is_empty());
        assert!(!orphan_path.exists());
    }

    #[test]
    fn should_reuse_stored_token_only_on_matching_normalized_url() {
        assert!(should_reuse_stored_token(
            Some("https://ats.example.com"),
            "https://ats.example.com"
        ));
        assert!(should_reuse_stored_token(
            Some("https://ats.example.com/"),
            "  https://ats.example.com///  "
        ));
        assert!(!should_reuse_stored_token(
            Some("https://ats.example.com"),
            "https://evil.example.com"
        ));
        assert!(!should_reuse_stored_token(
            Some("https://ats.example.com"),
            "https://ats.example.com:8443"
        ));
        assert!(!should_reuse_stored_token(
            Some("https://ats.example.com"),
            ""
        ));
        assert!(!should_reuse_stored_token(Some(""), ""));
        assert!(!should_reuse_stored_token(None, "https://ats.example.com"));
    }
}
