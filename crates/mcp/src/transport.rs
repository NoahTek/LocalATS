use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, DefaultBodyLimit, Request, State};
use axum::http::uri::{Authority, Uri};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use rmcp::model::{ClientJsonRpcMessage, ServerJsonRpcMessage};
use rmcp::transport::streamable_http_server::session::local::{
    LocalSessionManager, LocalSessionManagerError,
};
use rmcp::transport::streamable_http_server::session::{
    EventStore, EventStream, RestoreOutcome, SessionId, SessionManager,
};
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::ServiceExt;
use serde_json::{json, Value};
use tokio::io::{AsyncRead, ReadBuf};

use crate::server::LocalAtsMcpServer;
use crate::state::McpState;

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

tokio::task_local! {
    static CURRENT_PEER_KEY: String;
}

struct AuthFailureEntry {
    count: u32,
    window_started: Instant,
}

struct AuthRateLimiter {
    entries: Mutex<HashMap<String, AuthFailureEntry>>,
    max_failures: u32,
    window: Duration,
    max_entries: usize,
}

impl AuthRateLimiter {
    fn new() -> Self {
        Self::with_config(
            AUTH_RATE_LIMIT_MAX_FAILURES,
            AUTH_RATE_LIMIT_WINDOW,
            AUTH_RATE_LIMIT_MAX_ENTRIES,
        )
    }

    fn with_config(max_failures: u32, window: Duration, max_entries: usize) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            max_failures: max_failures.max(1),
            window,
            max_entries: max_entries.max(1),
        }
    }

    fn lock_entries(&self) -> std::sync::MutexGuard<'_, HashMap<String, AuthFailureEntry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn check_blocked(&self, key: &str, now: Instant) -> Option<Duration> {
        let mut map = self.lock_entries();
        if let Some(entry) = map.get(key) {
            let elapsed = now.duration_since(entry.window_started);
            if elapsed >= self.window {
                map.remove(key);
                return None;
            }
            if entry.count >= self.max_failures {
                return Some(self.window.saturating_sub(elapsed));
            }
        }
        None
    }

    fn record_failure(&self, key: &str, now: Instant) {
        let mut map = self.lock_entries();
        if let Some(entry) = map.get_mut(key) {
            if now.duration_since(entry.window_started) >= self.window {
                entry.count = 1;
                entry.window_started = now;
            } else {
                entry.count = entry.count.saturating_add(1);
            }
            return;
        }

        if map.len() >= self.max_entries {
            map.retain(|_, entry| now.duration_since(entry.window_started) < self.window);
        }
        if map.len() >= self.max_entries {
            if let Some(oldest_key) = map
                .iter()
                .min_by_key(|(_, entry)| entry.window_started)
                .map(|(k, _)| k.clone())
            {
                map.remove(&oldest_key);
            }
        }

        map.insert(
            key.to_string(),
            AuthFailureEntry {
                count: 1,
                window_started: now,
            },
        );
    }

    fn reset(&self, key: &str) {
        let mut map = self.lock_entries();
        map.remove(key);
    }
}

#[derive(Clone)]
struct HttpSecurityState {
    auth_token: Option<String>,
    effective_allowed_hosts: Vec<NormalizedAuthority>,
    auth_limiter: Arc<AuthRateLimiter>,
    request_timeout: Duration,
    trust_proxy: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NormalizedAuthority {
    host: String,
    port: Option<u16>,
}

impl NormalizedAuthority {
    fn format_authority(&self) -> String {
        if self.host.contains(':') {
            match self.port {
                Some(port) => format!("[{}]:{port}", self.host),
                None => format!("[{}]", self.host),
            }
        } else {
            match self.port {
                Some(port) => format!("{}:{port}", self.host),
                None => self.host.clone(),
            }
        }
    }
}

#[derive(Debug)]
struct SessionMeta {
    last_seen: Instant,
    peer_key: String,
}

#[derive(Debug)]
struct SessionTracker {
    sessions: HashMap<SessionId, SessionMeta>,
    pending_by_peer: HashMap<String, usize>,
    pending_creates: usize,
}

#[derive(Debug)]
enum BoundedSessionError {
    MaxSessionsReached(usize),
    MaxSessionsPerIpReached(usize),
    Inner(LocalSessionManagerError),
}

impl std::fmt::Display for BoundedSessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MaxSessionsReached(max) => {
                write!(f, "Maximum active MCP HTTP sessions reached ({max})")
            }
            Self::MaxSessionsPerIpReached(max) => {
                write!(
                    f,
                    "Maximum active MCP HTTP sessions per client IP reached ({max})"
                )
            }
            Self::Inner(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for BoundedSessionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::MaxSessionsReached(_) | Self::MaxSessionsPerIpReached(_) => None,
            Self::Inner(err) => Some(err),
        }
    }
}

