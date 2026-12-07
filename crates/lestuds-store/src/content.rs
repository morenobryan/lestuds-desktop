//! Stored extracted content and full-text search over items.

use std::str::FromStr;

use lestuds_core::{ExtractionStatus, Item, ItemId, ItemState, JobId, SectionId};
use rusqlite::types::Type;
use rusqlite::{params, OptionalExtension, Row, Transaction, TransactionBehavior};
use serde::Serialize;
use time::{Duration, OffsetDateTime};

use crate::error::StoreError;
use crate::items::{get_item_on, insert_item_raw_on, ts_to_text};
use crate::{lock, Store};

/// Upper bound on the number of hits a search may return. Larger limits are
/// clamped down to this so a hostile caller cannot force an unbounded query.
const MAX_SEARCH_LIMIT: u32 = 500;

/// Stored extracted content for an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Content {
    /// The original, raw HTML as extracted from the source.
    pub html: String,
    /// The readable plain-text rendering, which is what gets indexed.
    pub text: String,
    /// The number of words in `text`.
    pub word_count: u32,
}

/// The content and metadata produced by one successful fetch and extraction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractionWrite {
    /// The item's source URL when the fetch started, before any redirects.
    pub source_url: String,
    /// The extracted content.
    pub content: Content,
    /// The extracted title, or empty when unavailable.
    pub title: String,
    /// The author, if extracted.
    pub byline: Option<String>,
    /// The site, if extracted.
    pub site: Option<String>,
    /// The estimated reading time in minutes.
    pub est_minutes: u32,
}

/// Private-use marker that opens a matched term in [`SearchHit::snippet`]. Unlike
/// `[`, it is stripped from indexed text (see [`searchable_body`]), so a snippet
/// splits unambiguously.
pub const HIT_START: char = '\u{E000}';
/// Private-use marker that closes a matched term in [`SearchHit::snippet`].
pub const HIT_END: char = '\u{E001}';

/// Render a snippet with its match markers as the plain `[term]` form the CLI and
/// the HTTP API have always printed.
#[must_use]
pub fn bracket_snippet(snippet: &str) -> String {
    snippet
        .chars()
        .map(|c| match c {
            HIT_START => '[',
            HIT_END => ']',
            other => other,
        })
        .collect()
}

/// One matching item returned by [`Store::search`].
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    /// The matching item.
    pub item_id: ItemId,
    /// The item's current title, read from `items` so it is never stale.
    pub title: String,
    /// A fragment of the body surrounding the match, with each matched term wrapped
    /// in [`HIT_START`] / [`HIT_END`]; see [`bracket_snippet`] for the plain form.
    pub snippet: String,
    /// Relevance score; higher is a better match (see [`Store::search`]).
    pub score: f64,
}

