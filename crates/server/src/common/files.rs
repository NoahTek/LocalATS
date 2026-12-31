use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Response};
use tokio_util::io::ReaderStream;

use super::error::ApiError;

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

pub(crate) fn content_disposition_for_resume(file_name: &str) -> (&'static str, &'static str) {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => ("application/pdf", "inline"),
        "docx" => (
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "attachment",
        ),
        "doc" => ("application/msword", "attachment"),
        "rtf" => ("application/rtf", "attachment"),
        _ => ("application/octet-stream", "attachment"),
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
