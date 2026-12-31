use std::sync::OnceLock;

use rmcp::handler::server::tool::schema_for_input;
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ContentBlock, JsonObject, Tool, ToolAnnotations,
};
use rmcp::ErrorData as McpProtocolError;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::dto::*;
use crate::error::McpAppError;
use crate::state::McpState;

pub mod calendar;
pub mod candidates;
pub mod clients;
pub mod jobs;
pub mod notes;
pub mod pipeline;
pub mod resumes;
pub mod taxonomy;

const SANITIZED_INTERNAL_ERROR: &str = "Internal server error";

/// Defense-in-depth cap on serialized tool argument payloads (4 MiB),
/// matching `MAX_REQUEST_BODY_BYTES` and `MAX_STDIO_LINE_BYTES` and accommodating
/// a 3 MiB `commit_ingest_resumes` batch plus JSON overhead.
pub(crate) const MAX_TOOL_ARGS_BYTES: usize = 4 * 1024 * 1024;

/// Per-field size caps for non-resume tool inputs.
pub(crate) const MAX_SHORT_TEXT_BYTES: usize = 1_024;
pub(crate) const MAX_MEDIUM_TEXT_BYTES: usize = 64 * 1024;
pub(crate) const MAX_LARGE_TEXT_BYTES: usize = 256 * 1024;
pub(crate) const MAX_LIST_INPUT_ITEMS: usize = 200;

pub(crate) fn check_max_bytes(
    value: &str,
    max_bytes: usize,
    field: &str,
) -> Result<(), McpAppError> {
    if value.len() > max_bytes {
        return Err(McpAppError::validation(format!(
            "'{field}' exceeds maximum allowed size of {max_bytes} bytes (got {}).",
            value.len()
        )));
    }
    Ok(())
}

pub(crate) fn check_opt_max_bytes(
    value: Option<&str>,
    max_bytes: usize,
    field: &str,
) -> Result<(), McpAppError> {
    if let Some(s) = value {
        check_max_bytes(s, max_bytes, field)?;
    }
    Ok(())
}

pub(crate) fn check_opt_patch_max_bytes(
    value: Option<&Option<String>>,
    max_bytes: usize,
    field: &str,
) -> Result<(), McpAppError> {
    if let Some(Some(s)) = value {
        check_max_bytes(s, max_bytes, field)?;
    }
    Ok(())
}

/// Short-circuiting lower-bound estimator for JSON byte length.
/// Returns `true` if `value` fits within `limit` bytes.
fn json_value_within_limit(value: &serde_json::Value, remaining: &mut usize) -> bool {
    let cost = match value {
        serde_json::Value::Null => 4,
        serde_json::Value::Bool(b) => {
            if *b {
                4
            } else {
                5
            }
        }
        serde_json::Value::Number(n) => n.to_string().len(),
        serde_json::Value::String(s) => s.len().saturating_add(2),
        serde_json::Value::Array(items) => {
            if *remaining < 2 {
                return false;
            }
            *remaining -= 2;
            for item in items {
                if !json_value_within_limit(item, remaining) {
                    return false;
                }
                *remaining = remaining.saturating_sub(1);
            }
            return true;
        }
        serde_json::Value::Object(map) => {
            if *remaining < 2 {
                return false;
            }
            *remaining -= 2;
            for (k, v) in map {
                let key_cost = k.len().saturating_add(3);
                if *remaining < key_cost {
                    return false;
                }
                *remaining -= key_cost;
                if !json_value_within_limit(v, remaining) {
                    return false;
                }
                *remaining = remaining.saturating_sub(1);
            }
            return true;
        }
    };
    if *remaining < cost {
        return false;
    }
    *remaining -= cost;
    true
}

