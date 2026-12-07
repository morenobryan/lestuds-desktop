//! The item flows through the app core: capture, extract, open, detail entry,
//! complete, snooze, move, focus, triage and batch triage.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::assert_is_empty
)]

mod support;

use lestuds_core::{Item, ItemId, Medium, NewItem, Section, SectionId, SectionKind};
use lestuds_desktop::app::{Command, Event, JobLabel, Restore};
use lestuds_desktop::calendar::CalendarAccess;
use lestuds_desktop::View;
use lestuds_store::config::Config;
use lestuds_store::Store;
use serde_json::{json, Value};
use support::{fixed_now, harness, harness_with, Harness};

fn cmd(value: &Value) -> Command {
    serde_json::from_value(value.clone()).expect("command parses")
}

fn key(key: &str) -> Command {
    cmd(&json!({"type": "key", "key": key}))
}

fn lane(name: &str, position: i32) -> Section {
    Section {
        id: SectionId::new(),
        name: name.to_owned(),
        kind: SectionKind::Evergreen,
        position,
        is_focus: false,
        colour: None,
    }
}

fn item(title: &str, medium: Medium, lane: Option<&Section>, priority: f64) -> Item {
    let mut item = Item::new(
        ItemId::new(),
        NewItem {
            url: (medium == Medium::Article).then(|| format!("https://example.test/{title}")),
            title: title.to_owned(),
            medium,
            section_id: lane.map(|lane| lane.id),
            est_minutes: lane.map(|_| 5),
        },
        fixed_now(),
    )
    .unwrap();
    item.priority = priority;
    item
}

fn seeded(sections: Vec<Section>, items: Vec<Item>) -> Harness {
    let mut harness = harness_with(move |home| {
        let mut store = Store::open(&home.join("lestuds.db")).unwrap();
        store.migrate().unwrap();
        for section in &sections {
            store.insert_section(section).unwrap();
        }
        for item in &items {
            store.insert_item(item).unwrap();
        }
    });
    harness.settle();
    harness.send_and_settle(cmd(&json!({"type": "refresh"})));
    harness
}

fn id_json(kind: &str, id: ItemId) -> Value {
    json!({"type": kind, "id": id.to_string()})
}

/// Run queued jobs, returning the labels in the order they ran.
fn settle_labels(harness: &mut Harness) -> Vec<JobLabel> {
    let mut ran = Vec::new();
    while let Some(job) = harness.pending.pop_front() {
        ran.push(job.label);
        let done = job.run();
        let output = harness.state.handle(Event::Done(done), harness.now);
        harness.pending.extend(output.jobs);
    }
    ran
}

fn bench_ids(harness: &Harness) -> Vec<ItemId> {
    harness
        .state
        .controller()
        .bench()
        .bench
        .entries
        .iter()
        .map(|entry| entry.item_id)
        .collect()
}

#[test]
fn capture_then_extract_follows_the_commit() {
    let (url, server, handle) = support::start_article_server();
    let mut harness = harness();
    harness.settle();

    harness.send(cmd(&json!({"type": "beginEdit", "field": {"type": "url"}})));
    harness.send(cmd(
        &json!({"type": "setText", "field": {"type": "url"}, "text": format!("{url}/a")}),
    ));
    let labels = harness.send(cmd(&json!({"type": "submit", "field": {"type": "url"}})));
    assert_eq!(labels, vec![JobLabel::Capture]);

    let capture = harness.pending.pop_front().expect("capture job");
    let output = harness
        .state
        .handle(Event::Done(capture.run()), harness.now);
    let queued: Vec<_> = output.jobs.iter().map(|job| job.label).collect();
    assert_eq!(
        queued,
        vec![JobLabel::Extract],
        "the commit queues extraction"
    );
    assert_eq!(harness.state.controller().inbox().len(), 1);
    assert_eq!(
        harness
            .state
            .view_state()
            .capture
            .expect("capture")
            .url
            .text,
        "",
        "the field clears after the capture commits"
    );

    for job in output.jobs {
        let output = harness.state.handle(Event::Done(job.run()), harness.now);
        assert!(output.jobs.is_empty());
    }
    support::stop_server(&server, handle);
}

