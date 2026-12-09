//! Tests for the store performance sweep: pragmas, the state index, bulk reads, claim
//! without the writer, backups off the writer mutex, reader pool fan-out and bulk re-arm.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Duration as StdDuration;

use lestuds_core::{ExtractionStatus, Item, ItemId, ItemState, Medium, NewItem, UuidGen};
use lestuds_store::{ItemFilter, JobKind, Store};
use rusqlite::Connection;
use time::{Duration, OffsetDateTime};

fn migrated_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&dir.path().join("t.db")).expect("open");
    store.migrate().expect("migrate");
    (dir, store)
}

fn ts(secs: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(secs).expect("timestamp")
}

fn insert_item(store: &Store, title: &str, now: OffsetDateTime) -> Item {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: title.to_string(),
            medium: Medium::Project,
            section_id: None,
            est_minutes: None,
        },
        now,
    )
    .expect("item");
    store.insert_item(&item).expect("insert");
    item
}

fn pragma(store: &Store, name: &str) -> i64 {
    store
        .with_reader(|conn| conn.query_row(&format!("PRAGMA {name}"), [], |row| row.get(0)))
        .expect("pragma")
}

#[test]
fn every_connection_uses_normal_synchronous_and_memory_temp_store() {
    let (_dir, store) = migrated_store();
    // Round-robin over every pooled reader.
    for _ in 0..8 {
        assert_eq!(pragma(&store, "synchronous"), 1, "NORMAL");
        assert_eq!(pragma(&store, "temp_store"), 2, "MEMORY");
    }
}

#[test]
fn state_list_uses_the_state_index_without_a_temp_btree() {
    let (_dir, store) = migrated_store();
    let plan: Vec<String> = store
        .with_reader(|conn| {
            let mut stmt = conn.prepare(
                "EXPLAIN QUERY PLAN SELECT id FROM items WHERE state = ?1 \
                 ORDER BY updated_at DESC, id DESC LIMIT 101",
            )?;
            let rows = stmt.query_map(["inbox"], |row| row.get::<_, String>(3))?;
            rows.collect()
        })
        .expect("plan");
    let joined = plan.join(" | ");
    assert!(joined.contains("items_state_updated"), "plan: {joined}");
    assert!(!joined.contains("SCAN items"), "plan: {joined}");
    assert!(!joined.contains("TEMP B-TREE"), "plan: {joined}");
}

#[test]
fn list_all_in_state_matches_paged_ordering() {
    let (_dir, store) = migrated_store();
    for i in 0..12_i64 {
        // Repeated timestamps exercise the id tie-break.
        insert_item(&store, &format!("item {i}"), ts(1_700_000_000 + i / 3));
    }
    let mut paged = Vec::new();
    let mut cursor = None;
    loop {
        let page = store
            .list_items(&ItemFilter {
                state: Some(ItemState::Inbox),
                limit: 5,
                cursor: cursor.clone(),
                ..ItemFilter::default()
            })
            .expect("page");
        paged.extend(page.items.iter().map(|i| i.id));
        match page.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    let all: Vec<ItemId> = store
        .list_all_in_state(ItemState::Inbox)
        .expect("all")
        .iter()
        .map(|i| i.id)
        .collect();
    assert_eq!(all.len(), 12);
    assert_eq!(all, paged);
    let done = store.list_all_in_state(ItemState::Done).expect("none");
    assert_eq!(done.len(), 0);
}

#[test]
fn extraction_states_match_per_item_results() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let plain = insert_item(&store, "plain", now);
    let retrying = insert_item(&store, "retrying", now);
    let dead = insert_item(&store, "dead", now);
    let missing = ItemId::new();

    let retry_job = store
        .enqueue_job(JobKind::Extract, retrying.id, now)
        .expect("enqueue");
    store.fail_job(retry_job, "boom", now, 3).expect("fail");
    let dead_job = store
        .enqueue_job(JobKind::Extract, dead.id, now)
        .expect("enqueue");
    store.fail_job(dead_job, "boom", now, 1).expect("fail");

    let ids = [plain.id, retrying.id, dead.id, missing];
    let batch = store.extraction_states(&ids).expect("batch");
    assert_eq!(batch.len(), 3, "unknown ids are absent");
    assert!(!batch.contains_key(&missing));
    for id in [plain.id, retrying.id, dead.id] {
        assert_eq!(batch[&id], store.extraction_state(id).expect("single"));
    }
    assert_eq!(batch[&retrying.id], (ExtractionStatus::Pending, true));
    assert_eq!(batch[&dead.id].0, ExtractionStatus::Failed);
    assert!(store.extraction_states(&[]).expect("empty").is_empty());
}

#[test]
fn extraction_states_handle_more_ids_than_one_chunk() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let ids: Vec<ItemId> = (0..1_200)
        .map(|i| insert_item(&store, &format!("n{i}"), now).id)
        .collect();
    let batch = store.extraction_states(&ids).expect("batch");
    assert_eq!(batch.len(), ids.len());
}

