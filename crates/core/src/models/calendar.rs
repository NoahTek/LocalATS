use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CalendarEventType {
    #[default]
    Interview,
    FollowUp,
    Deadline,
    Other,
}

impl CalendarEventType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Interview => "interview",
            Self::FollowUp => "follow_up",
            Self::Deadline => "deadline",
            Self::Other => "other",
        }
    }
}

impl From<&str> for CalendarEventType {
    fn from(s: &str) -> Self {
        match s {
            "follow_up" => Self::FollowUp,
            "deadline" => Self::Deadline,
            "other" => Self::Other,
            _ => Self::Interview,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CalendarEventStatus {
    Unscheduled,
    #[default]
    Scheduled,
    Completed,
    Cancelled,
}

impl CalendarEventStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Unscheduled => "unscheduled",
            Self::Scheduled => "scheduled",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
        }
    }
}

impl From<&str> for CalendarEventStatus {
    fn from(s: &str) -> Self {
        match s {
            "unscheduled" => Self::Unscheduled,
            "completed" => Self::Completed,
            "cancelled" => Self::Cancelled,
            _ => Self::Scheduled,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CalendarEventItem {
    pub id: String,
    pub title: String,
    pub event_type: CalendarEventType,
    pub status: CalendarEventStatus,
    pub starts_at: Option<DateTime<Utc>>,
    pub ends_at: Option<DateTime<Utc>>,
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
    #[serde(default)]
    pub note_count: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewCalendarEvent {
    pub title: String,
    #[serde(default)]
    pub event_type: CalendarEventType,
    #[serde(default)]
    pub status: CalendarEventStatus,
    pub starts_at: Option<DateTime<Utc>>,
    pub ends_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub all_day: bool,
    pub location: Option<String>,
    pub description: Option<String>,
    pub candidate_profile_id: Option<String>,
    pub job_id: Option<String>,
    pub job_application_id: Option<String>,
    pub client_id: Option<String>,
}

pub(crate) fn deserialize_double_option<'de, T, D>(
    deserializer: D,
) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UpdateCalendarEvent {
    pub title: Option<String>,
    pub event_type: Option<CalendarEventType>,
    pub status: Option<CalendarEventStatus>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub starts_at: Option<Option<DateTime<Utc>>>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub ends_at: Option<Option<DateTime<Utc>>>,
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

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CalendarEventFilter {
    pub start: Option<DateTime<Utc>>,
    pub end: Option<DateTime<Utc>>,
    pub event_type: Option<CalendarEventType>,
    pub status: Option<CalendarEventStatus>,
    pub candidate_profile_id: Option<String>,
    pub job_id: Option<String>,
    pub client_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EventNote {
    pub id: String,
    pub calendar_event_id: String,
    pub content: String,
    pub pinned: bool,
    pub created_at: DateTime<Utc>,
}
