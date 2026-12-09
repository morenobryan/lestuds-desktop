//! Notices, undo and inbox row recovery through the app core.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::assert_is_empty
)]

mod support;

use lestuds_core::{ExtractionStatus, Item, ItemId, ItemState, Medium, NewItem, Section};
use lestuds_core::{SectionId, SectionKind};
use lestuds_desktop::app::command::{FieldId, Modifiers};
use lestuds_desktop::app::{Command, Effect, JobLabel, KeyInput, Tick};
use lestuds_desktop::View;
use lestuds_store::Store;
use serde_json::{json, Value};
use support::{fixed_now, harness_with, Harness};

fn cmd(value: &Value) -> Command {
    serde_json::from_value(value.clone()).expect("command parses")
}

fn lane(name: &str, position: i32) -> Section {
    Section {
        id: SectionId::new(),
        name: name.to_owned(),
        kind: SectionKind::Evergreen,
        position,
        is_focus: false,
        colour: None,
    }
}

fn item(title: &str, lane: Option<&Section>, priority: f64) -> Item {
    let mut item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(format!("https://example.test/{title}")),
            title: title.to_owned(),
            medium: Medium::Article,
            section_id: lane.map(|lane| lane.id),
            est_minutes: lane.map(|_| 5),
        },
        fixed_now(),
    )
    .unwrap();
    item.priority = priority;
    item
}

fn seeded(sections: Vec<Section>, items: Vec<Item>) -> Harness {
    let mut harness = harness_with(move |home| {
        let mut store = Store::open(&home.join("lestuds.db")).unwrap();
        store.migrate().unwrap();
        for section in &sections {
            store.insert_section(section).unwrap();
        }
        for item in &items {
            store.insert_item(item).unwrap();
        }
    });
    harness.settle();
    harness.send_and_settle(cmd(&json!({"type": "refresh"})));
    harness
}

/// Like [`seeded`], but the items arrive after the app (and its extraction worker)
/// started, so no job exists for them and their stored extraction status holds.
fn seeded_late(sections: Vec<Section>, items: &[Item]) -> Harness {
    let mut harness = seeded(sections, vec![]);
    let store = Store::open_existing(&harness.home.join("lestuds.db")).unwrap();
    for item in items {
        store.insert_item(item).unwrap();
    }
    harness.send_and_settle(cmd(&json!({"type": "refresh"})));
    harness
}

fn id_json(kind: &str, id: ItemId) -> Value {
    json!({"type": kind, "id": id.to_string()})
}

fn undo_key() -> Command {
    Command::Key(KeyInput {
        key: "z".to_owned(),
        modifiers: Modifiers {
            command: true,
            ..Modifiers::default()
        },
        repeat: false,
    })
}

fn stored(harness: &Harness, id: ItemId) -> Item {
    let store = Store::open_existing(&harness.home.join("lestuds.db")).unwrap();
    store.get_item(id).unwrap().unwrap()
}

fn expire_ticks(harness: &Harness) -> Vec<u64> {
    harness
        .timers
        .iter()
        .filter_map(|timer| match timer.tick {
            Tick::NoticeExpire { revision } => Some(revision),
            _ => None,
        })
        .collect()
}

// ---- F1: notices ---------------------------------------------------------------

#[test]
fn a_screen_hint_does_not_follow_the_user_to_another_screen() {
    let mut harness = seeded(vec![lane("Study", 0)], vec![]);
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "inbox"})));
    harness.key("t");
    assert_eq!(
        harness.state.controller().notice(),
        Some("Select inbox items with Space first.")
    );
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "bench"})));
    assert_eq!(harness.state.controller().notice(), None);
    assert!(harness.state.view_state().banners.is_empty());
}

