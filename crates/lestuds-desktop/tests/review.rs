//! Acceptance for the GPUI-free freshness review surface.
//!
//! The tests seed a temporary store directly (the same rules the API uses), then
//! drive the controller and the native background flow the review view calls.

#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration as StdDuration, Instant};

use lestuds_api::{ChangeEvent, ChangeKind, RunTrigger};
use lestuds_core::{
    Item, ItemId, ItemState, Medium, NewItem, Section, SectionId, SectionKind, UuidGen,
};
use lestuds_desktop::{
    background, ChangeInbox, Controller, DesktopError, DesktopService, KeyAction, KeyModifiers,
    ReviewDecision, ReviewTab, RunNotice, RunUpdate, View,
};
use lestuds_store::config::{CommandSpec, Config, Token};
use lestuds_store::{
    NewSuggestion, NewVerdict, RunKind, RunStatus, Store, StoreError, SuggestionId,
    SuggestionStatus, VerdictAction, VerdictGrade, VerdictId,
};
use tempfile::TempDir;
use time::OffsetDateTime;
use tokio::sync::{Mutex, RwLock};

const NOW: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;

fn migrated_store(home: &Path) -> Store {
    let mut store = Store::open(&lestuds_store::paths::database_path(home)).expect("store");
    store.migrate().expect("migrate");
    store
}

fn add_section(store: &Store, name: &str) -> Section {
    store
        .insert_section_with_kind(name, SectionKind::FastMoving, &UuidGen)
        .expect("section")
}

fn suggestion(section: SectionId, url: &str, title: &str) -> NewSuggestion {
    NewSuggestion {
        section_id: section,
        url: url.to_owned(),
        title: title.to_owned(),
        medium: Medium::Article,
        est_minutes: Some(7),
        rationale: format!("why {title} is worth reading"),
        source: Some("test-feed".to_owned()),
    }
}

fn queued_item(store: &Store, section: SectionId, url: &str, title: &str) -> Item {
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(url.to_owned()),
            title: title.to_owned(),
            medium: Medium::Article,
            section_id: Some(section),
            est_minutes: None,
        },
        NOW,
    )
    .expect("item");
    store.insert_item(&item).expect("insert item");
    item
}

fn verdict(item_id: ItemId, action: VerdictAction) -> NewVerdict {
    NewVerdict {
        item_id,
        grade: VerdictGrade::Dated,
        reason: "a newer source exists".to_owned(),
        replacement_url: None,
        proposed_action: action,
    }
}

/// Seed two pending suggestions (oldest first) and two pending verdicts.
fn seeded() -> (
    TempDir,
    Controller,
    Section,
    Vec<SuggestionId>,
    Item,
    Vec<VerdictId>,
) {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path();
    let store = migrated_store(home);
    let section = add_section(&store, "AI");

    let refresh = store
        .create_run(RunKind::Refresh, section.id, NOW)
        .expect("refresh run");
    let first = store
        .insert_suggestions(
            refresh.id,
            &[suggestion(
                section.id,
                "https://example.test/first",
                "First proposal",
            )],
            NOW,
        )
        .expect("first suggestion");
    let second = store
        .insert_suggestions(
            refresh.id,
            &[suggestion(
                section.id,
                "https://example.test/second",
                "Second proposal",
            )],
            NOW + time::Duration::seconds(1),
        )
        .expect("second suggestion");
    store
        .finish_run(refresh.id, RunStatus::Finished, None, 2, NOW)
        .expect("finish refresh");

    let item = queued_item(
        &store,
        section.id,
        "https://example.test/audited",
        "Audited item",
    );
    let audit = store
        .create_run(RunKind::Audit, section.id, NOW)
        .expect("audit run");
    let archived = store
        .insert_verdicts(audit.id, &[verdict(item.id, VerdictAction::Archive)], NOW)
        .expect("archive verdict");
    let deleted = store
        .insert_verdicts(
            audit.id,
            &[verdict(item.id, VerdictAction::Delete)],
            NOW + time::Duration::seconds(1),
        )
        .expect("delete verdict");
    store
        .finish_run(audit.id, RunStatus::Finished, None, 2, NOW)
        .expect("finish audit");

    let controller = Controller::open(home).expect("controller");
    (
        dir,
        controller,
        section,
        vec![first[0].id, second[0].id],
        item,
        vec![archived[0].id, deleted[0].id],
    )
}

fn press(controller: &mut Controller, key: &str) -> KeyAction {
    controller.handle_key(key, false, KeyModifiers::default(), false)
}

fn open_review(controller: &mut Controller) {
    controller.set_view(View::Review);
}

#[test]
fn review_loads_pending_rows_in_store_order_with_display_names() {
    let (_dir, mut controller, section, suggestion_ids, item, verdict_ids) = seeded();

    open_review(&mut controller);
    let state = controller.review();
    assert_eq!(state.tab, ReviewTab::Suggestions);
    assert!(!state.confirm_delete);
    assert_eq!(state.queue.suggestions.len(), 2);
    assert_eq!(state.queue.verdicts.len(), 2);
    assert_eq!(
        state.queue.suggestions[0].suggestion.id, suggestion_ids[0],
        "oldest pending suggestion first"
    );
    assert_eq!(state.queue.suggestions[1].suggestion.id, suggestion_ids[1]);
    assert_eq!(state.queue.suggestions[0].section_name, section.name);
    assert_eq!(
        state.queue.verdicts[0].verdict.id, verdict_ids[0],
        "oldest pending verdict first"
    );
    assert_eq!(state.queue.verdicts[0].item_title, item.title);
    assert_eq!(state.queue.verdicts[0].section_name.as_deref(), Some("AI"));
    assert_eq!(
        controller.review_pending_count(),
        4,
        "nav badge counts both pending tabs"
    );
}

