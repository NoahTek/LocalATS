use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::uri::Authority;
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use localats_core::db::Database;
use localats_core::services::ats::{self, AtsError};
use localats_core::services::storage::FileKind;
use serde::{Deserialize, Serialize};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::io::ReaderStream;

const MAX_CONCURRENT_HEAVY_WORK: usize = 2;
pub(crate) const AUTH_RATE_LIMIT_MAX_FAILURES: u32 = 10;
pub(crate) const AUTH_RATE_LIMIT_WINDOW: Duration = Duration::from_secs(60);
pub(crate) const AUTH_RATE_LIMIT_MAX_ENTRIES: usize = 4096;
pub(crate) const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const UPLOAD_REQUEST_TIMEOUT: Duration = Duration::from_secs(300);
pub(crate) const DEFAULT_LIST_LIMIT: usize = 500;
pub(crate) const MAX_LIST_LIMIT: usize = 1000;
pub(crate) const MAX_STAGING_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
pub(crate) const MAX_STAGING_TOTAL_FILES: usize = 1_000;
const MARK_SERVER_STORED_MAX_ATTEMPTS: usize = 3;
const MARK_SERVER_STORED_RETRY_DELAY: Duration = Duration::from_millis(20);

pub(crate) fn measure_staging_usage(dir: &Path) -> std::io::Result<(u64, usize)> {
    let mut total_bytes = 0u64;
    let mut total_files = 0usize;
    let mut stack = vec![dir.to_path_buf()];

    while let Some(current) = stack.pop() {
        let entries = match std::fs::read_dir(&current) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        for entry_res in entries {
            let entry = entry_res?;
            let path = entry.path();
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                total_bytes = total_bytes.saturating_add(meta.len());
                total_files = total_files.saturating_add(1);
            }
        }
    }

    Ok((total_bytes, total_files))
}

pub(crate) fn check_staging_quota_with_limits(
    dir: &Path,
    max_bytes: u64,
    max_files: usize,
    strict_at_limit: bool,
) -> Result<(u64, usize), ApiError> {
    let (total_bytes, total_files) = measure_staging_usage(dir)
        .map_err(|e| ApiError::internal(format!("Failed to measure staging disk usage: {e}")))?;
    let bytes_exceeded = if strict_at_limit {
        total_bytes >= max_bytes
    } else {
        total_bytes > max_bytes
    };
    let files_exceeded = if strict_at_limit {
        total_files >= max_files
    } else {
        total_files > max_files
    };
    if bytes_exceeded || files_exceeded {
        return Err(ApiError::insufficient_storage(
            "Staging storage quota exceeded. Please commit or wait for pending uploads to expire and retry.",
        ));
    }
    Ok((total_bytes, total_files))
}

pub(crate) async fn ensure_dir_staging_quota<F>(
    dir_fn: F,
    strict_at_limit: bool,
) -> Result<(u64, usize), ApiError>
where
    F: FnOnce() -> anyhow::Result<PathBuf> + Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        let dir = dir_fn().map_err(|e| ApiError::internal(e.to_string()))?;
        check_staging_quota_with_limits(
            &dir,
            MAX_STAGING_TOTAL_BYTES,
            MAX_STAGING_TOTAL_FILES,
            strict_at_limit,
        )
    })
    .await
    .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))?
}

pub(crate) fn mark_file_server_stored_with_retry(
    db: &Database,
    kind: FileKind,
    id: &str,
    sha256: &str,
    verified_at: &str,
) -> anyhow::Result<()> {
    let mut last_err = None;
    for attempt in 0..MARK_SERVER_STORED_MAX_ATTEMPTS {
        match db.mark_file_server_stored(kind, id, sha256, verified_at) {
            Ok(()) => return Ok(()),
            Err(err) => {
                let is_not_found = err.to_string().to_ascii_lowercase().contains("not found");
                last_err = Some(err);
                if is_not_found || attempt + 1 >= MARK_SERVER_STORED_MAX_ATTEMPTS {
                    break;
                }
                std::thread::sleep(MARK_SERVER_STORED_RETRY_DELAY * (attempt as u32 + 1));
            }
        }
    }
    Err(last_err.expect("loop executed at least once"))
}

