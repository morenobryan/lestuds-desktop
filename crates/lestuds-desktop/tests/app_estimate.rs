//! Editing an estimate: the right-click presets, the sheet and the detail field, through the
//! command path.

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

use lestuds_core::{Item, ItemId, Medium, NewItem, Section, SectionKind, UuidGen};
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

struct Seed {
    harness: Harness,
    queued: ItemId,
    inbox: ItemId,
}

fn seeded() -> Seed {
    let seed = std::sync::Mutex::new(None);
    let mut harness = harness_with(|home| {
        let store = store(home);
        let lane: Section = store
            .insert_section_with_kind("Rust", SectionKind::Evergreen, &UuidGen)
            .expect("lane");
        let mut ids = Vec::new();
        for (medium, url, section, minutes) in [
            (
                Medium::Video,
                Some("https://example.test/v"),
                Some(lane.id),
                Some(5),
            ),
            (Medium::Project, None, None, None),
        ] {
            let item = Item::new(
                ItemId::new(),
                NewItem {
                    url: url.map(str::to_owned),
                    title: format!("{medium:?}"),
                    medium,
                    section_id: section,
                    est_minutes: minutes,
                },
                fixed_now(),
            )
            .expect("item");
            store.insert_item(&item).expect("insert");
            ids.push(item.id);
        }
        *seed.lock().unwrap() = Some(ids);
    });
    let ids = seed.into_inner().unwrap().unwrap();
    harness.settle();
    Seed {
        harness,
        queued: ids[0],
        inbox: ids[1],
    }
}

fn frame(harness: &mut Harness) -> Value {
    serde_json::to_value(harness.state.view_state()).expect("view state")
}

fn notice(harness: &mut Harness) -> Option<String> {
    frame(harness)["banners"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|banner| banner["text"].as_str().map(str::to_owned))
}

fn bench_row(harness: &mut Harness, id: ItemId) -> Value {
    frame(harness)["bench"]["board"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == json!(id.to_string()))
        .cloned()
        .expect("bench row")
}

fn estimate_field() -> Value {
    json!({"type": "estimate"})
}

