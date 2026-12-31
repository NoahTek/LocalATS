use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use localats_core::db::new_uuid_v7;
use localats_core::get_app_data_dir;
use serde::{Deserialize, Serialize};

pub const SYNC_CONFIG_FILENAME: &str = "sync_config.json";
pub const SYNC_TOKEN_FILENAME: &str = "sync_token";
pub const DEFAULT_SYNC_INTERVAL_SECS: u64 = 60;
pub const MIN_SYNC_INTERVAL_SECS: u64 = 5;
pub const MAX_SYNC_INTERVAL_SECS: u64 = 86_400;

const KEYRING_SERVICE: &str = "com.localats.desktop";
const KEYRING_ACCOUNT: &str = "sync_auth_token";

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

/// Device-local sync configuration persisted at `{app_data_dir}/sync_config.json`.
///
/// The bearer `auth_token` is never persisted in `sync_config.json`; it is stored
/// in the OS keychain (with a restricted `0600` sibling fallback file when the
/// OS keychain is unavailable) and populated in memory on load.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncConfig {
    pub enabled: bool,
    pub server_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_token: Option<String>,
    pub device_id: String,
    pub sync_interval_secs: u64,
    pub default_storage_mode: DefaultStorageMode,
    pub last_sync_seq: i64,
    pub last_synced_at: Option<String>,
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

fn token_fallback_path_for(config_path: &Path) -> PathBuf {
    let parent = match config_path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    parent.join(SYNC_TOKEN_FILENAME)
}

static KEYRING_STORE: Mutex<Option<Arc<keyring_core::CredentialStore>>> = Mutex::new(None);
#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
const KEYRING_CONNECT_TIMEOUT_SECS: &str = "5";
const REMIGRATION_COOLDOWN: Duration = Duration::from_secs(60);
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

fn is_keyring_connection_error(err: &keyring_core::Error) -> bool {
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

fn should_attempt_remigration(
    last_failure: Option<Instant>,
    now: Instant,
    cooldown: Duration,
) -> bool {
    match last_failure {
        None => true,
        Some(prev) => now.saturating_duration_since(prev) >= cooldown,
    }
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

/// Clamp `sync_interval_secs` to the supported upper bound.
pub fn clamp_sync_interval_secs(secs: u64) -> u64 {
    secs.min(MAX_SYNC_INTERVAL_SECS)
}

fn allow_insecure_http() -> bool {
    matches!(
        std::env::var("LOCALATS_ALLOW_INSECURE_HTTP")
            .ok()
            .as_deref()
            .map(str::trim),
        Some("1") | Some("true") | Some("TRUE") | Some("yes") | Some("YES")
    )
}

fn is_loopback_url(url: &reqwest::Url) -> bool {
    match url.host_str() {
        Some(host) => {
            if host.eq_ignore_ascii_case("localhost") {
                return true;
            }
            let stripped = host.trim_start_matches('[').trim_end_matches(']');
            stripped
                .parse::<std::net::IpAddr>()
                .map(|ip| ip.is_loopback())
                .unwrap_or(false)
        }
        None => false,
    }
}

fn validate_base_url_with_policy(base_url: &str, allow_insecure: bool) -> Result<String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        bail!("Sync server URL must not be empty");
    }

    let parsed = reqwest::Url::parse(trimmed)
        .with_context(|| format!("Invalid sync server URL '{trimmed}'"))?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        bail!("Sync server URL must use http or https scheme (got '{scheme}')");
    }
    if parsed.host_str().is_none() {
        bail!("Sync server URL must include a host");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        bail!("Sync server URL must not include embedded credentials");
    }
    if parsed.query().is_some() {
        bail!("Sync server URL must not include a query string");
    }
    if parsed.fragment().is_some() {
        bail!("Sync server URL must not include a fragment");
    }
    if scheme == "http" && !is_loopback_url(&parsed) && !allow_insecure {
        bail!(
            "Refusing non-loopback plain HTTP sync server URL '{trimmed}'. Use https:// (or set LOCALATS_ALLOW_INSECURE_HTTP=1 to override)."
        );
    }

    Ok(trimmed.to_string())
}

/// Validate and normalize a sync server base URL (stripping trailing slashes).
///
/// Enforces:
/// - Non-empty `http` or `https` URL with a host.
/// - No embedded userinfo (`user:pass@`), query string (`?...`), or fragment (`#...`).
/// - HTTPS for non-loopback hosts unless `LOCALATS_ALLOW_INSECURE_HTTP` is set.
pub(crate) fn validate_base_url(base_url: &str) -> Result<String> {
    validate_base_url_with_policy(base_url, allow_insecure_http())
}

/// Validate user-supplied sync configuration inputs before persisting them.
///
/// - When `server_url` is non-empty, validates it via [`validate_base_url`].
/// - Requires `sync_interval_secs` within `MIN_SYNC_INTERVAL_SECS..=MAX_SYNC_INTERVAL_SECS`.
pub fn validate_sync_config_inputs(server_url: &str, sync_interval_secs: u64) -> Result<()> {
    let trimmed_url = server_url.trim();
    if !trimmed_url.is_empty() {
        validate_base_url(trimmed_url)?;
    }

    if !(MIN_SYNC_INTERVAL_SECS..=MAX_SYNC_INTERVAL_SECS).contains(&sync_interval_secs) {
        bail!(
            "Sync interval must be between {MIN_SYNC_INTERVAL_SECS} and {MAX_SYNC_INTERVAL_SECS} seconds (got {sync_interval_secs})"
        );
    }

    Ok(())
}

#[cfg(windows)]
const WRITE_DAC: u32 = 0x0004_0000;