#[test]
fn add_button_captures_without_editing() {
    let (url, server, handle) = support::start_article_server();
    let mut harness = harness();
    harness.settle();
    harness.send(cmd(
        &json!({"type": "setText", "field": {"type": "url"}, "text": format!("{url}/b")}),
    ));
    assert!(!harness.state.controller().url_editing());
    let labels = harness.send(cmd(&json!({"type": "capture"})));
    assert_eq!(labels, vec![JobLabel::Capture]);
    harness.settle();
    assert_eq!(harness.state.controller().inbox().len(), 1);
    support::stop_server(&server, handle);
}

#[test]
fn capture_saves_the_chosen_medium_then_resets_to_article() {
    let (url, server, handle) = support::start_article_server();
    let mut harness = harness();
    harness.settle();
    let strip = harness.state.view_state().capture.expect("capture");
    assert_eq!(
        strip.medium,
        Medium::Article,
        "captures default to articles"
    );
    assert_eq!(
        strip
            .mediums
            .iter()
            .map(|option| option.medium)
            .collect::<Vec<_>>(),
        vec![
            Medium::Article,
            Medium::Paper,
            Medium::Video,
            Medium::Book,
            Medium::Project
        ]
    );

    harness.send(cmd(&json!({"type": "setCaptureMedium", "medium": "book"})));
    assert_eq!(
        harness.state.view_state().capture.expect("capture").medium,
        Medium::Book
    );
    harness.send(cmd(
        &json!({"type": "setText", "field": {"type": "url"}, "text": format!("{url}/book")}),
    ));
    let labels = harness.send(cmd(&json!({"type": "capture"})));
    assert_eq!(labels, vec![JobLabel::Capture]);
    harness.settle();

    let mediums: Vec<_> = harness
        .state
        .controller()
        .inbox()
        .iter()
        .map(|item| item.medium)
        .collect();
    assert_eq!(mediums, vec![Medium::Book]);
    assert_eq!(
        harness.state.view_state().capture.expect("capture").medium,
        Medium::Article,
        "the next capture is an article again"
    );
    support::stop_server(&server, handle);
}

#[test]
fn blank_submit_cancels_the_url_edit() {
    let mut harness = harness();
    harness.settle();
    harness.send(cmd(&json!({"type": "beginEdit", "field": {"type": "url"}})));
    harness.send(cmd(
        &json!({"type": "setText", "field": {"type": "url"}, "text": "   "}),
    ));
    let labels = harness.send(cmd(&json!({"type": "submit", "field": {"type": "url"}})));
    assert!(labels.is_empty(), "{labels:?}");
    assert!(!harness.state.controller().url_editing());
    assert_eq!(harness.state.controller().url_input(), "");

    harness.send(cmd(
        &json!({"type": "setText", "field": {"type": "url"}, "text": "  "}),
    ));
    let labels = harness.send(cmd(&json!({"type": "capture"})));
    assert!(labels.is_empty(), "a blank Add captures nothing");
}

#[test]
fn double_click_done_writes_once() {
    let study = lane("Study", 0);
    let first = item("first", Medium::Project, Some(&study), 1.0);
    let mut harness = seeded(vec![study], vec![first.clone()]);

    let one = harness.send(cmd(&id_json("completeItem", first.id)));
    let two = harness.send(cmd(&id_json("completeItem", first.id)));
    assert_eq!(one, vec![JobLabel::Complete]);
    assert!(two.is_empty(), "the second click is gated: {two:?}");
    assert_eq!(settle_labels(&mut harness), vec![JobLabel::Complete]);
    assert!(bench_ids(&harness).is_empty());
}

