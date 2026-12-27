use std::collections::{BTreeMap, HashMap, HashSet};

use localats_core::models::NewJob;
use localats_core::services::ats::{self, PatchJob};

use crate::dto::{
    paginate_vec, require_delete_confirmation, validate_limit, CreateJobRequest, CreateJobResponse,
    DeleteJobRequest, DeleteJobResponse, GetJobRequest, GetJobResponse, GetOverviewRequest,
    GetOverviewResponse, JobDto, JobSummaryDto, ListJobsRequest, ListJobsResponse,
    OverviewBoardDto, OverviewStageDto, UpdateJobRequest, DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT,
};
use crate::error::McpAppError;
use crate::state::McpState;

pub async fn get_overview(
    state: &McpState,
    req: GetOverviewRequest,
) -> Result<GetOverviewResponse, McpAppError> {
    let client_id_filter = req.client_id;
    let include_archived = req.include_archived_jobs.unwrap_or(false);
    let include_descriptions = req.include_descriptions.unwrap_or(false);
    let include_cards = req.include_cards.unwrap_or(true);

    state
        .run_blocking(move |db| {
            let overview = ats::get_overview_data(&db)?;

            let mut jobs = overview.jobs;
            if let Some(ref cid) = client_id_filter {
                jobs.retain(|j| &j.client_id == cid);
            }
            if include_archived {
                let archived = ats::list_jobs(&db, client_id_filter.as_deref(), Some("archived"))?;
                jobs.extend(archived);
            }

            let visible_job_ids: HashSet<String> = jobs.iter().map(|j| j.id.clone()).collect();
            let mut boards = BTreeMap::new();
            for (job_id, board) in overview.boards {
                if !visible_job_ids.contains(&job_id) {
                    continue;
                }
                let mut counts: HashMap<String, usize> = HashMap::new();
                for card in &board.cards {
                    *counts.entry(card.stage_id.clone()).or_insert(0) += 1;
                }
                let stages = board
                    .stages
                    .into_iter()
                    .map(|s| OverviewStageDto {
                        candidate_count: counts.get(&s.id).copied().unwrap_or(0),
                        id: s.id,
                        name: s.name,
                        position: s.position,
                        stage_type: s.stage_type.into(),
                    })
                    .collect();
                let cards = if include_cards {
                    Some(board.cards.into_iter().map(Into::into).collect())
                } else {
                    None
                };
                boards.insert(job_id.to_string(), OverviewBoardDto { stages, cards });
            }

            let job_summaries: Vec<JobSummaryDto> = jobs
                .iter()
                .map(|j| JobSummaryDto::from_job(j, include_descriptions))
                .collect();

            Ok(GetOverviewResponse {
                total_jobs: job_summaries.len(),
                open_jobs_with_boards: boards.len(),
                jobs: job_summaries,
                boards,
            })
        })
        .await
}

pub async fn list_jobs(
    state: &McpState,
    req: ListJobsRequest,
) -> Result<ListJobsResponse, McpAppError> {
    let limit = validate_limit(req.limit, DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT)?;
    let offset = req.offset.unwrap_or(0);
    let client_id = req.client_id;
    let status_filter = req.status.unwrap_or_default().as_core_filter().to_string();
    let include_descriptions = req.include_descriptions.unwrap_or(false);

    state
        .run_blocking(move |db| {
            let jobs = ats::list_jobs(&db, client_id.as_deref(), Some(&status_filter))?;
            let (page, has_more) = paginate_vec(jobs, limit, offset);
            let total_returned = page.len();
            let summaries = page
                .iter()
                .map(|j| JobSummaryDto::from_job(j, include_descriptions))
                .collect();
            Ok(ListJobsResponse {
                jobs: summaries,
                total_returned,
                has_more,
            })
        })
        .await
}

