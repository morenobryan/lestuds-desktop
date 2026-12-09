//! Service flows: review decisions and run polling, settings, section commands,
//! token copy, backup, calendar, pairing, links and detail writes.
//!
//! Each flow ports one `Shell` method of the GPUI binary. The reducer prepares
//! the work on the core thread (tickets, flags, validation), hands the blocking
//! part to the worker pool as a [`Job`], and applies the result in the [`Done`]
//! closure with the same controller calls, so the same tickets and ordering
//! rules decide which result wins.

use std::future::Future;
use std::sync::Arc;

use lestuds_core::{ItemId, Moment};
use lestuds_store::{RunId, RunKind};
use time::OffsetDateTime;

use super::command::{Command, FieldId, ReviewTarget};
use super::view_state::Effect;
use super::{runtime, AppState, Done, Job, JobLabel, Output, Tick, Timer};
use crate::background;
use crate::calendar::CalendarSave;
use crate::controller::{DetailWrite, ReviewTab, ReviewTicket, RunNotice, RunUpdate};
use crate::service::{DesktopError, DesktopService, DetailSnapshot};
use crate::settings::{
    command_kind_label, CommandField, CommandSave, PortKeyAction, SettingsAction, SettingsError,
    SettingsService, SettingsState,
};
use crate::{CalendarTrigger, Refresh};

/// Opens a validated `http`/`https` URL outside the app.
///
/// Injected through [`super::AppDeps`] so tests never spawn a process.
pub type Opener = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// The production opener: the macOS `open` command, waited on so the child is reaped.
#[must_use]
pub fn system_opener() -> Opener {
    Arc::new(|url: &str| {
        std::process::Command::new("open")
            .arg(url)
            .status()
            .map_err(|error| error.to_string())
            .and_then(|status| {
                if status.success() {
                    Ok(())
                } else {
                    Err(format!("open exited with {status}"))
                }
            })
    })
}

const SETTINGS_UNAVAILABLE: &str = "settings are unavailable";

/// Shown when remembering the dismissed Bench tip fails.
const BENCH_GUIDE_SAVE_FAILED: &str = "Couldn't save that. The tip will show again next time.";

impl AppState {
    /// Route the intents that belong to the service flows.
    pub(super) fn handle_service_command(
        &mut self,
        command: Command,
        now: OffsetDateTime,
    ) -> Output {
        match command {
            Command::ReviewTab { tab } => {
                self.controller.set_review_tab(tab);
                Output::changed()
            }
            Command::ReviewSection { section } => {
                self.controller.set_review_section(section);
                Output::changed()
            }
            Command::SelectReview { target } => {
                self.select_review_target(target);
                Output::changed()
            }
            Command::ReviewTrigger { kind } => self.review_trigger(kind.into()),
            Command::ReviewAccept { target } => {
                self.select_review_target(target);
                let ticket = self.controller.prepare_review_accept();
                self.review_decision_job(ticket, now)
            }
            Command::ReviewReject { target } => {
                self.select_review_target(target);
                let ticket = self.controller.prepare_review_reject();
                self.review_decision_job(ticket, now)
            }
            Command::BeginEdit { field } => self.begin_settings_edit(field),
            Command::SetText { field, text } => self.set_settings_text(field, &text),
            Command::Submit { field } => self.submit_settings_field(field),
            Command::CancelEdit { field } => self.cancel_settings_edit(field),
            Command::RequestRotate => {
                self.settings_ui.request_rotate();
                Output::changed()
            }
            Command::CancelRotate => {
                self.settings_ui.cancel_rotate();
                Output::changed()
            }
            Command::ConfirmRotate => {
                let notice = crate::settings::rotate_success_notice(self.hosted.addr().is_some());
                self.settings_action(
                    SettingsAction::Rotate,
                    Some(notice),
                    |settings| async move { settings.rotate_token(true).await },
                )
            }
            Command::RemoveOrigin { origin } => {
                let Some(origin) = self.settings_ui.remove_origin_target(&origin) else {
                    return Output::default();
                };
                let notice =
                    crate::settings::remove_origin_success_notice(self.hosted.addr().is_some());
                self.settings_action(
                    SettingsAction::RemoveOrigin,
                    Some(notice),
                    move |settings| async move { settings.remove_origin(&origin).await },
                )
            }
            Command::ToggleAutoFile => {
                let Some(enabled) = self.settings_ui.auto_file_target() else {
                    return Output::default();
                };
                let notice = if enabled {
                    "Auto-file enabled for new captures."
                } else {
                    "New captures will land in the inbox."
                };
                self.settings_action(
                    SettingsAction::AutoFile,
                    Some(notice),
                    move |settings| async move { settings.set_auto_file(enabled).await },
                )
            }
            other => self.handle_platform_command(other, now),
        }
    }

