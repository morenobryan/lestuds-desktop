//! Acceptance for the native desktop study loop, driven through session actions.
//!
//! The tests exercise the same controller and background flows the native views
//! call: capture over loopback, bounded extraction, triage, ranking, offline
//! reading, progress debounce/close, completion and successor selection.

// Test assertions deliberately use unwrap/expect/indexing for concise failures.
#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use lestuds_api::ConfigLock;
use lestuds_core::{
    ExtractionStatus, Item, ItemId, ItemState, Medium, Moment, NewItem, Place, Section, SectionId,
    SectionKind, UuidGen,
};
use lestuds_desktop::calendar::{
    BusyInterval, CalendarAccess, CalendarError, CalendarOutcome, CalendarProvider, CalendarSave,
    Prefill,
};
use lestuds_desktop::settings::SettingsService;
use lestuds_desktop::{
    background, focus_toggle_target, medium_label, CalendarApplied, CalendarTrigger, Controller,
    DesktopError, DesktopService, DetailField, FocusChange, KeyAction, KeyModifiers, MomentSource,
    Refresh, SearchPalettePhase, View, SEARCH_PALETTE_HINTS, SNOOZE_WINDOW,
};
use lestuds_extract::WorkerReport;
use lestuds_store::config::{init, Config, ReaderFontSize, ReaderLineWidth};
use lestuds_store::{InsertOutcome, MoveDirection, MoveOutcome, Store, StoreError};
use tempfile::tempdir;
use time::{Duration, OffsetDateTime};
use tiny_http::{Header, Response, Server};
use tokio::sync::RwLock;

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

fn refresh_moment(controller: &mut Controller, now: OffsetDateTime) {
    controller.refresh(now).unwrap();
}

fn press(controller: &mut Controller, key: &str, editing: bool) -> KeyAction {
    controller.handle_key(key, editing, KeyModifiers::default(), false)
}

fn press_shift(controller: &mut Controller, key: &str) -> KeyAction {
    controller.handle_key(
        key,
        controller.url_editing(),
        KeyModifiers {
            shift: true,
            ..KeyModifiers::default()
        },
        false,
    )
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

    controller.set_minutes_manual(Some(15));
    controller.set_place(Place::Desk);
    controller.set_section(None);
    refresh_moment(&mut controller, now);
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
    reopened.set_minutes_manual(Some(15));
    reopened.set_place(Place::Desk);
    reopened.set_section(None);
    refresh_moment(&mut reopened, now);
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
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    assert_eq!(controller.selected_bench_id(), Some(first.id));
    let before_minutes = controller.moment().minutes;

    // The URL field is focused: printable shortcuts become text, nothing moves,
    // and no item changes state.
    assert_eq!(press(&mut controller, "j", true), KeyAction::None);
    assert_eq!(press(&mut controller, "x", true), KeyAction::None);
    assert_eq!(press(&mut controller, "1", true), KeyAction::None);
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
    assert_eq!(press(&mut controller, "\n", true), KeyAction::CancelUrlEdit);
    assert!(!controller.url_editing());

    controller.cancel_url_edit();
    assert_eq!(press(&mut controller, "j", false), KeyAction::None);
    assert_eq!(controller.selected_bench_id(), Some(second.id));
    assert_eq!(press(&mut controller, "k", false), KeyAction::None);
    assert_eq!(controller.selected_bench_id(), Some(first.id));

    assert_eq!(press(&mut controller, "1", false), KeyAction::RefreshMoment);
    assert_eq!(controller.moment().minutes, Some(5));
    refresh_moment(&mut controller, now);
    assert_eq!(entry_ids(&controller), vec![first.id, second.id, third.id]);

    assert_eq!(
        press(&mut controller, "x", false),
        KeyAction::CompleteSelected
    );
    controller.complete_selected(now).unwrap();
    assert_eq!(
        store.get_item(first.id).unwrap().unwrap().state,
        ItemState::Done
    );
    assert_eq!(entry_ids(&controller), vec![second.id, third.id]);
    assert_eq!(controller.selected_bench_id(), Some(second.id));

    assert_eq!(press(&mut controller, "i", false), KeyAction::None);
    assert_eq!(controller.view(), View::Inbox);
    assert_eq!(press(&mut controller, "escape", false), KeyAction::None);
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
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    assert_eq!(controller.selected_id(), Some(first.id));
    assert_eq!(
        entry_ids(&controller),
        vec![first.id, second_one.id, second_two.id]
    );

    controller.set_section(Some(second_lane.id));
    refresh_moment(&mut controller, now);
    assert_eq!(entry_ids(&controller), vec![second_one.id, second_two.id]);
    assert_eq!(controller.selected_bench_id(), Some(second_one.id));

    // `/` walks all -> First -> Second -> all.
    controller.set_section(None);
    refresh_moment(&mut controller, now);
    assert_eq!(press(&mut controller, "/", false), KeyAction::RefreshMoment);
    assert_eq!(controller.moment().section, Some(first_lane.id));
    refresh_moment(&mut controller, now);
    assert_eq!(entry_ids(&controller), vec![first.id]);
    assert_eq!(press(&mut controller, "/", false), KeyAction::RefreshMoment);
    assert_eq!(controller.moment().section, Some(second_lane.id));
    refresh_moment(&mut controller, now);
    assert_eq!(entry_ids(&controller), vec![second_one.id, second_two.id]);
    assert_eq!(press(&mut controller, "/", false), KeyAction::RefreshMoment);
    assert_eq!(controller.moment().section, None);
    refresh_moment(&mut controller, now);
    assert_eq!(
        entry_ids(&controller),
        vec![first.id, second_one.id, second_two.id]
    );
}

#[test]
fn a_stale_capture_failure_preserves_the_newer_error_and_clears_its_own_hint() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut controller = Controller::open(&home).unwrap();
    assert!(controller.begin_capture());
    assert_eq!(controller.notice(), Some("capturing…"));
    let stale = controller.begin_action();
    let newer = controller.begin_action();
    assert!(controller.report_error_generation(newer, &DesktopError::NoSelection));
    let newer_error = controller.error().map(str::to_owned);

    controller.fail_capture(stale, &DesktopError::InvalidProgress);

    assert!(
        !controller.capture_in_flight(),
        "the guard is always released"
    );
    assert_eq!(controller.error().map(str::to_owned), newer_error);
    assert_eq!(
        controller.notice(),
        None,
        "the retired capture's own phase hint is cleared"
    );
}

#[test]
fn a_stale_capture_failure_does_not_clear_a_newer_notice() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let service = DesktopService::open(&home).unwrap();
    let mut controller = Controller::open(&home).unwrap();
    assert!(controller.begin_capture());
    let stale = controller.begin_action();
    let newer = controller.begin_action();
    let (outcome, refresh) = background::capture(
        &service,
        "https://example.test/newer-notice",
        Medium::Article,
        &controller.moment(),
        now,
    )
    .unwrap();
    assert!(controller.apply_capture_commit(newer, outcome, refresh));
    assert_eq!(controller.notice(), Some("Saved"));

    controller.fail_capture(stale, &DesktopError::InvalidProgress);

    assert_eq!(
        controller.notice(),
        Some("Saved"),
        "a newer action's notice must survive the retired failure"
    );
}

#[test]
fn a_stale_capture_failure_clears_the_capture_in_progress_hint() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut controller = Controller::open(&home).unwrap();
    assert!(controller.begin_capture());
    assert!(!controller.begin_capture());
    assert_eq!(controller.notice(), Some("capture in progress…"));
    let stale = controller.begin_action();
    let newer = controller.begin_action();
    assert!(controller.report_error_generation(newer, &DesktopError::NoSelection));

    controller.fail_capture(stale, &DesktopError::InvalidProgress);

    assert_eq!(controller.notice(), None);
    assert!(controller.error().is_some());
}

#[test]
fn a_stale_capture_success_does_not_touch_the_url_or_newer_banner() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let service = DesktopService::open(&home).unwrap();
    let mut controller = Controller::open(&home).unwrap();
    assert!(controller.begin_capture());
    controller.begin_url_edit();
    controller.append_url_text("https://example.test/draft");
    let stale = controller.begin_action();
    let newer = controller.begin_action();
    assert!(controller.report_error_generation(newer, &DesktopError::NoSelection));
    let newer_error = controller.error().map(str::to_owned);
    let refresh = background::collect(&service, &controller.moment(), now).unwrap();

    assert!(
        !controller.apply_capture_commit(stale, InsertOutcome::Created, refresh),
        "the stale capture ticket must be rejected"
    );
    assert_eq!(controller.url_input(), "https://example.test/draft");
    assert!(controller.url_editing(), "the inline edit must stay open");
    assert_eq!(controller.notice(), Some("capturing…"));
    assert_eq!(controller.error().map(str::to_owned), newer_error);
}

#[test]
fn background_flows_drive_the_same_state_as_the_native_shell() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let service = DesktopService::open(&home).unwrap();
    let moment = Moment {
        minutes: Some(15),
        place: Place::Desk,
        section: None,
    };
    let url = "https://example.test/background";

    let (outcome, refresh) =
        background::capture(&service, url, Medium::Article, &moment, now).unwrap();
    assert_eq!(outcome, InsertOutcome::Created);
    assert_eq!(refresh.inbox.len(), 1);
    let id = refresh.inbox.first().expect("inbox row").id;

    let mut controller = Controller::open(&home).unwrap();
    controller.apply_capture(outcome, refresh);
    assert!(!controller.capture_in_flight());
    assert!(controller.inbox().iter().any(|item| item.id == id));
    assert!(controller.extraction_pending());

    let (_, refresh) = background::triage(&service, id, "Study", Some(9), &moment, now).unwrap();
    controller.apply_triage(refresh, id);
    assert!(controller.inbox().is_empty());
    assert_eq!(entry_ids(&controller), vec![id]);

    let (snapshot, refresh) = background::open(&service, id, &moment, now).unwrap();
    controller.apply_open(snapshot, refresh);
    assert_eq!(controller.view(), View::Reader);
    assert_eq!(controller.reader_id(), Some(id));

    controller.record_scroll(0.55, now).unwrap();
    let write = controller
        .begin_close_reader(now)
        .expect("close returns the final fraction");
    assert!((write.fraction - 0.55).abs() < f64::EPSILON);
    let refresh = background::close_reader(&service, Some(write), &moment, now).unwrap();
    controller.apply_refresh(refresh);
    assert_eq!(controller.view(), View::Bench);
    let persisted = Store::open(&home.join("lestuds.db"))
        .unwrap()
        .get_item(id)
        .unwrap()
        .unwrap()
        .progress;
    assert!((persisted - 0.55).abs() < f64::EPSILON, "{persisted}");

    let refresh = background::complete(&service, id, None, &moment, now).unwrap();
    controller.apply_complete(refresh, None);
    assert!(controller.bench().bench.entries.is_empty());
    let store = Store::open(&home.join("lestuds.db")).unwrap();
    assert_eq!(
        store.get_item(id).unwrap().expect("stored item").state,
        ItemState::Done
    );
}

#[test]
fn successor_picks_same_index_then_preceding_for_middle_and_last_rows() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let items = [
        queued_item("first", &lane, 5, 1.0, now),
        queued_item("second", &lane, 5, 2.0, now),
        queued_item("third", &lane, 5, 3.0, now),
        queued_item("fourth", &lane, 5, 4.0, now),
    ];
    for item in &items {
        store.insert_item(item).unwrap();
    }
    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    assert_eq!(
        entry_ids(&controller),
        items.iter().map(|item| item.id).collect::<Vec<_>>()
    );

    // Remove the middle row: the row now at the same index is selected.
    controller.select_bench(items[1].id);
    controller.complete_selected(now).unwrap();
    assert_eq!(
        entry_ids(&controller),
        vec![items[0].id, items[2].id, items[3].id]
    );
    assert_eq!(controller.selected_bench_id(), Some(items[2].id));

    // Remove the last row: the preceding row is selected.
    controller.select_bench(items[3].id);
    controller.complete_selected(now).unwrap();
    assert_eq!(entry_ids(&controller), vec![items[0].id, items[2].id]);
    assert_eq!(controller.selected_bench_id(), Some(items[2].id));
}

#[test]
fn inbox_successor_picks_same_index_then_preceding() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let first = inbox_item("first", "https://example.test/first", now);
    let second = inbox_item(
        "second",
        "https://example.test/second",
        now + Duration::seconds(1),
    );
    let third = inbox_item(
        "third",
        "https://example.test/third",
        now + Duration::seconds(2),
    );
    for item in [&first, &second, &third] {
        store.insert_item(item).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    let inbox = controller
        .inbox()
        .iter()
        .map(|item| item.id)
        .collect::<Vec<_>>();
    assert_eq!(inbox.len(), 3);

    // Remove the middle inbox row: same index survives.
    controller.triage(inbox[1], "Study", None, now).unwrap();
    assert_eq!(controller.selected_inbox_id(), Some(inbox[2]));

    // Remove the last inbox row: preceding row survives.
    controller.triage(inbox[2], "Study", None, now).unwrap();
    assert_eq!(controller.selected_inbox_id(), Some(inbox[0]));
    assert_eq!(controller.inbox().len(), 1);
}

#[test]
fn snooze_key_and_reader_completion_route_through_handle_key() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let first = article_queued_item("first", &lane, 5, 1.0, now);
    let second = article_queued_item("second", &lane, 5, 2.0, now);
    let third = article_queued_item("third", &lane, 5, 3.0, now);
    for item in [&first, &second, &third] {
        store.insert_item(item).unwrap();
    }
    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);

    controller.select_bench(first.id);
    assert_eq!(
        press(&mut controller, "s", false),
        KeyAction::SnoozeSelected
    );
    controller.snooze_selected(now).unwrap();
    let snoozed = store.get_item(first.id).unwrap().unwrap();
    assert_eq!(snoozed.snoozed_until, Some(now + SNOOZE_WINDOW));
    assert_eq!(entry_ids(&controller), vec![second.id, third.id]);
    assert_eq!(controller.selected_bench_id(), Some(second.id));

    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::OpenSelected
    );
    controller.open_selected(now).unwrap();
    assert_eq!(controller.view(), View::Reader);
    assert_eq!(controller.reader_id(), Some(second.id));
    assert_eq!(
        press(&mut controller, "x", false),
        KeyAction::CompleteSelected
    );
    controller.complete_selected(now).unwrap();
    assert_eq!(controller.view(), View::Bench);
    assert_eq!(
        store.get_item(second.id).unwrap().unwrap().state,
        ItemState::Done
    );
    assert_eq!(entry_ids(&controller), vec![third.id]);
    assert_eq!(controller.selected_bench_id(), Some(third.id));
}

#[test]
fn scroll_debounce_waits_five_hundred_ms_and_close_flushes() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let item = article_queued_item("debounced", &lane, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.select_bench(item.id);
    controller.open_selected(now).unwrap();
    let recorded = now + Duration::seconds(1);
    controller.record_scroll(0.40, recorded).unwrap();

    controller
        .tick(recorded + Duration::milliseconds(499))
        .unwrap();
    assert!(
        Store::open(&home.join("lestuds.db"))
            .unwrap()
            .get_item(item.id)
            .unwrap()
            .unwrap()
            .progress
            .abs()
            < f64::EPSILON,
        "no write before the debounce"
    );
    assert!(controller
        .take_tick_write(recorded + Duration::milliseconds(499))
        .is_none());

    controller
        .tick(recorded + Duration::milliseconds(500))
        .unwrap();
    let persisted = Store::open(&home.join("lestuds.db"))
        .unwrap()
        .get_item(item.id)
        .unwrap()
        .unwrap()
        .progress;
    assert!((persisted - 0.40).abs() < f64::EPSILON, "{persisted}");

    // A newer record that never reaches its debounce is still flushed on close.
    controller
        .record_scroll(0.85, now + Duration::seconds(2))
        .unwrap();
    controller.close_reader(now + Duration::seconds(3)).unwrap();
    let closed = Store::open(&home.join("lestuds.db"))
        .unwrap()
        .get_item(item.id)
        .unwrap()
        .unwrap()
        .progress;
    assert!((closed - 0.85).abs() < f64::EPSILON, "{closed}");
}

#[test]
fn capture_guard_blocks_duplicates_and_success_clears_errors() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut controller = Controller::open(&home).unwrap();
    let now = OffsetDateTime::now_utc();

    assert!(controller.capture("not a URL", now).is_err());
    assert!(controller.error().is_some());

    assert!(controller.begin_capture());
    assert!(controller.capture_in_flight());
    assert_eq!(controller.notice(), Some("capturing…"));
    assert!(!controller.begin_capture(), "a second submit is ignored");
    assert!(controller
        .notice()
        .is_some_and(|notice| notice.contains("capture in progress")));
    let ticket = controller.begin_action();
    controller.fail_capture(ticket, &DesktopError::NoSelection);
    assert!(!controller.capture_in_flight());
    assert!(controller.error().is_some());
    controller.clear_error();

    controller
        .capture("https://example.test/ok", now)
        .expect("fresh capture");
    assert!(controller.error().is_none());
    assert_eq!(controller.inbox().len(), 1);
    assert_eq!(controller.notice(), Some("Saved"));
    assert!(controller.extraction_pending());
    assert!(
        controller.begin_capture(),
        "pending extraction does not block a new capture"
    );
    let ticket = controller.begin_action();
    controller.fail_capture(ticket, &DesktopError::NoSelection);

    controller
        .capture("https://example.test/ok", now)
        .expect("duplicate capture");
    assert_eq!(controller.notice(), Some("Already in your Inbox"));
}

#[test]
fn repeated_complete_and_snooze_are_noops_while_in_flight() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let first = queued_item("first", &lane, 5, 1.0, now);
    let second = queued_item("second", &lane, 5, 2.0, now);
    for item in [&first, &second] {
        store.insert_item(item).unwrap();
    }
    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);

    controller.select_bench(first.id);
    assert!(controller.begin_item_action(first.id));
    controller.complete_selected(now).unwrap();
    assert_eq!(
        store.get_item(first.id).unwrap().unwrap().state,
        ItemState::Queued
    );
    assert!(controller.error().is_none());
    assert!(entry_ids(&controller).contains(&first.id));
    controller.finish_item_action(first.id);
    controller.complete_selected(now).unwrap();
    assert_eq!(
        store.get_item(first.id).unwrap().unwrap().state,
        ItemState::Done
    );
    assert!(controller.error().is_none());

    controller.select_bench(second.id);
    assert!(controller.begin_item_action(second.id));
    controller.snooze_selected(now).unwrap();
    assert_eq!(
        store.get_item(second.id).unwrap().unwrap().snoozed_until,
        None
    );
    assert!(controller.error().is_none());
    controller.finish_item_action(second.id);
    controller.snooze_selected(now).unwrap();
    assert_eq!(
        store.get_item(second.id).unwrap().unwrap().snoozed_until,
        Some(now + SNOOZE_WINDOW)
    );
    assert!(controller.error().is_none());
}

#[test]
fn extraction_outcomes_set_banners_and_keep_refresh_errors() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let service = DesktopService::open(&home).unwrap();
    let moment = Moment {
        minutes: Some(15),
        place: Place::Desk,
        section: None,
    };
    let (_outcome, refresh) = background::capture(
        &service,
        "https://example.test/pending",
        Medium::Article,
        &moment,
        now,
    )
    .unwrap();
    let mut controller = Controller::open(&home).unwrap();

    let ticket = controller.begin_extraction();
    controller.apply_extraction_result(
        ticket,
        &Ok(WorkerReport {
            processed: 1,
            retried: 1,
            ..WorkerReport::default()
        }),
        Ok(refresh.clone()),
    );
    assert!(controller
        .notice()
        .is_some_and(|notice| notice.contains("Retrying")));
    assert!(controller.error().is_none());

    let ticket = controller.begin_extraction();
    controller.apply_extraction_result(
        ticket,
        &Ok(WorkerReport {
            processed: 1,
            dead: 1,
            ..WorkerReport::default()
        }),
        Ok(refresh),
    );
    assert!(controller
        .notice()
        .is_some_and(|notice| notice.contains("Couldn't fetch")));

    // A refresh failure is reported and a successful worker result in the same
    // call must not clear it.
    controller.clear_error();
    let ticket = controller.begin_extraction();
    controller.apply_extraction_result(
        ticket,
        &Ok(WorkerReport::default()),
        Err(DesktopError::NoSelection),
    );
    assert!(controller
        .error()
        .is_some_and(|error| error.contains("no item is selected")));
}

#[test]
fn stale_refresh_generation_is_discarded() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let five = queued_item("five", &lane, 5, 1.0, now);
    let thirty = queued_item("thirty", &lane, 30, 2.0, now);
    for item in [&five, &thirty] {
        store.insert_item(item).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    let old_moment = controller.moment();
    let old_generation = controller.begin_refresh();
    controller.set_minutes_manual(Some(30));
    let new_generation = controller.begin_refresh();

    let service = DesktopService::open(&home).unwrap();
    let stale = background::collect(&service, &old_moment, now).unwrap();
    assert!(!controller.apply_refresh_generation(old_generation, stale));
    assert_eq!(entry_ids(&controller), vec![five.id]);

    let fresh = background::collect(&service, &controller.moment(), now).unwrap();
    assert!(controller.apply_refresh_generation(new_generation, fresh));
    assert_eq!(entry_ids(&controller), vec![five.id, thirty.id]);
}

#[test]
fn modified_and_repeated_destructive_keys_are_inert() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let first = queued_item("first", &lane, 5, 1.0, now);
    let second = queued_item("second", &lane, 5, 2.0, now);
    for item in [&first, &second] {
        store.insert_item(item).unwrap();
    }
    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    controller.select_bench(first.id);

    let command = KeyModifiers {
        command: true,
        ..KeyModifiers::default()
    };
    let alt = KeyModifiers {
        alt: true,
        ..KeyModifiers::default()
    };
    assert_eq!(
        controller.handle_key("x", false, command, false),
        KeyAction::None
    );
    assert_eq!(
        controller.handle_key("s", false, alt, false),
        KeyAction::None
    );
    assert_eq!(
        controller.handle_key("1", false, command, false),
        KeyAction::None
    );
    assert_eq!(controller.moment().minutes, Some(15));
    assert_eq!(
        store.get_item(first.id).unwrap().unwrap().state,
        ItemState::Queued
    );
    assert_eq!(
        store.get_item(first.id).unwrap().unwrap().snoozed_until,
        None
    );

    assert_eq!(
        controller.handle_key("x", false, KeyModifiers::default(), true),
        KeyAction::None
    );
    assert_eq!(
        controller.handle_key("s", false, KeyModifiers::default(), true),
        KeyAction::None
    );
    assert_eq!(
        store.get_item(first.id).unwrap().unwrap().state,
        ItemState::Queued
    );
    assert_eq!(
        store.get_item(first.id).unwrap().unwrap().snoozed_until,
        None
    );

    assert_eq!(
        press(&mut controller, "x", false),
        KeyAction::CompleteSelected
    );
    controller.complete_selected(now).unwrap();
    assert_eq!(
        store.get_item(first.id).unwrap().unwrap().state,
        ItemState::Done
    );

    controller.select_bench(second.id);
    assert_eq!(
        press(&mut controller, "s", false),
        KeyAction::SnoozeSelected
    );
    controller.snooze_selected(now).unwrap();
    assert_eq!(
        store.get_item(second.id).unwrap().unwrap().snoozed_until,
        Some(now + SNOOZE_WINDOW)
    );
}

