//! Applying remote records: the guard, the apply order and the per-kind merge.
//!
//! One call is one immediate transaction on the writer connection. It inserts the
//! `sync_applying` guard row first, so no trigger echoes a remote write into the outbox, and
//! removes it before the commit. Changes the merge makes on its own account (the loser of a
//! duplicate URL or lane name, a focus flag it cleared, an item it moved) are queued with
//! [`enqueue_on`] explicitly, because the other device has to learn about them.

use std::collections::{BTreeMap, BTreeSet};

use lestuds_core::{canonicalize, ItemState};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;

use super::merge::{
    check_item, duplicate_lane_winner, duplicate_url_winner, lanes_to_unfocus, resolve, Local,
    Remote, Winner,
};
use super::outbox::{
    drop_outbox_on, enqueue_on, is_unreadable_row, outbox_row_on, payload_on, set_system_fields_on,
    state_set, KEY_LAST_APPLIED,
};
use super::record::{
    ContentPayload, ItemPayload, ProgressPayload, RecordRef, SectionPayload, SyncKind, SyncRecord,
};
use crate::content::delete_item_on;
use crate::error::StoreError;
use crate::items::{
    extraction_str, fts_replace_on, medium_str, state_str, ts_from_text, ts_to_text,
    FTS_SET_TITLE_SQL,
};
use crate::sections::{kind_str, section_name_key};
use crate::{lock, Store};

/// A record the apply refused, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DroppedRecord {
    /// The record kind.
    pub kind: SyncKind,
    /// The record id as received.
    pub id: String,
    /// What was wrong with it.
    pub reason: String,
}

/// What one [`Store::sync_apply`] call did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyReport {
    /// Records written to the database, including earlier deferred ones that now fit.
    pub applied: u32,
    /// Records waiting for something they depend on, after this call.
    pub deferred: u32,
    /// Records refused as invalid, unreadable, or lost to a duplicate.
    pub dropped: u32,
    /// Records for which the local copy won. They stay queued; the host re-sends them.
    pub local_won: Vec<RecordRef>,
    /// The dropped records with their reasons, for the host's log.
    pub dropped_records: Vec<DroppedRecord>,
}

impl Store {
    /// Apply records that arrived from the server, in one transaction.
    ///
    /// The apply order is sections, items, progress and content, then deletions. Records
    /// that cannot be applied yet go to the deferred table and are retried on every call.
    /// See the design spec for merge rules 1 to 6.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if a statement fails; nothing is applied then.
    #[allow(clippy::significant_drop_tightening)]
    pub fn sync_apply(&self, records: &[SyncRecord]) -> Result<ApplyReport, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("INSERT INTO sync_applying (one) VALUES (1)", [])?;
        let report = Apply::new(&tx).run(records)?;
        tx.execute("DELETE FROM sync_applying", [])?;
        tx.commit()?;
        Ok(report)
    }
}

/// Parse and lowercase a uuid, or `None` when it is not one.
fn normalize_id(raw: &str) -> Option<String> {
    uuid::Uuid::parse_str(raw)
        .ok()
        .map(|u| u.hyphenated().to_string())
}

fn normalize_ts(raw: &str) -> Option<String> {
    ts_from_text(raw).ok().map(ts_to_text)
}

fn normalize_opt_ts(raw: Option<&String>) -> Result<Option<String>, &'static str> {
    raw.map(|s| normalize_ts(s).ok_or("invalid timestamp"))
        .transpose()
}

fn decode<P: serde::de::DeserializeOwned>(rec: &SyncRecord) -> Result<P, String> {
    let payload = rec.payload.clone().ok_or("missing payload")?;
    serde_json::from_value(payload).map_err(|e| format!("unreadable payload: {e}"))
}

/// Deferred records are discarded after this long (30 days, in milliseconds).
const DEFERRED_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;