    /// Token copy, calendar, backup, pairing, links and detail writes.
    fn handle_platform_command(&mut self, command: Command, now: OffsetDateTime) -> Output {
        match command {
            Command::CopyToken => self.copy_token(),
            Command::ToggleCalendar => self.toggle_calendar(now),
            Command::SaveCommand { field } => self.save_command_request(field),
            Command::ClearCommand { field } => {
                field.command_field().map_or_else(Output::default, |field| {
                    self.save_command(field, String::new())
                })
            }
            Command::BackupNow => self.backup_now(),
            Command::PairingAllow => self.pairing_allow(now),
            Command::PairingDeny => self.pairing_deny(now),
            Command::WindowActivated => {
                let mut output = Output::default();
                output
                    .jobs
                    .extend(self.calendar_prefill_job(CalendarTrigger::Activation, now));
                output
            }
            Command::OpenLink { url } => self.open_link(&url),
            Command::DetailBack => {
                self.controller.close_detail();
                Output::changed()
            }
            Command::DetailOpenExternal => self.detail_open_external(),
            Command::DetailMarkConsumed => self.detail_mark_consumed(now),
            Command::DetailSave => self.detail_save(now),
            _ => Output::default(),
        }
    }

    // --- review ------------------------------------------------------------

    /// Select the row a pointer intent names, on its own tab.
    fn select_review_target(&mut self, target: ReviewTarget) {
        match target {
            ReviewTarget::Suggestion(id) => {
                if self.controller.review().tab != ReviewTab::Suggestions {
                    self.controller.set_review_tab(ReviewTab::Suggestions);
                }
                self.controller.select_suggestion(id);
            }
            ReviewTarget::Verdict(id) => {
                if self.controller.review().tab != ReviewTab::Verdicts {
                    self.controller.set_review_tab(ReviewTab::Verdicts);
                }
                self.controller.select_verdict(id);
            }
        }
    }

    /// `review_decide_async`: the decision runs on a worker under its ticket.
    pub(super) fn review_decision_job(
        &self,
        ticket: Option<ReviewTicket>,
        now: OffsetDateTime,
    ) -> Output {
        let mut output = Output::changed();
        let Some(ticket) = ticket else {
            return output;
        };
        let service_handle = self.controller.service_handle();
        let moment = self.controller.moment();
        output
            .jobs
            .push(Job::new(JobLabel::ReviewDecision, move || {
                let result = Ok::<DesktopService, crate::service::DesktopError>(service_handle)
                    .and_then(|service| {
                        background::review_decision(&service, ticket.decision, &moment, now)
                    });
                Done::new(JobLabel::ReviewDecision, move |state, _| {
                    state
                        .controller
                        .apply_review_decision_result(ticket, result)
                        .ok();
                    Output::changed()
                })
            }));
        output
    }

