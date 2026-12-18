use std::path::Path;

use anyhow::Result;
use uuid::Uuid;

use crate::db::Database;
use crate::models::UpdateCandidateProfile;

use super::super::{
    extract_text_from_file_with_method, has_usable_resume_text,
    parse_candidate_metadata_with_aliases, run_ocr_fallback_with_method, OcrEngine,
    ResumePreviewItem,
};
use super::{non_empty_json, preview_error_item};

/// Extract text for an explicit re-parse request, forcing PDF OCR when a non-off engine is requested.
fn extract_for_reparse(path: &Path, engine: OcrEngine) -> Result<(String, &'static str)> {
    let is_pdf = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));

    if is_pdf && engine != OcrEngine::Off {
        if let Some(pair) = run_ocr_fallback_with_method(path, engine) {
            return Ok(pair);
        }
    }
    extract_text_from_file_with_method(path, engine)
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
    let extracted = extract_for_reparse(path, engine);

    let id = Uuid::new_v4().to_string();
    match extracted {
        Ok((raw_text, parse_method)) => {
            if !has_usable_resume_text(&raw_text) {
                return preview_error_item(
                    id,
                    staged_path.to_string(),
                    file_name.to_string(),
                    raw_text,
                    parse_method.to_string(),
                    "No readable text extracted (possibly a scanned or image-only PDF)".to_string(),
                );
            }

            let aliases = db.list_skill_aliases().unwrap_or_default();
            let parsed = parse_candidate_metadata_with_aliases(&raw_text, file_name, &aliases);
            let mut status = "ready".to_string();
            let mut duplicate_candidate_id = None;
            if let Some(ref email) = parsed.email {
                let norm = email.trim().to_lowercase();
                if let Ok(Some(existing)) = db.get_candidate_by_email(&norm) {
                    status = "duplicate".to_string();
                    duplicate_candidate_id = Some(existing.id);
                }
            } else {
                status = "missing_email".to_string();
            }

            let highest_education = parsed.educations.first().map(|e| e.canonical.clone());
            ResumePreviewItem {
                id,
                staged_path: staged_path.to_string(),
                file_name: file_name.to_string(),
                first_name: parsed.first_name,
                last_name: parsed.last_name,
                email: parsed.email,
                phone: parsed.phone,
                linkedin_url: parsed.linkedin_url,
                current_title: parsed.current_title,
                current_company: parsed.current_company,
                location: parsed.location,
                highest_education,
                educations: parsed.educations,
                experiences: parsed.experiences,
                total_experience_years: parsed.total_experience_years,
                additional_links: parsed.additional_links,
                certifications: parsed.certifications,
                languages: parsed.languages,
                audit_flags: parsed.audit_flags,
                tags: parsed.tags.join(", "),
                raw_text_len: raw_text.len(),
                raw_text,
                parse_method: parse_method.to_string(),
                status,
                duplicate_candidate_id,
                error_message: None,
            }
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
    candidate_id: i64,
    resume_id: i64,
    ocr_engine: &str,
) -> Result<crate::services::ats::CandidateDetails> {
    let details = crate::services::ats::get_candidate_details(db, candidate_id)
        .map_err(anyhow::Error::msg)?
        .ok_or_else(|| anyhow::anyhow!("Candidate not found"))?;
    let target_resume = details
        .resumes
        .iter()
        .find(|r| r.id == resume_id)
        .ok_or_else(|| anyhow::anyhow!("Resume not found for candidate"))?;

    let path = Path::new(&target_resume.file_path);
    let engine = OcrEngine::from_str_lossy(ocr_engine);

    let docx_name = super::super::extract::normalized_docx_display_name(&target_resume.file_name);
    let docx_target = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!("{}_{}", Uuid::new_v4(), docx_name));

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
            let docx_path_str = docx_target.to_string_lossy().to_string();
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
                let _ = std::fs::remove_file(path);
            }
            (text, docx_name)
        } else {
            let (raw_text, parse_method) = extract_for_reparse(path, engine)?;
            db.update_resume_raw_text(resume_id, &raw_text, parse_method)?;
            (raw_text, target_resume.file_name.clone())
        };

    let aliases = db.list_skill_aliases().unwrap_or_default();
    let parsed = parse_candidate_metadata_with_aliases(&raw_text, &effective_file_name, &aliases);
    let existing = &details.profile;

    let highest_education = parsed
        .educations
        .first()
        .map(|e| e.canonical.clone())
        .or_else(|| existing.highest_education.clone());

    db.update_candidate_profile(
        candidate_id,
        &UpdateCandidateProfile {
            first_name: if parsed.first_name.trim().is_empty() {
                existing.first_name.clone()
            } else {
                parsed.first_name
            },
            last_name: parsed.last_name,
            email: parsed.email.or_else(|| existing.email.clone()),
            phone: parsed.phone.or_else(|| existing.phone.clone()),
            linkedin_url: parsed.linkedin_url.or_else(|| existing.linkedin_url.clone()),
            current_company: parsed.current_company.or_else(|| existing.current_company.clone()),
            current_title: parsed.current_title.or_else(|| existing.current_title.clone()),
            location: parsed.location.or_else(|| existing.location.clone()),
            highest_education,
            educations_json: non_empty_json(&parsed.educations)
                .or_else(|| existing.educations_json.clone()),
            total_experience_years: parsed
                .total_experience_years
                .or(existing.total_experience_years),
            experiences_json: non_empty_json(&parsed.experiences)
                .or_else(|| existing.experiences_json.clone()),
            additional_links_json: non_empty_json(&parsed.additional_links)
                .or_else(|| existing.additional_links_json.clone()),
            certifications_json: non_empty_json(&parsed.certifications)
                .or_else(|| existing.certifications_json.clone()),
            languages_json: non_empty_json(&parsed.languages)
                .or_else(|| existing.languages_json.clone()),
            source: Some(existing.source.clone()),
            tags: if parsed.tags.is_empty() {
                existing.tags.clone()
            } else {
                Some(parsed.tags.join(", "))
            },
            notes: existing.notes.clone(),
            status: None,
        },
    )?;

    crate::services::ats::get_candidate_details(db, candidate_id)
        .map_err(anyhow::Error::msg)?
        .ok_or_else(|| anyhow::anyhow!("Candidate not found"))
}
