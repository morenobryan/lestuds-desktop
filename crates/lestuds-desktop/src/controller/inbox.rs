//! The Inbox list, triage and batch selection.

use super::{ActionTicket, Controller, Refresh, FILED_REFRESHING};
use crate::background;
use crate::service::{DesktopError, DesktopService, ExtractionView};
use lestuds_core::{ItemId, SectionId};
use time::OffsetDateTime;

impl Controller {
    /// Extraction state for an inbox row.
    #[must_use]
    pub fn inbox_extraction(&self, id: ItemId) -> Option<ExtractionView> {
        self.inbox_extraction.get(&id).copied()
    }

    /// The selected inbox item, if any.
    #[must_use]
    pub const fn selected_inbox_id(&self) -> Option<ItemId> {
        self.inbox_selection
    }

    /// Whether an inbox row's extraction failed or is retrying, so it can be retried.
    #[must_use]
    pub fn inbox_row_needs_recovery(&self, id: ItemId) -> bool {
        self.inbox.iter().any(|item| item.id == id)
            && self.inbox_extraction(id).is_some_and(|view| {
                view.status == lestuds_core::ExtractionStatus::Failed
                    || (view.status == lestuds_core::ExtractionStatus::Pending && view.retrying)
            })
    }

    /// The validated URL for an inbox row's "Open link", or `None` (with a notice
    /// when the link is not `http` or `https`).
    pub fn inbox_link_target(&mut self, id: ItemId) -> Option<String> {
        let url = self.inbox.iter().find(|item| item.id == id)?.url.clone()?;
        self.open_link_target(&url)
    }

