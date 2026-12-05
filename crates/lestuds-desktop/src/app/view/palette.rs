//! The ⌘K palette overlay.

use serde::Serialize;

use crate::app::command::FieldId;
use crate::app::text::TextValue;
use crate::app::AppState;
use crate::controller::{SearchPalettePhase, SEARCH_PALETTE_HINTS};

/// The palette card's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// No query yet.
    Blank,
    /// Waiting for the debounced search.
    Searching,
    /// The query failed.
    Error,
    /// The query matched nothing.
    NoMatches,
    /// The last row was completed.
    NoMoreResults,
    /// At least one row.
    Results,
}

impl From<SearchPalettePhase> for Phase {
    fn from(value: SearchPalettePhase) -> Self {
        match value {
            SearchPalettePhase::Blank => Self::Blank,
            SearchPalettePhase::Searching => Self::Searching,
            SearchPalettePhase::Error => Self::Error,
            SearchPalettePhase::NoMatches => Self::NoMatches,
            SearchPalettePhase::NoMoreResults => Self::NoMoreResults,
            SearchPalettePhase::Results => Self::Results,
        }
    }
}

/// One result row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PaletteRow {
    /// The item.
    pub id: String,
    /// The title.
    pub title: String,
    /// `"Study · Article · 12 min"`.
    pub meta: String,
    /// The match fragment, or the title when there is none.
    pub snippet: String,
    /// Whether the row is selected.
    pub selected: bool,
}

/// Everything the palette overlay draws.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaletteView {
    /// The query field.
    pub query: TextValue,
    /// Shown while the query is empty.
    pub placeholder: String,
    /// `"3 results"`, `"searching…"` and so on.
    pub count_label: String,
    /// The card's state.
    pub phase: Phase,
    /// The results.
    pub rows: Vec<PaletteRow>,
    /// What to say when there are no rows.
    pub message: Option<String>,
    /// The palette or session error.
    pub error: Option<String>,
    /// The palette notice.
    pub notice: Option<String>,
    /// The key legend.
    pub hints: String,
    /// The caps heading above the results.
    pub results_caps: String,
    /// The footer buttons.
    pub open_label: String,
    /// See `open_label`.
    pub done_label: String,
    /// See `open_label`.
    pub close_label: String,
}

impl AppState {
    pub(super) fn palette_view(&mut self) -> Option<PaletteView> {
        if !self.controller.search_palette_open() {
            return None;
        }
        let phase = self.controller.search_palette_phase();
        let palette = self.controller.search_palette();
        let count = palette.rows.len();
        let count_label = match phase {
            SearchPalettePhase::Blank => "type to search".to_owned(),
            SearchPalettePhase::Searching => "searching…".to_owned(),
            SearchPalettePhase::Error => "search failed".to_owned(),
            SearchPalettePhase::NoMatches => "no matches".to_owned(),
            SearchPalettePhase::NoMoreResults => "no remaining results".to_owned(),
            SearchPalettePhase::Results => {
                format!("{count} result{}", if count == 1 { "" } else { "s" })
            }
        };
        let message = match phase {
            SearchPalettePhase::Blank => Some("Type to search your saved items."),
            SearchPalettePhase::Searching => Some("Searching local titles and text…"),
            SearchPalettePhase::Error => Some("Search failed; edit the query or retry."),
            SearchPalettePhase::NoMatches => Some("No matches for this query."),
            SearchPalettePhase::NoMoreResults => {
                Some("No remaining results. Completed items leave the palette.")
            }
            SearchPalettePhase::Results => None,
        };
        let rows = if phase == SearchPalettePhase::Results {
            palette
                .rows
                .iter()
                .map(|row| PaletteRow {
                    id: row.item_id.to_string(),
                    title: row.title.clone(),
                    meta: meta_line(row),
                    snippet: if row.snippet.is_empty() {
                        row.title.clone()
                    } else {
                        row.snippet.clone()
                    },
                    selected: Some(row.item_id) == palette.selected,
                })
                .collect()
        } else {
            Vec::new()
        };
        let error = palette
            .error
            .clone()
            .or_else(|| self.controller.error().map(str::to_owned));
        let notice = palette.notice.clone();
        let query = palette.query.clone();
        Some(PaletteView {
            query: self.text.value(FieldId::Search, &query),
            placeholder: "Search titles and text…".to_owned(),
            count_label,
            phase: phase.into(),
            rows,
            message: message.map(str::to_owned),
            error,
            notice,
            hints: SEARCH_PALETTE_HINTS.to_owned(),
            results_caps: "RESULTS".to_owned(),
            open_label: "Open".to_owned(),
            done_label: "Done".to_owned(),
            close_label: "Close".to_owned(),
        })
    }
}

/// `"Done · Study · Article · 5 min"`: a captured item names the Inbox rather than a
/// lane, and an unknown estimate is left out instead of printed as a dash.
fn meta_line(row: &crate::SearchRow) -> String {
    let state = match row.state {
        lestuds_core::ItemState::Done => "Done · ",
        lestuds_core::ItemState::Archived => "Archived · ",
        _ => "",
    };
    let place = row.section.clone().unwrap_or_else(|| {
        if row.state == lestuds_core::ItemState::Inbox {
            "Inbox".to_owned()
        } else {
            "—".to_owned()
        }
    });
    let medium = crate::medium_label(row.medium);
    row.est_minutes.map_or_else(
        || format!("{state}{place} · {medium}"),
        |minutes| format!("{state}{place} · {medium} · {minutes} min"),
    )
}
