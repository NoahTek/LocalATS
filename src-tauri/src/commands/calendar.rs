use localats_core::db::Database;
use localats_core::models::{
    CalendarEventFilter, CalendarEventItem, EventNote, NewCalendarEvent, UpdateCalendarEvent,
};
use localats_core::services::ats;
use tauri::State;

use super::{err_str, run_db};

#[tauri::command]
pub async fn list_calendar_events(
    db: State<'_, Database>,
    filter: Option<CalendarEventFilter>,
) -> Result<Vec<CalendarEventItem>, String> {
    run_db(db, move |db| {
        db.list_calendar_events(&filter.unwrap_or_default())
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn create_calendar_event(
    db: State<'_, Database>,
    event: NewCalendarEvent,
) -> Result<CalendarEventItem, String> {
    run_db(db, move |db| {
        db.create_calendar_event(&event).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn update_calendar_event(
    db: State<'_, Database>,
    event_id: String,
    patch: UpdateCalendarEvent,
) -> Result<CalendarEventItem, String> {
    run_db(db, move |db| {
        db.update_calendar_event(&event_id, &patch).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn delete_calendar_event(
    db: State<'_, Database>,
    event_id: String,
) -> Result<(), String> {
    run_db(db, move |db| {
        db.delete_calendar_event(&event_id).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn list_event_notes(
    db: State<'_, Database>,
    event_id: String,
) -> Result<Vec<EventNote>, String> {
    run_db(db, move |db| {
        db.list_event_notes(&event_id).map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn add_event_note(
    db: State<'_, Database>,
    event_id: String,
    content: String,
    pinned: Option<bool>,
) -> Result<EventNote, String> {
    run_db(db, move |db| {
        db.add_event_note(&event_id, &content, pinned.unwrap_or(false))
            .map_err(err_str)
    })
    .await
}

#[tauri::command]
pub async fn update_event_note(
    db: State<'_, Database>,
    note_id: String,
    content: String,
    pinned: Option<bool>,
) -> Result<EventNote, String> {
    run_db(db, move |db| {
        ats::patch_event_note(db, &note_id, Some(&content), pinned).map_err(String::from)
    })
    .await
}

#[tauri::command]
pub async fn delete_event_note(db: State<'_, Database>, note_id: String) -> Result<(), String> {
    run_db(db, move |db| {
        db.delete_event_note(&note_id).map_err(err_str)
    })
    .await
}