#[test]
fn a_capture_confirmation_survives_the_navigation_it_caused() {
    let (url, server, handle) = support::start_article_server();
    let mut harness = seeded(vec![lane("Study", 0)], vec![]);
    harness.send(cmd(&json!({"type": "openAdd"})));
    harness.send(cmd(
        &json!({"type": "setText", "field": {"type": "add", "field": "link"}, "text": format!("{url}/a")}),
    ));
    harness.send(cmd(&json!({"type": "submitAdd"})));
    harness.settle();
    let before = harness.state.controller().notice().map(str::to_owned);
    assert!(
        before
            .as_deref()
            .is_some_and(|text| text.starts_with("Saved")),
        "{before:?}"
    );
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "inbox"})));
    assert_eq!(
        harness.state.controller().notice().map(str::to_owned),
        before
    );
    support::stop_server(&server, handle);
}

#[test]
fn a_notice_expires_on_its_timer_and_a_newer_one_is_not_cut_short() {
    let study = lane("Study", 0);
    let first = item("first", Some(&study), 2.0);
    let second = item("second", Some(&study), 1.0);
    let mut harness = seeded(vec![study], vec![first.clone(), second.clone()]);

    harness.send_and_settle(cmd(&id_json("completeItem", first.id)));
    let first_expiry = *expire_ticks(&harness).last().expect("a timer is armed");
    harness.send_and_settle(cmd(&id_json("completeItem", second.id)));
    let second_expiry = *expire_ticks(&harness).last().expect("a newer timer");
    assert_ne!(first_expiry, second_expiry);

    harness.fire(Tick::NoticeExpire {
        revision: first_expiry,
    });
    assert_eq!(
        harness.state.controller().notice(),
        Some("Marked done"),
        "the older timer must not clear the newer notice"
    );
    harness.fire(Tick::NoticeExpire {
        revision: second_expiry,
    });
    assert_eq!(harness.state.controller().notice(), None);
}

#[test]
fn dismissing_a_banner_clears_it_and_leaves_an_error_alone() {
    let study = lane("Study", 0);
    let first = item("first", Some(&study), 2.0);
    let mut harness = seeded(vec![study], vec![first.clone()]);
    harness.send_and_settle(cmd(&id_json("completeItem", first.id)));

    let banners = harness.state.view_state().banners;
    assert_eq!(banners.len(), 1);
    assert!(banners[0].dismiss_label.is_some());
    harness.send_and_settle(cmd(&json!({"type": "dismissBanner", "kind": "notice"})));
    assert_eq!(harness.state.controller().notice(), None);
    assert!(harness.state.view_state().banners.is_empty());
}

// ---- F16: undo ------------------------------------------------------------------

#[test]
fn undo_brings_back_a_done_item() {
    let study = lane("Study", 0);
    let first = item("first", Some(&study), 2.0);
    let mut harness = seeded(vec![study], vec![first.clone()]);

    harness.send_and_settle(cmd(&id_json("completeItem", first.id)));
    assert_eq!(stored(&harness, first.id).state, ItemState::Done);
    let banners = harness.state.view_state().banners;
    assert_eq!(banners[0].text, "Marked done");
    assert_eq!(banners[0].action_label.as_deref(), Some("Undo ⌘Z"));

    harness.send_and_settle(undo_key());
    let back = stored(&harness, first.id);
    assert_eq!(back.state, ItemState::Queued);
    assert_eq!(back.finished_at, None);
    assert_eq!(harness.state.controller().bench().bench.entries.len(), 1);
    assert_eq!(
        harness.state.controller().notice(),
        Some("Put back on your Bench")
    );

    // Undo is single-shot.
    let labels = harness.send(undo_key());
    assert!(labels.is_empty(), "{labels:?}");
}

#[test]
fn undo_of_done_does_not_rewrite_fields_completion_never_changed() {
    let study = lane("Study", 0);
    let mut first = item("first", Some(&study), 2.0);
    first.state = ItemState::Queued;
    let mut harness = seeded(vec![study], vec![first.clone()]);
    harness.send_and_settle(cmd(&id_json("completeItem", first.id)));
    let before = stored(&harness, first.id);
    assert_eq!(before.state, ItemState::Done);
    harness.send_and_settle(undo_key());
    let after = stored(&harness, first.id);
    assert_eq!(after.state, ItemState::Queued);
    assert_eq!(after.snoozed_until, before.snoozed_until);
    assert_eq!(after.last_opened_at, before.last_opened_at);
    assert_eq!(after.started_at, before.started_at);
}