#[test]
fn pointer_on_a_vanished_id_is_inert() {
    let study = lane("Study", 0);
    let first = item("first", Medium::Project, Some(&study), 1.0);
    let mut harness = seeded(vec![study], vec![first.clone()]);
    for kind in ["openItem", "completeItem", "snoozeItem"] {
        let labels = harness.send(cmd(&id_json(kind, ItemId::new())));
        assert!(labels.is_empty(), "{kind}: {labels:?}");
    }
    let labels = harness.send(cmd(&json!({
        "type": "moveItem", "id": ItemId::new().to_string(), "direction": "up"
    })));
    assert!(labels.is_empty());
    assert!(harness.state.controller().error().is_none());
    assert!(harness.state.controller().notice().is_none());
    assert_eq!(
        harness.state.controller().selected_bench_id(),
        Some(first.id),
        "a vanished id must not move the selection"
    );
}

#[test]
fn open_article_sets_a_restore_token_and_non_article_opens_detail() {
    let study = lane("Study", 0);
    let mut article = item("article", Medium::Article, Some(&study), 2.0);
    article.progress = 0.25;
    let project = item("project", Medium::Project, Some(&study), 1.0);
    let mut harness = seeded(vec![study], vec![article.clone(), project]);

    let labels = harness.send(cmd(&id_json("openItem", article.id)));
    assert_eq!(labels, vec![JobLabel::Open]);
    harness.settle();
    assert_eq!(harness.state.controller().view(), View::Reader);
    assert_eq!(
        harness.state.restore(),
        Some(Restore {
            item: article.id,
            fraction: 0.25,
            token: 1
        })
    );
}

#[test]
fn a_non_article_opens_the_detail_screen_and_clears_the_restore() {
    let study = lane("Study", 0);
    let project = item("project", Medium::Project, Some(&study), 1.0);
    let mut harness = seeded(vec![study], vec![project.clone()]);
    let labels = harness.send(cmd(&id_json("openItem", project.id)));
    assert_eq!(labels, vec![JobLabel::OpenDetail]);
    harness.settle();
    assert_eq!(harness.state.controller().view(), View::Detail);
    assert_eq!(harness.state.restore(), None);

    // Detail entry: begin, type, then Enter saves through the key action.
    harness.send(cmd(
        &json!({"type": "beginEdit", "field": {"type": "detail", "field": "notes"}}),
    ));
    harness.send(cmd(&json!({
        "type": "setText", "field": {"type": "detail", "field": "notes"}, "text": "hello\u{7}"
    })));
    assert_eq!(
        harness.state.controller().detail().unwrap().notes_input,
        "hello",
        "control characters are dropped"
    );
    let labels = harness.send(cmd(&json!({
        "type": "submit", "field": {"type": "detail", "field": "notes"}
    })));
    assert_eq!(labels, vec![JobLabel::DetailWrite]);
    harness.settle();
    assert_eq!(
        harness
            .state
            .controller()
            .detail()
            .unwrap()
            .item
            .notes
            .as_deref(),
        Some("hello")
    );
}

#[test]
fn detail_field_edits_ignore_a_field_that_is_not_active() {
    let study = lane("Study", 0);
    let project = item("project", Medium::Project, Some(&study), 1.0);
    let mut harness = seeded(vec![study], vec![project.clone()]);
    harness.send_and_settle(cmd(&id_json("openItem", project.id)));
    // Notes is not active, so a stray submit must not fall through to a bench key.
    let labels = harness.send(cmd(&json!({
        "type": "submit", "field": {"type": "detail", "field": "notes"}
    })));
    assert!(labels.is_empty(), "{labels:?}");
    harness.send(cmd(&json!({
        "type": "setText", "field": {"type": "detail", "field": "notes"}, "text": "x"
    })));
    assert_eq!(harness.state.controller().detail().unwrap().notes_input, "");
}

