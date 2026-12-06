//! The Bench screen.

use lestuds_core::{ExtractionStatus, ItemId, ItemState, Medium, Place};
use serde::Serialize;

use super::{medium_caps, status_word, Hint, Segment};
use crate::app::AppState;
use crate::bench_layout::{
    hero_fit, lane_count, moment_sentence, other_lanes_divider, row_coverage,
};
use crate::calendar::MomentSource;
use crate::service::BenchRow;

/// One lane tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaneTab {
    /// The lane's id.
    pub id: String,
    /// The lane's name.
    pub name: String,
    /// Whether this lane is the committed focus.
    pub is_focus: bool,
    /// How many ranked rows sit in the lane.
    pub count: usize,
    /// Whether the bench is filtered to this lane.
    pub chosen: bool,
}

/// The "up next" card.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchHero {
    /// The item.
    pub id: String,
    /// The title.
    pub title: String,
    /// The medium, for its colour.
    pub medium: Medium,
    /// The medium's upper-case caption.
    pub medium_caps: String,
    /// The lane caption, starred when in the focus lane.
    pub section_tag: String,
    /// Whether the item is in the focus lane.
    pub in_focus: bool,
    /// The lifecycle word in caps (`"READING"`), for the caps row; `None` when queued.
    pub state_caps: Option<String>,
    /// Only what is not the default: `"extracting · 35%"`. `None` when nothing differs.
    pub status_line: Option<String>,
    /// `Open in Reader` for an article, otherwise `Open`.
    pub open_label: String,
    /// `"12 of your 15 min"`.
    pub fit_label: Option<String>,
    /// The fit bar's fill.
    pub fit_fraction: Option<f32>,
    /// `"3 min to spare"`.
    pub spare_label: Option<String>,
    /// Whether the reorder buttons show.
    pub can_reorder: bool,
}

/// One row below the hero.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchRowView {
    /// The item.
    pub id: String,
    /// The title.
    pub title: String,
    /// The medium, for its colour.
    pub medium: Medium,
    /// The medium's upper-case caption.
    pub medium_caps: String,
    /// The lane name, or an em dash.
    pub section: String,
    /// The lifecycle word, only when it is not the default `queued`.
    pub status: Option<String>,
    /// Whether the status chip uses the reading style.
    pub reading: bool,
    /// `"12 min"` or an em dash.
    pub estimate: String,
    /// How much of the estimate the moment covers.
    pub coverage: Option<f32>,
    /// What the coverage bar means, for its tooltip: `"Fits in your 15 min"`.
    pub coverage_help: Option<String>,
    /// Whether the row is selected (and so shows its controls).
    pub selected: bool,
    /// Whether the reorder buttons show.
    pub can_reorder: bool,
}

/// The footer's way to see the items the current place hides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FooterAction {
    /// `"Show on Desk"`.
    pub label: String,
    /// The place `SetPlace` sends: `desk`, `phone` or `bed`.
    pub place: String,
}

/// The one-time explainer under the headline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchGuide {
    /// What the Bench does with the moment, in two short sentences.
    pub text: String,
    /// `"Got it"`.
    pub dismiss_label: String,
}

/// Everything the Bench screen draws.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchView {
    /// `"15 minutes at the "`.
    pub sentence_lead: String,
    /// The italic place word.
    pub sentence_place: String,
    /// The explainer, until it is dismissed.
    pub guide: Option<BenchGuide>,
    /// The moment caption, such as `"Free until 3:30 pm"`.
    pub moment_label: String,
    /// Whether the moment came from the calendar.
    pub moment_from_calendar: bool,
    /// The lead-in before the key chip, such as `" · change with "`; its spaces separate it from the time and the chip.
    pub moment_key_lead: String,
    /// The key chip beside the moment label.
    pub moment_key: String,
    /// 5 / 15 / 30 / 60+.
    pub minutes_options: Vec<Segment>,
    /// Desk / Phone / Bed.
    pub place_options: Vec<Segment>,
    /// One tab per lane.
    pub lanes: Vec<LaneTab>,
    /// Whether no lane filter is set.
    pub all_lanes_chosen: bool,
    /// The cycle button's label.
    pub next_lane_label: String,
    /// `Focus lane` or `Unfocus lane`.
    pub focus_button_label: String,
    /// The up-next card.
    pub hero: Option<BenchHero>,
    /// The remaining ranked rows.
    pub rows: Vec<BenchRowView>,
    /// The "Other lanes" divider goes before this index of `rows`.
    pub other_lanes_before: Option<usize>,
    /// `"{n} not suited to bed · {m} snoozed"`, zero counts dropped; empty when both are.
    pub footer: String,
    /// Reveals the hidden items by switching to the place that suits most of them.
    pub footer_action: Option<FooterAction>,
    /// The first lane tab.
    pub all_lanes_label: String,
    /// The hero caption.
    pub up_next_label: String,
    /// The caption before the list; absent when there is no up-next card to follow.
    pub then_label: Option<String>,
    /// The divider caption.
    pub other_lanes_label: String,
    /// The complete button.
    pub done_label: String,
    /// The snooze button.
    pub snooze_label: String,
    /// The open button on a list row.
    pub row_open_label: String,
    /// The tooltip and accessible name of the move-up icon button.
    pub move_up_label: String,
    /// The tooltip and accessible name of the move-down icon button.
    pub move_down_label: String,
    /// The key hints, in order.
    pub hints: Vec<Hint>,
    /// Shown when nothing is ranked.
    pub empty_message: Option<String>,
}

