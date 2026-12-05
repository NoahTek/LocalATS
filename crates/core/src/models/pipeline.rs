use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum StageType {
    Applied,
    Screening,
    Interview,
    Shortlisted,
    Offer,
    Hired,
    Rejected,
}

impl Default for StageType {
    fn default() -> Self {
        StageType::Screening
    }
}

impl ToString for StageType {
    fn to_string(&self) -> String {
        match self {
            StageType::Applied => "applied".to_string(),
            StageType::Screening => "screening".to_string(),
            StageType::Interview => "interview".to_string(),
            StageType::Shortlisted => "shortlisted".to_string(),
            StageType::Offer => "offer".to_string(),
            StageType::Hired => "hired".to_string(),
            StageType::Rejected => "rejected".to_string(),
        }
    }
}

impl From<&str> for StageType {
    fn from(s: &str) -> Self {
        match s {
            "applied" => StageType::Applied,
            "interview" => StageType::Interview,
            "shortlisted" => StageType::Shortlisted,
            "offer" => StageType::Offer,
            "hired" => StageType::Hired,
            "rejected" => StageType::Rejected,
            _ => StageType::Screening,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PipelineStage {
    pub id: i64,
    pub job_id: i64,
    pub name: String,
    pub position: i32,
    pub stage_type: StageType,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewPipelineStage {
    pub job_id: i64,
    pub name: String,
    pub position: i32,
    pub stage_type: StageType,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PipelineStageTemplate {
    pub name: String,
    pub stage_type: StageType,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdatePipelineStageInput {
    pub id: Option<i64>,
    pub name: String,
    pub stage_type: StageType,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StageDeleteMigration {
    pub stage_id: i64,
    pub move_to_stage_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateJobPipeline {
    pub stages: Vec<UpdatePipelineStageInput>,
    #[serde(default)]
    pub delete_stage_migrations: Vec<StageDeleteMigration>,
    #[serde(default)]
    pub save_as_client_default: bool,
}
