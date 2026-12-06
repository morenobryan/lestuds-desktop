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

pub mod backup;
pub mod config;
mod content;
mod error;
pub mod export;
pub mod freshness;
mod items;
mod jobs;
pub mod paths;
mod sections;

pub use backup::{
    local_now, BackupInfo, BackupRun, DEFAULT_BACKUP_RETENTION, MAX_BACKUP_COLLISION_SUFFIX,
};
pub use config::{CaptureDestination, Config, ConfigError, Token};
pub use content::{
    bracket_snippet, CaptureGuard, Content, DeletedItem, ExtractionWrite, SearchHit, HIT_END,
    HIT_START,
};
pub use error::StoreError;
pub use export::{ExportOptions, ExportSummary};
pub use freshness::{
    NewSuggestion, NewVerdict, ReviewFilter, ReviewQueue, Run, RunId, RunKind, RunStatus,
    Suggestion, SuggestionId, SuggestionStatus, Verdict, VerdictAction, VerdictGrade, VerdictId,
    VerdictStatus, LOG_EXCERPT_LIMIT, SUGGESTIONS_PER_RUN, SUGGESTIONS_PER_SECTION,
    SUGGESTION_RATIONALE_LIMIT, SUGGESTION_SOURCE_LIMIT, SUGGESTION_TITLE_LIMIT, VERDICTS_PER_RUN,
    VERDICTS_PER_SECTION, VERDICT_REASON_LIMIT,
};
pub use items::{
    CaptureReceipt, Cursor, FiledItem, InsertOutcome, ItemFilter, MetadataPatch, MoveDirection,
    MoveOutcome, Page,
};
pub use jobs::{Job, JobKind, JobOutcome, DEAD_RUN_AFTER};

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use rusqlite::{Connection, OpenFlags, TransactionBehavior};

/// Number of read-only connections in the pool, dispatched round-robin.
const READER_COUNT: usize = 4;

/// URI of the shared-cache in-memory database used by [`Store::open_in_memory`].
const IN_MEMORY_URI: &str = "file:lestuds_in_memory?mode=memory&cache=shared";

/// Migrations, in the order they must be applied. Entry `i` brings the schema
/// from version `i` to version `i + 1`.
const MIGRATIONS: &[&str] = &[
    include_str!("migrations/0001_init.sql"),
    include_str!("migrations/0002_freshness.sql"),
];

/// A handle to the lestuds SQLite database.
///
/// A single writer connection serialises every mutation, while a pool of four
/// reader connections serves reads round-robin so a long write never blocks
/// readers (and vice versa, under WAL).
pub struct Store {
    writer: Mutex<Connection>,
    readers: Vec<Mutex<Connection>>,
    next_reader: AtomicUsize,
    /// Items this process restored after a delete. A restored item is no longer
    /// "just captured", so [`Store::delete_untouched_capture`] refuses it: an app
    /// delete followed by an app undo must not be undoable again from the
    /// extension. In memory on purpose, like the capture ledger it protects.
    restored: Mutex<std::collections::HashSet<lestuds_core::ItemId>>,
}

