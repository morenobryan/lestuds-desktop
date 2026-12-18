//! Typed persistence, filtering and pagination over the `items` table.

use std::collections::HashMap;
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

use crate::content::{store_preview_on, ExtractionWrite};
use crate::error::StoreError;
use crate::jobs::{enqueue_job_on, recover_extraction, JobKind, DEAD_RUN_AFTER};
use crate::sections::{ensure_section_flagged_on, ensure_section_on};
use crate::{lock, lock_reader, Store};

/// Default page size when a caller does not specify one.
const DEFAULT_LIMIT: u32 = 100;

/// Upper bound on a page size; anything larger is clamped down to this.
const MAX_LIMIT: u32 = 500;

/// Upper bound on a manual position hint, in Unicode scalar values.
///
/// Hints are short display strings ("12:30", "p. 42", "§3"), so a bounded
/// column keeps detail-screen edits from becoming an unbounded note field.
pub const MAX_POSITION_HINT_CHARS: usize = 200;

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

/// What filing an inbox item changed, kept so the filing can be undone.
#[derive(Debug, Clone, PartialEq)]
pub struct FiledItem {
    /// The item.
    pub id: ItemId,
    /// The lane it was filed into; the undo applies only while it is still there.
    pub section_id: SectionId,
    /// Its lane before filing (inbox items normally have none).
    pub prior_section_id: Option<SectionId>,
    /// Its estimate before filing.
    pub prior_est_minutes: Option<u32>,
    /// Its priority before filing.
    pub prior_priority: f64,
    /// The estimate filing left; the undo restores the prior one only if unchanged.
    pub filed_est_minutes: Option<u32>,
    /// The priority filing left; the undo restores the prior one only if unchanged.
    pub filed_priority: f64,
    /// Its last-opened instant when filed; an item opened since is left alone.
    pub filed_last_opened_at: Option<OffsetDateTime>,
}

impl FiledItem {
    const fn capture(item: &Item, section: SectionId) -> Self {
        Self {
            id: item.id,
            section_id: section,
            prior_section_id: item.section_id,
            prior_est_minutes: item.est_minutes,
            prior_priority: item.priority,
            filed_est_minutes: item.est_minutes,
            filed_priority: item.priority,
            filed_last_opened_at: item.last_opened_at,
        }
    }

    /// Record the estimate and priority filing wrote.
    const fn filed_as(mut self, item: &Item) -> Self {
        self.filed_est_minutes = item.est_minutes;
        self.filed_priority = item.priority;
        self
    }
}

/// How an insert should treat duplicates, lane ordering and named sections.
#[derive(Clone, Copy)]
struct InsertOptions<'a> {
    /// Captures append at the end of their estimate group and enqueue extraction.
    capture: bool,
    /// Re-arm a duplicate's extraction when it has no live job.
    recover_duplicate: bool,
    /// When set, find or create the section inside this transaction.
    named_section: Option<(&'a str, &'a dyn IdGen)>,
    /// The request instant, used for the extraction job and section creation.
    now: OffsetDateTime,
    /// Previewed content stored with the item instead of queueing extraction.
    content: Option<&'a ExtractionWrite>,
}

/// The internal result of an insert, including a section created in the same
/// transaction.
struct InsertResult {
    outcome: InsertOutcome,
    section: Option<Section>,
    section_created: bool,
    /// The priority the inserted row was given (the item's own on a duplicate).
    priority: f64,
}

/// What one capture insert wrote, read from the insert itself rather than from a
/// later query, so a concurrent edit cannot leak into an undo baseline.
#[derive(Debug, Clone)]
pub struct CaptureReceipt {
    /// Whether a row was created or an existing item matched.
    pub outcome: InsertOutcome,
    /// The named section the capture filed into, when one was requested.
    pub section: Option<Section>,
    /// Whether this capture created that section.
    pub section_created: bool,
    /// The priority the new row was given.
    pub priority: f64,
}

impl From<InsertResult> for CaptureReceipt {
    fn from(result: InsertResult) -> Self {
        Self {
            outcome: result.outcome,
            section: result.section,
            section_created: result.section_created,
            priority: result.priority,
        }
    }
}

/// What the Add sheet saves: the item, plus the content a preview already fetched.
#[derive(Debug, Clone)]
pub struct NewCapture {
    /// The item to create (title, notes, medium, lane and length already set).
    pub item: Item,
    /// Previewed content, stored with the item for an article or paper link.
    pub content: Option<ExtractionWrite>,
    /// Re-arm a duplicate's extraction when it has no live job.
    pub recover_duplicate: bool,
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

/// Which way [`Store::move_item`] moves a queued item within its lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveDirection {
    /// Move the item one place towards the lane head.
    Up,
    /// Move the item one place towards the end of its estimate group.
    Down,
}

/// What [`Store::move_item`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveOutcome {
    /// The item moved; a new fractional priority was written.
    Moved,
    /// The item is already at the requested end of its estimate group.
    AtLaneEdge,
    /// The neighbour is in the other estimate group.
    ///
    /// Queued display groups known estimates before unknown ones, so a priority
    /// change could not alter the order: nothing was written. Callers can show
    /// this as a notice instead of a silent no-op.
    EstimateGroupBoundary,
}

/// One queued row in lane order, with the group that governs its position.
struct LaneEntry {
    id: ItemId,
    priority: f64,
    /// Whether the row has a known estimate and therefore leads the lane.
    known_estimate: bool,
}

/// What [`move_item_on`] should write, if anything.
enum MovePlan {
    /// Write this priority.
    Write(f64),
    /// The move would leave the lane.
    AtEdge,
    /// The neighbour belongs to the other estimate group.
    Boundary,
}

