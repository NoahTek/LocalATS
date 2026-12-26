use std::path::Path;

use anyhow::{Context, Result};
use uuid::Uuid;

use crate::db::Database;
use crate::services::storage::{compute_file_sha256, FileKind};

use super::super::extract::run_ocr_fallback_with_audit;
use super::super::{
    extract_text_from_file_with_method, parse_candidate_metadata_with_aliases, AuditFlag,
    OcrEngine, ResumePreviewItem,
};
use super::commit::{
    delete_stored_resume_files, get_resume_storage_dir, is_in_resume_storage_dir,
};
use super::staging::is_in_staging_dir;
use super::{
    build_merged_profile_update, build_preview_item_from_text, preview_error_item,
    sanitize_resume_filename, CandidateProfilePatch,
};

/// Extract text for an explicit re-parse request, forcing PDF OCR when a non-off engine is requested.
fn extract_for_reparse(path: &Path, engine: OcrEngine) -> Result<(String, &'static str, Vec<AuditFlag>)> {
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

    let mut old_file_to_delete: Option<String> = None;
    let (raw_text, effective_file_name) =
        if super::super::extract::normalize_doc_to_docx_path(path, &docx_target) {
            let text = match super::super::extract::extract_text_from_docx(&docx_target) {
                Ok(t) => t,
                Err(err) => {
                    let _ = std::fs::remove_file(&docx_target);
                    return Err(err);
                }
            };
            let file_size = std::fs::metadata(&docx_target).map(|m| m.len() as i64).ok();
            let new_sha256 = compute_file_sha256(&docx_target).map_err(|err| {
                let _ = std::fs::remove_file(&docx_target);
                err
            })?;
            let docx_path_str = docx_target
                .to_str()
                .ok_or_else(|| {
                    let _ = std::fs::remove_file(&docx_target);
                    anyhow::anyhow!("Target DOCX path is not valid UTF-8: {:?}", docx_target)
                })?
                .to_string();
            if let Err(err) = db.update_resume_file_and_text(
                resume_id,
                &docx_name,
                &docx_path_str,
                file_size,
                &text,
                "digital",
            ) {
                let _ = std::fs::remove_file(&docx_target);
                return Err(err);
            }
            if path != docx_target {
                old_file_to_delete = Some(target_resume.file_path.clone());
            }
            db.force_mark_file_remote_removed(FileKind::Resume, resume_id)?;
            db.mark_file_pending_upload(FileKind::Resume, resume_id, &new_sha256)?;
            (text, docx_name)
        } else {
            let (raw_text, parse_method, _) = extract_for_reparse(path, engine)?;
            db.update_resume_raw_text(resume_id, &raw_text, parse_method)?;
            (raw_text, target_resume.file_name.clone())
        };

    let aliases = db.list_skill_aliases().unwrap_or_default();
    let parsed = parse_candidate_metadata_with_aliases(&raw_text, &effective_file_name, &aliases);
    let existing = &details.profile;

    let update = build_merged_profile_update(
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
    );
    db.update_candidate_profile(candidate_id, &update)?;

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
        let temp_file = std::env::temp_dir().join(format!("localats_outside_{}.pdf", Uuid::new_v4()));
        std::fs::write(&temp_file, b"%PDF-1.4 outside").unwrap();

        let item = reparse_staged_resume(
            &db,
            &temp_file.to_string_lossy(),
            "outside.pdf",
            "off",
        );
        let _ = std::fs::remove_file(&temp_file);

        assert_eq!(item.status, "error");
        assert!(
            item.error_message
                .as_deref()
                .unwrap_or_default()
                .contains("Invalid or expired staged file reference")
        );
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
}