impl Store {
    /// Publish extracted content and complete the job in one immediate transaction.
    ///
    /// Only extraction-owned fields are updated, plus a placeholder title and an
    /// unset estimate. The search index uses the title persisted by this transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::ExtractionSourceChanged`] if the source no longer
    /// matches (including a deleted item), [`StoreError::ExtractionJobCancelled`]
    /// if the job disappeared, [`StoreError::NotFound`] if the job belongs to
    /// another item, or [`StoreError::Sqlite`] if a statement fails. No extraction
    /// changes are committed on error.
    #[allow(clippy::significant_drop_tightening)]
    pub fn finish_extraction(
        &self,
        job: JobId,
        item: ItemId,
        result: &ExtractionWrite,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let item = item.to_string();
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let was_placeholder: bool = tx
            .query_row(
                "SELECT title = '' OR title = url FROM items WHERE id = ?1 AND url = ?2",
                params![item, result.source_url],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(StoreError::ExtractionSourceChanged)?;
        let title: String = tx
            .query_row(
                "UPDATE items SET \
                     title = CASE WHEN ?3 != '' AND (title = '' OR title = url) THEN ?3 ELSE title END, \
                     byline = COALESCE(?4, byline), site = COALESCE(?5, site), \
                     est_minutes = CASE WHEN est_minutes IS NULL OR est_minutes = total_minutes \
                                        THEN ?6 ELSE est_minutes END, \
                     total_minutes = ?6, \
                     progress = CASE WHEN word_count > 0 AND ABS(?7 - word_count) * 4 > word_count \
                                     THEN 0 ELSE progress END, \
                     word_count = ?7, extraction_status = 'ok', updated_at = MAX(updated_at, ?8) \
                 WHERE id = ?1 AND url = ?2 RETURNING title",
                params![
                    item,
                    result.source_url,
                    result.title,
                    result.byline,
                    result.site,
                    result.est_minutes,
                    result.content.word_count,
                    ts_to_text(now),
                ],
                |row| row.get(0),
            )
            .optional()?
            .ok_or(StoreError::ExtractionSourceChanged)?;

        write_content_on(&tx, &item, &result.content)?;
        // Remember what extraction itself wrote as the title (nothing when it left
        // the title alone), so a capture undo can tell it from a user rename.
        let wrote_title = was_placeholder && !result.title.is_empty();
        tx.execute(
            "UPDATE item_content SET extracted_title = ?2 WHERE item_id = ?1",
            params![item, wrote_title.then_some(result.title.as_str())],
        )?;
        replace_search_on(&tx, &item, &title, &result.content.text)?;
        complete_item_job_on(&tx, job, &item)?;
        tx.commit()?;
        Ok(())
    }

    /// Complete a job without fetching for a manually consumed item.
    ///
    /// Only a currently pending video, book, project, course, or podcast is marked manual.
    /// The status update and job removal share one immediate transaction.
    /// If the item is now a pending article or paper, the same job is instead
    /// released with a short delay so it can be dispatched again.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::ExtractionJobCancelled`] if the job disappeared,
    /// [`StoreError::NotFound`] if the job belongs to another item, or
    /// [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn finish_manual_extraction(
        &self,
        job: JobId,
        item: ItemId,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        let item = item.to_string();
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let marked = tx.execute(
            "UPDATE items SET extraction_status = 'manual', updated_at = MAX(updated_at, ?2) \
             WHERE id = ?1 AND extraction_status = 'pending' \
               AND medium IN ('video', 'book', 'project', 'course', 'podcast')",
            params![item, ts_to_text(now)],
        )?;
        let pending_fetch = marked == 0
            && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM items WHERE id = ?1 \
                 AND extraction_status = 'pending' AND medium IN ('article', 'paper'))",
                [&item],
                |row| row.get::<_, bool>(0),
            )?;
        if pending_fetch {
            // Do not immediately reclaim work if the medium keeps changing.
            let job = job.to_string();
            let changed = tx.execute(
                "UPDATE jobs SET run_after = MAX(run_after, ?3), lease_until = NULL \
                 WHERE id = ?1 AND item_id = ?2",
                params![job, item, ts_to_text(now + Duration::seconds(1))],
            )?;
            require_job_change(&tx, &job, changed)?;
        } else {
            complete_item_job_on(&tx, job, &item)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Store extracted content for an item.
    ///
    /// Runs in one transaction: upserts the `item_content` row, sets
    /// `items.word_count`, and replaces the item's full-text row with
    /// `(item_id, current_title, text)` so a second write cannot leave stale
    /// body terms behind. `items.updated_at` is deliberately left untouched —
    /// the extractor worker owns that timestamp.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if any statement fails, including when the
    /// item does not exist (the `item_content` foreign key rejects the row).
    #[allow(clippy::significant_drop_tightening)]
    pub fn put_content(&self, item_id: ItemId, content: &Content) -> Result<(), StoreError> {
        let item = item_id.to_string();
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        write_content_on(&tx, &item, content)?;

        tx.execute(
            "UPDATE items SET word_count = ?1 WHERE id = ?2",
            params![content.word_count, item],
        )?;

        let title = tx.query_row("SELECT title FROM items WHERE id = ?1", [&item], |row| {
            row.get::<_, String>(0)
        })?;
        replace_search_on(&tx, &item, &title, &content.text)?;

        tx.commit()?;
        Ok(())
    }

    /// Return the stored content for an item, if any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn get_content(&self, item_id: ItemId) -> Result<Option<Content>, StoreError> {
        self.with_reader_store(|conn| content_on(conn, item_id))
    }

    /// Full-text search over item titles and extracted bodies.
    ///
    /// Every whitespace-separated token of `query` is quoted as an FTS5 phrase
    /// and joined with `AND`, so FTS operators in the input (`AND`, `OR`, `(`,
    /// `"`, `*`, …) are matched as literal text rather than interpreted. A query
    /// that still fails to parse is retried as a single quoted phrase, so an
    /// arbitrary user string can never surface a parse error.
    ///
    /// An empty or whitespace-only `query` returns no hits. Results are ordered
    /// best-first: `score` is `-bm25(item_fts)`, negated so that a larger score
    /// is a better match. At most `limit` hits are returned.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails for a reason other than
    /// a parse error.
    pub fn search(&self, query: &str, limit: u32) -> Result<Vec<SearchHit>, StoreError> {
        let query = query.trim();
        if query.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let limit = i64::from(limit.min(MAX_SEARCH_LIMIT));

        let tokenized = tokenized_match_query(query);
        self.run_search(&tokenized, limit)
            .or_else(|_| self.run_search(&quote_phrase(query), limit))
    }

    /// Delete an item and everything that references it, in one transaction.
    ///
    /// Removes the full-text row first (the FTS table has no foreign key, so
    /// this must be explicit), then the item itself; `item_content` and `jobs`
    /// rows cascade via their `ON DELETE CASCADE` foreign keys.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if any statement fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn delete_item(&self, item_id: ItemId) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction()?;
        delete_item_on(&tx, item_id)?;
        tx.commit()?;
        Ok(())
    }

    /// Delete an item and return a snapshot that [`Store::restore_item`] can put back.
    ///
    /// Snapshot and delete share one immediate transaction, so the snapshot is
    /// exactly what was removed. Cascades are as in [`Store::delete_item`]: the
    /// content row, the full-text row and the item's jobs go with the item, and
    /// pending audit verdicts about it are dismissed. The snapshot records those
    /// jobs, the verdicts it dismissed and the suggestions that pointed at the
    /// item, so a restore can undo each of them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing, or
    /// [`StoreError::Sqlite`] if a statement fails. Nothing changes on error.
    #[allow(clippy::significant_drop_tightening)]
    pub fn delete_item_snapshot(&self, item_id: ItemId) -> Result<DeletedItem, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let snapshot = snapshot_on(&tx, item_id)?;
        delete_item_on(&tx, item_id)?;
        tx.commit()?;
        Ok(snapshot)
    }

    /// Put a deleted item back exactly as [`Store::delete_item_snapshot`] saw it.
    ///
    /// One immediate transaction re-inserts the row (every column, so section,
    /// priority and therefore lane position, progress, notes and timestamps are
    /// unchanged), its content, its full-text row and its jobs (unleased), then
    /// re-pends the verdicts the delete dismissed and relinks the suggestions it
    /// detached, each only if still in the state the delete left it.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::UndoUnavailable`] if the id or the URL key is in use
    /// again (the URL was re-captured) or the item's lane no longer exists or is
    /// archived; nothing changes. Otherwise [`StoreError::Sqlite`].
    #[allow(clippy::significant_drop_tightening)]
    pub fn restore_item(&self, snapshot: &DeletedItem) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        restore_on(&tx, snapshot)?;
        tx.commit()?;
        Ok(())
    }

    /// Delete a just-captured item, but only while it is still untouched.
    ///
    /// The checks and the delete share one immediate transaction. The item must
    /// have been added at or after `guard.created_after`, still be where the
    /// capture left it (`guard.section_id`: inbox when `None`, otherwise queued in
    /// that lane) and carry no sign of use: not snoozed, opened, started,
    /// progressed, annotated or re-prioritised. It must not have been restored
    /// from an app-side delete, and its title and estimate must still be what the
    /// capture wrote, or what background extraction filled in (see
    /// [`CaptureGuard::title`]).
    ///
    /// The restored marker is read inside the transaction, after the writer lock
    /// is held, so a restore on any other connection or process is seen.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the item is missing,
    /// [`StoreError::UndoUnavailable`] if any condition fails, or
    /// [`StoreError::Sqlite`] if a statement fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn delete_untouched_capture(
        &self,
        item_id: ItemId,
        guard: &CaptureGuard,
    ) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let item = get_item_on(&tx, item_id)?.ok_or(StoreError::NotFound)?;
        let restored: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM restored_items WHERE item_id = ?1)",
            [item_id.to_string()],
            |row| row.get(0),
        )?;
        let extracted_title: Option<String> = tx
            .query_row(
                "SELECT extracted_title FROM item_content WHERE item_id = ?1",
                [item_id.to_string()],
                |row| row.get(0),
            )
            .optional()?
            .flatten();
        let expected_state = if guard.section_id.is_some() {
            ItemState::Queued
        } else {
            ItemState::Inbox
        };
        let untouched = !restored
            && item.state == expected_state
            && item.section_id == guard.section_id
            && item.added_at >= guard.created_after
            && item.snoozed_until.is_none()
            && item.last_opened_at.is_none()
            && item.started_at.is_none()
            && item.finished_at.is_none()
            && item.progress.to_bits() == 0.0_f64.to_bits()
            && item.notes.is_none()
            && item.position_hint.is_none()
            && item.priority.to_bits() == guard.priority.to_bits()
            && title_unedited(&item, guard, extracted_title.as_deref())
            && estimate_unedited(&item, guard);
        if !untouched {
            return Err(StoreError::UndoUnavailable);
        }
        delete_item_on(&tx, item_id)?;
        tx.commit()?;
        Ok(())
    }

    /// Run a single FTS query with the given, already-escaped match expression.
    fn run_search(&self, match_expr: &str, limit: i64) -> Result<Vec<SearchHit>, StoreError> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT items.id, \
                        items.title, \
                        snippet(item_fts, 2, ?3, ?4, '…', 12), \
                        -bm25(item_fts) AS score \
                 FROM item_fts \
                 JOIN items ON items.id = item_fts.item_id \
                 WHERE item_fts MATCH ?1 \
                 ORDER BY score DESC \
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(
                params![
                    match_expr,
                    limit,
                    HIT_START.to_string(),
                    HIT_END.to_string()
                ],
                hit_from_row,
            )?;
            rows.collect()
        })
    }
}

