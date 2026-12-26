use std::collections::HashSet;
use std::fmt;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::db::{now_sync_timestamp, Database};
use crate::services::files::sanitize_filename;
use crate::services::job_attachments::{mime_type_for_extension, sanitize_job_filename};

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
    if managed_path.exists() {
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

/// Compute the lowercase hex SHA-256 digest of a file on disk using streaming reads.
pub fn compute_file_sha256(path: &Path) -> Result<String> {
    let mut file = File::open(path)
        .with_context(|| format!("Failed to open file for SHA-256 hashing: {:?}", path))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .with_context(|| format!("Failed to read file for SHA-256 hashing: {:?}", path))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(bytes_to_hex(&hasher.finalize()))
}

fn normalize_sha256(sha256: &str) -> Result<String> {
    let normalized = sha256.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        anyhow::bail!("SHA-256 digest must not be empty");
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
                let sql = format!(
                    "{RESUME_STORAGE_SELECT} WHERE cr.id = ?1 AND cr.deleted_at IS NULL"
                );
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
                if location_filter.map_or(true, |loc| item.location == loc) {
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
                if location_filter.map_or(true, |loc| item.location == loc) {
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
        let conn = self.write_conn();
        let affected = conn.execute(&sql, params![sha, verified, now, id])?;
        if affected == 0 {
            anyhow::bail!("{} '{}' not found", kind, id);
        }
        Ok(())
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
        let conn = self.write_conn();
        let affected = conn.execute(&sql, params![sha, verified, now, id])?;
        if affected == 0 {
            anyhow::bail!("{} '{}' not found", kind, id);
        }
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
        let has_valid_sha = sha256.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false);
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
        let conn = self.write_conn();
        let affected = conn.execute(&sql, params![now, id])?;
        if affected == 0 {
            anyhow::bail!("{} '{}' not found", kind, id);
        }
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

    /// Audit on-disk blobs for the given storage scope against database metadata.
    ///
    /// Status priority: missing -> size mismatch -> sha256 mismatch -> present.
    /// Present files are counted in `present_count` and omitted from `entries`.
    /// Orphaned files are top-level regular files in `resume_dir` and `job_attachment_dir`
    /// not referenced by any audited record (dotfiles and subdirectories are ignored).
    pub fn audit_storage(
        &self,
        scope: StorageAuditScope,
        resume_dir: &Path,
        job_attachment_dir: &Path,
    ) -> Result<StorageAuditReport> {
        struct AuditRow {
            id: String,
            kind: FileKind,
            file_name: String,
            file_path: String,
            file_size: i64,
            sha256: Option<String>,
            parent_id: String,
            parent_label: String,
        }

        let flag_col = match scope {
            StorageAuditScope::Local => "has_local",
            StorageAuditScope::Server => "has_remote",
        };

        let mut rows_to_audit = Vec::new();
        {
            let conn = self.read_conn();

            let resume_sql = format!(
                r#"
                SELECT
                    cr.id,
                    cr.file_name,
                    cr.file_path,
                    COALESCE(cr.file_size, 0),
                    cr.sha256,
                    cr.candidate_profile_id,
                    TRIM(COALESCE(cp.first_name, '') || ' ' || COALESCE(cp.last_name, ''))
                FROM candidate_resumes cr
                LEFT JOIN candidate_profiles cp ON cr.candidate_profile_id = cp.id AND cp.deleted_at IS NULL
                WHERE cr.deleted_at IS NULL AND cr.{flag_col} = 1
                ORDER BY cr.uploaded_at DESC, cr.id DESC
                "#
            );
            let mut stmt = conn.prepare(&resume_sql)?;
            let mapped = stmt.query_map([], |row| {
                let parent_id: String = row.get(5)?;
                let raw_label: String = row.get(6)?;
                let parent_label = if raw_label.is_empty() {
                    parent_id.clone()
                } else {
                    raw_label
                };
                Ok(AuditRow {
                    id: row.get(0)?,
                    kind: FileKind::Resume,
                    file_name: row.get(1)?,
                    file_path: row.get(2)?,
                    file_size: row.get::<_, i64>(3)?.max(0),
                    sha256: row.get(4)?,
                    parent_id,
                    parent_label,
                })
            })?;
            for r in mapped {
                rows_to_audit.push(r?);
            }

            let attachment_sql = format!(
                r#"
                SELECT
                    ja.id,
                    ja.file_name,
                    ja.file_path,
                    COALESCE(ja.file_size, 0),
                    ja.sha256,
                    ja.job_id,
                    COALESCE(j.title, '')
                FROM job_attachments ja
                LEFT JOIN jobs j ON ja.job_id = j.id AND j.deleted_at IS NULL
                WHERE ja.deleted_at IS NULL AND ja.{flag_col} = 1
                ORDER BY ja.uploaded_at DESC, ja.id DESC
                "#
            );
            let mut stmt = conn.prepare(&attachment_sql)?;
            let mapped = stmt.query_map([], |row| {
                let parent_id: String = row.get(5)?;
                let raw_label: String = row.get(6)?;
                let parent_label = if raw_label.is_empty() {
                    parent_id.clone()
                } else {
                    raw_label
                };
                Ok(AuditRow {
                    id: row.get(0)?,
                    kind: FileKind::JobAttachment,
                    file_name: row.get(1)?,
                    file_path: row.get(2)?,
                    file_size: row.get::<_, i64>(3)?.max(0),
                    sha256: row.get(4)?,
                    parent_id,
                    parent_label,
                })
            })?;
            for r in mapped {
                rows_to_audit.push(r?);
            }
        }

        let mut known_paths: HashSet<PathBuf> = HashSet::new();
        let mut present_count = 0usize;
        let mut missing_count = 0usize;
        let mut mismatch_count = 0usize;
        let mut entries = Vec::new();

        for row in rows_to_audit {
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
            known_paths.insert(resolved.clone());
            if let Ok(canonical) = fs::canonicalize(&resolved) {
                known_paths.insert(canonical);
            }
            let resolved_str = resolved.to_string_lossy().into_owned();

            let meta = match fs::metadata(&resolved) {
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
                    let actual_sha = compute_file_sha256(&resolved)?;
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
                let meta = match fs::metadata(&path) {
                    Ok(m) if m.is_file() => m,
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
        assert_eq!(restored[0].has_local, true);
        assert_eq!(restored[0].has_remote, true);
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
            resolve_stored_blob_path(dir.path(), FileKind::Resume, "abc-123", "../Jane Doe.pdf", &fallback),
            fallback
        );

        fs::write(&resume_path, b"pdf-bytes").unwrap();
        assert_eq!(
            resolve_stored_blob_path(dir.path(), FileKind::Resume, "abc-123", "../Jane Doe.pdf", &fallback),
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
            .add_resume(&candidate_id, "size_bad.pdf", "/tmp/size_bad.pdf", Some(50), None)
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
        fs::write(resume_dir.path().join("subdir").join("nested.pdf"), b"nested").unwrap();

        let report = db
            .audit_storage(StorageAuditScope::Local, resume_dir.path(), att_dir.path())
            .unwrap();

        assert_eq!(report.scope, StorageAuditScope::Local);
        assert_eq!(report.present_count, 1);
        assert_eq!(report.missing_count, 1);
        assert_eq!(report.mismatch_count, 2);
        assert_eq!(report.orphaned_count, 2);
        assert_eq!(report.entries.len(), 3);

        let missing = report.entries.iter().find(|e| e.id == att_missing_id).unwrap();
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
            list.iter().find(|i| i.id == resume_id).unwrap().parent_label,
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

        assert_eq!(report.orphaned_count, 1);
        assert_eq!(report.orphaned_files[0].file_name, "orphan_link.pdf");
        assert_eq!(report.orphaned_files[0].file_size, 15);
    }
}
