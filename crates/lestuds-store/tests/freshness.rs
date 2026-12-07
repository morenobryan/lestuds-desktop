//! Integration tests for M4 freshness: runs, suggestions, verdicts and reviews.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::{Arc, Barrier};
use std::thread;

use lestuds_core::{Item, ItemId, ItemState, Medium, NewItem, SectionId, SectionKind, UuidGen};
use lestuds_store::{
    ItemFilter, NewSuggestion, NewVerdict, ReviewFilter, RunKind, RunStatus, Store, StoreError,
    SuggestionStatus, VerdictAction, VerdictGrade, VerdictStatus, LOG_EXCERPT_LIMIT,
    SUGGESTIONS_PER_SECTION, SUGGESTION_RATIONALE_LIMIT, SUGGESTION_SOURCE_LIMIT,
    SUGGESTION_TITLE_LIMIT, VERDICTS_PER_SECTION, VERDICT_REASON_LIMIT,
};
use rusqlite::Connection;
use time::OffsetDateTime;

fn migrated_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&dir.path().join("t.db")).expect("open");
    store.migrate().expect("migrate");
    (dir, store)
}

fn ts(secs: i64) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(secs).expect("timestamp")
}

fn add_section(store: &Store, name: &str) -> SectionId {
    store
        .insert_section_with_kind(name, SectionKind::Evergreen, &UuidGen)
        .expect("section")
        .id
}

fn refresh_run(store: &Store, section: SectionId, now: OffsetDateTime) -> lestuds_store::Run {
    store
        .create_run(RunKind::Refresh, section, now)
        .expect("refresh run")
}

fn audit_run(store: &Store, section: SectionId, now: OffsetDateTime) -> lestuds_store::Run {
    store
        .create_run(RunKind::Audit, section, now)
        .expect("audit run")
}

fn suggestion(section: SectionId, url: &str, title: &str) -> NewSuggestion {
    NewSuggestion {
        section_id: section,
        url: url.to_string(),
        title: title.to_string(),
        medium: Medium::Article,
        est_minutes: Some(7),
        rationale: "worth reading".to_string(),
        source: Some("test".to_string()),
    }
}

/// Insert an item that already belongs to a section, the way the bench holds it.
fn queued_item(store: &Store, section: SectionId, url: &str, title: &str) -> Item {
    let now = ts(1_700_000_000);
    let item = Item::new(
        ItemId::new(),
        NewItem {
            url: Some(url.to_string()),
            title: title.to_string(),
            medium: Medium::Article,
            section_id: Some(section),
            est_minutes: None,
        },
        now,
    )
    .expect("item");
    store.insert_item(&item).expect("insert item");
    item
}

fn verdict(item_id: ItemId, action: VerdictAction, replacement: Option<&str>) -> NewVerdict {
    NewVerdict {
        item_id,
        grade: VerdictGrade::Dated,
        reason: "newer source exists".to_string(),
        replacement_url: replacement.map(str::to_string),
        proposed_action: action,
    }
}

#[test]
fn migration_reaches_the_latest_version_and_is_idempotent() {
    let (dir, mut store) = migrated_store();
    assert_eq!(store.schema_version().expect("version"), 5);
    store.migrate().expect("second migrate");
    assert_eq!(store.schema_version().expect("version"), 5);

    for table in ["runs", "suggestions", "verdicts"] {
        let found: i64 = store
            .with_reader(|conn| {
                conn.query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [table],
                    |row| row.get(0),
                )
            })
            .expect("schema query");
        assert_eq!(found, 1, "{table} exists");
    }

    // The schema enforces its status domains even for direct SQL.
    let conn = Connection::open(dir.path().join("t.db")).expect("direct connection");
    let section = add_section(&store, "Schema");
    let bad_kind = conn.execute(
        "INSERT INTO runs (id, kind, section_id, status, started_at, proposal_count) \
         VALUES ('r1', 'churn', ?1, 'running', '2024-01-01T00:00:00.000000000Z', 0)",
        [section.to_string()],
    );
    assert!(bad_kind.is_err(), "unknown run kind is rejected");
    let bad_status = conn.execute(
        "INSERT INTO runs (id, kind, section_id, status, started_at, proposal_count) \
         VALUES ('r2', 'refresh', ?1, 'stuck', '2024-01-01T00:00:00.000000000Z', 0)",
        [section.to_string()],
    );
    assert!(bad_status.is_err(), "unknown run status is rejected");
}

#[test]
fn schema_checks_reject_invalid_freshness_values() {
    let (dir, store) = migrated_store();
    let section = add_section(&store, "Schema");
    let refresh = refresh_run(&store, section, ts(100));
    let audit = audit_run(&store, section, ts(101));
    let item = queued_item(&store, section, "https://a.test/item", "Item");
    let conn = Connection::open(dir.path().join("t.db")).expect("direct connection");
    let created = "2024-01-01T00:00:00.000000000Z";

    let suggestion_sql = "INSERT INTO suggestions (id, run_id, section_id, url, url_key, title, \
         medium, est_minutes, rationale, source, status, existing_item_id, created_at) \
         VALUES (?1, ?2, ?3, 'https://a.test/x', 'https://a.test/x', 'Title', ?4, NULL, \
                 'Rationale', NULL, ?5, NULL, ?6)";

    let bad_status = conn.execute(
        suggestion_sql,
        rusqlite::params![
            "s1",
            refresh.id.to_string(),
            section.to_string(),
            "article",
            "maybe",
            created
        ],
    );
    assert!(bad_status.is_err(), "unknown suggestion status is rejected");

    let bad_medium = conn.execute(
        suggestion_sql,
        rusqlite::params![
            "s2",
            refresh.id.to_string(),
            section.to_string(),
            "podcast",
            "pending",
            created
        ],
    );
    assert!(bad_medium.is_err(), "unknown suggestion medium is rejected");

    let verdict_sql = "INSERT INTO verdicts (id, run_id, item_id, grade, reason, replacement_url, \
         proposed_action, status, created_at) \
         VALUES (?1, ?2, ?3, ?4, 'Reason', NULL, ?5, ?6, ?7)";

    let bad_grade = conn.execute(
        verdict_sql,
        rusqlite::params![
            "v1",
            audit.id.to_string(),
            item.id.to_string(),
            "stale",
            "none",
            "pending",
            created
        ],
    );
    assert!(bad_grade.is_err(), "unknown verdict grade is rejected");

    let bad_action = conn.execute(
        verdict_sql,
        rusqlite::params![
            "v2",
            audit.id.to_string(),
            item.id.to_string(),
            "dated",
            "purge",
            "pending",
            created
        ],
    );
    assert!(bad_action.is_err(), "unknown verdict action is rejected");

    let bad_verdict_status = conn.execute(
        verdict_sql,
        rusqlite::params![
            "v3",
            audit.id.to_string(),
            item.id.to_string(),
            "dated",
            "none",
            "queued",
            created
        ],
    );
    assert!(
        bad_verdict_status.is_err(),
        "unknown verdict status is rejected"
    );
}