#[test]
fn undo_through_the_banner_command_matches_the_key() {
    let study = lane("Study", 0);
    let first = item("first", Some(&study), 2.0);
    let mut harness = seeded(vec![study], vec![first.clone()]);
    harness.send_and_settle(cmd(&id_json("completeItem", first.id)));
    harness.send_and_settle(cmd(&json!({"type": "undo"})));
    assert_eq!(stored(&harness, first.id).state, ItemState::Queued);
}

#[test]
fn undo_brings_back_a_snoozed_item() {
    let study = lane("Study", 0);
    let first = item("first", Some(&study), 2.0);
    let mut harness = seeded(vec![study], vec![first.clone()]);

    harness.send_and_settle(cmd(&id_json("snoozeItem", first.id)));
    assert!(stored(&harness, first.id).snoozed_until.is_some());
    assert_eq!(
        harness.state.controller().notice(),
        Some("Snoozed for a day")
    );
    assert!(harness.state.controller().bench().bench.entries.is_empty());

    harness.send_and_settle(undo_key());
    assert_eq!(stored(&harness, first.id).snoozed_until, None);
    assert_eq!(harness.state.controller().bench().bench.entries.len(), 1);
}

#[test]
fn undo_is_gone_once_another_write_happens() {
    let study = lane("Study", 0);
    let first = item("first", Some(&study), 3.0);
    let second = item("second", Some(&study), 2.0);
    let third = item("third", Some(&study), 1.0);
    let mut harness = seeded(vec![study], vec![first.clone(), second, third.clone()]);
    harness.send_and_settle(cmd(&id_json("completeItem", first.id)));
    // Another write: opening a different item.
    harness.send_and_settle(cmd(&json!({
        "type": "moveItem", "id": third.id.to_string(), "direction": "up"
    })));
    let labels = harness.send(undo_key());
    assert!(labels.is_empty(), "{labels:?}");
    assert_eq!(stored(&harness, first.id).state, ItemState::Done);
}

#[test]
fn undo_is_gone_once_its_notice_is_replaced() {
    let study = lane("Study", 0);
    let first = item("first", Some(&study), 2.0);
    let mut harness = seeded(vec![study], vec![first.clone()]);
    harness.send_and_settle(cmd(&id_json("completeItem", first.id)));
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "inbox"})));
    harness.key("t");
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "bench"})));
    let labels = harness.send(undo_key());
    assert!(labels.is_empty(), "{labels:?}");
    assert_eq!(stored(&harness, first.id).state, ItemState::Done);
}

#[test]
fn undo_does_not_fire_while_a_text_field_is_focused() {
    let study = lane("Study", 0);
    let first = item("first", Some(&study), 2.0);
    let mut harness = seeded(vec![study], vec![first.clone()]);
    harness.send_and_settle(cmd(&id_json("completeItem", first.id)));
    harness.send(cmd(&json!({"type": "openAdd"})));
    harness.send(cmd(
        &json!({"type": "beginEdit", "field": {"type": "add", "field": "title"}}),
    ));
    let labels = harness.send(undo_key());
    assert!(labels.is_empty(), "{labels:?}");
    assert_eq!(stored(&harness, first.id).state, ItemState::Done);
}

