use super::paths::normalize_sha256;
use super::*;
use crate::db::Database;
use crate::models::{NewCandidateProfile, NewClient, NewJob};
use rusqlite::params;
use std::fs;

fn seed_fixture(db: &Database) -> (String, String, String, String) {
    let client = db
        .create_client(&NewClient {
            name: "Acme Corp".to_string(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            notes: None,
            fee_percentage: None,
        })
        .unwrap();
    let job = db
        .create_job(&NewJob {
            client_id: client.id.clone(),
            title: "Rust Engineer".to_string(),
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
    let candidate = db
        .create_candidate_profile(&NewCandidateProfile {
            first_name: "Ada".to_string(),
            last_name: "Lovelace".to_string(),
            email: Some("ada@example.com".to_string()),
            phone: None,
            linkedin_url: None,
            current_company: None,
            current_title: None,
            location: None,
            highest_education: None,
            educations_json: None,
            total_experience_years: None,
            experiences_json: None,
            additional_links_json: None,
            certifications_json: None,
            languages_json: None,
            source: None,
            tags: None,
            notes: None,
        })
        .unwrap();
    let resume = db
        .add_resume(
            &candidate.id,
            "ada_cv.pdf",
            "/tmp/ada_cv.pdf",
            Some(1024),
            Some("rust"),
        )
        .unwrap();
    let attachment = db
        .add_job_attachment(
            &job.id,
            "jd.docx",
            "/tmp/jd.docx",
            Some(2048),
            Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
        )
        .unwrap();
    (candidate.id, job.id, resume.id, attachment.id)
}

#[test]
fn compute_sha256_matches_known_vectors() {
    assert_eq!(
        compute_bytes_sha256(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        compute_bytes_sha256(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sample.bin");
    let payload = vec![0x42u8; 200_000];
    fs::write(&file, &payload).unwrap();
    assert_eq!(
        compute_file_sha256(&file).unwrap(),
        compute_bytes_sha256(&payload)
    );
}

#[test]
fn list_and_summary_cover_all_locations() {
    let db = Database::open_in_memory().unwrap();
    let (_, _, resume_id, attachment_id) = seed_fixture(&db);

    // Initially both are local-only.
    let items = db.list_storage_items(None, None).unwrap();
    assert_eq!(items.len(), 2);
    let summary = db.get_storage_summary().unwrap();
    assert_eq!(
        summary,
        StorageSummary {
            local_bytes: 3072,
            server_bytes: 0,
            local_only_count: 2,
            server_only_count: 0,
            both_count: 0,
            pending_count: 0,
            total_count: 2,
        }
    );

    let resume_item = items.iter().find(|i| i.id == resume_id).unwrap();
    assert_eq!(resume_item.kind, FileKind::Resume);
    assert_eq!(resume_item.parent_label, "Ada Lovelace");
    assert_eq!(resume_item.mime_type.as_deref(), Some("application/pdf"));

    let att_item = items.iter().find(|i| i.id == attachment_id).unwrap();
    assert_eq!(att_item.kind, FileKind::JobAttachment);
    assert_eq!(att_item.parent_label, "Rust Engineer");

    // Mark resume pending upload, attachment uploaded (Both).
    let hash_a = compute_bytes_sha256(b"resume");
    let hash_b = compute_bytes_sha256(b"jd");
    db.mark_file_pending_upload(FileKind::Resume, &resume_id, &hash_a)
        .unwrap();
    db.mark_file_uploaded(
        FileKind::JobAttachment,
        &attachment_id,
        &hash_b,
        "2026-12-24T10:00:00Z",
    )
    .unwrap();

    let pending_only = db
        .list_storage_items(None, Some(StorageLocation::Pending))
        .unwrap();
    assert_eq!(pending_only.len(), 1);
    assert_eq!(pending_only[0].id, resume_id);

    let both_only = db
        .list_storage_items(Some(FileKind::JobAttachment), Some(StorageLocation::Both))
        .unwrap();
    assert_eq!(both_only.len(), 1);
    assert_eq!(both_only[0].id, attachment_id);

    let summary = db.get_storage_summary().unwrap();
    assert_eq!(summary.local_bytes, 3072);
    assert_eq!(summary.server_bytes, 2048);
    assert_eq!(summary.pending_count, 1);
    assert_eq!(summary.both_count, 1);
    assert_eq!(summary.local_only_count, 0);
    assert_eq!(summary.server_only_count, 0);
    assert_eq!(summary.total_count, 2);

    // Remove local copy of verified attachment -> Server-only.
    db.mark_file_local_removed(FileKind::JobAttachment, &attachment_id)
        .unwrap();
    let summary = db.get_storage_summary().unwrap();
    assert_eq!(summary.local_bytes, 1024);
    assert_eq!(summary.server_bytes, 2048);
    assert_eq!(summary.server_only_count, 1);
    assert_eq!(summary.both_count, 0);

    // Re-materialize local copy -> Both again.
    db.mark_file_local_present(
        FileKind::JobAttachment,
        &attachment_id,
        "/tmp/restored_jd.docx",
        2048,
        &hash_b,
    )
    .unwrap();
    let restored = db
        .list_storage_items(Some(FileKind::JobAttachment), Some(StorageLocation::Both))
        .unwrap();
    assert_eq!(restored.len(), 1);
    assert!(restored[0].has_local);
    assert!(restored[0].has_remote);
}

#[test]
fn last_copy_guards_prevent_data_loss() {
    let db = Database::open_in_memory().unwrap();
    let (_, _, resume_id, attachment_id) = seed_fixture(&db);

    // Cannot remove local copy when no remote copy exists.
    let err = db
        .mark_file_local_removed(FileKind::Resume, &resume_id)
        .unwrap_err();
    assert!(err.to_string().contains("no remote copy"), "{err}");

    // Cannot remove local copy when has_remote=1 but sha256 / remote_verified_at missing.
    {
        let conn = db.write_conn();
        conn.execute(
            "UPDATE candidate_resumes SET has_remote = 1, sha256 = NULL, remote_verified_at = NULL WHERE id = ?1",
            params![&resume_id],
        )
        .unwrap();
    }
    let err = db
        .mark_file_local_removed(FileKind::Resume, &resume_id)
        .unwrap_err();
    assert!(err.to_string().contains("not verified"), "{err}");

    // Verify attachment remotely, remove local copy, then removing remote copy must fail.
    let hash = compute_bytes_sha256(b"jd");
    db.mark_file_uploaded(
        FileKind::JobAttachment,
        &attachment_id,
        &hash,
        "2026-12-24T10:00:00Z",
    )
    .unwrap();
    db.mark_file_local_removed(FileKind::JobAttachment, &attachment_id)
        .unwrap();
    let err = db
        .mark_file_remote_removed(FileKind::JobAttachment, &attachment_id)
        .unwrap_err();
    assert!(err.to_string().contains("no local copy"), "{err}");

    // Restore local copy, then removing remote copy succeeds.
    db.mark_file_local_present(
        FileKind::JobAttachment,
        &attachment_id,
        "/tmp/jd.docx",
        2048,
        &hash,
    )
    .unwrap();
    db.mark_file_remote_removed(FileKind::JobAttachment, &attachment_id)
        .unwrap();
    let item = db
        .list_storage_items(Some(FileKind::JobAttachment), Some(StorageLocation::Local))
        .unwrap();
    assert_eq!(item.len(), 1);
    assert!(!item[0].has_remote);
    assert!(item[0].remote_verified_at.is_none());
}

#[test]
fn sync_seq_reset_only_for_remote_availability_changes() {
    let db = Database::open_in_memory().unwrap();
    let (_, _, resume_id, _) = seed_fixture(&db);
    let hash = compute_bytes_sha256(b"resume");

    let read_seq = |db: &Database, id: &str| -> i64 {
        db.read_conn()
            .query_row(
                "SELECT sync_seq FROM candidate_resumes WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .unwrap()
    };

    // Pretend row is already synced at seq 42 with matching sha256.
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET sha256 = ?1, sync_seq = 42 WHERE id = ?2",
            params![&hash, &resume_id],
        )
        .unwrap();

    // mark_file_pending_upload with unchanged sha256 is device-local -> sync_seq stays 42.
    db.mark_file_pending_upload(FileKind::Resume, &resume_id, &hash)
        .unwrap();
    assert_eq!(read_seq(&db, &resume_id), 42);

    // mark_file_pending_upload with changed sha256 mutates a synced column -> sync_seq resets to 0.
    let other_hash = compute_bytes_sha256(b"resume-v2");
    db.mark_file_pending_upload(FileKind::Resume, &resume_id, &other_hash)
        .unwrap();
    assert_eq!(read_seq(&db, &resume_id), 0);

    // mark_file_uploaded updates remote availability -> sync_seq resets to 0.
    db.mark_file_uploaded(FileKind::Resume, &resume_id, &hash, "2026-12-26T00:00:00Z")
        .unwrap();
    assert_eq!(read_seq(&db, &resume_id), 0);

    // Bump seq again and verify mark_file_local_removed stays device-local.
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET sync_seq = 50 WHERE id = ?1",
            params![&resume_id],
        )
        .unwrap();
    db.mark_file_local_removed(FileKind::Resume, &resume_id)
        .unwrap();
    assert_eq!(read_seq(&db, &resume_id), 50);

    // mark_file_local_present with unchanged file_size and sha256 stays device-local.
    db.mark_file_local_present(FileKind::Resume, &resume_id, "/tmp/ada_cv.pdf", 1024, &hash)
        .unwrap();
    assert_eq!(read_seq(&db, &resume_id), 50);

    // mark_file_local_present with changed file_size resets sync_seq to 0.
    db.mark_file_local_present(FileKind::Resume, &resume_id, "/tmp/ada_cv.pdf", 2048, &hash)
        .unwrap();
    assert_eq!(read_seq(&db, &resume_id), 0);

    // mark_file_remote_removed updates remote availability -> sync_seq resets to 0.
    db.mark_file_remote_removed(FileKind::Resume, &resume_id)
        .unwrap();
    assert_eq!(read_seq(&db, &resume_id), 0);

    // Bump seq and verify mark_file_server_stored sets flags & resets sync_seq to 0.
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET sync_seq = 77 WHERE id = ?1",
            params![&resume_id],
        )
        .unwrap();
    db.mark_file_server_stored(FileKind::Resume, &resume_id, &hash, "2026-12-26T01:00:00Z")
        .unwrap();
    assert_eq!(read_seq(&db, &resume_id), 0);
    let items = db
        .list_storage_items(Some(FileKind::Resume), Some(StorageLocation::Server))
        .unwrap();
    assert_eq!(items.len(), 1);
    assert!(!items[0].has_local);
    assert!(items[0].has_remote);
    assert!(!items[0].pending_upload);
}

#[test]
fn storage_blob_path_and_resolve_work() {
    let dir = tempfile::tempdir().unwrap();
    let resume_path = storage_blob_path(dir.path(), FileKind::Resume, "abc-123", "../Jane Doe.pdf");
    assert_eq!(resume_path, dir.path().join("abc-123_Jane_Doe.pdf"));

    let att_path = storage_blob_path(
        dir.path(),
        FileKind::JobAttachment,
        "def-456",
        "../Backend (v2).docx",
    );
    assert_eq!(att_path, dir.path().join("def-456_Backend (v2).docx"));

    let fallback = dir.path().join("legacy.pdf");
    assert_eq!(
        resolve_stored_blob_path(
            dir.path(),
            FileKind::Resume,
            "abc-123",
            "../Jane Doe.pdf",
            &fallback
        ),
        fallback
    );

    fs::write(&resume_path, b"pdf-bytes").unwrap();
    assert_eq!(
        resolve_stored_blob_path(
            dir.path(),
            FileKind::Resume,
            "abc-123",
            "../Jane Doe.pdf",
            &fallback
        ),
        resume_path
    );
}

#[test]
fn audit_storage_reports_present_missing_mismatches_orphans_and_ignores_dotfiles() {
    let db = Database::open_in_memory().unwrap();
    let (candidate_id, job_id, resume_present_id, att_missing_id) = seed_fixture(&db);

    let resume_dir = tempfile::tempdir().unwrap();
    let att_dir = tempfile::tempdir().unwrap();

    // 1. Present resume (valid size & sha256)
    let present_bytes = b"valid resume bytes";
    let present_sha = compute_bytes_sha256(present_bytes);
    let present_path = storage_blob_path(
        resume_dir.path(),
        FileKind::Resume,
        &resume_present_id,
        "ada_cv.pdf",
    );
    fs::write(&present_path, present_bytes).unwrap();
    db.mark_file_local_present(
        FileKind::Resume,
        &resume_present_id,
        &present_path.to_string_lossy(),
        present_bytes.len() as i64,
        &present_sha,
    )
    .unwrap();

    // 2. Missing job attachment (att_missing_id points to nonexistent /tmp/jd.docx)

    // 3. Size mismatch resume
    let resume_size_bad = db
        .add_resume(
            &candidate_id,
            "size_bad.pdf",
            "/tmp/size_bad.pdf",
            Some(50),
            None,
        )
        .unwrap();
    let size_bad_bytes = b"short";
    let size_bad_path = storage_blob_path(
        resume_dir.path(),
        FileKind::Resume,
        &resume_size_bad.id,
        "size_bad.pdf",
    );
    fs::write(&size_bad_path, size_bad_bytes).unwrap();
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET file_path = ?1, file_size = 50, sha256 = ?2 WHERE id = ?3",
            params![
                size_bad_path.to_string_lossy().as_ref(),
                compute_bytes_sha256(size_bad_bytes),
                &resume_size_bad.id
            ],
        )
        .unwrap();

    // 4. SHA-256 mismatch job attachment (matching size, wrong hash)
    let att_sha_bad = db
        .add_job_attachment(&job_id, "sha_bad.pdf", "/tmp/sha_bad.pdf", Some(10), None)
        .unwrap();
    let sha_bad_bytes = b"0123456789";
    let wrong_sha = compute_bytes_sha256(b"abcdefghij");
    let sha_bad_path = storage_blob_path(
        att_dir.path(),
        FileKind::JobAttachment,
        &att_sha_bad.id,
        "sha_bad.pdf",
    );
    fs::write(&sha_bad_path, sha_bad_bytes).unwrap();
    db.mark_file_local_present(
        FileKind::JobAttachment,
        &att_sha_bad.id,
        &sha_bad_path.to_string_lossy(),
        sha_bad_bytes.len() as i64,
        &wrong_sha,
    )
    .unwrap();

    // 5. Orphaned regular files + dotfiles & subdirectories to ignore
    fs::write(resume_dir.path().join("orphan_cv.pdf"), b"orphan").unwrap();
    fs::write(att_dir.path().join("orphan_jd.pdf"), b"orphan2").unwrap();
    fs::write(resume_dir.path().join(".upload-123.tmp"), b"tmp").unwrap();
    fs::write(att_dir.path().join(".download-456.tmp"), b"tmp").unwrap();
    fs::create_dir(resume_dir.path().join("subdir")).unwrap();
    fs::write(
        resume_dir.path().join("subdir").join("nested.pdf"),
        b"nested",
    )
    .unwrap();

    let report = db
        .audit_storage(StorageAuditScope::Local, resume_dir.path(), att_dir.path())
        .unwrap();

    assert_eq!(report.scope, StorageAuditScope::Local);
    assert_eq!(report.present_count, 1);
    assert_eq!(report.missing_count, 1);
    assert_eq!(report.mismatch_count, 2);
    assert_eq!(report.orphaned_count, 2);
    assert_eq!(report.entries.len(), 3);

    let missing = report
        .entries
        .iter()
        .find(|e| e.id == att_missing_id)
        .unwrap();
    assert_eq!(missing.status, StorageAuditStatus::Missing);
    assert_eq!(missing.actual_size, None);

    let size_bad = report
        .entries
        .iter()
        .find(|e| e.id == resume_size_bad.id)
        .unwrap();
    assert_eq!(size_bad.status, StorageAuditStatus::SizeMismatch);
    assert_eq!(size_bad.expected_size, 50);
    assert_eq!(size_bad.actual_size, Some(5));
    assert_eq!(size_bad.actual_sha256, None);

    let sha_bad = report
        .entries
        .iter()
        .find(|e| e.id == att_sha_bad.id)
        .unwrap();
    assert_eq!(sha_bad.status, StorageAuditStatus::Sha256Mismatch);
    assert_eq!(sha_bad.expected_size, 10);
    assert_eq!(sha_bad.actual_size, Some(10));
    assert_eq!(
        sha_bad.actual_sha256.as_deref(),
        Some(compute_bytes_sha256(sha_bad_bytes).as_str())
    );

    let orphan_names: Vec<&str> = report
        .orphaned_files
        .iter()
        .map(|o| o.file_name.as_str())
        .collect();
    assert_eq!(orphan_names, vec!["orphan_jd.pdf", "orphan_cv.pdf"]);
}

#[test]
fn get_storage_item_and_soft_deleted_parent_fallback() {
    let db = Database::open_in_memory().unwrap();
    let (candidate_id, job_id, resume_id, attachment_id) = seed_fixture(&db);

    let resume = db
        .get_storage_item(FileKind::Resume, &resume_id)
        .unwrap()
        .unwrap();
    assert_eq!(resume.parent_label, "Ada Lovelace");

    let attachment = db
        .get_storage_item(FileKind::JobAttachment, &attachment_id)
        .unwrap()
        .unwrap();
    assert_eq!(attachment.parent_label, "Rust Engineer");

    assert!(db
        .get_storage_item(FileKind::Resume, "nonexistent")
        .unwrap()
        .is_none());

    // Soft-delete parents -> parent_label falls back to parent_id in get/list/audit.
    {
        let conn = db.write_conn();
        conn.execute(
            "UPDATE candidate_profiles SET deleted_at = '2026-12-26T00:00:00Z' WHERE id = ?1",
            params![&candidate_id],
        )
        .unwrap();
        conn.execute(
            "UPDATE jobs SET deleted_at = '2026-12-26T00:00:00Z' WHERE id = ?1",
            params![&job_id],
        )
        .unwrap();
    }
    assert_eq!(
        db.get_storage_item(FileKind::Resume, &resume_id)
            .unwrap()
            .unwrap()
            .parent_label,
        candidate_id
    );
    assert_eq!(
        db.get_storage_item(FileKind::JobAttachment, &attachment_id)
            .unwrap()
            .unwrap()
            .parent_label,
        job_id
    );

    let list = db.list_storage_items(None, None).unwrap();
    assert_eq!(
        list.iter()
            .find(|i| i.id == resume_id)
            .unwrap()
            .parent_label,
        candidate_id
    );
    assert_eq!(
        list.iter()
            .find(|i| i.id == attachment_id)
            .unwrap()
            .parent_label,
        job_id
    );

    let resume_dir = tempfile::tempdir().unwrap();
    let att_dir = tempfile::tempdir().unwrap();
    let report = db
        .audit_storage(StorageAuditScope::Local, resume_dir.path(), att_dir.path())
        .unwrap();
    assert_eq!(
        report
            .entries
            .iter()
            .find(|e| e.id == resume_id)
            .unwrap()
            .parent_label,
        candidate_id
    );
    assert_eq!(
        report
            .entries
            .iter()
            .find(|e| e.id == attachment_id)
            .unwrap()
            .parent_label,
        job_id
    );

    // Soft-deleted file itself returns None.
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET deleted_at = '2026-12-26T00:00:00Z' WHERE id = ?1",
            params![&resume_id],
        )
        .unwrap();
    assert!(db
        .get_storage_item(FileKind::Resume, &resume_id)
        .unwrap()
        .is_none());
}

#[test]
fn device_local_mutations_do_not_bump_updated_at_without_synced_change() {
    let db = Database::open_in_memory().unwrap();
    let (_, _, resume_id, _) = seed_fixture(&db);
    let hash = compute_bytes_sha256(b"resume");

    let read_updated_and_seq = |db: &Database, id: &str| -> (String, i64) {
        db.read_conn()
            .query_row(
                "SELECT updated_at, sync_seq FROM candidate_resumes WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    };

    let sentinel = "2020-01-01T00:00:00.000000Z";
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET sha256 = ?1, file_size = 1024, has_remote = 1, remote_verified_at = '2026-12-26T00:00:00Z', updated_at = ?2, sync_seq = 42 WHERE id = ?3",
            params![&hash, sentinel, &resume_id],
        )
        .unwrap();

    db.mark_file_pending_upload(FileKind::Resume, &resume_id, &hash)
        .unwrap();
    assert_eq!(
        read_updated_and_seq(&db, &resume_id),
        (sentinel.to_string(), 42)
    );

    db.mark_file_local_removed(FileKind::Resume, &resume_id)
        .unwrap();
    assert_eq!(
        read_updated_and_seq(&db, &resume_id),
        (sentinel.to_string(), 42)
    );

    db.mark_file_local_present(FileKind::Resume, &resume_id, "/tmp/ada_cv.pdf", 1024, &hash)
        .unwrap();
    assert_eq!(
        read_updated_and_seq(&db, &resume_id),
        (sentinel.to_string(), 42)
    );
}

#[test]
fn storage_mark_methods_do_not_mask_sqlite_errors_as_not_found() {
    let db = Database::open_in_memory().unwrap();
    let (_, _, resume_id, _) = seed_fixture(&db);
    db.write_conn()
        .execute_batch("DROP TABLE candidate_resumes;")
        .unwrap();

    let err_local = db
        .mark_file_local_removed(FileKind::Resume, &resume_id)
        .unwrap_err();
    assert!(
        !err_local.to_string().contains("not found"),
        "expected sqlite error, got: {err_local}"
    );
    let err_remote = db
        .mark_file_remote_removed(FileKind::Resume, &resume_id)
        .unwrap_err();
    assert!(
        !err_remote.to_string().contains("not found"),
        "expected sqlite error, got: {err_remote}"
    );
    let err_pending = db
        .mark_file_pending_upload(FileKind::Resume, &resume_id, &compute_bytes_sha256(b"x"))
        .unwrap_err();
    assert!(
        !err_pending.to_string().contains("not found"),
        "expected sqlite error, got: {err_pending}"
    );
    let err_present = db
        .mark_file_local_present(
            FileKind::Resume,
            &resume_id,
            "/tmp/x.pdf",
            1,
            &compute_bytes_sha256(b"x"),
        )
        .unwrap_err();
    assert!(
        !err_present.to_string().contains("not found"),
        "expected sqlite error, got: {err_present}"
    );
}

#[cfg(unix)]
#[test]
fn audit_storage_orphan_scan_handles_symlinks_consistently() {
    use std::os::unix::fs::symlink;

    let db = Database::open_in_memory().unwrap();
    let external_dir = tempfile::tempdir().unwrap();
    let resume_dir = tempfile::tempdir().unwrap();
    let att_dir = tempfile::tempdir().unwrap();

    let target_file = external_dir.path().join("linked.pdf");
    fs::write(&target_file, b"symlinked bytes").unwrap();
    let target_sub = external_dir.path().join("sub");
    fs::create_dir(&target_sub).unwrap();

    symlink(&target_file, resume_dir.path().join("orphan_link.pdf")).unwrap();
    symlink(&target_sub, resume_dir.path().join("dir_link")).unwrap();
    symlink(
        external_dir.path().join("missing.pdf"),
        resume_dir.path().join("broken_link.pdf"),
    )
    .unwrap();

    let report = db
        .audit_storage(StorageAuditScope::Local, resume_dir.path(), att_dir.path())
        .unwrap();

    assert_eq!(report.orphaned_count, 0);
    assert!(report.orphaned_files.is_empty());
}

#[test]
fn delete_orphaned_storage_files_respects_dry_run_and_removes_unreferenced() {
    let db = Database::open_in_memory().unwrap();
    let resume_dir = tempfile::tempdir().unwrap();
    let att_dir = tempfile::tempdir().unwrap();

    let orphan_resume = resume_dir.path().join("orphan_cv.pdf");
    let orphan_att = att_dir.path().join("orphan_jd.docx");
    fs::write(&orphan_resume, b"orphan resume").unwrap();
    fs::write(&orphan_att, b"orphan jd").unwrap();

    let targets = vec![
        OrphanFileTarget {
            kind: FileKind::Resume,
            file_name: "orphan_cv.pdf".to_string(),
        },
        OrphanFileTarget {
            kind: FileKind::JobAttachment,
            file_name: "orphan_jd.docx".to_string(),
        },
        OrphanFileTarget {
            kind: FileKind::Resume,
            file_name: "already_gone.pdf".to_string(),
        },
    ];

    let dry_report = db
        .delete_orphaned_storage_files(
            StorageAuditScope::Local,
            resume_dir.path(),
            att_dir.path(),
            &targets,
            true,
        )
        .unwrap();
    assert_eq!(dry_report.scope, StorageAuditScope::Local);
    assert_eq!(dry_report.deleted_count, 0);
    assert_eq!(dry_report.skipped_count, 3);
    assert_eq!(dry_report.failed_count, 0);
    assert!(orphan_resume.exists());
    assert!(orphan_att.exists());
    assert!(dry_report
        .entries
        .iter()
        .all(|e| e.outcome == StorageRepairOutcome::Skipped));
    assert!(dry_report.entries[0]
        .reason
        .as_deref()
        .unwrap()
        .contains("Dry run"));

    let real_report = db
        .delete_orphaned_storage_files(
            StorageAuditScope::Local,
            resume_dir.path(),
            att_dir.path(),
            &targets,
            false,
        )
        .unwrap();
    assert_eq!(real_report.deleted_count, 2);
    assert_eq!(real_report.skipped_count, 1);
    assert_eq!(real_report.failed_count, 0);
    assert!(!orphan_resume.exists());
    assert!(!orphan_att.exists());
    assert_eq!(
        real_report.entries[0].outcome,
        StorageRepairOutcome::Repaired
    );
    assert_eq!(
        real_report.entries[1].outcome,
        StorageRepairOutcome::Repaired
    );
    assert_eq!(
        real_report.entries[2].outcome,
        StorageRepairOutcome::Skipped
    );
}

#[test]
fn delete_orphaned_storage_files_refuses_active_db_references() {
    let db = Database::open_in_memory().unwrap();
    let (_, _, resume_id, att_id) = seed_fixture(&db);
    let resume_dir = tempfile::tempdir().unwrap();
    let att_dir = tempfile::tempdir().unwrap();

    let resume_bytes = b"active resume";
    let resume_sha = compute_bytes_sha256(resume_bytes);
    let resume_path = storage_blob_path(
        resume_dir.path(),
        FileKind::Resume,
        &resume_id,
        "ada_cv.pdf",
    );
    fs::write(&resume_path, resume_bytes).unwrap();
    db.mark_file_local_present(
        FileKind::Resume,
        &resume_id,
        &resume_path.to_string_lossy(),
        resume_bytes.len() as i64,
        &resume_sha,
    )
    .unwrap();

    // Also verify an active record whose has_local/has_remote flag is 0 for the audited scope
    // is still protected from deletion.
    let att_bytes = b"active jd with has_local=0";
    let att_path = storage_blob_path(att_dir.path(), FileKind::JobAttachment, &att_id, "jd.docx");
    fs::write(&att_path, att_bytes).unwrap();
    db.write_conn()
        .execute(
            "UPDATE job_attachments SET file_path = ?1, has_local = 0, has_remote = 1 WHERE id = ?2",
            params![att_path.to_string_lossy().as_ref(), &att_id],
        )
        .unwrap();

    let targets = vec![
        OrphanFileTarget {
            kind: FileKind::Resume,
            file_name: resume_path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned(),
        },
        OrphanFileTarget {
            kind: FileKind::JobAttachment,
            file_name: att_path.file_name().unwrap().to_string_lossy().into_owned(),
        },
    ];

    let report = db
        .delete_orphaned_storage_files(
            StorageAuditScope::Local,
            resume_dir.path(),
            att_dir.path(),
            &targets,
            false,
        )
        .unwrap();

    assert_eq!(report.deleted_count, 0);
    assert_eq!(report.skipped_count, 2);
    assert_eq!(report.failed_count, 0);
    assert!(resume_path.exists());
    assert!(att_path.exists());
    assert!(report
        .entries
        .iter()
        .all(|e| e.reason.as_deref().unwrap().contains("referenced")));
}

#[test]
fn delete_orphaned_storage_files_rejects_dotfiles_traversal_and_subdirs() {
    let db = Database::open_in_memory().unwrap();
    let resume_dir = tempfile::tempdir().unwrap();
    let att_dir = tempfile::tempdir().unwrap();
    let outside_dir = tempfile::tempdir().unwrap();

    fs::write(resume_dir.path().join(".hidden.tmp"), b"hidden").unwrap();
    fs::create_dir(resume_dir.path().join("subdir")).unwrap();
    fs::write(
        resume_dir.path().join("subdir").join("nested.pdf"),
        b"nested",
    )
    .unwrap();
    fs::write(outside_dir.path().join("secret.pdf"), b"secret").unwrap();

    let targets = vec![
        OrphanFileTarget {
            kind: FileKind::Resume,
            file_name: "".to_string(),
        },
        OrphanFileTarget {
            kind: FileKind::Resume,
            file_name: ".hidden.tmp".to_string(),
        },
        OrphanFileTarget {
            kind: FileKind::Resume,
            file_name: "../secret.pdf".to_string(),
        },
        OrphanFileTarget {
            kind: FileKind::Resume,
            file_name: "subdir/nested.pdf".to_string(),
        },
        OrphanFileTarget {
            kind: FileKind::Resume,
            file_name: "subdir\\nested.pdf".to_string(),
        },
        OrphanFileTarget {
            kind: FileKind::Resume,
            file_name: "bad\0name.pdf".to_string(),
        },
        OrphanFileTarget {
            kind: FileKind::Resume,
            file_name: "foo..bar.pdf".to_string(),
        },
        OrphanFileTarget {
            kind: FileKind::Resume,
            file_name: "subdir".to_string(),
        },
    ];

    let report = db
        .delete_orphaned_storage_files(
            StorageAuditScope::Server,
            resume_dir.path(),
            att_dir.path(),
            &targets,
            false,
        )
        .unwrap();

    assert_eq!(report.deleted_count, 0);
    assert_eq!(report.skipped_count, 0);
    assert_eq!(report.failed_count, targets.len());
    assert!(report
        .entries
        .iter()
        .all(|e| e.outcome == StorageRepairOutcome::Failed));
    assert!(resume_dir.path().join(".hidden.tmp").exists());
    assert!(resume_dir.path().join("subdir").join("nested.pdf").exists());
    assert!(outside_dir.path().join("secret.pdf").exists());
}

#[cfg(unix)]
#[test]
fn delete_orphaned_storage_files_rejects_escaping_and_active_symlinks() {
    use std::os::unix::fs::symlink;

    let db = Database::open_in_memory().unwrap();
    let (_, _, resume_id, _) = seed_fixture(&db);
    let resume_dir = tempfile::tempdir().unwrap();
    let att_dir = tempfile::tempdir().unwrap();
    let external_dir = tempfile::tempdir().unwrap();

    let external_file = external_dir.path().join("external.pdf");
    fs::write(&external_file, b"external").unwrap();
    symlink(&external_file, resume_dir.path().join("escape_link.pdf")).unwrap();

    let active_bytes = b"active";
    let active_sha = compute_bytes_sha256(active_bytes);
    let active_path = storage_blob_path(
        resume_dir.path(),
        FileKind::Resume,
        &resume_id,
        "ada_cv.pdf",
    );
    fs::write(&active_path, active_bytes).unwrap();
    db.mark_file_local_present(
        FileKind::Resume,
        &resume_id,
        &active_path.to_string_lossy(),
        active_bytes.len() as i64,
        &active_sha,
    )
    .unwrap();
    symlink(&active_path, resume_dir.path().join("active_alias.pdf")).unwrap();

    let targets = vec![
        OrphanFileTarget {
            kind: FileKind::Resume,
            file_name: "escape_link.pdf".to_string(),
        },
        OrphanFileTarget {
            kind: FileKind::Resume,
            file_name: "active_alias.pdf".to_string(),
        },
    ];

    let report = db
        .delete_orphaned_storage_files(
            StorageAuditScope::Local,
            resume_dir.path(),
            att_dir.path(),
            &targets,
            false,
        )
        .unwrap();

    assert_eq!(report.deleted_count, 0);
    assert_eq!(report.failed_count, 2);
    assert_eq!(report.skipped_count, 0);
    assert_eq!(report.entries[0].outcome, StorageRepairOutcome::Failed);
    assert!(report.entries[0]
        .reason
        .as_deref()
        .unwrap()
        .contains("not a regular file"));
    assert_eq!(report.entries[1].outcome, StorageRepairOutcome::Failed);
    assert!(report.entries[1]
        .reason
        .as_deref()
        .unwrap()
        .contains("not a regular file"));
    assert!(external_file.exists());
    assert!(resume_dir
        .path()
        .join("escape_link.pdf")
        .symlink_metadata()
        .is_ok());
    assert!(active_path.exists());
    assert!(resume_dir
        .path()
        .join("active_alias.pdf")
        .symlink_metadata()
        .is_ok());
}

#[test]
fn audit_storage_protects_other_scope_active_and_retained_tombstones() {
    let db = Database::open_in_memory().unwrap();
    let (_, _, resume_id, att_id) = seed_fixture(&db);
    let resume_dir = tempfile::tempdir().unwrap();
    let att_dir = tempfile::tempdir().unwrap();

    // Active resume with has_remote = 0 (only local) must NOT show as orphan on Server audit.
    let resume_path = storage_blob_path(
        resume_dir.path(),
        FileKind::Resume,
        &resume_id,
        "ada_cv.pdf",
    );
    fs::write(&resume_path, b"local only resume").unwrap();
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET file_path = ?1, has_local = 1, has_remote = 0 WHERE id = ?2",
            params![resume_path.to_string_lossy().as_ref(), &resume_id],
        )
        .unwrap();

    // Recently soft-deleted attachment (within 30-day retention) must NOT show as orphan.
    let att_path = storage_blob_path(att_dir.path(), FileKind::JobAttachment, &att_id, "jd.docx");
    fs::write(&att_path, b"retained tombstone").unwrap();
    let recent_ts = tombstone_retention_cutoff(5);
    db.write_conn()
        .execute(
            "UPDATE job_attachments SET file_path = ?1, deleted_at = ?2, has_local = 1, has_remote = 1 WHERE id = ?3",
            params![att_path.to_string_lossy().as_ref(), &recent_ts, &att_id],
        )
        .unwrap();

    let report = db
        .audit_storage(StorageAuditScope::Server, resume_dir.path(), att_dir.path())
        .unwrap();
    assert_eq!(report.orphaned_count, 0, "{:?}", report.orphaned_files);
}

#[test]
fn gc_expired_tombstone_blobs_respects_retention_dry_run_and_sync_metadata() {
    let db = Database::open_in_memory().unwrap();
    let (candidate_id, job_id, expired_resume_id, retained_att_id) = seed_fixture(&db);
    let resume_dir = tempfile::tempdir().unwrap();
    let att_dir = tempfile::tempdir().unwrap();

    let expired_ts = tombstone_retention_cutoff(35);
    let retained_ts = tombstone_retention_cutoff(10);
    let fixed_updated_at = "2025-01-02T03:04:05.000000Z";

    // 1. Expired resume with blob on disk (should be GC'd).
    let expired_path = storage_blob_path(
        resume_dir.path(),
        FileKind::Resume,
        &expired_resume_id,
        "ada_cv.pdf",
    );
    fs::write(&expired_path, b"expired resume bytes").unwrap();
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET file_path = ?1, deleted_at = ?2, has_local = 1, has_remote = 1, pending_upload = 1, updated_at = ?3, sync_seq = 77 WHERE id = ?4",
            params![expired_path.to_string_lossy().as_ref(), &expired_ts, fixed_updated_at, &expired_resume_id],
        )
        .unwrap();

    // 2. Expired resume whose blob is already missing (NotFound -> treated as cleaned).
    let missing_resume = db
        .add_resume(&candidate_id, "gone.pdf", "/tmp/gone.pdf", Some(12), None)
        .unwrap();
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET deleted_at = ?1, has_local = 1, has_remote = 0, updated_at = ?2, sync_seq = 88 WHERE id = ?3",
            params![&expired_ts, fixed_updated_at, &missing_resume.id],
        )
        .unwrap();

    // 3. Retained attachment (only 10 days old) must NOT be deleted.
    let retained_path = storage_blob_path(
        att_dir.path(),
        FileKind::JobAttachment,
        &retained_att_id,
        "jd.docx",
    );
    fs::write(&retained_path, b"retained jd").unwrap();
    db.write_conn()
        .execute(
            "UPDATE job_attachments SET file_path = ?1, deleted_at = ?2, has_local = 1, has_remote = 1 WHERE id = ?3",
            params![retained_path.to_string_lossy().as_ref(), &retained_ts, &retained_att_id],
        )
        .unwrap();

    // 4. Active attachment sharing same job (sanity).
    let _active_att = db
        .add_job_attachment(&job_id, "active.pdf", "/tmp/active.pdf", Some(10), None)
        .unwrap();

    // Dry run deletes nothing and leaves DB flags untouched.
    let dry = db
        .gc_expired_tombstone_blobs(
            StorageAuditScope::Local,
            resume_dir.path(),
            att_dir.path(),
            TOMBSTONE_BLOB_RETENTION_DAYS,
            true,
        )
        .unwrap();
    assert_eq!(dry.deleted_count, 0);
    assert_eq!(dry.skipped_count, 2);
    assert_eq!(dry.failed_count, 0);
    assert_eq!(dry.bytes_freed, 20);
    assert!(expired_path.exists());
    assert!(retained_path.exists());

    // Real GC deletes expired blob, marks NotFound clean, skips retained, does NOT touch updated_at/sync_seq.
    let real = db
        .gc_expired_tombstone_blobs(
            StorageAuditScope::Local,
            resume_dir.path(),
            att_dir.path(),
            TOMBSTONE_BLOB_RETENTION_DAYS,
            false,
        )
        .unwrap();
    assert_eq!(real.deleted_count, 1);
    assert_eq!(real.skipped_count, 1);
    assert_eq!(real.failed_count, 0);
    assert_eq!(real.bytes_freed, 20);
    assert!(!expired_path.exists());
    assert!(retained_path.exists());

    let (has_local, pending_upload, updated_at, sync_seq): (i64, i64, String, i64) = db
        .read_conn()
        .query_row(
            "SELECT has_local, pending_upload, updated_at, sync_seq FROM candidate_resumes WHERE id = ?1",
            params![&expired_resume_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(has_local, 0);
    assert_eq!(pending_upload, 0);
    assert_eq!(updated_at, fixed_updated_at);
    assert_eq!(sync_seq, 77);

    let (gone_has_local, gone_updated_at, gone_sync_seq): (i64, String, i64) = db
        .read_conn()
        .query_row(
            "SELECT has_local, updated_at, sync_seq FROM candidate_resumes WHERE id = ?1",
            params![&missing_resume.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(gone_has_local, 0);
    assert_eq!(gone_updated_at, fixed_updated_at);
    assert_eq!(gone_sync_seq, 88);
}

#[test]
fn mark_file_uploaded_with_size_updates_file_size() {
    let db = Database::open_in_memory().unwrap();
    let (_, _, resume_id, _) = seed_fixture(&db);
    let hash = compute_bytes_sha256(b"new-content");
    db.mark_file_uploaded_with_size(
        FileKind::Resume,
        &resume_id,
        &hash,
        "2026-12-26T00:00:00Z",
        4321,
    )
    .unwrap();
    let item = db
        .get_storage_item(FileKind::Resume, &resume_id)
        .unwrap()
        .unwrap();
    assert_eq!(item.file_size, 4321);
    assert_eq!(item.sha256.as_deref(), Some(hash.as_str()));
    assert!(item.has_remote);
}

#[test]
fn normalize_sha256_rejects_non_hex() {
    assert!(normalize_sha256("").is_err());
    assert!(normalize_sha256("not-a-sha256").is_err());
    assert!(normalize_sha256(&"g".repeat(64)).is_err());
    assert!(normalize_sha256(&"a".repeat(63)).is_err());
    let valid = "A".repeat(64);
    assert_eq!(normalize_sha256(&valid).unwrap(), "a".repeat(64));

    // Last-copy safety guard rejects non-hex sha256 strings in DB.
    let db = Database::open_in_memory().unwrap();
    let (_, _, resume_id, _) = seed_fixture(&db);
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET has_remote = 1, sha256 = 'garbage', remote_verified_at = '2026-01-01T00:00:00Z' WHERE id = ?1",
            params![&resume_id],
        )
        .unwrap();
    assert!(db
        .mark_file_local_removed(FileKind::Resume, &resume_id)
        .is_err());
}

#[test]
fn audit_storage_marks_external_file_path_as_missing() {
    let db = Database::open_in_memory().unwrap();
    let resume_dir = tempfile::tempdir().unwrap();
    let att_dir = tempfile::tempdir().unwrap();
    let external_dir = tempfile::tempdir().unwrap();

    let (cand_id, _, _, _) = seed_fixture(&db);
    let ext_path = external_dir.path().join("secret.pdf");
    fs::write(&ext_path, b"external secret bytes").unwrap();
    let ext_sha = compute_bytes_sha256(b"external secret bytes");

    let ext_resume = db
        .add_resume(
            &cand_id,
            "secret.pdf",
            &ext_path.to_string_lossy(),
            Some(21),
            None,
        )
        .unwrap();
    db.mark_file_local_present(
        FileKind::Resume,
        &ext_resume.id,
        &ext_path.to_string_lossy(),
        21,
        &ext_sha,
    )
    .unwrap();

    let report = db
        .audit_storage(StorageAuditScope::Local, resume_dir.path(), att_dir.path())
        .unwrap();
    let entry = report
        .entries
        .iter()
        .find(|e| e.id == ext_resume.id)
        .unwrap();
    assert_eq!(entry.status, StorageAuditStatus::Missing);
    assert_eq!(entry.actual_size, None);
    assert_eq!(entry.actual_sha256, None);
}

#[test]
fn gc_expired_tombstone_deletes_uuid_prefixed_blob_in_managed_dir() {
    let db = Database::open_in_memory().unwrap();
    let resume_dir = tempfile::tempdir().unwrap();
    let att_dir = tempfile::tempdir().unwrap();

    let (cand_id, _, _, _) = seed_fixture(&db);
    let uuid_name = format!("{}_uploaded.pdf", uuid::Uuid::new_v4());
    let blob_path = resume_dir.path().join(&uuid_name);
    fs::write(&blob_path, b"0123456789").unwrap();

    let expired_resume = db
        .add_resume(
            &cand_id,
            "uploaded.pdf",
            &blob_path.to_string_lossy(),
            Some(10),
            None,
        )
        .unwrap();
    let expired_at = "2020-01-01T00:00:00Z";
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET has_local = 1, has_remote = 0, pending_upload = 0, deleted_at = ?1 WHERE id = ?2",
            params![expired_at, &expired_resume.id],
        )
        .unwrap();

    let report = db
        .gc_expired_tombstone_blobs(
            StorageAuditScope::Local,
            resume_dir.path(),
            att_dir.path(),
            TOMBSTONE_BLOB_RETENTION_DAYS,
            false,
        )
        .unwrap();
    assert_eq!(report.deleted_count, 1);
    assert_eq!(report.failed_count, 0);
    assert_eq!(report.bytes_freed, 10);
    assert!(!blob_path.exists());
}

#[cfg(unix)]
#[test]
fn gc_expired_tombstone_ignores_external_and_symlink_fallback() {
    use std::os::unix::fs::symlink;

    let db = Database::open_in_memory().unwrap();
    let resume_dir = tempfile::tempdir().unwrap();
    let att_dir = tempfile::tempdir().unwrap();
    let external_dir = tempfile::tempdir().unwrap();

    let (cand_id, _, _, _) = seed_fixture(&db);
    let expired_at = "2020-01-01T00:00:00Z";

    // External file must never be deleted.
    let ext_path = external_dir.path().join("ext.pdf");
    fs::write(&ext_path, b"keep me").unwrap();
    let ext_resume = db
        .add_resume(
            &cand_id,
            "ext.pdf",
            &ext_path.to_string_lossy(),
            Some(7),
            None,
        )
        .unwrap();
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET has_local = 1, has_remote = 0, pending_upload = 0, deleted_at = ?1 WHERE id = ?2",
            params![expired_at, &ext_resume.id],
        )
        .unwrap();

    // Symlink inside managed dir pointing to another file inside managed dir must be rejected.
    let target_path = resume_dir.path().join("target.pdf");
    fs::write(&target_path, b"victim").unwrap();
    let link_path = resume_dir
        .path()
        .join(format!("{}_link.pdf", uuid::Uuid::new_v4()));
    symlink(&target_path, &link_path).unwrap();
    let link_resume = db
        .add_resume(
            &cand_id,
            "link.pdf",
            &link_path.to_string_lossy(),
            Some(6),
            None,
        )
        .unwrap();
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET has_local = 1, has_remote = 0, pending_upload = 0, deleted_at = ?1 WHERE id = ?2",
            params![expired_at, &link_resume.id],
        )
        .unwrap();

    let report = db
        .gc_expired_tombstone_blobs(
            StorageAuditScope::Local,
            resume_dir.path(),
            att_dir.path(),
            TOMBSTONE_BLOB_RETENTION_DAYS,
            false,
        )
        .unwrap();
    assert_eq!(report.deleted_count, 0);
    assert_eq!(report.skipped_count, 1);
    assert_eq!(report.failed_count, 1);
    assert!(ext_path.exists());
    assert!(target_path.exists());
    assert!(link_path.exists());
}

