use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{bail, Context, Result};
use localats_core::db::Database;
use localats_core::services::files;
use localats_core::services::job_attachments::{
    get_job_description_storage_dir, sanitize_job_filename,
};
use localats_core::services::resume::get_resume_storage_dir;
use localats_core::services::storage::FileKind;

/// Resolve the stored local file path and original filename for a managed file row.
pub(crate) fn resolve_local_file_record(
    db: &Database,
    kind: FileKind,
    id: &str,
) -> Result<(String, PathBuf)> {
    match kind {
        FileKind::Resume => {
            let resume = db
                .get_resume_by_id(id)?
                .ok_or_else(|| anyhow::anyhow!("Resume '{}' not found", id))?;
            Ok((resume.file_name, PathBuf::from(resume.file_path)))
        }
        FileKind::JobAttachment => {
            let att = db
                .get_job_attachment(id)?
                .ok_or_else(|| anyhow::anyhow!("Job attachment '{}' not found", id))?;
            Ok((att.file_name, PathBuf::from(att.file_path)))
        }
    }
}

/// Compute a safe local destination path inside managed storage when downloading a file.
pub(crate) fn managed_download_path(kind: FileKind, id: &str, file_name: &str) -> Result<PathBuf> {
    let (dir, safe_name) = match kind {
        FileKind::Resume => (
            get_resume_storage_dir()?,
            files::sanitize_filename(file_name, "resume", false),
        ),
        FileKind::JobAttachment => (
            get_job_description_storage_dir()?,
            sanitize_job_filename(file_name),
        ),
    };
    let short_id: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(36)
        .collect();
    let prefix = if short_id.is_empty() {
        "file"
    } else {
        short_id.as_str()
    };
    Ok(dir.join(format!("{prefix}_{safe_name}")))
}

/// Best-effort deletion of a local file from disk, ignoring `NotFound`.
pub(crate) fn remove_local_file_if_exists(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err).with_context(|| format!("Failed to delete local file {:?}", path)),
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct LocalFileFingerprint {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

impl LocalFileFingerprint {
    fn from_metadata(meta: &fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            len: meta.len(),
            modified: meta.modified().ok(),
            #[cfg(unix)]
            dev: meta.dev(),
            #[cfg(unix)]
            ino: meta.ino(),
        }
    }

    fn matches(&self, meta: &fs::Metadata) -> bool {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        let same_identity = {
            #[cfg(unix)]
            {
                meta.dev() == self.dev && meta.ino() == self.ino
            }
            #[cfg(not(unix))]
            {
                true
            }
        };
        same_identity && meta.len() == self.len && meta.modified().ok() == self.modified
    }
}

pub(super) fn capture_regular_file_fingerprint(path: &Path) -> Result<LocalFileFingerprint> {
    let meta = fs::symlink_metadata(path)
        .with_context(|| format!("Failed to stat local file {:?}", path))?;
    if !meta.file_type().is_file() {
        bail!(
            "Refusing to operate on non-regular file (symlink/directory) at {:?}",
            path
        );
    }
    Ok(LocalFileFingerprint::from_metadata(&meta))
}

pub(super) fn remove_local_file_verified(
    path: &Path,
    expected: LocalFileFingerprint,
) -> Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => {
            return Err(err).with_context(|| format!("Failed to stat local file {:?}", path));
        }
    };
    if !meta.file_type().is_file() {
        bail!(
            "Refusing to delete non-regular file (symlink/directory) at {:?}",
            path
        );
    }
    if !expected.matches(&meta) {
        bail!(
            "Refusing to delete local file {:?}: file changed on disk since upload verification",
            path
        );
    }
    remove_local_file_if_exists(path)
}