#[test]
fn pasted_url_text_is_appended_and_modified_chars_stay_inert() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut controller = Controller::open(&home).unwrap();
    controller.begin_url_edit();
    controller.append_url_text("https://example.test/\narticle");
    assert_eq!(controller.url_input(), "https://example.test/article");

    let command = KeyModifiers {
        command: true,
        ..KeyModifiers::default()
    };
    let before = controller.url_input().to_owned();
    assert_eq!(
        controller.handle_key("v", true, command, false),
        KeyAction::None
    );
    assert_eq!(controller.url_input(), before);
}

#[test]
fn double_open_and_double_triage_are_noops_while_in_flight() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let article = article_queued_item("article", &lane, 5, 1.0, now);
    store.insert_item(&article).unwrap();
    let inbox = inbox_item("inbox", "https://example.test/inbox", now);
    store.insert_item(&inbox).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    controller.select_bench(article.id);

    assert!(controller.begin_item_action(article.id));
    controller.open_selected(now).unwrap();
    assert_eq!(controller.view(), View::Bench);
    controller.finish_item_action(article.id);
    controller.open_selected(now).unwrap();
    assert_eq!(controller.view(), View::Reader);
    controller.close_reader(now).unwrap();

    assert!(controller.begin_item_action(inbox.id));
    controller.triage(inbox.id, "Study", None, now).unwrap();
    assert!(controller.inbox().iter().any(|item| item.id == inbox.id));
    controller.finish_item_action(inbox.id);
    controller.triage(inbox.id, "Study", None, now).unwrap();
    assert!(!controller.inbox().iter().any(|item| item.id == inbox.id));
}

#[test]
fn progress_writes_are_single_flight_and_close_emits_the_newest() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let item = article_queued_item("progress", &lane, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.select_bench(item.id);
    controller.open_selected(now).unwrap();
    controller
        .record_scroll(0.40, now + Duration::seconds(1))
        .unwrap();
    let first = controller
        .take_tick_write(now + Duration::seconds(2))
        .expect("first write");
    assert!((first.fraction - 0.40).abs() < f64::EPSILON);

    controller
        .record_scroll(0.80, now + Duration::seconds(3))
        .unwrap();
    assert!(
        controller
            .take_tick_write(now + Duration::seconds(4))
            .is_none(),
        "no second write while one is in flight"
    );

    let next = controller
        .confirm_progress(&first, now + Duration::seconds(5))
        .expect("next newer value");
    assert!((next.fraction - 0.80).abs() < f64::EPSILON);
    assert!(controller
        .confirm_progress(&next, now + Duration::seconds(6))
        .is_none());
    assert!(
        controller
            .confirm_progress(&first, now + Duration::seconds(7))
            .is_none(),
        "stale confirm is discarded"
    );

    // Close while the first write is still in flight: the buffer is retained and
    // the confirmation emits the newer value.
    controller
        .record_scroll(0.25, now + Duration::seconds(8))
        .unwrap();
    let inflight = controller
        .take_tick_write(now + Duration::seconds(9))
        .expect("inflight write");
    controller
        .record_scroll(0.90, now + Duration::seconds(10))
        .unwrap();
    assert!(controller
        .begin_close_reader_to(View::Inbox, now + Duration::seconds(11))
        .is_none());
    assert_eq!(controller.view(), View::Inbox);
    let newest = controller
        .confirm_progress(&inflight, now + Duration::seconds(12))
        .expect("newer value after close");
    assert!((newest.fraction - 0.90).abs() < f64::EPSILON);
    let refresh = background::close_reader(
        &DesktopService::open(&home).unwrap(),
        Some(newest),
        &controller.moment(),
        now + Duration::seconds(13),
    )
    .unwrap();
    controller.apply_refresh(refresh);
    let persisted = Store::open(&home.join("lestuds.db"))
        .unwrap()
        .get_item(item.id)
        .unwrap()
        .unwrap()
        .progress;
    assert!((persisted - 0.90).abs() < f64::EPSILON, "{persisted}");
}

#[test]
fn every_reader_exit_target_flushes_the_latest_fraction() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let item = article_queued_item("exit", &lane, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    for (target, fraction) in [(View::Bench, 0.35), (View::Inbox, 0.70)] {
        let mut controller = Controller::open(&home).unwrap();
        controller.select_bench(item.id);
        controller.open_selected(now).unwrap();
        controller.record_scroll(fraction, now).unwrap();
        if target == View::Inbox {
            assert_eq!(
                press(&mut controller, "i", false),
                KeyAction::CloseReaderToInbox
            );
        } else {
            assert_eq!(
                press(&mut controller, "escape", false),
                KeyAction::CloseReader
            );
        }
        let write = controller
            .begin_close_reader_to(target, now)
            .expect("exit write");
        let refresh = background::close_reader(
            &DesktopService::open(&home).unwrap(),
            Some(write),
            &controller.moment(),
            now,
        )
        .unwrap();
        let ticket = controller.begin_action();
        assert!(
            controller.apply_close_reader_commit(ticket, refresh, target),
            "the close-reader action snapshot must apply"
        );
        assert_eq!(controller.view(), target);
        let persisted = Store::open(&home.join("lestuds.db"))
            .unwrap()
            .get_item(item.id)
            .unwrap()
            .unwrap()
            .progress;
        assert!((persisted - fraction).abs() < f64::EPSILON, "{persisted}");
    }
}

#[test]
fn an_event_refresh_does_not_invalidate_an_in_flight_action() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let item = queued_item("action", &lane, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    let service = DesktopService::open(&home).unwrap();

    // The action starts, then an event-driven refresh begins and captures the
    // pre-action snapshot. The action completing must still be applied.
    let action_generation = controller.begin_action();
    let event_generation = controller.begin_refresh();
    let stale_event_snapshot = background::collect(&service, &controller.moment(), now).unwrap();

    let action_refresh =
        background::complete(&service, item.id, None, &controller.moment(), now).unwrap();
    assert!(
        controller.apply_complete_commit(action_generation, action_refresh, Some(0)),
        "an event refresh generation must not discard the action snapshot"
    );
    assert!(entry_ids(&controller).is_empty());
    assert_eq!(
        controller.bench_item_state(item.id),
        None,
        "the completed item is gone from the bench"
    );

    // A late event snapshot from before the completion must not resurrect it.
    assert!(!controller.apply_refresh_generation(event_generation, stale_event_snapshot));
    assert!(entry_ids(&controller).is_empty());
}

#[test]
fn a_newer_action_retires_an_older_action_snapshot() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let first = queued_item("first", &lane, 5, 1.0, now);
    let second = queued_item("second", &lane, 5, 2.0, now);
    for item in [&first, &second] {
        store.insert_item(item).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    let service = DesktopService::open(&home).unwrap();
    let older = controller.begin_action();
    let older_refresh =
        background::complete(&service, first.id, None, &controller.moment(), now).unwrap();
    let newer = controller.begin_action();
    let newer_refresh =
        background::complete(&service, second.id, None, &controller.moment(), now).unwrap();

    assert!(controller.apply_complete_commit(newer, newer_refresh, Some(0)));
    assert!(
        !controller.apply_complete_commit(older, older_refresh, Some(0)),
        "starting a newer action must retire the older ticket"
    );
    assert_eq!(
        controller.bench_item_state(second.id),
        None,
        "the retired older snapshot must not resurrect the second item"
    );
    assert_eq!(
        controller.bench_item_state(first.id),
        None,
        "both completions are reflected by the newer snapshot"
    );
}

#[test]
fn an_older_extraction_snapshot_cannot_reverse_a_newer_completion() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let item = queued_item("extract", &lane, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    let service = DesktopService::open(&home).unwrap();
    let extraction = controller.begin_extraction();
    let extraction_snapshot = background::collect(&service, &controller.moment(), now).unwrap();
    let completion = controller.begin_action();
    let completion_refresh =
        background::complete(&service, item.id, None, &controller.moment(), now).unwrap();
    assert!(controller.apply_complete_commit(completion, completion_refresh, Some(0)));

    assert!(
        !controller.apply_extraction_result(
            extraction,
            &Ok(WorkerReport::default()),
            Ok(extraction_snapshot),
        ),
        "an extraction snapshot collected before the completion must be retired"
    );
    assert_eq!(controller.bench_item_state(item.id), None);
}

#[test]
fn an_extraction_result_does_not_retire_a_user_action() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let item = queued_item("race", &lane, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    let service = DesktopService::open(&home).unwrap();
    let extraction = controller.begin_extraction();
    let extraction_snapshot = background::collect(&service, &controller.moment(), now).unwrap();
    let action = controller.begin_action();
    let action_refresh =
        background::complete(&service, item.id, None, &controller.moment(), now).unwrap();

    // The extraction result lands first but must not consume the user's ticket.
    assert!(controller.apply_extraction_result(
        extraction,
        &Ok(WorkerReport::default()),
        Ok(extraction_snapshot),
    ));
    assert!(
        controller.apply_complete_commit(action, action_refresh, Some(0)),
        "the in-flight user action must still win after an extraction result"
    );
    assert_eq!(controller.bench_item_state(item.id), None);
}

#[test]
fn a_retired_extraction_does_not_overwrite_a_newer_action_notice() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let service = DesktopService::open(&home).unwrap();
    let mut controller = Controller::open(&home).unwrap();
    let extraction = controller.begin_extraction();

    let action = controller.begin_action();
    let (outcome, refresh) = background::capture(
        &service,
        "https://example.test/notice",
        Medium::Article,
        &controller.moment(),
        now,
    )
    .unwrap();
    assert!(controller.apply_capture_commit(action, outcome, refresh));
    assert_eq!(controller.notice(), Some("Saved"));

    let stale_report = Ok(WorkerReport {
        processed: 1,
        dead: 1,
        ..WorkerReport::default()
    });
    let stale_refresh = background::collect(&service, &controller.moment(), now).unwrap();
    assert!(!controller.apply_extraction_result(extraction, &stale_report, Ok(stale_refresh),));
    assert_eq!(
        controller.notice(),
        Some("Saved"),
        "a retired extraction must not overwrite the newer action notice"
    );
}

#[test]
fn a_fresh_extraction_snapshot_wins_over_an_event_refresh_begun_mid_pass() {
    let (base, server, handle) = start_article_server();
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut controller = Controller::open(&home).unwrap();
    controller
        .capture(&format!("{base}/mid-pass"), now)
        .expect("capture");
    let item = controller.inbox().first().expect("inbox item").id;
    let extraction = controller.begin_extraction();

    // An event refresh begins while extraction is running and captures the
    // still-pending state.
    let event_generation = controller.begin_refresh();
    let service = DesktopService::open(&home).unwrap();
    let event_snapshot = background::collect(&service, &controller.moment(), now).unwrap();
    assert!(controller.apply_refresh_generation(event_generation, event_snapshot));
    assert_eq!(
        controller.inbox_extraction(item).map(|view| view.status),
        Some(ExtractionStatus::Pending)
    );

    // The extraction snapshot was collected after the event refresh, so it must
    // win and show the completed pass.
    let report = background::extract_worker(&service, 1).expect("extract");
    let extraction_snapshot = background::collect(&service, &controller.moment(), now).unwrap();
    assert!(controller.apply_extraction_result(extraction, &Ok(report), Ok(extraction_snapshot),));
    assert_eq!(
        controller.inbox_extraction(item).map(|view| view.status),
        Some(ExtractionStatus::Ok)
    );
    assert_eq!(
        controller
            .inbox()
            .first()
            .map(|item| item.extraction_status),
        Some(ExtractionStatus::Ok)
    );
    assert!(
        !controller
            .notice()
            .is_some_and(|notice| notice.contains("extraction")),
        "the successful pass must not leave a stale extraction notice"
    );
    stop_server(&server, handle);
}

#[test]
fn an_extraction_snapshot_is_rejected_after_a_filter_change() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut controller = Controller::open(&home).unwrap();
    let service = DesktopService::open(&home).unwrap();
    let extraction = controller.begin_extraction();
    controller.set_minutes_manual(Some(30));
    let snapshot = background::collect(&service, &controller.moment(), now).unwrap();

    assert!(
        !controller
            .apply_extraction_result(extraction, &Ok(WorkerReport::default()), Ok(snapshot),),
        "an extraction snapshot from before a filter change must be rejected"
    );
}

#[test]
fn a_newer_extraction_pass_retires_an_older_one() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let service = DesktopService::open(&home).unwrap();
    let mut controller = Controller::open(&home).unwrap();
    let snapshot = background::collect(&service, &controller.moment(), now).unwrap();
    let older = controller.begin_extraction();
    let newer = controller.begin_extraction();
    let stale_report = Ok(WorkerReport {
        processed: 1,
        dead: 1,
        ..WorkerReport::default()
    });

    assert!(
        !controller.apply_extraction_result(older, &stale_report, Ok(snapshot.clone())),
        "the older pass must be retired"
    );
    assert!(
        controller.extraction_running(),
        "a retired pass must not clear the newer running indicator"
    );
    assert!(controller.notice().is_none());

    assert!(controller.apply_extraction_result(
        newer,
        &Ok(WorkerReport::default()),
        Ok(snapshot.clone()),
    ));
    assert!(!controller.extraction_running());
    assert!(controller.notice().is_none());

    assert!(
        !controller.apply_extraction_result(older, &stale_report, Ok(snapshot)),
        "the retired pass must stay retired after the newer pass applies"
    );
    assert!(
        controller.notice().is_none(),
        "a retired failed pass must not publish its failure notice"
    );
}

#[test]
fn a_failed_background_refresh_does_not_clear_the_extraction_indicator() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut controller = Controller::open(&home).unwrap();
    let _extraction = controller.begin_extraction();
    assert!(controller.extraction_running());

    controller.report_background_error(&DesktopError::NoSelection);
    assert!(
        controller.extraction_running(),
        "only the extraction ticket owner may clear the running indicator"
    );
    assert_eq!(controller.error(), Some("no item is selected"));
}

#[test]
fn a_filter_retired_extraction_still_clears_the_running_indicator() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let service = DesktopService::open(&home).unwrap();
    let mut controller = Controller::open(&home).unwrap();
    let extraction = controller.begin_extraction();
    controller.set_minutes_manual(Some(30));
    let snapshot = background::collect(&service, &controller.moment(), now).unwrap();

    assert!(!controller.apply_extraction_result(
        extraction,
        &Ok(WorkerReport::default()),
        Ok(snapshot),
    ));
    assert!(
        !controller.extraction_running(),
        "the newest pass must clear the running indicator even when its snapshot is retired"
    );
}

#[test]
fn an_action_retired_extraction_still_clears_the_running_indicator() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let service = DesktopService::open(&home).unwrap();
    let mut controller = Controller::open(&home).unwrap();
    let extraction = controller.begin_extraction();
    let action = controller.begin_action();
    let snapshot = background::collect(&service, &controller.moment(), now).unwrap();
    assert!(controller.apply_capture_commit(action, InsertOutcome::Created, snapshot));

    let stale = background::collect(&service, &controller.moment(), now).unwrap();
    assert!(
        !controller.apply_extraction_result(extraction, &Ok(WorkerReport::default()), Ok(stale)),
        "a committed action retires the extraction result"
    );
    assert!(
        !controller.extraction_running(),
        "the newest pass must clear the running indicator even when an action retired it"
    );
}

#[test]
fn a_filter_retired_setup_failure_still_clears_the_running_indicator() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut controller = Controller::open(&home).unwrap();
    let extraction = controller.begin_extraction();
    controller.set_minutes_manual(Some(30));

    assert!(!controller.report_extraction_error(extraction, &DesktopError::NoSelection));
    assert!(!controller.extraction_running());
    assert!(
        controller.error().is_none(),
        "a retired pass must not publish an error banner"
    );
}

#[test]
fn an_event_refresh_after_a_failed_extraction_refresh_still_applies() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let service = DesktopService::open(&home).unwrap();
    let mut controller = Controller::open(&home).unwrap();
    let extraction = controller.begin_extraction();
    let event_generation = controller.begin_refresh();

    assert!(controller.apply_extraction_result(
        extraction,
        &Ok(WorkerReport::default()),
        Err(DesktopError::NoSelection),
    ));
    assert_eq!(
        controller.refresh_generation(),
        event_generation,
        "a failed extraction refresh must not retire a concurrent event refresh"
    );
    // The event snapshot is collected after the extraction refresh failed and
    // must still be allowed to apply.
    let event_snapshot = background::collect(&service, &controller.moment(), now).unwrap();
    assert!(controller.apply_refresh_generation(event_generation, event_snapshot));
}

#[test]
fn a_stale_extraction_setup_failure_keeps_the_newer_running_state() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut controller = Controller::open(&home).unwrap();
    let stale = controller.begin_extraction();
    let newer = controller.begin_extraction();

    assert!(!controller.report_extraction_error(stale, &DesktopError::NoSelection));
    assert!(controller.extraction_running());
    assert!(controller.error().is_none());

    assert!(controller.report_extraction_error(newer, &DesktopError::NoSelection));
    assert!(!controller.extraction_running());
    assert!(controller.error().is_some());
}

#[test]
fn a_background_refresh_after_an_accepted_action_applies_normally() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let first = queued_item("first", &lane, 5, 1.0, now);
    let second = queued_item("second", &lane, 5, 2.0, now);
    for item in [&first, &second] {
        store.insert_item(item).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    let service = DesktopService::open(&home).unwrap();
    let action = controller.begin_action();
    let action_refresh =
        background::complete(&service, first.id, None, &controller.moment(), now).unwrap();
    assert!(controller.apply_complete_commit(action, action_refresh, Some(0)));

    // A refresh that begins after the action commits reads the new state and
    // may apply normally.
    let generation = controller.begin_refresh();
    let snapshot = background::collect(&service, &controller.moment(), now).unwrap();
    assert!(controller.apply_refresh_generation(generation, snapshot));
    assert_eq!(
        controller.bench_item_state(second.id),
        Some(ItemState::Queued)
    );
    assert_eq!(controller.bench_item_state(first.id), None);
}

#[test]
fn a_stale_action_error_cannot_overwrite_a_newer_success() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let item = queued_item("error", &lane, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    let service = DesktopService::open(&home).unwrap();
    let stale = controller.begin_action();
    let newer = controller.begin_action();
    let refresh = background::complete(&service, item.id, None, &controller.moment(), now).unwrap();
    assert!(controller.apply_complete_commit(newer, refresh, Some(0)));
    controller.clear_error();

    assert!(!controller.report_error_generation(stale, &DesktopError::NoSelection));
    assert!(controller.error().is_none());
}

#[test]
fn stale_action_snapshot_is_discarded_only_after_a_moment_change() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let item = queued_item("action", &lane, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(5));
    let action_generation = controller.begin_action();
    // No refresh starts between the ticket and the commit: only the filter
    // generation can reject this snapshot. A commit that compared the refresh
    // generation instead would incorrectly accept it.
    controller.set_minutes_manual(Some(30));

    let service = DesktopService::open(&home).unwrap();
    let snapshot = background::collect(&service, &controller.moment(), now).unwrap();
    assert!(
        !controller.apply_complete_commit(action_generation, snapshot, Some(0)),
        "an action snapshot collected before a filter change must be rejected"
    );
}

#[test]
fn failed_extraction_can_be_rearmed_on_extract() {
    use lestuds_store::{JobKind, DEAD_RUN_AFTER};
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let inbox = inbox_item("dead", "https://example.test/dead", now);
    store.insert_item(&inbox).unwrap();
    let job = store.enqueue_job(JobKind::Extract, inbox.id, now).unwrap();
    store.fail_job(job, "boom", now, 1).unwrap();
    assert_eq!(
        store.get_item(inbox.id).unwrap().unwrap().extraction_status,
        lestuds_core::ExtractionStatus::Failed
    );
    assert_eq!(
        store
            .with_reader(|conn| conn.query_row(
                "SELECT run_after FROM jobs WHERE item_id = ?1",
                [inbox.id.to_string()],
                |row| row.get::<_, String>(0)
            ))
            .unwrap(),
        DEAD_RUN_AFTER
    );

    let service = DesktopService::open(&home).unwrap();
    assert_eq!(service.rearm_failed_extractions(now).unwrap(), 1);
    let (status, retrying) = store.extraction_state(inbox.id).unwrap();
    assert_eq!(status, lestuds_core::ExtractionStatus::Pending);
    assert!(!retrying);
    let claimed = store.claim_job(now).unwrap().expect("fresh job");
    assert_eq!(claimed.item_id, Some(inbox.id));

    // Controller::open no longer re-arms on the core thread; the app's startup job does.
    store.fail_job(claimed.id, "boom again", now, 1).unwrap();
    let controller = Controller::open(&home).unwrap();
    assert_eq!(
        controller
            .inbox_extraction(inbox.id)
            .expect("inbox status")
            .status,
        lestuds_core::ExtractionStatus::Failed
    );
}

#[test]
fn focus_set_and_clear_refresh_the_bench_and_header() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let first_lane = section("Study", 0);
    let second_lane = section("Read", 1);
    store.insert_section(&first_lane).unwrap();
    store.insert_section(&second_lane).unwrap();
    let first = queued_item("first", &first_lane, 5, 1.0, now);
    let second = queued_item("second", &second_lane, 5, 1.0, now);
    store.insert_item(&first).unwrap();
    store.insert_item(&second).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    assert!(controller.focus_section().is_none());
    assert_eq!(controller.selected_bench_id(), Some(first.id));

    assert_eq!(press(&mut controller, "f", false), KeyAction::ToggleFocus);
    assert!(
        controller.focus_section().is_none(),
        "the key only requests work"
    );
    controller.toggle_focus(now).unwrap();
    assert_eq!(
        controller
            .focus_section()
            .map(|section| section.name.as_str()),
        Some("Study")
    );
    assert_eq!(
        controller
            .sections()
            .iter()
            .filter(|section| section.is_focus)
            .count(),
        1
    );

    controller.set_focus(Some(second_lane.id), now).unwrap();
    assert_eq!(
        controller
            .focus_section()
            .map(|section| section.name.as_str()),
        Some("Read")
    );
    assert_eq!(entry_ids(&controller).first(), Some(&second.id));
    assert!(controller.error().is_none());

    controller.set_focus(None, now).unwrap();
    assert!(controller.focus_section().is_none());
    assert!(controller
        .sections()
        .iter()
        .all(|section| !section.is_focus));
    assert!(controller.error().is_none());
}

#[test]
fn shift_j_and_k_reorder_the_selected_queued_item_and_keep_selection() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let first = queued_item("first", &lane, 5, 1.0, now);
    let second = queued_item("second", &lane, 5, 2.0, now);
    let third = queued_item("third", &lane, 5, 3.0, now);
    for item in [&first, &second, &third] {
        store.insert_item(item).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    assert_eq!(controller.selected_bench_id(), Some(first.id));

    assert_eq!(
        press_shift(&mut controller, "J"),
        KeyAction::MoveSelected(MoveDirection::Down)
    );
    assert_eq!(
        entry_ids(&controller),
        vec![first.id, second.id, third.id],
        "the key press must not reorder on the render thread"
    );
    assert_eq!(
        controller.move_selected(MoveDirection::Down, now).unwrap(),
        MoveOutcome::Moved
    );
    assert_eq!(entry_ids(&controller), vec![second.id, first.id, third.id]);
    assert_eq!(controller.selected_bench_id(), Some(first.id));
    assert!(controller.notice().is_none());
    assert!(controller.error().is_none());

    assert_eq!(
        press_shift(&mut controller, "K"),
        KeyAction::MoveSelected(MoveDirection::Up)
    );
    controller.move_selected(MoveDirection::Up, now).unwrap();
    assert_eq!(entry_ids(&controller), vec![first.id, second.id, third.id]);
    assert_eq!(controller.selected_bench_id(), Some(first.id));
}

