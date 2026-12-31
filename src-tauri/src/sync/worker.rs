use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use localats_core::db::{
    is_terminal_conflict_reason, now_sync_timestamp, parse_sync_timestamp, Database,
};
use localats_core::models::sync::{
    DirtyChangeCursor, SyncChange, SyncConflict, SyncPushRequest, MAX_PUSH_CHANGES,
};
use localats_core::services::files;
use localats_core::services::job_attachments::{
    get_job_description_storage_dir, sanitize_job_filename,
};
use localats_core::services::resume::get_resume_storage_dir;
use localats_core::services::storage::{
    compute_file_sha256, FileKind, StorageAuditScope, StorageLocation,
    TOMBSTONE_BLOB_RETENTION_DAYS,
};
use tauri::Manager;
use tokio::sync::{watch, Mutex as AsyncMutex, Notify};

use super::client::{emit_sync_status, SyncClient, SyncClientError, SyncErrorKind};
use super::config::{
    load_sync_config, update_sync_config, DefaultStorageMode, SyncConfig, MAX_SYNC_INTERVAL_SECS,
    MIN_SYNC_INTERVAL_SECS,
};
use super::{SyncConnectionState, SyncRuntimeStatus};

pub(crate) const PUSH_BATCH_SIZE: usize = 100;
const MAX_PUSH_BATCH_BYTES: usize = 24 * 1024 * 1024;
const PULL_PAGE_LIMIT: usize = 200;
const MAX_PULL_PAGES: usize = 1000;
const AUTH_BACKOFF_MIN_SECS: u64 = 300;
const MAX_BACKOFF_SECS: u64 = 3600;
const TOMBSTONE_GC_INTERVAL_SECS: i64 = 24 * 3600;
const TOMBSTONE_GC_FAILURE_COOLDOWN_SECS: i64 = 3600;
const LAST_TOMBSTONE_GC_SETTING_KEY: &str = "last_tombstone_gc_at";
const LAST_SERVER_URL_SETTING_KEY: &str = "last_server_url";

#[derive(Debug)]
struct SyncCancelled;

impl std::fmt::Display for SyncCancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sync cancelled due to application shutdown")
    }
}

impl std::error::Error for SyncCancelled {}

async fn run_cancellable<T>(
    manager: &SyncManager,
    fut: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    if manager.is_shutting_down() {
        return Err(SyncCancelled.into());
    }
    tokio::select! {
        biased;
        _ = manager.shutdown_notified() => Err(SyncCancelled.into()),
        res = fut => res,
    }
}

/// Shared runtime state for the desktop background sync worker.
#[derive(Clone)]
pub struct SyncManager {
    status: Arc<StdMutex<SyncRuntimeStatus>>,
    trigger: Arc<Notify>,
    shutdown_tx: Arc<watch::Sender<bool>>,
    shutdown_rx: watch::Receiver<bool>,
    last_server_url: Arc<StdMutex<Option<String>>>,
    cycle_lock: Arc<AsyncMutex<()>>,
}

impl Default for SyncManager {
    fn default() -> Self {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        Self {
            status: Arc::new(StdMutex::new(SyncRuntimeStatus::default())),
            trigger: Arc::new(Notify::new()),
            shutdown_tx: Arc::new(shutdown_tx),
            shutdown_rx,
            last_server_url: Arc::new(StdMutex::new(None)),
            cycle_lock: Arc::new(AsyncMutex::new(())),
        }
    }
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

    /// Request graceful shutdown of the background sync worker loop and cancel in-flight HTTP calls.
    pub fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    /// Returns `true` after `shutdown()` has been called.
    pub fn is_shutting_down(&self) -> bool {
        *self.shutdown_rx.borrow()
    }

    /// Wait until `shutdown()` is called (race-free via `tokio::sync::watch`).
    pub async fn shutdown_notified(&self) {
        let mut rx = self.shutdown_rx.clone();
        let _ = rx.wait_for(|shutting_down| *shutting_down).await;
    }

