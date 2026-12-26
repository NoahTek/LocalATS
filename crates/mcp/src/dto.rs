use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use localats_core::models::{
    CalendarEventItem, CalendarEventStatus, CalendarEventType, CandidateBoardCard,
    CandidateNote, CandidatePoolEntry, CandidateProfile, CandidateResume, CandidateSource, Client,
    ClientNote, EmploymentType, EventNote, Job, JobApplication, JobNote, JobStatus,
    NewCalendarEvent, NewCandidateProfile, NewClient, NewJob, NewJobApplication, PipelineStage,
    PipelineStageTemplate, StageDeleteMigration, StageType, SubmissionDetail, TagRecord,
    UpdateCalendarEvent, UpdateJobPipeline, UpdatePipelineStageInput,
};
use localats_core::services::ats::{
    CandidateDetails, PatchCalendarEvent, PatchCandidateProfile, PatchClient, PatchJob,
};
use localats_core::services::resume::{
    AuditFlag, AuditSeverity, CommitResumeItem, EducationEntry, ExperienceEntry, OcrEngine,
    ResumePreviewItem,
};
use localats_core::services::skills::{CustomSkillAlias, SkillCategory};
use schemars::JsonSchema;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

use crate::error::McpAppError;

// ─────────────────────────────────────────────────────────────
// Context-Window & Pagination Constants & Helpers
// ─────────────────────────────────────────────────────────────

pub const DEFAULT_SEARCH_LIMIT: usize = 25;
pub const MAX_SEARCH_LIMIT: usize = 200;

pub const DEFAULT_LIST_LIMIT: usize = 100;
pub const MAX_LIST_LIMIT: usize = 500;

pub const DEFAULT_RESUME_PREVIEW_CHARS: usize = 300;
pub const DEFAULT_MAX_RESUME_CHARS: usize = 4_000;
pub const DEFAULT_GET_RESUME_TEXT_CHARS: usize = 12_000;
pub const MIN_RESUME_CHARS: usize = 100;
pub const MAX_RESUME_CHARS_CAP: usize = 50_000;

/// Truncate `text` to at most `max_chars` Unicode scalar values.
/// Returns `(truncated_text, was_truncated)`.
pub fn truncate_chars(text: &str, max_chars: usize) -> (String, bool) {
    if max_chars == 0 {
        return (String::new(), !text.is_empty());
    }
    match text.char_indices().nth(max_chars) {
        Some((byte_idx, _)) => (text[..byte_idx].to_string(), true),
        None => (text.to_string(), false),
    }
}

/// Slice `text` starting at `offset_chars` for up to `max_chars` Unicode scalar values.
/// Returns `(slice, total_chars, has_more)`.
pub fn slice_chars(text: &str, offset_chars: usize, max_chars: usize) -> (String, usize, bool) {
    let mut total_chars = 0usize;
    let mut start_byte = text.len();
    let mut end_byte = text.len();
    let end_char = offset_chars.saturating_add(max_chars);

    for (byte_idx, _) in text.char_indices() {
        if total_chars == offset_chars {
            start_byte = byte_idx;
        }
        if total_chars == end_char {
            end_byte = byte_idx;
        }
        total_chars += 1;
    }

    if offset_chars >= total_chars || max_chars == 0 {
        return (String::new(), total_chars, false);
    }

    let has_more = end_char < total_chars;
    (text[start_byte..end_byte].to_string(), total_chars, has_more)
}

/// Validate and normalize a bounded pagination limit.
pub fn validate_limit(
    limit: Option<usize>,
    default: usize,
    max: usize,
) -> Result<usize, McpAppError> {
    let val = limit.unwrap_or(default);
    if val == 0 || val > max {
        return Err(McpAppError::validation(format!(
            "Invalid 'limit' value {val}: must be between 1 and {max}."
        )));
    }
    Ok(val)
}

/// Validate and normalize `max_resume_chars` / `max_chars` bounds.
pub fn validate_resume_chars(
    max_chars: Option<usize>,
    default: usize,
) -> Result<usize, McpAppError> {
    let val = max_chars.unwrap_or(default);
    if !(MIN_RESUME_CHARS..=MAX_RESUME_CHARS_CAP).contains(&val) {
        return Err(McpAppError::validation(format!(
            "Invalid character cap {val}: must be between {MIN_RESUME_CHARS} and {MAX_RESUME_CHARS_CAP}."
        )));
    }
    Ok(val)
}