impl Store {
    /// Open (or create) the database at `path`, creating its parent directory
    /// if it does not exist yet.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Io`] if the parent directory cannot be created, or
    /// [`StoreError::Sqlite`] if a connection cannot be opened or configured.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        Self::new_with(|| open_file_connection(path))
    }

    /// Open an existing database without creating one.
    ///
    /// This is the read/write counterpart to [`Store::open`] for commands that
    /// must not turn a mistyped data directory into an empty library. A missing
    /// database, or any path that cannot be opened read/write, is an error; no
    /// parent directory, database file or sidecar is created by the open itself.
    /// Once open, normal WAL sidecars behave as for [`Store::open`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] when the file does not exist or cannot be
    /// opened read/write, or when a connection cannot be configured.
    pub fn open_existing(path: &Path) -> Result<Self, StoreError> {
        Self::new_with(|| open_existing_file_connection(path))
    }

    /// Open an in-memory database shared across all of the store's connections.
    ///
    /// No files are created: the database lives while at least one connection is
    /// open (the store holds five) and disappears when the [`Store`] is dropped.
    /// Intended for tests and tooling.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if a connection cannot be opened.
    pub fn open_in_memory() -> Result<Self, StoreError> {
        Self::new_with(open_in_memory_connection)
    }

    /// Apply any pending migrations, bringing the schema to the latest version.
    ///
    /// Each migration runs inside its own transaction together with the
    /// `PRAGMA user_version` bump that records it, so a failed migration leaves
    /// the schema and version untouched. Applying migrations twice is a no-op.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Migration`] if a migration statement fails, or
    /// [`StoreError::Sqlite`] if the transaction machinery itself fails.
    pub fn migrate(&mut self) -> Result<(), StoreError> {
        let conn = get_mut(&mut self.writer);
        let mut current = user_version(conn)?;
        for (target, sql) in (1_i64..).zip(MIGRATIONS) {
            if current < target {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                // Another process may have migrated while we waited for the write lock.
                current = user_version(&tx)?;
                if current < target {
                    tx.execute_batch(sql).map_err(|e| {
                        StoreError::Migration(format!("migration {target} failed: {e}"))
                    })?;
                    tx.pragma_update(None, "user_version", target)?;
                    current = target;
                }
                tx.commit()?;
            }
        }
        Ok(())
    }

    /// The current schema version, read from `PRAGMA user_version`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the pragma cannot be read.
    pub fn schema_version(&self) -> Result<i64, StoreError> {
        self.with_reader(user_version)
    }

    /// Run a read-only closure against a pooled reader connection.
    ///
    /// The pool hands out its connections round-robin. This is the low-level
    /// read primitive that later, typed store methods build on; it is public so
    /// integration tests can exercise the pool and inspect connection settings.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the closure fails.
    pub fn with_reader<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, rusqlite::Error>,
    ) -> Result<T, StoreError> {
        let conn = lock_reader(self);
        f(&conn).map_err(StoreError::from)
    }

    /// Run `f` on one pooled reader inside a single `BEGIN DEFERRED` transaction.
    ///
    /// The transaction pins one SQLite snapshot for every query in `f`, so a
    /// multi-query read such as an export observes a consistent database even
    /// while other connections commit. No other pooled reader is used for the
    /// closure, and the transaction is always rolled back because `f` is
    /// read-only. Holding one reader briefly is the intended cost.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the transaction cannot start or roll
    /// back, or the error returned by `f`.
    // The reader guard must outlive `tx` (the transaction borrows the
    // connection), and holding one reader for the whole snapshot is the point.
    #[allow(clippy::significant_drop_tightening)]
    pub fn with_snapshot<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let conn = lock_reader(self);
        let tx = conn.unchecked_transaction()?;
        let value = f(&tx)?;
        tx.rollback()?;
        Ok(value)
    }

    /// Run a store-level read on one pooled reader.
    fn with_reader_store<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let conn = lock_reader(self);
        f(&conn)
    }

    fn new_with<F>(open: F) -> Result<Self, StoreError>
    where
        F: Fn() -> Result<Connection, StoreError>,
    {
        let writer = open()?;
        let readers = (0..READER_COUNT)
            .map(|_| open())
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            writer: Mutex::new(writer),
            readers: readers.into_iter().map(Mutex::new).collect(),
            next_reader: AtomicUsize::new(0),
            restored: Mutex::new(std::collections::HashSet::new()),
        })
    }
}

fn open_file_connection(path: &Path) -> Result<Connection, StoreError> {
    let conn = Connection::open(path)?;
    configure(&conn)?;
    Ok(conn)
}

/// `SQLITE_OPEN_CREATE` is deliberately absent: a missing file is an error.
fn open_existing_file_connection(path: &Path) -> Result<Connection, StoreError> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    configure(&conn)?;
    Ok(conn)
}

fn open_in_memory_connection() -> Result<Connection, StoreError> {
    let conn = Connection::open_with_flags(
        IN_MEMORY_URI,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_URI,
    )?;
    configure(&conn)?;
    Ok(conn)
}

fn configure(conn: &Connection) -> Result<(), StoreError> {
    // `journal_mode` reports its new value, so drive it with a query; the other
    // two are plain setters with no result row.
    let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    conn.pragma_update(None, "busy_timeout", 5000_i64)?;
    conn.pragma_update(None, "foreign_keys", true)?;
    Ok(())
}

fn user_version(conn: &Connection) -> Result<i64, rusqlite::Error> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
}

fn lock_reader(store: &Store) -> MutexGuard<'_, Connection> {
    let idx = store.next_reader.fetch_add(1, Ordering::Relaxed) % store.readers.len();
    // `idx` is a modulo of the length, so `get` never returns `None`; the writer
    // fallback keeps this total without indexing, unwrap, expect or panic.
    let conn = store.readers.get(idx).unwrap_or(&store.writer);
    lock(conn)
}

fn lock(mutex: &Mutex<Connection>) -> MutexGuard<'_, Connection> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn get_mut(mutex: &mut Mutex<Connection>) -> &mut Connection {
    mutex
        .get_mut()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
