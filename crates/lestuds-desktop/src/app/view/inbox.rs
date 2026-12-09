//! The Inbox screen.

use lestuds_core::{ExtractionStatus, Medium};
use serde::Serialize;

use super::{duration_label, Hint};
use crate::app::command::FieldId;
use crate::app::flow_delete::DeleteScope;
use crate::app::text::TextValue;
use crate::app::view_state::{kind_options, CaptureMediumOption};
use crate::app::AppState;

/// One captured item.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxRow {
    /// The item.
    pub id: String,
    /// The title.
    pub title: String,
    /// The medium, for its colour.
    pub medium: Medium,
    /// `"Article"`, `"Paper"` and so on.
    pub kind: String,
    /// The estimate: `"12 min"`, or an em dash while unknown.
    pub length: String,
    /// The estimate in minutes, for the menu's checkmark; `None` while there is none.
    pub est_minutes: Option<u32>,
    /// The source URL, or `no URL`.
    pub url_line: String,
    /// What extraction is doing when it is not done: `"Extracting"`, `"Couldn't fetch the
    /// page"`; none once the page is ready.
    pub status_line: Option<String>,
    /// Whether extraction failed, so the status line is drawn as a problem.
    pub failed: bool,
    /// Whether the row is the cursor row (never while it is in the batch).
    pub selected: bool,
    /// Whether the row is in the triage batch.
    pub in_batch: bool,
    /// Recovery actions, only on a row whose extraction failed or is retrying.
    pub actions: Option<InboxRowActions>,
    /// Delete, only on the cursor row.
    pub delete: Option<super::DeleteControl>,
    /// The cursor row's delete chip: `⌫ delete`, or `⌫ confirm delete` once armed.
    pub delete_hint: Option<Hint>,
}

/// What a row whose extraction did not succeed can do about it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxRowActions {
    /// `"Retry"`.
    pub retry_label: String,
    /// `"Open link"`, absent when the item has no URL.
    pub open_link_label: Option<String>,
}

/// One lane in the picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PickerLane {
    /// The lane's id.
    pub id: String,
    /// The lane's name.
    pub name: String,
    /// Whether the picker cursor is on it.
    pub highlighted: bool,
    /// The lane's line colour index.
    pub colour: u8,
}

/// The batch triage picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LanePicker {
    /// `"File 2 to…"`.
    pub title: String,
    /// The lanes to choose from.
    pub lanes: Vec<PickerLane>,
    /// Whether there are no lanes yet.
    pub empty: bool,
    /// Shown when there are no lanes.
    pub empty_message: Option<String>,
    /// `"Cancel"`, on the open lane picker.
    pub cancel_label: String,
    /// The keys the open picker answers to.
    pub hints: Vec<Hint>,
    /// The new-lane field's text; absent when filing from search, which cannot name a
    /// lane. Return in it sends `submit` for `newLane`.
    pub new_lane: Option<TextValue>,
    /// The new-lane field's placeholder.
    pub new_lane_placeholder: String,
    /// The new-lane field's accessible name.
    pub new_lane_label: String,
}

/// One per-row triage button: the lane to send to and the button's label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TriageLane {
    /// The lane name sent with `triageItem`.
    pub name: String,
    /// The lane's name as a menu item.
    pub label: String,
    /// The lane's line colour index.
    pub colour: u8,
}

/// The strip above the table while rows are selected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchBar {
    /// `"2 selected"`.
    pub count_line: String,
    /// `t file`: opens the lane picker for the batch.
    pub file: Hint,
    /// `"Clear"`.
    pub clear_label: String,
}

/// The table's column heads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxColumns {
    /// `"Title"`.
    pub title: String,
    /// `"Kind"`.
    pub kind: String,
    /// `"Length"`.
    pub length: String,
    /// `"Action"`.
    pub action: String,
}

