//! The render-ready `ViewState` for every screen: labels, counts, hints and flags
//! computed in Rust so the front end does no logic.

#![allow(
    clippy::assert_is_empty,
    clippy::items_after_statements,
    clippy::suboptimal_flops,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::app::command::{DetailFieldId, FieldId};
use crate::app::view::{Hint, RunTone, Segment};
use crate::bench_layout::BoardStatus;
use crate::{ReviewTab, RunNotice, View};
use lestuds_core::{Item, ItemId, Medium, NewItem, Section, SectionKind, UuidGen};
use lestuds_store::{
    NewSuggestion, NewVerdict, RunKind, RunStatus, Store, VerdictAction, VerdictGrade,
};
use serde_json::{json, Value};
use time::OffsetDateTime;

use std::collections::VecDeque;
use std::sync::Arc;

use crate::app::{AppDeps, AppState, Event, Job};
use crate::calendar::{BusyInterval, CalendarAccess, CalendarError, CalendarProvider};
use crate::BackupClock;

fn fixed_now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_796_378_400).expect("fixed timestamp")
}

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
        Err(CalendarError::Unavailable)
    }
}

struct FixedClock(OffsetDateTime);

impl BackupClock for FixedClock {
    fn now(&self) -> OffsetDateTime {
        self.0
    }
}

struct Harness {
    state: AppState,
    pending: VecDeque<Job>,
    now: OffsetDateTime,
    home: std::path::PathBuf,
    _dir: tempfile::TempDir,
}

fn harness_with(setup: impl FnOnce(&Path)) -> Harness {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).expect("home");
    let mut config = lestuds_store::config::Config::load(&home).expect("config");
    config.port = 0;
    config.save(&home).expect("save config");
    setup(&home);
    let now = fixed_now();
    let deps = AppDeps {
        home: home.clone(),
        calendar: Arc::new(NoCalendar),
        backup_clock: Arc::new(FixedClock(now)),
        opener: crate::app::flow_services::system_opener(),
    };
    let (state, output) = AppState::open(deps, now).expect("app opens");
    Harness {
        state,
        pending: output.jobs.into(),
        now,
        home,
        _dir: dir,
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = self.state.shutdown(self.now);
    }
}

impl Harness {
    fn send(&mut self, command: crate::app::Command) {
        let output = self.state.handle(Event::Command(command), self.now);
        self.pending.extend(output.jobs);
    }

    fn settle(&mut self) {
        while let Some(job) = self.pending.pop_front() {
            let done = job.run();
            let output = self.state.handle(Event::Done(done), self.now);
            self.pending.extend(output.jobs);
        }
    }
}

const NOW: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

fn migrated(home: &Path) -> Store {
    let mut store = Store::open(&lestuds_store::paths::database_path(home)).expect("store");
    store.migrate().expect("migrate");
    store
}

fn lane(store: &Store, name: &str) -> Section {
    store
        .insert_section_with_kind(name, SectionKind::Evergreen, &UuidGen)
        .expect("section")
}

fn item(
    store: &Store,
    title: &str,
    medium: Medium,
    section: Option<&Section>,
    est: Option<u32>,
    url: Option<&str>,
) -> Item {
    let auto = format!("https://example.test/{}", title.replace(' ', "-"));
    let url = url.map(str::to_owned).or_else(|| {
        matches!(medium, Medium::Article | Medium::Video | Medium::Paper).then_some(auto)
    });
    let mut item = Item::new(
        ItemId::new(),
        NewItem {
            url,
            title: title.to_owned(),
            medium,
            section_id: section.map(|section| section.id),
            est_minutes: est,
        },
        fixed_now(),
    )
    .expect("item");
    // The bench orders a lane by ascending priority with a random tie-break, so
    // earlier items must get lower priorities to keep rankings deterministic.
    static NEXT_PRIORITY: AtomicU32 = AtomicU32::new(1);
    item.priority = f64::from(NEXT_PRIORITY.fetch_add(1, Ordering::Relaxed));
    store.insert_item(&item).expect("insert");
    item
}

fn refreshed(harness: &mut Harness) {
    let now = harness.now;
    harness
        .state
        .controller
        .refresh(&harness.state.service, now)
        .expect("refresh");
}

/// A hint line as `(key, action)` pairs, to compare against what the screen should show.
fn pairs(hints: &[Hint]) -> Vec<(&str, &str)> {
    hints
        .iter()
        .map(|hint| (hint.key.as_str(), hint.action.as_str()))
        .collect()
}

fn texts(segments: &[Segment]) -> Vec<(&str, bool)> {
    segments
        .iter()
        .map(|segment| (segment.label.as_str(), segment.active))
        .collect()
}

#[test]
fn bench_view_matches_the_gpui_labels() {
    let mut study_id = None;
    let mut work_id = None;
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        let work = lane(&store, "Work");
        item(
            &store,
            "Alpha",
            Medium::Article,
            Some(&study),
            Some(5),
            None,
        );
        item(
            &store,
            "Beta",
            Medium::Project,
            Some(&study),
            Some(12),
            None,
        );
        item(&store, "Gamma", Medium::Project, Some(&work), None, None);
        study_id = Some(study.id);
        work_id = Some(work.id);
    });
    let now = harness.now;
    refreshed(&mut harness);
    let controller = &mut harness.state.controller;
    controller.set_minutes_manual(Some(15));
    controller
        .set_focus(&harness.state.service, study_id, now)
        .expect("focus");
    refreshed(&mut harness);

    let view = harness.state.view_state();
    assert_eq!(view.view, View::Bench);
    let bench = view.bench.expect("bench");
    assert_eq!(bench.sentence_lead, "15 minutes at the ");
    assert_eq!(bench.sentence_place, "desk");
    assert_eq!(
        bench.moment_caption, None,
        "a moment you set shows no caption: the time control says it"
    );
    assert_eq!(bench.next_lane_label, "Next lane");
    assert_eq!(bench.all_lanes_label, "All");
    assert_eq!(bench.other_lanes_label, "OTHER LANES");
    assert_eq!(bench.done_label, "Mark done");
    assert_eq!(bench.snooze_label, "Snooze");
    assert_eq!(bench.minutes_caption, "time");
    assert_eq!(bench.minutes_key, "1–4");
    assert_eq!(bench.place_caption, "place");
    assert_eq!(bench.place_keys, ["d", "p", "b"]);
    assert_eq!(
        (
            bench.columns.fits.as_str(),
            bench.columns.title.as_str(),
            bench.columns.lane.as_str(),
            bench.columns.kind.as_str(),
            bench.columns.status.as_str(),
        ),
        ("Fits", "Title", "Lane", "Kind", "Status")
    );
    assert_eq!(
        pairs(&[
            bench.row_actions.open.clone(),
            bench.row_actions.done.clone(),
            bench.row_actions.snooze.clone()
        ]),
        [("↵", "open"), ("x", "mark done"), ("s", "snooze")]
    );
    let capture = view.capture.as_ref().expect("capture");
    assert_eq!(capture.add_label, "Add");
    assert_eq!(capture.extract_label, "Extract");
    assert_eq!(capture.refresh_label, "Refresh");
    assert_eq!(capture.extracting_label, "extracting…");
    assert_eq!(
        texts(&bench.minutes_options),
        [("5", false), ("15", true), ("30", false), ("60+", false)]
    );
    assert_eq!(bench.minutes_options[3].value, "");
    assert_eq!(bench.minutes_options[1].value, "15");
    assert_eq!(
        texts(&bench.place_options),
        [("Desk", true), ("Phone", false), ("Bed", false)]
    );
    assert_eq!(bench.place_options[0].value, "desk");
    assert!(bench.all_lanes_chosen);
    assert_eq!(bench.lanes.len(), 2);
    let study = bench.lanes.iter().find(|tab| tab.name == "Study").unwrap();
    assert!(study.is_focus);
    assert_eq!(study.count, 2);
    assert_eq!(study.id, study_id.unwrap().to_string());
    assert!(!study.chosen);
    let work = bench.lanes.iter().find(|tab| tab.name == "Work").unwrap();
    assert_eq!(work.id, work_id.unwrap().to_string());
    assert_eq!(work.count, 1);
    assert!(!work.empty && !study.empty);

    // One board: the boarding row first, then the rest in ranked order.
    assert_eq!(bench.board.len(), 3);
    let boarding = &bench.board[0];
    assert_eq!(boarding.title, "Alpha");
    assert!(boarding.boarding && boarding.selected);
    assert_eq!(boarding.status, BoardStatus::Now);
    assert_eq!(boarding.status_label, "Now");
    assert_eq!(boarding.open_label, "Open in Reader");
    assert_eq!(boarding.fits, "5 min");
    assert_eq!(boarding.kind, "Article");
    assert_eq!(boarding.lane, "Study");
    assert!(boarding.in_focus);
    assert_eq!(boarding.progress_label, None);
    assert_eq!(
        boarding.sub.as_deref(),
        Some("10 min to spare · extracting"),
        "queued and 0% are the defaults and stay unsaid"
    );
    assert_eq!(bench.board[1].title, "Beta");
    assert_eq!(bench.board[1].lane, "Study");
    assert_eq!(bench.board[1].fits, "12 min");
    assert_eq!(bench.board[1].status, BoardStatus::Fits);
    assert_eq!(
        bench.board[1].sub, None,
        "only the boarding row names its fit"
    );
    assert!(!bench.board[1].boarding && !bench.board[1].selected);
    assert_eq!(bench.board[1].open_label, "Open");
    assert_eq!(bench.board[2].title, "Gamma");
    assert_eq!(bench.board[2].fits, "—");
    assert_eq!(
        bench.board[2].status,
        BoardStatus::Fits,
        "unknown estimates fit"
    );
    assert!(!bench.board[2].in_focus);
    assert_eq!(bench.other_lanes_before, Some(2));

    assert_eq!(bench.footer, "");
    assert_eq!(bench.footer_action, None);
    assert_eq!(
        (bench.move_up_label.as_str(), bench.move_down_label.as_str()),
        ("Move up", "Move down")
    );
    assert_eq!(
        bench.focus_button_label, "Unfocus lane",
        "the selected row sits in the focus lane"
    );
    assert_eq!(
        pairs(&bench.hints),
        [
            ("↵", "open"),
            ("x", "mark done"),
            ("s", "snooze"),
            ("1–4", "time"),
            ("d/p/b", "place"),
            ("i", "Inbox"),
            ("⌘K", "search")
        ]
    );
    assert_eq!(bench.empty_message, None);
}

#[test]
fn bench_view_other_forms() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(
            &store,
            "Video one",
            Medium::Video,
            Some(&study),
            Some(20),
            None,
        );
    });
    refreshed(&mut harness);
    let controller = &mut harness.state.controller;
    controller.set_minutes_manual(None);
    refreshed(&mut harness);
    let bench = harness.state.view_state().bench.expect("bench");
    let boarding = &bench.board[0];
    assert!(boarding.boarding);
    assert_eq!(
        boarding.open_label, "Open",
        "only an article opens in the Reader"
    );
    assert_eq!(
        boarding.sub.as_deref(),
        Some("extracting"),
        "an open budget has no fit line, only the non-default words"
    );
    assert_eq!(boarding.kind, "Video");
    assert!(!boarding.in_focus);
    assert_eq!(boarding.lane, "Study");
    assert_eq!(bench.other_lanes_before, None);
    assert!(bench.minutes_options[3].active);

    // Focus the lane, select its row: the button flips to Unfocus.
    let now = harness.now;
    let lane_id = harness.state.controller.sections()[0].id;
    harness
        .state
        .controller
        .set_focus(&harness.state.service, Some(lane_id), now)
        .expect("focus");
    refreshed(&mut harness);
    let id = harness.state.controller.bench().bench.entries[0].item_id;
    harness.state.controller.select_bench(id);
    let bench = harness.state.view_state().bench.expect("bench");
    assert_eq!(bench.focus_button_label, "Unfocus lane");
}

#[test]
fn the_board_marks_now_then_fits_then_later() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(
            &store,
            "Short",
            Medium::Project,
            Some(&study),
            Some(10),
            None,
        );
        item(
            &store,
            "Exact",
            Medium::Project,
            Some(&study),
            Some(15),
            None,
        );
        item(
            &store,
            "Long",
            Medium::Project,
            Some(&study),
            Some(45),
            None,
        );
    });
    refreshed(&mut harness);
    harness.state.controller.set_minutes_manual(Some(15));
    refreshed(&mut harness);
    let bench = harness.state.view_state().bench.expect("bench");
    let statuses: Vec<(&str, BoardStatus)> = bench
        .board
        .iter()
        .map(|row| (row.title.as_str(), row.status))
        .collect();
    assert_eq!(
        statuses,
        [
            ("Short", BoardStatus::Now),
            ("Exact", BoardStatus::Fits),
            ("Long", BoardStatus::Later)
        ]
    );
    assert_eq!(bench.board[2].status_label, "Later");
    assert!(!bench.board[2].boarding);
    assert!(
        !bench.board[2].can_reorder,
        "later rows are not reorderable"
    );
    assert_eq!(bench.empty_message, None);
    assert_eq!(
        bench.board[0].sub.as_deref(),
        Some("5 min to spare"),
        "a link-less item has nothing to extract"
    );

    // ↓ walks the board order, later rows included, and can open and act on them.
    let ids: Vec<String> = bench.board.iter().map(|row| row.id.clone()).collect();
    harness.state.controller.select_next();
    harness.state.controller.select_next();
    let bench = harness.state.view_state().bench.expect("bench");
    let selected: Vec<&str> = bench
        .board
        .iter()
        .filter(|row| row.selected)
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(selected, [ids[2].as_str()]);
}

/// A harness with a focused "Study" lane and a "Work" lane at 15 minutes at the desk.
fn focus_harness(items: &[(&str, bool, u32)]) -> Harness {
    let items: Vec<(String, bool, u32)> = items
        .iter()
        .map(|(title, study, est)| ((*title).to_owned(), *study, *est))
        .collect();
    let mut study_id = None;
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        let work = lane(&store, "Work");
        for (title, in_study, est) in &items {
            let section = if *in_study { &study } else { &work };
            item(
                &store,
                title,
                Medium::Project,
                Some(section),
                Some(*est),
                None,
            );
        }
        study_id = Some(study.id);
    });
    let now = harness.now;
    refreshed(&mut harness);
    harness.state.controller.set_minutes_manual(Some(15));
    harness
        .state
        .controller
        .set_focus(&harness.state.service, study_id, now)
        .expect("focus");
    refreshed(&mut harness);
    harness
}

#[test]
fn a_focus_lane_later_row_sits_under_the_later_divider_not_other_lanes() {
    let mut harness = focus_harness(&[("A", true, 5), ("B", false, 5), ("Long study", true, 45)]);
    let bench = harness.state.view_state().bench.expect("bench");
    let titles: Vec<&str> = bench.board.iter().map(|row| row.title.as_str()).collect();
    assert_eq!(titles, ["A", "B", "Long study"]);
    assert_eq!(
        bench.other_lanes_before,
        Some(1),
        "only splits the fitting rows"
    );
    assert_eq!(bench.later_before, Some(2));
    assert_eq!(bench.later_label, "LONGER THAN 15 MIN");
    assert!(bench.board[2].in_focus);
}

#[test]
fn later_rows_of_another_lane_get_their_own_divider_when_every_fitting_row_is_focus() {
    let mut harness = focus_harness(&[("A", true, 5), ("Long work", false, 45)]);
    let bench = harness.state.view_state().bench.expect("bench");
    assert_eq!(
        bench.other_lanes_before, None,
        "no fitting row is outside the focus lane"
    );
    assert_eq!(bench.later_before, Some(1));
    let work = bench.lanes.iter().find(|tab| tab.name == "Work").unwrap();
    assert_eq!(
        work.count, 1,
        "a lane with only over-long items still counts them"
    );
}

