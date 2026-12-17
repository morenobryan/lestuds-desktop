//! Reader exits, the scroll debounce, the progress and typography write chains,
//! the close flush and the ⌘K palette flows, driven through the app reducer.

#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use std::path::Path;

use lestuds_core::{Item, ItemId, Medium, NewItem, Section, SectionId, SectionKind};
use lestuds_desktop::app::command::Modifiers;
use lestuds_desktop::app::{Command, Delivery, Effect, Event, JobLabel, KeyInput, Tick};
use lestuds_desktop::{View, SCROLL_DEBOUNCE, SEARCH_DEBOUNCE};
use lestuds_store::config::{Config, ReaderFontSize, ReaderLineWidth};
use lestuds_store::{Content, Store};
use serde_json::{json, Value};
use support::{fixed_now, harness_with, Harness};
use time::Duration;

fn cmd(value: &Value) -> Command {
    serde_json::from_value(value.clone()).expect("command parses")
}

fn section(name: &str) -> Section {
    Section {
        id: SectionId::new(),
        name: name.to_owned(),
        kind: SectionKind::Evergreen,
        position: 0,
        is_focus: false,
        colour: None,
    }
}

fn item(title: &str, medium: Medium, section: Option<&Section>) -> Item {
    Item::new(
        ItemId::new(),
        NewItem {
            url: Some(format!("https://example.test/{title}")),
            title: title.to_owned(),
            medium,
            section_id: section.map(|s| s.id),
            est_minutes: Some(5),
        },
        fixed_now(),
    )
    .unwrap()
}

struct Seed {
    article: Item,
    other: Item,
    video: Item,
    inbox: Item,
}

fn seed(home: &Path) -> Seed {
    let mut store = Store::open(&home.join("lestuds.db")).unwrap();
    store.migrate().unwrap();
    let lane = section("Study");
    store.insert_section(&lane).unwrap();
    let article = item("zebrafish", Medium::Article, Some(&lane));
    let other = item("quokka", Medium::Article, Some(&lane));
    let video = item("narwhal", Medium::Video, Some(&lane));
    let inbox = item("axolotl", Medium::Article, None);
    for it in [&article, &other, &video, &inbox] {
        store.insert_item(it).unwrap();
    }
    store
        .put_content(
            article.id,
            &Content {
                html: "<p>Zebrafish body.</p>".to_owned(),
                text: "Zebrafish body.".to_owned(),
                word_count: 2,
            },
        )
        .unwrap();
    Seed {
        article,
        other,
        video,
        inbox,
    }
}

fn reader_harness() -> (Harness, Seed) {
    let mut seeded = None;
    let mut h = harness_with(|home| seeded = Some(seed(home)));
    h.send_and_settle(Command::Refresh);
    (h, seeded.unwrap())
}

/// Run exactly one queued job and feed its result back.
fn step(h: &mut Harness) -> JobLabel {
    let job = h.pending.pop_front().expect("a queued job");
    let label = job.label;
    let output = h.state.handle(Event::Done(job.run()), h.now);
    h.pending.extend(output.jobs);
    h.timers.extend(output.timers);
    h.effects.extend(output.effects);
    label
}

fn type_search(h: &mut Harness, text: &str) {
    h.send(cmd(
        &json!({"type": "setText", "field": {"type": "search"}, "text": text}),
    ));
    let tick = h.timers.last().expect("a debounce timer").tick;
    h.fire(tick);
}

/// Open `title` in the reader through the palette.
fn open_via_palette(h: &mut Harness, title: &str) {
    h.send(Command::ToggleSearch);
    type_search(h, title);
    h.send_and_settle(Command::SearchOpen);
}

fn scroll(h: &mut Harness, fraction: f64) -> Vec<Tick> {
    let before = h.timers.len();
    h.send(Command::ReaderScrolled { fraction });
    h.timers[before..].iter().map(|timer| timer.tick).collect()
}

fn stored_progress(h: &Harness, id: ItemId) -> f64 {
    Store::open(&h.home.join("lestuds.db"))
        .unwrap()
        .get_item(id)
        .unwrap()
        .unwrap()
        .progress
}

