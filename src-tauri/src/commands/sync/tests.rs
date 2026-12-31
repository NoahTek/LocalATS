use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::thread;

use localats_core::db::Database;
use localats_core::models::{NewCandidateProfile, NewClient, NewJob};
use localats_core::services::storage::{compute_bytes_sha256, storage_blob_path, FileKind};

use crate::sync::client::SyncClient;
use crate::sync::config::{DefaultStorageMode, TokenUpdate};

use super::*;

fn spawn_capturing_mock_server(
    status_line: &str,
    content_type: &str,
    body: Vec<u8>,
) -> (String, thread::JoinHandle<String>) {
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
        let captured_headers = header_end
            .map(|end| String::from_utf8_lossy(&buf[..end]).into_owned())
            .unwrap_or_else(|| String::from_utf8_lossy(&buf).into_owned());
        let resp = format!(
            "HTTP/1.1 {status_line}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = stream.write_all(resp.as_bytes());
        let _ = stream.write_all(&body);
        let _ = stream.flush();
        captured_headers
    });

    (format!("http://{addr}"), handle)
}

fn spawn_mock_server(
    status_line: &str,
    content_type: &str,
    body: Vec<u8>,
) -> (String, thread::JoinHandle<()>) {
    let (url, handle) = spawn_capturing_mock_server(status_line, content_type, body);
    let unit_handle = thread::spawn(move || {
        let _ = handle.join().expect("mock server thread");
    });
    (url, unit_handle)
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

    let res = run_bulk_remove_local_in_dirs(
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
        dir.path(),
        dir.path(),
    )
    .unwrap();

    assert_eq!(res.succeeded, vec![att_id.clone()]);
    assert!(!att_path.exists());
    assert!(resume_path.exists());
    assert_eq!(res.failed.len(), 2);
    assert!(res.failed[0].error.contains("no remote copy"));
    assert!(res.failed[1].error.contains("not found"));

    // Re-running on the already-removed attachment skips it.
    let res2 = run_bulk_remove_local_in_dirs(
        &db,
        &[BulkFileRef {
            kind: FileKind::JobAttachment,
            id: att_id,
        }],
        dir.path(),
        dir.path(),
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

    let (del_url, del_handle) = spawn_capturing_mock_server(
        "200 OK",
        "application/json",
        br#"{"deleted":true}"#.to_vec(),
    );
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
    let del_req = del_handle.join().unwrap();
    let first_line = del_req.lines().next().unwrap_or_default();
    assert_eq!(
        first_line,
        format!("DELETE /api/storage/files/resume/{resume_id} HTTP/1.1")
    );
    let sha_header = del_req.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        k.eq_ignore_ascii_case("X-LocalATS-Local-Sha256")
            .then(|| v.trim().to_ascii_lowercase())
    });
    assert_eq!(sha_header.as_deref(), Some(resume_sha.as_str()));

    assert_eq!(rm_res.succeeded, vec![resume_id]);
    assert_eq!(rm_res.failed.len(), 1);
    assert!(rm_res.failed[0].error.contains("no local copy"));
}

#[test]
fn bulk_remove_remote_refuses_when_local_file_missing_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let (db, resume_id, resume_path, _, _) = seed_with_files(dir.path());
    let bytes = fs::read(&resume_path).unwrap();
    let sha = compute_bytes_sha256(&bytes);

    db.mark_file_uploaded(FileKind::Resume, &resume_id, &sha, "2026-01-01T00:00:00Z")
        .unwrap();
    // Keep has_local = 1 in SQLite, but remove the file from disk.
    fs::remove_file(&resume_path).unwrap();

    let client = SyncClient::new("http://127.0.0.1:9", None).unwrap();
    let rm_res = tauri::async_runtime::block_on(run_bulk_remove_remote(
        &db,
        &client,
        &[BulkFileRef {
            kind: FileKind::Resume,
            id: resume_id,
        }],
    ))
    .unwrap();

    assert!(rm_res.succeeded.is_empty());
    assert_eq!(rm_res.failed.len(), 1);
    assert!(rm_res.failed[0].error.contains("local file is missing"));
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

    let (url, handle) = spawn_mock_server("200 OK", "application/octet-stream", payload.clone());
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

