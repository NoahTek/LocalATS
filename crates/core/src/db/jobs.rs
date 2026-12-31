use std::collections::HashMap;

use anyhow::{Context, Result};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};

use crate::models::{
    EmploymentType, Job, JobAttachment, JobStatus, NewJob, PipelineStage, PipelineStageTemplate,
    StageType, UpdateJob, UpdateJobPipeline, UpdatePipelineStageInput,
};

use super::Database;

const JOB_COLS: &str = "\
    id, client_id, title, department, location, employment_type, \
    salary_min, salary_max, currency, fee_percentage, status, description, created_at, updated_at";

const JOB_ATTACHMENT_COLS: &str = "\
    id, job_id, file_name, file_path, file_size, mime_type, uploaded_at";

const PIPELINE_STAGE_COLS: &str = "\
    id, job_id, name, position, stage_type, created_at, updated_at";

impl Database {
    // ─────────────────────────────────────────────────────────────
    // Job Methods
    // ─────────────────────────────────────────────────────────────

    pub fn create_job(&self, job: &NewJob) -> Result<Job> {
        let now = super::now_sync_timestamp();
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let employment_type = job.employment_type.clone().unwrap_or_default().to_string();
        let status = job.status.clone().unwrap_or_default().to_string();
        let currency = job.currency.clone().unwrap_or_else(|| "INR".to_string());

        let client_fee: Option<f64> = tx
            .query_row(
                "SELECT fee_percentage FROM clients WHERE id = ?1 AND deleted_at IS NULL",
                params![job.client_id],
                |row| row.get(0),
            )
            .optional()?
            .context("Client not found")?;

        let effective_fee: Option<f64> = if job.fee_percentage.is_some() {
            job.fee_percentage
        } else {
            client_fee
        };

        let job_id = super::new_uuid_v7();
        tx.execute(
            r#"
            INSERT INTO jobs (id, client_id, title, department, location, employment_type, salary_min, salary_max, currency, fee_percentage, status, description, created_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)
            "#,
            params![
                &job_id,
                job.client_id,
                job.title,
                job.department,
                job.location,
                employment_type,
                job.salary_min,
                job.salary_max,
                currency,
                effective_fee,
                status,
                job.description,
                &now,
            ],
        )?;

        if job.save_fee_as_client_default == Some(true) {
            let affected_client = tx.execute(
                "UPDATE clients SET fee_percentage = ?1, updated_at = ?2, sync_seq = 0 WHERE id = ?3 AND deleted_at IS NULL",
                params![effective_fee, &now, job.client_id],
            )?;
            if affected_client > 0 {
                super::sync::clear_sync_conflict_for_row(
                    &tx,
                    crate::models::SyncTable::Clients,
                    &job.client_id,
                )?;
            }
        }

        // Determine middle stages: custom -> company default -> system default
        let middle_stages: Vec<PipelineStageTemplate> = if let Some(ref custom) =
            job.pipeline_stages
        {
            custom
                .iter()
                .filter(|s| {
                    !matches!(
                        s.stage_type,
                        StageType::Applied | StageType::Hired | StageType::Rejected
                    )
                })
                .cloned()
                .collect()
        } else {
            let client_default_json: Option<String> = tx
                .query_row(
                    "SELECT default_pipeline_stages FROM clients WHERE id = ?1 AND deleted_at IS NULL",
                    params![job.client_id],
                    |row| row.get(0),
                )
                .optional()?
                .flatten();

            if let Some(json) = client_default_json {
                serde_json::from_str::<Vec<PipelineStageTemplate>>(&json)
                    .unwrap_or_else(|_| Self::default_middle_stages())
            } else {
                Self::default_middle_stages()
            }
        };

        // Insert Applied (0), middle stages (1..=N), Hired (N+1), Rejected (N+2)
        tx.execute(
            "INSERT INTO pipeline_stages (id, job_id, name, position, stage_type, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![super::new_uuid_v7(), &job_id, "Applied", 0i32, "applied", &now],
        )?;

        for (idx, stage) in middle_stages.iter().enumerate() {
            tx.execute(
                "INSERT INTO pipeline_stages (id, job_id, name, position, stage_type, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                params![
                    super::new_uuid_v7(),
                    &job_id,
                    stage.name,
                    (idx + 1) as i32,
                    stage.stage_type.to_string(),
                    &now,
                ],
            )?;
        }

