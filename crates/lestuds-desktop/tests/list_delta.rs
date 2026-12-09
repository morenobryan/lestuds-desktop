//! List rows cross the boundary once: Library, Inbox, Bench and Review frames omit rows the
//! front end already holds (see `Delivery`), and selection travels beside them.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines
)]

#[path = "perf_support/seed.rs"]
mod seed;
mod support;

use lestuds_desktop::app::command::Modifiers;
use lestuds_desktop::app::{Command, Delivery, KeyInput};
use serde_json::Value;
use support::{harness_with, Harness};

const SCALE: seed::Scale = seed::Scale {
    inbox: 12,
    queued: 60,
    reading: 3,
    done: 5,
    inbox_pending: 0,
    lanes: 3,
    with_content: 0,
    long_articles: 0,
};

/// A cursor frame is chrome, menus and lane chips only: about 2 KB with three lanes, 3 KB with
/// the eight of the seeded home.
const MAX_FRAME: usize = 3_000;

fn harness() -> Harness {
    let mut h = harness_with(|home| {
        seed::seed_home(home, SCALE, 0);
    });
    h.send_and_settle(Command::Refresh);
    h
}

fn key(h: &mut Harness, key: &str) {
    h.send(Command::Key(KeyInput {
        key: key.to_owned(),
        modifiers: Modifiers::default(),
        repeat: false,
    }));
    h.settle();
}

fn command(value: &Value) -> Command {
    serde_json::from_value(value.clone()).unwrap()
}

fn go(h: &mut Harness, view: &str) {
    h.send_and_settle(command(
        &serde_json::json!({"type": "navigate", "view": view}),
    ));
}

fn push(h: &mut Harness, delivery: &mut Delivery) -> Option<(String, Value)> {
    let view = h.state.view_state();
    delivery
        .frame(view, Vec::new(), serde_json::to_string)
        .map(|json| {
            let value = serde_json::from_str(&json).unwrap();
            (json, value)
        })
}

fn screen<'a>(frame: &'a Value, name: &str) -> &'a Value {
    &frame["state"][name]
}

fn rows_len(frame: &Value, name: &str, field: &str) -> usize {
    screen(frame, name)[field].as_array().unwrap().len()
}

#[test]
fn library_rows_travel_once_and_j_k_pushes_stay_small() {
    let mut h = harness();
    let mut delivery = Delivery::new();
    go(&mut h, "library");
    let (first_json, first) = push(&mut h, &mut delivery).expect("first frame");
    assert!(rows_len(&first, "library", "rows") >= 60);
    assert_eq!(
        first["coalesce"], false,
        "a frame carrying rows must survive"
    );
    let key_a = screen(&first, "library")["rowsKey"].clone();
    assert!(key_a.as_str().is_some_and(|k| !k.is_empty()));
    assert!(first_json.len() > 5_000);

    let mut seen = vec![screen(&first, "library")["selectedId"].clone()];
    for k in ["j", "j", "k", "j"] {
        key(&mut h, k);
        let (json, frame) = push(&mut h, &mut delivery).expect("a frame");
        assert!(json.len() < MAX_FRAME, "{} bytes", json.len());
        assert_eq!(rows_len(&frame, "library", "rows"), 0);
        assert_eq!(screen(&frame, "library")["rowsKey"], key_a);
        assert_eq!(
            frame["coalesce"], true,
            "an omitted-rows frame may coalesce"
        );
        seen.push(screen(&frame, "library")["selectedId"].clone());
    }
    assert_ne!(seen[0], seen[1], "the selection moved");
    assert_eq!(seen[1], seen[3], "j, j, k lands where the first j did");
}

#[test]
fn a_changed_list_resends_its_rows() {
    let mut h = harness();
    let mut delivery = Delivery::new();
    go(&mut h, "library");
    let (_, first) = push(&mut h, &mut delivery).unwrap();
    h.send_and_settle(command(
        &serde_json::json!({"type": "setLibraryStatus", "status": "done"}),
    ));
    let (_, done) = push(&mut h, &mut delivery).expect("a frame");
    assert!(rows_len(&done, "library", "rows") > 0);
    assert_ne!(
        screen(&done, "library")["rowsKey"],
        screen(&first, "library")["rowsKey"]
    );
}

#[test]
fn rows_stay_held_across_a_visit_to_another_tab() {
    let mut h = harness();
    let mut delivery = Delivery::new();
    go(&mut h, "library");
    let (_, first) = push(&mut h, &mut delivery).unwrap();
    go(&mut h, "bench");
    push(&mut h, &mut delivery).expect("bench frame");
    go(&mut h, "library");
    let (json, back) = push(&mut h, &mut delivery).expect("library again");
    assert_eq!(
        rows_len(&back, "library", "rows"),
        0,
        "{} bytes",
        json.len()
    );
    assert_eq!(
        screen(&back, "library")["rowsKey"],
        screen(&first, "library")["rowsKey"]
    );
}

#[test]
fn a_frame_that_fails_to_encode_does_not_count_as_delivered_rows() {
    let mut h = harness();
    let mut delivery = Delivery::new();
    go(&mut h, "library");
    let view = h.state.view_state();
    let failed = delivery.frame(view, Vec::new(), |_| {
        Err(serde::ser::Error::custom("cannot encode"))
    });
    assert!(failed.is_none());
    let (_, retry) = push(&mut h, &mut delivery).expect("a frame");
    assert!(
        rows_len(&retry, "library", "rows") > 0,
        "rows were never delivered"
    );
}

