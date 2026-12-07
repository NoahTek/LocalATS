use anyhow::Result;
use rusqlite::{params, OptionalExtension};

use crate::db::Database;
use crate::models::CandidateResume;

use super::map_candidate_resume_row;

impl Database {
    pub fn delete_candidate_resume(&self, id: i64) -> Result<String> {
        let conn = self.write_conn();
        let (candidate_profile_id, file_path): (i64, String) = conn
            .query_row(
                "SELECT candidate_profile_id, file_path FROM candidate_resumes WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|_| anyhow::anyhow!("Candidate resume {} not found", id))?;

        conn.execute("DELETE FROM candidate_resumes WHERE id = ?1", params![id])?;
        Self::sync_candidate_fts_conn(&conn, candidate_profile_id)?;
        Ok(file_path)
    }

    pub fn add_resume(
        &self,
        candidate_profile_id: i64,
        file_name: &str,
        file_path: &str,
        file_size: Option<i64>,
        raw_text: Option<&str>,
    ) -> Result<CandidateResume> {
        let conn = self.write_conn();
        conn.execute(
            r#"
            INSERT INTO candidate_resumes (candidate_profile_id, file_name, file_path, file_size, raw_text)
            VALUES (?1, ?2, ?3, ?4, ?5)
            "#,
            params![candidate_profile_id, file_name, file_path, file_size, raw_text],
        )?;

        let id = conn.last_insert_rowid();
        Self::sync_candidate_fts_conn(&conn, candidate_profile_id)?;
        let mut stmt = conn.prepare(
            r#"
            SELECT id, candidate_profile_id, file_name, file_path, file_size, raw_text, parse_method, uploaded_at
            FROM candidate_resumes WHERE id = ?1
            "#,
        )?;

        let resume = stmt.query_row(params![id], map_candidate_resume_row)?;
        Ok(resume)
    }

    pub fn list_resumes_for_candidate(&self, candidate_profile_id: i64) -> Result<Vec<CandidateResume>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, candidate_profile_id, file_name, file_path, file_size, raw_text, parse_method, uploaded_at
            FROM candidate_resumes
            WHERE candidate_profile_id = ?1
            ORDER BY uploaded_at DESC, id DESC
            "#,
        )?;

        let rows = stmt.query_map(params![candidate_profile_id], map_candidate_resume_row)?;
        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn get_latest_resume_for_candidate(&self, candidate_profile_id: i64) -> Result<Option<CandidateResume>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, candidate_profile_id, file_name, file_path, file_size, raw_text, parse_method, uploaded_at
            FROM candidate_resumes
            WHERE candidate_profile_id = ?1
            ORDER BY uploaded_at DESC, id DESC
            LIMIT 1
            "#,
        )?;

        let resume = stmt
            .query_row(params![candidate_profile_id], map_candidate_resume_row)
            .optional()?;
        Ok(resume)
    }

    pub fn get_resume_by_id(&self, resume_id: i64) -> Result<Option<CandidateResume>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, candidate_profile_id, file_name, file_path, file_size, raw_text, parse_method, uploaded_at
            FROM candidate_resumes
            WHERE id = ?1
            "#,
        )?;

        let resume = stmt
            .query_row(params![resume_id], map_candidate_resume_row)
            .optional()?;
        Ok(resume)
    }
}
