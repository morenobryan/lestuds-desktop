//! UI-free session state and actions for the desktop study loop.
//!
//! The controller owns the moment, the current bench and inbox snapshots,
//! selection, the reader session and its debounced progress buffer. Views render
//! this state and call the same actions the acceptance test drives, so keyboard
//! routing and selection rules have one implementation.
//!
//! The `impl Controller` is split by screen into the sibling modules below; the
//! types each screen owns live beside it and are re-exported here.

use crate::background;
use crate::calendar::CalendarState;
use crate::library::LibraryStatus;
use crate::service::{BenchSnapshot, DesktopError, DesktopService, ExtractionView, ProgressBuffer};
use crate::settings::SettingsService;
use lestuds_api::{ChangeEvent, ExtractionGate, RunTrigger, WorkerTrigger};
use lestuds_core::{Bench, Item, ItemId, Moment, Place, Section, SectionId};
use lestuds_store::config::{Config, ReaderFontSize, ReaderLineWidth};
use lestuds_store::RunId;
use serde::Serialize;
use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use time::OffsetDateTime;

mod bench;
mod calendar;
mod capture;
mod detail;
mod focus;
mod inbox;
mod keys;
mod lanes;
mod library;
mod lifecycle;
mod nav;
mod notices;
mod reader;
mod refresh;
mod review;
mod search;
mod session;

pub use capture::FILED_REFRESHING;
use capture::{EXTRACTION_FAILED, EXTRACTION_RETRYING};
pub(crate) use detail::{estimate_input_text, ESTIMATE_HELP};
pub use detail::{external_open_url, DetailField, DetailState, DetailWrite};
pub use focus::{focus_toggle_target, FocusChange};
use keys::normalized_key;
pub use keys::{KeyAction, KeyModifiers};
pub use lifecycle::SNOOZE_WINDOW;
use reader::ReaderState;
pub use reader::{ProgressWrite, SCROLL_DEBOUNCE};
use refresh::refresh_has_lane;
pub use refresh::{ActionTicket, ExtractionTicket, Refresh};
pub use review::{ReviewState, ReviewTab, ReviewTicket, RunNotice, RunUpdate};
use search::PaletteTriage;
pub use search::{
    medium_label, SearchActivation, SearchPalettePhase, SearchPaletteState, SEARCH_DEBOUNCE,
    SEARCH_PALETTE_HINTS,
};
pub use session::Session;

/// Session state over the desktop service.
///
/// Actions are synchronous so tests can drive them directly. The native views
/// run the service-facing work they call on a background executor and apply the
/// returned [`Refresh`] on the UI thread.
// The session has independent lifecycle booleans for capture, extraction,
// URL editing and pass state; grouping them into enums would obscure the actions.
#[allow(clippy::struct_excessive_bools)]
pub struct Controller {
    extraction: WorkerTrigger,
    settings: Option<SettingsService>,
    moment: Moment,
    bench: BenchSnapshot,
    inbox: Vec<Item>,
    sections: Vec<Section>,
    inbox_extraction: std::collections::HashMap<ItemId, ExtractionView>,
    lane_counts: std::collections::HashMap<SectionId, usize>,
    bench_selection: Option<ItemId>,
    inbox_selection: Option<ItemId>,
    library: Vec<Item>,
    library_selection: Option<ItemId>,
    library_status: LibraryStatus,
    library_lane: Option<SectionId>,
    inbox_batch: HashSet<ItemId>,
    lane_picker: Option<SectionId>,
    /// The picker is open with no lane to highlight: there are no lanes yet.
    lane_picker_empty: bool,
    /// The picker's new-lane name, and whether its field has focus.
    new_lane_input: String,
    new_lane_editing: bool,
    lane_picker_generation: u64,
    focus_committed: Option<SectionId>,
    focus_pending: Option<FocusChange>,
    focus_queued: Option<FocusChange>,
    view: View,
    reader: Option<ReaderState>,
    url_input: String,
    url_editing: bool,
    /// The list (Bench or Inbox) the open reader or item screen was entered from; ⌘← returns
    /// there.
    back_list: View,
    error: Option<String>,
    extraction_pending: bool,
    extraction_failed: bool,
    capture_in_flight: bool,
    extraction_running: bool,
    notice: Option<String>,
    sticky_notice: Option<String>,
    /// The notice text that reports a success; any other notice is a warning.
    confirmed_notice: Option<String>,
    /// Text of a confirmation that always expires, whatever words it contains.
    transient_notice: Option<String>,
    lane_picker_single: Option<ItemId>,
    /// The Bench explainer was dismissed before (from the saved config).
    bench_guide_seen: bool,
    /// The Help menu asked for the explainer again this session.
    bench_guide_pinned: bool,
    in_flight_items: HashSet<ItemId>,
    refresh_generation: u64,
    filter_generation: u64,
    action_generation: u64,
    action_commit_generation: u64,
    extraction_generation: u64,
    retired_progress: Option<(ItemId, ProgressBuffer)>,
    /// A reader-close write produced inside a key handler, for the shell to run.
    deferred_progress_write: Option<ProgressWrite>,
    review: ReviewState,
    review_in_flight: Option<ReviewTicket>,
    run_trigger: Option<RunTrigger>,
    active_run: Option<RunId>,
    palette: SearchPaletteState,
    search_revision: u64,
    detail: Option<DetailState>,
    /// Detail results whose action ticket is not newer than this are dropped.
    detail_floor: u64,
    reader_font_size: ReaderFontSize,
    reader_line_width: ReaderLineWidth,
    reader_persist_pending: bool,
    reader_persist_queued: bool,
    palette_triage: Option<PaletteTriage>,
    palette_triage_guard: Option<ItemId>,
    palette_triage_ticket: Option<ActionTicket>,
    calendar: CalendarState,
}

