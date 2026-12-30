use axum::extract::{Path as AxumPath, Query, State};
use axum::http::StatusCode;
use axum::Json;
use localats_core::models::{
    CalendarEventFilter, CalendarEventItem, EventNote, NewCalendarEvent, UpdateCalendarEvent,
};
use localats_core::services::ats;
use serde::Deserialize;

use crate::common::{
    map_db_err, paginate_vec, resolve_pagination, run_blocking, ApiError, ClientJobNoteBody,
    ServerState, DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT,
};

#[derive(Deserialize)]
pub(crate) struct PaginationQuery {
    limit: Option<usize>,
    offset: Option<usize>,
}

pub(crate) async fn list_calendar_events_handler(
    State(state): State<ServerState>,
    Query(filter): Query<CalendarEventFilter>,
    Query(page): Query<PaginationQuery>,
) -> Result<Json<Vec<CalendarEventItem>>, ApiError> {
    let (limit, offset) =
        resolve_pagination(page.limit, page.offset, DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT);
    let events = run_blocking(&state.db, move |db| {
        db.list_calendar_events(&filter).map_err(map_db_err)
    })
    .await?;
    Ok(Json(paginate_vec(events, offset, limit)))
}

pub(crate) async fn create_calendar_event_handler(
    State(state): State<ServerState>,
    Json(body): Json<NewCalendarEvent>,
) -> Result<Json<CalendarEventItem>, ApiError> {
    let event = run_blocking(&state.db, move |db| {
        db.create_calendar_event(&body).map_err(map_db_err)
    })
    .await?;
    Ok(Json(event))
}

pub(crate) async fn update_calendar_event_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<UpdateCalendarEvent>,
) -> Result<Json<CalendarEventItem>, ApiError> {
    let event = run_blocking(&state.db, move |db| {
        db.update_calendar_event(&id, &body).map_err(map_db_err)
    })
    .await?;
    Ok(Json(event))
}

pub(crate) async fn delete_calendar_event_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        db.delete_calendar_event(&id).map_err(map_db_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub(crate) async fn list_event_notes_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<Vec<EventNote>>, ApiError> {
    let notes = run_blocking(&state.db, move |db| {
        db.list_event_notes(&id).map_err(map_db_err)
    })
    .await?;
    Ok(Json(notes))
}

pub(crate) async fn add_event_note_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<ClientJobNoteBody>,
) -> Result<Json<EventNote>, ApiError> {
    let note = run_blocking(&state.db, move |db| {
        db.add_event_note(&id, &body.content, body.pinned.unwrap_or(false))
            .map_err(map_db_err)
    })
    .await?;
    Ok(Json(note))
}

pub(crate) async fn update_event_note_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
    Json(body): Json<ClientJobNoteBody>,
) -> Result<Json<EventNote>, ApiError> {
    let note = run_blocking(&state.db, move |db| {
        ats::patch_event_note(&db, &id, Some(&body.content), body.pinned).map_err(ApiError::from)
    })
    .await?;
    Ok(Json(note))
}

pub(crate) async fn delete_event_note_handler(
    State(state): State<ServerState>,
    AxumPath(id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    run_blocking(&state.db, move |db| {
        db.delete_event_note(&id).map_err(map_db_err)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use localats_core::db::Database;

    #[tokio::test]
    async fn test_list_calendar_events_pagination_and_clamping() {
        let db = Database::open_in_memory().expect("in-memory db");
        for i in 0..5 {
            let new_event: NewCalendarEvent = serde_json::from_value(serde_json::json!({
                "title": format!("Event {i:02}"),
                "starts_at": format!("2026-01-0{}T10:00:00Z", i + 1),
            }))
            .expect("build event");
            db.create_calendar_event(&new_event).expect("create event");
        }
        let state = ServerState {
            db,
            auth_token: None,
            loopback_only: true,
        };

        let Json(all) = list_calendar_events_handler(
            State(state.clone()),
            Query(CalendarEventFilter::default()),
            Query(PaginationQuery {
                limit: None,
                offset: None,
            }),
        )
        .await
        .expect("default list");
        assert_eq!(all.len(), 5);

        let Json(page) = list_calendar_events_handler(
            State(state.clone()),
            Query(CalendarEventFilter::default()),
            Query(PaginationQuery {
                limit: Some(2),
                offset: Some(1),
            }),
        )
        .await
        .expect("paged list");
        assert_eq!(page.len(), 2);
        assert_eq!(page[0].title, "Event 01");
        assert_eq!(page[1].title, "Event 02");

        let Json(clamped_zero) = list_calendar_events_handler(
            State(state.clone()),
            Query(CalendarEventFilter::default()),
            Query(PaginationQuery {
                limit: Some(0),
                offset: None,
            }),
        )
        .await
        .expect("zero limit clamped to 1");
        assert_eq!(clamped_zero.len(), 1);

        let Json(past_end) = list_calendar_events_handler(
            State(state),
            Query(CalendarEventFilter::default()),
            Query(PaginationQuery {
                limit: Some(10),
                offset: Some(50),
            }),
        )
        .await
        .expect("offset past end");
        assert!(past_end.is_empty());
    }
}
