use localats_core::models::CandidateResume;
use localats_core::services::resume::{
    AuditFlag, AuditSeverity, CommitResumeItem, EducationEntry, ExperienceEntry, ResumePreviewItem,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::candidates::CandidateProfileDto;
use super::common::{
    define_delete_response, truncate_chars, OcrEngineDto, DEFAULT_RESUME_PREVIEW_CHARS,
};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CandidateResumeSummaryDto {
    pub id: String,
    pub candidate_profile_id: String,
    pub file_name: String,
    pub file_size: Option<i64>,
    pub parse_method: String,
    pub uploaded_at: String,
    pub raw_text_len: usize,
    pub raw_text_preview: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_text: Option<String>,
    pub raw_text_truncated: bool,
}

impl CandidateResumeSummaryDto {
    pub fn from_resume(
        resume: &CandidateResume,
        include_resume_text: bool,
        max_resume_chars: usize,
    ) -> Self {
        let raw = resume.raw_text.as_deref().unwrap_or("");
        let raw_text_len = raw.chars().count();
        let (raw_text_preview, _) = truncate_chars(raw, DEFAULT_RESUME_PREVIEW_CHARS);
        let (raw_text, raw_text_truncated) = if include_resume_text {
            let (text, truncated) = truncate_chars(raw, max_resume_chars);
            (Some(text), truncated)
        } else {
            (None, false)
        };

        Self {
            id: resume.id.clone(),
            candidate_profile_id: resume.candidate_profile_id.clone(),
            file_name: resume.file_name.clone(),
            file_size: resume.file_size,
            parse_method: resume.parse_method.clone(),
            uploaded_at: resume.uploaded_at.to_rfc3339(),
            raw_text_len,
            raw_text_preview,
            raw_text,
            raw_text_truncated,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetResumeTextRequest {
    #[schemars(description = "Specific resume ID. Either resume_id or candidate_id is required.")]
    pub resume_id: Option<String>,
    #[schemars(
        description = "Candidate ID to read the latest resume for when resume_id is omitted."
    )]
    pub candidate_id: Option<String>,
    #[schemars(description = "Character offset to start reading from (default 0).")]
    pub offset_chars: Option<usize>,
    #[schemars(description = "Maximum characters to return (default 12000, range 100..=50000).")]
    pub max_chars: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetResumeTextResponse {
    pub resume_id: String,
    pub candidate_profile_id: String,
    pub file_name: String,
    pub parse_method: String,
    pub total_chars: usize,
    pub offset_chars: usize,
    pub returned_chars: usize,
    pub has_more: bool,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IngestResumesRequest {
    #[schemars(
        description = "Absolute local file paths (.pdf, .docx, .doc, .rtf, .zip) to ingest."
    )]
    pub paths: Vec<String>,
    #[schemars(
        description = "Include truncated raw_text (up to 4000 chars) on returned resume summaries (default false)."
    )]
    pub include_resume_text: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct IngestedResumeItemDto {
    pub profile: CandidateProfileDto,
    pub resume: CandidateResumeSummaryDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct IngestResumesResponse {
    pub ingested_count: usize,
    pub error_count: usize,
    pub ingested: Vec<IngestedResumeItemDto>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewIngestResumesRequest {
    #[schemars(
        description = "Absolute local file paths (.pdf, .docx, .doc, .rtf, .zip) to stage and parse."
    )]
    pub paths: Vec<String>,
    #[schemars(description = "Include raw_text in preview items (default false).")]
    pub include_resume_text: Option<bool>,
    #[schemars(
        description = "Maximum characters of raw_text per preview item when include_resume_text is true (default 4000, range 100..=50000)."
    )]
    pub max_resume_chars: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AuditSeverityDto {
    Warning,
    Info,
}

