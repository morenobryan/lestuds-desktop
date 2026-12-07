//! The Add sheet through the app core: opening, reading a link, filling only untouched
//! fields, retiring stale previews and saving in one transaction.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::assert_is_empty
)]

mod support;

use std::sync::atomic::Ordering;

use lestuds_core::{ExtractionStatus, ItemState, Medium};
use lestuds_desktop::app::view::AddSheetView;
use lestuds_desktop::app::{Command, Event, JobLabel};
use lestuds_store::{ItemFilter, Store};
use serde_json::{json, Value};
use support::{harness, harness_with, Harness};

fn cmd(value: &Value) -> Command {
    serde_json::from_value(value.clone()).expect("command parses")
}

fn field(name: &str) -> Value {
    json!({"type": "add", "field": name})
}

fn set(harness: &mut Harness, name: &str, text: &str) -> Vec<JobLabel> {
    harness.send(cmd(
        &json!({"type": "setText", "field": field(name), "text": text}),
    ))
}

fn sheet(harness: &mut Harness) -> AddSheetView {
    harness.state.view_state().add.expect("the sheet is open")
}

fn open(harness: &mut Harness) {
    harness.send(cmd(&json!({"type": "openAdd"})));
}

fn status(harness: &mut Harness) -> Option<String> {
    sheet(harness).status.map(|status| status.text)
}

fn items(harness: &Harness) -> Vec<lestuds_core::Item> {
    let store = Store::open(&harness.home.join("lestuds.db")).unwrap();
    store.list_items(&ItemFilter::default()).unwrap().items
}

#[test]
fn opens_with_the_link_focused_and_closes_on_escape() {
    let mut harness = harness();
    harness.settle();
    assert!(harness.state.view_state().add.is_none());
    open(&mut harness);
    let view = harness.state.view_state();
    assert_eq!(
        serde_json::to_value(view.focus).unwrap(),
        field("link"),
        "the link comes first"
    );
    let add = view.add.expect("sheet");
    assert_eq!(add.medium, Medium::Article);
    assert_eq!(add.lanes[0].name, "Inbox");
    assert_eq!(add.lane, None);

    harness.send(cmd(&json!({"type": "cancelEdit", "field": field("link")})));
    assert!(harness.state.view_state().add.is_none());
}

#[test]
fn pasting_a_link_reads_the_page_and_fills_the_rest() {
    let (url, server, handle, _hits) = support::start_page_server();
    let mut harness = harness();
    harness.settle();
    open(&mut harness);

    let labels = set(&mut harness, "link", &format!("{url}/post"));
    assert_eq!(labels, vec![JobLabel::AddPreview], "a paste reads at once");
    assert_eq!(status(&mut harness).as_deref(), Some("Reading the page…"));
    harness.settle();

    let add = sheet(&mut harness);
    assert_eq!(
        status(&mut harness).as_deref(),
        Some("Filled in from the page")
    );
    assert_eq!(add.title.text, "Page /post");
    assert_eq!(add.description.text, "About /post");
    assert_eq!(add.medium, Medium::Article);
    assert!(!add.length.text.is_empty(), "an estimate fills the length");
    assert!(
        add.length.text.ends_with('m') || add.length.text.ends_with('h'),
        "the filled length names its unit: {}",
        add.length.text
    );
    support::stop_server(&server, handle);
}

#[test]
fn a_preview_never_overwrites_what_the_user_edited() {
    let (url, server, handle, _hits) = support::start_page_server();
    let mut harness = harness();
    harness.settle();
    open(&mut harness);
    set(&mut harness, "title", "Mine");
    set(&mut harness, "length", "99");
    harness.send(cmd(&json!({"type": "setAddKind", "medium": "video"})));
    set(&mut harness, "link", &format!("{url}/post"));
    harness.settle();

    let add = sheet(&mut harness);
    assert_eq!(add.title.text, "Mine");
    assert_eq!(add.length.text, "99");
    assert_eq!(add.medium, Medium::Video, "a chosen kind beats the guess");
    assert_eq!(add.description.text, "About /post", "untouched fields fill");
    support::stop_server(&server, handle);
}

