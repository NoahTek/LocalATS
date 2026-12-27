use localats_core::models::{
    CandidateBoardCard, Job, JobApplication, NewJobApplication, PipelineStage,
    PipelineStageTemplate, StageDeleteMigration, UpdateJobPipeline, UpdatePipelineStageInput,
};
use localats_core::services::ats::JobBoardData;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::common::{
    define_delete_response, ApplicationStatusDto, MiddleStageTypeDto, StageTypeDto,
};
use super::jobs::JobSummaryDto;
use super::notes::CandidateNoteDto;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PipelineStageTemplateDto {
    pub name: String,
    pub stage_type: MiddleStageTypeDto,
}

impl From<PipelineStageTemplateDto> for PipelineStageTemplate {
    fn from(v: PipelineStageTemplateDto) -> Self {
        Self {
            name: v.name,
            stage_type: v.stage_type.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PipelineStageTemplateViewDto {
    pub name: String,
    pub stage_type: StageTypeDto,
}

impl From<PipelineStageTemplate> for PipelineStageTemplateViewDto {
    fn from(v: PipelineStageTemplate) -> Self {
        Self {
            name: v.name,
            stage_type: v.stage_type.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PipelineStageDto {
    pub id: String,
    pub job_id: String,
    pub name: String,
    pub position: i32,
    pub stage_type: StageTypeDto,
    pub created_at: String,
    pub updated_at: String,
}

impl From<PipelineStage> for PipelineStageDto {
    fn from(v: PipelineStage) -> Self {
        Self {
            id: v.id,
            job_id: v.job_id,
            name: v.name,
            position: v.position,
            stage_type: v.stage_type.into(),
            created_at: v.created_at.to_rfc3339(),
            updated_at: v.updated_at.to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CandidateBoardCardDto {
    pub application_id: String,
    pub candidate_profile_id: String,
    pub full_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub current_company: Option<String>,
    pub current_title: Option<String>,
    pub tags: Option<String>,
    pub rating: Option<i32>,
    pub stage_id: String,
    pub stage_position: i32,
    pub applied_at: String,
    pub days_in_stage: i64,
    pub notes: Vec<CandidateNoteDto>,
}

impl From<CandidateBoardCard> for CandidateBoardCardDto {
    fn from(v: CandidateBoardCard) -> Self {
        Self {
            application_id: v.application_id,
            candidate_profile_id: v.candidate_profile_id,
            full_name: v.full_name,
            email: v.email,
            phone: v.phone,
            current_company: v.current_company,
            current_title: v.current_title,
            tags: v.tags,
            rating: v.rating,
            stage_id: v.stage_id,
            stage_position: v.stage_position,
            applied_at: v.applied_at.to_rfc3339(),
            days_in_stage: v.days_in_stage,
            notes: v.notes.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct JobApplicationDto {
    pub id: String,
    pub job_id: String,
    pub candidate_profile_id: String,
    pub current_stage_id: Option<String>,
    pub stage_position: i32,
    pub rating: Option<i32>,
    pub status: String,
    pub applied_at: String,
    pub updated_at: String,
}

impl From<JobApplication> for JobApplicationDto {
    fn from(v: JobApplication) -> Self {
        Self {
            id: v.id,
            job_id: v.job_id,
            candidate_profile_id: v.candidate_profile_id,
            current_stage_id: v.current_stage_id,
            stage_position: v.stage_position,
            rating: v.rating,
            status: v.status,
            applied_at: v.applied_at.to_rfc3339(),
            updated_at: v.updated_at.to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetJobBoardRequest {
    #[schemars(description = "Target job ID.")]
    pub job_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetJobBoardResponse {
    pub job: JobSummaryDto,
    pub stages: Vec<PipelineStageDto>,
    pub cards: Vec<CandidateBoardCardDto>,
}

impl GetJobBoardResponse {
    pub fn from_core(job: &Job, board: JobBoardData) -> Self {
        Self {
            job: JobSummaryDto::from_job(job, false),
            stages: board.stages.into_iter().map(Into::into).collect(),
            cards: board.cards.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdatePipelineStageInputDto {
    pub id: Option<String>,
    pub name: String,
    pub stage_type: MiddleStageTypeDto,
}

impl From<UpdatePipelineStageInputDto> for UpdatePipelineStageInput {
    fn from(r: UpdatePipelineStageInputDto) -> Self {
        Self {
            id: r.id,
            name: r.name,
            stage_type: r.stage_type.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StageDeleteMigrationDto {
    pub stage_id: String,
    pub move_to_stage_id: Option<String>,
}

impl From<StageDeleteMigrationDto> for StageDeleteMigration {
    fn from(r: StageDeleteMigrationDto) -> Self {
        Self {
            stage_id: r.stage_id,
            move_to_stage_id: r.move_to_stage_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateJobPipelineRequest {
    pub job_id: String,
    pub stages: Vec<UpdatePipelineStageInputDto>,
    #[serde(default)]
    pub delete_stage_migrations: Vec<StageDeleteMigrationDto>,
    pub save_as_client_default: Option<bool>,
}

impl From<UpdateJobPipelineRequest> for UpdateJobPipeline {
    fn from(r: UpdateJobPipelineRequest) -> Self {
        Self {
            stages: r.stages.into_iter().map(Into::into).collect(),
            delete_stage_migrations: r
                .delete_stage_migrations
                .into_iter()
                .map(Into::into)
                .collect(),
            save_as_client_default: r.save_as_client_default.unwrap_or(false),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct UpdateJobPipelineResponse {
    pub job_id: String,
    pub stages: Vec<PipelineStageDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubmitCandidateToJobRequest {
    pub job_id: String,
    pub candidate_profile_id: String,
    pub current_stage_id: Option<String>,
    pub stage_position: Option<i32>,
    #[schemars(description = "Optional star rating (1..=5).")]
    pub rating: Option<i32>,
    pub status: Option<ApplicationStatusDto>,
}

impl From<SubmitCandidateToJobRequest> for NewJobApplication {
    fn from(r: SubmitCandidateToJobRequest) -> Self {
        Self {
            job_id: r.job_id,
            candidate_profile_id: r.candidate_profile_id,
            current_stage_id: r.current_stage_id,
            stage_position: r.stage_position,
            rating: r.rating,
            status: r.status.map(|s| s.as_str().to_string()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveCandidateStageRequest {
    pub application_id: String,
    pub target_stage_id: String,
    #[schemars(description = "Zero-based position in the target stage (default 0).")]
    pub new_position: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MoveCandidateStageResponse {
    pub application_id: String,
    pub target_stage_id: String,
    pub new_position: i32,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateApplicationRatingRequest {
    pub application_id: String,
    #[schemars(description = "Rating from 1 to 5, or null to clear the rating.")]
    pub rating: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct UpdateApplicationRatingResponse {
    pub application_id: String,
    pub rating: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateApplicationStatusRequest {
    pub application_id: String,
    pub status: ApplicationStatusDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct UpdateApplicationStatusResponse {
    pub application_id: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteJobApplicationRequest {
    pub application_id: String,
}

define_delete_response!(DeleteApplicationResponse, deleted_application_id);
