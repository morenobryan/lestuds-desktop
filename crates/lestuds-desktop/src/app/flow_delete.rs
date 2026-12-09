//! Delete an item for good, behind a two-step confirmation, with ⌘Z undo.
//!
//! The first request (⌫, ⌘⌫ in the palette, or the row's `Delete…` button) only
//! arms the confirmation; a second for the same item deletes it. The arm lives
//! exactly as long as the same item stays the one in front of the user: any other
//! key, a changed selection, another screen or a closed palette disarms it.
//!
//! The delete itself is a background job like Mark done: one store transaction
//! removes the item and returns a snapshot, which becomes the undo offered in the
//! sticky "Deleted" notice. Once that notice expires the delete is permanent.

use lestuds_core::ItemId;
use time::{Duration, OffsetDateTime};

use super::view::DeleteControl;
use super::{AppState, Done, Job, JobLabel, Output};
use crate::background;
use crate::controller::View;
use crate::service::DesktopService;

/// The button before it is armed.
const DELETE_LABEL: &str = "Delete…";
/// The button once armed.
const CONFIRM_LABEL: &str = "Confirm delete";
/// The confirmation line for the ⌫ screens.
const CONFIRM_LINE: &str = "Press ⌫ again to delete for good. ⌘Z undoes it for a few seconds.";
/// The confirmation line in the palette, where ⌫ edits the query.
const CONFIRM_LINE_PALETTE: &str =
    "Press ⌘⌫ again to delete for good. ⌘Z undoes it for a few seconds.";

/// How long a confirmation must have been armed before it is accepted. A fast
/// double-click would otherwise arm and delete in one gesture.
const CONFIRM_DELAY: Duration = Duration::milliseconds(300);

/// Where the item being deleted is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteScope {
    /// A row on the Inbox.
    Inbox,
    /// The open article.
    Reader,
    /// The open non-article item.
    Detail,
    /// The selected ⌘K result.
    Palette,
}

/// The item whose delete is waiting for its second press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeleteArm {
    id: ItemId,
    scope: DeleteScope,
    /// The event time of the arming press, which the confirm is measured from.
    armed_at: OffsetDateTime,
}

impl DeleteArm {
    fn names(&self, scope: DeleteScope, id: ItemId) -> bool {
        self.id == id && self.scope == scope
    }
}

impl AppState {
    /// The item the delete key or button names on the current screen.
    fn delete_target(&self) -> Option<(DeleteScope, ItemId)> {
        let controller = &self.controller;
        if controller.search_palette_open() {
            return controller
                .search_palette()
                .selected
                .map(|id| (DeleteScope::Palette, id));
        }
        match controller.view() {
            View::Inbox => controller
                .selected_inbox_id()
                .map(|id| (DeleteScope::Inbox, id)),
            View::Reader => controller.reader_id().map(|id| (DeleteScope::Reader, id)),
            View::Detail => controller.detail_item().map(|id| (DeleteScope::Detail, id)),
            View::Bench | View::Library | View::Review | View::Settings => None,
        }
    }

    /// Whether the armed confirmation still belongs to what is in front of the user.
    pub(super) fn delete_arm_is_current(&self) -> bool {
        self.delete_arm
            .is_none_or(|arm| self.delete_target() == Some((arm.scope, arm.id)))
    }

    /// Drop the confirmation, if any. Returns whether one was armed.
    pub(super) const fn disarm_delete(&mut self) -> bool {
        self.delete_arm.take().is_some()
    }

    /// `Command::DeleteItem`: a row or header button. A click on an unselected
    /// Inbox row or palette result selects it first, as the other row actions do.
    pub(super) fn delete_item_command(&mut self, id: ItemId, now: OffsetDateTime) -> Output {
        if self.controller.search_palette_open() {
            self.controller.search_select(id);
        } else if self.controller.view() == View::Inbox {
            self.controller.select_inbox(id);
        }
        match self.delete_target() {
            Some((scope, target)) if target == id => self.delete_request(scope, id, now),
            _ => Output::default(),
        }
    }

