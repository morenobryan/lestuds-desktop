//! The calendar prefill rule and its pure types.

#![allow(clippy::expect_used)]

use lestuds_desktop::calendar::{prefill_minutes, BusyInterval, Prefill, HORIZON_MINUTES};
use time::{Duration, OffsetDateTime};

fn now() -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(1_800_000_000).expect("timestamp")
}

fn busy(start_min: i64, end_min: i64) -> BusyInterval {
    BusyInterval {
        start: now() + Duration::minutes(start_min),
        end: now() + Duration::minutes(end_min),
    }
}

fn busy_secs(start: i64, end: i64) -> BusyInterval {
    BusyInterval {
        start: now() + Duration::seconds(start),
        end: now() + Duration::seconds(end),
    }
}

#[test]
fn no_events_is_unbounded() {
    assert_eq!(prefill_minutes(now(), &[]), Prefill::Minutes(None));
}

#[test]
fn bucket_edges_map_to_the_largest_option_that_fits() {
    let cases = [
        (4, Prefill::TooShort),
        (5, Prefill::Minutes(Some(5))),
        (14, Prefill::Minutes(Some(5))),
        (15, Prefill::Minutes(Some(15))),
        (29, Prefill::Minutes(Some(15))),
        (30, Prefill::Minutes(Some(30))),
        (59, Prefill::Minutes(Some(30))),
        (60, Prefill::Minutes(None)),
        (90, Prefill::Minutes(None)),
    ];
    for (gap, expected) in cases {
        assert_eq!(
            prefill_minutes(now(), &[busy(gap, gap + 30)]),
            expected,
            "gap of {gap} minutes"
        );
    }
}

#[test]
fn a_partial_minute_rounds_down() {
    // 4 min 59 s of free time is still under five minutes.
    assert_eq!(
        prefill_minutes(now(), &[busy_secs(299, 900)]),
        Prefill::TooShort
    );
    assert_eq!(
        prefill_minutes(now(), &[busy_secs(300, 900)]),
        Prefill::Minutes(Some(5))
    );
}

#[test]
fn now_inside_a_busy_interval_is_busy() {
    assert_eq!(prefill_minutes(now(), &[busy(-10, 20)]), Prefill::Busy);
    // The start is inclusive, the end exclusive.
    assert_eq!(prefill_minutes(now(), &[busy(0, 20)]), Prefill::Busy);
    assert_eq!(
        prefill_minutes(now(), &[busy(-20, 0)]),
        Prefill::Minutes(None)
    );
}

#[test]
fn overlapping_and_adjacent_intervals_merge() {
    // Adjacent blocks 0-10 and 10-20 cover now, however they are ordered.
    assert_eq!(
        prefill_minutes(now(), &[busy(10, 20), busy(-5, 10)]),
        Prefill::Busy
    );
    // A later block never shortens the gap to the earliest start.
    assert_eq!(
        prefill_minutes(now(), &[busy(45, 50), busy(20, 25), busy(22, 40)]),
        Prefill::Minutes(Some(15))
    );
}

#[test]
fn intervals_are_clipped_to_the_horizon() {
    let horizon = i64::from(HORIZON_MINUTES);
    assert_eq!(HORIZON_MINUTES, 120);
    // Starting at the horizon edge or beyond is outside the window.
    assert_eq!(
        prefill_minutes(now(), &[busy(horizon, horizon + 30)]),
        Prefill::Minutes(None)
    );
    assert_eq!(
        prefill_minutes(now(), &[busy(horizon + 5, horizon + 30)]),
        Prefill::Minutes(None)
    );
    // Just inside it still counts, but 119 minutes is 60+.
    assert_eq!(
        prefill_minutes(now(), &[busy(horizon - 1, horizon + 30)]),
        Prefill::Minutes(None)
    );
}

#[test]
fn past_intervals_are_ignored() {
    assert_eq!(
        prefill_minutes(now(), &[busy(-60, -30), busy(40, 50)]),
        Prefill::Minutes(Some(30))
    );
}

#[test]
fn malformed_intervals_are_ignored() {
    // end <= start, even when "inside" now or imminent.
    assert_eq!(
        prefill_minutes(now(), &[busy(-5, -10), busy(3, 3), busy(7, 2)]),
        Prefill::Minutes(None)
    );
    assert_eq!(
        prefill_minutes(now(), &[busy(3, 3), busy(20, 40)]),
        Prefill::Minutes(Some(15))
    );
}
