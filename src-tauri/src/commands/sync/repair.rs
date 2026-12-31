use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use localats_core::db::Database;
use localats_core::services::job_attachments::get_job_description_storage_dir;
use localats_core::services::resume::get_resume_storage_dir;
use localats_core::services::storage::{
    compute_file_sha256, resolve_stored_blob_path, storage_blob_path, validate_file_id, FileKind,
    OrphanFileTarget, StorageAuditScope, StorageAuditStatus, StorageRepairEntry,
    StorageRepairOutcome, StorageRepairReport,
};
use tauri::State;

use crate::sync::client::SyncClient;
use crate::sync::worker::{resolve_local_file_record, SyncManager};

use super::super::err_str;
use super::{build_sync_client_from_config, normalize_expected_sha};

fn push_repair_entry(report: &mut StorageRepairReport, entry: StorageRepairEntry) {
    match entry.outcome {
        StorageRepairOutcome::Repaired => report.repaired.push(entry),
        StorageRepairOutcome::Skipped => report.skipped.push(entry),
        StorageRepairOutcome::Unrepairable => report.unrepairable.push(entry),
        StorageRepairOutcome::Failed => report.failed.push(entry),
    }
}

fn repair_temp_path(dir: &Path, id: &str) -> Result<PathBuf, String> {
    let valid_id = validate_file_id(id).map_err(err_str)?;
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Ok(dir.join(format!(
        ".repair_{valid_id}_{}_{nanos}.tmp",
        std::process::id()
    )))
}

fn verify_file_size_and_sha(
    path: &Path,
    actual_size: i64,
    expected_size: i64,
    expected_sha: Option<&str>,
    label: &str,
    hash_error_outcome: StorageRepairOutcome,
) -> Result<String, (StorageRepairOutcome, String)> {
    if expected_size > 0 && actual_size != expected_size {
        return Err((
            StorageRepairOutcome::Unrepairable,
            format!(
                "{label} size mismatch: expected {expected_size} bytes, got {actual_size} bytes"
            ),
        ));
    }
    let actual_sha = compute_file_sha256(path).map_err(|e| {
        (
            hash_error_outcome,
            format!("Failed to hash {label} {:?}: {e}", path),
        )
    })?;
    if let Some(exp) = expected_sha {
        if actual_sha != exp {
            return Err((
                StorageRepairOutcome::Unrepairable,
                format!("{label} SHA-256 mismatch: expected {exp}, got {actual_sha}"),
            ));
        }
    }
    Ok(actual_sha)
}

