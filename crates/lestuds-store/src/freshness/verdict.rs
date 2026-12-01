//! Audit verdicts about existing items and human decisions on them.

use std::collections::HashSet;
use std::str::FromStr;

use lestuds_core::{apply, canonicalize, Item, ItemEvent, ItemId, NewItem, SectionId};
use rusqlite::{params, OptionalExtension, Row, TransactionBehavior};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::content::delete_item_keeping_verdict_on;
use crate::error::StoreError;
use crate::freshness::run::{run_on, RunKind, RunStatus};
use crate::freshness::{
    constraint_error, id_error, section_available, unknown_enum, RunId, VerdictId,
    VERDICTS_PER_RUN, VERDICTS_PER_SECTION, VERDICT_REASON_LIMIT,
};
use crate::items::{find_id_by_url_key, get_item_on, insert_item_row_on, ts_from_text, ts_to_text};
use crate::{lock, Store};

/// How current an item is according to an audit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictGrade {
    /// Still accurate and current.
    Fresh,
    /// Contains dated material but remains useful.
    Dated,
    /// A newer source supersedes it.
    Superseded,
    /// The link or content is broken.
    Broken,
}

/// What accepting the verdict should do to the item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictAction {
    /// Keep the item untouched.
    None,
    /// Move the item to the archive.
    Archive,
    /// Delete the item, subject to explicit confirmation.
    Delete,
    /// Archive the item and queue a replacement URL in its lane.
    Replace,
}

/// Where a verdict sits in the review flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictStatus {
    /// Awaiting a human decision.
    Pending,
    /// Accepted and applied.
    Accepted,
    /// Dismissed without changes.
    Dismissed,
}

/// An audit finding awaiting review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// Unique identifier.
    pub id: VerdictId,
    /// The audit run that produced it.
    pub run_id: RunId,
    /// The item being judged.
    pub item_id: ItemId,
    /// The freshness grade.
    pub grade: VerdictGrade,
    /// Why the grade was given.
    pub reason: String,
    /// The canonical replacement URL for a `replace` action.
    pub replacement_url: Option<String>,
    /// The proposed disposition.
    pub proposed_action: VerdictAction,
    /// Current review status.
    pub status: VerdictStatus,
    /// When the finding was recorded.
    pub created_at: OffsetDateTime,
}

/// An untrusted verdict payload, before validation and persistence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewVerdict {
    /// The existing item being judged.
    pub item_id: ItemId,
    /// The freshness grade.
    pub grade: VerdictGrade,
    /// A non-empty explanation.
    pub reason: String,
    /// The replacement URL; required for [`VerdictAction::Replace`].
    pub replacement_url: Option<String>,
    /// The proposed disposition.
    pub proposed_action: VerdictAction,
}

/// A validated verdict waiting to be written with its run metadata.
struct PreparedVerdict {
    item_id: ItemId,
    grade: VerdictGrade,
    reason: String,
    replacement_url: Option<String>,
    proposed_action: VerdictAction,
}

