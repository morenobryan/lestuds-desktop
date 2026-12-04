//! The service flows of the GPUI-free app core: review decisions and run polling,
//! settings, section commands, token copy, backup, calendar, pairing and links.
//!
//! Jobs are queued by the harness and run only when a test says so, so each test
//! decides the order in which a `Done` reaches the reducer.

#![allow(
    clippy::assert_is_empty,
    clippy::too_many_lines,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

mod support;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use lestuds_core::{Item, ItemId, Medium, NewItem, Section, SectionId, SectionKind, UuidGen};
use lestuds_desktop::app::view_state::Effect;
use lestuds_desktop::app::{Command, Event, JobLabel, Tick};
use lestuds_desktop::calendar::CalendarAccess;
use lestuds_desktop::settings::{
    port_saved_notice, remove_origin_success_notice, rotate_success_notice,
};
use lestuds_desktop::{BackupClock, ReviewTab, RunNotice};
use lestuds_store::config::{CommandSpec, Config, Token};
use lestuds_store::{
    paths, NewSuggestion, NewVerdict, RunKind, RunStatus, Store, SuggestionId, VerdictAction,
    VerdictGrade, VerdictId,
};
use serde_json::{json, Value};
use support::{fixed_now, harness as plain_harness, harness_with, harness_with_deps, Harness};
use time::OffsetDateTime;

fn cmd(value: &Value) -> Command {
    serde_json::from_value(value.clone()).expect("command parses")
}

fn id_json(id: impl serde::Serialize) -> Value {
    serde_json::to_value(id).expect("id serialises")
}

fn wait_until(mut condition: impl FnMut() -> bool, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    condition()
}

fn free_port() -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("free port");
    listener.local_addr().expect("addr").port()
}

fn migrated_store(home: &Path) -> Store {
    let mut store = Store::open(&paths::database_path(home)).expect("store");
    store.migrate().expect("migrate");
    store
}

fn add_section(store: &Store, name: &str) -> Section {
    store
        .insert_section_with_kind(name, SectionKind::FastMoving, &UuidGen)
        .expect("section")
}

fn queued_item(store: &Store, section: SectionId, title: &str) -> Item {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(format!("https://example.test/{title}")),
            title: title.to_owned(),
            medium: Medium::Article,
            section_id: Some(section),
            est_minutes: None,
        },
        fixed_now(),
    )
    .expect("item");
    store.insert_item(&item).expect("insert item");
    item
}

/// Write `commands` for `section` into the home's config.
fn set_commands(home: &Path, section: SectionId, refresh: &[&str], audit: &[&str]) {
    let mut config = Config::load(home).expect("config");
    config.section_commands.insert(
        section.to_string(),
        CommandSpec {
            refresh: refresh.iter().map(|part| (*part).to_owned()).collect(),
            audit: audit.iter().map(|part| (*part).to_owned()).collect(),
        },
    );
    config.save(home).expect("save config");
}

/// A restore guard so a read-only directory never blocks temp-dir cleanup.
struct Restore(std::path::PathBuf, u32);

impl Drop for Restore {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(self.1));
    }
}

fn labels_of(output: &lestuds_desktop::app::Output) -> Vec<JobLabel> {
    output.jobs.iter().map(|job| job.label).collect()
}

/// Run the oldest queued job and return the output its result produced.
fn run_next(harness: &mut Harness) -> lestuds_desktop::app::Output {
    let job = harness.pending.pop_front().expect("a queued job");
    let done = job.run();
    harness.state.handle(Event::Done(done), harness.now)
}

// --- review ---------------------------------------------------------------

struct ReviewSeed {
    section: Section,
    suggestions: Vec<SuggestionId>,
    verdicts: Vec<VerdictId>,
}

/// Two pending suggestions, an archive verdict and a delete verdict.
fn seed_review(home: &Path) -> ReviewSeed {
    let store = migrated_store(home);
    let section = add_section(&store, "AI");
    let now = fixed_now();
    let refresh = store
        .create_run(RunKind::Refresh, section.id, now)
        .expect("refresh run");
    let mut suggestions = Vec::new();
    for (index, title) in ["First proposal", "Second proposal"].iter().enumerate() {
        let inserted = store
            .insert_suggestions(
                refresh.id,
                &[NewSuggestion {
                    section_id: section.id,
                    url: format!("https://example.test/s{index}"),
                    title: (*title).to_owned(),
                    medium: Medium::Article,
                    est_minutes: Some(7),
                    rationale: format!("why {title} is worth reading"),
                    source: Some("test-feed".to_owned()),
                }],
                now + time::Duration::seconds(i64::try_from(index).unwrap()),
            )
            .expect("suggestion");
        suggestions.push(inserted[0].id);
    }
    store
        .finish_run(refresh.id, RunStatus::Finished, None, 2, now)
        .expect("finish refresh");

    let archived_item = queued_item(&store, section.id, "archived");
    let deleted_item = queued_item(&store, section.id, "deleted");
    let audit = store
        .create_run(RunKind::Audit, section.id, now)
        .expect("audit run");
    let mut verdicts = Vec::new();
    for (item, action, offset) in [
        (archived_item.id, VerdictAction::Archive, 0),
        (deleted_item.id, VerdictAction::Delete, 1),
    ] {
        let inserted = store
            .insert_verdicts(
                audit.id,
                &[NewVerdict {
                    item_id: item,
                    grade: VerdictGrade::Dated,
                    reason: "a newer source exists".to_owned(),
                    replacement_url: None,
                    proposed_action: action,
                }],
                now + time::Duration::seconds(offset),
            )
            .expect("verdict");
        verdicts.push(inserted[0].id);
    }
    store
        .finish_run(audit.id, RunStatus::Finished, None, 2, now)
        .expect("finish audit");
    ReviewSeed {
        section,
        suggestions,
        verdicts,
    }
}