#[test]
fn review_rows_expose_proposal_and_audited_item_links() {
    let (_dir, mut controller, section, _suggestions, _item, _verdicts) = seeded();
    let replacement_item = queued_item(
        controller.store().as_ref(),
        section.id,
        "https://example.test/replacement-target",
        "Replacement target",
    );
    let audit = controller
        .store()
        .create_run(RunKind::Audit, section.id, NOW)
        .expect("audit run");
    let mut finding = verdict(replacement_item.id, VerdictAction::Replace);
    finding.replacement_url = Some("https://example.test/replacement".to_owned());
    let inserted = controller
        .store()
        .insert_verdicts(audit.id, &[finding], NOW)
        .expect("replace verdict");
    controller.refresh(NOW).expect("refresh");
    open_review(&mut controller);

    let state = controller.review();
    assert_eq!(
        state.queue.suggestions[0].suggestion.url, "https://example.test/first",
        "the proposal URL is available to render"
    );
    let row = state
        .queue
        .verdicts
        .iter()
        .find(|row| row.verdict.id == inserted[0].id)
        .expect("replace row");
    assert_eq!(
        row.item_url.as_deref(),
        Some("https://example.test/replacement-target")
    );
    assert_eq!(
        row.verdict.replacement_url.as_deref(),
        Some("https://example.test/replacement")
    );
}

#[test]
fn selection_wraps_within_the_active_tab_and_tab_keys_switch() {
    let (_dir, mut controller, _section, suggestion_ids, _item, verdict_ids) = seeded();
    open_review(&mut controller);
    assert_eq!(
        controller.review().selected_suggestion,
        Some(suggestion_ids[0])
    );
    assert_eq!(controller.review().selected_verdict, None);

    press(&mut controller, "j");
    assert_eq!(
        controller.review().selected_suggestion,
        Some(suggestion_ids[1])
    );
    press(&mut controller, "j");
    assert_eq!(
        controller.review().selected_suggestion,
        Some(suggestion_ids[0]),
        "j wraps at the end"
    );
    press(&mut controller, "k");
    assert_eq!(
        controller.review().selected_suggestion,
        Some(suggestion_ids[1]),
        "k wraps at the start"
    );

    assert_eq!(press(&mut controller, "tab"), KeyAction::None);
    assert_eq!(controller.review().tab, ReviewTab::Verdicts);
    assert_eq!(controller.review().selected_verdict, Some(verdict_ids[0]));

    press(&mut controller, "2");
    assert_eq!(controller.review().tab, ReviewTab::Verdicts);
    press(&mut controller, "1");
    assert_eq!(controller.review().tab, ReviewTab::Suggestions);
    assert_eq!(
        controller.review().selected_suggestion,
        Some(suggestion_ids[1]),
        "each tab keeps its own selection"
    );
}

#[test]
fn accepting_a_suggestion_creates_a_queued_item_and_refreshes_the_queue() {
    let (_dir, mut controller, section, suggestion_ids, _item, _verdicts) = seeded();
    open_review(&mut controller);
    assert_eq!(press(&mut controller, "a"), KeyAction::ReviewAccept);

    controller.accept_review_selected(NOW).expect("accept");

    let state = controller.review();
    assert_eq!(state.queue.suggestions.len(), 1);
    assert_eq!(state.queue.suggestions[0].suggestion.id, suggestion_ids[1]);
    assert_eq!(
        state.selected_suggestion,
        Some(suggestion_ids[1]),
        "selection moves to the successor"
    );
    assert_eq!(state.notice.as_deref(), Some("Suggestion accepted"));

    let items = controller
        .store()
        .list_items(&lestuds_store::ItemFilter::default())
        .expect("items")
        .items;
    let accepted = items
        .iter()
        .find(|item| item.title == "First proposal")
        .expect("accepted item exists");
    assert_eq!(accepted.state, ItemState::Queued);
    assert_eq!(accepted.section_id, Some(section.id));
    assert!(controller
        .bench()
        .bench
        .entries
        .iter()
        .any(|entry| entry.item_id == accepted.id));
    assert!(
        controller.error().is_none(),
        "successful review action clears the banner"
    );
}