fn key(h: &mut Harness, key: &str) -> Vec<JobLabel> {
    h.send(Command::Key(KeyInput {
        key: key.to_owned(),
        modifiers: Modifiers::default(),
        repeat: false,
    }))
}

#[test]
fn reader_scrolled_pushes_only_when_the_displayed_percentage_changes() {
    let (mut h, _seeded) = reader_harness();
    open_via_palette(&mut h, "zebrafish");
    let changed = |h: &mut Harness, fraction: f64| {
        h.state
            .handle(Event::Command(Command::ReaderScrolled { fraction }), h.now)
            .changed
    };
    // The first scroll moves the bar and "% read" at once, not after the debounce.
    assert!(changed(&mut h, 0.4));
    // Same displayed percent (40%): nothing to push.
    assert!(!changed(&mut h, 0.402));
    assert!(changed(&mut h, 0.5));
}

#[test]
fn reader_scrolled_records_now_and_ticks_after_500_ms() {
    let (mut h, seeded) = reader_harness();
    open_via_palette(&mut h, "zebrafish");
    assert_eq!(h.state.controller().view(), View::Reader);

    let first = scroll(&mut h, 0.4);
    assert_eq!(h.state.controller().reader_progress(), Some(0.4));
    let Tick::ScrollTick { generation: g } = first[0] else {
        panic!("a scroll tick");
    };
    assert_eq!(
        h.timers.last().unwrap().after,
        SCROLL_DEBOUNCE.unsigned_abs()
    );

    h.advance(Duration::milliseconds(100));
    let second = scroll(&mut h, 0.5);
    assert_eq!(second, vec![Tick::ScrollTick { generation: g + 1 }]);

    h.advance(SCROLL_DEBOUNCE);
    assert!(h
        .state
        .handle(Event::Tick(Tick::ScrollTick { generation: g }), h.now)
        .jobs
        .is_empty());
    let output = h
        .state
        .handle(Event::Tick(Tick::ScrollTick { generation: g + 1 }), h.now);
    let labels: Vec<_> = output.jobs.iter().map(|job| job.label).collect();
    assert_eq!(labels, vec![JobLabel::SaveProgress]);
    for job in output.jobs {
        let done = job.run();
        h.state.handle(Event::Done(done), h.now);
    }
    assert!((stored_progress(&h, seeded.article.id) - 0.5).abs() < f64::EPSILON);
}

#[test]
fn scrolling_outside_the_reader_is_inert() {
    let (mut h, _) = reader_harness();
    assert!(scroll(&mut h, 0.4).is_empty());
}

#[test]
fn progress_chain_is_single_flight() {
    let (mut h, seeded) = reader_harness();
    open_via_palette(&mut h, "zebrafish");

    scroll(&mut h, 0.4);
    h.advance(SCROLL_DEBOUNCE);
    let g = h
        .state
        .handle(Event::Tick(Tick::ScrollTick { generation: 1 }), h.now);
    h.pending.extend(g.jobs);
    assert_eq!(h.labels(), vec![JobLabel::SaveProgress]);

    // A newer fraction while the first write is in flight queues nothing.
    h.advance(Duration::milliseconds(10));
    scroll(&mut h, 0.8);
    h.advance(SCROLL_DEBOUNCE);
    let more = h
        .state
        .handle(Event::Tick(Tick::ScrollTick { generation: 2 }), h.now);
    assert!(more.jobs.is_empty(), "no overlapping write");

    // The confirmation emits the newer value as the next write.
    assert_eq!(step(&mut h), JobLabel::SaveProgress);
    assert_eq!(h.labels(), vec![JobLabel::SaveProgress]);
    step(&mut h);
    assert!(h.pending.is_empty());
    assert!((stored_progress(&h, seeded.article.id) - 0.8).abs() < f64::EPSILON);
}

