mod bulk;
mod config;
mod conflicts;
mod repair;

#[cfg(test)]
mod tests;

pub use bulk::*;
pub use config::*;
pub use conflicts::*;
pub use repair::*;

use localats_core::db::Database;
use localats_core::services::job_attachments::get_job_description_storage_dir;
use localats_core::services::resume::get_resume_storage_dir;
use localats_core::services::storage::{
    FileKind, StorageAuditReport, StorageAuditScope, StorageItem, StorageLocation, StorageSummary,
};
use tauri::State;

use crate::sync::client::SyncClient;
use crate::sync::config::load_sync_config;

use super::{err_str, run_db};

pub(crate) async fn build_sync_client_from_config() -> Result<SyncClient, String> {
    let cfg = tauri::async_runtime::spawn_blocking(|| load_sync_config().map_err(err_str))
        .await
        .map_err(|e| e.to_string())??;
    if cfg.server_url.trim().is_empty() {
        return Err("Sync server URL is not configured".to_string());
    }
    SyncClient::from_config(&cfg).map_err(err_str)
}

pub(crate) fn normalize_expected_sha(sha: Option<&str>) -> Option<String> {
    sha.map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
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
