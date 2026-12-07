//! Lane settings through the command path: add, rename, colour, reorder, remove.

#![allow(
    clippy::assert_is_empty,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use std::path::Path;

use lestuds_core::{Item, ItemId, Medium, NewItem, Section, SectionId, SectionKind, UuidGen};
use lestuds_desktop::app::{Command, JobLabel};
use lestuds_store::{paths, Store};
use serde_json::{json, Value};
use support::{fixed_now, harness_with, Harness};

fn cmd(value: &Value) -> Command {
    serde_json::from_value(value.clone()).expect("command parses")
}

fn store(home: &Path) -> Store {
    let mut store = Store::open(&paths::database_path(home)).expect("store");
    store.migrate().expect("migrate");
    store
}

fn add_lane(store: &Store, name: &str) -> Section {
    store
        .insert_section_with_kind(name, SectionKind::Evergreen, &UuidGen)
        .expect("lane")
}

fn queue(store: &Store, lane: SectionId, title: &str) -> ItemId {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(format!("https://example.test/{title}")),
            title: title.to_owned(),
            medium: Medium::Article,
            section_id: Some(lane),
            est_minutes: Some(5),
        },
        fixed_now(),
    )
    .expect("item");
    store.insert_item(&item).expect("insert");
    item.id
}

fn frame(harness: &mut Harness) -> Value {
    serde_json::to_value(harness.state.view_state()).expect("view state")
}

fn lanes(harness: &mut Harness) -> Value {
    frame(harness)["settings"]["lanes"].clone()
}

fn names(harness: &mut Harness) -> Vec<String> {
    lanes(harness)["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap().to_owned())
        .collect()
}

fn id(lane: &Section) -> Value {
    serde_json::to_value(lane.id).unwrap()
}

/// A settings screen over lanes `Rust` and `Swift`, with a queued item in Rust.
fn two_lanes() -> (Harness, Section, Section) {
    let seed = std::sync::Mutex::new(None);
    let mut harness = harness_with(|home| {
        let store = store(home);
        let rust = add_lane(&store, "Rust");
        let swift = add_lane(&store, "Swift");
        queue(&store, rust.id, "one");
        queue(&store, rust.id, "two");
        *seed.lock().unwrap() = Some((rust, swift));
    });
    let (rust, swift) = seed.into_inner().unwrap().unwrap();
    harness.settle();
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "settings"})));
    (harness, rust, swift)
}

fn banner(harness: &mut Harness) -> (Option<String>, Option<String>) {
    let settings = frame(harness)["settings"].clone();
    (
        settings["error"].as_str().map(str::to_owned),
        settings["notice"].as_str().map(str::to_owned),
    )
}