    /// `KeyAction::DeleteSelected`: ⌫ on the screen, ⌘⌫ in the palette.
    pub(super) fn delete_selected(&mut self, now: OffsetDateTime) -> Output {
        match self.delete_target() {
            Some((scope, id)) => self.delete_request(scope, id, now),
            None => Output::default(),
        }
    }

    /// Arm on the first request for an item, delete on the second.
    fn delete_request(&mut self, scope: DeleteScope, id: ItemId, now: OffsetDateTime) -> Output {
        if self.controller.item_action_in_flight(id) {
            return Output::default();
        }
        match self.delete_arm {
            Some(arm) if arm.names(scope, id) => {
                let elapsed = now - arm.armed_at;
                if elapsed.is_negative() {
                    // The wall clock stepped back since arming, so the elapsed time
                    // is meaningless. Re-arm from the new time: the next deliberate
                    // press confirms and a double-click still cannot.
                    self.delete_arm = Some(DeleteArm {
                        armed_at: now,
                        ..arm
                    });
                    return Output::default();
                }
                // Too soon after arming is a double-click or a bounce: stay armed.
                if elapsed < CONFIRM_DELAY {
                    return Output::default();
                }
                self.delete_arm = None;
                self.delete_now(scope, id, now)
            }
            _ => {
                self.delete_arm = Some(DeleteArm {
                    id,
                    scope,
                    armed_at: now,
                });
                Output::changed()
            }
        }
    }

    fn delete_now(&mut self, scope: DeleteScope, id: ItemId, now: OffsetDateTime) -> Output {
        if !self.controller.begin_item_action(id) {
            return Output::default();
        }
        let generation = self.controller.begin_action();
        let old_bench_index = (self.controller.selected_bench_id() == Some(id))
            .then(|| self.controller.bench_position(id))
            .flatten();
        let old_inbox_index = (self.controller.selected_inbox_id() == Some(id))
            .then(|| self.controller.inbox_position(id))
            .flatten();
        // Leave the screen showing the item now. Its reading progress is dropped, not
        // written: the row it belongs to is about to go.
        match scope {
            DeleteScope::Reader => {
                drop(self.controller.begin_close_reader_to(View::Bench, now));
            }
            DeleteScope::Detail => self.controller.close_detail(),
            DeleteScope::Palette => {
                drop(self.controller.close_reader_for_palette_item(id, now));
            }
            DeleteScope::Inbox => {}
        }
        let service_handle = self.controller.service_handle();
        let moment = self.controller.moment();
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::Delete, move || {
            let result = Ok::<DesktopService, crate::service::DesktopError>(service_handle)
                .and_then(|service| background::delete_undoable(&service, id, &moment, now));
            Done::new(JobLabel::Delete, move |state, now| {
                let mut output = Output::changed();
                match result {
                    Ok((refresh, undo)) => {
                        let applied = state.controller.apply_delete_commit(
                            generation,
                            refresh,
                            id,
                            old_bench_index,
                            old_inbox_index,
                        );
                        if scope == DeleteScope::Palette {
                            state.controller.remove_search_result(id);
                        }
                        state.restore = None;
                        // The undo is offered even if a newer action made this
                        // snapshot stale: the delete happened either way.
                        state.offer_undo(undo);
                        if !applied {
                            output.jobs.push(state.refresh_job(now));
                        }
                    }
                    Err(error) => {
                        state.controller.report_error_generation(generation, &error);
                    }
                }
                state.controller.finish_item_action(id);
                output
            })
        }));
        output
    }

    /// The delete button and confirmation line for `id` on `scope`, with the label
    /// reading `Confirm delete` while that item is armed.
    pub(super) fn delete_control(&self, scope: DeleteScope, id: ItemId) -> DeleteControl {
        let armed = self.delete_arm.is_some_and(|arm| arm.names(scope, id));
        DeleteControl {
            label: if armed { CONFIRM_LABEL } else { DELETE_LABEL }.to_owned(),
            armed,
            confirm_line: armed.then(|| {
                if scope == DeleteScope::Palette {
                    CONFIRM_LINE_PALETTE
                } else {
                    CONFIRM_LINE
                }
                .to_owned()
            }),
        }
    }
}
