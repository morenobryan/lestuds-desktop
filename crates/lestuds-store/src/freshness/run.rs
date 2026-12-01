//! Runs: one execution of a configured refresh or audit command.

use std::str::FromStr;

use lestuds_core::SectionId;
use rusqlite::{params, OptionalExtension, Row, TransactionBehavior};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::error::StoreError;
use crate::freshness::{section_available, unknown_enum, RunId, LOG_EXCERPT_LIMIT};
use crate::items::{ts_from_text, ts_to_text};
use crate::{lock, Store};

/// What a run asks a command to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    /// Find new material for a section.
    Refresh,
    /// Check the freshness of material already in a section.
    Audit,
}

/// The lifecycle state of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// The command is still executing.
    Running,
    /// The command completed successfully.
    Finished,
    /// The command failed, timed out or was interrupted.
    Failed,
}

/// One recorded execution of a section command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// Unique identifier.
    pub id: RunId,
    /// Refresh or audit.
    pub kind: RunKind,
    /// The section the command was configured for.
    pub section_id: SectionId,
    /// Current lifecycle status.
    pub status: RunStatus,
    /// When the run started.
    pub started_at: OffsetDateTime,
    /// When the run reached its terminal status.
    pub finished_at: Option<OffsetDateTime>,
    /// A bounded tail of the command's output.
    pub log_excerpt: Option<String>,
    /// How many proposals the command reported.
    pub proposal_count: u32,
}

