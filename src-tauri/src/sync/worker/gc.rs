use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use localats_core::db::{now_sync_timestamp, parse_sync_timestamp, Database};
use localats_core::services::job_attachments::get_job_description_storage_dir;
use localats_core::services::resume::get_resume_storage_dir;
use localats_core::services::storage::{StorageAuditScope, TOMBSTONE_BLOB_RETENTION_DAYS};

pub(super) const TOMBSTONE_GC_INTERVAL_SECS: i64 = 24 * 3600;
pub(super) const TOMBSTONE_GC_FAILURE_COOLDOWN_SECS: i64 = 3600;
pub(super) const LAST_TOMBSTONE_GC_SETTING_KEY: &str = "last_tombstone_gc_at";

pub(super) fn should_persist_tombstone_gc_timestamp(failed_count: usize) -> bool {
    failed_count == 0
}

pub(super) fn should_run_tombstone_gc(last_run_rfc3339: Option<&str>, now_unix_secs: i64) -> bool {
    let Some(raw) = last_run_rfc3339.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let Some(last) = parse_sync_timestamp(raw) else {
        return true;
    };
    now_unix_secs.saturating_sub(last.timestamp()) >= TOMBSTONE_GC_INTERVAL_SECS
}

pub(super) fn is_in_tombstone_gc_failure_cooldown(
    last_failure_unix_secs: Option<i64>,
    now_unix_secs: i64,
) -> bool {
    match last_failure_unix_secs {
        Some(failed_at) => {
            now_unix_secs.saturating_sub(failed_at) < TOMBSTONE_GC_FAILURE_COOLDOWN_SECS
        }
        None => false,
    }
}

pub(super) async fn maybe_run_local_tombstone_gc(
    db: &Database,
    last_failure_unix_secs: &mut Option<i64>,
) {
    let now_unix_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    if is_in_tombstone_gc_failure_cooldown(*last_failure_unix_secs, now_unix_secs) {
        return;
    }

    let db_for_check = db.clone();
    let last_run = match tauri::async_runtime::spawn_blocking(move || {
        db_for_check.get_setting(LAST_TOMBSTONE_GC_SETTING_KEY)
    })
    .await
    {
        Ok(Ok(val)) => val,
        Ok(Err(err)) => {
            *last_failure_unix_secs = Some(now_unix_secs);
            tracing::warn!(error = %err, "Failed to read tombstone GC timestamp");
            return;
        }
        Err(err) => {
            *last_failure_unix_secs = Some(now_unix_secs);
            tracing::error!(error = %err, "Tombstone GC check task failed");
            return;
        }
    };

    if !should_run_tombstone_gc(last_run.as_deref(), now_unix_secs) {
        return;
    }

    let db_for_gc = db.clone();
    let result = tauri::async_runtime::spawn_blocking(move || -> Result<_> {
        let resume_dir = get_resume_storage_dir()?;
        let att_dir = get_job_description_storage_dir()?;
        let report = db_for_gc.gc_expired_tombstone_blobs(
            StorageAuditScope::Local,
            &resume_dir,
            &att_dir,
            TOMBSTONE_BLOB_RETENTION_DAYS,
            false,
        )?;
        if should_persist_tombstone_gc_timestamp(report.failed_count) {
            db_for_gc.set_setting(LAST_TOMBSTONE_GC_SETTING_KEY, &now_sync_timestamp())?;
        }
        Ok(report)
    })
    .await;

    match result {
        Ok(Ok(report)) => {
            if report.failed_count > 0 {
                *last_failure_unix_secs = Some(now_unix_secs);
            } else {
                *last_failure_unix_secs = None;
            }
            if report.failed_count > 0 {
                tracing::warn!(
                    deleted = report.deleted_count,
                    failed = report.failed_count,
                    bytes_freed = report.bytes_freed,
                    "Tombstone blob GC finished with failures"
                );
            } else if report.deleted_count > 0 {
                tracing::info!(
                    deleted = report.deleted_count,
                    failed = report.failed_count,
                    bytes_freed = report.bytes_freed,
                    "Tombstone blob GC finished"
                );
            }
        }
        Ok(Err(err)) => {
            *last_failure_unix_secs = Some(now_unix_secs);
            tracing::warn!(error = %err, "Tombstone blob GC failed");
        }
        Err(err) => {
            *last_failure_unix_secs = Some(now_unix_secs);
            tracing::error!(error = %err, "Tombstone blob GC task failed");
        }
    }
}