#[test]
fn rejecting_a_suggestion_never_inserts_an_item() {
    let (_dir, mut controller, _section, suggestion_ids, _item, _verdicts) = seeded();
    open_review(&mut controller);
    assert_eq!(press(&mut controller, "r"), KeyAction::ReviewReject);

    let before = controller
        .store()
        .list_items(&lestuds_store::ItemFilter::default())
        .expect("items")
        .items
        .len();
    controller.reject_review_selected(NOW).expect("reject");

    let state = controller.review();
    assert_eq!(state.queue.suggestions.len(), 1);
    assert_eq!(state.notice.as_deref(), Some("Suggestion rejected"));
    assert_eq!(
        controller
            .store()
            .list_items(&lestuds_store::ItemFilter::default())
            .expect("items")
            .items
            .len(),
        before
    );
    let rejected = controller
        .store()
        .get_suggestion(suggestion_ids[0])
        .expect("get suggestion")
        .expect("suggestion");
    assert_eq!(rejected.status, SuggestionStatus::Rejected);
}

#[test]
fn accepting_an_archive_verdict_archives_the_item_and_removes_the_row() {
    let (_dir, mut controller, _section, _suggestions, item, verdict_ids) = seeded();
    open_review(&mut controller);
    press(&mut controller, "2");
    assert_eq!(press(&mut controller, "a"), KeyAction::ReviewAccept);

    // Archiving is confirmed like deleting: the first accept only arms.
    controller.accept_review_selected(NOW).expect("arm");
    assert_eq!(controller.review().queue.verdicts.len(), 2);
    controller
        .accept_review_selected(NOW)
        .expect("accept verdict");

    let state = controller.review();
    assert_eq!(state.queue.verdicts.len(), 1);
    assert_eq!(state.queue.verdicts[0].verdict.id, verdict_ids[1]);
    assert_eq!(state.notice.as_deref(), Some("Verdict applied"));
    let stored = controller
        .store()
        .get_item(item.id)
        .expect("get item")
        .expect("item");
    assert_eq!(stored.state, ItemState::Archived);
}

#[test]
fn delete_verdict_requires_the_confirmation_key_twice() {
    let (_dir, mut controller, _section, _suggestions, item, _verdicts) = seeded();
    open_review(&mut controller);
    press(&mut controller, "2");
    assert_eq!(
        controller.review().selected_verdict,
        Some(controller.review().queue.verdicts[0].verdict.id)
    );
    // Select the delete verdict (second row).
    press(&mut controller, "j");
    let delete_id = controller
        .review()
        .selected_verdict
        .expect("delete selected");
    assert_eq!(
        controller
            .review()
            .queue
            .verdicts
            .iter()
            .find(|row| row.verdict.id == delete_id)
            .expect("row")
            .verdict
            .proposed_action,
        VerdictAction::Delete
    );

    assert_eq!(press(&mut controller, "d"), KeyAction::ReviewConfirmDelete);
    controller.confirm_delete_selected(NOW).expect("arm delete");
    assert!(controller.review().confirm_delete);
    assert_eq!(
        controller.review().notice.as_deref(),
        Some("Press d or click Confirm delete again to confirm.")
    );
    assert!(
        controller
            .store()
            .get_item(item.id)
            .expect("item")
            .is_some(),
        "the first d must not delete"
    );

    assert_eq!(press(&mut controller, "d"), KeyAction::ReviewConfirmDelete);
    controller
        .confirm_delete_selected(NOW)
        .expect("confirm delete");
    assert!(!controller.review().confirm_delete);
    assert!(
        controller
            .store()
            .get_item(item.id)
            .expect("item")
            .is_none(),
        "the second d deletes the item"
    );
    assert!(
        controller.review().queue.verdicts.is_empty(),
        "both pending verdicts named the deleted item"
    );
}

#[test]
fn dismiss_keeps_the_item_and_clears_the_verdict() {
    let (_dir, mut controller, _section, _suggestions, item, verdict_ids) = seeded();
    open_review(&mut controller);
    press(&mut controller, "2");
    assert_eq!(press(&mut controller, "r"), KeyAction::ReviewReject);

    controller.reject_review_selected(NOW).expect("dismiss");

    assert_eq!(controller.review().queue.verdicts.len(), 1);
    assert_eq!(
        controller.review().queue.verdicts[0].verdict.id,
        verdict_ids[1]
    );
    assert_eq!(
        controller.review().notice.as_deref(),
        Some("Verdict dismissed")
    );
    let stored = controller
        .store()
        .get_item(item.id)
        .expect("get item")
        .expect("item");
    assert_eq!(stored.state, ItemState::Queued);
}

fn test_run_trigger(home: &Path, store: Arc<Store>, section: SectionId) -> RunTrigger {
    let mut config = Config::load(home).expect("config");
    config.section_commands.insert(
        section.to_string(),
        CommandSpec {
            refresh: vec!["/bin/echo".to_owned(), "refreshed".to_owned()],
            audit: vec!["/usr/bin/false".to_owned()],
        },
    );
    let token = Token::load_or_create(home).expect("token");
    RunTrigger::new(
        store,
        Arc::new(RwLock::new(config)),
        Arc::new(RwLock::new(token)),
        Arc::new(Mutex::new(())),
        "http://127.0.0.1:1".to_owned(),
        StdDuration::from_secs(5),
    )
}

