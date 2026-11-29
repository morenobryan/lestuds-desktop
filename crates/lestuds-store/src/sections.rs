//! Typed queries over the `sections` table.

use std::str::FromStr;

use lestuds_core::{IdGen, Section, SectionId, SectionKind};
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use time::OffsetDateTime;

use crate::error::StoreError;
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
            "INSERT INTO sections (id, name, name_key, kind, position, is_focus, archived_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)",
            params![
                section.id.to_string(),
                section.name,
                name_key,
                kind_str(section.kind),
                section.position,
                section.is_focus,
            ],
        )?;

        tx.commit()?;
        Ok(())
    }

    /// List every non-archived section, ordered by `position` then `id`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn list_sections(&self) -> Result<Vec<Section>, StoreError> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, kind, position, is_focus \
                 FROM sections \
                 WHERE archived_at IS NULL \
                 ORDER BY position, id",
            )?;
            let rows = stmt.query_map([], section_from_row)?;
            rows.collect()
        })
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

/// Find or create a section using the caller's immediate transaction.
pub fn ensure_section_on(
    conn: &Connection,
    name: &str,
    ids: &dyn IdGen,
) -> Result<Section, StoreError> {
    let name_key = section_name_key(name)?;
    if let Some(existing) = conn
        .query_row(
            "SELECT id, name, kind, position, is_focus \
                 FROM sections \
                 WHERE name_key = ?1",
            [&name_key],
            section_from_row,
        )
        .optional()?
    {
        return Ok(existing);
    }

    let position: i32 = conn.query_row(
        "SELECT COALESCE(MAX(position), -1) + 1 FROM sections",
        [],
        |row| row.get(0),
    )?;

    let section = Section {
        id: SectionId::from(ids.new_id()),
        name: name.to_string(),
        kind: SectionKind::Evergreen,
        position,
        is_focus: false,
    };

    conn.execute(
        "INSERT INTO sections (id, name, name_key, kind, position, is_focus, archived_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)",
        params![
            section.id.to_string(),
            section.name,
            name_key,
            kind_str(section.kind),
            section.position,
            section.is_focus,
        ],
    )?;

    Ok(section)
}

/// Compute the `name_key` for a section name: trimmed and lowercased.
///
/// Returns [`StoreError::InvalidSectionName`] when the trimmed name is empty.
fn section_name_key(name: &str) -> Result<String, StoreError> {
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

const fn kind_str(kind: SectionKind) -> &'static str {
    match kind {
        SectionKind::Evergreen => "evergreen",
        SectionKind::FastMoving => "fast-moving",
    }
}

fn parse_kind(kind: &str) -> rusqlite::Result<SectionKind> {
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

fn section_from_row(row: &Row<'_>) -> rusqlite::Result<Section> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let kind: String = row.get(2)?;
    let position: i32 = row.get(3)?;
    let is_focus: bool = row.get(4)?;

    let id = SectionId::from_str(&id).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
    })?;

    Ok(Section {
        id,
        name,
        kind: parse_kind(&kind)?,
        position,
        is_focus,
    })
}
