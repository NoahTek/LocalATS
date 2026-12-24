use tokio::sync::{Mutex, MutexGuard};

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use localats_core::db::Database;
use localats_core::models::sync::{
    SyncChange, SyncPullResponse, SyncPushRequest, SyncPushResult, SyncStatusInfo, SyncTable,
};
use localats_core::seed::seed_sample_data_if_empty;
use localats_core::services::ats::get_candidate_details;
use localats_core::services::storage::{
    compute_bytes_sha256, FileKind, StorageItem, StorageSummary,
};
use serde_json::{json, Map, Value};
use tempfile::TempDir;
use tower::ServiceExt;

use localats_server::{build_router, ServerState};

static DATA_DIR_LOCK: Mutex<()> = Mutex::const_new(());

struct EnvVarGuard {
    key: &'static str,
    prev: Option<std::ffi::OsString>,
    _lock: MutexGuard<'static, ()>,
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        if let Some(val) = self.prev.take() {
            std::env::set_var(self.key, val);
        } else {
            std::env::remove_var(self.key);
        }
    }
}

async fn setup_test_app(
    auth_token: Option<&str>,
    loopback_only: bool,
) -> (axum::Router, Database, TempDir, EnvVarGuard) {
    let lock = DATA_DIR_LOCK.lock().await;
    let prev = std::env::var_os("LOCALATS_DATA_DIR");
    let dir = tempfile::tempdir().expect("tempdir");
    std::env::set_var("LOCALATS_DATA_DIR", dir.path());
    let guard = EnvVarGuard {
        key: "LOCALATS_DATA_DIR",
        prev,
        _lock: lock,
    };

    let db = Database::open_in_memory().expect("in-memory db");
    seed_sample_data_if_empty(&db).expect("seed");
    let app = build_router(ServerState {
        db: db.clone(),
        auth_token: auth_token.map(str::to_string),
        loopback_only,
    });
    (app, db, dir, guard)
}

fn client_change(
    id: &str,
    name: &str,
    updated_at: &str,
    deleted_at: Option<&str>,
) -> SyncChange {
    let mut payload = Map::new();
    payload.insert("id".to_string(), Value::String(id.to_string()));
    payload.insert("name".to_string(), Value::String(name.to_string()));
    payload.insert("status".to_string(), Value::String("active".to_string()));
    payload.insert("created_at".to_string(), Value::String(updated_at.to_string()));
    payload.insert("updated_at".to_string(), Value::String(updated_at.to_string()));
    if let Some(del) = deleted_at {
        payload.insert("deleted_at".to_string(), Value::String(del.to_string()));
    } else {
        payload.insert("deleted_at".to_string(), Value::Null);
    }

    SyncChange {
        table: SyncTable::Clients,
        id: id.to_string(),
        payload,
        updated_at: updated_at.to_string(),
        deleted_at: deleted_at.map(str::to_string),
        sync_seq: 0,
        origin_device_id: Some("test-device".to_string()),
    }
}

fn find_seeded_resume_id(db: &Database) -> String {
    let candidates = db.list_candidate_profiles(None).expect("list candidates");
    candidates
        .iter()
        .find_map(|c| {
            get_candidate_details(db, &c.id)
                .expect("get details")
                .and_then(|d| d.resumes.first().map(|r| r.id.clone()))
        })
        .expect("seeded candidate with resume")
}

#[tokio::test]
async fn test_sync_and_storage_auth_enforcement() {
    let (app, _db, _dir, _guard) = setup_test_app(Some("sync-secret"), false).await;

    // Unauthenticated non-loopback requests are rejected with 401
    for uri in ["/api/sync/status", "/api/storage/summary"] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header(header::HOST, "sync.example.com")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "expected 401 for {uri}");
    }

    // Authenticated requests succeed
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/sync/status")
                .header(header::HOST, "sync.example.com")
                .header(header::AUTHORIZATION, "Bearer sync-secret")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let _status: SyncStatusInfo = serde_json::from_slice(&body).unwrap();

    let res = app
        .oneshot(
            Request::builder()
                .uri("/api/storage/summary")
                .header(header::HOST, "sync.example.com")
                .header(header::AUTHORIZATION, "Bearer sync-secret")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let _summary: StorageSummary = serde_json::from_slice(&body).unwrap();
}