#[test]
fn trigger_runs_show_running_then_finished_with_the_log_tail() {
    let (dir, mut controller, section, _suggestions, _item, _verdicts) = seeded();
    let trigger = test_run_trigger(dir.path(), controller.store(), section.id);
    controller.set_run_trigger(Some(trigger));
    open_review(&mut controller);
    controller.set_review_section(Some(section.id));

    controller.trigger_refresh().expect("trigger refresh");
    match controller.review().run.as_ref().expect("run notice") {
        RunNotice::Running { kind, section, .. } => {
            assert_eq!(*kind, RunKind::Refresh);
            assert_eq!(section, "AI");
        }
        other => panic!("expected running notice, got {other:?}"),
    }
    assert_eq!(
        controller.review().notice.as_deref(),
        None,
        "starting a run clears the previous hint"
    );

    let deadline = Instant::now() + StdDuration::from_secs(5);
    loop {
        controller.refresh_run_notice().expect("poll run");
        if !matches!(controller.review().run, Some(RunNotice::Running { .. })) {
            break;
        }
        assert!(Instant::now() < deadline, "command did not finish in time");
        std::thread::sleep(StdDuration::from_millis(20));
    }

    match controller.review().run.as_ref().expect("run notice") {
        RunNotice::Finished {
            kind,
            section,
            proposals,
            log,
            ..
        } => {
            assert_eq!(*kind, RunKind::Refresh);
            assert_eq!(section, "AI");
            assert_eq!(*proposals, 0);
            assert!(
                log.as_deref().is_some_and(|log| log.contains("refreshed")),
                "log tail: {log:?}"
            );
        }
        other => panic!("expected finished notice, got {other:?}"),
    }
}

#[test]
fn a_failing_trigger_command_shows_a_failed_notice() {
    let (dir, mut controller, section, _suggestions, _item, _verdicts) = seeded();
    let trigger = test_run_trigger(dir.path(), controller.store(), section.id);
    controller.set_run_trigger(Some(trigger));
    open_review(&mut controller);
    controller.set_review_section(Some(section.id));

    controller.trigger_audit().expect("trigger audit");
    let deadline = Instant::now() + StdDuration::from_secs(5);
    loop {
        controller.refresh_run_notice().expect("poll run");
        if !matches!(controller.review().run, Some(RunNotice::Running { .. })) {
            break;
        }
        assert!(Instant::now() < deadline, "command did not finish in time");
        std::thread::sleep(StdDuration::from_millis(20));
    }
    match controller.review().run.as_ref().expect("run notice") {
        RunNotice::Failed { kind, log, .. } => {
            assert_eq!(*kind, RunKind::Audit);
            assert!(
                log.as_deref()
                    .is_some_and(|log| log.contains("exited with")),
                "failure log tail: {log:?}"
            );
        }
        other => panic!("expected failed notice, got {other:?}"),
    }
}

#[test]
fn empty_queue_and_missing_trigger_are_safe() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut controller = Controller::open(dir.path()).expect("controller");
    open_review(&mut controller);
    assert!(controller.review().queue.suggestions.is_empty());
    assert!(controller.review().queue.verdicts.is_empty());
    assert_eq!(controller.review().selected_suggestion, None);
    assert_eq!(controller.review().selected_verdict, None);

    // Every review action is a no-op without rows.
    controller
        .accept_review_selected(NOW)
        .expect("no-op accept");
    controller
        .reject_review_selected(NOW)
        .expect("no-op reject");
    controller
        .confirm_delete_selected(NOW)
        .expect("no-op delete");

    // Without a hosted API there is nothing to trigger.
    let error = controller.trigger_refresh().expect_err("no trigger");
    assert!(matches!(
        error,
        DesktopError::RunTriggerUnavailable | DesktopError::NoSection
    ));
    assert!(controller.error().is_some());
}

#[test]
fn review_keyboard_routes_and_editable_focus_is_unchanged() {
    let (_dir, mut controller, _section, _suggestions, _item, _verdicts) = seeded();
    open_review(&mut controller);

    assert_eq!(press(&mut controller, "a"), KeyAction::ReviewAccept);
    assert_eq!(press(&mut controller, "r"), KeyAction::ReviewReject);
    assert_eq!(press(&mut controller, "d"), KeyAction::ReviewConfirmDelete);
    assert_eq!(press(&mut controller, "j"), KeyAction::None);
    assert_eq!(press(&mut controller, "k"), KeyAction::None);
    assert_eq!(press(&mut controller, "escape"), KeyAction::None);
    assert_eq!(controller.view(), View::Bench);

    // Settings still owns Escape; Review owns its own keys.
    open_review(&mut controller);
    assert_eq!(press(&mut controller, "d"), KeyAction::ReviewConfirmDelete);

    // Editable focus keeps pre-empting review shortcuts.
    controller.begin_url_edit();
    assert_eq!(
        controller.handle_key("a", true, KeyModifiers::default(), false),
        KeyAction::None
    );
    assert_eq!(controller.url_input(), "a");
    assert!(controller.url_editing());
    controller.cancel_url_edit();

    // Modified shortcuts are inert and do not start a review decision.
    let modified = KeyModifiers {
        command: true,
        control: false,
        alt: false,
        shift: false,
    };
    assert_eq!(
        controller.handle_key("a", false, modified, false),
        KeyAction::None
    );
    assert_eq!(
        controller.handle_key("d", false, modified, false),
        KeyAction::None
    );
    assert!(controller.error().is_none());
    assert!(controller.prepare_review_accept().is_some());
}

