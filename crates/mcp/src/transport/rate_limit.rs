use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Request};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};

use super::{
    AUTH_RATE_LIMIT_MAX_ENTRIES, AUTH_RATE_LIMIT_MAX_FAILURES, AUTH_RATE_LIMIT_WINDOW,
    REQUEST_RATE_LIMIT_MAX, REQUEST_RATE_LIMIT_WINDOW,
};

struct AuthFailureEntry {
    count: u32,
    window_started: Instant,
}

pub(super) struct AuthRateLimiter {
    entries: Mutex<HashMap<String, AuthFailureEntry>>,
    max_failures: u32,
    window: Duration,
    max_entries: usize,
}

impl AuthRateLimiter {
    pub(super) fn new() -> Self {
        Self::with_config(
            AUTH_RATE_LIMIT_MAX_FAILURES,
            AUTH_RATE_LIMIT_WINDOW,
            AUTH_RATE_LIMIT_MAX_ENTRIES,
        )
    }

    pub(super) fn with_config(max_failures: u32, window: Duration, max_entries: usize) -> Self {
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

    pub(super) fn check_blocked(&self, key: &str, now: Instant) -> Option<Duration> {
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

    pub(super) fn record_failure(&self, key: &str, now: Instant) {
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

    pub(super) fn reset(&self, key: &str) {
        let mut map = self.lock_entries();
        map.remove(key);
    }
}

/// Sliding-window per-peer HTTP request rate limiter for general (non-auth) traffic.
pub(super) struct RequestRateLimiter {
    entries: Mutex<HashMap<String, AuthFailureEntry>>,
    max_requests: u32,
    window: Duration,
    max_entries: usize,
}

impl RequestRateLimiter {
    pub(super) fn new() -> Self {
        Self::with_config(
            REQUEST_RATE_LIMIT_MAX,
            REQUEST_RATE_LIMIT_WINDOW,
            AUTH_RATE_LIMIT_MAX_ENTRIES,
        )
    }

    pub(super) fn with_config(max_requests: u32, window: Duration, max_entries: usize) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            max_requests: max_requests.max(1),
            window,
            max_entries: max_entries.max(1),
        }
    }

    fn lock_entries(&self) -> std::sync::MutexGuard<'_, HashMap<String, AuthFailureEntry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Record a request from `key` and return `Some(retry_after)` if the peer exceeded the window cap.
    pub(super) fn check_and_record(&self, key: &str, now: Instant) -> Option<Duration> {
        let mut map = self.lock_entries();
        if let Some(entry) = map.get_mut(key) {
            let elapsed = now.duration_since(entry.window_started);
            if elapsed >= self.window {
                entry.count = 1;
                entry.window_started = now;
                return None;
            }
            if entry.count >= self.max_requests {
                return Some(self.window.saturating_sub(elapsed));
            }
            entry.count = entry.count.saturating_add(1);
            return None;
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
        None
    }
}

pub(super) fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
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

pub(super) fn rate_limited_response(retry_after: Duration) -> Response {
    let mut resp = StatusCode::TOO_MANY_REQUESTS.into_response();
    if let Ok(val) = HeaderValue::from_str(&retry_after_seconds(retry_after).to_string()) {
        resp.headers_mut().insert(header::RETRY_AFTER, val);
    }
    resp
}

pub(super) fn session_capacity_response(status: StatusCode, message: String) -> Response {
    let mut resp = (status, message).into_response();
    resp.headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from_static("5"));
    resp
}

pub(super) fn unauthorized_response() -> Response {
    let mut resp = StatusCode::UNAUTHORIZED.into_response();
    resp.headers_mut()
        .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
    resp
}

pub(super) fn parse_trust_proxy_value(raw: Option<&str>) -> bool {
    raw.map(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
    .unwrap_or(false)
}

pub(super) fn trust_proxy_from_env() -> bool {
    let val = std::env::var("LOCALATS_TRUST_PROXY").ok();
    parse_trust_proxy_value(val.as_deref())
}

fn parse_valid_ip(raw: &str) -> Option<IpAddr> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let ip: IpAddr = trimmed.parse().ok()?;
    Some(ip.to_canonical())
}

fn forwarded_client_ip(headers: &HeaderMap) -> Option<IpAddr> {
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

/// Extract the peer IP key used for rate limiting and per-IP session caps.
///
/// If the request does not carry `ConnectInfo<SocketAddr>` (for example, when a
/// library caller serves the router without `into_make_service_with_connect_info`)
/// and no trusted proxy header applies, all such requests share the `"unknown"` bucket.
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
