use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{ConnectInfo, Request};
use localats_core::db::Database;
use rmcp::transport::streamable_http_server::session::SessionManager;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::authority::default_loopback_authorities;
use super::rate_limit::{
    constant_time_eq, parse_trust_proxy_value, peer_key_from_request_with_trust, AuthRateLimiter,
    RequestRateLimiter,
};
use super::sessions::{
    spawn_session_eviction_task, BoundedSessionError, BoundedSessionManager, CURRENT_PEER_KEY,
};
use super::stdio::BoundedLineReader;
use super::{
    build_http_router, build_http_router_with_allowed_hosts,
    build_http_router_with_session_manager, build_streamable_config, security_guard, serve_http,
    HttpSecurityState, DEFAULT_REQUEST_TIMEOUT,
};
use crate::state::McpState;

fn test_state() -> McpState {
    let db = Database::open_in_memory().expect("in-memory db");
    McpState::new(db, false)
}

async fn spawn_test_server(auth_token: Option<String>, loopback_only: bool) -> SocketAddr {
    let app = build_http_router(test_state(), auth_token, loopback_only);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

async fn send_raw_http(addr: SocketAddr, request: &str) -> (u16, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    stream.write_all(request.as_bytes()).await.expect("write");
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.expect("read");
    let resp = String::from_utf8_lossy(&buf).to_string();
    let status_line = resp.lines().next().unwrap_or("");
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);
    (status_code, resp)
}