/// Everything the Inbox screen draws.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxView {
    /// `"Inbox"`.
    pub heading: String,
    /// `"3 to file"`, none while the inbox is empty.
    pub count_line: Option<String>,
    /// The column heads.
    pub columns: InboxColumns,
    /// How many rows are in the batch.
    pub batch_count: usize,
    /// The batch actions, only while rows are selected.
    pub batch_bar: Option<BatchBar>,
    /// The captured items.
    pub rows: Vec<InboxRow>,
    /// Names the rows; see `LibraryView::rows_key`.
    pub rows_key: String,
    /// The cursor row. Its `selected`, `delete` and `delete_hint` travel here, not in `rows`.
    pub cursor_id: Option<String>,
    /// The cursor row's Delete button.
    pub cursor_delete: Option<super::DeleteControl>,
    /// The cursor row's delete chip.
    pub cursor_delete_hint: Option<Hint>,
    /// Lane names for the per-row "File to…" menu.
    pub triage_lanes: Vec<TriageLane>,
    /// The per-row menu button, `"File to…"`.
    pub file_label: String,
    /// The cursor row's file chip, `t file to lane`; none while rows are checked, when `t`
    /// files the batch instead.
    pub file_hint: Option<Hint>,
    /// The batch picker, while open.
    pub picker: Option<LanePicker>,
    /// The kinds the Kind cell's context menu offers.
    pub kinds: Vec<CaptureMediumOption>,
    /// The Length cell's context menu.
    pub estimates: super::EstimateMenu,
    /// The key hints.
    pub hints: Vec<Hint>,
    /// Shown when the inbox is empty.
    pub empty_message: Option<String>,
}

/// Longest title shown in the picker heading before it is cut with an ellipsis.
const PICKER_TITLE_CHARS: usize = 40;

/// `File “Title” to…` for one row, `File 3 to…` for a batch.
pub(super) fn picker_title(batch_count: usize, single: Option<&str>) -> String {
    let Some(title) = single else {
        return format!("File {batch_count} to…");
    };
    let title = title.trim();
    if title.chars().count() <= PICKER_TITLE_CHARS {
        return format!("File “{title}” to…");
    }
    format!("File “{}…” to…", cut_at_grapheme(title, PICKER_TITLE_CHARS))
}

/// Characters that attach to the one before them.
const fn joins_previous(c: char) -> bool {
    matches!(c,
        '\u{200D}'
        | '\u{FE00}'..='\u{FE0F}'
        | '\u{1F3FB}'..='\u{1F3FF}'
        | '\u{0300}'..='\u{036F}'
        | '\u{1AB0}'..='\u{1AFF}'
        | '\u{20D0}'..='\u{20FF}'
        | '\u{FE20}'..='\u{FE2F}')
}

const fn is_regional_indicator(c: char) -> bool {
    matches!(c, '\u{1F1E6}'..='\u{1F1FF}')
}

/// The first `max` characters of `title`, without splitting a cluster (joined emoji,
/// flags, skin tones, combining marks), trimmed of trailing space.
#[must_use]
pub fn cut_at_grapheme(title: &str, max: usize) -> String {
    let chars: Vec<char> = title.chars().collect();
    let mut end = max.min(chars.len());
    // Back off while the next character attaches to the last kept one, or the last
    // kept one is itself a joiner or mark (the sequence continues past the cut).
    while end > 0
        && (chars.get(end).is_some_and(|c| joins_previous(*c))
            || chars.get(end - 1).is_some_and(|c| joins_previous(*c)))
    {
        end -= 1;
    }
    // Regional indicators pair up; do not leave half a flag.
    let run = chars
        .iter()
        .take(end)
        .rev()
        .take_while(|c| is_regional_indicator(**c))
        .count();
    if run % 2 == 1 {
        end -= 1;
    }
    chars
        .iter()
        .take(end)
        .collect::<String>()
        .trim_end()
        .to_owned()
}

fn build_picker(title: String, lanes: Vec<PickerLane>, new_lane: Option<TextValue>) -> LanePicker {
    let empty = lanes.is_empty();
    let mut hints = Vec::new();
    if !empty {
        hints.push(Hint::new("j/k", "choose"));
        hints.push(Hint::new("↵", "file here"));
    }
    if new_lane.is_some() {
        hints.push(Hint::new("n", "new lane"));
    }
    hints.push(Hint::new("Esc", "cancel"));
    LanePicker {
        title,
        lanes,
        empty,
        empty_message: empty.then(|| {
            if new_lane.is_some() {
                "No lanes yet. Name one below.".to_owned()
            } else {
                "No lanes yet.".to_owned()
            }
        }),
        cancel_label: "Cancel".to_owned(),
        hints,
        new_lane,
        new_lane_placeholder: "New lane…".to_owned(),
        new_lane_label: "New lane name".to_owned(),
    }
}

