use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use localats_core::db::new_uuid_v7;
use localats_core::models::sync::{
    SyncPullResponse, SyncPushRequest, SyncPushResult, SyncStatusInfo,
};
pub use localats_core::services::storage::StorageUploadResponse;
use localats_core::services::storage::{
    validate_file_id, FileKind, OrphanFileTarget, StorageAuditReport, StorageOrphanCleanupReport,
    StorageOrphanCleanupRequest, MAX_STORAGE_UPLOAD_BYTES,
};
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE};
use reqwest::redirect::Policy;
use reqwest::{Body, Client, RequestBuilder, Response, StatusCode, Url};
use serde::Deserialize;
use tauri::Emitter;

use super::config::SyncConfig;
use super::SyncRuntimeStatus;

/// Tauri event name emitted whenever sync status changes.
pub const SYNC_STATUS_EVENT: &str = "sync:status";
const LOCAL_SHA256_HEADER: &str = "X-LocalATS-Local-Sha256";
const MAX_ERROR_BODY_BYTES: usize = 4096;

const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_FILE_TRANSFER_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Deserialize)]
struct ServerErrorBody {
    error: String,
}

/// High-level category for errors returned by [`SyncClient`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncErrorKind {
    /// Authentication or authorization failure (`401 Unauthorized` / `403 Forbidden`).
    Auth,
    /// Connectivity or timeout failure while communicating with the sync server.
    Offline,
    /// Any other HTTP, protocol, validation, or I/O failure.
    Other,
}

/// Typed error produced by [`SyncClient`] for HTTP status and transport failures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncClientError {
    kind: SyncErrorKind,
    status: Option<u16>,
    message: String,
}

impl SyncClientError {
    pub fn new(kind: SyncErrorKind, status: Option<u16>, message: impl Into<String>) -> Self {
        Self {
            kind,
            status,
            message: message.into(),
        }
    }

    pub fn from_status(status: StatusCode, message: impl Into<String>) -> Self {
        let kind = match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => SyncErrorKind::Auth,
            _ => SyncErrorKind::Other,
        };
        Self {
            kind,
            status: Some(status.as_u16()),
            message: message.into(),
        }
    }

    pub fn from_reqwest(err: &reqwest::Error, context: impl Into<String>) -> Self {
        let kind = if err.is_connect() || err.is_timeout() {
            SyncErrorKind::Offline
        } else {
            SyncErrorKind::Other
        };
        let context = context.into();
        Self {
            kind,
            status: err.status().map(|s| s.as_u16()),
            message: format!("{context}: {err}"),
        }
    }

    pub fn kind(&self) -> SyncErrorKind {
        self.kind
    }

    pub fn status(&self) -> Option<u16> {
        self.status
    }
}

impl fmt::Display for SyncClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SyncClientError {}

/// HTTP client for communicating with a LocalATS sync server.
#[derive(Clone)]
pub struct SyncClient {
    http: Client,
    base_url: String,
    auth_token: Option<String>,
}

impl fmt::Debug for SyncClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncClient")
            .field("base_url", &self.base_url)
            .field(
                "auth_token",
                &self.auth_token.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

fn allow_insecure_http() -> bool {
    matches!(
        std::env::var("LOCALATS_ALLOW_INSECURE_HTTP")
            .ok()
            .as_deref()
            .map(str::trim),
        Some("1") | Some("true") | Some("TRUE") | Some("yes") | Some("YES")
    )
}

fn is_loopback_url(url: &Url) -> bool {
    match url.host_str() {
        Some(host) => {
            if host.eq_ignore_ascii_case("localhost") {
                return true;
            }
            let stripped = host.trim_start_matches('[').trim_end_matches(']');
            stripped
                .parse::<std::net::IpAddr>()
                .map(|ip| ip.is_loopback())
                .unwrap_or(false)
        }
        None => false,
    }
}

fn validate_base_url(base_url: &str) -> Result<String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        bail!("Sync server URL must not be empty");
    }

    let parsed =
        Url::parse(trimmed).with_context(|| format!("Invalid sync server URL '{trimmed}'"))?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        bail!("Sync server URL must use http or https scheme (got '{scheme}')");
    }
    if parsed.host_str().is_none() {
        bail!("Sync server URL must include a host");
    }
    if scheme == "http" && !is_loopback_url(&parsed) && !allow_insecure_http() {
        bail!(
            "Refusing non-loopback plain HTTP sync server URL '{trimmed}'. Use https:// (or set LOCALATS_ALLOW_INSECURE_HTTP=1 to override)."
        );
    }

    Ok(trimmed.to_string())
}

impl SyncClient {
    /// Create a new `SyncClient` targeting `base_url` with an optional bearer token.
    pub fn new(base_url: &str, auth_token: Option<String>) -> Result<Self> {
        let normalized_base_url = validate_base_url(base_url)?;

        // `reqwest` uses `rustls-no-provider` to reuse the existing `ring` crypto
        // provider in the lockfile without compiling `aws-lc-rs`. Ensure a default
        // provider is installed even if the updater plugin has not run yet.
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            #[allow(deprecated)]
            let _ = rustls::crypto::ring::default_provider().install_default();
        }

        let http = Client::builder()
            .connect_timeout(DEFAULT_CONNECT_TIMEOUT)
            .redirect(Policy::none())
            .build()
            .context("Failed to construct sync HTTP client")?;

