use anyhow::{Context, Result};
use rusqlite::{params, types::Value, Row};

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
    e.created_at,
    e.updated_at
FROM calendar_events e
LEFT JOIN candidate_profiles cp ON cp.id = e.candidate_profile_id
LEFT JOIN jobs j ON j.id = e.job_id
LEFT JOIN clients cl ON cl.id = e.client_id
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
        created_at: row.get(16)?,
        updated_at: row.get(17)?,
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

impl Database {
    pub fn get_calendar_event(&self, id: i64) -> Result<CalendarEventItem> {
        let conn = self.read_conn();
        let sql = format!("{SELECT_CALENDAR_EVENT_SQL} WHERE e.id = ?1");
        conn.query_row(&sql, params![id], map_calendar_event_row)
            .with_context(|| format!("Calendar event {} not found", id))
    }

    pub fn list_calendar_events(&self, filter: &CalendarEventFilter) -> Result<Vec<CalendarEventItem>> {
        let conn = self.read_conn();
        let mut sql = String::from(SELECT_CALENDAR_EVENT_SQL);
        let mut conditions: Vec<String> = Vec::new();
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
            conditions.push(format!("datetime(e.starts_at) <= datetime(?{})", values.len()));
        }
        if let Some(event_type) = filter.event_type {
            values.push(Value::Text(event_type.as_str().to_string()));
            conditions.push(format!("e.event_type = ?{}", values.len()));
        }
        if let Some(status) = filter.status {
            values.push(Value::Text(status.as_str().to_string()));
            conditions.push(format!("e.status = ?{}", values.len()));
        }
        if let Some(candidate_id) = filter.candidate_profile_id {
            values.push(Value::Integer(candidate_id));
            conditions.push(format!("e.candidate_profile_id = ?{}", values.len()));
        }
        if let Some(job_id) = filter.job_id {
            values.push(Value::Integer(job_id));
            conditions.push(format!("e.job_id = ?{}", values.len()));
        }
        if let Some(client_id) = filter.client_id {
            values.push(Value::Integer(client_id));
            conditions.push(format!("e.client_id = ?{}", values.len()));
        }

