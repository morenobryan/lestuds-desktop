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
    /// The card title.
    pub title: String,
    /// The muted caution line.
    pub caution: String,
    /// Shown instead of the buttons while busy.
    pub waiting_label: String,
    /// The deny button.
    pub deny_label: String,
    /// The allow button.
    pub allow_label: String,
}

impl AppState {
    pub(super) fn pairing_view(&self) -> Option<PairingView> {
        let prompt = self.pairing_ui.visible()?;
        Some(PairingView {
            client_line: format!("{} wants to connect to Lestuds.", prompt.client_name),
            origin: prompt.origin.clone(),
            busy: self.pairing_ui.is_busy(),
            notice: self.pairing_ui.notice().map(str::to_owned),
            title: "Connect browser extension".to_owned(),
            caution: "Only allow this if you started the pairing from that extension.".to_owned(),
            waiting_label: "Waiting for Lestuds…".to_owned(),
            deny_label: "Deny".to_owned(),
            allow_label: "Allow".to_owned(),
        })
    }
}
