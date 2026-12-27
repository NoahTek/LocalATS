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

struct ResumeSnapshot {
    file_name: String,
    file_path: String,
    file_size: Option<i64>,
    raw_text: Option<String>,
    parse_method: String,
    sha256: Option<String>,
    has_remote: i64,
    remote_verified_at: Option<String>,
    pending_upload: i64,
    updated_at: Option<String>,
    sync_seq: i64,
}

fn snapshot_resume_conn(conn: &rusqlite::Connection, resume_id: &str) -> Result<ResumeSnapshot> {
    conn.query_row(
        "SELECT file_name, file_path, file_size, raw_text, parse_method, sha256,
                has_remote, remote_verified_at, pending_upload, updated_at, sync_seq
         FROM candidate_resumes
         WHERE id = ?1 AND deleted_at IS NULL",
        rusqlite::params![resume_id],
        |row| {
            Ok(ResumeSnapshot {
                file_name: row.get(0)?,
                file_path: row.get(1)?,
                file_size: row.get(2)?,
                raw_text: row.get(3)?,
                parse_method: row.get(4)?,
                sha256: row.get(5)?,
                has_remote: row.get(6)?,
                remote_verified_at: row.get(7)?,
                pending_upload: row.get(8)?,
                updated_at: row.get(9)?,
                sync_seq: row.get(10)?,
            })
        },
    )
    .with_context(|| format!("Resume '{}' not found", resume_id))
}

fn update_candidate_profile_in_tx(
    tx: &rusqlite::Connection,
    id: &str,
    patch: &UpdateCandidateProfile,
) -> Result<()> {
    let now = now_sync_timestamp();
    let source = patch
        .source
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("direct")
        .to_string();
    let normalized_email = patch
        .email
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(str::to_lowercase);
    let status = patch
        .status
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let affected = tx.execute(
        r#"
        UPDATE candidate_profiles
        SET first_name = ?1,
            last_name = ?2,
            email = ?3,
            phone = ?4,
            linkedin_url = ?5,
            current_company = ?6,
            current_title = ?7,
            location = ?8,
            highest_education = ?9,
            educations_json = ?10,
            total_experience_years = ?11,
            experiences_json = ?12,
            additional_links_json = ?13,
            certifications_json = ?14,
            languages_json = ?15,
            source = ?16,
            tags = ?17,
            notes = ?18,
            status = COALESCE(?19, status),
            updated_at = ?20,
            sync_seq = 0
        WHERE id = ?21 AND deleted_at IS NULL
        "#,
        rusqlite::params![
            patch.first_name.trim(),
            patch.last_name.trim(),
            normalized_email,
            patch.phone,
            patch.linkedin_url,
            patch.current_company,
            patch.current_title,
            patch.location,
            patch.highest_education,
            patch.educations_json,
            patch.total_experience_years,
            patch.experiences_json,
            patch.additional_links_json,
            patch.certifications_json,
            patch.languages_json,
            source,
            patch.tags,
            patch.notes,
            status,
            &now,
            id,
        ],
    )?;
    if affected == 0 {
        anyhow::bail!("Candidate profile {} not found", id);
    }
    crate::db::sync::clear_sync_conflict_for_row(
        tx,
        crate::models::SyncTable::CandidateProfiles,
        id,
    )?;
    Database::sync_candidate_fts_conn(tx, id)?;
    Ok(())
}

fn rollback_after_rename_failure(
    db: &Database,
    resume_id: &str,
    snapshot: &ResumeSnapshot,
    candidate_id: &str,
    existing_profile: &CandidateProfile,
) -> Result<()> {
    let mut conn = db.write_conn();
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE candidate_resumes
         SET file_name = ?1,
             file_path = ?2,
             file_size = ?3,
             raw_text = ?4,
             parse_method = ?5,
             sha256 = ?6,
             has_remote = ?7,
             remote_verified_at = ?8,
             pending_upload = ?9,
             updated_at = ?10,
             sync_seq = ?11
         WHERE id = ?12 AND deleted_at IS NULL",
        rusqlite::params![
            &snapshot.file_name,
            &snapshot.file_path,
            snapshot.file_size,
            &snapshot.raw_text,
            &snapshot.parse_method,
            &snapshot.sha256,
            snapshot.has_remote,
            &snapshot.remote_verified_at,
            snapshot.pending_upload,
            &snapshot.updated_at,
            snapshot.sync_seq,
            resume_id,
        ],
    )?;
    let restore_patch = UpdateCandidateProfile {
        first_name: existing_profile.first_name.clone(),
        last_name: existing_profile.last_name.clone(),
        email: existing_profile.email.clone(),
        phone: existing_profile.phone.clone(),
        linkedin_url: existing_profile.linkedin_url.clone(),
        current_company: existing_profile.current_company.clone(),
        current_title: existing_profile.current_title.clone(),
        location: existing_profile.location.clone(),
        highest_education: existing_profile.highest_education.clone(),
        educations_json: existing_profile.educations_json.clone(),
        total_experience_years: existing_profile.total_experience_years,
        experiences_json: existing_profile.experiences_json.clone(),
        additional_links_json: existing_profile.additional_links_json.clone(),
        certifications_json: existing_profile.certifications_json.clone(),
        languages_json: existing_profile.languages_json.clone(),
        source: Some(existing_profile.source.clone()),
        tags: existing_profile.tags.clone(),
        notes: existing_profile.notes.clone(),
        status: Some(existing_profile.status.clone()),
    };
    update_candidate_profile_in_tx(&tx, candidate_id, &restore_patch)?;
    tx.commit()?;
    Ok(())
}