#[test]
fn typing_waits_for_the_link_to_go_quiet() {
    let (url, server, handle, hits) = support::start_page_server();
    let mut harness = harness();
    harness.settle();
    open(&mut harness);

    let full = format!("{url}/typed");
    let mut typed = String::new();
    let mut revisions = Vec::new();
    for ch in full.chars() {
        typed.push(ch);
        let labels = set(&mut harness, "link", &typed);
        assert!(labels.is_empty(), "typing {typed:?} reads nothing");
        if let Some(timer) = harness.timers.last() {
            revisions.push(timer.tick);
        }
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    // An older timer is stale; only the latest reads the page.
    let stale = revisions[0];
    harness.timers.clear();
    harness.fire(stale);
    assert_eq!(hits.load(Ordering::SeqCst), 0, "a stale timer is ignored");
    let latest = *revisions.last().unwrap();
    harness.fire(latest);
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    assert_eq!(sheet(&mut harness).title.text, "Page /typed");
    support::stop_server(&server, handle);
}

#[test]
fn leaving_the_link_reads_it_without_waiting() {
    let (url, server, handle, hits) = support::start_page_server();
    let mut harness = harness();
    harness.settle();
    open(&mut harness);
    // One character at a time arms only timers; leaving the field reads at once.
    let full = format!("{url}/blur");
    let mut typed = String::new();
    for ch in full.chars() {
        typed.push(ch);
        set(&mut harness, "link", &typed);
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    let labels = harness.send(cmd(&json!({"type": "endEdit", "field": field("link")})));
    assert_eq!(labels, vec![JobLabel::AddPreview]);
    harness.settle();
    assert_eq!(sheet(&mut harness).title.text, "Page /blur");
    support::stop_server(&server, handle);
}

#[test]
fn a_newer_link_retires_an_older_preview() {
    let (url, server, handle, _hits) = support::start_page_server();
    let mut harness = harness();
    harness.settle();
    open(&mut harness);
    set(&mut harness, "link", &format!("{url}/first"));
    set(&mut harness, "link", &format!("{url}/second-link"));
    assert_eq!(harness.labels(), vec![JobLabel::AddPreview; 2]);
    harness.settle();
    let add = sheet(&mut harness);
    assert_eq!(add.title.text, "Page /second-link");
    assert_eq!(add.description.text, "About /second-link");
    support::stop_server(&server, handle);
}

#[test]
fn an_unreadable_page_says_so_and_still_saves_by_its_link() {
    let mut harness = harness();
    harness.settle();
    open(&mut harness);
    let link = "http://127.0.0.1:1/nothing";
    set(&mut harness, "link", link);
    harness.settle();
    assert_eq!(
        status(&mut harness).as_deref(),
        Some("Couldn't read the page. Fill in the rest yourself.")
    );
    assert_eq!(sheet(&mut harness).title.text, "");

    harness.send_and_settle(cmd(&json!({"type": "submitAdd"})));
    let saved = items(&harness);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].title, link, "the link stands in for the title");
}

#[test]
fn guesses_the_kind_from_the_link_at_once() {
    let mut harness = harness();
    harness.settle();
    open(&mut harness);
    set(&mut harness, "link", "https://www.youtube.com/watch?v=abc");
    assert_eq!(sheet(&mut harness).medium, Medium::Video);
    harness.send(cmd(&json!({"type": "cancelEdit", "field": field("link")})));
    harness.pending.clear();
    open(&mut harness);
    set(&mut harness, "link", "https://arxiv.org/abs/2401.00001");
    assert_eq!(sheet(&mut harness).medium, Medium::Paper);
    harness.send(cmd(&json!({"type": "closeAdd"})));
    harness.pending.clear();
}

#[test]
fn saving_stores_the_previewed_page_without_fetching_twice() {
    let (url, server, handle, hits) = support::start_page_server();
    let mut harness = harness();
    harness.settle();
    open(&mut harness);
    set(&mut harness, "link", &format!("{url}/keep"));
    harness.settle();
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let labels = harness.send(cmd(&json!({"type": "submitAdd"})));
    assert_eq!(labels, vec![JobLabel::Capture]);
    let capture = harness.pending.pop_front().unwrap();
    let output = harness
        .state
        .handle(Event::Done(capture.run()), harness.now);
    let queued: Vec<_> = output.jobs.iter().map(|job| job.label).collect();
    assert_eq!(queued, vec![JobLabel::Extract], "the commit runs a pass");
    for job in output.jobs {
        harness.state.handle(Event::Done(job.run()), harness.now);
    }

    assert!(harness.state.view_state().add.is_none(), "saving closes it");
    assert_eq!(hits.load(Ordering::SeqCst), 1, "the page was fetched once");
    let saved = items(&harness);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].title, "Page /keep");
    assert_eq!(saved[0].notes.as_deref(), Some("About /keep"));
    assert_eq!(saved[0].state, ItemState::Inbox);
    assert_eq!(saved[0].extraction_status, ExtractionStatus::Ok);
    support::stop_server(&server, handle);
}

#[test]
fn saving_before_the_preview_lands_queues_the_normal_extraction() {
    let (url, server, handle, hits) = support::start_page_server();
    let mut harness = harness();
    harness.settle();
    open(&mut harness);
    set(&mut harness, "link", &format!("{url}/early"));
    // Save at once: the preview job is still queued behind it.
    let pending = std::mem::take(&mut harness.pending);
    harness.send(cmd(&json!({"type": "submitAdd"})));
    let capture = harness.pending.pop_front().unwrap();
    let output = harness
        .state
        .handle(Event::Done(capture.run()), harness.now);
    for job in output.jobs {
        harness.state.handle(Event::Done(job.run()), harness.now);
    }
    drop(pending);
    let saved = items(&harness);
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].extraction_status, ExtractionStatus::Ok);
    assert_eq!(saved[0].title, "Page /early", "extraction filled the title");
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "only the extraction fetched"
    );
    support::stop_server(&server, handle);
}

