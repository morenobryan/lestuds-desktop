//! Render-ready builders for [`super::ViewState`], one module per screen.
//!
//! Every label, count, hint and enabled flag the GPUI views computed is computed
//! here, so the front end only draws what it is handed.

mod add;
mod bench;
mod chrome;
mod detail;
mod estimate;
mod inbox;
mod library;
mod pairing;
mod palette;
mod reader;
mod review;
mod settings;
mod shortcuts;

use serde::Serialize;

pub use add::{AddLaneOption, AddSheetView, AddStatus};
pub use bench::{
    extraction_word, footer_line, progress_label, BenchView, BoardColumns, BoardRow, LaneTab,
    RowActions, FINISHED_PROGRESS,
};
pub use detail::{
    CardProgress, DetailActions, DetailCard, DetailEmpty, DetailField, DetailView, MetadataLine,
};
pub use estimate::{EstimateMenu, EstimatePreset, EstimateSheetView};
pub use inbox::cut_at_grapheme;
pub use inbox::{length_label, status_line as extraction_status_line, url_line};
pub use inbox::{
    BatchBar, InboxColumns, InboxRow, InboxRowActions, InboxView, LanePicker, PickerLane,
    TriageLane,
};
pub use library::site_line;
pub use library::{LibraryColumns, LibraryRow, LibraryView};
pub use pairing::PairingView;
pub use palette::{PaletteRow, PaletteView, Phase};
pub use reader::{ReaderView, RestoreView};
pub use review::{
    log_tail, suggestion_links, verdict_links, LinkTarget, ReviewColumns, ReviewTrigger,
    ReviewView, RunTone, RunView, SuggestionCard, VerdictCard,
};
pub use settings::{
    AutoFileView, BackupView, CalendarView, CommandEditor, CommandRowView, ConnectionView,
    LaneColourOption, LaneRow, LanesView, OriginRow, PortView, ReaderSettingsView, RotateView,
    SettingsBody, SettingsView,
};
pub use shortcuts::{ShortcutGroup, ShortcutRow, ShortcutsView};

use lestuds_core::ItemState;

use crate::app::AppState;
use crate::controller::View;

/// One footer key hint: the key as typed and what it does, kept apart so the front end can
/// set the key bold. Keys are written out, never split from a sentence, so a key may hold
/// spaces (`"Tab or 1/2"`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hint {
    /// The key or keys, e.g. `"x"`, `"j/k"`, `"⌘⌫"`.
    pub key: String,
    /// What the key does, e.g. `"mark done"`.
    pub action: String,
}

impl Hint {
    /// A hint from its key and action.
    #[must_use]
    pub fn new(key: &str, action: &str) -> Self {
        Self {
            key: key.to_owned(),
            action: action.to_owned(),
        }
    }
}

/// The Delete button on a row, header or palette result, and its confirmation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteControl {
    /// `"Delete…"`, or `"Confirm delete"` once armed.
    pub label: String,
    /// Whether the next press deletes.
    pub armed: bool,
    /// The line explaining the confirmation and the undo window, while armed.
    pub confirm_line: Option<String>,
}

/// One choice in a segmented control.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Segment {
    /// The visible label.
    pub label: String,
    /// Whether this choice is the current one.
    pub active: bool,
    /// What the front end sends back for this choice: decimal minutes (empty for
    /// 60+), a place, a lane id (empty for all lanes) or a typography step name.
    pub value: String,
    /// The full name, for the tooltip and the accessibility label, when the visible
    /// label is a compact letter.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    /// A lane choice's line colour index; absent for every other segment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colour: Option<u8>,
}

impl Segment {
    pub(crate) fn new(label: impl Into<String>, active: bool, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            active,
            value: value.into(),
            help: None,
            colour: None,
        }
    }

    pub(crate) const fn with_colour(mut self, colour: u8) -> Self {
        self.colour = Some(colour);
        self
    }

    pub(crate) fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }
}

/// The plain lifecycle word used on bench rows.
#[must_use]
pub const fn status_word(state: ItemState) -> &'static str {
    match state {
        ItemState::Inbox => "inbox",
        ItemState::Queued => "queued",
        ItemState::Reading => "reading",
        ItemState::Done => "done",
        ItemState::Archived => "archived",
    }
}

/// The capitalised lifecycle word used on the detail rail.
#[must_use]
pub const fn state_label(state: ItemState) -> &'static str {
    match state {
        ItemState::Inbox => "Inbox",
        ItemState::Queued => "Queued",
        ItemState::Reading => "Reading",
        ItemState::Done => "Done",
        ItemState::Archived => "Archived",
    }
}

/// An estimate in words: minutes under two hours, then hours (`"2 h 30 min"`).
/// The reader's and item screen's back button: the list they return to.
pub(crate) fn back_label(list: crate::controller::View) -> String {
    match list {
        crate::controller::View::Inbox => "← Inbox".to_owned(),
        crate::controller::View::Library => "← Library".to_owned(),
        _ => "← Bench".to_owned(),
    }
}

#[must_use]
pub fn duration_label(minutes: u32) -> String {
    if minutes < 120 {
        return format!("{minutes} min");
    }
    match (minutes / 60, minutes % 60) {
        (hours, 0) => format!("{hours} h"),
        (hours, rest) => format!("{hours} h {rest} min"),
    }
}

impl AppState {
    /// The full frame: chrome plus the active screen and the overlays.
    pub(crate) fn build_view_state(&mut self) -> super::ViewState {
        let mut state = self.chrome();
        match state.view {
            View::Bench => state.bench = Some(self.bench_view()),
            View::Inbox => state.inbox = Some(self.inbox_view()),
            View::Library => state.library = Some(self.library_view()),
            View::Reader => {
                state.reader = self.reader_view();
                if state.reader.is_none() {
                    state.reader_empty = Some("No article is open.".to_owned());
                }
            }
            View::Detail => {
                state.detail = self.detail_view();
                if state.detail.is_none() {
                    state.detail_empty = Some(DetailEmpty::new());
                }
            }
            View::Review => state.review = Some(self.review_view()),
            View::Settings => state.settings = Some(self.settings_view()),
        }
        state.palette = self.palette_view();
        state.pairing = self.pairing_view();
        state.add = self.add_view();
        state.estimate = self.estimate_view();
        state.shortcuts = self.shortcuts_open.then(shortcuts::shortcuts_view);
        state
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod duration_tests {
    use super::duration_label;

    #[test]
    fn short_estimates_stay_in_minutes() {
        assert_eq!(duration_label(1), "1 min");
        assert_eq!(duration_label(119), "119 min");
    }

    #[test]
    fn long_estimates_use_hours() {
        assert_eq!(duration_label(120), "2 h");
        assert_eq!(duration_label(150), "2 h 30 min");
        assert_eq!(duration_label(600), "10 h");
        assert_eq!(duration_label(601), "10 h 1 min");
    }
}