const fn place_words(place: Place) -> (&'static str, &'static str) {
    match place {
        Place::Desk => ("Desk", "desk"),
        Place::Phone => ("Phone", "phone"),
        Place::Bed => ("Bed", "bed"),
    }
}

/// Plain footer words tied to the current place; zero counts are left out.
fn footer_line(excluded: usize, snoozed: usize, place: Place) -> String {
    let mut parts = Vec::new();
    if excluded > 0 {
        parts.push(format!("{excluded} not suited to {}", place_words(place).1));
    }
    if snoozed > 0 {
        parts.push(format!("{snoozed} snoozed"));
    }
    parts.join(" · ")
}

/// What the Bench is for, shown once and again from the Help menu.
const BENCH_GUIDE: &str = "Choose how much time you have and where you are, and the Bench picks \
                           what fits. Lanes group your items by topic.";

/// The four keys worth a permanent footer; the rest live in the shortcut sheet.
const HINTS: [(&str, &str); 4] = [
    ("↵", "open"),
    ("x", "mark done"),
    ("s", "snooze"),
    ("⌘K", "search"),
];

/// What still applies when nothing is ranked.
const EMPTY_HINTS: [(&str, &str); 1] = [("⌘K", "search")];

const fn extraction_word(row: &BenchRow) -> Option<&'static str> {
    match (row.extraction.status, row.extraction.retrying) {
        (ExtractionStatus::Pending, true) => Some("retrying"),
        (ExtractionStatus::Pending, false) => Some("extracting"),
        (ExtractionStatus::Failed, _) => Some("failed"),
        _ => None,
    }
}

