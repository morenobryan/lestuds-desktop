//! Delete with a two-step confirmation and ⌘Z undo, through the app reducer.

#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use lestuds_core::{Item, ItemId, ItemState, Medium, NewItem, Section, SectionId, SectionKind};
use lestuds_desktop::app::command::Modifiers;
use lestuds_desktop::app::{Command, Event, JobLabel, KeyInput};
use lestuds_desktop::View;
use lestuds_store::{Content, Store};
use serde_json::{json, Value};
use support::{fixed_now, harness_with, Harness};

const CONFIRM_LINE: &str = "Press ⌫ again to delete for good. ⌘Z undoes it for a few seconds.";

fn cmd(value: &Value) -> Command {
    serde_json::from_value(value.clone()).expect("command parses")
}

fn lane() -> Section {
    Section {
        id: SectionId::new(),
        name: "Study".to_owned(),
        kind: SectionKind::Evergreen,
        position: 0,
        is_focus: false,
        colour: None,
    }
}

fn item(title: &str, medium: Medium, lane: Option<&Section>) -> Item {
    Item::new(
        ItemId::new(),
        NewItem {
            url: Some(format!("https://example.test/{title}")),
            title: title.to_owned(),
            medium,
            section_id: lane.map(|l| l.id),
            est_minutes: Some(5),
        },
        fixed_now(),
    )
    .unwrap()
}

struct Seed {
    article: Item,
    book: Item,
    first: Item,
    second: Item,
}

fn harness() -> (Harness, Seed) {
    let mut seeded = None;
    let mut h = harness_with(|home| {
        let mut store = Store::open(&home.join("lestuds.db")).unwrap();
        store.migrate().unwrap();
        let study = lane();
        store.insert_section(&study).unwrap();
        let seed = Seed {
            article: item("zebrafish", Medium::Article, Some(&study)),
            book: item("handbook", Medium::Book, Some(&study)),
            first: item("alpha", Medium::Article, None),
            second: item("beta", Medium::Article, None),
        };
        for it in [&seed.article, &seed.book, &seed.first, &seed.second] {
            store.insert_item(it).unwrap();
        }
        store
            .put_content(
                seed.first.id,
                &Content {
                    html: "<p>quokka</p>".to_owned(),
                    text: "quokka".to_owned(),
                    word_count: 1,
                },
            )
            .unwrap();
        seeded = Some(seed);
    });
    h.settle();
    h.send_and_settle(Command::Refresh);
    (h, seeded.unwrap())
}

/// A press comes a human's moment after the previous one: the confirmation
/// ignores a second press that follows the first within the double-click window.
const HUMAN_PAUSE: time::Duration = time::Duration::milliseconds(500);

fn press(h: &mut Harness, key: &str, command: bool) {
    h.advance(HUMAN_PAUSE);
    h.send_and_settle(Command::Key(KeyInput {
        key: key.to_owned(),
        modifiers: Modifiers {
            command,
            ..Modifiers::default()
        },
        repeat: false,
    }));
}

fn store(h: &Harness) -> Store {
    Store::open_existing(&h.home.join("lestuds.db")).unwrap()
}

fn go_inbox(h: &mut Harness) {
    h.send_and_settle(cmd(&json!({"type": "navigate", "view": "inbox"})));
}

fn select_first(h: &mut Harness, seed: &Seed) {
    go_inbox(h);
    h.send_and_settle(cmd(
        &json!({"type": "selectInbox", "id": seed.first.id.to_string()}),
    ));
}

fn inbox_delete(h: &mut Harness) -> lestuds_desktop::app::view::DeleteControl {
    let state = h.state.view_state();
    state
        .inbox
        .unwrap()
        .rows
        .into_iter()
        .find_map(|row| row.delete)
        .expect("the cursor row has a delete control")
}

