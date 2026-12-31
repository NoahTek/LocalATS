use std::path::Path;

use localats_core::services::ats;
use localats_core::services::resume::CommitResumeItem;

use crate::dto::{
    slice_chars, validate_resume_chars, CandidateDetailsResponse, CandidateResumeSummaryDto,
    CommitIngestResumesRequest, CommitIngestResumesResponse, DeleteCandidateResumeRequest,
    DeleteResumeResponse, GetResumeTextRequest, GetResumeTextResponse, IngestResumesRequest,
    IngestResumesResponse, IngestedResumeItemDto, PreviewIngestResumesRequest,
    PreviewIngestResumesResponse, ReparseCandidateResumeRequest, ResumePreviewSummaryDto,
    UpdateCandidateResumeTextRequest, DEFAULT_GET_RESUME_TEXT_CHARS, DEFAULT_MAX_RESUME_CHARS,
};
use crate::error::McpAppError;
use crate::state::McpState;

const MAX_INGEST_PATHS: usize = 100;
const MAX_INGEST_PATH_BYTES: usize = 4_096;
const MAX_COMMIT_ITEMS: usize = 200;
const MAX_RESUME_TEXT_BYTES: usize = 2 * 1024 * 1024; // 2 MiB
const MAX_COMMIT_RAW_TEXT_BYTES: usize = MAX_RESUME_TEXT_BYTES;
const MAX_COMMIT_BATCH_RAW_TEXT_BYTES: usize = 3 * 1024 * 1024; // 3 MiB total per batch (leaves 1 MiB headroom within 4 MiB transport caps)

fn looks_like_path(s: &str) -> bool {
    s.contains('/')
        || s.contains('\\')
        || (s.len() >= 2 && s.as_bytes()[0].is_ascii_alphabetic() && s.as_bytes()[1] == b':')
}

fn label_basename(label: &str) -> String {
    let normalized = label.replace('\\', "/");
    Path::new(&normalized)
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or("resume")
        .to_string()
}

fn sanitize_ingest_error_detail(detail: &str) -> &'static str {
    let lower = detail.to_ascii_lowercase();
    if lower.contains("invalid or expired staged file reference") {
        "invalid or expired staged file reference"
    } else if lower.contains("unsupported file type") {
        "unsupported file type (use PDF, DOCX, DOC, RTF, or ZIP)"
    } else if lower.contains("exceeds 25 mb limit") {
        "exceeds 25 MB limit"
    } else if lower.contains("128 mb cumulative decompressed limit") {
        "stopped after 128 MB cumulative decompressed limit"
    } else if lower.contains("stopped after inspecting") {
        "stopped after inspecting maximum zip entries"
    } else if lower.contains("stopped after") && lower.contains("resumes") {
        "stopped after maximum resumes in archive"
    } else if lower.contains("invalid zip") {
        "invalid zip archive"
    } else if lower.contains("failed to store file") {
        "failed to store resume file"
    } else if lower.contains("stored file path is not valid utf-8") {
        "stored file path is not valid UTF-8"
    } else if lower.contains("no such file or directory") || lower.contains("not found") {
        "file not found or inaccessible"
    } else if lower.contains("permission denied") {
        "permission denied"
    } else if lower.contains("no extracted text")
        || (lower.contains("empty") && lower.contains("text"))
    {
        "could not extract text from resume"
    } else {
        "failed to process resume file"
    }
}