        let end_pos = (middle_stages.len() + 1) as i32;
        tx.execute(
            "INSERT INTO pipeline_stages (id, job_id, name, position, stage_type, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![super::new_uuid_v7(), &job_id, "Hired", end_pos, "hired", &now],
        )?;
        tx.execute(
            "INSERT INTO pipeline_stages (id, job_id, name, position, stage_type, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![super::new_uuid_v7(), &job_id, "Rejected", end_pos + 1, "rejected", &now],
        )?;

        if job.save_as_client_default == Some(true) {
            let json = serde_json::to_string(&middle_stages)?;
            let affected_client = tx.execute(
                "UPDATE clients SET default_pipeline_stages = ?1, updated_at = ?2, sync_seq = 0 WHERE id = ?3 AND deleted_at IS NULL",
                params![json, &now, job.client_id],
            )?;
            if affected_client > 0 {
                super::sync::clear_sync_conflict_for_row(
                    &tx,
                    crate::models::SyncTable::Clients,
                    &job.client_id,
                )?;
            }
        }

        let created = Self::get_job_conn(&tx, &job_id)?.context("Newly created job not found")?;
        tx.commit()?;
        Ok(created)
    }

    fn default_middle_stages() -> Vec<PipelineStageTemplate> {
        vec![
            PipelineStageTemplate {
                name: "Screening".to_string(),
                stage_type: StageType::Screening,
            },
            PipelineStageTemplate {
                name: "Interview".to_string(),
                stage_type: StageType::Interview,
            },
            PipelineStageTemplate {
                name: "Shortlisted".to_string(),
                stage_type: StageType::Shortlisted,
            },
            PipelineStageTemplate {
                name: "Offer".to_string(),
                stage_type: StageType::Offer,
            },
        ]
    }

    pub(super) fn get_job_conn(conn: &Connection, id: &str) -> Result<Option<Job>> {
        let sql = format!("SELECT {JOB_COLS} FROM jobs WHERE id = ?1 AND deleted_at IS NULL");
        let mut stmt = conn.prepare(&sql)?;
        let job = stmt.query_row(params![id], Self::map_job_row).optional()?;
        Ok(job)
    }

    pub fn get_job(&self, id: &str) -> Result<Option<Job>> {
        let conn = self.try_read_conn()?;
        Self::get_job_conn(&conn, id)
    }

    fn map_job_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Job> {
        let emp_str: String = row.get(5)?;
        let status_str: String = row.get(10)?;
        Ok(Job {
            id: row.get(0)?,
            client_id: row.get(1)?,
            title: row.get(2)?,
            department: row.get(3)?,
            location: row.get(4)?,
            employment_type: EmploymentType::from(emp_str.as_str()),
            salary_min: row.get(6)?,
            salary_max: row.get(7)?,
            currency: row.get(8)?,
            fee_percentage: row.get(9)?,
            status: JobStatus::from(status_str.as_str()),
            description: row.get(11)?,
            created_at: row.get(12)?,
            updated_at: row.get(13)?,
        })
    }

    fn query_jobs_by_status_clause(
        &self,
        client_id: Option<&str>,
        status_clause: &str,
    ) -> Result<Vec<Job>> {
        let conn = self.try_read_conn()?;
        let mut jobs = Vec::new();

        if let Some(cid) = client_id {
            let sql = format!(
                "SELECT {JOB_COLS} FROM jobs WHERE client_id = ?1 AND deleted_at IS NULL AND {status_clause} ORDER BY created_at DESC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![cid], Self::map_job_row)?;
            for j in rows {
                jobs.push(j?);
            }
        } else {
            let sql = format!(
                "SELECT {JOB_COLS} FROM jobs WHERE deleted_at IS NULL AND {status_clause} ORDER BY created_at DESC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], Self::map_job_row)?;
            for j in rows {
                jobs.push(j?);
            }
        }

        Ok(jobs)
    }

    pub fn list_jobs(&self, client_id: Option<&str>) -> Result<Vec<Job>> {
        self.query_jobs_by_status_clause(client_id, "status != 'archived'")
    }

    pub fn list_archived_jobs(&self, client_id: Option<&str>) -> Result<Vec<Job>> {
        self.query_jobs_by_status_clause(client_id, "status = 'archived'")
    }

    pub(super) fn update_job_conn(tx: &Connection, id: &str, patch: &UpdateJob) -> Result<Job> {
        if let Some(ref client_id) = patch.client_id {
            let client_exists: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM clients WHERE id = ?1 AND deleted_at IS NULL",
                    params![client_id],
                    |row| row.get(0),
                )
                .optional()?;
            if client_exists.is_none() {
                anyhow::bail!("Client {client_id} not found");
            }
        }

        let now = super::now_sync_timestamp();
        let emp_type = patch.employment_type.as_ref().map(|e| e.to_string());
        let status = patch.status.as_ref().map(|s| s.to_string());

        let affected = tx.execute(
            r#"
            UPDATE jobs
            SET client_id = COALESCE(?1, client_id),
                title = ?2,
                department = ?3,
                location = ?4,
                employment_type = COALESCE(?5, employment_type),
                salary_min = ?6,
                salary_max = ?7,
                currency = COALESCE(?8, currency),
                fee_percentage = ?9,
                status = COALESCE(?10, status),
                description = ?11,
                updated_at = ?12,
                sync_seq = 0
            WHERE id = ?13 AND deleted_at IS NULL
            "#,
            params![
                patch.client_id,
                patch.title.trim(),
                patch.department,
                patch.location,
                emp_type,
                patch.salary_min,
                patch.salary_max,
                patch.currency,
                patch.fee_percentage,
                status,
                patch.description,
                &now,
                id,
            ],
        )?;

        if affected == 0 {
            anyhow::bail!("Job {} not found", id);
        }
        super::sync::clear_sync_conflict_for_row(tx, crate::models::SyncTable::Jobs, id)?;

        if patch.save_fee_as_client_default == Some(true) {
            let cid: String = tx.query_row(
                "SELECT client_id FROM jobs WHERE id = ?1 AND deleted_at IS NULL",
                params![id],
                |row| row.get(0),
            )?;
            let affected_client = tx.execute(
                "UPDATE clients SET fee_percentage = ?1, updated_at = ?2, sync_seq = 0 WHERE id = ?3 AND deleted_at IS NULL",
                params![patch.fee_percentage, &now, cid],
            )?;
            if affected_client > 0 {
                super::sync::clear_sync_conflict_for_row(
                    tx,
                    crate::models::SyncTable::Clients,
                    &cid,
                )?;
            }
        }

        Self::get_job_conn(tx, id)?.context("Updated job not found")
    }

    pub fn update_job(&self, id: &str, patch: &UpdateJob) -> Result<Job> {
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let updated = Self::update_job_conn(&tx, id, patch)?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn delete_job(&self, id: &str) -> Result<Vec<String>> {
        let now = super::now_sync_timestamp();
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let attachment_paths: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT file_path FROM job_attachments WHERE job_id = ?1 AND deleted_at IS NULL",
            )?;
            let paths = stmt
                .query_map(params![id], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            paths
        };
        let affected = tx.execute(
            "UPDATE jobs SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        if affected == 0 {
            anyhow::bail!("Job {} not found", id);
        }
        super::sync::clear_sync_conflict_for_row(&tx, crate::models::SyncTable::Jobs, id)?;

        // Clear quarantined conflicts for cascaded child records before soft-deleting them
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM event_notes WHERE calendar_event_id IN (SELECT id FROM calendar_events WHERE job_id = ?2) AND deleted_at IS NULL)",
            params![crate::models::SyncTable::EventNotes.as_str(), id],
        )?;
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM calendar_events WHERE job_id = ?2 AND deleted_at IS NULL)",
            params![crate::models::SyncTable::CalendarEvents.as_str(), id],
        )?;
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM job_attachments WHERE job_id = ?2 AND deleted_at IS NULL)",
            params![crate::models::SyncTable::JobAttachments.as_str(), id],
        )?;
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM job_notes WHERE job_id = ?2 AND deleted_at IS NULL)",
            params![crate::models::SyncTable::JobNotes.as_str(), id],
        )?;
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM job_applications WHERE job_id = ?2 AND deleted_at IS NULL)",
            params![crate::models::SyncTable::JobApplications.as_str(), id],
        )?;
        tx.execute(
            "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM pipeline_stages WHERE job_id = ?2 AND deleted_at IS NULL)",
            params![crate::models::SyncTable::PipelineStages.as_str(), id],
        )?;

        // Soft-delete cascade for child records belonging to this job
        tx.execute(
            "UPDATE event_notes SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE calendar_event_id IN (SELECT id FROM calendar_events WHERE job_id = ?2) AND deleted_at IS NULL",
            params![&now, id],
        )?;
        tx.execute(
            "UPDATE calendar_events SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE job_id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        tx.execute(
            "UPDATE job_attachments SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE job_id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        tx.execute(
            "UPDATE job_notes SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE job_id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        tx.execute(
            "UPDATE job_applications SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE job_id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;
        tx.execute(
            "UPDATE pipeline_stages SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE job_id = ?2 AND deleted_at IS NULL",
            params![&now, id],
        )?;

        tx.commit()?;
        Ok(attachment_paths)
    }

    // ─────────────────────────────────────────────────────────────
    // Job Attachment Methods
    // ─────────────────────────────────────────────────────────────

    fn map_job_attachment_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<JobAttachment> {
        Ok(JobAttachment {
            id: row.get(0)?,
            job_id: row.get(1)?,
            file_name: row.get(2)?,
            file_path: row.get(3)?,
            file_size: row.get(4)?,
            mime_type: row.get(5)?,
            uploaded_at: row.get(6)?,
        })
    }

    pub fn add_job_attachment(
        &self,
        job_id: &str,
        file_name: &str,
        file_path: &str,
        file_size: Option<i64>,
        mime_type: Option<&str>,
    ) -> Result<JobAttachment> {
        let now = super::now_sync_timestamp();
        let id = super::new_uuid_v7();
        let conn = self.try_write_conn()?;
        let job_exists: bool = conn
            .query_row(
                "SELECT 1 FROM jobs WHERE id = ?1 AND deleted_at IS NULL",
                params![job_id],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);
        if !job_exists {
            anyhow::bail!("Job {} not found", job_id);
        }

        conn.execute(
            r#"
            INSERT INTO job_attachments (id, job_id, file_name, file_path, file_size, mime_type, uploaded_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)
            "#,
            params![&id, job_id, file_name, file_path, file_size, mime_type, &now],
        )?;

        let sql = format!("SELECT {JOB_ATTACHMENT_COLS} FROM job_attachments WHERE id = ?1 AND deleted_at IS NULL");
        let mut stmt = conn.prepare(&sql)?;
        let attachment = stmt.query_row(params![&id], Self::map_job_attachment_row)?;
        Ok(attachment)
    }

    pub fn list_job_attachments(&self, job_id: &str) -> Result<Vec<JobAttachment>> {
        let conn = self.try_read_conn()?;
        let sql = format!(
            "SELECT {JOB_ATTACHMENT_COLS} FROM job_attachments WHERE job_id = ?1 AND deleted_at IS NULL ORDER BY uploaded_at DESC, id DESC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let attachments = stmt
            .query_map(params![job_id], Self::map_job_attachment_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(attachments)
    }

    pub fn get_job_attachment(&self, attachment_id: &str) -> Result<Option<JobAttachment>> {
        let conn = self.try_read_conn()?;
        let sql = format!("SELECT {JOB_ATTACHMENT_COLS} FROM job_attachments WHERE id = ?1 AND deleted_at IS NULL");
        let mut stmt = conn.prepare(&sql)?;
        let attachment = stmt
            .query_row(params![attachment_id], Self::map_job_attachment_row)
            .optional()?;
        Ok(attachment)
    }

    pub fn delete_job_attachment(&self, attachment_id: &str) -> Result<String> {
        let now = super::now_sync_timestamp();
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;
        let file_path: String = tx
            .query_row(
                "SELECT file_path FROM job_attachments WHERE id = ?1 AND deleted_at IS NULL",
                params![attachment_id],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| anyhow::anyhow!("Job attachment {} not found", attachment_id))?;

        tx.execute(
            "UPDATE job_attachments SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
            params![&now, attachment_id],
        )?;
        super::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::JobAttachments,
            attachment_id,
        )?;
        tx.commit()?;
        Ok(file_path)
    }

    // ─────────────────────────────────────────────────────────────
    // Pipeline Stage Methods
    // ─────────────────────────────────────────────────────────────

    fn map_pipeline_stage_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PipelineStage> {
        let stage_str: String = row.get(4)?;
        Ok(PipelineStage {
            id: row.get(0)?,
            job_id: row.get(1)?,
            name: row.get(2)?,
            position: row.get(3)?,
            stage_type: StageType::from(stage_str.as_str()),
            created_at: row.get(5)?,
            updated_at: row.get(6)?,
        })
    }

    pub fn list_stages_for_job(&self, job_id: &str) -> Result<Vec<PipelineStage>> {
        let conn = self.try_read_conn()?;
        let sql = format!(
            "SELECT {PIPELINE_STAGE_COLS} FROM pipeline_stages WHERE job_id = ?1 AND deleted_at IS NULL ORDER BY position ASC"
        );
        let mut stmt = conn.prepare(&sql)?;

        let stages = stmt
            .query_map(params![job_id], Self::map_pipeline_stage_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(stages)
    }

    pub fn list_stages_for_jobs(
        &self,
        job_ids: &[String],
    ) -> Result<HashMap<String, Vec<PipelineStage>>> {
        if job_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let placeholders = (1..=job_ids.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT {PIPELINE_STAGE_COLS} FROM pipeline_stages WHERE job_id IN ({placeholders}) AND deleted_at IS NULL ORDER BY job_id ASC, position ASC"
        );
        let conn = self.try_read_conn()?;
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(
                params_from_iter(job_ids.iter()),
                Self::map_pipeline_stage_row,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut grouped: HashMap<String, Vec<PipelineStage>> = HashMap::new();
        for stage in rows {
            grouped.entry(stage.job_id.clone()).or_default().push(stage);
        }
        Ok(grouped)
    }

    pub fn update_job_pipeline(
        &self,
        job_id: &str,
        req: &UpdateJobPipeline,
    ) -> Result<Vec<PipelineStage>> {
        let now = super::now_sync_timestamp();
        let mut conn = self.try_write_conn()?;
        let tx = conn.transaction()?;

        let client_id: String = tx
            .query_row(
                "SELECT client_id FROM jobs WHERE id = ?1 AND deleted_at IS NULL",
                params![job_id],
                |row| row.get(0),
            )
            .context("Job not found")?;

        // Load existing stages for this job
        let existing: Vec<(String, String)> = {
            let mut stmt = tx.prepare(
                "SELECT id, stage_type FROM pipeline_stages WHERE job_id = ?1 AND deleted_at IS NULL ORDER BY position ASC",
            )?;
            let rows = stmt
                .query_map(params![job_id], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };

        let applied_id = existing
            .iter()
            .find(|(_, t)| t == "applied")
            .map(|(id, _)| id.clone())
            .context("Applied stage missing for job")?;
        let hired_id = existing
            .iter()
            .find(|(_, t)| t == "hired")
            .map(|(id, _)| id.clone())
            .context("Hired stage missing for job")?;
        let rejected_id = existing
            .iter()
            .find(|(_, t)| t == "rejected")
            .map(|(id, _)| id.clone())
            .context("Rejected stage missing for job")?;

        let middle_inputs: Vec<&UpdatePipelineStageInput> = req
            .stages
            .iter()
            .filter(|s| {
                !matches!(
                    s.stage_type,
                    StageType::Applied | StageType::Hired | StageType::Rejected
                )
            })
            .collect();

        let existing_types: HashMap<&str, &str> = existing
            .iter()
            .map(|(id, t)| (id.as_str(), t.as_str()))
            .collect();

        let mut kept_ids: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for stage in &middle_inputs {
            if let Some(ref id) = stage.id {
                if id == &applied_id || id == &hired_id || id == &rejected_id {
                    anyhow::bail!(
                        "Cannot modify system stage {} as a middle pipeline stage for job {}",
                        id,
                        job_id
                    );
                }
                if !kept_ids.insert(id.as_str()) {
                    anyhow::bail!(
                        "Duplicate pipeline stage id {} in update request for job {}",
                        id,
                        job_id
                    );
                }
            }
        }

        let deleted_ids: std::collections::HashSet<&str> = existing
            .iter()
            .filter(|(id, stage_type)| {
                stage_type != "applied"
                    && stage_type != "hired"
                    && stage_type != "rejected"
                    && !kept_ids.contains(id.as_str())
            })
            .map(|(id, _)| id.as_str())
            .collect();

        // Validate every migration target belongs to this job and is not being deleted
        for migration in &req.delete_stage_migrations {
            if let Some(ref target_id) = migration.move_to_stage_id {
                if !existing_types.contains_key(target_id.as_str()) {
                    anyhow::bail!(
                        "Invalid migration target stage {}: does not belong to job {}",
                        target_id,
                        job_id
                    );
                }
                if deleted_ids.contains(target_id.as_str()) {
                    anyhow::bail!(
                        "Invalid migration target stage {}: cannot migrate candidates to a deleted stage",
                        target_id
                    );
                }
            }
        }

        // Soft-delete removed middle stages, migrating any candidates first.
        // The partial unique index on (job_id, position) WHERE deleted_at IS NULL frees the position immediately.
        for stage_id in &deleted_ids {
            let target_id = req
                .delete_stage_migrations
                .iter()
                .find(|m| m.stage_id == *stage_id)
                .and_then(|m| m.move_to_stage_id.as_deref())
                .unwrap_or(applied_id.as_str());
            let target_stage_type = existing_types.get(target_id).copied().unwrap_or("applied");

            tx.execute(
                "DELETE FROM sync_conflicts WHERE table_name = ?1 AND record_id IN (SELECT id FROM job_applications WHERE current_stage_id = ?2 AND job_id = ?3 AND deleted_at IS NULL)",
                params![crate::models::SyncTable::JobApplications.as_str(), stage_id, job_id],
            )?;
            if matches!(target_stage_type, "hired" | "rejected") {
                tx.execute(
                    r#"
                    UPDATE job_applications
                    SET current_stage_id = ?1,
                        stage_entered_at = ?3,
                        status = CASE WHEN status = 'withdrawn' THEN status ELSE ?2 END,
                        updated_at = ?3,
                        sync_seq = 0
                    WHERE current_stage_id = ?4 AND job_id = ?5 AND deleted_at IS NULL
                    "#,
                    params![target_id, target_stage_type, &now, stage_id, job_id],
                )?;
            } else {
                tx.execute(
                    r#"
                    UPDATE job_applications
                    SET current_stage_id = ?1,
                        stage_entered_at = ?2,
                        updated_at = ?2,
                        sync_seq = 0
                    WHERE current_stage_id = ?3 AND job_id = ?4 AND deleted_at IS NULL
                    "#,
                    params![target_id, &now, stage_id, job_id],
                )?;
            }

            tx.execute(
                "UPDATE pipeline_stages SET deleted_at = ?1, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND job_id = ?3 AND deleted_at IS NULL",
                params![&now, stage_id, job_id],
            )?;
            super::sync::clear_sync_conflict_for_row(
                &tx,
                crate::models::SyncTable::PipelineStages,
                stage_id,
            )?;
        }

        // Park remaining active stages at distinct negative positions without touching updated_at/sync_seq
        let active_stages: Vec<(String, i64)> = {
            let mut stmt = tx.prepare(
                "SELECT id, position FROM pipeline_stages WHERE job_id = ?1 AND deleted_at IS NULL ORDER BY position ASC, id ASC",
            )?;
            let rows = stmt
                .query_map(params![job_id], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        let min_active_pos: i64 = active_stages.iter().map(|(_, pos)| *pos).min().unwrap_or(0);
        let temp_base: i64 = min_active_pos.min(0) - 1;
        for (idx, (stage_id, _)) in active_stages.iter().enumerate() {
            let temp_pos: i64 = temp_base - idx as i64;
            tx.execute(
                "UPDATE pipeline_stages SET position = ?1 WHERE id = ?2 AND job_id = ?3 AND deleted_at IS NULL",
                params![temp_pos, stage_id, job_id],
            )?;
        }

        // Update or insert middle stages
        tx.execute(
            "UPDATE pipeline_stages SET position = 0, updated_at = ?1, sync_seq = 0 WHERE id = ?2 AND deleted_at IS NULL",
            params![&now, applied_id],
        )?;
        super::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::PipelineStages,
            &applied_id,
        )?;

        for (idx, stage) in middle_inputs.iter().enumerate() {
            let pos = (idx + 1) as i32;
            let trimmed = stage.name.trim();
            let name = if trimmed.is_empty() {
                format!("{:?}", stage.stage_type)
            } else {
                trimmed.to_string()
            };
            if let Some(ref id) = stage.id {
                let affected = tx.execute(
                    "UPDATE pipeline_stages SET name = ?1, stage_type = ?2, position = ?3, updated_at = ?4, sync_seq = 0 WHERE id = ?5 AND job_id = ?6 AND deleted_at IS NULL",
                    params![name, stage.stage_type.to_string(), pos, &now, id, job_id],
                )?;
                if affected != 1 {
                    anyhow::bail!("Pipeline stage {} not found for job {}", id, job_id);
                }
                super::sync::clear_sync_conflict_for_row(
                    &tx,
                    crate::models::SyncTable::PipelineStages,
                    id,
                )?;
            } else {
                tx.execute(
                    "INSERT INTO pipeline_stages (id, job_id, name, position, stage_type, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                    params![super::new_uuid_v7(), job_id, name, pos, stage.stage_type.to_string(), &now],
                )?;
            }
        }

        let end_pos = (middle_inputs.len() + 1) as i32;
        tx.execute(
            "UPDATE pipeline_stages SET position = ?1, updated_at = ?2, sync_seq = 0 WHERE id = ?3 AND deleted_at IS NULL",
            params![end_pos, &now, hired_id],
        )?;
        super::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::PipelineStages,
            &hired_id,
        )?;
        tx.execute(
            "UPDATE pipeline_stages SET position = ?1, updated_at = ?2, sync_seq = 0 WHERE id = ?3 AND deleted_at IS NULL",
            params![end_pos + 1, &now, rejected_id],
        )?;
        super::sync::clear_sync_conflict_for_row(
            &tx,
            crate::models::SyncTable::PipelineStages,
            &rejected_id,
        )?;

        if req.save_as_client_default {
            let templates: Vec<PipelineStageTemplate> = middle_inputs
                .iter()
                .map(|s| PipelineStageTemplate {
                    name: s.name.trim().to_string(),
                    stage_type: s.stage_type.clone(),
                })
                .collect();
            let json = serde_json::to_string(&templates)?;
            let affected_client = tx.execute(
                "UPDATE clients SET default_pipeline_stages = ?1, updated_at = ?2, sync_seq = 0 WHERE id = ?3 AND deleted_at IS NULL",
                params![json, &now, client_id],
            )?;
            if affected_client > 0 {
                super::sync::clear_sync_conflict_for_row(
                    &tx,
                    crate::models::SyncTable::Clients,
                    &client_id,
                )?;
            }
        }

        tx.commit()?;
        drop(conn);
        self.list_stages_for_job(job_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_delete_job_attachment_error_propagation() -> Result<()> {
        let db = Database::open_in_memory()?;

        let not_found_err = db
            .delete_job_attachment("nonexistent-attachment-id")
            .expect_err("missing attachment should return not found");
        assert!(
            not_found_err.to_string().contains("not found"),
            "unexpected error: {not_found_err}"
        );

        db.write_conn()
            .execute_batch("DROP TABLE job_attachments;")?;
        let db_err = db
            .delete_job_attachment("any-id")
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

    #[test]
    fn test_update_job_pipeline_rejects_system_and_duplicate_stage_ids() -> Result<()> {
        use crate::models::NewClient;

        let db = Database::open_in_memory()?;
        let client = db.create_client(&NewClient {
            name: "Acme".into(),
            website: None,
            contact_name: None,
            contact_email: None,
            contact_phone: None,
            fee_percentage: None,
            notes: None,
        })?;
        let job = db.create_job(&NewJob {
            client_id: client.id,
            title: "Engineer".into(),
            department: None,
            location: None,
            employment_type: None,
            salary_min: None,
            salary_max: None,
            currency: None,
            fee_percentage: None,
            save_fee_as_client_default: None,
            status: None,
            description: None,
            pipeline_stages: None,
            save_as_client_default: None,
        })?;

        let stages = db.list_stages_for_job(&job.id)?;
        let applied = stages
            .iter()
            .find(|s| s.stage_type == StageType::Applied)
            .unwrap();
        let hired = stages
            .iter()
            .find(|s| s.stage_type == StageType::Hired)
            .unwrap();
        let rejected = stages
            .iter()
            .find(|s| s.stage_type == StageType::Rejected)
            .unwrap();
        let screening = stages
            .iter()
            .find(|s| s.stage_type == StageType::Screening)
            .unwrap();

        for sys_stage in [applied, hired, rejected] {
            let err = db
                .update_job_pipeline(
                    &job.id,
                    &UpdateJobPipeline {
                        stages: vec![UpdatePipelineStageInput {
                            id: Some(sys_stage.id.clone()),
                            name: "Mutated".into(),
                            stage_type: StageType::Screening,
                        }],
                        delete_stage_migrations: vec![],
                        save_as_client_default: false,
                    },
                )
                .expect_err("mutating system stage as middle stage should fail");
            assert!(
                err.to_string().contains("system stage"),
                "unexpected error for {:?}: {err}",
                sys_stage.stage_type
            );
        }

        let dup_err = db
            .update_job_pipeline(
                &job.id,
                &UpdateJobPipeline {
                    stages: vec![
                        UpdatePipelineStageInput {
                            id: Some(screening.id.clone()),
                            name: "First".into(),
                            stage_type: StageType::Screening,
                        },
                        UpdatePipelineStageInput {
                            id: Some(screening.id.clone()),
                            name: "Second".into(),
                            stage_type: StageType::Interview,
                        },
                    ],
                    delete_stage_migrations: vec![],
                    save_as_client_default: false,
                },
            )
            .expect_err("duplicate stage ids should fail");
        assert!(
            dup_err.to_string().contains("Duplicate pipeline stage id"),
            "unexpected duplicate error: {dup_err}"
        );

        let after = db.list_stages_for_job(&job.id)?;
        assert_eq!(after.len(), stages.len());
        assert_eq!(
            after
                .iter()
                .find(|s| s.id == applied.id)
                .unwrap()
                .stage_type,
            StageType::Applied
        );
        assert_eq!(
            after.iter().find(|s| s.id == hired.id).unwrap().stage_type,
            StageType::Hired
        );
        assert_eq!(
            after
                .iter()
                .find(|s| s.id == rejected.id)
                .unwrap()
                .stage_type,
            StageType::Rejected
        );

        Ok(())
    }
}
