use localats_core::db::Database;
use localats_core::models::sync::{SyncConflictRecord, SyncConflictResolution, SyncTable};
use tauri::{AppHandle, State};

use crate::sync::config::load_sync_config;
use crate::sync::worker::{run_sync_cycle, SyncManager};
use crate::sync::SyncRuntimeStatus;

use super::super::{err_str, run_db};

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
pub async fn resolve_sync_conflict(
    db: State<'_, Database>,
    manager: State<'_, SyncManager>,
    table: SyncTable,
    record_id: String,
    resolution: SyncConflictResolution,
    target_id: Option<String>,
) -> Result<bool, String> {
    let resolved = run_db(db, move |db| {
        db.resolve_sync_conflict(table, &record_id, resolution, target_id.as_deref())
            .map_err(err_str)
    })
    .await?;
    if resolved {
        manager.trigger();
    }
    Ok(resolved)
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
