//! The estimate sheet and the Length cell's context menu.

use serde::Serialize;

use super::duration_label;
use crate::app::command::FieldId;
use crate::app::text::TextValue;
use crate::app::AppState;

/// The minutes the Length cell's menu offers as one-click presets.
const PRESETS: [u32; 5] = [15, 30, 45, 60, 120];

/// One preset in the menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EstimatePreset {
    /// What `setItemEstimate` sends.
    pub minutes: u32,
    /// `"15 min"`, `"1 h"`.
    pub label: String,
}

/// The Length cell's context menu: presets, then Edit, then Clear (only when one is set).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EstimateMenu {
    /// 15 min, 30 min, 45 min, 1 h, 2 h.
    pub presets: Vec<EstimatePreset>,
    /// `"Edit estimate…"`.
    pub edit_label: String,
    /// `"Clear estimate"`.
    pub clear_label: String,
}

impl EstimateMenu {
    pub(super) fn new() -> Self {
        Self {
            presets: PRESETS
                .iter()
                .map(|minutes| EstimatePreset {
                    minutes: *minutes,
                    label: duration_label(*minutes),
                })
                .collect(),
            edit_label: "Edit estimate…".to_owned(),
            clear_label: "Clear estimate".to_owned(),
        }
    }
}

/// The small centred sheet behind `Edit estimate…`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EstimateSheetView {
    /// `"Estimate"`.
    pub heading: String,
    /// The item's title, under the heading.
    pub item_title: String,
    /// The field's label.
    pub label: String,
    /// The field.
    pub field: TextValue,
    /// Shown while the field is empty.
    pub placeholder: String,
    /// `"Use minutes, like 45 or 1h30."` after an unreadable entry, or a save failure.
    pub error: Option<String>,
    /// Whether a save is running.
    pub saving: bool,
    /// The save button.
    pub save_label: String,
    /// The cancel button.
    pub cancel_label: String,
    /// The key hint.
    pub hint: String,
}

impl AppState {
    /// The sheet, while it is open.
    pub(crate) fn estimate_view(&mut self) -> Option<EstimateSheetView> {
        if !self.estimate.is_open() {
            return None;
        }
        let field = self.text.value(FieldId::Estimate, self.estimate.text());
        Some(EstimateSheetView {
            heading: "Estimate".to_owned(),
            item_title: self.estimate.title().to_owned(),
            label: "Length".to_owned(),
            field,
            placeholder: "45, 1h30 or 1:30".to_owned(),
            error: self.estimate.error().map(ToOwned::to_owned),
            saving: self.estimate.saving(),
            save_label: "Save".to_owned(),
            cancel_label: "Cancel".to_owned(),
            hint: "↵ Save · Esc Cancel".to_owned(),
        })
    }
}
