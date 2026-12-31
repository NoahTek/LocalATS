use std::collections::BTreeMap;

use localats_core::models::{CalendarEventFilter, JobStatus};
use localats_core::services::ats;
use localats_core::services::skills::SkillTaxonomy;
use rmcp::model::{ReadResourceResult, Resource, ResourceContents, ResourceTemplate};
use rmcp::ErrorData as McpProtocolError;
use serde::Serialize;

use crate::dto::{
    paginate_vec, truncate_chars, CandidateDetailsResponse, CustomSkillAliasDto, GetClientResponse,
    GetJobBoardResponse, GetJobResponse, GetOverviewResponse, JobSummaryDto,
    ListCalendarEventsResponse, ListClientsResponse, ListJobsResponse, ListSourcesResponse,
    ListTagsResponse, OverviewBoardDto, SkillCategoryDto, DEFAULT_GET_RESUME_TEXT_CHARS,
    DEFAULT_LIST_LIMIT, DEFAULT_MAX_RESUME_CHARS, MAX_LIST_LIMIT,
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
        .with_description(
            "Extracted plain text of the candidate's most recent resume (capped at 12,000 characters with a truncation indicator; use get_resume_text for paginated reading).",
        )
        .with_mime_type("text/plain"),
        ResourceTemplate::new("localats://resumes/{resume_id}/text", "Resume Text by ID")
            .with_title("Resume Text by ID")
            .with_description(
                "Extracted plain text for a specific resume ID (capped at 12,000 characters with a truncation indicator; use get_resume_text for paginated reading).",
            )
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

pub(crate) fn is_valid_uuid(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (idx, &b) in bytes.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn parse_resource_id(raw: &str, entity_label: &str) -> Result<String, McpAppError> {
    let trimmed = raw.trim();
    if !is_valid_uuid(trimmed) {
        return Err(McpAppError::validation(format!(
            "Invalid {entity_label} ID '{raw}': expected a canonical UUID string."
        )));
    }
    Ok(trimmed.to_string())
}

fn format_bounded_resume_text(text: &str) -> String {
    let total_chars = text.chars().count();
    let (bounded, truncated) = truncate_chars(text, DEFAULT_GET_RESUME_TEXT_CHARS);
    if truncated {
        format!(
            "{bounded}\n\n[Truncated at {DEFAULT_GET_RESUME_TEXT_CHARS} of {total_chars} characters. Use the get_resume_text tool with offset_chars={DEFAULT_GET_RESUME_TEXT_CHARS} to read more.]"
        )
    } else {
        bounded
    }
}

fn json_resource(uri: &str, payload: &impl Serialize) -> Result<ReadResourceResult, McpAppError> {
    let text = serde_json::to_string_pretty(payload)
        .map_err(|e| McpAppError::internal(format!("Failed to serialize resource '{uri}': {e}")))?;
    Ok(ReadResourceResult::new(vec![ResourceContents::text(
        text, uri,
    )
    .with_mime_type("application/json")]))
}

fn text_resource(uri: &str, text: String) -> ReadResourceResult {
    ReadResourceResult::new(vec![
        ResourceContents::text(text, uri).with_mime_type("text/plain")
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
            let overview = ats::get_overview_data(&db)?;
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
                boards.insert(job_id.to_string(), OverviewBoardDto::from_core(board, true));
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
            Ok(ListJobsResponse::from_page(
                jobs,
                false,
                DEFAULT_LIST_LIMIT,
                0,
            ))
        })
        .await?;

    json_resource(uri, &response)
}

async fn read_clients(state: &McpState, uri: &str) -> Result<ReadResourceResult, McpAppError> {
    let response = state
        .run_blocking(|db| {
            let clients = ats::list_clients(&db, Some("active"))?;
            Ok(ListClientsResponse::from_page(
                clients,
                DEFAULT_LIST_LIMIT,
                0,
            ))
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
            Ok(ListCalendarEventsResponse::from_page(
                events,
                DEFAULT_LIST_LIMIT,
                0,
            ))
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
    job_id: String,
) -> Result<ReadResourceResult, McpAppError> {
    let response = state
        .run_blocking(move |db| {
            let job = ats::get_job(&db, &job_id)?;
            let stages = db.list_stages_for_job(&job_id).map_err(ats::map_db_err)?;
            let notes = ats::list_job_notes(&db, &job_id)?;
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
    job_id: String,
) -> Result<ReadResourceResult, McpAppError> {
    let response = state
        .run_blocking(move |db| {
            let job = ats::get_job(&db, &job_id)?;
            let board = ats::get_job_board(&db, &job_id)?;
            Ok(GetJobBoardResponse::from_core(&job, board))
        })
        .await?;

    json_resource(uri, &response)
}

async fn read_client(
    state: &McpState,
    uri: &str,
    client_id: String,
) -> Result<ReadResourceResult, McpAppError> {
    let response = state
        .run_blocking(move |db| {
            let client = ats::get_client(&db, &client_id)?;
            let notes = ats::list_client_notes(&db, &client_id)?;
            let jobs = ats::list_jobs(&db, Some(&client_id), Some("active"))?;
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
    candidate_id: String,
) -> Result<ReadResourceResult, McpAppError> {
    let response = state
        .run_blocking(move |db| {
            let details = ats::get_candidate_details(&db, &candidate_id)?.ok_or_else(|| {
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
    candidate_id: String,
) -> Result<ReadResourceResult, McpAppError> {
    let raw_text = state
        .run_blocking(move |db| {
            let resume = ats::get_latest_resume_for_candidate(&db, &candidate_id)?;
            let text = resume.raw_text.unwrap_or_default();
            if text.trim().is_empty() {
                return Err(McpAppError::not_found(format!(
                    "Latest resume {} for candidate {candidate_id} has no extracted text.",
                    resume.id
                )));
            }
            Ok(format_bounded_resume_text(&text))
        })
        .await?;

    Ok(text_resource(uri, raw_text))
}

async fn read_resume_text(
    state: &McpState,
    uri: &str,
    resume_id: String,
) -> Result<ReadResourceResult, McpAppError> {
    let raw_text = state
        .run_blocking(move |db| {
            let resume = ats::get_resume(&db, &resume_id)?;
            let text = resume.raw_text.unwrap_or_default();
            if text.trim().is_empty() {
                return Err(McpAppError::not_found(format!(
                    "Resume {resume_id} has no extracted text."
                )));
            }
            Ok(format_bounded_resume_text(&text))
        })
        .await?;

    Ok(text_resource(uri, raw_text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_resource_id_requires_canonical_uuid() {
        let valid_v7 = "01950000-0000-7000-8000-000000000001";
        assert_eq!(parse_resource_id(valid_v7, "job").unwrap(), valid_v7);
        assert_eq!(
            parse_resource_id(&format!("  {valid_v7}  "), "job").unwrap(),
            valid_v7
        );

        for invalid in [
            "",
            "   ",
            "0",
            "-1",
            "999999",
            "job-1",
            "01950000000070008000000000000001",
            "01950000-0000-7000-8000-00000000000g",
            "01950000-0000-7000-8000-000000000001-extra",
        ] {
            assert!(
                parse_resource_id(invalid, "job").is_err(),
                "expected '{invalid}' to be rejected"
            );
        }
    }

    #[test]
    fn format_bounded_resume_text_marks_truncation() {
        let short = "Short resume text";
        assert_eq!(format_bounded_resume_text(short), short);

        let long = "a".repeat(DEFAULT_GET_RESUME_TEXT_CHARS + 50);
        let formatted = format_bounded_resume_text(&long);
        assert!(formatted.contains("[Truncated at 12000 of 12050 characters."));
        assert!(formatted.contains("offset_chars=12000"));
    }

    fn seed_candidate_with_resume(raw_text: Option<&str>) -> (McpState, String, String) {
        use localats_core::models::NewCandidateProfile;

        let db = localats_core::db::Database::open_in_memory().expect("in-memory db");
        let candidate = db
            .create_candidate_profile(&NewCandidateProfile {
                first_name: "Test".to_string(),
                last_name: "Candidate".to_string(),
                email: None,
                phone: None,
                linkedin_url: None,
                current_company: None,
                current_title: None,
                location: None,
                highest_education: None,
                educations_json: None,
                total_experience_years: None,
                experiences_json: None,
                additional_links_json: None,
                certifications_json: None,
                languages_json: None,
                source: None,
                tags: None,
                notes: None,
            })
            .expect("create candidate");
        let resume = db
            .add_resume(
                &candidate.id,
                "resume.pdf",
                "blobs/resume.pdf",
                Some(128),
                raw_text,
            )
            .expect("create resume");
        (McpState::new(db, false), candidate.id, resume.id)
    }

    #[tokio::test]
    async fn resume_text_resources_return_error_when_empty_text() {
        for raw_text in [None, Some("   \n\t  ")] {
            let (state, candidate_id, resume_id) = seed_candidate_with_resume(raw_text);

            let cand_uri = format!("localats://candidates/{candidate_id}/resume");
            let cand_err = read_resource(&state, &cand_uri)
                .await
                .expect_err("expected error for empty candidate resume text");
            assert!(
                cand_err.message.contains("no extracted text"),
                "unexpected error for {raw_text:?}: {}",
                cand_err.message
            );

            let resume_uri = format!("localats://resumes/{resume_id}/text");
            let resume_err = read_resource(&state, &resume_uri)
                .await
                .expect_err("expected error for empty resume text");
            assert!(
                resume_err.message.contains("no extracted text"),
                "unexpected error for {raw_text:?}: {}",
                resume_err.message
            );
        }
    }

    #[tokio::test]
    async fn resume_text_resources_truncate_long_text() {
        let total = DEFAULT_GET_RESUME_TEXT_CHARS + 250;
        let long_text = "x".repeat(total);
        let (state, candidate_id, resume_id) = seed_candidate_with_resume(Some(&long_text));

        for uri in [
            format!("localats://candidates/{candidate_id}/resume"),
            format!("localats://resumes/{resume_id}/text"),
        ] {
            let res = read_resource(&state, &uri)
                .await
                .expect("read long resume text resource");
            assert_eq!(res.contents.len(), 1);
            match &res.contents[0] {
                ResourceContents::TextResourceContents {
                    text, mime_type, ..
                } => {
                    assert_eq!(mime_type.as_deref(), Some("text/plain"));
                    assert!(text.starts_with(&"x".repeat(DEFAULT_GET_RESUME_TEXT_CHARS)));
                    assert!(
                        text.contains(&format!(
                            "[Truncated at {DEFAULT_GET_RESUME_TEXT_CHARS} of {total} characters."
                        )),
                        "missing truncation indicator for {uri}"
                    );
                }
                other => panic!("expected text resource contents, got {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn skill_taxonomy_resource_paginates_custom_aliases() {
        let db = localats_core::db::Database::open_in_memory().expect("in-memory db");
        for i in 0..=MAX_LIST_LIMIT {
            ats::upsert_skill_alias(
                &db,
                &format!("custom-alias-{i}"),
                "Rust",
                localats_core::services::skills::SkillCategory::HardSkill,
            )
            .expect("insert custom skill alias");
        }
        let state = McpState::new(db, false);

        let res = read_resource(&state, "localats://taxonomy/skills")
            .await
            .expect("read taxonomy resource");
        let text = match &res.contents[0] {
            ResourceContents::TextResourceContents { text, .. } => text,
            other => panic!("expected text resource contents, got {other:?}"),
        };
        let payload: serde_json::Value =
            serde_json::from_str(text).expect("parse taxonomy JSON payload");
        let entries = payload["entries"].as_array().expect("entries array");
        let custom_aliases = payload["custom_aliases"]
            .as_array()
            .expect("custom_aliases array");
        assert!(entries.len() <= MAX_LIST_LIMIT);
        assert_eq!(custom_aliases.len(), MAX_LIST_LIMIT);
        assert_eq!(payload["has_more"], serde_json::json!(true));
    }
}
