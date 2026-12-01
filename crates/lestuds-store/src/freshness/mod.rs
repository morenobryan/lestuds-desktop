//! Freshness runs, suggestions and audit verdicts.
//!
//! A *run* records one execution of a configured refresh or audit command for a
//! section. A refresh run proposes [`Suggestion`]s for human triage; an audit
//! run proposes [`Verdict`]s about existing items. Both are capped so a
//! misbehaving command cannot flood the review queue, and suggestions are
//! deduplicated against stored items and other pending proposals.

pub mod run;
pub mod suggestion;
pub mod verdict;

pub use run::{Run, RunKind, RunStatus};
pub use suggestion::{NewSuggestion, Suggestion, SuggestionStatus};
pub use verdict::{NewVerdict, Verdict, VerdictAction, VerdictGrade, VerdictStatus};

use std::fmt;
use std::str::FromStr;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::StoreError;
use lestuds_core::SectionId;

/// The maximum number of suggestion rows (including duplicates) one run may
/// record.
pub const SUGGESTIONS_PER_RUN: u32 = 10;

/// The maximum number of *pending* suggestions one section may accumulate across
/// runs.
///
/// Ad-hoc submission is trusted local tooling, but a client that never opens its
/// own run must still not be able to flood the review queue. Duplicates add no
/// review load and are excluded from this bound.
pub const SUGGESTIONS_PER_SECTION: u32 = 30;

/// The maximum number of verdicts one audit run may record.
pub const VERDICTS_PER_RUN: u32 = 50;

/// The maximum number of *pending* verdicts one section may accumulate across
/// audit runs.
///
/// Ad-hoc audits are trusted local tooling, but a command that repeatedly
/// proposes findings must not be able to flood the review queue. A pending
/// verdict is identified by its item and proposed action, so the same finding
/// cannot be queued twice; different actions for one item remain separate.
pub const VERDICTS_PER_SECTION: u32 = 50;

/// The maximum number of bytes of command output retained for a run.
pub const LOG_EXCERPT_LIMIT: usize = 8 * 1024;

/// The maximum length in bytes of a suggested title.
pub const SUGGESTION_TITLE_LIMIT: usize = 512;

/// The maximum length in bytes of a suggestion rationale.
pub const SUGGESTION_RATIONALE_LIMIT: usize = 4096;

/// The maximum length in bytes of a suggestion's optional source label.
pub const SUGGESTION_SOURCE_LIMIT: usize = 256;

/// The maximum length in bytes of a verdict reason.
pub const VERDICT_REASON_LIMIT: usize = 4096;

macro_rules! id_type {
    ($name:ident) => {
        /// A strongly-typed freshness identifier.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub struct $name(Uuid);

        impl $name {
            /// Generate a fresh random identifier.
            #[must_use]
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Uuid::from_str(s).map(Self)
            }
        }

        impl From<Uuid> for $name {
            fn from(id: Uuid) -> Self {
                Self(id)
            }
        }

        impl From<$name> for Uuid {
            fn from(id: $name) -> Self {
                id.0
            }
        }
    };
}

id_type!(RunId);
id_type!(SuggestionId);
id_type!(VerdictId);

/// One unified review queue page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewQueue {
    /// Pending (or all) suggestions, oldest first.
    pub suggestions: Vec<Suggestion>,
    /// Pending (or all) verdicts, oldest first.
    pub verdicts: Vec<Verdict>,
}

/// Which rows [`crate::Store::review_queue`] includes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewFilter {
    /// Only rows still awaiting a decision.
    Pending,
    /// Every row, including accepted, rejected, duplicate and dismissed ones.
    All,
}

impl crate::Store {
    /// Return the unified review queue, oldest pending row first.
    ///
    /// [`ReviewFilter::Pending`] includes only rows still awaiting a decision;
    /// [`ReviewFilter::All`] includes every stored row. Verdicts whose item has
    /// since been deleted are omitted here; [`crate::Store::list_verdicts`]
    /// retains them as history.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the queries fail.
    pub fn review_queue(&self, filter: ReviewFilter) -> Result<ReviewQueue, StoreError> {
        let pending = matches!(filter, ReviewFilter::Pending);
        self.with_reader(|conn| {
            let suggestion_sql = if pending {
                "SELECT id, run_id, section_id, url, url_key, title, medium, est_minutes, \
                 rationale, source, status, existing_item_id, created_at FROM suggestions \
                 WHERE status = 'pending' ORDER BY created_at, id"
            } else {
                "SELECT id, run_id, section_id, url, url_key, title, medium, est_minutes, \
                 rationale, source, status, existing_item_id, created_at FROM suggestions \
                 ORDER BY created_at, id"
            };
            let suggestions = {
                let mut stmt = conn.prepare(suggestion_sql)?;
                let rows = stmt.query_map([], crate::freshness::suggestion::suggestion_from_row)?;
                rows.collect::<Result<Vec<_>, _>>()?
            };

            let verdict_sql = if pending {
                "SELECT id, run_id, item_id, grade, reason, replacement_url, proposed_action, \
                 status, created_at FROM verdicts \
                 WHERE status = 'pending' \
                   AND EXISTS (SELECT 1 FROM items WHERE items.id = verdicts.item_id) \
                 ORDER BY created_at, id"
            } else {
                "SELECT id, run_id, item_id, grade, reason, replacement_url, proposed_action, \
                 status, created_at FROM verdicts \
                 WHERE EXISTS (SELECT 1 FROM items WHERE items.id = verdicts.item_id) \
                 ORDER BY created_at, id"
            };
            let verdicts = {
                let mut stmt = conn.prepare(verdict_sql)?;
                let rows = stmt.query_map([], crate::freshness::verdict::verdict_from_row)?;
                rows.collect::<Result<Vec<_>, _>>()?
            };

            Ok(ReviewQueue {
                suggestions,
                verdicts,
            })
        })
    }
}

/// Whether a section exists and has not been archived.
pub(crate) fn section_available(conn: &Connection, section: SectionId) -> Result<bool, StoreError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sections WHERE id = ?1 AND archived_at IS NULL)",
        [section.to_string()],
        |row| row.get(0),
    )
    .map_err(StoreError::from)
}

/// Translate a SQLite constraint failure into a stable domain error, leaving
/// every other database failure untouched.
pub(crate) fn constraint_error(
    error: rusqlite::Error,
    on_constraint: impl FnOnce() -> StoreError,
) -> StoreError {
    match &error {
        rusqlite::Error::SqliteFailure(code, _)
            if code.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            on_constraint()
        }
        _ => StoreError::Sqlite(error),
    }
}

/// Convert a UUID decode failure into a row-conversion error.
pub(crate) fn id_error(e: impl std::error::Error + Send + Sync + 'static) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
}

/// Convert an unknown enum string into a row-conversion error.
pub(crate) fn unknown_enum(column: &str, value: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        rusqlite::types::Type::Text,
        format!("unknown {column} {value:?}").into(),
    )
}