fn spawn_mock_server_sequence(
    responses: Vec<(&str, &str, Vec<u8>)>,
) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = listener.local_addr().expect("addr");
    let owned: Vec<(String, String, Vec<u8>)> = responses
        .into_iter()
        .map(|(s, c, b)| (s.to_string(), c.to_string(), b))
        .collect();

    let handle = thread::spawn(move || {
        for (status_line, content_type, body) in owned {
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
        }
    });

    (format!("http://{addr}"), handle)
}

#[test]
fn repair_downloads_missing_local_file() {
    let dir = tempfile::tempdir().unwrap();
    let resume_dir = dir.path().join("resumes");
    let att_dir = dir.path().join("attachments");
    fs::create_dir_all(&resume_dir).unwrap();
    fs::create_dir_all(&att_dir).unwrap();

    let (db, resume_id, resume_path, att_id, att_path) = seed_with_files(dir.path());
    // Keep attachment present at expected blob path so only resume is missing.
    let att_blob = storage_blob_path(&att_dir, FileKind::JobAttachment, &att_id, "jd.txt");
    fs::copy(&att_path, &att_blob).unwrap();

    // Remove local resume file so local audit flags it as missing.
    let resume_bytes = b"grace resume bytes".to_vec();
    let resume_sha = compute_bytes_sha256(&resume_bytes);
    db.mark_file_uploaded(
        FileKind::Resume,
        &resume_id,
        &resume_sha,
        "2026-12-24T10:00:00Z",
    )
    .unwrap();
    fs::remove_file(&resume_path).unwrap();

    let (url, handle) =
        spawn_mock_server("200 OK", "application/octet-stream", resume_bytes.clone());
    let client = SyncClient::new(&url, None).unwrap();

    let report = tauri::async_runtime::block_on(run_storage_repair(
        &db,
        &client,
        &resume_dir,
        &att_dir,
        "local",
        false,
    ))
    .unwrap();
    handle.join().unwrap();

    assert_eq!(report.repaired.len(), 1);
    assert_eq!(report.repaired[0].action, "download_from_server");
    assert_eq!(report.repaired[0].id.as_deref(), Some(resume_id.as_str()));
    assert!(report.unrepairable.is_empty());
    assert!(report.failed.is_empty());

    let expected_path = storage_blob_path(&resume_dir, FileKind::Resume, &resume_id, "grace.pdf");
    assert!(expected_path.exists());
    assert_eq!(fs::read(&expected_path).unwrap(), resume_bytes);
}

#[test]
fn repair_uploads_missing_server_file() {
    let dir = tempfile::tempdir().unwrap();
    let resume_dir = dir.path().join("resumes");
    let att_dir = dir.path().join("attachments");
    fs::create_dir_all(&resume_dir).unwrap();
    fs::create_dir_all(&att_dir).unwrap();

    let (db, resume_id, resume_path, _att_id, _att_path) = seed_with_files(dir.path());
    let resume_bytes = b"grace resume bytes".to_vec();
    let resume_sha = compute_bytes_sha256(&resume_bytes);

    let resume_blob = storage_blob_path(&resume_dir, FileKind::Resume, &resume_id, "grace.pdf");
    fs::copy(&resume_path, &resume_blob).unwrap();

    let server_audit_body = serde_json::json!({
        "scope": "server",
        "present_count": 0,
        "missing_count": 1,
        "mismatch_count": 0,
        "orphaned_count": 0,
        "entries": [{
            "id": resume_id,
            "kind": "resume",
            "file_name": "grace.pdf",
            "parent_id": "cand-1",
            "parent_label": "Grace Hopper",
            "status": "missing",
            "expected_size": resume_bytes.len(),
            "actual_size": null,
            "expected_sha256": resume_sha,
            "actual_sha256": null,
            "resolved_path": format!("/server/resumes/{resume_id}_grace.pdf")
        }],
        "orphaned_files": []
    })
    .to_string();

    let upload_body = serde_json::json!({
        "id": resume_id,
        "kind": "resume",
        "sha256": resume_sha,
        "file_size": resume_bytes.len(),
        "verified_at": "2026-12-24T12:05:00Z"
    })
    .to_string();

    let (url, handle) = spawn_mock_server_sequence(vec![
        ("200 OK", "application/json", server_audit_body.into_bytes()),
        ("200 OK", "application/json", upload_body.into_bytes()),
    ]);
    let client = SyncClient::new(&url, None).unwrap();

    let report = tauri::async_runtime::block_on(run_storage_repair(
        &db,
        &client,
        &resume_dir,
        &att_dir,
        "server",
        false,
    ))
    .unwrap();
    handle.join().unwrap();

    assert_eq!(report.repaired.len(), 1);
    assert_eq!(report.repaired[0].action, "upload_from_local");
    assert_eq!(report.repaired[0].id.as_deref(), Some(resume_id.as_str()));
    assert!(report.unrepairable.is_empty());
    assert!(report.failed.is_empty());
}

