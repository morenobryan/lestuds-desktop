//! Applying remote records: no echo, last writer wins, deletes, duplicates, focus, invariants,
//! deferral and the full-text index.

use lestuds_store::sync::merge::canonical_json;
use lestuds_store::sync::SyncKind;
use lestuds_store::MetadataPatch;
use serde_json::json;

use crate::support::{
    content_rec, count, dump, file, focus_section_rec, inbox_item, item_rec, key, lane, new_id,
    now, pending_ids, pending_kinds, progress_rec, section_rec, store, tombstone, Device, Relay,
};

fn titles(store: &lestuds_store::Store, id: &str) -> Option<String> {
    store
        .get_item(id.parse().unwrap())
        .unwrap()
        .map(|i| i.title)
}

#[test]
fn applying_remote_records_never_echoes_into_the_outbox() {
    let (_dir, store) = store();
    let (lane_id, item_id) = (new_id(), new_id());
    let report = store
        .sync_apply(&[
            section_rec(&lane_id, 10, "Rust"),
            item_rec(
                &item_id,
                10,
                "Hello",
                Some("https://example.com/a"),
                Some(&lane_id),
            ),
            progress_rec(&item_id, 10, 0.5),
            content_rec(&item_id, 10, "alpha beta"),
        ])
        .unwrap();
    assert_eq!((report.applied, report.deferred, report.dropped), (4, 0, 0));
    assert!(pending_ids(&store).is_empty(), "{:?}", pending_ids(&store));

    let item = store.get_item(item_id.parse().unwrap()).unwrap().unwrap();
    assert_eq!(item.title, "Hello");
    assert!((item.progress - 0.5).abs() < f64::EPSILON);
    assert_eq!(item.position_hint.as_deref(), Some("p. 3"));
    assert_eq!(item.section_id.map(|s| s.to_string()), Some(lane_id));
    assert_eq!(
        store
            .get_content(item_id.parse().unwrap())
            .unwrap()
            .unwrap()
            .text,
        "alpha beta"
    );

    // Updates and deletes stay silent too.
    store
        .sync_apply(&[
            item_rec(
                &item_id,
                20,
                "Hello again",
                Some("https://example.com/a"),
                None,
            ),
            tombstone(SyncKind::Content, &item_id, 0),
        ])
        .unwrap();
    store
        .sync_apply(&[tombstone(SyncKind::Item, &item_id, 0)])
        .unwrap();
    assert!(pending_ids(&store).is_empty());
    assert!(store.get_item(item_id.parse().unwrap()).unwrap().is_none());
}

#[test]
fn applying_is_idempotent() {
    let (_dir, store) = store();
    let (lane_id, item_id) = (new_id(), new_id());
    let batch = [
        section_rec(&lane_id, 10, "Rust"),
        item_rec(
            &item_id,
            10,
            "Hello",
            Some("https://example.com/a"),
            Some(&lane_id),
        ),
        content_rec(&item_id, 10, "alpha beta"),
    ];
    store.sync_apply(&batch).unwrap();
    let once = dump(&store);
    store.sync_apply(&batch).unwrap();
    assert_eq!(dump(&store), once);
}

#[test]
fn newer_schemas_stay_readable_and_uppercase_ids_are_accepted() {
    let (_dir, store) = store();
    let id = new_id();
    let mut record = item_rec(&id.to_uppercase(), 10, "Future", None, None);
    record.payload.as_mut().unwrap()["added_in_v2"] = json!({"anything": [1, 2, 3]});
    let report = store.sync_apply(&[record]).unwrap();
    assert_eq!(report.applied, 1);
    assert_eq!(titles(&store, &id).as_deref(), Some("Future"));
}

