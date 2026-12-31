use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use localats_core::models::{
    CandidateNote, CandidatePoolEntry, CandidateProfile, CandidateSource, JobApplication,
    NewCandidateProfile, NewJobApplication, TagRecord, UpdateCandidateProfile,
};
use localats_core::services::ats::{self, CandidateDetails};
use serde::Deserialize;

use crate::common::{
    map_db_err, paginate_vec, resolve_pagination, run_blocking, run_heavy_blocking, ApiError,
    ServerState, UpdateNoteBody, DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT,
};

const DEFAULT_SEARCH_CANDIDATES_LIMIT: usize = 50;
const MAX_SEARCH_CANDIDATES_LIMIT: usize = 500;
const DEFAULT_TALENT_POOL_LIMIT: usize = 200;
const MAX_TALENT_POOL_LIMIT: usize = 500;

#[derive(Deserialize)]
pub(crate) struct MoveStageBody {
    target_stage_id: String,
    new_position: Option<i32>,
}

#[derive(Deserialize)]
pub(crate) struct ListCandidatesQuery {
    source: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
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
    tag: Option<String>,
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
    job_application_id: Option<String>,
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
    let res = run_blocking(&state.db, move |db| {
        db.submit_candidate_to_job(&application).map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn move_candidate_stage(
    State(state): State<ServerState>,
    AxumPath(application_id): AxumPath<String>,
    Json(body): Json<MoveStageBody>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        db.move_candidate_stage(
            &application_id,
            &body.target_stage_id,
            body.new_position.unwrap_or(0),
        )
        .map_err(map_db_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn update_application_rating(
    State(state): State<ServerState>,
    AxumPath(application_id): AxumPath<String>,
    Json(body): Json<RatingBody>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        db.update_application_rating(&application_id, body.rating)
            .map_err(map_db_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn update_application_status(
    State(state): State<ServerState>,
    AxumPath(application_id): AxumPath<String>,
    Json(body): Json<StatusBody>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        db.update_application_status(&application_id, &body.status)
            .map_err(map_db_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn list_candidates(
    State(state): State<ServerState>,
    Query(query): Query<ListCandidatesQuery>,
) -> Result<Json<Vec<CandidateProfile>>, ApiError> {
    let (limit, offset) = resolve_pagination(
        query.limit,
        query.offset,
        DEFAULT_LIST_LIMIT,
        MAX_LIST_LIMIT,
    );
    let res = run_blocking(&state.db, move |db| {
        db.list_candidate_profiles(query.source.as_deref())
            .map_err(map_db_err)
    })
    .await?;
    Ok(Json(paginate_vec(res, offset, limit)))
}

pub(crate) async fn search_candidates(
    State(state): State<ServerState>,
    Query(query): Query<SearchCandidatesQuery>,
) -> Result<Json<Vec<CandidateProfile>>, ApiError> {
    let q = query.q.unwrap_or_default();
    let limit = Some(
        query
            .limit
            .unwrap_or(DEFAULT_SEARCH_CANDIDATES_LIMIT)
            .clamp(1, MAX_SEARCH_CANDIDATES_LIMIT),
    );
    let res = run_blocking(&state.db, move |db| {
        ats::search_candidates(&db, &q, limit).map_err(ApiError::from)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn query_talent_pool(
    State(state): State<ServerState>,
    Query(query): Query<TalentPoolQuery>,
) -> Result<Json<Vec<CandidatePoolEntry>>, ApiError> {
    let q = query.q.unwrap_or_default();
    let limit = query
        .limit
        .unwrap_or(DEFAULT_TALENT_POOL_LIMIT)
        .clamp(1, MAX_TALENT_POOL_LIMIT);
    let res = run_blocking(&state.db, move |db| {
        db.query_talent_pool(
            &q,
            query.source.as_deref(),
            limit,
            query.status.as_deref(),
            query.tag.as_deref(),
        )
        .map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn create_candidate(
    State(state): State<ServerState>,
    Json(profile): Json<NewCandidateProfile>,
) -> Result<Json<CandidateProfile>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        db.create_candidate_profile(&profile).map_err(map_db_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn get_candidate_details(
    State(state): State<ServerState>,
    AxumPath(candidate_id): AxumPath<String>,
) -> Result<Json<CandidateDetails>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::get_candidate_details(&db, &candidate_id)
            .map_err(ApiError::from)?
            .ok_or_else(|| ApiError::not_found(format!("Candidate #{candidate_id} not found")))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_candidate(
    State(state): State<ServerState>,
    AxumPath(candidate_id): AxumPath<String>,
    Json(profile): Json<UpdateCandidateProfile>,
) -> Result<Json<CandidateProfile>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::update_candidate(&db, &candidate_id, profile).map_err(ApiError::from)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn delete_candidate(
    State(state): State<ServerState>,
    AxumPath(candidate_id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        ats::delete_candidate(&db, &candidate_id).map_err(ApiError::from)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn retag_all_candidates_handler(
    State(state): State<ServerState>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let updated = run_heavy_blocking(&state.db, move |db| {
        db.retag_all_candidates().map_err(map_db_err)
    })
    .await?;
    Ok(Json(serde_json::json!({ "updated": updated })))
}

pub(crate) async fn add_note(
    State(state): State<ServerState>,
    AxumPath(candidate_id): AxumPath<String>,
    Json(body): Json<AddNoteBody>,
) -> Result<Json<CandidateNote>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::add_note(
            &db,
            &candidate_id,
            body.job_application_id.as_deref(),
            &body.content,
            body.pinned.unwrap_or(false),
        )
        .map_err(ApiError::from)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<String>,
    Json(body): Json<UpdateNoteBody>,
) -> Result<Json<CandidateNote>, ApiError> {
    let res = run_blocking(&state.db, move |db| {
        ats::patch_note(
            &db,
            &note_id,
            Some(&body.content),
            body.job_application_id.as_ref().map(|o| o.as_deref()),
            body.pinned,
        )
        .map_err(ApiError::from)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn delete_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        db.delete_note(&note_id).map_err(map_db_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn delete_job_application(
    State(state): State<ServerState>,
    AxumPath(application_id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        ats::delete_job_application(&db, &application_id).map_err(ApiError::from)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn list_sources(
    State(state): State<ServerState>,
) -> Result<Json<Vec<CandidateSource>>, ApiError> {
    let sources = run_blocking(&state.db, move |db| {
        db.list_candidate_sources().map_err(map_db_err)
    })
    .await?;
    Ok(Json(sources))
}

pub(crate) async fn create_source(
    State(state): State<ServerState>,
    Json(payload): Json<SourceLabelPayload>,
) -> Result<Json<CandidateSource>, ApiError> {
    let source = run_blocking(&state.db, move |db| {
        db.create_candidate_source(&payload.label)
            .map_err(map_db_err)
    })
    .await?;
    Ok(Json(source))
}

pub(crate) async fn update_source(
    State(state): State<ServerState>,
    AxumPath(source_id): AxumPath<String>,
    Json(payload): Json<SourceLabelPayload>,
) -> Result<Json<CandidateSource>, ApiError> {
    let source = run_blocking(&state.db, move |db| {
        db.update_candidate_source(&source_id, &payload.label)
            .map_err(map_db_err)
    })
    .await?;
    Ok(Json(source))
}

pub(crate) async fn delete_source(
    State(state): State<ServerState>,
    AxumPath(source_id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        db.delete_candidate_source(&source_id).map_err(map_db_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn list_tags(
    State(state): State<ServerState>,
) -> Result<Json<Vec<TagRecord>>, ApiError> {
    let tags = run_blocking(&state.db, move |db| db.list_tags().map_err(map_db_err)).await?;
    Ok(Json(tags))
}

pub(crate) async fn create_tag(
    State(state): State<ServerState>,
    Json(payload): Json<TagNamePayload>,
) -> Result<Json<TagRecord>, ApiError> {
    let tag = run_blocking(&state.db, move |db| {
        db.create_tag(&payload.name).map_err(map_db_err)
    })
    .await?;
    Ok(Json(tag))
}

pub(crate) async fn update_tag(
    State(state): State<ServerState>,
    AxumPath(tag_id): AxumPath<String>,
    Json(payload): Json<TagNamePayload>,
) -> Result<Json<TagRecord>, ApiError> {
    let tag = run_blocking(&state.db, move |db| {
        db.update_tag(&tag_id, &payload.name).map_err(map_db_err)
    })
    .await?;
    Ok(Json(tag))
}

pub(crate) async fn delete_tag(
    State(state): State<ServerState>,
    AxumPath(tag_id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        db.delete_tag(&tag_id).map_err(map_db_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use localats_core::db::Database;

    #[tokio::test]
    async fn test_search_candidates_defaults_and_caps_limit() {
        let db = Database::open_in_memory().expect("in-memory db");
        for i in 0..60 {
            db.create_candidate_profile(&NewCandidateProfile {
                first_name: "Candidate".to_string(),
                last_name: format!("{i:02}"),
                email: None,
                phone: None,
                linkedin_url: None,
                current_company: None,
                current_title: None,
                location: None,
                highest_education: None,
                educations_json: None,
                total_experience_years: None,
                experiences_json: None,
                additional_links_json: None,
                certifications_json: None,
                languages_json: None,
                source: None,
                tags: None,
                notes: None,
            })
            .expect("create candidate");
        }
        let state = ServerState {
            db,
            auth_token: None,
            loopback_only: true,
        };

        let Json(default_res) = search_candidates(
            State(state.clone()),
            Query(SearchCandidatesQuery {
                q: None,
                limit: None,
            }),
        )
        .await
        .expect("default search");
        assert_eq!(default_res.len(), DEFAULT_SEARCH_CANDIDATES_LIMIT);

        let Json(zero_res) = search_candidates(
            State(state.clone()),
            Query(SearchCandidatesQuery {
                q: None,
                limit: Some(0),
            }),
        )
        .await
        .expect("zero-clamped search");
        assert_eq!(zero_res.len(), 1);

        let Json(large_res) = search_candidates(
            State(state),
            Query(SearchCandidatesQuery {
                q: None,
                limit: Some(10_000),
            }),
        )
        .await
        .expect("large-capped search");
        assert_eq!(large_res.len(), 60);
    }

    #[tokio::test]
    async fn test_list_candidates_pagination_and_clamping() {
        let db = Database::open_in_memory().expect("in-memory db");
        for i in 0..5 {
            db.create_candidate_profile(&NewCandidateProfile {
                first_name: "List".to_string(),
                last_name: format!("{i:02}"),
                email: None,
                phone: None,
                linkedin_url: None,
                current_company: None,
                current_title: None,
                location: None,
                highest_education: None,
                educations_json: None,
                total_experience_years: None,
                experiences_json: None,
                additional_links_json: None,
                certifications_json: None,
                languages_json: None,
                source: None,
                tags: None,
                notes: None,
            })
            .expect("create candidate");
        }
        let state = ServerState {
            db,
            auth_token: None,
            loopback_only: true,
        };

        let Json(all) = list_candidates(
            State(state.clone()),
            Query(ListCandidatesQuery {
                source: None,
                limit: None,
                offset: None,
            }),
        )
        .await
        .expect("default list");
        assert_eq!(all.len(), 5);

        let Json(page) = list_candidates(
            State(state.clone()),
            Query(ListCandidatesQuery {
                source: None,
                limit: Some(2),
                offset: Some(1),
            }),
        )
        .await
        .expect("paged list");
        assert_eq!(page.len(), 2);
        assert_eq!(page[0].id, all[1].id);
        assert_eq!(page[1].id, all[2].id);

        let Json(clamped_zero) = list_candidates(
            State(state.clone()),
            Query(ListCandidatesQuery {
                source: None,
                limit: Some(0),
                offset: None,
            }),
        )
        .await
        .expect("zero limit clamped to 1");
        assert_eq!(clamped_zero.len(), 1);

        let Json(past_end) = list_candidates(
            State(state),
            Query(ListCandidatesQuery {
                source: None,
                limit: Some(10),
                offset: Some(50),
            }),
        )
        .await
        .expect("offset past end");
        assert!(past_end.is_empty());
    }

    #[tokio::test]
    async fn test_query_talent_pool_parses_and_forwards_tag_filter() {
        use axum::body::Body;
        use axum::http::{header, Request, StatusCode};
        use tower::ServiceExt;

        let db = Database::open_in_memory().expect("in-memory db");
        db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Alice".to_string(),
            last_name: "Rust".to_string(),
            email: None,
            phone: None,
            linkedin_url: None,
            current_company: None,
            current_title: None,
            location: None,
            highest_education: None,
            educations_json: None,
            total_experience_years: None,
            experiences_json: None,
            additional_links_json: None,
            certifications_json: None,
            languages_json: None,
            source: None,
            tags: Some("rust,backend".to_string()),
            notes: None,
        })
        .expect("create alice");
        db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Bob".to_string(),
            last_name: "Go".to_string(),
            email: None,
            phone: None,
            linkedin_url: None,
            current_company: None,
            current_title: None,
            location: None,
            highest_education: None,
            educations_json: None,
            total_experience_years: None,
            experiences_json: None,
            additional_links_json: None,
            certifications_json: None,
            languages_json: None,
            source: None,
            tags: Some("golang".to_string()),
            notes: None,
        })
        .expect("create bob");

        let app = crate::build_router(ServerState {
            db,
            auth_token: None,
            loopback_only: true,
        });

        let res = app
            .oneshot(
                Request::builder()
                    .uri("/api/talent-pool?tag=rust")
                    .header(header::HOST, "127.0.0.1:3000")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .expect("talent pool request");
        assert_eq!(res.status(), StatusCode::OK);
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .expect("read body");
        let entries: Vec<CandidatePoolEntry> =
            serde_json::from_slice(&body).expect("parse talent pool json");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].profile.first_name, "Alice");
    }
}
