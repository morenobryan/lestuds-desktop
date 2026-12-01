//! Typed persistence, filtering and pagination over the `items` table.

use std::str::FromStr;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use lestuds_core::{
    apply, canonicalize, priority_between, CanonicalUrl, ExtractionStatus, IdGen, Item, ItemEvent,
    ItemId, ItemState, Medium, Section, SectionId, TransitionError,
};
use rusqlite::types::{Type, Value};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row, TransactionBehavior};
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

use crate::error::StoreError;
use crate::jobs::{enqueue_job_on, recover_extraction, JobKind, DEAD_RUN_AFTER};
use crate::sections::ensure_section_on;
use crate::{lock, lock_reader, Store};

/// Default page size when a caller does not specify one.
const DEFAULT_LIMIT: u32 = 100;

/// Upper bound on a page size; anything larger is clamped down to this.
const MAX_LIMIT: u32 = 500;

/// The `items` columns, in the order [`item_from_row`] reads them.
const ITEM_COLS: &str = "id, url, title, byline, site, medium, section_id, est_minutes, \
     total_minutes, state, priority, progress, position_hint, total_pages, snoozed_until, \
     extraction_status, word_count, notes, added_at, last_opened_at, started_at, finished_at, \
     updated_at";

/// The outcome of an [`Store::insert_item`] call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertOutcome {
    /// The item was inserted.
    Created,
    /// Another item already has this URL; its id is returned.
    Duplicate(ItemId),
}

/// How an insert should treat duplicates, lane ordering and named sections.
#[derive(Clone, Copy)]
struct InsertOptions<'a> {
    /// Captures append at a lane tail and enqueue extraction.
    capture: bool,
    /// Re-arm a duplicate's extraction when it has no live job.
    recover_duplicate: bool,
    /// When set, find or create the section inside this transaction.
    named_section: Option<(&'a str, &'a dyn IdGen)>,
    /// The request instant, used for the extraction job and section creation.
    now: OffsetDateTime,
}

/// The internal result of an insert, including a section created in the same
/// transaction.
struct InsertResult {
    outcome: InsertOutcome,
    section: Option<Section>,
}

/// An opaque pagination cursor produced by [`Store::list_items`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor(pub String);

impl Cursor {
    /// Encode the position of `item` (its `updated_at` and `id`) as a cursor.
    fn from_item(item: &Item) -> Self {
        let payload = format!("{}|{}", ts_to_text(item.updated_at), item.id);
        Self(URL_SAFE_NO_PAD.encode(payload))
    }
}

/// A decoded cursor: the canonical `updated_at` and `id` strings to resume after.
fn decode_cursor(cursor: &Cursor) -> Result<(String, String), StoreError> {
    let bytes = URL_SAFE_NO_PAD
        .decode(&cursor.0)
        .map_err(|_| StoreError::InvalidCursor)?;
    let payload = String::from_utf8(bytes).map_err(|_| StoreError::InvalidCursor)?;
    let (ts, id) = payload.split_once('|').ok_or(StoreError::InvalidCursor)?;
    // Reject malformed cursors rather than letting a bad timestamp or id slip
    // into the keyset comparison.
    OffsetDateTime::parse(ts, &Rfc3339).map_err(|_| StoreError::InvalidCursor)?;
    ItemId::from_str(id).map_err(|_| StoreError::InvalidCursor)?;
    Ok((ts.to_string(), id.to_string()))
}

/// Filters accepted by [`Store::list_items`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemFilter {
    /// Restrict to a single lifecycle state.
    pub state: Option<ItemState>,
    /// Restrict to a single section.
    pub section: Option<SectionId>,
    /// Restrict to items updated strictly after this instant.
    pub since: Option<OffsetDateTime>,
    /// Maximum number of items to return (default 100, clamped to 500).
    pub limit: u32,
    /// Keyset cursor to resume a previous page.
    pub cursor: Option<Cursor>,
}

impl Default for ItemFilter {
    fn default() -> Self {
        Self {
            state: None,
            section: None,
            since: None,
            limit: DEFAULT_LIMIT,
            cursor: None,
        }
    }
}

/// One page of [`Item`]s, plus the cursor for the next page if any.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// The items in this page, ordered by `updated_at DESC, id DESC`.
    pub items: Vec<Item>,
    /// Cursor to pass back to fetch the following page, if there are more.
    pub next: Option<Cursor>,
}

/// A partial metadata edit for [`Store::update_metadata`].
///
/// Only the fields set here are written. An `Option<Option<T>>` distinguishes an
/// absent field (`None`, leave unchanged) from an explicit `null`
/// (`Some(None)`, clear the column).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MetadataPatch {
    /// Replacement title; must be non-empty (validated by the caller).
    pub title: Option<String>,
    /// Replacement priority multiplier.
    pub priority: Option<f64>,
    /// Replacement estimate; `Some(None)` clears it.
    pub est_minutes: Option<Option<u32>>,
    /// Replacement notes; `Some(None)` clears them.
    pub notes: Option<Option<String>>,
}

