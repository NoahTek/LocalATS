use std::path::Path;

use anyhow::{Context, Result};
use uuid::Uuid;

use crate::db::{now_sync_timestamp, Database};
use crate::models::{CandidateProfile, UpdateCandidateProfile};
use crate::services::storage::compute_file_sha256;

use super::super::extract::run_ocr_fallback_with_audit;
use super::super::{
    extract_text_from_file_with_method, parse_candidate_metadata_with_aliases, AuditFlag,
    OcrEngine, ResumePreviewItem,
};
use super::commit::{delete_stored_resume_files, get_resume_storage_dir, is_in_resume_storage_dir};
use super::staging::is_in_staging_dir;
use super::{
    build_merged_profile_update, build_preview_item_from_text, preview_error_item,
    sanitize_resume_filename, CandidateProfilePatch,
};

struct DocReparseUpdate<'a> {
    staged_docx: &'a Path,
    docx_target: &'a Path,
    resume_id: &'a str,
    candidate_id: &'a str,
    docx_name: &'a str,
    docx_path_str: &'a str,
    file_size: Option<i64>,
    text: &'a str,
    sha_norm: &'a str,
    profile_update: &'a UpdateCandidateProfile,
}

/// Move the staged DOCX into its fresh unique target path before committing the DB transaction.
///
/// Because `docx_target` uses a fresh UUID filename, the previous resume file stays intact until
/// after the DB commits. If the rename fails, SQLite is never touched (preserving `updated_at`,
/// `sync_seq`, and `sync_conflicts`). If the DB transaction fails, `docx_target` is removed.
fn commit_doc_reparse(db: &Database, req: DocReparseUpdate<'_>) -> Result<()> {
    if let Err(err) = std::fs::rename(req.staged_docx, req.docx_target).with_context(|| {
        format!(
            "Failed to atomically move staged DOCX {:?} to {:?}",
            req.staged_docx, req.docx_target
        )
    }) {
        let _ = std::fs::remove_file(req.staged_docx);
        return Err(err);
    }

    let now = now_sync_timestamp();
    let db_res: Result<()> = (|| {
        let mut conn = db.try_write_conn()?;
        let tx = conn.transaction()?;
        let affected = tx.execute(
            "UPDATE candidate_resumes
                 SET file_name = ?1,
                     file_path = ?2,
                     file_size = ?3,
                     raw_text = ?4,
                     parse_method = ?5,
                     sha256 = ?6,
                     has_remote = 0,
                     remote_verified_at = NULL,
                     pending_upload = 1,
                     updated_at = ?7,
                     sync_seq = 0
                 WHERE id = ?8 AND deleted_at IS NULL",
            rusqlite::params![
                req.docx_name,
                req.docx_path_str,
                req.file_size,
                req.text,
                "digital",
                req.sha_norm,
                &now,
                req.resume_id
            ],
        )?;
        if affected == 0 {
            anyhow::bail!("Resume '{}' not found", req.resume_id);
        }
        crate::db::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::CandidateResumes,
            req.resume_id,
        )?;
        Database::update_candidate_profile_conn(&tx, req.candidate_id, req.profile_update)?;
        tx.commit()?;
        Ok(())
    })();

    if db_res.is_err() {
        let _ = std::fs::remove_file(req.docx_target);
    }
    db_res
}

fn build_profile_update_from_text(
    db: &Database,
    existing: &CandidateProfile,
    raw_text: &str,
    effective_file_name: &str,
) -> UpdateCandidateProfile {
    let aliases = db.list_skill_aliases().unwrap_or_default();
    let parsed = parse_candidate_metadata_with_aliases(raw_text, effective_file_name, &aliases);
    build_merged_profile_update(
        existing,
        CandidateProfilePatch {
            first_name: if parsed.first_name.trim().is_empty() {
                existing.first_name.clone()
            } else {
                parsed.first_name
            },
            last_name: if parsed.last_name.trim().is_empty() {
                existing.last_name.clone()
            } else {
                parsed.last_name
            },
            email: parsed.email,
            phone: parsed.phone,
            linkedin_url: parsed.linkedin_url,
            current_company: parsed.current_company,
            current_title: parsed.current_title,
            location: parsed.location,
            highest_education: None,
            educations: &parsed.educations,
            total_experience_years: parsed.total_experience_years,
            experiences: &parsed.experiences,
            additional_links: &parsed.additional_links,
            certifications: &parsed.certifications,
            languages: &parsed.languages,
            source: existing.source.clone(),
            tags: (!parsed.tags.is_empty()).then(|| parsed.tags.join(", ")),
        },
    )
}

