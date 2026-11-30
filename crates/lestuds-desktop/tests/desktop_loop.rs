//! Acceptance for the native desktop study loop, driven through session actions.
//!
//! The test captures over loopback, extracts with the real worker and fetcher,
//! triages, ranks, reads after the server is stopped, persists progress across a
//! new controller, completes, and checks the controller's successor selection.

#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::Arc;
use std::thread;

use lestuds_core::{
    Item, ItemId, ItemState, Medium, NewItem, Place, Section, SectionId, SectionKind,
};
use lestuds_desktop::{Controller, DesktopService, View};
use lestuds_store::{InsertOutcome, Store};
use tempfile::tempdir;
use time::{Duration, OffsetDateTime};
use tiny_http::{Header, Response, Server};

const ARTICLE: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>The Bench Ranks</title>
</head>
<body>
  <article>
    <h1>The Bench Ranks</h1>
    <p>The bench ranks by the shape of the moment, not by the size of the audience.</p>
    <p>This second paragraph carries enough words to produce a sensible reading estimate.</p>
  </article>
</body>
</html>"#;

fn start_article_server() -> (String, Arc<Server>, thread::JoinHandle<()>) {
    let server = Arc::new(Server::http("127.0.0.1:0").expect("loopback server"));
    let url = format!("http://{}", server.server_addr());
    let cloned = Arc::clone(&server);
    let handle = thread::spawn(move || {
        while let Ok(request) = cloned.recv() {
            let content_type =
                Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
                    .expect("content type header");
            let _ = request
                .respond(Response::from_string(ARTICLE.to_string()).with_header(content_type));
        }
    });
    (url, server, handle)
}

fn stop_server(server: &Server, handle: thread::JoinHandle<()>) {
    server.unblock();
    handle.join().expect("server thread joins");
}

fn entry_ids(controller: &Controller) -> Vec<ItemId> {
    controller
        .bench()
        .bench
        .entries
        .iter()
        .map(|entry| entry.item_id)
        .collect()
}

fn id_for_url(controller: &Controller, suffix: &str) -> ItemId {
    controller
        .inbox()
        .iter()
        .find(|item| item.url.as_deref().is_some_and(|url| url.ends_with(suffix)))
        .map(|item| item.id)
        .expect("captured inbox item")
}

