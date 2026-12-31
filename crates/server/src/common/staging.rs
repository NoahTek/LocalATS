use std::path::{Path, PathBuf};
use std::time::Duration;

use localats_core::db::Database;
use localats_core::services::storage::FileKind;

use super::error::ApiError;

pub(crate) const MAX_STAGING_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
pub(crate) const MAX_STAGING_TOTAL_FILES: usize = 1_000;
const MARK_SERVER_STORED_MAX_ATTEMPTS: usize = 3;
const MARK_SERVER_STORED_RETRY_DELAY: Duration = Duration::from_millis(20);

pub(crate) fn measure_staging_usage(dir: &Path) -> std::io::Result<(u64, usize)> {
    let mut total_bytes = 0u64;
    let mut total_files = 0usize;
    let mut stack = vec![dir.to_path_buf()];

    while let Some(current) = stack.pop() {
        let entries = match std::fs::read_dir(&current) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        for entry_res in entries {
            let entry = entry_res?;
            let path = entry.path();
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                total_bytes = total_bytes.saturating_add(meta.len());
                total_files = total_files.saturating_add(1);
            }
        }
    }

    Ok((total_bytes, total_files))
}

pub(crate) fn check_staging_quota_with_limits(
    dir: &Path,
    max_bytes: u64,
    max_files: usize,
    strict_at_limit: bool,
) -> Result<(u64, usize), ApiError> {
    let (total_bytes, total_files) = measure_staging_usage(dir)
        .map_err(|e| ApiError::internal(format!("Failed to measure staging disk usage: {e}")))?;
    let bytes_exceeded = if strict_at_limit {
        total_bytes >= max_bytes
    } else {
        total_bytes > max_bytes
    };
    let files_exceeded = if strict_at_limit {
        total_files >= max_files
    } else {
        total_files > max_files
    };
    if bytes_exceeded || files_exceeded {
        return Err(ApiError::insufficient_storage(
            "Staging storage quota exceeded. Please commit or wait for pending uploads to expire and retry.",
        ));
    }
    Ok((total_bytes, total_files))
}

pub(crate) async fn ensure_dir_staging_quota<F>(
    dir_fn: F,
    strict_at_limit: bool,
) -> Result<(u64, usize), ApiError>
where
    F: FnOnce() -> anyhow::Result<PathBuf> + Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let dir = dir_fn().map_err(|e| ApiError::internal(e.to_string()))?;
        check_staging_quota_with_limits(
            &dir,
            MAX_STAGING_TOTAL_BYTES,
            MAX_STAGING_TOTAL_FILES,
            strict_at_limit,
        )
    })
    .await
    .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))?
}

pub(crate) fn mark_file_server_stored_with_retry(
    db: &Database,
    kind: FileKind,
    id: &str,
    sha256: &str,
    verified_at: &str,
) -> anyhow::Result<()> {
    let mut last_err = None;
    for attempt in 0..MARK_SERVER_STORED_MAX_ATTEMPTS {
        match db.mark_file_server_stored(kind, id, sha256, verified_at) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let is_not_found = err.to_string().to_ascii_lowercase().contains("not found");
                last_err = Some(err);
                if is_not_found || attempt + 1 >= MARK_SERVER_STORED_MAX_ATTEMPTS {
                    break;
                }
                std::thread::sleep(MARK_SERVER_STORED_RETRY_DELAY * (attempt as u32 + 1));
            }
        }
    }
    Err(last_err.expect("loop executed at least once"))
}
