use gpui_kit::{
    div, px, rgb, Context, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Styled as _,
};

use crate::app_state::{AppState, AppTab};
use crate::AppView;

pub fn render_header(state: &AppState, cx: &mut Context<AppView>) -> impl IntoElement {
    let client_name = state
        .selected_client_id
        .and_then(|id| state.clients.iter().find(|c| c.id == id))
        .map(|c| c.name.clone())
        .unwrap_or_else(|| "All Clients".to_string());

    let job_title = state
        .selected_job_id
        .and_then(|id| state.jobs.iter().find(|j| j.id == id))
        .map(|j| j.title.clone())
        .unwrap_or_else(|| "No Active Job".to_string());

    div()
        .w_full()
        .bg(rgb(0x181825))
        .border_b_1()
        .border_color(rgb(0x313244))
        .px(px(16.0))
        .py(px(10.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .child(
            // Brand & Client Selector
            div()
                .flex()
                .flex_row()
                .gap(px(12.0))
                .items_center()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .bg(rgb(0x89b4fa))
                                .rounded(px(4.0))
                                .px(px(6.0))
                                .py(px(2.0))
                                .text_color(rgb(0x11111b))
                                .text_xs()
                                .font_weight(gpui_kit::FontWeight::BOLD)
                                .child("ATS"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui_kit::FontWeight::BOLD)
                                .text_color(rgb(0xcdd6f4))
                                .child("LocalATS"),
                        ),
                )
                .child(
                    div()
                        .bg(rgb(0x313244))
                        .w(px(1.0))
                        .h(px(16.0)),
                )
                .child(
                    // Client Pill
                    div()
                        .id(ElementId::Name("client-pill".into()))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .bg(rgb(0x1e1e2e))
                        .border_1()
                        .border_color(rgb(0x45475a))
                        .rounded(px(6.0))
                        .px(px(10.0))
                        .py(px(4.0))
                        .text_xs()
                        .text_color(rgb(0xbac2de))
                        .child("🏢 Client:")
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(rgb(0x89b4fa))
                                .child(client_name),
                        ),
                )
                .child(
                    // Job Pill
                    div()
                        .id(ElementId::Name("job-pill".into()))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .bg(rgb(0x1e1e2e))
                        .border_1()
                        .border_color(rgb(0x45475a))
                        .rounded(px(6.0))
                        .px(px(10.0))
                        .py(px(4.0))
                        .text_xs()
                        .text_color(rgb(0xbac2de))
                        .child("💼 Requisition:")
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(rgb(0xa6e3a1))
                                .child(job_title),
                        ),
                ),
        )
        .child(
            // Navigation Tabs
            div()
                .flex()
                .flex_row()
                .gap(px(6.0))
                .child(render_tab_button("📊 Pipeline (Kanban)", AppTab::Pipeline, state.current_tab, cx))
                .child(render_tab_button("👥 Talent Pool", AppTab::TalentPool, state.current_tab, cx))
                .child(render_tab_button("🏢 Clients", AppTab::Clients, state.current_tab, cx)),
        )
        .child(
            // Search & Quick Action
            div()
                .flex()
                .flex_row()
                .gap(px(10.0))
                .items_center()
                .child(
                    // Search bar
                    div()
                        .flex()
                        .items_center()
                        .bg(rgb(0x1e1e2e))
                        .border_1()
                        .border_color(rgb(0x45475a))
                        .rounded(px(6.0))
                        .px(px(10.0))
                        .py(px(4.0))
                        .w(px(240.0))
                        .text_xs()
                        .text_color(rgb(0xa6adc8))
                        .child(if state.search_query.is_empty() {
                            "🔍 Search CVs, skills, notes (FTS5)...".to_string()
                        } else {
                            state.search_query.clone()
                        }),
                )
                .child(
                    // Add Candidate Action Button
                    div()
                        .id(ElementId::Name("btn-add-candidate".into()))
                        .bg(rgb(0x89b4fa))
                        .rounded(px(6.0))
                        .px(px(12.0))
                        .py(px(5.0))
                        .text_xs()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(rgb(0x11111b))
                        .child("+ Ingest CVs"),
                ),
        )
}

fn render_tab_button(
    label: &'static str,
    tab: AppTab,
    current_tab: AppTab,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let is_active = tab == current_tab;
    let bg_color = if is_active { rgb(0x45475a) } else { rgb(0x1e1e2e) };
    let text_color = if is_active { rgb(0xf5e0dc) } else { rgb(0xa6adc8) };
    let border_color = if is_active { rgb(0x89b4fa) } else { rgb(0x313244) };

    div()
        .bg(bg_color)
        .border_1()
        .border_color(border_color)
        .rounded(px(6.0))
        .px(px(12.0))
        .py(px(4.0))
        .text_xs()
        .font_weight(if is_active {
            gpui_kit::FontWeight::SEMIBOLD
        } else {
            gpui_kit::FontWeight::NORMAL
        })
        .text_color(text_color)
        .cursor(gpui_kit::CursorStyle::PointingHand)
        .on_mouse_down(MouseButton::Left, cx.listener(move |this: &mut AppView, _, _, cx| {
            this.state.current_tab = tab;
            cx.notify();
        }))
        .child(label)
}