#[test]
fn repair_marks_double_missing_file_unrepairable() {
    let dir = tempfile::tempdir().unwrap();
    let resume_dir = dir.path().join("resumes");
    let att_dir = dir.path().join("attachments");
    fs::create_dir_all(&resume_dir).unwrap();
    fs::create_dir_all(&att_dir).unwrap();

    let (db, resume_id, resume_path, att_id, att_path) = seed_with_files(dir.path());
    let att_blob = storage_blob_path(&att_dir, FileKind::JobAttachment, &att_id, "jd.txt");
    fs::copy(&att_path, &att_blob).unwrap();

    // Delete resume locally and return 404 from server.
    fs::remove_file(&resume_path).unwrap();

    let (url, handle) = spawn_mock_server(
        "404 Not Found",
        "application/json",
        br#"{"error":"not found"}"#.to_vec(),
    );
    let client = SyncClient::new(&url, None).unwrap();

    let report = tauri::async_runtime::block_on(run_storage_repair(
        &db,
        &client,
        &resume_dir,
        &att_dir,
        "local",
        false,
    ))
    .unwrap();
    handle.join().unwrap();

    assert!(report.repaired.is_empty());
    assert_eq!(report.unrepairable.len(), 1);
    assert_eq!(
        report.unrepairable[0].id.as_deref(),
        Some(resume_id.as_str())
    );
    assert_eq!(report.unrepairable[0].action, "download_from_server");
    assert!(report.failed.is_empty());
    // Record remains intact in DB.
    assert!(db
        .list_storage_items(None, None)
        .unwrap()
        .iter()
        .any(|i| i.id == resume_id));
}

#[test]
fn repair_handles_local_orphans_based_on_flag() {
    let dir = tempfile::tempdir().unwrap();
    let resume_dir = dir.path().join("resumes");
    let att_dir = dir.path().join("attachments");
    fs::create_dir_all(&resume_dir).unwrap();
    fs::create_dir_all(&att_dir).unwrap();

    let (db, resume_id, resume_path, att_id, att_path) = seed_with_files(dir.path());
    fs::copy(
        &resume_path,
        storage_blob_path(&resume_dir, FileKind::Resume, &resume_id, "grace.pdf"),
    )
    .unwrap();
    fs::copy(
        &att_path,
        storage_blob_path(&att_dir, FileKind::JobAttachment, &att_id, "jd.txt"),
    )
    .unwrap();

    let orphan_path = resume_dir.join("stray_orphan.pdf");
    fs::write(&orphan_path, b"orphan data").unwrap();

    let client = SyncClient::new("http://127.0.0.1:9", None).unwrap();

    // delete_orphans == false: orphan is skipped and left on disk.
    let report_skip = tauri::async_runtime::block_on(run_storage_repair(
        &db,
        &client,
        &resume_dir,
        &att_dir,
        "local",
        false,
    ))
    .unwrap();
    assert!(report_skip.repaired.is_empty());
    assert_eq!(report_skip.skipped.len(), 1);
    assert_eq!(report_skip.skipped[0].file_name, "stray_orphan.pdf");
    assert!(orphan_path.exists());

    // delete_orphans == true: orphan is deleted and placed in repaired.
    let report_del = tauri::async_runtime::block_on(run_storage_repair(
        &db,
        &client,
        &resume_dir,
        &att_dir,
        "local",
        true,
    ))
    .unwrap();
    assert_eq!(report_del.repaired.len(), 1);
    assert_eq!(report_del.repaired[0].file_name, "stray_orphan.pdf");
    assert!(report_del.skipped.is_empty());
    assert!(!orphan_path.exists());
}