#[cfg(unix)]
#[test]
fn audit_storage_rejects_symlinked_managed_blob_and_ignores_orphan_symlink() {
    use std::os::unix::fs::symlink;

    let db = Database::open_in_memory().unwrap();
    let (_, _, resume_id, _) = seed_fixture(&db);
    let resume_dir = tempfile::tempdir().unwrap();
    let att_dir = tempfile::tempdir().unwrap();
    let external_dir = tempfile::tempdir().unwrap();

    let real_bytes = b"real cv data";
    let real_sha = compute_bytes_sha256(real_bytes);
    let target_in_dir = resume_dir.path().join("other_file.pdf");
    fs::write(&target_in_dir, real_bytes).unwrap();

    // Replace managed blob path with a symlink to another file inside resume_dir.
    let managed_path = storage_blob_path(
        resume_dir.path(),
        FileKind::Resume,
        &resume_id,
        "ada_cv.pdf",
    );
    symlink(&target_in_dir, &managed_path).unwrap();
    db.mark_file_local_present(
        FileKind::Resume,
        &resume_id,
        &managed_path.to_string_lossy(),
        real_bytes.len() as i64,
        &real_sha,
    )
    .unwrap();

    // Also place a symlink pointing outside resume_dir; audit must ignore it as an orphan.
    let outside_file = external_dir.path().join("outside.pdf");
    fs::write(&outside_file, b"outside secret").unwrap();
    let orphan_link = resume_dir.path().join("orphan_link.pdf");
    symlink(&outside_file, &orphan_link).unwrap();

    let report = db
        .audit_storage(StorageAuditScope::Local, resume_dir.path(), att_dir.path())
        .unwrap();

    assert_eq!(report.present_count, 0);
    assert_eq!(report.missing_count, 2);
    let resume_entry = report
        .entries
        .iter()
        .find(|e| e.id == resume_id)
        .expect("resume entry should be present in audit report");
    assert_eq!(resume_entry.status, StorageAuditStatus::Missing);
    assert!(
        !report
            .orphaned_files
            .iter()
            .any(|f| f.file_name == "orphan_link.pdf"),
        "symlinks must not be listed as orphaned regular files"
    );
    assert!(
        !report
            .orphaned_files
            .iter()
            .any(|f| f.file_name == "other_file.pdf"),
        "symlink target referenced via canonicalized known_paths must not be reported as orphan"
    );
}

