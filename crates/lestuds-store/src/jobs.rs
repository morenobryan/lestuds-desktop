//! Background work queue: claiming with leases, retry backoff and dead-lettering.

use std::str::FromStr;

use lestuds_core::{ItemId, JobId};
use rusqlite::types::Type;
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use time::{Duration, OffsetDateTime};

use crate::error::StoreError;
use crate::items::{ts_from_text, ts_to_text};
use crate::{lock, Store};

/// The kinds of work the queue can hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    /// Extract and index an item's readable content.
    Extract,
    /// Fetch and store an item's metadata (title, byline, site, …).
    FetchMeta,
}

/// A queued unit of work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// Unique identifier.
    pub id: JobId,
    /// What kind of work this is.
    pub kind: JobKind,
    /// The item this job operates on, if any.
    pub item_id: Option<ItemId>,
    /// How many times this job has failed so far.
    pub attempts: u32,
    /// The error from the most recent failure, if any.
    pub last_error: Option<String>,
    /// The earliest instant the job may run again.
    pub run_after: OffsetDateTime,
}

/// The result of [`Store::fail_job`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobOutcome {
    /// The job will be retried at `run_after`.
    Retried {
        /// The instant the job may next be claimed.
        run_after: OffsetDateTime,
    },
    /// The job has exhausted its attempts and is dead-lettered.
    Dead,
}

/// How long a claimed job stays leased before another claimant may take it.
const LEASE: Duration = Duration::hours(1);

/// The `run_after` value parked on a dead job so it is never claimed again.
pub const DEAD_RUN_AFTER: &str = "9999-12-31T23:59:59.000000000Z";

pub fn enqueue_job_on(
    conn: &Connection,
    kind: JobKind,
    item_id: ItemId,
    now: OffsetDateTime,
) -> Result<JobId, StoreError> {
    let id = JobId::new();
    conn.execute(
        "INSERT INTO jobs (id, kind, item_id, attempts, last_error, run_after, lease_until) \
         VALUES (?1, ?2, ?3, 0, NULL, ?4, NULL)",
        params![
            id.to_string(),
            kind_str(kind),
            item_id.to_string(),
            ts_to_text(now)
        ],
    )?;
    Ok(id)
}

/// Re-arm a duplicate capture's extraction if it has no active extract job: an
/// unfinished one, or a finished article or paper (adding a link again means "fetch it
/// again", which is how a bad first extraction gets fixed). Books, videos, projects, courses and podcasts
/// have nothing to fetch. A leased or delayed job is still active; dead rows are kept
/// for inspection.
pub fn recover_extraction(
    conn: &Connection,
    item_id: ItemId,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    let changed = conn.execute(
        "UPDATE items SET extraction_status = 'pending', updated_at = ?2 \
         WHERE id = ?1 AND (extraction_status IN ('pending', 'failed') \
              OR (extraction_status = 'ok' AND medium IN ('article', 'paper') \
                  AND url IS NOT NULL)) \
         AND NOT EXISTS (SELECT 1 FROM jobs WHERE item_id = ?1 AND kind = 'extract' \
                         AND run_after != ?3)",
        params![item_id.to_string(), ts_to_text(now), DEAD_RUN_AFTER],
    )?;
    if changed != 0 {
        enqueue_job_on(conn, JobKind::Extract, item_id, now)?;
    }
    Ok(())
}

impl Store {
    /// Queue a unit of work for `item`, due immediately at `now`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the insert fails (for example when the
    /// item does not exist, since `jobs.item_id` references it).
    pub fn enqueue_job(
        &self,
        kind: JobKind,
        item_id: ItemId,
        now: OffsetDateTime,
    ) -> Result<JobId, StoreError> {
        enqueue_job_on(&lock(&self.writer), kind, item_id, now)
    }

