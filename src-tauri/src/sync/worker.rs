use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use localats_core::db::{now_sync_timestamp, Database};
use localats_core::models::sync::SyncPushRequest;
use localats_core::services::files;
use localats_core::services::job_attachments::{
    get_job_description_storage_dir, sanitize_job_filename,
};
use localats_core::services::resume::get_resume_storage_dir;
use localats_core::services::storage::{compute_file_sha256, FileKind, StorageLocation};
use tauri::Manager;
use tokio::sync::{Mutex as AsyncMutex, Notify};

use super::client::{emit_sync_status, SyncClient};
use super::config::{load_sync_config, save_sync_config, DefaultStorageMode, SyncConfig};
use super::{SyncConnectionState, SyncRuntimeStatus};

pub(crate) const PUSH_BATCH_SIZE: usize = 100;
const PULL_PAGE_LIMIT: usize = 200;
const MIN_SYNC_INTERVAL_SECS: u64 = 5;

/// Shared runtime state for the desktop background sync worker.
#[derive(Clone, Default)]
pub struct SyncManager {
    status: Arc<StdMutex<SyncRuntimeStatus>>,
    trigger: Arc<Notify>,
    cycle_lock: Arc<AsyncMutex<()>>,
}

impl SyncManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Return a snapshot of the most recently recorded runtime sync status.
    pub fn status(&self) -> SyncRuntimeStatus {
        self.status
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    /// Update the in-memory status snapshot and broadcast it via `"sync:status"`.
    pub fn set_status(&self, app: &tauri::AppHandle, status: SyncRuntimeStatus) {
        {
            let mut guard = self
                .status
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            *guard = status.clone();
        }
        emit_sync_status(app, &status);
    }

    /// Wake the background sync worker immediately.
    pub fn trigger(&self) {
        self.trigger.notify_one();
    }

    /// Wait until `trigger()` is called.
    pub async fn notified(&self) {
        self.trigger.notified().await;
    }

    /// Async mutex preventing overlapping sync cycles.
    pub fn cycle_lock(&self) -> &AsyncMutex<()> {
        &self.cycle_lock
    }
}

/// Resolve the stored local file path and original filename for a managed file row.
pub(crate) fn resolve_local_file_record(
    db: &Database,
    kind: FileKind,
    id: &str,
) -> Result<(String, PathBuf)> {
    match kind {
        FileKind::Resume => {
            let resume = db
                .get_resume_by_id(id)?
                .ok_or_else(|| anyhow::anyhow!("Resume '{}' not found", id))?;
            Ok((resume.file_name, PathBuf::from(resume.file_path)))
        }
        FileKind::JobAttachment => {
            let att = db
                .get_job_attachment(id)?
                .ok_or_else(|| anyhow::anyhow!("Job attachment '{}' not found", id))?;
            Ok((att.file_name, PathBuf::from(att.file_path)))
        }
    }
}

/// Compute a safe local destination path inside managed storage when downloading a file.
pub(crate) fn managed_download_path(kind: FileKind, id: &str, file_name: &str) -> Result<PathBuf> {
    let (dir, safe_name) = match kind {
        FileKind::Resume => (
            get_resume_storage_dir()?,
            files::sanitize_filename(file_name, "resume", false),
        ),
        FileKind::JobAttachment => (
            get_job_description_storage_dir()?,
            sanitize_job_filename(file_name),
        ),
    };
    let short_id: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(36)
        .collect();
    let prefix = if short_id.is_empty() {
        "file"
    } else {
        short_id.as_str()
    };
    Ok(dir.join(format!("{prefix}_{safe_name}")))
}

/// Best-effort deletion of a local file from disk, ignoring `NotFound`.
pub(crate) fn remove_local_file_if_exists(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("Failed to delete local file {:?}", path)),
    }
}

fn read_pending_counts(db: &Database) -> (usize, usize) {
    let pending_changes = db.count_pending_local_changes().unwrap_or(0);
    let pending_uploads = db
        .list_storage_items(None, Some(StorageLocation::Pending))
        .map(|items| items.len())
        .unwrap_or(0);
    (pending_changes, pending_uploads)
}

