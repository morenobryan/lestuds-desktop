//! Fetching and conversion for lestuds: turn a saved URL or PDF into storable text.
//!
//! The crate owns the network and parsing edge: fetch limits, HTML readability, PDF text
//! extraction and the retrying worker that writes results back through the store.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

mod fetch;
mod html;
mod images;
mod pdf;
mod readable;
mod worker;

pub use fetch::{FetchError, Fetched, Fetcher, HttpFetcher, Limits};
pub use html::{extract_html, ExtractError, Extracted};
pub use pdf::extract_pdf;
pub use worker::{run_worker, WorkerError, WorkerReport, MAX_ATTEMPTS};

/// Extract a reading from fetched bytes according to their media type.
///
/// Only `text/html` and `application/pdf` are supported; parameters such as `charset` are
/// ignored. Every other media type yields [`ExtractError::NoContent`].
///
/// # Errors
///
/// Propagates extraction errors from the selected extractor, or returns
/// [`ExtractError::NoContent`] for unsupported media types.
pub fn extract(body: &[u8], content_type: &str, base_url: &str) -> Result<Extracted, ExtractError> {
    let media_type = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match media_type.as_str() {
        "text/html" => extract_html(body, base_url),
        "application/pdf" => extract_pdf(body),
        _ => Err(ExtractError::NoContent),
    }
}
