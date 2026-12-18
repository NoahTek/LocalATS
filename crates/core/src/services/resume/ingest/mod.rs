use std::collections::HashSet;

use serde::Serialize;

use crate::db::Database;

use super::{has_usable_resume_text, parse_candidate_metadata_with_aliases, ResumePreviewItem};

mod commit;
mod reparse;
mod staging;

pub use commit::{
    commit_reviewed_resumes, commit_reviewed_resumes_checked, delete_stored_resume_files,
    get_resume_storage_dir, ingest_resume_file, open_resume_in_external_viewer,
};
pub use reparse::{reparse_candidate_resume, reparse_staged_resume};
pub use staging::{
    cleanup_stale_staging_dirs, get_resume_staging_dir, is_in_staging_dir, preview_resume_files,
};

pub(super) fn non_empty_json<T: Serialize>(items: &[T]) -> Option<String> {
    (!items.is_empty())
        .then(|| serde_json::to_string(items).ok())
        .flatten()
}

pub(super) fn preview_error_item(
    id: String,
    staged_path: String,
    file_name: String,
    raw_text: String,
    parse_method: String,
    error_message: String,
) -> ResumePreviewItem {
    ResumePreviewItem {
        id,
        staged_path,
        file_name,
        first_name: String::new(),
        last_name: String::new(),
        email: None,
        phone: None,
        linkedin_url: None,
        current_title: None,
        current_company: None,
        location: None,
        highest_education: None,
        educations: Vec::new(),
        experiences: Vec::new(),
        total_experience_years: None,
        additional_links: Vec::new(),
        certifications: Vec::new(),
        languages: Vec::new(),
        audit_flags: Vec::new(),
        tags: String::new(),
        raw_text_len: raw_text.len(),
        raw_text,
        parse_method,
        status: "error".to_string(),
        duplicate_candidate_id: None,
        error_message: Some(error_message),
    }
}

pub(super) fn build_preview_item_from_text(
    db: &Database,
    id: String,
    staged_path: String,
    file_name: String,
    raw_text: String,
    parse_method: String,
    seen_emails: Option<&mut HashSet<String>>,
) -> ResumePreviewItem {
    if !has_usable_resume_text(&raw_text) {
        return preview_error_item(
            id,
            staged_path,
            file_name,
            raw_text,
            parse_method,
            "No readable text extracted (possibly a scanned or image-only PDF)".to_string(),
        );
    }

    let aliases = db.list_skill_aliases().unwrap_or_default();
    let parsed = parse_candidate_metadata_with_aliases(&raw_text, &file_name, &aliases);
    let mut status = "ready".to_string();
    let mut duplicate_candidate_id = None;
    let mut error_message = None;

    if let Some(ref email) = parsed.email {
        let norm_email = email.trim().to_lowercase();
        if let Ok(Some(existing)) = db.get_candidate_by_email(&norm_email) {
            status = "duplicate".to_string();
            duplicate_candidate_id = Some(existing.id);
        } else if let Some(seen) = seen_emails {
            if !seen.insert(norm_email) {
                status = "duplicate".to_string();
                error_message = Some("Duplicate email in this upload batch".to_string());
            }
        }
    } else {
        status = "missing_email".to_string();
    }

    let highest_education = parsed.educations.first().map(|e| e.canonical.clone());
    ResumePreviewItem {
        id,
        staged_path,
        file_name,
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
        parse_method,
        status,
        duplicate_candidate_id,
        error_message,
    }
}
