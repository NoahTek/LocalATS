mod common;

use std::io::Write;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use http_body_util::BodyExt;
use localats_core::db::Database;
use localats_core::services::resume::{CommitIngestResult, PreviewIngestResult};
use tower::ServiceExt;
use zip::write::SimpleFileOptions;

use common::setup_test_app;
use localats_server::ServerState;

fn build_multipart_body(
    boundary: &str,
    field_name: &str,
    file_name: &str,
    content: &[u8],
) -> Vec<u8> {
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
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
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
                .header(header::ORIGIN, "http://127.0.0.1:3000")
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
    let client_id = client["id"].as_str().unwrap().to_string();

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
                .header(header::ORIGIN, "http://127.0.0.1:3000")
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
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(create_job_payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let job: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let job_id = job["id"].as_str().unwrap().to_string();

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
                .header(header::ORIGIN, "http://127.0.0.1:3000")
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
                .header(header::ORIGIN, "http://127.0.0.1:3000")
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
                .header(header::ORIGIN, "http://127.0.0.1:3000")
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
                .header(header::ORIGIN, "http://127.0.0.1:3000")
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
                .header(header::ORIGIN, "http://127.0.0.1:3000")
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
    assert_eq!(
        res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    assert_eq!(
        res.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );

    // Cross-port loopback Origin rejected
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/clients")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:5173")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"name":"Bad"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // Cross-host loopback Origin rejected
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/clients")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://localhost:3000")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"name":"Bad"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // Cross-host and cross-port loopback Origin rejected
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/clients")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://localhost:5173")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"name":"Bad"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // Matching host and port loopback Origin accepted
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/clients")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    assert_eq!(
        res.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );

    // IPv6 loopback matching host+port accepted, mismatched port rejected
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/clients")
                .header(header::HOST, "[::1]:3000")
                .header(header::ORIGIN, "http://[::1]:3000")
                .header(header::AUTHORIZATION, "Bearer secret-token")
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
                .uri("/api/clients")
                .header(header::HOST, "[::1]:3000")
                .header(header::ORIGIN, "http://[::1]:5173")
                .header(header::AUTHORIZATION, "Bearer secret-token")
                .body(Body::empty())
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
    assert_eq!(
        res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    assert_eq!(
        res.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );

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
    assert_eq!(
        res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    assert_eq!(
        res.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );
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
    assert_eq!(
        preview.items[0].email.as_deref(),
        Some("priya.sharma@example.com")
    );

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
    assert_eq!(
        committed.ingested[0].resume.file_name,
        "Priya_Sharma_CV.doc"
    );
    // Staged file should have been cleaned up after commit
    assert!(!std::path::Path::new(&item.staged_path).exists());

    // 4. Download / serve stored resume by ID with safe headers
    let resume_id = committed.ingested[0].resume.id.clone();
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
    let (candidate_id, resume_id) = candidates
        .iter()
        .find_map(|c| {
            let d = localats_core::services::ats::get_candidate_details(&db, &c.id)
                .expect("get details")
                .expect("candidate exists");
            d.resumes.first().map(|r| (c.id.clone(), r.id.clone()))
        })
        .expect("seeded candidate with resume");
    let other_candidate_id = candidates
        .iter()
        .find(|c| c.id != candidate_id)
        .expect("other candidate")
        .id
        .clone();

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
                .uri(format!(
                    "/api/candidates/{candidate_id}/resumes/{resume_id}"
                ))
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
        .find(|r| r["id"].as_str() == Some(resume_id.as_str()))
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
    // 1. Unauthenticated OPTIONS returns 401 when Bearer auth is enabled
    let (auth_app, _db, _dir, _guard) = setup_test_app(Some("secret-token"), true).await;
    let res = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/api/clients")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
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

async fn create_test_client_and_job(app: &axum::Router) -> (String, String) {
    let client_payload = serde_json::json!({ "name": "Attachment Test Client" }).to_string();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/clients")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(client_payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let client: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let client_id = client["id"].as_str().unwrap().to_string();

    let job_payload = serde_json::json!({
        "client_id": client_id,
        "title": "Senior Rust Engineer"
    })
    .to_string();
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/jobs")
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(job_payload))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let job: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let job_id = job["id"].as_str().unwrap().to_string();

    (client_id, job_id)
}

#[tokio::test]
async fn test_job_attachment_full_lifecycle() {
    let (app, _db, _dir, _guard) = setup_test_app(None, true).await;
    let (_client_id, job_id) = create_test_client_and_job(&app).await;

    let pdf_bytes = b"%PDF-1.4\n1 0 obj<<>>endobj\ntrailer<<>>\n%%EOF\n";
    let boundary = "----LocalATSJobAttachmentBoundary";
    let mp_body = build_multipart_body(boundary, "files", "role_spec.pdf", pdf_bytes);

    // 1. Upload PDF attachment
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/jobs/{job_id}/attachments"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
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
    let uploaded: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
    assert_eq!(uploaded.len(), 1);
    let attachment_id = uploaded[0]["id"].as_str().unwrap().to_string();
    let stored_path = std::path::PathBuf::from(uploaded[0]["file_path"].as_str().unwrap());
    assert!(stored_path.exists());

    // 2. List attachments for the job
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/jobs/{job_id}/attachments"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let listed: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"].as_str(), Some(attachment_id.as_str()));
    assert_eq!(listed[0]["file_name"].as_str(), Some("role_spec.pdf"));

    // 3. Download attachment file and verify bytes & headers
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/job-attachments/{attachment_id}/file"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/pdf"
    );
    let disp = res
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        disp.starts_with("inline;"),
        "expected inline Content-Disposition, got {disp}"
    );
    assert_eq!(
        res.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );
    let downloaded = res.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(&downloaded[..], pdf_bytes);

    // 4. Delete attachment and confirm file removed and list empty
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/api/job-attachments/{attachment_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    // Blobs are retained for the 30-day tombstone window so LWW resurrection stays intact.
    assert!(stored_path.exists());

    let res = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/jobs/{job_id}/attachments"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let listed_after: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
    assert!(listed_after.is_empty());
}

