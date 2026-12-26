use localats_core::services::ats;
use localats_core::services::resume::CommitResumeItem;

use crate::dto::{
    CandidateDetailsResponse, CandidateResumeSummaryDto, CommitIngestResumesRequest,
    CommitIngestResumesResponse, DEFAULT_GET_RESUME_TEXT_CHARS, DEFAULT_MAX_RESUME_CHARS,
    DeleteCandidateResumeRequest, DeleteResumeResponse, GetResumeTextRequest,
    GetResumeTextResponse, IngestResumesRequest, IngestResumesResponse, IngestedResumeItemDto,
    PreviewIngestResumesRequest, PreviewIngestResumesResponse, ReparseCandidateResumeRequest,
    ResumePreviewSummaryDto, UpdateCandidateResumeTextRequest, slice_chars, validate_resume_chars,
};
use crate::error::McpAppError;
use crate::state::McpState;

const MAX_INGEST_PATHS: usize = 100;
const MAX_COMMIT_ITEMS: usize = 200;
const MAX_RESUME_TEXT_BYTES: usize = 2 * 1024 * 1024; // 2 MiB

fn validate_non_empty_id(id: &str, field: &str) -> Result<(), McpAppError> {
    if id.trim().is_empty() {
        return Err(McpAppError::validation(format!(
            "'{field}' must be a non-empty UUID string."
        )));
    }
    Ok(())
}

fn resolve_ingest_paths(state: &McpState, raw_paths: &[String]) -> Result<Vec<String>, McpAppError> {
    let mut resolved = Vec::with_capacity(raw_paths.len());
    for raw in raw_paths {
        let path = state.resolve_allowed_ingest_path(raw)?;
        let path_str = path.into_os_string().into_string().map_err(|_| {
            McpAppError::validation(format!("Ingest path '{raw}' is not valid UTF-8."))
        })?;
        resolved.push(path_str);
    }
    Ok(resolved)
}

/// Read the extracted `raw_text` of a stored resume in full or paginated character slices.
pub async fn get_resume_text(
    state: &McpState,
    req: GetResumeTextRequest,
) -> Result<GetResumeTextResponse, McpAppError> {
    if req.resume_id.is_none() && req.candidate_id.is_none() {
        return Err(McpAppError::validation(
            "Either 'resume_id' or 'candidate_id' must be provided.",
        ));
    }
    if let Some(ref id) = req.resume_id {
        validate_non_empty_id(id, "resume_id")?;
    }
    if let Some(ref cid) = req.candidate_id {
        validate_non_empty_id(cid, "candidate_id")?;
    }
    let max_chars = validate_resume_chars(req.max_chars, DEFAULT_GET_RESUME_TEXT_CHARS)?;
    let offset_chars = req.offset_chars.unwrap_or(0);
    let resume_id = req.resume_id;
    let candidate_id = req.candidate_id;

    state
        .run_blocking(move |db| {
            let resume = match (resume_id.as_deref(), candidate_id.as_deref()) {
                (Some(id), _) => ats::get_resume(&db, id)?,
                (None, Some(cid)) => ats::get_latest_resume_for_candidate(&db, cid)?,
                (None, None) => unreachable!("validated above"),
            };

            let raw = resume.raw_text.as_deref().unwrap_or("");
            let (text, total_chars, has_more) = slice_chars(raw, offset_chars, max_chars);
            let returned_chars = text.chars().count();

            Ok(GetResumeTextResponse {
                resume_id: resume.id,
                candidate_profile_id: resume.candidate_profile_id,
                file_name: resume.file_name,
                parse_method: resume.parse_method,
                total_chars,
                offset_chars,
                returned_chars,
                has_more,
                text,
            })
        })
        .await
}

/// Parse and directly ingest one or more local resume files into SQLite and managed storage.
pub async fn ingest_resumes(
    state: &McpState,
    req: IngestResumesRequest,
) -> Result<IngestResumesResponse, McpAppError> {
    state.ensure_writable()?;
    if req.paths.is_empty() {
        return Err(McpAppError::validation(
            "'paths' must contain at least one file path.",
        ));
    }
    if req.paths.len() > MAX_INGEST_PATHS {
        return Err(McpAppError::validation(format!(
            "'paths' must contain at most {MAX_INGEST_PATHS} file paths (got {}).",
            req.paths.len()
        )));
    }
    let include_resume_text = req.include_resume_text.unwrap_or(false);
    let paths = req.paths;
    let state_for_paths = state.clone();

    state
        .run_blocking(move |db| {
            let resolved_paths = resolve_ingest_paths(&state_for_paths, &paths)?;
            let result = ats::ingest_resumes(&db, &resolved_paths);
            let ingested: Vec<IngestedResumeItemDto> = result
                .ingested
                .into_iter()
                .map(|item| IngestedResumeItemDto {
                    profile: item.profile.into(),
                    resume: CandidateResumeSummaryDto::from_resume(
                        &item.resume,
                        include_resume_text,
                        DEFAULT_MAX_RESUME_CHARS,
                    ),
                })
                .collect();

            Ok(IngestResumesResponse {
                ingested_count: ingested.len(),
                error_count: result.errors.len(),
                ingested,
                errors: result.errors,
            })
        })
        .await
}