fn check_tool_args_size(arguments: Option<&JsonObject>) -> Result<(), McpAppError> {
    let Some(map) = arguments else {
        return Ok(());
    };
    let mut remaining = MAX_TOOL_ARGS_BYTES;
    if map.len() > MAX_LIST_INPUT_ITEMS {
        return Err(McpAppError::validation(format!(
            "Tool arguments object exceeds maximum allowed keys ({MAX_LIST_INPUT_ITEMS})."
        )));
    }
    for (k, v) in map {
        let key_cost = k.len().saturating_add(3);
        if remaining < key_cost {
            return Err(McpAppError::validation(format!(
                "Tool arguments payload exceeds maximum allowed size of {MAX_TOOL_ARGS_BYTES} bytes."
            )));
        }
        remaining -= key_cost;
        if !json_value_within_limit(v, &mut remaining) {
            return Err(McpAppError::validation(format!(
                "Tool arguments payload exceeds maximum allowed size of {MAX_TOOL_ARGS_BYTES} bytes."
            )));
        }
    }
    Ok(())
}

fn tool_def<T: JsonSchema + 'static>(
    name: &'static str,
    description: &'static str,
    read_only: bool,
    destructive: bool,
    idempotent: bool,
) -> Tool {
    let schema = schema_for_input::<T>()
        .unwrap_or_else(|e| panic!("Failed to build JSON schema for tool '{name}': {e}"));
    let annotations = ToolAnnotations::new()
        .read_only(read_only)
        .destructive(destructive)
        .idempotent(idempotent)
        .open_world(false);
    Tool::new(name, description, schema).annotate(annotations)
}

