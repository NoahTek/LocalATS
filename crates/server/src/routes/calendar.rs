use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use localats_core::models::{
    CalendarEventFilter, CalendarEventItem, EventNote, NewCalendarEvent, UpdateCalendarEvent,
};
use serde::Deserialize;

use crate::common::{run_blocking, ApiError, ServerState};

#[derive(Deserialize)]
pub(crate) struct EventNoteBody {
    content: String,
    #[serde(default)]
    pinned: bool,
}

pub(crate) async fn list_calendar_events_handler(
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

pub(crate) async fn create_calendar_event_handler(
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

pub(crate) async fn update_calendar_event_handler(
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

pub(crate) async fn delete_calendar_event_handler(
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

pub(crate) async fn list_event_notes_handler(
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

pub(crate) async fn add_event_note_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<i64>,
    Json(body): Json<EventNoteBody>,
) -> Result<Json<EventNote>, ApiError> {
    let db = state.db.clone();
    let note = run_blocking(move || {
        db.add_event_note(id, &body.content, body.pinned)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(note))
}

pub(crate) async fn update_event_note_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<i64>,
    Json(body): Json<EventNoteBody>,
) -> Result<Json<EventNote>, ApiError> {
    let db = state.db.clone();
    let note = run_blocking(move || {
        db.update_event_note(id, &body.content, body.pinned)
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(note))
}

pub(crate) async fn delete_event_note_handler(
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
