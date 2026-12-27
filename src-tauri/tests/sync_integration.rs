use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use localats_core::db::Database;
use localats_core::models::sync::{SyncChange, SyncPushRequest, SyncTable};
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