#[test]
fn background_review_decision_applies_a_fresh_snapshot() {
    let (_dir, mut controller, _section, suggestion_ids, _item, _verdicts) = seeded();
    open_review(&mut controller);
    let ticket = controller
        .prepare_review_accept()
        .expect("decision for the selected suggestion");
    let service = DesktopService::open(controller.home()).expect("service");
    let refresh = background::review_decision(&service, ticket.decision, &controller.moment(), NOW)
        .expect("background accept");

    controller
        .apply_review_decision_result(ticket, Ok(refresh))
        .expect("apply decision");
    assert_eq!(controller.review().queue.suggestions.len(), 1);
    assert_eq!(
        controller.review().queue.suggestions[0].suggestion.id,
        suggestion_ids[1]
    );
    assert_eq!(
        controller.review().notice.as_deref(),
        Some("Suggestion accepted")
    );
}

#[test]
fn section_filter_limits_rows_and_scopes_the_trigger_target() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path();
    let store = migrated_store(home);
    let ai = add_section(&store, "AI");
    let systems = add_section(&store, "Systems");
    let run = store.create_run(RunKind::Refresh, ai.id, NOW).expect("run");
    store
        .insert_suggestions(
            run.id,
            &[suggestion(ai.id, "https://example.test/ai", "AI proposal")],
            NOW,
        )
        .expect("ai suggestion");
    let systems_run = store
        .create_run(RunKind::Refresh, systems.id, NOW)
        .expect("systems run");
    store
        .insert_suggestions(
            systems_run.id,
            &[suggestion(
                systems.id,
                "https://example.test/systems",
                "Systems proposal",
            )],
            NOW + time::Duration::seconds(1),
        )
        .expect("systems suggestion");

    let mut controller = Controller::open(home).expect("controller");
    open_review(&mut controller);
    assert_eq!(controller.review().queue.suggestions.len(), 2);
    assert_eq!(controller.review_total_pending_count(), 2);
    assert_eq!(controller.review_pending_count(), 2);

    controller.set_review_section(Some(systems.id));
    let rows = controller.review_suggestions();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].section_name, "Systems");
    assert_eq!(
        controller.review_section().map(|section| section.id),
        Some(systems.id)
    );
    assert_eq!(
        controller.review_suggestion_count(),
        1,
        "tab count follows the lane filter"
    );
    assert_eq!(controller.review_verdict_count(), 0);
    assert_eq!(controller.review_pending_count(), 1);
    assert_eq!(
        controller.review_total_pending_count(),
        2,
        "nav total stays global but is separately named"
    );

    controller.set_review_section(None);
    assert_eq!(controller.review_suggestions().len(), 2);
    assert_eq!(controller.review_suggestion_count(), 2);
}

#[test]
fn a_pre_decision_refresh_cannot_restore_a_decided_row() {
    let (_dir, mut controller, _section, _suggestions, _item, _verdicts) = seeded();
    open_review(&mut controller);
    let service = DesktopService::open(controller.home()).expect("service");
    let stale = background::collect(&service, &controller.moment(), NOW).expect("stale snapshot");
    assert_eq!(stale.reviews.suggestions.len(), 2);

    let refresh_generation = controller.begin_refresh();
    let ticket = controller.prepare_review_accept().expect("decision");
    let refresh = background::review_decision(&service, ticket.decision, &controller.moment(), NOW)
        .expect("accept");
    controller
        .apply_review_decision_result(ticket, Ok(refresh))
        .expect("apply");

    assert_eq!(controller.review().queue.suggestions.len(), 1);
    assert!(
        !controller.apply_refresh_generation(refresh_generation, stale),
        "the refresh that began before the decision is retired"
    );
    assert_eq!(
        controller.review().queue.suggestions.len(),
        1,
        "a pre-decision refresh cannot restore the accepted row"
    );
}

#[test]
fn review_decisions_are_single_flight_and_apply_in_order() {
    let (_dir, mut controller, _section, suggestion_ids, _item, _verdicts) = seeded();
    open_review(&mut controller);
    let first = controller.prepare_review_accept().expect("first decision");
    assert!(
        controller.prepare_review_accept().is_none(),
        "a second decision cannot start while the first is in flight"
    );
    assert_eq!(controller.review().queue.suggestions.len(), 2);

    let service = DesktopService::open(controller.home()).expect("service");
    let refresh = background::review_decision(&service, first.decision, &controller.moment(), NOW)
        .expect("first accept");
    controller
        .apply_review_decision_result(first, Ok(refresh))
        .expect("apply first");

    let second = controller
        .prepare_review_accept()
        .expect("the next decision starts after the first applies");
    assert_eq!(
        second.decision,
        ReviewDecision::AcceptSuggestion(suggestion_ids[1])
    );
}

