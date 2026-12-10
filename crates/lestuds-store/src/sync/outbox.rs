//! The outbox and the bookkeeping tables: what is waiting to be sent, what the server last
//! said, the engine state and the on/off switch.

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::record::{
    ContentPayload, ItemPayload, ProgressPayload, RecordRef, SectionPayload, SyncKind, SyncRecord,
};
use crate::error::StoreError;
use crate::items::{parse_extraction, parse_medium, parse_state};
use crate::sections::parse_kind;
use crate::{lock, Store};

/// A send that failed this many times is parked until the record is edited again.
pub const MAX_ATTEMPTS: i64 = 5;

/// The default and the largest page of `pending`.
const DEFAULT_PENDING: u32 = 100;
const MAX_PENDING: u32 = 500;

const KEY_ENABLED: &str = "enabled";
const KEY_ENGINE_STATE: &str = "engine_state";
const KEY_LAST_SENT: &str = "last_sent_at";
pub(super) const KEY_LAST_APPLIED: &str = "last_applied_at";

/// The current time in unix milliseconds, as SQL.
const NOW_MS: &str = "CAST(unixepoch('now', 'subsec') * 1000 AS INTEGER)";

/// The state of sync on this device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncStatus {
    /// Whether the host has switched sync on.
    pub enabled: bool,
    /// Records waiting to be sent.
    pub pending: u32,
    /// Records that failed to send too often and are parked until edited again.
    pub failed: u32,
    /// Incoming records waiting for something they depend on.
    pub deferred: u32,
    /// Whether a sync-engine state is stored.
    pub has_state: bool,
    /// When the last acknowledgement arrived, unix milliseconds.
    pub last_sent_at: Option<i64>,
    /// When remote records were last applied, unix milliseconds.
    pub last_applied_at: Option<i64>,
}

/// A pending record's identity and age, without its payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingId {
    /// The record kind.
    pub kind: SyncKind,
    /// The section or item uuid.
    pub id: String,
    /// When it was last changed here, unix milliseconds.
    pub modified_at: i64,
    /// A pending deletion.
    pub deleted: bool,
}

/// The server accepted a record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ack {
    /// The record kind.
    pub kind: SyncKind,
    /// The section or item uuid.
    pub id: String,
    /// The `modified_at` of the version that was sent.
    pub modified_at: i64,
    /// The server's encoded system fields, base64 text.
    #[serde(default)]
    pub system_fields: Option<String>,
}

