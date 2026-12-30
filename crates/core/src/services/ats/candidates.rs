use serde::{Deserialize, Serialize};

use super::{map_db_err, merge_opt_copy, merge_opt_text, AtsError};
use crate::db::Database;
use crate::models::calendar::deserialize_double_option;
use crate::models::{
    CandidateNote, CandidatePoolEntry, CandidateProfile, CandidateResume, JobApplication,
    NewCandidateProfile, NewJobApplication, SubmissionDetail, UpdateCandidateProfile,
};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PatchCandidateProfile {
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub email: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub phone: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub linkedin_url: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub current_company: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub current_title: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub location: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub highest_education: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub educations_json: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub total_experience_years: Option<Option<f32>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub experiences_json: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub additional_links_json: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub certifications_json: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub languages_json: Option<Option<String>>,
    pub source: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub tags: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub notes: Option<Option<String>>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CandidateDetails {
    pub profile: CandidateProfile,
    pub submissions: Vec<SubmissionDetail>,
    pub notes: Vec<CandidateNote>,
    pub resumes: Vec<CandidateResume>,
}

/// Build a safe SQLite FTS5 boolean query from user input.
pub fn sanitize_fts_query(query: &str) -> String {
    Database::build_fts_query(query).unwrap_or_default()
}

/// Search candidates using FTS5, falling back to listing all candidates when the sanitized query is empty.
pub fn search_candidates(
    db: &Database,
    query: &str,
    limit: Option<usize>,
) -> Result<Vec<CandidateProfile>, AtsError> {
    let clean_query = sanitize_fts_query(query);
    if clean_query.is_empty() {
        let mut profiles = db.list_candidate_profiles(None).map_err(map_db_err)?;
        if let Some(lim) = limit {
            profiles.truncate(lim);
        }
        return Ok(profiles);
    }

    db.search_candidates_fts(&clean_query, limit.unwrap_or(50))
        .map_err(map_db_err)
}

/// Fetch a candidate's profile, submissions, notes, and attached resumes.
pub fn get_candidate_details(
    db: &Database,
    candidate_id: &str,
) -> Result<Option<CandidateDetails>, AtsError> {
    let Some(profile) = db.get_candidate_profile(candidate_id).map_err(map_db_err)? else {
        return Ok(None);
    };

    let submissions = db
        .list_submissions_for_candidate(candidate_id)
        .map_err(map_db_err)?;
    let notes = db
        .list_notes_for_candidate(candidate_id)
        .map_err(map_db_err)?;
    let resumes = db
        .list_resumes_for_candidate(candidate_id)
        .map_err(map_db_err)?;

    Ok(Some(CandidateDetails {
        profile,
        submissions,
        notes,
        resumes,
    }))
}

/// Normalize and update a candidate profile.
pub fn update_candidate(
    db: &Database,
    candidate_id: &str,
    mut profile: UpdateCandidateProfile,
) -> Result<CandidateProfile, AtsError> {
    profile.first_name = profile.first_name.trim().to_string();
    profile.last_name = profile.last_name.trim().to_string();
    if profile.first_name.is_empty() {
        return Err(AtsError::Validation(
            "First name cannot be empty.".to_string(),
        ));
    }
    if let Some(status) = profile.status.take() {
        let trimmed = status.trim().to_ascii_lowercase();
        if !trimmed.is_empty() {
            if !matches!(trimmed.as_str(), "active" | "archived") {
                return Err(AtsError::Validation(format!(
                    "Invalid candidate status: {status}"
                )));
            }
            profile.status = Some(trimmed);
        }
    }
    db.update_candidate_profile(candidate_id, &profile)
        .map_err(map_db_err)
}

/// Soft-delete a candidate profile and tombstone its resumes.
/// On-disk blobs are retained for `TOMBSTONE_BLOB_RETENTION_DAYS` and reclaimed by tombstone GC.
pub fn delete_candidate(db: &Database, candidate_id: &str) -> Result<(), AtsError> {
    let _paths = db
        .delete_candidate_profile(candidate_id)
        .map_err(map_db_err)?;
    Ok(())
}

/// Delete a job application (undo/remove a candidate's submission).
pub fn delete_job_application(db: &Database, application_id: &str) -> Result<(), AtsError> {
    db.delete_job_application(application_id)
        .map_err(map_db_err)
}

/// Partially update a candidate profile, preserving omitted fields and clearing `Some(None)` nullable fields.
pub fn patch_candidate(
    db: &Database,
    candidate_id: &str,
    patch: PatchCandidateProfile,
) -> Result<CandidateProfile, AtsError> {
    db.patch_candidate_tx(
        candidate_id,
        |existing| {
            let existing = existing
                .ok_or_else(|| AtsError::NotFound(format!("Candidate {candidate_id} not found")))?;

            let first_name = match patch.first_name {
                Some(f) => {
                    let trimmed = f.trim();
                    if trimmed.is_empty() {
                        return Err(AtsError::Validation(
                            "First name cannot be empty.".to_string(),
                        ));
                    }
                    trimmed.to_string()
                }
                None => existing.first_name,
            };

            let last_name = match patch.last_name {
                Some(l) => l.trim().to_string(),
                None => existing.last_name,
            };

            let source = match patch.source {
                Some(s) => {
                    let trimmed = s.trim();
                    if trimmed.is_empty() {
                        return Err(AtsError::Validation("Source cannot be empty.".to_string()));
                    }
                    Some(trimmed.to_string())
                }
                None => Some(existing.source),
            };

            let status = match patch.status {
                Some(s) => {
                    let trimmed = s.trim().to_ascii_lowercase();
                    if !matches!(trimmed.as_str(), "active" | "archived") {
                        return Err(AtsError::Validation(format!(
                            "Invalid candidate status: {s}"
                        )));
                    }
                    Some(trimmed)
                }
                None => Some(existing.status),
            };

            Ok(UpdateCandidateProfile {
                first_name,
                last_name,
                email: merge_opt_text(existing.email, patch.email),
                phone: merge_opt_text(existing.phone, patch.phone),
                linkedin_url: merge_opt_text(existing.linkedin_url, patch.linkedin_url),
                current_company: merge_opt_text(existing.current_company, patch.current_company),
                current_title: merge_opt_text(existing.current_title, patch.current_title),
                location: merge_opt_text(existing.location, patch.location),
                highest_education: merge_opt_text(
                    existing.highest_education,
                    patch.highest_education,
                ),
                educations_json: merge_opt_text(existing.educations_json, patch.educations_json),
                total_experience_years: merge_opt_copy(
                    existing.total_experience_years,
                    patch.total_experience_years,
                ),
                experiences_json: merge_opt_text(existing.experiences_json, patch.experiences_json),
                additional_links_json: merge_opt_text(
                    existing.additional_links_json,
                    patch.additional_links_json,
                ),
                certifications_json: merge_opt_text(
                    existing.certifications_json,
                    patch.certifications_json,
                ),
                languages_json: merge_opt_text(existing.languages_json, patch.languages_json),
                source,
                tags: merge_opt_text(existing.tags, patch.tags),
                notes: merge_opt_text(existing.notes, patch.notes),
                status,
            })
        },
        map_db_err,
    )
}

pub fn create_candidate(
    db: &Database,
    mut profile: NewCandidateProfile,
) -> Result<CandidateProfile, AtsError> {
    profile.first_name = profile.first_name.trim().to_string();
    profile.last_name = profile.last_name.trim().to_string();
    if profile.first_name.is_empty() {
        return Err(AtsError::Validation(
            "First name cannot be empty.".to_string(),
        ));
    }
    db.create_candidate_profile(&profile).map_err(map_db_err)
}

pub fn query_talent_pool_paged(
    db: &Database,
    query: &str,
    source: Option<&str>,
    status: Option<&str>,
    tag: Option<&str>,
    limit: usize,
    offset: usize,
) -> Result<(Vec<CandidatePoolEntry>, bool), AtsError> {
    if limit == 0 {
        return Err(AtsError::Validation(
            "Limit must be at least 1.".to_string(),
        ));
    }
    let normalized_status = match status {
        Some(st) => {
            let normalized = st.trim().to_ascii_lowercase();
            if !matches!(normalized.as_str(), "active" | "archived") {
                return Err(AtsError::Validation(format!(
                    "Invalid candidate status filter: {st}"
                )));
            }
            Some(normalized)
        }
        None => None,
    };
    db.query_talent_pool_paged(
        query,
        source,
        normalized_status.as_deref(),
        tag,
        limit,
        offset,
    )
    .map_err(map_db_err)
}

pub fn submit_candidate_to_job(
    db: &Database,
    app: NewJobApplication,
) -> Result<JobApplication, AtsError> {
    db.submit_candidate_to_job(&app).map_err(map_db_err)
}

pub fn move_candidate_stage(
    db: &Database,
    application_id: &str,
    target_stage_id: &str,
    new_position: i32,
) -> Result<(), AtsError> {
    db.move_candidate_stage(application_id, target_stage_id, new_position)
        .map_err(map_db_err)
}

pub fn update_application_rating(
    db: &Database,
    application_id: &str,
    rating: Option<i32>,
) -> Result<(), AtsError> {
    db.update_application_rating(application_id, rating)
        .map_err(map_db_err)
}

pub fn update_application_status(
    db: &Database,
    application_id: &str,
    status: &str,
) -> Result<(), AtsError> {
    db.update_application_status(application_id, status)
        .map_err(map_db_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_talent_pool_paged_normalizes_status_filter() {
        let db = Database::open_in_memory().unwrap();
        let active = db
            .create_candidate_profile(&NewCandidateProfile {
                first_name: "Active".into(),
                last_name: "Candidate".into(),
                ..Default::default()
            })
            .unwrap();
        let archived = db
            .create_candidate_profile(&NewCandidateProfile {
                first_name: "Archived".into(),
                last_name: "Candidate".into(),
                ..Default::default()
            })
            .unwrap();
        db.write_conn()
            .execute(
                "UPDATE candidate_profiles SET status = 'archived' WHERE id = ?1",
                rusqlite::params![&archived.id],
            )
            .unwrap();

        for raw in ["ARCHIVED", " archived "] {
            let (rows, _) = query_talent_pool_paged(&db, "", None, Some(raw), None, 10, 0)
                .expect("valid status");
            assert_eq!(rows.len(), 1, "expected 1 archived row for status {raw:?}");
            assert_eq!(rows[0].profile.id, archived.id);
        }

        for raw in ["ACTIVE", " active "] {
            let (rows, _) = query_talent_pool_paged(&db, "", None, Some(raw), None, 10, 0)
                .expect("valid status");
            assert_eq!(rows.len(), 1, "expected 1 active row for status {raw:?}");
            assert_eq!(rows[0].profile.id, active.id);
        }
    }
}
