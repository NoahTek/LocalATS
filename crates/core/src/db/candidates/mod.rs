mod applications;
mod profiles;
mod resumes;
mod search;

use crate::models::{CandidateProfile, CandidateResume};

pub(super) const CANDIDATE_PROFILE_COLS: &str = "\
    id, first_name, last_name, email, phone, linkedin_url, current_company, current_title, \
    source, tags, notes, created_at, updated_at, location, highest_education, educations_json, \
    total_experience_years, experiences_json, additional_links_json, certifications_json, languages_json, status";

pub(super) const CANDIDATE_PROFILE_P_COLS: &str = "\
    p.id, p.first_name, p.last_name, p.email, p.phone, p.linkedin_url, p.current_company, p.current_title, \
    p.source, p.tags, p.notes, p.created_at, p.updated_at, p.location, p.highest_education, p.educations_json, \
    p.total_experience_years, p.experiences_json, p.additional_links_json, p.certifications_json, p.languages_json, p.status";

pub(super) fn map_candidate_profile_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<CandidateProfile> {
    Ok(CandidateProfile {
        id: row.get(0)?,
        first_name: row.get(1)?,
        last_name: row.get(2)?,
        email: row.get(3)?,
        phone: row.get(4)?,
        linkedin_url: row.get(5)?,
        current_company: row.get(6)?,
        current_title: row.get(7)?,
        source: row.get(8)?,
        tags: row.get(9)?,
        notes: row.get(10)?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
        location: row.get(13)?,
        highest_education: row.get(14)?,
        educations_json: row.get(15)?,
        total_experience_years: row.get(16)?,
        experiences_json: row.get(17)?,
        additional_links_json: row.get(18)?,
        certifications_json: row.get(19)?,
        languages_json: row.get(20)?,
        status: row.get(21)?,
    })
}

pub(super) fn map_candidate_resume_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<CandidateResume> {
    Ok(CandidateResume {
        id: row.get(0)?,
        candidate_profile_id: row.get(1)?,
        file_name: row.get(2)?,
        file_path: row.get(3)?,
        file_size: row.get(4)?,
        raw_text: row.get(5)?,
        parse_method: row.get(6)?,
        uploaded_at: row.get(7)?,
    })
}