#[test]
fn claim_job_on_an_empty_queue_does_not_take_the_writer() {
    let (dir, store) = migrated_store();
    let path = dir.path().join("t.db");
    let (held_tx, held_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let holder = thread::spawn(move || {
        let mut other = Connection::open(&path).expect("open");
        let tx = other
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .expect("begin immediate");
        held_tx.send(()).expect("signal");
        release_rx.recv().expect("release");
        tx.rollback().expect("rollback");
    });
    held_rx.recv().expect("held");

    // Taking the write lock would wait out busy_timeout (5s) and fail; an empty peek
    // returns at once.
    let started = std::time::Instant::now();
    let claimed = store.claim_job(ts(1_700_000_000)).expect("claim");
    assert!(claimed.is_none());
    assert!(started.elapsed() < StdDuration::from_secs(2));

    release_tx.send(()).expect("release");
    holder.join().expect("join");
}

#[test]
fn claim_job_still_claims_and_reclaims_after_lease_expiry() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let item = insert_item(&store, "x", now);
    let id = store
        .enqueue_job(JobKind::Extract, item.id, now)
        .expect("enqueue");
    let claimed = store.claim_job(now).expect("claim").expect("due");
    assert_eq!(claimed.id, id);
    assert!(store.claim_job(now).expect("again").is_none());
    let later = now + Duration::hours(2);
    assert_eq!(store.claim_job(later).expect("later").expect("due").id, id);
}

#[test]
fn backup_works_while_a_write_is_pending_and_matches_user_version() {
    let (dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    insert_item(&store, "kept", now);

    let path = dir.path().join("t.db");
    let mut other = Connection::open(&path).expect("open");
    let tx = other
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .expect("begin immediate");
    let backups = dir.path().join("backups");
    let info = store
        .backup_now(&backups, OffsetDateTime::now_utc())
        .expect("backup while a write is pending");
    tx.rollback().expect("rollback");

    let copy = Connection::open(&info.path).expect("open backup");
    let version: i64 = copy
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .expect("version");
    assert_eq!(version, store.schema_version().expect("version"));
    let count: i64 = copy
        .query_row("SELECT COUNT(*) FROM items", [], |r| r.get(0))
        .expect("count");
    assert_eq!(count, 1);
}

#[test]
fn readers_are_skipped_when_one_is_busy() {
    let (_dir, store) = migrated_store();
    let store = Arc::new(store);
    let (held_tx, held_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let holder = {
        let store = Arc::clone(&store);
        thread::spawn(move || {
            store
                .with_reader(|_conn| {
                    held_tx.send(()).expect("signal");
                    release_rx.recv().expect("release");
                    Ok(())
                })
                .expect("reader");
        })
    };
    held_rx.recv().expect("held");
    let (done_tx, done_rx) = mpsc::channel();
    let worker = {
        let store = Arc::clone(&store);
        thread::spawn(move || {
            for _ in 0..32 {
                store.schema_version().expect("version");
            }
            done_tx.send(()).expect("done");
        })
    };
    done_rx
        .recv_timeout(StdDuration::from_secs(5))
        .expect("reads finish while a reader is held");
    worker.join().expect("join");
    release_tx.send(()).expect("release");
    holder.join().expect("join");
}

fn rearm_scenario(store: &Store, now: OffsetDateTime) -> Vec<ItemId> {
    let mut ids = Vec::new();
    // pending, no job: qualifies
    ids.push(insert_item(store, "pending-no-job", now).id);
    // failed (dead job): qualifies
    let failed = insert_item(store, "failed", now);
    let job = store
        .enqueue_job(JobKind::Extract, failed.id, now)
        .expect("enqueue");
    store.fail_job(job, "boom", now, 1).expect("fail");
    ids.push(failed.id);
    // pending with a live job: skipped
    let live = insert_item(store, "live", now);
    store
        .enqueue_job(JobKind::Extract, live.id, now)
        .expect("enqueue");
    ids.push(live.id);
    // pending with a delayed retry: skipped
    let delayed = insert_item(store, "delayed", now);
    let job = store
        .enqueue_job(JobKind::Extract, delayed.id, now)
        .expect("enqueue");
    store.fail_job(job, "boom", now, 3).expect("fail");
    ids.push(delayed.id);
    // not in the inbox: skipped
    let queued = insert_item(store, "queued", now);
    store
        .triage_item(&queued.id.to_string(), "Reading", None, &UuidGen, now)
        .expect("triage");
    ids.push(queued.id);
    ids
}

fn rearm_snapshot(store: &Store, ids: &[ItemId]) -> Vec<(ExtractionStatus, i64, i64, i64)> {
    ids.iter()
        .map(|id| {
            let item = store.get_item(*id).expect("get").expect("item");
            let (jobs, live): (i64, i64) = store
                .with_reader(|conn| {
                    conn.query_row(
                        "SELECT COUNT(*), \
                         COALESCE(SUM(run_after != '9999-12-31T23:59:59.000000000Z'), 0) \
                         FROM jobs WHERE item_id = ?1 AND kind = 'extract'",
                        [id.to_string()],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                })
                .expect("jobs");
            (
                item.extraction_status,
                jobs,
                live,
                item.updated_at.unix_timestamp(),
            )
        })
        .collect()
}

#[test]
fn rearm_failed_extractions_matches_the_per_item_loop() {
    let now = ts(1_700_000_000);
    let later = now + Duration::minutes(5);

    let (_d1, looped) = migrated_store();
    let ids_a = rearm_scenario(&looped, now);
    let mut expected = 0;
    for item in looped.list_all_in_state(ItemState::Inbox).expect("inbox") {
        if looped.rearm_extraction(item.id, later).expect("rearm") {
            expected += 1;
        }
    }

    let (_d2, bulk) = migrated_store();
    let ids_b = rearm_scenario(&bulk, now);
    let rearmed = bulk.rearm_failed_extractions(later).expect("bulk");

    assert_eq!(rearmed, expected);
    assert!(rearmed >= 2);
    assert_eq!(
        rearm_snapshot(&looped, &ids_a),
        rearm_snapshot(&bulk, &ids_b)
    );
    // Idempotent: a second pass finds nothing new.
    assert_eq!(bulk.rearm_failed_extractions(later).expect("again"), 0);
}
