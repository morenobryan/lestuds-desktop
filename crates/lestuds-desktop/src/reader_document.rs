//! Convert stored article HTML into an inert, UI-free reader document.
//!
//! The document keeps only structural text: scripts and styles are dropped,
//! link actions and image sources are limited to absolute HTTP(S) targets.
//! Nothing is fetched here: the front end loads pictures itself. Plain text is
//! retained as data, so markup in the source can never execute in the reader.

use std::sync::Arc;

use scraper::{ElementRef, Html, Node, Selector};
use serde::ser::Serializer;
use serde::Serialize;

/// A complete reader document: an ordered list of blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ReaderDocument {
    /// The document's top-level blocks.
    pub blocks: Arc<[Block]>,
}

impl ReaderDocument {
    /// Build a native document from stored extracted HTML.
    ///
    /// When the HTML has no readable blocks, `fallback_text` is split into
    /// paragraphs of inert text. Empty input on both sides yields an empty
    /// document.
    #[must_use]
    pub fn from_stored_html(html: &str, fallback_text: &str) -> Self {
        let mut blocks = prune_blocks(parse_document(html));
        if !blocks.iter().any(Block::has_visible_content) {
            blocks = fallback_blocks(fallback_text);
        }
        Self {
            blocks: blocks.into(),
        }
    }

    /// Whether the document has no blocks at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }
}

/// One block-level element of a reader document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// A paragraph of inline content.
    Paragraph(Vec<Inline>),
    /// A section heading with its level in `1..=6`.
    Heading {
        /// Heading level, where `1` is the top level.
        level: u8,
        /// The heading's inline content.
        children: Vec<Inline>,
    },
    /// An ordered or unordered list.
    List {
        /// Whether the list was ordered (`<ol>`).
        ordered: bool,
        /// Each item's block content, including nested lists.
        items: Vec<Vec<Self>>,
    },
    /// Quoted block content.
    Blockquote(Vec<Self>),
    /// A preformatted code block.
    CodeBlock {
        /// A language hint from a `language-*` class, if present.
        language: Option<String>,
        /// The literal code text, with formatting preserved.
        text: String,
    },
    /// A standalone picture.
    Image {
        /// The image source, only when it is an absolute HTTP(S) URL.
        src: Option<String>,
        /// Alternative text supplied by the source.
        alt: String,
        /// The width the page declared, to reserve space before the picture loads.
        width: Option<u32>,
        /// The height the page declared.
        height: Option<u32>,
    },
    /// A data table. Tables that only lay out other blocks are unwrapped instead.
    Table {
        /// The rows, top to bottom.
        rows: Vec<TableRow>,
    },
    /// A horizontal rule.
    Rule,
}

/// One row of a [`Block::Table`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TableRow {
    /// Whether every cell is a heading (`<th>`).
    pub header: bool,
    /// Each cell's inline content.
    pub cells: Vec<Vec<Inline>>,
}

/// One inline element of a paragraph or heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inline {
    /// Inert text.
    Text(String),
    /// Emphasised content.
    Emphasis(Vec<Self>),
    /// Strongly emphasised content.
    Strong(Vec<Self>),
    /// Inline code.
    Code(String),
    /// A link whose target is only retained for absolute HTTP(S) URLs.
    Link {
        /// The visible link content.
        children: Vec<Self>,
        /// The validated HTTP(S) target.
        href: String,
    },
    /// An inline image: an icon, or a picture with no usable source. Pictures inside a
    /// paragraph become [`Block::Image`] of their own.
    Image {
        /// The image source, only when it is an absolute HTTP(S) URL.
        src: Option<String>,
        /// Alternative text supplied by the source.
        alt: String,
        /// The width the page declared.
        width: Option<u32>,
        /// The height the page declared.
        height: Option<u32>,
    },
}

