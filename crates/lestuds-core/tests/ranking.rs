#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_core::item::{Item, ItemState, Medium, NewItem};
use lestuds_core::ranking::{
    compose, is_eligible, medium_fits_place, Bench, Moment, Place, PlacePolicy, RankReason,
};
use lestuds_core::section::{Section, SectionKind};
use lestuds_core::{ItemId, SectionId};
use proptest::prelude::*;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

fn ts(s: &str) -> OffsetDateTime {
    OffsetDateTime::parse(s, &Rfc3339).expect("timestamp")
}

fn now() -> OffsetDateTime {
    ts("2026-11-25T10:00:00Z")
}

fn sid(n: u128) -> SectionId {
    SectionId::from(Uuid::from_u128(n))
}

fn iid(n: u128) -> ItemId {
    ItemId::from(Uuid::from_u128(n))
}

fn uid(id: ItemId) -> u128 {
    Uuid::from(id).as_u128()
}

fn section(n: u128, name: &str, position: i32, is_focus: bool) -> Section {
    Section {
        id: sid(n),
        name: name.to_string(),
        kind: SectionKind::Evergreen,
        position,
        is_focus,
    }
}

fn base_item(n: u128, sec: u128, medium: Medium) -> Item {
    let url = match medium {
        Medium::Article | Medium::Paper | Medium::Video => {
            Some("https://example.com/x".to_string())
        }
        Medium::Book | Medium::Project => None,
    };
    Item::new(
        iid(n),
        NewItem {
            url,
            title: format!("item-{n}"),
            medium,
            section_id: Some(sid(sec)),
            est_minutes: None,
        },
        now(),
    )
    .expect("valid item")
}

fn known(n: u128, sec: u128, medium: Medium, priority: f64, est: u32) -> Item {
    let mut item = base_item(n, sec, medium);
    item.state = ItemState::Queued;
    item.priority = priority;
    item.est_minutes = Some(est);
    item
}

fn unknown(n: u128, sec: u128, medium: Medium, priority: f64) -> Item {
    let mut item = base_item(n, sec, medium);
    item.state = ItemState::Queued;
    item.priority = priority;
    item.est_minutes = None;
    item
}

fn reading(n: u128, sec: u128, medium: Medium, opened: Option<&str>, est: Option<u32>) -> Item {
    let mut item = base_item(n, sec, medium);
    item.state = ItemState::Reading;
    item.last_opened_at = opened.map(ts);
    item.est_minutes = est;
    item
}

const fn desk_moment(minutes: Option<u32>) -> Moment {
    Moment {
        minutes,
        place: Place::Desk,
        section: None,
    }
}

fn ids(bench: &Bench) -> Vec<u128> {
    bench.entries.iter().map(|e| uid(e.item_id)).collect()
}

#[test]
fn focus_lane_leases_two_slots_then_one_per_lane() {
    let sections = vec![
        section(1, "ai", 0, true),
        section(2, "sf", 1, false),
        section(3, "bed", 2, false),
    ];
    let mut items = Vec::new();
    for (lane, base) in [(1u32, 11u32), (2, 21), (3, 31)] {
        for k in 0u32..4 {
            items.push(known(
                u128::from(base) + u128::from(k),
                u128::from(lane),
                Medium::Article,
                1.0 + f64::from(k),
                30,
            ));
        }
    }
    let bench = compose(
        &items,
        &sections,
        &desk_moment(Some(30)),
        now(),
        &PlacePolicy::default(),
    );
    assert_eq!(ids(&bench), vec![11, 12, 21, 31, 13]);
    assert_eq!(bench.entries.len(), 5);
}

#[test]
fn reading_items_precede_queued_in_their_lane() {
    let sections = vec![section(1, "ai", 0, true)];
    let mut items = vec![reading(
        1,
        1,
        Medium::Article,
        Some("2026-11-25T09:00:00Z"),
        Some(30),
    )];
    for k in 0u32..3 {
        items.push(known(
            u128::from(10u32) + u128::from(k),
            1,
            Medium::Article,
            1.0 + f64::from(k),
            30,
        ));
    }
    let bench = compose(
        &items,
        &sections,
        &desk_moment(Some(30)),
        now(),
        &PlacePolicy::default(),
    );
    assert_eq!(bench.entries[0].item_id, iid(1));
    assert_eq!(bench.entries[0].reason, RankReason::Reading);
    assert_eq!(ids(&bench), vec![1, 10, 11, 12]);
}

