//! The UI-free application core behind the `SwiftUI` front end (reached through `lestuds-ffi`).
//!
//! [`AppState`] is a deterministic reducer: [`AppState::handle`] takes one
//! [`Event`] and returns an [`Output`] of jobs for the worker pool, timers to arm,
//! one-shot effects and whether the visible state changed. It does no blocking work
//! itself; [`runtime::AppCore`] runs the jobs and timers on threads and pushes the
//! resulting [`ViewState`] to the front end. The behaviour is that of the retired GPUI shell
//! (kept as provenance), so the controller's tickets and generations still decide which results win.

pub mod command;
pub mod event;
pub(crate) mod flow_add;
pub(crate) mod flow_delete;
pub(crate) mod flow_estimate;
mod flow_items;
pub(crate) mod flow_lanes;
mod flow_reader;
pub mod flow_services;
mod flow_undo;
pub mod job;
mod keys;
mod rows;
pub mod runtime;
pub mod text;
pub mod view;
pub mod view_state;

use std::path::PathBuf;
use std::sync::Arc;

use time::OffsetDateTime;

pub use command::{Command, FieldId, KeyInput};
pub use event::{Done, Event, Tick};
pub use flow_items::Restore;
pub use flow_services::Opener;
pub use job::{Job, JobLabel};
pub use runtime::{AppCore, Delivery};
pub use view_state::{Effect, Push, ViewState};

use crate::background;
use crate::backup::{BackupClock, BackupService, BackupState, SystemBackupClock};
use crate::calendar::{CalendarProvider, HelperCalendar};
use crate::controller::{Controller, View};
use crate::pairing_ui::PairingUi;
use crate::server::{no_wake, ChangeInbox, HostedApi, PairingInbox, StatusWatcher, Wake};
use crate::service::{DesktopError, DesktopService};
use crate::settings::{
    SectionCommandsState, SettingsAction, SettingsError, SettingsState, SettingsUi,
};
use crate::{CalendarApplied, CalendarTicket, CalendarTrigger};
use command::NavTarget;
use text::TextEcho;

/// Everything the core needs from outside itself, so tests can inject fakes.
pub struct AppDeps {
    /// The data directory.
    pub home: PathBuf,
    /// Where calendar free/busy comes from.
    pub calendar: Arc<dyn CalendarProvider>,
    /// The clock backup names and the daily check use.
    pub backup_clock: Arc<dyn BackupClock>,
    /// Opens a validated URL for the Detail screen's "Open externally".
    pub opener: Opener,
}

impl AppDeps {
    /// The production wiring: the discovered calendar helper and the local clock.
    #[must_use]
    pub fn production(home: PathBuf) -> Self {
        Self {
            home,
            calendar: Arc::new(HelperCalendar::discover()),
            backup_clock: Arc::new(SystemBackupClock),
            opener: flow_services::system_opener(),
        }
    }
}

/// A timer the runtime should arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timer {
    /// How long from now.
    pub after: std::time::Duration,
    /// What to deliver when it fires.
    pub tick: Tick,
}

/// What one event asks the runtime to do.
#[derive(Default)]
pub struct Output {
    /// Blocking work for the worker pool.
    pub jobs: Vec<Job>,
    /// Timers to arm.
    pub timers: Vec<Timer>,
    /// One-shot platform actions.
    pub effects: Vec<Effect>,
    /// Whether anything the front end can see changed.
    pub changed: bool,
}

impl Output {
    /// An output that only says the visible state changed.
    #[must_use]
    pub fn changed() -> Self {
        Self {
            changed: true,
            ..Self::default()
        }
    }
}

/// The session: controller, hosted API and the bookkeeping the shell kept beside them.
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent session flags, each with its own owner"
)]
pub struct AppState {
    controller: Controller,
    /// The one service handle the session shares with its worker jobs.
    service: DesktopService,
    /// The home directory the database and config live under.
    home: PathBuf,
    hosted: HostedApi,
    change_inbox: Option<ChangeInbox>,
    pairing_inbox: Option<PairingInbox>,
    _status_watcher: Option<StatusWatcher>,
    pairing_ui: PairingUi,
    /// The clock the pairing countdown renders from, advanced on every event.
    pairing_now: OffsetDateTime,
    api_unavailable: Option<String>,
    settings_ui: SettingsUi,
    backup_ui: BackupState,
    backup_clock: Arc<dyn BackupClock>,
    calendar: Arc<dyn CalendarProvider>,
    opener: Opener,
    calendar_saving: bool,
    text: TextEcho,
    restore: Option<Restore>,
    restore_token: u64,
    closed: bool,
    scroll_generation: u64,
    undo: Option<flow_undo::UndoEntry>,
    delete_arm: Option<flow_delete::DeleteArm>,
    lanes_ui: flow_lanes::LanesUi,
    notice_seen: Option<String>,
    notice_revision: u64,
    notice_rearm: bool,
    shortcuts_open: bool,
    add: flow_add::AddSheet,
    estimate: flow_estimate::EstimateSheet,
}

