//! Regressions from the review of the sync merge: each test is a scenario two devices can
//! reach, and what both must end up with.

use lestuds_store::sync::SyncKind;

use crate::support::*;

fn now_ms() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap()
}

fn notes(store: &lestuds_store::Store, id: &str) -> Option<String> {
    store.get_item(id.parse().unwrap()).unwrap().unwrap().notes
}

fn exists(store: &lestuds_store::Store, id: &str) -> bool {
    store.get_item(id.parse().unwrap()).unwrap().is_some()
}

/// `(id, name_key, archived)` of every lane, sorted by id.
fn lanes(store: &lestuds_store::Store) -> Vec<(String, String, bool)> {
    store
        .with_reader(|conn| {
            conn.prepare("SELECT id, name, archived_at FROM sections ORDER BY id")?
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?.is_some(),
                    ))
                })?
                .collect()
        })
        .unwrap()
}

fn has_tombstone(store: &lestuds_store::Store, kind: SyncKind, id: &str) -> bool {
    pending_ids(store)
        .iter()
        .any(|p| p.kind == kind && p.id == id && p.deleted)
}

// B1: the other device deleted X (url U) and recaptured U as Z; both arrive in one batch.
#[test]
fn a_recapture_arriving_with_the_deletion_of_the_old_item_survives() {
    let (_d, store) = store();
    let x = new_id();
    let mut xr = item_rec(&x, 10, "X", Some("https://example.com/u"), None);
    xr.payload.as_mut().unwrap()["added_at"] = serde_json::json!("2026-01-01T00:00:00.000000000Z");
    store.sync_apply(&[xr]).unwrap();
    let z = new_id();
    let mut zr = item_rec(&z, 30, "Z", Some("https://example.com/u"), None);
    zr.payload.as_mut().unwrap()["added_at"] = serde_json::json!("2026-02-01T00:00:00.000000000Z");

    let report = store
        .sync_apply(&[tombstone(SyncKind::Item, &x, 0), zr])
        .unwrap();

    assert!(!exists(&store, &x), "the deleted item is gone");
    assert!(exists(&store, &z), "the recapture is kept");
    assert_eq!(report.dropped, 0, "{report:?}");
    assert!(
        pending_ids(&store).is_empty(),
        "nothing is sent back: {:?}",
        pending_kinds(&store)
    );
}

// B2: the other device archived lane "Rust" and made a new lane "Rust"; one batch.
#[test]
fn an_archived_lane_and_a_new_lane_with_its_name_in_one_batch_both_survive() {
    // Both id orders: the new lane sorting before and after the archived one.
    for (old, new) in [
        (
            "00000000-0000-4000-8000-00000000000b",
            "00000000-0000-4000-8000-00000000000a",
        ),
        (
            "00000000-0000-4000-8000-00000000000a",
            "00000000-0000-4000-8000-00000000000b",
        ),
    ] {
        let (_d, store) = store();
        store.sync_apply(&[section_rec(old, 10, "Rust")]).unwrap();
        let done = new_id();
        let mut done_rec = item_rec(&done, 11, "Finished", None, Some(old));
        {
            let p = done_rec.payload.as_mut().unwrap();
            p["state"] = serde_json::json!("done");
            p["finished_at"] = serde_json::json!("2026-02-01T00:00:00.000000000Z");
        }
        store.sync_apply(&[done_rec]).unwrap();

        let mut archived = section_rec(old, 20, "Rust");
        archived.payload.as_mut().unwrap()["archived_at"] =
            serde_json::json!("2026-03-01T00:00:00.000000000Z");
        let report = store
            .sync_apply(&[archived, section_rec(new, 21, "Rust")])
            .unwrap();

        let found = lanes(&store);
        assert_eq!(
            found,
            {
                let mut want = vec![
                    (old.to_string(), "Rust".to_string(), true),
                    (new.to_string(), "Rust".to_string(), false),
                ];
                want.sort();
                want
            },
            "old={old} new={new} {report:?}"
        );
        let item = store.get_item(done.parse().unwrap()).unwrap().unwrap();
        assert_eq!(item.section_id.unwrap().to_string(), old, "history stays");
        assert!(
            pending_ids(&store).is_empty(),
            "{:?}",
            pending_kinds(&store)
        );
    }
}

// Renaming two lanes into each other's names in one batch is not a name collision.
#[test]
fn two_lanes_swapping_names_in_one_batch_keep_their_items() {
    let (_d, store) = store();
    let a = "00000000-0000-4000-8000-00000000000a";
    let b = "00000000-0000-4000-8000-00000000000b";
    store
        .sync_apply(&[section_rec(a, 10, "Foo"), section_rec(b, 10, "Bar")])
        .unwrap();
    store
        .sync_apply(&[section_rec(a, 20, "Bar"), section_rec(b, 20, "Foo")])
        .unwrap();
    assert_eq!(
        lanes(&store),
        vec![
            (a.to_string(), "Bar".to_string(), false),
            (b.to_string(), "Foo".to_string(), false),
        ]
    );
    assert!(pending_ids(&store).is_empty());
}

