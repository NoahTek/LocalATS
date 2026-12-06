use std::path::{Path, PathBuf};

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Multipart, Path as AxumPath, Query, Request, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use localats_core::db::Database;
use localats_core::models::{
    CalendarEventFilter, CalendarEventItem, CandidateNote, CandidatePoolEntry, CandidateProfile,
    Client, ClientNote, EventNote, Job, JobApplication, JobNote, NewCalendarEvent,
    NewCandidateProfile, NewClient, NewJob, NewJobApplication, UpdateCalendarEvent,
    UpdateCandidateProfile, UpdateClient, UpdateJob,
};
use localats_core::services::ats::{
    self, CandidateDetails, IngestBatchResult, JobBoardData, OverviewData,
};
use localats_core::services::resume::{
    self, resolve_ocr_engine, CommitIngestResult, CommitResumeItem, OcrEngine, PreviewIngestResult,
};
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;
use uuid::Uuid;

const MAX_UPLOAD_BODY_BYTES: usize = 100 * 1024 * 1024;
const MAX_UPLOAD_FILE_BYTES: usize = 25 * 1024 * 1024;

#[derive(RustEmbed)]
#[folder = "../../ui/dist"]
struct UiAssets;

#[derive(Clone)]
pub struct ServerState {
    pub db: Database,
    pub auth_token: Option<String>,
    pub loopback_only: bool,
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    error: String,
}

struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: msg.into(),
        }
    }

    fn not_found(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: msg.into(),
        }
    }

    fn internal(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: msg.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(ErrorBody { error: self.message })).into_response()
    }
}

async fn run_blocking<F, T>(f: F) -> Result<T, ApiError>
where
    F: FnOnce() -> Result<T, ApiError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| ApiError::internal(format!("Worker task failed: {e}")))?
}

fn is_loopback_host(host_header: &str) -> bool {
    let host_only = if let Some(rest) = host_header.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        host_header.split(':').next().unwrap_or("")
    };
    matches!(
        host_only.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "::1"
    )
}

fn extract_origin_host(origin: &str) -> Option<&str> {
    let rest = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))?;
    Some(rest.split('/').next().unwrap_or(rest))
}

async fn security_guard(
    State(state): State<ServerState>,
    req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let headers = req.headers();

    if state.loopback_only {
        if let Some(host) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) {
            if !is_loopback_host(host) {
                return Err(StatusCode::FORBIDDEN);
            }
        }

        let is_mutating = matches!(
            *req.method(),
            Method::POST | Method::PUT | Method::PATCH | Method::DELETE
        );
        if is_mutating {
            if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
                let valid = extract_origin_host(origin)
                    .map(is_loopback_host)
                    .unwrap_or(false);
                if !valid {
                    return Err(StatusCode::FORBIDDEN);
                }
            }
        }
    }

    if let Some(ref expected) = state.auth_token {
        let authorized = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .map(|token| token == expected)
            .unwrap_or(false);
        if !authorized {
            return Err(StatusCode::UNAUTHORIZED);
        }
    }

    Ok(next.run(req).await)
}

