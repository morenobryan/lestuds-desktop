//! Bench presentation: the ranked list, moment controls and row actions.

use gpui::prelude::*;
use gpui::{div, rgb, AnyElement, Context, IntoElement, SharedString};
use lestuds_core::ExtractionStatus;
use lestuds_desktop::BenchRow;

use crate::{action_button, Shell};

// Rendering the bench is a single declarative view; splitting it would scatter
// the row/toolbar layout without adding a reusable abstraction.
#[allow(clippy::too_many_lines)]
pub fn render(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let selected = shell.controller.selected_bench_id();
    let rows: Vec<(lestuds_core::ItemId, BenchRow)> = shell
        .controller
        .bench()
        .bench
        .entries
        .iter()
        .filter_map(|entry| {
            shell
                .controller
                .bench()
                .row(entry.item_id)
                .map(|row| (entry.item_id, row.clone()))
        })
        .collect();
    let excluded = shell.controller.bench().bench.excluded_by_place;
    let snoozed = shell.controller.bench().bench.snoozed;

    let mut list = div().flex().flex_col().gap_1();
    if rows.is_empty() {
        list = list.child(
            div()
                .p_6()
                .text_color(rgb(0x9a_9a9a))
                .child("Nothing matches this moment. Try a longer break or another place."),
        );
    }
    for (id, row) in rows {
        let is_selected = Some(id) == selected;
        let progress = format!("{:.0}%", row.progress * 100.0);
        let estimate = row
            .est_minutes
            .map_or_else(|| "—".to_owned(), |minutes| format!("{minutes} min"));
        let section = row.section_name.unwrap_or_else(|| "—".to_owned());
        let extraction = match (row.extraction.status, row.extraction.retrying) {
            (ExtractionStatus::Pending, true) => " · retrying",
            (ExtractionStatus::Pending, false) => " · extracting",
            (ExtractionStatus::Failed, _) => " · failed",
            _ => "",
        };
        let meta = format!(
            "{:?} · {estimate} · {settled} · {progress}{extraction}",
            row.medium,
            settled = section,
        );
        let open = action_button("Open", format!("open-{id}"), cx, move |this, cx| {
            this.controller.select_bench(id);
            this.open_async(cx);
        });
        let done = action_button("Done", format!("done-{id}"), cx, move |this, cx| {
            this.controller.select_bench(id);
            this.complete_async(cx);
        });
        let snooze = action_button("Snooze", format!("snooze-{id}"), cx, move |this, cx| {
            this.controller.select_bench(id);
            this.snooze_async(cx);
        });

        list = list.child(
            div()
                .id(SharedString::from(format!("bench-row-{id}")))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_3()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(if is_selected {
                    rgb(0x22_304a)
                } else {
                    rgb(0x1d_1d1d)
                })
                .when(is_selected, |element| {
                    element.border_l_2().border_color(rgb(0x6e_a8fe))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.controller.select_bench(id);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_lg().child(row.title))
                        .child(div().text_sm().text_color(rgb(0x9a_9a9a)).child(meta)),
                )
                .child(div().flex().gap_2().child(open).child(done).child(snooze)),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap_4()
        .p_4()
        .flex_1()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(div().text_sm().text_color(rgb(0x9a_9a9a)).child("Time"))
                        .child(time_button(shell, cx, "5", Some(5)))
                        .child(time_button(shell, cx, "15", Some(15)))
                        .child(time_button(shell, cx, "30", Some(30)))
                        .child(time_button(shell, cx, "60+", None)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(div().text_sm().text_color(rgb(0x9a_9a9a)).child("Place"))
                        .child(place_button(shell, cx, "Desk", lestuds_core::Place::Desk))
                        .child(place_button(shell, cx, "Phone", lestuds_core::Place::Phone))
                        .child(place_button(shell, cx, "Bed", lestuds_core::Place::Bed))
                        .child(action_button("All lanes / next", "cycle-section", cx, |this, cx| {
                            this.cycle_section_filter(cx);
                        })),
                ),
        )
        .child(list)
        .child(
            div()
                .text_sm()
                .text_color(rgb(0x8a_8a8a))
                .child(format!(
                    "j/k move · Enter open · x done · s snooze · / lanes · i inbox · {excluded} excluded by place · {snoozed} snoozed"
                )),
        )
        .into_any_element()
}

fn time_button(
    shell: &Shell,
    cx: &Context<Shell>,
    label: &'static str,
    minutes: Option<u32>,
) -> AnyElement {
    let active = shell.controller.moment().minutes == minutes;
    div()
        .id(label)
        .px_2()
        .py_1()
        .rounded_md()
        .text_sm()
        .when(active, |element| element.bg(rgb(0x2b_3a55)))
        .child(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.set_minutes_filter(minutes, cx);
        }))
        .into_any_element()
}

fn place_button(
    shell: &Shell,
    cx: &Context<Shell>,
    label: &'static str,
    place: lestuds_core::Place,
) -> AnyElement {
    let active = shell.controller.moment().place == place;
    div()
        .id(label)
        .px_2()
        .py_1()
        .rounded_md()
        .text_sm()
        .when(active, |element| element.bg(rgb(0x2b_3a55)))
        .child(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.set_place_filter(place, cx);
        }))
        .into_any_element()
}