impl Block {
    /// Drop this block when it renders no text, image or code.
    ///
    /// Containers are pruned recursively. A rule carries no readable content
    /// itself, but is kept when other visible blocks remain so ordinary article
    /// separators survive conversion.
    fn prune(self) -> Option<Self> {
        match self {
            Self::Paragraph(inlines) if !inline_has_content(&inlines) => None,
            Self::Paragraph(inlines) => Some(Self::Paragraph(inlines)),
            Self::Heading { children, .. } if !inline_has_content(&children) => None,
            Self::Heading { level, children } => Some(Self::Heading { level, children }),
            Self::List { ordered, items } => {
                let items: Vec<Vec<Self>> = items
                    .into_iter()
                    .map(prune_blocks)
                    .filter(|item| item.iter().any(Self::has_visible_content))
                    .collect();
                if items.is_empty() {
                    None
                } else {
                    Some(Self::List { ordered, items })
                }
            }
            Self::Blockquote(blocks) => {
                let blocks = prune_blocks(blocks);
                if blocks.iter().any(Self::has_visible_content) {
                    Some(Self::Blockquote(blocks))
                } else {
                    None
                }
            }
            Self::Table { .. } if !self.has_visible_content() => None,
            Self::CodeBlock { text, .. } if text.trim().is_empty() => None,
            Self::CodeBlock { language, text } => Some(Self::CodeBlock { language, text }),
            other => Some(other),
        }
    }

    /// Whether this block renders any readable content.
    ///
    /// Rules are structural separators, not content, so a document that only
    /// contains rules still falls back to stored plain text.
    fn has_visible_content(&self) -> bool {
        match self {
            Self::Paragraph(inlines) => inline_has_content(inlines),
            Self::Heading { children, .. } => inline_has_content(children),
            Self::List { items, .. } => items.iter().flatten().any(Self::has_visible_content),
            Self::Blockquote(blocks) => blocks.iter().any(Self::has_visible_content),
            Self::CodeBlock { text, .. } => !text.trim().is_empty(),
            Self::Image { .. } => true,
            Self::Table { rows } => rows
                .iter()
                .flat_map(|row| &row.cells)
                .any(|cell| inline_has_content(cell)),
            Self::Rule => false,
        }
    }
}

fn prune_blocks(blocks: Vec<Block>) -> Vec<Block> {
    blocks.into_iter().filter_map(Block::prune).collect()
}

fn inline_has_content(inlines: &[Inline]) -> bool {
    inlines.iter().any(|inline| match inline {
        Inline::Text(text) | Inline::Code(text) => !text.trim().is_empty(),
        Inline::Emphasis(children) | Inline::Strong(children) | Inline::Link { children, .. } => {
            inline_has_content(children)
        }
        Inline::Image { .. } => true,
    })
}

/// Elements whose content is never rendered or executed.
const SKIPPED_TAGS: &[&str] = &[
    "script", "style", "noscript", "template", "head", "title", "meta", "link", "base",
];

/// Tags that start a new block.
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
    "img",
    "figure",
    "figcaption",
    "div",
    "section",
    "article",
    "main",
    "header",
    "footer",
    "aside",
    "nav",
    "table",
    "caption",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "td",
    "th",
    "dl",
    "dt",
    "dd",
    "body",
    "html",
    "form",
    "fieldset",
    "address",
    "details",
    "summary",
    "center",
];

fn parse_document(html: &str) -> Vec<Block> {
    let document = Html::parse_document(html);
    let Ok(body) = Selector::parse("body") else {
        return Vec::new();
    };
    document
        .select(&body)
        .next()
        .map_or_default(blocks_from_children)
}

fn fallback_blocks(text: &str) -> Vec<Block> {
    text.split("\n\n")
        .map(str::trim)
        .filter(|paragraph| !paragraph.is_empty())
        .map(|paragraph| {
            Block::Paragraph(vec![Inline::Text(collapse_ws(paragraph).trim().to_owned())])
        })
        .collect()
}

/// Parse an element's children, grouping adjacent inline nodes into paragraphs.
fn blocks_from_children(parent: ElementRef<'_>) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut inline = Vec::new();

    for child in parent.children() {
        match child.value() {
            Node::Text(text) => inline.push(Inline::Text(text.to_string())),
            Node::Element(value) => {
                if is_skipped(value.name()) {
                    continue;
                }
                let Some(element) = ElementRef::wrap(child) else {
                    continue;
                };
                if is_block(value.name()) {
                    flush_paragraph(&mut inline, &mut blocks);
                    blocks.extend(block_from_element(element));
                } else {
                    inline.extend(inline_from_element(element));
                }
            }
            _ => {}
        }
    }

    flush_paragraph(&mut inline, &mut blocks);
    blocks
}

fn flush_paragraph(inline: &mut Vec<Inline>, blocks: &mut Vec<Block>) {
    if inline.is_empty() {
        return;
    }
    let content = trim_inline_edges(finish_inlines(std::mem::take(inline)));
    if !content.is_empty() {
        blocks.extend(paragraphs(content));
    }
}

