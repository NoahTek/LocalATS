use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result};
use chrono::{Duration, SecondsFormat, Utc};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::db::sync::clear_sync_conflict_for_row;
use crate::db::{now_sync_timestamp, Database};
use crate::models::SyncTable;
use crate::services::files::sanitize_filename;
use crate::services::job_attachments::{mime_type_for_extension, sanitize_job_filename};

/// Number of days to retain on-disk blobs for soft-deleted rows before GC may unlink them.
pub const TOMBSTONE_BLOB_RETENTION_DAYS: u32 = 30;

/// Maximum allowed size for a single managed storage file upload (25 MiB).
pub const MAX_STORAGE_UPLOAD_BYTES: usize = 25 * 1024 * 1024;

/// Managed file category tracked by LocalATS storage state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Resume,
    JobAttachment,
}

impl FileKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            FileKind::Resume => "resume",
            FileKind::JobAttachment => "job_attachment",
        }
    }

    pub fn table_name(&self) -> &'static str {
        match self {
            FileKind::Resume => "candidate_resumes",
            FileKind::JobAttachment => "job_attachments",
        }
    }

    fn sync_table(&self) -> SyncTable {
        match self {
            FileKind::Resume => SyncTable::CandidateResumes,
            FileKind::JobAttachment => SyncTable::JobAttachments,
        }
    }
}

impl fmt::Display for FileKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for FileKind {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "resume" | "resumes" => Ok(FileKind::Resume),
            "job_attachment" | "job_attachments" | "attachment" => Ok(FileKind::JobAttachment),
            other => anyhow::bail!("Unknown file kind: '{}'", other),
        }
    }
}

/// Effective storage location status derived from `has_local`, `has_remote`, and `pending_upload`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageLocation {
    Local,
    Server,
    Both,
    Pending,
}

impl StorageLocation {
    pub fn as_str(&self) -> &'static str {
        match self {
            StorageLocation::Local => "local",
            StorageLocation::Server => "server",
            StorageLocation::Both => "both",
            StorageLocation::Pending => "pending",
        }
    }

    pub fn resolve(has_local: bool, has_remote: bool, pending_upload: bool) -> Self {
        if pending_upload {
            StorageLocation::Pending
        } else if has_local && has_remote {
            StorageLocation::Both
        } else if has_remote && !has_local {
            StorageLocation::Server
        } else {
            StorageLocation::Local
        }
    }
}

impl fmt::Display for StorageLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for StorageLocation {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "local" => Ok(StorageLocation::Local),
            "server" | "remote" => Ok(StorageLocation::Server),
            "both" => Ok(StorageLocation::Both),
            "pending" => Ok(StorageLocation::Pending),
            other => anyhow::bail!("Unknown storage location: '{}'", other),
        }
    }
}

/// Unified storage metadata row across `candidate_resumes` and `job_attachments`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageItem {
    pub id: String,
    pub kind: FileKind,
    pub file_name: String,
    pub file_size: i64,
    pub mime_type: Option<String>,
    pub sha256: Option<String>,
    pub has_local: bool,
    pub has_remote: bool,
    pub pending_upload: bool,
    pub remote_verified_at: Option<String>,
    pub location: StorageLocation,
    pub parent_id: String,
    pub parent_label: String,
    pub uploaded_at: String,
}

/// Aggregate disk usage and location counts across all active managed files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageSummary {
    pub local_bytes: i64,
    pub server_bytes: i64,
    pub local_only_count: usize,
    pub server_only_count: usize,
    pub both_count: usize,
    pub pending_count: usize,
    pub total_count: usize,
}

/// Which side of storage a filesystem audit checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageAuditScope {
    Local,
    Server,
}

/// Integrity status of an audited file blob on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageAuditStatus {
    Present,
    Missing,
    SizeMismatch,
    Sha256Mismatch,
}

/// Non-present finding produced by `Database::audit_storage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageAuditEntry {
    pub id: String,
    pub kind: FileKind,
    pub file_name: String,
    pub parent_id: String,
    pub parent_label: String,
    pub status: StorageAuditStatus,
    pub expected_size: i64,
    pub actual_size: Option<i64>,
    pub expected_sha256: Option<String>,
    pub actual_sha256: Option<String>,
    pub resolved_path: String,
}

/// Top-level regular file found on disk that is not referenced by any active audited record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrphanedFileEntry {
    pub kind: FileKind,
    pub file_name: String,
    pub path: String,
    pub file_size: i64,
}

/// Summary and findings returned by `Database::audit_storage`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageAuditReport {
    pub scope: StorageAuditScope,
    pub present_count: usize,
    pub missing_count: usize,
    pub mismatch_count: usize,
    pub orphaned_count: usize,
    pub entries: Vec<StorageAuditEntry>,
    pub orphaned_files: Vec<OrphanedFileEntry>,
}

/// Server response returned by `PUT /api/storage/files/{kind}/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageUploadResponse {
    pub id: String,
    pub kind: FileKind,
    pub sha256: String,
    pub file_size: i64,
    pub verified_at: String,
}

/// Outcome classification for an attempted storage repair or orphan cleanup entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StorageRepairOutcome {
    Repaired,
    Skipped,
    Unrepairable,
    Failed,
}

/// Entry produced by storage repair or orphan cleanup operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageRepairEntry {
    pub kind: FileKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub file_name: String,
    pub scope: StorageAuditScope,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub outcome: StorageRepairOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Target specification for deleting a single orphaned file from managed storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrphanFileTarget {
    pub kind: FileKind,
    pub file_name: String,
}

/// Request payload for cleaning up orphaned files on disk.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageOrphanCleanupRequest {
    pub orphans: Vec<OrphanFileTarget>,
    #[serde(default)]
    pub dry_run: Option<bool>,
}

/// Summary and per-file entries returned by `Database::delete_orphaned_storage_files`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageOrphanCleanupReport {
    pub scope: StorageAuditScope,
    pub deleted_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub entries: Vec<StorageRepairEntry>,
}

/// Grouped report for storage repair operations across desktop and server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageRepairReport {
    pub repaired: Vec<StorageRepairEntry>,
    pub skipped: Vec<StorageRepairEntry>,
    pub unrepairable: Vec<StorageRepairEntry>,
    pub failed: Vec<StorageRepairEntry>,
}

/// Summary and per-file entries returned by `Database::gc_expired_tombstone_blobs`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TombstoneGcReport {
    pub scope: StorageAuditScope,
    pub retention_days: u32,
    pub cutoff: String,
    pub dry_run: bool,
    pub deleted_count: usize,
    pub skipped_count: usize,
    pub failed_count: usize,
    pub bytes_freed: u64,
    pub entries: Vec<StorageRepairEntry>,
}

/// Compute the UTC RFC3339 cutoff timestamp `retention_days` ago.
pub fn tombstone_retention_cutoff(retention_days: u32) -> String {
    (Utc::now() - Duration::days(retention_days as i64))
        .to_rfc3339_opts(SecondsFormat::Micros, true)
}

struct StorageAuditRow {
    id: String,
    kind: FileKind,
    file_name: String,
    file_path: String,
    file_size: i64,
    sha256: Option<String>,
    parent_id: String,
    parent_label: String,
}

fn record_known_path(known_paths: &mut HashSet<PathBuf>, resolved: &Path) {
    known_paths.insert(resolved.to_path_buf());
    if let Ok(canonical) = fs::canonicalize(resolved) {
        known_paths.insert(canonical);
    }
}

fn collect_known_paths(
    rows: &[StorageAuditRow],
    resume_dir: &Path,
    job_attachment_dir: &Path,
) -> HashSet<PathBuf> {
    let mut known_paths = HashSet::new();
    for row in rows {
        let dir = match row.kind {
            FileKind::Resume => resume_dir,
            FileKind::JobAttachment => job_attachment_dir,
        };
        let resolved = resolve_stored_blob_path(
            dir,
            row.kind,
            &row.id,
            &row.file_name,
            Path::new(&row.file_path),
        );
        record_known_path(&mut known_paths, &resolved);
    }
    known_paths
}

/// Validate a managed storage file ID, trimming surrounding whitespace and
/// rejecting empty values, path separators, traversal sequences (`..`), and control characters.
pub fn validate_file_id(id: &str) -> Result<&str> {
    let trimmed = id.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.chars().any(|c| c.is_control())
    {
        anyhow::bail!("Invalid file id: '{id}'");
    }
    Ok(trimmed)
}

fn is_safe_orphan_file_name(file_name: &str) -> bool {
    !file_name.is_empty()
        && !file_name.starts_with('.')
        && !file_name.contains('/')
        && !file_name.contains('\\')
        && !file_name.contains('\0')
        && !file_name.contains("..")
}

/// Sanitize a file name according to its managed [`FileKind`].
pub fn safe_name_for_kind(kind: FileKind, file_name: &str) -> String {
    match kind {
        FileKind::Resume => sanitize_filename(file_name, "resume.pdf", false),
        FileKind::JobAttachment => sanitize_job_filename(file_name),
    }
}

/// Compute the managed blob path (`<storage_dir>/<id>_<safe_name>`) for a file record.
pub fn storage_blob_path(storage_dir: &Path, kind: FileKind, id: &str, file_name: &str) -> PathBuf {
    let safe_name = safe_name_for_kind(kind, file_name);
    storage_dir.join(format!("{id}_{safe_name}"))
}

/// Resolve the on-disk path for a stored blob, preferring the managed path if it exists.
pub fn resolve_stored_blob_path(
    storage_dir: &Path,
    kind: FileKind,
    id: &str,
    file_name: &str,
    record_file_path: &Path,
) -> PathBuf {
    let managed_path = storage_blob_path(storage_dir, kind, id, file_name);
    if fs::symlink_metadata(&managed_path)
        .map(|m| !m.file_type().is_symlink() && m.is_file())
        .unwrap_or(false)
    {
        managed_path
    } else {
        record_file_path.to_path_buf()
    }
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Compute the lowercase hex SHA-256 digest of an in-memory byte slice.
pub fn compute_bytes_sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    bytes_to_hex(&hasher.finalize())
}

fn compute_reader_sha256(reader: &mut impl Read, path: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader
            .read(&mut buf)
            .with_context(|| format!("Failed to read file for SHA-256 hashing: {:?}", path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(bytes_to_hex(&hasher.finalize()))
}

/// Compute the lowercase hex SHA-256 digest of a file on disk using streaming reads.
pub fn compute_file_sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path)
        .with_context(|| format!("Failed to open file for SHA-256 hashing: {:?}", path))?;
    compute_reader_sha256(&mut file, path)
}

fn normalize_sha256(sha256: &str) -> Result<String> {
    let normalized = sha256.trim().to_ascii_lowercase();
    if normalized.len() != 64 || !normalized.bytes().all(|b| b.is_ascii_hexdigit()) {
        anyhow::bail!("SHA-256 digest must be 64 ASCII hex digits");
    }
    Ok(normalized)
}

fn infer_mime_type(file_name: &str) -> Option<String> {
    Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty())
        .map(|e| mime_type_for_extension(e).to_string())
}

fn map_resume_storage_item(row: &Row<'_>) -> rusqlite::Result<StorageItem> {
    let id: String = row.get(0)?;
    let file_name: String = row.get(1)?;
    let file_size: i64 = row.get(2)?;
    let sha256: Option<String> = row.get(3)?;
    let has_local: bool = row.get::<_, i64>(4)? != 0;
    let has_remote: bool = row.get::<_, i64>(5)? != 0;
    let pending_upload: bool = row.get::<_, i64>(6)? != 0;
    let remote_verified_at: Option<String> = row.get(7)?;
    let parent_id: String = row.get(8)?;
    let raw_label: String = row.get(9)?;
    let uploaded_at: String = row.get(10)?;

    let parent_label = if raw_label.is_empty() {
        parent_id.clone()
    } else {
        raw_label
    };
    let location = StorageLocation::resolve(has_local, has_remote, pending_upload);
    let mime_type = infer_mime_type(&file_name);

    Ok(StorageItem {
        id,
        kind: FileKind::Resume,
        file_name,
        file_size: file_size.max(0),
        mime_type,
        sha256,
        has_local,
        has_remote,
        pending_upload,
        remote_verified_at,
        location,
        parent_id,
        parent_label,
        uploaded_at,
    })
}

fn map_job_attachment_storage_item(row: &Row<'_>) -> rusqlite::Result<StorageItem> {
    let id: String = row.get(0)?;
    let file_name: String = row.get(1)?;
    let file_size: i64 = row.get(2)?;
    let mime_type: Option<String> = row.get(3)?;
    let sha256: Option<String> = row.get(4)?;
    let has_local: bool = row.get::<_, i64>(5)? != 0;
    let has_remote: bool = row.get::<_, i64>(6)? != 0;
    let pending_upload: bool = row.get::<_, i64>(7)? != 0;
    let remote_verified_at: Option<String> = row.get(8)?;
    let parent_id: String = row.get(9)?;
    let raw_label: String = row.get(10)?;
    let uploaded_at: String = row.get(11)?;

    let parent_label = if raw_label.is_empty() {
        parent_id.clone()
    } else {
        raw_label
    };
    let location = StorageLocation::resolve(has_local, has_remote, pending_upload);
    let resolved_mime_type = mime_type.or_else(|| infer_mime_type(&file_name));

    Ok(StorageItem {
        id,
        kind: FileKind::JobAttachment,
        file_name,
        file_size: file_size.max(0),
        mime_type: resolved_mime_type,
        sha256,
        has_local,
        has_remote,
        pending_upload,
        remote_verified_at,
        location,
        parent_id,
        parent_label,
        uploaded_at,
    })
}

