//! Bench presentation: the ranked list, moment controls and row actions.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, IntoElement, SharedString};
use lestuds_core::{ExtractionStatus, ItemState, Medium};
use lestuds_desktop::bench_layout::{
    hero_fit, lane_count, moment_sentence, other_lanes_divider, row_coverage,
};
use lestuds_desktop::calendar::MomentSource;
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
    let moment = shell.controller.moment();
    let sentence = moment_sentence(moment.minutes, moment.place);
    let focused = shell.controller.focus_section().map(|section| section.id);
    let lane_ids: Vec<_> = rows.iter().map(|(_, row)| row.section_id).collect();
    let divider = other_lanes_divider(
        &rows
            .iter()
            .map(|(_, row)| focused.is_some() && row.section_id == focused)
            .collect::<Vec<_>>(),
    );

    let mut list = ui::panel(p).flex().flex_col().gap_1().p_2();
    let mut hero = None;
    if rows.is_empty() {
        list = list.child(
            div()
                .p_6()
                .text_color(ui::col(p.muted))
                .child("Nothing matches this moment. Try a longer break or another place."),
        );
    }
    for (index, (id, row)) in rows.into_iter().enumerate() {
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
        let open = bench_button(
            if index == 0 && row.medium == Medium::Article {
                "Open in Reader"
            } else {
                "Open"
            },
            format!("open-{id}"),
            index == 0,
            cx,
            move |this, cx| {
                this.controller.select_bench(id);
                this.open_async(cx);
            },
        );
        let done = bench_button("Done", format!("done-{id}"), false, cx, move |this, cx| {
            this.controller.select_bench(id);
            this.complete_async(cx);
        });
        let snooze = bench_button(
            "Snooze",
            format!("snooze-{id}"),
            false,
            cx,
            move |this, cx| {
                this.controller.select_bench(id);
                this.snooze_async(cx);
            },
        );
        let up = bench_button(
            "↑",
            format!("move-up-{id}"),
            false,
            cx,
            move |this, cx| {
                this.controller.select_bench(id);
                this.move_selected_async(MoveDirection::Up, cx);
            },
        );
        let down = bench_button(
            "↓",
            format!("move-down-{id}"),
            false,
            cx,
            move |this, cx| {
                this.controller.select_bench(id);
                this.move_selected_async(MoveDirection::Down, cx);
            },
        );
        let mut controls = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(open)
            .child(done)
            .child(snooze);
        if can_reorder {
            controls = controls.child(up).child(down);
        }

        if index == 0 {
            let fit = hero_fit(moment.minutes, row.est_minutes);
            let mut card = ui::hero(p)
                .flex()
                .flex_col()
                .gap_3()
                .px(px(32.0))
                .py(px(26.0))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_3()
                        .child(ui::caps("UP NEXT", ui::col(p.text)))
                        .child(ui::caps(medium_label(row.medium), ui::col(p.accent)))
                        .child(
                            div()
                                .ty(lestuds_desktop::theme::ty::META)
                                .text_color(ui::col(p.muted))
                                .child(meta),
                        ),
                )
                .child(
                    div()
                        .ty(lestuds_desktop::theme::ty::DISPLAY)
                        .child(row.title),
                )
                .child(controls);
            if is_selected {
                card = card.child(ui::caps("SELECTED", ui::col(p.accent)));
            }
            if let Some(fit) = fit {
                card = card.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .ty(lestuds_desktop::theme::ty::META)
                                .text_color(ui::col(p.muted))
                                .child(fit.label()),
                        )
                        .child(ui::bar(p, Some(120.0), 6.0, fit.fraction, p.inset1)),
                );
                if let Some(spare) = fit.spare_label() {
                    card = card.child(
                        div()
                            .ty(lestuds_desktop::theme::ty::META)
                            .text_color(ui::col(p.muted))
                            .child(spare),
                    );
                }
            }
            hero = Some(
                card.id(SharedString::from(format!("bench-row-{id}")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.controller.select_bench(id);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
            continue;
        }
        if divider == Some(index) {
            list = list.child(
                div()
                    .px_3()
                    .py_2()
                    .child(ui::caps("OTHER LANES", ui::col(p.muted))),
            );
        }
        let coverage = row_coverage(moment.minutes, row.est_minutes);
        let medium_color = match row.medium {
            Medium::Article => p.article,
            Medium::Paper => p.paper,
            Medium::Video => p.video,
            Medium::Book => p.book,
            Medium::Project => p.project,
        };
        let reading = row.state == ItemState::Reading;
        let status = match row.state {
            ItemState::Inbox => "inbox",
            ItemState::Queued => "queued",
            ItemState::Reading => "reading",
            ItemState::Done => "done",
            ItemState::Archived => "archived",
        };
        let mut info = div()
            .flex()
            .flex_col()
            .items_end()
            .gap_1()
            .child(div().ty(lestuds_desktop::theme::ty::META).child(estimate));
        if let Some(coverage) = coverage {
            info = info.child(ui::bar(p, Some(72.0), 4.0, coverage, p.inset1));
        }
        list = list.child(
            ui::list_row(
                p,
                SharedString::from(format!("bench-row-{id}")),
                is_selected,
            )
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .px(px(14.0))
            .py(px(6.0))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.controller.select_bench(id);
                cx.notify();
            }))
            .child(
                div()
                    .w(px(76.0))
                    .child(ui::caps(medium_label(row.medium), ui::col(medium_color))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(180.0))
                    .ty(lestuds_desktop::theme::ty::TITLE)
                    .child(row.title),
            )
            .child(
                div()
                    .w(px(100.0))
                    .ty(lestuds_desktop::theme::ty::META)
                    .text_color(ui::col(p.muted))
                    .child(section),
            )
            .child(ui::status_chip(p, status, reading, is_selected))
            .child(info)
            .when(is_selected, |row| row.child(controls)),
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

    let mut lanes = div().flex().flex_wrap().items_center().gap_2();
    for section in shell.controller.sections() {
        let id = section.id;
        let name = if section.is_focus {
            format!("★ {}  {}", section.name, lane_count(&lane_ids, id))
        } else {
            format!("{}  {}", section.name, lane_count(&lane_ids, id))
        };
        lanes = lanes.child(
            div()
                .id(SharedString::from(format!("lane-{id}")))
                .h(px(40.0))
                .px(px(16.0))
                .rounded(px(12.0))
                .flex()
                .items_center()
                .text_color(ui::col(if section.is_focus {
                    p.star_text
                } else {
                    p.muted
                }))
                .bg(ui::col(if section.is_focus {
                    p.focus_tint
                } else if moment.section == Some(id) {
                    p.selected
                } else {
                    p.ground
                }))
                .when(moment.section == Some(id), |lane| {
                    lane.border_1().border_color(ui::col(p.accent))
                })
                .cursor_pointer()
                .child(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.controller.set_section(Some(id));
                    this.refresh_async(cx);
                    cx.notify();
                })),
        );
    }

    div()
        .id("bench-scroll")
        .overflow_y_scroll()
        .flex()
        .items_center()
        .flex_col()
        .gap_4()
        .p(px(24.0))
        .flex_1()
        .child(div().w_full().max_w(px(880.0)).flex().flex_col().gap_4()
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_4()
                .child(div().flex().flex_col().gap_2()
                    .child(div().ty(lestuds_desktop::theme::ty::HEADING).child(format!("{}{}", sentence.lead, sentence.place)))
                    .when(shell.controller.moment_source() == MomentSource::Calendar, |heading| heading.child(div().ty(lestuds_desktop::theme::ty::META).text_color(ui::col(p.star_text)).child(shell.controller.moment_label()))))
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
        .child(lanes)
        .child(div().ty(lestuds_desktop::theme::ty::META).text_color(ui::col(p.muted)).child("Lane counts reflect the current Bench"))
        .children(hero)
        .child(div().flex().flex_wrap().gap_2().px(px(14.0)).child(ui::caps("THEN", ui::col(p.text))).child(div().ty(lestuds_desktop::theme::ty::META).text_color(ui::col(p.muted)).child(moment.minutes.map_or_else(|| "bar = coverage for this moment".to_owned(), |minutes| format!("bar = what {minutes} min covers")))))
        .child(list)
        .child(
            div()
                .text_sm()
                .text_color(ui::col(p.muted))
                .child(format!(
                    "j/k move · Shift+J/K reorder · Enter open · x done · s snooze · f focus · / lanes · i inbox · ⌘K search · {excluded} excluded by place · {snoozed} snoozed"
                )),
        ))
        .into_any_element()
}

fn bench_button<F>(
    label: &'static str,
    id: String,
    primary: bool,
    cx: &Context<Shell>,
    handler: F,
) -> AnyElement
where
    F: Fn(&mut Shell, &mut Context<Shell>) + 'static,
{
    ui::pill_button(
        ui::palette(cx),
        if primary {
            ui::ButtonKind::Primary
        } else {
            ui::ButtonKind::Secondary
        },
        !primary,
        SharedString::from(id),
        label,
        None,
    )
    .on_click(cx.listener(move |this, _, _, cx| {
        cx.stop_propagation();
        handler(this, cx);
        cx.notify();
    }))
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
