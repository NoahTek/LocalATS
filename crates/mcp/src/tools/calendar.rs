use localats_core::models::{CalendarEventFilter, NewCalendarEvent};
use localats_core::services::ats::{self, PatchCalendarEvent};

use crate::dto::{
    paginate_vec, parse_rfc3339, validate_limit, CalendarEventDto, CreateCalendarEventRequest,
    DeleteCalendarEventRequest, DeleteCalendarEventResponse, EmptyInput, EventNoteDto,
    GetCalendarEventRequest, GetCalendarEventResponse, ListCalendarEventsRequest,
    ListCalendarEventsResponse, OcrEngineResponse, SetOcrEngineRequest, UpdateCalendarEventRequest,
    DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT,
};
use crate::error::McpAppError;
use crate::state::McpState;

pub async fn list_calendar_events(
    state: &McpState,
    req: ListCalendarEventsRequest,
) -> Result<ListCalendarEventsResponse, McpAppError> {
    let limit = validate_limit(req.limit, DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT)?;
    let offset = req.offset.unwrap_or(0);
    let start = match req.start {
        Some(ref s) => Some(parse_rfc3339(s, "start")?),
        None => None,
    };
    let end = match req.end {
        Some(ref s) => Some(parse_rfc3339(s, "end")?),
        None => None,
    };
    let filter = CalendarEventFilter {
        start,
        end,
        event_type: req.event_type.map(Into::into),
        status: req.status.map(Into::into),
        candidate_profile_id: req.candidate_profile_id,
        job_id: req.job_id,
        client_id: req.client_id,
    };

    state
        .run_blocking(move |db| {
            let items = ats::list_calendar_events(&db, &filter)?;
            let dtos: Vec<CalendarEventDto> =
                items.into_iter().map(CalendarEventDto::from).collect();
            let (events, has_more) = paginate_vec(dtos, limit, offset);
            let total_returned = events.len();
            Ok(ListCalendarEventsResponse {
                events,
                total_returned,
                has_more,
            })
        })
        .await
}

pub async fn get_calendar_event(
    state: &McpState,
    req: GetCalendarEventRequest,
) -> Result<GetCalendarEventResponse, McpAppError> {
    let include_notes = req.include_notes.unwrap_or(true);
    state
        .run_blocking(move |db| {
            let event = ats::get_calendar_event(&db, &req.event_id)?;
            let notes = if include_notes {
                Some(
                    ats::list_event_notes(&db, &req.event_id)?
                        .into_iter()
                        .map(EventNoteDto::from)
                        .collect(),
                )
            } else {
                None
            };
            Ok(GetCalendarEventResponse {
                event: CalendarEventDto::from(event),
                notes,
            })
        })
        .await
}

pub async fn create_calendar_event(
    state: &McpState,
    req: CreateCalendarEventRequest,
) -> Result<CalendarEventDto, McpAppError> {
    state.ensure_writable()?;
    super::check_max_bytes(&req.title, super::MAX_SHORT_TEXT_BYTES, "title")?;
    super::check_opt_max_bytes(
        req.location.as_deref(),
        super::MAX_SHORT_TEXT_BYTES,
        "location",
    )?;
    super::check_opt_max_bytes(
        req.description.as_deref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "description",
    )?;
    let input = NewCalendarEvent::try_from(req)?;
    state
        .run_blocking(move |db| {
            let event = ats::create_calendar_event(&db, &input)?;
            Ok(CalendarEventDto::from(event))
        })
        .await
}

pub async fn update_calendar_event(
    state: &McpState,
    req: UpdateCalendarEventRequest,
) -> Result<CalendarEventDto, McpAppError> {
    state.ensure_writable()?;
    super::check_opt_max_bytes(req.title.as_deref(), super::MAX_SHORT_TEXT_BYTES, "title")?;
    super::check_opt_patch_max_bytes(
        req.location.as_ref(),
        super::MAX_SHORT_TEXT_BYTES,
        "location",
    )?;
    super::check_opt_patch_max_bytes(
        req.description.as_ref(),
        super::MAX_MEDIUM_TEXT_BYTES,
        "description",
    )?;
    let event_id = req.event_id.clone();
    let patch = PatchCalendarEvent::try_from(req)?;
    state
        .run_blocking(move |db| {
            let event = ats::patch_calendar_event(&db, &event_id, patch)?;
            Ok(CalendarEventDto::from(event))
        })
        .await
}

pub async fn delete_calendar_event(
    state: &McpState,
    req: DeleteCalendarEventRequest,
) -> Result<DeleteCalendarEventResponse, McpAppError> {
    state.ensure_writable()?;
    state
        .run_blocking(move |db| {
            ats::delete_calendar_event(&db, &req.event_id)?;
            Ok(DeleteCalendarEventResponse {
                deleted_event_id: req.event_id,
                status: "deleted".to_string(),
            })
        })
        .await
}

pub async fn get_ocr_engine(
    state: &McpState,
    _req: EmptyInput,
) -> Result<OcrEngineResponse, McpAppError> {
    state
        .run_blocking(move |db| {
            let engine = ats::get_ocr_engine(&db);
            Ok(OcrEngineResponse {
                engine: engine.into(),
            })
        })
        .await
}

pub async fn set_ocr_engine(
    state: &McpState,
    req: SetOcrEngineRequest,
) -> Result<OcrEngineResponse, McpAppError> {
    state.ensure_writable()?;
    let engine_str = req.engine.as_str();
    state
        .run_blocking(move |db| {
            let engine = ats::set_ocr_engine(&db, engine_str)?;
            Ok(OcrEngineResponse {
                engine: engine.into(),
            })
        })
        .await
}
