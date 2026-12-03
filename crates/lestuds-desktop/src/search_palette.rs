//! Command-K search palette overlay.
//!
//! Rendering only reads the controller's last search snapshot; the query runs on
//! the shell's background executor. The input is drawn as text with a caret so
//! keyboard routing stays in the GPUI-free controller.

use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, IntoElement, SharedString};
use lestuds_desktop::theme;
use lestuds_desktop::{medium_label, SearchPalettePhase, SEARCH_PALETTE_HINTS};

use crate::ui::{self, col, col_a, TypeExt as _};
use crate::{action_button, Shell};

/// Render the palette overlay for the current controller snapshot.
// Rendering the palette is one declarative overlay; splitting the field, list and
// footer would scatter the key-hint layout without a reusable abstraction.
#[allow(clippy::too_many_lines)]
pub fn render(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let p = ui::palette(cx);
    let palette = shell.controller.search_palette();
    let phase = shell.controller.search_palette_phase();
    let query = palette.query.clone();
    let selected = palette.selected;
    let rows = palette.rows.clone();
    let palette_error = palette.error.clone();
    let global_error = shell.controller.error().map(str::to_owned);
    let notice = palette.notice.clone();
    let count = rows.len();

    let field = if query.is_empty() {
        div()
            .ty(theme::TypeStyle {
                weight: 500,
                size: 18.0,
                line: 26.0,
                ..theme::ty::BODY
            })
            .text_color(col(p.muted))
            .child("Search titles and text…")
    } else {
        div()
            .ty(theme::TypeStyle {
                weight: 500,
                size: 18.0,
                line: 26.0,
                ..theme::ty::BODY
            })
            .child(query)
    };

    let count_label = match phase {
        SearchPalettePhase::Blank => "type to search".to_owned(),
        SearchPalettePhase::Searching => "searching…".to_owned(),
        SearchPalettePhase::Error => "search failed".to_owned(),
        SearchPalettePhase::NoMatches => "no matches".to_owned(),
        SearchPalettePhase::NoMoreResults => "no remaining results".to_owned(),
        SearchPalettePhase::Results => {
            format!("{count} result{}", if count == 1 { "" } else { "s" })
        }
    };

    let mut list = div()
        .id("search-results")
        .flex()
        .flex_col()
        .gap(px(2.0))
        .px(px(8.0))
        .pt(px(4.0))
        .pb(px(10.0))
        .max_h(px(360.0))
        .overflow_y_scroll();
    if phase == SearchPalettePhase::Results {
        list = list.child(
            div()
                .px(px(12.0))
                .pt(px(10.0))
                .pb(px(4.0))
                .child(ui::caps("RESULTS", col(p.muted))),
        );
        for row in rows {
            let is_selected = Some(row.item_id) == selected;
            let section = row.section.unwrap_or_else(|| "—".to_owned());
            let estimate = row
                .est_minutes
                .map_or_else(|| "—".to_owned(), |minutes| format!("{minutes} min"));
            let meta = format!("{section} · {} · {estimate}", medium_label(row.medium));
            let snippet = if row.snippet.is_empty() {
                row.title.clone()
            } else {
                row.snippet.clone()
            };
            list = list.child(
                ui::list_row(
                    p,
                    SharedString::from(format!("search-row-{}", row.item_id)),
                    is_selected,
                )
                .flex()
                .flex_col()
                .gap(px(2.0))
                .px(px(12.0))
                .py(px(8.0))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.controller.search_select(row.item_id);
                    cx.notify();
                }))
                .child(div().ty(theme::ty::TITLE).child(row.title))
                .child(
                    div()
                        .ty(theme::ty::META)
                        .text_color(col(p.muted))
                        .child(meta),
                )
                .child(
                    div()
                        .ty(theme::ty::META)
                        .text_color(col(p.muted))
                        .child(snippet),
                ),
            );
        }
    } else {
        let message = match phase {
            SearchPalettePhase::Blank => "Type to search your saved items.",
            SearchPalettePhase::Searching => "Searching local titles and text…",
            SearchPalettePhase::Error => "Search failed; edit the query or retry.",
            SearchPalettePhase::NoMatches => "No matches for this query.",
            SearchPalettePhase::NoMoreResults => {
                "No remaining results. Completed items leave the palette."
            }
            SearchPalettePhase::Results => "",
        };
        list = list.child(
            div()
                .p_3()
                .ty(theme::ty::META)
                .text_color(col(p.muted))
                .child(message),
        );
    }

    let mut messages = div().flex().flex_col().gap_1().px(px(12.0)).pb(px(8.0));
    if let Some(error) = palette_error.or(global_error) {
        messages = messages.child(ui::banner(p, ui::Tone::Error, error));
    }
    if let Some(notice) = notice {
        messages = messages.child(ui::banner(p, ui::Tone::Info, notice));
    }

    let open = action_button("Open", "search-open", cx, |this, cx| {
        this.search_activate_async(cx);
    });
    let done = action_button("Done", "search-done", cx, |this, cx| {
        this.search_complete_async(cx);
    });
    let close = action_button("Close", "search-close", cx, |this, cx| {
        this.controller.close_search();
        cx.notify();
    });

    let input = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .h(px(60.0))
        .px(px(20.0))
        .child(
            div()
                .flex_1()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .child(field)
                .child(
                    div()
                        .ty(theme::ty::BODY)
                        .text_color(col(p.accent))
                        .child("▌"),
                ),
        )
        .child(
            div()
                .ty(theme::ty::META)
                .text_color(col(p.muted))
                .child(count_label),
        )
        .child(ui::key_chip(p, "esc", ui::ChipKind::Card));

    let footer = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .px(px(20.0))
        .py(px(8.0))
        .bg(col(p.inset1))
        .child(
            div()
                .ty(theme::TypeStyle {
                    weight: 400,
                    size: 12.0,
                    line: 18.0,
                    ..theme::ty::META
                })
                .text_color(col(p.muted))
                .child(SEARCH_PALETTE_HINTS),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap_2()
                .child(open)
                .child(done)
                .child(close),
        );

    div()
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .items_center()
        .pt(px(96.0))
        .bg(col_a(p.scrim.rgb, p.scrim.alpha))
        .occlude()
        .child(
            ui::overlay(p)
                .flex()
                .flex_col()
                .w(px(640.0))
                .max_w_full()
                .child(input)
                // The one same-hue hairline the depth rule allows: under the input.
                .child(div().h(px(1.0)).mx(px(12.0)).bg(col(p.hairline)))
                .child(list)
                .child(messages)
                .child(footer),
        )
        .into_any_element()
}
