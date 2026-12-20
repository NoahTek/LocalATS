use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use localats_core::db::Database;
use localats_core::services::ats::AtsError;
use serde::{Deserialize, Serialize};
use tokio_util::io::ReaderStream;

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

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: msg.into(),
        }
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: msg.into(),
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
    if msg.to_ascii_lowercase().contains("not found") {
        ApiError::not_found(msg)
    } else {
        ApiError::bad_request(msg)
    }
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

    Ok((headers, body).into_response())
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

pub(crate) async fn security_guard(
    State(state): State<ServerState>,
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