#[test]
fn capture_extract_triage_read_offline_resume_and_advance() {
    let (base, server, handle) = start_article_server();
    let first_url = format!("{base}/first");
    let second_url = format!("{base}/second");
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();

    let mut controller = Controller::open(&home).unwrap();
    assert_eq!(controller.view(), View::Bench);
    assert!(controller.bench().bench.entries.is_empty());

    controller.capture(&first_url, now).unwrap();
    controller.capture(&second_url, now).unwrap();
    assert_eq!(controller.inbox().len(), 2);
    assert!(controller.extraction_pending());
    assert!(!controller.extraction_failed());

    let report = controller.extract_pending(now).unwrap();
    assert_eq!(report.processed, 2);
    assert_eq!(report.succeeded, 2);
    assert!(!controller.extraction_pending());
    assert!(controller
        .inbox()
        .iter()
        .all(|item| item.title == "The Bench Ranks"));

    let first = id_for_url(&controller, "/first");
    let second = id_for_url(&controller, "/second");
    controller.triage(first, "Study", Some(9), now).unwrap();
    controller.triage(second, "Study", Some(9), now).unwrap();
    assert!(controller.inbox().is_empty());
    assert_eq!(controller.sections().len(), 1);

    controller.set_minutes(Some(15), now).unwrap();
    controller.set_place(Place::Desk, now).unwrap();
    controller.set_section(None, now).unwrap();
    assert_eq!(entry_ids(&controller), vec![first, second]);
    assert_eq!(controller.selected_bench_id(), Some(first));

    // Stop the fixture before any reading: opening must use stored content only.
    stop_server(&server, handle);

    controller
        .open_selected(now + Duration::seconds(1))
        .unwrap();
    assert_eq!(controller.view(), View::Reader);
    let reader = controller.reader().expect("reader open");
    assert_eq!(reader.item.id, first);
    assert!(reader.has_content);
    assert!(!reader.document.blocks.is_empty());

    controller
        .record_scroll(0.25, now + Duration::seconds(2))
        .unwrap();
    controller.tick(now + Duration::seconds(3)).unwrap();
    controller
        .record_scroll(0.60, now + Duration::seconds(4))
        .unwrap();
    controller.close_reader(now + Duration::seconds(5)).unwrap();
    assert_eq!(controller.view(), View::Bench);

    // A fresh controller over the same home must resume the last fraction and
    // still read the article with the fixture gone.
    let mut reopened = Controller::open(&home).unwrap();
    reopened.set_minutes(Some(15), now).unwrap();
    reopened.set_place(Place::Desk, now).unwrap();
    reopened.set_section(None, now).unwrap();
    assert_eq!(entry_ids(&reopened), vec![first, second]);
    assert_eq!(reopened.selected_bench_id(), Some(first));

    reopened.open_selected(now + Duration::minutes(1)).unwrap();
    let resumed = reopened.reader().expect("reopened reader");
    assert!(resumed.has_content);
    assert!(!resumed.document.blocks.is_empty());
    assert!(
        (resumed.progress - 0.60).abs() < 1e-9,
        "resumed progress {}",
        resumed.progress
    );
    reopened
        .record_scroll(0.75, now + Duration::minutes(1) + Duration::seconds(1))
        .unwrap();
    reopened
        .close_reader(now + Duration::minutes(1) + Duration::seconds(2))
        .unwrap();

    reopened
        .complete_selected(now + Duration::minutes(2))
        .unwrap();
    assert_eq!(entry_ids(&reopened), vec![second]);
    assert_eq!(reopened.selected_bench_id(), Some(second));

    let store = Store::open(&home.join("lestuds.db")).unwrap();
    assert_eq!(
        store.get_item(first).unwrap().expect("first item").state,
        ItemState::Done
    );

    // Completing the last row selects the preceding survivor, then none.
    reopened
        .complete_selected(now + Duration::minutes(3))
        .unwrap();
    assert!(reopened.bench().bench.entries.is_empty());
    assert_eq!(reopened.selected_bench_id(), None);
    assert_eq!(
        store.get_item(second).unwrap().expect("second item").state,
        ItemState::Done
    );
}

#[test]
fn editable_focus_suppresses_bench_shortcuts() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let first = queued_item("first", &section, 5, 1.0, now);
    let second = queued_item("second", &section, 5, 2.0, now);
    let third = queued_item("third", &section, 5, 3.0, now);
    for item in [&first, &second, &third] {
        store.insert_item(item).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes(Some(15), now).unwrap();
    assert_eq!(controller.selected_bench_id(), Some(first.id));
    let before_minutes = controller.moment().minutes;

    // The URL field is focused: printable shortcuts become text, nothing moves,
    // and no item changes state.
    assert!(controller.handle_key("j", true, now));
    assert!(controller.handle_key("x", true, now));
    assert!(controller.handle_key("1", true, now));
    assert_eq!(controller.selected_bench_id(), Some(first.id));
    assert_eq!(controller.moment().minutes, before_minutes);
    assert_eq!(controller.url_input(), "jx1");
    assert_eq!(
        store.get_item(first.id).unwrap().unwrap().state,
        ItemState::Queued
    );

    // GPUI reports Enter as a newline key character; it still cancels an empty edit.
    controller.cancel_url_edit();
    controller.begin_url_edit();
    assert!(controller.handle_key("\n", true, now));
    assert!(!controller.url_editing());

    controller.cancel_url_edit();
    assert!(controller.handle_key("j", false, now));
    assert_eq!(controller.selected_bench_id(), Some(second.id));
    assert!(controller.handle_key("k", false, now));
    assert_eq!(controller.selected_bench_id(), Some(first.id));

    assert!(controller.handle_key("1", false, now));
    assert_eq!(controller.moment().minutes, Some(5));

    assert!(controller.handle_key("x", false, now));
    assert_eq!(
        store.get_item(first.id).unwrap().unwrap().state,
        ItemState::Done
    );
    assert_eq!(entry_ids(&controller), vec![second.id, third.id]);
    assert_eq!(controller.selected_bench_id(), Some(second.id));

    assert!(controller.handle_key("i", false, now));
    assert_eq!(controller.view(), View::Inbox);
    assert!(controller.handle_key("escape", false, now));
    assert_eq!(controller.view(), View::Bench);
}

