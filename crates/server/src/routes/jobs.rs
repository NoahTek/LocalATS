use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use localats_core::models::{Job, JobNote, NewJob, PipelineStage, UpdateJob, UpdateJobPipeline};
use localats_core::services::ats::{self, JobBoardData};
use serde::Deserialize;

use crate::common::{map_ats_err, run_blocking, ApiError, ServerState, UpdateNoteBody};

#[derive(Deserialize)]
pub(crate) struct ListJobsQuery {
    client_id: Option<i64>,
}

pub(crate) async fn list_jobs(
    State(state): State<ServerState>,
    Query(query): Query<ListJobsQuery>,
) -> Result<Json<Vec<Job>>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        db.list_jobs(query.client_id)
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn list_archived_jobs(
    State(state): State<ServerState>,
    Query(query): Query<ListJobsQuery>,
) -> Result<Json<Vec<Job>>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        db.list_archived_jobs(query.client_id)
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn create_job(
    State(state): State<ServerState>,
    Json(job): Json<NewJob>,
) -> Result<Json<Job>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        db.create_job(&job)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_job(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
    Json(job): Json<UpdateJob>,
) -> Result<Json<Job>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || ats::update_job(&db, job_id, job).map_err(map_ats_err)).await?;
    Ok(Json(res))
}

pub(crate) async fn delete_job(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || ats::delete_job(&db, job_id).map_err(map_ats_err)).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn get_job_board(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
) -> Result<Json<JobBoardData>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || ats::get_job_board(&db, job_id).map_err(ApiError::internal)).await?;
    Ok(Json(res))
}

pub(crate) async fn update_job_pipeline(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
    Json(req): Json<UpdateJobPipeline>,
) -> Result<Json<Vec<PipelineStage>>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        db.update_job_pipeline(job_id, &req)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn list_job_notes(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
) -> Result<Json<Vec<JobNote>>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        db.list_job_notes(job_id)
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn add_job_note(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
    Json(body): Json<UpdateNoteBody>,
) -> Result<Json<JobNote>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        ats::add_job_note(&db, job_id, &body.content, body.pinned.unwrap_or(false))
            .map_err(ApiError::bad_request)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_job_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<i64>,
    Json(body): Json<UpdateNoteBody>,
) -> Result<Json<JobNote>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        ats::update_job_note(&db, note_id, &body.content, body.pinned.unwrap_or(false))
            .map_err(map_ats_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn delete_job_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || {
        db.delete_job_note(note_id)
            .map_err(|e| map_ats_err(e.to_string()))
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