#[tokio::test]
async fn health_endpoint_returns_ok() {
    let addr = spawn_test_server(Some("secret-token".to_string()), true).await;
    let (status, body) = send_raw_http(
        addr,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(status, 200);
    assert!(body.contains(r#"{"status":"ok"}"#));
}

#[tokio::test]
async fn security_guard_enforces_loopback_host_and_origin() {
    let addr = spawn_test_server(None, true).await;

    // Missing Host header rejected on loopback.
    let (status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(status, 403);

    // Spoofed/malformed Host headers rejected.
    for bad_host in [
        "evil.example.com",
        "localhost:80@evil.com",
        "localhost:3001.evil.com",
        "[::1]evil.com",
        "127.0.0.1.evil.com",
    ] {
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: {bad_host}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
        );
        let (status, _) = send_raw_http(addr, &req).await;
        assert_eq!(status, 403, "Host '{bad_host}' must be rejected");
    }

    // Spoofed/malformed Origin headers rejected on POST and GET (SSE).
    for bad_origin in [
        "https://evil.example.com",
        "http://localhost:80@evil.com",
        "http://localhost:3001.evil.com",
        "http://[::1]evil.com",
        "null",
    ] {
        let post_req = format!(
            "POST /mcp HTTP/1.1\r\nHost: localhost:3001\r\nOrigin: {bad_origin}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
        );
        let (status, _) = send_raw_http(addr, &post_req).await;
        assert_eq!(status, 403, "POST Origin '{bad_origin}' must be rejected");

        let get_req = format!(
            "GET /mcp HTTP/1.1\r\nHost: localhost:3001\r\nOrigin: {bad_origin}\r\nConnection: close\r\n\r\n"
        );
        let (status, _) = send_raw_http(addr, &get_req).await;
        assert_eq!(status, 403, "GET Origin '{bad_origin}' must be rejected");
    }

    // Valid loopback IPv6 host + origin accepted by guard.
    let (status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: [::1]:3001\r\nOrigin: http://[::1]:3001\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_ne!(status, 403);
}

#[tokio::test]
async fn security_guard_rejects_cross_port_and_cross_host_origins() {
    // Loopback mode: effective_allowed_hosts is [localhost, 127.0.0.1, ::1] (no ports).
    let loopback_addr = spawn_test_server(None, true).await;

    for (host, origin) in [
        ("localhost:3001", "http://localhost:9999"),
        ("localhost:3001", "http://127.0.0.1:3001"),
        ("127.0.0.1:3001", "http://localhost:3001"),
        ("127.0.0.1:3001", "http://[::1]:3001"),
        ("localhost", "http://localhost:8080"),
        ("localhost", "http://localhost:443"),
        ("localhost", "https://localhost:80"),
        ("localhost:80", "https://localhost"),
        ("localhost:8443", "https://localhost"),
        ("localhost:3001", "ftp://localhost:3001"),
        ("localhost:3001", "javascript:alert(1)"),
        ("localhost:3001", "http://localhost:3001/path"),
        ("localhost:3001", "http://localhost:3001?q=1"),
    ] {
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
        );
        let (status, _) = send_raw_http(loopback_addr, &req).await;
        assert_eq!(
            status, 403,
            "Expected 403 for Host '{host}' + Origin '{origin}'"
        );
    }

    for (host, origin) in [
        ("localhost:3001", "http://localhost:3001"),
        ("localhost", "http://localhost:80"),
        ("localhost:80", "http://localhost"),
        ("localhost", "https://localhost:443"),
        ("localhost:443", "https://localhost"),
        ("localhost", "https://localhost"),
    ] {
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
        );
        let (status, _) = send_raw_http(loopback_addr, &req).await;
        assert_ne!(
            status, 403,
            "Expected non-403 for Host '{host}' + Origin '{origin}'"
        );
    }

    // Explicit allowed_hosts with one host-only entry and one host:port entry.
    let app = build_http_router_with_allowed_hosts(
        test_state(),
        None,
        false,
        vec![
            "api.example.com".to_string(),
            "internal.local:8443".to_string(),
            "other.example.com".to_string(),
        ],
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // Cross-port and cross-host (without explicit host:port entry) rejected.
    for (host, origin) in [
        ("api.example.com", "https://api.example.com:8443"),
        ("api.example.com", "https://other.example.com"),
        ("internal.local:8443", "https://api.example.com"),
        ("api.example.com", "https://internal.local:9999"),
    ] {
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
        );
        let (status, _) = send_raw_http(addr, &req).await;
        assert_eq!(
            status, 403,
            "Expected 403 for allowed_hosts Host '{host}' + Origin '{origin}'"
        );
    }

    // Matching request Host (normalized default port) and explicit host:port entry accepted.
    for (host, origin) in [
        ("api.example.com", "https://api.example.com:443"),
        ("api.example.com:443", "https://api.example.com"),
        ("internal.local:8443", "https://internal.local:8443"),
        ("api.example.com", "https://internal.local:8443"),
    ] {
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: {host}\r\nOrigin: {origin}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
        );
        let (status, _) = send_raw_http(addr, &req).await;
        assert_ne!(
            status, 403,
            "Expected non-403 for allowed_hosts Host '{host}' + Origin '{origin}'"
        );
    }
}

#[tokio::test]
async fn security_guard_enforces_bearer_token() {
    let addr = spawn_test_server(Some("my-secret-token".to_string()), true).await;

    let (status, resp) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(status, 401);
    assert!(
        resp.to_ascii_lowercase()
            .contains("www-authenticate: bearer"),
        "missing WWW-Authenticate header: {resp}"
    );

    let (status, resp) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nAuthorization: Bearer wrong-token\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(status, 401);
    assert!(
        resp.to_ascii_lowercase()
            .contains("www-authenticate: bearer"),
        "missing WWW-Authenticate header: {resp}"
    );

    // OPTIONS no longer bypasses auth.
    let (status, _) = send_raw_http(
        addr,
        "OPTIONS /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(status, 401);

    let (status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nAuthorization: Bearer my-secret-token\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_ne!(status, 401);
    assert_ne!(status, 403);
}

#[tokio::test]
async fn security_guard_enforces_allowed_hosts_for_non_loopback() {
    let app = build_http_router_with_allowed_hosts(
        test_state(),
        None,
        false,
        vec![
            "api.example.com".to_string(),
            "internal.local:8443".to_string(),
        ],
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let (status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: evil.example.com\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(status, 403);

    let (status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: internal.local:9999\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(status, 403);

    let (status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: api.example.com\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_ne!(status, 403);

    let (status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: internal.local:8443\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_ne!(status, 403);
}

#[tokio::test]
async fn serve_http_rejects_non_loopback_without_token() {
    let err = serve_http(test_state(), "0.0.0.0:3001", None, false, Vec::new())
        .await
        .expect_err("should refuse unauthenticated non-loopback bind");
    assert!(err.to_string().contains("non-loopback"));
}

#[tokio::test]
async fn serve_http_rejects_empty_or_whitespace_token() {
    for bad in ["", "   ", "\t\n"] {
        let err = serve_http(
            test_state(),
            "127.0.0.1:0",
            Some(bad.to_string()),
            false,
            Vec::new(),
        )
        .await
        .expect_err("empty/whitespace token must be rejected");
        assert!(
            err.to_string().contains("must not be empty"),
            "unexpected error for {bad:?}: {err}"
        );
    }
}

#[test]
#[should_panic(expected = "empty or whitespace-only auth_token")]
fn build_http_router_panics_on_whitespace_token() {
    let _ = build_http_router(test_state(), Some("   ".to_string()), true);
}

#[tokio::test]
async fn serve_http_rejects_malformed_allowed_hosts() {
    for bad in [
        "https://api.example.com",
        "user@api.example.com",
        "api.example.com/path",
        "bad host",
        "api.example.com:99999",
    ] {
        let err = serve_http(
            test_state(),
            "127.0.0.1:0",
            None,
            false,
            vec!["good.example.com".to_string(), bad.to_string()],
        )
        .await
        .expect_err(&format!("expected malformed host '{bad}' to fail startup"));
        assert!(
            err.to_string().contains("Invalid --allowed-hosts entry"),
            "unexpected error for '{bad}': {err}"
        );
    }
}

#[tokio::test]
async fn security_guard_reconciles_loopback_with_allowed_hosts() {
    let app = build_http_router_with_allowed_hosts(
        test_state(),
        None,
        true,
        vec!["proxy.example.com".to_string()],
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let (status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: proxy.example.com\r\nOrigin: https://proxy.example.com\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_ne!(status, 403);

    let (status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: localhost:3001\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(status, 403);

    let (status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: proxy.example.com\r\nOrigin: https://evil.example.com\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn security_guard_validates_origin_on_non_loopback() {
    let app = build_http_router(test_state(), None, false);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let (status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: api.example.com:8443\r\nOrigin: https://evil.example.com\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(status, 403);

    let (status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: api.example.com:8443\r\nOrigin: https://api.example.com:8443\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_ne!(status, 403);

    let (status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: api.example.com:8443\r\nOrigin: null\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(status, 403);
}

#[tokio::test]
async fn security_guard_rejects_duplicate_authorization_headers() {
    let addr = spawn_test_server(Some("my-secret-token".to_string()), true).await;

    let (status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nAuthorization: Bearer my-secret-token\r\nAuthorization: Bearer wrong\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(status, 401);

    let (status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nAuthorization: Bearer my-secret-token\r\nAuthorization: Bearer my-secret-token\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(status, 401);
}

#[test]
fn constant_time_eq_handles_length_differences() {
    assert!(constant_time_eq(b"secret", b"secret"));
    assert!(!constant_time_eq(b"secret", b"secre"));
    assert!(!constant_time_eq(b"secret", b"secret1"));
    assert!(!constant_time_eq(b"", b"a"));
    let long_a = vec![b'x'; 256];
    let long_b = vec![b'x'; 512];
    assert!(!constant_time_eq(&long_a, &long_b));
}

#[tokio::test]
async fn bounded_session_manager_caps_and_evicts_idle_sessions() {
    let mgr = BoundedSessionManager::new(2, Duration::from_millis(40), Duration::from_secs(10));

    let (id1, _t1) = mgr.create_session().await.expect("session 1");
    let (id2, _t2) = mgr.create_session().await.expect("session 2");

    // Cap reached while both are active.
    assert!(matches!(
        mgr.create_session().await,
        Err(BoundedSessionError::MaxSessionsReached(2))
    ));

    // Closing one frees a slot immediately.
    mgr.close_session(&id1).await.expect("close session 1");
    let (id3, _t3) = mgr.create_session().await.expect("session 3");
    assert!(mgr.has_session(&id2).await.expect("has session 2"));
    assert!(mgr.has_session(&id3).await.expect("has session 3"));

    // After idle timeout, expired sessions are evicted on create.
    tokio::time::sleep(Duration::from_millis(60)).await;
    let (id4, _t4) = mgr
        .create_session()
        .await
        .expect("session 4 after idle eviction");
    assert!(!mgr.has_session(&id2).await.expect("id2 evicted"));
    assert!(!mgr.has_session(&id3).await.expect("id3 evicted"));
    assert!(mgr.has_session(&id4).await.expect("id4 active"));
}

#[tokio::test]
async fn bounded_session_manager_enforces_per_ip_cap() {
    let mgr = BoundedSessionManager::with_per_ip_limit(
        10,
        2,
        Duration::from_secs(60),
        Duration::from_secs(60),
    );
    let (_a, _ta) = CURRENT_PEER_KEY
        .scope("10.0.0.1".to_string(), mgr.create_session())
        .await
        .expect("peer 1 session 1");
    let (_b, _tb) = CURRENT_PEER_KEY
        .scope("10.0.0.1".to_string(), mgr.create_session())
        .await
        .expect("peer 1 session 2");

    assert!(matches!(
        CURRENT_PEER_KEY
            .scope("10.0.0.1".to_string(), mgr.create_session())
            .await,
        Err(BoundedSessionError::MaxSessionsPerIpReached(2))
    ));

    // Another IP can still create a session.
    let (_c, _tc) = CURRENT_PEER_KEY
        .scope("10.0.0.2".to_string(), mgr.create_session())
        .await
        .expect("peer 2 session 1");
}

#[tokio::test]
async fn max_sessions_reached_returns_http_503() {
    let effective_allowed_hosts = default_loopback_authorities();
    let config = build_streamable_config(&effective_allowed_hosts);
    let session_manager = Arc::new(BoundedSessionManager::new(
        1,
        Duration::from_secs(60),
        Duration::from_secs(60),
    ));
    let app = build_http_router_with_session_manager(
        test_state(),
        None,
        effective_allowed_hosts,
        config,
        session_manager,
        Arc::new(AuthRateLimiter::new()),
        DEFAULT_REQUEST_TIMEOUT,
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    let init_body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1.0"}}}"#;
    let init_req = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{init_body}",
        init_body.len()
    );

    let (status1, _resp1) = send_raw_http(addr, &init_req).await;
    assert_eq!(status1, 200, "first initialize should succeed");

    let (status2, resp2) = send_raw_http(addr, &init_req).await;
    assert_eq!(status2, 503, "expected 503 for MaxSessionsReached: {resp2}");
    assert!(
        resp2.contains("Maximum active MCP HTTP sessions reached"),
        "unexpected error body: {resp2}"
    );
    assert!(
        resp2.to_ascii_lowercase().contains("retry-after: 5"),
        "expected Retry-After header: {resp2}"
    );
}

#[tokio::test]
async fn auth_rate_limiter_blocks_after_repeated_failures() {
    let effective_allowed_hosts = default_loopback_authorities();
    let config = build_streamable_config(&effective_allowed_hosts);
    let session_manager = Arc::new(BoundedSessionManager::new(
        4,
        Duration::from_secs(60),
        Duration::from_secs(60),
    ));
    let limiter = Arc::new(AuthRateLimiter::with_config(2, Duration::from_secs(60), 16));
    let app = build_http_router_with_session_manager(
        test_state(),
        Some("correct-token".to_string()),
        effective_allowed_hosts,
        config,
        session_manager,
        limiter,
        DEFAULT_REQUEST_TIMEOUT,
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    let bad_req = "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nAuthorization: Bearer wrong\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";
    let (s1, _) = send_raw_http(addr, bad_req).await;
    let (s2, _) = send_raw_http(addr, bad_req).await;
    let (s3, resp3) = send_raw_http(addr, bad_req).await;
    assert_eq!(s1, 401);
    assert_eq!(s2, 401);
    assert_eq!(s3, 429);
    assert!(
        resp3.to_ascii_lowercase().contains("retry-after:"),
        "missing Retry-After header: {resp3}"
    );
}

#[tokio::test]
async fn bounded_line_reader_enforces_line_byte_limit() {
    let valid = b"{\"ok\":true}\n{\"second\":2}\n";
    let mut reader = BoundedLineReader::new(std::io::Cursor::new(&valid[..]), 16);
    let mut out = Vec::new();
    reader
        .read_to_end(&mut out)
        .await
        .expect("valid lines should pass");
    assert_eq!(out, valid);

    let oversized = b"0123456789abcdefX\n";
    let mut reader = BoundedLineReader::new(std::io::Cursor::new(&oversized[..]), 16);
    let mut buf = vec![0u8; 64];
    let err = reader
        .read(&mut buf)
        .await
        .expect_err("oversized line must fail");
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
}

#[test]
fn trust_proxy_parsing_and_peer_key_extraction() {
    for truthy in ["1", "true", "TRUE", "Yes", " on "] {
        assert!(
            parse_trust_proxy_value(Some(truthy)),
            "expected '{truthy}' to be truthy"
        );
    }
    for falsy in [
        None,
        Some(""),
        Some("0"),
        Some("false"),
        Some("no"),
        Some("off"),
        Some("invalid"),
    ] {
        assert!(
            !parse_trust_proxy_value(falsy),
            "expected {falsy:?} to be falsy"
        );
    }

    let mut req = Request::builder()
        .uri("/mcp")
        .header("x-forwarded-for", "198.51.100.1, 203.0.113.7")
        .body(axum::body::Body::empty())
        .expect("request");
    let socket_addr: SocketAddr = "127.0.0.1:43210".parse().expect("socket addr");
    req.extensions_mut().insert(ConnectInfo(socket_addr));

    assert_eq!(peer_key_from_request_with_trust(&req, false), "127.0.0.1");
    assert_eq!(peer_key_from_request_with_trust(&req, true), "203.0.113.7");
}

async fn spawn_guard_router(
    security_state: HttpSecurityState,
    handler_delay: Duration,
) -> SocketAddr {
    let app = axum::Router::new()
        .route(
            "/mcp",
            axum::routing::get(move || async move {
                if !handler_delay.is_zero() {
                    tokio::time::sleep(handler_delay).await;
                }
                "ok"
            })
            .post(move || async move {
                if !handler_delay.is_zero() {
                    tokio::time::sleep(handler_delay).await;
                }
                "ok"
            }),
        )
        .layer(axum::middleware::from_fn_with_state(
            security_state,
            security_guard,
        ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    addr
}

#[tokio::test]
async fn request_timeout_returns_http_408_and_exempts_get() {
    assert_eq!(DEFAULT_REQUEST_TIMEOUT, Duration::from_secs(60));

    let security_state = HttpSecurityState {
        auth_token: None,
        effective_allowed_hosts: default_loopback_authorities(),
        auth_limiter: Arc::new(AuthRateLimiter::new()),
        request_limiter: Arc::new(RequestRateLimiter::new()),
        session_manager: Arc::new(BoundedSessionManager::new(
            4,
            Duration::from_secs(60),
            Duration::from_secs(60),
        )),
        request_timeout: Duration::from_millis(25),
        trust_proxy: false,
    };
    let addr = spawn_guard_router(security_state, Duration::from_millis(120)).await;

    let (post_status, _) = send_raw_http(
        addr,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(
        post_status, 408,
        "slow POST must return 408 Request Timeout"
    );

    let (get_status, _) = send_raw_http(
        addr,
        "GET /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(
        get_status, 200,
        "GET SSE endpoint must be exempt from request timeout"
    );
}

#[tokio::test]
async fn security_guard_respects_trust_proxy_setting_end_to_end() {
    // trust_proxy = true: rate limiting isolates peers by the rightmost X-Forwarded-For IP.
    let trusted_state = HttpSecurityState {
        auth_token: None,
        effective_allowed_hosts: default_loopback_authorities(),
        auth_limiter: Arc::new(AuthRateLimiter::new()),
        request_limiter: Arc::new(RequestRateLimiter::with_config(
            1,
            Duration::from_secs(60),
            16,
        )),
        session_manager: Arc::new(BoundedSessionManager::new(
            4,
            Duration::from_secs(60),
            Duration::from_secs(60),
        )),
        request_timeout: DEFAULT_REQUEST_TIMEOUT,
        trust_proxy: true,
    };
    let trusted_addr = spawn_guard_router(trusted_state, Duration::ZERO).await;

    let (s1, _) = send_raw_http(
        trusted_addr,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nX-Forwarded-For: 10.0.0.1, 198.51.100.1\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(s1, 200);

    // Same rightmost X-Forwarded-For IP with spoofed leading entry still shares the bucket -> 429.
    let (s2, _) = send_raw_http(
        trusted_addr,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nX-Forwarded-For: 10.0.0.99, 198.51.100.1\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(s2, 429);

    // Different rightmost X-Forwarded-For IP over the same socket IP gets its own bucket -> 200.
    let (s3, _) = send_raw_http(
        trusted_addr,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nX-Forwarded-For: 198.51.100.2\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(s3, 200);

    // trust_proxy = false: X-Forwarded-For is ignored; all requests share socket IP 127.0.0.1.
    let untrusted_state = HttpSecurityState {
        auth_token: None,
        effective_allowed_hosts: default_loopback_authorities(),
        auth_limiter: Arc::new(AuthRateLimiter::new()),
        request_limiter: Arc::new(RequestRateLimiter::with_config(
            1,
            Duration::from_secs(60),
            16,
        )),
        session_manager: Arc::new(BoundedSessionManager::new(
            4,
            Duration::from_secs(60),
            Duration::from_secs(60),
        )),
        request_timeout: DEFAULT_REQUEST_TIMEOUT,
        trust_proxy: false,
    };
    let untrusted_addr = spawn_guard_router(untrusted_state, Duration::ZERO).await;

    let (u1, _) = send_raw_http(
        untrusted_addr,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nX-Forwarded-For: 198.51.100.1\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(u1, 200);

    let (u2, _) = send_raw_http(
        untrusted_addr,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nX-Forwarded-For: 198.51.100.2\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
    )
    .await;
    assert_eq!(u2, 429);
}

#[tokio::test]
async fn background_session_eviction_task_removes_expired_sessions() {
    let mgr = Arc::new(BoundedSessionManager::new(
        4,
        Duration::from_millis(30),
        Duration::from_secs(10),
    ));
    spawn_session_eviction_task(&mgr);

    let (id, _transport) = mgr.create_session().await.expect("create session");
    assert_eq!(mgr.session_count(), 1);

    // Wait for background eviction without calling create_session/check_capacity/has_session.
    tokio::time::timeout(Duration::from_millis(600), async {
        while mgr.session_count() > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("background eviction task should evict expired session");

    assert!(!mgr.has_session(&id).await.expect("has_session"));
}
