use localats_core::models::{NewJobApplication, UpdateJobPipeline};
use localats_core::services::ats;

use crate::dto::{
    DeleteApplicationResponse, DeleteJobApplicationRequest, GetJobBoardRequest,
    GetJobBoardResponse, JobApplicationDto, JobSummaryDto, MoveCandidateStageRequest,
    MoveCandidateStageResponse, SubmitCandidateToJobRequest, UpdateApplicationRatingRequest,
    UpdateApplicationRatingResponse, UpdateApplicationStatusRequest,
    UpdateApplicationStatusResponse, UpdateJobPipelineRequest, UpdateJobPipelineResponse,
};
use crate::error::McpAppError;
use crate::state::McpState;

pub async fn get_job_board(
    state: &McpState,
    req: GetJobBoardRequest,
) -> Result<GetJobBoardResponse, McpAppError> {
    let job_id = req.job_id;

    state
        .run_blocking(move |db| {
            let job = ats::get_job(&db, &job_id)?;
            let board = ats::get_job_board(&db, &job_id)?;
            Ok(GetJobBoardResponse {
                job: JobSummaryDto::from_job(&job, false),
                stages: board.stages.into_iter().map(Into::into).collect(),
                cards: board.cards.into_iter().map(Into::into).collect(),
            })
        })
        .await
}

pub async fn update_job_pipeline(
    state: &McpState,
    req: UpdateJobPipelineRequest,
) -> Result<UpdateJobPipelineResponse, McpAppError> {
    state.ensure_writable()?;
    if req.stages.len() > super::MAX_LIST_INPUT_ITEMS {
        return Err(McpAppError::validation(format!(
            "'stages' must contain at most {} stages (got {}).",
            super::MAX_LIST_INPUT_ITEMS,
            req.stages.len()
        )));
    }
    for (idx, stage) in req.stages.iter().enumerate() {
        super::check_max_bytes(
            &stage.name,
            super::MAX_SHORT_TEXT_BYTES,
            &format!("stages[{idx}].name"),
        )?;
    }
    if req.delete_stage_migrations.len() > super::MAX_LIST_INPUT_ITEMS {
        return Err(McpAppError::validation(format!(
            "'delete_stage_migrations' must contain at most {} items (got {}).",
            super::MAX_LIST_INPUT_ITEMS,
            req.delete_stage_migrations.len()
        )));
    }
    let job_id = req.job_id.clone();
    let pipeline: UpdateJobPipeline = req.into();

    state
        .run_blocking(move |db| {
            let stages = ats::update_job_pipeline(&db, &job_id, pipeline)?;
            Ok(UpdateJobPipelineResponse {
                job_id,
                stages: stages.into_iter().map(Into::into).collect(),
            })
        })
        .await
}

pub async fn submit_candidate_to_job(
    state: &McpState,
    req: SubmitCandidateToJobRequest,
) -> Result<JobApplicationDto, McpAppError> {
    state.ensure_writable()?;
    let new_app: NewJobApplication = req.into();

    state
        .run_blocking(move |db| Ok(ats::submit_candidate_to_job(&db, new_app)?.into()))
        .await
}

pub async fn move_candidate_stage(
    state: &McpState,
    req: MoveCandidateStageRequest,
) -> Result<MoveCandidateStageResponse, McpAppError> {
    state.ensure_writable()?;
    let application_id = req.application_id;
    let target_stage_id = req.target_stage_id;
    let new_position = req.new_position.unwrap_or(0);
    if new_position < 0 {
        return Err(McpAppError::validation(
            "Invalid 'new_position': must be >= 0.",
        ));
    }

    state
        .run_blocking(move |db| {
            ats::move_candidate_stage(&db, &application_id, &target_stage_id, new_position)?;
            Ok(MoveCandidateStageResponse {
                application_id,
                target_stage_id,
                new_position,
                status: "moved".to_string(),
            })
        })
        .await
}

pub async fn update_application_rating(
    state: &McpState,
    req: UpdateApplicationRatingRequest,
) -> Result<UpdateApplicationRatingResponse, McpAppError> {
    state.ensure_writable()?;
    let application_id = req.application_id;
    let rating = req.rating;

    state
        .run_blocking(move |db| {
            ats::update_application_rating(&db, &application_id, rating)?;
            Ok(UpdateApplicationRatingResponse {
                application_id,
                rating,
            })
        })
        .await
}

pub async fn update_application_status(
    state: &McpState,
    req: UpdateApplicationStatusRequest,
) -> Result<UpdateApplicationStatusResponse, McpAppError> {
    state.ensure_writable()?;
    let application_id = req.application_id;
    let status = req.status.as_str().to_string();

    state
        .run_blocking(move |db| {
            ats::update_application_status(&db, &application_id, &status)?;
            Ok(UpdateApplicationStatusResponse {
                application_id,
                status,
            })
        })
        .await
}

pub async fn delete_job_application(
    state: &McpState,
    req: DeleteJobApplicationRequest,
) -> Result<DeleteApplicationResponse, McpAppError> {
    state.ensure_writable()?;
    let application_id = req.application_id;

    state
        .run_blocking(move |db| {
            ats::delete_job_application(&db, &application_id)?;
            Ok(DeleteApplicationResponse {
                deleted_application_id: application_id,
                status: "deleted".to_string(),
            })
        })
        .await
}
