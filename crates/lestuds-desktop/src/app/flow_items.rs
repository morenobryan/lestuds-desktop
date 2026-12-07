//! The item flows: capture, extract, open, detail entry, complete, snooze, move,
//! focus, triage and batch triage.
//!
//! Each flow ports one GPUI `*_async` handler as "prepare on the core thread, hand
//! the blocking part to the worker pool as a [`Job`], apply the result with the same
//! controller calls in its [`Done`]". The controller's tickets still decide which
//! result wins, so a stale `Done` is harmless.

use lestuds_core::{ItemId, Medium, Place, SectionId};
use lestuds_store::MoveDirection;
use time::OffsetDateTime;

use super::command::{Command, FieldId};
use super::{AppState, Done, Job, JobLabel, Output};
use crate::background::{self, UndoAction};
use crate::controller::View;
use crate::service::DesktopService;
use crate::{MAX_EXTRACTION_JOBS, SNOOZE_WINDOW};

/// Where a freshly opened reader should scroll to, handed to the front end once.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Restore {
    /// The article that was opened.
    pub item: ItemId,
    /// Stored reading progress, 0 to 1.
    pub fraction: f64,
    /// Increases on every open, so the front end can tell a new restore from an old one.
    pub token: u64,
}

impl AppState {
    /// The pending scroll restore, if an article was just opened.
    #[must_use]
    pub const fn restore(&self) -> Option<Restore> {
        self.restore
    }

    pub(super) const fn set_restore(&mut self, item: ItemId, fraction: f64) {
        self.restore_token = self.restore_token.wrapping_add(1);
        self.restore = Some(Restore {
            item,
            fraction,
            token: self.restore_token,
        });
    }

    fn on_bench(&self, id: ItemId) -> bool {
        self.controller.bench_position(id).is_some()
    }

    /// Route the item intents; anything else is another flow's and does nothing here.
    #[allow(clippy::too_many_lines)]
    pub(super) fn item_command(&mut self, command: Command, now: OffsetDateTime) -> Output {
        match command {
            Command::ToggleSearch => {
                self.controller.toggle_search();
                Output::changed()
            }
            Command::BeginEdit {
                field: FieldId::Detail { field },
            } => {
                self.controller.detail_begin_edit(field.into());
                Output::changed()
            }
            Command::SetText {
                field: FieldId::Detail { field },
                text,
            } => {
                self.text.record_sent(FieldId::Detail { field }, &text);
                self.controller.set_detail_input(field.into(), &text);
                Output::changed()
            }
            Command::Submit {
                field: FieldId::Url,
            } => self.submit_url(now),
            Command::Submit {
                field: FieldId::Detail { .. },
            } => self.key_if_detail_active("enter", now),
            Command::CancelEdit {
                field: FieldId::Url,
            } => self.key_in_url_edit("escape", now),
            Command::CancelEdit {
                field: FieldId::Detail { .. },
            } => self.key_if_detail_active("escape", now),
            Command::SetCaptureMedium { medium } => {
                self.controller.set_capture_medium(medium);
                Output::changed()
            }
            command if super::flow_lanes::is_lane_command(&command) => {
                self.lane_command(command, now)
            }
            command if is_new_lane_field(&command) => self.new_lane_command(command, now),
            Command::Capture => self.capture(now),
            Command::Extract => self.extract(now),
            Command::SelectBench { id } => {
                self.controller.select_bench(id);
                Output::changed()
            }
            Command::OpenItem { id } => self.on_bench_row(id, |state| state.open_selected(now)),
            Command::CompleteItem { id } => self.on_bench_row(id, |state| state.complete(now)),
            Command::SnoozeItem { id } => self.on_bench_row(id, |state| state.snooze(now)),
            Command::MoveItem { id, direction } => {
                self.on_bench_row(id, |state| state.move_selected(direction.into(), now))
            }
            Command::SetItemLane { id, section } => {
                self.retag_item(id, background::Retag::Lane(section), now)
            }
            Command::SetItemMedium { id, medium } => {
                self.retag_item(id, background::Retag::Medium(medium), now)
            }
            Command::CompleteOpen => self.complete(now),
            Command::DeleteItem { id } => self.delete_item_command(id, now),
            Command::SetMinutes { minutes } => {
                self.controller.set_minutes_manual(minutes);
                self.refreshed(now)
            }
            Command::SetPlace { place } => {
                self.controller.set_place(Place::from(place));
                self.refreshed(now)
            }
            Command::SetLane { section } => {
                self.controller.set_section(section);
                self.refreshed(now)
            }
            Command::CycleLane => {
                self.controller.cycle_section();
                self.refreshed(now)
            }
            Command::ToggleFocus => self.toggle_focus(now),
            Command::RetryExtraction { id } => self.retry_extraction(id, now),
            Command::OpenInboxLink { id } => self.open_inbox_link(id),
            Command::SelectInbox { id } => {
                self.controller.select_inbox(id);
                Output::changed()
            }
            Command::ToggleBatch { id } => {
                self.controller.toggle_batch(id);
                Output::changed()
            }
            Command::TriageItem { id, section } => self.triage_item(id, section, now),
            Command::TriageBatch { section } => self.triage_batch_by_name(&section, now),
            Command::OpenLanePicker => {
                // The bar's button can outlive the screen or race the key; opening
                // twice would drop the single-row bookkeeping and bump the generation.
                if self.controller.view() == crate::controller::View::Inbox
                    && !self.controller.lane_picker_open()
                {
                    self.controller.open_lane_picker_for_key();
                }
                Output::changed()
            }
            Command::ClearBatch => {
                self.controller.clear_inbox_batch();
                Output::changed()
            }
            Command::CloseLanePicker => {
                self.controller.close_lane_picker();
                Output::changed()
            }
            Command::ToggleSectionFocus { section } => self.toggle_section_focus(section, now),
            other => self.reader_command(other, now),
        }
    }

