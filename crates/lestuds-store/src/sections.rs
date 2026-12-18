//! Typed queries over the `sections` table.

use std::str::FromStr;

use lestuds_core::{IdGen, ItemId, Section, SectionId, SectionKind};
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use time::OffsetDateTime;

use crate::error::StoreError;
use crate::items::MoveDirection;
use crate::{lock, Store};

impl Store {
    /// Insert a new section.
    ///
    /// The stored `name_key` is the trimmed, lowercased name, so uniqueness is
    /// case-insensitive and ignores surrounding whitespace. A duplicate name
    /// fails with [`StoreError::DuplicateSection`], and a second `is_focus`
    /// section fails with [`StoreError::DuplicateFocus`]. The checks run inside
    /// one immediate transaction, including across processes.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidSectionName`] if the name is empty after
    /// trimming, [`StoreError::DuplicateSection`] if the name is already taken,
    /// [`StoreError::DuplicateFocus`] if `is_focus` is set and a focus section
    /// already exists, or [`StoreError::Sqlite`] if the insert fails.
    // The writer guard must outlive `tx` (the transaction borrows the
    // connection), and holding the writer lock for the whole transaction is the
    // point: the single writer connection serialises mutations. The lint's
    // "drop it early" suggestion is a false positive here.
    #[allow(clippy::significant_drop_tightening)]
    pub fn insert_section(&self, section: &Section) -> Result<(), StoreError> {
        let name_key = section_name_key(&section.name)?;
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        if name_key_exists(&tx, &name_key)? {
            return Err(StoreError::DuplicateSection);
        }
        if section.is_focus && focus_exists(&tx)? {
            return Err(StoreError::DuplicateFocus);
        }

        tx.execute(
            "INSERT INTO sections (id, name, name_key, kind, position, is_focus, colour, archived_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)",
            params![
                section.id.to_string(),
                section.name,
                name_key,
                kind_str(section.kind),
                section.position,
                section.is_focus,
                section.colour,
            ],
        )?;

        tx.commit()?;
        Ok(())
    }

    /// Insert a named section at the end of the section list with the given kind.
    ///
    /// This is the create path for `POST /api/v1/sections`: unlike
    /// [`Store::ensure_section`], an existing name is a
    /// [`StoreError::DuplicateSection`] rather than being returned. The name is
    /// stored trimmed and `is_focus` is always false; the position is
    /// `max(position) + 1`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidSectionName`] if the trimmed name is empty,
    /// [`StoreError::DuplicateSection`] if the name already exists, or
    /// [`StoreError::Sqlite`] if the query or insert fails.
    // The writer guard is intentionally held for the whole transaction (see
    // `insert_section` for the rationale).
    #[allow(clippy::significant_drop_tightening)]
    pub fn insert_section_with_kind(
        &self,
        name: &str,
        kind: SectionKind,
        ids: &dyn IdGen,
    ) -> Result<Section, StoreError> {
        let trimmed = name.trim();
        let name_key = section_name_key(trimmed)?;
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        if name_key_exists(&tx, &name_key)? {
            return Err(StoreError::DuplicateSection);
        }

        let section = Section {
            id: SectionId::from(ids.new_id()),
            name: trimmed.to_string(),
            kind,
            position: next_position(&tx)?,
            is_focus: false,
            colour: None,
        };
        insert_section_on(&tx, &section, &name_key)?;
        tx.commit()?;
        Ok(section)
    }

    /// Set the single focus section, or clear the focus with `None`.
    ///
    /// One immediate transaction clears every `is_focus` flag and then sets the
    /// target, so there is never a visible state with two focus sections. The
    /// target must exist and not be archived; a rejected call rolls back the
    /// clear, leaving the previous focus in place.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidSection`] if the target is unknown or
    /// archived, or [`StoreError::Sqlite`] if the transaction fails.
    // The writer guard is intentionally held for the whole transaction (see
    // `insert_section` for the rationale).
    #[allow(clippy::significant_drop_tightening)]
    pub fn set_focus(&self, section: Option<SectionId>) -> Result<(), StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        tx.execute("UPDATE sections SET is_focus = 0 WHERE is_focus = 1", [])?;
        if let Some(id) = section {
            let changed = tx.execute(
                "UPDATE sections SET is_focus = 1 WHERE id = ?1 AND archived_at IS NULL",
                [id.to_string()],
            )?;
            if changed == 0 {
                return Err(StoreError::InvalidSection);
            }
        }

