//! Selection and navigation between screens.

use super::{Controller, KeyAction, View};
use lestuds_core::{ItemId, ItemState};

impl Controller {
    /// The current primary screen.
    #[must_use]
    pub const fn view(&self) -> View {
        self.view
    }

    /// Whether the session knows this item on the Bench, in the Inbox or in the Library.
    #[must_use]
    pub fn knows_item(&self, id: ItemId) -> bool {
        self.bench_index(id).is_some()
            || self.inbox.iter().any(|item| item.id == id)
            || self.library.iter().any(|item| item.id == id)
    }

    /// An item's title and estimate from the Bench, Inbox or Library, for the estimate sheet.
    #[must_use]
    pub fn item_estimate(&self, id: ItemId) -> Option<(String, Option<u32>)> {
        self.inbox
            .iter()
            .chain(self.library.iter())
            .find(|item| item.id == id)
            .map(|item| (item.title.clone(), item.est_minutes))
            .or_else(|| self.bench_row_estimate(id))
    }

    /// The selection for the active screen.
    #[must_use]
    pub fn selected_id(&self) -> Option<ItemId> {
        match self.view {
            View::Bench => self.bench_selection,
            View::Inbox => self.inbox_selection,
            View::Library => self.library_selection,
            View::Reader => self.reader_id(),
            View::Detail => self.detail_item(),
            View::Review | View::Settings => None,
        }
    }

    /// Move the selection to the next row on the active screen.
    pub fn select_next(&mut self) {
        let ids = self.active_ids();
        if ids.is_empty() {
            return;
        }
        let current = self
            .selected_id()
            .and_then(|id| ids.iter().position(|c| *c == id));
        let next_index = current.map_or(0, |index| (index + 1) % ids.len());
        self.assign_selection(ids.get(next_index).copied());
    }

    /// Move the selection to the previous row on the active screen.
    pub fn select_prev(&mut self) {
        let ids = self.active_ids();
        if ids.is_empty() {
            return;
        }
        let last = ids.len().saturating_sub(1);
        let current = self
            .selected_id()
            .and_then(|id| ids.iter().position(|c| *c == id));
        let previous = current.map_or(0, |index| index.checked_sub(1).unwrap_or(last));
        self.assign_selection(ids.get(previous).copied());
    }

    /// The list (Bench or Inbox) the reader or item screen goes back to.
    #[must_use]
    pub const fn back_list(&self) -> View {
        self.back_list
    }

    /// Switch screens without touching the database.
    /// Remember the list being left for the reader or an item screen. Moving between the
    /// reader, an item screen and search keeps the list first left.
    pub(super) const fn note_back_list(&mut self) {
        if matches!(self.view, View::Bench | View::Inbox | View::Library) {
            self.back_list = self.view;
        }
    }

    /// ⌘← on the reader or an item screen (with no item field active): back to the list it
    /// was opened from.
    pub(super) fn back_to_list(&mut self) -> KeyAction {
        match self.view {
            View::Reader if self.back_list == View::Inbox => KeyAction::CloseReaderToInbox,
            View::Reader if self.back_list == View::Library => KeyAction::CloseReaderToLibrary,
            View::Reader => KeyAction::CloseReader,
            View::Detail => {
                self.set_view(self.back_list);
                KeyAction::None
            }
            _ => KeyAction::None,
        }
    }

    pub fn set_view(&mut self, view: View) {
        // A hint belongs to the screen that raised it.
        if view != self.view && !self.notice_survives_navigation() {
            self.notice = None;
        }
        if view != View::Inbox {
            self.close_lane_picker();
        }
        if view != View::Detail {
            self.drop_detail();
        }
        self.view = view;
        self.ensure_selections();
    }

    /// Select a bench row by stable id, if it is on the current bench.
    pub fn select_bench(&mut self, id: ItemId) {
        if self.bench.bench.board().any(|entry| entry.item_id == id) {
            self.bench_selection = Some(id);
        }
    }