struct Apply<'c> {
    conn: &'c Connection,
    now: String,
    report: ApplyReport,
    /// When each currently deferred record first arrived, so a retry keeps its age.
    deferred_since: BTreeMap<(SyncKind, String), i64>,
    /// Lanes written this call with a placeholder name key, and the key each is entitled to.
    /// Names are settled once every lane of the batch is in, so a rename or archive in the
    /// batch frees its old name before another lane of the batch claims it.
    unsettled: Vec<(String, String)>,
    /// Items this call deleted. Progress and content for them are dropped, not deferred.
    removed: BTreeSet<String>,
}

impl<'c> Apply<'c> {
    fn new(conn: &'c Connection) -> Self {
        Self {
            conn,
            now: ts_to_text(OffsetDateTime::now_utc()),
            report: ApplyReport::default(),
            deferred_since: BTreeMap::new(),
            unsettled: Vec::new(),
            removed: BTreeSet::new(),
        }
    }

    fn run(mut self, incoming: &[SyncRecord]) -> Result<ApplyReport, StoreError> {
        let work = self.collect(incoming)?;
        let live = |kind: SyncKind| {
            work.values()
                .filter(move |r| r.kind == kind && !r.deleted)
                .collect::<Vec<_>>()
        };

        // Sections: unfocused lanes first, so a focus change in one batch does not clear
        // the lane it is about to set.
        let mut sections = live(SyncKind::Section);
        sections.sort_by_key(|r| {
            let focus =
                r.payload.as_ref().and_then(|p| p.get("is_focus")) == Some(&Value::Bool(true));
            (focus, r.id.clone())
        });
        for rec in sections {
            self.section(rec)?;
        }
        self.settle_lane_names()?;
        // Item deletions go before live items: an item deleted on the other device may have
        // held a URL that a newer item in this very batch recaptured. Lane deletions stay
        // last, so the items that name the lane have been filed under its alias by then.
        let deletions = |kind: SyncKind| {
            work.values()
                .filter(move |r| r.kind == kind && r.deleted)
                .collect::<Vec<_>>()
        };
        for rec in deletions(SyncKind::Item) {
            self.deletion(rec)?;
        }
        for rec in live(SyncKind::Item) {
            self.item(rec)?;
        }
        for rec in live(SyncKind::Progress) {
            self.progress(rec)?;
        }
        for rec in live(SyncKind::Content) {
            self.content(rec)?;
        }
        for kind in [SyncKind::Progress, SyncKind::Content, SyncKind::Section] {
            for rec in deletions(kind) {
                self.deletion(rec)?;
            }
        }

        self.report.deferred =
            self.conn
                .query_row("SELECT COUNT(*) FROM sync_deferred", [], |r| r.get(0))?;
        if !incoming.is_empty() {
            state_set(self.conn, KEY_LAST_APPLIED, Some(&unix_ms().to_string()))?;
        }
        Ok(self.report)
    }

    /// Normalise the incoming records, store their system fields, and merge them with the
    /// deferred ones (an incoming record replaces a deferred one of the same key).
    fn collect(
        &mut self,
        incoming: &[SyncRecord],
    ) -> Result<BTreeMap<(SyncKind, String), SyncRecord>, StoreError> {
        let mut work = BTreeMap::new();
        self.conn.execute(
            "DELETE FROM sync_deferred WHERE deferred_at < ?1",
            [unix_ms() - DEFERRED_TTL_MS],
        )?;
        {
            let mut stmt = self
                .conn
                .prepare("SELECT kind, id, payload, modified_at, deferred_at FROM sync_deferred")?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (kind, id, payload, modified_at, since) in rows {
                if let (Ok(kind), Ok(payload)) = (kind.parse(), serde_json::from_str(&payload)) {
                    self.deferred_since.insert((kind, id.clone()), since);
                    work.insert(
                        (kind, id.clone()),
                        SyncRecord {
                            kind,
                            id,
                            modified_at,
                            deleted: false,
                            payload: Some(payload),
                            system_fields: None,
                        },
                    );
                }
            }
        }
        self.conn.execute("DELETE FROM sync_deferred", [])?;

        for rec in incoming {
            let Some(id) = normalize_id(&rec.id) else {
                self.drop_raw(rec.kind, &rec.id, "id is not a uuid");
                continue;
            };
            let mut rec = rec.clone();
            rec.id = id;
            if rec.deleted {
                rec.payload = None;
                self.conn.execute(
                    "DELETE FROM sync_records WHERE kind = ?1 AND id = ?2",
                    params![rec.kind.as_str(), rec.id],
                )?;
            } else if let Some(fields) = &rec.system_fields {
                set_system_fields_on(self.conn, rec.kind, &rec.id, fields)?;
            }
            work.insert((rec.kind, rec.id.clone()), rec);
        }
        Ok(work)
    }