    /// `review_trigger_async`: start the run, then poll it with [`Tick::RunPoll`].
    fn review_trigger(&mut self, kind: RunKind) -> Output {
        let Some(section) = self.controller.review_section() else {
            self.controller.report_error(&DesktopError::NoSection);
            return Output::changed();
        };
        let Some(trigger) = self.controller.run_trigger() else {
            self.controller
                .report_error(&DesktopError::RunTriggerUnavailable);
            return Output::changed();
        };
        let section_id = section.id;
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::ReviewTrigger, move || {
            let result = trigger.trigger(kind, section_id);
            Done::new(JobLabel::ReviewTrigger, move |state, now| {
                state
                    .controller
                    .apply_trigger_result(kind, &section, result);
                let run_id = match state.controller.review().run.as_ref() {
                    Some(RunNotice::Running { run_id, .. }) => Some(*run_id),
                    _ => None,
                };
                let mut output = Output::changed();
                if let Some(run_id) = run_id {
                    output.jobs.push(state.refresh_job(now));
                    output.timers.push(Timer {
                        after: runtime::RUN_POLL,
                        tick: Tick::RunPoll {
                            run_id,
                            started: now,
                        },
                    });
                }
                output
            })
        }));
        output
    }

    /// One poll of the running section command.
    ///
    /// The deadline is checked first, as the GPUI loop did. The read itself is a
    /// job, so the store is never touched on the core thread.
    pub(super) fn run_poll(
        &mut self,
        run_id: RunId,
        started: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Output {
        let mut output = Output::changed();
        if now - started >= runtime::RUN_POLL_DEADLINE {
            self.controller.expire_run_notice(run_id);
            output.jobs.push(self.refresh_job(now));
            return output;
        }
        let store = self.controller.store();
        output.jobs.push(Job::new(JobLabel::RunPoll, move || {
            let run = store.get_run(run_id);
            Done::new(JobLabel::RunPoll, move |state, now| {
                let mut output = Output::changed();
                if let Ok(Some(run)) = run {
                    match state.controller.apply_run_update(&run) {
                        RunUpdate::Running => output.timers.push(Timer {
                            after: runtime::RUN_POLL,
                            tick: Tick::RunPoll { run_id, started },
                        }),
                        // A terminal row or a replaced run both need a fresh queue.
                        RunUpdate::Terminal | RunUpdate::Stale => {
                            output.jobs.push(state.refresh_job(now));
                        }
                    }
                } else {
                    // A failed read cannot confirm the run: clear the stale banner
                    // and refresh instead of polling a row that may never appear.
                    state.controller.abandon_run_notice(run_id);
                    output.jobs.push(state.refresh_job(now));
                }
                output
            })
        }));
        output
    }

    // --- settings ----------------------------------------------------------

    /// Queue one async settings call and apply its snapshot with `notice`.
    fn settings_action<F, Fut>(
        &mut self,
        action: SettingsAction,
        notice: Option<&'static str>,
        call: F,
    ) -> Output
    where
        F: FnOnce(SettingsService) -> Fut + Send + 'static,
        Fut: Future<Output = Result<SettingsState, SettingsError>>,
    {
        let Some(settings) = self.hosted.settings().cloned() else {
            self.settings_ui.apply_failure(SETTINGS_UNAVAILABLE);
            return Output::changed();
        };
        let mut output = Output::changed();
        output
            .jobs
            .push(Job::with_runtime(JobLabel::Settings, move |runtime| {
                let result = runtime.block_on(call(settings));
                Done::new(JobLabel::Settings, move |state, _| {
                    state.apply_settings(result, action, notice);
                    Output::changed()
                })
            }));
        output
    }

    fn begin_settings_edit(&mut self, field: FieldId) -> Output {
        self.lanes_ui.end_edits();
        match field {
            FieldId::Port => self.settings_ui.begin_port_edit(),
            FieldId::Command { .. } => {
                if let Some(field) = field.command_field() {
                    self.settings_ui.begin_command_edit(field);
                }
            }
            _ => return Output::default(),
        }
        Output::changed()
    }

    fn set_settings_text(&mut self, field: FieldId, text: &str) -> Output {
        match field {
            FieldId::Port => {
                self.text.record_sent(field, text);
                self.settings_ui.set_port_input(text);
            }
            FieldId::Command { .. } => {
                let Some(command) = field.command_field() else {
                    return Output::default();
                };
                self.text.record_sent(field, text);
                self.settings_ui.section_commands.set_input(command, text);
            }
            _ => return Output::default(),
        }
        Output::changed()
    }

    fn submit_settings_field(&mut self, field: FieldId) -> Output {
        match field {
            FieldId::Port => match self.settings_ui.port_key("enter") {
                PortKeyAction::Save(port) => self.save_port(port),
                PortKeyAction::None | PortKeyAction::Invalid | PortKeyAction::Cancel => {
                    Output::changed()
                }
            },
            FieldId::Command { .. } => self.save_command_request(field),
            _ => Output::default(),
        }
    }

    fn cancel_settings_edit(&mut self, field: FieldId) -> Output {
        match field {
            FieldId::Port => self.settings_ui.cancel_port_edit(),
            FieldId::Command { .. } => self.settings_ui.section_commands.cancel_edit(),
            _ => return Output::default(),
        }
        Output::changed()
    }

    /// `settings_save_port`.
    fn save_port(&mut self, port: u16) -> Output {
        let notice =
            crate::settings::port_saved_notice(port, self.hosted.addr().map(|addr| addr.port()));
        self.settings_action(
            SettingsAction::Port,
            Some(notice),
            move |settings| async move { settings.set_port(port).await },
        )
    }

    /// `settings_copy_token`: the token travels only inside the effect.
    fn copy_token(&mut self) -> Output {
        let Some(settings) = self.hosted.settings().cloned() else {
            self.settings_ui.apply_failure(SETTINGS_UNAVAILABLE);
            return Output::changed();
        };
        let mut output = Output::changed();
        output
            .jobs
            .push(Job::with_runtime(JobLabel::CopyToken, move |runtime| {
                let token = runtime.block_on(async move { settings.token_for_clipboard().await });
                Done::new(JobLabel::CopyToken, move |state, _| {
                    state
                        .settings_ui
                        .apply_copy_success("Token copied to the clipboard.");
                    let mut output = Output::changed();
                    output.effects.push(Effect::CopyText { text: token });
                    output
                })
            }));
        output
    }

    /// `settings_save_command_async`.
    fn save_command_request(&mut self, field: FieldId) -> Output {
        let Some(field) = field.command_field() else {
            return Output::default();
        };
        match self.settings_ui.section_commands.save_request(field) {
            CommandSave::Apply(input) => self.save_command(field, input),
            CommandSave::NoChange => {
                self.settings_ui.section_commands.set_row_notice(
                    field,
                    "No changes to save; the stored command is unchanged.",
                );
                Output::changed()
            }
        }
    }

    /// `settings_save_command`.
    fn save_command(&mut self, field: CommandField, input: String) -> Output {
        let Some(settings) = self.hosted.settings().cloned() else {
            self.settings_ui
                .section_commands
                .set_row_error(field, SETTINGS_UNAVAILABLE);
            return Output::changed();
        };
        let sections = self.controller.sections().to_vec();
        let mut output = Output::changed();
        output.jobs.push(Job::with_runtime(
            JobLabel::SectionCommand,
            move |runtime| {
                let result = runtime.block_on(async move {
                    settings
                        .save_section_command(&sections, field, &input)
                        .await
                });
                Done::new(JobLabel::SectionCommand, move |state, _| {
                    match result {
                        Ok(saved) => {
                            let name = saved
                                .row(field.section)
                                .map_or_else(|| "section".to_owned(), |row| row.name.clone());
                            let argv = saved
                                .row(field.section)
                                .map(|row| row.argv(field.kind).to_vec());
                            if let Some(argv) = argv {
                                state.settings_ui.apply_saved_command(
                                    field,
                                    argv,
                                    format!(
                                        "{} command saved for {name}.",
                                        command_kind_label(field.kind)
                                    ),
                                );
                            }
                        }
                        Err(error) => state
                            .settings_ui
                            .section_commands
                            .set_row_error(field, error.to_string()),
                    }
                    Output::changed()
                })
            },
        ));
        output
    }

    // --- backup ------------------------------------------------------------

    /// `backup_now_async`: a manual backup; ignored while any run owns the card.
    fn backup_now(&mut self) -> Output {
        if self.backup_ui.running {
            return Output::default();
        }
        let service = self.backup_service();
        self.backup_ui.apply_started();
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::BackupNow, move || {
            let result = service.backup_now();
            Done::new(JobLabel::BackupNow, move |state, _| {
                match result {
                    Ok(run) => state.backup_ui.apply_run(&run),
                    Err(error) => state.backup_ui.apply_failure(error.to_string()),
                }
                Output::changed()
            })
        }));
        output
    }

    /// `Got it` on the Bench explainer: hide it now, remember that in the config.
    ///
    /// Without a settings service (no hosted config) the dismissal stays
    /// session-only and nothing is reported.
    pub(super) fn dismiss_bench_guide(&mut self) -> Output {
        self.controller.dismiss_bench_guide();
        let output = Output::changed();
        let Some(settings) = self.hosted.settings().cloned() else {
            return output;
        };
        let mut output = output;
        output
            .jobs
            .push(Job::with_runtime(JobLabel::BenchGuide, move |runtime| {
                let result = runtime.block_on(async move { settings.set_bench_guide_seen().await });
                Done::new(JobLabel::BenchGuide, move |state, _| {
                    if result.is_err() {
                        // The user is on the Bench, not Settings: say it in the
                        // global banner. The tip is already hidden for this session.
                        state
                            .controller
                            .set_transient_notice(BENCH_GUIDE_SAVE_FAILED);
                    }
                    Output::changed()
                })
            }));
        output
    }

    // --- calendar ----------------------------------------------------------

    /// `settings_toggle_calendar`.
    ///
    /// The controller flips at once so the card and in-flight results react
    /// immediately; the flag is then saved under the config lock, and a failed
    /// save restores the exact earlier state. Turning it on asks for access only
    /// after the save succeeds, the only call that may show the system prompt.
    fn toggle_calendar(&mut self, now: OffsetDateTime) -> Output {
        let enabled = !self.controller.calendar_enabled();
        if self.calendar_saving {
            return Output::default();
        }
        let Some(settings) = self.hosted.settings().cloned() else {
            self.settings_ui.apply_failure(SETTINGS_UNAVAILABLE);
            return Output::changed();
        };
        let toggle = self.controller.toggle_calendar(enabled, now);
        self.calendar_saving = true;
        let mut output = Output::changed();
        output
            .jobs
            .push(Job::with_runtime(JobLabel::CalendarSave, move |runtime| {
                let result =
                    runtime.block_on(async move { settings.set_calendar_awareness(enabled).await });
                Done::new(JobLabel::CalendarSave, move |state, now| {
                    state.calendar_saving = false;
                    let saved = result.is_ok();
                    match result {
                        Ok(snapshot) => state.settings_ui.apply_success(
                            SettingsAction::Calendar,
                            snapshot,
                            None,
                        ),
                        Err(error) => state.settings_ui.apply_failure(error.to_string()),
                    }
                    let mut output = Output::changed();
                    // The access request (the only call that may prompt) starts
                    // here, after the save, and only for a still-current opt-in.
                    match state.controller.finish_calendar_save(&toggle, saved, now) {
                        CalendarSave::Request(ticket) => {
                            let provider = Arc::clone(&state.calendar);
                            output.jobs.push(Job::new(JobLabel::CalendarOptIn, move || {
                                let outcome = background::calendar_opt_in(&*provider, now);
                                Done::new(JobLabel::CalendarOptIn, move |state, now| {
                                    state.apply_calendar(ticket, &outcome, now)
                                })
                            }));
                        }
                        CalendarSave::Recheck(ticket) => {
                            let provider = Arc::clone(&state.calendar);
                            output
                                .jobs
                                .push(Job::new(JobLabel::CalendarPrefill, move || {
                                    let outcome = background::calendar_prefill(&*provider, now);
                                    Done::new(JobLabel::CalendarPrefill, move |state, now| {
                                        state.apply_calendar(ticket, &outcome, now)
                                    })
                                }));
                        }
                        CalendarSave::Nothing => {}
                    }
                    output
                })
            }));
        output
    }

    // --- pairing -----------------------------------------------------------

    /// `allow_pairing_async`.
    fn pairing_allow(&mut self, now: OffsetDateTime) -> Output {
        // Allow is hidden once expired; a late click just closes the stale prompt.
        if self.pairing_ui.close_expired(now) {
            return Output::changed();
        }
        let Some(prompt) = self.pairing_ui.approve() else {
            return Output::default();
        };
        let Some(pairing) = self.hosted.pairing().cloned() else {
            self.pairing_ui.fail("pairing is unavailable");
            return Output::changed();
        };
        let mut output = Output::changed();
        output.jobs.push(Job::with_runtime(
            JobLabel::PairingApprove,
            move |runtime| {
                let result =
                    runtime.block_on(async move { pairing.approve(&prompt.id, now).await });
                Done::new(JobLabel::PairingApprove, move |state, _| {
                    match result {
                        Ok(()) => state.pairing_ui.finish(),
                        Err(error) => state
                            .pairing_ui
                            .fail(format!("could not approve pairing ({error})")),
                    }
                    Output::changed()
                })
            },
        ));
        output
    }

    /// ⌘V on Settings: append to the active section-command field, else nothing
    /// (`settings_paste_command`).
    pub(super) fn paste_settings_command(&mut self, text: &str) -> Output {
        if self.settings_ui.section_commands.active().is_some() {
            self.settings_ui.section_commands.append_text(text);
            Output::changed()
        } else {
            Output::default()
        }
    }

    /// `deny_pairing`: synchronous, as in GPUI.
    fn pairing_deny(&mut self, now: OffsetDateTime) -> Output {
        self.deny_pairing(now);
        Output::changed()
    }

    // --- links and detail --------------------------------------------------

    /// Reader and Review links: validated here, opened by the front end.
    fn open_link(&mut self, url: &str) -> Output {
        let mut output = Output::changed();
        if let Some(url) = self.controller.open_link_target(url) {
            output.effects.push(Effect::OpenUrl { url });
        }
        output
    }

    /// `detail_open_external`: the opener runs on a worker and is waited on there.
    pub(super) fn detail_open_external(&mut self) -> Output {
        let mut output = Output::changed();
        let Some(url) = self.controller.detail_external_target() else {
            return output;
        };
        let opener = Arc::clone(&self.opener);
        output.jobs.push(Job::new(JobLabel::OpenExternal, move || {
            let result = opener(&url);
            Done::new(JobLabel::OpenExternal, move |state, _| {
                match result {
                    Ok(()) => state.controller.clear_error(),
                    Err(error) => state
                        .controller
                        .report_message_error(format!("Could not open externally: {error}")),
                }
                Output::changed()
            })
        }));
        output
    }

    /// `detail_save_async`.
    pub(super) fn detail_save(&mut self, now: OffsetDateTime) -> Output {
        let Some(write) = self.controller.prepare_detail_write() else {
            return Output::changed();
        };
        let id = write.id();
        self.detail_job(
            id,
            JobLabel::DetailWrite,
            now,
            move |service, moment, now| match write {
                DetailWrite::PositionHint { id, hint } => background::detail_set_position_hint(
                    service,
                    id,
                    Some(hint.as_str()),
                    moment,
                    now,
                ),
                DetailWrite::Pages { id, page, total } => {
                    background::detail_set_pages(service, id, page, total, moment, now)
                }
                DetailWrite::Progress { id, percent } => {
                    background::detail_set_progress(service, id, percent, moment, now)
                }
                DetailWrite::Notes { id, notes } => {
                    background::detail_set_notes(service, id, Some(notes.as_str()), moment, now)
                }
                DetailWrite::Estimate { id, minutes } => {
                    background::detail_set_estimate(service, id, minutes, moment, now)
                }
            },
        )
    }

    /// `detail_mark_consumed_async`.
    pub(super) fn detail_mark_consumed(&mut self, now: OffsetDateTime) -> Output {
        let Some(id) = self.controller.detail_item() else {
            return Output::default();
        };
        if !self.controller.can_mark_consumed() {
            return Output::default();
        }
        self.detail_job(
            id,
            JobLabel::DetailMarkConsumed,
            now,
            move |service, moment, now| background::detail_mark_consumed(service, id, moment, now),
        )
    }

    /// The shared ticketed write: reserve the item, run `write`, commit on `Done`.
    fn detail_job<W>(
        &mut self,
        id: ItemId,
        label: JobLabel,
        now: OffsetDateTime,
        write: W,
    ) -> Output
    where
        W: FnOnce(
                &DesktopService,
                &Moment,
                OffsetDateTime,
            ) -> Result<(DetailSnapshot, Refresh), DesktopError>
            + Send
            + 'static,
    {
        if !self.controller.begin_item_action(id) {
            return Output::default();
        }
        let generation = self.controller.begin_action();
        let service_handle = self.controller.service_handle();
        let moment = self.controller.moment();
        let mut output = Output::changed();
        output.jobs.push(Job::new(label, move || {
            let result = Ok::<DesktopService, crate::service::DesktopError>(service_handle)
                .and_then(|service| write(&service, &moment, now));
            Done::new(label, move |state, _| {
                match result {
                    Ok((snapshot, refresh)) => {
                        state
                            .controller
                            .apply_detail_write_commit(generation, snapshot, refresh);
                    }
                    Err(error) => state.controller.report_detail_error(&error),
                }
                state.controller.finish_item_action(id);
                Output::changed()
            })
        }));
        output
    }
}

#[cfg(test)]
mod tests;
