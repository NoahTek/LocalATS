use anyhow::Result;
use rusqlite::{params, OptionalExtension};

use crate::db::Database;
use crate::models::CandidateResume;

use super::map_candidate_resume_row;

const CANDIDATE_RESUME_COLS: &str =
    "id, candidate_profile_id, file_name, file_path, file_size, raw_text, parse_method, uploaded_at";

impl Database {
    pub fn delete_candidate_resume(&self, id: &str) -> Result<String> {
        let now = crate::db::now_sync_timestamp();
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let (candidate_profile_id, file_path): (String, String) = tx
            .query_row(
                "SELECT candidate_profile_id, file_path FROM candidate_resumes WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| anyhow::anyhow!("Candidate resume {} not found", id))?;

        tx.execute(
            "UPDATE candidate_resumes SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        crate::db::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::CandidateResumes,
            id,
        )?;
        Self::sync_candidate_fts_conn(&tx, &candidate_profile_id)?;
        tx.commit()?;
        Ok(file_path)
    }

    pub(crate) fn add_resume_conn(
        tx: &rusqlite::Connection,
        candidate_profile_id: &str,
        file_name: &str,
        file_path: &str,
        file_size: Option<i64>,
        raw_text: Option<&str>,
    ) -> Result<CandidateResume> {
        let id = crate::db::new_uuid_v7();
        let now = crate::db::now_sync_timestamp();
        let parent_exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM candidate_profiles WHERE id = ?1 AND deleted_at IS NULL",
                params![candidate_profile_id],
                |row| row.get(0),
            )
            .optional()?;
        if parent_exists.is_none() {
            anyhow::bail!("Candidate profile {} not found", candidate_profile_id);
        }
        tx.execute(
            r#"
            INSERT INTO candidate_resumes (id, candidate_profile_id, file_name, file_path, file_size, raw_text, uploaded_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
            "#,
            params![&id, candidate_profile_id, file_name, file_path, file_size, raw_text, &now],
        )?;

        Self::sync_candidate_fts_conn(tx, candidate_profile_id)?;
        let sql = format!("SELECT {CANDIDATE_RESUME_COLS} FROM candidate_resumes WHERE id = ?1 AND deleted_at IS NULL");
        let mut stmt = tx.prepare(&sql)?;
        let resume = stmt.query_row(params![&id], map_candidate_resume_row)?;
        Ok(resume)
    }

    pub fn add_resume(
        &self,
        candidate_profile_id: &str,
        file_name: &str,
        file_path: &str,
        file_size: Option<i64>,
        raw_text: Option<&str>,
    ) -> Result<CandidateResume> {
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let resume = Self::add_resume_conn(
            &tx,
            candidate_profile_id,
            file_name,
            file_path,
            file_size,
            raw_text,
        )?;
        tx.commit()?;
        Ok(resume)
    }

    pub fn list_resumes_for_candidate(
        &self,
        candidate_profile_id: &str,
    ) -> Result<Vec<CandidateResume>> {
        let conn = self.try_read_conn()?;
        let sql = format!(
            "SELECT {CANDIDATE_RESUME_COLS} FROM candidate_resumes WHERE candidate_profile_id = ?1 AND deleted_at IS NULL ORDER BY uploaded_at DESC, id DESC"
        );
        let mut stmt = conn.prepare(&sql)?;

        let rows = stmt.query_map(params![candidate_profile_id], map_candidate_resume_row)?;
        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn get_latest_resume_for_candidate(
        &self,
        candidate_profile_id: &str,
    ) -> Result<Option<CandidateResume>> {
        let conn = self.try_read_conn()?;
        let sql = format!(
            "SELECT {CANDIDATE_RESUME_COLS} FROM candidate_resumes WHERE candidate_profile_id = ?1 AND deleted_at IS NULL ORDER BY uploaded_at DESC, id DESC LIMIT 1"
        );
        let mut stmt = conn.prepare(&sql)?;

        let resume = stmt
            .query_row(params![candidate_profile_id], map_candidate_resume_row)
            .optional()?;
        Ok(resume)
    }

    pub fn get_resume_by_id(&self, resume_id: &str) -> Result<Option<CandidateResume>> {
        let conn = self.try_read_conn()?;
        let sql = format!("SELECT {CANDIDATE_RESUME_COLS} FROM candidate_resumes WHERE id = ?1 AND deleted_at IS NULL");
        let mut stmt = conn.prepare(&sql)?;

        let resume = stmt
            .query_row(params![resume_id], map_candidate_resume_row)
            .optional()?;
        Ok(resume)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_delete_candidate_resume_error_propagation() -> Result<()> {
        let db = Database::open_in_memory()?;

        let not_found_err = db
            .delete_candidate_resume("nonexistent-resume-id")
            .expect_err("missing resume should return not found");
        assert!(
            not_found_err.to_string().contains("not found"),
            "unexpected error: {not_found_err}"
        );

        db.write_conn()
            .execute_batch("DROP TABLE candidate_resumes;")?;
        let db_err = db
            .delete_candidate_resume("any-id")
            .expect_err("SQLite error should propagate");
        assert!(
            !db_err.to_string().contains("not found"),
            "real SQLite error was masked as not found: {db_err}"
        );
        assert!(
            db_err.to_string().contains("no such table"),
            "unexpected SQLite error: {db_err}"
        );

        Ok(())
    }
}