#[test]
fn reorder_edges_and_group_boundaries_show_a_notice_without_an_error() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let first = queued_item("first", &lane, 5, 1.0, now);
    let second = queued_item("second", &lane, 5, 2.0, now);
    let mut unknown = queued_item("unknown", &lane, 5, 3.0, now);
    unknown.est_minutes = None;
    for item in [&first, &second, &unknown] {
        store.insert_item(item).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    assert_eq!(
        entry_ids(&controller),
        vec![first.id, second.id, unknown.id]
    );

    controller.select_bench(first.id);
    assert_eq!(
        controller.move_selected(MoveDirection::Up, now).unwrap(),
        MoveOutcome::AtLaneEdge
    );
    assert!(controller
        .notice()
        .is_some_and(|notice| notice.to_lowercase().contains("edge")));
    assert!(controller.error().is_none());
    assert_eq!(
        entry_ids(&controller),
        vec![first.id, second.id, unknown.id]
    );
    assert_eq!(controller.selected_bench_id(), Some(first.id));

    controller.select_bench(second.id);
    assert_eq!(
        controller.move_selected(MoveDirection::Down, now).unwrap(),
        MoveOutcome::EstimateGroupBoundary
    );
    assert!(controller
        .notice()
        .is_some_and(|notice| notice.to_lowercase().contains("estimate")));
    assert!(controller.error().is_none());
    assert_eq!(
        entry_ids(&controller),
        vec![first.id, second.id, unknown.id]
    );
    assert_eq!(controller.selected_bench_id(), Some(second.id));
}

#[test]
fn space_multi_selects_inbox_rows_and_the_lane_picker_triages_the_batch() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let study = section("Study", 0);
    let read = section("Read", 1);
    store.insert_section(&study).unwrap();
    store.insert_section(&read).unwrap();
    let first = inbox_item("first", "https://example.test/first", now);
    let second = inbox_item(
        "second",
        "https://example.test/second",
        now + Duration::seconds(1),
    );
    let third = inbox_item(
        "third",
        "https://example.test/third",
        now + Duration::seconds(2),
    );
    for item in [&first, &second, &third] {
        store.insert_item(item).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    let config = attach_settings(&mut controller, &home);
    controller.set_view(View::Inbox);
    let inbox_ids: Vec<ItemId> = controller.inbox().iter().map(|item| item.id).collect();
    assert_eq!(inbox_ids.len(), 3);
    assert_eq!(controller.inbox_batch_count(), 0);

    assert_eq!(press(&mut controller, "space", false), KeyAction::None);
    assert_eq!(controller.inbox_batch_count(), 1);
    assert_eq!(press(&mut controller, "j", false), KeyAction::None);
    assert_eq!(press(&mut controller, " ", false), KeyAction::None);
    assert_eq!(controller.inbox_batch_count(), 2);
    assert!(config.blocking_read().default_section_id.is_none());

    assert_eq!(press(&mut controller, "t", false), KeyAction::None);
    assert!(controller.lane_picker_open());
    assert_eq!(controller.lane_picker_sections().len(), 2);
    assert_eq!(
        controller
            .lane_picker_section()
            .map(|section| section.name.as_str()),
        Some("Study")
    );
    assert_eq!(press(&mut controller, "j", false), KeyAction::None);
    assert_eq!(
        controller
            .lane_picker_section()
            .map(|section| section.name.as_str()),
        Some("Read")
    );
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::TriageBatch(read.id)
    );
    assert!(!controller.lane_picker_open());
    assert_eq!(
        controller.inbox_batch_count(),
        2,
        "Enter only confirms the target"
    );

    assert_eq!(controller.triage_batch(read.id, now).unwrap(), 2);
    assert_eq!(controller.inbox_batch_count(), 0);
    assert_eq!(controller.inbox().len(), 1);
    assert_eq!(
        controller.inbox().first().map(|item| item.id),
        Some(first.id)
    );
    let lane = store.lane_items(read.id).unwrap();
    let lane_ids: Vec<ItemId> = lane.iter().map(|item| item.id).collect();
    assert_eq!(
        lane_ids,
        vec![inbox_ids[0], inbox_ids[1]],
        "the batch keeps inbox display order"
    );
    assert_eq!(config.blocking_read().default_section_id, Some(read.id));
    let stored = Config::load(&home).unwrap();
    assert_eq!(stored.default_section_id, Some(read.id));
    assert!(controller.error().is_none());
}

#[test]
fn a_batch_with_one_invalid_item_writes_nothing_and_keeps_the_selection() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let first = inbox_item("first", "https://example.test/first", now);
    let second = inbox_item(
        "second",
        "https://example.test/second",
        now + Duration::seconds(1),
    );
    store.insert_item(&first).unwrap();
    store.insert_item(&second).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    let config = attach_settings(&mut controller, &home);
    controller.set_view(View::Inbox);
    assert_eq!(press(&mut controller, "space", false), KeyAction::None);
    assert_eq!(press(&mut controller, "j", false), KeyAction::None);
    assert_eq!(press(&mut controller, "space", false), KeyAction::None);
    assert_eq!(controller.inbox_batch_count(), 2);
    let selected = controller.selected_inbox_id();

    // Another writer files the second row before the batch commits.
    store
        .triage_item(&second.id.to_string(), "Study", None, &UuidGen, now)
        .unwrap();
    let lane_before = store.lane_items(lane.id).unwrap().len();
    let before = config.blocking_read().default_section_id;

    assert!(controller.triage_batch(lane.id, now).is_err());
    assert_eq!(
        store.lane_items(lane.id).unwrap().len(),
        lane_before,
        "a partial batch must not add the valid item"
    );
    assert_eq!(
        store.get_item(first.id).unwrap().unwrap().state,
        ItemState::Inbox
    );
    assert_eq!(config.blocking_read().default_section_id, before);
    assert_eq!(
        controller.inbox_batch_count(),
        2,
        "failed batches keep the selection"
    );
    assert_eq!(controller.selected_inbox_id(), selected);
    assert!(controller.error().is_some());
}

#[test]
fn editable_focus_and_other_views_suppress_focus_reorder_and_batch_keys() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let first = queued_item("first", &lane, 5, 1.0, now);
    let second = queued_item("second", &lane, 5, 2.0, now);
    store.insert_item(&first).unwrap();
    store.insert_item(&second).unwrap();
    let inbox = inbox_item("inbox", "https://example.test/inbox", now);
    store.insert_item(&inbox).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    controller.select_bench(first.id);
    controller.begin_url_edit();

    assert_eq!(press_shift(&mut controller, "J"), KeyAction::None);
    assert_eq!(press(&mut controller, " ", true), KeyAction::None);
    assert_eq!(press(&mut controller, "t", true), KeyAction::None);
    assert_eq!(press(&mut controller, "f", true), KeyAction::None);
    assert_eq!(controller.selected_bench_id(), Some(first.id));
    assert_eq!(controller.inbox_batch_count(), 0);
    assert!(!controller.lane_picker_open());
    assert!(controller.focus_section().is_none());
    assert_eq!(
        store
            .lane_items(lane.id)
            .unwrap()
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        vec![first.id, second.id]
    );

    controller.cancel_url_edit();
    controller.set_view(View::Inbox);
    assert_eq!(press(&mut controller, "f", false), KeyAction::None);
    assert_eq!(press_shift(&mut controller, "K"), KeyAction::None);
    assert!(controller.focus_section().is_none());
}

#[test]
fn background_batch_triage_awaits_the_async_config_helper() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let first = inbox_item("first", "https://example.test/async-first", now);
    let second = inbox_item(
        "second",
        "https://example.test/async-second",
        now + Duration::seconds(1),
    );
    store.insert_item(&first).unwrap();
    store.insert_item(&second).unwrap();
    let (settings, config) = settings_service(&home);
    let service = DesktopService::open(&home).unwrap();
    let moment = Moment {
        minutes: Some(15),
        place: Place::Desk,
        section: None,
    };

    // A blocking config helper would panic inside this runtime.
    let (count, section, refresh) = block_on(background::triage_many(
        &service,
        &[first.id, second.id],
        "Study",
        None,
        Some(&settings),
        &moment,
        now,
    ))
    .unwrap();

    assert_eq!(count, 2);
    assert!(refresh.inbox.is_empty());
    assert_eq!(config.blocking_read().default_section_id, Some(section.id));
    let stored = Config::load(&home).unwrap();
    assert_eq!(stored.default_section_id, Some(section.id));
    let lane = store.lane_items(section.id).unwrap();
    assert_eq!(
        lane.iter().map(|item| item.id).collect::<Vec<_>>(),
        vec![first.id, second.id]
    );
}

#[test]
fn the_controller_refuses_to_reorder_a_later_row() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let fits = queued_item("fits", &lane, 5, 1.0, now);
    let long = queued_item("long", &lane, 45, 2.0, now);
    store.insert_item(&fits).unwrap();
    store.insert_item(&long).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    assert!(controller.is_later(long.id));
    controller.select_bench(long.id);
    assert_eq!(controller.selected_bench_id(), Some(long.id));
    assert!(!controller.can_reorder(long.id));

    assert_eq!(press_shift(&mut controller, "K"), KeyAction::None);
    assert!(controller.move_selected(MoveDirection::Up, now).is_err());
    assert_eq!(
        controller.notice(),
        Some("Items that don't fit this moment can't be reordered.")
    );
    assert!(controller.error().is_none());
    let order: Vec<_> = controller
        .bench()
        .bench
        .board()
        .map(|e| e.item_id)
        .collect();
    assert_eq!(order, vec![fits.id, long.id], "nothing moved");
}

#[test]
fn reorder_is_gated_for_reading_rows_and_store_rejection_is_a_notice() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let queued = queued_item("queued", &lane, 5, 1.0, now);
    let reading = queued_item("reading", &lane, 5, 2.0, now);
    store.insert_item(&queued).unwrap();
    store.insert_item(&reading).unwrap();
    store.open_item(reading.id, now).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    controller.select_bench(reading.id);
    assert!(!controller.can_reorder(reading.id));
    assert!(
        !controller.can_reorder(queued.id),
        "the only queued row has nothing to swap with"
    );

    assert_eq!(press_shift(&mut controller, "J"), KeyAction::None);
    assert!(controller.move_selected(MoveDirection::Down, now).is_err());
    assert_eq!(controller.notice(), Some("Reading items are pinned."));
    assert!(controller.error().is_none());
    assert_eq!(controller.selected_bench_id(), Some(reading.id));
    assert_eq!(
        store.get_item(reading.id).unwrap().unwrap().state,
        ItemState::Reading
    );
}

#[test]
fn a_reorder_does_not_restore_an_older_selection() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let first = queued_item("first", &lane, 5, 1.0, now);
    let second = queued_item("second", &lane, 5, 2.0, now);
    let third = queued_item("third", &lane, 5, 3.0, now);
    for item in [&first, &second, &third] {
        store.insert_item(item).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    controller.select_bench(first.id);
    let service = DesktopService::open(&home).unwrap();
    let ticket = controller.begin_action();
    let requested = controller.selected_bench_id();
    let (outcome, refresh) = background::move_item(
        &service,
        first.id,
        MoveDirection::Down,
        &controller.moment(),
        now,
    )
    .unwrap();

    // The user moves on to another row while the write is in flight.
    controller.select_bench(third.id);
    assert!(controller.apply_move_commit(ticket, refresh, first.id, outcome, requested));
    assert_eq!(controller.selected_bench_id(), Some(third.id));
    assert_eq!(entry_ids(&controller), vec![second.id, first.id, third.id]);
}

#[test]
fn a_batch_commit_retains_new_selections_and_a_newer_row_selection() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let first = inbox_item("first", "https://example.test/first", now);
    let second = inbox_item(
        "second",
        "https://example.test/second",
        now + Duration::seconds(1),
    );
    let third = inbox_item(
        "third",
        "https://example.test/third",
        now + Duration::seconds(2),
    );
    for item in [&first, &second, &third] {
        store.insert_item(item).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    controller.toggle_batch(first.id);
    controller.toggle_batch(second.id);
    let committed = controller.inbox_batch_ids();
    let requested = controller.selected_inbox_id();
    let old_index = committed
        .first()
        .and_then(|id| controller.inbox().iter().position(|item| item.id == *id));
    let ticket = controller.begin_action();
    let service = DesktopService::open(&home).unwrap();
    let (_, _, refresh) = background::triage_many_blocking(
        &service,
        &committed,
        "Study",
        None,
        None,
        &controller.moment(),
        now,
    )
    .unwrap();

    // A concurrent toggle and a newer row selection happen before the commit.
    controller.toggle_batch(third.id);
    controller.select_inbox(third.id);
    assert!(controller.apply_triage_many_commit(
        ticket,
        refresh,
        &committed,
        requested,
        old_index,
        controller.lane_picker_generation()
    ));

    assert_eq!(controller.inbox_batch_ids(), vec![third.id]);
    assert_eq!(controller.selected_inbox_id(), Some(third.id));
    assert!(controller.inbox().iter().all(|item| item.id == third.id));
}

#[test]
fn fast_double_f_uses_the_committed_and_pending_snapshot() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let item = queued_item("first", &lane, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    assert_eq!(controller.focus_label(), "No focus");
    assert_eq!(focus_toggle_target(None, lane.id), Some(lane.id));
    assert_eq!(focus_toggle_target(Some(lane.id), lane.id), None);
    assert_eq!(
        focus_toggle_target(Some(SectionId::new()), lane.id),
        Some(lane.id)
    );

    let service = DesktopService::open(&home).unwrap();
    let first_ticket = controller.begin_action();
    assert_eq!(
        controller.focus_toggle_request(lane.id),
        Some(FocusChange::Set(lane.id))
    );
    // The first write has not committed yet; the second press still toggles.
    assert_eq!(controller.focus_toggle_request(lane.id), None);
    assert_eq!(controller.queued_focus(), Some(FocusChange::Clear));

    service.set_focus(Some(lane.id)).unwrap();
    let refresh = background::collect(&service, &controller.moment(), now).unwrap();
    assert_eq!(
        controller.apply_focus_commit(first_ticket, refresh, Some(lane.id)),
        Some(FocusChange::Clear)
    );
    assert_eq!(controller.focus_label(), "Focus: Study");
    assert_eq!(controller.pending_focus(), Some(FocusChange::Clear));
    assert_eq!(controller.queued_focus(), None);

    let second_ticket = controller.begin_action();
    service.set_focus(None).unwrap();
    let refresh = background::collect(&service, &controller.moment(), now).unwrap();
    assert_eq!(
        controller.apply_focus_commit(second_ticket, refresh, None),
        None
    );
    assert_eq!(controller.focus_label(), "No focus");
    assert_eq!(controller.pending_focus(), None);
    assert_eq!(controller.queued_focus(), None);
}

#[test]
fn a_stale_focus_commit_releases_pending_for_the_next_f() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let item = queued_item("first", &lane, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    let service = DesktopService::open(&home).unwrap();
    let ticket = controller.begin_action();
    assert_eq!(
        controller.focus_toggle_request(lane.id),
        Some(FocusChange::Set(lane.id))
    );

    // A filter change retires the action before its snapshot arrives.
    controller.set_minutes_manual(Some(5));
    let refresh = background::collect(&service, &controller.moment(), now).unwrap();
    assert_eq!(
        controller.apply_focus_commit(ticket, refresh, Some(lane.id)),
        None
    );
    assert_eq!(controller.pending_focus(), None);
    assert_eq!(controller.queued_focus(), None);

    assert_eq!(press(&mut controller, "f", false), KeyAction::ToggleFocus);
    controller.toggle_focus(now).unwrap();
    let focused: Vec<SectionId> = store
        .list_sections()
        .unwrap()
        .into_iter()
        .filter(|section| section.is_focus)
        .map(|section| section.id)
        .collect();
    assert_eq!(focused, vec![lane.id]);
}

#[test]
fn a_stale_focus_commit_still_promotes_a_queued_press() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let item = queued_item("first", &lane, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    let service = DesktopService::open(&home).unwrap();
    let ticket = controller.begin_action();
    assert_eq!(
        controller.focus_toggle_request(lane.id),
        Some(FocusChange::Set(lane.id))
    );
    assert_eq!(controller.focus_toggle_request(lane.id), None);
    let refresh = background::collect(&service, &controller.moment(), now).unwrap();
    controller.set_minutes_manual(Some(5));
    assert_eq!(
        controller.apply_focus_commit(ticket, refresh, Some(lane.id)),
        Some(FocusChange::Clear)
    );
    assert_eq!(controller.pending_focus(), Some(FocusChange::Clear));
    assert_eq!(controller.queued_focus(), None);

    let second_ticket = controller.begin_action();
    let second_refresh = background::collect(&service, &controller.moment(), now).unwrap();
    let second = controller.apply_focus_commit(second_ticket, second_refresh, None);
    assert_eq!(second, None);
    assert_eq!(controller.pending_focus(), None);
}

#[test]
fn a_failed_focus_write_clears_pending_and_queued_then_f_writes_again() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let item = queued_item("first", &lane, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    let ticket = controller.begin_action();
    assert_eq!(
        controller.focus_toggle_request(lane.id),
        Some(FocusChange::Set(lane.id))
    );
    assert_eq!(controller.focus_toggle_request(lane.id), None);
    assert_eq!(controller.queued_focus(), Some(FocusChange::Clear));

    assert!(controller.report_focus_error(
        ticket,
        &DesktopError::Store(StoreError::InvalidSection),
        Some(lane.id)
    ));
    assert_eq!(controller.pending_focus(), None);
    assert_eq!(controller.queued_focus(), None);
    assert!(controller.error().is_some());

    controller.clear_error();
    assert_eq!(press(&mut controller, "f", false), KeyAction::ToggleFocus);
    controller.toggle_focus(now).unwrap();
    assert_eq!(
        controller.focus_section().map(|section| section.id),
        Some(lane.id)
    );
}

#[test]
fn a_stale_focus_failure_still_releases_the_pending_slot() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let item = queued_item("first", &lane, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    let ticket = controller.begin_action();
    assert_eq!(
        controller.focus_toggle_request(lane.id),
        Some(FocusChange::Set(lane.id))
    );
    // An unrelated action retires the focus task before it reports failure.
    let _newer = controller.begin_action();
    assert!(!controller.report_focus_error(
        ticket,
        &DesktopError::Store(StoreError::InvalidSection),
        Some(lane.id)
    ));
    assert_eq!(controller.pending_focus(), None);
    assert_eq!(controller.queued_focus(), None);
    assert_eq!(
        controller.focus_toggle_request(lane.id),
        Some(FocusChange::Set(lane.id))
    );
}

#[test]
fn an_explicit_focus_write_discards_a_queued_toggle() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let first = section("Study", 0);
    let second = section("Read", 1);
    store.insert_section(&first).unwrap();
    store.insert_section(&second).unwrap();
    let item = queued_item("first", &first, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    assert_eq!(
        controller.focus_toggle_request(first.id),
        Some(FocusChange::Set(first.id))
    );
    assert_eq!(controller.focus_toggle_request(first.id), None);
    assert_eq!(controller.queued_focus(), Some(FocusChange::Clear));

    controller.set_focus(Some(second.id), now).unwrap();
    assert_eq!(controller.queued_focus(), None);
    assert_eq!(controller.pending_focus(), None);
    assert_eq!(
        controller.focus_section().map(|section| section.id),
        Some(second.id)
    );
}

#[test]
fn an_older_batch_commit_does_not_close_a_reopened_picker() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let inbox = inbox_item("inbox", "https://example.test/inbox", now);
    store.insert_item(&inbox).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    controller.toggle_batch(inbox.id);
    assert!(controller.open_lane_picker());
    let picker_generation = controller.lane_picker_generation();
    let committed = controller.inbox_batch_ids();
    let requested = controller.selected_inbox_id();
    let old_index = committed
        .first()
        .and_then(|id| controller.inbox().iter().position(|item| item.id == *id));
    let ticket = controller.begin_action();
    let service = DesktopService::open(&home).unwrap();
    let (_, _, refresh) = background::triage_many_blocking(
        &service,
        &committed,
        "Study",
        None,
        None,
        &controller.moment(),
        now,
    )
    .unwrap();

    controller.close_lane_picker();
    assert!(controller.open_lane_picker());
    assert_ne!(controller.lane_picker_generation(), picker_generation);
    assert!(controller.apply_triage_many_commit(
        ticket,
        refresh,
        &committed,
        requested,
        old_index,
        picker_generation
    ));
    assert!(controller.lane_picker_open());
}

#[test]
fn toggle_focus_sets_then_clears_and_without_selection_shows_a_notice() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let item = queued_item("first", &lane, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    controller.toggle_focus(now).unwrap();
    assert_eq!(controller.focus_label(), "Focus: Study");
    controller.toggle_focus(now).unwrap();
    assert_eq!(controller.focus_label(), "No focus");

    let empty_home = dir.path().join("empty");
    let mut empty = Controller::open(&empty_home).unwrap();
    empty.toggle_focus(now).unwrap();
    assert!(empty
        .notice()
        .is_some_and(|notice| notice.contains("Select a lane item")));
    assert_eq!(empty.focus_label(), "No focus");
}

#[test]
fn shift_other_shortcuts_fall_through_but_shift_j_and_k_reorder() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let first = queued_item("first", &lane, 5, 1.0, now);
    let second = queued_item("second", &lane, 5, 2.0, now);
    store.insert_item(&first).unwrap();
    store.insert_item(&second).unwrap();
    let inbox = inbox_item("inbox", "https://example.test/inbox", now);
    store.insert_item(&inbox).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(Some(15));
    refresh_moment(&mut controller, now);
    controller.select_bench(first.id);
    assert_eq!(
        press_shift(&mut controller, "J"),
        KeyAction::MoveSelected(MoveDirection::Down)
    );
    assert_eq!(
        press_shift(&mut controller, "X"),
        KeyAction::CompleteSelected
    );
    assert_eq!(press_shift(&mut controller, "S"), KeyAction::SnoozeSelected);
    assert_eq!(press_shift(&mut controller, "I"), KeyAction::None);
    assert_eq!(controller.view(), View::Inbox);

    assert_eq!(press_shift(&mut controller, " "), KeyAction::None);
    assert_eq!(controller.inbox_batch_count(), 1);
}

