//! The command-K search palette and its one-off triage.

use super::{ActionTicket, Controller, View};
use crate::background;
use crate::service::{DesktopError, DesktopService, SearchRow, SEARCH_LIMIT};
use lestuds_core::{ItemId, ItemState, Medium, SectionId};
use std::collections::HashSet;
use time::{Duration, OffsetDateTime};

/// Quiet time after the last palette keystroke before the query runs.
pub const SEARCH_DEBOUNCE: Duration = Duration::milliseconds(120);

/// Interactive state for the command-K search palette.
///
/// The palette is an overlay: `previous_view` is the screen to restore on Esc.
/// Rows are snapshots from the store's FTS search; the render path only reads
/// them and never opens the database.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchPaletteState {
    /// Whether the overlay is visible.
    pub open: bool,
    /// The current query text.
    pub query: String,
    /// The newest result snapshot, best match first.
    pub rows: Vec<SearchRow>,
    /// The selected row, stable by item id.
    pub selected: Option<ItemId>,
    /// The screen the palette was opened over.
    pub previous_view: Option<View>,
    /// Whether the current non-blank query is still waiting for its snapshot.
    pub searching: bool,
    /// The newest search failure for this query revision, shown inline.
    pub error: Option<String>,
    /// A palette-owned hint, such as a rejected triage target.
    pub notice: Option<String>,
    /// Whether the newest snapshot was emptied by completing its last row.
    pub completed: bool,
}

/// The visible states of the palette card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchPalettePhase {
    /// No query yet; the card invites typing.
    Blank,
    /// A non-blank query is waiting for its debounced search.
    Searching,
    /// The current query failed; show the error, never "no matches".
    Error,
    /// The query completed with no rows.
    NoMatches,
    /// The only remaining row was completed, not unmatched.
    NoMoreResults,
    /// The current query has at least one row.
    Results,
}

/// The palette key hints shown in the native card, as `(key, action)` pairs.
pub const SEARCH_PALETTE_HINTS: [(&str, &str); 5] = [
    ("↵", "open"),
    ("⌘T", "file"),
    ("⌘X", "mark done"),
    ("⌘⌫", "delete"),
    ("Esc", "close"),
];

/// A human-readable medium label for palette and bench rows.
#[must_use]
pub const fn medium_label(medium: Medium) -> &'static str {
    match medium {
        Medium::Article => "Article",
        Medium::Paper => "Paper",
        Medium::Video => "Video",
        Medium::Book => "Book",
        Medium::Project => "Project",
        Medium::Course => "Course",
        Medium::Podcast => "Podcast",
    }
}

/// How Enter should route the selected search result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchActivation {
    /// Open an article in the offline reader.
    Reader(ItemId),
    /// Show a non-article detail screen, a Task 4 view.
    Detail(ItemId),
    /// Bring a done or archived result back to the inbox.
    BringBack(ItemId),
}

/// The inbox batch and selection displaced by a one-off palette triage.
///
/// The lane picker normally operates on the inbox multi-select. A palette
/// triage seats a single row in the picker, so the real batch is saved here and
/// restored when the picker closes (cancel, commit or navigation away).
pub(super) struct PaletteTriage {
    pub(super) id: ItemId,
    pub(super) batch: HashSet<ItemId>,
    pub(super) selection: Option<ItemId>,
    pub(super) palette: SearchPaletteState,
    pub(super) submitting: bool,
    pub(super) ticket: Option<ActionTicket>,
}

impl Controller {
    /// Whether the selected search result is done or archived, and so has
    /// nothing left to complete. Leaves a palette notice when it is.
    pub fn search_selected_is_finished(&mut self) -> bool {
        let finished = self
            .search_selected_row()
            .is_some_and(|row| matches!(row.state, ItemState::Done | ItemState::Archived));
        if finished {
            self.palette.notice =
                Some("This item is already done. Press Enter to bring it back.".to_owned());
        }
        finished
    }