const RESUME_STORAGE_SELECT: &str = r#"
    SELECT
        cr.id,
        cr.file_name,
        COALESCE(cr.file_size, 0),
        cr.sha256,
        cr.has_local,
        cr.has_remote,
        cr.pending_upload,
        cr.remote_verified_at,
        cr.candidate_profile_id,
        TRIM(COALESCE(cp.first_name, '') || ' ' || COALESCE(cp.last_name, '')),
        cr.uploaded_at
    FROM candidate_resumes cr
    LEFT JOIN candidate_profiles cp ON cr.candidate_profile_id = cp.id AND cp.deleted_at IS NULL
"#;

const JOB_ATTACHMENT_STORAGE_SELECT: &str = r#"
    SELECT
        ja.id,
        ja.file_name,
        COALESCE(ja.file_size, 0),
        ja.mime_type,
        ja.sha256,
        ja.has_local,
        ja.has_remote,
        ja.pending_upload,
        ja.remote_verified_at,
        ja.job_id,
        COALESCE(j.title, ''),
        ja.uploaded_at
    FROM job_attachments ja
    LEFT JOIN jobs j ON ja.job_id = j.id AND j.deleted_at IS NULL
"#;

impl Database {
    /// Look up a single active storage item by primary key.
    pub fn get_storage_item(&self, kind: FileKind, id: &str) -> Result<Option<StorageItem>> {
        let conn = self.read_conn();
        match kind {
            FileKind::Resume => {
                let sql =
                    format!("{RESUME_STORAGE_SELECT} WHERE cr.id = ?1 AND cr.deleted_at IS NULL");
                Ok(conn
                    .query_row(&sql, params![id], map_resume_storage_item)
                    .optional()?)
            }
            FileKind::JobAttachment => {
                let sql = format!(
                    "{JOB_ATTACHMENT_STORAGE_SELECT} WHERE ja.id = ?1 AND ja.deleted_at IS NULL"
                );
                Ok(conn
                    .query_row(&sql, params![id], map_job_attachment_storage_item)
                    .optional()?)
            }
        }
    }