#[test]
fn a_book_needs_only_a_title_and_lands_in_the_chosen_lane() {
    let mut harness = harness();
    harness.settle();
    harness.send_and_settle(cmd(&json!({"type": "createLane", "name": "Study"})));
    open(&mut harness);
    let study = sheet(&mut harness)
        .lanes
        .iter()
        .find(|lane| lane.name == "Study")
        .and_then(|lane| lane.id.clone())
        .expect("the Study lane is offered");
    harness.send(cmd(&json!({"type": "setAddKind", "medium": "book"})));
    harness.send(cmd(&json!({"type": "setAddLane", "section": study})));
    set(&mut harness, "title", "Dune");
    set(&mut harness, "description", "A classic");
    set(&mut harness, "length", "10h");

    harness.send_and_settle(cmd(&json!({"type": "submitAdd"})));
    assert!(harness.state.view_state().add.is_none());
    let saved = items(&harness);
    assert_eq!(saved.len(), 1);
    let book = &saved[0];
    assert_eq!(book.title, "Dune");
    assert_eq!(book.medium, Medium::Book);
    assert_eq!(book.notes.as_deref(), Some("A classic"));
    assert_eq!(book.est_minutes, Some(600));
    assert_eq!(book.state, ItemState::Queued);
    assert!(book.section_id.is_some());
    assert!(book.url.is_none());
}

#[test]
fn missing_pieces_are_named_and_nothing_is_saved() {
    let mut harness = harness();
    harness.settle();
    open(&mut harness);
    let labels = harness.send(cmd(&json!({"type": "submitAdd"})));
    assert!(labels.is_empty());
    assert_eq!(
        sheet(&mut harness).error.as_deref(),
        Some("Add a title, or paste a link.")
    );
    set(&mut harness, "title", "Something");
    harness.send(cmd(&json!({"type": "submitAdd"})));
    assert_eq!(
        sheet(&mut harness).error.as_deref(),
        Some("Articles, papers and videos need a link. Paste one, or choose Book, Project, Course or Podcast.")
    );
    set(&mut harness, "link", "not a link at all");
    harness.send(cmd(&json!({"type": "submitAdd"})));
    assert!(sheet(&mut harness)
        .error
        .expect("error")
        .starts_with("That doesn't look like a web address"));
    assert!(items(&harness).is_empty());
}

#[test]
fn an_already_saved_link_is_flagged_and_adding_again_does_not_duplicate() {
    let (url, server, handle, _hits) = support::start_page_server();
    let mut harness = harness_with(|_| {});
    harness.settle();
    let link = format!("{url}/dup");
    open(&mut harness);
    set(&mut harness, "link", &link);
    harness.settle();
    harness.send_and_settle(cmd(&json!({"type": "submitAdd"})));
    assert_eq!(items(&harness).len(), 1);

    open(&mut harness);
    set(&mut harness, "link", &link);
    harness.settle();
    assert_eq!(
        status(&mut harness).as_deref(),
        Some("Already saved: Page /dup")
    );
    harness.send_and_settle(cmd(&json!({"type": "submitAdd"})));
    assert_eq!(items(&harness).len(), 1, "no duplicate row");
    support::stop_server(&server, handle);
}

#[test]
fn command_return_saves_from_the_keyboard() {
    let mut harness = harness();
    harness.settle();
    open(&mut harness);
    harness.send(cmd(&json!({"type": "setAddKind", "medium": "project"})));
    set(&mut harness, "title", "Garden");
    let labels = harness.send(cmd(&json!({
        "type": "key", "key": "enter", "modifiers": {"command": true}
    })));
    assert_eq!(labels, vec![JobLabel::Capture]);
    harness.settle();
    assert_eq!(items(&harness)[0].title, "Garden");
}

#[test]
fn closing_retires_a_running_preview() {
    let (url, server, handle, _hits) = support::start_page_server();
    let mut harness = harness();
    harness.settle();
    open(&mut harness);
    set(&mut harness, "link", &format!("{url}/gone"));
    harness.send(cmd(&json!({"type": "closeAdd"})));
    harness.settle();
    assert!(harness.state.view_state().add.is_none());
    open(&mut harness);
    assert_eq!(
        sheet(&mut harness).title.text,
        "",
        "the old page never lands"
    );
    harness.send(cmd(&json!({"type": "closeAdd"})));
    support::stop_server(&server, handle);
}

#[test]
fn the_length_takes_durations_like_the_estimate_sheet_and_rejects_nonsense() {
    let mut harness = harness();
    harness.settle();
    open(&mut harness);
    harness.send(cmd(&json!({"type": "setAddKind", "medium": "course"})));
    set(&mut harness, "title", "Rust in depth");
    set(&mut harness, "length", "6 bananas");
    harness.send_and_settle(cmd(&json!({"type": "submitAdd"})));
    let open_sheet = sheet(&mut harness);
    assert_eq!(
        open_sheet.error.as_deref(),
        Some("Use minutes, like 45 or 1h30.")
    );
    assert!(items(&harness).is_empty(), "nothing is saved");

    set(&mut harness, "length", "1h 3m");
    harness.send_and_settle(cmd(&json!({"type": "submitAdd"})));
    assert!(harness.state.view_state().add.is_none());
    assert_eq!(items(&harness)[0].est_minutes, Some(63));
}