/// The priority bounds around the slot a move targets.
struct TargetSlot {
    prev: Option<f64>,
    next: Option<f64>,
    /// The target slot's index in the lane.
    index: usize,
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
                content: None,
            },
        )?;
        Ok(result.outcome)
    }

    /// Save a capture at the end of its queued estimate group (if applicable) and enqueue extraction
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
        self.capture_receipt(item, recover_duplicate)
            .map(|receipt| receipt.outcome)
    }

    /// [`Store::insert_capture`], returning what the insert itself wrote.
    ///
    /// # Errors
    ///
    /// Returns a store error if validation, allocation or any database write fails.
    pub fn capture_receipt(
        &self,
        item: &Item,
        recover_duplicate: bool,
    ) -> Result<CaptureReceipt, StoreError> {
        let result = self.insert_with_options(
            item,
            InsertOptions {
                capture: true,
                recover_duplicate,
                named_section: None,
                now: item.added_at,
                content: None,
            },
        )?;
        Ok(result.into())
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
        self.capture_receipt_in_named_section(item, section_name, recover_duplicate, ids, now)
            .map(|receipt| (receipt.outcome, receipt.section))
    }

    /// [`Store::insert_capture_in_named_section`], returning what the insert wrote,
    /// including whether it created the section.
    ///
    /// # Errors
    ///
    /// Returns a store error if validation, allocation or any database write fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn capture_receipt_in_named_section(
        &self,
        item: &Item,
        section_name: &str,
        recover_duplicate: bool,
        ids: &dyn IdGen,
        now: OffsetDateTime,
    ) -> Result<CaptureReceipt, StoreError> {
        let result = self.insert_with_options(
            item,
            InsertOptions {
                capture: true,
                recover_duplicate,
                named_section: Some((section_name, ids)),
                now,
                content: None,
            },
        )?;
        Ok(result.into())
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
                    section_created: false,
                    priority: item.priority,
                });
            }
        }

        // Only a transaction that has passed the duplicate check may create a
        // section. If this fails, the transaction is dropped without committing.
        let mut item = item.clone();
        let content = options.content.filter(|_| {
            item.url.is_some() && matches!(item.medium, Medium::Article | Medium::Paper)
        });
        if let Some(write) = content {
            item.extraction_status = ExtractionStatus::Ok;
            item.word_count = Some(write.content.word_count);
            item.total_minutes = Some(write.est_minutes);
            item.est_minutes = item.est_minutes.or(Some(write.est_minutes));
            item.byline = write.byline.clone().or(item.byline);
            item.site = write.site.clone().or(item.site);
        }
        let mut section_created = false;
        let section = if let Some((section_name, ids)) = options.named_section {
            let (section, created) = ensure_section_flagged_on(&tx, section_name, ids)?;
            section_created = created;
            item.section_id = Some(section.id);
            if item.state == ItemState::Inbox {
                item.state = ItemState::Queued;
            }
            Some(section)
        } else {
            None
        };

        let priority = match (options.capture, item.state, item.section_id) {
            (true, ItemState::Queued, Some(section)) => {
                append_priority(&tx, section, item.est_minutes)?
            }
            _ => item.priority,
        };

        insert_item_row_on(
            &tx,
            &item,
            canonical.as_ref(),
            priority,
            options.capture && content.is_none(),
            options.now,
        )?;
        if let Some(write) = content {
            store_preview_on(&tx, &item, write)?;
        }

        tx.commit()?;
        Ok(InsertResult {
            outcome: InsertOutcome::Created,
            section,
            section_created,
            priority,
        })
    }

    /// Create an item from the Add sheet in one transaction.
    ///
    /// Article and paper links with previewed `content` are stored with it (extraction
    /// `ok`, nothing queued), so the page is not fetched twice; anything else queues
    /// extraction as a capture does. A canonical-URL duplicate returns the existing id
    /// and writes nothing (re-arming its extraction when `recover_duplicate`).
    ///
    /// # Errors
    ///
    /// Returns a store error if validation, allocation or any database write fails.
    pub fn create_item(&self, new: &NewCapture) -> Result<CaptureReceipt, StoreError> {
        let result = self.insert_with_options(
            &new.item,
            InsertOptions {
                capture: true,
                recover_duplicate: new.recover_duplicate,
                named_section: None,
                now: new.item.added_at,
                content: new.content.as_ref(),
            },
        )?;
        Ok(result.into())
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

    /// Extraction status and pending-retry flag for many items in one pass.
    ///
    /// Equivalent to calling [`Store::extraction_state`] per id, except that unknown
    /// ids are simply absent from the map instead of being an error.
    ///
    /// # Errors
    ///
    /// Returns a database error if a query fails.
    pub fn extraction_states(
        &self,
        ids: &[ItemId],
    ) -> Result<HashMap<ItemId, (ExtractionStatus, bool)>, StoreError> {
        // Stay well under SQLite's bound-variable limit.
        const CHUNK: usize = 500;
        let mut states = HashMap::with_capacity(ids.len());
        self.with_reader_store(|conn| {
            for chunk in ids.chunks(CHUNK) {
                let placeholders = vec!["?"; chunk.len()].join(", ");
                let sql = format!(
                    "SELECT id, extraction_status, extraction_status = 'pending' AND EXISTS (\
                         SELECT 1 FROM jobs WHERE item_id = items.id AND kind = 'extract' \
                         AND attempts > 0 AND run_after != ?) FROM items \
                         WHERE id IN ({placeholders})"
                );
                let mut values: Vec<Value> = Vec::with_capacity(chunk.len() + 1);
                values.push(Value::Text(DEAD_RUN_AFTER.to_string()));
                values.extend(chunk.iter().map(|id| Value::Text(id.to_string())));
                let mut stmt = conn.prepare_cached(&sql)?;
                let rows = stmt.query_map(params_from_iter(values.iter()), |row| {
                    let id = ItemId::from_str(&row.get::<_, String>(0)?).map_err(id_error)?;
                    Ok((
                        id,
                        (parse_extraction(&row.get::<_, String>(1)?)?, row.get(2)?),
                    ))
                })?;
                for row in rows {
                    let (id, state) = row?;
                    states.insert(id, state);
                }
            }
            Ok(())
        })?;
        Ok(states)
    }

    /// Move an inbox item to the end of the section's estimate group (or, for
    /// an unestimated item, to the end of the section's unknown-estimate
    /// group). The id may be a full UUID or an unambiguous UUID prefix.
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
        let (filed, section) = self.triage_item_filed(id, section_name, est_minutes, ids, now)?;
        Ok((filed.id, section))
    }

    /// Like [`Store::triage_item`], also returning what filing changed so it can be
    /// undone with [`Store::undo_triage`].
    ///
    /// # Errors
    ///
    /// Same as [`Store::triage_item`].
    #[allow(clippy::significant_drop_tightening)]
    pub fn triage_item_filed(
        &self,
        id: &str,
        section_name: &str,
        est_minutes: Option<u32>,
        ids: &dyn IdGen,
        now: OffsetDateTime,
    ) -> Result<(FiledItem, Section), StoreError> {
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
        let filed = FiledItem::capture(&item, section.id);
        item.section_id = Some(section.id);
        item.est_minutes = est_minutes.or(item.est_minutes);
        apply(&mut item, ItemEvent::Triage, now)?;
        item.priority = append_priority(&tx, section.id, item.est_minutes)?;
        update_item_on(&tx, &item)?;
        let filed = filed.filed_as(&item);
        tx.commit()?;
        Ok((filed, section))
    }

    /// File several inbox items into one lane in a single transaction.
    ///
    /// The section is found or created once, then each item is triaged in the
    /// given order. Each item lands at the end of its own estimate group (known
    /// estimates lead the display, so a mixed batch can end up split between
    /// the two groups while keeping the input order inside each group).
    /// The whole batch is atomic: a missing or non-inbox item rolls back every
    /// write from the batch, including a newly created section.
    ///
    /// The returned section is the lane that was filed into. The store crate
    /// can load and save `config.json` but does not own the shared `ConfigLock`
    /// that guards the live configuration, so the caller records the last-used
    /// lane under that lock (as the API's `update_config` does for
    /// [`Store::triage_item`]): set `config.default_section_id =
    /// Some(section.id)` after a successful batch.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::EmptyBatch`] for an empty slice,
    /// [`StoreError::NotFound`] if an item is missing,
    /// [`StoreError::Transition`] if an item is not in the inbox,
    /// [`StoreError::InvalidSectionName`] if the name is blank after trimming,
    /// or [`StoreError::Sqlite`] if the transaction fails.
    // Keep the batch check, section creation and every item write in one write
    // transaction so a partial batch can never commit.
    #[allow(clippy::significant_drop_tightening)]
    pub fn triage_many(
        &self,
        item_ids: &[ItemId],
        section_name: &str,
        est_minutes: Option<u32>,
        ids: &dyn IdGen,
        now: OffsetDateTime,
    ) -> Result<(usize, Section), StoreError> {
        let (filed, section) =
            self.triage_many_filed(item_ids, section_name, est_minutes, ids, now)?;
        Ok((filed.len(), section))
    }

    /// Like [`Store::triage_many`], also returning what filing changed on each item
    /// so it can be undone with [`Store::undo_triage`].
    ///
    /// # Errors
    ///
    /// Same as [`Store::triage_many`].
    #[allow(clippy::significant_drop_tightening)]
    pub fn triage_many_filed(
        &self,
        item_ids: &[ItemId],
        section_name: &str,
        est_minutes: Option<u32>,
        ids: &dyn IdGen,
        now: OffsetDateTime,
    ) -> Result<(Vec<FiledItem>, Section), StoreError> {
        if item_ids.is_empty() {
            return Err(StoreError::EmptyBatch);
        }
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let result = triage_many_on(&tx, item_ids, section_name, est_minutes, ids, now)?;
        tx.commit()?;
        Ok(result)
    }

    /// Undo filing: return each item to the inbox, restoring the lane, estimate
    /// and priority filing replaced. A lane that filing created is kept.
    ///
    /// The core `ToInbox` transition is the authority for the state change. An
    /// item is restored only while it is still queued in the lane filing put it
    /// in, is not snoozed, and has not been opened since; one that was opened,
    /// finished, moved or snoozed since is left alone. The estimate and priority
    /// are put back only while they still hold the values filing wrote, so an
    /// estimate from extraction or a reorder made since survives. The prior
    /// section is restored as captured (the exact pre-filing row, normally none)
    /// rather than cleared as `ToInbox` alone would; that is intended. Only
    /// `state`, `section_id`, `est_minutes`, `priority`, `snoozed_until` and
    /// `updated_at` are written, so concurrent edits to other fields survive.
    /// Returns how many items were restored.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::UndoUnavailable`] if no item still matches, or
    /// [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn undo_triage(
        &self,
        filed: &[FiledItem],
        now: OffsetDateTime,
    ) -> Result<usize, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut restored = 0usize;
        for entry in filed {
            let Some(mut item) = get_item_on(&tx, entry.id)? else {
                continue;
            };
            if item.state != ItemState::Queued
                || item.section_id != Some(entry.section_id)
                || item.snoozed_until.is_some()
                || item.last_opened_at.map(ts_to_text) != entry.filed_last_opened_at.map(ts_to_text)
            {
                continue;
            }
            let est = if item.est_minutes == entry.filed_est_minutes {
                entry.prior_est_minutes
            } else {
                item.est_minutes
            };
            let priority = if item.priority.to_bits() == entry.filed_priority.to_bits() {
                entry.prior_priority
            } else {
                item.priority
            };
            apply(&mut item, ItemEvent::ToInbox, now)?;
            tx.execute(
                "UPDATE items SET state = ?2, section_id = ?3, est_minutes = ?4, \
                 priority = ?5, snoozed_until = NULL, updated_at = MAX(updated_at, ?6) \
                 WHERE id = ?1",
                params![
                    entry.id.to_string(),
                    state_str(item.state),
                    entry.prior_section_id.map(|id| id.to_string()),
                    est,
                    priority,
                    ts_to_text(now),
                ],
            )?;
            restored += 1;
        }
        if restored == 0 {
            return Err(StoreError::UndoUnavailable);
        }
        tx.commit()?;
        Ok(restored)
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
        self.complete_item_prior(id, now).map(|_| ())
    }

    /// Like [`Store::complete_item`], also returning the state the item had inside
    /// the same transaction, so an undo needs no separate (racy) read.
    ///
    /// # Errors
    ///
    /// Same as [`Store::complete_item`].
    #[allow(clippy::significant_drop_tightening)]
    pub fn complete_item_prior(
        &self,
        id: ItemId,
        now: OffsetDateTime,
    ) -> Result<ItemState, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let prior = complete_item_on(&tx, id, now)?;
        tx.commit()?;
        Ok(prior)
    }

    /// Bring a done or archived item back to the inbox, as re-adding its URL asks.
    ///
    /// Runs the core `ToInbox` transition in one immediate transaction and writes
    /// only `state`, `section_id`, `snoozed_until`, `finished_at` and `updated_at`,
    /// so notes, progress and extracted text survive. An item in any other state is
    /// left alone. Returns whether the item moved.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing, or
    /// [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn bring_back_to_inbox(&self, id: ItemId, now: OffsetDateTime) -> Result<bool, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut item = get_item_on(&tx, id)?.ok_or(StoreError::NotFound)?;
        if !matches!(item.state, ItemState::Done | ItemState::Archived) {
            return Ok(false);
        }
        apply(&mut item, ItemEvent::ToInbox, now)?;
        tx.execute(
            "UPDATE items SET state = ?2, section_id = NULL, snoozed_until = NULL, \
             finished_at = NULL, updated_at = MAX(updated_at, ?3) WHERE id = ?1",
            params![id.to_string(), state_str(item.state), ts_to_text(now)],
        )?;
        tx.commit()?;
        Ok(true)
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

    /// Like [`Store::snooze_item`], also returning the `snoozed_until` the item
    /// held inside the same transaction.
    ///
    /// # Errors
    ///
    /// Same as [`Store::snooze_item`].
    #[allow(clippy::significant_drop_tightening)]
    pub fn snooze_item_prior(
        &self,
        id: ItemId,
        until: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<Option<OffsetDateTime>, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let prior = snooze_item_on(&tx, id, until, now)?;
        tx.commit()?;
        Ok(prior)
    }

    /// Undo a completion: put a done item back where it was.
    ///
    /// The core `Reopen` transition (and `Open` when the item `was_reading`) is
    /// the authority for the state change. Only `state`, `finished_at` and
    /// `updated_at` are written: completion never touched `snoozed_until`,
    /// `last_opened_at` or `started_at`, so neither does its undo, and concurrent
    /// edits survive. The undo applies only while `finished_at` still holds the
    /// `expected` value the completion wrote.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing,
    /// [`StoreError::UndoUnavailable`] if it is no longer done or was completed
    /// again since, or [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn undo_complete(
        &self,
        id: ItemId,
        was_reading: bool,
        expected: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut item = get_item_on(&tx, id)?.ok_or(StoreError::NotFound)?;
        if item.state != ItemState::Done || item.finished_at != Some(expected) {
            return Err(StoreError::UndoUnavailable);
        }
        apply(&mut item, ItemEvent::Reopen, now)?;
        if was_reading {
            apply(&mut item, ItemEvent::Open, now)?;
        }
        tx.execute(
            "UPDATE items SET state = ?2, finished_at = NULL, \
             updated_at = MAX(updated_at, ?3) WHERE id = ?1",
            params![id.to_string(), state_str(item.state), ts_to_text(now)],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Undo a snooze: set `snoozed_until` back to `previous`, but only while it
    /// still holds the `expected` value the snooze wrote.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing,
    /// [`StoreError::UndoUnavailable`] if its snooze changed since, or
    /// [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn undo_snooze(
        &self,
        id: ItemId,
        previous: Option<OffsetDateTime>,
        expected: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = get_item_on(&tx, id)?.ok_or(StoreError::NotFound)?;
        if item.snoozed_until.map(ts_to_text) != Some(ts_to_text(expected)) {
            return Err(StoreError::UndoUnavailable);
        }
        tx.execute(
            "UPDATE items SET snoozed_until = ?2, updated_at = MAX(updated_at, ?3) \
             WHERE id = ?1",
            params![id.to_string(), previous.map(ts_to_text), ts_to_text(now)],
        )?;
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

    /// Set the progress a person reports by hand, such as a course's share completed.
    ///
    /// Unlike [`Store::set_progress`] (the reader's scroll position, reading items only),
    /// queued items may record progress too, without changing state. Only `progress` and
    /// `updated_at` are written.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidProgress`] if `fraction` is not finite,
    /// [`StoreError::NotFound`] if the item is missing,
    /// [`StoreError::ProgressNotAllowed`] unless it is queued or reading, or
    /// [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn set_manual_progress(
        &self,
        id: ItemId,
        fraction: f64,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        if !fraction.is_finite() {
            return Err(StoreError::InvalidProgress);
        }
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = get_item_on(&tx, id)?.ok_or(StoreError::NotFound)?;
        if !matches!(item.state, ItemState::Queued | ItemState::Reading) {
            return Err(StoreError::ProgressNotAllowed(item.state));
        }
        tx.execute(
            "UPDATE items SET progress = ?2, updated_at = MAX(updated_at, ?3) WHERE id = ?1",
            params![id.to_string(), fraction.clamp(0.0, 1.0), ts_to_text(now)],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Move a queued item one place up or down within its estimate group.
    ///
    /// The neighbour is found in the same order [`Store::lane_items`] uses:
    /// known estimates before unknown ones, then `priority`, then `id`. The
    /// move writes one fractional priority computed with
    /// [`lestuds_core::priority_between`]; when the gap between the neighbours
    /// cannot hold a value (exhaustion, or a duplicate-priority tie), the lane
    /// is renumbered once and the move retried.
    ///
    /// The result says what happened: [`MoveOutcome::Moved`] when a priority
    /// was written, [`MoveOutcome::AtLaneEdge`] at the end of the group, and
    /// [`MoveOutcome::EstimateGroupBoundary`] when the neighbour is in the
    /// other estimate group (a priority change could not reorder across the
    /// boundary, so nothing is written). Only `priority` is written, so titles,
    /// notes and timestamps written by another handle survive; no request
    /// instant is supplied, so `updated_at` is untouched. Reading items are
    /// pinned by `last_opened_at` and rejected, as are inbox, done and archived
    /// items.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing,
    /// [`StoreError::ReorderNotAllowed`] if it is not queued,
    /// [`StoreError::PriorityExhausted`] if the lane still has no allocatable
    /// priority after renumbering, or [`StoreError::Sqlite`] if the
    /// transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn move_item(
        &self,
        id: ItemId,
        direction: MoveDirection,
    ) -> Result<MoveOutcome, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let outcome = move_item_on(&tx, id, direction)?;
        tx.commit()?;
        Ok(outcome)
    }

    /// Record a book's current page and total, deriving its progress.
    ///
    /// This is the book path: video and paper detail screens set a manual
    /// `position_hint` through metadata instead. `page` may be `0` (not
    /// started) and must not exceed a positive `total_pages`.
    ///
    /// Only `progress`, `position_hint`, `total_pages` and `updated_at` are
    /// written, so another handle's edits to every other column survive;
    /// `updated_at` keeps whichever is later. `position_hint` is clobbered with
    /// the derived display string `p. <page> / <total>` (any manual hint is
    /// replaced) so bench rows and the detail screen agree on the same value.
    ///
    /// A done book may still correct its page count. Archived books are
    /// rejected: they are hidden from every view, so their progress no longer
    /// has a surface.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidPages`] when `total_pages` is zero or
    /// `page > total_pages`, [`StoreError::NotFound`] if the item is missing,
    /// [`StoreError::PagesNotAllowed`] if it is archived, or
    /// [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn set_pages(
        &self,
        id: ItemId,
        page: u32,
        total_pages: u32,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        set_pages_on(&tx, id, page, total_pages, now)?;
        tx.commit()?;
        Ok(())
    }

    /// Set or clear a video's or paper's manual position hint.
    ///
    /// This is the non-book path: books derive their hint from
    /// [`Store::set_pages`]. A hint is trimmed; an empty or whitespace-only
    /// value clears the column. A non-empty hint is limited to
    /// [`MAX_POSITION_HINT_CHARS`] scalar values and may not contain control
    /// characters. Only `position_hint` and `updated_at` are written, so edits
    /// to every other column survive, and `updated_at` keeps whichever is
    /// later.
    ///
    /// Inbox, queued and reading items may record a hint. Done items have
    /// finished their consumption and archived items are hidden from every
    /// view, so both are rejected.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidPositionHint`] for oversized or control
    /// text, [`StoreError::PositionHintNotAllowed`] for done or archived items,
    /// [`StoreError::NotFound`] if the item is missing, or
    /// [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn set_position_hint(
        &self,
        id: ItemId,
        hint: Option<&str>,
        now: OffsetDateTime,
    ) -> Result<Item, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = set_position_hint_on(&tx, id, hint, now)?;
        tx.commit()?;
        Ok(item)
    }

    /// Set or clear an item's plain-text notes.
    ///
    /// An empty or whitespace-only value stores NULL; any other text is kept
    /// exactly as given. The state check and the write share one immediate
    /// transaction, so a concurrent completion cannot slip between them. Only
    /// `notes` and `updated_at` are written (`updated_at` keeps whichever is
    /// later). Done and archived items are rejected.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing,
    /// [`StoreError::NotesNotAllowed`] for done or archived items, or
    /// [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn set_notes(
        &self,
        id: ItemId,
        notes: Option<&str>,
        now: OffsetDateTime,
    ) -> Result<Item, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = set_notes_on(&tx, id, notes, now)?;
        tx.commit()?;
        Ok(item)
    }

    /// Mark a video or paper consumed: reading with full progress, atomically.
    ///
    /// A queued item takes the core open transition first; a reading item only
    /// gains progress. The state check, the open and the progress write share
    /// one immediate transaction, so a failure can never leave a reading item
    /// without its progress.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing,
    /// [`StoreError::ProgressNotAllowed`] for inbox, done or archived items, or
    /// [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn mark_consumed(&self, id: ItemId, now: OffsetDateTime) -> Result<Item, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = get_item_on(&tx, id)?.ok_or(StoreError::NotFound)?;
        match item.state {
            ItemState::Queued => {
                open_item_on(&tx, id, now)?;
            }
            ItemState::Reading => {}
            state => return Err(StoreError::ProgressNotAllowed(state)),
        }
        set_progress_on(&tx, id, 1.0, now)?;
        let item = get_item_on(&tx, id)?.ok_or(StoreError::NotFound)?;
        tx.commit()?;
        Ok(item)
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
        self.with_reader_store(|conn| list_items_on(conn, f))
    }

    /// Every item in `state`, ordered like [`Store::list_items`] (`updated_at DESC, id DESC`).
    ///
    /// One query on one snapshot, with no paging.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn list_all_in_state(&self, state: ItemState) -> Result<Vec<Item>, StoreError> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare_cached(&format!(
                "SELECT {ITEM_COLS} FROM items WHERE state = ?1 \
                 ORDER BY updated_at DESC, id DESC"
            ))?;
            let rows = stmt.query_map([state_str(state)], item_from_row)?;
            rows.collect()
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
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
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

