use serde::{Deserialize, Serialize};
use tauri::State;

use crate::sync::client::SyncClient;
use crate::sync::config::{
    load_auth_token, load_sync_config, load_sync_config_without_token,
    update_sync_config_and_token, validate_sync_config_inputs, DefaultStorageMode, SyncConfig,
    TokenUpdate,
};
use crate::sync::worker::{normalize_server_url, SyncManager};

use super::super::err_str;

/// Diagnostic payload returned by `test_server_connection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerConnectionTestResult {
    pub server_seq: i64,
    pub pending_local_changes: usize,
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
    fn from_config(cfg: &SyncConfig, has_token: bool) -> Self {
        Self {
            enabled: cfg.enabled,
            server_url: cfg.server_url.clone(),
            has_auth_token: has_token,
            device_id: cfg.device_id.clone(),
            sync_interval_secs: cfg.sync_interval_secs,
            default_storage_mode: cfg.default_storage_mode,
            last_sync_seq: cfg.last_sync_seq,
            last_synced_at: cfg.last_synced_at.clone(),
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
        Ok(SyncConfigView::from_config(&cfg, has_token))
    })
    .await
    .map_err(|e| e.to_string())?
}

pub(crate) fn prepare_save_sync_config(
    config: &SaveSyncConfigRequest,
) -> Result<(String, TokenUpdate<'_>), String> {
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

    Ok((trimmed_url, token_update))
}

#[tauri::command]
pub async fn save_sync_config(
    manager: State<'_, SyncManager>,
    config: SaveSyncConfigRequest,
) -> Result<SyncConfigView, String> {
    let saved = tauri::async_runtime::spawn_blocking(move || -> Result<SyncConfigView, String> {
        let (trimmed_url, token_update) = prepare_save_sync_config(&config)?;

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

        Ok(SyncConfigView::from_config(&updated, has_token))
    })
    .await
    .map_err(|e| e.to_string())??;

    manager.trigger();
    Ok(saved)
}

pub(crate) fn should_reuse_stored_token(saved_url: Option<&str>, target_url: &str) -> bool {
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