impl AppState {
    /// Open the controller and host the API exactly as the original shell did.
    ///
    /// A bind conflict is a banner, not a failure. Returns the startup work:
    /// the settings load, the daily backup, the calendar prefill and the poll timers.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the database cannot be opened or migrated.
    pub fn open(deps: AppDeps, now: OffsetDateTime) -> Result<(Self, Output), DesktopError> {
        Self::open_with_wake(deps, now, no_wake())
    }

    /// Like [`AppState::open`], with the hosted API's change, pairing and status
    /// threads calling `wake` to have the core run [`Tick::ChangePoll`]'s work.
    ///
    /// # Errors
    ///
    /// Returns the store's error when the database cannot be opened or migrated.
    pub fn open_with_wake(
        deps: AppDeps,
        now: OffsetDateTime,
        wake: Wake,
    ) -> Result<(Self, Output), DesktopError> {
        let AppDeps {
            home,
            calendar,
            backup_clock,
            opener,
        } = deps;
        let service = DesktopService::open(&home)?;
        let mut controller = Controller::open(&home, &service)?;
        // Host the API over the store the study loop already opened.
        let mut hosted = HostedApi::start(&home, Arc::clone(service.store()));
        controller.set_extraction_trigger(hosted.extraction_trigger());
        controller.set_settings(hosted.settings().cloned());
        controller.set_run_trigger(hosted.run_trigger());
        let change_inbox = match hosted.change_inbox_with_wake(Arc::clone(&wake)) {
            Ok(inbox) => Some(inbox),
            Err(error) => {
                hosted.report_change_inbox_error(&error);
                None
            }
        };
        let pairing_inbox = match hosted.pairing_inbox_with_wake(Arc::clone(&wake)) {
            Some(Ok(inbox)) => Some(inbox),
            Some(Err(error)) => {
                hosted.report_pairing_inbox_error(&error);
                None
            }
            None => None,
        };
        let status_watch = hosted.status_watcher(wake).ok();
        let api_unavailable = hosted.status_message();
        let mut state = Self {
            controller,
            service,
            home,
            hosted,
            change_inbox,
            pairing_inbox,
            _status_watcher: status_watch,
            pairing_ui: PairingUi::default(),
            pairing_now: now,
            api_unavailable,
            settings_ui: SettingsUi::default(),
            backup_ui: BackupState::default(),
            backup_clock,
            calendar,
            opener,
            calendar_saving: false,
            text: TextEcho::default(),
            restore: None,
            restore_token: 0,
            closed: false,
            scroll_generation: 0,
            undo: None,
            delete_arm: None,
            lanes_ui: flow_lanes::LanesUi::default(),
            notice_seen: None,
            notice_revision: 0,
            notice_rearm: false,
            shortcuts_open: false,
            add: flow_add::AddSheet::default(),
            estimate: flow_estimate::EstimateSheet::default(),
        };
        let mut output = Output::changed();
        // Heal failed extractions off the core thread, then read the result.
        output.jobs.push(state.refresh_job_inner(now, true));
        output.jobs.extend(state.refresh_settings_job());
        output.jobs.extend(state.daily_backup_job());
        output.timers.push(Timer {
            after: runtime::BACKUP_PROBE,
            tick: Tick::BackupProbe,
        });
        output
            .jobs
            .extend(state.calendar_prefill_job(CalendarTrigger::Startup, now));
        Ok((state, output))
    }

    /// Apply one event and say what to do next.
    pub fn handle(&mut self, event: Event, now: OffsetDateTime) -> Output {
        let counted = self.pairing_seconds_left();
        self.pairing_now = now;
        let mut output = self.dispatch(event, now);
        if counted != self.pairing_seconds_left() {
            output.changed = true;
        }
        output
    }

