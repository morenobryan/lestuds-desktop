//! The change-capture triggers of migration 0009: every write enqueues the right record
//! kinds, remote applies stay silent.

use std::time::{SystemTime, UNIX_EPOCH};

use lestuds_core::{ExtractionStatus, Item, ItemId, ItemState, Medium};
use rusqlite::{params, Connection};
use time::OffsetDateTime;

use crate::{lock, Content, Store};

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("t.db")).unwrap();
    store.migrate().unwrap();
    (dir, store)
}

/// Run SQL on the writer connection.
fn exec(store: &Store, sql: &str) {
    lock(&store.writer).execute_batch(sql).unwrap();
}

fn outbox(store: &Store) -> Vec<(String, String, i64, bool)> {
    store
        .with_reader(|conn| {
            conn.prepare(
                "SELECT kind, id, modified_at, deleted FROM sync_outbox ORDER BY kind, id",
            )?
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? == 1))
            })?
            .collect()
        })
        .unwrap()
}

/// `(kind, deleted)` pairs, sorted.
fn kinds(store: &Store) -> Vec<(String, bool)> {
    outbox(store)
        .into_iter()
        .map(|(k, _, _, d)| (k, d))
        .collect()
}

fn clear(store: &Store) {
    exec(store, "DELETE FROM sync_outbox");
}

fn kd(list: &[(&str, bool)]) -> Vec<(String, bool)> {
    list.iter().map(|(k, d)| ((*k).to_string(), *d)).collect()
}

const SECTION: &str = "11111111-1111-4111-8111-111111111111";

fn add_section(store: &Store) {
    exec(
        store,
        &format!(
            "INSERT INTO sections (id, name, name_key, kind, position) \
             VALUES ('{SECTION}', 'Rust', 'rust', 'evergreen', 0)"
        ),
    );
}

fn item(url: &str) -> Item {
    let t = OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
    Item {
        id: ItemId::new(),
        url: Some(url.to_string()),
        title: "Title".to_string(),
        byline: None,
        site: None,
        medium: Medium::Article,
        section_id: None,
        est_minutes: Some(5),
        total_minutes: None,
        state: ItemState::Inbox,
        priority: 1.0,
        progress: 0.0,
        position_hint: None,
        total_pages: None,
        snoozed_until: None,
        extraction_status: ExtractionStatus::Pending,
        word_count: None,
        notes: None,
        added_at: t,
        last_opened_at: None,
        started_at: None,
        finished_at: None,
        updated_at: t,
    }
}

fn add_item(store: &Store, url: &str) -> ItemId {
    let it = item(url);
    store.insert_item(&it).unwrap();
    it.id
}

fn content() -> Content {
    Content {
        html: "<p>hello</p>".into(),
        text: "hello".into(),
        word_count: 1,
    }
}

#[test]
fn migration_creates_the_sync_tables_and_every_trigger() {
    let (_dir, store) = store();
    let (tables, triggers): (Vec<String>, Vec<String>) = store
        .with_reader(|conn: &Connection| {
            let names = |kind: &str| -> rusqlite::Result<Vec<String>> {
                conn.prepare("SELECT name FROM sqlite_schema WHERE type = ?1 ORDER BY name")?
                    .query_map([kind], |r| r.get(0))?
                    .collect()
            };
            Ok((names("table")?, names("trigger")?))
        })
        .unwrap();
    for table in [
        "sync_outbox",
        "sync_records",
        "sync_state",
        "sync_deferred",
        "sync_applying",
        "sync_aliases",
    ] {
        assert!(tables.iter().any(|t| t == table), "{table} missing");
    }
    assert_eq!(
        triggers,
        [
            "sync_content_delete",
            "sync_content_insert",
            "sync_content_update",
            "sync_items_delete",
            "sync_items_insert",
            "sync_items_update_item",
            "sync_items_update_progress",
            "sync_sections_delete",
            "sync_sections_insert",
            "sync_sections_update",
        ]
    );
}

