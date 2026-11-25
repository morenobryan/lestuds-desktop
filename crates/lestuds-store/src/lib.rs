//! Persistence for lestuds: SQLite storage, migrations, full-text search and jobs.
//!
//! Everything that touches the database lives here; the CLI, the future HTTP API and the
//! extractor worker all go through this crate rather than opening connections themselves.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]