        let token = auth_token
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());

        Ok(Self {
            http,
            base_url: normalized_base_url,
            auth_token: token,
        })
    }

    /// Build a `SyncClient` from a persisted `SyncConfig`.
    pub fn from_config(config: &SyncConfig) -> Result<Self> {
        Self::new(&config.server_url, config.auth_token.clone())
    }

    /// Return the normalized server base URL (without trailing slash).
    #[cfg(test)]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Verify connectivity and authentication against `GET /api/health`.
    pub async fn health_check(&self) -> Result<()> {
        let url = format!("{}/api/health", self.base_url);
        let resp = self
            .apply_auth(self.http.get(&url).timeout(DEFAULT_REQUEST_TIMEOUT))
            .send()
            .await
            .map_err(|err| {
                SyncClientError::from_reqwest(&err, format!("Failed to reach sync server at {url}"))
            })?;
        ensure_success(resp, "Health check").await?;
        Ok(())
    }

    /// Fetch remote sync cursor status from `GET /api/sync/status`.
    pub async fn get_status(&self) -> Result<SyncStatusInfo> {
        let url = format!("{}/api/sync/status", self.base_url);
        let resp = self
            .apply_auth(self.http.get(&url).timeout(DEFAULT_REQUEST_TIMEOUT))
            .send()
            .await
            .map_err(|err| {
                SyncClientError::from_reqwest(
                    &err,
                    format!("Failed to fetch sync status from {url}"),
                )
            })?;
        let resp = ensure_success(resp, "Get sync status").await?;
        resp.json::<SyncStatusInfo>().await.map_err(|err| {
            SyncClientError::from_reqwest(&err, "Failed to decode SyncStatusInfo response").into()
        })
    }

    /// Pull changes newer than `since_seq` from `GET /api/sync/pull`.
    pub async fn pull_changes(&self, since_seq: i64, limit: usize) -> Result<SyncPullResponse> {
        let url = format!(
            "{}/api/sync/pull?since_seq={}&limit={}",
            self.base_url,
            since_seq.max(0),
            limit
        );
        let resp = self
            .apply_auth(self.http.get(&url).timeout(DEFAULT_REQUEST_TIMEOUT))
            .send()
            .await
            .map_err(|err| {
                SyncClientError::from_reqwest(
                    &err,
                    format!("Failed to pull sync changes from {url}"),
                )
            })?;
        let resp = ensure_success(resp, "Pull sync changes").await?;
        resp.json::<SyncPullResponse>().await.map_err(|err| {
            SyncClientError::from_reqwest(&err, "Failed to decode SyncPullResponse").into()
        })
    }

    /// Push a batch of local changes to `POST /api/sync/push`.
    pub async fn push_changes(&self, req: &SyncPushRequest) -> Result<SyncPushResult> {
        let url = format!("{}/api/sync/push", self.base_url);
        let resp = self
            .apply_auth(
                self.http
                    .post(&url)
                    .timeout(DEFAULT_REQUEST_TIMEOUT)
                    .json(req),
            )
            .send()
            .await
            .map_err(|err| {
                SyncClientError::from_reqwest(&err, format!("Failed to push sync changes to {url}"))
            })?;
        let resp = ensure_success(resp, "Push sync changes").await?;
        resp.json::<SyncPushResult>().await.map_err(|err| {
            SyncClientError::from_reqwest(&err, "Failed to decode SyncPushResult").into()
        })
    }

    /// Upload a local file blob to `PUT /api/storage/files/{kind}/{id}` and verify
    /// that the server-computed SHA-256 digest matches `local_sha256`.
    pub async fn upload_file(
        &self,
        kind: FileKind,
        id: &str,
        file_path: &Path,
        local_sha256: &str,
    ) -> Result<StorageUploadResponse> {
        let valid_id = validate_file_id(id)?;
        let expected_sha = local_sha256.trim().to_ascii_lowercase();
        if expected_sha.is_empty() {
            bail!("local_sha256 must not be empty");
        }

        let (file, file_len) =
            open_upload_file(file_path, MAX_STORAGE_UPLOAD_BYTES as u64, kind, valid_id).await?;

        let encoded_id = encode_path_segment(valid_id);
        let url = format!(
            "{}/api/storage/files/{}/{}",
            self.base_url, kind, encoded_id
        );
        let resp = self
            .apply_auth(
                self.http
                    .put(&url)
                    .timeout(DEFAULT_FILE_TRANSFER_TIMEOUT)
                    .header(CONTENT_TYPE, "application/octet-stream")
                    .header(CONTENT_LENGTH, file_len)
                    .body(Body::from(file)),
            )
            .send()
            .await
            .map_err(|err| {
                SyncClientError::from_reqwest(
                    &err,
                    format!("Failed to upload {kind} '{valid_id}' to {url}"),
                )
            })?;

        let resp = ensure_success(resp, "Upload storage file").await?;
        let uploaded = resp.json::<StorageUploadResponse>().await.map_err(|err| {
            SyncClientError::from_reqwest(&err, "Failed to decode StorageUploadResponse")
        })?;

        let remote_sha = uploaded.sha256.trim().to_ascii_lowercase();
        if remote_sha != expected_sha {
            bail!(
                "SHA-256 mismatch after uploading {kind} '{valid_id}': expected {expected_sha}, server returned {remote_sha}"
            );
        }

        Ok(uploaded)
    }

    /// Download a remote file blob from `GET /api/storage/files/{kind}/{id}` and
    /// write it atomically to `dest_path` via a sibling temp file + rename.
    pub async fn download_file(&self, kind: FileKind, id: &str, dest_path: &Path) -> Result<u64> {
        let valid_id = validate_file_id(id)?;
        let encoded_id = encode_path_segment(valid_id);
        let url = format!(
            "{}/api/storage/files/{}/{}",
            self.base_url, kind, encoded_id
        );
        let resp = self
            .apply_auth(self.http.get(&url).timeout(DEFAULT_FILE_TRANSFER_TIMEOUT))
            .send()
            .await
            .map_err(|err| {
                SyncClientError::from_reqwest(
                    &err,
                    format!("Failed to download {kind} '{valid_id}' from {url}"),
                )
            })?;

        let resp = ensure_success(resp, "Download storage file").await?;
        download_response_bounded(
            resp,
            dest_path,
            MAX_STORAGE_UPLOAD_BYTES as u64,
            kind,
            valid_id,
        )
        .await
    }

    /// Delete a remote file copy via `DELETE /api/storage/files/{kind}/{id}`.
    ///
    /// When `local_sha256` is provided, sends `X-LocalATS-Local-Sha256` so the server
    /// can allow deletion even if its stored `has_local` flag is stale.
    ///
    /// When `force` is `true`, appends `?force=true`, which is required by the server
    /// contract when no local copy exists (`!item.has_local`).
    ///
    /// Returns an error containing the server's message if the server rejects the
    /// deletion (for example, `409 Conflict` when no local copy exists without `force`).
    pub async fn delete_remote_file(
        &self,
        kind: FileKind,
        id: &str,
        local_sha256: Option<&str>,
        force: bool,
    ) -> Result<()> {
        let valid_id = validate_file_id(id)?;
        let encoded_id = encode_path_segment(valid_id);
        let url = if force {
            format!(
                "{}/api/storage/files/{}/{}?force=true",
                self.base_url, kind, encoded_id
            )
        } else {
            format!(
                "{}/api/storage/files/{}/{}",
                self.base_url, kind, encoded_id
            )
        };
        let mut req = self.apply_auth(self.http.delete(&url).timeout(DEFAULT_REQUEST_TIMEOUT));
        if let Some(sha) = local_sha256
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
        {
            req = req.header(LOCAL_SHA256_HEADER, sha);
        }
        let resp = req.send().await.map_err(|err| {
            SyncClientError::from_reqwest(
                &err,
                format!("Failed to delete remote {kind} '{valid_id}' at {url}"),
            )
        })?;

        ensure_success(resp, "Delete remote storage file").await?;
        Ok(())
    }

    /// Audit remote file storage via `GET /api/storage/files/audit`.
    pub async fn audit_remote_storage(&self) -> Result<StorageAuditReport> {
        let url = format!("{}/api/storage/files/audit", self.base_url);
        let resp = self
            .apply_auth(self.http.get(&url).timeout(DEFAULT_FILE_TRANSFER_TIMEOUT))
            .send()
            .await
            .map_err(|err| {
                SyncClientError::from_reqwest(
                    &err,
                    format!("Failed to audit remote storage at {url}"),
                )
            })?;
        let resp = ensure_success(resp, "Audit remote storage").await?;
        resp.json::<StorageAuditReport>().await.map_err(|err| {
            SyncClientError::from_reqwest(&err, "Failed to decode StorageAuditReport response")
                .into()
        })
    }

    /// Clean up orphaned files on remote storage via `POST /api/storage/files/orphans/cleanup`.
    pub async fn cleanup_remote_orphans(
        &self,
        orphans: &[OrphanFileTarget],
        dry_run: bool,
    ) -> Result<StorageOrphanCleanupReport> {
        let url = format!("{}/api/storage/files/orphans/cleanup", self.base_url);
        let body = StorageOrphanCleanupRequest {
            orphans: orphans.to_vec(),
            dry_run: Some(dry_run),
        };
        let resp = self
            .apply_auth(
                self.http
                    .post(&url)
                    .timeout(DEFAULT_FILE_TRANSFER_TIMEOUT)
                    .json(&body),
            )
            .send()
            .await
            .map_err(|err| {
                SyncClientError::from_reqwest(
                    &err,
                    format!("Failed to clean up remote orphans at {url}"),
                )
            })?;
        let resp = ensure_success(resp, "Clean up remote orphans").await?;
        resp.json::<StorageOrphanCleanupReport>()
            .await
            .map_err(|err| {
                SyncClientError::from_reqwest(
                    &err,
                    "Failed to decode StorageOrphanCleanupReport response",
                )
                .into()
            })
    }

    fn apply_auth(&self, req: RequestBuilder) -> RequestBuilder {
        match &self.auth_token {
            Some(token) => req.bearer_auth(token),
            None => req,
        }
    }
}