    /// Track the last normalized server URL and return `true` if it changed.
    fn record_server_url_changed(&self, normalized_url: &str) -> bool {
        let mut guard = self
            .last_server_url
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let changed = match guard.as_deref() {
            Some(prev) => prev != normalized_url,
            None => false,
        };
        *guard = Some(normalized_url.to_string());
        changed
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

fn read_sync_counts(db: &Database) -> (usize, usize, usize) {
    let status = db.get_sync_status().ok();
    let pending_changes = status
        .as_ref()
        .map(|s| s.pending_local_changes)
        .unwrap_or_else(|| db.count_pending_local_changes().unwrap_or(0));
    let quarantined_conflicts = status
        .as_ref()
        .map(|s| s.quarantined_conflicts)
        .unwrap_or(0);
    let pending_uploads = db
        .list_storage_items(None, Some(StorageLocation::Pending))
        .map(|items| items.len())
        .unwrap_or(0);
    (pending_changes, pending_uploads, quarantined_conflicts)
}

async fn make_status_async(
    state: SyncConnectionState,
    db: &Database,
    server_seq: i64,
    last_synced_at: Option<String>,
    last_error: Option<String>,
    cycle_conflict_count: usize,
) -> SyncRuntimeStatus {
    let db_owned = db.clone();
    let (pending_changes, pending_uploads, quarantined_conflicts) =
        tauri::async_runtime::spawn_blocking(move || read_sync_counts(&db_owned))
            .await
            .unwrap_or_else(|err| {
                tracing::warn!(error = %err, "Failed to read sync counts");
                (0, 0, 0)
            });
    SyncRuntimeStatus {
        state,
        last_synced_at,
        last_error,
        pending_changes,
        pending_uploads,
        server_seq,
        last_conflict_count: cycle_conflict_count.max(quarantined_conflicts),
    }
}

pub(crate) fn normalize_server_url(url: &str) -> String {
    url.trim().trim_end_matches('/').to_string()
}

#[derive(Debug, Clone)]
struct UploadPhaseError {
    kind: SyncErrorKind,
    message: String,
}

fn classify_sync_error(err: &anyhow::Error) -> SyncErrorKind {
    err.chain()
        .find_map(|cause| cause.downcast_ref::<SyncClientError>())
        .map(SyncClientError::kind)
        .unwrap_or(SyncErrorKind::Other)
}

/// Classify non-fatal upload-phase errors after push/pull DB sync succeeded.
///
/// Auth and offline/network upload errors escalate connection state so the worker
/// applies backoff instead of spinning against an unauthorized or unreachable server.
/// File-specific upload errors (e.g. missing file, SHA-256 mismatch) preserve
/// `last_error` visibility while keeping state `Synced` so a broken local file
/// cannot starve normal DB metadata sync via exponential backoff.
fn classify_upload_errors(
    upload_errors: &[UploadPhaseError],
) -> (SyncConnectionState, SyncErrorKind, Option<String>) {
    if upload_errors.is_empty() {
        return (SyncConnectionState::Synced, SyncErrorKind::Other, None);
    }
    let last_error = Some(
        upload_errors
            .iter()
            .map(|e| e.message.as_str())
            .collect::<Vec<_>>()
            .join("; "),
    );
    let (state, kind) = if upload_errors.iter().any(|e| e.kind == SyncErrorKind::Auth) {
        (SyncConnectionState::Error, SyncErrorKind::Auth)
    } else if upload_errors
        .iter()
        .any(|e| e.kind == SyncErrorKind::Offline)
    {
        (SyncConnectionState::Offline, SyncErrorKind::Offline)
    } else {
        (SyncConnectionState::Synced, SyncErrorKind::Other)
    };
    (state, kind, last_error)
}

fn next_worker_backoff_state(
    status: &SyncRuntimeStatus,
    error_kind: SyncErrorKind,
    consecutive_failures: u32,
) -> (u32, bool) {
    match status.state {
        SyncConnectionState::Synced => (0, false),
        SyncConnectionState::Error | SyncConnectionState::Offline => (
            consecutive_failures.saturating_add(1),
            error_kind == SyncErrorKind::Auth,
        ),
        SyncConnectionState::ConnectedSyncing => (consecutive_failures, false),
    }
}

fn compute_retry_delay_secs(
    base_interval_secs: u64,
    consecutive_failures: u32,
    is_auth_failure: bool,
) -> u64 {
    let base = base_interval_secs.clamp(MIN_SYNC_INTERVAL_SECS, MAX_SYNC_INTERVAL_SECS);
    if consecutive_failures == 0 {
        return base;
    }

    let floor = if is_auth_failure {
        base.max(AUTH_BACKOFF_MIN_SECS)
    } else {
        base
    };
    let shift = consecutive_failures.saturating_sub(1).min(6);
    let raw = floor.saturating_mul(1u64 << shift).min(MAX_BACKOFF_SECS);

    // Add small pseudo-random jitter (up to +15%) without introducing a new RNG dependency.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    let jitter_max = (raw / 7).max(1);
    let jitter = nanos % (jitter_max + 1);
    raw.saturating_add(jitter).min(MAX_BACKOFF_SECS)
}

fn split_push_batches(changes: &[SyncChange]) -> Vec<&[SyncChange]> {
    let mut batches = Vec::new();
    let mut start = 0usize;
    let mut current_bytes = 0usize;

    for (idx, change) in changes.iter().enumerate() {
        let approx_bytes = serde_json::to_vec(change).map(|v| v.len()).unwrap_or(0);
        let count_in_batch = idx - start;
        if count_in_batch > 0
            && (count_in_batch >= PUSH_BATCH_SIZE
                || current_bytes.saturating_add(approx_bytes) > MAX_PUSH_BATCH_BYTES)
        {
            batches.push(&changes[start..idx]);
            start = idx;
            current_bytes = 0;
        }
        current_bytes = current_bytes.saturating_add(approx_bytes);
    }

    if start < changes.len() {
        batches.push(&changes[start..]);
    }
    batches
}

#[derive(Debug, Clone, Copy)]
struct LocalFileFingerprint {
    len: u64,
    modified: Option<SystemTime>,
}

fn capture_regular_file_fingerprint(path: &Path) -> Result<LocalFileFingerprint> {
    let meta = fs::symlink_metadata(path)
        .with_context(|| format!("Failed to stat local file {:?}", path))?;
    if !meta.file_type().is_file() {
        bail!(
            "Refusing to operate on non-regular file (symlink/directory) at {:?}",
            path
        );
    }
    Ok(LocalFileFingerprint {
        len: meta.len(),
        modified: meta.modified().ok(),
    })
}

fn remove_local_file_verified(path: &Path, expected: LocalFileFingerprint) -> Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(err).with_context(|| format!("Failed to stat local file {:?}", path));
        }
    };
    if !meta.file_type().is_file() {
        bail!(
            "Refusing to delete non-regular file (symlink/directory) at {:?}",
            path
        );
    }
    let current_modified = meta.modified().ok();
    if meta.len() != expected.len || current_modified != expected.modified {
        bail!(
            "Refusing to delete local file {:?}: file changed on disk since upload verification",
            path
        );
    }
    remove_local_file_if_exists(path)
}

fn should_persist_tombstone_gc_timestamp(failed_count: usize) -> bool {
    failed_count == 0
}

fn should_run_tombstone_gc(last_run_rfc3339: Option<&str>, now_unix_secs: i64) -> bool {
    let Some(raw) = last_run_rfc3339.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let Some(last) = parse_sync_timestamp(raw) else {
        return true;
    };
    now_unix_secs.saturating_sub(last.timestamp()) >= TOMBSTONE_GC_INTERVAL_SECS
}

fn is_in_tombstone_gc_failure_cooldown(
    last_failure_unix_secs: Option<i64>,
    now_unix_secs: i64,
) -> bool {
    match last_failure_unix_secs {
        Some(failed_at) => {
            now_unix_secs.saturating_sub(failed_at) < TOMBSTONE_GC_FAILURE_COOLDOWN_SECS
        }
        None => false,
    }
}

