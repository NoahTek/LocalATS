use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

use super::storage::{read_secret_file, remove_file_if_exists, write_file_atomic};
use super::SYNC_TOKEN_FILENAME;

const KEYRING_SERVICE: &str = "com.localats.desktop";
const KEYRING_ACCOUNT: &str = "sync_auth_token";

static KEYRING_STORE: Mutex<Option<Arc<keyring_core::CredentialStore>>> = Mutex::new(None);
#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
const KEYRING_CONNECT_TIMEOUT_SECS: &str = "5";
pub(super) const REMIGRATION_COOLDOWN: Duration = Duration::from_secs(60);
static LAST_REMIGRATION_FAILURE: Mutex<Option<Instant>> = Mutex::new(None);

fn init_keyring_store() -> keyring_core::Result<Arc<keyring_core::CredentialStore>> {
    #[cfg(target_os = "macos")]
    {
        Ok(apple_native_keyring_store::keychain::Store::new()?)
    }
    #[cfg(target_os = "windows")]
    {
        Ok(windows_native_keyring_store::Store::new()?)
    }
    #[cfg(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    {
        let config =
            std::collections::HashMap::from([("connect-timeout", KEYRING_CONNECT_TIMEOUT_SECS)]);
        Ok(dbus_secret_service_keyring_store::Store::new_with_configuration(&config)?)
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "windows",
        all(
            unix,
            not(any(target_os = "macos", target_os = "ios", target_os = "android"))
        )
    )))]
    {
        Err(keyring_core::Error::NoDefaultStore)
    }
}

fn invalidate_keyring_store() {
    let mut guard = KEYRING_STORE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    *guard = None;
}

pub(super) fn is_keyring_connection_error(err: &keyring_core::Error) -> bool {
    let inner = match err {
        keyring_core::Error::PlatformFailure(inner)
        | keyring_core::Error::NoStorageAccess(inner) => inner,
        _ => return false,
    };
    let msg = inner.to_string().to_ascii_lowercase();
    let markers = [
        "disconnect",
        "connection closed",
        "connection reset",
        "broken pipe",
        "peer closed",
        "name has no owner",
        "serviceunknown",
        "timed out",
        "timeout",
        "socket",
        "eof",
    ];
    markers.iter().any(|m| msg.contains(m))
}

fn handle_keyring_error(err: &keyring_core::Error) {
    if is_keyring_connection_error(err) {
        invalidate_keyring_store();
    }
}

fn keyring_store() -> keyring_core::Result<Arc<keyring_core::CredentialStore>> {
    let mut guard = KEYRING_STORE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if let Some(store) = guard.as_ref() {
        return Ok(Arc::clone(store));
    }
    let store = init_keyring_store()?;
    *guard = Some(Arc::clone(&store));
    Ok(store)
}

fn keyring_entry() -> keyring_core::Result<keyring_core::Entry> {
    let store = keyring_store().inspect_err(handle_keyring_error)?;
    keyring_core::Entry::new_in_store(&store, KEYRING_SERVICE, KEYRING_ACCOUNT)
        .inspect_err(handle_keyring_error)
}

pub(super) fn should_attempt_remigration(
    last_failure: Option<Instant>,
    now: Instant,
    cooldown: Duration,
) -> bool {
    match last_failure {
        None => true,
        Some(prev) => now.saturating_duration_since(prev) >= cooldown,
    }
}

