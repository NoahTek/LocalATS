mod calendar;
mod candidates;
mod clients;
mod jobs;
mod resumes;
mod sync;
mod updater;

pub use calendar::*;
pub use candidates::*;
pub use clients::*;
pub use jobs::*;
pub use resumes::*;
pub use sync::*;
pub use updater::*;

use std::fs;
use std::path::{Path, PathBuf};

use localats_core::db::Database;
use localats_core::services::ats;
use localats_core::services::storage::{compute_file_sha256, FileKind, StorageItem};
use tauri::State;

use crate::sync::client::SyncClient;
use crate::sync::config::{DefaultStorageMode, SyncConfig};
use crate::sync::worker::{managed_download_path, resolve_local_file_record};

pub(crate) fn err_str(err: anyhow::Error) -> String {
    err.to_string()
}

pub(crate) async fn run_db<F, T>(db: State<'_, Database>, f: F) -> Result<T, String>
where
    F: FnOnce(&Database) -> Result<T, String> + Send + 'static,
    T: Send + 'static,
{
    let db = db.inner().clone();
    tauri::async_runtime::spawn_blocking(move || f(&db))
        .await
        .map_err(|e| e.to_string())?
}

/// Whether newly saved local files should be queued for background upload to the sync server.
pub(crate) fn should_queue_upload(config: &SyncConfig) -> bool {
    config.enabled && config.default_storage_mode != DefaultStorageMode::LocalOnly
}

/// Compute SHA-256 and mark a newly saved file `pending_upload` when sync policy requires it.
///
/// Returns `Ok(true)` if the file was queued for upload, `Ok(false)` otherwise.
pub(crate) fn queue_file_upload_if_needed(
    db: &Database,
    kind: FileKind,
    id: &str,
    file_path: &Path,
    config: &SyncConfig,
) -> Result<bool, String> {
    if !should_queue_upload(config) {
        return Ok(false);
    }
    let sha256 = compute_file_sha256(file_path).map_err(err_str)?;
    db.mark_file_pending_upload(kind, id, &sha256)
        .map_err(err_str)?;
    Ok(true)
}

/// Look up storage metadata for a single active resume or job attachment.
pub(crate) fn find_storage_item(
    db: &Database,
    kind: FileKind,
    id: &str,
) -> Result<Option<StorageItem>, String> {
    db.get_storage_item(kind, id).map_err(err_str)
}

/// Ensure a managed file exists locally inside `storage_dir` before opening it externally.
///
/// If the local file is missing and the database indicates a remote copy exists (`has_remote`),
/// downloads it on demand via `SyncClient::download_file`, verifies SHA-256 if stored, and
/// updates SQLite via `Database::mark_file_local_present`.
pub(crate) async fn ensure_local_file_for_open(
    db: &Database,
    kind: FileKind,
    id: &str,
    storage_dir: PathBuf,
    config: &SyncConfig,
    dest_override: Option<PathBuf>,
) -> Result<PathBuf, String> {
    let db_lookup = db.clone();
    let id_lookup = id.to_string();
    let storage_dir_lookup = storage_dir.clone();
    enum LocalFileCheck {
        Found(PathBuf),
        Missing {
            file_name: String,
            canonical_storage: PathBuf,
        },
    }
    let check = tauri::async_runtime::spawn_blocking(move || -> Result<LocalFileCheck, String> {
        let (file_name, local_path) =
            resolve_local_file_record(&db_lookup, kind, &id_lookup).map_err(err_str)?;

        let canonical_storage = storage_dir_lookup
            .canonicalize()
            .map_err(|e| format!("Failed to resolve managed storage directory: {e}"))?;

        match fs::symlink_metadata(&local_path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err("Refusing to open symlinked file".to_string());
                }
                if !meta.file_type().is_file() {
                    return Err("Refusing to open non-regular file".to_string());
                }
                let canonical_path = local_path
                    .canonicalize()
                    .map_err(|e| format!("Failed to resolve file path: {e}"))?;
                if !canonical_path.starts_with(&canonical_storage) {
                    return Err(
                        "Refusing to open file outside managed storage directory".to_string()
                    );
                }
                Ok(LocalFileCheck::Found(canonical_path))
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(LocalFileCheck::Missing {
                file_name,
                canonical_storage,
            }),
            Err(err) => Err(format!("Failed to inspect local file: {err}")),
        }
    })
    .await
    .map_err(|e| e.to_string())??;

    let (file_name, canonical_storage) = match check {
        LocalFileCheck::Found(canonical_path) => return Ok(canonical_path),
        LocalFileCheck::Missing {
            file_name,
            canonical_storage,
        } => (file_name, canonical_storage),
    };

    // Local file is missing; check whether a remote copy is available for on-demand download.
    let db_meta = db.clone();
    let id_meta = id.to_string();
    let meta =
        tauri::async_runtime::spawn_blocking(move || find_storage_item(&db_meta, kind, &id_meta))
            .await
            .map_err(|e| e.to_string())??;

    let Some(meta) = meta else {
        return Err(format!("{kind} '{id}' not found"));
    };

    if !meta.has_remote {
        return Err(format!(
            "Local file '{file_name}' is missing and no remote copy exists on the server"
        ));
    }

    if !config.enabled || config.server_url.trim().is_empty() {
        return Err("File is stored on the server and server is currently unreachable".to_string());
    }

    let client = SyncClient::from_config(config).map_err(|_| {
        "File is stored on the server and server is currently unreachable".to_string()
    })?;

    let using_override = dest_override.is_some();
    let dest_path = match dest_override {
        Some(p) => p,
        None => {
            let id_dl = id.to_string();
            let file_name_dl = file_name.clone();
            tauri::async_runtime::spawn_blocking(move || {
                managed_download_path(kind, &id_dl, &file_name_dl).map_err(err_str)
            })
            .await
            .map_err(|e| e.to_string())??
        }
    };

    let bytes_len = client
        .download_file(kind, id, &dest_path)
        .await
        .map_err(|err| {
            format!("File is stored on the server and server is currently unreachable ({err})")
        })?;

    let expected_sha = meta.sha256.clone();
    let db_mark = db.clone();
    let id_mark = id.to_string();
    let dest_for_verify = dest_path.clone();
    let canonical_dest =
        tauri::async_runtime::spawn_blocking(move || -> Result<PathBuf, String> {
            let actual_sha = compute_file_sha256(&dest_for_verify).map_err(err_str)?;
            if let Some(expected) = expected_sha
                .as_deref()
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
            {
                if actual_sha != expected {
                    let _ = fs::remove_file(&dest_for_verify);
                    return Err(format!(
                        "Downloaded file checksum mismatch: expected {expected}, got {actual_sha}"
                    ));
                }
            }
            let canonical_dest = dest_for_verify
                .canonicalize()
                .map_err(|e| format!("Failed to resolve downloaded file path: {e}"))?;
            if !using_override && !canonical_dest.starts_with(&canonical_storage) {
                let _ = fs::remove_file(&canonical_dest);
                return Err("Refusing to open file outside managed storage directory".to_string());
            }
            let path_str = dest_for_verify.to_string_lossy().into_owned();
            db_mark
                .mark_file_local_present(kind, &id_mark, &path_str, bytes_len as i64, &actual_sha)
                .map_err(err_str)?;
            Ok(canonical_dest)
        })
        .await
        .map_err(|e| e.to_string())??;

    Ok(canonical_dest)
}

/// Soft-delete a resume or job attachment DB record (cancelling any queued `pending_upload`
/// state) and leave the local blob on disk for 30-day tombstone GC.
pub(crate) fn delete_managed_file_and_cancel_upload(
    db: &Database,
    kind: FileKind,
    id: &str,
) -> Result<(), String> {
    match kind {
        FileKind::Resume => ats::delete_candidate_resume(db, id).map_err(String::from)?,
        FileKind::JobAttachment => ats::delete_job_attachment(db, id).map_err(String::from)?,
    }

    Ok(())
}

#[cfg(test)]
mod tests;
