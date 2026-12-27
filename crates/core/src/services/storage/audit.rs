use std::fs::{self, File};
use std::path::Path;

use anyhow::{Context, Result};

use super::paths::{
    collect_known_paths, compute_reader_sha256, record_known_path, storage_blob_path,
    tombstone_retention_cutoff,
};
use super::{
    FileKind, OrphanedFileEntry, StorageAuditEntry, StorageAuditReport, StorageAuditScope,
    StorageAuditStatus, TOMBSTONE_BLOB_RETENTION_DAYS,
};
use crate::db::Database;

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
}