async fn repair_local_storage(
    db: &Database,
    client: &SyncClient,
    resume_dir: &Path,
    att_dir: &Path,
    delete_orphans: bool,
    report: &mut StorageRepairReport,
) -> Result<(), String> {
    let db_audit = db.clone();
    let rdir = resume_dir.to_path_buf();
    let adir = att_dir.to_path_buf();
    let local_audit = tauri::async_runtime::spawn_blocking(move || {
        db_audit
            .audit_storage(StorageAuditScope::Local, &rdir, &adir)
            .map_err(err_str)
    })
    .await
    .map_err(|e| e.to_string())??;

    for entry in local_audit.entries {
        if entry.status == StorageAuditStatus::Present {
            continue;
        }
        let valid_id = match validate_file_id(&entry.id) {
            Ok(id) => id.to_string(),
            Err(err) => {
                report.unrepairable.push(StorageRepairEntry {
                    kind: entry.kind,
                    id: Some(entry.id),
                    file_name: entry.file_name,
                    scope: StorageAuditScope::Local,
                    action: "download_from_server".to_string(),
                    reason: Some(format!("Invalid file id: {err}")),
                    outcome: StorageRepairOutcome::Unrepairable,
                    error: None,
                });
                continue;
            }
        };
        let target_dir = match entry.kind {
            FileKind::Resume => resume_dir,
            FileKind::JobAttachment => att_dir,
        };
        let target_path = storage_blob_path(target_dir, entry.kind, &valid_id, &entry.file_name);
        let tmp_path = match repair_temp_path(target_dir, &valid_id) {
            Ok(path) => path,
            Err(err) => {
                report.unrepairable.push(StorageRepairEntry {
                    kind: entry.kind,
                    id: Some(valid_id),
                    file_name: entry.file_name,
                    scope: StorageAuditScope::Local,
                    action: "download_from_server".to_string(),
                    reason: Some(err),
                    outcome: StorageRepairOutcome::Unrepairable,
                    error: None,
                });
                continue;
            }
        };

        let dl_size = match client.download_file(entry.kind, &entry.id, &tmp_path).await {
            Ok(n) => n as i64,
            Err(err) => {
                let _ = fs::remove_file(&tmp_path);
                report.unrepairable.push(StorageRepairEntry {
                    kind: entry.kind,
                    id: Some(entry.id),
                    file_name: entry.file_name,
                    scope: StorageAuditScope::Local,
                    action: "download_from_server".to_string(),
                    reason: Some(format!("Failed to download from server: {err}")),
                    outcome: StorageRepairOutcome::Unrepairable,
                    error: None,
                });
                continue;
            }
        };

        let expected_size = entry.expected_size;
        let expected_sha = normalize_expected_sha(entry.expected_sha256.as_deref());
        let db_mark = db.clone();
        let kind = entry.kind;
        let id = entry.id.clone();
        let file_name = entry.file_name.clone();
        let tmp_for_verify = tmp_path.clone();
        let target_for_rename = target_path.clone();

        let verify_and_install = tauri::async_runtime::spawn_blocking(
            move || -> Result<(), (StorageRepairOutcome, String)> {
                let actual_sha = match verify_file_size_and_sha(
                    &tmp_for_verify,
                    dl_size,
                    expected_size,
                    expected_sha.as_deref(),
                    "Downloaded file",
                    StorageRepairOutcome::Failed,
                ) {
                    Ok(sha) => sha,
                    Err(err) => {
                        let _ = fs::remove_file(&tmp_for_verify);
                        return Err(err);
                    }
                };

                if let Some(parent) = target_for_rename.parent() {
                    if let Err(e) = fs::create_dir_all(parent) {
                        let _ = fs::remove_file(&tmp_for_verify);
                        return Err((
                            StorageRepairOutcome::Failed,
                            format!("Failed to create target directory {:?}: {e}", parent),
                        ));
                    }
                }
                if let Err(e) = fs::rename(&tmp_for_verify, &target_for_rename) {
                    let _ = fs::remove_file(&tmp_for_verify);
                    return Err((
                        StorageRepairOutcome::Failed,
                        format!(
                            "Failed to move repaired file into {:?}: {e}",
                            target_for_rename
                        ),
                    ));
                }

                let path_str = target_for_rename.to_string_lossy().into_owned();
                db_mark
                    .mark_file_local_present(kind, &id, &path_str, dl_size, &actual_sha)
                    .map_err(|e| {
                        (
                            StorageRepairOutcome::Failed,
                            format!("Failed to update database record: {e}"),
                        )
                    })?;
                Ok(())
            },
        )
        .await
        .map_err(|e| e.to_string())?;

        match verify_and_install {
            Ok(()) => report.repaired.push(StorageRepairEntry {
                kind,
                id: Some(entry.id),
                file_name,
                scope: StorageAuditScope::Local,
                action: "download_from_server".to_string(),
                reason: None,
                outcome: StorageRepairOutcome::Repaired,
                error: None,
            }),
            Err((outcome, msg)) => {
                let (reason, error) = match outcome {
                    StorageRepairOutcome::Unrepairable => (Some(msg), None),
                    _ => (None, Some(msg)),
                };
                push_repair_entry(
                    report,
                    StorageRepairEntry {
                        kind,
                        id: Some(entry.id),
                        file_name,
                        scope: StorageAuditScope::Local,
                        action: "download_from_server".to_string(),
                        reason,
                        outcome,
                        error,
                    },
                );
            }
        }
    }

    if !local_audit.orphaned_files.is_empty() {
        if delete_orphans {
            let targets: Vec<OrphanFileTarget> = local_audit
                .orphaned_files
                .into_iter()
                .map(|o| OrphanFileTarget {
                    kind: o.kind,
                    file_name: o.file_name,
                })
                .collect();
            let db_clean = db.clone();
            let rdir = resume_dir.to_path_buf();
            let adir = att_dir.to_path_buf();
            let cleanup = tauri::async_runtime::spawn_blocking(move || {
                db_clean
                    .delete_orphaned_storage_files(
                        StorageAuditScope::Local,
                        &rdir,
                        &adir,
                        &targets,
                        false,
                    )
                    .map_err(err_str)
            })
            .await
            .map_err(|e| e.to_string())??;
            for entry in cleanup.entries {
                push_repair_entry(report, entry);
            }
        } else {
            for orphan in local_audit.orphaned_files {
                report.skipped.push(StorageRepairEntry {
                    kind: orphan.kind,
                    id: None,
                    file_name: orphan.file_name,
                    scope: StorageAuditScope::Local,
                    action: "delete_orphan".to_string(),
                    reason: Some("Orphan deletion not selected".to_string()),
                    outcome: StorageRepairOutcome::Skipped,
                    error: None,
                });
            }
        }
    }

    Ok(())
}