#[test]
fn a_duplicate_decision_result_is_a_silent_no_op() {
    let (_dir, mut controller, _section, suggestion_ids, _item, _verdicts) = seeded();
    open_review(&mut controller);
    let ticket = controller.prepare_review_accept().expect("decision");
    let service = DesktopService::open(controller.home()).expect("service");
    let refresh = background::review_decision(&service, ticket.decision, &controller.moment(), NOW)
        .expect("accept");
    controller
        .apply_review_decision_result(ticket, Ok(refresh))
        .expect("apply");

    assert!(controller
        .apply_review_decision_result(ticket, Err(DesktopError::Store(StoreError::NotFound)))
        .is_ok());
    assert!(
        controller.error().is_none(),
        "a duplicate result must not raise an error banner"
    );
    assert_eq!(controller.review().queue.suggestions.len(), 1);
    assert_eq!(
        controller.review().queue.suggestions[0].suggestion.id,
        suggestion_ids[1]
    );
}

#[test]
fn delete_confirmation_is_bound_to_the_armed_verdict() {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = dir.path();
    let store = migrated_store(home);
    let section = add_section(&store, "AI");
    let first_item = queued_item(&store, section.id, "https://example.test/one", "One");
    let second_item = queued_item(&store, section.id, "https://example.test/two", "Two");
    let audit = store
        .create_run(RunKind::Audit, section.id, NOW)
        .expect("audit");
    let first = store
        .insert_verdicts(
            audit.id,
            &[verdict(first_item.id, VerdictAction::Delete)],
            NOW,
        )
        .expect("first verdict");
    let second = store
        .insert_verdicts(
            audit.id,
            &[verdict(second_item.id, VerdictAction::Delete)],
            NOW + time::Duration::seconds(1),
        )
        .expect("second verdict");
    store
        .finish_run(audit.id, RunStatus::Finished, None, 2, NOW)
        .expect("finish");

    let mut controller = Controller::open(home).expect("controller");
    open_review(&mut controller);
    press(&mut controller, "2");
    assert_eq!(controller.review().selected_verdict, Some(first[0].id));
    assert!(controller.prepare_review_delete().is_none());
    assert!(controller.review().confirm_delete);
    assert_eq!(controller.review().confirm_delete_for, Some(first[0].id));

    // The armed row is decided elsewhere and disappears before the user presses d.
    controller
        .store()
        .accept_verdict(first[0].id, true, NOW)
        .expect("decide externally");
    controller.refresh(NOW).expect("refresh");
    assert_eq!(controller.review().selected_verdict, Some(second[0].id));
    assert!(
        !controller.review().confirm_delete,
        "refresh clears a confirmation for a row that is gone"
    );
    assert_eq!(controller.review().confirm_delete_for, None);

    // The different verdict needs its own first press.
    assert!(controller.prepare_review_delete().is_none());
    assert!(
        controller
            .store()
            .get_item(second_item.id)
            .expect("item")
            .is_some(),
        "a different verdict must not be deletable with one press"
    );
    assert_eq!(controller.review().confirm_delete_for, Some(second[0].id));
}

#[test]
fn accept_button_confirms_a_delete_verdict_with_a_second_press() {
    let (_dir, mut controller, _section, _suggestions, item, _verdicts) = seeded();
    open_review(&mut controller);
    press(&mut controller, "2");
    press(&mut controller, "j");
    let delete_id = controller
        .review()
        .selected_verdict
        .expect("delete selected");

    assert!(
        controller.prepare_review_accept().is_none(),
        "the Accept button arms instead of deleting"
    );
    assert_eq!(controller.review().confirm_delete_for, Some(delete_id));
    assert!(controller
        .store()
        .get_item(item.id)
        .expect("item")
        .is_some());

    let ticket = controller
        .prepare_review_accept()
        .expect("the second Accept press confirms");
    assert_eq!(
        ticket.decision,
        ReviewDecision::AcceptVerdict {
            id: delete_id,
            confirm_delete: true,
        }
    );
    let service = DesktopService::open(controller.home()).expect("service");
    let refresh = background::review_decision(&service, ticket.decision, &controller.moment(), NOW)
        .expect("delete");
    controller
        .apply_review_decision_result(ticket, Ok(refresh))
        .expect("apply delete");
    assert!(controller
        .store()
        .get_item(item.id)
        .expect("item")
        .is_none());
}

#[test]
fn clicking_accept_then_confirm_delete_completes_the_delete() {
    let (_dir, mut controller, _section, _suggestions, item, _verdicts) = seeded();
    open_review(&mut controller);
    press(&mut controller, "2");
    press(&mut controller, "j");
    let delete_id = controller
        .review()
        .selected_verdict
        .expect("delete selected");

    // The native row's Accept button selects the row before asking the
    // controller to decide. Selecting the already-selected row must not disarm
    // the confirmation the first click armed.
    controller.select_verdict(delete_id);
    assert!(controller.prepare_review_accept().is_none());
    assert_eq!(controller.review().confirm_delete_for, Some(delete_id));

    // The same button now reads "Confirm delete"; its listener selects the row
    // again before deciding, which used to clear the confirmation forever.
    controller.select_verdict(delete_id);
    assert_eq!(
        controller.review().confirm_delete_for,
        Some(delete_id),
        "re-selecting the armed row preserves the confirmation"
    );
    let ticket = controller
        .prepare_review_accept()
        .expect("Confirm delete applies the decision");
    assert_eq!(
        ticket.decision,
        ReviewDecision::AcceptVerdict {
            id: delete_id,
            confirm_delete: true,
        }
    );
    let service = DesktopService::open(controller.home()).expect("service");
    let refresh = background::review_decision(&service, ticket.decision, &controller.moment(), NOW)
        .expect("delete");
    controller
        .apply_review_decision_result(ticket, Ok(refresh))
        .expect("apply delete");
    assert!(controller
        .store()
        .get_item(item.id)
        .expect("item")
        .is_none());
}