#[test]
fn inbox_first_press_arms_and_second_deletes() {
    let (mut h, seed) = harness();
    go_inbox(&mut h);
    let doomed = h.state.controller().selected_inbox_id().unwrap();
    let survivor = [seed.first.id, seed.second.id]
        .into_iter()
        .find(|id| *id != doomed)
        .unwrap();
    assert_eq!(inbox_delete(&mut h).label, "Delete…");

    h.send(Command::Key(KeyInput {
        key: "backspace".to_owned(),
        modifiers: Modifiers::default(),
        repeat: false,
    }));
    assert!(h.pending.is_empty(), "arming queues no write");
    let armed = inbox_delete(&mut h);
    assert!(armed.armed);
    assert_eq!(armed.label, "Confirm delete");
    assert_eq!(armed.confirm_line.as_deref(), Some(CONFIRM_LINE));
    assert!(store(&h).get_item(doomed).unwrap().is_some());

    h.advance(HUMAN_PAUSE);
    h.send(Command::Key(KeyInput {
        key: "backspace".to_owned(),
        modifiers: Modifiers::default(),
        repeat: false,
    }));
    assert_eq!(h.labels(), vec![JobLabel::Delete]);
    h.settle();
    assert!(store(&h).get_item(doomed).unwrap().is_none());
    assert_eq!(h.state.controller().inbox().len(), 1);
    // The cursor moved to the row that took its place.
    assert_eq!(h.state.controller().selected_inbox_id(), Some(survivor));
    let banners = h.state.view_state().banners;
    assert_eq!(banners[0].text, "Deleted");
    assert_eq!(banners[0].action_label.as_deref(), Some("Undo ⌘Z"));
    assert!(!inbox_delete(&mut h).armed);
}

#[test]
fn undo_restores_the_item_content_and_search() {
    let (mut h, seed) = harness();
    select_first(&mut h, &seed);
    let before = store(&h).get_item(seed.first.id).unwrap().unwrap();
    press(&mut h, "backspace", false);
    press(&mut h, "backspace", false);
    assert!(store(&h).get_item(seed.first.id).unwrap().is_none());
    assert_eq!(store(&h).search("quokka", 5).unwrap().len(), 0);

    press(&mut h, "z", true);
    assert_eq!(store(&h).get_item(seed.first.id).unwrap().unwrap(), before);
    assert_eq!(
        store(&h).get_content(seed.first.id).unwrap().unwrap().text,
        "quokka"
    );
    assert_eq!(store(&h).search("quokka", 5).unwrap().len(), 1);
    assert_eq!(h.state.controller().inbox().len(), 2);
    assert_eq!(h.state.controller().notice(), Some("Restored"));
    // Single shot.
    let labels = h.send(Command::Undo);
    assert!(labels.is_empty());
}

#[test]
fn undo_fails_cleanly_when_the_url_was_captured_again() {
    let (mut h, seed) = harness();
    select_first(&mut h, &seed);
    press(&mut h, "backspace", false);
    press(&mut h, "backspace", false);
    let again = item("alpha", Medium::Article, None);
    store(&h).insert_item(&again).unwrap();
    press(&mut h, "z", true);
    assert!(store(&h).get_item(seed.first.id).unwrap().is_none());
    assert!(store(&h).get_item(again.id).unwrap().is_some());
    assert_eq!(
        h.state.controller().notice(),
        Some("Couldn't undo: that item changed since.")
    );
}

#[test]
fn moving_away_or_other_keys_disarm() {
    let (mut h, seed) = harness();
    go_inbox(&mut h);
    for disarming in ["j", "escape", "x", "k"] {
        go_inbox(&mut h);
        press(&mut h, "backspace", false);
        assert!(inbox_delete(&mut h).armed, "{disarming}");
        press(&mut h, disarming, false);
        if h.state.controller().view() == View::Inbox {
            assert!(!inbox_delete(&mut h).armed, "{disarming}");
        }
        // Even back on the same row, a single press only arms again.
        go_inbox(&mut h);
        press(&mut h, "backspace", false);
        assert!(store(&h).get_item(seed.first.id).unwrap().is_some());
        press(&mut h, "escape", false);
    }
    assert!(store(&h).get_item(seed.first.id).unwrap().is_some());
    assert!(store(&h).get_item(seed.second.id).unwrap().is_some());
}