#[test]
fn a_failed_progress_write_is_cancelled_and_reported() {
    let (mut h, seeded) = reader_harness();
    open_via_palette(&mut h, "zebrafish");
    scroll(&mut h, 0.4);
    h.advance(SCROLL_DEBOUNCE);
    let out = h
        .state
        .handle(Event::Tick(Tick::ScrollTick { generation: 1 }), h.now);
    h.pending.extend(out.jobs);

    // Make the write fail by removing the item underneath it.
    Store::open(&h.home.join("lestuds.db"))
        .unwrap()
        .delete_item(seeded.article.id)
        .unwrap();
    step(&mut h);
    assert!(h.state.controller().error().is_some());
    // The value is back in the pending set, so the next tick writes it again.
    h.advance(SCROLL_DEBOUNCE);
    scroll(&mut h, 0.45);
    h.advance(SCROLL_DEBOUNCE);
    let again = h
        .state
        .handle(Event::Tick(Tick::ScrollTick { generation: 2 }), h.now);
    assert_eq!(again.jobs.len(), 1, "the cancelled write is retried");
}

#[test]
fn every_exit_target_flushes_the_latest_fraction() {
    for (label, run) in [
        ("closeReader", 0),
        ("navigate inbox", 1),
        ("navigate settings", 2),
        ("navigate review", 3),
        ("key i", 4),
        ("key escape", 5),
    ] {
        let (mut h, seeded) = reader_harness();
        open_via_palette(&mut h, "zebrafish");
        assert!(h.state.restore().is_some(), "{label}");
        scroll(&mut h, 0.25);
        scroll(&mut h, 0.65);
        let labels = match run {
            0 => h.send(Command::CloseReader),
            1 => h.send(cmd(&json!({"type": "navigate", "view": "inbox"}))),
            2 => h.send(cmd(&json!({"type": "navigate", "view": "settings"}))),
            3 => h.send(cmd(&json!({"type": "navigate", "view": "review"}))),
            4 => key(&mut h, "i"),
            _ => key(&mut h, "escape"),
        };
        assert!(
            labels.contains(&JobLabel::CloseReader),
            "{label}: {labels:?}"
        );
        assert!(
            h.state.restore().is_some(),
            "cleared only on commit: {label}"
        );
        h.settle();
        assert!(h.state.restore().is_none(), "{label}");
        assert_ne!(h.state.controller().view(), View::Reader, "{label}");
        assert!(
            (stored_progress(&h, seeded.article.id) - 0.65).abs() < f64::EPSILON,
            "{label}"
        );
    }
}

#[test]
fn navigating_from_the_reader_exits_it_instead_of_leaving_it_open() {
    let (mut h, _) = reader_harness();
    open_via_palette(&mut h, "zebrafish");
    let labels = h.send(cmd(&json!({"type": "navigate", "view": "settings"})));
    // The view is already the target (GPUI's `exit_reader_async` sets it at once).
    assert_eq!(h.state.controller().view(), View::Settings);
    assert!(labels.contains(&JobLabel::CloseReader));
    assert!(labels.contains(&JobLabel::Settings));
}

#[test]
fn window_closing_flushes_the_newest_fraction_with_a_write_in_flight() {
    let (mut h, seeded) = reader_harness();
    open_via_palette(&mut h, "zebrafish");
    scroll(&mut h, 0.4);
    h.advance(SCROLL_DEBOUNCE);
    let out = h
        .state
        .handle(Event::Tick(Tick::ScrollTick { generation: 1 }), h.now);
    h.pending.extend(out.jobs);
    assert_eq!(h.labels(), vec![JobLabel::SaveProgress]);

    scroll(&mut h, 0.9);
    let before = h.effects.len();
    h.send(Command::WindowClosing);
    assert_eq!(h.effects[before..], [Effect::Closed]);
    assert!((stored_progress(&h, seeded.article.id) - 0.9).abs() < f64::EPSILON);

    // The write that was already in flight must not roll the value back.
    step(&mut h);
    assert!((stored_progress(&h, seeded.article.id) - 0.9).abs() < f64::EPSILON);

    // A second close is a no-op.
    let before = h.effects.len();
    h.send(Command::WindowClosing);
    assert_eq!(h.effects.len(), before);
}