#[test]
fn a_remote_record_replaces_an_older_pending_change() {
    let (_dir, store) = store();
    let id = inbox_item(&store, Some("https://example.com/a"), "local");
    let pending = store.sync_pending(None).unwrap();
    let at = pending
        .iter()
        .find(|r| r.kind == SyncKind::Item)
        .unwrap()
        .modified_at;

    let report = store
        .sync_apply(&[item_rec(
            &id.to_string(),
            at + 1,
            "remote",
            Some("https://example.com/a"),
            None,
        )])
        .unwrap();
    assert_eq!(report.applied, 1);
    assert!(report.local_won.is_empty());
    assert_eq!(titles(&store, &id.to_string()).as_deref(), Some("remote"));
    assert!(
        !pending_kinds(&store).contains(&(SyncKind::Item, false)),
        "the pending item change is dropped"
    );
    assert!(
        pending_kinds(&store).contains(&(SyncKind::Progress, false)),
        "other kinds are untouched"
    );
}

#[test]
fn a_newer_local_change_wins_and_stays_queued() {
    let (_dir, store) = store();
    let id = inbox_item(&store, Some("https://example.com/a"), "local");
    let report = store
        .sync_apply(&[item_rec(
            &id.to_string(),
            5,
            "remote",
            Some("https://example.com/a"),
            None,
        )])
        .unwrap();
    assert_eq!(report.applied, 0);
    assert_eq!(report.local_won, [key(SyncKind::Item, &id.to_string())]);
    assert_eq!(titles(&store, &id.to_string()).as_deref(), Some("local"));
    assert!(pending_kinds(&store).contains(&(SyncKind::Item, false)));
}

#[test]
fn a_tie_goes_to_the_larger_payload_whichever_side_holds_it() {
    for (local_title, remote_title) in [("alpha", "omega"), ("omega", "alpha")] {
        let (_dir, store) = store();
        let id = inbox_item(&store, Some("https://example.com/a"), local_title);
        let pending = store.sync_pending(None).unwrap();
        let local = pending.iter().find(|r| r.kind == SyncKind::Item).unwrap();
        // Same record, same time, only the title differs.
        let mut remote = local.clone();
        remote.payload.as_mut().unwrap()["title"] = json!(remote_title);
        remote.system_fields = None;
        assert_eq!(remote.id, id.to_string());

        let local_wins = canonical_json(local.payload.as_ref().unwrap())
            > canonical_json(remote.payload.as_ref().unwrap());
        store.sync_apply(&[remote]).unwrap();
        assert_eq!(
            titles(&store, &id.to_string()).as_deref(),
            Some("omega"),
            "both devices pick the larger payload (local wins: {local_wins})"
        );
    }
}

#[test]
fn a_remote_delete_removes_the_item_and_everything_attached() {
    let (_dir, store) = store();
    let (lane_id, item_id) = (new_id(), new_id());
    store
        .sync_apply(&[
            section_rec(&lane_id, 10, "Rust"),
            item_rec(&item_id, 10, "Hello", None, Some(&lane_id)),
            content_rec(&item_id, 10, "alpha beta"),
        ])
        .unwrap();
    assert_eq!(store.search("alpha", 5).unwrap().len(), 1);

    let report = store
        .sync_apply(&[tombstone(SyncKind::Item, &item_id, 0)])
        .unwrap();
    assert_eq!(report.applied, 1);
    assert!(store.get_item(item_id.parse().unwrap()).unwrap().is_none());
    assert_eq!(count(&store, "item_content"), 0);
    assert!(store.search("alpha", 5).unwrap().is_empty());
    assert!(pending_ids(&store).is_empty());
}

#[test]
fn a_remote_delete_with_no_known_time_beats_a_pending_edit() {
    let (_dir, store) = store();
    let id = inbox_item(&store, Some("https://example.com/a"), "A");
    store
        .sync_apply(&[tombstone(SyncKind::Item, &id.to_string(), 0)])
        .unwrap();
    assert!(store.get_item(id).unwrap().is_none());
    assert!(
        !pending_kinds(&store).contains(&(SyncKind::Item, false)),
        "the item's pending change is gone: {:?}",
        pending_kinds(&store)
    );
}

