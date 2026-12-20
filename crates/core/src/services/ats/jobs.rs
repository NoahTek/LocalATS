use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::{map_db_err, merge_opt_copy, merge_opt_text, AtsError};
use crate::db::Database;
use crate::models::calendar::deserialize_double_option;
use crate::models::{
    CandidateBoardCard, EmploymentType, Job, JobStatus, NewJob, PipelineStage, UpdateJob,
    UpdateJobPipeline,
};
use crate::services::job_attachments;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PatchJob {
    pub client_id: Option<i64>,
    pub title: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub department: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub location: Option<Option<String>>,
    pub employment_type: Option<EmploymentType>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub salary_min: Option<Option<f64>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub salary_max: Option<Option<f64>>,
    pub currency: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub fee_percentage: Option<Option<f64>>,
    pub save_fee_as_client_default: Option<bool>,
    pub status: Option<JobStatus>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub description: Option<Option<String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct JobBoardData {
    pub stages: Vec<PipelineStage>,
    pub cards: Vec<CandidateBoardCard>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OverviewData {
    pub jobs: Vec<Job>,
    pub boards: HashMap<i64, JobBoardData>,
}

/// Fetch a job's board stages and cards, returning an error if the job does not exist.
pub fn get_job_board(db: &Database, job_id: i64) -> Result<JobBoardData, AtsError> {
    if db.get_job(job_id).map_err(map_db_err)?.is_none() {
        return Err(AtsError::NotFound(format!("Job {job_id} not found")));
    }
    let stages = db.list_stages_for_job(job_id).map_err(map_db_err)?;
    let cards = db.list_board_cards_for_job(job_id).map_err(map_db_err)?;
    Ok(JobBoardData { stages, cards })
}

/// Fetch all jobs and board data for up to 24 open jobs in a batched query.
pub fn get_overview_data(db: &Database) -> Result<OverviewData, AtsError> {
    let jobs = db.list_jobs(None).map_err(map_db_err)?;
    let open_job_ids: Vec<i64> = jobs
        .iter()
        .filter(|j| j.status == JobStatus::Open)
        .take(24)
        .map(|j| j.id)
        .collect();

    let mut stages_by_job = db.list_stages_for_jobs(&open_job_ids).map_err(map_db_err)?;
    let mut cards_by_job = db
        .list_board_cards_for_jobs(&open_job_ids)
        .map_err(map_db_err)?;

    let mut boards = HashMap::with_capacity(open_job_ids.len());
    for job_id in open_job_ids {
        boards.insert(
            job_id,
            JobBoardData {
                stages: stages_by_job.remove(&job_id).unwrap_or_default(),
                cards: cards_by_job.remove(&job_id).unwrap_or_default(),
            },
        );
    }
    Ok(OverviewData { jobs, boards })
}

/// Normalize and update a job requisition.
pub fn update_job(db: &Database, job_id: i64, mut job: UpdateJob) -> Result<Job, AtsError> {
    job.title = job.title.trim().to_string();
    if job.title.is_empty() {
        return Err(AtsError::Validation(
            "Job title cannot be empty.".to_string(),
        ));
    }
    job.currency = job
        .currency
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    db.update_job(job_id, &job).map_err(map_db_err)
}

/// Delete a job requisition, cascade-delete its stages and applications, and clean up managed job description files.
pub fn delete_job(db: &Database, job_id: i64) -> Result<(), AtsError> {
    let paths = db.delete_job(job_id).map_err(map_db_err)?;
    job_attachments::delete_stored_job_files(&paths);
    Ok(())
}

/// Delete a single job attachment and clean up its managed file on disk.
pub fn delete_job_attachment(db: &Database, attachment_id: i64) -> Result<(), AtsError> {
    let path = db
        .delete_job_attachment(attachment_id)
        .map_err(map_db_err)?;
    job_attachments::delete_stored_job_files(&[path]);
    Ok(())
}

/// Partially update a job requisition, preserving omitted fields and clearing `Some(None)` nullable fields.
pub fn patch_job(db: &Database, job_id: i64, patch: PatchJob) -> Result<Job, AtsError> {
    db.patch_job_tx(
        job_id,
        |existing| {
            let existing =
                existing.ok_or_else(|| AtsError::NotFound(format!("Job {job_id} not found")))?;

            let title = match patch.title {
                Some(t) => {
                    let trimmed = t.trim();
                    if trimmed.is_empty() {
                        return Err(AtsError::Validation(
                            "Job title cannot be empty.".to_string(),
                        ));
                    }
                    trimmed.to_string()
                }
                None => existing.title,
            };

            let currency = match patch.currency {
                Some(c) => {
                    let trimmed = c.trim();
                    if trimmed.is_empty() {
                        return Err(AtsError::Validation(
                            "Currency cannot be empty.".to_string(),
                        ));
                    }
                    Some(trimmed.to_string())
                }
                None => Some(existing.currency),
            };

            Ok(UpdateJob {
                client_id: Some(patch.client_id.unwrap_or(existing.client_id)),
                title,
                department: merge_opt_text(existing.department, patch.department),
                location: merge_opt_text(existing.location, patch.location),
                employment_type: Some(patch.employment_type.unwrap_or(existing.employment_type)),
                salary_min: merge_opt_copy(existing.salary_min, patch.salary_min),
                salary_max: merge_opt_copy(existing.salary_max, patch.salary_max),
                currency,
                fee_percentage: merge_opt_copy(existing.fee_percentage, patch.fee_percentage),
                save_fee_as_client_default: patch.save_fee_as_client_default,
                status: Some(patch.status.unwrap_or(existing.status)),
                description: merge_opt_text(existing.description, patch.description),
            })
        },
        map_db_err,
    )
}

pub fn list_jobs(
    db: &Database,
    client_id: Option<i64>,
    status_filter: Option<&str>,
) -> Result<Vec<Job>, AtsError> {
    match status_filter
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        None | Some("active") => db.list_jobs(client_id).map_err(map_db_err),
        Some("archived") => db.list_archived_jobs(client_id).map_err(map_db_err),
        Some("all") => {
            let mut jobs = db.list_jobs(client_id).map_err(map_db_err)?;
            jobs.extend(db.list_archived_jobs(client_id).map_err(map_db_err)?);
            Ok(jobs)
        }
        Some(status @ ("open" | "closed" | "draft")) => {
            let jobs = db.list_jobs(client_id).map_err(map_db_err)?;
            Ok(jobs
                .into_iter()
                .filter(|j| j.status.to_string() == status)
                .collect())
        }
        Some(other) => Err(AtsError::Validation(format!(
            "Invalid job status filter: {other}"
        ))),
    }
}

pub fn get_job(db: &Database, job_id: i64) -> Result<Job, AtsError> {
    db.get_job(job_id)
        .map_err(map_db_err)?
        .ok_or_else(|| AtsError::NotFound(format!("Job {job_id} not found")))
}

pub fn create_job(db: &Database, mut job: NewJob) -> Result<Job, AtsError> {
    job.title = job.title.trim().to_string();
    if job.title.is_empty() {
        return Err(AtsError::Validation(
            "Job title cannot be empty.".to_string(),
        ));
    }
    if db.get_client(job.client_id).map_err(map_db_err)?.is_none() {
        return Err(AtsError::NotFound(format!(
            "Client {} not found",
            job.client_id
        )));
    }
    db.create_job(&job).map_err(map_db_err)
}

pub fn update_job_pipeline(
    db: &Database,
    job_id: i64,
    pipeline: UpdateJobPipeline,
) -> Result<Vec<PipelineStage>, AtsError> {
    db.update_job_pipeline(job_id, &pipeline)
        .map_err(map_db_err)
}
