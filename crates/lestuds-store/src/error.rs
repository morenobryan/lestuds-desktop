//! Error types returned by the store.

use lestuds_core::ItemState;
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

    /// The item no longer has the URL that produced an extraction result.
    #[error("the extraction source URL has changed")]
    ExtractionSourceChanged,

    /// The extraction job no longer exists.
    #[error("the extraction job was cancelled")]
    ExtractionJobCancelled,

    /// An item lookup did not contain a UUID or UUID prefix.
    #[error("invalid item id")]
    InvalidItemId,

    /// More than one stored item matches the supplied prefix.
    #[error("ambiguous item id prefix; supply more characters")]
    AmbiguousItemId,

    /// The item state transition is not allowed.
    #[error("item transition: {0}")]
    Transition(#[from] lestuds_core::TransitionError),

    /// The item cannot be snoozed in its current state.
    #[error("cannot snooze an item in the {0:?} state")]
    SnoozeNotAllowed(ItemState),

    /// The item cannot be opened for reading in its current state.
    #[error("cannot open an item in the {0:?} state")]
    OpenNotAllowed(ItemState),

    /// Reading progress cannot be written in the item's current state.
    #[error("cannot save progress for an item in the {0:?} state")]
    ProgressNotAllowed(ItemState),

    /// Reading progress was not a finite number.
    #[error("reading progress must be finite")]
    InvalidProgress,

    /// A metadata priority was not a finite number.
    #[error("priority must be finite")]
    InvalidPriority,

    /// The lane still has no allocatable priority after renumbering.
    #[error("could not allocate a queued priority")]
    PriorityExhausted,

    /// A pagination cursor could not be decoded.
    #[error("invalid cursor")]
    InvalidCursor,
}
