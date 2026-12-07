//! File-backed interoperability between the desktop service and the CLI store path.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::assert_is_empty)]

use std::sync::Barrier;
use std::thread;

use lestuds_core::{
    ExtractionStatus, Item, ItemId, ItemState, Medium, Moment, NewItem, Place, Section, SectionId,
    SectionKind, UuidGen,
};
use lestuds_desktop::{BenchSnapshot, DesktopError, DesktopService};
use lestuds_store::{InsertOutcome, JobKind, MoveDirection, MoveOutcome, Store, StoreError};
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
fn capture_as_saves_the_given_medium() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    assert_eq!(
        desktop
            .capture_as("https://example.test/a-book", Medium::Book, NOW)
            .unwrap(),
        InsertOutcome::Created
    );
    let mediums: Vec<_> = desktop
        .inbox()
        .unwrap()
        .iter()
        .map(|item| item.medium)
        .collect();
    assert_eq!(mediums, vec![Medium::Book]);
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
    // The estimated desktop item leads; the unestimated CLI item follows in
    // the unknown-estimate group.
    let lane = cli.lane_items(section.id).unwrap();
    assert_eq!(
        lane.iter().map(|row| row.id).collect::<Vec<_>>(),
        vec![item.id, preceding.id]
    );
    assert_eq!(desktop.inbox().unwrap(), Vec::<Item>::new());
}

#[test]
fn concurrent_triage_files_each_item_in_its_estimate_group() {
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
    // The desktop item has an estimate and leads; the two unestimated items
    // keep their tail order behind it.
    let lane = cli.lane_items(section.id).unwrap();
    assert_eq!(
        lane.iter().map(|row| row.id).collect::<Vec<_>>(),
        vec![saved.id, first.id, other.id]
    );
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

#[test]
fn bench_filters_by_five_fifteen_thirty_and_sixty_plus() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let cli = Store::open(&home.path().join("lestuds.db")).unwrap();
    let lane = create_section(&cli, "Study", 0);

    let five = queued(&lane, "five", Some(5), 1.0, NOW);
    let ten = queued(&lane, "ten", Some(10), 2.0, NOW);
    let thirty = queued(&lane, "thirty", Some(30), 3.0, NOW);
    let forty_five = queued(&lane, "forty-five", Some(45), 4.0, NOW);
    let unknown = queued(&lane, "unknown", None, 5.0, NOW);
    for item in [&five, &ten, &thirty, &forty_five, &unknown] {
        cli.insert_item(item).unwrap();
    }

    let bench = |minutes: Option<u32>| {
        desktop
            .bench(
                &Moment {
                    minutes,
                    place: Place::Desk,
                    section: None,
                },
                NOW,
            )
            .unwrap()
    };

    assert_eq!(entry_ids(&bench(Some(5))), vec![five.id, unknown.id]);
    assert_eq!(
        entry_ids(&bench(Some(15))),
        vec![five.id, ten.id, unknown.id]
    );
    assert_eq!(
        entry_ids(&bench(Some(30))),
        vec![five.id, ten.id, thirty.id, unknown.id]
    );
    assert_eq!(
        entry_ids(&bench(None)),
        vec![five.id, ten.id, thirty.id, forty_five.id, unknown.id]
    );
}

#[test]
fn bench_sixty_plus_includes_items_longer_than_sixty_minutes() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let cli = Store::open(&home.path().join("lestuds.db")).unwrap();
    let lane = create_section(&cli, "Study", 0);
    let ninety = queued(&lane, "ninety", Some(90), 1.0, NOW);
    cli.insert_item(&ninety).unwrap();

    let bench = |minutes: Option<u32>| {
        desktop
            .bench(
                &Moment {
                    minutes,
                    place: Place::Desk,
                    section: None,
                },
                NOW,
            )
            .unwrap()
    };

    assert_eq!(entry_ids(&bench(Some(60))), Vec::<ItemId>::new());
    assert_eq!(entry_ids(&bench(None)), vec![ninety.id]);
}

