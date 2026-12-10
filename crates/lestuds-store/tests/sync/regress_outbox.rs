//! Regressions from the review of the sync outbox: reset, unreadable rows and orphans.

use lestuds_store::sync::SyncKind;

use crate::support::*;

fn exists(store: &lestuds_store::Store, id: &str) -> bool {
    store.get_item(id.parse().unwrap()).unwrap().is_some()
}

fn has_tombstone(store: &lestuds_store::Store, kind: SyncKind, id: &str) -> bool {
    pending_ids(store)
        .iter()
        .any(|p| p.kind == kind && p.id == id && p.deleted)
}

// Nit: a zone reset keeps queued deletions so deletes still reach the server.
#[test]
fn reset_keeps_queued_deletions() {
    let (_d, store) = store();
    let x = inbox_item(&store, None, "X");
    ack_all(&store);
    store.delete_item(x).unwrap();
    store.sync_reset().unwrap();
    assert!(has_tombstone(&store, SyncKind::Item, &x.to_string()));
}

// Nit: one unreadable row does not fail the whole call, and a vanished row does not sit at
// the head of the queue forever.
#[test]
fn an_unreadable_row_is_parked_and_the_rest_still_sends() {
    let (dir, store) = store();
    let bad = inbox_item(&store, None, "Bad");
    let good = inbox_item(&store, None, "Good");
    let raw = rusqlite::Connection::open(dir.path().join("t.db")).unwrap();
    raw.execute_batch("PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    raw.execute(
        "UPDATE items SET medium = 'hologram' WHERE id = ?1",
        [bad.to_string()],
    )
    .unwrap();

    let sent = store.sync_pending(Some(500)).unwrap();
    let ids: Vec<&str> = sent
        .iter()
        .filter(|r| r.kind == SyncKind::Item)
        .map(|r| r.id.as_str())
        .collect();
    assert_eq!(ids, vec![good.to_string()], "{sent:?}");
    assert_eq!(
        store.sync_status().unwrap().failed,
        1,
        "the bad row is parked"
    );
}

#[test]
fn an_unreadable_local_row_does_not_fail_an_apply() {
    let (dir, store) = store();
    let bad = inbox_item(&store, None, "Bad");
    let raw = rusqlite::Connection::open(dir.path().join("t.db")).unwrap();
    raw.execute_batch("PRAGMA ignore_check_constraints = ON;")
        .unwrap();
    raw.execute(
        "UPDATE items SET medium = 'hologram' WHERE id = ?1",
        [bad.to_string()],
    )
    .unwrap();
    let local_at = pending_ids(&store)
        .iter()
        .find(|p| p.kind == SyncKind::Item)
        .unwrap()
        .modified_at;
    // The same time on both sides forces a payload comparison, which reads the bad row.
    let other = new_id();
    let report = store
        .sync_apply(&[
            item_rec(&bad.to_string(), local_at, "Bad", None, None),
            item_rec(&other, 5, "Other", None, None),
        ])
        .unwrap();
    assert!(exists(&store, &other), "{report:?}");
}

#[test]
fn an_outbox_row_with_no_underlying_row_is_removed() {
    let (dir, store) = store();
    let x = inbox_item(&store, None, "X");
    ack_all(&store);
    let raw = rusqlite::Connection::open(dir.path().join("t.db")).unwrap();
    raw.execute(
        "INSERT INTO sync_outbox (kind, id, modified_at, deleted, attempts) \
         VALUES ('content', ?1, 1, 0, 0)",
        [x.to_string()],
    )
    .unwrap();
    assert!(store.sync_pending(Some(1)).unwrap().is_empty());
    assert!(pending_ids(&store).is_empty(), "the orphan row is gone");
}