async fn maybe_run_local_tombstone_gc(db: &Database, last_failure_unix_secs: &mut Option<i64>) {
    let now_unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if is_in_tombstone_gc_failure_cooldown(*last_failure_unix_secs, now_unix_secs) {
        return;
    }

    let db_for_check = db.clone();
    let last_run = match tauri::async_runtime::spawn_blocking(move || {
        db_for_check.get_setting(LAST_TOMBSTONE_GC_SETTING_KEY)
    })
    .await
    {
        Ok(Ok(val)) => val,
        Ok(Err(err)) => {
            *last_failure_unix_secs = Some(now_unix_secs);
            tracing::warn!(error = %err, "Failed to read tombstone GC timestamp");
            return;
        }
        Err(err) => {
            *last_failure_unix_secs = Some(now_unix_secs);
            tracing::error!(error = %err, "Tombstone GC check task failed");
            return;
        }
    };

    if !should_run_tombstone_gc(last_run.as_deref(), now_unix_secs) {
        return;
    }

    let db_for_gc = db.clone();
    let result = tauri::async_runtime::spawn_blocking(move || -> Result<_> {
        let resume_dir = get_resume_storage_dir()?;
        let att_dir = get_job_description_storage_dir()?;
        let report = db_for_gc.gc_expired_tombstone_blobs(
            StorageAuditScope::Local,
            &resume_dir,
            &att_dir,
            TOMBSTONE_BLOB_RETENTION_DAYS,
            false,
        )?;
        if should_persist_tombstone_gc_timestamp(report.failed_count) {
            db_for_gc.set_setting(LAST_TOMBSTONE_GC_SETTING_KEY, &now_sync_timestamp())?;
        }
        Ok(report)
    })
    .await;

    match result {
        Ok(Ok(report)) => {
            if report.failed_count > 0 {
                *last_failure_unix_secs = Some(now_unix_secs);
            } else {
                *last_failure_unix_secs = None;
            }
            if report.failed_count > 0 {
                tracing::warn!(
                    deleted = report.deleted_count,
                    failed = report.failed_count,
                    bytes_freed = report.bytes_freed,
                    "Tombstone blob GC finished with failures"
                );
            } else if report.deleted_count > 0 {
                tracing::info!(
                    deleted = report.deleted_count,
                    failed = report.failed_count,
                    bytes_freed = report.bytes_freed,
                    "Tombstone blob GC finished"
                );
            }
        }
        Ok(Err(err)) => {
            *last_failure_unix_secs = Some(now_unix_secs);
            tracing::warn!(error = %err, "Tombstone blob GC failed");
        }
        Err(err) => {
            *last_failure_unix_secs = Some(now_unix_secs);
            tracing::error!(error = %err, "Tombstone blob GC task failed");
        }
    }
}

fn detect_and_reset_cursor_on_server_url_change(
    db: &Database,
    normalized_url: &str,
) -> Result<bool> {
    if normalized_url.is_empty() {
        return Ok(false);
    }
    let prev = db
        .get_setting(LAST_SERVER_URL_SETTING_KEY)?
        .map(|s| normalize_server_url(&s))
        .filter(|s| !s.is_empty());
    match prev {
        Some(prev_url) if prev_url != normalized_url => {
            db.set_last_pull_seq(0)?;
            db.set_setting(LAST_SERVER_URL_SETTING_KEY, normalized_url)?;
            Ok(true)
        }
        None => {
            db.set_setting(LAST_SERVER_URL_SETTING_KEY, normalized_url)?;
            Ok(false)
        }
        Some(_) => Ok(false),
    }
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
    run_sync_cycle_with_error_kind(app, db, config).await.0
}

async fn run_sync_cycle_with_error_kind(
    app: &tauri::AppHandle,
    db: &Database,
    config: &SyncConfig,
) -> (SyncRuntimeStatus, SyncErrorKind) {
    let manager = app.state::<SyncManager>();
    let _guard = tokio::select! {
        biased;
        _ = manager.shutdown_notified() => return (manager.status(), SyncErrorKind::Other),
        guard = manager.cycle_lock().lock() => guard,
    };
    if manager.is_shutting_down() {
        return (manager.status(), SyncErrorKind::Other);
    }

    // Reload config off the async runtime after acquiring cycle_lock so queued cycles
    // never run with stale settings or swallow keyring/config errors.
    let mut active_config = match tauri::async_runtime::spawn_blocking(load_sync_config).await {
        Ok(Ok(cfg)) => cfg,
        Ok(Err(err)) => {
            let msg = format!("Failed to load sync config: {err}");
            tracing::error!(error = %err, "Failed to load sync config");
            let status = make_status_async(
                SyncConnectionState::Error,
                db,
                config.last_sync_seq,
                config.last_synced_at.clone(),
                Some(msg),
                0,
            )
            .await;
            manager.set_status(app, status.clone());
            return (status, SyncErrorKind::Other);
        }
        Err(err) => {
            let msg = format!("Sync config load task failed: {err}");
            tracing::error!(error = %err, "Sync config load task failed");
            let status = make_status_async(
                SyncConnectionState::Error,
                db,
                config.last_sync_seq,
                config.last_synced_at.clone(),
                Some(msg),
                0,
            )
            .await;
            manager.set_status(app, status.clone());
            return (status, SyncErrorKind::Other);
        }
    };
    let normalized_url = normalize_server_url(&active_config.server_url);

    let db_url_changed = if !normalized_url.is_empty() {
        let db_for_url = db.clone();
        let url_owned = normalized_url.clone();
        match tauri::async_runtime::spawn_blocking(move || {
            detect_and_reset_cursor_on_server_url_change(&db_for_url, &url_owned)
        })
        .await
        {
            Ok(Ok(changed)) => changed,
            Ok(Err(err)) => {
                tracing::warn!(error = %err, "Failed to check/reset server URL cursor");
                false
            }
            Err(err) => {
                tracing::error!(error = %err, "Server URL cursor check task failed");
                false
            }
        }
    } else {
        false
    };
    let mem_url_changed =
        !normalized_url.is_empty() && manager.record_server_url_changed(&normalized_url);
    let url_changed = db_url_changed || mem_url_changed;

    let mut initial_seq = if url_changed {
        tracing::info!("Server URL changed; resetting pull cursor to 0");
        if mem_url_changed && !db_url_changed {
            let db_for_reset = db.clone();
            match tauri::async_runtime::spawn_blocking(move || db_for_reset.set_last_pull_seq(0))
                .await
            {
                Ok(Ok(())) => {}
                Ok(Err(err)) => {
                    tracing::warn!(error = %err, "Failed to reset pull cursor in SQLite");
                }
                Err(err) => {
                    tracing::error!(error = %err, "Pull cursor reset task failed");
                }
            }
        }
        active_config.last_sync_seq = 0;
        active_config.last_synced_at = None;
        let expected_url = normalized_url.clone();
        match tauri::async_runtime::spawn_blocking(move || {
            update_sync_config(|cfg| {
                if normalize_server_url(&cfg.server_url) != expected_url {
                    return false;
                }
                cfg.last_sync_seq = 0;
                cfg.last_synced_at = None;
                true
            })
        })
        .await
        {
            Ok(Ok(_)) => {}
            Ok(Err(err)) => {
                tracing::warn!(error = %err, "Failed to reset persisted sync cursor");
            }
            Err(err) => {
                tracing::error!(error = %err, "Reset persisted sync cursor task failed");
            }
        }
        0
    } else {
        let db_for_seq = db.clone();
        let persisted_seq = match tauri::async_runtime::spawn_blocking(move || {
            db_for_seq.get_last_pull_seq()
        })
        .await
        {
            Ok(Ok(seq)) => seq,
            Ok(Err(err)) => {
                tracing::warn!(
                    error = %err,
                    "Failed to read SQLite pull cursor; using config cursor"
                );
                active_config.last_sync_seq
            }
            Err(err) => {
                tracing::error!(
                    error = %err,
                    "Pull cursor read task failed; using config cursor"
                );
                active_config.last_sync_seq
            }
        };
        persisted_seq.max(active_config.last_sync_seq)
    };

    if !active_config.enabled || normalized_url.is_empty() {
        let status = make_status_async(
            SyncConnectionState::Offline,
            db,
            initial_seq,
            active_config.last_synced_at.clone(),
            None,
            0,
        )
        .await;
        manager.set_status(app, status.clone());
        return (status, SyncErrorKind::Other);
    }

    let syncing = make_status_async(
        SyncConnectionState::ConnectedSyncing,
        db,
        initial_seq,
        active_config.last_synced_at.clone(),
        None,
        0,
    )
    .await;
    manager.set_status(app, syncing);

    let client = match SyncClient::from_config(&active_config) {
        Ok(c) => c,
        Err(err) => {
            let status = make_status_async(
                SyncConnectionState::Error,
                db,
                initial_seq,
                active_config.last_synced_at.clone(),
                Some(err.to_string()),
                0,
            )
            .await;
            manager.set_status(app, status.clone());
            return (status, SyncErrorKind::Other);
        }
    };

    match execute_sync_phases(db, &active_config, &client, manager.inner(), initial_seq).await {
        Ok((new_seq, synced_at, conflict_count, upload_errors)) => {
            if conflict_count > 0 {
                tracing::info!(conflict_count, "Sync cycle resolved conflicts");
            }
            let (state, error_kind, last_error) = classify_upload_errors(&upload_errors);
            let status = make_status_async(
                state,
                db,
                new_seq,
                Some(synced_at),
                last_error,
                conflict_count,
            )
            .await;
            manager.set_status(app, status.clone());
            (status, error_kind)
        }
        Err(err) if err.downcast_ref::<SyncCancelled>().is_some() => {
            tracing::info!("Sync cycle cancelled due to application shutdown");
            (manager.status(), SyncErrorKind::Other)
        }
        Err(err) => {
            let error_kind = classify_sync_error(&err);
            let msg = err.to_string();
            let state = if error_kind == SyncErrorKind::Offline {
                SyncConnectionState::Offline
            } else {
                SyncConnectionState::Error
            };
            if url_changed {
                initial_seq = 0;
            }
            let status = make_status_async(
                state,
                db,
                initial_seq,
                active_config.last_synced_at.clone(),
                Some(msg),
                0,
            )
            .await;
            manager.set_status(app, status.clone());
            (status, error_kind)
        }
    }
}