#[test]
fn lane_picker_clamps_by_section_id_across_inserts_and_removals() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let first = section("First", 0);
    let second = section("Second", 1);
    let third = section("Third", 2);
    for lane in [&first, &second, &third] {
        store.insert_section(lane).unwrap();
    }
    let inbox = inbox_item("inbox", "https://example.test/inbox", now);
    store.insert_item(&inbox).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    controller.toggle_batch(inbox.id);
    controller.open_lane_picker();
    assert_eq!(
        controller.lane_picker_section().map(|lane| lane.id),
        Some(first.id)
    );
    controller.lane_picker_next();
    assert_eq!(
        controller.lane_picker_section().map(|lane| lane.id),
        Some(second.id)
    );

    let service = DesktopService::open(&home).unwrap();
    let mut refresh = background::collect(&service, &controller.moment(), now).unwrap();
    let inserted = section("Inserted", 0);
    refresh.sections.insert(0, inserted);
    controller.apply_refresh(refresh);
    assert_eq!(
        controller.lane_picker_section().map(|lane| lane.id),
        Some(second.id),
        "an inserted lane must not move the highlight by index"
    );

    let mut refresh = background::collect(&service, &controller.moment(), now).unwrap();
    refresh.sections.retain(|lane| lane.id != second.id);
    controller.apply_refresh(refresh);
    let selected = controller.lane_picker_section().map(|lane| lane.id);
    assert!(selected.is_some());
    assert_ne!(selected, Some(second.id));
}

#[test]
fn t_with_an_empty_batch_files_the_highlighted_row_and_picker_clicks_share_the_notice() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let inbox = inbox_item("inbox", "https://example.test/inbox", now);
    store.insert_item(&inbox).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    // With nothing selected, `t` opens the picker for the highlighted row, and
    // closing it leaves no selection behind.
    assert_eq!(press(&mut controller, "t", false), KeyAction::None);
    assert!(controller.lane_picker_open());
    assert_eq!(controller.inbox_batch_count(), 1);
    controller.close_lane_picker();
    assert_eq!(controller.inbox_batch_count(), 0);
    assert!(controller.notice().is_none());
    assert!(!controller.require_inbox_batch());
    assert!(controller
        .notice()
        .is_some_and(|notice| notice.contains("Space")));
    assert_eq!(controller.triage_batch(lane.id, now).unwrap(), 0);
    assert!(controller
        .notice()
        .is_some_and(|notice| notice.contains("Space")));

    controller.toggle_batch(inbox.id);
    assert!(controller.require_inbox_batch());
    assert_eq!(press(&mut controller, "t", false), KeyAction::None);
    assert!(controller.lane_picker_open());
}

#[test]
fn escape_closes_the_lane_picker_without_triaging() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let inbox = inbox_item("inbox", "https://example.test/inbox", now);
    store.insert_item(&inbox).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    controller.toggle_batch(inbox.id);
    assert_eq!(press(&mut controller, "t", false), KeyAction::None);
    assert!(controller.lane_picker_open());
    assert_eq!(press(&mut controller, "escape", false), KeyAction::None);
    assert!(!controller.lane_picker_open());
    assert_eq!(controller.inbox_batch_count(), 1);
    assert_eq!(
        store.get_item(inbox.id).unwrap().unwrap().state,
        ItemState::Inbox
    );
}

#[test]
fn editable_focus_suppresses_new_shortcuts_from_the_inbox() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let inbox = inbox_item("inbox", "https://example.test/inbox", now);
    store.insert_item(&inbox).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    controller.begin_url_edit();
    assert_eq!(press_shift(&mut controller, "K"), KeyAction::None);
    assert_eq!(press_shift(&mut controller, " "), KeyAction::None);
    assert_eq!(press(&mut controller, "t", true), KeyAction::None);
    assert_eq!(press(&mut controller, "f", true), KeyAction::None);
    assert_eq!(controller.inbox_batch_count(), 0);
    assert!(!controller.lane_picker_open());
    assert_eq!(controller.view(), View::Inbox);
}

fn press_cmd(controller: &mut Controller, key: &str) -> KeyAction {
    controller.handle_key(
        key,
        controller.url_editing(),
        KeyModifiers {
            command: true,
            ..KeyModifiers::default()
        },
        false,
    )
}

#[test]
fn cmd_k_opens_the_palette_and_escape_restores_the_previous_view() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);

    assert_eq!(press_cmd(&mut controller, "k"), KeyAction::None);
    assert!(controller.search_palette_open());
    assert_eq!(controller.search_palette().previous_view, Some(View::Inbox));
    assert!(controller.search_palette().query.is_empty());
    assert!(controller.search_palette().rows.is_empty());

    // Palette keys own input; bench shortcuts are suppressed even though the
    // remembered bench view is underneath.
    let minutes = controller.moment().minutes;
    assert_eq!(press(&mut controller, "1", false), KeyAction::SearchPalette);
    assert_eq!(controller.moment().minutes, minutes);
    assert_eq!(controller.search_palette().query, "1");

    assert_eq!(press(&mut controller, "escape", false), KeyAction::None);
    assert!(!controller.search_palette_open());
    assert_eq!(controller.view(), View::Inbox);
    assert!(controller.search_palette().query.is_empty());
}

#[test]
fn palette_search_lists_enriched_rows_and_arrows_select_by_id() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let article = article_queued_item("Rust Ownership", &section, 9, 1.0, now);
    let book = queued_item("Rust Book", &section, 240, 2.0, now);
    store.insert_item(&article).unwrap();
    store.insert_item(&book).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    assert_eq!(controller.search(now).unwrap(), 2);

    let palette = controller.search_palette();
    assert_eq!(palette.rows.len(), 2);
    let first = palette.rows.first().expect("first row").item_id;
    let second = palette.rows.get(1).expect("second row").item_id;
    assert_eq!(palette.selected, Some(first));

    let article_row = palette
        .rows
        .iter()
        .find(|row| row.item_id == article.id)
        .expect("article row");
    assert_eq!(article_row.title, "Rust Ownership");
    assert_eq!(article_row.medium, Medium::Article);
    assert_eq!(article_row.est_minutes, Some(9));
    assert_eq!(article_row.section.as_deref(), Some("Study"));
    assert!(article_row.score.is_finite());

    assert_eq!(press(&mut controller, "down", false), KeyAction::None);
    assert_eq!(controller.search_palette().selected, Some(second));
    assert_eq!(press(&mut controller, "up", false), KeyAction::None);
    assert_eq!(controller.search_palette().selected, Some(first));

    // Selecting by id is authoritative even when the kind of medium differs.
    controller.search_select(second);
    assert_eq!(controller.search_palette().selected, Some(second));
}

#[test]
fn palette_enter_routes_articles_to_the_reader_and_other_media_to_detail() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let article = article_queued_item("Rust Ownership", &section, 9, 1.0, now);
    let book = queued_item("Rust Book", &section, 240, 2.0, now);
    store.insert_item(&article).unwrap();
    store.insert_item(&book).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(article.id);
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::SearchActivate
    );

    controller.activate_search_selected(now).unwrap();
    assert_eq!(controller.view(), View::Reader);
    assert_eq!(controller.reader_id(), Some(article.id));
    assert!(!controller.search_palette_open());

    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(book.id);
    controller.activate_search_selected(now).unwrap();
    assert_eq!(controller.view(), View::Detail);
    assert_eq!(controller.detail_item(), Some(book.id));
    assert!(!controller.search_palette_open());
}

#[test]
fn palette_t_triages_the_selected_inbox_row_through_the_lane_picker() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let capture = inbox_item("Rust Inbox Item", "https://example.test/rust", now);
    store.insert_capture(&capture, false).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(capture.id);

    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert!(!controller.search_palette_open());
    assert_eq!(controller.view(), View::Inbox);
    assert!(controller.lane_picker_open());
    assert_eq!(controller.inbox_batch_count(), 1);
    assert!(controller.inbox_batch_contains(capture.id));

    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::TriageBatch(section.id)
    );
    assert_eq!(controller.triage_batch(section.id, now).unwrap(), 1);
    let filed = store.get_item(capture.id).unwrap().expect("filed item");
    assert_eq!(filed.state, ItemState::Queued);
    assert_eq!(filed.section_id, Some(section.id));
    assert!(controller.inbox().is_empty());
}

#[test]
fn palette_triage_rejects_items_outside_the_inbox_with_a_notice() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let book = queued_item("Rust Book", &section, 240, 2.0, now);
    store.insert_item(&book).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(book.id);

    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert!(controller.search_palette_open());
    assert!(!controller.lane_picker_open());
    assert_eq!(
        controller.search_palette().notice.as_deref(),
        Some("Only inbox items can be filed from search.")
    );
    assert_eq!(controller.notice(), None);
}

#[test]
fn palette_x_completes_the_selected_result_and_removes_its_row() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let book = queued_item("Rust Book", &section, 240, 2.0, now);
    store.insert_item(&book).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(book.id);

    assert_eq!(press_cmd(&mut controller, "x"), KeyAction::SearchComplete);
    controller.complete_search_selected(now).unwrap();
    assert!(controller.search_palette_open());
    assert!(controller.search_palette().rows.is_empty());
    assert_eq!(controller.search_palette().selected, None);
    assert_eq!(
        store.get_item(book.id).unwrap().expect("book").state,
        ItemState::Done
    );
    assert_eq!(
        controller.search_palette_phase(),
        SearchPalettePhase::NoMoreResults
    );

    // Re-running the query finds it again, now as a done row.
    assert_eq!(controller.search(now).unwrap(), 1);
    assert_eq!(
        controller
            .search_palette()
            .rows
            .first()
            .map(|row| (row.item_id, row.state)),
        Some((book.id, ItemState::Done))
    );
}

#[test]
fn palette_editing_requests_a_debounced_search_without_querying_inline() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();

    // A key only edits the query and asks the shell to run the search later.
    assert_eq!(press(&mut controller, "r", false), KeyAction::SearchPalette);
    assert_eq!(controller.search_palette().query, "r");
    assert!(controller.search_palette().rows.is_empty());

    assert_eq!(press(&mut controller, "u", false), KeyAction::SearchPalette);
    assert_eq!(controller.search_palette().query, "ru");

    assert_eq!(
        press(&mut controller, "backspace", false),
        KeyAction::SearchPalette
    );
    assert_eq!(controller.search_palette().query, "r");
    assert_eq!(press(&mut controller, "backspace", false), KeyAction::None);
    assert!(controller.search_palette().query.is_empty());
    assert!(!controller.set_search_query("   "));

    // A stale async snapshot is ignored: the newer query keeps the palette.
    assert!(controller.set_search_query("rust"));
    let stale = controller.search_revision();
    assert!(controller.set_search_query("borrow"));
    assert!(!controller.apply_search_results(stale, Vec::new()));
    assert!(controller.search_palette().rows.is_empty());
    assert_eq!(controller.search_palette().query, "borrow");
}

#[test]
fn palette_suppresses_bench_shortcuts_until_it_closes() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let first = queued_item("First", &section, 5, 1.0, now);
    let second = queued_item("Second", &section, 5, 2.0, now);
    store.insert_item(&first).unwrap();
    store.insert_item(&second).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    assert_eq!(controller.selected_bench_id(), Some(first.id));
    controller.open_search();

    // j/k would move the bench selection; in the palette they are query text.
    assert_eq!(press(&mut controller, "j", false), KeyAction::SearchPalette);
    assert_eq!(press(&mut controller, "down", false), KeyAction::None);
    assert_eq!(controller.selected_bench_id(), Some(first.id));
    assert_eq!(controller.search_palette().query, "j");

    controller.close_search();
    assert_eq!(press(&mut controller, "j", false), KeyAction::None);
    assert_eq!(controller.selected_bench_id(), Some(second.id));
}

#[test]
fn palette_complete_reports_a_store_error_and_keeps_the_row() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let capture = inbox_item("Rust Inbox", "https://example.test/rust", now);
    store.insert_capture(&capture, false).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(capture.id);

    assert_eq!(press_cmd(&mut controller, "x"), KeyAction::SearchComplete);
    assert!(controller.complete_search_selected(now).is_err());
    assert!(controller.error().is_some());
    assert_eq!(controller.search_palette().rows.len(), 1);
    assert_eq!(
        store
            .get_item(capture.id)
            .unwrap()
            .expect("inbox item")
            .state,
        ItemState::Inbox
    );
}

#[test]
fn palette_plain_letters_type_while_commands_need_the_modifier() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();

    // Plain letters are query text again, including t and x.
    assert_eq!(press(&mut controller, "t", false), KeyAction::SearchPalette);
    assert_eq!(press(&mut controller, "x", false), KeyAction::SearchPalette);
    assert_eq!(controller.search_palette().query, "tx");
    assert!(controller.search_palette_open());

    // The command forms remain the palette actions.
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert_eq!(press_cmd(&mut controller, "x"), KeyAction::SearchComplete);
}

#[test]
fn palette_triage_restores_an_existing_inbox_batch_when_cancelled() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let first = inbox_item("First Inbox", "https://example.test/first", now);
    let second = inbox_item("Second Inbox", "https://example.test/second", now);
    let third = inbox_item("Third Search Item", "https://example.test/third", now);
    for item in [&first, &second, &third] {
        store.insert_capture(item, false).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    controller.toggle_batch(first.id);
    controller.toggle_batch(second.id);
    controller.select_inbox(first.id);
    assert_eq!(controller.inbox_batch_count(), 2);
    assert!(controller.inbox_batch_contains(first.id));
    assert!(controller.inbox_batch_contains(second.id));

    controller.open_search();
    assert!(controller.set_search_query("third"));
    controller.search(now).unwrap();
    controller.search_select(third.id);

    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert!(controller.lane_picker_open());
    assert_eq!(controller.inbox_batch_count(), 1);
    assert!(controller.inbox_batch_contains(third.id));
    assert!(controller.item_action_in_flight(third.id));

    assert_eq!(press(&mut controller, "escape", false), KeyAction::None);
    assert!(!controller.lane_picker_open());
    assert_eq!(controller.inbox_batch_count(), 2);
    assert!(controller.inbox_batch_contains(first.id));
    assert!(controller.inbox_batch_contains(second.id));
    assert!(!controller.inbox_batch_contains(third.id));
    assert_eq!(controller.selected_inbox_id(), Some(first.id));
    assert!(!controller.item_action_in_flight(third.id));
}

#[test]
fn palette_reports_blank_searching_no_matches_and_results() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    store
        .insert_item(&queued_item("Rust Book", &section, 240, 1.0, now))
        .unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();
    assert_eq!(controller.search_palette_phase(), SearchPalettePhase::Blank);

    assert!(controller.set_search_query("rust"));
    assert_eq!(
        controller.search_palette_phase(),
        SearchPalettePhase::Searching
    );

    controller.search(now).unwrap();
    assert_eq!(
        controller.search_palette_phase(),
        SearchPalettePhase::Results
    );

    assert!(controller.set_search_query("nothing-matches-this"));
    let revision = controller.search_revision();
    assert!(controller.apply_search_results(revision, Vec::new()));
    assert_eq!(
        controller.search_palette_phase(),
        SearchPalettePhase::NoMatches
    );
}

#[test]
fn palette_search_errors_are_stale_gated_and_keep_unrelated_errors() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();

    assert!(controller.set_search_query("rust"));
    let stale = controller.search_revision();
    assert!(controller.set_search_query("book"));
    let current = controller.search_revision();

    assert!(!controller.apply_search_error(stale, "stale search failure".to_owned()));
    assert!(controller.search_palette().error.is_none());

    controller.report_error(&DesktopError::NoSelection);
    assert!(controller.apply_search_results(current, Vec::new()));
    assert_eq!(
        controller.error(),
        Some("no item is selected"),
        "a successful palette snapshot must not clear an unrelated error"
    );

    assert!(controller.apply_search_error(current, "search failed".to_owned()));
    assert_eq!(
        controller.search_palette().error.as_deref(),
        Some("search failed")
    );
    assert_eq!(controller.search_palette_phase(), SearchPalettePhase::Error);
}

#[test]
fn clear_selection_during_palette_triage_always_ends_with_an_empty_batch() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let first = inbox_item("First Inbox", "https://example.test/first", now);
    let third = inbox_item("Third Search Item", "https://example.test/third", now);
    for item in [&first, &third] {
        store.insert_capture(item, false).unwrap();
    }
    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    controller.toggle_batch(first.id);
    controller.open_search();
    assert!(controller.set_search_query("third"));
    controller.search(now).unwrap();
    controller.search_select(third.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert!(controller.lane_picker_open());

    controller.clear_inbox_batch();

    assert!(!controller.lane_picker_open());
    assert_eq!(controller.inbox_batch_count(), 0);
    assert!(!controller.item_action_in_flight(third.id));
}

#[test]
fn palette_triage_respects_the_item_in_flight_guard() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let capture = inbox_item("Rust Inbox", "https://example.test/rust", now);
    store.insert_capture(&capture, false).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(capture.id);

    assert!(controller.begin_item_action(capture.id));
    assert!(!controller.search_triage_selected());
    assert!(controller.search_palette_open());
    assert!(!controller.lane_picker_open());
    assert_eq!(controller.inbox_batch_ids(), Vec::<ItemId>::new());

    controller.finish_item_action(capture.id);
    assert!(controller.search_triage_selected());
    assert!(controller.lane_picker_open());
    assert!(controller.item_action_in_flight(capture.id));
    controller.close_lane_picker();
    assert!(!controller.item_action_in_flight(capture.id));
}

#[test]
fn palette_escape_restores_the_reader_and_detail_views() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let article = article_queued_item("Rust Ownership", &section, 9, 1.0, now);
    let book = queued_item("Rust Book", &section, 240, 2.0, now);
    store.insert_item(&article).unwrap();
    store.insert_item(&book).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.select_bench(article.id);
    controller.open_selected(now).unwrap();
    assert_eq!(controller.view(), View::Reader);

    controller.open_search();
    assert_eq!(
        controller.search_palette().previous_view,
        Some(View::Reader)
    );
    controller.close_search();
    assert_eq!(controller.view(), View::Reader);
    assert_eq!(controller.reader_id(), Some(article.id));

    controller.close_reader(now).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(book.id);
    controller.activate_search_selected(now).unwrap();
    assert_eq!(controller.view(), View::Detail);
    assert_eq!(controller.detail_item(), Some(book.id));

    controller.open_search();
    assert_eq!(
        controller.search_palette().previous_view,
        Some(View::Detail)
    );
    controller.close_search();
    assert_eq!(controller.view(), View::Detail);
    assert_eq!(controller.detail_item(), Some(book.id));
}

#[test]
fn medium_labels_are_human_readable() {
    assert_eq!(medium_label(Medium::Article), "Article");
    assert_eq!(medium_label(Medium::Paper), "Paper");
    assert_eq!(medium_label(Medium::Video), "Video");
    assert_eq!(medium_label(Medium::Book), "Book");
    assert_eq!(medium_label(Medium::Project), "Project");
    assert_eq!(medium_label(Medium::Course), "Course");
}

#[test]
fn palette_triage_keeps_the_rest_of_an_existing_batch_after_commit() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let first = inbox_item("First Inbox", "https://example.test/first", now);
    let second = inbox_item("Second Inbox", "https://example.test/second", now);
    let third = inbox_item("Third Search Item", "https://example.test/third", now);
    for item in [&first, &second, &third] {
        store.insert_capture(item, false).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    controller.toggle_batch(first.id);
    controller.toggle_batch(second.id);
    controller.select_inbox(third.id);
    controller.open_search();
    assert!(controller.set_search_query("third"));
    controller.search(now).unwrap();
    controller.search_select(third.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::TriageBatch(section.id)
    );
    assert_eq!(controller.triage_batch(section.id, now).unwrap(), 1);

    assert_eq!(controller.inbox_batch_count(), 2);
    assert!(controller.inbox_batch_contains(first.id));
    assert!(controller.inbox_batch_contains(second.id));
    assert!(!controller.inbox_batch_contains(third.id));
    assert!(!controller.item_action_in_flight(third.id));
    let filed = store.get_item(third.id).unwrap().expect("filed item");
    assert_eq!(filed.state, ItemState::Queued);
    assert_eq!(filed.section_id, Some(section.id));
}

#[test]
fn palette_triage_submits_once_for_held_or_repeated_enter() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let capture = inbox_item("Rust Inbox", "https://example.test/rust", now);
    store.insert_capture(&capture, false).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(capture.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert!(controller.lane_picker_open());

    // A held Enter does not submit; the first deliberate Enter does.
    assert_eq!(
        controller.handle_key("enter", false, KeyModifiers::default(), true),
        KeyAction::None
    );
    assert!(!controller.palette_triage_submitting());
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::TriageBatch(section.id)
    );
    assert!(controller.palette_triage_submitting());

    // Repeated Enter while the write is in flight is inert.
    assert_eq!(press(&mut controller, "enter", false), KeyAction::None);
    assert_eq!(
        controller.handle_key("enter", false, KeyModifiers::default(), true),
        KeyAction::None
    );

    assert_eq!(controller.triage_batch(section.id, now).unwrap(), 1);
    assert!(!controller.lane_picker_open());
    assert!(!controller.palette_triage_submitting());
    assert!(!controller.item_action_in_flight(capture.id));
}

#[test]
fn palette_triage_failure_keeps_the_picker_retryable() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let capture = inbox_item("Rust Inbox", "https://example.test/rust", now);
    store.insert_capture(&capture, false).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(capture.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::TriageBatch(section.id)
    );
    assert!(controller.palette_triage_submitting());

    // An unknown lane fails the write; the picker stays open and retryable.
    assert!(controller.triage_batch(SectionId::new(), now).is_err());
    assert!(controller.error().is_some());
    assert!(controller.lane_picker_open());
    assert!(!controller.palette_triage_submitting());
    assert!(!controller.item_action_in_flight(capture.id));

    // Retry reacquires the guard and succeeds.
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::TriageBatch(section.id)
    );
    assert!(controller.item_action_in_flight(capture.id));
    assert_eq!(controller.triage_batch(section.id, now).unwrap(), 1);
    assert!(!controller.lane_picker_open());
    assert!(!controller.item_action_in_flight(capture.id));
}

#[test]
fn a_refresh_that_removes_the_palette_triage_lane_restores_the_palette() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let capture = inbox_item("Rust Inbox", "https://example.test/rust", now);
    store.insert_capture(&capture, false).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(capture.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert!(controller.lane_picker_open());

    let refresh = Refresh {
        bench: controller.bench().clone(),
        inbox: controller.inbox().to_vec(),
        library: Vec::new(),
        sections: Vec::new(),
        inbox_extraction: std::collections::HashMap::new(),
        lane_counts: std::collections::HashMap::new(),
        reviews: controller.review().queue.clone(),
    };
    controller.apply_refresh(refresh);

    assert!(!controller.lane_picker_open());
    assert!(controller.search_palette_open());
    assert_eq!(controller.view(), View::Inbox);
    assert!(!controller.item_action_in_flight(capture.id));
    assert!(controller.inbox_batch_ids().is_empty());
    assert!(controller
        .search_palette()
        .notice
        .as_deref()
        .is_some_and(|notice| notice.contains("lane")));
    assert_eq!(controller.search_palette().query, "rust");
    assert_eq!(controller.search_palette().rows.len(), 1);
    assert_eq!(controller.search_palette().selected, Some(capture.id));
}

#[test]
fn palette_triage_without_a_lane_restores_the_palette_and_previous_view() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let capture = inbox_item("Rust Inbox", "https://example.test/rust", now);
    store.insert_capture(&capture, false).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    assert_eq!(controller.view(), View::Bench);
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(capture.id);

    assert!(!controller.search_triage_selected());
    assert!(controller.search_palette_open());
    assert_eq!(controller.view(), View::Bench);
    assert_eq!(controller.search_palette().previous_view, Some(View::Bench));
    assert!(!controller.lane_picker_open());
    assert!(!controller.item_action_in_flight(capture.id));
    assert_eq!(
        controller.search_palette().notice.as_deref(),
        Some("Create a lane before filing.")
    );
    assert_eq!(controller.search_palette().query, "rust");
    assert_eq!(controller.search_palette().rows.len(), 1);
    assert_eq!(controller.search_palette().selected, Some(capture.id));
}

