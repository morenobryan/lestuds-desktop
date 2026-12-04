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

use super::super::{AppDeps, AppState, Event, Output};
use crate::backup::SystemBackupClock;
use crate::calendar::{BusyInterval, CalendarAccess, CalendarError, CalendarProvider};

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
    article: ItemId,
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
    let mut article = item(
        Medium::Article,
        Some("https://example.test/a"),
        "An article",
    );
    article.state = lestuds_core::ItemState::Queued;
    article.section_id = Some(lane.id);
    let book = item(Medium::Book, None, "A book");
    for item in [&video, &book, &article] {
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
        article: article.id,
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
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.state.shutdown(now());
    }
}

#[test]
fn shutdown_returns_the_flush_error_once() {
    let mut fixture = fixture();
    let (snapshot, refresh) = crate::background::open(
        &crate::service::DesktopService::open(&fixture.home).unwrap(),
        fixture.article,
        &fixture.state.controller.moment(),
        now(),
    )
    .unwrap();
    fixture.state.controller.apply_open(snapshot, refresh);
    fixture.state.controller.record_scroll(0.5, now()).unwrap();
    // The item is completed behind the reader's back, so the final write is refused.
    Store::open(&paths::database_path(&fixture.home))
        .unwrap()
        .complete_item(fixture.article, now())
        .unwrap();
    let error = fixture.state.shutdown(now()).unwrap_err();
    assert!(!error.to_string().is_empty());
    assert!(fixture.state.shutdown(now()).is_ok(), "idempotent");
}

#[test]
fn shutdown_without_a_reader_is_ok() {
    let mut fixture = fixture();
    assert!(fixture.state.shutdown(now()).is_ok());
}

#[test]
fn a_failed_snapshot_after_a_successful_daily_check_keeps_the_run_and_records_the_error() {
    let mut fixture = fixture();
    let run = fixture.state.backup_service().backup_now().unwrap();
    let backup = run.backup.clone();
    fixture.state.backup_ui.apply_started();
    let io = || lestuds_store::StoreError::Io(std::io::Error::other("backups unreadable"));
    fixture.state.apply_daily_backup(&Ok(Some(run)), Err(io()));
    let card = fixture.state.backup_ui();
    // finish_due applied the run first; the refresh failure only adds the error.
    assert!(!card.running);
    assert_eq!(card.last_backup.as_ref(), Some(&backup));
    assert_eq!(card.error.as_deref(), Some("io: backups unreadable"));

    // When the check itself failed, its error is kept, not replaced.
    fixture.state.backup_ui.apply_started();
    fixture.state.apply_daily_backup(
        &Err(lestuds_store::StoreError::Io(std::io::Error::other(
            "check failed",
        ))),
        Err(io()),
    );
    assert_eq!(
        fixture.state.backup_ui().error.as_deref(),
        Some("io: check failed")
    );
    assert!(!fixture.state.backup_ui().running);
}

#[test]
fn copy_text_debug_never_prints_the_text() {
    let effect = crate::app::Effect::CopyText {
        text: "secret-token".to_owned(),
    };
    let printed = format!("{effect:?} {:?}", vec![effect.clone()]);
    assert!(!printed.contains("secret-token"), "{printed}");
}