#[test]
fn create_finish_get_and_list_runs() {
    let (_dir, store) = migrated_store();
    let first_section = add_section(&store, "First");
    let second_section = add_section(&store, "Second");

    let first = refresh_run(&store, first_section, ts(100));
    assert_eq!(first.kind, RunKind::Refresh);
    assert_eq!(first.status, RunStatus::Running);
    assert_eq!(first.section_id, first_section);
    assert_eq!(first.started_at, ts(100));
    assert_eq!(first.finished_at, None);
    assert_eq!(first.log_excerpt, None);
    assert_eq!(first.proposal_count, 0);

    let second = audit_run(&store, second_section, ts(200));
    let third = refresh_run(&store, second_section, ts(300));

    assert_eq!(store.get_run(first.id).expect("get"), Some(first.clone()));
    assert_eq!(
        store.get_run(lestuds_store::RunId::new()).expect("missing"),
        None
    );

    let all = store.list_runs(None, None).expect("all runs");
    assert_eq!(
        all.iter().map(|run| run.id).collect::<Vec<_>>(),
        vec![third.id, second.id, first.id]
    );

    let refreshes = store
        .list_runs(Some(RunKind::Refresh), None)
        .expect("refreshes");
    assert_eq!(
        refreshes.iter().map(|run| run.id).collect::<Vec<_>>(),
        vec![third.id, first.id]
    );

    let second_section_runs = store
        .list_runs(None, Some(second_section))
        .expect("section runs");
    assert_eq!(
        second_section_runs
            .iter()
            .map(|run| run.id)
            .collect::<Vec<_>>(),
        vec![third.id, second.id]
    );

    let finished = store
        .finish_run(first.id, RunStatus::Finished, Some("last 8kb"), 4, ts(150))
        .expect("finish");
    assert_eq!(finished.status, RunStatus::Finished);
    assert_eq!(finished.finished_at, Some(ts(150)));
    assert_eq!(finished.log_excerpt.as_deref(), Some("last 8kb"));
    assert_eq!(finished.proposal_count, 4);

    assert!(matches!(
        store
            .finish_run(first.id, RunStatus::Failed, None, 0, ts(160))
            .expect_err("already finished"),
        StoreError::RunNotRunning
    ));
    assert!(matches!(
        store
            .finish_run(third.id, RunStatus::Running, None, 0, ts(310))
            .expect_err("invalid terminal status"),
        StoreError::InvalidRunStatus(_)
    ));

    let long_log = format!("{}TAIL", "x".repeat(LOG_EXCERPT_LIMIT));
    let failed = store
        .finish_run(second.id, RunStatus::Failed, Some(&long_log), 0, ts(250))
        .expect("failed run");
    assert_eq!(failed.status, RunStatus::Failed);
    assert_eq!(failed.finished_at, Some(ts(250)));
    let excerpt = failed.log_excerpt.expect("log excerpt");
    assert_eq!(excerpt.len(), LOG_EXCERPT_LIMIT);
    assert!(excerpt.ends_with("TAIL"));
}

#[test]
fn review_decisions_are_allowed_after_the_run_finishes() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let item = queued_item(&store, section, "https://a.test/audit", "Audit item");

    let refresh = refresh_run(&store, section, ts(100));
    let suggestions = store
        .insert_suggestions(
            refresh.id,
            &[
                suggestion(section, "https://a.test/accept", "Accept me"),
                suggestion(section, "https://a.test/reject", "Reject me"),
            ],
            ts(101),
        )
        .expect("suggestions");
    let audit = audit_run(&store, section, ts(200));
    let verdicts = store
        .insert_verdicts(
            audit.id,
            &[
                verdict(item.id, VerdictAction::Archive, None),
                verdict(item.id, VerdictAction::None, None),
            ],
            ts(201),
        )
        .expect("verdicts");

    store
        .finish_run(refresh.id, RunStatus::Finished, None, 2, ts(300))
        .expect("finish refresh");
    store
        .finish_run(audit.id, RunStatus::Finished, None, 2, ts(301))
        .expect("finish audit");

    // Decisions remain available after the producer run has finished.
    store
        .accept_suggestion(suggestions[0].id, ts(400))
        .expect("accept after finish");
    store
        .reject_suggestion(suggestions[1].id)
        .expect("reject after finish");
    store
        .accept_verdict(verdicts[0].id, false, ts(401))
        .expect("accept verdict after finish");
    store
        .dismiss_verdict(verdicts[1].id)
        .expect("dismiss after finish");

    assert_eq!(
        store
            .get_suggestion(suggestions[0].id)
            .expect("get suggestion")
            .expect("suggestion")
            .status,
        SuggestionStatus::Accepted
    );
    assert_eq!(
        store
            .get_suggestion(suggestions[1].id)
            .expect("get suggestion")
            .expect("suggestion")
            .status,
        SuggestionStatus::Rejected
    );
    assert_eq!(
        store
            .get_verdict(verdicts[0].id)
            .expect("get verdict")
            .expect("verdict")
            .status,
        VerdictStatus::Accepted
    );
    assert_eq!(
        store
            .get_verdict(verdicts[1].id)
            .expect("get verdict")
            .expect("verdict")
            .status,
        VerdictStatus::Dismissed
    );
}

#[test]
fn create_run_rejects_a_missing_or_archived_section() {
    let (_dir, store) = migrated_store();
    assert!(matches!(
        store
            .create_run(RunKind::Refresh, SectionId::new(), ts(100))
            .expect_err("unknown section"),
        StoreError::InvalidSection
    ));

    let section = add_section(&store, "Gone");
    store
        .with_reader(|conn| {
            conn.execute(
                "UPDATE sections SET archived_at = '2024-01-01T00:00:00.000000000Z' \
                 WHERE id = ?1",
                [section.to_string()],
            )
        })
        .expect("archive");
    assert!(matches!(
        store
            .create_run(RunKind::Audit, section, ts(100))
            .expect_err("archived section"),
        StoreError::InvalidSection
    ));
}

#[test]
fn create_run_unless_running_allows_only_one_of_two_racing_handles() {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("race.db");
    let mut first = Store::open(&path).expect("first open");
    first.migrate().expect("migrate");
    let second = Store::open(&path).expect("second open");
    let section = add_section(&first, "Race");
    let first = Arc::new(first);
    let second = Arc::new(second);
    let barrier = Arc::new(Barrier::new(2));

    let mut workers = Vec::new();
    for store in [Arc::clone(&first), Arc::clone(&second)] {
        let barrier = Arc::clone(&barrier);
        workers.push(thread::spawn(move || {
            barrier.wait();
            match store.create_run_unless_running(RunKind::Refresh, section, ts(100)) {
                Ok(_) => 0_i32,
                Err(StoreError::RunAlreadyRunning) => 1_i32,
                Err(_) => 2_i32,
            }
        }));
    }
    let outcomes: Vec<i32> = workers
        .into_iter()
        .map(|worker| worker.join().expect("join"))
        .collect();
    assert_eq!(
        outcomes.iter().filter(|outcome| **outcome == 0).count(),
        1,
        "exactly one trigger wins: {outcomes:?}"
    );
    assert_eq!(
        outcomes.iter().filter(|outcome| **outcome == 1).count(),
        1,
        "the other trigger conflicts: {outcomes:?}"
    );

    let runs = first
        .list_runs(Some(RunKind::Refresh), Some(section))
        .expect("runs");
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].status, RunStatus::Running);
}

#[test]
fn create_run_unless_running_allows_the_other_kind_and_terminal_runs() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "Reading");

    let refresh = store
        .create_run_unless_running(RunKind::Refresh, section, ts(100))
        .expect("refresh");
    let audit = store
        .create_run_unless_running(RunKind::Audit, section, ts(101))
        .expect("audit");
    assert_eq!(refresh.kind, RunKind::Refresh);
    assert_eq!(audit.kind, RunKind::Audit);

    store
        .finish_run(refresh.id, RunStatus::Finished, None, 0, ts(102))
        .expect("finish refresh");
    let next = store
        .create_run_unless_running(RunKind::Refresh, section, ts(103))
        .expect("terminal run does not block");
    assert_eq!(next.status, RunStatus::Running);
}

