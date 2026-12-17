//! Integration tests for HTML extraction and sanitization.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_core::reading_minutes;
use lestuds_extract::{extract_html, ExtractError, Extracted};

const ARTICLE: &[u8] = include_bytes!("fixtures/article.html");
const EMPTY: &[u8] = include_bytes!("fixtures/empty.html");
const BASE_URL: &str = "https://example.com/post";

#[test]
fn extracts_title_and_site() {
    let e = extract_html(ARTICLE, BASE_URL).expect("extract");
    assert_eq!(e.title, "The Shape of the Moment");
    assert_eq!(e.site.as_deref(), Some("example.com"));
}

#[test]
fn extracts_byline_from_meta() {
    let e = extract_html(ARTICLE, BASE_URL).expect("extract");
    assert_eq!(e.byline.as_deref(), Some("Jane Author"));
}

#[test]
fn drops_navigation_ads_and_scripts() {
    let e = extract_html(ARTICLE, BASE_URL).expect("extract");
    assert!(!e.text.contains("Sign up for our newsletter"));
    assert!(!e.text.contains("Sponsored"));
    assert!(!e.html.contains("<script"));
    assert!(!e.html.contains("<nav"));
}

#[test]
fn drops_tracking_pixels() {
    let e = extract_html(ARTICLE, BASE_URL).expect("extract");
    assert!(!e.html.contains("tracking"));
    assert!(!e.html.contains("width=\"1\""));
}

#[test]
fn sanitizer_strips_handlers_attributes_and_non_http_links() {
    let html = br#"<!DOCTYPE html><html><head><title>Sanitize me</title></head><body>
        <article>
          <h1>Sanitize me</h1>
          <p class="lead" id="intro" onclick="steal()">A paragraph with a class, an id, and a click handler.</p>
          <p>Links: <a href="javascript:alert(1)">bad</a>, <a href="mailto:a@b.com">mail</a>, <a href="https://ok.example/real">good</a>.</p>
        </article>
        </body></html>"#;
    let e = extract_html(html, BASE_URL).expect("extract");
    assert!(!e.html.contains("onclick"));
    assert!(!e.html.contains("class="));
    assert!(!e.html.contains("id="));
    assert!(!e.html.contains("javascript"));
    assert!(!e.html.contains("mailto"));
    assert!(e.html.contains("https://ok.example/real"));
}

#[test]
fn keeps_code_blocks_and_links() {
    let e = extract_html(ARTICLE, BASE_URL).expect("extract");
    assert!(e.html.contains("<pre"));
    assert!(e.html.contains("https://example.com/other"));
}

#[test]
fn absolutizes_relative_images() {
    let e = extract_html(ARTICLE, BASE_URL).expect("extract");
    assert!(e
        .html
        .contains("src=\"https://example.com/img/diagram.png\""));
}

#[test]
fn counts_words_and_estimates_minutes() {
    let e = extract_html(ARTICLE, BASE_URL).expect("extract");
    assert!(e.word_count > 0);
    assert_eq!(e.est_minutes, reading_minutes(e.word_count));
}

#[test]
fn empty_article_yields_ok_with_empty_text() {
    let e = extract_html(EMPTY, BASE_URL).expect("extract");
    assert_eq!(e.text, "");
    assert_eq!(e.html, "");
    assert_eq!(e.word_count, 0);
    assert_eq!(e.est_minutes, 1);
}

#[test]
fn invalid_utf8_does_not_panic() {
    // Lossy decoding or an explicit NoContent error are both acceptable; a panic is not.
    let result = extract_html(&[0xff, 0xfe, 0x00], BASE_URL);
    assert!(matches!(result, Ok(_) | Err(ExtractError::NoContent)));
}

#[test]
fn snapshot_sanitized_html() {
    let e = extract_html(ARTICLE, BASE_URL).expect("extract");
    insta::assert_snapshot!(e.html);
}

#[test]
fn snapshot_plain_text() {
    let e = extract_html(ARTICLE, BASE_URL).expect("extract");
    insta::assert_snapshot!(e.text);
}

/// A WordPress-style page whose article sits inside a `sidebar-container` wrapper, next to a
/// short "related post" card. Readability's unlikely-candidate rule deletes anything whose
/// class mentions "sidebar", so a single pass keeps only the card (the layout of the logrocket.com blog).
fn sidebar_wrapped_article() -> String {
    let paragraph = "An AI harness is the code and configuration around a model that controls \
        how it works, checks what it produces, and keeps a long task honest across sessions.";
    let body = format!("<p>{paragraph}</p>").repeat(40);
    format!(
        r#"<!DOCTYPE html><html><head><title>Build a harness</title></head><body>
        <div class="content-max-width"><div class="sidebar-container">
          <div id="the-content-container"><div class="lr-content">{body}</div></div>
        </div></div>
        <div class="related-card"><div class="card-body">
          <p>Building a Git-driven agentic workflow. Explore Git-driven agentic workflows,
          covering automation, CI checks, pull requests, and best practices.</p>
        </div></div>
        </body></html>"#
    )
}