#[test]
fn the_lanes_card_lists_each_lane_with_its_count_colour_and_move_limits() {
    let (mut harness, rust, _swift) = two_lanes();
    let card = lanes(&mut harness);
    let rows = card["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["id"], id(&rust));
    assert_eq!(rows[0]["countLabel"], "2 items");
    assert_eq!(rows[1]["countLabel"], "0 items");
    assert_eq!(rows[0]["colour"], 0);
    assert_eq!(rows[0]["colourName"], "Teal");
    assert_eq!(rows[1]["colour"], 1);
    assert!(rows[0]["chosenColour"].is_null());
    assert_eq!(rows[0]["canMoveUp"], false);
    assert_eq!(rows[0]["canMoveDown"], true);
    assert_eq!(rows[1]["canMoveUp"], true);
    assert_eq!(rows[1]["canMoveDown"], false);
    assert_eq!(rows[0]["removeLabel"], "Remove…");
    assert_eq!(card["colours"].as_array().unwrap().len(), 8);
    assert_eq!(card["colours"][7]["name"], "Indigo");
}

#[test]
fn creating_a_lane_appends_it_and_confirms() {
    let (mut harness, _rust, _swift) = two_lanes();
    let field = json!({"type": "newLaneSetting"});
    harness.send(cmd(&json!({"type": "beginEdit", "field": field})));
    assert_eq!(frame(&mut harness)["focus"], field);
    harness.send(cmd(
        &json!({"type": "setText", "field": field, "text": "  Go  "}),
    ));
    assert_eq!(
        harness.send(cmd(&json!({"type": "submit", "field": field}))),
        vec![JobLabel::Lane]
    );
    harness.settle();
    assert_eq!(names(&mut harness), ["Rust", "Swift", "Go"]);
    let card = lanes(&mut harness);
    assert_eq!(card["newLane"]["text"], "");
    assert_eq!(
        banner(&mut harness).1.as_deref(),
        Some("Added the lane Go.")
    );
}

#[test]
fn blank_and_duplicate_lane_names_never_reach_the_store() {
    let (mut harness, _rust, _swift) = two_lanes();
    assert!(harness
        .send(cmd(&json!({"type": "createLane", "name": "   "})))
        .is_empty());
    assert!(harness
        .send(cmd(&json!({"type": "createLane", "name": "rust"})))
        .is_empty());
    assert_eq!(
        banner(&mut harness).0.as_deref(),
        Some("A lane called rust already exists.")
    );
    assert_eq!(names(&mut harness), ["Rust", "Swift"]);
}

#[test]
fn renaming_edits_inline_validates_and_allows_a_case_only_change() {
    let (mut harness, rust, _swift) = two_lanes();
    let field = json!({"type": "laneName", "section": id(&rust)});
    harness.send(cmd(&json!({"type": "beginEdit", "field": field})));
    assert_eq!(frame(&mut harness)["focus"], field);
    assert_eq!(lanes(&mut harness)["rows"][0]["editing"]["text"], "Rust");

    // A name another lane has is refused and the edit stays open.
    harness.send(cmd(
        &json!({"type": "setText", "field": field, "text": "SWIFT"}),
    ));
    assert!(harness
        .send(cmd(&json!({"type": "submit", "field": field})))
        .is_empty());
    assert_eq!(
        banner(&mut harness).0.as_deref(),
        Some("A lane called SWIFT already exists.")
    );
    assert!(!lanes(&mut harness)["rows"][0]["editing"].is_null());

    // Only the case changes: allowed.
    harness.send(cmd(
        &json!({"type": "setText", "field": field, "text": "rust"}),
    ));
    assert_eq!(
        harness.send(cmd(&json!({"type": "submit", "field": field}))),
        vec![JobLabel::Lane]
    );
    harness.settle();
    assert_eq!(names(&mut harness), ["rust", "Swift"]);
    assert!(lanes(&mut harness)["rows"][0]["editing"].is_null());
    assert_eq!(
        banner(&mut harness).1.as_deref(),
        Some("Renamed the lane to rust.")
    );
    // The lane command rows follow the new name.
    let rows = frame(&mut harness)["settings"]["commandRows"].clone();
    assert_eq!(rows[0]["name"], "rust");
}

#[test]
fn escape_cancels_a_rename_and_a_blank_name_ends_it() {
    let (mut harness, rust, _swift) = two_lanes();
    let field = json!({"type": "laneName", "section": id(&rust)});
    harness.send(cmd(&json!({"type": "beginEdit", "field": field})));
    harness.send(cmd(
        &json!({"type": "setText", "field": field, "text": "Nope"}),
    ));
    harness.send(cmd(&json!({"type": "cancelEdit", "field": field})));
    assert!(lanes(&mut harness)["rows"][0]["editing"].is_null());
    assert_eq!(names(&mut harness), ["Rust", "Swift"]);

    harness.send(cmd(&json!({"type": "beginEdit", "field": field})));
    harness.send(cmd(
        &json!({"type": "setText", "field": field, "text": " "}),
    ));
    assert!(harness
        .send(cmd(&json!({"type": "submit", "field": field})))
        .is_empty());
    assert!(lanes(&mut harness)["rows"][0]["editing"].is_null());
    harness.key("escape");
    assert_eq!(frame(&mut harness)["view"], "bench");
}

#[test]
fn a_chosen_colour_replaces_the_position_colour_and_automatic_restores_it() {
    let (mut harness, _rust, swift) = two_lanes();
    assert_eq!(
        harness.send(cmd(
            &json!({"type": "setLaneColour", "section": id(&swift), "colour": 6})
        )),
        vec![JobLabel::Lane]
    );
    harness.settle();
    let row = lanes(&mut harness)["rows"][1].clone();
    assert_eq!(row["colour"], 6);
    assert_eq!(row["colourName"], "Rose");
    assert_eq!(row["chosenColour"], 6);

    harness.send_and_settle(cmd(
        &json!({"type": "setLaneColour", "section": id(&swift), "colour": null}),
    ));
    let row = lanes(&mut harness)["rows"][1].clone();
    assert_eq!(row["colour"], 1);
    assert!(row["chosenColour"].is_null());

    // An out-of-range colour is refused by the store and reported.
    harness.send_and_settle(cmd(
        &json!({"type": "setLaneColour", "section": id(&swift), "colour": 9}),
    ));
    assert!(banner(&mut harness).0.is_some());
    assert!(lanes(&mut harness)["rows"][1]["chosenColour"].is_null());
}

#[test]
fn moving_a_lane_reorders_the_card_and_the_ends_stay_put() {
    let (mut harness, rust, swift) = two_lanes();
    harness.send_and_settle(cmd(
        &json!({"type": "moveLane", "section": id(&swift), "direction": "up"}),
    ));
    assert_eq!(names(&mut harness), ["Swift", "Rust"]);
    let card = lanes(&mut harness);
    assert_eq!(card["rows"][0]["canMoveUp"], false);
    // Automatic colours follow the new order.
    assert_eq!(card["rows"][0]["colour"], 0);

    harness.send_and_settle(cmd(
        &json!({"type": "moveLane", "section": id(&rust), "direction": "down"}),
    ));
    assert_eq!(names(&mut harness), ["Swift", "Rust"]);
    // Command rows follow the lane order too.
    let rows = frame(&mut harness)["settings"]["commandRows"].clone();
    assert_eq!(rows[0]["name"], "Swift");
}

#[test]
fn removing_a_lane_takes_two_requests_and_returns_its_items_to_the_inbox() {
    let (mut harness, rust, _swift) = two_lanes();
    let remove = json!({"type": "removeLane", "section": id(&rust)});

    // The first request only arms.
    assert!(harness.send(cmd(&remove)).is_empty());
    let row = lanes(&mut harness)["rows"][0].clone();
    assert_eq!(row["removeLabel"], "Confirm remove");
    assert_eq!(row["removeArmed"], true);
    assert!(row["removeConfirmLine"]
        .as_str()
        .unwrap()
        .contains("2 items go back to the Inbox"));

    // An immediate repeat is a bounce: still armed, nothing written.
    assert!(harness.send(cmd(&remove)).is_empty());
    assert_eq!(names(&mut harness), ["Rust", "Swift"]);

    harness.advance(time::Duration::seconds(1));
    assert_eq!(harness.send(cmd(&remove)), vec![JobLabel::Lane]);
    harness.settle();
    assert_eq!(names(&mut harness), ["Swift"]);
    assert_eq!(
        banner(&mut harness).1.as_deref(),
        Some("Removed the lane Rust. 2 items went back to the Inbox.")
    );
    assert_eq!(harness.state.controller().inbox().len(), 2);
}

#[test]
fn any_other_request_disarms_a_pending_removal() {
    let (mut harness, rust, swift) = two_lanes();
    harness.send(cmd(&json!({"type": "removeLane", "section": id(&rust)})));
    harness.send_and_settle(cmd(
        &json!({"type": "setLaneColour", "section": id(&swift), "colour": 3}),
    ));
    assert_eq!(lanes(&mut harness)["rows"][0]["removeArmed"], false);

    // Arming a different lane moves the arm.
    harness.send(cmd(&json!({"type": "removeLane", "section": id(&rust)})));
    harness.send(cmd(&json!({"type": "removeLane", "section": id(&swift)})));
    let card = lanes(&mut harness);
    assert_eq!(card["rows"][0]["removeArmed"], false);
    assert_eq!(card["rows"][1]["removeArmed"], true);
}

#[test]
fn removing_the_focus_lane_clears_focus_and_frees_the_name() {
    let (mut harness, rust, _swift) = two_lanes();
    harness.send_and_settle(cmd(
        &json!({"type": "toggleSectionFocus", "section": id(&rust)}),
    ));
    assert_eq!(lanes(&mut harness)["rows"][0]["focused"], true);
    let remove = json!({"type": "removeLane", "section": id(&rust)});
    harness.send(cmd(&remove));
    harness.advance(time::Duration::seconds(1));
    harness.send_and_settle(cmd(&remove));
    assert!(harness.state.controller().focus_section().is_none());

    harness.send_and_settle(cmd(&json!({"type": "createLane", "name": "Rust"})));
    assert_eq!(names(&mut harness), ["Swift", "Rust"]);
    assert_eq!(lanes(&mut harness)["rows"][1]["countLabel"], "0 items");
}