impl Store {
    /// Create a running run for `section_id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidSection`] if the section does not exist or
    /// has been archived, or [`StoreError::Sqlite`] if the insert fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn create_run(
        &self,
        kind: RunKind,
        section_id: SectionId,
        now: OffsetDateTime,
    ) -> Result<Run, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !section_available(&tx, section_id)? {
            return Err(StoreError::InvalidSection);
        }

        let run = Run {
            id: RunId::new(),
            kind,
            section_id,
            status: RunStatus::Running,
            started_at: now,
            finished_at: None,
            log_excerpt: None,
            proposal_count: 0,
        };
        tx.execute(
            "INSERT INTO runs (id, kind, section_id, status, started_at, finished_at, \
             log_excerpt, proposal_count) VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, 0)",
            params![
                run.id.to_string(),
                kind_str(kind),
                section_id.to_string(),
                status_str(RunStatus::Running),
                ts_to_text(now),
            ],
        )?;
        tx.commit()?;
        Ok(run)
    }

    /// Create a running run unless the same section already has a running run
    /// of the same kind.
    ///
    /// The running check and the insert share one immediate transaction, so two
    /// concurrent triggers cannot both start a command for the section.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidSection`] if the section does not exist or
    /// has been archived, [`StoreError::RunAlreadyRunning`] when this
    /// section/kind pair is already running, or [`StoreError::Sqlite`] if the
    /// insert fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn create_run_unless_running(
        &self,
        kind: RunKind,
        section_id: SectionId,
        now: OffsetDateTime,
    ) -> Result<Run, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !section_available(&tx, section_id)? {
            return Err(StoreError::InvalidSection);
        }
        let running: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs \
             WHERE section_id = ?1 AND kind = ?2 AND status = 'running')",
            params![section_id.to_string(), kind_str(kind)],
            |row| row.get(0),
        )?;
        if running {
            return Err(StoreError::RunAlreadyRunning);
        }

        let run = Run {
            id: RunId::new(),
            kind,
            section_id,
            status: RunStatus::Running,
            started_at: now,
            finished_at: None,
            log_excerpt: None,
            proposal_count: 0,
        };
        tx.execute(
            "INSERT INTO runs (id, kind, section_id, status, started_at, finished_at, \
             log_excerpt, proposal_count) VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, 0)",
            params![
                run.id.to_string(),
                kind_str(kind),
                section_id.to_string(),
                status_str(RunStatus::Running),
                ts_to_text(now),
            ],
        )?;
        tx.commit()?;
        Ok(run)
    }

    /// Finish a running run with a terminal status, log tail and proposal count.
    ///
    /// The log excerpt is truncated to [`LOG_EXCERPT_LIMIT`] bytes on a character
    /// boundary.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidRunStatus`] when `status` is
    /// [`RunStatus::Running`], [`StoreError::NotFound`] if the run is missing,
    /// [`StoreError::RunNotRunning`] if it already reached a terminal status, or
    /// [`StoreError::Sqlite`] if the update fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn finish_run(
        &self,
        id: RunId,
        status: RunStatus,
        log_excerpt: Option<&str>,
        proposal_count: u32,
        now: OffsetDateTime,
    ) -> Result<Run, StoreError> {
        if status == RunStatus::Running {
            return Err(StoreError::InvalidRunStatus(status));
        }

        let log_excerpt = log_excerpt.map(bounded_log);
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE runs SET status = ?2, finished_at = ?3, log_excerpt = ?4, proposal_count = ?5 \
             WHERE id = ?1 AND status = 'running'",
            params![
                id.to_string(),
                status_str(status),
                ts_to_text(now),
                log_excerpt,
                proposal_count,
            ],
        )?;
        if changed == 0 {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM runs WHERE id = ?1)",
                [id.to_string()],
                |row| row.get(0),
            )?;
            return Err(if exists {
                StoreError::RunNotRunning
            } else {
                StoreError::NotFound
            });
        }

        let run = run_on(&tx, id)?.ok_or(StoreError::NotFound)?;
        tx.commit()?;
        Ok(run)
    }

    /// Finish a running run and record how many proposals it produced.
    ///
    /// The proposal count is read and written in the same immediate transaction
    /// as the terminal status, so a command cannot post a proposal between the
    /// count and the finish. This is the command-completion path; the API's
    /// explicit `finish_run` remains for callers that report their own count.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidRunStatus`] when `status` is
    /// [`RunStatus::Running`], [`StoreError::NotFound`] if the run is missing,
    /// [`StoreError::RunNotRunning`] if it already reached a terminal status, or
    /// [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn finish_run_recording_proposals(
        &self,
        id: RunId,
        status: RunStatus,
        log_excerpt: Option<&str>,
        now: OffsetDateTime,
    ) -> Result<Run, StoreError> {
        if status == RunStatus::Running {
            return Err(StoreError::InvalidRunStatus(status));
        }

        let log_excerpt = log_excerpt.map(bounded_log);
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let proposals: i64 = tx.query_row(
            "SELECT (SELECT count(*) FROM suggestions WHERE run_id = ?1) \
                    + (SELECT count(*) FROM verdicts WHERE run_id = ?1)",
            [id.to_string()],
            |row| row.get(0),
        )?;
        let proposal_count = u32::try_from(proposals).unwrap_or(u32::MAX);
        let changed = tx.execute(
            "UPDATE runs SET status = ?2, finished_at = ?3, log_excerpt = ?4, proposal_count = ?5 \
             WHERE id = ?1 AND status = 'running'",
            params![
                id.to_string(),
                status_str(status),
                ts_to_text(now),
                log_excerpt,
                proposal_count,
            ],
        )?;
        if changed == 0 {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM runs WHERE id = ?1)",
                [id.to_string()],
                |row| row.get(0),
            )?;
            return Err(if exists {
                StoreError::RunNotRunning
            } else {
                StoreError::NotFound
            });
        }

        let run = run_on(&tx, id)?.ok_or(StoreError::NotFound)?;
        tx.commit()?;
        Ok(run)
    }

    /// Mark stale running runs as failed after a restart.
    ///
    /// The database assumes one active host. A run older than `stale_after`
    /// cannot still be owned by a live command, so it is interrupted; a fresher
    /// running run is left alone in case another process is executing it. The
    /// row records the failure time, the `interrupted` log tail and the
    /// proposals already posted in the same transaction. Returns the number of
    /// reconciled runs.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn fail_interrupted_runs(
        &self,
        now: OffsetDateTime,
        stale_after: time::Duration,
    ) -> Result<usize, StoreError> {
        let Some(cutoff) = now.checked_sub(stale_after) else {
            // An overflowing duration cannot identify any stale run; fail closed
            // rather than using `now`, which would reconcile everything.
            return Ok(0);
        };
        self.fail_running_runs(now, Some(cutoff))
    }

    /// Mark every running run as failed for the canonical host at startup.
    ///
    /// The canonical host owns command execution on this database. A crash and
    /// fast relaunch leaves orphaned `running` rows younger than the age
    /// threshold, so the canonical host reconciles all of them. Secondary hosts
    /// (a different or ephemeral `serve --port`) use age-based reconciliation
    /// and leave a fresh run that the canonical host may still own.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the transaction fails.
    pub fn fail_all_running_runs(&self, now: OffsetDateTime) -> Result<usize, StoreError> {
        self.fail_running_runs(now, None)
    }

    #[allow(clippy::significant_drop_tightening)]
    fn fail_running_runs(
        &self,
        now: OffsetDateTime,
        cutoff: Option<OffsetDateTime>,
    ) -> Result<usize, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let cutoff = cutoff.map(ts_to_text);
        let changed = tx.execute(
            "UPDATE runs SET status = 'failed', finished_at = ?1, log_excerpt = 'interrupted', \
             proposal_count = (SELECT (SELECT count(*) FROM suggestions WHERE run_id = runs.id) \
                             + (SELECT count(*) FROM verdicts WHERE run_id = runs.id)) \
             WHERE status = 'running' AND (?2 IS NULL OR started_at < ?2)",
            params![ts_to_text(now), cutoff],
        )?;
        tx.commit()?;
        Ok(changed)
    }

    /// Return the run with this id, if it exists.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn get_run(&self, id: RunId) -> Result<Option<Run>, StoreError> {
        self.with_reader(|conn| run_on(conn, id))
    }

    /// Count the suggestions and verdicts recorded for a run.
    ///
    /// A refresh run records suggestions and an audit run records verdicts, so
    /// the sum is that run's proposal count.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn count_run_proposals(&self, id: RunId) -> Result<u32, StoreError> {
        self.with_reader(|conn| {
            let total: i64 = conn.query_row(
                "SELECT (SELECT count(*) FROM suggestions WHERE run_id = ?1) \
                        + (SELECT count(*) FROM verdicts WHERE run_id = ?1)",
                [id.to_string()],
                |row| row.get(0),
            )?;
            Ok(u32::try_from(total).unwrap_or(u32::MAX))
        })
    }

    /// List runs newest first, optionally filtered by kind and section.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn list_runs(
        &self,
        kind: Option<RunKind>,
        section: Option<SectionId>,
    ) -> Result<Vec<Run>, StoreError> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, kind, section_id, status, started_at, finished_at, log_excerpt, \
                 proposal_count FROM runs \
                 WHERE (?1 IS NULL OR kind = ?1) AND (?2 IS NULL OR section_id = ?2) \
                 ORDER BY started_at DESC, id DESC",
            )?;
            let rows = stmt.query_map(
                params![
                    kind.map(kind_str),
                    section.map(|section| section.to_string())
                ],
                run_from_row,
            )?;
            rows.collect()
        })
    }
}