impl From<LocalSessionManagerError> for BoundedSessionError {
    fn from(err: LocalSessionManagerError) -> Self {
        Self::Inner(err)
    }
}

struct PendingSlotGuard<'a> {
    tracker: &'a Mutex<SessionTracker>,
    peer_key: String,
    active: bool,
}

impl<'a> PendingSlotGuard<'a> {
    fn new(tracker: &'a Mutex<SessionTracker>, peer_key: String) -> Self {
        Self {
            tracker,
            peer_key,
            active: true,
        }
    }

    fn complete(mut self, id: &SessionId) {
        let mut guard = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        guard.pending_creates = guard.pending_creates.saturating_sub(1);
        decrement_peer_pending(&mut guard.pending_by_peer, &self.peer_key);
        guard.sessions.insert(
            id.clone(),
            SessionMeta {
                last_seen: Instant::now(),
                peer_key: std::mem::take(&mut self.peer_key),
            },
        );
        self.active = false;
    }
}

impl Drop for PendingSlotGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            let mut guard = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            guard.pending_creates = guard.pending_creates.saturating_sub(1);
            decrement_peer_pending(&mut guard.pending_by_peer, &self.peer_key);
        }
    }
}

fn decrement_peer_pending(pending_by_peer: &mut HashMap<String, usize>, peer_key: &str) {
    if let Some(count) = pending_by_peer.get_mut(peer_key) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            pending_by_peer.remove(peer_key);
        }
    }
}

fn current_peer_key() -> String {
    CURRENT_PEER_KEY
        .try_with(Clone::clone)
        .unwrap_or_else(|_| "unknown".to_string())
}

struct BoundedSessionManager {
    inner: LocalSessionManager,
    tracker: Mutex<SessionTracker>,
    max_sessions: usize,
    max_sessions_per_ip: usize,
    idle_timeout: Duration,
}

impl BoundedSessionManager {
    fn new(max_sessions: usize, idle_timeout: Duration, init_timeout: Duration) -> Self {
        Self::with_per_ip_limit(
            max_sessions,
            MAX_SESSIONS_PER_IP,
            idle_timeout,
            init_timeout,
        )
    }

    fn with_per_ip_limit(
        max_sessions: usize,
        max_sessions_per_ip: usize,
        idle_timeout: Duration,
        init_timeout: Duration,
    ) -> Self {
        let mut inner = LocalSessionManager::default();
        inner.session_config.keep_alive = Some(idle_timeout);
        inner.session_config.init_timeout = Some(init_timeout);
        Self {
            inner,
            tracker: Mutex::new(SessionTracker {
                sessions: HashMap::new(),
                pending_by_peer: HashMap::new(),
                pending_creates: 0,
            }),
            max_sessions,
            max_sessions_per_ip: max_sessions_per_ip.max(1),
            idle_timeout,
        }
    }

    fn touch(&self, id: &SessionId) {
        let mut guard = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(meta) = guard.sessions.get_mut(id) {
            meta.last_seen = Instant::now();
        }
    }

    fn remove_tracked(&self, id: &SessionId) {
        let mut guard = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        guard.sessions.remove(id);
    }

    async fn evict_expired(&self) {
        let now = Instant::now();
        let expired: Vec<SessionId> = {
            let active_sessions = self.inner.sessions.read().await;
            let mut guard = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .sessions
                .retain(|id, _| active_sessions.contains_key(id));
            let mut to_evict = Vec::new();
            guard.sessions.retain(|id, meta| {
                if now.duration_since(meta.last_seen) >= self.idle_timeout {
                    to_evict.push(id.clone());
                    false
                } else {
                    true
                }
            });
            to_evict
        };

        for id in expired {
            if let Err(err) = self.inner.close_session(&id).await {
                tracing::debug!(%id, %err, "Failed to close expired HTTP MCP session");
            }
        }
    }