#[test]
fn only_later_rows_leave_no_boarding_row_and_an_honest_message() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(
            &store,
            "Long one",
            Medium::Project,
            Some(&study),
            Some(45),
            None,
        );
        item(
            &store,
            "Long two",
            Medium::Project,
            Some(&study),
            Some(90),
            None,
        );
    });
    refreshed(&mut harness);
    harness.state.controller.set_minutes_manual(Some(15));
    refreshed(&mut harness);
    let bench = harness.state.view_state().bench.expect("bench");
    assert_eq!(bench.board.len(), 2);
    assert!(bench.board.iter().all(|row| !row.boarding));
    assert!(bench
        .board
        .iter()
        .all(|row| row.status == BoardStatus::Later));
    assert_eq!(
        bench.empty_message.as_deref(),
        Some("Nothing fits 15 minutes. These need longer:")
    );
    assert_eq!(bench.later_before, None, "the message introduces them");
    assert!(
        bench.board[0].selected,
        "the first later row takes the selection"
    );
    assert_eq!(bench.board[0].sub, None);
    assert_eq!(
        pairs(&bench.hints)[0],
        ("↵", "open"),
        "later rows can be opened and acted on"
    );
}

#[test]
fn an_empty_bench_says_so() {
    let mut harness = harness_with(|_| {});
    let bench = harness.state.view_state().bench.expect("bench");
    assert!(bench.board.is_empty());
    assert_eq!(
        bench.empty_message.as_deref(),
        Some("Nothing matches this moment. Try a longer break or another place.")
    );
    assert_eq!(
        pairs(&bench.hints),
        [
            ("1–4", "time"),
            ("d/p/b", "place"),
            ("i", "Inbox"),
            ("⌘K", "search")
        ],
        "no row actions while nothing is ranked"
    );
}

#[test]
fn inbox_view_labels_and_picker() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        item(
            &store,
            "Captured",
            Medium::Article,
            None,
            None,
            Some("https://example.test/a"),
        );
        item(&store, "Second", Medium::Project, None, Some(9), None);
    });
    refreshed(&mut harness);
    harness.state.controller.set_view(View::Inbox);

    let view = harness.state.view_state();
    let inbox = view.inbox.expect("inbox");
    assert_eq!(inbox.heading, "Inbox");
    assert_eq!(inbox.rows.len(), 2);
    assert!(inbox.picker.is_none());
    assert_eq!(
        inbox
            .triage_lanes
            .iter()
            .map(|lane| (lane.name.as_str(), lane.label.as_str()))
            .collect::<Vec<_>>(),
        [("Study", "Study")],
        "no lanes falls back to Study"
    );
    assert_eq!(inbox.empty_message, None);
    assert_eq!(
        pairs(&inbox.hints),
        [
            ("j/k", "move"),
            ("space", "select"),
            ("t", "file to lane"),
            ("⌫", "delete")
        ]
    );
    assert_eq!(inbox.count_line.as_deref(), Some("2 to file"));
    assert_eq!(
        (
            inbox.columns.title.as_str(),
            inbox.columns.kind.as_str(),
            inbox.columns.length.as_str(),
            inbox.columns.action.as_str()
        ),
        ("Title", "Kind", "Length", "Action")
    );
    let file_hint = inbox.file_hint.as_ref().expect("file hint");
    assert_eq!(
        (file_hint.key.as_str(), file_hint.action.as_str()),
        ("t", "file to lane")
    );
    let first = inbox
        .rows
        .iter()
        .find(|row| row.title == "Captured")
        .unwrap();
    assert_eq!(first.kind, "Article");
    assert_eq!(first.length, "—");
    assert!(!first.failed);
    assert_eq!(
        first.status_line.as_deref(),
        Some("Extracting"),
        "{first:?}"
    );
    assert_eq!(first.url_line, "https://example.test/a");
    let with_estimate = inbox.rows.iter().find(|row| row.title == "Second").unwrap();
    assert_eq!(with_estimate.kind, "Project");
    assert_eq!(with_estimate.length, "9 min");
    assert_eq!(
        with_estimate.status_line, None,
        "a link-less capture has one muted line only"
    );
    assert_eq!(with_estimate.url_line, "Manual · no link");

    let ids: Vec<ItemId> = harness
        .state
        .controller()
        .inbox()
        .iter()
        .map(|item| item.id)
        .collect();
    let controller = &mut harness.state.controller;
    controller.toggle_batch(ids[0]);
    controller.toggle_batch(ids[1]);
    let inbox = harness.state.view_state().inbox.expect("inbox");
    assert_eq!(inbox.heading, "Inbox");
    assert_eq!(inbox.batch_count, 2);
    let bar = inbox.batch_bar.as_ref().expect("batch bar");
    assert!(
        inbox.file_hint.is_none(),
        "with a batch, t files the batch and the bar says so"
    );
    assert_eq!(bar.count_line, "2 selected");
    assert_eq!(
        (bar.file.key.as_str(), bar.file.action.as_str()),
        ("t", "file")
    );
    assert_eq!(bar.clear_label, "Clear");
    assert!(inbox.rows.iter().all(|row| row.in_batch && !row.selected));

    // Lane picker with a lane present.
    let store = Store::open(&lestuds_store::paths::database_path(&harness.home)).unwrap();
    lane(&store, "Reading");
    refreshed(&mut harness);
    assert!(harness.state.controller.open_lane_picker());
    let inbox = harness.state.view_state().inbox.expect("inbox");
    assert_eq!(inbox.triage_lanes[0].name, "Reading");
    assert_eq!(inbox.triage_lanes[0].label, "Reading");
    assert_eq!(inbox.file_label, "File to…");
    let picker = inbox.picker.expect("picker");
    assert_eq!(picker.empty_message, None);
    assert_eq!(picker.title, "File 2 to…");
    assert_eq!(picker.cancel_label, "Cancel");
    assert!(!picker.empty);
    assert_eq!(picker.lanes.len(), 1);
    assert_eq!(picker.lanes[0].name, "Reading");
    assert!(picker.lanes[0].highlighted);
}

/// Every string Swift renders for the nav, the Reader controls and the Inbox
/// picker cancel comes from here, pinned to the text the GPUI front end showed.
#[test]
fn copy_swept_from_swift_matches_gpui_text() {
    let mut harness = harness_with(|_| {});
    let nav = harness.state.view_state().nav;
    assert_eq!(nav.bench_label, "Bench");
    assert_eq!(nav.inbox_label, "Inbox");
    assert_eq!(nav.review_label, "Review");
    assert_eq!(nav.search_label, "Search everything");
    assert_eq!(nav.settings_label, "Settings");

    harness.state.controller.set_view(View::Reader);
    let state = harness.state.view_state();
    assert!(state.reader.is_none());
    assert_eq!(state.reader_empty.as_deref(), Some("No article is open."));
}

#[test]
fn reader_copy_matches_gpui_text() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(&store, "A", Medium::Article, Some(&study), Some(1), None);
    });
    refreshed(&mut harness);
    open_article(&mut harness);
    let state = harness.state.view_state();
    assert!(state.reader_empty.is_none());
    let reader = state.reader.expect("reader");
    assert_eq!(reader.back_label, "← Bench");
    assert_eq!(reader.done_label, "Mark done");
    assert_eq!(reader.open_original_label, "Open original");
    assert_eq!(
        reader
            .font_options
            .iter()
            .map(|segment| segment.help.as_deref())
            .collect::<Vec<_>>(),
        [Some("Small text"), Some("Medium text"), Some("Large text")]
    );
    assert_eq!(
        reader
            .width_options
            .iter()
            .map(|segment| segment.help.as_deref())
            .collect::<Vec<_>>(),
        [
            Some("Narrow column"),
            Some("Medium column"),
            Some("Wide column")
        ]
    );
    assert_eq!(
        (
            reader.text_hint.key.as_str(),
            reader.text_hint.action.as_str()
        ),
        ("−/+", "text")
    );
    assert_eq!(
        (
            reader.width_hint.key.as_str(),
            reader.width_hint.action.as_str()
        ),
        ("[/]", "width")
    );
    assert_eq!(
        (
            reader.done_hint.key.as_str(),
            reader.done_hint.action.as_str()
        ),
        ("x", "mark done")
    );
    assert_eq!(
        (
            reader.delete_hint.key.as_str(),
            reader.delete_hint.action.as_str()
        ),
        ("⌫", "delete")
    );
    assert_eq!(reader.side_caps, "ON THE BENCH");
    assert_eq!(reader.keys_caps, "KEYS");
    assert_eq!(reader.image_prefix, "[image: ");
    assert_eq!(reader.image_suffix, "]");

    // Armed, the delete chip names its action in words and the control says so too.
    let id: ItemId = reader.id.parse().expect("item id");
    harness.send(crate::app::Command::DeleteItem { id });
    let reader = harness.state.view_state().reader.expect("reader");
    assert!(reader.delete.armed);
    assert_eq!(reader.delete_hint.action, "confirm delete");
}

#[test]
fn an_empty_inbox_says_so() {
    let mut harness = harness_with(|_| {});
    harness.state.controller.set_view(View::Inbox);
    let inbox = harness.state.view_state().inbox.expect("inbox");
    assert_eq!(
        inbox.empty_message.as_deref(),
        Some("Inbox empty. Press a, or choose Add, to capture something.")
    );
    assert!(inbox.hints.is_empty());
    let view = harness.state.view_state();
    assert_eq!(view.nav.inbox_count, None, "no zero badge");
    assert_eq!(view.nav.review_count, None, "no zero badge");
}

fn open_article(harness: &mut Harness) -> ItemId {
    let id = harness.state.controller.bench().bench.entries[0].item_id;
    let now = harness.now;
    let controller = &mut harness.state.controller;
    controller.select_bench(id);
    controller
        .open_selected(&harness.state.service, now)
        .expect("open");
    id
}

#[test]
fn reader_view_carries_blocks_typography_and_restore() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(
            &store,
            "An Article",
            Medium::Article,
            Some(&study),
            Some(12),
            None,
        );
    });
    refreshed(&mut harness);
    let id = open_article(&mut harness);
    let view = harness.state.view_state();
    assert_eq!(view.view, View::Reader);
    let reader = view.reader.expect("reader");
    assert_eq!(reader.id, id.to_string());
    assert_eq!(reader.title, "An Article");
    assert_eq!(reader.meta_line, "Article · 12 min · 0% read");
    assert_eq!(reader.side_meta, "Article · 12 min");
    assert_eq!(reader.progress_label, "0% read");
    assert!(reader.blocks.as_deref().is_some_and(<[_]>::is_empty));
    assert_eq!(
        reader.empty_message.as_deref(),
        Some("Extraction is still pending. The text will appear when it finishes.")
    );
    assert_eq!(reader.end_line, None, "no footer on a placeholder");
    // Default typography is Medium.
    assert!((reader.font_points - 17.0).abs() < f32::EPSILON);
    assert!((reader.line_height - 17.0 * 1.62).abs() < 1e-4);
    assert!((reader.column_width - 680.0).abs() < f32::EPSILON);
    assert_eq!(
        texts(&reader.font_options),
        [("S", false), ("M", true), ("L", false)]
    );
    assert_eq!(
        texts(&reader.width_options),
        [("N", false), ("M", true), ("W", false)]
    );
    assert_eq!(reader.width_options[2].value, "wide");
    assert_eq!(reader.font_options[0].value, "s");
    assert_eq!(
        pairs(&reader.hints),
        [
            ("x", "mark done"),
            ("s", "snooze"),
            ("o", "open original"),
            ("⌫", "delete"),
            ("−/+", "text size"),
            ("[/]", "width"),
            ("Esc / ⌘←", "back")
        ]
    );
    assert!(
        reader.restore.is_none(),
        "a direct controller open records no restore"
    );

    // Typography follows the controller.
    let controller = &mut harness.state.controller;
    controller.set_reader_font_size(lestuds_store::config::ReaderFontSize::Large);
    controller.set_reader_line_width(lestuds_store::config::ReaderLineWidth::Wide);
    let reader = harness.state.view_state().reader.expect("reader");
    assert!((reader.line_height - 20.0 * 1.62).abs() < 1e-4);
    assert!((reader.column_width - 820.0).abs() < f32::EPSILON);
}

#[test]
fn reader_restore_follows_the_open_flow() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(
            &store,
            "An Article",
            Medium::Article,
            Some(&study),
            Some(12),
            None,
        );
    });
    refreshed(&mut harness);
    let id = harness.state.controller.bench().bench.entries[0].item_id;
    assert!(harness.state.view_state().reader.is_none());

    harness.send(crate::app::Command::OpenItem { id });
    harness.settle();
    let first = harness
        .state
        .view_state()
        .reader
        .expect("reader")
        .restore
        .expect("restore after open");
    assert!((first.fraction - 0.0).abs() < f64::EPSILON);
    let json = serde_json::to_value(harness.state.view_state()).expect("json");
    assert_eq!(json["reader"]["restore"]["token"], first.token);

    harness.send(crate::app::Command::CloseReader);
    harness.settle();
    let view = harness.state.view_state();
    assert_eq!(view.view, View::Bench);
    assert!(view.reader.is_none());
    assert!(harness.state.restore().is_none());

    harness.send(crate::app::Command::OpenItem { id });
    harness.settle();
    let second = harness
        .state
        .view_state()
        .reader
        .expect("reader")
        .restore
        .expect("restore after reopen");
    assert_ne!(second.token, first.token, "each open is a fresh token");

    // Clearing the bookkeeping removes it from the view.
    harness.state.restore = None;
    assert!(harness
        .state
        .view_state()
        .reader
        .expect("reader")
        .restore
        .is_none());
}

#[test]
fn live_flows_reach_the_view_state() {
    use crate::app::{Command, FieldId};
    use lestuds_store::config::{ReaderFontSize, ReaderLineWidth};
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(
            &store,
            "An Article",
            Medium::Article,
            Some(&study),
            Some(12),
            None,
        );
    });
    refreshed(&mut harness);

    // Add sheet: focus starts on the link; text and revision follow the commands.
    harness.send(Command::OpenAdd);
    let view = harness.state.view_state();
    assert_eq!(
        view.focus,
        Some(FieldId::Add {
            field: crate::app::command::AddFieldId::Link
        })
    );
    let before = view.add.expect("add sheet").title.revision;
    harness.send(Command::SetText {
        field: FieldId::Add {
            field: crate::app::command::AddFieldId::Title,
        },
        text: "A title".to_owned(),
    });
    let add = harness.state.view_state().add.expect("add sheet");
    assert_eq!(add.title.text, "A title");
    assert_eq!(
        add.title.revision, before,
        "an echo does not bump the revision"
    );
    harness.send(Command::CloseAdd);
    assert!(harness.state.view_state().add.is_none());

    // Typography save chain ends in the reader view.
    let id = harness.state.controller.bench().bench.entries[0].item_id;
    harness.send(Command::OpenItem { id });
    harness.settle();
    harness.send(Command::SetReaderFont {
        size: ReaderFontSize::Large,
    });
    harness.send(Command::SetReaderWidth {
        width: ReaderLineWidth::Wide,
    });
    harness.settle();
    let reader = harness.state.view_state().reader.expect("reader");
    assert!((reader.font_points - 20.0).abs() < f32::EPSILON);
    assert!((reader.column_width - 820.0).abs() < f32::EPSILON);
    assert_eq!(reader.font_options[2].value, "l");
    assert!(reader.font_options[2].active);
}

