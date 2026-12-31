use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::Context;
use localats_core::db::Database;
use localats_core::services::job_attachments::get_job_description_storage_dir;
use localats_core::services::resume::get_resume_storage_dir;
use localats_core::services::storage::{compute_file_sha256, FileKind, StorageItem};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::sync::client::SyncClient;
use crate::sync::worker::{
    managed_download_path, remove_local_file_if_exists, resolve_local_file_record, SyncManager,
};

use super::super::{err_str, run_db};
use super::{build_sync_client_from_config, normalize_expected_sha};

/// Reference to a single managed file (resume or job attachment) for bulk actions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkFileRef {
    pub kind: FileKind,
    pub id: String,
}

/// Entry skipped during a bulk file action (already in desired state or not eligible).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkSkip {
    pub kind: FileKind,
    pub id: String,
    pub reason: String,
}

/// Entry that failed during a bulk file action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkError {
    pub kind: FileKind,
    pub id: String,
    pub error: String,
}

/// Per-item summary returned by bulk storage commands.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkFileResult {
    pub succeeded: Vec<String>,
    pub skipped: Vec<BulkSkip>,
    pub failed: Vec<BulkError>,
}

impl BulkFileResult {
    fn skip(&mut self, file_ref: &BulkFileRef, reason: impl Into<String>) {
        self.skipped.push(BulkSkip {
            kind: file_ref.kind,
            id: file_ref.id.clone(),
            reason: reason.into(),
        });
    }

    fn fail(&mut self, file_ref: &BulkFileRef, error: impl Into<String>) {
        self.failed.push(BulkError {
            kind: file_ref.kind,
            id: file_ref.id.clone(),
            error: error.into(),
        });
    }
}

type DestOverrideFn = dyn Fn(FileKind, &str, &str) -> anyhow::Result<PathBuf> + Send + Sync;

fn index_storage_items(db: &Database) -> Result<HashMap<(FileKind, String), StorageItem>, String> {
    let items = db.list_storage_items(None, None).map_err(err_str)?;
    Ok(items
        .into_iter()
        .map(|item| ((item.kind, item.id.clone()), item))
        .collect())
}

fn check_regular_file_before_hash(path: &Path) -> anyhow::Result<bool> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(false),
        Err(err) => {
            return Err(err).with_context(|| format!("Failed to inspect local file {:?}", path));
        }
    };
    if meta.file_type().is_symlink() {
        anyhow::bail!("Refusing to hash symlinked local file {:?}", path);
    }
    if !meta.file_type().is_file() {
        anyhow::bail!("Refusing to hash non-regular local file {:?}", path);
    }
    Ok(true)
}

/// Core implementation for `bulk_backup_files`, testable with any `SyncClient`.
pub(crate) async fn run_bulk_backup(
    db: &Database,
    client: &SyncClient,
    items: &[BulkFileRef],
) -> Result<BulkFileResult, String> {
    let db_idx = db.clone();
    let index = tauri::async_runtime::spawn_blocking(move || index_storage_items(&db_idx))
        .await
        .map_err(|e| e.to_string())??;

    let mut result = BulkFileResult::default();
    for file_ref in items {
        let key = (file_ref.kind, file_ref.id.clone());
        let Some(meta) = index.get(&key) else {
            result.fail(
                file_ref,
                format!("{} '{}' not found", file_ref.kind, file_ref.id),
            );
            continue;
        };

        if meta.has_remote {
            result.skip(file_ref, "Already backed up on server");
            continue;
        }
        if !meta.has_local {
            result.skip(file_ref, "No local copy available to upload");
            continue;
        }

        let db_path = db.clone();
        let kind = file_ref.kind;
        let id = file_ref.id.clone();
        let prep =
            tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<(PathBuf, String)> {
                let (_, path) = resolve_local_file_record(&db_path, kind, &id)?;
                if !check_regular_file_before_hash(&path)? {
                    anyhow::bail!("Local file not found at {:?}", path);
                }
                let sha = compute_file_sha256(&path)?;
                db_path.mark_file_pending_upload(kind, &id, &sha)?;
                Ok((path, sha))
            })
            .await
            .map_err(|e| e.to_string())?;

        let (file_path, local_sha) = match prep {
            Ok(pair) => pair,
            Err(err) => {
                result.fail(file_ref, err.to_string());
                continue;
            }
        };

        let uploaded = match client
            .upload_file(file_ref.kind, &file_ref.id, &file_path, &local_sha)
            .await
        {
            Ok(resp) => resp,
            Err(err) => {
                result.fail(file_ref, err.to_string());
                continue;
            }
        };

        let db_mark = db.clone();
        let id_mark = file_ref.id.clone();
        let sha_mark = uploaded.sha256;
        let verified_at = uploaded.verified_at;
        let mark_res = tauri::async_runtime::spawn_blocking(move || {
            db_mark.mark_file_uploaded(kind, &id_mark, &sha_mark, &verified_at)
        })
        .await
        .map_err(|e| e.to_string())?;

        match mark_res {
            Ok(()) => result.succeeded.push(file_ref.id.clone()),
            Err(err) => result.fail(file_ref, err.to_string()),
        }
    }

    Ok(result)
}

