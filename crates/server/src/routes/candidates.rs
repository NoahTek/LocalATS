use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use localats_core::models::{
    CandidateNote, CandidatePoolEntry, CandidateProfile, CandidateSource, JobApplication,
    NewCandidateProfile, NewJobApplication, TagRecord, UpdateCandidateProfile,
};
use localats_core::services::ats::{self, CandidateDetails};
use serde::Deserialize;

use crate::common::{run_blocking, ApiError, ServerState, UpdateNoteBody};

#[derive(Deserialize)]
pub(crate) struct MoveStageBody {
    target_stage_id: i64,
    new_position: Option<i32>,
}

#[derive(Deserialize)]
pub(crate) struct ListCandidatesQuery {
    source: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct SearchCandidatesQuery {
    q: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
pub(crate) struct TalentPoolQuery {
    q: Option<String>,
    source: Option<String>,
    limit: Option<usize>,
    status: Option<String>,
}

#[derive(Deserialize)]
pub(crate) struct RatingBody {
    rating: Option<i32>,
}

#[derive(Deserialize)]
pub(crate) struct StatusBody {
    status: String,
}

#[derive(Deserialize)]
pub(crate) struct AddNoteBody {
    job_application_id: Option<i64>,
    content: String,
    pinned: Option<bool>,
}

#[derive(Deserialize)]
pub(crate) struct SourceLabelPayload {
    label: String,
}

#[derive(Deserialize)]
pub(crate) struct TagNamePayload {
    name: String,
}

pub(crate) async fn submit_candidate_to_job(
    State(state): State<ServerState>,
    Json(application): Json<NewJobApplication>,
) -> Result<Json<JobApplication>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        db.submit_candidate_to_job(&application)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn move_candidate_stage(
    State(state): State<ServerState>,
    AxumPath(application_id): AxumPath<i64>,
    Json(body): Json<MoveStageBody>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || {
        db.move_candidate_stage(
            application_id,
            body.target_stage_id,
            body.new_position.unwrap_or(0),
        )
        .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn update_application_rating(
    State(state): State<ServerState>,
    AxumPath(application_id): AxumPath<i64>,
    Json(body): Json<RatingBody>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || {
        db.update_application_rating(application_id, body.rating)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn update_application_status(
    State(state): State<ServerState>,
    AxumPath(application_id): AxumPath<i64>,
    Json(body): Json<StatusBody>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || {
        db.update_application_status(application_id, &body.status)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn list_candidates(
    State(state): State<ServerState>,
    Query(query): Query<ListCandidatesQuery>,
) -> Result<Json<Vec<CandidateProfile>>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        db.list_candidate_profiles(query.source.as_deref())
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn search_candidates(
    State(state): State<ServerState>,
    Query(query): Query<SearchCandidatesQuery>,
) -> Result<Json<Vec<CandidateProfile>>, ApiError> {
    let db = state.db.clone();
    let q = query.q.unwrap_or_default();
    let res = run_blocking(move || {
        ats::search_candidates(&db, &q, query.limit).map_err(ApiError::internal)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn query_talent_pool(
    State(state): State<ServerState>,
    Query(query): Query<TalentPoolQuery>,
) -> Result<Json<Vec<CandidatePoolEntry>>, ApiError> {
    let db = state.db.clone();
    let q = query.q.unwrap_or_default();
    let limit = query.limit.unwrap_or(200);
    let res = run_blocking(move || {
        db.query_talent_pool(&q, query.source.as_deref(), limit, query.status.as_deref())
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn create_candidate(
    State(state): State<ServerState>,
    Json(profile): Json<NewCandidateProfile>,
) -> Result<Json<CandidateProfile>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        db.create_candidate_profile(&profile)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn get_candidate_details(
    State(state): State<ServerState>,
    AxumPath(candidate_id): AxumPath<i64>,
) -> Result<Json<Option<CandidateDetails>>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        ats::get_candidate_details(&db, candidate_id).map_err(ApiError::internal)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_candidate(
    State(state): State<ServerState>,
    AxumPath(candidate_id): AxumPath<i64>,
    Json(profile): Json<UpdateCandidateProfile>,
) -> Result<Json<CandidateProfile>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        ats::update_candidate(&db, candidate_id, profile).map_err(ApiError::bad_request)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn delete_candidate(
    State(state): State<ServerState>,
    AxumPath(candidate_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || ats::delete_candidate(&db, candidate_id).map_err(ApiError::internal))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn retag_all_candidates_handler(
    State(state): State<ServerState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let db = state.db.clone();
    let updated = run_blocking(move || {
        db.retag_all_candidates()
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(serde_json::json!({ "updated": updated })))
}

pub(crate) async fn add_note(
    State(state): State<ServerState>,
    AxumPath(candidate_id): AxumPath<i64>,
    Json(body): Json<AddNoteBody>,
) -> Result<Json<CandidateNote>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        ats::add_note(
            &db,
            candidate_id,
            body.job_application_id,
            &body.content,
            body.pinned.unwrap_or(false),
        )
        .map_err(ApiError::bad_request)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<i64>,
    Json(body): Json<UpdateNoteBody>,
) -> Result<Json<CandidateNote>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        ats::update_note(
            &db,
            note_id,
            &body.content,
            body.job_application_id,
            body.pinned.unwrap_or(false),
        )
        .map_err(ApiError::bad_request)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn delete_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || {
        db.delete_note(note_id)
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn delete_job_application(
    State(state): State<ServerState>,
    AxumPath(application_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || {
        ats::delete_job_application(&db, application_id).map_err(ApiError::bad_request)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn list_sources(
    State(state): State<ServerState>,
) -> Result<Json<Vec<CandidateSource>>, ApiError> {
    let db = state.db.clone();
    let sources = run_blocking(move || {
        db.list_candidate_sources()
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(sources))
}

pub(crate) async fn create_source(
    State(state): State<ServerState>,
    Json(payload): Json<SourceLabelPayload>,
) -> Result<Json<CandidateSource>, ApiError> {
    let db = state.db.clone();
    let source = run_blocking(move || {
        db.create_candidate_source(&payload.label)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(source))
}

pub(crate) async fn update_source(
    State(state): State<ServerState>,
    AxumPath(source_id): AxumPath<i64>,
    Json(payload): Json<SourceLabelPayload>,
) -> Result<Json<CandidateSource>, ApiError> {
    let db = state.db.clone();
    let source = run_blocking(move || {
        db.update_candidate_source(source_id, &payload.label)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(source))
}

pub(crate) async fn delete_source(
    State(state): State<ServerState>,
    AxumPath(source_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || {
        db.delete_candidate_source(source_id)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn list_tags(
    State(state): State<ServerState>,
) -> Result<Json<Vec<TagRecord>>, ApiError> {
    let db = state.db.clone();
    let tags = run_blocking(move || {
        db.list_tags()
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(tags))
}

pub(crate) async fn create_tag(
    State(state): State<ServerState>,
    Json(payload): Json<TagNamePayload>,
) -> Result<Json<TagRecord>, ApiError> {
    let db = state.db.clone();
    let tag = run_blocking(move || {
        db.create_tag(&payload.name)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(tag))
}

pub(crate) async fn update_tag(
    State(state): State<ServerState>,
    AxumPath(tag_id): AxumPath<i64>,
    Json(payload): Json<TagNamePayload>,
) -> Result<Json<TagRecord>, ApiError> {
    let db = state.db.clone();
    let tag = run_blocking(move || {
        db.update_tag(tag_id, &payload.name)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(tag))
}

pub(crate) async fn delete_tag(
    State(state): State<ServerState>,
    AxumPath(tag_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || {
        db.delete_tag(tag_id)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