#[test]
fn move_item_and_toggle_focus_queue_like_gpui() {
    let study = lane("Study", 0);
    let first = item("first", Medium::Project, Some(&study), 1.0);
    let second = item("second", Medium::Project, Some(&study), 2.0);
    let mut harness = seeded(vec![study], vec![first.clone(), second.clone()]);
    assert_eq!(bench_ids(&harness), vec![first.id, second.id]);

    let labels = harness.send(cmd(&json!({
        "type": "moveItem", "id": second.id.to_string(), "direction": "up"
    })));
    assert_eq!(labels, vec![JobLabel::Move]);
    harness.settle();
    assert_eq!(
        bench_ids(&harness),
        vec![second.id, first.id],
        "notice: {:?}",
        harness.state.controller().notice()
    );
    assert_eq!(
        harness.state.controller().selected_bench_id(),
        Some(second.id),
        "the moved row stays selected"
    );

    // Two quick presses: the second queues behind the first and re-spawns from the
    // committed snapshot, so the lane ends unfocused again.
    let one = harness.send(cmd(&json!({"type": "toggleFocus"})));
    let two = harness.send(cmd(&json!({"type": "toggleFocus"})));
    assert_eq!(one, vec![JobLabel::SetFocus]);
    assert!(two.is_empty(), "{two:?}");
    assert_eq!(
        settle_labels(&mut harness),
        vec![JobLabel::SetFocus, JobLabel::SetFocus]
    );
    assert_eq!(harness.state.controller().focus_label(), "No focus");
}

#[test]
fn triage_item_uses_the_section_name_and_remembers_the_default() {
    let study = lane("Study", 0);
    let read = lane("Read", 1);
    let first = item("first", Medium::Article, None, 1.0);
    let mut harness = seeded(vec![study, read.clone()], vec![first.clone()]);
    harness.send(cmd(&json!({"type": "navigate", "view": "inbox"})));
    assert_eq!(harness.state.controller().inbox().len(), 1);

    let labels = harness.send(cmd(&json!({
        "type": "triageItem", "id": first.id.to_string(), "section": "Read"
    })));
    assert_eq!(labels, vec![JobLabel::Triage]);
    let again = harness.send(cmd(&json!({
        "type": "triageItem", "id": first.id.to_string(), "section": "Read"
    })));
    assert!(again.is_empty(), "the item action is gated while in flight");
    harness.settle();
    assert!(harness.state.controller().inbox().is_empty());
    let config = Config::load(&harness.home).unwrap();
    assert_eq!(config.default_section_id, Some(read.id));

    let gone = harness.send(cmd(&json!({
        "type": "triageItem", "id": ItemId::new().to_string(), "section": "Read"
    })));
    assert!(gone.is_empty(), "a vanished inbox id is inert");
}

fn inbox_harness() -> (Harness, Section, Vec<Item>) {
    let study = lane("Study", 0);
    let read = lane("Read", 1);
    let items: Vec<Item> = ["a", "b", "c"]
        .iter()
        .map(|title| item(title, Medium::Article, None, 1.0))
        .collect();
    let mut harness = seeded(vec![study, read.clone()], items.clone());
    harness.send(cmd(&json!({"type": "navigate", "view": "inbox"})));
    (harness, read, items)
}

#[test]
fn triage_batch_from_pointer_respects_the_submit_guard() {
    let (mut harness, read, _) = inbox_harness();
    let ids: Vec<ItemId> = harness
        .state
        .controller()
        .inbox()
        .iter()
        .map(|item| item.id)
        .collect();

    // With nothing selected the batch is refused and queues nothing.
    let labels = harness.send(cmd(&json!({"type": "triageBatch", "section": "Read"})));
    assert!(labels.is_empty(), "{labels:?}");
    assert_eq!(
        harness.state.controller().notice(),
        Some("Select inbox items with Space first.")
    );
    // A lane that does not exist is inert.
    harness.send(cmd(&id_json("toggleBatch", ids[2])));
    let labels = harness.send(cmd(&json!({"type": "triageBatch", "section": "Nowhere"})));
    assert!(labels.is_empty(), "{labels:?}");
    harness.send(cmd(&id_json("toggleBatch", ids[2])));

    harness.send(cmd(&id_json("toggleBatch", ids[0])));
    harness.send(cmd(&id_json("toggleBatch", ids[1])));
    let labels = harness.send(cmd(&json!({"type": "triageBatch", "section": "Read"})));
    assert_eq!(labels, vec![JobLabel::TriageMany]);
    harness.settle();
    assert_eq!(harness.state.controller().inbox().len(), 1);
    assert_eq!(harness.state.controller().inbox_batch_count(), 0);
    assert_eq!(
        Config::load(&harness.home).unwrap().default_section_id,
        Some(read.id)
    );
}