#[test]
fn undo_reports_when_the_item_changed_underneath() {
    let study = lane("Study", 0);
    let first = item("first", Some(&study), 2.0);
    let mut harness = seeded(vec![study], vec![first.clone()]);
    harness.send_and_settle(cmd(&id_json("completeItem", first.id)));
    // Another process brings the item back to the inbox.
    let store = Store::open_existing(&harness.home.join("lestuds.db")).unwrap();
    store.bring_back_to_inbox(first.id, fixed_now()).unwrap();
    harness.send_and_settle(undo_key());
    assert_eq!(stored(&harness, first.id).state, ItemState::Inbox);
    assert_eq!(
        harness.state.controller().notice(),
        Some("Couldn't undo: that item changed since.")
    );
}

// ---- F2: inbox `t` --------------------------------------------------------------

fn inbox_harness() -> (Harness, Vec<Item>) {
    let study = lane("Study", 0);
    let items = vec![item("one", None, 1.0), item("two", None, 1.0)];
    let mut harness = seeded(vec![study], items.clone());
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "inbox"})));
    (harness, items)
}

#[test]
fn t_with_no_batch_opens_the_picker_for_the_highlighted_row() {
    let (mut harness, _) = inbox_harness();
    let highlighted = harness.state.controller().selected_inbox_id().unwrap();
    harness.key("t");
    assert!(harness.state.controller().lane_picker_open());
    assert_eq!(harness.state.controller().notice(), None);

    // Picking a lane files only the highlighted row.
    harness.send_and_settle(cmd(&json!({"type": "triageBatch", "section": "Study"})));
    assert_eq!(stored(&harness, highlighted).state, ItemState::Queued);
    assert_eq!(harness.state.controller().inbox().len(), 1);
    assert_eq!(harness.state.controller().inbox_batch_count(), 0);
}

#[test]
fn t_then_enter_files_the_highlighted_row() {
    let (mut harness, _) = inbox_harness();
    let highlighted = harness.state.controller().selected_inbox_id().unwrap();
    harness.key("t");
    assert!(harness.state.controller().lane_picker_open());
    harness.key("enter");
    harness.settle();
    assert_eq!(stored(&harness, highlighted).state, ItemState::Queued);
    assert_eq!(harness.state.controller().inbox().len(), 1);
    assert_eq!(harness.state.controller().inbox_batch_count(), 0);
}

#[test]
fn closing_the_one_row_picker_leaves_the_batch_empty() {
    let (mut harness, _) = inbox_harness();
    harness.key("t");
    assert!(harness.state.controller().lane_picker_open());
    harness.send(cmd(&json!({"type": "closeLanePicker"})));
    assert!(!harness.state.controller().lane_picker_open());
    assert_eq!(harness.state.controller().inbox_batch_count(), 0);
}

#[test]
fn t_with_a_batch_still_files_the_batch() {
    let (mut harness, items) = inbox_harness();
    harness.send(cmd(&id_json("toggleBatch", items[0].id)));
    harness.send(cmd(&id_json("toggleBatch", items[1].id)));
    harness.key("t");
    harness.send_and_settle(cmd(&json!({"type": "triageBatch", "section": "Study"})));
    assert_eq!(harness.state.controller().inbox().len(), 0);
}

// ---- New lane from the picker --------------------------------------------------

fn lane_names(harness: &Harness) -> Vec<String> {
    harness
        .state
        .controller()
        .sections()
        .iter()
        .map(|section| section.name.clone())
        .collect()
}

#[test]
fn naming_a_new_lane_files_the_highlighted_row_into_it() {
    let (mut harness, _) = inbox_harness();
    let highlighted = harness.state.controller().selected_inbox_id().unwrap();
    harness.key("t");
    harness.key("n");
    assert_eq!(
        harness.state.view_state().focus,
        Some(FieldId::NewLane),
        "`n` moves focus to the new-lane field"
    );
    harness.send(cmd(
        &json!({"type": "setText", "field": {"type": "newLane"}, "text": "  Books "}),
    ));
    harness.send_and_settle(cmd(
        &json!({"type": "submit", "field": {"type": "newLane"}}),
    ));

    assert_eq!(lane_names(&harness), vec!["Study", "Books"]);
    let filed = stored(&harness, highlighted);
    assert_eq!(filed.state, ItemState::Queued);
    let books = harness.state.controller().sections()[1].id;
    assert_eq!(filed.section_id, Some(books));
    assert!(!harness.state.controller().lane_picker_open());
    assert_eq!(harness.state.controller().inbox().len(), 1);
}