#[test]
fn typography_persist_is_single_flight_and_ends_on_the_newest() {
    let (mut h, _) = reader_harness();
    let first = h.send(Command::SetReaderFont {
        size: ReaderFontSize::Large,
    });
    let second = h.send(Command::SetReaderWidth {
        width: ReaderLineWidth::Narrow,
    });
    assert_eq!(first, vec![JobLabel::ReaderPersist]);
    assert!(second.is_empty(), "queued behind the write in flight");
    assert_eq!(h.labels(), vec![JobLabel::ReaderPersist]);

    assert_eq!(step(&mut h), JobLabel::ReaderPersist);
    assert_eq!(h.labels(), vec![JobLabel::ReaderPersist], "one follow-up");
    step(&mut h);
    assert!(h.pending.is_empty());

    let config = Config::load(&h.home).unwrap();
    assert_eq!(config.reader_font_size, ReaderFontSize::Large);
    assert_eq!(config.reader_line_width, ReaderLineWidth::Narrow);
    assert_eq!(
        h.state.settings_ui().notice.as_deref(),
        Some("Reader typography saved.")
    );
}

#[test]
fn typography_keys_take_the_same_path() {
    let (mut h, _) = reader_harness();
    open_via_palette(&mut h, "zebrafish");
    let start = Config::load(&h.home).unwrap();
    assert_eq!(key(&mut h, "+"), vec![JobLabel::ReaderPersist]);
    assert!(key(&mut h, "]").is_empty());
    assert!(key(&mut h, "-").is_empty());
    assert!(key(&mut h, "[").is_empty());
    h.settle();
    let end = Config::load(&h.home).unwrap();
    // + then - returns to the start, ] then [ likewise: the newest state wins.
    assert_eq!(end.reader_font_size, start.reader_font_size);
    assert_eq!(end.reader_line_width, start.reader_line_width);
    assert_eq!(
        h.state.controller().reader_font_size(),
        start.reader_font_size
    );
}

#[test]
fn search_debounces_by_revision() {
    let (mut h, _) = reader_harness();
    h.send(Command::ToggleSearch);
    h.send(cmd(
        &json!({"type": "setText", "field": {"type": "search"}, "text": "ab"}),
    ));
    let first = h.timers.last().unwrap();
    assert_eq!(first.after, SEARCH_DEBOUNCE.unsigned_abs());
    let Tick::SearchDebounce { revision: r } = first.tick else {
        panic!("a search tick");
    };
    h.send(cmd(
        &json!({"type": "setText", "field": {"type": "search"}, "text": "abc"}),
    ));
    let Tick::SearchDebounce { revision: r2 } = h.timers.last().unwrap().tick else {
        panic!("a search tick");
    };
    assert_ne!(r, r2);

    assert!(h
        .state
        .handle(Event::Tick(Tick::SearchDebounce { revision: r }), h.now)
        .jobs
        .is_empty());
    let labels: Vec<_> = h
        .state
        .handle(Event::Tick(Tick::SearchDebounce { revision: r2 }), h.now)
        .jobs
        .iter()
        .map(|job| job.label)
        .collect();
    assert_eq!(labels, vec![JobLabel::Search]);

    let timers = h.timers.len();
    h.send(cmd(
        &json!({"type": "setText", "field": {"type": "search"}, "text": "  "}),
    ));
    assert_eq!(h.timers.len(), timers, "a blank query arms nothing");
}

#[test]
fn search_text_is_ignored_while_the_palette_is_closed() {
    let (mut h, _) = reader_harness();
    let timers = h.timers.len();
    h.send(cmd(
        &json!({"type": "setText", "field": {"type": "search"}, "text": "zebra"}),
    ));
    assert_eq!(h.timers.len(), timers);
}

#[test]
fn paste_into_the_palette_appends_and_debounces() {
    let (mut h, _) = reader_harness();
    h.send(Command::ToggleSearch);
    let timers = h.timers.len();
    h.send(Command::Paste {
        text: "zebra\n".to_owned(),
    });
    assert_eq!(h.state.controller().search_palette().query, "zebra");
    assert_eq!(h.timers.len(), timers + 1);
}