fn finalize_rename_or_rollback(
    db: &Database,
    staged_docx: &Path,
    docx_target: &Path,
    resume_id: &str,
    snapshot: &ResumeSnapshot,
    candidate_id: &str,
    existing_profile: &CandidateProfile,
) -> Result<()> {
    if let Err(err) = std::fs::rename(staged_docx, docx_target).with_context(|| {
        format!(
            "Failed to atomically move staged DOCX {:?} to {:?}",
            staged_docx, docx_target
        )
    }) {
        let _ = std::fs::remove_file(staged_docx);
        if let Err(rb_err) =
            rollback_after_rename_failure(db, resume_id, snapshot, candidate_id, existing_profile)
        {
            eprintln!(
                "[localats] warning: failed to roll back reparse metadata for resume {}: {rb_err:#}",
                resume_id
            );
        }
        return Err(err);
    }
    Ok(())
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
        let now = now_sync_timestamp();
        let sha_norm = new_sha256.trim().to_ascii_lowercase();
        let snapshot: ResumeSnapshot = {
            let mut conn = db.write_conn();
            let tx = conn.transaction()?;
            let snap = match snapshot_resume_conn(&tx, resume_id) {
                Ok(s) => s,
                Err(err) => {
                    let _ = std::fs::remove_file(&staged_docx);
                    return Err(err);
                }
            };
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
                    &docx_name,
                    &docx_path_str,
                    file_size,
                    &text,
                    "digital",
                    &sha_norm,
                    &now,
                    resume_id
                ],
            )?;
            if affected == 0 {
                let _ = std::fs::remove_file(&staged_docx);
                anyhow::bail!("Resume '{}' not found", resume_id);
            }
            crate::db::sync::clear_sync_conflict_for_row(
                &tx,
                crate::models::SyncTable::CandidateResumes,
                resume_id,
            )?;
            update_candidate_profile_in_tx(&tx, candidate_id, &update)?;
            tx.commit().inspect_err(|_| {
                let _ = std::fs::remove_file(&staged_docx);
            })?;
            snap
        };
        finalize_rename_or_rollback(
            db,
            &staged_docx,
            &docx_target,
            resume_id,
            &snapshot,
            candidate_id,
            existing,
        )?;
        if path != docx_target {
            old_file_to_delete = Some(target_resume.file_path.clone());
        }
    } else {
        let (raw_text, parse_method, _) = extract_for_reparse(path, engine)?;
        let update =
            build_profile_update_from_text(db, existing, &raw_text, &target_resume.file_name);
        let now = now_sync_timestamp();
        let mut conn = db.write_conn();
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
        update_candidate_profile_in_tx(&tx, candidate_id, &update)?;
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
    fn finalize_rename_or_rollback_restores_resume_and_profile_on_rename_failure() {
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

        let (snapshot, mut new_profile_patch) = {
            let mut conn = db.write_conn();
            let tx = conn.transaction().unwrap();
            let snap = snapshot_resume_conn(&tx, &resume.id).unwrap();
            tx.execute(
                "UPDATE candidate_resumes SET file_name = 'new.docx', file_path = '/managed/new.docx', raw_text = 'new text' WHERE id = ?1",
                rusqlite::params![&resume.id],
            )
            .unwrap();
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
                source: Some(profile.source.clone()),
                tags: profile.tags.clone(),
                notes: profile.notes.clone(),
                status: Some(profile.status.clone()),
            };
            update_candidate_profile_in_tx(&tx, &profile.id, &patch).unwrap();
            tx.commit().unwrap();
            (snap, patch)
        };
        let _ = &mut new_profile_patch;

        let temp_dir = tempfile::tempdir().unwrap();
        let staged = temp_dir.path().join(".reparse-test.docx.tmp");
        std::fs::write(&staged, b"staged bytes").unwrap();
        // Destination parent directory does not exist -> rename fails.
        let missing_dest = temp_dir.path().join("no_such_dir").join("target.docx");

        let err = finalize_rename_or_rollback(
            &db,
            &staged,
            &missing_dest,
            &resume.id,
            &snapshot,
            &profile.id,
            &profile,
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
    }
}
