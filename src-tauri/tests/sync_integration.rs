use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use localats_core::db::Database;
use localats_core::models::sync::{SyncChange, SyncPushRequest, SyncTable};
use localats_core::services::storage::{compute_bytes_sha256, FileKind};
use localats_desktop_lib::sync::client::SyncClient;
use localats_desktop_lib::sync::config::{
    clamp_sync_interval_secs, validate_sync_config_inputs, DefaultStorageMode, SyncConfig,
    MAX_SYNC_INTERVAL_SECS, MIN_SYNC_INTERVAL_SECS,
};
use localats_desktop_lib::sync::worker::SyncManager;
use serde_json::{json, Map, Value};
use tempfile::tempdir;

struct RecordedRequest {
    method: String,
    path: String,
    authorization: Option<String>,
    body: String,
}

struct MockServer {
    base_url: String,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    _handle: thread::JoinHandle<()>,
}

impl MockServer {
    fn start(
        expected_requests: usize,
        responder: impl Fn(&str, &str, &str) -> (u16, &'static str, String) + Send + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
        let addr = listener.local_addr().expect("listener local_addr");
        let base_url = format!("http://{addr}");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let reqs_clone = Arc::clone(&requests);

        let handle = thread::spawn(move || {
            for _ in 0..expected_requests {
                let (mut stream, _) = match listener.accept() {
                    Ok(conn) => conn,
                    Err(_) => break,
                };
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]).to_string();

                let mut lines = raw.lines();
                let request_line = lines.next().unwrap_or("");
                let mut parts = request_line.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("").to_string();

                let mut authorization = None;
                for line in raw.lines().skip(1) {
                    if line.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.eq_ignore_ascii_case("authorization") {
                            authorization = Some(v.trim().to_string());
                        }
                    }
                }

                let body = raw
                    .split_once("\r\n\r\n")
                    .map(|(_, b)| b.to_string())
                    .unwrap_or_default();

                reqs_clone.lock().unwrap().push(RecordedRequest {
                    method: method.clone(),
                    path: path.clone(),
                    authorization,
                    body: body.clone(),
                });

                let (status, reason, resp_body) = responder(&method, &path, &body);
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });

        Self {
            base_url,
            requests,
            _handle: handle,
        }
    }
}

#[test]
fn sync_client_end_to_end_push_pull_and_auth_over_loopback() {
    let server = MockServer::start(3, |method, path, _body| {
        if method == "GET" && path == "/api/health" {
            return (200, "OK", json!({"status": "ok"}).to_string());
        }
        if method == "POST" && path == "/api/sync/push" {
            return (
                200,
                "OK",
                json!({
                    "accepted": 1,
                    "skipped": 0,
                    "conflicts": [],
                    "server_seq": 42
                })
                .to_string(),
            );
        }
        if method == "GET" && path.starts_with("/api/sync/pull") {
            return (
                200,
                "OK",
                json!({
                    "changes": [],
                    "next_seq": 42,
                    "server_seq": 42,
                    "has_more": false
                })
                .to_string(),
            );
        }
        (404, "Not Found", json!({"error": "not found"}).to_string())
    });

    let client = SyncClient::new(&server.base_url, Some("test-bearer-token".to_string())).unwrap();

    tauri::async_runtime::block_on(async {
        client.health_check().await.expect("health_check succeeds");

        let mut payload = Map::new();
        payload.insert("name".to_string(), Value::String("Acme".to_string()));

        let push_req = SyncPushRequest {
            device_id: Some("device-1".to_string()),
            changes: vec![SyncChange {
                table: SyncTable::Clients,
                id: "c-1".to_string(),
                payload,
                updated_at: "2026-01-01T00:00:00Z".to_string(),
                deleted_at: None,
                sync_seq: 1,
                origin_device_id: Some("device-1".to_string()),
            }],
        };
        let push_res = client
            .push_changes(&push_req)
            .await
            .expect("push_changes succeeds");
        assert_eq!(push_res.accepted, 1);
        assert_eq!(push_res.server_seq, 42);
        assert!(push_res.conflicts.is_empty());

        let pull_res = client
            .pull_changes(0, 100)
            .await
            .expect("pull_changes succeeds");
        assert_eq!(pull_res.server_seq, 42);
        assert!(!pull_res.has_more);
        assert!(pull_res.changes.is_empty());
    });

    let recorded = server.requests.lock().unwrap();
    assert_eq!(recorded.len(), 3);
    assert_eq!(recorded[0].method, "GET");
    assert_eq!(recorded[0].path, "/api/health");
    assert_eq!(recorded[1].method, "POST");
    assert_eq!(recorded[1].path, "/api/sync/push");
    assert_eq!(
        recorded[1].authorization.as_deref(),
        Some("Bearer test-bearer-token")
    );
    assert!(recorded[1].body.contains("Acme"));
    assert_eq!(recorded[2].method, "GET");
    assert!(recorded[2].path.starts_with("/api/sync/pull?since_seq=0"));
}

