use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;

use super::security::auth_error_response;

pub(crate) const AUTH_RATE_LIMIT_MAX_FAILURES: u32 = 10;
pub(crate) const AUTH_RATE_LIMIT_WINDOW: Duration = Duration::from_secs(60);
pub(crate) const AUTH_RATE_LIMIT_MAX_ENTRIES: usize = 4096;

pub(super) struct AuthFailureEntry {
    count: u32,
    window_started: Instant,
}

pub(crate) struct AuthRateLimiter {
    entries: Mutex<HashMap<String, AuthFailureEntry>>,
    max_failures: u32,
    window: Duration,
    max_entries: usize,
}

impl AuthRateLimiter {
    pub(crate) fn new() -> Self {
        Self::with_config(
            AUTH_RATE_LIMIT_MAX_FAILURES,
            AUTH_RATE_LIMIT_WINDOW,
            AUTH_RATE_LIMIT_MAX_ENTRIES,
        )
    }

    pub(crate) fn with_config(max_failures: u32, window: Duration, max_entries: usize) -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
            max_failures: max_failures.max(1),
            window,
            max_entries: max_entries.max(1),
        }
    }

    pub(super) fn lock_entries(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<String, AuthFailureEntry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn check_blocked(&self, key: &str, now: Instant) -> Option<Duration> {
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

    pub(crate) fn record_failure(&self, key: &str, now: Instant) {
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

    pub(crate) fn reset(&self, key: &str) {
        let mut map = self.lock_entries();
        map.remove(key);
    }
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
    let mut res = auth_error_response(
        StatusCode::TOO_MANY_REQUESTS,
        "Too many failed authentication attempts",
        false,
    );
    if let Ok(val) = HeaderValue::from_str(&retry_after_seconds(retry_after).to_string()) {
        res.headers_mut().insert(header::RETRY_AFTER, val);
    }
    res
}
