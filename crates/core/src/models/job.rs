use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum EmploymentType {
    FullTime,
    Contract,
    PartTime,
    Internship,
}

impl Default for EmploymentType {
    fn default() -> Self {
        EmploymentType::FullTime
    }
}

impl ToString for EmploymentType {
    fn to_string(&self) -> String {
        match self {
            EmploymentType::FullTime => "full_time".to_string(),
            EmploymentType::Contract => "contract".to_string(),
            EmploymentType::PartTime => "part_time".to_string(),
            EmploymentType::Internship => "internship".to_string(),
        }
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Open,
    Closed,
    Draft,
}

impl Default for JobStatus {
    fn default() -> Self {
        JobStatus::Open
    }
}

impl ToString for JobStatus {
    fn to_string(&self) -> String {
        match self {
            JobStatus::Open => "open".to_string(),
            JobStatus::Closed => "closed".to_string(),
            JobStatus::Draft => "draft".to_string(),
        }
    }
}

impl From<&str> for JobStatus {
    fn from(s: &str) -> Self {
        match s {
            "closed" => JobStatus::Closed,
            "draft" => JobStatus::Draft,
            _ => JobStatus::Open,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Job {
    pub id: i64,
    pub client_id: i64,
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
    pub client_id: i64,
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
    pub client_id: Option<i64>,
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
    pub id: i64,
    pub job_id: i64,
    pub content: String,
    pub created_at: DateTime<Utc>,
}