#[test]
fn sync_client_reports_unauthorized_error_on_401() {
    let server = MockServer::start(1, |_method, _path, _body| {
        (
            401,
            "Unauthorized",
            json!({"error": "bad token"}).to_string(),
        )
    });

    let client = SyncClient::new(&server.base_url, Some("wrong-token".to_string())).unwrap();
    let err = tauri::async_runtime::block_on(async { client.pull_changes(0, 10).await })
        .expect_err("401 should fail pull_changes");
    let msg = err.to_string();
    assert!(
        msg.contains("401") || msg.to_lowercase().contains("unauthorized"),
        "unexpected error message: {msg}"
    );
}

#[test]
fn sync_config_validation_and_interval_clamping() {
    assert_eq!(clamp_sync_interval_secs(0), 0);
    assert_eq!(clamp_sync_interval_secs(1), 1);
    assert!(
        validate_sync_config_inputs("http://127.0.0.1:8080", MIN_SYNC_INTERVAL_SECS - 1).is_err()
    );
    assert_eq!(
        clamp_sync_interval_secs(MAX_SYNC_INTERVAL_SECS + 500),
        MAX_SYNC_INTERVAL_SECS
    );
    assert_eq!(clamp_sync_interval_secs(60), 60);

    assert!(validate_sync_config_inputs("http://127.0.0.1:8080", 60).is_ok());
    assert!(validate_sync_config_inputs("not-a-url", 60).is_err());

    let cfg = SyncConfig {
        enabled: true,
        server_url: "http://127.0.0.1:9999".to_string(),
        auth_token: Some("secret-token".to_string()),
        device_id: "device-test".to_string(),
        sync_interval_secs: 30,
        default_storage_mode: DefaultStorageMode::Both,
        last_sync_seq: 10,
        last_synced_at: Some("2026-01-01T00:00:00Z".to_string()),
    };
    let serialized = serde_json::to_string(&cfg).expect("serialize SyncConfig");
    let roundtrip: SyncConfig = serde_json::from_str(&serialized).expect("deserialize SyncConfig");
    assert_eq!(roundtrip.server_url, cfg.server_url);
    assert_eq!(roundtrip.device_id, cfg.device_id);
    assert_eq!(roundtrip.last_sync_seq, cfg.last_sync_seq);
}

#[test]
fn sync_manager_and_db_isolation_smoke() {
    let dir = tempdir().expect("create tempdir");
    let db = Database::open(dir.path().join("test.db")).expect("open temp db");
    assert_eq!(db.get_last_pull_seq().expect("get seq"), 0);

    let manager = SyncManager::new();
    assert!(!manager.is_shutting_down());
    assert_eq!(manager.status().server_seq, 0);
    manager.shutdown();
    assert!(manager.is_shutting_down());
}