#[test]
fn bench_honours_the_moment_section_filter() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let cli = Store::open(&home.path().join("lestuds.db")).unwrap();
    let first = create_section(&cli, "First", 0);
    let second = create_section(&cli, "Second", 1);

    let first_item = queued(&first, "first", Some(5), 0.1, NOW);
    let second_one = queued(&second, "second one", Some(5), 1.0, NOW);
    let second_two = queued(&second, "second two", Some(5), 2.0, NOW);
    for item in [&first_item, &second_one, &second_two] {
        cli.insert_item(item).unwrap();
    }

    let snapshot = desktop
        .bench(
            &Moment {
                minutes: None,
                place: Place::Desk,
                section: Some(second.id),
            },
            NOW,
        )
        .unwrap();

    assert_eq!(entry_ids(&snapshot), vec![second_one.id, second_two.id]);
    assert!(snapshot
        .bench
        .entries
        .iter()
        .all(|entry| entry.section_id == second.id));
    assert_eq!(
        snapshot.row(second_one.id).unwrap().section_name.as_deref(),
        Some("Second")
    );
    assert!(snapshot.row(first_item.id).is_none());
}

#[test]
fn snoozed_item_becomes_eligible_exactly_at_expiry() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let cli = Store::open(&home.path().join("lestuds.db")).unwrap();
    let lane = create_section(&cli, "Study", 0);
    let item = queued(&lane, "snoozed", Some(5), 1.0, NOW);
    cli.insert_item(&item).unwrap();

    let until = NOW + Duration::minutes(10);
    desktop.snooze(item.id, until, NOW).unwrap();
    let stored = cli.get_item(item.id).unwrap().unwrap();
    assert_eq!(stored.snoozed_until, Some(until));
    assert_eq!(stored.state, ItemState::Queued);

    let moment = Moment {
        minutes: Some(5),
        place: Place::Desk,
        section: None,
    };
    let just_before = desktop
        .bench(&moment, until - Duration::nanoseconds(1))
        .unwrap();
    assert_eq!(entry_ids(&just_before), Vec::<ItemId>::new());
    assert_eq!(just_before.bench.snoozed, 1);

    let at_expiry = desktop.bench(&moment, until).unwrap();
    assert_eq!(entry_ids(&at_expiry), vec![item.id]);
    assert_eq!(at_expiry.bench.snoozed, 0);
}

#[test]
fn completion_reveals_the_next_eligible_row() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let cli = Store::open(&home.path().join("lestuds.db")).unwrap();
    let lane = create_section(&cli, "Study", 0);

    let first = queued(&lane, "first", Some(10), 1.0, NOW);
    let second = queued(&lane, "second", Some(10), 2.0, NOW);
    let third = queued(&lane, "third", Some(10), 3.0, NOW);
    for item in [&first, &second, &third] {
        cli.insert_item(item).unwrap();
    }
    let moment = Moment {
        minutes: Some(15),
        place: Place::Desk,
        section: None,
    };

    let before = desktop.bench(&moment, NOW).unwrap();
    assert_eq!(entry_ids(&before), vec![first.id, second.id, third.id]);
    let selected = before
        .bench
        .entries
        .iter()
        .position(|entry| entry.item_id == first.id)
        .unwrap();

    desktop.complete(first.id, NOW).unwrap();
    let after = desktop.bench(&moment, NOW).unwrap();
    assert_eq!(entry_ids(&after), vec![second.id, third.id]);
    assert_eq!(successor(&after, selected), Some(second.id));

    let completed = cli.get_item(first.id).unwrap().unwrap();
    assert_eq!(completed.state, ItemState::Done);
    assert_eq!(completed.finished_at, Some(NOW));
    assert_eq!(completed.updated_at, NOW);

    let last = after
        .bench
        .entries
        .iter()
        .position(|entry| entry.item_id == third.id)
        .unwrap();
    desktop.complete(third.id, NOW).unwrap();
    let remaining = desktop.bench(&moment, NOW).unwrap();
    assert_eq!(entry_ids(&remaining), vec![second.id]);
    assert_eq!(successor(&remaining, last), Some(second.id));
}