#[test]
fn a_stale_batch_commit_queues_a_refresh() {
    let (mut harness, _, _) = inbox_harness();
    let ids: Vec<ItemId> = harness
        .state
        .controller()
        .inbox()
        .iter()
        .map(|item| item.id)
        .collect();
    harness.send(cmd(&id_json("toggleBatch", ids[0])));
    harness.send(cmd(&json!({"type": "triageBatch", "section": "Read"})));
    let batch = harness.pending.pop_front().expect("batch job");
    // A newer action begins before the batch lands, retiring its snapshot.
    harness.send(cmd(
        &json!({"type": "triageItem", "id": ids[1].to_string(), "section": "Study"}),
    ));
    let newer = harness.pending.pop_front().expect("newer job");
    let output = harness.state.handle(Event::Done(batch.run()), harness.now);
    let queued: Vec<_> = output.jobs.iter().map(|job| job.label).collect();
    assert_eq!(queued, vec![JobLabel::Refresh], "{queued:?}");
    drop(newer);
}

#[test]
fn set_minutes_place_lane_and_cycle_refresh_the_bench() {
    let study = lane("Study", 0);
    let read = lane("Read", 1);
    let first = item("first", Medium::Project, Some(&study), 1.0);
    let mut harness = seeded(vec![study.clone(), read], vec![first]);

    let labels = harness.send(cmd(&json!({"type": "setMinutes", "minutes": 15})));
    assert_eq!(labels, vec![JobLabel::Refresh]);
    assert_eq!(harness.state.controller().moment().minutes, Some(15));
    let labels = harness.send(cmd(&json!({"type": "setMinutes", "minutes": null})));
    assert_eq!(labels, vec![JobLabel::Refresh]);
    assert_eq!(harness.state.controller().moment().minutes, None);

    let labels = harness.send(cmd(&json!({"type": "setPlace", "place": "bed"})));
    assert_eq!(labels, vec![JobLabel::Refresh]);
    assert_eq!(
        harness.state.controller().moment().place,
        lestuds_core::Place::Bed
    );

    let labels = harness.send(cmd(
        &json!({"type": "setLane", "section": study.id.to_string()}),
    ));
    assert_eq!(labels, vec![JobLabel::Refresh]);
    assert_eq!(harness.state.controller().moment().section, Some(study.id));
    let labels = harness.send(cmd(&json!({"type": "cycleLane"})));
    assert_eq!(labels, vec![JobLabel::Refresh]);
    assert_ne!(harness.state.controller().moment().section, Some(study.id));
    harness.settle();
}

#[test]
fn refresh_also_triggers_a_calendar_prefill() {
    let mut harness = harness_with(|home| {
        let mut config = Config::load(home).expect("config");
        config.port = 0;
        config.calendar_awareness = true;
        config.save(home).expect("save config");
    });
    harness.calendar.set_access(CalendarAccess::Granted);
    harness.settle();
    let labels = harness.send(cmd(&json!({"type": "refresh"})));
    assert_eq!(labels, vec![JobLabel::Refresh, JobLabel::CalendarPrefill]);
    harness.settle();
    let caption = harness
        .state
        .view_state()
        .bench
        .expect("bench")
        .moment_caption;
    assert!(
        caption.is_some_and(|text| text.ends_with("from calendar")),
        "a calendar moment says where it came from"
    );
}

#[test]
fn keys_and_pointer_share_the_item_flows() {
    let study = lane("Study", 0);
    let first = item("first", Medium::Project, Some(&study), 1.0);
    let mut harness = seeded(vec![study], vec![first]);
    let labels = harness.send(key("s"));
    assert_eq!(labels, vec![JobLabel::Snooze]);
    harness.settle();
    assert!(
        bench_ids(&harness).is_empty(),
        "snoozed rows leave the bench"
    );
}

