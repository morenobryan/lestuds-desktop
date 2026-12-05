//! Integration tests for the job queue: claims, leases, retry backoff,
//! dead-lettering and cross-store claim safety.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::HashSet;
use std::thread;

use lestuds_core::{ExtractionStatus, Item, ItemId, JobId, Medium, NewItem};
use lestuds_store::{JobKind, JobOutcome, Store};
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

/// Insert a manual inbox item and return it.
fn insert_item(store: &Store, now: OffsetDateTime) -> Item {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: "queue item".to_string(),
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

#[test]
fn claim_returns_a_due_job_and_hides_it_from_the_next_claim() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let item = insert_item(&store, now);

    let id = store
        .enqueue_job(JobKind::Extract, item.id, now)
        .expect("enqueue");

    let first = store.claim_job(now).expect("claim").expect("due");
    assert_eq!(first.id, id);
    assert_eq!(first.kind, JobKind::Extract);
    assert_eq!(first.item_id, Some(item.id));
    assert_eq!(first.attempts, 0);
    assert_eq!(first.last_error, None);
    assert_eq!(first.run_after, now);

    // The lease (now + 1h) hides the job from a second claim at the same time.
    assert!(store.claim_job(now).expect("claim again").is_none());
}

#[test]
fn future_jobs_are_not_claimable() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let item = insert_item(&store, now);

    let id = store
        .enqueue_job(JobKind::Extract, item.id, now)
        .expect("enqueue");

    // First failure re-arms the job 30 seconds out.
    match store.fail_job(id, "boom", now, 3).expect("fail") {
        JobOutcome::Retried { run_after } => {
            assert_eq!(run_after, now + Duration::seconds(30));
        }
        JobOutcome::Dead => panic!("expected a retry, not death"),
    }

    assert!(store
        .claim_job(now + Duration::seconds(10))
        .expect("claim early")
        .is_none());

    let claimed = store
        .claim_job(now + Duration::seconds(30))
        .expect("claim on time")
        .expect("due");
    assert_eq!(claimed.id, id);
}

#[test]
fn failure_backs_off_then_dies_at_max_attempts() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let item = insert_item(&store, now);

    let id = store
        .enqueue_job(JobKind::Extract, item.id, now)
        .expect("enqueue");

    assert_eq!(
        store.fail_job(id, "first", now, 3).expect("fail 1"),
        JobOutcome::Retried {
            run_after: now + Duration::seconds(30)
        }
    );
    assert_eq!(
        store.fail_job(id, "second", now, 3).expect("fail 2"),
        JobOutcome::Retried {
            run_after: now + Duration::seconds(60)
        }
    );
    assert_eq!(
        store.fail_job(id, "third", now, 3).expect("fail 3"),
        JobOutcome::Dead
    );
}

#[test]
fn death_marks_the_item_failed() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let mut item = insert_item(&store, now);
    item.notes = Some("my own notes".to_string());
    store.update_item(&item).expect("add notes");
    let failed_at = now + Duration::seconds(60);

    let id = store
        .enqueue_job(JobKind::Extract, item.id, now)
        .expect("enqueue");

    assert_eq!(
        store
            .fail_job(id, "permanent failure", failed_at, 1)
            .expect("fail"),
        JobOutcome::Dead
    );

    let got = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(got.extraction_status, ExtractionStatus::Failed);
    assert_eq!(got.updated_at, failed_at);
    assert_eq!(got.notes.as_deref(), Some("my own notes"));

    // The dead job is kept for inspection: its error stays and `run_after` is
    // parked at the far-future sentinel so it is never claimed again.
    let last_error: String = store
        .with_reader(|conn| {
            conn.query_row(
                "SELECT last_error FROM jobs WHERE id = ?1",
                [id.to_string()],
                |row| row.get(0),
            )
        })
        .expect("read last_error");
    assert_eq!(last_error, "permanent failure");

    let run_after: String = store
        .with_reader(|conn| {
            conn.query_row(
                "SELECT run_after FROM jobs WHERE id = ?1",
                [id.to_string()],
                |row| row.get(0),
            )
        })
        .expect("read run_after");
    assert_eq!(run_after, "9999-12-31T23:59:59.000000000Z");
}

