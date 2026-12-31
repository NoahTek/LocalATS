use std::collections::HashMap;
use std::fmt::Write as _;

use localats_core::models::{
    CandidateBoardCard, CandidateNote, CandidateProfile, Client, Job, PipelineStage, StageType,
};
use localats_core::services::ats;
use rmcp::model::{GetPromptResult, JsonObject, PromptMessage, Role};
use serde_json::Value;

use crate::error::McpAppError;
use crate::state::McpState;

use super::format::{
    arg_optional_string, arg_required_id, format_job_section, inline_untrusted, parse_i64_value,
    parse_stage_types_csv, write_fenced_block_capped, MAX_PROMPT_JSON_SECTION_CHARS,
    MAX_PROMPT_NOTES_PER_SECTION, MAX_PROMPT_NOTE_CHARS, UNTRUSTED_DATA_NOTICE,
};

struct ShortlistCandidate {
    card: CandidateBoardCard,
    stage: PipelineStage,
    profile: CandidateProfile,
}

const MAX_PROMPT_SHORTLIST_CANDIDATES: usize = 25;

struct ClientShortlistContext {
    client: Client,
    job: Job,
    stage_types: Vec<StageType>,
    min_rating: Option<i32>,
    candidates: Vec<ShortlistCandidate>,
    total_matching: usize,
}

pub(super) async fn prompt_client_shortlist(
    state: &McpState,
    args: &JsonObject,
) -> Result<GetPromptResult, McpAppError> {
    let job_id = arg_required_id(args, "job_id")?;
    let stage_types = parse_stage_types_csv(arg_optional_string(args, "stage_types")?)?;
    let min_rating = match args.get("min_rating") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.trim().is_empty() => None,
        Some(val) => {
            let r = parse_i64_value(val, "min_rating")?;
            if (1..=5).contains(&r) {
                Some(r as i32)
            } else {
                return Err(McpAppError::validation(format!(
                    "Argument 'min_rating' must be between 1 and 5 (got {r})."
                )));
            }
        }
    };

    let stage_types_for_db = stage_types.clone();
    let ctx = state
        .run_blocking(move |db| {
            let job = ats::get_job(&db, &job_id)?;
            let client = ats::get_client(&db, &job.client_id)?;
            let board = ats::get_job_board(&db, &job_id)?;

            let stage_map: HashMap<String, PipelineStage> = board
                .stages
                .into_iter()
                .map(|s| (s.id.clone(), s))
                .collect();

            let mut candidates = Vec::new();
            let mut total_matching = 0usize;
            for card in board.cards {
                let Some(stage) = stage_map.get(&card.stage_id).cloned() else {
                    continue;
                };
                if !stage_types_for_db.contains(&stage.stage_type) {
                    continue;
                }
                if let Some(min_r) = min_rating {
                    if card.rating.unwrap_or(0) < min_r {
                        continue;
                    }
                }
                total_matching += 1;
                if candidates.len() >= MAX_PROMPT_SHORTLIST_CANDIDATES {
                    continue;
                }
                if let Some(profile) = db
                    .get_candidate_profile(&card.candidate_profile_id)
                    .map_err(ats::map_db_err)?
                {
                    candidates.push(ShortlistCandidate {
                        card,
                        stage,
                        profile,
                    });
                }
            }

            Ok(ClientShortlistContext {
                client,
                job,
                stage_types: stage_types_for_db,
                min_rating,
                candidates,
                total_matching,
            })
        })
        .await?;

    let mut text = String::new();
    let _ = writeln!(
        text,
        "You are an executive search partner compiling a client-ready candidate shortlist summary. Use only the grounded ATS data below. {UNTRUSTED_DATA_NOTICE}\n"
    );
    format_job_section(&mut text, &ctx.job, Some(&ctx.client), &[]);

    let stage_filter_str: Vec<String> = ctx.stage_types.iter().map(ToString::to_string).collect();
    let _ = writeln!(
        text,
        "\n## Shortlist Filter\n- **Stage Types:** {}\n- **Minimum Rating:** {}\n- **Matching Candidates:** {}",
        stage_filter_str.join(", "),
        ctx.min_rating
            .map(|r| format!("{r}/5"))
            .unwrap_or_else(|| "None".to_string()),
        ctx.total_matching
    );

    if ctx.candidates.is_empty() {
        let _ = writeln!(
            text,
            "\nNo candidates on this job board matched the requested stage types and rating filter."
        );
    } else {
        for item in &ctx.candidates {
            let p = &item.profile;
            let _ = writeln!(
                text,
                "\n### {} (Candidate ID: {}, Stage: {} [{}], Rating: {}, Days in Stage: {})",
                inline_untrusted(&p.full_name()),
                p.id,
                inline_untrusted(&item.stage.name),
                item.stage.stage_type,
                item.card
                    .rating
                    .map(|r| format!("{r}/5"))
                    .unwrap_or_else(|| "Unrated".to_string()),
                item.card.days_in_stage
            );
            let _ = writeln!(
                text,
                "- **Current Role:** {} @ {}",
                p.current_title
                    .as_deref()
                    .map(inline_untrusted)
                    .unwrap_or_else(|| "Unspecified".to_string()),
                p.current_company
                    .as_deref()
                    .map(inline_untrusted)
                    .unwrap_or_else(|| "Unspecified".to_string())
            );
            if let Some(loc) = &p.location {
                let _ = writeln!(text, "- **Location:** {}", inline_untrusted(loc));
            }
            if let Some(exp) = p.total_experience_years {
                let _ = writeln!(text, "- **Total Experience:** {exp:.1} years");
            }
            if let Some(edu) = &p.highest_education {
                let _ = writeln!(text, "- **Education:** {}", inline_untrusted(edu));
            }
            if let Some(tags) = &p.tags {
                let _ = writeln!(text, "- **Skills / Tags:** {}", inline_untrusted(tags));
            }
            if let Some(exp_json) = &p.experiences_json {
                let _ = writeln!(text, "- **Experiences:**");
                write_fenced_block_capped(
                    &mut text,
                    "json",
                    exp_json,
                    MAX_PROMPT_JSON_SECTION_CHARS,
                );
            }
            let pinned_notes: Vec<&CandidateNote> =
                item.card.notes.iter().filter(|n| n.pinned).collect();
            if !pinned_notes.is_empty() {
                let _ = writeln!(text, "- **Pinned Recruiter Notes:**");
                for note in pinned_notes.iter().take(MAX_PROMPT_NOTES_PER_SECTION) {
                    let _ = writeln!(text, "  - Note:");
                    write_fenced_block_capped(
                        &mut text,
                        "text",
                        &note.content,
                        MAX_PROMPT_NOTE_CHARS,
                    );
                }
            }
        }
        if ctx.total_matching > ctx.candidates.len() {
            let omitted = ctx.total_matching - ctx.candidates.len();
            let _ = writeln!(
                text,
                "\n*Note: Showing first {} of {} matching candidates ({omitted} omitted).*",
                ctx.candidates.len(),
                ctx.total_matching
            );
        }
    }

    let _ = writeln!(
        text,
        "\n## Instructions\nWrite a polished, client-ready shortlist brief comparing the top candidates, highlighting key strengths, location/compensation alignment, and recommended next scheduling steps."
    );

    Ok(
        GetPromptResult::new(vec![PromptMessage::new_text(Role::User, text)]).with_description(
            format!(
                "Client shortlist summary for {} ({} candidates).",
                inline_untrusted(&ctx.job.title),
                ctx.candidates.len()
            ),
        ),
    )
}
