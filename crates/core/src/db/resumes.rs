use anyhow::{Context, Result};
use rusqlite::{params, OptionalExtension};

use super::{new_uuid_v7, now_sync_timestamp, sync, Database};
use crate::models::{CandidateProfile, CandidateResume, NewCandidateProfile};

impl Database {
    /// Update extracted raw_text and parse_method for a stored resume and sync FTS5.
    pub fn update_resume_raw_text(
        &self,
        resume_id: &str,
        raw_text: &str,
        parse_method: &str,
    ) -> Result<()> {
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let candidate_profile_id: String = tx.query_row(
            "SELECT candidate_profile_id FROM candidate_resumes WHERE id = ?1 AND deleted_at IS NULL",
            params![resume_id],
            |row| row.get(0),
        )?;
        let now = now_sync_timestamp();
        tx.execute(
            "UPDATE candidate_resumes SET raw_text = ?1, parse_method = ?2, updated_at = ?3, sync_seq = 0 WHERE id = ?4 AND deleted_at IS NULL",
            params![raw_text, parse_method, now, resume_id],
        )?;
        sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::CandidateResumes,
            resume_id,
        )?;
        Self::sync_candidate_fts_conn(&tx, &candidate_profile_id)?;
        tx.commit()?;
        Ok(())
    }

    /// Update stored file metadata, extracted raw_text, and parse_method for a resume and sync FTS5.
    pub fn update_resume_file_and_text(
        &self,
        resume_id: &str,
        file_name: &str,
        file_path: &str,
        file_size: Option<i64>,
        raw_text: &str,
        parse_method: &str,
    ) -> Result<()> {
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let candidate_profile_id: String = tx.query_row(
            "SELECT candidate_profile_id FROM candidate_resumes WHERE id = ?1 AND deleted_at IS NULL",
            params![resume_id],
            |row| row.get(0),
        )?;
        let now = now_sync_timestamp();
        tx.execute(
            "UPDATE candidate_resumes SET file_name = ?1, file_path = ?2, file_size = ?3, raw_text = ?4, parse_method = ?5, updated_at = ?6, sync_seq = 0 WHERE id = ?7 AND deleted_at IS NULL",
            params![file_name, file_path, file_size, raw_text, parse_method, now, resume_id],
        )?;
        sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::CandidateResumes,
            resume_id,
        )?;
        Self::sync_candidate_fts_conn(&tx, &candidate_profile_id)?;
        tx.commit()?;
        Ok(())
    }

    /// Update parse_method for a stored resume on an existing transaction/connection.
    pub(crate) fn update_resume_parse_method_conn(
        tx: &rusqlite::Connection,
        resume_id: &str,
        parse_method: &str,
    ) -> Result<()> {
        let now = now_sync_timestamp();
        let affected = tx.execute(
            "UPDATE candidate_resumes SET parse_method = ?1, updated_at = ?2, sync_seq = 0 WHERE id = ?3 AND deleted_at IS NULL",
            params![parse_method, now, resume_id],
        )?;
        if affected == 0 {
            anyhow::bail!("Resume {resume_id} not found");
        }
        sync::clear_sync_conflict_for_row(
            tx,
            crate::models::SyncTable::CandidateResumes,
            resume_id,
        )?;
        Ok(())
    }

    /// Update parse_method for a stored resume.
    pub fn update_resume_parse_method(&self, resume_id: &str, parse_method: &str) -> Result<()> {
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        Self::update_resume_parse_method_conn(&tx, resume_id, parse_method)?;
        tx.commit()?;
        Ok(())
    }

    /// Atomically create a candidate profile, attach a resume (with optional `parse_method`),
    /// sync tags & FTS5 once, and optionally submit the candidate to a job.
    ///
    /// Returns `(profile, resume, submitted_to_job)`.
    #[allow(clippy::too_many_arguments)]
    pub fn create_candidate_with_resume_tx(
        &self,
        profile: &NewCandidateProfile,
        file_name: &str,
        file_path: &str,
        file_size: Option<i64>,
        raw_text: Option<&str>,
        parse_method: Option<&str>,
        job_id: Option<&str>,
    ) -> Result<(CandidateProfile, CandidateResume, bool)> {
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;

        let source = profile
            .source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("direct")
            .to_string();
        let existing_source: Option<String> = tx
            .query_row(
                "SELECT id FROM candidate_sources WHERE key = ?1 AND deleted_at IS NULL",
                params![&source],
                |row| row.get(0),
            )
            .optional()?;
        let source_id: String = if let Some(id) = existing_source {
            id
        } else {
            let id = new_uuid_v7();
            let now = now_sync_timestamp();
            tx.execute(
                "INSERT INTO candidate_sources (id, key, label, is_default, created_at, updated_at) VALUES (?1, ?2, ?3, 0, ?4, ?4)",
                params![&id, &source, &source, &now],
            )?;
            id
        };
        let normalized_email = profile
            .email
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .map(str::to_lowercase);

        let candidate_id = new_uuid_v7();
        tx.execute(
            r#"
            INSERT INTO candidate_profiles (id, first_name, last_name, email, phone, linkedin_url, current_company, current_title, location, highest_education, educations_json, total_experience_years, experiences_json, additional_links_json, certifications_json, languages_json, source, source_id, tags, notes)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
            "#,
            params![
                &candidate_id,
                profile.first_name,
                profile.last_name,
                normalized_email,
                profile.phone,
                profile.linkedin_url,
                profile.current_company,
                profile.current_title,
                profile.location,
                profile.highest_education,
                profile.educations_json,
                profile.total_experience_years,
                profile.experiences_json,
                profile.additional_links_json,
                profile.certifications_json,
                profile.languages_json,
                source,
                source_id,
                profile.tags,
                profile.notes,
            ],
        )?;

        let method = parse_method
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .unwrap_or("digital");
        let resume_id = new_uuid_v7();
        tx.execute(
            r#"
            INSERT INTO candidate_resumes (id, candidate_profile_id, file_name, file_path, file_size, raw_text, parse_method)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
            params![&resume_id, &candidate_id, file_name, file_path, file_size, raw_text, method],
        )?;

        Self::sync_candidate_tags_from_profile_conn(&tx, &candidate_id)?;
        Self::sync_candidate_fts_conn(&tx, &candidate_id)?;

        let mut submitted = false;
        if let Some(jid) = job_id {
            let job_exists: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM jobs WHERE id = ?1 AND deleted_at IS NULL",
                    params![jid],
                    |row| row.get(0),
                )
                .optional()?;
            if job_exists.is_none() {
                anyhow::bail!("Job {jid} not found");
            }
            let stage_id: Option<String> = tx
                .query_row(
                    "SELECT id FROM pipeline_stages WHERE job_id = ?1 AND deleted_at IS NULL ORDER BY position ASC LIMIT 1",
                    params![jid],
                    |row| row.get(0),
                )
                .optional()?;
            let app_id = new_uuid_v7();
            let inserted = tx.execute(
                r#"
                INSERT OR IGNORE INTO job_applications (id, job_id, candidate_profile_id, current_stage_id, stage_position, rating, status)
                VALUES (?1, ?2, ?3, ?4, 0, 4, 'active')
                "#,
                params![&app_id, jid, &candidate_id, stage_id],
            )?;
            submitted = inserted > 0;
        }

        let created_profile = Self::get_candidate_profile_conn(&tx, &candidate_id)?
            .context("Newly created candidate profile not found")?;
        let created_resume = tx.query_row(
            "SELECT id, candidate_profile_id, file_name, file_path, file_size, raw_text, parse_method, uploaded_at
             FROM candidate_resumes WHERE id = ?1",
            params![&resume_id],
            |row| {
                Ok(CandidateResume {
                    id: row.get(0)?,
                    candidate_profile_id: row.get(1)?,
                    file_name: row.get(2)?,
                    file_path: row.get(3)?,
                    file_size: row.get(4)?,
                    raw_text: row.get(5)?,
                    parse_method: row.get(6)?,
                    uploaded_at: row.get(7)?,
                })
            },
        )?;

        tx.commit()?;
        Ok((created_profile, created_resume, submitted))
    }
}