/// One job row removed with a deleted item.
#[derive(Debug, Clone, PartialEq, Eq)]
struct JobRow {
    id: String,
    kind: String,
    attempts: i64,
    last_error: Option<String>,
    run_after: String,
}

/// Everything [`Store::delete_item_snapshot`] removed, so [`Store::restore_item`]
/// can put it back.
#[derive(Debug, Clone, PartialEq)]
pub struct DeletedItem {
    item: Item,
    url_key: Option<String>,
    content: Option<Content>,
    fts: Option<(String, String)>,
    jobs: Vec<JobRow>,
    dismissed_verdicts: Vec<String>,
    linked_suggestions: Vec<String>,
}

impl DeletedItem {
    /// The item as it was when deleted.
    #[must_use]
    pub const fn item(&self) -> &Item {
        &self.item
    }
}

/// What a just-captured item must still look like for [`Store::delete_untouched_capture`].
#[derive(Debug, Clone, PartialEq)]
pub struct CaptureGuard {
    /// The item must have been added at or after this instant.
    pub created_after: OffsetDateTime,
    /// The lane the capture filed it into; `None` means it must still be in the inbox.
    pub section_id: Option<SectionId>,
    /// The priority the capture gave it; a changed priority means it was edited.
    pub priority: f64,
    /// The title the capture stored.
    ///
    /// Extraction only ever writes the title when it is still a placeholder (empty
    /// or equal to the URL). A title that differs from this is therefore a user
    /// edit, unless the capture's title was itself a placeholder, extraction
    /// succeeded, and the current title equals the title extraction recorded in
    /// `item_content.extracted_title`. Remaining gap: a user rename to exactly
    /// the extracted title is indistinguishable from extraction, which is
    /// harmless because the title is then unchanged in effect.
    pub title: String,
    /// The estimate the capture stored (`None` when the save gave none).
    ///
    /// Extraction only fills an estimate that is unset, and writes it to both
    /// `est_minutes` and `total_minutes`. So a different estimate is a user edit
    /// unless the capture had none, extraction succeeded, and the two still match.
    pub est_minutes: Option<u32>,
}

