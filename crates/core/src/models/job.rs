use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum EmploymentType {
    #[default]
    FullTime,
    Contract,
    PartTime,
    Internship,
}

impl std::fmt::Display for EmploymentType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            EmploymentType::FullTime => "full_time",
            EmploymentType::Contract => "contract",
            EmploymentType::PartTime => "part_time",
            EmploymentType::Internship => "internship",
        };
        f.write_str(s)
    }
}

impl From<&str> for EmploymentType {
    fn from(s: &str) -> Self {
        match s {
            "contract" => EmploymentType::Contract,
            "part_time" => EmploymentType::PartTime,
            "internship" => EmploymentType::Internship,
            _ => EmploymentType::FullTime,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    #[default]
    Open,
    Closed,
    Draft,
    Archived,
}

impl std::fmt::Display for JobStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            JobStatus::Open => "open",
            JobStatus::Closed => "closed",
            JobStatus::Draft => "draft",
            JobStatus::Archived => "archived",
        };
        f.write_str(s)
    }
}

impl From<&str> for JobStatus {
    fn from(s: &str) -> Self {
        match s {
            "closed" => JobStatus::Closed,
            "draft" => JobStatus::Draft,
            "archived" => JobStatus::Archived,
            _ => JobStatus::Open,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Job {
    pub id: String,
    pub client_id: String,
    pub title: String,
    pub department: Option<String>,
    pub location: Option<String>,
    pub employment_type: EmploymentType,
    pub salary_min: Option<f64>,
    pub salary_max: Option<f64>,
    pub currency: String, // Defaults to "INR"
    pub fee_percentage: Option<f64>,
    pub status: JobStatus,
    pub description: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewJob {
    pub client_id: String,
    pub title: String,
    pub department: Option<String>,
    pub location: Option<String>,
    pub employment_type: Option<EmploymentType>,
    pub salary_min: Option<f64>,
    pub salary_max: Option<f64>,
    pub currency: Option<String>, // If None, defaults to "INR"
    #[serde(default)]
    pub fee_percentage: Option<f64>,
    #[serde(default)]
    pub save_fee_as_client_default: Option<bool>,
    pub status: Option<JobStatus>,
    pub description: Option<String>,
    #[serde(default)]
    pub pipeline_stages: Option<Vec<super::pipeline::PipelineStageTemplate>>,
    #[serde(default)]
    pub save_as_client_default: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateJob {
    pub client_id: Option<String>,
    pub title: String,
    pub department: Option<String>,
    pub location: Option<String>,
    pub employment_type: Option<EmploymentType>,
    pub salary_min: Option<f64>,
    pub salary_max: Option<f64>,
    pub currency: Option<String>,
    #[serde(default)]
    pub fee_percentage: Option<f64>,
    #[serde(default)]
    pub save_fee_as_client_default: Option<bool>,
    pub status: Option<JobStatus>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JobNote {
    pub id: String,
    pub job_id: String,
    pub content: String,
    pub pinned: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JobAttachment {
    pub id: String,
    pub job_id: String,
    pub file_name: String,
    pub file_path: String,
    pub file_size: Option<i64>,
    pub mime_type: Option<String>,
    pub uploaded_at: DateTime<Utc>,
}
