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

mod html;

pub use html::{extract_html, ExtractError, Extracted};