impl MetadataPatch {
    /// Whether the patch would write no columns.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.priority.is_none()
            && self.est_minutes.is_none()
            && self.notes.is_none()
    }
}

impl Store {
    /// Insert a new item.
    ///
    /// The `url_key` is derived from `item.url` via
    /// [`lestuds_core::canonicalize`], so the same article reached through
    /// different tracking URLs collides. A malformed URL fails with
    /// [`StoreError::InvalidUrl`]; a URL that canonicalizes to an existing
    /// `url_key` returns [`InsertOutcome::Duplicate`] with the existing id.
    /// Manual items (no URL) store `url_key = NULL` and never collide.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidUrl`] for a malformed URL, or
    /// [`StoreError::Sqlite`] if the insert fails (for example when a non-inbox
    /// item has no section, violating the schema's CHECK).
    pub fn insert_item(&self, item: &Item) -> Result<InsertOutcome, StoreError> {
        let result = self.insert_with_options(
            item,
            InsertOptions {
                capture: false,
                recover_duplicate: false,
                named_section: None,
                now: item.added_at,
            },
        )?;
        Ok(result.outcome)
    }

    /// Save a capture at the queued lane tail (if applicable) and enqueue extraction
    /// atomically. With `recover_duplicate`, a duplicate in need of extraction is
    /// re-armed if it has no live job.
    ///
    /// # Errors
    ///
    /// Returns a store error if validation, allocation or any database write fails.
    pub fn insert_capture(
        &self,
        item: &Item,
        recover_duplicate: bool,
    ) -> Result<InsertOutcome, StoreError> {
        let result = self.insert_with_options(
            item,
            InsertOptions {
                capture: true,
                recover_duplicate,
                named_section: None,
                now: item.added_at,
            },
        )?;
        Ok(result.outcome)
    }