/// Split inline content into paragraphs and the pictures between them.
///
/// Pages wrap pictures in links, emphasis and paragraphs; each one becomes a block of its
/// own so the reader can draw it, and the text around it keeps its styling.
fn paragraphs(inlines: Vec<Inline>) -> Vec<Block> {
    let mut blocks = Vec::new();
    for piece in split_pictures(inlines, &|run| run) {
        match piece {
            Piece::Text(run) => {
                let run = trim_inline_edges(run);
                if !run.is_empty() {
                    blocks.push(Block::Paragraph(run));
                }
            }
            Piece::Picture(block) => blocks.push(block),
        }
    }
    blocks
}

/// A run of inline content, or a picture lifted out of it.
enum Piece {
    Text(Vec<Inline>),
    Picture(Block),
}

/// Lift the pictures out of `inlines`, passing each run of what is left through `wrap`.
fn split_pictures(inlines: Vec<Inline>, wrap: &dyn Fn(Vec<Inline>) -> Vec<Inline>) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut run = Vec::new();
    for inline in inlines {
        let inner = match inline {
            Inline::Image {
                src: Some(src),
                alt,
                width,
                height,
            } if !is_icon(width, height) => vec![Piece::Picture(Block::Image {
                src: Some(src),
                alt,
                width,
                height,
            })],
            Inline::Emphasis(children) => {
                split_pictures(children, &|run| vec![Inline::Emphasis(run)])
            }
            Inline::Strong(children) => split_pictures(children, &|run| vec![Inline::Strong(run)]),
            Inline::Link { children, href } => split_pictures(children, &|run| {
                vec![Inline::Link {
                    children: run,
                    href: href.clone(),
                }]
            }),
            other => vec![Piece::Text(vec![other])],
        };
        for piece in inner {
            match piece {
                Piece::Text(text) => run.extend(text),
                Piece::Picture(_) => {
                    if !run.is_empty() {
                        pieces.push(Piece::Text(wrap(std::mem::take(&mut run))));
                    }
                    pieces.push(piece);
                }
            }
        }
    }
    if !run.is_empty() {
        pieces.push(Piece::Text(wrap(run)));
    }
    pieces
}

/// Whether the declared size is an icon's or emoji's, which belongs in its line of text.
const fn is_icon(width: Option<u32>, height: Option<u32>) -> bool {
    matches!((width, height), (Some(width), Some(height)) if width <= 32 && height <= 32)
}

fn block_from_element(element: ElementRef<'_>) -> Vec<Block> {
    let name = element.value().name();
    match name {
        "p" | "figcaption" => paragraphs(inline_nodes(element)),
        "table" => table_blocks(element),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let level = name
                .strip_prefix('h')
                .and_then(|digits| digits.parse::<u8>().ok())
                .unwrap_or(1);
            vec![Block::Heading {
                level,
                children: trim_inline_edges(inline_nodes(element)),
            }]
        }
        "ul" | "ol" => vec![Block::List {
            ordered: name == "ol",
            items: element
                .children()
                .filter_map(ElementRef::wrap)
                .filter(|child| child.value().name() == "li")
                .map(blocks_from_children)
                .collect(),
        }],
        "blockquote" => vec![Block::Blockquote(blocks_from_children(element))],
        "pre" => vec![code_block(element)],
        "hr" => vec![Block::Rule],
        "img" => vec![image_block(element)],
        "li" => blocks_from_children(element),
        name if is_skipped(name) => Vec::new(),
        _ => blocks_from_children(element),
    }
}

fn code_block(element: ElementRef<'_>) -> Block {
    let language = element
        .value()
        .classes()
        .find_map(|class| class.strip_prefix("language-").map(str::to_owned))
        .or_else(|| {
            let selector = Selector::parse("code").ok()?;
            let code = element.select(&selector).next()?;
            code.value()
                .classes()
                .find_map(|class| class.strip_prefix("language-").map(str::to_owned))
        });

    Block::CodeBlock {
        language,
        text: raw_text(element),
    }
}

fn image_block(element: ElementRef<'_>) -> Block {
    let value = element.value();
    Block::Image {
        src: http_target(value.attr("src")),
        alt: value.attr("alt").unwrap_or_default().trim().to_owned(),
        width: declared_size(value.attr("width")),
        height: declared_size(value.attr("height")),
    }
}