fn spawn_raw_server(
    expected_requests: usize,
    responder: impl Fn(&str, &str, Option<&str>) -> (String, String, Vec<u8>) + Send + 'static,
) -> (
    String,
    Arc<Mutex<Vec<RecordedRequest>>>,
    thread::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback listener");
    let addr = listener.local_addr().expect("listener local_addr");
    let base_url = format!("http://{addr}");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let reqs_clone = Arc::clone(&requests);

    let handle = thread::spawn(move || {
        for _ in 0..expected_requests {
            let (mut stream, _) = match listener.accept() {
                Ok(conn) => conn,
                Err(_) => break,
            };
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut header_end = None;
            let mut content_len = 0usize;
            loop {
                let n = match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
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

            let header_text = header_end
                .map(|end| String::from_utf8_lossy(&buf[..end]).into_owned())
                .unwrap_or_else(|| String::from_utf8_lossy(&buf).into_owned());
            let mut lines = header_text.lines();
            let request_line = lines.next().unwrap_or("");
            let mut parts = request_line.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            let authorization = lines.find_map(|line| {
                let (k, v) = line.split_once(':')?;
                k.eq_ignore_ascii_case("authorization")
                    .then(|| v.trim().to_string())
            });
            let body = header_end
                .map(|end| String::from_utf8_lossy(&buf[end..]).into_owned())
                .unwrap_or_default();

            reqs_clone.lock().unwrap().push(RecordedRequest {
                method: method.clone(),
                path: path.clone(),
                authorization: authorization.clone(),
                body,
            });

            let (status_line, extra_headers, resp_body) =
                responder(&method, &path, authorization.as_deref());
            let resp_headers = format!(
                "HTTP/1.1 {status_line}\r\n{extra_headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
                resp_body.len()
            );
            let _ = stream.write_all(resp_headers.as_bytes());
            let _ = stream.write_all(&resp_body);
            let _ = stream.flush();
        }
    });

    (base_url, requests, handle)
}

#[test]
fn sync_client_upload_file_verifies_sha256_and_rejects_mismatch() {
    let dir = tempdir().expect("create tempdir");
    let file_path = dir.path().join("resume.pdf");
    let payload = b"integration test resume bytes";
    fs::write(&file_path, payload).expect("write resume");
    let expected_sha = compute_bytes_sha256(payload);
    let expected_sha_resp = expected_sha.clone();

    let (base_url, requests, handle) = spawn_raw_server(2, move |method, path, _auth| {
        if method == "PUT" && path == "/api/storage/files/resume/res-ok" {
            let body = json!({
                "id": "res-ok",
                "kind": "resume",
                "sha256": expected_sha_resp,
                "file_size": payload.len(),
                "verified_at": "2026-12-31T00:00:00Z"
            })
            .to_string()
            .into_bytes();
            return (
                "200 OK".to_string(),
                "Content-Type: application/json\r\n".to_string(),
                body,
            );
        }
        let body = json!({
            "id": "res-bad",
            "kind": "resume",
            "sha256": "0000000000000000000000000000000000000000000000000000000000000000",
            "file_size": payload.len(),
            "verified_at": "2026-12-31T00:00:00Z"
        })
        .to_string()
        .into_bytes();
        (
            "200 OK".to_string(),
            "Content-Type: application/json\r\n".to_string(),
            body,
        )
    });

    let client = SyncClient::new(&base_url, Some("upload-tok".to_string())).expect("client");
    tauri::async_runtime::block_on(async {
        let ok = client
            .upload_file(FileKind::Resume, "res-ok", &file_path, &expected_sha)
            .await
            .expect("matching sha256 upload succeeds");
        assert_eq!(ok.sha256, expected_sha);

        let err = client
            .upload_file(FileKind::Resume, "res-bad", &file_path, &expected_sha)
            .await
            .expect_err("mismatched sha256 upload must fail");
        assert!(
            err.to_string().contains("SHA-256 mismatch"),
            "unexpected error: {err}"
        );
    });
    handle.join().expect("server thread");

    let recorded = requests.lock().unwrap();
    assert_eq!(recorded.len(), 2);
    assert_eq!(
        recorded[0].authorization.as_deref(),
        Some("Bearer upload-tok")
    );
    assert_eq!(recorded[0].method, "PUT");
    assert_eq!(recorded[0].path, "/api/storage/files/resume/res-ok");
    assert_eq!(recorded[1].path, "/api/storage/files/resume/res-bad");
}

#[test]
fn sync_client_download_file_writes_atomically_and_verifies_sha256() {
    let dir = tempdir().expect("create tempdir");
    let dest = dir.path().join("downloads").join("job_desc.pdf");
    let payload = b"integration download payload bytes".to_vec();
    let expected_sha = compute_bytes_sha256(&payload);
    let resp_payload = payload.clone();

    let (base_url, requests, handle) = spawn_raw_server(1, move |_method, _path, _auth| {
        (
            "200 OK".to_string(),
            "Content-Type: application/octet-stream\r\n".to_string(),
            resp_payload.clone(),
        )
    });

    let client = SyncClient::new(&base_url, Some("dl-tok".to_string())).expect("client");
    let written = tauri::async_runtime::block_on(client.download_file(
        FileKind::JobAttachment,
        "att-ok",
        &dest,
    ))
    .expect("download_file succeeds");
    handle.join().expect("server thread");

    assert_eq!(written, payload.len() as u64);
    let downloaded = fs::read(&dest).expect("read downloaded file");
    assert_eq!(downloaded, payload);
    assert_eq!(compute_bytes_sha256(&downloaded), expected_sha);

    let entries: Vec<_> = fs::read_dir(dest.parent().unwrap())
        .expect("read_dir")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["job_desc.pdf".to_string()]);

    let recorded = requests.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].method, "GET");
    assert_eq!(recorded[0].path, "/api/storage/files/job_attachment/att-ok");
    assert_eq!(recorded[0].authorization.as_deref(), Some("Bearer dl-tok"));
}

