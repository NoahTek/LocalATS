use std::fs;
use std::path::Path;

use anyhow::Result;

use super::paths::{collect_known_paths, is_safe_orphan_file_name, storage_blob_path};
use super::{
    FileKind, OrphanFileTarget, StorageAuditRow, StorageAuditScope, StorageOrphanCleanupReport,
    StorageRepairEntry, StorageRepairOutcome, TombstoneGcReport,
};

pub(crate) fn run_delete_orphaned_storage_files(
    protected_rows: &[StorageAuditRow],
    scope: StorageAuditScope,
    resume_dir: &Path,
    job_attachment_dir: &Path,
    targets: &[OrphanFileTarget],
    dry_run: bool,
) -> StorageOrphanCleanupReport {
    let known_paths = collect_known_paths(protected_rows, resume_dir, job_attachment_dir);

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

    StorageOrphanCleanupReport {
        scope,
        deleted_count,
        skipped_count,
        failed_count,
        entries,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn run_gc_expired_tombstone_blobs(
    protected_rows: &[StorageAuditRow],
    expired_rows: Vec<StorageAuditRow>,
    scope: StorageAuditScope,
    resume_dir: &Path,
    job_attachment_dir: &Path,
    retention_days: u32,
    cutoff: String,
    dry_run: bool,
    mut clear_flags: impl FnMut(FileKind, &str) -> Result<()>,
) -> TombstoneGcReport {
    let protected_paths = collect_known_paths(protected_rows, resume_dir, job_attachment_dir);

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
                if let Err(e) = clear_flags(row.kind, &row.id) {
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

        let mut managed_path = storage_blob_path(&canonical_dir, row.kind, &row.id, &row.file_name);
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
                        (candidate.parent() == Some(canonical_dir.as_path())).then_some(candidate)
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
                        if let Err(db_err) = clear_flags(row.kind, &row.id) {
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

        if protected_paths.contains(&managed_path) || protected_paths.contains(&canonical_path) {
            if !dry_run {
                if let Err(db_err) = clear_flags(row.kind, &row.id) {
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

        if let Err(db_err) = clear_flags(row.kind, &row.id) {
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

    TombstoneGcReport {
        scope,
        retention_days,
        cutoff,
        dry_run,
        deleted_count,
        skipped_count,
        failed_count,
        bytes_freed,
        entries,
    }
}
