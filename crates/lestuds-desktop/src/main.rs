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
    use lestuds_desktop::Controller;
    use lestuds_store::paths;

    let app = Application::new();
    // Open and migrate before showing a window, with SQLite work on the background executor.
    let executor = app.background_executor();
    let controller = executor.block(executor.spawn(async {
        let home = paths::resolve_home()?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(Controller::open(&home)?)
    }))?;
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
                title: Some("lestuds".into()),
                ..gpui::TitlebarOptions::default()
            }),
            ..gpui::WindowOptions::default()
        };
        match cx.open_window(options, |window, cx| {
            cx.new(|cx| Shell::new(controller, window, cx))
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
mod inbox;
#[cfg(target_os = "macos")]
mod reader;

#[cfg(target_os = "macos")]
use gpui::prelude::*;
#[cfg(target_os = "macos")]
use gpui::{
    div, point, px, rgb, AnyElement, Context, FocusHandle, IntoElement, KeyDownEvent, Render,
    ScrollHandle, Task, Window,
};
#[cfg(target_os = "macos")]
use lestuds_core::{ItemId, Place};
#[cfg(target_os = "macos")]
use lestuds_desktop::{
    background, Controller, DesktopError, DesktopService, KeyAction, ProgressWrite, View,
    MAX_EXTRACTION_JOBS, SCROLL_DEBOUNCE, SNOOZE_WINDOW,
};
#[cfg(target_os = "macos")]
use time::OffsetDateTime;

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
}

#[cfg(target_os = "macos")]
impl Shell {
    pub(crate) fn new(controller: Controller, window: &mut Window, cx: &Context<Self>) -> Self {
        let root_focus = cx.focus_handle();
        let url_focus = cx.focus_handle();
        window.focus(&root_focus);
        Self {
            controller,
            root_focus,
            url_focus,
            scroll: ScrollHandle::new(),
            scroll_generation: 0,
            restore_for: None,
            restore_frames: 0,
        }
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
                    Err(error) => this.controller.report_error(&error),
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
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::capture(&service, &url, &moment, now)
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((_outcome, refresh)) => {
                        this.controller.apply_capture(refresh);
                        this.extract_after_capture(cx);
                    }
                    Err(error) => this.controller.fail_capture(&error),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn extract_after_capture(&self, cx: &Context<Self>) {
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            Ok::<_, DesktopError>(background::extract_and_refresh(
                &service,
                &moment,
                now,
                MAX_EXTRACTION_JOBS,
            ))
        });
        Self::apply_background(cx, task, |this, (report, refresh)| {
            this.controller.apply_extraction(&report, refresh);
        });
    }

    pub(crate) fn extract_async(&self, cx: &Context<Self>) {
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            Ok::<_, DesktopError>(background::extract_and_refresh(
                &service,
                &moment,
                now,
                MAX_EXTRACTION_JOBS,
            ))
        });
        Self::apply_background(cx, task, |this, (report, refresh)| {
            this.controller.apply_extraction(&report, refresh);
        });
    }

    pub(crate) fn triage_async(
        &mut self,
        id: ItemId,
        section: String,
        estimate: Option<u32>,
        cx: &Context<Self>,
    ) {
        if !self.controller.begin_item_action(id) {
            return;
        }
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::triage(&service, id, &section, estimate, &moment, now)
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok(refresh) => this.controller.apply_triage(refresh, id),
                    Err(error) => this.controller.report_error(&error),
                }
                this.controller.finish_item_action(id);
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
        if !self.controller.begin_item_action(id) {
            return;
        }
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::open(&service, id, &moment, now)
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((snapshot, refresh)) => {
                        let open_id = snapshot.item.id;
                        let progress = snapshot.progress;
                        this.controller.apply_open(snapshot, refresh);
                        this.scroll.set_offset(point(px(0.0), px(0.0)));
                        this.restore_for = Some((open_id, progress));
                    }
                    Err(error) => this.controller.report_error(&error),
                }
                this.controller.finish_item_action(id);
                cx.notify();
            })
            .ok();
        })
        .detach();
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
            Ok((refresh, old_index))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((refresh, old_index)) => {
                        this.controller.apply_complete(refresh, old_index);
                        this.restore_for = None;
                    }
                    Err(error) => this.controller.report_error(&error),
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
            Ok((refresh, old_index))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok((refresh, old_index)) => {
                        this.controller.apply_snooze(refresh, old_index);
                        this.restore_for = None;
                    }
                    Err(error) => this.controller.report_error(&error),
                }
                this.controller.finish_item_action(id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn close_reader_async(&mut self, cx: &Context<Self>) {
        let now = OffsetDateTime::now_utc();
        self.record_scroll_now();
        let write = self.controller.begin_close_reader(now);
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::close_reader(&service, write, &moment, now)
        });
        Self::apply_background(cx, task, |this, refresh| {
            this.controller.apply_refresh(refresh);
            this.controller.clear_error();
            this.restore_for = None;
        });
    }

    fn flush_progress_async(&self, write: ProgressWrite, cx: &Context<Self>) {
        let home = self.controller.home().to_path_buf();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            background::save_progress(&service, Some(write))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            weak.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.controller.confirm_progress(&write),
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

    pub(crate) fn set_minutes_filter(&mut self, minutes: Option<u32>, cx: &mut Context<Self>) {
        self.controller.set_minutes(minutes);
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

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event
            .keystroke
            .key_char
            .clone()
            .unwrap_or_else(|| event.keystroke.key.clone());
        let editing = self.controller.url_editing();
        match self.controller.handle_key(&key, editing) {
            KeyAction::None => {}
            KeyAction::RefreshMoment => self.refresh_async(cx),
            KeyAction::CaptureUrl => self.capture_async(cx),
            KeyAction::OpenSelected => self.open_async(cx),
            KeyAction::CompleteSelected => self.complete_async(cx),
            KeyAction::SnoozeSelected => self.snooze_async(cx),
            KeyAction::CloseReader => self.close_reader_async(cx),
            KeyAction::BeginUrlEdit => {
                window.focus(&self.url_focus);
            }
            KeyAction::CancelUrlEdit => {
                self.controller.cancel_url_edit();
                window.focus(&self.root_focus);
            }
        }
        cx.notify();
    }

    #[allow(clippy::too_many_lines)]
    fn header(&self, cx: &Context<Self>) -> AnyElement {
        let view = self.controller.view();
        let url = self.controller.url_input().to_owned();
        let editing = self.controller.url_editing();
        let pending = self.controller.extraction_pending();
        let failed = self.controller.extraction_failed();
        let error = self.controller.error().map(str::to_owned);
        let notice = self.controller.notice().map(str::to_owned);
        let moment = self.controller.moment();
        let section = moment
            .section
            .and_then(|id| {
                self.controller
                    .sections()
                    .iter()
                    .find(|candidate| candidate.id == id)
                    .map(|candidate| candidate.name.clone())
            })
            .unwrap_or_else(|| "All".to_owned());

        let field_text = if url.is_empty() {
            "Add URL".to_owned()
        } else {
            url.clone()
        };
        let cursor = if editing { "▌" } else { "" };

        let mut bar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_4()
            .py_2()
            .bg(rgb(0x11_1111))
            .border_b_1()
            .border_color(rgb(0x2a_2a2a))
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("lestuds"),
            )
            .child(nav_button("Bench", view == View::Bench, cx, |this, cx| {
                this.controller.set_view(View::Bench);
                cx.notify();
            }))
            .child(nav_button("Inbox", view == View::Inbox, cx, |this, cx| {
                this.controller.set_view(View::Inbox);
                cx.notify();
            }))
            .child(
                div()
                    .id("url-field")
                    .track_focus(&self.url_focus)
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(0x24_2424))
                    .text_color(if url.is_empty() {
                        rgb(0x8a_8a8a)
                    } else {
                        rgb(0xee_eeee)
                    })
                    .child(field_text)
                    .child(cursor)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.controller.begin_url_edit();
                        window.focus(&this.url_focus);
                        cx.notify();
                    })),
            )
            .child(action_button("Add", "add-url", cx, |this, cx| {
                this.capture_async(cx);
            }))
            .child(action_button("Extract", "extract", cx, |this, cx| {
                this.extract_async(cx);
            }))
            .child(action_button("Refresh", "refresh", cx, |this, cx| {
                this.refresh_async(cx);
            }))
            .child(
                div()
                    .flex_1()
                    .text_sm()
                    .text_color(rgb(0x9a_9a9a))
                    .child(format!(
                        "{} min · {:?} · {}",
                        moment
                            .minutes
                            .map_or_else(|| "60+".to_owned(), |minutes| minutes.to_string()),
                        moment.place,
                        section
                    )),
            );

        if pending {
            bar = bar.child(
                div()
                    .text_sm()
                    .text_color(rgb(0xf0_c674))
                    .child("extracting…"),
            );
        } else if failed {
            bar = bar.child(
                div()
                    .text_sm()
                    .text_color(rgb(0xf0_8080))
                    .child("extraction failed"),
            );
        }

        let mut column = div().flex().flex_col().child(bar);
        if let Some(error) = error {
            column = column.child(
                div()
                    .px_4()
                    .py_2()
                    .bg(rgb(0x3a_1a1a))
                    .text_color(rgb(0xf0_a0a0))
                    .text_sm()
                    .child(error),
            );
        }
        if let Some(notice) = notice {
            column = column.child(
                div()
                    .px_4()
                    .py_2()
                    .bg(rgb(0x3a_321a))
                    .text_color(rgb(0xf0_d080))
                    .text_sm()
                    .child(notice),
            );
        }
        column.into_any_element()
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
            View::Reader => reader::render(self, cx),
        };
        div()
            .id("shell")
            .track_focus(&self.root_focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x15_1515))
            .text_color(rgb(0xe6_e6e6))
            .child(self.header(cx))
            .child(body)
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn action_button<F>(
    label: impl Into<gpui::SharedString>,
    id: impl Into<gpui::SharedString>,
    cx: &Context<Shell>,
    handler: F,
) -> AnyElement
where
    F: Fn(&mut Shell, &mut Context<Shell>) + 'static,
{
    let label = label.into();
    div()
        .id(id.into())
        .px_2()
        .py_1()
        .rounded_md()
        .bg(rgb(0x2a_2a2a))
        .text_sm()
        .child(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            handler(this, cx);
            cx.notify();
        }))
        .into_any_element()
}

#[cfg(target_os = "macos")]
fn nav_button<F>(label: &'static str, active: bool, cx: &Context<Shell>, handler: F) -> AnyElement
where
    F: Fn(&mut Shell, &mut Context<Shell>) + 'static,
{
    div()
        .id(label)
        .px_2()
        .py_1()
        .rounded_md()
        .text_sm()
        .when(active, |element| element.bg(rgb(0x2b_3a55)))
        .child(label)
        .on_click(cx.listener(move |this, _, _, cx| {
            handler(this, cx);
            cx.notify();
        }))
        .into_any_element()
}
