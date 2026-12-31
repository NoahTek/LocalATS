use localats_core::models::NewCandidateProfile;
use localats_core::services::ats::{self, PatchCandidateProfile};

use crate::dto::{
    require_delete_confirmation, validate_limit, validate_resume_chars, CandidateDetailsResponse,
    CandidateProfileDto, CandidateSearchEntryDto, CreateCandidateRequest, DeleteCandidateRequest,
    DeleteCandidateResponse, GetCandidateDetailsRequest, SearchCandidatesRequest,
    SearchCandidatesResponse, UpdateCandidateRequest, DEFAULT_MAX_RESUME_CHARS,
    DEFAULT_SEARCH_LIMIT, MAX_SEARCH_LIMIT,
};
use crate::error::McpAppError;
use crate::state::McpState;

/// Search the global talent pool using FTS5 boolean queries or list bench candidates.
pub async fn search_candidates(
    state: &McpState,
    req: SearchCandidatesRequest,
) -> Result<SearchCandidatesResponse, McpAppError> {
    let limit = validate_limit(req.limit, DEFAULT_SEARCH_LIMIT, MAX_SEARCH_LIMIT)?;
    let offset = req.offset.unwrap_or(0);
    let query = req.query.unwrap_or_default();
    super::check_max_bytes(&query, super::MAX_SHORT_TEXT_BYTES, "query")?;
    super::check_opt_max_bytes(req.source.as_deref(), super::MAX_SHORT_TEXT_BYTES, "source")?;
    super::check_opt_max_bytes(req.tag.as_deref(), super::MAX_SHORT_TEXT_BYTES, "tag")?;
    let source = req
        .source
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let tag = req
        .tag
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let status = req.status.unwrap_or_default().as_str();

    state
        .run_blocking(move |db| {
            let (entries, has_more) = ats::query_talent_pool_paged(
                &db,
                &query,
                source.as_deref(),
                Some(status),
                tag.as_deref(),
                limit,
                offset,
            )?;
            let candidates: Vec<CandidateSearchEntryDto> =
                entries.into_iter().map(Into::into).collect();
            let total_returned = candidates.len();

            Ok(SearchCandidatesResponse {
                total_returned,
                limit,
                offset,
                has_more,
                candidates,
            })
        })
        .await
}

/// Fetch a candidate's full profile, job submissions, recruiter notes, and resume summaries.
pub async fn get_candidate_details(
    state: &McpState,
    req: GetCandidateDetailsRequest,
) -> Result<CandidateDetailsResponse, McpAppError> {
    let include_resume_text = req.include_resume_text.unwrap_or(false);
    let max_resume_chars = validate_resume_chars(req.max_resume_chars, DEFAULT_MAX_RESUME_CHARS)?;
    let candidate_id = req.candidate_id;

    state
        .run_blocking(move |db| {
            let details = ats::get_candidate_details(&db, &candidate_id)?.ok_or_else(|| {
                McpAppError::not_found(format!("Candidate {candidate_id} not found"))
            })?;

            Ok(CandidateDetailsResponse::from_core(
                details,
                include_resume_text,
                max_resume_chars,
            ))
        })
        .await
}

/// Create a new candidate profile in the global talent pool.
pub async fn create_candidate(
    state: &McpState,
    req: CreateCandidateRequest,
) -> Result<CandidateProfileDto, McpAppError> {
    state.ensure_writable()?;
    super::check_max_bytes(&req.first_name, super::MAX_SHORT_TEXT_BYTES, "first_name")?;
    super::check_opt_max_bytes(
        req.last_name.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "last_name",
    )?;
    super::check_opt_max_bytes(req.email.as_deref(), super::MAX_SHORT_TEXT_BYTES, "email")?;
    super::check_opt_max_bytes(req.phone.as_deref(), super::MAX_SHORT_TEXT_BYTES, "phone")?;
    super::check_opt_max_bytes(
        req.linkedin_url.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "linkedin_url",
    )?;
    super::check_opt_max_bytes(
        req.current_company.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "current_company",
    )?;
    super::check_opt_max_bytes(
        req.current_title.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "current_title",
    )?;
    super::check_opt_max_bytes(
        req.location.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "location",
    )?;
    super::check_opt_max_bytes(
        req.highest_education.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "highest_education",
    )?;
    super::check_opt_max_bytes(
        req.educations_json.as_deref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "educations_json",
    )?;
    super::check_opt_max_bytes(
        req.experiences_json.as_deref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "experiences_json",
    )?;
    super::check_opt_max_bytes(
        req.additional_links_json.as_deref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "additional_links_json",
    )?;
    super::check_opt_max_bytes(
        req.certifications_json.as_deref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "certifications_json",
    )?;
    super::check_opt_max_bytes(
        req.languages_json.as_deref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "languages_json",
    )?;
    super::check_opt_max_bytes(req.source.as_deref(), super::MAX_SHORT_TEXT_BYTES, "source")?;
    super::check_opt_max_bytes(req.tags.as_deref(), super::MAX_MEDIUM_TEXT_BYTES, "tags")?;
    super::check_opt_max_bytes(req.notes.as_deref(), super::MAX_MEDIUM_TEXT_BYTES, "notes")?;
    let new_profile: NewCandidateProfile = req.into();

    state
        .run_blocking(move |db| {
            let profile = ats::create_candidate(&db, new_profile)?;
            Ok(profile.into())
        })
        .await
}

