//! Native reader presentation over the inert reader document.

use gpui::prelude::*;
use gpui::{div, px, rgb, AnyElement, Context, IntoElement};
use lestuds_desktop::{Block, Inline};

use crate::{action_button, Shell};

#[allow(clippy::too_many_lines)]
pub fn render(shell: &Shell, cx: &Context<Shell>) -> AnyElement {
    let Some(snapshot) = shell.controller.reader() else {
        return div().p_6().child("No article is open.").into_any_element();
    };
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

    let mut content = div()
        .flex()
        .flex_col()
        .gap_3()
        .max_w(px(width.points()))
        .text_size(px(font.points()));
    if blocks.is_empty() {
        content = content.child(
            div()
                .p_6()
                .text_color(rgb(0x9a_9a9a))
                .child(if has_content {
                    "This article has no readable blocks."
                } else {
                    "Extraction is still pending. The text will appear when it finishes."
                }),
        );
    }
    for block in blocks {
        content = content.child(block_element(block));
    }

    div()
        .flex()
        .flex_col()
        .flex_1()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap_4()
                .px_4()
                .py_2()
                .bg(rgb(0x18_1818))
                .border_b_1()
                .border_color(rgb(0x2a_2a2a))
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
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(div().text_lg().child(title))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(rgb(0x9a_9a9a))
                                        .child(format!("{medium} · {estimate} · {progress_label}")),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_1()
                        .child(font_button("A−", "reader-font-smaller", cx, false))
                        .child(div().text_sm().text_color(rgb(0x9a_9a9a)).child(format!(
                            "{} · {}",
                            font.label(),
                            width.label()
                        )))
                        .child(font_button("A+", "reader-font-larger", cx, true))
                        .child(width_button("‹›", "reader-width-narrower", cx, false))
                        .child(width_button("›‹", "reader-width-wider", cx, true)),
                )
                .child(action_button("Done", "reader-done", cx, |this, cx| {
                    this.complete_async(cx);
                })),
        )
        .child(
            div()
                .id("reader-scroll")
                .track_scroll(&shell.scroll)
                .overflow_y_scroll()
                .flex_1()
                .p_6()
                .gap_4()
                .on_scroll_wheel(cx.listener(|this, _, _, cx| {
                    this.schedule_scroll_flush(cx);
                }))
                .child(div().w_full().flex().justify_center().child(content)),
        )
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

fn block_element(block: Block) -> AnyElement {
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
            .border_l_2()
            .border_color(rgb(0x6e_a8fe))
            .pl_3()
            .text_color(rgb(0xb8_b8b8))
            .child(blocks_text(&blocks))
            .into_any_element(),
        Block::CodeBlock { text, language } => {
            let label = language.map_or_else(String::new, |language| format!("{language}\n"));
            div()
                .bg(rgb(0x22_2222))
                .rounded_md()
                .px_3()
                .py_2()
                .text_sm()
                .child(format!("{label}{text}"))
                .into_any_element()
        }
        Block::Image { alt, .. } => div()
            .italic()
            .text_color(rgb(0x9a_9a9a))
            .child(format!("[image: {alt}]"))
            .into_any_element(),
        Block::Rule => div().h_1().w_full().bg(rgb(0x33_3333)).into_any_element(),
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