/// Static catalog of all LocalATS MCP tools with JSON schemas and annotations.
pub fn all_tools() -> &'static [Tool] {
    static TOOLS: OnceLock<Vec<Tool>> = OnceLock::new();
    TOOLS.get_or_init(|| {
        vec![
            // ── Domain 1: Discovery & Pipeline ──
            tool_def::<GetOverviewRequest>(
                "get_overview",
                "Return a workspace overview of active/open jobs and their Kanban pipeline boards (up to 24 open jobs).",
                true,
                false,
                true,
            ),
            tool_def::<GetJobBoardRequest>(
                "get_job_board",
                "Fetch ordered pipeline stages and Kanban candidate cards (with pinned and application-specific notes) for a job requisition.",
                true,
                false,
                true,
            ),
            // ── Domain 2: Candidates & Resumes ──
            tool_def::<SearchCandidatesRequest>(
                "search_candidates",
                "Search the global talent pool using SQLite FTS5 boolean queries (AND, OR, NOT, -term, \"phrase\", C++, C#, .NET, Node.js) or list bench candidates.",
                true,
                false,
                true,
            ),
            tool_def::<GetCandidateDetailsRequest>(
                "get_candidate_details",
                "Fetch a candidate's full profile (parsed education, experience, certifications, languages, links), job submissions, recruiter notes, and attached resume summaries.",
                true,
                false,
                true,
            ),
            tool_def::<GetResumeTextRequest>(
                "get_resume_text",
                "Read the extracted raw_text of a stored resume in full or paginated character slices.",
                true,
                false,
                true,
            ),
            tool_def::<CreateCandidateRequest>(
                "create_candidate",
                "Create a new candidate profile in the global talent pool (normalizes tags/email and indexes into FTS5).",
                false,
                false,
                false,
            ),
            tool_def::<UpdateCandidateRequest>(
                "update_candidate",
                "Partially update a candidate profile. Omitted fields are preserved; pass null to clear nullable fields.",
                false,
                false,
                true,
            ),
            tool_def::<DeleteCandidateRequest>(
                "delete_candidate",
                "Soft-delete (tombstone for sync) a candidate profile and cascade-delete its job applications, notes, tags, calendar events, and resumes (stored resume blobs are removed by deferred GC). Requires confirm: true.",
                false,
                true,
                true,
            ),
            tool_def::<IngestResumesRequest>(
                "ingest_resumes",
                "Parse and directly ingest one or more local resume files (.pdf, .docx, .doc, .rtf, .zip) from disk into the talent pool.",
                false,
                false,
                false,
            ),
            tool_def::<PreviewIngestResumesRequest>(
                "preview_ingest_resumes",
                "Stage and parse local resume files/ZIPs into a temporary staging batch without writing to SQLite, returning metadata, audit_flags, duplicate matches, and staged_path handles.",
                false,
                false,
                false,
            ),
            tool_def::<CommitIngestResumesRequest>(
                "commit_ingest_resumes",
                "Commit reviewed/staged resume items into SQLite and managed storage, optionally updating duplicates and submitting to a job requisition.",
                false,
                false,
                false,
            ),
            tool_def::<ReparseCandidateResumeRequest>(
                "reparse_candidate_resume",
                "Re-extract text from an already-ingested resume using a specified OCR/extraction engine and fill missing candidate fields and skills.",
                false,
                false,
                true,
            ),
            tool_def::<UpdateCandidateResumeTextRequest>(
                "update_candidate_resume_text",
                "Manually replace the extracted raw_text of a candidate's resume (sets parse_method = \"manual\" and re-indexes FTS5).",
                false,
                false,
                true,
            ),
            tool_def::<DeleteCandidateResumeRequest>(
                "delete_candidate_resume",
                "Soft-delete (tombstone for sync) a single resume record (its stored blob is removed by deferred GC) and refresh the candidate's FTS5 search index.",
                false,
                true,
                true,
            ),
            // ── Domain 3: Clients & Jobs ──
            tool_def::<ListClientsRequest>(
                "list_clients",
                "List client accounts filtered by status (active, archived, or all).",
                true,
                false,
                true,
            ),
            tool_def::<GetClientRequest>(
                "get_client",
                "Fetch a client account by ID, optionally including its notes and job requisitions.",
                true,
                false,
                true,
            ),
            tool_def::<CreateClientRequest>(
                "create_client",
                "Create a new recruiting client account.",
                false,
                false,
                false,
            ),
            tool_def::<UpdateClientRequest>(
                "update_client",
                "Partially update a client account. Omitted fields are preserved; null clears nullable fields.",
                false,
                false,
                true,
            ),
            tool_def::<DeleteClientRequest>(
                "delete_client",
                "Soft-delete (tombstone for sync) a client account and cascade-delete all its jobs, pipeline stages, applications, notes, and calendar events. Requires confirm: true.",
                false,
                true,
                true,
            ),
            tool_def::<ListJobsRequest>(
                "list_jobs",
                "List job requisitions, optionally filtered by client_id and status.",
                true,
                false,
                true,
            ),
            tool_def::<GetJobRequest>(
                "get_job",
                "Fetch a single job requisition by ID, optionally including its pipeline stages and job notes.",
                true,
                false,
                true,
            ),
            tool_def::<CreateJobRequest>(
                "create_job",
                "Create a new job requisition under a client with default or custom pipeline stages.",
                false,
                false,
                false,
            ),
            tool_def::<UpdateJobRequest>(
                "update_job",
                "Partially update a job requisition. Omitted fields are preserved; null clears nullable fields.",
                false,
                false,
                true,
            ),
            tool_def::<DeleteJobRequest>(
                "delete_job",
                "Soft-delete (tombstone for sync) a job requisition and cascade-delete its pipeline stages, applications, notes, and calendar events. Requires confirm: true.",
                false,
                true,
                true,
            ),
            // ── Domain 4: Pipeline & Applications ──
            tool_def::<UpdateJobPipelineRequest>(
                "update_job_pipeline",
                "Update a job's middle pipeline stages (between fixed Applied and Hired/Rejected anchors), migrating candidates out of deleted stages.",
                false,
                false,
                true,
            ),
            tool_def::<SubmitCandidateToJobRequest>(
                "submit_candidate_to_job",
                "Submit an existing candidate profile to a job requisition, placing them in the initial or specified stage.",
                false,
                false,
                false,
            ),
            tool_def::<MoveCandidateStageRequest>(
                "move_candidate_stage",
                "Move a job application to a target stage and 0-based position, automatically syncing status.",
                false,
                false,
                true,
            ),
            tool_def::<UpdateApplicationRatingRequest>(
                "update_application_rating",
                "Set (1-5) or clear (null) the star rating on a job application.",
                false,
                false,
                true,
            ),
            tool_def::<UpdateApplicationStatusRequest>(
                "update_application_status",
                "Update a job application's status (active, hired, rejected, withdrawn).",
                false,
                false,
                true,
            ),
            tool_def::<DeleteJobApplicationRequest>(
                "delete_job_application",
                "Delete/undo a candidate's submission to a job while preserving linked notes.",
                false,
                true,
                true,
            ),
            // ── Domain 5: Notes ──
            tool_def::<ListCandidateNotesRequest>(
                "list_candidate_notes",
                "List notes for a candidate (pinned notes first).",
                true,
                false,
                true,
            ),
            tool_def::<AddCandidateNoteRequest>(
                "add_candidate_note",
                "Add a recruiter note for a candidate (optionally linked to a job application).",
                false,
                false,
                false,
            ),
            tool_def::<UpdateCandidateNoteRequest>(
                "update_candidate_note",
                "Edit content, job application link, or pin state of a candidate note.",
                false,
                false,
                true,
            ),
            tool_def::<DeleteNoteRequest>(
                "delete_candidate_note",
                "Delete a candidate note by ID.",
                false,
                true,
                true,
            ),
            tool_def::<ListClientNotesRequest>(
                "list_client_notes",
                "List notes for a client account (pinned notes first).",
                true,
                false,
                true,
            ),
            tool_def::<AddClientNoteRequest>(
                "add_client_note",
                "Add a timestamped note to a client account.",
                false,
                false,
                false,
            ),
            tool_def::<UpdateEntityNoteRequest>(
                "update_client_note",
                "Edit content or pin state of a client note.",
                false,
                false,
                true,
            ),
            tool_def::<DeleteNoteRequest>(
                "delete_client_note",
                "Delete a client note by ID.",
                false,
                true,
                true,
            ),
            tool_def::<ListJobNotesRequest>(
                "list_job_notes",
                "List notes for a job requisition (pinned notes first).",
                true,
                false,
                true,
            ),
            tool_def::<AddJobNoteRequest>(
                "add_job_note",
                "Add a timestamped note to a job requisition.",
                false,
                false,
                false,
            ),
            tool_def::<UpdateEntityNoteRequest>(
                "update_job_note",
                "Edit content or pin state of a job note.",
                false,
                false,
                true,
            ),
            tool_def::<DeleteNoteRequest>(
                "delete_job_note",
                "Delete a job note by ID.",
                false,
                true,
                true,
            ),
            tool_def::<ListEventNotesRequest>(
                "list_event_notes",
                "List notes for a calendar event (pinned notes first).",
                true,
                false,
                true,
            ),
            tool_def::<AddEventNoteRequest>(
                "add_event_note",
                "Add a timestamped note to a calendar event.",
                false,
                false,
                false,
            ),
            tool_def::<UpdateEntityNoteRequest>(
                "update_event_note",
                "Edit content or pin state of a calendar event note.",
                false,
                false,
                true,
            ),
            tool_def::<DeleteNoteRequest>(
                "delete_event_note",
                "Delete a calendar event note by ID.",
                false,
                true,
                true,
            ),
            // ── Domain 6: Taxonomy, Sources, Tags & Skill Aliases ──
            tool_def::<EmptyInput>(
                "list_sources",
                "List configured candidate sourcing channels.",
                true,
                false,
                true,
            ),
            tool_def::<CreateSourceRequest>(
                "create_source",
                "Create a custom candidate sourcing channel.",
                false,
                false,
                false,
            ),
            tool_def::<UpdateSourceRequest>(
                "update_source",
                "Rename a candidate sourcing channel and propagate key updates.",
                false,
                false,
                true,
            ),
            tool_def::<DeleteSourceRequest>(
                "delete_source",
                "Delete a non-direct candidate source (reassigns candidates to 'direct').",
                false,
                true,
                true,
            ),
            tool_def::<EmptyInput>(
                "list_tags",
                "List normalized candidate tags with usage counts.",
                true,
                false,
                true,
            ),
            tool_def::<CreateTagRequest>(
                "create_tag",
                "Create a tag in the normalized tag table.",
                false,
                false,
                false,
            ),
            tool_def::<UpdateTagRequest>(
                "update_tag",
                "Rename a tag and rebuild candidate CSV tags and FTS5 index.",
                false,
                false,
                true,
            ),
            tool_def::<DeleteTagRequest>(
                "delete_tag",
                "Delete a tag and remove it from candidate profiles and FTS5.",
                false,
                true,
                true,
            ),
            tool_def::<EmptyInput>(
                "list_skill_aliases",
                "List custom recruiter skill aliases.",
                true,
                false,
                true,
            ),
            tool_def::<UpsertSkillAliasRequest>(
                "upsert_skill_alias",
                "Insert or update a custom skill alias mapping.",
                false,
                false,
                true,
            ),
            tool_def::<DeleteSkillAliasRequest>(
                "delete_skill_alias",
                "Delete a custom skill alias by surface_form.",
                false,
                true,
                true,
            ),
            tool_def::<NormalizeSkillsRequest>(
                "normalize_skills",
                "Normalize surface skill names or extract canonical skills from text using the bundled taxonomy and custom aliases.",
                true,
                false,
                true,
            ),
            tool_def::<EmptyInput>(
                "retag_all_candidates",
                "Re-extract normalized skills and fill missing title/company across all candidates.",
                false,
                false,
                true,
            ),
            // ── Domain 7: Calendar & Settings ──
            tool_def::<ListCalendarEventsRequest>(
                "list_calendar_events",
                "List calendar events filtered by date range, type, status, candidate, job, or client.",
                true,
                false,
                true,
            ),
            tool_def::<GetCalendarEventRequest>(
                "get_calendar_event",
                "Fetch a single calendar event by ID, optionally including its event notes.",
                true,
                false,
                true,
            ),
            tool_def::<CreateCalendarEventRequest>(
                "create_calendar_event",
                "Create a new calendar event (interview, follow-up, deadline, other) linked optionally to a candidate, job, application, and/or client.",
                false,
                false,
                false,
            ),
            tool_def::<UpdateCalendarEventRequest>(
                "update_calendar_event",
                "Partially update a calendar event. Omitted fields are preserved; null clears nullable fields.",
                false,
                false,
                true,
            ),
            tool_def::<DeleteCalendarEventRequest>(
                "delete_calendar_event",
                "Delete a calendar event and cascade-delete its notes.",
                false,
                true,
                true,
            ),
            tool_def::<EmptyInput>(
                "get_ocr_engine",
                "Read the active OCR engine setting (ocria-nano, tesseract, indra-ocr, off).",
                true,
                false,
                true,
            ),
            tool_def::<SetOcrEngineRequest>(
                "set_ocr_engine",
                "Persist the default OCR engine setting.",
                false,
                false,
                true,
            ),
        ]
    })
}

