//! A small Arc90/Readability-style main-content finder over the existing `scraper` tree.
//!
//! Paragraph-like elements vote for their parent and grandparent by text length and comma
//! count; class/id names add or subtract weight; link-heavy candidates are discounted. The
//! best candidate plus qualifying siblings is serialized back to HTML for the sanitizer.
//! Nothing here mutates or re-parses the document.

use std::collections::hash_map::Entry;
use std::collections::HashMap;

use ego_tree::NodeId;
use scraper::{ElementRef, Node};

/// Tags that never carry article text; their subtrees are skipped entirely.
const JUNK_TAGS: &[&str] = &[
    "script", "style", "noscript", "template", "nav", "aside", "footer", "form", "iframe", "svg",
    "button", "select", "object", "embed", "dialog",
];

/// Class/id fragments marking page chrome. Skipped on the first pass only.
const UNLIKELY: &[&str] = &[
    "banner",
    "breadcrumb",
    "combx",
    "comment",
    "community",
    "cover-wrap",
    "disqus",
    "extra",
    "footer",
    "gdpr",
    "header",
    "legend",
    "menu",
    "related",
    "remark",
    "replies",
    "rss",
    "shoutbox",
    "sidebar",
    "skyscraper",
    "social",
    "sponsor",
    "supplemental",
    "ad-break",
    "agegate",
    "pagination",
    "pager",
    "popup",
];

/// Fragments that rescue an element that also matches [`UNLIKELY`].
const MAYBE: &[&str] = &[
    "and", "article", "body", "column", "content", "main", "shadow",
];

const POSITIVE: &[&str] = &[
    "article", "body", "content", "entry", "hentry", "h-entry", "main", "page", "post", "text",
    "blog", "story",
];

const NEGATIVE: &[&str] = &[
    "hidden",
    "banner",
    "combx",
    "comment",
    "com-",
    "contact",
    "foot",
    "masthead",
    "media",
    "meta",
    "outbrain",
    "promo",
    "related",
    "scroll",
    "share",
    "shoutbox",
    "sidebar",
    "skyscraper",
    "sponsor",
    "shopping",
    "tags",
    "tool",
    "widget",
];

const VOID: &[&str] = &["br", "hr", "img", "input", "meta", "link", "source", "wbr"];

/// The article found by a pass: its HTML fragment and character length of its text.
pub struct Article {
    pub html: String,
    pub text_len: usize,
}

/// Find the main article under `root`. With `hints`, elements whose class or id looks like
/// chrome are skipped and class/id names weight scores; without, only tags and visibility
/// decide.
pub fn find_article(root: ElementRef<'_>, hints: bool, title: &str) -> Option<Article> {
    let mut scores: HashMap<NodeId, f64> = HashMap::new();
    let mut order: Vec<NodeId> = Vec::new();
    let mut stack = vec![root];
    while let Some(el) = stack.pop() {
        if is_junk(el, hints) {
            continue;
        }
        let name = el.value().name();
        if matches!(name, "p" | "pre" | "td") || has_direct_text_div(el, hints) {
            let text = plain_text(el, hints);
            let len = text.trim().chars().count();
            if len >= 25 {
                #[allow(clippy::cast_precision_loss)]
                let points = 1.0
                    + text.matches([',', '，']).count() as f64
                    + (len as f64 / 100.0).floor().min(3.0);
                for (depth, anc) in el
                    .ancestors()
                    .filter_map(ElementRef::wrap)
                    .take(2)
                    .enumerate()
                {
                    if let Entry::Vacant(slot) = scores.entry(anc.id()) {
                        slot.insert(initial_score(anc, hints));
                        order.push(anc.id());
                    }
                    if let Some(score) = scores.get_mut(&anc.id()) {
                        *score += if depth == 0 { points } else { points / 2.0 };
                    }
                }
            }
        }
        let children: Vec<_> = el.children().filter_map(ElementRef::wrap).collect();
        stack.extend(children.into_iter().rev());
    }

    // Discount by link density; pick the best (first wins ties, in document order).
    let mut best: Option<(NodeId, f64)> = None;
    for id in &order {
        let el = element(root, *id)?;
        let adjusted =
            scores.get(id).copied().unwrap_or_default() * (1.0 - link_density(el, hints));
        scores.insert(*id, adjusted);
        if best.is_none_or(|(_, s)| adjusted > s) {
            best = Some((*id, adjusted));
        }
    }
    let (mut top_id, mut top_score) = best?;
    // Climb while the parent scored higher: the article is split across siblings.
    while let Some(parent) = element(root, top_id)?.parent().and_then(ElementRef::wrap) {
        match scores.get(&parent.id()) {
            Some(&s) if s > top_score && parent.value().name() != "body" => {
                top_id = parent.id();
                top_score = s;
            }
            _ => break,
        }
    }

    let top = element(root, top_id)?;
    let mut html = String::new();
    let mut text_len = 0;
    let threshold = (top_score * 0.2).max(10.0);
    match top.parent().and_then(ElementRef::wrap) {
        Some(parent) if parent.value().name() != "html" => {
            for sibling in parent.children().filter_map(ElementRef::wrap) {
                if sibling.id() == top_id || sibling_qualifies(sibling, &scores, threshold, hints) {
                    text_len += plain_text(sibling, hints).trim().chars().count();
                    serialize(sibling, hints, title, &mut html);
                }
            }
        }
        _ => {
            text_len = plain_text(top, hints).trim().chars().count();
            serialize(top, hints, title, &mut html);
        }
    }
    (text_len > 0).then(|| Article {
        html: html.trim().to_owned(),
        text_len,
    })
}