#[test]
fn bench_ranks_across_all_store_pages() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let cli = Store::open(&home.path().join("lestuds.db")).unwrap();
    let lane = create_section(&cli, "Study", 0);

    // The best queued item is the oldest, so a one-page implementation would
    // never see it: the default page is ordered newest first.
    let needle = queued(&lane, "needle", Some(10), 0.0, NOW);
    cli.insert_item(&needle).unwrap();
    for index in 0..100 {
        let item = queued(
            &lane,
            &format!("queued-{index}"),
            Some(10),
            1.0 + f64::from(index),
            NOW + Duration::seconds(i64::from(index) + 1),
        );
        cli.insert_item(&item).unwrap();
    }

    // A full page of reading books is filtered out by place, but the count only
    // reaches 101 when every reading page was loaded.
    for index in 0..101 {
        let offset = Duration::seconds(i64::from(index) + 1_000);
        let mut item = Item::new(
            ItemId::new(),
            NewItem {
                url: None,
                title: format!("book-{index}"),
                medium: Medium::Book,
                section_id: Some(lane.id),
                est_minutes: Some(10),
            },
            NOW + offset,
        )
        .unwrap();
        item.state = ItemState::Reading;
        item.last_opened_at = Some(NOW + offset);
        cli.insert_item(&item).unwrap();
    }

    let snapshot = desktop
        .bench(
            &Moment {
                minutes: None,
                place: Place::Desk,
                section: None,
            },
            NOW,
        )
        .unwrap();

    assert_eq!(
        snapshot.bench.entries.first().map(|entry| entry.item_id),
        Some(needle.id)
    );
    assert_eq!(snapshot.bench.excluded_by_place, 101);
    assert_eq!(
        snapshot.better_place, None,
        "no other place hides fewer items than the desk does here"
    );
}

#[test]
fn complete_and_snooze_preserve_edits_from_another_handle() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let cli = Store::open(&home.path().join("lestuds.db")).unwrap();
    let lane = create_section(&cli, "Study", 0);
    let to_complete = queued(&lane, "complete me", Some(10), 1.0, NOW);
    let to_snooze = queued(&lane, "snooze me", Some(10), 2.0, NOW);
    for item in [&to_complete, &to_snooze] {
        cli.insert_item(item).unwrap();
    }
    let later = NOW + Duration::hours(1);
    let until = NOW + Duration::hours(2);

    // The CLI-equivalent handle edits unrelated fields before each desktop
    // action commits. The narrow writes must not overwrite them.
    let mut edited = cli.get_item(to_complete.id).unwrap().unwrap();
    edited.title = "edited complete title".to_owned();
    edited.notes = Some("complete notes".to_owned());
    edited.est_minutes = Some(2);
    edited.priority = 9.5;
    edited.updated_at = later;
    cli.update_item(&edited).unwrap();

    let mut edited = cli.get_item(to_snooze.id).unwrap().unwrap();
    edited.title = "edited snooze title".to_owned();
    edited.notes = Some("snooze notes".to_owned());
    edited.est_minutes = Some(3);
    edited.priority = 8.5;
    edited.updated_at = later;
    cli.update_item(&edited).unwrap();

    desktop.complete(to_complete.id, NOW).unwrap();
    desktop.snooze(to_snooze.id, until, NOW).unwrap();

    let completed = cli.get_item(to_complete.id).unwrap().unwrap();
    assert_eq!(completed.state, ItemState::Done);
    assert_eq!(completed.finished_at, Some(NOW));
    assert_eq!(completed.updated_at, later);
    assert_eq!(completed.title, "edited complete title");
    assert_eq!(completed.notes.as_deref(), Some("complete notes"));
    assert_eq!(completed.est_minutes, Some(2));
    assert_eq!(completed.priority, 9.5);

    let snoozed = cli.get_item(to_snooze.id).unwrap().unwrap();
    assert_eq!(snoozed.state, ItemState::Queued);
    assert_eq!(snoozed.snoozed_until, Some(until));
    assert_eq!(snoozed.updated_at, later);
    assert_eq!(snoozed.title, "edited snooze title");
    assert_eq!(snoozed.notes.as_deref(), Some("snooze notes"));
    assert_eq!(snoozed.est_minutes, Some(3));
    assert_eq!(snoozed.priority, 8.5);
}

