//! Suggestions proposed by refresh runs, and human decisions on them.

use std::str::FromStr;

use lestuds_core::{
    canonicalize, titles_similar, Item, ItemId, ItemState, Medium, NewItem, SectionId,
};
use rusqlite::{params, OptionalExtension, Row, TransactionBehavior};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::error::StoreError;
use crate::freshness::run::{run_on, RunKind, RunStatus};
use crate::freshness::{
    constraint_error, id_error, section_available, unknown_enum, RunId, SuggestionId,
    SUGGESTIONS_PER_RUN, SUGGESTIONS_PER_SECTION, SUGGESTION_RATIONALE_LIMIT,
    SUGGESTION_SOURCE_LIMIT, SUGGESTION_TITLE_LIMIT,
};
use crate::items::{
    append_priority, find_id_by_url_key, get_item_on, insert_item_row_on, parse_medium,
    ts_from_text, ts_to_text,
};
use crate::{lock, Store};

/// Where a proposed suggestion sits in the review flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionStatus {
    /// Awaiting a human decision.
    Pending,
    /// Accepted; an item now exists for it.
    Accepted,
    /// Rejected and never inserted.
    Rejected,
    /// Collided with an existing item or another pending suggestion.
    Duplicate,
}

/// A refresh proposal awaiting review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suggestion {
    /// Unique identifier.
    pub id: SuggestionId,
    /// The refresh run that produced it.
    pub run_id: RunId,
    /// The section it proposes for.
    pub section_id: SectionId,
    /// The canonical URL.
    pub url: String,
    /// The canonical dedup key; equal to `url`.
    pub url_key: String,
    /// The proposed title.
    pub title: String,
    /// The proposed medium.
    pub medium: Medium,
    /// The proposed reading estimate.
    pub est_minutes: Option<u32>,
    /// Why it is worth reading.
    pub rationale: String,
    /// Optional provenance supplied by the command.
    pub source: Option<String>,
    /// Current review status.
    pub status: SuggestionStatus,
    /// The stored item this suggestion resolved to, if any.
    pub existing_item_id: Option<ItemId>,
    /// When the proposal was recorded.
    pub created_at: OffsetDateTime,
}

/// An untrusted suggestion payload, before validation and persistence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSuggestion {
    /// The section this proposal targets; it must match the run's section.
    pub section_id: SectionId,
    /// A raw URL, canonicalized before storage.
    pub url: String,
    /// A non-empty title.
    pub title: String,
    /// The proposed medium.
    pub medium: Medium,
    /// An optional reading estimate greater than zero.
    pub est_minutes: Option<u32>,
    /// A non-empty explanation of why this is worth reading.
    pub rationale: String,
    /// Optional provenance supplied by the command.
    pub source: Option<String>,
}