async fn push_dirty_changes_batched(
    db: &Database,
    config: &SyncConfig,
    client: &SyncClient,
    manager: &SyncManager,
    mut observed_server_seq: i64,
) -> Result<(i64, usize)> {
    // Keyset-paginate over `(table_index, rowid)` because pushed rows stay
    // `sync_seq = 0` until echoed back by the server during pull sync.
    let mut cursor: Option<DirtyChangeCursor> = None;
    let mut conflicts = 0usize;

    loop {
        let db_for_push = db.clone();
        let page_cursor = cursor.clone();
        let (dirty_changes, next_cursor) = tauri::async_runtime::spawn_blocking(move || {
            db_for_push.collect_dirty_changes_page(page_cursor.as_ref(), MAX_PUSH_CHANGES)
        })
        .await
        .context("Failed to join collect_dirty_changes_page task")??;

        if !dirty_changes.is_empty() {
            for batch in split_push_batches(&dirty_changes) {
                let push_req = SyncPushRequest {
                    device_id: Some(config.device_id.clone()),
                    changes: batch.to_vec(),
                };
                let push_res = run_cancellable(manager, client.push_changes(&push_req)).await?;
                observed_server_seq = observed_server_seq.max(push_res.server_seq);
                conflicts += push_res.conflicts.len();

                let terminal_conflicts: Vec<SyncConflict> = push_res
                    .conflicts
                    .into_iter()
                    .filter(|c| is_terminal_conflict_reason(&c.reason))
                    .collect();
                if !terminal_conflicts.is_empty() {
                    let db_for_quarantine = db.clone();
                    let quarantined = tauri::async_runtime::spawn_blocking(move || {
                        db_for_quarantine.quarantine_sync_conflicts(&terminal_conflicts)
                    })
                    .await
                    .context("Failed to join quarantine_sync_conflicts task")??;
                    if quarantined > 0 {
                        tracing::warn!(quarantined, "Quarantined terminal sync conflicts");
                    }
                }
            }
        }

        match next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }

    Ok((observed_server_seq, conflicts))
}

async fn persist_cursor_if_same_server(expected_config: &SyncConfig, cursor: i64, synced_at: &str) {
    let expected_url = normalize_server_url(&expected_config.server_url);
    let synced_at_owned = synced_at.to_string();
    match tauri::async_runtime::spawn_blocking(move || {
        update_sync_config(|cfg| {
            if normalize_server_url(&cfg.server_url) != expected_url {
                return false;
            }
            cfg.last_sync_seq = cursor;
            cfg.last_synced_at = Some(synced_at_owned);
            true
        })
    })
    .await
    {
        Ok(Ok(_)) => {}
        Ok(Err(err)) => {
            tracing::warn!(cursor, error = %err, "Failed to persist sync cursor");
        }
        Err(err) => {
            tracing::error!(cursor, error = %err, "Sync cursor persistence task failed");
        }
    }
}

