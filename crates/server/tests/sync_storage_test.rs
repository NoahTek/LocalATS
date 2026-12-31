mod common;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use localats_core::db::Database;
use localats_core::models::sync::{
    SyncChange, SyncPullResponse, SyncPushRequest, SyncPushResult, SyncStatusInfo, SyncTable,
};
use localats_core::services::ats::get_candidate_details;
use localats_core::services::storage::{
    compute_bytes_sha256, FileKind, StorageItem, StorageSummary,
};
use serde_json::{json, Map, Value};
use tower::ServiceExt;

use common::setup_test_app;

fn client_change(id: &str, name: &str, updated_at: &str, deleted_at: Option<&str>) -> SyncChange {
    let mut payload = Map::new();
    payload.insert("id".to_string(), Value::String(id.to_string()));
    payload.insert("name".to_string(), Value::String(name.to_string()));
    payload.insert("status".to_string(), Value::String("active".to_string()));
    payload.insert(
        "created_at".to_string(),
        Value::String(updated_at.to_string()),
    );
    payload.insert(
        "updated_at".to_string(),
        Value::String(updated_at.to_string()),
    );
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
        assert_eq!(
            res.status(),
            StatusCode::UNAUTHORIZED,
            "expected 401 for {uri}"
        );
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
                .uri(format!(
                    "/api/sync/pull?since_seq={}",
                    create_res.server_seq
                ))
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

fn find_two_seeded_resume_ids(db: &Database) -> (String, String) {
    let candidates = db.list_candidate_profiles(None).expect("list candidates");
    let mut ids = Vec::new();
    for c in &candidates {
        if let Some(d) = get_candidate_details(db, &c.id).expect("get details") {
            for r in d.resumes {
                ids.push(r.id);
                if ids.len() == 2 {
                    return (ids.remove(0), ids.remove(0));
                }
            }
        }
    }
    panic!("expected at least 2 seeded resumes, found {}", ids.len());
}

async fn push_via_http(app: &axum::Router, req: &SyncPushRequest) -> SyncPushResult {
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/sync/push")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(req).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

async fn pull_via_http(app: &axum::Router, since_seq: i64) -> SyncPullResponse {
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/sync/pull?since_seq={since_seq}"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn test_e2e_offline_desktop_edit_pushes_on_reconnect() {
    let (app, server_db, _dir, _guard) = setup_test_app(None, true).await;

    let desktop_db = Database::open_in_memory().expect("desktop db");

    // Offline edit on desktop creates client + job with UUIDv7 IDs and sync_seq = 0.
    let client = desktop_db
        .create_client(&localats_core::models::NewClient {
            name: "Offline Desktop Client".into(),
            website: Some("https://offline.example".into()),
            contact_name: Some("Maya".into()),
            contact_email: Some("maya@offline.example".into()),
            contact_phone: None,
            fee_percentage: Some(12.5),
            notes: Some("Created while offline".into()),
        })
        .expect("create offline client");
    let job = desktop_db
        .create_job(&localats_core::models::NewJob {
            client_id: client.id.clone(),
            title: "Offline Systems Engineer".into(),
            department: None,
            location: Some("Remote".into()),
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: Some("INR".into()),
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: Some("Created offline".into()),
            pipeline_stages: None,
            save_as_client_default: None,
        })
        .expect("create offline job");

    let dirty: Vec<SyncChange> = desktop_db
        .collect_dirty_changes(None)
        .expect("dirty changes")
        .into_iter()
        .filter(|c| c.table != SyncTable::CandidateSources)
        .collect();
    assert!(dirty.len() >= 2);
    assert!(desktop_db.count_pending_local_changes().unwrap() >= dirty.len());

    // Reconnect: push dirty changes to server via HTTP.
    let push_res = push_via_http(
        &app,
        &SyncPushRequest {
            device_id: Some("desktop-a".into()),
            changes: dirty.clone(),
        },
    )
    .await;
    assert_eq!(push_res.accepted, dirty.len());
    assert_eq!(push_res.skipped, 0);
    assert!(push_res.conflicts.is_empty());

    // Server DB now contains the offline desktop edits.
    assert_eq!(
        server_db.get_client(&client.id).unwrap().unwrap().name,
        "Offline Desktop Client"
    );
    assert_eq!(
        server_db.get_job(&job.id).unwrap().unwrap().title,
        "Offline Systems Engineer"
    );

    // Pull echo back onto desktop clears all pushed local changes.
    let pull_res = pull_via_http(&app, 0).await;
    let apply_res = desktop_db
        .apply_sync_pull(&pull_res.changes, pull_res.next_seq)
        .expect("apply pull");
    assert!(apply_res.conflicts.is_empty());
    let remaining_non_seed: Vec<SyncChange> = desktop_db
        .collect_dirty_changes(None)
        .expect("remaining dirty")
        .into_iter()
        .filter(|c| c.table != SyncTable::CandidateSources)
        .collect();
    assert!(remaining_non_seed.is_empty());
}

#[tokio::test]
async fn test_e2e_browser_edit_on_server_desktop_pulls_without_conflict() {
    let (app, _server_db, _dir, _guard) = setup_test_app(None, true).await;

    let desktop_db = Database::open_in_memory().expect("desktop db");

    // Establish synced baseline client on both server and desktop.
    let client_id = uuid::Uuid::now_v7().to_string();
    let base_push = push_via_http(
        &app,
        &SyncPushRequest {
            device_id: Some("desktop-a".into()),
            changes: vec![client_change(
                &client_id,
                "Initial Shared Client",
                "2026-06-01T10:00:00.000000Z",
                None,
            )],
        },
    )
    .await;
    assert_eq!(base_push.accepted, 1);
    let p0 = pull_via_http(&app, 0).await;
    desktop_db
        .apply_sync_pull(&p0.changes, p0.next_seq)
        .expect("apply baseline");
    assert_eq!(
        desktop_db.get_client(&client_id).unwrap().unwrap().name,
        "Initial Shared Client"
    );

    // Simulate a browser edit landing on the server (sequenced for pull).
    let edit_push = push_via_http(
        &app,
        &SyncPushRequest {
            device_id: Some("browser-web".into()),
            changes: vec![client_change(
                &client_id,
                "Updated In Browser",
                "2026-06-01T11:00:00.000000Z",
                None,
            )],
        },
    )
    .await;
    assert_eq!(edit_push.accepted, 1);
    assert!(edit_push.conflicts.is_empty());

    // Desktop pulls incrementally from its last cursor with zero conflicts.
    let p1 = pull_via_http(&app, p0.next_seq).await;
    assert_eq!(p1.changes.len(), 1);
    let apply = desktop_db
        .apply_sync_pull(&p1.changes, p1.next_seq)
        .expect("apply browser edit");
    assert_eq!(apply.applied, 1);
    assert_eq!(apply.skipped, 0);
    assert!(apply.conflicts.is_empty());
    assert_eq!(
        desktop_db.get_client(&client_id).unwrap().unwrap().name,
        "Updated In Browser"
    );
}

#[tokio::test]
async fn test_e2e_concurrent_offline_edits_lww_no_uuidv7_collision() {
    let (app, server_db, _dir, _guard) = setup_test_app(None, true).await;

    let desktop_db = Database::open_in_memory().expect("desktop db");

    // Shared baseline client.
    let client_id = uuid::Uuid::now_v7().to_string();
    push_via_http(
        &app,
        &SyncPushRequest {
            device_id: Some("desktop-a".into()),
            changes: vec![client_change(
                &client_id,
                "Baseline Co",
                "2026-07-01T09:00:00.000000Z",
                None,
            )],
        },
    )
    .await;
    let base_pull = pull_via_http(&app, 0).await;
    desktop_db
        .apply_sync_pull(&base_pull.changes, base_pull.next_seq)
        .expect("apply baseline");

    // Server creates a new job (UUIDv7) and updates client at T2 = 10:05Z.
    let server_job = server_db
        .create_job(&localats_core::models::NewJob {
            client_id: client_id.clone(),
            title: "Server Job".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: Some("INR".into()),
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })
        .expect("server job");
    let server_job_changes: Vec<SyncChange> = server_db
        .collect_dirty_changes(None)
        .unwrap()
        .into_iter()
        .filter(|c| c.table == SyncTable::Jobs && c.id == server_job.id)
        .collect();
    let mut server_batch = server_job_changes;
    server_batch.push(client_change(
        &client_id,
        "Server Newer Name",
        "2026-07-01T10:05:00.000000Z",
        None,
    ));
    let server_push = push_via_http(
        &app,
        &SyncPushRequest {
            device_id: Some("server-web".into()),
            changes: server_batch,
        },
    )
    .await;
    assert_eq!(server_push.accepted, 2);

    // Concurrently, desktop offline creates a distinct job (UUIDv7) and edits the client at older T1 = 10:01Z.
    let desktop_job = desktop_db
        .create_job(&localats_core::models::NewJob {
            client_id: client_id.clone(),
            title: "Desktop Job".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: Some("INR".into()),
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })
        .expect("desktop job");
    assert_ne!(desktop_job.id, server_job.id, "UUIDv7 IDs must not collide");
    let mut desktop_batch: Vec<SyncChange> = desktop_db
        .collect_dirty_changes(None)
        .unwrap()
        .into_iter()
        .filter(|c| c.table == SyncTable::Jobs && c.id == desktop_job.id)
        .collect();
    desktop_batch.push(client_change(
        &client_id,
        "Desktop Older Name",
        "2026-07-01T10:01:00.000000Z",
        None,
    ));

    let desktop_push = push_via_http(
        &app,
        &SyncPushRequest {
            device_id: Some("desktop-a".into()),
            changes: desktop_batch,
        },
    )
    .await;
    // Desktop job is accepted; older client edit is skipped with LWW conflict.
    assert_eq!(desktop_push.accepted, 1);
    assert_eq!(desktop_push.skipped, 1);
    assert_eq!(desktop_push.conflicts.len(), 1);
    assert_eq!(desktop_push.conflicts[0].reason, "lww_stale_timestamp");

    // Server has both jobs without collision and keeps the newer client name.
    assert_eq!(
        server_db.get_client(&client_id).unwrap().unwrap().name,
        "Server Newer Name"
    );
    assert!(server_db.get_job(&server_job.id).unwrap().is_some());
    assert!(server_db.get_job(&desktop_job.id).unwrap().is_some());

    // Desktop pulls and converges to the exact same state.
    let converge_pull = pull_via_http(&app, base_pull.next_seq).await;
    desktop_db
        .apply_sync_pull(&converge_pull.changes, converge_pull.next_seq)
        .expect("converge desktop");
    assert_eq!(
        desktop_db.get_client(&client_id).unwrap().unwrap().name,
        "Server Newer Name"
    );
    assert!(desktop_db.get_job(&server_job.id).unwrap().is_some());
    assert!(desktop_db.get_job(&desktop_job.id).unwrap().is_some());
}

#[tokio::test]
async fn test_e2e_offline_file_save_upload_sha256_and_server_only_cleanup() {
    let (app, server_db, dir, _guard) = setup_test_app(None, true).await;
    let resume_id = find_seeded_resume_id(&server_db);

    // Save a real file on disk representing an offline desktop resume save.
    let local_file_path = dir.path().join("offline_resume.pdf");
    let raw_bytes = b"%PDF-1.4\n% Offline resume payload for E2E sync verification\n%%EOF\n";
    std::fs::write(&local_file_path, raw_bytes).expect("write offline file");
    let local_sha = localats_core::services::storage::compute_file_sha256(&local_file_path)
        .expect("hash local file");

    // Mark pending upload on server_db (representing metadata synced before blob upload).
    server_db
        .mark_file_pending_upload(FileKind::Resume, &resume_id, &local_sha)
        .expect("mark pending upload");

    // Reconnect: upload file bytes via HTTP PUT and verify SHA-256.
    let upload_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::from(raw_bytes.to_vec()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(upload_res.status(), StatusCode::OK);
    let body = upload_res.into_body().collect().await.unwrap().to_bytes();
    let upload_json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(upload_json["sha256"].as_str(), Some(local_sha.as_str()));

    // Verify server_only cleanup: delete local copy after remote SHA-256 is verified.
    server_db
        .mark_file_local_removed(FileKind::Resume, &resume_id)
        .expect("mark local removed");
    std::fs::remove_file(&local_file_path).expect("remove local file");
    assert!(!local_file_path.exists());

    // Confirm item is now reported as server_only (`server` location).
    let items = server_db
        .list_storage_items(
            Some(FileKind::Resume),
            Some(localats_core::services::storage::StorageLocation::Server),
        )
        .expect("list server_only items");
    let item = items
        .iter()
        .find(|i| i.id == resume_id)
        .expect("resume should be in server_only location");
    assert!(!item.has_local);
    assert!(item.has_remote);
    assert!(!item.pending_upload);
    assert_eq!(item.sha256.as_deref(), Some(local_sha.as_str()));

    // Download from server still serves exact matching bytes and SHA-256.
    let dl_res = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dl_res.status(), StatusCode::OK);
    let downloaded = dl_res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(compute_bytes_sha256(&downloaded), local_sha);
    assert_eq!(downloaded.as_ref(), raw_bytes.as_slice());
}

#[tokio::test]
async fn test_e2e_bulk_actions_respect_last_copy_guard() {
    let (app, db, _dir, _guard) = setup_test_app(None, true).await;
    let (resume_only_remote, resume_both) = find_two_seeded_resume_ids(&db);

    let bytes_a = b"%PDF-1.4\nresume-a-only-remote\n%%EOF\n".to_vec();
    let bytes_b = b"%PDF-1.4\nresume-b-both-copies\n%%EOF\n".to_vec();
    let sha_b = compute_bytes_sha256(&bytes_b);

    // Upload both resumes to remote storage.
    for (id, bytes) in [(&resume_only_remote, &bytes_a), (&resume_both, &bytes_b)] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PUT)
                    .uri(format!("/api/storage/files/resume/{id}"))
                    .header(header::HOST, "127.0.0.1:3000")
                    .header(header::CONTENT_TYPE, "application/octet-stream")
                    .body(Body::from(bytes.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    // resume_only_remote has no local copy (last remaining copy on server).
    db.mark_file_local_removed(FileKind::Resume, &resume_only_remote)
        .expect("remove local for resume_only_remote");
    // resume_both has both local and remote copies.
    db.mark_file_local_present(
        FileKind::Resume,
        &resume_both,
        "dummy/both.pdf",
        bytes_b.len() as i64,
        &sha_b,
    )
    .expect("mark local present for resume_both");

    // Bulk delete across both items: only-remote MUST return 409 Conflict, both MUST return 200 OK.
    let mut results = Vec::new();
    for id in [&resume_only_remote, &resume_both] {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::DELETE)
                    .uri(format!("/api/storage/files/resume/{id}"))
                    .header(header::HOST, "127.0.0.1:3000")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        results.push((id.clone(), res.status()));
    }

    assert_eq!(results[0].1, StatusCode::CONFLICT);
    assert_eq!(results[1].1, StatusCode::OK);

    // Guarded resume's remote copy is still present and downloadable.
    let check_res = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/storage/files/resume/{resume_only_remote}"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(check_res.status(), StatusCode::OK);
    let body = check_res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(body.as_ref(), bytes_a.as_slice());

    // Unguarded resume is no longer marked remote.
    let items = db
        .list_storage_items(Some(FileKind::Resume), None)
        .expect("list resumes");
    let both_after = items
        .iter()
        .find(|i| i.id == resume_both)
        .expect("both resume");
    assert!(!both_after.has_remote);
}

#[tokio::test]
async fn test_e2e_rest_client_create_pulled_via_sync() {
    let (app, _db, _dir, _guard) = setup_test_app(None, true).await;

    // Baseline pull promotes any seeded rows so we have a clean cursor.
    let baseline = pull_via_http(&app, 0).await;

    // Browser creates a client via the normal REST endpoint (which leaves sync_seq = 0).
    let create_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/clients")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "name": "Browser REST Corp",
                        "website": "https://browser-rest.example"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(create_res.status(), StatusCode::OK);
    let created_json: serde_json::Value =
        serde_json::from_slice(&create_res.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    let client_id = created_json["id"].as_str().expect("client id").to_string();

    // Desktop pulls incrementally and receives the REST-created client automatically.
    let after = pull_via_http(&app, baseline.next_seq).await;
    let found = after
        .changes
        .iter()
        .find(|c| c.table == SyncTable::Clients && c.id == client_id);
    assert!(
        found.is_some(),
        "expected REST-created client in pull response"
    );
    assert!(found.unwrap().sync_seq > baseline.next_seq);
    assert_eq!(
        found.unwrap().payload.get("name").and_then(|v| v.as_str()),
        Some("Browser REST Corp")
    );
}

#[tokio::test]
async fn test_storage_files_audit_server_scope_missing_orphaned_and_present() {
    let (app, db, _dir, _guard) = setup_test_app(None, true).await;
    let candidates = db.list_candidate_profiles(None).expect("list candidates");

    let raw_bytes = b"%PDF-1.4\naudit-present-resume\n%%EOF\n".to_vec();
    let present_record = db
        .add_resume(
            &candidates[0].id,
            "present_audit_resume.pdf",
            "/Users/fake-desktop/resumes/present_audit_resume.pdf",
            Some(raw_bytes.len() as i64),
            Some("present resume text"),
        )
        .expect("add present resume record");
    let upload_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/storage/files/resume/{}", present_record.id))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::from(raw_bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(upload_res.status(), StatusCode::OK);

    // Mark a second resume (with a non-existent file_path) as uploaded on server without a blob on disk.
    let missing_record = db
        .add_resume(
            &candidates[0].id,
            "missing_audit_resume.pdf",
            "/nonexistent/missing_audit_resume.pdf",
            Some(64),
            Some("missing resume text"),
        )
        .expect("add missing resume record");
    let fake_sha = compute_bytes_sha256(b"missing-blob-bytes");
    db.mark_file_uploaded(
        FileKind::Resume,
        &missing_record.id,
        &fake_sha,
        "2026-08-01T00:00:00.000000Z",
    )
    .expect("mark missing resume uploaded");

    // Place one orphaned file and one dotfile in the managed resume storage dir.
    let resume_dir =
        localats_core::services::resume::get_resume_storage_dir().expect("resume storage dir");
    std::fs::write(resume_dir.join("orphan_test.pdf"), b"orphan bytes").expect("write orphan file");
    std::fs::write(resume_dir.join(".ignored_tmp"), b"temp dotfile").expect("write dotfile");

    let res = app
        .oneshot(
            Request::builder()
                .uri("/api/storage/files/audit")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let report: Value = serde_json::from_slice(&body).unwrap();

    assert_eq!(report["scope"], json!("server"));
    assert_eq!(report["present_count"], json!(1));
    assert_eq!(report["missing_count"], json!(1));
    assert_eq!(report["orphaned_count"], json!(1));

    let orphans = report["orphaned_files"]
        .as_array()
        .expect("orphaned_files array");
    assert_eq!(orphans.len(), 1);
    assert_eq!(orphans[0]["file_name"], json!("orphan_test.pdf"));
}

#[tokio::test]
async fn test_desktop_synced_blobs_served_via_resource_file_endpoints() {
    let (app, db, _dir, _guard) = setup_test_app(None, true).await;

    let candidates = db.list_candidate_profiles(None).expect("list candidates");
    let candidate_id = candidates[0].id.clone();

    let resume_record = db
        .add_resume(
            &candidate_id,
            "synced_resume.pdf",
            "/Users/fake-desktop/LocalATS/resumes/synced_resume.pdf",
            Some(128),
            Some("synced resume text"),
        )
        .expect("create resume record with fake desktop path");

    let clients = db.list_clients().expect("list clients");
    let job = db
        .create_job(&localats_core::models::NewJob {
            client_id: clients[0].id.clone(),
            title: "Synced Blob Test Role".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: Some("INR".into()),
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })
        .expect("create job");

    let attachment_record = db
        .add_job_attachment(
            &job.id,
            "synced_jd.pdf",
            "/Users/fake-desktop/LocalATS/job_descriptions/synced_jd.pdf",
            Some(256),
            Some("application/pdf"),
        )
        .expect("create job attachment with fake desktop path");

    let resume_bytes = b"%PDF-1.4\ndesktop-synced-resume-content\n%%EOF\n".to_vec();
    let attachment_bytes = b"%PDF-1.4\ndesktop-synced-attachment-content\n%%EOF\n".to_vec();

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/storage/files/resume/{}", resume_record.id))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::from(resume_bytes.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!(
                    "/api/storage/files/job_attachment/{}",
                    attachment_record.id
                ))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::from(attachment_bytes.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Both resource file endpoints must resolve and serve the managed server blob.
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/resumes/{}/file", resume_record.id))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let served_resume = res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(served_resume.as_ref(), resume_bytes.as_slice());

    let res = app
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/job-attachments/{}/file",
                    attachment_record.id
                ))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let served_attachment = res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(served_attachment.as_ref(), attachment_bytes.as_slice());
}

#[tokio::test]
async fn test_sync_push_accepts_payload_larger_than_2mb() {
    let (app, _db, _dir, _guard) = setup_test_app(None, true).await;

    let mut change = client_change(
        "sync-large-payload-client",
        "Large Payload Client",
        "2026-08-01T12:00:00.000000Z",
        None,
    );
    change
        .payload
        .insert("notes".to_string(), Value::String("x".repeat(2_600_000)));

    let req = SyncPushRequest {
        device_id: Some("desktop-large".to_string()),
        changes: vec![change],
    };
    let body_bytes = serde_json::to_vec(&req).unwrap();
    assert!(
        body_bytes.len() > 2 * 1024 * 1024,
        "expected payload > 2 MB, got {} bytes",
        body_bytes.len()
    );

    let res = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/sync/push")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body_bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let push_res: SyncPushResult = serde_json::from_slice(&body).unwrap();
    assert_eq!(push_res.accepted, 1);
    assert_eq!(push_res.skipped, 0);
}

#[tokio::test]
async fn test_storage_delete_local_sha256_header_validation() {
    let (app, db, _dir, _guard) = setup_test_app(None, true).await;
    let resume_id = find_seeded_resume_id(&db);
    let raw_bytes = b"sample resume bytes for sha256 header validation".to_vec();
    let expected_sha = compute_bytes_sha256(&raw_bytes);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::from(raw_bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    db.mark_file_local_removed(FileKind::Resume, &resume_id)
        .expect("mark_file_local_removed");

    // Malformed header must return 400 Bad Request
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header("X-LocalATS-Local-Sha256", "not-a-sha")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // Valid 64-hex mismatched header must return 409 Conflict
    let mismatched_sha = "0".repeat(64);
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header("X-LocalATS-Local-Sha256", mismatched_sha)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);

    // Valid 64-hex matching header alone MUST NOT bypass the !has_local last-copy guard
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header("X-LocalATS-Local-Sha256", &expected_sha)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);

    // Explicit ?force=true with matching header deletes cleanly even when server's has_local == 0
    let res = app
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/api/storage/files/resume/{resume_id}?force=true"))
                .header(header::HOST, "127.0.0.1:3000")
                .header("X-LocalATS-Local-Sha256", expected_sha)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let del: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(del["ok"], json!(true));

    // ?force=true with X-LocalATS-Local-Sha256 must NOT flip has_local = 1 on the server DB.
    let item_after = db
        .get_storage_item(FileKind::Resume, &resume_id)
        .expect("get_storage_item")
        .expect("resume storage item");
    assert!(
        !item_after.has_local,
        "has_local must remain false on server DB"
    );
    assert!(
        !item_after.has_remote,
        "has_remote must be false after DELETE"
    );
}