#[cfg(windows)]
struct WinHandleGuard(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Drop for WinHandleGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
struct LocalFreeGuard(*mut core::ffi::c_void);

#[cfg(windows)]
impl Drop for LocalFreeGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::LocalFree(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn current_process_token_user_buf() -> std::io::Result<Vec<usize>> {
    use windows_sys::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, FALSE, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, IsValidSid, TokenUser, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut token: HANDLE = std::ptr::null_mut();
    let ok = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
    if ok == FALSE {
        return Err(std::io::Error::last_os_error());
    }
    let _token_guard = WinHandleGuard(token);

    let mut required_len: u32 = 0;
    let ok = unsafe {
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut required_len)
    };
    if ok != FALSE || required_len == 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) || required_len == 0 {
            return Err(err);
        }
    }

    let word_count = (required_len as usize).div_ceil(std::mem::size_of::<usize>());
    let mut buf = vec![0usize; word_count];
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            required_len,
            &mut required_len,
        )
    };
    if ok == FALSE {
        return Err(std::io::Error::last_os_error());
    }

    let user_sid = unsafe { (*(buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };
    if user_sid.is_null() || unsafe { IsValidSid(user_sid) } == FALSE {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            "invalid process token user SID",
        ));
    }

    Ok(buf)
}

/// Apply a protected owner-only DACL (`GENERIC_ALL`, inheritance disabled) to `file`.
///
/// The handle must have `WRITE_DAC` permission (e.g., opened with
/// `OpenOptionsExt::access_mode(GENERIC_WRITE | WRITE_DAC)` or `WRITE_DAC`).
#[cfg(windows)]
fn apply_owner_only_dacl(file: &fs::File) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, GENERIC_ALL};
    use windows_sys::Win32::Security::Authorization::{
        SetEntriesInAclW, SetSecurityInfo, EXPLICIT_ACCESS_W, NO_MULTIPLE_TRUSTEE, SET_ACCESS,
        SE_FILE_OBJECT, TRUSTEE_IS_SID, TRUSTEE_IS_USER, TRUSTEE_W,
    };
    use windows_sys::Win32::Security::{
        ACL, DACL_SECURITY_INFORMATION, NO_INHERITANCE, PROTECTED_DACL_SECURITY_INFORMATION,
        TOKEN_USER,
    };

    let token_user_buf = current_process_token_user_buf()?;
    let user_sid = unsafe { (*(token_user_buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };

    let ea = EXPLICIT_ACCESS_W {
        grfAccessPermissions: GENERIC_ALL,
        grfAccessMode: SET_ACCESS,
        grfInheritance: NO_INHERITANCE,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: std::ptr::null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_USER,
            ptstrName: user_sid.cast(),
        },
    };

    let mut new_dacl: *mut ACL = std::ptr::null_mut();
    let status = unsafe { SetEntriesInAclW(1, &ea, std::ptr::null(), &mut new_dacl) };
    if status != ERROR_SUCCESS {
        return Err(std::io::Error::from_raw_os_error(status as i32));
    }
    let _dacl_guard = LocalFreeGuard(new_dacl.cast());

    let status = unsafe {
        SetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            new_dacl,
            std::ptr::null(),
        )
    };
    if status != ERROR_SUCCESS {
        return Err(std::io::Error::from_raw_os_error(status as i32));
    }

    Ok(())
}

#[cfg(windows)]
fn warn_windows_acl_gap(path: &Path, err: &std::io::Error) {
    // Unix 0600 mode bits do not apply on Windows. If applying an explicit
    // protected owner-only DACL fails, the fallback token file may still
    // inherit the parent app-data directory ACL (typically user-profile scoped).
    tracing::warn!(
        path = %path.display(),
        error = %err,
        "OS keychain unavailable on Windows and failed to apply owner-only DACL to fallback token file; file may inherit app-data directory ACLs"
    );
}

#[cfg(windows)]
fn tighten_windows_token_permissions(path: &Path) {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::GENERIC_WRITE;

    let file = match OpenOptions::new()
        .write(true)
        .access_mode(GENERIC_WRITE | WRITE_DAC)
        .open(path)
    {
        Ok(f) => f,
        Err(err) => {
            warn_windows_acl_gap(path, &err);
            return;
        }
    };
    if let Err(err) = apply_owner_only_dacl(&file) {
        warn_windows_acl_gap(path, &err);
    }
}

#[cfg(unix)]
fn tighten_config_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;

    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if !meta.file_type().is_file() {
        return;
    }
    let mode = meta.permissions().mode() & 0o777;
    if (mode & 0o077) != 0 {
        tracing::warn!(
            mode = %format_args!("{mode:o}"),
            path = %path.display(),
            "Tightening lax permissions on file to 600"
        );
        let perms = fs::Permissions::from_mode(0o600);
        if let Err(err) = fs::set_permissions(path, perms) {
            tracing::warn!(
                path = %path.display(),
                error = %err,
                "Failed to tighten permissions on file"
            );
        }
    }
}

fn write_file_atomic(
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

fn remove_file_if_exists(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("Failed to remove file {:?}", path)),
    }
}

