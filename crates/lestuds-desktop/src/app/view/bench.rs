//! The Bench screen.

use lestuds_core::{ExtractionStatus, ItemId, ItemState, Medium, Place};
use serde::Serialize;

use super::{status_word, Hint, Segment};
use crate::app::view_state::{kind_options, CaptureMediumOption};
use crate::app::AppState;
use crate::bench_layout::{
    board_status, fit_line, lane_count, moment_sentence, other_lanes_divider, BoardStatus,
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
    /// Whether the lane has no ranked row for this moment (the chip is drawn dimmed).
    pub empty: bool,
    /// Whether the bench is filtered to this lane.
    pub chosen: bool,
    /// The lane's line colour index (0..8), computed from the lane order.
    pub colour: u8,
}

/// The board's column heads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardColumns {
    /// `"Fits"`: the estimate.
    pub fits: String,
    /// `"Title"`.
    pub title: String,
    /// `"Lane"`.
    pub lane: String,
    /// `"Kind"`: the medium.
    pub kind: String,
    /// `"Status"`.
    pub status: String,
}

/// One departure on the board.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent flags the shell draws as-is"
)]
#[serde(rename_all = "camelCase")]
pub struct BoardRow {
    /// The item.
    pub id: String,
    /// The title.
    pub title: String,
    /// Under the title, boarding row only: the fit, then the lifecycle and extraction words
    /// that are not the default, such as `"Fits your 15 min exactly · extracting"`.
    pub sub: Option<String>,
    /// `"15 min"`, `"10 h"` or an em dash.
    pub fits: String,
    /// The estimate in minutes, for the menu's checkmark; `None` while there is none.
    pub est_minutes: Option<u32>,
    /// The lane name, or an em dash.
    pub lane: String,
    /// The lane's line colour index; `None` for an unfiled item.
    pub lane_colour: Option<u8>,
    /// The lane's id, for the lane menu's checkmark and `setItemLane`.
    pub section: Option<String>,
    /// Whether the item is in the focus lane.
    pub in_focus: bool,
    /// `"Article"`, `"Paper"` and so on.
    pub kind: String,
    /// The medium, for its colour.
    pub medium: Medium,
    /// Now, Fits or Later.
    pub status: BoardStatus,
    /// The status chip's word.
    pub status_label: String,
    /// Reading progress such as `"40%"`, when there is any.
    pub progress_label: Option<String>,
    /// Whether this is the boarding row, the first ranked item.
    pub boarding: bool,
    /// Whether the row is selected (and so shows its actions).
    pub selected: bool,
    /// `Open in Reader` for an article, otherwise `Open`: the open action's full name.
    pub open_label: String,
    /// Whether the reorder buttons show.
    pub can_reorder: bool,
}

