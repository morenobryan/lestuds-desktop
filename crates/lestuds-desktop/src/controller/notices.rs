//! Errors and notices.

use super::{Controller, EXTRACTION_FAILED, EXTRACTION_RETRYING};
use crate::service::DesktopError;

impl Controller {
    /// The most recent actionable error, if any.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The current non-error hint, such as a capture already in progress.
    #[must_use]
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Clear the error banner.
    pub fn clear_error(&mut self) {
        self.error = None;
    }

    /// Clear the hint banner.
    pub fn clear_notice(&mut self) {
        self.notice = None;
        self.confirmed_notice = None;
    }

    /// Show a confirmation that stays visible across the next navigation.
    ///
    /// Undo confirmations use this: the action may itself move the user to another
    /// screen, and the offer to undo has to follow them.
    pub fn set_sticky_notice(&mut self, text: &str) {
        self.notice = Some(text.to_owned());
        self.confirmed_notice = Some(text.to_owned());
        self.sticky_notice = Some(text.to_owned());
        self.transient_notice = Some(text.to_owned());
    }

    /// Replace the notice with a confirmation that clears on navigation and
    /// always expires, even when a lane name in it reads like a failure.
    pub fn set_transient_notice(&mut self, text: &str) {
        self.notice = Some(text.to_owned());
        self.transient_notice = Some(text.to_owned());
        self.confirmed_notice = None;
    }

    /// Like [`Self::set_transient_notice`], for a success such as an undo result.
    pub fn set_transient_confirmation(&mut self, text: &str) {
        self.set_transient_notice(text);
        self.confirmed_notice = Some(text.to_owned());
    }

    /// Whether the current notice confirms something that worked.
    ///
    /// Capture confirmations, undo offers and undo results are confirmations;
    /// every other notice is a warning and keeps the amber style.
    #[must_use]
    pub fn notice_is_confirmation(&self) -> bool {
        let Some(text) = self.notice.as_deref() else {
            return false;
        };
        // A capture whose extraction failed or is retrying is not plain success.
        let capture_ok = self.capture_confirmation().is_some()
            && text.split_once(" · ").is_none_or(|(_, extraction)| {
                !extraction.starts_with(EXTRACTION_FAILED) && extraction != EXTRACTION_RETRYING
            });
        capture_ok || text == "capturing…" || self.confirmed_notice.as_deref() == Some(text)
    }

    /// Whether the current notice is a hint the screen's own timer may clear.
    ///
    /// Progress lines (`capturing…`) are replaced by their result, and anything that
    /// reports a failure stays until the user dismisses it.
    #[must_use]
    pub fn notice_is_transient(&self) -> bool {
        self.notice.as_deref().is_some_and(|text| {
            self.transient_notice.as_deref() == Some(text)
                || (!text.ends_with('…')
                    && !text.contains("failed")
                    && !text.contains(EXTRACTION_FAILED))
        })
    }

    /// Whether the current notice should outlive a change of screen.
    pub(super) fn notice_survives_navigation(&self) -> bool {
        let Some(text) = self.notice.as_deref() else {
            return false;
        };
        self.capture_confirmation().is_some() || self.sticky_notice.as_deref() == Some(text)
    }

    /// Record an error for display.
    pub fn report_error(&mut self, error: &DesktopError) {
        self.error = Some(error.to_string());
    }

    /// Record a shell-level error, such as a failed external open.
    pub fn report_message_error(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
    }

    /// Record a background (non-extraction) failure without touching extraction state.
    ///
    /// A failed refresh or read must not clear a concurrently running extraction
    /// indicator; only the extraction ticket owner may do that.
    pub fn report_background_error(&mut self, error: &DesktopError) {
        self.report_error(error);
    }
}