#[test]
fn reader_view_with_content_has_blocks() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(
            &store,
            "Has Text",
            Medium::Article,
            Some(&study),
            Some(3),
            None,
        );
    });
    refreshed(&mut harness);
    let id = harness.state.controller.bench().bench.entries[0].item_id;
    {
        let store = Store::open(&lestuds_store::paths::database_path(&harness.home)).unwrap();
        store
            .put_content(
                id,
                &lestuds_store::Content {
                    html: "<p>Hello <b>world</b></p>".to_owned(),
                    text: "Hello world".to_owned(),
                    word_count: 2,
                },
            )
            .expect("content");
    }
    let now = harness.now;
    let controller = &mut harness.state.controller;
    controller.select_bench(id);
    controller
        .open_selected(&harness.state.service, now)
        .expect("open");
    let reader = harness.state.view_state().reader.expect("reader");
    assert!(!reader.blocks.as_deref().is_some_and(<[_]>::is_empty));
    assert_eq!(reader.empty_message, None);
    assert_eq!(reader.end_line.as_deref(), Some("End of article"));
    let json = serde_json::to_value(&reader.blocks).unwrap();
    assert_eq!(json[0]["type"], "paragraph");
    assert_eq!(
        json[0]["children"][0],
        json!({"type": "text", "value": "Hello "})
    );
    assert_eq!(json[0]["children"][1]["type"], "strong");
}

#[test]
fn reader_document_wire_shape() {
    use crate::reader_document::TableRow;
    use crate::{Block, Inline};
    let blocks = vec![
        Block::Heading {
            level: 2,
            children: vec![Inline::Text("H".to_owned())],
        },
        Block::List {
            ordered: true,
            items: vec![vec![Block::Paragraph(vec![Inline::Code("x".to_owned())])]],
        },
        Block::Blockquote(vec![Block::Rule]),
        Block::CodeBlock {
            language: Some("rs".to_owned()),
            text: "let a;".to_owned(),
        },
        Block::Image {
            src: None,
            alt: "pic".to_owned(),
            width: Some(640),
            height: None,
        },
        Block::Table {
            rows: vec![TableRow {
                header: true,
                cells: vec![vec![Inline::Text("c".to_owned())], Vec::new()],
            }],
        },
        Block::Paragraph(vec![Inline::Link {
            children: vec![Inline::Emphasis(vec![Inline::Text("l".to_owned())])],
            href: "https://example.test".to_owned(),
        }]),
    ];
    let json = serde_json::to_value(&blocks).unwrap();
    assert_eq!(
        json,
        json!([
            {"type": "heading", "level": 2, "children": [{"type": "text", "value": "H"}]},
            {"type": "list", "ordered": true,
             "items": [[{"type": "paragraph", "children": [{"type": "code", "value": "x"}]}]]},
            {"type": "blockquote", "children": [{"type": "rule"}]},
            {"type": "codeBlock", "language": "rs", "text": "let a;"},
            {"type": "image", "src": null, "alt": "pic", "width": 640, "height": null},
            {"type": "table", "rows": [
                {"header": true, "cells": [[{"type": "text", "value": "c"}], []]}]},
            {"type": "paragraph", "children": [{"type": "link", "href": "https://example.test",
                "children": [{"type": "emphasis", "children": [{"type": "text", "value": "l"}]}]}]}
        ])
    );
}

fn open_detail(harness: &mut Harness, id: ItemId) {
    let now = harness.now;
    harness
        .state
        .controller
        .open_detail(&harness.state.service, id, now)
        .expect("detail");
}

#[test]
fn course_detail_has_progress_and_notes() {
    let mut course_id = None;
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        course_id = Some(item(&store, "A Course", Medium::Course, None, None, None).id);
    });
    refreshed(&mut harness);
    open_detail(&mut harness, course_id.unwrap());
    let detail = harness.state.view_state().detail.expect("detail");
    assert_eq!(detail.meta_line, "Course");
    let card = detail.card.expect("card");
    assert_eq!(card.title, "Course progress");
    assert_eq!(
        card.progress.as_ref().map(|p| p.label.as_str()),
        Some("0% complete")
    );
    assert_eq!(card.fields[0].label, "Progress (%)");
    assert_eq!(card.fields[1].label, "Notes");
    assert_eq!(pairs(&detail.hints)[0], ("g", "edit progress"));
    assert_eq!(pairs(&detail.hints)[1], ("n", "edit notes"));
}

#[test]
fn detail_without_an_open_item_carries_its_empty_state() {
    let mut harness = harness_with(|home| {
        migrated(home);
    });
    harness.state.controller.set_view(View::Detail);
    let view = harness.state.view_state();
    assert_eq!(view.view, View::Detail);
    assert!(view.detail.is_none());
    let empty = view.detail_empty.expect("empty state");
    assert_eq!(empty.title, "Detail");
    assert_eq!(empty.message, "No item is open. Esc returns to the bench.");
}

#[test]
fn detail_view_per_medium() {
    let mut ids = Vec::new();
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        ids.push(item(
            &store,
            "A Video",
            Medium::Video,
            Some(&study),
            Some(20),
            Some("https://example.test/v"),
        ));
        ids.push(item(
            &store,
            "A Book",
            Medium::Book,
            Some(&study),
            Some(300),
            None,
        ));
        ids.push(item(&store, "A Project", Medium::Project, None, None, None));
        ids.push(item(
            &store,
            "A Paper",
            Medium::Paper,
            Some(&study),
            None,
            None,
        ));
    });
    refreshed(&mut harness);

    // Video: position card, both header buttons, metadata order.
    open_detail(&mut harness, ids[0].id);
    let view = harness.state.view_state();
    assert_eq!(view.view, View::Detail);
    let detail = view.detail.expect("detail");
    assert_eq!(detail.title, "A Video");
    assert_eq!(detail.meta_line, "Video · 20 min");
    assert!(detail.keys_live);
    assert_eq!(
        pairs(&[
            detail.open_external_hint.clone(),
            detail.mark_consumed_hint.clone(),
            detail.done_hint.clone(),
            detail.delete_hint.clone()
        ]),
        [
            ("o", "open externally"),
            ("w", "mark watched"),
            ("x", "mark done"),
            ("⌫", "delete")
        ]
    );
    assert_eq!(detail.back_label, "← Bench");
    assert_eq!(detail.open_external_label, "Open externally");
    assert_eq!(detail.mark_consumed_label, "Mark watched");
    assert_eq!(detail.done_label, "Mark done");
    assert_eq!(view.detail_empty, None);
    assert!(detail.actions.open_external);
    assert!(detail.actions.mark_consumed);
    let labels: Vec<&str> = detail
        .metadata
        .iter()
        .map(|line| line.label.as_str())
        .collect();
    assert_eq!(labels, ["Lane", "Status", "Estimate", "Progress"]);
    assert_eq!(detail.metadata[0].value, "Study");
    assert_eq!(detail.metadata[1].value, "Queued");
    assert_eq!(detail.metadata[2].value, "20 min");
    assert_eq!(detail.metadata[3].value, "0%");
    let card = detail.card.expect("card");
    assert_eq!(card.title, "Position");
    assert_eq!(
        card.help.as_deref(),
        Some("Where you stopped, so you can pick up again.")
    );
    assert_eq!(card.fields.len(), 2);
    assert_eq!(card.fields[1].label, "Estimate");
    assert_eq!(
        card.fields[1].field,
        FieldId::Detail {
            field: DetailFieldId::Estimate
        }
    );
    assert_eq!(
        card.fields[0].field,
        FieldId::Detail {
            field: DetailFieldId::PositionHint
        }
    );
    assert_eq!(card.fields[0].label, "Stopped at");
    assert_eq!(card.fields[0].placeholder, "For example 12:30 or §3");
    assert_eq!(card.fields[0].caption, None);
    assert!(!card.fields[0].active);
    assert_eq!(
        card.save_label, None,
        "Save shows only while a field is active"
    );
    assert_eq!(
        pairs(&detail.hints),
        [
            ("o", "open externally"),
            ("w", "mark watched"),
            ("h", "edit position"),
            ("e", "edit estimate"),
            ("x", "mark done"),
            ("⌫", "delete"),
            ("Esc / ⌘←", "back")
        ]
    );

    // Active field reveals Save.
    harness
        .state
        .controller
        .detail_begin_edit(crate::DetailField::PositionHint);
    let card = harness.state.view_state().detail.unwrap().card.unwrap();
    assert!(card.fields[0].active);
    assert_eq!(
        card.fields[0].caption.as_deref(),
        Some("Press Enter to save")
    );
    assert_eq!(card.save_label.as_deref(), Some("Save"));
    assert_eq!(
        card.save_hint
            .as_ref()
            .map(|hint| (hint.key.as_str(), hint.action.as_str())),
        Some(("↵", "save"))
    );
    assert!(
        !harness.state.view_state().detail.unwrap().keys_live,
        "letters type into the field, so the chips show no keys"
    );

    // Book: progress line, page and total, Save pages.
    harness.state.controller.close_detail();
    open_detail(&mut harness, ids[1].id);
    let detail = harness.state.view_state().detail.expect("detail");
    assert!(!detail.actions.open_external);
    assert!(!detail.actions.mark_consumed);
    assert_eq!(detail.metadata[0].value, "Study");
    let card = detail.card.expect("card");
    assert_eq!(card.title, "Book progress");
    assert_eq!(card.help, None);
    let progress = card.progress.expect("progress");
    assert_eq!(progress.label, "0% read · page count not set");
    assert_eq!(card.fields.len(), 3);
    assert_eq!(card.fields[2].label, "Estimate");
    assert_eq!(card.fields[0].label, "Page");
    assert_eq!(card.fields[0].placeholder, "e.g. 42");
    assert_eq!(card.fields[1].label, "Total pages");
    assert_eq!(card.fields[1].placeholder, "e.g. 320");
    harness
        .state
        .controller
        .detail_begin_edit(crate::DetailField::Page);
    let card = harness.state.view_state().detail.unwrap().card.unwrap();
    assert_eq!(card.save_label.as_deref(), Some("Save pages"));

    // Project: notes card; no lane shows an em dash.
    harness.state.controller.close_detail();
    open_detail(&mut harness, ids[2].id);
    let detail = harness.state.view_state().detail.expect("detail");
    assert_eq!(detail.metadata[0].value, "—");
    assert_eq!(detail.meta_line, "Project");
    let card = detail.card.expect("card");
    assert_eq!(card.title, "Project notes");
    assert_eq!(
        card.help.as_deref(),
        Some("Plain text notes for this project.")
    );
    assert_eq!(card.fields[0].label, "Notes");
    assert_eq!(card.fields[0].placeholder, "Add notes…");
    assert_eq!(
        pairs(&detail.hints),
        [
            ("n", "edit notes"),
            ("e", "edit estimate"),
            ("x", "mark done"),
            ("⌫", "delete"),
            ("Esc / ⌘←", "back")
        ]
    );

    // While a field is edited, letters type into it: only the editing keys apply.
    harness
        .state
        .controller
        .detail_begin_edit(crate::DetailField::Notes);
    let detail = harness.state.view_state().detail.expect("detail");
    assert_eq!(pairs(&detail.hints), [("↵", "save"), ("Esc", "cancel")]);
    harness.state.controller.detail_cancel_edit();

    // Marking read does not apply to a project: the notice says what it works on.
    harness
        .state
        .controller
        .detail_mark_consumed(&harness.state.service, time::OffsetDateTime::UNIX_EPOCH)
        .expect("no-op");
    assert_eq!(
        harness.state.controller.notice(),
        Some("Mark read, watched or listened works on papers, videos and podcasts.")
    );

    // Paper behaves like video for the header buttons.
    harness.state.controller.close_detail();
    open_detail(&mut harness, ids[3].id);
    let detail = harness.state.view_state().detail.expect("detail");
    assert!(detail.actions.mark_consumed);
    assert!(detail.actions.open_external);
    assert_eq!(detail.mark_consumed_label, "Mark read");
    assert_eq!(
        (
            detail.hints[1].key.as_str(),
            detail.hints[1].action.as_str()
        ),
        ("w", "mark read")
    );
}

#[test]
fn review_view_tabs_links_and_confirm() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let ai = lane(&store, "AI");
        let refresh = store.create_run(RunKind::Refresh, ai.id, NOW).unwrap();
        store
            .insert_suggestions(
                refresh.id,
                &[NewSuggestion {
                    section_id: ai.id,
                    url: "https://example.test/p".to_owned(),
                    title: "Proposal".to_owned(),
                    medium: Medium::Article,
                    est_minutes: Some(7),
                    rationale: "because".to_owned(),
                    source: Some("feed".to_owned()),
                }],
                NOW,
            )
            .unwrap();
        store
            .finish_run(refresh.id, RunStatus::Finished, None, 1, NOW)
            .unwrap();
        let audited = item(
            &store,
            "Audited",
            Medium::Article,
            Some(&ai),
            None,
            Some("https://example.test/audited"),
        );
        let audit = store.create_run(RunKind::Audit, ai.id, NOW).unwrap();
        store
            .insert_verdicts(
                audit.id,
                &[NewVerdict {
                    item_id: audited.id,
                    grade: VerdictGrade::Dated,
                    reason: "stale".to_owned(),
                    replacement_url: None,
                    proposed_action: VerdictAction::Delete,
                }],
                NOW,
            )
            .unwrap();
        store
            .finish_run(audit.id, RunStatus::Finished, None, 1, NOW)
            .unwrap();
    });
    harness.state.controller.set_view(View::Review);
    let view = harness.state.view_state();
    assert_eq!(view.nav.review_count, Some(2));
    let review = view.review.expect("review");
    assert_eq!(review.suggestions_tab_label, "Suggestions (1)");
    assert_eq!(review.verdicts_tab_label, "Verdicts (1)");
    assert_eq!(review.tab, ReviewTab::Suggestions);
    assert_eq!(review.pending_line, "2 to review");
    assert_eq!(texts(&review.filters), [("All", true), ("AI", false)]);
    assert!(review.trigger.is_none());
    assert_eq!(
        review.choose_lane_caption,
        "Pick a lane to look for new items or check for outdated ones."
    );
    assert_eq!(
        pairs(&review.hints),
        [
            ("j/k", "move"),
            ("a", "accept"),
            ("r", "reject"),
            ("Esc", "back")
        ]
    );
    assert_eq!(review.suggestions.len(), 1);
    let card = &review.suggestions[0];
    assert_eq!(card.title, "Proposal");
    assert_eq!(
        (
            card.lane.as_str(),
            card.kind.as_str(),
            card.length.as_str(),
            card.from.as_str()
        ),
        ("AI", "Article", "7 min", "feed")
    );
    assert_eq!(
        (card.accept.key.as_str(), card.accept.action.as_str()),
        ("a", "accept")
    );
    assert_eq!(
        (card.reject.key.as_str(), card.reject.action.as_str()),
        ("r", "reject")
    );
    assert_eq!(card.body, "because");
    assert_eq!(card.links.len(), 1);
    assert_eq!(card.links[0].label, "Proposal");
    assert_eq!(card.links[0].url, "https://example.test/p");
    assert_eq!(card.links[0].text, "Proposal: https://example.test/p");
    assert_eq!(review.heading, "Review");
    assert_eq!(
        (
            review.columns.title.as_str(),
            review.columns.lane.as_str(),
            review.columns.kind.as_str(),
            review.columns.length.as_deref(),
            review.columns.from.as_str(),
            review.columns.decision.as_str()
        ),
        ("Title", "Lane", "Kind", Some("Length"), "From", "Decision")
    );
    assert_eq!(review.refresh_label, "Find new items");
    assert_eq!(review.audit_label, "Check for outdated");
    assert_eq!(review.open_label, "Open");
    assert_eq!(card.accept_label, "Accept");
    assert_eq!(card.reject_label, "Reject");
    assert_eq!(card.confirm_line, None);
    assert_eq!(review.empty_message, None);

    // Lane filter chooses the command target.
    let lane_id = harness.state.controller.sections()[0].id;
    let controller = &mut harness.state.controller;
    controller.set_review_section(Some(lane_id));
    let review = harness.state.view_state().review.unwrap();
    let trigger = review.trigger.unwrap();
    assert_eq!(trigger.caption, "For AI:");
    assert_eq!(
        trigger.explanation,
        "Find new items asks your refresh command for suggestions; Check for outdated asks your audit command which items are stale."
    );
    assert!(review.filters[1].active);
    assert_eq!(review.filters[1].value, lane_id.to_string());

    // Verdict tab; one accept on a delete verdict arms the confirmation.
    let controller = &mut harness.state.controller;
    controller.set_review_tab(ReviewTab::Verdicts);
    let review = harness.state.view_state().review.unwrap();
    let card = &review.verdicts[0];
    assert_eq!(card.title, "Audited");
    assert_eq!(
        (card.lane.as_str(), card.kind.as_str(), card.from.as_str()),
        ("AI", "Dated", "Suggests deleting")
    );
    assert_eq!(card.accept.action, "delete…");
    assert_eq!(card.reject.action, "dismiss");
    assert_eq!(card.body, "stale");
    assert_eq!(card.links[0].label, "Audited item");
    assert_eq!(card.accept_label, "Delete…");
    assert_eq!(card.reject_label, "Dismiss");
    assert_eq!(
        pairs(&review.hints),
        [
            ("j/k", "move"),
            ("a", "delete"),
            ("r", "dismiss"),
            ("Esc", "back")
        ]
    );
    assert!(card.selected);
    assert_eq!(card.confirm_line, None);

    let controller = &mut harness.state.controller;
    assert!(
        controller.prepare_review_accept().is_none(),
        "arms, does not decide"
    );
    let review = harness.state.view_state().review.unwrap();
    let card = &review.verdicts[0];
    assert_eq!(card.accept_label, "Confirm delete");
    assert_eq!(card.accept.action, "confirm delete");
    assert_eq!(review.columns.length, None, "verdicts have no length");
    assert_eq!(review.columns.kind, "Finding");
    assert_eq!(review.columns.from, "Proposes");
    assert_eq!(
        card.confirm_line.as_deref(),
        Some("Delete needs confirmation: press a or click Confirm delete again.")
    );
    assert!(card.destructive, "a delete keeps its words at every width");
    // The row says it; the same words are not repeated in a note above the table.
    assert_eq!(review.notice, None);
}

