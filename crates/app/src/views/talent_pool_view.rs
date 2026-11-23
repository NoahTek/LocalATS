use gpui_kit::{
    div, px, rgb, Context, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _,
};
use localats_core::models::CandidateProfile;

use crate::app_state::AppState;
use crate::AppView;

pub fn render_talent_pool_view(state: &AppState, cx: &mut Context<AppView>) -> impl IntoElement {
    div()
        .flex_1()
        .h_full()
        .p(px(20.0))
        .flex()
        .flex_col()
        .gap(px(16.0))
        // Banner Header
        .child(
            div()
                .bg(rgb(0x181825))
                .border_1()
                .border_color(rgb(0x313244))
                .rounded(px(8.0))
                .p(px(16.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::BOLD)
                                .text_base()
                                .text_color(rgb(0xcdd6f4))
                                .child("👥 Global Talent Pool Bench"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(0xa6adc8))
                                .child("Manage your agency's candidate bench, parse resumes with auto-fill, and submit candidates across client jobs."),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id(ElementId::Name("btn-bench-bulk-ingest".into()))
                                .bg(rgb(0x313244))
                                .border_1()
                                .border_color(rgb(0x45475a))
                                .rounded(px(6.0))
                                .px(px(12.0))
                                .py(px(6.0))
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(rgb(0xcdd6f4))
                                .child("📁 Bulk Ingest"),
                        )
                        .child(
                            div()
                                .id(ElementId::Name("btn-bench-add-candidate".into()))
                                .bg(rgb(0x89b4fa))
                                .rounded(px(6.0))
                                .px(px(12.0))
                                .py(px(6.0))
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(rgb(0x11111b))
                                .child("+ Add Candidate"),
                        ),
                ),
        )
        // Table Header
        .child(
            div()
                .bg(rgb(0x181825))
                .border_1()
                .border_color(rgb(0x313244))
                .rounded(px(8.0))
                .flex_1()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(
                    div()
                        .bg(rgb(0x1e1e2e))
                        .border_b_1()
                        .border_color(rgb(0x313244))
                        .px(px(16.0))
                        .py(px(10.0))
                        .flex()
                        .flex_row()
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(rgb(0xa6adc8))
                        .child(div().w(px(280.0)).child("CANDIDATE"))
                        .child(div().w(px(240.0)).child("CONTACT"))
                        .child(div().w(px(160.0)).child("SOURCE"))
                        .child(div().flex_1().child("SUBMISSIONS"))
                        .child(div().w(px(120.0)).child("ACTIONS")),
                )
                // Candidate Rows
                .child(
                    div()
                        .id("talent-rows-scroll")
                        .flex_1()
                        .overflow_y_scroll()
                        .children(if state.talent_pool.is_empty() {
                            vec![div()
                                .p(px(24.0))
                                .text_center()
                                .text_sm()
                                .text_color(rgb(0x6c7086))
                                .child("No candidates in the talent pool yet.")
                                .into_any_element()]
                        } else {
                            state
                                .talent_pool
                                .iter()
                                .map(|c| render_talent_row(c, state.selected_candidate_id, cx))
                                .collect()
                        }),
                ),
        )
}

fn render_talent_row(
    c: &CandidateProfile,
    selected_id: Option<i64>,
    cx: &mut Context<AppView>,
) -> gpui_kit::AnyElement {
    let candidate_id = c.id;
    let is_selected = Some(candidate_id) == selected_id;
    let bg_color = if is_selected {
        rgb(0x313244)
    } else {
        rgb(0x1e1e2e)
    };

    let title_line = match (&c.current_title, &c.current_company) {
        (Some(t), Some(comp)) => format!("{} @ {}", t, comp),
        (Some(t), None) => t.clone(),
        (None, Some(comp)) => comp.clone(),
        (None, None) => "Available".to_string(),
    };

    let email = c.email.clone().unwrap_or_else(|| "—".to_string());
    let phone = c.phone.clone().unwrap_or_else(|| "—".to_string());

    div()
        .id(ElementId::NamedInteger("talent-row".into(), c.id as u64))
        .bg(bg_color)
        .border_b_1()
        .border_color(rgb(0x313244))
        .px(px(16.0))
        .py(px(10.0))
        .flex()
        .flex_row()
        .items_center()
        .cursor(gpui_kit::CursorStyle::PointingHand)
        .on_mouse_down(MouseButton::Left, cx.listener(move |this: &mut AppView, _, _, cx| {
            this.state.select_candidate(candidate_id);
            cx.notify();
        }))
        // Candidate Name & Title
        .child(
            div()
                .w(px(280.0))
                .flex()
                .flex_col()
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_sm()
                        .text_color(rgb(0xcdd6f4))
                        .child(c.full_name()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0x6c7086))
                        .child(title_line),
                ),
        )
        // Contact
        .child(
            div()
                .w(px(240.0))
                .flex()
                .flex_col()
                .text_xs()
                .child(
                    div()
                        .text_color(rgb(0xbac2de))
                        .child(email),
                )
                .child(
                    div()
                        .text_color(rgb(0x6c7086))
                        .child(phone),
                ),
        )
        // Source
        .child(
            div()
                .w(px(160.0))
                .child(
                    div()
                        .bg(rgb(0x313244))
                        .rounded(px(4.0))
                        .px(px(8.0))
                        .py(px(2.0))
                        .text_xs()
                        .text_color(rgb(0x89b4fa))
                        .child(c.source.clone()),
                ),
        )
        // Submissions Button
        .child(
            div()
                .flex_1()
                .child(
                    div()
                        .bg(rgb(0x313244))
                        .border_1()
                        .border_color(rgb(0x45475a))
                        .rounded(px(6.0))
                        .px(px(10.0))
                        .py(px(4.0))
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(rgb(0xa6e3a1))
                        .child("Submit to Job ▾"),
                ),
        )
        // Actions
        .child(
            div()
                .w(px(120.0))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0x89b4fa))
                        .child("Inspect Profile →"),
                ),
        )
        .into_any_element()
}