fn review_harness() -> (Harness, ReviewSeed) {
    let seed = Mutex::new(None);
    let mut harness = harness_with(|home| {
        *seed.lock().unwrap() = Some(seed_review(home));
    });
    let seed = seed.into_inner().unwrap().expect("seeded");
    harness.settle();
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "review"})));
    (harness, seed)
}

#[test]
fn review_accept_reject_delete_use_tickets() {
    let (mut harness, seed) = review_harness();
    assert_eq!(
        harness.state.controller().review().queue.suggestions.len(),
        2
    );

    // Accept: one decision job; a second press before it settles is ignored.
    let accept = cmd(
        &json!({"type": "reviewAccept", "target": {"suggestion": id_json(seed.suggestions[0])}}),
    );
    assert_eq!(harness.send(accept.clone()), vec![JobLabel::ReviewDecision]);
    assert!(
        harness.send(accept).is_empty(),
        "a decision in flight blocks the next one"
    );
    harness.settle();
    let review = harness.state.controller().review();
    assert_eq!(review.queue.suggestions.len(), 1);
    assert_eq!(review.notice.as_deref(), Some("Suggestion accepted"));

    // Reject the other one.
    let reject = cmd(
        &json!({"type": "reviewReject", "target": {"suggestion": id_json(seed.suggestions[1])}}),
    );
    assert_eq!(harness.send(reject), vec![JobLabel::ReviewDecision]);
    harness.settle();
    let review = harness.state.controller().review();
    assert!(review.queue.suggestions.is_empty());
    assert_eq!(review.notice.as_deref(), Some("Suggestion rejected"));

    // The delete verdict needs two presses; the first only arms the confirmation.
    let delete =
        cmd(&json!({"type": "reviewAccept", "target": {"verdict": id_json(seed.verdicts[1])}}));
    assert!(harness.send(delete.clone()).is_empty());
    assert_eq!(harness.state.controller().review().tab, ReviewTab::Verdicts);
    assert!(harness.state.controller().review().confirm_delete);
    assert_eq!(harness.send(delete), vec![JobLabel::ReviewDecision]);
    harness.settle();
    let review = harness.state.controller().review();
    assert!(!review.confirm_delete);
    assert!(
        review
            .queue
            .verdicts
            .iter()
            .all(|row| row.verdict.id != seed.verdicts[1]),
        "the delete verdict is decided"
    );
    assert_eq!(review.notice.as_deref(), Some("Verdict applied"));
}

#[test]
fn review_decision_failures_surface_and_keep_the_queue() {
    let (mut harness, seed) = review_harness();
    let accept = cmd(
        &json!({"type": "reviewAccept", "target": {"suggestion": id_json(seed.suggestions[0])}}),
    );
    // Decide through the store first, so the app's decision is rejected.
    let store = Store::open(&paths::database_path(&harness.home)).unwrap();
    store
        .reject_suggestion(seed.suggestions[0])
        .expect("reject behind the app's back");
    harness.send_and_settle(accept);
    assert!(
        harness.state.controller().error().is_some(),
        "a rejected decision is an error banner"
    );
}

fn trigger_harness(refresh: &[&str]) -> (Harness, ReviewSeed) {
    let seed = Mutex::new(None);
    let refresh: Vec<String> = refresh.iter().map(|part| (*part).to_owned()).collect();
    let mut harness = harness_with(|home| {
        let seeded = seed_review(home);
        let parts: Vec<&str> = refresh.iter().map(String::as_str).collect();
        set_commands(home, seeded.section.id, &parts, &["/usr/bin/false"]);
        *seed.lock().unwrap() = Some(seeded);
    });
    let seed = seed.into_inner().unwrap().expect("seeded");
    harness.settle();
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "review"})));
    harness.send_and_settle(cmd(
        &json!({"type": "reviewSection", "section": id_json(seed.section.id)}),
    ));
    (harness, seed)
}

