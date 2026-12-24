use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::uri::Authority;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use localats_core::db::Database;
use localats_core::services::ats::{self, AtsError};
use serde::{Deserialize, Serialize};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::io::ReaderStream;

const MAX_CONCURRENT_HEAVY_WORK: usize = 2;

fn heavy_work_semaphore() -> &'static Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_HEAVY_WORK)))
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
        (self.status, Json(ErrorBody { error: self.message })).into_response()
    }
}

fn contains_internal_path_or_os_err(lower: &str) -> bool {
    lower.contains("os error")
        || lower.contains("no such file or directory")
        || lower.contains("permission denied")
        || lower.contains("/home/")
        || lower.contains("/tmp/")
        || lower.contains("/var/")
        || lower.contains("/etc/")
        || lower.contains("/usr/")
        || lower.contains("/opt/")
        || lower.contains(":\\")
        || lower.contains("\\\\")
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
        if !canonical_file.starts_with(&canonical_storage) {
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

fn is_loopback_origin(origin: &str) -> bool {
    if origin.contains('#') {
        return false;
    }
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
    let Some(authority) = uri.authority() else {
        return false;
    };
    is_loopback_host(authority.as_str())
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
        res.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static("Bearer"),
        );
    }
    res
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for (i, &y) in b.iter().enumerate() {
        let x = a.get(i).copied().unwrap_or(0);
        diff |= (x ^ y) as usize;
    }
    std::hint::black_box(diff) == 0
}

pub(crate) async fn security_guard(
    State(state): State<ServerState>,
    req: Request,
    next: Next,
) -> Response {
    let headers = req.headers();

    if state.loopback_only {
        let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
            return auth_error_response(
                StatusCode::FORBIDDEN,
                "Missing or invalid Host header",
                false,
            );
        };
        if !is_loopback_host(host) {
            return auth_error_response(
                StatusCode::FORBIDDEN,
                "Forbidden Host header",
                false,
            );
        }

        if let Some(origin_val) = headers.get(header::ORIGIN) {
            let valid = origin_val
                .to_str()
                .ok()
                .map(is_loopback_origin)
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
        let authorized = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .map(|token| constant_time_eq(token.as_bytes(), expected.as_bytes()))
            .unwrap_or(false);
        if !authorized {
            return auth_error_response(
                StatusCode::UNAUTHORIZED,
                "Unauthorized",
                true,
            );
        }
    }

    next.run(req).await
}
