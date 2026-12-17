//! The reader session, scroll progress and reader settings.

use super::{ActionTicket, Controller, Refresh, View};
use crate::background;
use crate::service::{DesktopError, DesktopService, ProgressBuffer, ReaderSnapshot};
use lestuds_core::{ItemId, Medium};
use lestuds_store::config::{ReaderFontSize, ReaderLineWidth};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use time::{Duration, OffsetDateTime};

/// Minimum quiet time before a recorded scroll position is persisted.
pub const SCROLL_DEBOUNCE: Duration = Duration::milliseconds(500);

/// One reading-progress write prepared for a background task.
#[derive(Debug, Clone)]
pub struct ProgressWrite {
    /// The article being read.
    pub id: ItemId,
    /// The recorded sequence this write represents.
    pub sequence: u64,
    /// The fraction to persist.
    pub fraction: f64,
    /// The timestamp to record as the write time.
    pub at: OffsetDateTime,
    /// Serializes writes for this reader, including the teardown write.
    pub lock: Arc<Mutex<()>>,
    /// Newest sequence already committed for this reader.
    pub committed_sequence: Arc<AtomicU64>,
}

pub(super) struct ReaderState {
    pub(super) snapshot: ReaderSnapshot,
    pub(super) progress: ProgressBuffer,
    pub(super) last_recorded_at: Option<OffsetDateTime>,
}

impl ReaderState {
    pub(super) fn new(snapshot: ReaderSnapshot) -> Self {
        Self {
            snapshot,
            progress: ProgressBuffer::new(),
            last_recorded_at: None,
        }
    }
}

pub(super) fn next_progress_write(
    id: ItemId,
    buffer: &mut ProgressBuffer,
    now: OffsetDateTime,
) -> Option<ProgressWrite> {
    let (sequence, fraction) = buffer.take_due()?;
    Some(ProgressWrite {
        id,
        sequence,
        fraction,
        at: now,
        lock: buffer.write_lock(),
        committed_sequence: buffer.committed_sequence(),
    })
}

impl Controller {
    /// The open reader snapshot, if a reader session is active.
    #[must_use]
    pub fn reader(&self) -> Option<&ReaderSnapshot> {
        self.reader.as_ref().map(|reader| &reader.snapshot)
    }

    /// The item currently open in the reader.
    #[must_use]
    pub fn reader_id(&self) -> Option<ItemId> {
        self.reader.as_ref().map(|reader| reader.snapshot.item.id)
    }

    /// The open article's address, the target of "Open original".
    #[must_use]
    pub fn reader_url(&self) -> Option<&str> {
        self.reader
            .as_ref()
            .and_then(|reader| reader.snapshot.item.url.as_deref())
    }

    /// The reader body text size.
    #[must_use]
    pub const fn reader_font_size(&self) -> ReaderFontSize {
        self.reader_font_size
    }

    /// The reader column width.
    #[must_use]
    pub const fn reader_line_width(&self) -> ReaderLineWidth {
        self.reader_line_width
    }

    /// Apply a reader size immediately, returning whether it changed.
    pub fn set_reader_font_size(&mut self, size: ReaderFontSize) -> bool {
        let changed = self.reader_font_size != size;
        self.reader_font_size = size;
        changed
    }

    /// Apply a reader width immediately, returning whether it changed.
    pub fn set_reader_line_width(&mut self, width: ReaderLineWidth) -> bool {
        let changed = self.reader_line_width != width;
        self.reader_line_width = width;
        changed
    }

    /// Apply both persisted reader settings, for a settings snapshot.
    pub const fn set_reader_settings(&mut self, size: ReaderFontSize, width: ReaderLineWidth) {
        self.reader_font_size = size;
        self.reader_line_width = width;
    }

    /// Step the reader body size one notch and return the applied value.
    pub const fn step_reader_font(&mut self, larger: bool) -> ReaderFontSize {
        self.reader_font_size = if larger {
            self.reader_font_size.next()
        } else {
            self.reader_font_size.previous()
        };
        self.reader_font_size
    }

    /// Step the reader width one notch and return the applied value.
    pub const fn step_reader_line_width(&mut self, wider: bool) -> ReaderLineWidth {
        self.reader_line_width = if wider {
            self.reader_line_width.next()
        } else {
            self.reader_line_width.previous()
        };
        self.reader_line_width
    }

    /// The newest progress the reader would resume from.
    #[must_use]
    pub fn reader_progress(&self) -> Option<f64> {
        self.reader
            .as_ref()
            .map(|reader| reader.progress.latest().unwrap_or(reader.snapshot.progress))
    }