#[test]
fn a_review_proposal_event_refreshes_the_queue() {
    let (_dir, mut controller, section, _suggestion_ids, _item, _verdicts) = seeded();
    open_review(&mut controller);
    let (events, receiver) = tokio::sync::broadcast::channel(8);
    let inbox = ChangeInbox::spawn(receiver).expect("change inbox");

    let run = controller
        .store()
        .create_run(RunKind::Refresh, section.id, NOW)
        .expect("refresh run");
    let added = controller
        .store()
        .insert_suggestions(
            run.id,
            &[suggestion(
                section.id,
                "https://example.test/proposed-event",
                "Proposed event",
            )],
            NOW,
        )
        .expect("proposal");

    events
        .send(ChangeEvent::new(ChangeKind::ReviewProposed).for_section(section.id))
        .expect("send proposal change");

    let deadline = Instant::now() + StdDuration::from_secs(2);
    while !inbox.has_pending() {
        assert!(Instant::now() < deadline, "event was not forwarded");
        std::thread::sleep(StdDuration::from_millis(10));
    }
    assert!(controller.consume_change_refresh(&inbox));
    controller.refresh(NOW).expect("refresh");
    assert_eq!(controller.review().queue.suggestions.len(), 3);
    assert!(controller
        .review()
        .queue
        .suggestions
        .iter()
        .any(|row| row.suggestion.id == added[0].id));
}

#[test]
fn a_change_event_refresh_updates_the_review_queue() {
    let (_dir, mut controller, _section, suggestion_ids, _item, _verdicts) = seeded();
    open_review(&mut controller);
    let (events, receiver) = tokio::sync::broadcast::channel(8);
    let inbox = ChangeInbox::spawn(receiver).expect("change inbox");

    let service = DesktopService::open(controller.home()).expect("service");
    service
        .reject_suggestion(suggestion_ids[0])
        .expect("external reject");
    events
        .send(ChangeEvent::new(ChangeKind::ReviewDecided))
        .expect("send change");

    let deadline = Instant::now() + StdDuration::from_secs(2);
    while !inbox.has_pending() {
        assert!(Instant::now() < deadline, "change event was not forwarded");
        std::thread::sleep(StdDuration::from_millis(10));
    }
    assert!(controller.consume_change_refresh(&inbox));
    controller.refresh(NOW).expect("refresh");
    assert_eq!(controller.review().queue.suggestions.len(), 1);
    assert_eq!(
        controller.review().queue.suggestions[0].suggestion.id,
        suggestion_ids[1]
    );
}

#[test]
fn a_rejected_decision_surfaces_an_error_and_keeps_the_queue() {
    let (_dir, mut controller, _section, suggestion_ids, _item, _verdicts) = seeded();
    open_review(&mut controller);
    let ticket = controller.prepare_review_accept().expect("decision");
    let service = DesktopService::open(controller.home()).expect("service");
    service
        .reject_suggestion(suggestion_ids[0])
        .expect("decide elsewhere first");
    let result = background::review_decision(&service, ticket.decision, &controller.moment(), NOW);

    let error = controller
        .apply_review_decision_result(ticket, result)
        .expect_err("stale decision fails");
    assert!(matches!(error, DesktopError::Store(_)));
    assert!(
        controller.error().is_some(),
        "the failure is visible in the error banner"
    );
    assert_eq!(
        controller.review().queue.suggestions.len(),
        2,
        "a failed decision leaves the last good queue in place"
    );
    assert_eq!(controller.review().notice, None);
}

#[test]
fn an_unavailable_trigger_sets_the_run_error_notice() {
    let (_dir, mut controller, section, _suggestions, _item, _verdicts) = seeded();
    open_review(&mut controller);
    controller.set_run_trigger(None);
    controller.set_review_section(Some(section.id));

    let error = controller.trigger_refresh().expect_err("no trigger");
    assert!(matches!(error, DesktopError::RunTriggerUnavailable));
    match controller.review().run.as_ref().expect("run notice") {
        RunNotice::Error { kind, message } => {
            assert_eq!(*kind, RunKind::Refresh);
            assert!(message.contains("unavailable"), "{message}");
        }
        other => panic!("expected run error, got {other:?}"),
    }
    assert!(controller.error().is_some());
}

#[test]
fn the_run_poll_deadline_marks_the_notice_failed() {
    let (dir, mut controller, section, _suggestions, _item, _verdicts) = seeded();
    let trigger = test_run_trigger(dir.path(), controller.store(), section.id);
    controller.set_run_trigger(Some(trigger));
    open_review(&mut controller);
    controller.set_review_section(Some(section.id));
    controller.trigger_refresh().expect("trigger");
    let run_id = match controller.review().run.as_ref().expect("run notice") {
        RunNotice::Running { run_id, .. } => *run_id,
        other => panic!("expected running notice, got {other:?}"),
    };
    controller.expire_run_notice(run_id);

    match controller.review().run.as_ref().expect("run notice") {
        RunNotice::Failed { log, .. } => {
            assert!(
                log.as_deref().is_some_and(|log| log.contains("polling")),
                "timeout log: {log:?}"
            );
        }
        other => panic!("expected failed notice, got {other:?}"),
    }
}