/// One keyset page of items on the caller's connection or read snapshot.
pub fn list_items_on(conn: &Connection, f: &ItemFilter) -> Result<Page, StoreError> {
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

    let mut stmt = conn.prepare_cached(&sql)?;
    let mut rows = stmt
        .query_map(params_from_iter(values.iter()), item_from_row)?
        .collect::<rusqlite::Result<Vec<Item>>>()?;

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
}

/// Write one fully-formed item row, its full-text seed and, when requested, an
/// extraction job, reusing the caller's transaction.
///
/// `priority` is passed separately because estimate-group tail allocation happens in the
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
    fts_replace_on(conn, &item.id.to_string(), &item.title, "")?;

    if enqueue_extract {
        enqueue_job_on(conn, JobKind::Extract, item.id, now)?;
    }
    Ok(())
}

/// Insert one item row with every column taken from `item` and an explicit
/// `url_key`, plus the empty full-text seed. Used to restore a deleted item.
pub fn insert_item_raw_on(
    conn: &Connection,
    item: &Item,
    url_key: Option<&str>,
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
            item.url,
            url_key,
            item.title,
            item.byline,
            item.site,
            medium_str(item.medium),
            item.section_id.map(|s| s.to_string()),
            item.est_minutes,
            item.total_minutes,
            state_str(item.state),
            item.priority,
            item.progress,
            item.position_hint,
            item.total_pages,
            item.snoozed_until.map(ts_to_text),
            extraction_str(item.extraction_status),
            item.word_count,
            item.notes,
            ts_to_text(item.added_at),
            item.last_opened_at.map(ts_to_text),
            item.started_at.map(ts_to_text),
            item.finished_at.map(ts_to_text),
            ts_to_text(item.updated_at),
        ],
    )?;
    fts_replace_on(conn, &item.id.to_string(), &item.title, "")?;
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
    let changed = conn.execute(FTS_SET_TITLE_SQL, params![title, id.to_string()])?;
    if changed == 0 {
        fts_replace_on(conn, &id.to_string(), title, "")?;
    }
    Ok(())
}

