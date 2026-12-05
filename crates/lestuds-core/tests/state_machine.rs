#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_core::item::{Item, ItemState, Medium, NewItem};
use lestuds_core::state::{apply, next_state, ItemEvent, TransitionError};
use lestuds_core::{ItemId, SectionId};
use proptest::prelude::*;
use time::OffsetDateTime;

fn fixed_now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap()
}

fn make_item(section: Option<SectionId>) -> Item {
    let input = NewItem {
        url: Some("https://example.com".to_string()),
        title: "Test".to_string(),
        medium: Medium::Article,
        section_id: section,
        est_minutes: None,
    };
    Item::new(ItemId::new(), input, fixed_now()).unwrap()
}

fn arb_state() -> impl Strategy<Value = ItemState> {
    prop_oneof![
        Just(ItemState::Inbox),
        Just(ItemState::Queued),
        Just(ItemState::Reading),
        Just(ItemState::Done),
        Just(ItemState::Archived),
    ]
}

fn arb_event() -> impl Strategy<Value = ItemEvent> {
    prop_oneof![
        Just(ItemEvent::Triage),
        Just(ItemEvent::Open),
        Just(ItemEvent::PutBack),
        Just(ItemEvent::Complete),
        Just(ItemEvent::Archive),
        Just(ItemEvent::Unarchive),
        Just(ItemEvent::Reopen),
        Just(ItemEvent::ToInbox),
    ]
}

#[test]
fn inbox_triage_moves_to_queued() {
    assert_eq!(
        next_state(ItemState::Inbox, ItemEvent::Triage).unwrap(),
        ItemState::Queued
    );
}

#[test]
fn triage_without_section_is_rejected() {
    let mut item = make_item(None);
    assert_eq!(item.state, ItemState::Inbox);
    let err = apply(&mut item, ItemEvent::Triage, fixed_now()).unwrap_err();
    assert!(matches!(err, TransitionError::MissingSection));
}

#[test]
fn opening_sets_reading_and_last_opened() {
    let section = SectionId::new();
    let mut item = make_item(Some(section));
    assert_eq!(item.state, ItemState::Queued);

    let now = fixed_now();
    apply(&mut item, ItemEvent::Open, now).unwrap();

    assert_eq!(item.state, ItemState::Reading);
    assert_eq!(item.last_opened_at, Some(now));
    assert_eq!(item.started_at, Some(now));
    assert_eq!(item.updated_at, now);
}

#[test]
fn put_back_returns_to_queued() {
    let section = SectionId::new();
    let mut item = make_item(Some(section));
    let now = fixed_now();
    apply(&mut item, ItemEvent::Open, now).unwrap();
    assert_eq!(item.state, ItemState::Reading);

    apply(&mut item, ItemEvent::PutBack, now).unwrap();
    assert_eq!(item.state, ItemState::Queued);
}

#[test]
fn done_reopens_to_queued() {
    let section = SectionId::new();
    let mut item = make_item(Some(section));
    let now = fixed_now();
    apply(&mut item, ItemEvent::Open, now).unwrap();
    apply(&mut item, ItemEvent::Complete, now).unwrap();
    assert_eq!(item.state, ItemState::Done);
    assert!(item.finished_at.is_some());

    apply(&mut item, ItemEvent::Reopen, now).unwrap();
    assert_eq!(item.state, ItemState::Queued);
    assert!(item.finished_at.is_none());
}

#[test]
fn illegal_transitions_are_errors() {
    let err = next_state(ItemState::Inbox, ItemEvent::Complete).unwrap_err();
    assert!(matches!(err, TransitionError::Illegal { .. }));

    let err = next_state(ItemState::Archived, ItemEvent::Open).unwrap_err();
    assert!(matches!(err, TransitionError::Illegal { .. }));
}

#[test]
fn complete_sets_finished_at() {
    let section = SectionId::new();
    let mut item = make_item(Some(section));
    let now = fixed_now();
    apply(&mut item, ItemEvent::Open, now).unwrap();
    apply(&mut item, ItemEvent::Complete, now).unwrap();

    assert_eq!(item.state, ItemState::Done);
    assert_eq!(item.finished_at, Some(now));
}