/// Load the item/action pairs already pending in the run's section.
fn pending_pairs_in_section(
    conn: &rusqlite::Connection,
    section_id: SectionId,
) -> Result<HashSet<(ItemId, VerdictAction)>, StoreError> {
    let mut stmt = conn.prepare(
        "SELECT verdicts.item_id, verdicts.proposed_action FROM verdicts \
         JOIN items ON items.id = verdicts.item_id \
         WHERE verdicts.status = 'pending' AND items.section_id = ?1",
    )?;
    let rows = stmt.query_map([section_id.to_string()], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut pairs = HashSet::new();
    for row in rows {
        let (item, action) = row?;
        let item = ItemId::from_str(&item).map_err(id_error)?;
        pairs.insert((item, parse_action(&action)?));
    }
    Ok(pairs)
}

/// Validate one verdict and reserve its pending (item, action) pair.
fn prepare_verdict(
    conn: &rusqlite::Connection,
    input: &NewVerdict,
    section_id: SectionId,
    pending_pairs: &mut HashSet<(ItemId, VerdictAction)>,
) -> Result<PreparedVerdict, StoreError> {
    let reason = input.reason.trim();
    if reason.is_empty() {
        return Err(StoreError::InvalidVerdict(
            "reason cannot be empty".to_string(),
        ));
    }
    if reason.len() > VERDICT_REASON_LIMIT {
        return Err(StoreError::InvalidVerdict(format!(
            "reason exceeds {VERDICT_REASON_LIMIT} bytes"
        )));
    }

    let replacement = match input
        .replacement_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
    {
        Some(url) => {
            Some(canonicalize(url).map_err(|e| StoreError::InvalidVerdict(e.to_string()))?)
        }
        None => None,
    };
    if input.proposed_action == VerdictAction::Replace && replacement.is_none() {
        return Err(StoreError::InvalidVerdict(
            "replace requires a replacement URL".to_string(),
        ));
    }

    let (old_url_key, item_section): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT url_key, section_id FROM items WHERE id = ?1",
            [input.item_id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| StoreError::InvalidVerdict("item does not exist".to_string()))?;
    let expected_section = section_id.to_string();
    if item_section.as_deref() != Some(expected_section.as_str()) {
        return Err(StoreError::VerdictSectionMismatch);
    }

    if let Some(replacement) = &replacement {
        if old_url_key.as_deref() == Some(replacement.key.as_str()) {
            return Err(StoreError::InvalidVerdict(
                "replacement URL must differ from the item URL".to_string(),
            ));
        }
        if let Some(other) = find_id_by_url_key(conn, &replacement.key)? {
            if other != input.item_id {
                return Err(StoreError::InvalidVerdict(
                    "replacement URL already belongs to another item".to_string(),
                ));
            }
        }
    }

    if !pending_pairs.insert((input.item_id, input.proposed_action)) {
        return Err(StoreError::InvalidVerdict(
            "a verdict for this item and action is already pending".to_string(),
        ));
    }

    Ok(PreparedVerdict {
        item_id: input.item_id,
        grade: input.grade,
        reason: reason.to_string(),
        replacement_url: replacement.map(|url| url.url),
        proposed_action: input.proposed_action,
    })
}

impl Store {
    /// Record a batch of verdicts from a running audit run.
    ///
    /// The batch is validated in full and then written in one immediate
    /// transaction. At most [`VERDICTS_PER_RUN`] rows may exist per run (counting
    /// earlier batches) and at most [`VERDICTS_PER_SECTION`] rows may be pending
    /// for the section across runs. A pending verdict is unique per item and
    /// proposed action, so a repeated finding is rejected before anything is
    /// written. Every verdict must name an existing item in the run's section,
    /// reasons are bounded by
    /// [`VERDICT_REASON_LIMIT`] bytes, and `replace` requires a distinct canonical
    /// replacement URL.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the run does not exist,
    /// [`StoreError::WrongRunKind`] if it is not an audit run,
    /// [`StoreError::RunNotRunning`] if it has finished,
    /// [`StoreError::InvalidSection`] if the run's section is gone,
    /// [`StoreError::VerdictSectionMismatch`] if a verdict names an item outside
    /// the run's section,
    /// [`StoreError::AuditCap`] when the batch would exceed a cap,
    /// [`StoreError::InvalidVerdict`] for any invalid or duplicate payload, or
    /// [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn insert_verdicts(
        &self,
        run_id: RunId,
        verdicts: &[NewVerdict],
        now: OffsetDateTime,
    ) -> Result<Vec<Verdict>, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let run = run_on(&tx, run_id)?.ok_or(StoreError::NotFound)?;
        if run.kind != RunKind::Audit {
            return Err(StoreError::WrongRunKind);
        }
        if run.status != RunStatus::Running {
            return Err(StoreError::RunNotRunning);
        }
        if !section_available(&tx, run.section_id)? {
            return Err(StoreError::InvalidSection);
        }

        let existing: u32 = tx.query_row(
            "SELECT count(*) FROM verdicts WHERE run_id = ?1",
            [run.id.to_string()],
            |row| row.get(0),
        )?;
        let batch =
            u32::try_from(verdicts.len()).map_err(|_| StoreError::AuditCap(VERDICTS_PER_RUN))?;
        let total = existing
            .checked_add(batch)
            .ok_or(StoreError::AuditCap(VERDICTS_PER_RUN))?;
        if total > VERDICTS_PER_RUN {
            return Err(StoreError::AuditCap(VERDICTS_PER_RUN));
        }

        let pending_in_section: u32 = tx.query_row(
            "SELECT count(*) FROM verdicts \
             JOIN items ON items.id = verdicts.item_id \
             WHERE verdicts.status = 'pending' AND items.section_id = ?1",
            [run.section_id.to_string()],
            |row| row.get(0),
        )?;
        let total_pending = pending_in_section
            .checked_add(batch)
            .ok_or(StoreError::AuditCap(VERDICTS_PER_SECTION))?;
        if total_pending > VERDICTS_PER_SECTION {
            return Err(StoreError::AuditCap(VERDICTS_PER_SECTION));
        }

        let mut pending_pairs = pending_pairs_in_section(&tx, run.section_id)?;

        let mut prepared = Vec::with_capacity(verdicts.len());
        for input in verdicts {
            prepared.push(prepare_verdict(
                &tx,
                input,
                run.section_id,
                &mut pending_pairs,
            )?);
        }

        let mut recorded = Vec::with_capacity(prepared.len());
        for input in prepared {
            let verdict = Verdict {
                id: VerdictId::new(),
                run_id: run.id,
                item_id: input.item_id,
                grade: input.grade,
                reason: input.reason,
                replacement_url: input.replacement_url,
                proposed_action: input.proposed_action,
                status: VerdictStatus::Pending,
                created_at: now,
            };
            insert_verdict_row(&tx, &verdict)?;
            recorded.push(verdict);
        }

        tx.commit()?;
        Ok(recorded)
    }

    /// Return a verdict by id, if it exists.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn get_verdict(&self, id: VerdictId) -> Result<Option<Verdict>, StoreError> {
        self.with_reader(|conn| verdict_on(conn, id))
    }

    /// List verdicts newest first, optionally filtered by status and the
    /// section of the item they judge.
    ///
    /// Verdicts whose item has since been deleted remain in the unfiltered
    /// history (with no section), while the review queue omits them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn list_verdicts(
        &self,
        status: Option<VerdictStatus>,
        section: Option<SectionId>,
    ) -> Result<Vec<Verdict>, StoreError> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT verdicts.id, verdicts.run_id, verdicts.item_id, verdicts.grade, \
                 verdicts.reason, verdicts.replacement_url, verdicts.proposed_action, \
                 verdicts.status, verdicts.created_at \
                 FROM verdicts LEFT JOIN items ON items.id = verdicts.item_id \
                 WHERE (?1 IS NULL OR verdicts.status = ?1) \
                   AND (?2 IS NULL OR items.section_id = ?2) \
                 ORDER BY verdicts.created_at DESC, verdicts.id DESC",
            )?;
            let rows = stmt.query_map(
                params![
                    status.map(status_str),
                    section.map(|section| section.to_string())
                ],
                verdict_from_row,
            )?;
            rows.collect()
        })
    }

    /// Accept a pending verdict and apply its action.
    ///
    /// `confirm_delete` must be `true` for a [`VerdictAction::Delete`] verdict.
    /// `archive` follows the core state rules and updates only the state and
    /// timestamp. `replace` archives the old item, then queues a new item with
    /// the canonical replacement URL as its title at the same lane and priority.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the verdict or its item is missing,
    /// [`StoreError::VerdictNotPending`] if it was already decided,
    /// [`StoreError::DeleteConfirmationRequired`] when a delete is not
    /// confirmed, [`StoreError::Transition`] if the item cannot be archived,
    /// [`StoreError::InvalidVerdict`] if a replacement is no longer valid, or
    /// [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn accept_verdict(
        &self,
        id: VerdictId,
        confirm_delete: bool,
        now: OffsetDateTime,
    ) -> Result<Option<ItemId>, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let verdict = verdict_on(&tx, id)?.ok_or(StoreError::NotFound)?;
        if verdict.status != VerdictStatus::Pending {
            return Err(StoreError::VerdictNotPending);
        }

        let replacement = match verdict.proposed_action {
            VerdictAction::None => None,
            VerdictAction::Archive => {
                archive_item_on(&tx, verdict.item_id, now)?;
                None
            }
            VerdictAction::Delete => {
                if !confirm_delete {
                    return Err(StoreError::DeleteConfirmationRequired);
                }
                if get_item_on(&tx, verdict.item_id)?.is_none() {
                    return Err(StoreError::NotFound);
                }
                delete_item_keeping_verdict_on(&tx, verdict.item_id, Some(id))?;
                None
            }
            VerdictAction::Replace => Some(replace_item_on(&tx, &verdict, now)?),
        };

        tx.execute(
            "UPDATE verdicts SET status = 'accepted' WHERE id = ?1 AND status = 'pending'",
            [id.to_string()],
        )?;
        tx.commit()?;
        Ok(replacement)
    }

    /// Dismiss a pending verdict without applying its action.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the verdict is missing,
    /// [`StoreError::VerdictNotPending`] if it is not pending, or
    /// [`StoreError::Sqlite`] if the update fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn dismiss_verdict(&self, id: VerdictId) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let verdict = verdict_on(&tx, id)?.ok_or(StoreError::NotFound)?;
        if verdict.status != VerdictStatus::Pending {
            return Err(StoreError::VerdictNotPending);
        }
        tx.execute(
            "UPDATE verdicts SET status = 'dismissed' WHERE id = ?1 AND status = 'pending'",
            [id.to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }
}