#[tokio::test]
async fn test_storage_files_audit_redacts_server_paths() {
    let (app, db, dir, _guard) = setup_test_app(None, true).await;
    let temp_prefix = dir.path().to_string_lossy().to_string();
    let candidates = db.list_candidate_profiles(None).expect("list candidates");

    let missing_record = db
        .add_resume(
            &candidates[0].id,
            "redacted_missing.pdf",
            "/nonexistent/redacted_missing.pdf",
            Some(64),
            Some("missing resume text"),
        )
        .expect("add missing resume record");
    let fake_sha = compute_bytes_sha256(b"redacted-missing-bytes");
    db.mark_file_uploaded(
        FileKind::Resume,
        &missing_record.id,
        &fake_sha,
        "2026-08-01T00:00:00.000000Z",
    )
    .expect("mark missing resume uploaded");

    let resume_dir =
        localats_core::services::resume::get_resume_storage_dir().expect("resume storage dir");
    std::fs::write(resume_dir.join("orphan_redacted.pdf"), b"orphan bytes")
        .expect("write orphan file");

    let res = app
        .oneshot(
            Request::builder()
                .uri("/api/storage/files/audit")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let report: Value = serde_json::from_slice(&body).unwrap();

    for (key, path_field) in [("entries", "resolved_path"), ("orphaned_files", "path")] {
        let entries = report[key]
            .as_array()
            .unwrap_or_else(|| panic!("expected {key} array in report: {report}"));
        assert!(!entries.is_empty(), "{key} must be non-empty: {report}");
        for entry in entries {
            let path = entry[path_field]
                .as_str()
                .unwrap_or_else(|| panic!("expected string {key}[*].{path_field}, got: {entry}"));
            assert!(
                !path.starts_with('/'),
                "{key} path must not start with '/': {path}"
            );
            assert!(
                !path.contains(&temp_prefix),
                "{key} path must not leak temp dir prefix '{temp_prefix}': {path}"
            );
            assert!(
                !path.contains("nonexistent"),
                "{key} path must not leak host directory components: {path}"
            );
            if key == "orphaned_files" {
                assert!(
                    path.starts_with("resumes/") || path.starts_with("job_descriptions/"),
                    "{key} path must be relative to managed storage root: {path}"
                );
            } else {
                assert!(
                    path.starts_with("resumes/")
                        || path.starts_with("job_descriptions/")
                        || (!path.contains('/') && !path.contains('\\')),
                    "{key} path must be relative to managed storage root or a redacted basename: {path}"
                );
            }
        }
    }
}

#[tokio::test]
async fn test_storage_orphans_cleanup_dry_run_delete_skip_and_reject() {
    let (app, db, _dir, _guard) = setup_test_app(None, true).await;
    let resume_id = find_seeded_resume_id(&db);
    let resume_dir =
        localats_core::services::resume::get_resume_storage_dir().expect("resume storage dir");

    // 1. Upload a real resume so it is referenced by an active DB record.
    let active_bytes = b"active referenced resume bytes".to_vec();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::from(active_bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Find the stored filename for the active resume.
    let active_file_name = std::fs::read_dir(&resume_dir)
        .expect("read resume dir")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .find(|name| name.contains(&resume_id))
        .expect("active resume file on disk");
    let active_path = resume_dir.join(&active_file_name);

    // 2. Write an unreferenced orphan file to disk.
    let orphan_name = "unreferenced_orphan.pdf";
    let orphan_path = resume_dir.join(orphan_name);
    std::fs::write(&orphan_path, b"orphan bytes").expect("write orphan file");

    // 3. dry_run: true reports the orphan without deleting it from disk.
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/storage/files/orphans/cleanup")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "orphans": [{ "kind": "resume", "file_name": orphan_name }],
                        "dry_run": true
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let report: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(report["deleted_count"], json!(0));
    assert_eq!(report["skipped_count"], json!(1));
    assert_eq!(report["failed_count"], json!(0));
    assert_eq!(
        report["entries"][0]["reason"],
        json!("Dry run: orphan file would be deleted")
    );
    assert!(orphan_path.exists(), "dry_run must not delete orphan file");

    // 4. dry_run: false deletes the unreferenced orphan file and returns deleted_count: 1.
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/storage/files/orphans/cleanup")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "orphans": [{ "kind": "resume", "file_name": orphan_name }],
                        "dry_run": false
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let report: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(report["deleted_count"], json!(1));
    assert_eq!(report["skipped_count"], json!(0));
    assert_eq!(report["failed_count"], json!(0));
    assert!(
        !orphan_path.exists(),
        "orphan file should be deleted when dry_run is false"
    );

    // 5. Refuses to delete a file referenced by an active DB record.
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/storage/files/orphans/cleanup")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "orphans": [{ "kind": "resume", "file_name": active_file_name }],
                        "dry_run": false
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let report: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(report["deleted_count"], json!(0));
    assert_eq!(report["skipped_count"], json!(1));
    assert_eq!(report["failed_count"], json!(0));
    assert!(
        active_path.exists(),
        "active referenced file must remain on disk"
    );

    // 6. Rejects path traversal (../secret), dotfiles (.hidden), and subdirectories,
    // without leaking raw OS errors or absolute paths.
    let res = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/storage/files/orphans/cleanup")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::to_vec(&json!({
                        "orphans": [
                            { "kind": "resume", "file_name": "../secret" },
                            { "kind": "resume", "file_name": ".hidden" },
                            { "kind": "resume", "file_name": "sub/nested.pdf" }
                        ],
                        "dry_run": false
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let report: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(report["deleted_count"], json!(0));
    assert_eq!(report["skipped_count"], json!(0));
    assert_eq!(report["failed_count"], json!(3));
    if let Some(entries) = report["entries"].as_array() {
        for entry in entries {
            if let Some(err) = entry["error"].as_str() {
                let lower = err.to_ascii_lowercase();
                assert!(
                    !lower.contains("os error") && !err.contains('/'),
                    "orphan cleanup error must be redacted, got: {err}"
                );
            }
        }
    }
}

#[tokio::test]
async fn test_sync_push_strips_storage_fields_and_prevents_cross_record_blob_delete() {
    let (app, db, _dir, _guard) = setup_test_app(None, true).await;
    let candidates = db.list_candidate_profiles(None).expect("list candidates");
    let candidate_id = candidates[0].id.clone();

    let victim_resume_id = find_seeded_resume_id(&db);
    let victim_bytes = b"%PDF-1.4\nvictim-resume-protected-bytes\n%%EOF\n".to_vec();
    let victim_sha = compute_bytes_sha256(&victim_bytes);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/storage/files/resume/{victim_resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .body(Body::from(victim_bytes.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let resume_dir =
        localats_core::services::resume::get_resume_storage_dir().expect("resume storage dir");
    let victim_file_name = std::fs::read_dir(&resume_dir)
        .expect("read resume dir")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .find(|name| name.contains(&victim_resume_id))
        .expect("victim blob on disk");
    let victim_path = resume_dir.join(&victim_file_name);

    // Push a new candidate_resumes row attempting to spoof victim's file_path/has_remote/remote_verified_at.
    let attacker_id = "01950000-0000-7000-8000-000000009001";
    let mut payload = Map::new();
    payload.insert("id".into(), json!(attacker_id));
    payload.insert("candidate_profile_id".into(), json!(candidate_id));
    payload.insert("file_name".into(), json!("attacker.pdf"));
    payload.insert(
        "file_path".into(),
        json!(victim_path.to_string_lossy().to_string()),
    );
    payload.insert("file_size".into(), json!(victim_bytes.len() as i64));
    payload.insert("sha256".into(), json!(victim_sha));
    payload.insert("has_local".into(), json!(1));
    payload.insert("has_remote".into(), json!(1));
    payload.insert("pending_upload".into(), json!(0));
    payload.insert(
        "remote_verified_at".into(),
        json!("2025-01-01T10:00:00.000000Z"),
    );
    payload.insert("uploaded_at".into(), json!("2025-01-01T10:00:00.000000Z"));

    let push_res = push_via_http(
        &app,
        &SyncPushRequest {
            device_id: Some("attacker".into()),
            changes: vec![SyncChange {
                table: SyncTable::CandidateResumes,
                id: attacker_id.into(),
                payload,
                updated_at: "2025-01-01T10:00:00.000000Z".into(),
                deleted_at: None,
                sync_seq: 0,
                origin_device_id: Some("attacker".into()),
            }],
        },
    )
    .await;
    assert_eq!(push_res.accepted, 1);

    // Verify server stripped client-supplied file_path, has_remote, remote_verified_at.
    let attacker_resume = db
        .get_resume_by_id(attacker_id)
        .expect("get attacker resume")
        .expect("attacker resume exists");
    assert_eq!(attacker_resume.file_path, "");
    let attacker_item = db
        .get_storage_item(FileKind::Resume, attacker_id)
        .expect("get attacker storage item")
        .expect("attacker storage item exists");
    assert!(!attacker_item.has_remote);
    assert!(attacker_item.remote_verified_at.is_none());

    // Even forced DELETE on attacker's record must NOT delete victim's blob.
    let del_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!(
                    "/api/storage/files/resume/{attacker_id}?force=true"
                ))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_res.status(), StatusCode::OK);
    assert!(victim_path.exists(), "victim blob must remain on disk");

    // Victim blob is still downloadable intact.
    let dl_res = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/storage/files/resume/{victim_resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dl_res.status(), StatusCode::OK);
    let body = dl_res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(body.as_ref(), victim_bytes.as_slice());
}

#[tokio::test]
async fn test_sync_push_exceeding_max_changes_returns_413() {
    let (app, _db, _dir, _guard) = setup_test_app(None, true).await;
    let count = localats_core::models::sync::MAX_PUSH_CHANGES + 1;
    let changes: Vec<SyncChange> = (0..count)
        .map(|i| {
            client_change(
                &format!("01950000-0000-7000-8000-{i:012}"),
                "Batch Overflow Client",
                "2026-09-01T00:00:00.000000Z",
                None,
            )
        })
        .collect();
    let req = SyncPushRequest {
        device_id: Some("desktop-overflow".into()),
        changes,
    };

    let res = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/sync/push")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&req).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn test_storage_put_concurrent_same_file_is_atomic_and_leaves_no_tmp() {
    let (app, db, _dir, _guard) = setup_test_app(None, true).await;
    let resume_id = find_seeded_resume_id(&db);

    let payloads: Vec<Vec<u8>> = (0..6)
        .map(|i| {
            format!(
                "%PDF-1.4\n% concurrent payload #{i}\n{}\n%%EOF\n",
                "X".repeat(4096)
            )
            .into_bytes()
        })
        .collect();
    let expected_shas: std::collections::HashSet<String> = payloads
        .iter()
        .map(|bytes| compute_bytes_sha256(bytes))
        .collect();

    let mut set = tokio::task::JoinSet::new();
    for payload in payloads.clone() {
        let app_clone = app.clone();
        let rid = resume_id.clone();
        set.spawn(async move {
            let res = app_clone
                .oneshot(
                    Request::builder()
                        .method(Method::PUT)
                        .uri(format!("/api/storage/files/resume/{rid}"))
                        .header(header::HOST, "127.0.0.1:3000")
                        .header(header::CONTENT_TYPE, "application/pdf")
                        .body(Body::from(payload))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(res.status(), StatusCode::OK);
        });
    }
    while let Some(joined) = set.join_next().await {
        joined.expect("concurrent storage PUT task panicked");
    }

    // No leftover .upload-*.tmp or .backup-*.tmp files in managed storage dir.
    let resume_dir =
        localats_core::services::resume::get_resume_storage_dir().expect("resume storage dir");
    let leftovers: Vec<String> = std::fs::read_dir(&resume_dir)
        .expect("read resume storage dir")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|name| name.starts_with(".upload-") || name.starts_with(".backup-"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "unexpected temp/backup files left behind: {leftovers:?}"
    );

    // Downloaded bytes must match one complete payload and DB sha256.
    let dl_res = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dl_res.status(), StatusCode::OK);
    let body = dl_res.into_body().collect().await.unwrap().to_bytes();
    let actual_sha = compute_bytes_sha256(&body);
    assert!(
        expected_shas.contains(&actual_sha),
        "downloaded blob does not match any complete uploaded payload"
    );

    let item = db
        .get_storage_item(FileKind::Resume, &resume_id)
        .expect("get storage item")
        .expect("storage item exists");
    assert_eq!(item.sha256.as_deref(), Some(actual_sha.as_str()));
}

#[tokio::test]
async fn test_storage_put_exceeding_max_size_returns_413_and_preserves_existing_blob() {
    let (app, db, _dir, _guard) = setup_test_app(None, true).await;
    let resume_id = find_seeded_resume_id(&db);

    let initial_bytes = b"%PDF-1.4\ninitial valid content\n%%EOF\n".to_vec();
    let initial_sha = compute_bytes_sha256(&initial_bytes);

    let seed_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/pdf")
                .body(Body::from(initial_bytes.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(seed_res.status(), StatusCode::OK);

    let oversized = vec![b'A'; localats_core::services::storage::MAX_STORAGE_UPLOAD_BYTES + 1];
    let over_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/pdf")
                .body(Body::from(oversized))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(over_res.status(), StatusCode::PAYLOAD_TOO_LARGE);

    // No temp upload files should remain.
    let resume_dir =
        localats_core::services::resume::get_resume_storage_dir().expect("resume storage dir");
    let leftovers: Vec<String> = std::fs::read_dir(&resume_dir)
        .expect("read resume storage dir")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|name| name.starts_with(".upload-") || name.starts_with(".backup-"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "unexpected temp/backup files left after 413: {leftovers:?}"
    );

    // Original blob and sha256 remain intact.
    let dl_res = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/storage/files/resume/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dl_res.status(), StatusCode::OK);
    let body = dl_res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(body.as_ref(), initial_bytes.as_slice());

    let item = db
        .get_storage_item(FileKind::Resume, &resume_id)
        .expect("get storage item")
        .expect("storage item exists");
    assert_eq!(item.sha256.as_deref(), Some(initial_sha.as_str()));
}