#[test]
fn search_activate_routes_by_medium() {
    let (mut h, seeded) = reader_harness();

    // An article opens in the reader and the palette is dismissed on commit.
    h.send(Command::ToggleSearch);
    type_search(&mut h, "zebrafish");
    assert_eq!(h.send(Command::SearchOpen), vec![JobLabel::SearchOpen]);
    assert!(
        h.state.controller().search_palette_open(),
        "kept until commit"
    );
    h.settle();
    assert!(!h.state.controller().search_palette_open());
    assert_eq!(h.state.controller().view(), View::Reader);
    assert_eq!(h.state.restore().unwrap().item, seeded.article.id);
    let first_token = h.state.restore().unwrap().token;

    // Opening another article from over the reader flushes the first one's
    // progress and gives the new reader a fresh restore token.
    scroll(&mut h, 0.7);
    h.send(Command::ToggleSearch);
    type_search(&mut h, "quokka");
    h.send_and_settle(Command::SearchOpen);
    assert!((stored_progress(&h, seeded.article.id) - 0.7).abs() < f64::EPSILON);
    assert_eq!(h.state.controller().reader_id(), Some(seeded.other.id));
    assert!(h.state.restore().unwrap().token > first_token);

    // A non-article closes the reader (flush) and opens its detail screen.
    scroll(&mut h, 0.3);
    h.send(Command::ToggleSearch);
    type_search(&mut h, "narwhal");
    let labels = h.send(Command::SearchOpen);
    assert!(labels.contains(&JobLabel::OpenDetail), "{labels:?}");
    assert!(h.state.restore().is_none());
    assert!(!h.state.controller().search_palette_open());
    h.settle();
    assert_eq!(h.state.controller().view(), View::Detail);
    assert!((stored_progress(&h, seeded.other.id) - 0.3).abs() < f64::EPSILON);
    let _ = seeded.video;
}

/// Mark an item done straight in the store, as an earlier session would have.
fn mark_done(h: &Harness, id: lestuds_core::ItemId) {
    let store = Store::open(&h.home.join("lestuds.db")).unwrap();
    store
        .complete_item(id, time::OffsetDateTime::now_utc())
        .unwrap();
}

#[test]
fn enter_on_a_done_result_brings_it_back_to_the_inbox() {
    let (mut h, seeded) = reader_harness();
    mark_done(&h, seeded.article.id);
    h.send(Command::ToggleSearch);
    type_search(&mut h, "zebrafish");
    assert_eq!(h.state.controller().search_palette().rows.len(), 1);

    h.send_and_settle(Command::SearchOpen);
    assert!(!h.state.controller().search_palette_open());
    assert_eq!(h.state.controller().view(), View::Inbox);
    assert_eq!(h.state.controller().notice(), Some("Brought back to Inbox"));
    let stored = Store::open(&h.home.join("lestuds.db"))
        .unwrap()
        .get_item(seeded.article.id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.state, lestuds_core::ItemState::Inbox);
}

#[test]
fn done_on_a_done_result_only_says_so() {
    let (mut h, seeded) = reader_harness();
    mark_done(&h, seeded.article.id);
    h.send(Command::ToggleSearch);
    type_search(&mut h, "zebrafish");
    assert!(h.send(Command::SearchDone).is_empty(), "no write job");
    assert_eq!(
        h.state.controller().search_palette().notice.as_deref(),
        Some("This item is already done. Press Enter to bring it back.")
    );
}

#[test]
fn search_done_removes_the_row() {
    let (mut h, seeded) = reader_harness();
    h.send(Command::ToggleSearch);
    type_search(&mut h, "zebrafish");
    assert_eq!(h.state.controller().search_palette().rows.len(), 1);
    assert_eq!(h.send(Command::SearchDone), vec![JobLabel::Complete]);
    h.settle();
    assert!(h.state.controller().search_palette().rows.is_empty());
    let stored = Store::open(&h.home.join("lestuds.db"))
        .unwrap()
        .get_item(seeded.article.id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.state, lestuds_core::ItemState::Done);
}

#[test]
fn search_done_over_the_open_reader_flushes_its_progress() {
    let (mut h, seeded) = reader_harness();
    open_via_palette(&mut h, "zebrafish");
    scroll(&mut h, 0.55);
    h.send(Command::ToggleSearch);
    type_search(&mut h, "zebrafish");
    h.send_and_settle(Command::SearchDone);
    assert!(h.state.controller().reader_id().is_none());
    assert!(h.state.restore().is_none());
    assert!(!h
        .state
        .controller()
        .search_palette()
        .rows
        .iter()
        .any(|r| r.item_id == seeded.article.id));
}