/// Enforce `confirm == true` on cascading destructive deletes.
pub fn require_delete_confirmation(
    confirm: Option<bool>,
    entity_label: &str,
    cascade_summary: &str,
) -> Result<(), McpAppError> {
    if confirm == Some(true) {
        return Ok(());
    }
    Err(McpAppError::validation(format!(
        "Refusing to delete {entity_label} without confirm=true. This soft-deletes (tombstones for sync) and cascades to {cascade_summary}. Either archive the record instead (via update with status=\"archived\" where supported) or re-invoke with confirm=true after explicit user confirmation."
    )))
}

/// Parse an RFC 3339 timestamp string into `DateTime<Utc>`.
pub fn parse_rfc3339(value: &str, field_name: &str) -> Result<DateTime<Utc>, McpAppError> {
    let trimmed = value.trim();
    DateTime::parse_from_rfc3339(trimmed)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| {
            McpAppError::validation(format!(
                "Invalid RFC 3339 timestamp for '{field_name}': '{value}' ({e})."
            ))
        })
}

/// Paginate an in-memory slice cleanly while computing `has_more`.
pub fn paginate_vec<T>(items: Vec<T>, limit: usize, offset: usize) -> (Vec<T>, bool) {
    let mut iter = items.into_iter().skip(offset);
    let mut page = Vec::with_capacity(limit);
    for _ in 0..limit {
        match iter.next() {
            Some(item) => page.push(item),
            None => return (page, false),
        }
    }
    let has_more = iter.next().is_some();
    (page, has_more)
}

// ─────────────────────────────────────────────────────────────
// Serde Patch Deserializers
// ─────────────────────────────────────────────────────────────

/// Deserialize a nullable patch field:
/// - omitted => `None` (preserve existing value)
/// - explicit `null` => `Some(None)` (clear column to NULL)
/// - value => `Some(Some(value))` (update column)
pub fn deserialize_double_option<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

/// Deserialize a non-nullable optional patch field:
/// - omitted => `None` (preserve existing value)
/// - explicit `null` => deserialization error (rejected as validation error)
/// - value => `Some(value)` (update column)
pub fn deserialize_non_null_patch_option<'de, T, D>(
    deserializer: D,
) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: Deserializer<'de>,
{
    match Option::<T>::deserialize(deserializer)? {
        Some(v) => Ok(Some(v)),
        None => Err(D::Error::custom(
            "this field cannot be set to null; omit it to keep the existing value",
        )),
    }
}

// ─────────────────────────────────────────────────────────────
// Shared Input/Output Enums & Primitives
// ─────────────────────────────────────────────────────────────

/// Empty request object for zero-argument tools.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmptyInput {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EmploymentTypeDto {
    FullTime,
    Contract,
    PartTime,
    Internship,
}

impl From<EmploymentTypeDto> for EmploymentType {
    fn from(v: EmploymentTypeDto) -> Self {
        match v {
            EmploymentTypeDto::FullTime => EmploymentType::FullTime,
            EmploymentTypeDto::Contract => EmploymentType::Contract,
            EmploymentTypeDto::PartTime => EmploymentType::PartTime,
            EmploymentTypeDto::Internship => EmploymentType::Internship,
        }
    }
}

