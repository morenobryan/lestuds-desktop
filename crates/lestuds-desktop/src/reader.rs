//! Native reader presentation over the inert reader document.

use crate::ui::{self, col, TypeExt};
use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, IntoElement, Window};
use lestuds_desktop::theme;
use lestuds_desktop::{Block, Inline};
use lestuds_store::config::{ReaderFontSize, ReaderLineWidth};

use crate::{action_button, Shell};

#[allow(clippy::cast_possible_truncation, clippy::too_many_lines)] // Reader composition and its progress bar.
pub fn render(shell: &Shell, window: &Window, cx: &Context<Shell>) -> AnyElement {
    let Some(snapshot) = shell.controller.reader() else {
        return div().p_6().child("No article is open.").into_any_element();
    };
    let p = ui::palette(cx);
    let title = snapshot.item.title.clone();
    let medium = format!("{:?}", snapshot.item.medium);
    let estimate = snapshot
        .item
        .est_minutes
        .map_or_else(|| "~".to_owned(), |minutes| format!("{minutes} min"));
    let blocks = snapshot.document.blocks.clone();
    let has_content = snapshot.has_content;
    let progress = shell
        .controller
        .reader_progress()
        .unwrap_or(snapshot.progress);
    let progress_label = format!("{:.0}% read", progress * 100.0);
    let font = shell.controller.reader_font_size();
    let width = shell.controller.reader_line_width();
    let meta = format!("{medium} · {estimate} · {progress_label}");
    let side_columns = reader_has_side_columns(f32::from(window.viewport_size().width));

    let mut content = div()
        .flex()
        .flex_col()
        .gap_5()
        .w_full()
        .max_w(px(width.points()))
        .font_family(theme::font::SERIF)
        .text_color(col(p.text))
        .text_size(px(font.points()))
        .line_height(px(font.points() * 1.62));
    if blocks.is_empty() {
        content = content.child(div().p_6().text_color(col(p.muted)).child(if has_content {
            "This article has no readable blocks."
        } else {
            "Extraction is still pending. The text will appear when it finishes."
        }));
    }
    for block in blocks {
        content = content.child(block_element(block, p));
    }

    div()
        .flex()
        .flex_col()
        .flex_1()
        .child(header(cx, font, width))
        .child(ui::bar(p, None, 3.0, progress as f32, p.inset0))
        .child(
            div()
                .id("reader-scroll")
                .track_scroll(&shell.scroll)
                .overflow_y_scroll()
                .flex_1()
                .px(px(40.0))
                .py(px(24.0))
                .on_scroll_wheel(cx.listener(|this, _, _, cx| {
                    this.schedule_scroll_flush(cx);
                }))
                .child({
                    let sheet = ui::hero(p)
                        .w_full()
                        .min_w(px(0.0))
                        .max_w(px(width.points() + 136.0))
                        .px(px(if side_columns { 68.0 } else { 24.0 }))
                        .py(px(48.0))
                        .flex()
                        .flex_col()
                        .gap_5()
                        .child(ui::caps(meta.to_uppercase(), col(p.article)))
                        .child(
                            div()
                                .ty(theme::TypeStyle {
                                    size: 46.0,
                                    line: 50.0,
                                    weight: 600,
                                    ..theme::ty::HEADING
                                })
                                .child(title),
                        )
                        .child(content);
                    let details = div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(ui::caps("ON THE BENCH", col(p.muted)))
                        .child(div().text_sm().text_color(col(p.muted)).child(meta));
                    let keys = div()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(ui::caps("KEYS", col(p.muted)))
                        .child(
                            div()
                                .text_sm()
                                .text_color(col(p.muted))
                                .child("− / +  text size"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(col(p.muted))
                                .child("[ / ]  width"),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(col(p.muted))
                                .child("x  mark done"),
                        );
                    if side_columns {
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .gap_8()
                            .child(details.w(px(184.0)).flex_shrink_0())
                            .child(sheet.flex_1())
                            .child(keys.w(px(184.0)).flex_shrink_0())
                    } else {
                        div().w_full().flex().justify_center().child(sheet)
                    }
                }),
        )
        .into_any_element()
}

fn reader_has_side_columns(width: f32) -> bool {
    width >= 1000.0
}

/// The existing actions and settings remain available when the header wraps.
fn header(cx: &Context<Shell>, font: ReaderFontSize, width: ReaderLineWidth) -> AnyElement {
    let p = ui::palette(cx);
    let mut fonts = ui::seg_track(p, true, false);
    for (id, value) in [
        "reader-font-small",
        "reader-font-medium",
        "reader-font-large",
    ]
    .into_iter()
    .zip(ReaderFontSize::ALL)
    {
        fonts = fonts.child(
            ui::segment(p, id, value.label(), value == font, true).on_click(
                cx.listener(move |this, _, _, cx| this.settings_set_reader_font(value, cx)),
            ),
        );
    }
    let mut widths = ui::seg_track(p, true, false);
    for (id, label, value) in [
        ("reader-width-narrow", "N", ReaderLineWidth::Narrow),
        ("reader-width-medium", "M", ReaderLineWidth::Medium),
        ("reader-width-wide", "W", ReaderLineWidth::Wide),
    ] {
        widths = widths.child(ui::segment(p, id, label, value == width, true).on_click(
            cx.listener(move |this, _, _, cx| this.settings_set_reader_width(value, cx)),
        ));
    }
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .px_4()
        .py_2()
        .bg(col(p.ground))
        .child(action_button(
            "← Bench",
            "close-reader",
            cx,
            Shell::close_reader_async,
        ))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .child(ui::caps("TEXT", col(p.muted)))
                .child(fonts)
                .child(ui::caps("WIDTH", col(p.muted)))
                .child(widths),
        )
        .child(action_button("Done", "reader-done", cx, |this, cx| {
            this.complete_async(cx);
        }))
        .into_any_element()
}

