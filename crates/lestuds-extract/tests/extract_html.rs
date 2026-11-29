//! Integration tests for HTML extraction and sanitization.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_core::reading_minutes;
use lestuds_extract::{extract_html, ExtractError};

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