impl Store {
    /// Record a batch of suggestions from a running refresh run.
    ///
    /// The whole batch is validated and written in one immediate transaction.
    /// At most [`SUGGESTIONS_PER_RUN`] rows may exist per run, counting earlier
    /// batches and duplicate rows, and at most [`SUGGESTIONS_PER_SECTION`]
    /// pending rows may exist for the section across all runs. Exceeding either
    /// cap inserts nothing. A proposal that matches an existing item (canonical
    /// URL or title similarity ≥ 0.9) or another pending suggestion is stored
    /// with [`SuggestionStatus::Duplicate`] and `existing_item_id` when an item
    /// is known, never as a new item. Titles, rationales and sources are bounded
    /// by [`SUGGESTION_TITLE_LIMIT`], [`SUGGESTION_RATIONALE_LIMIT`] and
    /// [`SUGGESTION_SOURCE_LIMIT`] bytes respectively.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the run does not exist,
    /// [`StoreError::WrongRunKind`] if it is not a refresh run,
    /// [`StoreError::RunNotRunning`] if it has finished,
    /// [`StoreError::InvalidSection`] if the run's section is gone,
    /// [`StoreError::SuggestionCap`] when the batch would exceed a cap,
    /// [`StoreError::InvalidSuggestion`] for any invalid payload, or
    /// [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn insert_suggestions(
        &self,
        run_id: RunId,
        suggestions: &[NewSuggestion],
        now: OffsetDateTime,
    ) -> Result<Vec<Suggestion>, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let run = run_on(&tx, run_id)?.ok_or(StoreError::NotFound)?;
        if run.kind != RunKind::Refresh {
            return Err(StoreError::WrongRunKind);
        }
        if run.status != RunStatus::Running {
            return Err(StoreError::RunNotRunning);
        }

        let existing: u32 = tx.query_row(
            "SELECT count(*) FROM suggestions WHERE run_id = ?1",
            [run.id.to_string()],
            |row| row.get(0),
        )?;
        let prepared = prepare_suggestions(&tx, run.section_id, suggestions, existing)?;

        let mut recorded = Vec::with_capacity(prepared.len());
        for input in prepared {
            let suggestion = Suggestion {
                id: SuggestionId::new(),
                run_id: run.id,
                section_id: run.section_id,
                url: input.url,
                url_key: input.url_key,
                title: input.title,
                medium: input.medium,
                est_minutes: input.est_minutes,
                rationale: input.rationale,
                source: input.source,
                status: input.status,
                existing_item_id: input.existing_item_id,
                created_at: now,
            };
            insert_suggestion_row(&tx, &suggestion)?;
            recorded.push(suggestion);
        }

        tx.commit()?;
        Ok(recorded)
    }

    /// Validate a suggestion batch for `section_id` without writing anything.
    ///
    /// This applies the same section, cap, URL, title, rationale, source,
    /// estimate and duplicate checks as [`Store::insert_suggestions`], treating
    /// the batch as a fresh run. Ad-hoc API submissions use it before opening a
    /// run so an invalid batch never leaves a phantom failed run. It does not
    /// reserve capacity; the eventual insert re-checks inside its transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidSection`], [`StoreError::SuggestionCap`] or
    /// [`StoreError::InvalidSuggestion`] under the same conditions as
    /// [`Store::insert_suggestions`], or [`StoreError::Sqlite`] if a read fails.
    pub fn validate_suggestions(
        &self,
        section_id: SectionId,
        suggestions: &[NewSuggestion],
    ) -> Result<(), StoreError> {
        let conn = lock(&self.writer);
        prepare_suggestions(&conn, section_id, suggestions, 0).map(|_| ())
    }

    /// Return a suggestion by id, if it exists.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn get_suggestion(&self, id: SuggestionId) -> Result<Option<Suggestion>, StoreError> {
        self.with_reader(|conn| suggestion_on(conn, id))
    }

    /// List suggestions newest first, optionally filtered by status and run.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn list_suggestions(
        &self,
        status: Option<SuggestionStatus>,
        run: Option<RunId>,
    ) -> Result<Vec<Suggestion>, StoreError> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, run_id, section_id, url, url_key, title, medium, est_minutes, \
                 rationale, source, status, existing_item_id, created_at FROM suggestions \
                 WHERE (?1 IS NULL OR status = ?1) AND (?2 IS NULL OR run_id = ?2) \
                 ORDER BY created_at DESC, id DESC",
            )?;
            let rows = stmt.query_map(
                params![status.map(status_str), run.map(|run| run.to_string())],
                suggestion_from_row,
            )?;
            rows.collect()
        })
    }

    /// Accept a pending suggestion, creating a queued item at the end of its
    /// estimate group.
    ///
    /// The status transition, tail allocation within its estimate group, item
    /// insert, search seed and extraction job share one immediate transaction.
    /// If an item with the same canonical URL or a similar title appeared after
    /// the proposal, that item is
    /// linked instead of creating a second one. A canonical-URL match on an
    /// archived row keeps the proposal pending and fails, because accepting it
    /// would add nothing to the visible queue; a title similarity to an
    /// unrelated archived row does not block creating the proposal's item.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the suggestion or its section is
    /// missing, [`StoreError::SuggestionNotPending`] if it was already decided,
    /// [`StoreError::InvalidSuggestion`] if the stored payload no longer
    /// validates or its duplicate is archived, or [`StoreError::Sqlite`] if the
    /// transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn accept_suggestion(
        &self,
        id: SuggestionId,
        now: OffsetDateTime,
    ) -> Result<ItemId, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let suggestion = suggestion_on(&tx, id)?.ok_or(StoreError::NotFound)?;
        if suggestion.status != SuggestionStatus::Pending {
            return Err(StoreError::SuggestionNotPending);
        }
        if !section_available(&tx, suggestion.section_id)? {
            return Err(StoreError::InvalidSection);
        }

        let canonical = canonicalize(&suggestion.url)
            .map_err(|e| StoreError::InvalidSuggestion(e.to_string()))?;
        if let Some(existing) = find_duplicate_item_on(&tx, &canonical.key, &suggestion.title)? {
            let item = get_item_on(&tx, existing.id)?.ok_or(StoreError::NotFound)?;
            if item.state == ItemState::Archived {
                // A canonical-URL match on an archived row would silently
                // accept nothing, so keep the proposal pending so the user can
                // restore the item or reject the proposal deliberately. A mere
                // title similarity to an unrelated archived item must not block
                // a genuinely new proposal.
                if existing.via_url {
                    return Err(StoreError::InvalidSuggestion(
                        "the duplicate item is archived".to_string(),
                    ));
                }
            } else {
                accept_suggestion_row(&tx, id, existing.id)?;
                tx.commit()?;
                return Ok(existing.id);
            }
        }

        let mut item = Item::new(
            ItemId::new(),
            NewItem {
                url: Some(canonical.url.clone()),
                title: suggestion.title,
                medium: suggestion.medium,
                section_id: Some(suggestion.section_id),
                est_minutes: suggestion.est_minutes,
            },
            now,
        )
        .map_err(|e| StoreError::InvalidSuggestion(e.to_string()))?;
        item.priority = append_priority(&tx, suggestion.section_id, item.est_minutes)?;
        insert_item_row_on(&tx, &item, Some(&canonical), item.priority, true, now)?;
        accept_suggestion_row(&tx, id, item.id)?;

        tx.commit()?;
        Ok(item.id)
    }

    /// Reject a pending suggestion. Duplicate, accepted and rejected rows cannot
    /// be rejected again.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the suggestion is missing,
    /// [`StoreError::SuggestionNotPending`] if it is not pending, or
    /// [`StoreError::Sqlite`] if the update fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn reject_suggestion(&self, id: SuggestionId) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let suggestion = suggestion_on(&tx, id)?.ok_or(StoreError::NotFound)?;
        if suggestion.status != SuggestionStatus::Pending {
            return Err(StoreError::SuggestionNotPending);
        }
        tx.execute(
            "UPDATE suggestions SET status = 'rejected' WHERE id = ?1 AND status = 'pending'",
            [id.to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }
}