#[test]
fn the_row_button_arms_then_confirms_and_selects_its_row() {
    let (mut h, seed) = harness();
    go_inbox(&mut h);
    let command = cmd(&json!({"type": "deleteItem", "id": seed.second.id.to_string()}));
    h.send(command.clone());
    assert_eq!(
        h.state.controller().selected_inbox_id(),
        Some(seed.second.id)
    );
    assert!(inbox_delete(&mut h).armed);
    h.advance(HUMAN_PAUSE);
    h.send_and_settle(command);
    assert!(store(&h).get_item(seed.second.id).unwrap().is_none());
    assert!(store(&h).get_item(seed.first.id).unwrap().is_some());
}

#[test]
fn another_write_retires_the_delete_undo() {
    let (mut h, seed) = harness();
    select_first(&mut h, &seed);
    press(&mut h, "backspace", false);
    press(&mut h, "backspace", false);
    h.send_and_settle(Command::Refresh);
    let other = h.state.controller().selected_inbox_id().unwrap();
    h.send_and_settle(cmd(&json!({"type": "triageItem",
        "id": other.to_string(), "section": "Study"})));
    // What ⌘Z offers now is the filing, never the older delete.
    h.send_and_settle(Command::Undo);
    assert!(store(&h).get_item(seed.first.id).unwrap().is_none());
    assert_eq!(
        store(&h).get_item(other).unwrap().unwrap().state,
        ItemState::Inbox
    );
}

#[test]
fn deleting_in_the_reader_returns_to_the_bench() {
    let (mut h, seed) = harness();
    h.send_and_settle(cmd(
        &json!({"type": "openItem", "id": seed.article.id.to_string()}),
    ));
    assert_eq!(h.state.controller().view(), View::Reader);
    let state = h.state.view_state();
    assert_eq!(state.reader.unwrap().delete.label, "Delete…");
    press(&mut h, "backspace", false);
    assert_eq!(
        h.state.view_state().reader.unwrap().delete.label,
        "Confirm delete"
    );
    press(&mut h, "backspace", false);
    assert_eq!(h.state.controller().view(), View::Bench);
    assert!(store(&h).get_item(seed.article.id).unwrap().is_none());
    assert_eq!(h.state.controller().notice(), Some("Deleted"));
    press(&mut h, "z", true);
    let back = store(&h).get_item(seed.article.id).unwrap().unwrap();
    assert_eq!(back.state, ItemState::Reading);
}

#[test]
fn deleting_on_the_detail_screen_returns_to_the_bench() {
    let (mut h, seed) = harness();
    h.send(Command::ToggleSearch);
    h.send(cmd(
        &json!({"type": "setText", "field": {"type": "search"}, "text": "handbook"}),
    ));
    let tick = h.timers.last().unwrap().tick;
    h.fire(tick);
    h.send_and_settle(Command::SearchOpen);
    assert_eq!(h.state.controller().view(), View::Detail);
    h.send(cmd(
        &json!({"type": "deleteItem", "id": seed.book.id.to_string()}),
    ));
    assert!(h.state.view_state().detail.unwrap().delete.armed);
    h.advance(HUMAN_PAUSE);
    h.send_and_settle(cmd(
        &json!({"type": "deleteItem", "id": seed.book.id.to_string()}),
    ));
    assert_eq!(h.state.controller().view(), View::Bench);
    assert!(store(&h).get_item(seed.book.id).unwrap().is_none());
}

