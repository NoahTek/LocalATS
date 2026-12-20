use std::io::Write;
use tokio::sync::{Mutex, MutexGuard};

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use localats_core::db::Database;
use localats_core::seed::seed_sample_data_if_empty;
use localats_core::services::resume::{CommitIngestResult, PreviewIngestResult};
use tempfile::TempDir;
use tower::ServiceExt;
use zip::write::SimpleFileOptions;

use localats_server::{build_router, ServerState};

static DATA_DIR_LOCK: Mutex<()> = Mutex::const_new(());

async fn setup_test_app(
    auth_token: Option<&str>,
    loopback_only: bool,
) -> (axum::Router, Database, TempDir, MutexGuard<'static, ()>) {
    let guard = DATA_DIR_LOCK.lock().await;
    let dir = tempfile::tempdir().expect("tempdir");
    std::env::set_var("LOCALATS_DATA_DIR", dir.path());

    let db = Database::open_in_memory().expect("in-memory db");
    seed_sample_data_if_empty(&db).expect("seed");
    let app = build_router(ServerState {
        db: db.clone(),
        auth_token: auth_token.map(str::to_string),
        loopback_only,
    });
    (app, db, dir, guard)
}

fn build_multipart_body(boundary: &str, field_name: &str, file_name: &str, content: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        format!(
            "Content-Disposition: form-data; name=\"{field_name}\"; filename=\"{file_name}\"\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(b"Content-Type: application/octet-stream\r\n\r\n");
    body.extend_from_slice(content);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

#[tokio::test]
async fn test_spa_and_crud_endpoints() {
    let (app, _db, _dir, _guard) = setup_test_app(None, true).await;

    // 1. Static SPA index
    let res = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // 2. Health + Clients + Talent Pool FTS5
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/health")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/talent-pool?q=Rust")
                .header(header::HOST, "localhost:5173")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let pool: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
    assert!(!pool.is_empty());

    // 3. Create, update, and delete client + job via REST endpoints
    let payload = serde_json::json!({ "name": "Browser Test Client" }).to_string();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/clients")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://localhost:5173")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let client: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(client["name"], "Browser Test Client");
    let client_id = client["id"].as_i64().unwrap();

    // Update client via PUT
    let update_client_payload = serde_json::json!({
        "name": "Browser Test Client Updated",
        "website": "https://updated.example.com",
        "contact_name": "Alex",
        "fee_percentage": 18.5
    })
    .to_string();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/clients/{client_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://localhost:5173")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(update_client_payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let updated_client: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(updated_client["name"], "Browser Test Client Updated");
    assert_eq!(updated_client["fee_percentage"], 18.5);

    // Create job, update via PUT, delete via DELETE
    let create_job_payload = serde_json::json!({
        "client_id": client_id,
        "title": "Platform Engineer"
    })
    .to_string();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/jobs")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://localhost:5173")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(create_job_payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let job: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let job_id = job["id"].as_i64().unwrap();

    let update_job_payload = serde_json::json!({
        "title": "Staff Platform Engineer",
        "status": "closed",
        "employment_type": "contract",
        "location": "Remote"
    })
    .to_string();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/jobs/{job_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://localhost:5173")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(update_job_payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let updated_job: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(updated_job["title"], "Staff Platform Engineer");
    assert_eq!(updated_job["status"], "closed");
    assert_eq!(updated_job["employment_type"], "contract");

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/api/jobs/{job_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://localhost:5173")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);

    // Deleting missing job returns 404
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/api/jobs/{job_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://localhost:5173")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // Delete client via DELETE
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/api/clients/{client_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://localhost:5173")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);

    // Deleting missing client returns 404
    let res = app
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/api/clients/{client_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://localhost:5173")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_security_guards_host_origin_and_bearer_token() {
    let (app, _db, _dir, _guard) = setup_test_app(Some("secret-token"), true).await;

    // Non-loopback Host rejected (DNS rebinding guard)
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/clients")
                .header(header::HOST, "evil.example.com")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // Cross-site Origin on mutating POST rejected (CSRF guard)
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/clients")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "https://attacker.example")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"name":"Bad"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // Missing Bearer token -> 401
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/clients")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // Valid Bearer token -> 200
    let res = app
        .oneshot(
            Request::builder()
                .uri("/api/clients")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_multipart_zip_preview_commit_path_guard_and_file_download() {
    let (app, _db, _dir, _guard) = setup_test_app(None, true).await;

    // Build an in-memory ZIP containing an HTML-disguised .doc resume
    let mut zip_buf = Vec::new();
    {
        let cursor = std::io::Cursor::new(&mut zip_buf);
        let mut zw = zip::ZipWriter::new(cursor);
        zw.start_file("Priya_Sharma_CV.doc", SimpleFileOptions::default())
            .unwrap();
        zw.write_all(
            b"<html><body><h1>Priya Sharma</h1><p>priya.sharma@example.com | +91 98765 43210</p><p>Senior Backend Engineer with 6 years building distributed systems in Rust, PostgreSQL, and Docker.</p></body></html>",
        )
        .unwrap();
        zw.finish().unwrap();
    }

    let boundary = "----LocalATSTestBoundary";
    let mp_body = build_multipart_body(boundary, "files", "batch.zip", &zip_buf);

    // 1. Preview multipart ZIP
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/resumes/preview")
                .header(header::HOST, "127.0.0.1:3000")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let preview: PreviewIngestResult = serde_json::from_slice(&body).unwrap();
    assert_eq!(preview.items.len(), 1);
    assert_eq!(preview.items[0].email.as_deref(), Some("priya.sharma@example.com"));

    // 2. Reject arbitrary path outside staging directory on commit
    let bad_commit = serde_json::json!({
        "items": [{
            "staged_path": "/etc/passwd",
            "file_name": "passwd.pdf",
            "first_name": "Evil",
            "last_name": "Actor",
            "email": "evil@example.com",
            "phone": null,
            "linkedin_url": null,
            "current_title": null,
            "current_company": null,
            "tags": null,
            "update_if_duplicate": false
        }],
        "source": "bulk_sourcing",
        "job_id": null
    });
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/resumes/commit")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(bad_commit.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let bad_res: CommitIngestResult = serde_json::from_slice(&body).unwrap();
    assert_eq!(bad_res.created, 0);
    assert_eq!(bad_res.errors.len(), 1);

    // 2b. Path traversal guard on /api/resumes/reparse
    let bad_reparse = serde_json::json!({
        "staged_path": "/etc/passwd",
        "file_name": "passwd.pdf",
        "ocr_engine": "off"
    });
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/resumes/reparse")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(bad_reparse.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // 3. Commit valid staged item
    let item = &preview.items[0];
    let good_commit = serde_json::json!({
        "items": [{
            "staged_path": item.staged_path,
            "file_name": item.file_name,
            "first_name": item.first_name,
            "last_name": item.last_name,
            "email": item.email,
            "phone": item.phone,
            "linkedin_url": item.linkedin_url,
            "current_title": item.current_title,
            "current_company": item.current_company,
            "tags": item.tags,
            "update_if_duplicate": false
        }],
        "source": "bulk_sourcing",
        "job_id": null
    });
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/resumes/commit")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(good_commit.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let committed: CommitIngestResult = serde_json::from_slice(&body).unwrap();
    assert_eq!(committed.created, 1);
    assert_eq!(committed.ingested.len(), 1);
    assert_eq!(committed.ingested[0].resume.file_name, "Priya_Sharma_CV.doc");
    // Staged file should have been cleaned up after commit
    assert!(!std::path::Path::new(&item.staged_path).exists());

    // 4. Download / serve stored resume by ID with safe headers
    let resume_id = committed.ingested[0].resume.id;
    let res = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/resumes/{resume_id}/file"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );
    let disp = res
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(disp.starts_with("attachment;"));
}

#[tokio::test]
async fn test_overview_and_retag_endpoints() {
    let db = Database::open_in_memory().expect("in-memory db");
    localats_core::seed::seed_sample_data_if_empty(&db).expect("seed");

    let overview_app = localats_server::build_router(ServerState {
        db,
        auth_token: None,
        loopback_only: true,
    });

    let res = overview_app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/overview")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let overview: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(overview["jobs"].as_array().unwrap().len(), 2);
    assert!(!overview["boards"].as_object().unwrap().is_empty());

    let res = overview_app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/candidates/retag")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let retag: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(retag["updated"].is_number());
}

#[tokio::test]
async fn test_update_candidate_resume_text_endpoint() {
    let db = Database::open_in_memory().expect("in-memory db");
    localats_core::seed::seed_sample_data_if_empty(&db).expect("seed");

    let candidates = db.list_candidate_profiles(None).expect("list candidates");
    assert!(candidates.len() >= 2);
    let (candidate_id, details) = candidates
        .iter()
        .filter_map(|c| {
            localats_core::services::ats::get_candidate_details(&db, c.id)
                .ok()
                .flatten()
                .map(|d| (c.id, d))
        })
        .find(|(_, d)| !d.resumes.is_empty())
        .expect("expected at least one seeded candidate with a resume");
    let other_candidate_id = candidates
        .iter()
        .find(|c| c.id != candidate_id)
        .expect("other candidate")
        .id;
    let resume_id = details.resumes[0].id;

    let app = localats_server::build_router(ServerState {
        db,
        auth_token: None,
        loopback_only: true,
    });

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!("/api/candidates/{candidate_id}/resumes/{resume_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({ "raw_text": "Updated resume text" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let updated: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let updated_resume = updated["resumes"]
        .as_array()
        .expect("resumes array")
        .iter()
        .find(|r| r["id"].as_i64() == Some(resume_id))
        .expect("resume in details");
    assert_eq!(
        updated_resume["raw_text"].as_str(),
        Some("Updated resume text")
    );
    assert_eq!(updated_resume["parse_method"].as_str(), Some("manual"));

    let res = app
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri(format!(
                    "/api/candidates/{other_candidate_id}/resumes/{resume_id}"
                ))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({ "raw_text": "Should fail" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let err_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(err_json["error"].is_string());
}

#[tokio::test]
async fn test_subphase_2a_auth_preflight_404s_and_ocr_settings() {
    // 1. Unauthenticated OPTIONS is rejected with 401 when Bearer auth is enabled
    let (auth_app, _db, _dir, _guard) = setup_test_app(Some("secret-token"), true).await;
    let res = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/api/clients")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://localhost:5173")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    // 2. Missing candidate / job board / calendar event / event note return 404 JSON
    let res = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/candidates/999999")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let err_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(err_json["error"].is_string());

    let res = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/jobs/999999/board")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let err_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(err_json["error"].is_string());

    let res = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri("/api/calendar-events/999999")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    let res = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri("/api/event-notes/999999")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);

    // 3. OCR engine get/set via run_blocking
    let res = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PUT)
                .uri("/api/settings/ocr")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"engine":"off"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = auth_app
        .oneshot(
            Request::builder()
                .uri("/api/settings/ocr")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let ocr_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(ocr_json["engine"], "off");
}

#[tokio::test]
async fn test_subphase_5b_api_404_spa_dot_route_security_headers_and_resume_traversal() {
    let (app, db, dir, _guard) = setup_test_app(None, false).await;

    // 1. GET /api/nonexistent returns JSON 404 (not SPA HTML 200)
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/nonexistent")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let content_type = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        content_type.contains("application/json"),
        "expected JSON content-type for /api/nonexistent, got {content_type}"
    );
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let err_json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(err_json["error"].is_string());

    // 2. Dot-in-route SPA path returns index.html 200
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/candidates/john.doe")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let content_type = res
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        content_type.contains("text/html"),
        "expected HTML content-type for SPA dot route, got {content_type}"
    );

    // 3. Security headers present on responses
    assert_eq!(
        res.headers()
            .get("x-frame-options")
            .and_then(|v| v.to_str().ok()),
        Some("DENY")
    );
    assert_eq!(
        res.headers()
            .get("referrer-policy")
            .and_then(|v| v.to_str().ok()),
        Some("no-referrer")
    );
    assert_eq!(
        res.headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    assert!(
        res.headers().get("content-security-policy").is_some(),
        "expected Content-Security-Policy header"
    );

    // 4. serve_resume_file rejects a stored DB path outside managed storage with 403
    let outside_file = dir.path().join("outside_secret.pdf");
    std::fs::write(&outside_file, b"%PDF-1.4 secret").expect("write outside file");

    let candidate = db
        .create_candidate_profile(&localats_core::models::NewCandidateProfile {
            first_name: "Eve".to_string(),
            last_name: "Traversal".to_string(),
            email: Some("eve@example.com".to_string()),
            ..Default::default()
        })
        .expect("create candidate");
    let resume = db
        .add_resume(
            candidate.id,
            "outside_secret.pdf",
            outside_file.to_str().unwrap(),
            Some(15),
            Some("secret text"),
        )
        .expect("create resume pointing outside managed storage");

    let res = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/resumes/{}/file", resume.id))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}
