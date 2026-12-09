//! The reader and palette flows: exits, the scroll debounce, the progress write
//! chain, the typography persist chain, the final close flush and the ⌘K palette.
//!
//! Each flow ports one GPUI `*_async` handler as "prepare on the core thread, hand
//! the blocking part to the worker pool as a [`Job`], apply the result with the same
//! controller calls in its [`Done`]". The controller's tickets, generations and
//! progress sequences still decide which result wins, so a stale `Done` is harmless.
//!
//! Swift reports the scroll fraction directly (`ReaderScrolled`), so the fraction is
//! recorded immediately; GPUI's 50 ms pre-read delay is gone and only the 500 ms
//! persist debounce remains. Consequently GPUI's `record_scroll_now` has no
//! counterpart: the newest fraction is always already recorded.

use lestuds_store::config::{ReaderFontSize, ReaderLineWidth};
use time::OffsetDateTime;

use super::command::{Command, FieldId};
use super::event::Tick;
use super::view_state::Effect;
use super::{AppState, Done, Job, JobLabel, Output, Timer};
use crate::background;
use crate::controller::{KeyAction, ProgressWrite, SearchActivation, View};
use crate::service::DesktopService;
use crate::settings::SettingsAction;
use crate::{SCROLL_DEBOUNCE, SEARCH_DEBOUNCE, SEARCH_LIMIT};

type PaletteSignature = (
    usize,
    Option<lestuds_core::ItemId>,
    bool,
    Option<String>,
    Option<String>,
    bool,
);

/// What the palette shows besides its query field, to tell a derived change from an echo.
fn palette_signature(palette: &crate::controller::SearchPaletteState) -> PaletteSignature {
    (
        palette.rows.len(),
        palette.selected,
        palette.searching,
        palette.error.clone(),
        palette.notice.clone(),
        palette.completed,
    )
}

type ReaderPrefs = (ReaderFontSize, ReaderLineWidth);

impl AppState {
    /// Route the commands this flow owns; anything else is another flow's.
    pub(super) fn reader_command(&mut self, command: Command, now: OffsetDateTime) -> Output {
        match command {
            Command::CloseReader => {
                let back = self.controller.back_list();
                self.exit_reader(back, now)
            }
            Command::OpenLibraryItem { id } => self.open_library_item(id, now),
            Command::ReaderScrolled { fraction } => self.reader_scrolled(fraction, now),
            Command::SetReaderFont { size } => {
                self.controller.set_reader_font_size(size);
                self.persist_reader_settings()
            }
            Command::SetReaderWidth { width } => {
                self.controller.set_reader_line_width(width);
                self.persist_reader_settings()
            }
            Command::SetText {
                field: FieldId::Search,
                text,
            } => self.search_text(&text),
            Command::Submit {
                field: FieldId::Search,
            }
            | Command::SearchOpen => self.search_activate(now),
            Command::SearchSelect { id } => {
                self.controller.search_select(id);
                Output::changed()
            }
            Command::SearchDone => self.search_complete(now),
            Command::SearchClose => {
                self.controller.close_search();
                Output::changed()
            }
            Command::WindowClosing => self.window_closing(now),
            other => self.handle_service_command(other, now),
        }
    }

    /// Run the reader/palette part of a [`KeyAction`], or `None` for another flow's.
    pub(super) fn reader_action(
        &mut self,
        action: KeyAction,
        now: OffsetDateTime,
    ) -> Option<Output> {
        Some(match action {
            KeyAction::CloseReader => self.exit_reader(View::Bench, now),
            KeyAction::CloseReaderToInbox => self.exit_reader(View::Inbox, now),
            KeyAction::CloseReaderToLibrary => self.exit_reader(View::Library, now),
            KeyAction::OpenLibrarySelected => {
                let selected = self.controller.selected_library_id();
                selected.map_or_else(Output::default, |id| self.open_library_item(id, now))
            }
            KeyAction::SearchPalette => self.schedule_search(),
            KeyAction::SearchActivate => self.search_activate(now),
            KeyAction::SearchComplete => self.search_complete(now),
            KeyAction::ReaderFontSmaller
            | KeyAction::ReaderFontLarger
            | KeyAction::ReaderWidthNarrower
            | KeyAction::ReaderWidthWider => self.persist_reader_settings(),
            _ => return None,
        })
    }