// S1: remote wins but is deferred; the stale local edit must not stay queued.
#[test]
fn a_remote_win_that_has_to_wait_for_its_lane_drops_the_stale_local_edit() {
    let (_d, store) = store();
    let x = inbox_item(&store, None, "X");
    file(&store, x, "Rust");
    ack_all(&store);
    store.set_notes(x, Some("local older"), now()).unwrap();
    let local_at = pending_ids(&store)
        .iter()
        .find(|p| p.kind == SyncKind::Item)
        .unwrap()
        .modified_at;
    let lane2 = new_id();
    let mut rec = item_rec(&x.to_string(), local_at + 10_000, "X", None, Some(&lane2));
    rec.payload.as_mut().unwrap()["notes"] = serde_json::json!("remote newer");

    store.sync_apply(&[rec]).unwrap();
    assert!(
        !pending_kinds(&store).contains(&(SyncKind::Item, false)),
        "the losing local edit is not sent: {:?}",
        pending_kinds(&store)
    );

    ack_all(&store);
    store
        .sync_apply(&[section_rec(&lane2, local_at + 10_000, "Go")])
        .unwrap();
    assert_eq!(
        notes(&store, &x.to_string()).as_deref(),
        Some("remote newer")
    );
}

// S2: a local edit made while a record waits discards what waited.
#[test]
fn a_local_edit_discards_the_deferred_record_for_the_same_item() {
    let (_d, store) = store();
    let x = inbox_item(&store, None, "X");
    file(&store, x, "Rust");
    ack_all(&store);
    let lane2 = new_id();
    let mut rec = item_rec(&x.to_string(), now_ms() - 60_000, "X", None, Some(&lane2));
    rec.payload.as_mut().unwrap()["notes"] = serde_json::json!("remote older");
    store.sync_apply(&[rec]).unwrap();
    assert_eq!(store.sync_status().unwrap().deferred, 1);

    store.set_notes(x, Some("local newer"), now()).unwrap();
    assert_eq!(
        store.sync_status().unwrap().deferred,
        0,
        "the local write discarded it"
    );
    ack_all(&store); // the server now holds "local newer"
    store
        .sync_apply(&[section_rec(&lane2, now_ms(), "Go")])
        .unwrap();

    assert_eq!(
        notes(&store, &x.to_string()).as_deref(),
        Some("local newer")
    );
    assert!(pending_ids(&store).is_empty());
}

#[test]
fn a_local_delete_discards_the_deferred_record_for_the_same_item() {
    let (_d, store) = store();
    let x = inbox_item(&store, None, "X");
    file(&store, x, "Rust");
    ack_all(&store);
    let lane2 = new_id();
    store
        .sync_apply(&[item_rec(
            &x.to_string(),
            now_ms() - 60_000,
            "X",
            None,
            Some(&lane2),
        )])
        .unwrap();
    store.delete_item(x).unwrap();
    ack_all(&store);
    store
        .sync_apply(&[section_rec(&lane2, now_ms(), "Go")])
        .unwrap();
    assert!(!exists(&store, &x.to_string()), "the item stays deleted");
}

// S3: an update to an item that exists here loses the duplicate-URL rule.
#[test]
fn a_known_item_whose_update_loses_a_duplicate_url_is_removed_here_too() {
    let (_d, store) = store();
    let _x = inbox_item(&store, Some("https://example.com/u"), "X"); // added 2023
    ack_all(&store);
    let y = new_id();
    store
        .sync_apply(&[item_rec(&y, 10, "Y", Some("https://example.com/v"), None)])
        .unwrap();
    store
        .sync_apply(&[item_rec(&y, 20, "Y", Some("https://example.com/u"), None)])
        .unwrap();

    assert!(!exists(&store, &y), "the loser is gone from this device");
    assert!(has_tombstone(&store, SyncKind::Item, &y));
    assert!(has_tombstone(&store, SyncKind::Progress, &y));
    assert!(
        !has_tombstone(&store, SyncKind::Content, &y),
        "it never had content"
    );
}

// Nit: a lane deleted remotely with no alias sends its items to the inbox but keeps what a
// local archive keeps: the finish time of done items.
#[test]
fn a_remote_lane_delete_with_no_alias_keeps_the_finish_time_of_done_items() {
    let (_d, store) = store();
    let lane = new_id();
    store.sync_apply(&[section_rec(&lane, 10, "Rust")]).unwrap();
    let queued = new_id();
    let finished = new_id();
    let mut done = item_rec(&finished, 11, "Finished", None, Some(&lane));
    {
        let p = done.payload.as_mut().unwrap();
        p["state"] = serde_json::json!("done");
        p["finished_at"] = serde_json::json!("2026-02-01T00:00:00.000000000Z");
    }
    store
        .sync_apply(&[item_rec(&queued, 11, "Queued", None, Some(&lane)), done])
        .unwrap();

    store
        .sync_apply(&[tombstone(SyncKind::Section, &lane, 0)])
        .unwrap();

    let queued = store.get_item(queued.parse().unwrap()).unwrap().unwrap();
    assert_eq!(queued.state, lestuds_core::ItemState::Inbox);
    assert!(queued.section_id.is_none());
    let finished = store.get_item(finished.parse().unwrap()).unwrap().unwrap();
    assert_eq!(finished.state, lestuds_core::ItemState::Inbox);
    assert!(finished.section_id.is_none());
    assert!(finished.finished_at.is_some(), "finished_at stays");
    assert!(lanes(&store).is_empty());
}

#[test]
fn a_remote_lane_delete_with_no_alias_and_no_history_removes_the_lane() {
    let (_d, store) = store();
    let lane = new_id();
    store.sync_apply(&[section_rec(&lane, 10, "Rust")]).unwrap();
    let queued = new_id();
    store
        .sync_apply(&[item_rec(&queued, 11, "Queued", None, Some(&lane))])
        .unwrap();
    store
        .sync_apply(&[tombstone(SyncKind::Section, &lane, 0)])
        .unwrap();
    assert!(lanes(&store).is_empty());
    assert!(exists(&store, &queued));
}