#[test]
fn palette_does_not_copy_an_unrelated_notice_and_hints_use_cmd() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();

    // `t` on an empty Inbox has nothing to file and leaves a notice behind.
    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    assert_eq!(press(&mut controller, "t", false), KeyAction::None);
    assert!(controller.notice().is_some());
    controller.open_search();
    assert!(controller.search_palette().notice.is_none());
    assert!(SEARCH_PALETTE_HINTS.iter().any(|(key, _)| *key == "⌘T"));
    assert!(SEARCH_PALETTE_HINTS.iter().any(|(key, _)| *key == "⌘X"));
}

#[test]
fn leaving_detail_clears_the_route_id() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let book = queued_item("Rust Book", &section, 240, 1.0, now);
    store.insert_item(&book).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(book.id);
    controller.activate_search_selected(now).unwrap();
    assert_eq!(controller.view(), View::Detail);
    assert_eq!(controller.detail_item(), Some(book.id));

    assert_eq!(press(&mut controller, "escape", false), KeyAction::None);
    assert_eq!(controller.view(), View::Bench);
    assert_eq!(controller.detail_item(), None);

    controller.set_view(View::Inbox);
    assert_eq!(controller.detail_item(), None);
}

#[test]
fn a_stale_palette_triage_commit_restores_search_and_releases_the_guard() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let capture = inbox_item("Rust Inbox", "https://example.test/rust", now);
    store.insert_capture(&capture, false).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(capture.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::TriageBatch(section.id)
    );
    assert!(controller.palette_triage_submitting());
    assert!(!controller.palette_triage_pointer_allowed());
    assert!(!controller.begin_item_action(capture.id));

    let stale = controller.begin_action();
    let _newer = controller.begin_action();
    let refresh = Refresh {
        bench: controller.bench().clone(),
        inbox: controller.inbox().to_vec(),
        library: Vec::new(),
        sections: controller.sections().to_vec(),
        inbox_extraction: std::collections::HashMap::new(),
        lane_counts: std::collections::HashMap::new(),
        reviews: controller.review().queue.clone(),
    };
    let picker_generation = controller.lane_picker_generation();
    assert!(!controller.apply_triage_many_commit(
        stale,
        refresh,
        &[capture.id],
        Some(capture.id),
        Some(0),
        picker_generation,
    ));

    assert!(!controller.lane_picker_open());
    assert!(!controller.palette_triage_submitting());
    assert!(!controller.item_action_in_flight(capture.id));
    assert_eq!(controller.view(), View::Inbox);
    assert!(controller.search_palette_open());
    assert_eq!(controller.search_palette().query, "rust");
    // The write succeeded, so the triaged row is pruned from the restored palette.
    assert!(controller.search_palette().rows.is_empty());
    assert_eq!(controller.search_palette().selected, None);

    // The restored palette is still live: Enter and Esc both work.
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::SearchActivate
    );
    assert_eq!(press(&mut controller, "escape", false), KeyAction::None);
    assert_eq!(controller.view(), View::Inbox);
}

#[test]
fn palette_triage_holds_the_guard_until_the_commit_resolves() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let capture = inbox_item("Rust Inbox", "https://example.test/rust", now);
    store.insert_capture(&capture, false).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(capture.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::TriageBatch(section.id)
    );

    // The in-flight guard blocks a second action on the same item.
    assert!(!controller.begin_item_action(capture.id));
    assert!(!controller.palette_triage_pointer_allowed());
    assert_eq!(controller.triage_batch(section.id, now).unwrap(), 1);
    assert!(controller.palette_triage_pointer_allowed());
    assert!(controller.begin_item_action(capture.id));
    controller.finish_item_action(capture.id);
}

#[test]
fn cmd_k_during_palette_triage_keeps_the_original_previous_view() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let capture = inbox_item("Rust Inbox", "https://example.test/rust", now);
    store.insert_capture(&capture, false).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    assert_eq!(controller.view(), View::Bench);
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(capture.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert_eq!(controller.view(), View::Inbox);

    assert_eq!(press_cmd(&mut controller, "k"), KeyAction::None);
    assert!(controller.search_palette_open());
    assert_eq!(controller.search_palette().previous_view, Some(View::Bench));
    assert_eq!(controller.view(), View::Inbox);
    assert!(!controller.item_action_in_flight(capture.id));

    assert_eq!(press(&mut controller, "escape", false), KeyAction::None);
    assert_eq!(controller.view(), View::Bench);
}

#[test]
fn a_concurrent_batch_commit_does_not_abort_a_palette_triage() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let first = inbox_item("First Inbox", "https://example.test/first", now);
    let second = inbox_item("Second Inbox", "https://example.test/second", now);
    for item in [&first, &second] {
        store.insert_capture(item, false).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    let w0_ticket = controller.begin_action();

    controller.open_search();
    assert!(controller.set_search_query("second"));
    controller.search(now).unwrap();
    controller.search_select(second.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::TriageBatch(section.id)
    );
    let w1_ticket = controller.begin_action();
    controller.note_palette_triage_ticket(w1_ticket);
    let picker_generation = controller.lane_picker_generation();
    let refresh = Refresh {
        bench: controller.bench().clone(),
        inbox: controller.inbox().to_vec(),
        library: Vec::new(),
        sections: controller.sections().to_vec(),
        inbox_extraction: std::collections::HashMap::new(),
        lane_counts: std::collections::HashMap::new(),
        reviews: controller.review().queue.clone(),
    };

    // W0 resolves stale and then current without touching W1.
    assert!(!controller.apply_triage_many_commit(
        w0_ticket,
        refresh.clone(),
        &[first.id],
        Some(first.id),
        Some(0),
        picker_generation,
    ));
    assert!(controller.lane_picker_open());
    assert!(controller.palette_triage_submitting());
    assert!(controller.item_action_in_flight(second.id));

    let w0_current = controller.begin_action();
    assert!(controller.apply_triage_many_commit(
        w0_current,
        refresh.clone(),
        &[first.id],
        Some(first.id),
        Some(0),
        picker_generation,
    ));
    assert!(controller.lane_picker_open());
    assert!(controller.palette_triage_submitting());
    assert!(controller.item_action_in_flight(second.id));

    // W1 now resolves stale and cleans up only its own picker and guard.
    assert!(!controller.apply_triage_many_commit(
        w1_ticket,
        refresh,
        &[second.id],
        Some(second.id),
        Some(0),
        picker_generation,
    ));
    assert!(!controller.lane_picker_open());
    assert!(!controller.palette_triage_submitting());
    assert!(!controller.item_action_in_flight(second.id));
}

#[test]
fn a_concurrent_batch_failure_does_not_release_the_palette_guard() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let first = inbox_item("First Inbox", "https://example.test/first", now);
    let second = inbox_item("Second Inbox", "https://example.test/second", now);
    for item in [&first, &second] {
        store.insert_capture(item, false).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    let w0_ticket = controller.begin_action();
    controller.open_search();
    assert!(controller.set_search_query("second"));
    controller.search(now).unwrap();
    controller.search_select(second.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::TriageBatch(section.id)
    );
    let w1_ticket = controller.begin_action();
    controller.note_palette_triage_ticket(w1_ticket);

    // W0's failure does not match the palette item, so it changes nothing.
    controller.fail_palette_triage(Some(w0_ticket), &[first.id]);
    assert!(controller.palette_triage_submitting());
    assert!(controller.item_action_in_flight(second.id));
    assert!(!controller.item_action_in_flight(first.id));

    // W1's own failure releases only its guard.
    controller.fail_palette_triage(Some(w1_ticket), &[second.id]);
    assert!(!controller.palette_triage_submitting());
    assert!(!controller.item_action_in_flight(second.id));
    assert!(controller.lane_picker_open());
}

#[test]
fn a_second_palette_triage_cannot_orphan_the_first_guard() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let first = inbox_item("First Inbox", "https://example.test/first", now);
    let second = inbox_item("Second Inbox", "https://example.test/second", now);
    for item in [&first, &second] {
        store.insert_capture(item, false).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("first"));
    controller.search(now).unwrap();
    controller.search_select(first.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::TriageBatch(section.id)
    );
    let w1_ticket = controller.begin_action();
    controller.note_palette_triage_ticket(w1_ticket);

    // Cmd+K cancels the picker but keeps the in-flight guard; a second triage
    // must refuse rather than overwrite it.
    assert_eq!(press_cmd(&mut controller, "k"), KeyAction::None);
    assert!(controller.search_palette_open());
    assert!(controller.set_search_query("second"));
    controller.search(now).unwrap();
    controller.search_select(second.id);
    assert!(!controller.search_triage_selected());
    assert_eq!(
        controller.search_palette().notice.as_deref(),
        Some("Another filing is still being resolved.")
    );
    assert!(controller.item_action_in_flight(first.id));
    assert!(!controller.item_action_in_flight(second.id));

    // Resolving the first write releases exactly its guard.
    controller.fail_palette_triage(Some(w1_ticket), &[first.id]);
    assert!(!controller.item_action_in_flight(first.id));
}

#[test]
fn a_pointer_submitted_palette_triage_restores_on_success() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let first = inbox_item("First Inbox", "https://example.test/first", now);
    let second = inbox_item("Second Inbox", "https://example.test/second", now);
    let third = inbox_item("Third Inbox", "https://example.test/third", now);
    for item in [&first, &second, &third] {
        store.insert_capture(item, false).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    controller.toggle_batch(first.id);
    controller.toggle_batch(second.id);
    controller.select_inbox(first.id);

    controller.open_search();
    assert!(controller.set_search_query("third"));
    controller.search(now).unwrap();
    controller.search_select(third.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert!(!controller.palette_triage_submitting());

    // The picker lane click path marks submitting before the write starts.
    assert!(controller.begin_palette_triage_submit(section.id));
    assert!(controller.palette_triage_submitting());
    assert!(!controller.begin_palette_triage_submit(section.id));

    assert_eq!(controller.triage_batch(section.id, now).unwrap(), 1);
    assert!(!controller.lane_picker_open());
    assert!(!controller.palette_triage_submitting());
    assert!(!controller.item_action_in_flight(third.id));
    assert_eq!(controller.inbox_batch_count(), 2);
    assert!(controller.inbox_batch_contains(first.id));
    assert!(controller.inbox_batch_contains(second.id));
    assert_eq!(controller.selected_inbox_id(), Some(first.id));
    assert_eq!(
        store.get_item(third.id).unwrap().expect("filed").state,
        ItemState::Queued
    );

    // The first item can now start its own triage.
    controller.open_search();
    assert!(controller.set_search_query("first"));
    controller.search(now).unwrap();
    controller.search_select(first.id);
    assert!(controller.search_triage_selected());
    controller.close_lane_picker();
}

#[test]
fn a_lingering_palette_guard_does_not_block_an_inbox_batch() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let first = inbox_item("First Inbox", "https://example.test/first", now);
    let second = inbox_item("Second Inbox", "https://example.test/second", now);
    for item in [&first, &second] {
        store.insert_capture(item, false).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    controller.open_search();
    assert!(controller.set_search_query("first"));
    controller.search(now).unwrap();
    controller.search_select(first.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::TriageBatch(section.id)
    );
    let first_ticket = controller.begin_action();
    controller.note_palette_triage_ticket(first_ticket);
    assert_eq!(press_cmd(&mut controller, "k"), KeyAction::None);
    assert!(!controller.palette_triage_pending());
    assert!(controller.item_action_in_flight(first.id));
    controller.close_search();

    controller.set_view(View::Inbox);
    controller.toggle_batch(second.id);
    assert!(controller.prepare_triage_batch_submit(section.id, false));
    assert_eq!(controller.triage_batch(section.id, now).unwrap(), 1);
    assert_eq!(
        store.get_item(second.id).unwrap().expect("second").state,
        ItemState::Queued
    );
    assert!(controller.item_action_in_flight(first.id));

    controller.fail_palette_triage(Some(first_ticket), &[first.id]);
    assert!(!controller.item_action_in_flight(first.id));
}

#[test]
fn a_pruned_palette_batch_does_not_lock_the_palette() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let capture = inbox_item("Rust Inbox", "https://example.test/rust", now);
    store.insert_capture(&capture, false).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(capture.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert!(controller.lane_picker_open());

    // Prune the one-item batch while the picker is open, then submit.
    controller.toggle_batch(capture.id);
    assert_eq!(controller.inbox_batch_count(), 0);
    assert!(controller.begin_palette_triage_submit(section.id));
    assert_eq!(controller.triage_batch(section.id, now).unwrap(), 0);
    assert!(!controller.palette_triage_submitting());
    assert!(!controller.item_action_in_flight(capture.id));

    // Keys work again; Enter closes the empty picker.
    assert_eq!(press(&mut controller, "enter", false), KeyAction::None);
    assert!(!controller.lane_picker_open());
}

#[test]
fn a_palette_commit_without_its_restored_selection_falls_back() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let first = inbox_item("First Inbox", "https://example.test/first", now);
    let second = inbox_item("Second Inbox", "https://example.test/second", now);
    let third = inbox_item("Third Inbox", "https://example.test/third", now);
    for item in [&first, &second, &third] {
        store.insert_capture(item, false).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    controller.select_inbox(third.id);
    controller.open_search();
    assert!(controller.set_search_query("third"));
    controller.search(now).unwrap();
    controller.search_select(third.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::TriageBatch(section.id)
    );
    assert_eq!(controller.triage_batch(section.id, now).unwrap(), 1);

    assert_ne!(controller.selected_inbox_id(), Some(third.id));
    assert!(controller.selected_inbox_id().is_some());
}

#[test]
fn the_shell_pointer_gate_is_inert_and_does_not_resubmit() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let capture = inbox_item("Rust Inbox", "https://example.test/rust", now);
    store.insert_capture(&capture, false).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(capture.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);

    assert!(controller.prepare_triage_batch_submit(section.id, true));
    assert!(controller.palette_triage_submitting());
    assert!(!controller.prepare_triage_batch_submit(section.id, true));
    assert!(controller.prepare_triage_batch_submit(section.id, false));
    assert!(!controller.begin_palette_triage_submit(section.id));
    assert!(controller.palette_triage_submitting());
}

fn settings_service(home: &std::path::Path) -> (SettingsService, Arc<RwLock<Config>>) {
    let (config, token) = init(home).unwrap();
    let config = Arc::new(RwLock::new(config));
    let token = Arc::new(RwLock::new(token));
    let lock: ConfigLock = Arc::new(tokio::sync::Mutex::new(()));
    (
        SettingsService::new(home.to_path_buf(), Arc::clone(&config), token, lock),
        config,
    )
}

fn block_on<F: std::future::Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(future)
}

fn attach_settings(controller: &mut Controller, home: &std::path::Path) -> Arc<RwLock<Config>> {
    let (settings, config) = settings_service(home);
    controller.set_settings(Some(settings));
    config
}

#[test]
fn reader_typography_applies_immediately_and_survives_item_switches() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let first = article_queued_item("First", &lane, 5, 1.0, now);
    let second = article_queued_item("Second", &lane, 5, 2.0, now);
    store.insert_item(&first).unwrap();
    store.insert_item(&second).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    assert_eq!(controller.reader_font_size(), ReaderFontSize::Medium);
    assert_eq!(controller.reader_line_width(), ReaderLineWidth::Medium);

    controller.select_bench(first.id);
    controller.open_selected(now).unwrap();
    assert_eq!(controller.view(), View::Reader);
    assert_eq!(
        press(&mut controller, "-", false),
        KeyAction::ReaderFontSmaller
    );
    assert_eq!(controller.reader_font_size(), ReaderFontSize::Small);
    assert_eq!(
        press(&mut controller, "=", false),
        KeyAction::ReaderFontLarger
    );
    assert_eq!(controller.reader_font_size(), ReaderFontSize::Medium);
    assert_eq!(
        press(&mut controller, "+", false),
        KeyAction::ReaderFontLarger
    );
    assert_eq!(controller.reader_font_size(), ReaderFontSize::Large);
    assert_eq!(
        press(&mut controller, "[", false),
        KeyAction::ReaderWidthNarrower
    );
    assert_eq!(controller.reader_line_width(), ReaderLineWidth::Narrow);
    assert_eq!(
        press(&mut controller, "]", false),
        KeyAction::ReaderWidthWider
    );
    assert_eq!(controller.reader_line_width(), ReaderLineWidth::Medium);
    assert_eq!(
        press(&mut controller, "]", false),
        KeyAction::ReaderWidthWider
    );
    assert_eq!(controller.reader_line_width(), ReaderLineWidth::Wide);

    controller.close_reader(now + Duration::seconds(1)).unwrap();
    controller.select_bench(second.id);
    controller
        .open_selected(now + Duration::seconds(2))
        .unwrap();
    assert_eq!(controller.reader_font_size(), ReaderFontSize::Large);
    assert_eq!(controller.reader_line_width(), ReaderLineWidth::Wide);

    controller.set_reader_font_size(ReaderFontSize::Small);
    controller.set_reader_line_width(ReaderLineWidth::Narrow);
    controller.close_reader(now + Duration::seconds(3)).unwrap();
    controller.select_bench(first.id);
    controller
        .open_selected(now + Duration::seconds(4))
        .unwrap();
    assert_eq!(controller.reader_font_size(), ReaderFontSize::Small);
    assert_eq!(controller.reader_line_width(), ReaderLineWidth::Narrow);
}

#[test]
fn open_routes_articles_to_the_reader_and_other_media_to_detail() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let article = article_queued_item("Article", &lane, 5, 1.0, now);
    let book = queued_medium_item("Book", Medium::Book, None, &lane, 240, 2.0, now);
    store.insert_item(&article).unwrap();
    store.insert_item(&book).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(None);
    refresh_moment(&mut controller, now);
    controller.select_bench(article.id);
    controller.open_selected(now).unwrap();
    assert_eq!(controller.view(), View::Reader);
    assert!(controller.detail().is_none());

    controller.close_reader(now + Duration::seconds(1)).unwrap();
    controller.set_place(Place::Phone);
    refresh_moment(&mut controller, now);
    controller.select_bench(book.id);
    controller
        .open_selected(now + Duration::seconds(2))
        .unwrap();
    assert_eq!(controller.view(), View::Detail);
    assert_eq!(controller.detail_item(), Some(book.id));
    let detail = controller.detail().expect("book detail");
    assert_eq!(detail.item.id, book.id);
    assert_eq!(detail.section_name.as_deref(), Some("Study"));
    assert_eq!(detail.item.est_minutes, Some(240));
    assert_eq!(detail.item.state, ItemState::Queued);
    assert!((detail.item.priority - 2.0).abs() < 1e-9);
}

#[test]
fn detail_routes_from_the_live_selection_not_a_stale_id() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let first = queued_medium_item("First Book", Medium::Book, None, &lane, 240, 1.0, now);
    let second = queued_medium_item("Second Book", Medium::Book, None, &lane, 240, 2.0, now);
    store.insert_item(&first).unwrap();
    store.insert_item(&second).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(None);
    controller.set_place(Place::Phone);
    refresh_moment(&mut controller, now);
    controller.select_bench(first.id);
    controller.open_selected(now).unwrap();
    assert_eq!(controller.detail_item(), Some(first.id));

    assert_eq!(press(&mut controller, "escape", false), KeyAction::None);
    assert_eq!(controller.view(), View::Bench);
    assert_eq!(controller.detail_item(), None);

    controller.select_bench(second.id);
    controller
        .open_selected(now + Duration::seconds(1))
        .unwrap();
    assert_eq!(controller.detail_item(), Some(second.id));
    assert_eq!(
        controller.detail().map(|detail| detail.item.title.clone()),
        Some("Second Book".to_owned())
    );
}

#[test]
fn video_detail_opens_external_marks_watched_and_saves_a_hint() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Watch", 0);
    store.insert_section(&lane).unwrap();
    let video = queued_medium_item(
        "A Talk",
        Medium::Video,
        Some("https://example.test/talk"),
        &lane,
        45,
        1.0,
        now,
    );
    store.insert_item(&video).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(None);
    refresh_moment(&mut controller, now);
    controller.select_bench(video.id);
    controller.open_selected(now).unwrap();
    assert_eq!(controller.view(), View::Detail);
    assert_eq!(controller.detail_url(), Some("https://example.test/talk"));
    assert_eq!(
        press(&mut controller, "o", false),
        KeyAction::OpenDetailExternal
    );

    assert_eq!(
        press(&mut controller, "w", false),
        KeyAction::MarkDetailConsumed
    );
    controller
        .detail_mark_consumed(now + Duration::seconds(1))
        .unwrap();
    let consumed = store.get_item(video.id).unwrap().expect("video");
    assert_eq!(consumed.state, ItemState::Reading);
    assert!((consumed.progress - 1.0).abs() < 1e-9);
    assert_eq!(
        controller.detail().map(|detail| detail.item.progress),
        Some(1.0)
    );

    assert_eq!(press(&mut controller, "h", false), KeyAction::None);
    assert_eq!(controller.detail_active(), Some(DetailField::PositionHint));
    for key in ["1", "2", ":", "3", "0"] {
        assert_eq!(press(&mut controller, key, false), KeyAction::None);
    }
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::SaveDetailField
    );
    controller
        .detail_save_active(now + Duration::seconds(2))
        .unwrap();
    let hinted = store.get_item(video.id).unwrap().expect("video");
    assert_eq!(hinted.position_hint.as_deref(), Some("12:30"));
    assert_eq!(
        controller
            .detail()
            .map(|detail| detail.position_input.clone()),
        Some("12:30".to_owned())
    );

    // The hint survives a fresh route through the live selection.
    controller.close_detail();
    controller
        .open_selected(now + Duration::seconds(3))
        .unwrap();
    assert_eq!(
        controller
            .detail()
            .map(|detail| detail.position_input.clone()),
        Some("12:30".to_owned())
    );
}

#[test]
fn course_detail_saves_a_percent_while_queued_and_rejects_out_of_range() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let course = queued_medium_item("A Course", Medium::Course, None, &lane, 600, 1.0, now);
    store.insert_item(&course).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(None);
    controller.set_place(Place::Desk);
    refresh_moment(&mut controller, now);
    controller.select_bench(course.id);
    controller.open_selected(now).unwrap();
    assert_eq!(press(&mut controller, "g", false), KeyAction::None);
    assert_eq!(controller.detail_active(), Some(DetailField::Progress));
    controller.detail_mut().unwrap().progress_input = "40%".to_owned();
    controller
        .detail_save_active(now + Duration::seconds(1))
        .unwrap();

    let saved = store.get_item(course.id).unwrap().expect("course");
    assert!((saved.progress - 0.4).abs() < 1e-9);
    assert_eq!(
        saved.state,
        ItemState::Queued,
        "progress does not change state"
    );
    assert!((controller.detail().unwrap().item.progress - 0.4).abs() < 1e-9);

    controller.detail_begin_edit(DetailField::Progress);
    controller.detail_mut().unwrap().progress_input = "140".to_owned();
    controller
        .detail_save_active(now + Duration::seconds(2))
        .unwrap();
    assert_eq!(
        controller.detail().unwrap().error.as_deref(),
        Some("Enter a whole percent from 0 to 100.")
    );
    let unchanged = store.get_item(course.id).unwrap().expect("course");
    assert!((unchanged.progress - 0.4).abs() < 1e-9);
}