    /// List active resumes and job attachments with unified storage metadata.
    ///
    /// Results are ordered newest-first by `uploaded_at DESC, id DESC`.
    pub fn list_storage_items(
        &self,
        kind_filter: Option<FileKind>,
        location_filter: Option<StorageLocation>,
    ) -> Result<Vec<StorageItem>> {
        let conn = self.read_conn();
        let mut items = Vec::new();

        if matches!(kind_filter, None | Some(FileKind::Resume)) {
            let sql = format!(
                "{RESUME_STORAGE_SELECT} WHERE cr.deleted_at IS NULL ORDER BY cr.uploaded_at DESC, cr.id DESC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], map_resume_storage_item)?;
            for row in rows {
                let item = row?;
                if location_filter.is_none_or(|loc| item.location == loc) {
                    items.push(item);
                }
            }
        }

        if matches!(kind_filter, None | Some(FileKind::JobAttachment)) {
            let sql = format!(
                "{JOB_ATTACHMENT_STORAGE_SELECT} WHERE ja.deleted_at IS NULL ORDER BY ja.uploaded_at DESC, ja.id DESC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], map_job_attachment_storage_item)?;
            for row in rows {
                let item = row?;
                if location_filter.is_none_or(|loc| item.location == loc) {
                    items.push(item);
                }
            }
        }

        items.sort_by(|a, b| {
            b.uploaded_at
                .cmp(&a.uploaded_at)
                .then_with(|| b.id.cmp(&a.id))
        });

        Ok(items)
    }

    /// Compute aggregate local/server byte usage and location counts for all active files.
    pub fn get_storage_summary(&self) -> Result<StorageSummary> {
        let items = self.list_storage_items(None, None)?;
        let mut summary = StorageSummary::default();

        for item in &items {
            if item.has_local {
                summary.local_bytes += item.file_size;
            }
            if item.has_remote {
                summary.server_bytes += item.file_size;
            }
            match item.location {
                StorageLocation::Local => summary.local_only_count += 1,
                StorageLocation::Server => summary.server_only_count += 1,
                StorageLocation::Both => summary.both_count += 1,
                StorageLocation::Pending => summary.pending_count += 1,
            }
            summary.total_count += 1;
        }

        Ok(summary)
    }

    /// Mark a file as uploaded and verified on the remote server.
    pub fn mark_file_uploaded(
        &self,
        kind: FileKind,
        id: &str,
        sha256: &str,
        verified_at: &str,
    ) -> Result<()> {
        let sha = normalize_sha256(sha256)?;
        let verified = verified_at.trim();
        if verified.is_empty() {
            anyhow::bail!("remote verification timestamp must not be empty");
        }
        let now = now_sync_timestamp();
        let sql = format!(
            "UPDATE {} SET sha256 = ?1, has_remote = 1, pending_upload = 0, remote_verified_at = ?2, updated_at = ?3, sync_seq = 0 WHERE id = ?4 AND deleted_at IS NULL",
            kind.table_name()
        );
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let affected = tx.execute(&sql, params![sha, verified, now, id])?;
        if affected == 0 {
            anyhow::bail!("{} '{}' not found", kind, id);
        }
        clear_sync_conflict_for_row(&tx, kind.sync_table(), id)?;
        tx.commit()?;
        Ok(())
    }

    /// Mark a file as uploaded and verified on the remote server, updating `file_size` alongside `sha256`.
    pub fn mark_file_uploaded_with_size(
        &self,
        kind: FileKind,
        id: &str,
        sha256: &str,
        verified_at: &str,
        file_size: i64,
    ) -> Result<()> {
        let sha = normalize_sha256(sha256)?;
        let verified = verified_at.trim();
        if verified.is_empty() {
            anyhow::bail!("remote verification timestamp must not be empty");
        }
        let now = now_sync_timestamp();
        let sql = format!(
            "UPDATE {} SET file_size = ?1, sha256 = ?2, has_remote = 1, pending_upload = 0, remote_verified_at = ?3, updated_at = ?4, sync_seq = 0 WHERE id = ?5 AND deleted_at IS NULL",
            kind.table_name()
        );
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let affected = tx.execute(&sql, params![file_size.max(0), sha, verified, now, id])?;
        if affected == 0 {
            anyhow::bail!("{} '{}' not found", kind, id);
        }
        clear_sync_conflict_for_row(&tx, kind.sync_table(), id)?;
        tx.commit()?;
        Ok(())
    }

    /// Check whether any other active row or retained tombstone references `target_path`.
    pub fn is_storage_path_referenced(
        &self,
        kind: FileKind,
        target_path: &Path,
        storage_dir: &Path,
        exclude_id: &str,
    ) -> Result<bool> {
        let cutoff = tombstone_retention_cutoff(TOMBSTONE_BLOB_RETENTION_DAYS);
        let protected = self.load_protected_storage_rows(&cutoff)?;
        let target_canon =
            fs::canonicalize(target_path).unwrap_or_else(|_| target_path.to_path_buf());
        for row in protected {
            if row.kind != kind || row.id == exclude_id {
                continue;
            }
            let resolved = resolve_stored_blob_path(
                storage_dir,
                row.kind,
                &row.id,
                &row.file_name,
                Path::new(&row.file_path),
            );
            let resolved_canon = fs::canonicalize(&resolved).unwrap_or(resolved);
            if resolved_canon == target_canon {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Mark a file as stored directly on the server (e.g. server web-UI upload).
    pub fn mark_file_server_stored(
        &self,
        kind: FileKind,
        id: &str,
        sha256: &str,
        verified_at: &str,
    ) -> Result<()> {
        let sha = normalize_sha256(sha256)?;
        let verified = verified_at.trim();
        if verified.is_empty() {
            anyhow::bail!("remote verification timestamp must not be empty");
        }
        let now = now_sync_timestamp();
        let sql = format!(
            "UPDATE {} SET has_remote = 1, has_local = 0, pending_upload = 0, sha256 = ?1, remote_verified_at = ?2, updated_at = ?3, sync_seq = 0 WHERE id = ?4 AND deleted_at IS NULL",
            kind.table_name()
        );
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let affected = tx.execute(&sql, params![sha, verified, now, id])?;
        if affected == 0 {
            anyhow::bail!("{} '{}' not found", kind, id);
        }
        clear_sync_conflict_for_row(&tx, kind.sync_table(), id)?;
        tx.commit()?;
        Ok(())
    }

    /// Mark a file as queued for upload to the remote server.
    pub fn mark_file_pending_upload(&self, kind: FileKind, id: &str, sha256: &str) -> Result<()> {
        let sha = normalize_sha256(sha256)?;
        let now = now_sync_timestamp();
        let sql = format!(
            "UPDATE {} SET sha256 = ?1, pending_upload = 1, updated_at = ?2 WHERE id = ?3 AND deleted_at IS NULL",
            kind.table_name()
        );
        let conn = self.write_conn();
        let affected = conn.execute(&sql, params![sha, now, id])?;
        if affected == 0 {
            anyhow::bail!("{} '{}' not found", kind, id);
        }
        Ok(())
    }

    /// Mark a file's local copy as removed.
    ///
    /// Enforces the last-copy safety guard: refuses unless a verified remote copy exists
    /// (`has_remote == 1`, non-empty `sha256`, and non-empty `remote_verified_at`).
    pub fn mark_file_local_removed(&self, kind: FileKind, id: &str) -> Result<()> {
        let table = kind.table_name();
        let select_sql = format!(
            "SELECT has_remote, sha256, remote_verified_at FROM {} WHERE id = ?1 AND deleted_at IS NULL",
            table
        );
        let now = now_sync_timestamp();
        let update_sql = format!(
            "UPDATE {} SET has_local = 0, pending_upload = 0, updated_at = ?1 WHERE id = ?2 AND deleted_at IS NULL",
            table
        );

        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let (has_remote, sha256, remote_verified_at): (i64, Option<String>, Option<String>) = tx
            .query_row(&select_sql, params![id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .map_err(|_| anyhow::anyhow!("{} '{}' not found", kind, id))?;

        if has_remote == 0 {
            anyhow::bail!(
                "Cannot remove local copy of {} '{}': no remote copy exists",
                kind,
                id
            );
        }
        let has_valid_sha = sha256
            .as_deref()
            .is_some_and(|s| normalize_sha256(s).is_ok());
        let is_verified = remote_verified_at
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false);
        if !has_valid_sha || !is_verified {
            anyhow::bail!(
                "Cannot remove local copy of {} '{}': remote copy SHA-256 checksum is not verified",
                kind,
                id
            );
        }

        tx.execute(&update_sql, params![now, id])?;
        tx.commit()?;
        Ok(())
    }

    /// Mark a file's remote copy as removed.
    ///
    /// Enforces the last-copy safety guard: refuses if `has_local == 0`.
    pub fn mark_file_remote_removed(&self, kind: FileKind, id: &str) -> Result<()> {
        let table = kind.table_name();
        let select_sql = format!(
            "SELECT has_local FROM {} WHERE id = ?1 AND deleted_at IS NULL",
            table
        );
        let now = now_sync_timestamp();
        let update_sql = format!(
            "UPDATE {} SET has_remote = 0, remote_verified_at = NULL, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
            table
        );

        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let has_local: i64 = tx
            .query_row(&select_sql, params![id], |row| row.get(0))
            .map_err(|_| anyhow::anyhow!("{} '{}' not found", kind, id))?;

        if has_local == 0 {
            anyhow::bail!(
                "Cannot remove remote copy of {} '{}': no local copy exists",
                kind,
                id
            );
        }

        tx.execute(&update_sql, params![now, id])?;
        clear_sync_conflict_for_row(&tx, kind.sync_table(), id)?;
        tx.commit()?;
        Ok(())
    }

    /// Forcefully mark a file's remote copy as removed without checking `has_local`.
    ///
    /// Intended only for explicit user-confirmed forced deletions (e.g. `?force=true`).
    pub fn force_mark_file_remote_removed(&self, kind: FileKind, id: &str) -> Result<()> {
        let now = now_sync_timestamp();
        let sql = format!(
            "UPDATE {} SET has_remote = 0, remote_verified_at = NULL, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
            kind.table_name()
        );
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let affected = tx.execute(&sql, params![now, id])?;
        if affected == 0 {
            anyhow::bail!("{} '{}' not found", kind, id);
        }
        clear_sync_conflict_for_row(&tx, kind.sync_table(), id)?;
        tx.commit()?;
        Ok(())
    }

    /// Record that a local copy of the file is present on disk with the given path, size, and hash.
    pub fn mark_file_local_present(
        &self,
        kind: FileKind,
        id: &str,
        file_path: &str,
        file_size: i64,
        sha256: &str,
    ) -> Result<()> {
        let sha = normalize_sha256(sha256)?;
        let now = now_sync_timestamp();
        let sql = format!(
            "UPDATE {} SET file_path = ?1, file_size = ?2, sha256 = ?3, has_local = 1, updated_at = ?4 WHERE id = ?5 AND deleted_at IS NULL",
            kind.table_name()
        );
        let conn = self.write_conn();
        let affected = conn.execute(&sql, params![file_path, file_size.max(0), sha, now, id])?;
        if affected == 0 {
            anyhow::bail!("{} '{}' not found", kind, id);
        }
        Ok(())
    }

    fn query_storage_audit_rows(
        &self,
        kind: FileKind,
        where_clause: &str,
        join_parents: bool,
        order_by_deleted: bool,
        sql_params: &[&dyn rusqlite::ToSql],
    ) -> Result<Vec<StorageAuditRow>> {
        let (table, alias, parent_col, join_sql, label_expr) = match kind {
            FileKind::Resume => (
                "candidate_resumes",
                "cr",
                "candidate_profile_id",
                if join_parents {
                    "LEFT JOIN candidate_profiles cp ON cr.candidate_profile_id = cp.id AND cp.deleted_at IS NULL"
                } else {
                    ""
                },
                if join_parents {
                    "TRIM(COALESCE(cp.first_name, '') || ' ' || COALESCE(cp.last_name, ''))"
                } else {
                    "''"
                },
            ),
            FileKind::JobAttachment => (
                "job_attachments",
                "ja",
                "job_id",
                if join_parents {
                    "LEFT JOIN jobs j ON ja.job_id = j.id AND j.deleted_at IS NULL"
                } else {
                    ""
                },
                if join_parents {
                    "COALESCE(j.title, '')"
                } else {
                    "''"
                },
            ),
        };
        let order_sql = if order_by_deleted {
            format!("{alias}.deleted_at ASC, {alias}.id ASC")
        } else {
            format!("{alias}.uploaded_at DESC, {alias}.id DESC")
        };
        let sql = format!(
            r#"
            SELECT
                {alias}.id,
                {alias}.file_name,
                {alias}.file_path,
                COALESCE({alias}.file_size, 0),
                {alias}.sha256,
                {alias}.{parent_col},
                {label_expr}
            FROM {table} {alias}
            {join_sql}
            WHERE {where_clause}
            ORDER BY {order_sql}
            "#
        );

        let conn = self.read_conn();
        let mut stmt = conn.prepare(&sql)?;
        let mapped = stmt.query_map(sql_params, |row| {
            let parent_id: String = row.get(5)?;
            let raw_label: String = row.get(6)?;
            let parent_label = if raw_label.is_empty() {
                parent_id.clone()
            } else {
                raw_label
            };
            Ok(StorageAuditRow {
                id: row.get(0)?,
                kind,
                file_name: row.get(1)?,
                file_path: row.get(2)?,
                file_size: row.get::<_, i64>(3)?.max(0),
                sha256: row.get(4)?,
                parent_id,
                parent_label,
            })
        })?;
        mapped
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(Into::into)
    }

    fn load_storage_audit_rows(
        &self,
        resume_where: &str,
        attachment_where: &str,
        join_parents: bool,
        order_by_deleted: bool,
        sql_params: &[&dyn rusqlite::ToSql],
    ) -> Result<Vec<StorageAuditRow>> {
        let mut rows = self.query_storage_audit_rows(
            FileKind::Resume,
            resume_where,
            join_parents,
            order_by_deleted,
            sql_params,
        )?;
        rows.extend(self.query_storage_audit_rows(
            FileKind::JobAttachment,
            attachment_where,
            join_parents,
            order_by_deleted,
            sql_params,
        )?);
        Ok(rows)
    }

    fn scope_extra_sql(alias: &str, scope_filter: Option<StorageAuditScope>) -> String {
        match scope_filter {
            Some(StorageAuditScope::Local) => format!(" AND {alias}.has_local = 1"),
            Some(StorageAuditScope::Server) => format!(" AND {alias}.has_remote = 1"),
            None => String::new(),
        }
    }

    fn load_storage_rows(
        &self,
        scope_filter: Option<StorageAuditScope>,
    ) -> Result<Vec<StorageAuditRow>> {
        let resume_where = format!(
            "cr.deleted_at IS NULL{}",
            Self::scope_extra_sql("cr", scope_filter)
        );
        let attachment_where = format!(
            "ja.deleted_at IS NULL{}",
            Self::scope_extra_sql("ja", scope_filter)
        );
        self.load_storage_audit_rows(&resume_where, &attachment_where, true, false, &[])
    }

    /// Load all active rows AND retained tombstones (`deleted_at IS NULL OR deleted_at >= cutoff`)
    /// regardless of `has_local`/`has_remote` flags, used to protect blobs from orphan detection/GC.
    fn load_protected_storage_rows(&self, cutoff: &str) -> Result<Vec<StorageAuditRow>> {
        self.load_storage_audit_rows(
            "cr.deleted_at IS NULL OR cr.deleted_at >= ?1",
            "ja.deleted_at IS NULL OR ja.deleted_at >= ?1",
            true,
            false,
            &[&cutoff],
        )
    }

    fn load_expired_tombstone_rows(
        &self,
        scope: StorageAuditScope,
        cutoff: &str,
    ) -> Result<Vec<StorageAuditRow>> {
        let resume_where = format!(
            "cr.deleted_at IS NOT NULL AND cr.deleted_at < ?1{}",
            Self::scope_extra_sql("cr", Some(scope))
        );
        let attachment_where = format!(
            "ja.deleted_at IS NOT NULL AND ja.deleted_at < ?1{}",
            Self::scope_extra_sql("ja", Some(scope))
        );
        self.load_storage_audit_rows(&resume_where, &attachment_where, false, true, &[&cutoff])
    }

    fn clear_tombstone_storage_flags_local(
        &self,
        scope: StorageAuditScope,
        kind: FileKind,
        id: &str,
    ) -> Result<()> {
        // Deliberately do NOT touch updated_at or sync_seq: blob GC is purely local housekeeping.
        let sql = match scope {
            StorageAuditScope::Local => format!(
                "UPDATE {} SET has_local = 0, pending_upload = 0 WHERE id = ?1 AND deleted_at IS NOT NULL",
                kind.table_name()
            ),
            StorageAuditScope::Server => format!(
                "UPDATE {} SET has_remote = 0, remote_verified_at = NULL WHERE id = ?1 AND deleted_at IS NOT NULL",
                kind.table_name()
            ),
        };
        let conn = self.write_conn();
        conn.execute(&sql, params![id])?;
        Ok(())
    }

    /// Audit on-disk blobs for the given storage scope against database metadata.
    ///
    /// Status priority: missing -> size mismatch -> sha256 mismatch -> present.
    /// Present files are counted in `present_count` and omitted from `entries`.
    /// Orphaned files are top-level regular files in `resume_dir` and `job_attachment_dir`
    /// not referenced by any active record or retained tombstone (dotfiles and subdirectories are ignored).
    pub fn audit_storage(
        &self,
        scope: StorageAuditScope,
        resume_dir: &Path,
        job_attachment_dir: &Path,
    ) -> Result<StorageAuditReport> {
        let rows_to_audit = self.load_storage_rows(Some(scope))?;
        let cutoff = tombstone_retention_cutoff(TOMBSTONE_BLOB_RETENTION_DAYS);
        let protected_rows = self.load_protected_storage_rows(&cutoff)?;
        let mut known_paths = collect_known_paths(&protected_rows, resume_dir, job_attachment_dir);

        let mut present_count = 0usize;
        let mut missing_count = 0usize;
        let mut mismatch_count = 0usize;
        let mut entries = Vec::new();

        for row in rows_to_audit {
            let dir = match row.kind {
                FileKind::Resume => resume_dir,
                FileKind::JobAttachment => job_attachment_dir,
            };
            let canonical_dir = fs::canonicalize(dir).ok();
            let resolved = canonical_dir.as_deref().and_then(|cdir| {
                let managed_path = storage_blob_path(cdir, row.kind, &row.id, &row.file_name);
                if managed_path.parent() == Some(cdir) {
                    if let Ok(meta) = fs::symlink_metadata(&managed_path) {
                        if !meta.file_type().is_symlink() && meta.is_file() {
                            return fs::canonicalize(&managed_path)
                                .ok()
                                .filter(|cp| cp.parent() == Some(cdir));
                        }
                        return None;
                    }
                }
                if row.file_path.is_empty() {
                    return None;
                }
                let record_path = Path::new(&row.file_path);
                let parent = record_path.parent()?;
                if parent != cdir && parent != dir {
                    return None;
                }
                let fname = record_path.file_name()?;
                let candidate = cdir.join(fname);
                if candidate.parent() != Some(cdir) {
                    return None;
                }
                let meta = fs::symlink_metadata(&candidate).ok()?;
                if meta.file_type().is_symlink() || !meta.is_file() {
                    return None;
                }
                fs::canonicalize(&candidate)
                    .ok()
                    .filter(|cp| cp.parent() == Some(cdir))
            });

            let Some(resolved) = resolved else {
                missing_count += 1;
                entries.push(StorageAuditEntry {
                    id: row.id,
                    kind: row.kind,
                    file_name: row.file_name,
                    parent_id: row.parent_id,
                    parent_label: row.parent_label,
                    status: StorageAuditStatus::Missing,
                    expected_size: row.file_size,
                    actual_size: None,
                    expected_sha256: row.sha256,
                    actual_sha256: None,
                    resolved_path: row.file_path,
                });
                continue;
            };
            record_known_path(&mut known_paths, &resolved);
            let resolved_str = resolved.to_string_lossy().into_owned();

            let lmeta = match fs::symlink_metadata(&resolved) {
                Ok(m) if !m.file_type().is_symlink() && m.is_file() => m,
                _ => {
                    missing_count += 1;
                    entries.push(StorageAuditEntry {
                        id: row.id,
                        kind: row.kind,
                        file_name: row.file_name,
                        parent_id: row.parent_id,
                        parent_label: row.parent_label,
                        status: StorageAuditStatus::Missing,
                        expected_size: row.file_size,
                        actual_size: None,
                        expected_sha256: row.sha256,
                        actual_sha256: None,
                        resolved_path: resolved_str,
                    });
                    continue;
                }
            };

            let mut file = match File::open(&resolved) {
                Ok(f) => f,
                Err(_) => {
                    missing_count += 1;
                    entries.push(StorageAuditEntry {
                        id: row.id,
                        kind: row.kind,
                        file_name: row.file_name,
                        parent_id: row.parent_id,
                        parent_label: row.parent_label,
                        status: StorageAuditStatus::Missing,
                        expected_size: row.file_size,
                        actual_size: None,
                        expected_sha256: row.sha256,
                        actual_sha256: None,
                        resolved_path: resolved_str,
                    });
                    continue;
                }
            };

            let meta = match file.metadata() {
                Ok(m) if m.is_file() => m,
                _ => {
                    missing_count += 1;
                    entries.push(StorageAuditEntry {
                        id: row.id,
                        kind: row.kind,
                        file_name: row.file_name,
                        parent_id: row.parent_id,
                        parent_label: row.parent_label,
                        status: StorageAuditStatus::Missing,
                        expected_size: row.file_size,
                        actual_size: None,
                        expected_sha256: row.sha256,
                        actual_sha256: None,
                        resolved_path: resolved_str,
                    });
                    continue;
                }
            };

            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.dev() != lmeta.dev() || meta.ino() != lmeta.ino() {
                    missing_count += 1;
                    entries.push(StorageAuditEntry {
                        id: row.id,
                        kind: row.kind,
                        file_name: row.file_name,
                        parent_id: row.parent_id,
                        parent_label: row.parent_label,
                        status: StorageAuditStatus::Missing,
                        expected_size: row.file_size,
                        actual_size: None,
                        expected_sha256: row.sha256,
                        actual_sha256: None,
                        resolved_path: resolved_str,
                    });
                    continue;
                }
            }
            #[cfg(not(unix))]
            let _ = lmeta;

            let actual_size = meta.len() as i64;
            if row.file_size > 0 && actual_size != row.file_size {
                mismatch_count += 1;
                entries.push(StorageAuditEntry {
                    id: row.id,
                    kind: row.kind,
                    file_name: row.file_name,
                    parent_id: row.parent_id,
                    parent_label: row.parent_label,
                    status: StorageAuditStatus::SizeMismatch,
                    expected_size: row.file_size,
                    actual_size: Some(actual_size),
                    expected_sha256: row.sha256,
                    actual_sha256: None,
                    resolved_path: resolved_str,
                });
                continue;
            }

            if let Some(ref expected) = row.sha256 {
                let expected_norm = expected.trim().to_ascii_lowercase();
                if !expected_norm.is_empty() {
                    let actual_sha = compute_reader_sha256(&mut file, &resolved)?;
                    if actual_sha != expected_norm {
                        mismatch_count += 1;
                        entries.push(StorageAuditEntry {
                            id: row.id,
                            kind: row.kind,
                            file_name: row.file_name,
                            parent_id: row.parent_id,
                            parent_label: row.parent_label,
                            status: StorageAuditStatus::Sha256Mismatch,
                            expected_size: row.file_size,
                            actual_size: Some(actual_size),
                            expected_sha256: row.sha256,
                            actual_sha256: Some(actual_sha),
                            resolved_path: resolved_str,
                        });
                        continue;
                    }
                }
            }

            present_count += 1;
        }

        let mut orphaned_files = Vec::new();
        for (kind, dir) in [
            (FileKind::Resume, resume_dir),
            (FileKind::JobAttachment, job_attachment_dir),
        ] {
            if !dir.is_dir() {
                continue;
            }
            for entry_res in fs::read_dir(dir)
                .with_context(|| format!("Failed to read storage directory {:?}", dir))?
            {
                let entry = entry_res?;
                let file_name = entry.file_name().to_string_lossy().into_owned();
                if file_name.starts_with('.') {
                    continue;
                }
                let path = entry.path();
                let meta = match fs::symlink_metadata(&path) {
                    Ok(m) if !m.file_type().is_symlink() && m.is_file() => m,
                    _ => continue,
                };
                let is_known = known_paths.contains(&path)
                    || fs::canonicalize(&path)
                        .map(|c| known_paths.contains(&c))
                        .unwrap_or(false);
                if !is_known {
                    let file_size = meta.len() as i64;
                    orphaned_files.push(OrphanedFileEntry {
                        kind,
                        file_name,
                        path: path.to_string_lossy().into_owned(),
                        file_size,
                    });
                }
            }
        }
        orphaned_files.sort_by(|a, b| {
            a.kind
                .as_str()
                .cmp(b.kind.as_str())
                .then_with(|| a.file_name.cmp(&b.file_name))
        });

        Ok(StorageAuditReport {
            scope,
            present_count,
            missing_count,
            mismatch_count,
            orphaned_count: orphaned_files.len(),
            entries,
            orphaned_files,
        })
    }

    /// Safely delete orphaned files from managed storage directories.
    ///
    /// Re-computes known paths across all active (non-deleted) records AND retained tombstones
    /// (`deleted_at >= now - TOMBSTONE_BLOB_RETENTION_DAYS`) regardless of `has_local`/`has_remote`,
    /// validates each target is a safe non-hidden single basename whose canonical path is a direct
    /// regular-file child of the canonical storage directory, and refuses to delete any referenced file.
    pub fn delete_orphaned_storage_files(
        &self,
        scope: StorageAuditScope,
        resume_dir: &Path,
        job_attachment_dir: &Path,
        targets: &[OrphanFileTarget],
        dry_run: bool,
    ) -> Result<StorageOrphanCleanupReport> {
        let cutoff = tombstone_retention_cutoff(TOMBSTONE_BLOB_RETENTION_DAYS);
        let protected_rows = self.load_protected_storage_rows(&cutoff)?;
        let known_paths = collect_known_paths(&protected_rows, resume_dir, job_attachment_dir);

        let mut deleted_count = 0usize;
        let mut skipped_count = 0usize;
        let mut failed_count = 0usize;
        let mut entries = Vec::with_capacity(targets.len());

        for target in targets {
            let push_entry = |entries: &mut Vec<StorageRepairEntry>,
                              outcome: StorageRepairOutcome,
                              reason: Option<String>,
                              error: Option<String>| {
                entries.push(StorageRepairEntry {
                    kind: target.kind,
                    id: None,
                    file_name: target.file_name.clone(),
                    scope,
                    action: "delete_orphan".to_string(),
                    reason,
                    outcome,
                    error,
                });
            };

            if !is_safe_orphan_file_name(&target.file_name) {
                failed_count += 1;
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Failed,
                    Some("Invalid orphan file name".to_string()),
                    Some(
                        "File name must be a non-empty, non-hidden basename without path separators, null bytes, or '..'"
                            .to_string(),
                    ),
                );
                continue;
            }

            let dir = match target.kind {
                FileKind::Resume => resume_dir,
                FileKind::JobAttachment => job_attachment_dir,
            };

            if !dir.is_dir() {
                skipped_count += 1;
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Skipped,
                    Some("Storage directory does not exist".to_string()),
                    None,
                );
                continue;
            }

            let canonical_dir = match fs::canonicalize(dir) {
                Ok(p) => p,
                Err(e) => {
                    failed_count += 1;
                    push_entry(
                        &mut entries,
                        StorageRepairOutcome::Failed,
                        Some("Failed to canonicalize storage directory".to_string()),
                        Some(e.to_string()),
                    );
                    continue;
                }
            };

            let candidate = dir.join(&target.file_name);
            let symlink_meta = match fs::symlink_metadata(&candidate) {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    skipped_count += 1;
                    push_entry(
                        &mut entries,
                        StorageRepairOutcome::Skipped,
                        Some("File does not exist on disk".to_string()),
                        None,
                    );
                    continue;
                }
                Err(e) => {
                    failed_count += 1;
                    push_entry(
                        &mut entries,
                        StorageRepairOutcome::Failed,
                        Some("Failed to inspect target file metadata".to_string()),
                        Some(e.to_string()),
                    );
                    continue;
                }
            };

            if symlink_meta.is_dir()
                || (!symlink_meta.file_type().is_file() && !symlink_meta.file_type().is_symlink())
            {
                failed_count += 1;
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Failed,
                    Some("Target is not a regular file".to_string()),
                    None,
                );
                continue;
            }

            let canonical_path = match fs::canonicalize(&candidate) {
                Ok(p) => p,
                Err(e) => {
                    failed_count += 1;
                    push_entry(
                        &mut entries,
                        StorageRepairOutcome::Failed,
                        Some("Failed to canonicalize target path".to_string()),
                        Some(e.to_string()),
                    );
                    continue;
                }
            };

            if canonical_path.parent() != Some(canonical_dir.as_path()) {
                failed_count += 1;
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Failed,
                    Some("Target path escapes storage directory".to_string()),
                    None,
                );
                continue;
            }

            match fs::symlink_metadata(&canonical_path) {
                Ok(m) if !m.file_type().is_symlink() && m.is_file() => {}
                Ok(_) => {
                    failed_count += 1;
                    push_entry(
                        &mut entries,
                        StorageRepairOutcome::Failed,
                        Some("Target is not a regular file".to_string()),
                        None,
                    );
                    continue;
                }
                Err(e) => {
                    failed_count += 1;
                    push_entry(
                        &mut entries,
                        StorageRepairOutcome::Failed,
                        Some("Failed to inspect resolved target metadata".to_string()),
                        Some(e.to_string()),
                    );
                    continue;
                }
            }

            if known_paths.contains(&candidate) || known_paths.contains(&canonical_path) {
                skipped_count += 1;
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Skipped,
                    Some("File is referenced by an active database record".to_string()),
                    None,
                );
                continue;
            }

            if symlink_meta.file_type().is_symlink() {
                failed_count += 1;
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Failed,
                    Some("Target is not a regular file".to_string()),
                    None,
                );
                continue;
            }

