//! Native freshness review: pending suggestions and audit verdicts.

use gpui::prelude::*;
use gpui::{div, rgb, AnyElement, Context, IntoElement, SharedString};
use lestuds_desktop::{ReviewTab, RunNotice, SuggestionRow, VerdictRow};
use lestuds_store::{RunKind, VerdictAction};

use crate::{action_button, Shell};

// The review screen is one declarative two-tab layout; splitting the rows and
// the run banner would scatter the action wiring without a reusable abstraction.
#[allow(clippy::too_many_lines)]
pub fn render(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let state = shell.controller.review().clone();
    let suggestions = shell.controller.review_suggestions();
    let verdicts = shell.controller.review_verdicts();
    let sections = shell.controller.sections().to_vec();
    let target = shell.controller.review_section();
    let error = shell.controller.error().map(str::to_owned);

    let suggestions_count = shell.controller.review_suggestion_count();
    let verdicts_count = shell.controller.review_verdict_count();
    let pending = shell.controller.review_pending_count();
    let tabs = div()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .child(tab_button(
            format!("Suggestions ({suggestions_count})"),
            state.tab == ReviewTab::Suggestions,
            "review-tab-suggestions",
            cx,
            |this| this.controller.set_review_tab(ReviewTab::Suggestions),
        ))
        .child(tab_button(
            format!("Verdicts ({verdicts_count})"),
            state.tab == ReviewTab::Verdicts,
            "review-tab-verdicts",
            cx,
            |this| this.controller.set_review_tab(ReviewTab::Verdicts),
        ))
        .child(
            div()
                .flex_1()
                .text_sm()
                .text_color(rgb(0x8a_8a8a))
                .child(format!("{pending} pending in this lane view")),
        );

    let mut filters = div()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .child(div().text_sm().text_color(rgb(0x9a_9a9a)).child("Lane"))
        .child(filter_button(
            "All",
            state.section_filter.is_none(),
            "review-filter-all",
            cx,
            |this| this.controller.set_review_section(None),
        ));
    for section in &sections {
        let id = section.id;
        filters = filters.child(filter_button(
            section.name.clone(),
            state.section_filter == Some(id),
            format!("review-filter-{id}"),
            cx,
            move |this| this.controller.set_review_section(Some(id)),
        ));
    }

    let trigger_row = target.as_ref().map_or_else(
        || {
            div().flex().flex_row().items_center().gap_2().child(
                div()
                    .text_sm()
                    .text_color(rgb(0x9a_9a9a))
                    .child("Choose a lane to refresh or audit its command."),
            )
        },
        |section| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x9a_9a9a))
                        .child(format!("Commands for {}", section.name)),
                )
                .child(action_button(
                    "Refresh",
                    "review-refresh",
                    cx,
                    |this, cx| {
                        this.review_trigger_async(RunKind::Refresh, cx);
                    },
                ))
                .child(action_button("Audit", "review-audit", cx, |this, cx| {
                    this.review_trigger_async(RunKind::Audit, cx);
                }))
        },
    );

    let mut column = div()
        .id("review-scroll")
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .flex_1()
        .overflow_y_scroll()
        .child(tabs)
        .child(filters)
        .child(trigger_row);

    if let Some(error) = error {
        column = column.child(
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(0x3a_1a1a))
                .text_sm()
                .text_color(rgb(0xf0_a0a0))
                .child(error),
        );
    }

    if let Some(notice) = &state.notice {
        column = column.child(
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(0x2a_2a1a))
                .text_sm()
                .text_color(rgb(0xf0_d080))
                .child(notice.clone()),
        );
    }

    if let Some(run) = &state.run {
        let color = match run {
            RunNotice::Running { .. } => rgb(0xf0_d080),
            RunNotice::Finished { .. } => rgb(0x9f_c97a),
            RunNotice::Failed { .. } | RunNotice::Error { .. } => rgb(0xf0_a0a0),
        };
        let mut banner = div()
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_2()
            .rounded_md()
            .bg(rgb(0x1d_1d1d))
            .child(div().text_sm().text_color(color).child(run.message()));
        if let Some(log) = run.log() {
            banner = banner.child(
                div()
                    .max_h_32()
                    .rounded_md()
                    .bg(rgb(0x15_1515))
                    .p_2()
                    .text_sm()
                    .text_color(rgb(0xb0_b0b0))
                    .child(log_tail(log)),
            );
        }
        column = column.child(banner);
    }

    let list = match state.tab {
        ReviewTab::Suggestions => suggestion_list(&state, &suggestions, cx),
        ReviewTab::Verdicts => verdict_list(&state, &verdicts, cx),
    };
    column = column.child(list);

    column
        .child(div().text_sm().text_color(rgb(0x8a_8a8a)).child(
            "j/k move · a accept · r reject/dismiss · d delete confirmation · \
                     Tab or 1/2 switch · Esc back",
        ))
        .into_any_element()
}