#[test]
fn actions_reject_unknown_ids_and_illegal_states() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let cli = Store::open(&home.path().join("lestuds.db")).unwrap();
    let later = NOW + Duration::hours(1);

    let missing = ItemId::new();
    assert!(matches!(
        desktop.complete(missing, NOW),
        Err(DesktopError::Store(StoreError::NotFound))
    ));
    assert!(matches!(
        desktop.snooze(missing, later, NOW),
        Err(DesktopError::Store(StoreError::NotFound))
    ));

    let inbox = article("https://example.test/inbox");
    cli.insert_item(&inbox).unwrap();
    assert!(matches!(
        desktop.complete(inbox.id, NOW),
        Err(DesktopError::Store(StoreError::Transition(_)))
    ));
    assert!(matches!(
        desktop.snooze(inbox.id, later, NOW),
        Err(DesktopError::Store(StoreError::SnoozeNotAllowed(
            ItemState::Inbox
        )))
    ));

    let lane = create_section(&cli, "Study", 0);
    let queued_item = queued(&lane, "queued", Some(5), 1.0, NOW);
    cli.insert_item(&queued_item).unwrap();
    desktop.complete(queued_item.id, NOW).unwrap();
    assert!(matches!(
        desktop.complete(queued_item.id, NOW),
        Err(DesktopError::Store(StoreError::Transition(_)))
    ));
    assert!(matches!(
        desktop.snooze(queued_item.id, later, NOW),
        Err(DesktopError::Store(StoreError::SnoozeNotAllowed(
            ItemState::Done
        )))
    ));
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

#[test]
fn desktop_capture_honours_auto_file_and_the_inbox_fallback() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    let lane = create_section(&store, "Study", 0);

    let mut config = lestuds_store::Config::load(home.path()).unwrap();
    config.auto_file_captures = true;
    config.default_section_id = Some(lane.id);
    config.save(home.path()).unwrap();

    assert_eq!(
        desktop
            .capture("https://example.test/auto-filed", NOW)
            .unwrap(),
        InsertOutcome::Created
    );
    let filed = store
        .list_items(&lestuds_store::ItemFilter::default())
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.url.as_deref() == Some("https://example.test/auto-filed"))
        .expect("auto-filed capture");
    assert_eq!(filed.state, ItemState::Queued);
    assert_eq!(filed.section_id, Some(lane.id));

    config.auto_file_captures = false;
    config.save(home.path()).unwrap();
    assert_eq!(
        desktop.capture("https://example.test/inbox", NOW).unwrap(),
        InsertOutcome::Created
    );
    let inbox = store
        .list_items(&lestuds_store::ItemFilter::default())
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.url.as_deref() == Some("https://example.test/inbox"))
        .expect("inbox capture");
    assert_eq!(inbox.state, ItemState::Inbox);
    assert_eq!(inbox.section_id, None);
}

