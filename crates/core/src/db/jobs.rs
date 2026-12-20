use std::collections::HashMap;

use anyhow::{Context, Result};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension};

use crate::models::{
    EmploymentType, Job, JobAttachment, JobStatus, NewJob, NewPipelineStage, PipelineStage,
    PipelineStageTemplate, StageType, UpdateJob, UpdateJobPipeline, UpdatePipelineStageInput,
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
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let employment_type = job.employment_type.clone().unwrap_or_default().to_string();
        let status = job.status.clone().unwrap_or_default().to_string();
        let currency = job.currency.clone().unwrap_or_else(|| "INR".to_string());

        let effective_fee: Option<f64> = if job.fee_percentage.is_some() {
            job.fee_percentage
        } else {
            tx.query_row(
                "SELECT fee_percentage FROM clients WHERE id = ?1",
                params![job.client_id],
                |row| row.get(0),
            )
            .optional()?
            .flatten()
        };

        tx.execute(
            r#"
            INSERT INTO jobs (client_id, title, department, location, employment_type, salary_min, salary_max, currency, fee_percentage, status, description)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
            "#,
            params![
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
            ],
        )?;

        if job.save_fee_as_client_default == Some(true) {
            tx.execute(
                "UPDATE clients SET fee_percentage = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                params![effective_fee, job.client_id],
            )?;
        }

        let job_id = tx.last_insert_rowid();

        // Determine middle stages: custom -> company default -> system default
        let middle_stages: Vec<PipelineStageTemplate> = if let Some(ref custom) = job.pipeline_stages {
            custom
                .iter()
                .filter(|s| !matches!(s.stage_type, StageType::Applied | StageType::Hired | StageType::Rejected))
                .cloned()
                .collect()
        } else {
            let client_default_json: Option<String> = tx
                .query_row(
                    "SELECT default_pipeline_stages FROM clients WHERE id = ?1",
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
            "INSERT INTO pipeline_stages (job_id, name, position, stage_type) VALUES (?1, ?2, ?3, ?4)",
            params![job_id, "Applied", 0i32, "applied"],
        )?;

        for (idx, stage) in middle_stages.iter().enumerate() {
            tx.execute(
                "INSERT INTO pipeline_stages (job_id, name, position, stage_type) VALUES (?1, ?2, ?3, ?4)",
                params![job_id, stage.name, (idx + 1) as i32, stage.stage_type.to_string()],
            )?;
        }

        let end_pos = (middle_stages.len() + 1) as i32;
        tx.execute(
            "INSERT INTO pipeline_stages (job_id, name, position, stage_type) VALUES (?1, ?2, ?3, ?4)",
            params![job_id, "Hired", end_pos, "hired"],
        )?;
        tx.execute(
            "INSERT INTO pipeline_stages (job_id, name, position, stage_type) VALUES (?1, ?2, ?3, ?4)",
            params![job_id, "Rejected", end_pos + 1, "rejected"],
        )?;

        if job.save_as_client_default == Some(true) {
            let json = serde_json::to_string(&middle_stages)?;
            tx.execute(
                "UPDATE clients SET default_pipeline_stages = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                params![json, job.client_id],
            )?;
        }

        let created = Self::get_job_conn(&tx, job_id)?
            .context("Newly created job not found")?;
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

    pub(super) fn get_job_conn(conn: &Connection, id: i64) -> Result<Option<Job>> {
        let sql = format!("SELECT {JOB_COLS} FROM jobs WHERE id = ?1");
        let mut stmt = conn.prepare(&sql)?;
        let job = stmt.query_row(params![id], Self::map_job_row).optional()?;
        Ok(job)
    }

    pub fn get_job(&self, id: i64) -> Result<Option<Job>> {
        let conn = self.read_conn();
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
        client_id: Option<i64>,
        status_clause: &str,
    ) -> Result<Vec<Job>> {
        let conn = self.read_conn();
        let mut jobs = Vec::new();

        if let Some(cid) = client_id {
            let sql = format!(
                "SELECT {JOB_COLS} FROM jobs WHERE client_id = ?1 AND {status_clause} ORDER BY created_at DESC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![cid], Self::map_job_row)?;
            for j in rows {
                jobs.push(j?);
            }
        } else {
            let sql = format!(
                "SELECT {JOB_COLS} FROM jobs WHERE {status_clause} ORDER BY created_at DESC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], Self::map_job_row)?;
            for j in rows {
                jobs.push(j?);
            }
        }

        Ok(jobs)
    }

    pub fn list_jobs(&self, client_id: Option<i64>) -> Result<Vec<Job>> {
        self.query_jobs_by_status_clause(client_id, "status != 'archived'")
    }

    pub fn list_archived_jobs(&self, client_id: Option<i64>) -> Result<Vec<Job>> {
        self.query_jobs_by_status_clause(client_id, "status = 'archived'")
    }

    pub(super) fn update_job_conn(tx: &Connection, id: i64, patch: &UpdateJob) -> Result<Job> {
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
                updated_at = CURRENT_TIMESTAMP
            WHERE id = ?12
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
                id,
            ],
        )?;

        if affected == 0 {
            anyhow::bail!("Job {} not found", id);
        }

        if patch.save_fee_as_client_default == Some(true) {
            let cid: i64 = tx.query_row(
                "SELECT client_id FROM jobs WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )?;
            tx.execute(
                "UPDATE clients SET fee_percentage = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                params![patch.fee_percentage, cid],
            )?;
        }

        Self::get_job_conn(tx, id)?.context("Updated job not found")
    }

    pub fn update_job(&self, id: i64, patch: &UpdateJob) -> Result<Job> {
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let updated = Self::update_job_conn(&tx, id, patch)?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn delete_job(&self, id: i64) -> Result<Vec<String>> {
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let attachment_paths: Vec<String> = {
            let mut stmt =
                tx.prepare("SELECT file_path FROM job_attachments WHERE job_id = ?1")?;
            let paths = stmt
                .query_map(params![id], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            paths
        };
        let affected = tx.execute("DELETE FROM jobs WHERE id = ?1", params![id])?;
        if affected == 0 {
            anyhow::bail!("Job {} not found", id);
        }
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
        job_id: i64,
        file_name: &str,
        file_path: &str,
        file_size: Option<i64>,
        mime_type: Option<&str>,
    ) -> Result<JobAttachment> {
        let conn = self.write_conn();
        conn.execute(
            r#"
            INSERT INTO job_attachments (job_id, file_name, file_path, file_size, mime_type)
            VALUES (?1, ?2, ?3, ?4, ?5)
            "#,
            params![job_id, file_name, file_path, file_size, mime_type],
        )?;

        let id = conn.last_insert_rowid();
        let sql = format!("SELECT {JOB_ATTACHMENT_COLS} FROM job_attachments WHERE id = ?1");
        let mut stmt = conn.prepare(&sql)?;
        let attachment = stmt.query_row(params![id], Self::map_job_attachment_row)?;
        Ok(attachment)
    }

    pub fn list_job_attachments(&self, job_id: i64) -> Result<Vec<JobAttachment>> {
        let conn = self.read_conn();
        let sql = format!(
            "SELECT {JOB_ATTACHMENT_COLS} FROM job_attachments WHERE job_id = ?1 ORDER BY uploaded_at DESC, id DESC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let attachments = stmt
            .query_map(params![job_id], Self::map_job_attachment_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(attachments)
    }

    pub fn get_job_attachment(&self, attachment_id: i64) -> Result<Option<JobAttachment>> {
        let conn = self.read_conn();
        let sql = format!("SELECT {JOB_ATTACHMENT_COLS} FROM job_attachments WHERE id = ?1");
        let mut stmt = conn.prepare(&sql)?;
        let attachment = stmt
            .query_row(params![attachment_id], Self::map_job_attachment_row)
            .optional()?;
        Ok(attachment)
    }

    pub fn delete_job_attachment(&self, attachment_id: i64) -> Result<String> {
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;
        let file_path: String = tx
            .query_row(
                "SELECT file_path FROM job_attachments WHERE id = ?1",
                params![attachment_id],
                |row| row.get(0),
            )
            .map_err(|_| anyhow::anyhow!("Job attachment {} not found", attachment_id))?;

        tx.execute(
            "DELETE FROM job_attachments WHERE id = ?1",
            params![attachment_id],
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

    pub fn list_stages_for_job(&self, job_id: i64) -> Result<Vec<PipelineStage>> {
        let conn = self.read_conn();
        let sql = format!(
            "SELECT {PIPELINE_STAGE_COLS} FROM pipeline_stages WHERE job_id = ?1 ORDER BY position ASC"
        );
        let mut stmt = conn.prepare(&sql)?;

        let stages = stmt
            .query_map(params![job_id], Self::map_pipeline_stage_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(stages)
    }

    pub fn list_stages_for_jobs(&self, job_ids: &[i64]) -> Result<HashMap<i64, Vec<PipelineStage>>> {
        if job_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let placeholders = (1..=job_ids.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT {PIPELINE_STAGE_COLS} FROM pipeline_stages WHERE job_id IN ({placeholders}) ORDER BY job_id ASC, position ASC"
        );
        let conn = self.read_conn();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(params_from_iter(job_ids.iter().copied()), Self::map_pipeline_stage_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut grouped: HashMap<i64, Vec<PipelineStage>> = HashMap::new();
        for stage in rows {
            grouped.entry(stage.job_id).or_default().push(stage);
        }
        Ok(grouped)
    }

    pub fn update_job_pipeline(
        &self,
        job_id: i64,
        req: &UpdateJobPipeline,
    ) -> Result<Vec<PipelineStage>> {
        let mut conn = self.write_conn();
        let tx = conn.transaction()?;

        let client_id: i64 = tx
            .query_row(
                "SELECT client_id FROM jobs WHERE id = ?1",
                params![job_id],
                |row| row.get(0),
            )
            .context("Job not found")?;

        // Load existing stages for this job
        let existing: Vec<(i64, String)> = {
            let mut stmt = tx.prepare(
                "SELECT id, stage_type FROM pipeline_stages WHERE job_id = ?1 ORDER BY position ASC",
            )?;
            let rows = stmt
                .query_map(params![job_id], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };

        let applied_id = existing
            .iter()
            .find(|(_, t)| t == "applied")
            .map(|(id, _)| *id)
            .context("Applied stage missing for job")?;
        let hired_id = existing
            .iter()
            .find(|(_, t)| t == "hired")
            .map(|(id, _)| *id)
            .context("Hired stage missing for job")?;
        let rejected_id = existing
            .iter()
            .find(|(_, t)| t == "rejected")
            .map(|(id, _)| *id)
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

        let existing_types: HashMap<i64, &str> = existing
            .iter()
            .map(|(id, t)| (*id, t.as_str()))
            .collect();

        let kept_ids: std::collections::HashSet<i64> =
            middle_inputs.iter().filter_map(|s| s.id).collect();

        let deleted_ids: std::collections::HashSet<i64> = existing
            .iter()
            .filter(|(id, stage_type)| {
                stage_type != "applied"
                    && stage_type != "hired"
                    && stage_type != "rejected"
                    && !kept_ids.contains(id)
            })
            .map(|(id, _)| *id)
            .collect();

        // Validate every migration target belongs to this job and is not being deleted
        for migration in &req.delete_stage_migrations {
            if let Some(target_id) = migration.move_to_stage_id {
                if !existing_types.contains_key(&target_id) {
                    anyhow::bail!(
                        "Invalid migration target stage {}: does not belong to job {}",
                        target_id,
                        job_id
                    );
                }
                if deleted_ids.contains(&target_id) {
                    anyhow::bail!(
                        "Invalid migration target stage {}: cannot migrate candidates to a deleted stage",
                        target_id
                    );
                }
            }
        }

        // Delete removed middle stages, migrating any candidates first
        for stage_id in &deleted_ids {
            let target_id = req
                .delete_stage_migrations
                .iter()
                .find(|m| m.stage_id == *stage_id)
                .and_then(|m| m.move_to_stage_id)
                .unwrap_or(applied_id);
            let target_stage_type = existing_types.get(&target_id).copied().unwrap_or("applied");

            if matches!(target_stage_type, "hired" | "rejected") {
                tx.execute(
                    r#"
                    UPDATE job_applications
                    SET current_stage_id = ?1,
                        status = CASE WHEN status = 'withdrawn' THEN status ELSE ?2 END,
                        updated_at = CURRENT_TIMESTAMP
                    WHERE current_stage_id = ?3 AND job_id = ?4
                    "#,
                    params![target_id, target_stage_type, stage_id, job_id],
                )?;
            } else {
                tx.execute(
                    r#"
                    UPDATE job_applications
                    SET current_stage_id = ?1,
                        updated_at = CURRENT_TIMESTAMP
                    WHERE current_stage_id = ?2 AND job_id = ?3
                    "#,
                    params![target_id, stage_id, job_id],
                )?;
            }

            tx.execute(
                "DELETE FROM pipeline_stages WHERE id = ?1 AND job_id = ?2",
                params![stage_id, job_id],
            )?;
        }

        // Shift remaining stages to negative temporary offsets to avoid UNIQUE(job_id, position) collisions
        tx.execute(
            "UPDATE pipeline_stages SET position = -position - 10000 WHERE job_id = ?1",
            params![job_id],
        )?;

        // Update or insert middle stages
        tx.execute(
            "UPDATE pipeline_stages SET position = 0, updated_at = CURRENT_TIMESTAMP WHERE id = ?1",
            params![applied_id],
        )?;

        for (idx, stage) in middle_inputs.iter().enumerate() {
            let pos = (idx + 1) as i32;
            let trimmed = stage.name.trim();
            let name = if trimmed.is_empty() {
                format!("{:?}", stage.stage_type)
            } else {
                trimmed.to_string()
            };
            if let Some(id) = stage.id {
                let affected = tx.execute(
                    "UPDATE pipeline_stages SET name = ?1, stage_type = ?2, position = ?3, updated_at = CURRENT_TIMESTAMP WHERE id = ?4 AND job_id = ?5",
                    params![name, stage.stage_type.to_string(), pos, id, job_id],
                )?;
                if affected != 1 {
                    anyhow::bail!("Pipeline stage {} not found for job {}", id, job_id);
                }
            } else {
                tx.execute(
                    "INSERT INTO pipeline_stages (job_id, name, position, stage_type) VALUES (?1, ?2, ?3, ?4)",
                    params![job_id, name, pos, stage.stage_type.to_string()],
                )?;
            }
        }

        let end_pos = (middle_inputs.len() + 1) as i32;
        tx.execute(
            "UPDATE pipeline_stages SET position = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
            params![end_pos, hired_id],
        )?;
        tx.execute(
            "UPDATE pipeline_stages SET position = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
            params![end_pos + 1, rejected_id],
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
            tx.execute(
                "UPDATE clients SET default_pipeline_stages = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                params![json, client_id],
            )?;
        }

        tx.commit()?;
        drop(conn);
        self.list_stages_for_job(job_id)
    }

    pub fn create_stage(&self, stage: &NewPipelineStage) -> Result<PipelineStage> {
        let conn = self.write_conn();
        conn.execute(
            r#"
            INSERT INTO pipeline_stages (job_id, name, position, stage_type)
            VALUES (?1, ?2, ?3, ?4)
            "#,
            params![
                stage.job_id,
                stage.name,
                stage.position,
                stage.stage_type.to_string(),
            ],
        )?;

        let id = conn.last_insert_rowid();
        let sql = format!("SELECT {PIPELINE_STAGE_COLS} FROM pipeline_stages WHERE id = ?1");
        let mut stmt = conn.prepare(&sql)?;
        let s = stmt.query_row(params![id], Self::map_pipeline_stage_row)?;

        Ok(s)
    }
}
