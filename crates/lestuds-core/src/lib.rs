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

pub mod clock;
pub mod error;
pub mod id;
pub mod item;
pub mod priority;
pub mod ranking;
pub mod section;
pub mod state;
pub mod text;
pub mod url;

/// The version of the crate, as recorded in its manifest.
#[must_use]
pub const fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

// Re-export the public API for convenience.
pub use clock::{Clock, IdGen, SystemClock, UuidGen};
pub use error::ItemError;
pub use id::{ItemId, JobId, SectionId};
pub use item::{ExtractionStatus, Item, ItemState, Medium, NewItem};
pub use priority::{priority_between, rebalance, PriorityError, TAIL_STEP};
pub use ranking::{
    compose, is_eligible, medium_fits_place, Bench, BenchEntry, Moment, Place, PlacePolicy,
    RankReason,
};
pub use section::{Section, SectionKind};
pub use state::{apply, next_state, ItemEvent, TransitionError};
pub use text::{parse_duration_minutes, reading_minutes, MAX_ESTIMATE_MINUTES};
pub use url::{canonicalize, guess_medium, title_key, titles_similar, CanonicalUrl, UrlError};
