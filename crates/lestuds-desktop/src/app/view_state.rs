//! The render-ready snapshot pushed to the front end, and the push envelope.

use lestuds_core::Medium;
use serde::Serialize;

use super::command::{BannerKind, FieldId};
use super::view::{
    AddSheetView, BenchView, DetailEmpty, DetailView, EstimateSheetView, InboxView, LibraryView,
    PairingView, PaletteView, ReaderView, ReviewView, SettingsView, ShortcutsView,
};
use crate::controller::View;

/// Banner colouring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    /// Informational, and worth a second look (amber).
    Info,
    /// A neutral confirmation such as "Marked done".
    Notice,
    /// Something failed.
    Error,
}

/// One line under the title bar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Banner {
    /// Which banner this is, for dismissing it.
    pub kind: BannerKind,
    /// Colouring.
    pub tone: Tone,
    /// The message.
    pub text: String,
    /// The close button's accessible name; `None` when the banner cannot be dismissed.
    pub dismiss_label: Option<String>,
    /// The banner's one action button, such as `"Undo ⌘Z"`.
    pub action_label: Option<String>,
}

/// Counts shown on the nav tabs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Nav {
    /// Inbox rows; absent at zero so no badge shows.
    pub inbox_count: Option<usize>,
    /// Pending review rows; absent at zero so no badge shows.
    pub review_count: Option<usize>,
    /// `"Bench"`.
    pub bench_label: String,
    /// `"Inbox"`.
    pub inbox_label: String,
    /// `"Library"`.
    pub library_label: String,
    /// `"Review"`.
    pub review_label: String,
    /// The search pill text, `"Search everything"`.
    pub search_label: String,
    /// The gear button's accessible name, `"Settings"`.
    pub settings_label: String,
    /// The footer link that opens the shortcut sheet, `"? All shortcuts"`.
    pub shortcuts_label: String,
}

/// The title bar's Add button and the Extract and Refresh buttons beside it, on Bench and Inbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureStrip {
    /// Whether an extraction pass is running.
    pub extracting: bool,
    /// The Add button.
    pub add_label: String,
    /// The Add button's tooltip.
    pub add_help: String,
    /// The extract button.
    pub extract_label: String,
    /// The refresh button.
    pub refresh_label: String,
    /// The extract button's tooltip.
    pub extract_help: String,
    /// The refresh button's tooltip.
    pub refresh_help: String,
    /// Shown while an extraction pass runs.
    pub extracting_label: String,
}

/// One entry in a kind menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureMediumOption {
    /// The medium a kind command sends.
    pub medium: Medium,
    /// The menu label.
    pub label: String,
}

/// The seven kinds, in menu order, for the Add sheet and the row context menus.
#[must_use]
pub fn kind_options() -> Vec<CaptureMediumOption> {
    [
        Medium::Article,
        Medium::Paper,
        Medium::Video,
        Medium::Book,
        Medium::Project,
        Medium::Course,
        Medium::Podcast,
    ]
    .into_iter()
    .map(|medium| CaptureMediumOption {
        medium,
        label: crate::controller::medium_label(medium).to_owned(),
    })
    .collect()
}

/// Everything the front end needs to draw one frame.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewState {
    /// The active screen.
    pub view: View,
    /// The window title.
    pub window_title: String,
    /// Nav tab counts.
    pub nav: Nav,
    /// Banners in header order.
    pub banners: Vec<Banner>,
    /// The Add, Extract and Refresh buttons, on Bench and Inbox only.
    pub capture: Option<CaptureStrip>,
    /// Bench data.
    pub bench: Option<BenchView>,
    /// Inbox data.
    pub inbox: Option<InboxView>,
    /// Library data.
    pub library: Option<LibraryView>,
    /// Reader data.
    pub reader: Option<ReaderView>,
    /// `"No article is open."`, when the Reader is active with no article.
    pub reader_empty: Option<String>,
    /// Detail data.
    pub detail: Option<DetailView>,
    /// The detail screen's empty state, when no item is open.
    pub detail_empty: Option<DetailEmpty>,
    /// Review data.
    pub review: Option<ReviewView>,
    /// Settings data.
    pub settings: Option<SettingsView>,
    /// Palette data.
    pub palette: Option<PaletteView>,
    /// Pairing prompt data.
    pub pairing: Option<PairingView>,
    /// The Add sheet, while open.
    pub add: Option<AddSheetView>,
    /// The estimate sheet, while open.
    pub estimate: Option<EstimateSheetView>,
    /// The keyboard shortcut sheet, while open.
    pub shortcuts: Option<ShortcutsView>,
    /// The native field that should hold focus.
    pub focus: Option<FieldId>,
}

/// A one-shot platform action, never part of retained state.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Effect {
    /// Put text on the clipboard.
    CopyText {
        /// What to copy.
        text: String,
    },
    /// Open a validated URL in the browser.
    OpenUrl {
        /// The URL.
        url: String,
    },
    /// The final flush finished.
    Closed,
}

/// `Debug` redacts the clipboard text, so printing an `Output` never leaks the token.
impl std::fmt::Debug for Effect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CopyText { .. } => f
                .debug_struct("CopyText")
                .field("text", &"<redacted>")
                .finish(),
            Self::OpenUrl { url } => f.debug_struct("OpenUrl").field("url", url).finish(),
            Self::Closed => f.write_str("Closed"),
        }
    }
}

/// What the callback receives.
// A frame is built once and moved to the callback; boxing it would only change
// the runtime's construction sites.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Push {
    /// A new frame, with the effects gathered while building it.
    State {
        /// True when a later frame may replace this one unseen: no effects, and no reader
        /// document that only this frame carries. Serialised first so a front end can read
        /// it from the envelope's prefix without decoding.
        coalesce: bool,
        /// The frame.
        state: ViewState,
        /// One-shot actions.
        effects: Vec<Effect>,
    },
    /// The core could not start.
    Fatal {
        /// Why.
        message: String,
    },
}