/// Filter registered tools according to server read-only mode.
pub fn list_tools_for_state(state: &McpState) -> Vec<Tool> {
    if state.read_only {
        all_tools()
            .iter()
            .filter(|t| {
                t.annotations
                    .as_ref()
                    .and_then(|a| a.read_only_hint)
                    .unwrap_or(false)
            })
            .cloned()
            .collect()
    } else {
        all_tools().to_vec()
    }
}

/// Lookup a single tool definition respecting read-only mode.
pub fn get_tool_for_state(state: &McpState, name: &str) -> Option<Tool> {
    let tool = all_tools().iter().find(|t| t.name == name)?;
    if state.read_only
        && !tool
            .annotations
            .as_ref()
            .and_then(|a| a.read_only_hint)
            .unwrap_or(false)
    {
        return None;
    }
    Some(tool.clone())
}

fn parse_args<T: DeserializeOwned>(arguments: Option<JsonObject>) -> Result<T, McpAppError> {
    let map = arguments.unwrap_or_default();
    serde_json::from_value(serde_json::Value::Object(map))
        .map_err(|e| McpAppError::validation(format!("Invalid tool parameters: {e}")))
}

fn json_result<T: Serialize>(value: &T) -> Result<CallToolResult, McpProtocolError> {
    let json = serde_json::to_string(value).map_err(|e| {
        tracing::error!(error = %e, "MCP tool response serialization error");
        McpProtocolError::internal_error(SANITIZED_INTERNAL_ERROR, None)
    })?;
    Ok(CallToolResult::success(vec![ContentBlock::text(json)]))
}

