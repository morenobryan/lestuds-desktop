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
        let open = bench_button(
            if index == 0 && row.medium == Medium::Article {
                "Open in Reader"
            } else {
                "Open"
            },
            format!("open-{id}"),
            index == 0,
            Some("↵"),
            cx,
            move |this, cx| {
                this.controller.select_bench(id);
                this.open_async(cx);
            },
        );
        let done = bench_button(
            "Done",
            format!("done-{id}"),
            false,
            Some("x"),
            cx,
            move |this, cx| {
                this.controller.select_bench(id);
                this.complete_async(cx);
            },
        );
        let snooze = bench_button(
            "Snooze",
            format!("snooze-{id}"),
            false,
            Some("s"),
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
            None,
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
            None,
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

        let medium_color = match row.medium {
            Medium::Article => p.article,
            Medium::Paper => p.paper,
            Medium::Video => p.video,
            Medium::Book => p.book,
            Medium::Project => p.project,
        };
        let status = match row.state {
            ItemState::Inbox => "inbox",
            ItemState::Queued => "queued",
            ItemState::Reading => "reading",
            ItemState::Done => "done",
            ItemState::Archived => "archived",
        };
        if index == 0 {
            let fit = hero_fit(moment.minutes, row.est_minutes);
            let in_focus = focused.is_some() && row.section_id == focused;
            let section_tag = if in_focus {
                format!("★ {}", section.to_uppercase())
            } else {
                section.to_uppercase()
            };
            let mut top = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(12.0))
                .child(ui::caps("UP NEXT", ui::col(p.text)))
                .child(ui::caps(
                    medium_label(row.medium).to_uppercase(),
                    ui::col(medium_color),
                ))
                .child(ui::caps(
                    section_tag,
                    ui::col(if in_focus { p.star_text } else { p.muted }),
                ))
                .child(
                    div()
                        .ty(lestuds_desktop::theme::ty::META)
                        .text_color(ui::col(p.muted))
                        .child(format!("{status}{extraction} · {progress}")),
                );
            let mut bottom = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(10.0))
                .mt(px(22.0))
                .child(controls);
            if let Some(fit) = fit {
                top = top.child(div().flex_1()).child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .ty(lestuds_desktop::theme::ty::META)
                        .text_color(ui::col(p.muted))
                        .child(fit.label())
                        .child(ui::bar(p, Some(120.0), 6.0, fit.fraction, p.inset1)),
                );
                if let Some(spare) = fit.spare_label() {
                    bottom = bottom.child(div().flex_1()).child(
                        div()
                            .ty(lestuds_desktop::theme::ty::META)
                            .text_color(ui::col(p.muted))
                            .child(spare),
                    );
                }
            }
            let card = ui::hero(p)
                .flex()
                .flex_col()
                .gap(px(12.0))
                .px(px(32.0))
                .pt(px(26.0))
                .pb(px(24.0))
                .child(top)
                .child(
                    div()
                        .ty(lestuds_desktop::theme::ty::DISPLAY)
                        .child(row.title),
                )
                .child(bottom);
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
        let reading = row.state == ItemState::Reading;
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
            .child(div().w(px(76.0)).child(ui::caps(
                medium_label(row.medium).to_uppercase(),
                ui::col(medium_color),
            )))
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

    let focus_is_target = shell.controller.focus_target().is_some_and(|target| {
        shell
            .controller
            .focus_section()
            .is_some_and(|section| section.id == target)
    });
    let focus_action = ui::pill_button(
        p,
        ui::ButtonKind::Secondary,
        true,
        "toggle-focus",
        if focus_is_target {
            "Unfocus lane"
        } else {
            "Focus lane"
        },
        Some("f"),
    )
    .on_click(cx.listener(|this, _, _, cx| {
        this.toggle_focus_async(cx);
        cx.notify();
    }));

    let lane_tab = |id: SharedString, content: AnyElement, focus: bool, chosen: bool| {
        let tab = div()
            .id(id)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .h(px(40.0))
            .px(px(16.0))
            .rounded(px(lestuds_desktop::theme::radius::LG))
            .ty(lestuds_desktop::theme::TypeStyle {
                size: 15.0,
                line: 22.0,
                ..lestuds_desktop::theme::ty::LABEL
            })
            .cursor_pointer();
        let tab = if focus {
            tab.bg(ui::col(p.focus_tint)).text_color(ui::col(p.text))
        } else if chosen {
            tab.bg(ui::col(p.raised)).text_color(ui::col(p.text))
        } else {
            tab.text_color(ui::col(p.muted))
                .hover(|style| style.bg(ui::col(p.hover_fill(lestuds_desktop::theme::Level::L0))))
        };
        if chosen {
            tab.shadow(ui::shadows(p, lestuds_desktop::theme::Elevation::Ep))
                .child(content)
        } else {
            tab.child(content)
        }
    };
    let mut lanes = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0))
        .child(
            lane_tab(
                SharedString::from("lane-all"),
                div().child("All").into_any_element(),
                false,
                moment.section.is_none(),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.controller.set_section(None);
                this.refresh_async(cx);
                cx.notify();
            })),
        );
    for section in shell.controller.sections() {
        let id = section.id;
        let content = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .when(section.is_focus, |row| {
                row.child(div().text_color(ui::col(p.star)).child("★"))
            })
            .child(section.name.clone())
            .child(
                div()
                    .ty(lestuds_desktop::theme::TypeStyle {
                        size: 12.0,
                        line: 16.0,
                        weight: 500,
                        ..lestuds_desktop::theme::ty::LABEL
                    })
                    .text_color(ui::col(if section.is_focus {
                        p.star_text
                    } else {
                        p.muted
                    }))
                    .child(lane_count(&lane_ids, id).to_string()),
            )
            .into_any_element();
        lanes = lanes.child(
            lane_tab(
                SharedString::from(format!("lane-{id}")),
                content,
                section.is_focus,
                moment.section == Some(id),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.controller.set_section(Some(id));
                this.refresh_async(cx);
                cx.notify();
            })),
        );
    }
    lanes = lanes
        .child(div().flex_1())
        .child(action_button(
            "Next lane",
            "cycle-section",
            cx,
            |this, cx| {
                this.cycle_section_filter(cx);
            },
        ))
        .child(focus_action);

    let calendar_line = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .mt(px(8.0))
        .ty(lestuds_desktop::theme::TypeStyle {
            weight: 600,
            ..lestuds_desktop::theme::ty::META
        })
        .text_color(ui::col(
            if shell.controller.moment_source() == MomentSource::Calendar {
                p.star_text
            } else {
                p.muted
            },
        ))
        .child(shell.controller.moment_label())
        .child(ui::key_chip(p, "1–4", ui::ChipKind::Ground));

    let heading = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_end()
        .justify_between()
        .gap(px(24.0))
        .child(
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_baseline()
                        .ty(lestuds_desktop::theme::ty::HEADING)
                        .child(sentence.lead)
                        .child(div().italic().child(sentence.place)),
                )
                .child(calendar_line),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(
                    ui::seg_track(p, false, false)
                        .child(time_button(shell, cx, "5", Some(5)))
                        .child(time_button(shell, cx, "15", Some(15)))
                        .child(time_button(shell, cx, "30", Some(30)))
                        .child(time_button(shell, cx, "60+", None)),
                )
                .child(
                    ui::seg_track(p, false, false)
                        .child(place_button(shell, cx, "Desk", lestuds_core::Place::Desk))
                        .child(place_button(shell, cx, "Phone", lestuds_core::Place::Phone))
                        .child(place_button(shell, cx, "Bed", lestuds_core::Place::Bed)),
                ),
        );

    let then_note = moment.minutes.map_or_else(
        || "bar = coverage for this moment".to_owned(),
        |minutes| format!("bar = what {minutes} min covers"),
    );
    div()
        .id("bench-scroll")
        .overflow_y_scroll()
        .flex()
        .items_center()
        .flex_col()
        .px(px(24.0))
        .pt(px(12.0))
        .pb(px(8.0))
        .flex_1()
        .child(
            div()
                .w_full()
                .max_w(px(880.0))
                .flex()
                .flex_col()
                .child(heading)
                .child(div().mt(px(20.0)).child(lanes))
                .children(hero.map(|hero| div().mt(px(14.0)).child(hero)))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_baseline()
                        .gap(px(10.0))
                        .mt(px(22.0))
                        .px(px(14.0))
                        .child(ui::caps("THEN", ui::col(p.text)))
                        .child(
                            div()
                                .ty(lestuds_desktop::theme::ty::META)
                                .text_color(ui::col(p.muted))
                                .child(then_note),
                        ),
                )
                .child(div().mt(px(8.0)).child(list))
                .child(ui::hint_line(
                    p,
                    &[
                        "j/k move",
                        "⇧J/K reorder",
                        "↵ open",
                        "x done",
                        "s snooze",
                        "f focus lane",
                        "/ lanes",
                        "1–4 time",
                        "d p b place",
                        "i inbox",
                        "u add URL",
                        "⌘K search",
                    ],
                ))
                .child(
                    div()
                        .flex()
                        .justify_center()
                        .ty(lestuds_desktop::theme::ty::META)
                        .text_color(ui::col(p.muted))
                        .child(format!("{excluded} excluded by place · {snoozed} snoozed")),
                ),
        )
        .into_any_element()
}

fn bench_button<F>(
    label: &'static str,
    id: String,
    primary: bool,
    key: Option<&'static str>,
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
        key,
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
