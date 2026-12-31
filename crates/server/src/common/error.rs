use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use localats_core::services::ats::{self, AtsError};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub(crate) struct ErrorBody {
    pub(super) error: String,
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
        tracing::error!(error = %detail, "Internal error");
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

pub(super) fn contains_internal_path_or_os_err(lower: &str) -> bool {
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
                tracing::warn!(raw = %raw, "Redacted response error detail");
                "File operation failed"
            } else {
                detail
            };
            return format!("{safe_prefix}: {safe_detail}");
        }
        return raw.to_string();
    }

    if contains_absolute_fs_path(raw) {
        tracing::warn!(raw = %raw, "Redacted response error detail");
        "File operation failed".to_string()
    } else {
        raw.to_string()
    }
}

pub(super) fn sanitize_validation_message(msg: String) -> String {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("unique constraint") {
        tracing::warn!(error = %msg, "Redacted 400 validation detail");
        "A record with this value already exists".to_string()
    } else if lower.contains("foreign key constraint") {
        tracing::warn!(error = %msg, "Redacted 400 validation detail");
        "Referenced record does not exist".to_string()
    } else if lower.contains("check constraint")
        || lower.contains("not null constraint")
        || lower.contains("constraint failed")
        || lower.contains("sqlite")
        || contains_internal_path_or_os_err(&lower)
    {
        tracing::warn!(error = %msg, "Redacted 400 validation detail");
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
        tracing::warn!(error = %msg, "Redacted 404 detail");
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

pub(crate) fn map_db_err(err: anyhow::Error) -> ApiError {
    ats::map_db_err(err).into()
}