#[test]
fn a_known_older_remote_delete_loses_to_a_newer_local_edit() {
    let (_dir, store) = store();
    let id = inbox_item(&store, Some("https://example.com/a"), "A");
    let report = store
        .sync_apply(&[tombstone(SyncKind::Item, &id.to_string(), 5)])
        .unwrap();
    assert_eq!(report.local_won, [key(SyncKind::Item, &id.to_string())]);
    assert!(store.get_item(id).unwrap().is_some());
}

#[test]
fn a_local_delete_beats_an_older_remote_edit_and_loses_to_a_newer_one() {
    let (_dir, store) = store();
    let id = inbox_item(&store, Some("https://example.com/a"), "A");
    store.delete_item(id).unwrap();
    let at = pending_ids(&store)
        .iter()
        .find(|p| p.kind == SyncKind::Item)
        .unwrap()
        .modified_at;
    let url = Some("https://example.com/a");

    let report = store
        .sync_apply(&[item_rec(&id.to_string(), at - 1, "old edit", url, None)])
        .unwrap();
    assert_eq!(report.local_won, [key(SyncKind::Item, &id.to_string())]);
    assert!(store.get_item(id).unwrap().is_none());

    let report = store
        .sync_apply(&[item_rec(&id.to_string(), at + 1, "revived", url, None)])
        .unwrap();
    assert_eq!(report.applied, 1);
    assert_eq!(titles(&store, &id.to_string()).as_deref(), Some("revived"));
    assert!(
        !pending_kinds(&store).contains(&(SyncKind::Item, true)),
        "the tombstone is dropped"
    );
}

#[test]
fn a_content_delete_clears_the_body_from_the_index() {
    let (_dir, store) = store();
    let id = new_id();
    store
        .sync_apply(&[
            item_rec(&id, 10, "Title word", None, None),
            content_rec(&id, 10, "needle haystack"),
        ])
        .unwrap();
    assert_eq!(store.search("needle", 5).unwrap().len(), 1);
    store
        .sync_apply(&[tombstone(SyncKind::Content, &id, 0)])
        .unwrap();
    assert!(store.search("needle", 5).unwrap().is_empty());
    assert_eq!(
        store.search("word", 5).unwrap().len(),
        1,
        "the title is still indexed"
    );
    assert!(store.get_content(id.parse().unwrap()).unwrap().is_none());
}

#[test]
fn a_progress_delete_resets_the_reading_columns() {
    let (_dir, store) = store();
    let id = new_id();
    store
        .sync_apply(&[
            item_rec(&id, 10, "T", None, None),
            progress_rec(&id, 10, 0.7),
        ])
        .unwrap();
    store
        .sync_apply(&[tombstone(SyncKind::Progress, &id, 0)])
        .unwrap();
    let item = store.get_item(id.parse().unwrap()).unwrap().unwrap();
    assert!(item.progress.abs() < f64::EPSILON);
    assert!(item.position_hint.is_none() && item.last_opened_at.is_none());
}

#[test]
fn applying_content_rewrites_the_full_text_index() {
    let (_dir, store) = store();
    let id = new_id();
    store
        .sync_apply(&[item_rec(&id, 10, "Plain title", None, None)])
        .unwrap();
    assert!(store.search("zebra", 5).unwrap().is_empty());
    store
        .sync_apply(&[content_rec(&id, 10, "a zebra crossing")])
        .unwrap();
    let hits = store.search("zebra", 5).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].item_id.to_string(), id);
    // A title change keeps the body indexed.
    store
        .sync_apply(&[item_rec(&id, 20, "Renamed", None, None)])
        .unwrap();
    assert_eq!(store.search("zebra", 5).unwrap().len(), 1);
    assert_eq!(store.search("renamed", 5).unwrap().len(), 1);
    // New content replaces the old body.
    store
        .sync_apply(&[content_rec(&id, 30, "a quagga instead")])
        .unwrap();
    assert!(store.search("zebra", 5).unwrap().is_empty());
    assert_eq!(store.search("quagga", 5).unwrap().len(), 1);
}