fn read_keyring_token() -> Result<Option<String>> {
    let entry = keyring_entry().map_err(|err| {
        anyhow::Error::new(err)
            .context("Failed to initialize OS keychain entry for sync auth token")
    })?;
    match entry.get_password() {
        Ok(secret) => {
            let trimmed = secret.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(err) => {
            handle_keyring_error(&err);
            Err(anyhow::Error::new(err).context("Failed to read sync auth token from OS keychain"))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum KeyringFailureKind {
    /// Temporary condition (e.g., locked keychain, daemon timeout, busy store).
    /// Must NOT silently downgrade to plaintext fallback storage.
    Transient,
    /// Input/encoding error (e.g., oversized or invalid token/attribute).
    /// Must NOT silently downgrade to plaintext fallback storage.
    InvalidInput,
    /// Permanent inability to use the OS keyring on this host/account.
    Permanent,
}

pub(super) fn classify_keyring_error(err: &keyring_core::Error) -> KeyringFailureKind {
    match err {
        keyring_core::Error::TooLong(_, _)
        | keyring_core::Error::Invalid(_, _)
        | keyring_core::Error::BadEncoding(_) => KeyringFailureKind::InvalidInput,
        keyring_core::Error::NoDefaultStore | keyring_core::Error::NotSupportedByStore(_) => {
            KeyringFailureKind::Permanent
        }
        keyring_core::Error::NoEntry | keyring_core::Error::Ambiguous(_) => {
            KeyringFailureKind::Transient
        }
        keyring_core::Error::PlatformFailure(inner)
        | keyring_core::Error::NoStorageAccess(inner) => {
            let msg = inner.to_string().to_ascii_lowercase();
            let permanent_markers = [
                "serviceunknown",
                "no such interface",
                "cannot autolaunch",
                "no secret service",
                "no dbus session",
                "dbus_session_bus_address",
                "not available",
                "not supported",
                "no backend",
                "unknown method",
                "org.freedesktop.dbus.error.spawn",
            ];
            if permanent_markers.iter().any(|m| msg.contains(m)) {
                KeyringFailureKind::Permanent
            } else {
                KeyringFailureKind::Transient
            }
        }
        _ => KeyringFailureKind::Transient,
    }
}

fn write_keyring_token(token: &str) -> std::result::Result<(), (KeyringFailureKind, String)> {
    let entry = keyring_entry().map_err(|err| (classify_keyring_error(&err), err.to_string()))?;
    entry.set_password(token).map_err(|err| {
        handle_keyring_error(&err);
        (classify_keyring_error(&err), err.to_string())
    })
}

#[cfg(test)]
pub(super) fn load_token_with_reader<F>(
    read_keyring: Option<F>,
    fallback_path: &Path,
) -> Result<Option<String>>
where
    F: FnOnce() -> Result<Option<String>>,
{
    load_token_with_io(read_keyring, None::<fn(&str) -> Result<()>>, fallback_path)
}

pub(super) fn load_token_with_io<F, M>(
    read_keyring: Option<F>,
    migrate_keyring: Option<M>,
    fallback_path: &Path,
) -> Result<Option<String>>
where
    F: FnOnce() -> Result<Option<String>>,
    M: FnOnce(&str) -> Result<()>,
{
    // Any successful keyring write removes the fallback file, and clear removes both,
    // so a present non-empty fallback file is guaranteed to be newer than any stale
    // keyring entry (and checking it first avoids unnecessary keyring prompts).
    if let Some(token) = read_secret_file(fallback_path)? {
        if let Some(migrate) = migrate_keyring {
            match migrate(&token) {
                Ok(()) => {
                    tracing::info!(
                        "Re-migrated sync auth token from fallback file back to OS keychain"
                    );
                    if let Err(err) = remove_file_if_exists(fallback_path) {
                        tracing::warn!(
                            path = %fallback_path.display(),
                            error = %err,
                            "Failed to remove fallback token file after keychain re-migration"
                        );
                    }
                }
                Err(err) => {
                    tracing::warn!(
                        path = %fallback_path.display(),
                        error = %err,
                        "Keeping fallback token file; OS keychain re-migration unavailable"
                    );
                }
            }
        }
        return Ok(Some(token));
    }

    if let Some(read) = read_keyring {
        return Ok(read()?
            .map(|secret| secret.trim().to_string())
            .filter(|secret| !secret.is_empty()));
    }

    Ok(None)
}

pub(super) fn load_token_with_backend(
    use_keyring: bool,
    fallback_path: &Path,
) -> Result<Option<String>> {
    if use_keyring {
        let should_migrate = {
            let guard = LAST_REMIGRATION_FAILURE
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            should_attempt_remigration(*guard, Instant::now(), REMIGRATION_COOLDOWN)
        };
        let migrate = should_migrate.then_some(|token: &str| {
            let res = write_keyring_token(token)
                .map_err(|(_, msg)| anyhow::anyhow!("OS keychain write failed: {msg}"));
            let mut guard = LAST_REMIGRATION_FAILURE
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if res.is_ok() {
                *guard = None;
            } else {
                *guard = Some(Instant::now());
            }
            res
        });
        load_token_with_io(Some(read_keyring_token), migrate, fallback_path)
    } else {
        load_token_with_io(
            None::<fn() -> Result<Option<String>>>,
            None::<fn(&str) -> Result<()>>,
            fallback_path,
        )
    }
}

pub(super) fn store_token_with_writer<W, D>(
    token: &str,
    write_keyring: Option<W>,
    cleanup_keyring: Option<D>,
    fallback_path: &Path,
) -> Result<()>
where
    W: FnOnce(&str) -> std::result::Result<(), (KeyringFailureKind, String)>,
    D: FnOnce() -> Result<()>,
{
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return remove_file_if_exists(fallback_path);
    }

    let mut had_keyring_failure = false;
    if let Some(write) = write_keyring {
        match write(trimmed) {
            Ok(()) => {
                remove_file_if_exists(fallback_path).with_context(|| {
                    format!(
                        "Saved sync auth token to OS keychain, but failed to remove stale fallback token file {:?}; refusing to succeed because the stale file would shadow the new keychain token",
                        fallback_path
                    )
                })?;
                return Ok(());
            }
            Err((KeyringFailureKind::Transient, msg)) => {
                bail!(
                    "OS keychain is temporarily unavailable ({msg}); refusing to downgrade sync auth token to plaintext fallback file"
                );
            }
            Err((KeyringFailureKind::InvalidInput, msg)) => {
                bail!(
                    "Sync auth token could not be stored in the OS keychain ({msg}); refusing to downgrade to plaintext fallback file"
                );
            }
            Err((KeyringFailureKind::Permanent, msg)) => {
                had_keyring_failure = true;
                tracing::warn!(
                    error = %msg,
                    path = %fallback_path.display(),
                    "OS keychain permanently unavailable; storing sync auth token in restricted fallback file"
                );
            }
        }
    }

    write_file_atomic(fallback_path, trimmed.as_bytes(), SYNC_TOKEN_FILENAME, true)?;

    if had_keyring_failure {
        if let Some(cleanup) = cleanup_keyring {
            if let Err(err) = cleanup() {
                tracing::warn!(
                    error = %err,
                    "Best-effort OS keychain cleanup failed after fallback write; a stale keyring entry may remain"
                );
            }
        }
    }
    Ok(())
}

pub(super) fn store_token_with_backend(
    token: &str,
    use_keyring: bool,
    fallback_path: &Path,
) -> Result<()> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return clear_token_with_backend(use_keyring, fallback_path);
    }
    if use_keyring {
        store_token_with_writer(
            trimmed,
            Some(write_keyring_token),
            Some(|| {
                let entry = keyring_entry().map_err(|err| {
                    anyhow::Error::new(err)
                        .context("Failed to initialize OS keychain entry for sync auth token")
                })?;
                match entry.delete_credential() {
                    Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
                    Err(err) => {
                        handle_keyring_error(&err);
                        Err(anyhow::Error::new(err))
                    }
                }
            }),
            fallback_path,
        )
    } else {
        store_token_with_writer(
            trimmed,
            None::<fn(&str) -> std::result::Result<(), (KeyringFailureKind, String)>>,
            None::<fn() -> Result<()>>,
            fallback_path,
        )
    }
}

fn delete_keyring_token() -> Result<()> {
    let entry = keyring_entry().map_err(|err| {
        anyhow::Error::new(err)
            .context("Failed to initialize OS keychain entry for sync auth token")
    })?;
    match entry.delete_credential() {
        Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(err) => {
            handle_keyring_error(&err);
            Err(anyhow::Error::new(err)
                .context("Failed to delete sync auth token from OS keychain"))
        }
    }
}

pub(super) fn clear_token_with_deleter<D>(
    delete_keyring: Option<D>,
    fallback_path: &Path,
) -> Result<()>
where
    D: FnOnce() -> Result<()>,
{
    let keyring_res = delete_keyring.map(|delete| delete());
    let fallback_res = remove_file_if_exists(fallback_path);

    match (keyring_res, fallback_res) {
        (Some(Err(k_err)), Err(f_err)) => {
            bail!(
                "Failed to clear sync auth token from OS keychain ({k_err}) and fallback file {:?} ({f_err})",
                fallback_path
            );
        }
        (Some(Err(k_err)), Ok(())) => {
            Err(k_err.context("Fallback token file cleared, but removing the sync auth token from the OS keychain failed"))
        }
        (_, Err(f_err)) => Err(f_err),
        (_, Ok(())) => Ok(()),
    }
}

pub(super) fn clear_token_with_backend(use_keyring: bool, fallback_path: &Path) -> Result<()> {
    if use_keyring {
        clear_token_with_deleter(Some(delete_keyring_token), fallback_path)
    } else {
        clear_token_with_deleter(None::<fn() -> Result<()>>, fallback_path)
    }
}