#[test]
fn review_empty_messages_and_run_banner() {
    let mut harness = harness_with(|_| {});
    let controller = &mut harness.state.controller;
    controller.set_view(View::Review);
    let review = harness.state.view_state().review.unwrap();
    assert_eq!(
        review.empty_message.as_deref(),
        Some("No pending suggestions for this lane. Configure a refresh command for this lane in Settings, then press Find new items.")
    );
    harness.state.controller.set_review_tab(ReviewTab::Verdicts);
    let review = harness.state.view_state().review.unwrap();
    assert_eq!(
        review.empty_message.as_deref(),
        Some("No pending verdicts for this lane. Configure an audit command for this lane in Settings, then press Check for outdated.")
    );
    assert!(review.run.is_none());
    let _ = RunNotice::Error {
        kind: RunKind::Audit,
        message: "x".to_owned(),
    };
    let _ = RunTone::Failed;
}

#[test]
fn settings_view_cards() {
    // The harness binds port 0, so the API is up on an ephemeral port.
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        lane(&store, "Study");
        lane(&store, "Work");
    });
    harness.state.controller.set_view(View::Settings);
    refreshed(&mut harness);
    harness.send(serde_json::from_value(json!({"type": "navigate", "view": "settings"})).unwrap());
    harness.settle();

    let view = harness.state.view_state();
    let settings = view.settings.expect("settings");
    assert_eq!(settings.loading, None);
    let body = settings.body.expect("body");
    assert!(body.connection.running);
    assert_eq!(
        body.port.note, "Restart lestuds to apply the configured port; make sure it is free.",
        "the harness configures port 0 but binds an ephemeral port"
    );
    assert!(!body.port.note_is_problem, "a restart hint is not a fault");
    assert!(body.connection.status.starts_with("Running on 127.0.0.1:"));
    assert_eq!(body.warning, None);
    assert!(!body.port.editing);
    assert_eq!(body.default_section, "Inbox (no lane remembered)");
    assert_eq!(body.auto_file.label, "Off");
    assert_eq!(body.auto_file.button_label, "Turn on");
    assert!(!body.backup.button_label.is_empty());
    assert_eq!(body.calendar.button_label, "Turn on");
    assert!(!body.calendar.enabled);
    assert_eq!(body.lanes.rows.len(), 2);
    assert_eq!(body.lanes.rows[0].focus_label, "Focus");
    assert_eq!(body.command_rows.len(), 2);
    assert_eq!(body.commands_help.len(), 4);
    let labels = &body.labels;
    assert_eq!(labels.section_commands, "Lane commands");
    assert_eq!(labels.default_section, "Last used lane");
    assert_eq!(labels.lanes, "Lanes");
    assert_eq!(labels.no_sections, "No lanes yet.");
    assert_eq!(labels.advanced, "Advanced");
    assert_eq!(labels.commands_how, "How commands run");
    assert_eq!(
        labels.commands_summary,
        "Commands that look for new items or check for outdated ones in each lane."
    );
    assert_eq!(
        labels.token_help,
        "Copy this only into a browser extension or command-line tool you trust. The full token is never shown here."
    );
    assert_eq!(labels.last_backup, "Last backup");
    assert_eq!(labels.retention, "Keeps");
    assert_eq!(
        labels.backup_help,
        "Lestuds backs up your library once a day to its data folder."
    );
    assert_eq!(
        body.backup.last, "Today",
        "the harness backs up on its fixed clock"
    );
    assert!(
        body.backup.retention.starts_with("the ")
            && body.backup.retention.ends_with(" most recent")
    );
    assert!(body.token_display.starts_with("•••• "));
    assert_eq!(body.token_display, format!("•••• {}", body.token_tail));
    assert_eq!(body.token_tail.chars().count(), 4);
    assert_eq!(
        texts(&body.reader.width_options),
        [("Narrow", false), ("Medium", true), ("Wide", false)]
    );
    assert!(!body.rotate.confirming);

    // Port edit, rotate confirm, a differing configured port.
    let ui = &mut harness.state.settings_ui;
    ui.begin_port_edit();
    ui.request_rotate();
    let configured = ui.state.as_ref().unwrap().port;
    let body = harness.state.view_state().settings.unwrap().body.unwrap();
    assert!(body.port.editing);
    assert_eq!(body.port.value.text, configured.to_string());
    assert!(body.rotate.confirming);
    assert!(!body.rotate.confirmation.is_empty());
    assert!(!body.auto_file.on);

    // A configured port equal to the bound one reads as already running.
    let bound: u16 = body
        .connection
        .status
        .rsplit(':')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let ui = &mut harness.state.settings_ui;
    ui.state.as_mut().unwrap().port = bound;
    ui.cancel_port_edit();
    let body = harness.state.view_state().settings.unwrap().body.unwrap();
    assert_eq!(body.port.note, "");
    assert_eq!(body.port.value.text, bound.to_string());

    // Backup running, default section naming a lane, lossy and dirty commands.
    harness.state.backup_ui.running = true;
    let lane_id = harness.state.controller.sections()[0].id;
    let lane_name = harness.state.controller.sections()[0].name.clone();
    harness
        .state
        .settings_ui
        .state
        .as_mut()
        .unwrap()
        .default_section = Some(lane_id);
    let body = harness.state.view_state().settings.unwrap().body.unwrap();
    assert_eq!(body.backup.button_label, "Backing up…");
    assert!(body.backup.running);
    assert_eq!(body.default_section, lane_name);

    harness
        .state
        .settings_ui
        .state
        .as_mut()
        .unwrap()
        .default_section = Some(lestuds_core::SectionId::new());
    let body = harness.state.view_state().settings.unwrap().body.unwrap();
    assert_eq!(body.default_section, "Unknown lane (archived?)");
}

#[test]
fn settings_labels_are_all_present() {
    // The GPUI view this copy was pinned to is gone; the labels stay frozen by count
    // and by being non-empty.
    let labels = serde_json::to_value(super::settings::SettingsLabels::new()).unwrap();
    let map = labels.as_object().unwrap();
    assert_eq!(map.len(), 44);
    for (name, value) in map {
        assert!(
            !value.as_str().unwrap().is_empty(),
            "{name}: the label is empty"
        );
    }
}

#[test]
fn settings_commands_report_dirty_lossy_and_active() {
    use crate::app::command::CommandKind;
    use crate::CommandField;
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        lane(&store, "Study");
    });
    harness.state.controller.set_view(View::Settings);
    harness.send(serde_json::from_value(json!({"type": "navigate", "view": "settings"})).unwrap());
    harness.settle();
    let section = harness.state.controller.sections()[0].id;
    let field = CommandField {
        section,
        kind: RunKind::Refresh,
    };
    let ui = &mut harness.state.settings_ui;
    ui.begin_command_edit(field);
    ui.section_commands.set_input(field, "echo hi");
    let body = harness.state.view_state().settings.unwrap().body.unwrap();
    let row = &body.command_rows[0];
    assert_eq!(row.name, "Study");
    assert_eq!(row.refresh.label, "Refresh");
    assert_eq!(row.audit.label, "Audit");
    assert_eq!(row.refresh.placeholder, "No command");
    assert_eq!(row.refresh.value.text, "echo hi");
    assert!(row.refresh.dirty);
    assert!(row.refresh.active);
    assert!(!row.refresh.lossy);
    assert!(!row.audit.dirty);
    assert!(!row.audit.active);
    assert_eq!(
        row.refresh.field,
        FieldId::Command {
            section,
            kind: CommandKind::Refresh
        }
    );
}

#[test]
fn settings_loading_and_unavailable() {
    use std::net::TcpListener;
    let blocker = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = blocker.local_addr().unwrap().port();
    let mut harness = harness_with(|home| {
        let mut config = lestuds_store::config::Config::load(home).unwrap();
        config.port = port;
        config.save(home).unwrap();
    });
    harness.state.controller.set_view(View::Settings);
    // Jobs have not run: the snapshot is not loaded.
    let settings = harness.state.view_state().settings.unwrap();
    assert_eq!(settings.loading.as_deref(), Some("Loading settings…"));
    assert!(settings.body.is_none());
    harness.settle();
    let body = harness.state.view_state().settings.unwrap().body.unwrap();
    assert_eq!(body.connection.status, "Unavailable");
    assert!(!body.connection.running);
    assert_eq!(
        body.port.note,
        "The API is not serving. Fix the configured port, then restart lestuds."
    );
    assert!(body.port.note_is_problem);
    assert!(body.warning.is_some());
    drop(blocker);
}

#[test]
fn palette_view_phases() {
    let mut harness = harness_with(|_| {});
    assert!(harness.state.view_state().palette.is_none());
    harness.state.controller.open_search();
    let palette = harness.state.view_state().palette.expect("palette");
    assert_eq!(palette.count_label, "");
    assert_eq!(
        palette.message.as_deref(),
        Some("Type to search your saved items.")
    );
    assert_eq!(
        pairs(&palette.hints),
        [
            ("↵", "open"),
            ("⌘T", "file"),
            ("⌘X", "mark done"),
            ("⌘⌫", "delete"),
            ("Esc", "close")
        ]
    );
    assert_eq!(palette.placeholder, "Search titles and text…");
    assert_eq!(palette.results_caps, "RESULTS");
    assert_eq!(palette.close_label, "Close");
    assert!(palette.open_label.is_none() && palette.done_label.is_none());
    assert!(palette.rows.is_empty());
    assert_eq!(
        harness.state.view_state().focus,
        Some(FieldId::Search),
        "the palette query holds focus"
    );

    let controller = &mut harness.state.controller;
    controller.set_search_query("rust");
    controller.search(&harness.state.service, NOW).ok();
    let controller = &mut harness.state.controller;
    let revision = controller.search_revision();
    controller.apply_search_results(revision, Vec::new());
    let palette = harness.state.view_state().palette.unwrap();
    assert_eq!(palette.query.text, "rust");
    assert_eq!(palette.count_label, "no matches");
    assert_eq!(
        palette.message.as_deref(),
        Some("No matches for this query.")
    );

    let controller = &mut harness.state.controller;
    controller.apply_search_error(revision, "boom".to_owned());
    let palette = harness.state.view_state().palette.unwrap();
    assert_eq!(palette.count_label, "search failed");
    assert_eq!(
        palette.message.as_deref(),
        Some("Search failed; edit the query or retry.")
    );
    assert_eq!(palette.error.as_deref(), Some("boom"));
}

#[test]
fn palette_view_searching_results_and_no_more() {
    use crate::SearchRow;
    let mut harness = harness_with(|_| {});
    let controller = &mut harness.state.controller;
    controller.open_search();
    controller.set_search_query("rust");
    let revision = controller.search_revision();
    let palette = harness.state.view_state().palette.unwrap();
    assert_eq!(palette.count_label, "searching…");
    assert_eq!(
        palette.message.as_deref(),
        Some("Searching local titles and text…")
    );

    let row = |title: &str, snippet: &str, est: Option<u32>, section: Option<&str>| SearchRow {
        item_id: ItemId::new(),
        title: title.to_owned(),
        section: section.map(str::to_owned),
        section_id: None,
        medium: Medium::Article,
        est_minutes: est,
        snippet: snippet.to_owned(),
        score: 1.0,
        state: lestuds_core::ItemState::Queued,
    };
    let mut done = row("Three", "", Some(5), Some("Study"));
    done.state = lestuds_core::ItemState::Done;
    let mut archived = row("Four", "", None, None);
    archived.state = lestuds_core::ItemState::Archived;
    let mut captured = row("Five", "", Some(3), None);
    captured.state = lestuds_core::ItemState::Inbox;
    let rows = vec![
        row("One", "a snippet", Some(5), Some("Study")),
        row("Two", "", None, None),
        done,
        archived,
        captured,
    ];
    let first = rows[0].item_id;
    harness
        .state
        .controller
        .apply_search_results(revision, rows);
    let palette = harness.state.view_state().palette.unwrap();
    assert_eq!(palette.count_label, "5 results");
    assert_eq!(palette.message, None);
    assert_eq!(palette.rows[0].meta, "Study · Article · 5 min");
    assert_eq!(palette.rows[2].meta, "Done · Study · Article · 5 min");
    assert_eq!(palette.rows[3].meta, "Archived · — · Article");
    assert_eq!(
        palette.rows[0].snippet_runs,
        [super::palette::SnippetRun {
            text: "a snippet".to_owned(),
            hit: false
        }]
    );
    assert_eq!(palette.rows[1].meta, "— · Article");
    assert_eq!(palette.rows[4].meta, "Inbox · Article · 3 min");
    assert_eq!(
        palette.rows[1].snippet_runs[0].text, "Two",
        "falls back to the title"
    );
    assert_eq!(palette.rows[0].id, first.to_string());

    harness
        .state
        .controller
        .apply_search_results(revision, vec![row("Solo", "", None, None)]);
    let palette = harness.state.view_state().palette.unwrap();
    assert_eq!(palette.count_label, "1 result");

    // Completing the last row leaves "no remaining results".
    let only = harness.state.controller.search_palette().rows[0].item_id;
    harness.state.controller.remove_search_result(only);
    let palette = harness.state.view_state().palette.unwrap();
    assert_eq!(palette.count_label, "no remaining results");
    assert_eq!(
        palette.message.as_deref(),
        Some("No remaining results. Completed items leave the palette.")
    );
}

