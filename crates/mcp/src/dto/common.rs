use chrono::{DateTime, Utc};
use localats_core::models::{
    CalendarEventStatus, CalendarEventType, EmploymentType, JobStatus, StageType,
};
use localats_core::services::resume::OcrEngine;
use localats_core::services::skills::SkillCategory;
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
    (
        text[start_byte..end_byte].to_string(),
        total_chars,
        has_more,
    )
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
pub fn deserialize_non_null_patch_option<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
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

macro_rules! define_delete_response {
    ($name:ident, $id_field:ident) => {
        #[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
        pub struct $name {
            pub $id_field: String,
            pub status: String,
        }
    };
}
pub(crate) use define_delete_response;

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
