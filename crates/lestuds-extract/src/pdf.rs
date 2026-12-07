//! PDF text extraction.
//!
//! PDFs carry no readable markup, so the stored reading is a `<pre>` block around the
//! whitespace-normalized text. That text is what the search index sees; the HTML is kept so
//! the reader can still render the document.

use lestuds_core::reading_minutes;

use crate::{ExtractError, Extracted};

/// Extract plain text from PDF bytes using `pdf-extract`.
///
/// # Errors
///
/// Returns [`ExtractError::NoContent`] when the bytes are not a readable PDF or when it
/// contains no text at all.
#[allow(clippy::module_name_repetitions)]
pub fn extract_pdf(body: &[u8]) -> Result<Extracted, ExtractError> {
    let raw = pdf_extract::extract_text_from_mem(body).map_err(|_| ExtractError::NoContent)?;
    let text = normalize_whitespace(&raw);
    if text.is_empty() {
        return Err(ExtractError::NoContent);
    }

    let word_count = u32::try_from(text.split_whitespace().count()).unwrap_or(u32::MAX);
    Ok(Extracted {
        // The plain-text extractor does not surface document metadata; leave the title empty.
        title: String::new(),
        byline: None,
        description: None,
        site: None,
        html: format!("<pre>{}</pre>", escape_html(&text)),
        text,
        word_count,
        est_minutes: reading_minutes(word_count),
    })
}

/// Collapse every run of whitespace into a single space and trim.
fn normalize_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Escape the five characters that could turn text into markup inside `<pre>`.
fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}