    /// Save a capture into the named section, creating that section only after the
    /// duplicate check succeeds.
    ///
    /// Everything runs in the same immediate capture transaction: a canonical-URL
    /// duplicate (or an invalid section name) leaves the section list untouched.
    /// On [`InsertOutcome::Created`] the returned section is the lane that was found
    /// or created; on a duplicate it is `None`.
    ///
    /// # Errors
    ///
    /// Returns a store error if validation, allocation or any database write fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn insert_capture_in_named_section(
        &self,
        item: &Item,
        section_name: &str,
        recover_duplicate: bool,
        ids: &dyn IdGen,
        now: OffsetDateTime,
    ) -> Result<(InsertOutcome, Option<Section>), StoreError> {
        let result = self.insert_with_options(
            item,
            InsertOptions {
                capture: true,
                recover_duplicate,
                named_section: Some((section_name, ids)),
                now,
            },
        )?;
        Ok((result.outcome, result.section))
    }

    // The writer lock spans the duplicate check, section creation, lane allocation
    // and insert, so a failed or duplicate capture cannot leave a new section.
    #[allow(clippy::significant_drop_tightening)]
    fn insert_with_options(
        &self,
        item: &Item,
        options: InsertOptions<'_>,
    ) -> Result<InsertResult, StoreError> {
        let canonical = item
            .url
            .as_deref()
            .map(canonicalize)
            .transpose()
            .map_err(|e| StoreError::InvalidUrl(e.to_string()))?;
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        if let Some(url) = &canonical {
            if let Some(existing) = find_id_by_url_key(&tx, &url.key)? {
                if options.recover_duplicate {
                    recover_extraction(&tx, existing, item.added_at)?;
                }
                tx.commit()?;
                return Ok(InsertResult {
                    outcome: InsertOutcome::Duplicate(existing),
                    section: None,
                });
            }
        }

        // Only a transaction that has passed the duplicate check may create a
        // section. If this fails, the transaction is dropped without committing.
        let mut item = item.clone();
        let section = if let Some((section_name, ids)) = options.named_section {
            let section = ensure_section_on(&tx, section_name, ids)?;
            item.section_id = Some(section.id);
            if item.state == ItemState::Inbox {
                item.state = ItemState::Queued;
            }
            Some(section)
        } else {
            None
        };

        let priority = match (options.capture, item.state, item.section_id) {
            (true, ItemState::Queued, Some(section)) => append_priority(&tx, section)?,
            _ => item.priority,
        };

        insert_item_row_on(
            &tx,
            &item,
            canonical.as_ref(),
            priority,
            options.capture,
            options.now,
        )?;

        tx.commit()?;
        Ok(InsertResult {
            outcome: InsertOutcome::Created,
            section,
        })
    }

    /// Return persisted extraction status and whether an extraction retry is pending.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing or a database error
    /// if the query fails.
    pub fn extraction_state(&self, id: ItemId) -> Result<(ExtractionStatus, bool), StoreError> {
        self.with_reader(|conn| {
            conn.query_row(
                "SELECT extraction_status, extraction_status = 'pending' AND EXISTS (\
                     SELECT 1 FROM jobs WHERE item_id = items.id AND kind = 'extract' \
                     AND attempts > 0 AND run_after != ?2) FROM items WHERE id = ?1",
                params![id.to_string(), DEAD_RUN_AFTER],
                |row| Ok((parse_extraction(&row.get::<_, String>(0)?)?, row.get(1)?)),
            )
            .optional()
        })?
        .ok_or(StoreError::NotFound)
    }

    /// Move an inbox item to the end of a section's queue, creating the section
    /// if needed. The id may be a full UUID or an unambiguous UUID prefix.
    ///
    /// # Errors
    ///
    /// Returns a store error if the id is invalid, unknown or ambiguous, the
    /// item is not in the inbox, or the section or item write fails.
    // Keep resolution, the state check and tail allocation in the same write lock.
    #[allow(clippy::significant_drop_tightening)]
    pub fn triage_item(
        &self,
        id: &str,
        section_name: &str,
        est_minutes: Option<u32>,
        ids: &dyn IdGen,
        now: OffsetDateTime,
    ) -> Result<(ItemId, Section), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let id = resolve_item_id_on(&tx, id)?;
        let mut item = get_item_on(&tx, id)?.ok_or(StoreError::NotFound)?;
        if item.state != ItemState::Inbox {
            return Err(TransitionError::Illegal {
                from: item.state,
                event: ItemEvent::Triage,
            }
            .into());
        }
        let section = ensure_section_on(&tx, section_name, ids)?;
        item.section_id = Some(section.id);
        item.est_minutes = est_minutes.or(item.est_minutes);
        apply(&mut item, ItemEvent::Triage, now)?;
        item.priority = append_priority(&tx, section.id)?;
        update_item_on(&tx, &item)?;
        tx.commit()?;
        Ok((id, section))
    }

    /// Mark a queued or reading item complete using the core state rules.
    ///
    /// Only `state`, `finished_at` and `updated_at` are written, so edits to
    /// unrelated fields made through another handle survive. `updated_at` keeps
    /// whichever is later: its stored value or `now`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing,
    /// [`StoreError::Transition`] if the item cannot be completed from its
    /// current state, or [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn complete_item(&self, id: ItemId, now: OffsetDateTime) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        complete_item_on(&tx, id, now)?;
        tx.commit()?;
        Ok(())
    }

    /// Snooze a queued or reading item until `until`.
    ///
    /// Only `snoozed_until` and `updated_at` are written, leaving other fields
    /// untouched. `updated_at` keeps whichever is later: its stored value or
    /// `now`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing,
    /// [`StoreError::SnoozeNotAllowed`] if the item is not queued or reading,
    /// or [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn snooze_item(
        &self,
        id: ItemId,
        until: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        snooze_item_on(&tx, id, until, now)?;
        tx.commit()?;
        Ok(())
    }

    /// Open an article for reading using the core state rules.
    ///
    /// A queued item becomes reading with `last_opened_at` and, on its first
    /// open, `started_at` set to `now`. An already-reading item refreshes
    /// `last_opened_at` without moving it backwards. Only `state`,
    /// `last_opened_at`, `started_at` and `updated_at` are written, so unrelated
    /// edits made through another handle survive; `updated_at` keeps whichever
    /// is later.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing,
    /// [`StoreError::OpenNotAllowed`] if the item is inbox, done or archived,
    /// or [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn open_item(&self, id: ItemId, now: OffsetDateTime) -> Result<Item, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = open_item_on(&tx, id, now)?;
        tx.commit()?;
        Ok(item)
    }

    /// Persist reading progress in `[0.0, 1.0]`.
    ///
    /// Only `progress` and `updated_at` are written, so other fields and any
    /// newer timestamp written by another handle survive. Non-finite input is
    /// rejected; finite input is clamped to the schema's valid range.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing,
    /// [`StoreError::InvalidProgress`] if `fraction` is not finite,
    /// [`StoreError::ProgressNotAllowed`] if the item is not currently reading,
    /// or [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn set_progress(
        &self,
        id: ItemId,
        fraction: f64,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        set_progress_on(&tx, id, fraction, now)?;
        tx.commit()?;
        Ok(())
    }

    /// Resolve a full UUID or an unambiguous UUID prefix to an item id.
    ///
    /// This is the same resolution used by [`Store::triage_item`], exposed so the
    /// HTTP routes can accept the short ids the CLI also accepts.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidItemId`] for a malformed id,
    /// [`StoreError::NotFound`] when nothing matches, or
    /// [`StoreError::AmbiguousItemId`] when more than one item matches the prefix.
    pub fn resolve_item_id(&self, input: &str) -> Result<ItemId, StoreError> {
        let conn = lock_reader(self);
        resolve_item_id_on(&conn, input)
    }

    /// Return the item with this id, if it exists.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn get_item(&self, id: ItemId) -> Result<Option<Item>, StoreError> {
        self.with_reader(|conn| get_item_on(conn, id))
    }

    /// Return the item whose canonical `url_key` equals `key`, if any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn find_by_url_key(&self, key: &str) -> Result<Option<Item>, StoreError> {
        self.with_reader(|conn| {
            conn.query_row(
                &format!("SELECT {ITEM_COLS} FROM items WHERE url_key = ?1"),
                [key],
                item_from_row,
            )
            .optional()
        })
    }

    /// List items, newest first, honouring the given filters and cursor.
    ///
    /// The page is ordered by `(updated_at DESC, id DESC)`. The `cursor`
    /// resumes after the last item of the previous page; `limit + 1` rows are
    /// fetched so that `next` is only set when a further page exists.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidCursor`] if the cursor is malformed, or
    /// [`StoreError::Sqlite`] if the query fails.
    pub fn list_items(&self, f: &ItemFilter) -> Result<Page, StoreError> {
        let limit = f.limit.clamp(1, MAX_LIMIT);
        let fetch = i64::from(limit) + 1;
        let limit_usize = usize::try_from(limit).unwrap_or(MAX_LIMIT as usize);

        let mut clauses: Vec<&str> = Vec::new();
        let mut values: Vec<Value> = Vec::new();

        if let Some(state) = f.state {
            clauses.push("state = ?");
            values.push(Value::Text(state_str(state).to_string()));
        }
        if let Some(section) = f.section {
            clauses.push("section_id = ?");
            values.push(Value::Text(section.to_string()));
        }
        if let Some(since) = f.since {
            clauses.push("updated_at > ?");
            values.push(Value::Text(ts_to_text(since)));
        }
        if let Some(cursor) = &f.cursor {
            let (ts, id) = decode_cursor(cursor)?;
            clauses.push("(updated_at, id) < (?, ?)");
            values.push(Value::Text(ts));
            values.push(Value::Text(id));
        }

        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        let sql = format!(
            "SELECT {ITEM_COLS} FROM items{where_sql} \
             ORDER BY updated_at DESC, id DESC LIMIT ?"
        );
        values.push(Value::Integer(fetch));

        self.with_reader(|conn| {
            let mut stmt = conn.prepare(&sql)?;
            let mut rows = stmt
                .query_map(params_from_iter(values.iter()), item_from_row)?
                .collect::<Result<Vec<Item>, _>>()?;

            let has_more = rows.len() > limit_usize;
            if has_more {
                rows.truncate(limit_usize);
            }
            let next = if has_more {
                rows.last().map(Cursor::from_item)
            } else {
                None
            };
            Ok(Page { items: rows, next })
        })
    }

    /// Overwrite the mutable columns of the item with the given id.
    ///
    /// `id`, `url`, `url_key` and `added_at` are set only at insert time;
    /// everything else — including `updated_at`, which is taken from the passed
    /// item — is written here. The full-text title is updated in the same
    /// transaction (or a fresh row with an empty body is inserted when none
    /// exists yet) so search never shows a stale title.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing or
    /// [`StoreError::Sqlite`] if the update fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn update_item(&self, item: &Item) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction()?;
        update_item_on(&tx, item)?;
        tx.commit()?;
        Ok(())
    }

    /// Apply a partial metadata edit and return the updated item.
    ///
    /// Only the columns named by `patch` are written. Every other field keeps
    /// whatever another writer stored, and `updated_at` is set to
    /// `MAX(updated_at, now)` so a newer timestamp is never moved backwards.
    /// Changing the title also refreshes the item's full-text title in the same
    /// transaction.
    ///
    /// An empty patch is a no-op that returns the current item (or
    /// [`StoreError::NotFound`] when the item is missing).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing,
    /// [`StoreError::InvalidPriority`] if `patch.priority` is not finite, or
    /// [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn update_metadata(
        &self,
        id: ItemId,
        patch: &MetadataPatch,
        now: OffsetDateTime,
    ) -> Result<Item, StoreError> {
        // An empty patch is a read; do not take the writer lock or open an
        // IMMEDIATE transaction for it.
        if patch.is_empty() {
            return self.get_item(id)?.ok_or(StoreError::NotFound);
        }
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = update_metadata_on(&tx, id, patch, now)?;
        tx.commit()?;
        Ok(item)
    }
}