/// The hero's status words after the caps state: extraction and progress, if any.
fn hero_status_line(row: &BenchRow) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(word) = extraction_word(row) {
        parts.push(word.to_owned());
    }
    let percent = (row.progress * 100.0).round();
    if percent > 0.0 {
        parts.push(format!("{percent:.0}%"));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// What the row's bar says about the moment.
fn coverage_help(minutes: Option<u32>, coverage: Option<f32>) -> Option<String> {
    let (minutes, coverage) = (minutes?, coverage?);
    Some(if coverage >= 1.0 {
        format!("Fits in your {minutes} min")
    } else {
        format!("{:.0}% of it fits in your {minutes} min", coverage * 100.0)
    })
}

fn estimate_label(row: &BenchRow) -> String {
    row.est_minutes
        .map_or_else(|| "—".to_owned(), super::duration_label)
}

impl AppState {
    // One declarative pass over the ranked rows, as the GPUI view was.
    #[allow(clippy::too_many_lines)]
    pub(super) fn bench_view(&self) -> BenchView {
        let controller = &self.controller;
        let selected = controller.selected_bench_id();
        let snapshot = controller.bench();
        let ranked: Vec<(ItemId, &BenchRow)> = snapshot
            .bench
            .entries
            .iter()
            .filter_map(|entry| snapshot.row(entry.item_id).map(|row| (entry.item_id, row)))
            .collect();
        let moment = controller.moment();
        let sentence = moment_sentence(moment.minutes, moment.place);
        let focused = controller.focus_section().map(|section| section.id);
        let lane_ids: Vec<_> = ranked.iter().map(|(_, row)| row.section_id).collect();
        let divider = other_lanes_divider(
            &ranked
                .iter()
                .map(|(_, row)| focused.is_some() && row.section_id == focused)
                .collect::<Vec<_>>(),
        );

        let mut hero = None;
        let mut rows = Vec::new();
        for (index, (id, row)) in ranked.iter().enumerate() {
            let section = row.section_name.clone().unwrap_or_else(|| "—".to_owned());
            let can_reorder = controller.can_reorder(*id);
            if index == 0 {
                let fit = hero_fit(moment.minutes, row.est_minutes);
                let in_focus = focused.is_some() && row.section_id == focused;
                let section_tag = if in_focus {
                    format!("★ {}", section.to_uppercase())
                } else {
                    section.to_uppercase()
                };
                hero = Some(BenchHero {
                    id: id.to_string(),
                    title: row.title.clone(),
                    medium: row.medium,
                    medium_caps: medium_caps(row.medium),
                    section_tag,
                    in_focus,
                    state_caps: (row.state != ItemState::Queued)
                        .then(|| status_word(row.state).to_uppercase()),
                    status_line: hero_status_line(row),
                    open_label: if row.medium == Medium::Article {
                        "Open in Reader"
                    } else {
                        "Open"
                    }
                    .to_owned(),
                    fit_label: fit.as_ref().map(crate::bench_layout::HeroFit::label),
                    fit_fraction: fit.as_ref().map(|fit| fit.fraction),
                    spare_label: fit
                        .as_ref()
                        .and_then(crate::bench_layout::HeroFit::spare_label),
                    can_reorder,
                });
                continue;
            }
            rows.push(BenchRowView {
                id: id.to_string(),
                title: row.title.clone(),
                medium: row.medium,
                medium_caps: medium_caps(row.medium),
                section,
                status: (row.state != ItemState::Queued).then(|| status_word(row.state).to_owned()),
                reading: row.state == ItemState::Reading,
                estimate: estimate_label(row),
                coverage: row_coverage(moment.minutes, row.est_minutes),
                coverage_help: coverage_help(
                    moment.minutes,
                    row_coverage(moment.minutes, row.est_minutes),
                ),
                selected: Some(*id) == selected,
                can_reorder,
            });
        }

        let lanes = controller
            .sections()
            .iter()
            .map(|section| LaneTab {
                id: section.id.to_string(),
                name: section.name.clone(),
                is_focus: section.is_focus,
                count: lane_count(&lane_ids, section.id),
                chosen: moment.section == Some(section.id),
            })
            .collect();

        let focus_is_target = controller.focus_target().is_some_and(|target| {
            controller
                .focus_section()
                .is_some_and(|section| section.id == target)
        });
        let minutes_options = [(5, "5"), (15, "15"), (30, "30")]
            .into_iter()
            .map(|(minutes, label)| {
                Segment::new(label, moment.minutes == Some(minutes), minutes.to_string())
            })
            .chain(std::iter::once(Segment::new(
                "60+",
                moment.minutes.is_none(),
                "",
            )))
            .collect();
        let place_options = [
            (Place::Desk, "Desk", "desk"),
            (Place::Phone, "Phone", "phone"),
            (Place::Bed, "Bed", "bed"),
        ]
        .into_iter()
        .map(|(place, label, value)| Segment::new(label, moment.place == place, value))
        .collect();
        let empty = ranked.is_empty();
        let hero_present = hero.is_some();

        let guide = controller.bench_guide_visible(!empty).then(|| BenchGuide {
            text: BENCH_GUIDE.to_owned(),
            dismiss_label: "Got it".to_owned(),
        });

        BenchView {
            guide,
            sentence_lead: sentence.lead,
            sentence_place: sentence.place.to_owned(),
            moment_label: controller.moment_label(),
            moment_from_calendar: controller.moment_source() == MomentSource::Calendar,
            moment_key_lead: " · change with ".to_owned(),
            moment_key: "1–4".to_owned(),
            minutes_options,
            place_options,
            lanes,
            all_lanes_chosen: moment.section.is_none(),
            next_lane_label: "Next lane".to_owned(),
            focus_button_label: if focus_is_target {
                "Unfocus lane"
            } else {
                "Focus lane"
            }
            .to_owned(),
            hero,
            rows,
            other_lanes_before: divider.map(|index| index - 1),
            all_lanes_label: "All".to_owned(),
            up_next_label: "UP NEXT".to_owned(),
            then_label: hero_present.then(|| "THEN".to_owned()),
            other_lanes_label: "OTHER LANES".to_owned(),
            done_label: "Mark done".to_owned(),
            snooze_label: "Snooze".to_owned(),
            row_open_label: "Open".to_owned(),
            move_up_label: "Move up".to_owned(),
            move_down_label: "Move down".to_owned(),
            footer: footer_line(
                snapshot.bench.excluded_by_place,
                snapshot.bench.snoozed,
                snapshot.place,
            ),
            // The counts describe the place the snapshot was composed for; once the
            // moment has moved to the suggested place, offering it again is noise.
            footer_action: (snapshot.bench.excluded_by_place > 0)
                .then_some(snapshot.better_place)
                .flatten()
                .filter(|place| *place != moment.place)
                .map(|place| {
                    let (name, value) = place_words(place);
                    FooterAction {
                        label: format!("Show on {name}"),
                        place: value.to_owned(),
                    }
                }),
            hints: if hero_present {
                HINTS.to_vec()
            } else {
                EMPTY_HINTS.to_vec()
            }
            .into_iter()
            .map(|(key, action)| Hint::new(key, action))
            .collect(),
            empty_message: empty.then(|| {
                "Nothing matches this moment. Try a longer break or another place.".to_owned()
            }),
        }
    }
}

#[cfg(test)]
mod footer_tests {
    use super::footer_line;
    use lestuds_core::Place;

    #[test]
    fn the_footer_names_the_place_and_drops_zero_counts() {
        assert_eq!(
            footer_line(7, 2, Place::Bed),
            "7 not suited to bed · 2 snoozed"
        );
        assert_eq!(footer_line(7, 0, Place::Desk), "7 not suited to desk");
        assert_eq!(footer_line(0, 2, Place::Phone), "2 snoozed");
        assert_eq!(footer_line(0, 0, Place::Phone), "");
    }
}