impl Store {
    /// Whether the host has switched sync on.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn sync_enabled(&self) -> Result<bool, StoreError> {
        self.with_reader(|conn| Ok(state_get(conn, KEY_ENABLED)?.is_some_and(|v| v == "1")))
    }

    /// Counts and timestamps for the settings screen.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if a query fails.
    pub fn sync_status(&self) -> Result<SyncStatus, StoreError> {
        self.with_snapshot(|conn| {
            let count = |sql: &str, p: i64| -> rusqlite::Result<u32> {
                conn.query_row(sql, [p], |r| r.get(0))
            };
            let deferred =
                conn.query_row("SELECT COUNT(*) FROM sync_deferred", [], |r| r.get(0))?;
            Ok(SyncStatus {
                enabled: state_get(conn, KEY_ENABLED)?.is_some_and(|v| v == "1"),
                pending: count(
                    "SELECT COUNT(*) FROM sync_outbox WHERE attempts < ?1",
                    MAX_ATTEMPTS,
                )?,
                failed: count(
                    "SELECT COUNT(*) FROM sync_outbox WHERE attempts >= ?1",
                    MAX_ATTEMPTS,
                )?,
                deferred,
                has_state: state_get(conn, KEY_ENGINE_STATE)?.is_some(),
                last_sent_at: state_get(conn, KEY_LAST_SENT)?.and_then(|v| v.parse().ok()),
                last_applied_at: state_get(conn, KEY_LAST_APPLIED)?.and_then(|v| v.parse().ok()),
            })
        })
    }

    /// Switch sync on and put every existing row in the outbox.
    ///
    /// Items and their progress and content use the item's `updated_at` as their
    /// `modified_at`, so a first merge against another device's copy is decided by when the
    /// item really changed. Lanes have no timestamp and use the current time. Calling it
    /// again is harmless.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if a statement fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn sync_enable(&self) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        state_set(&tx, KEY_ENABLED, Some("1"))?;
        enqueue_everything_on(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Switch sync off and forget everything about it: the outbox, server system fields,
    /// deferred records, aliases and the engine state.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if a statement fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn sync_disable(&self) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        clear_bookkeeping_on(&tx)?;
        tx.execute("DELETE FROM sync_outbox", [])?;
        state_set(&tx, KEY_ENABLED, None)?;
        tx.commit()?;
        Ok(())
    }

    /// Forget what the server knows (system fields, engine state, deferred records, lane
    /// aliases) and queue every existing row again. Queued deletions stay, so a delete made
    /// before the reset still reaches the server. Use it after an account change or when the
    /// server zone was deleted. The enabled flag is kept.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if a statement fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn sync_reset(&self) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        clear_bookkeeping_on(&tx)?;
        enqueue_everything_on(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Up to `limit` records to send, oldest change first, with their current payloads and
    /// the server's system fields. A record that failed too often is left out. `None` means
    /// 100 and the most is 500.
    ///
    /// One bad row does not stop the others. A live record whose row is gone is removed from
    /// the outbox, and a row that cannot be read is parked like a record the server refused
    /// (see [`Store::sync_failed`]), so neither sits at the head of the queue.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if a query fails.
    pub fn sync_pending(&self, limit: Option<u32>) -> Result<Vec<SyncRecord>, StoreError> {
        let limit = limit.unwrap_or(DEFAULT_PENDING).clamp(1, MAX_PENDING);
        loop {
            let (records, unsendable) = self.pending_page(limit)?;
            if unsendable.is_empty() {
                return Ok(records);
            }
            self.settle_unsendable(&unsendable)?;
        }
    }

    /// One page of the outbox, and the rows in it that cannot be sent.
    fn pending_page(&self, limit: u32) -> Result<(Vec<SyncRecord>, Vec<PendingId>), StoreError> {
        self.with_snapshot(|conn| {
            let mut stmt = conn.prepare(
                "SELECT kind, id, modified_at, deleted FROM sync_outbox \
                 WHERE attempts < ?1 ORDER BY modified_at, kind, id LIMIT ?2",
            )?;
            let rows = stmt
                .query_map(params![MAX_ATTEMPTS, limit], pending_id_from_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut records = Vec::with_capacity(rows.len());
            let mut unsendable = Vec::new();
            for row in rows {
                let payload = if row.deleted {
                    None
                } else {
                    match payload_on(conn, row.kind, &row.id) {
                        Ok(Some(payload)) => Some(payload),
                        Ok(None) => {
                            unsendable.push(row);
                            continue;
                        }
                        Err(e) if is_unreadable_row(&e) => {
                            unsendable.push(row);
                            continue;
                        }
                        Err(e) => return Err(e),
                    }
                };
                let system_fields = system_fields_on(conn, row.kind, &row.id)?;
                records.push(SyncRecord {
                    kind: row.kind,
                    id: row.id,
                    modified_at: row.modified_at,
                    deleted: row.deleted,
                    payload,
                    system_fields,
                });
            }
            Ok((records, unsendable))
        })
    }

    /// Remove outbox rows whose row is gone and park the ones that cannot be read. Each is
    /// checked again under the writer lock, so an edit that raced in is left alone.
    #[allow(clippy::significant_drop_tightening)]
    fn settle_unsendable(&self, rows: &[PendingId]) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for row in rows {
            let still_queued = tx
                .query_row(
                    "SELECT deleted FROM sync_outbox WHERE kind = ?1 AND id = ?2 AND modified_at = ?3",
                    params![row.kind.as_str(), row.id, row.modified_at],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?
                == Some(0);
            if !still_queued {
                continue;
            }
            let key = params![row.kind.as_str(), row.id];
            match payload_on(&tx, row.kind, &row.id) {
                Ok(Some(_)) => {}
                Ok(None) => {
                    tx.execute("DELETE FROM sync_outbox WHERE kind = ?1 AND id = ?2", key)?;
                }
                Err(e) if is_unreadable_row(&e) => {
                    tx.execute(
                        "UPDATE sync_outbox SET attempts = ?3 WHERE kind = ?1 AND id = ?2",
                        params![row.kind.as_str(), row.id, MAX_ATTEMPTS],
                    )?;
                }
                Err(e) => return Err(e),
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Every record waiting to be sent, without payloads, oldest change first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn sync_pending_ids(&self) -> Result<Vec<PendingId>, StoreError> {
        self.with_reader(|conn| {
            conn.prepare(
                "SELECT kind, id, modified_at, deleted FROM sync_outbox \
                 WHERE attempts < ?1 ORDER BY modified_at, kind, id",
            )?
            .query_map([MAX_ATTEMPTS], pending_id_from_row)?
            .collect()
        })
    }

    /// The server accepted these records. Each acknowledgement stores its system fields and
    /// removes the outbox row, but only if the row still carries the acknowledged
    /// `modified_at`; a newer local edit stays queued.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if a statement fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn sync_sent(&self, acks: &[Ack]) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        for ack in acks {
            let key = ack.kind.as_str();
            let row: Option<(i64, bool)> = tx
                .query_row(
                    "SELECT modified_at, deleted FROM sync_outbox WHERE kind = ?1 AND id = ?2",
                    params![key, ack.id],
                    |r| Ok((r.get(0)?, r.get::<_, i64>(1)? == 1)),
                )
                .optional()?;
            let acked_tombstone = row.is_some_and(|(at, deleted)| deleted && at == ack.modified_at);
            if let Some(fields) = ack.system_fields.as_deref().filter(|_| !acked_tombstone) {
                set_system_fields_on(&tx, ack.kind, &ack.id, fields)?;
            }
            if row.is_some_and(|(at, _)| at == ack.modified_at) {
                tx.execute(
                    "DELETE FROM sync_outbox WHERE kind = ?1 AND id = ?2",
                    params![key, ack.id],
                )?;
                if acked_tombstone {
                    tx.execute(
                        "DELETE FROM sync_records WHERE kind = ?1 AND id = ?2",
                        params![key, ack.id],
                    )?;
                }
            }
        }
        if !acks.is_empty() {
            tx.execute(
                &format!(
                    "INSERT INTO sync_state (key, value) VALUES (?1, CAST({NOW_MS} AS TEXT)) \
                     ON CONFLICT (key) DO UPDATE SET value = excluded.value"
                ),
                [KEY_LAST_SENT],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The server permanently refused this record. It stays queued, and after
    /// [`MAX_ATTEMPTS`] failures it is parked (left out of `pending`) until the next local
    /// edit of the record or a `reset`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the statement fails.
    pub fn sync_failed(&self, kind: SyncKind, id: &str) -> Result<(), StoreError> {
        lock(&self.writer).execute(
            "UPDATE sync_outbox SET attempts = attempts + 1 WHERE kind = ?1 AND id = ?2",
            params![kind.as_str(), id],
        )?;
        Ok(())
    }

    /// The serialized sync-engine state the host saved, if any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn sync_load_state(&self) -> Result<Option<String>, StoreError> {
        self.with_reader(|conn| state_get(conn, KEY_ENGINE_STATE))
    }

    /// Save (or with `None` clear) the serialized sync-engine state.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the statement fails.
    pub fn sync_save_state(&self, state: Option<&str>) -> Result<(), StoreError> {
        state_set(&lock(&self.writer), KEY_ENGINE_STATE, state)?;
        Ok(())
    }
}

fn pending_id_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PendingId> {
    let kind: String = row.get(0)?;
    Ok(PendingId {
        kind: kind.parse().map_err(|()| {
            rusqlite::Error::FromSqlConversionFailure(
                0,
                rusqlite::types::Type::Text,
                format!("unknown sync kind {kind:?}").into(),
            )
        })?,
        id: row.get(1)?,
        modified_at: row.get(2)?,
        deleted: row.get::<_, i64>(3)? == 1,
    })
}

pub(super) fn state_get(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM sync_state WHERE key = ?1", [key], |r| {
        r.get(0)
    })
    .optional()
}

pub(super) fn state_set(conn: &Connection, key: &str, value: Option<&str>) -> rusqlite::Result<()> {
    if let Some(value) = value {
        conn.execute(
            "INSERT INTO sync_state (key, value) VALUES (?1, ?2) \
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
    } else {
        conn.execute("DELETE FROM sync_state WHERE key = ?1", [key])?;
    }
    Ok(())
}

fn clear_bookkeeping_on(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "DELETE FROM sync_records; DELETE FROM sync_deferred; DELETE FROM sync_aliases; \
         DELETE FROM sync_state WHERE key != 'enabled';",
    )
}

/// Queue every section, item, progress and content row (see [`Store::sync_enable`]).
fn enqueue_everything_on(conn: &Connection) -> rusqlite::Result<()> {
    const UPSERT: &str = "ON CONFLICT (kind, id) DO UPDATE SET \
         modified_at = MAX(excluded.modified_at, sync_outbox.modified_at), deleted = 0, attempts = 0";
    let item_time = format!(
        "COALESCE(CAST(unixepoch(items.updated_at, 'subsec') * 1000 AS INTEGER), {NOW_MS})"
    );
    conn.execute_batch(&format!(
        "INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts) \
             SELECT 'section', id, {NOW_MS}, 0, 0 FROM sections WHERE true {UPSERT}; \
         INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts) \
             SELECT 'item', id, {item_time}, 0, 0 FROM items WHERE true {UPSERT}; \
         INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts) \
             SELECT 'progress', id, {item_time}, 0, 0 FROM items WHERE true {UPSERT}; \
         INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts) \
             SELECT 'content', items.id, {item_time}, 0, 0 \
             FROM item_content JOIN items ON items.id = item_content.item_id WHERE true {UPSERT};"
    ))
}

/// Queue (or re-queue) one record the way the triggers do. Used for changes the merge makes
/// on this device that must reach the other one, made while the apply guard silences the
/// triggers.
pub(super) fn enqueue_on(
    conn: &Connection,
    kind: SyncKind,
    id: &str,
    deleted: bool,
) -> rusqlite::Result<()> {
    conn.execute(
        &format!(
            "INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts) \
             VALUES (?1, ?2, {NOW_MS}, ?3, 0) \
             ON CONFLICT (kind, id) DO UPDATE SET \
                 modified_at = MAX(excluded.modified_at, sync_outbox.modified_at + 1), \
                 deleted = excluded.deleted, attempts = 0"
        ),
        params![kind.as_str(), id, deleted],
    )?;
    Ok(())
}

pub(super) fn drop_outbox_on(conn: &Connection, kind: SyncKind, id: &str) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM sync_outbox WHERE kind = ?1 AND id = ?2",
        params![kind.as_str(), id],
    )?;
    Ok(())
}