    /// The command palette's interactive state.
    #[must_use]
    pub const fn search_palette(&self) -> &SearchPaletteState {
        &self.palette
    }

    /// Whether the command palette is visible.
    #[must_use]
    pub const fn search_palette_open(&self) -> bool {
        self.palette.open
    }

    /// The current query revision, used to ignore stale search snapshots.
    #[must_use]
    pub const fn search_revision(&self) -> u64 {
        self.search_revision
    }

    /// The distinct visible state of the palette card.
    #[must_use]
    pub fn search_palette_phase(&self) -> SearchPalettePhase {
        if self.palette.query.trim().is_empty() {
            SearchPalettePhase::Blank
        } else if self.palette.error.is_some() {
            SearchPalettePhase::Error
        } else if self.palette.searching {
            SearchPalettePhase::Searching
        } else if self.palette.rows.is_empty() {
            if self.palette.completed {
                SearchPalettePhase::NoMoreResults
            } else {
                SearchPalettePhase::NoMatches
            }
        } else {
            SearchPalettePhase::Results
        }
    }

    /// Open the palette over the current screen with an empty query.
    ///
    /// Opening never reads the database. It also ends URL editing and closes
    /// the lane picker so exactly one overlay owns the keyboard.
    pub fn open_search(&mut self) {
        if self.palette.open {
            return;
        }
        let previous_view = self
            .palette_triage
            .as_ref()
            .and_then(|pending| pending.palette.previous_view)
            .or(Some(self.view));
        self.palette = SearchPaletteState {
            open: true,
            previous_view,
            ..SearchPaletteState::default()
        };
        self.search_revision = self.search_revision.wrapping_add(1);
        self.close_lane_picker();
        self.url_editing = false;
    }

    /// Hide the palette without changing the underlying screen.
    ///
    /// Selecting a palette result already navigated somewhere else; the row is
    /// cleared so the next open starts fresh.
    pub fn dismiss_search(&mut self) {
        self.palette = SearchPaletteState::default();
        self.search_revision = self.search_revision.wrapping_add(1);
    }

    /// Close the palette and restore the screen it was opened over.
    pub fn close_search(&mut self) {
        if !self.palette.open {
            return;
        }
        let previous = self.palette.previous_view;
        self.dismiss_search();
        if let Some(view) = previous {
            self.set_view(view);
        }
    }

    /// Open the palette, or close it when it is already visible.
    pub fn toggle_search(&mut self) {
        if self.palette.open {
            self.close_search();
        } else {
            self.open_search();
        }
    }

    /// Replace the query and clear the previous result snapshot.
    ///
    /// Returns whether a search should run. A blank query clears rows and never
    /// touches the database.
    pub fn set_search_query(&mut self, query: &str) -> bool {
        query.clone_into(&mut self.palette.query);
        self.reset_search_results();
        !self.palette.query.trim().is_empty()
    }

    /// Append printable clipboard text to the query.
    ///
    /// Returns whether a search should run; control characters are dropped.
    pub fn append_search_text(&mut self, text: &str) -> bool {
        for character in text.chars() {
            if !character.is_control() {
                self.palette.query.push(character);
            }
        }
        self.reset_search_results();
        !self.palette.query.trim().is_empty()
    }

    pub(super) fn reset_search_results(&mut self) {
        self.search_revision = self.search_revision.wrapping_add(1);
        self.palette.rows.clear();
        self.palette.selected = None;
        self.palette.searching = !self.palette.query.trim().is_empty();
        self.palette.error = None;
        self.palette.notice = None;
        self.palette.completed = false;
    }