const RETRYING: &str = "Couldn't fetch the page yet · retrying";
const FAILED: &str = "Couldn't fetch the page";

/// What extraction is doing, when it is not finished: a finished or unrecorded
/// extraction has nothing to say.
#[must_use]
pub const fn status_line(status: Option<(ExtractionStatus, bool)>) -> Option<&'static str> {
    match status {
        Some((ExtractionStatus::Pending, true)) => Some(RETRYING),
        Some((ExtractionStatus::Pending, false)) => Some("Extracting"),
        Some((ExtractionStatus::Failed, _)) => Some(FAILED),
        Some((ExtractionStatus::Manual, _)) => Some("Manual"),
        Some((ExtractionStatus::Ok, _)) | None => None,
    }
}

/// The muted line under a title: the link, or one word for an item added by hand.
#[must_use]
pub fn url_line(url: Option<&str>) -> String {
    url.map_or_else(|| "Manual · no link".to_owned(), str::to_owned)
}

/// The Length cell: the estimate, or an em dash while there is none.
#[must_use]
pub fn length_label(minutes: Option<u32>) -> String {
    minutes.map_or_else(|| "—".to_owned(), duration_label)
}

/// The delete chip's action word: the control's label in lower case, without its ellipsis.
pub(super) fn delete_action(label: &str) -> String {
    label.trim_end_matches('…').to_lowercase()
}