#[test]
fn section_insert_update_and_delete_enqueue_a_section_record() {
    let (_dir, store) = store();
    add_section(&store);
    assert_eq!(kinds(&store), kd(&[("section", false)]));

    for set in [
        "name = 'Rusty'",
        "kind = 'fast-moving'",
        "position = 4",
        "is_focus = 1",
        "archived_at = '2026-01-01T00:00:00.000000000Z'",
        "colour = 3",
    ] {
        clear(&store);
        exec(&store, &format!("UPDATE sections SET {set}"));
        assert_eq!(kinds(&store), kd(&[("section", false)]), "{set}");
    }

    clear(&store);
    exec(&store, "DELETE FROM sections");
    assert_eq!(kinds(&store), kd(&[("section", true)]));
}

#[test]
fn derived_and_unchanged_section_columns_enqueue_nothing() {
    let (_dir, store) = store();
    add_section(&store);
    clear(&store);
    exec(&store, "UPDATE sections SET name_key = 'other'");
    exec(
        &store,
        "UPDATE sections SET name = name, position = position",
    );
    assert_eq!(kinds(&store), kd(&[]));
}

#[test]
fn item_insert_enqueues_item_and_progress() {
    let (_dir, store) = store();
    add_item(&store, "https://example.com/a");
    assert_eq!(kinds(&store), kd(&[("item", false), ("progress", false)]));
}

#[test]
fn reading_columns_enqueue_only_progress() {
    let (_dir, store) = store();
    let id = add_item(&store, "https://example.com/a");
    for set in [
        "progress = 0.5",
        "position_hint = 'p. 3'",
        "last_opened_at = '2026-01-01T00:00:00.000000000Z'",
    ] {
        clear(&store);
        exec(&store, &format!("UPDATE items SET {set} WHERE id = '{id}'"));
        assert_eq!(kinds(&store), kd(&[("progress", false)]), "{set}");
    }
}

#[test]
fn item_columns_enqueue_only_item() {
    let (_dir, store) = store();
    let id = add_item(&store, "https://example.com/a");
    exec(
        &store,
        &format!(
            "INSERT INTO sections (id, name, name_key, kind, position) \
             VALUES ('{SECTION}', 'Rust', 'rust', 'evergreen', 0)"
        ),
    );
    for set in [
        "url = 'https://example.com/b'",
        "title = 'New'",
        "byline = 'Ann'",
        "site = 'Example'",
        "medium = 'video'",
        &format!("section_id = '{SECTION}', state = 'queued'"),
        "est_minutes = 9",
        "total_minutes = 12",
        "priority = 2.5",
        "total_pages = 300",
        "snoozed_until = '2027-01-01T00:00:00.000000000Z'",
        "extraction_status = 'ok'",
        "word_count = 800",
        "notes = 'n'",
        "added_at = '2026-01-02T00:00:00.000000000Z'",
        "started_at = '2026-01-02T00:00:00.000000000Z'",
        "finished_at = '2026-01-03T00:00:00.000000000Z'",
    ] {
        clear(&store);
        exec(&store, &format!("UPDATE items SET {set} WHERE id = '{id}'"));
        assert_eq!(kinds(&store), kd(&[("item", false)]), "{set}");
    }
}

#[test]
fn updated_at_url_key_and_no_op_writes_enqueue_nothing() {
    let (_dir, store) = store();
    let id = add_item(&store, "https://example.com/a");
    clear(&store);
    exec(
        &store,
        &format!(
            "UPDATE items SET updated_at = '2030-01-01T00:00:00.000000000Z', \
             url_key = 'https://other.example/' WHERE id = '{id}'"
        ),
    );
    exec(
        &store,
        &format!(
            "UPDATE items SET title = title, progress = progress, priority = 1 WHERE id = '{id}'"
        ),
    );
    assert_eq!(kinds(&store), kd(&[]));
}

#[test]
fn a_single_update_of_both_groups_enqueues_both_kinds() {
    let (_dir, store) = store();
    let id = add_item(&store, "https://example.com/a");
    clear(&store);
    exec(
        &store,
        &format!("UPDATE items SET title = 'x', progress = 0.2 WHERE id = '{id}'"),
    );
    assert_eq!(kinds(&store), kd(&[("item", false), ("progress", false)]));
}

#[test]
fn deleting_an_item_tombstones_item_progress_and_existing_content() {
    let (_dir, store) = store();
    let id = add_item(&store, "https://example.com/a");
    store.put_content(id, &content()).unwrap();
    clear(&store);
    store.delete_item(id).unwrap();
    assert_eq!(
        kinds(&store),
        kd(&[("content", true), ("item", true), ("progress", true)]),
        "the cascade into item_content fires the content tombstone"
    );
}

