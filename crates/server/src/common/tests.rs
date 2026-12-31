use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{ConnectInfo, Request};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use localats_core::db::Database;
use tower::ServiceExt;

use super::error::{contains_internal_path_or_os_err, sanitize_validation_message};
use super::security::{
    apply_api_security_headers, is_loopback_origin_matches_host, is_upload_request,
    peer_key_from_request_with_trust,
};
use super::staging::measure_staging_usage;
use super::*;

fn test_guard_state(
    auth_token: Option<&str>,
    auth_limiter: Arc<AuthRateLimiter>,
    request_timeout: Duration,
) -> SecurityGuardState {
    SecurityGuardState {
        server: ServerState {
            db: Database::open_in_memory().expect("in-memory db"),
            auth_token: auth_token.map(str::to_string),
            loopback_only: false,
        },
        auth_limiter,
        request_timeout,
        upload_request_timeout: request_timeout,
        trust_proxy: false,
    }
}

#[tokio::test]
async fn test_auth_rate_limiter_blocks_after_repeated_failures_and_isolates_peers() {
    let limiter = Arc::new(AuthRateLimiter::with_config(3, Duration::from_secs(60), 16));
    let guard_state = test_guard_state(
        Some("correct-secret-token"),
        limiter,
        Duration::from_secs(5),
    );
    let app = Router::new()
        .route("/ping", get(|| async { StatusCode::OK }))
        .layer(axum::middleware::from_fn_with_state(
            guard_state,
            security_guard,
        ));

    let peer_a = ConnectInfo(SocketAddr::from(([192, 0, 2, 10], 4000)));
    let peer_b = ConnectInfo(SocketAddr::from(([192, 0, 2, 20], 4001)));

    for attempt in 1..=3 {
        let mut req = Request::builder()
            .uri("/ping")
            .header(header::AUTHORIZATION, "Bearer wrong-token")
            .body(Body::empty())
            .unwrap();
        req.extensions_mut().insert(peer_a);
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "attempt {attempt}");
    }

    // Next attempt from peer A is rate-limited (even with valid token)
    let mut req = Request::builder()
        .uri("/ping")
        .header(header::AUTHORIZATION, "Bearer correct-secret-token")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(peer_a);
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(res.headers().get(header::RETRY_AFTER).is_some());
    assert_eq!(
        res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    assert_eq!(
        res.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );
    assert_eq!(res.headers().get(header::X_FRAME_OPTIONS).unwrap(), "DENY");
    assert_eq!(
        res.headers().get(header::REFERRER_POLICY).unwrap(),
        "no-referrer"
    );

    // Peer B is unaffected
    let mut req = Request::builder()
        .uri("/ping")
        .header(header::AUTHORIZATION, "Bearer correct-secret-token")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(peer_b);
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_auth_rate_limiter_resets_on_valid_auth() {
    let limiter = Arc::new(AuthRateLimiter::with_config(3, Duration::from_secs(60), 16));
    let guard_state = test_guard_state(
        Some("correct-secret-token"),
        limiter,
        Duration::from_secs(5),
    );
    let app = Router::new()
        .route("/ping", get(|| async { StatusCode::OK }))
        .layer(axum::middleware::from_fn_with_state(
            guard_state,
            security_guard,
        ));

    // 2 failures (below limit)
    for _ in 0..2 {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/ping")
                    .header(header::AUTHORIZATION, "Bearer bad")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    // Valid auth resets the counter
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/ping")
                .header(header::AUTHORIZATION, "Bearer correct-secret-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Full 3 more failures are still 401 before the 4th hits 429
    for attempt in 1..=3 {
        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/ping")
                    .header(header::AUTHORIZATION, "Bearer bad")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            res.status(),
            StatusCode::UNAUTHORIZED,
            "post-reset attempt {attempt}"
        );
    }

    let res = app
        .oneshot(
            Request::builder()
                .uri("/ping")
                .header(header::AUTHORIZATION, "Bearer bad")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::TOO_MANY_REQUESTS);
}

#[test]
fn test_auth_rate_limiter_bounds_map_size_and_expires_windows() {
    let limiter = AuthRateLimiter::with_config(2, Duration::from_secs(10), 2);
    let t0 = Instant::now();

    limiter.record_failure("a", t0);
    limiter.record_failure("b", t0 + Duration::from_secs(1));
    // Triggers eviction of oldest key ("a")
    limiter.record_failure("c", t0 + Duration::from_secs(2));
    assert_eq!(limiter.lock_entries().len(), 2);
    assert!(!limiter.lock_entries().contains_key("a"));

    limiter.record_failure("b", t0 + Duration::from_secs(2));
    assert!(limiter
        .check_blocked("b", t0 + Duration::from_secs(3))
        .is_some());
    // Window expired -> unblocked and pruned
    assert!(limiter
        .check_blocked("b", t0 + Duration::from_secs(12))
        .is_none());
    assert!(!limiter.lock_entries().contains_key("b"));
}

#[tokio::test]
async fn test_request_timeout_returns_408() {
    let limiter = Arc::new(AuthRateLimiter::new());
    let guard_state = test_guard_state(None, limiter, Duration::from_millis(50));
    let app = Router::new()
        .route(
            "/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_millis(250)).await;
                StatusCode::OK
            }),
        )
        .layer(axum::middleware::from_fn_with_state(
            guard_state,
            security_guard,
        ));

    let res = app
        .oneshot(Request::builder().uri("/slow").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::REQUEST_TIMEOUT);
    assert_eq!(
        res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    assert_eq!(
        res.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );
}

#[test]
fn test_is_upload_request() {
    assert!(is_upload_request(&Method::POST, "/resumes/ingest"));
    assert!(is_upload_request(&Method::POST, "/api/resumes/preview"));
    assert!(is_upload_request(&Method::POST, "/sync/push"));
    assert!(is_upload_request(&Method::POST, "/jobs/123/attachments"));
    assert!(is_upload_request(&Method::PUT, "/storage/files/resume/abc"));
    assert!(!is_upload_request(&Method::GET, "/resumes/ingest"));
    assert!(!is_upload_request(&Method::GET, "/clients"));
    assert!(!is_upload_request(
        &Method::DELETE,
        "/storage/files/resume/abc"
    ));
}

#[test]
fn test_peer_key_proxy_header_handling() {
    let proxy_peer = ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 50000)));
    let make_req = |xff: Option<&str>, x_real_ip: Option<&str>| {
        let mut builder = Request::builder().uri("/ping");
        if let Some(v) = xff {
            builder = builder.header("x-forwarded-for", v);
        }
        if let Some(v) = x_real_ip {
            builder = builder.header("x-real-ip", v);
        }
        let mut req = builder.body(Body::empty()).unwrap();
        req.extensions_mut().insert(proxy_peer);
        req
    };

    // Untrusted (direct connection): ignore forwarded headers completely.
    let req = make_req(Some("203.0.113.9"), Some("198.51.100.4"));
    assert_eq!(peer_key_from_request_with_trust(&req, false), "127.0.0.1");

    // Trusted proxy: use rightmost valid X-Forwarded-For entry (ignore spoofed prefix).
    let req = make_req(Some("10.0.0.1, 203.0.113.9"), Some("198.51.100.4"));
    assert_eq!(peer_key_from_request_with_trust(&req, true), "203.0.113.9");

    // Trusted proxy: canonicalize IPv4-mapped IPv6 addresses.
    let req = make_req(Some("::ffff:203.0.113.9"), None);
    assert_eq!(peer_key_from_request_with_trust(&req, true), "203.0.113.9");

    // Trusted proxy: multiple X-Forwarded-For header lines -> rightmost wins.
    let mut req = Request::builder()
        .uri("/ping")
        .header("x-forwarded-for", "198.51.100.1")
        .header("x-forwarded-for", "203.0.113.42")
        .body(Body::empty())
        .unwrap();
    req.extensions_mut().insert(proxy_peer);
    assert_eq!(peer_key_from_request_with_trust(&req, true), "203.0.113.42");

    // Trusted proxy: fall back to X-Real-IP when XFF is missing or invalid.
    let req = make_req(Some("not-an-ip"), Some("198.51.100.4"));
    assert_eq!(peer_key_from_request_with_trust(&req, true), "198.51.100.4");

    // Trusted proxy: fall back to socket IP when all forwarded headers are invalid.
    let req = make_req(Some("bad"), Some("also-bad"));
    assert_eq!(peer_key_from_request_with_trust(&req, true), "127.0.0.1");
}

