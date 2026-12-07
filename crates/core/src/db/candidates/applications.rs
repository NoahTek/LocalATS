use anyhow::{Context, Result};
use rusqlite::{params, OptionalExtension};

use crate::db::Database;
use crate::models::{
    CandidateBoardCard, CandidateNote, JobApplication, NewJobApplication, SubmissionDetail,
};

impl Database {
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
}
