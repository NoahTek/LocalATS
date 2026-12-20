use localats_core::models::NewCandidateProfile;
use localats_core::services::ats::{self, PatchCandidateProfile};

use crate::dto::{
    CandidateDetailsResponse, CandidateProfileDto, CandidateSearchEntryDto, CreateCandidateRequest,
    DEFAULT_MAX_RESUME_CHARS, DEFAULT_SEARCH_LIMIT, DeleteCandidateRequest,
    DeleteCandidateResponse, GetCandidateDetailsRequest, MAX_SEARCH_LIMIT,
    SearchCandidatesRequest, SearchCandidatesResponse, UpdateCandidateRequest,
    require_delete_confirmation, validate_limit, validate_resume_chars,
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
    let source = req
        .source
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
            let details = ats::get_candidate_details(&db, candidate_id)
                .map_err(|e| McpAppError::from(ats::map_ats_err_str(&e)))?
                .ok_or_else(|| {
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
    let candidate_id = req.candidate_id;
    let patch: PatchCandidateProfile = req.into();

    state
        .run_blocking(move |db| {
            let profile = ats::patch_candidate(&db, candidate_id, patch)?;
            Ok(profile.into())
        })
        .await
}

/// Permanently delete a candidate profile and all cascading records and stored resume files.
pub async fn delete_candidate(
    state: &McpState,
    req: DeleteCandidateRequest,
) -> Result<DeleteCandidateResponse, McpAppError> {
    state.ensure_writable()?;
    require_delete_confirmation(
        req.confirm,
        "candidate",
        "all job applications, notes, tags, calendar events, and stored resume files on disk",
    )?;
    let candidate_id = req.candidate_id;

    state
        .run_blocking(move |db| {
            ats::delete_candidate(&db, candidate_id)
                .map_err(|e| McpAppError::from(ats::map_ats_err_str(&e)))?;
            Ok(DeleteCandidateResponse {
                deleted_candidate_id: candidate_id,
                status: "deleted".to_string(),
            })
        })
        .await
}
