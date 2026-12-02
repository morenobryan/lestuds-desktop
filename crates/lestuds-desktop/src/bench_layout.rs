//! Pure derivations for the Reading Room bench: the moment sentence, the fit bars
//! and the "Other lanes" divider.
//!
//! The controller exposes the ranked entries and the moment; the boards show a little
//! more than that (for example "12 of your 15 min"). Everything here is derived from
//! that existing snapshot data so the render code stays declarative.

use lestuds_core::Place;

/// The heading sentence split around its italic place word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MomentSentence {
    /// Text before the emphasised word, ending in a space where one is needed.
    pub lead: String,
    /// The emphasised place word.
    pub place: &'static str,
}

/// The heading for a moment, such as "15 minutes at the *desk*".
#[must_use]
pub fn moment_sentence(minutes: Option<u32>, place: Place) -> MomentSentence {
    let amount = minutes.map_or_else(
        || "60+ minutes".to_owned(),
        |minutes| {
            if minutes == 1 {
                "1 minute".to_owned()
            } else {
                format!("{minutes} minutes")
            }
        },
    );
    let (preposition, word) = match place {
        Place::Desk => ("at the ", "desk"),
        Place::Phone => ("on the ", "phone"),
        Place::Bed => ("in ", "bed"),
    };
    MomentSentence {
        lead: format!("{amount} {preposition}"),
        place: word,
    }
}

/// How much of a time budget one item's estimate uses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HeroFit {
    /// The item's estimate in minutes.
    pub estimate: u32,
    /// The moment's budget in minutes.
    pub budget: u32,
    /// Filled share of the bar, in `0.0..=1.0`.
    pub fraction: f32,
}

impl HeroFit {
    /// "12 of your 15 min".
    #[must_use]
    pub fn label(&self) -> String {
        format!("{} of your {} min", self.estimate, self.budget)
    }

    /// "3 min to spare", only when the item fits with room left.
    #[must_use]
    pub fn spare_label(&self) -> Option<String> {
        self.budget
            .checked_sub(self.estimate)
            .filter(|spare| *spare > 0)
            .map(|spare| format!("{spare} min to spare"))
    }
}

/// The hero's fit, or `None` when the budget is open or the estimate is unknown.
///
/// An item longer than the budget fills the bar and has no spare time.
#[must_use]
pub fn hero_fit(budget: Option<u32>, estimate: Option<u32>) -> Option<HeroFit> {
    let (budget, estimate) = (budget?, estimate?);
    if budget == 0 || estimate == 0 {
        return None;
    }
    let fraction = (f64::from(estimate) / f64::from(budget)).min(1.0);
    Some(HeroFit {
        estimate,
        budget,
        #[allow(clippy::cast_possible_truncation)] // A share in 0..=1 fits an f32 exactly enough.
        fraction: fraction as f32,
    })
}

/// The share of a row's estimate that the moment's budget covers (`budget / estimate`,
/// capped at 1), or `None` when either is unknown.
#[must_use]
pub fn row_coverage(budget: Option<u32>, estimate: Option<u32>) -> Option<f32> {
    let (budget, estimate) = (budget?, estimate?);
    if estimate == 0 {
        return None;
    }
    let share = (f64::from(budget) / f64::from(estimate)).min(1.0);
    #[allow(clippy::cast_possible_truncation)] // A share in 0..=1 fits an f32 exactly enough.
    Some(share as f32)
}

/// Where the "Other lanes" divider goes in the ranked entries.
///
/// `in_focus_lane` flags each entry, hero first, by whether it belongs to the focus
/// lane. The divider sits before the first non-focus entry that follows the leading
/// run of focus-lane entries, so keyboard order (the entry order) is never changed.
/// With no focus entry first, or no entry after the run, there is no divider.
#[must_use]
pub fn other_lanes_divider(in_focus_lane: &[bool]) -> Option<usize> {
    if !in_focus_lane.first().copied().unwrap_or(false) {
        return None;
    }
    in_focus_lane.iter().position(|focused| !focused)
}