/// A `width` or `height` attribute in pixels; percentages and zero say nothing useful.
fn declared_size(value: Option<&str>) -> Option<u32> {
    let value = value?.trim();
    value
        .strip_suffix("px")
        .unwrap_or(value)
        .parse()
        .ok()
        .filter(|size| *size > 0)
}

/// A data table as one block, after its caption; a layout table as the blocks inside it.
fn table_blocks(element: ElementRef<'_>) -> Vec<Block> {
    let Some(rows) = data_rows(element) else {
        return blocks_from_children(element);
    };
    let mut blocks: Vec<Block> = element
        .children()
        .filter_map(ElementRef::wrap)
        .filter(|child| child.value().name() == "caption")
        .flat_map(blocks_from_children)
        .collect();
    blocks.push(Block::Table { rows });
    blocks
}

/// The table's rows, or `None` when it has a single column or a cell holds more than text.
fn data_rows(table: ElementRef<'_>) -> Option<Vec<TableRow>> {
    let mut rows = Vec::new();
    for child in table.children().filter_map(ElementRef::wrap) {
        match child.value().name() {
            "tr" => rows.push(table_row(child)?),
            "thead" | "tbody" | "tfoot" => {
                for row in child.children().filter_map(ElementRef::wrap) {
                    if row.value().name() == "tr" {
                        rows.push(table_row(row)?);
                    }
                }
            }
            _ => {}
        }
    }
    rows.retain(|row| !row.cells.is_empty());
    rows.iter().any(|row| row.cells.len() > 1).then_some(rows)
}

fn table_row(row: ElementRef<'_>) -> Option<TableRow> {
    let mut header = true;
    let mut cells = Vec::new();
    for cell in row.children().filter_map(ElementRef::wrap) {
        match cell.value().name() {
            "th" => {}
            "td" => header = false,
            _ => continue,
        }
        let mut content = Vec::new();
        for block in blocks_from_children(cell) {
            let Block::Paragraph(inlines) = block else {
                return None;
            };
            if !content.is_empty() {
                content.push(Inline::Text(" ".to_owned()));
            }
            content.extend(inlines);
        }
        cells.push(content);
    }
    Some(TableRow { header, cells })
}

/// Collect the inline content of an element's children.
fn inline_nodes(element: ElementRef<'_>) -> Vec<Inline> {
    let mut inline = Vec::new();
    for child in element.children() {
        match child.value() {
            Node::Text(text) => inline.push(Inline::Text(text.to_string())),
            Node::Element(value) => {
                if is_skipped(value.name()) {
                    continue;
                }
                if let Some(child) = ElementRef::wrap(child) {
                    inline.extend(inline_from_element(child));
                }
            }
            _ => {}
        }
    }
    finish_inlines(inline)
}

fn inline_from_element(element: ElementRef<'_>) -> Vec<Inline> {
    let name = element.value().name();
    match name {
        "em" | "i" => vec![Inline::Emphasis(inline_nodes(element))],
        "strong" | "b" => vec![Inline::Strong(inline_nodes(element))],
        "code" => vec![Inline::Code(raw_text(element))],
        "a" => {
            let children = inline_nodes(element);
            match http_target(element.value().attr("href")) {
                Some(href) => vec![Inline::Link { children, href }],
                None => children,
            }
        }
        "img" => {
            let value = element.value();
            vec![Inline::Image {
                src: http_target(value.attr("src")),
                alt: value.attr("alt").unwrap_or_default().trim().to_owned(),
                width: declared_size(value.attr("width")),
                height: declared_size(value.attr("height")),
            }]
        }
        "br" => vec![Inline::Text(" ".to_owned())],
        name if is_skipped(name) => Vec::new(),
        _ => inline_nodes(element),
    }
}

/// Recursively collapse whitespace in every text node without trimming edges.
fn finish_inlines(inline: Vec<Inline>) -> Vec<Inline> {
    inline
        .into_iter()
        .map(|item| match item {
            Inline::Text(text) => Inline::Text(collapse_ws(&text)),
            Inline::Emphasis(children) => Inline::Emphasis(finish_inlines(children)),
            Inline::Strong(children) => Inline::Strong(finish_inlines(children)),
            Inline::Link { children, href } => Inline::Link {
                children: finish_inlines(children),
                href,
            },
            Inline::Code(text) => Inline::Code(text.trim().to_owned()),
            image @ Inline::Image { .. } => image,
        })
        .collect()
}

