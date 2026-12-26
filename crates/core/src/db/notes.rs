use anyhow::Result;
use rusqlite::{params, OptionalExtension};

use crate::models::{CandidateNote, ClientNote, JobNote};

use super::Database;

type EntityNoteRow = (String, String, String, bool, chrono::DateTime<chrono::Utc>);

impl Database {
    pub fn add_note(
        &self,
        candidate_profile_id: &str,
        job_application_id: Option<&str>,
        content: &str,
        pinned: bool,
    ) -> Result<CandidateNote> {
        let id = super::new_uuid_v7();
        let now = super::now_sync_timestamp();
        let conn = self.write_conn();
        let parent_exists: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM candidate_profiles WHERE id = ?1 AND deleted_at IS NULL",
                params![candidate_profile_id],
                |row| row.get(0),
            )
            .optional()?;
        if parent_exists.is_none() {
            anyhow::bail!("Candidate profile {} not found", candidate_profile_id);
        }
        if let Some(app_id) = job_application_id {
            let app_exists: Option<i64> = conn
                .query_row(
                    "SELECT 1 FROM job_applications WHERE id = ?1 AND deleted_at IS NULL",
                    params![app_id],
                    |row| row.get(0),
                )
                .optional()?;
            if app_exists.is_none() {
                anyhow::bail!("Job application {} not found", app_id);
            }
        }
        conn.execute(
            r#"
            INSERT INTO candidate_notes (id, candidate_profile_id, job_application_id, content, pinned, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
            "#,
            params![&id, candidate_profile_id, job_application_id, content, pinned as i64, &now],
        )?;

        let mut stmt = conn.prepare(
            r#"
            SELECT id, candidate_profile_id, job_application_id, content, pinned, created_at
            FROM candidate_notes WHERE id = ?1
            "#,
        )?;

        let note = stmt.query_row(params![&id], |row| {
            Ok(CandidateNote {
                id: row.get(0)?,
                candidate_profile_id: row.get(1)?,
                job_application_id: row.get(2)?,
                content: row.get(3)?,
                pinned: row.get::<_, i64>(4)? != 0,
                created_at: row.get(5)?,
            })
        })?;

        Ok(note)
    }

    pub fn update_note(
        &self,
        note_id: &str,
        content: &str,
        job_application_id: Option<&str>,
        pinned: bool,
    ) -> Result<CandidateNote> {
        let now = super::now_sync_timestamp();
        let conn = self.write_conn();
        if let Some(app_id) = job_application_id {
            let app_exists: Option<i64> = conn
                .query_row(
                    "SELECT 1 FROM job_applications WHERE id = ?1 AND deleted_at IS NULL",
                    params![app_id],
                    |row| row.get(0),
                )
                .optional()?;
            if app_exists.is_none() {
                anyhow::bail!("Job application {} not found", app_id);
            }
        }
        let affected = conn.execute(
            "UPDATE candidate_notes SET content = ?1, job_application_id = ?2, pinned = ?3, updated_at = ?4, sync_seq = 0 WHERE id = ?5 AND deleted_at IS NULL",
            params![content, job_application_id, pinned as i64, &now, note_id],
        )?;
        if affected == 0 {
            anyhow::bail!("Note {} not found", note_id);
        }
        super::sync::clear_sync_conflict_for_row(
            &conn,
            crate::models::SyncTable::CandidateNotes,
            note_id,
        )?;

        let mut stmt = conn.prepare(
            r#"
            SELECT id, candidate_profile_id, job_application_id, content, pinned, created_at
            FROM candidate_notes WHERE id = ?1 AND deleted_at IS NULL
            "#,
        )?;
        let note = stmt.query_row(params![note_id], |row| {
            Ok(CandidateNote {
                id: row.get(0)?,
                candidate_profile_id: row.get(1)?,
                job_application_id: row.get(2)?,
                content: row.get(3)?,
                pinned: row.get::<_, i64>(4)? != 0,
                created_at: row.get(5)?,
            })
        })?;
        Ok(note)
    }