async fn execute_sync_phases(
    db: &Database,
    config: &SyncConfig,
    client: &SyncClient,
    manager: &SyncManager,
    initial_seq: i64,
) -> Result<(i64, String, usize, Vec<UploadPhaseError>)> {
    // 1. Collect and push dirty local rows in bounded, byte-size-aware batches.
    let (mut observed_server_seq, mut conflict_count) =
        push_dirty_changes_batched(db, config, client, manager, initial_seq).await?;

    // 2. Pull remote changes in pages of 200 and apply locally.
    let mut cursor = initial_seq;
    let mut pages_pulled = 0usize;
    loop {
        pages_pulled += 1;
        let page = run_cancellable(manager, client.pull_changes(cursor, PULL_PAGE_LIMIT)).await?;
        observed_server_seq = observed_server_seq.max(page.server_seq);

        let changes = page.changes;
        let next_seq = page.next_seq;
        let has_more = page.has_more;

        let db_for_pull = db.clone();
        let applied = tauri::async_runtime::spawn_blocking(move || {
            db_for_pull.apply_sync_pull(&changes, next_seq)
        })
        .await
        .context("Failed to join apply_sync_pull task")??;

        conflict_count += applied.conflicts.len();
        let new_cursor = applied.cursor_seq;
        let progressed = new_cursor > cursor;
        cursor = new_cursor;

        if !has_more {
            break;
        }
        if !progressed {
            bail!(
                "Pull sync stopped making progress at cursor {cursor} (server reported has_more=true)"
            );
        }
        if pages_pulled >= MAX_PULL_PAGES {
            bail!("Pull sync exceeded safety limit of {MAX_PULL_PAGES} pages");
        }
    }

    // Replay out-of-order FK conflicts from earlier pull pages once later pages deliver their parents.
    let db_for_replay = db.clone();
    match tauri::async_runtime::spawn_blocking(move || db_for_replay.replay_pull_conflicts()).await
    {
        Ok(Ok(replayed)) => {
            if replayed.applied > 0 || !replayed.conflicts.is_empty() {
                tracing::info!(
                    applied = replayed.applied,
                    remaining_conflicts = replayed.conflicts.len(),
                    "Replayed pull conflicts"
                );
            }
            conflict_count += replayed.conflicts.len();
        }
        Ok(Err(err)) => {
            tracing::warn!(error = %err, "Failed to replay pull conflicts");
        }
        Err(err) => {
            tracing::error!(error = %err, "Pull conflict replay task failed");
        }
    }

    let synced_at = now_sync_timestamp();

    // Persist cursor + last_synced_at in sync_config.json without clobbering user settings.
    persist_cursor_if_same_server(config, cursor, &synced_at).await;

    // 3. Drain pending_upload queue with SHA-256 verification and optional server_only cleanup.
    let (uploaded_count, mut upload_errors) =
        drain_pending_uploads(db, config, client, manager).await;
    if manager.is_shutting_down() {
        return Err(SyncCancelled.into());
    }

    // Push updated `has_remote = 1` / storage metadata immediately when any upload succeeded.
    if uploaded_count > 0 {
        match push_dirty_changes_batched(db, config, client, manager, observed_server_seq).await {
            Ok((seq, follow_up_conflicts)) => {
                observed_server_seq = seq;
                conflict_count += follow_up_conflicts;

                // Pull echo so newly pushed upload metadata receives its server `sync_seq`
                // and `pending_changes` clears right after uploads finish.
                match run_cancellable(manager, client.pull_changes(cursor, PULL_PAGE_LIMIT)).await {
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
                                let new_cursor = applied.cursor_seq;
                                if new_cursor > cursor {
                                    cursor = new_cursor;
                                    persist_cursor_if_same_server(config, cursor, &synced_at).await;
                                }
                            }
                            Ok(Err(err)) => {
                                upload_errors.push(UploadPhaseError {
                                    kind: SyncErrorKind::Other,
                                    message: format!("Post-upload pull echo apply failed: {err}"),
                                });
                            }
                            Err(err) => {
                                upload_errors.push(UploadPhaseError {
                                    kind: SyncErrorKind::Other,
                                    message: format!("Post-upload pull echo task failed: {err}"),
                                });
                            }
                        }
                    }
                    Err(err) if err.downcast_ref::<SyncCancelled>().is_some() => {
                        return Err(err);
                    }
                    Err(err) => {
                        upload_errors.push(UploadPhaseError {
                            kind: classify_sync_error(&err),
                            message: format!("Post-upload pull echo failed: {err}"),
                        });
                    }
                }
            }
            Err(err) if err.downcast_ref::<SyncCancelled>().is_some() => {
                return Err(err);
            }
            Err(err) => {
                upload_errors.push(UploadPhaseError {
                    kind: classify_sync_error(&err),
                    message: format!("Post-upload metadata push failed: {err}"),
                });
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
    manager: &SyncManager,
) -> (usize, Vec<UploadPhaseError>) {
    let db_for_list = db.clone();
    let pending = match tauri::async_runtime::spawn_blocking(move || {
        db_for_list.list_storage_items(None, Some(StorageLocation::Pending))
    })
    .await
    {
        Ok(Ok(items)) => items,
        Ok(Err(err)) => {
            return (
                0,
                vec![UploadPhaseError {
                    kind: SyncErrorKind::Other,
                    message: format!("Failed to list pending uploads: {err}"),
                }],
            )
        }
        Err(err) => {
            return (
                0,
                vec![UploadPhaseError {
                    kind: SyncErrorKind::Other,
                    message: format!("Pending upload list task failed: {err}"),
                }],
            )
        }
    };

    let mut succeeded = 0usize;
    let mut errors = Vec::new();
    for item in pending {
        if manager.is_shutting_down() {
            break;
        }
        match upload_single_pending_item(
            db,
            client,
            manager,
            item.kind,
            &item.id,
            item.sha256.as_deref(),
            config.default_storage_mode,
        )
        .await
        {
            Ok(()) => succeeded += 1,
            Err(err) if err.downcast_ref::<SyncCancelled>().is_some() => break,
            Err(err) => {
                let kind = classify_sync_error(&err);
                errors.push(UploadPhaseError {
                    kind,
                    message: format!("{} '{}': {err}", item.kind, item.id),
                });
                if matches!(kind, SyncErrorKind::Auth | SyncErrorKind::Offline) {
                    errors.push(UploadPhaseError {
                        kind,
                        message: "Aborted remaining pending uploads due to auth/network error"
                            .to_string(),
                    });
                    break;
                }
            }
        }
    }
    (succeeded, errors)
}

