//! The pairing approval prompt.

use serde::Serialize;
use time::OffsetDateTime;

use crate::app::AppState;

/// The modal asking whether to let a browser extension connect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingView {
    /// `"An extension calling itself “Chrome” wants to connect to Lestuds."`.
    pub client_line: String,
    /// `"Expires in 1:52"`, or `"This request expired"` once the window has passed.
    pub expires_line: String,
    /// Whether the request has expired, so Allow is withheld.
    pub expired: bool,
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

/// Whole seconds left, rounded up and never negative.
#[must_use]
pub fn seconds_left(expires_at: OffsetDateTime, now: OffsetDateTime) -> u64 {
    let millis = (expires_at - now).whole_milliseconds().max(0);
    u64::try_from((millis + 999) / 1000).unwrap_or(0)
}

/// `Expires in m:ss`, or the expired line at zero.
#[must_use]
pub fn expires_line(seconds: u64) -> String {
    if seconds == 0 {
        "This request expired".to_owned()
    } else {
        format!("Expires in {}:{:02}", seconds / 60, seconds % 60)
    }
}

impl AppState {
    /// Whole seconds left on the visible pairing prompt, if one is showing.
    pub(in crate::app) fn pairing_seconds_left(&self) -> Option<u64> {
        let prompt = self.pairing_ui.visible()?;
        Some(seconds_left(prompt.expires_at, self.pairing_now))
    }

    pub(super) fn pairing_view(&self) -> Option<PairingView> {
        let prompt = self.pairing_ui.visible()?;
        let seconds = seconds_left(prompt.expires_at, self.pairing_now);
        // The name is the requester's own claim, so it is quoted; drop quote marks it
        // could use to fake the end of the quotation.
        let name = quoted_name(&prompt.client_name);
        Some(PairingView {
            client_line: format!(
                "An extension calling itself \u{201C}{name}\u{201D} wants to connect to Lestuds."
            ),
            expires_line: expires_line(seconds),
            expired: seconds == 0,
            origin: prompt.origin.clone(),
            busy: self.pairing_ui.is_busy(),
            notice: self.pairing_ui.notice().map(str::to_owned),
            title: "Connect browser extension".to_owned(),
            caution: "Only allow this if you just started pairing from that extension, and the ID below matches it.".to_owned(),
            waiting_label: "Waiting for Lestuds…".to_owned(),
            deny_label: "Deny".to_owned(),
            allow_label: "Allow".to_owned(),
        })
    }
}

/// The requester's self-reported name, safe to put inside quotation marks: no quote
/// look-alikes that could fake the end of the quotation, no line or paragraph
/// separators that could fake a new sentence, trimmed, with the API's own fallback.
fn quoted_name(raw: &str) -> String {
    let name: String = raw
        .chars()
        .filter(|character| {
            !matches!(
                character,
                '"' | '\u{201C}'..='\u{201F}'
                    | '\u{2033}'
                    | '\u{2036}'
                    | '\u{FF02}'
                    | '\u{301D}'..='\u{301F}'
                    | '\u{00AB}'
                    | '\u{00BB}'
                    | '\u{2039}'
                    | '\u{203A}'
                    | '\u{2028}'
                    | '\u{2029}'
            )
        })
        .collect();
    let trimmed = name.trim();
    if trimmed.is_empty() {
        "Chrome extension".to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::{expires_line, seconds_left};
    use time::{Duration, OffsetDateTime};

    fn at(millis: i64) -> OffsetDateTime {
        OffsetDateTime::UNIX_EPOCH + Duration::milliseconds(millis)
    }

    #[test]
    fn formats_minutes_and_zero_padded_seconds() {
        assert_eq!(expires_line(120), "Expires in 2:00");
        assert_eq!(expires_line(112), "Expires in 1:52");
        assert_eq!(expires_line(61), "Expires in 1:01");
        assert_eq!(expires_line(9), "Expires in 0:09");
        assert_eq!(expires_line(1), "Expires in 0:01");
    }

    #[test]
    fn zero_reads_as_expired() {
        assert_eq!(expires_line(0), "This request expired");
    }

    #[test]
    fn partial_seconds_round_up() {
        assert_eq!(seconds_left(at(120_000), at(0)), 120);
        assert_eq!(seconds_left(at(120_000), at(1)), 120);
        assert_eq!(seconds_left(at(120_000), at(119_001)), 1);
        assert_eq!(seconds_left(at(120_000), at(119_999)), 1);
        assert_eq!(seconds_left(at(120_000), at(120_000)), 0);
    }

    #[test]
    fn never_negative_past_expiry() {
        assert_eq!(seconds_left(at(120_000), at(500_000)), 0);
    }
}