#[test]
fn dead_letter_preserves_a_newer_item_edit() {
    let (dir, store) = migrated_store();
    let editor = Store::open(&dir.path().join("t.db")).expect("open editor");
    let claimed_at = ts(1_700_000_000);
    let failed_at = ts(1_700_000_010);
    let edited_at = failed_at + Duration::nanoseconds(1);

    for notes in [Some("my own notes"), None] {
        let mut item = insert_item(&store, claimed_at);
        let id = store
            .enqueue_job(JobKind::Extract, item.id, claimed_at)
            .expect("enqueue");
        assert_eq!(
            store.claim_job(claimed_at).expect("claim").expect("due").id,
            id
        );

        // A separate store handle writes after the claim, with a timestamp
        // slightly ahead of the worker's failure clock.
        item.title = "edited while extracting".to_string();
        item.notes = notes.map(str::to_string);
        item.updated_at = edited_at;
        editor.update_item(&item).expect("edit item");

        assert_eq!(
            store
                .fail_job(id, "permanent failure", failed_at, 1)
                .expect("fail"),
            JobOutcome::Dead
        );
        let got = store.get_item(item.id).expect("get").expect("item");
        assert_eq!(got.extraction_status, ExtractionStatus::Failed);
        assert_eq!(got.updated_at, edited_at);
        assert_eq!(got.title, item.title);
        assert_eq!(got.notes.as_deref(), notes.or(Some("permanent failure")));
    }
}

#[test]
fn two_threads_claim_disjoint_jobs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("t.db");
    let now = ts(1_700_000_000);

    {
        let mut store = Store::open(&path).expect("open");
        store.migrate().expect("migrate");
        let item = insert_item(&store, now);
        for _ in 0..20 {
            store
                .enqueue_job(JobKind::Extract, item.id, now)
                .expect("enqueue");
        }
    }

    // Two independent store handles on the same file: claim safety must come
    // from SQLite-level serialisation, not the in-process writer mutex.
    let store_a = Store::open(&path).expect("open a");
    let store_b = Store::open(&path).expect("open b");

    let a = thread::spawn(move || drain_all(&store_a, now));
    let b = thread::spawn(move || drain_all(&store_b, now));

    let mut claimed = a.join().expect("join a");
    claimed.extend(b.join().expect("join b"));

    assert_eq!(claimed.len(), 20, "every job claimed exactly once");
    let unique: HashSet<JobId> = claimed.iter().copied().collect();
    assert_eq!(unique.len(), 20, "no id claimed twice");
}

fn drain_all(store: &Store, now: OffsetDateTime) -> Vec<JobId> {
    let mut ids = Vec::new();
    while let Some(job) = store.claim_job(now).expect("claim") {
        ids.push(job.id);
    }
    ids
}

#[test]
fn retry_extraction_pulls_a_delayed_retry_forward() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let item = insert_item(&store, now);
    store
        .enqueue_job(JobKind::Extract, item.id, now)
        .expect("enqueue");
    let job = store.claim_job(now).expect("claim").expect("due");
    store.fail_job(job.id, "boom", now, 5).expect("fail");
    assert!(store.claim_job(now).expect("claim").is_none());

    assert!(store.retry_extraction(item.id, now).expect("retry"));
    let claimed = store.claim_job(now).expect("claim").expect("due again");
    assert_eq!(claimed.item_id, Some(item.id));
}

#[test]
fn retry_extraction_rearms_a_dead_extraction() {
    let (_dir, store) = migrated_store();
    let now = ts(1_700_000_000);
    let item = insert_item(&store, now);
    store
        .enqueue_job(JobKind::Extract, item.id, now)
        .expect("enqueue");
    let job = store.claim_job(now).expect("claim").expect("due");
    store.fail_job(job.id, "boom", now, 1).expect("dead");
    let stored = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(stored.extraction_status, ExtractionStatus::Failed);

    assert!(store.retry_extraction(item.id, now).expect("retry"));
    let stored = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(stored.extraction_status, ExtractionStatus::Pending);
    assert!(store.claim_job(now).expect("claim").is_some());
    // Nothing left to retry while a job is live.
    assert!(!store.retry_extraction(item.id, now).expect("retry"));
}
