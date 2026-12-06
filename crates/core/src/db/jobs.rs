use anyhow::{Context, Result};
use rusqlite::{params, OptionalExtension};

use crate::models::{
    EmploymentType, Job, JobStatus, NewJob, NewPipelineStage, PipelineStage,
    PipelineStageTemplate, StageType, UpdateJob, UpdateJobPipeline, UpdatePipelineStageInput,
};

use super::Database;

impl Database {
    // ─────────────────────────────────────────────────────────────
    // Job Methods
    // ─────────────────────────────────────────────────────────────

    pub fn create_job(&self, job: &NewJob) -> Result<Job> {
        let conn = self.write_conn();
        let employment_type = job.employment_type.clone().unwrap_or_default().to_string();
        let status = job.status.clone().unwrap_or_default().to_string();
        let currency = job.currency.clone().unwrap_or_else(|| "INR".to_string());

        let effective_fee: Option<f64> = if job.fee_percentage.is_some() {
            job.fee_percentage
        } else {
            conn.query_row(
                "SELECT fee_percentage FROM clients WHERE id = ?1",
                params![job.client_id],
                |row| row.get(0),
            )
            .optional()?
            .flatten()
        };

        conn.execute(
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
            conn.execute(
                "UPDATE clients SET fee_percentage = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                params![effective_fee, job.client_id],
            )?;
        }

        let job_id = conn.last_insert_rowid();

        // Determine middle stages: custom -> company default -> system default
        let middle_stages: Vec<PipelineStageTemplate> = if let Some(ref custom) = job.pipeline_stages {
            custom
                .iter()
                .filter(|s| !matches!(s.stage_type, StageType::Applied | StageType::Hired | StageType::Rejected))
                .cloned()
                .collect()
        } else {
            let client_default_json: Option<String> = conn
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
        conn.execute(
            "INSERT INTO pipeline_stages (job_id, name, position, stage_type) VALUES (?1, ?2, ?3, ?4)",
            params![job_id, "Applied", 0i32, "applied"],
        )?;

        for (idx, stage) in middle_stages.iter().enumerate() {
            conn.execute(
                "INSERT INTO pipeline_stages (job_id, name, position, stage_type) VALUES (?1, ?2, ?3, ?4)",
                params![job_id, stage.name, (idx + 1) as i32, stage.stage_type.to_string()],
            )?;
        }

        let end_pos = (middle_stages.len() + 1) as i32;
        conn.execute(
            "INSERT INTO pipeline_stages (job_id, name, position, stage_type) VALUES (?1, ?2, ?3, ?4)",
            params![job_id, "Hired", end_pos, "hired"],
        )?;
        conn.execute(
            "INSERT INTO pipeline_stages (job_id, name, position, stage_type) VALUES (?1, ?2, ?3, ?4)",
            params![job_id, "Rejected", end_pos + 1, "rejected"],
        )?;

        if job.save_as_client_default == Some(true) {
            let json = serde_json::to_string(&middle_stages)?;
            conn.execute(
                "UPDATE clients SET default_pipeline_stages = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                params![json, job.client_id],
            )?;
        }

        drop(conn);
        self.get_job(job_id)?
            .context("Newly created job not found")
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

    pub fn get_job(&self, id: i64) -> Result<Option<Job>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, client_id, title, department, location, employment_type,
                   salary_min, salary_max, currency, fee_percentage, status, description, created_at, updated_at
            FROM jobs WHERE id = ?1
            "#,
        )?;

        let job = stmt.query_row(params![id], |row| {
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
        }).optional()?;

        Ok(job)
    }

