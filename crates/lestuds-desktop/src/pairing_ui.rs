//! GPUI-free state for the native pairing approval prompt.
//!
//! The app's timer drains pending requests from the API's watch channel, feeds them
//! through [`PairingUi::sync`], and renders the one visible prompt. Approval and denial
//! are recorded here as an in-flight decision so a double click cannot decide twice and
//! a second request waits until the first is finished. The state carries no token.

use lestuds_api::PairPrompt;
use time::OffsetDateTime;

/// The approval modal's small state machine.
#[derive(Debug, Default)]
pub struct PairingUi {
    active: Option<PairPrompt>,
    busy: bool,
    notice: Option<String>,
    deciding: Option<String>,
    ignored: Option<String>,
}

impl PairingUi {
    /// The prompt currently shown, if any.
    #[must_use]
    pub const fn visible(&self) -> Option<&PairPrompt> {
        self.active.as_ref()
    }

    /// Whether an approval or denial is in flight.
    #[must_use]
    pub const fn is_busy(&self) -> bool {
        self.busy
    }

    /// A failure to show in the prompt, such as a failed configuration save.
    #[must_use]
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Feed the latest pending snapshot, returning whether the visible prompt changed.
    ///
    /// A prompt that disappears (expiry or another decision) is cleared. A new prompt
    /// only appears when nothing is being decided and the previous one is gone.
    ///
    /// An expired prompt is the exception: the API drops it the moment it expires, so
    /// clearing it would make the dialog vanish without a word. It stays, saying it
    /// expired, until the user closes it or a new request takes its place.
    pub fn sync(&mut self, pending: &[PairPrompt], now: OffsetDateTime) -> bool {
        if self.busy {
            return false;
        }
        if let Some(ignored) = &self.ignored {
            if !pending.iter().any(|prompt| &prompt.id == ignored) {
                self.ignored = None;
            }
        }
        if let Some(active) = &self.active {
            if pending.iter().any(|prompt| prompt.id == active.id) {
                return false;
            }
        }

        let next = pending
            .iter()
            .find(|prompt| Some(&prompt.id) != self.ignored.as_ref())
            .cloned();
        if next.is_none() && self.is_expired(now) {
            return false;
        }
        let changed =
            self.active.as_ref().map(|prompt| &prompt.id) != next.as_ref().map(|prompt| &prompt.id);
        self.active = next;
        if changed {
            self.notice = None;
        }
        changed
    }

    /// Whether the visible prompt has run out of time.
    #[must_use]
    pub fn is_expired(&self, now: OffsetDateTime) -> bool {
        self.active
            .as_ref()
            .is_some_and(|prompt| now >= prompt.expires_at)
    }

    /// Close an expired prompt locally: the API already dropped it, so there is nothing
    /// to approve or deny. Returns whether a prompt was closed.
    pub fn close_expired(&mut self, now: OffsetDateTime) -> bool {
        if self.busy || !self.is_expired(now) {
            return false;
        }
        self.active = None;
        self.notice = None;
        true
    }

    /// Mark the visible prompt as being approved and return it.
    #[must_use]
    pub fn approve(&mut self) -> Option<PairPrompt> {
        self.begin()
    }

    /// Mark the visible prompt as denied and return it.
    #[must_use]
    pub fn deny(&mut self) -> Option<PairPrompt> {
        self.begin()
    }

    /// Escape or the close button: the same path as an explicit denial.
    #[must_use]
    pub fn dismiss(&mut self) -> Option<PairPrompt> {
        self.begin()
    }

    fn begin(&mut self) -> Option<PairPrompt> {
        if self.busy {
            return None;
        }
        let prompt = self.active.clone()?;
        self.busy = true;
        self.notice = None;
        self.deciding = Some(prompt.id.clone());
        Some(prompt)
    }

    /// Finish a successful approval or denial and wait for the next snapshot.
    pub fn finish(&mut self) {
        self.busy = false;
        self.active = None;
        self.notice = None;
        self.ignored = self.deciding.take();
    }

    /// Clear the in-flight state after a failure while keeping the prompt visible.
    pub fn fail(&mut self, notice: impl Into<String>) {
        self.busy = false;
        self.notice = Some(notice.into());
        self.deciding = None;
    }
}
