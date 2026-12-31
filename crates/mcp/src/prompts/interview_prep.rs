use std::collections::HashSet;
use std::fmt::Write as _;

use localats_core::models::{CalendarEventFilter, CalendarEventItem, EventNote, Job, JobNote};
use localats_core::services::ats::{self, CandidateDetails};
use rmcp::model::{GetPromptResult, JsonObject, PromptMessage, Role};

use crate::dto::{truncate_chars, DEFAULT_GET_RESUME_TEXT_CHARS};
use crate::error::McpAppError;
use crate::state::McpState;

use super::format::{
    arg_optional_id, arg_required_id, format_job_section, inline_untrusted, write_fenced_block,
    write_fenced_block_capped, MAX_PROMPT_DESCRIPTION_CHARS, MAX_PROMPT_JSON_SECTION_CHARS,
    MAX_PROMPT_NOTES_PER_SECTION, MAX_PROMPT_NOTE_CHARS, UNTRUSTED_DATA_NOTICE,
};

const MAX_EVENTS_WITH_NOTES: usize = 20;

struct InterviewPrepContext {
    details: CandidateDetails,
    latest_resume: Option<(String, String, usize, bool)>, // (file_name, text, total_chars, truncated)
    target_job: Option<(Job, Vec<JobNote>)>,
    events: Vec<(CalendarEventItem, Vec<EventNote>)>,
}