#[test]
fn create_run_unless_running_rejects_an_archived_section() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "Gone");
    store
        .with_reader(|conn| {
            conn.execute(
                "UPDATE sections SET archived_at = '2024-01-01T00:00:00.000000000Z' \
                 WHERE id = ?1",
                [section.to_string()],
            )
        })
        .expect("archive");

    assert!(matches!(
        store
            .create_run_unless_running(RunKind::Refresh, section, ts(100))
            .expect_err("archived section"),
        StoreError::InvalidSection
    ));
}

#[test]
fn fail_interrupted_runs_marks_only_stale_running_runs() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "Reading");
    let stale = refresh_run(&store, section, ts(100));
    store
        .insert_suggestions(
            stale.id,
            &[suggestion(
                section,
                "https://a.test/interrupted",
                "Interrupted",
            )],
            ts(101),
        )
        .expect("suggestion");
    let fresh = audit_run(&store, section, ts(950));
    let finished = refresh_run(&store, section, ts(200));
    store
        .finish_run(finished.id, RunStatus::Finished, Some("done"), 3, ts(201))
        .expect("finish");

    let count = store
        .fail_interrupted_runs(ts(1_000), time::Duration::seconds(180))
        .expect("fail interrupted");
    assert_eq!(count, 1);

    let stale = store
        .get_run(stale.id)
        .expect("get stale")
        .expect("stale run");
    assert_eq!(stale.status, RunStatus::Failed);
    assert_eq!(stale.finished_at, Some(ts(1_000)));
    assert_eq!(stale.log_excerpt.as_deref(), Some("interrupted"));
    assert_eq!(stale.proposal_count, 1);

    let fresh = store
        .get_run(fresh.id)
        .expect("get fresh")
        .expect("fresh run");
    assert_eq!(fresh.status, RunStatus::Running);
    assert_eq!(fresh.finished_at, None);
    assert_eq!(fresh.log_excerpt, None);

    let finished = store
        .get_run(finished.id)
        .expect("get finished")
        .expect("finished run");
    assert_eq!(finished.status, RunStatus::Finished);
    assert_eq!(finished.finished_at, Some(ts(201)));
    assert_eq!(finished.log_excerpt.as_deref(), Some("done"));
    assert_eq!(finished.proposal_count, 3);

    assert_eq!(
        store
            .fail_interrupted_runs(ts(1_001), time::Duration::seconds(180))
            .expect("idempotent"),
        0
    );
}

#[test]
fn fail_interrupted_runs_fails_closed_when_the_cutoff_overflows() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "Reading");
    let fresh = refresh_run(&store, section, ts(1_000));

    let count = store
        .fail_interrupted_runs(ts(1_000), time::Duration::MAX)
        .expect("overflow cutoff");
    assert_eq!(count, 0);
    assert_eq!(
        store
            .get_run(fresh.id)
            .expect("get run")
            .expect("run")
            .status,
        RunStatus::Running
    );
}

#[test]
fn fail_all_running_runs_reconciles_a_fresh_run() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "Reading");
    let fresh = refresh_run(&store, section, ts(1_000));

    let count = store.fail_all_running_runs(ts(1_001)).expect("fail all");
    assert_eq!(count, 1);
    let fresh = store.get_run(fresh.id).expect("get run").expect("run");
    assert_eq!(fresh.status, RunStatus::Failed);
    assert_eq!(fresh.finished_at, Some(ts(1_001)));
    assert_eq!(fresh.log_excerpt.as_deref(), Some("interrupted"));
}

#[test]
fn finish_run_recording_proposals_counts_inside_the_transaction() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "Reading");
    let item = queued_item(&store, section, "https://a.test/audit-me", "Audit me");

    let failed_refresh = refresh_run(&store, section, ts(100));
    store
        .insert_suggestions(
            failed_refresh.id,
            &[
                suggestion(section, "https://a.test/posted", "Posted"),
                suggestion(section, "https://a.test/posted-two", "Posted two"),
            ],
            ts(101),
        )
        .expect("suggestions");
    let failed = store
        .finish_run_recording_proposals(
            failed_refresh.id,
            RunStatus::Failed,
            Some("posted then failed"),
            ts(102),
        )
        .expect("finish failed");
    assert_eq!(failed.status, RunStatus::Failed);
    assert_eq!(failed.proposal_count, 2);
    assert_eq!(failed.log_excerpt.as_deref(), Some("posted then failed"));

    let audit = audit_run(&store, section, ts(200));
    store
        .insert_verdicts(
            audit.id,
            &[verdict(item.id, VerdictAction::None, None)],
            ts(201),
        )
        .expect("verdict");
    let finished = store
        .finish_run_recording_proposals(audit.id, RunStatus::Finished, None, ts(202))
        .expect("finish audit");
    assert_eq!(finished.status, RunStatus::Finished);
    assert_eq!(finished.proposal_count, 1);

    assert!(matches!(
        store
            .finish_run_recording_proposals(audit.id, RunStatus::Finished, None, ts(203))
            .expect_err("already finished"),
        StoreError::RunNotRunning
    ));
}

#[test]
fn suggestions_require_a_running_refresh_run() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");

    let audit = audit_run(&store, section, ts(100));
    assert!(matches!(
        store
            .insert_suggestions(
                audit.id,
                &[suggestion(section, "https://a.test/x", "One")],
                ts(101)
            )
            .expect_err("audit run"),
        StoreError::WrongRunKind
    ));

    let refresh = refresh_run(&store, section, ts(200));
    store
        .finish_run(refresh.id, RunStatus::Finished, None, 0, ts(201))
        .expect("finish");
    assert!(matches!(
        store
            .insert_suggestions(
                refresh.id,
                &[suggestion(section, "https://a.test/y", "Two")],
                ts(202)
            )
            .expect_err("finished run"),
        StoreError::RunNotRunning
    ));
}

#[test]
fn a_course_suggestion_is_stored_and_read_back() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let run = refresh_run(&store, section, ts(100));
    let mut input = suggestion(section, "https://www.coursera.org/learn/ml", "ML");
    input.medium = Medium::Course;
    store
        .insert_suggestions(run.id, &[input], ts(101))
        .expect("insert");
    let stored = store
        .list_suggestions(None, None)
        .expect("list")
        .into_iter()
        .find(|s| s.title == "ML")
        .expect("stored");
    assert_eq!(stored.medium, Medium::Course);
}

#[test]
fn suggestions_validate_section_url_title_and_rationale() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let run = refresh_run(&store, section, ts(100));

    assert!(matches!(
        store
            .insert_suggestions(
                run.id,
                &[suggestion(SectionId::new(), "https://a.test/x", "One")],
                ts(101)
            )
            .expect_err("unknown section"),
        StoreError::InvalidSuggestion(_)
    ));

    assert!(matches!(
        store
            .insert_suggestions(run.id, &[suggestion(section, "not a url", "One")], ts(101))
            .expect_err("bad url"),
        StoreError::InvalidSuggestion(_)
    ));

    let mut blank_title = suggestion(section, "https://a.test/x", "  ");
    blank_title.rationale = "why".to_string();
    assert!(matches!(
        store
            .insert_suggestions(run.id, &[blank_title], ts(101))
            .expect_err("blank title"),
        StoreError::InvalidSuggestion(_)
    ));

    let mut blank_rationale = suggestion(section, "https://a.test/x", "One");
    blank_rationale.rationale = "  ".to_string();
    assert!(matches!(
        store
            .insert_suggestions(run.id, &[blank_rationale], ts(101))
            .expect_err("blank rationale"),
        StoreError::InvalidSuggestion(_)
    ));

    // Nothing from the rejected batches was written.
    assert_eq!(
        store
            .list_suggestions(None, Some(run.id))
            .expect("suggestions")
            .len(),
        0
    );
}

