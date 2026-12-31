use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::uri::Authority;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;

use super::error::ErrorBody;
use super::rate_limit::{rate_limited_response, AuthRateLimiter};
use super::ServerState;

pub(crate) const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const UPLOAD_REQUEST_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Clone)]
pub(crate) struct SecurityGuardState {
    pub server: ServerState,
    pub auth_limiter: Arc<AuthRateLimiter>,
    pub request_timeout: Duration,
    pub upload_request_timeout: Duration,
}

fn is_loopback_host(host_header: &str) -> bool {
    if host_header.is_empty()
        || host_header.contains('@')
        || host_header.chars().any(|c| c.is_ascii_whitespace())
        || host_header.contains(['/', '\\', '?', '#'])
    {
        return false;
    }
    let Ok(authority) = host_header.parse::<Authority>() else {
        return false;
    };
    matches!(
        authority.host().to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "[::1]"
    )
}

pub(super) fn is_loopback_origin_matches_host(origin: &str, host_header: &str) -> bool {
    if origin.contains('#') {
        return false;
    }
    let Ok(host_authority) = host_header.parse::<Authority>() else {
        return false;
    };
    let Ok(uri) = origin.parse::<Uri>() else {
        return false;
    };
    let Some(scheme) = uri.scheme_str() else {
        return false;
    };
    if !matches!(scheme, "http" | "https") {
        return false;
    }
    if uri.query().is_some() || !matches!(uri.path(), "" | "/") {
        return false;
    }
    let Some(origin_authority) = uri.authority() else {
        return false;
    };
    if !is_loopback_host(origin_authority.as_str()) {
        return false;
    }
    let origin_default_port = if scheme == "https" { 443 } else { 80 };
    let origin_port = origin_authority.port_u16().unwrap_or(origin_default_port);
    let host_port = host_authority.port_u16().unwrap_or(80);
    origin_authority
        .host()
        .eq_ignore_ascii_case(host_authority.host())
        && origin_port == host_port
}

pub(super) fn apply_api_security_headers(res: &mut Response) {
    let headers = res.headers_mut();
    headers
        .entry(header::CACHE_CONTROL)
        .or_insert_with(|| HeaderValue::from_static("no-store"));
    headers
        .entry(header::X_CONTENT_TYPE_OPTIONS)
        .or_insert_with(|| HeaderValue::from_static("nosniff"));
    headers
        .entry(header::X_FRAME_OPTIONS)
        .or_insert_with(|| HeaderValue::from_static("DENY"));
    headers
        .entry(header::REFERRER_POLICY)
        .or_insert_with(|| HeaderValue::from_static("no-referrer"));
}

pub(super) fn auth_error_response(
    status: StatusCode,
    msg: &str,
    www_authenticate: bool,
) -> Response {
    let mut res = (
        status,
        Json(ErrorBody {
            error: msg.to_string(),
        }),
    )
        .into_response();
    if www_authenticate {
        res.headers_mut()
            .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    }
    apply_api_security_headers(&mut res);
    res
}

pub(crate) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let digest_a = localats_core::services::storage::compute_bytes_sha256(a);
    let digest_b = localats_core::services::storage::compute_bytes_sha256(b);
    let mut diff = 0u8;
    for (&x, &y) in digest_a.as_bytes().iter().zip(digest_b.as_bytes().iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

pub(super) fn is_upload_request(method: &Method, path: &str) -> bool {
    let path = path.strip_prefix("/api").unwrap_or(path);
    match *method {
        Method::POST => {
            path == "/resumes/ingest"
                || path == "/resumes/preview"
                || path == "/sync/push"
                || (path.starts_with("/jobs/") && path.ends_with("/attachments"))
        }
        Method::PUT => path.starts_with("/storage/files/"),
        _ => false,
    }
}

fn trust_proxy_from_env() -> bool {
    std::env::var("LOCALATS_TRUST_PROXY")
        .ok()
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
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
    // so client-supplied leading entries cannot spoof the rate-limit key.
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

pub(super) fn peer_key_from_request_with_trust(req: &Request, trust_proxy: bool) -> String {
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

fn peer_key_from_request(req: &Request) -> String {
    peer_key_from_request_with_trust(req, trust_proxy_from_env())
}

fn validate_loopback_host(headers: &HeaderMap) -> Result<&str, Box<Response>> {
    let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return Err(Box::new(auth_error_response(
            StatusCode::FORBIDDEN,
            "Missing or invalid Host header",
            false,
        )));
    };
    if !is_loopback_host(host) {
        return Err(Box::new(auth_error_response(
            StatusCode::FORBIDDEN,
            "Forbidden Host header",
            false,
        )));
    }
    Ok(host)
}

pub(crate) async fn host_guard(
    State(state): State<ServerState>,
    req: Request,
    next: Next,
) -> Response {
    if state.loopback_only {
        if let Err(res) = validate_loopback_host(req.headers()) {
            return *res;
        }
    }
    next.run(req).await
}

pub(crate) async fn security_guard(
    State(guard_state): State<SecurityGuardState>,
    req: Request,
    next: Next,
) -> Response {
    let state = &guard_state.server;
    let headers = req.headers();

    if state.loopback_only {
        let host = match validate_loopback_host(headers) {
            Ok(host) => host,
            Err(res) => return *res,
        };

        if let Some(origin_val) = headers.get(header::ORIGIN) {
            let valid = origin_val
                .to_str()
                .ok()
                .map(|origin| is_loopback_origin_matches_host(origin, host))
                .unwrap_or(false);
            if !valid {
                return auth_error_response(
                    StatusCode::FORBIDDEN,
                    "Forbidden Origin header",
                    false,
                );
            }
        }
    }

    if let Some(ref expected) = state.auth_token {
        let peer_key = peer_key_from_request(&req);
        let now = Instant::now();
        if let Some(retry_after) = guard_state.auth_limiter.check_blocked(&peer_key, now) {
            return rate_limited_response(retry_after);
        }

        let authorized = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .map(|token| constant_time_eq(token.as_bytes(), expected.as_bytes()))
            .unwrap_or(false);
        if !authorized {
            guard_state.auth_limiter.record_failure(&peer_key, now);
            return auth_error_response(StatusCode::UNAUTHORIZED, "Unauthorized", true);
        }

        guard_state.auth_limiter.reset(&peer_key);
    }

    let timeout = if is_upload_request(req.method(), req.uri().path()) {
        guard_state.upload_request_timeout
    } else {
        guard_state.request_timeout
    };

    match tokio::time::timeout(timeout, next.run(req)).await {
        Ok(mut res) => {
            apply_api_security_headers(&mut res);
            res
        }
        Err(_) => auth_error_response(StatusCode::REQUEST_TIMEOUT, "Request timed out", false),
    }
}