/// Partially update a candidate profile, preserving omitted fields and clearing explicit nulls.
pub async fn update_candidate(
    state: &McpState,
    req: UpdateCandidateRequest,
) -> Result<CandidateProfileDto, McpAppError> {
    state.ensure_writable()?;
    super::check_opt_max_bytes(
        req.first_name.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "first_name",
    )?;
    super::check_opt_max_bytes(
        req.last_name.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "last_name",
    )?;
    super::check_opt_patch_max_bytes(req.email.as_ref(), super::MAX_SHORT_TEXT_BYTES, "email")?;
    super::check_opt_patch_max_bytes(req.phone.as_ref(), super::MAX_SHORT_TEXT_BYTES, "phone")?;
    super::check_opt_patch_max_bytes(
        req.linkedin_url.as_ref(),
        super::MAX_SHORT_TEXT_BYTES,
        "linkedin_url",
    )?;
    super::check_opt_patch_max_bytes(
        req.current_company.as_ref(),
        super::MAX_SHORT_TEXT_BYTES,
        "current_company",
    )?;
    super::check_opt_patch_max_bytes(
        req.current_title.as_ref(),
        super::MAX_SHORT_TEXT_BYTES,
        "current_title",
    )?;
    super::check_opt_patch_max_bytes(
        req.location.as_ref(),
        super::MAX_SHORT_TEXT_BYTES,
        "location",
    )?;
    super::check_opt_patch_max_bytes(
        req.highest_education.as_ref(),
        super::MAX_SHORT_TEXT_BYTES,
        "highest_education",
    )?;
    super::check_opt_patch_max_bytes(
        req.educations_json.as_ref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "educations_json",
    )?;
    super::check_opt_patch_max_bytes(
        req.experiences_json.as_ref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "experiences_json",
    )?;
    super::check_opt_patch_max_bytes(
        req.additional_links_json.as_ref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "additional_links_json",
    )?;
    super::check_opt_patch_max_bytes(
        req.certifications_json.as_ref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "certifications_json",
    )?;
    super::check_opt_patch_max_bytes(
        req.languages_json.as_ref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "languages_json",
    )?;
    super::check_opt_max_bytes(req.source.as_deref(), super::MAX_SHORT_TEXT_BYTES, "source")?;
    super::check_opt_patch_max_bytes(req.tags.as_ref(), super::MAX_MEDIUM_TEXT_BYTES, "tags")?;
    super::check_opt_patch_max_bytes(req.notes.as_ref(), super::MAX_MEDIUM_TEXT_BYTES, "notes")?;
    let candidate_id = req.candidate_id.clone();
    let patch: PatchCandidateProfile = req.into();

    state
        .run_blocking(move |db| {
            let profile = ats::patch_candidate(&db, &candidate_id, patch)?;
            Ok(profile.into())
        })
        .await
}

/// Soft-delete (tombstone for sync) a candidate profile and all cascading records; stored resume blobs are removed by deferred GC.
pub async fn delete_candidate(
    state: &McpState,
    req: DeleteCandidateRequest,
) -> Result<DeleteCandidateResponse, McpAppError> {
    state.ensure_writable()?;
    require_delete_confirmation(
        req.confirm,
        "candidate",
        "all job applications, notes, tags, calendar events, and resumes (stored resume blobs are removed by deferred GC)",
    )?;
    let candidate_id = req.candidate_id;

    state
        .run_blocking(move |db| {
            ats::delete_candidate(&db, &candidate_id)?;
            Ok(DeleteCandidateResponse {
                deleted_candidate_id: candidate_id,
                status: "deleted".to_string(),
            })
        })
        .await
}