#[test]
fn desktop_set_focus_moves_or_clears_the_single_focus() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    let first = create_section(&store, "Study", 0);
    let second = create_section(&store, "Read", 1);

    desktop.set_focus(Some(first.id)).unwrap();
    let focused: Vec<SectionId> = store
        .list_sections()
        .unwrap()
        .into_iter()
        .filter(|section| section.is_focus)
        .map(|section| section.id)
        .collect();
    assert_eq!(focused, vec![first.id]);

    desktop.set_focus(Some(second.id)).unwrap();
    let focused: Vec<SectionId> = store
        .list_sections()
        .unwrap()
        .into_iter()
        .filter(|section| section.is_focus)
        .map(|section| section.id)
        .collect();
    assert_eq!(focused, vec![second.id]);

    desktop.set_focus(None).unwrap();
    assert!(store
        .list_sections()
        .unwrap()
        .iter()
        .all(|section| !section.is_focus));
}

#[test]
fn desktop_move_item_passes_every_outcome_through() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    let lane = create_section(&store, "Study", 0);
    let first = queued(&lane, "first", Some(5), 1.0, NOW);
    let second = queued(&lane, "second", Some(5), 2.0, NOW);
    let unknown = queued(&lane, "unknown", None, 3.0, NOW);
    for item in [&first, &second, &unknown] {
        store.insert_item(item).unwrap();
    }

    assert_eq!(
        desktop.move_item(first.id, MoveDirection::Down).unwrap(),
        MoveOutcome::Moved
    );
    assert_eq!(
        store
            .lane_items(lane.id)
            .unwrap()
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>(),
        vec![second.id, first.id, unknown.id]
    );
    assert_eq!(
        desktop.move_item(first.id, MoveDirection::Down).unwrap(),
        MoveOutcome::EstimateGroupBoundary
    );
    assert_eq!(
        desktop.move_item(second.id, MoveDirection::Up).unwrap(),
        MoveOutcome::AtLaneEdge
    );
}

#[test]
fn desktop_triage_many_files_the_batch_in_input_order() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    let first = article("https://example.test/batch-first");
    let second = article("https://example.test/batch-second");
    for item in [&first, &second] {
        store.insert_item(item).unwrap();
    }

    let (count, section) = desktop
        .triage_many(&[first.id, second.id], "  Study  ", Some(9), NOW)
        .unwrap();

    assert_eq!(count, 2);
    assert_eq!(section.name, "Study");
    let lane = store.lane_items(section.id).unwrap();
    assert_eq!(
        lane.iter().map(|item| item.id).collect::<Vec<_>>(),
        vec![first.id, second.id]
    );
    assert!(lane.iter().all(|item| item.est_minutes == Some(9)));
    assert!(store
        .list_items(&lestuds_store::ItemFilter::default())
        .unwrap()
        .items
        .iter()
        .all(|item| item.state != ItemState::Inbox));
}

#[test]
fn desktop_triage_many_writes_no_lane_when_an_item_is_invalid() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    let inbox = article("https://example.test/batch-valid");
    let queued_lane = create_section(&store, "Existing", 0);
    let queued_item = queued(&queued_lane, "already queued", Some(5), 1.0, NOW);
    store.insert_item(&inbox).unwrap();
    store.insert_item(&queued_item).unwrap();

    let result = desktop.triage_many(&[inbox.id, queued_item.id], "Study", None, NOW);

    assert!(result.is_err());
    assert!(store
        .list_sections()
        .unwrap()
        .iter()
        .all(|section| section.name != "Study"));
    assert_eq!(
        store.get_item(inbox.id).unwrap().unwrap().state,
        ItemState::Inbox
    );
    assert_eq!(
        store.get_item(queued_item.id).unwrap().unwrap().state,
        ItemState::Queued
    );
}