/// Build the Axum router with all `/api/*` endpoints and embedded static SPA fallback.
pub fn build_router(state: ServerState) -> Router {
    let api_routes = Router::new()
        .route("/health", get(health))
        .route("/overview", get(get_overview_data))
        .route("/clients", get(list_clients).post(create_client))
        .route("/clients/archived", get(list_archived_clients))
        .route("/clients/{id}", put(update_client).delete(delete_client))
        .route("/clients/{id}/notes", get(list_client_notes).post(add_client_note))
        .route("/client-notes/{id}", patch(update_client_note).delete(delete_client_note))
        .route("/jobs", get(list_jobs).post(create_job))
        .route("/jobs/{id}", put(update_job).delete(delete_job))
        .route("/jobs/{id}/board", get(get_job_board))
        .route("/jobs/{id}/pipeline", put(update_job_pipeline))
        .route("/jobs/{id}/notes", get(list_job_notes).post(add_job_note))
        .route("/job-notes/{id}", patch(update_job_note).delete(delete_job_note))
        .route("/applications", post(submit_candidate_to_job))
        .route("/applications/{id}", delete(delete_job_application))
        .route("/applications/{id}/move", post(move_candidate_stage))
        .route("/applications/{id}/rating", patch(update_application_rating))
        .route("/applications/{id}/status", patch(update_application_status))
        .route("/candidates", get(list_candidates).post(create_candidate))
        .route("/candidates/search", get(search_candidates))
        .route(
            "/candidates/{id}",
            get(get_candidate_details)
                .put(update_candidate)
                .delete(delete_candidate),
        )
        .route("/candidates/{id}/notes", post(add_note))
        .route("/candidates/retag", post(retag_all_candidates_handler))
        .route("/notes/{id}", patch(update_note).delete(delete_note))
        .route("/talent-pool", get(query_talent_pool))
        .route("/sources", get(list_sources).post(create_source))
        .route("/sources/{id}", patch(update_source).delete(delete_source))
        .route("/tags", get(list_tags).post(create_tag))
        .route("/tags/{id}", patch(update_tag).delete(delete_tag))
        .route("/resumes/{id}", delete(delete_candidate_resume))
        .route(
            "/resumes/ingest",
            post(ingest_resumes_multipart).layer(DefaultBodyLimit::max(MAX_UPLOAD_BODY_BYTES)),
        )
        .route(
            "/resumes/preview",
            post(preview_ingest_resumes_multipart)
                .layer(DefaultBodyLimit::max(MAX_UPLOAD_BODY_BYTES)),
        )
        .route("/resumes/commit", post(commit_ingest_resumes))
        .route("/resumes/reparse", post(reparse_staged_resume_handler))
        .route(
            "/candidates/{id}/resumes/{resume_id}/reparse",
            post(reparse_candidate_resume_handler),
        )
        .route("/resumes/{id}/file", get(serve_resume_file))
        .route("/settings/ocr", get(get_ocr_engine).put(set_ocr_engine))
        .route(
            "/calendar-events",
            get(list_calendar_events_handler).post(create_calendar_event_handler),
        )
        .route(
            "/calendar-events/{id}",
            patch(update_calendar_event_handler).delete(delete_calendar_event_handler),
        )
        .route(
            "/calendar-events/{id}/notes",
            get(list_event_notes_handler).post(add_event_note_handler),
        )
        .route(
            "/event-notes/{id}",
            patch(update_event_note_handler).delete(delete_event_note_handler),
        )
        .layer(middleware::from_fn_with_state(state.clone(), security_guard));

    Router::new()
        .nest("/api", api_routes)
        .fallback(serve_spa)
        .with_state(state)
}

async fn health() -> impl IntoResponse {
    Json(serde_json::json!({ "status": "ok" }))
}

async fn get_overview_data(State(state): State<ServerState>) -> Result<Json<OverviewData>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || ats::get_overview_data(&db).map_err(ApiError::internal)).await?;
    Ok(Json(res))
}

#[derive(Deserialize)]
struct SetOcrEngineBody {
    engine: String,
}

#[derive(Deserialize)]
struct ReparseStagedBody {
    staged_path: String,
    file_name: String,
    ocr_engine: String,
}

async fn reparse_staged_resume_handler(
    State(state): State<ServerState>,
    Json(body): Json<ReparseStagedBody>,
) -> Result<Json<resume::ResumePreviewItem>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        if !resume::is_in_staging_dir(Path::new(&body.staged_path)) {
            return Err(ApiError::bad_request(
                "Invalid or expired staged file reference",
            ));
        }
        Ok(resume::reparse_staged_resume(
            &db,
            &body.staged_path,
            &body.file_name,
            &body.ocr_engine,
        ))
    })
    .await?;
    Ok(Json(res))
}

#[derive(Deserialize)]
struct ReparseCandidateBody {
    ocr_engine: String,
}

async fn reparse_candidate_resume_handler(
    State(state): State<ServerState>,
    axum::extract::Path((candidate_id, resume_id)): axum::extract::Path<(i64, i64)>,
    Json(body): Json<ReparseCandidateBody>,
) -> Result<impl IntoResponse, (StatusCode, String)> {
    let db = state.db.clone();
    let res = tokio::task::spawn_blocking(move || {
        resume::reparse_candidate_resume(&db, candidate_id, resume_id, &body.ocr_engine)
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(res))
}

async fn get_ocr_engine(State(state): State<ServerState>) -> impl IntoResponse {
    let engine = resolve_ocr_engine(&state.db).as_str().to_string();
    Json(serde_json::json!({ "engine": engine }))
}

async fn set_ocr_engine(
    State(state): State<ServerState>,
    Json(body): Json<SetOcrEngineBody>,
) -> Result<impl IntoResponse, (StatusCode, String)> {
    let parsed = OcrEngine::from_str_lossy(&body.engine);
    state
        .db
        .set_setting("ocr_engine", parsed.as_str())
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(serde_json::json!({ "engine": parsed.as_str() })))
}