#[test]
fn review_trigger_polls_every_200_ms_until_terminal_or_deadline() {
    let (mut harness, _seed) = trigger_harness(&["/bin/sleep", "1"]);
    harness.timers.clear();

    assert_eq!(
        harness.send(cmd(&json!({"type": "reviewTrigger", "kind": "refresh"}))),
        vec![JobLabel::ReviewTrigger]
    );
    // The trigger job's result starts the poll and refreshes the queue.
    let output = run_next(&mut harness);
    assert_eq!(labels_of(&output), vec![JobLabel::Refresh]);
    let [timer] = output.timers.as_slice() else {
        panic!("expected one timer, got {:?}", output.timers);
    };
    assert_eq!(timer.after, Duration::from_millis(200));
    let Tick::RunPoll { run_id, started } = timer.tick else {
        panic!("expected a run poll, got {:?}", timer.tick);
    };
    assert_eq!(started, harness.now);
    assert!(matches!(
        harness.state.controller().review().run,
        Some(RunNotice::Running { .. })
    ));
    harness.settle();

    // A poll that finds the run still running re-arms with the same start.
    let output = harness
        .state
        .handle(Event::Tick(Tick::RunPoll { run_id, started }), harness.now);
    assert_eq!(labels_of(&output), vec![JobLabel::RunPoll]);
    harness.pending.extend(output.jobs);
    let output = run_next(&mut harness);
    let [timer] = output.timers.as_slice() else {
        panic!("a running row re-arms: {:?}", output.timers);
    };
    assert_eq!(timer.after, Duration::from_millis(200));
    assert_eq!(timer.tick, Tick::RunPoll { run_id, started });
    assert!(output.jobs.is_empty());

    // Past the deadline the notice expires without another poll.
    let late = started + time::Duration::seconds(601);
    let output = harness
        .state
        .handle(Event::Tick(Tick::RunPoll { run_id, started }), late);
    assert!(output.timers.is_empty(), "the deadline stops the poll");
    assert_eq!(labels_of(&output), vec![JobLabel::Refresh]);
    match harness.state.controller().review().run.as_ref() {
        Some(RunNotice::Failed { log, .. }) => {
            assert!(log.as_deref().is_some_and(|log| log.contains("polling")));
        }
        other => panic!("expected an expired notice, got {other:?}"),
    }
}

#[test]
fn review_trigger_stops_at_a_terminal_row_and_queues_a_refresh() {
    let (mut harness, _seed) = trigger_harness(&["/bin/echo", "refreshed"]);
    harness.send(cmd(&json!({"type": "reviewTrigger", "kind": "refresh"})));
    let output = run_next(&mut harness);
    let Tick::RunPoll { run_id, started } = output.timers[0].tick else {
        panic!("expected a run poll");
    };
    harness.pending.extend(output.jobs);
    harness.settle();

    let mut terminal = false;
    assert!(
        wait_until(
            || {
                let output = harness
                    .state
                    .handle(Event::Tick(Tick::RunPoll { run_id, started }), harness.now);
                harness.pending.extend(output.jobs);
                let output = run_next(&mut harness);
                if output.timers.is_empty() {
                    assert_eq!(labels_of(&output), vec![JobLabel::Refresh]);
                    terminal = true;
                }
                terminal
            },
            Duration::from_secs(5)
        ),
        "the run must reach a terminal row"
    );
    assert!(matches!(
        harness.state.controller().review().run,
        Some(RunNotice::Finished { .. })
    ));
}

#[test]
fn a_poll_that_cannot_read_the_run_abandons_the_notice() {
    let (mut harness, _seed) = trigger_harness(&["/bin/sleep", "1"]);
    harness.send(cmd(&json!({"type": "reviewTrigger", "kind": "refresh"})));
    let output = run_next(&mut harness);
    let Tick::RunPoll { run_id, started } = output.timers[0].tick else {
        panic!("expected a run poll");
    };
    harness.pending.extend(output.jobs);
    harness.settle();

    let connection = rusqlite::Connection::open(paths::database_path(&harness.home)).unwrap();
    connection
        .execute("DELETE FROM runs WHERE id = ?1", [run_id.to_string()])
        .expect("delete the run row");

    let output = harness
        .state
        .handle(Event::Tick(Tick::RunPoll { run_id, started }), harness.now);
    harness.pending.extend(output.jobs);
    let output = run_next(&mut harness);
    assert!(output.timers.is_empty(), "an unreadable run stops polling");
    assert_eq!(labels_of(&output), vec![JobLabel::Refresh]);
    assert!(harness.state.controller().review().run.is_none());
}

#[test]
fn review_trigger_without_a_lane_or_trigger_reports_the_error() {
    let (mut harness, seed) = review_harness();
    // `All` lanes selected: no target for the command.
    assert!(harness
        .send(cmd(&json!({"type": "reviewTrigger", "kind": "refresh"})))
        .is_empty());
    assert_eq!(
        harness.state.controller().error(),
        Some("no section is available")
    );

    // A lane but no hosted trigger: occupy the port so the API cannot start.
    let blocker = TcpListener::bind(("127.0.0.1", 0)).expect("blocker");
    let port = blocker.local_addr().unwrap().port();
    let mut unhosted = harness_with(|home| {
        let mut config = Config::load(home).unwrap();
        config.port = port;
        config.save(home).unwrap();
        seed_review(home);
    });
    unhosted.settle();
    unhosted.send_and_settle(cmd(&json!({"type": "navigate", "view": "review"})));
    let lane = unhosted.state.controller().sections()[0].id;
    unhosted.send(cmd(
        &json!({"type": "reviewSection", "section": id_json(lane)}),
    ));
    assert!(unhosted
        .send(cmd(&json!({"type": "reviewTrigger", "kind": "audit"})))
        .is_empty());
    assert!(unhosted.state.controller().error().is_some());
    drop(blocker);
    let _ = seed;
}

// --- settings -------------------------------------------------------------

