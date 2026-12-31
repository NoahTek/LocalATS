use std::fs;

use localats_core::db::{
    is_terminal_conflict_reason, now_sync_timestamp, parse_sync_timestamp, Database,
};
use localats_core::models::sync::SyncChange;
use localats_core::services::storage::{StorageAuditScope, TOMBSTONE_BLOB_RETENTION_DAYS};

use super::backoff::{
    classify_sync_error, classify_upload_errors, compute_retry_delay_secs,
    next_worker_backoff_state, UploadPhaseError, AUTH_BACKOFF_MIN_SECS, MAX_BACKOFF_SECS,
};
use super::files::{capture_regular_file_fingerprint, remove_local_file_verified};
use super::gc::{
    is_in_tombstone_gc_failure_cooldown, should_persist_tombstone_gc_timestamp,
    should_run_tombstone_gc, LAST_TOMBSTONE_GC_SETTING_KEY, TOMBSTONE_GC_FAILURE_COOLDOWN_SECS,
    TOMBSTONE_GC_INTERVAL_SECS,
};
use super::phases::split_push_batches;
use super::{
    detect_and_reset_cursor_on_server_url_change, SyncManager, LAST_SERVER_URL_SETTING_KEY,
};
use crate::sync::client::{SyncClientError, SyncErrorKind};
use crate::sync::{SyncConnectionState, SyncRuntimeStatus};

#[test]
fn retry_delay_applies_exponential_and_auth_backoff() {
    assert_eq!(compute_retry_delay_secs(10, 0, false), 10);
    let first_err = compute_retry_delay_secs(10, 1, false);
    assert!((10..=12).contains(&first_err), "got {first_err}");
    let second_err = compute_retry_delay_secs(10, 2, false);
    assert!((20..=24).contains(&second_err), "got {second_err}");

    let auth_err = compute_retry_delay_secs(5, 1, true);
    assert!(
        (AUTH_BACKOFF_MIN_SECS..=MAX_BACKOFF_SECS).contains(&auth_err),
        "got {auth_err}"
    );
}

#[test]
fn classify_sync_error_and_terminal_conflict_helpers() {
    let auth_401: anyhow::Error = SyncClientError::from_status(
        reqwest::StatusCode::UNAUTHORIZED,
        "Health check failed (401 Unauthorized): bad token",
    )
    .into();
    let auth_403_wrapped: anyhow::Error = anyhow::Error::new(SyncClientError::from_status(
        reqwest::StatusCode::FORBIDDEN,
        "Pull sync changes failed (403 Forbidden): denied",
    ))
    .context("wrapped");
    let server_500: anyhow::Error = SyncClientError::from_status(
        reqwest::StatusCode::INTERNAL_SERVER_ERROR,
        "Pull sync changes failed (500 Internal Server Error)",
    )
    .into();
    let offline_err: anyhow::Error =
        SyncClientError::new(SyncErrorKind::Offline, None, "connection refused").into();
    let plain_msg_with_401 = anyhow::anyhow!("note mentions 401 unauthorized in body");

    assert_eq!(classify_sync_error(&auth_401), SyncErrorKind::Auth);
    assert_eq!(classify_sync_error(&auth_403_wrapped), SyncErrorKind::Auth);
    assert_eq!(classify_sync_error(&server_500), SyncErrorKind::Other);
    assert_eq!(classify_sync_error(&offline_err), SyncErrorKind::Offline);
    assert_eq!(
        classify_sync_error(&plain_msg_with_401),
        SyncErrorKind::Other
    );

    assert!(is_terminal_conflict_reason("unique_constraint_conflict"));
    assert!(is_terminal_conflict_reason(
        "foreign_key_constraint_conflict"
    ));
    assert!(!is_terminal_conflict_reason("stale_timestamp"));
}

#[test]
fn split_push_batches_respects_count_and_byte_limits() {
    let make_change = |id: &str, text_len: usize| SyncChange {
        table: localats_core::models::sync::SyncTable::Clients,
        id: id.to_string(),
        payload: {
            let mut m = serde_json::Map::new();
            m.insert(
                "notes".to_string(),
                serde_json::Value::String("x".repeat(text_len)),
            );
            m
        },
        updated_at: "2026-12-26T00:00:00Z".to_string(),
        deleted_at: None,
        sync_seq: 0,
        origin_device_id: None,
    };

    let many: Vec<SyncChange> = (0..250).map(|i| make_change(&i.to_string(), 10)).collect();
    let batches = split_push_batches(&many);
    assert_eq!(batches.len(), 3);
    assert_eq!(batches[0].len(), 100);
    assert_eq!(batches[1].len(), 100);
    assert_eq!(batches[2].len(), 50);

    let large: Vec<SyncChange> = (0..3)
        .map(|i| make_change(&i.to_string(), 10 * 1024 * 1024))
        .collect();
    let large_batches = split_push_batches(&large);
    assert_eq!(large_batches.len(), 2);
    assert_eq!(large_batches[0].len(), 2);
    assert_eq!(large_batches[1].len(), 1);
}