#[test]
fn a_blank_new_lane_name_files_nothing() {
    let (mut harness, _) = inbox_harness();
    harness.key("t");
    harness.send(cmd(
        &json!({"type": "setText", "field": {"type": "newLane"}, "text": "   "}),
    ));
    harness.send_and_settle(cmd(
        &json!({"type": "submit", "field": {"type": "newLane"}}),
    ));
    assert_eq!(lane_names(&harness), vec!["Study"]);
    assert_eq!(harness.state.controller().inbox().len(), 2);
    assert!(harness.state.controller().lane_picker_open());
}

#[test]
fn the_picker_opens_with_no_lanes_so_the_first_one_can_be_named() {
    let items = vec![item("one", None, 1.0)];
    let mut harness = seeded(vec![], items.clone());
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "inbox"})));
    harness.key("t");
    assert!(harness.state.controller().lane_picker_open());
    let picker = harness
        .state
        .view_state()
        .inbox
        .and_then(|inbox| inbox.picker)
        .expect("picker");
    assert!(picker.empty);
    assert!(!picker.new_lane_placeholder.is_empty());

    harness.send(cmd(
        &json!({"type": "setText", "field": {"type": "newLane"}, "text": "Reading"}),
    ));
    harness.send_and_settle(cmd(
        &json!({"type": "submit", "field": {"type": "newLane"}}),
    ));
    assert_eq!(lane_names(&harness), vec!["Reading"]);
    assert_eq!(stored(&harness, items[0].id).state, ItemState::Queued);
}

#[test]
fn escape_closes_the_picker_and_forgets_the_typed_name() {
    let (mut harness, _) = inbox_harness();
    harness.key("t");
    harness.key("n");
    harness.send(cmd(
        &json!({"type": "setText", "field": {"type": "newLane"}, "text": "Books"}),
    ));
    harness.key("escape");
    assert!(!harness.state.controller().lane_picker_open());
    harness.key("t");
    assert_eq!(harness.state.controller().new_lane_input(), "");
    assert_eq!(lane_names(&harness), vec!["Study"]);
}

// ---- F13: inbox row recovery ----------------------------------------------------

#[test]
fn failed_rows_offer_retry_and_open_link_and_healthy_rows_do_not() {
    let study = lane("Study", 0);
    let mut failed = item("failed", None, 1.0);
    failed.extraction_status = ExtractionStatus::Failed;
    let mut fine = item("fine", None, 1.0);
    fine.extraction_status = ExtractionStatus::Ok;
    let mut harness = seeded_late(vec![study], &[failed.clone(), fine.clone()]);
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "inbox"})));

    let view = harness.state.view_state();
    let rows = view.inbox.expect("inbox").rows;
    let failed_row = rows
        .iter()
        .find(|row| row.id == failed.id.to_string())
        .unwrap();
    let actions = failed_row.actions.as_ref().expect("failed row actions");
    assert_eq!(actions.retry_label, "Retry");
    assert_eq!(actions.open_link_label.as_deref(), Some("Open link"));
    assert!(
        failed_row.failed,
        "a failed extraction is drawn as a problem"
    );
    assert_eq!(
        failed_row.status_line.as_deref(),
        Some("Couldn't fetch the page")
    );
    let fine_row = rows
        .iter()
        .find(|row| row.id == fine.id.to_string())
        .unwrap();
    assert!(fine_row.actions.is_none());
    assert!(!fine_row.failed);
    assert_eq!(fine_row.status_line, None, "a ready page needs no status");
}

