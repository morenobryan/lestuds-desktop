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

    /// A backup directory or destination path is invalid.
    #[error("invalid backup path: {0}")]
    InvalidBackupPath(String),

    /// A backup copy did not match the store it was taken from.
    #[error("backup verification failed: {0}")]
    BackupVerification(String),

    /// The backup destination filesystem cannot create the hard link used for
    /// atomic, non-overwriting publication.
    ///
    /// Carries the underlying `ENOTSUP`/`EOPNOTSUPP` I/O error so the message
    /// names what the filesystem actually reported.
    #[error(
        "filesystem does not support hard links ({0}); choose a local APFS/ext4 data directory"
    )]
    HardLinksUnsupported(std::io::Error),

    /// An export destination already exists and is never overwritten.
    #[error("export destination already exists: {0}")]
    ExportExists(String),

    /// A Markdown export target exists and is not an empty directory.
    #[error("export directory is not empty: {0}")]
    ExportDirectoryNotEmpty(String),

    /// An export destination or its parent exists but is not a directory.
    #[error("export path is not a directory: {0}")]
    ExportNotDirectory(String),

    /// An export could not be prepared or serialised.
    #[error("export failed: {0}")]
    Export(String),

    /// A section with this name already exists.
    #[error("a section with this name already exists")]
    DuplicateSection,

    /// A focus section already exists.
    #[error("a focus section already exists")]
    DuplicateFocus,

    /// A lane colour index was outside `0..=7`.
    #[error("lane colour must be between 0 and 7")]
    InvalidColour,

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

    /// An undo no longer applies because the item changed since the action.
    #[error("the item changed since that action, so it cannot be undone")]
    UndoUnavailable,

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

    /// A book page or total was out of range.
    #[error("total pages must be positive and the page must not exceed it")]
    InvalidPages,

    /// Page progress cannot be written in the item's current state.
    #[error("cannot set pages for an item in the {0:?} state")]
    PagesNotAllowed(ItemState),

    /// A manual position hint was empty, oversized, or contained control text.
    #[error("invalid position hint")]
    InvalidPositionHint,

    /// A position hint cannot be written in the item's current state.
    #[error("cannot set a position hint for an item in the {0:?} state")]
    PositionHintNotAllowed(ItemState),

    /// Project notes cannot be written in the item's current state.
    #[error("cannot set notes for an item in the {0:?} state")]
    NotesNotAllowed(ItemState),

    /// The item cannot be reordered in its current state.
    #[error("cannot reorder an item in the {0:?} state")]
    ReorderNotAllowed(ItemState),

    /// The item cannot be moved to another lane in its current state.
    #[error("cannot move an item in the {0:?} state to another lane")]
    RefileNotAllowed(ItemState),

    /// The kind needs a URL and the item has none.
    #[error("an item without a URL cannot be an article, paper or video")]
    MediumNeedsUrl,

    /// A batch triage was called without any items.
    #[error("no items were supplied for batch triage")]
    EmptyBatch,

    /// A stored row violates an invariant the store relies on.
    #[error("store invariant violated: {0}")]
    Invariant(&'static str),

    /// A metadata priority was not a finite number.
    #[error("priority must be finite")]
    InvalidPriority,

    /// The lane still has no allocatable priority after renumbering.
    #[error("could not allocate a queued priority")]
    PriorityExhausted,

    /// A pagination cursor could not be decoded.
    #[error("invalid cursor")]
    InvalidCursor,

    /// The target section does not exist or is archived.
    #[error("invalid section")]
    InvalidSection,

    /// A run cannot finish with `running` as its terminal status.
    #[error("invalid terminal run status: {0:?}")]
    InvalidRunStatus(crate::freshness::RunStatus),

    /// A suggestion batch would exceed the per-run or per-section cap.
    #[error("a suggestion cap of {0} has been reached")]
    SuggestionCap(u32),

    /// A verdict batch would exceed the per-run or per-section cap.
    #[error("an audit cap of {0} has been reached")]
    AuditCap(u32),

    /// The run kind does not accept this kind of proposal.
    #[error("wrong run kind for this operation")]
    WrongRunKind,

    /// The run has already finished or failed.
    #[error("run is not running")]
    RunNotRunning,

    /// Another run of the same kind is already running for the section.
    #[error("a run of this kind is already running for the section")]
    RunAlreadyRunning,

    /// A suggestion payload failed validation.
    #[error("invalid suggestion: {0}")]
    InvalidSuggestion(String),

    /// A verdict payload failed validation.
    #[error("invalid verdict: {0}")]
    InvalidVerdict(String),

    /// The suggestion is not pending and cannot change status again.
    #[error("suggestion is not pending")]
    SuggestionNotPending,

    /// The verdict is not pending and cannot change status again.
    #[error("verdict is not pending")]
    VerdictNotPending,

    /// An audit verdict names an item outside the run's section.
    #[error("verdict item does not belong to the run's section")]
    VerdictSectionMismatch,

    /// Deleting an item requires an explicit confirmation.
    #[error("deleting an item requires explicit confirmation")]
    DeleteConfirmationRequired,
}
