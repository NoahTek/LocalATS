use std::fs::{self, OpenOptions};
#[cfg(unix)]
use std::io::Read;
use std::io::{ErrorKind, Write};
use std::path::Path;

use anyhow::{bail, Context, Result};
use localats_core::db::new_uuid_v7;

use super::keyring::{clear_token_with_backend, load_token_with_backend, store_token_with_backend};
#[cfg(unix)]
use super::permissions::open_regular_file_tightened;
#[cfg(windows)]
use super::permissions::{apply_owner_only_dacl, tighten_windows_token_permissions, WRITE_DAC};
use super::validation::clamp_sync_interval_secs;
use super::{token_fallback_path_for, SyncConfig, TokenUpdate, SYNC_CONFIG_FILENAME};

pub(super) fn write_file_atomic(
    path: &Path,
    bytes: &[u8],
    tmp_label: &str,
    #[cfg_attr(not(windows), allow(unused_variables))] owner_only: bool,
) -> Result<()> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    fs::create_dir_all(parent)
        .with_context(|| format!("Failed to create directory {:?}", parent))?;

    let tmp_path = parent.join(format!(".{tmp_label}.{}.tmp", new_uuid_v7()));

    let write_res = (|| -> Result<()> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        #[cfg(windows)]
        if owner_only {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Foundation::GENERIC_WRITE;
            opts.access_mode(GENERIC_WRITE | WRITE_DAC);
        }
        let mut file = opts
            .open(&tmp_path)
            .with_context(|| format!("Failed to create temp file {:?}", tmp_path))?;
        #[cfg(windows)]
        if owner_only {
            apply_owner_only_dacl(&file).with_context(|| {
                format!(
                    "Failed to apply protected owner-only DACL to fallback token file {:?}; refusing to write plaintext token with inherited ACLs",
                    path
                )
            })?;
        }
        file.write_all(bytes)
            .with_context(|| format!("Failed to write temp file {:?}", tmp_path))?;
        file.sync_all()
            .with_context(|| format!("Failed to sync temp file {:?}", tmp_path))?;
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
                "Failed to atomically replace {:?} from {:?}",
                path, tmp_path
            )
        });
    }

    Ok(())
}

pub(super) fn remove_file_if_exists(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("Failed to remove file {:?}", path)),
    }
}

pub(super) fn read_secret_file(path: &Path) -> Result<Option<String>> {
    #[cfg(unix)]
    let raw = {
        let mut file = match open_regular_file_tightened(path) {
            Ok(f) => f,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) if err.kind() == ErrorKind::InvalidInput => {
                bail!("Refusing to read non-regular token file at {:?}", path);
            }
            Err(err) if err.raw_os_error() == Some(libc::ELOOP) => {
                bail!("Refusing to read non-regular token file at {:?}", path);
            }
            Err(err) => {
                return Err(err)
                    .with_context(|| format!("Failed to open fallback token file {:?}", path));
            }
        };
        let mut contents = String::new();
        file.read_to_string(&mut contents)
            .with_context(|| format!("Failed to read fallback token file {:?}", path))?;
        contents
    };

    #[cfg(not(unix))]
    let raw = {
        let meta = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err(err).with_context(|| format!("Failed to stat token file {:?}", path))
            }
        };
        if !meta.file_type().is_file() {
            bail!("Refusing to read non-regular token file at {:?}", path);
        }

        #[cfg(windows)]
        tighten_windows_token_permissions(path);

        fs::read_to_string(path)
            .with_context(|| format!("Failed to read fallback token file {:?}", path))?
    };

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    Ok(Some(trimmed.to_string()))
}

