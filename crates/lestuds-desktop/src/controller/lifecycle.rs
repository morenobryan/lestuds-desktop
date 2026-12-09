//! Complete, snooze and delete actions on the selected item.

use super::{ActionTicket, Controller, Refresh, View};
use crate::background;
use crate::service::{DesktopError, DesktopService};
use lestuds_core::ItemId;
use time::{Duration, OffsetDateTime};

pub const SNOOZE_WINDOW: Duration = Duration::hours(24);

impl Controller {
    /// Mark the selected bench or reader item done.
    ///
    /// # Errors
    ///
    /// Returns a progress, completion or refresh error.
    pub fn complete_selected(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        match self.view {
            View::Reader => {
                let Some(id) = self.reader_id() else {
                    return Ok(());
                };
                if !self.begin_item_action(id) {
                    return Ok(());
                }
                let old_index = self.bench_index(id);
                let write = self.begin_close_reader(now);
                let result = background::complete(service, id, write, &self.moment, now);
                self.finish_item_action(id);
                match result {
                    Ok(refresh) => {
                        self.apply_complete(refresh, old_index);
                        Ok(())
                    }
                    Err(error) => {
                        self.report_error(&error);
                        Err(error)
                    }
                }
            }
            View::Bench => {
                let Some(id) = self.bench_selection else {
                    return Err(DesktopError::NoSelection);
                };
                if !self.begin_item_action(id) {
                    return Ok(());
                }
                let old_index = self.bench_index(id);
                let result = background::complete(service, id, None, &self.moment, now);
                self.finish_item_action(id);
                match result {
                    Ok(refresh) => {
                        self.apply_complete(refresh, old_index);
                        Ok(())
                    }
                    Err(error) => {
                        self.report_error(&error);
                        Err(error)
                    }
                }
            }
            View::Detail => {
                let Some(id) = self.detail_item() else {
                    return Ok(());
                };
                if !self.begin_item_action(id) {
                    return Ok(());
                }
                let old_index = self.bench_index(id);
                let result = background::complete(service, id, None, &self.moment, now);
                self.finish_item_action(id);
                match result {
                    Ok(refresh) => {
                        self.apply_detail_complete(refresh, old_index);
                        Ok(())
                    }
                    Err(error) => {
                        self.report_error(&error);
                        if let Some(detail) = self.detail.as_mut() {
                            detail.error = Some(error.to_string());
                        }
                        Err(error)
                    }
                }
            }
            View::Inbox | View::Library | View::Review | View::Settings => Ok(()),
        }
    }

    /// Apply a completion performed by a background task.
    pub fn apply_complete(&mut self, refresh: Refresh, old_index: Option<usize>) {
        let generation = self.begin_action();
        self.apply_complete_commit(generation, refresh, old_index);
    }

    /// Apply a completion only if its ticket and moment/filter are still current.
    pub fn apply_complete_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        old_index: Option<usize>,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        self.select_bench_successor(old_index);
        self.error = None;
        true
    }

    /// Apply a delete only if its ticket and moment/filter are still current.
    ///
    /// The selection moves to the row that took the deleted one's place, on the
    /// Bench and in the Inbox alike; pass an old index only when the deleted item
    /// was the selected row there. A reader or detail screen that shows the
    /// deleted item is closed to the Bench, the screen a reader or detail is
    /// opened from; a screen showing any other item is left as it is.
    pub fn apply_delete_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        deleted: ItemId,
        old_bench_index: Option<usize>,
        old_inbox_index: Option<usize>,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        if old_bench_index.is_some() {
            self.select_bench_successor(old_bench_index);
        }
        if let Some(index) = old_inbox_index {
            let inbox = &self.inbox;
            self.inbox_selection = inbox
                .get(index)
                .or_else(|| {
                    index
                        .checked_sub(1)
                        .and_then(|previous| inbox.get(previous))
                })
                .map(|item| item.id);
            self.ensure_selections();
        }
        // Leave a screen only if it shows the item that went. A reader or detail
        // for any other item (opened since, or underneath the palette that
        // deleted this one) keeps its view, its progress and its edits.
        let reader_shows = self.reader_id() == Some(deleted);
        let detail_shows = self.detail_item() == Some(deleted);
        if reader_shows {
            // Its progress is dropped on purpose: the row it belongs to is gone.
            self.reader = None;
        }
        if detail_shows {
            self.drop_detail();
        }
        if (reader_shows && self.view == View::Reader)
            || (detail_shows && self.view == View::Detail)
        {
            self.set_view(View::Bench);
        }
        // An open palette would return to a screen that no longer exists.
        if (reader_shows && self.palette.previous_view == Some(View::Reader))
            || (detail_shows && self.palette.previous_view == Some(View::Detail))
        {
            self.palette.previous_view = Some(View::Bench);
        }
        self.error = None;
        true
    }

    /// The position of an inbox row, for choosing its successor after a delete.
    #[must_use]
    pub fn inbox_position(&self, id: ItemId) -> Option<usize> {
        self.inbox.iter().position(|item| item.id == id)
    }

    /// Apply a detail completion performed by a background task.
    pub fn apply_detail_complete(&mut self, refresh: Refresh, old_index: Option<usize>) {
        let generation = self.begin_action();
        self.apply_detail_complete_commit(generation, refresh, old_index);
    }

    /// Apply a detail completion only if its ticket is still current.
    pub fn apply_detail_complete_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        old_index: Option<usize>,
    ) -> bool {
        if !self.apply_complete_commit(ticket, refresh, old_index) {
            return false;
        }
        self.set_view(View::Bench);
        true
    }

    /// Hide the selected bench or reader item for a day.
    ///
    /// # Errors
    ///
    /// Returns a progress, snooze or refresh error.
    pub fn snooze_selected(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let until = now + SNOOZE_WINDOW;
        match self.view {
            View::Reader => {
                let Some(id) = self.reader_id() else {
                    return Ok(());
                };
                if !self.begin_item_action(id) {
                    return Ok(());
                }
                let old_index = self.bench_index(id);
                let write = self.begin_close_reader(now);
                let result = background::snooze(service, id, until, write, &self.moment, now);
                self.finish_item_action(id);
                match result {
                    Ok(refresh) => {
                        self.apply_snooze(refresh, old_index);
                        Ok(())
                    }
                    Err(error) => {
                        self.report_error(&error);
                        Err(error)
                    }
                }
            }
            View::Bench => {
                let Some(id) = self.bench_selection else {
                    return Err(DesktopError::NoSelection);
                };
                if !self.begin_item_action(id) {
                    return Ok(());
                }
                let old_index = self.bench_index(id);
                let result = background::snooze(service, id, until, None, &self.moment, now);
                self.finish_item_action(id);
                match result {
                    Ok(refresh) => {
                        self.apply_snooze(refresh, old_index);
                        Ok(())
                    }
                    Err(error) => {
                        self.report_error(&error);
                        Err(error)
                    }
                }
            }
            View::Inbox | View::Library | View::Review | View::Detail | View::Settings => Ok(()),
        }
    }

    /// Apply a snooze performed by a background task.
    pub fn apply_snooze(&mut self, refresh: Refresh, old_index: Option<usize>) {
        let generation = self.begin_action();
        self.apply_snooze_commit(generation, refresh, old_index);
    }

    /// Apply a snooze only if its ticket and moment/filter are still current.
    pub fn apply_snooze_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        old_index: Option<usize>,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        self.select_bench_successor(old_index);
        self.error = None;
        true
    }
}