fn read_secret_file(path: &Path) -> Result<Option<String>> {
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

    #[cfg(unix)]
    tighten_config_permissions(path);
    #[cfg(windows)]
    tighten_windows_token_permissions(path);

    let raw = fs::read_to_string(path)
        .with_context(|| format!("Failed to read fallback token file {:?}", path))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    Ok(Some(trimmed.to_string()))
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
enum KeyringFailureKind {
    /// Temporary condition (e.g., locked keychain, daemon timeout, busy store).
    /// Must NOT silently downgrade to plaintext fallback storage.
    Transient,
    /// Input/encoding error (e.g., oversized or invalid token/attribute).
    /// Must NOT silently downgrade to plaintext fallback storage.
    InvalidInput,
    /// Permanent inability to use the OS keyring on this host/account.
    Permanent,
}

fn classify_keyring_error(err: &keyring_core::Error) -> KeyringFailureKind {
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
fn load_token_with_reader<F>(
    read_keyring: Option<F>,
    fallback_path: &Path,
) -> Result<Option<String>>
where
    F: FnOnce() -> Result<Option<String>>,
{
    load_token_with_io(read_keyring, None::<fn(&str) -> Result<()>>, fallback_path)
}

fn load_token_with_io<F, M>(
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

fn load_token_with_backend(use_keyring: bool, fallback_path: &Path) -> Result<Option<String>> {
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

fn store_token_with_writer<W, D>(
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

fn store_token_with_backend(token: &str, use_keyring: bool, fallback_path: &Path) -> Result<()> {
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

fn clear_token_with_deleter<D>(delete_keyring: Option<D>, fallback_path: &Path) -> Result<()>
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

fn clear_token_with_backend(use_keyring: bool, fallback_path: &Path) -> Result<()> {
    if use_keyring {
        clear_token_with_deleter(Some(delete_keyring_token), fallback_path)
    } else {
        clear_token_with_deleter(None::<fn() -> Result<()>>, fallback_path)
    }
}

fn load_config_json_unlocked(path: &Path) -> Result<(SyncConfig, bool, Option<String>)> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            let cfg = SyncConfig::default();
            save_config_json_unlocked(path, &cfg)?;
            return Ok((cfg, true, None));
        }
        Err(err) => {
            return Err(err).with_context(|| format!("Failed to stat sync config at {:?}", path));
        }
    };
    if !meta.file_type().is_file() {
        bail!(
            "Refusing to read non-regular sync config file at {:?}",
            path
        );
    }

    let raw = fs::read_to_string(path)
        .with_context(|| format!("Failed to read sync config at {:?}", path))?;

    #[cfg(unix)]
    tighten_config_permissions(path);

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

fn save_config_json_unlocked(path: &Path, config: &SyncConfig) -> Result<()> {
    let mut normalized = config.clone();
    normalized.sync_interval_secs = clamp_sync_interval_secs(normalized.sync_interval_secs);
    normalized.auth_token = None;

    let bytes =
        serde_json::to_vec_pretty(&normalized).context("Failed to serialize sync config")?;
    write_file_atomic(path, &bytes, SYNC_CONFIG_FILENAME, false)
}

fn load_sync_config_with_backend(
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
fn save_sync_config_with_backend(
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

fn update_sync_config_and_token_with_backend<F>(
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

fn update_sync_config_and_token_inner<F, S, K, C, L>(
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

fn update_sync_config_at_path_unlocked<F>(path: &Path, f: F) -> Result<SyncConfig>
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
    fn save_and_load_round_trip_keeps_token_out_of_json_and_no_leftover_tmp_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SYNC_CONFIG_FILENAME);
        let token_path = dir.path().join(SYNC_TOKEN_FILENAME);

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
        assert!(!raw.contains("secret-token"), "token leaked to JSON: {raw}");
        assert!(!raw.contains("auth_token"), "auth_token key in JSON: {raw}");
        assert_eq!(
            fs::read_to_string(&token_path).expect("read token"),
            "secret-token"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&token_path)
                .expect("token meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        let mut entries: Vec<_> = fs::read_dir(dir.path())
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        entries.sort();
        assert_eq!(
            entries,
            vec![
                SYNC_CONFIG_FILENAME.to_string(),
                SYNC_TOKEN_FILENAME.to_string()
            ]
        );

        // Overwrite with LocalOnly and clear token to verify atomic replacement & cleanup.
        let mut updated = expected;
        updated.default_storage_mode = DefaultStorageMode::LocalOnly;
        updated.last_sync_seq = 99;
        updated.auth_token = None;
        save_sync_config_to_path(&path, &updated).expect("overwrite");
        let reloaded = load_sync_config_from_path(&path).expect("reload");
        assert_eq!(reloaded, updated);
        assert!(!token_path.exists());
    }

    #[test]
    fn migrates_legacy_plaintext_auth_token_out_of_json() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SYNC_CONFIG_FILENAME);
        let token_path = dir.path().join(SYNC_TOKEN_FILENAME);

        fs::write(
            &path,
            r#"{ "enabled": true, "server_url": "https://ats.example.com", "auth_token": "legacy-secret", "device_id": "dev-1" }"#,
        )
        .expect("write legacy json");

        let loaded = load_sync_config_from_path(&path).expect("load legacy");
        assert_eq!(loaded.auth_token.as_deref(), Some("legacy-secret"));

        let raw = fs::read_to_string(&path).expect("read migrated json");
        assert!(
            !raw.contains("legacy-secret"),
            "legacy secret still in JSON: {raw}"
        );
        assert!(
            !raw.contains("auth_token"),
            "auth_token key still in JSON: {raw}"
        );
        assert_eq!(
            fs::read_to_string(&token_path).expect("read token"),
            "legacy-secret"
        );
    }

    #[test]
    fn update_sync_config_preserves_other_fields_and_stored_token() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SYNC_CONFIG_FILENAME);

        let initial = SyncConfig {
            enabled: true,
            server_url: "https://ats.example.com".to_string(),
            auth_token: Some("keep-me".to_string()),
            device_id: "dev-1".to_string(),
            sync_interval_secs: 90,
            default_storage_mode: DefaultStorageMode::Both,
            last_sync_seq: 10,
            last_synced_at: None,
        };
        save_sync_config_to_path(&path, &initial).expect("save initial");

        // Concurrent cursor updates and settings changes serialize under the shared lock.
        std::thread::scope(|s| {
            let p1 = &path;
            let p2 = &path;
            s.spawn(move || {
                update_sync_config_at_path(p1, |cfg| {
                    cfg.last_sync_seq = 55;
                    cfg.last_synced_at = Some("2026-12-26T00:00:00Z".to_string());
                    true
                })
                .expect("cursor update");
            });
            s.spawn(move || {
                update_sync_config_at_path(p2, |cfg| {
                    cfg.default_storage_mode = DefaultStorageMode::ServerOnly;
                    true
                })
                .expect("mode update");
            });
        });

        let loaded = load_sync_config_from_path(&path).expect("reload");
        assert_eq!(loaded.last_sync_seq, 55);
        assert_eq!(
            loaded.last_synced_at.as_deref(),
            Some("2026-12-26T00:00:00Z")
        );
        assert_eq!(loaded.default_storage_mode, DefaultStorageMode::ServerOnly);
        assert_eq!(loaded.auth_token.as_deref(), Some("keep-me"));
    }

    #[test]
    fn token_backend_store_load_and_clear_round_trip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fallback = dir.path().join(SYNC_TOKEN_FILENAME);

        assert_eq!(
            load_token_with_backend(false, &fallback).expect("load empty"),
            None
        );

        store_token_with_backend("  tok-abc  ", false, &fallback).expect("store");
        assert_eq!(
            load_token_with_backend(false, &fallback).expect("load stored"),
            Some("tok-abc".to_string())
        );

        // Storing whitespace clears the token.
        store_token_with_backend("   ", false, &fallback).expect("store empty");
        assert_eq!(
            load_token_with_backend(false, &fallback).expect("load cleared"),
            None
        );
        assert!(!fallback.exists());

        store_token_with_backend("tok-xyz", false, &fallback).expect("store again");
        clear_token_with_backend(false, &fallback).expect("clear");
        assert_eq!(
            load_token_with_backend(false, &fallback).expect("load after clear"),
            None
        );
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

    #[test]
    fn debug_redacts_auth_token() {
        let cfg = SyncConfig {
            auth_token: Some("super-secret-token".to_string()),
            ..SyncConfig::default()
        };
        let rendered = format!("{cfg:?}");
        assert!(!rendered.contains("super-secret-token"), "{rendered}");
        assert!(rendered.contains("[REDACTED]"), "{rendered}");

        let empty = SyncConfig {
            auth_token: None,
            ..SyncConfig::default()
        };
        assert!(format!("{empty:?}").contains("auth_token: None"));
    }

    #[test]
    fn sync_interval_secs_is_clamped_to_max() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SYNC_CONFIG_FILENAME);

        let cfg = SyncConfig {
            sync_interval_secs: MAX_SYNC_INTERVAL_SECS + 500,
            ..SyncConfig::default()
        };
        save_sync_config_to_path(&path, &cfg).expect("save");
        let loaded = load_sync_config_from_path(&path).expect("load");
        assert_eq!(loaded.sync_interval_secs, MAX_SYNC_INTERVAL_SECS);
    }

    #[cfg(unix)]
    #[test]
    fn load_tightens_lax_unix_permissions_to_0600() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SYNC_CONFIG_FILENAME);

        fs::write(&path, r#"{ "enabled": false, "device_id": "dev-1" }"#).expect("write");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("chmod 644");

        let _ = load_sync_config_from_path(&path).expect("load");
        let mode = fs::metadata(&path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[cfg(windows)]
    fn assert_protected_owner_only_dacl(path: &Path) {
        use std::os::windows::fs::OpenOptionsExt;
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::{ERROR_SUCCESS, FALSE};
        use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
        use windows_sys::Win32::Security::{
            AclSizeInformation, EqualSid, GetAce, GetAclInformation, GetSecurityDescriptorControl,
            GetSecurityDescriptorDacl, ACCESS_ALLOWED_ACE, ACL, ACL_SIZE_INFORMATION,
            DACL_SECURITY_INFORMATION, INHERITED_ACE, PSECURITY_DESCRIPTOR, SE_DACL_PROTECTED,
            TOKEN_USER,
        };

        const READ_CONTROL: u32 = 0x0002_0000;
        const FILE_ALL_ACCESS: u32 = 0x001F_01FF;
        const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;

        let file = OpenOptions::new()
            .access_mode(READ_CONTROL)
            .open(path)
            .expect("open token file with READ_CONTROL");

        let mut dacl: *mut ACL = std::ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
        let status = unsafe {
            GetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut dacl,
                std::ptr::null_mut(),
                &mut sd,
            )
        };
        assert_eq!(status, ERROR_SUCCESS, "GetSecurityInfo failed: {status}");
        let _sd_guard = LocalFreeGuard(sd);

        let mut control: u16 = 0;
        let mut revision: u32 = 0;
        let ok = unsafe { GetSecurityDescriptorControl(sd, &mut control, &mut revision) };
        assert_ne!(ok, FALSE, "GetSecurityDescriptorControl failed");
        assert_ne!(
            control & SE_DACL_PROTECTED,
            0,
            "expected protected DACL (control={control:#x})"
        );

        let mut dacl_present = FALSE;
        let mut dacl_defaulted = FALSE;
        let mut checked_dacl: *mut ACL = std::ptr::null_mut();
        let ok = unsafe {
            GetSecurityDescriptorDacl(
                sd,
                &mut dacl_present,
                &mut checked_dacl,
                &mut dacl_defaulted,
            )
        };
        assert_ne!(ok, FALSE, "GetSecurityDescriptorDacl failed");
        assert_ne!(dacl_present, FALSE, "DACL must be present");
        assert!(!checked_dacl.is_null(), "DACL must not be NULL");

        let mut size_info = ACL_SIZE_INFORMATION {
            AceCount: 0,
            AclBytesInUse: 0,
            AclBytesFree: 0,
        };
        let ok = unsafe {
            GetAclInformation(
                checked_dacl,
                (&mut size_info as *mut ACL_SIZE_INFORMATION).cast(),
                std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            )
        };
        assert_ne!(ok, FALSE, "GetAclInformation failed");
        assert_eq!(size_info.AceCount, 1, "expected exactly one owner ACE");

        let mut ace_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let ok = unsafe { GetAce(checked_dacl, 0, &mut ace_ptr) };
        assert_ne!(ok, FALSE, "GetAce failed");

        let ace = unsafe { &*(ace_ptr.cast::<ACCESS_ALLOWED_ACE>()) };
        assert_eq!(ace.Header.AceType, ACCESS_ALLOWED_ACE_TYPE);
        assert_eq!(ace.Header.AceFlags & (INHERITED_ACE as u8), 0);
        // Windows maps GENERIC_ALL to FILE_ALL_ACCESS on file objects.
        assert_eq!(ace.Mask, FILE_ALL_ACCESS);

        let ace_sid = std::ptr::addr_of!(ace.SidStart).cast_mut().cast();
        let token_user_buf = current_process_token_user_buf().expect("current user SID");
        let expected_sid = unsafe { (*(token_user_buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };
        assert_ne!(
            unsafe { EqualSid(ace_sid, expected_sid) },
            FALSE,
            "ACE SID must match current process user"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_fallback_token_applies_protected_owner_only_dacl_and_allows_owner_rw() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fallback = dir.path().join(SYNC_TOKEN_FILENAME);

        store_token_with_backend("win-secret-1", false, &fallback).expect("store fallback token");
        assert_protected_owner_only_dacl(&fallback);
        assert_eq!(
            load_token_with_backend(false, &fallback).expect("load fallback token"),
            Some("win-secret-1".to_string())
        );

        // Overwrite works without owner lockout.
        store_token_with_backend("win-secret-2", false, &fallback)
            .expect("overwrite fallback token");
        assert_protected_owner_only_dacl(&fallback);
        assert_eq!(
            fs::read_to_string(&fallback).expect("owner read"),
            "win-secret-2"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_read_secret_file_tightens_existing_token_dacl() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fallback = dir.path().join(SYNC_TOKEN_FILENAME);

        fs::write(&fallback, "preexisting-win-secret").expect("write preexisting token");
        let loaded = read_secret_file(&fallback).expect("read secret file");
        assert_eq!(loaded.as_deref(), Some("preexisting-win-secret"));
        assert_protected_owner_only_dacl(&fallback);
    }

    #[test]
    fn update_sync_config_and_token_clear_does_not_resurrect_legacy_json_token() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SYNC_CONFIG_FILENAME);
        let token_path = dir.path().join(SYNC_TOKEN_FILENAME);

        fs::write(
            &path,
            r#"{ "enabled": true, "server_url": "https://ats.example.com", "auth_token": "legacy-secret", "device_id": "dev-1" }"#,
        )
        .expect("write legacy json");

        let (updated, has_token) =
            update_sync_config_and_token_at_path(&path, TokenUpdate::Clear, |cfg| {
                cfg.enabled = false;
                true
            })
            .expect("clear with legacy json");

        assert!(!has_token);
        assert!(!updated.enabled);
        assert!(
            !token_path.exists(),
            "legacy token resurrected in fallback file"
        );

        let raw = fs::read_to_string(&path).expect("read json");
        assert!(
            !raw.contains("legacy-secret"),
            "legacy secret still in JSON: {raw}"
        );
        assert!(
            !raw.contains("auth_token"),
            "auth_token key still in JSON: {raw}"
        );

        let reloaded = load_sync_config_from_path(&path).expect("reload");
        assert_eq!(reloaded.auth_token, None);
    }

    #[test]
    fn update_sync_config_and_token_replace_does_not_resurrect_legacy_json_token() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SYNC_CONFIG_FILENAME);
        let token_path = dir.path().join(SYNC_TOKEN_FILENAME);

        fs::write(
            &path,
            r#"{ "enabled": true, "server_url": "https://old.example.com", "auth_token": "legacy-secret", "device_id": "dev-1" }"#,
        )
        .expect("write legacy json");

        let (updated, has_token) =
            update_sync_config_and_token_at_path(&path, TokenUpdate::Set("new-secret"), |cfg| {
                cfg.server_url = "https://new.example.com".to_string();
                true
            })
            .expect("replace with legacy json");

        assert!(has_token);
        assert_eq!(updated.server_url, "https://new.example.com");
        assert_eq!(
            fs::read_to_string(&token_path).expect("read token"),
            "new-secret"
        );

        let raw = fs::read_to_string(&path).expect("read json");
        assert!(
            !raw.contains("legacy-secret"),
            "legacy secret still in JSON: {raw}"
        );
        assert!(
            !raw.contains("new-secret"),
            "new secret leaked to JSON: {raw}"
        );
        assert!(
            !raw.contains("auth_token"),
            "auth_token key still in JSON: {raw}"
        );

        let reloaded = load_sync_config_from_path(&path).expect("reload");
        assert_eq!(reloaded.auth_token.as_deref(), Some("new-secret"));
    }

    #[test]
    fn update_sync_config_and_token_whitespace_set_clears_legacy_json_token() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SYNC_CONFIG_FILENAME);
        let token_path = dir.path().join(SYNC_TOKEN_FILENAME);

        fs::write(
            &path,
            r#"{ "enabled": true, "auth_token": "legacy-secret", "device_id": "dev-1" }"#,
        )
        .expect("write legacy json");

        let (_, has_token) =
            update_sync_config_and_token_at_path(&path, TokenUpdate::Set("   "), |_| false)
                .expect("whitespace set");

        assert!(!has_token);
        assert!(!token_path.exists());

        let raw = fs::read_to_string(&path).expect("read json");
        assert!(
            !raw.contains("auth_token"),
            "auth_token key still in JSON: {raw}"
        );
    }

    #[test]
    fn update_sync_config_and_token_keep_migrates_legacy_json_token() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SYNC_CONFIG_FILENAME);
        let token_path = dir.path().join(SYNC_TOKEN_FILENAME);

        fs::write(
            &path,
            r#"{ "enabled": false, "auth_token": "legacy-secret", "device_id": "dev-1" }"#,
        )
        .expect("write legacy json");

        let (updated, has_token) =
            update_sync_config_and_token_at_path(&path, TokenUpdate::Keep, |cfg| {
                cfg.enabled = true;
                true
            })
            .expect("keep with legacy json");

        assert!(has_token);
        assert!(updated.enabled);
        assert_eq!(
            fs::read_to_string(&token_path).expect("read token"),
            "legacy-secret"
        );

        let raw = fs::read_to_string(&path).expect("read json");
        assert!(
            !raw.contains("auth_token"),
            "auth_token key still in JSON: {raw}"
        );
    }

    #[test]
    fn fresh_config_creation_still_loads_existing_token() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SYNC_CONFIG_FILENAME);
        let token_path = dir.path().join(SYNC_TOKEN_FILENAME);

        assert!(!path.exists());
        fs::write(&token_path, "preexisting-token").expect("write token");

        let loaded = load_sync_config_from_path(&path).expect("load fresh config");
        assert!(path.exists());
        assert_eq!(loaded.auth_token.as_deref(), Some("preexisting-token"));
    }

    #[test]
    fn load_token_with_reader_distinguishes_no_entry_from_keyring_errors() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fallback = dir.path().join(SYNC_TOKEN_FILENAME);

        // NoEntry with no fallback file -> Ok(None)
        assert_eq!(
            load_token_with_reader(Some(|| Ok(None)), &fallback).expect("no entry"),
            None
        );

        // Transient keyring error with no fallback file -> Err(...)
        let err =
            load_token_with_reader(Some(|| Err(anyhow::anyhow!("keyring locked"))), &fallback)
                .expect_err("keyring error must propagate when no fallback exists");
        assert!(err.to_string().contains("keyring locked"));

        // Transient keyring error WITH fallback file -> Ok(Some(fallback))
        fs::write(&fallback, "fallback-tok").expect("write fallback");
        assert_eq!(
            load_token_with_reader(Some(|| Err(anyhow::anyhow!("keyring locked"))), &fallback,)
                .expect("fallback rescues keyring error"),
            Some("fallback-tok".to_string())
        );

        // Fallback file takes precedence over a stale keyring entry without reading it
        assert_eq!(
            load_token_with_reader(
                Some(|| {
                    panic!("keyring reader should not be called when fallback file has a token")
                }),
                &fallback,
            )
            .expect("fallback takes precedence over stale keyring entry"),
            Some("fallback-tok".to_string())
        );
    }

    #[test]
    fn store_token_distinguishes_transient_and_permanent_keyring_errors() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fallback = dir.path().join(SYNC_TOKEN_FILENAME);

        // Transient error must fail without creating a plaintext fallback file.
        let err = store_token_with_writer(
            "secret-1",
            Some(|_: &str| Err((KeyringFailureKind::Transient, "keychain locked".to_string()))),
            None::<fn() -> Result<()>>,
            &fallback,
        )
        .expect_err("transient keyring error must not downgrade to plaintext");
        assert!(err.to_string().contains("temporarily unavailable"));
        assert!(!fallback.exists());

        // Permanent error falls back to restricted file and attempts stale keyring cleanup.
        let cleaned = std::sync::atomic::AtomicBool::new(false);
        store_token_with_writer(
            "secret-2",
            Some(|_: &str| {
                Err((
                    KeyringFailureKind::Permanent,
                    "no secret service".to_string(),
                ))
            }),
            Some(|| {
                cleaned.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            }),
            &fallback,
        )
        .expect("permanent keyring error should fall back");
        assert!(cleaned.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(
            fs::read_to_string(&fallback).expect("read fallback"),
            "secret-2"
        );
    }

    #[test]
    fn load_token_remigrates_fallback_token_when_keyring_recovers() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fallback = dir.path().join(SYNC_TOKEN_FILENAME);
        fs::write(&fallback, "fallback-secret").expect("write fallback");

        // When migration still fails, fallback file stays intact and token is still returned.
        let loaded = load_token_with_io(
            Some(|| panic!("reader should not run when fallback exists")),
            Some(|_: &str| Err(anyhow::anyhow!("still locked"))),
            &fallback,
        )
        .expect("load with failing migration");
        assert_eq!(loaded.as_deref(), Some("fallback-secret"));
        assert!(fallback.exists());

        // When migration succeeds, token is written to keyring and fallback file is removed.
        let migrated = std::cell::RefCell::new(None::<String>);
        let loaded = load_token_with_io(
            Some(|| panic!("reader should not run when fallback exists")),
            Some(|tok: &str| {
                *migrated.borrow_mut() = Some(tok.to_string());
                Ok(())
            }),
            &fallback,
        )
        .expect("load with succeeding migration");
        assert_eq!(loaded.as_deref(), Some("fallback-secret"));
        assert_eq!(migrated.into_inner().as_deref(), Some("fallback-secret"));
        assert!(!fallback.exists());
    }

    #[test]
    fn classify_keyring_error_separates_locked_from_unavailable() {
        let locked = keyring_core::Error::NoStorageAccess("user keychain is locked".into());
        assert_eq!(
            classify_keyring_error(&locked),
            KeyringFailureKind::Transient
        );

        let no_service = keyring_core::Error::PlatformFailure(
            "org.freedesktop.DBus.Error.ServiceUnknown: no secret service".into(),
        );
        assert_eq!(
            classify_keyring_error(&no_service),
            KeyringFailureKind::Permanent
        );

        let no_dbus_session = keyring_core::Error::PlatformFailure(
            "No DBus session or Secret Service provider found".into(),
        );
        assert_eq!(
            classify_keyring_error(&no_dbus_session),
            KeyringFailureKind::Permanent
        );

        let too_long = keyring_core::Error::TooLong("password".into(), 1024);
        assert_eq!(
            classify_keyring_error(&too_long),
            KeyringFailureKind::InvalidInput
        );

        let invalid = keyring_core::Error::Invalid("password".into(), "bad value".into());
        assert_eq!(
            classify_keyring_error(&invalid),
            KeyringFailureKind::InvalidInput
        );

        let bad_encoding = keyring_core::Error::BadEncoding(vec![0xff]);
        assert_eq!(
            classify_keyring_error(&bad_encoding),
            KeyringFailureKind::InvalidInput
        );

        assert_eq!(
            classify_keyring_error(&keyring_core::Error::NoDefaultStore),
            KeyringFailureKind::Permanent
        );
        assert_eq!(
            classify_keyring_error(&keyring_core::Error::NotSupportedByStore(
                "unsupported".into()
            )),
            KeyringFailureKind::Permanent
        );
    }

    #[test]
    fn store_token_rejects_invalid_input_without_fallback() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fallback = dir.path().join(SYNC_TOKEN_FILENAME);

        let err = store_token_with_writer(
            "bad-token",
            Some(|_: &str| {
                Err((
                    KeyringFailureKind::InvalidInput,
                    "token too long".to_string(),
                ))
            }),
            None::<fn() -> Result<()>>,
            &fallback,
        )
        .expect_err("invalid input must not downgrade to plaintext fallback");
        assert!(err.to_string().contains("refusing to downgrade"));
        assert!(!fallback.exists());
    }

    #[test]
    fn clear_token_with_deleter_propagates_keyring_errors_after_clearing_fallback() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fallback = dir.path().join(SYNC_TOKEN_FILENAME);
        fs::write(&fallback, "stale-fallback").expect("write fallback");

        let err =
            clear_token_with_deleter(Some(|| Err(anyhow::anyhow!("keychain locked"))), &fallback)
                .expect_err("keyring delete failure must return error");
        assert!(err.to_string().contains("OS keychain"));
        assert!(
            !fallback.exists(),
            "fallback file should still be removed when keyring delete fails"
        );

        clear_token_with_deleter(Some(|| Ok(())), &fallback).expect("ok delete");
    }

    #[test]
    fn remigration_cooldown_and_connection_error_detection() {
        let now = Instant::now();
        assert!(should_attempt_remigration(None, now, REMIGRATION_COOLDOWN));
        assert!(!should_attempt_remigration(
            Some(now),
            now + Duration::from_secs(10),
            REMIGRATION_COOLDOWN
        ));
        assert!(should_attempt_remigration(
            Some(now),
            now + REMIGRATION_COOLDOWN,
            REMIGRATION_COOLDOWN
        ));

        let disconnected =
            keyring_core::Error::PlatformFailure("DBus connection closed unexpectedly".into());
        assert!(is_keyring_connection_error(&disconnected));
        let not_found = keyring_core::Error::NoEntry;
        assert!(!is_keyring_connection_error(&not_found));
        let too_long = keyring_core::Error::TooLong("password".into(), 1024);
        assert!(!is_keyring_connection_error(&too_long));
    }

    #[test]
    fn store_token_fails_closed_when_stale_fallback_removal_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let fallback = dir.path().join(SYNC_TOKEN_FILENAME);

        // Normal file fallback is removed on successful keyring write.
        fs::write(&fallback, "stale-secret").expect("write stale fallback");
        store_token_with_writer(
            "new-secret",
            Some(|_: &str| Ok(())),
            None::<fn() -> Result<()>>,
            &fallback,
        )
        .expect("keyring write with removable fallback should succeed");
        assert!(!fallback.exists(), "stale fallback file should be removed");

        // Use a directory at fallback_path so fs::remove_file fails deterministically
        // without relying on chmod (which is bypassed when running as root).
        fs::create_dir(&fallback).expect("create fallback dir");
        let err = store_token_with_writer(
            "new-secret-2",
            Some(|_: &str| Ok(())),
            None::<fn() -> Result<()>>,
            &fallback,
        )
        .expect_err("failure to remove stale fallback must return an error");
        let msg = err.to_string();
        assert!(
            msg.contains("failed to remove stale fallback token file"),
            "unexpected error: {msg}"
        );
    }

    #[test]
    fn validate_sync_config_inputs_checks_scheme_and_interval_bounds() {
        assert!(validate_sync_config_inputs("", 60).is_ok());
        assert!(
            validate_sync_config_inputs("http://localhost:3131", MIN_SYNC_INTERVAL_SECS).is_ok()
        );
        assert!(validate_sync_config_inputs("http://127.0.0.1:3131", 60).is_ok());
        assert!(validate_sync_config_inputs("http://[::1]:3131", 60).is_ok());
        assert!(
            validate_sync_config_inputs("https://ats.example.com", MAX_SYNC_INTERVAL_SECS).is_ok()
        );

        assert!(validate_sync_config_inputs("http://ats.example.com", 60).is_err());
        assert!(validate_base_url_with_policy("http://ats.example.com", true).is_ok());
        assert!(validate_base_url_with_policy("http://ats.example.com", false).is_err());

        assert!(validate_sync_config_inputs("https://user:pass@ats.example.com", 60).is_err());
        assert!(validate_sync_config_inputs("https://user@ats.example.com", 60).is_err());
        assert!(validate_sync_config_inputs("https://:pass@ats.example.com", 60).is_err());
        assert!(validate_sync_config_inputs("https://ats.example.com?foo=bar", 60).is_err());
        assert!(validate_sync_config_inputs("https://ats.example.com?", 60).is_err());
        assert!(validate_sync_config_inputs("https://ats.example.com#frag", 60).is_err());
        assert!(validate_sync_config_inputs("https://ats.example.com#", 60).is_err());

        assert!(validate_sync_config_inputs("ftp://ats.example.com", 60).is_err());
        assert!(validate_sync_config_inputs("file:///etc/passwd", 60).is_err());
        assert!(validate_sync_config_inputs("not-a-url", 60).is_err());
        assert!(validate_sync_config_inputs("///", 60).is_err());
        assert!(
            validate_sync_config_inputs("https://ats.example.com", MIN_SYNC_INTERVAL_SECS - 1)
                .is_err()
        );
        assert!(
            validate_sync_config_inputs("https://ats.example.com", MAX_SYNC_INTERVAL_SECS + 1)
                .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn load_config_json_unlocked_rejects_non_regular_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("real.json");
        let link = dir.path().join(SYNC_CONFIG_FILENAME);
        fs::write(&target, r#"{ "enabled": false, "device_id": "dev-1" }"#).expect("write target");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");

        let err = load_config_json_unlocked(&link).expect_err("symlink must be rejected");
        assert!(err.to_string().contains("non-regular"));
    }

    #[test]
    fn update_sync_config_and_token_leaves_token_untouched_when_config_write_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SYNC_CONFIG_FILENAME);
        let token_path = dir.path().join(SYNC_TOKEN_FILENAME);

        let initial = SyncConfig {
            enabled: true,
            server_url: "https://old.example.com".to_string(),
            auth_token: Some("existing-token".to_string()),
            device_id: "dev-1".to_string(),
            ..SyncConfig::default()
        };
        save_sync_config_to_path(&path, &initial).expect("save initial");

        // Simulate a failed config JSON write on TokenUpdate::Set.
        let err = update_sync_config_and_token_inner(
            &path,
            TokenUpdate::Set("replacement-token"),
            |cfg| {
                cfg.server_url = "https://new.example.com".to_string();
                true
            },
            |_, _| bail!("simulated config write failure"),
            |tok| store_token_with_backend(tok, false, &token_path),
            || clear_token_with_backend(false, &token_path),
            || load_token_with_backend(false, &token_path),
        )
        .expect_err("config write failure must propagate");
        assert!(err.to_string().contains("simulated config write failure"));
        assert_eq!(
            fs::read_to_string(&token_path).expect("token unchanged"),
            "existing-token"
        );

        // Simulate a failed config JSON write on TokenUpdate::Clear.
        let err = update_sync_config_and_token_inner(
            &path,
            TokenUpdate::Clear,
            |cfg| {
                cfg.enabled = false;
                true
            },
            |_, _| bail!("simulated config write failure on clear"),
            |tok| store_token_with_backend(tok, false, &token_path),
            || clear_token_with_backend(false, &token_path),
            || load_token_with_backend(false, &token_path),
        )
        .expect_err("config write failure on clear must propagate");
        assert!(err.to_string().contains("simulated config write failure"));
        assert_eq!(
            fs::read_to_string(&token_path).expect("token unchanged on clear"),
            "existing-token"
        );
    }

    #[test]
    fn update_sync_config_and_token_rolls_back_config_when_token_update_fails() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(SYNC_CONFIG_FILENAME);

        let initial_raw = r#"{ "enabled": true, "server_url": "https://old.example.com", "device_id": "dev-1", "sync_interval_secs": 60, "default_storage_mode": "both", "last_sync_seq": 0 }"#;
        fs::write(&path, initial_raw).expect("write initial json");

        let err = update_sync_config_and_token_inner(
            &path,
            TokenUpdate::Set("new-secret"),
            |cfg| {
                cfg.server_url = "https://new.example.com".to_string();
                true
            },
            save_config_json_unlocked,
            |_| bail!("simulated keyring failure"),
            || Ok(()),
            || Ok(None),
        )
        .expect_err("token store failure must propagate");
        assert!(err.to_string().contains("simulated keyring failure"));

        let restored_raw = fs::read_to_string(&path).expect("read restored config");
        assert_eq!(restored_raw, initial_raw);

        // Rollback also restores a legacy auth_token key if present.
        let legacy_raw = r#"{ "enabled": true, "server_url": "https://old.example.com", "auth_token": "legacy-secret", "device_id": "dev-1" }"#;
        fs::write(&path, legacy_raw).expect("write legacy json");

        let err = update_sync_config_and_token_inner(
            &path,
            TokenUpdate::Clear,
            |cfg| {
                cfg.enabled = false;
                true
            },
            save_config_json_unlocked,
            |_| Ok(()),
            || bail!("simulated keyring delete failure"),
            || Ok(None),
        )
        .expect_err("token clear failure must propagate");
        assert!(err.to_string().contains("simulated keyring delete failure"));

        let restored_legacy = fs::read_to_string(&path).expect("read restored legacy config");
        assert_eq!(restored_legacy, legacy_raw);
    }
}
