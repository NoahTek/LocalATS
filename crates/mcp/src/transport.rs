use std::net::SocketAddr;

use axum::extract::{Request, State};
use axum::http::{header, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::ServiceExt;
use serde_json::{json, Value};

use crate::server::LocalAtsMcpServer;
use crate::state::McpState;

#[derive(Clone)]
struct HttpSecurityState {
    auth_token: Option<String>,
    loopback_only: bool,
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

/// Build the Axum router exposing `/mcp` (Streamable HTTP) and `/health`.
pub fn build_http_router(
    state: McpState,
    auth_token: Option<String>,
    loopback_only: bool,
) -> Router {
    let config = if loopback_only {
        StreamableHttpServerConfig::default()
    } else {
        StreamableHttpServerConfig::default().disable_allowed_hosts()
    };
    build_http_router_with_config(state, auth_token, loopback_only, config)
}

fn build_http_router_with_config(
    state: McpState,
    auth_token: Option<String>,
    loopback_only: bool,
    config: StreamableHttpServerConfig,
) -> Router {
    let normalized_token = auth_token
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let security_state = HttpSecurityState {
        auth_token: normalized_token,
        loopback_only,
    };

    let session_manager = std::sync::Arc::new(LocalSessionManager::default());
    let mcp_service = StreamableHttpService::new(
        move || Ok(LocalAtsMcpServer::new(state.clone())),
        session_manager,
        config,
    );

    let mcp_router = Router::new()
        .nest_service("/mcp", mcp_service)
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

    let config = if loopback_only {
        StreamableHttpServerConfig::default()
    } else {
        StreamableHttpServerConfig::default().disable_allowed_hosts()
    };
    let cancel_token = config.cancellation_token.clone();

    let app = build_http_router_with_config(state, normalized_token, loopback_only, config);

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

fn is_loopback_host(host_header: &str) -> bool {
    let host_only = if let Some(rest) = host_header.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host_header.split(':').next().unwrap_or("")
    };
    matches!(
        host_only.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "::1"
    )
}

fn extract_origin_host(origin: &str) -> Option<&str> {
    let rest = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))?;
    Some(rest.split('/').next().unwrap_or(rest))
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

async fn security_guard(
    State(state): State<HttpSecurityState>,
    req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let headers = req.headers();

    if state.loopback_only {
        if let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
            if !is_loopback_host(host) {
                return Err(StatusCode::FORBIDDEN);
            }
        }

        let is_mutating = matches!(
            *req.method(),
            Method::POST | Method::PUT | Method::PATCH | Method::DELETE
        );
        if is_mutating {
            if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
                let valid = extract_origin_host(origin)
                    .map(is_loopback_host)
                    .unwrap_or(false);
                if !valid {
                    return Err(StatusCode::FORBIDDEN);
                }
            }
        }
    }

    if let Some(ref expected) = state.auth_token {
        if *req.method() != Method::OPTIONS {
            let authorized = headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.strip_prefix("Bearer "))
                .map(|token| constant_time_eq(token.as_bytes(), expected.as_bytes()))
                .unwrap_or(false);
            if !authorized {
                return Err(StatusCode::UNAUTHORIZED);
            }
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

        let (status, _) = send_raw_http(
            addr,
            "POST /mcp HTTP/1.1\r\nHost: evil.example.com\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        )
        .await;
        assert_eq!(status, 403);

        let (status, _) = send_raw_http(
            addr,
            "POST /mcp HTTP/1.1\r\nHost: localhost:3001\r\nOrigin: https://evil.example.com\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        )
        .await;
        assert_eq!(status, 403);
    }

    #[tokio::test]
    async fn security_guard_enforces_bearer_token() {
        let addr = spawn_test_server(Some("my-secret-token".to_string()), true).await;

        let (status, _) = send_raw_http(
            addr,
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        )
        .await;
        assert_eq!(status, 401);

        let (status, _) = send_raw_http(
            addr,
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nAuthorization: Bearer wrong-token\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        )
        .await;
        assert_eq!(status, 401);

        let (status, _) = send_raw_http(
            addr,
            "OPTIONS /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_ne!(status, 401);
        assert_ne!(status, 403);

        let (status, _) = send_raw_http(
            addr,
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:3001\r\nAuthorization: Bearer my-secret-token\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
        )
        .await;
        assert_ne!(status, 401);
        assert_ne!(status, 403);
    }

    #[tokio::test]
    async fn serve_http_rejects_non_loopback_without_token() {
        let err = serve_http(test_state(), "0.0.0.0:3001", None, false)
            .await
            .expect_err("should refuse unauthenticated non-loopback bind");
        assert!(err.to_string().contains("non-loopback"));
    }
}
