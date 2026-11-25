//! Error types returned by the store.

use thiserror::Error;

/// Errors that can occur while opening, migrating, or querying the store.
#[derive(Debug, Error)]
pub enum StoreError {
    /// An underlying SQLite operation failed.
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// A filesystem operation failed while opening the database.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),

    /// A migration failed to apply.
    #[error("migration failed: {0}")]
    Migration(String),

    /// A section with this name already exists.
    #[error("a section with this name already exists")]
    DuplicateSection,

    /// A focus section already exists.
    #[error("a focus section already exists")]
    DuplicateFocus,

    /// A section name was empty after trimming.
    #[error("section name cannot be empty")]
    InvalidSectionName,

    /// An item with this URL already exists.
    #[error("an item with this URL already exists")]
    DuplicateUrl,

    /// The URL could not be canonicalized.
    #[error("invalid url: {0}")]
    InvalidUrl(String),

    /// The requested row does not exist.
    #[error("not found")]
    NotFound,

    /// A pagination cursor could not be decoded.
    #[error("invalid cursor")]
    InvalidCursor,
}
