use std::time::{SystemTime, UNIX_EPOCH};

use crate::sync::client::{SyncClientError, SyncErrorKind};
use crate::sync::config::{MAX_SYNC_INTERVAL_SECS, MIN_SYNC_INTERVAL_SECS};
use crate::sync::{SyncConnectionState, SyncRuntimeStatus};

pub(super) const AUTH_BACKOFF_MIN_SECS: u64 = 300;
pub(super) const MAX_BACKOFF_SECS: u64 = 3600;

#[derive(Debug, Clone)]
pub(super) struct UploadPhaseError {
    pub(super) kind: SyncErrorKind,
    pub(super) message: String,
}

pub(super) fn classify_sync_error(err: &anyhow::Error) -> SyncErrorKind {
    err.chain()
        .find_map(|cause| cause.downcast_ref::<SyncClientError>())
        .map(SyncClientError::kind)
        .unwrap_or(SyncErrorKind::Other)
}

/// Classify non-fatal upload-phase errors after push/pull DB sync succeeded.
///
/// Auth and offline/network upload errors escalate connection state so the worker
/// applies backoff instead of spinning against an unauthorized or unreachable server.
/// File-specific upload errors (e.g. missing file, SHA-256 mismatch) preserve
/// `last_error` visibility while keeping state `Synced` so a broken local file
/// cannot starve normal DB metadata sync via exponential backoff.
pub(super) fn classify_upload_errors(
    upload_errors: &[UploadPhaseError],
) -> (SyncConnectionState, SyncErrorKind, Option<String>) {
    if upload_errors.is_empty() {
        return (SyncConnectionState::Synced, SyncErrorKind::Other, None);
    }
    let last_error = Some(
        upload_errors
            .iter()
            .map(|e| e.message.as_str())
            .collect::<Vec<_>>()
            .join("; "),
    );
    let (state, kind) = if upload_errors.iter().any(|e| e.kind == SyncErrorKind::Auth) {
        (SyncConnectionState::Error, SyncErrorKind::Auth)
    } else if upload_errors
        .iter()
        .any(|e| e.kind == SyncErrorKind::Offline)
    {
        (SyncConnectionState::Offline, SyncErrorKind::Offline)
    } else {
        (SyncConnectionState::Synced, SyncErrorKind::Other)
    };
    (state, kind, last_error)
}

pub(super) fn next_worker_backoff_state(
    status: &SyncRuntimeStatus,
    error_kind: SyncErrorKind,
    consecutive_failures: u32,
) -> (u32, bool) {
    match status.state {
        SyncConnectionState::Synced => (0, false),
        SyncConnectionState::Error | SyncConnectionState::Offline => (
            consecutive_failures.saturating_add(1),
            error_kind == SyncErrorKind::Auth,
        ),
        SyncConnectionState::ConnectedSyncing => (consecutive_failures, false),
    }
}

pub(super) fn compute_retry_delay_secs(
    base_interval_secs: u64,
    consecutive_failures: u32,
    is_auth_failure: bool,
) -> u64 {
    let base = base_interval_secs.clamp(MIN_SYNC_INTERVAL_SECS, MAX_SYNC_INTERVAL_SECS);
    if consecutive_failures == 0 {
        return base;
    }

    let floor = if is_auth_failure {
        base.max(AUTH_BACKOFF_MIN_SECS)
    } else {
        base
    };
    let shift = consecutive_failures.saturating_sub(1).min(6);
    let raw = floor.saturating_mul(1u64 << shift).min(MAX_BACKOFF_SECS);

    // Add small pseudo-random jitter (up to +15%) without introducing a new RNG dependency.
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    let jitter_max = (raw / 7).max(1);
    let jitter = nanos % (jitter_max + 1);
    raw.saturating_add(jitter).min(MAX_BACKOFF_SECS)
}
