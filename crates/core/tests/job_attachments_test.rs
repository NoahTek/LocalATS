use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;
use localats_core::db::Database;
use localats_core::models::{NewClient, NewJob, NewJobApplication};
use localats_core::services::ats;
use localats_core::services::job_attachments::{
    attach_job_file_from_path, attach_job_files_from_paths, content_disposition_for_job_attachment,
    delete_stored_job_files, get_job_description_storage_dir, sanitize_job_filename,
    validate_job_attachment_extension,
};

struct CleanupGuard(Vec<PathBuf>);

impl CleanupGuard {
    fn new() -> Self {
        Self(Vec::new())
    }

    fn track(&mut self, path: PathBuf) {
        self.0.push(path);
    }
}

impl Drop for CleanupGuard {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

fn create_test_client_and_job(
    db: &Database,
    client_name: &str,
    job_title: &str,
) -> Result<(String, String)> {
    let client = db.create_client(&NewClient {
        name: client_name.to_string(),
        website: None,
        contact_name: None,
        contact_email: None,
        contact_phone: None,
        fee_percentage: None,
        notes: None,
    })?;
    let job = db.create_job(&NewJob {
        client_id: client.id.clone(),
        title: job_title.to_string(),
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
    })?;
    Ok((client.id, job.id))
}

#[test]
fn test_sanitize_job_filename() {
    // Strips path traversal and directory prefixes
    assert_eq!(sanitize_job_filename("../../etc/passwd"), "passwd");
    assert_eq!(sanitize_job_filename("/var/tmp/role_jd.pdf"), "role_jd.pdf");
    assert_eq!(
        sanitize_job_filename(r"C:\Users\me\docs\JD.docx"),
        "JD.docx"
    );
    assert_eq!(
        sanitize_job_filename("..hidden..file..pdf"),
        "hiddenfilepdf"
    );

    // Strips control and unsafe characters, collapses whitespace
    assert_eq!(
        sanitize_job_filename("Senior\0   Dev<*>:\"|?.pdf"),
        "Senior Dev.pdf"
    );
    assert_eq!(
        sanitize_job_filename("Backend Engineer (v2)_2026-01.pdf"),
        "Backend Engineer (v2)_2026-01.pdf"
    );

    // Falls back to "job_description" on empty/dot inputs
    assert_eq!(sanitize_job_filename(""), "job_description");
    assert_eq!(sanitize_job_filename("   "), "job_description");
    assert_eq!(sanitize_job_filename("."), "job_description");
    assert_eq!(sanitize_job_filename(".."), "job_description");
    assert_eq!(sanitize_job_filename("..."), "job_description");
    assert_eq!(sanitize_job_filename("///"), "job_description");
}

#[test]
fn test_validate_job_attachment_extension() {
    // Allowed extensions (case-insensitive)
    for (name, expected) in [
        ("role.PDF", "pdf"),
        ("spec.docx", "docx"),
        ("legacy.DOC", "doc"),
        ("notes.txt", "txt"),
        ("readme.MD", "md"),
        ("diagram.png", "png"),
        ("photo.JPG", "jpg"),
        ("banner.jpeg", "jpeg"),
        ("hero.WebP", "webp"),
    ] {
        let ext = validate_job_attachment_extension(name)
            .unwrap_or_else(|e| panic!("expected '{name}' to be valid: {e}"));
        assert_eq!(ext, expected);
    }

    // Disallowed / missing extensions
    for bad in [
        "malware.exe",
        "script.sh",
        "archive.zip",
        "no_extension",
        ".hidden",
    ] {
        assert!(
            validate_job_attachment_extension(bad).is_err(),
            "expected '{bad}' to be rejected"
        );
    }
}

#[test]
fn test_content_disposition_for_job_attachment() {
    for inline_name in [
        "jd.pdf",
        "JD.PDF",
        "notes.txt",
        "summary.md",
        "chart.png",
        "photo.jpg",
        "pic.jpeg",
        "img.webp",
    ] {
        let (_mime, disposition) = content_disposition_for_job_attachment(inline_name);
        assert_eq!(
            disposition, "inline",
            "expected inline disposition for {inline_name}"
        );
    }

    for attachment_name in ["role.docx", "legacy.doc", "unknown.bin", "no_ext"] {
        let (_mime, disposition) = content_disposition_for_job_attachment(attachment_name);
        assert_eq!(
            disposition, "attachment",
            "expected attachment disposition for {attachment_name}"
        );
    }
}

#[test]
fn test_job_attachments_db_crud() -> Result<()> {
    let db = Database::open_in_memory()?;
    let (_client_id, job_id) = create_test_client_and_job(&db, "CRUD Corp", "Rust Engineer")?;

    let first = db.add_job_attachment(
        &job_id,
        "first_jd.pdf",
        "/fake/managed/first_jd.pdf",
        Some(1024),
        Some("application/pdf"),
    )?;
    let second = db.add_job_attachment(
        &job_id,
        "second_jd.md",
        "/fake/managed/second_jd.md",
        Some(2048),
        Some("text/markdown; charset=utf-8"),
    )?;

    // list_job_attachments orders by uploaded_at DESC, id DESC
    let listed = db.list_job_attachments(&job_id)?;
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].id, second.id);
    assert_eq!(listed[1].id, first.id);

    // get_job_attachment
    let fetched = db
        .get_job_attachment(&first.id)?
        .expect("attachment should exist");
    assert_eq!(fetched.file_name, "first_jd.pdf");
    assert_eq!(fetched.file_size, Some(1024));
    assert!(db.get_job_attachment("missing-id")?.is_none());

    // delete_job_attachment returns file_path and errors when missing
    let deleted_path = db.delete_job_attachment(&first.id)?;
    assert_eq!(deleted_path, "/fake/managed/first_jd.pdf");
    assert!(db.get_job_attachment(&first.id)?.is_none());
    assert!(db.delete_job_attachment(&first.id).is_err());

    Ok(())
}