            if dry_run {
                skipped_count += 1;
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Skipped,
                    Some("Dry run: orphan file would be deleted".to_string()),
                    None,
                );
                continue;
            }

            // Re-verify non-symlink regular file identity immediately before unlinking.
            let pre_remove_meta = match fs::symlink_metadata(&candidate) {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    skipped_count += 1;
                    push_entry(
                        &mut entries,
                        StorageRepairOutcome::Skipped,
                        Some("File does not exist on disk".to_string()),
                        None,
                    );
                    continue;
                }
                Err(e) => {
                    failed_count += 1;
                    push_entry(
                        &mut entries,
                        StorageRepairOutcome::Failed,
                        Some("Failed to inspect target file metadata".to_string()),
                        Some(e.to_string()),
                    );
                    continue;
                }
            };
            if pre_remove_meta.file_type().is_symlink() || !pre_remove_meta.is_file() {
                failed_count += 1;
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Failed,
                    Some("Target is not a regular file".to_string()),
                    None,
                );
                continue;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if pre_remove_meta.dev() != symlink_meta.dev()
                    || pre_remove_meta.ino() != symlink_meta.ino()
                {
                    failed_count += 1;
                    push_entry(
                        &mut entries,
                        StorageRepairOutcome::Failed,
                        Some("Target file changed before deletion".to_string()),
                        None,
                    );
                    continue;
                }
            }

            match fs::remove_file(&candidate) {
                Ok(()) => {
                    deleted_count += 1;
                    push_entry(&mut entries, StorageRepairOutcome::Repaired, None, None);
                }
                Err(e) => {
                    failed_count += 1;
                    push_entry(
                        &mut entries,
                        StorageRepairOutcome::Failed,
                        Some("Failed to delete orphan file".to_string()),
                        Some(e.to_string()),
                    );
                }
            }
        }

        Ok(StorageOrphanCleanupReport {
            scope,
            deleted_count,
            skipped_count,
            failed_count,
            entries,
        })
    }

    /// Garbage-collect on-disk blobs belonging to tombstones older than `retention_days`.
    ///
    /// Only canonical direct regular-file children of `resume_dir` / `job_attachment_dir` that
    /// are NOT referenced by any active row or retained tombstone are unlinked. `NotFound` is
    /// treated as already cleaned. DB flags (`has_local`/`pending_upload` or
    /// `has_remote`/`remote_verified_at`) are cleared locally without touching `updated_at`
    /// or `sync_seq`.
    pub fn gc_expired_tombstone_blobs(
        &self,
        scope: StorageAuditScope,
        resume_dir: &Path,
        job_attachment_dir: &Path,
        retention_days: u32,
        dry_run: bool,
    ) -> Result<TombstoneGcReport> {
        let cutoff = tombstone_retention_cutoff(retention_days);
        let protected_rows = self.load_protected_storage_rows(&cutoff)?;
        let protected_paths = collect_known_paths(&protected_rows, resume_dir, job_attachment_dir);
        let expired_rows = self.load_expired_tombstone_rows(scope, &cutoff)?;

        let mut deleted_count = 0usize;
        let mut skipped_count = 0usize;
        let mut failed_count = 0usize;
        let mut bytes_freed = 0u64;
        let mut entries = Vec::with_capacity(expired_rows.len());

        for row in expired_rows {
            let push_entry = |entries: &mut Vec<StorageRepairEntry>,
                              outcome: StorageRepairOutcome,
                              reason: Option<String>,
                              error: Option<String>| {
                entries.push(StorageRepairEntry {
                    kind: row.kind,
                    id: Some(row.id.clone()),
                    file_name: row.file_name.clone(),
                    scope,
                    action: "gc_tombstone_blob".to_string(),
                    reason,
                    outcome,
                    error,
                });
            };

            let dir = match row.kind {
                FileKind::Resume => resume_dir,
                FileKind::JobAttachment => job_attachment_dir,
            };

            if !dir.is_dir() {
                if !dry_run {
                    if let Err(e) =
                        self.clear_tombstone_storage_flags_local(scope, row.kind, &row.id)
                    {
                        failed_count += 1;
                        push_entry(
                            &mut entries,
                            StorageRepairOutcome::Failed,
                            Some("Failed to update tombstone storage flags".to_string()),
                            Some(e.to_string()),
                        );
                        continue;
                    }
                }
                skipped_count += 1;
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Skipped,
                    Some("Storage directory does not exist; flags marked clean".to_string()),
                    None,
                );
                continue;
            }

            let canonical_dir = match fs::canonicalize(dir) {
                Ok(p) => p,
                Err(e) => {
                    failed_count += 1;
                    push_entry(
                        &mut entries,
                        StorageRepairOutcome::Failed,
                        Some("Failed to canonicalize storage directory".to_string()),
                        Some(e.to_string()),
                    );
                    continue;
                }
            };

            let mut managed_path =
                storage_blob_path(&canonical_dir, row.kind, &row.id, &row.file_name);
            if managed_path.parent() != Some(canonical_dir.as_path()) {
                failed_count += 1;
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Failed,
                    Some("Managed path escapes storage directory".to_string()),
                    None,
                );
                continue;
            }

            let symlink_meta = match fs::symlink_metadata(&managed_path) {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let fallback_candidate = (!row.file_path.is_empty())
                        .then(|| {
                            let raw = Path::new(&row.file_path);
                            let parent = raw.parent()?;
                            if parent != canonical_dir.as_path() && parent != dir {
                                return None;
                            }
                            let candidate = canonical_dir.join(raw.file_name()?);
                            (candidate.parent() == Some(canonical_dir.as_path()))
                                .then_some(candidate)
                        })
                        .flatten();
                    let found = match fallback_candidate {
                        Some(fb_path) => match fs::symlink_metadata(&fb_path) {
                            Ok(m) => Some((fb_path, m)),
                            Err(fb_err) if fb_err.kind() == std::io::ErrorKind::NotFound => None,
                            Err(fb_err) => {
                                failed_count += 1;
                                push_entry(
                                    &mut entries,
                                    StorageRepairOutcome::Failed,
                                    Some("Failed to inspect tombstone blob metadata".to_string()),
                                    Some(fb_err.to_string()),
                                );
                                continue;
                            }
                        },
                        None => None,
                    };
                    if let Some((fb_path, m)) = found {
                        managed_path = fb_path;
                        m
                    } else {
                        if !dry_run {
                            if let Err(db_err) =
                                self.clear_tombstone_storage_flags_local(scope, row.kind, &row.id)
                            {
                                failed_count += 1;
                                push_entry(
                                    &mut entries,
                                    StorageRepairOutcome::Failed,
                                    Some("Failed to update tombstone storage flags".to_string()),
                                    Some(db_err.to_string()),
                                );
                                continue;
                            }
                        }
                        skipped_count += 1;
                        push_entry(
                            &mut entries,
                            StorageRepairOutcome::Skipped,
                            Some("Blob already absent on disk; flags marked clean".to_string()),
                            None,
                        );
                        continue;
                    }
                }
                Err(e) => {
                    failed_count += 1;
                    push_entry(
                        &mut entries,
                        StorageRepairOutcome::Failed,
                        Some("Failed to inspect tombstone blob metadata".to_string()),
                        Some(e.to_string()),
                    );
                    continue;
                }
            };

            if symlink_meta.file_type().is_symlink() || !symlink_meta.is_file() {
                failed_count += 1;
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Failed,
                    Some("Target is not a regular file".to_string()),
                    None,
                );
                continue;
            }

            let canonical_path = match fs::canonicalize(&managed_path) {
                Ok(p) => p,
                Err(e) => {
                    failed_count += 1;
                    push_entry(
                        &mut entries,
                        StorageRepairOutcome::Failed,
                        Some("Failed to canonicalize tombstone blob path".to_string()),
                        Some(e.to_string()),
                    );
                    continue;
                }
            };

            if canonical_path.parent() != Some(canonical_dir.as_path()) {
                failed_count += 1;
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Failed,
                    Some("Target path escapes storage directory".to_string()),
                    None,
                );
                continue;
            }

            if protected_paths.contains(&managed_path) || protected_paths.contains(&canonical_path)
            {
                if !dry_run {
                    if let Err(db_err) =
                        self.clear_tombstone_storage_flags_local(scope, row.kind, &row.id)
                    {
                        failed_count += 1;
                        push_entry(
                            &mut entries,
                            StorageRepairOutcome::Failed,
                            Some("Failed to update tombstone storage flags".to_string()),
                            Some(db_err.to_string()),
                        );
                        continue;
                    }
                }
                skipped_count += 1;
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Skipped,
                    Some("Blob is referenced by an active or retained record".to_string()),
                    None,
                );
                continue;
            }

            if dry_run {
                skipped_count += 1;
                bytes_freed = bytes_freed.saturating_add(symlink_meta.len());
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Skipped,
                    Some("Dry run: expired tombstone blob would be deleted".to_string()),
                    None,
                );
                continue;
            }

            let size = symlink_meta.len();
            // Re-verify non-symlink regular file identity immediately before unlinking.
            let pre_remove_meta = match fs::symlink_metadata(&managed_path) {
                Ok(m) => Some(m),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => {
                    failed_count += 1;
                    push_entry(
                        &mut entries,
                        StorageRepairOutcome::Failed,
                        Some("Failed to inspect tombstone blob metadata".to_string()),
                        Some(e.to_string()),
                    );
                    continue;
                }
            };
            let already_gone = match pre_remove_meta {
                None => true,
                Some(m) => {
                    if m.file_type().is_symlink() || !m.is_file() {
                        failed_count += 1;
                        push_entry(
                            &mut entries,
                            StorageRepairOutcome::Failed,
                            Some("Target is not a regular file".to_string()),
                            None,
                        );
                        continue;
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::MetadataExt;
                        if m.dev() != symlink_meta.dev() || m.ino() != symlink_meta.ino() {
                            failed_count += 1;
                            push_entry(
                                &mut entries,
                                StorageRepairOutcome::Failed,
                                Some("Target file changed before deletion".to_string()),
                                None,
                            );
                            continue;
                        }
                    }
                    match fs::remove_file(&managed_path) {
                        Ok(()) => false,
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
                        Err(e) => {
                            failed_count += 1;
                            push_entry(
                                &mut entries,
                                StorageRepairOutcome::Failed,
                                Some("Failed to delete expired tombstone blob".to_string()),
                                Some(e.to_string()),
                            );
                            continue;
                        }
                    }
                }
            };

            if let Err(db_err) = self.clear_tombstone_storage_flags_local(scope, row.kind, &row.id)
            {
                failed_count += 1;
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Failed,
                    Some("Failed to update tombstone storage flags".to_string()),
                    Some(db_err.to_string()),
                );
                continue;
            }

            if already_gone {
                skipped_count += 1;
                push_entry(
                    &mut entries,
                    StorageRepairOutcome::Skipped,
                    Some("Blob already absent on disk; flags marked clean".to_string()),
                    None,
                );
            } else {
                deleted_count += 1;
                bytes_freed = bytes_freed.saturating_add(size);
                push_entry(&mut entries, StorageRepairOutcome::Repaired, None, None);
            }
        }

        Ok(TombstoneGcReport {
            scope,
            retention_days,
            cutoff,
            dry_run,
            deleted_count,
            skipped_count,
            failed_count,
            bytes_freed,
            entries,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{NewCandidateProfile, NewClient, NewJob};
    use std::fs;

    fn seed_fixture(db: &Database) -> (String, String, String, String) {
        let client = db
            .create_client(&NewClient {
                name: "Acme Corp".to_string(),
                website: None,
                contact_name: None,
                contact_email: None,
                contact_phone: None,
                notes: None,
                fee_percentage: None,
            })
            .unwrap();
        let job = db
            .create_job(&NewJob {
                client_id: client.id.clone(),
                title: "Rust Engineer".to_string(),
                department: None,
                location: None,
                employment_type: None,
                salary_min: None,
                salary_max: None,
                currency: None,
                fee_percentage: None,
                save_fee_as_client_default: None,
                status: None,
                description: None,
                pipeline_stages: None,
                save_as_client_default: None,
            })
            .unwrap();
        let candidate = db
            .create_candidate_profile(&NewCandidateProfile {
                first_name: "Ada".to_string(),
                last_name: "Lovelace".to_string(),
                email: Some("ada@example.com".to_string()),
                phone: None,
                linkedin_url: None,
                current_company: None,
                current_title: None,
                location: None,
                highest_education: None,
                educations_json: None,
                total_experience_years: None,
                experiences_json: None,
                additional_links_json: None,
                certifications_json: None,
                languages_json: None,
                source: None,
                tags: None,
                notes: None,
            })
            .unwrap();
        let resume = db
            .add_resume(
                &candidate.id,
                "ada_cv.pdf",
                "/tmp/ada_cv.pdf",
                Some(1024),
                Some("rust"),
            )
            .unwrap();
        let attachment = db
            .add_job_attachment(
                &job.id,
                "jd.docx",
                "/tmp/jd.docx",
                Some(2048),
                Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
            )
            .unwrap();
        (candidate.id, job.id, resume.id, attachment.id)
    }

    #[test]
    fn compute_sha256_matches_known_vectors() {
        assert_eq!(
            compute_bytes_sha256(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            compute_bytes_sha256(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sample.bin");
        let payload = vec![0x42u8; 200_000];
        fs::write(&file, &payload).unwrap();
        assert_eq!(
            compute_file_sha256(&file).unwrap(),
            compute_bytes_sha256(&payload)
        );
    }

    #[test]
    fn list_and_summary_cover_all_locations() {
        let db = Database::open_in_memory().unwrap();
        let (_, _, resume_id, attachment_id) = seed_fixture(&db);

        // Initially both are local-only.
        let items = db.list_storage_items(None, None).unwrap();
        assert_eq!(items.len(), 2);
        let summary = db.get_storage_summary().unwrap();
        assert_eq!(
            summary,
            StorageSummary {
                local_bytes: 3072,
                server_bytes: 0,
                local_only_count: 2,
                server_only_count: 0,
                both_count: 0,
                pending_count: 0,
                total_count: 2,
            }
        );

        let resume_item = items.iter().find(|i| i.id == resume_id).unwrap();
        assert_eq!(resume_item.kind, FileKind::Resume);
        assert_eq!(resume_item.parent_label, "Ada Lovelace");
        assert_eq!(resume_item.mime_type.as_deref(), Some("application/pdf"));

        let att_item = items.iter().find(|i| i.id == attachment_id).unwrap();
        assert_eq!(att_item.kind, FileKind::JobAttachment);
        assert_eq!(att_item.parent_label, "Rust Engineer");

        // Mark resume pending upload, attachment uploaded (Both).
        let hash_a = compute_bytes_sha256(b"resume");
        let hash_b = compute_bytes_sha256(b"jd");
        db.mark_file_pending_upload(FileKind::Resume, &resume_id, &hash_a)
            .unwrap();
        db.mark_file_uploaded(
            FileKind::JobAttachment,
            &attachment_id,
            &hash_b,
            "2026-12-24T10:00:00Z",
        )
        .unwrap();

        let pending_only = db
            .list_storage_items(None, Some(StorageLocation::Pending))
            .unwrap();
        assert_eq!(pending_only.len(), 1);
        assert_eq!(pending_only[0].id, resume_id);

        let both_only = db
            .list_storage_items(Some(FileKind::JobAttachment), Some(StorageLocation::Both))
            .unwrap();
        assert_eq!(both_only.len(), 1);
        assert_eq!(both_only[0].id, attachment_id);

        let summary = db.get_storage_summary().unwrap();
        assert_eq!(summary.local_bytes, 3072);
        assert_eq!(summary.server_bytes, 2048);
        assert_eq!(summary.pending_count, 1);
        assert_eq!(summary.both_count, 1);
        assert_eq!(summary.local_only_count, 0);
        assert_eq!(summary.server_only_count, 0);
        assert_eq!(summary.total_count, 2);

        // Remove local copy of verified attachment -> Server-only.
        db.mark_file_local_removed(FileKind::JobAttachment, &attachment_id)
            .unwrap();
        let summary = db.get_storage_summary().unwrap();
        assert_eq!(summary.local_bytes, 1024);
        assert_eq!(summary.server_bytes, 2048);
        assert_eq!(summary.server_only_count, 1);
        assert_eq!(summary.both_count, 0);

        // Re-materialize local copy -> Both again.
        db.mark_file_local_present(
            FileKind::JobAttachment,
            &attachment_id,
            "/tmp/restored_jd.docx",
            2048,
            &hash_b,
        )
        .unwrap();
        let restored = db
            .list_storage_items(Some(FileKind::JobAttachment), Some(StorageLocation::Both))
            .unwrap();
        assert_eq!(restored.len(), 1);
        assert!(restored[0].has_local);
        assert!(restored[0].has_remote);
    }

    #[test]
    fn last_copy_guards_prevent_data_loss() {
        let db = Database::open_in_memory().unwrap();
        let (_, _, resume_id, attachment_id) = seed_fixture(&db);

        // Cannot remove local copy when no remote copy exists.
        let err = db
            .mark_file_local_removed(FileKind::Resume, &resume_id)
            .unwrap_err();
        assert!(err.to_string().contains("no remote copy"), "{err}");

        // Cannot remove local copy when has_remote=1 but sha256 / remote_verified_at missing.
        {
            let conn = db.write_conn();
            conn.execute(
                "UPDATE candidate_resumes SET has_remote = 1, sha256 = NULL, remote_verified_at = NULL WHERE id = ?1",
                params![&resume_id],
            )
            .unwrap();
        }
        let err = db
            .mark_file_local_removed(FileKind::Resume, &resume_id)
            .unwrap_err();
        assert!(err.to_string().contains("not verified"), "{err}");

        // Verify attachment remotely, remove local copy, then removing remote copy must fail.
        let hash = compute_bytes_sha256(b"jd");
        db.mark_file_uploaded(
            FileKind::JobAttachment,
            &attachment_id,
            &hash,
            "2026-12-24T10:00:00Z",
        )
        .unwrap();
        db.mark_file_local_removed(FileKind::JobAttachment, &attachment_id)
            .unwrap();
        let err = db
            .mark_file_remote_removed(FileKind::JobAttachment, &attachment_id)
            .unwrap_err();
        assert!(err.to_string().contains("no local copy"), "{err}");

        // Restore local copy, then removing remote copy succeeds.
        db.mark_file_local_present(
            FileKind::JobAttachment,
            &attachment_id,
            "/tmp/jd.docx",
            2048,
            &hash,
        )
        .unwrap();
        db.mark_file_remote_removed(FileKind::JobAttachment, &attachment_id)
            .unwrap();
        let item = db
            .list_storage_items(Some(FileKind::JobAttachment), Some(StorageLocation::Local))
            .unwrap();
        assert_eq!(item.len(), 1);
        assert!(!item[0].has_remote);
        assert!(item[0].remote_verified_at.is_none());
    }

    #[test]
    fn sync_seq_reset_only_for_remote_availability_changes() {
        let db = Database::open_in_memory().unwrap();
        let (_, _, resume_id, _) = seed_fixture(&db);
        let hash = compute_bytes_sha256(b"resume");

        let read_seq = |db: &Database, id: &str| -> i64 {
            db.read_conn()
                .query_row(
                    "SELECT sync_seq FROM candidate_resumes WHERE id = ?1",
                    params![id],
                    |r| r.get(0),
                )
                .unwrap()
        };

        // Pretend row is already synced at seq 42.
        db.write_conn()
            .execute(
                "UPDATE candidate_resumes SET sync_seq = 42 WHERE id = ?1",
                params![&resume_id],
            )
            .unwrap();

        // mark_file_pending_upload is device-local -> sync_seq stays 42.
        db.mark_file_pending_upload(FileKind::Resume, &resume_id, &hash)
            .unwrap();
        assert_eq!(read_seq(&db, &resume_id), 42);

        // mark_file_uploaded updates remote availability -> sync_seq resets to 0.
        db.mark_file_uploaded(FileKind::Resume, &resume_id, &hash, "2026-12-26T00:00:00Z")
            .unwrap();
        assert_eq!(read_seq(&db, &resume_id), 0);

        // Bump seq again and verify mark_file_local_removed stays device-local.
        db.write_conn()
            .execute(
                "UPDATE candidate_resumes SET sync_seq = 50 WHERE id = ?1",
                params![&resume_id],
            )
            .unwrap();
        db.mark_file_local_removed(FileKind::Resume, &resume_id)
            .unwrap();
        assert_eq!(read_seq(&db, &resume_id), 50);

        // mark_file_local_present stays device-local.
        db.mark_file_local_present(FileKind::Resume, &resume_id, "/tmp/ada_cv.pdf", 1024, &hash)
            .unwrap();
        assert_eq!(read_seq(&db, &resume_id), 50);

        // mark_file_remote_removed updates remote availability -> sync_seq resets to 0.
        db.mark_file_remote_removed(FileKind::Resume, &resume_id)
            .unwrap();
        assert_eq!(read_seq(&db, &resume_id), 0);

        // Bump seq and verify mark_file_server_stored sets flags & resets sync_seq to 0.
        db.write_conn()
            .execute(
                "UPDATE candidate_resumes SET sync_seq = 77 WHERE id = ?1",
                params![&resume_id],
            )
            .unwrap();
        db.mark_file_server_stored(FileKind::Resume, &resume_id, &hash, "2026-12-26T01:00:00Z")
            .unwrap();
        assert_eq!(read_seq(&db, &resume_id), 0);
        let items = db
            .list_storage_items(Some(FileKind::Resume), Some(StorageLocation::Server))
            .unwrap();
        assert_eq!(items.len(), 1);
        assert!(!items[0].has_local);
        assert!(items[0].has_remote);
        assert!(!items[0].pending_upload);
    }

    #[test]
    fn storage_blob_path_and_resolve_work() {
        let dir = tempfile::tempdir().unwrap();
        let resume_path =
            storage_blob_path(dir.path(), FileKind::Resume, "abc-123", "../Jane Doe.pdf");
        assert_eq!(resume_path, dir.path().join("abc-123_Jane_Doe.pdf"));

        let att_path = storage_blob_path(
            dir.path(),
            FileKind::JobAttachment,
            "def-456",
            "../Backend (v2).docx",
        );
        assert_eq!(att_path, dir.path().join("def-456_Backend (v2).docx"));

        let fallback = dir.path().join("legacy.pdf");
        assert_eq!(
            resolve_stored_blob_path(
                dir.path(),
                FileKind::Resume,
                "abc-123",
                "../Jane Doe.pdf",
                &fallback
            ),
            fallback
        );

        fs::write(&resume_path, b"pdf-bytes").unwrap();
        assert_eq!(
            resolve_stored_blob_path(
                dir.path(),
                FileKind::Resume,
                "abc-123",
                "../Jane Doe.pdf",
                &fallback
            ),
            resume_path
        );
    }

    #[test]
    fn audit_storage_reports_present_missing_mismatches_orphans_and_ignores_dotfiles() {
        let db = Database::open_in_memory().unwrap();
        let (candidate_id, job_id, resume_present_id, att_missing_id) = seed_fixture(&db);

        let resume_dir = tempfile::tempdir().unwrap();
        let att_dir = tempfile::tempdir().unwrap();

        // 1. Present resume (valid size & sha256)
        let present_bytes = b"valid resume bytes";
        let present_sha = compute_bytes_sha256(present_bytes);
        let present_path = storage_blob_path(
            resume_dir.path(),
            FileKind::Resume,
            &resume_present_id,
            "ada_cv.pdf",
        );
        fs::write(&present_path, present_bytes).unwrap();
        db.mark_file_local_present(
            FileKind::Resume,
            &resume_present_id,
            &present_path.to_string_lossy(),
            present_bytes.len() as i64,
            &present_sha,
        )
        .unwrap();

        // 2. Missing job attachment (att_missing_id points to nonexistent /tmp/jd.docx)

        // 3. Size mismatch resume
        let resume_size_bad = db
            .add_resume(
                &candidate_id,
                "size_bad.pdf",
                "/tmp/size_bad.pdf",
                Some(50),
                None,
            )
            .unwrap();
        let size_bad_bytes = b"short";
        let size_bad_path = storage_blob_path(
            resume_dir.path(),
            FileKind::Resume,
            &resume_size_bad.id,
            "size_bad.pdf",
        );
        fs::write(&size_bad_path, size_bad_bytes).unwrap();
        db.write_conn()
            .execute(
                "UPDATE candidate_resumes SET file_path = ?1, file_size = 50, sha256 = ?2 WHERE id = ?3",
                params![
                    size_bad_path.to_string_lossy().as_ref(),
                    compute_bytes_sha256(size_bad_bytes),
                    &resume_size_bad.id
                ],
            )
            .unwrap();

        // 4. SHA-256 mismatch job attachment (matching size, wrong hash)
        let att_sha_bad = db
            .add_job_attachment(&job_id, "sha_bad.pdf", "/tmp/sha_bad.pdf", Some(10), None)
            .unwrap();
        let sha_bad_bytes = b"0123456789";
        let wrong_sha = compute_bytes_sha256(b"abcdefghij");
        let sha_bad_path = storage_blob_path(
            att_dir.path(),
            FileKind::JobAttachment,
            &att_sha_bad.id,
            "sha_bad.pdf",
        );
        fs::write(&sha_bad_path, sha_bad_bytes).unwrap();
        db.mark_file_local_present(
            FileKind::JobAttachment,
            &att_sha_bad.id,
            &sha_bad_path.to_string_lossy(),
            sha_bad_bytes.len() as i64,
            &wrong_sha,
        )
        .unwrap();

        // 5. Orphaned regular files + dotfiles & subdirectories to ignore
        fs::write(resume_dir.path().join("orphan_cv.pdf"), b"orphan").unwrap();
        fs::write(att_dir.path().join("orphan_jd.pdf"), b"orphan2").unwrap();
        fs::write(resume_dir.path().join(".upload-123.tmp"), b"tmp").unwrap();
        fs::write(att_dir.path().join(".download-456.tmp"), b"tmp").unwrap();
        fs::create_dir(resume_dir.path().join("subdir")).unwrap();
        fs::write(
            resume_dir.path().join("subdir").join("nested.pdf"),
            b"nested",
        )
        .unwrap();

        let report = db
            .audit_storage(StorageAuditScope::Local, resume_dir.path(), att_dir.path())
            .unwrap();

        assert_eq!(report.scope, StorageAuditScope::Local);
        assert_eq!(report.present_count, 1);
        assert_eq!(report.missing_count, 1);
        assert_eq!(report.mismatch_count, 2);
        assert_eq!(report.orphaned_count, 2);
        assert_eq!(report.entries.len(), 3);

        let missing = report
            .entries
            .iter()
            .find(|e| e.id == att_missing_id)
            .unwrap();
        assert_eq!(missing.status, StorageAuditStatus::Missing);
        assert_eq!(missing.actual_size, None);

        let size_bad = report
            .entries
            .iter()
            .find(|e| e.id == resume_size_bad.id)
            .unwrap();
        assert_eq!(size_bad.status, StorageAuditStatus::SizeMismatch);
        assert_eq!(size_bad.expected_size, 50);
        assert_eq!(size_bad.actual_size, Some(5));
        assert_eq!(size_bad.actual_sha256, None);

        let sha_bad = report
            .entries
            .iter()
            .find(|e| e.id == att_sha_bad.id)
            .unwrap();
        assert_eq!(sha_bad.status, StorageAuditStatus::Sha256Mismatch);
        assert_eq!(sha_bad.expected_size, 10);
        assert_eq!(sha_bad.actual_size, Some(10));
        assert_eq!(
            sha_bad.actual_sha256.as_deref(),
            Some(compute_bytes_sha256(sha_bad_bytes).as_str())
        );

        let orphan_names: Vec<&str> = report
            .orphaned_files
            .iter()
            .map(|o| o.file_name.as_str())
            .collect();
        assert_eq!(orphan_names, vec!["orphan_jd.pdf", "orphan_cv.pdf"]);
    }

    #[test]
    fn get_storage_item_and_soft_deleted_parent_fallback() {
        let db = Database::open_in_memory().unwrap();
        let (candidate_id, job_id, resume_id, attachment_id) = seed_fixture(&db);

        let resume = db
            .get_storage_item(FileKind::Resume, &resume_id)
            .unwrap()
            .unwrap();
        assert_eq!(resume.parent_label, "Ada Lovelace");

        let attachment = db
            .get_storage_item(FileKind::JobAttachment, &attachment_id)
            .unwrap()
            .unwrap();
        assert_eq!(attachment.parent_label, "Rust Engineer");

        assert!(db
            .get_storage_item(FileKind::Resume, "nonexistent")
            .unwrap()
            .is_none());

        // Soft-delete parents -> parent_label falls back to parent_id in get/list/audit.
        {
            let conn = db.write_conn();
            conn.execute(
                "UPDATE candidate_profiles SET deleted_at = '2026-12-26T00:00:00Z' WHERE id = ?1",
                params![&candidate_id],
            )
            .unwrap();
            conn.execute(
                "UPDATE jobs SET deleted_at = '2026-12-26T00:00:00Z' WHERE id = ?1",
                params![&job_id],
            )
            .unwrap();
        }
        assert_eq!(
            db.get_storage_item(FileKind::Resume, &resume_id)
                .unwrap()
                .unwrap()
                .parent_label,
            candidate_id
        );
        assert_eq!(
            db.get_storage_item(FileKind::JobAttachment, &attachment_id)
                .unwrap()
                .unwrap()
                .parent_label,
            job_id
        );

        let list = db.list_storage_items(None, None).unwrap();
        assert_eq!(
            list.iter()
                .find(|i| i.id == resume_id)
                .unwrap()
                .parent_label,
            candidate_id
        );
        assert_eq!(
            list.iter()
                .find(|i| i.id == attachment_id)
                .unwrap()
                .parent_label,
            job_id
        );

        let resume_dir = tempfile::tempdir().unwrap();
        let att_dir = tempfile::tempdir().unwrap();
        let report = db
            .audit_storage(StorageAuditScope::Local, resume_dir.path(), att_dir.path())
            .unwrap();
        assert_eq!(
            report
                .entries
                .iter()
                .find(|e| e.id == resume_id)
                .unwrap()
                .parent_label,
            candidate_id
        );
        assert_eq!(
            report
                .entries
                .iter()
                .find(|e| e.id == attachment_id)
                .unwrap()
                .parent_label,
            job_id
        );

        // Soft-deleted file itself returns None.
        db.write_conn()
            .execute(
                "UPDATE candidate_resumes SET deleted_at = '2026-12-26T00:00:00Z' WHERE id = ?1",
                params![&resume_id],
            )
            .unwrap();
        assert!(db
            .get_storage_item(FileKind::Resume, &resume_id)
            .unwrap()
            .is_none());
    }

    #[test]
    fn device_local_mutations_use_rfc3339_timestamp() {
        let db = Database::open_in_memory().unwrap();
        let (_, _, resume_id, _) = seed_fixture(&db);
        let hash = compute_bytes_sha256(b"resume");

        let read_updated_at = |db: &Database, id: &str| -> String {
            db.read_conn()
                .query_row(
                    "SELECT updated_at FROM candidate_resumes WHERE id = ?1",
                    params![id],
                    |r| r.get(0),
                )
                .unwrap()
        };

        let assert_rfc3339 = |ts: &str| {
            assert!(
                ts.contains('T') && ts.ends_with('Z'),
                "expected now_sync_timestamp() RFC3339 format, got '{ts}'"
            );
        };

        db.mark_file_pending_upload(FileKind::Resume, &resume_id, &hash)
            .unwrap();
        assert_rfc3339(&read_updated_at(&db, &resume_id));

        db.mark_file_uploaded(FileKind::Resume, &resume_id, &hash, "2026-12-26T00:00:00Z")
            .unwrap();
        db.write_conn()
            .execute(
                "UPDATE candidate_resumes SET updated_at = '2020-01-01 00:00:00' WHERE id = ?1",
                params![&resume_id],
            )
            .unwrap();
        db.mark_file_local_removed(FileKind::Resume, &resume_id)
            .unwrap();
        assert_rfc3339(&read_updated_at(&db, &resume_id));

        db.write_conn()
            .execute(
                "UPDATE candidate_resumes SET updated_at = '2020-01-01 00:00:00' WHERE id = ?1",
                params![&resume_id],
            )
            .unwrap();
        db.mark_file_local_present(FileKind::Resume, &resume_id, "/tmp/ada_cv.pdf", 1024, &hash)
            .unwrap();
        assert_rfc3339(&read_updated_at(&db, &resume_id));
    }

    #[cfg(unix)]
    #[test]
    fn audit_storage_orphan_scan_handles_symlinks_consistently() {
        use std::os::unix::fs::symlink;

        let db = Database::open_in_memory().unwrap();
        let external_dir = tempfile::tempdir().unwrap();
        let resume_dir = tempfile::tempdir().unwrap();
        let att_dir = tempfile::tempdir().unwrap();

        let target_file = external_dir.path().join("linked.pdf");
        fs::write(&target_file, b"symlinked bytes").unwrap();
        let target_sub = external_dir.path().join("sub");
        fs::create_dir(&target_sub).unwrap();

        symlink(&target_file, resume_dir.path().join("orphan_link.pdf")).unwrap();
        symlink(&target_sub, resume_dir.path().join("dir_link")).unwrap();
        symlink(
            external_dir.path().join("missing.pdf"),
            resume_dir.path().join("broken_link.pdf"),
        )
        .unwrap();

        let report = db
            .audit_storage(StorageAuditScope::Local, resume_dir.path(), att_dir.path())
            .unwrap();

        assert_eq!(report.orphaned_count, 0);
        assert!(report.orphaned_files.is_empty());
    }

    #[test]
    fn delete_orphaned_storage_files_respects_dry_run_and_removes_unreferenced() {
        let db = Database::open_in_memory().unwrap();
        let resume_dir = tempfile::tempdir().unwrap();
        let att_dir = tempfile::tempdir().unwrap();

        let orphan_resume = resume_dir.path().join("orphan_cv.pdf");
        let orphan_att = att_dir.path().join("orphan_jd.docx");
        fs::write(&orphan_resume, b"orphan resume").unwrap();
        fs::write(&orphan_att, b"orphan jd").unwrap();

        let targets = vec![
            OrphanFileTarget {
                kind: FileKind::Resume,
                file_name: "orphan_cv.pdf".to_string(),
            },
            OrphanFileTarget {
                kind: FileKind::JobAttachment,
                file_name: "orphan_jd.docx".to_string(),
            },
            OrphanFileTarget {
                kind: FileKind::Resume,
                file_name: "already_gone.pdf".to_string(),
            },
        ];

        let dry_report = db
            .delete_orphaned_storage_files(
                StorageAuditScope::Local,
                resume_dir.path(),
                att_dir.path(),
                &targets,
                true,
            )
            .unwrap();
        assert_eq!(dry_report.scope, StorageAuditScope::Local);
        assert_eq!(dry_report.deleted_count, 0);
        assert_eq!(dry_report.skipped_count, 3);
        assert_eq!(dry_report.failed_count, 0);
        assert!(orphan_resume.exists());
        assert!(orphan_att.exists());
        assert!(dry_report
            .entries
            .iter()
            .all(|e| e.outcome == StorageRepairOutcome::Skipped));
        assert!(dry_report.entries[0]
            .reason
            .as_deref()
            .unwrap()
            .contains("Dry run"));

        let real_report = db
            .delete_orphaned_storage_files(
                StorageAuditScope::Local,
                resume_dir.path(),
                att_dir.path(),
                &targets,
                false,
            )
            .unwrap();
        assert_eq!(real_report.deleted_count, 2);
        assert_eq!(real_report.skipped_count, 1);
        assert_eq!(real_report.failed_count, 0);
        assert!(!orphan_resume.exists());
        assert!(!orphan_att.exists());
        assert_eq!(
            real_report.entries[0].outcome,
            StorageRepairOutcome::Repaired
        );
        assert_eq!(
            real_report.entries[1].outcome,
            StorageRepairOutcome::Repaired
        );
        assert_eq!(
            real_report.entries[2].outcome,
            StorageRepairOutcome::Skipped
        );
    }

    #[test]
    fn delete_orphaned_storage_files_refuses_active_db_references() {
        let db = Database::open_in_memory().unwrap();
        let (_, _, resume_id, att_id) = seed_fixture(&db);
        let resume_dir = tempfile::tempdir().unwrap();
        let att_dir = tempfile::tempdir().unwrap();

        let resume_bytes = b"active resume";
        let resume_sha = compute_bytes_sha256(resume_bytes);
        let resume_path = storage_blob_path(
            resume_dir.path(),
            FileKind::Resume,
            &resume_id,
            "ada_cv.pdf",
        );
        fs::write(&resume_path, resume_bytes).unwrap();
        db.mark_file_local_present(
            FileKind::Resume,
            &resume_id,
            &resume_path.to_string_lossy(),
            resume_bytes.len() as i64,
            &resume_sha,
        )
        .unwrap();

        // Also verify an active record whose has_local/has_remote flag is 0 for the audited scope
        // is still protected from deletion.
        let att_bytes = b"active jd with has_local=0";
        let att_path =
            storage_blob_path(att_dir.path(), FileKind::JobAttachment, &att_id, "jd.docx");
        fs::write(&att_path, att_bytes).unwrap();
        db.write_conn()
            .execute(
                "UPDATE job_attachments SET file_path = ?1, has_local = 0, has_remote = 1 WHERE id = ?2",
                params![att_path.to_string_lossy().as_ref(), &att_id],
            )
            .unwrap();

        let targets = vec![
            OrphanFileTarget {
                kind: FileKind::Resume,
                file_name: resume_path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            },
            OrphanFileTarget {
                kind: FileKind::JobAttachment,
                file_name: att_path.file_name().unwrap().to_string_lossy().into_owned(),
            },
        ];

        let report = db
            .delete_orphaned_storage_files(
                StorageAuditScope::Local,
                resume_dir.path(),
                att_dir.path(),
                &targets,
                false,
            )
            .unwrap();

        assert_eq!(report.deleted_count, 0);
        assert_eq!(report.skipped_count, 2);
        assert_eq!(report.failed_count, 0);
        assert!(resume_path.exists());
        assert!(att_path.exists());
        assert!(report
            .entries
            .iter()
            .all(|e| e.reason.as_deref().unwrap().contains("referenced")));
    }

    #[test]
    fn delete_orphaned_storage_files_rejects_dotfiles_traversal_and_subdirs() {
        let db = Database::open_in_memory().unwrap();
        let resume_dir = tempfile::tempdir().unwrap();
        let att_dir = tempfile::tempdir().unwrap();
        let outside_dir = tempfile::tempdir().unwrap();

        fs::write(resume_dir.path().join(".hidden.tmp"), b"hidden").unwrap();
        fs::create_dir(resume_dir.path().join("subdir")).unwrap();
        fs::write(
            resume_dir.path().join("subdir").join("nested.pdf"),
            b"nested",
        )
        .unwrap();
        fs::write(outside_dir.path().join("secret.pdf"), b"secret").unwrap();

        let targets = vec![
            OrphanFileTarget {
                kind: FileKind::Resume,
                file_name: "".to_string(),
            },
            OrphanFileTarget {
                kind: FileKind::Resume,
                file_name: ".hidden.tmp".to_string(),
            },
            OrphanFileTarget {
                kind: FileKind::Resume,
                file_name: "../secret.pdf".to_string(),
            },
            OrphanFileTarget {
                kind: FileKind::Resume,
                file_name: "subdir/nested.pdf".to_string(),
            },
            OrphanFileTarget {
                kind: FileKind::Resume,
                file_name: "subdir\\nested.pdf".to_string(),
            },
            OrphanFileTarget {
                kind: FileKind::Resume,
                file_name: "bad\0name.pdf".to_string(),
            },
            OrphanFileTarget {
                kind: FileKind::Resume,
                file_name: "foo..bar.pdf".to_string(),
            },
            OrphanFileTarget {
                kind: FileKind::Resume,
                file_name: "subdir".to_string(),
            },
        ];

        let report = db
            .delete_orphaned_storage_files(
                StorageAuditScope::Server,
                resume_dir.path(),
                att_dir.path(),
                &targets,
                false,
            )
            .unwrap();

        assert_eq!(report.deleted_count, 0);
        assert_eq!(report.skipped_count, 0);
        assert_eq!(report.failed_count, targets.len());
        assert!(report
            .entries
            .iter()
            .all(|e| e.outcome == StorageRepairOutcome::Failed));
        assert!(resume_dir.path().join(".hidden.tmp").exists());
        assert!(resume_dir.path().join("subdir").join("nested.pdf").exists());
        assert!(outside_dir.path().join("secret.pdf").exists());
    }

    #[cfg(unix)]
    #[test]
    fn delete_orphaned_storage_files_rejects_escaping_and_active_symlinks() {
        use std::os::unix::fs::symlink;

        let db = Database::open_in_memory().unwrap();
        let (_, _, resume_id, _) = seed_fixture(&db);
        let resume_dir = tempfile::tempdir().unwrap();
        let att_dir = tempfile::tempdir().unwrap();
        let external_dir = tempfile::tempdir().unwrap();

        let external_file = external_dir.path().join("external.pdf");
        fs::write(&external_file, b"external").unwrap();
        symlink(&external_file, resume_dir.path().join("escape_link.pdf")).unwrap();

        let active_bytes = b"active";
        let active_sha = compute_bytes_sha256(active_bytes);
        let active_path = storage_blob_path(
            resume_dir.path(),
            FileKind::Resume,
            &resume_id,
            "ada_cv.pdf",
        );
        fs::write(&active_path, active_bytes).unwrap();
        db.mark_file_local_present(
            FileKind::Resume,
            &resume_id,
            &active_path.to_string_lossy(),
            active_bytes.len() as i64,
            &active_sha,
        )
        .unwrap();
        symlink(&active_path, resume_dir.path().join("active_alias.pdf")).unwrap();

        let targets = vec![
            OrphanFileTarget {
                kind: FileKind::Resume,
                file_name: "escape_link.pdf".to_string(),
            },
            OrphanFileTarget {
                kind: FileKind::Resume,
                file_name: "active_alias.pdf".to_string(),
            },
        ];

        let report = db
            .delete_orphaned_storage_files(
                StorageAuditScope::Local,
                resume_dir.path(),
                att_dir.path(),
                &targets,
                false,
            )
            .unwrap();

        assert_eq!(report.deleted_count, 0);
        assert_eq!(report.failed_count, 1);
        assert_eq!(report.skipped_count, 1);
        assert_eq!(report.entries[0].outcome, StorageRepairOutcome::Failed);
        assert!(report.entries[0]
            .reason
            .as_deref()
            .unwrap()
            .contains("escapes"));
        assert_eq!(report.entries[1].outcome, StorageRepairOutcome::Skipped);
        assert!(report.entries[1]
            .reason
            .as_deref()
            .unwrap()
            .contains("referenced"));
        assert!(external_file.exists());
        assert!(resume_dir
            .path()
            .join("escape_link.pdf")
            .symlink_metadata()
            .is_ok());
        assert!(active_path.exists());
        assert!(resume_dir
            .path()
            .join("active_alias.pdf")
            .symlink_metadata()
            .is_ok());
    }

    #[test]
    fn audit_storage_protects_other_scope_active_and_retained_tombstones() {
        let db = Database::open_in_memory().unwrap();
        let (_, _, resume_id, att_id) = seed_fixture(&db);
        let resume_dir = tempfile::tempdir().unwrap();
        let att_dir = tempfile::tempdir().unwrap();

        // Active resume with has_remote = 0 (only local) must NOT show as orphan on Server audit.
        let resume_path = storage_blob_path(
            resume_dir.path(),
            FileKind::Resume,
            &resume_id,
            "ada_cv.pdf",
        );
        fs::write(&resume_path, b"local only resume").unwrap();
        db.write_conn()
            .execute(
                "UPDATE candidate_resumes SET file_path = ?1, has_local = 1, has_remote = 0 WHERE id = ?2",
                params![resume_path.to_string_lossy().as_ref(), &resume_id],
            )
            .unwrap();

        // Recently soft-deleted attachment (within 30-day retention) must NOT show as orphan.
        let att_path =
            storage_blob_path(att_dir.path(), FileKind::JobAttachment, &att_id, "jd.docx");
        fs::write(&att_path, b"retained tombstone").unwrap();
        let recent_ts = tombstone_retention_cutoff(5);
        db.write_conn()
            .execute(
                "UPDATE job_attachments SET file_path = ?1, deleted_at = ?2, has_local = 1, has_remote = 1 WHERE id = ?3",
                params![att_path.to_string_lossy().as_ref(), &recent_ts, &att_id],
            )
            .unwrap();

        let report = db
            .audit_storage(StorageAuditScope::Server, resume_dir.path(), att_dir.path())
            .unwrap();
        assert_eq!(report.orphaned_count, 0, "{:?}", report.orphaned_files);
    }

    #[test]
    fn gc_expired_tombstone_blobs_respects_retention_dry_run_and_sync_metadata() {
        let db = Database::open_in_memory().unwrap();
        let (candidate_id, job_id, expired_resume_id, retained_att_id) = seed_fixture(&db);
        let resume_dir = tempfile::tempdir().unwrap();
        let att_dir = tempfile::tempdir().unwrap();

        let expired_ts = tombstone_retention_cutoff(35);
        let retained_ts = tombstone_retention_cutoff(10);
        let fixed_updated_at = "2025-01-02T03:04:05.000000Z";

        // 1. Expired resume with blob on disk (should be GC'd).
        let expired_path = storage_blob_path(
            resume_dir.path(),
            FileKind::Resume,
            &expired_resume_id,
            "ada_cv.pdf",
        );
        fs::write(&expired_path, b"expired resume bytes").unwrap();
        db.write_conn()
            .execute(
                "UPDATE candidate_resumes SET file_path = ?1, deleted_at = ?2, has_local = 1, has_remote = 1, pending_upload = 1, updated_at = ?3, sync_seq = 77 WHERE id = ?4",
                params![expired_path.to_string_lossy().as_ref(), &expired_ts, fixed_updated_at, &expired_resume_id],
            )
            .unwrap();

        // 2. Expired resume whose blob is already missing (NotFound -> treated as cleaned).
        let missing_resume = db
            .add_resume(&candidate_id, "gone.pdf", "/tmp/gone.pdf", Some(12), None)
            .unwrap();
        db.write_conn()
            .execute(
                "UPDATE candidate_resumes SET deleted_at = ?1, has_local = 1, has_remote = 0, updated_at = ?2, sync_seq = 88 WHERE id = ?3",
                params![&expired_ts, fixed_updated_at, &missing_resume.id],
            )
            .unwrap();

        // 3. Retained attachment (only 10 days old) must NOT be deleted.
        let retained_path = storage_blob_path(
            att_dir.path(),
            FileKind::JobAttachment,
            &retained_att_id,
            "jd.docx",
        );
        fs::write(&retained_path, b"retained jd").unwrap();
        db.write_conn()
            .execute(
                "UPDATE job_attachments SET file_path = ?1, deleted_at = ?2, has_local = 1, has_remote = 1 WHERE id = ?3",
                params![retained_path.to_string_lossy().as_ref(), &retained_ts, &retained_att_id],
            )
            .unwrap();

        // 4. Active attachment sharing same job (sanity).
        let _active_att = db
            .add_job_attachment(&job_id, "active.pdf", "/tmp/active.pdf", Some(10), None)
            .unwrap();

        // Dry run deletes nothing and leaves DB flags untouched.
        let dry = db
            .gc_expired_tombstone_blobs(
                StorageAuditScope::Local,
                resume_dir.path(),
                att_dir.path(),
                TOMBSTONE_BLOB_RETENTION_DAYS,
                true,
            )
            .unwrap();
        assert_eq!(dry.deleted_count, 0);
        assert_eq!(dry.skipped_count, 2);
        assert_eq!(dry.failed_count, 0);
        assert_eq!(dry.bytes_freed, 20);
        assert!(expired_path.exists());
        assert!(retained_path.exists());

        // Real GC deletes expired blob, marks NotFound clean, skips retained, does NOT touch updated_at/sync_seq.
        let real = db
            .gc_expired_tombstone_blobs(
                StorageAuditScope::Local,
                resume_dir.path(),
                att_dir.path(),
                TOMBSTONE_BLOB_RETENTION_DAYS,
                false,
            )
            .unwrap();
        assert_eq!(real.deleted_count, 1);
        assert_eq!(real.skipped_count, 1);
        assert_eq!(real.failed_count, 0);
        assert_eq!(real.bytes_freed, 20);
        assert!(!expired_path.exists());
        assert!(retained_path.exists());

        let (has_local, pending_upload, updated_at, sync_seq): (i64, i64, String, i64) = db
            .read_conn()
            .query_row(
                "SELECT has_local, pending_upload, updated_at, sync_seq FROM candidate_resumes WHERE id = ?1",
                params![&expired_resume_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(has_local, 0);
        assert_eq!(pending_upload, 0);
        assert_eq!(updated_at, fixed_updated_at);
        assert_eq!(sync_seq, 77);

        let (gone_has_local, gone_updated_at, gone_sync_seq): (i64, String, i64) = db
            .read_conn()
            .query_row(
                "SELECT has_local, updated_at, sync_seq FROM candidate_resumes WHERE id = ?1",
                params![&missing_resume.id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(gone_has_local, 0);
        assert_eq!(gone_updated_at, fixed_updated_at);
        assert_eq!(gone_sync_seq, 88);
    }

    #[test]
    fn mark_file_uploaded_with_size_updates_file_size() {
        let db = Database::open_in_memory().unwrap();
        let (_, _, resume_id, _) = seed_fixture(&db);
        let hash = compute_bytes_sha256(b"new-content");
        db.mark_file_uploaded_with_size(
            FileKind::Resume,
            &resume_id,
            &hash,
            "2026-12-26T00:00:00Z",
            4321,
        )
        .unwrap();
        let item = db
            .get_storage_item(FileKind::Resume, &resume_id)
            .unwrap()
            .unwrap();
        assert_eq!(item.file_size, 4321);
        assert_eq!(item.sha256.as_deref(), Some(hash.as_str()));
        assert!(item.has_remote);
    }

    #[test]
    fn normalize_sha256_rejects_non_hex() {
        assert!(normalize_sha256("").is_err());
        assert!(normalize_sha256("not-a-sha256").is_err());
        assert!(normalize_sha256(&"g".repeat(64)).is_err());
        assert!(normalize_sha256(&"a".repeat(63)).is_err());
        let valid = "A".repeat(64);
        assert_eq!(normalize_sha256(&valid).unwrap(), "a".repeat(64));

        // Last-copy safety guard rejects non-hex sha256 strings in DB.
        let db = Database::open_in_memory().unwrap();
        let (_, _, resume_id, _) = seed_fixture(&db);
        db.write_conn()
            .execute(
                "UPDATE candidate_resumes SET has_remote = 1, sha256 = 'garbage', remote_verified_at = '2026-01-01T00:00:00Z' WHERE id = ?1",
                params![&resume_id],
            )
            .unwrap();
        assert!(db
            .mark_file_local_removed(FileKind::Resume, &resume_id)
            .is_err());
    }

    #[test]
    fn audit_storage_marks_external_file_path_as_missing() {
        let db = Database::open_in_memory().unwrap();
        let resume_dir = tempfile::tempdir().unwrap();
        let att_dir = tempfile::tempdir().unwrap();
        let external_dir = tempfile::tempdir().unwrap();

        let (cand_id, _, _, _) = seed_fixture(&db);
        let ext_path = external_dir.path().join("secret.pdf");
        fs::write(&ext_path, b"external secret bytes").unwrap();
        let ext_sha = compute_bytes_sha256(b"external secret bytes");

        let ext_resume = db
            .add_resume(
                &cand_id,
                "secret.pdf",
                &ext_path.to_string_lossy(),
                Some(21),
                None,
            )
            .unwrap();
        db.mark_file_local_present(
            FileKind::Resume,
            &ext_resume.id,
            &ext_path.to_string_lossy(),
            21,
            &ext_sha,
        )
        .unwrap();

        let report = db
            .audit_storage(StorageAuditScope::Local, resume_dir.path(), att_dir.path())
            .unwrap();
        let entry = report
            .entries
            .iter()
            .find(|e| e.id == ext_resume.id)
            .unwrap();
        assert_eq!(entry.status, StorageAuditStatus::Missing);
        assert_eq!(entry.actual_size, None);
        assert_eq!(entry.actual_sha256, None);
    }

    #[test]
    fn gc_expired_tombstone_deletes_uuid_prefixed_blob_in_managed_dir() {
        let db = Database::open_in_memory().unwrap();
        let resume_dir = tempfile::tempdir().unwrap();
        let att_dir = tempfile::tempdir().unwrap();

        let (cand_id, _, _, _) = seed_fixture(&db);
        let uuid_name = format!("{}_uploaded.pdf", uuid::Uuid::new_v4());
        let blob_path = resume_dir.path().join(&uuid_name);
        fs::write(&blob_path, b"0123456789").unwrap();

        let expired_resume = db
            .add_resume(
                &cand_id,
                "uploaded.pdf",
                &blob_path.to_string_lossy(),
                Some(10),
                None,
            )
            .unwrap();
        let expired_at = "2020-01-01T00:00:00Z";
        db.write_conn()
            .execute(
                "UPDATE candidate_resumes SET has_local = 1, has_remote = 0, pending_upload = 0, deleted_at = ?1 WHERE id = ?2",
                params![expired_at, &expired_resume.id],
            )
            .unwrap();

        let report = db
            .gc_expired_tombstone_blobs(
                StorageAuditScope::Local,
                resume_dir.path(),
                att_dir.path(),
                TOMBSTONE_BLOB_RETENTION_DAYS,
                false,
            )
            .unwrap();
        assert_eq!(report.deleted_count, 1);
        assert_eq!(report.failed_count, 0);
        assert_eq!(report.bytes_freed, 10);
        assert!(!blob_path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn gc_expired_tombstone_ignores_external_and_symlink_fallback() {
        use std::os::unix::fs::symlink;

        let db = Database::open_in_memory().unwrap();
        let resume_dir = tempfile::tempdir().unwrap();
        let att_dir = tempfile::tempdir().unwrap();
        let external_dir = tempfile::tempdir().unwrap();

        let (cand_id, _, _, _) = seed_fixture(&db);
        let expired_at = "2020-01-01T00:00:00Z";

        // External file must never be deleted.
        let ext_path = external_dir.path().join("ext.pdf");
        fs::write(&ext_path, b"keep me").unwrap();
        let ext_resume = db
            .add_resume(
                &cand_id,
                "ext.pdf",
                &ext_path.to_string_lossy(),
                Some(7),
                None,
            )
            .unwrap();
        db.write_conn()
            .execute(
                "UPDATE candidate_resumes SET has_local = 1, has_remote = 0, pending_upload = 0, deleted_at = ?1 WHERE id = ?2",
                params![expired_at, &ext_resume.id],
            )
            .unwrap();

        // Symlink inside managed dir pointing to another file inside managed dir must be rejected.
        let target_path = resume_dir.path().join("target.pdf");
        fs::write(&target_path, b"victim").unwrap();
        let link_path = resume_dir
            .path()
            .join(format!("{}_link.pdf", uuid::Uuid::new_v4()));
        symlink(&target_path, &link_path).unwrap();
        let link_resume = db
            .add_resume(
                &cand_id,
                "link.pdf",
                &link_path.to_string_lossy(),
                Some(6),
                None,
            )
            .unwrap();
        db.write_conn()
            .execute(
                "UPDATE candidate_resumes SET has_local = 1, has_remote = 0, pending_upload = 0, deleted_at = ?1 WHERE id = ?2",
                params![expired_at, &link_resume.id],
            )
            .unwrap();

        let report = db
            .gc_expired_tombstone_blobs(
                StorageAuditScope::Local,
                resume_dir.path(),
                att_dir.path(),
                TOMBSTONE_BLOB_RETENTION_DAYS,
                false,
            )
            .unwrap();
        assert_eq!(report.deleted_count, 0);
        assert_eq!(report.skipped_count, 1);
        assert_eq!(report.failed_count, 1);
        assert!(ext_path.exists());
        assert!(target_path.exists());
        assert!(link_path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn audit_storage_rejects_symlinked_managed_blob_and_ignores_orphan_symlink() {
        use std::os::unix::fs::symlink;

        let db = Database::open_in_memory().unwrap();
        let (_, _, resume_id, _) = seed_fixture(&db);
        let resume_dir = tempfile::tempdir().unwrap();
        let att_dir = tempfile::tempdir().unwrap();
        let external_dir = tempfile::tempdir().unwrap();

        let real_bytes = b"real cv data";
        let real_sha = compute_bytes_sha256(real_bytes);
        let target_in_dir = resume_dir.path().join("other_file.pdf");
        fs::write(&target_in_dir, real_bytes).unwrap();

        // Replace managed blob path with a symlink to another file inside resume_dir.
        let managed_path = storage_blob_path(
            resume_dir.path(),
            FileKind::Resume,
            &resume_id,
            "ada_cv.pdf",
        );
        symlink(&target_in_dir, &managed_path).unwrap();
        db.mark_file_local_present(
            FileKind::Resume,
            &resume_id,
            &managed_path.to_string_lossy(),
            real_bytes.len() as i64,
            &real_sha,
        )
        .unwrap();

        // Also place a symlink pointing outside resume_dir; audit must ignore it as an orphan.
        let outside_file = external_dir.path().join("outside.pdf");
        fs::write(&outside_file, b"outside secret").unwrap();
        let orphan_link = resume_dir.path().join("orphan_link.pdf");
        symlink(&outside_file, &orphan_link).unwrap();

        let report = db
            .audit_storage(StorageAuditScope::Local, resume_dir.path(), att_dir.path())
            .unwrap();

        assert_eq!(report.present_count, 0);
        assert_eq!(report.missing_count, 2);
        let resume_entry = report
            .entries
            .iter()
            .find(|e| e.id == resume_id)
            .expect("resume entry should be present in audit report");
        assert_eq!(resume_entry.status, StorageAuditStatus::Missing);
        assert!(
            !report
                .orphaned_files
                .iter()
                .any(|f| f.file_name == "orphan_link.pdf"),
            "symlinks must not be listed as orphaned regular files"
        );
        assert!(
            !report
                .orphaned_files
                .iter()
                .any(|f| f.file_name == "other_file.pdf"),
            "symlink target referenced via canonicalized known_paths must not be reported as orphan"
        );
    }

    #[cfg(unix)]
    #[test]
    fn delete_orphaned_storage_files_rejects_unreferenced_symlink_inside_dir() {
        use std::os::unix::fs::symlink;

        let db = Database::open_in_memory().unwrap();
        let resume_dir = tempfile::tempdir().unwrap();
        let att_dir = tempfile::tempdir().unwrap();

        let target = resume_dir.path().join("unreferenced.pdf");
        fs::write(&target, b"unreferenced").unwrap();
        let link = resume_dir.path().join("unreferenced_alias.pdf");
        symlink(&target, &link).unwrap();

        let report = db
            .delete_orphaned_storage_files(
                StorageAuditScope::Local,
                resume_dir.path(),
                att_dir.path(),
                &[OrphanFileTarget {
                    kind: FileKind::Resume,
                    file_name: "unreferenced_alias.pdf".to_string(),
                }],
                false,
            )
            .unwrap();

        assert_eq!(report.deleted_count, 0);
        assert_eq!(report.skipped_count, 0);
        assert_eq!(report.failed_count, 1);
        assert_eq!(report.entries[0].outcome, StorageRepairOutcome::Failed);
        assert!(report.entries[0]
            .reason
            .as_deref()
            .unwrap()
            .contains("not a regular file"));
        assert!(link.symlink_metadata().is_ok());
        assert!(target.exists());
    }

    #[test]
    fn validate_file_id_accepts_valid_and_rejects_invalid() {
        assert_eq!(validate_file_id("res-1").unwrap(), "res-1");
        assert_eq!(validate_file_id("  abc_123.4  ").unwrap(), "abc_123.4");
        assert!(validate_file_id("").is_err());
        assert!(validate_file_id("   ").is_err());
        assert!(validate_file_id("../secret").is_err());
        assert!(validate_file_id("a..b").is_err());
        assert!(validate_file_id("a/b").is_err());
        assert!(validate_file_id("a\\b").is_err());
        assert!(validate_file_id("a\0b").is_err());
        assert!(validate_file_id("a\nb").is_err());
        assert!(validate_file_id("a\rb").is_err());
        assert!(validate_file_id("a\tb").is_err());
    }
}