#[test]
fn deleting_an_item_without_content_leaves_no_content_tombstone() {
    let (_dir, store) = store();
    let id = add_item(&store, "https://example.com/a");
    clear(&store);
    store.delete_item(id).unwrap();
    assert_eq!(kinds(&store), kd(&[("item", true), ("progress", true)]));
}

#[test]
fn content_insert_update_and_delete_enqueue_a_content_record() {
    let (_dir, store) = store();
    let id = add_item(&store, "https://example.com/a");
    clear(&store);
    store.put_content(id, &content()).unwrap();
    assert!(kinds(&store).contains(&("content".to_string(), false)));

    clear(&store);
    let mut changed = content();
    changed.text = "hello again".into();
    store.put_content(id, &changed).unwrap();
    assert!(
        kinds(&store).contains(&("content".to_string(), false)),
        "upsert fires the update trigger"
    );

    clear(&store);
    exec(
        &store,
        &format!("UPDATE item_content SET extracted_title = 'T' WHERE item_id = '{id}'"),
    );
    assert_eq!(kinds(&store), kd(&[("content", false)]));

    clear(&store);
    exec(
        &store,
        &format!("DELETE FROM item_content WHERE item_id = '{id}'"),
    );
    assert_eq!(kinds(&store), kd(&[("content", true)]));
}

#[test]
fn requeueing_a_record_raises_modified_at_and_clears_the_tombstone() {
    let (_dir, store) = store();
    let id = add_item(&store, "https://example.com/a");
    exec(
        &store,
        &format!("UPDATE items SET title = 'a' WHERE id = '{id}'"),
    );
    let first = outbox(&store)
        .into_iter()
        .find(|r| r.0 == "item")
        .unwrap()
        .2;
    exec(
        &store,
        &format!("UPDATE items SET title = 'b' WHERE id = '{id}'"),
    );
    let second = outbox(&store)
        .into_iter()
        .find(|r| r.0 == "item")
        .unwrap()
        .2;
    assert!(
        second > first,
        "{second} must exceed {first} even within one millisecond"
    );

    store.delete_item(id).unwrap();
    assert!(outbox(&store).iter().any(|r| r.0 == "item" && r.3));
    // Restoring the id as a new row turns the tombstone back into a live record.
    let mut again = item("https://example.com/a");
    again.id = id;
    store.insert_item(&again).unwrap();
    assert!(outbox(&store).iter().any(|r| r.0 == "item" && !r.3));
}

#[test]
fn modified_at_is_unix_milliseconds() {
    let (_dir, store) = store();
    let ms = || {
        i64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap()
    };
    let before = ms();
    add_item(&store, "https://example.com/a");
    let after = ms();
    for (_, _, modified, _) in outbox(&store) {
        assert!(
            (before - 1..=after + 1).contains(&modified),
            "{modified} not in {before}..={after}"
        );
    }
}

#[test]
fn nothing_is_enqueued_while_a_remote_apply_holds_the_guard() {
    let (_dir, store) = store();
    exec(&store, "INSERT INTO sync_applying (one) VALUES (1)");
    add_section(&store);
    let id = add_item(&store, "https://example.com/a");
    store.put_content(id, &content()).unwrap();
    exec(
        &store,
        &format!("UPDATE items SET title = 'x', progress = 0.4 WHERE id = '{id}'"),
    );
    store.delete_item(id).unwrap();
    exec(&store, "DELETE FROM sections");
    assert_eq!(kinds(&store), kd(&[]));

    exec(&store, "DELETE FROM sync_applying");
    add_section(&store);
    assert_eq!(kinds(&store), kd(&[("section", false)]));
}

#[test]
fn triggers_survive_a_roundtrip_through_params() {
    // Guard against the trigger SQL depending on literal ids: parameter binding works too.
    let (_dir, store) = store();
    lock(&store.writer)
        .execute(
            "INSERT INTO sections (id, name, name_key, kind, position) VALUES (?1, ?2, ?3, 'evergreen', 0)",
            params![SECTION, "Rust", "rust"],
        )
        .unwrap();
    assert_eq!(kinds(&store), kd(&[("section", false)]));
}