/// Archive an item using the core transition rules and a narrow update.
fn archive_item_on(
    conn: &rusqlite::Connection,
    id: ItemId,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    let mut item = get_item_on(conn, id)?.ok_or(StoreError::NotFound)?;
    apply(&mut item, ItemEvent::Archive, now)?;
    let changed = conn.execute(
        "UPDATE items SET state = 'archived', updated_at = MAX(updated_at, ?2) WHERE id = ?1",
        params![id.to_string(), ts_to_text(now)],
    )?;
    if changed == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

/// Archive the old item and queue the replacement at the same lane and priority.
fn replace_item_on(
    conn: &rusqlite::Connection,
    verdict: &Verdict,
    now: OffsetDateTime,
) -> Result<ItemId, StoreError> {
    let replacement = verdict
        .replacement_url
        .as_deref()
        .ok_or_else(|| StoreError::InvalidVerdict("replace requires a URL".to_string()))?;
    let canonical =
        canonicalize(replacement).map_err(|e| StoreError::InvalidVerdict(e.to_string()))?;

    let old = get_item_on(conn, verdict.item_id)?.ok_or(StoreError::NotFound)?;
    let old_key = old
        .url
        .as_deref()
        .map(canonicalize)
        .transpose()
        .map_err(|e| StoreError::InvalidVerdict(e.to_string()))?;
    if old_key.as_ref().map(|url| url.key.as_str()) == Some(canonical.key.as_str()) {
        return Err(StoreError::InvalidVerdict(
            "replacement URL must differ from the item URL".to_string(),
        ));
    }
    if let Some(existing) = find_id_by_url_key(conn, &canonical.key)? {
        if existing != old.id {
            return Err(StoreError::InvalidVerdict(
                "replacement URL already belongs to another item".to_string(),
            ));
        }
    }

    archive_item_on(conn, old.id, now)?;

    let mut replacement = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(canonical.url.clone()),
            title: canonical.url.clone(),
            medium: old.medium,
            section_id: old.section_id,
            est_minutes: old.est_minutes,
        },
        now,
    )
    .map_err(|e| StoreError::InvalidVerdict(e.to_string()))?;
    replacement.priority = old.priority;
    insert_item_row_on(
        conn,
        &replacement,
        Some(&canonical),
        old.priority,
        true,
        now,
    )?;
    Ok(replacement.id)
}

