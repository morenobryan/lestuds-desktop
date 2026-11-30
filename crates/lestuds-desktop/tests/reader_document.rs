//! Fixture tests for the GPUI-free reader document conversion.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_desktop::reader_document::{Block, Inline, ReaderDocument};

fn document(html: &str) -> ReaderDocument {
    ReaderDocument::from_stored_html(html, "")
}

fn plain(inlines: &[Inline]) -> String {
    let mut out = String::new();
    for inline in inlines {
        match inline {
            Inline::Text(text) | Inline::Code(text) => out.push_str(text),
            Inline::Emphasis(children)
            | Inline::Strong(children)
            | Inline::Link { children, .. } => {
                out.push_str(&plain(children));
            }
            Inline::Image { alt, .. } => {
                out.push_str("[image:");
                out.push_str(alt);
                out.push(']');
            }
        }
    }
    out
}

fn links(inlines: &[Inline], out: &mut Vec<String>) {
    for inline in inlines {
        match inline {
            Inline::Link { children, href } => {
                out.push(href.clone());
                links(children, out);
            }
            Inline::Emphasis(children) | Inline::Strong(children) => links(children, out),
            _ => {}
        }
    }
}

fn block_text(block: &Block) -> String {
    match block {
        Block::Paragraph(inlines)
        | Block::Heading {
            children: inlines, ..
        } => plain(inlines),
        Block::List { items, .. } => items
            .iter()
            .flatten()
            .map(block_text)
            .collect::<Vec<_>>()
            .join(" "),
        Block::Blockquote(blocks) => blocks.iter().map(block_text).collect::<Vec<_>>().join(" "),
        Block::CodeBlock { text, .. } => text.clone(),
        Block::Image { alt, .. } => format!("[image:{alt}]"),
        Block::Rule => String::new(),
    }
}

#[test]
fn headings_become_leveled_blocks() {
    let doc = document("<h1>Top</h1><h3>Nested</h3><p>Body</p>");
    assert_eq!(doc.blocks.len(), 3);
    match &doc.blocks[0] {
        Block::Heading { level, children } => {
            assert_eq!(*level, 1);
            assert_eq!(plain(children), "Top");
        }
        other => panic!("expected heading, got {other:?}"),
    }
    match &doc.blocks[1] {
        Block::Heading { level, children } => {
            assert_eq!(*level, 3);
            assert_eq!(plain(children), "Nested");
        }
        other => panic!("expected heading, got {other:?}"),
    }
}

#[test]
fn emphasis_strong_and_inline_code_are_preserved() {
    let doc = document(
        "<p>Some <em>emphasis</em>, <strong>strong</strong> and <code>inline()</code> text.</p>",
    );
    let Block::Paragraph(inlines) = &doc.blocks[0] else {
        panic!("expected paragraph, got {:?}", doc.blocks[0]);
    };

    match &inlines[1] {
        Inline::Emphasis(children) => assert_eq!(plain(children), "emphasis"),
        other => panic!("expected emphasis, got {other:?}"),
    }
    match &inlines[3] {
        Inline::Strong(children) => assert_eq!(plain(children), "strong"),
        other => panic!("expected strong, got {other:?}"),
    }
    match &inlines[5] {
        Inline::Code(code) => assert_eq!(code, "inline()"),
        other => panic!("expected inline code, got {other:?}"),
    }
    assert_eq!(plain(inlines), "Some emphasis, strong and inline() text.");
}

#[test]
fn ordered_and_unordered_lists_keep_nested_blocks() {
    let unordered = document("<ul><li>one</li><li>two<ul><li>nested</li></ul></li></ul>");
    let Block::List { ordered, items } = &unordered.blocks[0] else {
        panic!("expected list, got {:?}", unordered.blocks[0]);
    };
    assert!(!*ordered);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].len(), 1);
    assert_eq!(block_text(&items[0][0]), "one");
    assert_eq!(items[1].len(), 2);
    assert_eq!(block_text(&items[1][0]), "two");
    let Block::List {
        ordered: false,
        items: nested,
    } = &items[1][1]
    else {
        panic!("expected nested list, got {:?}", items[1][1]);
    };
    assert_eq!(block_text(&nested[0][0]), "nested");

    let ordered_doc = document("<ol><li>first</li><li>second</li></ol>");
    let Block::List { ordered, items } = &ordered_doc.blocks[0] else {
        panic!("expected ordered list, got {:?}", ordered_doc.blocks[0]);
    };
    assert!(*ordered);
    assert_eq!(items.len(), 2);
    assert_eq!(block_text(&items[0][0]), "first");
    assert_eq!(block_text(&items[1][0]), "second");
}

#[test]
fn blockquotes_nest_their_blocks() {
    let doc = document("<blockquote><p>Quoted words</p><p>More</p></blockquote>");
    let Block::Blockquote(blocks) = &doc.blocks[0] else {
        panic!("expected blockquote, got {:?}", doc.blocks[0]);
    };
    assert_eq!(blocks.len(), 2);
    match &blocks[0] {
        Block::Paragraph(inlines) => assert_eq!(plain(inlines), "Quoted words"),
        other => panic!("expected quoted paragraph, got {other:?}"),
    }
}

#[test]
fn preformatted_code_keeps_language_and_whitespace() {
    let doc = document(
        "<pre><code class=\"language-rust\">fn main() {\n    let value = 1;\n}</code></pre>",
    );
    let Block::CodeBlock { language, text } = &doc.blocks[0] else {
        panic!("expected code block, got {:?}", doc.blocks[0]);
    };
    assert_eq!(language.as_deref(), Some("rust"));
    assert!(text.contains("fn main() {"));
    assert!(text.contains("    let value = 1;"));
}

