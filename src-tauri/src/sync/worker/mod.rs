mod backoff;
mod files;
mod gc;
mod phases;

#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use anyhow::Result;
use localats_core::db::Database;
use localats_core::services::storage::StorageLocation;
use tauri::Manager;
use tokio::sync::{watch, Mutex as AsyncMutex, Notify};

use self::backoff::{
    classify_sync_error, classify_upload_errors, compute_retry_delay_secs,
    next_worker_backoff_state,
};
use self::gc::maybe_run_local_tombstone_gc;
use self::phases::execute_sync_phases;
use super::client::{emit_sync_status, SyncClient, SyncErrorKind};
use super::config::{load_sync_config, update_sync_config, SyncConfig};
use super::{SyncConnectionState, SyncRuntimeStatus};

pub(crate) use self::files::{
    managed_download_path, remove_local_file_if_exists, resolve_local_file_record,
};

pub(crate) const PUSH_BATCH_SIZE: usize = 100;

const LAST_SERVER_URL_SETTING_KEY: &str = "last_server_url";

#[derive(Debug)]
pub(super) struct SyncCancelled;

impl std::fmt::Display for SyncCancelled {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sync cancelled due to application shutdown")
    }
}

impl std::error::Error for SyncCancelled {}

pub(super) async fn run_cancellable<T>(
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
            // Use try_lock so GC never overlaps with sync/bulk/repair cycles and never stalls the loop.
            if let Ok(_gc_guard) = manager.cycle_lock().try_lock() {
                maybe_run_local_tombstone_gc(&db, &mut last_tombstone_gc_failure).await;
            }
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