/// Resolve optional `limit` and `offset` query parameters against default/max caps.
///
/// `limit` is clamped into `1..=max_limit` (defaulting to `default_limit` when omitted).
/// `offset` defaults to `0`.
pub(crate) fn resolve_pagination(
    limit: Option<usize>,
    offset: Option<usize>,
    default_limit: usize,
    max_limit: usize,
) -> (usize, usize) {
    let clamped_limit = limit.unwrap_or(default_limit).clamp(1, max_limit);
    let resolved_offset = offset.unwrap_or(0);
    (clamped_limit, resolved_offset)
}

/// Apply `(offset, limit)` slicing to an already-fetched `Vec<T>`.
///
/// Returns an empty `Vec` when `offset >= items.len()`.
pub(crate) fn paginate_vec<T>(items: Vec<T>, offset: usize, limit: usize) -> Vec<T> {
    items.into_iter().skip(offset).take(limit).collect()
}

fn heavy_work_semaphore() -> &'static Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_HEAVY_WORK)))
}

struct AuthFailureEntry {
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

    fn lock_entries(&self) -> std::sync::MutexGuard<'_, HashMap<String, AuthFailureEntry>> {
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

#[derive(Clone)]
pub(crate) struct SecurityGuardState {
    pub server: ServerState,
    pub auth_limiter: Arc<AuthRateLimiter>,
    pub request_timeout: Duration,
    pub upload_request_timeout: Duration,
}

#[derive(Clone)]
pub struct ServerState {
    pub db: Database,
    pub auth_token: Option<String>,
    pub loopback_only: bool,
}

#[derive(Debug, Serialize)]
pub(crate) struct ErrorBody {
    error: String,
}

#[derive(Debug)]
pub(crate) struct ApiError {
    pub status: StatusCode,
    pub message: String,
}

impl ApiError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: msg.into(),
        }
    }

    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            message: msg.into(),
        }
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: msg.into(),
        }
    }

    pub fn conflict(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            message: msg.into(),
        }
    }

    pub fn insufficient_storage(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INSUFFICIENT_STORAGE,
            message: msg.into(),
        }
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        let detail = msg.into();
        eprintln!("[localats-server] Internal error: {detail}");
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Internal server error".to_string(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(ErrorBody {
                error: self.message,
            }),
        )
            .into_response()
    }
}

fn contains_internal_path_or_os_err(lower: &str) -> bool {
    lower.contains("os error")
        || lower.contains("os {")
        || lower.contains("no such file or directory")
        || lower.contains("permission denied")
        || lower.contains("/home/")
        || lower.contains("/tmp/")
        || lower.contains("/var/")
        || lower.contains("/etc/")
        || lower.contains("/usr/")
        || lower.contains("/opt/")
        || lower.contains("/data/")
        || lower.contains("/root/")
        || lower.contains("/srv/")
        || lower.contains("/mnt/")
        || lower.contains(":\\")
        || lower.contains("\\\\")
}

fn contains_absolute_fs_path(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    if contains_internal_path_or_os_err(&lower) {
        return true;
    }
    let bytes = raw.as_bytes();
    if raw.starts_with('/') {
        return true;
    }
    // Check for Windows drive-letter paths like "C:/..." or "D:\..."
    for i in 0..bytes.len().saturating_sub(2) {
        if bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && matches!(bytes[i + 2], b'/' | b'\\')
        {
            return true;
        }
    }
    false
}

fn basename_from_path_like(segment: &str) -> &str {
    segment
        .rsplit(['/', '\\'])
        .find(|part| {
            !part.is_empty()
                && *part != "."
                && *part != ".."
                && !(part.len() == 2
                    && part.as_bytes()[0].is_ascii_alphabetic()
                    && part.ends_with(':'))
        })
        .unwrap_or("[file]")
}