#[tauri::command]
pub async fn bulk_backup_files(
    db: State<'_, Database>,
    manager: State<'_, SyncManager>,
    items: Vec<BulkFileRef>,
) -> Result<BulkFileResult, String> {
    let _guard = manager.cycle_lock().lock().await;
    let client = build_sync_client_from_config().await?;
    run_bulk_backup(db.inner(), &client, &items).await
}

/// Core implementation for `bulk_download_files`, testable with any `SyncClient`.
pub(crate) async fn run_bulk_download(
    db: &Database,
    client: &SyncClient,
    items: &[BulkFileRef],
    dest_override_fn: Option<&DestOverrideFn>,
) -> Result<BulkFileResult, String> {
    let db_idx = db.clone();
    let index = tauri::async_runtime::spawn_blocking(move || index_storage_items(&db_idx))
        .await
        .map_err(|e| e.to_string())??;

    let mut result = BulkFileResult::default();
    for file_ref in items {
        let key = (file_ref.kind, file_ref.id.clone());
        let Some(meta) = index.get(&key) else {
            result.fail(
                file_ref,
                format!("{} '{}' not found", file_ref.kind, file_ref.id),
            );
            continue;
        };

        if !meta.has_remote {
            result.skip(file_ref, "No remote copy available to download");
            continue;
        }

        if meta.has_local {
            let db_chk = db.clone();
            let kind = file_ref.kind;
            let id = file_ref.id.clone();
            let exists = tauri::async_runtime::spawn_blocking(move || {
                resolve_local_file_record(&db_chk, kind, &id)
                    .map(|(_, p)| p.exists())
                    .unwrap_or(false)
            })
            .await
            .unwrap_or(false);
            if exists {
                result.skip(file_ref, "Local copy already exists");
                continue;
            }
        }

        let dest = match dest_override_fn {
            Some(f) => f(file_ref.kind, &file_ref.id, &meta.file_name),
            None => {
                let kind = file_ref.kind;
                let id = file_ref.id.clone();
                let name = meta.file_name.clone();
                tauri::async_runtime::spawn_blocking(move || {
                    managed_download_path(kind, &id, &name)
                })
                .await
                .map_err(|e| e.to_string())?
            }
        };
        let dest_path = match dest {
            Ok(p) => p,
            Err(err) => {
                result.fail(file_ref, err.to_string());
                continue;
            }
        };

        let bytes_len = match client
            .download_file(file_ref.kind, &file_ref.id, &dest_path)
            .await
        {
            Ok(n) => n,
            Err(err) => {
                result.fail(file_ref, err.to_string());
                continue;
            }
        };

        let expected_sha = normalize_expected_sha(meta.sha256.as_deref());
        let db_mark = db.clone();
        let kind = file_ref.kind;
        let id = file_ref.id.clone();
        let dest_for_hash = dest_path.clone();
        let mark_res = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<()> {
            let actual_sha = compute_file_sha256(&dest_for_hash)?;
            if let Some(expected) = expected_sha {
                if actual_sha != expected {
                    let _ = fs::remove_file(&dest_for_hash);
                    anyhow::bail!(
                        "SHA-256 mismatch after download: expected {expected}, got {actual_sha}"
                    );
                }
            }
            let path_str = dest_for_hash.to_string_lossy().into_owned();
            db_mark.mark_file_local_present(kind, &id, &path_str, bytes_len as i64, &actual_sha)
        })
        .await
        .map_err(|e| e.to_string())?;

        match mark_res {
            Ok(()) => result.succeeded.push(file_ref.id.clone()),
            Err(err) => result.fail(file_ref, err.to_string()),
        }
    }

    Ok(result)
}

