//! The Inbox screen.

use lestuds_core::{ExtractionStatus, Medium};
use serde::Serialize;

use super::medium_caps;
use crate::app::flow_delete::DeleteScope;
use crate::app::AppState;

/// One captured item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxRow {
    /// The item.
    pub id: String,
    /// The title.
    pub title: String,
    /// The medium, for its colour.
    pub medium: Medium,
    /// The medium's upper-case caption.
    pub medium_caps: String,
    /// The source URL, or `no URL`.
    pub url_line: String,
    /// `"Extracting · no estimate"`, `"9 min"` once extracted, or none.
    pub status_line: Option<String>,
    /// Whether the row is the cursor row (never while it is in the batch).
    pub selected: bool,
    /// Whether the row is in the triage batch.
    pub in_batch: bool,
    /// Recovery actions, only on a row whose extraction failed or is retrying.
    pub actions: Option<InboxRowActions>,
    /// Delete, only on the cursor row.
    pub delete: Option<super::DeleteControl>,
}

/// What a row whose extraction did not succeed can do about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
}

/// One per-row triage button: the lane to send to and the button's label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TriageLane {
    /// The lane name sent with `triageItem`.
    pub name: String,
    /// The lane's name as a menu item.
    pub label: String,
}

/// The bar under the heading while rows are selected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchBar {
    /// `"File 2 to…"`: opens the lane picker.
    pub file_label: String,
    /// `"Clear selection"`.
    pub clear_label: String,
}

/// Everything the Inbox screen draws.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxView {
    /// `"Inbox · 2 selected"`.
    pub heading: String,
    /// How many rows are in the batch.
    pub batch_count: usize,
    /// The batch actions, only while rows are selected.
    pub batch_bar: Option<BatchBar>,
    /// The captured items.
    pub rows: Vec<InboxRow>,
    /// Lane names for the per-row "File to…" menu.
    pub triage_lanes: Vec<TriageLane>,
    /// The per-row menu button, `"File to…"`.
    pub file_label: String,
    /// The batch picker, while open.
    pub picker: Option<LanePicker>,
    /// The key hints.
    pub hints: Vec<String>,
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
fn cut_at_grapheme(title: &str, max: usize) -> String {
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

fn build_picker(title: String, lanes: Vec<PickerLane>) -> LanePicker {
    let empty = lanes.is_empty();
    LanePicker {
        title,
        lanes,
        empty,
        empty_message: empty.then(|| "No lanes yet.".to_owned()),
        cancel_label: "Cancel".to_owned(),
    }
}

const RETRYING: &str = "Couldn't fetch the page yet · retrying";
const FAILED: &str = "Couldn't fetch the page";
const OK: &str = "Ready";

const fn extraction_word(status: Option<(ExtractionStatus, bool)>) -> &'static str {
    match status {
        Some((ExtractionStatus::Pending, true)) => RETRYING,
        Some((ExtractionStatus::Pending, false)) => "Extracting",
        Some((ExtractionStatus::Failed, _)) => FAILED,
        Some((ExtractionStatus::Manual, _)) => "Manual",
        Some((ExtractionStatus::Ok, _)) => OK,
        None => "Unknown",
    }
}

/// `"Extracting · no estimate"`, `"9 min"` when extraction is done (the status word is
/// dropped; a missing estimate there leaves no line), or just the plain failure words
/// when extraction has not produced an estimate (a missing estimate there is noise).
fn status_line(status: &'static str, minutes: Option<u32>) -> Option<String> {
    match (minutes, status) {
        (Some(minutes), OK) => Some(format!("{minutes} min")),
        (None, OK) => None,
        (Some(minutes), _) => Some(format!("{status} · {minutes} min")),
        (None, RETRYING | FAILED) => Some(status.to_owned()),
        (None, _) => Some(format!("{status} · no estimate")),
    }
}

impl AppState {
    #[allow(clippy::too_many_lines)]
    pub(super) fn inbox_view(&self) -> InboxView {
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
                let status = extraction_word(
                    controller
                        .inbox_extraction(item.id)
                        .map(|view| (view.status, view.retrying)),
                );
                InboxRow {
                    id: item.id.to_string(),
                    title: item.title.clone(),
                    medium: item.medium,
                    medium_caps: medium_caps(item.medium),
                    url_line: item.url.clone().unwrap_or_else(|| "no URL".to_owned()),
                    status_line: status_line(status, item.est_minutes),
                    selected: Some(item.id) == selected && !in_batch,
                    in_batch,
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
                })
                .collect();
            let single_title = single.and_then(|id| {
                controller
                    .inbox()
                    .iter()
                    .find(|item| item.id == id)
                    .map(|item| item.title.as_str())
            });
            build_picker(picker_title(batch_count, single_title), picker_lanes)
        });
        let names: Vec<String> = if lanes.is_empty() {
            vec!["Study".to_owned()]
        } else {
            lanes.iter().map(|lane| lane.name.clone()).collect()
        };
        let triage_lanes = names
            .into_iter()
            .map(|name| TriageLane {
                label: name.clone(),
                name,
            })
            .collect();
        InboxView {
            heading: if batch_count == 0 {
                "Inbox".to_owned()
            } else {
                format!("Inbox · {batch_count} selected")
            },
            batch_count,
            batch_bar: (batch_count > 0 && picker.is_none()).then(|| BatchBar {
                file_label: picker_title(batch_count, None),
                clear_label: "Clear selection".to_owned(),
            }),
            empty_message: rows
                .is_empty()
                .then(|| "Inbox empty. Add a URL above to capture an article.".to_owned()),
            rows,
            triage_lanes,
            file_label: "File to…".to_owned(),
            picker,
            hints: if no_rows {
                Vec::new()
            } else {
                [
                    "j/k move",
                    "space select",
                    "t file to lane",
                    "↵ file",
                    "⌫ delete",
                ]
                .iter()
                .map(|hint| (*hint).to_owned())
                .collect()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{build_picker, picker_title, status_line, FAILED, OK, RETRYING};

    #[test]
    fn failed_and_retrying_rows_drop_the_missing_estimate() {
        assert_eq!(
            status_line(FAILED, None).as_deref(),
            Some("Couldn't fetch the page")
        );
        assert_eq!(
            status_line(RETRYING, None).as_deref(),
            Some("Couldn't fetch the page yet · retrying")
        );
        assert_eq!(
            status_line("Extracting", None).as_deref(),
            Some("Extracting · no estimate")
        );
        assert_eq!(
            status_line(FAILED, Some(4)).as_deref(),
            Some("Couldn't fetch the page · 4 min")
        );
    }

    #[test]
    fn an_extracted_row_shows_only_the_estimate() {
        assert_eq!(status_line(OK, Some(1)).as_deref(), Some("1 min"));
        assert_eq!(status_line(OK, None), None);
    }

    #[test]
    fn a_picker_without_lanes_carries_its_copy() {
        let picker = build_picker(picker_title(2, None), Vec::new());
        assert!(picker.empty);
        assert_eq!(picker.empty_message.as_deref(), Some("No lanes yet."));
        assert_eq!(picker.title, "File 2 to…");
    }
}
