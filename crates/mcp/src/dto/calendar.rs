use localats_core::models::{CalendarEventItem, NewCalendarEvent, UpdateCalendarEvent};
use localats_core::services::ats::PatchCalendarEvent;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::McpAppError;

use super::common::{
    define_delete_response, deserialize_double_option, deserialize_non_null_patch_option,
    paginate_vec, parse_rfc3339, CalendarEventStatusDto, CalendarEventTypeDto, OcrEngineDto,
};
use super::notes::EventNoteDto;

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

impl ListCalendarEventsResponse {
    pub fn from_page(events: Vec<CalendarEventItem>, limit: usize, offset: usize) -> Self {
        let (page, has_more) = paginate_vec(events, limit, offset);
        let projected: Vec<CalendarEventDto> = page.into_iter().map(Into::into).collect();
        let total_returned = projected.len();
        Self {
            events: projected,
            total_returned,
            has_more,
        }
    }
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
    #[schemars(
        description = "Optional event start timestamp in RFC 3339 format. Omit or pass null to create an unscheduled event."
    )]
    pub starts_at: Option<String>,
    #[schemars(
        description = "Optional event end timestamp in RFC 3339 format (must be >= starts_at)."
    )]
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

define_delete_response!(DeleteCalendarEventResponse, deleted_event_id);

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct OcrEngineResponse {
    pub engine: OcrEngineDto,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetOcrEngineRequest {
    pub engine: OcrEngineDto,
}