impl AppState {
    #[allow(clippy::too_many_lines)]
    pub(super) fn inbox_view(&mut self) -> InboxView {
        // The new-lane field's echo is taken first: it needs the text state mutably.
        let new_lane = (self.controller.lane_picker_open()
            && !self.controller.palette_triage_active())
        .then(|| {
            let current = self.controller.new_lane_input().to_owned();
            self.text.value(FieldId::NewLane, &current)
        });
        let controller = &self.controller;
        let selected = controller.selected_inbox_id();
        // Filing one highlighted row borrows the batch while the picker is open; the
        // screen keeps showing it as a plain highlighted row, not a selection.
        // Single mode only while the batch is exactly that one row; any other batch
        // is shown as the batch it is.
        let single = controller
            .lane_picker_single()
            .filter(|id| controller.inbox_batch_ids() == [*id]);
        let batch_count = if single.is_some() {
            0
        } else {
            controller.inbox_batch_count()
        };
        let lanes = controller.sections();
        let rows: Vec<InboxRow> = controller
            .inbox()
            .iter()
            .map(|item| {
                let in_batch = single != Some(item.id) && controller.inbox_batch_contains(item.id);
                let extraction = controller
                    .inbox_extraction(item.id)
                    .map(|view| (view.status, view.retrying));
                InboxRow {
                    id: item.id.to_string(),
                    title: item.title.clone(),
                    medium: item.medium,
                    kind: crate::medium_label(item.medium).to_owned(),
                    length: length_label(item.est_minutes),
                    est_minutes: item.est_minutes,
                    url_line: url_line(item.url.as_deref()),
                    // An item with no link has no page to fetch: its one line says so.
                    status_line: status_line(extraction)
                        .filter(|_| item.url.is_some())
                        .map(str::to_owned),
                    failed: matches!(extraction, Some((ExtractionStatus::Failed, _))),
                    selected: Some(item.id) == selected && !in_batch,
                    in_batch,
                    delete_hint: (Some(item.id) == selected).then(|| {
                        let control = self.delete_control(DeleteScope::Inbox, item.id);
                        Hint::new("⌫", &delete_action(&control.label))
                    }),
                    delete: (Some(item.id) == selected)
                        .then(|| self.delete_control(DeleteScope::Inbox, item.id)),
                    actions: controller.inbox_row_needs_recovery(item.id).then(|| {
                        InboxRowActions {
                            retry_label: "Retry".to_owned(),
                            open_link_label: item.url.is_some().then(|| "Open link".to_owned()),
                        }
                    }),
                }
            })
            .collect();
        let no_rows = rows.is_empty();
        let picker = controller.lane_picker_open().then(|| {
            let index = controller.lane_picker_index();
            let picker_lanes: Vec<PickerLane> = lanes
                .iter()
                .enumerate()
                .map(|(position, lane)| PickerLane {
                    id: lane.id.to_string(),
                    name: lane.name.clone(),
                    highlighted: index == Some(position),
                    colour: crate::theme::lane_colour(lane, position),
                })
                .collect();
            let single_title = single.and_then(|id| {
                controller
                    .inbox()
                    .iter()
                    .find(|item| item.id == id)
                    .map(|item| item.title.as_str())
            });
            build_picker(
                picker_title(batch_count, single_title),
                picker_lanes,
                new_lane,
            )
        });
        let triage_lanes = if lanes.is_empty() {
            vec![TriageLane {
                label: "Study".to_owned(),
                name: "Study".to_owned(),
                colour: crate::theme::lane_colour_index(0),
            }]
        } else {
            lanes
                .iter()
                .enumerate()
                .map(|(position, lane)| TriageLane {
                    label: lane.name.clone(),
                    name: lane.name.clone(),
                    colour: crate::theme::lane_colour(lane, position),
                })
                .collect()
        };
        InboxView {
            heading: "Inbox".to_owned(),
            rows_key: String::new(),
            cursor_id: None,
            cursor_delete: None,
            cursor_delete_hint: None,
            count_line: (!no_rows).then(|| format!("{} to file", rows.len())),
            columns: InboxColumns {
                title: "Title".to_owned(),
                kind: "Kind".to_owned(),
                length: "Length".to_owned(),
                action: "Action".to_owned(),
            },
            batch_count,
            batch_bar: (batch_count > 0 && picker.is_none()).then(|| BatchBar {
                count_line: format!("{batch_count} selected"),
                file: Hint::new("t", "file"),
                clear_label: "Clear".to_owned(),
            }),
            empty_message: rows
                .is_empty()
                .then(|| "Inbox empty. Press a, or choose Add, to capture something.".to_owned()),
            rows,
            triage_lanes,
            file_label: "File to…".to_owned(),
            kinds: kind_options(),
            estimates: super::EstimateMenu::new(),
            file_hint: (batch_count == 0).then(|| Hint::new("t", "file to lane")),
            picker,
            hints: if no_rows {
                Vec::new()
            } else {
                vec![
                    Hint::new("j/k", "move"),
                    Hint::new("space", "select"),
                    Hint::new("t", "file to lane"),
                    Hint::new("⌫", "delete"),
                ]
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        build_picker, delete_action, length_label, picker_title, status_line, FAILED, RETRYING,
    };
    use lestuds_core::ExtractionStatus;

    #[test]
    fn status_line_names_only_unfinished_extraction() {
        let pending = |retrying| Some((ExtractionStatus::Pending, retrying));
        assert_eq!(status_line(pending(false)), Some("Extracting"));
        assert_eq!(status_line(pending(true)), Some(RETRYING));
        assert_eq!(
            status_line(Some((ExtractionStatus::Failed, false))),
            Some(FAILED)
        );
        assert_eq!(status_line(Some((ExtractionStatus::Ok, false))), None);
        assert_eq!(status_line(None), None);
    }

    #[test]
    fn length_is_an_estimate_or_a_dash() {
        assert_eq!(length_label(Some(12)), "12 min");
        assert_eq!(length_label(Some(150)), "2 h 30 min");
        assert_eq!(length_label(None), "—");
    }

    #[test]
    fn the_delete_chip_names_its_action_without_the_ellipsis() {
        assert_eq!(delete_action("Delete…"), "delete");
        assert_eq!(delete_action("Confirm delete"), "confirm delete");
    }

    #[test]
    fn a_picker_without_lanes_carries_its_copy() {
        let picker = build_picker(picker_title(2, None), Vec::new(), None);
        assert!(picker.empty);
        assert_eq!(picker.empty_message.as_deref(), Some("No lanes yet."));
        assert_eq!(picker.title, "File 2 to…");
        let keys: Vec<&str> = picker.hints.iter().map(|hint| hint.key.as_str()).collect();
        assert_eq!(keys, ["Esc"], "nothing to choose or file into");
    }

    #[test]
    fn a_picker_with_lanes_names_its_keys() {
        let lane = super::PickerLane {
            id: "1".to_owned(),
            name: "Study".to_owned(),
            highlighted: true,
            colour: 0,
        };
        let picker = build_picker(picker_title(1, None), vec![lane], None);
        let keys: Vec<&str> = picker.hints.iter().map(|hint| hint.key.as_str()).collect();
        assert_eq!(keys, ["j/k", "↵", "Esc"]);
    }
}