#[test]
fn test_constant_time_eq() {
    assert!(constant_time_eq(b"", b""));
    assert!(constant_time_eq(b"secret-token", b"secret-token"));
    assert!(!constant_time_eq(b"secret-token", b"secret-tokeN"));
    assert!(!constant_time_eq(b"short", b"longer-value"));
    assert!(!constant_time_eq(b"", b"non-empty"));
}

#[test]
fn test_apply_api_security_headers_sets_expected_defaults() {
    let mut res = StatusCode::OK.into_response();
    apply_api_security_headers(&mut res);
    let headers = res.headers();
    assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    assert_eq!(
        headers.get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );
    assert_eq!(headers.get(header::X_FRAME_OPTIONS).unwrap(), "DENY");
    assert_eq!(headers.get(header::REFERRER_POLICY).unwrap(), "no-referrer");

    // Existing header values should not be overwritten.
    let mut custom = StatusCode::OK.into_response();
    custom.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=60"),
    );
    custom.headers_mut().insert(
        header::X_FRAME_OPTIONS,
        HeaderValue::from_static("SAMEORIGIN"),
    );
    apply_api_security_headers(&mut custom);
    assert_eq!(
        custom.headers().get(header::CACHE_CONTROL).unwrap(),
        "private, max-age=60"
    );
    assert_eq!(
        custom.headers().get(header::X_FRAME_OPTIONS).unwrap(),
        "SAMEORIGIN"
    );
    assert_eq!(
        custom.headers().get(header::REFERRER_POLICY).unwrap(),
        "no-referrer"
    );
}