fn is_placeholder_title(item: &Item, title: &str) -> bool {
    title.is_empty() || item.url.as_deref() == Some(title)
}

fn title_unedited(item: &Item, guard: &CaptureGuard, extracted_title: Option<&str>) -> bool {
    item.title == guard.title
        || (is_placeholder_title(item, &guard.title)
            && item.extraction_status == ExtractionStatus::Ok
            && extracted_title == Some(item.title.as_str()))
}

fn estimate_unedited(item: &Item, guard: &CaptureGuard) -> bool {
    item.est_minutes == guard.est_minutes
        || (guard.est_minutes.is_none()
            && item.extraction_status == ExtractionStatus::Ok
            && item.est_minutes == item.total_minutes)
}

fn snapshot_on(conn: &rusqlite::Connection, item_id: ItemId) -> Result<DeletedItem, StoreError> {
    let id = item_id.to_string();
    let item = get_item_on(conn, item_id)?.ok_or(StoreError::NotFound)?;
    let url_key = conn.query_row("SELECT url_key FROM items WHERE id = ?1", [&id], |row| {
        row.get::<_, Option<String>>(0)
    })?;
    let fts = conn
        .query_row(
            "SELECT title, body FROM item_fts WHERE item_id = ?1",
            [&id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    let mut stmt = conn
        .prepare("SELECT id, kind, attempts, last_error, run_after FROM jobs WHERE item_id = ?1")?;
    let jobs = stmt
        .query_map([&id], |row| {
            Ok(JobRow {
                id: row.get(0)?,
                kind: row.get(1)?,
                attempts: row.get(2)?,
                last_error: row.get(3)?,
                run_after: row.get(4)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let ids = |sql: &str| -> rusqlite::Result<Vec<String>> {
        conn.prepare(sql)?
            .query_map([&id], |row| row.get(0))?
            .collect()
    };
    Ok(DeletedItem {
        item,
        url_key,
        content: content_on(conn, item_id)?,
        fts,
        jobs,
        dismissed_verdicts: ids(
            "SELECT id FROM verdicts WHERE item_id = ?1 AND status = 'pending'",
        )?,
        linked_suggestions: ids("SELECT id FROM suggestions WHERE existing_item_id = ?1")?,
    })
}

fn restore_on(conn: &rusqlite::Connection, snap: &DeletedItem) -> Result<(), StoreError> {
    let item = &snap.item;
    let id = item.id.to_string();
    let taken = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM items WHERE id = ?1 \
            OR (?2 IS NOT NULL AND url_key = ?2))",
        params![id, snap.url_key],
        |row| row.get::<_, bool>(0),
    )?;
    if taken {
        return Err(StoreError::UndoUnavailable);
    }
    if let Some(section) = item.section_id {
        let usable = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sections WHERE id = ?1 AND archived_at IS NULL)",
            [section.to_string()],
            |row| row.get::<_, bool>(0),
        )?;
        if !usable {
            return Err(StoreError::UndoUnavailable);
        }
    }
    insert_item_raw_on(conn, item, snap.url_key.as_deref())?;
    // Durable "no longer just captured" marker; prune rows past the undo window.
    conn.execute(
        "DELETE FROM restored_items WHERE restored_at < strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-2 minutes')",
        [],
    )?;
    conn.execute(
        "INSERT OR REPLACE INTO restored_items (item_id, restored_at) \
         VALUES (?1, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
        [&id],
    )?;
    // The row insert seeds an empty full-text row; replace it with the snapshot.
    conn.execute("DELETE FROM item_fts WHERE item_id = ?1", [&id])?;
    if let Some((title, body)) = &snap.fts {
        conn.execute(
            "INSERT INTO item_fts (item_id, title, body) VALUES (?1, ?2, ?3)",
            params![id, title, body],
        )?;
    }
    if let Some(content) = &snap.content {
        conn.execute(
            "INSERT INTO item_content (item_id, html, text, word_count) \
             VALUES (?1, ?2, ?3, ?4)",
            params![id, content.html, content.text, content.word_count],
        )?;
    }
    for job in &snap.jobs {
        conn.execute(
            "INSERT INTO jobs (id, kind, item_id, attempts, last_error, run_after, lease_until) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)",
            params![
                job.id,
                job.kind,
                id,
                job.attempts,
                job.last_error,
                job.run_after
            ],
        )?;
    }
    for verdict in &snap.dismissed_verdicts {
        conn.execute(
            "UPDATE verdicts SET status = 'pending' WHERE id = ?1 AND status = 'dismissed'",
            [verdict],
        )?;
    }
    for suggestion in &snap.linked_suggestions {
        conn.execute(
            "UPDATE suggestions SET existing_item_id = ?2 \
             WHERE id = ?1 AND existing_item_id IS NULL",
            params![suggestion, id],
        )?;
    }
    Ok(())
}

/// Delete an item and everything that references it, reusing the caller's
/// transaction. Used by [`Store::delete_item`] and by an accepted delete verdict.
///
/// Every pending audit verdict about the item is dismissed as part of the same
/// transaction; an accepted delete verdict uses
/// [`delete_item_keeping_verdict_on`] so its own row can be marked accepted.
pub fn delete_item_on(conn: &rusqlite::Connection, item_id: ItemId) -> Result<(), StoreError> {
    delete_item_keeping_verdict_on(conn, item_id, None)
}

/// Delete an item while leaving one verdict pending so its caller can mark it
/// accepted in the same transaction. Used by an accepted delete verdict.
pub fn delete_item_keeping_verdict_on(
    conn: &rusqlite::Connection,
    item_id: ItemId,
    keep: Option<crate::freshness::VerdictId>,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE verdicts SET status = 'dismissed' \
         WHERE item_id = ?1 AND status = 'pending' AND (?2 IS NULL OR id != ?2)",
        params![item_id.to_string(), keep.map(|id| id.to_string())],
    )?;
    conn.execute(
        "DELETE FROM item_fts WHERE item_id = ?1",
        [item_id.to_string()],
    )?;
    conn.execute("DELETE FROM items WHERE id = ?1", [item_id.to_string()])?;
    Ok(())
}

/// Store a preview's content for a freshly inserted item: the body, the search row and the
/// extracted title (so a capture undo can tell extraction from a rename).
pub fn store_preview_on(
    tx: &Transaction<'_>,
    item: &Item,
    write: &ExtractionWrite,
) -> Result<(), StoreError> {
    let id = item.id.to_string();
    write_content_on(tx, &id, &write.content)?;
    let extracted = (!write.title.is_empty() && write.title == item.title).then_some(&write.title);
    tx.execute(
        "UPDATE item_content SET extracted_title = ?2 WHERE item_id = ?1",
        params![id, extracted],
    )?;
    replace_search_on(tx, &id, &item.title, &write.content.text)?;
    Ok(())
}

fn write_content_on(tx: &Transaction<'_>, item: &str, content: &Content) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO item_content (item_id, html, text, word_count) \
         VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(item_id) DO UPDATE SET \
             html = excluded.html, text = excluded.text, word_count = excluded.word_count",
        params![item, content.html, content.text, content.word_count],
    )?;
    Ok(())
}