impl From<AuditSeverity> for AuditSeverityDto {
    fn from(v: AuditSeverity) -> Self {
        match v {
            AuditSeverity::Warning => Self::Warning,
            AuditSeverity::Info => Self::Info,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AuditFlagDto {
    pub code: String,
    pub field: String,
    pub severity: AuditSeverityDto,
    pub message: String,
}

impl From<AuditFlag> for AuditFlagDto {
    fn from(v: AuditFlag) -> Self {
        Self {
            code: v.code,
            field: v.field,
            severity: v.severity.into(),
            message: v.message,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EducationEntryDto {
    pub level: String,
    pub specialization: Option<String>,
    pub institution: Option<String>,
    pub graduation_year: Option<u16>,
    pub rank: u8,
    pub canonical: String,
}

impl From<EducationEntry> for EducationEntryDto {
    fn from(v: EducationEntry) -> Self {
        Self {
            level: v.level,
            specialization: v.specialization,
            institution: v.institution,
            graduation_year: v.graduation_year,
            rank: v.rank,
            canonical: v.canonical,
        }
    }
}

impl From<EducationEntryDto> for EducationEntry {
    fn from(v: EducationEntryDto) -> Self {
        Self {
            level: v.level,
            specialization: v.specialization,
            institution: v.institution,
            graduation_year: v.graduation_year,
            rank: v.rank,
            canonical: v.canonical,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExperienceEntryDto {
    pub title: Option<String>,
    pub company: Option<String>,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub is_current: bool,
}

impl From<ExperienceEntry> for ExperienceEntryDto {
    fn from(v: ExperienceEntry) -> Self {
        Self {
            title: v.title,
            company: v.company,
            start_date: v.start_date,
            end_date: v.end_date,
            is_current: v.is_current,
        }
    }
}

impl From<ExperienceEntryDto> for ExperienceEntry {
    fn from(v: ExperienceEntryDto) -> Self {
        Self {
            title: v.title,
            company: v.company,
            start_date: v.start_date,
            end_date: v.end_date,
            is_current: v.is_current,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ResumePreviewSummaryDto {
    pub id: String,
    pub staged_path: String,
    pub file_name: String,
    pub first_name: String,
    pub last_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub linkedin_url: Option<String>,
    pub current_title: Option<String>,
    pub current_company: Option<String>,
    pub location: Option<String>,
    pub highest_education: Option<String>,
    pub educations: Vec<EducationEntryDto>,
    pub experiences: Vec<ExperienceEntryDto>,
    pub total_experience_years: Option<f32>,
    pub additional_links: Vec<String>,
    pub certifications: Vec<String>,
    pub languages: Vec<String>,
    pub audit_flags: Vec<AuditFlagDto>,
    pub tags: String,
    pub raw_text_len: usize,
    pub raw_text_preview: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_text: Option<String>,
    pub raw_text_truncated: bool,
    pub parse_method: String,
    pub status: String,
    pub duplicate_candidate_id: Option<String>,
    pub error_message: Option<String>,
}

impl ResumePreviewSummaryDto {
    pub fn from_core(
        item: ResumePreviewItem,
        include_resume_text: bool,
        max_resume_chars: usize,
    ) -> Self {
        let (raw_text_preview, _) = truncate_chars(&item.raw_text, DEFAULT_RESUME_PREVIEW_CHARS);
        let (raw_text, raw_text_truncated) = if include_resume_text {
            let (text, truncated) = truncate_chars(&item.raw_text, max_resume_chars);
            (Some(text), truncated)
        } else {
            (None, false)
        };

        Self {
            id: item.id,
            staged_path: item.staged_path,
            file_name: item.file_name,
            first_name: item.first_name,
            last_name: item.last_name,
            email: item.email,
            phone: item.phone,
            linkedin_url: item.linkedin_url,
            current_title: item.current_title,
            current_company: item.current_company,
            location: item.location,
            highest_education: item.highest_education,
            educations: item.educations.into_iter().map(Into::into).collect(),
            experiences: item.experiences.into_iter().map(Into::into).collect(),
            total_experience_years: item.total_experience_years,
            additional_links: item.additional_links,
            certifications: item.certifications,
            languages: item.languages,
            audit_flags: item.audit_flags.into_iter().map(Into::into).collect(),
            tags: item.tags,
            raw_text_len: item.raw_text_len,
            raw_text_preview,
            raw_text,
            raw_text_truncated,
            parse_method: item.parse_method,
            status: item.status,
            duplicate_candidate_id: item.duplicate_candidate_id,
            error_message: item.error_message,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct PreviewIngestResumesResponse {
    pub items: Vec<ResumePreviewSummaryDto>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommitResumeItemDto {
    #[schemars(description = "Staged file path returned by preview_ingest_resumes.")]
    pub staged_path: String,
    pub file_name: String,
    pub first_name: String,
    pub last_name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub linkedin_url: Option<String>,
    pub current_title: Option<String>,
    pub current_company: Option<String>,
    pub location: Option<String>,
    pub highest_education: Option<String>,
    #[serde(default)]
    pub educations: Vec<EducationEntryDto>,
    #[serde(default)]
    pub experiences: Vec<ExperienceEntryDto>,
    pub total_experience_years: Option<f32>,
    #[serde(default)]
    pub additional_links: Vec<String>,
    #[serde(default)]
    pub certifications: Vec<String>,
    #[serde(default)]
    pub languages: Vec<String>,
    pub tags: Option<String>,
    pub update_if_duplicate: bool,
    pub raw_text: Option<String>,
    pub parse_method: Option<String>,
}

impl From<CommitResumeItemDto> for CommitResumeItem {
    fn from(r: CommitResumeItemDto) -> Self {
        Self {
            staged_path: r.staged_path,
            file_name: r.file_name,
            first_name: r.first_name,
            last_name: r.last_name,
            email: r.email,
            phone: r.phone,
            linkedin_url: r.linkedin_url,
            current_title: r.current_title,
            current_company: r.current_company,
            location: r.location,
            highest_education: r.highest_education,
            educations: r.educations.into_iter().map(Into::into).collect(),
            experiences: r.experiences.into_iter().map(Into::into).collect(),
            total_experience_years: r.total_experience_years,
            additional_links: r.additional_links,
            certifications: r.certifications,
            languages: r.languages,
            tags: r.tags,
            update_if_duplicate: r.update_if_duplicate,
            raw_text: r.raw_text,
            parse_method: r.parse_method,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CommitIngestResumesRequest {
    #[schemars(description = "Reviewed staged resume items to commit (at least 1 item).")]
    pub items: Vec<CommitResumeItemDto>,
    #[schemars(description = "Sourcing channel key to record (default 'bulk_sourcing').")]
    pub source: Option<String>,
    #[schemars(description = "Optional job ID to automatically submit ingested candidates to.")]
    pub job_id: Option<String>,
    #[schemars(
        description = "Include truncated raw_text (up to 4000 chars) on returned resume summaries (default false)."
    )]
    pub include_resume_text: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CommitIngestResumesResponse {
    pub created: usize,
    pub updated: usize,
    pub skipped: usize,
    pub submitted: usize,
    pub ingested: Vec<IngestedResumeItemDto>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReparseCandidateResumeRequest {
    pub candidate_id: String,
    pub resume_id: String,
    #[schemars(description = "OCR engine override (defaults to active configured engine).")]
    pub ocr_engine: Option<OcrEngineDto>,
    #[schemars(description = "Include truncated raw_text in response (default false).")]
    pub include_resume_text: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateCandidateResumeTextRequest {
    pub candidate_id: String,
    pub resume_id: String,
    pub raw_text: String,
    #[schemars(description = "Include truncated raw_text in response (default false).")]
    pub include_resume_text: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteCandidateResumeRequest {
    pub resume_id: String,
}

define_delete_response!(DeleteResumeResponse, deleted_resume_id);
