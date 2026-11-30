//! File-backed interoperability between the desktop service and the CLI store path.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Barrier;
use std::thread;

use lestuds_core::{ExtractionStatus, Item, ItemId, ItemState, Medium, NewItem, Section, UuidGen};
use lestuds_desktop::DesktopService;
use lestuds_store::{InsertOutcome, JobKind, Store};
use tempfile::tempdir;
use time::{Duration, OffsetDateTime};

const NOW: OffsetDateTime = OffsetDateTime::UNIX_EPOCH;
const URL: &str = "https://example.test/article";

#[test]
fn desktop_open_migrates_the_cli_database_without_seeding_items() {
    let dir = tempdir().unwrap();
    let home = dir.path().join("new-home");
    let desktop = DesktopService::open(&home).unwrap();
    let database = home.join("lestuds.db");
    assert!(database.is_file());
    let cli = Store::open(&database).unwrap();
    assert!(cli.schema_version().unwrap() > 0);
    assert_eq!(desktop.inbox().unwrap(), Vec::<Item>::new());
    assert!(cli.claim_job(NOW).unwrap().is_none());
    assert!(desktop.capture("not a URL", NOW).is_err());
    assert_eq!(desktop.inbox().unwrap(), Vec::<Item>::new());
}

#[test]
fn concurrent_desktop_and_cli_capture_leave_one_canonical_item_and_extract_job() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let cli = Store::open(&home.path().join("lestuds.db")).unwrap();
    let cli_item = article(URL);
    let start = Barrier::new(2);
    let (desktop_outcome, cli_outcome) = thread::scope(|scope| {
        let capture = scope.spawn(|| {
            start.wait();
            desktop.capture("https://EXAMPLE.test/article?utm_source=desktop#top", NOW)
        });
        start.wait();
        let cli_outcome = cli.insert_capture(&cli_item, true).unwrap();
        (capture.join().unwrap().unwrap(), cli_outcome)
    });

    let items = desktop.inbox().unwrap();
    assert_eq!(items.len(), 1);
    let item = items.first().expect("one inbox item");
    assert_eq!(item.url.as_deref(), Some(URL));
    assert_eq!(item.title, URL);
    assert_eq!(item.medium, Medium::Article);
    assert_eq!(item.extraction_status, ExtractionStatus::Pending);
    match cli_outcome {
        InsertOutcome::Created => {
            assert_eq!(item.id, cli_item.id);
            assert_eq!(desktop_outcome, InsertOutcome::Duplicate(item.id));
        }
        InsertOutcome::Duplicate(id) => {
            assert_eq!(id, item.id);
            assert_eq!(desktop_outcome, InsertOutcome::Created);
        }
    }

    assert_eq!(
        extract_job_rows(&cli, item.id),
        1,
        "exactly one persisted extract job row for the captured item"
    );

    let job = cli.claim_job(NOW).unwrap().expect("one due extract job");
    assert_eq!(job.item_id, Some(item.id));
    assert_eq!(job.kind, JobKind::Extract);
    assert!(cli.claim_job(NOW).unwrap().is_none());

    let preceding = article("https://example.test/preceding");
    cli.insert_item(&preceding).unwrap();
    let (_, section) = cli
        .triage_item(&preceding.id.to_string(), "Study", None, &UuidGen, NOW)
        .unwrap();
    desktop.triage(item.id, "Study", Some(12), NOW).unwrap();

    let preceding = cli.get_item(preceding.id).unwrap().unwrap();
    let queued = cli.get_item(item.id).unwrap().unwrap();
    assert_eq!(queued.state, ItemState::Queued);
    assert_eq!(queued.section_id, Some(section.id));
    assert!(queued.priority > preceding.priority);
    assert_eq!(desktop.inbox().unwrap(), Vec::<Item>::new());
}

#[test]
fn concurrent_triage_appends_to_the_existing_lane_tail() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let cli = Store::open(&home.path().join("lestuds.db")).unwrap();
    let first = article("https://example.test/first");
    let other = article("https://example.test/other");
    for item in [&first, &other] {
        assert_eq!(
            cli.insert_capture(item, true).unwrap(),
            InsertOutcome::Created
        );
    }
    let (_, section) = cli
        .triage_item(&first.id.to_string(), "Study", None, &UuidGen, NOW)
        .unwrap();
    assert_eq!(desktop.capture(URL, NOW).unwrap(), InsertOutcome::Created);
    let saved = desktop
        .inbox()
        .unwrap()
        .into_iter()
        .find(|item| item.url.as_deref() == Some(URL))
        .expect("desktop inbox capture");

    let start = Barrier::new(2);
    let later = NOW + Duration::minutes(1);
    thread::scope(|scope| {
        let triage = scope.spawn(|| {
            start.wait();
            desktop.triage(saved.id, "Study", Some(12), later)
        });
        start.wait();
        cli.triage_item(&other.id.to_string(), "Study", None, &UuidGen, later)
            .unwrap();
        triage.join().unwrap().unwrap();
    });

    let first = cli.get_item(first.id).unwrap().unwrap();
    let other = cli.get_item(other.id).unwrap().unwrap();
    let saved = cli.get_item(saved.id).unwrap().unwrap();
    assert_eq!(saved.section_id, Some(section.id));
    assert_eq!(saved.state, ItemState::Queued);
    assert_eq!(saved.est_minutes, Some(12));
    assert_eq!(saved.updated_at, later);
    assert_eq!(other.section_id, Some(section.id));
    assert_eq!(other.state, ItemState::Queued);
    assert!(saved.priority > first.priority);
    assert!(other.priority > first.priority);
    assert!((saved.priority - other.priority).abs() > f64::EPSILON);
    assert_eq!(desktop.inbox().unwrap(), Vec::<Item>::new());
}

#[test]
fn failed_triage_does_not_leave_a_section_or_move_the_inbox_item() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let cli = Store::open(&home.path().join("lestuds.db")).unwrap();
    assert_eq!(desktop.capture(URL, NOW).unwrap(), InsertOutcome::Created);
    let before = desktop.inbox().unwrap();
    let item = before.first().expect("one inbox item");

    assert!(desktop.triage(item.id, "New lane", Some(0), NOW).is_err());

    assert_eq!(cli.list_sections().unwrap(), Vec::<Section>::new());
    assert_eq!(desktop.inbox().unwrap(), before);
}

/// Count every persisted extract job row for an item, including delayed and dead rows
/// that [`Store::claim_job`] cannot see at `NOW`.
fn extract_job_rows(store: &Store, item_id: ItemId) -> i64 {
    store
        .with_reader(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM jobs WHERE item_id = ?1 AND kind = 'extract'",
                [item_id.to_string()],
                |row| row.get(0),
            )
        })
        .unwrap()
}

fn article(url: &str) -> Item {
    Item::new(
        ItemId::new(),
        NewItem {
            url: Some(url.to_owned()),
            title: url.to_owned(),
            medium: Medium::Article,
            section_id: None,
            est_minutes: None,
        },
        NOW,
    )
    .unwrap()
}