    /// Select an inbox row by stable id, if it is still in the inbox.
    pub fn select_inbox(&mut self, id: ItemId) {
        if self.inbox.iter().any(|item| item.id == id) {
            self.inbox_selection = Some(id);
        }
    }

    /// The current bench position of an item.
    #[must_use]
    pub fn bench_position(&self, id: ItemId) -> Option<usize> {
        self.bench_index(id)
    }

    /// A bench row's title and estimate, for the estimate sheet.
    #[must_use]
    pub fn bench_row_estimate(&self, id: ItemId) -> Option<(String, Option<u32>)> {
        self.bench_index(id)?;
        self.bench()
            .row(id)
            .map(|row| (row.title.clone(), row.est_minutes))
    }

    pub(super) fn active_ids(&self) -> Vec<ItemId> {
        match self.view {
            View::Bench => self
                .bench
                .bench
                .board()
                .map(|entry| entry.item_id)
                .collect(),
            View::Inbox => self.inbox.iter().map(|item| item.id).collect(),
            View::Library => self.library_rows().iter().map(|item| item.id).collect(),
            View::Reader | View::Review | View::Detail | View::Settings => Vec::new(),
        }
    }

    pub(super) const fn assign_selection(&mut self, id: Option<ItemId>) {
        match self.view {
            View::Bench => self.bench_selection = id,
            View::Inbox => self.inbox_selection = id,
            View::Library => self.library_selection = id,
            View::Reader | View::Review | View::Detail | View::Settings => {}
        }
    }

    pub(super) fn ensure_selections(&mut self) {
        let bench_valid = self
            .bench_selection
            .is_some_and(|id| self.bench.bench.board().any(|entry| entry.item_id == id));
        if !bench_valid {
            self.bench_selection = self.bench.bench.board().next().map(|entry| entry.item_id);
        }

        let inbox_valid = self
            .inbox_selection
            .is_some_and(|id| self.inbox.iter().any(|item| item.id == id));
        if !inbox_valid {
            self.inbox_selection = self.inbox.first().map(|item| item.id);
        }

        let rows = self.library_rows();
        let library_valid = self
            .library_selection
            .is_some_and(|id| rows.iter().any(|item| item.id == id));
        if !library_valid {
            self.library_selection = rows.first().map(|item| item.id);
        }
    }

    pub(super) fn prune_inbox_batch(&mut self) {
        self.inbox_batch
            .retain(|id| self.inbox.iter().any(|item| item.id == *id));
    }

    pub(super) fn bench_index(&self, id: ItemId) -> Option<usize> {
        self.bench
            .bench
            .board()
            .position(|entry| entry.item_id == id)
    }

    pub(super) fn inbox_index(&self, id: ItemId) -> Option<usize> {
        self.inbox.iter().position(|item| item.id == id)
    }

    pub(super) fn select_bench_successor(&mut self, old_index: Option<usize>) {
        let Some(index) = old_index else {
            self.ensure_selections();
            return;
        };
        let entries: Vec<_> = self.bench.bench.board().collect();
        self.bench_selection = entries
            .get(index)
            .or_else(|| {
                index
                    .checked_sub(1)
                    .and_then(|previous| entries.get(previous))
            })
            .map(|entry| entry.item_id);
        if self.bench_selection.is_none() {
            self.ensure_selections();
        }
    }

    pub(super) fn select_inbox_successor(&mut self, old_index: Option<usize>) {
        let Some(index) = old_index else {
            self.ensure_selections();
            return;
        };
        self.inbox_selection = self
            .inbox
            .get(index)
            .or_else(|| {
                index
                    .checked_sub(1)
                    .and_then(|previous| self.inbox.get(previous))
            })
            .map(|item| item.id);
        if self.inbox_selection.is_none() {
            self.ensure_selections();
        }
    }

    /// The item state of a bench row, for display and assertions.
    #[must_use]
    pub fn bench_item_state(&self, id: ItemId) -> Option<ItemState> {
        self.bench.row(id).map(|row| row.state)
    }
}