#[test]
fn triage_clears_snooze() {
    let section = SectionId::new();
    let mut item = make_item(None);
    let now = fixed_now();
    item.snoozed_until = Some(now);
    item.section_id = Some(section);

    apply(&mut item, ItemEvent::Triage, now).unwrap();
    assert_eq!(item.state, ItemState::Queued);
    assert!(item.snoozed_until.is_none());
}

#[test]
fn reopen_clears_snooze() {
    let section = SectionId::new();
    let mut item = make_item(Some(section));
    let now = fixed_now();
    apply(&mut item, ItemEvent::Open, now).unwrap();
    apply(&mut item, ItemEvent::Complete, now).unwrap();
    item.snoozed_until = Some(now);

    apply(&mut item, ItemEvent::Reopen, now).unwrap();
    assert_eq!(item.state, ItemState::Queued);
    assert!(item.snoozed_until.is_none());
}

#[test]
fn reopen_without_section_is_rejected() {
    let mut item = make_item(None);
    let now = fixed_now();
    // Manually move to Done via the state field (since apply requires section)
    item.state = ItemState::Done;

    let err = apply(&mut item, ItemEvent::Reopen, now).unwrap_err();
    assert!(matches!(err, TransitionError::MissingSection));
}

#[test]
fn to_inbox_clears_section() {
    let section = SectionId::new();
    let mut item = make_item(Some(section));
    let now = fixed_now();
    item.state = ItemState::Archived; // Archived -> ToInbox is valid

    apply(&mut item, ItemEvent::ToInbox, now).unwrap();
    assert_eq!(item.state, ItemState::Inbox);
    assert!(item.section_id.is_none());
}

#[test]
fn a_done_item_returns_to_the_inbox_unfinished() {
    let mut item = make_item(Some(SectionId::new()));
    let now = fixed_now();
    item.state = ItemState::Done;
    item.finished_at = Some(now);
    item.progress = 1.0;

    apply(&mut item, ItemEvent::ToInbox, now).unwrap();
    assert_eq!(item.state, ItemState::Inbox);
    assert!(item.section_id.is_none());
    assert!(item.finished_at.is_none());
    assert!(
        (item.progress - 1.0).abs() < f64::EPSILON,
        "reading history is kept"
    );
}

#[test]
fn archive_from_reading_succeeds() {
    let section = SectionId::new();
    let mut item = make_item(Some(section));
    let now = fixed_now();
    apply(&mut item, ItemEvent::Open, now).unwrap();
    apply(&mut item, ItemEvent::Archive, now).unwrap();
    assert_eq!(item.state, ItemState::Archived);
}

#[test]
fn unarchive_from_archived_goes_to_queued() {
    let section = SectionId::new();
    let mut item = make_item(Some(section));
    let now = fixed_now();
    item.state = ItemState::Archived;

    apply(&mut item, ItemEvent::Unarchive, now).unwrap();
    assert_eq!(item.state, ItemState::Queued);
}

#[test]
fn unarchive_without_section_is_rejected() {
    let mut item = make_item(None);
    let now = fixed_now();
    item.state = ItemState::Archived;

    let err = apply(&mut item, ItemEvent::Unarchive, now).unwrap_err();
    assert!(matches!(err, TransitionError::MissingSection));
}