#[test]
fn command_backspace_deletes_the_palette_result_and_plain_backspace_edits_the_query() {
    let (mut h, seed) = harness();
    h.send(Command::ToggleSearch);
    h.send(cmd(
        &json!({"type": "setText", "field": {"type": "search"}, "text": "zebrafish"}),
    ));
    let tick = h.timers.last().unwrap().tick;
    h.fire(tick);
    assert_eq!(h.state.controller().search_palette().rows.len(), 1);
    // Plain backspace edits the query and never arms.
    press(&mut h, "backspace", false);
    assert!(
        h.state.view_state().palette.unwrap().delete.is_none()
            || !h.state.view_state().palette.unwrap().delete.unwrap().armed
    );
    press(&mut h, "h", false);
    h.settle();
    let tick = h.timers.last().unwrap().tick;
    h.fire(tick);
    assert_eq!(h.state.controller().search_palette().rows.len(), 1);

    press(&mut h, "backspace", true);
    let palette = h.state.view_state().palette.unwrap();
    let delete = palette.delete.unwrap();
    assert!(delete.armed);
    assert!(delete.confirm_line.unwrap().starts_with("Press ⌘⌫ again"));
    assert!(store(&h).get_item(seed.article.id).unwrap().is_some());
    press(&mut h, "backspace", true);
    assert!(store(&h).get_item(seed.article.id).unwrap().is_none());
    assert!(h.state.controller().search_palette().rows.is_empty());
    assert_eq!(h.state.controller().notice(), Some("Deleted"));
    // The focused search field keeps ⌘Z for its own text, so the banner's button undoes.
    h.send_and_settle(Command::Undo);
    assert!(store(&h).get_item(seed.article.id).unwrap().is_some());
}

#[test]
fn deleting_an_item_that_is_already_gone_reports_instead_of_offering_undo() {
    let (mut h, seed) = harness();
    select_first(&mut h, &seed);
    press(&mut h, "backspace", false);
    store(&h).delete_item(seed.first.id).unwrap();
    press(&mut h, "backspace", false);
    assert!(h.state.controller().error().is_some());
    assert_ne!(h.state.controller().notice(), Some("Deleted"));
}

// ---- review fixes ----

fn key_with(h: &mut Harness, key: &str, modifiers: Modifiers, repeat: bool) {
    h.send_and_settle(Command::Key(KeyInput {
        key: key.to_owned(),
        modifiers,
        repeat,
    }));
}

fn search_for(h: &mut Harness, text: &str) {
    h.send(Command::ToggleSearch);
    h.send(cmd(
        &json!({"type": "setText", "field": {"type": "search"}, "text": text}),
    ));
    let tick = h.timers.last().unwrap().tick;
    h.fire(tick);
}

fn open_article(h: &mut Harness, seed: &Seed) {
    h.send_and_settle(cmd(
        &json!({"type": "openItem", "id": seed.article.id.to_string()}),
    ));
    assert_eq!(h.state.controller().view(), View::Reader);
}

fn stored_progress(h: &Harness, id: ItemId) -> f64 {
    store(h).get_item(id).unwrap().unwrap().progress
}

#[test]
fn palette_delete_of_another_item_keeps_the_open_reader_and_its_progress() {
    let (mut h, seed) = harness();
    open_article(&mut h, &seed);
    h.send(Command::ReaderScrolled { fraction: 0.4 });
    search_for(&mut h, "alpha");
    press(&mut h, "backspace", true);
    press(&mut h, "backspace", true);
    assert!(store(&h).get_item(seed.first.id).unwrap().is_none());

    assert_eq!(h.state.controller().view(), View::Reader);
    assert_eq!(h.state.controller().reader_id(), Some(seed.article.id));
    assert_eq!(h.state.controller().reader_progress(), Some(0.4));
    // Leaving the reader the normal way still writes the progress.
    press(&mut h, "escape", false);
    assert_eq!(h.state.controller().view(), View::Reader);
    press(&mut h, "escape", false);
    assert_eq!(h.state.controller().view(), View::Bench);
    assert!((stored_progress(&h, seed.article.id) - 0.4).abs() < f64::EPSILON);
}