        tx.commit()?;
        Ok(())
    }

    /// Return a non-archived section by id.
    ///
    /// Archived sections are treated as missing so auto-file can fall back to the
    /// inbox instead of filing work into a hidden lane.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn get_section(&self, id: SectionId) -> Result<Option<Section>, StoreError> {
        self.with_reader(|conn| {
            conn.query_row(
                "SELECT id, name, kind, position, is_focus, colour \
                 FROM sections \
                 WHERE id = ?1 AND archived_at IS NULL",
                [id.to_string()],
                section_from_row,
            )
            .optional()
        })
    }

    /// List every non-archived section, ordered by `position` then `id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn list_sections(&self) -> Result<Vec<Section>, StoreError> {
        self.with_reader_store(list_sections_on)
    }

    /// Return the section named `name`, creating it if it does not exist yet.
    ///
    /// Lookup is case-insensitive (and whitespace-insensitive) on the stored
    /// `name_key`. A missing section is appended at `max(position) + 1` with
    /// `kind = Evergreen` and `is_focus = false`, using `ids` for the fresh id.
    /// The read-then-insert happens in one write transaction.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidSectionName`] if the name is empty after
    /// trimming, or [`StoreError::Sqlite`] if the query or insert fails.
    // The writer guard is intentionally held for the whole transaction (see
    // `insert_section` for the rationale).
    #[allow(clippy::significant_drop_tightening)]
    pub fn ensure_section(
        &self,
        name: &str,
        ids: &mut dyn IdGen,
        _now: OffsetDateTime,
    ) -> Result<Section, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let section = ensure_section_on(&tx, name, ids)?;
        tx.commit()?;
        Ok(section)
    }
}

/// What [`Store::archive_section`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivedSection {
    /// Items that went back to the Inbox, in no particular order.
    pub moved: Vec<ItemId>,
}