/// Trim leading and trailing whitespace text at the edges of a block.
fn trim_inline_edges(mut inline: Vec<Inline>) -> Vec<Inline> {
    if let Some(Inline::Text(text)) = inline.first_mut() {
        *text = text.trim_start().to_owned();
    }
    if let Some(Inline::Text(text)) = inline.last_mut() {
        *text = text.trim_end().to_owned();
    }
    inline.retain(|item| !matches!(item, Inline::Text(text) if text.is_empty()));
    inline
}

/// Collapse runs of whitespace into one space, preserving single edge spaces.
fn collapse_ws(text: &str) -> String {
    let mut out = String::new();
    let mut pending = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            pending = true;
        } else {
            if pending {
                out.push(' ');
                pending = false;
            }
            out.push(ch);
        }
    }
    if pending {
        out.push(' ');
    }
    out
}

/// Collect literal text, skipping non-content elements.
fn raw_text(element: ElementRef<'_>) -> String {
    let mut out = String::new();
    collect_raw_text(element, &mut out);
    out
}

fn collect_raw_text(element: ElementRef<'_>, out: &mut String) {
    for child in element.children() {
        match child.value() {
            Node::Text(text) => out.push_str(text),
            Node::Element(value) => {
                if is_skipped(value.name()) {
                    continue;
                }
                if let Some(child) = ElementRef::wrap(child) {
                    collect_raw_text(child, out);
                }
            }
            _ => {}
        }
    }
}

fn is_block(name: &str) -> bool {
    BLOCK_TAGS.contains(&name)
}

fn is_skipped(name: &str) -> bool {
    SKIPPED_TAGS.contains(&name)
}

/// Accept only absolute HTTP(S) targets; everything else is inert text.
fn http_target(value: Option<&str>) -> Option<String> {
    let value = value?.trim();
    if value.is_empty() {
        return None;
    }
    let lower = value.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        Some(value.to_owned())
    } else {
        None
    }
}

/// The wire shape of a [`Block`]: a flat object tagged by `type`.
///
/// Serde's internal tagging cannot carry the tuple variants' sequences, so the
/// public enums serialise through these borrowed mirrors.
#[derive(Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum BlockWire<'a> {
    Paragraph {
        children: &'a [Inline],
    },
    Heading {
        level: u8,
        children: &'a [Inline],
    },
    List {
        ordered: bool,
        items: &'a [Vec<Block>],
    },
    Blockquote {
        children: &'a [Block],
    },
    CodeBlock {
        language: &'a Option<String>,
        text: &'a str,
    },
    Image {
        src: &'a Option<String>,
        alt: &'a str,
        width: Option<u32>,
        height: Option<u32>,
    },
    Table {
        rows: &'a [TableRow],
    },
    Rule,
}

/// The wire shape of an [`Inline`].
#[derive(Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum InlineWire<'a> {
    Text {
        value: &'a str,
    },
    Emphasis {
        children: &'a [Inline],
    },
    Strong {
        children: &'a [Inline],
    },
    Code {
        value: &'a str,
    },
    Link {
        children: &'a [Inline],
        href: &'a str,
    },
    Image {
        src: &'a Option<String>,
        alt: &'a str,
    },
}

impl Serialize for Block {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Paragraph(children) => BlockWire::Paragraph { children },
            Self::Heading { level, children } => BlockWire::Heading {
                level: *level,
                children,
            },
            Self::List { ordered, items } => BlockWire::List {
                ordered: *ordered,
                items,
            },
            Self::Blockquote(children) => BlockWire::Blockquote { children },
            Self::CodeBlock { language, text } => BlockWire::CodeBlock { language, text },
            Self::Image {
                src,
                alt,
                width,
                height,
            } => BlockWire::Image {
                src,
                alt,
                width: *width,
                height: *height,
            },
            Self::Table { rows } => BlockWire::Table { rows },
            Self::Rule => BlockWire::Rule,
        }
        .serialize(serializer)
    }
}

impl Serialize for Inline {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Text(value) => InlineWire::Text { value },
            Self::Emphasis(children) => InlineWire::Emphasis { children },
            Self::Strong(children) => InlineWire::Strong { children },
            Self::Code(value) => InlineWire::Code { value },
            Self::Link { children, href } => InlineWire::Link { children, href },
            Self::Image { src, alt, .. } => InlineWire::Image { src, alt },
        }
        .serialize(serializer)
    }
}
