use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;

use localats_core::models::{
    CandidateBoardCard, CandidatePoolEntry, Client, Job, JobNote, PipelineStage,
};
use localats_core::services::ats;
use rmcp::model::{GetPromptResult, JsonObject, PromptMessage, Role};

use crate::error::McpAppError;
use crate::state::McpState;

use super::format::{
    arg_optional_string, arg_optional_usize_bounded, arg_required_id, format_job_section,
    inline_untrusted, write_fenced_block, write_fenced_block_capped, MAX_PROMPT_NOTE_CHARS,
    MAX_PROMPT_SNIPPET_CHARS, UNTRUSTED_DATA_NOTICE,
};

const DEFAULT_SEARCH_LIMIT: usize = 20;
const MAX_SEARCH_LIMIT: usize = 100;
const MAX_PROMPT_SEARCH_QUERY_BYTES: usize = 1_024;

struct ScreenCandidatesContext {
    job: Job,
    client: Client,
    notes: Vec<JobNote>,
    stages: Vec<PipelineStage>,
    cards: Vec<CandidateBoardCard>,
    pool_matches: Vec<CandidatePoolEntry>,
}

pub(super) async fn prompt_screen_candidates(
    state: &McpState,
    args: &JsonObject,
) -> Result<GetPromptResult, McpAppError> {
    let job_id = arg_required_id(args, "job_id")?;
    let search_query = arg_optional_string(args, "search_query")?;
    if let Some(ref q) = search_query {
        if q.len() > MAX_PROMPT_SEARCH_QUERY_BYTES {
            return Err(McpAppError::validation(format!(
                "Argument 'search_query' exceeds maximum allowed size of {MAX_PROMPT_SEARCH_QUERY_BYTES} bytes (got {}).",
                q.len()
            )));
        }
    }
    let limit =
        arg_optional_usize_bounded(args, "limit", DEFAULT_SEARCH_LIMIT, 1, MAX_SEARCH_LIMIT)?;
    let search_query_for_db = search_query.clone();

    let ctx = state
        .run_blocking(move |db| {
            let job = ats::get_job(&db, &job_id)?;
            let client = ats::get_client(&db, &job.client_id)?;
            let notes = ats::list_job_notes(&db, &job_id)?;
            let board = ats::get_job_board(&db, &job_id)?;

            let pool_matches = if let Some(ref query) = search_query_for_db {
                let submitted_ids: HashSet<String> = board
                    .cards
                    .iter()
                    .map(|c| c.candidate_profile_id.clone())
                    .collect();
                let fetch_limit = limit.saturating_add(submitted_ids.len());
                let (entries, _) = ats::query_talent_pool_paged(
                    &db,
                    query,
                    None,
                    Some("active"),
                    None,
                    fetch_limit,
                    0,
                )?;
                entries
                    .into_iter()
                    .filter(|e| !submitted_ids.contains(&e.profile.id))
                    .take(limit)
                    .collect()
            } else {
                Vec::new()
            };

            Ok(ScreenCandidatesContext {
                job,
                client,
                notes,
                stages: board.stages,
                cards: board.cards,
                pool_matches,
            })
        })
        .await?;

    let mut text = String::new();
    let _ = writeln!(
        text,
        "You are an expert technical recruiter. Evaluate candidate fit for the following job requisition using only the grounded ATS data below. {UNTRUSTED_DATA_NOTICE}\n"
    );
    format_job_section(&mut text, &ctx.job, Some(&ctx.client), &ctx.notes);

    let mut cards_by_stage: HashMap<String, Vec<&CandidateBoardCard>> = HashMap::new();
    for card in &ctx.cards {
        cards_by_stage
            .entry(card.stage_id.clone())
            .or_default()
            .push(card);
    }

    let _ = writeln!(
        text,
        "\n## Current Pipeline Board ({} candidates across {} stages)",
        ctx.cards.len(),
        ctx.stages.len()
    );
    for stage in &ctx.stages {
        let stage_cards = cards_by_stage
            .get(&stage.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let _ = writeln!(
            text,
            "\n### Stage: {} (type: {}, ID: {}, count: {})",
            inline_untrusted(&stage.name),
            stage.stage_type,
            stage.id,
            stage_cards.len()
        );
        for card in stage_cards {
            let role = match (&card.current_title, &card.current_company) {
                (Some(t), Some(c)) => format!("{} @ {}", inline_untrusted(t), inline_untrusted(c)),
                (Some(t), None) => inline_untrusted(t),
                (None, Some(c)) => inline_untrusted(c),
                (None, None) => "Title/Company unspecified".to_string(),
            };
            let rating = card
                .rating
                .map(|r| format!("{r}/5"))
                .unwrap_or_else(|| "Unrated".to_string());
            let tags = card
                .tags
                .as_deref()
                .map(inline_untrusted)
                .unwrap_or_else(|| "None".to_string());
            let _ = writeln!(
                text,
                "- **{}** (Candidate ID: {}, Application ID: {}, Role: {}, Rating: {}, Days in stage: {}, Tags: {})",
                inline_untrusted(&card.full_name),
                card.candidate_profile_id,
                card.application_id,
                role,
                rating,
                card.days_in_stage,
                tags
            );
            for note in card.notes.iter().take(3) {
                let pin = if note.pinned { "[PINNED] " } else { "" };
                let _ = writeln!(text, "  - {pin}Note:");
                write_fenced_block_capped(&mut text, "text", &note.content, MAX_PROMPT_NOTE_CHARS);
            }
        }
    }

    if let Some(query) = search_query {
        let _ = writeln!(
            text,
            "\n## Talent Pool Search Matches ({} unsubmitted matches)",
            ctx.pool_matches.len()
        );
        let _ = writeln!(text, "Search Query:");
        write_fenced_block(&mut text, "text", &query);
        if ctx.pool_matches.is_empty() {
            let _ = writeln!(text, "No additional unsubmitted active candidates matched.");
        } else {
            for entry in &ctx.pool_matches {
                let p = &entry.profile;
                let exp = p
                    .total_experience_years
                    .map(|y| format!("{y:.1} yrs"))
                    .unwrap_or_else(|| "Unspecified".to_string());
                let _ = writeln!(
                    text,
                    "- **{}** (Candidate ID: {}, Title: {}, Company: {}, Experience: {}, Tags: {})",
                    inline_untrusted(&p.full_name()),
                    p.id,
                    p.current_title
                        .as_deref()
                        .map(inline_untrusted)
                        .unwrap_or_else(|| "N/A".to_string()),
                    p.current_company
                        .as_deref()
                        .map(inline_untrusted)
                        .unwrap_or_else(|| "N/A".to_string()),
                    exp,
                    p.tags
                        .as_deref()
                        .map(inline_untrusted)
                        .unwrap_or_else(|| "None".to_string())
                );
                if let Some(snippet) = &entry.cv_snippet {
                    let _ = writeln!(text, "  - CV Snippet:");
                    write_fenced_block_capped(&mut text, "text", snippet, MAX_PROMPT_SNIPPET_CHARS);
                }
            }
        }
    }

    let _ = writeln!(
        text,
        "\n## Instructions\nProvide:\n1. A structured fit scorecard for each pipeline candidate and talent-pool match against the job requirements.\n2. Specific strengths, gaps/risks, and questions to verify.\n3. Recommended rating (1-5) and concrete next actions (stage moves for existing applications or new submissions for bench matches)."
    );

    Ok(
        GetPromptResult::new(vec![PromptMessage::new_text(Role::User, text)]).with_description(
            format!(
                "Screening brief for job {} (ID: {}).",
                inline_untrusted(&ctx.job.title),
                ctx.job.id
            ),
        ),
    )
}