#[test]
fn an_empty_list_has_an_empty_key() {
    let mut h = harness_with(|home| {
        seed::seed_home(
            home,
            seed::Scale {
                queued: 0,
                reading: 0,
                done: 0,
                inbox: 0,
                ..SCALE
            },
            0,
        );
    });
    h.send_and_settle(Command::Refresh);
    let mut delivery = Delivery::new();
    go(&mut h, "library");
    let (_, frame) = push(&mut h, &mut delivery).unwrap();
    assert_eq!(screen(&frame, "library")["rowsKey"], "");
    assert_eq!(rows_len(&frame, "library", "rows"), 0);
}

#[test]
fn inbox_rows_travel_once_and_the_cursor_travels_beside_them() {
    let mut h = harness();
    let mut delivery = Delivery::new();
    go(&mut h, "inbox");
    let (_, first) = push(&mut h, &mut delivery).unwrap();
    let rows = screen(&first, "inbox")["rows"].as_array().unwrap();
    assert!(rows.len() >= 12);
    assert!(
        rows.iter()
            .all(|r| r["selected"] == false && r["delete"].is_null()),
        "rows travel without cursor state"
    );
    let cursor = screen(&first, "inbox")["cursorId"].clone();
    assert!(cursor.is_string());
    assert!(!screen(&first, "inbox")["cursorDelete"].is_null());
    key(&mut h, "j");
    let (json, next) = push(&mut h, &mut delivery).expect("a frame");
    assert!(json.len() < MAX_FRAME, "{} bytes", json.len());
    assert_eq!(rows_len(&next, "inbox", "rows"), 0);
    assert_ne!(screen(&next, "inbox")["cursorId"], cursor);
    assert!(!screen(&next, "inbox")["cursorDelete"].is_null());
}

#[test]
fn bench_board_travels_once() {
    let mut h = harness();
    let mut delivery = Delivery::new();
    let (_, first) = push(&mut h, &mut delivery).unwrap();
    assert!(rows_len(&first, "bench", "board") > 0);
    key(&mut h, "j");
    let (_, next) = push(&mut h, &mut delivery).expect("a frame");
    assert_eq!(rows_len(&next, "bench", "board"), 0);
    assert_eq!(
        screen(&next, "bench")["rowsKey"],
        screen(&first, "bench")["rowsKey"]
    );
    assert_ne!(
        screen(&next, "bench")["selectedId"],
        screen(&first, "bench")["selectedId"]
    );
}

#[test]
fn triage_sends_the_inbox_rows_once() {
    let mut h = harness();
    let mut delivery = Delivery::new();
    go(&mut h, "inbox");
    let (_, first) = push(&mut h, &mut delivery).unwrap();
    let id = screen(&first, "inbox")["cursorId"]
        .as_str()
        .unwrap()
        .to_owned();
    h.send_and_settle(command(
        &serde_json::json!({"type": "triageItem", "id": id, "section": "Rust"}),
    ));
    let (_, after) = push(&mut h, &mut delivery).expect("a frame");
    // The row left the inbox, so the list changed once and is sent once.
    assert!(rows_len(&after, "inbox", "rows") > 0);
    assert!(push(&mut h, &mut delivery).is_none());
}

#[test]
fn review_cards_travel_once_and_selection_travels_beside_them() {
    use lestuds_core::{Medium, Section, SectionId, SectionKind};
    use lestuds_store::{NewSuggestion, RunKind, RunStatus, Store};

    let mut h = harness_with(|home| {
        let mut store = Store::open(&home.join("lestuds.db")).unwrap();
        store.migrate().unwrap();
        let lane = Section {
            id: SectionId::new(),
            name: "AI".to_owned(),
            kind: SectionKind::FastMoving,
            position: 0,
            is_focus: false,
            colour: None,
        };
        store.insert_section(&lane).unwrap();
        let now = support::fixed_now();
        let run = store.create_run(RunKind::Refresh, lane.id, now).unwrap();
        for n in 0..3 {
            store
                .insert_suggestions(
                    run.id,
                    &[NewSuggestion {
                        section_id: lane.id,
                        url: format!("https://example.test/{n}"),
                        title: format!("Proposal {n}"),
                        medium: Medium::Article,
                        est_minutes: Some(7),
                        rationale: "worth reading".to_owned(),
                        source: Some("feed".to_owned()),
                    }],
                    now + time::Duration::seconds(n),
                )
                .unwrap();
        }
        store
            .finish_run(run.id, RunStatus::Finished, None, 3, now)
            .unwrap();
    });
    h.send_and_settle(Command::Refresh);
    let mut delivery = Delivery::new();
    go(&mut h, "review");
    let (_, first) = push(&mut h, &mut delivery).expect("review frame");
    assert_eq!(rows_len(&first, "review", "suggestions"), 3);
    let selected = screen(&first, "review")["selectedSuggestionId"].clone();
    assert!(selected.is_string());
    assert!(screen(&first, "review")["suggestions"]
        .as_array()
        .unwrap()
        .iter()
        .all(|card| card["selected"] == false));
    key(&mut h, "j");
    let (json, next) = push(&mut h, &mut delivery).expect("a frame");
    assert!(json.len() < MAX_FRAME, "{} bytes", json.len());
    assert_eq!(rows_len(&next, "review", "suggestions"), 0);
    assert_eq!(
        screen(&next, "review")["rowsKey"],
        screen(&first, "review")["rowsKey"]
    );
    assert_ne!(screen(&next, "review")["selectedSuggestionId"], selected);
}
