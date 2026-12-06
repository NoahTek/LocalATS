use anyhow::{Context, Result};
use rusqlite::{params, OptionalExtension};

use crate::models::{
    CandidateBoardCard, CandidateNote, CandidatePoolEntry, CandidateProfile, CandidateResume,
    JobApplication, NewCandidateProfile, NewJobApplication, SubmissionDetail,
    UpdateCandidateProfile,
};
use crate::services::resume::normalize_for_search;

use super::Database;

#[derive(Debug, Clone, PartialEq, Eq)]
enum FtsToken {
    Term(String),
    And,
    Or,
    Not,
    LParen,
    RParen,
}

impl Database {
    // ─────────────────────────────────────────────────────────────
    // Candidate Profile & Talent Pool Methods
    // ─────────────────────────────────────────────────────────────

    pub fn create_candidate_profile(&self, p: &NewCandidateProfile) -> Result<CandidateProfile> {
        let conn = self.write_conn();
        let source = p.source.clone().unwrap_or_else(|| "direct".to_string());

        let normalized_email = p
            .email
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty())
            .map(|e| e.to_lowercase());

        conn.execute(
            r#"
            INSERT INTO candidate_profiles (first_name, last_name, email, phone, linkedin_url, current_company, current_title, source, tags, notes)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            "#,
            params![
                p.first_name,
                p.last_name,
                normalized_email,
                p.phone,
                p.linkedin_url,
                p.current_company,
                p.current_title,
                source,
                p.tags,
                p.notes,
            ],
        )?;

