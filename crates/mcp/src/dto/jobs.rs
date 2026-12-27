use std::collections::{BTreeMap, HashMap};

use localats_core::models::{Job, NewJob};
use localats_core::services::ats::{JobBoardData, PatchJob};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::common::{
    define_delete_response, deserialize_double_option, deserialize_non_null_patch_option,
    paginate_vec, EmploymentTypeDto, JobStatusDto, JobStatusFilterDto, StageTypeDto,
};
use super::notes::JobNoteDto;
use super::pipeline::{CandidateBoardCardDto, PipelineStageDto, PipelineStageTemplateDto};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct JobDto {
    pub id: String,
    pub client_id: String,
    pub title: String,
    pub department: Option<String>,
    pub location: Option<String>,
    pub employment_type: EmploymentTypeDto,
    pub salary_min: Option<f64>,
    pub salary_max: Option<f64>,
    pub currency: String,
    pub fee_percentage: Option<f64>,
    pub status: JobStatusDto,
    pub description: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<Job> for JobDto {
    fn from(v: Job) -> Self {
        Self {
            id: v.id,
            client_id: v.client_id,
            title: v.title,
            department: v.department,
            location: v.location,
            employment_type: v.employment_type.into(),
            salary_min: v.salary_min,
            salary_max: v.salary_max,
            currency: v.currency,
            fee_percentage: v.fee_percentage,
            status: v.status.into(),
            description: v.description,
            created_at: v.created_at.to_rfc3339(),
            updated_at: v.updated_at.to_rfc3339(),
        }
    }
}

pub type JobSummaryDto = JobDto;

impl JobDto {
    pub fn from_job(job: &Job, include_description: bool) -> Self {
        Self {
            id: job.id.clone(),
            client_id: job.client_id.clone(),
            title: job.title.clone(),
            department: job.department.clone(),
            location: job.location.clone(),
            employment_type: job.employment_type.clone().into(),
            salary_min: job.salary_min,
            salary_max: job.salary_max,
            currency: job.currency.clone(),
            fee_percentage: job.fee_percentage,
            status: job.status.clone().into(),
            description: if include_description {
                job.description.clone()
            } else {
                None
            },
            created_at: job.created_at.to_rfc3339(),
            updated_at: job.updated_at.to_rfc3339(),
        }
    }
}

// ─────────────────────────────────────────────────────────────
// Discovery / Overview
// ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetOverviewRequest {
    #[schemars(description = "Optional client ID to filter jobs and boards.")]
    pub client_id: Option<String>,
    #[schemars(description = "Include archived jobs in the jobs list (default false).")]
    pub include_archived_jobs: Option<bool>,
    #[schemars(description = "Include full job description text (default false).")]
    pub include_descriptions: Option<bool>,
    #[schemars(description = "Include per-stage candidate cards in boards (default true).")]
    pub include_cards: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct OverviewStageDto {
    pub id: String,
    pub name: String,
    pub position: i32,
    pub stage_type: StageTypeDto,
    pub candidate_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct OverviewBoardDto {
    pub stages: Vec<OverviewStageDto>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cards: Option<Vec<CandidateBoardCardDto>>,
}

impl OverviewBoardDto {
    pub fn from_core(board: JobBoardData, include_cards: bool) -> Self {
        let mut counts_by_stage: HashMap<String, usize> = HashMap::new();
        for card in &board.cards {
            *counts_by_stage.entry(card.stage_id.clone()).or_insert(0) += 1;
        }
        let stages = board
            .stages
            .into_iter()
            .map(|s| OverviewStageDto {
                candidate_count: counts_by_stage.get(&s.id).copied().unwrap_or(0),
                id: s.id,
                name: s.name,
                position: s.position,
                stage_type: s.stage_type.into(),
            })
            .collect();
        let cards = if include_cards {
            Some(board.cards.into_iter().map(Into::into).collect())
        } else {
            None
        };
        Self { stages, cards }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetOverviewResponse {
    pub total_jobs: usize,
    pub open_jobs_with_boards: usize,
    pub jobs: Vec<JobSummaryDto>,
    pub boards: BTreeMap<String, OverviewBoardDto>,
}

// ─────────────────────────────────────────────────────────────
// Job CRUD
// ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListJobsRequest {
    pub client_id: Option<String>,
    #[schemars(description = "Job status filter (default 'non_archived').")]
    pub status: Option<JobStatusFilterDto>,
    #[schemars(description = "Include full job descriptions (default false).")]
    pub include_descriptions: Option<bool>,
    #[schemars(description = "Maximum jobs to return (default 100, range 1..=500).")]
    pub limit: Option<usize>,
    #[schemars(description = "Zero-based pagination offset (default 0).")]
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListJobsResponse {
    pub jobs: Vec<JobSummaryDto>,
    pub total_returned: usize,
    pub has_more: bool,
}

impl ListJobsResponse {
    pub fn from_page(
        jobs: Vec<Job>,
        include_descriptions: bool,
        limit: usize,
        offset: usize,
    ) -> Self {
        let (page, has_more) = paginate_vec(jobs, limit, offset);
        let projected: Vec<JobSummaryDto> = page
            .iter()
            .map(|j| JobSummaryDto::from_job(j, include_descriptions))
            .collect();
        let total_returned = projected.len();
        Self {
            jobs: projected,
            total_returned,
            has_more,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetJobRequest {
    pub job_id: String,
    #[schemars(description = "Include ordered pipeline stages (default true).")]
    pub include_stages: Option<bool>,
    #[schemars(description = "Include job notes (default true).")]
    pub include_notes: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetJobResponse {
    pub job: JobDto,
    pub stages: Option<Vec<PipelineStageDto>>,
    pub notes: Option<Vec<JobNoteDto>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateJobRequest {
    pub client_id: String,
    #[schemars(description = "Job title (required, non-empty).")]
    pub title: String,
    pub department: Option<String>,
    pub location: Option<String>,
    pub employment_type: Option<EmploymentTypeDto>,
    pub salary_min: Option<f64>,
    pub salary_max: Option<f64>,
    #[schemars(description = "ISO currency code (default 'INR').")]
    pub currency: Option<String>,
    pub fee_percentage: Option<f64>,
    pub save_fee_as_client_default: Option<bool>,
    pub status: Option<JobStatusDto>,
    pub description: Option<String>,
    #[schemars(description = "Optional custom middle pipeline stages.")]
    pub pipeline_stages: Option<Vec<PipelineStageTemplateDto>>,
    pub save_as_client_default: Option<bool>,
}

impl From<CreateJobRequest> for NewJob {
    fn from(r: CreateJobRequest) -> Self {
        Self {
            client_id: r.client_id,
            title: r.title,
            department: r.department,
            location: r.location,
            employment_type: r.employment_type.map(Into::into),
            salary_min: r.salary_min,
            salary_max: r.salary_max,
            currency: r.currency,
            fee_percentage: r.fee_percentage,
            save_fee_as_client_default: r.save_fee_as_client_default,
            status: r.status.map(Into::into),
            description: r.description,
            pipeline_stages: r
                .pipeline_stages
                .map(|stages| stages.into_iter().map(Into::into).collect()),
            save_as_client_default: r.save_as_client_default,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CreateJobResponse {
    pub job: JobDto,
    pub stages: Vec<PipelineStageDto>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateJobRequest {
    pub job_id: String,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    #[schemars(description = "Client ID (omit to keep; null not allowed).")]
    pub client_id: Option<String>,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    #[schemars(description = "Job title (omit to keep; null not allowed).")]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub department: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub location: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    pub employment_type: Option<EmploymentTypeDto>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub salary_min: Option<Option<f64>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub salary_max: Option<Option<f64>>,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    pub currency: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub fee_percentage: Option<Option<f64>>,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    pub save_fee_as_client_default: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    pub status: Option<JobStatusDto>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub description: Option<Option<String>>,
}

impl From<UpdateJobRequest> for PatchJob {
    fn from(r: UpdateJobRequest) -> Self {
        Self {
            client_id: r.client_id,
            title: r.title,
            department: r.department,
            location: r.location,
            employment_type: r.employment_type.map(Into::into),
            salary_min: r.salary_min,
            salary_max: r.salary_max,
            currency: r.currency,
            fee_percentage: r.fee_percentage,
            save_fee_as_client_default: r.save_fee_as_client_default,
            status: r.status.map(Into::into),
            description: r.description,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteJobRequest {
    pub job_id: String,
    #[schemars(
        description = "Must be true to confirm cascading deletion of pipeline stages, applications, job notes, and events."
    )]
    pub confirm: Option<bool>,
}

define_delete_response!(DeleteJobResponse, deleted_job_id);