/// Extract text for an explicit re-parse request, forcing PDF OCR when a non-off engine is requested.
fn extract_for_reparse(
    path: &Path,
    engine: OcrEngine,
) -> Result<(String, &'static str, Vec<AuditFlag>)> {
    let is_pdf = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));

    if is_pdf && engine != OcrEngine::Off {
        if let Some(triple) = run_ocr_fallback_with_audit(path, engine) {
            return Ok(triple);
        }
    }
    extract_text_from_file_with_method(path, engine).map(|(t, m)| (t, m, Vec::new()))
}

/// Re-extract and re-parse a single staged resume using the requested OCR engine.
pub fn reparse_staged_resume(
    db: &Database,
    staged_path: &str,
    file_name: &str,
    ocr_engine: &str,
) -> ResumePreviewItem {
    let path = Path::new(staged_path);
    let engine = OcrEngine::from_str_lossy(ocr_engine);
    let id = Uuid::new_v4().to_string();
    if !is_in_staging_dir(path) {
        return preview_error_item(
            id,
            staged_path.to_string(),
            file_name.to_string(),
            String::new(),
            engine.as_str().to_string(),
            "Invalid or expired staged file reference".to_string(),
        );
    }
    let extracted = extract_for_reparse(path, engine);

    match extracted {
        Ok((raw_text, parse_method, extra_audit_flags)) => {
            let mut item = build_preview_item_from_text(
                db,
                id,
                staged_path.to_string(),
                file_name.to_string(),
                raw_text,
                parse_method.to_string(),
                None,
            );
            item.audit_flags.extend(extra_audit_flags);
            item
        }
        Err(err) => preview_error_item(
            id,
            staged_path.to_string(),
            file_name.to_string(),
            String::new(),
            engine.as_str().to_string(),
            err.to_string(),
        ),
    }
}