    fn dispatch(&mut self, event: Event, now: OffsetDateTime) -> Output {
        let mut output = match event {
            Event::Command(command) => {
                // A pending lane removal lives only until the next other request.
                let keeps_arm = matches!(command, Command::RemoveLane { .. });
                let disarmed = !keeps_arm && self.lanes_ui.remove_arm.take().is_some();
                if matches!(command, Command::Navigate { .. }) {
                    self.lanes_ui.end_edits();
                }
                let mut output = self.handle_command(command, now);
                output.changed |= disarmed;
                output
            }
            Event::Done(done) => done.apply(self, now),
            Event::Tick(tick) => self.handle_tick(tick, now),
        };
        self.after_event(&mut output);
        output
    }

    /// The frame to render now. `&mut` because text revisions advance (R9).
    pub fn view_state(&mut self) -> ViewState {
        self.build_view_state()
    }

    /// Flush what must not be lost and stop the hosted API. Idempotent.
    ///
    /// The hosted API is stopped even when the final reader flush fails; the
    /// flush error is returned so the caller can report it somewhere that
    /// survives teardown.
    ///
    /// # Errors
    ///
    /// Returns the error from the final reader progress write.
    pub fn shutdown(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        // The single acknowledged synchronous teardown write, as in the GPUI shell.
        let flushed = self.controller.flush_reader_on_close(&self.service, now);
        self.hosted.shutdown();
        flushed
    }

    /// The session controller.
    #[must_use]
    pub const fn controller(&self) -> &Controller {
        &self.controller
    }

    /// The Settings screen's state.
    #[must_use]
    pub const fn settings_ui(&self) -> &SettingsUi {
        &self.settings_ui
    }

    /// The pairing prompt's state.
    #[must_use]
    pub const fn pairing_ui(&self) -> &PairingUi {
        &self.pairing_ui
    }

    /// The Backup card's state.
    #[must_use]
    pub const fn backup_ui(&self) -> &BackupState {
        &self.backup_ui
    }

    fn handle_command(&mut self, command: Command, now: OffsetDateTime) -> Output {
        match command {
            Command::Navigate { view } => {
                self.shortcuts_open = false;
                self.navigate(view, now)
            }
            Command::ToggleShortcuts => {
                self.shortcuts_open = !self.shortcuts_open;
                if self.shortcuts_open {
                    // The sheet owns the keys: it must not stack over the palette
                    // or a focused text field.
                    self.controller.close_search();
                    self.add.close();
                    self.estimate.close();
                }
                Output::changed()
            }
            Command::DismissBenchGuide => self.dismiss_bench_guide(),
            Command::ShowBenchGuide => {
                self.shortcuts_open = false;
                self.controller.pin_bench_guide();
                self.navigate(NavTarget::Bench, now)
            }
            Command::DismissBanner { kind } => self.dismiss_banner(kind),
            Command::Undo => self.undo_last(now),
            Command::Refresh => {
                let mut output = Output::changed();
                output.jobs.push(self.refresh_job(now));
                output
                    .jobs
                    .extend(self.calendar_prefill_job(CalendarTrigger::Refresh, now));
                output
            }
            Command::Key(input) => keys::route_key(self, input, now),
            Command::Paste { text } => keys::paste(self, &text),
            // The remaining intents land with the flows that own them.
            other => self.item_command(other, now),
        }
    }

    fn handle_tick(&mut self, tick: Tick, now: OffsetDateTime) -> Output {
        match tick {
            Tick::ChangePoll => self.change_poll(now),
            Tick::BackupProbe => self.backup_probe(),
            Tick::NoticeExpire { revision } => self.notice_expired(revision),
            Tick::SearchDebounce { .. } | Tick::ScrollTick { .. } => self.reader_tick(tick, now),
            Tick::RunPoll { run_id, started } => self.run_poll(run_id, started, now),
            Tick::AddPreview { revision } => self.add_preview_due(revision),
        }
    }