/// A validated suggestion waiting to be written with its run metadata.
struct PreparedSuggestion {
    url: String,
    url_key: String,
    title: String,
    medium: Medium,
    est_minutes: Option<u32>,
    rationale: String,
    source: Option<String>,
    status: SuggestionStatus,
    existing_item_id: Option<ItemId>,
}

/// Validate and classify a suggestion batch without writing rows.
///
/// `existing_run_rows` is the number of rows already stored for the run; pass
/// zero when validating a batch for a run that does not exist yet.
fn prepare_suggestions(
    conn: &rusqlite::Connection,
    section_id: SectionId,
    inputs: &[NewSuggestion],
    existing_run_rows: u32,
) -> Result<Vec<PreparedSuggestion>, StoreError> {
    if !section_available(conn, section_id)? {
        return Err(StoreError::InvalidSection);
    }

    let batch =
        u32::try_from(inputs.len()).map_err(|_| StoreError::SuggestionCap(SUGGESTIONS_PER_RUN))?;
    let total = existing_run_rows
        .checked_add(batch)
        .ok_or(StoreError::SuggestionCap(SUGGESTIONS_PER_RUN))?;
    if total > SUGGESTIONS_PER_RUN {
        return Err(StoreError::SuggestionCap(SUGGESTIONS_PER_RUN));
    }

    let mut prepared = Vec::with_capacity(inputs.len());
    let mut batch_pending: Vec<(String, String)> = Vec::new();
    for input in inputs {
        if input.section_id != section_id {
            return Err(StoreError::InvalidSuggestion(
                "suggestion section does not match the run".to_string(),
            ));
        }
        let canonical = canonicalize(input.url.trim())
            .map_err(|e| StoreError::InvalidSuggestion(e.to_string()))?;
        let title = input.title.trim();
        if title.is_empty() {
            return Err(StoreError::InvalidSuggestion(
                "title cannot be empty".to_string(),
            ));
        }
        if title.len() > SUGGESTION_TITLE_LIMIT {
            return Err(StoreError::InvalidSuggestion(format!(
                "title exceeds {SUGGESTION_TITLE_LIMIT} bytes"
            )));
        }
        let rationale = input.rationale.trim();
        if rationale.is_empty() {
            return Err(StoreError::InvalidSuggestion(
                "rationale cannot be empty".to_string(),
            ));
        }
        if rationale.len() > SUGGESTION_RATIONALE_LIMIT {
            return Err(StoreError::InvalidSuggestion(format!(
                "rationale exceeds {SUGGESTION_RATIONALE_LIMIT} bytes"
            )));
        }
        let source = input
            .source
            .as_deref()
            .map(str::trim)
            .filter(|source| !source.is_empty());
        if source.is_some_and(|source| source.len() > SUGGESTION_SOURCE_LIMIT) {
            return Err(StoreError::InvalidSuggestion(format!(
                "source exceeds {SUGGESTION_SOURCE_LIMIT} bytes"
            )));
        }
        if input.est_minutes == Some(0) {
            return Err(StoreError::InvalidSuggestion(
                "estimate must be greater than zero".to_string(),
            ));
        }

        let (status, existing_item_id) =
            match duplicate_on(conn, &canonical.key, title, &batch_pending)? {
                Some(Duplicate::Item(id)) => (SuggestionStatus::Duplicate, Some(id)),
                Some(Duplicate::Proposal) => (SuggestionStatus::Duplicate, None),
                None => (SuggestionStatus::Pending, None),
            };
        if status == SuggestionStatus::Pending {
            batch_pending.push((canonical.key.clone(), title.to_string()));
        }

        prepared.push(PreparedSuggestion {
            url: canonical.url,
            url_key: canonical.key,
            title: title.to_string(),
            medium: input.medium,
            est_minutes: input.est_minutes,
            rationale: rationale.to_string(),
            source: source.map(str::to_string),
            status,
            existing_item_id,
        });
    }

    let new_pending = u32::try_from(batch_pending.len())
        .map_err(|_| StoreError::SuggestionCap(SUGGESTIONS_PER_SECTION))?;
    if new_pending > 0 {
        let existing_pending: u32 = conn.query_row(
            "SELECT count(*) FROM suggestions WHERE section_id = ?1 AND status = 'pending'",
            [section_id.to_string()],
            |row| row.get(0),
        )?;
        let total = existing_pending
            .checked_add(new_pending)
            .ok_or(StoreError::SuggestionCap(SUGGESTIONS_PER_SECTION))?;
        if total > SUGGESTIONS_PER_SECTION {
            return Err(StoreError::SuggestionCap(SUGGESTIONS_PER_SECTION));
        }
    }

    Ok(prepared)
}

