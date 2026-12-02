//! The native lestuds desktop entry point.

#[cfg(not(target_os = "macos"))]
fn main() -> std::io::Result<()> {
    Err(std::io::Error::other("lestuds-desktop requires macOS"))
}

#[cfg(target_os = "macos")]
fn main() -> Result<std::process::ExitCode, Box<dyn std::error::Error + Send + Sync>> {
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use gpui::{px, size, App, Application, Bounds, WindowBounds};
    use lestuds_desktop::{Controller, HostedApi};
    use lestuds_store::paths;

    let app = Application::new();
    // A font failure must not stop the app: log it and fall back to system fonts.
    if let Err(error) = app.text_system().add_fonts(
        lestuds_desktop::theme::FONT_FILES
            .into_iter()
            .map(std::borrow::Cow::Borrowed)
            .collect(),
    ) {
        let _ = writeln!(
            std::io::stderr(),
            "lestuds: could not register the bundled fonts ({error}); using system fonts"
        );
    }
    // Open and migrate before showing a window, with SQLite work on the background executor.
    let executor = app.background_executor();
    let (mut controller, home) = executor.block(executor.spawn(async {
        let home = paths::resolve_home()?;
        let controller = Controller::open(&home)?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>((controller, home))
    }))?;
    // Host the API over the same store the study loop already opened. A bind
    // conflict is recorded in the shell, not treated as a startup failure.
    let hosted = HostedApi::start(&home, controller.store());
    controller.set_extraction_gate(hosted.extraction_gate());
    controller.set_settings(hosted.settings().cloned());
    controller.set_run_trigger(hosted.run_trigger());
    let window_failed = Arc::new(AtomicBool::new(false));
    let failed_in_window = Arc::clone(&window_failed);
    app.run(move |cx: &mut App| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(980.0), px(720.0)), cx);
        let options = gpui::WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui::TitlebarOptions {
                title: Some(
                    lestuds_store::config::Channel::current()
                        .display_name()
                        .into(),
                ),
                appears_transparent: true,
                traffic_light_position: Some(gpui::point(
                    px(lestuds_desktop::titlebar::TRAFFIC_LIGHT_X),
                    px(lestuds_desktop::titlebar::TRAFFIC_LIGHT_Y),
                )),
            }),
            ..gpui::WindowOptions::default()
        };
        match cx.open_window(options, |window, cx| {
            cx.set_global(ui::ThemeGlobal(ui::appearance_of(window.appearance())));
            cx.new(|cx| Shell::new(controller, hosted, window, cx))
        }) {
            Ok(_) => cx.activate(false),
            Err(error) => {
                let _ = writeln!(std::io::stderr().lock(), "open lestuds window: {error:#}");
                failed_in_window.store(true, Ordering::Relaxed);
                cx.quit();
            }
        }
    });

    if window_failed.load(Ordering::Relaxed) {
        return Ok(std::process::ExitCode::FAILURE);
    }
    Ok(std::process::ExitCode::SUCCESS)
}

#[cfg(target_os = "macos")]
mod bench;
#[cfg(target_os = "macos")]
mod detail_view;
#[cfg(target_os = "macos")]
mod inbox;
#[cfg(target_os = "macos")]
mod reader;
#[cfg(target_os = "macos")]
mod review_view;
#[cfg(target_os = "macos")]
mod search_palette;
#[cfg(target_os = "macos")]
mod settings_view;
#[cfg(target_os = "macos")]
mod ui;

#[cfg(target_os = "macos")]
use gpui::prelude::*;
#[cfg(target_os = "macos")]
use gpui::{
    div, point, px, AnyElement, ClipboardItem, Context, FocusHandle, IntoElement, KeyDownEvent,
    Render, ScrollHandle, Task, Window,
};
#[cfg(target_os = "macos")]
use lestuds_core::{ItemId, Place, SectionId};
#[cfg(target_os = "macos")]
use lestuds_desktop::calendar::{CalendarOutcome, CalendarProvider, HelperCalendar};
#[cfg(target_os = "macos")]
use lestuds_desktop::pairing_ui::PairingUi;
#[cfg(target_os = "macos")]
use lestuds_desktop::theme::{self, Level};
#[cfg(target_os = "macos")]
use lestuds_desktop::{
    background, command_key_route, command_kind_label, ActionTicket, BackupService, BackupState,
    CalendarApplied, CalendarSave, CalendarTicket, CalendarTrigger, ChangeInbox, CommandField,
    CommandKeyAction, CommandKeyRoute, CommandSave, Controller, DesktopError, DesktopService,
    DetailSnapshot, DetailWrite, ExtractionTicket, HostedApi, KeyAction, KeyModifiers,
    PairingInbox, PortKeyAction, ProgressWrite, Refresh, ReviewTicket, RunNotice, RunUpdate,
    SearchActivation, SectionCommandsState, SettingsAction, SettingsError, SettingsState,
    SettingsUi, SystemBackupClock, View, MAX_EXTRACTION_JOBS, SCROLL_DEBOUNCE, SEARCH_DEBOUNCE,
    SEARCH_LIMIT, SNOOZE_WINDOW,
};
#[cfg(target_os = "macos")]
use lestuds_store::RunKind;
#[cfg(target_os = "macos")]
use std::sync::Arc as SharedArc;
#[cfg(target_os = "macos")]
use time::OffsetDateTime;
#[cfg(target_os = "macos")]
use ui::{col, col_a, palette, TypeExt as _};

/// Apply the system double-click-on-title-bar action (zoom or minimize).
#[cfg(target_os = "macos")]
fn titlebar_zoom(event: &gpui::ClickEvent, window: &mut Window, _cx: &mut gpui::App) {
    if event.click_count() == 2 {
        window.titlebar_double_click();
    }
}

/// One extraction task result plus the snapshots it refreshed.
type ExtractionTask = Task<
    Result<
        (
            Result<lestuds_extract::WorkerReport, DesktopError>,
            Result<Refresh, DesktopError>,
        ),
        DesktopError,
    >,
>;

/// One settings read or mutation running off the render thread.
#[cfg(target_os = "macos")]
type SettingsTask = Task<Result<SettingsState, SettingsError>>;

/// One section command save running off the render thread.
#[cfg(target_os = "macos")]
type SectionCommandsTask = Task<Result<SectionCommandsState, SettingsError>>;

/// One detail load or write plus the refreshed snapshots it produced.
#[cfg(target_os = "macos")]
type DetailTask = Task<Result<(DetailSnapshot, Refresh, ActionTicket), DesktopError>>;

/// One review decision plus the refreshed collections it produced.
#[cfg(target_os = "macos")]
type ReviewTask = Task<Result<(ReviewTicket, Result<Refresh, DesktopError>), DesktopError>>;

/// Upper bound on how long the native shell polls one run row.
#[cfg(target_os = "macos")]
const REVIEW_RUN_POLL_DEADLINE: std::time::Duration = std::time::Duration::from_secs(600);

/// The native window's view over the GPUI-free controller.
#[cfg(target_os = "macos")]
pub(crate) struct Shell {
    pub(crate) controller: Controller,
    pub(crate) root_focus: FocusHandle,
    pub(crate) url_focus: FocusHandle,
    pub(crate) scroll: ScrollHandle,
    scroll_generation: u64,
    restore_for: Option<(ItemId, f64)>,
    restore_frames: u8,
    api_unavailable: Option<String>,
    change_inbox: Option<ChangeInbox>,
    pairing_inbox: Option<PairingInbox>,
    pairing_ui: PairingUi,
    pub(crate) hosted: HostedApi,
    pub(crate) settings_ui: SettingsUi,
    pub(crate) backup_ui: BackupState,
    pub(crate) settings_port_focus: FocusHandle,
    pub(crate) settings_command_focus: FocusHandle,
    calendar: SharedArc<dyn CalendarProvider>,
    calendar_saving: bool,
}

