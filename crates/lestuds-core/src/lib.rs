//! Pure domain logic for lestuds: entities, state transitions, ranking and text rules.
//!
//! This crate performs no IO and holds no global state. Every rule that decides what to
//! capture, when it is eligible and how it ranks lives here, so the store, the extractor
//! and the CLI share a single implementation.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

/// The version of the crate, as recorded in its manifest.
#[must_use]
pub const fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