#[test]
fn the_frame_carries_the_presets_and_each_rows_estimate() {
    let mut s = seeded();
    let view = frame(&mut s.harness);
    let menu = &view["bench"]["estimates"];
    let labels: Vec<_> = menu["presets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|preset| preset["label"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(labels, ["15 min", "30 min", "45 min", "60 min", "2 h"]);
    assert_eq!(menu["presets"][3]["minutes"], 60);
    assert_eq!(menu["editLabel"], "Edit estimate…");
    assert_eq!(menu["clearLabel"], "Clear estimate");
    assert_eq!(bench_row(&mut s.harness, s.queued)["estMinutes"], 5);
    s.harness
        .send_and_settle(cmd(&json!({"type": "navigate", "view": "inbox"})));
    let view = frame(&mut s.harness);
    assert!(view["inbox"]["rows"][0]["estMinutes"].is_null());
    assert_eq!(
        view["inbox"]["estimates"]["presets"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
}

#[test]
fn a_preset_sets_the_estimate_and_confirms() {
    let mut s = seeded();
    let labels = s.harness.send(cmd(
        &json!({"type": "setItemEstimate", "id": s.queued, "minutes": 90}),
    ));
    assert_eq!(labels, vec![JobLabel::Estimate]);
    s.harness.settle();
    let row = bench_row(&mut s.harness, s.queued);
    assert_eq!(row["estMinutes"], 90);
    assert_eq!(row["fits"], "90 min");
    assert_eq!(
        notice(&mut s.harness).as_deref(),
        Some("Estimate set to 90 min")
    );
}

#[test]
fn clearing_removes_the_estimate_and_choosing_the_same_one_is_quiet() {
    let mut s = seeded();
    s.harness.send_and_settle(cmd(
        &json!({"type": "setItemEstimate", "id": s.queued, "minutes": null}),
    ));
    let row = bench_row(&mut s.harness, s.queued);
    assert!(row["estMinutes"].is_null());
    assert_eq!(row["fits"], "—");
    assert_eq!(notice(&mut s.harness).as_deref(), Some("Estimate cleared"));

    s.harness.send_and_settle(cmd(
        &json!({"type": "setItemEstimate", "id": s.queued, "minutes": null}),
    ));
    // Nothing changed: the earlier confirmation is not repeated.
    s.harness.send_and_settle(cmd(
        &json!({"type": "setItemEstimate", "id": s.queued, "minutes": 60}),
    ));
    assert_eq!(
        notice(&mut s.harness).as_deref(),
        Some("Estimate set to 60 min")
    );
}

#[test]
fn an_out_of_range_estimate_and_an_unknown_item_write_nothing() {
    let mut s = seeded();
    let labels = s.harness.send(cmd(
        &json!({"type": "setItemEstimate", "id": s.queued, "minutes": 0}),
    ));
    assert!(labels.is_empty());
    assert_eq!(
        notice(&mut s.harness).as_deref(),
        Some("Use minutes, like 45 or 1h30.")
    );
    let labels = s.harness.send(cmd(
        &json!({"type": "setItemEstimate", "id": ItemId::new(), "minutes": 10}),
    ));
    assert!(labels.is_empty());
    assert_eq!(bench_row(&mut s.harness, s.queued)["estMinutes"], 5);
}

#[test]
fn the_sheet_opens_prefilled_and_saves_a_typed_duration() {
    let mut s = seeded();
    s.harness
        .send(cmd(&json!({"type": "openEstimate", "id": s.queued})));
    let view = frame(&mut s.harness);
    assert_eq!(view["estimate"]["field"]["text"], "5m");
    assert_eq!(view["estimate"]["itemTitle"], "Video");
    assert_eq!(view["focus"], estimate_field());

    s.harness.send(cmd(&json!({
        "type": "setText", "field": estimate_field(), "text": "1h30"
    })));
    let labels = s
        .harness
        .send(cmd(&json!({"type": "submit", "field": estimate_field()})));
    assert_eq!(labels, vec![JobLabel::Estimate]);
    s.harness.settle();
    let view = frame(&mut s.harness);
    assert!(view["estimate"].is_null());
    assert_eq!(bench_row(&mut s.harness, s.queued)["estMinutes"], 90);
    assert_eq!(
        notice(&mut s.harness).as_deref(),
        Some("Estimate set to 90 min")
    );
}

#[test]
fn an_unreadable_entry_keeps_the_sheet_open_with_a_sentence() {
    let mut s = seeded();
    s.harness
        .send(cmd(&json!({"type": "openEstimate", "id": s.queued})));
    for bad in ["soon", "", "0"] {
        s.harness.send(cmd(&json!({
            "type": "setText", "field": estimate_field(), "text": bad
        })));
        let labels = s.harness.send(cmd(&json!({"type": "submitEstimate"})));
        assert!(labels.is_empty(), "{bad:?}");
        let view = frame(&mut s.harness);
        assert_eq!(view["estimate"]["error"], "Use minutes, like 45 or 1h30.");
    }
    // Typing again clears the complaint.
    s.harness.send(cmd(&json!({
        "type": "setText", "field": estimate_field(), "text": "4"
    })));
    assert!(frame(&mut s.harness)["estimate"]["error"].is_null());
    assert_eq!(bench_row(&mut s.harness, s.queued)["estMinutes"], 5);
}

#[test]
fn escape_and_close_cancel_without_writing() {
    let mut s = seeded();
    s.harness
        .send(cmd(&json!({"type": "openEstimate", "id": s.queued})));
    s.harness.key("escape");
    assert!(frame(&mut s.harness)["estimate"].is_null());

    s.harness
        .send(cmd(&json!({"type": "openEstimate", "id": s.queued})));
    s.harness.send(cmd(&json!({
        "type": "setText", "field": estimate_field(), "text": "99"
    })));
    s.harness.send(cmd(&json!({"type": "closeEstimate"})));
    assert!(frame(&mut s.harness)["estimate"].is_null());
    assert_eq!(bench_row(&mut s.harness, s.queued)["estMinutes"], 5);
}

#[test]
fn return_saves_and_the_sheet_owns_the_keys() {
    let mut s = seeded();
    s.harness
        .send_and_settle(cmd(&json!({"type": "navigate", "view": "inbox"})));
    s.harness
        .send(cmd(&json!({"type": "openEstimate", "id": s.inbox})));
    // An inbox item without an estimate opens empty.
    assert_eq!(frame(&mut s.harness)["estimate"]["field"]["text"], "");
    s.harness.send(cmd(&json!({
        "type": "setText", "field": estimate_field(), "text": "1:15"
    })));
    // `a` would open the Add sheet; the estimate sheet swallows it.
    s.harness.key("a");
    assert!(frame(&mut s.harness)["add"].is_null());
    s.harness.key("enter");
    s.harness.settle();
    let view = frame(&mut s.harness);
    assert!(view["estimate"].is_null());
    assert_eq!(view["inbox"]["rows"][0]["estMinutes"], 75);
    assert_eq!(view["inbox"]["rows"][0]["length"], "75 min");
}

#[test]
fn opening_for_an_unknown_item_does_nothing() {
    let mut s = seeded();
    s.harness
        .send(cmd(&json!({"type": "openEstimate", "id": ItemId::new()})));
    assert!(frame(&mut s.harness)["estimate"].is_null());
}

#[test]
fn the_detail_field_edits_the_estimate_and_empty_clears_it() {
    let mut s = seeded();
    s.harness
        .send_and_settle(cmd(&json!({"type": "openItem", "id": s.queued})));
    let field = json!({"type": "detail", "field": "estimate"});
    let view = frame(&mut s.harness);
    let fields = view["detail"]["card"]["fields"].as_array().unwrap();
    assert_eq!(fields.last().unwrap()["label"], "Estimate");

    s.harness
        .send(cmd(&json!({"type": "beginEdit", "field": field})));
    assert_eq!(
        s.harness
            .state
            .controller()
            .detail()
            .unwrap()
            .estimate_input,
        "5m"
    );
    s.harness.send(cmd(
        &json!({"type": "setText", "field": field, "text": "soon"}),
    ));
    let labels = s
        .harness
        .send(cmd(&json!({"type": "submit", "field": field})));
    assert!(labels.is_empty());
    assert_eq!(
        frame(&mut s.harness)["detail"]["error"],
        "Use minutes, like 45 or 1h30."
    );

    s.harness.send(cmd(
        &json!({"type": "setText", "field": field, "text": "2h"}),
    ));
    let labels = s
        .harness
        .send(cmd(&json!({"type": "submit", "field": field})));
    assert_eq!(labels, vec![JobLabel::DetailWrite]);
    s.harness.settle();
    let detail = s.harness.state.controller().detail().unwrap();
    assert_eq!(detail.item.est_minutes, Some(120));
    assert_eq!(frame(&mut s.harness)["detail"]["metaLine"], "Video · 2 h");

    s.harness
        .send(cmd(&json!({"type": "beginEdit", "field": field})));
    s.harness
        .send(cmd(&json!({"type": "setText", "field": field, "text": ""})));
    s.harness
        .send_and_settle(cmd(&json!({"type": "submit", "field": field})));
    let detail = s.harness.state.controller().detail().unwrap();
    assert_eq!(detail.item.est_minutes, None);
}
