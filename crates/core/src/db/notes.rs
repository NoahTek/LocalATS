use anyhow::Result;
use rusqlite::{params, OptionalExtension};

use crate::models::{CandidateNote, ClientNote, JobNote};

use super::Database;

type EntityNoteRow = (String, String, String, bool, chrono::DateTime<chrono::Utc>);

fn ensure_job_application_belongs_to_candidate(
    conn: &rusqlite::Connection,
    app_id: &str,
    candidate_profile_id: &str,
) -> Result<()> {
    let app_candidate_id: Option<String> = conn
        .query_row(
            "SELECT candidate_profile_id FROM job_applications WHERE id = ?1 AND deleted_at IS NULL",
            params![app_id],
            |row| row.get(0),
        )
        .optional()?;
    match app_candidate_id {
        None => anyhow::bail!("Job application {} not found", app_id),
        Some(owner_id) if owner_id != candidate_profile_id => {
            anyhow::bail!(
                "Job application {} does not belong to candidate profile {}",
                app_id,
                candidate_profile_id
            );
        }
        Some(_) => Ok(()),
    }
}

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
        let conn = self.try_write_conn()?;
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
            ensure_job_application_belongs_to_candidate(&conn, app_id, candidate_profile_id)?;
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
        let conn = self.try_write_conn()?;
        if let Some(app_id) = job_application_id {
            let note_candidate_id: Option<String> = conn
                .query_row(
                    "SELECT candidate_profile_id FROM candidate_notes WHERE id = ?1 AND deleted_at IS NULL",
                    params![note_id],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(note_candidate_id) = note_candidate_id else {
                anyhow::bail!("Note {} not found", note_id);
            };
            ensure_job_application_belongs_to_candidate(&conn, app_id, &note_candidate_id)?;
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
        let conn = self.try_write_conn()?;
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
        let conn = self.try_read_conn()?;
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
        let conn = self.try_write_conn()?;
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
        let conn = self.try_write_conn()?;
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
        let conn = self.try_write_conn()?;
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
        let conn = self.try_read_conn()?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn seed_candidate_and_app(db: &Database) -> (String, String, String, String) {
        let conn = db.write_conn();
        let client_id = "client-1".to_string();
        let job_id = "job-1".to_string();
        let cand_a = "cand-a".to_string();
        let cand_b = "cand-b".to_string();
        let app_a = "app-a".to_string();
        let app_b = "app-b".to_string();

        conn.execute(
            "INSERT INTO clients (id, name) VALUES (?1, 'Acme Corp')",
            params![&client_id],
        )
        .expect("insert client");
        conn.execute(
            "INSERT INTO jobs (id, client_id, title) VALUES (?1, ?2, 'Engineer')",
            params![&job_id, &client_id],
        )
        .expect("insert job");
        conn.execute(
            "INSERT INTO candidate_profiles (id, first_name, last_name) VALUES (?1, 'Alice', 'A'), (?2, 'Bob', 'B')",
            params![&cand_a, &cand_b],
        )
        .expect("insert candidates");
        conn.execute(
            "INSERT INTO job_applications (id, job_id, candidate_profile_id) VALUES (?1, ?3, ?4), (?2, ?3, ?5)",
            params![&app_a, &app_b, &job_id, &cand_a, &cand_b],
        )
        .expect("insert apps");

        (cand_a, cand_b, app_a, app_b)
    }

    #[test]
    fn add_and_update_note_validates_job_application_ownership() {
        let db = Database::open_in_memory().expect("in-memory db");
        let (cand_a, cand_b, app_a, app_b) = seed_candidate_and_app(&db);

        // Matching candidate and application succeeds.
        let note = db
            .add_note(&cand_a, Some(&app_a), "Initial note", false)
            .expect("valid add_note");
        assert_eq!(note.candidate_profile_id, cand_a);
        assert_eq!(note.job_application_id.as_deref(), Some(app_a.as_str()));

        // Mismatched candidate and application fails.
        let err = db
            .add_note(&cand_a, Some(&app_b), "Cross-candidate note", false)
            .expect_err("mismatched add_note should fail");
        assert!(
            err.to_string().contains(&format!(
                "Job application {app_b} does not belong to candidate profile {cand_a}"
            )),
            "unexpected error: {err}"
        );

        // Updating a note to point to another candidate's application fails.
        let err = db
            .update_note(&note.id, "Updated note", Some(&app_b), true)
            .expect_err("mismatched update_note should fail");
        assert!(
            err.to_string().contains(&format!(
                "Job application {app_b} does not belong to candidate profile {cand_a}"
            )),
            "unexpected error: {err}"
        );

        // Updating with the owning application or clearing it succeeds.
        let updated = db
            .update_note(&note.id, "Updated note", Some(&app_a), true)
            .expect("valid update_note");
        assert!(updated.pinned);
        assert_eq!(updated.job_application_id.as_deref(), Some(app_a.as_str()));

        let cleared = db
            .update_note(&note.id, "Cleared app", None, false)
            .expect("clear app on update_note");
        assert_eq!(cleared.job_application_id, None);

        // Soft-deleted application fails.
        {
            let conn = db.write_conn();
            conn.execute(
                "UPDATE job_applications SET deleted_at = '2026-01-01T00:00:00.000Z' WHERE id = ?1",
                params![&app_b],
            )
            .expect("soft delete app_b");
        }
        let err = db
            .add_note(&cand_b, Some(&app_b), "Deleted app note", false)
            .expect_err("soft-deleted app should fail");
        assert!(
            err.to_string().contains("not found"),
            "unexpected error: {err}"
        );
    }
}