#[test]
fn test_is_loopback_origin_matches_host_default_ports() {
    // Explicit matching ports remain allowed.
    assert!(is_loopback_origin_matches_host(
        "http://127.0.0.1:3000",
        "127.0.0.1:3000"
    ));
    assert!(is_loopback_origin_matches_host(
        "http://localhost:8080",
        "localhost:8080"
    ));
    assert!(is_loopback_origin_matches_host(
        "http://[::1]:3000",
        "[::1]:3000"
    ));

    // Implicit HTTP default port matches port 80 / omitted Host port.
    assert!(is_loopback_origin_matches_host(
        "http://127.0.0.1",
        "127.0.0.1"
    ));
    assert!(is_loopback_origin_matches_host(
        "http://127.0.0.1",
        "127.0.0.1:80"
    ));

    // HTTPS origin with no explicit Host port must not silently match 443 == 443.
    assert!(!is_loopback_origin_matches_host(
        "https://127.0.0.1",
        "127.0.0.1"
    ));
    assert!(!is_loopback_origin_matches_host(
        "https://localhost",
        "localhost"
    ));
    assert!(!is_loopback_origin_matches_host(
        "https://127.0.0.1",
        "127.0.0.1:80"
    ));
    assert!(!is_loopback_origin_matches_host(
        "http://127.0.0.1",
        "127.0.0.1:443"
    ));

    // Explicit matching port 443 still matches HTTPS origin.
    assert!(is_loopback_origin_matches_host(
        "https://127.0.0.1",
        "127.0.0.1:443"
    ));
}

#[test]
fn test_redacts_additional_internal_paths() {
    for path in [
        "/data/localats/resumes/a.pdf",
        "/root/.local/share/localats/db.sqlite",
        "/srv/localats/uploads/file.docx",
        "/mnt/nas/localats/file.pdf",
    ] {
        assert!(
            contains_internal_path_or_os_err(&path.to_ascii_lowercase()),
            "expected internal path detection for {path}"
        );
        assert_eq!(
            sanitize_validation_message(format!("Failed reading {path}")),
            "Invalid request data"
        );
    }
}