pub(super) fn load_config_json_unlocked(path: &Path) -> Result<(SyncConfig, bool, Option<String>)> {
    #[cfg(unix)]
    let raw = {
        let mut file = match open_regular_file_tightened(path) {
            Ok(f) => f,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                let cfg = SyncConfig::default();
                save_config_json_unlocked(path, &cfg)?;
                return Ok((cfg, true, None));
            }
            Err(err) if err.kind() == ErrorKind::InvalidInput => {
                bail!(
                    "Refusing to read non-regular sync config file at {:?}",
                    path
                );
            }
            Err(err) if err.raw_os_error() == Some(libc::ELOOP) => {
                bail!(
                    "Refusing to read non-regular sync config file at {:?}",
                    path
                );
            }
            Err(err) => {
                return Err(err)
                    .with_context(|| format!("Failed to open sync config at {:?}", path));
            }
        };
        let mut contents = String::new();
        file.read_to_string(&mut contents)
            .with_context(|| format!("Failed to read sync config at {:?}", path))?;
        contents
    };

    #[cfg(not(unix))]
    let raw = {
        let meta = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                let cfg = SyncConfig::default();
                save_config_json_unlocked(path, &cfg)?;
                return Ok((cfg, true, None));
            }
            Err(err) => {
                return Err(err)
                    .with_context(|| format!("Failed to stat sync config at {:?}", path));
            }
        };
        if !meta.file_type().is_file() {
            bail!(
                "Refusing to read non-regular sync config file at {:?}",
                path
            );
        }

        fs::read_to_string(path)
            .with_context(|| format!("Failed to read sync config at {:?}", path))?
    };

    let mut cfg: SyncConfig = serde_json::from_str(&raw)
        .with_context(|| format!("Failed to parse sync config JSON at {:?}", path))?;

    let legacy_token = cfg
        .auth_token
        .take()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());

    let mut dirty = false;
    if cfg.device_id.trim().is_empty() {
        cfg.device_id = new_uuid_v7();
        dirty = true;
    }
    let clamped_interval = clamp_sync_interval_secs(cfg.sync_interval_secs);
    if clamped_interval != cfg.sync_interval_secs {
        cfg.sync_interval_secs = clamped_interval;
        dirty = true;
    }
    if dirty && legacy_token.is_none() {
        save_config_json_unlocked(path, &cfg)?;
    }

    Ok((cfg, false, legacy_token))
}

pub(super) fn save_config_json_unlocked(path: &Path, config: &SyncConfig) -> Result<()> {
    let mut normalized = config.clone();
    normalized.sync_interval_secs = clamp_sync_interval_secs(normalized.sync_interval_secs);
    normalized.auth_token = None;

    let bytes =
        serde_json::to_vec_pretty(&normalized).context("Failed to serialize sync config")?;
    write_file_atomic(path, &bytes, SYNC_CONFIG_FILENAME, false)
}

pub(super) fn load_sync_config_with_backend(
    path: &Path,
    use_keyring: bool,
    fallback_path: &Path,
) -> Result<SyncConfig> {
    let (mut cfg, created, legacy_token) = load_config_json_unlocked(path)?;
    if !created {
        if let Some(tok) = legacy_token {
            store_token_with_backend(&tok, use_keyring, fallback_path)?;
            save_config_json_unlocked(path, &cfg)?;
        } else if raw_json_has_auth_token_key(path) {
            save_config_json_unlocked(path, &cfg)?;
        }
    }

    cfg.auth_token = load_token_with_backend(use_keyring, fallback_path)?;
    Ok(cfg)
}

fn raw_json_has_auth_token_key(path: &Path) -> bool {
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(&raw)
        .ok()
        .and_then(|v| v.as_object().map(|m| m.contains_key("auth_token")))
        .unwrap_or(false)
}

fn snapshot_config_bytes(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err)
            .with_context(|| format!("Failed to snapshot existing sync config at {:?}", path)),
    }
}

fn restore_config_bytes(path: &Path, prev_bytes: Option<Vec<u8>>) {
    let res = match prev_bytes {
        Some(bytes) => write_file_atomic(path, &bytes, SYNC_CONFIG_FILENAME, false),
        None => remove_file_if_exists(path),
    };
    if let Err(err) = res {
        tracing::error!(
            path = %path.display(),
            error = %err,
            "Failed to roll back config file after token update failure"
        );
    }
}

#[cfg(test)]
pub(super) fn save_sync_config_with_backend(
    path: &Path,
    config: &SyncConfig,
    use_keyring: bool,
    fallback_path: &Path,
) -> Result<()> {
    let prev_bytes = snapshot_config_bytes(path)?;
    save_config_json_unlocked(path, config)?;

    let token_res = match config.auth_token.as_deref().map(str::trim) {
        Some(tok) if !tok.is_empty() => store_token_with_backend(tok, use_keyring, fallback_path),
        _ => clear_token_with_backend(use_keyring, fallback_path),
    };
    if let Err(err) = token_res {
        restore_config_bytes(path, prev_bytes);
        return Err(err);
    }
    Ok(())
}