#[test]
fn a_batch_with_one_invalid_suggestion_writes_nothing() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let run = refresh_run(&store, section, ts(100));

    let valid = suggestion(section, "https://a.test/valid", "Valid title");
    let mut invalid = suggestion(section, "https://a.test/invalid", "Invalid title");
    invalid.rationale = "  ".to_string();

    assert!(matches!(
        store
            .insert_suggestions(run.id, &[valid, invalid], ts(101))
            .expect_err("second row is invalid"),
        StoreError::InvalidSuggestion(_)
    ));
    assert_eq!(
        store
            .list_suggestions(None, Some(run.id))
            .expect("suggestions")
            .len(),
        0
    );
}

#[test]
fn suggestion_fields_are_bounded() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let run = refresh_run(&store, section, ts(100));

    let mut long_title = suggestion(section, "https://a.test/title", "ok");
    long_title.title = "x".repeat(SUGGESTION_TITLE_LIMIT + 1);
    assert!(matches!(
        store
            .insert_suggestions(run.id, &[long_title], ts(101))
            .expect_err("title too long"),
        StoreError::InvalidSuggestion(_)
    ));

    let mut long_rationale = suggestion(section, "https://a.test/rationale", "Title");
    long_rationale.rationale = "x".repeat(SUGGESTION_RATIONALE_LIMIT + 1);
    assert!(matches!(
        store
            .insert_suggestions(run.id, &[long_rationale], ts(102))
            .expect_err("rationale too long"),
        StoreError::InvalidSuggestion(_)
    ));

    let mut long_source = suggestion(section, "https://a.test/source", "Title");
    long_source.source = Some("x".repeat(SUGGESTION_SOURCE_LIMIT + 1));
    assert!(matches!(
        store
            .insert_suggestions(run.id, &[long_source], ts(103))
            .expect_err("source too long"),
        StoreError::InvalidSuggestion(_)
    ));

    assert_eq!(
        store
            .list_suggestions(None, Some(run.id))
            .expect("suggestions")
            .len(),
        0
    );
}

#[test]
fn suggestion_batches_are_capped_at_ten_per_run() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let run = refresh_run(&store, section, ts(100));

    let full: Vec<NewSuggestion> = (0..10)
        .map(|index| {
            suggestion(
                section,
                &format!("https://a.test/{index}"),
                &format!("Distinct title {index}"),
            )
        })
        .collect();
    let inserted = store
        .insert_suggestions(run.id, &full, ts(101))
        .expect("ten suggestions");
    assert_eq!(inserted.len(), 10);

    let extra = suggestion(section, "https://a.test/extra", "Extra title");
    assert!(matches!(
        store
            .insert_suggestions(run.id, &[extra], ts(102))
            .expect_err("cap"),
        StoreError::SuggestionCap(_)
    ));
    assert_eq!(
        store
            .list_suggestions(None, Some(run.id))
            .expect("suggestions")
            .len(),
        10
    );
}

#[test]
fn pending_suggestions_are_capped_per_section() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");

    for batch in 0..3 {
        let run = refresh_run(&store, section, ts(100 + batch));
        let items: Vec<NewSuggestion> = (0..10)
            .map(|index| {
                suggestion(
                    section,
                    &format!("https://a.test/section-{batch}-{index}"),
                    &format!("topic{batch}x{index}"),
                )
            })
            .collect();
        let recorded = store
            .insert_suggestions(run.id, &items, ts(200 + batch))
            .expect("ten per batch");
        assert_eq!(recorded.len(), 10);
    }

    assert_eq!(
        store
            .list_suggestions(Some(SuggestionStatus::Pending), None)
            .expect("pending")
            .len(),
        30
    );

    // The 31st pending row is rejected before anything is written.
    let run = refresh_run(&store, section, ts(300));
    assert!(matches!(
        store
            .insert_suggestions(
                run.id,
                &[suggestion(section, "https://a.test/over", "Over the cap")],
                ts(301),
            )
            .expect_err("pending cap"),
        StoreError::SuggestionCap(cap) if cap == SUGGESTIONS_PER_SECTION
    ));
    assert_eq!(
        store
            .list_suggestions(None, None)
            .expect("suggestions")
            .len(),
        30
    );

    // Duplicates add no review load, so they are still recorded at the cap.
    let recorded = store
        .insert_suggestions(
            run.id,
            &[suggestion(
                section,
                "https://a.test/section-0-0",
                "A different duplicate headline",
            )],
            ts(302),
        )
        .expect("duplicate at the cap");
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].status, SuggestionStatus::Duplicate);
    assert_eq!(
        store
            .list_suggestions(None, None)
            .expect("suggestions")
            .len(),
        31
    );
}

#[test]
fn validate_suggestions_checks_without_writing() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");

    let valid = suggestion(section, "https://a.test/validated", "Validated");
    store
        .validate_suggestions(section, &[valid])
        .expect("valid batch");
    assert_eq!(
        store
            .list_suggestions(None, None)
            .expect("suggestions")
            .len(),
        0
    );
    assert_eq!(store.list_runs(None, None).expect("runs").len(), 0);

    let mut invalid = suggestion(section, "https://a.test/invalid", "Invalid");
    invalid.rationale = "  ".to_string();
    assert!(matches!(
        store
            .validate_suggestions(section, &[invalid])
            .expect_err("invalid rationale"),
        StoreError::InvalidSuggestion(_)
    ));

    let over_batch: Vec<NewSuggestion> = (0..11)
        .map(|index| {
            suggestion(
                section,
                &format!("https://a.test/over-{index}"),
                &format!("Over {index}"),
            )
        })
        .collect();
    assert!(matches!(
        store
            .validate_suggestions(section, &over_batch)
            .expect_err("per-run cap"),
        StoreError::SuggestionCap(cap) if cap == lestuds_store::SUGGESTIONS_PER_RUN
    ));

    let missing = SectionId::new();
    assert!(matches!(
        store
            .validate_suggestions(missing, &[suggestion(missing, "https://a.test/x", "X")])
            .expect_err("missing section"),
        StoreError::InvalidSection
    ));
}