#[test]
fn the_settings_lane_star_toggles_focus_through_the_focus_path() {
    let study = lane("Study", 0);
    let read = lane("Read", 1);
    let mut harness = seeded(vec![study.clone(), read.clone()], vec![]);
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "settings"})));
    let star = |section: &Section| {
        cmd(&json!({"type": "toggleSectionFocus", "section": section.id.to_string()}))
    };

    assert_eq!(harness.send(star(&study)), vec![JobLabel::SetFocus]);
    harness.settle();
    let focused: Vec<_> = harness
        .state
        .controller()
        .sections()
        .iter()
        .filter(|section| section.is_focus)
        .map(|section| section.id)
        .collect();
    assert_eq!(focused, vec![study.id]);

    // Moving the star to another lane replaces the focus; pressing it again clears.
    harness.send_and_settle(star(&read));
    assert!(harness
        .state
        .controller()
        .sections()
        .iter()
        .any(|section| section.id == read.id && section.is_focus));
    harness.send_and_settle(star(&read));
    assert!(harness
        .state
        .controller()
        .sections()
        .iter()
        .all(|section| !section.is_focus));
}

#[test]
fn detail_pointer_commands_run_the_detail_flows() {
    let study = lane("Study", 0);
    let mut video = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.test/video".to_owned()),
            title: "video".to_owned(),
            medium: Medium::Video,
            section_id: Some(study.id),
            est_minutes: Some(5),
        },
        fixed_now(),
    )
    .unwrap();
    video.priority = 1.0;
    let book = item("book", Medium::Project, Some(&study), 2.0);
    let opened = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let fail = std::sync::Arc::new(std::sync::Mutex::new(None::<String>));
    let (log, failure) = (std::sync::Arc::clone(&opened), std::sync::Arc::clone(&fail));
    let mut harness = {
        let (sections, items) = (vec![study], vec![video.clone(), book.clone()]);
        support::harness_with_deps(
            move |home| {
                let mut store = Store::open(&home.join("lestuds.db")).unwrap();
                store.migrate().unwrap();
                for section in &sections {
                    store.insert_section(section).unwrap();
                }
                for item in &items {
                    store.insert_item(item).unwrap();
                }
            },
            move |deps| {
                deps.opener = std::sync::Arc::new(move |url: &str| {
                    log.lock().unwrap().push(url.to_owned());
                    failure.lock().unwrap().clone().map_or(Ok(()), Err)
                });
            },
        )
    };
    harness.settle();
    harness.send_and_settle(cmd(&json!({"type": "refresh"})));

    // A project has no "mark consumed"; an inert detail save needs an active field.
    harness.send_and_settle(cmd(&id_json("openItem", book.id)));
    assert_eq!(harness.state.controller().view(), View::Detail);
    assert!(harness
        .send(cmd(&json!({"type": "detailMarkConsumed"})))
        .is_empty());
    assert!(harness.send(cmd(&json!({"type": "detailSave"}))).is_empty());
    harness.send(cmd(&json!({"type": "detailBack"})));
    assert_eq!(harness.state.controller().view(), View::Bench);

    // A video: save the position hint once, mark consumed, open externally.
    harness.send_and_settle(cmd(&id_json("openItem", video.id)));
    let hint = json!({"type": "detail", "field": "positionHint"});
    harness.send(cmd(&json!({"type": "beginEdit", "field": hint})));
    harness.send(cmd(
        &json!({"type": "setText", "field": hint, "text": "12:30"}),
    ));
    assert_eq!(
        harness.send(cmd(&json!({"type": "detailSave"}))),
        vec![JobLabel::DetailWrite]
    );
    assert!(
        harness.send(cmd(&json!({"type": "detailSave"}))).is_empty(),
        "one write per item at a time"
    );
    harness.settle();
    assert_eq!(
        harness
            .state
            .controller()
            .detail()
            .unwrap()
            .item
            .position_hint
            .as_deref(),
        Some("12:30")
    );

    assert_eq!(
        harness.send(cmd(&json!({"type": "detailOpenExternal"}))),
        vec![JobLabel::OpenExternal]
    );
    harness.settle();
    assert_eq!(*opened.lock().unwrap(), ["https://example.test/video"]);
    assert!(harness.state.controller().error().is_none());
    *fail.lock().unwrap() = Some("no browser".to_owned());
    harness.send_and_settle(cmd(&json!({"type": "detailOpenExternal"})));
    assert_eq!(
        harness.state.controller().error(),
        Some("Could not open externally: no browser")
    );

    assert_eq!(
        harness.send(cmd(&json!({"type": "detailMarkConsumed"}))),
        vec![JobLabel::DetailMarkConsumed]
    );
    harness.settle();
}