    /// Drain forwarded API events and refresh when needed. Run when a forwarding
    /// thread wakes the core; nothing re-arms it.
    fn change_poll(&mut self, now: OffsetDateTime) -> Output {
        let due = match self.change_inbox.as_ref() {
            Some(inbox) => self.controller.consume_change_refresh(inbox),
            None => false,
        };
        let prompt_changed = self.pairing_inbox.as_ref().is_some_and(|inbox| {
            inbox
                .take_pending()
                .is_some_and(|pending| self.pairing_ui.sync(&pending, now))
        });
        // The worker publishes pass failures on a watch channel; surface a changed
        // status in the same banner without waiting for a reset.
        let latest_status = self.hosted.status_message();
        let status_changed = latest_status != self.api_unavailable;
        if status_changed {
            self.api_unavailable = latest_status;
        }
        let mut output = Output {
            changed: due || status_changed || prompt_changed,
            ..Output::default()
        };
        if due {
            output.jobs.push(self.refresh_job(now));
        }
        output
    }

    fn navigate(&mut self, target: NavTarget, now: OffsetDateTime) -> Output {
        let mut output = Output::changed();
        let view = match target {
            NavTarget::Bench => View::Bench,
            NavTarget::Inbox => View::Inbox,
            NavTarget::Library => View::Library,
            NavTarget::Review => View::Review,
            NavTarget::Settings => View::Settings,
        };
        // GPUI's tabs leave the reader through `exit_reader_async`; Review and
        // Settings only do so when they are not already showing.
        let already_there = matches!(target, NavTarget::Review | NavTarget::Settings)
            && self.controller.view() == view;
        if !already_there {
            let exit = self.exit_reader(view, now);
            output.jobs.extend(exit.jobs);
        }
        match target {
            NavTarget::Bench | NavTarget::Inbox => {}
            NavTarget::Library | NavTarget::Review => output.jobs.push(self.refresh_job(now)),
            NavTarget::Settings => {
                output.jobs.extend(self.refresh_settings_job());
                output.jobs.extend(self.backup_snapshot_job());
            }
        }
        output
    }

    /// Read the bench, inbox and sections for the current moment.
    fn refresh_job(&mut self, now: OffsetDateTime) -> Job {
        self.refresh_job_inner(now, false)
    }

    /// The refresh, optionally re-arming failed extractions first (startup). A start-up
    /// pass that re-armed nothing reads nothing: the first frame already holds the data.
    fn refresh_job_inner(&mut self, now: OffsetDateTime, rearm: bool) -> Job {
        let service = self.service.clone();
        let moment = self.controller.moment();
        let generation = self.controller.begin_refresh();
        Job::new(JobLabel::Refresh, move || {
            let result = (|| {
                if rearm && service.rearm_failed_extractions(now)? == 0 {
                    return Ok(None);
                }
                background::collect(&service, &moment, now)
                    .map(|refresh| Some((generation, refresh)))
            })();
            Done::new(JobLabel::Refresh, move |state, _| {
                match result {
                    Ok(None) => return Output::default(),
                    Ok(Some((generation, refresh))) => {
                        if state
                            .controller
                            .apply_refresh_generation(generation, refresh)
                        {
                            state.controller.clear_error();
                        }
                    }
                    Err(error) => state.controller.report_background_error(&error),
                }
                Output::changed()
            })
        })
    }

    fn calendar_prefill_job(
        &mut self,
        trigger: CalendarTrigger,
        now: OffsetDateTime,
    ) -> Option<Job> {
        let ticket = self.controller.begin_calendar_prefill(trigger, now)?;
        let provider = Arc::clone(&self.calendar);
        Some(Job::new(JobLabel::CalendarPrefill, move || {
            let outcome = background::calendar_prefill(&*provider, now);
            Done::new(JobLabel::CalendarPrefill, move |state, now| {
                state.apply_calendar(ticket, &outcome, now)
            })
        }))
    }

    fn apply_calendar(
        &mut self,
        ticket: CalendarTicket,
        outcome: &crate::CalendarOutcome,
        now: OffsetDateTime,
    ) -> Output {
        let mut output = Output::changed();
        if self.controller.apply_calendar_outcome(ticket, outcome) == CalendarApplied::MomentChanged
        {
            output.jobs.push(self.refresh_job(now));
        }
        output
    }

    fn refresh_settings_job(&mut self) -> Option<Job> {
        let Some(settings) = self.hosted.settings().cloned() else {
            self.settings_ui
                .apply_failure("settings are unavailable because config.json could not be loaded");
            return None;
        };
        Some(Job::with_runtime(JobLabel::Settings, move |runtime| {
            let result = runtime.block_on(async move { settings.refresh().await });
            Done::new(JobLabel::Settings, move |state, _| {
                state.apply_settings(result, SettingsAction::Refresh, None);
                Output::changed()
            })
        }))
    }

