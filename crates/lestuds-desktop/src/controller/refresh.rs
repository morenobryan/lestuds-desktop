//! Refresh application, action tickets and the generation counters that order results.

use super::Controller;
use crate::review::ReviewSnapshot;
use crate::server::ChangeInbox;
use crate::service::{BenchSnapshot, DesktopError, DesktopService, ExtractionView};
use lestuds_core::{Item, ItemId, Section, SectionId};
use time::OffsetDateTime;

/// A ticket identifying one action attempt.
///
/// An action snapshot is accepted only while both its monotonic action ticket
/// and the moment/filter generation it started under are current. Starting a
/// newer action retires an older one even when the filters did not change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionTicket {
    pub(super) action: u64,
    pub(super) filter: u64,
}

/// A ticket capturing the state at the start of an extraction pass.
///
/// Extraction is background work: it must not retire user actions, but a snapshot
/// from before a filter change or an action commit must not be applied later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtractionTicket {
    pub(super) pass: u64,
    pub(super) filter: u64,
    pub(super) actions_committed: u64,
}

/// A consistent read of every collection the session displays.
#[derive(Debug, Clone, PartialEq)]
pub struct Refresh {
    /// The ranked bench for the session's moment.
    pub bench: BenchSnapshot,
    /// Inbox items, newest update first.
    pub inbox: Vec<Item>,
    /// Every queued, reading or done item, unordered; the Library filters and orders them.
    pub library: Vec<Item>,
    /// Every section, in display order.
    pub sections: Vec<Section>,
    /// Extraction status for each inbox row.
    pub inbox_extraction: std::collections::HashMap<ItemId, ExtractionView>,
    /// Live (queued or reading) item counts per lane; a lane with none is absent.
    pub lane_counts: std::collections::HashMap<SectionId, usize>,
    /// Pending freshness rows with display names.
    pub reviews: ReviewSnapshot,
}

pub(super) fn refresh_has_lane(sections: &[Section], lane: SectionId) -> bool {
    sections.iter().any(|section| section.id == lane)
}

impl Controller {
    /// Apply a reverted action's snapshot only if its ticket is still current.
    pub fn apply_undo_commit(&mut self, ticket: ActionTicket, refresh: Refresh) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        self.ensure_selections();
        self.error = None;
        true
    }

    /// Report an action error only if its action ticket and filter are current.
    pub fn report_error_generation(&mut self, ticket: ActionTicket, error: &DesktopError) -> bool {
        if !self.action_is_current(ticket) {
            return false;
        }
        self.report_error(error);
        true
    }

    /// The newest background-refresh generation.
    #[must_use]
    pub const fn refresh_generation(&self) -> u64 {
        self.refresh_generation
    }

    /// Begin a background refresh and return its generation.
    ///
    /// Only the newest background refresh may replace the displayed snapshot.
    /// Actions deliberately do not use this counter, so an event-driven refresh
    /// cannot invalidate an action that started before it.
    pub const fn begin_refresh(&mut self) -> u64 {
        self.refresh_generation = self.refresh_generation.wrapping_add(1);
        self.refresh_generation
    }

    /// Apply a background refresh only if no newer refresh has started.
    pub fn apply_refresh_generation(&mut self, generation: u64, refresh: Refresh) -> bool {
        if generation != self.refresh_generation {
            return false;
        }
        self.apply_refresh(refresh);
        true
    }

    /// Start an action and return its ticket.
    ///
    /// A newer action retires every older one even when the filters did not
    /// change. Event-driven refreshes never invalidate an action.
    #[must_use]
    pub const fn begin_action(&mut self) -> ActionTicket {
        self.action_generation = self.action_generation.wrapping_add(1);
        ActionTicket {
            action: self.action_generation,
            filter: self.filter_generation,
        }
    }

    /// Drain forwarded change events and begin a refresh when one is due.
    pub fn consume_change_refresh(&mut self, inbox: &ChangeInbox) -> bool {
        if !inbox.take_pending() {
            return false;
        }
        self.begin_refresh();
        true
    }

    /// Whether `ticket` is the newest action under the current filters.
    pub(super) const fn action_is_current(&self, ticket: ActionTicket) -> bool {
        ticket.action == self.action_generation && ticket.filter == self.filter_generation
    }

    /// Apply an action snapshot if its ticket and moment/filter are current.
    ///
    /// An accepted action always wins over background refreshes that started
    /// before it commits: raising `refresh_generation` makes their late snapshots
    /// stale. Refreshes that begin after the action commits are unaffected and
    /// read the post-action database, so they may apply normally.
    pub(super) fn apply_action_refresh(&mut self, ticket: ActionTicket, refresh: Refresh) -> bool {
        if !self.action_is_current(ticket) {
            return false;
        }
        self.action_commit_generation = self.action_commit_generation.wrapping_add(1);
        self.refresh_generation = self.refresh_generation.wrapping_add(1);
        self.apply_refresh(refresh);
        true
    }

    /// Replace session state from a collected snapshot.
    pub fn apply_refresh(&mut self, refresh: Refresh) {
        self.bench = refresh.bench;
        self.inbox = refresh.inbox;
        self.library = refresh.library;
        self.sections = refresh.sections;
        self.inbox_extraction = refresh.inbox_extraction;
        self.lane_counts = refresh.lane_counts;
        self.review.queue = refresh.reviews;
        if self
            .library_lane
            .is_some_and(|lane| !refresh_has_lane(&self.sections, lane))
        {
            self.library_lane = None;
        }
        self.ensure_selections();
        self.prune_inbox_batch();
        self.clamp_lane_picker();
        self.sync_focus_committed();
        self.ensure_review_filter();
        self.ensure_review_selections();
        self.clear_stale_delete_confirmation();
        self.update_extraction_flags();
    }

    /// Reload bench, inbox and sections through the session's own service.
    ///
    /// # Errors
    ///
    /// Returns an error if a snapshot cannot be read.
    pub fn refresh(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let generation = self.begin_refresh();
        match Self::collect(service, &self.moment, now) {
            Ok(refresh) => {
                self.apply_refresh_generation(generation, refresh);
                Ok(())
            }
            Err(error) => {
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Reserve an item for one write action, rejecting an in-flight repeat.
    ///
    /// The native shell calls this before spawning open/complete/snooze/triage,
    /// and the synchronous action methods use it too, so a fast double key is a
    /// no-op rather than a second state transition.
    pub fn begin_item_action(&mut self, id: ItemId) -> bool {
        self.in_flight_items.insert(id)
    }

    /// Release an item after its write action finishes.
    pub fn finish_item_action(&mut self, id: ItemId) {
        self.in_flight_items.remove(&id);
    }

    /// Whether an item write action is currently in flight.
    #[must_use]
    pub fn item_action_in_flight(&self, id: ItemId) -> bool {
        self.in_flight_items.contains(&id)
    }
}