    // -- bookkeeping --------------------------------------------------------------------

    fn drop_raw(&mut self, kind: SyncKind, id: &str, reason: &str) {
        self.report.dropped += 1;
        self.report.dropped_records.push(DroppedRecord {
            kind,
            id: id.to_string(),
            reason: reason.to_string(),
        });
    }

    #[allow(clippy::unnecessary_wraps)] // lets callers `return self.drop_record(..)`
    fn drop_record(&mut self, rec: &SyncRecord, reason: &str) -> Result<(), StoreError> {
        self.drop_raw(rec.kind, &rec.id, reason);
        Ok(())
    }

    fn defer(&self, rec: &SyncRecord) -> Result<(), StoreError> {
        let payload = rec
            .payload
            .as_ref()
            .map_or_else(String::new, Value::to_string);
        let since = self
            .deferred_since
            .get(&(rec.kind, rec.id.clone()))
            .copied()
            .unwrap_or_else(unix_ms);
        self.conn.execute(
            "INSERT OR REPLACE INTO sync_deferred (kind, id, payload, modified_at, deferred_at) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![rec.kind.as_str(), rec.id, payload, rec.modified_at, since],
        )?;
        Ok(())
    }

    /// Rules 1 and 2 against this record's outbox row.
    fn decide(&self, rec: &SyncRecord) -> Result<Winner, StoreError> {
        let row = outbox_row_on(self.conn, rec.kind, &rec.id)?;
        let tie = matches!(row, Some((at, false)) if !rec.deleted && at == rec.modified_at);
        let local_payload = if tie {
            match payload_on(self.conn, rec.kind, &rec.id) {
                Ok(payload) => payload,
                // A local row that cannot be read cannot be compared; the remote copy
                // replaces it rather than failing the whole batch.
                Err(e) if is_unreadable_row(&e) => return Ok(Winner::Remote),
                Err(e) => return Err(e),
            }
        } else {
            None
        };
        let local = row.map(|(modified_at, deleted)| Local {
            modified_at,
            deleted,
            payload: local_payload.as_ref(),
        });
        Ok(resolve(
            local.as_ref(),
            &Remote {
                modified_at: rec.modified_at,
                deleted: rec.deleted,
                payload: rec.payload.as_ref(),
            },
        ))
    }

    /// Run the merge decision. `true` means the remote copy should be applied; otherwise the
    /// local copy won and is reported.
    fn remote_wins(&mut self, rec: &SyncRecord) -> Result<bool, StoreError> {
        if self.decide(rec)? == Winner::Remote {
            Ok(true)
        } else {
            self.report.local_won.push(rec.key());
            Ok(false)
        }
    }

    fn applied(&mut self, rec: &SyncRecord) -> Result<(), StoreError> {
        self.report.applied += 1;
        drop_outbox_on(self.conn, rec.kind, &rec.id)?;
        Ok(())
    }

