//! HTML extraction: readability first, sanitization second.
//!
//! `extract_html` turns raw fetched bytes into the stored [`Extracted`] reading that search
//! and the reader consume. Readability is run to isolate the main article; when it finds
//! nothing the whole document `<body>` is used as a fallback. The resulting fragment is then
//! sanitized against a small structural allowlist, relative URLs are resolved against the base
//! URL, and tracking pixels are dropped.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::OnceLock;

use ammonia::{Builder, UrlRelative};
use ego_tree::NodeRef;
use lestuds_core::reading_minutes;
use readability::extractor::extract;
use scraper::{ElementRef, Html, Node, Selector};
use url::Url;

/// Errors that can occur while extracting readable content from a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractError {
    /// The input had no usable content.
    NoContent,
    /// The base URL could not be parsed as an http(s) URL.
    InvalidUrl(String),
}

impl fmt::Display for ExtractError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoContent => f.write_str("no content could be extracted"),
            Self::InvalidUrl(detail) => write!(f, "invalid base URL: {detail}"),
        }
    }
}

impl std::error::Error for ExtractError {}

/// The extracted, sanitized reading for a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extracted {
    /// The article title, from readability or the document `<title>`/`<h1>`.
    pub title: String,
    /// The author byline, from the document meta tags when present.
    pub byline: Option<String>,
    /// A short summary from `og:description` or `<meta name="description">`, when present.
    pub description: Option<String>,
    /// The base URL's host.
    pub site: Option<String>,
    /// Sanitized HTML of the article, or of the whole body when readability failed.
    pub html: String,
    /// Plain-text rendering of `html`, single-space normalised.
    pub text: String,
    /// The number of whitespace-separated tokens in `text`.
    pub word_count: u32,
    /// Estimated reading minutes from `word_count`.
    pub est_minutes: u32,
}

/// Tags the sanitizer keeps; everything else is stripped.
const ALLOWED_TAGS: &[&str] = &[
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "em",
    "strong",
    "blockquote",
    "pre",
    "code",
    "a",
    "img",
    "hr",
    "br",
];

/// Tags that introduce a visual block; the text extractor separates them with spaces.
const BLOCK_TAGS: &[&str] = &[
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "li",
    "blockquote",
    "pre",
    "hr",
    "br",
];

/// Meta names that carry an author byline.
const BYLINE_KEYS: &[&str] = &[
    "author",
    "byl",
    "byline",
    "dc.creator",
    "article:author",
    "sailthru.author",
];

/// Extract a readable, sanitized [`Extracted`] from raw HTML bytes.
///
/// Readability is run first; when it finds no article, the whole document `<body>` is used
/// instead. The result is sanitized against a small structural allowlist, relative URLs are
/// resolved against `base_url`, and tracking pixels are dropped. Invalid UTF-8 is decoded
/// lossily and never panics.
///
/// # Errors
///
/// Returns [`ExtractError::InvalidUrl`] when `base_url` is not a parseable http(s) URL.
#[allow(clippy::module_name_repetitions)]
pub fn extract_html(body: &[u8], base_url: &str) -> Result<Extracted, ExtractError> {
    // Valid UTF-8 (the common case) is borrowed, not copied.
    let html = String::from_utf8_lossy(body);
    let base = parse_base(base_url)?;
    let site = base.host_str().map(ToOwned::to_owned);

    let doc = Html::parse_document(&html);
    let byline = extract_byline(&doc);
    let description = extract_description(&doc);

    let (raw, title) = readable_content(&html, &base, &doc);

    let (html, text) = sanitize(&raw, &base);
    let word_count = u32::try_from(text.split_whitespace().count()).unwrap_or(u32::MAX);

    Ok(Extracted {
        title,
        byline,
        description,
        site,
        html,
        text,
        word_count,
        est_minutes: reading_minutes(word_count),
    })
}

/// Below this many characters of article text, readability is retried without class hints.
///
/// Mirrors Readability.js's `charThreshold`.
const MIN_ARTICLE_CHARS: usize = 500;

/// Run readability and fall back to the document body when it yields nothing.
///
/// The `readability` crate deletes every element whose class or id looks "unlikely" (for
/// example `sidebar-container`) before scoring, which can discard the real article and leave
/// a related-post card as the winner. Like Readability.js, a short result triggers a second
/// pass over the document with class and id attributes removed, and the longer article wins.
///
/// Returns the fragment to sanitize together with the article title.
fn readable_content(html: &str, base: &Url, doc: &Html) -> (String, String) {
    let text_len = |article: &(String, String, String)| article.0.trim().chars().count();
    let mut best = readability_article(html, base);
    if best
        .as_ref()
        .is_none_or(|a| text_len(a) < MIN_ARTICLE_CHARS)
    {
        if let Some(retry) = readability_article(&without_class_hints(doc), base) {
            if best.as_ref().is_none_or(|a| text_len(&retry) > text_len(a)) {
                best = Some(retry);
            }
        }
    }
    if let Some((_, content, title)) = best {
        return (content, title);
    }
    let body = body_inner_html(doc);
    if body.trim().is_empty() {
        (String::new(), String::new())
    } else {
        (body, fallback_title(doc))
    }
}