#[test]
fn desktop_search_enriches_fts_hits_with_display_fields() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    let section = create_section(&store, "Study", 0);

    let title = "Rust Ownership Notes";
    let article = Item::new(
        ItemId::new(),
        NewItem {
            url: Some("https://example.test/rust".to_owned()),
            title: title.to_owned(),
            medium: Medium::Article,
            section_id: Some(section.id),
            est_minutes: Some(18),
        },
        NOW,
    )
    .unwrap();
    store.insert_item(&article).unwrap();
    store
        .put_content(
            article.id,
            &lestuds_store::Content {
                html: "<p>ownership</p>".to_owned(),
                text: "Ownership and borrowing keep the heap honest.".to_owned(),
                word_count: 8,
            },
        )
        .unwrap();

    let book = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: "The Rust Book".to_owned(),
            medium: Medium::Book,
            section_id: Some(section.id),
            est_minutes: Some(240),
        },
        NOW,
    )
    .unwrap();
    store.insert_item(&book).unwrap();

    let rows = desktop.search("rust", 20).unwrap();
    assert_eq!(rows.len(), 2, "two enriched hits: {rows:?}");

    let article_row = rows
        .iter()
        .find(|row| row.item_id == article.id)
        .expect("article hit");
    assert_eq!(article_row.title, title);
    assert_eq!(article_row.medium, Medium::Article);
    assert_eq!(article_row.est_minutes, Some(18));
    assert_eq!(article_row.section.as_deref(), Some("Study"));
    assert!(
        article_row.snippet.to_lowercase().contains("ownership"),
        "snippet keeps the body context: {:?}",
        article_row.snippet
    );
    assert!(article_row.score.is_finite());

    let book_row = rows
        .iter()
        .find(|row| row.item_id == book.id)
        .expect("book hit");
    assert_eq!(book_row.medium, Medium::Book);
    assert_eq!(book_row.est_minutes, Some(240));
    assert_eq!(book_row.section.as_deref(), Some("Study"));
}

#[test]
fn desktop_search_is_empty_for_blank_queries_and_honors_the_limit() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    assert!(desktop.search("   ", 20).unwrap().is_empty());

    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    for title in ["alpha one", "beta one", "gamma one"] {
        let item = Item::new(
            ItemId::new(),
            NewItem {
                url: None,
                title: title.to_owned(),
                medium: Medium::Project,
                section_id: None,
                est_minutes: None,
            },
            NOW,
        )
        .unwrap();
        store.insert_item(&item).unwrap();
    }
    assert_eq!(desktop.search("one", 2).unwrap().len(), 2);
}

#[test]
fn desktop_search_lists_done_and_archived_items_after_live_ones() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    let section = create_section(&store, "Study", 0);

    let live = queued(&section, "Rust Queued", Some(9), 1.0, NOW);
    let mut done = queued(&section, "Rust Done", Some(9), 2.0, NOW);
    done.state = ItemState::Done;
    let mut archived = queued(&section, "Rust Archived", Some(9), 3.0, NOW);
    archived.state = ItemState::Archived;
    for item in [&live, &done, &archived] {
        store.insert_item(item).unwrap();
    }

    let rows = desktop.search("rust", 20).unwrap();
    assert_eq!(rows.len(), 3, "every match: {rows:?}");
    let first = rows.first().expect("a live row");
    assert_eq!(first.item_id, live.id, "live rows lead");
    assert_eq!(first.state, ItemState::Queued);
    let finished: Vec<_> = rows
        .iter()
        .skip(1)
        .map(|row| (row.item_id, row.state))
        .collect();
    assert!(
        finished.contains(&(done.id, ItemState::Done)),
        "{finished:?}"
    );
    assert!(
        finished.contains(&(archived.id, ItemState::Archived)),
        "{finished:?}"
    );

    let first_only = desktop.search("rust", 1).unwrap();
    assert_eq!(
        first_only.iter().map(|row| row.item_id).collect::<Vec<_>>(),
        vec![live.id],
        "the limit keeps the live rows first"
    );
}