async fn run_typed<Req, Resp, F, Fut>(
    arguments: Option<JsonObject>,
    handler: F,
) -> Result<CallToolResult, McpProtocolError>
where
    Req: DeserializeOwned,
    Resp: Serialize,
    F: FnOnce(Req) -> Fut,
    Fut: std::future::Future<Output = Result<Resp, McpAppError>>,
{
    let req = match parse_args::<Req>(arguments) {
        Ok(r) => r,
        Err(err) => return err.into_tool_result(),
    };
    match handler(req).await {
        Ok(resp) => json_result(&resp),
        Err(err) => err.into_tool_result(),
    }
}

/// Validate read-only policy and dispatch a `tools/call` request to its domain handler.
pub async fn call_tool(
    state: &McpState,
    request: CallToolRequestParams,
) -> Result<CallToolResult, McpProtocolError> {
    let Some(tool) = all_tools().iter().find(|t| t.name == request.name) else {
        return Err(McpProtocolError::invalid_params(
            format!("Unknown tool '{}'", request.name),
            None,
        ));
    };

    let is_read_only = tool
        .annotations
        .as_ref()
        .and_then(|a| a.read_only_hint)
        .unwrap_or(false);

    if !is_read_only {
        if let Err(err) = state.ensure_writable() {
            return err.into_tool_result();
        }
    }

    if let Err(err) = check_tool_args_size(request.arguments.as_ref()) {
        return err.into_tool_result();
    }

    let args = request.arguments;
    match request.name.as_ref() {
        // Domain 1: Discovery & Pipeline
        "get_overview" => run_typed(args, |req| jobs::get_overview(state, req)).await,
        "get_job_board" => run_typed(args, |req| pipeline::get_job_board(state, req)).await,

        // Domain 2: Candidates & Resumes
        "search_candidates" => {
            run_typed(args, |req| candidates::search_candidates(state, req)).await
        }
        "get_candidate_details" => {
            run_typed(args, |req| candidates::get_candidate_details(state, req)).await
        }
        "get_resume_text" => run_typed(args, |req| resumes::get_resume_text(state, req)).await,
        "create_candidate" => run_typed(args, |req| candidates::create_candidate(state, req)).await,
        "update_candidate" => run_typed(args, |req| candidates::update_candidate(state, req)).await,
        "delete_candidate" => run_typed(args, |req| candidates::delete_candidate(state, req)).await,
        "ingest_resumes" => run_typed(args, |req| resumes::ingest_resumes(state, req)).await,
        "preview_ingest_resumes" => {
            run_typed(args, |req| resumes::preview_ingest_resumes(state, req)).await
        }
        "commit_ingest_resumes" => {
            run_typed(args, |req| resumes::commit_ingest_resumes(state, req)).await
        }
        "reparse_candidate_resume" => {
            run_typed(args, |req| resumes::reparse_candidate_resume(state, req)).await
        }
        "update_candidate_resume_text" => {
            run_typed(args, |req| {
                resumes::update_candidate_resume_text(state, req)
            })
            .await
        }
        "delete_candidate_resume" => {
            run_typed(args, |req| resumes::delete_candidate_resume(state, req)).await
        }

        // Domain 3: Clients & Jobs
        "list_clients" => run_typed(args, |req| clients::list_clients(state, req)).await,
        "get_client" => run_typed(args, |req| clients::get_client(state, req)).await,
        "create_client" => run_typed(args, |req| clients::create_client(state, req)).await,
        "update_client" => run_typed(args, |req| clients::update_client(state, req)).await,
        "delete_client" => run_typed(args, |req| clients::delete_client(state, req)).await,
        "list_jobs" => run_typed(args, |req| jobs::list_jobs(state, req)).await,
        "get_job" => run_typed(args, |req| jobs::get_job(state, req)).await,
        "create_job" => run_typed(args, |req| jobs::create_job(state, req)).await,
        "update_job" => run_typed(args, |req| jobs::update_job(state, req)).await,
        "delete_job" => run_typed(args, |req| jobs::delete_job(state, req)).await,

        // Domain 4: Pipeline & Applications
        "update_job_pipeline" => {
            run_typed(args, |req| pipeline::update_job_pipeline(state, req)).await
        }
        "submit_candidate_to_job" => {
            run_typed(args, |req| pipeline::submit_candidate_to_job(state, req)).await
        }
        "move_candidate_stage" => {
            run_typed(args, |req| pipeline::move_candidate_stage(state, req)).await
        }
        "update_application_rating" => {
            run_typed(args, |req| pipeline::update_application_rating(state, req)).await
        }
        "update_application_status" => {
            run_typed(args, |req| pipeline::update_application_status(state, req)).await
        }
        "delete_job_application" => {
            run_typed(args, |req| pipeline::delete_job_application(state, req)).await
        }

        // Domain 5: Notes
        "list_candidate_notes" => {
            run_typed(args, |req| notes::list_candidate_notes(state, req)).await
        }
        "add_candidate_note" => run_typed(args, |req| notes::add_candidate_note(state, req)).await,
        "update_candidate_note" => {
            run_typed(args, |req| notes::update_candidate_note(state, req)).await
        }
        "delete_candidate_note" => {
            run_typed(args, |req| notes::delete_candidate_note(state, req)).await
        }
        "list_client_notes" => run_typed(args, |req| notes::list_client_notes(state, req)).await,
        "add_client_note" => run_typed(args, |req| notes::add_client_note(state, req)).await,
        "update_client_note" => run_typed(args, |req| notes::update_client_note(state, req)).await,
        "delete_client_note" => run_typed(args, |req| notes::delete_client_note(state, req)).await,
        "list_job_notes" => run_typed(args, |req| notes::list_job_notes(state, req)).await,
        "add_job_note" => run_typed(args, |req| notes::add_job_note(state, req)).await,
        "update_job_note" => run_typed(args, |req| notes::update_job_note(state, req)).await,
        "delete_job_note" => run_typed(args, |req| notes::delete_job_note(state, req)).await,
        "list_event_notes" => run_typed(args, |req| notes::list_event_notes(state, req)).await,
        "add_event_note" => run_typed(args, |req| notes::add_event_note(state, req)).await,
        "update_event_note" => run_typed(args, |req| notes::update_event_note(state, req)).await,
        "delete_event_note" => run_typed(args, |req| notes::delete_event_note(state, req)).await,

        // Domain 6: Taxonomy, Sources, Tags & Skill Aliases
        "list_sources" => run_typed(args, |req| taxonomy::list_sources(state, req)).await,
        "create_source" => run_typed(args, |req| taxonomy::create_source(state, req)).await,
        "update_source" => run_typed(args, |req| taxonomy::update_source(state, req)).await,
        "delete_source" => run_typed(args, |req| taxonomy::delete_source(state, req)).await,
        "list_tags" => run_typed(args, |req| taxonomy::list_tags(state, req)).await,
        "create_tag" => run_typed(args, |req| taxonomy::create_tag(state, req)).await,
        "update_tag" => run_typed(args, |req| taxonomy::update_tag(state, req)).await,
        "delete_tag" => run_typed(args, |req| taxonomy::delete_tag(state, req)).await,
        "list_skill_aliases" => {
            run_typed(args, |req| taxonomy::list_skill_aliases(state, req)).await
        }
        "upsert_skill_alias" => {
            run_typed(args, |req| taxonomy::upsert_skill_alias(state, req)).await
        }
        "delete_skill_alias" => {
            run_typed(args, |req| taxonomy::delete_skill_alias(state, req)).await
        }
        "normalize_skills" => run_typed(args, |req| taxonomy::normalize_skills(state, req)).await,
        "retag_all_candidates" => {
            run_typed(args, |req| taxonomy::retag_all_candidates(state, req)).await
        }

        // Domain 7: Calendar & Settings
        "list_calendar_events" => {
            run_typed(args, |req| calendar::list_calendar_events(state, req)).await
        }
        "get_calendar_event" => {
            run_typed(args, |req| calendar::get_calendar_event(state, req)).await
        }
        "create_calendar_event" => {
            run_typed(args, |req| calendar::create_calendar_event(state, req)).await
        }
        "update_calendar_event" => {
            run_typed(args, |req| calendar::update_calendar_event(state, req)).await
        }
        "delete_calendar_event" => {
            run_typed(args, |req| calendar::delete_calendar_event(state, req)).await
        }
        "get_ocr_engine" => run_typed(args, |req| calendar::get_ocr_engine(state, req)).await,
        "set_ocr_engine" => run_typed(args, |req| calendar::set_ocr_engine(state, req)).await,

        _ => Err(McpProtocolError::invalid_params(
            format!("Unknown tool '{}'", request.name),
            None,
        )),
    }
}