#[test]
fn reading_items_are_ordered_by_most_recently_opened() {
    let sections = vec![section(1, "ai", 0, false)];
    let items = vec![
        reading(1, 1, Medium::Article, Some("2026-11-25T10:00:00Z"), None),
        reading(2, 1, Medium::Article, Some("2026-11-25T11:00:00Z"), None),
    ];
    let bench = compose(
        &items,
        &sections,
        &desk_moment(None),
        now(),
        &PlacePolicy::default(),
    );
    assert_eq!(ids(&bench), vec![2, 1]);
}

#[test]
fn section_filter_returns_only_that_lane() {
    let sections = vec![section(1, "ai", 0, false), section(2, "sf", 1, false)];
    let items = vec![
        known(11, 1, Medium::Article, 1.0, 30),
        known(12, 1, Medium::Article, 2.0, 30),
        known(21, 2, Medium::Article, 1.0, 30),
        known(22, 2, Medium::Article, 2.0, 30),
    ];
    let moment = Moment {
        minutes: Some(30),
        place: Place::Desk,
        section: Some(sid(2)),
    };
    let bench = compose(&items, &sections, &moment, now(), &PlacePolicy::default());
    assert!(bench.entries.iter().all(|e| e.section_id == sid(2)));
    assert_eq!(ids(&bench), vec![21, 22]);
}

#[test]
fn place_filter_counts_excluded_items() {
    let sections = vec![section(1, "ai", 0, false)];
    let items = vec![known(1, 1, Medium::Paper, 1.0, 45)];
    let moment = Moment {
        minutes: None,
        place: Place::Phone,
        section: None,
    };
    let bench = compose(&items, &sections, &moment, now(), &PlacePolicy::default());
    assert_eq!(bench.entries.len(), 0);
    assert_eq!(bench.excluded_by_place, 1);
    assert_eq!(bench.snoozed, 0);
}

#[test]
fn time_fit_is_inclusive_at_the_boundary() {
    let sections = vec![section(1, "ai", 0, false)];
    let items = vec![known(1, 1, Medium::Article, 1.0, 30)];
    let bench = compose(
        &items,
        &sections,
        &desk_moment(Some(30)),
        now(),
        &PlacePolicy::default(),
    );
    assert_eq!(ids(&bench), vec![1]);
}

#[test]
fn snooze_boundary_is_eligible_at_exactly_now() {
    let sections = vec![section(1, "ai", 0, false)];
    let now = now();

    let mut at_now = known(1, 1, Medium::Article, 1.0, 30);
    at_now.snoozed_until = Some(now);
    let bench = compose(
        &[at_now],
        &sections,
        &desk_moment(None),
        now,
        &PlacePolicy::default(),
    );
    assert_eq!(ids(&bench), vec![1]);
    assert_eq!(bench.snoozed, 0);

    let mut after = known(2, 1, Medium::Article, 1.0, 30);
    after.snoozed_until = Some(now + Duration::nanoseconds(1));
    let bench = compose(
        &[after],
        &sections,
        &desk_moment(None),
        now,
        &PlacePolicy::default(),
    );
    assert_eq!(bench.entries.len(), 0);
    assert_eq!(bench.snoozed, 1);
}

#[test]
fn unknown_estimates_rank_below_known_fits_within_a_lane() {
    let sections = vec![section(1, "ai", 0, false)];
    let items = vec![
        unknown(1, 1, Medium::Article, 1.0),
        known(2, 1, Medium::Article, 2.0, 30),
    ];
    let bench = compose(
        &items,
        &sections,
        &desk_moment(Some(30)),
        now(),
        &PlacePolicy::default(),
    );
    assert_eq!(ids(&bench), vec![2, 1]);
    assert_eq!(bench.entries[0].reason, RankReason::KnownFit);
    assert_eq!(bench.entries[1].reason, RankReason::UnknownEstimate);
}