#[test]
fn section_filter_cycles_through_all_and_each_lane() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let first_lane = section("First", 0);
    let second_lane = section("Second", 1);
    store.insert_section(&first_lane).unwrap();
    store.insert_section(&second_lane).unwrap();
    let first = queued_item("first", &first_lane, 5, 1.0, now);
    let second_one = queued_item("second one", &second_lane, 5, 2.0, now);
    let second_two = queued_item("second two", &second_lane, 5, 3.0, now);
    for item in [&first, &second_one, &second_two] {
        store.insert_item(item).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes(Some(15), now).unwrap();
    assert_eq!(controller.selected_id(), Some(first.id));
    assert_eq!(
        entry_ids(&controller),
        vec![first.id, second_one.id, second_two.id]
    );

    controller.set_section(Some(second_lane.id), now).unwrap();
    assert_eq!(entry_ids(&controller), vec![second_one.id, second_two.id]);
    assert_eq!(controller.selected_bench_id(), Some(second_one.id));

    // `/` walks all -> First -> Second -> all.
    controller.set_section(None, now).unwrap();
    assert!(controller.handle_key("/", false, now));
    assert_eq!(controller.moment().section, Some(first_lane.id));
    assert_eq!(entry_ids(&controller), vec![first.id]);
    assert!(controller.handle_key("/", false, now));
    assert_eq!(controller.moment().section, Some(second_lane.id));
    assert_eq!(entry_ids(&controller), vec![second_one.id, second_two.id]);
    assert!(controller.handle_key("/", false, now));
    assert_eq!(controller.moment().section, None);
    assert_eq!(
        entry_ids(&controller),
        vec![first.id, second_one.id, second_two.id]
    );
}

#[test]
fn background_helpers_match_the_synchronous_actions() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let service = DesktopService::open(&home).unwrap();
    let moment = lestuds_core::Moment {
        minutes: Some(15),
        place: Place::Desk,
        section: None,
    };
    let refresh = Controller::collect(&service, &moment, now).unwrap();
    assert!(refresh.bench.bench.entries.is_empty());
    assert!(refresh.inbox.is_empty());
    assert_eq!(refresh.sections, Vec::<Section>::new());
    assert_eq!(Controller::extract_with(&service, 1).unwrap().processed, 0);
}

fn section(name: &str, position: i32) -> Section {
    Section {
        id: SectionId::new(),
        name: name.to_owned(),
        kind: SectionKind::Evergreen,
        position,
        is_focus: false,
    }
}

fn queued_item(
    title: &str,
    section: &Section,
    est_minutes: u32,
    priority: f64,
    at: OffsetDateTime,
) -> Item {
    let mut item = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: title.to_owned(),
            medium: Medium::Project,
            section_id: Some(section.id),
            est_minutes: Some(est_minutes),
        },
        at,
    )
    .unwrap();
    item.priority = priority;
    item
}

#[test]
fn capture_rejects_invalid_urls_without_losing_the_inbox() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut controller = Controller::open(&home).unwrap();
    let now = OffsetDateTime::now_utc();
    assert!(controller.capture("not a URL", now).is_err());
    assert!(controller.inbox().is_empty());
    assert!(controller.error().is_some());
    controller.clear_error();
    assert!(controller.error().is_none());
}

#[test]
fn insert_outcome_is_created_for_a_fresh_capture() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut controller = Controller::open(&home).unwrap();
    let now = OffsetDateTime::now_utc();
    assert_eq!(
        controller
            .capture("https://example.test/article", now)
            .unwrap(),
        InsertOutcome::Created
    );
}