#[test]
fn settings_actions_apply_with_their_notices() {
    let origin = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let mut harness = harness_with(|home| {
        let mut config = Config::load(home).unwrap();
        config.paired_origins.push(origin.to_owned());
        config.save(home).unwrap();
    });
    harness.settle();
    let port_field = json!({"type": "port"});

    // Port: edit, digit-filtered input, submit, notice.
    harness.send(cmd(&json!({"type": "beginEdit", "field": port_field})));
    assert!(harness.state.settings_ui().port_editing);
    harness.send(cmd(
        &json!({"type": "setText", "field": port_field, "text": "8a7 99"}),
    ));
    assert_eq!(harness.state.settings_ui().port_input, "8799");
    harness.send(cmd(
        &json!({"type": "setText", "field": port_field, "text": "123456789"}),
    ));
    assert_eq!(harness.state.settings_ui().port_input, "12345");
    harness.send(cmd(
        &json!({"type": "setText", "field": port_field, "text": "8799"}),
    ));
    assert_eq!(
        harness.send(cmd(&json!({"type": "submit", "field": port_field}))),
        vec![JobLabel::Settings]
    );
    harness.settle();
    let ui = harness.state.settings_ui();
    assert_eq!(ui.state.as_ref().unwrap().port, 8799);
    assert!(!ui.port_editing);
    assert_eq!(
        ui.notice.as_deref(),
        Some(port_saved_notice(8799, Some(1))),
        "the running server is not on 8799, so a restart is needed"
    );

    // An invalid port is an inline error and no job.
    harness.send(cmd(&json!({"type": "beginEdit", "field": port_field})));
    harness.send(cmd(
        &json!({"type": "setText", "field": port_field, "text": "0"}),
    ));
    assert!(harness
        .send(cmd(&json!({"type": "submit", "field": port_field})))
        .is_empty());
    assert_eq!(
        harness.state.settings_ui().error.as_deref(),
        Some("port must be between 1 and 65535")
    );
    harness.send(cmd(&json!({"type": "cancelEdit", "field": port_field})));
    assert!(!harness.state.settings_ui().port_editing);
    assert_eq!(harness.state.settings_ui().port_input, "8799");

    // Rotate: request, back out, request, confirm.
    harness.send(cmd(&json!({"type": "requestRotate"})));
    assert!(harness.state.settings_ui().confirm_rotate);
    harness.send(cmd(&json!({"type": "cancelRotate"})));
    assert!(!harness.state.settings_ui().confirm_rotate);
    let before = harness
        .state
        .settings_ui()
        .state
        .clone()
        .unwrap()
        .token_tail;
    harness.send(cmd(&json!({"type": "requestRotate"})));
    assert_eq!(
        harness.send(cmd(&json!({"type": "confirmRotate"}))),
        vec![JobLabel::Settings]
    );
    harness.settle();
    let ui = harness.state.settings_ui();
    assert!(!ui.confirm_rotate);
    assert_eq!(ui.notice.as_deref(), Some(rotate_success_notice(true)));
    assert_ne!(ui.state.as_ref().unwrap().token_tail, before);

    // Remove an origin; a stale origin is ignored.
    assert!(harness
        .send(cmd(
            &json!({"type": "removeOrigin", "origin": "chrome-extension://zzzz"})
        ))
        .is_empty());
    assert_eq!(
        harness.send(cmd(&json!({"type": "removeOrigin", "origin": origin}))),
        vec![JobLabel::Settings]
    );
    harness.settle();
    let ui = harness.state.settings_ui();
    assert!(ui.state.as_ref().unwrap().paired_origins.is_empty());
    assert_eq!(
        ui.notice.as_deref(),
        Some(remove_origin_success_notice(true))
    );

    // Auto-file, both directions.
    harness.send(cmd(&json!({"type": "toggleAutoFile"})));
    harness.settle();
    assert_eq!(
        harness.state.settings_ui().notice.as_deref(),
        Some("Auto-file enabled for new captures.")
    );
    assert!(
        harness
            .state
            .settings_ui()
            .state
            .as_ref()
            .unwrap()
            .auto_file
    );
    harness.send(cmd(&json!({"type": "toggleAutoFile"})));
    harness.settle();
    assert_eq!(
        harness.state.settings_ui().notice.as_deref(),
        Some("New captures will land in the inbox.")
    );
}

#[test]
fn settings_failures_land_in_the_settings_card() {
    // config.json that cannot load: the service is unavailable, nothing is bound.
    let mut harness = harness_with(|home| {
        std::fs::write(Config::path(home), "{ not json").unwrap();
    });
    harness.settle();
    assert_eq!(
        harness.state.settings_ui().error.as_deref(),
        Some("settings are unavailable because config.json could not be loaded")
    );
    for action in [
        json!({"type": "confirmRotate"}),
        json!({"type": "toggleAutoFile"}),
        json!({"type": "copyToken"}),
        json!({"type": "toggleCalendar"}),
    ] {
        assert!(harness.send(cmd(&action)).is_empty(), "{action}");
        assert_eq!(
            harness.state.settings_ui().error.as_deref(),
            Some("settings are unavailable"),
            "{action}"
        );
    }

    // A save the disk refuses is an error, not a notice.
    let mut harness = plain_harness();
    harness.settle();
    {
        let _restore = Restore(harness.home.clone(), 0o755);
        std::fs::set_permissions(&harness.home, std::fs::Permissions::from_mode(0o555)).unwrap();
        harness.send(cmd(&json!({"type": "requestRotate"})));
        harness.send_and_settle(cmd(&json!({"type": "confirmRotate"})));
        let ui = harness.state.settings_ui();
        assert!(ui.error.is_some(), "a failed save is reported");
        assert!(ui.notice.is_none());
        assert!(ui.confirm_rotate, "a failed rotate keeps its confirmation");
    }
}