#[test]
fn sync_client_refuses_redirects_with_policy_none() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    let target_listener = TcpListener::bind("127.0.0.1:0").expect("bind redirect target");
    let target_addr = target_listener.local_addr().expect("target local_addr");
    target_listener
        .set_nonblocking(true)
        .expect("set target nonblocking");
    let stop_target = Arc::new(AtomicBool::new(false));
    let target_hits = Arc::new(AtomicUsize::new(0));
    let stop_clone = Arc::clone(&stop_target);
    let hits_clone = Arc::clone(&target_hits);
    let target_handle = thread::spawn(move || {
        while !stop_clone.load(Ordering::Relaxed) {
            match target_listener.accept() {
                Ok((mut stream, _)) => {
                    hits_clone.fetch_add(1, Ordering::SeqCst);
                    let _ = stream.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    );
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let location_header = format!("Location: http://{target_addr}/leaked\r\n");
    let (base_url, requests, handle) = spawn_raw_server(3, move |_method, _path, _auth| {
        ("302 Found".to_string(), location_header.clone(), Vec::new())
    });

    let dir = tempdir().expect("create tempdir");
    let upload_path = dir.path().join("upload.pdf");
    let payload = b"secret resume";
    fs::write(&upload_path, payload).expect("write upload file");
    let sha = compute_bytes_sha256(payload);
    let download_dest = dir.path().join("should_not_exist.pdf");

    let client = SyncClient::new(&base_url, Some("secret-bearer".to_string())).expect("client");
    tauri::async_runtime::block_on(async {
        let health_err = client
            .health_check()
            .await
            .expect_err("health_check must refuse 302 redirect");
        assert!(
            health_err.to_string().contains("302"),
            "unexpected health_check redirect error: {health_err}"
        );

        let upload_err = client
            .upload_file(FileKind::Resume, "res-redir", &upload_path, &sha)
            .await
            .expect_err("upload_file must refuse 302 redirect");
        assert!(
            upload_err.to_string().contains("302"),
            "unexpected upload_file redirect error: {upload_err}"
        );

        let dl_err = client
            .download_file(FileKind::Resume, "res-redir", &download_dest)
            .await
            .expect_err("download_file must refuse 302 redirect");
        assert!(
            dl_err.to_string().contains("302"),
            "unexpected download_file redirect error: {dl_err}"
        );
    });

    handle.join().expect("redirect server thread");
    stop_target.store(true, Ordering::Relaxed);
    target_handle.join().expect("target server thread");

    assert_eq!(requests.lock().unwrap().len(), 3);
    assert_eq!(
        target_hits.load(Ordering::SeqCst),
        0,
        "SyncClient must never follow redirects (Policy::none)"
    );
    assert!(!download_dest.exists());
}