    /// Run the current query through local FTS and apply its snapshot.
    ///
    /// This is the synchronous test/controller path. Native views call
    /// [`crate::background::search`] on their executor and then
    /// [`Controller::apply_search_results`].
    ///
    /// # Errors
    ///
    /// Returns the search or read error.
    pub fn search(
        &mut self,
        service: &DesktopService,
        _now: OffsetDateTime,
    ) -> Result<usize, DesktopError> {
        if !self.palette.open || self.palette.query.trim().is_empty() {
            self.palette.rows.clear();
            self.palette.selected = None;
            self.palette.searching = false;
            return Ok(0);
        }
        let revision = self.search_revision;
        match background::search(service, &self.palette.query, SEARCH_LIMIT) {
            Ok(rows) => {
                let count = rows.len();
                self.apply_search_results(revision, rows);
                Ok(count)
            }
            Err(error) => {
                self.palette.searching = false;
                self.palette.error = Some(error.to_string());
                Err(error)
            }
        }
    }

    /// Apply a background search snapshot only if the query is still current.
    pub fn apply_search_results(&mut self, revision: u64, rows: Vec<SearchRow>) -> bool {
        if !self.palette.open || revision != self.search_revision {
            return false;
        }
        self.palette.selected = self
            .palette
            .selected
            .filter(|id| rows.iter().any(|row| row.item_id == *id))
            .or_else(|| rows.first().map(|row| row.item_id));
        self.palette.rows = rows;
        self.palette.searching = false;
        self.palette.error = None;
        self.palette.completed = false;
        true
    }

    /// Apply a search failure only if it belongs to the current query revision.
    ///
    /// A stale failure cannot overwrite a newer query, and an unrelated global
    /// error banner is deliberately left alone.
    pub fn apply_search_error(&mut self, revision: u64, message: String) -> bool {
        if !self.palette.open || revision != self.search_revision {
            return false;
        }
        self.palette.searching = false;
        self.palette.error = Some(message);
        self.palette.completed = false;
        true
    }

    /// The selected palette row, if any.
    #[must_use]
    pub fn search_selected_row(&self) -> Option<&SearchRow> {
        let id = self.palette.selected?;
        self.palette.rows.iter().find(|row| row.item_id == id)
    }

    /// Select a palette row by stable id, if it is in the snapshot.
    pub fn search_select(&mut self, id: ItemId) {
        if self.palette.rows.iter().any(|row| row.item_id == id) {
            self.palette.selected = Some(id);
        }
    }

    /// Move the palette selection to the next row, wrapping at the end.
    pub fn search_select_next(&mut self) {
        if self.palette.rows.is_empty() {
            return;
        }
        let current = self
            .palette
            .selected
            .and_then(|id| self.palette.rows.iter().position(|row| row.item_id == id));
        let next = current.map_or(0, |index| (index + 1) % self.palette.rows.len());
        self.palette.selected = self.palette.rows.get(next).map(|row| row.item_id);
    }

    /// Move the palette selection to the previous row, wrapping at the start.
    pub fn search_select_prev(&mut self) {
        if self.palette.rows.is_empty() {
            return;
        }
        let last = self.palette.rows.len().saturating_sub(1);
        let current = self
            .palette
            .selected
            .and_then(|id| self.palette.rows.iter().position(|row| row.item_id == id));
        let previous = current.map_or(0, |index| index.checked_sub(1).unwrap_or(last));
        self.palette.selected = self.palette.rows.get(previous).map(|row| row.item_id);
    }

    /// Decide where Enter should route the selected result.
    ///
    /// Articles open in the reader; every other medium loads its detail screen.
    /// This only classifies the route and never reads the database, so the
    /// native shell can discard the palette and load the detail item on its
    /// background executor.
    pub fn prepare_search_activation(&mut self) -> Option<SearchActivation> {
        let row = self.search_selected_row()?;
        if matches!(row.state, ItemState::Done | ItemState::Archived) {
            Some(SearchActivation::BringBack(row.item_id))
        } else if row.medium == Medium::Article {
            Some(SearchActivation::Reader(row.item_id))
        } else {
            Some(SearchActivation::Detail(row.item_id))
        }
    }

