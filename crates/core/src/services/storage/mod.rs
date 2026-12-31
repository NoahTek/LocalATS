use std::fmt;
use std::str::FromStr;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::models::SyncTable;

mod audit;
mod gc;
mod paths;

#[cfg(test)]
mod tests;

pub(crate) use audit::run_storage_audit;
pub(crate) use gc::{run_delete_orphaned_storage_files, run_gc_expired_tombstone_blobs};
pub use paths::{
    compute_bytes_sha256, compute_file_sha256, resolve_stored_blob_path, safe_name_for_kind,
    storage_blob_path, tombstone_retention_cutoff, validate_file_id,
};
pub(crate) use paths::{normalize_sha256, path_is_referenced_by_rows};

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

    pub(crate) fn sync_table(&self) -> SyncTable {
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

pub(crate) struct StorageAuditRow {
    pub(crate) id: String,
    pub(crate) kind: FileKind,
    pub(crate) file_name: String,
    pub(crate) file_path: String,
    pub(crate) file_size: i64,
    pub(crate) sha256: Option<String>,
    pub(crate) parent_id: String,
    pub(crate) parent_label: String,
}