#[test]
fn only_http_links_become_link_actions() {
    let doc = document(
        "<p><a href=\"https://example.test/a\">safe</a> \
         <a href=\"javascript:alert(1)\">unsafe</a> \
         <a href=\"/local\">relative</a> \
         <a href=\"data:text/html,hi\">data</a></p>",
    );
    let Block::Paragraph(inlines) = &doc.blocks[0] else {
        panic!("expected paragraph, got {:?}", doc.blocks[0]);
    };
    let mut found = Vec::new();
    links(inlines, &mut found);
    assert_eq!(found, vec!["https://example.test/a".to_owned()]);
    assert!(plain(inlines).contains("unsafe"));
    assert!(plain(inlines).contains("relative"));
}

#[test]
fn images_become_placeholders_and_are_never_resolved() {
    let doc = document(
        "<p>see <img src=\"https://example.test/pic.png\" alt=\"A picture\"> now</p>\
         <img src=\"data:image/png;base64,AAAA\" alt=\"inline data\">",
    );

    let Block::Paragraph(inlines) = &doc.blocks[0] else {
        panic!("expected paragraph, got {:?}", doc.blocks[0]);
    };
    let image = inlines
        .iter()
        .find_map(|inline| match inline {
            Inline::Image { src, alt } => Some((src.clone(), alt.clone())),
            _ => None,
        })
        .expect("inline image placeholder");
    assert_eq!(image.0.as_deref(), Some("https://example.test/pic.png"));
    assert_eq!(image.1, "A picture");

    let Block::Image { src, alt } = &doc.blocks[1] else {
        panic!("expected image block, got {:?}", doc.blocks[1]);
    };
    assert!(src.is_none(), "non-http image sources are not kept");
    assert_eq!(alt, "inline data");
}

#[test]
fn horizontal_rules_become_rules() {
    let doc = document("<p>above</p><hr><p>below</p>");
    assert!(matches!(doc.blocks[1], Block::Rule));
}

#[test]
fn scripts_and_styles_are_stripped_without_execution() {
    let doc = document(
        "<html><head><script>alert('head')</script><style>body { color: red }</style></head>\
         <body><p>visible</p><script>evil()</script><style>p {}</style></body></html>",
    );
    assert_eq!(doc.blocks.len(), 1);
    let Block::Paragraph(inlines) = &doc.blocks[0] else {
        panic!("expected paragraph, got {:?}", doc.blocks[0]);
    };
    assert_eq!(plain(inlines), "visible");
}

#[test]
fn escaped_markup_stays_inert_text() {
    let doc = document("<p>&lt;script&gt;alert(1)&lt;/script&gt;</p>");
    let Block::Paragraph(inlines) = &doc.blocks[0] else {
        panic!("expected paragraph, got {:?}", doc.blocks[0]);
    };
    assert_eq!(plain(inlines), "<script>alert(1)</script>");
}

#[test]
fn empty_html_falls_back_to_stored_plain_text() {
    let doc = ReaderDocument::from_stored_html("", "First paragraph.\n\nSecond paragraph.");
    assert_eq!(doc.blocks.len(), 2);
    let Block::Paragraph(first) = &doc.blocks[0] else {
        panic!("expected paragraph, got {:?}", doc.blocks[0]);
    };
    assert_eq!(plain(first), "First paragraph.");
}

#[test]
fn html_without_readable_content_uses_the_fallback_text() {
    let doc = ReaderDocument::from_stored_html(
        "<html><head><script>evil()</script></head><body> </body></html>",
        "Recovered text.",
    );
    assert_eq!(doc.blocks.len(), 1);
    let Block::Paragraph(inlines) = &doc.blocks[0] else {
        panic!("expected fallback paragraph, got {:?}", doc.blocks[0]);
    };
    assert_eq!(plain(inlines), "Recovered text.");
}

#[test]
fn content_free_blocks_use_the_fallback_text() {
    for html in [
        "<p></p>",
        "<p>   </p>",
        "<h2></h2>",
        "<hr>",
        "<p></p><h2></h2><hr>",
    ] {
        let doc = ReaderDocument::from_stored_html(html, "Fallback paragraph.");
        assert_eq!(doc.blocks.len(), 1, "html: {html}");
        let Block::Paragraph(inlines) = &doc.blocks[0] else {
            panic!(
                "expected fallback paragraph for {html}, got {:?}",
                doc.blocks[0]
            );
        };
        assert_eq!(plain(inlines), "Fallback paragraph.");
    }
}

#[test]
fn content_free_blocks_are_filtered_when_readable_content_exists() {
    let doc = ReaderDocument::from_stored_html(
        "<p></p><h2>Title</h2><p>Body</p><hr>",
        "Fallback paragraph.",
    );
    assert_eq!(doc.blocks.len(), 3);
    let texts: Vec<String> = doc.blocks.iter().map(block_text).collect();
    assert_eq!(
        texts,
        vec!["Title".to_owned(), "Body".to_owned(), String::new()]
    );
    assert!(matches!(doc.blocks[2], Block::Rule));
}

#[test]
fn readable_html_wins_over_the_fallback() {
    let doc = ReaderDocument::from_stored_html("<p>From HTML.</p>", "From fallback.");
    let Block::Paragraph(inlines) = &doc.blocks[0] else {
        panic!("expected paragraph, got {:?}", doc.blocks[0]);
    };
    assert_eq!(plain(inlines), "From HTML.");
}

#[test]
fn empty_html_and_empty_fallback_produce_an_empty_document() {
    let doc = ReaderDocument::from_stored_html("  \n ", "  \n\n ");
    assert_eq!(doc.blocks, Vec::new());
}