/// Insert one verdict row within the caller's transaction.
fn insert_verdict_row(conn: &rusqlite::Connection, verdict: &Verdict) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO verdicts (id, run_id, item_id, grade, reason, replacement_url, \
         proposed_action, status, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            verdict.id.to_string(),
            verdict.run_id.to_string(),
            verdict.item_id.to_string(),
            grade_str(verdict.grade),
            verdict.reason,
            verdict.replacement_url,
            action_str(verdict.proposed_action),
            status_str(verdict.status),
            ts_to_text(verdict.created_at),
        ],
    )
    .map_err(|error| {
        constraint_error(error, || {
            StoreError::InvalidVerdict("constraint violation".to_string())
        })
    })?;
    Ok(())
}

/// Read one verdict using the caller's connection.
fn verdict_on(conn: &rusqlite::Connection, id: VerdictId) -> rusqlite::Result<Option<Verdict>> {
    conn.query_row(
        "SELECT id, run_id, item_id, grade, reason, replacement_url, proposed_action, \
         status, created_at FROM verdicts WHERE id = ?1",
        [id.to_string()],
        verdict_from_row,
    )
    .optional()
}

/// Decode a verdict from a result row.
pub(crate) fn verdict_from_row(row: &Row<'_>) -> rusqlite::Result<Verdict> {
    let id: String = row.get("id")?;
    let run_id: String = row.get("run_id")?;
    let item_id: String = row.get("item_id")?;
    let grade: String = row.get("grade")?;
    let action: String = row.get("proposed_action")?;
    let status: String = row.get("status")?;
    let created_at: String = row.get("created_at")?;

    Ok(Verdict {
        id: VerdictId::from_str(&id).map_err(id_error)?,
        run_id: RunId::from_str(&run_id).map_err(id_error)?,
        item_id: ItemId::from_str(&item_id).map_err(id_error)?,
        grade: parse_grade(&grade)?,
        reason: row.get("reason")?,
        replacement_url: row.get("replacement_url")?,
        proposed_action: parse_action(&action)?,
        status: parse_status(&status)?,
        created_at: ts_from_text(&created_at)?,
    })
}