#[test]
fn an_item_waits_for_its_lane_and_applies_when_it_arrives() {
    let (_dir, store) = store();
    let (lane_id, item_id) = (new_id(), new_id());
    let report = store
        .sync_apply(&[
            item_rec(&item_id, 10, "Waiting", None, Some(&lane_id)),
            progress_rec(&item_id, 10, 0.3),
            content_rec(&item_id, 10, "later words"),
        ])
        .unwrap();
    assert_eq!((report.applied, report.deferred, report.dropped), (0, 3, 0));
    assert!(store.get_item(item_id.parse().unwrap()).unwrap().is_none());
    assert_eq!(store.sync_status().unwrap().deferred, 3);

    let report = store
        .sync_apply(&[section_rec(&lane_id, 10, "Rust")])
        .unwrap();
    assert_eq!((report.applied, report.deferred), (4, 0));
    let item = store.get_item(item_id.parse().unwrap()).unwrap().unwrap();
    assert_eq!(item.title, "Waiting");
    assert!((item.progress - 0.3).abs() < 1e-9);
    assert_eq!(store.search("later", 5).unwrap().len(), 1);
    assert!(pending_ids(&store).is_empty());
}

#[test]
fn progress_that_beats_its_item_is_deferred_until_the_item_arrives() {
    let (_dir, store) = store();
    let id = new_id();
    let report = store.sync_apply(&[progress_rec(&id, 10, 0.4)]).unwrap();
    assert_eq!(report.deferred, 1);
    let report = store
        .sync_apply(&[item_rec(&id, 10, "T", None, None)])
        .unwrap();
    assert_eq!((report.applied, report.deferred), (2, 0));
}

#[test]
fn a_deleted_item_discards_what_was_deferred_for_it() {
    let (_dir, store) = store();
    let id = new_id();
    store
        .sync_apply(&[progress_rec(&id, 10, 0.4), content_rec(&id, 10, "x y")])
        .unwrap();
    assert_eq!(store.sync_status().unwrap().deferred, 2);
    store
        .sync_apply(&[tombstone(SyncKind::Item, &id, 0)])
        .unwrap();
    assert_eq!(store.sync_status().unwrap().deferred, 0);
}

#[test]
fn records_for_an_item_deleted_here_wait_in_case_a_newer_edit_revives_it() {
    let (_dir, store) = store();
    let id = inbox_item(&store, Some("https://example.com/a"), "A");
    store.delete_item(id).unwrap();
    let at = pending_ids(&store)
        .iter()
        .find(|p| p.kind == SyncKind::Item)
        .unwrap()
        .modified_at;

    let report = store
        .sync_apply(&[content_rec(&id.to_string(), at, "late words")])
        .unwrap();
    assert_eq!((report.deferred, report.dropped), (1, 0));

    // A newer edit of the item brings it back, and the waiting content with it.
    let report = store
        .sync_apply(&[item_rec(
            &id.to_string(),
            at + 1,
            "revived",
            Some("https://example.com/a"),
            None,
        )])
        .unwrap();
    assert_eq!((report.applied, report.deferred), (2, 0));
    assert_eq!(store.search("late", 5).unwrap().len(), 1);
}

#[test]
fn deferred_records_expire_after_thirty_days() {
    let (_dir, store) = store();
    let id = new_id();
    store.sync_apply(&[progress_rec(&id, 10, 0.4)]).unwrap();
    assert_eq!(store.sync_status().unwrap().deferred, 1);
    // Age the row by a month and a day.
    store
        .with_reader(|conn| {
            conn.execute(
                "UPDATE sync_deferred SET deferred_at = deferred_at - 2678400000",
                [],
            )
        })
        .unwrap();
    store.sync_apply(&[]).unwrap();
    assert_eq!(store.sync_status().unwrap().deferred, 0);
}