    /// Activate the selected palette result synchronously.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::open_article`],
    /// [`Controller::open_detail`], or a refresh error.
    pub fn activate_search_selected(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let activation = self.prepare_search_activation();
        if activation.is_some() {
            let write = self.close_reader_for_palette(now);
            self.save_palette_close_write(service, write);
        }
        match activation {
            None => Ok(()),
            Some(SearchActivation::Detail(id)) => self.open_detail(service, id, now),
            Some(SearchActivation::BringBack(id)) => {
                let ticket = self.begin_action();
                let result = background::bring_back(service, id, &self.moment, now);
                match result {
                    Ok(refresh) => {
                        self.apply_bring_back_commit(ticket, id, refresh);
                        Ok(())
                    }
                    Err(error) => {
                        self.report_error(&error);
                        Err(error)
                    }
                }
            }
            Some(SearchActivation::Reader(id)) => {
                if !self.begin_item_action(id) {
                    return Ok(());
                }
                let result = background::open(service, id, &self.moment, now);
                self.finish_item_action(id);
                match result {
                    Ok((snapshot, refresh)) => {
                        self.apply_open(snapshot, refresh);
                        self.dismiss_search();
                        Ok(())
                    }
                    Err(error) => {
                        self.report_error(&error);
                        Err(error)
                    }
                }
            }
        }
    }

    /// Route the selected palette result into a one-item lane-picker batch.
    ///
    /// Only inbox rows can be filed; anything else leaves the palette open with
    /// a notice. Reusing the existing picker keeps batch triage semantics.
    pub fn search_triage_selected(&mut self) -> bool {
        if !self.palette.open {
            return false;
        }
        let Some(id) = self.palette.selected else {
            self.palette.notice = Some("Select a search result to file.".to_owned());
            return false;
        };
        if !self.inbox.iter().any(|item| item.id == id) {
            self.palette.notice = Some("Only inbox items can be filed from search.".to_owned());
            return false;
        }
        if self.palette_triage_guard.is_some() {
            self.palette.notice = Some("Another filing is still being resolved.".to_owned());
            return false;
        }
        if !self.begin_item_action(id) {
            self.palette.notice = Some("That item is already being changed.".to_owned());
            return false;
        }
        // The reader session cannot survive a trip to the inbox; its pending
        // progress is handed to the shell and the saved palette returns to the
        // bench rather than a reader that no longer exists.
        if let Some(write) = self.close_reader_for_palette(OffsetDateTime::now_utc()) {
            self.deferred_progress_write = Some(write);
        }
        let saved = PaletteTriage {
            id,
            batch: self.inbox_batch.clone(),
            selection: self.inbox_selection,
            palette: self.palette.clone(),
            submitting: false,
            ticket: None,
        };
        self.palette_triage_guard = Some(id);
        self.dismiss_search();
        self.inbox_batch.clear();
        self.inbox_batch.insert(id);
        self.inbox_selection = Some(id);
        self.set_view(View::Inbox);
        self.palette_triage = Some(saved);
        if !self.open_lane_picker() {
            let notice = self.notice.take();
            self.abort_palette_triage(notice);
            return false;
        }
        true
    }

    /// Whether a palette triage write has been submitted and is unresolved.
    #[must_use]
    pub fn palette_triage_submitting(&self) -> bool {
        self.palette_triage
            .as_ref()
            .is_some_and(|pending| pending.submitting)
    }

    /// Whether a pointer click may start another palette triage write.
    #[must_use]
    pub fn palette_triage_pointer_allowed(&self) -> bool {
        !self.palette_triage_submitting()
    }

    /// Whether a palette triage is pending (not merely holding a stale guard).
    #[must_use]
    pub const fn palette_triage_pending(&self) -> bool {
        self.palette_triage.is_some()
    }

