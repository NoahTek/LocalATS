use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use localats_core::db::Database;
use localats_core::services::job_attachments::get_job_description_storage_dir;
use localats_core::services::resume::get_resume_storage_dir;
use localats_core::services::storage::{
    compute_file_sha256, FileKind, StorageAuditReport, StorageAuditScope, StorageItem,
    StorageLocation, StorageSummary,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::sync::client::SyncClient;
use crate::sync::config::{load_sync_config, save_sync_config as persist_sync_config, SyncConfig};
use crate::sync::worker::{
    managed_download_path, remove_local_file_if_exists, resolve_local_file_record, run_sync_cycle,
    SyncManager,
};
use crate::sync::SyncRuntimeStatus;

use super::{err_str, run_db};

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

/// Diagnostic payload returned by `test_server_connection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerConnectionTestResult {
    pub server_seq: i64,
    pub pending_local_changes: usize,
}

fn index_storage_items(db: &Database) -> Result<HashMap<(FileKind, String), StorageItem>, String> {
    let items = db.list_storage_items(None, None).map_err(err_str)?;
    Ok(items
        .into_iter()
        .map(|item| ((item.kind, item.id.clone()), item))
        .collect())
}

fn build_sync_client_from_config() -> Result<SyncClient, String> {
    let cfg = load_sync_config().map_err(err_str)?;
    if cfg.server_url.trim().is_empty() {
        return Err("Sync server URL is not configured".to_string());
    }
    SyncClient::from_config(&cfg).map_err(err_str)
}

