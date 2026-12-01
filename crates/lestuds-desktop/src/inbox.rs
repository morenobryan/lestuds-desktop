//! Inbox presentation, batch selection and triage controls.

use gpui::prelude::*;
use gpui::{div, px, rgb, AnyElement, Context, IntoElement, SharedString};
use lestuds_core::{ExtractionStatus, Item};

use crate::{action_button, Shell};

// Inbox rendering is one declarative list/control layout; splitting it would
// scatter the row, batch and picker wiring without a reusable abstraction.
#[allow(clippy::too_many_lines)]
pub fn render(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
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

    let mut list = div().flex().flex_col().gap_2();
    if items.is_empty() {
        list = list.child(
            div()
                .p_6()
                .text_color(rgb(0x9a_9a9a))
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
            .px_2()
            .py_1()
            .rounded_md()
            .bg(if in_batch {
                rgb(0x002c_4a32)
            } else {
                rgb(0x2a_2a2a)
            })
            .text_sm()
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
            div()
                .id(SharedString::from(format!("inbox-row-{}", item.id)))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(if in_batch {
                    rgb(0x0022_3a2a)
                } else if is_selected {
                    rgb(0x2a_2f22)
                } else {
                    rgb(0x1d_1d1d)
                })
                .when(in_batch, |element| {
                    element.border_l_2().border_color(rgb(0x007f_c88a))
                })
                .when(is_selected && !in_batch, |element| {
                    element.border_l_2().border_color(rgb(0xb8_c26e))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.controller.select_inbox(item.id);
                    cx.notify();
                }))
                .child(checkbox)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_lg().child(item.title))
                        .child(div().text_sm().text_color(rgb(0x9a_9a9a)).child(url))
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(0x8a_8a8a))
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
        .child(div().text_lg().child(format!(
            "Inbox{}",
            if batch_count == 0 {
                String::new()
            } else {
                format!(" · {batch_count} selected")
            }
        )))
        .child(
            div()
                .text_sm()
                .text_color(rgb(0x8a_8a8a))
                .child("Space select · t triage lane · Enter assign · Esc close"),
        );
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
        .gap_3()
        .p_4()
        .flex_1()
        .overflow_y_scroll()
        .child(header)
        .child(list);

    if picker_open {
        let mut rows = div().flex().flex_col().gap_1();
        for (index, lane) in lanes.iter().enumerate() {
            let highlighted = picker_index == Some(index);
            let lane_id = lane.id;
            rows = rows.child(
                div()
                    .id(SharedString::from(format!("picker-{}", lane.id)))
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .text_sm()
                    .when(highlighted, |element| element.bg(rgb(0x2b_3a55)))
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
                    .text_color(rgb(0x9a_9a9a))
                    .child("No lanes yet."),
            );
        }
        root = root.child(
            div()
                .absolute()
                .top(px(48.0))
                .right(px(16.0))
                .w(px(260.0))
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded_lg()
                .border_1()
                .border_color(rgb(0x003a_4a5a))
                .bg(rgb(0x001d_242d))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(0x00c8_d8ee))
                        .child(format!("Triage {batch_count} to…")),
                )
                .child(rows),
        );
    }

    root.into_any_element()
}