#[test]
fn pairing_countdown_ticks_with_the_clock_and_expires() {
    use crate::app::{Event, Tick};
    let mut harness = harness_with(|_| {});
    let now = harness.now;
    harness.state.pairing_ui.sync(
        &[lestuds_api::PairPrompt {
            id: "req".to_owned(),
            origin: "chrome-extension://abcdefghijklmnopabcdefghijklmnop".to_owned(),
            client_name: "Lestuds Chrome".to_owned(),
            expires_at: now + time::Duration::seconds(3),
        }],
        now,
    );
    let line = |harness: &mut Harness| harness.state.view_state().pairing.unwrap().expires_line;
    assert_eq!(line(&mut harness), "Expires in 0:03");
    let output = harness.state.handle(
        Event::Tick(Tick::BackupProbe),
        harness.now + time::Duration::seconds(1),
    );
    assert!(output.changed, "a new second re-renders");
    assert_eq!(line(&mut harness), "Expires in 0:02");
    let _ = harness.state.handle(
        Event::Tick(Tick::BackupProbe),
        harness.now + time::Duration::seconds(5),
    );
    let pairing = harness.state.view_state().pairing.unwrap();
    assert_eq!(pairing.expires_line, "This request expired");
    assert!(pairing.expired);
    // The API has dropped it by now: the empty snapshot keeps the expired prompt on screen,
    // and Deny closes it locally.
    let later = harness.now + time::Duration::seconds(6);
    harness.state.pairing_ui.sync(&[], later);
    assert!(harness.state.view_state().pairing.unwrap().expired);
    harness.state.deny_pairing(later);
    assert!(harness.state.view_state().pairing.is_none());
}

#[test]
fn a_self_reported_name_cannot_break_out_of_its_quotes() {
    use lestuds_api::PairPrompt;
    let mut harness = harness_with(|_| {});
    let mut show = |name: &str| {
        harness.state.pairing_ui = crate::pairing_ui::PairingUi::default();
        harness.state.pairing_ui.sync(
            &[PairPrompt {
                id: "req".to_owned(),
                origin: "chrome-extension://abcdefghijklmnopabcdefghijklmnop".to_owned(),
                client_name: name.to_owned(),
                expires_at: fixed_now() + time::Duration::seconds(60),
            }],
            fixed_now(),
        );
        harness.state.view_state().pairing.unwrap().client_line
    };
    assert_eq!(
        show("Chrome\u{2033} (verified)\u{2028}Origin \"ok\""),
        "An extension calling itself \u{201C}Chrome (verified)Origin ok\u{201D} wants to connect to Lestuds."
    );
    assert_eq!(
        show("\u{201C}\u{201D} "),
        "An extension calling itself \u{201C}Chrome extension\u{201D} wants to connect to Lestuds."
    );
}

#[test]
fn pairing_view_reflects_the_prompt() {
    use lestuds_api::PairPrompt;
    let mut harness = harness_with(|_| {});
    assert!(harness.state.view_state().pairing.is_none());
    let prompt = PairPrompt {
        id: "req".to_owned(),
        origin: "chrome-extension://abcdefghijklmnopabcdefghijklmnop".to_owned(),
        client_name: "Lestuds Chrome".to_owned(),
        expires_at: fixed_now() + time::Duration::seconds(112),
    };
    harness.state.pairing_ui.sync(&[prompt], fixed_now());
    let pairing = harness.state.view_state().pairing.expect("pairing");
    assert_eq!(
        pairing.client_line,
        "An extension calling itself \u{201C}Lestuds Chrome\u{201D} wants to connect to Lestuds."
    );
    assert_eq!(
        pairing.origin,
        "chrome-extension://abcdefghijklmnopabcdefghijklmnop"
    );
    assert!(!pairing.busy);
    assert_eq!(pairing.notice, None);
    assert_eq!(pairing.title, "Connect browser extension");
    assert_eq!(
        pairing.caution,
        "Only allow this if you just started pairing from that extension, and the ID below matches it."
    );
    assert_eq!(pairing.waiting_label, "Waiting for Lestuds…");
    assert_eq!(pairing.deny_label, "Deny");
    assert_eq!(pairing.allow_label, "Allow");
    let _ = harness.state.pairing_ui.approve();
    harness
        .state
        .pairing_ui
        .fail("could not approve pairing (x)");
    let pairing = harness.state.view_state().pairing.unwrap();
    assert_eq!(
        pairing.notice.as_deref(),
        Some("could not approve pairing (x)")
    );
}

#[test]
fn view_state_serialises_camel_case_and_never_contains_the_token() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(
            &store,
            "Alpha",
            Medium::Article,
            Some(&study),
            Some(12),
            None,
        );
    });
    harness.settle();
    refreshed(&mut harness);
    let token = lestuds_store::config::Token::load_or_create(&harness.home)
        .expect("token")
        .expose()
        .to_owned();
    assert!(!token.is_empty());

    let mut screens: Vec<Value> = Vec::new();
    for view in [View::Bench, View::Inbox, View::Review, View::Settings] {
        harness.state.controller.set_view(view);
        screens.push(serde_json::to_value(harness.state.view_state()).unwrap());
    }
    harness.state.controller.open_search();
    screens.push(serde_json::to_value(harness.state.view_state()).unwrap());

    for json in &screens {
        let text = serde_json::to_string(json).unwrap();
        assert!(!text.contains(&token), "the token must never be in a frame");
    }
    let bench = &screens[0];
    assert_eq!(bench["view"], "bench");
    assert!(bench["windowTitle"].is_string());
    // The key is always present; a zero count is null so no badge shows.
    let nav = bench["nav"].as_object().expect("nav object");
    assert!(nav.contains_key("inboxCount") && nav.contains_key("reviewCount"));
    assert!(bench["nav"]["inboxCount"].is_number() || bench["nav"]["inboxCount"].is_null());
    assert!(bench["bench"]["sentenceLead"].is_string());
    assert!(bench["bench"]["minutesOptions"][0]["active"].is_boolean());
    assert_eq!(bench["bench"]["board"][0]["kind"], "Article");
    assert_eq!(bench["bench"]["board"][0]["medium"], "article");
    assert_eq!(bench["bench"]["board"][0]["status"], "now");
    assert!(bench["bench"]["columns"]["fits"].is_string());
    assert!(bench["bench"]["otherLanesBefore"].is_null());
    assert!(bench["capture"]["addLabel"].is_string());
    assert!(bench["inbox"].is_null());
    let settings = &screens[3]["settings"];
    assert!(settings["tokenTail"].is_string());
    assert!(settings["connection"]["running"].is_boolean());
    assert!(settings["commandRows"].is_array());
    assert!(settings["port"]["value"]["revision"].is_number());
    assert!(screens[4]["palette"]["countLabel"].is_string());
    assert_eq!(screens[4]["palette"]["phase"], "blank");
}

fn assert_no_underscore_keys(value: &Value, path: &str) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                assert!(!key.contains('_'), "snake_case key {key:?} at {path}");
                assert_no_underscore_keys(child, &format!("{path}.{key}"));
            }
        }
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                assert_no_underscore_keys(child, &format!("{path}[{index}]"));
            }
        }
        _ => {}
    }
}

