//! Inbox presentation, batch selection and triage controls.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, IntoElement, SharedString};
use lestuds_core::{ExtractionStatus, Item};

use crate::ui::{self, col, TypeExt as _};
use crate::{action_button, Shell};
use lestuds_desktop::theme::{self, MediumColour};

// Inbox rendering is one declarative list/control layout; splitting it would
// scatter the row, batch and picker wiring without a reusable abstraction.
#[allow(clippy::too_many_lines)]
pub fn render(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let p = ui::palette(cx);
    let selected = shell.controller.selected_inbox_id();
    let batch_count = shell.controller.inbox_batch_count();
    let picker_open = shell.controller.lane_picker_open();
    let picker_index = shell.controller.lane_picker_index();
    let lanes = shell.controller.sections().to_vec();
    let sections: Vec<String> = if lanes.is_empty() {
        vec!["Study".to_owned()]
    } else {
        lanes.iter().map(|section| section.name.clone()).collect()
    };
    let items: Vec<Item> = shell.controller.inbox().to_vec();

    let mut list = ui::panel(p).flex().flex_col().gap(px(2.0)).p(px(6.0));
    if items.is_empty() {
        list = list.child(
            div()
                .p_6()
                .text_color(col(p.muted))
                .child("Inbox empty. Add a URL above to capture an article."),
        );
    }
    for item in items {
        let is_selected = Some(item.id) == selected;
        let in_batch = shell.controller.inbox_batch_contains(item.id);
        let estimate = item.est_minutes;
        let estimate_label =
            estimate.map_or_else(|| "no estimate".to_owned(), |m| format!("{m} min"));
        let view = shell.controller.inbox_extraction(item.id);
        let status = match view.map(|view| (view.status, view.retrying)) {
            Some((ExtractionStatus::Pending, true)) => "retrying",
            Some((ExtractionStatus::Pending, false)) => "extracting",
            Some((ExtractionStatus::Failed, _)) => "failed",
            Some((ExtractionStatus::Manual, _)) => "manual",
            Some((ExtractionStatus::Ok, _)) => "ok",
            None => "unknown",
        };
        let url = item.url.clone().unwrap_or_else(|| "no URL".to_owned());
        let checkbox = div()
            .id(SharedString::from(format!("batch-{}", item.id)))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .size(px(32.0))
            .rounded(px(theme::radius::SM))
            .cursor_pointer()
            .bg(if in_batch {
                col(p.success_tint)
            } else {
                col(p.inset1)
            })
            .text_color(if in_batch {
                col(p.success)
            } else {
                col(p.muted)
            })
            .child(if in_batch { "☑" } else { "☐" })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.controller.toggle_batch(item.id);
                cx.notify();
            }));
        let mut controls = div().flex().flex_row().gap_2();
        for name in &sections {
            let target = name.clone();
            controls = controls.child(action_button(
                format!("Triage → {target}"),
                format!("triage-{}-{target}", item.id),
                cx,
                move |this, cx| {
                    if !this.controller.palette_triage_pointer_allowed() {
                        return;
                    }
                    this.triage_async(item.id, target.clone(), estimate, cx);
                },
            ));
        }
        list = list.child(
            ui::list_row(
                p,
                SharedString::from(format!("inbox-row-{}", item.id)),
                is_selected && !in_batch,
            )
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3()
            .py_2()
            .when(in_batch, |row| row.bg(col(p.success_tint)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.controller.select_inbox(item.id);
                cx.notify();
            }))
            .child(checkbox)
            .child(
                div()
                    .flex_1()
                    .min_w(px(200.0))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(ui::caps(
                        lestuds_desktop::medium_label(item.medium).to_uppercase(),
                        col(p.medium(medium_colour(item.medium))),
                    ))
                    .child(div().ty(theme::ty::TITLE).child(item.title))
                    .child(
                        div()
                            .ty(theme::ty::META)
                            .text_color(col(p.muted))
                            .child(url),
                    )
                    .child(
                        div()
                            .ty(theme::ty::META)
                            .text_color(col(p.muted))
                            .child(format!("{status} · {estimate_label}")),
                    ),
            )
            .child(controls),
        );
    }

    let mut header = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .child(div().ty(theme::ty::HEADING).child(format!(
            "Inbox{}",
            if batch_count == 0 {
                String::new()
            } else {
                format!(" · {batch_count} selected")
            }
        )));
    if picker_open {
        header = header.child(action_button(
            "Cancel",
            "cancel-lane-picker",
            cx,
            |this, cx| {
                this.controller.close_lane_picker();
                cx.notify();
            },
        ));
    }

    let mut root = div()
        .id("inbox-scroll")
        .relative()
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
        .child(header)
        .child(list)
        .child(ui::hint_line(
            p,
            &[
                "j/k move",
                "space select",
                "t lane picker",
                "↵ assign",
                "esc close",
            ],
        ));

    if picker_open {
        let mut rows = div().flex().flex_col().gap_1();
        for (index, lane) in lanes.iter().enumerate() {
            let highlighted = picker_index == Some(index);
            let lane_id = lane.id;
            rows = rows.child(
                ui::list_row(
                    p,
                    SharedString::from(format!("picker-{}", lane.id)),
                    highlighted,
                )
                .px_3()
                .py_2()
                .ty(theme::ty::LABEL)
                .child(format!(
                    "{}{}",
                    if highlighted { "▸ " } else { "  " },
                    lane.name
                ))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.controller.palette_triage_pointer_allowed() {
                        return;
                    }
                    this.triage_batch_async(lane_id, true, cx);
                })),
            );
        }
        if lanes.is_empty() {
            rows = rows.child(
                div()
                    .text_sm()
                    .text_color(col(p.muted))
                    .child("No lanes yet."),
            );
        }
        root = root.child(
            ui::overlay(p)
                .absolute()
                .top(px(48.0))
                .right(px(16.0))
                .w(px(260.0))
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .child(
                    div()
                        .text_sm()
                        .text_color(col(p.muted))
                        .child(format!("Triage {batch_count} to…")),
                )
                .child(rows),
        );
    }

    root.into_any_element()
}

const fn medium_colour(medium: lestuds_core::Medium) -> MediumColour {
    match medium {
        lestuds_core::Medium::Article => MediumColour::Article,
        lestuds_core::Medium::Video => MediumColour::Video,
        lestuds_core::Medium::Paper => MediumColour::Paper,
        lestuds_core::Medium::Book => MediumColour::Book,
        lestuds_core::Medium::Project => MediumColour::Project,
    }
}