#[tauri::command]
pub async fn bulk_download_files(
    db: State<'_, Database>,
    manager: State<'_, SyncManager>,
    items: Vec<BulkFileRef>,
) -> Result<BulkFileResult, String> {
    let _guard = manager.cycle_lock().lock().await;
    let client = build_sync_client_from_config().await?;
    run_bulk_download(db.inner(), &client, &items, None).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileFingerprint {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

impl FileFingerprint {
    fn from_metadata(meta: &fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            len: meta.len(),
            modified: meta.modified().ok(),
            #[cfg(unix)]
            dev: meta.dev(),
            #[cfg(unix)]
            ino: meta.ino(),
        }
    }
}

fn validate_managed_file_for_removal(
    local_path: &Path,
    storage_dir: &Path,
) -> Result<Option<(PathBuf, FileFingerprint)>, String> {
    let meta = match fs::symlink_metadata(local_path) {
        Ok(m) => m,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(format!("Failed to inspect local file: {err}")),
    };
    if meta.file_type().is_symlink() {
        return Err("Refusing to delete symlinked file".to_string());
    }
    if !meta.file_type().is_file() {
        return Err("Refusing to delete non-regular file".to_string());
    }

    let canonical_storage = storage_dir
        .canonicalize()
        .map_err(|e| format!("Failed to resolve managed storage directory: {e}"))?;
    let canonical_path = local_path
        .canonicalize()
        .map_err(|e| format!("Failed to resolve file path: {e}"))?;
    if !canonical_path.starts_with(&canonical_storage) {
        return Err("Refusing to delete file outside managed storage directory".to_string());
    }

    Ok(Some((
        canonical_path,
        FileFingerprint::from_metadata(&meta),
    )))
}

fn remove_verified_managed_file(
    canonical_path: &Path,
    expected: FileFingerprint,
) -> anyhow::Result<()> {
    let meta = match fs::symlink_metadata(canonical_path) {
        Ok(m) => m,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(err)
                .with_context(|| format!("Failed to stat local file {:?}", canonical_path));
        }
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        anyhow::bail!(
            "Refusing to delete non-regular file (symlink/directory) at {:?}",
            canonical_path
        );
    }
    if FileFingerprint::from_metadata(&meta) != expected {
        anyhow::bail!(
            "Refusing to delete local file {:?}: file changed on disk since validation",
            canonical_path
        );
    }
    remove_local_file_if_exists(canonical_path)
}

/// Core implementation for `bulk_remove_local_files`, enforcing containment checks
/// inside managed storage and the last-copy guard via `Database::mark_file_local_removed`
/// before deleting the file on disk.
pub(crate) fn run_bulk_remove_local(
    db: &Database,
    items: &[BulkFileRef],
) -> Result<BulkFileResult, String> {
    let resume_dir = get_resume_storage_dir().map_err(err_str)?;
    let att_dir = get_job_description_storage_dir().map_err(err_str)?;
    run_bulk_remove_local_in_dirs(db, items, &resume_dir, &att_dir)
}