        let id = conn.last_insert_rowid();
        Self::sync_candidate_tags_from_profile_conn(&conn, id)?;
        Self::sync_candidate_fts_conn(&conn, id)?;
        drop(conn);
        self.get_candidate_profile(id)?
            .context("Newly created candidate profile not found")
    }

    pub fn update_candidate_profile(
        &self,
        id: i64,
        patch: &UpdateCandidateProfile,
    ) -> Result<CandidateProfile> {
        let conn = self.write_conn();
        let source = patch
            .source
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("direct")
            .to_string();

        let affected = conn.execute(
            r#"
            UPDATE candidate_profiles
            SET first_name = ?1,
                last_name = ?2,
                email = ?3,
                phone = ?4,
                linkedin_url = ?5,
                current_company = ?6,
                current_title = ?7,
                source = ?8,
                tags = ?9,
                notes = ?10,
                updated_at = CURRENT_TIMESTAMP
            WHERE id = ?11
            "#,
            params![
                patch.first_name.trim(),
                patch.last_name.trim(),
                patch.email,
                patch.phone,
                patch.linkedin_url,
                patch.current_company,
                patch.current_title,
                source,
                patch.tags,
                patch.notes,
                id,
            ],
        )?;

        if affected == 0 {
            anyhow::bail!("Candidate profile {} not found", id);
        }

        Self::sync_candidate_tags_from_profile_conn(&conn, id)?;
        Self::sync_candidate_fts_conn(&conn, id)?;
        drop(conn);
        self.get_candidate_profile(id)?
            .context("Updated candidate profile not found")
    }

    pub fn delete_candidate_profile(&self, id: i64) -> Result<Vec<String>> {
        let conn = self.write_conn();
        let mut stmt = conn.prepare(
            "SELECT file_path FROM candidate_resumes WHERE candidate_profile_id = ?1",
        )?;
        let resume_paths = stmt
            .query_map(params![id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);

        let affected = conn.execute("DELETE FROM candidate_profiles WHERE id = ?1", params![id])?;
        if affected == 0 {
            anyhow::bail!("Candidate profile {} not found", id);
        }

        Ok(resume_paths)
    }

    pub fn delete_job_application(&self, id: i64) -> Result<()> {
        let conn = self.write_conn();
        let submission_label: Option<String> = conn
            .query_row(
                r#"
                SELECT j.title || ' — ' || c.name
                FROM job_applications ja
                JOIN jobs j ON j.id = ja.job_id
                JOIN clients c ON c.id = j.client_id
                WHERE ja.id = ?1
                "#,
                params![id],
                |row| row.get(0),
            )
            .ok();

        if let Some(label) = submission_label {
            let prefix = format!("[Deleted submission: {}]\n", label);
            conn.execute(
                "UPDATE candidate_notes SET content = ?1 || content WHERE job_application_id = ?2",
                params![prefix, id],
            )?;
        }

        let affected = conn.execute("DELETE FROM job_applications WHERE id = ?1", params![id])?;
        if affected == 0 {
            anyhow::bail!("Job application {} not found", id);
        }
        Ok(())
    }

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

    pub fn get_candidate_profile(&self, id: i64) -> Result<Option<CandidateProfile>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, first_name, last_name, email, phone, linkedin_url, current_company, current_title,
                   source, tags, notes, created_at, updated_at
            FROM candidate_profiles WHERE id = ?1
            "#,
        )?;

        let profile = stmt.query_row(params![id], |row| {
            Ok(CandidateProfile {
                id: row.get(0)?,
                first_name: row.get(1)?,
                last_name: row.get(2)?,
                email: row.get(3)?,
                phone: row.get(4)?,
                linkedin_url: row.get(5)?,
                current_company: row.get(6)?,
                current_title: row.get(7)?,
                source: row.get(8)?,
                tags: row.get(9)?,
                notes: row.get(10)?,
                created_at: row.get(11)?,
                updated_at: row.get(12)?,
            })
        }).optional()?;

        Ok(profile)
    }

    pub fn get_candidate_by_email(&self, email: &str) -> Result<Option<CandidateProfile>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, first_name, last_name, email, phone, linkedin_url, current_company, current_title,
                   source, tags, notes, created_at, updated_at
            FROM candidate_profiles WHERE lower(email) = lower(?1)
            "#,
        )?;

        let profile = stmt.query_row(params![email], |row| {
            Ok(CandidateProfile {
                id: row.get(0)?,
                first_name: row.get(1)?,
                last_name: row.get(2)?,
                email: row.get(3)?,
                phone: row.get(4)?,
                linkedin_url: row.get(5)?,
                current_company: row.get(6)?,
                current_title: row.get(7)?,
                source: row.get(8)?,
                tags: row.get(9)?,
                notes: row.get(10)?,
                created_at: row.get(11)?,
                updated_at: row.get(12)?,
            })
        }).optional()?;

        Ok(profile)
    }

    pub fn list_candidate_profiles(&self, source_filter: Option<&str>) -> Result<Vec<CandidateProfile>> {
        let conn = self.read_conn();
        let mut profiles = Vec::new();

        if let Some(src) = source_filter {
            let mut stmt = conn.prepare(
                r#"
                SELECT id, first_name, last_name, email, phone, linkedin_url, current_company, current_title,
                       source, tags, notes, created_at, updated_at
                FROM candidate_profiles
                WHERE source = ?1
                ORDER BY created_at DESC
                "#,
            )?;
            let rows = stmt.query_map(params![src], |row| {
                Ok(CandidateProfile {
                    id: row.get(0)?,
                    first_name: row.get(1)?,
                    last_name: row.get(2)?,
                    email: row.get(3)?,
                    phone: row.get(4)?,
                    linkedin_url: row.get(5)?,
                    current_company: row.get(6)?,
                    current_title: row.get(7)?,
                    source: row.get(8)?,
                    tags: row.get(9)?,
                    notes: row.get(10)?,
                    created_at: row.get(11)?,
                    updated_at: row.get(12)?,
                })
            })?;
            for p in rows {
                profiles.push(p?);
            }
        } else {
            let mut stmt = conn.prepare(
                r#"
                SELECT id, first_name, last_name, email, phone, linkedin_url, current_company, current_title,
                       source, tags, notes, created_at, updated_at
                FROM candidate_profiles
                ORDER BY created_at DESC
                "#,
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(CandidateProfile {
                    id: row.get(0)?,
                    first_name: row.get(1)?,
                    last_name: row.get(2)?,
                    email: row.get(3)?,
                    phone: row.get(4)?,
                    linkedin_url: row.get(5)?,
                    current_company: row.get(6)?,
                    current_title: row.get(7)?,
                    source: row.get(8)?,
                    tags: row.get(9)?,
                    notes: row.get(10)?,
                    created_at: row.get(11)?,
                    updated_at: row.get(12)?,
                })
            })?;
            for p in rows {
                profiles.push(p?);
            }
        }

        Ok(profiles)
    }

    /// List all client job submissions for a specific candidate in the Talent Pool
    pub fn list_submissions_for_candidate(&self, candidate_profile_id: i64) -> Result<Vec<SubmissionDetail>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT a.id, a.job_id, j.title, j.client_id, c.name,
                   a.current_stage_id, s.name, s.stage_type,
                   a.status, a.rating, a.applied_at
            FROM job_applications a
            JOIN jobs j ON a.job_id = j.id
            JOIN clients c ON j.client_id = c.id
            LEFT JOIN pipeline_stages s ON a.current_stage_id = s.id
            WHERE a.candidate_profile_id = ?1
            ORDER BY a.applied_at DESC
            "#,
        )?;

        let list = stmt.query_map(params![candidate_profile_id], |row| {
            Ok(SubmissionDetail {
                application_id: row.get(0)?,
                job_id: row.get(1)?,
                job_title: row.get(2)?,
                client_id: row.get(3)?,
                client_name: row.get(4)?,
                stage_id: row.get(5)?,
                stage_name: row.get(6)?,
                stage_type: row.get(7)?,
                status: row.get(8)?,
                rating: row.get(9)?,
                applied_at: row.get(10)?,
            })
        })?.collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(list)
    }

    // ─────────────────────────────────────────────────────────────
    // Job Application / Pipeline Board Methods
    // ─────────────────────────────────────────────────────────────

    pub fn submit_candidate_to_job(&self, app: &NewJobApplication) -> Result<JobApplication> {
        let conn = self.write_conn();

        // If current_stage_id is not provided, default to the job's initial stage (position 0)
        let stage_id: Option<i64> = match app.current_stage_id {
            Some(id) => Some(id),
            None => {
                conn.query_row(
                    "SELECT id FROM pipeline_stages WHERE job_id = ?1 ORDER BY position ASC LIMIT 1",
                    params![app.job_id],
                    |row| row.get(0),
                ).optional()?
            }
        };

        let status = app.status.clone().unwrap_or_else(|| "active".to_string());
        let stage_position = app.stage_position.unwrap_or(0);

        conn.execute(
            r#"
            INSERT INTO job_applications (job_id, candidate_profile_id, current_stage_id, stage_position, rating, status)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            "#,
            params![
                app.job_id,
                app.candidate_profile_id,
                stage_id,
                stage_position,
                app.rating,
                status,
            ],
        )?;

        let id = conn.last_insert_rowid();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, job_id, candidate_profile_id, current_stage_id, stage_position, rating, status, applied_at, updated_at
            FROM job_applications WHERE id = ?1
            "#,
        )?;

        let application = stmt.query_row(params![id], |row| {
            Ok(JobApplication {
                id: row.get(0)?,
                job_id: row.get(1)?,
                candidate_profile_id: row.get(2)?,
                current_stage_id: row.get(3)?,
                stage_position: row.get(4)?,
                rating: row.get(5)?,
                status: row.get(6)?,
                applied_at: row.get(7)?,
                updated_at: row.get(8)?,
            })
        })?;

        Ok(application)
    }

    pub fn move_candidate_stage(&self, application_id: i64, target_stage_id: i64, new_position: i32) -> Result<()> {
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;

        let (job_id, old_stage_id): (i64, Option<i64>) = tx
            .query_row(
                "SELECT job_id, current_stage_id FROM job_applications WHERE id = ?1",
                params![application_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .with_context(|| format!("Job application {} not found", application_id))?;

        let target_stage_type: String = tx
            .query_row(
                "SELECT stage_type FROM pipeline_stages WHERE id = ?1",
                params![target_stage_id],
                |row| row.get(0),
            )
            .with_context(|| format!("Pipeline stage {} not found", target_stage_id))?;

        let synced_status = match target_stage_type.as_str() {
            "hired" => "hired",
            "rejected" => "rejected",
            _ => "active",
        };

        let mut target_ids: Vec<i64> = {
            let mut stmt = tx.prepare(
                r#"
                SELECT id FROM job_applications
                WHERE job_id = ?1
                  AND current_stage_id = ?2
                  AND status = 'active'
                  AND id != ?3
                ORDER BY stage_position ASC, updated_at DESC
                "#,
            )?;
            let rows = stmt.query_map(params![job_id, target_stage_id, application_id], |r| {
                r.get::<_, i64>(0)
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };

        let insert_idx = (new_position.max(0) as usize).min(target_ids.len());
        target_ids.insert(insert_idx, application_id);

        let stage_changed = old_stage_id != Some(target_stage_id);

        for (idx, id) in target_ids.iter().enumerate() {
            if *id == application_id && stage_changed {
                tx.execute(
                    r#"
                    UPDATE job_applications
                    SET current_stage_id = ?1,
                        stage_position = ?2,
                        status = ?3,
                        updated_at = CURRENT_TIMESTAMP
                    WHERE id = ?4
                    "#,
                    params![target_stage_id, idx as i32, synced_status, id],
                )?;
            } else {
                tx.execute(
                    r#"
                    UPDATE job_applications
                    SET current_stage_id = ?1,
                        stage_position = ?2
                    WHERE id = ?3
                    "#,
                    params![target_stage_id, idx as i32, id],
                )?;
            }
        }

        if let Some(prev_stage_id) = old_stage_id.filter(|&sid| sid != target_stage_id) {
            let old_ids: Vec<i64> = {
                let mut stmt = tx.prepare(
                    r#"
                    SELECT id FROM job_applications
                    WHERE job_id = ?1
                      AND current_stage_id = ?2
                      AND status = 'active'
                    ORDER BY stage_position ASC, updated_at DESC
                    "#,
                )?;
                let rows = stmt.query_map(params![job_id, prev_stage_id], |r| r.get::<_, i64>(0))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };

            for (idx, id) in old_ids.iter().enumerate() {
                tx.execute(
                    "UPDATE job_applications SET stage_position = ?1 WHERE id = ?2",
                    params![idx as i32, id],
                )?;
            }
        }

        tx.commit()?;
        Ok(())
    }

    pub fn update_application_rating(&self, application_id: i64, rating: Option<i32>) -> Result<()> {
        if let Some(r) = rating {
            if !(1..=5).contains(&r) {
                anyhow::bail!("Rating must be between 1 and 5");
            }
        }
        let conn = self.write_conn();
        let affected = conn.execute(
            r#"
            UPDATE job_applications
            SET rating = ?1,
                updated_at = CURRENT_TIMESTAMP
            WHERE id = ?2
            "#,
            params![rating, application_id],
        )?;
        if affected == 0 {
            anyhow::bail!("Job application {} not found", application_id);
        }
        Ok(())
    }

    pub fn update_application_status(&self, application_id: i64, status: &str) -> Result<()> {
        match status {
            "active" | "hired" | "rejected" | "withdrawn" => {}
            _ => anyhow::bail!("Invalid application status: {}", status),
        }
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;

        let (job_id, current_stage_id): (i64, Option<i64>) = tx
            .query_row(
                "SELECT job_id, current_stage_id FROM job_applications WHERE id = ?1",
                params![application_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .with_context(|| format!("Job application {} not found", application_id))?;

        let new_stage_id: Option<i64> = match status {
            "hired" | "rejected" => tx
                .query_row(
                    "SELECT id FROM pipeline_stages WHERE job_id = ?1 AND stage_type = ?2 ORDER BY position ASC LIMIT 1",
                    params![job_id, status],
                    |row| row.get(0),
                )
                .ok(),
            "active" => {
                let is_terminal = current_stage_id
                    .and_then(|sid| {
                        tx.query_row(
                            "SELECT stage_type FROM pipeline_stages WHERE id = ?1",
                            params![sid],
                            |row| row.get::<_, String>(0),
                        )
                        .ok()
                    })
                    .is_some_and(|st| st == "hired" || st == "rejected");
                if is_terminal {
                    tx.query_row(
                        "SELECT id FROM pipeline_stages WHERE job_id = ?1 AND stage_type NOT IN ('hired', 'rejected') ORDER BY position ASC LIMIT 1",
                        params![job_id],
                        |row| row.get(0),
                    )
                    .ok()
                } else {
                    None
                }
            }
            _ => None,
        };

        if let Some(stage_id) = new_stage_id {
            tx.execute(
                r#"
                UPDATE job_applications
                SET status = ?1,
                    current_stage_id = ?2,
                    updated_at = CURRENT_TIMESTAMP
                WHERE id = ?3
                "#,
                params![status, stage_id, application_id],
            )?;
        } else {
            tx.execute(
                r#"
                UPDATE job_applications
                SET status = ?1,
                    updated_at = CURRENT_TIMESTAMP
                WHERE id = ?2
                "#,
                params![status, application_id],
            )?;
        }

        tx.commit()?;
        Ok(())
    }

    pub fn list_board_cards_for_job(&self, job_id: i64) -> Result<Vec<CandidateBoardCard>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT a.id, a.candidate_profile_id,
                   p.first_name || ' ' || p.last_name AS full_name,
                   p.email, p.phone, p.current_company, p.current_title, p.tags,
                   a.rating, a.current_stage_id, a.stage_position, a.applied_at,
                   CAST((julianday('now') - julianday(a.updated_at)) AS INTEGER) AS days_in_stage
            FROM job_applications a
            JOIN candidate_profiles p ON a.candidate_profile_id = p.id
            WHERE a.job_id = ?1 AND a.status != 'withdrawn' AND a.current_stage_id IS NOT NULL
            ORDER BY a.stage_position ASC, a.updated_at DESC
            "#,
        )?;

        let mut cards = stmt.query_map(params![job_id], |row| {
            Ok(CandidateBoardCard {
                application_id: row.get(0)?,
                candidate_profile_id: row.get(1)?,
                full_name: row.get(2)?,
                email: row.get(3)?,
                phone: row.get(4)?,
                current_company: row.get(5)?,
                current_title: row.get(6)?,
                tags: row.get(7)?,
                rating: row.get(8)?,
                stage_id: row.get(9)?,
                stage_position: row.get(10)?,
                applied_at: row.get(11)?,
                days_in_stage: row.get(12)?,
                notes: Vec::new(),
            })
        })?.collect::<rusqlite::Result<Vec<_>>>()?;

        if !cards.is_empty() {
            let mut note_stmt = conn.prepare(
                r#"
                SELECT n.id, n.candidate_profile_id, n.job_application_id, n.content, n.pinned, n.created_at
                FROM candidate_notes n
                WHERE n.candidate_profile_id IN (
                    SELECT a.candidate_profile_id
                    FROM job_applications a
                    WHERE a.job_id = ?1 AND a.status != 'withdrawn' AND a.current_stage_id IS NOT NULL
                )
                AND (
                    n.pinned = 1
                    OR n.job_application_id IN (
                        SELECT a.id
                        FROM job_applications a
                        WHERE a.job_id = ?1 AND a.status != 'withdrawn' AND a.current_stage_id IS NOT NULL
                    )
                )
                ORDER BY n.pinned DESC, n.created_at DESC
                "#,
            )?;
            let all_notes = note_stmt
                .query_map(params![job_id], |row| {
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

            for card in &mut cards {
                card.notes = all_notes
                    .iter()
                    .filter(|n| {
                        n.candidate_profile_id == card.candidate_profile_id
                            && (n.pinned || n.job_application_id == Some(card.application_id))
                    })
                    .cloned()
                    .collect();
            }
        }

        Ok(cards)
    }

    // ─────────────────────────────────────────────────────────────
    // Resumes & Notes Methods
    // ─────────────────────────────────────────────────────────────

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

        let resume = stmt.query_row(params![id], |row| {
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
        })?;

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

        let rows = stmt.query_map(params![candidate_profile_id], |row| {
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
        })?;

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
            .query_row(params![candidate_profile_id], |row| {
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
            })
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
            .query_row(params![resume_id], |row| {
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
            })
            .optional()?;

        Ok(resume)
    }

    // ─────────────────────────────────────────────────────────────
    // Full-Text Search (FTS5)
    // ─────────────────────────────────────────────────────────────

    pub fn build_fts_query(raw: &str) -> Option<String> {
        let mut tokens = Vec::new();
        let mut rest = raw.trim();
        let mut can_start_negation = true;

        while !rest.is_empty() {
            let trimmed = rest.trim_start();
            if trimmed.len() != rest.len() {
                can_start_negation = true;
            }
            rest = trimmed;
            if rest.is_empty() {
                break;
            }

            if let Some(after) = rest.strip_prefix('(') {
                tokens.push(FtsToken::LParen);
                rest = after;
                can_start_negation = true;
                continue;
            }

            if let Some(after) = rest.strip_prefix(')') {
                tokens.push(FtsToken::RParen);
                rest = after;
                can_start_negation = false;
                continue;
            }

            if let Some(after_open) = rest.strip_prefix('"') {
                if let Some(close_idx) = after_open.find('"') {
                    let phrase_raw = &after_open[..close_idx];
                    let norm = normalize_for_search(phrase_raw)
                        .chars()
                        .map(|c| {
                            if c.is_alphanumeric() || c == ' ' || c == '_' {
                                c
                            } else {
                                ' '
                            }
                        })
                        .collect::<String>()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !norm.is_empty() {
                        tokens.push(FtsToken::Term(format!("\"{norm}\"")));
                    }
                    rest = &after_open[close_idx + 1..];
                    can_start_negation = false;
                    continue;
                }
                // Unclosed quote: treat the remainder as unquoted tokens so the loop always advances
                rest = after_open;
                can_start_negation = true;
                continue;
            }

            if let Some(after_dash) = rest.strip_prefix('-') {
                if can_start_negation
                    && !after_dash.is_empty()
                    && !after_dash.starts_with(char::is_whitespace)
                {
                    tokens.push(FtsToken::Not);
                }
                rest = after_dash;
                can_start_negation = true;
                continue;
            }

            let end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '"' | '-'))
                .unwrap_or(rest.len());
            let word = &rest[..end];
            rest = &rest[end..];
            can_start_negation = false;

            match word {
                "AND" => tokens.push(FtsToken::And),
                "OR" => tokens.push(FtsToken::Or),
                "NOT" => tokens.push(FtsToken::Not),
                _ => {
                    let norm = normalize_for_search(word)
                        .chars()
                        .map(|c| {
                            if c.is_alphanumeric() || c == ' ' || c == '_' {
                                c
                            } else {
                                ' '
                            }
                        })
                        .collect::<String>();
                    for tok in norm.split_whitespace() {
                        tokens.push(FtsToken::Term(format!("{tok}*")));
                    }
                }
            }
        }

        // Balance parentheses: drop unmatched ')' and close unclosed '(' at the end.
        let mut balanced = Vec::with_capacity(tokens.len());
        let mut open_parens = 0usize;
        for tok in tokens {
            match tok {
                FtsToken::LParen => {
                    open_parens += 1;
                    balanced.push(tok);
                }
                FtsToken::RParen => {
                    if open_parens > 0 {
                        open_parens -= 1;
                        balanced.push(tok);
                    }
                }
                _ => balanced.push(tok),
            }
        }
        for _ in 0..open_parens {
            balanced.push(FtsToken::RParen);
        }

        // Repair operator placement and remove empty parens until stable.
        let mut current = balanced;
        loop {
            let prev_len = current.len();

            // Collapse `AND NOT` -> `NOT` since FTS5 `NOT` is binary and rejects `AND NOT`.
            let mut collapsed = Vec::with_capacity(current.len());
            let mut i = 0;
            while i < current.len() {
                if i + 1 < current.len()
                    && current[i] == FtsToken::And
                    && current[i + 1] == FtsToken::Not
                {
                    collapsed.push(FtsToken::Not);
                    i += 2;
                } else {
                    collapsed.push(current[i].clone());
                    i += 1;
                }
            }

            let mut out = Vec::with_capacity(collapsed.len());
            for tok in collapsed {
                match tok {
                    FtsToken::LParen => out.push(FtsToken::LParen),
                    FtsToken::RParen => {
                        while matches!(
                            out.last(),
                            Some(FtsToken::And | FtsToken::Or | FtsToken::Not)
                        ) {
                            out.pop();
                        }
                        if out.last() == Some(&FtsToken::LParen) {
                            out.pop();
                        } else {
                            out.push(FtsToken::RParen);
                        }
                    }
                    FtsToken::And | FtsToken::Or | FtsToken::Not => {
                        if out.is_empty()
                            || matches!(
                                out.last(),
                                Some(
                                    FtsToken::LParen
                                        | FtsToken::And
                                        | FtsToken::Or
                                        | FtsToken::Not
                                )
                            )
                        {
                            continue;
                        }
                        out.push(tok);
                    }
                    FtsToken::Term(_) => out.push(tok),
                }
            }

            while matches!(
                out.last(),
                Some(FtsToken::And | FtsToken::Or | FtsToken::Not)
            ) {
                out.pop();
            }

            current = out;
            if current.len() == prev_len {
                break;
            }
        }

        if current.is_empty() {
            return None;
        }

        // FTS5 requires explicit `AND` around parenthesized groups (`A (B)` or `(A) B` is a syntax error).
        let mut with_explicit_and = Vec::with_capacity(current.len());
        for tok in current {
            let needs_and = matches!(
                (with_explicit_and.last(), &tok),
                (Some(FtsToken::Term(_)), FtsToken::LParen)
                    | (Some(FtsToken::RParen), FtsToken::Term(_))
                    | (Some(FtsToken::RParen), FtsToken::LParen)
            );
            if needs_and {
                with_explicit_and.push(FtsToken::And);
            }
            with_explicit_and.push(tok);
        }

        let mut formatted = String::new();
        for (i, tok) in with_explicit_and.iter().enumerate() {
            let s = match tok {
                FtsToken::Term(t) => t.as_str(),
                FtsToken::And => "AND",
                FtsToken::Or => "OR",
                FtsToken::Not => "NOT",
                FtsToken::LParen => "(",
                FtsToken::RParen => ")",
            };
            if i > 0
                && !matches!(with_explicit_and[i - 1], FtsToken::LParen)
                && !matches!(tok, FtsToken::RParen)
            {
                formatted.push(' ');
            }
            formatted.push_str(s);
        }

        Some(formatted)
    }

    pub fn search_candidates_fts(&self, query: &str, limit: usize) -> Result<Vec<CandidateProfile>> {
        let Some(fts_query) = Self::build_fts_query(query) else {
            return self.list_candidate_profiles(None);
        };

        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT p.id, p.first_name, p.last_name, p.email, p.phone, p.linkedin_url,
                   p.current_company, p.current_title, p.source, p.tags, p.notes,
                   p.created_at, p.updated_at
            FROM candidate_search_fts f
            JOIN candidate_profiles p ON f.candidate_profile_id = p.id
            WHERE candidate_search_fts MATCH ?1
            ORDER BY rank
            LIMIT ?2
            "#,
        )?;

        let profiles = stmt.query_map(params![fts_query, limit as i64], |row| {
            Ok(CandidateProfile {
                id: row.get(0)?,
                first_name: row.get(1)?,
                last_name: row.get(2)?,
                email: row.get(3)?,
                phone: row.get(4)?,
                linkedin_url: row.get(5)?,
                current_company: row.get(6)?,
                current_title: row.get(7)?,
                source: row.get(8)?,
                tags: row.get(9)?,
                notes: row.get(10)?,
                created_at: row.get(11)?,
                updated_at: row.get(12)?,
            })
        })?.collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(profiles)
    }

    /// Query the Talent Pool with optional FTS5 search, source filter, CV snippet previews, and submission counts.
    pub fn query_talent_pool(
        &self,
        query: &str,
        source_filter: Option<&str>,
        limit: usize,
    ) -> Result<Vec<CandidatePoolEntry>> {
        let fts_query_opt = Self::build_fts_query(query);
        let conn = self.read_conn();

        let Some(fts_query) = fts_query_opt else {
            let mut entries = Vec::new();
            if let Some(src) = source_filter {
                let mut stmt = conn.prepare(
                    r#"
                    SELECT p.id, p.first_name, p.last_name, p.email, p.phone, p.linkedin_url,
                           p.current_company, p.current_title, p.source, p.tags, p.notes,
                           p.created_at, p.updated_at,
                           (SELECT COUNT(*) FROM job_applications a WHERE a.candidate_profile_id = p.id) AS sub_count
                    FROM candidate_profiles p
                    WHERE p.source = ?1
                    ORDER BY p.created_at DESC
                    LIMIT ?2
                    "#,
                )?;
                let rows = stmt.query_map(params![src, limit as i64], |row| {
                    Ok(CandidatePoolEntry {
                        profile: CandidateProfile {
                            id: row.get(0)?,
                            first_name: row.get(1)?,
                            last_name: row.get(2)?,
                            email: row.get(3)?,
                            phone: row.get(4)?,
                            linkedin_url: row.get(5)?,
                            current_company: row.get(6)?,
                            current_title: row.get(7)?,
                            source: row.get(8)?,
                            tags: row.get(9)?,
                            notes: row.get(10)?,
                            created_at: row.get(11)?,
                            updated_at: row.get(12)?,
                        },
                        cv_snippet: None,
                        submission_count: row.get(13)?,
                    })
                })?;
                for r in rows {
                    entries.push(r?);
                }
            } else {
                let mut stmt = conn.prepare(
                    r#"
                    SELECT p.id, p.first_name, p.last_name, p.email, p.phone, p.linkedin_url,
                           p.current_company, p.current_title, p.source, p.tags, p.notes,
                           p.created_at, p.updated_at,
                           (SELECT COUNT(*) FROM job_applications a WHERE a.candidate_profile_id = p.id) AS sub_count
                    FROM candidate_profiles p
                    ORDER BY p.created_at DESC
                    LIMIT ?1
                    "#,
                )?;
                let rows = stmt.query_map(params![limit as i64], |row| {
                    Ok(CandidatePoolEntry {
                        profile: CandidateProfile {
                            id: row.get(0)?,
                            first_name: row.get(1)?,
                            last_name: row.get(2)?,
                            email: row.get(3)?,
                            phone: row.get(4)?,
                            linkedin_url: row.get(5)?,
                            current_company: row.get(6)?,
                            current_title: row.get(7)?,
                            source: row.get(8)?,
                            tags: row.get(9)?,
                            notes: row.get(10)?,
                            created_at: row.get(11)?,
                            updated_at: row.get(12)?,
                        },
                        cv_snippet: None,
                        submission_count: row.get(13)?,
                    })
                })?;
                for r in rows {
                    entries.push(r?);
                }
            }
            return Ok(entries);
        };

        let mut stmt = conn.prepare(
            r#"
            SELECT p.id, p.first_name, p.last_name, p.email, p.phone, p.linkedin_url,
                   p.current_company, p.current_title, p.source, p.tags, p.notes,
                   p.created_at, p.updated_at,
                   snippet(candidate_search_fts, 5, '[[', ']]', '...', 16) AS cv_snippet,
                   (SELECT COUNT(*) FROM job_applications a WHERE a.candidate_profile_id = p.id) AS sub_count
            FROM candidate_search_fts f
            JOIN candidate_profiles p ON f.candidate_profile_id = p.id
            WHERE candidate_search_fts MATCH ?1
              AND (?2 IS NULL OR p.source = ?2)
            ORDER BY rank
            LIMIT ?3
            "#,
        )?;

        let entries = stmt
            .query_map(params![fts_query, source_filter, limit as i64], |row| {
                let raw_snip: Option<String> = row.get(13)?;
                let cv_snippet = raw_snip.filter(|s| s.contains("[[") && s.contains("]]"));
                Ok(CandidatePoolEntry {
                    profile: CandidateProfile {
                        id: row.get(0)?,
                        first_name: row.get(1)?,
                        last_name: row.get(2)?,
                        email: row.get(3)?,
                        phone: row.get(4)?,
                        linkedin_url: row.get(5)?,
                        current_company: row.get(6)?,
                        current_title: row.get(7)?,
                        source: row.get(8)?,
                        tags: row.get(9)?,
                        notes: row.get(10)?,
                        created_at: row.get(11)?,
                        updated_at: row.get(12)?,
                    },
                    cv_snippet,
                    submission_count: row.get(14)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_fts_query_boolean_and_edge_cases() {
        assert_eq!(Database::build_fts_query(""), None);
        assert_eq!(Database::build_fts_query("   () AND OR  "), None);
        assert_eq!(
            Database::build_fts_query("rust python"),
            Some("rust* python*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("rust OR python"),
            Some("rust* OR python*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("(rust OR golang) AND (k8s OR kubernetes) NOT intern"),
            Some("(rust* OR golang*) AND (k8s* OR kubernetes*) NOT intern*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("rust AND NOT intern"),
            Some("rust* NOT intern*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("rust -intern -\"junior dev\""),
            Some("rust* NOT intern* NOT \"junior dev\"".to_string())
        );
        assert_eq!(
            Database::build_fts_query("\"C++\" OR .NET"),
            Some("\"cplusplus\" OR dotnet*".to_string())
        );
        // Malformed queries still produce valid FTS5 syntax
        assert_eq!(
            Database::build_fts_query("NOT rust"),
            Some("rust*".to_string())
        );
        assert_eq!(
            Database::build_fts_query("(rust OR"),
            Some("(rust*)".to_string())
        );
        assert_eq!(
            Database::build_fts_query("rust AND OR python"),
            Some("rust* AND python*".to_string())
        );
    }

    #[test]
    fn test_query_talent_pool_boolean_search() -> Result<()> {
        let db = Database::open_in_memory()?;

        db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Alice".into(),
            last_name: "Smith".into(),
            email: Some("alice@example.com".into()),
            phone: None,
            linkedin_url: None,
            current_company: None,
            current_title: Some("Senior Rust Engineer".into()),
            source: None,
            tags: Some("rust, kubernetes".into()),
            notes: None,
        })?;

        db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Bob".into(),
            last_name: "Jones".into(),
            email: Some("bob@example.com".into()),
            phone: None,
            linkedin_url: None,
            current_company: None,
            current_title: Some("Golang Intern".into()),
            source: None,
            tags: Some("golang, kubernetes".into()),
            notes: None,
        })?;

        db.create_candidate_profile(&NewCandidateProfile {
            first_name: "Carol".into(),
            last_name: "Lee".into(),
            email: Some("carol@example.com".into()),
            phone: None,
            linkedin_url: None,
            current_company: None,
            current_title: Some("Staff Python Engineer".into()),
            source: None,
            tags: Some("python".into()),
            notes: None,
        })?;

        // OR + grouping + NOT
        let hits = db.query_talent_pool("(rust OR golang) AND kubernetes NOT intern", None, 20)?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].profile.first_name, "Alice");

        // Shorthand -term + AND NOT
        let hits2 = db.query_talent_pool("(rust OR golang) -intern", None, 20)?;
        assert_eq!(hits2.len(), 1);
        assert_eq!(hits2[0].profile.first_name, "Alice");

        // OR without NOT matches both Alice and Bob
        let hits3 = db.query_talent_pool("rust OR golang", None, 20)?;
        assert_eq!(hits3.len(), 2);

        // Quoted phrase
        let hits4 = db.query_talent_pool("\"Staff Python\"", None, 20)?;
        assert_eq!(hits4.len(), 1);
        assert_eq!(hits4[0].profile.first_name, "Carol");

        // Malformed query should not error
        let hits5 = db.query_talent_pool("(rust OR", None, 20)?;
        assert_eq!(hits5.len(), 1);

        Ok(())
    }
}