    /// Open the selected bench item by its medium.
    ///
    /// Articles open in the offline reader; every other medium loads its
    /// detail screen from the selected row's id, so the route can never reuse a
    /// previous detail item.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::NoSelection`] without a bench selection, the same
    /// errors as [`DesktopService::open_article`] or
    /// [`Controller::open_detail`], or a refresh error.
    pub fn open_selected(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let Some(id) = self.bench_selection else {
            return Err(DesktopError::NoSelection);
        };
        let Some(medium) = self.bench.row(id).map(|row| row.medium) else {
            return Err(DesktopError::NoSelection);
        };
        if medium != Medium::Article {
            return self.open_detail(service, id, now);
        }
        if !self.begin_item_action(id) {
            return Ok(());
        }
        let result = background::open(service, id, &self.moment, now);
        self.finish_item_action(id);
        match result {
            Ok((snapshot, refresh)) => {
                self.apply_open(snapshot, refresh);
                Ok(())
            }
            Err(error) => {
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Ask to persist the live reader typography.
    ///
    /// The controller's size and width are the authority. At most one write is
    /// in flight; a request made meanwhile only marks a follow-up, so a burst of
    /// steps ends with disk and controller on the newest value. Returns the
    /// values to write now, or `None` when queued behind the in-flight write.
    pub const fn request_reader_persist(&mut self) -> Option<(ReaderFontSize, ReaderLineWidth)> {
        if self.reader_persist_pending {
            self.reader_persist_queued = true;
            return None;
        }
        self.reader_persist_pending = true;
        Some((self.reader_font_size, self.reader_line_width))
    }

    /// Finish the in-flight typography write, returning the newest values when
    /// a request arrived behind it.
    pub const fn finish_reader_persist(&mut self) -> Option<(ReaderFontSize, ReaderLineWidth)> {
        self.reader_persist_pending = false;
        if self.reader_persist_queued {
            self.reader_persist_queued = false;
            self.reader_persist_pending = true;
            return Some((self.reader_font_size, self.reader_line_width));
        }
        None
    }

    /// Adopt typography from a stored config snapshot, unless a write is pending.
    ///
    /// A snapshot can predate a newer in-memory choice, so it never overrides the
    /// live values while a persist is in flight or queued. Returns whether it
    /// was applied.
    pub const fn sync_reader_settings(
        &mut self,
        size: ReaderFontSize,
        width: ReaderLineWidth,
    ) -> bool {
        if self.reader_persist_pending || self.reader_persist_queued {
            return false;
        }
        self.reader_font_size = size;
        self.reader_line_width = width;
        true
    }

    /// Apply an article opened by a background task.
    pub fn apply_open(&mut self, snapshot: ReaderSnapshot, refresh: Refresh) {
        let generation = self.begin_action();
        self.apply_open_commit(generation, snapshot, refresh);
    }

    /// Apply an open only if its ticket and moment/filter are still current.
    pub fn apply_open_commit(
        &mut self,
        ticket: ActionTicket,
        snapshot: ReaderSnapshot,
        refresh: Refresh,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        self.reader = Some(ReaderState::new(snapshot));
        self.note_back_list();
        self.view = View::Reader;
        self.drop_detail();
        self.error = None;
        true
    }

    /// Record the newest scroll fraction without writing it yet.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::InvalidProgress`] for non-finite fractions.
    pub fn record_scroll(
        &mut self,
        fraction: f64,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let Some(reader) = self.reader.as_mut() else {
            return Ok(());
        };
        match reader.progress.record(fraction) {
            Ok(()) => {
                reader.last_recorded_at = Some(now);
                Ok(())
            }
            Err(error) => {
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Flush a recorded scroll fraction once the debounce has elapsed.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::save_progress`].
    pub fn tick(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let Some(reader) = self.reader.as_mut() else {
            return Ok(());
        };
        let Some(last) = reader.last_recorded_at else {
            return Ok(());
        };
        if now - last < SCROLL_DEBOUNCE {
            return Ok(());
        }
        reader.last_recorded_at = None;
        let id = reader.snapshot.item.id;
        match reader.progress.flush(service, id, now) {
            Ok(()) => Ok(()),
            Err(error) => {
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Take a due progress write for a background task.
    #[must_use]
    pub fn take_tick_write(&mut self, now: OffsetDateTime) -> Option<ProgressWrite> {
        let reader = self.reader.as_mut()?;
        let last = reader.last_recorded_at?;
        if now - last < SCROLL_DEBOUNCE {
            return None;
        }
        reader.last_recorded_at = None;
        let (sequence, fraction) = reader.progress.take_due()?;
        Some(ProgressWrite {
            id: reader.snapshot.item.id,
            sequence,
            fraction,
            at: now,
            lock: reader.progress.write_lock(),
            committed_sequence: reader.progress.committed_sequence(),
        })
    }

    /// Confirm a background progress write and emit the next newer value.
    ///
    /// Stale confirmations are discarded. When the reader closed while a write
    /// was in flight, its buffer is retained until every newer value is flushed.
    pub fn confirm_progress(
        &mut self,
        write: &ProgressWrite,
        now: OffsetDateTime,
    ) -> Option<ProgressWrite> {
        if let Some(reader) = self.reader.as_mut() {
            if reader.snapshot.item.id == write.id {
                if !reader.progress.confirm(write.sequence) {
                    return None;
                }
                return next_progress_write(reader.snapshot.item.id, &mut reader.progress, now);
            }
        }
        let (id, buffer) = self.retired_progress.as_mut()?;
        if *id != write.id || !buffer.confirm(write.sequence) {
            return None;
        }
        let next = next_progress_write(*id, buffer, now);
        if next.is_none() && !buffer.has_inflight() {
            self.retired_progress = None;
        }
        next
    }

    /// Put a failed background progress write back in the pending set.
    pub fn cancel_progress(&mut self, write: &ProgressWrite) {
        if let Some(reader) = self.reader.as_mut() {
            if reader.snapshot.item.id == write.id {
                reader.progress.cancel(write.sequence);
            }
        }
        if let Some((id, buffer)) = self.retired_progress.as_mut() {
            if *id == write.id {
                buffer.cancel(write.sequence);
            }
        }
    }

    /// Close the reader, flushing its newest recorded progress.
    ///
    /// # Errors
    ///
    /// Returns a progress-write or refresh error.
    pub fn close_reader(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        if self.reader.is_none() {
            return Ok(());
        }
        let write = self.begin_close_reader(now);
        let result = background::close_reader(service, write, &self.moment, now);
        match result {
            Ok(refresh) => {
                self.apply_refresh(refresh);
                self.error = None;
                Ok(())
            }
            Err(error) => {
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Apply a reader close snapshot only if its ticket and moment/filter are current.
    pub fn apply_close_reader_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        target: View,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        self.view = target;
        if target != View::Detail {
            self.drop_detail();
        }
        self.error = None;
        true
    }

    /// Flush the reader's newest progress during window teardown.
    ///
    /// This is the single acknowledged synchronous write on the teardown path:
    /// the window is going away before the debounce can fire, so the final value
    /// must reach the database before the process exits.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::save_progress`].
    pub fn flush_reader_on_close(
        &mut self,
        service: &DesktopService,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let Some(mut reader) = self.reader.take() else {
            return Ok(());
        };
        reader.progress.close();
        let result = reader.progress.flush(service, reader.snapshot.item.id, now);
        self.view = View::Bench;
        self.drop_detail();
        result
    }

    /// Close the reader to `target` and return any write for a background task.
    ///
    /// If a write is already in flight the buffer is retained; its confirmation
    /// emits the newer value instead of starting an overlapping write.
    #[must_use]
    pub fn begin_close_reader_to(
        &mut self,
        target: View,
        now: OffsetDateTime,
    ) -> Option<ProgressWrite> {
        let mut reader = self.reader.take()?;
        reader.progress.close();
        self.view = target;
        if target != View::Detail {
            self.drop_detail();
        }
        let id = reader.snapshot.item.id;
        if let Some((sequence, fraction)) = reader.progress.take_due() {
            return Some(ProgressWrite {
                id,
                sequence,
                fraction,
                at: now,
                lock: reader.progress.write_lock(),
                committed_sequence: reader.progress.committed_sequence(),
            });
        }
        if reader.progress.has_inflight() {
            self.retired_progress = Some((id, reader.progress));
        }
        None
    }

    /// Close the reader to the bench and return any write for a background task.
    #[must_use]
    pub fn begin_close_reader(&mut self, now: OffsetDateTime) -> Option<ProgressWrite> {
        self.begin_close_reader_to(View::Bench, now)
    }

    /// Close the reader session underneath the palette, if there is one.
    ///
    /// Every palette action that leaves or changes the open article goes
    /// through here, exactly as `Cmd+K` leaves the reader through the normal
    /// close path: pending progress is returned as a write for a background
    /// task and the reader state is dropped. A palette that was opened over the
    /// reader now restores the bench on Esc, because there is no reader left.
    #[must_use]
    pub fn close_reader_for_palette(&mut self, now: OffsetDateTime) -> Option<ProgressWrite> {
        self.reader.as_ref()?;
        let write = self.begin_close_reader_to(View::Bench, now);
        if self.palette.previous_view == Some(View::Reader) {
            self.palette.previous_view = Some(View::Bench);
        }
        write
    }

    /// Close the reader session only when `id` is the article it shows.
    #[must_use]
    pub fn close_reader_for_palette_item(
        &mut self,
        id: ItemId,
        now: OffsetDateTime,
    ) -> Option<ProgressWrite> {
        if self.reader_id() == Some(id) {
            self.close_reader_for_palette(now)
        } else {
            None
        }
    }

    /// Take the reader-close write a key handler could not return directly.
    #[must_use]
    pub const fn take_deferred_progress_write(&mut self) -> Option<ProgressWrite> {
        self.deferred_progress_write.take()
    }

    /// Persist a palette-close write on the synchronous controller path.
    pub(super) fn save_palette_close_write(
        &mut self,
        service: &DesktopService,
        write: Option<ProgressWrite>,
    ) {
        if let Err(error) = background::save_progress(service, write) {
            self.report_error(&error);
        }
    }
}
