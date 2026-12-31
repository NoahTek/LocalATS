use anyhow::{bail, Context, Result};
use localats_core::db::{is_terminal_conflict_reason, now_sync_timestamp, Database};
use localats_core::models::sync::{
    DirtyChangeCursor, SyncChange, SyncConflict, SyncPushRequest, MAX_PUSH_CHANGES,
};
use localats_core::services::storage::{compute_file_sha256, FileKind, StorageLocation};

use super::backoff::{classify_sync_error, UploadPhaseError};
use super::files::{
    capture_regular_file_fingerprint, remove_local_file_verified, resolve_local_file_record,
};
use super::{normalize_server_url, run_cancellable, SyncCancelled, SyncManager, PUSH_BATCH_SIZE};
use crate::sync::client::{SyncClient, SyncErrorKind};
use crate::sync::config::{update_sync_config, DefaultStorageMode, SyncConfig};

const MAX_PUSH_BATCH_BYTES: usize = 24 * 1024 * 1024;
const PULL_PAGE_LIMIT: usize = 200;
const MAX_PULL_PAGES: usize = 1000;

pub(super) fn split_push_batches(changes: &[SyncChange]) -> Vec<&[SyncChange]> {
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

pub(super) async fn execute_sync_phases(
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
        let path_for_err = file_path.clone();
        tauri::async_runtime::spawn_blocking(move || {
            remove_local_file_verified(&path_for_del, fingerprint)
        })
        .await
        .context("Remove local file task failed")?
        .map_err(|err| {
            anyhow::anyhow!(
                "Database record marked local copy removed, but deleting {:?} failed ({err}). Run a storage audit to reconcile.",
                path_for_err
            )
        })?;
    }

    Ok(())
}
