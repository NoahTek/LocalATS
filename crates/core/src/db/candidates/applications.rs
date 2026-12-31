use std::collections::HashMap;

use anyhow::{Context, Result};
use rusqlite::{params, params_from_iter, OptionalExtension};

use crate::db::Database;
use crate::models::{
    CandidateBoardCard, CandidateNote, JobApplication, NewJobApplication, SubmissionDetail,
};

fn validate_rating(rating: Option<i32>) -> Result<()> {
    if let Some(r) = rating {
        if !(1..=5).contains(&r) {
            anyhow::bail!("Rating must be between 1 and 5");
        }
    }
    Ok(())
}

impl Database {
    pub fn delete_job_application(&self, id: &str) -> Result<()> {
        let now = crate::db::now_sync_timestamp();
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let submission_label: Option<String> = tx
            .query_row(
                r#"
                SELECT j.title || ' — ' || c.name
                FROM job_applications ja
                JOIN jobs j ON j.id = ja.job_id AND j.deleted_at IS NULL
                JOIN clients c ON c.id = j.client_id AND c.deleted_at IS NULL
                WHERE ja.id = ?1 AND ja.deleted_at IS NULL
                "#,
                params![id],
                |row| row.get(0),
            )
            .optional()?;

        if let Some(label) = submission_label {
            let prefix = format!("[Deleted submission: {}]\n", label);
            tx.execute(
                "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM candidate_notes WHERE job_application_id = ?2 AND deleted_at IS NULL)",
                params![crate::models::SyncTable::CandidateNotes.as_str(), id],
            )?;
            tx.execute(
                "UPDATE candidate_notes SET content = ?1 || content, updated_at = ?2, sync_seq = 0 WHERE job_application_id = ?3 AND deleted_at IS NULL",
                params![prefix, &now, id],
            )?;
        }

        let affected = tx.execute(
            "UPDATE job_applications SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        if affected == 0 {
            anyhow::bail!("Job application {} not found", id);
        }
        crate::db::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::JobApplications,
            id,
        )?;
        tx.commit()?;
        Ok(())
    }

    /// List all client job submissions for a specific candidate in the Talent Pool
    pub fn list_submissions_for_candidate(
        &self,
        candidate_profile_id: &str,
    ) -> Result<Vec<SubmissionDetail>> {
        let conn = self.try_read_conn()?;
        let mut stmt = conn.prepare(
            r#"
            SELECT a.id, a.job_id, j.title, j.client_id, c.name,
                   a.current_stage_id, s.name, s.stage_type,
                   a.status, a.rating, a.applied_at
            FROM job_applications a
            JOIN jobs j ON a.job_id = j.id
            JOIN clients c ON j.client_id = c.id
            LEFT JOIN pipeline_stages s ON a.current_stage_id = s.id AND s.deleted_at IS NULL
            WHERE a.candidate_profile_id = ?1
              AND a.deleted_at IS NULL
              AND j.deleted_at IS NULL
              AND c.deleted_at IS NULL
            ORDER BY a.applied_at DESC
            "#,
        )?;

        let list = stmt
            .query_map(params![candidate_profile_id], |row| {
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
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(list)
    }

    pub fn submit_candidate_to_job(&self, app: &NewJobApplication) -> Result<JobApplication> {
        validate_rating(app.rating)?;
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;

        let job_exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM jobs WHERE id = ?1 AND deleted_at IS NULL",
                params![app.job_id],
                |row| row.get(0),
            )
            .optional()?;
        if job_exists.is_none() {
            anyhow::bail!("Job {} not found", app.job_id);
        }

        let candidate_exists: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM candidate_profiles WHERE id = ?1 AND deleted_at IS NULL",
                params![app.candidate_profile_id],
                |row| row.get(0),
            )
            .optional()?;
        if candidate_exists.is_none() {
            anyhow::bail!("Candidate profile {} not found", app.candidate_profile_id);
        }

        // If current_stage_id is not provided, default to the job's initial stage (position 0).
        // When provided, verify the stage exists and belongs to the target job.
        let stage_id: Option<String> = match app.current_stage_id.as_deref() {
            Some(id) => {
                let stage_job_id: String = tx
                    .query_row(
                        "SELECT job_id FROM pipeline_stages WHERE id = ?1 AND deleted_at IS NULL",
                        params![id],
                        |row| row.get(0),
                    )
                    .with_context(|| format!("Pipeline stage {} not found", id))?;
                if stage_job_id != app.job_id {
                    anyhow::bail!(
                        "Invalid stage: pipeline stage {} belongs to job {}, not job {}",
                        id,
                        stage_job_id,
                        app.job_id
                    );
                }
                Some(id.to_string())
            }
            None => {
                tx.query_row(
                    "SELECT id FROM pipeline_stages WHERE job_id = ?1 AND deleted_at IS NULL ORDER BY position ASC LIMIT 1",
                    params![app.job_id],
                    |row| row.get(0),
                ).optional()?
            }
        };

        let status = app.status.clone().unwrap_or_else(|| "active".to_string());
        let stage_position = app.stage_position.unwrap_or(0);
        let now = crate::db::now_sync_timestamp();

        let id = crate::db::new_uuid_v7();
        tx.execute(
            r#"
            INSERT INTO job_applications (id, job_id, candidate_profile_id, current_stage_id, stage_position, rating, status, applied_at, stage_entered_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, ?8)
            "#,
            params![
                &id,
                app.job_id,
                app.candidate_profile_id,
                stage_id,
                stage_position,
                app.rating,
                status,
                &now,
            ],
        )?;

        let application = {
            let mut stmt = tx.prepare(
                r#"
                SELECT id, job_id, candidate_profile_id, current_stage_id, stage_position, rating, status, applied_at, updated_at
                FROM job_applications WHERE id = ?1
                "#,
            )?;

            stmt.query_row(params![&id], |row| {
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
            })?
        };

        tx.commit()?;
        Ok(application)
    }

    pub fn move_candidate_stage(
        &self,
        application_id: &str,
        target_stage_id: &str,
        new_position: i32,
    ) -> Result<()> {
        let now = crate::db::now_sync_timestamp();
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;

        let (job_id, old_stage_id, old_stage_position, current_status): (
            String,
            Option<String>,
            i32,
            String,
        ) = tx
            .query_row(
                "SELECT job_id, current_stage_id, stage_position, status FROM job_applications WHERE id = ?1 AND deleted_at IS NULL",
                params![application_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .with_context(|| format!("Job application {} not found", application_id))?;

        let (target_stage_job_id, target_stage_type): (String, String) = tx
            .query_row(
                "SELECT job_id, stage_type FROM pipeline_stages WHERE id = ?1 AND deleted_at IS NULL",
                params![target_stage_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .with_context(|| format!("Pipeline stage {} not found", target_stage_id))?;

        if target_stage_job_id != job_id {
            anyhow::bail!(
                "Invalid stage: pipeline stage {} belongs to job {}, not application job {}",
                target_stage_id,
                target_stage_job_id,
                job_id
            );
        }

        let synced_status = if current_status == "withdrawn" {
            "withdrawn"
        } else {
            match target_stage_type.as_str() {
                "hired" => "hired",
                "rejected" => "rejected",
                _ => "active",
            }
        };

        let mut target_rows: Vec<(String, i32)> = {
            let mut stmt = tx.prepare(
                r#"
                SELECT id, stage_position FROM job_applications
                WHERE job_id = ?1
                  AND current_stage_id = ?2
                  AND status != 'withdrawn'
                  AND id != ?3
                  AND deleted_at IS NULL
                ORDER BY stage_position ASC, updated_at DESC
                "#,
            )?;
            let rows = stmt.query_map(params![job_id, target_stage_id, application_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i32>(1)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };

        let insert_idx = (new_position.max(0) as usize).min(target_rows.len());
        target_rows.insert(insert_idx, (application_id.to_string(), old_stage_position));

        let stage_changed = old_stage_id.as_deref() != Some(target_stage_id);

        for (idx, (id, cur_pos)) in target_rows.iter().enumerate() {
            let new_pos = idx as i32;
            if id == application_id {
                if !stage_changed && *cur_pos == new_pos {
                    continue;
                }
                if stage_changed {
                    tx.execute(
                        r#"
                        UPDATE job_applications
                        SET current_stage_id = ?1,
                            stage_position = ?2,
                            status = ?3,
                            stage_entered_at = ?4,
                            updated_at = ?4,
                            sync_seq = 0
                        WHERE id = ?5 AND deleted_at IS NULL
                        "#,
                        params![target_stage_id, new_pos, synced_status, &now, id],
                    )?;
                } else {
                    tx.execute(
                        r#"
                        UPDATE job_applications
                        SET current_stage_id = ?1,
                            stage_position = ?2,
                            updated_at = ?3,
                            sync_seq = 0
                        WHERE id = ?4 AND deleted_at IS NULL
                        "#,
                        params![target_stage_id, new_pos, &now, id],
                    )?;
                }
            } else {
                if *cur_pos == new_pos {
                    continue;
                }
                tx.execute(
                    r#"
                    UPDATE job_applications
                    SET current_stage_id = ?1,
                        stage_position = ?2,
                        updated_at = ?3,
                        sync_seq = 0
                    WHERE id = ?4 AND deleted_at IS NULL
                    "#,
                    params![target_stage_id, new_pos, &now, id],
                )?;
            }
            crate::db::sync::clear_sync_conflict_for_row(
                &tx,
                crate::models::SyncTable::JobApplications,
                id,
            )?;
        }

        if let Some(prev_stage_id) = old_stage_id
            .as_deref()
            .filter(|&sid| sid != target_stage_id)
        {
            let old_rows: Vec<(String, i32)> = {
                let mut stmt = tx.prepare(
                    r#"
                    SELECT id, stage_position FROM job_applications
                    WHERE job_id = ?1
                      AND current_stage_id = ?2
                      AND status != 'withdrawn'
                      AND deleted_at IS NULL
                    ORDER BY stage_position ASC, updated_at DESC
                    "#,
                )?;
                let rows = stmt.query_map(params![job_id, prev_stage_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i32>(1)?))
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };

            for (idx, (id, cur_pos)) in old_rows.iter().enumerate() {
                let new_pos = idx as i32;
                if *cur_pos == new_pos {
                    continue;
                }
                tx.execute(
                    "UPDATE job_applications SET stage_position = ?1, updated_at = ?2, sync_seq = 0 WHERE id = ?3 AND deleted_at IS NULL",
                    params![new_pos, &now, id],
                )?;
                crate::db::sync::clear_sync_conflict_for_row(
                    &tx,
                    crate::models::SyncTable::JobApplications,
                    id,
                )?;
            }
        }

        tx.commit()?;
        Ok(())
    }

    pub fn update_application_rating(
        &self,
        application_id: &str,
        rating: Option<i32>,
    ) -> Result<()> {
        validate_rating(rating)?;
        let now = crate::db::now_sync_timestamp();
        let conn = self.try_write_conn()?;
        let affected = conn.execute(
            r#"
            UPDATE job_applications
            SET rating = ?1,
                updated_at = ?2,
                sync_seq = 0
            WHERE id = ?3 AND deleted_at IS NULL
            "#,
            params![rating, &now, application_id],
        )?;
        if affected == 0 {
            anyhow::bail!("Job application {} not found", application_id);
        }
        crate::db::sync::clear_sync_conflict_for_row(
            &conn,
            crate::models::SyncTable::JobApplications,
            application_id,
        )?;
        Ok(())
    }

    pub fn update_application_status(&self, application_id: &str, status: &str) -> Result<()> {
        match status {
            "active" | "hired" | "rejected" | "withdrawn" => {}
            _ => anyhow::bail!("Invalid application status: {}", status),
        }
        let now = crate::db::now_sync_timestamp();
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;

        let (job_id, current_stage_id): (String, Option<String>) = tx
            .query_row(
                "SELECT job_id, current_stage_id FROM job_applications WHERE id = ?1 AND deleted_at IS NULL",
                params![application_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .with_context(|| format!("Job application {} not found", application_id))?;

        let new_stage_id: Option<String> = match status {
            "hired" | "rejected" => tx
                .query_row(
                    "SELECT id FROM pipeline_stages WHERE job_id = ?1 AND stage_type = ?2 AND deleted_at IS NULL ORDER BY position ASC LIMIT 1",
                    params![job_id, status],
                    |row| row.get(0),
                )
                .ok(),
            "active" => {
                let is_terminal = current_stage_id
                    .as_deref()
                    .and_then(|sid| {
                        tx.query_row(
                            "SELECT stage_type FROM pipeline_stages WHERE id = ?1 AND deleted_at IS NULL",
                            params![sid],
                            |row| row.get::<_, String>(0),
                        )
                        .ok()
                    })
                    .is_some_and(|st| st == "hired" || st == "rejected");
                if is_terminal {
                    tx.query_row(
                        "SELECT id FROM pipeline_stages WHERE job_id = ?1 AND stage_type NOT IN ('hired', 'rejected') AND deleted_at IS NULL ORDER BY position ASC LIMIT 1",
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
                    stage_entered_at = ?3,
                    updated_at = ?3,
                    sync_seq = 0
                WHERE id = ?4 AND deleted_at IS NULL
                "#,
                params![status, stage_id, &now, application_id],
            )?;
        } else {
            tx.execute(
                r#"
                UPDATE job_applications
                SET status = ?1,
                    updated_at = ?2,
                    sync_seq = 0
                WHERE id = ?3 AND deleted_at IS NULL
                "#,
                params![status, &now, application_id],
            )?;
        }
        crate::db::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::JobApplications,
            application_id,
        )?;

        tx.commit()?;
        Ok(())
    }

    fn map_board_card_row(
        row: &rusqlite::Row<'_>,
        offset: usize,
    ) -> rusqlite::Result<CandidateBoardCard> {
        Ok(CandidateBoardCard {
            application_id: row.get(offset)?,
            candidate_profile_id: row.get(offset + 1)?,
            full_name: row.get(offset + 2)?,
            email: row.get(offset + 3)?,
            phone: row.get(offset + 4)?,
            current_company: row.get(offset + 5)?,
            current_title: row.get(offset + 6)?,
            tags: row.get(offset + 7)?,
            rating: row.get(offset + 8)?,
            stage_id: row.get(offset + 9)?,
            stage_position: row.get(offset + 10)?,
            applied_at: row.get(offset + 11)?,
            days_in_stage: row.get(offset + 12)?,
            notes: Vec::new(),
        })
    }

    fn map_candidate_note_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CandidateNote> {
        Ok(CandidateNote {
            id: row.get(0)?,
            candidate_profile_id: row.get(1)?,
            job_application_id: row.get(2)?,
            content: row.get(3)?,
            pinned: row.get::<_, i64>(4)? != 0,
            created_at: row.get(5)?,
        })
    }

    fn attach_notes_to_cards<'a>(
        cards: impl IntoIterator<Item = &'a mut CandidateBoardCard>,
        all_notes: &[CandidateNote],
    ) {
        let mut notes_by_candidate: HashMap<&str, Vec<&CandidateNote>> = HashMap::new();
        for note in all_notes {
            notes_by_candidate
                .entry(note.candidate_profile_id.as_str())
                .or_default()
                .push(note);
        }

        for card in cards {
            if let Some(notes) = notes_by_candidate.get(card.candidate_profile_id.as_str()) {
                card.notes = notes
                    .iter()
                    .filter(|n| {
                        n.pinned
                            || n.job_application_id.as_deref() == Some(card.application_id.as_str())
                    })
                    .map(|&n| n.clone())
                    .collect();
            } else {
                card.notes.clear();
            }
        }
    }

    pub fn list_board_cards_for_job(&self, job_id: &str) -> Result<Vec<CandidateBoardCard>> {
        let conn = self.try_read_conn()?;
        let mut stmt = conn.prepare(
            r#"
            SELECT a.id, a.candidate_profile_id,
                   p.first_name || ' ' || p.last_name AS full_name,
                   p.email, p.phone, p.current_company, p.current_title, p.tags,
                   a.rating, a.current_stage_id, a.stage_position, a.applied_at,
                   CAST((julianday('now') - julianday(COALESCE(a.stage_entered_at, a.updated_at))) AS INTEGER) AS days_in_stage
            FROM job_applications a
            JOIN candidate_profiles p ON a.candidate_profile_id = p.id
            JOIN pipeline_stages s ON a.current_stage_id = s.id AND s.deleted_at IS NULL
            WHERE a.job_id = ?1
              AND a.status != 'withdrawn'
              AND a.current_stage_id IS NOT NULL
              AND a.deleted_at IS NULL
              AND p.deleted_at IS NULL
            ORDER BY a.stage_position ASC, a.updated_at DESC
            "#,
        )?;

        let mut cards = stmt
            .query_map(params![job_id], |row| Self::map_board_card_row(row, 0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        if !cards.is_empty() {
            let mut note_stmt = conn.prepare(
                r#"
                SELECT n.id, n.candidate_profile_id, n.job_application_id, n.content, n.pinned, n.created_at
                FROM candidate_notes n
                WHERE n.deleted_at IS NULL
                AND n.candidate_profile_id IN (
                    SELECT a.candidate_profile_id
                    FROM job_applications a
                    JOIN pipeline_stages s ON a.current_stage_id = s.id AND s.deleted_at IS NULL
                    WHERE a.job_id = ?1
                      AND a.status != 'withdrawn'
                      AND a.current_stage_id IS NOT NULL
                      AND a.deleted_at IS NULL
                )
                AND (
                    n.pinned = 1
                    OR n.job_application_id IN (
                        SELECT a.id
                        FROM job_applications a
                        JOIN pipeline_stages s ON a.current_stage_id = s.id AND s.deleted_at IS NULL
                        WHERE a.job_id = ?1
                          AND a.status != 'withdrawn'
                          AND a.current_stage_id IS NOT NULL
                          AND a.deleted_at IS NULL
                    )
                )
                ORDER BY n.pinned DESC, n.created_at DESC
                "#,
            )?;
            let all_notes = note_stmt
                .query_map(params![job_id], Self::map_candidate_note_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;

            Self::attach_notes_to_cards(&mut cards, &all_notes);
        }

        Ok(cards)
    }

    /// Fetch board cards (with attached pinned/application notes) for multiple jobs in two queries.
    pub fn list_board_cards_for_jobs(
        &self,
        job_ids: &[String],
    ) -> Result<HashMap<String, Vec<CandidateBoardCard>>> {
        if job_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let placeholders = (1..=job_ids.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(", ");

        let conn = self.try_read_conn()?;
        let cards_sql = format!(
            r#"
            SELECT a.job_id,
                   a.id, a.candidate_profile_id,
                   p.first_name || ' ' || p.last_name AS full_name,
                   p.email, p.phone, p.current_company, p.current_title, p.tags,
                   a.rating, a.current_stage_id, a.stage_position, a.applied_at,
                   CAST((julianday('now') - julianday(COALESCE(a.stage_entered_at, a.updated_at))) AS INTEGER) AS days_in_stage
            FROM job_applications a
            JOIN candidate_profiles p ON a.candidate_profile_id = p.id
            JOIN pipeline_stages s ON a.current_stage_id = s.id AND s.deleted_at IS NULL
            WHERE a.job_id IN ({placeholders})
              AND a.status != 'withdrawn'
              AND a.current_stage_id IS NOT NULL
              AND a.deleted_at IS NULL
              AND p.deleted_at IS NULL
            ORDER BY a.stage_position ASC, a.updated_at DESC
            "#
        );
        let mut stmt = conn.prepare(&cards_sql)?;
        let mut job_cards = stmt
            .query_map(params_from_iter(job_ids.iter()), |row| {
                let job_id: String = row.get(0)?;
                let card = Self::map_board_card_row(row, 1)?;
                Ok((job_id, card))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        if !job_cards.is_empty() {
            let notes_sql = format!(
                r#"
                WITH active_apps AS (
                    SELECT a.id, a.candidate_profile_id
                    FROM job_applications a
                    JOIN pipeline_stages s ON a.current_stage_id = s.id AND s.deleted_at IS NULL
                    WHERE a.job_id IN ({placeholders})
                      AND a.status != 'withdrawn'
                      AND a.current_stage_id IS NOT NULL
                      AND a.deleted_at IS NULL
                )
                SELECT n.id, n.candidate_profile_id, n.job_application_id, n.content, n.pinned, n.created_at
                FROM candidate_notes n
                WHERE n.deleted_at IS NULL
                  AND n.candidate_profile_id IN (SELECT candidate_profile_id FROM active_apps)
                  AND (
                      n.pinned = 1
                      OR n.job_application_id IN (SELECT id FROM active_apps)
                  )
                ORDER BY n.pinned DESC, n.created_at DESC
                "#
            );
            let mut note_stmt = conn.prepare(&notes_sql)?;
            let all_notes = note_stmt
                .query_map(
                    params_from_iter(job_ids.iter()),
                    Self::map_candidate_note_row,
                )?
                .collect::<rusqlite::Result<Vec<_>>>()?;

            Self::attach_notes_to_cards(job_cards.iter_mut().map(|(_, card)| card), &all_notes);
        }

        let mut grouped: HashMap<String, Vec<CandidateBoardCard>> = HashMap::new();
        for (job_id, card) in job_cards {
            grouped.entry(job_id).or_default().push(card);
        }
        Ok(grouped)
    }
}