fn make_status(
    state: SyncConnectionState,
    config: &SyncConfig,
    db: &Database,
    server_seq: i64,
    last_synced_at: Option<String>,
    last_error: Option<String>,
    last_conflict_count: usize,
) -> SyncRuntimeStatus {
    let (pending_changes, pending_uploads) = read_pending_counts(db);
    let _ = config;
    SyncRuntimeStatus {
        state,
        last_synced_at,
        last_error,
        pending_changes,
        pending_uploads,
        server_seq,
        last_conflict_count,
    }
}

fn is_likely_offline_error(err_msg: &str) -> bool {
    let lower = err_msg.to_ascii_lowercase();
    lower.contains("connection refused")
        || lower.contains("failed to connect")
        || lower.contains("dns error")
        || lower.contains("network is unreachable")
        || lower.contains("timed out")
        || lower.contains("error sending request")
}

/// Run a single full desktop-to-server sync cycle (push, paginated pull, upload queue drain).
///
/// Serialized through `SyncManager::cycle_lock()` so manual triggers and the background
/// scheduler never overlap.
pub async fn run_sync_cycle(
    app: &tauri::AppHandle,
    db: &Database,
    config: &SyncConfig,
) -> SyncRuntimeStatus {
    let manager = app.state::<SyncManager>();
    let _guard = manager.cycle_lock().lock().await;

    let initial_seq = db
        .get_last_pull_seq()
        .unwrap_or(config.last_sync_seq)
        .max(config.last_sync_seq);

    if !config.enabled || config.server_url.trim().is_empty() {
        let status = make_status(
            SyncConnectionState::Offline,
            config,
            db,
            initial_seq,
            config.last_synced_at.clone(),
            None,
            0,
        );
        manager.set_status(app, status.clone());
        return status;
    }

    let syncing = make_status(
        SyncConnectionState::ConnectedSyncing,
        config,
        db,
        initial_seq,
        config.last_synced_at.clone(),
        None,
        0,
    );
    manager.set_status(app, syncing);

    let client = match SyncClient::from_config(config) {
        Ok(c) => c,
        Err(err) => {
            let status = make_status(
                SyncConnectionState::Error,
                config,
                db,
                initial_seq,
                config.last_synced_at.clone(),
                Some(err.to_string()),
                0,
            );
            manager.set_status(app, status.clone());
            return status;
        }
    };

    match execute_sync_phases(db, config, &client, initial_seq).await {
        Ok((new_seq, synced_at, conflict_count, upload_errors)) => {
            if conflict_count > 0 {
                eprintln!("[localats-sync] Sync cycle resolved {conflict_count} conflict(s)");
            }
            let last_error = if upload_errors.is_empty() {
                None
            } else {
                Some(upload_errors.join("; "))
            };
            let state = if last_error.is_some() {
                SyncConnectionState::Error
            } else {
                SyncConnectionState::Synced
            };
            let status = make_status(
                state,
                config,
                db,
                new_seq,
                Some(synced_at),
                last_error,
                conflict_count,
            );
            manager.set_status(app, status.clone());
            status
        }
        Err(err) => {
            let msg = err.to_string();
            let state = if is_likely_offline_error(&msg) {
                SyncConnectionState::Offline
            } else {
                SyncConnectionState::Error
            };
            let status = make_status(
                state,
                config,
                db,
                initial_seq,
                config.last_synced_at.clone(),
                Some(msg),
                0,
            );
            manager.set_status(app, status.clone());
            status
        }
    }
}

async fn push_dirty_changes_batched(
    db: &Database,
    config: &SyncConfig,
    client: &SyncClient,
    mut observed_server_seq: i64,
) -> Result<(i64, usize)> {
    // Collect once with no limit because rows stay `sync_seq = 0` until pulled back.
    let db_for_push = db.clone();
    let dirty_changes =
        tauri::async_runtime::spawn_blocking(move || db_for_push.collect_dirty_changes(None))
            .await
            .context("Failed to join collect_dirty_changes task")??;

    let mut conflicts = 0usize;
    if !dirty_changes.is_empty() {
        for chunk in dirty_changes.chunks(PUSH_BATCH_SIZE) {
            let push_req = SyncPushRequest {
                device_id: Some(config.device_id.clone()),
                changes: chunk.to_vec(),
            };
            let push_res = client.push_changes(&push_req).await?;
            observed_server_seq = observed_server_seq.max(push_res.server_seq);
            conflicts += push_res.conflicts.len();
        }
    }

    Ok((observed_server_seq, conflicts))
}