pub(crate) fn run_bulk_remove_local_in_dirs(
    db: &Database,
    items: &[BulkFileRef],
    resume_dir: &Path,
    att_dir: &Path,
) -> Result<BulkFileResult, String> {
    let index = index_storage_items(db)?;
    let mut result = BulkFileResult::default();

    for file_ref in items {
        let key = (file_ref.kind, file_ref.id.clone());
        let Some(meta) = index.get(&key) else {
            result.fail(
                file_ref,
                format!("{} '{}' not found", file_ref.kind, file_ref.id),
            );
            continue;
        };

        if !meta.has_local {
            result.skip(file_ref, "Local copy already removed");
            continue;
        }

        let (_, local_path) = match resolve_local_file_record(db, file_ref.kind, &file_ref.id) {
            Ok(rec) => rec,
            Err(err) => {
                result.fail(file_ref, err.to_string());
                continue;
            }
        };

        let storage_dir = match file_ref.kind {
            FileKind::Resume => resume_dir,
            FileKind::JobAttachment => att_dir,
        };

        let verified_target = match validate_managed_file_for_removal(&local_path, storage_dir) {
            Ok(target) => target,
            Err(err) => {
                result.fail(file_ref, err);
                continue;
            }
        };

        // Enforce last-copy guard in SQLite BEFORE removing the disk file.
        if let Err(err) = db.mark_file_local_removed(file_ref.kind, &file_ref.id) {
            result.fail(file_ref, err.to_string());
            continue;
        }

        if let Some((canonical_path, fingerprint)) = verified_target {
            if let Err(err) = remove_verified_managed_file(&canonical_path, fingerprint) {
                result.fail(
                    file_ref,
                    format!(
                        "Database record marked local copy removed, but deleting {:?} failed ({err}). Run a storage audit to reconcile.",
                        canonical_path
                    ),
                );
                continue;
            }
        }

        result.succeeded.push(file_ref.id.clone());
    }

    Ok(result)
}

