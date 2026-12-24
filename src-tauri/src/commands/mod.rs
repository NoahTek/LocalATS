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
use crate::sync::worker::{
    managed_download_path, remove_local_file_if_exists, resolve_local_file_record,
};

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
    Ok(db
        .list_storage_items(Some(kind), None)
        .map_err(err_str)?
        .into_iter()
        .find(|item| item.id == id))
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
    let (file_name, local_path) = tauri::async_runtime::spawn_blocking(move || {
        resolve_local_file_record(&db_lookup, kind, &id_lookup).map_err(err_str)
    })
    .await
    .map_err(|e| e.to_string())??;

    let canonical_storage = storage_dir
        .canonicalize()
        .map_err(|e| format!("Failed to resolve managed storage directory: {e}"))?;

    if local_path.exists() {
        let canonical_path = local_path
            .canonicalize()
            .map_err(|e| format!("Failed to resolve file path: {e}"))?;
        if !canonical_path.starts_with(&canonical_storage) {
            return Err("Refusing to open file outside managed storage directory".to_string());
        }
        return Ok(canonical_path);
    }

    // Local file is missing; check whether a remote copy is available for on-demand download.
    let db_meta = db.clone();
    let id_meta = id.to_string();
    let meta = tauri::async_runtime::spawn_blocking(move || {
        find_storage_item(&db_meta, kind, &id_meta)
    })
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
        return Err(
            "File is stored on the server and server is currently unreachable".to_string(),
        );
    }

    let client = SyncClient::from_config(config).map_err(|_| {
        "File is stored on the server and server is currently unreachable".to_string()
    })?;

    let using_override = dest_override.is_some();
    let dest_path = match dest_override {
        Some(p) => p,
        None => managed_download_path(kind, id, &file_name).map_err(err_str)?,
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
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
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
        let path_str = dest_for_verify.to_string_lossy().into_owned();
        db_mark
            .mark_file_local_present(kind, &id_mark, &path_str, bytes_len as i64, &actual_sha)
            .map_err(err_str)
    })
    .await
    .map_err(|e| e.to_string())??;

    let canonical_dest = dest_path
        .canonicalize()
        .map_err(|e| format!("Failed to resolve downloaded file path: {e}"))?;
    if !using_override && !canonical_dest.starts_with(&canonical_storage) {
        let _ = fs::remove_file(&canonical_dest);
        return Err("Refusing to open file outside managed storage directory".to_string());
    }

    Ok(canonical_dest)
}