#[cfg(target_os = "macos")]
impl Shell {
    pub(crate) fn new(
        controller: Controller,
        hosted: HostedApi,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Self {
        let root_focus = cx.focus_handle();
        let url_focus = cx.focus_handle();
        let settings_port_focus = cx.focus_handle();
        let settings_command_focus = cx.focus_handle();
        window.focus(&root_focus);
        cx.observe_window_appearance(window, |_, window, cx| {
            cx.set_global(ui::ThemeGlobal(ui::appearance_of(window.appearance())));
            cx.notify();
        })
        .detach();
        let mut hosted = hosted;
        // TEST SEAM: an OS thread-spawn failure cannot be forced portably.
        // `server::tests::worker_and_change_inbox_failures_surface_in_the_banner`
        // covers the banner composition with a synthetic io::Error.
        let change_inbox = match hosted.change_inbox() {
            Ok(inbox) => Some(inbox),
            Err(error) => {
                hosted.report_change_inbox_error(&error);
                None
            }
        };
        // TEST SEAM: see the change-inbox note above; the composition is covered by
        // `server::tests::pairing_inbox_forwards_prompts_and_clears_after_denial`.
        let pairing_inbox = match hosted.pairing_inbox() {
            Some(Ok(inbox)) => Some(inbox),
            Some(Err(error)) => {
                hosted.report_pairing_inbox_error(&error);
                None
            }
            None => None,
        };
        let api_unavailable = hosted.status_message();
        let mut shell = Self {
            controller,
            root_focus,
            url_focus,
            scroll: ScrollHandle::new(),
            scroll_generation: 0,
            restore_for: None,
            restore_frames: 0,
            api_unavailable,
            change_inbox,
            pairing_inbox,
            pairing_ui: PairingUi::default(),
            hosted,
            settings_ui: SettingsUi::default(),
            backup_ui: BackupState::default(),
            settings_port_focus,
            settings_command_focus,
            calendar: SharedArc::new(HelperCalendar::discover()),
            calendar_saving: false,
        };
        Self::start_change_poll(cx);
        Self::refresh_settings_async(&mut shell, cx);
        Self::start_daily_backup(cx);
        Self::start_backup_probe(cx);
        shell.calendar_prefill_async(CalendarTrigger::Startup, cx);
        // GPUI reports focus changes here, so no polling timer is needed.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.calendar_prefill_async(CalendarTrigger::Activation, cx);
            }
        })
        .detach();
        shell
    }

    /// The service over this shell's home and store.
    fn backup_service(&self) -> BackupService {
        BackupService::new(
            self.controller.home().to_path_buf(),
            self.controller.store(),
            SharedArc::new(SystemBackupClock),
        )
    }

    /// Run the once-per-local-day backup after the store is open.
    ///
    /// The whole flow stays on the background executor; the render thread only
    /// receives the resulting state. A failure is recorded in the Backup card
    /// and never prevents the window or any later action from working.
    fn start_daily_backup(cx: &Context<Self>) {
        cx.spawn(async move |weak, cx| {
            let service = weak.update(cx, |this, _| {
                if this.backup_ui.running {
                    return None;
                }
                this.backup_ui.apply_started();
                Some(this.backup_service())
            });
            let Ok(Some(service)) = service else {
                return;
            };
            let task = cx.background_executor().spawn(async move {
                let check = service.daily_check();
                let snapshot = service.snapshot();
                (check, snapshot)
            });
            let (check, snapshot) = task.await;
            weak.update(cx, |this, cx| {
                this.backup_ui.finish_due(&check);
                // Startup also populates the card when today's backup already
                // existed, so it does not briefly say "No backup yet".
                if let Ok(snapshot) = snapshot {
                    this.backup_ui.apply_refresh(&snapshot);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Probe once a minute for a newly due daily backup.
    ///
    /// An app that never quits still crosses local midnight, so startup alone is
    /// not enough. The probe is one cheap directory read off-thread; only a due
    /// day claims the card with [`BackupState::claim_due`], runs the normal
    /// daily check, and merges the result with [`BackupState::finish_due`]. That
    /// split is the same due→backup→apply sequence [`BackupService::run_due`]
    /// composes for tests, with the running flag visible before the blocking
    /// work starts.
    fn start_backup_probe(cx: &Context<Self>) {
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(60))
                .await;
            let service = match weak.update(cx, |this, _| {
                if this.backup_ui.running {
                    None
                } else {
                    Some(this.backup_service())
                }
            }) {
                Ok(Some(service)) => service,
                Ok(None) => continue,
                Err(_) => break,
            };
            let due = cx
                .background_executor()
                .spawn(async move { service.backup_due() })
                .await;
            match due {
                Ok(true) => {
                    let service = match weak.update(cx, |this, cx| {
                        if !this.backup_ui.claim_due(true) {
                            return None;
                        }
                        cx.notify();
                        Some(this.backup_service())
                    }) {
                        Ok(Some(service)) => service,
                        Ok(None) => continue,
                        Err(_) => break,
                    };
                    let task = cx
                        .background_executor()
                        .spawn(async move { service.daily_check() });
                    let check = task.await;
                    let alive = weak
                        .update(cx, |this, cx| {
                            this.backup_ui.finish_due(&check);
                            cx.notify();
                        })
                        .is_ok();
                    if !alive {
                        break;
                    }
                }
                Ok(false) => {}
                Err(error) => {
                    let alive = weak
                        .update(cx, |this, cx| {
                            this.backup_ui.apply_refresh_failure(error.to_string());
                            cx.notify();
                        })
                        .is_ok();
                    if !alive {
                        break;
                    }
                }
            }
        })
        .detach();
    }

    /// Take a manual backup off the render thread.
    pub(crate) fn backup_now_async(&mut self, cx: &mut Context<Self>) {
        if self.backup_ui.running {
            return;
        }
        let service = self.backup_service();
        self.backup_ui.apply_started();
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { service.backup_now() });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok(run) => this.backup_ui.apply_run(&run),
                    Err(error) => this.backup_ui.apply_failure(error.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Drain forwarded API events on the shell's timer and refresh when needed.
    fn start_change_poll(cx: &Context<Self>) {
        cx.spawn(async move |weak, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(100))
                .await;
            let alive = weak
                .update(cx, |this, cx| {
                    let due = match this.change_inbox.as_ref() {
                        Some(inbox) => this.controller.consume_change_refresh(inbox),
                        None => false,
                    };
                    let prompt_changed = this.pairing_inbox.as_ref().is_some_and(|inbox| {
                        inbox
                            .take_pending()
                            .is_some_and(|pending| this.pairing_ui.sync(&pending))
                    });
                    // The worker publishes pass failures on a watch channel; surface
                    // a changed status in the same banner without waiting for a reset.
                    let latest_status = this.hosted.status_message();
                    let status_changed = latest_status != this.api_unavailable;
                    if status_changed {
                        this.api_unavailable = latest_status;
                    }
                    if due {
                        this.refresh_async(cx);
                        cx.notify();
                    } else if status_changed {
                        cx.notify();
                    }
                    if prompt_changed {
                        cx.notify();
                    }
                })
                .is_ok();
            if !alive {
                break;
            }
        })
        .detach();
    }

    fn apply_settings_task(
        cx: &Context<Self>,
        task: SettingsTask,
        action: SettingsAction,
        notice: Option<&'static str>,
    ) {
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok(state) => {
                        // The controller's live typography is the authority; a
                        // snapshot only seeds it while no persist is pending.
                        this.controller
                            .sync_reader_settings(state.reader_font_size, state.reader_line_width);
                        if action.rebuilds_command_editor() {
                            this.settings_ui.section_commands = SectionCommandsState::from_commands(
                                this.controller.sections(),
                                &state.section_commands,
                            );
                        }
                        this.settings_ui.apply_success(action, state, notice);
                    }
                    Err(error) => this.settings_ui.apply_failure(error.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn refresh_settings_async(&mut self, cx: &Context<Self>) {
        let Some(settings) = self.hosted.settings().cloned() else {
            self.settings_ui
                .apply_failure("settings are unavailable because config.json could not be loaded");
            return;
        };
        let task = cx
            .background_executor()
            .spawn(async move { settings.refresh().await });
        Self::apply_settings_task(cx, task, SettingsAction::Refresh, None);
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        if self.controller.view() != View::Settings {
            self.exit_reader_async(View::Settings, cx);
        }
        Self::refresh_settings_async(self, cx);
        self.refresh_backup_async(cx);
    }

    /// Reload the Backup card when Settings opens.
    ///
    /// This is refresh-only. The once-a-minute timer is the single daily path,
    /// so opening Settings can never start a backup beside it. A CLI backup or
    /// a backup from another process still becomes visible without restarting.
    /// The background read is merged with [`BackupState::apply_refresh`], which
    /// refuses while a run owns the card; a read failure is recorded only when
    /// no run is active.
    fn refresh_backup_async(&self, cx: &Context<Self>) {
        if self.backup_ui.running {
            return;
        }
        let service = self.backup_service();
        let task = cx
            .background_executor()
            .spawn(async move { service.snapshot() });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok(snapshot) => {
                        this.backup_ui.apply_refresh(&snapshot);
                    }
                    Err(error) => this.backup_ui.apply_refresh_failure(error.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn open_review(&mut self, cx: &mut Context<Self>) {
        if self.controller.view() != View::Review {
            self.exit_reader_async(View::Review, cx);
        }
        self.refresh_async(cx);
    }

    fn apply_review_decision(cx: &Context<Self>, task: ReviewTask, ticket: ReviewTicket) {
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((ticket, refresh)) => {
                        this.controller
                            .apply_review_decision_result(ticket, refresh)
                            .ok();
                    }
                    Err(error) => {
                        this.controller
                            .apply_review_decision_result(ticket, Err(error))
                            .ok();
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn review_decide_async(&self, ticket: Option<ReviewTicket>, cx: &mut Context<Self>) {
        let Some(ticket) = ticket else {
            cx.notify();
            return;
        };
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            let refresh = background::review_decision(&service, ticket.decision, &moment, now);
            Ok((ticket, refresh))
        });
        Self::apply_review_decision(cx, task, ticket);
    }

    pub(crate) fn review_accept_async(&mut self, cx: &mut Context<Self>) {
        let ticket = self.controller.prepare_review_accept();
        self.review_decide_async(ticket, cx);
    }

    pub(crate) fn review_reject_async(&mut self, cx: &mut Context<Self>) {
        let ticket = self.controller.prepare_review_reject();
        self.review_decide_async(ticket, cx);
    }

    pub(crate) fn review_confirm_delete_async(&mut self, cx: &mut Context<Self>) {
        let ticket = self.controller.prepare_review_delete();
        self.review_decide_async(ticket, cx);
    }

    pub(crate) fn review_trigger_async(&mut self, kind: RunKind, cx: &mut Context<Self>) {
        let Some(section) = self.controller.review_section() else {
            let error = DesktopError::NoSection;
            self.controller.report_error(&error);
            cx.notify();
            return;
        };
        let Some(trigger) = self.controller.run_trigger() else {
            let error = DesktopError::RunTriggerUnavailable;
            self.controller.report_error(&error);
            cx.notify();
            return;
        };
        let section_id = section.id;
        let task = cx
            .background_executor()
            .spawn(async move { trigger.trigger(kind, section_id) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let run_id = weak
                .update(cx, |this, cx| {
                    this.controller.apply_trigger_result(kind, &section, result);
                    let run_id = this.controller.review().run.as_ref().and_then(|notice| {
                        if let RunNotice::Running { run_id, .. } = notice {
                            Some(*run_id)
                        } else {
                            None
                        }
                    });
                    if run_id.is_some() {
                        this.refresh_async(cx);
                    }
                    cx.notify();
                    run_id
                })
                .ok()
                .flatten();
            let Some(run_id) = run_id else {
                return;
            };
            let store = weak.update(cx, |this, _| this.controller.store()).ok();
            let Some(store) = store else {
                return;
            };
            let deadline = std::time::Instant::now() + REVIEW_RUN_POLL_DEADLINE;
            loop {
                if std::time::Instant::now() >= deadline {
                    weak.update(cx, |this, cx| {
                        this.controller.expire_run_notice(run_id);
                        this.refresh_async(cx);
                        cx.notify();
                    })
                    .ok();
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(200))
                    .await;
                let read_store = SharedArc::clone(&store);
                let task = cx
                    .background_executor()
                    .spawn(async move { read_store.get_run(run_id) });
                let run = task.await;
                let keep_polling = weak
                    .update(cx, |this, cx| {
                        if let Ok(Some(run)) = run {
                            match this.controller.apply_run_update(&run) {
                                RunUpdate::Running => true,
                                RunUpdate::Terminal | RunUpdate::Stale => {
                                    // A terminal row or a replaced/old run both need
                                    // a fresh queue snapshot.
                                    this.refresh_async(cx);
                                    cx.notify();
                                    false
                                }
                            }
                        } else {
                            // A failed poll cannot confirm the run: clear the
                            // stale banner and refresh the queue instead of
                            // polling a row that may never appear.
                            this.controller.abandon_run_notice(run_id);
                            this.refresh_async(cx);
                            cx.notify();
                            false
                        }
                    })
                    .unwrap_or(false);
                if !keep_polling {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn settings_begin_port_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_ui.begin_port_edit();
        window.focus(&self.settings_port_focus);
        cx.notify();
    }

    pub(crate) fn settings_cancel_port_edit(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.cancel_port_edit();
        cx.notify();
    }

    fn settings_port_key(&mut self, key: &str, cx: &mut Context<Self>) {
        match self.settings_ui.port_key(key) {
            PortKeyAction::Save(port) => self.settings_save_port(port, cx),
            PortKeyAction::None | PortKeyAction::Invalid | PortKeyAction::Cancel => cx.notify(),
        }
    }

    pub(crate) fn settings_set_port_async(&mut self, cx: &mut Context<Self>) {
        match self.settings_ui.port_key("Enter") {
            PortKeyAction::Save(port) => self.settings_save_port(port, cx),
            PortKeyAction::None | PortKeyAction::Invalid | PortKeyAction::Cancel => cx.notify(),
        }
    }

    fn settings_save_port(&mut self, port: u16, cx: &mut Context<Self>) {
        let Some(settings) = self.hosted.settings().cloned() else {
            self.settings_ui.apply_failure("settings are unavailable");
            cx.notify();
            return;
        };
        let notice = lestuds_desktop::settings::port_saved_notice(
            port,
            self.hosted.addr().map(|a| a.port()),
        );
        let task = cx
            .background_executor()
            .spawn(async move { settings.set_port(port).await });
        Self::apply_settings_task(cx, task, SettingsAction::Port, Some(notice));
    }

    pub(crate) fn settings_request_rotate(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.request_rotate();
        cx.notify();
    }

    pub(crate) fn settings_cancel_rotate(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.cancel_rotate();
        cx.notify();
    }

    pub(crate) fn settings_rotate_async(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = self.hosted.settings().cloned() else {
            self.settings_ui.apply_failure("settings are unavailable");
            cx.notify();
            return;
        };
        let notice = lestuds_desktop::settings::rotate_success_notice(self.hosted.addr().is_some());
        let task = cx
            .background_executor()
            .spawn(async move { settings.rotate_token(true).await });
        Self::apply_settings_task(cx, task, SettingsAction::Rotate, Some(notice));
    }

    pub(crate) fn settings_remove_origin_async(&mut self, origin: String, cx: &mut Context<Self>) {
        let Some(settings) = self.hosted.settings().cloned() else {
            self.settings_ui.apply_failure("settings are unavailable");
            cx.notify();
            return;
        };
        let notice =
            lestuds_desktop::settings::remove_origin_success_notice(self.hosted.addr().is_some());
        let task = cx
            .background_executor()
            .spawn(async move { settings.remove_origin(&origin).await });
        Self::apply_settings_task(cx, task, SettingsAction::RemoveOrigin, Some(notice));
    }

    pub(crate) fn settings_toggle_auto_file(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Some(settings) = self.hosted.settings().cloned() else {
            self.settings_ui.apply_failure("settings are unavailable");
            cx.notify();
            return;
        };
        let task = cx
            .background_executor()
            .spawn(async move { settings.set_auto_file(enabled).await });
        let notice = if enabled {
            "Auto-file enabled for new captures."
        } else {
            "New captures will land in the inbox."
        };
        Self::apply_settings_task(cx, task, SettingsAction::AutoFile, Some(notice));
    }

    /// Persist the reader typography already applied in the controller.
    ///
    /// The controller changes the size/width synchronously so the open reader
    /// re-renders immediately; this only writes both values through the shared
    /// config lock on the background executor.
    pub(crate) fn persist_reader_settings(&mut self, cx: &mut Context<Self>) {
        let Some(values) = self.controller.request_reader_persist() else {
            return;
        };
        self.spawn_reader_persist(values, cx);
    }

    /// Write one typography value; the next queued value follows on completion.
    ///
    /// Exactly one write is in flight, so disk always ends on the controller's
    /// newest value. This never uses a settings refresh, so a half-edited
    /// section command survives.
    fn spawn_reader_persist(
        &mut self,
        (font, width): (
            lestuds_store::config::ReaderFontSize,
            lestuds_store::config::ReaderLineWidth,
        ),
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = self.hosted.settings().cloned() else {
            self.controller.finish_reader_persist();
            self.settings_ui
                .apply_failure("Reader settings could not be saved: settings are unavailable.");
            cx.notify();
            return;
        };
        let task: SettingsTask = cx.background_executor().spawn(async move {
            settings.set_reader_font_size(font).await?;
            settings.set_reader_line_width(width).await
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                let next = this.controller.finish_reader_persist();
                match result {
                    Ok(state) => this.settings_ui.apply_success(
                        SettingsAction::ReaderTypography,
                        state,
                        Some("Reader typography saved."),
                    ),
                    Err(error) => this.settings_ui.apply_failure(error.to_string()),
                }
                if let Some(next) = next {
                    this.spawn_reader_persist(next, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn settings_set_reader_font(
        &mut self,
        size: lestuds_store::config::ReaderFontSize,
        cx: &mut Context<Self>,
    ) {
        self.controller.set_reader_font_size(size);
        self.persist_reader_settings(cx);
        cx.notify();
    }

    pub(crate) fn settings_set_reader_width(
        &mut self,
        width: lestuds_store::config::ReaderLineWidth,
        cx: &mut Context<Self>,
    ) {
        self.controller.set_reader_line_width(width);
        self.persist_reader_settings(cx);
        cx.notify();
    }

    /// Toggle one lane's focus from the Settings star.
    pub(crate) fn settings_toggle_section_focus(&mut self, section: SectionId, cx: &Context<Self>) {
        let Some(next) = self.controller.focus_toggle_request(section) else {
            return;
        };
        self.spawn_focus(next.value(), cx);
    }

    pub(crate) fn settings_copy_token(&mut self, cx: &mut Context<Self>) {
        let Some(settings) = self.hosted.settings().cloned() else {
            self.settings_ui.apply_failure("settings are unavailable");
            cx.notify();
            return;
        };
        let task = cx
            .background_executor()
            .spawn(async move { settings.token_for_clipboard().await });
        cx.spawn(async move |weak, cx| {
            let token = task.await;
            weak.update(cx, |this, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(token));
                this.settings_ui
                    .apply_copy_success("Token copied to the clipboard.");
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn settings_begin_command_edit(
        &mut self,
        field: CommandField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.begin_command_edit(field);
        window.focus(&self.settings_command_focus);
        cx.notify();
    }

    fn settings_command_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        match self.settings_ui.section_commands.input_key(key) {
            CommandKeyAction::Save(field) => self.settings_save_command_async(field, cx),
            CommandKeyAction::Cancel => {
                window.focus(&self.root_focus);
                cx.notify();
            }
            CommandKeyAction::None => cx.notify(),
        }
    }

    pub(crate) fn settings_save_command_async(
        &mut self,
        field: CommandField,
        cx: &mut Context<Self>,
    ) {
        match self.settings_ui.section_commands.save_request(field) {
            CommandSave::Apply(input) => self.settings_save_command(field, input, cx),
            CommandSave::NoChange => {
                self.settings_ui.section_commands.set_row_notice(
                    field,
                    "No changes to save; the stored command is unchanged.",
                );
                cx.notify();
            }
        }
    }

    pub(crate) fn settings_paste_command(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.settings_ui.section_commands.append_text(&text);
        }
        cx.notify();
    }

    pub(crate) fn settings_clear_command_async(
        &mut self,
        field: CommandField,
        cx: &mut Context<Self>,
    ) {
        self.settings_save_command(field, String::new(), cx);
    }

    fn settings_save_command(
        &mut self,
        field: CommandField,
        input: String,
        cx: &mut Context<Self>,
    ) {
        let Some(settings) = self.hosted.settings().cloned() else {
            self.settings_ui
                .section_commands
                .set_row_error(field, "settings are unavailable");
            cx.notify();
            return;
        };
        let sections = self.controller.sections().to_vec();
        let task: SectionCommandsTask = cx.background_executor().spawn(async move {
            settings
                .save_section_command(&sections, field, &input)
                .await
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok(state) => {
                        let name = state
                            .row(field.section)
                            .map_or_else(|| "section".to_owned(), |row| row.name.clone());
                        let argv = state
                            .row(field.section)
                            .map(|row| row.argv(field.kind).to_vec());
                        if let Some(argv) = argv {
                            this.settings_ui.apply_saved_command(
                                field,
                                argv,
                                format!(
                                    "{} command saved for {name}.",
                                    command_kind_label(field.kind)
                                ),
                            );
                        }
                    }
                    Err(error) => this
                        .settings_ui
                        .section_commands
                        .set_row_error(field, error.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn apply_background<T: 'static>(
        cx: &Context<Self>,
        task: Task<Result<T, DesktopError>>,
        apply: impl FnOnce(&mut Self, T) + 'static,
    ) {
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok(value) => apply(this, value),
                    Err(error) => this.controller.report_background_error(&error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn refresh_async(&mut self, cx: &Context<Self>) {
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let generation = self.controller.begin_refresh();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::collect(&service, &moment, now).map(|refresh| (generation, refresh))
        });
        Self::apply_background(cx, task, |this, (generation, refresh)| {
            if this
                .controller
                .apply_refresh_generation(generation, refresh)
            {
                this.controller.clear_error();
            }
        });
    }

    pub(crate) fn capture_async(&mut self, cx: &Context<Self>) {
        let url = self.controller.url_input().trim().to_owned();
        if url.is_empty() {
            self.controller.cancel_url_edit();
            return;
        }
        if !self.controller.begin_capture() {
            return;
        }
        let generation = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::capture(&service, &url, &moment, now)
                .map(|(outcome, refresh)| (outcome, refresh, generation))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((outcome, refresh, generation)) => {
                        this.controller
                            .apply_capture_commit(generation, outcome, refresh);
                        this.extract_after_capture(cx);
                    }
                    Err(error) => {
                        this.controller.fail_capture(generation, &error);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn extract_after_capture(&mut self, cx: &Context<Self>) {
        let generation = self.controller.begin_extraction();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let gate = self.controller.extraction_gate();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            Ok::<_, DesktopError>(background::extract_and_refresh_gated(
                &service,
                &moment,
                now,
                MAX_EXTRACTION_JOBS,
                &gate,
            ))
        });
        Self::apply_extraction_task(cx, task, generation);
    }

    pub(crate) fn extract_async(&mut self, cx: &Context<Self>) {
        let generation = self.controller.begin_extraction();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let gate = self.controller.extraction_gate();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            Ok::<_, DesktopError>(background::extract_and_refresh_gated(
                &service,
                &moment,
                now,
                MAX_EXTRACTION_JOBS,
                &gate,
            ))
        });
        Self::apply_extraction_task(cx, task, generation);
    }

    fn apply_extraction_task(
        cx: &Context<Self>,
        task: ExtractionTask,
        generation: ExtractionTicket,
    ) {
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((report, refresh)) => {
                        this.controller
                            .apply_extraction_result(generation, &report, refresh);
                    }
                    Err(error) => {
                        this.controller.report_extraction_error(generation, &error);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn triage_async(
        &mut self,
        id: ItemId,
        section: String,
        estimate: Option<u32>,
        cx: &Context<Self>,
    ) {
        if !self.controller.palette_triage_pointer_allowed() {
            return;
        }
        if !self.controller.begin_item_action(id) {
            return;
        }
        let generation = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let settings = self.hosted.settings().cloned();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            let (section, refresh) =
                background::triage(&service, id, &section, estimate, &moment, now)?;
            if let Some(settings) = settings {
                let _ = settings.remember_default_section(section.id).await;
            }
            Ok((refresh, generation))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((refresh, generation)) => {
                        this.controller.apply_triage_commit(generation, refresh, id);
                    }
                    Err(error) => {
                        this.controller.report_error_generation(generation, &error);
                    }
                }
                this.controller.finish_item_action(id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn toggle_focus_async(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.controller.require_focus_target() else {
            cx.notify();
            return;
        };
        let Some(next) = self.controller.focus_toggle_request(target) else {
            return;
        };
        self.spawn_focus(next.value(), cx);
    }

    fn spawn_focus(&mut self, next: Option<SectionId>, cx: &Context<Self>) {
        let generation = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::set_focus(&service, next, &moment, now).map(|refresh| (refresh, generation))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((refresh, generation)) => {
                        if let Some(queued) = this
                            .controller
                            .apply_focus_commit(generation, refresh, next)
                        {
                            this.spawn_focus(queued.value(), cx);
                        }
                    }
                    Err(error) => {
                        this.controller.report_focus_error(generation, &error, next);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn move_selected_async(
        &mut self,
        direction: lestuds_store::MoveDirection,
        cx: &Context<Self>,
    ) {
        let Some(id) = self.controller.selected_bench_id() else {
            return;
        };
        let generation = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::move_item(&service, id, direction, &moment, now)
                .map(|(outcome, refresh)| (outcome, refresh, generation, id))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((outcome, refresh, generation, id)) => {
                        this.controller.apply_move_commit(
                            generation,
                            refresh,
                            id,
                            outcome,
                            Some(id),
                        );
                    }
                    Err(error) => {
                        this.controller.report_move_error(generation, &error);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn triage_batch_async(
        &mut self,
        section: SectionId,
        from_pointer: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.controller.require_inbox_batch() {
            self.controller.fail_palette_triage(None, &[]);
            cx.notify();
            return;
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
            cx.notify();
            return;
        };
        if !self
            .controller
            .prepare_triage_batch_submit(section, from_pointer)
        {
            cx.notify();
            return;
        }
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
        let now = OffsetDateTime::now_utc();
        let settings = self.hosted.settings().cloned();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::triage_many(&service, &ids, &name, None, settings.as_ref(), &moment, now)
                .await
                .map(|(_, _, refresh)| (refresh, generation, old_index))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((refresh, generation, old_index)) => {
                        let applied = this.controller.apply_triage_many_commit(
                            generation,
                            refresh,
                            &committed,
                            requested_selection,
                            old_index,
                            request_picker_generation,
                        );
                        if !applied {
                            // The write landed but a newer action superseded
                            // this snapshot; reload the normal collections.
                            this.refresh_async(cx);
                        }
                    }
                    Err(error) => {
                        this.controller
                            .fail_palette_triage(Some(generation), &committed);
                        this.controller.report_error_generation(generation, &error);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn open_async(&mut self, cx: &Context<Self>) {
        let Some(id) = self.controller.selected_bench_id() else {
            return;
        };
        let medium = self.controller.bench().row(id).map(|row| row.medium);
        if medium.is_some_and(|medium| medium != lestuds_core::Medium::Article) {
            self.open_detail_async(id, cx);
            return;
        }
        if !self.controller.begin_item_action(id) {
            return;
        }
        let generation = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::open(&service, id, &moment, now)
                .map(|(snapshot, refresh)| (snapshot, refresh, generation))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((snapshot, refresh, generation)) => {
                        let open_id = snapshot.item.id;
                        let progress = snapshot.progress;
                        if this
                            .controller
                            .apply_open_commit(generation, snapshot, refresh)
                        {
                            this.scroll.set_offset(point(px(0.0), px(0.0)));
                            this.restore_for = Some((open_id, progress));
                        }
                    }
                    Err(error) => {
                        this.controller.report_error_generation(generation, &error);
                    }
                }
                this.controller.finish_item_action(id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Load one non-article item's detail screen off the render thread.
    pub(crate) fn open_detail_async(&mut self, id: ItemId, cx: &Context<Self>) {
        if !self.controller.begin_item_action(id) {
            return;
        }
        let generation = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task: DetailTask = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::detail(&service, id, &moment, now)
                .map(|(snapshot, refresh)| (snapshot, refresh, generation))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((snapshot, refresh, generation)) => {
                        this.controller
                            .apply_detail_commit(generation, snapshot, refresh);
                        this.restore_for = None;
                    }
                    Err(error) => {
                        this.controller.report_error_generation(generation, &error);
                    }
                }
                this.controller.finish_item_action(id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Persist the active detail field off the render thread.
    pub(crate) fn detail_save_async(&mut self, cx: &mut Context<Self>) {
        let Some(write) = self.controller.prepare_detail_write() else {
            cx.notify();
            return;
        };
        let id = write.id();
        if !self.controller.begin_item_action(id) {
            return;
        }
        let generation = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task: DetailTask = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            let (snapshot, refresh) = match write {
                DetailWrite::PositionHint { id, hint } => background::detail_set_position_hint(
                    &service,
                    id,
                    Some(hint.as_str()),
                    &moment,
                    now,
                )?,
                DetailWrite::Pages { id, page, total } => {
                    background::detail_set_pages(&service, id, page, total, &moment, now)?
                }
                DetailWrite::Notes { id, notes } => {
                    background::detail_set_notes(&service, id, Some(notes.as_str()), &moment, now)?
                }
            };
            Ok((snapshot, refresh, generation))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((snapshot, refresh, generation)) => {
                        this.controller
                            .apply_detail_write_commit(generation, snapshot, refresh);
                    }
                    Err(error) => this.controller.report_detail_error(&error),
                }
                this.controller.finish_item_action(id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Mark a video or paper watched/read off the render thread.
    pub(crate) fn detail_mark_consumed_async(&mut self, cx: &Context<Self>) {
        let Some(id) = self.controller.detail_item() else {
            return;
        };
        if !self.controller.can_mark_consumed() {
            return;
        }
        if !self.controller.begin_item_action(id) {
            return;
        }
        let generation = self.controller.begin_action();
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task: DetailTask = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::detail_mark_consumed(&service, id, &moment, now)
                .map(|(snapshot, refresh)| (snapshot, refresh, generation))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((snapshot, refresh, generation)) => {
                        this.controller
                            .apply_detail_write_commit(generation, snapshot, refresh);
                    }
                    Err(error) => this.controller.report_detail_error(&error),
                }
                this.controller.finish_item_action(id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Open the detail item's URL in the system browser or PDF viewer.
    ///
    /// Only `http`/`https` links are opened. The opener runs on the background
    /// executor and is waited on there, so the child is reaped and the UI
    /// thread never blocks on a process.
    pub(crate) fn detail_open_external(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.controller.detail_external_target() else {
            cx.notify();
            return;
        };
        let task = cx.background_executor().spawn(async move {
            std::process::Command::new("open")
                .arg(&url)
                .status()
                .map_err(|error| error.to_string())
                .and_then(|status| {
                    if status.success() {
                        Ok(())
                    } else {
                        Err(format!("open exited with {status}"))
                    }
                })
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.controller.clear_error(),
                    Err(error) => this
                        .controller
                        .report_message_error(format!("Could not open externally: {error}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// Debounce palette typing and run the newest query off the render thread.
    pub(crate) fn schedule_search(&self, cx: &Context<Self>) {
        if !self.controller.search_palette_open()
            || self.controller.search_palette().query.trim().is_empty()
        {
            return;
        }
        let revision = self.controller.search_revision();
        let delay = std::time::Duration::from_millis(
            u64::try_from(SEARCH_DEBOUNCE.whole_milliseconds()).unwrap_or(120),
        );
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(delay).await;
            weak.update(cx, |this, cx| {
                if this.controller.search_palette_open()
                    && this.controller.search_revision() == revision
                {
                    this.search_palette_async(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Run the current palette query on the background executor.
    pub(crate) fn search_palette_async(&self, cx: &Context<Self>) {
        if !self.controller.search_palette_open() {
            return;
        }
        let query = self.controller.search_palette().query.clone();
        if query.trim().is_empty() {
            return;
        }
        let revision = self.controller.search_revision();
        let home = self.controller.home().to_path_buf();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::search(&service, &query, SEARCH_LIMIT).map(|rows| (revision, rows))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((revision, rows)) => {
                        this.controller.apply_search_results(revision, rows);
                    }
                    Err(error) => {
                        this.controller
                            .apply_search_error(revision, error.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Route Enter on the selected palette result.
    pub(crate) fn search_activate_async(&mut self, cx: &mut Context<Self>) {
        match self.controller.prepare_search_activation() {
            None => {}
            Some(SearchActivation::Detail(id)) => {
                // Leaving the reader for a detail screen goes through the
                // normal close path so its progress is not lost.
                self.record_scroll_now();
                let write = self
                    .controller
                    .close_reader_for_palette(OffsetDateTime::now_utc());
                if let Some(write) = write {
                    self.flush_progress_async(write, cx);
                }
                self.controller.dismiss_search();
                self.restore_for = None;
                self.open_detail_async(id, cx);
                return;
            }
            Some(SearchActivation::Reader(id)) => {
                if !self.controller.begin_item_action(id) {
                    return;
                }
                let generation = self.controller.begin_action();
                let home = self.controller.home().to_path_buf();
                let moment = self.controller.moment();
                let now = OffsetDateTime::now_utc();
                self.record_scroll_now();
                let write = self.controller.close_reader_for_palette(now);
                let task = cx.background_executor().spawn(async move {
                    let service = DesktopService::open(&home)?;
                    background::save_progress(&service, write)?;
                    background::open(&service, id, &moment, now)
                        .map(|(snapshot, refresh)| (snapshot, refresh, generation))
                });
                cx.spawn(async move |weak, cx| {
                    let result = task.await;
                    weak.update(cx, |this, cx| {
                        match result {
                            Ok((snapshot, refresh, generation)) => {
                                let open_id = snapshot.item.id;
                                let progress = snapshot.progress;
                                if this
                                    .controller
                                    .apply_open_commit(generation, snapshot, refresh)
                                {
                                    this.controller.dismiss_search();
                                    this.scroll.set_offset(point(px(0.0), px(0.0)));
                                    this.restore_for = Some((open_id, progress));
                                }
                            }
                            Err(error) => {
                                this.controller.report_error_generation(generation, &error);
                            }
                        }
                        this.controller.finish_item_action(id);
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
                return;
            }
        }
        cx.notify();
    }

    /// Complete the selected palette result.
    pub(crate) fn search_complete_async(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.controller.search_palette().selected else {
            cx.notify();
            return;
        };
        if !self.controller.begin_item_action(id) {
            return;
        }
        let generation = self.controller.begin_action();
        let old_index = self.controller.bench_position(id);
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        self.record_scroll_now();
        let write = self.controller.close_reader_for_palette_item(id, now);
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::complete(&service, id, write, &moment, now)
                .map(|refresh| (refresh, generation))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((refresh, generation)) => {
                        if this
                            .controller
                            .apply_complete_commit(generation, refresh, old_index)
                        {
                            this.controller.remove_search_result(id);
                        }
                    }
                    Err(error) => {
                        this.controller.report_error_generation(generation, &error);
                    }
                }
                this.controller.finish_item_action(id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Paste clipboard text into the palette query.
    pub(crate) fn paste_search(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            if self.controller.append_search_text(&text) {
                self.schedule_search(cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn complete_async(&mut self, cx: &Context<Self>) {
        let view = self.controller.view();
        if matches!(view, View::Inbox) {
            return;
        }
        let Some(id) = self.controller.selected_id() else {
            return;
        };
        if !self.controller.begin_item_action(id) {
            return;
        }
        let generation = self.controller.begin_action();
        let old_index = self.controller.bench_position(id);
        let now = OffsetDateTime::now_utc();
        let write = if view == View::Reader {
            self.record_scroll_now();
            self.controller.begin_close_reader(now)
        } else {
            None
        };
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            let refresh = background::complete(&service, id, write, &moment, now)?;
            Ok((refresh, old_index, generation))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((refresh, old_index, generation)) => {
                        if this
                            .controller
                            .apply_complete_commit(generation, refresh, old_index)
                        {
                            if view == View::Detail {
                                this.controller.close_detail();
                            }
                            this.restore_for = None;
                        }
                    }
                    Err(error) => {
                        this.controller.report_error_generation(generation, &error);
                    }
                }
                this.controller.finish_item_action(id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn snooze_async(&mut self, cx: &Context<Self>) {
        let view = self.controller.view();
        if matches!(view, View::Inbox) {
            return;
        }
        let Some(id) = self.controller.selected_id() else {
            return;
        };
        if !self.controller.begin_item_action(id) {
            return;
        }
        let generation = self.controller.begin_action();
        let old_index = self.controller.bench_position(id);
        let now = OffsetDateTime::now_utc();
        let until = now + SNOOZE_WINDOW;
        let write = if view == View::Reader {
            self.record_scroll_now();
            self.controller.begin_close_reader(now)
        } else {
            None
        };
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            let refresh = background::snooze(&service, id, until, write, &moment, now)?;
            Ok((refresh, old_index, generation))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((refresh, old_index, generation)) => {
                        if this
                            .controller
                            .apply_snooze_commit(generation, refresh, old_index)
                        {
                            this.restore_for = None;
                        }
                    }
                    Err(error) => {
                        this.controller.report_error_generation(generation, &error);
                    }
                }
                this.controller.finish_item_action(id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn exit_reader_async(&mut self, target: View, cx: &mut Context<Self>) {
        if self.controller.view() != View::Reader {
            self.controller.set_view(target);
            cx.notify();
            return;
        }
        let generation = self.controller.begin_action();
        let now = OffsetDateTime::now_utc();
        self.record_scroll_now();
        let write = self.controller.begin_close_reader_to(target, now);
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::close_reader(&service, write, &moment, now)
                .map(|refresh| (refresh, generation))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((refresh, generation)) => {
                        if this
                            .controller
                            .apply_close_reader_commit(generation, refresh, target)
                        {
                            this.restore_for = None;
                        }
                    }
                    Err(error) => {
                        this.controller.report_error_generation(generation, &error);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn close_reader_async(&mut self, cx: &mut Context<Self>) {
        self.exit_reader_async(View::Bench, cx);
    }

    fn flush_progress_async(&self, write: ProgressWrite, cx: &Context<Self>) {
        let home = self.controller.home().to_path_buf();
        let task_write = write.clone();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::save_progress(&service, Some(task_write))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        let next = this
                            .controller
                            .confirm_progress(&write, OffsetDateTime::now_utc());
                        if let Some(next) = next {
                            this.flush_progress_async(next, cx);
                        }
                    }
                    Err(error) => {
                        this.controller.cancel_progress(&write);
                        this.controller.report_error(&error);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn schedule_scroll_flush(&mut self, cx: &Context<Self>) {
        self.scroll_generation = self.scroll_generation.wrapping_add(1);
        let generation = self.scroll_generation;
        let record = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(50));
        cx.spawn(async move |weak, cx| {
            record.await;
            weak.update(cx, |this, cx| {
                if this.scroll_generation != generation {
                    return;
                }
                this.record_scroll_now();
                Self::schedule_progress_tick(generation, cx);
            })
            .ok();
        })
        .detach();
    }

    fn record_scroll_now(&mut self) {
        if self.controller.view() != View::Reader {
            return;
        }
        let max = self.scroll.max_offset().height;
        if max <= px(0.0) {
            return;
        }
        let fraction = (-self.scroll.offset().y / max).clamp(0.0, 1.0);
        let now = OffsetDateTime::now_utc();
        self.controller.record_scroll(f64::from(fraction), now).ok();
    }

    fn schedule_progress_tick(generation: u64, cx: &Context<Self>) {
        let debounce = std::time::Duration::from_millis(
            u64::try_from(SCROLL_DEBOUNCE.whole_milliseconds()).unwrap_or(500),
        );
        let timer = cx.background_executor().timer(debounce);
        cx.spawn(async move |weak, cx| {
            timer.await;
            weak.update(cx, |this, cx| {
                if this.scroll_generation != generation {
                    return;
                }
                let now = OffsetDateTime::now_utc();
                if let Some(write) = this.controller.take_tick_write(now) {
                    this.flush_progress_async(write, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn restore_scroll(&mut self, window: &Window) {
        let Some((id, progress)) = self.restore_for else {
            return;
        };
        if self.controller.reader_id() != Some(id) {
            self.restore_for = None;
            return;
        }
        let max = self.scroll.max_offset().height;
        if max > px(0.0) {
            // Scroll offsets are f32 pixels; the persisted fraction is bounded
            // to [0, 1], so this narrowing cannot lose meaningful precision.
            #[allow(clippy::cast_possible_truncation)]
            let fraction = progress.clamp(0.0, 1.0) as f32;
            self.scroll.set_offset(point(px(0.0), -(max * fraction)));
            self.restore_for = None;
            self.restore_frames = 0;
        } else if self.restore_frames < 2 {
            // Layout has not run yet; ask for the next frame and retry then.
            self.restore_frames = self.restore_frames.saturating_add(1);
            window.request_animation_frame();
        } else {
            // The document is not scrollable (or never laid out); the persisted
            // fraction stays authoritative and there is nothing to offset.
            self.restore_for = None;
            self.restore_frames = 0;
        }
    }

    /// Run a calendar prefill off the UI thread, if one is allowed right now.
    ///
    /// The provider spawns the helper process, so it only ever runs on the
    /// background executor; the shell applies the finished outcome here.
    pub(crate) fn calendar_prefill_async(&mut self, trigger: CalendarTrigger, cx: &Context<Self>) {
        let now = OffsetDateTime::now_utc();
        let Some(ticket) = self.controller.begin_calendar_prefill(trigger, now) else {
            return;
        };
        let provider = SharedArc::clone(&self.calendar);
        let task = cx
            .background_executor()
            .spawn(async move { background::calendar_prefill(&*provider, now) });
        Self::apply_calendar_task(cx, ticket, task);
    }

    fn apply_calendar_task(
        cx: &Context<Self>,
        ticket: CalendarTicket,
        task: Task<CalendarOutcome>,
    ) {
        cx.spawn(async move |weak, cx| {
            let outcome = task.await;
            weak.update(cx, |this, cx| {
                match this.controller.apply_calendar_outcome(ticket, &outcome) {
                    CalendarApplied::MomentChanged => this.refresh_async(cx),
                    CalendarApplied::Recorded | CalendarApplied::Dropped => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Toggle the calendar opt-in from Settings.
    ///
    /// The controller flips at once so the card and in-flight results react
    /// immediately; the flag is then saved under the config lock, and a failed
    /// save restores the exact earlier state. Turning it on asks for access only after
    /// the save succeeds, the
    /// only call that may show the system prompt.
    pub(crate) fn settings_toggle_calendar(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.calendar_saving || enabled == self.controller.calendar_enabled() {
            return;
        }
        let Some(settings) = self.hosted.settings().cloned() else {
            self.settings_ui.apply_failure("settings are unavailable");
            cx.notify();
            return;
        };
        let toggle = self
            .controller
            .toggle_calendar(enabled, OffsetDateTime::now_utc());
        self.calendar_saving = true;
        let save = cx
            .background_executor()
            .spawn(async move { settings.set_calendar_awareness(enabled).await });
        cx.spawn(async move |weak, cx| {
            let result = save.await;
            weak.update(cx, |this, cx| {
                this.calendar_saving = false;
                let now = OffsetDateTime::now_utc();
                let saved = result.is_ok();
                match result {
                    Ok(state) => {
                        this.settings_ui
                            .apply_success(SettingsAction::Calendar, state, None);
                    }
                    Err(error) => this.settings_ui.apply_failure(error.to_string()),
                }
                // The access request (the only call that may prompt) starts
                // here, after the save, and only for a still-current opt-in.
                match this.controller.finish_calendar_save(&toggle, saved, now) {
                    CalendarSave::Request(ticket) => {
                        let provider = SharedArc::clone(&this.calendar);
                        let task = cx
                            .background_executor()
                            .spawn(async move { background::calendar_opt_in(&*provider, now) });
                        Self::apply_calendar_task(cx, ticket, task);
                    }
                    CalendarSave::Recheck(ticket) => {
                        let provider = SharedArc::clone(&this.calendar);
                        let task = cx
                            .background_executor()
                            .spawn(async move { background::calendar_prefill(&*provider, now) });
                        Self::apply_calendar_task(cx, ticket, task);
                    }
                    CalendarSave::Nothing => {}
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn set_minutes_filter(&mut self, minutes: Option<u32>, cx: &mut Context<Self>) {
        self.controller.set_minutes_manual(minutes);
        self.refresh_async(cx);
        cx.notify();
    }

    pub(crate) fn set_place_filter(&mut self, place: Place, cx: &mut Context<Self>) {
        self.controller.set_place(place);
        self.refresh_async(cx);
        cx.notify();
    }

    pub(crate) fn cycle_section_filter(&mut self, cx: &mut Context<Self>) {
        self.controller.cycle_section();
        self.refresh_async(cx);
        cx.notify();
    }

    fn allow_pairing_async(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.pairing_ui.approve() else {
            return;
        };
        let Some(pairing) = self.hosted.pairing().cloned() else {
            self.pairing_ui.fail("pairing is unavailable");
            cx.notify();
            return;
        };
        let task = cx
            .background_executor()
            .spawn(async move { pairing.approve(&prompt.id, OffsetDateTime::now_utc()).await });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.pairing_ui.finish(),
                    Err(error) => this
                        .pairing_ui
                        .fail(format!("could not approve pairing ({error})")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn deny_pairing(&mut self, cx: &mut Context<Self>) {
        let Some(prompt) = self.pairing_ui.deny() else {
            return;
        };
        let denied = match self.hosted.pairing() {
            Some(pairing) => pairing.deny(&prompt.id, OffsetDateTime::now_utc()).is_ok(),
            None => false,
        };
        if denied {
            self.pairing_ui.finish();
        } else {
            self.pairing_ui.fail("could not deny pairing");
        }
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event
            .keystroke
            .key_char
            .clone()
            .unwrap_or_else(|| event.keystroke.key.clone());
        if self.pairing_ui.visible().is_some() {
            if key.eq_ignore_ascii_case("escape") {
                self.deny_pairing(cx);
            }
            return;
        }
        if event.keystroke.modifiers.platform && key == "," {
            self.open_settings(cx);
            return;
        }
        if event.keystroke.modifiers.platform && key.eq_ignore_ascii_case("k") {
            self.controller.toggle_search();
            window.focus(&self.root_focus);
            cx.notify();
            return;
        }
        if self.controller.search_palette_open() {
            if event.keystroke.modifiers.platform && key.eq_ignore_ascii_case("v") {
                self.paste_search(cx);
                return;
            }
            let modifiers = KeyModifiers {
                command: event.keystroke.modifiers.platform,
                control: event.keystroke.modifiers.control,
                alt: event.keystroke.modifiers.alt,
                shift: event.keystroke.modifiers.shift,
            };
            self.record_scroll_now();
            let action = self
                .controller
                .handle_key(&key, false, modifiers, event.is_held);
            if let Some(write) = self.controller.take_deferred_progress_write() {
                self.flush_progress_async(write, cx);
            }
            self.dispatch_key(action, window, cx);
            cx.notify();
            return;
        }
        if self.controller.view() == View::Settings {
            let command_active = self.settings_ui.section_commands.active().is_some();
            if (command_active || self.settings_ui.port_editing)
                && key.eq_ignore_ascii_case("escape")
            {
                self.settings_ui.cancel_edits();
                window.focus(&self.root_focus);
                cx.notify();
            } else if command_active {
                match command_key_route(
                    event.keystroke.modifiers.platform,
                    event.keystroke.modifiers.control,
                    event.keystroke.modifiers.alt,
                    &key,
                ) {
                    CommandKeyRoute::Edit => self.settings_command_key(&key, window, cx),
                    CommandKeyRoute::Paste => self.settings_paste_command(cx),
                    CommandKeyRoute::Ignore => {}
                }
            } else if self.settings_ui.port_editing {
                self.settings_port_key(&key, cx);
            } else if key.eq_ignore_ascii_case("escape") {
                self.controller.set_view(View::Bench);
                window.focus(&self.root_focus);
                cx.notify();
            }
            return;
        }
        let modifiers = KeyModifiers {
            command: event.keystroke.modifiers.platform,
            control: event.keystroke.modifiers.control,
            alt: event.keystroke.modifiers.alt,
            shift: event.keystroke.modifiers.shift,
        };
        if modifiers.command && key.eq_ignore_ascii_case("v") {
            if self.controller.detail_active().is_some() {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.controller.append_detail_text(&text);
                }
                cx.notify();
            } else {
                self.paste_url(window, cx);
            }
            return;
        }
        let editing = self.controller.url_editing();
        let action = self
            .controller
            .handle_key(&key, editing, modifiers, event.is_held);
        self.dispatch_key(action, window, cx);
        cx.notify();
    }

    fn dispatch_key(&mut self, action: KeyAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            KeyAction::None => {}
            KeyAction::RefreshMoment => self.refresh_async(cx),
            KeyAction::CaptureUrl => self.capture_async(cx),
            KeyAction::OpenSelected => self.open_async(cx),
            KeyAction::CompleteSelected => self.complete_async(cx),
            KeyAction::SnoozeSelected => self.snooze_async(cx),
            KeyAction::CloseReader => self.close_reader_async(cx),
            KeyAction::CloseReaderToInbox => self.exit_reader_async(View::Inbox, cx),
            KeyAction::BeginUrlEdit => {
                window.focus(&self.url_focus);
            }
            KeyAction::CancelUrlEdit => {
                self.controller.cancel_url_edit();
                window.focus(&self.root_focus);
            }
            KeyAction::ReviewAccept => self.review_accept_async(cx),
            KeyAction::ReviewReject => self.review_reject_async(cx),
            KeyAction::ReviewConfirmDelete => self.review_confirm_delete_async(cx),
            KeyAction::MoveSelected(direction) => self.move_selected_async(direction, cx),
            KeyAction::ToggleFocus => self.toggle_focus_async(cx),
            KeyAction::TriageBatch(section) => self.triage_batch_async(section, false, cx),
            KeyAction::SearchPalette => self.schedule_search(cx),
            KeyAction::SearchActivate => self.search_activate_async(cx),
            KeyAction::SearchComplete => self.search_complete_async(cx),
            KeyAction::ReaderFontSmaller
            | KeyAction::ReaderFontLarger
            | KeyAction::ReaderWidthNarrower
            | KeyAction::ReaderWidthWider => self.persist_reader_settings(cx),
            KeyAction::OpenDetailExternal => self.detail_open_external(cx),
            KeyAction::MarkDetailConsumed => self.detail_mark_consumed_async(cx),
            KeyAction::SaveDetailField => self.detail_save_async(cx),
        }
    }

    fn paste_url(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.controller.url_editing() {
            self.controller.begin_url_edit();
            window.focus(&self.url_focus);
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.controller.append_url_text(&text);
        }
        cx.notify();
    }

    fn pairing_modal(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let p = palette(cx);
        let prompt = self.pairing_ui.visible()?;
        let busy = self.pairing_ui.is_busy();
        let notice = self.pairing_ui.notice().map(str::to_owned);

        let title_row = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(
                div()
                    .ty(theme::TypeStyle {
                        size: 22.0,
                        line: 28.0,
                        ..theme::ty::SECTION
                    })
                    .child("Connect browser extension"),
            )
            .when(!busy, |row| {
                row.child(action_button("×", "pair-close", cx, |this, cx| {
                    this.deny_pairing(cx);
                }))
            });

        let mut card = ui::overlay(p)
            .flex()
            .flex_col()
            .gap(px(12.0))
            .w(px(540.0))
            .p(px(24.0))
            .child(title_row)
            .child(div().ty(theme::ty::BODY).child(format!(
                "{} wants to connect to Lestuds.",
                prompt.client_name
            )))
            .child(
                div()
                    .ty(theme::ty::META)
                    .text_color(col(p.muted))
                    .child("Only allow this if you started the pairing from that extension."),
            )
            .child(
                div()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(theme::radius::SM))
                    .bg(col(p.inset1))
                    .ty(theme::ty::META)
                    .text_color(col(p.star_text))
                    .child(prompt.origin.clone()),
            );

        if let Some(notice) = notice {
            card = card.child(ui::banner(p, ui::Tone::Error, notice));
        }

        let actions = if busy {
            div()
                .ty(theme::ty::META)
                .text_color(col(p.muted))
                .child("Waiting for Lestuds…")
        } else {
            div()
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(8.0))
                .child(action_button("Deny", "pair-deny", cx, |this, cx| {
                    this.deny_pairing(cx);
                }))
                .child(
                    ui::pill_button(
                        p,
                        ui::ButtonKind::Primary,
                        true,
                        "pair-allow",
                        "Allow",
                        None,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.allow_pairing_async(cx);
                        cx.notify();
                    })),
                )
        };
        card = card.child(actions);

        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(col_a(p.scrim.rgb, p.scrim.alpha))
                .occlude()
                .child(card)
                .into_any_element(),
        )
    }

    /// The right-hand search pill and settings button shared by most bars.
    fn search_and_settings(&self, cx: &Context<Self>) -> AnyElement {
        let p = palette(cx);
        let view = self.controller.view();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .id("search-pill")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(32.0))
                    .w(px(220.0))
                    .pl(px(12.0))
                    .pr(px(6.0))
                    .rounded(px(theme::radius::SM))
                    .bg(col(p.inset0))
                    .ty(theme::ty::META)
                    .text_color(col(p.muted))
                    .cursor_pointer()
                    .child(div().flex_1().child("Search everything"))
                    .child(ui::key_chip(p, "⌘K", ui::ChipKind::Filled))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.controller.toggle_search();
                        window.focus(&this.root_focus);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("open-settings")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(32.0))
                    .rounded(px(theme::radius::SM))
                    .ty(theme::ty::LABEL)
                    .text_color(if view == View::Settings {
                        col(p.text)
                    } else {
                        col(p.muted)
                    })
                    .cursor_pointer()
                    .hover(|style| style.bg(col(p.hover_fill(Level::L0))))
                    .when(view == View::Settings, |element| {
                        element
                            .bg(col(p.raised))
                            .shadow(ui::shadows(p, theme::Elevation::Ep))
                    })
                    .child("⚙")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_settings(cx);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// The app-drawn top bar and the banners under it.
    ///
    /// Drag region (ruling R4, accepted limitation): the bar is 52 px tall, but on this
    /// GPUI rev macOS only drags from the native ~28 pt title strip and
    /// `WindowControlArea::Drag` is a no-op there (fixing it needs `unsafe`, which is
    /// forbidden). The flexible gap between the nav and the right-hand controls is a
    /// double-click zoom target. Revisit on a GPUI upgrade.
    fn header(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let p = palette(cx);
        let view = self.controller.view();
        let error = self.controller.error().map(str::to_owned);
        let notice = self.controller.notice().map(str::to_owned);
        let inbox_count = self.controller.inbox().len();
        let review_count = self.controller.review_total_pending_count();

        let inset = lestuds_desktop::titlebar::leading_inset(window.is_fullscreen());
        let spacer = || {
            div()
                .id("titlebar-spacer")
                .flex_1()
                .h_full()
                .on_click(titlebar_zoom)
        };
        let mut bar = div()
            .window_control_area(gpui::WindowControlArea::Drag)
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .h(px(lestuds_desktop::titlebar::BAR_HEIGHT))
            .pl(px(inset))
            .pr(px(20.0))
            .bg(col(p.ground));

        let tab = |id: &'static str, label: &'static str, count, active, target: View| {
            ui::nav_tab(p, id, label, count, active).on_click(cx.listener(move |this, _, _, cx| {
                if target == View::Review {
                    this.open_review(cx);
                } else {
                    this.exit_reader_async(target, cx);
                }
                cx.notify();
            }))
        };
        bar = bar
            .child(div().w(px(8.0)))
            .child(tab(
                "nav-bench",
                "Bench",
                None,
                view == View::Bench,
                View::Bench,
            ))
            .child(tab(
                "nav-inbox",
                "Inbox",
                Some(inbox_count),
                view == View::Inbox,
                View::Inbox,
            ))
            .child(tab(
                "nav-review",
                "Review",
                Some(review_count),
                view == View::Review,
                View::Review,
            ))
            .child(spacer())
            .child(self.search_and_settings(cx));

        let mut column = div().flex().flex_col().flex_none().child(bar);
        let banners: Vec<(ui::Tone, String)> = self
            .api_unavailable
            .iter()
            .map(|status| (ui::Tone::Info, status.clone()))
            .chain(error.map(|text| (ui::Tone::Error, text)))
            .chain(notice.map(|text| (ui::Tone::Info, text)))
            .collect();
        if !banners.is_empty() {
            let mut notes = div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .px(px(20.0))
                .pb(px(8.0));
            for (tone, text) in banners {
                notes = notes.child(ui::banner(p, tone, text));
            }
            column = column.child(notes);
        }
        column.into_any_element()
    }

    /// The capture strip under the bar on Bench and Inbox: the URL field and the
    /// add, extract and refresh actions that used to live in the bar.
    fn capture_strip(&self, cx: &Context<Self>) -> AnyElement {
        let p = palette(cx);
        let url = self.controller.url_input().to_owned();
        let editing = self.controller.url_editing();
        let running = self.controller.extraction_running();
        let shown = if url.is_empty() && !editing {
            "Add a URL".to_owned()
        } else {
            format!("{url}{}", if editing { "▌" } else { "" })
        };
        let field = ui::field_box(p, Level::L0, editing)
            .id("url-field")
            .track_focus(&self.url_focus)
            .bg(col(p.inset0))
            .w(px(300.0))
            .min_h(px(32.0))
            .py(px(4.0))
            .ty(theme::ty::META)
            .text_color(if url.is_empty() {
                col(p.muted)
            } else {
                col(p.text)
            })
            .justify_between()
            .child(div().child(shown))
            .child(ui::key_chip(p, "u", ui::ChipKind::Ground))
            .on_click(cx.listener(|this, _, window, cx| {
                this.controller.begin_url_edit();
                window.focus(&this.url_focus);
                cx.notify();
            }));
        div()
            .flex()
            .flex_row()
            .flex_none()
            .justify_center()
            .px(px(20.0))
            .pb(px(4.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .w(px(880.0))
                    .max_w_full()
                    .child(field)
                    .child(action_button("Add", "add-url", cx, |this, cx| {
                        this.capture_async(cx);
                    }))
                    .child(action_button("Extract", "extract", cx, |this, cx| {
                        this.extract_async(cx);
                    }))
                    .child(action_button("Refresh", "refresh", cx, |this, cx| {
                        this.refresh_async(cx);
                        this.calendar_prefill_async(CalendarTrigger::Refresh, cx);
                    }))
                    .when(running, |row| {
                        row.child(
                            div()
                                .ty(theme::ty::META)
                                .text_color(col(p.star_text))
                                .child("extracting…"),
                        )
                    }),
            )
            .into_any_element()
    }
}

#[cfg(target_os = "macos")]
impl Drop for Shell {
    fn drop(&mut self) {
        // This is the single acknowledged synchronous teardown write: the window
        // is disappearing before the debounce can fire, so the newest reader
        // fraction must reach the database now. No other teardown path writes.
        self.record_scroll_now();
        let _ = self
            .controller
            .flush_reader_on_close(OffsetDateTime::now_utc());
    }
}

#[cfg(target_os = "macos")]
impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.restore_scroll(window);
        let view = self.controller.view();
        let body = match view {
            View::Bench => bench::render(self, cx),
            View::Inbox => inbox::render(self, cx),
            View::Reader => reader::render(self, window, cx),
            View::Review => review_view::render(self, cx),
            View::Detail => detail_view::render(self, window, cx),
            View::Settings => settings_view::render(self, cx),
        };
        let modal = self.pairing_modal(cx);
        let pal = palette(cx);
        let palette = if self.controller.search_palette_open() {
            Some(search_palette::render(self, cx))
        } else {
            None
        };
        let mut root = div()
            .id("shell")
            .track_focus(&self.root_focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(ui::col(pal.ground))
            .text_color(ui::col(pal.text))
            .ty(lestuds_desktop::theme::ty::BODY)
            .child(self.header(window, cx))
            .when(matches!(view, View::Bench | View::Inbox), |root| {
                root.child(self.capture_strip(cx))
            })
            .child(body);
        if let Some(palette) = palette {
            root = root.child(palette);
        }
        if let Some(modal) = modal {
            root = root.child(modal);
        }
        root
    }
}

#[cfg(target_os = "macos")]
pub(crate) use ui::action_button;
