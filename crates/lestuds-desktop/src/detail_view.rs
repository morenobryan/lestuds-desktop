//! Non-article detail screens: video, paper, book and project.
//!
//! The view is a thin renderer over [`lestuds_desktop::DetailState`]. Every
//! write goes through the controller's prepared detail write and then a narrow
//! store method on the background executor; this module only lays out fields
//! and routes button clicks.

use gpui::prelude::*;
use gpui::{div, rgb, AnyElement, Context, IntoElement};
use lestuds_core::{ItemState, Medium};
use lestuds_desktop::{medium_label, DetailField};

use crate::{action_button, Shell};

pub fn render(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let Some(detail) = shell.controller.detail() else {
        return div()
            .flex()
            .flex_col()
            .gap_2()
            .p_6()
            .flex_1()
            .child(div().text_lg().child("Detail"))
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(0x9a_9a9a))
                    .child("No item is open. Esc returns to the bench."),
            )
            .into_any_element();
    };

    let item = &detail.item;
    let actions = actions_row(cx, item);

    let mut column = div()
        .id("detail-scroll")
        .flex()
        .flex_col()
        .gap_4()
        .p_6()
        .flex_1()
        .overflow_y_scroll()
        .child(title_row(cx, detail))
        .child(actions);

    if let Some(card) = medium_card(shell, cx, detail) {
        column = column.child(card);
    }

    if let Some(error) = &detail.error {
        column = column.child(
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(0x3a_1a1a))
                .text_sm()
                .text_color(rgb(0xf0_a0a0))
                .child(error.clone()),
        );
    }
    if let Some(notice) = shell.controller.notice() {
        column = column.child(
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(0x3a_321a))
                .text_sm()
                .text_color(rgb(0xf0_d080))
                .child(notice.to_owned()),
        );
    }
    if let Some(error) = shell.controller.error() {
        column = column.child(
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(0x3a_1a1a))
                .text_sm()
                .text_color(rgb(0xf0_a0a0))
                .child(error.to_owned()),
        );
    }

    column
        .child(div().text_sm().text_color(rgb(0x8a_8a8a)).child(
            "o open externally · w watched/read · h hint (video/paper) · g pages (book, Tab switches page/total) · n notes (project) · x done · Esc bench",
        ))
        .into_any_element()
}

/// Back button, title and the one-line summary of the open item.
fn title_row(cx: &Context<Shell>, detail: &lestuds_desktop::DetailState) -> impl IntoElement {
    let item = &detail.item;
    let section = detail
        .section_name
        .clone()
        .unwrap_or_else(|| "—".to_owned());
    let estimate = item
        .est_minutes
        .map_or_else(|| "—".to_owned(), |minutes| format!("{minutes} min"));
    let state = state_label(item.state);
    let progress = format!("{:.0}%", item.progress * 100.0);
    let medium = medium_label(item.medium);
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .child(action_button("← Bench", "detail-back", cx, |this, cx| {
            this.controller.close_detail();
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .flex_col()
                .child(div().text_xl().child(item.title.clone()))
                .child(div().text_sm().text_color(rgb(0x9a_9a9a)).child(format!(
                    "{medium} · {section} · {estimate} · {state} · priority {:.2} · {progress}",
                    item.priority
                ))),
        )
}

/// The open/mark/done button row.
fn actions_row(cx: &Context<Shell>, item: &lestuds_core::Item) -> impl IntoElement {
    let mut actions = div().flex().flex_row().items_center().gap_2();
    if item.url.is_some() {
        actions = actions.child(action_button(
            "Open externally",
            "detail-open-external",
            cx,
            |this, cx| {
                this.detail_open_external(cx);
            },
        ));
    }
    if matches!(item.medium, Medium::Video | Medium::Paper) {
        actions = actions.child(action_button(
            "Mark watched/read",
            "detail-mark-consumed",
            cx,
            |this, cx| {
                this.detail_mark_consumed_async(cx);
            },
        ));
    }
    actions = actions.child(action_button("Done", "detail-done", cx, |this, cx| {
        this.complete_async(cx);
    }));
    actions
}

/// The medium-specific editor card, if the medium has one.
fn medium_card(
    shell: &Shell,
    cx: &Context<Shell>,
    detail: &lestuds_desktop::DetailState,
) -> Option<AnyElement> {
    let item = &detail.item;
    match item.medium {
        Medium::Video | Medium::Paper => Some(
            field_card(
                shell,
                cx,
                "Position",
                DetailField::PositionHint,
                &detail.position_input,
                "Set a manual position hint (for example 12:30 or §3).",
            )
            .into_any_element(),
        ),
        Medium::Book => {
            let progress = format!("{:.0}%", item.progress * 100.0);
            let total = item
                .total_pages
                .map_or_else(|| "—".to_owned(), |total| total.to_string());
            Some(
                card("Book progress")
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(0x9a_9a9a))
                                    .child(format!("{progress} read · total {total} pages")),
                            )
                            .child(editor_row(
                                shell,
                                cx,
                                "Page",
                                DetailField::Page,
                                &detail.page_input,
                                "Current page",
                            ))
                            .child(editor_row(
                                shell,
                                cx,
                                "Total pages",
                                DetailField::TotalPages,
                                &detail.total_input,
                                "Total pages",
                            ))
                            .child(save_button(shell, cx, "Save pages")),
                    )
                    .into_any_element(),
            )
        }
        Medium::Project => Some(
            field_card(
                shell,
                cx,
                "Notes",
                DetailField::Notes,
                &detail.notes_input,
                "Plain text notes for this project.",
            )
            .into_any_element(),
        ),
        Medium::Article => None,
    }
}

