#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use lestuds_core::priority::{priority_between, rebalance, PriorityError, TAIL_STEP};
use proptest::prelude::*;

#[test]
fn first_item_gets_unit_priority() {
    assert_eq!(priority_between(None, None), Ok(1.0));
}

#[test]
fn tail_and_head_appends() {
    assert_eq!(priority_between(Some(1.0), None), Ok(1.0 + TAIL_STEP));
    assert_eq!(priority_between(None, Some(1.0)), Ok(1.0 - TAIL_STEP));
}

#[test]
fn midpoint_between_two() {
    assert_eq!(priority_between(Some(1.0), Some(2.0)), Ok(1.5));
}

#[test]
fn exhausted_gap_is_reported() {
    let a: f64 = 1.0;
    let b = f64::from_bits(a.to_bits() + 1);
    assert_eq!(
        priority_between(Some(a), Some(b)),
        Err(PriorityError::Exhausted)
    );
}

#[test]
fn inverted_bounds_are_rejected() {
    assert_eq!(
        priority_between(Some(2.0), Some(1.0)),
        Err(PriorityError::InvalidOrder)
    );
}

#[test]
fn equal_bounds_are_rejected() {
    assert_eq!(
        priority_between(Some(2.0), Some(2.0)),
        Err(PriorityError::InvalidOrder)
    );
}

#[test]
fn nonfinite_prev_is_rejected() {
    assert_eq!(
        priority_between(Some(f64::NAN), Some(2.0)),
        Err(PriorityError::NonFinite)
    );
    assert_eq!(
        priority_between(Some(f64::INFINITY), Some(2.0)),
        Err(PriorityError::NonFinite)
    );
    assert_eq!(
        priority_between(Some(f64::NEG_INFINITY), Some(2.0)),
        Err(PriorityError::NonFinite)
    );
}

#[test]
fn nonfinite_next_is_rejected() {
    assert_eq!(
        priority_between(Some(1.0), Some(f64::NAN)),
        Err(PriorityError::NonFinite)
    );
    assert_eq!(
        priority_between(Some(1.0), Some(f64::INFINITY)),
        Err(PriorityError::NonFinite)
    );
    assert_eq!(
        priority_between(Some(1.0), Some(f64::NEG_INFINITY)),
        Err(PriorityError::NonFinite)
    );
}

#[test]
fn nonfinite_tail_append_returns_nonfinite_error() {
    assert_eq!(
        priority_between(Some(f64::INFINITY), None),
        Err(PriorityError::NonFinite)
    );
    assert_eq!(
        priority_between(Some(f64::NEG_INFINITY), None),
        Err(PriorityError::NonFinite)
    );
    assert_eq!(
        priority_between(Some(f64::NAN), None),
        Err(PriorityError::NonFinite)
    );
}

#[test]
fn nonfinite_head_append_returns_nonfinite_error() {
    assert_eq!(
        priority_between(None, Some(f64::INFINITY)),
        Err(PriorityError::NonFinite)
    );
    assert_eq!(
        priority_between(None, Some(f64::NEG_INFINITY)),
        Err(PriorityError::NonFinite)
    );
    assert_eq!(
        priority_between(None, Some(f64::NAN)),
        Err(PriorityError::NonFinite)
    );
}

#[test]
fn rebalance_empty() {
    assert_eq!(rebalance(0), Vec::<f64>::new());
}

#[test]
fn rebalance_one() {
    assert_eq!(rebalance(1), vec![1.0]);
}

#[test]
fn rebalance_many() {
    assert_eq!(rebalance(5), vec![1.0, 2.0, 3.0, 4.0, 5.0]);
}

#[test]
fn tail_append_at_max_is_exhausted() {
    assert_eq!(
        priority_between(Some(f64::MAX), None),
        Err(PriorityError::Exhausted)
    );
}

#[test]
fn head_append_at_min_is_exhausted() {
    assert_eq!(
        priority_between(None, Some(f64::MIN)),
        Err(PriorityError::Exhausted)
    );
}

proptest! {
    #[test]
    fn result_is_strictly_between(prev in any::<f64>(), gap in 1e-6f64..1e6f64) {
        // skip non-finite
        if !prev.is_finite() {
            return Ok(());
        }
        let next = prev + gap;
        if !next.is_finite() {
            return Ok(());
        }
        // When prev is huge relative to gap, addition may be absorbed so next == prev.
        if next <= prev {
            return Ok(());
        }
        match priority_between(Some(prev), Some(next)) {
            Ok(p) => {
                prop_assert!(p > prev, "p={} must be > prev={}", p, prev);
                prop_assert!(p < next, "p={} must be < next={}", p, next);
            }
            Err(PriorityError::Exhausted) => {
                // Gap was too small for f64 to have a midpoint; that's fine.
            }
            Err(e) => {
                // If prev < next and both finite, we should never get InvalidOrder or NonFinite.
                prop_assert!(false, "unexpected error: {:?}", e);
            }
        }
    }

    #[test]
    fn rebalance_is_strictly_increasing(n in 1usize..200) {
        let v = rebalance(n);
        prop_assert!(v.windows(2).all(|w| w[0] < w[1]));
        prop_assert_eq!(v.len(), n);
    }
}