/// The action chips on the selected row: each a key and a lowercase action word.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RowActions {
    /// `↵ open`.
    pub open: Hint,
    /// `x mark done`.
    pub done: Hint,
    /// `s snooze`.
    pub snooze: Hint,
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchView {
    /// `"15 minutes at the "`.
    pub sentence_lead: String,
    /// The italic place word.
    pub sentence_place: String,
    /// The explainer, until it is dismissed.
    pub guide: Option<BenchGuide>,
    /// What the moment's source adds, such as `"15 min · from calendar"`; `None` for a
    /// moment you set yourself, which the time control already shows.
    pub moment_caption: Option<String>,
    /// 5 / 15 / 30 / 60+.
    pub minutes_options: Vec<Segment>,
    /// Desk / Phone / Bed.
    pub place_options: Vec<Segment>,
    /// The caption above the time control, `"time"`.
    pub minutes_caption: String,
    /// The keys beside the time control, `"1–4"`.
    pub minutes_key: String,
    /// The caption above the place control, `"place"`.
    pub place_caption: String,
    /// The keys of the place choices, in order: `["d", "p", "b"]`.
    pub place_keys: Vec<String>,
    /// One tab per lane; the Lane cell's context menu lists the same lanes.
    pub lanes: Vec<LaneTab>,
    /// The kinds the Kind cell's context menu offers.
    pub kinds: Vec<CaptureMediumOption>,
    /// The Length cell's context menu.
    pub estimates: super::EstimateMenu,
    /// Whether no lane filter is set.
    pub all_lanes_chosen: bool,
    /// The cycle button's label.
    pub next_lane_label: String,
    /// `Focus lane` or `Unfocus lane`.
    pub focus_button_label: String,
    /// The column heads.
    pub columns: BoardColumns,
    /// The ranked rows; the first is the boarding row.
    pub board: Vec<BoardRow>,
    /// Names the board; see `LibraryView::rows_key`.
    pub rows_key: String,
    /// The selected row, kept out of `board`.
    pub selected_id: Option<String>,
    /// The "Other lanes" divider goes before this index of `board`; it only splits the
    /// fitting rows.
    pub other_lanes_before: Option<usize>,
    /// The "Longer than" divider goes before this index of `board`: where the later rows
    /// start. Absent when no row fits (the empty message introduces them) or none is later.
    pub later_before: Option<usize>,
    /// The later divider's caption, such as `"LONGER THAN 15 MIN"`.
    pub later_label: String,
    /// The open, mark-done and snooze chips on the selected row.
    pub row_actions: RowActions,
    /// `"{n} not suited to bed · {m} snoozed"`, zero counts dropped; empty when both are.
    pub footer: String,
    /// Reveals the hidden items by switching to the place that suits most of them.
    pub footer_action: Option<FooterAction>,
    /// The first lane tab.
    pub all_lanes_label: String,
    /// The divider caption.
    pub other_lanes_label: String,
    /// The complete button.
    pub done_label: String,
    /// The snooze button.
    pub snooze_label: String,
    /// The tooltip and accessible name of the move-up icon button.
    pub move_up_label: String,
    /// The tooltip and accessible name of the move-down icon button.
    pub move_down_label: String,
    /// The key hints, in order.
    pub hints: Vec<Hint>,
    /// Shown when nothing is ranked, or above the Later rows when only they remain.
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
#[must_use]
pub fn footer_line(excluded: usize, snoozed: usize, place: Place) -> String {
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

/// The keys that set the time and the place, as the controller binds them.
const MINUTES_KEY: &str = "1–4";
const PLACE_KEYS: [&str; 3] = ["d", "p", "b"];

/// The footer: the actions on the selected row, the moment's keys, Inbox and search.
/// Only keys the Bench answers appear (`controller::shortcut_key`).
fn footer_hints(has_rows: bool) -> Vec<Hint> {
    let place_keys = PLACE_KEYS.join("/");
    let actions = [("↵", "open"), ("x", "mark done"), ("s", "snooze")];
    let rest = [
        (MINUTES_KEY, "time"),
        (place_keys.as_str(), "place"),
        ("i", "Inbox"),
        ("⌘K", "search"),
    ];
    let leading: &[(&str, &str)] = if has_rows { &actions } else { &[] };
    leading
        .iter()
        .chain(rest.iter())
        .map(|(key, action)| Hint::new(key, action))
        .collect()
}

/// Progress at which a reading item counts as finished.
pub const FINISHED_PROGRESS: f64 = 0.95;

/// The boarding row's line for an item that is all but read; `x` is the Bench's mark-done key.
const FINISHED_PROMPT: &str = "Finished? Press x to mark it done";

#[must_use]
pub const fn extraction_word(row: &BenchRow) -> Option<&'static str> {
    match (row.extraction.status, row.extraction.retrying) {
        (ExtractionStatus::Pending, true) => Some("retrying"),
        (ExtractionStatus::Pending, false) => Some("extracting"),
        (ExtractionStatus::Failed, _) => Some("failed"),
        _ => None,
    }
}

/// The line under a title: the fit when boarding, then the words that are not the default.
fn sub_line(row: &BenchRow, fit: Option<String>) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    parts.extend(fit);
    if row.state == ItemState::Reading {
        // A reading item that is all but read asks to be marked done instead.
        parts.push(if row.progress >= FINISHED_PROGRESS {
            FINISHED_PROMPT.to_owned()
        } else {
            status_word(row.state).to_owned()
        });
    }
    // An item with no link has no page to fetch, as in the Inbox.
    if let Some(word) = extraction_word(row).filter(|_| row.has_link) {
        parts.push(word.to_owned());
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// Reading progress as `"40%"`; `None` while it rounds to nothing.
#[must_use]
pub fn progress_label(progress: f64) -> Option<String> {
    let percent = (progress * 100.0).round();
    (percent > 0.0).then(|| format!("{percent:.0}%"))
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
        // The over-long items trail the fitting ones; they never take the boarding row.
        let later: Vec<(ItemId, &BenchRow)> = snapshot
            .bench
            .later
            .iter()
            .filter_map(|entry| snapshot.row(entry.item_id).map(|row| (entry.item_id, row)))
            .collect();
        let moment = controller.moment();
        let sentence = moment_sentence(moment.minutes, moment.place);
        let focused = controller.focus_section().map(|section| section.id);
        let lane_ids: Vec<_> = ranked
            .iter()
            .chain(later.iter())
            .map(|(_, row)| row.section_id)
            .collect();
        let divider = other_lanes_divider(
            &ranked
                .iter()
                .map(|(_, row)| focused.is_some() && row.section_id == focused)
                .collect::<Vec<_>>(),
        );

        let board: Vec<BoardRow> = ranked
            .iter()
            .map(|entry| (entry, false))
            .chain(later.iter().map(|entry| (entry, true)))
            .enumerate()
            .map(|(index, ((id, row), is_later))| {
                let boarding = index == 0 && !is_later;
                let status = board_status(index, is_later);
                let fit = boarding
                    .then(|| fit_line(moment.minutes, row.est_minutes))
                    .flatten();
                BoardRow {
                    id: id.to_string(),
                    title: row.title.clone(),
                    sub: boarding.then(|| sub_line(row, fit)).flatten(),
                    fits: estimate_label(row),
                    est_minutes: row.est_minutes,
                    lane: row.section_name.clone().unwrap_or_else(|| "—".to_owned()),
                    lane_colour: row
                        .section_id
                        .and_then(|section| controller.lane_colour_of_id(section)),
                    section: row.section_id.map(|section| section.to_string()),
                    in_focus: focused.is_some() && row.section_id == focused,
                    kind: crate::medium_label(row.medium).to_owned(),
                    medium: row.medium,
                    status,
                    status_label: status.label().to_owned(),
                    progress_label: progress_label(row.progress),
                    boarding,
                    selected: Some(*id) == selected,
                    open_label: if boarding && row.medium == Medium::Article {
                        "Open in Reader"
                    } else {
                        "Open"
                    }
                    .to_owned(),
                    can_reorder: controller.can_reorder(*id),
                }
            })
            .collect();

        let lanes = controller
            .sections()
            .iter()
            .enumerate()
            .map(|(position, section)| {
                let count = lane_count(&lane_ids, section.id);
                LaneTab {
                    id: section.id.to_string(),
                    name: section.name.clone(),
                    is_focus: section.is_focus,
                    count,
                    empty: count == 0,
                    chosen: moment.section == Some(section.id),
                    colour: crate::theme::lane_colour(section, position),
                }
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
        let empty = board.is_empty();

        let guide = controller.bench_guide_visible(!empty).then(|| BenchGuide {
            text: BENCH_GUIDE.to_owned(),
            dismiss_label: "Got it".to_owned(),
        });

        BenchView {
            rows_key: String::new(),
            selected_id: None,
            guide,
            sentence_lead: sentence.lead,
            sentence_place: sentence.place.to_owned(),
            moment_caption: (controller.moment_source() == MomentSource::Calendar)
                .then(|| controller.moment_label()),
            minutes_options,
            place_options,
            minutes_caption: "time".to_owned(),
            minutes_key: MINUTES_KEY.to_owned(),
            place_caption: "place".to_owned(),
            place_keys: PLACE_KEYS.iter().map(|key| (*key).to_owned()).collect(),
            lanes,
            kinds: kind_options(),
            estimates: super::EstimateMenu::new(),
            all_lanes_chosen: moment.section.is_none(),
            next_lane_label: "Next lane".to_owned(),
            focus_button_label: if focus_is_target {
                "Unfocus lane"
            } else {
                "Focus lane"
            }
            .to_owned(),
            columns: BoardColumns {
                fits: "Fits".to_owned(),
                title: "Title".to_owned(),
                lane: "Lane".to_owned(),
                kind: "Kind".to_owned(),
                status: "Status".to_owned(),
            },
            board,
            other_lanes_before: divider,
            later_before: (!ranked.is_empty() && !later.is_empty()).then_some(ranked.len()),
            later_label: moment.minutes.map_or_else(
                || "LONGER".to_owned(),
                |minutes| format!("LONGER THAN {minutes} MIN"),
            ),
            row_actions: RowActions {
                open: Hint::new("↵", "open"),
                done: Hint::new("x", "mark done"),
                snooze: Hint::new("s", "snooze"),
            },
            all_lanes_label: "All".to_owned(),
            other_lanes_label: "OTHER LANES".to_owned(),
            done_label: "Mark done".to_owned(),
            snooze_label: "Snooze".to_owned(),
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
            hints: footer_hints(!empty),
            empty_message: if empty {
                Some("Nothing matches this moment. Try a longer break or another place.".to_owned())
            } else if ranked.is_empty() {
                // Only over-long items remain: say so above them.
                moment
                    .minutes
                    .map(|minutes| format!("Nothing fits {minutes} minutes. These need longer:"))
            } else {
                None
            },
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