    pub fn list_jobs(&self, client_id: Option<i64>) -> Result<Vec<Job>> {
        let conn = self.read_conn();
        let mut jobs = Vec::new();

        if let Some(cid) = client_id {
            let mut stmt = conn.prepare(
                r#"
                SELECT id, client_id, title, department, location, employment_type,
                       salary_min, salary_max, currency, fee_percentage, status, description, created_at, updated_at
                FROM jobs
                WHERE client_id = ?1
                ORDER BY created_at DESC
                "#,
            )?;
            let rows = stmt.query_map(params![cid], |row| {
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
            })?;
            for j in rows {
                jobs.push(j?);
            }
        } else {
            let mut stmt = conn.prepare(
                r#"
                SELECT id, client_id, title, department, location, employment_type,
                       salary_min, salary_max, currency, fee_percentage, status, description, created_at, updated_at
                FROM jobs
                ORDER BY created_at DESC
                "#,
            )?;
            let rows = stmt.query_map([], |row| {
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
            })?;
            for j in rows {
                jobs.push(j?);
            }
        }

        Ok(jobs)
    }

    pub fn update_job(&self, id: i64, patch: &UpdateJob) -> Result<Job> {
        let conn = self.write_conn();
        let emp_type = patch.employment_type.as_ref().map(|e| e.to_string());
        let status = patch.status.as_ref().map(|s| s.to_string());

        let affected = conn.execute(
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
            let cid: i64 = conn.query_row(
                "SELECT client_id FROM jobs WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )?;
            conn.execute(
                "UPDATE clients SET fee_percentage = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                params![patch.fee_percentage, cid],
            )?;
        }

        drop(conn);
        self.get_job(id)?
            .context("Updated job not found")
    }

    pub fn delete_job(&self, id: i64) -> Result<()> {
        let conn = self.write_conn();
        let affected = conn.execute("DELETE FROM jobs WHERE id = ?1", params![id])?;
        if affected == 0 {
            anyhow::bail!("Job {} not found", id);
        }
        Ok(())
    }

    // ─────────────────────────────────────────────────────────────
    // Pipeline Stage Methods
    // ─────────────────────────────────────────────────────────────

    pub fn list_stages_for_job(&self, job_id: i64) -> Result<Vec<PipelineStage>> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, job_id, name, position, stage_type, created_at, updated_at
            FROM pipeline_stages
            WHERE job_id = ?1
            ORDER BY position ASC
            "#,
        )?;

        let stages = stmt.query_map(params![job_id], |row| {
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
        })?.collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(stages)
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

        let kept_ids: std::collections::HashSet<i64> =
            middle_inputs.iter().filter_map(|s| s.id).collect();

        // Delete removed middle stages, migrating any candidates first
        for (stage_id, stage_type) in &existing {
            if stage_type == "applied" || stage_type == "hired" || stage_type == "rejected" {
                continue;
            }
            if !kept_ids.contains(stage_id) {
                let target_id = req
                    .delete_stage_migrations
                    .iter()
                    .find(|m| m.stage_id == *stage_id)
                    .and_then(|m| m.move_to_stage_id)
                    .unwrap_or(applied_id);

                tx.execute(
                    "UPDATE job_applications SET current_stage_id = ?1, updated_at = CURRENT_TIMESTAMP WHERE current_stage_id = ?2",
                    params![target_id, stage_id],
                )?;

                tx.execute(
                    "DELETE FROM pipeline_stages WHERE id = ?1 AND job_id = ?2",
                    params![stage_id, job_id],
                )?;
            }
        }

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
                tx.execute(
                    "UPDATE pipeline_stages SET name = ?1, stage_type = ?2, position = ?3, updated_at = CURRENT_TIMESTAMP WHERE id = ?4 AND job_id = ?5",
                    params![name, stage.stage_type.to_string(), pos, id, job_id],
                )?;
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
        let mut stmt = conn.prepare(
            r#"
            SELECT id, job_id, name, position, stage_type, created_at, updated_at
            FROM pipeline_stages WHERE id = ?1
            "#,
        )?;

        let s = stmt.query_row(params![id], |row| {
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
        })?;

        Ok(s)
    }
}