#[test]
fn test_redact_response_error() {
    assert_eq!(
        redact_response_error(
            "/tmp/localats-staging/uuid/0/alice.pdf: No such file or directory (os error 2)"
        ),
        "alice.pdf: File operation failed"
    );
    assert_eq!(
        redact_response_error(
            "/home/manu/.local/share/localats/staging/abc/bundle.zip: stopped after 100 resumes"
        ),
        "bundle.zip: stopped after 100 resumes"
    );
    assert_eq!(
        redact_response_error("bob.pdf: exceeds 25 MB limit"),
        "bob.pdf: exceeds 25 MB limit"
    );
    assert_eq!(
        redact_response_error("bob.pdf: invalid zip (Io(Os { code: 13, message: \"denied\" }))"),
        "bob.pdf: File operation failed"
    );
    assert_eq!(
        redact_response_error("C:\\Users\\admin\\AppData\\LocalATS\\a.pdf: Permission denied"),
        "a.pdf: File operation failed"
    );
    assert_eq!(
        redact_response_error("Failed to open /var/lib/localats/file.pdf"),
        "File operation failed"
    );
    assert_eq!(
        redact_response_error("Invalid staged file reference"),
        "Invalid staged file reference"
    );
}

#[test]
fn resolve_pagination_defaults_and_clamps() {
    assert_eq!(
        resolve_pagination(None, None, DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT),
        (DEFAULT_LIST_LIMIT, 0)
    );
    assert_eq!(
        resolve_pagination(Some(0), Some(5), DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT),
        (1, 5)
    );
    assert_eq!(
        resolve_pagination(Some(10_000), Some(20), DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT),
        (MAX_LIST_LIMIT, 20)
    );
    assert_eq!(
        resolve_pagination(Some(25), Some(10), DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT),
        (25, 10)
    );
}

#[test]
fn paginate_vec_slices_and_handles_past_end() {
    let items = vec![10, 20, 30, 40, 50];
    assert_eq!(paginate_vec(items.clone(), 0, 2), vec![10, 20]);
    assert_eq!(paginate_vec(items.clone(), 2, 2), vec![30, 40]);
    assert_eq!(paginate_vec(items.clone(), 4, 10), vec![50]);
    assert_eq!(paginate_vec(items, 5, 2), Vec::<i32>::new());
}

#[test]
fn test_measure_staging_usage_and_quota_ignores_symlinks() {
    let dir = tempfile::tempdir().expect("tempdir");
    let outside = tempfile::tempdir().expect("outside tempdir");
    let outside_file = outside.path().join("big.bin");
    std::fs::write(&outside_file, vec![0u8; 1024]).expect("write outside");

    let sub = dir.path().join("batch-1");
    std::fs::create_dir_all(&sub).expect("create sub");
    std::fs::write(sub.join("a.pdf"), b"12345").expect("write a.pdf");
    std::fs::write(sub.join("b.pdf"), b"67890").expect("write b.pdf");

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside_file, sub.join("link.pdf")).expect("symlink file");
        std::os::unix::fs::symlink(outside.path(), dir.path().join("link-dir"))
            .expect("symlink dir");
    }

    let (bytes, files) = measure_staging_usage(dir.path()).expect("measure usage");
    assert_eq!(bytes, 10);
    assert_eq!(files, 2);

    // Missing directory reports zero usage
    let (missing_bytes, missing_files) =
        measure_staging_usage(&dir.path().join("does-not-exist")).expect("measure missing");
    assert_eq!(missing_bytes, 0);
    assert_eq!(missing_files, 0);

    // Pre-flight (strict_at_limit = true) rejects at exact limit
    let err = check_staging_quota_with_limits(dir.path(), 10, 10, true).unwrap_err();
    assert_eq!(err.status, StatusCode::INSUFFICIENT_STORAGE);
    let err = check_staging_quota_with_limits(dir.path(), 100, 2, true).unwrap_err();
    assert_eq!(err.status, StatusCode::INSUFFICIENT_STORAGE);

    // Post-stage (strict_at_limit = false) allows exact limit, rejects above limit
    assert_eq!(
        check_staging_quota_with_limits(dir.path(), 10, 2, false).unwrap(),
        (10, 2)
    );
    let err = check_staging_quota_with_limits(dir.path(), 9, 10, false).unwrap_err();
    assert_eq!(err.status, StatusCode::INSUFFICIENT_STORAGE);
    let err = check_staging_quota_with_limits(dir.path(), 100, 1, false).unwrap_err();
    assert_eq!(err.status, StatusCode::INSUFFICIENT_STORAGE);
}
