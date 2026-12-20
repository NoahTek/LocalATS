use std::net::SocketAddr;

use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::uri::{Authority, Uri};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::ServiceExt;
use serde_json::{json, Value};

use crate::server::LocalAtsMcpServer;
use crate::state::McpState;

/// Maximum allowed HTTP request body size for `/mcp` (4 MiB).
pub const MAX_REQUEST_BODY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone)]
struct HttpSecurityState {
    auth_token: Option<String>,
    loopback_only: bool,
    allowed_hosts: Vec<NormalizedAuthority>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NormalizedAuthority {
    host: String,
    port: Option<u16>,
}

/// Serve `LocalAtsMcpServer` over `stdin`/`stdout` JSON-RPC 2.0 framing.
///
/// Ensures graceful shutdown on `SIGINT`/`SIGTERM` and never writes non-protocol
/// bytes to `stdout`.
pub async fn serve_stdio(state: McpState) -> anyhow::Result<()> {
    let server = LocalAtsMcpServer::new(state);
    let running = tokio::select! {
        res = server.serve(rmcp::transport::io::stdio()) => res?,
        _ = shutdown_signal() => {
            tracing::info!("Shutdown signal received during stdio initialization");
            return Ok(());
        }
    };

    let ct = running.cancellation_token();
    let signal_task = tokio::spawn(async move {
        shutdown_signal().await;
        tracing::info!("Shutdown signal received, stopping stdio MCP server");
        ct.cancel();
    });

    let quit_reason = running.waiting().await?;
    signal_task.abort();
    tracing::info!(?quit_reason, "stdio MCP server stopped");
    Ok(())
}

fn clean_allowed_hosts(allowed_hosts: &[String]) -> Vec<String> {
    allowed_hosts
        .iter()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .collect()
}

fn build_streamable_config(
    loopback_only: bool,
    allowed_hosts: &[String],
) -> StreamableHttpServerConfig {
    let mut config = StreamableHttpServerConfig::default();
    config.max_request_body_bytes = MAX_REQUEST_BODY_BYTES;
    if !allowed_hosts.is_empty() {
        config = config.with_allowed_hosts(allowed_hosts.iter().cloned());
    } else if !loopback_only {
        config = config.disable_allowed_hosts();
    }
    config
}

/// Build the Axum router exposing `/mcp` (Streamable HTTP) and `/health`.
pub fn build_http_router(
    state: McpState,
    auth_token: Option<String>,
    loopback_only: bool,
) -> Router {
    build_http_router_with_allowed_hosts(state, auth_token, loopback_only, Vec::new())
}

/// Build the Axum router exposing `/mcp` with an explicit `Host` allowlist.
pub fn build_http_router_with_allowed_hosts(
    state: McpState,
    auth_token: Option<String>,
    loopback_only: bool,
    allowed_hosts: Vec<String>,
) -> Router {
    let cleaned_hosts = clean_allowed_hosts(&allowed_hosts);
    let config = build_streamable_config(loopback_only, &cleaned_hosts);
    build_http_router_with_config(state, auth_token, loopback_only, cleaned_hosts, config)
}

fn build_http_router_with_config(
    state: McpState,
    auth_token: Option<String>,
    loopback_only: bool,
    allowed_hosts: Vec<String>,
    config: StreamableHttpServerConfig,
) -> Router {
    let state = state.with_require_ingest_roots(true);
    let normalized_token = auth_token
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let parsed_allowed_hosts = allowed_hosts
        .iter()
        .filter_map(|h| parse_clean_authority(h))
        .collect();

    let security_state = HttpSecurityState {
        auth_token: normalized_token,
        loopback_only,
        allowed_hosts: parsed_allowed_hosts,
    };

    let session_manager = std::sync::Arc::new(LocalSessionManager::default());
    let mcp_service = StreamableHttpService::new(
        move || Ok(LocalAtsMcpServer::new(state.clone())),
        session_manager,
        config,
    );

    let mcp_router = Router::new()
        .nest_service("/mcp", mcp_service)
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BODY_BYTES))
        .layer(middleware::from_fn_with_state(
            security_state,
            security_guard,
        ));

    Router::new()
        .route("/health", get(health_handler))
        .merge(mcp_router)
}

/// Serve `LocalAtsMcpServer` over Streamable HTTP with security middleware and
/// graceful `SIGINT`/`SIGTERM` shutdown.
pub async fn serve_http(
    state: McpState,
    bind: &str,
    auth_token: Option<String>,
    allow_insecure_bind: bool,
    allowed_hosts: Vec<String>,
) -> anyhow::Result<()> {
    let addr: SocketAddr = bind
        .parse()
        .map_err(|e| anyhow::anyhow!("Invalid HTTP bind address '{bind}': {e}"))?;
    let loopback_only = addr.ip().is_loopback();

    let normalized_token = auth_token
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if !loopback_only && normalized_token.is_none() {
        if !allow_insecure_bind {
            anyhow::bail!(
                "Refusing to bind HTTP MCP server to non-loopback address {addr} without --token / LOCALATS_TOKEN (pass --allow-insecure-bind to override)"
            );
        }
        tracing::warn!(
            %addr,
            "WARNING: LocalATS MCP HTTP server is binding to non-loopback address without authentication token!"
        );
    }

    let cleaned_hosts = clean_allowed_hosts(&allowed_hosts);
    let config = build_streamable_config(loopback_only, &cleaned_hosts);
    let cancel_token = config.cancellation_token.clone();

    let app = build_http_router_with_config(
        state,
        normalized_token,
        loopback_only,
        cleaned_hosts,
        config,
    );

    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, loopback_only, "LocalATS MCP HTTP server listening");

    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown_signal().await;
            tracing::info!("Shutdown signal received, stopping HTTP MCP server");
            cancel_token.cancel();
        })
        .await?;

    Ok(())
}

