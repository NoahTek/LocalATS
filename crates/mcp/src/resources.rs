use std::collections::{BTreeMap, HashMap};

use localats_core::models::{CalendarEventFilter, JobStatus};
use localats_core::services::ats;
use localats_core::services::skills::SkillTaxonomy;
use rmcp::ErrorData as McpProtocolError;
use rmcp::model::{ReadResourceResult, Resource, ResourceContents, ResourceTemplate};
use serde::Serialize;

use crate::dto::{
    CandidateBoardCardDto, CandidateDetailsResponse, CustomSkillAliasDto,
    DEFAULT_GET_RESUME_TEXT_CHARS, DEFAULT_LIST_LIMIT, DEFAULT_MAX_RESUME_CHARS, GetClientResponse,
    GetJobBoardResponse, GetJobResponse, GetOverviewResponse, JobSummaryDto,
    ListCalendarEventsResponse, ListClientsResponse, ListJobsResponse, ListSourcesResponse,
    ListTagsResponse, MAX_LIST_LIMIT, OverviewBoardDto, OverviewStageDto, SkillCategoryDto,
    paginate_vec, truncate_chars,
};
use crate::error::McpAppError;
use crate::state::McpState;

/// Static read-only resources advertised by `resources/list`.
pub fn list_resources() -> Vec<Resource> {
    vec![
        Resource::new("localats://overview", "Workspace Overview")
            .with_title("Workspace Overview")
            .with_description("Non-archived jobs and Kanban boards for up to 24 open jobs.")
            .with_mime_type("application/json"),
        Resource::new("localats://jobs", "Active Jobs")
            .with_title("Active Jobs")
            .with_description("All non-archived job requisitions.")
            .with_mime_type("application/json"),
        Resource::new("localats://clients", "Active Clients")
            .with_title("Active Clients")
            .with_description("All active client accounts.")
            .with_mime_type("application/json"),
        Resource::new("localats://calendar/events", "Calendar Events")
            .with_title("Calendar Events")
            .with_description("Scheduled and upcoming calendar events ordered by starts_at ASC.")
            .with_mime_type("application/json"),
        Resource::new("localats://taxonomy/skills", "Skill Taxonomy")
            .with_title("Skill Taxonomy")
            .with_description("Bundled skill taxonomy entries plus custom recruiter skill aliases.")
            .with_mime_type("application/json"),
        Resource::new("localats://sources", "Candidate Sources")
            .with_title("Candidate Sources")
            .with_description("Configured candidate sourcing channels.")
            .with_mime_type("application/json"),
        Resource::new("localats://tags", "Candidate Tags")
            .with_title("Candidate Tags")
            .with_description("Normalized candidate tags with candidate usage counts.")
            .with_mime_type("application/json"),
    ]
}

/// URI templates advertised by `resources/templates/list`.
pub fn list_resource_templates() -> Vec<ResourceTemplate> {
    vec![
        ResourceTemplate::new("localats://jobs/{job_id}", "Job Requisition")
            .with_title("Job Requisition")
            .with_description("Job metadata, ordered pipeline stages, and job notes.")
            .with_mime_type("application/json"),
        ResourceTemplate::new("localats://jobs/{job_id}/board", "Job Pipeline Board")
            .with_title("Job Pipeline Board")
            .with_description("Ordered pipeline stages and candidate cards for a job.")
            .with_mime_type("application/json"),
        ResourceTemplate::new("localats://clients/{client_id}", "Client Account")
            .with_title("Client Account")
            .with_description("Client details, client notes, and client jobs.")
            .with_mime_type("application/json"),
        ResourceTemplate::new("localats://candidates/{candidate_id}", "Candidate Profile")
            .with_title("Candidate Profile")
            .with_description(
                "Candidate profile, submissions, notes, and resume metadata (without full raw_text).",
            )
            .with_mime_type("application/json"),
        ResourceTemplate::new(
            "localats://candidates/{candidate_id}/resume",
            "Candidate Latest Resume Text",
        )
        .with_title("Candidate Latest Resume Text")
        .with_description("Full extracted plain text of the candidate's most recent resume.")
        .with_mime_type("text/plain"),
        ResourceTemplate::new("localats://resumes/{resume_id}/text", "Resume Text by ID")
            .with_title("Resume Text by ID")
            .with_description("Full extracted plain text for a specific resume ID.")
            .with_mime_type("text/plain"),
    ]
}