fn field_card(
    shell: &Shell,
    cx: &Context<Shell>,
    title: &str,
    field: DetailField,
    input: &str,
    help: &str,
) -> AnyElement {
    card(title)
        .child(
            div()
                .text_sm()
                .text_color(rgb(0x8a_8a8a))
                .child(help.to_owned()),
        )
        .child(editor_row(shell, cx, title, field, input, "—"))
        .child(save_button(shell, cx, "Save"))
        .into_any_element()
}

fn editor_row(
    shell: &Shell,
    cx: &Context<Shell>,
    label: &str,
    field: DetailField,
    input: &str,
    placeholder: &str,
) -> AnyElement {
    let active = shell.controller.detail_active() == Some(field);
    let display = if active {
        format!("{input}▌")
    } else if input.is_empty() {
        placeholder.to_owned()
    } else {
        input.to_owned()
    };
    let color = if active {
        rgb(0xee_eeee)
    } else if input.is_empty() {
        rgb(0x8a_8a8a)
    } else {
        rgb(0xcf_cfcf)
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_sm()
                .text_color(rgb(0x9a_9a9a))
                .child(label.to_owned()),
        )
        .child(
            div()
                .id(gpui::SharedString::from(format!("detail-field-{field:?}")))
                .px_2()
                .py_1()
                .rounded_md()
                .bg(rgb(0x24_2424))
                .text_sm()
                .text_color(color)
                .child(display)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.controller.detail_begin_edit(field);
                    cx.notify();
                })),
        )
        .into_any_element()
}

fn save_button(shell: &Shell, cx: &Context<Shell>, label: &'static str) -> AnyElement {
    if shell.controller.detail_active().is_some() {
        action_button(label, format!("detail-save-{label}"), cx, |this, cx| {
            this.detail_save_async(cx);
        })
    } else {
        div().into_any_element()
    }
}

const fn state_label(state: ItemState) -> &'static str {
    match state {
        ItemState::Inbox => "Inbox",
        ItemState::Queued => "Queued",
        ItemState::Reading => "Reading",
        ItemState::Done => "Done",
        ItemState::Archived => "Archived",
    }
}

fn card(title: &str) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded_lg()
        .border_1()
        .border_color(rgb(0x2a_2a2a))
        .bg(rgb(0x1a_1a1a))
        .child(
            div()
                .text_base()
                .font_weight(gpui::FontWeight::BOLD)
                .child(title.to_owned()),
        )
}