async fn execute_sync_phases(
    db: &Database,
    config: &SyncConfig,
    client: &SyncClient,
    initial_seq: i64,
) -> Result<(i64, String, usize, Vec<String>)> {
    // 1. Collect and push dirty local rows in bounded batches.
    let (mut observed_server_seq, mut conflict_count) =
        push_dirty_changes_batched(db, config, client, initial_seq).await?;

    // 2. Pull remote changes in pages of 200 and apply locally.
    let mut cursor = initial_seq;
    loop {
        let page = client.pull_changes(cursor, PULL_PAGE_LIMIT).await?;
        observed_server_seq = observed_server_seq.max(page.server_seq);

        let changes = page.changes;
        let next_seq = page.next_seq;
        let has_more = page.has_more;
        let is_empty = changes.is_empty();

        let db_for_pull = db.clone();
        let applied =
            tauri::async_runtime::spawn_blocking(move || db_for_pull.apply_sync_pull(&changes, next_seq))
                .await
                .context("Failed to join apply_sync_pull task")??;

        conflict_count += applied.conflicts.len();
        let new_cursor = applied.cursor_seq.max(next_seq);
        let progressed = new_cursor > cursor;
        cursor = new_cursor;

        if !has_more || (is_empty && !progressed) {
            break;
        }
    }

    let synced_at = now_sync_timestamp();

    // Persist cursor + last_synced_at in sync_config.json without clobbering user settings.
    let mut updated_cfg = load_sync_config().unwrap_or_else(|_| config.clone());
    updated_cfg.last_sync_seq = cursor;
    updated_cfg.last_synced_at = Some(synced_at.clone());
    let _ = save_sync_config(&updated_cfg);

    // 3. Drain pending_upload queue with SHA-256 verification and optional server_only cleanup.
    let (uploaded_count, mut upload_errors) = drain_pending_uploads(db, config, client).await;

    // Push updated `has_remote = 1` / storage metadata immediately when any upload succeeded.
    if uploaded_count > 0 {
        match push_dirty_changes_batched(db, config, client, observed_server_seq).await {
            Ok((seq, follow_up_conflicts)) => {
                observed_server_seq = seq;
                conflict_count += follow_up_conflicts;

                // Pull echo so newly pushed upload metadata receives its server `sync_seq`
                // and `pending_changes` clears right after uploads finish.
                match client.pull_changes(cursor, PULL_PAGE_LIMIT).await {
                    Ok(page) => {
                        observed_server_seq = observed_server_seq.max(page.server_seq);
                        let changes = page.changes;
                        let next_seq = page.next_seq;
                        let db_for_pull = db.clone();
                        match tauri::async_runtime::spawn_blocking(move || {
                            db_for_pull.apply_sync_pull(&changes, next_seq)
                        })
                        .await
                        {
                            Ok(Ok(applied)) => {
                                conflict_count += applied.conflicts.len();
                                let new_cursor = applied.cursor_seq.max(next_seq);
                                if new_cursor > cursor {
                                    cursor = new_cursor;
                                    let mut cfg =
                                        load_sync_config().unwrap_or_else(|_| config.clone());
                                    cfg.last_sync_seq = cursor;
                                    cfg.last_synced_at = Some(synced_at.clone());
                                    let _ = save_sync_config(&cfg);
                                }
                            }
                            Ok(Err(err)) => {
                                upload_errors
                                    .push(format!("Post-upload pull echo apply failed: {err}"));
                            }
                            Err(err) => {
                                upload_errors
                                    .push(format!("Post-upload pull echo task failed: {err}"));
                            }
                        }
                    }
                    Err(err) => {
                        upload_errors.push(format!("Post-upload pull echo failed: {err}"));
                    }
                }
            }
            Err(err) => {
                upload_errors.push(format!("Post-upload metadata push failed: {err}"));
            }
        }
    }

    Ok((
        observed_server_seq.max(cursor),
        synced_at,
        conflict_count,
        upload_errors,
    ))
}