/// Which primary screen the session is showing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    /// The ranked bench.
    Bench,
    /// The inbox capture queue.
    Inbox,
    /// Every queued, reading or done item.
    Library,
    /// One article in the offline reader.
    Reader,
    /// The freshness suggestion and audit verdict queue.
    Review,
    /// One non-article item's detail screen.
    Detail,
    /// Connection, token and capture settings.
    Settings,
}

pub(super) fn empty_bench() -> BenchSnapshot {
    BenchSnapshot {
        bench: Bench {
            entries: Vec::new(),
            excluded_by_place: 0,
            snoozed: 0,
            later: Vec::new(),
        },
        rows: std::collections::HashMap::new(),
        better_place: None,
        place: Place::Desk,
    }
}

impl Controller {
    /// Build a session over an open service and load its initial snapshot.
    ///
    /// The controller keeps no handle to the service: the host owns it and passes
    /// it to every action and job that touches the store. `home` only locates the
    /// presentation config.
    ///
    /// # Errors
    ///
    /// Returns an error if the initial snapshot cannot be read.
    pub fn open(home: &Path, service: &DesktopService) -> Result<Self, DesktopError> {
        let now = OffsetDateTime::now_utc();
        // Reader typography is presentation state, not store state. Load it at
        // startup so a restart keeps the configured values; an unreadable config
        // falls back to the documented defaults rather than failing the app.
        let config = Config::load(home).unwrap_or_default();
        let mut controller = Self {
            extraction: WorkerTrigger::new(
                ExtractionGate::default(),
                tokio::sync::broadcast::channel::<ChangeEvent>(1).0,
                Arc::default(),
            ),
            settings: None,
            moment: Moment {
                minutes: Some(15),
                place: Place::Desk,
                section: None,
            },
            bench: empty_bench(),
            inbox: Vec::new(),
            sections: Vec::new(),
            inbox_extraction: std::collections::HashMap::new(),
            lane_counts: std::collections::HashMap::new(),
            bench_selection: None,
            inbox_selection: None,
            library: Vec::new(),
            library_selection: None,
            library_status: LibraryStatus::Active,
            library_lane: None,
            inbox_batch: HashSet::new(),
            lane_picker: None,
            lane_picker_empty: false,
            new_lane_input: String::new(),
            new_lane_editing: false,
            lane_picker_generation: 0,
            focus_committed: None,
            focus_pending: None,
            focus_queued: None,
            view: View::Bench,
            reader: None,
            url_input: String::new(),
            back_list: View::Bench,
            url_editing: false,
            error: None,
            extraction_pending: false,
            extraction_failed: false,
            capture_in_flight: false,
            extraction_running: false,
            notice: None,
            sticky_notice: None,
            confirmed_notice: None,
            transient_notice: None,
            lane_picker_single: None,
            bench_guide_seen: config.bench_guide_seen,
            bench_guide_pinned: false,
            in_flight_items: HashSet::new(),
            refresh_generation: 0,
            filter_generation: 0,
            action_generation: 0,
            action_commit_generation: 0,
            extraction_generation: 0,
            retired_progress: None,
            deferred_progress_write: None,
            review: ReviewState::default(),
            review_in_flight: None,
            run_trigger: None,
            active_run: None,
            palette: SearchPaletteState::default(),
            search_revision: 0,
            detail: None,
            detail_floor: 0,
            reader_font_size: config.reader_font_size,
            reader_line_width: config.reader_line_width,
            reader_persist_pending: false,
            reader_persist_queued: false,
            palette_triage: None,
            palette_triage_guard: None,
            palette_triage_ticket: None,
            calendar: CalendarState::new(config.calendar_awareness),
        };
        controller.refresh(service, now)?;
        Ok(controller)
    }

    /// Read a consistent snapshot from a service without touching session state.
    ///
    /// # Errors
    ///
    /// Returns an error if the bench, inbox or sections cannot be read.
    pub fn collect(
        service: &DesktopService,
        moment: &Moment,
        now: OffsetDateTime,
    ) -> Result<Refresh, DesktopError> {
        background::collect(service, moment, now)
    }

    /// The handle to the one extraction loop (the hosted API's worker).
    #[must_use]
    pub fn extraction_trigger(&self) -> WorkerTrigger {
        self.extraction.clone()
    }

    /// Adopt the trigger of the hosted API's worker loop.
    pub fn set_extraction_trigger(&mut self, trigger: WorkerTrigger) {
        self.extraction = trigger;
    }

    /// Adopt the settings service so triage can remember the last-used lane.
    pub fn set_settings(&mut self, settings: Option<SettingsService>) {
        self.settings = settings;
    }

    /// The current moment filters.
    #[must_use]
    pub const fn moment(&self) -> Moment {
        self.moment
    }

    /// The current ranked bench.
    #[must_use]
    pub const fn bench(&self) -> &BenchSnapshot {
        &self.bench
    }

    /// The current inbox rows.
    #[must_use]
    pub fn inbox(&self) -> &[Item] {
        &self.inbox
    }

    /// Every known section.
    #[must_use]
    pub fn sections(&self) -> &[Section] {
        &self.sections
    }
}