#[cfg(unix)]
#[test]
fn delete_orphaned_storage_files_rejects_unreferenced_symlink_inside_dir() {
    use std::os::unix::fs::symlink;

    let db = Database::open_in_memory().unwrap();
    let resume_dir = tempfile::tempdir().unwrap();
    let att_dir = tempfile::tempdir().unwrap();

    let target = resume_dir.path().join("unreferenced.pdf");
    fs::write(&target, b"unreferenced").unwrap();
    let link = resume_dir.path().join("unreferenced_alias.pdf");
    symlink(&target, &link).unwrap();

    let report = db
        .delete_orphaned_storage_files(
            StorageAuditScope::Local,
            resume_dir.path(),
            att_dir.path(),
            &[OrphanFileTarget {
                kind: FileKind::Resume,
                file_name: "unreferenced_alias.pdf".to_string(),
            }],
            false,
        )
        .unwrap();

    assert_eq!(report.deleted_count, 0);
    assert_eq!(report.skipped_count, 0);
    assert_eq!(report.failed_count, 1);
    assert_eq!(report.entries[0].outcome, StorageRepairOutcome::Failed);
    assert!(report.entries[0]
        .reason
        .as_deref()
        .unwrap()
        .contains("not a regular file"));
    assert!(link.symlink_metadata().is_ok());
    assert!(target.exists());
}