#[test]
fn full_transition_matrix_and_metadata() {
    use ItemEvent::{Archive, Complete, Open, PutBack, Reopen, ToInbox, Triage, Unarchive};
    use ItemState::{Archived, Done, Inbox, Queued, Reading};

    let events = [
        Triage, Open, PutBack, Complete, Archive, Unarchive, Reopen, ToInbox,
    ];
    let cases = [
        (
            Inbox,
            [
                Some(Queued),
                None,
                None,
                None,
                None,
                None,
                None,
                Some(Inbox),
            ],
        ),
        (
            Queued,
            [
                None,
                Some(Reading),
                None,
                Some(Done),
                Some(Archived),
                None,
                None,
                Some(Inbox),
            ],
        ),
        (
            Reading,
            [
                None,
                None,
                Some(Queued),
                Some(Done),
                Some(Archived),
                None,
                None,
                Some(Inbox),
            ],
        ),
        (
            Done,
            [
                None,
                None,
                None,
                None,
                Some(Archived),
                None,
                Some(Queued),
                Some(Inbox),
            ],
        ),
        (
            Archived,
            [
                None,
                None,
                None,
                None,
                None,
                Some(Queued),
                None,
                Some(Inbox),
            ],
        ),
    ];
    let now = fixed_now() + time::Duration::days(1);
    for (from, row) in cases {
        for (event, to) in events.into_iter().zip(row) {
            let mut item = make_item((from != Inbox || event == Triage).then(SectionId::new));
            item.state = from;
            item.progress = 0.5;
            item.position_hint = Some("bookmark".to_string());
            item.last_opened_at = Some(fixed_now());
            item.started_at = Some(fixed_now());
            item.finished_at = Some(fixed_now());
            item.snoozed_until = Some(now + time::Duration::days(1));
            let expected = expected_transition(&item, event, to, now);
            let result = apply(&mut item, event, now);
            if let Some(to) = to {
                assert_eq!(next_state(from, event), Ok(to));
                assert_eq!(result, Ok(()));
            } else {
                assert_eq!(
                    next_state(from, event),
                    Err(TransitionError::Illegal { from, event })
                );
                assert_eq!(result, Err(TransitionError::Illegal { from, event }));
            }
            assert_eq!(item, expected, "{from:?} + {event:?}");
        }
    }
}

fn expected_transition(
    item: &Item,
    event: ItemEvent,
    to: Option<ItemState>,
    now: OffsetDateTime,
) -> Item {
    let mut expected = item.clone();
    if let Some(to) = to {
        expected.state = to;
        expected.updated_at = now;
        match event {
            ItemEvent::Triage => expected.snoozed_until = None,
            ItemEvent::Open => expected.last_opened_at = Some(now),
            ItemEvent::Complete => expected.finished_at = Some(now),
            ItemEvent::Reopen => {
                expected.finished_at = None;
                expected.snoozed_until = None;
            }
            ItemEvent::ToInbox => {
                expected.section_id = None;
                expected.snoozed_until = None;
                expected.finished_at = None;
            }
            _ => {}
        }
    }
    expected
}

proptest! {
    #[test]
    fn every_state_and_event_is_total(s in arb_state(), e in arb_event()) {
        let result = next_state(s, e);
        match result {
            Ok(next) => {
                // The returned state must be one of the five valid states.
                let valid = matches!(
                    next,
                    ItemState::Inbox | ItemState::Queued | ItemState::Reading | ItemState::Done | ItemState::Archived
                );
                prop_assert!(valid, "next_state returned an invalid state");
            }
            Err(TransitionError::Illegal { .. }) => { /* legal error */ }
            Err(other) => {
                // Other errors should not arise from next_state (no section context).
                prop_assert!(false, "unexpected error: {other:?}");
            }
        }
    }

    #[test]
    fn apply_is_only_reachable_from_matching_state(s in arb_state(), e in arb_event()) {
        let section = SectionId::new();
        let mut item = make_item(Some(section));
        item.state = s;
        let now = fixed_now();
        let before = item.clone();

        let result = apply(&mut item, e, now);
        match result {
            Ok(()) => {
                // State must be a valid ItemState.
                let valid = matches!(
                    item.state,
                    ItemState::Inbox | ItemState::Queued | ItemState::Reading | ItemState::Done | ItemState::Archived
                );
                prop_assert!(valid, "apply left item in invalid state");
                // updated_at must have advanced or stayed the same.
                prop_assert!(item.updated_at >= before.updated_at);
            }
            Err(_) => {
                // Item must be unchanged on error.
                prop_assert_eq!(item.state, before.state);
            }
        }
    }
}