#[tokio::test]
async fn test_sync_push_pull_round_trip_and_lww() {
    let (app, _db, _dir, _guard) = setup_test_app(None, true).await;

    let client_id = "sync-test-client-1";
    let push_initial = SyncPushRequest {
        device_id: Some("device-a".to_string()),
        changes: vec![client_change(
            client_id,
            "Acme Sync v1",
            "2026-01-01T10:00:00.000000Z",
            None,
        )],
    };

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/sync/push")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&push_initial).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let push_res: SyncPushResult = serde_json::from_slice(&body).unwrap();
    assert_eq!(push_res.accepted, 1);
    assert_eq!(push_res.skipped, 0);
    assert!(push_res.server_seq > 0);

    // Pull returns the pushed change
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/sync/pull?since_seq=0")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let pull_res: SyncPullResponse = serde_json::from_slice(&body).unwrap();
    let found = pull_res
        .changes
        .iter()
        .find(|c| c.table == SyncTable::Clients && c.id == client_id)
        .expect("pushed client in pull response");
    assert_eq!(found.payload.get("name"), Some(&json!("Acme Sync v1")));

    // Older write is skipped (LWW conflict)
    let push_stale = SyncPushRequest {
        device_id: Some("device-b".to_string()),
        changes: vec![client_change(
            client_id,
            "Acme Stale",
            "2025-12-31T23:59:59.000000Z",
            None,
        )],
    };
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/sync/push")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&push_stale).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let stale_res: SyncPushResult = serde_json::from_slice(&body).unwrap();
    assert_eq!(stale_res.accepted, 0);
    assert_eq!(stale_res.skipped, 1);

    // Newer write is accepted
    let push_newer = SyncPushRequest {
        device_id: Some("device-b".to_string()),
        changes: vec![client_change(
            client_id,
            "Acme Sync v2",
            "2026-01-01T12:00:00.000000Z",
            None,
        )],
    };
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/sync/push")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&push_newer).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let newer_res: SyncPushResult = serde_json::from_slice(&body).unwrap();
    assert_eq!(newer_res.accepted, 1);
    assert_eq!(newer_res.skipped, 0);

    let res = app
        .oneshot(
            Request::builder()
                .uri("/api/sync/pull?since_seq=0")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let pull_after: SyncPullResponse = serde_json::from_slice(&body).unwrap();
    let updated = pull_after
        .changes
        .iter()
        .find(|c| c.table == SyncTable::Clients && c.id == client_id)
        .expect("updated client in pull response");
    assert_eq!(updated.payload.get("name"), Some(&json!("Acme Sync v2")));
}

#[tokio::test]
async fn test_sync_soft_delete_tombstone_propagation() {
    let (app, _db, _dir, _guard) = setup_test_app(None, true).await;

    let client_id = "sync-tombstone-client";
    let create_req = SyncPushRequest {
        device_id: Some("device-a".to_string()),
        changes: vec![client_change(
            client_id,
            "Ephemeral Client",
            "2026-01-02T08:00:00.000000Z",
            None,
        )],
    };
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/sync/push")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&create_req).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let create_res: SyncPushResult = serde_json::from_slice(&body).unwrap();
    assert_eq!(create_res.accepted, 1);

    let tombstone_ts = "2026-01-02T09:00:00.000000Z";
    let delete_req = SyncPushRequest {
        device_id: Some("device-a".to_string()),
        changes: vec![client_change(
            client_id,
            "Ephemeral Client",
            tombstone_ts,
            Some(tombstone_ts),
        )],
    };
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/sync/push")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&delete_req).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let del_res: SyncPushResult = serde_json::from_slice(&body).unwrap();
    assert_eq!(del_res.accepted, 1);

    let res = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/sync/pull?since_seq={}", create_res.server_seq))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let pull_res: SyncPullResponse = serde_json::from_slice(&body).unwrap();
    let tombstone = pull_res
        .changes
        .iter()
        .find(|c| c.table == SyncTable::Clients && c.id == client_id)
        .expect("tombstone in pull response");
    assert_eq!(tombstone.deleted_at.as_deref(), Some(tombstone_ts));
}

#[tokio::test]
async fn test_storage_upload_download_items_and_summary() {
    let (app, db, _dir, _guard) = setup_test_app(None, true).await;
    let resume_id = find_seeded_resume_id(&db);
    let raw_bytes = b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\ntrailer\n<<>>\n%%EOF\n".to_vec();
    let expected_sha = compute_bytes_sha256(&raw_bytes);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::from(raw_bytes.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let upload: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(upload["id"].as_str(), Some(resume_id.as_str()));
    assert_eq!(upload["sha256"].as_str(), Some(expected_sha.as_str()));
    assert_eq!(upload["file_size"].as_i64(), Some(raw_bytes.len() as i64));

    // Items list reflects uploaded state and SHA-256
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/storage/items?kind=resume")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let items: Vec<StorageItem> = serde_json::from_slice(&body).unwrap();
    let item = items
        .iter()
        .find(|i| i.id == resume_id)
        .expect("uploaded resume in storage items");
    assert!(item.has_remote);
    assert_eq!(item.sha256.as_deref(), Some(expected_sha.as_str()));

    // Summary reflects uploaded item
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/storage/summary")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let summary: StorageSummary = serde_json::from_slice(&body).unwrap();
    assert!(summary.both_count + summary.server_only_count >= 1);

    // Download serves exact uploaded bytes
    let res = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let downloaded = res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(downloaded.as_ref(), raw_bytes.as_slice());
}

#[tokio::test]
async fn test_storage_delete_last_copy_guard() {
    let (app, db, _dir, _guard) = setup_test_app(None, true).await;
    let resume_id = find_seeded_resume_id(&db);
    let raw_bytes = b"sample resume bytes for delete guard test".to_vec();
    let expected_sha = compute_bytes_sha256(&raw_bytes);

    // Upload the resume so it exists remotely
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::from(raw_bytes.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Force has_local = 0 -> DELETE must return 409 Conflict (last-copy guard)
    db.mark_file_local_removed(FileKind::Resume, &resume_id)
        .expect("mark_file_local_removed");

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);

    // Restore has_local = 1 -> DELETE must succeed with 200 OK
    db.mark_file_local_present(
        FileKind::Resume,
        &resume_id,
        "dummy/path.pdf",
        raw_bytes.len() as i64,
        &expected_sha,
    )
    .expect("mark_file_local_present");

    let res = app
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let del: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(del["ok"], json!(true));
}
