use std::path::Path;

use anyhow::Result;
use rusqlite::params;

use crate::db::Database;
use crate::services::storage::{
    run_delete_orphaned_storage_files, run_gc_expired_tombstone_blobs, tombstone_retention_cutoff,
    FileKind, OrphanFileTarget, StorageAuditScope, StorageOrphanCleanupReport, TombstoneGcReport,
    TOMBSTONE_BLOB_RETENTION_DAYS,
};

impl Database {
    pub(crate) fn clear_tombstone_storage_flags_local(
        &self,
        scope: StorageAuditScope,
        kind: FileKind,
        id: &str,
        cutoff: &str,
    ) -> Result<()> {
        // Deliberately do NOT touch updated_at or sync_seq: blob GC is purely local housekeeping.
        let sql = match scope {
            StorageAuditScope::Local => format!(
                "UPDATE {} SET has_local = 0, pending_upload = 0 WHERE id = ?1 AND deleted_at IS NOT NULL AND deleted_at < ?2",
                kind.table_name()
            ),
            StorageAuditScope::Server => format!(
                "UPDATE {} SET has_remote = 0, remote_verified_at = NULL WHERE id = ?1 AND deleted_at IS NOT NULL AND deleted_at < ?2",
                kind.table_name()
            ),
        };
        let conn = self.try_write_conn()?;
        conn.execute(&sql, params![id, cutoff])?;
        Ok(())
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
        Ok(run_delete_orphaned_storage_files(
            &protected_rows,
            scope,
            resume_dir,
            job_attachment_dir,
            targets,
            dry_run,
        ))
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
        let (protected_rows, expired_rows) = self.load_gc_storage_snapshot(scope, &cutoff)?;
        Ok(run_gc_expired_tombstone_blobs(
            &protected_rows,
            expired_rows,
            scope,
            resume_dir,
            job_attachment_dir,
            retention_days,
            cutoff.clone(),
            dry_run,
            |kind, id| self.clear_tombstone_storage_flags_local(scope, kind, id, &cutoff),
        ))
    }
}