#[test]
fn retry_queues_an_extraction_pass_and_open_link_opens_the_url() {
    let study = lane("Study", 0);
    let mut failed = item("failed", None, 1.0);
    failed.extraction_status = ExtractionStatus::Failed;
    let mut harness = seeded_late(vec![study], &[failed.clone()]);
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "inbox"})));

    let labels = harness.send(cmd(&id_json("retryExtraction", failed.id)));
    assert_eq!(labels, vec![JobLabel::Extract]);
    harness.pending.clear();

    harness.send(cmd(&id_json("openInboxLink", failed.id)));
    assert!(
        harness.effects.iter().any(|effect| matches!(
            effect,
            Effect::OpenUrl { url } if url == "https://example.test/failed"
        )),
        "{:?}",
        harness.effects.len()
    );
    assert_eq!(harness.state.controller().view(), View::Inbox);
}

#[test]
fn retry_ignores_an_item_that_is_not_in_the_inbox() {
    let study = lane("Study", 0);
    let queued = item("queued", Some(&study), 1.0);
    let mut harness = seeded(vec![study], vec![queued.clone()]);
    let labels = harness.send(cmd(&id_json("retryExtraction", queued.id)));
    assert!(labels.is_empty(), "{labels:?}");
    let labels = harness.send(cmd(&id_json("openInboxLink", queued.id)));
    assert!(labels.is_empty());
}

#[test]
fn opening_the_shortcut_sheet_closes_the_palette() {
    let (mut harness, _) = inbox_harness();
    harness.send(cmd(&json!({"type": "toggleSearch"})));
    assert!(harness.state.view_state().palette.is_some());
    harness.send(cmd(&json!({"type": "toggleShortcuts"})));
    assert!(harness.state.view_state().palette.is_none());
    assert!(harness.state.view_state().shortcuts.is_some());
}

// ---- N6: undo for filing ---------------------------------------------------------

#[test]
fn filing_one_item_offers_undo_back_to_the_inbox() {
    let read = lane("Read", 0);
    let first = item("first", None, 1.0);
    let mut harness = seeded(vec![read], vec![first.clone()]);

    harness.send_and_settle(cmd(&json!({
        "type": "triageItem", "id": first.id.to_string(), "section": "Read"
    })));
    assert_eq!(stored(&harness, first.id).state, ItemState::Queued);
    let banners = harness.state.view_state().banners;
    assert_eq!(banners[0].text, "Filed to Read");
    assert_eq!(banners[0].action_label.as_deref(), Some("Undo ⌘Z"));

    harness.send_and_settle(undo_key());
    let back = stored(&harness, first.id);
    assert_eq!(back.state, ItemState::Inbox);
    assert_eq!(back.section_id, None);
    assert_eq!(harness.state.controller().inbox().len(), 1);
    assert_eq!(
        harness.state.controller().notice(),
        Some("Back in your Inbox")
    );

    // Undo is single-shot.
    let labels = harness.send(undo_key());
    assert!(labels.is_empty(), "{labels:?}");
}

#[test]
fn filing_a_batch_offers_one_undo_for_all_of_it() {
    let read = lane("Read", 0);
    let first = item("first", None, 1.0);
    let second = item("second", None, 2.0);
    let mut harness = seeded(vec![read], vec![first.clone(), second.clone()]);
    harness.send(cmd(&id_json("toggleBatch", first.id)));
    harness.send(cmd(&id_json("toggleBatch", second.id)));
    harness.send_and_settle(cmd(&json!({"type": "triageBatch", "section": "Read"})));
    assert_eq!(harness.state.controller().notice(), Some("Filed 2 to Read"));

    harness.send_and_settle(undo_key());
    for id in [first.id, second.id] {
        assert_eq!(stored(&harness, id).state, ItemState::Inbox);
    }
    assert_eq!(harness.state.controller().inbox().len(), 2);
}