/// Count entries in one lane of the current ranked snapshot.
#[must_use]
pub fn lane_count<T: PartialEq + Copy>(lanes: &[Option<T>], lane: T) -> usize {
    lanes
        .iter()
        .filter(|value| value.as_ref() == Some(&lane))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lane_count_counts_only_matching_ranked_rows() {
        assert_eq!(lane_count(&[Some(1), Some(2), Some(1), None], 1), 2);
        assert_eq!(lane_count(&[Some(1), None], 2), 0);
    }

    #[test]
    fn the_sentence_names_the_time_and_the_place() {
        let desk = moment_sentence(Some(15), Place::Desk);
        assert_eq!(desk.lead, "15 minutes at the ");
        assert_eq!(desk.place, "desk");
        let phone = moment_sentence(Some(5), Place::Phone);
        assert_eq!(phone.lead, "5 minutes on the ");
        assert_eq!(phone.place, "phone");
        let bed = moment_sentence(None, Place::Bed);
        assert_eq!(bed.lead, "60+ minutes in ");
        assert_eq!(bed.place, "bed");
        assert_eq!(
            moment_sentence(Some(1), Place::Desk).lead,
            "1 minute at the "
        );
    }

    #[test]
    fn the_hero_fit_reads_twelve_of_fifteen() -> Result<(), &'static str> {
        let fit = hero_fit(Some(15), Some(12)).ok_or("expected fit")?;
        assert_eq!(fit.label(), "12 of your 15 min");
        assert!((fit.fraction - 0.8).abs() < 1e-6);
        assert_eq!(fit.spare_label().as_deref(), Some("3 min to spare"));
        Ok(())
    }

    #[test]
    fn a_long_item_fills_the_bar_and_has_nothing_to_spare() -> Result<(), &'static str> {
        let fit = hero_fit(Some(15), Some(45)).ok_or("expected fit")?;
        assert!((fit.fraction - 1.0).abs() < f32::EPSILON);
        assert_eq!(fit.spare_label(), None);
        let exact = hero_fit(Some(15), Some(15)).ok_or("expected fit")?;
        assert_eq!(exact.spare_label(), None);
        Ok(())
    }

    #[test]
    fn an_open_budget_or_unknown_estimate_has_no_fit() {
        assert_eq!(hero_fit(None, Some(12)), None);
        assert_eq!(hero_fit(Some(15), None), None);
        assert_eq!(hero_fit(Some(0), Some(12)), None);
        assert_eq!(hero_fit(Some(15), Some(0)), None);
    }

    #[test]
    fn row_bars_show_what_the_budget_covers() {
        // The board's rows: 45 min -> 33%, 61 -> 25%, 40 -> 38%, 90 -> 17%, 450 -> 3%.
        let pct = |estimate| {
            row_coverage(Some(15), Some(estimate)).map(|coverage| (coverage * 100.0).round())
        };
        assert_eq!(pct(45), Some(33.0));
        assert_eq!(pct(61), Some(25.0));
        assert_eq!(pct(40), Some(38.0));
        assert_eq!(pct(90), Some(17.0));
        assert_eq!(pct(450), Some(3.0));
        // Anything shorter than the budget is fully covered.
        assert_eq!(row_coverage(Some(15), Some(10)), Some(1.0));
        assert_eq!(row_coverage(None, Some(10)), None);
        assert_eq!(row_coverage(Some(15), None), None);
        assert_eq!(row_coverage(Some(15), Some(0)), None);
    }

    #[test]
    fn the_divider_follows_the_leading_focus_run() {
        assert_eq!(
            other_lanes_divider(&[true, true, true, false, false]),
            Some(3)
        );
        assert_eq!(
            other_lanes_divider(&[true, true, false, true, false]),
            Some(2)
        );
        assert_eq!(other_lanes_divider(&[true, false, false]), Some(1));
    }

    #[test]
    fn there_is_no_divider_without_a_leading_focus_lane_or_other_lanes() {
        assert_eq!(other_lanes_divider(&[]), None);
        assert_eq!(other_lanes_divider(&[false, false, true]), None);
        assert_eq!(other_lanes_divider(&[true, true]), None);
    }
}