/// Redact absolute server filesystem paths and raw OS error details from
/// per-item `errors` strings returned in non-audit API responses.
pub(crate) fn redact_response_error(raw: &str) -> String {
    if let Some((prefix, detail)) = raw.split_once(": ") {
        let prefix_is_path = prefix.contains('/') || prefix.contains('\\');
        let detail_needs_redaction = contains_absolute_fs_path(detail);
        if prefix_is_path || detail_needs_redaction {
            let safe_prefix = if prefix_is_path {
                basename_from_path_like(prefix)
            } else {
                prefix
            };
            let safe_detail = if detail_needs_redaction {
                eprintln!("[localats-server] Redacted response error detail: {raw}");
                "File operation failed"
            } else {
                detail
            };
            return format!("{safe_prefix}: {safe_detail}");
        }
        return raw.to_string();
    }

    if contains_absolute_fs_path(raw) {
        eprintln!("[localats-server] Redacted response error detail: {raw}");
        "File operation failed".to_string()
    } else {
        raw.to_string()
    }
}

fn sanitize_validation_message(msg: String) -> String {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("unique constraint") {
        eprintln!("[localats-server] Redacted 400 validation detail: {msg}");
        "A record with this value already exists".to_string()
    } else if lower.contains("foreign key constraint") {
        eprintln!("[localats-server] Redacted 400 validation detail: {msg}");
        "Referenced record does not exist".to_string()
    } else if lower.contains("check constraint")
        || lower.contains("not null constraint")
        || lower.contains("constraint failed")
        || lower.contains("sqlite")
        || contains_internal_path_or_os_err(&lower)
    {
        eprintln!("[localats-server] Redacted 400 validation detail: {msg}");
        "Invalid request data".to_string()
    } else {
        msg
    }
}

fn sanitize_not_found_message(msg: String) -> String {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("sqlite")
        || lower.contains("queryreturnednorows")
        || lower.contains("no rows")
        || contains_internal_path_or_os_err(&lower)
    {
        eprintln!("[localats-server] Redacted 404 detail: {msg}");
        "Resource not found".to_string()
    } else {
        msg
    }
}

impl From<AtsError> for ApiError {
    fn from(err: AtsError) -> Self {
        match err {
            AtsError::NotFound(msg) => Self::not_found(sanitize_not_found_message(msg)),
            AtsError::Validation(msg) => Self::bad_request(sanitize_validation_message(msg)),
            AtsError::Internal(msg) => Self::internal(msg),
        }
    }
}

fn deserialize_double_option<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Deserialize)]
pub(crate) struct UpdateNoteBody {
    pub content: String,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub job_application_id: Option<Option<String>>,
    pub pinned: Option<bool>,
}

#[derive(Deserialize)]
pub(crate) struct ClientJobNoteBody {
    pub content: String,
    pub pinned: Option<bool>,
}

pub(crate) struct TempDirGuard {
    path: Option<PathBuf>,
}

impl TempDirGuard {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    pub(crate) fn disarm(&mut self) -> PathBuf {
        self.path.take().expect("temp dir already disarmed")
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn_blocking(move || {
                    let _ = std::fs::remove_dir_all(path);
                });
            } else {
                let _ = std::fs::remove_dir_all(path);
            }
        }
    }
}

pub(crate) fn map_db_err(err: anyhow::Error) -> ApiError {
    ats::map_db_err(err).into()
}

pub(crate) async fn run_blocking<F, T>(db: &Database, f: F) -> Result<T, ApiError>
where
    F: FnOnce(Database) -> Result<T, ApiError> + Send + 'static,
    T: Send + 'static,
{
    let db = db.clone();
    tokio::task::spawn_blocking(move || f(db))
        .await
        .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))?
}

fn build_ascii_fallback_filename(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii() && !c.is_ascii_control() && c != '"' && c != '\\' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        "file".to_string()
    } else {
        trimmed.to_string()
    }
}

