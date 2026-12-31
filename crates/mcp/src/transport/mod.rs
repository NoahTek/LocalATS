use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{header, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::ServiceExt;
use serde_json::{json, Value};

use crate::server::LocalAtsMcpServer;
use crate::state::McpState;

mod authority;
mod rate_limit;
mod sessions;
mod stdio;

#[cfg(test)]
mod tests;

use authority::{
    extract_origin_authority, extract_singleton_header, host_matches_allowed_auth,
    parse_allowed_hosts, parse_clean_authority, resolve_effective_allowed_hosts,
    NormalizedAuthority,
};
use rate_limit::{
    constant_time_eq, peer_key_from_request_with_trust, rate_limited_response,
    session_capacity_response, trust_proxy_from_env, unauthorized_response, AuthRateLimiter,
    RequestRateLimiter,
};
use sessions::{
    spawn_session_eviction_task, BoundedSessionError, BoundedSessionManager, CURRENT_PEER_KEY,
};
use stdio::BoundedLineReader;

/// Maximum allowed HTTP request body size for `/mcp` (4 MiB).
pub const MAX_REQUEST_BODY_BYTES: usize = 4 * 1024 * 1024;

/// Maximum allowed single JSON-RPC line size read from `stdin` (4 MiB).
pub const MAX_STDIO_LINE_BYTES: usize = 4 * 1024 * 1024;

/// Maximum number of concurrent active HTTP MCP sessions retained in memory.
pub const MAX_ACTIVE_SESSIONS: usize = 128;

/// Maximum number of concurrent active HTTP MCP sessions per peer IP.
pub const MAX_SESSIONS_PER_IP: usize = 16;

/// Idle timeout for HTTP MCP sessions before they are evicted.
pub const SESSION_IDLE_TIMEOUT: Duration = Duration::from_secs(300);

/// Interval for eager background eviction of expired HTTP MCP sessions.
pub const SESSION_EVICT_INTERVAL: Duration = Duration::from_secs(60);

/// Maximum duration to wait for `initialize` after HTTP session creation.
pub const SESSION_INIT_TIMEOUT: Duration = Duration::from_secs(60);

/// Maximum number of concurrent heavy MCP tool operations (shared with [`McpState`]).
pub const MAX_CONCURRENT_HEAVY_WORK: usize = crate::state::MAX_CONCURRENT_HEAVY_WORK;

/// Default timeout applied to HTTP MCP requests.
pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// Maximum failed Bearer authentication attempts per peer within the rate-limit window.
pub const AUTH_RATE_LIMIT_MAX_FAILURES: u32 = 10;

/// Sliding window for per-IP failed authentication rate limiting.
pub const AUTH_RATE_LIMIT_WINDOW: Duration = Duration::from_secs(60);

/// Maximum number of distinct peer entries tracked by the auth rate limiter.
pub const AUTH_RATE_LIMIT_MAX_ENTRIES: usize = 4096;

/// Maximum total HTTP requests per peer within [`REQUEST_RATE_LIMIT_WINDOW`].
pub const REQUEST_RATE_LIMIT_MAX: u32 = 300;

/// Sliding window for per-IP general HTTP request rate limiting.
pub const REQUEST_RATE_LIMIT_WINDOW: Duration = Duration::from_secs(60);

#[derive(Clone)]
struct HttpSecurityState {
    auth_token: Option<String>,
    effective_allowed_hosts: Vec<NormalizedAuthority>,
    auth_limiter: Arc<AuthRateLimiter>,
    request_limiter: Arc<RequestRateLimiter>,
    session_manager: Arc<BoundedSessionManager>,
    request_timeout: Duration,
    trust_proxy: bool,
}

/// Serve `LocalAtsMcpServer` over `stdin`/`stdout` JSON-RPC 2.0 framing.
///
/// Enforces [`MAX_STDIO_LINE_BYTES`] per message line before deserialization,
/// ensures graceful shutdown on `SIGINT`/`SIGTERM`, and never writes
/// non-protocol bytes to `stdout`.
pub async fn serve_stdio(state: McpState) -> anyhow::Result<()> {
    let server = LocalAtsMcpServer::new(state);
    let bounded_stdin = BoundedLineReader::new(tokio::io::stdin(), MAX_STDIO_LINE_BYTES);
    let running = tokio::select! {
        res = server.serve((bounded_stdin, tokio::io::stdout())) => res?,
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

fn build_streamable_config(
    effective_allowed_hosts: &[NormalizedAuthority],
) -> StreamableHttpServerConfig {
    let mut config = StreamableHttpServerConfig::default();
    config.max_request_body_bytes = MAX_REQUEST_BODY_BYTES;
    if !effective_allowed_hosts.is_empty() {
        config = config.with_allowed_hosts(
            effective_allowed_hosts
                .iter()
                .map(NormalizedAuthority::format_authority),
        );
    } else {
        config = config.disable_allowed_hosts();
    }
    config
}

/// Build the Axum router exposing `/mcp` (Streamable HTTP) and `/health`.
///
/// Library callers should serve the returned router via
/// `into_make_service_with_connect_info::<SocketAddr>()` so rate limiting and
/// per-IP session caps isolate clients accurately; without `ConnectInfo`,
/// requests share the `"unknown"` peer bucket (unless a trusted proxy header applies).
///
/// # Panics
/// Panics if `auth_token` is `Some` and empty or whitespace-only.
pub fn build_http_router(
    state: McpState,
    auth_token: Option<String>,
    loopback_only: bool,
) -> Router {
    build_http_router_with_allowed_hosts(state, auth_token, loopback_only, Vec::new())
}

/// Build the Axum router exposing `/mcp` with an explicit `Host` allowlist.
///
/// Library callers should serve the returned router via
/// `into_make_service_with_connect_info::<SocketAddr>()` so rate limiting and
/// per-IP session caps isolate clients accurately; without `ConnectInfo`,
/// requests share the `"unknown"` peer bucket (unless a trusted proxy header applies).
///
/// # Panics
/// Panics if any non-empty entry in `allowed_hosts` is malformed, or if
/// `auth_token` is `Some` and empty or whitespace-only.
pub fn build_http_router_with_allowed_hosts(
    state: McpState,
    auth_token: Option<String>,
    loopback_only: bool,
    allowed_hosts: Vec<String>,
) -> Router {
    let parsed_hosts = parse_allowed_hosts(&allowed_hosts)
        .expect("invalid --allowed-hosts entry passed to build_http_router_with_allowed_hosts");
    let effective_allowed_hosts = resolve_effective_allowed_hosts(loopback_only, &parsed_hosts);
    let config = build_streamable_config(&effective_allowed_hosts);
    build_http_router_with_config(state, auth_token, effective_allowed_hosts, config)
}

fn build_http_router_with_config(
    state: McpState,
    auth_token: Option<String>,
    effective_allowed_hosts: Vec<NormalizedAuthority>,
    config: StreamableHttpServerConfig,
) -> Router {
    let session_manager = Arc::new(BoundedSessionManager::new(
        MAX_ACTIVE_SESSIONS,
        SESSION_IDLE_TIMEOUT,
        SESSION_INIT_TIMEOUT,
    ));
    build_http_router_with_session_manager(
        state,
        auth_token,
        effective_allowed_hosts,
        config,
        session_manager,
        Arc::new(AuthRateLimiter::new()),
        DEFAULT_REQUEST_TIMEOUT,
    )
}

fn normalize_auth_token(auth_token: Option<String>) -> anyhow::Result<Option<String>> {
    match auth_token {
        None => Ok(None),
        Some(raw) => {
            let trimmed = raw.trim().to_string();
            if trimmed.is_empty() {
                anyhow::bail!(
                    "Authentication token (--token / LOCALATS_TOKEN) must not be empty or whitespace-only"
                );
            }
            Ok(Some(trimmed))
        }
    }
}

fn build_http_router_with_session_manager(
    state: McpState,
    auth_token: Option<String>,
    effective_allowed_hosts: Vec<NormalizedAuthority>,
    config: StreamableHttpServerConfig,
    session_manager: Arc<BoundedSessionManager>,
    auth_limiter: Arc<AuthRateLimiter>,
    request_timeout: Duration,
) -> Router {
    let state = state.with_require_ingest_roots(true);
    let normalized_token = normalize_auth_token(auth_token)
        .expect("empty or whitespace-only auth_token passed to build_http_router");

    let security_state = HttpSecurityState {
        auth_token: normalized_token,
        effective_allowed_hosts,
        auth_limiter,
        request_limiter: Arc::new(RequestRateLimiter::new()),
        session_manager: Arc::clone(&session_manager),
        request_timeout,
        trust_proxy: trust_proxy_from_env(),
    };

    if tokio::runtime::Handle::try_current().is_ok() {
        spawn_session_eviction_task(&session_manager);
    }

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

    let normalized_token = normalize_auth_token(auth_token)?;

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

    let parsed_hosts = parse_allowed_hosts(&allowed_hosts)?;
    let effective_allowed_hosts = resolve_effective_allowed_hosts(loopback_only, &parsed_hosts);
    let config = build_streamable_config(&effective_allowed_hosts);
    let cancel_token = config.cancellation_token.clone();

    let app =
        build_http_router_with_config(state, normalized_token, effective_allowed_hosts, config);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!(%addr, loopback_only, "LocalATS MCP HTTP server listening");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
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

async fn security_guard(
    State(state): State<HttpSecurityState>,
    req: Request,
    next: Next,
) -> Response {
    let peer_key = peer_key_from_request_with_trust(&req, state.trust_proxy);
    let headers = req.headers();

    if !state.effective_allowed_hosts.is_empty() {
        let host = match extract_singleton_header(headers, header::HOST) {
            Ok(Some(h)) => h,
            Ok(None) | Err(_) => return StatusCode::FORBIDDEN.into_response(),
        };
        let Some(host_auth) = parse_clean_authority(host) else {
            return StatusCode::FORBIDDEN.into_response();
        };
        if !host_matches_allowed_auth(&host_auth, &state.effective_allowed_hosts) {
            return StatusCode::FORBIDDEN.into_response();
        }

        let origin = match extract_singleton_header(headers, header::ORIGIN) {
            Ok(o) => o,
            Err(status) => return status.into_response(),
        };
        if let Some(origin) = origin {
            let Some(parsed_origin) = extract_origin_authority(origin) else {
                return StatusCode::FORBIDDEN.into_response();
            };
            let origin_allowed = state
                .effective_allowed_hosts
                .iter()
                .any(|allowed| parsed_origin.matches_allowed_entry(allowed));
            let matches_host_or_explicit_allowed = parsed_origin.matches_request_host(&host_auth)
                || state.effective_allowed_hosts.iter().any(|allowed| {
                    allowed.port.is_some() && parsed_origin.matches_allowed_entry(allowed)
                });
            if !origin_allowed || !matches_host_or_explicit_allowed {
                return StatusCode::FORBIDDEN.into_response();
            }
        }
    } else {
        let origin = match extract_singleton_header(headers, header::ORIGIN) {
            Ok(o) => o,
            Err(status) => return status.into_response(),
        };
        if let Some(origin) = origin {
            let Some(parsed_origin) = extract_origin_authority(origin) else {
                return StatusCode::FORBIDDEN.into_response();
            };
            let host = match extract_singleton_header(headers, header::HOST) {
                Ok(Some(h)) => h,
                Ok(None) | Err(_) => return StatusCode::FORBIDDEN.into_response(),
            };
            let Some(host_auth) = parse_clean_authority(host) else {
                return StatusCode::FORBIDDEN.into_response();
            };
            if !parsed_origin.matches_request_host(&host_auth) {
                return StatusCode::FORBIDDEN.into_response();
            }
        }
    }

    if let Some(retry_after) = state
        .request_limiter
        .check_and_record(&peer_key, Instant::now())
    {
        return rate_limited_response(retry_after);
    }

    if let Some(ref expected) = state.auth_token {
        let now = Instant::now();
        if let Some(retry_after) = state.auth_limiter.check_blocked(&peer_key, now) {
            return rate_limited_response(retry_after);
        }

        let mut auth_values = headers.get_all(header::AUTHORIZATION).iter();
        let Some(auth_header) = auth_values.next() else {
            state.auth_limiter.record_failure(&peer_key, now);
            return unauthorized_response();
        };
        if auth_values.next().is_some() {
            state.auth_limiter.record_failure(&peer_key, now);
            return unauthorized_response();
        }
        let authorized = auth_header
            .to_str()
            .ok()
            .and_then(|s| s.strip_prefix("Bearer "))
            .map(|token| constant_time_eq(token.as_bytes(), expected.as_bytes()))
            .unwrap_or(false);
        if !authorized {
            state.auth_limiter.record_failure(&peer_key, now);
            return unauthorized_response();
        }

        state.auth_limiter.reset(&peer_key);
    }

    // Pre-check session capacity for session-less POST /mcp requests so clients
    // receive 503/429 with Retry-After instead of rmcp's generic HTTP 500.
    if req.method() == Method::POST && !headers.contains_key("mcp-session-id") {
        if let Err(err) = state.session_manager.check_capacity(&peer_key).await {
            let status = match err {
                BoundedSessionError::MaxSessionsReached(_) => StatusCode::SERVICE_UNAVAILABLE,
                BoundedSessionError::MaxSessionsPerIpReached(_) => StatusCode::TOO_MANY_REQUESTS,
                BoundedSessionError::Inner(_) => StatusCode::INTERNAL_SERVER_ERROR,
            };
            return session_capacity_response(status, err.to_string());
        }
    }

    // Exempt GET /mcp SSE streams from the per-request timeout so long-lived event streams
    // are not killed after DEFAULT_REQUEST_TIMEOUT.
    if req.method() == Method::GET {
        return CURRENT_PEER_KEY.scope(peer_key, next.run(req)).await;
    }

    let timeout = state.request_timeout;
    let run = CURRENT_PEER_KEY.scope(peer_key, next.run(req));

    match tokio::time::timeout(timeout, run).await {
        Ok(resp) => resp,
        Err(_) => StatusCode::REQUEST_TIMEOUT.into_response(),
    }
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
