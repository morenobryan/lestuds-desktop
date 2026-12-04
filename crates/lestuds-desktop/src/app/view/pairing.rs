//! The pairing approval prompt.

use serde::Serialize;

use crate::app::AppState;

/// The modal asking whether to let a browser extension connect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingView {
    /// `"Chrome wants to connect to Lestuds."`.
    pub client_line: String,
    /// The extension's origin.
    pub origin: String,
    /// Whether a decision is in flight.
    pub busy: bool,
    /// A failure to show in the prompt.
    pub notice: Option<String>,
}

impl AppState {
    pub(super) fn pairing_view(&self) -> Option<PairingView> {
        let prompt = self.pairing_ui.visible()?;
        Some(PairingView {
            client_line: format!("{} wants to connect to Lestuds.", prompt.client_name),
            origin: prompt.origin.clone(),
            busy: self.pairing_ui.is_busy(),
            notice: self.pairing_ui.notice().map(str::to_owned),
        })
    }
}