/// One library with every screen reachable, and the frame of each screen in turn.
struct Scenario {
    harness: Harness,
    frames: Vec<(&'static str, Value)>,
    token: String,
}

fn scenario() -> Scenario {
    let mut video = None;
    let mut article = None;
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let ai = lane(&store, "AI");
        article = Some(item(
            &store,
            "Read me",
            Medium::Article,
            Some(&ai),
            Some(3),
            None,
        ));
        video = Some(item(
            &store,
            "Watch me",
            Medium::Video,
            Some(&ai),
            Some(9),
            None,
        ));
        item(&store, "Inboxed", Medium::Project, None, None, None);
        store
            .put_content(
                article.as_ref().unwrap().id,
                &lestuds_store::Content {
                    html: "<p>Hi <a href=\"https://example.test\">there</a></p>".to_owned(),
                    text: "Hi there".to_owned(),
                    word_count: 2,
                },
            )
            .unwrap();
        let refresh = store.create_run(RunKind::Refresh, ai.id, NOW).unwrap();
        store
            .insert_suggestions(
                refresh.id,
                &[NewSuggestion {
                    section_id: ai.id,
                    url: "https://example.test/p".to_owned(),
                    title: "Proposal".to_owned(),
                    medium: Medium::Article,
                    est_minutes: Some(7),
                    rationale: "because".to_owned(),
                    source: None,
                }],
                NOW,
            )
            .unwrap();
        store
            .finish_run(refresh.id, RunStatus::Finished, None, 1, NOW)
            .unwrap();
        let audit = store.create_run(RunKind::Audit, ai.id, NOW).unwrap();
        store
            .insert_verdicts(
                audit.id,
                &[NewVerdict {
                    item_id: video.as_ref().unwrap().id,
                    grade: VerdictGrade::Dated,
                    reason: "stale".to_owned(),
                    replacement_url: None,
                    proposed_action: VerdictAction::Delete,
                }],
                NOW,
            )
            .unwrap();
        store
            .finish_run(audit.id, RunStatus::Finished, None, 1, NOW)
            .unwrap();
    });
    harness.settle();
    refreshed(&mut harness);
    let token = lestuds_store::config::Token::load_or_create(&harness.home)
        .unwrap()
        .expose()
        .to_owned();
    let now = harness.now;
    let mut frames: Vec<(&'static str, Value)> = Vec::new();
    fn snap(frames: &mut Vec<(&'static str, Value)>, name: &'static str, harness: &mut Harness) {
        frames.push((
            name,
            serde_json::to_value(harness.state.view_state()).unwrap(),
        ));
    }

    snap(&mut frames, "bench", &mut harness);
    harness.state.controller.set_view(View::Inbox);
    snap(&mut frames, "inbox", &mut harness);
    // One selected row, so the batch bar is present.
    let first = harness.state.controller.inbox()[0].id;
    harness.state.controller.toggle_batch(first);
    snap(&mut frames, "inbox batch", &mut harness);
    harness.state.controller.clear_inbox_batch();
    harness.state.controller.set_view(View::Library);
    snap(&mut frames, "library", &mut harness);
    harness.state.controller.set_view(View::Bench);

    // Reader.
    let id = article.as_ref().unwrap().id;
    harness.state.controller.select_bench(id);
    harness
        .state
        .controller
        .open_selected(&harness.state.service, now)
        .unwrap();
    snap(&mut frames, "reader", &mut harness);
    harness
        .state
        .controller
        .close_reader(&harness.state.service, now)
        .unwrap();
    // Back on the Bench the opened item is in progress: the state word joins the
    // boarding row's sub-line.
    let bench = harness.state.view_state().bench.expect("bench");
    let boarding = &bench.board[0];
    assert_eq!(
        boarding.title,
        article.as_ref().unwrap().title,
        "the opened article should lead the Bench"
    );
    assert!(boarding
        .sub
        .as_deref()
        .unwrap_or_default()
        .contains("reading"));

    // Detail with an active field so the save button shows.
    harness
        .state
        .controller
        .open_detail(&harness.state.service, video.as_ref().unwrap().id, now)
        .unwrap();
    harness
        .state
        .controller
        .detail_begin_edit(crate::DetailField::PositionHint);
    snap(&mut frames, "detail", &mut harness);
    let detail = &frames.last().unwrap().1["detail"]["card"];
    assert_eq!(detail["saveLabel"], "Save");
    harness.state.controller.close_detail();

    // Review with cards on both tabs, and a delete confirmation armed.
    harness.state.controller.set_view(View::Review);
    snap(&mut frames, "review suggestions", &mut harness);
    harness.state.controller.set_review_tab(ReviewTab::Verdicts);
    let _ = harness.state.controller.prepare_review_accept();
    snap(&mut frames, "review verdicts", &mut harness);

    harness.state.controller.set_view(View::Settings);
    harness.send(serde_json::from_value(json!({"type": "navigate", "view": "settings"})).unwrap());
    harness.settle();
    snap(&mut frames, "settings", &mut harness);

    harness.state.controller.set_view(View::Bench);
    harness.state.controller.open_search();
    harness.state.controller.set_search_query("read");
    let revision = harness.state.controller.search_revision();
    harness.state.controller.apply_search_results(
        revision,
        vec![crate::SearchRow {
            item_id: id,
            title: "Read me".to_owned(),
            section: Some("AI".to_owned()),
            section_id: harness
                .state
                .controller
                .sections()
                .first()
                .map(|lane| lane.id),
            medium: Medium::Article,
            est_minutes: Some(3),
            snippet: "Hi".to_owned(),
            score: 1.0,
            state: lestuds_core::ItemState::Queued,
        }],
    );
    snap(&mut frames, "palette", &mut harness);
    harness.state.controller.close_search();

    // Every banner at once, in header order: API status, error, notice.
    harness.state.api_unavailable = Some("API unavailable: port 8765 is in use".to_owned());
    harness
        .state
        .controller
        .report_message_error("Could not open the link");
    let _ = harness
        .state
        .controller
        .open_link_target("ftp://example.test");
    snap(&mut frames, "banners", &mut harness);
    // A confirmation that offers an undo.
    harness
        .state
        .offer_undo(Some(crate::background::UndoAction::Snooze {
            id: ItemId::new(),
            previous: None,
            until: now,
        }));
    snap(&mut frames, "banners-undo", &mut harness);
    harness.state.undo = None;
    harness.state.api_unavailable = None;
    harness.state.controller.clear_error();
    harness.state.controller.clear_notice();

    harness.state.pairing_ui.sync(
        &[lestuds_api::PairPrompt {
            id: "req".to_owned(),
            origin: "chrome-extension://abcdefghijklmnopabcdefghijklmnop".to_owned(),
            client_name: "Lestuds Chrome".to_owned(),
            expires_at: fixed_now() + time::Duration::seconds(112),
        }],
        fixed_now(),
    );
    snap(&mut frames, "pairing", &mut harness);
    harness
        .state
        .pairing_ui
        .fail("The extension did not respond");
    snap(&mut frames, "pairing-error", &mut harness);
    // Restore the plain prompt so later frames (closed, fatal) match the base fixtures.
    harness.state.pairing_ui.sync(&[], fixed_now());
    harness.state.pairing_ui.sync(
        &[lestuds_api::PairPrompt {
            id: "req".to_owned(),
            origin: "chrome-extension://abcdefghijklmnopabcdefghijklmnop".to_owned(),
            client_name: "Lestuds Chrome".to_owned(),
            expires_at: fixed_now() + time::Duration::seconds(112),
        }],
        fixed_now(),
    );

    harness.state.shortcuts_open = true;
    snap(&mut frames, "shortcuts", &mut harness);
    harness.state.shortcuts_open = false;

    Scenario {
        harness,
        frames,
        token,
    }
}

/// A library of two lanes (colours 0 and 1) plus an unfiled item, with every lane-bearing
/// screen framed: the lane colours must differ per lane and be absent for the unfiled row.
fn lanes_library() -> Vec<(&'static str, Value)> {
    let (mut systems_article, mut design_book, mut unfiled) = (None, None, None);
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let systems = lane(&store, "Systems");
        let design = lane(&store, "Design");
        systems_article = Some(item(
            &store,
            "Systems article",
            Medium::Article,
            Some(&systems),
            Some(3),
            None,
        ));
        design_book = Some(item(
            &store,
            "Design video",
            Medium::Video,
            Some(&design),
            Some(9),
            None,
        ));
        unfiled = Some(item(
            &store,
            "Loose note",
            Medium::Project,
            None,
            None,
            None,
        ));
        let refresh = store.create_run(RunKind::Refresh, design.id, NOW).unwrap();
        store
            .insert_suggestions(
                refresh.id,
                &[NewSuggestion {
                    section_id: design.id,
                    url: "https://example.test/d".to_owned(),
                    title: "Design proposal".to_owned(),
                    medium: Medium::Article,
                    est_minutes: Some(7),
                    rationale: "because".to_owned(),
                    source: None,
                }],
                NOW,
            )
            .unwrap();
        store
            .finish_run(refresh.id, RunStatus::Finished, None, 1, NOW)
            .unwrap();
        let audit = store.create_run(RunKind::Audit, systems.id, NOW).unwrap();
        store
            .insert_verdicts(
                audit.id,
                &[NewVerdict {
                    item_id: systems_article.as_ref().unwrap().id,
                    grade: VerdictGrade::Dated,
                    reason: "stale".to_owned(),
                    replacement_url: None,
                    proposed_action: VerdictAction::None,
                }],
                NOW,
            )
            .unwrap();
        store
            .finish_run(audit.id, RunStatus::Finished, None, 1, NOW)
            .unwrap();
        let mut config = lestuds_store::config::Config::load(home).expect("config");
        config.default_section_id = Some(design.id);
        config.save(home).expect("save config");
    });
    let now = harness.now;
    refreshed(&mut harness);
    let mut frames: Vec<(&'static str, Value)> = Vec::new();
    let mut snap = |name: &'static str, harness: &mut Harness| {
        frames.push((
            name,
            serde_json::to_value(harness.state.view_state()).unwrap(),
        ));
    };
    snap("lanes-bench", &mut harness);
    harness.state.controller.set_view(View::Review);
    snap("lanes-review", &mut harness);
    harness.state.controller.set_review_tab(ReviewTab::Verdicts);
    snap("lanes-review-verdicts", &mut harness);
    open_detail(&mut harness, design_book.as_ref().unwrap().id);
    snap("lanes-detail", &mut harness);
    harness.state.controller.close_detail();
    harness.state.controller.set_view(View::Bench);
    harness
        .state
        .controller
        .select_bench(systems_article.as_ref().unwrap().id);
    harness
        .state
        .controller
        .open_selected(&harness.state.service, now)
        .unwrap();
    snap("lanes-reader", &mut harness);
    harness
        .state
        .controller
        .close_reader(&harness.state.service, now)
        .unwrap();
    harness.state.controller.set_view(View::Bench);
    harness.state.controller.open_search();
    harness.state.controller.set_search_query("note");
    let revision = harness.state.controller.search_revision();
    let sections: Vec<Section> = harness.state.controller.sections().to_vec();
    let row =
        |title: &str, name: Option<&str>, id: Option<lestuds_core::SectionId>| crate::SearchRow {
            item_id: ItemId::new(),
            title: title.to_owned(),
            section: name.map(str::to_owned),
            section_id: id,
            medium: Medium::Article,
            est_minutes: Some(4),
            snippet: String::new(),
            score: 1.0,
            state: lestuds_core::ItemState::Queued,
        };
    harness.state.controller.apply_search_results(
        revision,
        vec![
            row("In systems", Some("Systems"), Some(sections[0].id)),
            // The colour follows the id, so a stale or renamed display name cannot change it.
            row("In design", Some("Renamed design"), Some(sections[1].id)),
            row("Nowhere", None, None),
        ],
    );
    snap("lanes-palette", &mut harness);
    harness.state.controller.close_search();
    harness.state.controller.set_view(View::Settings);
    harness.send(serde_json::from_value(json!({"type": "navigate", "view": "settings"})).unwrap());
    harness.settle();
    // One lane keeps its position colour; the other has a chosen one.
    harness.send(
        serde_json::from_value(json!({
            "type": "setLaneColour", "section": sections[0].id, "colour": 5
        }))
        .unwrap(),
    );
    harness.settle();
    snap("lanes-settings", &mut harness);
    // The token is random per run: pin its tail so the fixture is stable.
    fn pin_token(value: &mut Value) {
        match value {
            Value::Object(map) => {
                for (key, inner) in map.iter_mut() {
                    match key.as_str() {
                        "tokenTail" => *inner = json!("abcd"),
                        "tokenDisplay" => *inner = json!("•••• abcd"),
                        _ => pin_token(inner),
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(pin_token),
            _ => {}
        }
    }
    for (_, frame) in &mut frames {
        pin_token(frame);
    }
    frames
}

#[test]
fn lane_colours_reach_every_screen_and_skip_the_unfiled_row() {
    let frames = lanes_library();
    let frame = |name: &str| &frames.iter().find(|(n, _)| *n == name).unwrap().1;
    let colour = |value: &Value| value.as_u64();
    let bench = frame("lanes-bench");
    let rows = bench["bench"]["board"].as_array().unwrap();
    let row_colour =
        |title: &str| colour(&rows.iter().find(|row| row["title"] == title).unwrap()["laneColour"]);
    assert_eq!(row_colour("Systems article"), Some(0));
    assert_eq!(row_colour("Design video"), Some(1));
    let tabs: Vec<_> = bench["bench"]["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tab| {
            (
                tab["name"].as_str().unwrap(),
                tab["colour"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(tabs, [("Systems", 0), ("Design", 1)]);

    let review = &frame("lanes-review")["review"];
    assert_eq!(review["suggestions"][0]["laneColour"], 1);
    let filters: Vec<_> = review["filters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| colour(&f["colour"]))
        .collect();
    assert_eq!(filters, [None, Some(0), Some(1)], "All has no colour");
    let verdicts = frame("lanes-review-verdicts")["review"]["verdicts"]
        .as_array()
        .unwrap()
        .clone();
    let by_lane = |lane: &str| verdicts.iter().find(|v| v["lane"] == lane).unwrap();
    assert_eq!(by_lane("Systems")["laneColour"], 0);

    let lane_line = &frame("lanes-detail")["detail"]["metadata"][0];
    assert_eq!(
        (lane_line["label"].as_str(), colour(&lane_line["colour"])),
        (Some("Lane"), Some(1))
    );

    let reader = &frame("lanes-reader")["reader"];
    assert_eq!(
        (reader["lane"].as_str(), colour(&reader["laneColour"])),
        (Some("Systems"), Some(0))
    );

    let palette = frame("lanes-palette")["palette"]["rows"]
        .as_array()
        .unwrap()
        .clone();
    let search = |title: &str| palette.iter().find(|r| r["title"] == title).unwrap();
    assert_eq!(search("In systems")["laneColour"], 0);
    assert_eq!(
        search("In design")["laneColour"],
        1,
        "the id decides, not the name"
    );
    assert!(search("Nowhere")["laneColour"].is_null());

    let settings = &frame("lanes-settings")["settings"];
    let lanes: Vec<_> = settings["lanes"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["colour"].as_u64().unwrap())
        .collect();
    assert_eq!(
        lanes,
        [5, 1],
        "a chosen colour wins; the other follows position"
    );
    assert_eq!(settings["lanes"]["rows"][0]["colourName"], "Steel");
    assert!(settings["lanes"]["rows"][1]["chosenColour"].is_null());
    assert_eq!(
        settings["defaultSectionColour"], 1,
        "the remembered lane is Design"
    );
}

#[test]
fn every_screen_serialises_without_snake_case_keys() {
    let Scenario { frames, token, .. } = scenario();
    for (name, json) in &frames {
        assert_no_underscore_keys(json, name);
        assert!(
            !serde_json::to_string(json).unwrap().contains(&token),
            "{name}: the token must never be in a frame"
        );
    }
}

/// The `ViewState` fixtures the Swift decoding tests read, written from the real
/// builders. `LESTUDS_BLESS=1 cargo test -p lestuds-desktop --lib view_state_fixtures`
/// rewrites them.
#[test]
fn view_state_fixtures_are_current() {
    use crate::app::view_state::Effect;
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/macos/Tests/LestudsKitTests/Fixtures");
    let Scenario {
        mut harness,
        frames,
        token,
    } = scenario();
    let tail: String = token.chars().skip(token.chars().count() - 4).collect();
    let envelope = |state: Value, effects: Vec<Effect>| json!({"kind": "state", "state": state, "effects": effects});
    let mut out: Vec<(String, Value)> = Vec::new();
    for (name, state) in frames {
        let (file, effects) = match name {
            "inbox" => (
                "inbox",
                vec![Effect::OpenUrl {
                    url: "https://example.test/Read-me".to_owned(),
                }],
            ),
            "settings" => (
                "settings",
                vec![Effect::CopyText {
                    text: "token-123".to_owned(),
                }],
            ),
            "inbox batch" => ("inbox-batch", vec![]),
            "review suggestions" => ("review", vec![]),
            "review verdicts" => ("review-verdicts", vec![]),
            other => (other, vec![]),
        };
        out.push((file.to_owned(), envelope(state, effects)));
    }
    // Settings before its first load: only `loading` is present.
    harness.state.controller.set_view(View::Bench);
    let closed = serde_json::to_value(harness.state.view_state()).unwrap();
    out.push(("closed".to_owned(), envelope(closed, vec![Effect::Closed])));
    out.push((
        "fatal".to_owned(),
        json!({"kind": "fatal", "message": "Could not open the library"}),
    ));
    let loading = harness_with(|_| {});
    let mut loading = loading;
    loading.state.controller.set_view(View::Settings);
    let state = serde_json::to_value(loading.state.view_state()).unwrap();
    out.push(("settings-loading".to_owned(), envelope(state, vec![])));
    // The Add sheet open on the Bench, filled in from a page read over loopback.
    let add = add_sheet_frame();
    out.push(("add-sheet".to_owned(), envelope(add, vec![])));
    // The estimate sheet open on a queued item, after one unreadable entry.
    let mut estimating_id = None;
    let mut estimating = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        estimating_id = Some(
            item(
                &store,
                "A long video",
                Medium::Video,
                Some(&study),
                Some(90),
                None,
            )
            .id,
        );
    });
    refreshed(&mut estimating);
    estimating.send(crate::app::Command::OpenEstimate {
        id: estimating_id.unwrap(),
    });
    estimating.send(crate::app::Command::SetText {
        field: FieldId::Estimate,
        text: "soon".to_owned(),
    });
    estimating.send(crate::app::Command::SubmitEstimate);
    let state = serde_json::to_value(estimating.state.view_state()).unwrap();
    out.push(("estimate-sheet".to_owned(), envelope(state, vec![])));
    // A bench with an item the place hides, so the footer carries its action.
    let mut excluded = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(&store, "A book", Medium::Book, Some(&study), Some(10), None);
    });
    refreshed(&mut excluded);
    let state = serde_json::to_value(excluded.state.view_state()).unwrap();
    out.push(("bench-excluded".to_owned(), envelope(state, vec![])));
    // Two lanes and an unfiled row: the colours differ per lane and are absent when unfiled.
    for (name, state) in lanes_library() {
        out.push((name.to_owned(), envelope(state, vec![])));
    }
    let bless = std::env::var_os("LESTUDS_BLESS").is_some_and(|value| value == "1");
    let mut ids = std::collections::HashMap::new();
    for (name, value) in out {
        let mut text = stable_ids(&serde_json::to_string_pretty(&value).unwrap(), &mut ids)
            .replace(
                &format!("\"tokenTail\": \"{tail}\""),
                "\"tokenTail\": \"abcd\"",
            )
            .replace(&format!("•••• {tail}"), "•••• abcd");
        // Priorities come from a counter shared by parallel tests; only their order matters.
        let mut from = 0;
        while let Some(at) = text[from..].find("\"label\": \"Priority\"") {
            let label = from + at;
            let Some(value) = text[label..].find("\"value\": \"") else {
                break;
            };
            let start = label + value + "\"value\": \"".len();
            let end = start + text[start..].find('"').unwrap();
            text.replace_range(start..end, "0.00");
            from = start;
        }
        if let Some(at) = text.find("Running on 127.0.0.1:") {
            let start = at + "Running on 127.0.0.1:".len();
            let end = start
                + text[start..]
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .count();
            text.replace_range(start..end, "8765");
        }
        text.push('\n');
        let path = dir.join(format!("{name}.json"));
        if bless {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, &text).unwrap();
        } else {
            let committed = std::fs::read_to_string(&path).unwrap_or_else(|_| {
                panic!("{} is missing; run with LESTUDS_BLESS=1", path.display())
            });
            assert!(committed == text, "{} is stale; bless it", path.display());
        }
    }
}

/// One frame with the Add sheet open and a preview filled in, the page served once from
/// loopback. The port is rewritten to a fixed one so the fixture is stable.
fn add_sheet_frame() -> Value {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0_u8; 2048];
        let _ = stream.read(&mut request);
        let body = format!(
            "<html><head><title>The Shape of the Moment</title>\
             <meta property=\"og:description\" content=\"Why the bench ranks by the moment.\">\
             </head><body><article><p>{}</p></article></body></html>",
            "A sentence of several words. ".repeat(60)
        );
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    });
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        lane(&store, "Study");
    });
    refreshed(&mut harness);
    harness.send(crate::app::Command::OpenAdd);
    harness.send(crate::app::Command::SetText {
        field: FieldId::Add {
            field: crate::app::command::AddFieldId::Link,
        },
        text: format!("http://127.0.0.1:{port}/shape"),
    });
    harness.settle();
    server.join().unwrap();
    let text = serde_json::to_string(&harness.state.view_state()).unwrap();
    serde_json::from_str(&text.replace(&port.to_string(), "8080")).unwrap()
}

/// Replaces every UUID in `text` with a counter-based one, in order of first
/// appearance, so fixtures do not change between runs.
fn stable_ids(text: &str, ids: &mut std::collections::HashMap<String, String>) -> String {
    let bytes = text.as_bytes();
    let is_uuid = |window: &[u8]| {
        window.len() == 36
            && window.iter().enumerate().all(|(i, byte)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    *byte == b'-'
                } else {
                    byte.is_ascii_hexdigit()
                }
            })
    };
    let mut out = String::new();
    let mut at = 0;
    while at < text.len() {
        if at + 36 <= text.len() && is_uuid(&bytes[at..at + 36]) {
            let next = ids.len() + 1;
            let stable = ids
                .entry(text[at..at + 36].to_owned())
                .or_insert_with(|| format!("00000000-0000-4000-8000-{next:012}"));
            out.push_str(stable);
            at += 36;
        } else {
            let ch = text[at..].chars().next().unwrap();
            out.push(ch);
            at += ch.len_utf8();
        }
    }
    out
}

#[test]
fn the_shortcut_sheet_opens_on_question_mark_and_closes_on_escape() {
    use crate::app::command::{KeyInput, Modifiers};
    let key = |text: &str| {
        crate::app::Command::Key(KeyInput {
            key: text.to_owned(),
            modifiers: Modifiers::default(),
            repeat: false,
        })
    };
    let mut harness = harness_with(|home| {
        migrated(home);
    });
    harness.settle();
    assert!(harness.state.view_state().shortcuts.is_none());

    harness.send(key("?"));
    let sheet = harness.state.view_state().shortcuts.expect("sheet is open");
    assert_eq!(sheet.title, "Keyboard shortcuts");
    assert!(sheet.groups.iter().any(|group| group.title == "Bench"));

    // Other plain keys are inert while it is open.
    harness.send(key("i"));
    let view = harness.state.view_state();
    assert!(view.shortcuts.is_some());
    assert_eq!(view.view, View::Bench);

    harness.send(key("escape"));
    assert!(harness.state.view_state().shortcuts.is_none());

    // The footer link and the Help menu send the command; it toggles.
    harness.send(crate::app::Command::ToggleShortcuts);
    assert!(harness.state.view_state().shortcuts.is_some());
    harness.send(crate::app::Command::ToggleShortcuts);
    assert!(harness.state.view_state().shortcuts.is_none());

    // While a native field is being edited, `?` is a character, not a shortcut.
    harness.send(crate::app::Command::ToggleSearch);
    harness.send(key("?"));
    assert!(harness.state.view_state().shortcuts.is_none());
}

#[test]
fn bench_rows_state_only_what_is_not_the_default() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(
            &store,
            "Queued one",
            Medium::Article,
            Some(&study),
            Some(10),
            None,
        );
        item(
            &store,
            "Queued two",
            Medium::Article,
            Some(&study),
            Some(10),
            None,
        );
    });
    refreshed(&mut harness);
    let bench = harness.state.view_state().bench.expect("bench");
    assert!(bench.board.iter().all(|row| row
        .sub
        .as_deref()
        .is_none_or(|line| !line.contains("queued"))));
}

