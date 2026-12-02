//! Bench presentation: the ranked list, moment controls and row actions.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, IntoElement, SharedString};
use lestuds_core::ExtractionStatus;
use lestuds_desktop::{medium_label, BenchRow};
use lestuds_store::MoveDirection;

use crate::ui::{self, action_button, TypeExt as _};
use crate::Shell;

// Rendering the bench is a single declarative view; splitting it would scatter
// the row/toolbar layout without adding a reusable abstraction.
#[allow(clippy::too_many_lines)]
pub fn render(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let p = ui::palette(cx);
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

    let mut list = ui::panel(p).flex().flex_col().gap_1().p_2();
    if rows.is_empty() {
        list = list.child(
            div()
                .p_6()
                .text_color(ui::col(p.muted))
                .child("Nothing matches this moment. Try a longer break or another place."),
        );
    }
    for (id, row) in rows {
        let is_selected = Some(id) == selected;
        let can_reorder = shell.controller.can_reorder(id);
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
            "{} · {estimate} · {settled} · {progress}{extraction}",
            medium_label(row.medium),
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
        let up = action_button("↑", format!("move-up-{id}"), cx, move |this, cx| {
            this.controller.select_bench(id);
            this.move_selected_async(MoveDirection::Up, cx);
        });
        let down = action_button("↓", format!("move-down-{id}"), cx, move |this, cx| {
            this.controller.select_bench(id);
            this.move_selected_async(MoveDirection::Down, cx);
        });
        let mut controls = div().flex().gap_2();
        if can_reorder {
            controls = controls.child(up).child(down);
        }
        let controls = controls.child(open).child(done).child(snooze);

        list = list.child(
            ui::list_row(
                p,
                SharedString::from(format!("bench-row-{id}")),
                is_selected,
            )
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap_3()
            .px_3()
            .py_2()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.controller.select_bench(id);
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().ty(lestuds_desktop::theme::ty::TITLE).child(row.title))
                    .child(
                        div()
                            .ty(lestuds_desktop::theme::ty::META)
                            .text_color(ui::col(p.muted))
                            .child(meta),
                    ),
            )
            .child(controls),
        );
    }

    let focus_label = shell.controller.focus_label();
    let focus_is_target = shell.controller.focus_target().is_some_and(|target| {
        shell
            .controller
            .focus_section()
            .is_some_and(|section| section.id == target)
    });
    let focus_action = action_button(
        if focus_is_target { "Unfocus" } else { "Focus" },
        "toggle-focus",
        cx,
        |this, cx| {
            this.toggle_focus_async(cx);
        },
    );

    div()
        .flex()
        .flex_col()
        .gap_4()
        .p(px(24.0))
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
                        .child(div().ty(lestuds_desktop::theme::ty::META).text_color(ui::col(p.muted)).child("Time"))
                        .child(ui::seg_track(p, false, false).child(time_button(shell, cx, "5", Some(5)))
                        .child(time_button(shell, cx, "15", Some(15)))
                        .child(time_button(shell, cx, "30", Some(30)))
                        .child(time_button(shell, cx, "60+", None))),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(div().ty(lestuds_desktop::theme::ty::META).text_color(ui::col(p.muted)).child(focus_label))
                        .child(focus_action),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(div().ty(lestuds_desktop::theme::ty::META).text_color(ui::col(p.muted)).child("Place"))
                        .child(ui::seg_track(p, false, false).child(place_button(shell, cx, "Desk", lestuds_core::Place::Desk))
                        .child(place_button(shell, cx, "Phone", lestuds_core::Place::Phone))
                        .child(place_button(shell, cx, "Bed", lestuds_core::Place::Bed)))
                        .child(action_button("All lanes / next", "cycle-section", cx, |this, cx| {
                            this.cycle_section_filter(cx);
                        })),
                ),
        )
        .child(list)
        .child(
            div()
                .text_sm()
                .text_color(ui::col(p.muted))
                .child(format!(
                    "j/k move · Shift+J/K reorder · Enter open · x done · s snooze · f focus · / lanes · i inbox · ⌘K search · {excluded} excluded by place · {snoozed} snoozed"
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
    ui::segment(ui::palette(cx), label, label, active, false)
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
    ui::segment(ui::palette(cx), label, label, active, false)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.set_place_filter(place, cx);
        }))
        .into_any_element()
}
