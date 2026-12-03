//! Native freshness review: pending suggestions and audit verdicts.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, IntoElement, SharedString};
use lestuds_desktop::{ReviewTab, RunNotice, SuggestionRow, VerdictRow};
use lestuds_store::{RunKind, VerdictAction};

use crate::ui::{self, col, TypeExt as _};
use crate::{action_button, Shell};
use lestuds_desktop::theme;

// The review screen is one declarative two-tab layout; splitting the rows and
// the run banner would scatter the action wiring without a reusable abstraction.
#[allow(clippy::too_many_lines)]
pub fn render(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let p = ui::palette(cx);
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
        .gap(px(16.0))
        .child(
            ui::seg_track(p, false, false)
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
                )),
        )
        .child(
            div()
                .flex_1()
                .ty(theme::ty::META)
                .text_color(col(p.muted))
                .child(format!("{pending} pending in this lane view")),
        );

    let mut filters = ui::seg_track(p, true, false).child(filter_button(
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
                    .text_color(col(p.muted))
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
                        .text_color(col(p.muted))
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
        .gap(px(16.0))
        .px(px(40.0))
        .py(px(12.0))
        .w_full()
        .max_w(px(1040.0))
        .mx_auto()
        .flex_1()
        .overflow_y_scroll()
        .child(div().ty(theme::ty::HEADING).child("Review"))
        .child(tabs)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(12.0))
                .child(ui::caps("LANE", col(p.muted)))
                .child(filters),
        )
        .child(trigger_row);

    if let Some(error) = error {
        column = column.child(ui::banner(p, ui::Tone::Error, error));
    }

    if let Some(notice) = &state.notice {
        column = column.child(ui::banner(p, ui::Tone::Info, notice.clone()));
    }

    if let Some(run) = &state.run {
        let color = match run {
            RunNotice::Running { .. } => col(p.star_text),
            RunNotice::Finished { .. } => col(p.success),
            RunNotice::Failed { .. } | RunNotice::Error { .. } => col(p.danger),
        };
        let mut banner = ui::panel(p)
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_2()
            .child(div().text_sm().text_color(color).child(run.message()));
        if let Some(log) = run.log() {
            banner = banner.child(
                div()
                    .max_h_32()
                    .rounded(px(theme::radius::SM))
                    .bg(col(p.inset1))
                    .p_2()
                    .text_sm()
                    .text_color(col(p.muted))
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
        .child(div().text_sm().text_color(col(p.muted)).child(
            "j/k move · a accept · r reject/dismiss · d delete confirmation · \
                     Tab or 1/2 switch · Esc back",
        ))
        .into_any_element()
}

/// A visible link target attached to a review row.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LinkTarget {
    /// Short description of what the URL points at.
    label: &'static str,
    /// The URL opened in the system browser.
    url: String,
}

/// Links shown for a proposal: its source URL.
fn suggestion_links(row: &SuggestionRow) -> Vec<LinkTarget> {
    vec![LinkTarget {
        label: "Proposal",
        url: row.suggestion.url.clone(),
    }]
}

/// Links shown for an audit finding: the audited item and, only for a
/// `replace` action, the replacement URL. Stored replacement URLs on other
/// actions are legacy data and are not actionable.
fn verdict_links(row: &VerdictRow) -> Vec<LinkTarget> {
    let mut links = Vec::new();
    if let Some(url) = &row.item_url {
        links.push(LinkTarget {
            label: "Audited item",
            url: url.clone(),
        });
    }
    if row.verdict.proposed_action == VerdictAction::Replace {
        if let Some(url) = &row.verdict.replacement_url {
            links.push(LinkTarget {
                label: "Replacement",
                url: url.clone(),
            });
        }
    }
    links
}

/// A URL caption with an **Open** button that hands the URL to the system
/// browser. Opening a URL does no database or network work on the UI thread.
fn link_row(id: String, link: LinkTarget, cx: &Context<Shell>) -> AnyElement {
    let p = ui::palette(cx);
    let url = link.url;
    let opened = url.clone();
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_sm()
                .text_color(col(p.accent))
                .child(format!("{}: {url}", link.label)),
        )
        .child(action_button("Open", id, cx, move |_, cx| {
            cx.open_url(&opened);
        }))
        .into_any_element()
}