fn inspect_regular_local_file(path: &Path) -> Result<fs::Metadata, (StorageRepairOutcome, String)> {
    let meta = fs::symlink_metadata(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            (
                StorageRepairOutcome::Unrepairable,
                format!("Local copy not found at {:?}", path),
            )
        } else {
            (
                StorageRepairOutcome::Unrepairable,
                format!("Failed to stat local copy {:?}: {e}", path),
            )
        }
    })?;
    if meta.file_type().is_symlink() {
        return Err((
            StorageRepairOutcome::Unrepairable,
            format!("Refusing to read symlinked local copy at {:?}", path),
        ));
    }
    if !meta.file_type().is_file() {
        return Err((
            StorageRepairOutcome::Unrepairable,
            format!("Refusing to read non-regular local copy at {:?}", path),
        ));
    }
    Ok(meta)
}

async fn repair_server_storage(
    db: &Database,
    client: &SyncClient,
    resume_dir: &Path,
    att_dir: &Path,
    delete_orphans: bool,
    fail_soft: bool,
    report: &mut StorageRepairReport,
) -> Result<(), String> {
    let server_audit = match client.audit_remote_storage().await {
        Ok(audit) => audit,
        Err(e) if fail_soft => {
            report.failed.push(StorageRepairEntry {
                kind: FileKind::Resume,
                id: None,
                file_name: "(server audit)".to_string(),
                scope: StorageAuditScope::Server,
                action: "audit_server".to_string(),
                reason: Some(
                    "Remote server audit failed (ensure localats-server is rebuilt/restarted)"
                        .to_string(),
                ),
                outcome: StorageRepairOutcome::Failed,
                error: Some(err_str(e)),
            });
            return Ok(());
        }
        Err(e) => return Err(err_str(e)),
    };

    for entry in server_audit.entries {
        if entry.status == StorageAuditStatus::Present {
            continue;
        }
        let valid_id = match validate_file_id(&entry.id) {
            Ok(id) => id.to_string(),
            Err(err) => {
                report.unrepairable.push(StorageRepairEntry {
                    kind: entry.kind,
                    id: Some(entry.id),
                    file_name: entry.file_name,
                    scope: StorageAuditScope::Server,
                    action: "upload_from_local".to_string(),
                    reason: Some(format!("Invalid file id: {err}")),
                    outcome: StorageRepairOutcome::Unrepairable,
                    error: None,
                });
                continue;
            }
        };
        let target_dir = match entry.kind {
            FileKind::Resume => resume_dir.to_path_buf(),
            FileKind::JobAttachment => att_dir.to_path_buf(),
        };
        let db_chk = db.clone();
        let kind = entry.kind;
        let id = valid_id;
        let file_name = entry.file_name.clone();
        let expected_size = entry.expected_size;
        let expected_sha = normalize_expected_sha(entry.expected_sha256.as_deref());

        let local_check = tauri::async_runtime::spawn_blocking(
            move || -> Result<(PathBuf, String), (StorageRepairOutcome, String)> {
                let record_path = match resolve_local_file_record(&db_chk, kind, &id) {
                    Ok((_, p)) => p,
                    Err(e) => {
                        return Err((
                            StorageRepairOutcome::Unrepairable,
                            format!("Local file record not found: {e}"),
                        ));
                    }
                };
                let local_path =
                    resolve_stored_blob_path(&target_dir, kind, &id, &file_name, &record_path);
                let meta = inspect_regular_local_file(&local_path)?;
                let actual_sha = verify_file_size_and_sha(
                    &local_path,
                    meta.len() as i64,
                    expected_size,
                    expected_sha.as_deref(),
                    "Local copy",
                    StorageRepairOutcome::Unrepairable,
                )?;
                Ok((local_path, actual_sha))
            },
        )
        .await
        .map_err(|e| e.to_string())?;

        let (local_path, local_sha) = match local_check {
            Ok(pair) => pair,
            Err((outcome, msg)) => {
                push_repair_entry(
                    report,
                    StorageRepairEntry {
                        kind: entry.kind,
                        id: Some(entry.id),
                        file_name: entry.file_name,
                        scope: StorageAuditScope::Server,
                        action: "upload_from_local".to_string(),
                        reason: Some(msg),
                        outcome,
                        error: None,
                    },
                );
                continue;
            }
        };

        let uploaded = match client
            .upload_file(entry.kind, &entry.id, &local_path, &local_sha)
            .await
        {
            Ok(resp) => resp,
            Err(err) => {
                report.failed.push(StorageRepairEntry {
                    kind: entry.kind,
                    id: Some(entry.id),
                    file_name: entry.file_name,
                    scope: StorageAuditScope::Server,
                    action: "upload_from_local".to_string(),
                    reason: None,
                    outcome: StorageRepairOutcome::Failed,
                    error: Some(err.to_string()),
                });
                continue;
            }
        };

        let db_mark = db.clone();
        let id_mark = entry.id.clone();
        let sha_mark = uploaded.sha256;
        let verified_at = uploaded.verified_at;
        let mark_res = tauri::async_runtime::spawn_blocking(move || {
            db_mark.mark_file_uploaded(kind, &id_mark, &sha_mark, &verified_at)
        })
        .await
        .map_err(|e| e.to_string())?;

        match mark_res {
            Ok(()) => report.repaired.push(StorageRepairEntry {
                kind: entry.kind,
                id: Some(entry.id),
                file_name: entry.file_name,
                scope: StorageAuditScope::Server,
                action: "upload_from_local".to_string(),
                reason: None,
                outcome: StorageRepairOutcome::Repaired,
                error: None,
            }),
            Err(err) => report.failed.push(StorageRepairEntry {
                kind: entry.kind,
                id: Some(entry.id),
                file_name: entry.file_name,
                scope: StorageAuditScope::Server,
                action: "upload_from_local".to_string(),
                reason: None,
                outcome: StorageRepairOutcome::Failed,
                error: Some(err.to_string()),
            }),
        }
    }

    if !server_audit.orphaned_files.is_empty() {
        if delete_orphans {
            let targets: Vec<OrphanFileTarget> = server_audit
                .orphaned_files
                .into_iter()
                .map(|o| OrphanFileTarget {
                    kind: o.kind,
                    file_name: o.file_name,
                })
                .collect();
            match client.cleanup_remote_orphans(&targets, false).await {
                Ok(cleanup) => {
                    for entry in cleanup.entries {
                        push_repair_entry(report, entry);
                    }
                }
                Err(err) => {
                    let msg = err.to_string();
                    for target in targets {
                        report.failed.push(StorageRepairEntry {
                            kind: target.kind,
                            id: None,
                            file_name: target.file_name,
                            scope: StorageAuditScope::Server,
                            action: "delete_orphan".to_string(),
                            reason: None,
                            outcome: StorageRepairOutcome::Failed,
                            error: Some(msg.clone()),
                        });
                    }
                }
            }
        } else {
            for orphan in server_audit.orphaned_files {
                report.skipped.push(StorageRepairEntry {
                    kind: orphan.kind,
                    id: None,
                    file_name: orphan.file_name,
                    scope: StorageAuditScope::Server,
                    action: "delete_orphan".to_string(),
                    reason: Some("Orphan deletion not selected".to_string()),
                    outcome: StorageRepairOutcome::Skipped,
                    error: None,
                });
            }
        }
    }

    Ok(())
}

