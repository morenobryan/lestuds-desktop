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
    /// `"Triage 2 to…"`.
    pub title: String,
    /// The lanes to choose from.
    pub lanes: Vec<PickerLane>,
    /// Whether there are no lanes yet.
    pub empty: bool,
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
    /// Lane names for the per-row triage buttons.
    pub triage_lanes: Vec<String>,
    /// The batch picker, while open.
    pub picker: Option<LanePicker>,
    /// The key hints.
    pub hints: Vec<String>,
    /// Shown when the inbox is empty.
    pub empty_message: Option<String>,
}

const fn extraction_word(status: Option<(ExtractionStatus, bool)>) -> &'static str {
    match status {
        Some((ExtractionStatus::Pending, true)) => "retrying",
        Some((ExtractionStatus::Pending, false)) => "extracting",
        Some((ExtractionStatus::Failed, _)) => "failed",
        Some((ExtractionStatus::Manual, _)) => "manual",
        Some((ExtractionStatus::Ok, _)) => "ok",
        None => "unknown",
    }
}

impl AppState {
    pub(super) fn inbox_view(&self) -> InboxView {
        let controller = &self.controller;
        let selected = controller.selected_inbox_id();
        let batch_count = controller.inbox_batch_count();
        let lanes = controller.sections();
        let rows: Vec<InboxRow> = controller
            .inbox()
            .iter()
            .map(|item| {
                let in_batch = controller.inbox_batch_contains(item.id);
                let estimate = item.est_minutes.map_or_else(
                    || "no estimate".to_owned(),
                    |minutes| format!("{minutes} min"),
                );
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
                    status_line: format!("{status} · {estimate}"),
                    selected: Some(item.id) == selected && !in_batch,
                    in_batch,
                }
            })
            .collect();
        let picker = controller.lane_picker_open().then(|| {
            let index = controller.lane_picker_index();
            LanePicker {
                title: format!("Triage {batch_count} to…"),
                lanes: lanes
                    .iter()
                    .enumerate()
                    .map(|(position, lane)| PickerLane {
                        id: lane.id.to_string(),
                        name: lane.name.clone(),
                        highlighted: index == Some(position),
                    })
                    .collect(),
                empty: lanes.is_empty(),
            }
        });
        let triage_lanes = if lanes.is_empty() {
            vec!["Study".to_owned()]
        } else {
            lanes.iter().map(|lane| lane.name.clone()).collect()
        };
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
            picker,
            hints: [
                "j/k move",
                "space select",
                "t lane picker",
                "↵ assign",
                "esc close",
            ]
            .iter()
            .map(|hint| (*hint).to_owned())
            .collect(),
        }
    }
}