#[test]
fn an_item_that_breaks_the_state_rules_is_dropped_whole() {
    let (_dir, store) = store();
    let (lane_id, id) = (new_id(), new_id());
    store
        .sync_apply(&[section_rec(&lane_id, 1, "Rust")])
        .unwrap();
    let mut queued_without_lane = item_rec(&id, 10, "Bad", None, None);
    queued_without_lane.payload.as_mut().unwrap()["state"] = json!("queued");
    let mut inbox_with_lane = item_rec(&new_id(), 10, "Bad too", None, Some(&lane_id));
    inbox_with_lane.payload.as_mut().unwrap()["state"] = json!("inbox");
    let mut bad_progress = progress_rec(&id, 10, 7.0);
    bad_progress.payload.as_mut().unwrap()["progress"] = json!(7.0);

    let report = store
        .sync_apply(&[queued_without_lane, inbox_with_lane, bad_progress])
        .unwrap();
    assert_eq!(report.dropped, 3, "{:?}", report.dropped_records);
    assert_eq!(report.applied, 0);
    assert_eq!(count(&store, "items"), 0, "nothing is half applied");
}

#[test]
fn unreadable_ids_timestamps_and_urls_are_dropped() {
    let (_dir, store) = store();
    let mut bad_time = item_rec(&new_id(), 10, "T", None, None);
    bad_time.payload.as_mut().unwrap()["added_at"] = json!("yesterday");
    let bad_url = item_rec(&new_id(), 10, "T", Some("ftp://example.com/x"), None);
    let bad_id = item_rec("not-a-uuid", 10, "T", None, None);
    let report = store.sync_apply(&[bad_time, bad_url, bad_id]).unwrap();
    assert_eq!(report.dropped, 3, "{:?}", report.dropped_records);
}

#[test]
fn applying_a_pending_item_queues_no_extraction_job() {
    let (_dir, store) = store();
    let id = new_id();
    let mut record = item_rec(&id, 10, "Fetch me", Some("https://example.com/fetch"), None);
    record.payload.as_mut().unwrap()["extraction_status"] = json!("pending");
    store.sync_apply(&[record]).unwrap();
    assert_eq!(count(&store, "jobs"), 0);
    let item = store.get_item(id.parse().unwrap()).unwrap().unwrap();
    assert_eq!(
        item.extraction_status,
        lestuds_core::ExtractionStatus::Pending
    );
}

#[test]
fn system_fields_are_kept_and_a_remote_delete_forgets_them() {
    let (_dir, store) = store();
    let id = new_id();
    let mut record = item_rec(&id, 10, "T", None, None);
    record.system_fields = Some("c3lz".into());
    store.sync_apply(&[record]).unwrap();
    assert_eq!(count(&store, "sync_records"), 1);

    // A local edit goes out with the server's change tag.
    store
        .update_metadata(
            id.parse().unwrap(),
            &MetadataPatch {
                title: Some("T2".into()),
                ..MetadataPatch::default()
            },
            now(),
        )
        .unwrap();
    let pending = store.sync_pending(None).unwrap();
    assert_eq!(pending[0].system_fields.as_deref(), Some("c3lz"));

    store
        .sync_apply(&[tombstone(SyncKind::Item, &id, 0)])
        .unwrap();
    assert_eq!(count(&store, "sync_records"), 0);
}

#[test]
fn system_fields_are_stored_even_when_the_local_copy_wins() {
    let (_dir, store) = store();
    let id = inbox_item(&store, Some("https://example.com/a"), "A");
    let mut stale = item_rec(
        &id.to_string(),
        1,
        "stale",
        Some("https://example.com/a"),
        None,
    );
    stale.system_fields = Some("c2VydmVy".into());
    store.sync_apply(&[stale]).unwrap();
    let pending = store.sync_pending(None).unwrap();
    let item = pending.iter().find(|r| r.kind == SyncKind::Item).unwrap();
    assert_eq!(item.system_fields.as_deref(), Some("c2VydmVy"));
}