#[test]
fn undo_of_filing_refuses_when_the_item_moved_on() {
    let read = lane("Read", 0);
    let first = item("first", None, 1.0);
    let mut harness = seeded(vec![read], vec![first.clone()]);
    harness.send_and_settle(cmd(&json!({
        "type": "triageItem", "id": first.id.to_string(), "section": "Read"
    })));
    // Another handle finishes it before the undo lands.
    Store::open_existing(&harness.home.join("lestuds.db"))
        .unwrap()
        .complete_item(first.id, fixed_now())
        .unwrap();
    harness.send_and_settle(undo_key());
    assert_eq!(stored(&harness, first.id).state, ItemState::Done);
    assert_eq!(
        harness.state.controller().notice(),
        Some("Couldn't undo: that item changed since.")
    );
}

#[test]
fn a_partial_batch_undo_reports_how_many_came_back() {
    let read = lane("Read", 0);
    let first = item("first", None, 1.0);
    let second = item("second", None, 2.0);
    let mut harness = seeded(vec![read], vec![first.clone(), second.clone()]);
    harness.send(cmd(&id_json("toggleBatch", first.id)));
    harness.send(cmd(&id_json("toggleBatch", second.id)));
    harness.send_and_settle(cmd(&json!({"type": "triageBatch", "section": "Read"})));
    Store::open_existing(&harness.home.join("lestuds.db"))
        .unwrap()
        .complete_item(second.id, fixed_now())
        .unwrap();

    harness.send_and_settle(undo_key());
    assert_eq!(stored(&harness, first.id).state, ItemState::Inbox);
    assert_eq!(stored(&harness, second.id).state, ItemState::Done);
    assert_eq!(
        harness.state.controller().notice(),
        Some("1 of 2 back in your Inbox")
    );
}

#[test]
fn an_undo_banner_expires_even_when_the_lane_name_says_failed() {
    let failed = lane("Things that failed", 0);
    let first = item("first", None, 1.0);
    let mut harness = seeded(vec![failed], vec![first.clone()]);
    harness.send_and_settle(cmd(&json!({
        "type": "triageItem", "id": first.id.to_string(), "section": "Things that failed"
    })));
    assert_eq!(
        harness.state.controller().notice(),
        Some("Filed to Things that failed")
    );
    let revision = *expire_ticks(&harness).last().expect("a timer is armed");
    harness.fire(Tick::NoticeExpire { revision });
    assert_eq!(harness.state.controller().notice(), None);
}

#[test]
fn retry_extracts_through_the_hosted_worker_and_the_ui_sees_completion() {
    let (url, server, handle) = support::start_article_server();
    let mut failed = item("retry-real", None, 1.0);
    failed.url = Some(format!("{url}/retry"));
    failed.extraction_status = ExtractionStatus::Failed;
    let mut harness = seeded_late(vec![lane("Study", 0)], &[failed.clone()]);
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "inbox"})));

    let labels = harness.send(cmd(&id_json("retryExtraction", failed.id)));
    assert_eq!(labels, vec![JobLabel::Extract]);
    harness.settle();

    assert_eq!(
        stored(&harness, failed.id).extraction_status,
        ExtractionStatus::Ok,
        "the hosted worker ran the retried job"
    );
    assert_eq!(
        harness
            .state
            .controller()
            .inbox_extraction(failed.id)
            .map(|view| view.status),
        Some(ExtractionStatus::Ok),
        "the Extract job result reached the controller"
    );
    assert!(!harness.state.controller().extraction_running());
    support::stop_server(&server, handle);
}

#[test]
fn a_failing_retry_reports_the_failure_to_the_ui() {
    let mut failed = item("retry-dead", None, 1.0);
    failed.url = Some("http://127.0.0.1:1/dead".to_owned());
    failed.extraction_status = ExtractionStatus::Failed;
    let mut harness = seeded_late(vec![lane("Study", 0)], &[failed.clone()]);
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "inbox"})));

    harness.send(cmd(&id_json("retryExtraction", failed.id)));
    harness.settle();

    assert!(!harness.state.controller().extraction_running());
    assert_ne!(
        stored(&harness, failed.id).extraction_status,
        ExtractionStatus::Ok
    );
}