pub(super) fn update_sync_config_and_token_with_backend<F>(
    path: &Path,
    use_keyring: bool,
    fallback_path: &Path,
    token_update: TokenUpdate<'_>,
    f: F,
) -> Result<(SyncConfig, bool)>
where
    F: FnOnce(&mut SyncConfig) -> bool,
{
    update_sync_config_and_token_inner(
        path,
        token_update,
        f,
        save_config_json_unlocked,
        |tok| store_token_with_backend(tok, use_keyring, fallback_path),
        || clear_token_with_backend(use_keyring, fallback_path),
        || load_token_with_backend(use_keyring, fallback_path),
    )
}

pub(super) fn update_sync_config_and_token_inner<F, S, K, C, L>(
    path: &Path,
    token_update: TokenUpdate<'_>,
    f: F,
    save_config: S,
    store_token: K,
    clear_token: C,
    load_token: L,
) -> Result<(SyncConfig, bool)>
where
    F: FnOnce(&mut SyncConfig) -> bool,
    S: Fn(&Path, &SyncConfig) -> Result<()>,
    K: FnOnce(&str) -> Result<()>,
    C: FnOnce() -> Result<()>,
    L: FnOnce() -> Result<Option<String>>,
{
    let (mut cfg, _, legacy_token) = load_config_json_unlocked(path)?;
    let had_legacy_key = legacy_token.is_some() || raw_json_has_auth_token_key(path);

    let changed = f(&mut cfg);
    if changed {
        cfg.sync_interval_secs = clamp_sync_interval_secs(cfg.sync_interval_secs);
    }
    let should_save = changed || had_legacy_key;

    let has_token = match token_update {
        TokenUpdate::Keep => {
            if let Some(tok) = legacy_token {
                // Store any unmigrated legacy token BEFORE stripping it from JSON so a
                // failed keychain/fallback write can never lose the secret.
                store_token(&tok)?;
                if should_save {
                    save_config(path, &cfg)?;
                }
                true
            } else {
                if should_save {
                    save_config(path, &cfg)?;
                }
                load_token()?.is_some()
            }
        }
        TokenUpdate::Set(token) => {
            let trimmed = token.trim();
            // Write sync_config.json atomically first so a config write failure leaves
            // the keyring/fallback token untouched. Snapshot the prior JSON bytes so we
            // can roll back if the subsequent token update fails.
            let prev_bytes = if should_save {
                snapshot_config_bytes(path)?
            } else {
                None
            };
            if should_save {
                save_config(path, &cfg)?;
            }
            if let Err(err) = store_token(trimmed) {
                if should_save {
                    restore_config_bytes(path, prev_bytes);
                }
                return Err(err);
            }
            !trimmed.is_empty()
        }
        TokenUpdate::Clear => {
            let prev_bytes = if should_save {
                snapshot_config_bytes(path)?
            } else {
                None
            };
            if should_save {
                save_config(path, &cfg)?;
            }
            if let Err(err) = clear_token() {
                if should_save {
                    restore_config_bytes(path, prev_bytes);
                }
                return Err(err);
            }
            false
        }
    };

    Ok((cfg, has_token))
}

pub(super) fn update_sync_config_at_path_unlocked<F>(path: &Path, f: F) -> Result<SyncConfig>
where
    F: FnOnce(&mut SyncConfig) -> bool,
{
    let (mut cfg, _, legacy_token) = load_config_json_unlocked(path)?;
    if let Some(tok) = legacy_token {
        // Preserve any unmigrated legacy token in the sibling fallback file rather than dropping it.
        let fallback = token_fallback_path_for(path);
        store_token_with_backend(&tok, false, &fallback)?;
        save_config_json_unlocked(path, &cfg)?;
    }
    if f(&mut cfg) {
        cfg.sync_interval_secs = clamp_sync_interval_secs(cfg.sync_interval_secs);
        save_config_json_unlocked(path, &cfg)?;
    }
    Ok(cfg)
}