#[test]
fn test_attach_job_file_from_path_copies_into_managed_storage() -> Result<()> {
    let db = Database::open_in_memory()?;
    let (_client_id, job_id) = create_test_client_and_job(&db, "Attach Corp", "Staff Engineer")?;

    let tmp_dir = tempfile::tempdir()?;
    let src_path = tmp_dir.path().join("staff_jd.md");
    let content = b"# Staff Engineer\nBuild reliable systems.";
    fs::write(&src_path, content)?;

    let mut cleanup = CleanupGuard::new();
    let attachment = attach_job_file_from_path(&db, &job_id, &src_path, Some("Staff JD.md"))?;
    let stored_path = PathBuf::from(&attachment.file_path);
    cleanup.track(stored_path.clone());

    let storage_dir = get_job_description_storage_dir()?.canonicalize()?;
    let canonical_stored = stored_path.canonicalize()?;
    assert!(
        canonical_stored.starts_with(&storage_dir),
        "stored file should live inside managed storage dir"
    );
    assert_eq!(attachment.file_name, "Staff JD.md");
    assert_eq!(
        attachment.mime_type.as_deref(),
        Some("text/markdown; charset=utf-8")
    );
    assert_eq!(attachment.file_size, Some(content.len() as i64));
    assert_eq!(fs::read(&stored_path)?, content);

    Ok(())
}

#[test]
fn test_cascade_cleanup_on_delete_attachment_job_and_client() -> Result<()> {
    let db = Database::open_in_memory()?;
    let tmp_dir = tempfile::tempdir()?;
    let mut cleanup = CleanupGuard::new();

    // 1. ats::delete_job_attachment removes its stored file
    let (client_id, job_id) = create_test_client_and_job(&db, "Cascade Corp", "Backend Eng")?;
    let src_a = tmp_dir.path().join("a.txt");
    fs::write(&src_a, "attachment a")?;
    let att_a = attach_job_file_from_path(&db, &job_id, &src_a, None)?;
    cleanup.track(PathBuf::from(&att_a.file_path));
    assert!(Path::new(&att_a.file_path).exists());

    ats::delete_job_attachment(&db, &att_a.id).map_err(|e| anyhow::anyhow!(e))?;
    assert!(
        Path::new(&att_a.file_path).exists(),
        "ats::delete_job_attachment should retain stored file during tombstone window"
    );

    // 2. ats::delete_job retains stored JD file on disk during tombstone window
    let src_b = tmp_dir.path().join("b.txt");
    fs::write(&src_b, "attachment b")?;
    let att_b = attach_job_file_from_path(&db, &job_id, &src_b, None)?;
    cleanup.track(PathBuf::from(&att_b.file_path));
    assert!(Path::new(&att_b.file_path).exists());

    ats::delete_job(&db, &job_id).map_err(|e| anyhow::anyhow!(e))?;
    assert!(
        Path::new(&att_b.file_path).exists(),
        "ats::delete_job should retain stored JD file during tombstone window"
    );

    // 3. ats::delete_client removes stored JD files for its jobs on disk
    let job2 = db.create_job(&NewJob {
        client_id: client_id.clone(),
        title: "Frontend Eng".to_string(),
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
    })?;
    let src_c = tmp_dir.path().join("c.txt");
    fs::write(&src_c, "attachment c")?;
    let att_c = attach_job_file_from_path(&db, &job2.id, &src_c, None)?;
    cleanup.track(PathBuf::from(&att_c.file_path));
    assert!(Path::new(&att_c.file_path).exists());

    ats::delete_client(&db, &client_id).map_err(|e| anyhow::anyhow!(e))?;
    assert!(
        Path::new(&att_c.file_path).exists(),
        "ats::delete_client should retain stored JD files during tombstone window"
    );

    Ok(())
}