impl Store {
    /// The number of live (queued or reading) items in each lane that has any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn live_item_counts(&self) -> Result<Vec<(SectionId, usize)>, StoreError> {
        self.with_reader_store(|conn| {
            let mut stmt = conn.prepare(
                "SELECT section_id, COUNT(*) FROM items \
                 WHERE section_id IS NOT NULL AND state IN ('queued', 'reading') \
                 GROUP BY section_id",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?;
            let mut counts = Vec::new();
            for row in rows {
                let (id, count) = row?;
                let id = SectionId::from_str(&id).map_err(|e| {
                    rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    )
                })?;
                counts.push((id, usize::try_from(count).unwrap_or(0)));
            }
            Ok(counts)
        })
    }

    /// Create an empty evergreen lane at the end of the lane order.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidSectionName`] for a blank name,
    /// [`StoreError::DuplicateSection`] if a live lane already has the name
    /// (case-insensitively), or [`StoreError::Sqlite`] if the write fails.
    pub fn create_section(&self, name: &str, ids: &dyn IdGen) -> Result<Section, StoreError> {
        self.insert_section_with_kind(name, SectionKind::Evergreen, ids)
    }

    /// Rename a lane. Changing only the case of its own name is allowed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidSectionName`] for a blank name,
    /// [`StoreError::DuplicateSection`] if another lane has the name,
    /// [`StoreError::InvalidSection`] if the lane is unknown or archived, or
    /// [`StoreError::Sqlite`] if the write fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn rename_section(&self, id: SectionId, name: &str) -> Result<Section, StoreError> {
        let trimmed = name.trim();
        let name_key = section_name_key(trimmed)?;
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let taken_by: Option<String> = tx
            .query_row(
                "SELECT id FROM sections WHERE name_key = ?1",
                [&name_key],
                |row| row.get(0),
            )
            .optional()?;
        if taken_by.is_some_and(|other| other != id.to_string()) {
            return Err(StoreError::DuplicateSection);
        }
        let changed = tx.execute(
            "UPDATE sections SET name = ?2, name_key = ?3 \
             WHERE id = ?1 AND archived_at IS NULL",
            params![id.to_string(), trimmed, name_key],
        )?;
        if changed == 0 {
            return Err(StoreError::InvalidSection);
        }
        let section = section_by_id_on(&tx, id)?;
        tx.commit()?;
        Ok(section)
    }

    /// Set a lane's colour index (`0..=7`), or `None` for the automatic
    /// position colour.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidColour`] if the index is above 7,
    /// [`StoreError::InvalidSection`] if the lane is unknown or archived, or
    /// [`StoreError::Sqlite`] if the write fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn set_section_colour(&self, id: SectionId, colour: Option<u8>) -> Result<(), StoreError> {
        if colour.is_some_and(|c| c > 7) {
            return Err(StoreError::InvalidColour);
        }
        let conn = lock(&self.writer);
        let changed = conn.execute(
            "UPDATE sections SET colour = ?2 WHERE id = ?1 AND archived_at IS NULL",
            params![id.to_string(), colour],
        )?;
        if changed == 0 {
            return Err(StoreError::InvalidSection);
        }
        Ok(())
    }

    /// Move a lane one place up or down among the live lanes.
    ///
    /// Every live lane is renumbered `0..n` in the same transaction, so gaps
    /// in `position` are closed. Moving past either end changes nothing but
    /// the renumbering and returns `false`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidSection`] if the lane is unknown or
    /// archived, or [`StoreError::Sqlite`] if the write fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn move_section(
        &self,
        id: SectionId,
        direction: MoveDirection,
    ) -> Result<bool, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut order = list_sections_on(&tx)?;
        let index = order
            .iter()
            .position(|section| section.id == id)
            .ok_or(StoreError::InvalidSection)?;
        let target = match direction {
            MoveDirection::Up => index.checked_sub(1),
            MoveDirection::Down => Some(index + 1).filter(|next| *next < order.len()),
        };
        if let Some(target) = target {
            order.swap(index, target);
        }
        for (position, section) in order.iter().enumerate() {
            tx.execute(
                "UPDATE sections SET position = ?2 WHERE id = ?1",
                params![
                    section.id.to_string(),
                    i32::try_from(position).unwrap_or(i32::MAX)
                ],
            )?;
        }
        tx.commit()?;
        Ok(target.is_some())
    }

    /// Archive a lane: its live items return to the Inbox, done and archived
    /// items keep their history, focus is cleared if it was here, and the name
    /// becomes free for reuse.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidSection`] if the lane is unknown or
    /// already archived, or [`StoreError::Sqlite`] if the transaction fails.
    #[allow(clippy::significant_drop_tightening)]
    pub fn archive_section(
        &self,
        id: SectionId,
        now: OffsetDateTime,
    ) -> Result<ArchivedSection, StoreError> {
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let key = id.to_string();
        let moved = {
            let mut stmt = tx.prepare(
                "SELECT id FROM items WHERE section_id = ?1 \
                 AND state IN ('queued', 'reading') ORDER BY id",
            )?;
            let ids = stmt.query_map([&key], |row| row.get::<_, String>(0))?;
            ids.collect::<rusqlite::Result<Vec<String>>>()?
        };
        let now_text = crate::items::ts_to_text(now);
        tx.execute(
            "UPDATE items SET state = 'inbox', section_id = NULL, snoozed_until = NULL, \
             updated_at = MAX(updated_at, ?2) \
             WHERE section_id = ?1 AND state IN ('queued', 'reading')",
            params![key, now_text],
        )?;
        let changed = tx.execute(
            "UPDATE sections SET archived_at = ?2, is_focus = 0, \
             name_key = name_key || '#archived:' || id \
             WHERE id = ?1 AND archived_at IS NULL",
            params![key, now_text],
        )?;
        if changed == 0 {
            return Err(StoreError::InvalidSection);
        }
        tx.commit()?;
        let moved = moved
            .iter()
            .map(|raw| {
                ItemId::from_str(raw).map_err(|e| {
                    StoreError::Sqlite(rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    ))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ArchivedSection { moved })
    }
}

fn section_by_id_on(conn: &Connection, id: SectionId) -> Result<Section, StoreError> {
    conn.query_row(
        "SELECT id, name, kind, position, is_focus, colour FROM sections WHERE id = ?1",
        [id.to_string()],
        section_from_row,
    )
    .map_err(StoreError::from)
}

/// Find or create a section using the caller's immediate transaction.
pub fn ensure_section_on(
    conn: &Connection,
    name: &str,
    ids: &dyn IdGen,
) -> Result<Section, StoreError> {
    ensure_section_flagged_on(conn, name, ids).map(|(section, _)| section)
}

/// Like [`ensure_section_on`], also reporting whether this call created the row.
pub fn ensure_section_flagged_on(
    conn: &Connection,
    name: &str,
    ids: &dyn IdGen,
) -> Result<(Section, bool), StoreError> {
    let trimmed = name.trim();
    let name_key = section_name_key(trimmed)?;
    // Archiving rewrites the row's `name_key` (see `archive_section`), so an
    // archived lane never matches here and its name can be reused.
    if let Some(existing) = conn
        .query_row(
            "SELECT id, name, kind, position, is_focus, colour \
                 FROM sections \
                 WHERE name_key = ?1",
            [&name_key],
            section_from_row,
        )
        .optional()?
    {
        return Ok((existing, false));
    }

    let section = Section {
        id: SectionId::from(ids.new_id()),
        // Store the canonical trimmed name; the lookup key stays case-insensitive.
        name: trimmed.to_string(),
        kind: SectionKind::Evergreen,
        position: next_position(conn)?,
        is_focus: false,
        colour: None,
    };
    insert_section_on(conn, &section, &name_key)?;

    Ok((section, true))
}

/// Append a section row, reusing the caller's transaction/connection.
fn insert_section_on(
    conn: &Connection,
    section: &Section,
    name_key: &str,
) -> Result<(), StoreError> {
    conn.execute(
        "INSERT INTO sections (id, name, name_key, kind, position, is_focus, colour, archived_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)",
        params![
            section.id.to_string(),
            section.name,
            name_key,
            kind_str(section.kind),
            section.position,
            section.is_focus,
            section.colour,
        ],
    )?;
    Ok(())
}

/// The position for a section appended after every existing section.
fn next_position(conn: &Connection) -> Result<i32, StoreError> {
    conn.query_row(
        "SELECT COALESCE(MAX(position), -1) + 1 FROM sections",
        [],
        |row| row.get(0),
    )
    .map_err(StoreError::from)
}

/// Compute the `name_key` for a section name: trimmed and lowercased.
///
/// Returns [`StoreError::InvalidSectionName`] when the trimmed name is empty.
pub fn section_name_key(name: &str) -> Result<String, StoreError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(StoreError::InvalidSectionName);
    }
    Ok(trimmed.to_lowercase())
}