/// Write one fully-formed item row, its full-text seed and, when requested, an
/// extraction job, reusing the caller's transaction.
///
/// `priority` is passed separately because lane-tail allocation happens in the
/// caller's transaction. The canonical URL is stored as both `url` and
/// `url_key`; manual items pass `None`.
pub fn insert_item_row_on(
    conn: &Connection,
    item: &Item,
    canonical: Option<&CanonicalUrl>,
    priority: f64,
    enqueue_extract: bool,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO items (id, url, url_key, title, byline, site, medium, section_id, \
         est_minutes, total_minutes, state, priority, progress, position_hint, \
         total_pages, snoozed_until, extraction_status, word_count, notes, \
         added_at, last_opened_at, started_at, finished_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, \
                 ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)",
        params![
            item.id.to_string(),
            canonical.map(|url| &url.url),
            canonical.map(|url| &url.key),
            item.title.clone(),
            item.byline.clone(),
            item.site.clone(),
            medium_str(item.medium),
            item.section_id.map(|s| s.to_string()),
            item.est_minutes,
            item.total_minutes,
            state_str(item.state),
            priority,
            item.progress,
            item.position_hint.clone(),
            item.total_pages,
            item.snoozed_until.map(ts_to_text),
            extraction_str(item.extraction_status),
            item.word_count,
            item.notes.clone(),
            ts_to_text(item.added_at),
            item.last_opened_at.map(ts_to_text),
            item.started_at.map(ts_to_text),
            item.finished_at.map(ts_to_text),
            ts_to_text(item.updated_at),
        ],
    )?;

    // Seed the full-text row with the title and an empty body so a title-only
    // search works before any content is extracted.
    conn.execute(
        "INSERT INTO item_fts (item_id, title, body) VALUES (?1, ?2, '')",
        params![item.id.to_string(), item.title],
    )?;

    if enqueue_extract {
        enqueue_job_on(conn, JobKind::Extract, item.id, now)?;
    }
    Ok(())
}