#[test]
fn remove_local_file_verified_rejects_modified_and_non_regular() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("doc.pdf");
    fs::write(&path, b"original").expect("write");
    let fp = capture_regular_file_fingerprint(&path).expect("fingerprint");

    // Modified length must fail.
    fs::write(&path, b"modified-longer").expect("rewrite");
    assert!(remove_local_file_verified(&path, fp).is_err());
    assert!(path.exists());

    // Matching fingerprint succeeds.
    let fp2 = capture_regular_file_fingerprint(&path).expect("fingerprint2");
    remove_local_file_verified(&path, fp2).expect("remove verified");
    assert!(!path.exists());

    #[cfg(unix)]
    {
        let target = dir.path().join("target.pdf");
        let link = dir.path().join("link.pdf");
        fs::write(&target, b"secret").expect("write target");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");
        assert!(capture_regular_file_fingerprint(&link).is_err());
    }
}

#[test]
fn sync_manager_shutdown_and_server_url_tracking() {
    let manager = SyncManager::new();
    assert!(!manager.is_shutting_down());
    manager.shutdown();
    assert!(manager.is_shutting_down());

    assert!(!manager.record_server_url_changed("https://a.example.com"));
    assert!(!manager.record_server_url_changed("https://a.example.com"));
    assert!(manager.record_server_url_changed("https://b.example.com"));
}

#[test]
fn should_run_tombstone_gc_respects_24h_window() {
    let base_rfc3339 = "2026-12-26T12:00:00Z";
    let base_secs = parse_sync_timestamp(base_rfc3339)
        .expect("valid timestamp")
        .timestamp();

    assert!(should_run_tombstone_gc(None, base_secs));
    assert!(should_run_tombstone_gc(Some(""), base_secs));
    assert!(should_run_tombstone_gc(Some("not-a-timestamp"), base_secs));

    // Less than 24h ago.
    assert!(!should_run_tombstone_gc(
        Some(base_rfc3339),
        base_secs + TOMBSTONE_GC_INTERVAL_SECS - 1
    ));

    // Exactly 24h ago and later.
    assert!(should_run_tombstone_gc(
        Some(base_rfc3339),
        base_secs + TOMBSTONE_GC_INTERVAL_SECS
    ));
    assert!(should_run_tombstone_gc(
        Some(base_rfc3339),
        base_secs + TOMBSTONE_GC_INTERVAL_SECS + 3600
    ));
}

#[test]
fn tombstone_gc_failure_cooldown_waits_one_hour() {
    let failed_at = 1_700_000_000i64;
    assert!(!is_in_tombstone_gc_failure_cooldown(None, failed_at));
    assert!(is_in_tombstone_gc_failure_cooldown(
        Some(failed_at),
        failed_at + 5
    ));
    assert!(is_in_tombstone_gc_failure_cooldown(
        Some(failed_at),
        failed_at + TOMBSTONE_GC_FAILURE_COOLDOWN_SECS - 1
    ));
    assert!(!is_in_tombstone_gc_failure_cooldown(
        Some(failed_at),
        failed_at + TOMBSTONE_GC_FAILURE_COOLDOWN_SECS
    ));
}

#[test]
fn detect_and_reset_cursor_persists_server_url_and_resets_pull_seq() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Database::open(dir.path().join("test.db")).expect("open db");

    // First observation records URL and preserves any existing cursor.
    db.set_last_pull_seq(42).expect("set initial seq");
    assert!(
        !detect_and_reset_cursor_on_server_url_change(&db, "https://a.example.com")
            .expect("first url")
    );
    assert_eq!(db.get_last_pull_seq().expect("seq"), 42);
    assert_eq!(
        db.get_setting(LAST_SERVER_URL_SETTING_KEY)
            .expect("setting"),
        Some("https://a.example.com".to_string())
    );

    // Same URL keeps cursor intact.
    assert!(
        !detect_and_reset_cursor_on_server_url_change(&db, "https://a.example.com")
            .expect("same url")
    );
    assert_eq!(db.get_last_pull_seq().expect("seq"), 42);

    // Changed URL immediately resets SQLite pull cursor to 0 and persists new URL.
    assert!(
        detect_and_reset_cursor_on_server_url_change(&db, "https://b.example.com")
            .expect("changed url")
    );
    assert_eq!(db.get_last_pull_seq().expect("seq reset"), 0);
    assert_eq!(
        db.get_setting(LAST_SERVER_URL_SETTING_KEY)
            .expect("setting updated"),
        Some("https://b.example.com".to_string())
    );

    // Simulated restart with new URL sees no change and stays at 0.
    assert!(
        !detect_and_reset_cursor_on_server_url_change(&db, "https://b.example.com")
            .expect("after restart")
    );
    assert_eq!(db.get_last_pull_seq().expect("seq stays 0"), 0);
}