/// Run one readability pass, returning `(text, content, title)` when it isolated an article.
fn readability_article(html: &str, base: &Url) -> Option<(String, String, String)> {
    let mut bytes = html.as_bytes();
    let product = extract(&mut bytes, base).ok()?;
    found_article(&product.text, &product.content).then_some((
        product.text,
        product.content,
        product.title,
    ))
}

/// Serialize `doc` with every `class` and `id` attribute removed.
///
/// Without those hints readability scores the page on its text alone, so a wrapper named like
/// chrome (`sidebar-container`, `comment-area`) can no longer hide the article.
fn without_class_hints(doc: &Html) -> String {
    let mut doc = doc.clone();
    let ids: Vec<_> = doc.tree.nodes().map(|node| node.id()).collect();
    for id in ids {
        if let Some(mut node) = doc.tree.get_mut(id) {
            if let Node::Element(element) = node.value() {
                element
                    .attrs
                    .retain(|(name, _)| &*name.local != "class" && &*name.local != "id");
            }
        }
    }
    doc.html()
}

/// Return whether readability isolated a real article rather than the whole document.
///
/// When readability finds no candidate it degenerates to the document node, so its content is
/// the serialized `<html>` document (head included) and its text carries the page `<title>`.
/// That is treated as "found nothing" so the caller falls back to the body.
fn found_article(text: &str, content: &str) -> bool {
    !text.trim().is_empty() && !content.trim().is_empty() && !is_whole_document(content)
}

/// Return whether `html` is a serialized whole document rather than an article fragment.
fn is_whole_document(html: &str) -> bool {
    const MARKERS: [&[u8]; 3] = [b"<html", b"<head", b"<body"];
    // Case-insensitive scan without lowercasing (and so copying) the whole article.
    html.as_bytes().windows(5).any(|window| {
        MARKERS
            .iter()
            .any(|marker| window.eq_ignore_ascii_case(marker))
    })
}

/// Parse and validate the base URL, requiring an http(s) scheme.
fn parse_base(raw: &str) -> Result<Url, ExtractError> {
    let url = Url::parse(raw).map_err(|e| ExtractError::InvalidUrl(e.to_string()))?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return Err(ExtractError::InvalidUrl(format!(
            "unsupported scheme {}",
            url.scheme()
        )));
    }
    Ok(url)
}

/// Read the author byline from the document's meta tags, when present.
fn extract_byline(doc: &Html) -> Option<String> {
    let Ok(meta) = Selector::parse("meta") else {
        return None;
    };
    doc.select(&meta).find_map(|el| {
        let key = el
            .value()
            .attr("name")
            .or_else(|| el.value().attr("property"))?;
        let key = key.to_ascii_lowercase();
        if !BYLINE_KEYS.contains(&key.as_str()) {
            return None;
        }
        el.value()
            .attr("content")
            .map(str::trim)
            .filter(|content| !content.is_empty())
            .map(ToOwned::to_owned)
    })
}

/// Read a page summary: `og:description` first, then `<meta name="description">`.
fn extract_description(doc: &Html) -> Option<String> {
    let Ok(meta) = Selector::parse("meta") else {
        return None;
    };
    let find = |wanted: &str| {
        doc.select(&meta).find_map(|el| {
            let key = el
                .value()
                .attr("property")
                .or_else(|| el.value().attr("name"))?;
            if !key.eq_ignore_ascii_case(wanted) {
                return None;
            }
            el.value()
                .attr("content")
                .map(|content| content.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|content| !content.is_empty())
        })
    };
    find("og:description").or_else(|| find("description"))
}

/// Serialize the document `<body>`'s inner HTML, used when readability finds nothing.
fn body_inner_html(doc: &Html) -> String {
    let Ok(body) = Selector::parse("body") else {
        return String::new();
    };
    doc.select(&body)
        .next()
        .map_or_else(String::new, |el| el.inner_html())
}

/// Fall back to the document `<title>`, then its first `<h1>`, for the article title.
fn fallback_title(doc: &Html) -> String {
    for tag in ["title", "h1"] {
        let Ok(selector) = Selector::parse(tag) else {
            continue;
        };
        if let Some(title) = doc
            .select(&selector)
            .next()
            .map(|el| el.text().collect::<String>())
        {
            let title = title.trim();
            if !title.is_empty() {
                return title.to_owned();
            }
        }
    }
    String::new()
}

thread_local! {
    /// The base URL the current `sanitize` call resolves relative URLs against.
    static SANITIZE_BASE: RefCell<Option<Url>> = const { RefCell::new(None) };
}

/// Resolve a relative URL against the current call's base, as
/// `UrlRelative::RewriteWithBase` would; `None` drops the attribute.
fn resolve_against_base(url: &str) -> Option<Cow<'_, str>> {
    SANITIZE_BASE.with(|base| {
        base.borrow()
            .as_ref()
            .and_then(|base| base.join(url).ok())
            .map(|joined| Cow::Owned(joined.as_str().to_owned()))
    })
}