    /// Re-arm a failed or dead inbox extraction with a fresh claimable job.
    ///
    /// The item moves back to `pending`. A fresh extract job is enqueued only when
    /// no live extract job exists (a delayed retry is still live; a dead row is
    /// not). Returns whether a new job was queued.
    ///
    /// # Errors
    ///
    /// Returns a store error if the transaction or job insert fails.
    // The transaction borrows the writer connection for its whole lifetime, so
    // the lock must stay held until commit; the work is one narrow transaction.
    #[allow(clippy::significant_drop_tightening)]
    pub fn rearm_extraction(
        &self,
        item_id: ItemId,
        now: OffsetDateTime,
    ) -> Result<bool, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE items SET extraction_status = 'pending', updated_at = MAX(updated_at, ?2) \
             WHERE id = ?1 AND state = 'inbox' AND extraction_status IN ('failed', 'pending') \
             AND NOT EXISTS (SELECT 1 FROM jobs WHERE item_id = ?1 AND kind = 'extract' \
                             AND run_after != ?3)",
            params![item_id.to_string(), ts_to_text(now), DEAD_RUN_AFTER],
        )?;
        if changed != 0 {
            enqueue_job_on(&tx, JobKind::Extract, item_id, now)?;
        }
        tx.commit()?;
        Ok(changed != 0)
    }

    /// Re-arm every inbox item whose extraction failed or is pending with no live job.
    ///
    /// Same rule as [`Store::rearm_extraction`] applied to all inbox items in one
    /// transaction: one `UPDATE ... RETURNING` flips the qualifying items to `pending`
    /// and a fresh extract job is queued for each. Returns how many were re-armed.
    ///
    /// # Errors
    ///
    /// Returns a store error if the transaction or a job insert fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn rearm_failed_extractions(&self, now: OffsetDateTime) -> Result<usize, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let ids = {
            let mut stmt = tx.prepare_cached(
                "UPDATE items SET extraction_status = 'pending', \
                     updated_at = MAX(updated_at, ?1) \
                 WHERE state = 'inbox' AND extraction_status IN ('failed', 'pending') \
                 AND NOT EXISTS (SELECT 1 FROM jobs WHERE item_id = items.id \
                                 AND kind = 'extract' AND run_after != ?2) \
                 RETURNING id",
            )?;
            let rows = stmt.query_map(params![ts_to_text(now), DEAD_RUN_AFTER], |row| {
                row.get::<_, String>(0)
            })?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for id in &ids {
            let item_id = ItemId::from_str(id).map_err(|e| StoreError::Sqlite(id_error(e)))?;
            enqueue_job_on(&tx, JobKind::Extract, item_id, now)?;
        }
        tx.commit()?;
        Ok(ids.len())
    }

    /// Retry one inbox item's extraction now.
    ///
    /// A delayed retry is pulled forward to `now`; a failed or dead extraction is
    /// re-armed with a fresh job. Returns whether anything was queued or moved;
    /// an extraction that is already due or leased is left alone.
    ///
    /// # Errors
    ///
    /// Returns a store error if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn retry_extraction(
        &self,
        item_id: ItemId,
        now: OffsetDateTime,
    ) -> Result<bool, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let pulled = tx.execute(
            "UPDATE jobs SET run_after = ?2 WHERE item_id = ?1 AND kind = 'extract' \
             AND run_after > ?2 AND run_after != ?3 AND lease_until IS NULL \
             AND EXISTS (SELECT 1 FROM items WHERE id = ?1 AND state = 'inbox')",
            params![item_id.to_string(), ts_to_text(now), DEAD_RUN_AFTER],
        )?;
        let rearmed = tx.execute(
            "UPDATE items SET extraction_status = 'pending', updated_at = MAX(updated_at, ?2) \
             WHERE id = ?1 AND state = 'inbox' AND extraction_status IN ('failed', 'pending') \
             AND NOT EXISTS (SELECT 1 FROM jobs WHERE item_id = ?1 AND kind = 'extract' \
                             AND run_after != ?3)",
            params![item_id.to_string(), ts_to_text(now), DEAD_RUN_AFTER],
        )?;
        if rearmed != 0 {
            enqueue_job_on(&tx, JobKind::Extract, item_id, now)?;
        }
        tx.commit()?;
        Ok(pulled != 0 || rearmed != 0)
    }

    /// Claim the earliest due, unleased job, leasing it for [`LEASE`].
    ///
    /// The read-then-update happens inside a single `BEGIN IMMEDIATE`
    /// transaction, so two [`Store`] handles on the same file can never hand the
    /// same job out twice: the write lock is taken before the candidate is
    /// selected, and the lease makes a claimed job invisible to other claims.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn claim_job(&self, now: OffsetDateTime) -> Result<Option<Job>, StoreError> {
        let now_text = ts_to_text(now);
        let lease_text = ts_to_text(now + LEASE);

        // Peek on a reader first: an empty queue (the common case for a polling worker)
        // must not take the writer mutex or the database write lock. The authoritative
        // re-check below runs inside the IMMEDIATE transaction, so this stays race-safe.
        let due = self.with_reader(|conn| {
            conn.prepare_cached(
                "SELECT 1 FROM jobs \
                 WHERE run_after <= ?1 AND run_after != ?2 \
                   AND (lease_until IS NULL OR lease_until <= ?1) \
                 LIMIT 1",
            )?
            .exists(params![now_text, DEAD_RUN_AFTER])
        })?;
        if !due {
            return Ok(None);
        }

        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let candidate = tx
            .query_row(
                "SELECT id FROM jobs \
                 WHERE run_after <= ?1 AND run_after != ?2 \
                   AND (lease_until IS NULL OR lease_until <= ?1) \
                 ORDER BY run_after, id \
                 LIMIT 1",
                params![now_text, DEAD_RUN_AFTER],
                |row| row.get::<_, String>(0),
            )
            .optional()?;

        let Some(id) = candidate else {
            return Ok(None);
        };

        tx.execute(
            "UPDATE jobs SET lease_until = ?1 WHERE id = ?2",
            params![lease_text, &id],
        )?;

        let job = tx.query_row(
            "SELECT id, kind, item_id, attempts, last_error, run_after FROM jobs WHERE id = ?1",
            [&id],
            job_from_row,
        )?;

        tx.commit()?;
        Ok(Some(job))
    }

    /// Remove a successfully completed job from the queue.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the delete fails.
    pub fn complete_job(&self, id: JobId) -> Result<(), StoreError> {
        lock(&self.writer).execute("DELETE FROM jobs WHERE id = ?1", [id.to_string()])?;
        Ok(())
    }

    /// Record a failed attempt and either schedule a retry or dead-letter the job.
    ///
    /// Increments `attempts`, stores `last_error`, and clears the lease. If
    /// `attempts` reaches `max_attempts` the job is dead: its row is kept with
    /// `run_after` parked at a far-future sentinel, and its item's
    /// `extraction_status` is set to `failed`. The item timestamp advances to
    /// `now` unless it is already newer, and the error is recorded in notes if
    /// none exist. Otherwise the job is re-armed at `now + 30s * 2^(attempts-1)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if no job has this id, or
    /// [`StoreError::Sqlite`] if the update fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn fail_job(
        &self,
        id: JobId,
        error: &str,
        now: OffsetDateTime,
        max_attempts: u32,
    ) -> Result<JobOutcome, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let (attempts, item_id) = tx
            .query_row(
                "SELECT attempts, item_id FROM jobs WHERE id = ?1",
                [id.to_string()],
                |row| Ok((row.get::<_, u32>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()?
            .ok_or(StoreError::NotFound)?;

        let attempts = attempts.saturating_add(1);

        let outcome = if attempts >= max_attempts {
            JobOutcome::Dead
        } else {
            JobOutcome::Retried {
                run_after: now + Duration::seconds(retry_delay(attempts)),
            }
        };

        let run_after = match outcome {
            JobOutcome::Retried { run_after } => ts_to_text(run_after),
            JobOutcome::Dead => DEAD_RUN_AFTER.to_string(),
        };

        tx.execute(
            "UPDATE jobs SET attempts = ?1, last_error = ?2, run_after = ?3, lease_until = NULL \
             WHERE id = ?4",
            params![attempts, error, run_after, id.to_string()],
        )?;

        if matches!(outcome, JobOutcome::Dead) {
            if let Some(item_id) = item_id {
                // Canonical UTC timestamps sort chronologically as text.
                tx.execute(
                    "UPDATE items SET extraction_status = 'failed', updated_at = MAX(updated_at, ?2), \
                     notes = COALESCE(notes, ?3) WHERE id = ?1",
                    params![item_id, ts_to_text(now), error],
                )?;
            }
        }

        tx.commit()?;
        Ok(outcome)
    }
}

/// The retry delay in seconds: `30 * 2^(attempts-1)`.
///
/// The exponent is capped so the shift cannot overflow; `30 * 2^30` seconds is
/// roughly a thousand years, far beyond any real retry horizon.
fn retry_delay(attempts: u32) -> i64 {
    let exponent = attempts.saturating_sub(1).min(30);
    30_i64 << exponent
}

const fn kind_str(kind: JobKind) -> &'static str {
    match kind {
        JobKind::Extract => "extract",
        JobKind::FetchMeta => "fetch_meta",
    }
}

fn parse_kind(kind: &str) -> rusqlite::Result<JobKind> {
    match kind {
        "extract" => Ok(JobKind::Extract),
        "fetch_meta" => Ok(JobKind::FetchMeta),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            0,
            Type::Text,
            format!("unknown job kind {other:?}").into(),
        )),
    }
}

fn job_from_row(row: &Row<'_>) -> rusqlite::Result<Job> {
    let id: String = row.get("id")?;
    let kind: String = row.get("kind")?;
    let item_id: Option<String> = row.get("item_id")?;
    let attempts: u32 = row.get("attempts")?;
    let last_error: Option<String> = row.get("last_error")?;
    let run_after: String = row.get("run_after")?;

    let item_id = item_id
        .map(|s| ItemId::from_str(&s).map_err(id_error))
        .transpose()?;

    Ok(Job {
        id: JobId::from_str(&id).map_err(id_error)?,
        kind: parse_kind(&kind)?,
        item_id,
        attempts,
        last_error,
        run_after: ts_from_text(&run_after)?,
    })
}

fn id_error(e: impl std::error::Error + Send + Sync + 'static) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(e))
}
