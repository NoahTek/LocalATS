use localats_core::services::ats;

use crate::dto::{
    CandidateSourceDto, CreateSourceRequest, CreateTagRequest, CustomSkillAliasDto,
    DeleteSkillAliasRequest, DeleteSkillAliasResponse, DeleteSourceRequest, DeleteSourceResponse,
    DeleteTagRequest, DeleteTagResponse, EmptyInput, ListSkillAliasesResponse, ListSourcesResponse,
    ListTagsResponse, NormalizeSkillsRequest, NormalizeSkillsResponse, RetagAllCandidatesResponse,
    TagRecordDto, UpdateSourceRequest, UpdateTagRequest, UpsertSkillAliasRequest,
};
use crate::error::McpAppError;
use crate::state::McpState;

pub async fn list_sources(
    state: &McpState,
    _req: EmptyInput,
) -> Result<ListSourcesResponse, McpAppError> {
    state
        .run_blocking(move |db| {
            let sources = ats::list_sources(&db)?
                .into_iter()
                .map(CandidateSourceDto::from)
                .collect();
            Ok(ListSourcesResponse { sources })
        })
        .await
}

pub async fn create_source(
    state: &McpState,
    req: CreateSourceRequest,
) -> Result<CandidateSourceDto, McpAppError> {
    state.ensure_writable()?;
    super::check_max_bytes(&req.label, super::MAX_SHORT_TEXT_BYTES, "label")?;
    state
        .run_blocking(move |db| {
            let source = ats::create_source(&db, &req.label)?;
            Ok(CandidateSourceDto::from(source))
        })
        .await
}

pub async fn update_source(
    state: &McpState,
    req: UpdateSourceRequest,
) -> Result<CandidateSourceDto, McpAppError> {
    state.ensure_writable()?;
    super::check_max_bytes(&req.label, super::MAX_SHORT_TEXT_BYTES, "label")?;
    state
        .run_blocking(move |db| {
            let source = ats::update_source(&db, &req.source_id, &req.label)?;
            Ok(CandidateSourceDto::from(source))
        })
        .await
}

pub async fn delete_source(
    state: &McpState,
    req: DeleteSourceRequest,
) -> Result<DeleteSourceResponse, McpAppError> {
    state.ensure_writable()?;
    state
        .run_blocking(move |db| {
            ats::delete_source(&db, &req.source_id)?;
            Ok(DeleteSourceResponse {
                deleted_source_id: req.source_id,
                status: "deleted".to_string(),
            })
        })
        .await
}

pub async fn list_tags(
    state: &McpState,
    _req: EmptyInput,
) -> Result<ListTagsResponse, McpAppError> {
    state
        .run_blocking(move |db| {
            let tags = ats::list_tags(&db)?
                .into_iter()
                .map(TagRecordDto::from)
                .collect();
            Ok(ListTagsResponse { tags })
        })
        .await
}

pub async fn create_tag(
    state: &McpState,
    req: CreateTagRequest,
) -> Result<TagRecordDto, McpAppError> {
    state.ensure_writable()?;
    super::check_max_bytes(&req.name, super::MAX_SHORT_TEXT_BYTES, "name")?;
    state
        .run_blocking(move |db| {
            let tag = ats::create_tag(&db, &req.name)?;
            Ok(TagRecordDto::from(tag))
        })
        .await
}

pub async fn update_tag(
    state: &McpState,
    req: UpdateTagRequest,
) -> Result<TagRecordDto, McpAppError> {
    state.ensure_writable()?;
    super::check_max_bytes(&req.name, super::MAX_SHORT_TEXT_BYTES, "name")?;
    state
        .run_blocking(move |db| {
            let tag = ats::update_tag(&db, &req.tag_id, &req.name)?;
            Ok(TagRecordDto::from(tag))
        })
        .await
}

pub async fn delete_tag(
    state: &McpState,
    req: DeleteTagRequest,
) -> Result<DeleteTagResponse, McpAppError> {
    state.ensure_writable()?;
    state
        .run_blocking(move |db| {
            ats::delete_tag(&db, &req.tag_id)?;
            Ok(DeleteTagResponse {
                deleted_tag_id: req.tag_id,
                status: "deleted".to_string(),
            })
        })
        .await
}