/// Emit the current `SyncRuntimeStatus` to frontend listeners on `"sync:status"`.
pub fn emit_sync_status(app: &tauri::AppHandle, status: &SyncRuntimeStatus) {
    if let Err(err) = app.emit(SYNC_STATUS_EVENT, status) {
        eprintln!("[localats-sync] Failed to emit '{SYNC_STATUS_EVENT}' event: {err}");
    }
}

async fn open_upload_file(
    file_path: &Path,
    max_bytes: u64,
    kind: FileKind,
    valid_id: &str,
) -> Result<(tokio::fs::File, u64)> {
    let link_meta = tokio::fs::symlink_metadata(file_path)
        .await
        .with_context(|| format!("Failed to stat file for upload: {:?}", file_path))?;
    if !link_meta.file_type().is_file() {
        bail!(
            "Refusing to upload non-regular file (symlinks and directories are not allowed): {:?}",
            file_path
        );
    }
    let link_len = link_meta.len();
    if link_len > max_bytes {
        bail!(
            "Upload {kind} '{valid_id}' exceeds maximum allowed size ({link_len} > {max_bytes} bytes)"
        );
    }

    let file = tokio::fs::File::open(file_path)
        .await
        .with_context(|| format!("Failed to open file for upload: {:?}", file_path))?;
    let opened_meta = file
        .metadata()
        .await
        .with_context(|| format!("Failed to inspect opened file for upload: {:?}", file_path))?;
    if !opened_meta.file_type().is_file() {
        bail!(
            "Refusing to upload non-regular file (symlinks and directories are not allowed): {:?}",
            file_path
        );
    }
    let opened_len = opened_meta.len();
    if opened_len > max_bytes {
        bail!(
            "Upload {kind} '{valid_id}' exceeds maximum allowed size ({opened_len} > {max_bytes} bytes)"
        );
    }

    Ok((file, opened_len))
}