#[test]
fn command_t_in_the_palette_triages() {
    let (mut h, seeded) = reader_harness();
    h.send(cmd(&json!({"type": "navigate", "view": "inbox"})));
    h.send(Command::ToggleSearch);
    type_search(&mut h, "axolotl");
    assert_eq!(
        h.state.controller().search_palette().selected,
        Some(seeded.inbox.id)
    );
    h.send(Command::Key(KeyInput {
        key: "t".to_owned(),
        modifiers: Modifiers {
            command: true,
            ..Modifiers::default()
        },
        repeat: false,
    }));
    assert!(h.state.controller().lane_picker_open());
}

#[test]
fn palette_close_restores_the_screen_underneath() {
    let (mut h, _) = reader_harness();
    open_via_palette(&mut h, "zebrafish");
    h.send(Command::ToggleSearch);
    h.send(Command::SearchClose);
    assert!(!h.state.controller().search_palette_open());
    assert_eq!(h.state.controller().view(), View::Reader);
}

fn command_key(h: &mut Harness, key: &str) -> Vec<JobLabel> {
    h.send(Command::Key(KeyInput {
        key: key.to_owned(),
        modifiers: Modifiers {
            command: true,
            ..Modifiers::default()
        },
        repeat: false,
    }))
}

#[test]
fn completing_from_the_reader_keeps_the_final_fraction() {
    let (mut h, seeded) = reader_harness();
    open_via_palette(&mut h, "zebrafish");
    scroll(&mut h, 0.42);
    // No debounce tick has fired: the fraction is only in the controller.
    assert_eq!(key(&mut h, "x"), vec![JobLabel::Complete]);
    h.settle();
    assert!((stored_progress(&h, seeded.article.id) - 0.42).abs() < f64::EPSILON);
}

#[test]
fn snoozing_from_the_reader_keeps_the_final_fraction() {
    let (mut h, seeded) = reader_harness();
    open_via_palette(&mut h, "zebrafish");
    scroll(&mut h, 0.77);
    assert_eq!(key(&mut h, "s"), vec![JobLabel::Snooze]);
    h.settle();
    assert!((stored_progress(&h, seeded.article.id) - 0.77).abs() < f64::EPSILON);
}

#[test]
fn non_finite_scroll_fractions_are_inert() {
    let (mut h, seeded) = reader_harness();
    open_via_palette(&mut h, "zebrafish");
    scroll(&mut h, 0.3);
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let timers = h.timers.len();
        assert!(scroll(&mut h, bad).is_empty());
        assert_eq!(h.timers.len(), timers);
        assert_eq!(h.state.controller().reader_progress(), Some(0.3));
    }
    key(&mut h, "escape");
    h.settle();
    assert!((stored_progress(&h, seeded.article.id) - 0.3).abs() < f64::EPSILON);
}

#[test]
fn a_stale_palette_result_is_dropped() {
    let (mut h, _) = reader_harness();
    h.send(Command::ToggleSearch);
    h.send(cmd(
        &json!({"type": "setText", "field": {"type": "search"}, "text": "zebrafish"}),
    ));
    let tick = h.timers.last().unwrap().tick;
    let output = h.state.handle(Event::Tick(tick), h.now);
    let stale = output.jobs.into_iter().next().expect("a search job");
    // The query moves on before the first result arrives.
    h.send(cmd(
        &json!({"type": "setText", "field": {"type": "search"}, "text": "quokka"}),
    ));
    let done = h.state.handle(Event::Done(stale.run()), h.now);
    assert!(done.jobs.is_empty());
    assert!(h.state.controller().search_palette().rows.is_empty());
}

#[test]
fn enter_in_the_palette_opens_the_result_through_the_key_path() {
    let (mut h, seeded) = reader_harness();
    h.send(Command::ToggleSearch);
    type_search(&mut h, "zebrafish");
    assert_eq!(key(&mut h, "enter"), vec![JobLabel::SearchOpen]);
    h.settle();
    assert_eq!(h.state.controller().reader_id(), Some(seeded.article.id));
}