    /// Select the row a pointer intent names, then run `flow`; a vanished id is inert.
    fn on_bench_row(&mut self, id: ItemId, flow: impl FnOnce(&mut Self) -> Output) -> Output {
        if !self.on_bench(id) {
            return Output::default();
        }
        self.controller.select_bench(id);
        let mut output = flow(self);
        output.changed = true;
        output
    }

    fn refreshed(&mut self, now: OffsetDateTime) -> Output {
        let mut output = Output::changed();
        output.jobs.push(self.refresh_job(now));
        output
    }

    /// Enter in the URL field: the controller decides between capture and cancel.
    fn submit_url(&mut self, now: OffsetDateTime) -> Output {
        self.key_in_url_edit("enter", now)
    }

    fn key_in_url_edit(&mut self, key: &str, now: OffsetDateTime) -> Output {
        let action = self.controller.handle_key(
            key,
            true,
            crate::controller::KeyModifiers::default(),
            false,
        );
        super::keys::dispatch(self, action, now)
    }

    /// Enter or Escape in a detail field; nothing when no field is active, so the
    /// key can never fall through to a bench shortcut.
    fn key_if_detail_active(&mut self, key: &str, now: OffsetDateTime) -> Output {
        if self.controller.detail_active().is_none() {
            return Output::default();
        }
        let action = self.controller.handle_key(
            key,
            false,
            crate::controller::KeyModifiers::default(),
            false,
        );
        super::keys::dispatch(self, action, now)
    }

    /// The lane picker's new-lane field: focus, text, Return files, Escape closes.
    fn new_lane_command(&mut self, command: Command, now: OffsetDateTime) -> Output {
        match command {
            Command::BeginEdit { .. } => self.controller.begin_new_lane_edit(),
            Command::SetText { text, .. } => {
                self.text.record_sent(FieldId::NewLane, &text);
                self.controller.set_new_lane_input(&text);
            }
            Command::Submit { .. } => return self.triage_batch_into_new_lane(now),
            Command::CancelEdit { .. } => self.controller.close_lane_picker(),
            _ => return Output::default(),
        }
        Output::changed()
    }