    fn item_exists(&self, id: &str) -> Result<bool, StoreError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM items WHERE id = ?1)",
            [id],
            |r| r.get(0),
        )?)
    }

    fn section_exists(&self, id: &str) -> Result<bool, StoreError> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sections WHERE id = ?1)",
            [id],
            |r| r.get(0),
        )?)
    }

    /// Follow the lane aliases left by duplicate-name merges.
    fn resolve_section(&self, id: &str) -> Result<String, StoreError> {
        let mut current = id.to_string();
        for _ in 0..8 {
            let next: Option<String> = self
                .conn
                .query_row(
                    "SELECT to_id FROM sync_aliases WHERE kind = 'section' AND from_id = ?1",
                    [&current],
                    |r| r.get(0),
                )
                .optional()?;
            match next {
                Some(next) if next != current => current = next,
                _ => break,
            }
        }
        Ok(current)
    }

    // -- sections -----------------------------------------------------------------------

    fn section(&mut self, rec: &SyncRecord) -> Result<(), StoreError> {
        let p: SectionPayload = match decode(rec) {
            Ok(p) => p,
            Err(reason) => return self.drop_record(rec, &reason),
        };
        let name = p.name.trim().to_string();
        let Ok(name_key) = section_name_key(&name) else {
            return self.drop_record(rec, "lane name is blank");
        };
        if p.colour.is_some_and(|c| c > 7) {
            return self.drop_record(rec, "lane colour out of range");
        }
        let Ok(archived_at) = normalize_opt_ts(p.archived_at.as_ref()) else {
            return self.drop_record(rec, "invalid timestamp");
        };
        if !self.remote_wins(rec)? {
            return Ok(());
        }
        // A lane that lost a duplicate-name merge stays gone, whatever the other device says.
        if self.resolve_section(&rec.id)? != rec.id {
            return self.drop_record(rec, "lane was merged into another lane");
        }

        let archived = archived_at.is_some();
        let focus = p.is_focus && !archived;
        let others = self.focus_lanes()?;
        let borrowed: Vec<(&str, bool)> = others.iter().map(|(id, f)| (id.as_str(), *f)).collect();
        for id in lanes_to_unfocus(&borrowed, &rec.id, focus) {
            self.conn
                .execute("UPDATE sections SET is_focus = 0 WHERE id = ?1", [id])?;
            enqueue_on(self.conn, SyncKind::Section, id, false)?;
        }

        // A live lane waits under a placeholder key until `settle_lane_names`.
        let stored_key = if archived {
            format!("{name_key}#archived:{}", rec.id)
        } else {
            self.unsettled.push((rec.id.clone(), name_key));
            format!("~unsettled:{}", rec.id)
        };
        self.conn.execute(
            "INSERT INTO sections (id, name, name_key, kind, position, is_focus, colour, archived_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
             ON CONFLICT (id) DO UPDATE SET name = excluded.name, name_key = excluded.name_key, \
                 kind = excluded.kind, position = excluded.position, is_focus = excluded.is_focus, \
                 colour = excluded.colour, archived_at = excluded.archived_at",
            params![
                rec.id,
                name,
                stored_key,
                kind_str(p.kind),
                i32::try_from(p.position).unwrap_or(if p.position < 0 { i32::MIN } else { i32::MAX }),
                focus,
                p.colour,
                archived_at,
            ],
        )?;
        self.applied(rec)
    }

    /// Rule 4, once every lane of the batch is written: give each its name. When another lane
    /// holds it, the smaller id keeps the name and the other folds into it.
    fn settle_lane_names(&mut self) -> Result<(), StoreError> {
        let mut unsettled = std::mem::take(&mut self.unsettled);
        unsettled.sort();
        for (id, name_key) in unsettled {
            if !self.section_exists(&id)? {
                continue;
            }
            let other: Option<String> = self
                .conn
                .query_row(
                    "SELECT id FROM sections WHERE name_key = ?1 AND id != ?2",
                    params![name_key, id],
                    |r| r.get(0),
                )
                .optional()?;
            match other {
                Some(other) if duplicate_lane_winner(&other, &id) == Winner::Local => {
                    // The lane already here keeps the name; this one folds into it.
                    self.fold_lane(&id, &other)?;
                }
                Some(other) => {
                    // Free the name key for this lane; the loser folds in afterwards.
                    self.conn.execute(
                        "UPDATE sections SET name_key = '~merged:' || id WHERE id = ?1",
                        [&other],
                    )?;
                    self.set_lane_key(&id, &name_key)?;
                    self.fold_lane(&other, &id)?;
                }
                None => self.set_lane_key(&id, &name_key)?,
            }
        }
        Ok(())
    }

    fn set_lane_key(&self, id: &str, name_key: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE sections SET name_key = ?2 WHERE id = ?1",
            params![id, name_key],
        )?;
        Ok(())
    }

    /// The other lanes with their focus flag.
    fn focus_lanes(&self) -> Result<Vec<(String, bool)>, StoreError> {
        Ok(self
            .conn
            .prepare("SELECT id, is_focus FROM sections")?
            .query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? == 1)))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Rule 4: `loser` loses its name to `winner`. Its items, runs and suggestions move to
    /// the winner, the row goes (when it exists), and both the alias and the deletion are
    /// recorded so the other device and later records agree.
    fn fold_lane(&self, loser: &str, winner: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO sync_aliases (kind, from_id, to_id) VALUES ('section', ?1, ?2)",
            params![loser, winner],
        )?;
        self.conn.execute(
            "UPDATE sync_aliases SET to_id = ?2 WHERE kind = 'section' AND to_id = ?1",
            params![loser, winner],
        )?;
        let moved: Vec<String> = self
            .conn
            .prepare("SELECT id FROM items WHERE section_id = ?1")?
            .query_map([loser], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let was_focus: bool = self
            .conn
            .query_row(
                "SELECT is_focus FROM sections WHERE id = ?1",
                [loser],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false);
        if self.section_exists(winner)? {
            self.conn.execute(
                "UPDATE items SET section_id = ?2 WHERE section_id = ?1",
                params![loser, winner],
            )?;
            for id in &moved {
                enqueue_on(self.conn, SyncKind::Item, id, false)?;
            }
            self.conn.execute(
                "UPDATE runs SET section_id = ?2 WHERE section_id = ?1",
                params![loser, winner],
            )?;
            self.conn.execute(
                "UPDATE suggestions SET section_id = ?2 WHERE section_id = ?1",
                params![loser, winner],
            )?;
            self.conn
                .execute("DELETE FROM sections WHERE id = ?1", [loser])?;
            if was_focus {
                // The focus follows the name onto the lane that kept it.
                self.conn
                    .execute("UPDATE sections SET is_focus = 1 WHERE id = ?1", [winner])?;
                enqueue_on(self.conn, SyncKind::Section, winner, false)?;
            }
        }
        enqueue_on(self.conn, SyncKind::Section, loser, true)?;
        Ok(())
    }

    // -- items --------------------------------------------------------------------------

    #[allow(clippy::too_many_lines)]
    fn item(&mut self, rec: &SyncRecord) -> Result<(), StoreError> {
        let mut p: ItemPayload = match decode(rec) {
            Ok(p) => p,
            Err(reason) => return self.drop_record(rec, &reason),
        };
        match Self::normalize_item(&mut p) {
            Ok(()) => {}
            Err(reason) => return self.drop_record(rec, reason),
        }
        let remapped = match p.section_id.as_deref() {
            Some(raw) => {
                let resolved = self.resolve_section(raw)?;
                let changed = resolved != raw;
                p.section_id = Some(resolved);
                changed
            }
            None => false,
        };
        if let Err(invalid) = check_item(&p) {
            return self.drop_record(rec, invalid.reason());
        }
        let canonical = match p.url.as_deref().map(canonicalize).transpose() {
            Ok(c) => c,
            Err(e) => return self.drop_record(rec, &format!("invalid url: {e}")),
        };
        if !self.remote_wins(rec)? {
            return Ok(());
        }
        if let Some(section) = p.section_id.as_deref() {
            if !self.section_exists(section)? {
                // The remote copy won; the local one is stale and must not be sent over it.
                drop_outbox_on(self.conn, rec.kind, &rec.id)?;
                return self.defer(rec);
            }
        }

        if let Some(canonical) = &canonical {
            if !self.settle_duplicate_url(rec, &p, &canonical.key)? {
                return Ok(());
            }
        }

        let existed = self.item_exists(&rec.id)?;
        self.conn.execute(
            "INSERT INTO items (id, url, url_key, title, byline, site, medium, section_id, \
                 est_minutes, total_minutes, state, priority, progress, position_hint, \
                 total_pages, snoozed_until, extraction_status, word_count, notes, added_at, \
                 last_opened_at, started_at, finished_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 0.0, NULL, ?13, ?14, \
                 ?15, ?16, ?17, ?18, NULL, ?19, ?20, ?21) \
             ON CONFLICT (id) DO UPDATE SET url = excluded.url, url_key = excluded.url_key, \
                 title = excluded.title, byline = excluded.byline, site = excluded.site, \
                 medium = excluded.medium, section_id = excluded.section_id, \
                 est_minutes = excluded.est_minutes, total_minutes = excluded.total_minutes, \
                 state = excluded.state, priority = excluded.priority, \
                 total_pages = excluded.total_pages, snoozed_until = excluded.snoozed_until, \
                 extraction_status = excluded.extraction_status, word_count = excluded.word_count, \
                 notes = excluded.notes, added_at = excluded.added_at, \
                 started_at = excluded.started_at, finished_at = excluded.finished_at, \
                 updated_at = MAX(items.updated_at, excluded.updated_at)",
            params![
                rec.id,
                canonical.as_ref().map(|c| &c.url),
                canonical.as_ref().map(|c| &c.key),
                p.title,
                p.byline,
                p.site,
                medium_str(p.medium),
                p.section_id,
                p.est_minutes,
                p.total_minutes,
                state_str(p.state),
                p.priority,
                p.total_pages,
                p.snoozed_until,
                extraction_str(p.extraction_status),
                p.word_count,
                p.notes,
                p.added_at,
                p.started_at,
                p.finished_at,
                self.now,
            ],
        )?;
        if existed {
            let changed = self
                .conn
                .execute(FTS_SET_TITLE_SQL, params![p.title, rec.id])?;
            if changed == 0 {
                fts_replace_on(self.conn, &rec.id, &p.title, "")?;
            }
        } else {
            fts_replace_on(self.conn, &rec.id, &p.title, "")?;
        }
        if remapped {
            // The server still has the old lane on this record; send the corrected one.
            self.report.applied += 1;
            enqueue_on(self.conn, SyncKind::Item, &rec.id, false)?;
            Ok(())
        } else {
            self.applied(rec)
        }
    }

    /// Validate ids and timestamps of an incoming item and put them in canonical form.
    fn normalize_item(p: &mut ItemPayload) -> Result<(), &'static str> {
        if let Some(section) = &p.section_id {
            p.section_id = Some(normalize_id(section).ok_or("lane id is not a uuid")?);
        }
        p.added_at = normalize_ts(&p.added_at).ok_or("invalid timestamp")?;
        p.snoozed_until = normalize_opt_ts(p.snoozed_until.as_ref())?;
        p.started_at = normalize_opt_ts(p.started_at.as_ref())?;
        p.finished_at = normalize_opt_ts(p.finished_at.as_ref())?;
        Ok(())
    }

    /// Rule 3. Returns `true` when the incoming item may be written (no other item holds its
    /// URL, or it won and the other was deleted) and `false` when it lost and was dropped.
    fn settle_duplicate_url(
        &mut self,
        rec: &SyncRecord,
        incoming: &ItemPayload,
        key: &str,
    ) -> Result<bool, StoreError> {
        let existing: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT id, added_at FROM items WHERE url_key = ?1 AND id != ?2",
                params![key, rec.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((existing_id, existing_added)) = existing else {
            return Ok(true);
        };
        let (Ok(existing_at), Ok(incoming_at)) = (
            ts_from_text(&existing_added),
            ts_from_text(&incoming.added_at),
        ) else {
            self.drop_record(rec, "invalid timestamp")?;
            return Ok(false);
        };
        if duplicate_url_winner((existing_at, &existing_id), (incoming_at, &rec.id))
            == Winner::Local
        {
            // The item here keeps the URL. Remove the incoming one from the server.
            self.drop_record(rec, &format!("duplicate url, kept item {existing_id}"))?;
            if self.item_exists(&rec.id)? {
                // An item already here that now loses its URL goes too, on both devices.
                self.remove_item(&rec.id, true)?;
            } else {
                for kind in [SyncKind::Item, SyncKind::Progress, SyncKind::Content] {
                    enqueue_on(self.conn, kind, &rec.id, true)?;
                }
            }
            self.forget_deferred(&rec.id)?;
            return Ok(false);
        }
        self.remove_item(&existing_id, true)?;
        Ok(true)
    }

    /// Delete an item, and with `tell_peers` queue the tombstones of its records.
    fn remove_item(&self, id: &str, tell_peers: bool) -> Result<(), StoreError> {
        let had_content: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM item_content WHERE item_id = ?1)",
            [id],
            |r| r.get(0),
        )?;
        if let Ok(item_id) = id.parse() {
            delete_item_on(self.conn, item_id)?;
        }
        self.conn.execute(
            "DELETE FROM sync_outbox WHERE id = ?1 AND kind IN ('item', 'progress', 'content')",
            [id],
        )?;
        if tell_peers {
            enqueue_on(self.conn, SyncKind::Item, id, true)?;
            enqueue_on(self.conn, SyncKind::Progress, id, true)?;
            if had_content {
                enqueue_on(self.conn, SyncKind::Content, id, true)?;
            }
        }
        Ok(())
    }

    fn forget_deferred(&self, id: &str) -> Result<(), StoreError> {
        self.conn.execute(
            "DELETE FROM sync_deferred WHERE id = ?1 AND kind IN ('item', 'progress', 'content')",
            [id],
        )?;
        Ok(())
    }

    // -- progress and content ---------------------------------------------------------------

    /// For a record that belongs to an item: apply it only once the item is here. Until then
    /// it waits, even when the item was deleted here with the deletion still unsent, because
    /// a newer edit of the item may be about to bring it back.
    fn needs_item(&self, rec: &SyncRecord) -> Result<bool, StoreError> {
        if self.item_exists(&rec.id)? {
            return Ok(true);
        }
        if self.removed.contains(&rec.id) {
            return Ok(false);
        }
        self.defer(rec)?;
        Ok(false)
    }

    fn progress(&mut self, rec: &SyncRecord) -> Result<(), StoreError> {
        let p: ProgressPayload = match decode(rec) {
            Ok(p) => p,
            Err(reason) => return self.drop_record(rec, &reason),
        };
        if !(0.0..=1.0).contains(&p.progress) {
            return self.drop_record(rec, "progress out of range");
        }
        let Ok(last_opened) = normalize_opt_ts(p.last_opened_at.as_ref()) else {
            return self.drop_record(rec, "invalid timestamp");
        };
        if !self.needs_item(rec)? || !self.remote_wins(rec)? {
            return Ok(());
        }
        self.conn.execute(
            "UPDATE items SET progress = ?2, position_hint = ?3, last_opened_at = ?4 WHERE id = ?1",
            params![rec.id, p.progress, p.position_hint, last_opened],
        )?;
        self.applied(rec)
    }

    fn content(&mut self, rec: &SyncRecord) -> Result<(), StoreError> {
        let p: ContentPayload = match decode(rec) {
            Ok(p) => p,
            Err(reason) => return self.drop_record(rec, &reason),
        };
        if !self.needs_item(rec)? || !self.remote_wins(rec)? {
            return Ok(());
        }
        self.conn.execute(
            "INSERT INTO item_content (item_id, html, text, word_count, extracted_title) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT (item_id) DO UPDATE SET html = excluded.html, text = excluded.text, \
                 word_count = excluded.word_count, extracted_title = excluded.extracted_title",
            params![rec.id, p.html, p.text, p.word_count, p.extracted_title],
        )?;
        self.reindex(&rec.id, &p.text)?;
        self.applied(rec)
    }

    /// Rewrite the item's full-text row through the store's content path.
    fn reindex(&self, id: &str, body: &str) -> Result<(), StoreError> {
        let title: String =
            self.conn
                .query_row("SELECT title FROM items WHERE id = ?1", [id], |r| r.get(0))?;
        crate::content::replace_search_on(self.conn, id, &title, body)?;
        Ok(())
    }

    // -- deletions ----------------------------------------------------------------------

    fn deletion(&mut self, rec: &SyncRecord) -> Result<(), StoreError> {
        if !self.remote_wins(rec)? {
            return Ok(());
        }
        match rec.kind {
            SyncKind::Item => {
                self.remove_item(&rec.id, false)?;
                self.forget_deferred(&rec.id)?;
                self.removed.insert(rec.id.clone());
            }
            SyncKind::Progress => {
                // A deleted progress record means "no progress": back to the defaults.
                self.conn.execute(
                    "UPDATE items SET progress = 0.0, position_hint = NULL, last_opened_at = NULL \
                     WHERE id = ?1",
                    [&rec.id],
                )?;
                self.conn.execute(
                    "DELETE FROM sync_deferred WHERE kind = 'progress' AND id = ?1",
                    [&rec.id],
                )?;
            }
            SyncKind::Content => {
                let gone = self
                    .conn
                    .execute("DELETE FROM item_content WHERE item_id = ?1", [&rec.id])?;
                if gone > 0 {
                    self.reindex(&rec.id, "")?;
                }
                self.conn.execute(
                    "DELETE FROM sync_deferred WHERE kind = 'content' AND id = ?1",
                    [&rec.id],
                )?;
            }
            SyncKind::Section => self.delete_remote_lane(&rec.id)?,
        }
        self.applied(rec)
    }

    /// A remote lane deletion (the other device folded the lane into a duplicate, or a newer
    /// client removed it). Items, runs and suggestions that still point at it move to the lane
    /// it was merged into. With no such lane the items go back to the inbox, because an item
    /// outside the inbox must name a lane, and the runs and suggestions are dropped. An item
    /// that was done or archived keeps its `finished_at`, as it does when its lane is archived
    /// locally, so its history is not lost, and a queued or reading one keeps its own times.
    /// Then the row goes.
    fn delete_remote_lane(&self, id: &str) -> Result<(), StoreError> {
        if !self.section_exists(id)? {
            return Ok(());
        }
        let target = self.resolve_section(id)?;
        let target = (target != id && self.section_exists(&target)?).then_some(target);
        let referencing: Vec<String> = self
            .conn
            .prepare("SELECT id FROM items WHERE section_id = ?1")?
            .query_map([id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        if let Some(target) = &target {
            self.conn.execute(
                "UPDATE items SET section_id = ?2 WHERE section_id = ?1",
                params![id, target],
            )?;
            self.conn.execute(
                "UPDATE runs SET section_id = ?2 WHERE section_id = ?1",
                params![id, target],
            )?;
            self.conn.execute(
                "UPDATE suggestions SET section_id = ?2 WHERE section_id = ?1",
                params![id, target],
            )?;
        } else {
            self.conn.execute(
                "UPDATE items SET state = ?3, section_id = NULL, snoozed_until = NULL, \
                     updated_at = MAX(updated_at, ?2) \
                 WHERE section_id = ?1",
                params![id, self.now, state_str(ItemState::Inbox)],
            )?;
            self.conn
                .execute("DELETE FROM suggestions WHERE section_id = ?1", [id])?;
            self.conn
                .execute("DELETE FROM runs WHERE section_id = ?1", [id])?;
        }
        for item in &referencing {
            enqueue_on(self.conn, SyncKind::Item, item, false)?;
        }
        self.conn
            .execute("DELETE FROM sections WHERE id = ?1", [id])?;
        Ok(())
    }
}

fn unix_ms() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis()),
    )
    .unwrap_or(0)
}