    async fn reserve_slot(
        &self,
        peer_key: &str,
    ) -> Result<PendingSlotGuard<'_>, BoundedSessionError> {
        self.evict_expired().await;
        let mut guard = self.tracker.lock().unwrap_or_else(|e| e.into_inner());
        if guard.sessions.len().saturating_add(guard.pending_creates) >= self.max_sessions {
            return Err(BoundedSessionError::MaxSessionsReached(self.max_sessions));
        }
        let active_for_peer = guard
            .sessions
            .values()
            .filter(|meta| meta.peer_key == peer_key)
            .count();
        let pending_for_peer = guard.pending_by_peer.get(peer_key).copied().unwrap_or(0);
        if active_for_peer.saturating_add(pending_for_peer) >= self.max_sessions_per_ip {
            return Err(BoundedSessionError::MaxSessionsPerIpReached(
                self.max_sessions_per_ip,
            ));
        }
        guard.pending_creates = guard.pending_creates.saturating_add(1);
        *guard
            .pending_by_peer
            .entry(peer_key.to_string())
            .or_insert(0) += 1;
        Ok(PendingSlotGuard::new(&self.tracker, peer_key.to_string()))
    }
}

impl SessionManager for BoundedSessionManager {
    type Error = BoundedSessionError;
    type Transport = <LocalSessionManager as SessionManager>::Transport;

    async fn create_session(&self) -> Result<(SessionId, Self::Transport), Self::Error> {
        let peer_key = current_peer_key();
        let slot = self.reserve_slot(&peer_key).await?;
        let (id, transport) = self.inner.create_session().await?;
        slot.complete(&id);
        Ok((id, transport))
    }

    async fn initialize_session(
        &self,
        id: &SessionId,
        message: ClientJsonRpcMessage,
    ) -> Result<ServerJsonRpcMessage, Self::Error> {
        self.touch(id);
        Ok(self.inner.initialize_session(id, message).await?)
    }

    async fn has_session(&self, id: &SessionId) -> Result<bool, Self::Error> {
        let exists = self.inner.has_session(id).await?;
        if exists {
            self.touch(id);
        } else {
            self.remove_tracked(id);
        }
        Ok(exists)
    }

    async fn close_session(&self, id: &SessionId) -> Result<(), Self::Error> {
        self.remove_tracked(id);
        Ok(self.inner.close_session(id).await?)
    }

    #[allow(refining_impl_trait)]
    async fn create_stream(
        &self,
        id: &SessionId,
        message: ClientJsonRpcMessage,
    ) -> Result<EventStream, Self::Error> {
        self.touch(id);
        let stream = self.inner.create_stream(id, message).await?;
        Ok(Box::pin(stream))
    }

    async fn accept_message(
        &self,
        id: &SessionId,
        message: ClientJsonRpcMessage,
    ) -> Result<(), Self::Error> {
        self.touch(id);
        Ok(self.inner.accept_message(id, message).await?)
    }

    #[allow(refining_impl_trait)]
    async fn create_standalone_stream(&self, id: &SessionId) -> Result<EventStream, Self::Error> {
        self.touch(id);
        let stream = self.inner.create_standalone_stream(id).await?;
        Ok(Box::pin(stream))
    }

    #[allow(refining_impl_trait)]
    async fn resume(
        &self,
        id: &SessionId,
        last_event_id: String,
    ) -> Result<EventStream, Self::Error> {
        self.touch(id);
        let stream = self.inner.resume(id, last_event_id).await?;
        Ok(Box::pin(stream))
    }

    async fn restore_session(
        &self,
        id: SessionId,
    ) -> Result<RestoreOutcome<Self::Transport>, Self::Error> {
        if self.inner.has_session(&id).await? {
            self.touch(&id);
            return Ok(RestoreOutcome::AlreadyPresent);
        }
        let peer_key = current_peer_key();
        let slot = self.reserve_slot(&peer_key).await?;
        let outcome = self.inner.restore_session(id.clone()).await?;
        match outcome {
            RestoreOutcome::Restored(_) | RestoreOutcome::AlreadyPresent => slot.complete(&id),
            RestoreOutcome::NotSupported | _ => drop(slot),
        }
        Ok(outcome)
    }

