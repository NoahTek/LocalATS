use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use uuid::Uuid;

use crate::db::Database;
use crate::get_app_data_dir;
use crate::models::JobAttachment;
use crate::services::files;

/// Maximum allowed size for a job description attachment (25 MiB).
pub const MAX_JOB_ATTACHMENT_BYTES: usize = 25 * 1024 * 1024;

/// Allowed file extensions (lowercase, without leading dot) for job description attachments.
pub const ALLOWED_JOB_ATTACHMENT_EXTENSIONS: &[&str] = &[
    "pdf", "docx", "doc", "txt", "md", "png", "jpg", "jpeg", "webp",
];

const FALLBACK_FILENAME: &str = "job_description";

/// Directory where managed job description files are stored on the local filesystem.
pub fn get_job_description_storage_dir() -> Result<PathBuf> {
    let mut dir = get_app_data_dir();
    dir.push("job_descriptions");
    fs::create_dir_all(&dir).with_context(|| {
        format!(
            "Failed to create job description storage directory at {:?}",
            dir
        )
    })?;
    Ok(dir)
}

/// Sanitize a job description filename: strip directory components, `..`,
/// control characters, and unsafe characters (keeping alphanumerics, `.`, `-`,
/// `_`, spaces, and parentheses), collapse whitespace, and fall back to
/// `"job_description"` if empty.
pub fn sanitize_job_filename(raw: &str) -> String {
    files::sanitize_filename(raw, FALLBACK_FILENAME, true)
}

/// Map a lowercase or mixed-case file extension (with or without leading dot) to a MIME type.
pub fn mime_type_for_extension(ext: &str) -> &'static str {
    let normalized = ext.trim_start_matches('.').to_ascii_lowercase();
    match normalized.as_str() {
        "pdf" => "application/pdf",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "doc" => "application/msword",
        "txt" => "text/plain; charset=utf-8",
        "md" => "text/markdown; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        _ => "application/octet-stream",
    }
}

/// Extract and validate the lowercase extension of `file_name` against `ALLOWED_JOB_ATTACHMENT_EXTENSIONS`.
pub fn validate_job_attachment_extension(file_name: &str) -> Result<String> {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Job attachment '{}' must have one of the allowed extensions: {}",
                file_name,
                ALLOWED_JOB_ATTACHMENT_EXTENSIONS.join(", ")
            )
        })?;

    if !ALLOWED_JOB_ATTACHMENT_EXTENSIONS.contains(&ext.as_str()) {
        anyhow::bail!(
            "Unsupported job attachment extension '.{}'. Allowed: {}",
            ext,
            ALLOWED_JOB_ATTACHMENT_EXTENSIONS.join(", ")
        );
    }

    Ok(ext)
}

/// Copy a local file into managed job description storage and record it in SQLite.
/// If the database insert fails, the copied file is removed before returning the error.
pub fn attach_job_file_from_path(
    db: &Database,
    job_id: &str,
    src_path: &Path,
    original_name: Option<&str>,
) -> Result<JobAttachment> {
    if db.get_job(job_id)?.is_none() {
        anyhow::bail!("Job {} not found", job_id);
    }

    attach_job_file_from_path_inner(db, job_id, src_path, original_name)
}

/// Atomically copy multiple local files into managed job description storage and record them in
/// SQLite. If any file fails validation, copy, or insertion, all previously inserted attachments
/// in this batch are rolled back from both SQLite and managed storage before returning the error.
pub fn attach_job_files_from_paths(
    db: &Database,
    job_id: &str,
    files: &[(PathBuf, String)],
) -> Result<Vec<JobAttachment>> {
    let storage_dir = get_job_description_storage_dir()?;
    attach_job_files_from_paths_in_dir(db, job_id, files, &storage_dir)
}

fn attach_job_files_from_paths_in_dir(
    db: &Database,
    job_id: &str,
    files: &[(PathBuf, String)],
    storage_dir: &Path,
) -> Result<Vec<JobAttachment>> {
    if db.get_job(job_id)?.is_none() {
        anyhow::bail!("Job {} not found", job_id);
    }

    let mut attached = Vec::with_capacity(files.len());
    for (src_path, original_name) in files {
        match attach_job_file_from_path_inner_in_dir(
            db,
            job_id,
            src_path,
            Some(original_name.as_str()),
            storage_dir,
        ) {
            Ok(attachment) => attached.push(attachment),
            Err(err) => {
                let mut rollback_ids_and_paths = Vec::with_capacity(attached.len());
                for inserted in attached {
                    if let Ok(path) = db.delete_job_attachment(&inserted.id) {
                        rollback_ids_and_paths.push((inserted.id, path));
                    }
                }
                let rollback_paths: Vec<String> = rollback_ids_and_paths
                    .iter()
                    .map(|(_, path)| path.clone())
                    .collect();
                crate::services::files::delete_stored_files_in_dir(storage_dir, &rollback_paths);
                for (id, path) in rollback_ids_and_paths {
                    if fs::symlink_metadata(&path).is_err() {
                        clear_rolled_back_attachment_local_flags(db, &id);
                    }
                }
                return Err(err);
            }
        }
    }

    Ok(attached)
}

