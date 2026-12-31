use std::fmt;
use std::fs;
use std::path::Path;
use std::str::FromStr;

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::db::sync::clear_sync_conflict_for_row;
use crate::db::{now_sync_timestamp, Database};
use crate::models::SyncTable;
use crate::services::job_attachments::mime_type_for_extension;

mod audit;
mod gc;
mod paths;

#[cfg(test)]
mod tests;

use paths::normalize_sha256;
pub use paths::{
    compute_bytes_sha256, compute_file_sha256, resolve_stored_blob_path, safe_name_for_kind,
    storage_blob_path, tombstone_retention_cutoff, validate_file_id,
};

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

pub(super) struct StorageAuditRow {
    pub(super) id: String,
    pub(super) kind: FileKind,
    pub(super) file_name: String,
    pub(super) file_path: String,
    pub(super) file_size: i64,
    pub(super) sha256: Option<String>,
    pub(super) parent_id: String,
    pub(super) parent_label: String,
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
    ///
    /// Only updates `updated_at` and resets `sync_seq = 0` when the synced `sha256` column changes.
    pub fn mark_file_pending_upload(&self, kind: FileKind, id: &str, sha256: &str) -> Result<()> {
        let sha = normalize_sha256(sha256)?;
        let table = kind.table_name();
        let select_sql = format!(
            "SELECT sha256 FROM {} WHERE id = ?1 AND deleted_at IS NULL",
            table
        );
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let existing_sha: Option<String> = tx
            .query_row(&select_sql, params![id], |row| row.get(0))
            .optional()?
            .ok_or_else(|| anyhow::anyhow!("{} '{}' not found", kind, id))?;
        let sha_changed = existing_sha
            .as_deref()
            .and_then(|s| normalize_sha256(s).ok())
            .as_deref()
            != Some(sha.as_str());

        if sha_changed {
            let now = now_sync_timestamp();
            let sql = format!(
                "UPDATE {} SET sha256 = ?1, pending_upload = 1, updated_at = ?2, sync_seq = 0 WHERE id = ?3 AND deleted_at IS NULL",
                table
            );
            tx.execute(&sql, params![sha, now, id])?;
            clear_sync_conflict_for_row(&tx, kind.sync_table(), id)?;
        } else {
            let sql = format!(
                "UPDATE {} SET pending_upload = 1 WHERE id = ?1 AND deleted_at IS NULL",
                table
            );
            tx.execute(&sql, params![id])?;
        }
        tx.commit()?;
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
        let update_sql = format!(
            "UPDATE {} SET has_local = 0, pending_upload = 0 WHERE id = ?1 AND deleted_at IS NULL",
            table
        );

        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let (has_remote, sha256, remote_verified_at): (i64, Option<String>, Option<String>) = tx
            .query_row(&select_sql, params![id], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .optional()?
            .ok_or_else(|| anyhow::anyhow!("{} '{}' not found", kind, id))?;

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

        tx.execute(&update_sql, params![id])?;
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
            .optional()?
            .ok_or_else(|| anyhow::anyhow!("{} '{}' not found", kind, id))?;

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
    ///
    /// Only updates `updated_at` and resets `sync_seq = 0` when synced metadata (`file_size` or `sha256`) changes.
    pub fn mark_file_local_present(
        &self,
        kind: FileKind,
        id: &str,
        file_path: &str,
        file_size: i64,
        sha256: &str,
    ) -> Result<()> {
        let sha = normalize_sha256(sha256)?;
        let clamped_size = file_size.max(0);
        let table = kind.table_name();
        let select_sql = format!(
            "SELECT COALESCE(file_size, 0), sha256 FROM {} WHERE id = ?1 AND deleted_at IS NULL",
            table
        );
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let (existing_size, existing_sha): (i64, Option<String>) = tx
            .query_row(&select_sql, params![id], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?
            .ok_or_else(|| anyhow::anyhow!("{} '{}' not found", kind, id))?;
        let sha_changed = existing_sha
            .as_deref()
            .and_then(|s| normalize_sha256(s).ok())
            .as_deref()
            != Some(sha.as_str());
        let synced_changed = existing_size != clamped_size || sha_changed;

        if synced_changed {
            let now = now_sync_timestamp();
            let sql = format!(
                "UPDATE {} SET file_path = ?1, file_size = ?2, sha256 = ?3, has_local = 1, updated_at = ?4, sync_seq = 0 WHERE id = ?5 AND deleted_at IS NULL",
                table
            );
            tx.execute(&sql, params![file_path, clamped_size, sha, now, id])?;
            clear_sync_conflict_for_row(&tx, kind.sync_table(), id)?;
        } else {
            let sql = format!(
                "UPDATE {} SET file_path = ?1, has_local = 1 WHERE id = ?2 AND deleted_at IS NULL",
                table
            );
            tx.execute(&sql, params![file_path, id])?;
        }
        tx.commit()?;
        Ok(())
    }

    fn query_storage_audit_rows(
        conn: &Connection,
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
        conn: &Connection,
        resume_where: &str,
        attachment_where: &str,
        join_parents: bool,
        order_by_deleted: bool,
        sql_params: &[&dyn rusqlite::ToSql],
    ) -> Result<Vec<StorageAuditRow>> {
        let mut rows = Self::query_storage_audit_rows(
            conn,
            FileKind::Resume,
            resume_where,
            join_parents,
            order_by_deleted,
            sql_params,
        )?;
        rows.extend(Self::query_storage_audit_rows(
            conn,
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

    pub(super) fn load_storage_rows(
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
        let conn = self.read_conn();
        Self::load_storage_audit_rows(&conn, &resume_where, &attachment_where, true, false, &[])
    }

    /// Load all active rows AND retained tombstones (`deleted_at IS NULL OR deleted_at >= cutoff`)
    /// regardless of `has_local`/`has_remote` flags, used to protect blobs from orphan detection/GC.
    pub(super) fn load_protected_storage_rows(&self, cutoff: &str) -> Result<Vec<StorageAuditRow>> {
        let conn = self.read_conn();
        Self::load_storage_audit_rows(
            &conn,
            "cr.deleted_at IS NULL OR cr.deleted_at >= ?1",
            "ja.deleted_at IS NULL OR ja.deleted_at >= ?1",
            true,
            false,
            &[&cutoff],
        )
    }

    /// Load protected storage rows and expired tombstone rows within a single deferred read
    /// snapshot so GC cannot observe inconsistent state across the two queries.
    pub(super) fn load_gc_storage_snapshot(
        &self,
        scope: StorageAuditScope,
        cutoff: &str,
    ) -> Result<(Vec<StorageAuditRow>, Vec<StorageAuditRow>)> {
        let resume_where = format!(
            "cr.deleted_at IS NOT NULL AND cr.deleted_at < ?1{}",
            Self::scope_extra_sql("cr", Some(scope))
        );
        let attachment_where = format!(
            "ja.deleted_at IS NOT NULL AND ja.deleted_at < ?1{}",
            Self::scope_extra_sql("ja", Some(scope))
        );
        let mut conn = self.read_conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
        let protected_rows = Self::load_storage_audit_rows(
            &tx,
            "cr.deleted_at IS NULL OR cr.deleted_at >= ?1",
            "ja.deleted_at IS NULL OR ja.deleted_at >= ?1",
            true,
            false,
            &[&cutoff],
        )?;
        let expired_rows = Self::load_storage_audit_rows(
            &tx,
            &resume_where,
            &attachment_where,
            false,
            true,
            &[&cutoff],
        )?;
        Ok((protected_rows, expired_rows))
    }
}
