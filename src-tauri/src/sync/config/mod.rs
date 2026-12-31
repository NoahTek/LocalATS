mod keyring;
mod permissions;
mod storage;
#[cfg(test)]
mod tests;
mod validation;

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use anyhow::Result;
use localats_core::db::new_uuid_v7;
use localats_core::get_app_data_dir;
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

use self::keyring::load_token_with_backend;
#[cfg(test)]
use self::storage::save_sync_config_with_backend;
use self::storage::{
    load_config_json_unlocked, load_sync_config_with_backend,
    update_sync_config_and_token_with_backend, update_sync_config_at_path_unlocked,
};
pub(crate) use self::validation::validate_base_url;
pub use self::validation::{clamp_sync_interval_secs, validate_sync_config_inputs};

pub const SYNC_CONFIG_FILENAME: &str = "sync_config.json";
pub const SYNC_TOKEN_FILENAME: &str = "sync_token";
pub const DEFAULT_SYNC_INTERVAL_SECS: u64 = 60;
pub const MIN_SYNC_INTERVAL_SECS: u64 = 5;
pub const MAX_SYNC_INTERVAL_SECS: u64 = 86_400;

static CONFIG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn config_lock() -> &'static Mutex<()> {
    CONFIG_LOCK.get_or_init(|| Mutex::new(()))
}

/// Acquire the process-wide mutex guarding `sync_config.json` and token storage operations.
pub fn with_config_lock<T>(f: impl FnOnce() -> T) -> T {
    let _guard = config_lock()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    f()
}

/// Default placement policy for newly ingested resumes and job attachments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultStorageMode {
    LocalOnly,
    #[default]
    Both,
    ServerOnly,
}

fn default_device_id() -> String {
    new_uuid_v7()
}

fn default_sync_interval_secs() -> u64 {
    DEFAULT_SYNC_INTERVAL_SECS
}

/// Device-local sync configuration persisted at `{app_data_dir}/sync_config.json`.
///
/// The bearer `auth_token` is never persisted in `sync_config.json`; it is stored
/// in the OS keychain (with a restricted `0600` sibling fallback file when the
/// OS keychain is unavailable) and populated in memory on load.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub server_url: String,
    #[serde(default, skip_serializing)]
    pub auth_token: Option<String>,
    #[serde(default = "default_device_id")]
    pub device_id: String,
    #[serde(default = "default_sync_interval_secs")]
    pub sync_interval_secs: u64,
    #[serde(default)]
    pub default_storage_mode: DefaultStorageMode,
    #[serde(default)]
    pub last_sync_seq: i64,
    #[serde(default)]
    pub last_synced_at: Option<String>,
}

impl Drop for SyncConfig {
    fn drop(&mut self) {
        self.auth_token.zeroize();
    }
}

impl fmt::Debug for SyncConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncConfig")
            .field("enabled", &self.enabled)
            .field("server_url", &self.server_url)
            .field(
                "auth_token",
                &self.auth_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("device_id", &self.device_id)
            .field("sync_interval_secs", &self.sync_interval_secs)
            .field("default_storage_mode", &self.default_storage_mode)
            .field("last_sync_seq", &self.last_sync_seq)
            .field("last_synced_at", &self.last_synced_at)
            .finish()
    }
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            server_url: String::new(),
            auth_token: None,
            device_id: new_uuid_v7(),
            sync_interval_secs: DEFAULT_SYNC_INTERVAL_SECS,
            default_storage_mode: DefaultStorageMode::Both,
            last_sync_seq: 0,
            last_synced_at: None,
        }
    }
}

/// Resolve the default device-local sync config file path.
pub fn sync_config_path() -> PathBuf {
    get_app_data_dir().join(SYNC_CONFIG_FILENAME)
}

/// Resolve the restricted fallback token file path used when the OS keychain is unavailable.
///
/// Security note:
/// - On Unix, the fallback file is created with mode `0600` and lax permissions are tightened
///   on subsequent reads.
/// - On Windows, a protected owner-only DACL (`GENERIC_ALL`, inheritance disabled) is applied
///   to the fallback token file handle before writing plaintext bytes, and re-applied
///   best-effort on subsequent reads. If applying the DACL fails during a write, the write
///   fails closed instead of leaving plaintext credentials with inherited ACLs.
pub fn sync_token_path() -> PathBuf {
    get_app_data_dir().join(SYNC_TOKEN_FILENAME)
}

pub(super) fn token_fallback_path_for(config_path: &Path) -> PathBuf {
    let parent = match config_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    parent.join(SYNC_TOKEN_FILENAME)
}

/// Load the stored sync bearer token from the OS keychain (or restricted fallback file).
pub fn load_auth_token() -> Result<Option<String>> {
    with_config_lock(|| load_token_with_backend(true, &sync_token_path()))
}

