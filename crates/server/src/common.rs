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

impl From<AtsError> for ApiError {
    fn from(err: AtsError) -> Self {
        match err {
            AtsError::NotFound(msg) => Self::not_found(msg),
            AtsError::Validation(msg) => Self::bad_request(msg),
            AtsError::Internal(msg) => Self::internal(msg),
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct UpdateNoteBody {
    pub content: String,
    pub job_application_id: Option<i64>,
    pub pinned: Option<bool>,
}

#[derive(Deserialize)]
pub(crate) struct ClientJobNoteBody {
    pub content: String,
    pub pinned: Option<bool>,
}

pub(crate) fn map_ats_err(msg: String) -> ApiError {
    ats::map_ats_err_str(&msg).into()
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

pub(crate) async fn serve_file_response(
    path: &std::path::Path,
    content_type: &'static str,
    disposition_type: &'static str,
    safe_name: &str,
) -> Result<Response, ApiError> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| ApiError::not_found("File is missing from disk"))?;

    let disposition = format!("{disposition_type}; filename=\"{safe_name}\"");
    let stream = ReaderStream::new(file);
    let body = Body::from_stream(stream);

    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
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
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

pub(crate) async fn security_guard(
    State(state): State<ServerState>,
    req: Request,
    next: Next,
) -> Result<Response, Response> {
    let headers = req.headers();

    if state.loopback_only {
        let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
            return Err(auth_error_response(
                StatusCode::FORBIDDEN,
                "Missing or invalid Host header",
                false,
            ));
        };
        if !is_loopback_host(host) {
            return Err(auth_error_response(
                StatusCode::FORBIDDEN,
                "Forbidden Host header",
                false,
            ));
        }

        if let Some(origin_val) = headers.get(header::ORIGIN) {
            let valid = origin_val
                .to_str()
                .ok()
                .map(is_loopback_origin)
                .unwrap_or(false);
            if !valid {
                return Err(auth_error_response(
                    StatusCode::FORBIDDEN,
                    "Forbidden Origin header",
                    false,
                ));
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
            return Err(auth_error_response(
                StatusCode::UNAUTHORIZED,
                "Unauthorized",
                true,
            ));
        }
    }

    Ok(next.run(req).await)
}