/// Delete a resume or job attachment, cancelling any queued `pending_upload` state and
/// removing the local file on disk if it still exists.
pub(crate) fn delete_managed_file_and_cancel_upload(
    db: &Database,
    kind: FileKind,
    id: &str,
) -> Result<(), String> {
    let local_path = resolve_local_file_record(db, kind, id)
        .ok()
        .map(|(_, path)| path);

    match kind {
        FileKind::Resume => ats::delete_candidate_resume(db, id).map_err(String::from)?,
        FileKind::JobAttachment => ats::delete_job_attachment(db, id).map_err(String::from)?,
    }

    // Best-effort cleanup if the local file still exists on disk (ignoring NotFound for server_only).
    if let Some(path) = local_path {
        let _ = remove_local_file_if_exists(&path);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use localats_core::db::Database;
    use localats_core::models::UpdateCandidateProfile;
    use localats_core::seed::seed_sample_data_if_empty;
    use localats_core::services::ats;

    #[test]
    fn test_sanitize_fts_query_handles_special_chars() {
        assert_eq!(
            ats::sanitize_fts_query("  rust, c++ (aws)-2025! "),
            "rust* cplusplus* AND (aws*) AND 2025*"
        );
        assert_eq!(
            ats::sanitize_fts_query("C# .NET Node.js"),
            "csharp* dotnet* Node* Nodejs*"
        );
        assert_eq!(ats::sanitize_fts_query("---   ..."), "");
        assert_eq!(ats::sanitize_fts_query("bulk_sourcing"), "bulk_sourcing*");
    }

    #[test]
    fn test_seed_is_idempotent_and_search_handles_punctuation() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("first seed");
        seed_sample_data_if_empty(&db).expect("second seed");

        assert_eq!(db.list_clients().unwrap().len(), 2);
        assert_eq!(db.list_jobs(None).unwrap().len(), 2);

        let all = ats::search_candidates(&db, "   ", None).unwrap();
        assert_eq!(all.len(), 5);

        let rust_hits = ats::search_candidates(&db, "Rust! (distributed)", Some(10)).unwrap();
        assert!(!rust_hits.is_empty());
        assert_eq!(rust_hits[0].first_name, "Saurabh");
    }

    #[test]
    fn test_notes_details_and_batch_ingest_errors() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let candidates = db.list_candidate_profiles(None).unwrap();
        let cand_id = &candidates[0].id;

        assert!(ats::add_note(&db, cand_id, None, "   ", false).is_err());
        let note = ats::add_note(&db, cand_id, None, "  Strong fit  ", false).unwrap();
        assert_eq!(note.content, "Strong fit");

        let details = ats::get_candidate_details(&db, cand_id).unwrap().unwrap();
        assert!(details.notes.iter().any(|n| n.content == "Strong fit"));

        let batch = ats::ingest_resumes(&db, &["/nonexistent/resume.pdf".to_string()]);
        assert!(batch.ingested.is_empty());
        assert_eq!(batch.errors.len(), 1);
    }

    #[test]
    fn test_candidate_profile_notes_rating_and_status_updates() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let candidates = db.list_candidate_profiles(None).unwrap();
        let target = &candidates[0];

        // Update candidate profile and verify FTS reflects new skills/title
        let updated = ats::update_candidate(
            &db,
            &target.id,
            UpdateCandidateProfile {
                first_name: target.first_name.clone(),
                last_name: target.last_name.clone(),
                email: target.email.clone(),
                phone: target.phone.clone(),
                linkedin_url: target.linkedin_url.clone(),
                current_company: Some("Updated Co".to_string()),
                current_title: Some("Principal Architect".to_string()),
                source: Some(target.source.clone()),
                tags: Some("Rust, Svelte, Tauri".to_string()),
                notes: Some("Updated summary".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(updated.current_company.as_deref(), Some("Updated Co"));
        let hits = ats::search_candidates(&db, "Tauri", Some(10)).unwrap();
        assert!(hits.iter().any(|c| c.id == target.id));

        // Note edit and delete
        let note = ats::add_note(&db, &target.id, None, "Initial note", false).unwrap();
        let edited_note = ats::update_note(&db, &note.id, "Edited note", None, false).unwrap();
        assert_eq!(edited_note.content, "Edited note");
        db.delete_note(&note.id).unwrap();
        let details = ats::get_candidate_details(&db, &target.id).unwrap().unwrap();
        assert!(!details.notes.iter().any(|n| n.id == note.id));

        // Rating and status on submission
        if let Some(sub) = details.submissions.first() {
            db.update_application_rating(&sub.application_id, Some(3)).unwrap();
            db.update_application_status(&sub.application_id, "rejected").unwrap();
            let refreshed = ats::get_candidate_details(&db, &target.id).unwrap().unwrap();
            assert_eq!(refreshed.submissions[0].rating, Some(3));
            assert_eq!(refreshed.submissions[0].status, "rejected");
        }

        // Delete candidate
        ats::delete_candidate(&db, &target.id).unwrap();
        assert!(ats::get_candidate_details(&db, &target.id).unwrap().is_none());
    }

    #[test]
    fn test_client_and_job_update_and_delete() {
        use localats_core::models::{EmploymentType, JobStatus, UpdateClient, UpdateJob};

        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let clients = db.list_clients().unwrap();
        let client = &clients[0];

        // Blank client name rejected
        assert!(ats::update_client(
            &db,
            &client.id,
            UpdateClient {
                name: "   ".to_string(),
                website: None,
                contact_name: None,
                contact_email: None,
                contact_phone: None,
                fee_percentage: None,
                notes: None,
                status: None,
            },
        )
        .is_err());

        let updated_client = ats::update_client(
            &db,
            &client.id,
            UpdateClient {
                name: "  Renamed Client  ".to_string(),
                website: Some("https://renamed.example.com".to_string()),
                contact_name: Some("Priya".to_string()),
                contact_email: Some("priya@renamed.example.com".to_string()),
                contact_phone: Some("+91 99999 00000".to_string()),
                fee_percentage: Some(22.5),
                notes: Some("Updated notes".to_string()),
                status: None,
            },
        )
        .unwrap();
        assert_eq!(updated_client.name, "Renamed Client");
        assert_eq!(updated_client.fee_percentage, Some(22.5));

        let jobs = db.list_jobs(Some(&client.id)).unwrap();
        let job = &jobs[0];

        // Blank job title rejected
        assert!(ats::update_job(
            &db,
            &job.id,
            UpdateJob {
                client_id: None,
                title: "  ".to_string(),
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
            },
        )
        .is_err());

        let updated_job = ats::update_job(
            &db,
            &job.id,
            UpdateJob {
                client_id: Some(client.id.clone()),
                title: "  Principal Engineer  ".to_string(),
                department: Some("Platform".to_string()),
                location: Some("Remote".to_string()),
                employment_type: Some(EmploymentType::Contract),
                salary_min: Some(4000000.0),
                salary_max: Some(6000000.0),
                currency: Some("USD".to_string()),
                fee_percentage: None,
                save_fee_as_client_default: None,
                status: Some(JobStatus::Draft),
                description: Some("Updated role summary".to_string()),
            },
        )
        .unwrap();
        assert_eq!(updated_job.title, "Principal Engineer");
        assert_eq!(updated_job.employment_type, EmploymentType::Contract);
        assert_eq!(updated_job.status, JobStatus::Draft);
        assert_eq!(updated_job.currency, "USD");

        // Deleting a job removes it and its stages while keeping candidates
        let cand_count_before = db.list_candidate_profiles(None).unwrap().len();
        ats::delete_job(&db, &job.id).unwrap();
        assert!(db.get_job(&job.id).unwrap().is_none());
        assert!(db.list_stages_for_job(&job.id).unwrap().is_empty());

        // Deleting a client cascades remaining jobs while keeping candidates
        ats::delete_client(&db, &client.id).unwrap();
        assert!(db.get_client(&client.id).unwrap().is_none());
        assert!(db.list_jobs(Some(&client.id)).unwrap().is_empty());
        assert_eq!(db.list_candidate_profiles(None).unwrap().len(), cand_count_before);
    }

    #[test]
    fn test_client_and_job_notes_crud_and_cascade() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let client = db.list_clients().unwrap().into_iter().next().unwrap();
        let job = db.list_jobs(Some(&client.id)).unwrap().into_iter().next().unwrap();

        assert!(ats::add_client_note(&db, &client.id, "   ", false).is_err());
        let c_note = ats::add_client_note(&db, &client.id, "  Fee agreed at 18%  ", false).unwrap();
        assert_eq!(c_note.content, "Fee agreed at 18%");
        let c_edited = ats::update_client_note(&db, &c_note.id, "Fee updated to 20%", true).unwrap();
        assert_eq!(c_edited.content, "Fee updated to 20%");
        assert!(c_edited.pinned);
        assert_eq!(db.list_client_notes(&client.id).unwrap().len(), 1);

        assert!(ats::add_job_note(&db, &job.id, "   ", false).is_err());
        let j_note = ats::add_job_note(&db, &job.id, "  Prioritize Rust + SQLite  ", false).unwrap();
        assert_eq!(j_note.content, "Prioritize Rust + SQLite");
        let j_edited = ats::update_job_note(&db, &j_note.id, "Prioritize distributed systems", true).unwrap();
        assert_eq!(j_edited.content, "Prioritize distributed systems");
        assert!(j_edited.pinned);
        assert_eq!(db.list_job_notes(&job.id).unwrap().len(), 1);

        db.delete_job_note(&j_note.id).unwrap();
        assert!(db.list_job_notes(&job.id).unwrap().is_empty());

        let j_note_2 = ats::add_job_note(&db, &job.id, "Cascade check", false).unwrap();
        assert_eq!(db.list_job_notes(&job.id).unwrap().len(), 1);
        ats::delete_job(&db, &job.id).unwrap();
        assert!(db.list_job_notes(&job.id).unwrap().is_empty());
        assert!(db.delete_job_note(&j_note_2.id).is_err());

        ats::delete_client(&db, &client.id).unwrap();
        assert!(db.list_client_notes(&client.id).unwrap().is_empty());
    }

    #[test]
    fn test_update_candidate_resume_text_logic() {
        let db = Database::open_in_memory().expect("in-memory db");
        seed_sample_data_if_empty(&db).expect("seed");

        let candidates = db.list_candidate_profiles(None).unwrap();
        assert!(candidates.len() >= 2);
        let (cand_id, details) = candidates
            .iter()
            .filter_map(|c| {
                ats::get_candidate_details(&db, &c.id)
                    .ok()
                    .flatten()
                    .map(|d| (c.id.clone(), d))
            })
            .find(|(_, d)| !d.resumes.is_empty())
            .expect("expected at least one seeded candidate with a resume");
        let other_cand_id = &candidates.iter().find(|c| c.id != cand_id).unwrap().id;
        let resume_id = &details.resumes[0].id;

        // Verify ownership check passes for matching candidate and updates raw_text + parse_method
        assert!(details.resumes.iter().any(|r| &r.id == resume_id));
        db.update_resume_raw_text(resume_id, "Manually edited text", "manual")
            .unwrap();
        let updated = ats::get_candidate_details(&db, &cand_id).unwrap().unwrap();
        let updated_resume = updated.resumes.iter().find(|r| &r.id == resume_id).unwrap();
        assert_eq!(
            updated_resume.raw_text.as_deref(),
            Some("Manually edited text")
        );
        assert_eq!(updated_resume.parse_method, "manual");

        // Verify ownership check fails for mismatched candidate/resume IDs
        let other_details = ats::get_candidate_details(&db, other_cand_id)
            .unwrap()
            .unwrap();
        assert!(!other_details.resumes.iter().any(|r| &r.id == resume_id));
    }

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
        assert!(
            !csp.trim().is_empty(),
            "app.security.csp must not be empty"
        );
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

        // Deleting pending_upload files cancels the queued upload and removes local files.
        delete_managed_file_and_cancel_upload(&db, FileKind::Resume, &resume.id).unwrap();
        delete_managed_file_and_cancel_upload(&db, FileKind::JobAttachment, &att.id).unwrap();
        assert!(!resume_path.exists());
        assert!(!att_path.exists());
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
        db.mark_file_uploaded(
            FileKind::Resume,
            &resume.id,
            &sha,
            "2026-12-24T12:00:00Z",
        )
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