#[test]
fn desktop_search_does_not_shrink_the_page_when_dead_hits_lead() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let store = Store::open(&home.path().join("lestuds.db")).unwrap();
    let section = create_section(&store, "Study", 0);

    // Dense dead matches must not consume the two live result slots.
    for (index, title) in ["Rust Rust Done", "Rust Rust Archived", "Rust Done"]
        .into_iter()
        .enumerate()
    {
        let mut item = queued(
            &section,
            title,
            Some(9),
            f64::from(u32::try_from(index).unwrap_or(0)),
            NOW,
        );
        item.state = if index == 1 {
            ItemState::Archived
        } else {
            ItemState::Done
        };
        store.insert_item(&item).unwrap();
        store
            .put_content(
                item.id,
                &lestuds_store::Content {
                    html: "<p>rust</p>".to_owned(),
                    text: "rust rust rust rust rust".to_owned(),
                    word_count: 5,
                },
            )
            .unwrap();
    }
    let first_live = queued(&section, "Rust Live One", Some(9), 10.0, NOW);
    let second_live = queued(&section, "Rust Live Two", Some(9), 11.0, NOW);
    for item in [&first_live, &second_live] {
        store.insert_item(item).unwrap();
    }

    let rows = desktop.search("rust", 2).unwrap();
    assert_eq!(rows.len(), 2, "the page stays full: {rows:?}");
    assert_eq!(rows.first().map(|row| row.item_id), Some(first_live.id));
    assert!(rows.iter().any(|row| row.item_id == second_live.id));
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

fn create_section(store: &Store, name: &str, position: i32) -> Section {
    let section = Section {
        id: SectionId::new(),
        name: name.to_owned(),
        kind: SectionKind::Evergreen,
        position,
        is_focus: false,
        colour: None,
    };
    store.insert_section(&section).unwrap();
    section
}

fn queued(
    section: &Section,
    title: &str,
    est_minutes: Option<u32>,
    priority: f64,
    at: OffsetDateTime,
) -> Item {
    let mut item = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: title.to_owned(),
            medium: Medium::Project,
            section_id: Some(section.id),
            est_minutes,
        },
        at,
    )
    .unwrap();
    item.priority = priority;
    item
}

fn entry_ids(snapshot: &BenchSnapshot) -> Vec<ItemId> {
    snapshot
        .bench
        .entries
        .iter()
        .map(|entry| entry.item_id)
        .collect()
}

/// The selection rule after a row disappears: the row now at the old index, or
/// the preceding row when the removed row was last.
fn successor(snapshot: &BenchSnapshot, index: usize) -> Option<ItemId> {
    snapshot
        .bench
        .entries
        .get(index)
        .or_else(|| {
            index
                .checked_sub(1)
                .and_then(|i| snapshot.bench.entries.get(i))
        })
        .map(|entry| entry.item_id)
}

#[test]
fn bench_offers_the_place_that_hides_the_fewest_items() {
    let home = tempdir().unwrap();
    let desktop = DesktopService::open(home.path()).unwrap();
    let cli = Store::open(&home.path().join("lestuds.db")).unwrap();
    let lane = create_section(&cli, "Study", 0);
    let mut book = Item::new(
        ItemId::new(),
        NewItem {
            url: None,
            title: "a book".to_owned(),
            medium: Medium::Book,
            section_id: Some(lane.id),
            est_minutes: Some(10),
        },
        NOW,
    )
    .unwrap();
    book.state = ItemState::Reading;
    book.last_opened_at = Some(NOW);
    cli.insert_item(&book).unwrap();

    let at = |place| {
        desktop
            .bench(
                &Moment {
                    minutes: None,
                    place,
                    section: None,
                },
                NOW,
            )
            .unwrap()
    };
    let desk = at(Place::Desk);
    assert_eq!(desk.bench.excluded_by_place, 1);
    assert_eq!(desk.better_place, Some(Place::Phone));
    let phone = at(Place::Phone);
    assert_eq!(phone.bench.excluded_by_place, 0);
    assert_eq!(phone.better_place, None);
}
