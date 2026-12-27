use localats_core::services::ats;

use crate::dto::{
    AddCandidateNoteRequest, AddClientNoteRequest, AddEventNoteRequest, AddJobNoteRequest,
    CandidateNoteDto, ClientNoteDto, DeleteNoteRequest, DeleteNoteResponse, EventNoteDto,
    JobNoteDto, ListCandidateNotesRequest, ListClientNotesRequest, ListEventNotesRequest,
    ListJobNotesRequest, ListNotesResponse, UpdateCandidateNoteRequest, UpdateEntityNoteRequest,
};
use crate::error::McpAppError;
use crate::state::McpState;

fn deleted_note_response(note_id: String) -> DeleteNoteResponse {
    DeleteNoteResponse {
        deleted_note_id: note_id,
        status: "deleted".to_string(),
    }
}

pub async fn list_candidate_notes(
    state: &McpState,
    req: ListCandidateNotesRequest,
) -> Result<ListNotesResponse<CandidateNoteDto>, McpAppError> {
    state
        .run_blocking(move |db| {
            let notes = ats::list_candidate_notes(&db, &req.candidate_id)?
                .into_iter()
                .map(CandidateNoteDto::from)
                .collect();
            Ok(ListNotesResponse { notes })
        })
        .await
}

pub async fn add_candidate_note(
    state: &McpState,
    req: AddCandidateNoteRequest,
) -> Result<CandidateNoteDto, McpAppError> {
    state.ensure_writable()?;
    super::check_max_bytes(&req.content, super::MAX_MEDIUM_TEXT_BYTES, "content")?;
    state
        .run_blocking(move |db| {
            let note = ats::add_note(
                &db,
                &req.candidate_id,
                req.job_application_id.as_deref(),
                &req.content,
                req.pinned.unwrap_or(false),
            )?;
            Ok(CandidateNoteDto::from(note))
        })
        .await
}

pub async fn update_candidate_note(
    state: &McpState,
    req: UpdateCandidateNoteRequest,
) -> Result<CandidateNoteDto, McpAppError> {
    state.ensure_writable()?;
    super::check_opt_max_bytes(
        req.content.as_deref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "content",
    )?;
    state
        .run_blocking(move |db| {
            let note = ats::patch_note(
                &db,
                &req.note_id,
                req.content.as_deref(),
                req.job_application_id.as_ref().map(|o| o.as_deref()),
                req.pinned,
            )?;
            Ok(CandidateNoteDto::from(note))
        })
        .await
}

pub async fn delete_candidate_note(
    state: &McpState,
    req: DeleteNoteRequest,
) -> Result<DeleteNoteResponse, McpAppError> {
    state.ensure_writable()?;
    state
        .run_blocking(move |db| {
            ats::delete_candidate_note(&db, &req.note_id)?;
            Ok(deleted_note_response(req.note_id))
        })
        .await
}

pub async fn list_client_notes(
    state: &McpState,
    req: ListClientNotesRequest,
) -> Result<ListNotesResponse<ClientNoteDto>, McpAppError> {
    state
        .run_blocking(move |db| {
            let notes = ats::list_client_notes(&db, &req.client_id)?
                .into_iter()
                .map(ClientNoteDto::from)
                .collect();
            Ok(ListNotesResponse { notes })
        })
        .await
}

pub async fn add_client_note(
    state: &McpState,
    req: AddClientNoteRequest,
) -> Result<ClientNoteDto, McpAppError> {
    state.ensure_writable()?;
    super::check_max_bytes(&req.content, super::MAX_MEDIUM_TEXT_BYTES, "content")?;
    state
        .run_blocking(move |db| {
            let note = ats::add_client_note(
                &db,
                &req.client_id,
                &req.content,
                req.pinned.unwrap_or(false),
            )?;
            Ok(ClientNoteDto::from(note))
        })
        .await
}

pub async fn update_client_note(
    state: &McpState,
    req: UpdateEntityNoteRequest,
) -> Result<ClientNoteDto, McpAppError> {
    state.ensure_writable()?;
    super::check_opt_max_bytes(
        req.content.as_deref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "content",
    )?;
    state
        .run_blocking(move |db| {
            let note =
                ats::patch_client_note(&db, &req.note_id, req.content.as_deref(), req.pinned)?;
            Ok(ClientNoteDto::from(note))
        })
        .await
}