/// Resolve a node id from the tree `root` belongs to.
fn element(root: ElementRef<'_>, id: NodeId) -> Option<ElementRef<'_>> {
    root.tree().get(id).and_then(ElementRef::wrap)
}

fn sibling_qualifies(
    el: ElementRef<'_>,
    scores: &HashMap<NodeId, f64>,
    threshold: f64,
    hints: bool,
) -> bool {
    if is_junk(el, hints) {
        return false;
    }
    if scores.get(&el.id()).is_some_and(|&s| s >= threshold) {
        return true;
    }
    if el.value().name() != "p" {
        return false;
    }
    let text = plain_text(el, hints);
    let text = text.trim();
    let len = text.chars().count();
    let density = link_density(el, hints);
    (len > 80 && density < 0.25) || (len > 0 && len <= 80 && density == 0.0 && text.ends_with('.'))
}

/// A `div` with its own non-blank text node and no block children behaves like a paragraph.
fn has_direct_text_div(el: ElementRef<'_>, hints: bool) -> bool {
    el.value().name() == "div"
        && el
            .children()
            .any(|c| matches!(c.value(), Node::Text(t) if !t.trim().is_empty()))
        && !el.children().filter_map(ElementRef::wrap).any(|c| {
            !is_junk(c, hints)
                && matches!(
                    c.value().name(),
                    "div" | "p" | "pre" | "table" | "ul" | "ol" | "blockquote" | "section"
                )
        })
}

fn initial_score(el: ElementRef<'_>, hints: bool) -> f64 {
    let base = match el.value().name() {
        "div" => 5.0,
        "pre" | "td" | "blockquote" => 3.0,
        "address" | "ol" | "ul" | "dl" | "dd" | "dt" | "li" | "form" => -3.0,
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "th" => -5.0,
        _ => 0.0,
    };
    base + if hints { class_weight(el) } else { 0.0 }
}

fn class_weight(el: ElementRef<'_>) -> f64 {
    let mut weight = 0.0;
    for value in [el.value().attr("class"), el.value().attr("id")]
        .into_iter()
        .flatten()
    {
        let value = value.to_ascii_lowercase();
        if NEGATIVE.iter().any(|n| value.contains(n)) {
            weight -= 25.0;
        }
        if POSITIVE.iter().any(|p| value.contains(p)) {
            weight += 25.0;
        }
    }
    weight
}

fn is_junk(el: ElementRef<'_>, hints: bool) -> bool {
    let v = el.value();
    let name = v.name();
    if JUNK_TAGS.contains(&name) {
        return true;
    }
    if v.attr("hidden").is_some() || v.attr("aria-hidden") == Some("true") {
        return true;
    }
    if v.attr("style").is_some_and(|s| {
        let s: String = s
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        s.contains("display:none") || s.contains("visibility:hidden")
    }) {
        return true;
    }
    if hints && !matches!(name, "body" | "html" | "article" | "main") {
        let ident = format!(
            "{} {}",
            v.attr("class").unwrap_or_default(),
            v.attr("id").unwrap_or_default()
        )
        .to_ascii_lowercase();
        return UNLIKELY.iter().any(|u| ident.contains(u))
            && !MAYBE.iter().any(|m| ident.contains(m));
    }
    false
}

/// Text of `el` excluding skipped subtrees.
fn plain_text(el: ElementRef<'_>, hints: bool) -> String {
    let mut out = String::new();
    collect(el, hints, false, &mut |t, _| out.push_str(t));
    out
}

fn link_density(el: ElementRef<'_>, hints: bool) -> f64 {
    let (mut total, mut linked) = (0usize, 0usize);
    collect(el, hints, false, &mut |t, in_link| {
        let n = t.trim().chars().count();
        total += n;
        if in_link {
            linked += n;
        }
    });
    if total == 0 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)]
    {
        linked as f64 / total as f64
    }
}

fn collect(el: ElementRef<'_>, hints: bool, in_link: bool, f: &mut dyn FnMut(&str, bool)) {
    for child in el.children() {
        match child.value() {
            Node::Text(t) => f(t, in_link),
            Node::Element(_) => {
                if let Some(c) = ElementRef::wrap(child) {
                    if !is_junk(c, hints) {
                        collect(c, hints, in_link || c.value().name() == "a", f);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Serialize `el` (outer HTML) skipping junk subtrees; the sanitizer re-parses the result.
fn serialize(el: ElementRef<'_>, hints: bool, title: &str, out: &mut String) {
    let name = el.value().name();
    // The reader shows the title itself; drop a heading that merely repeats it.
    if name == "h1" && !title.is_empty() && normalized(&plain_text(el, hints)) == title {
        return;
    }
    out.push('<');
    out.push_str(name);
    for (k, v) in el.value().attrs() {
        out.push(' ');
        out.push_str(k);
        out.push_str("=\"");
        out.push_str(&v.replace('&', "&amp;").replace('"', "&quot;"));
        out.push('"');
    }
    out.push('>');
    if VOID.contains(&name) {
        return;
    }
    for child in el.children() {
        match child.value() {
            Node::Text(t) if t.trim().is_empty() && is_container(name) => {}
            Node::Text(t) => {
                out.push_str(
                    &t.replace('&', "&amp;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;"),
                );
            }
            Node::Element(_) => {
                if let Some(c) = ElementRef::wrap(child) {
                    if !is_junk(c, hints) {
                        serialize(c, hints, title, out);
                    }
                }
            }
            _ => {}
        }
    }
    out.push_str("</");
    out.push_str(name);
    out.push('>');
}

fn normalized(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Elements whose whitespace-only text children are layout, not content.
fn is_container(name: &str) -> bool {
    matches!(
        name,
        "article"
            | "div"
            | "section"
            | "main"
            | "body"
            | "ul"
            | "ol"
            | "blockquote"
            | "table"
            | "tbody"
            | "tr"
            | "figure"
    )
}
