//! The Inbox screen.

use lestuds_core::{ExtractionStatus, Medium};
use serde::Serialize;

use super::medium_caps;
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
    /// `"extracting · no estimate"`.
    pub status_line: String,
    /// Whether the row is the cursor row (never while it is in the batch).
    pub selected: bool,
    /// Whether the row is in the triage batch.
    pub in_batch: bool,
    /// Recovery actions, only on a row whose extraction failed or is retrying.
    pub actions: Option<InboxRowActions>,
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

/// Everything the Inbox screen draws.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxView {
    /// `"Inbox · 2 selected"`.
    pub heading: String,
    /// How many rows are in the batch.
    pub batch_count: usize,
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
fn picker_title(batch_count: usize, single: Option<&str>) -> String {
    let Some(title) = single else {
        return format!("File {batch_count} to…");
    };
    let title = title.trim();
    if title.chars().count() <= PICKER_TITLE_CHARS {
        return format!("File “{title}” to…");
    }
    let cut: String = title.chars().take(PICKER_TITLE_CHARS).collect();
    format!("File “{}…” to…", cut.trim_end())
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

const RETRYING: &str = "couldn't fetch the page yet · retrying";
const FAILED: &str = "couldn't fetch the page";

const fn extraction_word(status: Option<(ExtractionStatus, bool)>) -> &'static str {
    match status {
        Some((ExtractionStatus::Pending, true)) => RETRYING,
        Some((ExtractionStatus::Pending, false)) => "extracting",
        Some((ExtractionStatus::Failed, _)) => FAILED,
        Some((ExtractionStatus::Manual, _)) => "manual",
        Some((ExtractionStatus::Ok, _)) => "ok",
        None => "unknown",
    }
}

/// `"extracting · no estimate"`, `"ok · 9 min"`, or just the plain failure words when
/// extraction has not produced an estimate (a missing estimate there is noise).
fn status_line(status: &'static str, minutes: Option<u32>) -> String {
    match (minutes, status) {
        (Some(minutes), _) => format!("{status} · {minutes} min"),
        (None, RETRYING | FAILED) => status.to_owned(),
        (None, _) => format!("{status} · no estimate"),
    }
}

impl AppState {
    pub(super) fn inbox_view(&self) -> InboxView {
        let controller = &self.controller;
        let selected = controller.selected_inbox_id();
        // Filing one highlighted row borrows the batch while the picker is open; the
        // screen keeps showing it as a plain highlighted row, not a selection.
        let single = controller.lane_picker_single();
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
                    actions: controller.inbox_row_needs_recovery(item.id).then(|| {
                        InboxRowActions {
                            retry_label: "Retry".to_owned(),
                            open_link_label: item.url.is_some().then(|| "Open link".to_owned()),
                        }
                    }),
                }
            })
            .collect();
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
            empty_message: rows
                .is_empty()
                .then(|| "Inbox empty. Add a URL above to capture an article.".to_owned()),
            rows,
            triage_lanes,
            file_label: "File to…".to_owned(),
            picker,
            hints: ["j/k move", "space select", "t file to lane", "↵ file"]
                .iter()
                .map(|hint| (*hint).to_owned())
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{build_picker, picker_title, status_line, FAILED, RETRYING};

    #[test]
    fn failed_and_retrying_rows_drop_the_missing_estimate() {
        assert_eq!(status_line(FAILED, None), "couldn't fetch the page");
        assert_eq!(
            status_line(RETRYING, None),
            "couldn't fetch the page yet · retrying"
        );
        assert_eq!(status_line("extracting", None), "extracting · no estimate");
        assert_eq!(
            status_line(FAILED, Some(4)),
            "couldn't fetch the page · 4 min"
        );
    }

    #[test]
    fn a_picker_without_lanes_carries_its_copy() {
        let picker = build_picker(picker_title(2, None), Vec::new());
        assert!(picker.empty);
        assert_eq!(picker.empty_message.as_deref(), Some("No lanes yet."));
        assert_eq!(picker.title, "File 2 to…");
    }
}