/// Re-extract and re-parse an already-ingested candidate resume, updating its stored text and profile metadata.
pub fn reparse_candidate_resume(
    db: &Database,
    candidate_id: &str,
    resume_id: &str,
    ocr_engine: &str,
) -> Result<crate::services::ats::CandidateDetails> {
    let details = crate::services::ats::get_candidate_details(db, candidate_id)?
        .ok_or_else(|| anyhow::anyhow!("Candidate not found"))?;
    let target_resume = details
        .resumes
        .iter()
        .find(|r| r.id == resume_id)
        .ok_or_else(|| anyhow::anyhow!("Resume not found for candidate"))?;

    let path = Path::new(&target_resume.file_path);
    if !is_in_resume_storage_dir(path) {
        anyhow::bail!("Resume file path is outside managed resume storage directory");
    }
    let engine = OcrEngine::from_str_lossy(ocr_engine);

    let storage_dir = get_resume_storage_dir()?;
    let canonical_storage = storage_dir.canonicalize().with_context(|| {
        format!(
            "Failed to canonicalize resume storage directory at {:?}",
            storage_dir
        )
    })?;
    let safe_file_name = sanitize_resume_filename(&target_resume.file_name, "resume");
    let raw_docx_name = super::super::extract::normalized_docx_display_name(&safe_file_name);
    let docx_name = sanitize_resume_filename(&raw_docx_name, "resume.docx");
    let target_parent = path
        .parent()
        .and_then(|p| p.canonicalize().ok())
        .filter(|p| p.starts_with(&canonical_storage))
        .unwrap_or_else(|| canonical_storage.clone());
    let docx_target = target_parent.join(format!("{}_{}", Uuid::new_v4(), docx_name));
    if !docx_target.starts_with(&canonical_storage)
        || docx_target.parent() != Some(target_parent.as_path())
    {
        anyhow::bail!("Target DOCX path escapes managed resume storage directory");
    }
    let staged_docx = target_parent.join(format!(".reparse-{}.docx.tmp", Uuid::new_v4()));

    let existing = &details.profile;
    let mut old_file_to_delete: Option<String> = None;
    if super::super::extract::normalize_doc_to_docx_path(path, &staged_docx) {
        let text = match super::super::extract::extract_text_from_docx(&staged_docx) {
            Ok(t) => t,
            Err(err) => {
                let _ = std::fs::remove_file(&staged_docx);
                return Err(err);
            }
        };
        let file_size = std::fs::metadata(&staged_docx).map(|m| m.len() as i64).ok();
        let new_sha256 = compute_file_sha256(&staged_docx).inspect_err(|_| {
            let _ = std::fs::remove_file(&staged_docx);
        })?;
        let docx_path_str = docx_target
            .to_str()
            .ok_or_else(|| {
                let _ = std::fs::remove_file(&staged_docx);
                anyhow::anyhow!("Target DOCX path is not valid UTF-8: {:?}", docx_target)
            })?
            .to_string();
        let update = build_profile_update_from_text(db, existing, &text, &docx_name);
        let sha_norm = new_sha256.trim().to_ascii_lowercase();
        commit_doc_reparse(
            db,
            DocReparseUpdate {
                staged_docx: &staged_docx,
                docx_target: &docx_target,
                resume_id,
                candidate_id,
                docx_name: &docx_name,
                docx_path_str: &docx_path_str,
                file_size,
                text: &text,
                sha_norm: &sha_norm,
                profile_update: &update,
            },
        )?;
        if path != docx_target {
            old_file_to_delete = Some(target_resume.file_path.clone());
        }
    } else {
        let (raw_text, parse_method, _) = extract_for_reparse(path, engine)?;
        let update =
            build_profile_update_from_text(db, existing, &raw_text, &target_resume.file_name);
        let now = now_sync_timestamp();
        let mut conn = db.try_write_conn()?;
        let tx = conn.transaction()?;
        let affected = tx.execute(
            "UPDATE candidate_resumes
                 SET raw_text = ?1,
                     parse_method = ?2,
                     updated_at = ?3,
                     sync_seq = 0
                 WHERE id = ?4 AND deleted_at IS NULL",
            rusqlite::params![&raw_text, parse_method, &now, resume_id],
        )?;
        if affected == 0 {
            anyhow::bail!("Resume '{}' not found", resume_id);
        }
        crate::db::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::CandidateResumes,
            resume_id,
        )?;
        Database::update_candidate_profile_conn(&tx, candidate_id, &update)?;
        tx.commit()?;
    }

    if let Some(old_path) = old_file_to_delete {
        delete_stored_resume_files(&[old_path]);
    }

    crate::services::ats::get_candidate_details(db, candidate_id)?
        .ok_or_else(|| anyhow::anyhow!("Candidate not found"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reparse_staged_resume_rejects_path_outside_staging_dir() {
        let db = Database::open_in_memory().unwrap();
        let temp_file =
            std::env::temp_dir().join(format!("localats_outside_{}.pdf", Uuid::new_v4()));
        std::fs::write(&temp_file, b"%PDF-1.4 outside").unwrap();

        let item = reparse_staged_resume(&db, &temp_file.to_string_lossy(), "outside.pdf", "off");
        let _ = std::fs::remove_file(&temp_file);

        assert_eq!(item.status, "error");
        assert!(item
            .error_message
            .as_deref()
            .unwrap_or_default()
            .contains("Invalid or expired staged file reference"));
    }

    #[test]
    fn reparse_candidate_resume_rejects_path_outside_storage_dir() {
        let db = Database::open_in_memory().unwrap();
        let profile = db
            .create_candidate_profile(&crate::models::NewCandidateProfile {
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
                source: Some("test".to_string()),
                tags: None,
                notes: None,
            })
            .unwrap();
        let temp_file =
            std::env::temp_dir().join(format!("localats_outside_resume_{}.pdf", Uuid::new_v4()));
        std::fs::write(&temp_file, b"%PDF-1.4 outside").unwrap();
        let resume = db
            .add_resume(
                &profile.id,
                "outside.pdf",
                &temp_file.to_string_lossy(),
                Some(16),
                Some("existing text"),
            )
            .unwrap();

        let err = reparse_candidate_resume(&db, &profile.id, &resume.id, "off").unwrap_err();
        let _ = std::fs::remove_file(&temp_file);

        assert!(
            err.to_string()
                .contains("outside managed resume storage directory"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn commit_doc_reparse_preserves_db_and_sync_state_on_rename_failure() {
        let db = Database::open_in_memory().unwrap();
        let profile = db
            .create_candidate_profile(&crate::models::NewCandidateProfile {
                first_name: "Ada".to_string(),
                last_name: "Lovelace".to_string(),
                email: Some("ada@example.com".to_string()),
                phone: None,
                linkedin_url: None,
                current_company: Some("OldCo".to_string()),
                current_title: Some("Engineer".to_string()),
                location: None,
                highest_education: None,
                educations_json: None,
                total_experience_years: None,
                experiences_json: None,
                additional_links_json: None,
                certifications_json: None,
                languages_json: None,
                source: Some("test".to_string()),
                tags: None,
                notes: None,
            })
            .unwrap();
        let resume = db
            .add_resume(
                &profile.id,
                "original.doc",
                "/managed/original.doc",
                Some(123),
                Some("original resume text"),
            )
            .unwrap();

        let original_updated_at = "2026-01-01T00:00:00.000000Z";
        {
            let conn = db.write_conn();
            conn.execute(
                "UPDATE candidate_resumes SET updated_at = ?1, sync_seq = 42 WHERE id = ?2",
                rusqlite::params![original_updated_at, &resume.id],
            )
            .unwrap();
            conn.execute(
                "UPDATE candidate_profiles SET updated_at = ?1, sync_seq = 99 WHERE id = ?2",
                rusqlite::params![original_updated_at, &profile.id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO sync_conflicts (table_name, record_id, reason, incoming_updated_at) VALUES ('candidate_resumes', ?1, 'test', ?2)",
                rusqlite::params![&resume.id, original_updated_at],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO sync_conflicts (table_name, record_id, reason, incoming_updated_at) VALUES ('candidate_profiles', ?1, 'test', ?2)",
                rusqlite::params![&profile.id, original_updated_at],
            )
            .unwrap();
        }

        let patch = UpdateCandidateProfile {
            first_name: "Changed".to_string(),
            last_name: profile.last_name.clone(),
            email: profile.email.clone(),
            phone: profile.phone.clone(),
            linkedin_url: profile.linkedin_url.clone(),
            current_company: Some("NewCo".to_string()),
            current_title: profile.current_title.clone(),
            location: profile.location.clone(),
            highest_education: profile.highest_education.clone(),
            educations_json: profile.educations_json.clone(),
            total_experience_years: profile.total_experience_years,
            experiences_json: profile.experiences_json.clone(),
            additional_links_json: profile.additional_links_json.clone(),
            certifications_json: profile.certifications_json.clone(),
            languages_json: profile.languages_json.clone(),
            source: Some("new_source".to_string()),
            tags: Some("rust".to_string()),
            notes: profile.notes.clone(),
            status: Some(profile.status.clone()),
        };

        let temp_dir = tempfile::tempdir().unwrap();
        let staged = temp_dir.path().join(".reparse-test.docx.tmp");
        std::fs::write(&staged, b"staged bytes").unwrap();
        // Destination parent directory does not exist -> rename fails.
        let missing_dest = temp_dir.path().join("no_such_dir").join("target.docx");

        let err = commit_doc_reparse(
            &db,
            DocReparseUpdate {
                staged_docx: &staged,
                docx_target: &missing_dest,
                resume_id: &resume.id,
                candidate_id: &profile.id,
                docx_name: "new.docx",
                docx_path_str: "/managed/new.docx",
                file_size: Some(456),
                text: "new text",
                sha_norm: "abc123",
                profile_update: &patch,
            },
        )
        .unwrap_err();
        assert!(err
            .to_string()
            .contains("Failed to atomically move staged DOCX"));
        assert!(!staged.exists(), "staged dotfile should be cleaned up");

        let restored_resume = db.get_resume_by_id(&resume.id).unwrap().unwrap();
        assert_eq!(restored_resume.file_name, "original.doc");
        assert_eq!(restored_resume.file_path, "/managed/original.doc");
        assert_eq!(
            restored_resume.raw_text.as_deref(),
            Some("original resume text")
        );

        let restored_profile = db.get_candidate_profile(&profile.id).unwrap().unwrap();
        assert_eq!(restored_profile.first_name, "Ada");
        assert_eq!(restored_profile.current_company.as_deref(), Some("OldCo"));
        assert_eq!(restored_profile.source, "test");

        let conn = db.write_conn();
        let (r_updated, r_seq): (String, i64) = conn
            .query_row(
                "SELECT updated_at, sync_seq FROM candidate_resumes WHERE id = ?1",
                rusqlite::params![&resume.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(r_updated, original_updated_at);
        assert_eq!(r_seq, 42);

        let (p_updated, p_seq): (String, i64) = conn
            .query_row(
                "SELECT updated_at, sync_seq FROM candidate_profiles WHERE id = ?1",
                rusqlite::params![&profile.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(p_updated, original_updated_at);
        assert_eq!(p_seq, 99);

        let conflict_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sync_conflicts WHERE record_id IN (?1, ?2)",
                rusqlite::params![&resume.id, &profile.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(conflict_count, 2, "prior sync_conflicts must be preserved");
    }

    #[test]
    fn commit_doc_reparse_removes_target_and_rolls_back_on_db_failure() {
        let db = Database::open_in_memory().unwrap();
        let profile = db
            .create_candidate_profile(&crate::models::NewCandidateProfile {
                first_name: "Grace".to_string(),
                last_name: "Hopper".to_string(),
                email: Some("grace@example.com".to_string()),
                phone: None,
                linkedin_url: None,
                current_company: Some("Navy".to_string()),
                current_title: None,
                location: None,
                highest_education: None,
                educations_json: None,
                total_experience_years: None,
                experiences_json: None,
                additional_links_json: None,
                certifications_json: None,
                languages_json: None,
                source: Some("direct".to_string()),
                tags: None,
                notes: None,
            })
            .unwrap();
        let resume = db
            .add_resume(
                &profile.id,
                "orig.doc",
                "/managed/orig.doc",
                Some(10),
                Some("old text"),
            )
            .unwrap();

        let temp_dir = tempfile::tempdir().unwrap();
        let staged = temp_dir.path().join(".reparse-db-fail.docx.tmp");
        let dest = temp_dir.path().join("target.docx");
        std::fs::write(&staged, b"staged bytes").unwrap();

        let patch = UpdateCandidateProfile {
            first_name: "Changed".to_string(),
            last_name: profile.last_name.clone(),
            email: profile.email.clone(),
            phone: None,
            linkedin_url: None,
            current_company: Some("NewCo".to_string()),
            current_title: None,
            location: None,
            highest_education: None,
            educations_json: None,
            total_experience_years: None,
            experiences_json: None,
            additional_links_json: None,
            certifications_json: None,
            languages_json: None,
            source: Some("direct".to_string()),
            tags: Some("cobol".to_string()),
            notes: None,
            status: Some(profile.status.clone()),
        };

        // Pass a nonexistent candidate_id so update_candidate_profile_conn fails after resume UPDATE.
        let err = commit_doc_reparse(
            &db,
            DocReparseUpdate {
                staged_docx: &staged,
                docx_target: &dest,
                resume_id: &resume.id,
                candidate_id: "nonexistent-candidate-id",
                docx_name: "target.docx",
                docx_path_str: &dest.to_string_lossy(),
                file_size: Some(12),
                text: "new text",
                sha_norm: "deadbeef",
                profile_update: &patch,
            },
        )
        .unwrap_err();
        assert!(
            err.to_string().contains("not found"),
            "unexpected err: {err}"
        );
        assert!(
            !dest.exists(),
            "target docx should be removed on DB failure"
        );

        let restored_resume = db.get_resume_by_id(&resume.id).unwrap().unwrap();
        assert_eq!(restored_resume.file_name, "orig.doc");
        assert_eq!(restored_resume.raw_text.as_deref(), Some("old text"));
    }

    #[test]
    fn reparse_candidate_resume_syncs_tags_and_source_id_for_tag_mutations() {
        let db = Database::open_in_memory().unwrap();
        let profile = db
            .create_candidate_profile(&crate::models::NewCandidateProfile {
                first_name: "Linus".to_string(),
                last_name: "Torvalds".to_string(),
                email: Some("linus@example.com".to_string()),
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
                source: Some("direct".to_string()),
                tags: Some("C".to_string()),
                notes: None,
            })
            .unwrap();

        let storage_dir = get_resume_storage_dir().unwrap();
        let resume_path = storage_dir.join(format!("test_reparse_tags_{}.docx", Uuid::new_v4()));
        {
            use std::io::Write;
            let file = std::fs::File::create(&resume_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file("word/document.xml", options).unwrap();
            let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:r><w:t>Linus Torvalds</w:t></w:r></w:p>
    <w:p><w:r><w:t>linus@example.com</w:t></w:r></w:p>
    <w:p><w:r><w:t>Skills: Rust, Docker, Kubernetes</w:t></w:r></w:p>
  </w:body>
</w:document>"#;
            zip.write_all(xml.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        let resume = db
            .add_resume(
                &profile.id,
                "linus.docx",
                &resume_path.to_string_lossy(),
                Some(94),
                Some("old text"),
            )
            .unwrap();

        let reparsed = reparse_candidate_resume(&db, &profile.id, &resume.id, "off");
        let _ = std::fs::remove_file(&resume_path);
        if let Ok(ref details) = reparsed {
            for r in &details.resumes {
                if r.file_path.contains("linus") {
                    let _ = std::fs::remove_file(&r.file_path);
                }
            }
        }
        let reparsed = reparsed.unwrap();

        let initial_tags: Vec<String> = reparsed
            .profile
            .tags
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        assert!(
            initial_tags
                .iter()
                .any(|t| t.eq_ignore_ascii_case("Docker")),
            "expected reparse-added tag Docker, got {initial_tags:?}"
        );
        assert!(
            initial_tags
                .iter()
                .any(|t| t.eq_ignore_ascii_case("Kubernetes")),
            "expected reparse-added tag Kubernetes, got {initial_tags:?}"
        );

        let all_tags = db.list_tags().unwrap();
        let docker_tag = all_tags
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case("Docker"))
            .expect("reparse-added Docker tag should exist in tags table");
        let k8s_tag = all_tags
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case("Kubernetes"))
            .expect("reparse-added Kubernetes tag should exist in tags table");

        // Rename Docker -> Containers and confirm Containers + Kubernetes remain.
        db.update_tag(&docker_tag.id, "Containers").unwrap();
        let after_update = db.get_candidate_profile(&profile.id).unwrap().unwrap();
        let after_update_tags = after_update.tags.unwrap_or_default();
        assert!(
            after_update_tags.contains("Containers"),
            "expected renamed tag Containers, got {after_update_tags}"
        );
        assert!(
            after_update_tags.contains("Kubernetes"),
            "expected reparse-added tag Kubernetes after update_tag, got {after_update_tags}"
        );

        // Delete Containers and confirm Kubernetes is preserved (not wiped by rebuild_candidate_tags_csv).
        db.delete_tag(&docker_tag.id).unwrap();
        let after_delete = db.get_candidate_profile(&profile.id).unwrap().unwrap();
        let after_delete_tags = after_delete.tags.unwrap_or_default();
        assert!(
            after_delete_tags.contains("Kubernetes"),
            "expected reparse-added tag Kubernetes to survive delete_tag(Containers), got {after_delete_tags}"
        );
        assert!(
            !after_delete_tags
                .split(',')
                .any(|t| t.trim().eq_ignore_ascii_case("Containers")),
            "deleted tag Containers should be removed, got {after_delete_tags}"
        );
        assert!(
            db.list_tags().unwrap().iter().any(|t| t.id == k8s_tag.id),
            "Kubernetes tag row must remain"
        );
    }
}