fn encode_rfc5987_value(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::with_capacity(value.len());
    for &b in value.as_bytes() {
        if b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            )
        {
            encoded.push(b as char);
        } else {
            encoded.push('%');
            encoded.push(HEX[(b >> 4) as usize] as char);
            encoded.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    encoded
}

fn build_content_disposition(disposition_type: &str, file_name: &str) -> String {
    let clean_name: String = file_name
        .chars()
        .filter(|c| !c.is_control() && *c != '"' && *c != '\\')
        .collect();
    let clean_name = if clean_name.trim().is_empty() {
        "file"
    } else {
        clean_name.trim()
    };
    let ascii_fallback = build_ascii_fallback_filename(clean_name);
    if ascii_fallback == clean_name {
        format!("{disposition_type}; filename=\"{ascii_fallback}\"")
    } else {
        let encoded = encode_rfc5987_value(clean_name);
        format!("{disposition_type}; filename=\"{ascii_fallback}\"; filename*=UTF-8''{encoded}")
    }
}

pub(crate) async fn serve_managed_file<F>(
    raw_path: PathBuf,
    storage_dir_fn: F,
    missing_msg: &'static str,
    outside_msg: &'static str,
    content_type: &'static str,
    disposition_type: &'static str,
    safe_name: &str,
) -> Result<Response, ApiError>
where
    F: FnOnce() -> anyhow::Result<PathBuf> + Send + 'static,
{
    let canonical_path = tokio::task::spawn_blocking(move || {
        let storage_dir = storage_dir_fn().map_err(|e| ApiError::internal(e.to_string()))?;
        let canonical_storage =
            std::fs::canonicalize(&storage_dir).map_err(|_| ApiError::not_found(missing_msg))?;
        let canonical_file =
            std::fs::canonicalize(&raw_path).map_err(|_| ApiError::not_found(missing_msg))?;
        if canonical_file.parent() != Some(canonical_storage.as_path()) {
            return Err(ApiError::forbidden(outside_msg));
        }
        Ok::<PathBuf, ApiError>(canonical_file)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))??;

    serve_file_response(&canonical_path, content_type, disposition_type, safe_name).await
}

pub(crate) async fn serve_file_response(
    path: &Path,
    content_type: &'static str,
    disposition_type: &'static str,
    safe_name: &str,
) -> Result<Response, ApiError> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| ApiError::not_found("File is missing from disk"))?;
    let content_len = file.metadata().await.ok().map(|m| m.len());

    let disposition = build_content_disposition(disposition_type, safe_name);
    let stream = ReaderStream::new(file);
    let body = Body::from_stream(stream);

    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if let Some(len) = content_len {
        if let Ok(val) = HeaderValue::from_str(&len.to_string()) {
            headers.insert(header::CONTENT_LENGTH, val);
        }
    }
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition)
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if disposition_type == "inline" {
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("sandbox"),
        );
    }

    Ok((headers, body).into_response())
}

pub(crate) async fn acquire_heavy_work_permit() -> Result<OwnedSemaphorePermit, ApiError> {
    heavy_work_semaphore()
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| ApiError::internal("Heavy work limiter closed"))
}

pub(crate) async fn run_heavy_blocking<F, T>(db: &Database, f: F) -> Result<T, ApiError>
where
    F: FnOnce(Database) -> Result<T, ApiError> + Send + 'static,
    T: Send + 'static,
{
    let permit = acquire_heavy_work_permit().await?;
    let db = db.clone();
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        f(db)
    })
    .await
    .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))?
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

fn is_loopback_origin_matches_host(origin: &str, host_header: &str) -> bool {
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

fn apply_api_security_headers(res: &mut Response) {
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

fn auth_error_response(status: StatusCode, msg: &str, www_authenticate: bool) -> Response {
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

fn retry_after_seconds(remaining: Duration) -> u64 {
    let secs = remaining.as_secs();
    if remaining.subsec_nanos() > 0 {
        secs.saturating_add(1)
    } else {
        secs.max(1)
    }
}

fn rate_limited_response(retry_after: Duration) -> Response {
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

fn is_upload_request(method: &Method, path: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;
    use axum::Router;
    use tower::ServiceExt;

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
            redact_response_error(
                "bob.pdf: invalid zip (Io(Os { code: 13, message: \"denied\" }))"
            ),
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
}
