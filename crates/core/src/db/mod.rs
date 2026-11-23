use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};

use crate::models::{
    CandidateBoardCard, CandidateNote, CandidateProfile, CandidateResume, Client,
    EmploymentType, Job, JobApplication, JobStatus, NewCandidateProfile, NewClient,
    NewJob, NewJobApplication, NewPipelineStage, PipelineStage, StageType,
    SubmissionDetail,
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
        let mut dir = dirs::data_local_dir()
            .or_else(dirs::data_dir)
            .unwrap_or_else(|| PathBuf::from("./data"));
        dir.push("LocalATS");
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
                   fee_percentage, notes, status, created_at, updated_at
            FROM clients WHERE id = ?1
            "#,
        )?;

        let client = stmt.query_row(params![id], |row| {
            Ok(Client {
                id: row.get(0)?,
                name: row.get(1)?,
                website: row.get(2)?,
                contact_name: row.get(3)?,
                contact_email: row.get(4)?,
                contact_phone: row.get(5)?,
                fee_percentage: row.get(6)?,
                notes: row.get(7)?,
                status: row.get(8)?,
                created_at: row.get(9)?,
                updated_at: row.get(10)?,
            })
        }).optional()?;

        Ok(client)
    }

    pub fn list_clients(&self) -> Result<Vec<Client>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, name, website, contact_name, contact_email, contact_phone,
                   fee_percentage, notes, status, created_at, updated_at
            FROM clients
            WHERE status = 'active'
            ORDER BY name ASC
            "#,
        )?;

        let clients = stmt.query_map([], |row| {
            Ok(Client {
                id: row.get(0)?,
                name: row.get(1)?,
                website: row.get(2)?,
                contact_name: row.get(3)?,
                contact_email: row.get(4)?,
                contact_phone: row.get(5)?,
                fee_percentage: row.get(6)?,
                notes: row.get(7)?,
                status: row.get(8)?,
                created_at: row.get(9)?,
                updated_at: row.get(10)?,
            })
        })?.collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(clients)
    }

    // ─────────────────────────────────────────────────────────────
    // Job Methods
    // ─────────────────────────────────────────────────────────────

    pub fn create_job(&self, job: &NewJob) -> Result<Job> {
        let conn = self.conn.lock().unwrap();
        let employment_type = job.employment_type.clone().unwrap_or_default().to_string();
        let status = job.status.clone().unwrap_or_default().to_string();
        let currency = job.currency.clone().unwrap_or_else(|| "INR".to_string());

        conn.execute(
            r#"
            INSERT INTO jobs (client_id, title, department, location, employment_type, salary_min, salary_max, currency, status, description)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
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
                status,
                job.description,
            ],
        )?;

        let job_id = conn.last_insert_rowid();

        // Automatically provision default stages for the job
        let default_stages = [
            ("Applied", 0, "applied"),
            ("Screening", 1, "screening"),
            ("Client Interview", 2, "interview"),
            ("Shortlisted", 3, "shortlisted"),
            ("Offer", 4, "offer"),
            ("Hired", 5, "hired"),
            ("Rejected", 6, "rejected"),
        ];

        for (name, position, stage_type) in default_stages {
            conn.execute(
                r#"
                INSERT INTO pipeline_stages (job_id, name, position, stage_type)
                VALUES (?1, ?2, ?3, ?4)
                "#,
                params![job_id, name, position, stage_type],
            )?;
        }

        drop(conn);
        self.get_job(job_id)?
            .context("Newly created job not found")
    }

    pub fn get_job(&self, id: i64) -> Result<Option<Job>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, client_id, title, department, location, employment_type,
                   salary_min, salary_max, currency, status, description, created_at, updated_at
            FROM jobs WHERE id = ?1
            "#,
        )?;

        let job = stmt.query_row(params![id], |row| {
            let emp_str: String = row.get(5)?;
            let status_str: String = row.get(9)?;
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
                status: JobStatus::from(status_str.as_str()),
                description: row.get(10)?,
                created_at: row.get(11)?,
                updated_at: row.get(12)?,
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
                       salary_min, salary_max, currency, status, description, created_at, updated_at
                FROM jobs
                WHERE client_id = ?1
                ORDER BY created_at DESC
                "#,
            )?;
            let rows = stmt.query_map(params![cid], |row| {
                let emp_str: String = row.get(5)?;
                let status_str: String = row.get(9)?;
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
                    status: JobStatus::from(status_str.as_str()),
                    description: row.get(10)?,
                    created_at: row.get(11)?,
                    updated_at: row.get(12)?,
                })
            })?;
            for j in rows {
                jobs.push(j?);
            }
        } else {
            let mut stmt = conn.prepare(
                r#"
                SELECT id, client_id, title, department, location, employment_type,
                       salary_min, salary_max, currency, status, description, created_at, updated_at
                FROM jobs
                ORDER BY created_at DESC
                "#,
            )?;
            let rows = stmt.query_map([], |row| {
                let emp_str: String = row.get(5)?;
                let status_str: String = row.get(9)?;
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
                    status: JobStatus::from(status_str.as_str()),
                    description: row.get(10)?,
                    created_at: row.get(11)?,
                    updated_at: row.get(12)?,
                })
            })?;
            for j in rows {
                jobs.push(j?);
            }
        }

        Ok(jobs)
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

        conn.execute(
            r#"
            INSERT INTO candidate_profiles (first_name, last_name, email, phone, linkedin_url, current_company, current_title, source, tags, notes)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            "#,
            params![
                p.first_name,
                p.last_name,
                p.email,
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
        drop(conn);
        self.get_candidate_profile(id)?
            .context("Newly created candidate profile not found")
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
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            UPDATE job_applications
            SET current_stage_id = ?1,
                stage_position = ?2,
                updated_at = CURRENT_TIMESTAMP
            WHERE id = ?3
            "#,
            params![target_stage_id, new_position, application_id],
        )?;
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
            WHERE a.job_id = ?1 AND a.status = 'active' AND a.current_stage_id IS NOT NULL
            ORDER BY a.stage_position ASC, a.updated_at DESC
            "#,
        )?;

        let cards = stmt.query_map(params![job_id], |row| {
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
            })
        })?.collect::<rusqlite::Result<Vec<_>>>()?;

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
        let mut stmt = conn.prepare(
            r#"
            SELECT id, candidate_profile_id, file_name, file_path, file_size, raw_text, uploaded_at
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
                uploaded_at: row.get(6)?,
            })
        })?;

        Ok(resume)
    }

    pub fn list_resumes_for_candidate(&self, candidate_profile_id: i64) -> Result<Vec<CandidateResume>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, candidate_profile_id, file_name, file_path, file_size, raw_text, uploaded_at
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
                uploaded_at: row.get(6)?,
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
            SELECT id, candidate_profile_id, file_name, file_path, file_size, raw_text, uploaded_at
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
                    uploaded_at: row.get(6)?,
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
    ) -> Result<CandidateNote> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            r#"
            INSERT INTO candidate_notes (candidate_profile_id, job_application_id, content)
            VALUES (?1, ?2, ?3)
            "#,
            params![candidate_profile_id, job_application_id, content],
        )?;

        let id = conn.last_insert_rowid();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, candidate_profile_id, job_application_id, content, created_at
            FROM candidate_notes WHERE id = ?1
            "#,
        )?;

        let note = stmt.query_row(params![id], |row| {
            Ok(CandidateNote {
                id: row.get(0)?,
                candidate_profile_id: row.get(1)?,
                job_application_id: row.get(2)?,
                content: row.get(3)?,
                created_at: row.get(4)?,
            })
        })?;

        Ok(note)
    }

    pub fn list_notes_for_candidate(&self, candidate_profile_id: i64) -> Result<Vec<CandidateNote>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            r#"
            SELECT id, candidate_profile_id, job_application_id, content, created_at
            FROM candidate_notes
            WHERE candidate_profile_id = ?1
            ORDER BY created_at DESC
            "#,
        )?;

        let notes = stmt.query_map(params![candidate_profile_id], |row| {
            Ok(CandidateNote {
                id: row.get(0)?,
                candidate_profile_id: row.get(1)?,
                job_application_id: row.get(2)?,
                content: row.get(3)?,
                created_at: row.get(4)?,
            })
        })?.collect::<rusqlite::Result<Vec<_>>>()?;

        Ok(notes)
    }

    // ─────────────────────────────────────────────────────────────
    // Full-Text Search (FTS5)
    // ─────────────────────────────────────────────────────────────

    pub fn search_candidates_fts(&self, query: &str, limit: usize) -> Result<Vec<CandidateProfile>> {
        let conn = self.conn.lock().unwrap();
        let fts_query = format!("{}*", query.trim());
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
}