/// The body as indexed: without the snippet markers, which icon fonts and other
/// extracted text can carry, so only real matches are marked in a snippet.
fn searchable_body(body: &str) -> std::borrow::Cow<'_, str> {
    if body.contains([HIT_START, HIT_END]) {
        body.replace([HIT_START, HIT_END], "").into()
    } else {
        body.into()
    }
}

fn replace_search_on(
    tx: &Transaction<'_>,
    item: &str,
    title: &str,
    body: &str,
) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM item_fts WHERE item_id = ?1", [item])?;
    tx.execute(
        "INSERT INTO item_fts (item_id, title, body) VALUES (?1, ?2, ?3)",
        params![item, title, searchable_body(body)],
    )?;
    Ok(())
}

fn complete_item_job_on(tx: &Transaction<'_>, job: JobId, item: &str) -> Result<(), StoreError> {
    let job = job.to_string();
    let changed = tx.execute(
        "DELETE FROM jobs WHERE id = ?1 AND item_id = ?2",
        params![job, item],
    )?;
    require_job_change(tx, &job, changed)
}

fn require_job_change(tx: &Transaction<'_>, job: &str, changed: usize) -> Result<(), StoreError> {
    if changed == 0 {
        let exists = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM jobs WHERE id = ?1)",
            [job],
            |row| row.get::<_, bool>(0),
        )?;
        return Err(if exists {
            StoreError::NotFound
        } else {
            StoreError::ExtractionJobCancelled
        });
    }
    Ok(())
}

