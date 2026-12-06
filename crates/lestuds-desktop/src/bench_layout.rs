//! Pure derivations for the Bench board: the moment sentence, row status, the fit
//! line, the place column and the "Other lanes" divider.
//!
//! The controller exposes the ranked entries and the moment; the boards show a little
//! more than that (for example "12 of your 15 min"). Everything here is derived from
//! that existing snapshot data so the render code stays declarative.

use lestuds_core::{Medium, Place, PlacePolicy};
use serde::Serialize;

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

/// Where a row stands against the moment: the board's Status column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BoardStatus {
    /// The boarding row: the first ranked item.
    Now,
    /// The estimate fits the budget (or the budget is open, or the estimate unknown).
    Fits,
    /// The estimate is longer than the budget.
    Later,
}

impl BoardStatus {
    /// The chip's word.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Now => "Now",
            Self::Fits => "Fits",
            Self::Later => "Later",
        }
    }
}

/// The status of the ranked row at `index`.
///
/// The first is Now; the rest Fit when their estimate is within the budget. An open
/// budget fits everything, and an unknown estimate cannot be called too long, so it
/// Fits too.
#[must_use]
pub const fn board_status(index: usize, budget: Option<u32>, estimate: Option<u32>) -> BoardStatus {
    if index == 0 {
        return BoardStatus::Now;
    }
    match (budget, estimate) {
        (Some(budget), Some(estimate)) if estimate > budget => BoardStatus::Later,
        _ => BoardStatus::Fits,
    }
}

/// What the boarding row says about the moment under its title: `"Fits your 15 min
/// exactly"`, `"3 min to spare"` or `"15 of 25 min fit"`. `None` when the budget is open
/// or the estimate unknown.
#[must_use]
pub fn fit_line(budget: Option<u32>, estimate: Option<u32>) -> Option<String> {
    let (budget, estimate) = (budget?, estimate?);
    if budget == 0 || estimate == 0 {
        return None;
    }
    Some(match estimate.cmp(&budget) {
        std::cmp::Ordering::Equal => format!("Fits your {budget} min exactly"),
        std::cmp::Ordering::Less => format!("{} min to spare", budget - estimate),
        std::cmp::Ordering::Greater => format!("{budget} of {estimate} min fit"),
    })
}

/// The Place column: every place the medium fits, in desk, phone, bed order,
/// such as `"Desk · Phone"`.
#[must_use]
pub fn places_label(policy: &PlacePolicy, medium: Medium) -> String {
    [
        (Place::Desk, "Desk"),
        (Place::Phone, "Phone"),
        (Place::Bed, "Bed"),
    ]
    .into_iter()
    .filter(|(place, _)| policy.allows(medium, *place))
    .map(|(_, name)| name)
    .collect::<Vec<_>>()
    .join(" · ")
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
    fn the_first_row_is_now_and_the_rest_fit_or_wait() {
        // Budget 15 with estimates 12, 15, 25 and unknown behind the boarding row.
        assert_eq!(board_status(0, Some(15), Some(5)), BoardStatus::Now);
        assert_eq!(board_status(0, Some(15), Some(90)), BoardStatus::Now);
        assert_eq!(board_status(1, Some(15), Some(12)), BoardStatus::Fits);
        assert_eq!(board_status(2, Some(15), Some(15)), BoardStatus::Fits);
        assert_eq!(board_status(3, Some(15), Some(25)), BoardStatus::Later);
        assert_eq!(board_status(4, Some(15), None), BoardStatus::Fits);
    }

    #[test]
    fn an_open_budget_fits_every_row_after_the_first() {
        assert_eq!(board_status(0, None, Some(600)), BoardStatus::Now);
        assert_eq!(board_status(1, None, Some(600)), BoardStatus::Fits);
        assert_eq!(board_status(2, None, None), BoardStatus::Fits);
    }

    #[test]
    fn status_words_are_the_chip_labels() {
        assert_eq!(BoardStatus::Now.label(), "Now");
        assert_eq!(BoardStatus::Fits.label(), "Fits");
        assert_eq!(BoardStatus::Later.label(), "Later");
    }

    #[test]
    fn the_fit_line_names_exact_spare_and_partial_fits() {
        assert_eq!(
            fit_line(Some(15), Some(15)).as_deref(),
            Some("Fits your 15 min exactly")
        );
        assert_eq!(
            fit_line(Some(15), Some(12)).as_deref(),
            Some("3 min to spare")
        );
        assert_eq!(
            fit_line(Some(15), Some(25)).as_deref(),
            Some("15 of 25 min fit")
        );
    }

    #[test]
    fn an_open_budget_or_unknown_estimate_has_no_fit_line() {
        assert_eq!(fit_line(None, Some(12)), None);
        assert_eq!(fit_line(Some(15), None), None);
        assert_eq!(fit_line(Some(0), Some(12)), None);
        assert_eq!(fit_line(Some(15), Some(0)), None);
    }

    #[test]
    fn the_place_column_lists_the_places_each_medium_fits() {
        let policy = PlacePolicy::default();
        assert_eq!(places_label(&policy, Medium::Article), "Desk · Phone");
        assert_eq!(places_label(&policy, Medium::Paper), "Desk");
        assert_eq!(places_label(&policy, Medium::Video), "Desk");
        assert_eq!(places_label(&policy, Medium::Book), "Phone · Bed");
        assert_eq!(places_label(&policy, Medium::Project), "Desk");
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
