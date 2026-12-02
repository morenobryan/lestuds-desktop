//! Native reader presentation over the inert reader document.

use crate::ui::{self, col, TypeExt};
use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context, IntoElement};
use lestuds_desktop::theme;
use lestuds_desktop::{Block, Inline};

use crate::{action_button, Shell};

#[allow(clippy::cast_possible_truncation)] // Progress is only used for a pixel-width bar.
pub fn render(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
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
    let settings = format!("{} · {}", font.label(), width.label());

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
        .child(header(cx, settings))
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
                .child(
                    div().w_full().flex().justify_center().child(
                        ui::hero(p)
                            .w_full()
                            .max_w(px(width.points() + 136.0))
                            .px(px(68.0))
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
                            .child(content),
                    ),
                ),
        )
        .into_any_element()
}

/// The reader's top bar: back, title and meta line, typography controls and Done.
fn header(cx: &Context<Shell>, settings: String) -> AnyElement {
    let p = ui::palette(cx);
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_4()
        .px_4()
        .py_2()
        .bg(col(p.ground))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_3()
                .child(action_button(
                    "← Bench",
                    "close-reader",
                    cx,
                    |this, cx| {
                        this.close_reader_async(cx);
                    },
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .child(font_button("A−", "reader-font-smaller", cx, false))
                .child(div().text_sm().text_color(col(p.muted)).child(settings))
                .child(font_button("A+", "reader-font-larger", cx, true))
                .child(width_button("‹›", "reader-width-narrower", cx, false))
                .child(width_button("›‹", "reader-width-wider", cx, true)),
        )
        .child(action_button("Done", "reader-done", cx, |this, cx| {
            this.complete_async(cx);
        }))
        .into_any_element()
}

fn font_button(
    label: &'static str,
    id: &'static str,
    cx: &Context<Shell>,
    larger: bool,
) -> AnyElement {
    action_button(label, id, cx, move |this, cx| {
        this.controller.step_reader_font(larger);
        this.persist_reader_settings(cx);
    })
}

fn width_button(
    label: &'static str,
    id: &'static str,
    cx: &Context<Shell>,
    wider: bool,
) -> AnyElement {
    action_button(label, id, cx, move |this, cx| {
        this.controller.step_reader_line_width(wider);
        this.persist_reader_settings(cx);
    })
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