#[test]
fn section_command_save_no_change_and_clear() {
    let lane = Mutex::new(None);
    let mut harness = harness_with(|home| {
        let store = migrated_store(home);
        let section = add_section(&store, "Study");
        set_commands(home, section.id, &["/bin/echo", "hi"], &[]);
        *lane.lock().unwrap() = Some(section);
    });
    let lane = lane.into_inner().unwrap().unwrap();
    harness.settle();
    // ⌘V pastes only on the Settings screen, where the command fields live.
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "settings"})));
    let refresh = json!({"type": "command", "section": id_json(lane.id), "kind": "refresh"});
    let audit = json!({"type": "command", "section": id_json(lane.id), "kind": "audit"});

    // Nothing edited: the exact row notice, no job.
    harness.send(cmd(&json!({"type": "beginEdit", "field": refresh})));
    assert!(harness
        .send(cmd(&json!({"type": "saveCommand", "field": refresh})))
        .is_empty());
    let row = harness
        .state
        .settings_ui()
        .section_commands
        .row(lane.id)
        .unwrap();
    assert_eq!(
        row.notice.as_deref(),
        Some("No changes to save; the stored command is unchanged.")
    );

    // Edit and save.
    harness.send(cmd(
        &json!({"type": "setText", "field": audit, "text": "/bin/echo audit"}),
    ));
    assert_eq!(
        harness.send(cmd(&json!({"type": "submit", "field": audit}))),
        vec![JobLabel::SectionCommand]
    );
    harness.settle();
    let row = harness
        .state
        .settings_ui()
        .section_commands
        .row(lane.id)
        .unwrap();
    assert_eq!(
        row.notice.as_deref(),
        Some("Audit command saved for Study.")
    );
    assert_eq!(row.argv(RunKind::Audit), ["/bin/echo", "audit"]);

    // An invalid command is a per-row error.
    harness.send(cmd(
        &json!({"type": "setText", "field": refresh, "text": "./relative path"}),
    ));
    harness.send_and_settle(cmd(&json!({"type": "saveCommand", "field": refresh})));
    let row = harness
        .state
        .settings_ui()
        .section_commands
        .row(lane.id)
        .unwrap();
    assert!(row.error.is_some(), "{row:?}");

    // Clear saves an empty string.
    assert_eq!(
        harness.send(cmd(&json!({"type": "clearCommand", "field": audit}))),
        vec![JobLabel::SectionCommand]
    );
    harness.settle();
    let row = harness
        .state
        .settings_ui()
        .section_commands
        .row(lane.id)
        .unwrap();
    assert!(row.argv(RunKind::Audit).is_empty());
    assert_eq!(
        row.notice.as_deref(),
        Some("Audit command saved for Study.")
    );

    // Escape leaves the field without discarding its text.
    harness.send(cmd(&json!({"type": "beginEdit", "field": refresh})));
    assert!(harness
        .state
        .settings_ui()
        .section_commands
        .active()
        .is_some());
    harness.send(cmd(&json!({"type": "cancelEdit", "field": refresh})));
    assert!(harness
        .state
        .settings_ui()
        .section_commands
        .active()
        .is_none());

    // Pasted text appends to the active command field.
    harness.send(cmd(&json!({"type": "beginEdit", "field": audit})));
    harness.send(cmd(&json!({"type": "paste", "text": "/bin/echo pasted"})));
    assert_eq!(
        harness
            .state
            .settings_ui()
            .section_commands
            .input_for(lestuds_desktop::CommandField {
                section: lane.id,
                kind: RunKind::Audit
            }),
        Some("/bin/echo pasted")
    );
}

#[test]
fn copy_token_emits_a_copy_effect_and_notice() {
    let mut harness = plain_harness();
    harness.settle();
    assert_eq!(
        harness.send(cmd(&json!({"type": "copyToken"}))),
        vec![JobLabel::CopyToken]
    );
    harness.settle();
    let token = Token::load_or_create(&harness.home).unwrap();
    let copied: Vec<&Effect> = harness
        .effects
        .iter()
        .filter(|effect| matches!(effect, Effect::CopyText { .. }))
        .collect();
    assert_eq!(
        copied,
        [&Effect::CopyText {
            text: token.expose().to_owned()
        }]
    );
    assert_eq!(
        harness.state.settings_ui().notice.as_deref(),
        Some("Token copied to the clipboard.")
    );
    let frame = serde_json::to_string(&harness.state.view_state()).unwrap();
    assert!(
        !frame.contains(token.expose()),
        "the token never sits in a ViewState"
    );
}

// --- backup ---------------------------------------------------------------

struct ManualClock(Mutex<OffsetDateTime>);

impl ManualClock {
    fn advance(&self, by: time::Duration) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) += by;
    }
}