#[test]
fn palette_delete_of_another_item_keeps_the_open_detail_screen() {
    let (mut h, seed) = harness();
    search_for(&mut h, "handbook");
    h.send_and_settle(Command::SearchOpen);
    assert_eq!(h.state.controller().view(), View::Detail);
    search_for(&mut h, "alpha");
    press(&mut h, "backspace", true);
    press(&mut h, "backspace", true);
    assert!(store(&h).get_item(seed.first.id).unwrap().is_none());
    assert_eq!(h.state.controller().view(), View::Detail);
    assert_eq!(h.state.controller().detail_item(), Some(seed.book.id));
    press(&mut h, "escape", false);
    assert_eq!(h.state.controller().view(), View::Detail);
    assert_eq!(h.state.controller().detail_item(), Some(seed.book.id));
}

#[test]
fn palette_delete_of_the_open_item_returns_to_the_bench() {
    let (mut h, seed) = harness();
    open_article(&mut h, &seed);
    search_for(&mut h, "zebrafish");
    press(&mut h, "backspace", true);
    press(&mut h, "backspace", true);
    assert!(store(&h).get_item(seed.article.id).unwrap().is_none());
    assert_eq!(h.state.controller().view(), View::Bench);
    assert_eq!(h.state.controller().reader_id(), None);
    press(&mut h, "escape", false);
    assert_eq!(h.state.controller().view(), View::Bench);

    // The same for a detail screen.
    search_for(&mut h, "handbook");
    h.send_and_settle(Command::SearchOpen);
    assert_eq!(h.state.controller().view(), View::Detail);
    search_for(&mut h, "handbook");
    press(&mut h, "backspace", true);
    press(&mut h, "backspace", true);
    assert!(store(&h).get_item(seed.book.id).unwrap().is_none());
    assert_eq!(h.state.controller().view(), View::Bench);
    assert_eq!(h.state.controller().detail_item(), None);
}

#[test]
fn an_inbox_delete_that_finishes_after_a_reader_opened_leaves_the_reader_alone() {
    let (mut h, seed) = harness();
    select_first(&mut h, &seed);
    let doomed = h.state.controller().selected_inbox_id().unwrap();
    press(&mut h, "backspace", false);
    h.advance(HUMAN_PAUSE);
    h.send(Command::Key(KeyInput {
        key: "backspace".to_owned(),
        modifiers: Modifiers::default(),
        repeat: false,
    }));
    assert_eq!(h.labels(), vec![JobLabel::Delete]);
    // The user opens a reader before the delete's job reports back.
    let delete_job = h.pending.pop_front().unwrap();
    h.send_and_settle(cmd(
        &json!({"type": "openItem", "id": seed.article.id.to_string()}),
    ));
    assert_eq!(h.state.controller().view(), View::Reader);
    let done = delete_job.run();
    let output = h.state.handle(Event::Done(done), h.now);
    h.pending.extend(output.jobs);
    h.settle();
    assert!(store(&h).get_item(doomed).unwrap().is_none());
    assert_eq!(h.state.controller().view(), View::Reader);
    assert_eq!(h.state.controller().reader_id(), Some(seed.article.id));
}

#[test]
fn control_backspace_in_the_palette_is_not_a_delete_key() {
    let (mut h, seed) = harness();
    search_for(&mut h, "zebrafish");
    let control = Modifiers {
        control: true,
        ..Modifiers::default()
    };
    h.advance(HUMAN_PAUSE);
    key_with(&mut h, "backspace", control, false);
    let armed = h
        .state
        .view_state()
        .palette
        .and_then(|palette| palette.delete)
        .is_some_and(|delete| delete.armed);
    assert!(!armed, "only ⌘⌫ arms in the palette");
    key_with(&mut h, "backspace", control, false);
    assert!(store(&h).get_item(seed.article.id).unwrap().is_some());
}