    /// The shell's triage-submit gate for keyboard Enter and pointer clicks.
    ///
    /// Only a pending palette triage is special: a pointer click is inert while
    /// it submits, and a non-submitting pending triage begins its transition.
    /// A lingering guard with no pending triage (for example after Cmd+K during
    /// an in-flight write) never blocks an ordinary inbox batch.
    pub fn prepare_triage_batch_submit(&mut self, section: SectionId, from_pointer: bool) -> bool {
        if self.palette_triage.is_none() {
            return true;
        }
        if self.palette_triage_submitting() {
            return !from_pointer;
        }
        self.begin_palette_triage_submit(section)
    }

    /// Whether a palette triage is pending or still owns a guard.
    #[must_use]
    pub const fn palette_triage_active(&self) -> bool {
        self.palette_triage.is_some() || self.palette_triage_guard.is_some()
    }

    /// Mark the pending palette triage submitting and return whether to start.
    ///
    /// The keyboard Enter path and the pointer lane-click path both call this
    /// before beginning a write. A missing pending triage means an ordinary
    /// inbox batch (the caller proceeds normally); already submitting means the
    /// pointer click is inert.
    pub fn begin_palette_triage_submit(&mut self, section: SectionId) -> bool {
        let Some(pending) = self.palette_triage.as_ref() else {
            return false;
        };
        if pending.submitting {
            return false;
        }
        if !self
            .sections
            .iter()
            .any(|candidate| candidate.id == section)
        {
            self.palette.notice = Some("That lane no longer exists.".to_owned());
            return false;
        }
        let id = pending.id;
        if self.palette_triage_guard.is_none() {
            if !self.begin_item_action(id) {
                self.palette.notice = Some("That item is already being changed.".to_owned());
                return false;
            }
            self.palette_triage_guard = Some(id);
        }
        self.lane_picker = Some(section);
        if let Some(pending) = self.palette_triage.as_mut() {
            pending.submitting = true;
        }
        true
    }

    /// Record the action ticket of the palette triage write that is in flight.
    pub fn note_palette_triage_ticket(&mut self, ticket: ActionTicket) {
        if self
            .palette_triage
            .as_ref()
            .is_some_and(|pending| pending.submitting)
        {
            if let Some(pending) = self.palette_triage.as_mut() {
                pending.ticket = Some(ticket);
            }
            self.palette_triage_ticket = Some(ticket);
        }
    }

    /// Release a palette triage after a failed write, but only for its own item.
    ///
    /// A concurrent batch failure must not release the palette row's guard. The
    /// picker stays open with the one-item batch, so the user can retry or cancel
    /// without losing the original multi-select. The guard is released on failure
    /// and reacquired by the next Enter.
    pub fn fail_palette_triage(&mut self, ticket: Option<ActionTicket>, committed: &[ItemId]) {
        let Some(id) = self.owns_palette_triage(ticket, committed) else {
            return;
        };
        if let Some(pending) = self.palette_triage.as_mut() {
            if pending.id == id {
                pending.submitting = false;
            }
        }
        self.release_palette_triage_guard_for(id);
    }

    /// The palette item this resolving commit/failure is allowed to touch.
    pub(super) fn owns_palette_triage(
        &self,
        ticket: Option<ActionTicket>,
        committed: &[ItemId],
    ) -> Option<ItemId> {
        if let Some(pending) = &self.palette_triage {
            if !pending.submitting {
                return None;
            }
            if committed.is_empty() && ticket.is_none() && pending.ticket.is_none() {
                return Some(pending.id);
            }
            if !committed.contains(&pending.id) {
                return None;
            }
            if let (Some(stored), Some(given)) = (pending.ticket, ticket) {
                if stored != given {
                    return None;
                }
            }
            return Some(pending.id);
        }
        let id = self.palette_triage_guard?;
        if !committed.contains(&id) {
            return None;
        }
        if let (Some(stored), Some(given)) = (self.palette_triage_ticket, ticket) {
            if stored != given {
                return None;
            }
        }
        Some(id)
    }