#[test]
fn duplicates_by_url_and_similar_title_are_recorded_not_inserted() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let existing = queued_item(
        &store,
        section,
        "https://example.com/the-quick-brown-fox",
        "The Quick Brown Fox",
    );
    let run = refresh_run(&store, section, ts(100));

    let batch = [
        // Same article through a tracking URL.
        suggestion(
            section,
            "https://example.com/the-quick-brown-fox?utm_source=mail",
            "A different headline",
        ),
        // Different URL but a near-identical title.
        suggestion(
            section,
            "https://mirror.test/quick-brown-fox",
            "Quick Brown Fox",
        ),
        // Genuinely new.
        suggestion(section, "https://a.test/fresh", "A fresh topic"),
    ];

    let recorded = store
        .insert_suggestions(run.id, &batch, ts(101))
        .expect("batch");
    assert_eq!(recorded.len(), 3);
    assert_eq!(recorded[0].status, SuggestionStatus::Duplicate);
    assert_eq!(recorded[0].existing_item_id, Some(existing.id));
    assert_eq!(recorded[1].status, SuggestionStatus::Duplicate);
    assert_eq!(recorded[1].existing_item_id, Some(existing.id));
    assert_eq!(recorded[2].status, SuggestionStatus::Pending);

    let pending = store
        .list_suggestions(Some(SuggestionStatus::Pending), Some(run.id))
        .expect("pending");
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].title, "A fresh topic");

    let duplicates = store
        .list_suggestions(Some(SuggestionStatus::Duplicate), Some(run.id))
        .expect("duplicates");
    assert_eq!(duplicates.len(), 2);

    // The duplicate was recorded, never inserted as an item.
    assert_eq!(
        store
            .list_items(&ItemFilter::default())
            .expect("items")
            .items
            .len(),
        1
    );
}

#[test]
fn duplicates_against_pending_suggestions_are_recorded() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let run = refresh_run(&store, section, ts(100));

    let batch = [
        suggestion(section, "https://a.test/shared", "Shared story"),
        suggestion(
            section,
            "https://a.test/shared?utm_campaign=x",
            "Another story",
        ),
    ];
    let recorded = store
        .insert_suggestions(run.id, &batch, ts(101))
        .expect("batch");
    assert_eq!(recorded[0].status, SuggestionStatus::Pending);
    assert_eq!(recorded[1].status, SuggestionStatus::Duplicate);
    assert_eq!(recorded[1].existing_item_id, None);

    assert_eq!(
        store
            .list_suggestions(Some(SuggestionStatus::Pending), Some(run.id))
            .expect("pending")
            .len(),
        1
    );
}

#[test]
fn title_similarity_dedups_against_a_pending_proposal() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let run = refresh_run(&store, section, ts(100));

    let first = store
        .insert_suggestions(
            run.id,
            &[suggestion(
                section,
                "https://a.test/quick-brown-fox",
                "The Quick Brown Fox",
            )],
            ts(101),
        )
        .expect("first proposal");
    assert_eq!(first[0].status, SuggestionStatus::Pending);

    let second = store
        .insert_suggestions(
            run.id,
            &[suggestion(
                section,
                "https://mirror.test/quick-brown-fox",
                "Quick Brown Fox",
            )],
            ts(102),
        )
        .expect("second proposal");
    assert_eq!(second[0].status, SuggestionStatus::Duplicate);
    assert_eq!(second[0].existing_item_id, None);
    assert_eq!(
        store
            .list_suggestions(Some(SuggestionStatus::Pending), Some(run.id))
            .expect("pending")
            .len(),
        1
    );
}

#[test]
fn accepting_a_suggestion_creates_a_queued_item_at_the_end_of_its_estimate_group() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let existing = queued_item(&store, section, "https://a.test/old", "Old item");
    let run = refresh_run(&store, section, ts(100));
    let inserted = store
        .insert_suggestions(
            run.id,
            &[suggestion(section, "https://a.test/new", "New item")],
            ts(101),
        )
        .expect("suggestion");
    let suggestion_id = inserted[0].id;

    let created_id = store
        .accept_suggestion(suggestion_id, ts(200))
        .expect("accept");
    let created = store
        .get_item(created_id)
        .expect("get item")
        .expect("created item");
    assert_eq!(created.id, created_id);
    assert_eq!(created.title, "New item");
    assert_eq!(created.section_id, Some(section));
    assert_eq!(created.state, ItemState::Queued);
    assert_eq!(created.url.as_deref(), Some("https://a.test/new"));
    // The suggestion carries an estimate, so it leads the unestimated existing
    // item regardless of numeric priority.
    let lane = store.lane_items(section).expect("lane");
    assert_eq!(
        lane.iter().map(|row| row.id).collect::<Vec<_>>(),
        vec![created_id, existing.id]
    );

    let job: i64 = store
        .with_reader(|conn| {
            conn.query_row(
                "SELECT count(*) FROM jobs WHERE item_id = ?1 AND kind = 'extract'",
                [created_id.to_string()],
                |row| row.get(0),
            )
        })
        .expect("job");
    assert_eq!(job, 1);

    let accepted = store
        .list_suggestions(Some(SuggestionStatus::Accepted), Some(run.id))
        .expect("accepted");
    assert_eq!(accepted.len(), 1);
    assert_eq!(accepted[0].id, suggestion_id);
    assert_eq!(accepted[0].existing_item_id, Some(created_id));

    assert!(matches!(
        store
            .accept_suggestion(suggestion_id, ts(201))
            .expect_err("already accepted"),
        StoreError::SuggestionNotPending
    ));
}

#[test]
fn accepting_a_suggestion_rechecks_duplicates_created_after_the_proposal() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let run = refresh_run(&store, section, ts(100));
    let inserted = store
        .insert_suggestions(
            run.id,
            &[suggestion(
                section,
                "https://a.test/late-arrival",
                "Late arrival",
            )],
            ts(101),
        )
        .expect("suggestion");
    assert_eq!(inserted[0].status, SuggestionStatus::Pending);

    // The same article is captured after the proposal but before acceptance.
    let existing = queued_item(
        &store,
        section,
        "https://a.test/late-arrival?utm_source=later",
        "Late arrival",
    );

    let accepted_id = store
        .accept_suggestion(inserted[0].id, ts(200))
        .expect("accept");
    assert_eq!(accepted_id, existing.id);
    assert_eq!(
        store
            .get_suggestion(inserted[0].id)
            .expect("get suggestion")
            .expect("suggestion")
            .existing_item_id,
        Some(existing.id)
    );
    // No second item was created for the suggestion.
    assert_eq!(
        store
            .list_items(&ItemFilter::default())
            .expect("items")
            .items
            .len(),
        1
    );
}

#[test]
fn accepting_a_suggestion_whose_duplicate_is_archived_keeps_it_pending() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let run = refresh_run(&store, section, ts(100));
    let inserted = store
        .insert_suggestions(
            run.id,
            &[suggestion(
                section,
                "https://a.test/archived-arrival",
                "Archived arrival",
            )],
            ts(101),
        )
        .expect("suggestion");

    // The same article is captured and archived after the proposal. Linking
    // the proposal to it would silently accept nothing, because the item is no
    // longer in the queue.
    let mut existing = queued_item(
        &store,
        section,
        "https://a.test/archived-arrival",
        "Archived arrival",
    );
    existing.state = ItemState::Archived;
    store.update_item(&existing).expect("archive item");

    assert!(matches!(
        store
            .accept_suggestion(inserted[0].id, ts(200))
            .expect_err("an archived duplicate cannot satisfy the proposal"),
        StoreError::InvalidSuggestion(_)
    ));
    assert_eq!(
        store
            .get_suggestion(inserted[0].id)
            .expect("get suggestion")
            .expect("suggestion")
            .status,
        SuggestionStatus::Pending,
        "the failed decision leaves the proposal pending"
    );
    assert_eq!(
        store
            .list_items(&ItemFilter::default())
            .expect("items")
            .items
            .len(),
        1,
        "no second item was created"
    );
}