#[test]
fn recovers_article_wrapped_in_a_sidebar_named_container() {
    let e = extract_html(sidebar_wrapped_article().as_bytes(), BASE_URL).expect("extract");
    assert!(
        e.text.contains("An AI harness is the code"),
        "text: {}",
        e.text
    );
    assert!(e.word_count >= 40 * 25, "word_count: {}", e.word_count);
    assert!(e.est_minutes >= 4, "est_minutes: {}", e.est_minutes);
}

fn page_with_head(head: &str) -> Vec<u8> {
    format!(
        "<html><head><title>T</title>{head}</head><body><article><p>{}</p></article></body></html>",
        "word ".repeat(200)
    )
    .into_bytes()
}

#[test]
fn description_prefers_og_over_meta() {
    let page = page_with_head(
        r#"<meta name="description" content="plain"><meta property="og:description" content="  og   summary ">"#,
    );
    let e = extract_html(&page, BASE_URL).expect("extract");
    assert_eq!(e.description.as_deref(), Some("og summary"));
}

#[test]
fn description_falls_back_to_meta_name() {
    let page = page_with_head(r#"<meta name="Description" content="plain">"#);
    let e = extract_html(&page, BASE_URL).expect("extract");
    assert_eq!(e.description.as_deref(), Some("plain"));
}

#[test]
fn empty_description_is_none() {
    let page = page_with_head(r#"<meta property="og:description" content="   ">"#);
    let e = extract_html(&page, BASE_URL).expect("extract");
    assert_eq!(e.description, None);
    assert_eq!(extract_html(ARTICLE, BASE_URL).unwrap().description, None);
}

#[test]
fn prefers_the_text_block_over_a_link_list_and_strips_the_title_suffix() {
    let para = "Prose, with commas, and enough length to score well as a paragraph of text.";
    let links = "<li><a href=\"/x\">A link that is only a link</a></li>".repeat(30);
    let html = format!(
        "<html><head><title>Real Title | The Site</title></head><body>\
         <div id=\"links\"><ul>{links}</ul></div>\
         <div class=\"story\"><h1>Real Title</h1><p>{para}</p><p>{para}</p><p>{para}</p></div>\
         </body></html>"
    );
    let e = extract_html(html.as_bytes(), BASE_URL).expect("extract");
    assert_eq!(e.title, "Real Title");
    assert!(e.text.contains("enough length to score"), "{}", e.text);
    assert!(!e.text.contains("only a link"), "{}", e.text);
    assert!(!e.text.starts_with("Real Title"), "{}", e.text);
}

#[test]
fn keeps_paragraphs_split_across_sibling_containers() {
    let para = "A reasonably long paragraph, with commas, that belongs to the article body.";
    let html = format!(
        "<html><body><div><div class=\"a\"><p>{para}</p><p>{para}</p></div>\
         <p>{para} Trailing paragraph sibling that should be kept as well.</p></div></body></html>"
    );
    let e = extract_html(html.as_bytes(), BASE_URL).expect("extract");
    assert!(e.text.contains("Trailing paragraph sibling"), "{}", e.text);
}

fn article(body: &str) -> Extracted {
    let long = "A long enough paragraph, with commas, to be the article body. ".repeat(12);
    let html = format!("<html><body><article><p>{long}</p>{body}</article></body></html>");
    extract_html(html.as_bytes(), "https://example.com/post").unwrap()
}

#[test]
fn tables_and_figures_keep_their_structure() {
    let e = article(
        "<table><thead><tr><th>Layer</th><th>Artifact</th></tr></thead>\
         <tbody><tr><td>1. Plan</td><td><code>plan.md</code></td></tr></tbody></table>\
         <figure><img src=\"/a.png\" alt=\"a\"><figcaption>The caption</figcaption></figure>",
    );
    assert!(
        e.html
            .contains("<tr><td>1. Plan</td><td><code>plan.md</code></td></tr>"),
        "{}",
        e.html
    );
    assert!(e.html.contains("<figcaption>The caption</figcaption>"));
    // Cells are separate words for search and the word count.
    assert!(
        e.text.contains("Layer Artifact 1. Plan plan.md"),
        "{}",
        e.text
    );
}

#[test]
fn lazy_images_get_their_real_source_and_keep_their_size() {
    let e = article(
        "<p><img src=\"data:image/gif;base64,R0\" data-src=\"/lazy.png\" width=\"640\" height=\"480\"></p>\
         <p><img alt=\"set\" srcset=\"/s.png 300w, /l.png 900w\"></p>\
         <p><picture><source srcset=\"/p,q.webp 1x\"><img alt=\"pic\"></picture></p>",
    );
    assert!(
        e.html.contains("src=\"https://example.com/lazy.png\""),
        "{}",
        e.html
    );
    assert!(e.html.contains("width=\"640\"") && e.html.contains("height=\"480\""));
    assert!(e.html.contains("src=\"https://example.com/l.png\""));
    assert!(e.html.contains("src=\"https://example.com/p,q.webp\""));
}

#[test]
fn a_picture_sized_image_is_not_taken_for_a_tracking_pixel() {
    let e = article(
        "<p><img src=\"/time-tracking.png\" width=\"800\" height=\"600\"><img src=\"/tracking.gif\"></p>",
    );
    assert!(e.html.contains("time-tracking.png"), "{}", e.html);
    assert!(!e.html.contains("tracking.gif"));
}