#[test]
fn should_reuse_stored_token_only_on_matching_normalized_url() {
    assert!(should_reuse_stored_token(
        Some("https://ats.example.com"),
        "https://ats.example.com"
    ));
    assert!(should_reuse_stored_token(
        Some("https://ats.example.com/"),
        "  https://ats.example.com///  "
    ));
    assert!(!should_reuse_stored_token(
        Some("https://ats.example.com"),
        "https://evil.example.com"
    ));
    assert!(!should_reuse_stored_token(
        Some("https://ats.example.com"),
        "https://ats.example.com:8443"
    ));
    assert!(!should_reuse_stored_token(
        Some("https://ats.example.com"),
        ""
    ));
    assert!(!should_reuse_stored_token(Some(""), ""));
    assert!(!should_reuse_stored_token(None, "https://ats.example.com"));
}

#[test]
fn save_sync_config_rejects_non_loopback_http_and_invalid_interval() {
    use crate::sync::config::{MAX_SYNC_INTERVAL_SECS, MIN_SYNC_INTERVAL_SECS};

    let make_req = |url: &str, interval: u64| SaveSyncConfigRequest {
        enabled: true,
        server_url: url.to_string(),
        auth_token: None,
        clear_auth_token: None,
        device_id: None,
        sync_interval_secs: interval,
        default_storage_mode: DefaultStorageMode::Both,
    };

    // Non-loopback plain HTTP must be rejected by save_sync_config validation.
    let err = prepare_save_sync_config(&make_req("http://ats.example.com:8080", 60))
        .expect_err("non-loopback plain HTTP must be rejected");
    assert!(
        err.contains("non-loopback plain HTTP"),
        "unexpected error: {err}"
    );

    // Loopback HTTP and HTTPS are allowed.
    for url in [
        "  http://127.0.0.1:8080  ",
        "http://localhost:3131",
        "http://[::1]:3131",
        "https://ats.example.com",
        "",
    ] {
        assert!(
            prepare_save_sync_config(&make_req(url, 60)).is_ok(),
            "expected valid URL: {url}"
        );
    }

    // Invalid intervals are rejected.
    assert!(prepare_save_sync_config(&make_req(
        "https://ats.example.com",
        MIN_SYNC_INTERVAL_SECS - 1
    ))
    .is_err());
    assert!(prepare_save_sync_config(&make_req(
        "https://ats.example.com",
        MAX_SYNC_INTERVAL_SECS + 1
    ))
    .is_err());
}

#[test]
fn save_sync_config_resolves_token_update_modes() {
    let base = |auth_token: Option<&str>, clear_auth_token: Option<bool>| SaveSyncConfigRequest {
        enabled: true,
        server_url: "  https://ats.example.com  ".to_string(),
        auth_token: auth_token.map(str::to_string),
        clear_auth_token,
        device_id: None,
        sync_interval_secs: 60,
        default_storage_mode: DefaultStorageMode::Both,
    };

    let req_clear = base(Some("ignored"), Some(true));
    let (url, update) = prepare_save_sync_config(&req_clear).unwrap();
    assert_eq!(url, "https://ats.example.com");
    assert!(matches!(update, TokenUpdate::Clear));

    let req_set = base(Some("  new-token  "), Some(false));
    let (_, update) = prepare_save_sync_config(&req_set).unwrap();
    assert!(matches!(update, TokenUpdate::Set("new-token")));

    let req_keep_none = base(None, None);
    let (_, update) = prepare_save_sync_config(&req_keep_none).unwrap();
    assert!(matches!(update, TokenUpdate::Keep));

    let req_keep_ws = base(Some("   "), Some(false));
    let (_, update) = prepare_save_sync_config(&req_keep_ws).unwrap();
    assert!(matches!(update, TokenUpdate::Keep));
}