#[derive(Serialize)]
struct SkillTaxonomyEntryView<'a> {
    id: &'a str,
    canonical: &'a str,
    category: SkillCategoryDto,
    aliases: &'a [String],
    case_sensitive: bool,
    required_context: &'a [String],
}

#[derive(Serialize)]
struct SkillTaxonomyResource<'a> {
    entries: Vec<SkillTaxonomyEntryView<'a>>,
    custom_aliases: Vec<CustomSkillAliasDto>,
    has_more: bool,
}

fn parse_resource_id(raw: &str, entity_label: &str) -> Result<i64, McpAppError> {
    let id = raw.parse::<i64>().map_err(|_| {
        McpAppError::validation(format!(
            "Invalid {entity_label} ID '{raw}': expected a positive integer."
        ))
    })?;
    if id <= 0 {
        return Err(McpAppError::validation(format!(
            "Invalid {entity_label} ID '{raw}': expected a positive integer."
        )));
    }
    Ok(id)
}

fn json_resource(uri: &str, payload: &impl Serialize) -> Result<ReadResourceResult, McpAppError> {
    let text = serde_json::to_string_pretty(payload)
        .map_err(|e| McpAppError::internal(format!("Failed to serialize resource '{uri}': {e}")))?;
    Ok(ReadResourceResult::new(vec![
        ResourceContents::text(text, uri).with_mime_type("application/json"),
    ]))
}

fn text_resource(uri: &str, text: String) -> ReadResourceResult {
    ReadResourceResult::new(vec![
        ResourceContents::text(text, uri).with_mime_type("text/plain"),
    ])
}

/// Read a static or templated `localats://` resource.
pub async fn read_resource(
    state: &McpState,
    uri: &str,
) -> Result<ReadResourceResult, McpProtocolError> {
    let Some(path) = uri.strip_prefix("localats://") else {
        return Err(McpProtocolError::resource_not_found(
            format!("Unsupported resource URI '{uri}': expected localats:// scheme."),
            None,
        ));
    };

    let segments: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    let result = match segments.as_slice() {
        ["overview"] => read_overview(state, uri).await,
        ["jobs"] => read_jobs(state, uri).await,
        ["clients"] => read_clients(state, uri).await,
        ["calendar", "events"] => read_calendar_events(state, uri).await,
        ["taxonomy", "skills"] => read_skill_taxonomy(state, uri).await,
        ["sources"] => read_sources(state, uri).await,
        ["tags"] => read_tags(state, uri).await,
        ["jobs", raw_id] => {
            let job_id = parse_resource_id(raw_id, "job")?;
            read_job(state, uri, job_id).await
        }
        ["jobs", raw_id, "board"] => {
            let job_id = parse_resource_id(raw_id, "job")?;
            read_job_board(state, uri, job_id).await
        }
        ["clients", raw_id] => {
            let client_id = parse_resource_id(raw_id, "client")?;
            read_client(state, uri, client_id).await
        }
        ["candidates", raw_id] => {
            let candidate_id = parse_resource_id(raw_id, "candidate")?;
            read_candidate(state, uri, candidate_id).await
        }
        ["candidates", raw_id, "resume"] => {
            let candidate_id = parse_resource_id(raw_id, "candidate")?;
            read_candidate_resume_text(state, uri, candidate_id).await
        }
        ["resumes", raw_id, "text"] => {
            let resume_id = parse_resource_id(raw_id, "resume")?;
            read_resume_text(state, uri, resume_id).await
        }
        _ => Err(McpAppError::not_found(format!(
            "Unknown resource URI: '{uri}'."
        ))),
    };

    result.map_err(Into::into)
}

