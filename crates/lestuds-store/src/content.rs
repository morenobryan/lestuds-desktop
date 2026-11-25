//! Stored extracted content and full-text search over items.

use std::str::FromStr;

use lestuds_core::ItemId;
use rusqlite::types::Type;
use rusqlite::{params, OptionalExtension, Row};

use crate::error::StoreError;
use crate::{lock, Store};

/// Upper bound on the number of hits a search may return. Larger limits are
/// clamped down to this so a hostile caller cannot force an unbounded query.
const MAX_SEARCH_LIMIT: u32 = 500;

/// Stored extracted content for an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Content {
    /// The original, raw HTML as extracted from the source.
    pub html: String,
    /// The readable plain-text rendering, which is what gets indexed.
    pub text: String,
    /// The number of words in `text`.
    pub word_count: u32,
}

/// One matching item returned by [`Store::search`].
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    /// The matching item.
    pub item_id: ItemId,
    /// The item's current title, read from `items` so it is never stale.
    pub title: String,
    /// A fragment of the body surrounding the match.
    pub snippet: String,
    /// Relevance score; higher is a better match (see [`Store::search`]).
    pub score: f64,
}

impl Store {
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
        let mut conn = lock(&self.writer);
        let tx = conn.transaction()?;

        tx.execute(
            "INSERT INTO item_content (item_id, html, text, word_count) \
             VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(item_id) DO UPDATE SET \
                 html = excluded.html, \
                 text = excluded.text, \
                 word_count = excluded.word_count",
            params![
                item_id.to_string(),
                content.html.clone(),
                content.text.clone(),
                i64::from(content.word_count),
            ],
        )?;

        tx.execute(
            "UPDATE items SET word_count = ?1 WHERE id = ?2",
            params![i64::from(content.word_count), item_id.to_string()],
        )?;

        let title = tx.query_row(
            "SELECT title FROM items WHERE id = ?1",
            [item_id.to_string()],
            |row| row.get::<_, String>(0),
        )?;

        tx.execute(
            "DELETE FROM item_fts WHERE item_id = ?1",
            [item_id.to_string()],
        )?;
        tx.execute(
            "INSERT INTO item_fts (item_id, title, body) VALUES (?1, ?2, ?3)",
            params![item_id.to_string(), title, content.text.clone()],
        )?;

        tx.commit()?;
        Ok(())
    }

    /// Return the stored content for an item, if any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Sqlite`] if the query fails.
    pub fn get_content(&self, item_id: ItemId) -> Result<Option<Content>, StoreError> {
        self.with_reader(|conn| {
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
        })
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

        tx.execute(
            "DELETE FROM item_fts WHERE item_id = ?1",
            [item_id.to_string()],
        )?;
        tx.execute("DELETE FROM items WHERE id = ?1", [item_id.to_string()])?;

        tx.commit()?;
        Ok(())
    }

    /// Run a single FTS query with the given, already-escaped match expression.
    fn run_search(&self, match_expr: &str, limit: i64) -> Result<Vec<SearchHit>, StoreError> {
        self.with_reader(|conn| {
            let mut stmt = conn.prepare(
                "SELECT items.id, \
                        items.title, \
                        snippet(item_fts, 2, '[', ']', '…', 12), \
                        -bm25(item_fts) AS score \
                 FROM item_fts \
                 JOIN items ON items.id = item_fts.item_id \
                 WHERE item_fts MATCH ?1 \
                 ORDER BY score DESC \
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![match_expr, limit], hit_from_row)?;
            rows.collect()
        })
    }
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
