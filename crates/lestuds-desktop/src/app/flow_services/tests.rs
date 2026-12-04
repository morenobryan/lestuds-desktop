//! Flows that need the reducer's private state to reach: the detail screen
//! (opened through the controller, as Task 2's item flows will) and the text echo.

#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::{Arc, Mutex};

use lestuds_core::{Item, ItemId, Medium, NewItem};
use lestuds_store::config::Config;
use lestuds_store::{paths, Store};
use time::OffsetDateTime;

use super::super::command::{Command, FieldId};
use super::super::{AppDeps, AppState, Event, JobLabel, Output};
use crate::backup::SystemBackupClock;
use crate::calendar::{BusyInterval, CalendarAccess, CalendarError, CalendarProvider};
use crate::controller::DetailField;

const NOW: i64 = 1_796_378_400;

struct NoCalendar;

impl CalendarProvider for NoCalendar {
    fn access(&self) -> CalendarAccess {
        CalendarAccess::Unavailable
    }
    fn request_access(&self) -> CalendarAccess {
        CalendarAccess::Unavailable
    }
    fn busy(
        &self,
        _from: OffsetDateTime,
        _to: OffsetDateTime,
    ) -> Result<Vec<BusyInterval>, CalendarError> {
        Err(CalendarError::NotGranted(CalendarAccess::Unavailable))
    }
}

fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(NOW).unwrap()
}

fn item(medium: Medium, url: Option<&str>, title: &str) -> Item {
    Item::new(
        ItemId::new(),
        NewItem {
            url: url.map(str::to_owned),
            title: title.to_owned(),
            medium,
            section_id: None,
            est_minutes: Some(10),
        },
        now(),
    )
    .unwrap()
}

struct Fixture {
    state: AppState,
    video: ItemId,
    book: ItemId,
    opened: Arc<Mutex<Vec<String>>>,
    fail_open: Arc<Mutex<Option<String>>>,
    home: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let mut config = Config::load(&home).unwrap();
    config.port = 0;
    config.save(&home).unwrap();
    let mut store = Store::open(&paths::database_path(&home)).unwrap();
    store.migrate().unwrap();
    let lane = store
        .insert_section_with_kind(
            "Watch",
            lestuds_core::SectionKind::FastMoving,
            &lestuds_core::UuidGen,
        )
        .unwrap();
    let mut video = item(Medium::Video, Some("https://example.test/v"), "A video");
    video.state = lestuds_core::ItemState::Queued;
    video.section_id = Some(lane.id);
    let book = item(Medium::Book, None, "A book");
    for item in [&video, &book] {
        store.insert_item(item).unwrap();
    }
    drop(store);

    let opened = Arc::new(Mutex::new(Vec::new()));
    let fail_open = Arc::new(Mutex::new(None));
    let (log, failure) = (Arc::clone(&opened), Arc::clone(&fail_open));
    let deps = AppDeps {
        home: home.clone(),
        calendar: Arc::new(NoCalendar),
        backup_clock: Arc::new(SystemBackupClock),
        opener: Arc::new(move |url| {
            log.lock().unwrap().push(url.to_owned());
            failure.lock().unwrap().clone().map_or(Ok(()), Err)
        }),
    };
    let (state, output) = AppState::open(deps, now()).unwrap();
    let mut fixture = Fixture {
        state,
        video: video.id,
        book: book.id,
        opened,
        fail_open,
        home,
        _dir: dir,
    };
    fixture.settle(output);
    fixture
}

impl Fixture {
    fn settle(&mut self, output: Output) {
        let mut queue: Vec<_> = output.jobs;
        while !queue.is_empty() {
            let job = queue.remove(0);
            let done = job.run();
            queue.extend(self.state.handle(Event::Done(done), now()).jobs);
        }
    }

    fn send(&mut self, command: &Command) -> Vec<JobLabel> {
        let output = self.state.handle(Event::Command(command.clone()), now());
        let labels = output.jobs.iter().map(|job| job.label).collect();
        self.settle(output);
        labels
    }