fn is_safe_bare_filename(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return false;
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Some((stem, ext)) = trimmed.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty() && !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn sanitize_ingest_error(raw: &str, canonical_paths: &[String]) -> String {
    tracing::warn!(error = %raw, "Sanitized MCP resume ingest error");

    for canonical in canonical_paths {
        if let Some(rest) = raw.strip_prefix(canonical.as_str()) {
            if let Some(detail) = rest.strip_prefix(": ") {
                let label = label_basename(canonical);
                return format!("{label}: {}", sanitize_ingest_error_detail(detail));
            }
        }
    }

    if let Some((prefix, detail)) = raw.split_once(": ") {
        let label = if looks_like_path(prefix) {
            label_basename(prefix)
        } else if is_safe_bare_filename(prefix) {
            prefix.trim().to_string()
        } else {
            "resume".to_string()
        };
        let safe_label = if label.is_empty() {
            "resume".to_string()
        } else {
            label
        };
        format!("{safe_label}: {}", sanitize_ingest_error_detail(detail))
    } else {
        sanitize_ingest_error_detail(raw).to_string()
    }
}

fn sanitize_ingest_errors(errors: Vec<String>, canonical_paths: &[String]) -> Vec<String> {
    errors
        .into_iter()
        .map(|err| sanitize_ingest_error(&err, canonical_paths))
        .collect()
}

fn validate_non_empty_id(id: &str, field: &str) -> Result<(), McpAppError> {
    let trimmed = id.trim();
    if !crate::resources::is_valid_uuid(trimmed) {
        return Err(McpAppError::validation(format!(
            "'{field}' must be a non-empty canonical UUID string."
        )));
    }
    Ok(())
}

fn resolve_ingest_paths(
    state: &McpState,
    raw_paths: &[String],
) -> Result<Vec<String>, McpAppError> {
    let mut resolved = Vec::with_capacity(raw_paths.len());
    for (idx, raw) in raw_paths.iter().enumerate() {
        if raw.len() > MAX_INGEST_PATH_BYTES {
            return Err(McpAppError::validation(format!(
                "Ingest path at index {idx} exceeds maximum allowed length of {MAX_INGEST_PATH_BYTES} bytes."
            )));
        }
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

fn check_max_items(len: usize, max_items: usize, field: &str) -> Result<(), McpAppError> {
    if len > max_items {
        return Err(McpAppError::validation(format!(
            "'{field}' must contain at most {max_items} entries (got {len})."
        )));
    }
    Ok(())
}

fn check_string_vec_bounds(
    values: &[String],
    max_items: usize,
    max_bytes: usize,
    field: &str,
) -> Result<(), McpAppError> {
    check_max_items(values.len(), max_items, field)?;
    for (i, val) in values.iter().enumerate() {
        super::check_max_bytes(val, max_bytes, &format!("{field}[{i}]"))?;
    }
    Ok(())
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
        .run_heavy_blocking(move |db| {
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

            let errors = sanitize_ingest_errors(result.errors, &resolved_paths);
            Ok(IngestResumesResponse {
                ingested_count: ingested.len(),
                error_count: errors.len(),
                ingested,
                errors,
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
        .run_heavy_blocking(move |db| {
            let resolved_paths = resolve_ingest_paths(&state_for_paths, &paths)?;
            let result = ats::preview_ingest_resumes(&db, &resolved_paths);
            let items = result
                .items
                .into_iter()
                .map(|item| {
                    let mut dto = ResumePreviewSummaryDto::from_core(
                        item,
                        include_resume_text,
                        max_resume_chars,
                    );
                    if let Some(raw_err) = dto.error_message.take() {
                        tracing::warn!(error = %raw_err, "Sanitized MCP resume preview item error");
                        dto.error_message =
                            Some(sanitize_ingest_error_detail(&raw_err).to_string());
                    }
                    dto
                })
                .collect();

            let errors = sanitize_ingest_errors(result.errors, &resolved_paths);
            Ok(PreviewIngestResumesResponse { items, errors })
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
    let mut total_raw_text_bytes: usize = 0;
    for (idx, item) in req.items.iter().enumerate() {
        super::check_max_bytes(
            &item.staged_path,
            MAX_INGEST_PATH_BYTES,
            &format!("items[{idx}].staged_path"),
        )?;
        super::check_max_bytes(
            &item.file_name,
            super::MAX_SHORT_TEXT_BYTES,
            &format!("items[{idx}].file_name"),
        )?;
        super::check_max_bytes(
            &item.first_name,
            super::MAX_SHORT_TEXT_BYTES,
            &format!("items[{idx}].first_name"),
        )?;
        super::check_max_bytes(
            &item.last_name,
            super::MAX_SHORT_TEXT_BYTES,
            &format!("items[{idx}].last_name"),
        )?;
        super::check_opt_max_bytes(
            item.email.as_deref(),
            super::MAX_SHORT_TEXT_BYTES,
            &format!("items[{idx}].email"),
        )?;
        super::check_opt_max_bytes(
            item.phone.as_deref(),
            super::MAX_SHORT_TEXT_BYTES,
            &format!("items[{idx}].phone"),
        )?;
        super::check_opt_max_bytes(
            item.linkedin_url.as_deref(),
            super::MAX_SHORT_TEXT_BYTES,
            &format!("items[{idx}].linkedin_url"),
        )?;
        super::check_opt_max_bytes(
            item.current_title.as_deref(),
            super::MAX_SHORT_TEXT_BYTES,
            &format!("items[{idx}].current_title"),
        )?;
        super::check_opt_max_bytes(
            item.current_company.as_deref(),
            super::MAX_SHORT_TEXT_BYTES,
            &format!("items[{idx}].current_company"),
        )?;
        super::check_opt_max_bytes(
            item.location.as_deref(),
            super::MAX_SHORT_TEXT_BYTES,
            &format!("items[{idx}].location"),
        )?;
        super::check_opt_max_bytes(
            item.highest_education.as_deref(),
            super::MAX_SHORT_TEXT_BYTES,
            &format!("items[{idx}].highest_education"),
        )?;
        super::check_opt_max_bytes(
            item.parse_method.as_deref(),
            super::MAX_SHORT_TEXT_BYTES,
            &format!("items[{idx}].parse_method"),
        )?;
        check_max_items(
            item.educations.len(),
            super::MAX_LIST_INPUT_ITEMS,
            &format!("items[{idx}].educations"),
        )?;
        for (edu_idx, edu) in item.educations.iter().enumerate() {
            super::check_max_bytes(
                &edu.level,
                super::MAX_SHORT_TEXT_BYTES,
                &format!("items[{idx}].educations[{edu_idx}].level"),
            )?;
            super::check_opt_max_bytes(
                edu.specialization.as_deref(),
                super::MAX_SHORT_TEXT_BYTES,
                &format!("items[{idx}].educations[{edu_idx}].specialization"),
            )?;
            super::check_opt_max_bytes(
                edu.institution.as_deref(),
                super::MAX_SHORT_TEXT_BYTES,
                &format!("items[{idx}].educations[{edu_idx}].institution"),
            )?;
            super::check_max_bytes(
                &edu.canonical,
                super::MAX_SHORT_TEXT_BYTES,
                &format!("items[{idx}].educations[{edu_idx}].canonical"),
            )?;
        }
        check_max_items(
            item.experiences.len(),
            super::MAX_LIST_INPUT_ITEMS,
            &format!("items[{idx}].experiences"),
        )?;
        for (exp_idx, exp) in item.experiences.iter().enumerate() {
            super::check_opt_max_bytes(
                exp.title.as_deref(),
                super::MAX_SHORT_TEXT_BYTES,
                &format!("items[{idx}].experiences[{exp_idx}].title"),
            )?;
            super::check_opt_max_bytes(
                exp.company.as_deref(),
                super::MAX_SHORT_TEXT_BYTES,
                &format!("items[{idx}].experiences[{exp_idx}].company"),
            )?;
            super::check_opt_max_bytes(
                exp.start_date.as_deref(),
                super::MAX_SHORT_TEXT_BYTES,
                &format!("items[{idx}].experiences[{exp_idx}].start_date"),
            )?;
            super::check_opt_max_bytes(
                exp.end_date.as_deref(),
                super::MAX_SHORT_TEXT_BYTES,
                &format!("items[{idx}].experiences[{exp_idx}].end_date"),
            )?;
        }
        check_string_vec_bounds(
            &item.additional_links,
            super::MAX_LIST_INPUT_ITEMS,
            super::MAX_SHORT_TEXT_BYTES,
            &format!("items[{idx}].additional_links"),
        )?;
        check_string_vec_bounds(
            &item.certifications,
            super::MAX_LIST_INPUT_ITEMS,
            super::MAX_SHORT_TEXT_BYTES,
            &format!("items[{idx}].certifications"),
        )?;
        check_string_vec_bounds(
            &item.languages,
            super::MAX_LIST_INPUT_ITEMS,
            super::MAX_SHORT_TEXT_BYTES,
            &format!("items[{idx}].languages"),
        )?;
        super::check_opt_max_bytes(
            item.tags.as_deref(),
            super::MAX_MEDIUM_TEXT_BYTES,
            &format!("items[{idx}].tags"),
        )?;
        if let Some(ref raw_text) = item.raw_text {
            if raw_text.len() > MAX_COMMIT_RAW_TEXT_BYTES {
                return Err(McpAppError::validation(format!(
                    "Item {idx} 'raw_text' exceeds maximum allowed size of {MAX_COMMIT_RAW_TEXT_BYTES} bytes (got {}).",
                    raw_text.len()
                )));
            }
            total_raw_text_bytes = total_raw_text_bytes.saturating_add(raw_text.len());
            if total_raw_text_bytes > MAX_COMMIT_BATCH_RAW_TEXT_BYTES {
                return Err(McpAppError::validation(format!(
                    "Total 'raw_text' across commit batch exceeds maximum allowed size of {MAX_COMMIT_BATCH_RAW_TEXT_BYTES} bytes."
                )));
            }
        }
    }
    super::check_opt_max_bytes(req.source.as_deref(), super::MAX_SHORT_TEXT_BYTES, "source")?;
    super::check_opt_max_bytes(req.job_id.as_deref(), super::MAX_SHORT_TEXT_BYTES, "job_id")?;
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
            let result =
                ats::commit_ingest_resumes(&db, &items, source.as_deref(), job_id.as_deref(), true);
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

            let errors = sanitize_ingest_errors(result.errors, &[]);
            Ok(CommitIngestResumesResponse {
                created: result.created,
                updated: result.updated,
                skipped: result.skipped,
                submitted: result.submitted,
                ingested,
                errors,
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
        .run_heavy_blocking(move |db| {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dto::CommitResumeItemDto;
    use localats_core::db::Database;

    fn sample_commit_item(raw_text: Option<String>) -> CommitResumeItemDto {
        CommitResumeItemDto {
            staged_path: "/nonexistent/staging/sample.pdf".to_string(),
            file_name: "sample.pdf".to_string(),
            first_name: "Test".to_string(),
            last_name: "User".to_string(),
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
            tags: None,
            update_if_duplicate: false,
            raw_text,
            parse_method: None,
        }
    }

    #[tokio::test]
    async fn commit_ingest_resumes_rejects_oversized_raw_text() {
        let db = Database::open_in_memory().expect("in-memory db");
        let state = McpState::new(db, false);
        let req = CommitIngestResumesRequest {
            items: vec![sample_commit_item(Some(
                "x".repeat(MAX_COMMIT_RAW_TEXT_BYTES + 1),
            ))],
            source: None,
            job_id: None,
            include_resume_text: None,
        };

        let err = commit_ingest_resumes(&state, req)
            .await
            .expect_err("oversized raw_text must be rejected");
        assert!(
            matches!(err, McpAppError::Validation(_)),
            "expected validation error, got {err:?}"
        );
        assert!(
            err.to_string().contains("exceeds maximum allowed size"),
            "unexpected message: {err}"
        );
    }

    #[tokio::test]
    async fn commit_ingest_resumes_rejects_oversized_batch_total() {
        let db = Database::open_in_memory().expect("in-memory db");
        let state = McpState::new(db, false);
        // 2 items * 2 MiB = 4 MiB (> 3 MiB batch cap), while each item is within per-item cap.
        let items = (0..2)
            .map(|_| sample_commit_item(Some("x".repeat(MAX_COMMIT_RAW_TEXT_BYTES))))
            .collect();
        let req = CommitIngestResumesRequest {
            items,
            source: None,
            job_id: None,
            include_resume_text: None,
        };

        let err = commit_ingest_resumes(&state, req)
            .await
            .expect_err("oversized batch total raw_text must be rejected");
        assert!(
            matches!(err, McpAppError::Validation(_)),
            "expected validation error, got {err:?}"
        );
        assert!(
            err.to_string().contains("commit batch"),
            "unexpected message: {err}"
        );
    }

    #[tokio::test]
    async fn commit_ingest_resumes_rejects_oversized_string_and_array_fields() {
        use crate::dto::{EducationEntryDto, ExperienceEntryDto};

        let db = Database::open_in_memory().expect("in-memory db");
        let state = McpState::new(db, false);
        let too_long_short = "x".repeat(super::super::MAX_SHORT_TEXT_BYTES + 1);
        let too_long_path = "a".repeat(MAX_INGEST_PATH_BYTES + 1);

        type ReqMutator = Box<dyn FnOnce(&mut CommitIngestResumesRequest)>;
        let string_cases: Vec<(&str, ReqMutator)> = vec![
            (
                "staged_path",
                Box::new({
                    let v = too_long_path.clone();
                    move |r| r.items[0].staged_path = v
                }),
            ),
            (
                "email",
                Box::new({
                    let v = too_long_short.clone();
                    move |r| r.items[0].email = Some(v)
                }),
            ),
            (
                "phone",
                Box::new({
                    let v = too_long_short.clone();
                    move |r| r.items[0].phone = Some(v)
                }),
            ),
            (
                "linkedin_url",
                Box::new({
                    let v = too_long_short.clone();
                    move |r| r.items[0].linkedin_url = Some(v)
                }),
            ),
            (
                "current_title",
                Box::new({
                    let v = too_long_short.clone();
                    move |r| r.items[0].current_title = Some(v)
                }),
            ),
            (
                "current_company",
                Box::new({
                    let v = too_long_short.clone();
                    move |r| r.items[0].current_company = Some(v)
                }),
            ),
            (
                "location",
                Box::new({
                    let v = too_long_short.clone();
                    move |r| r.items[0].location = Some(v)
                }),
            ),
            (
                "highest_education",
                Box::new({
                    let v = too_long_short.clone();
                    move |r| r.items[0].highest_education = Some(v)
                }),
            ),
            (
                "parse_method",
                Box::new({
                    let v = too_long_short.clone();
                    move |r| r.items[0].parse_method = Some(v)
                }),
            ),
            (
                "job_id",
                Box::new({
                    let v = too_long_short.clone();
                    move |r| r.job_id = Some(v)
                }),
            ),
            (
                "educations",
                Box::new(|r| {
                    r.items[0].educations = (0..=super::super::MAX_LIST_INPUT_ITEMS)
                        .map(|_| EducationEntryDto {
                            level: "BS".to_string(),
                            specialization: None,
                            institution: None,
                            graduation_year: None,
                            rank: 1,
                            canonical: "BS".to_string(),
                        })
                        .collect();
                }),
            ),
            (
                "educations[0].canonical",
                Box::new({
                    let v = too_long_short.clone();
                    move |r| {
                        r.items[0].educations = vec![EducationEntryDto {
                            level: "BS".to_string(),
                            specialization: None,
                            institution: None,
                            graduation_year: None,
                            rank: 1,
                            canonical: v,
                        }];
                    }
                }),
            ),
            (
                "experiences",
                Box::new(|r| {
                    r.items[0].experiences = (0..=super::super::MAX_LIST_INPUT_ITEMS)
                        .map(|_| ExperienceEntryDto {
                            title: Some("Engineer".to_string()),
                            company: None,
                            start_date: None,
                            end_date: None,
                            is_current: false,
                        })
                        .collect();
                }),
            ),
            (
                "experiences[0].title",
                Box::new({
                    let v = too_long_short.clone();
                    move |r| {
                        r.items[0].experiences = vec![ExperienceEntryDto {
                            title: Some(v),
                            company: None,
                            start_date: None,
                            end_date: None,
                            is_current: false,
                        }];
                    }
                }),
            ),
            (
                "additional_links",
                Box::new(|r| {
                    r.items[0].additional_links = (0..=super::super::MAX_LIST_INPUT_ITEMS)
                        .map(|_| "https://example.com".to_string())
                        .collect();
                }),
            ),
            (
                "additional_links[0]",
                Box::new({
                    let v = too_long_short.clone();
                    move |r| r.items[0].additional_links = vec![v]
                }),
            ),
            (
                "certifications",
                Box::new(|r| {
                    r.items[0].certifications = (0..=super::super::MAX_LIST_INPUT_ITEMS)
                        .map(|_| "AWS".to_string())
                        .collect();
                }),
            ),
            (
                "languages",
                Box::new(|r| {
                    r.items[0].languages = (0..=super::super::MAX_LIST_INPUT_ITEMS)
                        .map(|_| "English".to_string())
                        .collect();
                }),
            ),
        ];

        for (field, mutate) in string_cases {
            let mut req = CommitIngestResumesRequest {
                items: vec![sample_commit_item(None)],
                source: None,
                job_id: None,
                include_resume_text: None,
            };
            mutate(&mut req);
            let err = commit_ingest_resumes(&state, req)
                .await
                .expect_err(&format!(
                    "expected validation error for oversized '{field}'"
                ));
            assert!(
                matches!(err, McpAppError::Validation(_)),
                "expected Validation error for '{field}', got {err:?}"
            );
            assert!(
                err.to_string().contains(field),
                "expected error for '{field}' to name the field, got: {err}"
            );
        }
    }

    #[tokio::test]
    async fn commit_ingest_resumes_rejects_path_traversal() {
        let db = Database::open_in_memory().expect("in-memory db");
        let state = McpState::new(db, false);
        let mut item = sample_commit_item(None);
        item.staged_path = "/tmp/../etc/passwd".to_string();
        item.file_name = "passwd.pdf".to_string();

        let req = CommitIngestResumesRequest {
            items: vec![item],
            source: None,
            job_id: None,
            include_resume_text: None,
        };

        let resp = commit_ingest_resumes(&state, req)
            .await
            .expect("commit_ingest_resumes returns per-item errors");
        assert_eq!(resp.created, 0);
        assert_eq!(resp.updated, 0);
        assert_eq!(resp.ingested.len(), 0);
        assert_eq!(
            resp.errors.len(),
            1,
            "expected 1 error, got {:?}",
            resp.errors
        );
    }

    #[test]
    fn sanitize_ingest_error_strips_canonical_paths_and_raw_chains() {
        let canonical = "/var/lib/localats/secret_root/nested/resume.pdf".to_string();
        let raw_anyhow = format!(
            "{canonical}: failed to read file: Caused by: /home/user/.local/share/localats/store/uuid_resume.pdf: permission denied (os error 13)"
        );
        let sanitized = sanitize_ingest_error(&raw_anyhow, std::slice::from_ref(&canonical));
        assert_eq!(sanitized, "resume.pdf: permission denied");
        assert!(!sanitized.contains("/var/lib/localats"));
        assert!(!sanitized.contains("/home/user"));
        assert!(!sanitized.contains("Caused by"));
        assert!(!sanitized.contains("os error"));

        let raw_unknown =
            "/opt/private/cv.bin: sqlx internal error at /opt/private/db.sqlite".to_string();
        let sanitized_unknown = sanitize_ingest_error(&raw_unknown, &[]);
        assert_eq!(sanitized_unknown, "cv.bin: failed to process resume file");
        assert!(!sanitized_unknown.contains("/opt/private"));
        assert!(!sanitized_unknown.contains("sqlx"));
        assert!(!sanitized_unknown.contains("db.sqlite"));

        let raw_staged = "resume.docx: invalid or expired staged file reference".to_string();
        assert_eq!(
            sanitize_ingest_error(&raw_staged, &[]),
            "resume.docx: invalid or expired staged file reference"
        );

        let raw_internal_prefix =
            "sqlx connection pool error: permission denied on secret table".to_string();
        assert_eq!(
            sanitize_ingest_error(&raw_internal_prefix, &[]),
            "resume: permission denied"
        );

        let raw_unsupported =
            format!("{canonical}: unsupported file type (use PDF, DOCX, DOC, RTF, or ZIP)");
        assert_eq!(
            sanitize_ingest_error(&raw_unsupported, &[canonical]),
            "resume.pdf: unsupported file type (use PDF, DOCX, DOC, RTF, or ZIP)"
        );
    }

    #[tokio::test]
    async fn ingest_and_reparse_return_busy_error_when_heavy_work_saturated() {
        let db = Database::open_in_memory().expect("in-memory db");
        let state = McpState::new(db, false)
            .with_heavy_work_acquire_timeout(std::time::Duration::from_millis(25));

        let mut permits = Vec::new();
        for _ in 0..crate::state::MAX_CONCURRENT_HEAVY_WORK {
            permits.push(
                state
                    .acquire_heavy_work_permit()
                    .await
                    .expect("acquire permit"),
            );
        }

        let ingest_err = ingest_resumes(
            &state,
            IngestResumesRequest {
                paths: vec!["/tmp/sample.pdf".to_string()],
                include_resume_text: Some(false),
            },
        )
        .await
        .expect_err("ingest_resumes should fail when heavy work is saturated");
        assert!(
            matches!(ingest_err, McpAppError::Validation(ref msg) if msg.contains("Server is busy processing other heavy operations")),
            "unexpected ingest_resumes error: {ingest_err:?}"
        );

        let reparse_err = reparse_candidate_resume(
            &state,
            ReparseCandidateResumeRequest {
                candidate_id: "01950000-0000-7000-8000-000000000001".to_string(),
                resume_id: "01950000-0000-7000-8000-000000000002".to_string(),
                ocr_engine: None,
                include_resume_text: Some(false),
            },
        )
        .await
        .expect_err("reparse_candidate_resume should fail when heavy work is saturated");
        assert!(
            matches!(reparse_err, McpAppError::Validation(ref msg) if msg.contains("Server is busy processing other heavy operations")),
            "unexpected reparse_candidate_resume error: {reparse_err:?}"
        );

        drop(permits);
    }
}