fn update_metadata_on(
    conn: &Connection,
    id: ItemId,
    patch: &MetadataPatch,
    now: OffsetDateTime,
) -> Result<Item, StoreError> {
    if patch.priority.is_some_and(|priority| !priority.is_finite()) {
        return Err(StoreError::InvalidPriority);
    }

    let mut assignments: Vec<String> = Vec::with_capacity(4);
    let mut values: Vec<Value> = Vec::with_capacity(6);
    if let Some(title) = &patch.title {
        assignments.push("title = ?".to_string());
        values.push(Value::Text(title.clone()));
    }
    if let Some(priority) = patch.priority {
        assignments.push("priority = ?".to_string());
        values.push(Value::Real(priority));
    }
    if let Some(est_minutes) = patch.est_minutes {
        assignments.push("est_minutes = ?".to_string());
        values.push(est_minutes.map_or(Value::Null, |minutes| Value::Integer(i64::from(minutes))));
    }
    if let Some(notes) = &patch.notes {
        assignments.push("notes = ?".to_string());
        values.push(notes.clone().map_or(Value::Null, Value::Text));
    }
    values.push(Value::Text(ts_to_text(now)));
    values.push(Value::Text(id.to_string()));

    let sql = format!(
        "UPDATE items SET {}, updated_at = MAX(updated_at, ?) WHERE id = ?",
        assignments.join(", ")
    );
    let changed = conn.execute(&sql, params_from_iter(values.iter()))?;
    if changed == 0 {
        return Err(StoreError::NotFound);
    }

    if let Some(title) = &patch.title {
        sync_fts_title_on(conn, id, title)?;
    }

    get_item_on(conn, id)?.ok_or(StoreError::NotFound)
}

/// Keep the full-text title in sync, seeding an empty-body row when none exists.
fn sync_fts_title_on(conn: &Connection, id: ItemId, title: &str) -> Result<(), StoreError> {
    let changed = conn.execute(
        "UPDATE item_fts SET title = ?1 WHERE item_id = ?2",
        params![title, id.to_string()],
    )?;
    if changed == 0 {
        conn.execute(
            "INSERT INTO item_fts (item_id, title, body) VALUES (?1, ?2, '')",
            params![id.to_string(), title],
        )?;
    }
    Ok(())
}

fn update_item_on(conn: &Connection, item: &Item) -> Result<(), StoreError> {
    let changed = conn.execute(
        "UPDATE items SET \
             title = ?2, byline = ?3, site = ?4, medium = ?5, section_id = ?6, \
             est_minutes = ?7, total_minutes = ?8, state = ?9, priority = ?10, \
             progress = ?11, position_hint = ?12, total_pages = ?13, snoozed_until = ?14, \
             extraction_status = ?15, word_count = ?16, notes = ?17, \
             last_opened_at = ?18, started_at = ?19, finished_at = ?20, updated_at = ?21 \
             WHERE id = ?1",
        params![
            item.id.to_string(),
            item.title.clone(),
            item.byline.clone(),
            item.site.clone(),
            medium_str(item.medium),
            item.section_id.map(|s| s.to_string()),
            item.est_minutes,
            item.total_minutes,
            state_str(item.state),
            item.priority,
            item.progress,
            item.position_hint.clone(),
            item.total_pages,
            item.snoozed_until.map(ts_to_text),
            extraction_str(item.extraction_status),
            item.word_count,
            item.notes.clone(),
            item.last_opened_at.map(ts_to_text),
            item.started_at.map(ts_to_text),
            item.finished_at.map(ts_to_text),
            ts_to_text(item.updated_at),
        ],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound);
    }

    // Keep the full-text title in sync. If content extraction has not run
    // yet there is no FTS row, so a fresh one carrying an empty body is inserted.
    sync_fts_title_on(conn, item.id, &item.title)?;

    Ok(())
}