    /// `capture_async`: capture the URL field, then extract after the commit.
    pub(super) fn capture(&mut self, now: OffsetDateTime) -> Output {
        let url = self.controller.url_input().trim().to_owned();
        if url.is_empty() {
            self.controller.cancel_url_edit();
            return Output::changed();
        }
        if !self.controller.begin_capture() {
            return Output::changed();
        }
        let generation = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let medium = self.controller.capture_medium();
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::Capture, move || {
            let result = DesktopService::open(&home)
                .and_then(|service| background::capture(&service, &url, medium, &moment, now));
            Done::new(JobLabel::Capture, move |state, now| match result {
                Ok((outcome, refresh)) => {
                    state
                        .controller
                        .apply_capture_commit(generation, outcome, refresh);
                    state.rearm_notice();
                    let mut output = Output::changed();
                    output.jobs.push(state.extract_job(now));
                    output
                }
                Err(error) => {
                    state.controller.fail_capture(generation, &error);
                    Output::changed()
                }
            })
        }));
        output
    }

    /// Retry one inbox row's extraction: re-queue it and run a pass.
    fn retry_extraction(&mut self, id: ItemId, now: OffsetDateTime) -> Output {
        if !self.controller.inbox_row_needs_recovery(id) {
            return Output::default();
        }
        let generation = self.controller.begin_extraction();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let gate = self.controller.extraction_gate();
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::Extract, move || {
            let result = DesktopService::open(&home).map(|service| {
                background::retry_extraction_and_refresh_gated(
                    &service,
                    id,
                    &moment,
                    now,
                    MAX_EXTRACTION_JOBS,
                    &gate,
                )
            });
            Done::new(JobLabel::Extract, move |state, _| {
                match result {
                    Ok((report, refresh)) => {
                        state
                            .controller
                            .apply_extraction_result(generation, &report, refresh);
                    }
                    Err(error) => {
                        state.controller.report_extraction_error(generation, &error);
                    }
                }
                Output::changed()
            })
        }));
        output
    }

    /// Open one inbox row's link in the default browser.
    fn open_inbox_link(&mut self, id: ItemId) -> Output {
        let mut output = Output::changed();
        if let Some(url) = self.controller.inbox_link_target(id) {
            output.effects.push(super::Effect::OpenUrl { url });
        }
        output
    }

    /// `extract_async`.
    pub(super) fn extract(&mut self, now: OffsetDateTime) -> Output {
        let mut output = Output::changed();
        output.jobs.push(self.extract_job(now));
        output
    }

    fn extract_job(&mut self, now: OffsetDateTime) -> Job {
        let generation = self.controller.begin_extraction();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let gate = self.controller.extraction_gate();
        Job::new(JobLabel::Extract, move || {
            let result = DesktopService::open(&home).map(|service| {
                background::extract_and_refresh_gated(
                    &service,
                    &moment,
                    now,
                    MAX_EXTRACTION_JOBS,
                    &gate,
                )
            });
            Done::new(JobLabel::Extract, move |state, _| {
                match result {
                    Ok((report, refresh)) => {
                        state
                            .controller
                            .apply_extraction_result(generation, &report, refresh);
                    }
                    Err(error) => {
                        state.controller.report_extraction_error(generation, &error);
                    }
                }
                Output::changed()
            })
        })
    }

    /// `triage_async`: file one inbox item into the named lane.
    fn triage_item(&mut self, id: ItemId, section: String, now: OffsetDateTime) -> Output {
        let Some(estimate) = self
            .controller
            .inbox()
            .iter()
            .find(|item| item.id == id)
            .map(|item| item.est_minutes)
        else {
            return Output::default();
        };
        if !self.controller.palette_triage_pointer_allowed() {
            return Output::default();
        }
        if !self.controller.begin_item_action(id) {
            return Output::default();
        }
        let generation = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let settings = self.hosted.settings().cloned();
        let mut output = Output::changed();
        output
            .jobs
            .push(Job::with_runtime(JobLabel::Triage, move |runtime| {
                let result = DesktopService::open(&home).and_then(|service| {
                    background::triage_undoable(&service, id, &section, estimate, &moment, now)
                });
                let result = result.map(|(section, refresh, undo)| {
                    if let Some(settings) = settings {
                        // Remembering the default is best effort, as in the shell.
                        let _ = runtime.block_on(settings.remember_default_section(section.id));
                    }
                    (refresh, undo)
                });
                Done::new(JobLabel::Triage, move |state, _| {
                    match result {
                        Ok((refresh, undo)) => {
                            if state
                                .controller
                                .apply_triage_commit(generation, refresh, id)
                            {
                                state.offer_undo(Some(undo));
                            }
                        }
                        Err(error) => {
                            state.controller.report_error_generation(generation, &error);
                        }
                    }
                    state.controller.finish_item_action(id);
                    Output::changed()
                })
            }));
        output
    }

    /// The pointer path of batch triage: the lane picker names the lane.
    fn triage_batch_by_name(&mut self, name: &str, now: OffsetDateTime) -> Output {
        let Some(section) = self
            .controller
            .sections()
            .iter()
            .find(|candidate| candidate.name == name)
            .map(|candidate| candidate.id)
        else {
            return Output::default();
        };
        if !self.controller.palette_triage_pointer_allowed() {
            return Output::default();
        }
        self.triage_batch(section, true, now)
    }

    /// `triage_batch_async`.
    pub(super) fn triage_batch(
        &mut self,
        section: SectionId,
        from_pointer: bool,
        now: OffsetDateTime,
    ) -> Output {
        if !self.controller.require_inbox_batch() {
            self.controller.fail_palette_triage(None, &[]);
            return Output::changed();
        }
        let ids = self.controller.inbox_batch_ids();
        let Some(name) = self
            .controller
            .sections()
            .iter()
            .find(|candidate| candidate.id == section)
            .map(|candidate| candidate.name.clone())
        else {
            self.controller.fail_palette_triage(None, &ids);
            return Output::changed();
        };
        if !self
            .controller
            .prepare_triage_batch_submit(section, from_pointer)
        {
            return Output::changed();
        }
        self.triage_many_job(ids, name, now)
    }

    /// File the batch into the lane typed in the picker, creating it when no lane of
    /// that name (ignoring case) exists. The store resolves the name in the same
    /// transaction as the filing, so a failed write leaves no empty lane behind.
    fn triage_batch_into_new_lane(&mut self, now: OffsetDateTime) -> Output {
        let Some(name) = self.controller.commit_new_lane() else {
            return Output::changed();
        };
        let ids = self.controller.inbox_batch_ids();
        self.triage_many_job(ids, name, now)
    }

    /// `triage_batch_async`'s write: file `ids` into the lane named `name`.
    fn triage_many_job(&mut self, ids: Vec<ItemId>, name: String, now: OffsetDateTime) -> Output {
        let committed = ids.clone();
        let requested_selection = self.controller.selected_inbox_id();
        let request_picker_generation = self.controller.lane_picker_generation();
        let old_index = requested_selection.and_then(|id| {
            self.controller
                .inbox()
                .iter()
                .position(|item| item.id == id)
        });
        let generation = self.controller.begin_action();
        self.controller.note_palette_triage_ticket(generation);
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let settings = self.hosted.settings().cloned();
        let mut output = Output::changed();
        output
            .jobs
            .push(Job::with_runtime(JobLabel::TriageMany, move |runtime| {
                let result = DesktopService::open(&home).and_then(|service| {
                    runtime.block_on(background::triage_many_filed(
                        &service,
                        &ids,
                        &name,
                        None,
                        settings.as_ref(),
                        &moment,
                        now,
                    ))
                });
                Done::new(JobLabel::TriageMany, move |state, now| {
                    let mut output = Output::changed();
                    match result {
                        Ok((filed, section, refresh)) => {
                            let applied = state.controller.apply_triage_many_commit(
                                generation,
                                refresh,
                                &committed,
                                requested_selection,
                                old_index,
                                request_picker_generation,
                            );
                            if applied {
                                state.offer_undo(Some(UndoAction::File {
                                    lane: section.name,
                                    filed,
                                }));
                            } else {
                                // The write landed but a newer action superseded this
                                // snapshot; reload the normal collections.
                                output.jobs.push(state.refresh_job(now));
                            }
                        }
                        Err(error) => {
                            state
                                .controller
                                .fail_palette_triage(Some(generation), &committed);
                            state.controller.report_error_generation(generation, &error);
                        }
                    }
                    output
                })
            }));
        output
    }

    /// `toggle_focus_async`.
    pub(super) fn toggle_focus(&mut self, now: OffsetDateTime) -> Output {
        let Some(target) = self.controller.require_focus_target() else {
            return Output::changed();
        };
        let Some(next) = self.controller.focus_toggle_request(target) else {
            return Output::default();
        };
        self.spawn_focus(next.value(), now)
    }

    /// The Settings lane star: the same request/commit path as the `f` key.
    fn toggle_section_focus(&mut self, section: SectionId, now: OffsetDateTime) -> Output {
        let Some(next) = self.controller.focus_toggle_request(section) else {
            return Output::default();
        };
        self.spawn_focus(next.value(), now)
    }

    fn spawn_focus(&mut self, next: Option<SectionId>, now: OffsetDateTime) -> Output {
        let generation = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::SetFocus, move || {
            let result = DesktopService::open(&home)
                .and_then(|service| background::set_focus(&service, next, &moment, now));
            Done::new(JobLabel::SetFocus, move |state, now| match result {
                Ok(refresh) => {
                    // A press made while this write was in flight re-spawns from
                    // the committed snapshot.
                    state
                        .controller
                        .apply_focus_commit(generation, refresh, next)
                        .map_or_else(Output::changed, |queued| {
                            state.spawn_focus(queued.value(), now)
                        })
                }
                Err(error) => {
                    state
                        .controller
                        .report_focus_error(generation, &error, next);
                    Output::changed()
                }
            })
        }));
        output
    }

    /// `move_selected_async`.
    pub(super) fn move_selected(
        &mut self,
        direction: MoveDirection,
        now: OffsetDateTime,
    ) -> Output {
        let Some(id) = self.controller.selected_bench_id() else {
            return Output::default();
        };
        if self.controller.is_later(id) {
            self.controller
                .set_transient_notice(crate::controller::Controller::LATER_MOVE_NOTICE);
            self.rearm_notice();
            return Output::changed();
        }
        let generation = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::Move, move || {
            let result = DesktopService::open(&home)
                .and_then(|service| background::move_item(&service, id, direction, &moment, now));
            Done::new(JobLabel::Move, move |state, _| {
                match result {
                    Ok((outcome, refresh)) => {
                        state.controller.apply_move_commit(
                            generation,
                            refresh,
                            id,
                            outcome,
                            Some(id),
                        );
                    }
                    Err(error) => {
                        state.controller.report_move_error(generation, &error);
                    }
                }
                Output::changed()
            })
        }));
        output
    }

    /// Change one row's lane or kind on a worker, then confirm in a notice.
    fn retag_item(&mut self, id: ItemId, change: background::Retag, now: OffsetDateTime) -> Output {
        let known = self.controller.bench_position(id).is_some()
            || self.controller.inbox().iter().any(|item| item.id == id);
        if !known {
            return Output::default();
        }
        let notice = match change {
            background::Retag::Lane(section) => {
                let Some(name) = self
                    .controller
                    .sections()
                    .iter()
                    .find(|lane| lane.id == section)
                    .map(|lane| lane.name.clone())
                else {
                    return Output::default();
                };
                format!("Moved to {name}")
            }
            background::Retag::Medium(medium) => {
                let label = crate::medium_label(medium);
                let article = if medium == Medium::Article { "an" } else { "a" };
                format!("Now {article} {label}")
            }
        };
        let ticket = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::Retag, move || {
            let result = DesktopService::open(&home)
                .and_then(|service| background::retag_item(&service, id, change, &moment, now));
            Done::new(JobLabel::Retag, move |state, now| {
                let mut output = Output::changed();
                match result {
                    Ok((changed, refresh)) => {
                        let text = changed.then_some(notice.as_str());
                        if state.controller.apply_retag_commit(ticket, refresh, text) {
                            if changed {
                                state.rearm_notice();
                            }
                        } else {
                            output.jobs.push(state.refresh_job(now));
                        }
                        if changed
                            && matches!(
                                change,
                                background::Retag::Medium(Medium::Article | Medium::Paper)
                            )
                        {
                            output.jobs.push(state.extract_job(now));
                        }
                    }
                    Err(error) => {
                        if state.controller.report_retag_error(ticket, &error) {
                            state.rearm_notice();
                        }
                    }
                }
                output
            })
        }));
        output
    }

    /// `open_async`: an article opens the reader, anything else its detail screen.
    pub(super) fn open_selected(&mut self, now: OffsetDateTime) -> Output {
        let Some(id) = self.controller.selected_bench_id() else {
            return Output::default();
        };
        let medium = self.controller.bench().row(id).map(|row| row.medium);
        if medium.is_some_and(|medium| medium != Medium::Article) {
            return self.open_detail(id, now);
        }
        if !self.controller.begin_item_action(id) {
            return Output::default();
        }
        let generation = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::Open, move || {
            let result = DesktopService::open(&home)
                .and_then(|service| background::open(&service, id, &moment, now));
            Done::new(JobLabel::Open, move |state, _| {
                match result {
                    Ok((snapshot, refresh)) => {
                        let open_id = snapshot.item.id;
                        let progress = snapshot.progress;
                        if state
                            .controller
                            .apply_open_commit(generation, snapshot, refresh)
                        {
                            state.set_restore(open_id, progress);
                        }
                    }
                    Err(error) => {
                        state.controller.report_error_generation(generation, &error);
                    }
                }
                state.controller.finish_item_action(id);
                Output::changed()
            })
        }));
        output
    }

    /// `open_detail_async`.
    pub(super) fn open_detail(&mut self, id: ItemId, now: OffsetDateTime) -> Output {
        if !self.controller.begin_item_action(id) {
            return Output::default();
        }
        let generation = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::OpenDetail, move || {
            let result = DesktopService::open(&home)
                .and_then(|service| background::detail(&service, id, &moment, now));
            Done::new(JobLabel::OpenDetail, move |state, _| {
                match result {
                    Ok((snapshot, refresh)) => {
                        state
                            .controller
                            .apply_detail_commit(generation, snapshot, refresh);
                        state.restore = None;
                    }
                    Err(error) => {
                        state.controller.report_error_generation(generation, &error);
                    }
                }
                state.controller.finish_item_action(id);
                Output::changed()
            })
        }));
        output
    }

    /// `complete_async`: complete the selected bench, reader or detail item.
    pub(super) fn complete(&mut self, now: OffsetDateTime) -> Output {
        let view = self.controller.view();
        if matches!(view, View::Inbox) {
            return Output::default();
        }
        let Some(id) = self.controller.selected_id() else {
            return Output::default();
        };
        if !self.controller.begin_item_action(id) {
            return Output::default();
        }
        let generation = self.controller.begin_action();
        let old_index = self.controller.bench_position(id);
        // The reader's final progress rides along with the completion write.
        let write = if view == View::Reader {
            self.controller.begin_close_reader(now)
        } else {
            None
        };
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::Complete, move || {
            let result = DesktopService::open(&home).and_then(|service| {
                background::complete_undoable(&service, id, write, &moment, now)
            });
            Done::new(JobLabel::Complete, move |state, _| {
                match result {
                    Ok((refresh, undo)) => {
                        if state
                            .controller
                            .apply_complete_commit(generation, refresh, old_index)
                        {
                            if view == View::Detail {
                                state.controller.close_detail();
                            }
                            state.restore = None;
                            state.offer_undo(undo);
                        }
                    }
                    Err(error) => {
                        state.controller.report_error_generation(generation, &error);
                    }
                }
                state.controller.finish_item_action(id);
                Output::changed()
            })
        }));
        output
    }

    /// `snooze_async`.
    pub(super) fn snooze(&mut self, now: OffsetDateTime) -> Output {
        let view = self.controller.view();
        if matches!(view, View::Inbox) {
            return Output::default();
        }
        let Some(id) = self.controller.selected_id() else {
            return Output::default();
        };
        if !self.controller.begin_item_action(id) {
            return Output::default();
        }
        let generation = self.controller.begin_action();
        let old_index = self.controller.bench_position(id);
        let until = now + SNOOZE_WINDOW;
        let write = if view == View::Reader {
            self.controller.begin_close_reader(now)
        } else {
            None
        };
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::Snooze, move || {
            let result = DesktopService::open(&home).and_then(|service| {
                background::snooze_undoable(&service, id, until, write, &moment, now)
            });
            Done::new(JobLabel::Snooze, move |state, _| {
                match result {
                    Ok((refresh, undo)) => {
                        if state
                            .controller
                            .apply_snooze_commit(generation, refresh, old_index)
                        {
                            state.restore = None;
                            state.offer_undo(undo);
                        }
                    }
                    Err(error) => {
                        state.controller.report_error_generation(generation, &error);
                    }
                }
                state.controller.finish_item_action(id);
                Output::changed()
            })
        }));
        output
    }
}

/// Whether `command` edits the lane picker's new-lane field.
const fn is_new_lane_field(command: &Command) -> bool {
    matches!(
        command,
        Command::BeginEdit {
            field: FieldId::NewLane
        } | Command::SetText {
            field: FieldId::NewLane,
            ..
        } | Command::Submit {
            field: FieldId::NewLane
        } | Command::CancelEdit {
            field: FieldId::NewLane
        }
    )
}