/// The sanitizer configuration that does not depend on the page, built once.
fn sanitizer() -> &'static Builder<'static> {
    static SANITIZER: OnceLock<Builder<'static>> = OnceLock::new();
    SANITIZER.get_or_init(|| {
        let tags = ALLOWED_TAGS.iter().copied().collect::<HashSet<_>>();

        // `width` and `height` pass through only so the pixel pass can see them; they
        // are removed again before the result is returned.
        let mut tag_attrs: HashMap<&str, HashSet<&str>> = HashMap::new();
        tag_attrs.insert("a", std::iter::once("href").collect());
        tag_attrs.insert(
            "img",
            ["src", "alt", "width", "height"].into_iter().collect(),
        );

        let schemes = ["http", "https"].into_iter().collect::<HashSet<_>>();

        let mut builder = Builder::default();
        builder
            .tags(tags)
            .tag_attributes(tag_attrs)
            .url_schemes(schemes)
            .url_relative(UrlRelative::Custom(Box::new(resolve_against_base)))
            .link_rel(None);
        builder
    })
}

/// Remove tracking pixels: images whose `src` path mentions "tracking" or that are 1×1.
///
/// Only needed when `src` paths can mention "tracking"; see [`sanitize`].
fn remove_tracking_pixels(html: &str) -> String {
    let Ok(img) = Selector::parse("img") else {
        return html.to_owned();
    };
    let mut doc = Html::parse_fragment(html);
    let ids: Vec<_> = doc
        .select(&img)
        .filter(|el| is_tracking_pixel(el))
        .map(|el| el.id())
        .collect();
    for id in ids {
        if let Some(mut node) = doc.tree.get_mut(id) {
            node.detach();
        }
    }
    doc.html()
}

/// Return whether an image is a tracking pixel by dimensions or path.
fn is_tracking_pixel(el: &ElementRef<'_>) -> bool {
    let one_by_one = el.attr("width") == Some("1") && el.attr("height") == Some("1");
    let tracked = el
        .attr("src")
        .is_some_and(|src| src.to_ascii_lowercase().contains("tracking"));
    one_by_one || tracked
}

/// Case-insensitive substring test that does not allocate.
fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}

/// Sanitize a fragment against the structural allowlist, resolving URLs and stripping
/// noise, then drop tracking pixels and build the plain text from the cleaned tree.
///
/// Returns `(sanitized html, plain text)`. The cleaned output is parsed once; that tree
/// is edited (1x1 pixels detached, the helper `width`/`height` attributes removed),
/// serialized, and walked for text, so no second parse or serialize is needed.
///
/// A tracking image is recognised by its raw `src`, which ammonia can strip or rewrite
/// before the tree is seen. Only when the fragment mentions "tracking" at all is the
/// separate pre-pass run, so ordinary pages skip it.
fn sanitize(html: &str, base: &Url) -> (String, String) {
    let prepared = if contains_ignore_ascii_case(html, "tracking") {
        Cow::Owned(remove_tracking_pixels(html))
    } else {
        Cow::Borrowed(html)
    };

    SANITIZE_BASE.with(|slot| *slot.borrow_mut() = Some(base.clone()));
    let cleaned = sanitizer().clean(&prepared).to_string();
    SANITIZE_BASE.with(|slot| *slot.borrow_mut() = None);

    let mut doc = Html::parse_fragment(&cleaned);
    let mut detach = Vec::new();
    let mut strip = Vec::new();
    for node in doc.tree.nodes() {
        let Node::Element(el) = node.value() else {
            continue;
        };
        if el.name() != "img" {
            continue;
        }
        if el.attr("width") == Some("1") && el.attr("height") == Some("1") {
            detach.push(node.id());
        } else if el.attr("width").is_some() || el.attr("height").is_some() {
            strip.push(node.id());
        }
    }
    for id in detach {
        if let Some(mut node) = doc.tree.get_mut(id) {
            node.detach();
        }
    }
    for id in strip {
        if let Some(mut node) = doc.tree.get_mut(id) {
            if let Node::Element(el) = node.value() {
                el.attrs
                    .retain(|(name, _)| &*name.local != "width" && &*name.local != "height");
            }
        }
    }

    let html = doc.root_element().inner_html();
    let mut out = String::new();
    for child in doc.tree.root().children() {
        collect_text(child, &mut out);
    }
    (html, normalize_whitespace(&out))
}

/// Recursively append the text of `node`, inserting spaces around block-level elements.
fn collect_text(node: NodeRef<'_, Node>, out: &mut String) {
    match node.value() {
        Node::Text(text) => out.push_str(text),
        Node::Element(el) => {
            let block = BLOCK_TAGS.contains(&el.name());
            if block {
                out.push(' ');
            }
            for child in node.children() {
                collect_text(child, out);
            }
            if block {
                out.push(' ');
            }
        }
        _ => {
            for child in node.children() {
                collect_text(child, out);
            }
        }
    }
}

/// Collapse every run of whitespace into a single space and trim.
fn normalize_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