impl From<EmploymentType> for EmploymentTypeDto {
    fn from(v: EmploymentType) -> Self {
        match v {
            EmploymentType::FullTime => EmploymentTypeDto::FullTime,
            EmploymentType::Contract => EmploymentTypeDto::Contract,
            EmploymentType::PartTime => EmploymentTypeDto::PartTime,
            EmploymentType::Internship => EmploymentTypeDto::Internship,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobStatusDto {
    Open,
    Closed,
    Draft,
    Archived,
}

impl From<JobStatusDto> for JobStatus {
    fn from(v: JobStatusDto) -> Self {
        match v {
            JobStatusDto::Open => JobStatus::Open,
            JobStatusDto::Closed => JobStatus::Closed,
            JobStatusDto::Draft => JobStatus::Draft,
            JobStatusDto::Archived => JobStatus::Archived,
        }
    }
}

impl From<JobStatus> for JobStatusDto {
    fn from(v: JobStatus) -> Self {
        match v {
            JobStatus::Open => JobStatusDto::Open,
            JobStatus::Closed => JobStatusDto::Closed,
            JobStatus::Draft => JobStatusDto::Draft,
            JobStatus::Archived => JobStatusDto::Archived,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobStatusFilterDto {
    #[default]
    NonArchived,
    Open,
    Closed,
    Draft,
    Archived,
    All,
}

impl JobStatusFilterDto {
    pub fn as_core_filter(self) -> &'static str {
        match self {
            Self::NonArchived => "active",
            Self::Open => "open",
            Self::Closed => "closed",
            Self::Draft => "draft",
            Self::Archived => "archived",
            Self::All => "all",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClientStatusDto {
    Active,
    Archived,
}

impl ClientStatusDto {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Archived => "archived",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClientStatusFilterDto {
    #[default]
    Active,
    Archived,
    All,
}

impl ClientStatusFilterDto {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Archived => "archived",
            Self::All => "all",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CandidateStatusDto {
    #[default]
    Active,
    Archived,
}

impl CandidateStatusDto {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Archived => "archived",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApplicationStatusDto {
    #[default]
    Active,
    Hired,
    Rejected,
    Withdrawn,
}

impl ApplicationStatusDto {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Hired => "hired",
            Self::Rejected => "rejected",
            Self::Withdrawn => "withdrawn",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StageTypeDto {
    Applied,
    Screening,
    Interview,
    Shortlisted,
    Offer,
    Hired,
    Rejected,
}

impl From<StageType> for StageTypeDto {
    fn from(v: StageType) -> Self {
        match v {
            StageType::Applied => StageTypeDto::Applied,
            StageType::Screening => StageTypeDto::Screening,
            StageType::Interview => StageTypeDto::Interview,
            StageType::Shortlisted => StageTypeDto::Shortlisted,
            StageType::Offer => StageTypeDto::Offer,
            StageType::Hired => StageTypeDto::Hired,
            StageType::Rejected => StageTypeDto::Rejected,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MiddleStageTypeDto {
    Screening,
    Interview,
    Shortlisted,
    Offer,
}

impl From<MiddleStageTypeDto> for StageType {
    fn from(v: MiddleStageTypeDto) -> Self {
        match v {
            MiddleStageTypeDto::Screening => StageType::Screening,
            MiddleStageTypeDto::Interview => StageType::Interview,
            MiddleStageTypeDto::Shortlisted => StageType::Shortlisted,
            MiddleStageTypeDto::Offer => StageType::Offer,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum OcrEngineDto {
    OcriaNano,
    Tesseract,
    IndraOcr,
    Off,
}

impl OcrEngineDto {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OcriaNano => "ocria-nano",
            Self::Tesseract => "tesseract",
            Self::IndraOcr => "indra-ocr",
            Self::Off => "off",
        }
    }
}

impl From<OcrEngine> for OcrEngineDto {
    fn from(v: OcrEngine) -> Self {
        match v {
            OcrEngine::OcriaNano => OcrEngineDto::OcriaNano,
            OcrEngine::Tesseract => OcrEngineDto::Tesseract,
            OcrEngine::IndraOcr => OcrEngineDto::IndraOcr,
            OcrEngine::Off => OcrEngineDto::Off,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SkillCategoryDto {
    #[default]
    HardSkill,
    SoftSkill,
    Certification,
    Domain,
}

impl From<SkillCategoryDto> for SkillCategory {
    fn from(v: SkillCategoryDto) -> Self {
        match v {
            SkillCategoryDto::HardSkill => SkillCategory::HardSkill,
            SkillCategoryDto::SoftSkill => SkillCategory::SoftSkill,
            SkillCategoryDto::Certification => SkillCategory::Certification,
            SkillCategoryDto::Domain => SkillCategory::Domain,
        }
    }
}

impl From<SkillCategory> for SkillCategoryDto {
    fn from(v: SkillCategory) -> Self {
        match v {
            SkillCategory::HardSkill => SkillCategoryDto::HardSkill,
            SkillCategory::SoftSkill => SkillCategoryDto::SoftSkill,
            SkillCategory::Certification => SkillCategoryDto::Certification,
            SkillCategory::Domain => SkillCategoryDto::Domain,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CalendarEventTypeDto {
    #[default]
    Interview,
    FollowUp,
    Deadline,
    Other,
}

impl From<CalendarEventTypeDto> for CalendarEventType {
    fn from(v: CalendarEventTypeDto) -> Self {
        match v {
            CalendarEventTypeDto::Interview => CalendarEventType::Interview,
            CalendarEventTypeDto::FollowUp => CalendarEventType::FollowUp,
            CalendarEventTypeDto::Deadline => CalendarEventType::Deadline,
            CalendarEventTypeDto::Other => CalendarEventType::Other,
        }
    }
}

impl From<CalendarEventType> for CalendarEventTypeDto {
    fn from(v: CalendarEventType) -> Self {
        match v {
            CalendarEventType::Interview => CalendarEventTypeDto::Interview,
            CalendarEventType::FollowUp => CalendarEventTypeDto::FollowUp,
            CalendarEventType::Deadline => CalendarEventTypeDto::Deadline,
            CalendarEventType::Other => CalendarEventTypeDto::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CalendarEventStatusDto {
    Unscheduled,
    #[default]
    Scheduled,
    Completed,
    Cancelled,
}

impl From<CalendarEventStatusDto> for CalendarEventStatus {
    fn from(v: CalendarEventStatusDto) -> Self {
        match v {
            CalendarEventStatusDto::Unscheduled => CalendarEventStatus::Unscheduled,
            CalendarEventStatusDto::Scheduled => CalendarEventStatus::Scheduled,
            CalendarEventStatusDto::Completed => CalendarEventStatus::Completed,
            CalendarEventStatusDto::Cancelled => CalendarEventStatus::Cancelled,
        }
    }
}

impl From<CalendarEventStatus> for CalendarEventStatusDto {
    fn from(v: CalendarEventStatus) -> Self {
        match v {
            CalendarEventStatus::Unscheduled => CalendarEventStatusDto::Unscheduled,
            CalendarEventStatus::Scheduled => CalendarEventStatusDto::Scheduled,
            CalendarEventStatus::Completed => CalendarEventStatusDto::Completed,
            CalendarEventStatus::Cancelled => CalendarEventStatusDto::Cancelled,
        }
    }
}

// ─────────────────────────────────────────────────────────────
// Shared Entity Response Projections
// ─────────────────────────────────────────────────────────────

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
pub struct ClientDto {
    pub id: String,
    pub name: String,
    pub website: Option<String>,
    pub contact_name: Option<String>,
    pub contact_email: Option<String>,
    pub contact_phone: Option<String>,
    pub fee_percentage: Option<f64>,
    pub notes: Option<String>,
    pub default_pipeline_stages: Option<Vec<PipelineStageTemplateViewDto>>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

impl From<Client> for ClientDto {
    fn from(v: Client) -> Self {
        Self {
            id: v.id,
            name: v.name,
            website: v.website,
            contact_name: v.contact_name,
            contact_email: v.contact_email,
            contact_phone: v.contact_phone,
            fee_percentage: v.fee_percentage,
            notes: v.notes,
            default_pipeline_stages: v
                .default_pipeline_stages
                .map(|stages| stages.into_iter().map(Into::into).collect()),
            status: v.status,
            created_at: v.created_at.to_rfc3339(),
            updated_at: v.updated_at.to_rfc3339(),
        }
    }
}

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

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CandidateNoteDto {
    pub id: String,
    pub candidate_profile_id: String,
    pub job_application_id: Option<String>,
    pub content: String,
    pub pinned: bool,
    pub created_at: String,
}

impl From<CandidateNote> for CandidateNoteDto {
    fn from(v: CandidateNote) -> Self {
        Self {
            id: v.id,
            candidate_profile_id: v.candidate_profile_id,
            job_application_id: v.job_application_id,
            content: v.content,
            pinned: v.pinned,
            created_at: v.created_at.to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ClientNoteDto {
    pub id: String,
    pub client_id: String,
    pub content: String,
    pub pinned: bool,
    pub created_at: String,
}

impl From<ClientNote> for ClientNoteDto {
    fn from(v: ClientNote) -> Self {
        Self {
            id: v.id,
            client_id: v.client_id,
            content: v.content,
            pinned: v.pinned,
            created_at: v.created_at.to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct JobNoteDto {
    pub id: String,
    pub job_id: String,
    pub content: String,
    pub pinned: bool,
    pub created_at: String,
}

impl From<JobNote> for JobNoteDto {
    fn from(v: JobNote) -> Self {
        Self {
            id: v.id,
            job_id: v.job_id,
            content: v.content,
            pinned: v.pinned,
            created_at: v.created_at.to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EventNoteDto {
    pub id: String,
    pub calendar_event_id: String,
    pub content: String,
    pub pinned: bool,
    pub created_at: String,
}

impl From<EventNote> for EventNoteDto {
    fn from(v: EventNote) -> Self {
        Self {
            id: v.id,
            calendar_event_id: v.calendar_event_id,
            content: v.content,
            pinned: v.pinned,
            created_at: v.created_at.to_rfc3339(),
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
pub struct CandidateSourceDto {
    pub id: String,
    pub key: String,
    pub label: String,
    pub is_default: bool,
    pub created_at: String,
}

impl From<CandidateSource> for CandidateSourceDto {
    fn from(v: CandidateSource) -> Self {
        Self {
            id: v.id,
            key: v.key,
            label: v.label,
            is_default: v.is_default,
            created_at: v.created_at.to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TagRecordDto {
    pub id: String,
    pub name: String,
    pub candidate_count: i64,
    pub created_at: String,
}

impl From<TagRecord> for TagRecordDto {
    fn from(v: TagRecord) -> Self {
        Self {
            id: v.id,
            name: v.name,
            candidate_count: v.candidate_count,
            created_at: v.created_at.to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CustomSkillAliasDto {
    pub surface_form: String,
    pub canonical_name: String,
    pub category: SkillCategoryDto,
}

impl From<CustomSkillAlias> for CustomSkillAliasDto {
    fn from(v: CustomSkillAlias) -> Self {
        Self {
            surface_form: v.surface_form,
            canonical_name: v.canonical_name,
            category: v.category.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct CalendarEventDto {
    pub id: String,
    pub title: String,
    pub event_type: CalendarEventTypeDto,
    pub status: CalendarEventStatusDto,
    pub starts_at: Option<String>,
    pub ends_at: Option<String>,
    pub all_day: bool,
    pub location: Option<String>,
    pub description: Option<String>,
    pub candidate_profile_id: Option<String>,
    pub candidate_name: Option<String>,
    pub job_id: Option<String>,
    pub job_title: Option<String>,
    pub job_application_id: Option<String>,
    pub client_id: Option<String>,
    pub client_name: Option<String>,
    pub note_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

impl From<CalendarEventItem> for CalendarEventDto {
    fn from(v: CalendarEventItem) -> Self {
        Self {
            id: v.id,
            title: v.title,
            event_type: v.event_type.into(),
            status: v.status.into(),
            starts_at: v.starts_at.map(|d| d.to_rfc3339()),
            ends_at: v.ends_at.map(|d| d.to_rfc3339()),
            all_day: v.all_day,
            location: v.location,
            description: v.description,
            candidate_profile_id: v.candidate_profile_id,
            candidate_name: v.candidate_name,
            job_id: v.job_id,
            job_title: v.job_title,
            job_application_id: v.job_application_id,
            client_id: v.client_id,
            client_name: v.client_name,
            note_count: v.note_count,
            created_at: v.created_at.to_rfc3339(),
            updated_at: v.updated_at.to_rfc3339(),
        }
    }
}

// ─────────────────────────────────────────────────────────────
// Domain 1: Discovery & Pipeline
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

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetOverviewResponse {
    pub total_jobs: usize,
    pub open_jobs_with_boards: usize,
    pub jobs: Vec<JobSummaryDto>,
    pub boards: BTreeMap<String, OverviewBoardDto>,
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

// ─────────────────────────────────────────────────────────────
// Domain 2: Candidates & Resumes
// ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchCandidatesRequest {
    #[schemars(
        description = "FTS5 boolean search query (supports AND, OR, NOT, -term, \"phrase\", C++, C#, .NET, Node.js). Omit or leave empty to list bench candidates."
    )]
    pub query: Option<String>,
    #[schemars(description = "Optional sourcing channel key filter (e.g. 'linkedin', 'direct').")]
    pub source: Option<String>,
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
                    CandidateResumeSummaryDto::from_resume(
                        r,
                        include_resume_text,
                        max_resume_chars,
                    )
                })
                .collect(),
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

macro_rules! define_delete_response {
    ($name:ident, $id_field:ident) => {
        #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
        pub struct $name {
            pub $id_field: String,
            pub status: String,
        }
    };
}

define_delete_response!(DeleteCandidateResponse, deleted_candidate_id);
define_delete_response!(DeleteResumeResponse, deleted_resume_id);
define_delete_response!(DeleteClientResponse, deleted_client_id);
define_delete_response!(DeleteJobResponse, deleted_job_id);
define_delete_response!(DeleteApplicationResponse, deleted_application_id);
define_delete_response!(DeleteNoteResponse, deleted_note_id);
define_delete_response!(DeleteSourceResponse, deleted_source_id);
define_delete_response!(DeleteTagResponse, deleted_tag_id);
define_delete_response!(DeleteCalendarEventResponse, deleted_event_id);

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IngestResumesRequest {
    #[schemars(description = "Absolute local file paths (.pdf, .docx, .doc, .rtf, .zip) to ingest.")]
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

// ─────────────────────────────────────────────────────────────
// Domain 3: Clients & Jobs
// ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListClientsRequest {
    #[schemars(description = "Filter by client status: 'active' (default), 'archived', or 'all'.")]
    pub status: Option<ClientStatusFilterDto>,
    #[schemars(description = "Maximum clients to return (default 100, range 1..=500).")]
    pub limit: Option<usize>,
    #[schemars(description = "Zero-based pagination offset (default 0).")]
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListClientsResponse {
    pub clients: Vec<ClientDto>,
    pub total_returned: usize,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetClientRequest {
    pub client_id: String,
    #[schemars(description = "Include client notes (default true).")]
    pub include_notes: Option<bool>,
    #[schemars(description = "Include non-archived jobs for this client (default true).")]
    pub include_jobs: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetClientResponse {
    pub client: ClientDto,
    pub notes: Option<Vec<ClientNoteDto>>,
    pub jobs: Option<Vec<JobDto>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateClientRequest {
    #[schemars(description = "Client company name (required, non-empty).")]
    pub name: String,
    pub website: Option<String>,
    pub contact_name: Option<String>,
    pub contact_email: Option<String>,
    pub contact_phone: Option<String>,
    pub fee_percentage: Option<f64>,
    pub notes: Option<String>,
}

impl From<CreateClientRequest> for NewClient {
    fn from(r: CreateClientRequest) -> Self {
        Self {
            name: r.name,
            website: r.website,
            contact_name: r.contact_name,
            contact_email: r.contact_email,
            contact_phone: r.contact_phone,
            fee_percentage: r.fee_percentage,
            notes: r.notes,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateClientRequest {
    pub client_id: String,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    #[schemars(description = "Client name (omit to keep; null not allowed).")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub website: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub contact_name: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub contact_email: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub contact_phone: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub fee_percentage: Option<Option<f64>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub notes: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    #[schemars(description = "Client status: 'active' or 'archived' (omit to keep).")]
    pub status: Option<ClientStatusDto>,
}

impl From<UpdateClientRequest> for PatchClient {
    fn from(r: UpdateClientRequest) -> Self {
        Self {
            name: r.name,
            website: r.website,
            contact_name: r.contact_name,
            contact_email: r.contact_email,
            contact_phone: r.contact_phone,
            fee_percentage: r.fee_percentage,
            notes: r.notes,
            status: r.status.map(|s| s.as_str().to_string()),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteClientRequest {
    pub client_id: String,
    #[schemars(
        description = "Must be true to confirm cascading deletion of all jobs, stages, applications, notes, and events for this client."
    )]
    pub confirm: Option<bool>,
}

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

// ─────────────────────────────────────────────────────────────
// Domain 4: Pipeline & Applications
// ─────────────────────────────────────────────────────────────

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

// ─────────────────────────────────────────────────────────────
// Domain 5: Notes
// ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListCandidateNotesRequest {
    pub candidate_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListClientNotesRequest {
    pub client_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListJobNotesRequest {
    pub job_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListEventNotesRequest {
    pub event_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListNotesResponse<T> {
    pub notes: Vec<T>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddCandidateNoteRequest {
    pub candidate_id: String,
    pub content: String,
    pub job_application_id: Option<String>,
    pub pinned: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateCandidateNoteRequest {
    pub note_id: String,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    #[schemars(description = "Note content (omit to keep; null not allowed).")]
    pub content: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    #[schemars(description = "Linked job application ID (omit to keep; pass null to unlink).")]
    pub job_application_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    #[schemars(description = "Whether the note is pinned (omit to keep; null not allowed).")]
    pub pinned: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddClientNoteRequest {
    pub client_id: String,
    pub content: String,
    pub pinned: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddJobNoteRequest {
    pub job_id: String,
    pub content: String,
    pub pinned: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddEventNoteRequest {
    pub event_id: String,
    pub content: String,
    pub pinned: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateEntityNoteRequest {
    pub note_id: String,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    #[schemars(description = "Note content (omit to keep; null not allowed).")]
    pub content: Option<String>,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    #[schemars(description = "Whether the note is pinned (omit to keep; null not allowed).")]
    pub pinned: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteNoteRequest {
    pub note_id: String,
}

// ─────────────────────────────────────────────────────────────
// Domain 6: Taxonomy, Sources, Tags & Skill Aliases
// ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListSourcesResponse {
    pub sources: Vec<CandidateSourceDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateSourceRequest {
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateSourceRequest {
    pub source_id: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteSourceRequest {
    pub source_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListTagsResponse {
    pub tags: Vec<TagRecordDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateTagRequest {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateTagRequest {
    pub tag_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteTagRequest {
    pub tag_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListSkillAliasesResponse {
    pub aliases: Vec<CustomSkillAliasDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpsertSkillAliasRequest {
    pub surface_form: String,
    pub canonical_name: String,
    #[schemars(description = "Skill category (default 'hard_skill').")]
    pub category: Option<SkillCategoryDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteSkillAliasRequest {
    pub surface_form: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DeleteSkillAliasResponse {
    pub surface_form: String,
    pub deleted: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NormalizeSkillsRequest {
    #[schemars(description = "List of surface skill strings to normalize.")]
    pub skills: Option<Vec<String>>,
    #[schemars(description = "Free-form text (e.g. JD or CV excerpt) to extract canonical skills from.")]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct NormalizeSkillsResponse {
    pub normalized_skills: Vec<String>,
    pub extracted_from_text: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RetagAllCandidatesResponse {
    pub updated: usize,
}

// ─────────────────────────────────────────────────────────────
// Domain 7: Calendar & Settings
// ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListCalendarEventsRequest {
    #[schemars(description = "Optional RFC 3339 lower bound timestamp.")]
    pub start: Option<String>,
    #[schemars(description = "Optional RFC 3339 upper bound timestamp.")]
    pub end: Option<String>,
    pub event_type: Option<CalendarEventTypeDto>,
    pub status: Option<CalendarEventStatusDto>,
    pub candidate_profile_id: Option<String>,
    pub job_id: Option<String>,
    pub client_id: Option<String>,
    #[schemars(description = "Maximum events to return (default 100, range 1..=500).")]
    pub limit: Option<usize>,
    #[schemars(description = "Zero-based pagination offset (default 0).")]
    pub offset: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ListCalendarEventsResponse {
    pub events: Vec<CalendarEventDto>,
    pub total_returned: usize,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetCalendarEventRequest {
    pub event_id: String,
    #[schemars(description = "Include event notes (default true).")]
    pub include_notes: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GetCalendarEventResponse {
    pub event: CalendarEventDto,
    pub notes: Option<Vec<EventNoteDto>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateCalendarEventRequest {
    pub title: String,
    #[schemars(description = "Optional event start timestamp in RFC 3339 format. Omit or pass null to create an unscheduled event.")]
    pub starts_at: Option<String>,
    #[schemars(description = "Optional event end timestamp in RFC 3339 format (must be >= starts_at).")]
    pub ends_at: Option<String>,
    pub event_type: Option<CalendarEventTypeDto>,
    pub status: Option<CalendarEventStatusDto>,
    pub all_day: Option<bool>,
    pub location: Option<String>,
    pub description: Option<String>,
    pub candidate_profile_id: Option<String>,
    pub job_id: Option<String>,
    pub job_application_id: Option<String>,
    pub client_id: Option<String>,
}

impl TryFrom<CreateCalendarEventRequest> for NewCalendarEvent {
    type Error = McpAppError;

    fn try_from(r: CreateCalendarEventRequest) -> Result<Self, Self::Error> {
        let starts_at = match r.starts_at {
            Some(ref s) => Some(parse_rfc3339(s, "starts_at")?),
            None => None,
        };
        let ends_at = match r.ends_at {
            Some(ref s) => Some(parse_rfc3339(s, "ends_at")?),
            None => None,
        };
        Ok(Self {
            title: r.title,
            event_type: r.event_type.unwrap_or_default().into(),
            status: r.status.unwrap_or_default().into(),
            starts_at,
            ends_at,
            all_day: r.all_day.unwrap_or(false),
            location: r.location,
            description: r.description,
            candidate_profile_id: r.candidate_profile_id,
            job_id: r.job_id,
            job_application_id: r.job_application_id,
            client_id: r.client_id,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateCalendarEventRequest {
    pub event_id: String,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    #[schemars(description = "Event title (omit to keep; null not allowed).")]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    pub event_type: Option<CalendarEventTypeDto>,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    pub status: Option<CalendarEventStatusDto>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    #[schemars(description = "RFC 3339 start timestamp (omit to keep; pass null to unschedule).")]
    pub starts_at: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    #[schemars(description = "RFC 3339 end timestamp (omit to keep; pass null to clear).")]
    pub ends_at: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_non_null_patch_option")]
    pub all_day: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub location: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub description: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub candidate_profile_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub job_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub job_application_id: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub client_id: Option<Option<String>>,
}

impl TryFrom<UpdateCalendarEventRequest> for PatchCalendarEvent {
    type Error = McpAppError;

    fn try_from(r: UpdateCalendarEventRequest) -> Result<Self, Self::Error> {
        let starts_at = match r.starts_at {
            None => None,
            Some(None) => Some(None),
            Some(Some(ref s)) => Some(Some(parse_rfc3339(s, "starts_at")?)),
        };
        let ends_at = match r.ends_at {
            None => None,
            Some(None) => Some(None),
            Some(Some(ref s)) => Some(Some(parse_rfc3339(s, "ends_at")?)),
        };

        Ok(UpdateCalendarEvent {
            title: r.title,
            event_type: r.event_type.map(Into::into),
            status: r.status.map(Into::into),
            starts_at,
            ends_at,
            all_day: r.all_day,
            location: r.location,
            description: r.description,
            candidate_profile_id: r.candidate_profile_id,
            job_id: r.job_id,
            job_application_id: r.job_application_id,
            client_id: r.client_id,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteCalendarEventRequest {
    pub event_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct OcrEngineResponse {
    pub engine: OcrEngineDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetOcrEngineRequest {
    pub engine: OcrEngineDto,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_double_option_and_non_null_patch_deserialization() {
        let req: UpdateClientRequest = serde_json::from_str(
            r#"{"client_id": "1", "website": null, "fee_percentage": 15.0}"#,
        )
        .expect("deserialize update_client");
        assert_eq!(req.client_id, "1");
        assert_eq!(req.name, None);
        assert_eq!(req.website, Some(None));
        assert_eq!(req.contact_name, None);
        assert_eq!(req.fee_percentage, Some(Some(15.0)));

        // Explicit null on non-null field must fail deserialization
        let bad: Result<UpdateClientRequest, _> =
            serde_json::from_str(r#"{"client_id": "1", "name": null}"#);
        assert!(bad.is_err());

        let job_bad: Result<UpdateJobRequest, _> =
            serde_json::from_str(r#"{"job_id": "2", "title": null}"#);
        assert!(job_bad.is_err());

        let cand_bad: Result<UpdateCandidateRequest, _> =
            serde_json::from_str(r#"{"candidate_id": "3", "first_name": null}"#);
        assert!(cand_bad.is_err());

        let event_req: UpdateCalendarEventRequest = serde_json::from_str(
            r#"{"event_id": "4", "ends_at": null, "location": "Zoom"}"#,
        )
        .expect("deserialize update_calendar_event");
        assert_eq!(event_req.ends_at, Some(None));
        assert_eq!(event_req.location, Some(Some("Zoom".to_string())));

        let event_unschedule: UpdateCalendarEventRequest =
            serde_json::from_str(r#"{"event_id": "4", "starts_at": null}"#)
                .expect("deserialize unschedule update_calendar_event");
        assert_eq!(event_unschedule.starts_at, Some(None));
    }

    #[test]
    fn test_truncate_and_slice_utf8_safe() {
        let sample = "héllo🚀world";
        let (trunc, was_trunc) = truncate_chars(sample, 6);
        assert_eq!(trunc, "héllo🚀");
        assert!(was_trunc);

        let (full, was_trunc_full) = truncate_chars(sample, 20);
        assert_eq!(full, sample);
        assert!(!was_trunc_full);

        let (slice, total, has_more) = slice_chars(sample, 5, 3);
        assert_eq!(slice, "🚀wo");
        assert_eq!(total, 11);
        assert!(has_more);
    }

    #[test]
    fn test_delete_confirmation_guard() {
        assert!(require_delete_confirmation(None, "client 1", "jobs").is_err());
        assert!(require_delete_confirmation(Some(false), "client 1", "jobs").is_err());
        assert!(require_delete_confirmation(Some(true), "client 1", "jobs").is_ok());
    }
}