#[test]
fn accepting_a_suggestion_similar_to_an_archived_unrelated_title_creates_an_item() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let run = refresh_run(&store, section, ts(100));
    let inserted = store
        .insert_suggestions(
            run.id,
            &[suggestion(
                section,
                "https://a.test/new-proposal",
                "Rust ownership borrowing lifetimes traits generics async",
            )],
            ts(101),
        )
        .expect("suggestion");

    // A different URL with a near-identical title is archived after the
    // proposal. Only a canonical-URL match should block acceptance; a title
    // match against an unrelated archived item must not.
    let mut archived = queued_item(
        &store,
        section,
        "https://a.test/old-article",
        "Rust ownership borrowing lifetimes traits generics async concurrency",
    );
    archived.state = ItemState::Archived;
    store.update_item(&archived).expect("archive item");

    let created_id = store
        .accept_suggestion(inserted[0].id, ts(200))
        .expect("a fuzzy archived title does not block a new item");
    assert_ne!(created_id, archived.id);
    let created = store
        .get_item(created_id)
        .expect("get item")
        .expect("created item");
    assert_eq!(created.state, ItemState::Queued);
    assert_eq!(created.url.as_deref(), Some("https://a.test/new-proposal"));
    assert_eq!(
        store
            .get_suggestion(inserted[0].id)
            .expect("get suggestion")
            .expect("suggestion")
            .status,
        SuggestionStatus::Accepted
    );
}

#[test]
fn rejecting_only_pending_suggestions_is_allowed() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let run = refresh_run(&store, section, ts(100));
    let inserted = store
        .insert_suggestions(
            run.id,
            &[
                suggestion(section, "https://a.test/one", "One"),
                suggestion(section, "https://a.test/two", "Two"),
            ],
            ts(101),
        )
        .expect("suggestions");

    store
        .reject_suggestion(inserted[0].id)
        .expect("reject pending");
    let rejected = store
        .list_suggestions(Some(SuggestionStatus::Rejected), Some(run.id))
        .expect("rejected");
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0].id, inserted[0].id);

    assert!(matches!(
        store
            .reject_suggestion(inserted[0].id)
            .expect_err("already rejected"),
        StoreError::SuggestionNotPending
    ));

    // Duplicate proposals can never be accepted or rejected.
    let duplicate = store
        .insert_suggestions(
            run.id,
            &[suggestion(section, "https://a.test/two", "Two again")],
            ts(103),
        )
        .expect("duplicate");
    assert_eq!(duplicate[0].status, SuggestionStatus::Duplicate);
    assert!(matches!(
        store
            .reject_suggestion(duplicate[0].id)
            .expect_err("duplicate"),
        StoreError::SuggestionNotPending
    ));
    assert!(matches!(
        store
            .accept_suggestion(duplicate[0].id, ts(104))
            .expect_err("duplicate"),
        StoreError::SuggestionNotPending
    ));
}

#[test]
fn verdicts_require_an_audit_run_and_valid_items() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let item = queued_item(&store, section, "https://a.test/item", "Item");

    let refresh = refresh_run(&store, section, ts(100));
    assert!(matches!(
        store
            .insert_verdicts(
                refresh.id,
                &[verdict(item.id, VerdictAction::None, None)],
                ts(101)
            )
            .expect_err("refresh run"),
        StoreError::WrongRunKind
    ));

    let audit = audit_run(&store, section, ts(200));
    assert!(matches!(
        store
            .insert_verdicts(
                audit.id,
                &[verdict(ItemId::new(), VerdictAction::None, None)],
                ts(201)
            )
            .expect_err("missing item"),
        StoreError::InvalidVerdict(_)
    ));

    let mut blank_reason = verdict(item.id, VerdictAction::None, None);
    blank_reason.reason = "  ".to_string();
    assert!(matches!(
        store
            .insert_verdicts(audit.id, &[blank_reason], ts(201))
            .expect_err("blank reason"),
        StoreError::InvalidVerdict(_)
    ));

    assert!(matches!(
        store
            .insert_verdicts(
                audit.id,
                &[verdict(item.id, VerdictAction::Replace, None)],
                ts(201)
            )
            .expect_err("replace without url"),
        StoreError::InvalidVerdict(_)
    ));

    assert!(matches!(
        store
            .insert_verdicts(
                audit.id,
                &[verdict(item.id, VerdictAction::Replace, Some("not a url"))],
                ts(201)
            )
            .expect_err("replace with bad url"),
        StoreError::InvalidVerdict(_)
    ));

    assert!(matches!(
        store
            .insert_verdicts(
                audit.id,
                &[verdict(
                    item.id,
                    VerdictAction::Replace,
                    Some("https://a.test/item")
                )],
                ts(201)
            )
            .expect_err("replace with same url"),
        StoreError::InvalidVerdict(_)
    ));

    assert_eq!(
        store
            .list_verdicts(None, Some(section))
            .expect("verdicts")
            .len(),
        0
    );

    store
        .finish_run(audit.id, RunStatus::Finished, None, 0, ts(202))
        .expect("finish");
    assert!(matches!(
        store
            .insert_verdicts(
                audit.id,
                &[verdict(item.id, VerdictAction::None, None)],
                ts(203)
            )
            .expect_err("finished run"),
        StoreError::RunNotRunning
    ));
}

#[test]
fn verdict_reason_is_bounded() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let item = queued_item(&store, section, "https://a.test/item", "Item");
    let run = audit_run(&store, section, ts(100));

    let mut long_reason = verdict(item.id, VerdictAction::None, None);
    long_reason.reason = "x".repeat(VERDICT_REASON_LIMIT + 1);
    assert!(matches!(
        store
            .insert_verdicts(run.id, &[long_reason], ts(101))
            .expect_err("reason too long"),
        StoreError::InvalidVerdict(_)
    ));
    assert_eq!(
        store
            .list_verdicts(None, Some(section))
            .expect("verdicts")
            .len(),
        0
    );
}

#[test]
fn a_batch_with_one_invalid_verdict_writes_nothing() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let item = queued_item(&store, section, "https://a.test/item", "Item");
    let run = audit_run(&store, section, ts(100));

    let valid = verdict(item.id, VerdictAction::None, None);
    let mut invalid = verdict(item.id, VerdictAction::Archive, None);
    invalid.reason = "  ".to_string();

    assert!(matches!(
        store
            .insert_verdicts(run.id, &[valid, invalid], ts(101))
            .expect_err("second row is invalid"),
        StoreError::InvalidVerdict(_)
    ));
    assert_eq!(
        store
            .list_verdicts(None, Some(section))
            .expect("verdicts")
            .len(),
        0
    );
}

#[test]
fn audit_batches_are_capped_at_fifty_per_run() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let items: Vec<Item> = (0..51)
        .map(|index| {
            queued_item(
                &store,
                section,
                &format!("https://a.test/item-{index}"),
                &format!("Item {index}"),
            )
        })
        .collect();
    let run = audit_run(&store, section, ts(100));

    let too_many: Vec<NewVerdict> = items
        .iter()
        .map(|item| verdict(item.id, VerdictAction::None, None))
        .collect();
    assert!(matches!(
        store
            .insert_verdicts(run.id, &too_many, ts(101))
            .expect_err("cap"),
        StoreError::AuditCap(_)
    ));
    assert_eq!(
        store
            .list_verdicts(None, Some(section))
            .expect("verdicts")
            .len(),
        0
    );

    let full: Vec<NewVerdict> = items
        .iter()
        .take(50)
        .map(|item| verdict(item.id, VerdictAction::None, None))
        .collect();
    assert_eq!(
        store
            .insert_verdicts(run.id, &full, ts(102))
            .expect("fifty")
            .len(),
        50
    );
}