async fn health_handler() -> Json<Value> {
    Json(json!({ "status": "ok" }))
}

fn parse_clean_authority(raw: &str) -> Option<NormalizedAuthority> {
    if raw.is_empty()
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        || raw.contains('@')
        || raw.contains('/')
        || raw.contains('?')
        || raw.contains('#')
        || raw.contains('\\')
    {
        return None;
    }

    let authority = Authority::try_from(raw).ok()?;
    if authority.as_str().contains('@') {
        return None;
    }

    let raw_host = authority.host();
    let host = if let Some(rest) = raw_host.strip_prefix('[') {
        rest.strip_suffix(']')?.to_ascii_lowercase()
    } else {
        if raw_host.contains('[') || raw_host.contains(']') {
            return None;
        }
        raw_host.to_ascii_lowercase()
    };

    if host.is_empty() {
        return None;
    }

    let port = match raw.strip_prefix('[') {
        Some(rest) => {
            let after_bracket = rest.split_once(']')?.1;
            if after_bracket.is_empty() {
                None
            } else {
                let port_str = after_bracket.strip_prefix(':')?;
                if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                Some(port_str.parse::<u16>().ok()?)
            }
        }
        None => match raw.split_once(':') {
            None => None,
            Some((_, port_str)) => {
                if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                Some(port_str.parse::<u16>().ok()?)
            }
        },
    };

    Some(NormalizedAuthority { host, port })
}

fn is_loopback_host(host_header: &str) -> bool {
    parse_clean_authority(host_header)
        .map(|auth| matches!(auth.host.as_str(), "localhost" | "127.0.0.1" | "::1"))
        .unwrap_or(false)
}

fn host_matches_allowed(host_header: &str, allowed_hosts: &[NormalizedAuthority]) -> bool {
    let Some(host) = parse_clean_authority(host_header) else {
        return false;
    };
    allowed_hosts.iter().any(|allowed| {
        allowed.host == host.host
            && match allowed.port {
                Some(port) => host.port == Some(port),
                None => true,
            }
    })
}

fn extract_origin_host(origin: &str) -> Option<String> {
    if origin.is_empty()
        || origin.chars().any(|c| c.is_whitespace() || c.is_control())
        || origin.eq_ignore_ascii_case("null")
        || origin.contains('@')
        || origin.contains('#')
        || origin.contains('\\')
    {
        return None;
    }

    let uri = Uri::try_from(origin).ok()?;
    let scheme = uri.scheme_str()?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    if uri.query().is_some() {
        return None;
    }
    let path = uri.path();
    if !path.is_empty() && path != "/" {
        return None;
    }

    let authority = uri.authority()?;
    if authority.as_str().contains('@') {
        return None;
    }
    Some(authority.as_str().to_string())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

fn unauthorized_response() -> Response {
    let mut resp = StatusCode::UNAUTHORIZED.into_response();
    resp.headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    resp
}

async fn security_guard(
    State(state): State<HttpSecurityState>,
    req: Request,
    next: Next,
) -> Result<Response, Response> {
    let headers = req.headers();

    if state.loopback_only {
        let mut host_values = headers.get_all(header::HOST).iter();
        let Some(host_header) = host_values.next() else {
            return Err(StatusCode::FORBIDDEN.into_response());
        };
        if host_values.next().is_some() {
            return Err(StatusCode::FORBIDDEN.into_response());
        }
        let Ok(host) = host_header.to_str() else {
            return Err(StatusCode::FORBIDDEN.into_response());
        };
        if !is_loopback_host(host) {
            return Err(StatusCode::FORBIDDEN.into_response());
        }

        let mut origin_values = headers.get_all(header::ORIGIN).iter();
        if let Some(origin_header) = origin_values.next() {
            if origin_values.next().is_some() {
                return Err(StatusCode::FORBIDDEN.into_response());
            }
            let Ok(origin) = origin_header.to_str() else {
                return Err(StatusCode::FORBIDDEN.into_response());
            };
            let valid = extract_origin_host(origin)
                .as_deref()
                .map(is_loopback_host)
                .unwrap_or(false);
            if !valid {
                return Err(StatusCode::FORBIDDEN.into_response());
            }
        }
    } else if !state.allowed_hosts.is_empty() {
        let mut host_values = headers.get_all(header::HOST).iter();
        let Some(host_header) = host_values.next() else {
            return Err(StatusCode::FORBIDDEN.into_response());
        };
        if host_values.next().is_some() {
            return Err(StatusCode::FORBIDDEN.into_response());
        }
        let Ok(host) = host_header.to_str() else {
            return Err(StatusCode::FORBIDDEN.into_response());
        };
        if !host_matches_allowed(host, &state.allowed_hosts) {
            return Err(StatusCode::FORBIDDEN.into_response());
        }
    }

    if let Some(ref expected) = state.auth_token {
        let authorized = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .map(|token| constant_time_eq(token.as_bytes(), expected.as_bytes()))
            .unwrap_or(false);
        if !authorized {
            return Err(unauthorized_response());
        }
    }

    Ok(next.run(req).await)
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use localats_core::db::Database;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn test_state() -> McpState {
        let db = Database::open_in_memory().expect("in-memory db");
        McpState::new(db, false)
    }

    async fn spawn_test_server(
        auth_token: Option<String>,
        loopback_only: bool,
    ) -> SocketAddr {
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
        let mut stream = tokio::net::TcpStream::connect(addr)
            .await
            .expect("connect");
        stream
            .write_all(request.as_bytes())
            .await
            .expect("write");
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
            vec!["api.example.com".to_string(), "internal.local:8443".to_string()],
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
}