#[test]
fn test_delete_stored_job_files_refuses_outside_storage_dir() -> Result<()> {
    let tmp_dir = tempfile::tempdir()?;
    let outside_file = tmp_dir.path().join("outside_jd.txt");
    fs::write(&outside_file, "do not delete")?;

    delete_stored_job_files(&[outside_file.to_string_lossy().into_owned()]);
    assert!(
        outside_file.exists(),
        "delete_stored_job_files must not delete files outside managed storage"
    );

    Ok(())
}

#[test]
fn test_submit_candidate_to_job_rejects_invalid_ratings() -> Result<()> {
    let db = Database::open_in_memory()?;
    let (_client_id, job_id) = create_test_client_and_job(&db, "Rating Corp", "Backend Eng")?;

    for invalid_rating in [Some(0), Some(6)] {
        let err = db
            .submit_candidate_to_job(&NewJobApplication {
                job_id: job_id.clone(),
                candidate_profile_id: "non-existent".to_string(),
                current_stage_id: None,
                stage_position: None,
                rating: invalid_rating,
                status: None,
            })
            .expect_err("expected invalid rating to be rejected");
        assert!(
            err.to_string().contains("Rating must be between 1 and 5"),
            "unexpected error for rating {invalid_rating:?}: {err}"
        );
    }

    Ok(())
}

#[test]
fn test_attach_job_files_from_paths_attaches_valid_batch() -> Result<()> {
    let db = Database::open_in_memory()?;
    let (_client_id, job_id) = create_test_client_and_job(&db, "Batch Corp", "Platform Eng")?;

    let tmp_dir = tempfile::tempdir()?;
    let src_one = tmp_dir.path().join("one.txt");
    let src_two = tmp_dir.path().join("two.md");
    fs::write(&src_one, b"first file")?;
    fs::write(&src_two, b"# second file")?;

    let mut cleanup = CleanupGuard::new();
    let attached = attach_job_files_from_paths(
        &db,
        &job_id,
        &[
            (src_one, "one.txt".to_string()),
            (src_two, "two.md".to_string()),
        ],
    )?;
    for att in &attached {
        cleanup.track(PathBuf::from(&att.file_path));
        assert!(Path::new(&att.file_path).exists());
    }

    assert_eq!(attached.len(), 2);
    assert_eq!(attached[0].file_name, "one.txt");
    assert_eq!(attached[1].file_name, "two.md");
    assert_eq!(db.list_job_attachments(&job_id)?.len(), 2);

    Ok(())
}

#[test]
fn test_attach_job_files_from_paths_rolls_back_on_error() -> Result<()> {
    let db = Database::open_in_memory()?;
    let (_client_id, job_id) = create_test_client_and_job(&db, "Rollback Corp", "SRE")?;

    let tmp_dir = tempfile::tempdir()?;
    let unique_name = format!("rollback_{}.txt", uuid::Uuid::new_v4());
    let src_valid = tmp_dir.path().join(&unique_name);
    fs::write(&src_valid, b"should be rolled back")?;
    let src_disallowed = tmp_dir.path().join("bad.exe");
    fs::write(&src_disallowed, b"not allowed")?;

    let storage_dir = get_job_description_storage_dir()?;

    let err = attach_job_files_from_paths(
        &db,
        &job_id,
        &[
            (src_valid, unique_name.clone()),
            (src_disallowed, "bad.exe".to_string()),
        ],
    )
    .expect_err("expected batch with disallowed extension to fail");
    assert!(!err.to_string().is_empty());

    assert!(
        db.list_job_attachments(&job_id)?.is_empty(),
        "first inserted DB row should be rolled back"
    );

    let leaked: Vec<PathBuf> = fs::read_dir(&storage_dir)?
        .filter_map(|e| e.ok().map(|entry| entry.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(&unique_name))
        })
        .collect();
    assert!(
        leaked.is_empty(),
        "stored file from first attachment should be deleted on rollback, found: {leaked:?}"
    );

    Ok(())
}