fn suggestion_list(
    state: &lestuds_desktop::ReviewState,
    rows: &[SuggestionRow],
    cx: &Context<Shell>,
) -> AnyElement {
    let p = ui::palette(cx);
    if rows.is_empty() {
        return empty_state(
            p,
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
        let mut details = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().ty(theme::ty::TITLE).child(title))
            .child(div().text_sm().text_color(col(p.muted)).child(meta))
            .child(div().text_sm().child(rationale));
        for (index, link) in suggestion_links(row).into_iter().enumerate() {
            details = details.child(link_row(
                format!("review-suggestion-{id}-link-{index}"),
                link,
                cx,
            ));
        }

        list = list.child(
            ui::panel(p)
                .id(SharedString::from(format!("review-suggestion-{id}")))
                .flex()
                .flex_col()
                .gap_2()
                .px(px(18.0))
                .py(px(14.0))
                .bg(if selected {
                    col(p.selected)
                } else {
                    col(p.card)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.controller.select_suggestion(id);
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
    let p = ui::palette(cx);
    if rows.is_empty() {
        return empty_state(
            p,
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
            .child(div().ty(theme::ty::TITLE).child(row.item_title.clone()))
            .child(div().text_sm().text_color(col(p.muted)).child(meta))
            .child(div().text_sm().child(row.verdict.reason.clone()));
        for (index, link) in verdict_links(row).into_iter().enumerate() {
            details = details.child(link_row(
                format!("review-verdict-{id}-link-{index}"),
                link,
                cx,
            ));
        }
        if confirm {
            details = details.child(
                div()
                    .text_sm()
                    .text_color(col(p.danger))
                    .child("Delete needs confirmation: press d or click Confirm delete again."),
            );
        }

        list = list.child(
            ui::panel(p)
                .id(SharedString::from(format!("review-verdict-{id}")))
                .flex()
                .flex_col()
                .gap_2()
                .px(px(18.0))
                .py(px(14.0))
                .bg(if selected {
                    col(p.selected)
                } else {
                    col(p.card)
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

fn empty_state(p: &lestuds_desktop::theme::Palette, message: &str) -> AnyElement {
    ui::panel(p)
        .p_6()
        .text_color(col(p.muted))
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
    let p = ui::palette(cx);
    ui::segment(p, id, label, active, false)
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
    let p = ui::palette(cx);
    ui::segment(p, id.into(), label, active, true)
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

#[cfg(test)]
mod link_tests {
    use super::{suggestion_links, verdict_links, LinkTarget};
    use lestuds_core::{ItemId, Medium};
    use lestuds_desktop::{SuggestionRow, VerdictRow};
    use lestuds_store::{
        RunId, Suggestion, SuggestionId, SuggestionStatus, Verdict, VerdictAction, VerdictGrade,
        VerdictId, VerdictStatus,
    };
    use time::OffsetDateTime;

    fn verdict_row(
        action: VerdictAction,
        replacement: Option<&str>,
        item_url: Option<&str>,
    ) -> VerdictRow {
        VerdictRow {
            verdict: Verdict {
                id: VerdictId::new(),
                run_id: RunId::new(),
                item_id: ItemId::new(),
                grade: VerdictGrade::Dated,
                reason: "reason".to_owned(),
                replacement_url: replacement.map(str::to_owned),
                proposed_action: action,
                status: VerdictStatus::Pending,
                created_at: OffsetDateTime::UNIX_EPOCH,
            },
            section_id: None,
            section_name: None,
            item_title: "Item".to_owned(),
            item_url: item_url.map(str::to_owned),
        }
    }

    fn suggestion_row(url: &str) -> SuggestionRow {
        SuggestionRow {
            suggestion: Suggestion {
                id: SuggestionId::new(),
                run_id: RunId::new(),
                section_id: lestuds_core::SectionId::new(),
                url: url.to_owned(),
                url_key: url.to_owned(),
                title: "Proposal".to_owned(),
                medium: Medium::Article,
                est_minutes: None,
                rationale: "reason".to_owned(),
                source: None,
                status: SuggestionStatus::Pending,
                existing_item_id: None,
                created_at: OffsetDateTime::UNIX_EPOCH,
            },
            section_name: "Lane".to_owned(),
        }
    }

    #[test]
    fn a_proposal_row_links_its_source_url() {
        assert_eq!(
            suggestion_links(&suggestion_row("https://example.test/proposal")),
            vec![LinkTarget {
                label: "Proposal",
                url: "https://example.test/proposal".to_owned(),
            }]
        );
    }

    #[test]
    fn a_verdict_row_links_the_item_and_only_replace_adds_the_replacement() {
        assert_eq!(
            verdict_links(&verdict_row(
                VerdictAction::Replace,
                Some("https://example.test/replacement"),
                Some("https://example.test/item"),
            )),
            vec![
                LinkTarget {
                    label: "Audited item",
                    url: "https://example.test/item".to_owned(),
                },
                LinkTarget {
                    label: "Replacement",
                    url: "https://example.test/replacement".to_owned(),
                },
            ]
        );

        // A stored replacement URL on a non-replace action is not rendered.
        assert_eq!(
            verdict_links(&verdict_row(
                VerdictAction::Archive,
                Some("https://example.test/stale-replacement"),
                Some("https://example.test/item"),
            )),
            vec![LinkTarget {
                label: "Audited item",
                url: "https://example.test/item".to_owned(),
            }]
        );
    }

    #[test]
    fn a_missing_item_url_leaves_only_the_replacement_link() {
        assert_eq!(
            verdict_links(&verdict_row(
                VerdictAction::Replace,
                Some("https://example.test/replacement"),
                None,
            )),
            vec![LinkTarget {
                label: "Replacement",
                url: "https://example.test/replacement".to_owned(),
            }]
        );
    }
}