    /// Move an inbox item into a section lane and refresh.
    ///
    /// # Errors
    ///
    /// Returns a triage or refresh error.
    pub fn triage(
        &mut self,
        service: &DesktopService,
        id: ItemId,
        section: &str,
        estimate: Option<u32>,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        if !self.begin_item_action(id) {
            return Ok(());
        }
        let result = background::triage(service, id, section, estimate, &self.moment, now);
        self.finish_item_action(id);
        match result {
            Ok((section, refresh)) => {
                self.apply_triage(refresh, id);
                if let Some(settings) = &self.settings {
                    // Synchronous controller path only; the native shell uses the
                    // async helper on its background executor instead.
                    let _ = settings.remember_default_section_blocking(section.id);
                }
                Ok(())
            }
            Err(error) => {
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Apply a triage performed by a background task.
    pub fn apply_triage(&mut self, refresh: Refresh, removed: ItemId) {
        let generation = self.begin_action();
        self.apply_triage_commit(generation, refresh, removed);
    }

    /// Apply a triage only if its ticket and moment/filter are still current.
    pub fn apply_triage_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        removed: ItemId,
    ) -> bool {
        let old_index = self.inbox_index(removed);
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        self.select_inbox_successor(old_index);
        self.error = None;
        true
    }

    /// Change the available-minutes filter on the user's behalf.
    ///
    /// A manual choice wins for the rest of the session: the calendar will not
    /// prefill over it, and a prefill already in flight is dropped.
    pub fn set_minutes_manual(&mut self, minutes: Option<u32>) {
        self.calendar.note_manual_choice();
        self.apply_minutes(minutes);
    }

    pub(super) fn apply_minutes(&mut self, minutes: Option<u32>) -> bool {
        if self.moment.minutes == minutes {
            return false;
        }
        self.moment.minutes = minutes;
        self.filter_generation = self.filter_generation.wrapping_add(1);
        true
    }

    /// Whether an inbox row is in the current batch selection.
    #[must_use]
    pub fn inbox_batch_contains(&self, id: ItemId) -> bool {
        self.inbox_batch.contains(&id)
    }

    /// The number of inbox rows selected for batch triage.
    #[must_use]
    pub fn inbox_batch_count(&self) -> usize {
        self.inbox_batch.len()
    }

    /// The batch ids in inbox display order, which is the store's input order.
    #[must_use]
    pub fn inbox_batch_ids(&self) -> Vec<ItemId> {
        self.inbox
            .iter()
            .filter(|item| self.inbox_batch.contains(&item.id))
            .map(|item| item.id)
            .collect()
    }

    /// Require at least one batch row, or record the shared hint.
    pub fn require_inbox_batch(&mut self) -> bool {
        if self.inbox_batch_count() > 0 {
            return true;
        }
        self.notice = Some("Select inbox items with Space first.".to_owned());
        false
    }

    /// Toggle one inbox row's batch membership.
    pub fn toggle_batch(&mut self, id: ItemId) {
        if !self.inbox.iter().any(|item| item.id == id) {
            return;
        }
        if !self.inbox_batch.remove(&id) {
            self.inbox_batch.insert(id);
        }
        // A checkbox click while the one-row picker is open turns it into an ordinary
        // batch picker; the row it was filing is then a plain member, so closing the
        // picker no longer drops it. An emptied batch has nothing left to file.
        if self.lane_picker_open()
            && self.lane_picker_single.take().is_some()
            && self.inbox_batch.is_empty()
        {
            self.close_lane_picker();
        }
    }

    /// Empty the triage batch, closing any open picker that was filing it.
    pub fn clear_inbox_batch(&mut self) {
        // Close first: closing restores a palette-triage batch, which must not
        // outlive an explicit clear.
        if self.lane_picker_open() {
            self.close_lane_picker();
        }
        self.inbox_batch.clear();
        self.lane_picker_single = None;
    }

    /// Test hook: add a batch member without the picker bookkeeping.
    #[cfg(test)]
    pub(crate) fn force_batch_member_for_test(&mut self, id: ItemId) {
        self.inbox_batch.insert(id);
    }

    /// Toggle the selected inbox row's batch membership.
    pub fn toggle_inbox_batch(&mut self) {
        if let Some(id) = self.inbox_selection {
            self.toggle_batch(id);
        }
    }

    /// Triage the selected inbox batch into `section`.
    ///
    /// The synchronous test path awaits nothing: it records the returned lane
    /// with the blocking helper. The native shell uses the async
    /// [`crate::background::triage_many`] instead.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::NoSection`] for an unknown lane, a triage error
    /// when any item is no longer in the inbox, or a refresh error.
    pub fn triage_batch(
        &mut self,
        service: &DesktopService,
        section: SectionId,
        now: OffsetDateTime,
    ) -> Result<usize, DesktopError> {
        if !self.require_inbox_batch() {
            self.fail_palette_triage(None, &[]);
            return Ok(0);
        }
        let ids = self.inbox_batch_ids();
        let Some(name) = self
            .sections
            .iter()
            .find(|candidate| candidate.id == section)
            .map(|candidate| candidate.name.clone())
        else {
            self.fail_palette_triage(None, &ids);
            let error = DesktopError::NoSection;
            self.report_error(&error);
            return Err(error);
        };
        let ticket = self.begin_action();
        self.note_palette_triage_ticket(ticket);
        let requested_selection = self.inbox_selection;
        let request_picker_generation = self.lane_picker_generation;
        let old_index = requested_selection.and_then(|id| self.inbox_index(id));
        match background::triage_many_blocking(
            service,
            &ids,
            &name,
            None,
            self.settings.as_ref(),
            &self.moment,
            now,
        ) {
            Ok((count, _, refresh)) => {
                self.apply_triage_many_commit(
                    ticket,
                    refresh,
                    &ids,
                    requested_selection,
                    old_index,
                    request_picker_generation,
                );
                Ok(count)
            }
            Err(error) => {
                self.fail_palette_triage(Some(ticket), &ids);
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Apply a batch triage only if its ticket and moment/filter are current.
    ///
    /// Only the committed ids leave the batch, so rows selected after the
    /// request survive. The row selection is restored as a successor only when
    /// it is still the selection captured at request time. The picker is closed
    /// only when its generation still matches the request, so a picker reopened
    /// while the write was in flight survives.
    pub fn apply_triage_many_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        committed: &[ItemId],
        requested_selection: Option<ItemId>,
        old_index: Option<usize>,
        request_picker_generation: u64,
    ) -> bool {
        let selection_at_commit = self.inbox_selection;
        if !self.apply_action_refresh(ticket, refresh) {
            if let Some(id) = self.owns_palette_triage(Some(ticket), committed) {
                // The store write succeeded; only the snapshot is stale. Drop
                // the filed rows from everything the restore would bring back
                // and let the shell request a normal refresh.
                self.prune_committed_from_palette_triage(committed);
                self.abort_palette_triage(Some(FILED_REFRESHING.to_owned()));
                self.release_palette_triage_guard_for(id);
            }
            return false;
        }
        let owned = self.owns_palette_triage(Some(ticket), committed);
        self.inbox_batch.retain(|id| !committed.contains(id));
        if let Some(id) = owned {
            if self.lane_picker_generation == request_picker_generation {
                self.close_lane_picker();
            } else {
                self.abort_palette_triage(None);
            }
            self.release_palette_triage_guard_for(id);
        } else if self.palette_triage.is_none()
            && self.lane_picker_generation == request_picker_generation
        {
            self.close_lane_picker();
        }
        if owned.is_none()
            && selection_at_commit == requested_selection
            && requested_selection.is_some_and(|id| self.inbox_index(id).is_none())
        {
            self.select_inbox_successor(old_index);
        }
        if owned.is_some() && self.inbox_selection.is_none() && !self.inbox.is_empty() {
            self.select_inbox_successor(old_index);
        }
        self.error = None;
        true
    }
}