/// Two items that fit 15 minutes and three that are too long, in one lane.
fn later_harness() -> (Harness, Vec<Item>) {
    let study = lane("Study", 0);
    let mut items = vec![
        item("fits-a", Medium::Project, Some(&study), 1.0),
        item("fits-b", Medium::Project, Some(&study), 2.0),
        item("long-a", Medium::Project, Some(&study), 3.0),
        item("long-b", Medium::Project, Some(&study), 4.0),
        item("long-c", Medium::Project, Some(&study), 5.0),
    ];
    for long in &mut items[2..] {
        long.est_minutes = Some(45);
    }
    let mut harness = seeded(vec![study], items.clone());
    harness.send_and_settle(cmd(&json!({"type": "setMinutes", "minutes": 15})));
    (harness, items)
}

fn board_ids(harness: &Harness) -> Vec<ItemId> {
    harness
        .state
        .controller()
        .bench()
        .bench
        .board()
        .map(|entry| entry.item_id)
        .collect()
}

const fn selected(harness: &Harness) -> Option<ItemId> {
    harness.state.controller().selected_bench_id()
}

#[test]
fn a_later_row_refuses_to_move_in_the_controller_itself() {
    let (mut harness, items) = later_harness();
    assert_eq!(
        board_ids(&harness),
        items.iter().map(|item| item.id).collect::<Vec<_>>()
    );
    harness.send(cmd(
        &json!({"type": "selectBench", "id": items[3].id.to_string()}),
    ));
    for direction in ["up", "down"] {
        let labels = harness.send(cmd(&json!({
            "type": "moveItem", "id": items[3].id.to_string(), "direction": direction
        })));
        assert!(
            labels.is_empty(),
            "no write job for a later row: {labels:?}"
        );
    }
    assert_eq!(
        harness.state.controller().notice(),
        Some("Items that don't fit this moment can't be reordered.")
    );
    assert_eq!(board_ids(&harness).len(), 5, "order untouched");
}

#[test]
fn done_and_snooze_on_a_later_row_land_the_selection_on_the_next_row() {
    let (mut harness, items) = later_harness();
    let (long_a, long_b, long_c) = (items[2].id, items[3].id, items[4].id);

    harness.send(cmd(
        &json!({"type": "selectBench", "id": long_a.to_string()}),
    ));
    harness.send_and_settle(key("x"));
    assert_eq!(board_ids(&harness).len(), 4);
    assert_eq!(
        selected(&harness),
        Some(long_b),
        "done lands on the next row"
    );

    harness.send_and_settle(key("s"));
    assert_eq!(
        selected(&harness),
        Some(long_c),
        "snooze lands on the next row"
    );

    // The last row: the selection falls back to the one above it.
    harness.send_and_settle(key("x"));
    assert_eq!(selected(&harness), Some(items[1].id));
}

#[test]
fn undoing_done_on_a_later_row_brings_it_back_to_the_board() {
    let (mut harness, items) = later_harness();
    let long_a = items[2].id;
    harness.send(cmd(
        &json!({"type": "selectBench", "id": long_a.to_string()}),
    ));
    harness.send_and_settle(key("x"));
    assert!(!board_ids(&harness).contains(&long_a));

    harness.send_and_settle(cmd(&json!({"type": "undo"})));
    assert!(
        harness.state.controller().is_later(long_a),
        "back as a later row, not a fitting one"
    );
    assert!(board_ids(&harness).contains(&long_a));
    assert!(
        selected(&harness).is_some_and(|id| board_ids(&harness).contains(&id)),
        "the selection stays on the board"
    );
}
