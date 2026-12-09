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
mod retag;
mod sections;
pub mod sync;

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
    MoveOutcome, NewCapture, Page,
};
pub use jobs::{Job, JobKind, JobOutcome, DEAD_RUN_AFTER};
pub use sections::ArchivedSection;

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};

use rusqlite::{Connection, OpenFlags, TransactionBehavior};

/// Number of read-only connections in the pool, dispatched round-robin.
const READER_COUNT: usize = 2;

/// Page cache per connection, in KiB (a negative `cache_size` is a size, not a page count).
const CACHE_KIB: i64 = 128;

/// URI of the shared-cache in-memory database used by [`Store::open_in_memory`].
const IN_MEMORY_URI: &str = "file:lestuds_in_memory?mode=memory&cache=shared";

/// One schema migration.
struct Migration {
    sql: &'static str,
    /// A rebuild migration drops and recreates tables that other tables reference. It runs
    /// with `PRAGMA foreign_keys = OFF` (which cannot change inside a transaction) and must
    /// pass `PRAGMA foreign_key_check` before it commits; see [`apply_rebuild`].
    rebuild: bool,
}

/// Migrations, in the order they must be applied. Entry `i` brings the schema
/// from version `i` to version `i + 1`.
const MIGRATIONS: &[Migration] = &[
    Migration {
        sql: include_str!("migrations/0001_init.sql"),
        rebuild: false,
    },
    Migration {
        sql: include_str!("migrations/0002_freshness.sql"),
        rebuild: false,
    },
    Migration {
        sql: include_str!("migrations/0003_undo_markers.sql"),
        rebuild: false,
    },
    Migration {
        sql: include_str!("migrations/0004_lane_colour.sql"),
        rebuild: false,
    },
    Migration {
        sql: include_str!("migrations/0005_course_kind.sql"),
        rebuild: true,
    },
    Migration {
        sql: include_str!("migrations/0006_podcast_kind.sql"),
        rebuild: true,
    },
    Migration {
        sql: include_str!("migrations/0007_items_state_index.sql"),
        rebuild: false,
    },
    Migration {
        sql: include_str!("migrations/0008_fts_rowid.sql"),
        rebuild: false,
    },
    Migration {
        sql: include_str!("migrations/0009_sync.sql"),
        rebuild: false,
    },
];

/// A handle to the lestuds SQLite database.
///
/// A single writer connection serialises every mutation, while a pool of two
/// reader connections serves reads round-robin so a long write never blocks
/// readers (and vice versa, under WAL).
pub struct Store {
    writer: Mutex<Connection>,
    readers: Vec<Mutex<Connection>>,
    next_reader: AtomicUsize,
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
        apply_migrations(get_mut(&mut self.writer), MIGRATIONS)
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
    // Under WAL, NORMAL never corrupts the database; only the last commits can be lost on
    // power failure. Temp b-trees and indices stay in memory.
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    // The default is 2 MB of page cache per connection; with a writer and the readers that
    // is the largest part of the core's idle footprint. The OS file cache keeps the pages
    // warm, so 128 KB per connection costs no measurable latency (see the performance plan).
    conn.pragma_update(None, "cache_size", -CACHE_KIB)?;
    Ok(())
}

/// Apply every migration in `migrations` that the database has not seen yet.
fn apply_migrations(conn: &mut Connection, migrations: &[Migration]) -> Result<(), StoreError> {
    let mut current = user_version(conn)?;
    for (target, migration) in (1_i64..).zip(migrations) {
        if current < target {
            current = if migration.rebuild {
                apply_rebuild(conn, target, migration.sql)?
            } else {
                apply_in_transaction(conn, target, migration.sql)?
            };
        }
    }
    Ok(())
}

/// Run one ordinary migration and its version bump in a single transaction. Returns the
/// schema version afterwards.
fn apply_in_transaction(conn: &mut Connection, target: i64, sql: &str) -> Result<i64, StoreError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Another process may have migrated while we waited for the write lock.
    let mut current = user_version(&tx)?;
    if current < target {
        tx.execute_batch(sql)
            .map_err(|e| StoreError::Migration(format!("migration {target} failed: {e}")))?;
        tx.pragma_update(None, "user_version", target)?;
        current = target;
    }
    tx.commit()?;
    Ok(current)
}

/// Run a rebuild migration following SQLite's 12-step procedure
/// (<https://sqlite.org/lang_altertable.html>).
///
/// `PRAGMA foreign_keys` is a no-op inside a transaction, so it is switched OFF first; with
/// it ON, dropping a parent table would cascade-delete or null child rows. Inside the
/// transaction, `PRAGMA foreign_key_check` must return no rows before the commit, otherwise
/// the migration fails and rolls back. Foreign keys are switched back ON on every path,
/// including errors.
fn apply_rebuild(conn: &mut Connection, target: i64, sql: &str) -> Result<i64, StoreError> {
    conn.pragma_update(None, "foreign_keys", false)?;
    let outcome = run_rebuild(conn, target, sql);
    // `run_rebuild` has dropped its transaction (rolling back on error) by now.
    let restored = conn
        .pragma_update(None, "foreign_keys", true)
        .map_err(StoreError::from);
    let current = outcome?;
    restored?;
    Ok(current)
}

fn run_rebuild(conn: &mut Connection, target: i64, sql: &str) -> Result<i64, StoreError> {
    let enforced: i64 = conn.query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
    if enforced != 0 {
        return Err(StoreError::Migration(format!(
            "migration {target} needs foreign keys off and could not disable them"
        )));
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut current = user_version(&tx)?;
    if current < target {
        tx.execute_batch(sql)
            .map_err(|e| StoreError::Migration(format!("migration {target} failed: {e}")))?;
        let violations = tx.prepare("PRAGMA foreign_key_check")?.exists([])?;
        if violations {
            return Err(StoreError::Migration(format!(
                "migration {target} failed: foreign_key_check reported violations"
            )));
        }
        tx.pragma_update(None, "user_version", target)?;
        current = target;
    }
    tx.commit()?;
    Ok(current)
}

fn user_version(conn: &Connection) -> Result<i64, rusqlite::Error> {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
}

fn lock_reader(store: &Store) -> MutexGuard<'_, Connection> {
    let count = store.readers.len();
    let start = store.next_reader.fetch_add(1, Ordering::Relaxed) % count;
    // Prefer an idle reader, scanning from the round-robin index; block on the start
    // index only when every reader is busy. `get` never returns `None` for a modulo of
    // the length; the writer fallback keeps this total without indexing, unwrap, expect
    // or panic.
    for offset in 0..count {
        let idx = (start + offset) % count;
        if let Some(conn) = store.readers.get(idx) {
            match conn.try_lock() {
                Ok(guard) => return guard,
                Err(TryLockError::Poisoned(poisoned)) => return poisoned.into_inner(),
                Err(TryLockError::WouldBlock) => {}
            }
        }
    }
    lock(store.readers.get(start).unwrap_or(&store.writer))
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

#[cfg(test)]
mod migration_tests;