    fn send_json(&mut self, json: &str) -> Vec<JobLabel> {
        self.send(&serde_json::from_str(json).unwrap())
    }

    fn stored(&self, id: ItemId) -> Item {
        Store::open(&paths::database_path(&self.home))
            .unwrap()
            .get_item(id)
            .unwrap()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.state.shutdown(now());
    }
}

#[test]
fn detail_save_writes_the_active_field_once() {
    let mut fixture = fixture();
    fixture
        .state
        .controller
        .open_detail(fixture.video, now())
        .unwrap();
    // No field is active: nothing to save.
    assert!(fixture.send_json(r#"{"type":"detailSave"}"#).is_empty());

    assert!(fixture
        .state
        .controller
        .detail_begin_edit(DetailField::PositionHint));
    assert!(fixture.state.controller.append_detail_text("12:30"));
    let output = fixture
        .state
        .handle(Event::Command(Command::DetailSave), now());
    let labels: Vec<_> = output.jobs.iter().map(|job| job.label).collect();
    assert_eq!(labels, vec![JobLabel::DetailWrite]);
    // A second save before the first settles is the same item in flight.
    let again = fixture
        .state
        .handle(Event::Command(Command::DetailSave), now());
    assert!(again.jobs.is_empty(), "one write per item at a time");
    fixture.settle(output);
    assert_eq!(
        fixture.stored(fixture.video).position_hint.as_deref(),
        Some("12:30")
    );
}

#[test]
fn detail_mark_consumed_applies_to_video_and_paper_only() {
    let mut fixture = fixture();
    fixture
        .state
        .controller
        .open_detail(fixture.book, now())
        .unwrap();
    assert!(fixture
        .send_json(r#"{"type":"detailMarkConsumed"}"#)
        .is_empty());

    fixture
        .state
        .controller
        .open_detail(fixture.video, now())
        .unwrap();
    assert_eq!(
        fixture.send_json(r#"{"type":"detailMarkConsumed"}"#),
        vec![JobLabel::DetailMarkConsumed]
    );
    let stored = fixture.stored(fixture.video);
    assert!((stored.progress - 1.0).abs() < f64::EPSILON, "{stored:?}");
}

#[test]
fn detail_open_external_uses_the_injected_opener() {
    let mut fixture = fixture();
    fixture
        .state
        .controller
        .open_detail(fixture.video, now())
        .unwrap();
    assert_eq!(
        fixture.send_json(r#"{"type":"detailOpenExternal"}"#),
        vec![JobLabel::OpenExternal]
    );
    assert_eq!(*fixture.opened.lock().unwrap(), ["https://example.test/v"]);
    assert!(fixture.state.controller.error().is_none());

    *fixture.fail_open.lock().unwrap() = Some("no browser".to_owned());
    fixture.send_json(r#"{"type":"detailOpenExternal"}"#);
    assert_eq!(
        fixture.state.controller.error(),
        Some("Could not open externally: no browser")
    );
}

#[test]
fn port_text_revision_moves_only_when_rust_filters_the_input() {
    let mut fixture = fixture();
    let port = FieldId::Port;
    fixture.send_json(r#"{"type":"beginEdit","field":{"type":"port"}}"#);
    let value = |fixture: &mut Fixture| {
        let current = fixture.state.settings_ui.port_input.clone();
        fixture.state.text.value(port, &current)
    };
    let start = value(&mut fixture);

    // The field sent exactly what Rust holds: no revision bump.
    fixture.send_json(r#"{"type":"setText","field":{"type":"port"},"text":"879"}"#);
    let typed = value(&mut fixture);
    assert_eq!(
        (typed.text.as_str(), typed.revision),
        ("879", start.revision)
    );

    // Rust filtered the text, so Swift must adopt Rust's: revision bumps.
    fixture.send_json(r#"{"type":"setText","field":{"type":"port"},"text":"8a7 99"}"#);
    let filtered = value(&mut fixture);
    assert_eq!(filtered.text, "8799");
    assert_eq!(filtered.revision, start.revision + 1);
}