/// Load the device-local sync configuration JSON without accessing the OS keychain
/// or token fallback file. `auth_token` is always `None`.
pub fn load_sync_config_without_token() -> Result<SyncConfig> {
    let path = sync_config_path();
    with_config_lock(|| {
        let (cfg, _, _) = load_config_json_unlocked(&path)?;
        Ok(cfg)
    })
}

/// Load the device-local sync configuration from `{app_data_dir}/sync_config.json`.
///
/// If the file does not exist yet, a default configuration with a freshly
/// generated UUIDv7 `device_id` is created and persisted atomically.
/// Any legacy plaintext `auth_token` in JSON is migrated into the OS keychain
/// (or restricted fallback file) and stripped from `sync_config.json`.
pub fn load_sync_config() -> Result<SyncConfig> {
    let path = sync_config_path();
    let fallback = sync_token_path();
    with_config_lock(|| load_sync_config_with_backend(&path, true, &fallback))
}

/// Desired change to the stored sync bearer token when updating `sync_config.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenUpdate<'a> {
    /// Leave the currently stored token untouched (migrating any unmigrated legacy JSON token).
    Keep,
    /// Store/replace the token in the OS keychain (or restricted fallback file).
    /// Passing an empty/whitespace string clears the stored token.
    Set(&'a str),
    /// Remove the stored token from both the OS keychain and fallback file.
    Clear,
}

/// Atomically read-modify-write `{app_data_dir}/sync_config.json` under the shared config lock.
///
/// Does not touch the OS keychain or token file. The closure returns `true` when changes
/// should be written back to disk.
pub fn update_sync_config<F>(f: F) -> Result<SyncConfig>
where
    F: FnOnce(&mut SyncConfig) -> bool,
{
    let path = sync_config_path();
    with_config_lock(|| update_sync_config_at_path_unlocked(&path, f))
}

/// Atomically update `{app_data_dir}/sync_config.json` and the stored bearer token
/// under the shared config lock.
///
/// Any legacy plaintext `auth_token` in `sync_config.json` is stripped without
/// resurrecting it when `token_update` is `TokenUpdate::Set` or `TokenUpdate::Clear`.
/// When `token_update` is `TokenUpdate::Keep`, an unmigrated legacy token is migrated
/// into the token backend before stripping it from JSON.
///
/// Returns `(updated_config, has_auth_token)`.
pub fn update_sync_config_and_token<F>(
    token_update: TokenUpdate<'_>,
    f: F,
) -> Result<(SyncConfig, bool)>
where
    F: FnOnce(&mut SyncConfig) -> bool,
{
    let path = sync_config_path();
    let fallback = sync_token_path();
    with_config_lock(|| {
        update_sync_config_and_token_with_backend(&path, true, &fallback, token_update, f)
    })
}

/// Atomically read-modify-write an explicit sync config JSON path under the shared config lock.
///
/// Does not touch the OS keychain or token file. The closure returns `true` when changes
/// should be written back to disk.
#[cfg(test)]
pub fn update_sync_config_at_path<F>(path: &Path, f: F) -> Result<SyncConfig>
where
    F: FnOnce(&mut SyncConfig) -> bool,
{
    with_config_lock(|| update_sync_config_at_path_unlocked(path, f))
}

/// Atomically update an explicit sync config JSON path and its sibling fallback token file
/// under the shared config lock (never touching the global OS keychain).
#[cfg(test)]
pub fn update_sync_config_and_token_at_path<F>(
    path: &Path,
    token_update: TokenUpdate<'_>,
    f: F,
) -> Result<(SyncConfig, bool)>
where
    F: FnOnce(&mut SyncConfig) -> bool,
{
    let fallback = token_fallback_path_for(path);
    with_config_lock(|| {
        update_sync_config_and_token_with_backend(path, false, &fallback, token_update, f)
    })
}

/// Load a `SyncConfig` from an explicit path, creating and saving defaults on first access.
///
/// Uses a restricted sibling `sync_token` file (never the global OS keychain) so callers
/// and tests operating on temporary paths stay isolated.
#[cfg(test)]
pub fn load_sync_config_from_path(path: &Path) -> Result<SyncConfig> {
    let fallback = token_fallback_path_for(path);
    with_config_lock(|| load_sync_config_with_backend(path, false, &fallback))
}

/// Save a `SyncConfig` to an explicit path atomically via a sibling temp file + rename.
///
/// Stores/clears `auth_token` in a restricted sibling `sync_token` file (never the global
/// OS keychain) and omits `auth_token` from `sync_config.json`.
#[cfg(test)]
pub fn save_sync_config_to_path(path: &Path, config: &SyncConfig) -> Result<()> {
    let fallback = token_fallback_path_for(path);
    with_config_lock(|| save_sync_config_with_backend(path, config, false, &fallback))
}