fn complete_item_on(conn: &Connection, id: ItemId, now: OffsetDateTime) -> Result<(), StoreError> {
    let mut item = get_item_on(conn, id)?.ok_or(StoreError::NotFound)?;
    apply(&mut item, ItemEvent::Complete, now)?;

    let changed = conn.execute(
        "UPDATE items SET state = ?2, finished_at = ?3, updated_at = MAX(updated_at, ?3) \
         WHERE id = ?1",
        params![id.to_string(), state_str(item.state), ts_to_text(now)],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

fn snooze_item_on(
    conn: &Connection,
    id: ItemId,
    until: OffsetDateTime,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    let item = get_item_on(conn, id)?.ok_or(StoreError::NotFound)?;
    if !matches!(item.state, ItemState::Queued | ItemState::Reading) {
        return Err(StoreError::SnoozeNotAllowed(item.state));
    }

    let changed = conn.execute(
        "UPDATE items SET snoozed_until = ?2, updated_at = MAX(updated_at, ?3) WHERE id = ?1",
        params![id.to_string(), ts_to_text(until), ts_to_text(now)],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

fn open_item_on(conn: &Connection, id: ItemId, now: OffsetDateTime) -> Result<Item, StoreError> {
    let mut item = get_item_on(conn, id)?.ok_or(StoreError::NotFound)?;
    match item.state {
        ItemState::Queued => {
            apply(&mut item, ItemEvent::Open, now)?;
        }
        ItemState::Reading => {
            item.last_opened_at = Some(now);
            item.updated_at = now;
        }
        state => return Err(StoreError::OpenNotAllowed(state)),
    }

    let changed = conn.execute(
        "UPDATE items SET state = ?2, \
         last_opened_at = MAX(COALESCE(last_opened_at, ?3), ?3), \
         started_at = ?4, updated_at = MAX(updated_at, ?5) WHERE id = ?1",
        params![
            id.to_string(),
            state_str(item.state),
            ts_to_text(now),
            item.started_at.map(ts_to_text),
            ts_to_text(now),
        ],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound);
    }

    get_item_on(conn, id)?.ok_or(StoreError::NotFound)
}

fn set_progress_on(
    conn: &Connection,
    id: ItemId,
    fraction: f64,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    if !fraction.is_finite() {
        return Err(StoreError::InvalidProgress);
    }
    let item = get_item_on(conn, id)?.ok_or(StoreError::NotFound)?;
    if item.state != ItemState::Reading {
        return Err(StoreError::ProgressNotAllowed(item.state));
    }

    let changed = conn.execute(
        "UPDATE items SET progress = ?2, updated_at = MAX(updated_at, ?3) WHERE id = ?1",
        params![id.to_string(), fraction.clamp(0.0, 1.0), ts_to_text(now)],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

impl Store {
    /// List a section's reading and queued items in lane order.
    ///
    /// Reading items come first, newest `last_opened_at` first (NULLs last),
    /// then queued items with known estimates by `priority`, then queued items
    /// with unknown estimates by `priority`, with `id` as the final tie-break.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn lane_items(&self, section: SectionId) -> Result<Vec<Item>, StoreError> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, url, title, byline, site, medium, section_id, est_minutes, \
                 total_minutes, state, priority, progress, position_hint, total_pages, \
                 snoozed_until, extraction_status, word_count, notes, added_at, \
                 last_opened_at, started_at, finished_at, updated_at \
                 FROM items \
                 WHERE section_id = ?1 AND state IN ('reading', 'queued') \
                 ORDER BY \
                     (state != 'reading'), \
                     (state != 'reading' AND est_minutes IS NULL), \
                     (CASE WHEN state = 'reading' THEN last_opened_at END) DESC, \
                     (CASE WHEN state = 'queued' THEN priority END), \
                     id",
            )?;
            let rows = stmt.query_map([section.to_string()], item_from_row)?;
            rows.collect()
        })
    }

    /// Rewrite a section's queued priorities to `1.0..n` in current lane order.
    ///
    /// Only `queued` items are touched; reading items keep their priority value
    /// (they sort by `last_opened_at`). The rewrite happens in one transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query or updates fail.
    #[allow(clippy::significant_drop_tightening)]
    pub fn renumber_lane(&self, section: SectionId) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        renumber_lane_on(&tx, section)?;
        tx.commit()?;
        Ok(())
    }
}

pub fn append_priority(conn: &Connection, section: SectionId) -> Result<f64, StoreError> {
    let tail = || {
        conn.query_row(
            "SELECT MAX(priority) FROM items WHERE section_id = ?1 AND state = 'queued'",
            [section.to_string()],
            |row| row.get(0),
        )
    };
    if let Ok(priority) = priority_between(tail()?, None) {
        return Ok(priority);
    }
    renumber_lane_on(conn, section)?;
    priority_between(tail()?, None).map_err(|_| StoreError::PriorityExhausted)
}

