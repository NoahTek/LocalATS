use super::{map_db_err, AtsError};
use crate::db::Database;
use crate::models::{
    CalendarEventFilter, CalendarEventItem, NewCalendarEvent, UpdateCalendarEvent,
};

pub type PatchCalendarEvent = UpdateCalendarEvent;

/// Partially update a calendar event.
pub fn patch_calendar_event(
    db: &Database,
    event_id: &str,
    patch: PatchCalendarEvent,
) -> Result<CalendarEventItem, AtsError> {
    db.update_calendar_event(event_id, &patch)
        .map_err(map_db_err)
}

pub fn list_calendar_events(
    db: &Database,
    filter: &CalendarEventFilter,
) -> Result<Vec<CalendarEventItem>, AtsError> {
    db.list_calendar_events(filter).map_err(map_db_err)
}

pub fn get_calendar_event(db: &Database, event_id: &str) -> Result<CalendarEventItem, AtsError> {
    db.get_calendar_event(event_id).map_err(map_db_err)
}

pub fn create_calendar_event(
    db: &Database,
    input: &NewCalendarEvent,
) -> Result<CalendarEventItem, AtsError> {
    db.create_calendar_event(input).map_err(map_db_err)
}

pub fn update_calendar_event(
    db: &Database,
    event_id: &str,
    patch: &UpdateCalendarEvent,
) -> Result<CalendarEventItem, AtsError> {
    db.update_calendar_event(event_id, patch)
        .map_err(map_db_err)
}

pub fn delete_calendar_event(db: &Database, event_id: &str) -> Result<(), AtsError> {
    db.delete_calendar_event(event_id).map_err(map_db_err)
}