/// A duplicate target: a stored item, or another pending proposal. A pending
/// proposal can never have an item id yet (the schema allows `existing_item_id`
/// only on accepted and duplicate rows).
enum Duplicate {
    Item(ItemId),
    Proposal,
}

/// Find a duplicate of `url_key`/`title` among items, stored pending
/// suggestions and earlier rows in the same batch.
fn duplicate_on(
    conn: &rusqlite::Connection,
    url_key: &str,
    title: &str,
    batch_pending: &[(String, String)],
) -> Result<Option<Duplicate>, StoreError> {
    if let Some(item) = find_duplicate_item_on(conn, url_key, title)? {
        return Ok(Some(Duplicate::Item(item.id)));
    }

    let mut stmt =
        conn.prepare("SELECT url_key, title FROM suggestions WHERE status = 'pending'")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (pending_key, pending_title) = row?;
        if pending_key == url_key || titles_similar(title, &pending_title) {
            return Ok(Some(Duplicate::Proposal));
        }
    }

    for (pending_key, pending_title) in batch_pending {
        if pending_key == url_key || titles_similar(title, pending_title) {
            return Ok(Some(Duplicate::Proposal));
        }
    }
    Ok(None)
}

/// Find a stored item matching the canonical URL or a similar title.
struct ItemMatch {
    id: ItemId,
    /// Whether the match came from the canonical URL rather than a title.
    via_url: bool,
}