pub async fn get_job(state: &McpState, req: GetJobRequest) -> Result<GetJobResponse, McpAppError> {
    let job_id = req.job_id;
    let include_stages = req.include_stages.unwrap_or(true);
    let include_notes = req.include_notes.unwrap_or(true);

    state
        .run_blocking(move |db| {
            let job = ats::get_job(&db, &job_id)?;
            let stages = if include_stages {
                Some(
                    db.list_stages_for_job(&job_id)
                        .map_err(ats::map_db_err)?
                        .into_iter()
                        .map(Into::into)
                        .collect(),
                )
            } else {
                None
            };
            let notes = if include_notes {
                Some(
                    ats::list_job_notes(&db, &job_id)?
                        .into_iter()
                        .map(Into::into)
                        .collect(),
                )
            } else {
                None
            };
            Ok(GetJobResponse {
                job: job.into(),
                stages,
                notes,
            })
        })
        .await
}

pub async fn create_job(
    state: &McpState,
    req: CreateJobRequest,
) -> Result<CreateJobResponse, McpAppError> {
    state.ensure_writable()?;
    super::check_max_bytes(&req.title, super::MAX_SHORT_TEXT_BYTES, "title")?;
    super::check_opt_max_bytes(
        req.department.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "department",
    )?;
    super::check_opt_max_bytes(
        req.location.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "location",
    )?;
    super::check_opt_max_bytes(
        req.currency.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "currency",
    )?;
    super::check_opt_max_bytes(
        req.description.as_deref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "description",
    )?;
    if let Some(ref stages) = req.pipeline_stages {
        if stages.len() > super::MAX_LIST_INPUT_ITEMS {
            return Err(McpAppError::validation(format!(
                "'pipeline_stages' must contain at most {} stages (got {}).",
                super::MAX_LIST_INPUT_ITEMS,
                stages.len()
            )));
        }
        for (idx, stage) in stages.iter().enumerate() {
            super::check_max_bytes(
                &stage.name,
                super::MAX_SHORT_TEXT_BYTES,
                &format!("pipeline_stages[{idx}].name"),
            )?;
        }
    }
    let new_job: NewJob = req.into();

    state
        .run_blocking(move |db| {
            let job = ats::create_job(&db, new_job)?;
            let stages = db
                .list_stages_for_job(&job.id)
                .map_err(ats::map_db_err)?
                .into_iter()
                .map(Into::into)
                .collect();
            Ok(CreateJobResponse {
                job: job.into(),
                stages,
            })
        })
        .await
}

pub async fn update_job(state: &McpState, req: UpdateJobRequest) -> Result<JobDto, McpAppError> {
    state.ensure_writable()?;
    super::check_opt_max_bytes(req.title.as_deref(), super::MAX_SHORT_TEXT_BYTES, "title")?;
    super::check_opt_patch_max_bytes(
        req.department.as_ref(),
        super::MAX_SHORT_TEXT_BYTES,
        "department",
    )?;
    super::check_opt_patch_max_bytes(
        req.location.as_ref(),
        super::MAX_SHORT_TEXT_BYTES,
        "location",
    )?;
    super::check_opt_max_bytes(
        req.currency.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "currency",
    )?;
    super::check_opt_patch_max_bytes(
        req.description.as_ref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "description",
    )?;
    let job_id = req.job_id.clone();
    let patch: PatchJob = req.into();

    state
        .run_blocking(move |db| Ok(ats::patch_job(&db, &job_id, patch)?.into()))
        .await
}

pub async fn delete_job(
    state: &McpState,
    req: DeleteJobRequest,
) -> Result<DeleteJobResponse, McpAppError> {
    state.ensure_writable()?;
    require_delete_confirmation(
        req.confirm,
        &format!("job {}", req.job_id),
        "all pipeline stages, job applications, job notes, and calendar events for this job",
    )?;
    let job_id = req.job_id;

    state
        .run_blocking(move |db| {
            ats::delete_job(&db, &job_id)?;
            Ok(DeleteJobResponse {
                deleted_job_id: job_id,
                status: "deleted".to_string(),
            })
        })
        .await
}