async fn read_overview(state: &McpState, uri: &str) -> Result<ReadResourceResult, McpAppError> {
    let response = state
        .run_blocking(|db| {
            let overview = ats::get_overview_data(&db).map_err(|e| ats::map_ats_err_str(&e))?;
            let open_jobs_with_boards = overview
                .jobs
                .iter()
                .filter(|j| j.status == JobStatus::Open && overview.boards.contains_key(&j.id))
                .count();
            let jobs: Vec<JobSummaryDto> = overview
                .jobs
                .iter()
                .map(|j| JobSummaryDto::from_job(j, false))
                .collect();

            let mut boards = BTreeMap::new();
            for (job_id, board) in overview.boards {
                let mut counts_by_stage: HashMap<i64, usize> = HashMap::new();
                for card in &board.cards {
                    *counts_by_stage.entry(card.stage_id).or_insert(0) += 1;
                }
                let stages = board
                    .stages
                    .into_iter()
                    .map(|s| OverviewStageDto {
                        candidate_count: counts_by_stage.get(&s.id).copied().unwrap_or(0),
                        id: s.id,
                        name: s.name,
                        position: s.position,
                        stage_type: s.stage_type.into(),
                    })
                    .collect();
                let cards: Vec<CandidateBoardCardDto> =
                    board.cards.into_iter().map(Into::into).collect();
                boards.insert(
                    job_id.to_string(),
                    OverviewBoardDto {
                        stages,
                        cards: Some(cards),
                    },
                );
            }

            Ok(GetOverviewResponse {
                total_jobs: jobs.len(),
                open_jobs_with_boards,
                jobs,
                boards,
            })
        })
        .await?;

    json_resource(uri, &response)
}

async fn read_jobs(state: &McpState, uri: &str) -> Result<ReadResourceResult, McpAppError> {
    let response = state
        .run_blocking(|db| {
            let jobs = ats::list_jobs(&db, None, Some("active"))?;
            let (page, has_more) = paginate_vec(jobs, DEFAULT_LIST_LIMIT, 0);
            let projected: Vec<JobSummaryDto> = page
                .iter()
                .map(|j| JobSummaryDto::from_job(j, false))
                .collect();
            let total_returned = projected.len();
            Ok(ListJobsResponse {
                jobs: projected,
                total_returned,
                has_more,
            })
        })
        .await?;

    json_resource(uri, &response)
}

async fn read_clients(state: &McpState, uri: &str) -> Result<ReadResourceResult, McpAppError> {
    let response = state
        .run_blocking(|db| {
            let clients = ats::list_clients(&db, Some("active"))?;
            let (page, has_more) = paginate_vec(clients, DEFAULT_LIST_LIMIT, 0);
            let projected: Vec<_> = page.into_iter().map(Into::into).collect();
            let total_returned = projected.len();
            Ok(ListClientsResponse {
                clients: projected,
                total_returned,
                has_more,
            })
        })
        .await?;

    json_resource(uri, &response)
}

async fn read_calendar_events(
    state: &McpState,
    uri: &str,
) -> Result<ReadResourceResult, McpAppError> {
    let response = state
        .run_blocking(|db| {
            let events = ats::list_calendar_events(&db, &CalendarEventFilter::default())?;
            let (page, has_more) = paginate_vec(events, DEFAULT_LIST_LIMIT, 0);
            let projected: Vec<_> = page.into_iter().map(Into::into).collect();
            let total_returned = projected.len();
            Ok(ListCalendarEventsResponse {
                events: projected,
                total_returned,
                has_more,
            })
        })
        .await?;

    json_resource(uri, &response)
}

async fn read_skill_taxonomy(
    state: &McpState,
    uri: &str,
) -> Result<ReadResourceResult, McpAppError> {
    let aliases = state
        .run_blocking(|db| Ok(ats::list_skill_aliases(&db)?))
        .await?;

    let all_entries = SkillTaxonomy::global().entries();
    let entries_has_more = all_entries.len() > MAX_LIST_LIMIT;
    let entries = all_entries
        .iter()
        .take(MAX_LIST_LIMIT)
        .map(|entry| SkillTaxonomyEntryView {
            id: &entry.id,
            canonical: &entry.canonical,
            category: entry.category.into(),
            aliases: &entry.aliases,
            case_sensitive: entry.case_sensitive,
            required_context: &entry.required_context,
        })
        .collect();

    let (custom_aliases, aliases_has_more) = paginate_vec(aliases, MAX_LIST_LIMIT, 0);
    let payload = SkillTaxonomyResource {
        entries,
        custom_aliases: custom_aliases.into_iter().map(Into::into).collect(),
        has_more: entries_has_more || aliases_has_more,
    };

    json_resource(uri, &payload)
}

async fn read_sources(state: &McpState, uri: &str) -> Result<ReadResourceResult, McpAppError> {
    let response = state
        .run_blocking(|db| {
            let sources = ats::list_sources(&db)?;
            Ok(ListSourcesResponse {
                sources: sources.into_iter().map(Into::into).collect(),
            })
        })
        .await?;

    json_resource(uri, &response)
}

