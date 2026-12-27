use localats_core::models::{CandidateNote, ClientNote, EventNote, JobNote};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::common::{
    define_delete_response, deserialize_double_option, deserialize_non_null_patch_option,
};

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

define_delete_response!(DeleteNoteResponse, deleted_note_id);
