//! The outbox API: pending, sent, failed, status, enable, disable, reset and engine state.

use lestuds_store::sync::{Ack, SyncKind, MAX_ATTEMPTS};
use lestuds_store::{Content, MetadataPatch};

use crate::support::{
    ack_all, count, file, inbox_item, lane, now, pending_ids, pending_kinds, store,
};

fn content(text: &str) -> Content {
    Content {
        html: format!("<p>{text}</p>"),
        text: text.to_string(),
        word_count: 2,
    }
}

#[test]
fn pending_returns_payloads_oldest_change_first() {
    let (_dir, store) = store();
    let a = inbox_item(&store, Some("https://example.com/a"), "A");
    let b = inbox_item(&store, Some("https://example.com/b"), "B");
    store.put_content(a, &content("alpha beta")).unwrap();

    let records = store.sync_pending(None).unwrap();
    let times: Vec<i64> = records.iter().map(|r| r.modified_at).collect();
    let mut sorted = times.clone();
    sorted.sort_unstable();
    assert_eq!(times, sorted, "oldest first");

    let item = records
        .iter()
        .find(|r| r.kind == SyncKind::Item && r.id == a.to_string())
        .unwrap();
    let payload = item.payload.as_ref().unwrap();
    assert_eq!(payload["title"], "A");
    assert_eq!(payload["url"], "https://example.com/a");
    assert_eq!(payload["state"], "inbox");
    assert!(
        payload.get("progress").is_none(),
        "progress has its own record"
    );
    assert!(payload.get("updated_at").is_none());
    assert!(payload.get("url_key").is_none());

    let progress = records
        .iter()
        .find(|r| r.kind == SyncKind::Progress && r.id == b.to_string())
        .unwrap();
    assert_eq!(progress.payload.as_ref().unwrap()["progress"], 0.0);

    let content = records
        .iter()
        .find(|r| r.kind == SyncKind::Content)
        .unwrap();
    assert_eq!(content.payload.as_ref().unwrap()["text"], "alpha beta");
    assert_eq!(content.id, a.to_string());
}

#[test]
fn pending_honours_the_limit_and_tombstones_carry_no_payload() {
    let (_dir, store) = store();
    let a = inbox_item(&store, Some("https://example.com/a"), "A");
    ack_all(&store);
    store.delete_item(a).unwrap();
    inbox_item(&store, Some("https://example.com/b"), "B");

    assert_eq!(store.sync_pending(Some(1)).unwrap().len(), 1);
    let all = store.sync_pending(Some(500)).unwrap();
    assert_eq!(all.len(), 4);
    let gone = all
        .iter()
        .find(|r| r.kind == SyncKind::Item && r.deleted)
        .unwrap();
    assert!(gone.payload.is_none());
    assert_eq!(gone.id, a.to_string());
}

#[test]
fn pending_carries_the_servers_system_fields() {
    let (_dir, store) = store();
    let a = inbox_item(&store, Some("https://example.com/a"), "A");
    ack_all(&store);
    store
        .update_metadata(
            a,
            &MetadataPatch {
                title: Some("A2".into()),
                ..MetadataPatch::default()
            },
            now(),
        )
        .unwrap();
    let records = store.sync_pending(None).unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].system_fields.as_deref(), Some("c2Y="));
}

#[test]
fn sent_clears_the_row_only_when_modified_at_still_matches() {
    let (_dir, store) = store();
    let a = inbox_item(&store, Some("https://example.com/a"), "A");
    let sent = store.sync_pending(None).unwrap();
    let item = sent
        .iter()
        .find(|r| r.kind == SyncKind::Item)
        .unwrap()
        .clone();

    // An edit lands after the record was read for sending.
    store
        .update_metadata(
            a,
            &MetadataPatch {
                title: Some("newer".into()),
                ..MetadataPatch::default()
            },
            now(),
        )
        .unwrap();

    store
        .sync_sent(&[Ack {
            kind: SyncKind::Item,
            id: item.id.clone(),
            modified_at: item.modified_at,
            system_fields: Some("b2xk".into()),
        }])
        .unwrap();
    let still = pending_kinds(&store);
    assert!(
        still.contains(&(SyncKind::Item, false)),
        "the newer edit stays queued"
    );
    // The stale acknowledgement still stored the system fields.
    let again = store.sync_pending(None).unwrap();
    let item_again = again.iter().find(|r| r.kind == SyncKind::Item).unwrap();
    assert_eq!(item_again.system_fields.as_deref(), Some("b2xk"));
    assert_eq!(item_again.payload.as_ref().unwrap()["title"], "newer");

    ack_all(&store);
    assert!(pending_ids(&store).is_empty());
}

#[test]
fn an_acknowledged_tombstone_forgets_the_records_system_fields() {
    let (_dir, store) = store();
    let a = inbox_item(&store, Some("https://example.com/a"), "A");
    ack_all(&store);
    assert_eq!(count(&store, "sync_records"), 2);
    store.delete_item(a).unwrap();
    ack_all(&store);
    assert_eq!(count(&store, "sync_records"), 0);
    assert!(pending_ids(&store).is_empty());
}

