//! Lane (section) accessors, the lane picker and retagging.

use super::{ActionTicket, Controller, Refresh};
use crate::service::DesktopError;
use lestuds_core::{ItemId, Section, SectionId};
use lestuds_store::StoreError;

impl Controller {
    /// The line colour index of the lane `name`: its chosen colour, else its position in [`Self::sections`] mod 8.
    /// `None` when no such lane exists (an unfiled item, or a dash).
    #[must_use]
    pub fn lane_colour_of_name(&self, name: &str) -> Option<u8> {
        self.sections
            .iter()
            .enumerate()
            .find(|(_, section)| section.name == name)
            .map(|(position, section)| crate::theme::lane_colour(section, position))
    }

    /// The line colour index of the lane with `id`.
    #[must_use]
    pub fn lane_colour_of_id(&self, id: SectionId) -> Option<u8> {
        self.sections
            .iter()
            .enumerate()
            .find(|(_, section)| section.id == id)
            .map(|(position, section)| crate::theme::lane_colour(section, position))
    }

    /// How many live (queued or reading) items the lane `id` holds.
    #[must_use]
    pub fn lane_item_count(&self, id: SectionId) -> usize {
        self.lane_counts.get(&id).copied().unwrap_or(0)
    }

    /// Apply a lane or kind change's snapshot, then show its confirmation.
    ///
    /// Returns whether the snapshot was current.
    pub fn apply_retag_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        notice: Option<&str>,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        self.error = None;
        if let Some(text) = notice {
            self.set_transient_notice(text);
        }
        true
    }

    /// Show a lane or kind change's failure as a sentence.
    pub fn report_retag_error(&mut self, ticket: ActionTicket, error: &DesktopError) -> bool {
        if !self.action_is_current(ticket) {
            return false;
        }
        let text = match error {
            DesktopError::Store(StoreError::RefileNotAllowed(_)) => {
                Some("Only queued or reading items can change lane.")
            }
            DesktopError::Store(StoreError::InvalidSection) => Some("That lane no longer exists."),
            DesktopError::Store(StoreError::MediumNeedsUrl) => {
                Some("An item without a link cannot be an article, paper or video.")
            }
            DesktopError::Store(StoreError::NotFound) => Some("That item no longer exists."),
            _ => None,
        };
        if let Some(text) = text {
            self.set_transient_notice(text);
            self.error = None;
        } else {
            self.report_error(error);
        }
        true
    }

    /// Apply a lane edit's snapshot only if its ticket and filters are current.
    pub fn apply_lane_commit(&mut self, ticket: ActionTicket, refresh: Refresh) -> bool {
        self.apply_action_refresh(ticket, refresh)
    }

    /// Whether the lane picker is open over the inbox.
    #[must_use]
    pub const fn lane_picker_open(&self) -> bool {
        self.lane_picker.is_some() || self.lane_picker_empty
    }

    /// The name typed into the picker's new-lane field.
    #[must_use]
    pub fn new_lane_input(&self) -> &str {
        &self.new_lane_input
    }

    /// Whether the picker's new-lane field has focus.
    #[must_use]
    pub const fn new_lane_editing(&self) -> bool {
        self.new_lane_editing && self.lane_picker_open()
    }

    /// Focus the picker's new-lane field (the `n` key, or a click in it).
    pub const fn begin_new_lane_edit(&mut self) {
        if self.lane_picker_open() {
            self.new_lane_editing = true;
        }
    }

    /// Record the new-lane field's text.
    pub fn set_new_lane_input(&mut self, text: &str) {
        text.clone_into(&mut self.new_lane_input);
    }

    /// Close the picker to file its batch into the typed lane, returning the trimmed
    /// name; `None` (picker left open) when the name is blank, the batch is empty, or
    /// a palette triage owns the picker.
    pub fn commit_new_lane(&mut self) -> Option<String> {
        let name = self.new_lane_input.trim().to_owned();
        if name.is_empty() || self.palette_triage.is_some() || !self.lane_picker_open() {
            return None;
        }
        if !self.require_inbox_batch() {
            self.close_lane_picker();
            return None;
        }
        // Committing: the single row must stay in the batch for the write.
        self.lane_picker_single = None;
        self.close_lane_picker();
        Some(name)
    }

    /// Every existing lane offered by the picker.
    #[must_use]
    pub fn lane_picker_sections(&self) -> &[Section] {
        &self.sections
    }

    /// The highlighted picker lane, if the picker is open.
    #[must_use]
    pub fn lane_picker_section(&self) -> Option<&Section> {
        let id = self.lane_picker?;
        self.sections.iter().find(|section| section.id == id)
    }

    /// The highlighted picker index, for view highlighting.
    #[must_use]
    pub fn lane_picker_index(&self) -> Option<usize> {
        let id = self.lane_picker?;
        self.sections.iter().position(|section| section.id == id)
    }

    /// Monotonic picker generation, used to ignore older batch commits.
    #[must_use]
    pub const fn lane_picker_generation(&self) -> u64 {
        self.lane_picker_generation
    }

    /// Open the lane picker on the first existing lane, or empty when there is none so
    /// its new-lane field can make the first.
    ///
    /// Returns `false` without opening when the batch is empty, or when filing from
    /// search finds no lane.
    pub fn open_lane_picker(&mut self) -> bool {
        if !self.require_inbox_batch() {
            self.lane_picker = None;
            return false;
        }
        // Filing from search cannot name a lane, so it still needs one to exist.
        if self.sections.is_empty() && self.palette_triage.is_some() {
            self.notice = Some("Create a lane before filing.".to_owned());
            self.lane_picker = None;
            return false;
        }
        self.lane_picker = self.sections.first().map(|section| section.id);
        // With no lanes yet the picker still opens: its new-lane field makes the first.
        self.lane_picker_empty = self.lane_picker.is_none();
        self.new_lane_input.clear();
        self.new_lane_editing = self.lane_picker_empty;
        self.lane_picker_generation = self.lane_picker_generation.wrapping_add(1);
        self.error = None;
        true
    }

    /// Open the lane picker from `t`: for the batch, or for the highlighted row
    /// when nothing is selected.
    ///
    /// The row joins the batch only while the picker is open, so closing the picker
    /// leaves no selection behind.
    pub fn open_lane_picker_for_key(&mut self) -> bool {
        let single = if self.inbox_batch.is_empty() {
            self.inbox_selection
                .filter(|id| self.inbox.iter().any(|item| item.id == *id))
        } else {
            None
        };
        if let Some(id) = single {
            self.inbox_batch.insert(id);
        }
        if self.open_lane_picker() {
            self.lane_picker_single = single;
            true
        } else {
            if let Some(id) = single {
                self.inbox_batch.remove(&id);
            }
            false
        }
    }

    /// The single Inbox row the open picker is filing, when it was opened with no batch.
    #[must_use]
    pub const fn lane_picker_single(&self) -> Option<ItemId> {
        self.lane_picker_single
    }

    /// Close the picker, restoring any one-off palette batch that displaced it.
    pub fn close_lane_picker(&mut self) {
        self.lane_picker = None;
        self.lane_picker_empty = false;
        self.new_lane_input.clear();
        self.new_lane_editing = false;
        self.lane_picker_generation = self.lane_picker_generation.wrapping_add(1);
        if let Some(id) = self.lane_picker_single.take() {
            self.inbox_batch.remove(&id);
        }
        let Some(pending) = self.palette_triage.take() else {
            return;
        };
        self.restore_palette_batch(&pending);
        if !pending.submitting {
            self.release_palette_triage_guard_for(pending.id);
        }
    }

    /// Highlight the next lane in the picker.
    pub fn lane_picker_next(&mut self) {
        let Some(id) = self.lane_picker else {
            return;
        };
        let Some(index) = self.sections.iter().position(|section| section.id == id) else {
            self.lane_picker = self.sections.first().map(|section| section.id);
            return;
        };
        let Some(next) = self.sections.get((index + 1) % self.sections.len()) else {
            return;
        };
        self.lane_picker = Some(next.id);
    }

    /// Highlight the previous lane in the picker.
    pub fn lane_picker_prev(&mut self) {
        let Some(id) = self.lane_picker else {
            return;
        };
        let Some(index) = self.sections.iter().position(|section| section.id == id) else {
            self.lane_picker = self.sections.first().map(|section| section.id);
            return;
        };
        let previous = index
            .checked_sub(1)
            .unwrap_or_else(|| self.sections.len().saturating_sub(1));
        if let Some(section) = self.sections.get(previous) {
            self.lane_picker = Some(section.id);
        }
    }

    pub(super) fn clamp_lane_picker(&mut self) {
        if self.palette_triage.is_some()
            && self
                .lane_picker
                .is_none_or(|id| !self.sections.iter().any(|section| section.id == id))
        {
            self.abort_palette_triage(Some("The lane disappeared. Search restored.".to_owned()));
            return;
        }
        let Some(id) = self.lane_picker else {
            // An empty picker gains a cursor once a lane appears.
            if self.lane_picker_empty {
                self.lane_picker = self.sections.first().map(|section| section.id);
                self.lane_picker_empty = self.lane_picker.is_none();
            }
            return;
        };
        if self.sections.iter().any(|section| section.id == id) {
            return;
        }
        self.lane_picker = self.sections.first().map(|section| section.id);
        self.lane_picker_empty = self.lane_picker.is_none();
    }
}
