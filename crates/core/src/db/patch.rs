use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};

use super::{now_sync_timestamp, sync, Database};
use crate::models::{
    CandidateNote, CandidateProfile, Client, ClientNote, EventNote, Job, JobNote,
    UpdateCandidateProfile, UpdateClient, UpdateJob,
};

struct SimpleNoteTarget<'a> {
    table: &'a str,
    fk_col: &'a str,
    not_found_label: &'a str,
}

impl Database {
    // ─────────────────────────────────────────────────────────────
    // Transactional Partial-Update Helpers
    // ─────────────────────────────────────────────────────────────

    fn query_client_conn(conn: &Connection, id: &str) -> Result<Option<Client>> {
        conn.query_row(
            r#"
            SELECT id, name, website, contact_name, contact_email, contact_phone,
                   fee_percentage, notes, default_pipeline_stages, status, created_at, updated_at
            FROM clients
            WHERE id = ?1 AND deleted_at IS NULL
            "#,
            params![id],
            |row| {
                let default_stages_json: Option<String> = row.get(8)?;
                let default_pipeline_stages =
                    default_stages_json.and_then(|s| serde_json::from_str(&s).ok());
                Ok(Client {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    website: row.get(2)?,
                    contact_name: row.get(3)?,
                    contact_email: row.get(4)?,
                    contact_phone: row.get(5)?,
                    fee_percentage: row.get(6)?,
                    notes: row.get(7)?,
                    default_pipeline_stages,
                    status: row.get(9)?,
                    created_at: row.get(10)?,
                    updated_at: row.get(11)?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    pub(crate) fn patch_client_tx<E>(
        &self,
        id: &str,
        merge: impl FnOnce(Option<Client>) -> std::result::Result<UpdateClient, E>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<Client, E> {
        let mut conn = self.try_write_conn().map_err(&map_err)?;
        let tx = conn.transaction().map_err(|e| map_err(e.into()))?;
        let existing = Self::query_client_conn(&tx, id).map_err(&map_err)?;
        let merged = merge(existing)?;
        let now = now_sync_timestamp();
        let affected = tx
            .execute(
                r#"
                UPDATE clients
                SET name = ?1,
                    website = ?2,
                    contact_name = ?3,
                    contact_email = ?4,
                    contact_phone = ?5,
                    fee_percentage = ?6,
                    notes = ?7,
                    status = COALESCE(?8, status),
                    updated_at = ?9,
                    sync_seq = 0
                WHERE id = ?10 AND deleted_at IS NULL
                "#,
                params![
                    merged.name.trim(),
                    merged.website,
                    merged.contact_name,
                    merged.contact_email,
                    merged.contact_phone,
                    merged.fee_percentage,
                    merged.notes,
                    merged.status,
                    now,
                    id,
                ],
            )
            .map_err(|e| map_err(e.into()))?;
        if affected == 0 {
            return Err(map_err(anyhow::anyhow!("Client {id} not found")));
        }
        sync::clear_sync_conflict_for_row(&tx, crate::models::SyncTable::Clients, id)
            .map_err(&map_err)?;
        let updated = Self::query_client_conn(&tx, id)
            .map_err(&map_err)?
            .ok_or_else(|| map_err(anyhow::anyhow!("Updated client {id} not found")))?;
        tx.commit().map_err(|e| map_err(e.into()))?;
        Ok(updated)
    }

    pub(crate) fn patch_job_tx<E>(
        &self,
        id: &str,
        merge: impl FnOnce(Option<Job>) -> std::result::Result<UpdateJob, E>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<Job, E> {
        let mut conn = self.try_write_conn().map_err(&map_err)?;
        let tx = conn.transaction().map_err(|e| map_err(e.into()))?;
        let existing = Self::get_job_conn(&tx, id).map_err(&map_err)?;
        let merged = merge(existing)?;
        let updated = Self::update_job_conn(&tx, id, &merged).map_err(&map_err)?;
        tx.commit().map_err(|e| map_err(e.into()))?;
        Ok(updated)
    }

    pub(crate) fn patch_candidate_tx<E>(
        &self,
        id: &str,
        merge: impl FnOnce(Option<CandidateProfile>) -> std::result::Result<UpdateCandidateProfile, E>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<CandidateProfile, E> {
        let mut conn = self.try_write_conn().map_err(&map_err)?;
        let tx = conn.transaction().map_err(|e| map_err(e.into()))?;
        let existing = Self::get_candidate_profile_conn(&tx, id).map_err(&map_err)?;
        let merged = merge(existing)?;
        let updated = Self::update_candidate_profile_conn(&tx, id, &merged).map_err(&map_err)?;
        tx.commit().map_err(|e| map_err(e.into()))?;
        Ok(updated)
    }

    pub(crate) fn patch_candidate_note_tx<E>(
        &self,
        note_id: &str,
        content: Option<&str>,
        job_application_id: Option<Option<&str>>,
        pinned: Option<bool>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<CandidateNote, E> {
        let mut conn = self.try_write_conn().map_err(&map_err)?;
        let tx = conn.transaction().map_err(|e| map_err(e.into()))?;
        let existing: Option<(String, Option<String>, String, bool)> = tx
            .query_row(
                "SELECT candidate_profile_id, job_application_id, content, pinned FROM candidate_notes WHERE id = ?1 AND deleted_at IS NULL",
                params![note_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get::<_, i64>(3)? != 0)),
            )
            .optional()
            .map_err(|e| map_err(e.into()))?;
        let (_candidate_profile_id, cur_app_id, cur_content, cur_pinned) =
            existing.ok_or_else(|| map_err(anyhow::anyhow!("Note {note_id} not found")))?;

        let next_content = content.unwrap_or(&cur_content);
        let next_app_id = match job_application_id {
            None => cur_app_id.as_deref(),
            Some(v) => v,
        };
        let next_pinned = pinned.unwrap_or(cur_pinned);
        let now = now_sync_timestamp();

        tx.execute(
            "UPDATE candidate_notes SET content = ?1, job_application_id = ?2, pinned = ?3, updated_at = ?4, sync_seq = 0 WHERE id = ?5 AND deleted_at IS NULL",
            params![next_content, next_app_id, next_pinned as i64, now, note_id],
        )
        .map_err(|e| map_err(e.into()))?;
        sync::clear_sync_conflict_for_row(&tx, crate::models::SyncTable::CandidateNotes, note_id)
            .map_err(&map_err)?;

        let updated = tx
            .query_row(
                "SELECT id, candidate_profile_id, job_application_id, content, pinned, created_at FROM candidate_notes WHERE id = ?1",
                params![note_id],
                |row| {
                    Ok(CandidateNote {
                        id: row.get(0)?,
                        candidate_profile_id: row.get(1)?,
                        job_application_id: row.get(2)?,
                        content: row.get(3)?,
                        pinned: row.get::<_, i64>(4)? != 0,
                        created_at: row.get(5)?,
                    })
                },
            )
            .map_err(|e| map_err(e.into()))?;
        tx.commit().map_err(|e| map_err(e.into()))?;
        Ok(updated)
    }

    fn patch_simple_note_tx<E>(
        &self,
        target: SimpleNoteTarget<'_>,
        note_id: &str,
        content: Option<&str>,
        pinned: Option<bool>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<(String, String, String, bool, chrono::DateTime<chrono::Utc>), E> {
        let SimpleNoteTarget {
            table,
            fk_col,
            not_found_label,
        } = target;
        let mut conn = self.try_write_conn().map_err(&map_err)?;
        let tx = conn.transaction().map_err(|e| map_err(e.into()))?;
        let select_existing_sql =
            format!("SELECT content, pinned FROM {table} WHERE id = ?1 AND deleted_at IS NULL");
        let existing: Option<(String, bool)> = tx
            .query_row(&select_existing_sql, params![note_id], |r| {
                Ok((r.get(0)?, r.get::<_, i64>(1)? != 0))
            })
            .optional()
            .map_err(|e| map_err(e.into()))?;
        let (cur_content, cur_pinned) = existing
            .ok_or_else(|| map_err(anyhow::anyhow!("{not_found_label} {note_id} not found")))?;

        let next_content = content.unwrap_or(&cur_content);
        let next_pinned = pinned.unwrap_or(cur_pinned);
        let now = now_sync_timestamp();

        let update_sql = format!("UPDATE {table} SET content = ?1, pinned = ?2, updated_at = ?3, sync_seq = 0 WHERE id = ?4 AND deleted_at IS NULL");
        tx.execute(
            &update_sql,
            params![next_content, next_pinned as i64, now, note_id],
        )
        .map_err(|e| map_err(e.into()))?;
        if let Some(sync_table) = crate::models::SyncTable::from_str_name(table) {
            sync::clear_sync_conflict_for_row(&tx, sync_table, note_id).map_err(&map_err)?;
        }

        let select_sql =
            format!("SELECT id, {fk_col}, content, pinned, created_at FROM {table} WHERE id = ?1");
        let row = tx
            .query_row(&select_sql, params![note_id], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, i64>(3)? != 0,
                    r.get(4)?,
                ))
            })
            .map_err(|e| map_err(e.into()))?;
        tx.commit().map_err(|e| map_err(e.into()))?;
        Ok(row)
    }

    pub(crate) fn patch_client_note_tx<E>(
        &self,
        note_id: &str,
        content: Option<&str>,
        pinned: Option<bool>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<ClientNote, E> {
        let (id, client_id, content, pinned, created_at) = self.patch_simple_note_tx(
            SimpleNoteTarget {
                table: "client_notes",
                fk_col: "client_id",
                not_found_label: "Note",
            },
            note_id,
            content,
            pinned,
            map_err,
        )?;
        Ok(ClientNote {
            id,
            client_id,
            content,
            pinned,
            created_at,
        })
    }

    pub(crate) fn patch_job_note_tx<E>(
        &self,
        note_id: &str,
        content: Option<&str>,
        pinned: Option<bool>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<JobNote, E> {
        let (id, job_id, content, pinned, created_at) = self.patch_simple_note_tx(
            SimpleNoteTarget {
                table: "job_notes",
                fk_col: "job_id",
                not_found_label: "Note",
            },
            note_id,
            content,
            pinned,
            map_err,
        )?;
        Ok(JobNote {
            id,
            job_id,
            content,
            pinned,
            created_at,
        })
    }

    pub(crate) fn patch_event_note_tx<E>(
        &self,
        note_id: &str,
        content: Option<&str>,
        pinned: Option<bool>,
        map_err: impl Fn(anyhow::Error) -> E,
    ) -> std::result::Result<EventNote, E> {
        let (id, calendar_event_id, content, pinned, created_at) = self.patch_simple_note_tx(
            SimpleNoteTarget {
                table: "event_notes",
                fk_col: "calendar_event_id",
                not_found_label: "Event note",
            },
            note_id,
            content,
            pinned,
            map_err,
        )?;
        Ok(EventNote {
            id,
            calendar_event_id,
            content,
            pinned,
            created_at,
        })
    }
}