#[test]
fn book_detail_saves_page_progress_and_rejects_invalid_bounds() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Read", 0);
    store.insert_section(&lane).unwrap();
    let book = queued_medium_item("A Book", Medium::Book, None, &lane, 600, 1.0, now);
    store.insert_item(&book).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(None);
    controller.set_place(Place::Phone);
    refresh_moment(&mut controller, now);
    controller.select_bench(book.id);
    controller.open_selected(now).unwrap();
    assert_eq!(press(&mut controller, "g", false), KeyAction::None);
    assert_eq!(controller.detail_active(), Some(DetailField::Page));
    for key in ["1", "5", "0"] {
        assert_eq!(press(&mut controller, key, false), KeyAction::None);
    }
    assert_eq!(press(&mut controller, "escape", false), KeyAction::None);
    assert_eq!(controller.detail_active(), None);
    assert_eq!(press(&mut controller, "g", false), KeyAction::None);
    // A cancelled edit restarts from the committed (empty) value.
    assert_eq!(
        controller.detail().map(|detail| detail.page_input.clone()),
        Some(String::new())
    );
    for key in ["1", "5", "0"] {
        assert_eq!(press(&mut controller, key, false), KeyAction::None);
    }
    controller.detail_begin_edit(DetailField::TotalPages);
    for key in ["3", "0", "0"] {
        assert_eq!(press(&mut controller, key, false), KeyAction::None);
    }
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::SaveDetailField
    );
    controller
        .detail_save_active(now + Duration::seconds(1))
        .unwrap();

    let saved = store.get_item(book.id).unwrap().expect("book");
    assert_eq!(saved.total_pages, Some(300));
    assert!((saved.progress - 0.5).abs() < 1e-9);
    assert_eq!(saved.position_hint.as_deref(), Some("p. 150 / 300"));
    let detail = controller.detail().expect("book detail");
    assert_eq!(detail.item.total_pages, Some(300));
    assert!((detail.item.progress - 0.5).abs() < 1e-9);

    // A page beyond the total is rejected before any write.
    controller.detail_begin_edit(DetailField::Page);
    controller.detail_mut().unwrap().page_input = "400".to_owned();
    controller
        .detail_save_active(now + Duration::seconds(2))
        .unwrap();
    assert!(controller.detail().unwrap().error.is_some());
    let unchanged = store.get_item(book.id).unwrap().expect("book");
    assert_eq!(unchanged.total_pages, Some(300));
    assert!((unchanged.progress - 0.5).abs() < 1e-9);
    assert_eq!(controller.detail_active(), Some(DetailField::Page));
}

#[test]
fn project_detail_saves_notes_and_completes_back_to_the_bench() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Build", 0);
    store.insert_section(&lane).unwrap();
    let project = queued_medium_item("Ship It", Medium::Project, None, &lane, 30, 1.0, now);
    store.insert_item(&project).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(None);
    refresh_moment(&mut controller, now);
    controller.select_bench(project.id);
    controller.open_selected(now).unwrap();
    assert_eq!(press(&mut controller, "n", false), KeyAction::None);
    assert_eq!(controller.detail_active(), Some(DetailField::Notes));
    for key in ["S", "h", "i", "p", " ", "v", "1"] {
        assert_eq!(press(&mut controller, key, false), KeyAction::None);
    }
    // While a field owns the keyboard, `x` is text, not a completion.
    assert_eq!(press(&mut controller, "x", false), KeyAction::None);
    assert_eq!(controller.view(), View::Detail);
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::SaveDetailField
    );
    controller
        .detail_save_active(now + Duration::seconds(1))
        .unwrap();
    assert!(controller.error().is_none());
    let saved = store.get_item(project.id).unwrap().expect("project");
    assert_eq!(saved.notes.as_deref(), Some("Ship v1x"));

    // A fresh controller reloads the note into the detail inputs.
    let mut reopened = Controller::open(&home).unwrap();
    reopened.set_minutes_manual(None);
    refresh_moment(&mut reopened, now);
    reopened.select_bench(project.id);
    reopened.open_selected(now + Duration::seconds(2)).unwrap();
    assert_eq!(
        reopened.detail().map(|detail| detail.notes_input.clone()),
        Some("Ship v1x".to_owned())
    );

    assert_eq!(
        press(&mut reopened, "x", false),
        KeyAction::CompleteSelected
    );
    reopened
        .complete_selected(now + Duration::seconds(3))
        .unwrap();
    assert_eq!(reopened.view(), View::Bench);
    assert!(reopened.detail_item().is_none());
    assert_eq!(
        store.get_item(project.id).unwrap().expect("project").state,
        ItemState::Done
    );
}

#[test]
fn detail_writes_refuse_done_and_archived_items() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Build", 0);
    store.insert_section(&lane).unwrap();
    let mut done = queued_medium_item("Done Project", Medium::Project, None, &lane, 30, 1.0, now);
    done.state = ItemState::Done;
    let mut archived = queued_medium_item("Archived Book", Medium::Book, None, &lane, 60, 2.0, now);
    archived.state = ItemState::Archived;
    archived.notes = Some("keep".to_owned());
    store.insert_item(&done).unwrap();
    store.insert_item(&archived).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.open_detail(done.id, now).unwrap();
    assert_eq!(
        controller.detail().map(|detail| detail.item.state),
        Some(ItemState::Done)
    );
    controller.detail_begin_edit(DetailField::Notes);
    controller.detail_mut().unwrap().notes_input = "late note".to_owned();
    let error = controller
        .detail_save_active(now + Duration::seconds(1))
        .expect_err("done notes are refused");
    assert!(matches!(
        error,
        DesktopError::DetailWriteNotAllowed(ItemState::Done)
    ));
    assert_eq!(
        controller.detail().map(|detail| detail.item.state),
        Some(ItemState::Done)
    );
    assert_eq!(store.get_item(done.id).unwrap().expect("done").notes, None);

    // Archived items are inspectable but every detail write is refused.
    controller.open_detail(archived.id, now).unwrap();
    controller.detail_begin_edit(DetailField::Page);
    controller.detail_mut().unwrap().page_input = "1".to_owned();
    controller.detail_mut().unwrap().total_input = "10".to_owned();
    let error = controller
        .detail_save_active(now + Duration::seconds(2))
        .expect_err("archived pages are refused");
    assert!(matches!(
        error,
        DesktopError::Store(StoreError::PagesNotAllowed(ItemState::Archived))
    ));
    let item = store.get_item(archived.id).unwrap().expect("archived");
    assert_eq!(item.total_pages, None);
    assert_eq!(item.notes.as_deref(), Some("keep"));
}

#[test]
fn settings_focus_star_sets_and_clears_the_single_focus() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let first = section("Study", 0);
    let second = section("Read", 1);
    store.insert_section(&first).unwrap();
    store.insert_section(&second).unwrap();
    let item = queued_item("Work", &first, 5, 1.0, now);
    store.insert_item(&item).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    assert!(controller.focus_section().is_none());
    controller.toggle_section_focus(first.id, now).unwrap();
    assert_eq!(
        controller.focus_section().map(|section| section.id),
        Some(first.id)
    );
    assert_eq!(
        controller
            .sections()
            .iter()
            .filter(|section| section.is_focus)
            .count(),
        1
    );

    controller.toggle_section_focus(second.id, now).unwrap();
    assert_eq!(
        controller.focus_section().map(|section| section.id),
        Some(second.id)
    );
    assert_eq!(
        controller
            .sections()
            .iter()
            .filter(|section| section.is_focus)
            .count(),
        1
    );

    controller.toggle_section_focus(second.id, now).unwrap();
    assert!(controller.focus_section().is_none());
    assert!(controller
        .sections()
        .iter()
        .all(|section| !section.is_focus));
}

fn detail_book_controller(
    now: OffsetDateTime,
) -> (tempfile::TempDir, Store, Controller, Item, Item) {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Read", 0);
    store.insert_section(&lane).unwrap();
    let book = queued_medium_item("A Book", Medium::Book, None, &lane, 600, 1.0, now);
    let other = queued_medium_item("Other Book", Medium::Book, None, &lane, 300, 2.0, now);
    store.insert_item(&book).unwrap();
    store.insert_item(&other).unwrap();
    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(None);
    controller.set_place(Place::Phone);
    refresh_moment(&mut controller, now);
    (dir, store, controller, book, other)
}

#[test]
fn mark_consumed_is_inert_for_books_and_projects() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Mixed", 0);
    store.insert_section(&lane).unwrap();
    let book = queued_medium_item("A Book", Medium::Book, None, &lane, 240, 1.0, now);
    let project = queued_medium_item("A Project", Medium::Project, None, &lane, 30, 2.0, now);
    store.insert_item(&book).unwrap();
    store.insert_item(&project).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(None);
    controller.set_place(Place::Phone);
    refresh_moment(&mut controller, now);
    for id in [book.id, project.id] {
        controller.open_detail(id, now).unwrap();
        // The key arm never asks the shell to write for these media.
        assert_eq!(press(&mut controller, "w", false), KeyAction::None);
        controller
            .detail_mark_consumed(now + Duration::seconds(1))
            .unwrap();
        let after = store.get_item(id).unwrap().expect("item");
        assert_eq!(after.state, ItemState::Queued);
        assert!(after.progress.abs() < 1e-9);
        assert_eq!(after.last_opened_at, None);
    }
}

#[test]
fn the_service_refuses_mark_consumed_for_non_video_paper_media() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Mixed", 0);
    store.insert_section(&lane).unwrap();
    let book = queued_medium_item("A Book", Medium::Book, None, &lane, 240, 1.0, now);
    let article = article_queued_item("An Article", &lane, 5, 2.0, now);
    let video = queued_medium_item(
        "A Talk",
        Medium::Video,
        Some("https://example.test/talk"),
        &lane,
        30,
        3.0,
        now,
    );
    for item in [&book, &article, &video] {
        store.insert_item(item).unwrap();
    }
    let service = DesktopService::open(&home).unwrap();
    for id in [book.id, article.id] {
        let error = service.mark_consumed(id, now).expect_err("wrong medium");
        assert!(matches!(error, DesktopError::DetailActionNotAllowed(_)));
        assert_eq!(
            store.get_item(id).unwrap().expect("item").state,
            ItemState::Queued
        );
    }
    service.mark_consumed(video.id, now).unwrap();
    let consumed = store.get_item(video.id).unwrap().expect("video");
    assert_eq!(consumed.state, ItemState::Reading);
    assert!((consumed.progress - 1.0).abs() < 1e-9);
}

#[test]
fn a_detail_write_commit_after_leaving_detail_never_reenters_it() {
    let now = OffsetDateTime::now_utc();
    let (_dir, store, mut controller, book, _other) = detail_book_controller(now);
    controller.open_detail(book.id, now).unwrap();
    let ticket = controller.begin_action();
    let service = DesktopService::open(controller.home()).unwrap();
    let (snapshot, refresh) = background::detail_set_pages(
        &service,
        book.id,
        10,
        100,
        &controller.moment(),
        now + Duration::seconds(1),
    )
    .unwrap();
    assert_eq!(press(&mut controller, "escape", false), KeyAction::None);
    assert_eq!(controller.view(), View::Bench);
    assert!(!controller.apply_detail_write_commit(ticket, snapshot, refresh));
    assert_eq!(controller.view(), View::Bench);
    assert!(controller.detail().is_none());
    // The write itself did land.
    assert_eq!(
        store.get_item(book.id).unwrap().expect("book").total_pages,
        Some(100)
    );
}

#[test]
fn a_detail_load_commit_after_switching_screens_is_dropped() {
    let now = OffsetDateTime::now_utc();
    let (_dir, _store, mut controller, book, _other) = detail_book_controller(now);
    let ticket = controller.begin_action();
    let service = DesktopService::open(controller.home()).unwrap();
    let (snapshot, refresh) =
        background::detail(&service, book.id, &controller.moment(), now).unwrap();
    controller.set_view(View::Inbox);
    assert!(!controller.apply_detail_commit(ticket, snapshot, refresh));
    assert_eq!(controller.view(), View::Inbox);
    assert!(controller.detail().is_none());
}

#[test]
fn closing_detail_with_the_back_action_invalidates_an_in_flight_load() {
    let now = OffsetDateTime::now_utc();
    let (_dir, _store, mut controller, book, _other) = detail_book_controller(now);
    let ticket = controller.begin_action();
    let service = DesktopService::open(controller.home()).unwrap();
    let (snapshot, refresh) =
        background::detail(&service, book.id, &controller.moment(), now).unwrap();
    controller.close_detail();
    assert!(!controller.apply_detail_commit(ticket, snapshot, refresh));
    assert_eq!(controller.view(), View::Bench);
    assert!(controller.detail().is_none());
}

#[test]
fn a_write_for_item_a_cannot_touch_item_b_detail() {
    let now = OffsetDateTime::now_utc();
    let (_dir, _store, mut controller, book, other) = detail_book_controller(now);
    controller.open_detail(book.id, now).unwrap();
    let ticket = controller.begin_action();
    let service = DesktopService::open(controller.home()).unwrap();
    let (snapshot, refresh) = background::detail_set_pages(
        &service,
        book.id,
        10,
        100,
        &controller.moment(),
        now + Duration::seconds(1),
    )
    .unwrap();
    controller
        .open_detail(other.id, now + Duration::seconds(2))
        .unwrap();
    assert!(!controller.apply_detail_write_commit(ticket, snapshot, refresh));
    assert_eq!(controller.detail_item(), Some(other.id));
    assert_eq!(controller.view(), View::Detail);
    assert_eq!(
        controller.detail().map(|detail| detail.item.total_pages),
        Some(None)
    );
}

#[test]
fn pasted_text_goes_to_the_active_detail_field_without_newlines() {
    let now = OffsetDateTime::now_utc();
    let (_dir, _store, mut controller, book, _other) = detail_book_controller(now);
    controller.open_detail(book.id, now).unwrap();
    // Nothing is active: the paste is not consumed and nothing is edited.
    assert!(!controller.append_detail_text("123"));
    assert_eq!(press(&mut controller, "g", false), KeyAction::None);
    assert!(controller.append_detail_text("1\n2\r\n3"));
    assert_eq!(
        controller.detail().map(|detail| detail.page_input.clone()),
        Some("123".to_owned())
    );
    assert!(controller.url_input().is_empty());
    assert!(!controller.url_editing());
}

#[test]
fn a_rejected_page_edit_restarts_from_the_committed_values() {
    let now = OffsetDateTime::now_utc();
    let (_dir, store, mut controller, book, _other) = detail_book_controller(now);
    controller.open_detail(book.id, now).unwrap();
    store.set_pages(book.id, 40, 200, now).unwrap();
    controller
        .open_detail(book.id, now + Duration::seconds(1))
        .unwrap();
    assert_eq!(press(&mut controller, "g", false), KeyAction::None);
    controller.detail_mut().unwrap().page_input = "999".to_owned();
    controller.detail_mut().unwrap().total_input = "5".to_owned();
    controller
        .detail_save_active(now + Duration::seconds(2))
        .unwrap();
    assert!(controller.detail().unwrap().error.is_some());
    assert_eq!(press(&mut controller, "escape", false), KeyAction::None);
    assert_eq!(press(&mut controller, "g", false), KeyAction::None);
    let detail = controller.detail().expect("detail");
    assert_eq!(detail.page_input, "40");
    assert_eq!(detail.total_input, "200");
}

#[test]
fn blank_project_notes_are_stored_as_null() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Build", 0);
    store.insert_section(&lane).unwrap();
    let mut project = queued_medium_item("Ship It", Medium::Project, None, &lane, 30, 1.0, now);
    project.notes = Some("old".to_owned());
    store.insert_item(&project).unwrap();
    let mut controller = Controller::open(&home).unwrap();
    controller.open_detail(project.id, now).unwrap();
    assert_eq!(press(&mut controller, "n", false), KeyAction::None);
    controller.detail_mut().unwrap().notes_input = "  \n ".to_owned();
    controller
        .detail_save_active(now + Duration::seconds(1))
        .unwrap();
    assert_eq!(store.get_item(project.id).unwrap().expect("p").notes, None);
    assert_eq!(
        controller.detail().map(|detail| detail.item.notes.clone()),
        Some(None)
    );
}

#[test]
fn reader_typography_persists_latest_wins_with_one_write_in_flight() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut controller = Controller::open(&home).unwrap();
    assert_eq!(controller.reader_font_size(), ReaderFontSize::Medium);

    controller.set_reader_font_size(ReaderFontSize::Large);
    let first = controller.request_reader_persist().expect("first write");
    assert_eq!(first.0, ReaderFontSize::Large);

    // Two more quick steps queue behind the in-flight write.
    controller.set_reader_font_size(ReaderFontSize::Small);
    assert_eq!(controller.request_reader_persist(), None);
    controller.set_reader_font_size(ReaderFontSize::Medium);
    assert_eq!(controller.request_reader_persist(), None);

    // A stale settings snapshot (the in-flight value) cannot clobber the live value.
    assert!(!controller.sync_reader_settings(ReaderFontSize::Large, ReaderLineWidth::Medium));
    assert_eq!(controller.reader_font_size(), ReaderFontSize::Medium);

    // Completion promotes the newest value exactly once.
    let next = controller.finish_reader_persist().expect("queued write");
    assert_eq!(next.0, ReaderFontSize::Medium);
    assert_eq!(controller.finish_reader_persist(), None);

    // Idle again: a config snapshot is authoritative.
    assert!(controller.sync_reader_settings(ReaderFontSize::Small, ReaderLineWidth::Wide));
    assert_eq!(controller.reader_font_size(), ReaderFontSize::Small);
    assert_eq!(controller.reader_line_width(), ReaderLineWidth::Wide);
}

fn section(name: &str, position: i32) -> Section {
    Section {
        id: SectionId::new(),
        name: name.to_owned(),
        kind: SectionKind::Evergreen,
        position,
        is_focus: false,
        colour: None,
    }
}

fn queued_medium_item(
    title: &str,
    medium: Medium,
    url: Option<&str>,
    section: &Section,
    est_minutes: u32,
    priority: f64,
    at: OffsetDateTime,
) -> Item {
    let mut item = Item::new(
        ItemId::new(),
        NewItem {
            url: url.map(str::to_owned),
            title: title.to_owned(),
            medium,
            section_id: Some(section.id),
            est_minutes: Some(est_minutes),
        },
        at,
    )
    .unwrap();
    item.priority = priority;
    item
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

fn article_queued_item(
    title: &str,
    section: &Section,
    est_minutes: u32,
    priority: f64,
    at: OffsetDateTime,
) -> Item {
    let mut item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(format!("https://example.test/{title}")),
            title: title.to_owned(),
            medium: Medium::Article,
            section_id: Some(section.id),
            est_minutes: Some(est_minutes),
        },
        at,
    )
    .unwrap();
    item.priority = priority;
    item
}