#[test]
fn a_confirm_inside_the_double_click_window_is_ignored() {
    let (mut h, seed) = harness();
    go_inbox(&mut h);
    let doomed = h.state.controller().selected_inbox_id().unwrap();
    let command = cmd(&json!({"type": "deleteItem", "id": doomed.to_string()}));
    h.send(command.clone());
    assert!(inbox_delete(&mut h).armed);
    // A second click a moment later is half of a double-click.
    h.advance(time::Duration::milliseconds(120));
    assert!(h.send(command.clone()).is_empty());
    assert!(inbox_delete(&mut h).armed, "still armed");
    assert!(store(&h).get_item(doomed).unwrap().is_some());
    // The same for the key.
    h.advance(time::Duration::milliseconds(50));
    h.send_and_settle(Command::Key(KeyInput {
        key: "backspace".to_owned(),
        modifiers: Modifiers::default(),
        repeat: false,
    }));
    assert!(store(&h).get_item(doomed).unwrap().is_some());
    // A deliberate second press deletes.
    h.advance(HUMAN_PAUSE);
    h.send_and_settle(command);
    assert!(store(&h).get_item(doomed).unwrap().is_none());
    let survivor = [seed.first.id, seed.second.id]
        .into_iter()
        .find(|id| *id != doomed)
        .unwrap();
    assert!(store(&h).get_item(survivor).unwrap().is_some());
}

#[test]
fn a_clock_step_backwards_does_not_swallow_the_confirm() {
    let (mut h, _seed) = harness();
    go_inbox(&mut h);
    let doomed = h.state.controller().selected_inbox_id().unwrap();
    let command = cmd(&json!({"type": "deleteItem", "id": doomed.to_string()}));
    h.send(command.clone());
    assert!(inbox_delete(&mut h).armed);
    // The wall clock jumps back (NTP step, manual change): the press right after
    // the jump re-arms rather than deleting.
    h.advance(time::Duration::minutes(-10));
    h.send(command.clone());
    assert!(store(&h).get_item(doomed).unwrap().is_some());
    assert!(inbox_delete(&mut h).armed, "still armed");
    // A deliberate press after the re-arm deletes.
    h.advance(HUMAN_PAUSE);
    h.send_and_settle(command);
    assert!(store(&h).get_item(doomed).unwrap().is_none());
}

#[test]
fn key_repeat_never_confirms() {
    let (mut h, seed) = harness();
    go_inbox(&mut h);
    let doomed = h.state.controller().selected_inbox_id().unwrap();
    press(&mut h, "backspace", false);
    assert!(inbox_delete(&mut h).armed);
    h.advance(HUMAN_PAUSE);
    key_with(&mut h, "backspace", Modifiers::default(), true);
    assert!(store(&h).get_item(doomed).unwrap().is_some(), "⌫ repeat");
    assert!(inbox_delete(&mut h).armed);

    search_for(&mut h, "zebrafish");
    press(&mut h, "backspace", true);
    h.advance(HUMAN_PAUSE);
    key_with(
        &mut h,
        "backspace",
        Modifiers {
            command: true,
            ..Modifiers::default()
        },
        true,
    );
    assert!(
        store(&h).get_item(seed.article.id).unwrap().is_some(),
        "⌘⌫ repeat"
    );
}

#[test]
fn a_refresh_that_reorders_rows_between_arm_and_confirm_rearms_on_the_new_row() {
    let (mut h, _seed) = harness();
    go_inbox(&mut h);
    let armed_on = h.state.controller().selected_inbox_id().unwrap();
    let other = h
        .state
        .controller()
        .inbox()
        .iter()
        .map(|item| item.id)
        .find(|id| *id != armed_on)
        .unwrap();
    press(&mut h, "backspace", false);
    assert!(inbox_delete(&mut h).armed);
    // Behind the app's back the armed row goes away and a refresh moves the cursor.
    store(&h).delete_item(armed_on).unwrap();
    h.send_and_settle(Command::Refresh);
    assert_eq!(h.state.controller().selected_inbox_id(), Some(other));
    assert!(!inbox_delete(&mut h).armed, "the arm followed the row away");
    // The confirming press now only arms the row that is in front of the user.
    press(&mut h, "backspace", false);
    assert!(store(&h).get_item(other).unwrap().is_some());
    assert!(inbox_delete(&mut h).armed);
}