fn clear_rolled_back_attachment_local_flags(db: &Database, attachment_id: &str) {
    let conn = match db.try_write_conn() {
        Ok(conn) => conn,
        Err(err) => {
            tracing::warn!(
                %attachment_id,
                error = %err,
                "Failed to acquire write connection to clear rolled-back attachment local flags"
            );
            return;
        }
    };
    if let Err(err) = conn.execute(
        "UPDATE job_attachments SET has_local = 0, pending_upload = 0 WHERE id = ?1 AND deleted_at IS NOT NULL",
        rusqlite::params![attachment_id],
    ) {
        tracing::warn!(
            %attachment_id,
            error = %err,
            "Failed to clear rolled-back attachment local flags"
        );
    }
}

fn attach_job_file_from_path_inner(
    db: &Database,
    job_id: &str,
    src_path: &Path,
    original_name: Option<&str>,
) -> Result<JobAttachment> {
    let storage_dir = get_job_description_storage_dir()?;
    attach_job_file_from_path_inner_in_dir(db, job_id, src_path, original_name, &storage_dir)
}

fn attach_job_file_from_path_inner_in_dir(
    db: &Database,
    job_id: &str,
    src_path: &Path,
    original_name: Option<&str>,
    storage_dir: &Path,
) -> Result<JobAttachment> {
    let lmeta = fs::symlink_metadata(src_path)
        .with_context(|| format!("Failed to inspect source file at {:?}", src_path))?;
    if lmeta.file_type().is_symlink() || !lmeta.is_file() {
        anyhow::bail!("Source path is not a regular file: {:?}", src_path);
    }
    let max_bytes = MAX_JOB_ATTACHMENT_BYTES as u64;
    if lmeta.len() > max_bytes {
        anyhow::bail!(
            "File size ({} bytes) exceeds maximum allowed size ({} bytes)",
            lmeta.len(),
            MAX_JOB_ATTACHMENT_BYTES
        );
    }

    let mut src_file = fs::File::open(src_path)
        .with_context(|| format!("Failed to open source file at {:?}", src_path))?;
    let metadata = src_file
        .metadata()
        .with_context(|| format!("Failed to inspect source file at {:?}", src_path))?;
    if !metadata.is_file() {
        anyhow::bail!("Source path is not a file: {:?}", src_path);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.dev() != lmeta.dev() || metadata.ino() != lmeta.ino() {
            anyhow::bail!("Source file changed while opening: {:?}", src_path);
        }
    }
    if metadata.len() > max_bytes {
        anyhow::bail!(
            "File size ({} bytes) exceeds maximum allowed size ({} bytes)",
            metadata.len(),
            MAX_JOB_ATTACHMENT_BYTES
        );
    }

    let raw_name = original_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| src_path.file_name().and_then(|n| n.to_str()))
        .unwrap_or(FALLBACK_FILENAME);
    let safe_name = sanitize_job_filename(raw_name);
    let ext = validate_job_attachment_extension(&safe_name)?;
    let mime_type = mime_type_for_extension(&ext);

    let unique_filename = format!("{}_{}", Uuid::new_v4(), safe_name);
    let target_path = storage_dir.join(&unique_filename);
    let target_path_str = target_path.to_str().ok_or_else(|| {
        anyhow::anyhow!(
            "Stored job attachment path is not valid UTF-8: {:?}",
            target_path
        )
    })?;
    // Stage to a dot-prefixed temp file so storage audit/orphan cleanup never races an in-flight upload.
    let tmp_path = storage_dir.join(format!(".upload-{}.tmp", Uuid::new_v4()));

    struct TempFileGuard {
        path: Option<PathBuf>,
    }
    impl TempFileGuard {
        fn new(path: PathBuf) -> Self {
            Self { path: Some(path) }
        }
        fn disarm(&mut self) {
            self.path = None;
        }
    }
    impl Drop for TempFileGuard {
        fn drop(&mut self) {
            if let Some(ref path) = self.path {
                let _ = fs::remove_file(path);
            }
        }
    }

    let mut out_file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)
        .with_context(|| format!("Failed to create staged job attachment at {:?}", tmp_path))?;
    let mut tmp_guard = TempFileGuard::new(tmp_path.clone());

    let copied = match std::io::copy(&mut src_file.by_ref().take(max_bytes + 1), &mut out_file) {
        Ok(n) if n <= max_bytes => n,
        Ok(_) => {
            drop(out_file);
            anyhow::bail!(
                "File size exceeds maximum allowed size ({} bytes)",
                MAX_JOB_ATTACHMENT_BYTES
            );
        }
        Err(err) => {
            drop(out_file);
            return Err(err).with_context(|| {
                format!(
                    "Failed to copy job attachment from {:?} to {:?}",
                    src_path, tmp_path
                )
            });
        }
    };
    out_file
        .sync_all()
        .with_context(|| format!("Failed to sync staged job attachment at {:?}", tmp_path))?;
    drop(out_file);

    // Finalize the file on disk before inserting the DB row so a failed rename never leaves an orphan DB row.
    fs::rename(&tmp_path, &target_path).with_context(|| {
        format!(
            "Failed to finalize job attachment rename from {:?} to {:?}",
            tmp_path, target_path
        )
    })?;
    tmp_guard.disarm();

    let file_size = copied as i64;
    let attachment = match db.add_job_attachment(
        job_id,
        &safe_name,
        target_path_str,
        Some(file_size),
        Some(mime_type),
    ) {
        Ok(att) => att,
        Err(err) => {
            let _ = fs::remove_file(&target_path);
            return Err(err);
        }
    };

    Ok(attachment)
}

