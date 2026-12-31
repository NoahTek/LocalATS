use localats_core::models::{
    CandidatePoolEntry, CandidateProfile, NewCandidateProfile, SubmissionDetail,
};
use localats_core::services::ats::{CandidateDetails, PatchCandidateProfile};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::common::{
    define_delete_response, deserialize_double_option, deserialize_non_null_patch_option,
    CandidateStatusDto,
};
use super::notes::CandidateNoteDto;
use super::resumes::CandidateResumeSummaryDto;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CandidateProfileDto {
    pub id: String,
    pub first_name: String,
    pub last_name: String,
    pub full_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub linkedin_url: Option<String>,
    pub current_company: Option<String>,
    pub current_title: Option<String>,
    pub location: Option<String>,
    pub highest_education: Option<String>,
    pub educations_json: Option<String>,
    pub total_experience_years: Option<f32>,
    pub experiences_json: Option<String>,
    pub additional_links_json: Option<String>,
    pub certifications_json: Option<String>,
    pub languages_json: Option<String>,
    pub source: String,
    pub tags: Option<String>,
    pub notes: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

impl From<CandidateProfile> for CandidateProfileDto {
    fn from(v: CandidateProfile) -> Self {
        let full_name = v.full_name();
        Self {
            id: v.id,
            first_name: v.first_name,
            last_name: v.last_name,
            full_name,
            email: v.email,
            phone: v.phone,
            linkedin_url: v.linkedin_url,
            current_company: v.current_company,
            current_title: v.current_title,
            location: v.location,
            highest_education: v.highest_education,
            educations_json: v.educations_json,
            total_experience_years: v.total_experience_years,
            experiences_json: v.experiences_json,
            additional_links_json: v.additional_links_json,
            certifications_json: v.certifications_json,
            languages_json: v.languages_json,
            source: v.source,
            tags: v.tags,
            notes: v.notes,
            status: v.status,
            created_at: v.created_at.to_rfc3339(),
            updated_at: v.updated_at.to_rfc3339(),
        }
    }
}

/// Decoded candidate profile projection for `get_candidate_details` (parses JSON string fields when valid JSON).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CandidateProfileDetailedDto {
    pub id: String,
    pub first_name: String,
    pub last_name: String,
    pub full_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub linkedin_url: Option<String>,
    pub current_company: Option<String>,
    pub current_title: Option<String>,
    pub location: Option<String>,
    pub highest_education: Option<String>,
    pub educations: Option<serde_json::Value>,
    pub total_experience_years: Option<f32>,
    pub experiences: Option<serde_json::Value>,
    pub additional_links: Option<serde_json::Value>,
    pub certifications: Option<serde_json::Value>,
    pub languages: Option<serde_json::Value>,
    pub source: String,
    pub tags: Option<String>,
    pub notes: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

fn decode_optional_json(raw: Option<String>) -> Option<serde_json::Value> {
    raw.map(|s| {
        serde_json::from_str::<serde_json::Value>(&s).unwrap_or(serde_json::Value::String(s))
    })
}

impl From<CandidateProfile> for CandidateProfileDetailedDto {
    fn from(v: CandidateProfile) -> Self {
        let full_name = v.full_name();
        Self {
            id: v.id,
            first_name: v.first_name,
            last_name: v.last_name,
            full_name,
            email: v.email,
            phone: v.phone,
            linkedin_url: v.linkedin_url,
            current_company: v.current_company,
            current_title: v.current_title,
            location: v.location,
            highest_education: v.highest_education,
            educations: decode_optional_json(v.educations_json),
            total_experience_years: v.total_experience_years,
            experiences: decode_optional_json(v.experiences_json),
            additional_links: decode_optional_json(v.additional_links_json),
            certifications: decode_optional_json(v.certifications_json),
            languages: decode_optional_json(v.languages_json),
            source: v.source,
            tags: v.tags,
            notes: v.notes,
            status: v.status,
            created_at: v.created_at.to_rfc3339(),
            updated_at: v.updated_at.to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SubmissionDetailDto {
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
    pub applied_at: String,
}

impl From<SubmissionDetail> for SubmissionDetailDto {
    fn from(v: SubmissionDetail) -> Self {
        Self {
            application_id: v.application_id,
            job_id: v.job_id,
            job_title: v.job_title,
            client_id: v.client_id,
            client_name: v.client_name,
            stage_id: v.stage_id,
            stage_name: v.stage_name,
            stage_type: v.stage_type,
            status: v.status,
            rating: v.rating,
            applied_at: v.applied_at.to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchCandidatesRequest {
    #[schemars(
        description = "FTS5 boolean search query (supports AND, OR, NOT, -term, \"phrase\", C++, C#, .NET, Node.js). Omit or leave empty to list bench candidates."
    )]
    pub query: Option<String>,
    #[schemars(description = "Optional sourcing channel key filter (e.g. 'linkedin', 'direct').")]
    pub source: Option<String>,
    #[schemars(description = "Optional tag filter (e.g. 'rust', 'senior').")]
    pub tag: Option<String>,
    #[schemars(description = "Candidate profile status filter (default 'active').")]
    pub status: Option<CandidateStatusDto>,
    #[schemars(description = "Maximum candidates to return (default 25, range 1..=200).")]
    pub limit: Option<usize>,
    #[schemars(description = "Zero-based pagination offset (default 0).")]
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CandidateSearchEntryDto {
    pub id: String,
    pub full_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub current_title: Option<String>,
    pub current_company: Option<String>,
    pub location: Option<String>,
    pub highest_education: Option<String>,
    pub total_experience_years: Option<f32>,
    pub source: String,
    pub tags: Option<String>,
    pub status: String,
    pub cv_snippet: Option<String>,
    pub submission_count: i64,
}

impl From<CandidatePoolEntry> for CandidateSearchEntryDto {
    fn from(entry: CandidatePoolEntry) -> Self {
        let p = entry.profile;
        let full_name = p.full_name();
        Self {
            id: p.id,
            full_name,
            email: p.email,
            phone: p.phone,
            current_title: p.current_title,
            current_company: p.current_company,
            location: p.location,
            highest_education: p.highest_education,
            total_experience_years: p.total_experience_years,
            source: p.source,
            tags: p.tags,
            status: p.status,
            cv_snippet: entry.cv_snippet,
            submission_count: entry.submission_count,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SearchCandidatesResponse {
    pub total_returned: usize,
    pub limit: usize,
    pub offset: usize,
    pub has_more: bool,
    pub candidates: Vec<CandidateSearchEntryDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetCandidateDetailsRequest {
    #[schemars(description = "Target candidate profile ID.")]
    pub candidate_id: String,
    #[schemars(
        description = "Include extracted resume raw_text (bounded by max_resume_chars). Default false."
    )]
    pub include_resume_text: Option<bool>,
    #[schemars(
        description = "Maximum characters of raw_text per resume when include_resume_text is true (default 4000, range 100..=50000)."
    )]
    pub max_resume_chars: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CandidateDetailsResponse {
    pub profile: CandidateProfileDetailedDto,
    pub submissions: Vec<SubmissionDetailDto>,
    pub notes: Vec<CandidateNoteDto>,
    pub resumes: Vec<CandidateResumeSummaryDto>,
}

impl CandidateDetailsResponse {
    pub fn from_core(
        details: CandidateDetails,
        include_resume_text: bool,
        max_resume_chars: usize,
    ) -> Self {
        Self {
            profile: details.profile.into(),
            submissions: details.submissions.into_iter().map(Into::into).collect(),
            notes: details.notes.into_iter().map(Into::into).collect(),
            resumes: details
                .resumes
                .iter()
                .map(|r| {
                    CandidateResumeSummaryDto::from_resume(r, include_resume_text, max_resume_chars)
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateCandidateRequest {
    #[schemars(description = "Candidate first name (required, non-empty).")]
    pub first_name: String,
    #[schemars(description = "Candidate last name (default empty).")]
    pub last_name: Option<String>,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub linkedin_url: Option<String>,
    pub current_company: Option<String>,
    pub current_title: Option<String>,
    pub location: Option<String>,
    pub highest_education: Option<String>,
    pub educations_json: Option<String>,
    pub total_experience_years: Option<f32>,
    pub experiences_json: Option<String>,
    pub additional_links_json: Option<String>,
    pub certifications_json: Option<String>,
    pub languages_json: Option<String>,
    #[schemars(description = "Sourcing channel key (default 'direct').")]
    pub source: Option<String>,
    #[schemars(description = "Comma-separated skill/attribute tags.")]
    pub tags: Option<String>,
    pub notes: Option<String>,
}

impl From<CreateCandidateRequest> for NewCandidateProfile {
    fn from(r: CreateCandidateRequest) -> Self {
        Self {
            first_name: r.first_name,
            last_name: r.last_name.unwrap_or_default(),
            email: r.email,
            phone: r.phone,
            linkedin_url: r.linkedin_url,
            current_company: r.current_company,
            current_title: r.current_title,
            location: r.location,
            highest_education: r.highest_education,
            educations_json: r.educations_json,
            total_experience_years: r.total_experience_years,
            experiences_json: r.experiences_json,
            additional_links_json: r.additional_links_json,
            certifications_json: r.certifications_json,
            languages_json: r.languages_json,
            source: r.source,
            tags: r.tags,
            notes: r.notes,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateCandidateRequest {
    #[schemars(description = "Candidate profile ID to update.")]
    pub candidate_id: String,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    #[schemars(description = "Candidate first name (omit to keep; null not allowed).")]
    pub first_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    #[schemars(description = "Candidate last name (omit to keep; null not allowed).")]
    pub last_name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    #[schemars(description = "Email address (omit to keep; pass null to clear).")]
    pub email: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub phone: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub linkedin_url: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub current_company: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub current_title: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub location: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub highest_education: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub educations_json: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub total_experience_years: Option<Option<f32>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub experiences_json: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub additional_links_json: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub certifications_json: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub languages_json: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    #[schemars(description = "Sourcing channel key (omit to keep; null not allowed).")]
    pub source: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub tags: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub notes: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    #[schemars(description = "Profile status: 'active' or 'archived' (omit to keep).")]
    pub status: Option<CandidateStatusDto>,
}

impl From<UpdateCandidateRequest> for PatchCandidateProfile {
    fn from(r: UpdateCandidateRequest) -> Self {
        Self {
            first_name: r.first_name,
            last_name: r.last_name,
            email: r.email,
            phone: r.phone,
            linkedin_url: r.linkedin_url,
            current_company: r.current_company,
            current_title: r.current_title,
            location: r.location,
            highest_education: r.highest_education,
            educations_json: r.educations_json,
            total_experience_years: r.total_experience_years,
            experiences_json: r.experiences_json,
            additional_links_json: r.additional_links_json,
            certifications_json: r.certifications_json,
            languages_json: r.languages_json,
            source: r.source,
            tags: r.tags,
            notes: r.notes,
            status: r.status.map(|s| s.as_str().to_string()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteCandidateRequest {
    #[schemars(description = "Candidate profile ID to delete (soft-delete tombstone for sync).")]
    pub candidate_id: String,
    #[schemars(
        description = "Must be true to confirm cascading deletion of applications, notes, tags, events, and resumes (stored resume blobs are removed by deferred GC)."
    )]
    pub confirm: Option<bool>,
}

define_delete_response!(DeleteCandidateResponse, deleted_candidate_id);
