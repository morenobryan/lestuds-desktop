//! Fractional priority arithmetic for ordering items within a lane.
//!
//! Each item carries an `f64` priority; a lane is sorted in ascending order.
//! When a new item is inserted between two neighbours, its priority is the
//! midpoint of the two bounds. When the gap is exhausted (the midpoint
//! collapses onto one of the bounds), [`PriorityError::Exhausted`] signals
//! that the lane must be renumbered via [`rebalance`].

/// Step used when appending after the current tail or before the current head.
///
/// A large step keeps room for many mid-point insertions before exhaustion.
pub const TAIL_STEP: f64 = 1024.0;

/// Errors that can occur when computing a new priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriorityError {
    /// The gap between the two bounds is so small that the midpoint equals one
    /// of them. The caller should renumber the lane with [`rebalance`].
    Exhausted,
    /// The `prev` bound is greater than or equal to the `next` bound.
    InvalidOrder,
    /// One of the bounds (or the computed result) is not finite.
    NonFinite,
}

/// Compute a priority strictly between `prev` and `next`.
///
/// - `(None, None)` returns `1.0` (a new lane's first item).
/// - `(Some(p), None)` returns `p + TAIL_STEP`.
/// - `(None, Some(n))` returns `n - TAIL_STEP`.
/// - `(Some(p), Some(n))` returns the midpoint of `p` and `n`.
///
/// # Errors
///
/// - [`PriorityError::NonFinite`] if any input or the computed result is not
///   finite.
/// - [`PriorityError::InvalidOrder`] when both bounds are given and `prev >=
///   next`.
/// - [`PriorityError::Exhausted`] when both bounds are given and the midpoint
///   equals one of them.
pub fn priority_between(prev: Option<f64>, next: Option<f64>) -> Result<f64, PriorityError> {
    match (prev, next) {
        (None, None) => Ok(1.0),
        (Some(p), None) => {
            if !p.is_finite() {
                return Err(PriorityError::NonFinite);
            }
            let result = p + TAIL_STEP;
            if !result.is_finite() {
                return Err(PriorityError::NonFinite);
            }
            // Absorption at extreme values (e.g. f64::MAX + 1024 == f64::MAX)
            // would yield a duplicate priority; treat as exhaustion.
            #[allow(clippy::float_cmp)]
            if result <= p {
                return Err(PriorityError::Exhausted);
            }
            Ok(result)
        }
        (None, Some(n)) => {
            if !n.is_finite() {
                return Err(PriorityError::NonFinite);
            }
            let result = n - TAIL_STEP;
            if !result.is_finite() {
                return Err(PriorityError::NonFinite);
            }
            // Absorption at extreme values (e.g. f64::MIN - 1024 == f64::MIN)
            // would yield a duplicate priority; treat as exhaustion.
            #[allow(clippy::float_cmp)]
            if result >= n {
                return Err(PriorityError::Exhausted);
            }
            Ok(result)
        }
        (Some(p), Some(n)) => {
            if !p.is_finite() || !n.is_finite() {
                return Err(PriorityError::NonFinite);
            }
            if p >= n {
                return Err(PriorityError::InvalidOrder);
            }
            let mid = p.midpoint(n);
            // Exact equality is intentional: when the midpoint collapses
            // onto a bound, there is no representable f64 between them.
            #[allow(clippy::float_cmp)]
            if mid == p || mid == n {
                return Err(PriorityError::Exhausted);
            }
            Ok(mid)
        }
    }
}

/// Produce `n` evenly spaced priorities starting at `1.0`.
///
/// `rebalance(0)` returns an empty vec; `rebalance(n)` returns
/// `[1.0, 2.0, …, n as f64]`.
#[must_use]
pub fn rebalance(count: usize) -> Vec<f64> {
    // Loss of precision is acceptable: rebalance is for human-sized counts.
    #[allow(clippy::cast_precision_loss)]
    {
        (1..=count).map(|i| i as f64).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_step_value() {
        assert_eq!(TAIL_STEP, 1024.0);
    }

    #[test]
    fn none_none_is_one() {
        assert_eq!(priority_between(None, None), Ok(1.0));
    }

    #[test]
    fn rebalance_zero_is_empty() {
        let v: Vec<f64> = rebalance(0);
        assert_eq!(v, [] as [f64; 0]);
    }
}