#[cfg(test)]
mod tests {
    use localats_core::db::Database;
    use rmcp::model::ErrorCode;

    use super::*;

    #[test]
    fn test_all_tool_schemas_and_read_only_filtering() {
        let tools = all_tools();
        assert_eq!(tools.len(), 66);

        let db = Database::open_in_memory().expect("in-memory db");
        let rw_state = McpState::new(db.clone(), false);
        let ro_state = McpState::new(db, true);

        assert_eq!(list_tools_for_state(&rw_state).len(), 66);

        let ro_tools = list_tools_for_state(&ro_state);
        assert!(ro_tools.len() > 10 && ro_tools.len() < 66);
        for tool in &ro_tools {
            assert_eq!(
                tool.annotations.as_ref().and_then(|a| a.read_only_hint),
                Some(true),
                "non-read-only tool leaked into read-only list: {}",
                tool.name
            );
        }
        assert!(get_tool_for_state(&ro_state, "get_overview").is_some());
        assert!(get_tool_for_state(&ro_state, "create_client").is_none());
    }

    #[tokio::test]
    async fn test_call_tool_read_only_and_unknown_rejection() {
        let db = Database::open_in_memory().expect("in-memory db");
        let ro_state = McpState::new(db, true);

        let mut write_req = CallToolRequestParams::default();
        write_req.name = "create_client".into();
        let res = call_tool(&ro_state, write_req)
            .await
            .expect("read-only refusal returns tool error");
        assert_eq!(res.is_error, Some(true));

        let mut unknown_req = CallToolRequestParams::default();
        unknown_req.name = "nonexistent_tool".into();
        let err = call_tool(&ro_state, unknown_req)
            .await
            .expect_err("unknown tool must return invalid_params");
        assert_eq!(err.code, ErrorCode::INVALID_PARAMS);
    }
}