fn encode_path_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

struct TempFileGuard {
    path: PathBuf,
    armed: bool,
}

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self { path, armed: true }
    }

    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if self.armed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn create_download_temp_file(dest: &Path) -> Result<(PathBuf, fs::File)> {
    let parent = match dest.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    fs::create_dir_all(parent)
        .with_context(|| format!("Failed to create destination directory {:?}", parent))?;

    let tmp_path = parent.join(format!(".download-{}.tmp", new_uuid_v7()));
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts
        .open(&tmp_path)
        .with_context(|| format!("Failed to create temp file {:?}", tmp_path))?;
    Ok((tmp_path, file))
}

async fn download_response_bounded(
    mut resp: Response,
    dest_path: &Path,
    max_bytes: u64,
    kind: FileKind,
    valid_id: &str,
) -> Result<u64> {
    if let Some(content_len) = resp.content_length() {
        if content_len > max_bytes {
            bail!(
                "Downloaded {kind} '{valid_id}' exceeds maximum allowed size ({content_len} > {max_bytes} bytes)"
            );
        }
    }

    let dest = dest_path.to_path_buf();
    let dest_for_create = dest.clone();
    let (tmp_path, file) =
        tauri::async_runtime::spawn_blocking(move || create_download_temp_file(&dest_for_create))
            .await
            .context("Download temp file creation task failed")??;

    let mut guard = TempFileGuard::new(tmp_path.clone());
    let mut file = Some(file);
    let mut total_written: u64 = 0;

    while let Some(chunk) = resp.chunk().await.map_err(|err| {
        SyncClientError::from_reqwest(
            &err,
            format!("Failed to read response body for {kind} '{valid_id}'"),
        )
    })? {
        let next_len = total_written.saturating_add(chunk.len() as u64);
        if next_len > max_bytes {
            drop(file.take());
            bail!(
                "Downloaded {kind} '{valid_id}' exceeds maximum allowed size (>{max_bytes} bytes)"
            );
        }

        let mut f = file.take().expect("download temp file open");
        let tmp_for_err = tmp_path.clone();
        f = tauri::async_runtime::spawn_blocking(move || -> Result<fs::File> {
            f.write_all(&chunk)
                .with_context(|| format!("Failed to write temp file {:?}", tmp_for_err))?;
            Ok(f)
        })
        .await
        .context("Download file write task failed")??;
        file = Some(f);
        total_written = next_len;
    }

    let f = file.take().expect("download temp file open");
    let tmp_for_commit = tmp_path;
    tauri::async_runtime::spawn_blocking(move || -> Result<()> {
        f.sync_all()
            .with_context(|| format!("Failed to sync temp file {:?}", tmp_for_commit))?;
        drop(f);
        fs::rename(&tmp_for_commit, &dest).with_context(|| {
            format!(
                "Failed to atomically move {:?} into {:?}",
                tmp_for_commit, dest
            )
        })?;
        Ok(())
    })
    .await
    .context("Download file commit task failed")??;

    guard.disarm();
    Ok(total_written)
}

