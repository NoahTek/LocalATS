use anyhow::{Context, Result};
use rusqlite::{params, types::Value, Connection, OptionalExtension, Row};

use crate::models::{
    CalendarEventFilter, CalendarEventItem, CalendarEventStatus, CalendarEventType, EventNote,
    NewCalendarEvent, UpdateCalendarEvent,
};

use super::Database;

const SELECT_CALENDAR_EVENT_SQL: &str = r#"
SELECT
    e.id,
    e.title,
    e.event_type,
    e.status,
    e.starts_at,
    e.ends_at,
    e.all_day,
    e.location,
    e.description,
    e.candidate_profile_id,
    CASE
        WHEN cp.id IS NOT NULL THEN TRIM(cp.first_name || ' ' || cp.last_name)
        ELSE NULL
    END AS candidate_name,
    e.job_id,
    j.title AS job_title,
    e.job_application_id,
    e.client_id,
    cl.name AS client_name,
    (SELECT COUNT(*) FROM event_notes en WHERE en.calendar_event_id = e.id AND en.deleted_at IS NULL) AS note_count,
    e.created_at,
    e.updated_at
FROM calendar_events e
LEFT JOIN candidate_profiles cp ON cp.id = e.candidate_profile_id AND cp.deleted_at IS NULL
LEFT JOIN jobs j ON j.id = e.job_id AND j.deleted_at IS NULL
LEFT JOIN clients cl ON cl.id = e.client_id AND cl.deleted_at IS NULL
"#;

fn map_calendar_event_row(row: &Row<'_>) -> rusqlite::Result<CalendarEventItem> {
    let event_type_str: String = row.get(2)?;
    let status_str: String = row.get(3)?;
    Ok(CalendarEventItem {
        id: row.get(0)?,
        title: row.get(1)?,
        event_type: CalendarEventType::from(event_type_str.as_str()),
        status: CalendarEventStatus::from(status_str.as_str()),
        starts_at: row.get(4)?,
        ends_at: row.get(5)?,
        all_day: row.get::<_, i64>(6)? != 0,
        location: row.get(7)?,
        description: row.get(8)?,
        candidate_profile_id: row.get(9)?,
        candidate_name: row.get(10)?,
        job_id: row.get(11)?,
        job_title: row.get(12)?,
        job_application_id: row.get(13)?,
        client_id: row.get(14)?,
        client_name: row.get(15)?,
        note_count: row.get(16)?,
        created_at: row.get(17)?,
        updated_at: row.get(18)?,
    })
}

