//! Render-ready builders for [`super::ViewState`], one module per screen.
//!
//! Every label, count, hint and enabled flag the GPUI views computed is computed
//! here, so the front end only draws what it is handed.

mod bench;
mod chrome;
mod detail;
mod inbox;
mod pairing;
mod palette;
mod reader;
mod review;
mod settings;

use serde::Serialize;

pub use bench::{BenchHero, BenchRowView, BenchView, LaneTab};
pub use detail::{CardProgress, DetailActions, DetailCard, DetailField, DetailView, MetadataLine};
pub use inbox::{InboxRow, InboxView, LanePicker, PickerLane};
pub use pairing::PairingView;
pub use palette::{PaletteRow, PaletteView, Phase};
pub use reader::{ReaderView, RestoreView};
pub use review::{
    log_tail, suggestion_links, verdict_links, LinkTarget, ReviewTrigger, ReviewView, RunTone,
    RunView, SuggestionCard, VerdictCard,
};
pub use settings::{
    AutoFileView, BackupView, CalendarView, CommandEditor, CommandRowView, ConnectionView,
    FocusRow, OriginRow, PortView, ReaderSettingsView, RotateView, SettingsBody, SettingsView,
};

use lestuds_core::{ItemState, Medium};

use crate::app::AppState;
use crate::controller::{Controller, View};
use crate::settings::SettingsUi;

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
}

impl Segment {
    pub(crate) fn new(label: impl Into<String>, active: bool, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            active,
            value: value.into(),
        }
    }
}

/// The plain lifecycle word used on bench rows.
pub(crate) const fn status_word(state: ItemState) -> &'static str {
    match state {
        ItemState::Inbox => "inbox",
        ItemState::Queued => "queued",
        ItemState::Reading => "reading",
        ItemState::Done => "done",
        ItemState::Archived => "archived",
    }
}

/// The capitalised lifecycle word used on the detail rail.
pub(crate) const fn state_label(state: ItemState) -> &'static str {
    match state {
        ItemState::Inbox => "Inbox",
        ItemState::Queued => "Queued",
        ItemState::Reading => "Reading",
        ItemState::Done => "Done",
        ItemState::Archived => "Archived",
    }
}

/// The medium's upper-case caption.
pub(crate) fn medium_caps(medium: Medium) -> String {
    crate::medium_label(medium).to_uppercase()
}

impl AppState {
    /// The full frame: chrome plus the active screen and the overlays.
    pub(crate) fn build_view_state(&mut self) -> super::ViewState {
        let mut state = self.chrome();
        match state.view {
            View::Bench => state.bench = Some(self.bench_view()),
            View::Inbox => state.inbox = Some(self.inbox_view()),
            View::Reader => state.reader = self.reader_view(),
            View::Detail => state.detail = self.detail_view(),
            View::Review => state.review = Some(self.review_view()),
            View::Settings => state.settings = Some(self.settings_view()),
        }
        state.palette = self.palette_view();
        state.pairing = self.pairing_view();
        state
    }

    /// Test hook: the session controller, mutably, so tests can stage state the
    /// command flows reach in other tasks.
    #[doc(hidden)]
    pub const fn controller_for_test(&mut self) -> &mut Controller {
        &mut self.controller
    }

    /// Test hook: the Settings screen's state, mutably.
    #[doc(hidden)]
    pub const fn settings_ui_for_test(&mut self) -> &mut SettingsUi {
        &mut self.settings_ui
    }

    /// Test hook: the Backup card's state, mutably.
    #[doc(hidden)]
    pub const fn backup_ui_for_test(&mut self) -> &mut crate::backup::BackupState {
        &mut self.backup_ui
    }

    /// Test hook: the pairing prompt's state, mutably.
    #[doc(hidden)]
    pub const fn pairing_ui_for_test(&mut self) -> &mut crate::pairing_ui::PairingUi {
        &mut self.pairing_ui
    }
}