fn name_key_exists(conn: &rusqlite::Connection, name_key: &str) -> Result<bool, StoreError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sections WHERE name_key = ?1)",
        [name_key],
        |row| row.get(0),
    )
    .map_err(StoreError::from)
}

fn focus_exists(conn: &rusqlite::Connection) -> Result<bool, StoreError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sections WHERE is_focus = 1)",
        [],
        |row| row.get(0),
    )
    .map_err(StoreError::from)
}

pub const fn kind_str(kind: SectionKind) -> &'static str {
    match kind {
        SectionKind::Evergreen => "evergreen",
        SectionKind::FastMoving => "fast-moving",
    }
}

pub fn parse_kind(kind: &str) -> rusqlite::Result<SectionKind> {
    match kind {
        "evergreen" => Ok(SectionKind::Evergreen),
        "fast-moving" => Ok(SectionKind::FastMoving),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            0,
            rusqlite::types::Type::Text,
            format!("unknown section kind {other:?}").into(),
        )),
    }
}

/// List every non-archived section on the caller's connection or snapshot.
pub fn list_sections_on(conn: &Connection) -> Result<Vec<Section>, StoreError> {
    let mut stmt = conn.prepare(
        "SELECT id, name, kind, position, is_focus, colour \
         FROM sections \
         WHERE archived_at IS NULL \
         ORDER BY position, id",
    )?;
    let rows = stmt.query_map([], section_from_row)?;
    rows.collect::<rusqlite::Result<Vec<Section>>>()
        .map_err(StoreError::from)
}

fn section_from_row(row: &Row<'_>) -> rusqlite::Result<Section> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let kind: String = row.get(2)?;
    let position: i32 = row.get(3)?;
    let is_focus: bool = row.get(4)?;
    let colour: Option<u8> = row.get(5)?;

    let id = SectionId::from_str(&id).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })?;

    Ok(Section {
        id,
        name,
        kind: parse_kind(&kind)?,
        position,
        is_focus,
        colour,
    })
}
