use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

fn default_active_status() -> String {
    "active".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CandidateProfile {
    pub id: String,
    pub first_name: String,
    pub last_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub linkedin_url: Option<String>,
    pub current_company: Option<String>,
    pub current_title: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub highest_education: Option<String>,
    #[serde(default)]
    pub educations_json: Option<String>,
    #[serde(default)]
    pub total_experience_years: Option<f32>,
    #[serde(default)]
    pub experiences_json: Option<String>,
    #[serde(default)]
    pub additional_links_json: Option<String>,
    #[serde(default)]
    pub certifications_json: Option<String>,
    #[serde(default)]
    pub languages_json: Option<String>,
    pub source: String,
    pub tags: Option<String>,
    pub notes: Option<String>,
    #[serde(default = "default_active_status")]
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl CandidateProfile {
    pub fn full_name(&self) -> String {
        format!("{} {}", self.first_name, self.last_name)
            .trim()
            .to_string()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NewCandidateProfile {
    pub first_name: String,
    pub last_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub linkedin_url: Option<String>,
    pub current_company: Option<String>,
    pub current_title: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub highest_education: Option<String>,
    #[serde(default)]
    pub educations_json: Option<String>,
    #[serde(default)]
    pub total_experience_years: Option<f32>,
    #[serde(default)]
    pub experiences_json: Option<String>,
    #[serde(default)]
    pub additional_links_json: Option<String>,
    #[serde(default)]
    pub certifications_json: Option<String>,
    #[serde(default)]
    pub languages_json: Option<String>,
    pub source: Option<String>,
    pub tags: Option<String>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateCandidateProfile {
    pub first_name: String,
    pub last_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub linkedin_url: Option<String>,
    pub current_company: Option<String>,
    pub current_title: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub highest_education: Option<String>,
    #[serde(default)]
    pub educations_json: Option<String>,
    #[serde(default)]
    pub total_experience_years: Option<f32>,
    #[serde(default)]
    pub experiences_json: Option<String>,
    #[serde(default)]
    pub additional_links_json: Option<String>,
    #[serde(default)]
    pub certifications_json: Option<String>,
    #[serde(default)]
    pub languages_json: Option<String>,
    pub source: Option<String>,
    pub tags: Option<String>,
    pub notes: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JobApplication {
    pub id: String,
    pub job_id: String,
    pub candidate_profile_id: String,
    pub current_stage_id: Option<String>,
    pub stage_position: i32,
    pub rating: Option<i32>,
    pub status: String,
    pub applied_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewJobApplication {
    pub job_id: String,
    pub candidate_profile_id: String,
    pub current_stage_id: Option<String>,
    pub stage_position: Option<i32>,
    pub rating: Option<i32>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CandidateResume {
    pub id: String,
    pub candidate_profile_id: String,
    pub file_name: String,
    pub file_path: String,
    pub file_size: Option<i64>,
    pub raw_text: Option<String>,
    pub parse_method: String,
    pub uploaded_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CandidateNote {
    pub id: String,
    pub candidate_profile_id: String,
    pub job_application_id: Option<String>,
    pub content: String,
    pub pinned: bool,
    pub created_at: DateTime<Utc>,
}

/// Represents an application's details from the perspective of the Global Talent Pool bench
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SubmissionDetail {
    pub application_id: String,
    pub job_id: String,
    pub job_title: String,
    pub client_id: String,
    pub client_name: String,
    pub stage_id: Option<String>,
    pub stage_name: Option<String>,
    pub stage_type: Option<String>,
    pub status: String,
    pub rating: Option<i32>,
    pub applied_at: DateTime<Utc>,
}

/// Represents a candidate card on the Kanban pipeline board
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CandidateBoardCard {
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
    pub applied_at: DateTime<Utc>,
    pub days_in_stage: i64,
    #[serde(default)]
    pub notes: Vec<CandidateNote>,
}

/// Candidate profile enriched for Talent Pool listing & FTS5 search results
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CandidatePoolEntry {
    #[serde(flatten)]
    pub profile: CandidateProfile,
    pub cv_snippet: Option<String>,
    pub submission_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CandidateSource {
    pub id: String,
    pub key: String,
    pub label: String,
    pub is_default: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TagRecord {
    pub id: String,
    pub name: String,
    pub candidate_count: i64,
    pub created_at: DateTime<Utc>,
}
