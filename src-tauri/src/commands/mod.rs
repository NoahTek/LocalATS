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
mod tests {
    use localats_core::db::Database;

    #[test]
    fn test_tauri_conf_json_valid_no_duplicate_keys_and_csp() {
        use std::collections::HashSet;
        use std::fmt;

        struct NoDupKeys;

        impl<'de> serde::de::Deserialize<'de> for NoDupKeys {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: serde::Deserializer<'de>,
            {
                struct V;
                impl<'de> serde::de::Visitor<'de> for V {
                    type Value = NoDupKeys;

                    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                        f.write_str("any valid JSON value without duplicate object keys")
                    }

                    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                        Ok(NoDupKeys)
                    }
                    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                        Ok(NoDupKeys)
                    }
                    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                        Ok(NoDupKeys)
                    }
                    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                        Ok(NoDupKeys)
                    }
                    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
                        Ok(NoDupKeys)
                    }
                    fn visit_none<E>(self) -> Result<Self::Value, E> {
                        Ok(NoDupKeys)
                    }
                    fn visit_unit<E>(self) -> Result<Self::Value, E> {
                        Ok(NoDupKeys)
                    }
                    fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
                    where
                        A: serde::de::SeqAccess<'de>,
                    {
                        while seq.next_element::<NoDupKeys>()?.is_some() {}
                        Ok(NoDupKeys)
                    }
                    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
                    where
                        A: serde::de::MapAccess<'de>,
                    {
                        let mut seen = HashSet::new();
                        while let Some(key) = map.next_key::<String>()? {
                            if !seen.insert(key.clone()) {
                                return Err(serde::de::Error::custom(format!(
                                    "duplicate JSON key: {key}"
                                )));
                            }
                            let _: NoDupKeys = map.next_value()?;
                        }
                        Ok(NoDupKeys)
                    }
                }
                deserializer.deserialize_any(V)
            }
        }

        let raw = include_str!("../../tauri.conf.json");

        // Ensure no duplicate keys in any object
        let _: NoDupKeys = serde_json::from_str(raw)
            .expect("tauri.conf.json must be valid JSON without duplicate keys");

        // Parse as Value and verify non-null non-empty app.security.csp
        let val: serde_json::Value =
            serde_json::from_str(raw).expect("tauri.conf.json must parse as JSON");
        let csp = val
            .get("app")
            .and_then(|a| a.get("security"))
            .and_then(|s| s.get("csp"))
            .and_then(|c| c.as_str())
            .expect("app.security.csp must be a non-null string");
        assert!(!csp.trim().is_empty(), "app.security.csp must not be empty");
    }

    #[test]
    fn test_should_queue_upload_respects_enabled_and_storage_mode() {
        use super::should_queue_upload;
        use crate::sync::config::{DefaultStorageMode, SyncConfig};

        let mut cfg = SyncConfig::default();
        assert!(!cfg.enabled);
        for mode in [
            DefaultStorageMode::LocalOnly,
            DefaultStorageMode::Both,
            DefaultStorageMode::ServerOnly,
        ] {
            cfg.default_storage_mode = mode;
            assert!(!should_queue_upload(&cfg));
        }

        cfg.enabled = true;
        cfg.default_storage_mode = DefaultStorageMode::LocalOnly;
        assert!(!should_queue_upload(&cfg));

        cfg.default_storage_mode = DefaultStorageMode::Both;
        assert!(should_queue_upload(&cfg));

        cfg.default_storage_mode = DefaultStorageMode::ServerOnly;
        assert!(should_queue_upload(&cfg));
    }

    #[test]
    fn test_queue_file_upload_if_needed_and_cancel_on_delete() {
        use super::{
            delete_managed_file_and_cancel_upload, find_storage_item, queue_file_upload_if_needed,
        };
        use crate::sync::config::{DefaultStorageMode, SyncConfig};
        use localats_core::models::{NewCandidateProfile, NewClient, NewJob};
        use localats_core::services::storage::{compute_bytes_sha256, FileKind, StorageLocation};
        use std::fs;

        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open_in_memory().expect("in-memory db");

        let client = db
            .create_client(&NewClient {
                name: "Test Co".to_string(),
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
                title: "Engineer".to_string(),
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
                first_name: "Ada".to_string(),
                last_name: "Lovelace".to_string(),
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

        let resume_path = dir.path().join("ada.pdf");
        let resume_bytes = b"ada resume content";
        fs::write(&resume_path, resume_bytes).unwrap();
        let resume = db
            .add_resume(
                &cand.id,
                "ada.pdf",
                &resume_path.to_string_lossy(),
                Some(resume_bytes.len() as i64),
                Some("ada"),
            )
            .unwrap();

        let att_path = dir.path().join("jd.txt");
        let att_bytes = b"jd attachment content";
        fs::write(&att_path, att_bytes).unwrap();
        let att = db
            .add_job_attachment(
                &job.id,
                "jd.txt",
                &att_path.to_string_lossy(),
                Some(att_bytes.len() as i64),
                Some("text/plain"),
            )
            .unwrap();

        // LocalOnly does not queue upload.
        let local_only_cfg = SyncConfig {
            enabled: true,
            default_storage_mode: DefaultStorageMode::LocalOnly,
            ..Default::default()
        };
        assert!(!queue_file_upload_if_needed(
            &db,
            FileKind::Resume,
            &resume.id,
            &resume_path,
            &local_only_cfg
        )
        .unwrap());
        assert!(db
            .list_storage_items(None, Some(StorageLocation::Pending))
            .unwrap()
            .is_empty());

        // Both and ServerOnly queue upload with computed SHA-256.
        let both_cfg = SyncConfig {
            enabled: true,
            default_storage_mode: DefaultStorageMode::Both,
            ..Default::default()
        };
        assert!(queue_file_upload_if_needed(
            &db,
            FileKind::Resume,
            &resume.id,
            &resume_path,
            &both_cfg
        )
        .unwrap());

        let server_only_cfg = SyncConfig {
            enabled: true,
            default_storage_mode: DefaultStorageMode::ServerOnly,
            ..Default::default()
        };
        assert!(queue_file_upload_if_needed(
            &db,
            FileKind::JobAttachment,
            &att.id,
            &att_path,
            &server_only_cfg
        )
        .unwrap());

        let resume_meta = find_storage_item(&db, FileKind::Resume, &resume.id)
            .unwrap()
            .expect("resume meta");
        assert!(resume_meta.pending_upload);
        assert_eq!(
            resume_meta.sha256.as_deref(),
            Some(compute_bytes_sha256(resume_bytes).as_str())
        );

        let att_meta = find_storage_item(&db, FileKind::JobAttachment, &att.id)
            .unwrap()
            .expect("att meta");
        assert!(att_meta.pending_upload);
        assert_eq!(
            att_meta.sha256.as_deref(),
            Some(compute_bytes_sha256(att_bytes).as_str())
        );

        // Deleting pending_upload files cancels the queued upload and retains local files for 30-day GC.
        delete_managed_file_and_cancel_upload(&db, FileKind::Resume, &resume.id).unwrap();
        delete_managed_file_and_cancel_upload(&db, FileKind::JobAttachment, &att.id).unwrap();
        assert!(resume_path.exists());
        assert!(att_path.exists());
        assert!(db
            .list_storage_items(None, Some(StorageLocation::Pending))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn test_ensure_local_file_for_open_downloads_server_only_and_handles_offline() {
        use super::ensure_local_file_for_open;
        use crate::sync::config::SyncConfig;
        use localats_core::models::NewCandidateProfile;
        use localats_core::services::storage::{compute_bytes_sha256, FileKind};
        use std::fs;
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::thread;

        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open_in_memory().expect("in-memory db");

        let cand = db
            .create_candidate_profile(&NewCandidateProfile {
                first_name: "Alan".to_string(),
                last_name: "Turing".to_string(),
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

        let missing_path = dir.path().join("missing_alan.pdf");
        let payload = b"remote alan resume bytes".to_vec();
        let sha = compute_bytes_sha256(&payload);

        let resume = db
            .add_resume(
                &cand.id,
                "alan.pdf",
                &missing_path.to_string_lossy(),
                Some(payload.len() as i64),
                Some("alan"),
            )
            .unwrap();
        db.mark_file_uploaded(FileKind::Resume, &resume.id, &sha, "2026-12-24T12:00:00Z")
            .unwrap();
        db.mark_file_local_removed(FileKind::Resume, &resume.id)
            .unwrap();

        // Offline (disabled sync) returns clear user-facing error.
        let offline_cfg = SyncConfig::default();
        let err = tauri::async_runtime::block_on(ensure_local_file_for_open(
            &db,
            FileKind::Resume,
            &resume.id,
            dir.path().to_path_buf(),
            &offline_cfg,
            Some(dir.path().join("dl_offline.pdf")),
        ))
        .expect_err("offline must error");
        assert!(
            err.contains("File is stored on the server and server is currently unreachable"),
            "unexpected offline error: {err}"
        );

        // Online mock server serves the file, SHA-256 matches, and local state is restored.
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        let body = payload.clone();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        });

        let online_cfg = SyncConfig {
            enabled: true,
            server_url: format!("http://{addr}"),
            ..Default::default()
        };
        let dl_dest = dir.path().join("downloaded_alan.pdf");
        let opened_path = tauri::async_runtime::block_on(ensure_local_file_for_open(
            &db,
            FileKind::Resume,
            &resume.id,
            dir.path().to_path_buf(),
            &online_cfg,
            Some(dl_dest.clone()),
        ))
        .expect("on-demand download succeeds");
        handle.join().unwrap();

        assert_eq!(opened_path, dl_dest.canonicalize().unwrap());
        assert_eq!(fs::read(&opened_path).unwrap(), payload);

        let updated = db.get_resume_by_id(&resume.id).unwrap().unwrap();
        assert_eq!(updated.file_path, dl_dest.to_string_lossy());
    }
}