impl BackupClock for ManualClock {
    fn now(&self) -> OffsetDateTime {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn clocked_harness() -> (Harness, Arc<ManualClock>) {
    let clock = Arc::new(ManualClock(Mutex::new(fixed_now())));
    let handle = Arc::clone(&clock);
    let harness = harness_with_deps(|_| {}, move |deps| deps.backup_clock = handle);
    (harness, clock)
}

#[test]
fn backup_daily_probe_manual_and_settings_refresh() {
    let (mut harness, clock) = clocked_harness();

    // Startup claims the card, then fills it.
    assert!(harness.state.backup_ui().running);
    assert!(harness.labels().contains(&JobLabel::BackupDaily));
    harness.settle();
    let first = harness
        .state
        .backup_ui()
        .last_backup
        .clone()
        .expect("backup");
    assert!(!harness.state.backup_ui().running);

    // The same local day: the probe checks and finds nothing due.
    let output = harness
        .state
        .handle(Event::Tick(Tick::BackupProbe), harness.now);
    assert_eq!(labels_of(&output), vec![JobLabel::BackupCheck]);
    assert_eq!(output.timers.len(), 1, "the probe re-arms");
    harness.pending.extend(output.jobs);
    let output = run_next(&mut harness);
    assert!(output.jobs.is_empty(), "nothing due claims nothing");
    assert!(!harness.state.backup_ui().running);

    // Midnight passes: the probe claims the card and runs the daily check.
    clock.advance(time::Duration::days(1));
    let output = harness
        .state
        .handle(Event::Tick(Tick::BackupProbe), harness.now);
    harness.pending.extend(output.jobs);
    let output = run_next(&mut harness);
    assert_eq!(labels_of(&output), vec![JobLabel::BackupDue]);
    harness.pending.extend(output.jobs);
    assert!(harness.state.backup_ui().running, "claimed before the work");

    // While it runs: a manual backup and a probe are ignored, and opening
    // Settings does not reload the card.
    assert!(harness.send(cmd(&json!({"type": "backupNow"}))).is_empty());
    let labels = harness.send(cmd(&json!({"type": "navigate", "view": "settings"})));
    assert!(!labels.contains(&JobLabel::BackupSnapshot), "{labels:?}");
    let output = harness
        .state
        .handle(Event::Tick(Tick::BackupProbe), harness.now);
    assert!(output.jobs.is_empty(), "a running card is not probed");
    harness.settle();
    let second = harness
        .state
        .backup_ui()
        .last_backup
        .clone()
        .expect("backup");
    assert_ne!(second.path, first.path, "the new day has its own backup");
    assert!(!harness.state.backup_ui().running);

    // Settings now refreshes the card (and only refreshes it).
    let labels = harness.send(cmd(&json!({"type": "navigate", "view": "settings"})));
    assert!(labels.contains(&JobLabel::BackupSnapshot), "{labels:?}");
    harness.settle();
    assert_eq!(
        harness
            .state
            .backup_ui()
            .last_backup
            .as_ref()
            .map(|b| &b.path),
        Some(&second.path)
    );

    // A manual backup runs once and records itself.
    assert_eq!(
        harness.send(cmd(&json!({"type": "backupNow"}))),
        vec![JobLabel::BackupNow]
    );
    assert!(harness.state.backup_ui().running);
    harness.settle();
    assert!(!harness.state.backup_ui().running);
    assert!(harness.state.backup_ui().error.is_none());
}

#[test]
fn backup_failures_are_recorded_in_the_card() {
    // Startup: an unreadable backups directory is a card error, never a stuck card.
    let seeded = Mutex::new(None);
    let mut harness = harness_with(|home| {
        let dir = paths::backups_dir(home);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        *seeded.lock().unwrap() = Some(dir);
    });
    let dir = seeded.into_inner().unwrap().unwrap();
    let _restore = Restore(dir, 0o755);
    harness.settle();
    assert!(!harness.state.backup_ui().running);
    assert!(harness.state.backup_ui().error.is_some());

    // The probe's due read fails the same way, and the settings refresh too.
    harness.fire(Tick::BackupProbe);
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "settings"})));
    assert!(harness.state.backup_ui().error.is_some());
}

// --- calendar ---------------------------------------------------------------

#[test]
fn calendar_toggle_saves_then_requests_access() {
    let mut harness = plain_harness();
    harness.settle();
    harness.calendar.set_access(CalendarAccess::Granted);
    assert!(!harness.state.controller().calendar_enabled());

    // The controller flips at once; the save is the only job.
    assert_eq!(
        harness.send(cmd(&json!({"type": "toggleCalendar"}))),
        vec![JobLabel::CalendarSave]
    );
    assert!(harness.state.controller().calendar_enabled());
    assert!(
        harness
            .send(cmd(&json!({"type": "toggleCalendar"})))
            .is_empty(),
        "a second toggle while saving is ignored"
    );
    assert!(harness.state.controller().calendar_enabled());

    // The save succeeds, then access is requested for the still-current opt-in.
    let output = run_next(&mut harness);
    assert_eq!(labels_of(&output), vec![JobLabel::CalendarOptIn]);
    assert!(Config::load(&harness.home).unwrap().calendar_awareness);
    harness.pending.extend(output.jobs);
    harness.settle();

    // Activation queues a prefill only when allowed (throttled right after a request).
    assert!(harness
        .send(cmd(&json!({"type": "windowActivated"})))
        .is_empty());
    harness.advance(time::Duration::minutes(10));
    assert_eq!(
        harness.send(cmd(&json!({"type": "windowActivated"}))),
        vec![JobLabel::CalendarPrefill]
    );
    harness.settle();

    // A failed save restores the opt-in and rechecks the surviving state.
    {
        let _restore = Restore(harness.home.clone(), 0o755);
        std::fs::set_permissions(&harness.home, std::fs::Permissions::from_mode(0o555)).unwrap();
        harness.send(cmd(&json!({"type": "toggleCalendar"})));
        assert!(!harness.state.controller().calendar_enabled());
        let output = run_next(&mut harness);
        assert!(harness.state.controller().calendar_enabled(), "restored");
        assert_eq!(labels_of(&output), vec![JobLabel::CalendarPrefill]);
        assert!(harness.state.settings_ui().error.is_some());
    }
    harness.pending.clear();

    // Turning it off for good saves, requests nothing and stays off.
    harness.send(cmd(&json!({"type": "toggleCalendar"})));
    let output = run_next(&mut harness);
    assert!(output.jobs.is_empty());
    assert!(!harness.state.controller().calendar_enabled());
    assert!(harness
        .send(cmd(&json!({"type": "windowActivated"})))
        .is_empty());
}