#[tokio::test]
async fn test_job_attachment_rejects_disallowed_extension_and_empty_upload() {
    let (app, _db, _dir, _guard) = setup_test_app(None, true).await;
    let (_client_id, job_id) = create_test_client_and_job(&app).await;

    // 1. Disallowed extension (.exe) returns 400
    let boundary = "----LocalATSJobAttachmentBadExt";
    let mp_body = build_multipart_body(boundary, "files", "malware.exe", b"MZ");
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/jobs/{job_id}/attachments"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // 2. Empty multipart upload returns 400
    let empty_boundary = "----LocalATSJobAttachmentEmpty";
    let empty_body = format!("--{empty_boundary}--\r\n");
    let res = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/jobs/{job_id}/attachments"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={empty_boundary}"),
                )
                .body(Body::from(empty_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_job_delete_cascades_attachment_file_cleanup() {
    let (app, _db, _dir, _guard) = setup_test_app(None, true).await;
    let (_client_id, job_id) = create_test_client_and_job(&app).await;

    let boundary = "----LocalATSJobAttachmentCascade";
    let mp_body =
        build_multipart_body(boundary, "files", "jd.txt", b"Senior Rust role description");
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/jobs/{job_id}/attachments"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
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
    let uploaded: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
    assert_eq!(uploaded.len(), 1);
    let stored_path = std::path::PathBuf::from(uploaded[0]["file_path"].as_str().unwrap());
    assert!(stored_path.exists());

    // Delete the job and confirm the stored file is removed from disk
    let res = app
        .oneshot(
            Request::builder()
                .method(Method::DELETE)
                .uri(format!("/api/jobs/{job_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    // Blobs are retained for the 30-day tombstone window so LWW resurrection stays intact.
    assert!(stored_path.exists());
}

#[tokio::test]
async fn test_job_attachment_concurrent_uploads_succeed() {
    let (app, _db, _dir, _guard) = setup_test_app(None, true).await;
    let (_client_id, job_id) = create_test_client_and_job(&app).await;

    let mut set = tokio::task::JoinSet::new();
    for i in 0..5 {
        let app_clone = app.clone();
        let jid = job_id.clone();
        set.spawn(async move {
            let content = format!("%PDF-1.4\n% job attachment #{i}\n%%EOF\n").into_bytes();
            let boundary = format!("----LocalATSConcurrentJobBoundary{i}");
            let mp_body =
                build_multipart_body(&boundary, "files", &format!("role_spec_{i}.pdf"), &content);
            let res = app_clone
                .oneshot(
                    Request::builder()
                        .method(Method::POST)
                        .uri(format!("/api/jobs/{jid}/attachments"))
                        .header(header::HOST, "127.0.0.1:3000")
                        .header(header::ORIGIN, "http://127.0.0.1:3000")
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
            let uploaded: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
            assert_eq!(uploaded.len(), 1);
            let id = uploaded[0]["id"].as_str().unwrap().to_string();
            let path = std::path::PathBuf::from(uploaded[0]["file_path"].as_str().unwrap());
            assert!(path.exists(), "uploaded file should exist on disk");
            assert_eq!(std::fs::read(&path).unwrap(), content);
            id
        });
    }

    let mut ids = std::collections::HashSet::new();
    while let Some(joined) = set.join_next().await {
        let id = joined.expect("concurrent job attachment upload panicked");
        assert!(ids.insert(id), "attachment IDs must be distinct");
    }
    assert_eq!(ids.len(), 5);

    let res = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/jobs/{job_id}/attachments"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let listed: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
    assert_eq!(listed.len(), 5);
}

#[tokio::test]
async fn test_job_attachment_staging_file_quota_returns_507() {
    let (app, _db, dir, _guard) = setup_test_app(None, true).await;
    let (_client_id, job_id) = create_test_client_and_job(&app).await;

    let tmp_dir = dir.path().join("tmp");
    std::fs::create_dir_all(&tmp_dir).expect("create staging tmp dir");
    for i in 0..1_000 {
        std::fs::write(tmp_dir.join(format!("staged_{i}.tmp")), b"").expect("create staged file");
    }

    let pdf_bytes = b"%PDF-1.4\n% blocked by quota\n%%EOF\n";
    let boundary = "----LocalATSQuotaBoundary";
    let mp_body = build_multipart_body(boundary, "files", "blocked.pdf", pdf_bytes);
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/jobs/{job_id}/attachments"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(mp_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::INSUFFICIENT_STORAGE);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    assert!(
        String::from_utf8_lossy(&body).contains("Staging storage quota exceeded"),
        "expected quota error message, got: {}",
        String::from_utf8_lossy(&body)
    );

    // Drop to 999 files and upload 2 files in one multipart body: should hit the per-file check.
    std::fs::remove_file(tmp_dir.join("staged_999.tmp")).expect("remove one staged file");
    let mut multi_body = Vec::new();
    for (name, bytes) in [
        ("one.pdf", b"%PDF-1.4\none\n%%EOF\n".as_slice()),
        ("two.pdf", b"%PDF-1.4\ntwo\n%%EOF\n".as_slice()),
    ] {
        multi_body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        multi_body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"files\"; filename=\"{name}\"\r\n")
                .as_bytes(),
        );
        multi_body.extend_from_slice(b"Content-Type: application/pdf\r\n\r\n");
        multi_body.extend_from_slice(bytes);
        multi_body.extend_from_slice(b"\r\n");
    }
    multi_body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/jobs/{job_id}/attachments"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::ORIGIN, "http://127.0.0.1:3000")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(multi_body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::INSUFFICIENT_STORAGE);

    // No attachment rows should have been persisted.
    let res = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/jobs/{job_id}/attachments"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = res.into_body().collect().await.unwrap().to_bytes();
    let listed: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
    assert!(listed.is_empty());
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
            &candidate.id,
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

#[tokio::test]
async fn test_spa_fallback_host_validation() {
    let (app, _db, _dir, _guard) = setup_test_app(None, true).await;

    // Missing Host header rejected
    let res = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // Disallowed non-loopback Host rejected
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::HOST, "evil.example:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // Valid loopback Host allowed without bearer auth
    let res = app
        .oneshot(
            Request::builder()
                .uri("/")
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn serve_resume_file_sets_sandbox_csp_header() {
    let (app, db, _dir, _guard) = setup_test_app(None, true).await;
    let candidate = db
        .create_candidate_profile(&localats_core::models::NewCandidateProfile {
            first_name: "Alice".to_string(),
            last_name: "Sandbox".to_string(),
            email: Some("alice.sandbox@example.com".to_string()),
            ..Default::default()
        })
        .expect("create candidate");

    let storage_dir =
        localats_core::services::resume::get_resume_storage_dir().expect("resume storage dir");
    std::fs::create_dir_all(&storage_dir).expect("create storage dir");
    let file_name = format!("sandbox_csp_{}.pdf", uuid::Uuid::new_v4());
    let file_path = storage_dir.join(&file_name);
    std::fs::write(&file_path, b"%PDF-1.4 ok").expect("write valid pdf");

    let resume = db
        .add_resume(
            &candidate.id,
            &file_name,
            file_path.to_str().unwrap(),
            Some(11),
            Some("ok text"),
        )
        .expect("create resume");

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
    let _ = std::fs::remove_file(&file_path);

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers()
            .get(header::CONTENT_SECURITY_POLICY)
            .and_then(|v| v.to_str().ok()),
        Some("sandbox"),
        "expected sandbox CSP header on inline resume file response"
    );
}

#[tokio::test]
async fn test_job_attachment_outside_storage_returns_403() {
    let (app, db, dir, _guard) = setup_test_app(None, true).await;

    let storage_dir = localats_core::services::job_attachments::get_job_description_storage_dir()
        .expect("job description storage dir");
    std::fs::create_dir_all(&storage_dir).expect("create storage dir");

    let outside_file = dir.path().join("outside_jd.pdf");
    std::fs::write(&outside_file, b"%PDF-1.4 secret jd").expect("write outside file");

    let clients = db.list_clients().expect("list clients");
    let client_id = clients[0].id.clone();
    let job = db
        .create_job(&localats_core::models::NewJob {
            client_id,
            title: "Attachment Traversal Test".to_string(),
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
        .expect("create job");

    let attachment = db
        .add_job_attachment(
            &job.id,
            "outside_jd.pdf",
            outside_file.to_str().unwrap(),
            Some(18),
            None,
        )
        .expect("add job attachment pointing outside managed storage");

    let res = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/job-attachments/{}/file", attachment.id))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn test_long_filename_upload_truncates_and_preserves_pdf_extension() {
    let (app, db, _dir, _guard) = setup_test_app(None, true).await;
    let max_bytes = localats_core::services::files::MAX_SANITIZED_FILENAME_BYTES;
    let long_name = format!("{}.pdf", "a".repeat(260));
    let pdf_bytes = b"%PDF-1.4\n1 0 obj<<>>endobj\ntrailer<<>>\n%%EOF";

    // 1. Job attachment upload
    let clients = db.list_clients().expect("list clients");
    let client_id = clients[0].id.clone();
    let job = db
        .create_job(&localats_core::models::NewJob {
            client_id,
            title: "Long Filename Job".to_string(),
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
        .expect("create job");

    let boundary = "----LocalATSLongFilenameJob";
    let body = build_multipart_body(boundary, "files", &long_name, pdf_bytes);
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/jobs/{}/attachments", job.id))
                .header(header::HOST, "127.0.0.1:3000")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let attachments: Vec<serde_json::Value> = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(attachments.len(), 1);
    let stored_name = attachments[0]["file_name"].as_str().unwrap();
    assert!(
        stored_name.len() <= max_bytes,
        "expected job attachment file_name len <= {max_bytes}, got {}",
        stored_name.len()
    );
    assert!(
        stored_name.ends_with(".pdf"),
        "expected job attachment file_name to preserve .pdf, got {stored_name}"
    );

    // 2. Resume preview upload
    let boundary = "----LocalATSLongFilenameResume";
    let body = build_multipart_body(boundary, "files", &long_name, pdf_bytes);
    let res = app
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/api/resumes/preview")
                .header(header::HOST, "127.0.0.1:3000")
                .header(
                    header::CONTENT_TYPE,
                    format!("multipart/form-data; boundary={boundary}"),
                )
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let preview: PreviewIngestResult = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(preview.items.len(), 1);
    let resume_name = &preview.items[0].file_name;
    assert!(
        resume_name.len() <= max_bytes,
        "expected resume preview file_name len <= {max_bytes}, got {}",
        resume_name.len()
    );
    assert!(
        resume_name.ends_with(".pdf"),
        "expected resume preview file_name to preserve .pdf, got {resume_name}"
    );
}

#[tokio::test]
async fn test_patch_note_endpoints_preserve_pinned_when_omitted() {
    let (app, db, _dir, _guard) = setup_test_app(None, true).await;

    let clients = db.list_clients().expect("list clients");
    let client_id = clients[0].id.clone();
    let job = db
        .create_job(&localats_core::models::NewJob {
            client_id: client_id.clone(),
            title: "Note Pin Job".to_string(),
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
        .expect("create job");
    let candidate = db
        .create_candidate_profile(&localats_core::models::NewCandidateProfile {
            first_name: "Pinned".to_string(),
            last_name: "Note".to_string(),
            email: Some("pinned@example.com".to_string()),
            ..Default::default()
        })
        .expect("create candidate");
    let new_event: localats_core::models::NewCalendarEvent =
        serde_json::from_value(serde_json::json!({
            "title": "Note Pin Event",
            "starts_at": "2026-01-01T10:00:00Z",
        }))
        .expect("deserialize NewCalendarEvent");
    let event = db
        .create_calendar_event(&new_event)
        .expect("create calendar event");

    let cases = [
        (
            format!("/api/clients/{}/notes", client_id),
            "/api/client-notes".to_string(),
        ),
        (
            format!("/api/jobs/{}/notes", job.id),
            "/api/job-notes".to_string(),
        ),
        (
            format!("/api/calendar-events/{}/notes", event.id),
            "/api/event-notes".to_string(),
        ),
        (
            format!("/api/candidates/{}/notes", candidate.id),
            "/api/notes".to_string(),
        ),
    ];

    for (create_uri, patch_base) in cases {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri(&create_uri)
                    .header(header::HOST, "127.0.0.1:3000")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({ "content": "Initial note", "pinned": true })
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "POST {create_uri} failed");
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let created: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let note_id = created["id"].as_str().unwrap().to_string();
        assert_eq!(
            created["pinned"], true,
            "expected pinned=true after POST {create_uri}"
        );

        let patch_uri = format!("{patch_base}/{note_id}");
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::PATCH)
                    .uri(&patch_uri)
                    .header(header::HOST, "127.0.0.1:3000")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        serde_json::json!({ "content": "Updated note" }).to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "PATCH {patch_uri} failed");
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let updated: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(updated["content"], "Updated note");
        assert_eq!(
            updated["pinned"], true,
            "expected pinned=true to be preserved on PATCH {patch_uri}"
        );
    }
}

#[tokio::test]
async fn test_patch_note_preserves_and_clears_job_application_id() {
    let (app, db, _dir, _guard) = setup_test_app(None, true).await;

    let candidates = db.list_candidate_profiles(None).expect("list candidates");
    let candidate = &candidates[0];
    let jobs = db.list_jobs(None).expect("list jobs");
    let job = &jobs[0];
    let app_record = db
        .submit_candidate_to_job(&localats_core::models::NewJobApplication {
            job_id: job.id.clone(),
            candidate_profile_id: candidate.id.clone(),
            current_stage_id: None,
            stage_position: None,
            rating: None,
            status: None,
        })
        .expect("submit candidate");

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/candidates/{}/notes", candidate.id))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "content": "Linked note",
                        "job_application_id": app_record.id,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let created: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let note_id = created["id"].as_str().unwrap().to_string();
    assert_eq!(created["job_application_id"], app_record.id);

    // Omitting job_application_id preserves it
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::PATCH)
                .uri(format!("/api/notes/{note_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({ "content": "Updated content" }).to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let updated: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(updated["content"], "Updated content");
    assert_eq!(updated["job_application_id"], app_record.id);

    // Explicit null clears job_application_id
    let res = app
        .oneshot(
            Request::builder()
                .method(Method::PATCH)
                .uri(format!("/api/notes/{note_id}"))
                .header(header::HOST, "127.0.0.1:3000")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({
                        "content": "Cleared link",
                        "job_application_id": null,
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let cleared: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(cleared["job_application_id"].is_null());
}

#[tokio::test]
async fn test_unicode_filename_content_disposition_and_content_length() {
    let (app, _db, _dir, _guard) = setup_test_app(None, true).await;
    let (_client_id, job_id) = create_test_client_and_job(&app).await;

    let pdf_bytes = b"%PDF-1.4\n1 0 obj<<>>endobj\ntrailer<<>>\n%%EOF\n";
    let boundary = "----LocalATSUnicodePdfBoundary";
    let mp_body = build_multipart_body(boundary, "files", "résumé_日本語.pdf", pdf_bytes);

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(format!("/api/jobs/{job_id}/attachments"))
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
    let uploaded: Vec<serde_json::Value> = serde_json::from_slice(&body).unwrap();
    let attachment_id = uploaded[0]["id"].as_str().unwrap().to_string();

    let res = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/job-attachments/{attachment_id}/file"))
                .header(header::HOST, "127.0.0.1:3000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers()
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok()),
        Some(pdf_bytes.len().to_string().as_str())
    );
    let disp = res
        .headers()
        .get(header::CONTENT_DISPOSITION)
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        disp.starts_with("inline; filename=\""),
        "expected inline disposition with ASCII fallback, got {disp}"
    );
    assert!(
        disp.contains("; filename*=UTF-8''"),
        "expected RFC 5987 filename* parameter, got {disp}"
    );
}