    fn apply_settings(
        &mut self,
        result: Result<SettingsState, SettingsError>,
        action: SettingsAction,
        notice: Option<&'static str>,
    ) {
        match result {
            Ok(state) => {
                // The controller's live typography is the authority; a snapshot
                // only seeds it while no persist is pending.
                self.controller
                    .sync_reader_settings(state.reader_font_size, state.reader_line_width);
                if action.rebuilds_command_editor() {
                    self.settings_ui.section_commands = SectionCommandsState::from_commands(
                        self.controller.sections(),
                        &state.section_commands,
                    );
                }
                self.settings_ui.apply_success(action, state, notice);
            }
            Err(error) => self.settings_ui.apply_failure(error.to_string()),
        }
    }

    fn backup_service(&self) -> BackupService {
        BackupService::new(
            self.home.clone(),
            Arc::clone(self.service.store()),
            Arc::clone(&self.backup_clock),
        )
    }

    /// The once-per-local-day backup at startup. A failure lands in the Backup
    /// card and never blocks anything else.
    fn daily_backup_job(&mut self) -> Option<Job> {
        if self.backup_ui.running {
            return None;
        }
        self.backup_ui.apply_started();
        let service = self.backup_service();
        Some(Job::new(JobLabel::BackupDaily, move || {
            let check = service.daily_check();
            let snapshot = service.snapshot();
            Done::new(JobLabel::BackupDaily, move |state, _| {
                state.apply_daily_backup(&check, snapshot);
                Output::changed()
            })
        }))
    }

    /// Apply the startup check and the snapshot read right after it.
    ///
    /// `finish_due` applies the run (or the check's error) first. Startup also
    /// fills the card when today's backup already existed. A snapshot failure
    /// after a successful check keeps the applied run and sets only the card's
    /// `error`; after a failed check the check's own error is kept.
    fn apply_daily_backup(
        &mut self,
        check: &Result<Option<lestuds_store::BackupRun>, lestuds_store::StoreError>,
        snapshot: Result<BackupState, lestuds_store::StoreError>,
    ) {
        self.backup_ui.finish_due(check);
        match snapshot {
            Ok(snapshot) => {
                self.backup_ui.apply_refresh(&snapshot);
            }
            Err(error) if check.is_ok() => {
                self.backup_ui.apply_refresh_failure(error.to_string());
            }
            Err(_) => {}
        }
    }

    /// Reload the Backup card; refresh-only, so it never starts a backup.
    fn backup_snapshot_job(&self) -> Option<Job> {
        if self.backup_ui.running {
            return None;
        }
        let service = self.backup_service();
        Some(Job::new(JobLabel::BackupSnapshot, move || {
            let result = service.snapshot();
            Done::new(JobLabel::BackupSnapshot, move |state, _| {
                match result {
                    Ok(snapshot) => {
                        state.backup_ui.apply_refresh(&snapshot);
                    }
                    Err(error) => state.backup_ui.apply_refresh_failure(error.to_string()),
                }
                Output::changed()
            })
        }))
    }

    /// Probe once a minute for a newly due daily backup.
    fn backup_probe(&self) -> Output {
        let mut output = Output::default();
        output.timers.push(Timer {
            after: runtime::BACKUP_PROBE,
            tick: Tick::BackupProbe,
        });
        if self.backup_ui.running {
            return output;
        }
        let service = self.backup_service();
        output.jobs.push(Job::new(JobLabel::BackupCheck, move || {
            let due = service.backup_due();
            Done::new(JobLabel::BackupCheck, move |state, _| match due {
                Ok(true) => state.claim_due_backup(),
                Ok(false) => Output::default(),
                Err(error) => {
                    state.backup_ui.apply_refresh_failure(error.to_string());
                    Output::changed()
                }
            })
        }));
        output
    }

    /// Claim the Backup card for a due day, then run the normal daily check.
    fn claim_due_backup(&mut self) -> Output {
        if !self.backup_ui.claim_due(true) {
            return Output::default();
        }
        let service = self.backup_service();
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::BackupDue, move || {
            let check = service.daily_check();
            Done::new(JobLabel::BackupDue, move |state, _| {
                state.backup_ui.finish_due(&check);
                Output::changed()
            })
        }));
        output
    }
}
