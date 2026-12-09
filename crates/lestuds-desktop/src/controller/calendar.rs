//! The calendar-awareness bridge.

use super::Controller;
use crate::calendar::{
    CalendarAccess, CalendarApplied, CalendarOutcome, CalendarSave, CalendarTicket, CalendarToggle,
    CalendarTrigger, MomentSource, Verdict,
};
use time::OffsetDateTime;

impl Controller {
    /// Whether calendar awareness is on for this session.
    #[must_use]
    pub const fn calendar_enabled(&self) -> bool {
        self.calendar.enabled()
    }

    /// The last access state the calendar helper reported, if any.
    #[must_use]
    pub const fn calendar_access(&self) -> Option<CalendarAccess> {
        self.calendar.access()
    }

    /// Where the moment's minutes came from.
    #[must_use]
    pub const fn moment_source(&self) -> MomentSource {
        self.calendar.source()
    }

    /// Whether the user has set the moment by hand this session.
    #[must_use]
    pub const fn moment_overridden(&self) -> bool {
        self.calendar.overridden()
    }

    /// The Settings status line for the Calendar card.
    #[must_use]
    pub fn calendar_status(&self) -> String {
        self.calendar.status_line()
    }

    /// The moment's time label, with a suffix when the calendar chose it.
    #[must_use]
    pub fn moment_label(&self) -> String {
        crate::calendar::moment_label(self.moment.minutes, self.calendar.source())
    }

    /// Turn calendar awareness on or off for this session.
    ///
    /// Turning it on returns the ticket for the access request the shell must
    /// run off-thread; turning it off (or on again while on) returns `None`.
    /// Either direction clears the manual override and retires work in flight.
    pub const fn set_calendar_awareness(
        &mut self,
        enabled: bool,
        now: OffsetDateTime,
    ) -> Option<CalendarTicket> {
        self.calendar.set_enabled(enabled, now)
    }

    /// Start a toggle from Settings, keeping what a failed save must restore.
    pub const fn toggle_calendar(&mut self, enabled: bool, now: OffsetDateTime) -> CalendarToggle {
        let snapshot = self.calendar.snapshot();
        let ticket = self.calendar.set_enabled(enabled, now);
        CalendarToggle::new(ticket, snapshot)
    }

    /// Whether `ticket` still belongs to the current opt-in.
    #[must_use]
    pub const fn calendar_ticket_is_current(&self, ticket: CalendarTicket) -> bool {
        self.calendar.ticket_is_current(ticket)
    }

    /// Finish a toggle after its save, deciding what the shell runs next.
    pub const fn finish_calendar_save(
        &mut self,
        toggle: &CalendarToggle,
        saved: bool,
        _now: OffsetDateTime,
    ) -> CalendarSave {
        if saved {
            return match toggle.ticket() {
                Some(ticket) if self.calendar.ticket_is_current(ticket) => {
                    CalendarSave::Request(ticket)
                }
                _ => CalendarSave::Nothing,
            };
        }
        self.calendar.restore(toggle.snapshot());
        let recheck = self.calendar.enabled()
            && matches!(self.calendar.access(), None | Some(CalendarAccess::Granted));
        if recheck {
            CalendarSave::Recheck(self.calendar.recheck())
        } else {
            CalendarSave::Nothing
        }
    }

    /// Begin a calendar prefill, or `None` when it must not run.
    pub fn begin_calendar_prefill(
        &mut self,
        trigger: CalendarTrigger,
        now: OffsetDateTime,
    ) -> Option<CalendarTicket> {
        self.calendar.begin(trigger, now)
    }

    /// Apply a finished calendar check if it is still current.
    ///
    /// Only a prefill that survives the generation and override checks may move
    /// the moment; the bench refresh it needs is the caller's to schedule.
    pub fn apply_calendar_outcome(
        &mut self,
        ticket: CalendarTicket,
        outcome: &CalendarOutcome,
    ) -> CalendarApplied {
        match self.calendar.accept(ticket, outcome) {
            Verdict::Dropped => CalendarApplied::Dropped,
            Verdict::Recorded => CalendarApplied::Recorded,
            Verdict::Prefill(minutes) => {
                let changed = self.apply_minutes(minutes);
                if changed {
                    CalendarApplied::MomentChanged
                } else {
                    CalendarApplied::Recorded
                }
            }
        }
    }
}
