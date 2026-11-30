//! Inbox presentation and triage controls.

use gpui::prelude::*;
use gpui::{div, rgb, AnyElement, Context, IntoElement, SharedString};
use lestuds_core::{ExtractionStatus, Item};

use crate::{action_button, Shell};

// Inbox rendering is one declarative list/control layout; splitting it would
// scatter the row and triage wiring without a reusable abstraction.
#[allow(clippy::too_many_lines)]
pub fn render(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let selected = shell.controller.selected_inbox_id();
    let sections: Vec<String> = if shell.controller.sections().is_empty() {
        vec!["Study".to_owned()]
    } else {
        shell
            .controller
            .sections()
            .iter()
            .map(|section| section.name.clone())
            .collect()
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
        let mut controls = div().flex().flex_row().gap_2();
        for name in &sections {
            let target = name.clone();
            controls = controls.child(action_button(
                format!("Triage → {target}"),
                format!("triage-{}-{target}", item.id),
                cx,
                move |this, cx| {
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
                .bg(if is_selected {
                    rgb(0x2a_2f22)
                } else {
                    rgb(0x1d_1d1d)
                })
                .when(is_selected, |element| {
                    element.border_l_2().border_color(rgb(0xb8_c26e))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.controller.select_inbox(item.id);
                    cx.notify();
                }))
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

    div()
        .id("inbox-scroll")
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .flex_1()
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(div().text_lg().child("Inbox"))
                .child(div().text_sm().text_color(rgb(0x8a_8a8a)).child(
                    "Choose a lane to queue the selected article · Esc returns to the bench",
                )),
        )
        .child(list)
        .into_any_element()
}