    fn event_store(&self) -> Option<Arc<dyn EventStore>> {
        self.inner.event_store()
    }
}

/// Async reader wrapper enforcing a maximum byte length per newline-delimited
/// JSON-RPC message before bytes are delivered to the deserializer.
struct BoundedLineReader<R> {
    inner: R,
    max_line_bytes: usize,
    current_line_bytes: usize,
}

impl<R> BoundedLineReader<R> {
    fn new(inner: R, max_line_bytes: usize) -> Self {
        Self {
            inner,
            max_line_bytes,
            current_line_bytes: 0,
        }
    }
}

impl<R: AsyncRead + Unpin> AsyncRead for BoundedLineReader<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let prev_len = buf.filled().len();
        match Pin::new(&mut self.inner).poll_read(cx, buf) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(Err(err)) => Poll::Ready(Err(err)),
            Poll::Ready(Ok(())) => {
                let mut current = self.current_line_bytes;
                let max = self.max_line_bytes;
                for &byte in &buf.filled()[prev_len..] {
                    if byte == b'\n' {
                        current = 0;
                    } else {
                        current = current.saturating_add(1);
                        if current > max {
                            buf.set_filled(prev_len);
                            return Poll::Ready(Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                format!(
                                    "stdio JSON-RPC message exceeds maximum allowed line length of {max} bytes"
                                ),
                            )));
                        }
                    }
                }
                self.current_line_bytes = current;
                Poll::Ready(Ok(()))
            }
        }
    }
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

fn parse_allowed_hosts(allowed_hosts: &[String]) -> anyhow::Result<Vec<NormalizedAuthority>> {
    let mut parsed = Vec::new();
    for raw in allowed_hosts {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let authority = parse_clean_authority(trimmed).ok_or_else(|| {
            anyhow::anyhow!(
                "Invalid --allowed-hosts entry '{trimmed}': expected hostname, IPv4, [IPv6], or host:port"
            )
        })?;
        parsed.push(authority);
    }
    Ok(parsed)
}

fn default_loopback_authorities() -> Vec<NormalizedAuthority> {
    vec![
        NormalizedAuthority {
            host: "localhost".to_string(),
            port: None,
        },
        NormalizedAuthority {
            host: "127.0.0.1".to_string(),
            port: None,
        },
        NormalizedAuthority {
            host: "::1".to_string(),
            port: None,
        },
    ]
}

fn resolve_effective_allowed_hosts(
    loopback_only: bool,
    parsed_allowed_hosts: &[NormalizedAuthority],
) -> Vec<NormalizedAuthority> {
    if !parsed_allowed_hosts.is_empty() {
        parsed_allowed_hosts.to_vec()
    } else if loopback_only {
        default_loopback_authorities()
    } else {
        Vec::new()
    }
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
pub fn build_http_router(
    state: McpState,
    auth_token: Option<String>,
    loopback_only: bool,
) -> Router {
    build_http_router_with_allowed_hosts(state, auth_token, loopback_only, Vec::new())
}

/// Build the Axum router exposing `/mcp` with an explicit `Host` allowlist.
///
/// # Panics
/// Panics if any non-empty entry in `allowed_hosts` is malformed.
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

fn spawn_session_eviction_task(session_manager: &Arc<BoundedSessionManager>) {
    let weak = Arc::downgrade(session_manager);
    let interval_dur =
        SESSION_EVICT_INTERVAL.min(session_manager.idle_timeout.max(Duration::from_millis(10)));
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval_dur);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // Skip immediate initial tick.
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let Some(manager) = weak.upgrade() else {
                break;
            };
            manager.evict_expired().await;
        }
    });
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

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedOrigin {
    authority: NormalizedAuthority,
    default_port: u16,
}

impl ParsedOrigin {
    fn effective_port(&self) -> u16 {
        self.authority.port.unwrap_or(self.default_port)
    }

    fn matches_request_host(&self, host: &NormalizedAuthority) -> bool {
        if self.authority.host != host.host {
            return false;
        }
        match host.port {
            Some(host_port) => self.effective_port() == host_port,
            None => self.effective_port() == self.default_port,
        }
    }

    fn matches_allowed_entry(&self, allowed: &NormalizedAuthority) -> bool {
        if self.authority.host != allowed.host {
            return false;
        }
        match allowed.port {
            Some(allowed_port) => self.effective_port() == allowed_port,
            None => true,
        }
    }
}