#[test]
fn maybe_run_local_tombstone_gc_only_persists_timestamp_when_no_failures() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = Database::open(dir.path().join("gc.db")).expect("open db");
    let resume_dir = dir.path().join("resumes");
    let att_dir = dir.path().join("attachments");
    fs::create_dir_all(&resume_dir).expect("resume dir");
    fs::create_dir_all(&att_dir).expect("att dir");

    let report = db
        .gc_expired_tombstone_blobs(
            StorageAuditScope::Local,
            &resume_dir,
            &att_dir,
            TOMBSTONE_BLOB_RETENTION_DAYS,
            false,
        )
        .expect("gc report");
    assert!(should_persist_tombstone_gc_timestamp(0));
    assert!(!should_persist_tombstone_gc_timestamp(1));
    assert!(!should_persist_tombstone_gc_timestamp(5));
    assert_eq!(report.failed_count, 0);
    if should_persist_tombstone_gc_timestamp(report.failed_count) {
        db.set_setting(LAST_TOMBSTONE_GC_SETTING_KEY, &now_sync_timestamp())
            .expect("set timestamp");
    }
    assert!(db
        .get_setting(LAST_TOMBSTONE_GC_SETTING_KEY)
        .expect("get timestamp")
        .is_some());
}

#[test]
fn classify_upload_errors_keeps_db_sync_healthy_for_non_auth_non_offline_failures() {
    let make_status = |state: SyncConnectionState, last_error: Option<String>| SyncRuntimeStatus {
        state,
        last_synced_at: Some("2026-12-30T00:00:00Z".to_string()),
        last_error,
        pending_changes: 0,
        pending_uploads: 1,
        server_seq: 10,
        last_conflict_count: 0,
    };

    // No upload errors -> Synced, no last_error, backoff reset.
    let (state, error_kind, last_error) = classify_upload_errors(&[]);
    assert_eq!(state, SyncConnectionState::Synced);
    assert_eq!(error_kind, SyncErrorKind::Other);
    assert_eq!(last_error, None);
    assert_eq!(
        next_worker_backoff_state(&make_status(state, last_error), error_kind, 4),
        (0, false)
    );

    // File-specific upload error (missing file / SHA mismatch) ->
    // keeps Synced state (no backoff), preserves last_error for UI visibility.
    let file_errors = vec![UploadPhaseError {
        kind: SyncErrorKind::Other,
        message: "resume 'r-1': Local SHA-256 mismatch before upload: expected aaa, found bbb"
            .to_string(),
    }];
    let (state, error_kind, last_error) = classify_upload_errors(&file_errors);
    assert_eq!(state, SyncConnectionState::Synced);
    assert_eq!(error_kind, SyncErrorKind::Other);
    assert!(last_error
        .as_deref()
        .unwrap_or_default()
        .contains("SHA-256 mismatch"));
    assert_eq!(
        next_worker_backoff_state(&make_status(state, last_error), error_kind, 3),
        (0, false)
    );

    // Auth upload error -> Error state, increments consecutive_failures with auth_failure.
    let auth_errors = vec![
        UploadPhaseError {
            kind: SyncErrorKind::Auth,
            message: "resume 'r-2': Upload failed (401 Unauthorized): bad token".to_string(),
        },
        UploadPhaseError {
            kind: SyncErrorKind::Auth,
            message: "Aborted remaining pending uploads due to auth/network error".to_string(),
        },
    ];
    let (state, error_kind, last_error) = classify_upload_errors(&auth_errors);
    assert_eq!(state, SyncConnectionState::Error);
    assert_eq!(error_kind, SyncErrorKind::Auth);
    assert!(last_error
        .as_deref()
        .unwrap_or_default()
        .contains("401 Unauthorized"));
    assert_eq!(
        next_worker_backoff_state(&make_status(state, last_error), error_kind, 2),
        (3, true)
    );

    // Offline/network upload error -> Offline state, increments consecutive_failures without auth flag.
    let offline_errors = vec![
        UploadPhaseError {
            kind: SyncErrorKind::Offline,
            message: "attachment 'a-1': error sending request: connection refused".to_string(),
        },
        UploadPhaseError {
            kind: SyncErrorKind::Offline,
            message: "Aborted remaining pending uploads due to auth/network error".to_string(),
        },
    ];
    let (state, error_kind, last_error) = classify_upload_errors(&offline_errors);
    assert_eq!(state, SyncConnectionState::Offline);
    assert_eq!(error_kind, SyncErrorKind::Offline);
    assert!(last_error
        .as_deref()
        .unwrap_or_default()
        .contains("connection refused"));
    assert_eq!(
        next_worker_backoff_state(&make_status(state, last_error), error_kind, 1),
        (2, false)
    );
}
