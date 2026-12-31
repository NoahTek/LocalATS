use std::fs;
use std::path::Path;

use anyhow::Result;
use rusqlite::params;

use super::paths::{
    collect_known_paths, is_safe_orphan_file_name, storage_blob_path, tombstone_retention_cutoff,
};
use super::{
    FileKind, OrphanFileTarget, StorageAuditScope, StorageOrphanCleanupReport, StorageRepairEntry,
    StorageRepairOutcome, TombstoneGcReport, TOMBSTONE_BLOB_RETENTION_DAYS,
};
use crate::db::Database;

impl Database {
    pub(super) fn clear_tombstone_storage_flags_local(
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
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    skipped_count += 1;
                    push_entry(
                        &mut entries,
                        StorageRepairOutcome::Skipped,
                        Some("File already absent on disk".to_string()),
                        None,
                    );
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
        let (protected_rows, expired_rows) = self.load_gc_storage_snapshot(scope, &cutoff)?;
        let protected_paths = collect_known_paths(&protected_rows, resume_dir, job_attachment_dir);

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
                        self.clear_tombstone_storage_flags_local(scope, row.kind, &row.id, &cutoff)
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
                            if let Err(db_err) = self.clear_tombstone_storage_flags_local(
                                scope, row.kind, &row.id, &cutoff,
                            ) {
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
                        self.clear_tombstone_storage_flags_local(scope, row.kind, &row.id, &cutoff)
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

            if let Err(db_err) =
                self.clear_tombstone_storage_flags_local(scope, row.kind, &row.id, &cutoff)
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