pub const FTS_SET_TITLE_SQL: &str = "UPDATE item_fts SET title = ?1 \
     WHERE rowid = (SELECT key FROM item_fts_map WHERE item_id = ?2)";
pub const FTS_INSERT_SQL: &str = "INSERT INTO item_fts (rowid, title, body) \
     SELECT key, ?2, ?3 FROM item_fts_map WHERE item_id = ?1";
pub const FTS_DELETE_SQL: &str =
    "DELETE FROM item_fts WHERE rowid = (SELECT key FROM item_fts_map WHERE item_id = ?1)";

/// Replace an item's full-text row. Every lookup is by the stable integer key in
/// `item_fts_map`, never a scan of `item_fts`.
pub fn fts_replace_on(
    conn: &Connection,
    item: &str,
    title: &str,
    body: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO item_fts_map (item_id) VALUES (?1)",
        [item],
    )?;
    fts_delete_on(conn, item)?;
    conn.execute(FTS_INSERT_SQL, params![item, title, body])?;
    Ok(())
}

/// Remove an item's full-text row (its map row goes with the item).
pub fn fts_delete_on(conn: &Connection, item: &str) -> rusqlite::Result<()> {
    conn.execute(FTS_DELETE_SQL, [item])?;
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

fn complete_item_on(
    conn: &Connection,
    id: ItemId,
    now: OffsetDateTime,
) -> Result<ItemState, StoreError> {
    let mut item = get_item_on(conn, id)?.ok_or(StoreError::NotFound)?;
    let prior = item.state;
    apply(&mut item, ItemEvent::Complete, now)?;

    let changed = conn.execute(
        "UPDATE items SET state = ?2, finished_at = ?3, updated_at = MAX(updated_at, ?3) \
         WHERE id = ?1",
        params![id.to_string(), state_str(item.state), ts_to_text(now)],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(prior)
}

fn snooze_item_on(
    conn: &Connection,
    id: ItemId,
    until: OffsetDateTime,
    now: OffsetDateTime,
) -> Result<Option<OffsetDateTime>, StoreError> {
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
    Ok(item.snoozed_until)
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

    let changed = conn
        .prepare_cached(
            "UPDATE items SET progress = ?2, updated_at = MAX(updated_at, ?3) WHERE id = ?1",
        )?
        .execute(params![
            id.to_string(),
            fraction.clamp(0.0, 1.0),
            ts_to_text(now)
        ])?;
    if changed == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

/// File every item in `item_ids` into the named lane, using the caller's
/// immediate transaction.
fn triage_many_on(
    conn: &Connection,
    item_ids: &[ItemId],
    section_name: &str,
    est_minutes: Option<u32>,
    ids: &dyn IdGen,
    now: OffsetDateTime,
) -> Result<(Vec<FiledItem>, Section), StoreError> {
    let section = ensure_section_on(conn, section_name, ids)?;
    let mut filed = Vec::with_capacity(item_ids.len());
    for id in item_ids {
        // Read each item fresh: a repeated id is caught as non-inbox after its
        // first write in this transaction.
        let mut item = get_item_on(conn, *id)?.ok_or(StoreError::NotFound)?;
        if item.state != ItemState::Inbox {
            return Err(TransitionError::Illegal {
                from: item.state,
                event: ItemEvent::Triage,
            }
            .into());
        }
        let entry = FiledItem::capture(&item, section.id);
        item.section_id = Some(section.id);
        item.est_minutes = est_minutes.or(item.est_minutes);
        apply(&mut item, ItemEvent::Triage, now)?;
        item.priority = append_priority(conn, section.id, item.est_minutes)?;
        update_item_on(conn, &item)?;
        filed.push(entry.filed_as(&item));
    }
    Ok((filed, section))
}

fn move_item_on(
    conn: &Connection,
    id: ItemId,
    direction: MoveDirection,
) -> Result<MoveOutcome, StoreError> {
    let item = get_item_on(conn, id)?.ok_or(StoreError::NotFound)?;
    if item.state != ItemState::Queued {
        return Err(StoreError::ReorderNotAllowed(item.state));
    }
    // The schema requires a section for every queued item; a row that breaks
    // that is corruption, not a user-facing state conflict.
    let Some(section) = item.section_id else {
        return Err(StoreError::Invariant("queued item has no section"));
    };

    match plan_move(conn, section, id, item.est_minutes.is_some(), direction)? {
        MovePlan::AtEdge => Ok(MoveOutcome::AtLaneEdge),
        MovePlan::Boundary => Ok(MoveOutcome::EstimateGroupBoundary),
        MovePlan::Write(priority) => {
            let changed = conn.execute(
                "UPDATE items SET priority = ?2 WHERE id = ?1 AND state = 'queued'",
                params![id.to_string(), priority],
            )?;
            if changed == 0 {
                return Err(StoreError::NotFound);
            }
            Ok(MoveOutcome::Moved)
        }
    }
}

/// Decide what a move would write, without writing it.
///
/// Renumbers the lane once when the neighbours leave no representable priority
/// and retries; renumbering preserves both estimate groups and their relative
/// order, so the boundary decision cannot change.
fn plan_move(
    conn: &Connection,
    section: SectionId,
    id: ItemId,
    known_estimate: bool,
    direction: MoveDirection,
) -> Result<MovePlan, StoreError> {
    let lane = queued_lane_on(conn, section)?;
    let Some(slot) = neighbour_bounds(&lane, id, direction) else {
        return Ok(MovePlan::AtEdge);
    };
    if lane.get(slot.index).map(|entry| entry.known_estimate) != Some(known_estimate) {
        return Ok(MovePlan::Boundary);
    }
    if let Ok(priority) = priority_between(slot.prev, slot.next) {
        return Ok(MovePlan::Write(priority));
    }

    renumber_lane_on(conn, section)?;
    let lane = queued_lane_on(conn, section)?;
    let Some(slot) = neighbour_bounds(&lane, id, direction) else {
        return Ok(MovePlan::AtEdge);
    };
    if lane.get(slot.index).map(|entry| entry.known_estimate) != Some(known_estimate) {
        return Ok(MovePlan::Boundary);
    }
    priority_between(slot.prev, slot.next)
        .map(MovePlan::Write)
        .map_err(|_| StoreError::PriorityExhausted)
}

/// The priority bounds around the slot `id` would move into.
///
/// `None` when the move would leave the lane.
fn neighbour_bounds(
    lane: &[LaneEntry],
    id: ItemId,
    direction: MoveDirection,
) -> Option<TargetSlot> {
    let index = lane.iter().position(|entry| entry.id == id)?;
    let target = match direction {
        MoveDirection::Up => index.checked_sub(1)?,
        MoveDirection::Down => index.checked_add(1)?,
    };
    let neighbour = lane.get(target)?.priority;
    let slot = match direction {
        MoveDirection::Up => {
            let prev = target
                .checked_sub(1)
                .and_then(|before| lane.get(before))
                .map(|entry| entry.priority);
            TargetSlot {
                prev,
                next: Some(neighbour),
                index: target,
            }
        }
        MoveDirection::Down => {
            let next = target
                .checked_add(1)
                .and_then(|after| lane.get(after))
                .map(|entry| entry.priority);
            TargetSlot {
                prev: Some(neighbour),
                next,
                index: target,
            }
        }
    };
    Some(slot)
}

fn set_pages_on(
    conn: &Connection,
    id: ItemId,
    page: u32,
    total_pages: u32,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    if total_pages == 0 || page > total_pages {
        return Err(StoreError::InvalidPages);
    }
    let item = get_item_on(conn, id)?.ok_or(StoreError::NotFound)?;
    if item.state == ItemState::Archived {
        return Err(StoreError::PagesNotAllowed(item.state));
    }

    let progress = f64::from(page) / f64::from(total_pages);
    let position_hint = format!("p. {page} / {total_pages}");
    let changed = conn.execute(
        "UPDATE items SET progress = ?2, position_hint = ?3, total_pages = ?4, \
         updated_at = MAX(updated_at, ?5) WHERE id = ?1",
        params![
            id.to_string(),
            progress,
            position_hint,
            total_pages,
            ts_to_text(now)
        ],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

/// Validate and write free-form notes on the caller's connection.
fn set_notes_on(
    conn: &Connection,
    id: ItemId,
    notes: Option<&str>,
    now: OffsetDateTime,
) -> Result<Item, StoreError> {
    let normalized = notes.filter(|text| !text.trim().is_empty());
    let item = get_item_on(conn, id)?.ok_or(StoreError::NotFound)?;
    if matches!(item.state, ItemState::Done | ItemState::Archived) {
        return Err(StoreError::NotesNotAllowed(item.state));
    }
    conn.execute(
        "UPDATE items SET notes = ?2, updated_at = MAX(updated_at, ?3) WHERE id = ?1",
        params![id.to_string(), normalized, ts_to_text(now)],
    )?;
    get_item_on(conn, id)?.ok_or(StoreError::NotFound)
}

/// Validate and write one manual position hint on the caller's connection.
fn set_position_hint_on(
    conn: &Connection,
    id: ItemId,
    hint: Option<&str>,
    now: OffsetDateTime,
) -> Result<Item, StoreError> {
    let normalized = hint.map(str::trim).filter(|hint| !hint.is_empty());
    if let Some(hint) = normalized {
        if hint.chars().count() > MAX_POSITION_HINT_CHARS || hint.chars().any(char::is_control) {
            return Err(StoreError::InvalidPositionHint);
        }
    }

    let item = get_item_on(conn, id)?.ok_or(StoreError::NotFound)?;
    if matches!(item.state, ItemState::Done | ItemState::Archived) {
        return Err(StoreError::PositionHintNotAllowed(item.state));
    }

    conn.execute(
        "UPDATE items SET position_hint = ?2, updated_at = MAX(updated_at, ?3) WHERE id = ?1",
        params![id.to_string(), normalized, ts_to_text(now)],
    )?;
    get_item_on(conn, id)?.ok_or(StoreError::NotFound)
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
            let mut stmt = conn.prepare_cached(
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

/// The priority that appends to the end of an item's estimate group.
///
/// Queued display groups known estimates before unknown ones, so "tail" is the
/// end of the group the new item will join, not the end of the whole lane: a
/// known-estimate item appended after a mixed lane still displays before the
/// unknown group. Every queued insert path (captures, freshness suggestions and
/// triage) uses this one definition.
pub fn append_priority(
    conn: &Connection,
    section: SectionId,
    est_minutes: Option<u32>,
) -> Result<f64, StoreError> {
    let tail = || {
        conn.prepare_cached(
            "SELECT MAX(priority) FROM items \
             WHERE section_id = ?1 AND state = 'queued' AND (est_minutes IS NULL) = ?2",
        )?
        .query_row(params![section.to_string(), est_minutes.is_none()], |row| {
            row.get(0)
        })
    };
    if let Ok(priority) = priority_between(tail()?, None) {
        return Ok(priority);
    }
    renumber_lane_on(conn, section)?;
    priority_between(tail()?, None).map_err(|_| StoreError::PriorityExhausted)
}

/// The lane's queued items in display order, with their priorities and groups.
///
/// This is the one ordering definition shared by renumbering and moving, so a
/// renumber can never shuffle the lane relative to what the UI shows: known
/// estimates first, then `priority`, then `id`.
fn queued_lane_on(conn: &Connection, section: SectionId) -> Result<Vec<LaneEntry>, StoreError> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, priority, (est_minutes IS NOT NULL) FROM items \
         WHERE section_id = ?1 AND state = 'queued' \
         ORDER BY (est_minutes IS NULL), priority, id",
    )?;
    let rows = stmt.query_map([section.to_string()], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, f64>(1)?,
            row.get::<_, bool>(2)?,
        ))
    })?;
    rows.map(|row| {
        let (id, priority, known_estimate) = row?;
        ItemId::from_str(&id)
            .map(|id| LaneEntry {
                id,
                priority,
                known_estimate,
            })
            .map_err(|e| StoreError::Sqlite(id_error(e)))
    })
    .collect()
}

fn renumber_lane_on(conn: &Connection, section: SectionId) -> Result<(), StoreError> {
    let lane = queued_lane_on(conn, section)?;
    for (entry, priority) in lane.iter().zip(lestuds_core::rebalance(lane.len())) {
        conn.execute(
            "UPDATE items SET priority = ?1 WHERE id = ?2",
            params![priority, entry.id.to_string()],
        )?;
    }
    Ok(())
}

pub fn get_item_on(conn: &Connection, id: ItemId) -> rusqlite::Result<Option<Item>> {
    conn.prepare_cached(&format!("SELECT {ITEM_COLS} FROM items WHERE id = ?1"))?
        .query_row([id.to_string()], item_from_row)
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
        "course" => Ok(Medium::Course),
        "podcast" => Ok(Medium::Podcast),
        other => Err(unknown_enum("medium", other)),
    }
}

pub fn parse_state(s: &str) -> rusqlite::Result<ItemState> {
    match s {
        "inbox" => Ok(ItemState::Inbox),
        "queued" => Ok(ItemState::Queued),
        "reading" => Ok(ItemState::Reading),
        "done" => Ok(ItemState::Done),
        "archived" => Ok(ItemState::Archived),
        other => Err(unknown_enum("state", other)),
    }
}

pub fn parse_extraction(s: &str) -> rusqlite::Result<ExtractionStatus> {
    match s {
        "pending" => Ok(ExtractionStatus::Pending),
        "ok" => Ok(ExtractionStatus::Ok),
        "failed" => Ok(ExtractionStatus::Failed),
        "manual" => Ok(ExtractionStatus::Manual),
        other => Err(unknown_enum("extraction_status", other)),
    }
}

pub const fn medium_str(medium: Medium) -> &'static str {
    match medium {
        Medium::Article => "article",
        Medium::Paper => "paper",
        Medium::Video => "video",
        Medium::Book => "book",
        Medium::Project => "project",
        Medium::Course => "course",
        Medium::Podcast => "podcast",
    }
}

pub const fn state_str(state: ItemState) -> &'static str {
    match state {
        ItemState::Inbox => "inbox",
        ItemState::Queued => "queued",
        ItemState::Reading => "reading",
        ItemState::Done => "done",
        ItemState::Archived => "archived",
    }
}

pub const fn extraction_str(status: ExtractionStatus) -> &'static str {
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
        assert!(parse_medium("radio").is_err());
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
             VALUES ('00000000-0000-0000-0000-000000000000', 'x', 'radio', 'inbox', 1.0, 0.0, \
             'pending', '2024-01-01T00:00:00.000000000Z', '2024-01-01T00:00:00.000000000Z')",
            [],
        )
        .expect("insert row");

        let result = conn.query_row(&format!("SELECT {ITEM_COLS} FROM t"), [], item_from_row);
        assert!(result.is_err());
    }
}
