use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{Duration, SecondsFormat, Utc};
use sha2::{Digest, Sha256};

use super::{FileKind, StorageAuditRow};
use crate::services::files::sanitize_filename;
use crate::services::job_attachments::sanitize_job_filename;

/// Compute the UTC RFC3339 cutoff timestamp `retention_days` ago.
pub fn tombstone_retention_cutoff(retention_days: u32) -> String {
    (Utc::now() - Duration::days(retention_days as i64))
        .to_rfc3339_opts(SecondsFormat::Micros, true)
}

pub(super) fn record_known_path(known_paths: &mut HashSet<PathBuf>, resolved: &Path) {
    known_paths.insert(resolved.to_path_buf());
    if let Ok(canonical) = fs::canonicalize(resolved) {
        known_paths.insert(canonical);
    }
}

pub(super) fn collect_known_paths(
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

pub(super) fn is_safe_orphan_file_name(file_name: &str) -> bool {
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

pub(super) fn compute_reader_sha256(reader: &mut impl Read, path: &Path) -> Result<String> {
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

pub(crate) fn path_is_referenced_by_rows(
    kind: FileKind,
    target_path: &Path,
    storage_dir: &Path,
    exclude_id: &str,
    protected_rows: &[StorageAuditRow],
) -> bool {
    let target_canon = fs::canonicalize(target_path).unwrap_or_else(|_| target_path.to_path_buf());
    for row in protected_rows {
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
            return true;
        }
    }
    false
}

pub(crate) fn normalize_sha256(sha256: &str) -> Result<String> {
    let normalized = sha256.trim().to_ascii_lowercase();
    if normalized.len() != 64 || !normalized.bytes().all(|b| b.is_ascii_hexdigit()) {
        anyhow::bail!("SHA-256 digest must be 64 ASCII hex digits");
    }
    Ok(normalized)
}
