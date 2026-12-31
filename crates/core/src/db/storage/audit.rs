use std::path::Path;

use anyhow::Result;

use crate::db::Database;
use crate::services::storage::{
    run_storage_audit, tombstone_retention_cutoff, StorageAuditReport, StorageAuditScope,
    TOMBSTONE_BLOB_RETENTION_DAYS,
};

impl Database {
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
        run_storage_audit(
            rows_to_audit,
            &protected_rows,
            scope,
            resume_dir,
            job_attachment_dir,
        )
    }
}