    pub fn delete_note(&self, note_id: &str) -> Result<()> {
        let now = super::now_sync_timestamp();
        let conn = self.write_conn();
        let affected = conn.execute(
            "UPDATE candidate_notes SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
            params![&now, note_id],
        )?;
        if affected == 0 {
            anyhow::bail!("Note {} not found", note_id);
        }
        super::sync::clear_sync_conflict_for_row(
            &conn,
            crate::models::SyncTable::CandidateNotes,
            note_id,
        )?;
        Ok(())
    }

    pub fn list_notes_for_candidate(
        &self,
        candidate_profile_id: &str,
    ) -> Result<Vec<CandidateNote>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, candidate_profile_id, job_application_id, content, pinned, created_at
            FROM candidate_notes
            WHERE candidate_profile_id = ?1 AND deleted_at IS NULL
            ORDER BY pinned DESC, created_at DESC
            "#,
        )?;

        let notes = stmt
            .query_map(params![candidate_profile_id], |row| {
                Ok(CandidateNote {
                    id: row.get(0)?,
                    candidate_profile_id: row.get(1)?,
                    job_application_id: row.get(2)?,
                    content: row.get(3)?,
                    pinned: row.get::<_, i64>(4)? != 0,
                    created_at: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(notes)
    }

    fn insert_entity_note(
        &self,
        table: &str,
        parent_table: &str,
        fk_col: &str,
        entity_id: &str,
        content: &str,
        pinned: bool,
    ) -> Result<EntityNoteRow> {
        let id = super::new_uuid_v7();
        let now = super::now_sync_timestamp();
        let conn = self.write_conn();
        let check_sql =
            format!("SELECT 1 FROM {parent_table} WHERE id = ?1 AND deleted_at IS NULL");
        let parent_exists: Option<i64> = conn
            .query_row(&check_sql, params![entity_id], |r| r.get(0))
            .optional()?;
        if parent_exists.is_none() {
            anyhow::bail!("{} {} not found", parent_table, entity_id);
        }
        let insert_sql = format!(
            "INSERT INTO {table} (id, {fk_col}, content, pinned, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?5)"
        );
        conn.execute(
            &insert_sql,
            params![&id, entity_id, content, pinned as i64, &now],
        )?;
        let select_sql = format!("SELECT id, {fk_col}, content, pinned, created_at FROM {table} WHERE id = ?1 AND deleted_at IS NULL");
        let mut stmt = conn.prepare(&select_sql)?;
        let row = stmt.query_row(params![&id], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, i64>(3)? != 0,
                r.get(4)?,
            ))
        })?;
        Ok(row)
    }

    fn update_entity_note(
        &self,
        table: &str,
        fk_col: &str,
        note_id: &str,
        content: &str,
        pinned: bool,
    ) -> Result<EntityNoteRow> {
        let now = super::now_sync_timestamp();
        let conn = self.write_conn();
        let update_sql = format!("UPDATE {table} SET content = ?1, pinned = ?2, updated_at = ?3, sync_seq = 0 WHERE id = ?4 AND deleted_at IS NULL");
        let affected = conn.execute(&update_sql, params![content, pinned as i64, &now, note_id])?;
        if affected == 0 {
            anyhow::bail!("Note {} not found", note_id);
        }
        if let Some(sync_table) = crate::models::SyncTable::from_str_name(table) {
            super::sync::clear_sync_conflict_for_row(&conn, sync_table, note_id)?;
        }
        let select_sql = format!("SELECT id, {fk_col}, content, pinned, created_at FROM {table} WHERE id = ?1 AND deleted_at IS NULL");
        let mut stmt = conn.prepare(&select_sql)?;
        let row = stmt.query_row(params![note_id], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get::<_, i64>(3)? != 0,
                r.get(4)?,
            ))
        })?;
        Ok(row)
    }

    fn delete_entity_note(&self, table: &str, note_id: &str) -> Result<()> {
        let now = super::now_sync_timestamp();
        let conn = self.write_conn();
        let delete_sql = format!("UPDATE {table} SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL");
        let affected = conn.execute(&delete_sql, params![&now, note_id])?;
        if affected == 0 {
            anyhow::bail!("Note {} not found", note_id);
        }
        if let Some(sync_table) = crate::models::SyncTable::from_str_name(table) {
            super::sync::clear_sync_conflict_for_row(&conn, sync_table, note_id)?;
        }
        Ok(())
    }

    fn list_entity_notes(
        &self,
        table: &str,
        fk_col: &str,
        entity_id: &str,
    ) -> Result<Vec<EntityNoteRow>> {
        let conn = self.read_conn();
        let select_sql = format!(
            "SELECT id, {fk_col}, content, pinned, created_at FROM {table} WHERE {fk_col} = ?1 AND deleted_at IS NULL ORDER BY pinned DESC, created_at DESC, id DESC"
        );
        let mut stmt = conn.prepare(&select_sql)?;
        let rows = stmt
            .query_map(params![entity_id], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, i64>(3)? != 0,
                    r.get(4)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn add_client_note(
        &self,
        client_id: &str,
        content: &str,
        pinned: bool,
    ) -> Result<ClientNote> {
        let (id, client_id, content, pinned, created_at) = self.insert_entity_note(
            "client_notes",
            "clients",
            "client_id",
            client_id,
            content,
            pinned,
        )?;
        Ok(ClientNote {
            id,
            client_id,
            content,
            pinned,
            created_at,
        })
    }

    pub fn update_client_note(
        &self,
        note_id: &str,
        content: &str,
        pinned: bool,
    ) -> Result<ClientNote> {
        let (id, client_id, content, pinned, created_at) =
            self.update_entity_note("client_notes", "client_id", note_id, content, pinned)?;
        Ok(ClientNote {
            id,
            client_id,
            content,
            pinned,
            created_at,
        })
    }

    pub fn delete_client_note(&self, note_id: &str) -> Result<()> {
        self.delete_entity_note("client_notes", note_id)
    }

    pub fn list_client_notes(&self, client_id: &str) -> Result<Vec<ClientNote>> {
        let rows = self.list_entity_notes("client_notes", "client_id", client_id)?;
        Ok(rows
            .into_iter()
            .map(|(id, client_id, content, pinned, created_at)| ClientNote {
                id,
                client_id,
                content,
                pinned,
                created_at,
            })
            .collect())
    }

    pub fn add_job_note(&self, job_id: &str, content: &str, pinned: bool) -> Result<JobNote> {
        let (id, job_id, content, pinned, created_at) =
            self.insert_entity_note("job_notes", "jobs", "job_id", job_id, content, pinned)?;
        Ok(JobNote {
            id,
            job_id,
            content,
            pinned,
            created_at,
        })
    }

    pub fn update_job_note(&self, note_id: &str, content: &str, pinned: bool) -> Result<JobNote> {
        let (id, job_id, content, pinned, created_at) =
            self.update_entity_note("job_notes", "job_id", note_id, content, pinned)?;
        Ok(JobNote {
            id,
            job_id,
            content,
            pinned,
            created_at,
        })
    }

    pub fn delete_job_note(&self, note_id: &str) -> Result<()> {
        self.delete_entity_note("job_notes", note_id)
    }

    pub fn list_job_notes(&self, job_id: &str) -> Result<Vec<JobNote>> {
        let rows = self.list_entity_notes("job_notes", "job_id", job_id)?;
        Ok(rows
            .into_iter()
            .map(|(id, job_id, content, pinned, created_at)| JobNote {
                id,
                job_id,
                content,
                pinned,
                created_at,
            })
            .collect())
    }
}