#[test]
fn a_record_that_keeps_failing_is_parked_until_it_is_edited() {
    let (_dir, store) = store();
    let a = inbox_item(&store, Some("https://example.com/a"), "A");
    for _ in 0..MAX_ATTEMPTS {
        store.sync_failed(SyncKind::Item, &a.to_string()).unwrap();
    }
    let status = store.sync_status().unwrap();
    assert_eq!(status.failed, 1);
    assert!(!pending_kinds(&store).contains(&(SyncKind::Item, false)));
    assert!(store
        .sync_pending(None)
        .unwrap()
        .iter()
        .all(|r| r.kind != SyncKind::Item));

    store
        .update_metadata(
            a,
            &MetadataPatch {
                title: Some("again".into()),
                ..MetadataPatch::default()
            },
            now(),
        )
        .unwrap();
    assert_eq!(store.sync_status().unwrap().failed, 0);
    assert!(pending_kinds(&store).contains(&(SyncKind::Item, false)));
}

#[test]
fn status_counts_pending_and_deferred_records() {
    let (_dir, store) = store();
    let status = store.sync_status().unwrap();
    assert!(!status.enabled);
    assert_eq!(status.pending, 0);
    assert!(!status.has_state);
    assert_eq!(status.last_sent_at, None);

    inbox_item(&store, Some("https://example.com/a"), "A");
    assert_eq!(store.sync_status().unwrap().pending, 2);
    ack_all(&store);
    let status = store.sync_status().unwrap();
    assert_eq!(status.pending, 0);
    assert!(status.last_sent_at.is_some());
}

#[test]
fn enable_queues_every_existing_row_and_is_idempotent() {
    let (_dir, store) = store();
    let a = inbox_item(&store, Some("https://example.com/a"), "A");
    file(&store, a, "Rust");
    store.put_content(a, &content("alpha beta")).unwrap();
    let b = inbox_item(&store, None, "Manual");
    ack_all(&store);
    assert!(pending_ids(&store).is_empty());

    store.sync_enable().unwrap();
    assert!(store.sync_enabled().unwrap());
    let kinds = pending_kinds(&store);
    let count_of = |k: SyncKind| kinds.iter().filter(|(kind, _)| *kind == k).count();
    assert_eq!(count_of(SyncKind::Section), 1);
    assert_eq!(count_of(SyncKind::Item), 2);
    assert_eq!(count_of(SyncKind::Progress), 2);
    assert_eq!(count_of(SyncKind::Content), 1);
    assert!(pending_ids(&store).iter().any(|p| p.id == b.to_string()));

    store.sync_enable().unwrap();
    assert_eq!(pending_ids(&store).len(), 6);
}

#[test]
fn enable_dates_items_by_when_they_last_changed() {
    let (_dir, store) = store();
    let a = inbox_item(&store, Some("https://example.com/a"), "A");
    ack_all(&store);
    store.sync_enable().unwrap();
    let item = pending_ids(&store)
        .into_iter()
        .find(|p| p.id == a.to_string() && p.kind == SyncKind::Item)
        .unwrap();
    // `updated_at` of the fixture is 2023-11-14, long before the lane-less "now".
    assert_eq!(item.modified_at, 1_700_000_000_000);
}

#[test]
fn disable_forgets_everything_but_the_data() {
    let (_dir, store) = store();
    let a = inbox_item(&store, Some("https://example.com/a"), "A");
    store.sync_enable().unwrap();
    ack_all(&store);
    store.sync_save_state(Some("engine")).unwrap();

    store.sync_disable().unwrap();
    let status = store.sync_status().unwrap();
    assert!(!status.enabled && !status.has_state);
    assert_eq!(status.pending, 0);
    assert_eq!(count(&store, "sync_records"), 0);
    assert_eq!(store.sync_load_state().unwrap(), None);
    assert!(store.get_item(a).unwrap().is_some());
}

#[test]
fn reset_clears_server_knowledge_and_queues_everything_again() {
    let (_dir, store) = store();
    let a = inbox_item(&store, Some("https://example.com/a"), "A");
    let b = inbox_item(&store, Some("https://example.com/b"), "B");
    store.sync_enable().unwrap();
    ack_all(&store);
    store.delete_item(b).unwrap();
    store.sync_save_state(Some("engine")).unwrap();

    store.sync_reset().unwrap();
    assert!(store.sync_enabled().unwrap(), "the flag survives a reset");
    assert_eq!(store.sync_load_state().unwrap(), None);
    assert_eq!(count(&store, "sync_records"), 0);
    let ids = pending_ids(&store);
    assert_eq!(
        ids.iter().filter(|p| !p.deleted).count(),
        2,
        "item and progress of the one remaining item"
    );
    assert!(ids
        .iter()
        .filter(|p| !p.deleted)
        .all(|p| p.id == a.to_string()));
    assert_eq!(
        ids.iter()
            .filter(|p| p.deleted && p.id == b.to_string())
            .count(),
        2,
        "the queued deletion of the other item survives the reset"
    );
}

#[test]
fn engine_state_round_trips_and_clears() {
    let (_dir, store) = store();
    assert_eq!(store.sync_load_state().unwrap(), None);
    store.sync_save_state(Some("eyJ4IjoxfQ==")).unwrap();
    assert_eq!(
        store.sync_load_state().unwrap().as_deref(),
        Some("eyJ4IjoxfQ==")
    );
    assert!(store.sync_status().unwrap().has_state);
    store.sync_save_state(None).unwrap();
    assert_eq!(store.sync_load_state().unwrap(), None);
}

#[test]
fn lane_and_item_edits_show_up_as_pending_ids() {
    let (_dir, store) = store();
    lane(&store, "Rust");
    let ids = pending_ids(&store);
    assert_eq!(ids.len(), 1);
    assert_eq!(ids[0].kind, SyncKind::Section);
    assert!(!ids[0].deleted);
}