#[test]
fn clear_tombstone_storage_flags_local_respects_cutoff() {
    let db = Database::open_in_memory().unwrap();
    let (_, _, resume_id, att_id) = seed_fixture(&db);
    let cutoff = "2026-11-30T00:00:00.000000Z";
    let newer_ts = "2026-12-01T00:00:00.000000Z";
    let older_ts = "2026-11-29T23:59:59.000000Z";
    let fixed_updated_at = "2025-01-02T03:04:05.000000Z";

    let read_resume_flags = || -> (i64, i64, i64, String, i64) {
        db.read_conn()
            .query_row(
                "SELECT has_local, pending_upload, has_remote, updated_at, sync_seq FROM candidate_resumes WHERE id = ?1",
                params![&resume_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap()
    };

    // Active row (deleted_at IS NULL) must not be cleared.
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET deleted_at = NULL, has_local = 1, pending_upload = 1, has_remote = 1, remote_verified_at = '2026-11-01T00:00:00Z', updated_at = ?1, sync_seq = 11 WHERE id = ?2",
            params![fixed_updated_at, &resume_id],
        )
        .unwrap();
    db.clear_tombstone_storage_flags_local(
        StorageAuditScope::Local,
        FileKind::Resume,
        &resume_id,
        cutoff,
    )
    .unwrap();
    assert_eq!(
        read_resume_flags(),
        (1, 1, 1, fixed_updated_at.to_string(), 11)
    );

    // Boundary (deleted_at == cutoff) must not be cleared.
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET deleted_at = ?1 WHERE id = ?2",
            params![cutoff, &resume_id],
        )
        .unwrap();
    db.clear_tombstone_storage_flags_local(
        StorageAuditScope::Local,
        FileKind::Resume,
        &resume_id,
        cutoff,
    )
    .unwrap();
    assert_eq!(
        read_resume_flags(),
        (1, 1, 1, fixed_updated_at.to_string(), 11)
    );

    // Newer tombstone (deleted_at > cutoff) must not be cleared for Local or Server.
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET deleted_at = ?1 WHERE id = ?2",
            params![newer_ts, &resume_id],
        )
        .unwrap();
    db.clear_tombstone_storage_flags_local(
        StorageAuditScope::Local,
        FileKind::Resume,
        &resume_id,
        cutoff,
    )
    .unwrap();
    db.clear_tombstone_storage_flags_local(
        StorageAuditScope::Server,
        FileKind::Resume,
        &resume_id,
        cutoff,
    )
    .unwrap();
    assert_eq!(
        read_resume_flags(),
        (1, 1, 1, fixed_updated_at.to_string(), 11)
    );

    // Older tombstone (deleted_at < cutoff) IS cleared without touching updated_at/sync_seq.
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET deleted_at = ?1 WHERE id = ?2",
            params![older_ts, &resume_id],
        )
        .unwrap();
    db.clear_tombstone_storage_flags_local(
        StorageAuditScope::Local,
        FileKind::Resume,
        &resume_id,
        cutoff,
    )
    .unwrap();
    assert_eq!(
        read_resume_flags(),
        (0, 0, 1, fixed_updated_at.to_string(), 11)
    );

    // Same Server-scope guard on job_attachments.
    db.write_conn()
        .execute(
            "UPDATE job_attachments SET deleted_at = ?1, has_remote = 1, remote_verified_at = '2026-11-01T00:00:00Z', updated_at = ?2, sync_seq = 22 WHERE id = ?3",
            params![newer_ts, fixed_updated_at, &att_id],
        )
        .unwrap();
    db.clear_tombstone_storage_flags_local(
        StorageAuditScope::Server,
        FileKind::JobAttachment,
        &att_id,
        cutoff,
    )
    .unwrap();
    let (has_remote, verified): (i64, Option<String>) = db
        .read_conn()
        .query_row(
            "SELECT has_remote, remote_verified_at FROM job_attachments WHERE id = ?1",
            params![&att_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(has_remote, 1);
    assert!(verified.is_some());

    db.write_conn()
        .execute(
            "UPDATE job_attachments SET deleted_at = ?1 WHERE id = ?2",
            params![older_ts, &att_id],
        )
        .unwrap();
    db.clear_tombstone_storage_flags_local(
        StorageAuditScope::Server,
        FileKind::JobAttachment,
        &att_id,
        cutoff,
    )
    .unwrap();
    let (has_remote, verified, updated_at, sync_seq): (i64, Option<String>, String, i64) = db
        .read_conn()
        .query_row(
            "SELECT has_remote, remote_verified_at, updated_at, sync_seq FROM job_attachments WHERE id = ?1",
            params![&att_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(has_remote, 0);
    assert!(verified.is_none());
    assert_eq!(updated_at, fixed_updated_at);
    assert_eq!(sync_seq, 22);
}

#[test]
fn gc_expired_tombstone_blobs_on_file_db_snapshot_works() {
    let db_dir = tempfile::tempdir().unwrap();
    let db_path = db_dir.path().join("snapshot.db");
    let db = Database::open(&db_path).unwrap();
    let (_, _, expired_resume_id, retained_att_id) = seed_fixture(&db);
    let resume_dir = tempfile::tempdir().unwrap();
    let att_dir = tempfile::tempdir().unwrap();

    let expired_path = storage_blob_path(
        resume_dir.path(),
        FileKind::Resume,
        &expired_resume_id,
        "ada_cv.pdf",
    );
    fs::write(&expired_path, b"expired").unwrap();
    db.write_conn()
        .execute(
            "UPDATE candidate_resumes SET file_path = ?1, deleted_at = ?2, has_local = 1 WHERE id = ?3",
            params![
                expired_path.to_string_lossy().as_ref(),
                tombstone_retention_cutoff(40),
                &expired_resume_id
            ],
        )
        .unwrap();

    let retained_path = storage_blob_path(
        att_dir.path(),
        FileKind::JobAttachment,
        &retained_att_id,
        "jd.docx",
    );
    fs::write(&retained_path, b"retained").unwrap();
    db.write_conn()
        .execute(
            "UPDATE job_attachments SET file_path = ?1, deleted_at = ?2, has_local = 1 WHERE id = ?3",
            params![
                retained_path.to_string_lossy().as_ref(),
                tombstone_retention_cutoff(5),
                &retained_att_id
            ],
        )
        .unwrap();

    let report = db
        .gc_expired_tombstone_blobs(
            StorageAuditScope::Local,
            resume_dir.path(),
            att_dir.path(),
            TOMBSTONE_BLOB_RETENTION_DAYS,
            false,
        )
        .unwrap();
    assert_eq!(report.deleted_count, 1);
    assert_eq!(report.failed_count, 0);
    assert!(!expired_path.exists());
    assert!(retained_path.exists());
}

#[test]
fn validate_file_id_accepts_valid_and_rejects_invalid() {
    assert_eq!(validate_file_id("res-1").unwrap(), "res-1");
    assert_eq!(validate_file_id("  abc_123.4  ").unwrap(), "abc_123.4");
    assert!(validate_file_id("").is_err());
    assert!(validate_file_id("   ").is_err());
    assert!(validate_file_id("../secret").is_err());
    assert!(validate_file_id("a..b").is_err());
    assert!(validate_file_id("a/b").is_err());
    assert!(validate_file_id("a\\b").is_err());
    assert!(validate_file_id("a\0b").is_err());
    assert!(validate_file_id("a\nb").is_err());
    assert!(validate_file_id("a\rb").is_err());
    assert!(validate_file_id("a\tb").is_err());
}
