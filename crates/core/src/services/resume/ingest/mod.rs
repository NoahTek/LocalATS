use serde::Serialize;

use super::ResumePreviewItem;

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