    /// The reader/palette timers.
    pub(super) fn reader_tick(&mut self, tick: Tick, now: OffsetDateTime) -> Output {
        match tick {
            Tick::ScrollTick { generation } => {
                if self.scroll_generation != generation {
                    return Output::default();
                }
                let mut output = Output::default();
                if let Some(write) = self.controller.take_tick_write(now) {
                    output.jobs.push(self.save_progress_job(write));
                }
                output
            }
            Tick::SearchDebounce { revision } => {
                if self.controller.search_palette_open()
                    && self.controller.search_revision() == revision
                {
                    self.search_palette_job()
                } else {
                    Output::default()
                }
            }
            _ => Output::default(),
        }
    }

    // ---- reader exits ----------------------------------------------------------

    /// `exit_reader_async`: leave the reader for `target`, flushing the newest fraction.
    pub(super) fn exit_reader(&mut self, target: View, now: OffsetDateTime) -> Output {
        if self.controller.view() != View::Reader {
            self.controller.set_view(target);
            return Output::changed();
        }
        let generation = self.controller.begin_action();
        let write = self.controller.begin_close_reader_to(target, now);
        let service_handle = self.controller.service_handle();
        let moment = self.controller.moment();
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::CloseReader, move || {
            let result = Ok::<DesktopService, crate::service::DesktopError>(service_handle)
                .and_then(|service| {
                    background::close_reader(&service, write, &moment, now)
                        .map(|refresh| (refresh, generation))
                });
            Done::new(JobLabel::CloseReader, move |state, _| {
                match result {
                    Ok((refresh, generation)) => {
                        if state
                            .controller
                            .apply_close_reader_commit(generation, refresh, target)
                        {
                            state.restore = None;
                        }
                    }
                    Err(error) => {
                        state.controller.report_error_generation(generation, &error);
                    }
                }
                Output::changed()
            })
        }));
        output
    }

    // ---- progress --------------------------------------------------------------

    /// Record the newest fraction at once and (re)arm the 500 ms persist debounce.
    fn reader_scrolled(&mut self, fraction: f64, now: OffsetDateTime) -> Output {
        if self.controller.view() != View::Reader || !fraction.is_finite() {
            return Output::default();
        }
        let shown = |progress: Option<f64>| progress.map(|value| format!("{:.0}", value * 100.0));
        let before = shown(self.controller.reader_progress());
        if self
            .controller
            .record_scroll(fraction.clamp(0.0, 1.0), now)
            .is_err()
        {
            // The controller already reported the error.
            return Output::changed();
        }
        self.scroll_generation = self.scroll_generation.wrapping_add(1);
        // The bar and "% read" track the scroll; the write itself stays debounced.
        let mut output = Output {
            changed: shown(self.controller.reader_progress()) != before,
            ..Output::default()
        };
        output.timers.push(Timer {
            after: SCROLL_DEBOUNCE.unsigned_abs(),
            tick: Tick::ScrollTick {
                generation: self.scroll_generation,
            },
        });
        output
    }

    /// `flush_progress_async`: write one progress value; the confirmation chains the next.
    pub(super) fn save_progress_job(&self, write: ProgressWrite) -> Job {
        let service_handle = self.controller.service_handle();
        let task_write = write.clone();
        Job::new(JobLabel::SaveProgress, move || {
            let result = Ok::<DesktopService, crate::service::DesktopError>(service_handle)
                .and_then(|service| background::save_progress(&service, Some(task_write)));
            Done::new(JobLabel::SaveProgress, move |state, now| {
                let mut output = Output::changed();
                match result {
                    Ok(()) => {
                        if let Some(next) = state.controller.confirm_progress(&write, now) {
                            output.jobs.push(state.save_progress_job(next));
                        }
                    }
                    Err(error) => {
                        state.controller.cancel_progress(&write);
                        state.controller.report_error(&error);
                    }
                }
                output
            })
        })
    }

    // ---- close -----------------------------------------------------------------

    /// R7: flush the reader's newest fraction, shut the API down, then say `closed`.
    fn window_closing(&mut self, now: OffsetDateTime) -> Output {
        if self.closed {
            return Output::default();
        }
        if let Err(error) = self.shutdown(now) {
            // The window is closing, so stderr is the only sink left; no token or JSON.
            #[allow(clippy::print_stderr)]
            {
                eprintln!("lestuds: could not save reading progress on close: {error}");
            }
        }
        let mut output = Output::changed();
        output.effects.push(Effect::Closed);
        output
    }

    // ---- typography ------------------------------------------------------------

    /// `persist_reader_settings`: one write in flight, the newest values follow it.
    fn persist_reader_settings(&mut self) -> Output {
        let mut output = Output::changed();
        if let Some(values) = self.controller.request_reader_persist() {
            output.jobs.extend(self.reader_persist_job(values));
        }
        output
    }

    /// `spawn_reader_persist`.
    fn reader_persist_job(&mut self, (font, width): ReaderPrefs) -> Option<Job> {
        let Some(settings) = self.hosted.settings().cloned() else {
            self.controller.finish_reader_persist();
            self.settings_ui
                .apply_failure("Reader settings could not be saved: settings are unavailable.");
            return None;
        };
        Some(Job::with_runtime(JobLabel::ReaderPersist, move |runtime| {
            let result = runtime.block_on(async move {
                settings.set_reader_font_size(font).await?;
                settings.set_reader_line_width(width).await
            });
            Done::new(JobLabel::ReaderPersist, move |state, _| {
                let next = state.controller.finish_reader_persist();
                match result {
                    Ok(snapshot) => state.settings_ui.apply_success(
                        SettingsAction::ReaderTypography,
                        snapshot,
                        Some("Reader typography saved."),
                    ),
                    Err(error) => state.settings_ui.apply_failure(error.to_string()),
                }
                let mut output = Output::changed();
                if let Some(next) = next {
                    output.jobs.extend(state.reader_persist_job(next));
                }
                output
            })
        }))
    }

    // ---- palette ---------------------------------------------------------------

    /// The palette query field changed.
    fn search_text(&mut self, text: &str) -> Output {
        if !self.controller.search_palette_open() {
            return Output::default();
        }
        self.text.record_sent(FieldId::Search, text);
        // The field's own text is already on screen (the front end owns it while
        // focused, R9), so the keystroke is not a change by itself. Only what it
        // derives is: dropped rows, the searching flag, a cleared error or notice.
        let before = palette_signature(self.controller.search_palette());
        self.controller.set_search_query(text);
        let mut output = self.schedule_search();
        output.changed = before != palette_signature(self.controller.search_palette());
        output
    }

    /// `paste_search`.
    pub(super) fn paste_search(&mut self, text: &str) -> Output {
        let should_search = self.controller.append_search_text(text);
        let mut output = if should_search {
            self.schedule_search()
        } else {
            Output::default()
        };
        output.changed = true;
        output
    }

    /// `schedule_search`: arm the debounce for the current query revision.
    fn schedule_search(&self) -> Output {
        let mut output = Output::default();
        if self.controller.search_palette_open()
            && !self.controller.search_palette().query.trim().is_empty()
        {
            output.timers.push(Timer {
                after: SEARCH_DEBOUNCE.unsigned_abs(),
                tick: Tick::SearchDebounce {
                    revision: self.controller.search_revision(),
                },
            });
        }
        output
    }

    /// `search_palette_async`: run the current query on a worker.
    fn search_palette_job(&self) -> Output {
        let query = self.controller.search_palette().query.clone();
        if !self.controller.search_palette_open() || query.trim().is_empty() {
            return Output::default();
        }
        let revision = self.controller.search_revision();
        let service_handle = self.controller.service_handle();
        let mut output = Output::default();
        output.jobs.push(Job::new(JobLabel::Search, move || {
            let result = Ok::<DesktopService, crate::service::DesktopError>(service_handle)
                .and_then(|service| {
                    background::search(&service, &query, SEARCH_LIMIT).map(|rows| (revision, rows))
                });
            Done::new(JobLabel::Search, move |state, _| {
                match result {
                    Ok((revision, rows)) => {
                        state.controller.apply_search_results(revision, rows);
                    }
                    Err(error) => {
                        state
                            .controller
                            .apply_search_error(revision, error.to_string());
                    }
                }
                Output::changed()
            })
        }));
        output
    }

    /// Open a Library row: a live article in the reader, everything else (a done article
    /// included, which the store will not reopen) on its item screen.
    pub(super) fn open_library_item(
        &mut self,
        id: lestuds_core::ItemId,
        now: OffsetDateTime,
    ) -> Output {
        if self.controller.view() != View::Library {
            return Output::default();
        }
        let Some((medium, state)) = self.controller.library_open_kind(id) else {
            return Output::default();
        };
        self.controller.select_library(id);
        let mut output =
            if medium == lestuds_core::Medium::Article && state != lestuds_core::ItemState::Done {
                self.open_article(id, now)
            } else {
                self.open_detail(id, now)
            };
        output.changed = true;
        output
    }

    /// `search_activate_async`: Enter on the selected result, routed by medium.
    fn search_activate(&mut self, now: OffsetDateTime) -> Output {
        match self.controller.prepare_search_activation() {
            None => Output::changed(),
            Some(SearchActivation::BringBack(id)) => {
                if !self.controller.begin_item_action(id) {
                    return Output::default();
                }
                let generation = self.controller.begin_action();
                let service_handle = self.controller.service_handle();
                let moment = self.controller.moment();
                let mut output = Output::changed();
                output.jobs.push(Job::new(JobLabel::SearchOpen, move || {
                    let result = Ok::<DesktopService, crate::service::DesktopError>(service_handle)
                        .and_then(|service| background::bring_back(&service, id, &moment, now));
                    Done::new(JobLabel::SearchOpen, move |state, _| {
                        match result {
                            Ok(refresh) => {
                                state
                                    .controller
                                    .apply_bring_back_commit(generation, id, refresh);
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
            Some(SearchActivation::Detail(id)) => {
                // Leaving the reader for a detail screen goes through the normal
                // close path so its progress is not lost.
                let write = self.controller.close_reader_for_palette(now);
                let mut output = Output::changed();
                if let Some(write) = write {
                    output.jobs.push(self.save_progress_job(write));
                }
                self.controller.dismiss_search();
                self.restore = None;
                output.jobs.extend(self.open_detail(id, now).jobs);
                output
            }
            Some(SearchActivation::Reader(id)) => {
                if !self.controller.begin_item_action(id) {
                    return Output::default();
                }
                let generation = self.controller.begin_action();
                let service_handle = self.controller.service_handle();
                let moment = self.controller.moment();
                let write = self.controller.close_reader_for_palette(now);
                let mut output = Output::changed();
                output.jobs.push(Job::new(JobLabel::SearchOpen, move || {
                    let result = Ok::<DesktopService, crate::service::DesktopError>(service_handle)
                        .and_then(|service| {
                            background::save_progress(&service, write)?;
                            background::open(&service, id, &moment, now)
                                .map(|(snapshot, refresh)| (snapshot, refresh, generation))
                        });
                    Done::new(JobLabel::SearchOpen, move |state, _| {
                        match result {
                            Ok((snapshot, refresh, generation)) => {
                                let open_id = snapshot.item.id;
                                let progress = snapshot.progress;
                                if state
                                    .controller
                                    .apply_open_commit(generation, snapshot, refresh)
                                {
                                    state.controller.dismiss_search();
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
        }
    }

    /// `search_complete_async`: mark the selected result done.
    fn search_complete(&mut self, now: OffsetDateTime) -> Output {
        let Some(id) = self.controller.search_palette().selected else {
            return Output::changed();
        };
        if self.controller.search_selected_is_finished() {
            return Output::changed();
        }
        if !self.controller.begin_item_action(id) {
            return Output::default();
        }
        let generation = self.controller.begin_action();
        let old_index = self.controller.bench_position(id);
        let service_handle = self.controller.service_handle();
        let moment = self.controller.moment();
        let closes_reader = self.controller.reader_id() == Some(id);
        let write = self.controller.close_reader_for_palette_item(id, now);
        let mut output = Output::changed();
        output.jobs.push(Job::new(JobLabel::Complete, move || {
            let result = Ok::<DesktopService, crate::service::DesktopError>(service_handle)
                .and_then(|service| {
                    background::complete(&service, id, write, &moment, now)
                        .map(|refresh| (refresh, generation))
                });
            Done::new(JobLabel::Complete, move |state, _| {
                match result {
                    Ok((refresh, generation)) => {
                        if state
                            .controller
                            .apply_complete_commit(generation, refresh, old_index)
                        {
                            state.controller.remove_search_result(id);
                        }
                    }
                    Err(error) => {
                        state.controller.report_error_generation(generation, &error);
                    }
                }
                if closes_reader {
                    state.restore = None;
                }
                state.controller.finish_item_action(id);
                Output::changed()
            })
        }));
        output
    }
}
