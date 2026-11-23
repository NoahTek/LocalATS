use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rgb, Context, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _,
};

use crate::app_state::AppState;
use crate::AppView;

pub fn render_inspector_view(state: &AppState, cx: &mut Context<AppView>) -> impl IntoElement {
    let candidate = match &state.selected_candidate {
        Some(c) => c,
        None => {
            return div()
                .w(px(340.0))
                .h_full()
                .bg(rgb(0x181825))
                .border_l_1()
                .border_color(rgb(0x313244))
                .p(px(20.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .text_center()
                .text_xs()
                .text_color(rgb(0x585b70))
                .child("Select a candidate to view their resume, notes, and cross-client submissions.")
                .into_any_element();
        }
    };

    let title_line = match (&candidate.current_title, &candidate.current_company) {
        (Some(t), Some(c)) => format!("{} @ {}", t, c),
        (Some(t), None) => t.clone(),
        (None, Some(c)) => c.clone(),
        (None, None) => "Candidate".to_string(),
    };

    div()
        .w(px(360.0))
        .h_full()
        .bg(rgb(0x181825))
        .border_l_1()
        .border_color(rgb(0x313244))
        .flex()
        .flex_col()
        .overflow_hidden()
        // Header
        .child(
            div()
                .bg(rgb(0x1e1e2e))
                .p(px(16.0))
                .border_b_1()
                .border_color(rgb(0x313244))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::BOLD)
                        .text_base()
                        .text_color(rgb(0xf5e0dc))
                        .child(candidate.full_name()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0xa6adc8))
                        .child(title_line),
                ),
        )
        // Scrollable Body
        .child(
            div()
                .id("inspector-body-scroll")
                .flex_1()
                .p(px(16.0))
                .gap(px(16.0))
                .flex()
                .flex_col()
                .overflow_y_scroll()
                // Action: Resume Section
                .child(if let Some(resume) = state.selected_candidate_resumes.first() {
                    let size_label = resume
                        .file_size
                        .map(|s| format!(" • {:.1} KB", s as f64 / 1024.0))
                        .unwrap_or_default();

                    div()
                        .id(ElementId::Name("btn-open-resume".into()))
                        .bg(rgb(0x89b4fa))
                        .border_1()
                        .border_color(rgb(0xb4befe))
                        .rounded(px(6.0))
                        .p(px(10.0))
                        .cursor(gpui_kit::CursorStyle::PointingHand)
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this: &mut AppView, _, _, _cx| {
                            if let Some(resume) = this.state.selected_candidate_resumes.first() {
                                let path = std::path::Path::new(&resume.file_path);
                                let _ = localats_core::services::resume::open_resume_in_external_viewer(path);
                            }
                        }))
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::BOLD)
                                .text_xs()
                                .text_color(rgb(0x11111b))
                                .child("📄 Open Resume (PDF)"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(0x1e1e2e))
                                .child(format!("{}{}", resume.file_name, size_label)),
                        )
                        .into_any_element()
                } else {
                    div()
                        .border_1()
                        .border_color(rgb(0x45475a))
                        .rounded(px(6.0))
                        .p(px(10.0))
                        .flex()
                        .flex_col()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(0x6c7086))
                                .child("📄 No resume attached"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(0x585b70))
                                .child("Use '+ Ingest CVs' to parse and attach PDF"),
                        )
                        .into_any_element()
                })
                // Contact Details
                .child(
                    div()
                        .bg(rgb(0x1e1e2e))
                        .border_1()
                        .border_color(rgb(0x313244))
                        .rounded(px(6.0))
                        .p(px(12.0))
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_xs()
                                .text_color(rgb(0xcdd6f4))
                                .child("Contact Information"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(0xa6adc8))
                                .child(format!("📧 {}", candidate.email.as_deref().unwrap_or("No email"))),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(0xa6adc8))
                                .child(format!("📞 {}", candidate.phone.as_deref().unwrap_or("No phone"))),
                        )
                        .when_some(candidate.linkedin_url.as_ref(), |el, url| {
                            el.child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(0x89b4fa))
                                    .child(format!("🔗 {}", url)),
                            )
                        }),
                )
                // Cross-Client Submissions (Overhaul Feature)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_xs()
                                .text_color(rgb(0xcdd6f4))
                                .child("Cross-Client Submissions"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .children(if state.selected_candidate_submissions.is_empty() {
                                    vec![div()
                                        .text_xs()
                                        .text_color(rgb(0x585b70))
                                        .child("Not submitted to any client jobs yet.")
                                        .into_any_element()]
                                } else {
                                    state
                                        .selected_candidate_submissions
                                        .iter()
                                        .map(|s| {
                                            div()
                                                .bg(rgb(0x1e1e2e))
                                                .border_1()
                                                .border_color(rgb(0x313244))
                                                .rounded(px(6.0))
                                                .p(px(10.0))
                                                .flex()
                                                .flex_col()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                                        .text_xs()
                                                        .text_color(rgb(0xf5e0dc))
                                                        .child(format!("{} ({})", s.job_title, s.client_name)),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(rgb(0xa6e3a1))
                                                        .child(format!("Stage: {}", s.stage_name.as_deref().unwrap_or("Applied"))),
                                                )
                                                .into_any_element()
                                        })
                                        .collect()
                                }),
                        ),
                )
                // Recruiter Notes
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_xs()
                                .text_color(rgb(0xcdd6f4))
                                .child("Recruiter Notes"),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .children(if state.selected_candidate_notes.is_empty() {
                                    vec![div()
                                        .text_xs()
                                        .text_color(rgb(0x585b70))
                                        .child("No notes added yet.")
                                        .into_any_element()]
                                } else {
                                    state
                                        .selected_candidate_notes
                                        .iter()
                                        .map(|n| {
                                            div()
                                                .bg(rgb(0x1e1e2e))
                                                .border_1()
                                                .border_color(rgb(0x313244))
                                                .rounded(px(6.0))
                                                .p(px(8.0))
                                                .text_xs()
                                                .text_color(rgb(0xcdd6f4))
                                                .child(n.content.clone())
                                                .into_any_element()
                                        })
                                        .collect()
                                }),
                        ),
                ),
        )
        .into_any_element()
}