#[test]
fn applying_a_focus_lane_clears_the_other_focus_flag() {
    let (_dir, store) = store();
    let (a, b) = (new_id(), new_id());
    store.sync_apply(&[focus_section_rec(&a, 10, "A")]).unwrap();
    store.sync_apply(&[focus_section_rec(&b, 20, "B")]).unwrap();
    let focus: Vec<String> = store
        .list_sections()
        .unwrap()
        .into_iter()
        .filter(|s| s.is_focus)
        .map(|s| s.id.to_string())
        .collect();
    assert_eq!(focus, [b]);
    // The cleared lane is queued so the other device sees it too.
    assert!(pending_ids(&store)
        .iter()
        .any(|p| p.kind == SyncKind::Section && p.id == a));
}

#[test]
fn archived_lanes_sync_and_release_their_name() {
    let (_dir, store) = store();
    let a = new_id();
    let mut archived = section_rec(&a, 10, "Old");
    archived.payload.as_mut().unwrap()["archived_at"] = json!("2026-02-01T00:00:00.000000000Z");
    store.sync_apply(&[archived]).unwrap();
    assert!(store.list_sections().unwrap().is_empty());
    // The name is free for a new lane.
    let b = new_id();
    let report = store.sync_apply(&[section_rec(&b, 11, "Old")]).unwrap();
    assert_eq!(report.applied, 1);
    assert_eq!(store.list_sections().unwrap().len(), 1);
}

// -- two stores ---------------------------------------------------------------------------

fn both() -> (Relay, Device, Device) {
    (Relay::default(), Device::new(0), Device::new(1))
}

#[test]
fn two_stores_converge_on_a_simple_library() {
    let (mut relay, mut a, mut b) = both();
    let item = inbox_item(&a.store, Some("https://example.com/a"), "A");
    file(&a.store, item, "Rust");
    a.store
        .put_content(
            item,
            &lestuds_store::Content {
                html: "<p>x</p>".into(),
                text: "needle".into(),
                word_count: 1,
            },
        )
        .unwrap();
    relay.settle(&mut [&mut a, &mut b]);
    assert_eq!(dump(&a.store), dump(&b.store));
    assert_eq!(b.store.search("needle", 5).unwrap().len(), 1);
    assert_eq!(b.store.list_sections().unwrap().len(), 1);
}

#[test]
fn the_same_link_captured_on_two_devices_converges_on_the_older_item() {
    let (mut relay, mut a, mut b) = both();
    let url = Some("https://example.com/same");
    let on_a = inbox_item(&a.store, url, "from a");
    let on_b = inbox_item(&b.store, url, "from b");
    // Both captured at the fixture's instant, so the smaller id wins.
    let winner = on_a.to_string().min(on_b.to_string());

    relay.settle(&mut [&mut a, &mut b]);
    assert_eq!(dump(&a.store), dump(&b.store));
    for device in [&a, &b] {
        let items = device
            .store
            .list_all_in_state(lestuds_core::ItemState::Inbox)
            .unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id.to_string(), winner);
    }
    // The loser's delete synced: nothing is left to send, and later rounds stay quiet.
    assert!(pending_ids(&a.store).is_empty() && pending_ids(&b.store).is_empty());
}