/// Core implementation for `repair_storage`, testable with any `SyncClient` and directories.
pub(crate) async fn run_storage_repair(
    db: &Database,
    client: &SyncClient,
    resume_dir: &Path,
    att_dir: &Path,
    scope: &str,
    delete_orphans: bool,
) -> Result<StorageRepairReport, String> {
    let normalized_scope = scope.trim().to_ascii_lowercase();
    let (do_local, do_server) = match normalized_scope.as_str() {
        "local" => (true, false),
        "server" => (false, true),
        "both" => (true, true),
        other => {
            return Err(format!(
                "Invalid repair scope '{other}': expected 'local', 'server', or 'both'"
            ));
        }
    };

    let mut report = StorageRepairReport::default();

    if do_local {
        repair_local_storage(db, client, resume_dir, att_dir, delete_orphans, &mut report).await?;
    }

    if do_server {
        repair_server_storage(
            db,
            client,
            resume_dir,
            att_dir,
            delete_orphans,
            do_local,
            &mut report,
        )
        .await?;
    }

    Ok(report)
}

#[tauri::command]
pub async fn repair_storage(
    db: State<'_, Database>,
    manager: State<'_, SyncManager>,
    scope: Option<String>,
    delete_orphans: Option<bool>,
) -> Result<StorageRepairReport, String> {
    let scope = scope.unwrap_or_else(|| "both".to_string());
    let delete_orphans = delete_orphans.unwrap_or(false);
    let _guard = manager.cycle_lock().lock().await;
    let client = build_sync_client_from_config().await?;
    let (resume_dir, att_dir) = tauri::async_runtime::spawn_blocking(|| {
        let resume_dir = get_resume_storage_dir().map_err(err_str)?;
        let att_dir = get_job_description_storage_dir().map_err(err_str)?;
        Ok::<_, String>((resume_dir, att_dir))
    })
    .await
    .map_err(|e| e.to_string())??;
    run_storage_repair(
        db.inner(),
        &client,
        &resume_dir,
        &att_dir,
        &scope,
        delete_orphans,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_regular_local_file_rejects_symlinks_directories_and_missing() {
        let dir = tempfile::tempdir().unwrap();

        let missing = dir.path().join("missing.pdf");
        let (outcome, msg) = inspect_regular_local_file(&missing).expect_err("missing must fail");
        assert_eq!(outcome, StorageRepairOutcome::Unrepairable);
        assert!(msg.contains("not found"));

        let subdir = dir.path().join("subdir");
        fs::create_dir(&subdir).unwrap();
        let (outcome, msg) = inspect_regular_local_file(&subdir).expect_err("dir must fail");
        assert_eq!(outcome, StorageRepairOutcome::Unrepairable);
        assert!(msg.contains("non-regular"));

        let regular = dir.path().join("real.pdf");
        fs::write(&regular, b"hello").unwrap();
        let meta = inspect_regular_local_file(&regular).expect("regular file succeeds");
        assert_eq!(meta.len(), 5);

        #[cfg(unix)]
        {
            let link = dir.path().join("link.pdf");
            std::os::unix::fs::symlink(&regular, &link).unwrap();
            let (outcome, msg) = inspect_regular_local_file(&link).expect_err("symlink must fail");
            assert_eq!(outcome, StorageRepairOutcome::Unrepairable);
            assert!(msg.contains("symlink"));
        }
    }
}
