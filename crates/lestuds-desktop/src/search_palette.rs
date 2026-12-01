//! Command-K search palette overlay.
//!
//! Rendering only reads the controller's last search snapshot; the query runs on
//! the shell's background executor. The input is drawn as text with a caret so
//! keyboard routing stays in the GPUI-free controller.

use gpui::prelude::*;
use gpui::{div, px, rgb, rgba, AnyElement, Context, IntoElement, SharedString};
use lestuds_desktop::{medium_label, SearchPalettePhase, SEARCH_PALETTE_HINTS};

use crate::{action_button, Shell};

/// Render the palette overlay for the current controller snapshot.
// Rendering the palette is one declarative overlay; splitting the field, list and
// footer would scatter the key-hint layout without a reusable abstraction.
#[allow(clippy::if_not_else, clippy::too_many_lines)]
pub fn render(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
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
            .text_lg()
            .text_color(rgb(0x8a_8a8a))
            .child("Search titles and text…")
    } else {
        div().text_lg().text_color(rgb(0xee_eeee)).child(query)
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
        .gap_1()
        .max_h(px(360.0))
        .overflow_y_scroll();
    if phase != SearchPalettePhase::Results {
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
                .text_sm()
                .text_color(rgb(0x9a_9a9a))
                .child(message),
        );
    } else {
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
                div()
                    .id(SharedString::from(format!("search-row-{}", row.item_id)))
                    .flex()
                    .flex_col()
                    .gap_1()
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
                        this.controller.search_select(row.item_id);
                        cx.notify();
                    }))
                    .child(div().text_base().child(row.title))
                    .child(div().text_sm().text_color(rgb(0x9a_9a9a)).child(meta))
                    .child(div().text_sm().text_color(rgb(0x8a_8a8a)).child(snippet)),
            );
        }
    }

    let mut messages = div().flex().flex_col().gap_1();
    if let Some(error) = palette_error.or(global_error) {
        messages = messages.child(
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(0x3a_1a1a))
                .text_sm()
                .text_color(rgb(0xf0_a0a0))
                .child(error),
        );
    }
    if let Some(notice) = notice {
        messages = messages.child(
            div()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(rgb(0x3a_321a))
                .text_sm()
                .text_color(rgb(0xf0_d080))
                .child(notice),
        );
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

    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x0000_00b4))
        .occlude()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .w(px(640.0))
                .p_4()
                .rounded_lg()
                .border_1()
                .border_color(rgb(0x3a_4a5a))
                .bg(rgb(0x1b_1b1b))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_1()
                                .child(field)
                                .child(div().text_lg().text_color(rgb(0x6e_a8fe)).child("▌")),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(0x8a_8a8a))
                                .child(count_label),
                        ),
                )
                .child(list)
                .child(messages)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(0x8a_8a8a))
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
                        ),
                ),
        )
        .into_any_element()
}
