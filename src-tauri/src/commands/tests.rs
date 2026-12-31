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
    let mut local_only_cfg = SyncConfig::default();
    local_only_cfg.enabled = true;
    local_only_cfg.default_storage_mode = DefaultStorageMode::LocalOnly;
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
    let mut both_cfg = SyncConfig::default();
    both_cfg.enabled = true;
    both_cfg.default_storage_mode = DefaultStorageMode::Both;
    assert!(queue_file_upload_if_needed(
        &db,
        FileKind::Resume,
        &resume.id,
        &resume_path,
        &both_cfg
    )
    .unwrap());

    let mut server_only_cfg = SyncConfig::default();
    server_only_cfg.enabled = true;
    server_only_cfg.default_storage_mode = DefaultStorageMode::ServerOnly;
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

    let mut online_cfg = SyncConfig::default();
    online_cfg.enabled = true;
    online_cfg.server_url = format!("http://{addr}");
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

#[test]
fn test_reparse_staged_resume_rejects_paths_outside_staging_dir() {
    use super::ensure_in_staging_dir;

    let dir = tempfile::tempdir().expect("tempdir");
    let outside = dir.path().join("outside.pdf");
    std::fs::write(&outside, b"fake pdf").unwrap();

    for path in [
        "/etc/passwd".to_string(),
        outside.to_string_lossy().into_owned(),
        dir.path()
            .join("..")
            .join("secret.pdf")
            .to_string_lossy()
            .into_owned(),
        "".to_string(),
    ] {
        let err = ensure_in_staging_dir(&path).expect_err("path outside staging dir must fail");
        assert_eq!(err, "Invalid or expired staged file reference");
    }
}

#[test]
fn test_save_text_file_sanitizes_filename() {
    use super::sanitize_save_filename;

    assert_eq!(sanitize_save_filename("export.csv"), "export.csv");
    assert_eq!(sanitize_save_filename("../../etc/passwd"), "passwd");
    assert_eq!(
        sanitize_save_filename("/tmp/nested/report.ics"),
        "report.ics"
    );
    assert_eq!(sanitize_save_filename(""), "export.txt");
    assert_eq!(sanitize_save_filename("/"), "export.txt");
    assert_eq!(sanitize_save_filename(".."), "export.txt");
    assert_eq!(sanitize_save_filename("."), "export.txt");
}

#[test]
fn test_candidate_search_and_talent_pool_limit_clamping() {
    use super::{clamp_candidate_limit, clamp_talent_pool_limit};

    assert_eq!(clamp_candidate_limit(None), None);
    assert_eq!(clamp_candidate_limit(Some(0)), Some(1));
    assert_eq!(clamp_candidate_limit(Some(25)), Some(25));
    assert_eq!(clamp_candidate_limit(Some(9999)), Some(500));

    assert_eq!(clamp_talent_pool_limit(None), 200);
    assert_eq!(clamp_talent_pool_limit(Some(0)), 1);
    assert_eq!(clamp_talent_pool_limit(Some(50)), 50);
    assert_eq!(clamp_talent_pool_limit(Some(9999)), 500);
}