/// Delete job description files that live inside LocalATS's managed storage directory.
pub fn delete_stored_job_files(paths: &[String]) {
    let Ok(storage_dir) = get_job_description_storage_dir() else {
        return;
    };
    crate::services::files::delete_stored_files_in_dir(&storage_dir, paths);
}

/// Launch the external system viewer for a managed job description file.
pub fn open_job_attachment_in_external_viewer(path: &Path) -> Result<()> {
    let storage_dir = get_job_description_storage_dir()?;
    let canonical_storage = storage_dir.canonicalize().with_context(|| {
        format!(
            "Failed to canonicalize job description storage directory at {:?}",
            storage_dir
        )
    })?;
    let canonical_path = path
        .canonicalize()
        .with_context(|| format!("Job attachment file does not exist at {:?}", path))?;
    if !canonical_path.starts_with(&canonical_storage) {
        anyhow::bail!(
            "Refusing to open file outside managed job description storage: {:?}",
            path
        );
    }
    let file_name = canonical_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Job attachment path does not have a valid UTF-8 file name: {:?}",
                canonical_path
            )
        })?;
    validate_job_attachment_extension(file_name)?;
    open::that(&canonical_path)
        .with_context(|| format!("Failed to launch external viewer for {:?}", canonical_path))?;
    Ok(())
}