#[test]
fn command_x_in_the_palette_completes_the_result_through_the_key_path() {
    let (mut h, seeded) = reader_harness();
    h.send(Command::ToggleSearch);
    type_search(&mut h, "zebrafish");
    assert_eq!(command_key(&mut h, "x"), vec![JobLabel::Complete]);
    h.settle();
    let stored = Store::open(&h.home.join("lestuds.db"))
        .unwrap()
        .get_item(seeded.article.id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.state, lestuds_core::ItemState::Done);
}

#[test]
fn submit_search_reaches_the_palette_flow() {
    let (mut h, seeded) = reader_harness();
    h.send(Command::ToggleSearch);
    type_search(&mut h, "zebrafish");
    h.send(cmd(&json!({"type": "submit", "field": {"type": "search"}})));
    h.settle();
    assert_eq!(h.state.controller().reader_id(), Some(seeded.article.id));
}

#[test]
fn paste_in_the_palette_routes_to_the_search_query() {
    let (mut h, _) = reader_harness();
    h.send(Command::ToggleSearch);
    h.send(Command::Paste {
        text: "zebra".to_owned(),
    });
    assert_eq!(h.state.controller().search_palette().query, "zebra");
}

#[test]
fn a_search_keystroke_echo_is_not_a_change_but_derived_state_is() {
    let (mut h, _) = reader_harness();
    h.send(Command::ToggleSearch);
    let first = h.state.handle(
        Event::Command(cmd(
            &json!({"type": "setText", "field": {"type": "search"}, "text": "a"}),
        )),
        h.now,
    );
    assert!(first.changed, "the searching flag turned on");
    let second = h.state.handle(
        Event::Command(cmd(
            &json!({"type": "setText", "field": {"type": "search"}, "text": "ab"}),
        )),
        h.now,
    );
    assert!(!second.changed, "a pure echo must not push");
    assert_eq!(second.timers.len(), 1, "the debounce is still armed");
    // Clearing the field turns the searching flag off again: a derived change.
    let cleared = h.state.handle(
        Event::Command(cmd(
            &json!({"type": "setText", "field": {"type": "search"}, "text": ""}),
        )),
        h.now,
    );
    assert!(cleared.changed);
}

// The article body crosses the FFI once per opened document.

fn encode_frame(h: &mut Harness, delivery: &mut Delivery, effects: Vec<Effect>) -> Option<Value> {
    let view = h.state.view_state();
    delivery
        .frame(view, effects, serde_json::to_string)
        .map(|json| serde_json::from_str(&json).unwrap())
}

fn reader_of(frame: &Value) -> &Value {
    &frame["state"]["reader"]
}

#[test]
fn the_first_reader_push_carries_the_blocks_and_later_scrolls_do_not() {
    let (mut h, _) = reader_harness();
    let mut delivery = Delivery::new();
    open_via_palette(&mut h, "zebrafish");
    let first = encode_frame(&mut h, &mut delivery, Vec::new()).expect("a frame");
    let key = reader_of(&first)["documentKey"].clone();
    assert!(reader_of(&first)["blocks"]
        .as_array()
        .is_some_and(|b| !b.is_empty()));
    assert_eq!(
        first["coalesce"], false,
        "the body-carrying frame must survive"
    );

    for fraction in [0.1, 0.3, 0.5] {
        h.send(Command::ReaderScrolled { fraction });
        let frame = encode_frame(&mut h, &mut delivery, Vec::new()).expect("a frame");
        assert!(reader_of(&frame)["blocks"].is_null(), "{frame}");
        assert_eq!(reader_of(&frame)["documentKey"], key);
        assert_eq!(frame["coalesce"], true);
    }
    // An identical frame is still dropped.
    assert!(encode_frame(&mut h, &mut delivery, Vec::new()).is_none());
}

#[test]
fn a_frame_with_effects_is_never_coalescable() {
    let (mut h, _) = reader_harness();
    let mut delivery = Delivery::new();
    open_via_palette(&mut h, "zebrafish");
    encode_frame(&mut h, &mut delivery, Vec::new());
    let frame = encode_frame(&mut h, &mut delivery, vec![Effect::Closed]).expect("a frame");
    assert_eq!(frame["coalesce"], false);
    // The flag leads the envelope so a front end can read it without decoding.
    let json = serde_json::to_string(&frame).unwrap();
    assert!(json.contains("\"coalesce\":false"));
}

