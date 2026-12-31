use std::fs;
#[cfg(windows)]
use std::fs::OpenOptions;
#[cfg(windows)]
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};

use super::keyring::{
    classify_keyring_error, clear_token_with_backend, clear_token_with_deleter,
    is_keyring_connection_error, load_token_with_backend, load_token_with_io,
    load_token_with_reader, should_attempt_remigration, store_token_with_backend,
    store_token_with_writer, KeyringFailureKind, REMIGRATION_COOLDOWN,
};
#[cfg(windows)]
use super::permissions::{current_process_token_user_buf, LocalFreeGuard};
#[cfg(unix)]
use super::storage::load_config_json_unlocked;
#[cfg(windows)]
use super::storage::read_secret_file;
use super::storage::{save_config_json_unlocked, update_sync_config_and_token_inner};
use super::validation::validate_base_url_with_policy;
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
    store_token_with_backend("win-secret-2", false, &fallback).expect("overwrite fallback token");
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
    let err = load_token_with_reader(Some(|| Err(anyhow::anyhow!("keyring locked"))), &fallback)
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

    let err = clear_token_with_deleter(Some(|| Err(anyhow::anyhow!("keychain locked"))), &fallback)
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
    assert!(validate_sync_config_inputs("http://localhost:3131", MIN_SYNC_INTERVAL_SECS).is_ok());
    assert!(validate_sync_config_inputs("http://127.0.0.1:3131", 60).is_ok());
    assert!(validate_sync_config_inputs("http://[::1]:3131", 60).is_ok());
    assert!(validate_sync_config_inputs("https://ats.example.com", MAX_SYNC_INTERVAL_SECS).is_ok());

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
        validate_sync_config_inputs("https://ats.example.com", MIN_SYNC_INTERVAL_SECS - 1).is_err()
    );
    assert!(
        validate_sync_config_inputs("https://ats.example.com", MAX_SYNC_INTERVAL_SECS + 1).is_err()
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