fn inbox_item(title: &str, url: &str, at: OffsetDateTime) -> Item {
    Item::new(
        ItemId::new(),
        NewItem {
            url: Some(url.to_owned()),
            title: title.to_owned(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        at,
    )
    .unwrap()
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
#[allow(clippy::too_many_lines)]
fn m6_acceptance_flow_focus_reorder_triage_search_book_project_complete() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let study = section("Study", 0);
    let read = section("Read", 1);
    store.insert_section(&study).unwrap();
    store.insert_section(&read).unwrap();
    let first = queued_item("alpha", &study, 5, 1.0, now);
    let second = queued_item("bravo", &study, 5, 2.0, now);
    let third = queued_item("charlie", &study, 5, 3.0, now);
    let book = queued_medium_item("Zebra Book", Medium::Book, None, &read, 600, 1.0, now);
    let project = queued_medium_item("Yak Project", Medium::Project, None, &read, 30, 2.0, now);
    for item in [&first, &second, &third, &book, &project] {
        store.insert_item(item).unwrap();
    }
    let inbox_a = inbox_item("Inbox A", "https://example.test/a", now);
    let inbox_b = inbox_item(
        "Inbox B",
        "https://example.test/b",
        now + Duration::seconds(1),
    );
    let inbox_c = inbox_item(
        "Inbox C",
        "https://example.test/c",
        now + Duration::seconds(2),
    );
    for item in [&inbox_a, &inbox_b, &inbox_c] {
        store.insert_item(item).unwrap();
    }

    let mut controller = Controller::open(&home).unwrap();
    let config = attach_settings(&mut controller, &home);
    controller.set_minutes_manual(Some(60));
    refresh_moment(&mut controller, now);

    // 1. Focus the Read lane from a selected row with `f`.
    controller.select_bench(project.id);
    assert_eq!(press(&mut controller, "f", false), KeyAction::ToggleFocus);
    controller.toggle_focus(now).unwrap();
    let sections = store.list_sections().unwrap();
    assert_eq!(sections.iter().filter(|s| s.is_focus).count(), 1);
    assert!(sections.iter().find(|s| s.id == read.id).unwrap().is_focus);
    assert_eq!(
        controller.focus_section().map(|s| s.name.as_str()),
        Some("Read")
    );
    assert!(controller.error().is_none());

    // 2. Shift+J moves a queued Study item down; Shift+K moves it back.
    controller.select_bench(first.id);
    assert_eq!(
        press_shift(&mut controller, "J"),
        KeyAction::MoveSelected(MoveDirection::Down)
    );
    assert_eq!(
        controller.move_selected(MoveDirection::Down, now).unwrap(),
        MoveOutcome::Moved
    );
    let lane_ids = |store: &Store| -> Vec<ItemId> {
        store
            .lane_items(study.id)
            .unwrap()
            .iter()
            .map(|item| item.id)
            .collect()
    };
    assert_eq!(lane_ids(&store), vec![second.id, first.id, third.id]);
    assert_eq!(controller.selected_bench_id(), Some(first.id));
    assert_eq!(
        press_shift(&mut controller, "K"),
        KeyAction::MoveSelected(MoveDirection::Up)
    );
    controller.move_selected(MoveDirection::Up, now).unwrap();
    assert_eq!(lane_ids(&store), vec![first.id, second.id, third.id]);
    assert_eq!(controller.selected_bench_id(), Some(first.id));
    controller.select_bench(first.id);
    assert_eq!(
        controller.move_selected(MoveDirection::Down, now).unwrap(),
        MoveOutcome::Moved
    );
    assert_eq!(lane_ids(&store), vec![second.id, first.id, third.id]);

    // 3. Batch-triage the two newest (inbox lists newest first) inbox items into Study via Space + t + picker.
    controller.set_view(View::Inbox);
    assert_eq!(press(&mut controller, "space", false), KeyAction::None);
    assert_eq!(press(&mut controller, "j", false), KeyAction::None);
    assert_eq!(press(&mut controller, "space", false), KeyAction::None);
    assert_eq!(controller.inbox_batch_count(), 2);
    assert_eq!(press(&mut controller, "t", false), KeyAction::None);
    assert!(controller.lane_picker_open());
    assert_eq!(
        controller
            .lane_picker_section()
            .map(|section| section.name.as_str()),
        Some("Study")
    );
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::TriageBatch(study.id)
    );
    assert_eq!(controller.triage_batch(study.id, now).unwrap(), 2);
    assert_eq!(controller.inbox().len(), 1);
    assert_eq!(controller.inbox().first().map(|i| i.id), Some(inbox_a.id));
    // The inbox keeps a selection: the remaining row, not nothing.
    assert_eq!(controller.selected_inbox_id(), Some(inbox_a.id));
    assert_eq!(controller.inbox_batch_count(), 0);
    // Triaged rows land at the tail of their (unknown-estimate) group, in
    // input order, after the known-estimate Study items.
    assert_eq!(
        lane_ids(&store),
        vec![second.id, first.id, third.id, inbox_c.id, inbox_b.id]
    );
    let priorities: Vec<f64> = store
        .lane_items(study.id)
        .unwrap()
        .iter()
        .map(|item| item.priority)
        .collect();
    // Priority order is the store order: each estimate group is ascending and
    // the second triaged row ranks after the first within the unknown group.
    assert!(priorities[0] < priorities[1] && priorities[1] < priorities[2]);
    assert!(priorities[3] < priorities[4]);
    for id in [inbox_c.id, inbox_b.id] {
        let stored = store.get_item(id).unwrap().expect("triaged item");
        assert_eq!(stored.section_id, Some(study.id));
        assert_eq!(stored.state, ItemState::Queued);
    }
    let untouched = store.get_item(inbox_a.id).unwrap().expect("inbox item");
    assert_eq!(untouched.state, ItemState::Inbox);
    assert_eq!(untouched.section_id, None);
    assert_eq!(config.blocking_read().default_section_id, Some(study.id));
    assert!(controller.error().is_none());

    // 4. Cmd+K opens the palette; plain typing searches.
    controller.set_view(View::Bench);
    assert_eq!(press_cmd(&mut controller, "k"), KeyAction::None);
    assert!(controller.search_palette_open());
    for key in ["z", "e", "b", "r", "a"] {
        assert_eq!(press(&mut controller, key, false), KeyAction::SearchPalette);
    }
    assert_eq!(controller.search_palette().query, "zebra");
    assert_eq!(controller.search(now).unwrap(), 1);
    assert_eq!(controller.search_palette().selected, Some(book.id));

    // 5. Enter opens the book in Detail; update pages and total.
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::SearchActivate
    );
    controller.activate_search_selected(now).unwrap();
    assert!(!controller.search_palette_open());
    assert_eq!(controller.view(), View::Detail);
    assert_eq!(controller.detail_item(), Some(book.id));
    controller.detail_begin_edit(DetailField::TotalPages);
    for key in ["2", "0", "0"] {
        press(&mut controller, key, false);
    }
    controller
        .detail_save_active(now + Duration::seconds(1))
        .unwrap();
    controller.detail_begin_edit(DetailField::Page);
    for key in ["5", "0"] {
        press(&mut controller, key, false);
    }
    controller
        .detail_save_active(now + Duration::seconds(2))
        .unwrap();
    let saved = store.get_item(book.id).unwrap().expect("book");
    assert_eq!(saved.total_pages, Some(200));
    assert!((saved.progress - 0.25).abs() < 1e-9);
    assert_eq!(saved.position_hint.as_deref(), Some("p. 50 / 200"));
    assert_eq!(controller.detail_item(), Some(book.id));
    assert!(controller.error().is_none());

    // 6. Back to the bench, open the project, and edit its notes.
    assert_eq!(press(&mut controller, "escape", false), KeyAction::None);
    assert_eq!(controller.view(), View::Bench);
    controller.select_bench(project.id);
    assert_eq!(controller.selected_bench_id(), Some(project.id));
    controller
        .open_selected(now + Duration::seconds(3))
        .unwrap();
    assert_eq!(controller.view(), View::Detail);
    assert_eq!(controller.detail_item(), Some(project.id));
    assert_eq!(press(&mut controller, "n", false), KeyAction::None);
    for key in ["d", "o", "n", "e"] {
        press(&mut controller, key, false);
    }
    controller
        .detail_save_active(now + Duration::seconds(4))
        .unwrap();
    let noted = store.get_item(project.id).unwrap().expect("project");
    assert_eq!(noted.notes.as_deref(), Some("done"));
    assert_eq!(noted.state, ItemState::Queued);

    // 7. Complete the project with `x`.
    let before = entry_ids(&controller);
    let old_index = before.iter().position(|id| *id == project.id).unwrap();
    assert_eq!(
        press(&mut controller, "x", false),
        KeyAction::CompleteSelected
    );
    controller
        .complete_selected(now + Duration::seconds(5))
        .unwrap();
    assert_eq!(controller.view(), View::Bench);
    assert!(controller.detail_item().is_none());
    // The bench selects the successor: the row that took the project's place,
    // or the preceding row when it was last.
    let after = entry_ids(&controller);
    let successor = after
        .get(old_index)
        .or_else(|| old_index.checked_sub(1).and_then(|i| after.get(i)))
        .copied();
    assert!(successor.is_some());
    assert_eq!(controller.selected_bench_id(), successor);
    let done = store.get_item(project.id).unwrap().expect("project");
    assert_eq!(done.state, ItemState::Done);
    assert!(!entry_ids(&controller).contains(&project.id));
    assert_eq!(
        store.get_item(book.id).unwrap().expect("book").state,
        ItemState::Queued
    );
    assert!(controller.error().is_none());
    // Earlier work is intact after completion.
    assert_eq!(lane_ids(&store).len(), 5);
    assert!(store
        .list_sections()
        .unwrap()
        .iter()
        .any(|s| s.id == read.id && s.is_focus));
}

fn reader_over_palette_controller(
    now: OffsetDateTime,
) -> (tempfile::TempDir, Store, Controller, Item, Item, Item, Item) {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let first = article_queued_item("Rust Ownership", &lane, 9, 1.0, now);
    let second = article_queued_item("Rust Lifetimes", &lane, 9, 2.0, now);
    let book = queued_item("Rust Book", &lane, 240, 3.0, now);
    let capture = inbox_item("Rust Inbox Item", "https://example.test/rust", now);
    store.insert_item(&first).unwrap();
    store.insert_item(&second).unwrap();
    store.insert_item(&book).unwrap();
    store.insert_capture(&capture, false).unwrap();
    let mut controller = Controller::open(&home).unwrap();
    controller.select_bench(first.id);
    controller.open_selected(now).unwrap();
    assert_eq!(controller.view(), View::Reader);
    controller.record_scroll(0.4, now).unwrap();
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    (dir, store, controller, first, second, book, capture)
}

fn stored_progress(store: &Store, id: ItemId) -> f64 {
    store.get_item(id).unwrap().expect("item").progress
}

#[test]
fn palette_complete_on_the_open_reader_item_flushes_progress_and_closes_the_reader() {
    let now = OffsetDateTime::now_utc();
    let (_dir, store, mut controller, first, ..) = reader_over_palette_controller(now);
    controller.search_select(first.id);
    assert_eq!(press_cmd(&mut controller, "x"), KeyAction::SearchComplete);
    controller
        .complete_search_selected(now + Duration::seconds(1))
        .unwrap();

    assert_ne!(controller.view(), View::Reader);
    assert_eq!(controller.reader_id(), None);
    assert!(controller.error().is_none());
    let done = store.get_item(first.id).unwrap().expect("first");
    assert_eq!(done.state, ItemState::Done);
    assert!((done.progress - 0.4).abs() < 1e-9);
}

#[test]
fn palette_enter_on_another_article_flushes_the_first_before_opening() {
    let now = OffsetDateTime::now_utc();
    let (_dir, store, mut controller, first, second, ..) = reader_over_palette_controller(now);
    controller.search_select(second.id);
    controller
        .activate_search_selected(now + Duration::seconds(1))
        .unwrap();

    assert_eq!(controller.view(), View::Reader);
    assert_eq!(controller.reader_id(), Some(second.id));
    assert!((stored_progress(&store, first.id) - 0.4).abs() < 1e-9);
}

#[test]
fn palette_enter_on_a_detail_item_closes_the_reader_session() {
    let now = OffsetDateTime::now_utc();
    let (_dir, store, mut controller, first, _second, book, _capture) =
        reader_over_palette_controller(now);
    controller.search_select(book.id);
    controller
        .activate_search_selected(now + Duration::seconds(1))
        .unwrap();

    assert_eq!(controller.view(), View::Detail);
    assert_eq!(controller.detail_item(), Some(book.id));
    assert_eq!(controller.reader_id(), None);
    assert!((stored_progress(&store, first.id) - 0.4).abs() < 1e-9);
}

#[test]
fn palette_triage_over_the_reader_closes_the_reader_and_hands_back_its_write() {
    let now = OffsetDateTime::now_utc();
    let (_dir, store, mut controller, first, _second, _book, capture) =
        reader_over_palette_controller(now);
    controller.search_select(capture.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);

    assert_eq!(controller.view(), View::Inbox);
    assert_eq!(controller.reader_id(), None);
    let write = controller
        .take_deferred_progress_write()
        .expect("the reader's pending progress is handed to the shell");
    assert_eq!(write.id, first.id);
    let service = DesktopService::open(controller.home()).unwrap();
    background::save_progress(&service, Some(write)).unwrap();
    assert!((stored_progress(&store, first.id) - 0.4).abs() < 1e-9);
    assert!(controller.take_deferred_progress_write().is_none());
}

#[test]
fn a_rejected_palette_triage_leaves_the_reader_untouched() {
    let now = OffsetDateTime::now_utc();
    let (_dir, _store, mut controller, first, _second, book, _capture) =
        reader_over_palette_controller(now);
    controller.search_select(book.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    assert_eq!(controller.reader_id(), Some(first.id));
    assert!(controller.take_deferred_progress_write().is_none());
    controller.close_search();
    assert_eq!(controller.view(), View::Reader);
}

#[test]
fn tab_switches_between_page_fields_so_a_book_without_a_total_can_save_both() {
    let now = OffsetDateTime::now_utc();
    let (_dir, store, mut controller, book, _other) = detail_book_controller(now);
    controller.open_detail(book.id, now).unwrap();
    assert_eq!(press(&mut controller, "g", false), KeyAction::None);
    assert_eq!(controller.detail_active(), Some(DetailField::Page));
    for key in ["5", "0"] {
        press(&mut controller, key, false);
    }
    assert_eq!(press(&mut controller, "tab", false), KeyAction::None);
    assert_eq!(controller.detail_active(), Some(DetailField::TotalPages));
    for key in ["2", "0", "0"] {
        press(&mut controller, key, false);
    }
    // The shell may deliver Tab as a literal tab character.
    assert_eq!(press(&mut controller, "\t", false), KeyAction::None);
    assert_eq!(controller.detail_active(), Some(DetailField::Page));
    assert_eq!(
        controller.detail().map(|detail| detail.page_input.clone()),
        Some("50".to_owned())
    );
    assert_eq!(
        press(&mut controller, "enter", false),
        KeyAction::SaveDetailField
    );
    controller
        .detail_save_active(now + Duration::seconds(1))
        .unwrap();
    let saved = store.get_item(book.id).unwrap().expect("book");
    assert_eq!(saved.total_pages, Some(200));
    assert_eq!(saved.position_hint.as_deref(), Some("p. 50 / 200"));
    assert!((saved.progress - 0.25).abs() < 1e-9);
}

#[test]
fn tab_is_inert_for_a_single_field_editor() {
    let now = OffsetDateTime::now_utc();
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Mixed", 0);
    store.insert_section(&lane).unwrap();
    let project = queued_medium_item("A Project", Medium::Project, None, &lane, 30, 1.0, now);
    store.insert_item(&project).unwrap();
    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(None);
    controller.set_place(Place::Phone);
    refresh_moment(&mut controller, now);
    controller.open_detail(project.id, now).unwrap();
    press(&mut controller, "n", false);
    press(&mut controller, "a", false);
    press(&mut controller, "tab", false);
    assert_eq!(controller.detail_active(), Some(DetailField::Notes));
    assert_eq!(
        controller.detail().map(|detail| detail.notes_input.clone()),
        Some("a".to_owned())
    );
}

#[test]
fn only_a_reading_item_reorder_failure_says_it_is_pinned() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut controller = Controller::open(&home).unwrap();

    let ticket = controller.begin_action();
    let reading = DesktopError::Store(StoreError::ReorderNotAllowed(ItemState::Reading));
    assert!(controller.report_move_error(ticket, &reading));
    assert_eq!(controller.notice(), Some("Reading items are pinned."));
    assert!(controller.error().is_none());

    let ticket = controller.begin_action();
    let done = DesktopError::Store(StoreError::ReorderNotAllowed(ItemState::Done));
    assert!(controller.report_move_error(ticket, &done));
    assert_eq!(
        controller.notice(),
        Some("Only queued items can be reordered.")
    );
    assert!(controller.error().is_none());
}

#[test]
fn a_stale_palette_triage_commit_prunes_the_triaged_row_from_the_restored_state() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let section = section("Study", 0);
    store.insert_section(&section).unwrap();
    let capture = inbox_item("Rust Inbox", "https://example.test/rust", now);
    let other = inbox_item(
        "Rust Other",
        "https://example.test/other",
        now + Duration::seconds(1),
    );
    store.insert_capture(&capture, false).unwrap();
    store.insert_capture(&other, false).unwrap();

    let mut controller = Controller::open(&home).unwrap();
    controller.set_view(View::Inbox);
    controller.open_search();
    assert!(controller.set_search_query("rust"));
    controller.search(now).unwrap();
    controller.search_select(capture.id);
    assert_eq!(press_cmd(&mut controller, "t"), KeyAction::None);
    press(&mut controller, "enter", false);
    assert!(controller.palette_triage_submitting());

    let stale = controller.begin_action();
    let _newer = controller.begin_action();
    let refresh = Refresh {
        bench: controller.bench().clone(),
        inbox: controller.inbox().to_vec(),
        library: Vec::new(),
        sections: controller.sections().to_vec(),
        inbox_extraction: std::collections::HashMap::new(),
        lane_counts: std::collections::HashMap::new(),
        reviews: controller.review().queue.clone(),
    };
    let generation = controller.lane_picker_generation();
    assert!(!controller.apply_triage_many_commit(
        stale,
        refresh,
        &[capture.id],
        Some(capture.id),
        Some(0),
        generation,
    ));

    assert!(!controller.inbox_batch_contains(capture.id));
    assert!(controller.inbox().iter().all(|item| item.id != capture.id));
    assert_ne!(controller.selected_id(), Some(capture.id));
    assert!(controller.search_palette_open());
    assert!(controller
        .search_palette()
        .rows
        .iter()
        .all(|row| row.item_id != capture.id));
    assert_ne!(controller.search_palette().selected, Some(capture.id));
    assert_eq!(
        controller.search_palette().notice.as_deref(),
        Some("Filed; refreshing.")
    );
}

#[test]
fn external_open_accepts_only_http_and_https_links() {
    use lestuds_desktop::external_open_url;
    assert_eq!(
        external_open_url("https://example.test/a?b=1"),
        Ok("https://example.test/a?b=1")
    );
    assert_eq!(
        external_open_url("  HTTP://Example.test/x  "),
        Ok("HTTP://Example.test/x")
    );
    for refused in [
        "",
        "http://",
        "https://",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "ftp://example.test/a",
        "-a Calculator",
        "example.test/a",
        "https://exa mple.test",
        "https://example.test/\nfile:///etc/passwd",
        "x-apple.systempreferences:",
    ] {
        assert!(external_open_url(refused).is_err(), "{refused:?}");
    }
}

#[test]
fn the_detail_external_target_is_the_validated_url_and_absent_without_one() {
    let now = OffsetDateTime::now_utc();
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Watch", 0);
    store.insert_section(&lane).unwrap();
    // The store already refuses non-web schemes at insert; the shell guard is
    // defence in depth over `external_open_url`, covered above.
    let linked = queued_medium_item(
        "Web Talk",
        Medium::Video,
        Some("https://example.test/talk"),
        &lane,
        30,
        1.0,
        now,
    );
    let book = queued_medium_item("A Book", Medium::Book, None, &lane, 30, 2.0, now);
    store.insert_item(&linked).unwrap();
    store.insert_item(&book).unwrap();
    let mut controller = Controller::open(&home).unwrap();
    controller.set_minutes_manual(None);
    controller.set_place(Place::Phone);
    refresh_moment(&mut controller, now);

    controller.open_detail(linked.id, now).unwrap();
    assert_eq!(
        controller.detail_external_target().as_deref(),
        Some("https://example.test/talk")
    );
    controller.open_detail(book.id, now).unwrap();
    assert_eq!(controller.detail_external_target(), None);
    assert_eq!(controller.notice(), None);
}

// ---- M7 calendar awareness ----

/// A scripted provider that counts calls and records the calling thread.
struct FakeCalendar {
    access: Mutex<CalendarAccess>,
    after_request: CalendarAccess,
    busy: Mutex<Result<Vec<BusyInterval>, CalendarError>>,
    access_calls: AtomicUsize,
    request_calls: AtomicUsize,
    busy_calls: AtomicUsize,
    threads: Mutex<Vec<thread::ThreadId>>,
}

impl FakeCalendar {
    fn new(access: CalendarAccess, busy: Vec<BusyInterval>) -> Arc<Self> {
        Arc::new(Self {
            access: Mutex::new(access),
            after_request: access,
            busy: Mutex::new(Ok(busy)),
            access_calls: AtomicUsize::new(0),
            request_calls: AtomicUsize::new(0),
            busy_calls: AtomicUsize::new(0),
            threads: Mutex::new(Vec::new()),
        })
    }

    fn undecided_then(after: CalendarAccess, busy: Vec<BusyInterval>) -> Arc<Self> {
        Arc::new(Self {
            access: Mutex::new(CalendarAccess::NotDetermined),
            after_request: after,
            busy: Mutex::new(Ok(busy)),
            access_calls: AtomicUsize::new(0),
            request_calls: AtomicUsize::new(0),
            busy_calls: AtomicUsize::new(0),
            threads: Mutex::new(Vec::new()),
        })
    }

    fn calls(&self) -> usize {
        self.access_calls.load(Ordering::SeqCst)
            + self.request_calls.load(Ordering::SeqCst)
            + self.busy_calls.load(Ordering::SeqCst)
    }

    fn note_thread(&self) {
        self.threads.lock().unwrap().push(thread::current().id());
    }
}

impl CalendarProvider for FakeCalendar {
    fn access(&self) -> CalendarAccess {
        self.note_thread();
        self.access_calls.fetch_add(1, Ordering::SeqCst);
        *self.access.lock().unwrap()
    }

    fn request_access(&self) -> CalendarAccess {
        self.note_thread();
        self.request_calls.fetch_add(1, Ordering::SeqCst);
        *self.access.lock().unwrap() = self.after_request;
        self.after_request
    }

    fn busy(
        &self,
        _from: OffsetDateTime,
        _to: OffsetDateTime,
    ) -> Result<Vec<BusyInterval>, CalendarError> {
        self.note_thread();
        self.busy_calls.fetch_add(1, Ordering::SeqCst);
        self.busy.lock().unwrap().clone()
    }
}

fn busy_in(now: OffsetDateTime, start_min: i64, end_min: i64) -> BusyInterval {
    BusyInterval {
        start: now + Duration::minutes(start_min),
        end: now + Duration::minutes(end_min),
    }
}

fn calendar_controller() -> (tempfile::TempDir, Controller) {
    let dir = tempdir().unwrap();
    let controller = Controller::open(&dir.path().join("home")).unwrap();
    (dir, controller)
}

/// Begin and complete one prefill the way the shell does, on this thread.
fn run_prefill(
    controller: &mut Controller,
    provider: &dyn CalendarProvider,
    trigger: CalendarTrigger,
    now: OffsetDateTime,
) -> Option<CalendarApplied> {
    let ticket = controller.begin_calendar_prefill(trigger, now)?;
    let outcome = background::calendar_prefill(provider, now);
    Some(controller.apply_calendar_outcome(ticket, &outcome))
}

#[test]
fn calendar_is_never_touched_when_the_opt_in_is_off() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    let provider = FakeCalendar::new(CalendarAccess::Granted, vec![]);

    assert!(!controller.calendar_enabled());
    assert_eq!(controller.calendar_access(), None);
    for trigger in [
        CalendarTrigger::Startup,
        CalendarTrigger::Activation,
        CalendarTrigger::Refresh,
    ] {
        assert_eq!(run_prefill(&mut controller, &*provider, trigger, now), None);
    }
    assert_eq!(provider.calls(), 0);
    assert_eq!(controller.moment_source(), MomentSource::Default);
    assert_eq!(controller.moment().minutes, Some(15));
}

#[test]
fn a_persisted_opt_in_is_loaded_at_startup() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let mut config = Config::load(&home).unwrap();
    config.calendar_awareness = true;
    config.save(&home).unwrap();
    assert!(Controller::open(&home).unwrap().calendar_enabled());
}

#[test]
fn opting_in_requests_access_exactly_once_off_thread_and_stores_the_status() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    let provider =
        FakeCalendar::undecided_then(CalendarAccess::Granted, vec![busy_in(now, 40, 70)]);

    let ticket = controller
        .set_calendar_awareness(true, now)
        .expect("opting in starts a request");
    assert!(controller.calendar_enabled());
    // Toggling on again while on is a no-op, so the prompt path runs once.
    assert!(controller.set_calendar_awareness(true, now).is_none());
    assert_eq!(
        provider.calls(),
        0,
        "the controller never calls the provider"
    );

    let worker = Arc::clone(&provider);
    let outcome = thread::spawn(move || background::calendar_opt_in(&*worker, now))
        .join()
        .unwrap();
    assert_eq!(provider.request_calls.load(Ordering::SeqCst), 1);
    let threads = provider.threads.lock().unwrap().clone();
    assert!(!threads.is_empty());
    assert!(
        threads.iter().all(|id| *id != thread::current().id()),
        "provider calls must stay off the calling (UI) thread"
    );

    let applied = controller.apply_calendar_outcome(ticket, &outcome);
    assert_eq!(applied, CalendarApplied::MomentChanged);
    assert_eq!(controller.calendar_access(), Some(CalendarAccess::Granted));
    assert_eq!(controller.moment().minutes, Some(30));
    assert_eq!(controller.moment_source(), MomentSource::Calendar);
}

#[test]
fn granted_with_free_time_prefills_and_labels_the_moment() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    controller.set_minutes_manual(Some(5));
    controller.set_calendar_awareness(true, now);
    let provider = FakeCalendar::new(CalendarAccess::Granted, vec![busy_in(now, 20, 50)]);

    let applied = run_prefill(&mut controller, &*provider, CalendarTrigger::Startup, now);
    assert_eq!(applied, Some(CalendarApplied::MomentChanged));
    assert_eq!(controller.moment().minutes, Some(15));
    assert_eq!(controller.moment_source(), MomentSource::Calendar);
    assert_eq!(controller.moment_label(), "15 min · from calendar");
    // The bench ranks against the new moment after a refresh.
    controller.refresh(now).unwrap();
    assert!(controller.error().is_none());
    assert!(controller.notice().is_none());
}