        if !conditions.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&conditions.join(" AND "));
        }
        sql.push_str(" ORDER BY e.starts_at ASC, e.id ASC");

        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(rusqlite::params_from_iter(values.iter()), map_calendar_event_row)?;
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
        if let Some(ends_at) = input.ends_at {
            if ends_at < input.starts_at {
                anyhow::bail!("Event end time cannot be before start time");
            }
        }

        let location = clean_opt_text(input.location.clone());
        let description = clean_opt_text(input.description.clone());

        let id = {
            let conn = self.write_conn();
            conn.execute(
                r#"
                INSERT INTO calendar_events (
                    title, event_type, status, starts_at, ends_at, all_day,
                    location, description, candidate_profile_id, job_id, job_application_id, client_id
                )
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                "#,
                params![
                    title,
                    input.event_type.as_str(),
                    input.status.as_str(),
                    input.starts_at,
                    input.ends_at,
                    input.all_day as i64,
                    location,
                    description,
                    input.candidate_profile_id,
                    input.job_id,
                    input.job_application_id,
                    input.client_id,
                ],
            )?;
            conn.last_insert_rowid()
        };

        self.get_calendar_event(id)
    }

    pub fn update_calendar_event(
        &self,
        id: i64,
        patch: &UpdateCalendarEvent,
    ) -> Result<CalendarEventItem> {
        let existing = self.get_calendar_event(id)?;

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
        let status = patch.status.unwrap_or(existing.status);
        let starts_at = patch.starts_at.unwrap_or(existing.starts_at);
        let ends_at = match patch.ends_at {
            Some(v) => v,
            None => existing.ends_at,
        };
        if let Some(end) = ends_at {
            if end < starts_at {
                anyhow::bail!("Event end time cannot be before start time");
            }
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
        let candidate_profile_id = match patch.candidate_profile_id {
            Some(v) => v,
            None => existing.candidate_profile_id,
        };
        let job_id = match patch.job_id {
            Some(v) => v,
            None => existing.job_id,
        };
        let job_application_id = match patch.job_application_id {
            Some(v) => v,
            None => existing.job_application_id,
        };
        let client_id = match patch.client_id {
            Some(v) => v,
            None => existing.client_id,
        };

        {
            let conn = self.write_conn();
            let affected = conn.execute(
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
                    updated_at = CURRENT_TIMESTAMP
                WHERE id = ?13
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
                    id,
                ],
            )?;
            if affected == 0 {
                anyhow::bail!("Calendar event {} not found", id);
            }
        }

        self.get_calendar_event(id)
    }

    pub fn delete_calendar_event(&self, id: i64) -> Result<()> {
        let conn = self.write_conn();
        let affected = conn.execute("DELETE FROM calendar_events WHERE id = ?1", params![id])?;
        if affected == 0 {
            anyhow::bail!("Calendar event {} not found", id);
        }
        Ok(())
    }

    pub fn list_event_notes(&self, calendar_event_id: i64) -> Result<Vec<EventNote>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            "SELECT id, calendar_event_id, content, pinned, created_at FROM event_notes WHERE calendar_event_id = ?1 ORDER BY pinned DESC, created_at DESC, id DESC",
        )?;
        let rows = stmt.query_map(params![calendar_event_id], |row| {
            Ok(EventNote {
                id: row.get(0)?,
                calendar_event_id: row.get(1)?,
                content: row.get(2)?,
                pinned: row.get::<_, i64>(3)? != 0,
                created_at: row.get(4)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    pub fn add_event_note(&self, calendar_event_id: i64, content: &str, pinned: bool) -> Result<EventNote> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Note content cannot be empty");
        }
        let conn = self.write_conn();
        conn.execute(
            "INSERT INTO event_notes (calendar_event_id, content, pinned) VALUES (?1, ?2, ?3)",
            params![calendar_event_id, trimmed, pinned as i64],
        )?;
        let id = conn.last_insert_rowid();
        let note = conn.query_row(
            "SELECT id, calendar_event_id, content, pinned, created_at FROM event_notes WHERE id = ?1",
            params![id],
            |row| {
                Ok(EventNote {
                    id: row.get(0)?,
                    calendar_event_id: row.get(1)?,
                    content: row.get(2)?,
                    pinned: row.get::<_, i64>(3)? != 0,
                    created_at: row.get(4)?,
                })
            },
        )?;
        Ok(note)
    }

    pub fn update_event_note(&self, note_id: i64, content: &str, pinned: bool) -> Result<EventNote> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Note content cannot be empty");
        }
        let conn = self.write_conn();
        let affected = conn.execute(
            "UPDATE event_notes SET content = ?1, pinned = ?2 WHERE id = ?3",
            params![trimmed, pinned as i64, note_id],
        )?;
        if affected == 0 {
            anyhow::bail!("Event note {} not found", note_id);
        }
        let note = conn.query_row(
            "SELECT id, calendar_event_id, content, pinned, created_at FROM event_notes WHERE id = ?1",
            params![note_id],
            |row| {
                Ok(EventNote {
                    id: row.get(0)?,
                    calendar_event_id: row.get(1)?,
                    content: row.get(2)?,
                    pinned: row.get::<_, i64>(3)? != 0,
                    created_at: row.get(4)?,
                })
            },
        )?;
        Ok(note)
    }

    pub fn delete_event_note(&self, note_id: i64) -> Result<()> {
        let conn = self.write_conn();
        let affected = conn.execute("DELETE FROM event_notes WHERE id = ?1", params![note_id])?;
        if affected == 0 {
            anyhow::bail!("Event note {} not found", note_id);
        }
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
                starts_at: now + Duration::hours(2),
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
                created.id,
                &UpdateCalendarEvent {
                    status: Some(CalendarEventStatus::Completed),
                    location: Some(None),
                    ..Default::default()
                },
            )
            .expect("update event");
        assert_eq!(updated.status, CalendarEventStatus::Completed);
        assert_eq!(updated.location, None);

        db.delete_calendar_event(created.id).expect("delete event");
        let after_delete = db
            .list_calendar_events(&CalendarEventFilter::default())
            .expect("list after delete");
        assert!(after_delete.is_empty());
    }
}
