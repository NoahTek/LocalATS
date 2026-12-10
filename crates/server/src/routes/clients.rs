use axum::extract::{Path as AxumPath, State};
use axum::http::StatusCode;
use axum::Json;
use localats_core::models::{Client, ClientNote, NewClient, UpdateClient};
use localats_core::services::ats;

use crate::common::{map_ats_err, run_blocking, ApiError, ServerState, UpdateNoteBody};

pub(crate) async fn list_clients(
    State(state): State<ServerState>,
) -> Result<Json<Vec<Client>>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || db.list_clients().map_err(|e| ApiError::internal(e.to_string()))).await?;
    Ok(Json(res))
}

pub(crate) async fn list_archived_clients(
    State(state): State<ServerState>,
) -> Result<Json<Vec<Client>>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        db.list_archived_clients()
            .map_err(|e| ApiError::internal(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn create_client(
    State(state): State<ServerState>,
    Json(client): Json<NewClient>,
) -> Result<Json<Client>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        db.create_client(&client)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_client(
    State(state): State<ServerState>,
    AxumPath(client_id): AxumPath<i64>,
    Json(client): Json<UpdateClient>,
) -> Result<Json<Client>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || ats::update_client(&db, client_id, client).map_err(map_ats_err))
        .await?;
    Ok(Json(res))
}

pub(crate) async fn delete_client(
    State(state): State<ServerState>,
    AxumPath(client_id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    let db = state.db.clone();
    run_blocking(move || ats::delete_client(&db, client_id).map_err(map_ats_err)).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn list_client_notes(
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

pub(crate) async fn add_client_note(
    State(state): State<ServerState>,
    AxumPath(client_id): AxumPath<i64>,
    Json(body): Json<UpdateNoteBody>,
) -> Result<Json<ClientNote>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        ats::add_client_note(&db, client_id, &body.content, body.pinned.unwrap_or(false))
            .map_err(ApiError::bad_request)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn update_client_note(
    State(state): State<ServerState>,
    AxumPath(note_id): AxumPath<i64>,
    Json(body): Json<UpdateNoteBody>,
) -> Result<Json<ClientNote>, ApiError> {
    let db = state.db.clone();
    let res = run_blocking(move || {
        ats::update_client_note(&db, note_id, &body.content, body.pinned.unwrap_or(false))
            .map_err(map_ats_err)
    })
    .await?;
    Ok(Json(res))
}

pub(crate) async fn delete_client_note(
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