/// The outbox row of a record: `(modified_at, deleted)`.
pub(super) fn outbox_row_on(
    conn: &Connection,
    kind: SyncKind,
    id: &str,
) -> rusqlite::Result<Option<(i64, bool)>> {
    conn.query_row(
        "SELECT modified_at, deleted FROM sync_outbox WHERE kind = ?1 AND id = ?2",
        params![kind.as_str(), id],
        |r| Ok((r.get(0)?, r.get::<_, i64>(1)? == 1)),
    )
    .optional()
}

pub(super) fn system_fields_on(
    conn: &Connection,
    kind: SyncKind,
    id: &str,
) -> rusqlite::Result<Option<String>> {
    conn.query_row(
        "SELECT system_fields FROM sync_records WHERE kind = ?1 AND id = ?2",
        params![kind.as_str(), id],
        |r| r.get(0),
    )
    .optional()
}

pub(super) fn set_system_fields_on(
    conn: &Connection,
    kind: SyncKind,
    id: &str,
    fields: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO sync_records (kind, id, system_fields) VALUES (?1, ?2, ?3) \
         ON CONFLICT (kind, id) DO UPDATE SET system_fields = excluded.system_fields",
        params![kind.as_str(), id, fields],
    )?;
    Ok(())
}

/// Whether a read failed because the stored row does not fit the model (an unknown enum text,
/// a wrong column type), as opposed to the database itself failing.
pub(super) const fn is_unreadable_row(error: &StoreError) -> bool {
    matches!(
        error,
        StoreError::Sqlite(
            rusqlite::Error::FromSqlConversionFailure(..)
                | rusqlite::Error::InvalidColumnType(..)
                | rusqlite::Error::IntegralValueOutOfRange(..)
                | rusqlite::Error::Utf8Error(..)
        ) | StoreError::Invariant(_)
    )
}

