//! The Bench list, reordering and the explainer.

use super::{ActionTicket, Controller, Refresh};
use crate::background;
use crate::service::{DesktopError, DesktopService};
use lestuds_core::{ItemId, ItemState};
use lestuds_store::{MoveDirection, MoveOutcome, StoreError};
use time::OffsetDateTime;

impl Controller {
    /// The selected item on the bench, if any.
    #[must_use]
    pub const fn selected_bench_id(&self) -> Option<ItemId> {
        self.bench_selection
    }

    /// Whether a bench row can be reordered: it is queued, ranked, and has another
    /// queued ranked row in the same lane to swap with (moves stay within a lane).
    #[must_use]
    pub fn can_reorder(&self, id: ItemId) -> bool {
        let queued_lane = |entry_id: ItemId| {
            self.bench
                .row(entry_id)
                .filter(|row| row.state == ItemState::Queued)
                .map(|row| row.section_id)
        };
        let entries = &self.bench.bench.entries;
        // A later item is not in the ranked run, so it has nowhere to move within.
        entries.iter().any(|entry| entry.item_id == id)
            && queued_lane(id).is_some_and(|lane| {
                entries
                    .iter()
                    .any(|entry| entry.item_id != id && queued_lane(entry.item_id) == Some(lane))
            })
    }

    /// Whether `id` is on the bench only as a "later" item: over-long for the moment.
    #[must_use]
    pub fn is_later(&self, id: ItemId) -> bool {
        self.bench
            .bench
            .later
            .iter()
            .any(|entry| entry.item_id == id)
    }

    /// The notice for a reorder refused on a later row.
    pub const LATER_MOVE_NOTICE: &'static str =
        "Items that don't fit this moment can't be reordered.";

    /// Whether the selected bench row can be reordered.
    #[must_use]
    pub fn can_reorder_selected(&self) -> bool {
        self.bench_selection.is_some_and(|id| self.can_reorder(id))
    }

    /// Move the selected queued item one row within its estimate group.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::NoSelection`] without a bench row, or a reorder
    /// or refresh error. A reading row is gated before the write; a store
    /// rejection is a notice, not an error banner.
    pub fn move_selected(
        &mut self,
        service: &DesktopService,
        direction: MoveDirection,
        now: OffsetDateTime,
    ) -> Result<MoveOutcome, DesktopError> {
        let Some(id) = self.bench_selection else {
            return Err(DesktopError::NoSelection);
        };
        if self.is_later(id) {
            self.set_transient_notice(Self::LATER_MOVE_NOTICE);
            return Err(DesktopError::Store(StoreError::ReorderNotAllowed(
                ItemState::Queued,
            )));
        }
        let ticket = self.begin_action();
        match background::move_item(service, id, direction, &self.moment, now) {
            Ok((outcome, refresh)) => {
                self.apply_move_commit(ticket, refresh, id, outcome, Some(id));
                Ok(outcome)
            }
            Err(error) => {
                self.report_move_error(ticket, &error);
                Err(error)
            }
        }
    }

    /// Record a reorder failure, turning a pinned reading row into a notice.
    pub fn report_move_error(&mut self, ticket: ActionTicket, error: &DesktopError) -> bool {
        if !self.action_is_current(ticket) {
            return false;
        }
        if let DesktopError::Store(StoreError::ReorderNotAllowed(state)) = error {
            let text = if *state == ItemState::Reading {
                "Reading items are pinned."
            } else {
                "Only queued items can be reordered."
            };
            self.notice = Some(text.to_owned());
            self.error = None;
        } else {
            self.report_error(error);
        }
        true
    }

    /// Apply a reorder performed by a background task.
    pub fn apply_move(
        &mut self,
        id: ItemId,
        outcome: MoveOutcome,
        requested: Option<ItemId>,
        refresh: Refresh,
    ) -> bool {
        let ticket = self.begin_action();
        self.apply_move_commit(ticket, refresh, id, outcome, requested)
    }

    /// Apply a reorder only if its ticket and moment/filter are current.
    ///
    /// The selection captured at request time is restored only if it is still
    /// the current selection, so a newer user choice always wins. A lane edge
    /// or estimate-group boundary is a notice, never an error banner.
    pub fn apply_move_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        id: ItemId,
        outcome: MoveOutcome,
        requested: Option<ItemId>,
    ) -> bool {
        let selection_at_commit = self.bench_selection;
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        if selection_at_commit == requested && self.bench_index(id).is_some() {
            self.bench_selection = Some(id);
        }
        self.notice = match outcome {
            MoveOutcome::Moved => None,
            MoveOutcome::AtLaneEdge => Some("Already at the lane edge.".to_owned()),
            MoveOutcome::EstimateGroupBoundary => Some(
                "Cannot reorder across the estimate-group boundary; move within this group."
                    .to_owned(),
            ),
        };
        self.error = None;
        true
    }

    /// Whether the Bench explainer shows: the first time there is anything on the
    /// Bench, or whenever the Help menu asked for it.
    #[must_use]
    pub const fn bench_guide_visible(&self, bench_has_items: bool) -> bool {
        self.bench_guide_pinned || (!self.bench_guide_seen && bench_has_items)
    }

    /// Hide the explainer for good.
    pub const fn dismiss_bench_guide(&mut self) {
        self.bench_guide_seen = true;
        self.bench_guide_pinned = false;
    }

    /// Show the explainer again until it is dismissed.
    pub const fn pin_bench_guide(&mut self) {
        self.bench_guide_pinned = true;
    }
}