/// Return `(content_type, disposition_type)` for serving a job attachment over HTTP.
pub fn content_disposition_for_job_attachment(file_name: &str) -> (&'static str, &'static str) {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    let content_type = mime_type_for_extension(&ext);
    let disposition = match ext.as_str() {
        "pdf" | "txt" | "md" | "png" | "jpg" | "jpeg" | "webp" => "inline",
        _ => "attachment",
    };

    (content_type, disposition)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn attach_job_file_from_path_inner_rejects_symlink() {
        let db = Database::open_in_memory().unwrap();
        let client = db
            .create_client(&crate::models::NewClient {
                name: "Test Co".to_string(),
                website: None,
                contact_name: None,
                contact_email: None,
                contact_phone: None,
                notes: None,
                fee_percentage: None,
            })
            .unwrap();
        let job = db
            .create_job(&crate::models::NewJob {
                client_id: client.id,
                title: "Engineer".to_string(),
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

        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.txt");
        let link = dir.path().join("link.txt");
        fs::write(&real, b"hello").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let err = attach_job_file_from_path_inner(&db, &job.id, &link, None).unwrap_err();
        assert!(
            err.to_string().contains("not a regular file"),
            "unexpected error: {err}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn delete_stored_job_files_unlinks_symlink_without_deleting_target() {
        let storage = tempfile::tempdir().unwrap();
        let active = storage.path().join("active.pdf");
        let link = storage.path().join("alias.pdf");
        fs::write(&active, b"active content").unwrap();
        std::os::unix::fs::symlink(&active, &link).unwrap();

        let outside_dir = tempfile::tempdir().unwrap();
        let outside_target = outside_dir.path().join("outside.pdf");
        let outside_link = storage.path().join("outside_alias.pdf");
        fs::write(&outside_target, b"outside content").unwrap();
        std::os::unix::fs::symlink(&outside_target, &outside_link).unwrap();

        let dir_link = storage.path().join("dir_alias");
        std::os::unix::fs::symlink(outside_dir.path(), &dir_link).unwrap();
        let through_dir_link = dir_link.join("outside.pdf");

        let regular = storage.path().join("regular.pdf");
        fs::write(&regular, b"regular content").unwrap();

        crate::services::files::delete_stored_files_in_dir(
            storage.path(),
            &[
                link.to_string_lossy().into_owned(),
                outside_link.to_string_lossy().into_owned(),
                through_dir_link.to_string_lossy().into_owned(),
                regular.to_string_lossy().into_owned(),
            ],
        );

        assert!(
            fs::symlink_metadata(&link).is_err(),
            "symlink should be unlinked"
        );
        assert!(active.exists(), "active target inside storage must remain");
        assert!(
            fs::symlink_metadata(&outside_link).is_err(),
            "symlink to outside target should be unlinked"
        );
        assert!(outside_target.exists(), "outside target must remain");
        assert!(!regular.exists(), "regular managed file should be deleted");
    }

    #[test]
    fn attach_job_files_from_paths_rollback_clears_has_local_on_tombstones() {
        let db = Database::open_in_memory().unwrap();
        let client = db
            .create_client(&crate::models::NewClient {
                name: "Rollback Co".to_string(),
                website: None,
                contact_name: None,
                contact_email: None,
                contact_phone: None,
                notes: None,
                fee_percentage: None,
            })
            .unwrap();
        let job = db
            .create_job(&crate::models::NewJob {
                client_id: client.id,
                title: "Backend Engineer".to_string(),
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

        let src_dir = tempfile::tempdir().unwrap();
        let storage_dir = tempfile::tempdir().unwrap();

        let first = src_dir.path().join("first.txt");
        let second_bad = src_dir.path().join("second.exe");
        fs::write(&first, b"first attachment").unwrap();
        fs::write(&second_bad, b"disallowed extension").unwrap();

        let err = attach_job_files_from_paths_in_dir(
            &db,
            &job.id,
            &[
                (first, "first.txt".to_string()),
                (second_bad, "second.exe".to_string()),
            ],
            storage_dir.path(),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains("Unsupported job attachment extension"),
            "unexpected error: {err}"
        );

        assert!(
            db.list_job_attachments(&job.id).unwrap().is_empty(),
            "no active attachments should remain after rollback"
        );

        let entries: Vec<_> = fs::read_dir(storage_dir.path())
            .unwrap()
            .collect::<std::io::Result<Vec<_>>>()
            .unwrap();
        assert!(
            entries.is_empty(),
            "all stored files should be removed from disk after rollback, found: {:?}",
            entries.iter().map(|e| e.path()).collect::<Vec<_>>()
        );

        let conn = db.read_conn();
        let tombstones_with_local: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM job_attachments WHERE job_id = ?1 AND deleted_at IS NOT NULL AND has_local = 1",
                rusqlite::params![&job.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            tombstones_with_local, 0,
            "rolled-back tombstones must not have has_local = 1"
        );

        let tombstones_pending_upload: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM job_attachments WHERE job_id = ?1 AND deleted_at IS NOT NULL AND pending_upload = 1",
                rusqlite::params![&job.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            tombstones_pending_upload, 0,
            "rolled-back tombstones must not have pending_upload = 1"
        );

        let total_tombstones: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM job_attachments WHERE job_id = ?1 AND deleted_at IS NOT NULL",
                rusqlite::params![&job.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            total_tombstones, 1,
            "expected 1 tombstone for the rolled-back file"
        );
    }

    #[test]
    fn attach_job_file_cleans_up_temp_and_target_on_db_insert_failure() {
        let db = Database::open_in_memory().unwrap();
        let src_dir = tempfile::tempdir().unwrap();
        let storage_dir = tempfile::tempdir().unwrap();

        let src_file = src_dir.path().join("jd.txt");
        fs::write(&src_file, b"job description body").unwrap();

        // Missing job_id triggers a foreign-key error in db.add_job_attachment AFTER fs::rename.
        let err = attach_job_file_from_path_inner_in_dir(
            &db,
            "nonexistent-job-id",
            &src_file,
            Some("jd.txt"),
            storage_dir.path(),
        )
        .unwrap_err();
        assert!(
            !err.to_string().is_empty(),
            "expected DB insert error for missing job_id"
        );

        let entries: Vec<_> = fs::read_dir(storage_dir.path())
            .unwrap()
            .collect::<std::io::Result<Vec<_>>>()
            .unwrap();
        assert!(
            entries.is_empty(),
            "no temp or finalized file should remain after DB insert failure, found: {:?}",
            entries.iter().map(|e| e.path()).collect::<Vec<_>>()
        );

        let count: i64 = db
            .read_conn()
            .query_row("SELECT COUNT(*) FROM job_attachments", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0, "no orphan DB row should exist after failure");
    }
}