fn clean_opt_text(v: Option<String>) -> Option<String> {
    v.and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

const EVENT_NOTE_COLS: &str = "id, calendar_event_id, content, pinned, created_at";

fn map_event_note_row(row: &Row<'_>) -> rusqlite::Result<EventNote> {
    Ok(EventNote {
        id: row.get(0)?,
        calendar_event_id: row.get(1)?,
        content: row.get(2)?,
        pinned: row.get::<_, i64>(3)? != 0,
        created_at: row.get(4)?,
    })
}

fn ensure_active_parent(conn: &Connection, table: &str, label: &str, id: &str) -> Result<()> {
    let sql = format!("SELECT 1 FROM {table} WHERE id = ?1 AND deleted_at IS NULL");
    let exists: Option<i64> = conn
        .query_row(&sql, params![id], |row| row.get(0))
        .optional()?;
    if exists.is_none() {
        anyhow::bail!("{label} {id} not found");
    }
    Ok(())
}

fn ensure_active_calendar_parents(
    conn: &Connection,
    candidate_profile_id: Option<&str>,
    job_id: Option<&str>,
    job_application_id: Option<&str>,
    client_id: Option<&str>,
) -> Result<()> {
    if let Some(id) = candidate_profile_id {
        ensure_active_parent(conn, "candidate_profiles", "Candidate profile", id)?;
    }
    if let Some(id) = job_id {
        ensure_active_parent(conn, "jobs", "Job", id)?;
    }
    if let Some(id) = job_application_id {
        ensure_active_parent(conn, "job_applications", "Job application", id)?;
    }
    if let Some(id) = client_id {
        ensure_active_parent(conn, "clients", "Client", id)?;
    }
    Ok(())
}

impl Database {
    fn get_calendar_event_conn(conn: &Connection, id: &str) -> Result<CalendarEventItem> {
        let sql = format!("{SELECT_CALENDAR_EVENT_SQL} WHERE e.id = ?1 AND e.deleted_at IS NULL");
        conn.query_row(&sql, params![id], map_calendar_event_row)
            .with_context(|| format!("Calendar event {} not found", id))
    }

    pub fn get_calendar_event(&self, id: &str) -> Result<CalendarEventItem> {
        let conn = self.read_conn();
        Self::get_calendar_event_conn(&conn, id)
    }

    pub fn list_calendar_events(
        &self,
        filter: &CalendarEventFilter,
    ) -> Result<Vec<CalendarEventItem>> {
        let conn = self.read_conn();
        let mut sql = String::from(SELECT_CALENDAR_EVENT_SQL);
        let mut conditions: Vec<String> = vec!["e.deleted_at IS NULL".to_string()];
        let mut values: Vec<Value> = Vec::new();

        if let Some(start) = filter.start {
            values.push(Value::Text(start.to_rfc3339()));
            conditions.push(format!(
                "datetime(COALESCE(e.ends_at, e.starts_at)) >= datetime(?{})",
                values.len()
            ));
        }
        if let Some(end) = filter.end {
            values.push(Value::Text(end.to_rfc3339()));
            conditions.push(format!(
                "datetime(e.starts_at) <= datetime(?{})",
                values.len()
            ));
        }
        if let Some(event_type) = filter.event_type {
            values.push(Value::Text(event_type.as_str().to_string()));
            conditions.push(format!("e.event_type = ?{}", values.len()));
        }
        if let Some(status) = filter.status {
            values.push(Value::Text(status.as_str().to_string()));
            conditions.push(format!("e.status = ?{}", values.len()));
        }
        if let Some(ref candidate_id) = filter.candidate_profile_id {
            values.push(Value::Text(candidate_id.clone()));
            conditions.push(format!("e.candidate_profile_id = ?{}", values.len()));
        }
        if let Some(ref job_id) = filter.job_id {
            values.push(Value::Text(job_id.clone()));
            conditions.push(format!("e.job_id = ?{}", values.len()));
        }
        if let Some(ref client_id) = filter.client_id {
            values.push(Value::Text(client_id.clone()));
            conditions.push(format!("e.client_id = ?{}", values.len()));
        }

        if !conditions.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&conditions.join(" AND "));
        }
        sql.push_str(" ORDER BY e.starts_at IS NULL ASC, e.starts_at ASC, e.id ASC");

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(
            rusqlite::params_from_iter(values.iter()),
            map_calendar_event_row,
        )?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn create_calendar_event(&self, input: &NewCalendarEvent) -> Result<CalendarEventItem> {
        let title = input.title.trim();
        if title.is_empty() {
            anyhow::bail!("Event title cannot be empty");
        }
        let mut status = input.status;
        let mut starts_at = input.starts_at;
        let mut ends_at = input.ends_at;

        if status == CalendarEventStatus::Unscheduled {
            if starts_at.is_some() {
                anyhow::bail!("Unscheduled event cannot have a start time");
            }
            if ends_at.is_some() {
                anyhow::bail!("Unscheduled event cannot have an end time");
            }
            starts_at = None;
            ends_at = None;
        } else if let Some(start) = starts_at {
            if let Some(end) = ends_at {
                if end < start {
                    anyhow::bail!("Event end time cannot be before start time");
                }
            }
        } else {
            if ends_at.is_some() {
                anyhow::bail!("Event end time requires a start time");
            }
            if status == CalendarEventStatus::Scheduled {
                status = CalendarEventStatus::Unscheduled;
            }
        }

        let location = clean_opt_text(input.location.clone());
        let description = clean_opt_text(input.description.clone());

        let id = super::new_uuid_v7();
        let now = super::now_sync_timestamp();
        {
            let conn = self.write_conn();
            ensure_active_calendar_parents(
                &conn,
                input.candidate_profile_id.as_deref(),
                input.job_id.as_deref(),
                input.job_application_id.as_deref(),
                input.client_id.as_deref(),
            )?;
            conn.execute(
                r#"
                INSERT INTO calendar_events (
                    id, title, event_type, status, starts_at, ends_at, all_day,
                    location, description, candidate_profile_id, job_id, job_application_id, client_id,
                    created_at, updated_at
                )
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?14)
                "#,
                params![
                    &id,
                    title,
                    input.event_type.as_str(),
                    status.as_str(),
                    starts_at,
                    ends_at,
                    input.all_day as i64,
                    location,
                    description,
                    input.candidate_profile_id,
                    input.job_id,
                    input.job_application_id,
                    input.client_id,
                    &now,
                ],
            )?;
        }

        self.get_calendar_event(&id)
    }

    pub fn update_calendar_event(
        &self,
        id: &str,
        patch: &UpdateCalendarEvent,
    ) -> Result<CalendarEventItem> {
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;

        let existing = Self::get_calendar_event_conn(&tx, id)?;

        let title = match &patch.title {
            Some(t) => {
                let trimmed = t.trim();
                if trimmed.is_empty() {
                    anyhow::bail!("Event title cannot be empty");
                }
                trimmed.to_string()
            }
            None => existing.title,
        };
        let event_type = patch.event_type.unwrap_or(existing.event_type);
        let mut status = patch.status.unwrap_or(existing.status);
        let mut starts_at = match patch.starts_at {
            Some(v) => v,
            None => existing.starts_at,
        };
        let mut ends_at = match patch.ends_at {
            Some(v) => v,
            None => existing.ends_at,
        };

        if patch.status == Some(CalendarEventStatus::Unscheduled) && patch.starts_at.is_none() {
            starts_at = None;
            if patch.ends_at.is_none() {
                ends_at = None;
            }
        }
        if patch.starts_at == Some(None) {
            if patch.ends_at.is_none() {
                ends_at = None;
            }
            if patch.status.is_none() && existing.status == CalendarEventStatus::Scheduled {
                status = CalendarEventStatus::Unscheduled;
            }
        }
        if let Some(Some(_)) = patch.starts_at {
            if patch.status.is_none() && existing.status == CalendarEventStatus::Unscheduled {
                status = CalendarEventStatus::Scheduled;
            }
        }

        if status == CalendarEventStatus::Unscheduled && starts_at.is_some() {
            anyhow::bail!("Unscheduled event cannot have a start time");
        }
        match (starts_at, ends_at) {
            (Some(start), Some(end)) if end < start => {
                anyhow::bail!("Event end time cannot be before start time");
            }
            (None, Some(_)) => {
                anyhow::bail!("Event end time requires a start time");
            }
            _ => {}
        }
        let all_day = patch.all_day.unwrap_or(existing.all_day);
        let location = match &patch.location {
            Some(v) => clean_opt_text(v.clone()),
            None => existing.location,
        };
        let description = match &patch.description {
            Some(v) => clean_opt_text(v.clone()),
            None => existing.description,
        };
        let candidate_profile_id = match &patch.candidate_profile_id {
            Some(v) => v.clone(),
            None => existing.candidate_profile_id,
        };
        let job_id = match &patch.job_id {
            Some(v) => v.clone(),
            None => existing.job_id,
        };
        let job_application_id = match &patch.job_application_id {
            Some(v) => v.clone(),
            None => existing.job_application_id,
        };
        let client_id = match &patch.client_id {
            Some(v) => v.clone(),
            None => existing.client_id,
        };

        ensure_active_calendar_parents(
            &tx,
            patch
                .candidate_profile_id
                .as_ref()
                .and_then(|v| v.as_deref()),
            patch.job_id.as_ref().and_then(|v| v.as_deref()),
            patch.job_application_id.as_ref().and_then(|v| v.as_deref()),
            patch.client_id.as_ref().and_then(|v| v.as_deref()),
        )?;

        let now = super::now_sync_timestamp();
        let affected = tx.execute(
            r#"
            UPDATE calendar_events
            SET title = ?1,
                event_type = ?2,
                status = ?3,
                starts_at = ?4,
                ends_at = ?5,
                all_day = ?6,
                location = ?7,
                description = ?8,
                candidate_profile_id = ?9,
                job_id = ?10,
                job_application_id = ?11,
                client_id = ?12,
                updated_at = ?13,
                sync_seq = 0
            WHERE id = ?14 AND deleted_at IS NULL
            "#,
            params![
                title,
                event_type.as_str(),
                status.as_str(),
                starts_at,
                ends_at,
                all_day as i64,
                location,
                description,
                candidate_profile_id,
                job_id,
                job_application_id,
                client_id,
                &now,
                id,
            ],
        )?;
        if affected == 0 {
            anyhow::bail!("Calendar event {} not found", id);
        }
        super::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::CalendarEvents,
            id,
        )?;

        let updated = Self::get_calendar_event_conn(&tx, id)?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn delete_calendar_event(&self, id: &str) -> Result<()> {
        let now = super::now_sync_timestamp();
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let affected = tx.execute(
            "UPDATE calendar_events SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        if affected == 0 {
            anyhow::bail!("Calendar event {} not found", id);
        }
        super::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::CalendarEvents,
            id,
        )?;
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM event_notes WHERE calendar_event_id = ?2 AND deleted_at IS NULL)",
            params![crate::models::SyncTable::EventNotes.as_str(), id],
        )?;
        tx.execute(
            "UPDATE event_notes SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE calendar_event_id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_event_notes(&self, calendar_event_id: &str) -> Result<Vec<EventNote>> {
        let conn = self.read_conn();
        let sql = format!(
            "SELECT {EVENT_NOTE_COLS} FROM event_notes WHERE calendar_event_id = ?1 AND deleted_at IS NULL ORDER BY pinned DESC, created_at DESC, id DESC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![calendar_event_id], map_event_note_row)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn add_event_note(
        &self,
        calendar_event_id: &str,
        content: &str,
        pinned: bool,
    ) -> Result<EventNote> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Note content cannot be empty");
        }
        let id = super::new_uuid_v7();
        let now = super::now_sync_timestamp();
        let conn = self.write_conn();
        let parent_exists: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM calendar_events WHERE id = ?1 AND deleted_at IS NULL",
                params![calendar_event_id],
                |row| row.get(0),
            )
            .optional()?;
        if parent_exists.is_none() {
            anyhow::bail!("Calendar event {} not found", calendar_event_id);
        }
        conn.execute(
            "INSERT INTO event_notes (id, calendar_event_id, content, pinned, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![&id, calendar_event_id, trimmed, pinned as i64, &now],
        )?;
        let sql = format!(
            "SELECT {EVENT_NOTE_COLS} FROM event_notes WHERE id = ?1 AND deleted_at IS NULL"
        );
        let note = conn.query_row(&sql, params![&id], map_event_note_row)?;
        Ok(note)
    }

    pub fn update_event_note(
        &self,
        note_id: &str,
        content: &str,
        pinned: bool,
    ) -> Result<EventNote> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Note content cannot be empty");
        }
        let now = super::now_sync_timestamp();
        let conn = self.write_conn();
        let affected = conn.execute(
            "UPDATE event_notes SET content = ?1, pinned = ?2, updated_at = ?3, sync_seq = 0 WHERE id = ?4 AND deleted_at IS NULL",
            params![trimmed, pinned as i64, &now, note_id],
        )?;
        if affected == 0 {
            anyhow::bail!("Event note {} not found", note_id);
        }
        super::sync::clear_sync_conflict_for_row(
            &conn,
            crate::models::SyncTable::EventNotes,
            note_id,
        )?;
        let sql = format!(
            "SELECT {EVENT_NOTE_COLS} FROM event_notes WHERE id = ?1 AND deleted_at IS NULL"
        );
        let note = conn.query_row(&sql, params![note_id], map_event_note_row)?;
        Ok(note)
    }

    pub fn delete_event_note(&self, note_id: &str) -> Result<()> {
        let now = super::now_sync_timestamp();
        let conn = self.write_conn();
        let affected = conn.execute(
            "UPDATE event_notes SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
            params![&now, note_id],
        )?;
        if affected == 0 {
            anyhow::bail!("Event note {} not found", note_id);
        }
        super::sync::clear_sync_conflict_for_row(
            &conn,
            crate::models::SyncTable::EventNotes,
            note_id,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, Utc};

    use super::*;

    #[test]
    fn calendar_event_crud_and_filters() {
        let db = Database::open_in_memory().expect("in-memory db");
        let now = Utc::now();

        let created = db
            .create_calendar_event(&NewCalendarEvent {
                title: "Technical Screen".to_string(),
                event_type: CalendarEventType::Interview,
                status: CalendarEventStatus::Scheduled,
                starts_at: Some(now + Duration::hours(2)),
                ends_at: Some(now + Duration::hours(3)),
                all_day: false,
                location: Some("https://meet.example.com/abc".to_string()),
                description: Some("Focus on Rust + SQLite".to_string()),
                candidate_profile_id: None,
                job_id: None,
                job_application_id: None,
                client_id: None,
            })
            .expect("create event");

        assert_eq!(created.title, "Technical Screen");
        assert_eq!(created.event_type, CalendarEventType::Interview);
        assert_eq!(created.status, CalendarEventStatus::Scheduled);

        let listed = db
            .list_calendar_events(&CalendarEventFilter {
                start: Some(now),
                end: Some(now + Duration::days(1)),
                ..Default::default()
            })
            .expect("list events");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, created.id);

        let updated = db
            .update_calendar_event(
                &created.id,
                &UpdateCalendarEvent {
                    status: Some(CalendarEventStatus::Completed),
                    location: Some(None),
                    ..Default::default()
                },
            )
            .expect("update event");
        assert_eq!(updated.status, CalendarEventStatus::Completed);
        assert_eq!(updated.location, None);

        db.delete_calendar_event(&created.id).expect("delete event");
        let after_delete = db
            .list_calendar_events(&CalendarEventFilter::default())
            .expect("list after delete");
        assert!(after_delete.is_empty());
    }

    #[test]
    fn unscheduled_calendar_event_lifecycle() {
        let db = Database::open_in_memory().expect("in-memory db");
        let now = Utc::now();

        let created = db
            .create_calendar_event(&NewCalendarEvent {
                title: "Final Round Panel".to_string(),
                event_type: CalendarEventType::Interview,
                status: CalendarEventStatus::Unscheduled,
                starts_at: None,
                ends_at: None,
                all_day: false,
                location: None,
                description: Some("Waiting on interviewer availability".to_string()),
                candidate_profile_id: None,
                job_id: None,
                job_application_id: None,
                client_id: None,
            })
            .expect("create unscheduled event");
        assert_eq!(created.status, CalendarEventStatus::Unscheduled);
        assert_eq!(created.starts_at, None);

        // Date-bounded queries exclude unscheduled events.
        let ranged = db
            .list_calendar_events(&CalendarEventFilter {
                start: Some(now - Duration::days(1)),
                end: Some(now + Duration::days(7)),
                ..Default::default()
            })
            .expect("ranged list");
        assert!(ranged.is_empty());

        // Status filter returns unscheduled events.
        let unscheduled = db
            .list_calendar_events(&CalendarEventFilter {
                status: Some(CalendarEventStatus::Unscheduled),
                ..Default::default()
            })
            .expect("unscheduled list");
        assert_eq!(unscheduled.len(), 1);
        assert_eq!(unscheduled[0].id, created.id);

        // Setting starts_at promotes unscheduled -> scheduled automatically.
        let scheduled = db
            .update_calendar_event(
                &created.id,
                &UpdateCalendarEvent {
                    starts_at: Some(Some(now + Duration::hours(4))),
                    ends_at: Some(Some(now + Duration::hours(5))),
                    ..Default::default()
                },
            )
            .expect("schedule event");
        assert_eq!(scheduled.status, CalendarEventStatus::Scheduled);
        assert!(scheduled.starts_at.is_some());

        // Clearing starts_at returns scheduled -> unscheduled and clears ends_at.
        let reverted = db
            .update_calendar_event(
                &created.id,
                &UpdateCalendarEvent {
                    starts_at: Some(None),
                    ..Default::default()
                },
            )
            .expect("unschedule event");
        assert_eq!(reverted.status, CalendarEventStatus::Unscheduled);
        assert_eq!(reverted.starts_at, None);
        assert_eq!(reverted.ends_at, None);
    }
}