pub async fn list_skill_aliases(
    state: &McpState,
    _req: EmptyInput,
) -> Result<ListSkillAliasesResponse, McpAppError> {
    state
        .run_blocking(move |db| {
            let aliases = ats::list_skill_aliases(&db)?
                .into_iter()
                .map(CustomSkillAliasDto::from)
                .collect();
            Ok(ListSkillAliasesResponse { aliases })
        })
        .await
}

pub async fn upsert_skill_alias(
    state: &McpState,
    req: UpsertSkillAliasRequest,
) -> Result<CustomSkillAliasDto, McpAppError> {
    state.ensure_writable()?;
    super::check_max_bytes(
        &req.surface_form,
        super::MAX_SHORT_TEXT_BYTES,
        "surface_form",
    )?;
    super::check_max_bytes(
        &req.canonical_name,
        super::MAX_SHORT_TEXT_BYTES,
        "canonical_name",
    )?;
    state
        .run_blocking(move |db| {
            let category = req.category.unwrap_or_default();
            ats::upsert_skill_alias(&db, &req.surface_form, &req.canonical_name, category.into())?;
            Ok(CustomSkillAliasDto {
                surface_form: req.surface_form.trim().to_lowercase(),
                canonical_name: req.canonical_name.trim().to_string(),
                category,
            })
        })
        .await
}

pub async fn delete_skill_alias(
    state: &McpState,
    req: DeleteSkillAliasRequest,
) -> Result<DeleteSkillAliasResponse, McpAppError> {
    state.ensure_writable()?;
    super::check_max_bytes(
        &req.surface_form,
        super::MAX_SHORT_TEXT_BYTES,
        "surface_form",
    )?;
    state
        .run_blocking(move |db| {
            let deleted = ats::delete_skill_alias(&db, &req.surface_form)?;
            if !deleted {
                return Err(McpAppError::not_found(format!(
                    "Skill alias '{}' not found.",
                    req.surface_form
                )));
            }
            Ok(DeleteSkillAliasResponse {
                surface_form: req.surface_form,
                deleted: true,
            })
        })
        .await
}

pub async fn normalize_skills(
    state: &McpState,
    req: NormalizeSkillsRequest,
) -> Result<NormalizeSkillsResponse, McpAppError> {
    if req.skills.is_none() && req.text.is_none() {
        return Err(McpAppError::validation(
            "At least one of 'skills' or 'text' must be provided.",
        ));
    }
    if let Some(ref skills) = req.skills {
        if skills.len() > super::MAX_LIST_INPUT_ITEMS {
            return Err(McpAppError::validation(format!(
                "'skills' must contain at most {} entries (got {}).",
                super::MAX_LIST_INPUT_ITEMS,
                skills.len()
            )));
        }
        for (idx, s) in skills.iter().enumerate() {
            super::check_max_bytes(s, super::MAX_SHORT_TEXT_BYTES, &format!("skills[{idx}]"))?;
        }
    }
    super::check_opt_max_bytes(req.text.as_deref(), super::MAX_LARGE_TEXT_BYTES, "text")?;

    state
        .run_blocking(move |db| {
            let normalized_skills = match req.skills.as_deref() {
                Some(skills) if !skills.is_empty() => ats::normalize_skills(&db, skills, None)?,
                _ => Vec::new(),
            };
            let extracted_from_text = match req.text.as_deref() {
                Some(text) if !text.trim().is_empty() => {
                    ats::normalize_skills(&db, &[], Some(text))?
                }
                _ => Vec::new(),
            };
            Ok(NormalizeSkillsResponse {
                normalized_skills,
                extracted_from_text,
            })
        })
        .await
}

pub async fn retag_all_candidates(
    state: &McpState,
    _req: EmptyInput,
) -> Result<RetagAllCandidatesResponse, McpAppError> {
    state.ensure_writable()?;
    state
        .run_heavy_blocking(move |db| {
            let updated = ats::retag_all_candidates(&db)?;
            Ok(RetagAllCandidatesResponse { updated })
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use localats_core::db::Database;

    #[tokio::test]
    async fn retag_all_candidates_returns_busy_error_when_heavy_work_saturated() {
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

        let err = retag_all_candidates(&state, EmptyInput {})
            .await
            .expect_err("retag_all_candidates should fail when heavy work is saturated");
        assert!(
            matches!(err, McpAppError::Validation(ref msg) if msg.contains("Server is busy processing other heavy operations")),
            "unexpected retag_all_candidates error: {err:?}"
        );

        drop(permits);
    }
}