fn renumber_lane_on(conn: &Connection, section: SectionId) -> Result<(), StoreError> {
    let ids = {
        let mut stmt = conn.prepare(
            "SELECT id FROM items \
                 WHERE section_id = ?1 AND state = 'queued' \
                 ORDER BY (est_minutes IS NULL), priority, id",
        )?;
        let ids = stmt.query_map([section.to_string()], |row| row.get::<_, String>(0))?;
        ids.collect::<Result<Vec<String>, _>>()?
    };

    for (id, priority) in ids.iter().zip(lestuds_core::rebalance(ids.len())) {
        conn.execute(
            "UPDATE items SET priority = ?1 WHERE id = ?2",
            params![priority, id],
        )?;
    }

    Ok(())
}

pub fn get_item_on(conn: &Connection, id: ItemId) -> rusqlite::Result<Option<Item>> {
    conn.query_row(
        &format!("SELECT {ITEM_COLS} FROM items WHERE id = ?1"),
        [id.to_string()],
        item_from_row,
    )
    .optional()
}

fn resolve_item_id_on(conn: &Connection, input: &str) -> Result<ItemId, StoreError> {
    if let Ok(id) = ItemId::from_str(input) {
        return Ok(id);
    }
    if input.is_empty() || !input.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return Err(StoreError::InvalidItemId);
    }

    // Normalize a compact prefix to the hyphenated form stored in SQLite.
    let input = input.to_ascii_lowercase();
    let mut prefix = String::new();
    for (index, ch) in input.chars().filter(|ch| *ch != '-').enumerate() {
        if matches!(index, 8 | 12 | 16 | 20) {
            prefix.push('-');
        }
        prefix.push(ch);
    }
    if input.ends_with('-') && matches!(prefix.len(), 8 | 13 | 18 | 23) {
        prefix.push('-');
    }
    if prefix.is_empty() || prefix.len() >= 36 || (input.contains('-') && input != prefix) {
        return Err(StoreError::InvalidItemId);
    }
    let mut stmt = conn.prepare("SELECT id FROM items WHERE id GLOB ?1 LIMIT 2")?;
    let mut rows = stmt.query([format!("{prefix}*")])?;
    let first: String = rows.next()?.ok_or(StoreError::NotFound)?.get(0)?;
    if rows.next()?.is_some() {
        return Err(StoreError::AmbiguousItemId);
    }
    ItemId::from_str(&first).map_err(|e| StoreError::Sqlite(id_error(e)))
}

/// Look up the id of the item with this `url_key`, if any.
pub fn find_id_by_url_key(
    conn: &rusqlite::Connection,
    key: &str,
) -> Result<Option<ItemId>, StoreError> {
    conn.query_row("SELECT id FROM items WHERE url_key = ?1", [key], |row| {
        row.get::<_, String>(0)
    })
    .optional()
    .map_err(StoreError::from)?
    .map(|id| ItemId::from_str(&id))
    .transpose()
    .map_err(|e| {
        StoreError::Sqlite(rusqlite::Error::FromSqlConversionFailure(
            0,
            Type::Text,
            Box::new(e),
        ))
    })
}

/// Render a timestamp as canonical UTC RFC 3339 with fixed nanosecond precision.
///
/// The fixed nine fractional digits (and the `Z` suffix) make the string sort
/// chronologically under SQLite's byte-wise TEXT comparison, which is what the
/// keyset pagination relies on.
pub fn ts_to_text(ts: OffsetDateTime) -> String {
    let ts = ts.to_offset(UtcOffset::UTC);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:09}Z",
        ts.year(),
        u8::from(ts.month()),
        ts.day(),
        ts.hour(),
        ts.minute(),
        ts.second(),
        ts.nanosecond(),
    )
}

/// Parse a stored timestamp back into an [`OffsetDateTime`].
///
/// # Errors
///
/// Returns an error if the text is not a valid RFC 3339 timestamp.
pub fn ts_from_text(s: &str) -> rusqlite::Result<OffsetDateTime> {
    OffsetDateTime::parse(s, &Rfc3339)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(e)))
}

fn parse_opt_ts(s: Option<String>) -> rusqlite::Result<Option<OffsetDateTime>> {
    s.map(|v| ts_from_text(&v)).transpose()
}