#[test]
fn a_stale_expiry_does_not_fail_the_newer_run() {
    let (dir, mut controller, section, _suggestions, _item, _verdicts) = seeded();
    let trigger = test_run_trigger(dir.path(), controller.store(), section.id);
    controller.set_run_trigger(Some(trigger));
    open_review(&mut controller);
    controller.set_review_section(Some(section.id));

    controller.trigger_refresh().expect("refresh");
    let refresh_id = match controller.review().run.as_ref().expect("notice") {
        RunNotice::Running { run_id, .. } => *run_id,
        other => panic!("expected running refresh, got {other:?}"),
    };
    controller.trigger_audit().expect("audit");
    let audit_id = match controller.review().run.as_ref().expect("notice") {
        RunNotice::Running { run_id, .. } => *run_id,
        other => panic!("expected running audit, got {other:?}"),
    };

    controller.expire_run_notice(refresh_id);
    match controller.review().run.as_ref().expect("notice") {
        RunNotice::Running { run_id, .. } => assert_eq!(
            *run_id, audit_id,
            "an expired older run must not replace the newer notice"
        ),
        other => panic!("stale expiry changed the notice: {other:?}"),
    }
}

#[test]
fn a_failed_poll_clears_the_running_notice() {
    let (dir, mut controller, section, _suggestions, _item, _verdicts) = seeded();
    let trigger = test_run_trigger(dir.path(), controller.store(), section.id);
    controller.set_run_trigger(Some(trigger));
    open_review(&mut controller);
    controller.set_review_section(Some(section.id));

    controller.trigger_refresh().expect("refresh");
    let run_id = match controller.review().run.as_ref().expect("notice") {
        RunNotice::Running { run_id, .. } => *run_id,
        other => panic!("expected running refresh, got {other:?}"),
    };
    controller.abandon_run_notice(run_id);
    assert!(
        controller.review().run.is_none(),
        "a poll that cannot read the run clears the stale notice"
    );
}

#[test]
fn an_old_run_update_is_stale_and_does_not_replace_the_notice() {
    let (dir, mut controller, section, _suggestions, _item, _verdicts) = seeded();
    let trigger = test_run_trigger(dir.path(), controller.store(), section.id);
    controller.set_run_trigger(Some(trigger));
    open_review(&mut controller);
    controller.set_review_section(Some(section.id));

    controller.trigger_refresh().expect("refresh");
    let refresh_id = match controller.review().run.as_ref().expect("notice") {
        RunNotice::Running { run_id, .. } => *run_id,
        other => panic!("expected running, got {other:?}"),
    };
    let refresh_run = controller
        .store()
        .get_run(refresh_id)
        .expect("run")
        .expect("refresh run");
    controller.trigger_audit().expect("audit");
    let audit_id = match controller.review().run.as_ref().expect("notice") {
        RunNotice::Running { run_id, .. } => *run_id,
        other => panic!("expected running audit, got {other:?}"),
    };

    assert_eq!(controller.apply_run_update(&refresh_run), RunUpdate::Stale);
    match controller.review().run.as_ref().expect("notice") {
        RunNotice::Running { run_id, .. } => assert_eq!(*run_id, audit_id),
        other => panic!("stale update must not replace the audit notice: {other:?}"),
    }
}

#[test]
fn run_trigger_redacts_the_live_token_from_rendered_logs() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Arc::new(migrated_store(dir.path()));
    let token = Token::load_or_create(dir.path()).expect("token");
    let exposed = token.expose().to_owned();
    let trigger = RunTrigger::new(
        store,
        Arc::new(RwLock::new(Config::default())),
        Arc::new(RwLock::new(token)),
        Arc::new(Mutex::new(())),
        "http://127.0.0.1:1".to_owned(),
        StdDuration::from_secs(5),
    );
    let redacted = trigger.redact(&format!("before {exposed} after"));
    assert!(!redacted.contains(&exposed));
    assert!(redacted.contains("[redacted]"), "{redacted}");
}

#[test]
fn accepting_an_archive_verdict_asks_for_confirmation_first() {
    let (_dir, mut controller, _section, _suggestions, _item, _verdicts) = seeded();
    open_review(&mut controller);
    press(&mut controller, "2");
    let archive_id = controller
        .review()
        .selected_verdict
        .expect("archive verdict selected first");

    // The button path and the `a` key share one gate: the first press only arms.
    controller.select_verdict(archive_id);
    assert!(controller.prepare_review_accept().is_none());
    assert_eq!(controller.review().confirm_delete_for, Some(archive_id));
    assert_eq!(
        controller.review().notice.as_deref(),
        Some("Press a or click Confirm archive again to confirm.")
    );

    controller.select_verdict(archive_id);
    let ticket = controller
        .prepare_review_accept()
        .expect("the second press applies the decision");
    assert_eq!(
        ticket.decision,
        ReviewDecision::AcceptVerdict {
            id: archive_id,
            confirm_delete: false,
        }
    );
}
