//! The Library screen: every queued, reading or done item in one ruled table, filtered by
//! status and lane, ignoring the Bench's moment and limits.

use lestuds_core::{Item, Medium};
use serde::Serialize;

use super::{duration_label, Hint, Segment};
use crate::app::view_state::{kind_options, CaptureMediumOption};
use crate::app::AppState;
use crate::library::{status_label, LibraryStatus};

/// The table's column heads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryColumns {
    /// `"Title"`.
    pub title: String,
    /// `"Lane"`.
    pub lane: String,
    /// `"Kind"`.
    pub kind: String,
    /// `"Length"`.
    pub length: String,
    /// `"Status"`.
    pub status: String,
}

/// One item in the table.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryRow {
    /// The item.
    pub id: String,
    /// The title.
    pub title: String,
    /// Under the title: the site, else the byline.
    pub sub: Option<String>,
    /// The lane name, or an em dash.
    pub lane: String,
    /// The lane's line colour index; `None` for an unfiled item.
    pub lane_colour: Option<u8>,
    /// The lane's id, for the lane menu's checkmark and `setItemLane`.
    pub section: Option<String>,
    /// `"Article"`, `"Paper"` and so on.
    pub kind: String,
    /// The medium, for its icon.
    pub medium: Medium,
    /// `"15 min"`, `"2 h"` or an em dash.
    pub length: String,
    /// The estimate in minutes, for the menu's checkmark; `None` while there is none.
    pub est_minutes: Option<u32>,
    /// `"Queued"`, `"In progress"` or `"Done"`.
    pub status_label: String,
    /// Whether the item is done, so the status is drawn quiet.
    pub done: bool,
    /// Whether the row is the cursor row.
    pub selected: bool,
}

/// Everything the Library screen draws.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryView {
    /// `"Library"`.
    pub heading: String,
    /// `"19 items"`, none while nothing is listed.
    pub count_line: Option<String>,
    /// The caption of the status control, `"status"`.
    pub status_caption: String,
    /// Active / Done / All; a segment's value is what `setLibraryStatus` sends.
    pub status_options: Vec<Segment>,
    /// The caption of the lane control, `"lane"`.
    pub lane_caption: String,
    /// All lanes, then each lane; a segment's value is a lane id, empty for all lanes.
    pub lane_options: Vec<Segment>,
    /// The column heads.
    pub columns: LibraryColumns,
    /// The listed items, in order.
    pub rows: Vec<LibraryRow>,
    /// Names the rows. The runtime sets it and sends `rows` only while the front end does
    /// not hold them; empty when there are none. See `Delivery`.
    pub rows_key: String,
    /// The selected row, kept out of `rows` so moving the cursor does not resend them.
    pub selected_id: Option<String>,
    /// The kinds the Kind cell's context menu offers.
    pub kinds: Vec<CaptureMediumOption>,
    /// The Length cell's context menu.
    pub estimates: super::EstimateMenu,
    /// The key hints.
    pub hints: Vec<Hint>,
    /// Shown when no row is listed.
    pub empty_message: Option<String>,
}

const EMPTY_LIBRARY: &str =
    "Your Library is empty. File items from the Inbox and they appear here.";
const NO_MATCH: &str = "Nothing matches these filters.";

fn count_line(count: usize) -> Option<String> {
    match count {
        0 => None,
        1 => Some("1 item".to_owned()),
        many => Some(format!("{many} items")),
    }
}

/// The muted line under a library title: the site, else the byline.
#[must_use]
pub fn site_line(item: &Item) -> Option<String> {
    [item.site.as_deref(), item.byline.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .find(|text| !text.is_empty())
        .map(str::to_owned)
}

impl AppState {
    pub(super) fn library_view(&self) -> LibraryView {
        let controller = &self.controller;
        let selected = controller.selected_library_id();
        let rows: Vec<LibraryRow> = controller
            .library_rows()
            .into_iter()
            .map(|item| LibraryRow {
                id: item.id.to_string(),
                title: item.title.clone(),
                sub: site_line(item),
                lane: item
                    .section_id
                    .and_then(|id| {
                        controller
                            .sections()
                            .iter()
                            .find(|section| section.id == id)
                            .map(|section| section.name.clone())
                    })
                    .unwrap_or_else(|| "—".to_owned()),
                lane_colour: item
                    .section_id
                    .and_then(|section| controller.lane_colour_of_id(section)),
                section: item.section_id.map(|section| section.to_string()),
                kind: crate::medium_label(item.medium).to_owned(),
                medium: item.medium,
                length: item
                    .est_minutes
                    .map_or_else(|| "—".to_owned(), duration_label),
                est_minutes: item.est_minutes,
                status_label: status_label(item.state).to_owned(),
                done: item.state == lestuds_core::ItemState::Done,
                selected: Some(item.id) == selected,
            })
            .collect();
        let status = controller.library_status();
        let status_options = [
            (LibraryStatus::Active, "Active"),
            (LibraryStatus::Done, "Done"),
            (LibraryStatus::All, "All"),
        ]
        .into_iter()
        .map(|(option, label)| Segment::new(label, option == status, option.value()))
        .collect();
        let lane = controller.library_lane();
        let lane_options = std::iter::once(Segment::new("All lanes", lane.is_none(), ""))
            .chain(
                controller
                    .sections()
                    .iter()
                    .enumerate()
                    .map(|(position, section)| {
                        Segment::new(
                            section.name.clone(),
                            lane == Some(section.id),
                            section.id.to_string(),
                        )
                        .with_colour(crate::theme::lane_colour(section, position))
                    }),
            )
            .collect();
        let nothing_filed = controller.library().is_empty();
        let empty = rows.is_empty();
        LibraryView {
            heading: "Library".to_owned(),
            rows_key: String::new(),
            selected_id: None,
            count_line: count_line(rows.len()),
            status_caption: "status".to_owned(),
            status_options,
            lane_caption: "lane".to_owned(),
            lane_options,
            columns: LibraryColumns {
                title: "Title".to_owned(),
                lane: "Lane".to_owned(),
                kind: "Kind".to_owned(),
                length: "Length".to_owned(),
                status: "Status".to_owned(),
            },
            kinds: kind_options(),
            estimates: super::EstimateMenu::new(),
            hints: if empty {
                Vec::new()
            } else {
                vec![
                    Hint::new("j/k", "move"),
                    Hint::new("↵", "open"),
                    Hint::new("i", "Inbox"),
                    Hint::new("⌘K", "search"),
                ]
            },
            empty_message: empty.then(|| {
                if nothing_filed {
                    EMPTY_LIBRARY
                } else {
                    NO_MATCH
                }
                .to_owned()
            }),
            rows,
        }
    }
}