#[tauri::command]
pub async fn get_sync_config() -> Result<SyncConfig, String> {
    tauri::async_runtime::spawn_blocking(|| load_sync_config().map_err(err_str))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn save_sync_config(
    manager: State<'_, SyncManager>,
    config: SyncConfig,
) -> Result<SyncConfig, String> {
    let to_save = config.clone();
    let saved = tauri::async_runtime::spawn_blocking(move || {
        persist_sync_config(&to_save).map_err(err_str)?;
        load_sync_config().map_err(err_str)
    })
    .await
    .map_err(|e| e.to_string())??;

    manager.trigger();
    Ok(saved)
}

#[tauri::command]
pub async fn test_server_connection(
    server_url: String,
    auth_token: Option<String>,
) -> Result<ServerConnectionTestResult, String> {
    let client = SyncClient::new(&server_url, auth_token).map_err(err_str)?;
    client.health_check().await.map_err(err_str)?;
    let status = client.get_status().await.map_err(err_str)?;
    Ok(ServerConnectionTestResult {
        server_seq: status.server_seq,
        pending_local_changes: status.pending_local_changes,
    })
}

#[tauri::command]
pub async fn trigger_sync_now(
    app: AppHandle,
    db: State<'_, Database>,
) -> Result<SyncRuntimeStatus, String> {
    let config = tauri::async_runtime::spawn_blocking(|| load_sync_config().map_err(err_str))
        .await
        .map_err(|e| e.to_string())??;
    Ok(run_sync_cycle(&app, db.inner(), &config).await)
}

#[tauri::command]
pub async fn get_sync_status(
    manager: State<'_, SyncManager>,
) -> Result<SyncRuntimeStatus, String> {
    Ok(manager.status())
}

#[tauri::command]
pub async fn list_storage_items(
    db: State<'_, Database>,
    kind: Option<FileKind>,
    location: Option<StorageLocation>,
) -> Result<Vec<StorageItem>, String> {
    run_db(db, move |db| {
        db.list_storage_items(kind, location).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn get_storage_summary(db: State<'_, Database>) -> Result<StorageSummary, String> {
    run_db(db, |db| db.get_storage_summary().map_err(err_str)).await
}

#[tauri::command]
pub async fn audit_local_storage(db: State<'_, Database>) -> Result<StorageAuditReport, String> {
    run_db(db, |db| {
        let resume_dir = get_resume_storage_dir().map_err(err_str)?;
        let att_dir = get_job_description_storage_dir().map_err(err_str)?;
        db.audit_storage(StorageAuditScope::Local, &resume_dir, &att_dir)
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn audit_server_storage() -> Result<StorageAuditReport, String> {
    let client = build_sync_client_from_config()?;
    client.audit_remote_storage().await.map_err(err_str)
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
            result.failed.push(BulkError {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                error: format!("{} '{}' not found", file_ref.kind, file_ref.id),
            });
            continue;
        };

        if meta.has_remote {
            result.skipped.push(BulkSkip {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                reason: "Already backed up on server".to_string(),
            });
            continue;
        }
        if !meta.has_local {
            result.skipped.push(BulkSkip {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                reason: "No local copy available to upload".to_string(),
            });
            continue;
        }

        let db_path = db.clone();
        let kind = file_ref.kind;
        let id = file_ref.id.clone();
        let prep = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<(PathBuf, String)> {
            let (_, path) = resolve_local_file_record(&db_path, kind, &id)?;
            if !path.exists() {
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
                result.failed.push(BulkError {
                    kind: file_ref.kind,
                    id: file_ref.id.clone(),
                    error: err.to_string(),
                });
                continue;
            }
        };

        let uploaded = match client
            .upload_file(file_ref.kind, &file_ref.id, &file_path, &local_sha)
            .await
        {
            Ok(resp) => resp,
            Err(err) => {
                result.failed.push(BulkError {
                    kind: file_ref.kind,
                    id: file_ref.id.clone(),
                    error: err.to_string(),
                });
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
            Err(err) => result.failed.push(BulkError {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                error: err.to_string(),
            }),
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
    let client = build_sync_client_from_config()?;
    run_bulk_backup(db.inner(), &client, &items).await
}

/// Core implementation for `bulk_download_files`, testable with any `SyncClient`.
pub(crate) async fn run_bulk_download(
    db: &Database,
    client: &SyncClient,
    items: &[BulkFileRef],
    dest_override_fn: Option<&(dyn Fn(FileKind, &str, &str) -> anyhow::Result<PathBuf> + Send + Sync)>,
) -> Result<BulkFileResult, String> {
    let db_idx = db.clone();
    let index = tauri::async_runtime::spawn_blocking(move || index_storage_items(&db_idx))
        .await
        .map_err(|e| e.to_string())??;

    let mut result = BulkFileResult::default();
    for file_ref in items {
        let key = (file_ref.kind, file_ref.id.clone());
        let Some(meta) = index.get(&key) else {
            result.failed.push(BulkError {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                error: format!("{} '{}' not found", file_ref.kind, file_ref.id),
            });
            continue;
        };

        if !meta.has_remote {
            result.skipped.push(BulkSkip {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                reason: "No remote copy available to download".to_string(),
            });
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
                result.skipped.push(BulkSkip {
                    kind: file_ref.kind,
                    id: file_ref.id.clone(),
                    reason: "Local copy already exists".to_string(),
                });
                continue;
            }
        }

        let dest = match dest_override_fn {
            Some(f) => f(file_ref.kind, &file_ref.id, &meta.file_name),
            None => managed_download_path(file_ref.kind, &file_ref.id, &meta.file_name),
        };
        let dest_path = match dest {
            Ok(p) => p,
            Err(err) => {
                result.failed.push(BulkError {
                    kind: file_ref.kind,
                    id: file_ref.id.clone(),
                    error: err.to_string(),
                });
                continue;
            }
        };

        let bytes_len = match client
            .download_file(file_ref.kind, &file_ref.id, &dest_path)
            .await
        {
            Ok(n) => n,
            Err(err) => {
                result.failed.push(BulkError {
                    kind: file_ref.kind,
                    id: file_ref.id.clone(),
                    error: err.to_string(),
                });
                continue;
            }
        };

        let expected_sha = meta.sha256.clone();
        let db_mark = db.clone();
        let kind = file_ref.kind;
        let id = file_ref.id.clone();
        let dest_for_hash = dest_path.clone();
        let mark_res = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<()> {
            let actual_sha = compute_file_sha256(&dest_for_hash)?;
            if let Some(expected) = expected_sha
                .as_deref()
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
            {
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
            Err(err) => result.failed.push(BulkError {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                error: err.to_string(),
            }),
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
    let client = build_sync_client_from_config()?;
    run_bulk_download(db.inner(), &client, &items, None).await
}

/// Core implementation for `bulk_remove_local_files`, enforcing the last-copy guard
/// via `Database::mark_file_local_removed` before deleting the file on disk.
pub(crate) fn run_bulk_remove_local(
    db: &Database,
    items: &[BulkFileRef],
) -> Result<BulkFileResult, String> {
    let index = index_storage_items(db)?;
    let mut result = BulkFileResult::default();

    for file_ref in items {
        let key = (file_ref.kind, file_ref.id.clone());
        let Some(meta) = index.get(&key) else {
            result.failed.push(BulkError {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                error: format!("{} '{}' not found", file_ref.kind, file_ref.id),
            });
            continue;
        };

        if !meta.has_local {
            result.skipped.push(BulkSkip {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                reason: "Local copy already removed".to_string(),
            });
            continue;
        }

        let (_, local_path) = match resolve_local_file_record(db, file_ref.kind, &file_ref.id) {
            Ok(rec) => rec,
            Err(err) => {
                result.failed.push(BulkError {
                    kind: file_ref.kind,
                    id: file_ref.id.clone(),
                    error: err.to_string(),
                });
                continue;
            }
        };

        // Enforce last-copy guard in SQLite BEFORE removing the disk file.
        if let Err(err) = db.mark_file_local_removed(file_ref.kind, &file_ref.id) {
            result.failed.push(BulkError {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                error: err.to_string(),
            });
            continue;
        }

        if let Err(err) = remove_local_file_if_exists(&local_path) {
            result.failed.push(BulkError {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                error: format!(
                    "Database record marked local copy removed, but deleting {:?} failed ({err}). Run a storage audit to reconcile.",
                    local_path
                ),
            });
            continue;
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
            result.failed.push(BulkError {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                error: format!("{} '{}' not found", file_ref.kind, file_ref.id),
            });
            continue;
        };

        if !meta.has_remote {
            result.skipped.push(BulkSkip {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                reason: "No remote copy exists".to_string(),
            });
            continue;
        }

        if !meta.has_local {
            result.failed.push(BulkError {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                error: format!(
                    "Cannot remove remote copy of {} '{}': no local copy exists",
                    file_ref.kind, file_ref.id
                ),
            });
            continue;
        }

        let db_sha = db.clone();
        let kind = file_ref.kind;
        let id = file_ref.id.clone();
        let local_sha =
            tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<Option<String>> {
                let (_, path) = resolve_local_file_record(&db_sha, kind, &id)?;
                if !path.exists() {
                    return Ok(None);
                }
                Ok(Some(compute_file_sha256(&path)?))
            })
            .await
            .map_err(|e| e.to_string())?;

        let local_sha = match local_sha {
            Ok(sha) => sha,
            Err(err) => {
                result.failed.push(BulkError {
                    kind: file_ref.kind,
                    id: file_ref.id.clone(),
                    error: err.to_string(),
                });
                continue;
            }
        };

        if let Err(err) = client
            .delete_remote_file(file_ref.kind, &file_ref.id, local_sha.as_deref())
            .await
        {
            result.failed.push(BulkError {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                error: err.to_string(),
            });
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
            Err(err) => result.failed.push(BulkError {
                kind: file_ref.kind,
                id: file_ref.id.clone(),
                error: err.to_string(),
            }),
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
    let client = build_sync_client_from_config()?;
    run_bulk_remove_remote(db.inner(), &client, &items).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use localats_core::models::{NewCandidateProfile, NewClient, NewJob};
    use localats_core::services::storage::compute_bytes_sha256;

    fn spawn_mock_server(
        status_line: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let status_line = status_line.to_string();
        let content_type = content_type.to_string();

        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut header_end = None;
            let mut content_len = 0usize;
            loop {
                let n = stream.read(&mut chunk).expect("read");
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none() {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = Some(pos + 4);
                        for line in String::from_utf8_lossy(&buf[..pos]).lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.eq_ignore_ascii_case("content-length") {
                                    content_len = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                    }
                }
                if let Some(end) = header_end {
                    if buf.len() >= end + content_len {
                        break;
                    }
                }
            }
            let resp = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        });

        (format!("http://{addr}"), handle)
    }

    fn seed_with_files(dir: &std::path::Path) -> (Database, String, PathBuf, String, PathBuf) {
        let db = Database::open_in_memory().expect("in-memory db");
        let client = db
            .create_client(&NewClient {
                name: "Sync Test Co".to_string(),
                website: None,
                contact_name: None,
                contact_email: None,
                contact_phone: None,
                notes: None,
                fee_percentage: None,
            })
            .unwrap();
        let job = db
            .create_job(&NewJob {
                client_id: client.id,
                title: "Sync Engineer".to_string(),
                department: None,
                location: None,
                employment_type: None,
                salary_min: None,
                salary_max: None,
                currency: None,
                fee_percentage: None,
                save_fee_as_client_default: None,
                status: None,
                description: None,
                pipeline_stages: None,
                save_as_client_default: None,
            })
            .unwrap();
        let cand = db
            .create_candidate_profile(&NewCandidateProfile {
                first_name: "Grace".to_string(),
                last_name: "Hopper".to_string(),
                email: None,
                phone: None,
                linkedin_url: None,
                current_company: None,
                current_title: None,
                location: None,
                highest_education: None,
                educations_json: None,
                total_experience_years: None,
                experiences_json: None,
                additional_links_json: None,
                certifications_json: None,
                languages_json: None,
                source: None,
                tags: None,
                notes: None,
            })
            .unwrap();

        let resume_path = dir.join("grace.pdf");
        fs::write(&resume_path, b"grace resume bytes").unwrap();
        let resume = db
            .add_resume(
                &cand.id,
                "grace.pdf",
                &resume_path.to_string_lossy(),
                Some(18),
                Some("grace"),
            )
            .unwrap();

        let att_path = dir.join("jd.txt");
        fs::write(&att_path, b"job desc bytes").unwrap();
        let att = db
            .add_job_attachment(
                &job.id,
                "jd.txt",
                &att_path.to_string_lossy(),
                Some(14),
                Some("text/plain"),
            )
            .unwrap();

        (db, resume.id, resume_path, att.id, att_path)
    }

    #[test]
    fn bulk_remove_local_enforces_last_copy_guard_and_summarizes() {
        let dir = tempfile::tempdir().unwrap();
        let (db, resume_id, resume_path, att_id, att_path) = seed_with_files(dir.path());

        // Only attachment is verified remotely; resume is local-only.
        let att_sha = compute_bytes_sha256(b"job desc bytes");
        db.mark_file_uploaded(
            FileKind::JobAttachment,
            &att_id,
            &att_sha,
            "2026-12-24T10:00:00Z",
        )
        .unwrap();

        let res = run_bulk_remove_local(
            &db,
            &[
                BulkFileRef {
                    kind: FileKind::JobAttachment,
                    id: att_id.clone(),
                },
                BulkFileRef {
                    kind: FileKind::Resume,
                    id: resume_id.clone(),
                },
                BulkFileRef {
                    kind: FileKind::Resume,
                    id: "missing-id".to_string(),
                },
            ],
        )
        .unwrap();

        assert_eq!(res.succeeded, vec![att_id.clone()]);
        assert!(!att_path.exists());
        assert!(resume_path.exists());
        assert_eq!(res.failed.len(), 2);
        assert!(res.failed[0].error.contains("no remote copy"));
        assert!(res.failed[1].error.contains("not found"));

        // Re-running on the already-removed attachment skips it.
        let res2 = run_bulk_remove_local(
            &db,
            &[BulkFileRef {
                kind: FileKind::JobAttachment,
                id: att_id,
            }],
        )
        .unwrap();
        assert!(res2.succeeded.is_empty());
        assert!(res2.failed.is_empty());
        assert_eq!(res2.skipped.len(), 1);
    }

    #[test]
    fn bulk_backup_and_remove_remote_with_mock_server() {
        let dir = tempfile::tempdir().unwrap();
        let (db, resume_id, _, att_id, _) = seed_with_files(dir.path());
        let resume_sha = compute_bytes_sha256(b"grace resume bytes");

        // Pre-mark attachment as already remote so backup skips it.
        db.mark_file_uploaded(
            FileKind::JobAttachment,
            &att_id,
            &compute_bytes_sha256(b"job desc bytes"),
            "2026-12-24T10:00:00Z",
        )
        .unwrap();

        let ok_body = serde_json::json!({
            "id": resume_id,
            "kind": "resume",
            "sha256": resume_sha,
            "file_size": 18,
            "verified_at": "2026-12-24T12:00:00Z"
        })
        .to_string();
        let (url, handle) = spawn_mock_server("200 OK", "application/json", ok_body.into_bytes());
        let client = SyncClient::new(&url, None).unwrap();

        let backup_res = tauri::async_runtime::block_on(run_bulk_backup(
            &db,
            &client,
            &[
                BulkFileRef {
                    kind: FileKind::Resume,
                    id: resume_id.clone(),
                },
                BulkFileRef {
                    kind: FileKind::JobAttachment,
                    id: att_id.clone(),
                },
            ],
        ))
        .unwrap();
        handle.join().unwrap();

        assert_eq!(backup_res.succeeded, vec![resume_id.clone()]);
        assert_eq!(backup_res.skipped.len(), 1);
        assert!(backup_res.failed.is_empty());

        // Remove local copy of attachment so remove_remote must reject it locally.
        db.mark_file_local_removed(FileKind::JobAttachment, &att_id)
            .unwrap();

        let (del_url, del_handle) =
            spawn_mock_server("200 OK", "application/json", br#"{"deleted":true}"#.to_vec());
        let del_client = SyncClient::new(&del_url, None).unwrap();
        let rm_res = tauri::async_runtime::block_on(run_bulk_remove_remote(
            &db,
            &del_client,
            &[
                BulkFileRef {
                    kind: FileKind::Resume,
                    id: resume_id.clone(),
                },
                BulkFileRef {
                    kind: FileKind::JobAttachment,
                    id: att_id.clone(),
                },
            ],
        ))
        .unwrap();
        del_handle.join().unwrap();

        assert_eq!(rm_res.succeeded, vec![resume_id]);
        assert_eq!(rm_res.failed.len(), 1);
        assert!(rm_res.failed[0].error.contains("no local copy"));
    }

    #[test]
    fn bulk_download_restores_server_only_file_and_verifies_sha256() {
        let dir = tempfile::tempdir().unwrap();
        let (db, _, _, att_id, att_path) = seed_with_files(dir.path());
        let payload = b"job desc bytes".to_vec();
        let att_sha = compute_bytes_sha256(&payload);

        db.mark_file_uploaded(
            FileKind::JobAttachment,
            &att_id,
            &att_sha,
            "2026-12-24T10:00:00Z",
        )
        .unwrap();
        db.mark_file_local_removed(FileKind::JobAttachment, &att_id)
            .unwrap();
        fs::remove_file(&att_path).unwrap();

        let restored_path = dir.path().join("restored_jd.txt");
        let restored_clone = restored_path.clone();
        let dest_fn = move |_: FileKind, _: &str, _: &str| Ok(restored_clone.clone());

        let (url, handle) =
            spawn_mock_server("200 OK", "application/octet-stream", payload.clone());
        let client = SyncClient::new(&url, None).unwrap();

        let dl_res = tauri::async_runtime::block_on(run_bulk_download(
            &db,
            &client,
            &[BulkFileRef {
                kind: FileKind::JobAttachment,
                id: att_id.clone(),
            }],
            Some(&dest_fn),
        ))
        .unwrap();
        handle.join().unwrap();

        assert_eq!(dl_res.succeeded, vec![att_id]);
        assert!(dl_res.failed.is_empty());
        assert_eq!(fs::read(&restored_path).unwrap(), payload);
    }
}
