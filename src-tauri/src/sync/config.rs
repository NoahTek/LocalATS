use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use localats_core::db::new_uuid_v7;
use localats_core::get_app_data_dir;
use serde::{Deserialize, Serialize};

pub const SYNC_CONFIG_FILENAME: &str = "sync_config.json";
pub const DEFAULT_SYNC_INTERVAL_SECS: u64 = 60;

/// Default placement policy for newly ingested resumes and job attachments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultStorageMode {
    LocalOnly,
    #[default]
    Both,
    ServerOnly,
}

/// Device-local sync configuration persisted at `{app_data_dir}/sync_config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncConfig {
    pub enabled: bool,
    pub server_url: String,
    pub auth_token: Option<String>,
    pub device_id: String,
    pub sync_interval_secs: u64,
    pub default_storage_mode: DefaultStorageMode,
    pub last_sync_seq: i64,
    pub last_synced_at: Option<String>,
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

/// Load the device-local sync configuration from `{app_data_dir}/sync_config.json`.
///
/// If the file does not exist yet, a default configuration with a freshly
/// generated UUIDv7 `device_id` is created and persisted atomically.
pub fn load_sync_config() -> Result<SyncConfig> {
    load_sync_config_from_path(&sync_config_path())
}

/// Persist the device-local sync configuration atomically to `{app_data_dir}/sync_config.json`.
pub fn save_sync_config(config: &SyncConfig) -> Result<()> {
    save_sync_config_to_path(&sync_config_path(), config)
}

/// Load a `SyncConfig` from an explicit path, creating and saving defaults on first access.
pub fn load_sync_config_from_path(path: &Path) -> Result<SyncConfig> {
    let raw = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            let cfg = SyncConfig::default();
            save_sync_config_to_path(path, &cfg)?;
            return Ok(cfg);
        }
        Err(err) => {
            return Err(err).with_context(|| format!("Failed to read sync config at {:?}", path));
        }
    };

    let mut cfg: SyncConfig = serde_json::from_str(&raw)
        .with_context(|| format!("Failed to parse sync config JSON at {:?}", path))?;

    if cfg.device_id.trim().is_empty() {
        cfg.device_id = new_uuid_v7();
        save_sync_config_to_path(path, &cfg)?;
    }

    Ok(cfg)
}

/// Save a `SyncConfig` to an explicit path atomically via a sibling temp file + rename.
pub fn save_sync_config_to_path(path: &Path, config: &SyncConfig) -> Result<()> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    fs::create_dir_all(parent)
        .with_context(|| format!("Failed to create sync config directory {:?}", parent))?;

    let bytes = serde_json::to_vec_pretty(config).context("Failed to serialize sync config")?;
    let tmp_path = parent.join(format!(".{SYNC_CONFIG_FILENAME}.{}.tmp", new_uuid_v7()));

    let write_res = (|| -> Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&tmp_path)
            .with_context(|| format!("Failed to create temp sync config {:?}", tmp_path))?;
        file.write_all(&bytes)
            .with_context(|| format!("Failed to write temp sync config {:?}", tmp_path))?;
        file.sync_all()
            .with_context(|| format!("Failed to sync temp sync config {:?}", tmp_path))?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err).with_context(|| {
            format!(
                "Failed to atomically replace sync config {:?} from {:?}",
                path, tmp_path
            )
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_creates_default_config_with_stable_device_id() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("nested").join(SYNC_CONFIG_FILENAME);

        assert!(!path.exists());
        let first = load_sync_config_from_path(&path).expect("first load");
        assert!(path.exists());
        assert!(!first.enabled);
        assert_eq!(first.server_url, "");
        assert_eq!(first.auth_token, None);
        assert!(!first.device_id.is_empty());
        assert_eq!(first.sync_interval_secs, DEFAULT_SYNC_INTERVAL_SECS);
        assert_eq!(first.default_storage_mode, DefaultStorageMode::Both);
        assert_eq!(first.last_sync_seq, 0);
        assert_eq!(first.last_synced_at, None);

        let second = load_sync_config_from_path(&path).expect("second load");
        assert_eq!(second, first);
    }

    #[test]
    fn save_and_load_round_trip_and_no_leftover_tmp_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SYNC_CONFIG_FILENAME);

        let expected = SyncConfig {
            enabled: true,
            server_url: "https://ats.example.com".to_string(),
            auth_token: Some("secret-token".to_string()),
            device_id: "01950000-0000-7000-8000-000000000001".to_string(),
            sync_interval_secs: 120,
            default_storage_mode: DefaultStorageMode::ServerOnly,
            last_sync_seq: 42,
            last_synced_at: Some("2026-12-24T10:00:00Z".to_string()),
        };

        save_sync_config_to_path(&path, &expected).expect("save");
        let loaded = load_sync_config_from_path(&path).expect("load");
        assert_eq!(loaded, expected);

        let raw = fs::read_to_string(&path).expect("read raw");
        assert!(raw.contains("\"server_only\""));

        let entries: Vec<_> = fs::read_dir(dir.path())
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec![SYNC_CONFIG_FILENAME.to_string()]);

        // Overwrite with LocalOnly to verify atomic replacement.
        let mut updated = expected;
        updated.default_storage_mode = DefaultStorageMode::LocalOnly;
        updated.last_sync_seq = 99;
        save_sync_config_to_path(&path, &updated).expect("overwrite");
        let reloaded = load_sync_config_from_path(&path).expect("reload");
        assert_eq!(reloaded, updated);
    }

    #[test]
    fn partial_json_fills_defaults_and_persists_missing_device_id() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SYNC_CONFIG_FILENAME);

        fs::write(
            &path,
            r#"{ "enabled": true, "server_url": "http://localhost:3131" }"#,
        )
        .expect("write partial json");

        let cfg = load_sync_config_from_path(&path).expect("load partial");
        assert!(cfg.enabled);
        assert_eq!(cfg.server_url, "http://localhost:3131");
        assert_eq!(cfg.sync_interval_secs, DEFAULT_SYNC_INTERVAL_SECS);
        assert_eq!(cfg.default_storage_mode, DefaultStorageMode::Both);
        assert!(!cfg.device_id.is_empty());
    }

    #[test]
    fn empty_device_id_is_regenerated_and_persisted() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SYNC_CONFIG_FILENAME);

        fs::write(
            &path,
            r#"{ "enabled": false, "device_id": "   ", "default_storage_mode": "local_only" }"#,
        )
        .expect("write empty device_id");

        let first = load_sync_config_from_path(&path).expect("first load");
        assert!(!first.device_id.trim().is_empty());
        assert_eq!(first.default_storage_mode, DefaultStorageMode::LocalOnly);

        let second = load_sync_config_from_path(&path).expect("second load");
        assert_eq!(second.device_id, first.device_id);
    }
}