const fn grade_str(grade: VerdictGrade) -> &'static str {
    match grade {
        VerdictGrade::Fresh => "fresh",
        VerdictGrade::Dated => "dated",
        VerdictGrade::Superseded => "superseded",
        VerdictGrade::Broken => "broken",
    }
}

fn parse_grade(value: &str) -> rusqlite::Result<VerdictGrade> {
    match value {
        "fresh" => Ok(VerdictGrade::Fresh),
        "dated" => Ok(VerdictGrade::Dated),
        "superseded" => Ok(VerdictGrade::Superseded),
        "broken" => Ok(VerdictGrade::Broken),
        other => Err(unknown_enum("verdict grade", other)),
    }
}

const fn action_str(action: VerdictAction) -> &'static str {
    match action {
        VerdictAction::None => "none",
        VerdictAction::Archive => "archive",
        VerdictAction::Delete => "delete",
        VerdictAction::Replace => "replace",
    }
}

fn parse_action(value: &str) -> rusqlite::Result<VerdictAction> {
    match value {
        "none" => Ok(VerdictAction::None),
        "archive" => Ok(VerdictAction::Archive),
        "delete" => Ok(VerdictAction::Delete),
        "replace" => Ok(VerdictAction::Replace),
        other => Err(unknown_enum("verdict action", other)),
    }
}

const fn status_str(status: VerdictStatus) -> &'static str {
    match status {
        VerdictStatus::Pending => "pending",
        VerdictStatus::Accepted => "accepted",
        VerdictStatus::Dismissed => "dismissed",
    }
}

fn parse_status(value: &str) -> rusqlite::Result<VerdictStatus> {
    match value {
        "pending" => Ok(VerdictStatus::Pending),
        "accepted" => Ok(VerdictStatus::Accepted),
        "dismissed" => Ok(VerdictStatus::Dismissed),
        other => Err(unknown_enum("verdict status", other)),
    }
}