#[test]
fn a_prefill_equal_to_the_current_moment_still_gets_the_label() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    controller.set_calendar_awareness(true, now);
    let provider = FakeCalendar::new(CalendarAccess::Granted, vec![busy_in(now, 20, 50)]);
    let applied = run_prefill(&mut controller, &*provider, CalendarTrigger::Startup, now);
    assert_eq!(applied, Some(CalendarApplied::Recorded));
    assert_eq!(controller.moment().minutes, Some(15));
    assert_eq!(controller.moment_label(), "15 min · from calendar");
}

#[test]
fn unbounded_free_time_prefills_sixty_plus() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    controller.set_calendar_awareness(true, now);
    let provider = FakeCalendar::new(CalendarAccess::Granted, vec![]);
    run_prefill(&mut controller, &*provider, CalendarTrigger::Startup, now);
    assert_eq!(controller.moment().minutes, None);
    assert_eq!(controller.moment_label(), "60+ min · from calendar");
}

#[test]
fn denied_unavailable_and_errors_prefill_nothing_and_stay_quiet() {
    let now = OffsetDateTime::now_utc();
    for access in [
        CalendarAccess::Denied,
        CalendarAccess::Restricted,
        CalendarAccess::NotDetermined,
        CalendarAccess::Unavailable,
    ] {
        let (_dir, mut controller) = calendar_controller();
        controller.set_calendar_awareness(true, now);
        let provider = FakeCalendar::new(access, vec![busy_in(now, 40, 70)]);
        let applied = run_prefill(&mut controller, &*provider, CalendarTrigger::Startup, now);
        assert_eq!(applied, Some(CalendarApplied::Recorded), "{access:?}");
        assert_eq!(controller.calendar_access(), Some(access));
        assert_eq!(controller.moment().minutes, Some(15));
        assert_eq!(controller.moment_source(), MomentSource::Default);
        assert_eq!(provider.busy_calls.load(Ordering::SeqCst), 0);
        assert!(controller.error().is_none());
        assert!(controller.notice().is_none());
    }

    // Granted but the busy read fails: no prefill, still quiet.
    let (_dir, mut controller) = calendar_controller();
    controller.set_calendar_awareness(true, now);
    let provider = FakeCalendar::new(CalendarAccess::Granted, vec![]);
    *provider.busy.lock().unwrap() = Err(CalendarError::Timeout);
    run_prefill(&mut controller, &*provider, CalendarTrigger::Startup, now);
    assert_eq!(controller.moment_source(), MomentSource::Default);
    assert!(controller.error().is_none());
    assert!(controller.notice().is_none());
}

#[test]
fn busy_now_and_too_short_leave_the_moment_alone() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    controller.set_calendar_awareness(true, now);
    let in_meeting = FakeCalendar::new(CalendarAccess::Granted, vec![busy_in(now, -10, 20)]);
    run_prefill(&mut controller, &*in_meeting, CalendarTrigger::Startup, now);
    assert_eq!(controller.moment().minutes, Some(15));
    assert_eq!(controller.moment_source(), MomentSource::Default);
    assert!(controller.calendar_status().contains("busy"));

    let too_short = FakeCalendar::new(CalendarAccess::Granted, vec![busy_in(now, 3, 30)]);
    run_prefill(&mut controller, &*too_short, CalendarTrigger::Refresh, now);
    assert_eq!(controller.moment().minutes, Some(15));
    assert_eq!(controller.moment_source(), MomentSource::Default);
}

#[test]
fn a_manual_choice_wins_and_a_late_result_is_dropped() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    controller.set_calendar_awareness(true, now);
    let provider = FakeCalendar::new(CalendarAccess::Granted, vec![busy_in(now, 40, 70)]);

    let ticket = controller
        .begin_calendar_prefill(CalendarTrigger::Startup, now)
        .unwrap();
    let outcome = background::calendar_prefill(&*provider, now);
    // The user picks a time while the helper is still working.
    assert_eq!(press(&mut controller, "1", false), KeyAction::RefreshMoment);
    assert!(controller.moment_overridden());
    assert_eq!(controller.moment_source(), MomentSource::Manual);
    assert_eq!(
        controller.apply_calendar_outcome(ticket, &outcome),
        CalendarApplied::Dropped
    );
    assert_eq!(controller.moment().minutes, Some(5));

    // Later triggers are ignored for the rest of the session.
    for trigger in [CalendarTrigger::Activation, CalendarTrigger::Refresh] {
        assert_eq!(run_prefill(&mut controller, &*provider, trigger, now), None);
    }

    // Turning it off and on again clears the override.
    controller.set_calendar_awareness(false, now);
    controller.set_calendar_awareness(true, now);
    assert!(!controller.moment_overridden());
    let applied = run_prefill(&mut controller, &*provider, CalendarTrigger::Startup, now);
    assert_eq!(applied, Some(CalendarApplied::MomentChanged));
    assert_eq!(controller.moment().minutes, Some(30));
}

#[test]
fn every_manual_path_sets_the_override_but_a_prefill_does_not() {
    let now = OffsetDateTime::now_utc();
    for key in ["1", "2", "3", "4"] {
        let (_dir, mut controller) = calendar_controller();
        controller.set_calendar_awareness(true, now);
        press(&mut controller, key, false);
        assert!(controller.moment_overridden(), "key {key}");
    }
    let (_dir, mut controller) = calendar_controller();
    controller.set_calendar_awareness(true, now);
    controller.set_minutes_manual(Some(15));
    assert!(controller.moment_overridden());

    let (_dir, mut controller) = calendar_controller();
    controller.set_calendar_awareness(true, now);
    let provider = FakeCalendar::new(CalendarAccess::Granted, vec![busy_in(now, 40, 70)]);
    run_prefill(&mut controller, &*provider, CalendarTrigger::Startup, now);
    assert!(!controller.moment_overridden());
}

#[test]
fn opting_out_drops_a_result_in_flight_and_stops_all_calls() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    controller.set_calendar_awareness(true, now);
    let provider = FakeCalendar::new(CalendarAccess::Granted, vec![busy_in(now, 40, 70)]);

    let ticket = controller
        .begin_calendar_prefill(CalendarTrigger::Startup, now)
        .unwrap();
    let outcome = background::calendar_prefill(&*provider, now);
    assert!(controller.set_calendar_awareness(false, now).is_none());
    assert_eq!(
        controller.apply_calendar_outcome(ticket, &outcome),
        CalendarApplied::Dropped
    );
    assert_eq!(controller.calendar_access(), None);
    assert_eq!(controller.moment_source(), MomentSource::Default);
    assert_eq!(controller.moment().minutes, Some(15));

    let calls = provider.calls();
    for trigger in [CalendarTrigger::Startup, CalendarTrigger::Activation] {
        assert_eq!(run_prefill(&mut controller, &*provider, trigger, now), None);
    }
    assert_eq!(provider.calls(), calls);
}

#[test]
fn opting_out_clears_the_calendar_label_but_keeps_the_minutes() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    controller.set_calendar_awareness(true, now);
    let provider = FakeCalendar::new(CalendarAccess::Granted, vec![busy_in(now, 40, 70)]);
    run_prefill(&mut controller, &*provider, CalendarTrigger::Startup, now);
    assert_eq!(controller.moment_source(), MomentSource::Calendar);
    controller.set_calendar_awareness(false, now);
    assert_eq!(controller.moment_source(), MomentSource::Default);
    assert_eq!(controller.moment().minutes, Some(30));
    assert_eq!(controller.moment_label(), "30 min");
}

#[test]
fn a_newer_request_makes_an_older_result_stale() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    controller.set_calendar_awareness(true, now);
    let slow = FakeCalendar::new(CalendarAccess::Granted, vec![busy_in(now, 10, 40)]);
    let fresh = FakeCalendar::new(CalendarAccess::Granted, vec![busy_in(now, 40, 70)]);

    let older = controller
        .begin_calendar_prefill(CalendarTrigger::Startup, now)
        .unwrap();
    let older_outcome = background::calendar_prefill(&*slow, now);
    let newer = controller
        .begin_calendar_prefill(CalendarTrigger::Refresh, now)
        .unwrap();
    let newer_outcome = background::calendar_prefill(&*fresh, now);

    assert_eq!(
        controller.apply_calendar_outcome(newer, &newer_outcome),
        CalendarApplied::MomentChanged
    );
    assert_eq!(controller.moment().minutes, Some(30));
    assert_eq!(
        controller.apply_calendar_outcome(older, &older_outcome),
        CalendarApplied::Dropped
    );
    assert_eq!(controller.moment().minutes, Some(30));
}

#[test]
fn activation_is_throttled_but_an_explicit_refresh_is_not() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    // Opting in counts as a request, so activation right after it waits.
    controller.set_calendar_awareness(true, now);
    let provider = FakeCalendar::new(CalendarAccess::Granted, vec![busy_in(now, 40, 70)]);
    assert_eq!(
        run_prefill(
            &mut controller,
            &*provider,
            CalendarTrigger::Activation,
            now
        ),
        None
    );

    let first = now + Duration::seconds(61);
    assert!(run_prefill(
        &mut controller,
        &*provider,
        CalendarTrigger::Activation,
        first
    )
    .is_some());
    let soon = first + Duration::seconds(59);
    assert_eq!(
        run_prefill(
            &mut controller,
            &*provider,
            CalendarTrigger::Activation,
            soon
        ),
        None
    );
    assert_eq!(provider.access_calls.load(Ordering::SeqCst), 1);
    assert!(run_prefill(&mut controller, &*provider, CalendarTrigger::Refresh, soon).is_some());
    assert_eq!(provider.access_calls.load(Ordering::SeqCst), 2);
    // Sixty seconds after the newest request, activation may run again.
    let later = soon + Duration::seconds(60);
    assert!(run_prefill(
        &mut controller,
        &*provider,
        CalendarTrigger::Activation,
        later
    )
    .is_some());
}

#[test]
fn the_status_line_follows_the_access_state() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    assert_eq!(controller.calendar_status(), "Off");
    controller.set_calendar_awareness(true, now);
    for (access, expected) in [
        (CalendarAccess::Granted, "Allowed"),
        (CalendarAccess::Denied, "Denied"),
        (CalendarAccess::Restricted, "Restricted"),
        (
            CalendarAccess::Unavailable,
            "Calendar helper not available on this build",
        ),
    ] {
        let provider = FakeCalendar::new(access, vec![]);
        run_prefill(&mut controller, &*provider, CalendarTrigger::Refresh, now);
        assert!(
            controller.calendar_status().starts_with(expected),
            "{access:?}: {}",
            controller.calendar_status()
        );
    }

    let provider = FakeCalendar::new(CalendarAccess::Denied, vec![]);
    run_prefill(&mut controller, &*provider, CalendarTrigger::Refresh, now);
    assert!(controller
        .calendar_status()
        .contains("System Settings › Privacy & Security › Calendars"));
}

#[test]
fn outcomes_expose_only_access_and_a_prefill_value() {
    let now = OffsetDateTime::now_utc();
    let provider = FakeCalendar::new(CalendarAccess::Granted, vec![busy_in(now, 20, 50)]);
    let outcome = background::calendar_prefill(&*provider, now);
    assert_eq!(
        outcome,
        CalendarOutcome {
            access: CalendarAccess::Granted,
            prefill: Some(Prefill::Minutes(Some(15))),
        }
    );
}

#[test]
fn calendar_acceptance_opt_in_prefill_manual_override_and_opt_out() {
    let now = OffsetDateTime::now_utc();
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let (settings, _config) = settings_service(&home);
    let mut controller = Controller::open(&home).unwrap();
    // Free for 35 minutes: the largest option that fits is 30.
    let provider =
        FakeCalendar::undecided_then(CalendarAccess::Granted, vec![busy_in(now, 35, 95)]);

    // 1. Opt in: the flag persists and the helper grants access.
    block_on(settings.set_calendar_awareness(true)).unwrap();
    assert!(Config::load(&home).unwrap().calendar_awareness);
    let ticket = controller.set_calendar_awareness(true, now).unwrap();
    let outcome = background::calendar_opt_in(&*provider, now);
    assert_eq!(provider.request_calls.load(Ordering::SeqCst), 1);

    // 2. The startup prefill lands on 30 and says where it came from.
    assert_eq!(
        controller.apply_calendar_outcome(ticket, &outcome),
        CalendarApplied::MomentChanged
    );
    assert_eq!(controller.moment().minutes, Some(30));
    assert_eq!(controller.moment_label(), "30 min · from calendar");
    assert_eq!(controller.calendar_status(), "Allowed");

    // 3. A manual 15 holds, and a later calendar result is dropped.
    let late = controller
        .begin_calendar_prefill(CalendarTrigger::Refresh, now)
        .unwrap();
    let late_outcome = background::calendar_prefill(&*provider, now);
    assert_eq!(press(&mut controller, "2", false), KeyAction::RefreshMoment);
    assert_eq!(controller.moment().minutes, Some(15));
    assert_eq!(controller.moment_source(), MomentSource::Manual);
    assert_eq!(
        controller.apply_calendar_outcome(late, &late_outcome),
        CalendarApplied::Dropped
    );
    assert_eq!(controller.moment().minutes, Some(15));
    assert_eq!(
        controller.begin_calendar_prefill(CalendarTrigger::Refresh, now),
        None
    );

    // 4. Opt out: persisted off, nothing more reaches the provider.
    block_on(settings.set_calendar_awareness(false)).unwrap();
    assert!(controller.set_calendar_awareness(false, now).is_none());
    let calls = provider.calls();
    for trigger in [
        CalendarTrigger::Startup,
        CalendarTrigger::Activation,
        CalendarTrigger::Refresh,
    ] {
        assert_eq!(run_prefill(&mut controller, &*provider, trigger, now), None);
    }
    assert_eq!(provider.calls(), calls);
    assert_eq!(controller.calendar_status(), "Off");
    assert!(!Config::load(&home).unwrap().calendar_awareness);
}

// ---- M7 final review fixes ----

#[test]
fn a_failed_save_restores_the_exact_pre_toggle_state() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    controller.set_calendar_awareness(true, now);
    let provider = FakeCalendar::new(CalendarAccess::Granted, vec![busy_in(now, 40, 70)]);
    run_prefill(&mut controller, &*provider, CalendarTrigger::Startup, now);
    controller.set_minutes_manual(Some(15));
    assert!(controller.moment_overridden());

    let toggle = controller.toggle_calendar(false, now);
    assert!(!controller.calendar_enabled());
    let saved = controller.finish_calendar_save(&toggle, false, now);

    assert!(controller.calendar_enabled());
    assert!(
        controller.moment_overridden(),
        "the override survives a failed save"
    );
    assert_eq!(controller.moment_source(), MomentSource::Manual);
    assert_eq!(controller.calendar_access(), Some(CalendarAccess::Granted));
    assert_eq!(controller.calendar_status(), "Allowed");
    assert!(matches!(saved, CalendarSave::Recheck(_)));
    // A later prefill is still dropped.
    assert_eq!(
        run_prefill(&mut controller, &*provider, CalendarTrigger::Refresh, now),
        None
    );
    assert_eq!(controller.moment().minutes, Some(15));
}

#[test]
fn a_failed_save_never_leaves_the_status_stuck_on_checking() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    controller.set_calendar_awareness(true, now);
    assert_eq!(controller.calendar_status(), "Checking…");

    let toggle = controller.toggle_calendar(false, now);
    let CalendarSave::Recheck(ticket) = controller.finish_calendar_save(&toggle, false, now) else {
        panic!("an enabled state with unknown access must be rechecked");
    };
    let provider = FakeCalendar::new(CalendarAccess::Granted, vec![]);
    let outcome = background::calendar_prefill(&*provider, now);
    controller.apply_calendar_outcome(ticket, &outcome);
    assert_eq!(controller.calendar_status(), "Allowed");
}

#[test]
fn a_failed_opt_in_save_restores_off_and_starts_no_request() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    let toggle = controller.toggle_calendar(true, now);
    let ticket = toggle.ticket().expect("opting in has a ticket");
    assert!(controller.calendar_ticket_is_current(ticket));
    let saved = controller.finish_calendar_save(&toggle, false, now);
    assert_eq!(saved, CalendarSave::Nothing);
    assert!(!controller.calendar_enabled());
    assert!(!controller.calendar_ticket_is_current(ticket));
    assert_eq!(controller.calendar_status(), "Off");
}

#[test]
fn the_access_request_starts_only_after_the_save_succeeds() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    let provider = FakeCalendar::undecided_then(CalendarAccess::Granted, vec![]);
    let toggle = controller.toggle_calendar(true, now);
    // Nothing has asked the provider while the save is in flight.
    assert_eq!(provider.calls(), 0);
    let CalendarSave::Request(ticket) = controller.finish_calendar_save(&toggle, true, now) else {
        panic!("a saved opt-in starts the request");
    };
    let outcome = background::calendar_opt_in(&*provider, now);
    assert_eq!(provider.request_calls.load(Ordering::SeqCst), 1);
    controller.apply_calendar_outcome(ticket, &outcome);
    assert_eq!(controller.calendar_status(), "Allowed");

    // Opting out saves without any request.
    let off = controller.toggle_calendar(false, now);
    assert_eq!(
        controller.finish_calendar_save(&off, true, now),
        CalendarSave::Nothing
    );
}

#[test]
fn an_older_result_cannot_overwrite_a_newer_access_state() {
    let now = OffsetDateTime::now_utc();
    let (_dir, mut controller) = calendar_controller();
    controller.set_calendar_awareness(true, now);
    let older = controller
        .begin_calendar_prefill(CalendarTrigger::Startup, now)
        .unwrap();
    let newer = controller
        .begin_calendar_prefill(CalendarTrigger::Refresh, now)
        .unwrap();
    let granted = background::calendar_prefill(
        &*FakeCalendar::new(CalendarAccess::Granted, vec![busy_in(now, 40, 70)]),
        now,
    );
    let denied =
        background::calendar_prefill(&*FakeCalendar::new(CalendarAccess::Denied, vec![]), now);
    controller.apply_calendar_outcome(newer, &granted);
    assert_eq!(controller.calendar_status(), "Allowed");
    controller.apply_calendar_outcome(older, &denied);
    assert_eq!(controller.calendar_access(), Some(CalendarAccess::Granted));
    assert_eq!(controller.calendar_status(), "Allowed");
}

/// Capture through the background path and commit it, as the app does.
fn capture_and_commit(
    controller: &mut Controller,
    service: &DesktopService,
    url: &str,
    now: OffsetDateTime,
) {
    // The app captures what the URL field holds and commits with it still there.
    controller.set_url_input(url);
    let action = controller.begin_action();
    let (outcome, refresh) =
        background::capture(service, url, Medium::Article, &controller.moment(), now).unwrap();
    assert!(controller.apply_capture_commit(action, outcome, refresh));
}

#[test]
fn a_clean_extraction_pass_keeps_the_capture_notice() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let service = DesktopService::open(&home).unwrap();
    let mut controller = Controller::open(&home).unwrap();

    capture_and_commit(&mut controller, &service, "https://example.test/kept", now);
    assert_eq!(controller.notice(), Some("Saved to Inbox"));

    // The app starts an extraction pass right after every capture commit.
    let extraction = controller.begin_extraction();
    let snapshot = background::collect(&service, &controller.moment(), now).unwrap();
    assert!(controller.apply_extraction_result(
        extraction,
        &Ok(WorkerReport::default()),
        Ok(snapshot),
    ));
    assert_eq!(
        controller.notice(),
        Some("Saved to Inbox"),
        "an extraction pass must not wipe the capture confirmation"
    );
}

#[test]
fn a_retrying_extraction_keeps_the_capture_notice_alongside_its_own() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let service = DesktopService::open(&home).unwrap();
    let mut controller = Controller::open(&home).unwrap();

    capture_and_commit(&mut controller, &service, "https://example.test/retry", now);
    let extraction = controller.begin_extraction();
    let snapshot = background::collect(&service, &controller.moment(), now).unwrap();
    let report = Ok(WorkerReport {
        processed: 1,
        retried: 1,
        ..WorkerReport::default()
    });
    assert!(controller.apply_extraction_result(extraction, &report, Ok(snapshot)));
    assert_eq!(
        controller.notice(),
        Some("Saved to Inbox · Retrying the fetch")
    );
}

#[test]
fn a_dead_extraction_names_the_one_page_that_failed() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let service = DesktopService::open(&home).unwrap();
    let mut failed = lestuds_core::Item::new(
        lestuds_core::ItemId::new(),
        lestuds_core::NewItem {
            url: Some("https://example.test/dead".to_owned()),
            title: "A page that never loads".to_owned(),
            medium: lestuds_core::Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        now,
    )
    .unwrap();
    failed.extraction_status = lestuds_core::ExtractionStatus::Failed;
    // Opening re-arms failed pages, so the failure is stored after it.
    let mut controller = Controller::open(&home).unwrap();
    Store::open_existing(&home.join("lestuds.db"))
        .unwrap()
        .insert_item(&failed)
        .unwrap();

    let moment = controller.moment();
    let snapshot = background::collect(&service, &moment, now).unwrap();
    let ticket = controller.begin_extraction();
    controller.apply_extraction_result(
        ticket,
        &Ok(WorkerReport {
            processed: 1,
            dead: 1,
            ..WorkerReport::default()
        }),
        Ok(snapshot),
    );
    assert_eq!(
        controller.notice(),
        Some("Couldn't fetch “A page that never loads”")
    );
}

#[test]
fn a_clean_extraction_pass_still_clears_its_own_old_notice() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let service = DesktopService::open(&home).unwrap();
    let mut controller = Controller::open(&home).unwrap();

    for report in [
        WorkerReport {
            processed: 1,
            retried: 1,
            ..WorkerReport::default()
        },
        WorkerReport::default(),
    ] {
        let extraction = controller.begin_extraction();
        let snapshot = background::collect(&service, &controller.moment(), now).unwrap();
        assert!(controller.apply_extraction_result(extraction, &Ok(report), Ok(snapshot)));
    }
    assert_eq!(controller.notice(), None);
}

#[test]
fn a_duplicate_capture_says_where_the_item_already_is() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let service = DesktopService::open(&home).unwrap();
    let mut controller = Controller::open(&home).unwrap();

    capture_and_commit(&mut controller, &service, "https://example.test/twice", now);
    capture_and_commit(&mut controller, &service, "https://example.test/twice", now);
    assert_eq!(controller.notice(), Some("Already in your Inbox"));
}

#[test]
fn re_adding_a_finished_item_brings_it_back_to_the_inbox() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("home");
    let now = OffsetDateTime::now_utc();
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study", 0);
    store.insert_section(&lane).unwrap();
    let mut done = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.test/finished".to_owned()),
            title: "finished".to_owned(),
            medium: Medium::Article,
            section_id: Some(lane.id),
            est_minutes: Some(5),
        },
        now,
    )
    .unwrap();
    done.state = ItemState::Done;
    store.insert_item(&done).unwrap();
    drop(store);

    let service = DesktopService::open(&home).unwrap();
    let mut controller = Controller::open(&home).unwrap();
    capture_and_commit(
        &mut controller,
        &service,
        "https://example.test/finished",
        now,
    );
    assert_eq!(controller.notice(), Some("Brought back to Inbox"));
    assert!(controller.inbox().iter().any(|item| item.id == done.id));
    let stored = Store::open(&home.join("lestuds.db"))
        .unwrap()
        .get_item(done.id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.state, ItemState::Inbox);
    assert_eq!(stored.finished_at, None);
}
