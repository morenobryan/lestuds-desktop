//! Every request goes through `call_json` against a temp home, the way Swift calls it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use lestuds_core::{ItemId, Medium};
use lestuds_desktop::NewEntry;
use lestuds_store::{Content, ExtractionWrite};
use serde_json::{json, Value};
use tempfile::TempDir;

use crate::{MobileCore, Request};

struct Harness {
    dir: TempDir,
    core: MobileCore,
    changes: Arc<AtomicUsize>,
}

impl Harness {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let changes = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&changes);
        let core = MobileCore::open(
            dir.path().join("home"),
            dir.path().join("shared"),
            Box::new(move || {
                seen.fetch_add(1, Ordering::SeqCst);
            }),
        )
        .unwrap();
        Self { dir, core, changes }
    }

    /// One JSON round trip. Panics on an error response unless the caller wants one.
    fn call(&self, request: &Value) -> Value {
        serde_json::from_str(&self.core.call_json(&request.to_string())).unwrap()
    }

    /// A call that must succeed; returns the response.
    fn ok(&self, request: &Value) -> Value {
        let response = self.call(request);
        assert_ne!(response["type"], "error", "{request} failed: {response}");
        response
    }

    fn err(&self, request: &Value) -> String {
        let response = self.call(request);
        assert_eq!(
            response["type"], "error",
            "{request} did not fail: {response}"
        );
        response["message"].as_str().unwrap().to_owned()
    }

    /// Capture a link and return its id.
    fn capture(&self, url: &str) -> String {
        self.ok(&json!({"type": "captureLink", "url": url}))["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn lane(&self, name: &str) -> String {
        self.ok(&json!({"type": "createLane", "name": name}))["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// A queued item in `lane` with an estimate, made by hand so nothing needs a network.
    fn queued(&self, title: &str, lane: &str, minutes: u32) -> String {
        self.ok(&json!({
            "type": "addEntry", "title": title, "medium": "project",
            "lane": lane, "minutes": minutes
        }))["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn item(&self, id: &str) -> Value {
        self.ok(&json!({"type": "item", "id": id}))
    }

    fn titles(response: &Value, key: &str) -> Vec<String> {
        response[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["title"].as_str().unwrap().to_owned())
            .collect()
    }

    fn lane_titles(&self, lane: &str) -> Vec<String> {
        let response = self.ok(&json!({"type": "laneItems", "lane": lane}));
        Self::titles(&response, "items")
    }
}

fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ---- the contract ----

#[test]
fn every_request_variant_parses_from_its_documented_json() {
    let id = "11111111-1111-1111-1111-111111111111";
    let lane = "22222222-2222-2222-2222-222222222222";
    let samples = [
        json!({"type": "bench", "minutes": 15, "place": "phone", "lane": lane}),
        json!({"type": "bench"}),
        json!({"type": "lanes"}),
        json!({"type": "laneItems", "lane": lane}),
        json!({"type": "inbox"}),
        json!({"type": "library", "status": "active", "lane": lane}),
        json!({"type": "library"}),
        json!({"type": "item", "id": id}),
        json!({"type": "reader", "id": id}),
        json!({"type": "search", "query": "rust", "limit": 5}),
        json!({"type": "settings"}),
        json!({"type": "captureLink", "url": "https://example.com/a", "medium": "article"}),
        json!({"type": "addEntry", "title": "T", "medium": "book", "lane": lane,
               "minutes": 30, "url": null, "notes": "n"}),
        json!({"type": "complete", "id": id}),
        json!({"type": "snooze", "id": id, "preset": "laterToday"}),
        json!({"type": "snooze", "id": id, "until": "2026-12-10T08:00:00Z"}),
        json!({"type": "undo", "token": "1"}),
        json!({"type": "triage", "id": id, "lane": "Rust", "minutes": 15}),
        json!({"type": "triageMany", "ids": [id], "lane": lane}),
        json!({"type": "setEstimate", "id": id, "minutes": 20}),
        json!({"type": "setEstimate", "id": id, "text": "1h30"}),
        json!({"type": "setNotes", "id": id, "notes": "n"}),
        json!({"type": "setPositionHint", "id": id, "hint": "12:30"}),
        json!({"type": "setPages", "id": id, "page": 3, "totalPages": 300}),
        json!({"type": "setCourseProgress", "id": id, "percent": 40}),
        json!({"type": "markConsumed", "id": id}),
        json!({"type": "setMedium", "id": id, "medium": "paper"}),
        json!({"type": "moveToLane", "id": id, "lane": lane}),
        json!({"type": "backToInbox", "id": id}),
        json!({"type": "moveItem", "id": id, "before": lane}),
        json!({"type": "moveItem", "id": id, "after": lane}),
        json!({"type": "delete", "id": id}),
        json!({"type": "restore", "token": "1"}),
        json!({"type": "retryExtraction", "id": id}),
        json!({"type": "saveProgress", "id": id, "fraction": 0.5}),
        json!({"type": "createLane", "name": "Rust"}),
        json!({"type": "renameLane", "id": lane, "name": "Go"}),
        json!({"type": "setLaneColour", "id": lane, "colour": 3}),
        json!({"type": "setLaneColour", "id": lane, "colour": null}),
        json!({"type": "setFocus", "lane": lane}),
        json!({"type": "setFocus", "lane": null}),
        json!({"type": "moveLane", "id": lane, "direction": "up"}),
        json!({"type": "removeLane", "id": lane}),
        json!({"type": "setReaderSettings", "fontSize": "l", "lineWidth": "wide"}),
        json!({"type": "ingestCaptures"}),
        json!({"type": "widgetSnapshot", "minutes": 15}),
        json!({"type": "setDefaultMinutes", "minutes": 30}),
        json!({"type": "sync", "request": {"call": "status"}}),
    ];
    for sample in samples {
        serde_json::from_value::<Request>(sample.clone())
            .unwrap_or_else(|error| panic!("{sample} did not parse: {error}"));
    }
}

#[test]
fn malformed_requests_become_error_responses() {
    let h = Harness::new();
    let bad = h.core.call_json("not json");
    assert!(bad.contains(r#""type":"error""#), "{bad}");
    assert!(h
        .err(&json!({"type": "nope"}))
        .starts_with("invalid request"));
    assert!(h
        .err(&json!({"type": "item", "id": "not-a-uuid"}))
        .contains("not an item id"));
    assert!(h
        .err(&json!({"type": "item", "id": ItemId::new().to_string()}))
        .contains("not found"));
}

#[test]
fn sync_requests_reach_the_store() {
    let h = Harness::new();
    let answer: serde_json::Value = serde_json::from_str(
        &h.core
            .call_json(&json!({"type": "sync", "request": {"call": "status"}}).to_string()),
    )
    .unwrap();
    assert_eq!(answer["type"], "sync");
    assert_eq!(answer["response"]["result"], "status");
    assert!(h
        .err(&json!({"type": "sync", "request": {"call": "nope"}}))
        .starts_with("invalid sync request"));
}

#[test]
fn open_creates_the_home_and_close_stops_the_worker() {
    let h = Harness::new();
    assert!(h.dir.path().join("home").join("lestuds.db").exists());
    h.core.close();
}

// ---- capture, add and the inbox ----

#[test]
fn capture_lands_in_the_inbox_and_a_duplicate_is_recognised() {
    let h = Harness::new();
    let id = h.capture("example.invalid/post");
    let inbox = h.ok(&json!({"type": "inbox"}));
    assert_eq!(inbox["count"], 1);
    assert_eq!(inbox["countLine"], "1 to file");
    assert_eq!(inbox["items"][0]["id"], id);
    assert_eq!(inbox["items"][0]["url"], "https://example.invalid/post");
    assert_eq!(inbox["items"][0]["length"], "—");
    let again = h.ok(&json!({"type": "captureLink", "url": "https://example.invalid/post"}));
    assert_eq!(again["duplicate"], true);
    assert_eq!(again["id"], id);
    assert!(h
        .err(&json!({"type": "captureLink", "url": "mailto:a@b.c"}))
        .contains("web address"));
}

#[test]
fn add_entry_validates_and_files() {
    let h = Harness::new();
    let lane = h.lane("Books");
    let id = h.ok(&json!({
        "type": "addEntry", "title": "Dune", "medium": "book", "lane": lane, "minutes": 600
    }))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let item = h.item(&id);
    assert_eq!(item["state"], "queued");
    assert_eq!(item["laneId"], lane);
    assert_eq!(item["length"], "10 h");
    assert!(h
        .err(&json!({"type": "addEntry", "title": "x", "medium": "article"}))
        .to_lowercase()
        .contains("url"));
    assert!(h
        .err(&json!({"type": "addEntry", "title": "x", "medium": "book", "minutes": 0}))
        .contains("minutes"));
}

#[test]
fn triage_one_and_many_with_undo() {
    let h = Harness::new();
    let (a, b, c) = (
        h.capture("https://example.invalid/a"),
        h.capture("https://example.invalid/b"),
        h.capture("https://example.invalid/c"),
    );
    // A lane name that does not exist yet is created.
    let filed = h.ok(&json!({"type": "triage", "id": a, "lane": "Rust", "minutes": 15}));
    assert_eq!(filed["count"], 1);
    assert_eq!(filed["message"], "Rust");
    assert_eq!(filed["undo"]["label"], "Filed to Rust");
    let lane = filed["laneId"].as_str().unwrap().to_owned();
    assert_eq!(h.item(&a)["state"], "queued");
    assert_eq!(h.item(&a)["estMinutes"], 15);

    // Undo sends it back to the inbox.
    h.ok(&json!({"type": "undo", "token": filed["undo"]["token"]}));
    assert_eq!(h.item(&a)["state"], "inbox");
    // A token works once.
    assert!(h
        .err(&json!({"type": "undo", "token": filed["undo"]["token"]}))
        .contains("nothing to undo"));

    // A lane id names the lane; a batch files and undoes together.
    let many = h.ok(&json!({"type": "triageMany", "ids": [a, b, c], "lane": lane, "minutes": 30}));
    assert_eq!(many["count"], 3);
    assert_eq!(h.lane_titles(&lane).len(), 3);
    h.ok(&json!({"type": "undo", "token": many["undo"]["token"]}));
    assert_eq!(h.ok(&json!({"type": "inbox"}))["count"], 3);
}

// ---- the bench ----

#[test]
fn the_bench_ranks_labels_and_counts() {
    let h = Harness::new();
    let lane = h.lane("Rust");
    let long = h.queued("Long one", &lane, 45);
    let _fit = h.queued("Fits exactly", &lane, 15);
    let _short = h.queued("Short", &lane, 12);
    let snoozed = h.queued("Snoozed away", &lane, 10);
    h.ok(&json!({"type": "snooze", "id": snoozed}));

    // Projects only suit the desk, so the phone bench is empty and says why.
    let phone = h.ok(&json!({"type": "bench", "minutes": 15, "place": "phone"}));
    assert_eq!(phone["rows"].as_array().unwrap().len(), 0);
    assert_eq!(phone["sentence"], "15 minutes on the phone");
    // The 45 minute project is too long and unsuited: it is neither count.
    assert_eq!(phone["counts"]["excludedByPlace"], 2);
    assert_eq!(phone["counts"]["snoozed"], 1);
    assert_eq!(phone["footer"], "2 not suited to phone · 1 snoozed");
    assert_eq!(phone["footerAction"]["label"], "Show on Desk");
    assert_eq!(phone["footerAction"]["place"], "desk");
    assert!(phone["emptyMessage"]
        .as_str()
        .unwrap()
        .contains("Nothing matches"));

    let desk = h.ok(&json!({"type": "bench", "minutes": 15, "place": "desk"}));
    assert_eq!(Harness::titles(&desk, "rows"), ["Fits exactly", "Short"]);
    assert_eq!(Harness::titles(&desk, "later"), ["Long one"]);
    let first = &desk["rows"][0];
    assert_eq!(first["status"], "now");
    assert_eq!(first["statusLabel"], "Now");
    assert_eq!(first["boarding"], true);
    assert_eq!(first["fit"], "Fits your 15 min exactly");
    assert_eq!(first["sub"], "Fits your 15 min exactly");
    assert_eq!(first["length"], "15 min");
    assert_eq!(first["lane"], "Rust");
    assert_eq!(first["laneColour"], 0);
    assert_eq!(desk["rows"][1]["fit"], "3 min to spare");
    assert_eq!(desk["rows"][1]["status"], "fits");
    assert_eq!(desk["later"][0]["status"], "later");
    assert_eq!(desk["later"][0]["id"], long);
    assert_eq!(desk["laterLabel"], "LONGER THAN 15 MIN");
    assert_eq!(desk["lanes"][0]["count"], 3);
    assert_eq!(desk["minutesOptions"][1]["active"], true);
    assert_eq!(desk["placeOptions"][0]["active"], true);

    // Open-ended time: everything fits, and the lane filter narrows it.
    let open = h.ok(&json!({"type": "bench", "minutes": null, "place": "desk", "lane": lane}));
    assert_eq!(open["sentence"], "60+ minutes at the desk");
    assert_eq!(open["rows"].as_array().unwrap().len(), 3);
    assert_eq!(open["lanes"][0]["chosen"], true);
}

#[test]
fn the_bench_shows_at_most_five_rows() {
    let h = Harness::new();
    for index in 0..7 {
        let lane = h.lane(&format!("Lane {index}"));
        h.queued(&format!("Item {index}"), &lane, 5);
    }
    let bench = h.ok(&json!({"type": "bench", "minutes": null, "place": "desk"}));
    assert_eq!(bench["rows"].as_array().unwrap().len(), 5);
}

// ---- complete, snooze, delete and undo ----

#[test]
fn complete_snooze_and_delete_each_undo() {
    let h = Harness::new();
    let lane = h.lane("Rust");
    let id = h.queued("Thing", &lane, 10);

    let snoozed = h.ok(&json!({"type": "snooze", "id": id, "preset": "laterToday"}));
    assert_eq!(snoozed["undo"]["label"], "Snoozed until later today");
    assert!(h.item(&id)["snoozedUntil"].is_string());
    h.ok(&json!({"type": "undo", "token": snoozed["undo"]["token"]}));
    assert!(h.item(&id)["snoozedUntil"].is_null());

    let explicit = h.ok(&json!({"type": "snooze", "id": id, "until": "2099-01-01T00:00:00Z"}));
    assert!(h.item(&id)["snoozedUntil"]
        .as_str()
        .unwrap()
        .starts_with("2099-01-01"));
    h.ok(&json!({"type": "undo", "token": explicit["undo"]["token"]}));

    let done = h.ok(&json!({"type": "complete", "id": id}));
    assert_eq!(done["undo"]["label"], "Marked done");
    assert_eq!(h.item(&id)["state"], "done");
    h.ok(&json!({"type": "undo", "token": done["undo"]["token"]}));
    assert_eq!(h.item(&id)["state"], "queued");

    let deleted = h.ok(&json!({"type": "delete", "id": id}));
    assert!(h
        .err(&json!({"type": "item", "id": id}))
        .contains("not found"));
    h.ok(&json!({"type": "restore", "token": deleted["undo"]["token"]}));
    assert_eq!(h.item(&id)["state"], "queued");
    assert_eq!(h.item(&id)["laneId"], lane);
}

#[test]
fn undo_tokens_are_bounded() {
    let h = Harness::new();
    let lane = h.lane("Rust");
    let first = h.queued("First", &lane, 5);
    let first_undo = h.ok(&json!({"type": "snooze", "id": first}))["undo"]["token"].clone();
    for _ in 0..40 {
        h.ok(&json!({"type": "snooze", "id": first}));
    }
    assert!(h
        .err(&json!({"type": "undo", "token": first_undo}))
        .contains("nothing to undo"));
}

// ---- item edits ----

#[test]
fn item_edits_round_trip() {
    let h = Harness::new();
    let lane = h.lane("Rust");
    let other = h.lane("Go");
    let id = h.queued("Thing", &lane, 10);

    assert_eq!(
        h.ok(&json!({"type": "setEstimate", "id": id, "text": "1h30"}))["message"],
        "90 min"
    );
    assert_eq!(h.item(&id)["estMinutes"], 90);
    assert_eq!(
        h.ok(&json!({"type": "setEstimate", "id": id, "minutes": 90}))["changed"],
        false
    );
    assert!(h
        .err(&json!({"type": "setEstimate", "id": id, "text": "soon"}))
        .contains("minutes"));
    h.ok(&json!({"type": "setEstimate", "id": id}));
    assert!(h.item(&id)["estMinutes"].is_null());

    h.ok(&json!({"type": "setNotes", "id": id, "notes": "remember this"}));
    assert_eq!(h.item(&id)["notes"], "remember this");
    h.ok(&json!({"type": "setPositionHint", "id": id, "hint": "12:30"}));
    assert_eq!(h.item(&id)["positionHint"], "12:30");

    h.ok(&json!({"type": "setMedium", "id": id, "medium": "podcast"}));
    assert_eq!(h.item(&id)["medium"], "podcast");

    h.ok(&json!({"type": "moveToLane", "id": id, "lane": other}));
    assert_eq!(h.item(&id)["lane"], "Go");

    h.ok(&json!({"type": "markConsumed", "id": id}));
    assert_eq!(h.item(&id)["state"], "reading");
    assert_eq!(h.item(&id)["progress"], 1.0);
    h.ok(&json!({"type": "complete", "id": id}));
    assert_eq!(h.item(&id)["actions"]["backToInbox"], true);
    h.ok(&json!({"type": "backToInbox", "id": id}));
    assert_eq!(h.item(&id)["state"], "inbox");
}

#[test]
fn books_and_courses_keep_their_progress() {
    let h = Harness::new();
    let lane = h.lane("Read");
    let book = h.ok(&json!({
        "type": "addEntry", "title": "Dune", "medium": "book", "lane": lane
    }))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    h.ok(&json!({"type": "setPages", "id": book, "page": 150, "totalPages": 300}));
    let item = h.item(&book);
    assert_eq!(item["totalPages"], 300);
    assert_eq!(item["page"], 150);
    assert_eq!(item["progressCaption"], "50% read · total 300 pages");
    assert_eq!(item["positionHint"], "p. 150 / 300");
    // `err` itself asserts the response is an error.
    let _ = h.err(&json!({"type": "setPages", "id": book, "page": 400, "totalPages": 300}));

    let course = h.ok(&json!({
        "type": "addEntry", "title": "Rust 101", "medium": "course", "lane": lane
    }))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    h.ok(&json!({"type": "setCourseProgress", "id": course, "percent": 40}));
    assert_eq!(h.item(&course)["progressCaption"], "40% complete");
}

#[test]
fn item_detail_offers_only_what_applies() {
    let h = Harness::new();
    let lane = h.lane("Rust");
    let article = h.capture("https://example.invalid/post");
    let inbox = h.item(&article);
    assert_eq!(inbox["actions"]["triage"], true);
    assert_eq!(inbox["actions"]["openReader"], false);
    assert_eq!(inbox["actions"]["complete"], false);
    assert_eq!(inbox["actions"]["openOriginal"], true);
    assert_eq!(inbox["metaLine"], "Article");
    assert_eq!(inbox["metadata"][0]["label"], "Lane");

    let video = h.ok(&json!({
        "type": "addEntry", "title": "Talk", "medium": "video", "lane": lane,
        "url": "https://example.invalid/talk", "minutes": 20
    }))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let detail = h.item(&video);
    assert_eq!(detail["actions"]["markConsumed"], true);
    assert_eq!(detail["actions"]["markConsumedLabel"], "Mark watched");
    assert_eq!(detail["actions"]["editPosition"], true);
    assert_eq!(detail["metaLine"], "Video · 20 min");
}

// ---- reorder ----

#[test]
fn move_item_reorders_next_to_a_neighbour() {
    let h = Harness::new();
    let lane = h.lane("Rust");
    let ids: Vec<String> = ["A", "B", "C", "D"]
        .iter()
        .map(|title| h.queued(title, &lane, 10))
        .collect();
    assert_eq!(h.lane_titles(&lane), ["A", "B", "C", "D"]);

    let moved = h.ok(&json!({"type": "moveItem", "id": ids[3], "before": ids[0]}));
    assert_eq!(moved["outcome"], "moved");
    assert_eq!(h.lane_titles(&lane), ["D", "A", "B", "C"]);

    h.ok(&json!({"type": "moveItem", "id": ids[3], "after": ids[2]}));
    assert_eq!(h.lane_titles(&lane), ["A", "B", "C", "D"]);

    h.ok(&json!({"type": "moveItem", "id": ids[0], "after": ids[1]}));
    assert_eq!(h.lane_titles(&lane), ["B", "A", "C", "D"]);

    h.ok(&json!({"type": "moveItem", "id": ids[2], "before": ids[0]}));
    assert_eq!(h.lane_titles(&lane), ["B", "C", "A", "D"]);

    assert!(h
        .err(&json!({"type": "moveItem", "id": ids[0]}))
        .contains("before or after"));
    assert!(h
        .err(&json!({"type": "moveItem", "id": ids[0], "before": ids[0]}))
        .contains("itself"));
}

#[test]
fn move_item_stops_at_the_estimate_group_boundary() {
    let h = Harness::new();
    let lane = h.lane("Rust");
    let known = h.queued("Known", &lane, 10);
    let unknown = h
        .ok(&json!({"type": "addEntry", "title": "Unknown", "medium": "project", "lane": lane}))
        ["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(h.lane_titles(&lane), ["Known", "Unknown"]);
    let blocked = h.ok(&json!({"type": "moveItem", "id": unknown, "before": known}));
    assert_eq!(blocked["outcome"], "estimateGroupBoundary");
    assert_eq!(blocked["changed"], false);
    assert_eq!(h.lane_titles(&lane), ["Known", "Unknown"]);
}

// ---- lanes ----

#[test]
fn lane_commands_and_counts() {
    let h = Harness::new();
    let rust = h.lane("Rust");
    let go = h.lane("Go");
    let id = h.queued("Thing", &rust, 10);
    h.queued("Other", &rust, 10);

    let lanes = h.ok(&json!({"type": "lanes"}));
    assert_eq!(lanes["lanes"][0]["name"], "Rust");
    assert_eq!(lanes["lanes"][0]["counts"]["live"], 2);
    assert_eq!(lanes["lanes"][0]["countLabel"], "2 items");
    assert_eq!(lanes["lanes"][1]["countLabel"], "Empty");
    assert_eq!(lanes["lanes"][0]["colourSlot"], 0);
    assert_eq!(lanes["lanes"][1]["colourSlot"], 1);
    assert!(lanes["lanes"][0]["colour"].is_null());
    assert_eq!(lanes["inboxCount"], 0);

    h.ok(&json!({"type": "setLaneColour", "id": rust, "colour": 6}));
    h.ok(&json!({"type": "renameLane", "id": go, "name": "Golang"}));
    h.ok(&json!({"type": "setFocus", "lane": go}));
    let lanes = h.ok(&json!({"type": "lanes"}));
    assert_eq!(lanes["lanes"][0]["colour"], 6);
    assert_eq!(lanes["lanes"][0]["colourSlot"], 6);
    assert_eq!(lanes["lanes"][1]["name"], "Golang");
    assert_eq!(lanes["lanes"][1]["isFocus"], true);
    h.ok(&json!({"type": "setFocus", "lane": null}));
    assert_eq!(
        h.ok(&json!({"type": "lanes"}))["lanes"][1]["isFocus"],
        false
    );

    let moved = h.ok(&json!({"type": "moveLane", "id": go, "direction": "up"}));
    assert_eq!(moved["changed"], true);
    assert_eq!(
        h.ok(&json!({"type": "lanes"}))["lanes"][0]["name"],
        "Golang"
    );
    let _ = h.err(&json!({"type": "setLaneColour", "id": rust, "colour": 9}));

    let removed = h.ok(&json!({"type": "removeLane", "id": rust}));
    assert_eq!(removed["count"], 2);
    assert_eq!(h.item(&id)["state"], "inbox");
    assert_eq!(h.ok(&json!({"type": "lanes"}))["inboxCount"], 2);
}

#[test]
fn library_lists_by_status_and_lane() {
    let h = Harness::new();
    let lane = h.lane("Rust");
    let a = h.queued("Active", &lane, 10);
    let b = h.queued("Finished", &lane, 10);
    h.ok(&json!({"type": "complete", "id": b}));

    let all = h.ok(&json!({"type": "library"}));
    assert_eq!(Harness::titles(&all, "items"), ["Active", "Finished"]);
    assert_eq!(all["countLine"], "2 items");
    let active = h.ok(&json!({"type": "library", "status": "active"}));
    assert_eq!(Harness::titles(&active, "items"), ["Active"]);
    assert_eq!(active["items"][0]["id"], a);
    let done = h.ok(&json!({"type": "library", "status": "done", "lane": lane}));
    assert_eq!(Harness::titles(&done, "items"), ["Finished"]);
    assert_eq!(done["items"][0]["stateLabel"], "Done");
    let none = h.ok(&json!({"type": "library", "lane": h.lane("Empty")}));
    assert_eq!(none["emptyMessage"], "Nothing matches these filters.");
}

// ---- reader, progress, search ----

fn stored_article(h: &Harness, lane: &str, title: &str, html: &str, text: &str) -> String {
    let id = ItemId::new();
    let url = format!("https://example.invalid/{id}");
    h.core
        .service
        .create_entry(
            NewEntry {
                id,
                link: Some(url.clone()),
                title: title.to_owned(),
                notes: None,
                medium: Medium::Article,
                est_minutes: None,
                section: Some(lane.parse().unwrap()),
                content: Some(ExtractionWrite {
                    source_url: url,
                    content: Content {
                        html: html.to_owned(),
                        text: text.to_owned(),
                        word_count: 12,
                    },
                    title: title.to_owned(),
                    byline: None,
                    site: Some("Example".to_owned()),
                    est_minutes: 7,
                }),
            },
            time::OffsetDateTime::now_utc(),
        )
        .unwrap();
    id.to_string()
}

#[test]
fn the_reader_opens_an_article_and_restores_progress() {
    let h = Harness::new();
    let lane = h.lane("Rust");
    let id = stored_article(
        &h,
        &lane,
        "Ownership",
        "<h2>Intro</h2><p>Borrow <em>carefully</em>.</p>",
        "Intro Borrow carefully.",
    );
    assert_eq!(h.item(&id)["state"], "queued");

    let reader = h.ok(&json!({"type": "reader", "id": id}));
    assert_eq!(
        reader["state"], "reading",
        "opening moves queued to reading"
    );
    assert_eq!(reader["hasContent"], true);
    assert_eq!(reader["restoreFraction"], 0.0);
    assert_eq!(reader["metaLine"], "Article · 7 min");
    assert_eq!(reader["endLine"], "End of article");
    assert_eq!(reader["blocks"][0]["type"], "heading");
    assert_eq!(reader["blocks"][1]["type"], "paragraph");
    assert_eq!(reader["blocks"][1]["children"][1]["type"], "emphasis");
    assert_eq!(reader["settings"]["fontSize"], "m");
    assert_eq!(reader["settings"]["fontPoints"], 17.0);

    h.ok(&json!({"type": "saveProgress", "id": id, "fraction": 0.4}));
    let again = h.ok(&json!({"type": "reader", "id": id}));
    assert_eq!(again["restoreFraction"], 0.4);
    assert_eq!(again["metaLine"], "Article · 7 min · 40% read");
    assert_eq!(h.item(&id)["progressLabel"], "40%");

    assert!(h
        .err(&json!({"type": "saveProgress", "id": id, "fraction": null}))
        .starts_with("invalid request"));
    // Non-articles do not open in the reader.
    let project = h.queued("Not an article", &lane, 5);
    assert!(h
        .err(&json!({"type": "reader", "id": project}))
        .contains("reader"));
}

#[test]
fn search_finds_stored_text_and_splits_the_snippet() {
    let h = Harness::new();
    let lane = h.lane("Rust");
    stored_article(
        &h,
        &lane,
        "Lifetimes",
        "<p>The borrow checker proves references stay valid.</p>",
        "The borrow checker proves references stay valid.",
    );
    let found = h.ok(&json!({"type": "search", "query": "borrow"}));
    assert_eq!(found["query"], "borrow");
    let first = &found["results"][0];
    assert_eq!(first["title"], "Lifetimes");
    assert_eq!(first["lane"], "Rust");
    assert_eq!(first["kind"], "Article");
    let hits: Vec<&str> = first["snippet"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|part| part["hit"] == true)
        .map(|part| part["text"].as_str().unwrap())
        .collect();
    assert_eq!(hits, ["borrow"]);
    assert!(first["snippetPlain"].as_str().unwrap().contains("[borrow]"));
    let none = h.ok(&json!({"type": "search", "query": "   "}));
    assert_eq!(none["results"].as_array().unwrap().len(), 0);
}

// ---- settings ----

#[test]
fn settings_describe_the_policy_and_persist_reader_choices() {
    let h = Harness::new();
    let settings = h.ok(&json!({"type": "settings"}));
    let phone = settings["places"]
        .as_array()
        .unwrap()
        .iter()
        .find(|place| place["place"] == "phone")
        .unwrap();
    assert_eq!(phone["label"], "Phone");
    assert_eq!(phone["kinds"], json!(["article", "book", "podcast"]));
    assert_eq!(settings["kinds"].as_array().unwrap().len(), 7);
    assert_eq!(settings["kinds"][0]["needsLink"], true);
    assert_eq!(settings["kinds"][3]["needsLink"], false);
    assert_eq!(settings["estimatePresets"][4]["label"], "2 h");
    assert_eq!(settings["snoozeOptions"][1]["label"], "Tomorrow");
    assert_eq!(settings["laneColourSlots"].as_array().unwrap().len(), 8);
    assert_eq!(settings["defaultMinutes"], 15);
    assert_eq!(
        settings["defaultMinutesOptions"],
        json!([
            {"minutes": 5, "label": "5 min"},
            {"minutes": 15, "label": "15 min"},
            {"minutes": 30, "label": "30 min"},
            {"minutes": 60, "label": "60 min"},
        ])
    );
    assert_eq!(settings["reader"]["lineWidth"], "medium");
    assert_eq!(settings["fontOptions"][2]["value"], "l");

    h.ok(&json!({"type": "setReaderSettings", "fontSize": "l", "lineWidth": "wide"}));
    let settings = h.ok(&json!({"type": "settings"}));
    assert_eq!(settings["reader"]["fontSize"], "l");
    assert_eq!(settings["reader"]["fontPoints"], 20.0);
    assert_eq!(settings["reader"]["lineWidth"], "wide");
    // A partial update keeps the other value.
    h.ok(&json!({"type": "setReaderSettings", "fontSize": "s"}));
    let settings = h.ok(&json!({"type": "settings"}));
    assert_eq!(settings["reader"]["fontSize"], "s");
    assert_eq!(settings["reader"]["lineWidth"], "wide");
}

// ---- share captures and the widget ----

fn drop_capture(h: &Harness, name: &str, body: &str) {
    let dir = h.dir.path().join("shared").join("captures");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), body).unwrap();
}

#[test]
fn ingest_takes_in_capture_files_and_deletes_them() {
    let h = Harness::new();
    // No captures folder yet is not an error.
    assert_eq!(h.ok(&json!({"type": "ingestCaptures"}))["captured"], 0);

    drop_capture(
        &h,
        "a.json",
        r#"{"url":"https://example.invalid/shared","title":"A shared page","capturedAt":"2026-12-09T08:30:00Z"}"#,
    );
    drop_capture(&h, "b.json", r#"{"url":"example.invalid/bare"}"#);
    drop_capture(&h, "c.json", r#"{"url":"https://example.invalid/shared"}"#);
    drop_capture(&h, "bad.json", "not json");
    drop_capture(&h, "mail.json", r#"{"url":"mailto:a@b.c"}"#);
    drop_capture(
        &h,
        "half.json.tmp",
        r#"{"url":"https://example.invalid/tmp"}"#,
    );

    let report = h.ok(&json!({"type": "ingestCaptures"}));
    assert_eq!(report["captured"], 2);
    assert_eq!(report["duplicates"], 1);
    assert_eq!(report["rejected"].as_array().unwrap().len(), 2);
    assert_eq!(report["retained"], 0);
    assert_eq!(report["items"].as_array().unwrap().len(), 3);

    let dir = h.dir.path().join("shared").join("captures");
    let left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(left, ["half.json.tmp"], "only the unfinished file stays");

    let inbox = h.ok(&json!({"type": "inbox"}));
    assert_eq!(inbox["count"], 2);
    let titles = Harness::titles(&inbox, "items");
    assert!(titles.contains(&"A shared page".to_owned()), "{titles:?}");
    assert!(titles.contains(&"https://example.invalid/bare".to_owned()));
}

#[test]
fn the_widget_snapshot_is_written_atomically_for_the_phone() {
    let h = Harness::new();
    let lane = h.lane("Read");
    let article = stored_article(&h, &lane, "Next up", "<p>Hello</p>", "Hello");
    h.queued("Desk only", &lane, 5);
    h.capture("https://example.invalid/inbox");

    let response = h.ok(&json!({"type": "widgetSnapshot"}));
    let path = std::path::PathBuf::from(response["path"].as_str().unwrap());
    assert_eq!(path, h.dir.path().join("shared").join("widget.json"));
    let file: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(file, response["snapshot"]);
    assert_eq!(file["version"], 1);
    assert_eq!(file["place"], "phone");
    assert_eq!(file["minutes"], 15);
    assert_eq!(file["sentence"], "15 minutes on the phone");
    assert_eq!(file["inboxCount"], 1);
    assert_eq!(file["rows"].as_array().unwrap().len(), 1);
    assert_eq!(file["rows"][0]["title"], "Next up");
    assert_eq!(file["rows"][0]["statusLabel"], "Now");
    assert_eq!(file["rows"][0]["length"], "7 min");
    assert_eq!(
        file["rows"][0]["deepLink"],
        format!("lestuds://item/{article}")
    );
    assert!(file["updatedAt"].is_string());
    assert!(!h.dir.path().join("shared").join("widget.json.tmp").exists());

    let wide = h.ok(&json!({"type": "widgetSnapshot", "minutes": 5}));
    assert_eq!(wide["snapshot"]["rows"].as_array().unwrap().len(), 0);
    assert_eq!(wide["snapshot"]["minutes"], 5);
}

// ---- the worker ----

#[test]
fn the_worker_runs_this_devices_jobs_and_calls_back() {
    let h = Harness::new();
    let lane = h.lane("Read");
    // A project has no page to fetch: the job finishes as `manual` without a network.
    let id = h.queued("Side project", &lane, 30);
    wait_for("the worker's change callback", || {
        h.changes.load(Ordering::SeqCst) > 0
    });
    let item = h.item(&id);
    assert_eq!(item["extraction"]["status"], "manual");
}

#[test]
fn an_inactive_core_starts_no_job_until_it_is_active_again() {
    let h = Harness::new();
    h.ok(&json!({"type": "setActive", "active": false}));
    let lane = h.lane("Read");
    let id = h.queued("Side project", &lane, 30);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        h.changes.load(Ordering::SeqCst),
        0,
        "a job ran in the background"
    );
    assert_ne!(h.item(&id)["extraction"]["status"], "manual");
    h.ok(&json!({"type": "setActive", "active": true}));
    wait_for("the job after the app became active", || {
        h.changes.load(Ordering::SeqCst) > 0
    });
    assert_eq!(h.item(&id)["extraction"]["status"], "manual");
}

#[test]
fn close_returns_and_no_callback_runs_afterwards() {
    let dir = tempfile::tempdir().unwrap();
    let changes = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&changes);
    let core = MobileCore::open(
        dir.path().join("home"),
        dir.path().join("shared"),
        Box::new(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        }),
    )
    .unwrap();
    core.close();
    let after = changes.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(changes.load(Ordering::SeqCst), after);
}

// ---- rows say what they link to and whether the reader can open them ----

#[test]
fn rows_carry_the_link_and_whether_the_reader_can_open_them() {
    let h = Harness::new();
    let lane = h.lane("Rust");
    let article = stored_article(&h, &lane, "Readable", "<p>Hello</p>", "Hello");
    let video = h.ok(&json!({
        "type": "addEntry", "title": "A talk", "medium": "video", "lane": lane,
        "url": "https://example.invalid/talk", "minutes": 5
    }))["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let manual = h.queued("By hand", &lane, 5);

    // The bench: a link where there is one, and the reader only for articles.
    let bench = h.ok(&json!({"type": "bench", "minutes": null, "place": "desk"}));
    let row = |id: &str| -> Value {
        bench["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(
        row(&article)["url"],
        format!("https://example.invalid/{article}")
    );
    assert_eq!(row(&article)["canRead"], true);
    assert_eq!(row(&video)["url"], "https://example.invalid/talk");
    assert_eq!(row(&video)["canRead"], false);
    assert_eq!(row(&manual)["url"], Value::Null);
    assert_eq!(row(&manual)["hasLink"], false);

    // Lists use the same rule as `actions.openReader`: an article that is queued or reading.
    let items = h.ok(&json!({"type": "laneItems", "lane": lane}));
    let list = |id: &str| -> Value {
        items["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(list(&article)["canRead"], true);
    assert_eq!(list(&video)["canRead"], false);
    for id in [&article, &video, &manual] {
        assert_eq!(
            list(id)["canRead"],
            h.item(id)["actions"]["openReader"],
            "the row and the detail agree"
        );
    }

    let found = h.ok(&json!({"type": "search", "query": "Hello"}));
    assert_eq!(found["results"][0]["id"], article.as_str());
    assert_eq!(found["results"][0]["canRead"], true);

    // Done, archived and inbox articles cannot be opened in the reader.
    h.ok(&json!({"type": "complete", "id": article}));
    let done = h.ok(&json!({"type": "library", "status": "done"}));
    assert_eq!(done["items"][0]["id"], article.as_str());
    assert_eq!(done["items"][0]["canRead"], false);
    let inbox_article = h.capture("https://example.invalid/new");
    let inbox = h.ok(&json!({"type": "inbox"}));
    let waiting = inbox["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == inbox_article.as_str())
        .unwrap();
    assert_eq!(waiting["canRead"], false);
    assert_eq!(h.item(&inbox_article)["canRead"], false);
}

// ---- the widget's default minutes ----

#[test]
fn the_default_minutes_are_kept_and_used_by_the_widget() {
    let h = Harness::new();
    let lane = h.lane("Read");
    stored_article(&h, &lane, "Next up", "<p>Hello</p>", "Hello");

    let first = h.ok(&json!({"type": "widgetSnapshot"}));
    assert_eq!(first["snapshot"]["minutes"], 15);

    h.ok(&json!({"type": "setDefaultMinutes", "minutes": 30}));
    assert_eq!(h.ok(&json!({"type": "settings"}))["defaultMinutes"], 30);
    let second = h.ok(&json!({"type": "widgetSnapshot"}));
    assert_eq!(second["snapshot"]["minutes"], 30);
    assert_eq!(second["snapshot"]["sentence"], "30 minutes on the phone");
    let file: Value = serde_json::from_slice(
        &std::fs::read(h.dir.path().join("shared").join("widget.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(file["minutes"], 30);

    // Minutes given in the request still win, and do not change the setting.
    let explicit = h.ok(&json!({"type": "widgetSnapshot", "minutes": 5}));
    assert_eq!(explicit["snapshot"]["minutes"], 5);
    assert_eq!(h.ok(&json!({"type": "settings"}))["defaultMinutes"], 30);

    // Other settings keep it, and nonsense is refused.
    h.ok(&json!({"type": "setReaderSettings", "fontSize": "l"}));
    assert_eq!(h.ok(&json!({"type": "settings"}))["defaultMinutes"], 30);
    assert!(h
        .err(&json!({"type": "setDefaultMinutes", "minutes": 0}))
        .contains("minutes"));
    assert!(h
        .err(&json!({"type": "setDefaultMinutes", "minutes": 100_000}))
        .contains("minutes"));
    assert_eq!(h.ok(&json!({"type": "settings"}))["defaultMinutes"], 30);
}