/// Stage and parse local resume files/ZIPs into a temporary batch without writing to SQLite.
pub async fn preview_ingest_resumes(
    state: &McpState,
    req: PreviewIngestResumesRequest,
) -> Result<PreviewIngestResumesResponse, McpAppError> {
    state.ensure_writable()?;
    if req.paths.is_empty() {
        return Err(McpAppError::validation(
            "'paths' must contain at least one file path.",
        ));
    }
    if req.paths.len() > MAX_INGEST_PATHS {
        return Err(McpAppError::validation(format!(
            "'paths' must contain at most {MAX_INGEST_PATHS} file paths (got {}).",
            req.paths.len()
        )));
    }
    let include_resume_text = req.include_resume_text.unwrap_or(false);
    let max_resume_chars = validate_resume_chars(req.max_resume_chars, DEFAULT_MAX_RESUME_CHARS)?;
    let paths = req.paths;
    let state_for_paths = state.clone();

    state
        .run_blocking(move |db| {
            let resolved_paths = resolve_ingest_paths(&state_for_paths, &paths)?;
            let result = ats::preview_ingest_resumes(&db, &resolved_paths);
            let items = result
                .items
                .into_iter()
                .map(|item| {
                    ResumePreviewSummaryDto::from_core(item, include_resume_text, max_resume_chars)
                })
                .collect();

            Ok(PreviewIngestResumesResponse {
                items,
                errors: result.errors,
            })
        })
        .await
}

/// Commit reviewed/staged resume items into SQLite and managed storage.
pub async fn commit_ingest_resumes(
    state: &McpState,
    req: CommitIngestResumesRequest,
) -> Result<CommitIngestResumesResponse, McpAppError> {
    state.ensure_writable()?;
    if req.items.is_empty() {
        return Err(McpAppError::validation(
            "'items' must contain at least one staged resume item.",
        ));
    }
    if req.items.len() > MAX_COMMIT_ITEMS {
        return Err(McpAppError::validation(format!(
            "'items' must contain at most {MAX_COMMIT_ITEMS} staged resume items (got {}).",
            req.items.len()
        )));
    }
    let include_resume_text = req.include_resume_text.unwrap_or(false);
    let items: Vec<CommitResumeItem> = req.items.into_iter().map(Into::into).collect();
    let source = req
        .source
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let job_id = req.job_id;

    state
        .run_blocking(move |db| {
            let result = ats::commit_ingest_resumes(
                &db,
                &items,
                source.as_deref(),
                job_id.as_deref(),
                true,
            );
            let ingested = result
                .ingested
                .into_iter()
                .map(|item| IngestedResumeItemDto {
                    profile: item.profile.into(),
                    resume: CandidateResumeSummaryDto::from_resume(
                        &item.resume,
                        include_resume_text,
                        DEFAULT_MAX_RESUME_CHARS,
                    ),
                })
                .collect();

            Ok(CommitIngestResumesResponse {
                created: result.created,
                updated: result.updated,
                skipped: result.skipped,
                submitted: result.submitted,
                ingested,
                errors: result.errors,
            })
        })
        .await
}

/// Re-extract text from an already-ingested resume using the specified or configured OCR engine.
pub async fn reparse_candidate_resume(
    state: &McpState,
    req: ReparseCandidateResumeRequest,
) -> Result<CandidateDetailsResponse, McpAppError> {
    state.ensure_writable()?;
    let include_resume_text = req.include_resume_text.unwrap_or(false);
    let candidate_id = req.candidate_id;
    let resume_id = req.resume_id;
    let ocr_engine = req.ocr_engine;

    state
        .run_blocking(move |db| {
            let engine_str = match ocr_engine {
                Some(engine) => engine.as_str().to_string(),
                None => ats::get_ocr_engine(&db).as_str().to_string(),
            };
            let details =
                ats::reparse_candidate_resume(&db, &candidate_id, &resume_id, &engine_str)?;
            Ok(CandidateDetailsResponse::from_core(
                details,
                include_resume_text,
                DEFAULT_MAX_RESUME_CHARS,
            ))
        })
        .await
}

/// Manually replace the extracted `raw_text` of a candidate's resume and re-index FTS5.
pub async fn update_candidate_resume_text(
    state: &McpState,
    req: UpdateCandidateResumeTextRequest,
) -> Result<CandidateDetailsResponse, McpAppError> {
    state.ensure_writable()?;
    if req.raw_text.len() > MAX_RESUME_TEXT_BYTES {
        return Err(McpAppError::validation(format!(
            "'raw_text' exceeds maximum allowed size of {MAX_RESUME_TEXT_BYTES} bytes (got {}).",
            req.raw_text.len()
        )));
    }
    let include_resume_text = req.include_resume_text.unwrap_or(false);
    let candidate_id = req.candidate_id;
    let resume_id = req.resume_id;
    let raw_text = req.raw_text;

    state
        .run_blocking(move |db| {
            let details =
                ats::update_candidate_resume_text(&db, &candidate_id, &resume_id, &raw_text)?;
            Ok(CandidateDetailsResponse::from_core(
                details,
                include_resume_text,
                DEFAULT_MAX_RESUME_CHARS,
            ))
        })
        .await
}

/// Soft-delete (tombstone for sync) a single resume record (stored blob removed by deferred GC), refreshing FTS5.
pub async fn delete_candidate_resume(
    state: &McpState,
    req: DeleteCandidateResumeRequest,
) -> Result<DeleteResumeResponse, McpAppError> {
    state.ensure_writable()?;
    let resume_id = req.resume_id;

    state
        .run_blocking(move |db| {
            ats::delete_candidate_resume(&db, &resume_id)?;
            Ok(DeleteResumeResponse {
                deleted_resume_id: resume_id,
                status: "deleted".to_string(),
            })
        })
        .await
}