#[test]
fn the_envelope_starts_with_the_coalesce_flag() {
    let (mut h, _) = reader_harness();
    let mut delivery = Delivery::new();
    // The first frame carries the bench rows, so it must not be coalesced away.
    let first = delivery
        .frame(h.state.view_state(), Vec::new(), serde_json::to_string)
        .unwrap();
    assert!(first.starts_with(r#"{"kind":"state","coalesce":false,"state":"#));
    h.send(Command::ToggleSearch);
    let json = delivery
        .frame(h.state.view_state(), Vec::new(), serde_json::to_string)
        .unwrap();
    assert!(
        json.starts_with(r#"{"kind":"state","coalesce":true,"state":"#),
        "{json}"
    );
}

#[test]
fn reopening_the_reader_sends_the_blocks_again() {
    let (mut h, _) = reader_harness();
    let mut delivery = Delivery::new();
    open_via_palette(&mut h, "zebrafish");
    let first = encode_frame(&mut h, &mut delivery, Vec::new()).unwrap();
    key(&mut h, "escape");
    h.settle();
    let closed = encode_frame(&mut h, &mut delivery, Vec::new()).expect("a frame");
    assert!(reader_of(&closed).is_null());
    open_via_palette(&mut h, "zebrafish");
    let reopened = encode_frame(&mut h, &mut delivery, Vec::new()).expect("a frame");
    assert!(reader_of(&reopened)["blocks"]
        .as_array()
        .is_some_and(|b| !b.is_empty()));
    assert_ne!(
        reader_of(&reopened)["documentKey"],
        reader_of(&first)["documentKey"],
        "a fresh open is a new revision"
    );
}

#[test]
fn opening_a_different_item_changes_the_key_and_resends() {
    let (mut h, _) = reader_harness();
    let mut delivery = Delivery::new();
    open_via_palette(&mut h, "zebrafish");
    let first = encode_frame(&mut h, &mut delivery, Vec::new()).unwrap();
    key(&mut h, "escape");
    h.settle();
    open_via_palette(&mut h, "quokka");
    let other = encode_frame(&mut h, &mut delivery, Vec::new()).unwrap();
    assert_ne!(
        reader_of(&other)["documentKey"],
        reader_of(&first)["documentKey"]
    );
    assert!(!reader_of(&other)["blocks"].is_null());
}

#[test]
fn a_frame_that_failed_to_encode_does_not_count_as_delivered_blocks() {
    let (mut h, _) = reader_harness();
    let mut delivery = Delivery::new();
    open_via_palette(&mut h, "zebrafish");
    let view = h.state.view_state();
    let failed = delivery.frame(view, Vec::new(), |_| {
        Err(serde::ser::Error::custom("cannot encode"))
    });
    assert!(failed.is_none());
    let retry = encode_frame(&mut h, &mut delivery, Vec::new()).expect("a frame");
    assert!(
        !reader_of(&retry)["blocks"].is_null(),
        "blocks were never delivered"
    );
}

#[test]
fn o_opens_the_article_being_read_in_the_browser_and_leaves_it_open() {
    let (mut h, seed) = reader_harness();
    open_via_palette(&mut h, &seed.article.title);
    let url = seed.article.url.clone().expect("the article has a link");
    assert_eq!(
        h.state.view_state().reader.unwrap().original_url,
        Some(url.clone())
    );

    h.effects.clear();
    key(&mut h, "o");
    assert!(
        matches!(h.effects.as_slice(), [Effect::OpenUrl { url: opened }] if *opened == url),
        "{:?}",
        h.effects
    );
    assert_eq!(h.state.controller().view(), View::Reader);

    // A held key must not open a tab per repeat.
    h.effects.clear();
    h.send(Command::Key(KeyInput {
        key: "o".to_owned(),
        modifiers: Modifiers::default(),
        repeat: true,
    }));
    assert!(h.effects.is_empty());
}