async fn drain_pending_uploads(
    db: &Database,
    config: &SyncConfig,
    client: &SyncClient,
) -> (usize, Vec<String>) {
    let db_for_list = db.clone();
    let pending = match tauri::async_runtime::spawn_blocking(move || {
        db_for_list.list_storage_items(None, Some(StorageLocation::Pending))
    })
    .await
    {
        Ok(Ok(items)) => items,
        Ok(Err(err)) => return (0, vec![format!("Failed to list pending uploads: {err}")]),
        Err(err) => return (0, vec![format!("Pending upload list task failed: {err}")]),
    };

    let mut succeeded = 0usize;
    let mut errors = Vec::new();
    for item in pending {
        match upload_single_pending_item(
            db,
            client,
            item.kind,
            &item.id,
            item.sha256.as_deref(),
            config.default_storage_mode,
        )
        .await
        {
            Ok(()) => succeeded += 1,
            Err(err) => errors.push(format!("{} '{}': {err}", item.kind, item.id)),
        }
    }
    (succeeded, errors)
}

async fn upload_single_pending_item(
    db: &Database,
    client: &SyncClient,
    kind: FileKind,
    id: &str,
    expected_sha256: Option<&str>,
    storage_mode: DefaultStorageMode,
) -> Result<()> {
    let id_owned = id.to_string();
    let db_for_path = db.clone();
    let (_, file_path) =
        tauri::async_runtime::spawn_blocking(move || resolve_local_file_record(&db_for_path, kind, &id_owned))
            .await
            .context("Resolve local file path task failed")??;

    if !file_path.exists() {
        bail!("Local file not found at {:?}", file_path);
    }

    let hash_path = file_path.clone();
    let local_sha = tauri::async_runtime::spawn_blocking(move || compute_file_sha256(&hash_path))
        .await
        .context("Compute SHA-256 task failed")??;

    if let Some(expected) = expected_sha256
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
    {
        if local_sha != expected {
            bail!("Local SHA-256 mismatch before upload: expected {expected}, found {local_sha}");
        }
    }

    // Upload verifies server-computed SHA-256 matches `local_sha`.
    let uploaded = client.upload_file(kind, id, &file_path, &local_sha).await?;

    let id_for_db = id.to_string();
    let sha_for_db = uploaded.sha256.clone();
    let verified_at = uploaded.verified_at.clone();
    let db_for_mark = db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        db_for_mark.mark_file_uploaded(kind, &id_for_db, &sha_for_db, &verified_at)
    })
    .await
    .context("Mark uploaded task failed")??;

    // For server_only mode, delete local file ONLY after upload + checksum verification succeeded
    // and SQLite's last-copy guard allows marking it removed.
    if storage_mode == DefaultStorageMode::ServerOnly {
        let id_for_remove = id.to_string();
        let db_for_remove = db.clone();
        tauri::async_runtime::spawn_blocking(move || {
            db_for_remove.mark_file_local_removed(kind, &id_for_remove)
        })
        .await
        .context("Mark local removed task failed")??;

        let path_for_del = file_path.clone();
        tauri::async_runtime::spawn_blocking(move || remove_local_file_if_exists(&path_for_del))
            .await
            .context("Remove local file task failed")??;
    }

    Ok(())
}

/// Spawn the background sync scheduler loop bound to the Tauri app runtime.
pub fn spawn_sync_worker(app_handle: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let manager = app_handle.state::<SyncManager>().inner().clone();
            let db = app_handle.state::<Database>().inner().clone();

            let cfg = match load_sync_config() {
                Ok(cfg) => cfg,
                Err(err) => {
                    let status = make_status(
                        SyncConnectionState::Error,
                        &SyncConfig::default(),
                        &db,
                        0,
                        None,
                        Some(format!("Failed to load sync config: {err}")),
                        0,
                    );
                    manager.set_status(&app_handle, status);
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                        _ = manager.notified() => {}
                    }
                    continue;
                }
            };

            if cfg.enabled && !cfg.server_url.trim().is_empty() {
                let _ = run_sync_cycle(&app_handle, &db, &cfg).await;
            } else {
                let seq = db
                    .get_last_pull_seq()
                    .unwrap_or(cfg.last_sync_seq)
                    .max(cfg.last_sync_seq);
                let status = make_status(
                    SyncConnectionState::Offline,
                    &cfg,
                    &db,
                    seq,
                    cfg.last_synced_at.clone(),
                    None,
                    0,
                );
                manager.set_status(&app_handle, status);
            }

            let wait_secs = cfg.sync_interval_secs.max(MIN_SYNC_INTERVAL_SECS);
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(wait_secs)) => {}
                _ = manager.notified() => {}
            }
        }
    });
}
