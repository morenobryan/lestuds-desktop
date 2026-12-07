//! The Add sheet's render-ready view: every label, hint and enabled flag is computed here.

use serde::Serialize;

use crate::app::command::{AddFieldId, FieldId};
use crate::app::flow_add::LinkStatus;
use crate::app::text::TextValue;
use crate::app::view_state::{kind_options, CaptureMediumOption, Tone};
use crate::app::AppState;
use lestuds_core::Medium;

/// The line under the link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddStatus {
    /// Colouring: info while reading, a neutral confirmation, or amber when unreadable.
    pub tone: Tone,
    /// The words.
    pub text: String,
    /// Whether the status is a reading in progress.
    pub busy: bool,
}

/// One lane the sheet can file into; the Inbox has no id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddLaneOption {
    /// The lane id `setAddLane` sends, absent for the Inbox.
    pub id: Option<String>,
    /// The menu label.
    pub name: String,
    /// The lane's line colour index, absent for the Inbox.
    pub colour: Option<u8>,
}

/// The Add sheet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddSheetView {
    /// `"Add"`.
    pub heading: String,
    /// The link field's label.
    pub link_label: String,
    /// The link field.
    pub link: TextValue,
    /// Shown while the link is empty.
    pub link_placeholder: String,
    /// The line under the link while it is being read or after.
    pub status: Option<AddStatus>,
    /// The title field's label.
    pub title_label: String,
    /// The title field.
    pub title: TextValue,
    /// Shown while the title is empty.
    pub title_placeholder: String,
    /// The description field's label.
    pub description_label: String,
    /// The description field.
    pub description: TextValue,
    /// Shown while the description is empty.
    pub description_placeholder: String,
    /// The kind control's label.
    pub kind_label: String,
    /// The chosen kind.
    pub medium: Medium,
    /// The kinds, in order.
    pub mediums: Vec<CaptureMediumOption>,
    /// The length field's label.
    pub length_label: String,
    /// The length field.
    pub length: TextValue,
    /// Shown while the length is empty.
    pub length_placeholder: String,
    /// The lane menu's label.
    pub lane_label: String,
    /// The chosen lane id, absent for the Inbox.
    pub lane: Option<String>,
    /// The Inbox, then every lane.
    pub lanes: Vec<AddLaneOption>,
    /// Why the last save failed, or what is missing.
    pub error: Option<String>,
    /// Whether a save is running.
    pub saving: bool,
    /// The save button.
    pub add_label: String,
    /// The cancel button.
    pub cancel_label: String,
    /// The key hint under the buttons.
    pub hint: String,
}

impl AppState {
    /// The sheet, while it is open.
    pub(crate) fn add_view(&mut self) -> Option<AddSheetView> {
        if !self.add.is_open() {
            return None;
        }
        let mut field = |id: AddFieldId| {
            self.text
                .value(FieldId::Add { field: id }, self.add.field_text(id))
        };
        let (link, title, description, length) = (
            field(AddFieldId::Link),
            field(AddFieldId::Title),
            field(AddFieldId::Description),
            field(AddFieldId::Length),
        );
        let status = match self.add.status() {
            LinkStatus::Idle => None,
            LinkStatus::Reading => Some(AddStatus {
                tone: Tone::Info,
                text: "Reading the page…".to_owned(),
                busy: true,
            }),
            LinkStatus::Filled => Some(AddStatus {
                tone: Tone::Notice,
                text: "Filled in from the page".to_owned(),
                busy: false,
            }),
            LinkStatus::Unreadable => Some(AddStatus {
                tone: Tone::Info,
                text: "Couldn't read the page. Fill in the rest yourself.".to_owned(),
                busy: false,
            }),
            LinkStatus::Saved(saved) => Some(AddStatus {
                tone: Tone::Info,
                text: format!("Already saved: {saved}"),
                busy: false,
            }),
        };
        let lanes = std::iter::once(AddLaneOption {
            id: None,
            name: "Inbox".to_owned(),
            colour: None,
        })
        .chain(
            self.controller
                .sections()
                .iter()
                .enumerate()
                .map(|(position, lane)| AddLaneOption {
                    id: Some(lane.id.to_string()),
                    name: lane.name.clone(),
                    colour: Some(crate::theme::lane_colour(lane, position)),
                }),
        )
        .collect();
        Some(AddSheetView {
            heading: "Add".to_owned(),
            link_label: "Link".to_owned(),
            link,
            link_placeholder: "Paste a link, or leave empty for a book, project, course or podcast"
                .to_owned(),
            status,
            title_label: "Title".to_owned(),
            title,
            title_placeholder: "Defaults to the page title".to_owned(),
            description_label: "Description".to_owned(),
            description,
            description_placeholder: "Why it is worth your time (saved as notes)".to_owned(),
            kind_label: "Kind".to_owned(),
            medium: self.add.medium(),
            mediums: kind_options(),
            length_label: "Length".to_owned(),
            length,
            length_placeholder: "45m or 1h 30m".to_owned(),
            lane_label: "Lane".to_owned(),
            lane: self.add.lane().map(|id| id.to_string()),
            lanes,
            error: self.add.error().map(ToOwned::to_owned),
            saving: self.add.saving(),
            add_label: if self.add.saving() {
                "Adding…"
            } else {
                "Add"
            }
            .to_owned(),
            cancel_label: "Cancel".to_owned(),
            hint: "↵ Add · ⌘↵ from the description · Esc Cancel".to_owned(),
        })
    }
}