async fn read_tags(state: &McpState, uri: &str) -> Result<ReadResourceResult, McpAppError> {
    let response = state
        .run_blocking(|db| {
            let tags = ats::list_tags(&db)?;
            Ok(ListTagsResponse {
                tags: tags.into_iter().map(Into::into).collect(),
            })
        })
        .await?;

    json_resource(uri, &response)
}

async fn read_job(
    state: &McpState,
    uri: &str,
    job_id: i64,
) -> Result<ReadResourceResult, McpAppError> {
    let response = state
        .run_blocking(move |db| {
            let job = ats::get_job(&db, job_id)?;
            let stages = db.list_stages_for_job(job_id).map_err(ats::map_db_err)?;
            let notes = ats::list_job_notes(&db, job_id)?;
            Ok(GetJobResponse {
                job: job.into(),
                stages: Some(stages.into_iter().map(Into::into).collect()),
                notes: Some(notes.into_iter().map(Into::into).collect()),
            })
        })
        .await?;

    json_resource(uri, &response)
}

async fn read_job_board(
    state: &McpState,
    uri: &str,
    job_id: i64,
) -> Result<ReadResourceResult, McpAppError> {
    let response = state
        .run_blocking(move |db| {
            let job = ats::get_job(&db, job_id)?;
            let board = ats::get_job_board(&db, job_id).map_err(|e| ats::map_ats_err_str(&e))?;
            Ok(GetJobBoardResponse {
                job: JobSummaryDto::from_job(&job, false),
                stages: board.stages.into_iter().map(Into::into).collect(),
                cards: board.cards.into_iter().map(Into::into).collect(),
            })
        })
        .await?;

    json_resource(uri, &response)
}

async fn read_client(
    state: &McpState,
    uri: &str,
    client_id: i64,
) -> Result<ReadResourceResult, McpAppError> {
    let response = state
        .run_blocking(move |db| {
            let client = ats::get_client(&db, client_id)?;
            let notes = ats::list_client_notes(&db, client_id)?;
            let jobs = ats::list_jobs(&db, Some(client_id), Some("active"))?;
            Ok(GetClientResponse {
                client: client.into(),
                notes: Some(notes.into_iter().map(Into::into).collect()),
                jobs: Some(jobs.into_iter().map(Into::into).collect()),
            })
        })
        .await?;

    json_resource(uri, &response)
}

async fn read_candidate(
    state: &McpState,
    uri: &str,
    candidate_id: i64,
) -> Result<ReadResourceResult, McpAppError> {
    let response = state
        .run_blocking(move |db| {
            let details = ats::get_candidate_details(&db, candidate_id)
                .map_err(|e| ats::map_ats_err_str(&e))?
                .ok_or_else(|| {
                    McpAppError::not_found(format!("Candidate {candidate_id} not found"))
                })?;
            Ok(CandidateDetailsResponse::from_core(
                details,
                false,
                DEFAULT_MAX_RESUME_CHARS,
            ))
        })
        .await?;

    json_resource(uri, &response)
}

async fn read_candidate_resume_text(
    state: &McpState,
    uri: &str,
    candidate_id: i64,
) -> Result<ReadResourceResult, McpAppError> {
    let raw_text = state
        .run_blocking(move |db| {
            let resume = ats::get_latest_resume_for_candidate(&db, candidate_id)?;
            let text = resume.raw_text.unwrap_or_default();
            if text.trim().is_empty() {
                return Err(McpAppError::not_found(format!(
                    "Latest resume {} for candidate {candidate_id} has no extracted text.",
                    resume.id
                )));
            }
            let (bounded, _) = truncate_chars(&text, DEFAULT_GET_RESUME_TEXT_CHARS);
            Ok(bounded)
        })
        .await?;

    Ok(text_resource(uri, raw_text))
}

async fn read_resume_text(
    state: &McpState,
    uri: &str,
    resume_id: i64,
) -> Result<ReadResourceResult, McpAppError> {
    let raw_text = state
        .run_blocking(move |db| {
            let resume = ats::get_resume(&db, resume_id)?;
            let text = resume.raw_text.unwrap_or_default();
            if text.trim().is_empty() {
                return Err(McpAppError::not_found(format!(
                    "Resume {resume_id} has no extracted text."
                )));
            }
            let (bounded, _) = truncate_chars(&text, DEFAULT_GET_RESUME_TEXT_CHARS);
            Ok(bounded)
        })
        .await?;

    Ok(text_resource(uri, raw_text))
}