#[test]
fn place_policy_maps_media_to_places() {
    let policy = PlacePolicy::default();
    assert!(policy.allows(Medium::Article, Place::Phone));
    assert!(policy.allows(Medium::Article, Place::Desk));
    assert!(!policy.allows(Medium::Article, Place::Bed));
    assert!(policy.allows(Medium::Paper, Place::Desk));
    assert!(!policy.allows(Medium::Paper, Place::Phone));
    assert!(policy.allows(Medium::Video, Place::Desk));
    assert!(!policy.allows(Medium::Video, Place::Bed));
    assert!(policy.allows(Medium::Book, Place::Bed));
    assert!(policy.allows(Medium::Book, Place::Phone));
    assert!(!policy.allows(Medium::Book, Place::Desk));
    assert!(policy.allows(Medium::Project, Place::Desk));
    assert!(!policy.allows(Medium::Project, Place::Phone));
}

#[test]
fn medium_fits_place_matches_default_policy() {
    assert!(medium_fits_place(Medium::Article, Place::Desk));
    assert!(!medium_fits_place(Medium::Book, Place::Desk));
}

#[test]
fn is_eligible_requires_active_state_and_time() {
    let policy = PlacePolicy::default();
    let moment = desk_moment(Some(30));
    let now = now();

    let mut done = known(1, 1, Medium::Article, 1.0, 30);
    done.state = ItemState::Done;
    assert!(!is_eligible(&done, &moment, now, &policy));

    let too_long = known(2, 1, Medium::Article, 1.0, 45);
    assert!(!is_eligible(&too_long, &moment, now, &policy));

    let fits = known(3, 1, Medium::Article, 1.0, 30);
    assert!(is_eligible(&fits, &moment, now, &policy));
}

fn arb_medium() -> impl Strategy<Value = Medium> {
    prop_oneof![
        Just(Medium::Article),
        Just(Medium::Paper),
        Just(Medium::Video),
        Just(Medium::Book),
        Just(Medium::Project),
    ]
}

fn arb_item() -> impl Strategy<Value = Item> {
    (
        arb_medium(),
        prop_oneof![
            Just(ItemState::Inbox),
            Just(ItemState::Queued),
            Just(ItemState::Reading),
            Just(ItemState::Done),
            Just(ItemState::Archived),
        ],
        prop::option::of(0u32..240),
        prop::option::of(0usize..4),
        -1000.0f64..1000.0f64,
        prop::option::of(-100_000i64..100_000),
        prop::option::of(-100_000i64..100_000),
    )
        .prop_map(
            |(medium, state, est, section_idx, priority, opened, snoozed)| {
                let url = match medium {
                    Medium::Article | Medium::Paper | Medium::Video => {
                        Some("https://example.com/x".to_string())
                    }
                    Medium::Book | Medium::Project => None,
                };
                let section_id = match section_idx {
                    Some(0) => Some(sid(1)),
                    Some(1) => Some(sid(2)),
                    Some(2) => Some(sid(3)),
                    _ => None,
                };
                let base = now();
                let mut item = Item::new(
                    ItemId::new(),
                    NewItem {
                        url,
                        title: "t".to_string(),
                        medium,
                        section_id,
                        est_minutes: est,
                    },
                    base,
                )
                .expect("valid item");
                item.state = state;
                item.priority = priority;
                item.last_opened_at = opened.map(|o| base + Duration::seconds(o));
                item.snoozed_until = snoozed.map(|s| base + Duration::seconds(s));
                item
            },
        )
}

fn arb_section() -> impl Strategy<Value = Section> {
    (1u128..6, 0i32..10, prop::bool::ANY)
        .prop_map(|(id, position, is_focus)| section(id, "s", position, is_focus))
}