pub(super) fn to_value<T: Serialize>(payload: &T) -> Result<Value, StoreError> {
    serde_json::to_value(payload)
        .map_err(|_| StoreError::Invariant("sync payload not serializable"))
}

/// The current payload of a record built from its row, or `None` when there is no row.
pub(super) fn payload_on(
    conn: &Connection,
    kind: SyncKind,
    id: &str,
) -> Result<Option<Value>, StoreError> {
    match kind {
        SyncKind::Section => conn
            .query_row(
                "SELECT name, kind, position, is_focus, archived_at, colour \
                 FROM sections WHERE id = ?1",
                [id],
                |r| {
                    Ok(SectionPayload {
                        name: r.get(0)?,
                        kind: parse_kind(&r.get::<_, String>(1)?)?,
                        position: r.get(2)?,
                        is_focus: r.get(3)?,
                        archived_at: r.get(4)?,
                        colour: r.get(5)?,
                    })
                },
            )
            .optional()?
            .map(|p| to_value(&p))
            .transpose(),
        SyncKind::Item => conn
            .query_row(
                "SELECT url, title, byline, site, medium, section_id, est_minutes, total_minutes, \
                        state, priority, total_pages, snoozed_until, extraction_status, \
                        word_count, notes, added_at, started_at, finished_at \
                 FROM items WHERE id = ?1",
                [id],
                |r| {
                    Ok(ItemPayload {
                        url: r.get(0)?,
                        title: r.get(1)?,
                        byline: r.get(2)?,
                        site: r.get(3)?,
                        medium: parse_medium(&r.get::<_, String>(4)?)?,
                        section_id: r.get(5)?,
                        est_minutes: r.get(6)?,
                        total_minutes: r.get(7)?,
                        state: parse_state(&r.get::<_, String>(8)?)?,
                        priority: r.get(9)?,
                        total_pages: r.get(10)?,
                        snoozed_until: r.get(11)?,
                        extraction_status: parse_extraction(&r.get::<_, String>(12)?)?,
                        word_count: r.get(13)?,
                        notes: r.get(14)?,
                        added_at: r.get(15)?,
                        started_at: r.get(16)?,
                        finished_at: r.get(17)?,
                    })
                },
            )
            .optional()?
            .map(|p| to_value(&p))
            .transpose(),
        SyncKind::Progress => conn
            .query_row(
                "SELECT progress, position_hint, last_opened_at FROM items WHERE id = ?1",
                [id],
                |r| {
                    Ok(ProgressPayload {
                        progress: r.get(0)?,
                        position_hint: r.get(1)?,
                        last_opened_at: r.get(2)?,
                    })
                },
            )
            .optional()?
            .map(|p| to_value(&p))
            .transpose(),
        SyncKind::Content => conn
            .query_row(
                "SELECT html, text, word_count, extracted_title FROM item_content WHERE item_id = ?1",
                [id],
                |r| {
                    Ok(ContentPayload {
                        html: r.get(0)?,
                        text: r.get(1)?,
                        word_count: r.get(2)?,
                        extracted_title: r.get(3)?,
                    })
                },
            )
            .optional()?
            .map(|p| to_value(&p))
            .transpose(),
    }
}

impl From<PendingId> for RecordRef {
    fn from(id: PendingId) -> Self {
        Self {
            kind: id.kind,
            id: id.id,
        }
    }
}