// --- pairing ----------------------------------------------------------------

fn post_pair_request(port: u16, origin: &str) -> String {
    let body = r#"{"client_name":"lestuds for Chrome"}"#;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect API");
    let request = format!(
        "POST /api/v1/pair/requests HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: {origin}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).expect("write");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read");
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    response
}

fn pairing_harness() -> (Harness, u16) {
    // A free port can be taken by a parallel test between probing and binding;
    // an occupied port shows as an API banner, so retry with a new one.
    for _ in 0..5 {
        let port = free_port();
        let mut harness = harness_with(|home| {
            let mut config = Config::load(home).unwrap();
            config.port = port;
            config.save(home).unwrap();
        });
        let unavailable = harness
            .state
            .view_state()
            .banners
            .iter()
            .any(|banner| banner.text.contains("API unavailable"));
        if !unavailable {
            return (harness, port);
        }
    }
    panic!("no free port for the pairing API");
}

fn wait_for_prompt(harness: &mut Harness) {
    assert!(
        wait_until(
            || {
                harness
                    .state
                    .handle(Event::Tick(Tick::ChangePoll), harness.now);
                harness.state.pairing_ui().visible().is_some()
            },
            Duration::from_secs(5)
        ),
        "the pairing request must surface as a prompt"
    );
}

#[test]
fn pairing_allow_and_deny() {
    let origin_a = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let origin_b = "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let (mut harness, port) = pairing_harness();
    harness.settle();
    // Pairing windows run on the API's wall clock, so decide at the real time.
    harness.now = OffsetDateTime::now_utc();

    // With no prompt, both decisions are inert.
    assert!(harness
        .send(cmd(&json!({"type": "pairingAllow"})))
        .is_empty());
    assert!(harness
        .send(cmd(&json!({"type": "pairingDeny"})))
        .is_empty());

    post_pair_request(port, origin_a);
    wait_for_prompt(&mut harness);
    assert_eq!(
        harness.send(cmd(&json!({"type": "pairingAllow"}))),
        vec![JobLabel::PairingApprove]
    );
    assert!(
        harness
            .send(cmd(&json!({"type": "pairingDeny"})))
            .is_empty(),
        "an allow in flight cannot be overwritten"
    );
    harness.settle();
    assert!(
        harness.state.pairing_ui().visible().is_none(),
        "{:?}",
        harness.state.pairing_ui().notice()
    );
    assert!(Config::load(&harness.home)
        .unwrap()
        .paired_origins
        .iter()
        .any(|origin| origin == origin_a));

    // Deny is synchronous and pairs nothing.
    post_pair_request(port, origin_b);
    wait_for_prompt(&mut harness);
    assert!(harness
        .send(cmd(&json!({"type": "pairingDeny"})))
        .is_empty());
    assert!(harness.state.pairing_ui().visible().is_none());
    assert!(!Config::load(&harness.home)
        .unwrap()
        .paired_origins
        .iter()
        .any(|origin| origin == origin_b));
}

// --- links ------------------------------------------------------------------

#[test]
fn open_link_validates_http_only() {
    let mut harness = plain_harness();
    harness.settle();
    assert!(harness
        .send(cmd(&json!({"type": "openLink", "url": "https://a.test/x"})))
        .is_empty());
    assert_eq!(
        harness.effects,
        vec![Effect::OpenUrl {
            url: "https://a.test/x".to_owned()
        }]
    );
    harness.effects.clear();

    harness.send(cmd(
        &json!({"type": "openLink", "url": "file:///etc/passwd"}),
    ));
    assert!(harness.effects.is_empty());
    assert_eq!(
        harness.state.controller().notice(),
        Some("Only http and https links can be opened externally.")
    );
}

// --- keys, paste and text echo through the public surface ---------------------

fn frame(harness: &mut Harness) -> Value {
    serde_json::to_value(harness.state.view_state()).expect("view state serialises")
}

