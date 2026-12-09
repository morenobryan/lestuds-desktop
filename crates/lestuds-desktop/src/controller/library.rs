//! The Library screen state.

use super::{refresh_has_lane, Controller};
use crate::library;
use crate::library::LibraryStatus;
use lestuds_core::{Item, ItemId, ItemState, Medium, SectionId};

impl Controller {
    /// Every item the Library could list, as of the last refresh.
    #[must_use]
    pub fn library(&self) -> &[Item] {
        &self.library
    }

    /// The Library's rows: filtered by status and lane, in display order.
    #[must_use]
    pub fn library_rows(&self) -> Vec<&Item> {
        library::rows(
            &self.library,
            &self.sections,
            self.library_status,
            self.library_lane,
        )
    }

    /// The Library's status filter.
    #[must_use]
    pub const fn library_status(&self) -> LibraryStatus {
        self.library_status
    }

    /// The Library's lane filter; `None` is every lane.
    #[must_use]
    pub const fn library_lane(&self) -> Option<SectionId> {
        self.library_lane
    }

    /// The selected Library row, if any.
    #[must_use]
    pub const fn selected_library_id(&self) -> Option<ItemId> {
        self.library_selection
    }

    /// Choose which states the Library lists.
    pub fn set_library_status(&mut self, status: LibraryStatus) {
        self.library_status = status;
        self.ensure_selections();
    }

    /// Filter the Library to one lane, or to every lane.
    pub fn set_library_lane(&mut self, lane: Option<SectionId>) {
        self.library_lane = lane.filter(|lane| refresh_has_lane(&self.sections, *lane));
        self.ensure_selections();
    }

    /// Select a Library row by id, if it is listed.
    pub fn select_library(&mut self, id: ItemId) {
        if self.library_rows().iter().any(|item| item.id == id) {
            self.library_selection = Some(id);
        }
    }

    /// A listed Library item's medium and state, for choosing how to open it.
    #[must_use]
    pub fn library_open_kind(&self, id: ItemId) -> Option<(Medium, ItemState)> {
        self.library_rows()
            .iter()
            .find(|item| item.id == id)
            .map(|item| (item.medium, item.state))
    }
}