    pub(super) fn release_palette_triage_guard_for(&mut self, id: ItemId) {
        if self.palette_triage_guard == Some(id) {
            self.palette_triage_guard = None;
            self.palette_triage_ticket = None;
            self.finish_item_action(id);
        }
    }

    /// Restore the batch, guard, previous view and palette after an aborted triage.
    pub(super) fn abort_palette_triage(&mut self, notice: Option<String>) -> bool {
        let Some(pending) = self.palette_triage.take() else {
            return false;
        };
        self.restore_palette_batch(&pending);
        self.lane_picker = None;
        self.lane_picker_empty = false;
        self.new_lane_input.clear();
        self.new_lane_editing = false;
        self.lane_picker_generation = self.lane_picker_generation.wrapping_add(1);
        if !pending.submitting {
            self.release_palette_triage_guard_for(pending.id);
        }
        let view = pending.palette.previous_view.unwrap_or(self.view);
        self.view = view;
        self.ensure_selections();
        let mut palette = pending.palette;
        palette.open = true;
        palette.previous_view = Some(view);
        palette.searching = false;
        palette.notice = notice;
        self.palette = palette;
        self.search_revision = self.search_revision.wrapping_add(1);
        self.url_editing = false;
        true
    }

    /// Remove rows a successful but stale triage already filed.
    pub(super) fn prune_committed_from_palette_triage(&mut self, committed: &[ItemId]) {
        self.inbox.retain(|item| !committed.contains(&item.id));
        self.inbox_selection = self
            .inbox_selection
            .filter(|selected| !committed.contains(selected));
        let Some(pending) = self.palette_triage.as_mut() else {
            return;
        };
        pending.batch.retain(|id| !committed.contains(id));
        pending.selection = pending
            .selection
            .filter(|selected| !committed.contains(selected));
        let palette = &mut pending.palette;
        palette.rows.retain(|row| !committed.contains(&row.item_id));
        if palette
            .selected
            .is_some_and(|selected| committed.contains(&selected))
        {
            palette.selected = palette.rows.first().map(|row| row.item_id);
        }
    }

    pub(super) fn restore_palette_batch(&mut self, pending: &PaletteTriage) {
        self.inbox_batch.clone_from(&pending.batch);
        self.prune_inbox_batch();
        self.inbox_selection = pending
            .selection
            .filter(|id| self.inbox.iter().any(|item| item.id == *id));
    }

    /// Mark the selected palette result done and drop its row.
    ///
    /// # Errors
    ///
    /// Returns the completion or refresh error; the palette stays open.
    pub fn complete_search_selected(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        if !self.palette.open {
            return Ok(());
        }
        let Some(id) = self.palette.selected else {
            self.palette.notice = Some("Select a search result to complete.".to_owned());
            return Ok(());
        };
        if !self.begin_item_action(id) {
            return Ok(());
        }
        let old_index = self.bench_index(id);
        let write = self.close_reader_for_palette_item(id, now);
        let result = background::complete(service, id, write, &self.moment, now);
        self.finish_item_action(id);
        match result {
            Ok(refresh) => {
                self.apply_complete(refresh, old_index);
                self.remove_search_result(id);
                Ok(())
            }
            Err(error) => {
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Drop one row from the palette and select its successor.
    pub fn remove_search_result(&mut self, id: ItemId) {
        let Some(index) = self.palette.rows.iter().position(|row| row.item_id == id) else {
            return;
        };
        self.palette.rows.remove(index);
        if self.palette.selected == Some(id) {
            self.palette.selected = self
                .palette
                .rows
                .get(index)
                .or_else(|| {
                    index
                        .checked_sub(1)
                        .and_then(|previous| self.palette.rows.get(previous))
                })
                .map(|row| row.item_id);
        }
        self.palette.completed = self.palette.rows.is_empty();
    }
}