async fn upload_single_pending_item(
    db: &Database,
    client: &SyncClient,
    manager: &SyncManager,
    kind: FileKind,
    id: &str,
    expected_sha256: Option<&str>,
    storage_mode: DefaultStorageMode,
) -> Result<()> {
    let id_owned = id.to_string();
    let db_for_path = db.clone();
    let (_, file_path) = tauri::async_runtime::spawn_blocking(move || {
        resolve_local_file_record(&db_for_path, kind, &id_owned)
    })
    .await
    .context("Resolve local file path task failed")??;

    let fp_path = file_path.clone();
    let (fingerprint, local_sha) = tauri::async_runtime::spawn_blocking(move || -> Result<_> {
        let fp = capture_regular_file_fingerprint(&fp_path)?;
        let sha = compute_file_sha256(&fp_path)?;
        Ok((fp, sha))
    })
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
    let uploaded = run_cancellable(
        manager,
        client.upload_file(kind, id, &file_path, &local_sha),
    )
    .await?;

    let id_for_db = id.to_string();
    let sha_for_db = uploaded.sha256.clone();
    let verified_at = uploaded.verified_at.clone();
    let db_for_mark = db.clone();
    tauri::async_runtime::spawn_blocking(move || {
        db_for_mark.mark_file_uploaded(kind, &id_for_db, &sha_for_db, &verified_at)
    })
    .await
    .context("Mark uploaded task failed")??;

    // For server_only mode, delete local file ONLY after upload + checksum verification succeeded,
    // SQLite's last-copy guard allows marking it removed, and TOCTOU metadata check passes.
    if storage_mode == DefaultStorageMode::ServerOnly {
        let id_for_remove = id.to_string();
        let db_for_remove = db.clone();
        tauri::async_runtime::spawn_blocking(move || {
            db_for_remove.mark_file_local_removed(kind, &id_for_remove)
        })
        .await
        .context("Mark local removed task failed")??;

        let path_for_del = file_path.clone();
        tauri::async_runtime::spawn_blocking(move || {
            remove_local_file_verified(&path_for_del, fingerprint)
        })
        .await
        .context("Remove local file task failed")??;
    }

    Ok(())
}

