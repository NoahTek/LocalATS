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
    pinned: Option<bool>,
}

fn map_delete_err(err: anyhow::Error) -> ApiError {
    let msg = err.to_string();
    if msg.to_ascii_lowercase().contains("not found") {
        ApiError::not_found(msg)
    } else {
        ApiError::internal(msg)
    }
}

pub(crate) async fn list_calendar_events_handler(
    State(state): State<ServerState>,
    Query(filter): Query<CalendarEventFilter>,
) -> Result<Json<Vec<CalendarEventItem>>, ApiError> {
    let events = run_blocking(&state.db, move |db| {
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
    let event = run_blocking(&state.db, move |db| {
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
    let event = run_blocking(&state.db, move |db| {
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
    run_blocking(&state.db, move |db| {
        db.delete_calendar_event(id).map_err(map_delete_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn list_event_notes_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<i64>,
) -> Result<Json<Vec<EventNote>>, ApiError> {
    let notes = run_blocking(&state.db, move |db| {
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
    let note = run_blocking(&state.db, move |db| {
        db.add_event_note(id, &body.content, body.pinned.unwrap_or(false))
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
    let note = run_blocking(&state.db, move |db| {
        db.update_event_note(id, &body.content, body.pinned.unwrap_or(false))
            .map_err(|e| ApiError::bad_request(e.to_string()))
    })
    .await?;
    Ok(Json(note))
}

pub(crate) async fn delete_event_note_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<i64>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        db.delete_event_note(id).map_err(map_delete_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}