#[test]
fn pending_verdicts_are_capped_at_fifty_per_section() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let items: Vec<Item> = (0..50)
        .map(|index| {
            queued_item(
                &store,
                section,
                &format!("https://a.test/pending-{index}"),
                &format!("Pending {index}"),
            )
        })
        .collect();
    let first = audit_run(&store, section, ts(100));
    let batch: Vec<NewVerdict> = items
        .iter()
        .map(|item| verdict(item.id, VerdictAction::None, None))
        .collect();
    assert_eq!(
        store
            .insert_verdicts(first.id, &batch, ts(101))
            .expect("exactly fifty pending")
            .len(),
        50
    );

    let extra = queued_item(&store, section, "https://a.test/extra", "Extra");
    let second = audit_run(&store, section, ts(200));
    assert!(matches!(
        store
            .insert_verdicts(
                second.id,
                &[verdict(extra.id, VerdictAction::None, None)],
                ts(201)
            )
            .expect_err("the section is full"),
        StoreError::AuditCap(cap) if cap == VERDICTS_PER_SECTION
    ));
    assert_eq!(
        store
            .list_verdicts(Some(VerdictStatus::Pending), Some(section))
            .expect("pending verdicts")
            .len(),
        50,
        "a rejected batch writes nothing"
    );
}

#[test]
fn duplicate_pending_verdicts_are_rejected_before_writing() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let item = queued_item(&store, section, "https://a.test/item", "Item");
    let first = audit_run(&store, section, ts(100));
    store
        .insert_verdicts(
            first.id,
            &[verdict(item.id, VerdictAction::Archive, None)],
            ts(101),
        )
        .expect("first archive verdict");

    // The same item/action pair cannot be pending twice in the section, even
    // from another run.
    let second = audit_run(&store, section, ts(200));
    assert!(matches!(
        store
            .insert_verdicts(
                second.id,
                &[verdict(item.id, VerdictAction::Archive, None)],
                ts(201)
            )
            .expect_err("duplicate pending verdict"),
        StoreError::InvalidVerdict(_)
    ));

    // A batch that repeats a pair internally is rejected whole.
    let third = audit_run(&store, section, ts(300));
    assert!(matches!(
        store
            .insert_verdicts(
                third.id,
                &[
                    verdict(item.id, VerdictAction::Delete, None),
                    verdict(item.id, VerdictAction::Delete, None),
                ],
                ts(301)
            )
            .expect_err("duplicate within the batch"),
        StoreError::InvalidVerdict(_)
    ));
    assert_eq!(
        store
            .list_verdicts(None, Some(section))
            .expect("verdicts")
            .len(),
        1,
        "neither duplicate run wrote a row"
    );

    // A different action for the same item remains a distinct finding.
    store
        .insert_verdicts(
            third.id,
            &[verdict(item.id, VerdictAction::Delete, None)],
            ts(302),
        )
        .expect("a different action is not a duplicate");
}

#[test]
fn audit_verdicts_must_target_the_run_section() {
    let (_dir, store) = migrated_store();
    let first = add_section(&store, "First");
    let second = add_section(&store, "Second");
    let own = queued_item(&store, first, "https://a.test/own", "Own item");
    let elsewhere = queued_item(&store, second, "https://a.test/elsewhere", "Elsewhere");
    let run = audit_run(&store, first, ts(100));

    // A batch mixing a valid verdict with one for another section is rejected
    // whole, so the per-section pending cap and pair dedup cannot be bypassed.
    assert!(matches!(
        store
            .insert_verdicts(
                run.id,
                &[
                    verdict(own.id, VerdictAction::None, None),
                    verdict(elsewhere.id, VerdictAction::None, None),
                ],
                ts(101)
            )
            .expect_err("cross-section verdict"),
        StoreError::VerdictSectionMismatch
    ));
    assert_eq!(
        store
            .list_verdicts(None, Some(first))
            .expect("first section verdicts")
            .len(),
        0,
        "the valid row in the rejected batch was not written"
    );
    assert_eq!(
        store
            .list_verdicts(None, Some(second))
            .expect("second section verdicts")
            .len(),
        0
    );

    // The same section still works.
    let recorded = store
        .insert_verdicts(
            run.id,
            &[verdict(own.id, VerdictAction::None, None)],
            ts(102),
        )
        .expect("same-section verdict");
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].item_id, own.id);
}

#[test]
fn accepting_archive_and_none_verdicts_applies_narrow_changes() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let item = queued_item(&store, section, "https://a.test/item", "Item");
    let run = audit_run(&store, section, ts(100));
    let inserted = store
        .insert_verdicts(
            run.id,
            &[
                verdict(item.id, VerdictAction::None, None),
                verdict(item.id, VerdictAction::Archive, None),
            ],
            ts(101),
        )
        .expect("verdicts");

    store
        .accept_verdict(inserted[0].id, false, ts(200))
        .expect("accept none");
    let unchanged = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(unchanged.state, ItemState::Queued);
    assert_eq!(
        store
            .get_verdict(inserted[0].id)
            .expect("get verdict")
            .expect("verdict")
            .status,
        VerdictStatus::Accepted
    );

    store
        .accept_verdict(inserted[1].id, false, ts(1_700_000_101))
        .expect("accept archive");
    let archived = store.get_item(item.id).expect("get").expect("item");
    assert_eq!(archived.state, ItemState::Archived);
    assert_eq!(archived.title, "Item");
    assert_eq!(archived.updated_at, ts(1_700_000_101));

    assert!(matches!(
        store
            .accept_verdict(inserted[1].id, false, ts(202))
            .expect_err("already accepted"),
        StoreError::VerdictNotPending
    ));
}

#[test]
fn accepting_a_delete_verdict_requires_confirmation() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let item = queued_item(&store, section, "https://a.test/item", "Item");
    let run = audit_run(&store, section, ts(100));
    let inserted = store
        .insert_verdicts(
            run.id,
            &[verdict(item.id, VerdictAction::Delete, None)],
            ts(101),
        )
        .expect("verdict");
    let verdict_id = inserted[0].id;

    assert!(matches!(
        store
            .accept_verdict(verdict_id, false, ts(200))
            .expect_err("needs confirmation"),
        StoreError::DeleteConfirmationRequired
    ));
    assert!(store.get_item(item.id).expect("get").is_some());
    assert_eq!(
        store
            .get_verdict(verdict_id)
            .expect("get verdict")
            .expect("verdict")
            .status,
        VerdictStatus::Pending
    );

    store
        .accept_verdict(verdict_id, true, ts(201))
        .expect("confirmed delete");
    assert!(store.get_item(item.id).expect("get").is_none());
    assert_eq!(
        store
            .get_verdict(verdict_id)
            .expect("get verdict")
            .expect("verdict")
            .status,
        VerdictStatus::Accepted
    );
}