/// Spawn the background sync scheduler loop bound to the Tauri app runtime.
pub fn spawn_sync_worker(app_handle: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut consecutive_failures: u32 = 0;
        let mut last_tombstone_gc_failure: Option<i64> = None;

        loop {
            let manager = app_handle.state::<SyncManager>().inner().clone();
            if manager.is_shutting_down() {
                break;
            }
            let db = app_handle.state::<Database>().inner().clone();

            // Run local tombstone blob GC on startup and every 24h even when offline or unconfigured.
            maybe_run_local_tombstone_gc(&db, &mut last_tombstone_gc_failure).await;
            if manager.is_shutting_down() {
                break;
            }

            let cfg = match tauri::async_runtime::spawn_blocking(load_sync_config).await {
                Ok(Ok(cfg)) => cfg,
                Ok(Err(err)) => {
                    consecutive_failures = consecutive_failures.saturating_add(1);
                    let status = make_status_async(
                        SyncConnectionState::Error,
                        &db,
                        0,
                        None,
                        Some(format!("Failed to load sync config: {err}")),
                        0,
                    )
                    .await;
                    manager.set_status(&app_handle, status);
                    let delay = compute_retry_delay_secs(60, consecutive_failures, false);
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(delay)) => {}
                        _ = manager.notified() => {
                            consecutive_failures = 0;
                        }
                        _ = manager.shutdown_notified() => break,
                    }
                    continue;
                }
                Err(err) => {
                    consecutive_failures = consecutive_failures.saturating_add(1);
                    let status = make_status_async(
                        SyncConnectionState::Error,
                        &db,
                        0,
                        None,
                        Some(format!("Sync config load task failed: {err}")),
                        0,
                    )
                    .await;
                    manager.set_status(&app_handle, status);
                    let delay = compute_retry_delay_secs(60, consecutive_failures, false);
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(delay)) => {}
                        _ = manager.notified() => {
                            consecutive_failures = 0;
                        }
                        _ = manager.shutdown_notified() => break,
                    }
                    continue;
                }
            };

            let mut auth_failure = false;
            if cfg.enabled && !cfg.server_url.trim().is_empty() {
                let (status, error_kind) =
                    run_sync_cycle_with_error_kind(&app_handle, &db, &cfg).await;
                if manager.is_shutting_down() {
                    break;
                }
                let (next_failures, next_auth_failure) =
                    next_worker_backoff_state(&status, error_kind, consecutive_failures);
                consecutive_failures = next_failures;
                auth_failure = next_auth_failure;
            } else {
                consecutive_failures = 0;
                let db_for_seq = db.clone();
                let seq = match tauri::async_runtime::spawn_blocking(move || {
                    db_for_seq.get_last_pull_seq()
                })
                .await
                {
                    Ok(Ok(s)) => s.max(cfg.last_sync_seq),
                    Ok(Err(err)) => {
                        tracing::warn!(
                            error = %err,
                            "Failed to read SQLite pull cursor; using config cursor"
                        );
                        cfg.last_sync_seq
                    }
                    Err(err) => {
                        tracing::error!(
                            error = %err,
                            "Pull cursor read task failed; using config cursor"
                        );
                        cfg.last_sync_seq
                    }
                };
                let status = make_status_async(
                    SyncConnectionState::Offline,
                    &db,
                    seq,
                    cfg.last_synced_at.clone(),
                    None,
                    0,
                )
                .await;
                manager.set_status(&app_handle, status);
            }

            let wait_secs = compute_retry_delay_secs(
                cfg.sync_interval_secs,
                consecutive_failures,
                auth_failure,
            );
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(wait_secs)) => {}
                _ = manager.notified() => {
                    consecutive_failures = 0;
                }
                _ = manager.shutdown_notified() => break,
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_delay_applies_exponential_and_auth_backoff() {
        assert_eq!(compute_retry_delay_secs(10, 0, false), 10);
        let first_err = compute_retry_delay_secs(10, 1, false);
        assert!((10..=12).contains(&first_err), "got {first_err}");
        let second_err = compute_retry_delay_secs(10, 2, false);
        assert!((20..=24).contains(&second_err), "got {second_err}");

        let auth_err = compute_retry_delay_secs(5, 1, true);
        assert!(
            (AUTH_BACKOFF_MIN_SECS..=MAX_BACKOFF_SECS).contains(&auth_err),
            "got {auth_err}"
        );
    }

    #[test]
    fn classify_sync_error_and_terminal_conflict_helpers() {
        let auth_401: anyhow::Error = SyncClientError::from_status(
            reqwest::StatusCode::UNAUTHORIZED,
            "Health check failed (401 Unauthorized): bad token",
        )
        .into();
        let auth_403_wrapped: anyhow::Error = anyhow::Error::new(SyncClientError::from_status(
            reqwest::StatusCode::FORBIDDEN,
            "Pull sync changes failed (403 Forbidden): denied",
        ))
        .context("wrapped");
        let server_500: anyhow::Error = SyncClientError::from_status(
            reqwest::StatusCode::INTERNAL_SERVER_ERROR,
            "Pull sync changes failed (500 Internal Server Error)",
        )
        .into();
        let offline_err: anyhow::Error =
            SyncClientError::new(SyncErrorKind::Offline, None, "connection refused").into();
        let plain_msg_with_401 = anyhow::anyhow!("note mentions 401 unauthorized in body");

        assert_eq!(classify_sync_error(&auth_401), SyncErrorKind::Auth);
        assert_eq!(classify_sync_error(&auth_403_wrapped), SyncErrorKind::Auth);
        assert_eq!(classify_sync_error(&server_500), SyncErrorKind::Other);
        assert_eq!(classify_sync_error(&offline_err), SyncErrorKind::Offline);
        assert_eq!(
            classify_sync_error(&plain_msg_with_401),
            SyncErrorKind::Other
        );

        assert!(is_terminal_conflict_reason("unique_constraint_conflict"));
        assert!(is_terminal_conflict_reason(
            "foreign_key_constraint_conflict"
        ));
        assert!(!is_terminal_conflict_reason("stale_timestamp"));
    }

    #[test]
    fn split_push_batches_respects_count_and_byte_limits() {
        let make_change = |id: &str, text_len: usize| SyncChange {
            table: localats_core::models::sync::SyncTable::Clients,
            id: id.to_string(),
            payload: {
                let mut m = serde_json::Map::new();
                m.insert(
                    "notes".to_string(),
                    serde_json::Value::String("x".repeat(text_len)),
                );
                m
            },
            updated_at: "2026-12-26T00:00:00Z".to_string(),
            deleted_at: None,
            sync_seq: 0,
            origin_device_id: None,
        };

        let many: Vec<SyncChange> = (0..250).map(|i| make_change(&i.to_string(), 10)).collect();
        let batches = split_push_batches(&many);
        assert_eq!(batches.len(), 3);
        assert_eq!(batches[0].len(), 100);
        assert_eq!(batches[1].len(), 100);
        assert_eq!(batches[2].len(), 50);

        let large: Vec<SyncChange> = (0..3)
            .map(|i| make_change(&i.to_string(), 10 * 1024 * 1024))
            .collect();
        let large_batches = split_push_batches(&large);
        assert_eq!(large_batches.len(), 2);
        assert_eq!(large_batches[0].len(), 2);
        assert_eq!(large_batches[1].len(), 1);
    }

    #[test]
    fn remove_local_file_verified_rejects_modified_and_non_regular() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("doc.pdf");
        fs::write(&path, b"original").expect("write");
        let fp = capture_regular_file_fingerprint(&path).expect("fingerprint");

        // Modified length must fail.
        fs::write(&path, b"modified-longer").expect("rewrite");
        assert!(remove_local_file_verified(&path, fp).is_err());
        assert!(path.exists());

        // Matching fingerprint succeeds.
        let fp2 = capture_regular_file_fingerprint(&path).expect("fingerprint2");
        remove_local_file_verified(&path, fp2).expect("remove verified");
        assert!(!path.exists());

        #[cfg(unix)]
        {
            let target = dir.path().join("target.pdf");
            let link = dir.path().join("link.pdf");
            fs::write(&target, b"secret").expect("write target");
            std::os::unix::fs::symlink(&target, &link).expect("symlink");
            assert!(capture_regular_file_fingerprint(&link).is_err());
        }
    }

    #[test]
    fn sync_manager_shutdown_and_server_url_tracking() {
        let manager = SyncManager::new();
        assert!(!manager.is_shutting_down());
        manager.shutdown();
        assert!(manager.is_shutting_down());

        assert!(!manager.record_server_url_changed("https://a.example.com"));
        assert!(!manager.record_server_url_changed("https://a.example.com"));
        assert!(manager.record_server_url_changed("https://b.example.com"));
    }

    #[test]
    fn should_run_tombstone_gc_respects_24h_window() {
        let base_rfc3339 = "2026-12-26T12:00:00Z";
        let base_secs = parse_sync_timestamp(base_rfc3339)
            .expect("valid timestamp")
            .timestamp();

        assert!(should_run_tombstone_gc(None, base_secs));
        assert!(should_run_tombstone_gc(Some(""), base_secs));
        assert!(should_run_tombstone_gc(Some("not-a-timestamp"), base_secs));

        // Less than 24h ago.
        assert!(!should_run_tombstone_gc(
            Some(base_rfc3339),
            base_secs + TOMBSTONE_GC_INTERVAL_SECS - 1
        ));

        // Exactly 24h ago and later.
        assert!(should_run_tombstone_gc(
            Some(base_rfc3339),
            base_secs + TOMBSTONE_GC_INTERVAL_SECS
        ));
        assert!(should_run_tombstone_gc(
            Some(base_rfc3339),
            base_secs + TOMBSTONE_GC_INTERVAL_SECS + 3600
        ));
    }

    #[test]
    fn tombstone_gc_failure_cooldown_waits_one_hour() {
        let failed_at = 1_700_000_000i64;
        assert!(!is_in_tombstone_gc_failure_cooldown(None, failed_at));
        assert!(is_in_tombstone_gc_failure_cooldown(
            Some(failed_at),
            failed_at + 5
        ));
        assert!(is_in_tombstone_gc_failure_cooldown(
            Some(failed_at),
            failed_at + TOMBSTONE_GC_FAILURE_COOLDOWN_SECS - 1
        ));
        assert!(!is_in_tombstone_gc_failure_cooldown(
            Some(failed_at),
            failed_at + TOMBSTONE_GC_FAILURE_COOLDOWN_SECS
        ));
    }

    #[test]
    fn detect_and_reset_cursor_persists_server_url_and_resets_pull_seq() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path().join("test.db")).expect("open db");

        // First observation records URL and preserves any existing cursor.
        db.set_last_pull_seq(42).expect("set initial seq");
        assert!(
            !detect_and_reset_cursor_on_server_url_change(&db, "https://a.example.com")
                .expect("first url")
        );
        assert_eq!(db.get_last_pull_seq().expect("seq"), 42);
        assert_eq!(
            db.get_setting(LAST_SERVER_URL_SETTING_KEY)
                .expect("setting"),
            Some("https://a.example.com".to_string())
        );

        // Same URL keeps cursor intact.
        assert!(
            !detect_and_reset_cursor_on_server_url_change(&db, "https://a.example.com")
                .expect("same url")
        );
        assert_eq!(db.get_last_pull_seq().expect("seq"), 42);

        // Changed URL immediately resets SQLite pull cursor to 0 and persists new URL.
        assert!(
            detect_and_reset_cursor_on_server_url_change(&db, "https://b.example.com")
                .expect("changed url")
        );
        assert_eq!(db.get_last_pull_seq().expect("seq reset"), 0);
        assert_eq!(
            db.get_setting(LAST_SERVER_URL_SETTING_KEY)
                .expect("setting updated"),
            Some("https://b.example.com".to_string())
        );

        // Simulated restart with new URL sees no change and stays at 0.
        assert!(
            !detect_and_reset_cursor_on_server_url_change(&db, "https://b.example.com")
                .expect("after restart")
        );
        assert_eq!(db.get_last_pull_seq().expect("seq stays 0"), 0);
    }

    #[test]
    fn maybe_run_local_tombstone_gc_only_persists_timestamp_when_no_failures() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path().join("gc.db")).expect("open db");
        let resume_dir = dir.path().join("resumes");
        let att_dir = dir.path().join("attachments");
        fs::create_dir_all(&resume_dir).expect("resume dir");
        fs::create_dir_all(&att_dir).expect("att dir");

        let report = db
            .gc_expired_tombstone_blobs(
                StorageAuditScope::Local,
                &resume_dir,
                &att_dir,
                TOMBSTONE_BLOB_RETENTION_DAYS,
                false,
            )
            .expect("gc report");
        assert!(should_persist_tombstone_gc_timestamp(0));
        assert!(!should_persist_tombstone_gc_timestamp(1));
        assert!(!should_persist_tombstone_gc_timestamp(5));
        assert_eq!(report.failed_count, 0);
        if should_persist_tombstone_gc_timestamp(report.failed_count) {
            db.set_setting(LAST_TOMBSTONE_GC_SETTING_KEY, &now_sync_timestamp())
                .expect("set timestamp");
        }
        assert!(db
            .get_setting(LAST_TOMBSTONE_GC_SETTING_KEY)
            .expect("get timestamp")
            .is_some());
    }

    #[test]
    fn classify_upload_errors_keeps_db_sync_healthy_for_non_auth_non_offline_failures() {
        let make_status =
            |state: SyncConnectionState, last_error: Option<String>| SyncRuntimeStatus {
                state,
                last_synced_at: Some("2026-12-30T00:00:00Z".to_string()),
                last_error,
                pending_changes: 0,
                pending_uploads: 1,
                server_seq: 10,
                last_conflict_count: 0,
            };

        // No upload errors -> Synced, no last_error, backoff reset.
        let (state, error_kind, last_error) = classify_upload_errors(&[]);
        assert_eq!(state, SyncConnectionState::Synced);
        assert_eq!(error_kind, SyncErrorKind::Other);
        assert_eq!(last_error, None);
        assert_eq!(
            next_worker_backoff_state(&make_status(state, last_error), error_kind, 4),
            (0, false)
        );

        // File-specific upload error (missing file / SHA mismatch) ->
        // keeps Synced state (no backoff), preserves last_error for UI visibility.
        let file_errors = vec![UploadPhaseError {
            kind: SyncErrorKind::Other,
            message: "resume 'r-1': Local SHA-256 mismatch before upload: expected aaa, found bbb"
                .to_string(),
        }];
        let (state, error_kind, last_error) = classify_upload_errors(&file_errors);
        assert_eq!(state, SyncConnectionState::Synced);
        assert_eq!(error_kind, SyncErrorKind::Other);
        assert!(last_error
            .as_deref()
            .unwrap_or_default()
            .contains("SHA-256 mismatch"));
        assert_eq!(
            next_worker_backoff_state(&make_status(state, last_error), error_kind, 3),
            (0, false)
        );

        // Auth upload error -> Error state, increments consecutive_failures with auth_failure.
        let auth_errors = vec![
            UploadPhaseError {
                kind: SyncErrorKind::Auth,
                message: "resume 'r-2': Upload failed (401 Unauthorized): bad token".to_string(),
            },
            UploadPhaseError {
                kind: SyncErrorKind::Auth,
                message: "Aborted remaining pending uploads due to auth/network error".to_string(),
            },
        ];
        let (state, error_kind, last_error) = classify_upload_errors(&auth_errors);
        assert_eq!(state, SyncConnectionState::Error);
        assert_eq!(error_kind, SyncErrorKind::Auth);
        assert!(last_error
            .as_deref()
            .unwrap_or_default()
            .contains("401 Unauthorized"));
        assert_eq!(
            next_worker_backoff_state(&make_status(state, last_error), error_kind, 2),
            (3, true)
        );

        // Offline/network upload error -> Offline state, increments consecutive_failures without auth flag.
        let offline_errors = vec![
            UploadPhaseError {
                kind: SyncErrorKind::Offline,
                message: "attachment 'a-1': error sending request: connection refused".to_string(),
            },
            UploadPhaseError {
                kind: SyncErrorKind::Offline,
                message: "Aborted remaining pending uploads due to auth/network error".to_string(),
            },
        ];
        let (state, error_kind, last_error) = classify_upload_errors(&offline_errors);
        assert_eq!(state, SyncConnectionState::Offline);
        assert_eq!(error_kind, SyncErrorKind::Offline);
        assert!(last_error
            .as_deref()
            .unwrap_or_default()
            .contains("connection refused"));
        assert_eq!(
            next_worker_backoff_state(&make_status(state, last_error), error_kind, 1),
            (2, false)
        );
    }
}
