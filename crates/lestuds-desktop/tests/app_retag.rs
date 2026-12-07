//! Right-click a row's lane or kind: `setItemLane` and `setItemMedium` through the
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

fn add(store: &Store, lane: Option<SectionId>, medium: Medium, url: Option<&str>) -> ItemId {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: url.map(str::to_owned),
            title: format!("{medium:?}"),
            medium,
            section_id: lane,
            est_minutes: Some(5),
        },
        fixed_now(),
    )
    .expect("item");
    store.insert_item(&item).expect("insert");
    item.id
}

struct Seed {
    harness: Harness,
    rust: Section,
    books: Section,
    queued: ItemId,
    inbox: ItemId,
}

fn seeded() -> Seed {
    let seed = std::sync::Mutex::new(None);
    let mut harness = harness_with(|home| {
        let store = store(home);
        let rust = add_lane(&store, "Rust");
        let books = add_lane(&store, "Books");
        let queued = add(
            &store,
            Some(rust.id),
            Medium::Video,
            Some("https://example.test/v"),
        );
        let inbox = add(&store, None, Medium::Project, None);
        *seed.lock().unwrap() = Some((rust, books, queued, inbox));
    });
    let (rust, books, queued, inbox) = seed.into_inner().unwrap().unwrap();
    harness.settle();
    Seed {
        harness,
        rust,
        books,
        queued,
        inbox,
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

#[test]
fn the_frame_carries_the_lane_ids_and_the_seven_kinds() {
    let mut s = seeded();
    let view = frame(&mut s.harness);
    let kinds = view["bench"]["kinds"].as_array().unwrap();
    assert_eq!(kinds.len(), 7);
    assert_eq!(kinds[5]["label"], "Course");
    assert_eq!(kinds[5]["medium"], "course");
    assert_eq!(kinds[6]["label"], "Podcast");
    assert_eq!(kinds[6]["medium"], "podcast");
    assert_eq!(kinds[0]["label"], "Article");
    assert_eq!(kinds[3]["medium"], "book");
    let row = bench_row(&mut s.harness, s.queued);
    assert_eq!(row["section"], json!(s.rust.id.to_string()));
    assert_eq!(row["lane"], "Rust");
    assert!(view["bench"]["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|lane| lane["id"] == json!(s.books.id.to_string())));
}

#[test]
fn choosing_another_lane_moves_the_item_and_confirms() {
    let mut s = seeded();
    let labels = s.harness.send(cmd(
        &json!({"type": "setItemLane", "id": s.queued, "section": s.books.id}),
    ));
    assert_eq!(labels, vec![JobLabel::Retag]);
    s.harness.settle();
    let row = bench_row(&mut s.harness, s.queued);
    assert_eq!(row["lane"], "Books");
    assert_eq!(row["section"], json!(s.books.id.to_string()));
    assert_eq!(notice(&mut s.harness).as_deref(), Some("Moved to Books"));
}

#[test]
fn an_inbox_item_is_not_refiled_by_the_lane_command() {
    let mut s = seeded();
    // Inbox rows are filed with the picker; the store refuses and a sentence says so.
    s.harness.send_and_settle(cmd(
        &json!({"type": "setItemLane", "id": s.inbox, "section": s.books.id}),
    ));
    assert_eq!(
        notice(&mut s.harness).as_deref(),
        Some("Only queued or reading items can change lane.")
    );
    s.harness
        .send_and_settle(cmd(&json!({"type": "navigate", "view": "inbox"})));
    let view = frame(&mut s.harness);
    assert_eq!(view["inbox"]["rows"].as_array().unwrap().len(), 1);
    assert_eq!(view["inbox"]["kinds"].as_array().unwrap().len(), 7);
}

#[test]
fn choosing_a_kind_changes_it_on_the_bench_and_in_the_inbox() {
    let mut s = seeded();
    s.harness.send_and_settle(cmd(
        &json!({"type": "setItemMedium", "id": s.queued, "medium": "project"}),
    ));
    let row = bench_row(&mut s.harness, s.queued);
    assert_eq!(row["kind"], "Project");
    assert_eq!(row["medium"], "project");
    assert_eq!(notice(&mut s.harness).as_deref(), Some("Now a Project"));

    s.harness
        .send_and_settle(cmd(&json!({"type": "navigate", "view": "inbox"})));
    s.harness.send_and_settle(cmd(
        &json!({"type": "setItemMedium", "id": s.inbox, "medium": "book"}),
    ));
    let view = frame(&mut s.harness);
    assert_eq!(view["inbox"]["rows"][0]["kind"], "Book");

    // A link-less item cannot become a video.
    s.harness.send_and_settle(cmd(
        &json!({"type": "setItemMedium", "id": s.inbox, "medium": "video"}),
    ));
    let view = frame(&mut s.harness);
    assert_eq!(view["inbox"]["rows"][0]["kind"], "Book");
    assert_eq!(
        notice(&mut s.harness).as_deref(),
        Some("An item without a link cannot be an article, paper or video.")
    );
}

#[test]
fn an_unknown_item_is_inert() {
    let mut s = seeded();
    let labels = s.harness.send(cmd(
        &json!({"type": "setItemMedium", "id": ItemId::new(), "medium": "book"}),
    ));
    assert!(labels.is_empty());
}