pub(super) async fn prompt_interview_prep(
    state: &McpState,
    args: &JsonObject,
) -> Result<GetPromptResult, McpAppError> {
    let candidate_id = arg_required_id(args, "candidate_id")?;
    let job_id_arg = arg_optional_id(args, "job_id")?;
    let event_id_arg = arg_optional_id(args, "event_id")?;

    let ctx = state
        .run_blocking(move |db| {
            let details = ats::get_candidate_details(&db, &candidate_id)?.ok_or_else(|| {
                McpAppError::not_found(format!("Candidate {candidate_id} not found"))
            })?;

            let latest_resume = match ats::get_latest_resume_for_candidate(&db, &candidate_id) {
                Ok(resume) => {
                    let raw = resume.raw_text.unwrap_or_default();
                    let total_chars = raw.chars().count();
                    if raw.trim().is_empty() {
                        None
                    } else {
                        let (excerpt, truncated) =
                            truncate_chars(&raw, DEFAULT_GET_RESUME_TEXT_CHARS);
                        Some((resume.file_name, excerpt, total_chars, truncated))
                    }
                }
                Err(ats::AtsError::NotFound(_)) => None,
                Err(e) => return Err(e.into()),
            };

            let resolved_job_id = match job_id_arg {
                Some(jid) => Some(jid),
                None => {
                    let active_subs: Vec<String> = details
                        .submissions
                        .iter()
                        .filter(|s| s.status.eq_ignore_ascii_case("active"))
                        .map(|s| s.job_id.clone())
                        .collect();
                    if active_subs.len() == 1 {
                        Some(active_subs[0].clone())
                    } else {
                        None
                    }
                }
            };

            let target_job = if let Some(ref jid) = resolved_job_id {
                let job = ats::get_job(&db, jid)?;
                let notes = ats::list_job_notes(&db, jid)?;
                Some((job, notes))
            } else {
                None
            };

            let candidate_events = ats::list_calendar_events(
                &db,
                &CalendarEventFilter {
                    candidate_profile_id: Some(candidate_id.clone()),
                    ..Default::default()
                },
            )?;
            let mut events = Vec::new();
            let mut seen_event_ids = HashSet::new();
            if let Some(eid) = event_id_arg {
                let ev = candidate_events
                    .iter()
                    .find(|e| e.id == eid)
                    .cloned()
                    .map(Ok)
                    .unwrap_or_else(|| ats::get_calendar_event(&db, &eid))?;
                let notes = ats::list_event_notes(&db, &eid)?;
                seen_event_ids.insert(ev.id.clone());
                events.push((ev, notes));
            }
            for ev in candidate_events {
                if events.len() >= MAX_EVENTS_WITH_NOTES {
                    break;
                }
                if seen_event_ids.insert(ev.id.clone()) {
                    let notes = ats::list_event_notes(&db, &ev.id)?;
                    events.push((ev, notes));
                }
            }

            Ok(InterviewPrepContext {
                details,
                latest_resume,
                target_job,
                events,
            })
        })
        .await?;

    let p = &ctx.details.profile;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "You are an expert recruiting partner preparing an interviewer brief. Use only the grounded ATS data below. {UNTRUSTED_DATA_NOTICE}\n"
    );

    let _ = writeln!(
        text,
        "## Candidate Profile: {} (ID: {})",
        inline_untrusted(&p.full_name()),
        p.id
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
        let _ = writeln!(text, "- **Highest Education:** {}", inline_untrusted(edu));
    }
    if let Some(tags) = &p.tags {
        let _ = writeln!(text, "- **Skills / Tags:** {}", inline_untrusted(tags));
    }
    if let Some(bio) = &p.notes {
        let _ = writeln!(text, "- **Profile Summary Notes:**");
        write_fenced_block_capped(&mut text, "text", bio, MAX_PROMPT_NOTE_CHARS);
    }
    if let Some(exp_json) = &p.experiences_json {
        let _ = writeln!(text, "- **Parsed Experiences:**");
        write_fenced_block_capped(&mut text, "json", exp_json, MAX_PROMPT_JSON_SECTION_CHARS);
    }
    if let Some(edu_json) = &p.educations_json {
        let _ = writeln!(text, "- **Parsed Education:**");
        write_fenced_block_capped(&mut text, "json", edu_json, MAX_PROMPT_JSON_SECTION_CHARS);
    }

    if !ctx.details.submissions.is_empty() {
        let _ = writeln!(text, "\n### Submissions");
        for sub in &ctx.details.submissions {
            let _ = writeln!(
                text,
                "- Job: {} (ID: {}, Client: {}) | Stage: {} | Status: {} | Rating: {}",
                inline_untrusted(&sub.job_title),
                sub.job_id,
                inline_untrusted(&sub.client_name),
                sub.stage_name
                    .as_deref()
                    .map(inline_untrusted)
                    .unwrap_or_else(|| "Unstaged".to_string()),
                inline_untrusted(&sub.status),
                sub.rating
                    .map(|r| format!("{r}/5"))
                    .unwrap_or_else(|| "Unrated".to_string())
            );
        }
    }

    if !ctx.details.notes.is_empty() {
        let _ = writeln!(text, "\n### Candidate Notes");
        for note in ctx.details.notes.iter().take(MAX_PROMPT_NOTES_PER_SECTION) {
            let pin = if note.pinned { "[PINNED] " } else { "" };
            let _ = writeln!(text, "- {pin}({})", note.created_at.format("%Y-%m-%d"));
            write_fenced_block_capped(&mut text, "text", &note.content, MAX_PROMPT_NOTE_CHARS);
        }
        if ctx.details.notes.len() > MAX_PROMPT_NOTES_PER_SECTION {
            let _ = writeln!(
                text,
                "*(showing {MAX_PROMPT_NOTES_PER_SECTION} of {} notes)*",
                ctx.details.notes.len()
            );
        }
    }

    if let Some((file_name, excerpt, total_chars, truncated)) = &ctx.latest_resume {
        let truncation_note = if *truncated {
            format!(", truncated to {DEFAULT_GET_RESUME_TEXT_CHARS} chars")
        } else {
            String::new()
        };
        let _ = writeln!(
            text,
            "\n## Latest Resume: {} ({total_chars} chars{truncation_note})",
            inline_untrusted(file_name)
        );
        write_fenced_block(&mut text, "text", excerpt);
    } else {
        let _ = writeln!(
            text,
            "\n## Latest Resume\nNo extracted resume text available."
        );
    }

    if let Some((job, notes)) = &ctx.target_job {
        let _ = writeln!(text);
        format_job_section(&mut text, job, None, notes);
    }

    if !ctx.events.is_empty() {
        let _ = writeln!(text, "\n## Linked Calendar Events");
        for (ev, notes) in &ctx.events {
            let _ = writeln!(
                text,
                "- **{}** (Event ID: {}, Type: {}, Status: {}, Starts: {}, Location: {})",
                inline_untrusted(&ev.title),
                ev.id,
                ev.event_type.as_str(),
                ev.status.as_str(),
                ev.starts_at
                    .map(|d| d.to_rfc3339())
                    .as_deref()
                    .unwrap_or("Unscheduled (TBD)"),
                ev.location
                    .as_deref()
                    .map(inline_untrusted)
                    .unwrap_or_else(|| "Unspecified".to_string())
            );
            if let Some(desc) = &ev.description {
                let _ = writeln!(text, "  - Description:");
                write_fenced_block_capped(&mut text, "text", desc, MAX_PROMPT_DESCRIPTION_CHARS);
            }
            for note in notes.iter().take(MAX_PROMPT_NOTES_PER_SECTION) {
                let pin = if note.pinned { "[PINNED] " } else { "" };
                let _ = writeln!(text, "  - {pin}Note:");
                write_fenced_block_capped(&mut text, "text", &note.content, MAX_PROMPT_NOTE_CHARS);
            }
        }
    }

    let _ = writeln!(
        text,
        "\n## Instructions\nProduce an actionable interviewer prep brief covering:\n1. Candidate snapshot & career trajectory highlights.\n2. Alignment and potential gaps relative to the target job.\n3. Targeted technical and behavioral verification questions.\n4. Areas to probe (including any timeline, scope, or compensation/logistics items) and interview logistics."
    );

    Ok(
        GetPromptResult::new(vec![PromptMessage::new_text(Role::User, text)]).with_description(
            format!(
                "Interview prep brief for {} (ID: {}).",
                inline_untrusted(&p.full_name()),
                p.id
            ),
        ),
    )
}
