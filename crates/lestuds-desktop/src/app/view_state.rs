//! The render-ready snapshot pushed to the front end, and the push envelope.

use serde::Serialize;

use super::command::FieldId;
use super::text::TextValue;
use crate::controller::View;

/// Banner colouring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    /// Informational.
    Info,
    /// Something failed.
    Error,
}

/// One line under the title bar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Banner {
    /// Colouring.
    pub tone: Tone,
    /// The message.
    pub text: String,
}

/// Counts shown on the nav tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Nav {
    /// Inbox rows.
    pub inbox_count: usize,
    /// Pending review rows.
    pub review_count: usize,
}

/// The capture strip under the title bar on Bench and Inbox.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CaptureStrip {
    /// The URL field.
    pub url: TextValue,
    /// Whether the field has an editing session.
    pub editing: bool,
    /// Whether an extraction pass is running.
    pub extracting: bool,
}

/// Placeholder for a screen's data until its view builder lands (Task 5).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Pending {}

/// Everything the front end needs to draw one frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
    pub bench: Option<Pending>,
    /// Inbox data.
    pub inbox: Option<Pending>,
    /// Reader data.
    pub reader: Option<Pending>,
    /// Detail data.
    pub detail: Option<Pending>,
    /// Review data.
    pub review: Option<Pending>,
    /// Settings data.
    pub settings: Option<Pending>,
    /// Palette data.
    pub palette: Option<Pending>,
    /// Pairing prompt data.
    pub pairing: Option<Pending>,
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