#[tauri::command]
pub async fn bulk_remove_local_files(
    db: State<'_, Database>,
    manager: State<'_, SyncManager>,
    items: Vec<BulkFileRef>,
) -> Result<BulkFileResult, String> {
    let _guard = manager.cycle_lock().lock().await;
    run_db(db, move |db| run_bulk_remove_local(db, &items)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_managed_file_for_removal_rejects_outside_and_non_regular() {
        let managed = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();

        let outside_file = outside.path().join("outside.pdf");
        fs::write(&outside_file, b"outside").unwrap();
        let err = validate_managed_file_for_removal(&outside_file, managed.path())
            .expect_err("file outside managed storage must be rejected");
        assert!(err.contains("outside managed storage"));

        let subdir = managed.path().join("subdir");
        fs::create_dir(&subdir).unwrap();
        let err = validate_managed_file_for_removal(&subdir, managed.path())
            .expect_err("directory must be rejected");
        assert!(err.contains("non-regular"));

        #[cfg(unix)]
        {
            let target = managed.path().join("real.pdf");
            fs::write(&target, b"real").unwrap();
            let link = managed.path().join("link.pdf");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            let err = validate_managed_file_for_removal(&link, managed.path())
                .expect_err("symlink must be rejected");
            assert!(err.contains("symlink"));
        }

        let valid = managed.path().join("ok.pdf");
        fs::write(&valid, b"ok").unwrap();
        let (canonical, fp) = validate_managed_file_for_removal(&valid, managed.path())
            .expect("valid file")
            .expect("file exists");
        fs::write(&valid, b"modified content").unwrap();
        assert!(
            remove_verified_managed_file(&canonical, fp).is_err(),
            "modified file must not be removed"
        );
        assert!(valid.exists());

        let (_, fp2) = validate_managed_file_for_removal(&valid, managed.path())
            .expect("valid file")
            .expect("file exists");
        remove_verified_managed_file(&canonical, fp2).expect("matching fingerprint removes file");
        assert!(!valid.exists());
    }

    #[test]
    fn check_regular_file_before_hash_rejects_symlinks_and_directories() {
        let dir = tempfile::tempdir().unwrap();

        let missing = dir.path().join("missing.pdf");
        assert!(!check_regular_file_before_hash(&missing).expect("missing returns Ok(false)"));

        let subdir = dir.path().join("subdir");
        fs::create_dir(&subdir).unwrap();
        let err = check_regular_file_before_hash(&subdir).expect_err("directory must be rejected");
        assert!(err.to_string().contains("non-regular"));

        let regular = dir.path().join("resume.pdf");
        fs::write(&regular, b"content").unwrap();
        assert!(check_regular_file_before_hash(&regular).expect("regular file returns Ok(true)"));

        #[cfg(unix)]
        {
            let link = dir.path().join("link.pdf");
            std::os::unix::fs::symlink(&regular, &link).unwrap();
            let err = check_regular_file_before_hash(&link).expect_err("symlink must be rejected");
            assert!(err.to_string().contains("symlink"));
        }
    }
}

/// Core implementation for `bulk_remove_remote_files`, enforcing the last-copy guard
/// both locally and via the server's `DELETE /api/storage/files/{kind}/{id}` endpoint.
pub(crate) async fn run_bulk_remove_remote(
    db: &Database,
    client: &SyncClient,
    items: &[BulkFileRef],
) -> Result<BulkFileResult, String> {
    let db_idx = db.clone();
    let index = tauri::async_runtime::spawn_blocking(move || index_storage_items(&db_idx))
        .await
        .map_err(|e| e.to_string())??;

    let mut result = BulkFileResult::default();
    for file_ref in items {
        let key = (file_ref.kind, file_ref.id.clone());
        let Some(meta) = index.get(&key) else {
            result.fail(
                file_ref,
                format!("{} '{}' not found", file_ref.kind, file_ref.id),
            );
            continue;
        };

        if !meta.has_remote {
            result.skip(file_ref, "No remote copy exists");
            continue;
        }

        if !meta.has_local {
            result.fail(
                file_ref,
                format!(
                    "Cannot remove remote copy of {} '{}': no local copy exists",
                    file_ref.kind, file_ref.id
                ),
            );
            continue;
        }

        let db_sha = db.clone();
        let kind = file_ref.kind;
        let id = file_ref.id.clone();
        let local_sha =
            tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<Option<String>> {
                let (_, path) = resolve_local_file_record(&db_sha, kind, &id)?;
                if !check_regular_file_before_hash(&path)? {
                    return Ok(None);
                }
                Ok(Some(compute_file_sha256(&path)?))
            })
            .await
            .map_err(|e| e.to_string())?;

        let local_sha = match local_sha {
            Ok(Some(sha)) => sha,
            Ok(None) => {
                result.fail(
                    file_ref,
                    format!(
                        "Cannot remove remote copy of {} '{}': local file is missing on disk",
                        file_ref.kind, file_ref.id
                    ),
                );
                continue;
            }
            Err(err) => {
                result.fail(file_ref, err.to_string());
                continue;
            }
        };

        if let Err(err) = client
            .delete_remote_file(file_ref.kind, &file_ref.id, Some(local_sha.as_str()), false)
            .await
        {
            result.fail(file_ref, err.to_string());
            continue;
        }

        let db_mark = db.clone();
        let kind = file_ref.kind;
        let id = file_ref.id.clone();
        let mark_res = tauri::async_runtime::spawn_blocking(move || {
            db_mark.mark_file_remote_removed(kind, &id)
        })
        .await
        .map_err(|e| e.to_string())?;

        match mark_res {
            Ok(()) => result.succeeded.push(file_ref.id.clone()),
            Err(err) => result.fail(file_ref, err.to_string()),
        }
    }

    Ok(result)
}

#[tauri::command]
pub async fn bulk_remove_remote_files(
    db: State<'_, Database>,
    manager: State<'_, SyncManager>,
    items: Vec<BulkFileRef>,
) -> Result<BulkFileResult, String> {
    let _guard = manager.cycle_lock().lock().await;
    let client = build_sync_client_from_config().await?;
    run_bulk_remove_remote(db.inner(), &client, &items).await
}
