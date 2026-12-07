//! The render-ready snapshot pushed to the front end, and the push envelope.

use lestuds_core::Medium;
use serde::Serialize;

use super::command::{BannerKind, FieldId};
use super::text::TextValue;
use super::view::{
    BenchView, DetailEmpty, DetailView, InboxView, PairingView, PaletteView, ReaderView,
    ReviewView, SettingsView, ShortcutsView,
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
    /// `"Review"`.
    pub review_label: String,
    /// The search pill text, `"Search everything"`.
    pub search_label: String,
    /// The gear button's accessible name, `"Settings"`.
    pub settings_label: String,
    /// The footer link that opens the shortcut sheet, `"? All shortcuts"`.
    pub shortcuts_label: String,
}

/// The capture strip under the title bar on Bench and Inbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureStrip {
    /// The URL field.
    pub url: TextValue,
    /// Whether the field has an editing session.
    pub editing: bool,
    /// Whether an extraction pass is running.
    pub extracting: bool,
    /// Shown while the field is empty and not being edited.
    pub placeholder: String,
    /// The capture button.
    pub add_label: String,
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
    /// What the next capture is saved as; `setCaptureMedium` changes it.
    pub medium: Medium,
    /// The kinds a capture can be saved as, in menu order.
    pub mediums: Vec<CaptureMediumOption>,
    /// The kind menu's tooltip and screen-reader name.
    pub medium_help: String,
}

/// One entry in the capture field's kind menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureMediumOption {
    /// The medium `setCaptureMedium` sends.
    pub medium: Medium,
    /// The menu label.
    pub label: String,
}

/// The five kinds, in menu order, for the capture field and the row context menus.
#[must_use]
pub fn kind_options() -> Vec<CaptureMediumOption> {
    [
        Medium::Article,
        Medium::Paper,
        Medium::Video,
        Medium::Book,
        Medium::Project,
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
    /// The capture strip, on Bench and Inbox only.
    pub capture: Option<CaptureStrip>,
    /// Bench data.
    pub bench: Option<BenchView>,
    /// Inbox data.
    pub inbox: Option<InboxView>,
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