#[derive(Deserialize)]
struct ListJobsQuery {
    client_id: Option<i64>,
}

#[derive(Deserialize)]
struct MoveStageBody {
    target_stage_id: i64,
    new_position: Option<i32>,
}

#[derive(Deserialize)]
struct ListCandidatesQuery {
    source: Option<String>,
}

#[derive(Deserialize)]
struct SearchCandidatesQuery {
    q: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct TalentPoolQuery {
    q: Option<String>,
    source: Option<String>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct RatingBody {
    rating: Option<i32>,
}

#[derive(Deserialize)]
struct StatusBody {
    status: String,
}

#[derive(Deserialize)]
struct AddNoteBody {
    job_application_id: Option<i64>,
    content: String,
    pinned: Option<bool>,
}

#[derive(Deserialize)]
struct UpdateNoteBody {
    content: String,
    job_application_id: Option<i64>,
    pinned: Option<bool>,
}

#[derive(Deserialize)]
struct CommitResumesBody {
    items: Vec<CommitResumeItem>,
    source: Option<String>,
    job_id: Option<i64>,
}

async fn list_clients(State(state): State<ServerState>) -> Result<Json<Vec<Client>>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || db.list_clients().map_err(|e| ApiError::internal(e.to_string()))).await?;
    Ok(Json(res))
}

async fn list_archived_clients(State(state): State<ServerState>) -> Result<Json<Vec<Client>>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || db.list_archived_clients().map_err(|e| ApiError::internal(e.to_string()))).await?;
    Ok(Json(res))
}

async fn create_client(
    State(state): State<ServerState>,
    Json(client): Json<NewClient>,
) -> Result<Json<Client>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || db.create_client(&client).map_err(|e| ApiError::bad_request(e.to_string()))).await?;
    Ok(Json(res))
}

fn map_ats_err(msg: String) -> ApiError {
    if msg.contains("not found") {
        ApiError::not_found(msg)
    } else {
        ApiError::bad_request(msg)
    }
}

async fn update_client(
    State(state): State<ServerState>,
    AxumPath(client_id): AxumPath<i64>,
    Json(client): Json<UpdateClient>,
) -> Result<Json<Client>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        ats::update_client(&db, client_id, client).map_err(map_ats_err)
    })
    .await?;
    Ok(Json(res))
}

async fn delete_client(
    State(state): State<ServerState>,
    AxumPath(client_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || ats::delete_client(&db, client_id).map_err(map_ats_err)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_jobs(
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

async fn create_job(
    State(state): State<ServerState>,
    Json(job): Json<NewJob>,
) -> Result<Json<Job>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || db.create_job(&job).map_err(|e| ApiError::bad_request(e.to_string()))).await?;
    Ok(Json(res))
}

async fn update_job(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
    Json(job): Json<UpdateJob>,
) -> Result<Json<Job>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || ats::update_job(&db, job_id, job).map_err(map_ats_err)).await?;
    Ok(Json(res))
}

async fn delete_job(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || ats::delete_job(&db, job_id).map_err(map_ats_err)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn get_job_board(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
) -> Result<Json<JobBoardData>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || ats::get_job_board(&db, job_id).map_err(ApiError::internal)).await?;
    Ok(Json(res))
}

async fn update_job_pipeline(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
    Json(req): Json<localats_core::models::UpdateJobPipeline>,
) -> Result<Json<Vec<localats_core::models::PipelineStage>>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        db.update_job_pipeline(job_id, &req)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