fn item_from_row(row: &Row<'_>) -> rusqlite::Result<Item> {
    let id: String = row.get("id")?;
    let section_id: Option<String> = row.get("section_id")?;
    let medium: String = row.get("medium")?;
    let state: String = row.get("state")?;
    let snoozed_until: Option<String> = row.get("snoozed_until")?;
    let extraction_status: String = row.get("extraction_status")?;
    let added_at: String = row.get("added_at")?;
    let last_opened_at: Option<String> = row.get("last_opened_at")?;
    let started_at: Option<String> = row.get("started_at")?;
    let finished_at: Option<String> = row.get("finished_at")?;
    let updated_at: String = row.get("updated_at")?;

    let id = ItemId::from_str(&id).map_err(id_error)?;
    let section_id = section_id
        .map(|s| SectionId::from_str(&s).map_err(id_error))
        .transpose()?;

    Ok(Item {
        id,
        url: row.get("url")?,
        title: row.get("title")?,
        byline: row.get("byline")?,
        site: row.get("site")?,
        medium: parse_medium(&medium)?,
        section_id,
        est_minutes: row.get("est_minutes")?,
        total_minutes: row.get("total_minutes")?,
        state: parse_state(&state)?,
        priority: row.get("priority")?,
        progress: row.get("progress")?,
        position_hint: row.get("position_hint")?,
        total_pages: row.get("total_pages")?,
        snoozed_until: parse_opt_ts(snoozed_until)?,
        extraction_status: parse_extraction(&extraction_status)?,
        word_count: row.get("word_count")?,
        notes: row.get("notes")?,
        added_at: ts_from_text(&added_at)?,
        last_opened_at: parse_opt_ts(last_opened_at)?,
        started_at: parse_opt_ts(started_at)?,
        finished_at: parse_opt_ts(finished_at)?,
        updated_at: ts_from_text(&updated_at)?,
    })
}

fn id_error(e: impl std::error::Error + Send + Sync + 'static) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(e))
}

fn unknown_enum(column: &str, value: &str) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(
        0,
        Type::Text,
        format!("unknown {column} {value:?}").into(),
    )
}

pub fn parse_medium(s: &str) -> rusqlite::Result<Medium> {
    match s {
        "article" => Ok(Medium::Article),
        "paper" => Ok(Medium::Paper),
        "video" => Ok(Medium::Video),
        "book" => Ok(Medium::Book),
        "project" => Ok(Medium::Project),
        other => Err(unknown_enum("medium", other)),
    }
}

fn parse_state(s: &str) -> rusqlite::Result<ItemState> {
    match s {
        "inbox" => Ok(ItemState::Inbox),
        "queued" => Ok(ItemState::Queued),
        "reading" => Ok(ItemState::Reading),
        "done" => Ok(ItemState::Done),
        "archived" => Ok(ItemState::Archived),
        other => Err(unknown_enum("state", other)),
    }
}

fn parse_extraction(s: &str) -> rusqlite::Result<ExtractionStatus> {
    match s {
        "pending" => Ok(ExtractionStatus::Pending),
        "ok" => Ok(ExtractionStatus::Ok),
        "failed" => Ok(ExtractionStatus::Failed),
        "manual" => Ok(ExtractionStatus::Manual),
        other => Err(unknown_enum("extraction_status", other)),
    }
}

const fn medium_str(medium: Medium) -> &'static str {
    match medium {
        Medium::Article => "article",
        Medium::Paper => "paper",
        Medium::Video => "video",
        Medium::Book => "book",
        Medium::Project => "project",
    }
}

const fn state_str(state: ItemState) -> &'static str {
    match state {
        ItemState::Inbox => "inbox",
        ItemState::Queued => "queued",
        ItemState::Reading => "reading",
        ItemState::Done => "done",
        ItemState::Archived => "archived",
    }
}

const fn extraction_str(status: ExtractionStatus) -> &'static str {
    match status {
        ExtractionStatus::Pending => "pending",
        ExtractionStatus::Ok => "ok",
        ExtractionStatus::Failed => "failed",
        ExtractionStatus::Manual => "manual",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    #[test]
    fn enum_decoders_reject_unknown_strings() {
        // Unknown enum strings must yield an error, never panic: the store's
        // CHECK constraints normally prevent them, but the decoder is still
        // written defensively.
        assert!(parse_medium("podcast").is_err());
        assert!(parse_state("queued-forever").is_err());
        assert!(parse_extraction("half-done").is_err());
    }

    #[test]
    fn row_decoding_rejects_unknown_medium() {
        // A hand-rolled table without CHECK constraints lets us store an
        // unknown medium and prove `item_from_row` errors rather than panics.
        let conn = Connection::open_in_memory().expect("in-memory");
        conn.execute_batch(
            "CREATE TABLE t (id TEXT, url TEXT, title TEXT, byline TEXT, site TEXT, medium TEXT, \
             section_id TEXT, est_minutes INTEGER, total_minutes INTEGER, state TEXT, priority REAL, \
             progress REAL, position_hint TEXT, total_pages INTEGER, snoozed_until TEXT, \
             extraction_status TEXT, word_count INTEGER, notes TEXT, added_at TEXT, \
             last_opened_at TEXT, started_at TEXT, finished_at TEXT, updated_at TEXT);",
        )
        .expect("create table");
        conn.execute(
            "INSERT INTO t (id, title, medium, state, priority, progress, extraction_status, \
             added_at, updated_at) \
             VALUES ('00000000-0000-0000-0000-000000000000', 'x', 'podcast', 'inbox', 1.0, 0.0, \
             'pending', '2024-01-01T00:00:00.000000000Z', '2024-01-01T00:00:00.000000000Z')",
            [],
        )
        .expect("insert row");

        let result = conn.query_row(&format!("SELECT {ITEM_COLS} FROM t"), [], item_from_row);
        assert!(result.is_err());
    }
}