#[test]
fn accepting_a_replace_verdict_keeps_lane_and_priority() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let mut old = queued_item(&store, section, "https://a.test/old", "Old item");
    old.priority = 2.5;
    store.update_item(&old).expect("priority");
    let run = audit_run(&store, section, ts(100));
    let inserted = store
        .insert_verdicts(
            run.id,
            &[verdict(
                old.id,
                VerdictAction::Replace,
                Some("https://new.test/replacement?utm_source=mail"),
            )],
            ts(101),
        )
        .expect("verdict");
    assert_eq!(
        inserted[0].replacement_url.as_deref(),
        Some("https://new.test/replacement")
    );

    let replacement_id = store
        .accept_verdict(inserted[0].id, false, ts(200))
        .expect("accept replace")
        .expect("replacement id");
    assert_ne!(replacement_id, old.id);

    let old_after = store.get_item(old.id).expect("get old").expect("old");
    assert_eq!(old_after.state, ItemState::Archived);

    let replacement = store
        .get_item(replacement_id)
        .expect("get replacement")
        .expect("replacement");
    assert_eq!(replacement.section_id, Some(section));
    assert_eq!(replacement.state, ItemState::Queued);
    assert_eq!(replacement.priority, old.priority);
    assert_eq!(
        replacement.url.as_deref(),
        Some("https://new.test/replacement")
    );
    assert_eq!(replacement.title, "https://new.test/replacement");
    assert_eq!(replacement.medium, Medium::Article);

    let job: i64 = store
        .with_reader(|conn| {
            conn.query_row(
                "SELECT count(*) FROM jobs WHERE item_id = ?1 AND kind = 'extract'",
                [replacement_id.to_string()],
                |row| row.get(0),
            )
        })
        .expect("job");
    assert_eq!(job, 1);

    assert_eq!(
        store
            .get_verdict(inserted[0].id)
            .expect("get verdict")
            .expect("verdict")
            .status,
        VerdictStatus::Accepted
    );
}

#[test]
fn dismissing_only_pending_verdicts_is_allowed() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let item = queued_item(&store, section, "https://a.test/item", "Item");
    let run = audit_run(&store, section, ts(100));
    let inserted = store
        .insert_verdicts(
            run.id,
            &[verdict(item.id, VerdictAction::Archive, None)],
            ts(101),
        )
        .expect("verdict");

    store.dismiss_verdict(inserted[0].id).expect("dismiss");
    assert_eq!(
        store
            .get_verdict(inserted[0].id)
            .expect("get verdict")
            .expect("verdict")
            .status,
        VerdictStatus::Dismissed
    );
    assert_eq!(
        store.get_item(item.id).expect("get").expect("item").state,
        ItemState::Queued
    );
    assert!(matches!(
        store
            .dismiss_verdict(inserted[0].id)
            .expect_err("already dismissed"),
        StoreError::VerdictNotPending
    ));
}

#[test]
fn review_queue_returns_pending_rows_in_fifo_order() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");
    let item = queued_item(&store, section, "https://a.test/item", "Item");

    let suggestion_run = refresh_run(&store, section, ts(100));
    let first = store
        .insert_suggestions(
            suggestion_run.id,
            &[suggestion(section, "https://a.test/one", "One")],
            ts(110),
        )
        .expect("first");
    let second = store
        .insert_suggestions(
            suggestion_run.id,
            &[suggestion(section, "https://a.test/two", "Two")],
            ts(120),
        )
        .expect("second");

    let audit = audit_run(&store, section, ts(130));
    let first_verdict = store
        .insert_verdicts(
            audit.id,
            &[verdict(item.id, VerdictAction::None, None)],
            ts(140),
        )
        .expect("first verdict");
    let second_verdict = store
        .insert_verdicts(
            audit.id,
            &[verdict(item.id, VerdictAction::Archive, None)],
            ts(150),
        )
        .expect("second verdict");

    // A non-pending row must not appear in the pending queue.
    store
        .reject_suggestion(second[0].id)
        .expect("reject second suggestion");

    let pending = store
        .review_queue(ReviewFilter::Pending)
        .expect("pending queue");
    assert_eq!(
        pending
            .suggestions
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        vec![first[0].id]
    );
    assert_eq!(
        pending
            .verdicts
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        vec![first_verdict[0].id, second_verdict[0].id]
    );

    let all = store.review_queue(ReviewFilter::All).expect("all queue");
    assert_eq!(all.suggestions.len(), 2);
    assert_eq!(all.verdicts.len(), 2);
}

#[test]
fn deleting_an_item_dismisses_sibling_pending_verdicts() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");

    // A delete outside the verdict flow dismisses every pending finding about
    // the item, not only the row that triggered it.
    let orphaned = queued_item(&store, section, "https://a.test/orphan", "Orphan");
    let audit = audit_run(&store, section, ts(100));
    let pending = store
        .insert_verdicts(
            audit.id,
            &[
                verdict(orphaned.id, VerdictAction::Archive, None),
                verdict(orphaned.id, VerdictAction::Delete, None),
            ],
            ts(101),
        )
        .expect("pending verdicts");
    store.delete_item(orphaned.id).expect("delete item");
    for row in &pending {
        assert_eq!(
            store
                .get_verdict(row.id)
                .expect("get verdict")
                .expect("verdict")
                .status,
            VerdictStatus::Dismissed,
            "sibling pending verdict is dismissed with the item"
        );
    }

    // An accepted delete verdict leaves itself accepted and dismisses the
    // still-pending siblings in the same transaction.
    let deleted = queued_item(&store, section, "https://a.test/deleted", "Deleted");
    let delete_run = audit_run(&store, section, ts(200));
    let verdicts = store
        .insert_verdicts(
            delete_run.id,
            &[
                verdict(deleted.id, VerdictAction::Archive, None),
                verdict(deleted.id, VerdictAction::Delete, None),
            ],
            ts(201),
        )
        .expect("delete verdicts");
    store
        .accept_verdict(verdicts[1].id, true, ts(300))
        .expect("delete");
    assert_eq!(
        store
            .get_verdict(verdicts[1].id)
            .expect("get delete")
            .expect("delete")
            .status,
        VerdictStatus::Accepted
    );
    assert_eq!(
        store
            .get_verdict(verdicts[0].id)
            .expect("get sibling")
            .expect("sibling")
            .status,
        VerdictStatus::Dismissed
    );
}

#[test]
fn review_queue_omits_verdicts_whose_item_was_deleted() {
    let (_dir, store) = migrated_store();
    let section = add_section(&store, "AI");

    // A pending verdict loses its item to a delete outside the verdict flow.
    let orphaned = queued_item(&store, section, "https://a.test/orphan", "Orphan");
    let audit = audit_run(&store, section, ts(100));
    let pending = store
        .insert_verdicts(
            audit.id,
            &[verdict(orphaned.id, VerdictAction::Archive, None)],
            ts(101),
        )
        .expect("pending verdict");
    store.delete_item(orphaned.id).expect("delete item");

    // An accepted delete verdict also points at an item that no longer exists.
    let deleted = queued_item(&store, section, "https://a.test/deleted", "Deleted");
    let delete_run = audit_run(&store, section, ts(200));
    let accepted = store
        .insert_verdicts(
            delete_run.id,
            &[verdict(deleted.id, VerdictAction::Delete, None)],
            ts(201),
        )
        .expect("delete verdict");
    store
        .accept_verdict(accepted[0].id, true, ts(300))
        .expect("delete");

    assert_eq!(
        store.list_verdicts(None, None).expect("history").len(),
        2,
        "list_verdicts keeps orphaned history"
    );
    assert_eq!(
        store
            .list_verdicts(None, Some(section))
            .expect("section history")
            .len(),
        0
    );

    let pending_queue = store
        .review_queue(ReviewFilter::Pending)
        .expect("pending queue");
    assert_eq!(pending_queue.verdicts.len(), 0);
    assert!(!pending_queue
        .verdicts
        .iter()
        .any(|row| row.id == pending[0].id));

    let all_queue = store.review_queue(ReviewFilter::All).expect("all queue");
    assert_eq!(all_queue.verdicts.len(), 0);
    assert!(!all_queue
        .verdicts
        .iter()
        .any(|row| row.id == accepted[0].id));
}
