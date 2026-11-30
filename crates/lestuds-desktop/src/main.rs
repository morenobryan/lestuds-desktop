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
    Controller, DesktopError, DesktopService, ProgressWrite, View, MAX_EXTRACTION_JOBS,
    SNOOZE_WINDOW,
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
    flush_scheduled: bool,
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
            flush_scheduled: false,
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

    pub(crate) fn refresh_async(&self, cx: &Context<Self>) {
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            Controller::collect(&service, &moment, now).map(|refresh| (refresh, now))
        });
        Self::apply_background(cx, task, |this, (refresh, _now)| {
            this.controller.apply_refresh(refresh);
        });
    }

    pub(crate) fn capture_async(&mut self, cx: &Context<Self>) {
        let url = self.controller.url_input().trim().to_owned();
        if url.is_empty() {
            self.controller.cancel_url_edit();
            return;
        }
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            let _outcome = service.capture(&url, now)?;
            let _report = Controller::extract_with(&service, MAX_EXTRACTION_JOBS)?;
            let refresh = Controller::collect(&service, &moment, now)?;
            Ok((refresh, now))
        });
        Self::apply_background(cx, task, |this, (refresh, _now)| {
            this.controller.apply_capture(refresh);
        });
    }

    pub(crate) fn extract_async(&self, cx: &Context<Self>) {
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            let _report = Controller::extract_with(&service, MAX_EXTRACTION_JOBS)?;
            let refresh = Controller::collect(&service, &moment, now)?;
            Ok((refresh, now))
        });
        Self::apply_background(cx, task, |this, (refresh, _now)| {
            this.controller.apply_refresh(refresh);
        });
    }

    pub(crate) fn triage_async(
        &self,
        id: ItemId,
        section: String,
        estimate: Option<u32>,
        cx: &Context<Self>,
    ) {
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            service.triage(id, &section, estimate, now)?;
            let refresh = Controller::collect(&service, &moment, now)?;
            Ok((refresh, id))
        });
        Self::apply_background(cx, task, |this, (refresh, removed)| {
            this.controller.apply_triage(refresh, removed);
        });
    }

    pub(crate) fn open_async(&self, cx: &Context<Self>) {
        let Some(id) = self.controller.selected_bench_id() else {
            return;
        };
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let now = OffsetDateTime::now_utc();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            let snapshot = service.open_article(id, now)?;
            let refresh = Controller::collect(&service, &moment, now)?;
            Ok::<_, DesktopError>((snapshot, refresh))
        });
        Self::apply_background(cx, task, |this, (snapshot, refresh)| {
            let id = snapshot.item.id;
            let progress = snapshot.progress;
            this.controller.apply_open(snapshot, refresh);
            this.scroll.set_offset(point(px(0.0), px(0.0)));
            this.restore_for = Some((id, progress));
        });
    }

    pub(crate) fn complete_async(&mut self, cx: &Context<Self>) {
        let view = self.controller.view();
        if matches!(view, View::Inbox) {
            return;
        }
        let Some(id) = self.controller.selected_id() else {
            return;
        };
        let old_index = self.controller.bench_position(id);
        let now = OffsetDateTime::now_utc();
        let write = if view == View::Reader {
            self.controller.begin_close_reader(now)
        } else {
            None
        };
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            if let Some(write) = write {
                service.save_progress(write.id, write.fraction, write.at)?;
            }
            service.complete(id, now)?;
            let refresh = Controller::collect(&service, &moment, now)?;
            Ok((refresh, old_index))
        });
        Self::apply_background(cx, task, |this, (refresh, old_index)| {
            this.controller.apply_complete(refresh, old_index);
            this.restore_for = None;
        });
    }

    pub(crate) fn snooze_async(&mut self, cx: &Context<Self>) {
        let view = self.controller.view();
        if matches!(view, View::Inbox) {
            return;
        }
        let Some(id) = self.controller.selected_id() else {
            return;
        };
        let old_index = self.controller.bench_position(id);
        let now = OffsetDateTime::now_utc();
        let until = now + SNOOZE_WINDOW;
        let write = if view == View::Reader {
            self.controller.begin_close_reader(now)
        } else {
            None
        };
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            if let Some(write) = write {
                service.save_progress(write.id, write.fraction, write.at)?;
            }
            service.snooze(id, until, now)?;
            let refresh = Controller::collect(&service, &moment, now)?;
            Ok((refresh, old_index))
        });
        Self::apply_background(cx, task, |this, (refresh, old_index)| {
            this.controller.apply_snooze(refresh, old_index);
            this.restore_for = None;
        });
    }

    pub(crate) fn close_reader_async(&mut self, cx: &Context<Self>) {
        let now = OffsetDateTime::now_utc();
        let write = self.controller.begin_close_reader(now);
        let home = self.controller.home().to_path_buf();
        let moment = self.controller.moment();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            if let Some(write) = write {
                service.save_progress(write.id, write.fraction, write.at)?;
            }
            let refresh = Controller::collect(&service, &moment, now)?;
            Ok((refresh, now))
        });
        Self::apply_background(cx, task, |this, (refresh, _now)| {
            this.controller.apply_refresh(refresh);
            this.restore_for = None;
        });
    }

    fn flush_progress_async(&self, write: ProgressWrite, cx: &Context<Self>) {
        let home = self.controller.home().to_path_buf();
        let task = cx.background_executor().spawn(async move {
            let service = DesktopService::open(&home)?;
            service.save_progress(write.id, write.fraction, write.at)?;
            Ok(())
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
        if self.flush_scheduled {
            return;
        }
        self.flush_scheduled = true;
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(550));
        cx.spawn(async move |weak, cx| {
            timer.await;
            weak.update(cx, |this, cx| {
                this.flush_scheduled = false;
                this.capture_scroll(cx);
            })
            .ok();
        })
        .detach();
    }

    fn capture_scroll(&mut self, cx: &Context<Self>) {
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
        if let Some(write) = self.controller.take_tick_write(now) {
            self.flush_progress_async(write, cx);
        }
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
        let now = OffsetDateTime::now_utc();
        self.controller.set_minutes(minutes, now).ok();
        cx.notify();
    }

    pub(crate) fn set_place_filter(&mut self, place: Place, cx: &mut Context<Self>) {
        let now = OffsetDateTime::now_utc();
        self.controller.set_place(place, now).ok();
        cx.notify();
    }

    pub(crate) fn cycle_section_filter(&mut self, cx: &mut Context<Self>) {
        let now = OffsetDateTime::now_utc();
        self.controller.cycle_section(now).ok();
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event
            .keystroke
            .key_char
            .clone()
            .unwrap_or_else(|| event.keystroke.key.clone());
        let now = OffsetDateTime::now_utc();
        if self.controller.url_editing() {
            match key.as_str() {
                "enter" | "Enter" | "\n" | "\r" => self.capture_async(cx),
                "escape" | "Escape" => {
                    self.controller.cancel_url_edit();
                    window.focus(&self.root_focus);
                    cx.notify();
                }
                _ => {
                    self.controller.handle_key(&key, true, now);
                    cx.notify();
                }
            }
            return;
        }

        let view = self.controller.view();
        match key.to_ascii_lowercase().as_str() {
            "enter" | "\n" | "\r" if view == View::Bench => self.open_async(cx),
            "x" if !matches!(view, View::Inbox) => self.complete_async(cx),
            "s" if !matches!(view, View::Inbox) => self.snooze_async(cx),
            "escape" if view == View::Reader => self.close_reader_async(cx),
            "u" => {
                self.controller.begin_url_edit();
                window.focus(&self.url_focus);
                cx.notify();
            }
            _ => {
                self.controller.handle_key(&key, false, now);
                cx.notify();
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    fn header(&self, cx: &Context<Self>) -> AnyElement {
        let view = self.controller.view();
        let url = self.controller.url_input().to_owned();
        let editing = self.controller.url_editing();
        let pending = self.controller.extraction_pending();
        let failed = self.controller.extraction_failed();
        let error = self.controller.error().map(str::to_owned);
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
        column.into_any_element()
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
    label: &'static str,
    id: impl Into<gpui::SharedString>,
    cx: &Context<Shell>,
    handler: F,
) -> AnyElement
where
    F: Fn(&mut Shell, &mut Context<Shell>) + 'static,
{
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
