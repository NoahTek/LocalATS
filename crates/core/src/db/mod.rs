use std::path::Path;
use std::sync::{Arc, Mutex};
use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};

use crate::get_app_data_dir;

use crate::models::{
    CandidateBoardCard, CandidateNote, CandidatePoolEntry, CandidateProfile, CandidateResume,
    CandidateSource, TagRecord,
    Client, ClientNote, EmploymentType, Job, JobApplication, JobNote, JobStatus,
    NewCandidateProfile, NewClient, NewJob, NewJobApplication, NewPipelineStage, PipelineStage,
    PipelineStageTemplate, StageType, SubmissionDetail, UpdateCandidateProfile, UpdateClient,
    UpdateJob, UpdateJobPipeline, UpdatePipelineStageInput,
};
use crate::services::resume::normalize_for_search;
use crate::services::skills::{
    normalize_tag_list_with_aliases, CustomSkillAlias, SkillCategory, SkillTaxonomy,
};

pub const DEFAULT_SCHEMA: &str = include_str!("schema.sql");

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn new(conn: Connection) -> Result<Self> {
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.init_schema()?;
        Ok(db)
    }

    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path.as_ref())
            .with_context(|| format!("Failed to open SQLite database at {:?}", path.as_ref()))?;
        Self::new(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()
            .context("Failed to open in-memory SQLite database")?;
        Self::new(conn)
    }

    pub fn open_default() -> Result<Self> {
        let mut dir = get_app_data_dir();
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("Failed to create application data directory at {:?}", dir))?;
        dir.push("local_ats.db");
        Self::open(dir)
    }

    pub fn init_schema(&self) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        // PRAGMA journal_mode returns a row (e.g. "wal" or "memory"), so consume via query_row.
        let _ = conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()));
        conn.execute("PRAGMA foreign_keys = ON", [])?;
        conn.execute("PRAGMA synchronous = NORMAL", [])?;

        conn.execute_batch(DEFAULT_SCHEMA)
            .context("Failed to execute initial database schema")?;

        // Safe migration for existing databases created before parse_method existed
        let _ = conn.execute(
            "ALTER TABLE candidate_resumes ADD COLUMN parse_method TEXT NOT NULL DEFAULT 'digital'",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE clients ADD COLUMN default_pipeline_stages TEXT",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE jobs ADD COLUMN fee_percentage REAL",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE candidate_profiles ADD COLUMN source_id INTEGER REFERENCES candidate_sources(id)",
            [],
        );
        let _ = conn.execute(
            "ALTER TABLE candidate_notes ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0",
            [],
        );
        // Backfill any existing candidate_profiles.source strings into candidate_sources and link source_id
        let _ = conn.execute(
            r#"
            INSERT OR IGNORE INTO candidate_sources (key, label, is_default)
            SELECT DISTINCT source, source, 0
            FROM candidate_profiles
            WHERE source IS NOT NULL AND TRIM(source) != ''
            "#,
            [],
        );
        let _ = conn.execute(
            r#"
            UPDATE candidate_profiles
            SET source_id = (
                SELECT id FROM candidate_sources WHERE candidate_sources.key = candidate_profiles.source
            )
            WHERE source_id IS NULL
            "#,
            [],
        );

        // Ensure existing rows in candidate_search_fts use normalized search tokens
        let ids: Vec<i64> = {
            let mut stmt = conn.prepare("SELECT id FROM candidate_profiles")?;
            let rows = stmt.query_map([], |row| row.get::<_, i64>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for cid in ids {
            Self::sync_candidate_fts_conn(&conn, cid)?;
            Self::sync_candidate_tags_from_profile_conn(&conn, cid)?;
        }
        Ok(())
    }

    fn sync_candidate_fts_conn(conn: &Connection, candidate_profile_id: i64) -> Result<()> {
        let row: Option<(String, String, Option<String>, Option<String>, Option<String>)> = conn
            .query_row(
                r#"
                SELECT first_name, last_name, email, current_title, tags
                FROM candidate_profiles WHERE id = ?1
                "#,
                params![candidate_profile_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;

        let Some((first_name, last_name, email, current_title, tags)) = row else {
            return Ok(());
        };

        let raw_resume_text: Option<String> = conn
            .query_row(
                r#"
                SELECT raw_text FROM candidate_resumes
                WHERE candidate_profile_id = ?1
                ORDER BY uploaded_at DESC, id DESC
                LIMIT 1
                "#,
                params![candidate_profile_id],
                |r| r.get(0),
            )
            .optional()?
            .flatten();

        let full_name = format!("{} {}", first_name, last_name).trim().to_string();
        let norm_title = normalize_for_search(current_title.as_deref().unwrap_or(""));
        let norm_tags = normalize_for_search(tags.as_deref().unwrap_or(""));
        let norm_resume = normalize_for_search(raw_resume_text.as_deref().unwrap_or(""));

        conn.execute(
            "DELETE FROM candidate_search_fts WHERE candidate_profile_id = ?1",
            params![candidate_profile_id],
        )?;
        conn.execute(
            r#"
            INSERT INTO candidate_search_fts (candidate_profile_id, full_name, email, current_title, tags, resume_text)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            "#,
            params![
                candidate_profile_id,
                full_name,
                email.unwrap_or_default(),
                norm_title,
                norm_tags,
                norm_resume,
            ],
        )?;
        Ok(())
    }

    // ─────────────────────────────────────────────────────────────
    // Client Methods
    // ─────────────────────────────────────────────────────────────

    pub fn create_client(&self, client: &NewClient) -> Result<Client> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO clients (name, website, contact_name, contact_email, contact_phone, fee_percentage, notes)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            "#,
            params![
                client.name,
                client.website,
                client.contact_name,
                client.contact_email,
                client.contact_phone,
                client.fee_percentage,
                client.notes,
            ],
        )?;

        let id = conn.last_insert_rowid();
        drop(conn);
        self.get_client(id)?
            .context("Newly created client not found")
    }

    pub fn get_client(&self, id: i64) -> Result<Option<Client>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, name, website, contact_name, contact_email, contact_phone,
                   fee_percentage, notes, default_pipeline_stages, status, created_at, updated_at
            FROM clients WHERE id = ?1
            "#,
        )?;

        let client = stmt.query_row(params![id], |row| {
            let default_stages_json: Option<String> = row.get(8)?;
            let default_pipeline_stages = default_stages_json
                .and_then(|s| serde_json::from_str(&s).ok());
            Ok(Client {
                id: row.get(0)?,
                name: row.get(1)?,
                website: row.get(2)?,
                contact_name: row.get(3)?,
                contact_email: row.get(4)?,
                contact_phone: row.get(5)?,
                fee_percentage: row.get(6)?,
                notes: row.get(7)?,
                default_pipeline_stages,
                status: row.get(9)?,
                created_at: row.get(10)?,
                updated_at: row.get(11)?,
            })
        }).optional()?;

        Ok(client)
    }

    pub fn list_clients(&self) -> Result<Vec<Client>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, name, website, contact_name, contact_email, contact_phone,
                   fee_percentage, notes, default_pipeline_stages, status, created_at, updated_at
            FROM clients
            WHERE status = 'active'
            ORDER BY name ASC
            "#,
        )?;

        let clients = stmt.query_map([], |row| {
            let default_stages_json: Option<String> = row.get(8)?;
            let default_pipeline_stages = default_stages_json
                .and_then(|s| serde_json::from_str(&s).ok());
            Ok(Client {
                id: row.get(0)?,
                name: row.get(1)?,
                website: row.get(2)?,
                contact_name: row.get(3)?,
                contact_email: row.get(4)?,
                contact_phone: row.get(5)?,
                fee_percentage: row.get(6)?,
                notes: row.get(7)?,
                default_pipeline_stages,
                status: row.get(9)?,
                created_at: row.get(10)?,
                updated_at: row.get(11)?,
            })
        })?.collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(clients)
    }

    pub fn list_archived_clients(&self) -> Result<Vec<Client>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, name, website, contact_name, contact_email, contact_phone,
                   fee_percentage, notes, default_pipeline_stages, status, created_at, updated_at
            FROM clients
            WHERE status = 'archived'
            ORDER BY name ASC
            "#,
        )?;

        let clients = stmt.query_map([], |row| {
            let default_stages_json: Option<String> = row.get(8)?;
            let default_pipeline_stages = default_stages_json
                .and_then(|s| serde_json::from_str(&s).ok());
            Ok(Client {
                id: row.get(0)?,
                name: row.get(1)?,
                website: row.get(2)?,
                contact_name: row.get(3)?,
                contact_email: row.get(4)?,
                contact_phone: row.get(5)?,
                fee_percentage: row.get(6)?,
                notes: row.get(7)?,
                default_pipeline_stages,
                status: row.get(9)?,
                created_at: row.get(10)?,
                updated_at: row.get(11)?,
            })
        })?.collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(clients)
    }

    pub fn update_client(&self, id: i64, patch: &UpdateClient) -> Result<Client> {
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            r#"
            UPDATE clients
            SET name = ?1,
                website = ?2,
                contact_name = ?3,
                contact_email = ?4,
                contact_phone = ?5,
                fee_percentage = ?6,
                notes = ?7,
                status = COALESCE(?8, status),
                updated_at = CURRENT_TIMESTAMP
            WHERE id = ?9
            "#,
            params![
                patch.name.trim(),
                patch.website,
                patch.contact_name,
                patch.contact_email,
                patch.contact_phone,
                patch.fee_percentage,
                patch.notes,
                patch.status,
                id,
            ],
        )?;

        if affected == 0 {
            anyhow::bail!("Client {} not found", id);
        }

        drop(conn);
        self.get_client(id)?
            .context("Updated client not found")
    }

    pub fn delete_client(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute("DELETE FROM clients WHERE id = ?1", params![id])?;
        if affected == 0 {
            anyhow::bail!("Client {} not found", id);
        }
        Ok(())
    }

    // ─────────────────────────────────────────────────────────────
    // Job Methods
    // ─────────────────────────────────────────────────────────────

    pub fn create_job(&self, job: &NewJob) -> Result<Job> {
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let mut conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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

    // ─────────────────────────────────────────────────────────────
    // Candidate Profile & Talent Pool Methods
    // ─────────────────────────────────────────────────────────────

    pub fn create_candidate_profile(&self, p: &NewCandidateProfile) -> Result<CandidateProfile> {
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
        let file_path: String = conn
            .query_row(
                "SELECT file_path FROM candidate_resumes WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .map_err(|_| anyhow::anyhow!("Candidate resume {} not found", id))?;

        conn.execute("DELETE FROM candidate_resumes WHERE id = ?1", params![id])?;
        Ok(file_path)
    }

    pub fn list_candidate_sources(&self) -> Result<Vec<CandidateSource>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT id, key, label, is_default, created_at FROM candidate_sources ORDER BY is_default DESC, label ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(CandidateSource {
                id: row.get(0)?,
                key: row.get(1)?,
                label: row.get(2)?,
                is_default: row.get::<_, i64>(3)? != 0,
                created_at: row.get(4)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn create_candidate_source(&self, label: &str) -> Result<CandidateSource> {
        let trimmed = label.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Source label cannot be empty");
        }
        let key: String = trimmed
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>()
            .split('_')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("_");
        if key.is_empty() {
            anyhow::bail!("Source label must contain alphanumeric characters");
        }

        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO candidate_sources (key, label, is_default) VALUES (?1, ?2, 0)",
            params![key, trimmed],
        )?;
        let id = conn.last_insert_rowid();
        let source = conn.query_row(
            "SELECT id, key, label, is_default, created_at FROM candidate_sources WHERE id = ?1",
            params![id],
            |row| {
                Ok(CandidateSource {
                    id: row.get(0)?,
                    key: row.get(1)?,
                    label: row.get(2)?,
                    is_default: row.get::<_, i64>(3)? != 0,
                    created_at: row.get(4)?,
                })
            },
        )?;
        Ok(source)
    }

    pub fn update_candidate_source(&self, id: i64, label: &str) -> Result<CandidateSource> {
        let trimmed = label.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Source label cannot be empty");
        }
        let new_key: String = trimmed
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect::<String>()
            .split('_')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("_");
        if new_key.is_empty() {
            anyhow::bail!("Source label must contain alphanumeric characters");
        }

        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let old_key: String = tx
            .query_row(
                "SELECT key FROM candidate_sources WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .with_context(|| format!("Candidate source {} not found", id))?;

        tx.execute(
            "UPDATE candidate_sources SET key = ?1, label = ?2 WHERE id = ?3",
            params![new_key, trimmed, id],
        )?;
        if old_key != new_key {
            tx.execute(
                "UPDATE candidate_profiles SET source = ?1 WHERE source_id = ?2 OR source = ?3",
                params![new_key, id, old_key],
            )?;
        }
        let updated = tx.query_row(
            "SELECT id, key, label, is_default, created_at FROM candidate_sources WHERE id = ?1",
            params![id],
            |row| {
                Ok(CandidateSource {
                    id: row.get(0)?,
                    key: row.get(1)?,
                    label: row.get(2)?,
                    is_default: row.get::<_, i64>(3)? != 0,
                    created_at: row.get(4)?,
                })
            },
        )?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn delete_candidate_source(&self, id: i64) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let key: String = tx
            .query_row(
                "SELECT key FROM candidate_sources WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .with_context(|| format!("Candidate source {} not found", id))?;
        if key == "direct" {
            anyhow::bail!("The default 'Direct' source cannot be deleted");
        }
        let direct_id: Option<i64> = tx
            .query_row(
                "SELECT id FROM candidate_sources WHERE key = 'direct'",
                [],
                |row| row.get(0),
            )
            .ok();
        tx.execute(
            "UPDATE candidate_profiles SET source_id = ?1, source = 'direct' WHERE source_id = ?2 OR source = ?3",
            params![direct_id, id, key],
        )?;
        tx.execute("DELETE FROM candidate_sources WHERE id = ?1", params![id])?;
        tx.commit()?;
        Ok(())
    }

    fn sync_candidate_tags_from_profile_conn(conn: &Connection, candidate_id: i64) -> Result<()> {
        let tags_raw: Option<String> = conn
            .query_row(
                "SELECT tags FROM candidate_profiles WHERE id = ?1",
                params![candidate_id],
                |row| row.get(0),
            )
            .ok()
            .flatten();

        conn.execute(
            "DELETE FROM candidate_tags WHERE candidate_profile_id = ?1",
            params![candidate_id],
        )?;

        if let Some(raw) = tags_raw {
            for part in raw.split(',') {
                let tag_name = part.trim();
                if tag_name.is_empty() {
                    continue;
                }
                conn.execute(
                    "INSERT OR IGNORE INTO tags (name) VALUES (?1)",
                    params![tag_name],
                )?;
                if let Ok(tag_id) = conn.query_row(
                    "SELECT id FROM tags WHERE name = ?1 COLLATE NOCASE",
                    params![tag_name],
                    |row| row.get::<_, i64>(0),
                ) {
                    conn.execute(
                        "INSERT OR IGNORE INTO candidate_tags (candidate_profile_id, tag_id) VALUES (?1, ?2)",
                        params![candidate_id, tag_id],
                    )?;
                }
            }
        }
        Ok(())
    }

    fn rebuild_candidate_tags_csv_conn(conn: &Connection, candidate_id: i64) -> Result<()> {
        let mut stmt = conn.prepare(
            r#"
            SELECT t.name
            FROM candidate_tags ct
            JOIN tags t ON t.id = ct.tag_id
            WHERE ct.candidate_profile_id = ?1
            ORDER BY t.name COLLATE NOCASE ASC
            "#,
        )?;
        let names: Vec<String> = stmt
            .query_map(params![candidate_id], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);

        let csv: Option<String> = if names.is_empty() {
            None
        } else {
            Some(names.join(", "))
        };
        conn.execute(
            "UPDATE candidate_profiles SET tags = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
            params![csv, candidate_id],
        )?;
        Self::sync_candidate_fts_conn(conn, candidate_id)?;
        Ok(())
    }

    pub fn list_tags(&self) -> Result<Vec<TagRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT t.id, t.name, COUNT(ct.candidate_profile_id) AS candidate_count, t.created_at
            FROM tags t
            LEFT JOIN candidate_tags ct ON ct.tag_id = t.id
            GROUP BY t.id
            ORDER BY candidate_count DESC, t.name COLLATE NOCASE ASC
            "#,
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(TagRecord {
                id: row.get(0)?,
                name: row.get(1)?,
                candidate_count: row.get(2)?,
                created_at: row.get(3)?,
            })
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(Into::into)
    }

    pub fn create_tag(&self, name: &str) -> Result<TagRecord> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Tag name cannot be empty");
        }
        let conn = self.conn.lock().unwrap();
        conn.execute("INSERT INTO tags (name) VALUES (?1)", params![trimmed])?;
        let id = conn.last_insert_rowid();
        let tag = conn.query_row(
            "SELECT id, name, 0, created_at FROM tags WHERE id = ?1",
            params![id],
            |row| {
                Ok(TagRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    candidate_count: row.get(2)?,
                    created_at: row.get(3)?,
                })
            },
        )?;
        Ok(tag)
    }

    pub fn update_tag(&self, id: i64, name: &str) -> Result<TagRecord> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            anyhow::bail!("Tag name cannot be empty");
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let affected = tx.execute(
            "UPDATE tags SET name = ?1 WHERE id = ?2",
            params![trimmed, id],
        )?;
        if affected == 0 {
            anyhow::bail!("Tag {} not found", id);
        }

        let candidate_ids: Vec<i64> = {
            let mut stmt = tx.prepare(
                "SELECT candidate_profile_id FROM candidate_tags WHERE tag_id = ?1",
            )?;
            let rows = stmt.query_map(params![id], |row| row.get::<_, i64>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for cid in candidate_ids {
            Self::rebuild_candidate_tags_csv_conn(&tx, cid)?;
        }

        let updated = tx.query_row(
            r#"
            SELECT t.id, t.name, COUNT(ct.candidate_profile_id) AS candidate_count, t.created_at
            FROM tags t
            LEFT JOIN candidate_tags ct ON ct.tag_id = t.id
            WHERE t.id = ?1
            GROUP BY t.id
            "#,
            params![id],
            |row| {
                Ok(TagRecord {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    candidate_count: row.get(2)?,
                    created_at: row.get(3)?,
                })
            },
        )?;
        tx.commit()?;
        Ok(updated)
    }

    pub fn delete_tag(&self, id: i64) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let candidate_ids: Vec<i64> = {
            let mut stmt = tx.prepare(
                "SELECT candidate_profile_id FROM candidate_tags WHERE tag_id = ?1",
            )?;
            let rows = stmt.query_map(params![id], |row| row.get::<_, i64>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let affected = tx.execute("DELETE FROM tags WHERE id = ?1", params![id])?;
        if affected == 0 {
            anyhow::bail!("Tag {} not found", id);
        }
        for cid in candidate_ids {
            Self::rebuild_candidate_tags_csv_conn(&tx, cid)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_candidate_profile(&self, id: i64) -> Result<Option<CandidateProfile>> {
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();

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
        let mut conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let mut conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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
        let conn = self.conn.lock().unwrap();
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

    pub fn add_note(
        &self,
        candidate_profile_id: i64,
        job_application_id: Option<i64>,
        content: &str,
        pinned: bool,
    ) -> Result<CandidateNote> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO candidate_notes (candidate_profile_id, job_application_id, content, pinned)
            VALUES (?1, ?2, ?3, ?4)
            "#,
            params![candidate_profile_id, job_application_id, content, pinned as i64],
        )?;

        let id = conn.last_insert_rowid();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, candidate_profile_id, job_application_id, content, pinned, created_at
            FROM candidate_notes WHERE id = ?1
            "#,
        )?;

        let note = stmt.query_row(params![id], |row| {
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
        note_id: i64,
        content: &str,
        job_application_id: Option<i64>,
        pinned: bool,
    ) -> Result<CandidateNote> {
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "UPDATE candidate_notes SET content = ?1, job_application_id = ?2, pinned = ?3 WHERE id = ?4",
            params![content, job_application_id, pinned as i64, note_id],
        )?;
        if affected == 0 {
            anyhow::bail!("Note {} not found", note_id);
        }

        let mut stmt = conn.prepare(
            r#"
            SELECT id, candidate_profile_id, job_application_id, content, pinned, created_at
            FROM candidate_notes WHERE id = ?1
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

    pub fn delete_note(&self, note_id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute("DELETE FROM candidate_notes WHERE id = ?1", params![note_id])?;
        if affected == 0 {
            anyhow::bail!("Note {} not found", note_id);
        }
        Ok(())
    }

    pub fn list_notes_for_candidate(&self, candidate_profile_id: i64) -> Result<Vec<CandidateNote>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, candidate_profile_id, job_application_id, content, pinned, created_at
            FROM candidate_notes
            WHERE candidate_profile_id = ?1
            ORDER BY pinned DESC, created_at DESC
            "#,
        )?;

        let notes = stmt.query_map(params![candidate_profile_id], |row| {
            Ok(CandidateNote {
                id: row.get(0)?,
                candidate_profile_id: row.get(1)?,
                job_application_id: row.get(2)?,
                content: row.get(3)?,
                pinned: row.get::<_, i64>(4)? != 0,
                created_at: row.get(5)?,
            })
        })?.collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(notes)
    }

    fn insert_entity_note(
        &self,
        table: &str,
        fk_col: &str,
        entity_id: i64,
        content: &str,
    ) -> Result<(i64, i64, String, chrono::DateTime<chrono::Utc>)> {
        let conn = self.conn.lock().unwrap();
        let insert_sql = format!("INSERT INTO {table} ({fk_col}, content) VALUES (?1, ?2)");
        conn.execute(&insert_sql, params![entity_id, content])?;
        let id = conn.last_insert_rowid();
        let select_sql = format!("SELECT id, {fk_col}, content, created_at FROM {table} WHERE id = ?1");
        let mut stmt = conn.prepare(&select_sql)?;
        let row = stmt.query_row(params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(row)
    }

    fn update_entity_note(
        &self,
        table: &str,
        fk_col: &str,
        note_id: i64,
        content: &str,
    ) -> Result<(i64, i64, String, chrono::DateTime<chrono::Utc>)> {
        let conn = self.conn.lock().unwrap();
        let update_sql = format!("UPDATE {table} SET content = ?1 WHERE id = ?2");
        let affected = conn.execute(&update_sql, params![content, note_id])?;
        if affected == 0 {
            anyhow::bail!("Note {} not found", note_id);
        }
        let select_sql = format!("SELECT id, {fk_col}, content, created_at FROM {table} WHERE id = ?1");
        let mut stmt = conn.prepare(&select_sql)?;
        let row = stmt.query_row(params![note_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(row)
    }

    fn delete_entity_note(&self, table: &str, note_id: i64) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let delete_sql = format!("DELETE FROM {table} WHERE id = ?1");
        let affected = conn.execute(&delete_sql, params![note_id])?;
        if affected == 0 {
            anyhow::bail!("Note {} not found", note_id);
        }
        Ok(())
    }

    fn list_entity_notes(
        &self,
        table: &str,
        fk_col: &str,
        entity_id: i64,
    ) -> Result<Vec<(i64, i64, String, chrono::DateTime<chrono::Utc>)>> {
        let conn = self.conn.lock().unwrap();
        let select_sql = format!(
            "SELECT id, {fk_col}, content, created_at FROM {table} WHERE {fk_col} = ?1 ORDER BY created_at DESC, id DESC"
        );
        let mut stmt = conn.prepare(&select_sql)?;
        let rows = stmt
            .query_map(params![entity_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn add_client_note(&self, client_id: i64, content: &str) -> Result<ClientNote> {
        let (id, client_id, content, created_at) =
            self.insert_entity_note("client_notes", "client_id", client_id, content)?;
        Ok(ClientNote { id, client_id, content, created_at })
    }

    pub fn update_client_note(&self, note_id: i64, content: &str) -> Result<ClientNote> {
        let (id, client_id, content, created_at) =
            self.update_entity_note("client_notes", "client_id", note_id, content)?;
        Ok(ClientNote { id, client_id, content, created_at })
    }

    pub fn delete_client_note(&self, note_id: i64) -> Result<()> {
        self.delete_entity_note("client_notes", note_id)
    }

    pub fn list_client_notes(&self, client_id: i64) -> Result<Vec<ClientNote>> {
        let rows = self.list_entity_notes("client_notes", "client_id", client_id)?;
        Ok(rows
            .into_iter()
            .map(|(id, client_id, content, created_at)| ClientNote {
                id,
                client_id,
                content,
                created_at,
            })
            .collect())
    }

    pub fn add_job_note(&self, job_id: i64, content: &str) -> Result<JobNote> {
        let (id, job_id, content, created_at) =
            self.insert_entity_note("job_notes", "job_id", job_id, content)?;
        Ok(JobNote { id, job_id, content, created_at })
    }

    pub fn update_job_note(&self, note_id: i64, content: &str) -> Result<JobNote> {
        let (id, job_id, content, created_at) =
            self.update_entity_note("job_notes", "job_id", note_id, content)?;
        Ok(JobNote { id, job_id, content, created_at })
    }

    pub fn delete_job_note(&self, note_id: i64) -> Result<()> {
        self.delete_entity_note("job_notes", note_id)
    }

    pub fn list_job_notes(&self, job_id: i64) -> Result<Vec<JobNote>> {
        let rows = self.list_entity_notes("job_notes", "job_id", job_id)?;
        Ok(rows
            .into_iter()
            .map(|(id, job_id, content, created_at)| JobNote {
                id,
                job_id,
                content,
                created_at,
            })
            .collect())
    }

    // ─────────────────────────────────────────────────────────────
    // Full-Text Search (FTS5)
    // ─────────────────────────────────────────────────────────────

fn build_fts_query(raw: &str) -> Option<String> {
    let mut parts = Vec::new();
    let mut rest = raw.trim();

    while !rest.is_empty() {
        if let Some(after_open) = rest.strip_prefix('"') {
            if let Some(close_idx) = after_open.find('"') {
                let phrase_raw = &after_open[..close_idx];
                let norm = normalize_for_search(phrase_raw)
                    .chars()
                    .map(|c| if c.is_alphanumeric() || c == ' ' || c == '_' { c } else { ' ' })
                    .collect::<String>()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                if !norm.is_empty() {
                    parts.push(format!("\"{norm}\""));
                }
                rest = after_open[close_idx + 1..].trim_start();
                continue;
            }
            // Unclosed quote: treat the remainder as unquoted tokens so the loop always advances
            rest = after_open.trim_start();
            continue;
        }

        let next_quote = rest.find('"').unwrap_or(rest.len());
        let unquoted = &rest[..next_quote];
        let norm = normalize_for_search(unquoted)
            .chars()
            .map(|c| if c.is_alphanumeric() || c == ' ' || c == '_' { c } else { ' ' })
            .collect::<String>();
        for tok in norm.split_whitespace() {
            parts.push(format!("{tok}*"));
        }
        rest = rest[next_quote..].trim_start();
    }

    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" "))
    }
}

    pub fn search_candidates_fts(&self, query: &str, limit: usize) -> Result<Vec<CandidateProfile>> {
        let Some(fts_query) = Self::build_fts_query(query) else {
            return self.list_candidate_profiles(None);
        };

        let conn = self.conn.lock().unwrap();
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
        let normalized = normalize_for_search(query);
        let cleaned: String = normalized
            .trim()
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

        let conn = self.conn.lock().unwrap();

        if cleaned.is_empty() {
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
        }

        let fts_query = Self::build_fts_query(query).unwrap_or_default();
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

    /// Read a persisted application setting by key.
    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        let val = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(val)
    }

    /// Persist an application setting key-value pair.
    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Update extracted raw_text and parse_method for a stored resume (triggers FTS5 sync).
    pub fn update_resume_raw_text(
        &self,
        resume_id: i64,
        raw_text: &str,
        parse_method: &str,
    ) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE candidate_resumes SET raw_text = ?1, parse_method = ?2 WHERE id = ?3",
            params![raw_text, parse_method, resume_id],
        )?;
        Ok(())
    }

    /// Update parse_method for a stored resume.
    pub fn update_resume_parse_method(&self, resume_id: i64, parse_method: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE candidate_resumes SET parse_method = ?1 WHERE id = ?2",
            params![parse_method, resume_id],
        )?;
        Ok(())
    }

    // ─────────────────────────────────────────────────────────────
    // Custom Skill Aliases & Re-tagging
    // ─────────────────────────────────────────────────────────────

    /// Insert or update a custom recruiter-defined skill alias.
    pub fn upsert_skill_alias(
        &self,
        surface_form: &str,
        canonical_name: &str,
        category: SkillCategory,
    ) -> Result<()> {
        let sf = surface_form.trim().to_lowercase();
        let canonical = canonical_name.trim();
        if sf.is_empty() || canonical.is_empty() {
            anyhow::bail!("surface_form and canonical_name must not be empty");
        }
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO skill_aliases (surface_form, canonical_name, category)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(surface_form) DO UPDATE SET
                 canonical_name = excluded.canonical_name,
                 category = excluded.category",
            params![sf, canonical, category.as_str()],
        )?;
        Ok(())
    }

    /// List all custom skill aliases ordered by surface_form.
    pub fn list_skill_aliases(&self) -> Result<Vec<CustomSkillAlias>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT surface_form, canonical_name, category
             FROM skill_aliases
             ORDER BY surface_form ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let cat_str: String = row.get(2)?;
            Ok(CustomSkillAlias {
                surface_form: row.get(0)?,
                canonical_name: row.get(1)?,
                category: SkillCategory::from_str_lossy(&cat_str),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Delete a custom skill alias by its surface form.
    pub fn delete_skill_alias(&self, surface_form: &str) -> Result<bool> {
        let sf = surface_form.trim().to_lowercase();
        let conn = self.conn.lock().unwrap();
        let affected = conn.execute(
            "DELETE FROM skill_aliases WHERE surface_form = ?1",
            params![sf],
        )?;
        Ok(affected > 0)
    }

    /// Re-extracts normalized skill tags from each candidate's latest resume
    /// (preserving and normalizing any existing manual tags) and refreshes FTS5.
    /// Returns the number of candidate profiles updated.
    pub fn retag_all_candidates(&self) -> Result<usize> {
        let aliases = self.list_skill_aliases()?;
        let conn = self.conn.lock().unwrap();

        let rows: Vec<(i64, Option<String>, Option<String>, Option<String>, Option<String>)> = {
            let mut stmt = conn.prepare(
                r#"
                SELECT cp.id, cp.tags, cp.current_title, cp.current_company, (
                    SELECT cr.raw_text FROM candidate_resumes cr
                    WHERE cr.candidate_profile_id = cp.id
                    ORDER BY cr.uploaded_at DESC, cr.id DESC
                    LIMIT 1
                ) AS latest_text
                FROM candidate_profiles cp
                "#,
            )?;
            let mapped = stmt.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()?
        };

        let taxonomy = SkillTaxonomy::global();
        let mut updated = 0usize;

        for (cid, existing_tags, existing_title, existing_company, raw_text) in rows {
            let mut merged = Vec::new();
            let mut seen = std::collections::HashSet::new();
            let mut new_title = existing_title.clone();
            let mut new_company = existing_company.clone();

            if let Some(text) = raw_text.as_deref() {
                for tag in taxonomy.extract_skills_with_aliases(text, &aliases) {
                    if seen.insert(tag.to_lowercase()) {
                        merged.push(tag);
                    }
                }
                let parsed = crate::services::resume::parse_candidate_metadata_with_aliases(
                    text,
                    "",
                    &aliases,
                );
                new_title = parsed.current_title;
                new_company = parsed.current_company;
            } else if let Some(existing) = existing_tags.as_deref() {
                for tag in normalize_tag_list_with_aliases(existing, &aliases) {
                    if seen.insert(tag.to_lowercase()) {
                        merged.push(tag);
                    }
                }
            }

            let new_tags = if merged.is_empty() {
                None
            } else {
                Some(merged.join(", "))
            };

            if new_tags != existing_tags
                || new_title != existing_title
                || new_company != existing_company
            {
                conn.execute(
                    "UPDATE candidate_profiles
                     SET tags = ?1, current_title = ?2, current_company = ?3, updated_at = CURRENT_TIMESTAMP
                     WHERE id = ?4",
                    params![new_tags, new_title, new_company, cid],
                )?;
                Self::sync_candidate_fts_conn(&conn, cid)?;
                updated += 1;
            }
        }

        Ok(updated)
    }
}
