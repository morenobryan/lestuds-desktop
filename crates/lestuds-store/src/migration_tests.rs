//! Tests for the migration runner and the rebuild migration 0005 (Course kind).

use std::collections::BTreeMap;

use rusqlite::types::Value;
use rusqlite::Connection;

use super::{apply_migrations, open_file_connection, Migration, MIGRATIONS};

fn open(dir: &tempfile::TempDir) -> Connection {
    open_file_connection(&dir.path().join("t.db")).expect("open")
}

fn version(conn: &Connection) -> i64 {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}

fn foreign_keys(conn: &Connection) -> i64 {
    conn.query_row("PRAGMA foreign_keys", [], |r| r.get(0))
        .unwrap()
}

/// Every row of every table (shadow tables of the FTS index included), as debug strings,
/// sorted so that comparison does not depend on scan order.
fn dump_rows(conn: &Connection) -> BTreeMap<String, Vec<String>> {
    let names: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut out = BTreeMap::new();
    for name in names {
        let mut stmt = conn.prepare(&format!("SELECT * FROM \"{name}\"")).unwrap();
        let cols = stmt.column_count();
        let mut rows: Vec<String> = stmt
            .query_map([], |r| {
                Ok((0..cols)
                    .map(|i| format!("{:?}", r.get::<_, Value>(i).unwrap()))
                    .collect::<Vec<_>>()
                    .join("|"))
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        rows.sort();
        out.insert(name, rows);
    }
    out
}

/// Index name -> CREATE statement, for every explicit index.
fn index_sql(conn: &Connection) -> BTreeMap<String, String> {
    conn.prepare("SELECT name, sql FROM sqlite_schema WHERE type = 'index' AND sql IS NOT NULL")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn all_index_names(conn: &Connection) -> Vec<String> {
    let mut v: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'index'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    v.sort();
    v
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// Name, type, not-null, default and primary-key position of every column of the rebuilt tables.
fn column_defs(conn: &Connection) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for table in ["items", "suggestions"] {
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .unwrap();
        let rows = stmt
            .query_map([], |r| {
                Ok(format!(
                    "{}:{}:{}:{:?}:{}",
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, i64>(5)?
                ))
            })
            .unwrap();
        out.extend(rows.map(|c| (table.to_string(), c.unwrap())));
    }
    out
}

const POPULATE: &str = "
INSERT INTO sections (id, name, name_key, kind, position, is_focus, archived_at, colour)
  VALUES ('s1', 'Focus', 'focus', 'evergreen', 0, 1, NULL, 3),
         ('s2', 'Fast', 'fast', 'fast-moving', 1, 0, '2026-01-02T03:04:05Z', NULL);
INSERT INTO items (id, url, url_key, title, byline, site, medium, section_id, est_minutes,
    total_minutes, state, priority, progress, position_hint, total_pages, snoozed_until,
    extraction_status, word_count, notes, added_at, last_opened_at, started_at, finished_at,
    updated_at)
  VALUES
  ('i1', 'https://a.example/x', 'a.example/x', 'Full row', 'By Me', 'a.example', 'paper', 's1',
   12, 30, 'reading', 2.5, 0.37, 'm', 310, '2027-01-01T00:00:00Z', 'ok', 4200, 'some notes',
   '2026-01-01T00:00:00Z', '2026-01-02T00:00:00Z', '2026-01-03T00:00:00Z',
   '2026-01-04T00:00:00Z', '2026-01-05T00:00:00Z'),
  ('i2', NULL, NULL, 'Sparse project', NULL, NULL, 'project', NULL, NULL, NULL, 'inbox', 1.0,
   0.0, NULL, NULL, NULL, 'manual', NULL, NULL, '2026-02-01T00:00:00Z', NULL, NULL, NULL,
   '2026-02-01T00:00:00Z'),
  ('i3', 'https://v.example/y', 'v.example/y', 'Video', NULL, 'v.example', 'video', 's2', 5,
   NULL, 'queued', 0.5, 1.0, NULL, NULL, NULL, 'failed', 0, '', '2026-03-01T00:00:00Z', NULL,
   NULL, NULL, '2026-03-01T00:00:00Z');
INSERT INTO item_content (item_id, html, text, word_count, extracted_title)
  VALUES ('i1', '<p>hello</p>', 'hello', 1, 'Extracted'), ('i3', '<p>v</p>', 'v', 1, NULL);
INSERT INTO item_fts (item_id, title, body) VALUES ('i1', 'Full row', 'hello'),
  ('i3', 'Video', 'v');
INSERT INTO jobs (id, kind, item_id, attempts, last_error, run_after, lease_until)
  VALUES ('j1', 'extract', 'i1', 2, 'boom', '2026-01-01T00:00:00Z', '2026-01-01T00:01:00Z'),
         ('j2', 'extract', 'i3', 0, NULL, '2026-01-01T00:00:00Z', NULL),
         ('j3', 'backup', NULL, 0, NULL, '2026-01-01T00:00:00Z', NULL);
INSERT INTO restored_items (item_id, restored_at) VALUES ('i1', '2026-01-06T00:00:00Z');
INSERT INTO runs (id, kind, section_id, status, started_at, finished_at, log_excerpt,
    proposal_count)
  VALUES ('r1', 'refresh', 's1', 'finished', '2026-01-01T00:00:00Z', '2026-01-01T00:05:00Z',
          'log', 2),
         ('r2', 'audit', 's2', 'running', '2026-01-02T00:00:00Z', NULL, NULL, 0);
INSERT INTO suggestions (id, run_id, section_id, url, url_key, title, medium, est_minutes,
    rationale, source, status, existing_item_id, created_at)
  VALUES
  ('g1', 'r1', 's1', 'https://a.example/x', 'a.example/x', 'Dup', 'paper', 9, 'why', 'src',
   'duplicate', 'i1', '2026-01-01T00:00:00Z'),
  ('g2', 'r1', 's1', 'https://n.example/z', 'n.example/z', 'New', 'project', NULL, 'because',
   NULL, 'pending', NULL, '2026-01-01T00:00:00Z'),
  ('g3', 'r1', 's2', 'https://q.example/w', 'q.example/w', 'Acc', 'book', 3, 'r', NULL,
   'accepted', 'i3', '2026-01-01T00:00:00Z');
INSERT INTO verdicts (id, run_id, item_id, grade, reason, replacement_url, proposed_action,
    status, created_at)
  VALUES ('d1', 'r2', 'i1', 'dated', 'old', 'https://new.example', 'replace', 'pending',
          '2026-01-01T00:00:00Z');
";

#[test]
#[allow(clippy::too_many_lines)] // One linear scenario: build, populate, upgrade, assert.
fn version_four_database_upgrades_to_five_without_losing_anything() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = open(&dir);
    assert_eq!(foreign_keys(&conn), 1);
    apply_migrations(&mut conn, &MIGRATIONS[..4]).unwrap();
    assert_eq!(version(&conn), 4);
    conn.execute_batch(POPULATE).unwrap();
    // Sanity: the fixture really populates every table that references items/suggestions.
    for table in [
        "items",
        "item_content",
        "item_fts",
        "jobs",
        "restored_items",
        "suggestions",
        "verdicts",
        "runs",
        "sections",
    ] {
        assert!(count(&conn, table) > 0, "{table} must be populated");
    }

    let rows_before = dump_rows(&conn);
    let indexes_before = index_sql(&conn);
    let index_names_before = all_index_names(&conn);
    let columns_before = column_defs(&conn);
    assert!(
        conn.execute(
            "INSERT INTO items (id, title, medium, state, extraction_status, added_at, updated_at) \
             VALUES ('c', 't', 'course', 'inbox', 'manual', 'x', 'x')",
            []
        )
        .is_err(),
        "v4 does not know course"
    );

    apply_migrations(&mut conn, &MIGRATIONS[..6]).unwrap();

    assert_eq!(version(&conn), 6);
    assert_eq!(foreign_keys(&conn), 1, "foreign keys restored");
    assert_eq!(
        dump_rows(&conn),
        rows_before,
        "every row and column unchanged"
    );
    assert_eq!(
        index_sql(&conn),
        indexes_before,
        "indexes identical by name and SQL"
    );
    assert_eq!(
        all_index_names(&conn),
        index_names_before,
        "autoindexes too"
    );
    let columns_after = column_defs(&conn);
    assert_eq!(
        columns_after, columns_before,
        "column names, types, defaults, pks"
    );
    assert_eq!(count(&conn, "item_content"), 2);
    assert_eq!(count(&conn, "jobs"), 3);
    assert_eq!(count(&conn, "restored_items"), 1);
    let linked: Option<String> = conn
        .query_row(
            "SELECT existing_item_id FROM suggestions WHERE id = 'g1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(linked.as_deref(), Some("i1"), "SET NULL link survived");

    let fk_rows: i64 = conn
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .query_map([], |_| Ok(()))
        .unwrap()
        .count()
        .try_into()
        .unwrap();
    assert_eq!(fk_rows, 0);
    let integrity: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(integrity, "ok");

    // The foreign keys that point at the rebuilt tables still point at them by name.
    let parents: Vec<String> = conn
        .prepare("SELECT DISTINCT \"table\" FROM pragma_foreign_key_list('item_content')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(parents, ["items"]);

    // New behaviour: course (0005) and podcast (0006) accepted in both tables, unknown
    // medium still rejected.
    conn.execute(
        "INSERT INTO items (id, title, medium, state, extraction_status, added_at, updated_at) \
         VALUES ('c', 't', 'course', 'inbox', 'manual', 'x', 'x')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO items (id, title, medium, state, extraction_status, added_at, updated_at) \
         VALUES ('p', 't', 'podcast', 'inbox', 'manual', 'x', 'x')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO suggestions (id, run_id, section_id, url, url_key, title, medium, rationale, \
         status, created_at) VALUES ('gp', 'r1', 's1', 'u2', 'k2', 't', 'podcast', 'r', 'pending', 'x')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO suggestions (id, run_id, section_id, url, url_key, title, medium, rationale, \
         status, created_at) VALUES ('gc', 'r1', 's1', 'u', 'k', 't', 'course', 'r', 'pending', 'x')",
        [],
    )
    .unwrap();
    assert!(conn
        .execute(
            "INSERT INTO items (id, title, medium, state, extraction_status, added_at, updated_at) \
             VALUES ('b', 't', 'bogus', 'inbox', 'manual', 'x', 'x')",
            []
        )
        .is_err());
    assert!(conn
        .execute(
            "INSERT INTO suggestions (id, run_id, section_id, url, url_key, title, medium, \
             rationale, status, created_at) VALUES ('gb', 'r1', 's1', 'u', 'k', 't', 'bogus', 'r', \
             'pending', 'x')",
            []
        )
        .is_err());
    // Foreign keys are enforced again, and the cascade still works.
    conn.execute("DELETE FROM items WHERE id = 'i1'", [])
        .unwrap();
    assert_eq!(count(&conn, "restored_items"), 0);
    let linked: Option<String> = conn
        .query_row(
            "SELECT existing_item_id FROM suggestions WHERE id = 'g1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(linked, None);
}

/// Migration 1 builds a parent with a cascading child holding data; the rebuild migration
/// under test is supplied by the caller.
fn guarded(rebuild_sql: &'static str) -> [Migration; 2] {
    [
        Migration {
            sql: "CREATE TABLE parent (id TEXT PRIMARY KEY);
                  CREATE TABLE child (id TEXT PRIMARY KEY,
                      parent_id TEXT REFERENCES parent (id) ON DELETE CASCADE);
                  INSERT INTO parent VALUES ('p');
                  INSERT INTO child VALUES ('c', 'p');",
            rebuild: false,
        },
        Migration {
            sql: rebuild_sql,
            rebuild: true,
        },
    ]
}

fn assert_untouched(conn: &Connection) {
    assert_eq!(version(conn), 1, "still at the old version");
    assert_eq!(
        foreign_keys(conn),
        1,
        "foreign keys restored after the failure"
    );
    assert_eq!(count(conn, "parent"), 1);
    assert_eq!(count(conn, "child"), 1);
    let leftovers: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name LIKE '%_new'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(leftovers, 0, "no half-built tables");
}

#[test]
fn a_failing_rebuild_migration_rolls_back_and_restores_foreign_keys() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = open(&dir);
    let migrations = guarded(
        "CREATE TABLE parent_new (id TEXT PRIMARY KEY);
         INSERT INTO parent_new SELECT id FROM parent;
         DROP TABLE parent;
         INSERT INTO table_that_does_not_exist VALUES (1);",
    );
    let err = apply_migrations(&mut conn, &migrations).unwrap_err();
    assert!(err.to_string().contains("migration 2 failed"), "{err}");
    assert_untouched(&conn);
}

#[test]
fn a_rebuild_that_leaves_orphans_fails_foreign_key_check_and_rolls_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = open(&dir);
    // Parent rows are not copied, so the child is orphaned; with foreign keys off nothing
    // objects until foreign_key_check.
    let migrations = guarded(
        "CREATE TABLE parent_new (id TEXT PRIMARY KEY);
         DROP TABLE parent;
         ALTER TABLE parent_new RENAME TO parent;",
    );
    let err = apply_migrations(&mut conn, &migrations).unwrap_err();
    assert!(err.to_string().contains("foreign_key_check"), "{err}");
    assert_untouched(&conn);
}

#[test]
fn a_good_rebuild_keeps_children_and_leaves_foreign_keys_on() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = open(&dir);
    let migrations = guarded(
        "CREATE TABLE parent_new (id TEXT PRIMARY KEY, extra TEXT);
         INSERT INTO parent_new (id) SELECT id FROM parent;
         DROP TABLE parent;
         ALTER TABLE parent_new RENAME TO parent;",
    );
    apply_migrations(&mut conn, &migrations).unwrap();
    assert_eq!(version(&conn), 2);
    assert_eq!(foreign_keys(&conn), 1);
    assert_eq!(
        count(&conn, "child"),
        1,
        "the cascade child was not deleted"
    );
    // Running again is a no-op.
    apply_migrations(&mut conn, &migrations).unwrap();
    assert_eq!(version(&conn), 2);
}

/// Hits as `(item_id, title, snippet, score)`, via the pre-0008 schema (`item_id` column,
/// snippet column 2) or the keyed one.
fn fts_hits(conn: &Connection, keyed: bool, query: &str) -> Vec<(String, String, String, f64)> {
    let sql = if keyed {
        "SELECT items.id, items.title, snippet(item_fts, 1, '<', '>', '…', 12), \
                -bm25(item_fts) AS score \
         FROM item_fts JOIN item_fts_map ON item_fts_map.key = item_fts.rowid \
         JOIN items ON items.id = item_fts_map.item_id \
         WHERE item_fts MATCH ?1 ORDER BY score DESC, items.id"
    } else {
        "SELECT items.id, items.title, snippet(item_fts, 2, '<', '>', '…', 12), \
                -bm25(item_fts) AS score \
         FROM item_fts JOIN items ON items.id = item_fts.item_id \
         WHERE item_fts MATCH ?1 ORDER BY score DESC, items.id"
    };
    conn.prepare(sql)
        .unwrap()
        .query_map([query], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn version_seven_database_upgrades_to_eight_with_identical_search() {
    let dir = tempfile::tempdir().unwrap();
    let mut conn = open(&dir);
    apply_migrations(&mut conn, &MIGRATIONS[..7]).unwrap();
    assert_eq!(version(&conn), 7);
    conn.execute_batch(
        "INSERT INTO items (id, title, medium, state, extraction_status, added_at, updated_at)
           VALUES ('a', 'Rust ownership', 'paper', 'inbox', 'ok', 'x', 'x'),
                  ('b', 'Gardening notes', 'paper', 'inbox', 'ok', 'x', 'x'),
                  ('c', 'Title only', 'project', 'inbox', 'manual', 'x', 'x');
         INSERT INTO item_fts (item_id, title, body) VALUES
           ('a', 'Rust ownership', 'Ownership and borrowing make rust memory safe. Rust rust.'),
           ('b', 'Gardening notes', 'Tomatoes need sun; borrowing a spade helps.'),
           ('c', 'Title only', '');",
    )
    .unwrap();
    let queries = [
        "rust",
        "borrowing",
        "\"title only\"",
        "tomatoes OR ownership",
    ];
    let before: Vec<_> = queries.iter().map(|q| fts_hits(&conn, false, q)).collect();
    assert!(before.iter().all(|hits| !hits.is_empty()));

    apply_migrations(&mut conn, MIGRATIONS).unwrap();

    assert_eq!(version(&conn), 8);
    // Hits, snippets and scores are unchanged.
    for (query, before) in queries.iter().zip(&before) {
        let after = fts_hits(&conn, true, query);
        assert_eq!(before.len(), after.len(), "{query}");
        for (x, y) in before.iter().zip(&after) {
            assert_eq!((&x.0, &x.1, &x.2), (&y.0, &y.1, &y.2), "{query}");
            assert!((x.3 - y.3).abs() < 1e-9, "score {} vs {}", x.3, y.3);
        }
    }
    assert_eq!(count(&conn, "item_fts_map"), 3);
    // Deleting an item cascades its map row.
    conn.execute("DELETE FROM items WHERE id = 'b'", [])
        .unwrap();
    assert_eq!(count(&conn, "item_fts_map"), 2);
}

#[test]
fn full_text_maintenance_never_scans_the_index() {
    use crate::content::FTS_SNAPSHOT_SQL;
    use crate::items::{FTS_DELETE_SQL, FTS_INSERT_SQL, FTS_SET_TITLE_SQL};

    let dir = tempfile::tempdir().unwrap();
    let mut conn = open(&dir);
    apply_migrations(&mut conn, MIGRATIONS).unwrap();
    for (sql, params) in [
        (FTS_DELETE_SQL, 1),
        (FTS_INSERT_SQL, 3),
        (FTS_SET_TITLE_SQL, 2),
        (FTS_SNAPSHOT_SQL, 1),
    ] {
        let plan: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map(
                rusqlite::params_from_iter(["x", "y", "z"].iter().take(params)),
                |r| r.get::<_, String>(3),
            )
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let plan = plan.join(" | ");
        // FTS5 reports a rowid-equality lookup as `INDEX 0:=`; a full scan is `INDEX 0:`.
        for step in plan
            .split(" | ")
            .filter(|s| s.contains("item_fts VIRTUAL TABLE"))
        {
            assert!(step.contains("INDEX 0:="), "{sql}\n{plan}");
        }
        assert!(!plan.contains("SCAN item_fts_map"), "{sql}\n{plan}");
    }
}

#[test]
fn every_connection_has_a_small_page_cache() {
    let dir = tempfile::tempdir().unwrap();
    let cache: i64 = open(&dir)
        .query_row("PRAGMA cache_size", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        cache,
        -super::CACHE_KIB,
        "a negative size is KiB, not pages"
    );
}

#[test]
fn the_store_keeps_a_writer_and_two_readers() {
    let store = super::Store::open_in_memory().unwrap();
    assert_eq!(store.readers.len(), 2);
}