/// Return the stored content for an item on the caller's connection or snapshot.
pub fn content_on(
    conn: &rusqlite::Connection,
    item_id: ItemId,
) -> Result<Option<Content>, StoreError> {
    conn.query_row(
        "SELECT html, text, word_count FROM item_content WHERE item_id = ?1",
        [item_id.to_string()],
        |row| {
            Ok(Content {
                html: row.get(0)?,
                text: row.get(1)?,
                word_count: row.get(2)?,
            })
        },
    )
    .optional()
    .map_err(StoreError::from)
}

/// Decode one full-text hit from a result row.
fn hit_from_row(row: &Row<'_>) -> rusqlite::Result<SearchHit> {
    let id: String = row.get(0)?;
    let item_id = ItemId::from_str(&id).map_err(id_error)?;
    Ok(SearchHit {
        item_id,
        title: row.get(1)?,
        snippet: row.get(2)?,
        score: row.get(3)?,
    })
}

fn id_error(e: impl std::error::Error + Send + Sync + 'static) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, Type::Text, Box::new(e))
}

/// Quote every whitespace-separated token as an FTS5 phrase and `AND` them.
fn tokenized_match_query(query: &str) -> String {
    query
        .split_whitespace()
        .map(quote_phrase)
        .collect::<Vec<String>>()
        .join(" AND ")
}

/// Wrap `s` in double quotes as an FTS5 phrase, escaping embedded quotes.
fn quote_phrase(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}