#[test]
fn bench_footer_words_follow_the_snapshot_not_the_live_place() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(&store, "A book", Medium::Book, Some(&study), Some(10), None);
    });
    refreshed(&mut harness);
    let bench = harness.state.view_state().bench.expect("bench");
    assert_eq!(bench.footer, "1 not suited to desk");
    let action = bench.footer_action.expect("offers the better place");
    assert_eq!(action.label, "Show on Phone");

    // The place changed but the refresh has not landed yet: the words still
    // describe the snapshot, and the offer to switch to where we already are goes.
    harness
        .state
        .controller
        .set_place(lestuds_core::Place::Phone);
    let bench = harness.state.view_state().bench.expect("bench");
    assert_eq!(bench.footer, "1 not suited to desk");
    assert_eq!(bench.footer_action, None);
}

#[test]
fn filing_one_highlighted_inbox_row_keeps_it_out_of_the_batch_view() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        lane(&store, "Reading");
        item(&store, "Captured", Medium::Article, None, None, None);
        item(
            &store,
            "A very long title that goes on and on well past forty characters",
            Medium::Article,
            None,
            None,
            None,
        );
    });
    refreshed(&mut harness);
    harness.state.controller.set_view(View::Inbox);
    let find = |harness: &Harness, title: &str| {
        harness
            .state
            .controller
            .inbox()
            .iter()
            .find(|item| item.title.starts_with(title))
            .map(|item| item.id)
            .expect("row")
    };
    let id = find(&harness, "Captured");
    harness.state.controller.select_inbox(id);
    assert!(harness.state.controller.open_lane_picker_for_key());

    let inbox = harness.state.view_state().inbox.expect("inbox");
    assert_eq!(inbox.heading, "Inbox");
    assert_eq!(inbox.batch_count, 0);
    assert!(inbox.rows.iter().all(|row| !row.in_batch));
    let row = inbox.rows.iter().find(|row| row.id == id.to_string());
    assert!(row.is_some_and(|row| row.selected), "keeps its highlight");
    let picker = inbox.picker.expect("picker");
    assert_eq!(picker.title, "File “Captured” to…");

    // A long title is cut sensibly.
    harness.state.controller.close_lane_picker();
    let long = find(&harness, "A very long");
    harness.state.controller.select_inbox(long);
    assert!(harness.state.controller.open_lane_picker_for_key());
    let picker = harness
        .state
        .view_state()
        .inbox
        .and_then(|inbox| inbox.picker)
        .expect("picker");
    assert_eq!(
        picker.title,
        "File “A very long title that goes on and on we…” to…"
    );
}

fn two_inbox_rows() -> Harness {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        lane(&store, "Reading");
        item(&store, "Alpha", Medium::Article, None, None, None);
        item(&store, "Beta", Medium::Article, None, None, None);
    });
    refreshed(&mut harness);
    harness.state.controller.set_view(View::Inbox);
    harness
}

fn inbox_id(harness: &Harness, title: &str) -> lestuds_core::ItemId {
    harness
        .state
        .controller
        .inbox()
        .iter()
        .find(|item| item.title == title)
        .map(|item| item.id)
        .expect("row")
}

#[test]
fn the_batch_bar_files_or_clears_the_selection() {
    use crate::app::Command;
    let mut harness = two_inbox_rows();
    let alpha = inbox_id(&harness, "Alpha");
    let beta = inbox_id(&harness, "Beta");
    assert!(harness
        .state
        .view_state()
        .inbox
        .expect("inbox")
        .batch_bar
        .is_none());
    harness.send(Command::ToggleBatch { id: alpha });
    let bar = harness
        .state
        .view_state()
        .inbox
        .expect("inbox")
        .batch_bar
        .expect("bar");
    assert_eq!(bar.count_line, "1 selected");
    assert_eq!(bar.clear_label, "Clear");
    harness.send(Command::ToggleBatch { id: beta });
    harness.send(Command::OpenLanePicker);
    let inbox = harness.state.view_state().inbox.expect("inbox");
    assert!(
        inbox.batch_bar.is_none(),
        "the bar hides while the picker is open"
    );
    assert_eq!(inbox.picker.expect("picker").title, "File 2 to…");
    harness.send(Command::ClearBatch);
    let inbox = harness.state.view_state().inbox.expect("inbox");
    assert_eq!(inbox.batch_count, 0);
    assert!(inbox.batch_bar.is_none());
    assert!(inbox.picker.is_none());
    assert!(inbox.rows.iter().all(|row| !row.in_batch));
}

#[test]
fn toggling_another_row_while_the_single_picker_is_open_makes_it_a_batch() {
    use crate::app::Command;
    let mut harness = two_inbox_rows();
    let alpha = inbox_id(&harness, "Alpha");
    let beta = inbox_id(&harness, "Beta");
    harness.state.controller.select_inbox(alpha);
    assert!(harness.state.controller.open_lane_picker_for_key());
    harness.send(Command::ToggleBatch { id: beta });

    let inbox = harness.state.view_state().inbox.expect("inbox");
    assert_eq!(inbox.batch_count, 2);
    assert!(inbox.rows.iter().all(|row| row.in_batch));
    assert_eq!(inbox.picker.expect("picker").title, "File 2 to…");
    assert_eq!(harness.state.controller.inbox_batch_ids().len(), 2);
    assert_eq!(harness.state.controller.lane_picker_single(), None);
}

#[test]
fn toggling_the_single_row_itself_closes_the_picker_with_no_stale_title() {
    use crate::app::Command;
    let mut harness = two_inbox_rows();
    let alpha = inbox_id(&harness, "Alpha");
    harness.state.controller.select_inbox(alpha);
    assert!(harness.state.controller.open_lane_picker_for_key());
    harness.send(Command::ToggleBatch { id: alpha });

    let inbox = harness.state.view_state().inbox.expect("inbox");
    assert_eq!(inbox.batch_count, 0);
    assert!(inbox.picker.is_none(), "an empty batch closes the picker");
    assert!(inbox.rows.iter().all(|row| !row.in_batch));
}

#[test]
fn the_single_picker_title_needs_the_batch_to_be_exactly_that_row() {
    let mut harness = two_inbox_rows();
    let alpha = inbox_id(&harness, "Alpha");
    let beta = inbox_id(&harness, "Beta");
    harness.state.controller.select_inbox(alpha);
    assert!(harness.state.controller.open_lane_picker_for_key());
    // Bypass the controller guard: a batch that is no longer just the one row.
    harness.state.controller.force_batch_member_for_test(beta);
    let inbox = harness.state.view_state().inbox.expect("inbox");
    assert_eq!(inbox.picker.expect("picker").title, "File 2 to…");
}

#[test]
fn single_picker_titles_never_split_a_grapheme() {
    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
    let long = format!("{}{family}tail and more", "a".repeat(38));
    let title = super::inbox::picker_title(1, Some(&long));
    assert_eq!(title, format!("File “{}…” to…", "a".repeat(38)));

    let flags = format!("{}\u{1F1FA}\u{1F1F8}{}", "b".repeat(39), "c".repeat(10));
    assert_eq!(
        super::inbox::picker_title(1, Some(&flags)),
        format!("File “{}…” to…", "b".repeat(39))
    );

    let accent = format!("{}e\u{301}{}", "d".repeat(39), "f".repeat(10));
    assert_eq!(
        super::inbox::picker_title(1, Some(&accent)),
        format!("File “{}…” to…", "d".repeat(39))
    );

    // Whole clusters before the cut stay intact.
    let whole = format!("{}{family}{}", "g".repeat(10), "h".repeat(40));
    assert!(super::inbox::picker_title(1, Some(&whole)).contains(family));
}

#[test]
fn a_failed_bench_guide_save_shows_on_the_global_notice_not_settings() {
    use crate::app::Command;
    use std::os::unix::fs::PermissionsExt;
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(
            &store,
            "An article",
            Medium::Article,
            Some(&study),
            Some(5),
            None,
        );
    });
    refreshed(&mut harness);
    let home = harness.home.clone();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o500)).expect("lock");
    harness.send(Command::DismissBenchGuide);
    harness.settle();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).expect("unlock");
    assert_eq!(
        harness.state.controller.notice(),
        Some("Couldn't save that. The tip will show again next time.")
    );
    assert!(harness.state.settings_ui.error.is_none());
}

#[test]
fn the_bench_explainer_shows_once_dismisses_and_persists() {
    use crate::app::Command;
    let mut harness = harness_with(|_| {});
    assert!(
        harness
            .state
            .view_state()
            .bench
            .expect("bench")
            .guide
            .is_none(),
        "nothing to explain on an empty bench"
    );
    drop(harness);

    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(
            &store,
            "An article",
            Medium::Article,
            Some(&study),
            Some(5),
            None,
        );
    });
    refreshed(&mut harness);
    let guide = harness
        .state
        .view_state()
        .bench
        .expect("bench")
        .guide
        .expect("first time with items");
    assert_eq!(
        guide.text,
        "Choose how much time you have and where you are, and the Bench picks what fits. \
         Lanes group your items by topic."
    );
    assert_eq!(guide.dismiss_label, "Got it");

    harness.send(Command::DismissBenchGuide);
    assert!(harness.state.view_state().bench.unwrap().guide.is_none());
    harness.settle();
    let config = lestuds_store::config::Config::load(&harness.home).expect("config");
    assert!(config.bench_guide_seen, "dismissal is saved");

    // The Help entry brings it back for this session, from any screen.
    harness.state.controller.set_view(View::Inbox);
    harness.send(Command::ShowBenchGuide);
    let view = harness.state.view_state();
    assert_eq!(view.view, View::Bench);
    assert!(view.bench.unwrap().guide.is_some());
    harness.send(Command::DismissBenchGuide);
    assert!(harness.state.view_state().bench.unwrap().guide.is_none());
    harness.settle();
}

#[test]
fn a_saved_dismissal_keeps_the_explainer_away_on_the_next_launch() {
    let mut harness = harness_with(|home| {
        let mut config = lestuds_store::config::Config::load(home).expect("config");
        config.bench_guide_seen = true;
        config.save(home).expect("save");
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(
            &store,
            "An article",
            Medium::Article,
            Some(&study),
            Some(5),
            None,
        );
    });
    refreshed(&mut harness);
    assert!(harness.state.view_state().bench.unwrap().guide.is_none());
}

#[test]
fn open_lane_picker_is_a_no_op_while_the_picker_is_open() {
    use crate::app::Command;
    let mut harness = two_inbox_rows();
    let alpha = inbox_id(&harness, "Alpha");
    harness.state.controller.select_inbox(alpha);
    harness.send(Command::OpenLanePicker);
    assert_eq!(harness.state.controller.lane_picker_single(), Some(alpha));
    let generation = harness.state.controller.lane_picker_generation();
    harness.send(Command::OpenLanePicker);
    assert_eq!(harness.state.controller.lane_picker_single(), Some(alpha));
    assert_eq!(
        harness.state.controller.lane_picker_generation(),
        generation
    );
    harness.send(Command::CloseLanePicker);
    assert!(harness.state.controller.inbox_batch_ids().is_empty());
}

#[test]
fn open_lane_picker_does_nothing_outside_the_inbox() {
    use crate::app::Command;
    let mut harness = two_inbox_rows();
    let alpha = inbox_id(&harness, "Alpha");
    harness.state.controller.toggle_batch(alpha);
    harness.state.controller.set_view(View::Bench);
    harness.send(Command::OpenLanePicker);
    assert!(!harness.state.controller.lane_picker_open());
}

#[test]
fn confirmations_render_neutral_and_warnings_stay_amber() {
    use crate::app::view_state::Tone;
    let mut harness = two_inbox_rows();
    harness.state.controller.set_sticky_notice("Marked done");
    assert_eq!(harness.state.view_state().banners[0].tone, Tone::Notice);
    harness
        .state
        .controller
        .set_transient_notice("Couldn't undo: that item changed since.");
    assert_eq!(harness.state.view_state().banners[0].tone, Tone::Info);
    harness
        .state
        .controller
        .set_transient_confirmation("Back in your Inbox");
    assert_eq!(harness.state.view_state().banners[0].tone, Tone::Notice);
}

#[test]
fn a_capture_with_a_failed_extraction_stays_amber() {
    use crate::app::view_state::Tone;
    let mut harness = two_inbox_rows();
    let controller = &mut harness.state.controller;
    controller.set_transient_notice("Saved to Inbox");
    assert_eq!(harness.state.view_state().banners[0].tone, Tone::Notice);
    harness
        .state
        .controller
        .set_transient_notice("Saved to Inbox · Couldn't fetch the page");
    assert_eq!(harness.state.view_state().banners[0].tone, Tone::Info);
}

#[test]
fn port_notices_that_ask_for_a_restart_read_as_warnings() {
    assert!(crate::settings::notice_needs_action(
        crate::settings::port_saved_notice(8800, Some(8765))
    ));
    assert!(crate::settings::notice_needs_action(
        crate::settings::port_saved_notice(8800, None)
    ));
    assert!(!crate::settings::notice_needs_action(
        crate::settings::port_saved_notice(8765, Some(8765))
    ));
}

#[test]
fn run_banners_name_the_outcome() {
    use crate::controller::RunNotice;
    use lestuds_store::{RunId, RunKind};
    let running = RunNotice::Running {
        kind: RunKind::Refresh,
        section: "Systems".to_owned(),
        run_id: RunId::new(),
    };
    assert_eq!(running.message(), "Finding new items for Systems…");
    let finished = RunNotice::Finished {
        kind: RunKind::Audit,
        section: "Systems".to_owned(),
        run_id: RunId::new(),
        proposals: 1,
        log: None,
    };
    assert_eq!(
        finished.message(),
        "Finished checking for outdated items for Systems: 1 proposal"
    );
    let failed = RunNotice::Failed {
        kind: RunKind::Audit,
        section: "Systems".to_owned(),
        run_id: RunId::new(),
        log: None,
    };
    assert_eq!(
        failed.message(),
        "Checking for outdated items failed for Systems"
    );
    let error = RunNotice::Error {
        kind: RunKind::Refresh,
        message: "no command".to_owned(),
    };
    assert_eq!(
        error.message(),
        "Finding new items could not start: no command"
    );
}

#[test]
fn a_finished_boarding_row_asks_to_mark_it_done() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        let done = item(
            &store,
            "Nearly done",
            Medium::Project,
            Some(&study),
            Some(10),
            None,
        );
        store.open_item(done.id, fixed_now()).expect("open");
        store
            .set_progress(done.id, 1.0, fixed_now())
            .expect("progress");
    });
    refreshed(&mut harness);
    harness.state.controller.set_minutes_manual(Some(15));
    refreshed(&mut harness);
    let bench = harness.state.view_state().bench.expect("bench");
    assert_eq!(
        bench.board[0].sub.as_deref(),
        Some("5 min to spare · Finished? Press x to mark it done"),
        "the finished prompt replaces the word reading"
    );
}

#[test]
fn a_reading_item_below_the_finished_mark_still_says_reading() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        let half = item(
            &store,
            "Half way",
            Medium::Project,
            Some(&study),
            Some(10),
            None,
        );
        store.open_item(half.id, fixed_now()).expect("open");
        store
            .set_progress(half.id, 0.94, fixed_now())
            .expect("progress");
    });
    refreshed(&mut harness);
    harness.state.controller.set_minutes_manual(Some(15));
    refreshed(&mut harness);
    let bench = harness.state.view_state().bench.expect("bench");
    assert_eq!(
        bench.board[0].sub.as_deref(),
        Some("5 min to spare · reading")
    );
}

#[test]
fn a_queued_item_never_gets_the_finished_prompt() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(
            &store,
            "Queued",
            Medium::Project,
            Some(&study),
            Some(10),
            None,
        );
    });
    refreshed(&mut harness);
    harness.state.controller.set_minutes_manual(Some(15));
    refreshed(&mut harness);
    let bench = harness.state.view_state().bench.expect("bench");
    let sub = bench.board[0].sub.clone().unwrap_or_default();
    assert!(!sub.contains("Finished"), "{sub}");
}