fn find_duplicate_item_on(
    conn: &rusqlite::Connection,
    url_key: &str,
    title: &str,
) -> Result<Option<ItemMatch>, StoreError> {
    if let Some(id) = find_id_by_url_key(conn, url_key)? {
        return Ok(Some(ItemMatch { id, via_url: true }));
    }

    let mut stmt = conn.prepare("SELECT id, title FROM items")?;
    let rows = stmt.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (id, existing_title) = row?;
        if titles_similar(title, &existing_title) {
            return Ok(Some(ItemMatch {
                id: ItemId::from_str(&id).map_err(id_error)?,
                via_url: false,
            }));
        }
    }
    Ok(None)
}

/// Insert one suggestion row within the caller's transaction.
fn insert_suggestion_row(
    conn: &rusqlite::Connection,
    suggestion: &Suggestion,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO suggestions (id, run_id, section_id, url, url_key, title, medium, \
         est_minutes, rationale, source, status, existing_item_id, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            suggestion.id.to_string(),
            suggestion.run_id.to_string(),
            suggestion.section_id.to_string(),
            suggestion.url,
            suggestion.url_key,
            suggestion.title,
            medium_str(suggestion.medium),
            suggestion.est_minutes,
            suggestion.rationale,
            suggestion.source,
            status_str(suggestion.status),
            suggestion.existing_item_id.map(|id| id.to_string()),
            ts_to_text(suggestion.created_at),
        ],
    )
    .map_err(|error| {
        constraint_error(error, || {
            StoreError::InvalidSuggestion("constraint violation".to_string())
        })
    })?;
    Ok(())
}

/// Mark a suggestion accepted and link the item it resolved to.
fn accept_suggestion_row(
    conn: &rusqlite::Connection,
    id: SuggestionId,
    item_id: ItemId,
) -> Result<(), StoreError> {
    conn.execute(
        "UPDATE suggestions SET status = 'accepted', existing_item_id = ?2 \
         WHERE id = ?1 AND status = 'pending'",
        params![id.to_string(), item_id.to_string()],
    )?;
    Ok(())
}

/// Read one suggestion using the caller's connection.
fn suggestion_on(
    conn: &rusqlite::Connection,
    id: SuggestionId,
) -> rusqlite::Result<Option<Suggestion>> {
    conn.query_row(
        "SELECT id, run_id, section_id, url, url_key, title, medium, est_minutes, \
         rationale, source, status, existing_item_id, created_at FROM suggestions WHERE id = ?1",
        [id.to_string()],
        suggestion_from_row,
    )
    .optional()
}

/// Decode a suggestion from a result row.
pub(crate) fn suggestion_from_row(row: &Row<'_>) -> rusqlite::Result<Suggestion> {
    let id: String = row.get("id")?;
    let run_id: String = row.get("run_id")?;
    let section_id: String = row.get("section_id")?;
    let medium: String = row.get("medium")?;
    let status: String = row.get("status")?;
    let existing_item_id: Option<String> = row.get("existing_item_id")?;
    let created_at: String = row.get("created_at")?;

    Ok(Suggestion {
        id: SuggestionId::from_str(&id).map_err(id_error)?,
        run_id: RunId::from_str(&run_id).map_err(id_error)?,
        section_id: SectionId::from_str(&section_id).map_err(id_error)?,
        url: row.get("url")?,
        url_key: row.get("url_key")?,
        title: row.get("title")?,
        medium: parse_medium(&medium)?,
        est_minutes: row.get("est_minutes")?,
        rationale: row.get("rationale")?,
        source: row.get("source")?,
        status: parse_status(&status)?,
        existing_item_id: existing_item_id
            .map(|id| ItemId::from_str(&id).map_err(id_error))
            .transpose()?,
        created_at: ts_from_text(&created_at)?,
    })
}

const fn medium_str(medium: Medium) -> &'static str {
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

const fn status_str(status: SuggestionStatus) -> &'static str {
    match status {
        SuggestionStatus::Pending => "pending",
        SuggestionStatus::Accepted => "accepted",
        SuggestionStatus::Rejected => "rejected",
        SuggestionStatus::Duplicate => "duplicate",
    }
}

fn parse_status(value: &str) -> rusqlite::Result<SuggestionStatus> {
    match value {
        "pending" => Ok(SuggestionStatus::Pending),
        "accepted" => Ok(SuggestionStatus::Accepted),
        "rejected" => Ok(SuggestionStatus::Rejected),
        "duplicate" => Ok(SuggestionStatus::Duplicate),
        other => Err(unknown_enum("suggestion status", other)),
    }
}