#[test]
fn the_earlier_added_item_wins_a_duplicate_link_even_with_the_larger_id() {
    let (_dir, store) = store();
    let url = "https://example.com/dup";
    let local = inbox_item(&store, Some(url), "local"); // added_at = fixture instant (2023)
    let mut incoming = item_rec(&new_id(), 10, "remote", Some(url), None);
    incoming.payload.as_mut().unwrap()["added_at"] = json!("2020-01-01T00:00:00.000000000Z");
    let incoming_id = incoming.id.clone();
    let report = store.sync_apply(&[incoming]).unwrap();
    assert_eq!(report.applied, 1);
    assert!(
        store.get_item(local).unwrap().is_none(),
        "the later-added local item lost"
    );
    assert!(titles(&store, &incoming_id).is_some());
    assert!(pending_ids(&store)
        .iter()
        .any(|p| p.kind == SyncKind::Item && p.id == local.to_string() && p.deleted));

    // And the other way round: a later incoming duplicate is dropped and deleted remotely.
    let mut late = item_rec(&new_id(), 10, "late", Some(url), None);
    late.payload.as_mut().unwrap()["added_at"] = json!("2030-01-01T00:00:00.000000000Z");
    let late_id = late.id.clone();
    let report = store.sync_apply(&[late]).unwrap();
    assert_eq!((report.applied, report.dropped), (0, 1));
    assert!(pending_ids(&store)
        .iter()
        .any(|p| p.kind == SyncKind::Item && p.id == late_id && p.deleted));
}

#[test]
fn two_lanes_with_one_name_converge_on_the_smaller_id_and_keep_their_items() {
    let (mut relay, mut a, mut b) = both();
    let lane_a = lane(&a.store, "Reading");
    let lane_b = lane(&b.store, "reading");
    let item_a = inbox_item(&a.store, Some("https://example.com/a"), "A");
    file(&a.store, item_a, "Reading");
    let item_b = inbox_item(&b.store, Some("https://example.com/b"), "B");
    file(&b.store, item_b, "Reading");
    let winner = lane_a.id.to_string().min(lane_b.id.to_string());

    relay.settle(&mut [&mut a, &mut b]);
    assert_eq!(dump(&a.store), dump(&b.store));
    for device in [&a, &b] {
        let lanes = device.store.list_sections().unwrap();
        assert_eq!(lanes.len(), 1);
        assert_eq!(lanes[0].id.to_string(), winner);
        for item in [item_a, item_b] {
            let item = device.store.get_item(item).unwrap().unwrap();
            assert_eq!(
                item.section_id.map(|s| s.to_string()).as_deref(),
                Some(winner.as_str())
            );
        }
    }
}

#[test]
fn concurrent_focus_changes_converge() {
    let (mut relay, mut a, mut b) = both();
    let one = lane(&a.store, "One");
    relay.settle(&mut [&mut a, &mut b]);
    let two = lane(&b.store, "Two");
    relay.settle(&mut [&mut a, &mut b]);

    a.store.set_focus(Some(one.id)).unwrap();
    b.store.set_focus(Some(two.id)).unwrap();
    relay.settle(&mut [&mut a, &mut b]);
    assert_eq!(dump(&a.store), dump(&b.store));
    let focused = |d: &Device| {
        d.store
            .list_sections()
            .unwrap()
            .iter()
            .filter(|s| s.is_focus)
            .count()
    };
    assert!(focused(&a) <= 1 && focused(&b) <= 1);
}

#[test]
fn reading_on_one_device_does_not_overwrite_a_triage_on_the_other() {
    let (mut relay, mut a, mut b) = both();
    let item = inbox_item(&a.store, Some("https://example.com/a"), "A");
    file(&a.store, item, "Rust");
    a.store.open_item(item, now()).unwrap();
    relay.settle(&mut [&mut a, &mut b]);

    // The Mac completes the item while the phone, offline, records reading progress.
    a.store.complete_item(item, now()).unwrap();
    b.store.set_progress(item, 0.6, now()).unwrap();
    relay.settle(&mut [&mut a, &mut b]);

    assert_eq!(dump(&a.store), dump(&b.store));
    let merged = a.store.get_item(item).unwrap().unwrap();
    assert_eq!(
        merged.state,
        lestuds_core::ItemState::Done,
        "the triage survived"
    );
    assert!(
        (merged.progress - 0.6).abs() < 1e-9,
        "and so did the progress"
    );
}