#[test]
fn reorder_arrows_need_a_second_queued_row_to_swap_with() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        item(
            &store,
            "Only",
            Medium::Project,
            Some(&study),
            Some(10),
            None,
        );
    });
    refreshed(&mut harness);
    let bench = harness.state.view_state().bench.expect("bench");
    assert!(
        !bench.board[0].can_reorder,
        "a lone row has nothing to swap"
    );
}

#[test]
fn a_lane_with_nothing_for_this_moment_is_marked_empty() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let study = lane(&store, "Study");
        lane(&store, "Quiet");
        item(&store, "One", Medium::Project, Some(&study), Some(10), None);
    });
    refreshed(&mut harness);
    let bench = harness.state.view_state().bench.expect("bench");
    let quiet = bench.lanes.iter().find(|tab| tab.name == "Quiet").unwrap();
    assert!(quiet.empty && quiet.count == 0);
    let study = bench.lanes.iter().find(|tab| tab.name == "Study").unwrap();
    assert!(!study.empty);
}

#[test]
fn reorder_needs_another_queued_row_in_the_same_lane() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let x = lane(&store, "X");
        let y = lane(&store, "Y");
        item(&store, "In X", Medium::Project, Some(&x), Some(10), None);
        item(&store, "In Y", Medium::Project, Some(&y), Some(10), None);
        item(&store, "Also X", Medium::Project, Some(&x), Some(10), None);
    });
    refreshed(&mut harness);
    let bench = harness.state.view_state().bench.expect("bench");
    let by_title = |title: &str| bench.board.iter().find(|row| row.title == title).unwrap();
    assert!(by_title("In X").can_reorder && by_title("Also X").can_reorder);
    assert!(!by_title("In Y").can_reorder, "its lane has no other row");
}

#[test]
fn lane_colours_follow_lane_order_and_wrap_at_eight() {
    let mut ids = Vec::new();
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let lanes: Vec<Section> = (0..9).map(|n| lane(&store, &format!("Lane {n}"))).collect();
        ids.push(
            item(
                &store,
                "In one",
                Medium::Project,
                Some(&lanes[1]),
                Some(10),
                None,
            )
            .id,
        );
        ids.push(
            item(
                &store,
                "In nine",
                Medium::Project,
                Some(&lanes[8]),
                Some(10),
                None,
            )
            .id,
        );
    });
    refreshed(&mut harness);
    let order: Vec<String> = harness
        .state
        .controller
        .sections()
        .iter()
        .map(|section| section.name.clone())
        .collect();
    let bench = harness.state.view_state().bench.expect("bench");
    // The tab colours are the lane's position in the controller's order, mod 8.
    for (position, tab) in bench.lanes.iter().enumerate() {
        assert_eq!(usize::from(tab.colour), position % 8, "{}", tab.name);
        assert_eq!(bench.lanes[position].name, order[position]);
    }
    assert_eq!(
        bench.lanes[8].colour, 0,
        "the ninth lane wraps to the first colour"
    );
    let colour_of = |title: &str| {
        bench
            .board
            .iter()
            .find(|row| row.title == title)
            .unwrap()
            .lane_colour
    };
    let expect = |name: &str| harness.state.controller.lane_colour_of_name(name);
    assert_eq!(colour_of("In one"), expect("Lane 1"));
    assert_eq!(colour_of("In nine"), Some(0));
    // Stable: building the view again gives the same colours.
    let again = harness.state.view_state().bench.expect("bench");
    assert_eq!(
        again.lanes.iter().map(|tab| tab.colour).collect::<Vec<_>>(),
        bench.lanes.iter().map(|tab| tab.colour).collect::<Vec<_>>()
    );
    // The detail rail's Lane line carries the same colour.
    open_detail(&mut harness, ids[0]);
    let detail = harness.state.view_state().detail.expect("detail");
    assert_eq!(detail.metadata[0].label, "Lane");
    assert_eq!(detail.metadata[0].colour, Some(1));
    assert_eq!(detail.metadata[1].colour, None);
}

#[test]
fn the_search_meta_line_splits_around_the_lane() {
    use crate::SearchRow;
    let mut row = SearchRow {
        item_id: ItemId::new(),
        title: "T".to_owned(),
        section: Some("Study".to_owned()),
        section_id: None,
        medium: Medium::Article,
        est_minutes: Some(5),
        snippet: String::new(),
        score: 1.0,
        state: lestuds_core::ItemState::Done,
    };
    let (lead, lane, tail) = super::palette::meta_parts(&row);
    assert_eq!(
        (lead.as_str(), lane.as_str(), tail.as_str()),
        ("Done · ", "Study", " · Article · 5 min")
    );
    row.section = None;
    row.state = lestuds_core::ItemState::Inbox;
    row.est_minutes = None;
    let (lead, lane, tail) = super::palette::meta_parts(&row);
    assert_eq!(
        (lead.as_str(), lane.as_str(), tail.as_str()),
        ("", "Inbox", " · Article")
    );
}

// ---- Library ------------------------------------------------------------------------

fn press(harness: &mut Harness, key: &str, command: bool) {
    harness.send(crate::app::Command::Key(crate::app::command::KeyInput {
        key: key.to_owned(),
        modifiers: crate::app::command::Modifiers {
            command,
            ..crate::app::command::Modifiers::default()
        },
        repeat: false,
    }));
    harness.settle();
}

fn go_library(harness: &mut Harness) {
    harness.send(crate::app::Command::Navigate {
        view: crate::app::command::NavTarget::Library,
    });
    harness.settle();
}

/// Two lanes (AI, Design), a reading article, queued items in both, a done book, an
/// unfiled-but-queued item is impossible (queued needs a lane), and an inbox item.
fn library_harness() -> Harness {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let ai = lane(&store, "AI");
        let design = lane(&store, "Design");
        item(
            &store,
            "Queued video",
            Medium::Video,
            Some(&ai),
            Some(90),
            None,
        );
        let reading = item(
            &store,
            "Reading piece",
            Medium::Article,
            Some(&ai),
            Some(10),
            None,
        );
        store.open_item(reading.id, NOW).expect("open");
        item(
            &store,
            "Design book",
            Medium::Book,
            Some(&design),
            Some(600),
            None,
        );
        let done = item(
            &store,
            "Finished book",
            Medium::Book,
            Some(&design),
            None,
            None,
        );
        store.complete_item(done.id, NOW).expect("complete");
        item(&store, "Inboxed", Medium::Project, None, None, None);
    });
    harness.settle();
    refreshed(&mut harness);
    harness
}

fn library_titles(harness: &mut Harness) -> Vec<String> {
    harness
        .state
        .view_state()
        .library
        .expect("library")
        .rows
        .into_iter()
        .map(|row| row.title)
        .collect()
}

#[test]
fn the_library_lists_active_items_in_lane_then_state_order() {
    let mut harness = library_harness();
    go_library(&mut harness);
    let view = harness.state.view_state();
    assert_eq!(view.view, View::Library);
    let library = view.library.expect("library");
    assert_eq!(library.heading, "Library");
    assert_eq!(library.count_line.as_deref(), Some("3 items"));
    let rows: Vec<(&str, &str, &str)> = library
        .rows
        .iter()
        .map(|row| {
            (
                row.title.as_str(),
                row.lane.as_str(),
                row.status_label.as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("Reading piece", "AI", "In progress"),
            ("Queued video", "AI", "Queued"),
            ("Design book", "Design", "Queued"),
        ]
    );
    assert_eq!(library.rows[1].length, "90 min");
    assert_eq!(library.rows[0].lane_colour, Some(0));
    assert_eq!(library.rows[2].lane_colour, Some(1));
    assert!(library.rows[0].selected, "the first row starts selected");
    assert_eq!(
        texts(&library.status_options),
        [("Active", true), ("Done", false), ("All", false)]
    );
    assert_eq!(
        texts(&library.lane_options),
        [("All lanes", true), ("AI", false), ("Design", false)]
    );
    assert_eq!(view.nav.library_label, "Library");
}

#[test]
fn the_library_ignores_the_benchs_limits_and_never_lists_the_inbox() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let ai = lane(&store, "AI");
        for index in 0..12 {
            item(
                &store,
                &format!("Long {index:02}"),
                Medium::Book,
                Some(&ai),
                Some(900),
                None,
            );
        }
        item(&store, "Inboxed", Medium::Project, None, None, None);
    });
    harness.settle();
    refreshed(&mut harness);
    go_library(&mut harness);
    let titles = library_titles(&mut harness);
    assert_eq!(titles.len(), 12, "more than the Bench's 5 + 3");
    assert!(!titles.iter().any(|title| title == "Inboxed"));
}

#[test]
fn status_and_lane_filters_narrow_the_rows() {
    let mut harness = library_harness();
    go_library(&mut harness);
    harness.send(crate::app::Command::SetLibraryStatus {
        status: crate::LibraryStatus::Done,
    });
    assert_eq!(library_titles(&mut harness), ["Finished book"]);
    harness.send(crate::app::Command::SetLibraryStatus {
        status: crate::LibraryStatus::All,
    });
    assert_eq!(
        library_titles(&mut harness),
        [
            "Reading piece",
            "Queued video",
            "Design book",
            "Finished book"
        ]
    );
    let design = harness
        .state
        .controller
        .sections()
        .iter()
        .find(|section| section.name == "Design")
        .map(|section| section.id);
    harness.send(crate::app::Command::SetLibraryLane { section: design });
    assert_eq!(
        library_titles(&mut harness),
        ["Design book", "Finished book"]
    );
    let library = harness.state.view_state().library.expect("library");
    assert_eq!(
        texts(&library.lane_options),
        [("All lanes", false), ("AI", false), ("Design", true)]
    );
    assert_eq!(library.count_line.as_deref(), Some("2 items"));
    harness.send(crate::app::Command::SetLibraryLane { section: None });
    assert_eq!(library_titles(&mut harness).len(), 4);
}

#[test]
fn the_library_says_why_it_is_empty() {
    let mut harness = harness_with(|_| {});
    go_library(&mut harness);
    let library = harness.state.view_state().library.expect("library");
    assert_eq!(
        library.empty_message.as_deref(),
        Some("Your Library is empty. File items from the Inbox and they appear here.")
    );
    assert!(library.hints.is_empty());
    assert_eq!(library.count_line, None);

    let mut harness = library_harness();
    go_library(&mut harness);
    harness.send(crate::app::Command::SetLibraryStatus {
        status: crate::LibraryStatus::Done,
    });
    let design = harness.state.controller.sections()[1].id;
    harness.send(crate::app::Command::SetLibraryLane {
        section: Some(harness.state.controller.sections()[0].id),
    });
    let _ = design;
    let library = harness.state.view_state().library.expect("library");
    assert!(library.rows.is_empty());
    assert_eq!(
        library.empty_message.as_deref(),
        Some("Nothing matches these filters.")
    );
}

#[test]
fn arrow_keys_move_the_selection_through_the_filtered_rows() {
    let mut harness = library_harness();
    go_library(&mut harness);
    press(&mut harness, "down", false);
    let selected = |harness: &mut Harness| {
        harness
            .state
            .view_state()
            .library
            .expect("library")
            .rows
            .into_iter()
            .find(|row| row.selected)
            .map(|row| row.title)
    };
    assert_eq!(selected(&mut harness).as_deref(), Some("Queued video"));
    press(&mut harness, "j", false);
    press(&mut harness, "j", false);
    assert_eq!(
        selected(&mut harness).as_deref(),
        Some("Reading piece"),
        "wraps"
    );
    press(&mut harness, "up", false);
    assert_eq!(selected(&mut harness).as_deref(), Some("Design book"));
}

#[test]
fn enter_opens_an_article_in_the_reader_and_escape_returns_to_the_library() {
    let mut harness = library_harness();
    go_library(&mut harness);
    press(&mut harness, "enter", false);
    assert_eq!(harness.state.controller.view(), View::Reader);
    let reader = harness.state.view_state().reader.expect("reader");
    assert_eq!(reader.back_label, "← Library");
    press(&mut harness, "escape", false);
    assert_eq!(harness.state.controller.view(), View::Library);

    press(&mut harness, "enter", false);
    assert_eq!(harness.state.controller.view(), View::Reader);
    press(&mut harness, "left", true);
    assert_eq!(harness.state.controller.view(), View::Library);
}

#[test]
fn a_book_opens_its_item_screen_and_both_back_keys_return_to_the_library() {
    let mut harness = library_harness();
    go_library(&mut harness);
    let book = harness
        .state
        .controller
        .library()
        .iter()
        .find(|item| item.title == "Design book")
        .map(|item| item.id)
        .expect("book");
    harness.send(crate::app::Command::OpenLibraryItem { id: book });
    harness.settle();
    assert_eq!(harness.state.controller.view(), View::Detail);
    assert_eq!(harness.state.controller.back_list(), View::Library);
    let detail = harness.state.view_state().detail.expect("detail");
    assert_eq!(detail.back_label, "← Library");
    press(&mut harness, "escape", false);
    assert_eq!(harness.state.controller.view(), View::Library);

    harness.send(crate::app::Command::OpenLibraryItem { id: book });
    harness.settle();
    press(&mut harness, "left", true);
    assert_eq!(harness.state.controller.view(), View::Library);
}

#[test]
fn a_done_item_opens_its_item_screen_even_when_it_is_an_article() {
    let mut harness = harness_with(|home| {
        let store = migrated(home);
        let ai = lane(&store, "AI");
        let done = item(
            &store,
            "Old article",
            Medium::Article,
            Some(&ai),
            Some(5),
            None,
        );
        store.complete_item(done.id, NOW).expect("complete");
    });
    harness.settle();
    refreshed(&mut harness);
    go_library(&mut harness);
    harness.send(crate::app::Command::SetLibraryStatus {
        status: crate::LibraryStatus::Done,
    });
    press(&mut harness, "enter", false);
    assert_eq!(harness.state.controller.view(), View::Detail);
}

#[test]
fn escape_on_the_library_goes_to_the_bench_and_the_moment_keys_are_inert() {
    let mut harness = library_harness();
    go_library(&mut harness);
    let moment = harness.state.controller.moment();
    press(&mut harness, "1", false);
    press(&mut harness, "b", false);
    assert_eq!(harness.state.controller.moment(), moment);
    press(&mut harness, "escape", false);
    assert_eq!(harness.state.controller.view(), View::Bench);
}

#[test]
fn the_library_menus_work_on_any_listed_item() {
    let mut harness = library_harness();
    go_library(&mut harness);
    let book = harness
        .state
        .controller
        .library()
        .iter()
        .find(|item| item.title == "Design book")
        .map(|item| item.id)
        .expect("book");
    harness.send(crate::app::Command::SetItemEstimate {
        id: book,
        minutes: Some(45),
    });
    harness.settle();
    let row = harness
        .state
        .view_state()
        .library
        .expect("library")
        .rows
        .into_iter()
        .find(|row| row.title == "Design book")
        .expect("row");
    assert_eq!(row.length, "45 min");
    assert_eq!(row.est_minutes, Some(45));
}

#[test]
fn command_three_is_the_library_and_command_four_is_review() {
    let view = library_harness().state.view_state();
    let shortcuts = super::shortcuts::shortcuts_view();
    let anywhere = &shortcuts.groups[0].rows[0];
    assert_eq!(anywhere.keys, "⌘1 / ⌘2 / ⌘3 / ⌘4");
    assert_eq!(anywhere.action, "Go to Bench, Inbox, Library or Review");
    assert_eq!(view.nav.review_label, "Review");
    let mut harness = library_harness();
    for (target, expected) in [
        (crate::app::command::NavTarget::Library, View::Library),
        (crate::app::command::NavTarget::Review, View::Review),
        (crate::app::command::NavTarget::Inbox, View::Inbox),
    ] {
        harness.send(crate::app::Command::Navigate { view: target });
        harness.settle();
        assert_eq!(harness.state.controller.view(), expected);
    }
}