async fn read_bounded_body(mut resp: Response, limit: usize) -> String {
    let mut buf = Vec::with_capacity(limit.min(1024));
    while buf.len() < limit {
        match resp.chunk().await {
            Ok(Some(chunk)) => {
                let remaining = limit - buf.len();
                let take = chunk.len().min(remaining);
                buf.extend_from_slice(&chunk[..take]);
                if chunk.len() > remaining {
                    break;
                }
            }
            Ok(None) | Err(_) => break,
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

async fn ensure_success(resp: Response, action: &str) -> Result<Response> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }

    let body = read_bounded_body(resp, MAX_ERROR_BODY_BYTES).await;
    let detail = serde_json::from_str::<ServerErrorBody>(&body)
        .map(|b| b.error)
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            let trimmed = body.trim();
            if trimmed.is_empty() {
                status
                    .canonical_reason()
                    .unwrap_or("request failed")
                    .to_string()
            } else {
                trimmed.to_string()
            }
        });

    let msg = if status == StatusCode::UNAUTHORIZED {
        format!("{action} failed (401 Unauthorized): {detail}")
    } else if status == StatusCode::FORBIDDEN {
        format!("{action} failed (403 Forbidden): {detail}")
    } else {
        format!("{action} failed ({}): {detail}", status)
    };
    Err(SyncClientError::from_status(status, msg).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use localats_core::services::storage::compute_bytes_sha256;

    fn spawn_single_response_server(
        status_line: &str,
        content_type: &str,
        body: Vec<u8>,
    ) -> (String, thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let addr = listener.local_addr().expect("local_addr");
        let status_line = status_line.to_string();
        let content_type = content_type.to_string();

        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut req_buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut header_end = None;
            let mut content_len = 0usize;

            loop {
                let n = stream.read(&mut chunk).expect("read");
                if n == 0 {
                    break;
                }
                req_buf.extend_from_slice(&chunk[..n]);
                if header_end.is_none() {
                    if let Some(pos) = req_buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        header_end = Some(pos + 4);
                        let headers = String::from_utf8_lossy(&req_buf[..pos]);
                        for line in headers.lines() {
                            if let Some((k, v)) = line.split_once(':') {
                                if k.eq_ignore_ascii_case("content-length") {
                                    content_len = v.trim().parse().unwrap_or(0);
                                }
                            }
                        }
                    }
                }
                if let Some(end) = header_end {
                    if req_buf.len() >= end + content_len {
                        break;
                    }
                }
            }

            let resp_headers = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream
                .write_all(resp_headers.as_bytes())
                .expect("write headers");
            stream.write_all(&body).expect("write body");
            stream.flush().expect("flush");

            String::from_utf8_lossy(&req_buf).into_owned()
        });

        (format!("http://{addr}"), handle)
    }

    #[test]
    fn new_trims_url_and_rejects_empty() {
        assert!(SyncClient::new("   ", None).is_err());
        let client = SyncClient::new(" https://sync.example.com/// ", Some("  ".to_string()))
            .expect("valid client");
        assert_eq!(client.base_url(), "https://sync.example.com");
        assert_eq!(client.auth_token, None);
    }

    #[test]
    fn health_check_and_status_send_bearer_token() {
        let (health_url, health_handle) = spawn_single_response_server(
            "200 OK",
            "application/json",
            br#"{"status":"ok"}"#.to_vec(),
        );
        let client = SyncClient::new(&health_url, Some("tok-123".to_string())).expect("client");
        tauri::async_runtime::block_on(client.health_check()).expect("health_check");
        let health_req = health_handle.join().expect("health server thread");
        assert!(health_req.starts_with("GET /api/health HTTP/1.1"));
        assert!(
            health_req
                .to_ascii_lowercase()
                .contains("authorization: bearer tok-123"),
            "missing bearer header in request: {health_req}"
        );

        let (url, handle) = spawn_single_response_server(
            "200 OK",
            "application/json",
            br#"{"server_seq":7,"pending_local_changes":2}"#.to_vec(),
        );
        let client = SyncClient::new(&url, Some("tok-123".to_string())).expect("client");

        let status = tauri::async_runtime::block_on(client.get_status()).expect("get_status");
        assert_eq!(status.server_seq, 7);
        assert_eq!(status.pending_local_changes, 2);

        let raw_req = handle.join().expect("server thread");
        assert!(raw_req.starts_with("GET /api/sync/status HTTP/1.1"));
        assert!(
            raw_req
                .to_ascii_lowercase()
                .contains("authorization: bearer tok-123"),
            "missing bearer header in request: {raw_req}"
        );
    }

    #[test]
    fn pull_and_push_changes_round_trip() {
        let pull_json = r#"{"changes":[],"next_seq":10,"has_more":false,"server_seq":12}"#;
        let (url, handle) = spawn_single_response_server(
            "200 OK",
            "application/json",
            pull_json.as_bytes().to_vec(),
        );
        let client = SyncClient::new(&url, None).expect("client");

        let pulled =
            tauri::async_runtime::block_on(client.pull_changes(5, 100)).expect("pull_changes");
        assert_eq!(pulled.next_seq, 10);
        assert_eq!(pulled.server_seq, 12);
        let raw_req = handle.join().expect("server thread");
        assert!(raw_req.starts_with("GET /api/sync/pull?since_seq=5&limit=100 HTTP/1.1"));

        let push_json = r#"{"accepted":1,"skipped":0,"server_seq":13,"conflicts":[]}"#;
        let (url, handle) = spawn_single_response_server(
            "200 OK",
            "application/json",
            push_json.as_bytes().to_vec(),
        );
        let client = SyncClient::new(&url, None).expect("client");
        let pushed =
            tauri::async_runtime::block_on(client.push_changes(&SyncPushRequest::default()))
                .expect("push_changes");
        assert_eq!(pushed.accepted, 1);
        assert_eq!(pushed.server_seq, 13);
        let raw_req = handle.join().expect("server thread");
        assert!(raw_req.starts_with("POST /api/sync/push HTTP/1.1"));
    }

    #[test]
    fn upload_file_verifies_matching_sha256_and_rejects_mismatch() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file_path = dir.path().join("resume.pdf");
        let payload = b"hello localats pdf";
        fs::write(&file_path, payload).expect("write file");
        let good_sha = compute_bytes_sha256(payload);

        // Matching digest succeeds.
        let ok_body = serde_json::json!({
            "id": "res-1",
            "kind": "resume",
            "sha256": good_sha,
            "file_size": payload.len(),
            "verified_at": "2026-12-24T10:00:00Z"
        })
        .to_string();
        let (url, handle) =
            spawn_single_response_server("200 OK", "application/json", ok_body.into_bytes());
        let client = SyncClient::new(&url, None).expect("client");
        let resp = tauri::async_runtime::block_on(client.upload_file(
            FileKind::Resume,
            "res-1",
            &file_path,
            &good_sha,
        ))
        .expect("upload matching sha");
        assert_eq!(resp.sha256, good_sha);
        let raw_req = handle.join().expect("server thread");
        assert!(raw_req.starts_with("PUT /api/storage/files/resume/res-1 HTTP/1.1"));

        // Mismatched digest fails loudly.
        let bad_body = serde_json::json!({
            "id": "res-1",
            "kind": "resume",
            "sha256": "deadbeef",
            "file_size": payload.len(),
            "verified_at": "2026-12-24T10:00:00Z"
        })
        .to_string();
        let (url, handle) =
            spawn_single_response_server("200 OK", "application/json", bad_body.into_bytes());
        let client = SyncClient::new(&url, None).expect("client");
        let err = tauri::async_runtime::block_on(client.upload_file(
            FileKind::Resume,
            "res-1",
            &file_path,
            &good_sha,
        ))
        .expect_err("mismatch must error");
        assert!(err.to_string().contains("SHA-256 mismatch"), "{err}");
        let _ = handle.join();
    }

    #[test]
    fn download_file_writes_atomically_and_delete_surfaces_409() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("downloads").join("jd.docx");
        let payload = b"binary attachment payload".to_vec();

        let (url, handle) =
            spawn_single_response_server("200 OK", "application/octet-stream", payload.clone());
        let client = SyncClient::new(&url, None).expect("client");
        let written = tauri::async_runtime::block_on(client.download_file(
            FileKind::JobAttachment,
            "att-1",
            &dest,
        ))
        .expect("download_file");
        assert_eq!(written, payload.len() as u64);
        assert_eq!(fs::read(&dest).expect("read downloaded"), payload);
        let raw_req = handle.join().expect("server thread");
        assert!(raw_req.starts_with("GET /api/storage/files/job_attachment/att-1 HTTP/1.1"));

        let entries: Vec<_> = fs::read_dir(dest.parent().unwrap())
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["jd.docx".to_string()]);

        // 409 conflict surfaced with server message.
        let (url, handle) = spawn_single_response_server(
            "409 Conflict",
            "application/json",
            br#"{"error":"Cannot remove remote copy: no local copy exists"}"#.to_vec(),
        );
        let client = SyncClient::new(&url, None).expect("client");
        let err = tauri::async_runtime::block_on(client.delete_remote_file(
            FileKind::JobAttachment,
            "att-1",
            Some("deadbeef"),
            false,
        ))
        .expect_err("409 must error");
        assert!(err.to_string().contains("409"), "{err}");
        assert!(err.to_string().contains("no local copy exists"), "{err}");
        let raw_req = handle.join().expect("server thread");
        assert!(raw_req.starts_with("DELETE /api/storage/files/job_attachment/att-1 HTTP/1.1"));
        assert!(
            raw_req
                .to_ascii_lowercase()
                .contains("x-localats-local-sha256: deadbeef"),
            "missing local sha256 header in request: {raw_req}"
        );
    }

    #[test]
    fn audit_remote_storage_decodes_report() {
        let report_json = r#"{
            "scope": "server",
            "present_count": 3,
            "missing_count": 1,
            "mismatch_count": 0,
            "orphaned_count": 0,
            "entries": [],
            "orphaned_files": []
        }"#;
        let (url, handle) = spawn_single_response_server(
            "200 OK",
            "application/json",
            report_json.as_bytes().to_vec(),
        );
        let client = SyncClient::new(&url, Some("tok-audit".to_string())).expect("client");
        let report =
            tauri::async_runtime::block_on(client.audit_remote_storage()).expect("audit report");
        assert_eq!(report.present_count, 3);
        assert_eq!(report.missing_count, 1);
        let raw_req = handle.join().expect("server thread");
        assert!(raw_req.starts_with("GET /api/storage/files/audit HTTP/1.1"));
        assert!(raw_req
            .to_ascii_lowercase()
            .contains("authorization: bearer tok-audit"));
    }

    #[test]
    fn cleanup_remote_orphans_posts_request_and_decodes_report() {
        let report_json = r#"{
            "scope": "server",
            "deleted_count": 1,
            "skipped_count": 0,
            "failed_count": 0,
            "entries": []
        }"#;
        let (url, handle) = spawn_single_response_server(
            "200 OK",
            "application/json",
            report_json.as_bytes().to_vec(),
        );
        let client = SyncClient::new(&url, Some("tok-clean".to_string())).expect("client");
        let orphans = vec![OrphanFileTarget {
            kind: FileKind::Resume,
            file_name: "orphan.pdf".to_string(),
        }];
        let report = tauri::async_runtime::block_on(client.cleanup_remote_orphans(&orphans, true))
            .expect("cleanup report");
        assert_eq!(report.deleted_count, 1);
        assert_eq!(report.skipped_count, 0);
        assert_eq!(report.failed_count, 0);
        let raw_req = handle.join().expect("server thread");
        assert!(raw_req.starts_with("POST /api/storage/files/orphans/cleanup HTTP/1.1"));
        assert!(raw_req
            .to_ascii_lowercase()
            .contains("authorization: bearer tok-clean"));
        assert!(raw_req.contains(r#""dry_run":true"#), "request: {raw_req}");
        assert!(
            raw_req.contains(r#""file_name":"orphan.pdf""#),
            "request: {raw_req}"
        );
    }

    #[test]
    fn delete_remote_file_with_force_sends_query_and_local_sha_header() {
        let (url, handle) = spawn_single_response_server(
            "200 OK",
            "application/json",
            br#"{"deleted":true}"#.to_vec(),
        );
        let client = SyncClient::new(&url, Some("tok-del".to_string())).expect("client");
        tauri::async_runtime::block_on(client.delete_remote_file(
            FileKind::Resume,
            "res-1",
            Some("ABCDEF12"),
            true,
        ))
        .expect("force delete");
        let raw_req = handle.join().expect("server thread");
        assert!(
            raw_req.starts_with("DELETE /api/storage/files/resume/res-1?force=true HTTP/1.1"),
            "unexpected request line: {raw_req}"
        );
        let lower = raw_req.to_ascii_lowercase();
        assert!(
            lower.contains("x-localats-local-sha256: abcdef12"),
            "missing normalized local sha256 header in request: {raw_req}"
        );
        assert!(
            lower.contains("authorization: bearer tok-del"),
            "missing bearer header in request: {raw_req}"
        );
    }

    #[test]
    fn rejects_invalid_file_ids() {
        let client = SyncClient::new("http://127.0.0.1:3131", None).expect("client");
        let err = tauri::async_runtime::block_on(client.delete_remote_file(
            FileKind::Resume,
            "../secret",
            None,
            false,
        ))
        .expect_err("traversal id must fail");
        assert!(err.to_string().contains("Invalid file id"), "{err}");
    }

    #[test]
    fn debug_redacts_auth_token() {
        let client = SyncClient::new("https://sync.example.com", Some("tok-secret".to_string()))
            .expect("client");
        let rendered = format!("{client:?}");
        assert!(!rendered.contains("tok-secret"), "{rendered}");
        assert!(rendered.contains("[REDACTED]"), "{rendered}");
    }

    #[test]
    fn validates_base_url_scheme_and_loopback_http() {
        assert!(SyncClient::new("ftp://sync.example.com", None).is_err());
        assert!(SyncClient::new("not-a-url", None).is_err());
        assert!(SyncClient::new("http://sync.example.com", None).is_err());
        assert!(SyncClient::new("http://127.0.0.1:3131", None).is_ok());
        assert!(SyncClient::new("http://localhost:3131", None).is_ok());
        assert!(SyncClient::new("http://[::1]:3131", None).is_ok());
        assert!(SyncClient::new("https://sync.example.com", None).is_ok());
    }

    #[test]
    fn percent_encodes_id_path_segments() {
        assert_eq!(encode_path_segment("abc-123_4.5~6"), "abc-123_4.5~6");
        assert_eq!(encode_path_segment("a?b#c%d e"), "a%3Fb%23c%25d%20e");
    }

    #[test]
    fn truncates_large_error_responses() {
        let oversized = vec![b'x'; MAX_ERROR_BODY_BYTES * 3];
        let (url, handle) =
            spawn_single_response_server("500 Internal Server Error", "text/plain", oversized);
        let client = SyncClient::new(&url, None).expect("client");
        let err =
            tauri::async_runtime::block_on(client.health_check()).expect_err("500 must error");
        let msg = err.to_string();
        assert!(msg.len() <= MAX_ERROR_BODY_BYTES + 128, "len={}", msg.len());
        let _ = handle.join();
    }

    #[cfg(unix)]
    #[test]
    fn download_response_bounded_sets_0600_mode() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("secret.bin");
        let (url, handle) =
            spawn_single_response_server("200 OK", "application/octet-stream", b"payload".to_vec());
        let client = SyncClient::new(&url, None).expect("client");
        tauri::async_runtime::block_on(client.download_file(FileKind::Resume, "res-sec", &dest))
            .expect("download_file");
        let _ = handle.join();
        let mode = fs::metadata(&dest).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn download_file_rejects_oversized_content_length_and_stream() {
        // 1. Oversized Content-Length header rejected before reading body.
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let addr = listener.local_addr().expect("local_addr");
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf);
            let declared = (MAX_STORAGE_UPLOAD_BYTES as u64) + 1;
            let resp_headers = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {declared}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(resp_headers.as_bytes());
            let _ = stream.flush();
        });
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("too_big.bin");
        let client = SyncClient::new(&format!("http://{addr}"), None).expect("client");
        let err = tauri::async_runtime::block_on(client.download_file(
            FileKind::Resume,
            "res-big",
            &dest,
        ))
        .expect_err("oversized content-length must fail");
        assert!(
            err.to_string().contains("exceeds maximum allowed size"),
            "{err}"
        );
        assert!(!dest.exists());
        let _ = handle.join();

        // 2. Chunked response without Content-Length exceeding bound is rejected.
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let addr = listener.local_addr().expect("local_addr");
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf);
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n20\r\n0123456789abcdef0123456789abcdef\r\n21\r\n0123456789abcdef0123456789abcdef!\r\n0\r\n\r\n",
            );
            let _ = stream.flush();
        });
        let dest_chunked = dir.path().join("chunked_big.bin");
        let url = format!("http://{addr}/chunked");
        let err = tauri::async_runtime::block_on(async {
            let resp = Client::new().get(&url).send().await.expect("get chunked");
            download_response_bounded(resp, &dest_chunked, 64, FileKind::Resume, "res-chunked")
                .await
        })
        .expect_err("oversized chunked stream must fail");
        assert!(
            err.to_string().contains("exceeds maximum allowed size"),
            "{err}"
        );
        assert!(!dest_chunked.exists());
        let leftover: Vec<_> = fs::read_dir(dir.path())
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            leftover.is_empty(),
            "temp files must be cleaned up on overflow: {leftover:?}"
        );
        let _ = handle.join();
    }

    #[test]
    fn download_file_cleans_up_temp_file_on_stream_error() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
        let addr = listener.local_addr().expect("local_addr");
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf);
            // Send Content-Length larger than actual bytes and close abruptly.
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 100\r\nConnection: close\r\n\r\npartial",
            );
            let _ = stream.flush();
        });

        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("truncated.bin");
        let client = SyncClient::new(&format!("http://{addr}"), None).expect("client");
        let err = tauri::async_runtime::block_on(client.download_file(
            FileKind::Resume,
            "res-trunc",
            &dest,
        ))
        .expect_err("truncated stream must fail");
        assert!(!err.to_string().is_empty());
        assert!(!dest.exists());
        let leftover: Vec<_> = fs::read_dir(dir.path())
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            leftover.is_empty(),
            "temp files must be cleaned up on stream error: {leftover:?}"
        );
        let _ = handle.join();
    }

    #[cfg(unix)]
    #[test]
    fn upload_file_rejects_symlink() {
        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("real.pdf");
        let link = dir.path().join("link.pdf");
        fs::write(&target, b"real content").expect("write target");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");

        let client = SyncClient::new("http://127.0.0.1:1", None).expect("client");
        let err = tauri::async_runtime::block_on(client.upload_file(
            FileKind::Resume,
            "res-link",
            &link,
            "deadbeef",
        ))
        .expect_err("symlink must be rejected");
        assert!(err.to_string().contains("non-regular file"), "{err}");
    }

    #[test]
    fn upload_file_rejects_oversized_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let oversized = dir.path().join("huge.pdf");
        let file = fs::File::create(&oversized).expect("create oversized");
        file.set_len((MAX_STORAGE_UPLOAD_BYTES as u64) + 1)
            .expect("set_len");

        let client = SyncClient::new("http://127.0.0.1:1", None).expect("client");
        let err = tauri::async_runtime::block_on(client.upload_file(
            FileKind::Resume,
            "res-huge",
            &oversized,
            "deadbeef",
        ))
        .expect_err("oversized file must be rejected");
        assert!(
            err.to_string().contains("exceeds maximum allowed size"),
            "{err}"
        );
    }

    #[test]
    fn classifies_http_status_and_network_errors_with_typed_error() {
        // 401 -> Auth
        let (url, handle) = spawn_single_response_server(
            "401 Unauthorized",
            "application/json",
            br#"{"error":"invalid token"}"#.to_vec(),
        );
        let client = SyncClient::new(&url, None).expect("client");
        let err = tauri::async_runtime::block_on(client.health_check()).expect_err("401 must fail");
        let typed = err
            .downcast_ref::<SyncClientError>()
            .expect("must downcast to SyncClientError");
        assert_eq!(typed.kind(), SyncErrorKind::Auth);
        assert_eq!(typed.status(), Some(401));
        let _ = handle.join();

        // 403 -> Auth
        let (url, handle) = spawn_single_response_server(
            "403 Forbidden",
            "application/json",
            br#"{"error":"forbidden"}"#.to_vec(),
        );
        let client = SyncClient::new(&url, None).expect("client");
        let err = tauri::async_runtime::block_on(client.get_status()).expect_err("403 must fail");
        let typed = err
            .downcast_ref::<SyncClientError>()
            .expect("must downcast to SyncClientError");
        assert_eq!(typed.kind(), SyncErrorKind::Auth);
        assert_eq!(typed.status(), Some(403));
        let _ = handle.join();

        // 500 -> Other
        let (url, handle) = spawn_single_response_server(
            "500 Internal Server Error",
            "application/json",
            br#"{"error":"boom"}"#.to_vec(),
        );
        let client = SyncClient::new(&url, None).expect("client");
        let err =
            tauri::async_runtime::block_on(client.pull_changes(0, 10)).expect_err("500 must fail");
        let typed = err
            .downcast_ref::<SyncClientError>()
            .expect("must downcast to SyncClientError");
        assert_eq!(typed.kind(), SyncErrorKind::Other);
        assert_eq!(typed.status(), Some(500));
        let _ = handle.join();

        // Connection refused (bind ephemeral port then drop listener) -> Offline
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let closed_addr = listener.local_addr().expect("local_addr");
        drop(listener);
        let client = SyncClient::new(&format!("http://{closed_addr}"), None).expect("client");
        let err = tauri::async_runtime::block_on(client.health_check())
            .expect_err("closed port must fail");
        let typed = err
            .downcast_ref::<SyncClientError>()
            .expect("must downcast to SyncClientError");
        assert_eq!(typed.kind(), SyncErrorKind::Offline);
        assert_eq!(typed.status(), None);

        // Request timeout -> Offline
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let timeout_addr = listener.local_addr().expect("local_addr");
        let handle = thread::spawn(move || {
            if let Ok((_stream, _)) = listener.accept() {
                thread::sleep(Duration::from_millis(300));
            }
        });
        let timeout_err = tauri::async_runtime::block_on(async {
            let http = Client::builder()
                .timeout(Duration::from_millis(50))
                .build()
                .expect("build client");
            http.get(format!("http://{timeout_addr}/slow")).send().await
        })
        .expect_err("slow server must time out");
        let typed = SyncClientError::from_reqwest(&timeout_err, "Slow request");
        assert_eq!(typed.kind(), SyncErrorKind::Offline);
        assert_eq!(typed.status(), None);
        let _ = handle.join();

        // Non-network error (e.g. invalid file id / validation error) -> not SyncClientError
        let non_net_err = tauri::async_runtime::block_on(client.delete_remote_file(
            FileKind::Resume,
            "../invalid",
            None,
            false,
        ))
        .expect_err("validation error must fail");
        assert!(non_net_err.downcast_ref::<SyncClientError>().is_none());
    }
}