fn host_matches_allowed_auth(
    host: &NormalizedAuthority,
    allowed_hosts: &[NormalizedAuthority],
) -> bool {
    allowed_hosts.iter().any(|allowed| {
        allowed.host == host.host
            && match allowed.port {
                Some(port) => host.port == Some(port),
                None => true,
            }
    })
}

fn extract_origin_authority(origin: &str) -> Option<ParsedOrigin> {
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
    let default_port = if scheme.eq_ignore_ascii_case("http") {
        80
    } else if scheme.eq_ignore_ascii_case("https") {
        443
    } else {
        return None;
    };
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
    let parsed_authority = parse_clean_authority(authority.as_str())?;
    Some(ParsedOrigin {
        authority: parsed_authority,
        default_port,
    })
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let digest_a = localats_core::services::storage::compute_bytes_sha256(a);
    let digest_b = localats_core::services::storage::compute_bytes_sha256(b);
    let mut diff = 0u8;
    for (&x, &y) in digest_a.as_bytes().iter().zip(digest_b.as_bytes().iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

fn retry_after_seconds(remaining: Duration) -> u64 {
    let secs = remaining.as_secs();
    if remaining.subsec_nanos() > 0 {
        secs.saturating_add(1)
    } else {
        secs.max(1)
    }
}

fn rate_limited_response(retry_after: Duration) -> Response {
    let mut resp = StatusCode::TOO_MANY_REQUESTS.into_response();
    if let Ok(val) = HeaderValue::from_str(&retry_after_seconds(retry_after).to_string()) {
        resp.headers_mut().insert(header::RETRY_AFTER, val);
    }
    resp
}

fn parse_trust_proxy_value(raw: Option<&str>) -> bool {
    raw.map(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
    .unwrap_or(false)
}

fn trust_proxy_from_env() -> bool {
    let val = std::env::var("LOCALATS_TRUST_PROXY").ok();
    parse_trust_proxy_value(val.as_deref())
}

fn parse_valid_ip(raw: &str) -> Option<std::net::IpAddr> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let ip: std::net::IpAddr = trimmed.parse().ok()?;
    Some(ip.to_canonical())
}

fn forwarded_client_ip(headers: &HeaderMap) -> Option<std::net::IpAddr> {
    // Prefer the rightmost valid IP in X-Forwarded-For (appended by the trusted proxy)
    // so client-supplied leading entries cannot spoof the rate-limit / session-cap key.
    for value in headers.get_all("x-forwarded-for").iter().rev() {
        if let Ok(s) = value.to_str() {
            for part in s.rsplit(',') {
                if let Some(ip) = parse_valid_ip(part) {
                    return Some(ip);
                }
            }
        }
    }
    headers
        .get("x-real-ip")
        .and_then(|v| v.to_str().ok())
        .and_then(parse_valid_ip)
}

fn peer_key_from_request_with_trust(req: &Request, trust_proxy: bool) -> String {
    let socket_ip = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ci| ci.0.ip().to_canonical());

    if trust_proxy {
        if let Some(client_ip) = forwarded_client_ip(req.headers()) {
            return client_ip.to_string();
        }
    }

    socket_ip
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| "unknown".to_string())
}

fn unauthorized_response() -> Response {
    let mut resp = StatusCode::UNAUTHORIZED.into_response();
    resp.headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    resp
}

fn extract_singleton_header(
    headers: &axum::http::HeaderMap,
    name: header::HeaderName,
) -> Result<Option<&str>, StatusCode> {
    let mut values = headers.get_all(name).iter();
    let Some(first) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(StatusCode::FORBIDDEN);
    }
    let value = first.to_str().map_err(|_| StatusCode::FORBIDDEN)?;
    Ok(Some(value))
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

#[cfg(test)]
mod tests {
    use super::*;
    use localats_core::db::Database;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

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
    async fn max_sessions_reached_returns_http_500() {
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
        assert_eq!(status2, 500, "expected 500 for MaxSessionsReached: {resp2}");
        assert!(
            resp2.contains("Maximum active MCP HTTP sessions reached"),
            "unexpected error body: {resp2}"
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
        use tokio::io::AsyncReadExt;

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
}