#[test]
fn review_keys_accept_reject_and_confirm_delete_through_the_key_path() {
    let (mut harness, seed) = review_harness();

    // `a` accepts the selected suggestion; the decision runs as a job.
    harness.send_and_settle(cmd(
        &json!({"type": "selectReview", "target": {"suggestion": id_json(seed.suggestions[0])}}),
    ));
    assert_eq!(
        harness.send(cmd(&json!({"type": "key", "key": "a"}))),
        vec![JobLabel::ReviewDecision]
    );
    harness.settle();
    let review = harness.state.controller().review();
    assert_eq!(review.queue.suggestions.len(), 1);
    assert_eq!(review.notice.as_deref(), Some("Suggestion accepted"));

    // `r` rejects the next one.
    harness.send_and_settle(cmd(
        &json!({"type": "selectReview", "target": {"suggestion": id_json(seed.suggestions[1])}}),
    ));
    assert_eq!(
        harness.send(cmd(&json!({"type": "key", "key": "r"}))),
        vec![JobLabel::ReviewDecision]
    );
    harness.settle();
    assert!(harness
        .state
        .controller()
        .review()
        .queue
        .suggestions
        .is_empty());

    // `d` on the delete verdict arms, then a second `d` decides.
    harness.send_and_settle(cmd(
        &json!({"type": "selectReview", "target": {"verdict": id_json(seed.verdicts[1])}}),
    ));
    assert!(harness
        .send(cmd(&json!({"type": "key", "key": "d"})))
        .is_empty());
    assert!(harness.state.controller().review().confirm_delete);
    assert_eq!(
        harness.send(cmd(&json!({"type": "key", "key": "d"}))),
        vec![JobLabel::ReviewDecision]
    );
    harness.settle();
    let review = harness.state.controller().review();
    assert!(!review.confirm_delete);
    assert!(review
        .queue
        .verdicts
        .iter()
        .all(|row| row.verdict.id != seed.verdicts[1]));
    assert_eq!(review.notice.as_deref(), Some("Verdict applied"));
}

#[test]
fn command_v_in_settings_pastes_into_the_active_command_field_only() {
    let section = Mutex::new(None);
    let mut harness = harness_with(|home| {
        let store = migrated_store(home);
        *section.lock().unwrap() = Some(add_section(&store, "Study"));
    });
    let lane = section.into_inner().unwrap().expect("lane");
    harness.settle();
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "settings"})));
    let field = json!({"type": "command", "section": id_json(lane.id), "kind": "refresh"});
    let input = |harness: &Harness| {
        harness
            .state
            .settings_ui()
            .section_commands
            .input_for(lestuds_desktop::CommandField {
                section: lane.id,
                kind: RunKind::Refresh,
            })
            .map(str::to_owned)
    };

    // No field active: the paste is inert.
    harness.send(cmd(&json!({"type": "paste", "text": "/bin/lost"})));
    assert_eq!(input(&harness).as_deref(), Some(""));

    // ⌘V itself does nothing; the host then sends the clipboard text as `paste`.
    harness.send(cmd(&json!({"type": "beginEdit", "field": field})));
    harness.send(cmd(&json!({
        "type": "key", "key": "v", "modifiers": {"command": true}
    })));
    harness.send(cmd(&json!({"type": "paste", "text": "/bin/echo hi"})));
    assert_eq!(input(&harness).as_deref(), Some("/bin/echo hi"));
    assert!(
        harness.state.controller().url_input().is_empty(),
        "the paste must not leak into the URL field"
    );
}

#[test]
fn port_and_command_text_fields_echo_text_and_revision_end_to_end() {
    let section = Mutex::new(None);
    let mut harness = harness_with(|home| {
        let store = migrated_store(home);
        *section.lock().unwrap() = Some(add_section(&store, "Study"));
    });
    let lane = section.into_inner().unwrap().expect("lane");
    harness.settle();
    harness.send_and_settle(cmd(&json!({"type": "navigate", "view": "settings"})));
    let port = json!({"type": "port"});
    let refresh = json!({"type": "command", "section": id_json(lane.id), "kind": "refresh"});

    harness.send(cmd(&json!({"type": "beginEdit", "field": port})));
    let start = frame(&mut harness)["settings"]["port"]["value"].clone();

    // Typed text that Rust keeps: same revision.
    harness.send(cmd(
        &json!({"type": "setText", "field": port, "text": "879"}),
    ));
    let typed = frame(&mut harness)["settings"]["port"]["value"].clone();
    assert_eq!(typed["text"], "879");
    assert_eq!(typed["revision"], start["revision"]);

    // Text Rust filters: the echo carries Rust's text and a higher revision.
    harness.send(cmd(
        &json!({"type": "setText", "field": port, "text": "8a7 99"}),
    ));
    let filtered = frame(&mut harness)["settings"]["port"]["value"].clone();
    assert_eq!(filtered["text"], "8799");
    assert_eq!(
        filtered["revision"].as_u64().unwrap(),
        start["revision"].as_u64().unwrap() + 1
    );

    // Submit saves the port and settles the field.
    assert_eq!(
        harness.send(cmd(&json!({"type": "submit", "field": port}))),
        vec![JobLabel::Settings]
    );
    harness.settle();
    assert_eq!(
        harness.state.settings_ui().state.as_ref().unwrap().port,
        8799
    );

    // Section command: the same echo, and Submit queues the save.
    harness.send(cmd(&json!({"type": "beginEdit", "field": refresh})));
    harness.send(cmd(
        &json!({"type": "setText", "field": refresh, "text": "/bin/echo go"}),
    ));
    let row = frame(&mut harness)["settings"]["commandRows"][0]["refresh"]["value"].clone();
    assert_eq!(row["text"], "/bin/echo go");
    assert_eq!(
        harness.send(cmd(&json!({"type": "submit", "field": refresh}))),
        vec![JobLabel::SectionCommand]
    );
    harness.settle();
    let row = frame(&mut harness)["settings"]["commandRows"][0]["refresh"]["value"].clone();
    assert_eq!(row["text"], "/bin/echo go");
}