fn suggestion_list(
    state: &lestuds_desktop::ReviewState,
    rows: &[SuggestionRow],
    cx: &Context<Shell>,
) -> AnyElement {
    if rows.is_empty() {
        return empty_state(
            "No pending suggestions for this lane. Configure a refresh command for the \
             section in Settings, then press Refresh.",
        );
    }

    let mut list = div().flex().flex_col().gap_2();
    for row in rows {
        let selected = state.selected_suggestion == Some(row.suggestion.id);
        let id = row.suggestion.id;
        let section = row.section_name.clone();
        let title = row.suggestion.title.clone();
        let rationale = row.suggestion.rationale.clone();
        let source = row
            .suggestion
            .source
            .clone()
            .unwrap_or_else(|| "no source".to_owned());
        let meta = format!(
            "{section} · {:?} · {} min · {source}",
            row.suggestion.medium,
            row.suggestion
                .est_minutes
                .map_or_else(|| "—".to_owned(), |minutes| minutes.to_string())
        );

        list = list.child(
            div()
                .id(SharedString::from(format!("review-suggestion-{id}")))
                .flex()
                .flex_col()
                .gap_2()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(if selected {
                    rgb(0x22_304a)
                } else {
                    rgb(0x1d_1d1d)
                })
                .when(selected, |element| {
                    element.border_l_2().border_color(rgb(0x6e_a8fe))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.controller.select_suggestion(id);
                    cx.notify();
                }))
                .child(div().text_lg().child(title))
                .child(div().text_sm().text_color(rgb(0x9a_9a9a)).child(meta))
                .child(div().text_sm().child(rationale))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(action_button(
                            "Accept",
                            format!("review-accept-{id}"),
                            cx,
                            move |this, cx| {
                                this.controller.select_suggestion(id);
                                this.review_accept_async(cx);
                            },
                        ))
                        .child(action_button(
                            "Reject",
                            format!("review-reject-{id}"),
                            cx,
                            move |this, cx| {
                                this.controller.select_suggestion(id);
                                this.review_reject_async(cx);
                            },
                        )),
                ),
        );
    }
    list.into_any_element()
}

fn verdict_list(
    state: &lestuds_desktop::ReviewState,
    rows: &[VerdictRow],
    cx: &Context<Shell>,
) -> AnyElement {
    if rows.is_empty() {
        return empty_state(
            "No pending verdicts for this lane. Configure an audit command for the \
             section in Settings, then press Audit.",
        );
    }

    let mut list = div().flex().flex_col().gap_2();
    for row in rows {
        let selected = state.selected_verdict == Some(row.verdict.id);
        let id = row.verdict.id;
        let section = row
            .section_name
            .clone()
            .unwrap_or_else(|| "unknown section".to_owned());
        let action = row.verdict.proposed_action;
        let meta = format!(
            "{section} · {:?} · proposed {:?}",
            row.verdict.grade, action
        );
        let delete_pending = action == VerdictAction::Delete;
        let confirm = selected && delete_pending && state.confirm_delete_for == Some(id);
        let accept_label = if confirm { "Confirm delete" } else { "Accept" };
        let mut details = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_lg().child(row.item_title.clone()))
            .child(div().text_sm().text_color(rgb(0x9a_9a9a)).child(meta))
            .child(div().text_sm().child(row.verdict.reason.clone()));
        if let Some(replacement) = &row.verdict.replacement_url {
            details = details.child(
                div()
                    .text_sm()
                    .text_color(rgb(0x9f_c97a))
                    .child(format!("Replace with {replacement}")),
            );
        }
        if confirm {
            details = details.child(
                div()
                    .text_sm()
                    .text_color(rgb(0xf0_a0a0))
                    .child("Delete needs confirmation: press d or Accept again."),
            );
        }

        list = list.child(
            div()
                .id(SharedString::from(format!("review-verdict-{id}")))
                .flex()
                .flex_col()
                .gap_2()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(if selected {
                    rgb(0x22_304a)
                } else {
                    rgb(0x1d_1d1d)
                })
                .when(selected, |element| {
                    element.border_l_2().border_color(rgb(0x6e_a8fe))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.controller.select_verdict(id);
                    cx.notify();
                }))
                .child(details)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap_2()
                        .child(action_button(
                            accept_label,
                            format!("review-accept-verdict-{id}"),
                            cx,
                            move |this, cx| {
                                this.controller.select_verdict(id);
                                this.review_accept_async(cx);
                            },
                        ))
                        .child(action_button(
                            "Dismiss",
                            format!("review-dismiss-{id}"),
                            cx,
                            move |this, cx| {
                                this.controller.select_verdict(id);
                                this.review_reject_async(cx);
                            },
                        )),
                ),
        );
    }
    list.into_any_element()
}

fn empty_state(message: &str) -> AnyElement {
    div()
        .p_6()
        .rounded_md()
        .bg(rgb(0x1a_1a1a))
        .text_color(rgb(0x9a_9a9a))
        .child(message.to_owned())
        .into_any_element()
}

fn tab_button<F>(
    label: String,
    active: bool,
    id: &'static str,
    cx: &Context<Shell>,
    handler: F,
) -> AnyElement
where
    F: Fn(&mut Shell) + 'static,
{
    div()
        .id(id)
        .px_3()
        .py_1()
        .rounded_md()
        .text_sm()
        .when(active, |element| element.bg(rgb(0x2b_3a55)))
        .child(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            handler(this);
            cx.notify();
        }))
        .into_any_element()
}

fn filter_button<F>(
    label: impl Into<SharedString>,
    active: bool,
    id: impl Into<SharedString>,
    cx: &Context<Shell>,
    handler: F,
) -> AnyElement
where
    F: Fn(&mut Shell) + 'static,
{
    div()
        .id(id.into())
        .px_2()
        .py_1()
        .rounded_md()
        .text_sm()
        .when(active, |element| element.bg(rgb(0x2b_3a55)))
        .child(label.into())
        .on_click(cx.listener(move |this, _, _, cx| {
            handler(this);
            cx.notify();
        }))
        .into_any_element()
}

/// Keep a stored log tail readable without making one run dominate the view.
fn log_tail(log: &str) -> String {
    const LIMIT: usize = 2_000;
    if log.len() <= LIMIT {
        return log.to_owned();
    }
    let mut start = log.len() - LIMIT;
    while start < log.len() && !log.is_char_boundary(start) {
        start += 1;
    }
    log.get(start..).map_or_else(String::new, str::to_owned)
}
