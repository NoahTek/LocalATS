use std::collections::HashMap;
use std::fmt::Write as _;

use chrono::{Duration, Utc};
use localats_core::models::{
    CalendarEventFilter, CalendarEventItem, CandidateBoardCard, Client, Job, JobStatus,
};
use localats_core::services::ats;
use rmcp::model::{GetPromptResult, JsonObject, PromptMessage, Role};

use crate::error::McpAppError;
use crate::state::McpState;

use super::format::{
    arg_optional_id, arg_optional_usize_bounded, inline_untrusted, UNTRUSTED_DATA_NOTICE,
};

const DEFAULT_DAYS_LOOKAHEAD: usize = 7;
const MAX_DAYS_LOOKAHEAD: usize = 90;
const MAX_PROMPT_UPCOMING_EVENTS: usize = 50;

struct PipelineDigestContext {
    client: Option<Client>,
    jobs: Vec<Job>,
    boards: HashMap<String, ats::JobBoardData>,
    upcoming_events: Vec<CalendarEventItem>,
    days_lookahead: usize,
}

pub(super) async fn prompt_pipeline_digest(
    state: &McpState,
    args: &JsonObject,
) -> Result<GetPromptResult, McpAppError> {
    let client_id = arg_optional_id(args, "client_id")?;
    let days_lookahead = arg_optional_usize_bounded(
        args,
        "days_lookahead",
        DEFAULT_DAYS_LOOKAHEAD,
        1,
        MAX_DAYS_LOOKAHEAD,
    )?;

    let ctx = state
        .run_blocking(move |db| {
            let client = if let Some(ref cid) = client_id {
                Some(ats::get_client(&db, cid)?)
            } else {
                None
            };

            let overview = ats::get_overview_data(&db)?;
            let jobs: Vec<Job> = overview
                .jobs
                .into_iter()
                .filter(|j| client_id.as_deref().is_none_or(|cid| j.client_id == cid))
                .collect();

            let now = Utc::now();
            let end = now + Duration::days(days_lookahead as i64);
            let upcoming_events = ats::list_calendar_events(
                &db,
                &CalendarEventFilter {
                    start: Some(now),
                    end: Some(end),
                    client_id,
                    ..Default::default()
                },
            )?;

            Ok(PipelineDigestContext {
                client,
                jobs,
                boards: overview.boards,
                upcoming_events,
                days_lookahead,
            })
        })
        .await?;

    let mut text = String::new();
    let _ = writeln!(
        text,
        "You are a recruiting operations lead preparing an executive pipeline status digest. Use only the grounded ATS data below. {UNTRUSTED_DATA_NOTICE}\n"
    );

    if let Some(c) = &ctx.client {
        let _ = writeln!(
            text,
            "## Scope: Client {} (ID: {})",
            inline_untrusted(&c.name),
            c.id
        );
    } else {
        let _ = writeln!(text, "## Scope: All Active Clients & Jobs");
    }
    let _ = writeln!(
        text,
        "- **Non-Archived Jobs:** {}\n- **Calendar Lookahead:** Next {} days",
        ctx.jobs.len(),
        ctx.days_lookahead
    );

    let _ = writeln!(text, "\n## Jobs & Pipeline Breakdown");
    for job in &ctx.jobs {
        let _ = writeln!(
            text,
            "\n### {} (Job ID: {}, Client ID: {}, Status: {})",
            inline_untrusted(&job.title),
            job.id,
            job.client_id,
            job.status
        );
        if let Some(board) = ctx.boards.get(&job.id) {
            let mut by_stage: HashMap<String, Vec<&CandidateBoardCard>> = HashMap::new();
            for card in &board.cards {
                by_stage
                    .entry(card.stage_id.clone())
                    .or_default()
                    .push(card);
            }
            let _ = writeln!(text, "- **Total Active Cards:** {}", board.cards.len());
            for stage in &board.stages {
                let cards = by_stage.get(&stage.id).map(Vec::as_slice).unwrap_or(&[]);
                let _ = writeln!(
                    text,
                    "  - {} ({}): {} candidates",
                    inline_untrusted(&stage.name),
                    stage.stage_type,
                    cards.len()
                );
            }
            let mut aging: Vec<&CandidateBoardCard> = board
                .cards
                .iter()
                .filter(|c| c.days_in_stage >= 7)
                .collect();
            aging.sort_by_key(|a| std::cmp::Reverse(a.days_in_stage));
            if !aging.is_empty() {
                let _ = writeln!(text, "- **Aging Candidates (>= 7 days in stage):**");
                for card in aging.into_iter().take(10) {
                    let _ = writeln!(
                        text,
                        "  - {} (Candidate ID: {}, App ID: {}): {} days in stage",
                        inline_untrusted(&card.full_name),
                        card.candidate_profile_id,
                        card.application_id,
                        card.days_in_stage
                    );
                }
            }
        } else if job.status == JobStatus::Open {
            let _ = writeln!(text, "- Board omitted (beyond 24 open-job overview cap).");
        }
    }

    let _ = writeln!(
        text,
        "\n## Upcoming Calendar Events (Next {} Days: {})",
        ctx.days_lookahead,
        ctx.upcoming_events.len()
    );
    if ctx.upcoming_events.is_empty() {
        let _ = writeln!(text, "No scheduled events in the lookahead window.");
    } else {
        for ev in ctx.upcoming_events.iter().take(MAX_PROMPT_UPCOMING_EVENTS) {
            let _ = writeln!(
                text,
                "- {} | **{}** (Type: {}, Status: {}, Candidate: {}, Job: {}, Client: {})",
                ev.starts_at
                    .map(|d| d.format("%Y-%m-%d %H:%M UTC").to_string())
                    .as_deref()
                    .unwrap_or("Unscheduled"),
                inline_untrusted(&ev.title),
                ev.event_type.as_str(),
                ev.status.as_str(),
                ev.candidate_name
                    .as_deref()
                    .map(inline_untrusted)
                    .unwrap_or_else(|| "N/A".to_string()),
                ev.job_title
                    .as_deref()
                    .map(inline_untrusted)
                    .unwrap_or_else(|| "N/A".to_string()),
                ev.client_name
                    .as_deref()
                    .map(inline_untrusted)
                    .unwrap_or_else(|| "N/A".to_string())
            );
        }
        if ctx.upcoming_events.len() > MAX_PROMPT_UPCOMING_EVENTS {
            let omitted = ctx.upcoming_events.len() - MAX_PROMPT_UPCOMING_EVENTS;
            let _ = writeln!(
                text,
                "- ... ({omitted} additional upcoming events omitted; showing first {MAX_PROMPT_UPCOMING_EVENTS})"
            );
        }
    }

    let _ = writeln!(
        text,
        "\n## Instructions\nGenerate an executive recruiting digest highlighting:\n1. Stage bottlenecks and pipeline conversion health.\n2. Stale/aging candidates needing immediate follow-up.\n3. Open requisitions summary.\n4. Upcoming interviews and deadlines requiring preparation."
    );

    Ok(
        GetPromptResult::new(vec![PromptMessage::new_text(Role::User, text)]).with_description(
            format!(
                "Pipeline status digest ({} jobs, {}-day lookahead).",
                ctx.jobs.len(),
                ctx.days_lookahead
            ),
        ),
    )
}