proptest! {
    #[test]
    fn composition_is_bounded_and_unique(
        items in prop::collection::vec(arb_item(), 0..40),
        focus in prop::option::of(0usize..3),
        minutes in prop::option::of(0u32..120),
    ) {
        let sections = vec![
            section(1, "s0", 0, focus == Some(0)),
            section(2, "s1", 1, focus == Some(1)),
            section(3, "s2", 2, focus == Some(2)),
        ];
        let moment = Moment { minutes, place: Place::Desk, section: None };
        let now = now();
        let policy = PlacePolicy::default();
        let bench = compose(&items, &sections, &moment, now, &policy);

        prop_assert!(bench.entries.len() <= 5, "too many entries: {}", bench.entries.len());

        let mut seen: Vec<u128> = bench.entries.iter().map(|e| uid(e.item_id)).collect();
        seen.sort_unstable();
        let before = seen.len();
        seen.dedup();
        prop_assert_eq!(before, seen.len(), "duplicate item ids in bench");

        for entry in &bench.entries {
            let item = items.iter().find(|item| item.id == entry.item_id);
            let item = item.expect("entry references a known item");
            prop_assert!(is_eligible(item, &moment, now, &policy));
            prop_assert_eq!(item.section_id, Some(entry.section_id));
        }
    }

    #[test]
    fn temporary_eligibility_is_monotonic(
        item in arb_item(),
        m1 in 0u32..120,
        m2 in 0u32..120,
    ) {
        if m2 <= m1 {
            return Ok(());
        }
        let now = now();
        let policy = PlacePolicy::default();
        let moment1 = Moment { minutes: Some(m1), place: Place::Desk, section: None };
        let moment2 = Moment { minutes: Some(m2), place: Place::Desk, section: None };
        if is_eligible(&item, &moment1, now, &policy) {
            prop_assert!(is_eligible(&item, &moment2, now, &policy));
        }
    }

    #[test]
    fn arbitrary_sections_are_bounded_and_unique(
        items in prop::collection::vec(arb_item(), 0..30),
        mut sections in prop::collection::vec(arb_section(), 0..6),
        minutes in prop::option::of(0u32..240),
    ) {
        sections.sort_by_key(|s| Uuid::from(s.id).as_u128());
        sections.dedup_by(|a, b| a.id == b.id);

        let moment = Moment { minutes, place: Place::Desk, section: None };
        let bench = compose(&items, &sections, &moment, now(), &PlacePolicy::default());

        prop_assert!(bench.entries.len() <= 5);

        let mut seen: Vec<u128> = bench.entries.iter().map(|e| uid(e.item_id)).collect();
        seen.sort_unstable();
        let before = seen.len();
        seen.dedup();
        prop_assert_eq!(before, seen.len());
    }
}

fn later_ids(bench: &Bench) -> Vec<u128> {
    bench.later.iter().map(|e| uid(e.item_id)).collect()
}

#[test]
fn an_over_long_item_lands_in_later_not_entries() {
    let sections = vec![section(1, "ai", 0, false)];
    let items = vec![
        known(1, 1, Medium::Article, 1.0, 12),
        known(2, 1, Medium::Article, 2.0, 25),
    ];
    let bench = compose(
        &items,
        &sections,
        &desk_moment(Some(15)),
        now(),
        &PlacePolicy::default(),
    );
    assert_eq!(ids(&bench), vec![1]);
    assert_eq!(later_ids(&bench), vec![2]);
    assert_eq!(bench.excluded_by_place, 0);
}

#[test]
fn an_open_budget_has_no_later() {
    let sections = vec![section(1, "ai", 0, false)];
    let items = vec![known(1, 1, Medium::Article, 1.0, 600)];
    let bench = compose(
        &items,
        &sections,
        &desk_moment(None),
        now(),
        &PlacePolicy::default(),
    );
    assert_eq!(ids(&bench), vec![1]);
    assert_eq!(bench.later, vec![]);
}