/// Decode a run from a result row.
pub(crate) fn run_from_row(row: &Row<'_>) -> rusqlite::Result<Run> {
    let id: String = row.get("id")?;
    let kind: String = row.get("kind")?;
    let section_id: String = row.get("section_id")?;
    let status: String = row.get("status")?;
    let started_at: String = row.get("started_at")?;
    let finished_at: Option<String> = row.get("finished_at")?;

    Ok(Run {
        id: RunId::from_str(&id).map_err(crate::freshness::id_error)?,
        kind: parse_kind(&kind)?,
        section_id: SectionId::from_str(&section_id).map_err(crate::freshness::id_error)?,
        status: parse_status(&status)?,
        started_at: ts_from_text(&started_at)?,
        finished_at: finished_at.map(|ts| ts_from_text(&ts)).transpose()?,
        log_excerpt: row.get("log_excerpt")?,
        proposal_count: row.get("proposal_count")?,
    })
}

/// Read a run using the caller's transaction.
pub(crate) fn run_on(conn: &rusqlite::Connection, id: RunId) -> rusqlite::Result<Option<Run>> {
    conn.query_row(
        "SELECT id, kind, section_id, status, started_at, finished_at, log_excerpt, \
         proposal_count FROM runs WHERE id = ?1",
        [id.to_string()],
        run_from_row,
    )
    .optional()
}

/// Retain the last [`LOG_EXCERPT_LIMIT`] bytes of output without splitting a
/// UTF-8 character.
fn bounded_log(log: &str) -> String {
    if log.len() <= LOG_EXCERPT_LIMIT {
        return log.to_string();
    }
    let mut start = log.len() - LOG_EXCERPT_LIMIT;
    while start < log.len() && !log.is_char_boundary(start) {
        start += 1;
    }
    log.get(start..).map_or_else(String::new, str::to_string)
}

const fn kind_str(kind: RunKind) -> &'static str {
    match kind {
        RunKind::Refresh => "refresh",
        RunKind::Audit => "audit",
    }
}

fn parse_kind(value: &str) -> rusqlite::Result<RunKind> {
    match value {
        "refresh" => Ok(RunKind::Refresh),
        "audit" => Ok(RunKind::Audit),
        other => Err(unknown_enum("run kind", other)),
    }
}

const fn status_str(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Running => "running",
        RunStatus::Finished => "finished",
        RunStatus::Failed => "failed",
    }
}

fn parse_status(value: &str) -> rusqlite::Result<RunStatus> {
    match value {
        "running" => Ok(RunStatus::Running),
        "finished" => Ok(RunStatus::Finished),
        "failed" => Ok(RunStatus::Failed),
        other => Err(unknown_enum("run status", other)),
    }
}