pub async fn delete_client_note(
    state: &McpState,
    req: DeleteNoteRequest,
) -> Result<DeleteNoteResponse, McpAppError> {
    state.ensure_writable()?;
    state
        .run_blocking(move |db| {
            ats::delete_client_note(&db, &req.note_id)?;
            Ok(deleted_note_response(req.note_id))
        })
        .await
}

pub async fn list_job_notes(
    state: &McpState,
    req: ListJobNotesRequest,
) -> Result<ListNotesResponse<JobNoteDto>, McpAppError> {
    state
        .run_blocking(move |db| {
            let notes = ats::list_job_notes(&db, &req.job_id)?
                .into_iter()
                .map(JobNoteDto::from)
                .collect();
            Ok(ListNotesResponse { notes })
        })
        .await
}

pub async fn add_job_note(
    state: &McpState,
    req: AddJobNoteRequest,
) -> Result<JobNoteDto, McpAppError> {
    state.ensure_writable()?;
    super::check_max_bytes(&req.content, super::MAX_MEDIUM_TEXT_BYTES, "content")?;
    state
        .run_blocking(move |db| {
            let note =
                ats::add_job_note(&db, &req.job_id, &req.content, req.pinned.unwrap_or(false))?;
            Ok(JobNoteDto::from(note))
        })
        .await
}

pub async fn update_job_note(
    state: &McpState,
    req: UpdateEntityNoteRequest,
) -> Result<JobNoteDto, McpAppError> {
    state.ensure_writable()?;
    super::check_opt_max_bytes(
        req.content.as_deref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "content",
    )?;
    state
        .run_blocking(move |db| {
            let note = ats::patch_job_note(&db, &req.note_id, req.content.as_deref(), req.pinned)?;
            Ok(JobNoteDto::from(note))
        })
        .await
}

pub async fn delete_job_note(
    state: &McpState,
    req: DeleteNoteRequest,
) -> Result<DeleteNoteResponse, McpAppError> {
    state.ensure_writable()?;
    state
        .run_blocking(move |db| {
            ats::delete_job_note(&db, &req.note_id)?;
            Ok(deleted_note_response(req.note_id))
        })
        .await
}

pub async fn list_event_notes(
    state: &McpState,
    req: ListEventNotesRequest,
) -> Result<ListNotesResponse<EventNoteDto>, McpAppError> {
    state
        .run_blocking(move |db| {
            let notes = ats::list_event_notes(&db, &req.event_id)?
                .into_iter()
                .map(EventNoteDto::from)
                .collect();
            Ok(ListNotesResponse { notes })
        })
        .await
}

pub async fn add_event_note(
    state: &McpState,
    req: AddEventNoteRequest,
) -> Result<EventNoteDto, McpAppError> {
    state.ensure_writable()?;
    super::check_max_bytes(&req.content, super::MAX_MEDIUM_TEXT_BYTES, "content")?;
    state
        .run_blocking(move |db| {
            let note = ats::add_event_note(
                &db,
                &req.event_id,
                &req.content,
                req.pinned.unwrap_or(false),
            )?;
            Ok(EventNoteDto::from(note))
        })
        .await
}

pub async fn update_event_note(
    state: &McpState,
    req: UpdateEntityNoteRequest,
) -> Result<EventNoteDto, McpAppError> {
    state.ensure_writable()?;
    super::check_opt_max_bytes(
        req.content.as_deref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "content",
    )?;
    state
        .run_blocking(move |db| {
            let note =
                ats::patch_event_note(&db, &req.note_id, req.content.as_deref(), req.pinned)?;
            Ok(EventNoteDto::from(note))
        })
        .await
}

pub async fn delete_event_note(
    state: &McpState,
    req: DeleteNoteRequest,
) -> Result<DeleteNoteResponse, McpAppError> {
    state.ensure_writable()?;
    state
        .run_blocking(move |db| {
            ats::delete_event_note(&db, &req.note_id)?;
            Ok(deleted_note_response(req.note_id))
        })
        .await
}