fn block_element(block: Block, p: &theme::Palette) -> AnyElement {
    match block {
        Block::Paragraph(inlines) => div().child(inline_text(&inlines)).into_any_element(),
        Block::Heading { level, children } => {
            let text = inline_text(&children);
            let element = div()
                .font_weight(gpui::FontWeight::BOLD)
                .when(level <= 1, gpui::Styled::text_xl)
                .when(level > 1, gpui::Styled::text_lg);
            element.child(text).into_any_element()
        }
        Block::List { ordered, items } => {
            let mut list = div().flex().flex_col().gap_1();
            for (index, item) in items.iter().enumerate() {
                let prefix = if ordered {
                    format!("{}. ", index + 1)
                } else {
                    "• ".to_owned()
                };
                list = list.child(div().child(format!("{prefix}{}", blocks_text(item))));
            }
            list.into_any_element()
        }
        Block::Blockquote(blocks) => div()
            .pl_3()
            .text_color(col(p.muted))
            .child(blocks_text(&blocks))
            .into_any_element(),
        Block::CodeBlock { text, language } => {
            let label = language.map_or_else(String::new, |language| format!("{language}\n"));
            div()
                .bg(col(p.inset1))
                .rounded_md()
                .px_3()
                .py_2()
                .text_sm()
                .child(format!("{label}{text}"))
                .into_any_element()
        }
        Block::Image { alt, .. } => div()
            .italic()
            .text_color(col(p.muted))
            .child(format!("[image: {alt}]"))
            .into_any_element(),
        Block::Rule => div().h_1().w_full().bg(col(p.inset1)).into_any_element(),
    }
}

fn blocks_text(blocks: &[Block]) -> String {
    let mut text = String::new();
    for block in blocks {
        match block {
            Block::Paragraph(inlines) => push_line(&mut text, &inline_text(inlines)),
            Block::Heading { children, .. } => push_line(&mut text, &inline_text(children)),
            Block::List { items, .. } => {
                for item in items {
                    push_line(&mut text, &blocks_text(item));
                }
            }
            Block::Blockquote(nested) => push_line(&mut text, &blocks_text(nested)),
            Block::CodeBlock { text: code, .. } => push_line(&mut text, code),
            Block::Image { alt, .. } => push_line(&mut text, &format!("[image: {alt}]")),
            Block::Rule => {}
        }
    }
    text
}

fn push_line(target: &mut String, line: &str) {
    if !target.is_empty() {
        target.push(' ');
    }
    target.push_str(line);
}

fn inline_text(inlines: &[Inline]) -> String {
    let mut text = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(value) => text.push_str(value),
            Inline::Emphasis(children) | Inline::Strong(children) => {
                text.push_str(&inline_text(children));
            }
            Inline::Code(value) => {
                text.push('`');
                text.push_str(value);
                text.push('`');
            }
            Inline::Link { children, href } => {
                text.push_str(&inline_text(children));
                text.push_str(" (");
                text.push_str(href);
                text.push(')');
            }
            Inline::Image { alt, .. } => {
                text.push_str("[image: ");
                text.push_str(alt);
                text.push(']');
            }
        }
    }
    text
}

#[cfg(test)]
mod layout_tests {
    use super::reader_has_side_columns;

    #[test]
    fn side_columns_collapse_below_desktop_width() {
        assert!(!reader_has_side_columns(999.0));
        assert!(reader_has_side_columns(1000.0));
    }
}