async fn submit_candidate_to_job(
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

async fn move_candidate_stage(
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

async fn update_application_rating(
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

async fn update_application_status(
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

async fn list_candidates(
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

async fn search_candidates(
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

async fn query_talent_pool(
    State(state): State<ServerState>,
    Query(query): Query<TalentPoolQuery>,
) -> Result<Json<Vec<CandidatePoolEntry>>, ApiError> {
    let db = state.db.clone();
    let q = query.q.unwrap_or_default();
    let limit = query.limit.unwrap_or(200);
    let res = run_blocking(move || {
        db.query_talent_pool(&q, query.source.as_deref(), limit)
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

async fn create_candidate(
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

async fn get_candidate_details(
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

async fn update_candidate(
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

async fn delete_candidate(
    State(state): State<ServerState>,
    AxumPath(candidate_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || ats::delete_candidate(&db, candidate_id).map_err(ApiError::internal)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn add_note(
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

async fn update_note(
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

async fn delete_note(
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

async fn delete_job_application(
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

async fn delete_candidate_resume(
    State(state): State<ServerState>,
    AxumPath(resume_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || {
        ats::delete_candidate_resume(&db, resume_id).map_err(ApiError::bad_request)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct SourceLabelPayload {
    label: String,
}

async fn list_sources(
    State(state): State<ServerState>,
) -> Result<Json<Vec<localats_core::models::CandidateSource>>, ApiError> {
    let db = state.db.clone();
    let sources = run_blocking(move || {
        db.list_candidate_sources()
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(sources))
}

async fn create_source(
    State(state): State<ServerState>,
    Json(payload): Json<SourceLabelPayload>,
) -> Result<Json<localats_core::models::CandidateSource>, ApiError> {
    let db = state.db.clone();
    let source = run_blocking(move || {
        db.create_candidate_source(&payload.label)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(source))
}

async fn update_source(
    State(state): State<ServerState>,
    AxumPath(source_id): AxumPath<i64>,
    Json(payload): Json<SourceLabelPayload>,
) -> Result<Json<localats_core::models::CandidateSource>, ApiError> {
    let db = state.db.clone();
    let source = run_blocking(move || {
        db.update_candidate_source(source_id, &payload.label)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(source))
}

async fn delete_source(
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

#[derive(Deserialize)]
struct TagNamePayload {
    name: String,
}

async fn list_tags(
    State(state): State<ServerState>,
) -> Result<Json<Vec<localats_core::models::TagRecord>>, ApiError> {
    let db = state.db.clone();
    let tags = run_blocking(move || {
        db.list_tags()
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(tags))
}

async fn create_tag(
    State(state): State<ServerState>,
    Json(payload): Json<TagNamePayload>,
) -> Result<Json<localats_core::models::TagRecord>, ApiError> {
    let db = state.db.clone();
    let tag = run_blocking(move || {
        db.create_tag(&payload.name)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(tag))
}

async fn update_tag(
    State(state): State<ServerState>,
    AxumPath(tag_id): AxumPath<i64>,
    Json(payload): Json<TagNamePayload>,
) -> Result<Json<localats_core::models::TagRecord>, ApiError> {
    let db = state.db.clone();
    let tag = run_blocking(move || {
        db.update_tag(tag_id, &payload.name)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(tag))
}

async fn delete_tag(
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

async fn list_client_notes(
    State(state): State<ServerState>,
    AxumPath(client_id): AxumPath<i64>,
) -> Result<Json<Vec<ClientNote>>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        db.list_client_notes(client_id)
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

async fn add_client_note(
    State(state): State<ServerState>,
    AxumPath(client_id): AxumPath<i64>,
    Json(body): Json<UpdateNoteBody>,
) -> Result<Json<ClientNote>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        ats::add_client_note(&db, client_id, &body.content).map_err(ApiError::bad_request)
    })
    .await?;
    Ok(Json(res))
}

async fn update_client_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<i64>,
    Json(body): Json<UpdateNoteBody>,
) -> Result<Json<ClientNote>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        ats::update_client_note(&db, note_id, &body.content).map_err(map_ats_err)
    })
    .await?;
    Ok(Json(res))
}

async fn delete_client_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || {
        db.delete_client_note(note_id)
            .map_err(|e| map_ats_err(e.to_string()))
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_job_notes(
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

async fn add_job_note(
    State(state): State<ServerState>,
    AxumPath(job_id): AxumPath<i64>,
    Json(body): Json<UpdateNoteBody>,
) -> Result<Json<JobNote>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        ats::add_job_note(&db, job_id, &body.content).map_err(ApiError::bad_request)
    })
    .await?;
    Ok(Json(res))
}

async fn update_job_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<i64>,
    Json(body): Json<UpdateNoteBody>,
) -> Result<Json<JobNote>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        ats::update_job_note(&db, note_id, &body.content).map_err(map_ats_err)
    })
    .await?;
    Ok(Json(res))
}

async fn delete_job_note(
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

fn sanitize_upload_filename(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("resume.pdf");
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' ' | '[' | ']') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.');
    if trimmed.is_empty() {
        "resume.pdf".to_string()
    } else {
        trimmed.to_string()
    }
}

async fn stage_multipart_uploads(
    mut multipart: Multipart,
) -> Result<(PathBuf, Vec<String>), ApiError> {
    let batch_dir = resume::get_resume_staging_dir()
        .map_err(|e| ApiError::internal(e.to_string()))?
        .join(Uuid::new_v4().to_string());
    tokio::fs::create_dir_all(&batch_dir)
        .await
        .map_err(|e| ApiError::internal(format!("Failed to create staging dir: {e}")))?;

    let mut staged_paths = Vec::new();
    let mut index = 0usize;

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|e| ApiError::bad_request(format!("Invalid multipart payload: {e}")))?
    {
        let Some(raw_name) = field.file_name().map(str::to_string) else {
            continue;
        };
        let safe_name = sanitize_upload_filename(&raw_name);
        let item_dir = batch_dir.join(index.to_string());
        tokio::fs::create_dir_all(&item_dir)
            .await
            .map_err(|e| ApiError::internal(format!("Failed to create item staging dir: {e}")))?;
        let dest = item_dir.join(&safe_name);
        index += 1;

        let mut file = tokio::fs::File::create(&dest)
            .await
            .map_err(|e| ApiError::internal(format!("Failed to create staged file: {e}")))?;
        let mut written: usize = 0;

        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|e| ApiError::bad_request(format!("Upload stream error: {e}")))?
        {
            written += chunk.len();
            if written > MAX_UPLOAD_FILE_BYTES {
                drop(file);
                let _ = tokio::fs::remove_dir_all(&batch_dir).await;
                return Err(ApiError::bad_request(format!(
                    "{safe_name} exceeds the 25 MB per-file limit"
                )));
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| ApiError::internal(format!("Failed to write staged file: {e}")))?;
        }
        file.flush()
            .await
            .map_err(|e| ApiError::internal(format!("Failed to flush staged file: {e}")))?;

        staged_paths.push(dest.to_string_lossy().to_string());
    }

    if staged_paths.is_empty() {
        let _ = tokio::fs::remove_dir_all(&batch_dir).await;
        return Err(ApiError::bad_request("No files uploaded."));
    }

    Ok((batch_dir, staged_paths))
}

async fn ingest_resumes_multipart(
    State(state): State<ServerState>,
    multipart: Multipart,
) -> Result<Json<IngestBatchResult>, ApiError> {
    let (batch_dir, staged_paths) = stage_multipart_uploads(multipart).await?;
    let db = state.db.clone();
    let res = run_blocking(move || {
        let out = ats::ingest_resumes(&db, &staged_paths);
        let _ = std::fs::remove_dir_all(&batch_dir);
        Ok(out)
    })
    .await?;
    Ok(Json(res))
}

async fn preview_ingest_resumes_multipart(
    State(state): State<ServerState>,
    multipart: Multipart,
) -> Result<Json<PreviewIngestResult>, ApiError> {
    let (batch_dir, staged_paths) = stage_multipart_uploads(multipart).await?;
    let has_zip = staged_paths
        .iter()
        .any(|p| p.to_ascii_lowercase().ends_with(".zip"));
    let db = state.db.clone();
    let res = run_blocking(move || {
        let out = resume::preview_resume_files(&db, &staged_paths);
        if has_zip && out.items.is_empty() {
            let _ = std::fs::remove_dir_all(&batch_dir);
        } else if has_zip {
            // ZIP entries are extracted into their own staging UUID directories, so raw ZIPs can be removed immediately.
            for p in &staged_paths {
                if p.to_ascii_lowercase().ends_with(".zip") {
                    let path = Path::new(p);
                    let _ = std::fs::remove_file(path);
                    if let Some(parent) = path.parent() {
                        let _ = std::fs::remove_dir(parent);
                    }
                }
            }
            let _ = std::fs::remove_dir(&batch_dir);
        }
        Ok(out)
    })
    .await?;
    Ok(Json(res))
}

async fn commit_ingest_resumes(
    State(state): State<ServerState>,
    Json(body): Json<CommitResumesBody>,
) -> Result<Json<CommitIngestResult>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        Ok(resume::commit_reviewed_resumes_checked(
            &db,
            &body.items,
            body.source.as_deref(),
            body.job_id,
            true,
        ))
    })
    .await?;
    Ok(Json(res))
}

fn content_disposition_for_resume(file_name: &str) -> (&'static str, &'static str) {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => ("application/pdf", "inline"),
        "docx" => (
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            "attachment",
        ),
        "doc" => ("application/msword", "attachment"),
        _ => ("application/octet-stream", "attachment"),
    }
}

async fn serve_resume_file(
    State(state): State<ServerState>,
    AxumPath(resume_id): AxumPath<i64>,
) -> Result<Response, ApiError> {
    let db = state.db.clone();
    let record = run_blocking(move || {
        db.get_resume_by_id(resume_id)
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?
    .ok_or_else(|| ApiError::not_found(format!("Resume #{resume_id} not found")))?;

    let path = PathBuf::from(&record.file_path);
    let file = tokio::fs::File::open(&path)
        .await
        .map_err(|_| ApiError::not_found("Resume file is missing from disk"))?;

    let (content_type, disposition_type) = content_disposition_for_resume(&record.file_name);
    let safe_name = sanitize_upload_filename(&record.file_name).replace('"', "");
    let disposition = format!("{disposition_type}; filename=\"{safe_name}\"");

    let stream = ReaderStream::new(file);
    let body = Body::from_stream(stream);

    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&disposition)
            .unwrap_or_else(|_| HeaderValue::from_static("attachment")),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );

    Ok((headers, body).into_response())
}

async fn serve_spa(uri: axum::http::Uri) -> impl IntoResponse {
    let req_path = uri.path().trim_start_matches('/');
    let asset_path = if req_path.is_empty() {
        "index.html"
    } else {
        req_path
    };

    if let Some(file) = UiAssets::get(asset_path) {
        return asset_response(asset_path, file.data.into_owned());
    }

    // SPA fallback for client routes (only if no file extension was requested)
    if !asset_path.contains('.') {
        if let Some(index) = UiAssets::get("index.html") {
            return asset_response("index.html", index.data.into_owned());
        }
    }

    (StatusCode::NOT_FOUND, "Not found").into_response()
}

fn asset_response(path: &str, bytes: Vec<u8>) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let cache = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };

    let mut headers = HeaderMap::new();
    if let Ok(val) = HeaderValue::from_str(mime.as_ref()) {
        headers.insert(header::CONTENT_TYPE, val);
    }
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );

    (headers, bytes).into_response()
}

async fn retag_all_candidates_handler(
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

async fn list_calendar_events_handler(
    State(state): State<ServerState>,
    Query(filter): Query<CalendarEventFilter>,
) -> Result<Json<Vec<CalendarEventItem>>, ApiError> {
    let db = state.db.clone();
    let events = run_blocking(move || {
        db.list_calendar_events(&filter)
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(events))
}

async fn create_calendar_event_handler(
    State(state): State<ServerState>,
    Json(body): Json<NewCalendarEvent>,
) -> Result<Json<CalendarEventItem>, ApiError> {
    let db = state.db.clone();
    let event = run_blocking(move || {
        db.create_calendar_event(&body)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(event))
}

async fn update_calendar_event_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<i64>,
    Json(body): Json<UpdateCalendarEvent>,
) -> Result<Json<CalendarEventItem>, ApiError> {
    let db = state.db.clone();
    let event = run_blocking(move || {
        db.update_calendar_event(id, &body)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(event))
}

async fn delete_calendar_event_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || {
        db.delete_calendar_event(id)
            .map_err(|e| ApiError::not_found(e.to_string()))
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct EventNoteBody {
    content: String,
}

async fn list_event_notes_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<i64>,
) -> Result<Json<Vec<EventNote>>, ApiError> {
    let db = state.db.clone();
    let notes = run_blocking(move || {
        db.list_event_notes(id)
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(notes))
}

async fn add_event_note_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<i64>,
    Json(body): Json<EventNoteBody>,
) -> Result<Json<EventNote>, ApiError> {
    let db = state.db.clone();
    let note = run_blocking(move || {
        db.add_event_note(id, &body.content)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(note))
}

async fn update_event_note_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<i64>,
    Json(body): Json<EventNoteBody>,
) -> Result<Json<EventNote>, ApiError> {
    let db = state.db.clone();
    let note = run_blocking(move || {
        db.update_event_note(id, &body.content)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(note))
}

async fn delete_event_note_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || {
        db.delete_event_note(id)
            .map_err(|e| ApiError::not_found(e.to_string()))
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