#[test]
fn over_long_items_at_the_wrong_place_or_snoozed_are_not_later() {
    let sections = vec![section(1, "ai", 0, false)];
    // A book is wrong at the desk; it is too long as well, so it counts nowhere.
    let wrong_place = known(1, 1, Medium::Book, 1.0, 90);
    let mut snoozed = known(2, 1, Medium::Article, 2.0, 90);
    snoozed.snoozed_until = Some(now() + Duration::hours(1));
    let bench = compose(
        &[wrong_place, snoozed],
        &sections,
        &desk_moment(Some(15)),
        now(),
        &PlacePolicy::default(),
    );
    assert_eq!(bench.later, vec![]);
    assert_eq!(bench.excluded_by_place, 0);
    assert_eq!(bench.snoozed, 1);
}

#[test]
fn later_is_capped_at_three_in_entry_order_and_honours_the_lane_filter() {
    let sections = vec![section(1, "ai", 0, false), section(2, "ux", 1, false)];
    let items = vec![
        known(1, 1, Medium::Article, 4.0, 40),
        known(2, 1, Medium::Article, 1.0, 50),
        known(3, 1, Medium::Article, 3.0, 60),
        known(4, 1, Medium::Article, 2.0, 70),
        known(5, 2, Medium::Article, 1.0, 80),
    ];
    let bench = compose(
        &items,
        &sections,
        &desk_moment(Some(15)),
        now(),
        &PlacePolicy::default(),
    );
    assert_eq!(bench.entries, vec![]);
    assert_eq!(bench.later.len(), 3);
    // Lane ai first (priority order 2, 4, 3), one per lane first pass then round-robin.
    assert_eq!(later_ids(&bench), vec![2, 5, 4]);
    let filtered = Moment {
        section: Some(sid(1)),
        ..desk_moment(Some(15))
    };
    let bench = compose(&items, &sections, &filtered, now(), &PlacePolicy::default());
    assert_eq!(later_ids(&bench), vec![2, 4, 3]);
}

fn finished(n: u128, sec: u128, opened: &str) -> Item {
    let mut item = reading(n, sec, Medium::Article, Some(opened), Some(10));
    item.progress = 0.95;
    item
}

#[test]
fn finished_items_rank_after_unfinished_ones_that_fit() {
    let sections = vec![section(1, "ai", 0, false)];
    let mut half = reading(
        2,
        1,
        Medium::Article,
        Some("2026-11-01T00:00:00Z"),
        Some(10),
    );
    half.progress = 0.4;
    let items = vec![
        finished(1, 1, "2026-11-24T00:00:00Z"),
        half,
        known(3, 1, Medium::Article, 1.0, 10),
    ];
    let bench = compose(
        &items,
        &sections,
        &desk_moment(Some(15)),
        now(),
        &PlacePolicy::default(),
    );
    assert_eq!(ids(&bench), vec![2, 3, 1]);
}

#[test]
fn a_lone_finished_item_still_boards() {
    let sections = vec![section(1, "ai", 0, false)];
    let items = vec![finished(1, 1, "2026-11-24T00:00:00Z")];
    let bench = compose(
        &items,
        &sections,
        &desk_moment(Some(15)),
        now(),
        &PlacePolicy::default(),
    );
    assert_eq!(ids(&bench), vec![1]);
}

#[test]
fn finished_items_keep_the_focus_quota_among_themselves() {
    let sections = vec![section(1, "ai", 0, true), section(2, "sf", 1, false)];
    let items = vec![
        finished(1, 1, "2026-11-24T00:00:00Z"),
        known(2, 2, Medium::Article, 1.0, 10),
        finished(3, 2, "2026-11-24T00:00:00Z"),
    ];
    let bench = compose(
        &items,
        &sections,
        &desk_moment(Some(15)),
        now(),
        &PlacePolicy::default(),
    );
    assert_eq!(ids(&bench), vec![2, 1, 3]);
}

#[test]
fn finished_items_trail_the_filtered_lane_too() {
    let sections = vec![section(1, "ai", 0, true)];
    let items = vec![
        finished(1, 1, "2026-11-24T00:00:00Z"),
        known(2, 1, Medium::Article, 1.0, 10),
    ];
    let moment = Moment {
        minutes: Some(15),
        place: Place::Desk,
        section: Some(sid(1)),
    };
    let bench = compose(&items, &sections, &moment, now(), &PlacePolicy::default());
    assert_eq!(ids(&bench), vec![2, 1]);
}
