use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rgb, Context, ElementId, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _,
};
use localats_core::models::CandidateBoardCard;

use crate::app_state::AppState;
use crate::AppView;

pub fn render_pipeline_view(state: &AppState, cx: &mut Context<AppView>) -> impl IntoElement {
    if state.stages.is_empty() {
        return div()
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .text_color(rgb(0x6c7086))
            .child("No stages configured for this requisition.")
            .into_any_element();
    }

    let stages = state.stages.clone();

    // Horizontal scrollable container for Kanban columns
    div()
        .id("pipeline-columns-scroll")
        .flex()
        .flex_row()
        .flex_1()
        .h_full()
        .p(px(16.0))
        .gap(px(14.0))
        .overflow_x_scroll()
        .children(stages.into_iter().map(|stage| {
            let stage_cards: Vec<&CandidateBoardCard> = state
                .board_cards
                .iter()
                .filter(|c| c.stage_id == stage.id)
                .collect();

            let card_count = stage_cards.len();

            div()
                .w(px(280.0))
                .h_full()
                .flex()
                .flex_col()
                .bg(rgb(0x181825))
                .border_1()
                .border_color(rgb(0x313244))
                .rounded(px(8.0))
                .overflow_hidden()
                // Column Header
                .child(
                    div()
                        .bg(rgb(0x1e1e2e))
                        .px(px(12.0))
                        .py(px(10.0))
                        .border_b_1()
                        .border_color(rgb(0x313244))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_sm()
                                .text_color(rgb(0xcdd6f4))
                                .child(stage.name),
                        )
                        .child(
                            div()
                                .bg(rgb(0x313244))
                                .rounded(px(12.0))
                                .px(px(8.0))
                                .py(px(2.0))
                                .text_xs()
                                .text_color(rgb(0xa6adc8))
                                .child(card_count.to_string()),
                        ),
                )
                // Card List in Column
                .child(
                    div()
                        .id(ElementId::NamedInteger("stage-col-scroll".into(), stage.id as u64))
                        .flex_1()
                        .p(px(8.0))
                        .gap(px(8.0))
                        .flex()
                        .flex_col()
                        .overflow_y_scroll()
                        .children(if stage_cards.is_empty() {
                            vec![div()
                                .p(px(12.0))
                                .text_xs()
                                .text_color(rgb(0x585b70))
                                .child("No candidates in this stage")
                                .into_any_element()]
                        } else {
                            stage_cards
                                .into_iter()
                                .map(|card| render_candidate_card(card, state.selected_candidate_id, cx))
                                .collect()
                        }),
                )
        }))
        .into_any_element()
}

fn render_candidate_card(
    card: &CandidateBoardCard,
    selected_id: Option<i64>,
    cx: &mut Context<AppView>,
) -> gpui_kit::AnyElement {
    let candidate_id = card.candidate_profile_id;
    let is_selected = Some(candidate_id) == selected_id;
    let border_color = if is_selected {
        rgb(0x89b4fa)
    } else {
        rgb(0x313244)
    };
    let bg_color = if is_selected {
        rgb(0x313244)
    } else {
        rgb(0x1e1e2e)
    };

    let title_line = match (&card.current_title, &card.current_company) {
        (Some(t), Some(c)) => format!("{} @ {}", t, c),
        (Some(t), None) => t.clone(),
        (None, Some(c)) => c.clone(),
        (None, None) => "No current company".to_string(),
    };

    let days_ago = format!("{}d in stage", card.days_in_stage);

    div()
        .id(ElementId::NamedInteger("candidate-card".into(), card.application_id as u64))
        .w_full()
        .bg(bg_color)
        .border_1()
        .border_color(border_color)
        .rounded(px(6.0))
        .p(px(10.0))
        .cursor(gpui_kit::CursorStyle::PointingHand)
        .on_mouse_down(MouseButton::Left, cx.listener(move |this: &mut AppView, _, _, cx| {
            this.state.select_candidate(candidate_id);
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_sm()
                        .text_color(rgb(0xf5e0dc))
                        .child(card.full_name.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0x6c7086))
                        .child(days_ago),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(0xa6adc8))
                .py(px(2.0))
                .child(title_line),
        )
        .when_some(card.tags.as_ref(), |el, tags| {
            el.child(
                div()
                    .text_xs()
                    .text_color(rgb(0x89b4fa))
                    .truncate()
                    .child(format!("🏷️ {}", tags)),
            )
        })
        .when_some(card.rating, |el, rating| {
            el.child(
                div()
                    .text_xs()
                    .text_color(rgb(0xf9e2af))
                    .child(format!("★ {}/5", rating)),
            )
        })
        .into_any_element()
}
