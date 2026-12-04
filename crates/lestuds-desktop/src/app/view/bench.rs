//! The Bench screen.

use lestuds_core::{ExtractionStatus, ItemId, ItemState, Medium, Place};
use serde::Serialize;

use super::{medium_caps, status_word, Segment};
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
    /// `"queued · extracting · 0%"`.
    pub status_line: String,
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
    /// The lifecycle word.
    pub status: String,
    /// Whether the status chip uses the reading style.
    pub reading: bool,
    /// `"12 min"` or an em dash.
    pub estimate: String,
    /// How much of the estimate the moment covers.
    pub coverage: Option<f32>,
    /// Whether the row is selected (and so shows its controls).
    pub selected: bool,
    /// Whether the reorder buttons show.
    pub can_reorder: bool,
}

/// Everything the Bench screen draws.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchView {
    /// `"15 minutes at the "`.
    pub sentence_lead: String,
    /// The italic place word.
    pub sentence_place: String,
    /// The moment caption, such as `"Free until 3:30 pm"`.
    pub moment_label: String,
    /// Whether the moment came from the calendar.
    pub moment_from_calendar: bool,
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
    /// The caption under THEN.
    pub then_note: String,
    /// `"{n} excluded by place · {m} snoozed"`.
    pub footer: String,
    /// The first lane tab.
    pub all_lanes_label: String,
    /// The hero caption.
    pub up_next_label: String,
    /// The caption before the list.
    pub then_label: String,
    /// The divider caption.
    pub other_lanes_label: String,
    /// The complete button.
    pub done_label: String,
    /// The snooze button.
    pub snooze_label: String,
    /// The open button on a list row.
    pub row_open_label: String,
    /// The key hints, in order.
    pub hints: Vec<String>,
    /// Shown when nothing is ranked.
    pub empty_message: Option<String>,
}

const HINTS: [&str; 12] = [
    "j/k move",
    "⇧J/K reorder",
    "↵ open",
    "x done",
    "s snooze",
    "f focus lane",
    "/ lanes",
    "1–4 time",
    "d p b place",
    "i inbox",
    "u add URL",
    "⌘K search",
];

const fn extraction_suffix(row: &BenchRow) -> &'static str {
    match (row.extraction.status, row.extraction.retrying) {
        (ExtractionStatus::Pending, true) => " · retrying",
        (ExtractionStatus::Pending, false) => " · extracting",
        (ExtractionStatus::Failed, _) => " · failed",
        _ => "",
    }
}

fn estimate_label(row: &BenchRow) -> String {
    row.est_minutes
        .map_or_else(|| "—".to_owned(), |minutes| format!("{minutes} min"))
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
            let progress = format!("{:.0}%", row.progress * 100.0);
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
                    status_line: format!(
                        "{}{} · {progress}",
                        status_word(row.state),
                        extraction_suffix(row)
                    ),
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
                status: status_word(row.state).to_owned(),
                reading: row.state == ItemState::Reading,
                estimate: estimate_label(row),
                coverage: row_coverage(moment.minutes, row.est_minutes),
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

        BenchView {
            sentence_lead: sentence.lead,
            sentence_place: sentence.place.to_owned(),
            moment_label: controller.moment_label(),
            moment_from_calendar: controller.moment_source() == MomentSource::Calendar,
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
            then_label: "THEN".to_owned(),
            other_lanes_label: "OTHER LANES".to_owned(),
            done_label: "Done".to_owned(),
            snooze_label: "Snooze".to_owned(),
            row_open_label: "Open".to_owned(),
            then_note: moment.minutes.map_or_else(
                || "bar = coverage for this moment".to_owned(),
                |minutes| format!("bar = what {minutes} min covers"),
            ),
            footer: format!(
                "{} excluded by place · {} snoozed",
                snapshot.bench.excluded_by_place, snapshot.bench.snoozed
            ),
            hints: HINTS.iter().map(|hint| (*hint).to_owned()).collect(),
            empty_message: empty.then(|| {
                "Nothing matches this moment. Try a longer break or another place.".to_owned()
            }),
        }
    }
}
