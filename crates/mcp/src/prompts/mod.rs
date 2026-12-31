mod client_shortlist;
mod format;
mod interview_prep;
mod pipeline_digest;
mod screen_candidates;
#[cfg(test)]
mod tests;

use rmcp::model::{GetPromptResult, JsonObject, Prompt, PromptArgument};
use rmcp::ErrorData as McpProtocolError;

use crate::error::McpAppError;
use crate::state::McpState;

use self::client_shortlist::prompt_client_shortlist;
use self::interview_prep::prompt_interview_prep;
use self::pipeline_digest::prompt_pipeline_digest;
use self::screen_candidates::prompt_screen_candidates;

/// Grounded recruiting workflow prompts advertised by `prompts/list`.
pub fn list_prompts() -> Vec<Prompt> {
    vec![
        Prompt::new(
            "screen_candidates_for_job",
            Some(
                "Assemble a job requisition, client context, current pipeline board, and optional talent-pool search matches to score candidate fit.",
            ),
            Some(vec![
                PromptArgument::new("job_id")
                    .with_description("Target job requisition ID.")
                    .with_required(true),
                PromptArgument::new("search_query")
                    .with_description("Optional FTS5 search query to discover additional bench candidates.")
                    .with_required(false),
                PromptArgument::new("limit")
                    .with_description("Maximum search matches to include (default 20).")
                    .with_required(false),
            ]),
        )
        .with_title("Screen Candidates for Job"),
        Prompt::new(
            "interview_prep_brief",
            Some(
                "Assemble a candidate dossier, latest resume excerpt, target job requisition, and linked calendar events into an interviewer prep brief.",
            ),
            Some(vec![
                PromptArgument::new("candidate_id")
                    .with_description("Target candidate profile ID.")
                    .with_required(true),
                PromptArgument::new("job_id")
                    .with_description("Optional job ID (auto-selected if candidate has 1 active submission).")
                    .with_required(false),
                PromptArgument::new("event_id")
                    .with_description("Optional calendar event ID to include interview logistics and notes.")
                    .with_required(false),
            ]),
        )
        .with_title("Interview Prep Brief"),
        Prompt::new(
            "pipeline_status_digest",
            Some(
                "Generate an executive recruiting digest across active jobs, stage bottlenecks, aging candidates, and upcoming calendar events.",
            ),
            Some(vec![
                PromptArgument::new("client_id")
                    .with_description("Optional client ID to scope the digest.")
                    .with_required(false),
                PromptArgument::new("days_lookahead")
                    .with_description("Calendar lookahead window in days (default 7).")
                    .with_required(false),
            ]),
        )
        .with_title("Pipeline Status Digest"),
        Prompt::new(
            "client_shortlist_summary",
            Some(
                "Compile a client-ready candidate shortlist summary for a job requisition filtered by pipeline stage types and minimum rating.",
            ),
            Some(vec![
                PromptArgument::new("job_id")
                    .with_description("Target job requisition ID.")
                    .with_required(true),
                PromptArgument::new("stage_types")
                    .with_description("Comma-separated stage types to include (default 'shortlisted,interview,offer').")
                    .with_required(false),
                PromptArgument::new("min_rating")
                    .with_description("Optional minimum application rating (1..=5).")
                    .with_required(false),
            ]),
        )
        .with_title("Client Shortlist Summary"),
    ]
}

/// Render a grounded recruiting workflow prompt by name.
pub async fn get_prompt(
    state: &McpState,
    name: &str,
    arguments: Option<JsonObject>,
) -> Result<GetPromptResult, McpProtocolError> {
    let args = arguments.unwrap_or_default();
    let result = match name {
        "screen_candidates_for_job" => prompt_screen_candidates(state, &args).await,
        "interview_prep_brief" => prompt_interview_prep(state, &args).await,
        "pipeline_status_digest" => prompt_pipeline_digest(state, &args).await,
        "client_shortlist_summary" => prompt_client_shortlist(state, &args).await,
        _ => Err(McpAppError::validation(format!(
            "Unknown prompt: '{name}'."
        ))),
    };
    result.map_err(Into::into)
}
