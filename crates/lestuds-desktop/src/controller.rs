//! GPUI-free session state and actions for the desktop study loop.
//!
//! The controller owns the moment, the current bench and inbox snapshots,
//! selection, the reader session and its debounced progress buffer. Views render
//! this state and call the same actions the acceptance test drives, so keyboard
//! routing and selection rules have one implementation.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};

use lestuds_api::{ExtractionGate, RunTrigger, RunTriggerError};
use lestuds_core::{
    parse_duration_minutes, Bench, Item, ItemId, ItemState, Medium, Moment, Place, Section,
    SectionId,
};
use lestuds_extract::WorkerReport;
use lestuds_store::config::{Config, ReaderFontSize, ReaderLineWidth};
use lestuds_store::{
    InsertOutcome, MoveDirection, MoveOutcome, Run, RunId, RunKind, RunStatus, Store, StoreError,
    VerdictAction,
};
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};

use crate::background;
use crate::calendar::{
    CalendarAccess, CalendarApplied, CalendarOutcome, CalendarSave, CalendarState, CalendarTicket,
    CalendarToggle, CalendarTrigger, MomentSource, Verdict,
};
use crate::library::{self, LibraryStatus};
use crate::review::{ReviewDecision, ReviewSnapshot, SuggestionRow, VerdictRow};
use crate::server::ChangeInbox;
use crate::service::{
    BenchSnapshot, DesktopError, DesktopService, DetailSnapshot, ExtractionView, ProgressBuffer,
    ReaderSnapshot, SearchRow, SEARCH_LIMIT,
};
use crate::settings::SettingsService;

/// Maximum number of due extraction jobs one bounded worker pass may claim.
pub const MAX_EXTRACTION_JOBS: usize = 4;

/// Minimum quiet time before a recorded scroll position is persisted.
pub const SCROLL_DEBOUNCE: Duration = Duration::milliseconds(500);

/// Quiet time after the last palette keystroke before the query runs.
pub const SEARCH_DEBOUNCE: Duration = Duration::milliseconds(120);

/// How far a keyboard snooze pushes an item.
/// The palette notice after a filing that succeeded while its snapshot went stale.
pub const FILED_REFRESHING: &str = "Filed; refreshing.";

pub const SNOOZE_WINDOW: Duration = Duration::hours(24);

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

/// Which review column is showing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReviewTab {
    /// Pending refresh suggestions.
    #[default]
    Suggestions,
    /// Pending audit verdicts.
    Verdicts,
}

/// A review decision reserved under one action ticket.
///
/// Only one review decision may be in flight at a time. The ticket is accepted
/// only while the action generation and the moment/filter generation are still
/// current, so an event refresh started before the decision cannot restore a
/// decided row and two decisions cannot apply out of order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReviewTicket {
    /// The decision the worker should execute.
    pub decision: ReviewDecision,
    ticket: ActionTicket,
}

/// What a run row update did to the visible notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunUpdate {
    /// The run is still executing.
    Running,
    /// The run reached a terminal row.
    Terminal,
    /// A newer run replaced this one, so the notice was left alone.
    Stale,
}

/// The run-status line under the Review trigger buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunNotice {
    /// The command was started and is still executing.
    Running {
        /// Refresh or audit.
        kind: RunKind,
        /// The section display name.
        section: String,
        /// The created run.
        run_id: RunId,
    },
    /// The command finished; proposals may have been posted.
    Finished {
        /// Refresh or audit.
        kind: RunKind,
        /// The section display name.
        section: String,
        /// The terminal run.
        run_id: RunId,
        /// How many suggestions or verdicts the run recorded.
        proposals: u32,
        /// The bounded output tail, when the command produced one.
        log: Option<String>,
    },
    /// The command failed, timed out or was interrupted.
    Failed {
        /// Refresh or audit.
        kind: RunKind,
        /// The section display name.
        section: String,
        /// The terminal run.
        run_id: RunId,
        /// The bounded output tail or failure explanation.
        log: Option<String>,
    },
    /// The trigger itself was rejected before a run started.
    Error {
        /// Refresh or audit.
        kind: RunKind,
        /// A user-facing reason.
        message: String,
    },
}

/// The run named by its outcome, matching the Review buttons.
const fn run_gerund(kind: RunKind) -> &'static str {
    match kind {
        RunKind::Refresh => "finding new items",
        RunKind::Audit => "checking for outdated items",
    }
}

/// The same phrase capitalised for the start of a sentence.
const fn run_title(kind: RunKind) -> &'static str {
    match kind {
        RunKind::Refresh => "Finding new items",
        RunKind::Audit => "Checking for outdated items",
    }
}

impl RunNotice {
    /// A one-line description for the review banner.
    #[must_use]
    pub fn message(&self) -> String {
        match self {
            Self::Running { kind, section, .. } => {
                format!("{} for {section}…", run_title(*kind))
            }
            Self::Finished {
                kind,
                section,
                proposals,
                ..
            } => format!(
                "Finished {} for {section}: {proposals} proposal{}",
                run_gerund(*kind),
                if *proposals == 1 { "" } else { "s" }
            ),
            Self::Failed { kind, section, .. } => {
                format!("{} failed for {section}", run_title(*kind))
            }
            Self::Error { kind, message } => {
                format!("{} could not start: {message}", run_title(*kind))
            }
        }
    }

    /// The bounded log tail, when the terminal notice carries one.
    #[must_use]
    pub fn log(&self) -> Option<&str> {
        match self {
            Self::Finished { log, .. } | Self::Failed { log, .. } => log.as_deref(),
            Self::Running { .. } | Self::Error { .. } => None,
        }
    }
}

/// The interactive state of the freshness review screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewState {
    /// Pending suggestions and verdicts, oldest first.
    pub queue: ReviewSnapshot,
    /// The visible column.
    pub tab: ReviewTab,
    /// The selected suggestion on the Suggestions tab.
    pub selected_suggestion: Option<lestuds_store::SuggestionId>,
    /// The selected verdict on the Verdicts tab.
    pub selected_verdict: Option<lestuds_store::VerdictId>,
    /// Whether a delete verdict is waiting for its second `d`.
    pub confirm_delete: bool,
    /// The exact verdict that armed [`ReviewState::confirm_delete`].
    pub confirm_delete_for: Option<lestuds_store::VerdictId>,
    /// Restrict rows and trigger buttons to one section; `None` shows all.
    pub section_filter: Option<SectionId>,
    /// The newest hint or action result.
    pub notice: Option<String>,
    /// Whether [`ReviewState::notice`] confirms a success rather than warns.
    pub notice_confirmed: bool,
    /// The newest refresh/audit run status.
    pub run: Option<RunNotice>,
}

impl Default for ReviewState {
    fn default() -> Self {
        Self {
            queue: ReviewSnapshot::default(),
            tab: ReviewTab::Suggestions,
            selected_suggestion: None,
            selected_verdict: None,
            confirm_delete: false,
            confirm_delete_for: None,
            section_filter: None,
            notice: None,
            notice_confirmed: false,
            run: None,
        }
    }
}

/// A ticket identifying one action attempt.
///
/// An action snapshot is accepted only while both its monotonic action ticket
/// and the moment/filter generation it started under are current. Starting a
/// newer action retires an older one even when the filters did not change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionTicket {
    action: u64,
    filter: u64,
}

/// A ticket capturing the state at the start of an extraction pass.
///
/// Extraction is background work: it must not retire user actions, but a snapshot
/// from before a filter change or an action commit must not be applied later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtractionTicket {
    pass: u64,
    filter: u64,
    actions_committed: u64,
}

/// Modifier state for one key press.
// A modifier set is naturally four independent flags; splitting them into
// two-variant enums would obscure the mapping from GPUI's modifier struct.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyModifiers {
    /// Command on macOS.
    pub command: bool,
    /// Control on any platform.
    pub control: bool,
    /// Option/Alt.
    pub alt: bool,
    /// Shift.
    pub shift: bool,
}

impl KeyModifiers {
    /// Whether a command, control or alt modifier is active.
    ///
    /// Shift is deliberately excluded: it selects the reorder keys and still
    /// types uppercase in an editable field.
    #[must_use]
    pub const fn any(self) -> bool {
        self.command || self.control || self.alt
    }
}

/// The start of the notice when a captured page could not be fetched.
const EXTRACTION_FAILED: &str = "Couldn't fetch";
/// The notice while a failed fetch is being retried.
const EXTRACTION_RETRYING: &str = "Retrying the fetch";
/// How much of a title the failed-fetch notice quotes.
const FAILED_TITLE_CHARS: usize = 28;

/// What a key press asks the native shell to do off the UI thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyAction {
    /// Nothing beyond the state change already applied.
    None,
    /// The moment filters changed; reload the bench in the background.
    RefreshMoment,
    /// Capture the inline URL, then extract it.
    CaptureUrl,
    /// Open the selected bench row.
    OpenSelected,
    /// Complete the selected bench or reader item.
    CompleteSelected,
    /// Snooze the selected bench or reader item.
    SnoozeSelected,
    /// Arm or confirm deleting the selected inbox row, open item or palette result.
    DeleteSelected,
    /// Flush and close the reader back to the bench.
    CloseReader,
    /// Flush and close the reader straight to the inbox.
    CloseReaderToInbox,
    /// Flush and close the reader straight to the library.
    CloseReaderToLibrary,
    /// Open the selected library row by its kind.
    OpenLibrarySelected,
    /// Focus the inline URL field.
    BeginUrlEdit,
    /// Blur/clear the inline URL field.
    CancelUrlEdit,
    /// Accept the selected suggestion or verdict.
    ReviewAccept,
    /// Reject the selected suggestion or dismiss the selected verdict.
    ReviewReject,
    /// Arm or execute the delete-verdict confirmation.
    ReviewConfirmDelete,
    /// Move the selected bench item one row within its estimate group.
    MoveSelected(MoveDirection),
    /// Toggle the focus on the selected bench item's lane.
    ToggleFocus,
    /// Confirm the lane picker and triage the batch into this section.
    TriageBatch(SectionId),
    /// Run the current palette query on the background executor.
    SearchPalette,
    /// Open the selected palette result by its medium.
    SearchActivate,
    /// Mark the selected palette result done.
    SearchComplete,
    /// Persist the reader's new, already-applied smaller body size.
    ReaderFontSmaller,
    /// Persist the reader's new, already-applied larger body size.
    ReaderFontLarger,
    /// Persist the reader's new, already-applied narrower column.
    ReaderWidthNarrower,
    /// Persist the reader's new, already-applied wider column.
    ReaderWidthWider,
    /// Open the detail item's URL in the system browser or PDF viewer.
    OpenDetailExternal,
    /// Mark the detail item watched/read.
    MarkDetailConsumed,
    /// Persist the active detail field.
    SaveDetailField,
}

/// Interactive state for the command-K search palette.
///
/// The palette is an overlay: `previous_view` is the screen to restore on Esc.
/// Rows are snapshots from the store's FTS search; the render path only reads
/// them and never opens the database.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SearchPaletteState {
    /// Whether the overlay is visible.
    pub open: bool,
    /// The current query text.
    pub query: String,
    /// The newest result snapshot, best match first.
    pub rows: Vec<SearchRow>,
    /// The selected row, stable by item id.
    pub selected: Option<ItemId>,
    /// The screen the palette was opened over.
    pub previous_view: Option<View>,
    /// Whether the current non-blank query is still waiting for its snapshot.
    pub searching: bool,
    /// The newest search failure for this query revision, shown inline.
    pub error: Option<String>,
    /// A palette-owned hint, such as a rejected triage target.
    pub notice: Option<String>,
    /// Whether the newest snapshot was emptied by completing its last row.
    pub completed: bool,
}

/// The visible states of the palette card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchPalettePhase {
    /// No query yet; the card invites typing.
    Blank,
    /// A non-blank query is waiting for its debounced search.
    Searching,
    /// The current query failed; show the error, never "no matches".
    Error,
    /// The query completed with no rows.
    NoMatches,
    /// The only remaining row was completed, not unmatched.
    NoMoreResults,
    /// The current query has at least one row.
    Results,
}

/// The palette key hints shown in the native card, as `(key, action)` pairs.
pub const SEARCH_PALETTE_HINTS: [(&str, &str); 5] = [
    ("↵", "open"),
    ("⌘T", "file"),
    ("⌘X", "mark done"),
    ("⌘⌫", "delete"),
    ("Esc", "close"),
];

/// A human-readable medium label for palette and bench rows.
#[must_use]
pub const fn medium_label(medium: Medium) -> &'static str {
    match medium {
        Medium::Article => "Article",
        Medium::Paper => "Paper",
        Medium::Video => "Video",
        Medium::Book => "Book",
        Medium::Project => "Project",
        Medium::Course => "Course",
        Medium::Podcast => "Podcast",
    }
}

/// How Enter should route the selected search result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchActivation {
    /// Open an article in the offline reader.
    Reader(ItemId),
    /// Show a non-article detail screen, a Task 4 view.
    Detail(ItemId),
    /// Bring a done or archived result back to the inbox.
    BringBack(ItemId),
}

/// Capture confirmations. An extraction pass appends its own outcome to these
/// instead of replacing them.
const CAPTURE_SAVED: &str = "Saved";
const CAPTURE_SAVED_TO_INBOX: &str = "Saved to Inbox";
const CAPTURE_ALREADY_IN_INBOX: &str = "Already in your Inbox";
const CAPTURE_ALREADY_ON_BENCH: &str = "Already on your Bench";
const CAPTURE_BROUGHT_BACK: &str = "Brought back to Inbox";
const CAPTURE_ALREADY_ELSEWHERE: &str =
    "Already saved, and not on the Bench or in the Inbox. Press ⌘K to find it.";
const CAPTURE_NOTICES: [&str; 6] = [
    CAPTURE_BROUGHT_BACK,
    CAPTURE_SAVED_TO_INBOX,
    CAPTURE_SAVED,
    CAPTURE_ALREADY_IN_INBOX,
    CAPTURE_ALREADY_ON_BENCH,
    CAPTURE_ALREADY_ELSEWHERE,
];

/// A consistent read of every collection the session displays.
#[derive(Debug, Clone, PartialEq)]
pub struct Refresh {
    /// The ranked bench for the session's moment.
    pub bench: BenchSnapshot,
    /// Inbox items, newest update first.
    pub inbox: Vec<Item>,
    /// Every queued, reading or done item, unordered; the Library filters and orders them.
    pub library: Vec<Item>,
    /// Every section, in display order.
    pub sections: Vec<Section>,
    /// Extraction status for each inbox row.
    pub inbox_extraction: std::collections::HashMap<ItemId, ExtractionView>,
    /// Live (queued or reading) item counts per lane; a lane with none is absent.
    pub lane_counts: std::collections::HashMap<SectionId, usize>,
    /// Pending freshness rows with display names.
    pub reviews: ReviewSnapshot,
}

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

struct ReaderState {
    snapshot: ReaderSnapshot,
    progress: ProgressBuffer,
    last_recorded_at: Option<OffsetDateTime>,
}

impl ReaderState {
    fn new(snapshot: ReaderSnapshot) -> Self {
        Self {
            snapshot,
            progress: ProgressBuffer::new(),
            last_recorded_at: None,
        }
    }
}

/// What an unreadable estimate says.
pub(crate) const ESTIMATE_HELP: &str = "Use minutes, like 45 or 1h30.";

/// An estimate as the text an editor starts with (`45m`, `2h`, `1h 30m`); the parser reads it back.
pub(crate) fn estimate_input_text(minutes: u32) -> String {
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes}m"),
        (hours, 0) => format!("{hours}h"),
        (hours, minutes) => format!("{hours}h {minutes}m"),
    }
}

/// One editable field on a non-article detail screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailField {
    /// A video's or paper's manual position hint.
    PositionHint,
    /// A book's current page.
    Page,
    /// A book's total pages.
    TotalPages,
    /// A project's plain-text notes.
    Notes,
    /// The estimate, in minutes; every kind has it.
    Estimate,
    /// A course's progress, in percent.
    Progress,
}

/// The interactive state of one non-article detail screen.
///
/// The item is a snapshot taken when the screen opened or after a committed
/// write; the render path never reads SQLite. Inputs hold the editable text and
/// are only reset after a successful write or a fresh route, so a rejected
/// value keeps its text for correction.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailState {
    /// The current item row.
    pub item: Item,
    /// The section display name, when the item is filed.
    pub section_name: Option<String>,
    /// The field that currently owns keyboard input, if any.
    pub active: Option<DetailField>,
    /// Editable position hint text.
    pub position_input: String,
    /// Editable current-page text.
    pub page_input: String,
    /// Editable total-pages text.
    pub total_input: String,
    /// Editable notes text.
    pub notes_input: String,
    /// Editable estimate text.
    pub estimate_input: String,
    /// Editable course progress text, in percent.
    pub progress_input: String,
    /// A field-level validation or write error.
    pub error: Option<String>,
}

impl DetailState {
    /// Build a detail state from one service snapshot.
    #[must_use]
    pub fn from_snapshot(snapshot: DetailSnapshot) -> Self {
        let mut state = Self {
            item: snapshot.item,
            section_name: snapshot.section_name,
            active: None,
            position_input: String::new(),
            page_input: String::new(),
            total_input: String::new(),
            notes_input: String::new(),
            estimate_input: String::new(),
            progress_input: String::new(),
            error: None,
        };
        state.reset_inputs();
        state
    }

    /// Replace the item after a committed write and clear the active field.
    fn apply_item(&mut self, item: Item, section_name: Option<String>) {
        self.item = item;
        self.section_name = section_name;
        self.active = None;
        self.error = None;
        self.reset_inputs();
    }

    fn committed_total(&self) -> String {
        self.item
            .total_pages
            .map_or_else(String::new, |total| total.to_string())
    }

    fn committed_page(&self) -> String {
        self.item.total_pages.map_or_else(String::new, |total| {
            let page = (self.item.progress * f64::from(total)).round();
            format!("{page:.0}")
        })
    }

    fn committed_progress(&self) -> String {
        format!("{:.0}", self.item.progress * 100.0)
    }

    fn reset_inputs(&mut self) {
        self.progress_input = self.committed_progress();
        self.position_input = self.item.position_hint.clone().unwrap_or_default();
        self.total_input = self.committed_total();
        self.page_input = self.committed_page();
        self.notes_input = self.item.notes.clone().unwrap_or_default();
        self.estimate_input = self
            .item
            .est_minutes
            .map_or_else(String::new, estimate_input_text);
    }

    /// The editable text for one field.
    #[must_use]
    pub fn input(&self, field: DetailField) -> &str {
        match field {
            DetailField::PositionHint => &self.position_input,
            DetailField::Page => &self.page_input,
            DetailField::TotalPages => &self.total_input,
            DetailField::Notes => &self.notes_input,
            DetailField::Estimate => &self.estimate_input,
            DetailField::Progress => &self.progress_input,
        }
    }

    const fn input_mut(&mut self, field: DetailField) -> &mut String {
        match field {
            DetailField::PositionHint => &mut self.position_input,
            DetailField::Page => &mut self.page_input,
            DetailField::TotalPages => &mut self.total_input,
            DetailField::Notes => &mut self.notes_input,
            DetailField::Estimate => &mut self.estimate_input,
            DetailField::Progress => &mut self.progress_input,
        }
    }

    /// Whether this medium has the given detail field.
    #[must_use]
    pub fn supports(&self, field: DetailField) -> bool {
        match field {
            DetailField::PositionHint => {
                matches!(
                    self.item.medium,
                    Medium::Video | Medium::Paper | Medium::Podcast
                )
            }
            DetailField::Page | DetailField::TotalPages => self.item.medium == Medium::Book,
            DetailField::Notes => matches!(self.item.medium, Medium::Project | Medium::Course),
            DetailField::Estimate => true,
            DetailField::Progress => self.item.medium == Medium::Course,
        }
    }
}

/// One validated detail write prepared for a background task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailWrite {
    /// Save a video's or paper's manual position hint.
    PositionHint {
        /// The item being edited.
        id: ItemId,
        /// The trimmed hint text; an empty value clears the column.
        hint: String,
    },
    /// Save a book's page and total.
    Pages {
        /// The item being edited.
        id: ItemId,
        /// The current page.
        page: u32,
        /// The positive total.
        total: u32,
    },
    /// Save a course's progress.
    Progress {
        /// The item being edited.
        id: ItemId,
        /// Whole percent, 0 to 100.
        percent: u8,
    },
    /// Save a project's plain-text notes.
    Notes {
        /// The item being edited.
        id: ItemId,
        /// The notes text; an empty value clears them.
        notes: String,
    },
    /// Save the estimate.
    Estimate {
        /// The item being edited.
        id: ItemId,
        /// The parsed minutes; `None` clears the estimate.
        minutes: Option<u32>,
    },
}

impl DetailWrite {
    /// The item this write targets.
    #[must_use]
    pub const fn id(&self) -> ItemId {
        match self {
            Self::PositionHint { id, .. }
            | Self::Pages { id, .. }
            | Self::Progress { id, .. }
            | Self::Notes { id, .. }
            | Self::Estimate { id, .. } => *id,
        }
    }
}

/// The inbox batch and selection displaced by a one-off palette triage.
///
/// The lane picker normally operates on the inbox multi-select. A palette
/// triage seats a single row in the picker, so the real batch is saved here and
/// restored when the picker closes (cancel, commit or navigation away).
struct PaletteTriage {
    id: ItemId,
    batch: HashSet<ItemId>,
    selection: Option<ItemId>,
    palette: SearchPaletteState,
    submitting: bool,
    ticket: Option<ActionTicket>,
}

/// A focus value requested by a toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusChange {
    /// Focus this section.
    Set(SectionId),
    /// Clear the focus.
    Clear,
}

impl FocusChange {
    /// Convert from the store's optional focus value.
    #[must_use]
    pub const fn from_value(value: Option<SectionId>) -> Self {
        match value {
            Some(id) => Self::Set(id),
            None => Self::Clear,
        }
    }

    /// Convert to the store's optional focus value.
    #[must_use]
    pub const fn value(self) -> Option<SectionId> {
        match self {
            Self::Set(id) => Some(id),
            Self::Clear => None,
        }
    }
}

/// Session state over the desktop service.
///
/// Actions are synchronous so tests can drive them directly. The native views
/// run the service-facing work they call on a background executor and apply the
/// returned [`Refresh`] on the UI thread.
// The session has independent lifecycle booleans for capture, extraction,
// URL editing and pass state; grouping them into enums would obscure the actions.
#[allow(clippy::struct_excessive_bools)]
pub struct Controller {
    home: PathBuf,
    service: DesktopService,
    extraction_gate: ExtractionGate,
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

impl Controller {
    /// Open the shared database and load an initial session snapshot.
    ///
    /// # Errors
    ///
    /// Returns an error if the database cannot be opened, migrated or read.
    pub fn open(home: &Path) -> Result<Self, DesktopError> {
        let service = DesktopService::open(home)?;
        let now = OffsetDateTime::now_utc();
        // Reader typography is presentation state, not store state. Load it at
        // startup so a restart keeps the configured values; an unreadable config
        // falls back to the documented defaults rather than failing the app.
        let config = Config::load(home).unwrap_or_default();
        let mut controller = Self {
            home: home.to_path_buf(),
            service,
            extraction_gate: ExtractionGate::default(),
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
        controller.refresh(now)?;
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

    /// The home directory this session uses.
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// A cheap clone of the session's service for a worker job: it shares the
    /// already-open store instead of reopening and migrating the database.
    #[must_use]
    pub fn service_handle(&self) -> DesktopService {
        self.service.clone()
    }

    /// The shared store handle, for hosting the API over the same database.
    #[must_use]
    pub fn store(&self) -> Arc<Store> {
        Arc::clone(self.service.store())
    }

    /// The process-wide extraction gate shared with the server loop.
    #[must_use]
    pub fn extraction_gate(&self) -> ExtractionGate {
        Arc::clone(&self.extraction_gate)
    }

    /// Adopt the gate owned by the hosted API and its worker loop.
    pub fn set_extraction_gate(&mut self, gate: ExtractionGate) {
        self.extraction_gate = gate;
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

    /// The line colour index of the lane `name`: its chosen colour, else its position in [`Self::sections`] mod 8.
    /// `None` when no such lane exists (an unfiled item, or a dash).
    #[must_use]
    pub fn lane_colour_of_name(&self, name: &str) -> Option<u8> {
        self.sections
            .iter()
            .enumerate()
            .find(|(_, section)| section.name == name)
            .map(|(position, section)| crate::theme::lane_colour(section, position))
    }

    /// The line colour index of the lane with `id`.
    #[must_use]
    pub fn lane_colour_of_id(&self, id: SectionId) -> Option<u8> {
        self.sections
            .iter()
            .enumerate()
            .find(|(_, section)| section.id == id)
            .map(|(position, section)| crate::theme::lane_colour(section, position))
    }

    /// How many live (queued or reading) items the lane `id` holds.
    #[must_use]
    pub fn lane_item_count(&self, id: SectionId) -> usize {
        self.lane_counts.get(&id).copied().unwrap_or(0)
    }

    /// Extraction state for an inbox row.
    #[must_use]
    pub fn inbox_extraction(&self, id: ItemId) -> Option<ExtractionView> {
        self.inbox_extraction.get(&id).copied()
    }

    /// The current primary screen.
    #[must_use]
    pub const fn view(&self) -> View {
        self.view
    }

    /// The selected item on the bench, if any.
    #[must_use]
    pub const fn selected_bench_id(&self) -> Option<ItemId> {
        self.bench_selection
    }

    /// The selected inbox item, if any.
    #[must_use]
    pub const fn selected_inbox_id(&self) -> Option<ItemId> {
        self.inbox_selection
    }

    /// Every item the Library could list, as of the last refresh.
    #[must_use]
    pub fn library(&self) -> &[Item] {
        &self.library
    }

    /// The Library's rows: filtered by status and lane, in display order.
    #[must_use]
    pub fn library_rows(&self) -> Vec<&Item> {
        library::rows(
            &self.library,
            &self.sections,
            self.library_status,
            self.library_lane,
        )
    }

    /// The Library's status filter.
    #[must_use]
    pub const fn library_status(&self) -> LibraryStatus {
        self.library_status
    }

    /// The Library's lane filter; `None` is every lane.
    #[must_use]
    pub const fn library_lane(&self) -> Option<SectionId> {
        self.library_lane
    }

    /// The selected Library row, if any.
    #[must_use]
    pub const fn selected_library_id(&self) -> Option<ItemId> {
        self.library_selection
    }

    /// Choose which states the Library lists.
    pub fn set_library_status(&mut self, status: LibraryStatus) {
        self.library_status = status;
        self.ensure_selections();
    }

    /// Filter the Library to one lane, or to every lane.
    pub fn set_library_lane(&mut self, lane: Option<SectionId>) {
        self.library_lane = lane.filter(|lane| refresh_has_lane(&self.sections, *lane));
        self.ensure_selections();
    }

    /// Select a Library row by id, if it is listed.
    pub fn select_library(&mut self, id: ItemId) {
        if self.library_rows().iter().any(|item| item.id == id) {
            self.library_selection = Some(id);
        }
    }

    /// A listed Library item's medium and state, for choosing how to open it.
    #[must_use]
    pub fn library_open_kind(&self, id: ItemId) -> Option<(Medium, ItemState)> {
        self.library_rows()
            .iter()
            .find(|item| item.id == id)
            .map(|item| (item.medium, item.state))
    }

    /// Whether the session knows this item on the Bench, in the Inbox or in the Library.
    #[must_use]
    pub fn knows_item(&self, id: ItemId) -> bool {
        self.bench_index(id).is_some()
            || self.inbox.iter().any(|item| item.id == id)
            || self.library.iter().any(|item| item.id == id)
    }

    /// An item's title and estimate from the Bench, Inbox or Library, for the estimate sheet.
    #[must_use]
    pub fn item_estimate(&self, id: ItemId) -> Option<(String, Option<u32>)> {
        self.inbox
            .iter()
            .chain(self.library.iter())
            .find(|item| item.id == id)
            .map(|item| (item.title.clone(), item.est_minutes))
            .or_else(|| self.bench_row_estimate(id))
    }

    /// The selection for the active screen.
    #[must_use]
    pub fn selected_id(&self) -> Option<ItemId> {
        match self.view {
            View::Bench => self.bench_selection,
            View::Inbox => self.inbox_selection,
            View::Library => self.library_selection,
            View::Reader => self.reader_id(),
            View::Detail => self.detail_item(),
            View::Review | View::Settings => None,
        }
    }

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

    /// The item shown on the non-article detail route.
    ///
    /// This is the loaded detail snapshot's id, never a separately stored route
    /// value, so leaving Detail (which drops the snapshot) cannot leave a stale
    /// id behind.
    #[must_use]
    pub fn detail_item(&self) -> Option<ItemId> {
        self.detail.as_ref().map(|detail| detail.item.id)
    }

    /// The open non-article detail state, if any.
    #[must_use]
    pub const fn detail(&self) -> Option<&DetailState> {
        self.detail.as_ref()
    }

    /// Mutable access for native text controls and tests.
    #[must_use]
    pub const fn detail_mut(&mut self) -> Option<&mut DetailState> {
        self.detail.as_mut()
    }

    /// The active detail field, if the screen owns a text editor.
    #[must_use]
    pub fn detail_active(&self) -> Option<DetailField> {
        self.detail.as_ref().and_then(|detail| detail.active)
    }

    /// The detail item's URL, the target of the external-open action.
    #[must_use]
    pub fn detail_url(&self) -> Option<&str> {
        self.detail
            .as_ref()
            .and_then(|detail| detail.item.url.as_deref())
    }

    /// The validated URL for the external-open action.
    ///
    /// Anything that is not an `http` or `https` link records a notice and
    /// returns `None`, so the shell never hands another scheme to `open`.
    pub fn detail_external_target(&mut self) -> Option<String> {
        let url = self.detail_url()?;
        match external_open_url(url) {
            Ok(url) => Some(url.to_owned()),
            Err(notice) => {
                self.notice = Some(notice.to_owned());
                None
            }
        }
    }

    /// Validate a link the user clicked before it is handed to the system.
    ///
    /// Anything that is not an `http` or `https` link records the same notice
    /// [`Controller::detail_external_target`] does and returns `None`.
    pub fn open_link_target(&mut self, url: &str) -> Option<String> {
        match external_open_url(url) {
            Ok(url) => Some(url.to_owned()),
            Err(notice) => {
                self.notice = Some(notice.to_owned());
                None
            }
        }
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

    /// Whether any inbox capture still waits for extraction.
    #[must_use]
    pub const fn extraction_pending(&self) -> bool {
        self.extraction_pending
    }

    /// Whether an extraction pass is actually running now.
    #[must_use]
    pub const fn extraction_running(&self) -> bool {
        self.extraction_running
    }

    /// Mark the start of one background extraction pass.
    pub const fn begin_extraction_pass(&mut self) {
        self.extraction_running = true;
    }

    /// Mark the running extraction pass finished even when setup failed.
    pub const fn finish_extraction_pass(&mut self) {
        self.extraction_running = false;
    }

    /// Whether any inbox capture failed extraction.
    #[must_use]
    pub const fn extraction_failed(&self) -> bool {
        self.extraction_failed
    }

    /// The URL field's text.
    #[must_use]
    pub fn url_input(&self) -> &str {
        &self.url_input
    }

    /// Whether the URL field has an editing session.
    #[must_use]
    pub const fn url_editing(&self) -> bool {
        self.url_editing
    }

    /// The most recent actionable error, if any.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The current non-error hint, such as a capture already in progress.
    #[must_use]
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Clear the error banner.
    pub fn clear_error(&mut self) {
        self.error = None;
    }

    /// Clear the hint banner.
    pub fn clear_notice(&mut self) {
        self.notice = None;
        self.confirmed_notice = None;
    }

    /// Show a confirmation that stays visible across the next navigation.
    ///
    /// Undo confirmations use this: the action may itself move the user to another
    /// screen, and the offer to undo has to follow them.
    pub fn set_sticky_notice(&mut self, text: &str) {
        self.notice = Some(text.to_owned());
        self.confirmed_notice = Some(text.to_owned());
        self.sticky_notice = Some(text.to_owned());
        self.transient_notice = Some(text.to_owned());
    }

    /// Replace the notice with a confirmation that clears on navigation and
    /// always expires, even when a lane name in it reads like a failure.
    pub fn set_transient_notice(&mut self, text: &str) {
        self.notice = Some(text.to_owned());
        self.transient_notice = Some(text.to_owned());
        self.confirmed_notice = None;
    }

    /// Like [`Self::set_transient_notice`], for a success such as an undo result.
    pub fn set_transient_confirmation(&mut self, text: &str) {
        self.set_transient_notice(text);
        self.confirmed_notice = Some(text.to_owned());
    }

    /// Whether the current notice confirms something that worked.
    ///
    /// Capture confirmations, undo offers and undo results are confirmations;
    /// every other notice is a warning and keeps the amber style.
    #[must_use]
    pub fn notice_is_confirmation(&self) -> bool {
        let Some(text) = self.notice.as_deref() else {
            return false;
        };
        // A capture whose extraction failed or is retrying is not plain success.
        let capture_ok = self.capture_confirmation().is_some()
            && text.split_once(" · ").is_none_or(|(_, extraction)| {
                !extraction.starts_with(EXTRACTION_FAILED) && extraction != EXTRACTION_RETRYING
            });
        capture_ok || text == "capturing…" || self.confirmed_notice.as_deref() == Some(text)
    }

    /// Apply a reverted action's snapshot only if its ticket is still current.
    pub fn apply_undo_commit(&mut self, ticket: ActionTicket, refresh: Refresh) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        self.ensure_selections();
        self.error = None;
        true
    }

    /// Whether an inbox row's extraction failed or is retrying, so it can be retried.
    #[must_use]
    pub fn inbox_row_needs_recovery(&self, id: ItemId) -> bool {
        self.inbox.iter().any(|item| item.id == id)
            && self.inbox_extraction(id).is_some_and(|view| {
                view.status == lestuds_core::ExtractionStatus::Failed
                    || (view.status == lestuds_core::ExtractionStatus::Pending && view.retrying)
            })
    }

    /// The validated URL for an inbox row's "Open link", or `None` (with a notice
    /// when the link is not `http` or `https`).
    pub fn inbox_link_target(&mut self, id: ItemId) -> Option<String> {
        let url = self.inbox.iter().find(|item| item.id == id)?.url.clone()?;
        self.open_link_target(&url)
    }

    /// Whether the current notice is a hint the screen's own timer may clear.
    ///
    /// Progress lines (`capturing…`) are replaced by their result, and anything that
    /// reports a failure stays until the user dismisses it.
    #[must_use]
    pub fn notice_is_transient(&self) -> bool {
        self.notice.as_deref().is_some_and(|text| {
            self.transient_notice.as_deref() == Some(text)
                || (!text.ends_with('…')
                    && !text.contains("failed")
                    && !text.contains(EXTRACTION_FAILED))
        })
    }

    /// Whether the current notice should outlive a change of screen.
    fn notice_survives_navigation(&self) -> bool {
        let Some(text) = self.notice.as_deref() else {
            return false;
        };
        self.capture_confirmation().is_some() || self.sticky_notice.as_deref() == Some(text)
    }

    /// Record an error for display.
    pub fn report_error(&mut self, error: &DesktopError) {
        self.error = Some(error.to_string());
    }

    /// Record a shell-level error, such as a failed external open.
    pub fn report_message_error(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
    }

    /// Record a background (non-extraction) failure without touching extraction state.
    ///
    /// A failed refresh or read must not clear a concurrently running extraction
    /// indicator; only the extraction ticket owner may do that.
    pub fn report_background_error(&mut self, error: &DesktopError) {
        self.report_error(error);
    }

    /// Report an action error only if its action ticket and filter are current.
    pub fn report_error_generation(&mut self, ticket: ActionTicket, error: &DesktopError) -> bool {
        if !self.action_is_current(ticket) {
            return false;
        }
        self.report_error(error);
        true
    }

    /// The newest background-refresh generation.
    #[must_use]
    pub const fn refresh_generation(&self) -> u64 {
        self.refresh_generation
    }

    /// Begin a background refresh and return its generation.
    ///
    /// Only the newest background refresh may replace the displayed snapshot.
    /// Actions deliberately do not use this counter, so an event-driven refresh
    /// cannot invalidate an action that started before it.
    pub const fn begin_refresh(&mut self) -> u64 {
        self.refresh_generation = self.refresh_generation.wrapping_add(1);
        self.refresh_generation
    }

    /// Apply a background refresh only if no newer refresh has started.
    pub fn apply_refresh_generation(&mut self, generation: u64, refresh: Refresh) -> bool {
        if generation != self.refresh_generation {
            return false;
        }
        self.apply_refresh(refresh);
        true
    }

    /// Start an action and return its ticket.
    ///
    /// A newer action retires every older one even when the filters did not
    /// change. Event-driven refreshes never invalidate an action.
    #[must_use]
    pub const fn begin_action(&mut self) -> ActionTicket {
        self.action_generation = self.action_generation.wrapping_add(1);
        ActionTicket {
            action: self.action_generation,
            filter: self.filter_generation,
        }
    }

    /// Drain forwarded change events and begin a refresh when one is due.
    pub fn consume_change_refresh(&mut self, inbox: &ChangeInbox) -> bool {
        if !inbox.take_pending() {
            return false;
        }
        self.begin_refresh();
        true
    }

    /// Whether `ticket` is the newest action under the current filters.
    const fn action_is_current(&self, ticket: ActionTicket) -> bool {
        ticket.action == self.action_generation && ticket.filter == self.filter_generation
    }

    /// Apply an action snapshot if its ticket and moment/filter are current.
    ///
    /// An accepted action always wins over background refreshes that started
    /// before it commits: raising `refresh_generation` makes their late snapshots
    /// stale. Refreshes that begin after the action commits are unaffected and
    /// read the post-action database, so they may apply normally.
    fn apply_action_refresh(&mut self, ticket: ActionTicket, refresh: Refresh) -> bool {
        if !self.action_is_current(ticket) {
            return false;
        }
        self.action_commit_generation = self.action_commit_generation.wrapping_add(1);
        self.refresh_generation = self.refresh_generation.wrapping_add(1);
        self.apply_refresh(refresh);
        true
    }

    /// Apply a lane or kind change's snapshot, then show its confirmation.
    ///
    /// Returns whether the snapshot was current.
    pub fn apply_retag_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        notice: Option<&str>,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        self.error = None;
        if let Some(text) = notice {
            self.set_transient_notice(text);
        }
        true
    }

    /// Show a lane or kind change's failure as a sentence.
    pub fn report_retag_error(&mut self, ticket: ActionTicket, error: &DesktopError) -> bool {
        if !self.action_is_current(ticket) {
            return false;
        }
        let text = match error {
            DesktopError::Store(StoreError::RefileNotAllowed(_)) => {
                Some("Only queued or reading items can change lane.")
            }
            DesktopError::Store(StoreError::InvalidSection) => Some("That lane no longer exists."),
            DesktopError::Store(StoreError::MediumNeedsUrl) => {
                Some("An item without a link cannot be an article, paper or video.")
            }
            DesktopError::Store(StoreError::NotFound) => Some("That item no longer exists."),
            _ => None,
        };
        if let Some(text) = text {
            self.set_transient_notice(text);
            self.error = None;
        } else {
            self.report_error(error);
        }
        true
    }

    /// Apply a lane edit's snapshot only if its ticket and filters are current.
    pub fn apply_lane_commit(&mut self, ticket: ActionTicket, refresh: Refresh) -> bool {
        self.apply_action_refresh(ticket, refresh)
    }

    /// Replace session state from a collected snapshot.
    pub fn apply_refresh(&mut self, refresh: Refresh) {
        self.bench = refresh.bench;
        self.inbox = refresh.inbox;
        self.library = refresh.library;
        self.sections = refresh.sections;
        self.inbox_extraction = refresh.inbox_extraction;
        self.lane_counts = refresh.lane_counts;
        self.review.queue = refresh.reviews;
        if self
            .library_lane
            .is_some_and(|lane| !refresh_has_lane(&self.sections, lane))
        {
            self.library_lane = None;
        }
        self.ensure_selections();
        self.prune_inbox_batch();
        self.clamp_lane_picker();
        self.sync_focus_committed();
        self.ensure_review_filter();
        self.ensure_review_selections();
        self.clear_stale_delete_confirmation();
        self.update_extraction_flags();
    }

    /// Reload bench, inbox and sections through the session's own service.
    ///
    /// # Errors
    ///
    /// Returns an error if a snapshot cannot be read.
    pub fn refresh(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let generation = self.begin_refresh();
        match Self::collect(&self.service, &self.moment, now) {
            Ok(refresh) => {
                self.apply_refresh_generation(generation, refresh);
                Ok(())
            }
            Err(error) => {
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Reserve an item for one write action, rejecting an in-flight repeat.
    ///
    /// The native shell calls this before spawning open/complete/snooze/triage,
    /// and the synchronous action methods use it too, so a fast double key is a
    /// no-op rather than a second state transition.
    pub fn begin_item_action(&mut self, id: ItemId) -> bool {
        self.in_flight_items.insert(id)
    }

    /// Release an item after its write action finishes.
    pub fn finish_item_action(&mut self, id: ItemId) {
        self.in_flight_items.remove(&id);
    }

    /// Whether an item write action is currently in flight.
    #[must_use]
    pub fn item_action_in_flight(&self, id: ItemId) -> bool {
        self.in_flight_items.contains(&id)
    }

    /// Capture a URL into the inbox and refresh the session.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::capture`] or a refresh error.
    pub fn capture(
        &mut self,
        url: &str,
        now: OffsetDateTime,
    ) -> Result<InsertOutcome, DesktopError> {
        let ticket = self.begin_action();
        let result = background::capture(&self.service, url, Medium::Article, &self.moment, now);
        match result {
            Ok((outcome, refresh)) => {
                self.apply_capture_commit(ticket, outcome, refresh);
                Ok(outcome)
            }
            Err(error) => {
                self.fail_capture(ticket, &error);
                Err(error)
            }
        }
    }

    /// Commit a search result brought back to the inbox and show it there.
    pub fn apply_bring_back_commit(
        &mut self,
        ticket: ActionTicket,
        id: ItemId,
        refresh: Refresh,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        self.dismiss_search();
        self.set_view(View::Inbox);
        if self.inbox.iter().any(|item| item.id == id) {
            self.inbox_selection = Some(id);
        }
        self.notice = Some(CAPTURE_BROUGHT_BACK.to_owned());
        self.error = None;
        true
    }

    /// Whether the selected search result is done or archived, and so has
    /// nothing left to complete. Leaves a palette notice when it is.
    pub fn search_selected_is_finished(&mut self) -> bool {
        let finished = self
            .search_selected_row()
            .is_some_and(|row| matches!(row.state, ItemState::Done | ItemState::Archived));
        if finished {
            self.palette.notice =
                Some("This item is already done. Press Enter to bring it back.".to_owned());
        }
        finished
    }

    /// Mark one capture attempt in flight, rejecting a duplicate submit.
    ///
    /// Only the current capture task blocks another submit. An item left pending
    /// extraction by an earlier capture does not block a new capture, so retries
    /// and later captures remain possible. A rejected submit leaves a visible
    /// "capture in progress" hint instead of failing silently.
    pub fn begin_capture(&mut self) -> bool {
        if self.capture_in_flight {
            self.notice = Some("capture in progress…".to_owned());
            return false;
        }
        self.capture_in_flight = true;
        self.notice = Some("capturing…".to_owned());
        self.error = None;
        true
    }

    /// Whether a capture submitted from the inline field is still in flight.
    #[must_use]
    pub const fn capture_in_flight(&self) -> bool {
        self.capture_in_flight
    }

    /// Apply a capture performed by a background task.
    pub fn apply_capture(&mut self, outcome: InsertOutcome, refresh: Refresh) {
        let generation = self.begin_action();
        self.apply_capture_commit(generation, outcome, refresh);
    }

    /// Apply a capture only if its ticket and moment/filter are still current.
    pub fn apply_capture_commit(
        &mut self,
        ticket: ActionTicket,
        outcome: InsertOutcome,
        refresh: Refresh,
    ) -> bool {
        self.apply_capture_commit_of(ticket, outcome, refresh, None)
    }

    /// [`Self::apply_capture_commit`] for an item whose id is known (the Add sheet),
    /// so "saved to Inbox" does not depend on a link.
    pub fn apply_capture_commit_of(
        &mut self,
        ticket: ActionTicket,
        outcome: InsertOutcome,
        refresh: Refresh,
        created: Option<ItemId>,
    ) -> bool {
        // Whether a duplicate was active before this refresh tells "already in
        // your Inbox" apart from "brought back" (the service revives done items).
        let was_active = match outcome {
            InsertOutcome::Duplicate(id) => {
                self.inbox.iter().any(|item| item.id == id) || self.bench.row(id).is_some()
            }
            InsertOutcome::Created => false,
        };
        let current = self.apply_action_refresh(ticket, refresh);
        self.capture_in_flight = false;
        if !current {
            return false;
        }
        self.notice = Some(self.capture_notice(outcome, was_active, created));
        self.url_input.clear();
        self.url_editing = false;
        self.error = None;
        true
    }

    /// Say where a capture landed, since a new item is usually in the Inbox, out
    /// of sight of the Bench, and a duplicate may be done, snoozed or filed away.
    fn capture_notice(
        &self,
        outcome: InsertOutcome,
        was_active: bool,
        created: Option<ItemId>,
    ) -> String {
        let in_inbox = |id: ItemId| self.inbox.iter().any(|item| item.id == id);
        let notice = match outcome {
            InsertOutcome::Created if created.is_some_and(in_inbox) => CAPTURE_SAVED_TO_INBOX,
            InsertOutcome::Created if created.is_some() => CAPTURE_SAVED,
            InsertOutcome::Created => {
                let key = lestuds_core::canonicalize(self.url_input.trim())
                    .ok()
                    .map(|url| url.key);
                let landed_in_inbox = key.is_some_and(|key| {
                    self.inbox.iter().any(|item| {
                        item.url
                            .as_deref()
                            .and_then(|url| lestuds_core::canonicalize(url).ok())
                            .is_some_and(|url| url.key == key)
                    })
                });
                if landed_in_inbox {
                    CAPTURE_SAVED_TO_INBOX
                } else {
                    CAPTURE_SAVED
                }
            }
            InsertOutcome::Duplicate(id) if in_inbox(id) && !was_active => CAPTURE_BROUGHT_BACK,
            InsertOutcome::Duplicate(id) if in_inbox(id) => CAPTURE_ALREADY_IN_INBOX,
            InsertOutcome::Duplicate(id) if self.bench.row(id).is_some() => {
                CAPTURE_ALREADY_ON_BENCH
            }
            InsertOutcome::Duplicate(_) => CAPTURE_ALREADY_ELSEWHERE,
        };
        notice.to_owned()
    }

    /// The capture confirmation the current notice starts with, if any.
    ///
    /// An extraction pass keeps it and only swaps its own ` · extraction …` suffix.
    fn capture_confirmation(&self) -> Option<&'static str> {
        let notice = self.notice.as_deref()?;
        let head = notice.split(" · ").next().unwrap_or(notice);
        CAPTURE_NOTICES
            .iter()
            .copied()
            .find(|capture| *capture == head)
    }

    /// Show an extraction outcome without hiding a capture confirmation.
    /// `Couldn't fetch “Title”` when exactly one captured page failed, else the plain words.
    fn extraction_failed_words(&self) -> String {
        let mut failed = self
            .inbox
            .iter()
            .filter(|item| item.extraction_status == lestuds_core::ExtractionStatus::Failed);
        match (failed.next(), failed.next()) {
            (Some(item), None) => {
                let title = item.title.trim();
                if title.chars().count() > FAILED_TITLE_CHARS {
                    format!(
                        "{EXTRACTION_FAILED} “{}…”",
                        crate::app::view::cut_at_grapheme(title, FAILED_TITLE_CHARS)
                    )
                } else {
                    format!("{EXTRACTION_FAILED} “{title}”")
                }
            }
            _ => format!("{EXTRACTION_FAILED} the page"),
        }
    }

    fn set_extraction_notice(&mut self, extraction: &str) {
        self.notice = Some(self.capture_confirmation().map_or_else(
            || extraction.to_owned(),
            |capture| format!("{capture} · {extraction}"),
        ));
    }

    /// Record a failed capture and recompute extraction flags.
    ///
    /// The in-flight guard is always released, but a retired capture failure
    /// leaves the newest action's error and notice untouched.
    pub fn fail_capture(&mut self, ticket: ActionTicket, error: &DesktopError) {
        self.capture_in_flight = false;
        self.update_extraction_flags();
        if self.action_is_current(ticket) {
            self.notice = None;
            self.report_error(error);
        } else if matches!(
            self.notice.as_deref(),
            Some("capturing…" | "capture in progress…")
        ) {
            // Clear this capture's own phase hints, but leave any newer banner.
            self.notice = None;
        }
    }

    /// Start an extraction pass and capture the state its snapshot must match.
    ///
    /// The monotonic pass generation means a newer pass retires an older one even
    /// when the older pass finishes later.
    pub const fn begin_extraction(&mut self) -> ExtractionTicket {
        self.extraction_generation = self.extraction_generation.wrapping_add(1);
        self.begin_extraction_pass();
        ExtractionTicket {
            pass: self.extraction_generation,
            filter: self.filter_generation,
            actions_committed: self.action_commit_generation,
        }
    }

    /// Apply an extraction result if its pass, filter and action generation match.
    ///
    /// The apply token is minted *after* the snapshot was collected, so a fresher
    /// extraction snapshot wins over an event refresh that began mid-pass. A
    /// filter change, a committed user action, or a newer extraction pass retires
    /// this result. The notice and running indicator are written only by the
    /// current pass, so a retired pass cannot overwrite a newer banner.
    pub fn apply_extraction_result(
        &mut self,
        ticket: ExtractionTicket,
        report: &Result<WorkerReport, DesktopError>,
        refresh: Result<Refresh, DesktopError>,
    ) -> bool {
        // The newest pass by number owns the running indicator even when a filter
        // change or a committed action retired its snapshot. An older pass must
        // leave a newer pass's indicator alone.
        if ticket.pass != self.extraction_generation {
            return false;
        }
        self.extraction_running = false;
        if !self.extraction_is_current(ticket) {
            return false;
        }

        let refresh_failed = match refresh {
            Ok(refresh) => {
                // Only a successful snapshot retires earlier event refreshes.
                self.begin_refresh();
                self.apply_refresh(refresh);
                false
            }
            Err(error) => {
                // A refresh failure is reported without bumping the generation:
                // a good event snapshot collected after it must still apply.
                self.report_error(&error);
                true
            }
        };

        match report {
            Ok(report) => {
                if report.dead > 0 {
                    let words = self.extraction_failed_words();
                    self.set_extraction_notice(&words);
                } else if report.retried > 0 {
                    self.set_extraction_notice(EXTRACTION_RETRYING);
                } else {
                    // A clean pass drops its own suffix but keeps a confirmation.
                    self.notice = self.capture_confirmation().map(str::to_owned);
                }
                if !refresh_failed {
                    self.error = None;
                }
            }
            Err(error) => {
                if !refresh_failed {
                    self.report_error(error);
                }
            }
        }
        true
    }

    /// Report an extraction setup failure if its pass is still valid.
    pub fn report_extraction_error(
        &mut self,
        ticket: ExtractionTicket,
        error: &DesktopError,
    ) -> bool {
        if ticket.pass != self.extraction_generation {
            return false;
        }
        self.extraction_running = false;
        if !self.extraction_is_current(ticket) {
            return false;
        }
        self.report_error(error);
        true
    }

    const fn extraction_is_current(&self, ticket: ExtractionTicket) -> bool {
        ticket.pass == self.extraction_generation
            && ticket.filter == self.filter_generation
            && ticket.actions_committed == self.action_commit_generation
    }

    /// Run one bounded extraction pass and refresh the session.
    ///
    /// # Errors
    ///
    /// Returns a worker, storage or refresh error.
    pub fn extract_pending(&mut self, now: OffsetDateTime) -> Result<WorkerReport, DesktopError> {
        let ticket = self.begin_extraction();
        let (report, refresh) = background::extract_and_refresh_gated(
            &self.service,
            &self.moment,
            now,
            MAX_EXTRACTION_JOBS,
            &self.extraction_gate,
        );
        self.apply_extraction_result(ticket, &report, refresh);
        report
    }

    /// Move an inbox item into a section lane and refresh.
    ///
    /// # Errors
    ///
    /// Returns a triage or refresh error.
    pub fn triage(
        &mut self,
        id: ItemId,
        section: &str,
        estimate: Option<u32>,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        if !self.begin_item_action(id) {
            return Ok(());
        }
        let result = background::triage(&self.service, id, section, estimate, &self.moment, now);
        self.finish_item_action(id);
        match result {
            Ok((section, refresh)) => {
                self.apply_triage(refresh, id);
                if let Some(settings) = &self.settings {
                    // Synchronous controller path only; the native shell uses the
                    // async helper on its background executor instead.
                    let _ = settings.remember_default_section_blocking(section.id);
                }
                Ok(())
            }
            Err(error) => {
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Apply a triage performed by a background task.
    pub fn apply_triage(&mut self, refresh: Refresh, removed: ItemId) {
        let generation = self.begin_action();
        self.apply_triage_commit(generation, refresh, removed);
    }

    /// Apply a triage only if its ticket and moment/filter are still current.
    pub fn apply_triage_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        removed: ItemId,
    ) -> bool {
        let old_index = self.inbox_index(removed);
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        self.select_inbox_successor(old_index);
        self.error = None;
        true
    }

    /// Change the available-minutes filter on the user's behalf.
    ///
    /// A manual choice wins for the rest of the session: the calendar will not
    /// prefill over it, and a prefill already in flight is dropped.
    pub fn set_minutes_manual(&mut self, minutes: Option<u32>) {
        self.calendar.note_manual_choice();
        self.apply_minutes(minutes);
    }

    fn apply_minutes(&mut self, minutes: Option<u32>) -> bool {
        if self.moment.minutes == minutes {
            return false;
        }
        self.moment.minutes = minutes;
        self.filter_generation = self.filter_generation.wrapping_add(1);
        true
    }

    /// Whether calendar awareness is on for this session.
    #[must_use]
    pub const fn calendar_enabled(&self) -> bool {
        self.calendar.enabled()
    }

    /// The last access state the calendar helper reported, if any.
    #[must_use]
    pub const fn calendar_access(&self) -> Option<CalendarAccess> {
        self.calendar.access()
    }

    /// Where the moment's minutes came from.
    #[must_use]
    pub const fn moment_source(&self) -> MomentSource {
        self.calendar.source()
    }

    /// Whether the user has set the moment by hand this session.
    #[must_use]
    pub const fn moment_overridden(&self) -> bool {
        self.calendar.overridden()
    }

    /// The Settings status line for the Calendar card.
    #[must_use]
    pub fn calendar_status(&self) -> String {
        self.calendar.status_line()
    }

    /// The moment's time label, with a suffix when the calendar chose it.
    #[must_use]
    pub fn moment_label(&self) -> String {
        crate::calendar::moment_label(self.moment.minutes, self.calendar.source())
    }

    /// Turn calendar awareness on or off for this session.
    ///
    /// Turning it on returns the ticket for the access request the shell must
    /// run off-thread; turning it off (or on again while on) returns `None`.
    /// Either direction clears the manual override and retires work in flight.
    pub const fn set_calendar_awareness(
        &mut self,
        enabled: bool,
        now: OffsetDateTime,
    ) -> Option<CalendarTicket> {
        self.calendar.set_enabled(enabled, now)
    }

    /// Start a toggle from Settings, keeping what a failed save must restore.
    pub const fn toggle_calendar(&mut self, enabled: bool, now: OffsetDateTime) -> CalendarToggle {
        let snapshot = self.calendar.snapshot();
        let ticket = self.calendar.set_enabled(enabled, now);
        CalendarToggle::new(ticket, snapshot)
    }

    /// Whether `ticket` still belongs to the current opt-in.
    #[must_use]
    pub const fn calendar_ticket_is_current(&self, ticket: CalendarTicket) -> bool {
        self.calendar.ticket_is_current(ticket)
    }

    /// Finish a toggle after its save, deciding what the shell runs next.
    pub const fn finish_calendar_save(
        &mut self,
        toggle: &CalendarToggle,
        saved: bool,
        _now: OffsetDateTime,
    ) -> CalendarSave {
        if saved {
            return match toggle.ticket() {
                Some(ticket) if self.calendar.ticket_is_current(ticket) => {
                    CalendarSave::Request(ticket)
                }
                _ => CalendarSave::Nothing,
            };
        }
        self.calendar.restore(toggle.snapshot());
        let recheck = self.calendar.enabled()
            && matches!(self.calendar.access(), None | Some(CalendarAccess::Granted));
        if recheck {
            CalendarSave::Recheck(self.calendar.recheck())
        } else {
            CalendarSave::Nothing
        }
    }

    /// Begin a calendar prefill, or `None` when it must not run.
    pub fn begin_calendar_prefill(
        &mut self,
        trigger: CalendarTrigger,
        now: OffsetDateTime,
    ) -> Option<CalendarTicket> {
        self.calendar.begin(trigger, now)
    }

    /// Apply a finished calendar check if it is still current.
    ///
    /// Only a prefill that survives the generation and override checks may move
    /// the moment; the bench refresh it needs is the caller's to schedule.
    pub fn apply_calendar_outcome(
        &mut self,
        ticket: CalendarTicket,
        outcome: &CalendarOutcome,
    ) -> CalendarApplied {
        match self.calendar.accept(ticket, outcome) {
            Verdict::Dropped => CalendarApplied::Dropped,
            Verdict::Recorded => CalendarApplied::Recorded,
            Verdict::Prefill(minutes) => {
                let changed = self.apply_minutes(minutes);
                if changed {
                    CalendarApplied::MomentChanged
                } else {
                    CalendarApplied::Recorded
                }
            }
        }
    }

    /// Change the place filter without touching the database.
    pub fn set_place(&mut self, place: Place) {
        if self.moment.place != place {
            self.moment.place = place;
            self.filter_generation = self.filter_generation.wrapping_add(1);
        }
    }

    /// Change the section filter without touching the database.
    pub fn set_section(&mut self, section: Option<SectionId>) {
        if self.moment.section != section {
            self.moment.section = section;
            self.filter_generation = self.filter_generation.wrapping_add(1);
        }
    }

    /// Cycle the section filter through `all` and each known section.
    pub fn cycle_section(&mut self) {
        let mut options: Vec<Option<SectionId>> = vec![None];
        options.extend(self.sections.iter().map(|section| Some(section.id)));
        let current = options
            .iter()
            .position(|option| *option == self.moment.section)
            .unwrap_or(0);
        let next_index = (current + 1) % options.len();
        let next = options.get(next_index).copied().flatten();
        self.set_section(next);
    }

    /// The section currently marked as the focus, if any.
    #[must_use]
    pub fn focus_section(&self) -> Option<&Section> {
        self.sections.iter().find(|section| section.is_focus)
    }

    /// The bench header label for the committed focus.
    #[must_use]
    pub fn focus_label(&self) -> String {
        self.focus_section().map_or_else(
            || "No focus".to_owned(),
            |section| format!("Focus: {}", section.name),
        )
    }

    /// The lane of the selected bench row, the target of the focus action.
    #[must_use]
    pub fn focus_target(&self) -> Option<SectionId> {
        self.bench_selection
            .and_then(|id| self.bench.row(id))
            .and_then(|row| row.section_id)
    }

    /// Require a selected lane item for focus, or record a hint.
    pub fn require_focus_target(&mut self) -> Option<SectionId> {
        let target = self.focus_target();
        if target.is_none() {
            self.notice = Some("Select a lane item to focus its lane.".to_owned());
        }
        target
    }

    /// Ask for a focus toggle on `target`.
    ///
    /// The decision uses the committed focus plus any request already in
    /// flight, so a fast double toggle computes `set` then `clear` instead of
    /// computing `set` twice from a stale snapshot. Returns the value to write
    /// now, or `None` when a request was queued behind the in-flight one.
    pub fn focus_toggle_request(&mut self, target: SectionId) -> Option<FocusChange> {
        let current = self
            .focus_queued
            .or(self.focus_pending)
            .map_or(self.focus_committed, FocusChange::value);
        let next = FocusChange::from_value(focus_toggle_target(current, target));
        if self.focus_pending.is_some() {
            self.focus_queued = Some(next);
            return None;
        }
        self.focus_queued = None;
        self.focus_pending = Some(next);
        Some(next)
    }

    /// The focus request waiting behind the in-flight one, for tests.
    #[must_use]
    pub const fn queued_focus(&self) -> Option<FocusChange> {
        self.focus_queued
    }

    /// The focus request currently being written, for tests.
    #[must_use]
    pub const fn pending_focus(&self) -> Option<FocusChange> {
        self.focus_pending
    }

    /// Set the focus to `section`, or clear it with `None`, then refresh.
    ///
    /// An explicit foreground write supersedes any queued toggle and clears it
    /// so a later commit cannot fire a contradicting write.
    ///
    /// # Errors
    ///
    /// Returns a focus or refresh error; an unknown or archived lane leaves the
    /// previous focus untouched because the store rolls the clear back.
    pub fn set_focus(
        &mut self,
        section: Option<SectionId>,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        self.focus_queued = None;
        self.focus_pending = Some(FocusChange::from_value(section));
        self.dispatch_focus(section, now).map(|_promoted| ())
    }

    /// Focus the selected bench row's lane, or clear the focus when it is set.
    ///
    /// # Errors
    ///
    /// Returns a focus or refresh error.
    pub fn toggle_focus(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let Some(target) = self.require_focus_target() else {
            return Ok(());
        };
        self.toggle_section_focus(target, now)
    }

    /// Toggle focus for one explicit lane, used by the Settings star.
    ///
    /// This shares the same committed/pending/queued request path as the bench
    /// key, so a star click and an `f` press can never write two different focus
    /// values from stale snapshots.
    ///
    /// # Errors
    ///
    /// Returns a focus or refresh error.
    pub fn toggle_section_focus(
        &mut self,
        section: SectionId,
        now: OffsetDateTime,
    ) -> Result<(), DesktopError> {
        let Some(mut next) = self.focus_toggle_request(section) else {
            return Ok(());
        };
        loop {
            let Some(promoted) = self.dispatch_focus(next.value(), now)? else {
                break;
            };
            next = promoted;
        }
        Ok(())
    }

    fn dispatch_focus(
        &mut self,
        next: Option<SectionId>,
        now: OffsetDateTime,
    ) -> Result<Option<FocusChange>, DesktopError> {
        let ticket = self.begin_action();
        match background::set_focus(&self.service, next, &self.moment, now) {
            Ok(refresh) => Ok(self.apply_focus_commit(ticket, refresh, next)),
            Err(error) => {
                if self.focus_pending == Some(FocusChange::from_value(next)) {
                    self.focus_pending = None;
                    self.focus_queued = None;
                }
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Apply a focus change performed by a background task.
    ///
    /// Returns the queued follow-up request that was promoted, if any.
    pub fn apply_focus(
        &mut self,
        requested: Option<SectionId>,
        refresh: Refresh,
    ) -> Option<FocusChange> {
        let ticket = self.begin_action();
        self.apply_focus_commit(ticket, refresh, requested)
    }

    /// Apply a focus change only if its ticket and moment/filter are current.
    ///
    /// Every terminal commit releases the in-flight slot. A stale snapshot still
    /// clears its own pending request and promotes a queued press, so the next
    /// `f` always writes instead of leaking the slot. The promoted request is
    /// returned for the caller to execute.
    pub fn apply_focus_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        requested: Option<SectionId>,
    ) -> Option<FocusChange> {
        let applied = self.action_is_current(ticket) && self.apply_action_refresh(ticket, refresh);
        let own = FocusChange::from_value(requested);
        if self.focus_pending == Some(own) {
            self.focus_pending = None;
            if let Some(next) = self.focus_queued.take() {
                self.focus_pending = Some(next);
            }
            if applied {
                self.error = None;
            }
            return self.focus_pending;
        }
        if applied {
            self.error = None;
        }
        None
    }

    /// Report a failed focus write, clearing its pending and queued requests.
    ///
    /// The slot is released even when another action retired the ticket, as long
    /// as the pending request is still this write's; otherwise a failed task
    /// could leak the slot forever and stop `f`.
    pub fn report_focus_error(
        &mut self,
        ticket: ActionTicket,
        error: &DesktopError,
        requested: Option<SectionId>,
    ) -> bool {
        if self.focus_pending == Some(FocusChange::from_value(requested)) {
            self.focus_pending = None;
            self.focus_queued = None;
        }
        if !self.action_is_current(ticket) {
            return false;
        }
        self.report_error(error);
        true
    }

    /// Whether a bench row can be reordered: it is queued, ranked, and has another
    /// queued ranked row in the same lane to swap with (moves stay within a lane).
    #[must_use]
    pub fn can_reorder(&self, id: ItemId) -> bool {
        let queued_lane = |entry_id: ItemId| {
            self.bench
                .row(entry_id)
                .filter(|row| row.state == ItemState::Queued)
                .map(|row| row.section_id)
        };
        let entries = &self.bench.bench.entries;
        // A later item is not in the ranked run, so it has nowhere to move within.
        entries.iter().any(|entry| entry.item_id == id)
            && queued_lane(id).is_some_and(|lane| {
                entries
                    .iter()
                    .any(|entry| entry.item_id != id && queued_lane(entry.item_id) == Some(lane))
            })
    }

    /// Whether `id` is on the bench only as a "later" item: over-long for the moment.
    #[must_use]
    pub fn is_later(&self, id: ItemId) -> bool {
        self.bench
            .bench
            .later
            .iter()
            .any(|entry| entry.item_id == id)
    }

    /// The notice for a reorder refused on a later row.
    pub const LATER_MOVE_NOTICE: &'static str =
        "Items that don't fit this moment can't be reordered.";

    /// Whether the selected bench row can be reordered.
    #[must_use]
    pub fn can_reorder_selected(&self) -> bool {
        self.bench_selection.is_some_and(|id| self.can_reorder(id))
    }

    /// Move the selected queued item one row within its estimate group.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::NoSelection`] without a bench row, or a reorder
    /// or refresh error. A reading row is gated before the write; a store
    /// rejection is a notice, not an error banner.
    pub fn move_selected(
        &mut self,
        direction: MoveDirection,
        now: OffsetDateTime,
    ) -> Result<MoveOutcome, DesktopError> {
        let Some(id) = self.bench_selection else {
            return Err(DesktopError::NoSelection);
        };
        if self.is_later(id) {
            self.set_transient_notice(Self::LATER_MOVE_NOTICE);
            return Err(DesktopError::Store(StoreError::ReorderNotAllowed(
                ItemState::Queued,
            )));
        }
        let ticket = self.begin_action();
        match background::move_item(&self.service, id, direction, &self.moment, now) {
            Ok((outcome, refresh)) => {
                self.apply_move_commit(ticket, refresh, id, outcome, Some(id));
                Ok(outcome)
            }
            Err(error) => {
                self.report_move_error(ticket, &error);
                Err(error)
            }
        }
    }

    /// Record a reorder failure, turning a pinned reading row into a notice.
    pub fn report_move_error(&mut self, ticket: ActionTicket, error: &DesktopError) -> bool {
        if !self.action_is_current(ticket) {
            return false;
        }
        if let DesktopError::Store(StoreError::ReorderNotAllowed(state)) = error {
            let text = if *state == ItemState::Reading {
                "Reading items are pinned."
            } else {
                "Only queued items can be reordered."
            };
            self.notice = Some(text.to_owned());
            self.error = None;
        } else {
            self.report_error(error);
        }
        true
    }

    /// Apply a reorder performed by a background task.
    pub fn apply_move(
        &mut self,
        id: ItemId,
        outcome: MoveOutcome,
        requested: Option<ItemId>,
        refresh: Refresh,
    ) -> bool {
        let ticket = self.begin_action();
        self.apply_move_commit(ticket, refresh, id, outcome, requested)
    }

    /// Apply a reorder only if its ticket and moment/filter are current.
    ///
    /// The selection captured at request time is restored only if it is still
    /// the current selection, so a newer user choice always wins. A lane edge
    /// or estimate-group boundary is a notice, never an error banner.
    pub fn apply_move_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        id: ItemId,
        outcome: MoveOutcome,
        requested: Option<ItemId>,
    ) -> bool {
        let selection_at_commit = self.bench_selection;
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        if selection_at_commit == requested && self.bench_index(id).is_some() {
            self.bench_selection = Some(id);
        }
        self.notice = match outcome {
            MoveOutcome::Moved => None,
            MoveOutcome::AtLaneEdge => Some("Already at the lane edge.".to_owned()),
            MoveOutcome::EstimateGroupBoundary => Some(
                "Cannot reorder across the estimate-group boundary; move within this group."
                    .to_owned(),
            ),
        };
        self.error = None;
        true
    }

    /// Whether an inbox row is in the current batch selection.
    #[must_use]
    pub fn inbox_batch_contains(&self, id: ItemId) -> bool {
        self.inbox_batch.contains(&id)
    }

    /// The number of inbox rows selected for batch triage.
    #[must_use]
    pub fn inbox_batch_count(&self) -> usize {
        self.inbox_batch.len()
    }

    /// The batch ids in inbox display order, which is the store's input order.
    #[must_use]
    pub fn inbox_batch_ids(&self) -> Vec<ItemId> {
        self.inbox
            .iter()
            .filter(|item| self.inbox_batch.contains(&item.id))
            .map(|item| item.id)
            .collect()
    }

    /// Require at least one batch row, or record the shared hint.
    pub fn require_inbox_batch(&mut self) -> bool {
        if self.inbox_batch_count() > 0 {
            return true;
        }
        self.notice = Some("Select inbox items with Space first.".to_owned());
        false
    }

    /// Toggle one inbox row's batch membership.
    pub fn toggle_batch(&mut self, id: ItemId) {
        if !self.inbox.iter().any(|item| item.id == id) {
            return;
        }
        if !self.inbox_batch.remove(&id) {
            self.inbox_batch.insert(id);
        }
        // A checkbox click while the one-row picker is open turns it into an ordinary
        // batch picker; the row it was filing is then a plain member, so closing the
        // picker no longer drops it. An emptied batch has nothing left to file.
        if self.lane_picker_open()
            && self.lane_picker_single.take().is_some()
            && self.inbox_batch.is_empty()
        {
            self.close_lane_picker();
        }
    }

    /// Empty the triage batch, closing any open picker that was filing it.
    pub fn clear_inbox_batch(&mut self) {
        // Close first: closing restores a palette-triage batch, which must not
        // outlive an explicit clear.
        if self.lane_picker_open() {
            self.close_lane_picker();
        }
        self.inbox_batch.clear();
        self.lane_picker_single = None;
    }

    /// Test hook: add a batch member without the picker bookkeeping.
    #[cfg(test)]
    pub(crate) fn force_batch_member_for_test(&mut self, id: ItemId) {
        self.inbox_batch.insert(id);
    }

    /// Toggle the selected inbox row's batch membership.
    pub fn toggle_inbox_batch(&mut self) {
        if let Some(id) = self.inbox_selection {
            self.toggle_batch(id);
        }
    }

    /// Whether the lane picker is open over the inbox.
    #[must_use]
    pub const fn lane_picker_open(&self) -> bool {
        self.lane_picker.is_some() || self.lane_picker_empty
    }

    /// The name typed into the picker's new-lane field.
    #[must_use]
    pub fn new_lane_input(&self) -> &str {
        &self.new_lane_input
    }

    /// Whether the picker's new-lane field has focus.
    #[must_use]
    pub const fn new_lane_editing(&self) -> bool {
        self.new_lane_editing && self.lane_picker_open()
    }

    /// Focus the picker's new-lane field (the `n` key, or a click in it).
    pub const fn begin_new_lane_edit(&mut self) {
        if self.lane_picker_open() {
            self.new_lane_editing = true;
        }
    }

    /// Record the new-lane field's text.
    pub fn set_new_lane_input(&mut self, text: &str) {
        text.clone_into(&mut self.new_lane_input);
    }

    /// Close the picker to file its batch into the typed lane, returning the trimmed
    /// name; `None` (picker left open) when the name is blank, the batch is empty, or
    /// a palette triage owns the picker.
    pub fn commit_new_lane(&mut self) -> Option<String> {
        let name = self.new_lane_input.trim().to_owned();
        if name.is_empty() || self.palette_triage.is_some() || !self.lane_picker_open() {
            return None;
        }
        if !self.require_inbox_batch() {
            self.close_lane_picker();
            return None;
        }
        // Committing: the single row must stay in the batch for the write.
        self.lane_picker_single = None;
        self.close_lane_picker();
        Some(name)
    }

    /// Every existing lane offered by the picker.
    #[must_use]
    pub fn lane_picker_sections(&self) -> &[Section] {
        &self.sections
    }

    /// The highlighted picker lane, if the picker is open.
    #[must_use]
    pub fn lane_picker_section(&self) -> Option<&Section> {
        let id = self.lane_picker?;
        self.sections.iter().find(|section| section.id == id)
    }

    /// The highlighted picker index, for view highlighting.
    #[must_use]
    pub fn lane_picker_index(&self) -> Option<usize> {
        let id = self.lane_picker?;
        self.sections.iter().position(|section| section.id == id)
    }

    /// Monotonic picker generation, used to ignore older batch commits.
    #[must_use]
    pub const fn lane_picker_generation(&self) -> u64 {
        self.lane_picker_generation
    }

    /// Open the lane picker on the first existing lane, or empty when there is none so
    /// its new-lane field can make the first.
    ///
    /// Returns `false` without opening when the batch is empty, or when filing from
    /// search finds no lane.
    pub fn open_lane_picker(&mut self) -> bool {
        if !self.require_inbox_batch() {
            self.lane_picker = None;
            return false;
        }
        // Filing from search cannot name a lane, so it still needs one to exist.
        if self.sections.is_empty() && self.palette_triage.is_some() {
            self.notice = Some("Create a lane before filing.".to_owned());
            self.lane_picker = None;
            return false;
        }
        self.lane_picker = self.sections.first().map(|section| section.id);
        // With no lanes yet the picker still opens: its new-lane field makes the first.
        self.lane_picker_empty = self.lane_picker.is_none();
        self.new_lane_input.clear();
        self.new_lane_editing = self.lane_picker_empty;
        self.lane_picker_generation = self.lane_picker_generation.wrapping_add(1);
        self.error = None;
        true
    }

    /// Open the lane picker from `t`: for the batch, or for the highlighted row
    /// when nothing is selected.
    ///
    /// The row joins the batch only while the picker is open, so closing the picker
    /// leaves no selection behind.
    pub fn open_lane_picker_for_key(&mut self) -> bool {
        let single = if self.inbox_batch.is_empty() {
            self.inbox_selection
                .filter(|id| self.inbox.iter().any(|item| item.id == *id))
        } else {
            None
        };
        if let Some(id) = single {
            self.inbox_batch.insert(id);
        }
        if self.open_lane_picker() {
            self.lane_picker_single = single;
            true
        } else {
            if let Some(id) = single {
                self.inbox_batch.remove(&id);
            }
            false
        }
    }

    /// Whether the Bench explainer shows: the first time there is anything on the
    /// Bench, or whenever the Help menu asked for it.
    #[must_use]
    pub const fn bench_guide_visible(&self, bench_has_items: bool) -> bool {
        self.bench_guide_pinned || (!self.bench_guide_seen && bench_has_items)
    }

    /// Hide the explainer for good.
    pub const fn dismiss_bench_guide(&mut self) {
        self.bench_guide_seen = true;
        self.bench_guide_pinned = false;
    }

    /// Show the explainer again until it is dismissed.
    pub const fn pin_bench_guide(&mut self) {
        self.bench_guide_pinned = true;
    }

    /// The single Inbox row the open picker is filing, when it was opened with no batch.
    #[must_use]
    pub const fn lane_picker_single(&self) -> Option<ItemId> {
        self.lane_picker_single
    }

    /// Close the picker, restoring any one-off palette batch that displaced it.
    pub fn close_lane_picker(&mut self) {
        self.lane_picker = None;
        self.lane_picker_empty = false;
        self.new_lane_input.clear();
        self.new_lane_editing = false;
        self.lane_picker_generation = self.lane_picker_generation.wrapping_add(1);
        if let Some(id) = self.lane_picker_single.take() {
            self.inbox_batch.remove(&id);
        }
        let Some(pending) = self.palette_triage.take() else {
            return;
        };
        self.restore_palette_batch(&pending);
        if !pending.submitting {
            self.release_palette_triage_guard_for(pending.id);
        }
    }

    /// Highlight the next lane in the picker.
    pub fn lane_picker_next(&mut self) {
        let Some(id) = self.lane_picker else {
            return;
        };
        let Some(index) = self.sections.iter().position(|section| section.id == id) else {
            self.lane_picker = self.sections.first().map(|section| section.id);
            return;
        };
        let Some(next) = self.sections.get((index + 1) % self.sections.len()) else {
            return;
        };
        self.lane_picker = Some(next.id);
    }

    /// Highlight the previous lane in the picker.
    pub fn lane_picker_prev(&mut self) {
        let Some(id) = self.lane_picker else {
            return;
        };
        let Some(index) = self.sections.iter().position(|section| section.id == id) else {
            self.lane_picker = self.sections.first().map(|section| section.id);
            return;
        };
        let previous = index
            .checked_sub(1)
            .unwrap_or_else(|| self.sections.len().saturating_sub(1));
        if let Some(section) = self.sections.get(previous) {
            self.lane_picker = Some(section.id);
        }
    }

    /// Triage the selected inbox batch into `section`.
    ///
    /// The synchronous test path awaits nothing: it records the returned lane
    /// with the blocking helper. The native shell uses the async
    /// [`crate::background::triage_many`] instead.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::NoSection`] for an unknown lane, a triage error
    /// when any item is no longer in the inbox, or a refresh error.
    pub fn triage_batch(
        &mut self,
        section: SectionId,
        now: OffsetDateTime,
    ) -> Result<usize, DesktopError> {
        if !self.require_inbox_batch() {
            self.fail_palette_triage(None, &[]);
            return Ok(0);
        }
        let ids = self.inbox_batch_ids();
        let Some(name) = self
            .sections
            .iter()
            .find(|candidate| candidate.id == section)
            .map(|candidate| candidate.name.clone())
        else {
            self.fail_palette_triage(None, &ids);
            let error = DesktopError::NoSection;
            self.report_error(&error);
            return Err(error);
        };
        let ticket = self.begin_action();
        self.note_palette_triage_ticket(ticket);
        let requested_selection = self.inbox_selection;
        let request_picker_generation = self.lane_picker_generation;
        let old_index = requested_selection.and_then(|id| self.inbox_index(id));
        match background::triage_many_blocking(
            &self.service,
            &ids,
            &name,
            None,
            self.settings.as_ref(),
            &self.moment,
            now,
        ) {
            Ok((count, _, refresh)) => {
                self.apply_triage_many_commit(
                    ticket,
                    refresh,
                    &ids,
                    requested_selection,
                    old_index,
                    request_picker_generation,
                );
                Ok(count)
            }
            Err(error) => {
                self.fail_palette_triage(Some(ticket), &ids);
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Apply a batch triage only if its ticket and moment/filter are current.
    ///
    /// Only the committed ids leave the batch, so rows selected after the
    /// request survive. The row selection is restored as a successor only when
    /// it is still the selection captured at request time. The picker is closed
    /// only when its generation still matches the request, so a picker reopened
    /// while the write was in flight survives.
    pub fn apply_triage_many_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        committed: &[ItemId],
        requested_selection: Option<ItemId>,
        old_index: Option<usize>,
        request_picker_generation: u64,
    ) -> bool {
        let selection_at_commit = self.inbox_selection;
        if !self.apply_action_refresh(ticket, refresh) {
            if let Some(id) = self.owns_palette_triage(Some(ticket), committed) {
                // The store write succeeded; only the snapshot is stale. Drop
                // the filed rows from everything the restore would bring back
                // and let the shell request a normal refresh.
                self.prune_committed_from_palette_triage(committed);
                self.abort_palette_triage(Some(FILED_REFRESHING.to_owned()));
                self.release_palette_triage_guard_for(id);
            }
            return false;
        }
        let owned = self.owns_palette_triage(Some(ticket), committed);
        self.inbox_batch.retain(|id| !committed.contains(id));
        if let Some(id) = owned {
            if self.lane_picker_generation == request_picker_generation {
                self.close_lane_picker();
            } else {
                self.abort_palette_triage(None);
            }
            self.release_palette_triage_guard_for(id);
        } else if self.palette_triage.is_none()
            && self.lane_picker_generation == request_picker_generation
        {
            self.close_lane_picker();
        }
        if owned.is_none()
            && selection_at_commit == requested_selection
            && requested_selection.is_some_and(|id| self.inbox_index(id).is_none())
        {
            self.select_inbox_successor(old_index);
        }
        if owned.is_some() && self.inbox_selection.is_none() && !self.inbox.is_empty() {
            self.select_inbox_successor(old_index);
        }
        self.error = None;
        true
    }

    /// Move the selection to the next row on the active screen.
    pub fn select_next(&mut self) {
        let ids = self.active_ids();
        if ids.is_empty() {
            return;
        }
        let current = self
            .selected_id()
            .and_then(|id| ids.iter().position(|c| *c == id));
        let next_index = current.map_or(0, |index| (index + 1) % ids.len());
        self.assign_selection(ids.get(next_index).copied());
    }

    /// Move the selection to the previous row on the active screen.
    pub fn select_prev(&mut self) {
        let ids = self.active_ids();
        if ids.is_empty() {
            return;
        }
        let last = ids.len().saturating_sub(1);
        let current = self
            .selected_id()
            .and_then(|id| ids.iter().position(|c| *c == id));
        let previous = current.map_or(0, |index| index.checked_sub(1).unwrap_or(last));
        self.assign_selection(ids.get(previous).copied());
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
    pub fn open_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let Some(id) = self.bench_selection else {
            return Err(DesktopError::NoSelection);
        };
        let Some(medium) = self.bench.row(id).map(|row| row.medium) else {
            return Err(DesktopError::NoSelection);
        };
        if medium != Medium::Article {
            return self.open_detail(id, now);
        }
        if !self.begin_item_action(id) {
            return Ok(());
        }
        let result = background::open(&self.service, id, &self.moment, now);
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

    /// Load a non-article item's detail screen by id.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::detail`] or a refresh error.
    pub fn open_detail(&mut self, id: ItemId, now: OffsetDateTime) -> Result<(), DesktopError> {
        if !self.begin_item_action(id) {
            return Ok(());
        }
        let ticket = self.begin_action();
        let result = background::detail(&self.service, id, &self.moment, now);
        self.finish_item_action(id);
        match result {
            Ok((snapshot, refresh)) => {
                self.apply_detail_commit(ticket, snapshot, refresh);
                Ok(())
            }
            Err(error) => {
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Apply a detail-load snapshot only if its ticket is still current.
    ///
    /// The store refresh always lands for a current ticket, but the detail
    /// route is applied only when nothing has left Detail since the load began;
    /// a commit never changes the view on its own authority.
    pub fn apply_detail_commit(
        &mut self,
        ticket: ActionTicket,
        snapshot: DetailSnapshot,
        refresh: Refresh,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        if ticket.action <= self.detail_floor {
            return false;
        }
        self.detail = Some(DetailState::from_snapshot(snapshot));
        self.note_back_list();
        self.view = View::Detail;
        self.dismiss_search();
        self.error = None;
        true
    }

    /// Drop the detail route and invalidate every detail result in flight.
    fn drop_detail(&mut self) {
        self.detail = None;
        self.detail_floor = self.action_generation;
    }

    /// Whether the open detail item accepts mark watched/read.
    #[must_use]
    pub fn can_mark_consumed(&self) -> bool {
        self.detail.as_ref().is_some_and(|detail| {
            matches!(
                detail.item.medium,
                Medium::Video | Medium::Paper | Medium::Podcast
            )
        })
    }

    /// Append pasted text to the active detail field.
    ///
    /// Detail fields are single-line, so every control character (newlines
    /// included) is dropped. Returns `false` when no field owns the keyboard,
    /// leaving the caller free to route the paste elsewhere.
    pub fn append_detail_text(&mut self, text: &str) -> bool {
        let Some(detail) = self.detail.as_mut() else {
            return false;
        };
        let Some(field) = detail.active else {
            return false;
        };
        detail
            .input_mut(field)
            .extend(text.chars().filter(|character| !character.is_control()));
        detail.error = None;
        true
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

    /// Leave the detail screen without a store write.
    pub fn close_detail(&mut self) {
        self.drop_detail();
        if self.view == View::Detail {
            self.view = self.back_list;
        }
    }

    /// The list (Bench or Inbox) the reader or item screen goes back to.
    #[must_use]
    pub const fn back_list(&self) -> View {
        self.back_list
    }

    /// Focus one editable detail field, if the medium has it.
    ///
    /// The input is restored from the committed item, so a cancelled or
    /// rejected edit starts again from the stored value.
    pub fn detail_begin_edit(&mut self, field: DetailField) -> bool {
        let Some(detail) = self.detail.as_mut() else {
            return false;
        };
        if !detail.supports(field) {
            return false;
        }
        let switching_pages = matches!(
            detail.active,
            Some(DetailField::Page | DetailField::TotalPages)
        ) && matches!(field, DetailField::Page | DetailField::TotalPages);
        detail.active = Some(field);
        detail.error = None;
        match field {
            DetailField::PositionHint => {
                detail.position_input = detail.item.position_hint.clone().unwrap_or_default();
            }
            DetailField::Notes => {
                detail.notes_input = detail.item.notes.clone().unwrap_or_default();
            }
            DetailField::Estimate => {
                detail.estimate_input = detail
                    .item
                    .est_minutes
                    .map_or_else(String::new, estimate_input_text);
            }
            DetailField::Progress => detail.progress_input = detail.committed_progress(),
            DetailField::Page | DetailField::TotalPages => {
                // Page and total are one write: a fresh edit restarts both from
                // the committed item, but moving between them keeps what was typed.
                if !switching_pages {
                    detail.page_input = detail.committed_page();
                    detail.total_input = detail.committed_total();
                }
            }
        }
        true
    }

    /// Replace one detail field's input with `text`, dropping control characters.
    ///
    /// The native text field owns the string while it is focused; this adopts
    /// whatever it last sent and clears the field error. Returns `false` when
    /// `field` is not the active field, leaving the input untouched.
    pub fn set_detail_input(&mut self, field: DetailField, text: &str) -> bool {
        let Some(detail) = self.detail.as_mut() else {
            return false;
        };
        if detail.active != Some(field) {
            return false;
        }
        *detail.input_mut(field) = text
            .chars()
            .filter(|character| !character.is_control())
            .collect();
        detail.error = None;
        true
    }

    /// Stop editing the active detail field without discarding the item.
    pub fn detail_cancel_edit(&mut self) {
        if let Some(detail) = self.detail.as_mut() {
            detail.active = None;
            detail.error = None;
        }
    }

    /// Handle one key while a detail field owns the keyboard.
    pub fn detail_input_key(&mut self, key: &str) -> KeyAction {
        let Some(detail) = self.detail.as_mut() else {
            return KeyAction::None;
        };
        let Some(field) = detail.active else {
            return KeyAction::None;
        };
        match normalized_key(key) {
            "enter" | "Enter" => KeyAction::SaveDetailField,
            "escape" | "Escape" => {
                detail.active = None;
                detail.error = None;
                KeyAction::None
            }
            "tab" | "Tab" | "\t" => {
                // Page and total are one write, so Tab walks between them
                // keeping what was typed; other fields have nothing to tab to.
                let other = match field {
                    DetailField::Page => Some(DetailField::TotalPages),
                    DetailField::TotalPages => Some(DetailField::Page),
                    DetailField::PositionHint
                    | DetailField::Notes
                    | DetailField::Estimate
                    | DetailField::Progress => None,
                };
                if let Some(other) = other {
                    self.detail_begin_edit(other);
                }
                KeyAction::None
            }
            "backspace" | "Backspace" => {
                detail.input_mut(field).pop();
                KeyAction::None
            }
            _ => {
                let mut chars = key.chars();
                if let (Some(character), None) = (chars.next(), chars.next()) {
                    if !character.is_control() {
                        detail.input_mut(field).push(character);
                        detail.error = None;
                    }
                }
                KeyAction::None
            }
        }
    }

    /// Persist the active detail field through the narrow store method.
    ///
    /// Page fields are validated before any write: both values must parse,
    /// the total must be positive, and the page may not exceed it. A rejected
    /// value records an inline error and leaves the editor open with its text.
    ///
    /// # Errors
    ///
    /// Returns the same errors as the store write or the refresh read.
    pub fn detail_save_active(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let Some(write) = self.prepare_detail_write() else {
            return Ok(());
        };
        let id = write.id();
        if !self.begin_item_action(id) {
            return Ok(());
        }
        let ticket = self.begin_action();
        let result = match write {
            DetailWrite::PositionHint { id, hint } => background::detail_set_position_hint(
                &self.service,
                id,
                Some(hint.as_str()),
                &self.moment,
                now,
            ),
            DetailWrite::Pages { id, page, total } => {
                background::detail_set_pages(&self.service, id, page, total, &self.moment, now)
            }
            DetailWrite::Progress { id, percent } => {
                background::detail_set_progress(&self.service, id, percent, &self.moment, now)
            }
            DetailWrite::Notes { id, notes } => background::detail_set_notes(
                &self.service,
                id,
                Some(notes.as_str()),
                &self.moment,
                now,
            ),
            DetailWrite::Estimate { id, minutes } => {
                background::detail_set_estimate(&self.service, id, minutes, &self.moment, now)
            }
        };
        self.finish_item_action(id);
        match result {
            Ok((snapshot, refresh)) => {
                self.apply_detail_write_commit(ticket, snapshot, refresh);
                Ok(())
            }
            Err(error) => {
                self.report_detail_error(&error);
                Err(error)
            }
        }
    }

    /// Validate and prepare the active detail field for a background write.
    ///
    /// Returns `None` when no field is active or the page fields do not parse;
    /// a page validation failure is recorded inline and writes nothing. The
    /// native shell calls this on the render thread, then runs the returned
    /// write on its executor.
    #[must_use]
    pub fn prepare_detail_write(&mut self) -> Option<DetailWrite> {
        let progress_text = self.detail.as_ref().map_or_default(|detail| {
            detail
                .progress_input
                .trim()
                .trim_end_matches('%')
                .trim()
                .to_owned()
        });
        let (field, id, hint, notes, page_text, total_text, estimate_text) = {
            let detail = self.detail.as_ref()?;
            (
                detail.active?,
                detail.item.id,
                detail.position_input.trim().to_owned(),
                detail.notes_input.clone(),
                detail.page_input.trim().to_owned(),
                detail.total_input.trim().to_owned(),
                detail.estimate_input.trim().to_owned(),
            )
        };
        match field {
            DetailField::PositionHint => Some(DetailWrite::PositionHint { id, hint }),
            DetailField::Notes => Some(DetailWrite::Notes { id, notes }),
            DetailField::Progress => match progress_text.parse::<u8>() {
                Ok(percent) if percent <= 100 => Some(DetailWrite::Progress { id, percent }),
                _ => {
                    self.set_detail_error("Enter a whole percent from 0 to 100.");
                    None
                }
            },
            DetailField::Estimate => {
                // Empty clears the estimate; anything else must be a duration.
                let minutes = if estimate_text.is_empty() {
                    None
                } else if let Some(minutes) = parse_duration_minutes(&estimate_text) {
                    Some(minutes)
                } else {
                    self.set_detail_error(ESTIMATE_HELP);
                    return None;
                };
                Some(DetailWrite::Estimate { id, minutes })
            }
            DetailField::Page | DetailField::TotalPages => {
                let (Ok(page), Ok(total)) = (page_text.parse::<u32>(), total_text.parse::<u32>())
                else {
                    self.set_detail_error("Enter whole numbers for page and total.");
                    return None;
                };
                if total == 0 || page > total {
                    self.set_detail_error("The page must be between 0 and the total.");
                    return None;
                }
                Some(DetailWrite::Pages { id, page, total })
            }
        }
    }

    /// Record a detail write failure inline and in the error banner.
    pub fn report_detail_error(&mut self, error: &DesktopError) {
        self.report_error(error);
        self.set_detail_error(error.to_string());
    }

    fn set_detail_error(&mut self, message: impl Into<String>) {
        if let Some(detail) = self.detail.as_mut() {
            detail.error = Some(message.into());
        }
    }

    /// Apply a committed detail write if its ticket is still current.
    pub fn apply_detail_write_commit(
        &mut self,
        ticket: ActionTicket,
        snapshot: DetailSnapshot,
        refresh: Refresh,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        if ticket.action <= self.detail_floor {
            return false;
        }
        let Some(detail) = self.detail.as_mut() else {
            return false;
        };
        if detail.item.id != snapshot.item.id {
            return false;
        }
        detail.apply_item(snapshot.item, snapshot.section_name);
        self.error = None;
        true
    }

    /// Mark a video or paper watched/read at full progress.
    ///
    /// # Errors
    ///
    /// Returns a state, progress or refresh error.
    pub fn detail_mark_consumed(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let Some(detail) = self.detail.as_ref() else {
            return Ok(());
        };
        if !matches!(
            detail.item.medium,
            Medium::Video | Medium::Paper | Medium::Podcast
        ) {
            self.notice = Some(
                "Mark read, watched or listened works on papers, videos and podcasts.".to_owned(),
            );
            return Ok(());
        }
        let id = detail.item.id;
        if !self.begin_item_action(id) {
            return Ok(());
        }
        let ticket = self.begin_action();
        let result = background::detail_mark_consumed(&self.service, id, &self.moment, now);
        self.finish_item_action(id);
        match result {
            Ok((snapshot, refresh)) => {
                self.apply_detail_write_commit(ticket, snapshot, refresh);
                Ok(())
            }
            Err(error) => {
                self.report_detail_error(&error);
                Err(error)
            }
        }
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
    pub fn tick(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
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
        match reader.progress.flush(&self.service, id, now) {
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
    pub fn close_reader(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        if self.reader.is_none() {
            return Ok(());
        }
        let write = self.begin_close_reader(now);
        let result = background::close_reader(&self.service, write, &self.moment, now);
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
    pub fn flush_reader_on_close(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let Some(mut reader) = self.reader.take() else {
            return Ok(());
        };
        reader.progress.close();
        let result = reader
            .progress
            .flush(&self.service, reader.snapshot.item.id, now);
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
    fn save_palette_close_write(&mut self, write: Option<ProgressWrite>) {
        if let Err(error) = background::save_progress(&self.service, write) {
            self.report_error(&error);
        }
    }

    /// Mark the selected bench or reader item done.
    ///
    /// # Errors
    ///
    /// Returns a progress, completion or refresh error.
    pub fn complete_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        match self.view {
            View::Reader => {
                let Some(id) = self.reader_id() else {
                    return Ok(());
                };
                if !self.begin_item_action(id) {
                    return Ok(());
                }
                let old_index = self.bench_index(id);
                let write = self.begin_close_reader(now);
                let result = background::complete(&self.service, id, write, &self.moment, now);
                self.finish_item_action(id);
                match result {
                    Ok(refresh) => {
                        self.apply_complete(refresh, old_index);
                        Ok(())
                    }
                    Err(error) => {
                        self.report_error(&error);
                        Err(error)
                    }
                }
            }
            View::Bench => {
                let Some(id) = self.bench_selection else {
                    return Err(DesktopError::NoSelection);
                };
                if !self.begin_item_action(id) {
                    return Ok(());
                }
                let old_index = self.bench_index(id);
                let result = background::complete(&self.service, id, None, &self.moment, now);
                self.finish_item_action(id);
                match result {
                    Ok(refresh) => {
                        self.apply_complete(refresh, old_index);
                        Ok(())
                    }
                    Err(error) => {
                        self.report_error(&error);
                        Err(error)
                    }
                }
            }
            View::Detail => {
                let Some(id) = self.detail_item() else {
                    return Ok(());
                };
                if !self.begin_item_action(id) {
                    return Ok(());
                }
                let old_index = self.bench_index(id);
                let result = background::complete(&self.service, id, None, &self.moment, now);
                self.finish_item_action(id);
                match result {
                    Ok(refresh) => {
                        self.apply_detail_complete(refresh, old_index);
                        Ok(())
                    }
                    Err(error) => {
                        self.report_error(&error);
                        if let Some(detail) = self.detail.as_mut() {
                            detail.error = Some(error.to_string());
                        }
                        Err(error)
                    }
                }
            }
            View::Inbox | View::Library | View::Review | View::Settings => Ok(()),
        }
    }

    /// Apply a completion performed by a background task.
    pub fn apply_complete(&mut self, refresh: Refresh, old_index: Option<usize>) {
        let generation = self.begin_action();
        self.apply_complete_commit(generation, refresh, old_index);
    }

    /// Apply a completion only if its ticket and moment/filter are still current.
    pub fn apply_complete_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        old_index: Option<usize>,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        self.select_bench_successor(old_index);
        self.error = None;
        true
    }

    /// Apply a delete only if its ticket and moment/filter are still current.
    ///
    /// The selection moves to the row that took the deleted one's place, on the
    /// Bench and in the Inbox alike; pass an old index only when the deleted item
    /// was the selected row there. A reader or detail screen that shows the
    /// deleted item is closed to the Bench, the screen a reader or detail is
    /// opened from; a screen showing any other item is left as it is.
    pub fn apply_delete_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        deleted: ItemId,
        old_bench_index: Option<usize>,
        old_inbox_index: Option<usize>,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        if old_bench_index.is_some() {
            self.select_bench_successor(old_bench_index);
        }
        if let Some(index) = old_inbox_index {
            let inbox = &self.inbox;
            self.inbox_selection = inbox
                .get(index)
                .or_else(|| {
                    index
                        .checked_sub(1)
                        .and_then(|previous| inbox.get(previous))
                })
                .map(|item| item.id);
            self.ensure_selections();
        }
        // Leave a screen only if it shows the item that went. A reader or detail
        // for any other item (opened since, or underneath the palette that
        // deleted this one) keeps its view, its progress and its edits.
        let reader_shows = self.reader_id() == Some(deleted);
        let detail_shows = self.detail_item() == Some(deleted);
        if reader_shows {
            // Its progress is dropped on purpose: the row it belongs to is gone.
            self.reader = None;
        }
        if detail_shows {
            self.drop_detail();
        }
        if (reader_shows && self.view == View::Reader)
            || (detail_shows && self.view == View::Detail)
        {
            self.set_view(View::Bench);
        }
        // An open palette would return to a screen that no longer exists.
        if (reader_shows && self.palette.previous_view == Some(View::Reader))
            || (detail_shows && self.palette.previous_view == Some(View::Detail))
        {
            self.palette.previous_view = Some(View::Bench);
        }
        self.error = None;
        true
    }

    /// The position of an inbox row, for choosing its successor after a delete.
    #[must_use]
    pub fn inbox_position(&self, id: ItemId) -> Option<usize> {
        self.inbox.iter().position(|item| item.id == id)
    }

    /// Apply a detail completion performed by a background task.
    pub fn apply_detail_complete(&mut self, refresh: Refresh, old_index: Option<usize>) {
        let generation = self.begin_action();
        self.apply_detail_complete_commit(generation, refresh, old_index);
    }

    /// Apply a detail completion only if its ticket is still current.
    pub fn apply_detail_complete_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        old_index: Option<usize>,
    ) -> bool {
        if !self.apply_complete_commit(ticket, refresh, old_index) {
            return false;
        }
        self.set_view(View::Bench);
        true
    }

    /// Hide the selected bench or reader item for a day.
    ///
    /// # Errors
    ///
    /// Returns a progress, snooze or refresh error.
    pub fn snooze_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let until = now + SNOOZE_WINDOW;
        match self.view {
            View::Reader => {
                let Some(id) = self.reader_id() else {
                    return Ok(());
                };
                if !self.begin_item_action(id) {
                    return Ok(());
                }
                let old_index = self.bench_index(id);
                let write = self.begin_close_reader(now);
                let result = background::snooze(&self.service, id, until, write, &self.moment, now);
                self.finish_item_action(id);
                match result {
                    Ok(refresh) => {
                        self.apply_snooze(refresh, old_index);
                        Ok(())
                    }
                    Err(error) => {
                        self.report_error(&error);
                        Err(error)
                    }
                }
            }
            View::Bench => {
                let Some(id) = self.bench_selection else {
                    return Err(DesktopError::NoSelection);
                };
                if !self.begin_item_action(id) {
                    return Ok(());
                }
                let old_index = self.bench_index(id);
                let result = background::snooze(&self.service, id, until, None, &self.moment, now);
                self.finish_item_action(id);
                match result {
                    Ok(refresh) => {
                        self.apply_snooze(refresh, old_index);
                        Ok(())
                    }
                    Err(error) => {
                        self.report_error(&error);
                        Err(error)
                    }
                }
            }
            View::Inbox | View::Library | View::Review | View::Detail | View::Settings => Ok(()),
        }
    }

    /// Apply a snooze performed by a background task.
    pub fn apply_snooze(&mut self, refresh: Refresh, old_index: Option<usize>) {
        let generation = self.begin_action();
        self.apply_snooze_commit(generation, refresh, old_index);
    }

    /// Apply a snooze only if its ticket and moment/filter are still current.
    pub fn apply_snooze_commit(
        &mut self,
        ticket: ActionTicket,
        refresh: Refresh,
        old_index: Option<usize>,
    ) -> bool {
        if !self.apply_action_refresh(ticket, refresh) {
            return false;
        }
        self.select_bench_successor(old_index);
        self.error = None;
        true
    }

    /// Switch screens without touching the database.
    /// Remember the list being left for the reader or an item screen. Moving between the
    /// reader, an item screen and search keeps the list first left.
    const fn note_back_list(&mut self) {
        if matches!(self.view, View::Bench | View::Inbox | View::Library) {
            self.back_list = self.view;
        }
    }

    /// ⌘← on the reader or an item screen (with no item field active): back to the list it
    /// was opened from.
    fn back_to_list(&mut self) -> KeyAction {
        match self.view {
            View::Reader if self.back_list == View::Inbox => KeyAction::CloseReaderToInbox,
            View::Reader if self.back_list == View::Library => KeyAction::CloseReaderToLibrary,
            View::Reader => KeyAction::CloseReader,
            View::Detail => {
                self.set_view(self.back_list);
                KeyAction::None
            }
            _ => KeyAction::None,
        }
    }

    pub fn set_view(&mut self, view: View) {
        // A hint belongs to the screen that raised it.
        if view != self.view && !self.notice_survives_navigation() {
            self.notice = None;
        }
        if view != View::Inbox {
            self.close_lane_picker();
        }
        if view != View::Detail {
            self.drop_detail();
        }
        self.view = view;
        self.ensure_selections();
    }

    /// The command palette's interactive state.
    #[must_use]
    pub const fn search_palette(&self) -> &SearchPaletteState {
        &self.palette
    }

    /// Whether the command palette is visible.
    #[must_use]
    pub const fn search_palette_open(&self) -> bool {
        self.palette.open
    }

    /// The current query revision, used to ignore stale search snapshots.
    #[must_use]
    pub const fn search_revision(&self) -> u64 {
        self.search_revision
    }

    /// The distinct visible state of the palette card.
    #[must_use]
    pub fn search_palette_phase(&self) -> SearchPalettePhase {
        if self.palette.query.trim().is_empty() {
            SearchPalettePhase::Blank
        } else if self.palette.error.is_some() {
            SearchPalettePhase::Error
        } else if self.palette.searching {
            SearchPalettePhase::Searching
        } else if self.palette.rows.is_empty() {
            if self.palette.completed {
                SearchPalettePhase::NoMoreResults
            } else {
                SearchPalettePhase::NoMatches
            }
        } else {
            SearchPalettePhase::Results
        }
    }

    /// Open the palette over the current screen with an empty query.
    ///
    /// Opening never reads the database. It also ends URL editing and closes
    /// the lane picker so exactly one overlay owns the keyboard.
    pub fn open_search(&mut self) {
        if self.palette.open {
            return;
        }
        let previous_view = self
            .palette_triage
            .as_ref()
            .and_then(|pending| pending.palette.previous_view)
            .or(Some(self.view));
        self.palette = SearchPaletteState {
            open: true,
            previous_view,
            ..SearchPaletteState::default()
        };
        self.search_revision = self.search_revision.wrapping_add(1);
        self.close_lane_picker();
        self.url_editing = false;
    }

    /// Hide the palette without changing the underlying screen.
    ///
    /// Selecting a palette result already navigated somewhere else; the row is
    /// cleared so the next open starts fresh.
    pub fn dismiss_search(&mut self) {
        self.palette = SearchPaletteState::default();
        self.search_revision = self.search_revision.wrapping_add(1);
    }

    /// Close the palette and restore the screen it was opened over.
    pub fn close_search(&mut self) {
        if !self.palette.open {
            return;
        }
        let previous = self.palette.previous_view;
        self.dismiss_search();
        if let Some(view) = previous {
            self.set_view(view);
        }
    }

    /// Open the palette, or close it when it is already visible.
    pub fn toggle_search(&mut self) {
        if self.palette.open {
            self.close_search();
        } else {
            self.open_search();
        }
    }

    /// Replace the query and clear the previous result snapshot.
    ///
    /// Returns whether a search should run. A blank query clears rows and never
    /// touches the database.
    pub fn set_search_query(&mut self, query: &str) -> bool {
        query.clone_into(&mut self.palette.query);
        self.reset_search_results();
        !self.palette.query.trim().is_empty()
    }

    /// Append printable clipboard text to the query.
    ///
    /// Returns whether a search should run; control characters are dropped.
    pub fn append_search_text(&mut self, text: &str) -> bool {
        for character in text.chars() {
            if !character.is_control() {
                self.palette.query.push(character);
            }
        }
        self.reset_search_results();
        !self.palette.query.trim().is_empty()
    }

    fn reset_search_results(&mut self) {
        self.search_revision = self.search_revision.wrapping_add(1);
        self.palette.rows.clear();
        self.palette.selected = None;
        self.palette.searching = !self.palette.query.trim().is_empty();
        self.palette.error = None;
        self.palette.notice = None;
        self.palette.completed = false;
    }

    /// Run the current query through local FTS and apply its snapshot.
    ///
    /// This is the synchronous test/controller path. Native views call
    /// [`crate::background::search`] on their executor and then
    /// [`Controller::apply_search_results`].
    ///
    /// # Errors
    ///
    /// Returns the search or read error.
    pub fn search(&mut self, _now: OffsetDateTime) -> Result<usize, DesktopError> {
        if !self.palette.open || self.palette.query.trim().is_empty() {
            self.palette.rows.clear();
            self.palette.selected = None;
            self.palette.searching = false;
            return Ok(0);
        }
        let revision = self.search_revision;
        match background::search(&self.service, &self.palette.query, SEARCH_LIMIT) {
            Ok(rows) => {
                let count = rows.len();
                self.apply_search_results(revision, rows);
                Ok(count)
            }
            Err(error) => {
                self.palette.searching = false;
                self.palette.error = Some(error.to_string());
                Err(error)
            }
        }
    }

    /// Apply a background search snapshot only if the query is still current.
    pub fn apply_search_results(&mut self, revision: u64, rows: Vec<SearchRow>) -> bool {
        if !self.palette.open || revision != self.search_revision {
            return false;
        }
        self.palette.selected = self
            .palette
            .selected
            .filter(|id| rows.iter().any(|row| row.item_id == *id))
            .or_else(|| rows.first().map(|row| row.item_id));
        self.palette.rows = rows;
        self.palette.searching = false;
        self.palette.error = None;
        self.palette.completed = false;
        true
    }

    /// Apply a search failure only if it belongs to the current query revision.
    ///
    /// A stale failure cannot overwrite a newer query, and an unrelated global
    /// error banner is deliberately left alone.
    pub fn apply_search_error(&mut self, revision: u64, message: String) -> bool {
        if !self.palette.open || revision != self.search_revision {
            return false;
        }
        self.palette.searching = false;
        self.palette.error = Some(message);
        self.palette.completed = false;
        true
    }

    /// The selected palette row, if any.
    #[must_use]
    pub fn search_selected_row(&self) -> Option<&SearchRow> {
        let id = self.palette.selected?;
        self.palette.rows.iter().find(|row| row.item_id == id)
    }

    /// Select a palette row by stable id, if it is in the snapshot.
    pub fn search_select(&mut self, id: ItemId) {
        if self.palette.rows.iter().any(|row| row.item_id == id) {
            self.palette.selected = Some(id);
        }
    }

    /// Move the palette selection to the next row, wrapping at the end.
    pub fn search_select_next(&mut self) {
        if self.palette.rows.is_empty() {
            return;
        }
        let current = self
            .palette
            .selected
            .and_then(|id| self.palette.rows.iter().position(|row| row.item_id == id));
        let next = current.map_or(0, |index| (index + 1) % self.palette.rows.len());
        self.palette.selected = self.palette.rows.get(next).map(|row| row.item_id);
    }

    /// Move the palette selection to the previous row, wrapping at the start.
    pub fn search_select_prev(&mut self) {
        if self.palette.rows.is_empty() {
            return;
        }
        let last = self.palette.rows.len().saturating_sub(1);
        let current = self
            .palette
            .selected
            .and_then(|id| self.palette.rows.iter().position(|row| row.item_id == id));
        let previous = current.map_or(0, |index| index.checked_sub(1).unwrap_or(last));
        self.palette.selected = self.palette.rows.get(previous).map(|row| row.item_id);
    }

    /// Decide where Enter should route the selected result.
    ///
    /// Articles open in the reader; every other medium loads its detail screen.
    /// This only classifies the route and never reads the database, so the
    /// native shell can discard the palette and load the detail item on its
    /// background executor.
    pub fn prepare_search_activation(&mut self) -> Option<SearchActivation> {
        let row = self.search_selected_row()?;
        if matches!(row.state, ItemState::Done | ItemState::Archived) {
            Some(SearchActivation::BringBack(row.item_id))
        } else if row.medium == Medium::Article {
            Some(SearchActivation::Reader(row.item_id))
        } else {
            Some(SearchActivation::Detail(row.item_id))
        }
    }

    /// Activate the selected palette result synchronously.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`DesktopService::open_article`],
    /// [`Controller::open_detail`], or a refresh error.
    pub fn activate_search_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let activation = self.prepare_search_activation();
        if activation.is_some() {
            let write = self.close_reader_for_palette(now);
            self.save_palette_close_write(write);
        }
        match activation {
            None => Ok(()),
            Some(SearchActivation::Detail(id)) => self.open_detail(id, now),
            Some(SearchActivation::BringBack(id)) => {
                let ticket = self.begin_action();
                let result = background::bring_back(&self.service, id, &self.moment, now);
                match result {
                    Ok(refresh) => {
                        self.apply_bring_back_commit(ticket, id, refresh);
                        Ok(())
                    }
                    Err(error) => {
                        self.report_error(&error);
                        Err(error)
                    }
                }
            }
            Some(SearchActivation::Reader(id)) => {
                if !self.begin_item_action(id) {
                    return Ok(());
                }
                let result = background::open(&self.service, id, &self.moment, now);
                self.finish_item_action(id);
                match result {
                    Ok((snapshot, refresh)) => {
                        self.apply_open(snapshot, refresh);
                        self.dismiss_search();
                        Ok(())
                    }
                    Err(error) => {
                        self.report_error(&error);
                        Err(error)
                    }
                }
            }
        }
    }

    /// Route the selected palette result into a one-item lane-picker batch.
    ///
    /// Only inbox rows can be filed; anything else leaves the palette open with
    /// a notice. Reusing the existing picker keeps batch triage semantics.
    pub fn search_triage_selected(&mut self) -> bool {
        if !self.palette.open {
            return false;
        }
        let Some(id) = self.palette.selected else {
            self.palette.notice = Some("Select a search result to file.".to_owned());
            return false;
        };
        if !self.inbox.iter().any(|item| item.id == id) {
            self.palette.notice = Some("Only inbox items can be filed from search.".to_owned());
            return false;
        }
        if self.palette_triage_guard.is_some() {
            self.palette.notice = Some("Another filing is still being resolved.".to_owned());
            return false;
        }
        if !self.begin_item_action(id) {
            self.palette.notice = Some("That item is already being changed.".to_owned());
            return false;
        }
        // The reader session cannot survive a trip to the inbox; its pending
        // progress is handed to the shell and the saved palette returns to the
        // bench rather than a reader that no longer exists.
        if let Some(write) = self.close_reader_for_palette(OffsetDateTime::now_utc()) {
            self.deferred_progress_write = Some(write);
        }
        let saved = PaletteTriage {
            id,
            batch: self.inbox_batch.clone(),
            selection: self.inbox_selection,
            palette: self.palette.clone(),
            submitting: false,
            ticket: None,
        };
        self.palette_triage_guard = Some(id);
        self.dismiss_search();
        self.inbox_batch.clear();
        self.inbox_batch.insert(id);
        self.inbox_selection = Some(id);
        self.set_view(View::Inbox);
        self.palette_triage = Some(saved);
        if !self.open_lane_picker() {
            let notice = self.notice.take();
            self.abort_palette_triage(notice);
            return false;
        }
        true
    }

    /// Whether a palette triage write has been submitted and is unresolved.
    #[must_use]
    pub fn palette_triage_submitting(&self) -> bool {
        self.palette_triage
            .as_ref()
            .is_some_and(|pending| pending.submitting)
    }

    /// Whether a pointer click may start another palette triage write.
    #[must_use]
    pub fn palette_triage_pointer_allowed(&self) -> bool {
        !self.palette_triage_submitting()
    }

    /// Whether a palette triage is pending (not merely holding a stale guard).
    #[must_use]
    pub const fn palette_triage_pending(&self) -> bool {
        self.palette_triage.is_some()
    }

    /// The shell's triage-submit gate for keyboard Enter and pointer clicks.
    ///
    /// Only a pending palette triage is special: a pointer click is inert while
    /// it submits, and a non-submitting pending triage begins its transition.
    /// A lingering guard with no pending triage (for example after Cmd+K during
    /// an in-flight write) never blocks an ordinary inbox batch.
    pub fn prepare_triage_batch_submit(&mut self, section: SectionId, from_pointer: bool) -> bool {
        if self.palette_triage.is_none() {
            return true;
        }
        if self.palette_triage_submitting() {
            return !from_pointer;
        }
        self.begin_palette_triage_submit(section)
    }

    /// Whether a palette triage is pending or still owns a guard.
    #[must_use]
    pub const fn palette_triage_active(&self) -> bool {
        self.palette_triage.is_some() || self.palette_triage_guard.is_some()
    }

    /// Mark the pending palette triage submitting and return whether to start.
    ///
    /// The keyboard Enter path and the pointer lane-click path both call this
    /// before beginning a write. A missing pending triage means an ordinary
    /// inbox batch (the caller proceeds normally); already submitting means the
    /// pointer click is inert.
    pub fn begin_palette_triage_submit(&mut self, section: SectionId) -> bool {
        let Some(pending) = self.palette_triage.as_ref() else {
            return false;
        };
        if pending.submitting {
            return false;
        }
        if !self
            .sections
            .iter()
            .any(|candidate| candidate.id == section)
        {
            self.palette.notice = Some("That lane no longer exists.".to_owned());
            return false;
        }
        let id = pending.id;
        if self.palette_triage_guard.is_none() {
            if !self.begin_item_action(id) {
                self.palette.notice = Some("That item is already being changed.".to_owned());
                return false;
            }
            self.palette_triage_guard = Some(id);
        }
        self.lane_picker = Some(section);
        if let Some(pending) = self.palette_triage.as_mut() {
            pending.submitting = true;
        }
        true
    }

    /// Record the action ticket of the palette triage write that is in flight.
    pub fn note_palette_triage_ticket(&mut self, ticket: ActionTicket) {
        if self
            .palette_triage
            .as_ref()
            .is_some_and(|pending| pending.submitting)
        {
            if let Some(pending) = self.palette_triage.as_mut() {
                pending.ticket = Some(ticket);
            }
            self.palette_triage_ticket = Some(ticket);
        }
    }

    /// Release a palette triage after a failed write, but only for its own item.
    ///
    /// A concurrent batch failure must not release the palette row's guard. The
    /// picker stays open with the one-item batch, so the user can retry or cancel
    /// without losing the original multi-select. The guard is released on failure
    /// and reacquired by the next Enter.
    pub fn fail_palette_triage(&mut self, ticket: Option<ActionTicket>, committed: &[ItemId]) {
        let Some(id) = self.owns_palette_triage(ticket, committed) else {
            return;
        };
        if let Some(pending) = self.palette_triage.as_mut() {
            if pending.id == id {
                pending.submitting = false;
            }
        }
        self.release_palette_triage_guard_for(id);
    }

    /// The palette item this resolving commit/failure is allowed to touch.
    fn owns_palette_triage(
        &self,
        ticket: Option<ActionTicket>,
        committed: &[ItemId],
    ) -> Option<ItemId> {
        if let Some(pending) = &self.palette_triage {
            if !pending.submitting {
                return None;
            }
            if committed.is_empty() && ticket.is_none() && pending.ticket.is_none() {
                return Some(pending.id);
            }
            if !committed.contains(&pending.id) {
                return None;
            }
            if let (Some(stored), Some(given)) = (pending.ticket, ticket) {
                if stored != given {
                    return None;
                }
            }
            return Some(pending.id);
        }
        let id = self.palette_triage_guard?;
        if !committed.contains(&id) {
            return None;
        }
        if let (Some(stored), Some(given)) = (self.palette_triage_ticket, ticket) {
            if stored != given {
                return None;
            }
        }
        Some(id)
    }

    fn release_palette_triage_guard_for(&mut self, id: ItemId) {
        if self.palette_triage_guard == Some(id) {
            self.palette_triage_guard = None;
            self.palette_triage_ticket = None;
            self.finish_item_action(id);
        }
    }

    /// Restore the batch, guard, previous view and palette after an aborted triage.
    fn abort_palette_triage(&mut self, notice: Option<String>) -> bool {
        let Some(pending) = self.palette_triage.take() else {
            return false;
        };
        self.restore_palette_batch(&pending);
        self.lane_picker = None;
        self.lane_picker_empty = false;
        self.new_lane_input.clear();
        self.new_lane_editing = false;
        self.lane_picker_generation = self.lane_picker_generation.wrapping_add(1);
        if !pending.submitting {
            self.release_palette_triage_guard_for(pending.id);
        }
        let view = pending.palette.previous_view.unwrap_or(self.view);
        self.view = view;
        self.ensure_selections();
        let mut palette = pending.palette;
        palette.open = true;
        palette.previous_view = Some(view);
        palette.searching = false;
        palette.notice = notice;
        self.palette = palette;
        self.search_revision = self.search_revision.wrapping_add(1);
        self.url_editing = false;
        true
    }

    /// Remove rows a successful but stale triage already filed.
    fn prune_committed_from_palette_triage(&mut self, committed: &[ItemId]) {
        self.inbox.retain(|item| !committed.contains(&item.id));
        self.inbox_selection = self
            .inbox_selection
            .filter(|selected| !committed.contains(selected));
        let Some(pending) = self.palette_triage.as_mut() else {
            return;
        };
        pending.batch.retain(|id| !committed.contains(id));
        pending.selection = pending
            .selection
            .filter(|selected| !committed.contains(selected));
        let palette = &mut pending.palette;
        palette.rows.retain(|row| !committed.contains(&row.item_id));
        if palette
            .selected
            .is_some_and(|selected| committed.contains(&selected))
        {
            palette.selected = palette.rows.first().map(|row| row.item_id);
        }
    }

    fn restore_palette_batch(&mut self, pending: &PaletteTriage) {
        self.inbox_batch.clone_from(&pending.batch);
        self.prune_inbox_batch();
        self.inbox_selection = pending
            .selection
            .filter(|id| self.inbox.iter().any(|item| item.id == *id));
    }

    /// Mark the selected palette result done and drop its row.
    ///
    /// # Errors
    ///
    /// Returns the completion or refresh error; the palette stays open.
    pub fn complete_search_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        if !self.palette.open {
            return Ok(());
        }
        let Some(id) = self.palette.selected else {
            self.palette.notice = Some("Select a search result to complete.".to_owned());
            return Ok(());
        };
        if !self.begin_item_action(id) {
            return Ok(());
        }
        let old_index = self.bench_index(id);
        let write = self.close_reader_for_palette_item(id, now);
        let result = background::complete(&self.service, id, write, &self.moment, now);
        self.finish_item_action(id);
        match result {
            Ok(refresh) => {
                self.apply_complete(refresh, old_index);
                self.remove_search_result(id);
                Ok(())
            }
            Err(error) => {
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Drop one row from the palette and select its successor.
    pub fn remove_search_result(&mut self, id: ItemId) {
        let Some(index) = self.palette.rows.iter().position(|row| row.item_id == id) else {
            return;
        };
        self.palette.rows.remove(index);
        if self.palette.selected == Some(id) {
            self.palette.selected = self
                .palette
                .rows
                .get(index)
                .or_else(|| {
                    index
                        .checked_sub(1)
                        .and_then(|previous| self.palette.rows.get(previous))
                })
                .map(|row| row.item_id);
        }
        self.palette.completed = self.palette.rows.is_empty();
    }

    /// Select a bench row by stable id, if it is on the current bench.
    pub fn select_bench(&mut self, id: ItemId) {
        if self.bench.bench.board().any(|entry| entry.item_id == id) {
            self.bench_selection = Some(id);
        }
    }

    /// Select an inbox row by stable id, if it is still in the inbox.
    pub fn select_inbox(&mut self, id: ItemId) {
        if self.inbox.iter().any(|item| item.id == id) {
            self.inbox_selection = Some(id);
        }
    }

    /// The current bench position of an item.
    #[must_use]
    pub fn bench_position(&self, id: ItemId) -> Option<usize> {
        self.bench_index(id)
    }

    /// A bench row's title and estimate, for the estimate sheet.
    #[must_use]
    pub fn bench_row_estimate(&self, id: ItemId) -> Option<(String, Option<u32>)> {
        self.bench_index(id)?;
        self.bench()
            .row(id)
            .map(|row| (row.title.clone(), row.est_minutes))
    }

    /// Begin editing the inline URL field.
    pub fn begin_url_edit(&mut self) {
        self.url_editing = true;
        self.error = None;
    }

    /// Discard the inline URL field and stop editing.
    pub fn cancel_url_edit(&mut self) {
        self.url_input.clear();
        self.url_editing = false;
    }

    /// Handle a key in either an editable field or the bench.
    ///
    /// Editing suppresses every bench shortcut: printable keys edit the URL,
    /// backspace deletes, Enter requests a capture and Escape cancels. Non-edit
    /// keys update session state and return the background work they require.
    pub fn handle_key(
        &mut self,
        key: &str,
        editing: bool,
        modifiers: KeyModifiers,
        repeat: bool,
    ) -> KeyAction {
        // Cmd+K toggles the palette from any screen and any focus.
        if (modifiers.command || modifiers.control) && normalized_key(key).eq_ignore_ascii_case("k")
        {
            self.toggle_search();
            return KeyAction::None;
        }
        // While the palette is open it owns the keyboard: printable keys edit the
        // query and Enter/t/x/Esc are palette commands, never bench shortcuts.
        if self.palette.open {
            if (modifiers.command || modifiers.control) && !repeat {
                match normalized_key(key).to_ascii_lowercase().as_str() {
                    "t" => {
                        self.search_triage_selected();
                        return KeyAction::None;
                    }
                    "x" => return KeyAction::SearchComplete,
                    // ⌘⌫ only: Ctrl+⌫ is not a macOS delete gesture, and
                    // `route_key` keeps the confirmation armed for ⌘⌫ alone.
                    "backspace" if modifiers.command => return KeyAction::DeleteSelected,
                    _ => {}
                }
            }
            return self.palette_key(key, modifiers, repeat);
        }
        // Command/Control/Alt combinations are never session shortcuts. Paste is
        // handled by the shell before this point; this keeps Cmd+S/Cmd+X/Cmd+1
        // and friends inert, and stops modified characters entering the URL.
        if modifiers.command
            && !modifiers.shift
            && !modifiers.alt
            && !modifiers.control
            && normalized_key(key).eq_ignore_ascii_case("left")
            && matches!(self.view, View::Reader | View::Detail)
            && self.detail_active().is_none()
        {
            return self.back_to_list();
        }
        if modifiers.any() {
            return KeyAction::None;
        }
        // A focused detail field owns printable keys, Enter and Escape. This
        // runs before every bench/detail shortcut so `x` types, not completes.
        if self.view == View::Detail && self.detail_active().is_some() {
            return self.detail_input_key(key);
        }
        if self.view == View::Settings && !editing {
            if normalized_key(key).eq_ignore_ascii_case("escape") {
                self.set_view(View::Bench);
            }
            return KeyAction::None;
        }
        if editing {
            return self.edit_key(key);
        }
        if self.view == View::Review {
            return self.review_key(key, repeat);
        }
        if self.view == View::Inbox && self.lane_picker_open() {
            return self.picker_key(key, repeat);
        }
        if modifiers.shift {
            if let Some(action) = self.shift_key(key, repeat) {
                return action;
            }
        }
        self.shortcut_key(key, repeat)
    }

    /// Replace the inline URL field with `text`, dropping control characters.
    ///
    /// The native text field owns the string while it is focused; this adopts
    /// whatever it last sent.
    pub fn set_url_input(&mut self, text: &str) {
        self.url_input = text
            .chars()
            .filter(|character| !character.is_control())
            .collect();
    }

    /// Append pasted text to the inline URL field, dropping control characters.
    pub fn append_url_text(&mut self, text: &str) {
        for character in text.chars() {
            if !character.is_control() {
                self.url_input.push(character);
            }
        }
    }

    fn edit_key(&mut self, key: &str) -> KeyAction {
        match normalized_key(key) {
            "enter" | "Enter" => {
                if self.url_input.trim().is_empty() {
                    self.url_editing = false;
                    KeyAction::CancelUrlEdit
                } else {
                    KeyAction::CaptureUrl
                }
            }
            "escape" | "Escape" => {
                self.url_input.clear();
                self.url_editing = false;
                KeyAction::CancelUrlEdit
            }
            "backspace" | "Backspace" => {
                self.url_input.pop();
                KeyAction::None
            }
            _ => {
                let mut chars = key.chars();
                if let (Some(character), None) = (chars.next(), chars.next()) {
                    if !character.is_control() {
                        self.url_input.push(character);
                    }
                }
                KeyAction::None
            }
        }
    }

    fn palette_key(&mut self, key: &str, modifiers: KeyModifiers, repeat: bool) -> KeyAction {
        if modifiers.command || modifiers.control || modifiers.alt {
            return KeyAction::None;
        }
        match normalized_key(key).to_ascii_lowercase().as_str() {
            "escape" => {
                self.close_search();
                KeyAction::None
            }
            "enter" => {
                if repeat {
                    KeyAction::None
                } else {
                    KeyAction::SearchActivate
                }
            }
            "up" => {
                self.search_select_prev();
                KeyAction::None
            }
            "down" => {
                self.search_select_next();
                KeyAction::None
            }
            "backspace" => {
                self.palette.query.pop();
                self.reset_search_results();
                if self.palette.query.trim().is_empty() {
                    KeyAction::None
                } else {
                    KeyAction::SearchPalette
                }
            }
            _ => {
                let mut chars = key.chars();
                if let (Some(character), None) = (chars.next(), chars.next()) {
                    if !character.is_control() {
                        self.palette.query.push(character);
                        self.reset_search_results();
                        if self.palette.query.trim().is_empty() {
                            return KeyAction::None;
                        }
                        return KeyAction::SearchPalette;
                    }
                }
                KeyAction::None
            }
        }
    }

    fn shift_key(&self, key: &str, repeat: bool) -> Option<KeyAction> {
        let reorderable = self.view == View::Bench && self.can_reorder_selected();
        match normalized_key(key).to_ascii_lowercase().as_str() {
            "j" => Some(if repeat || !reorderable {
                KeyAction::None
            } else {
                KeyAction::MoveSelected(MoveDirection::Down)
            }),
            "k" => Some(if repeat || !reorderable {
                KeyAction::None
            } else {
                KeyAction::MoveSelected(MoveDirection::Up)
            }),
            _ => None,
        }
    }

    fn picker_key(&mut self, key: &str, repeat: bool) -> KeyAction {
        if self.palette_triage_submitting() {
            return KeyAction::None;
        }
        match normalized_key(key).to_ascii_lowercase().as_str() {
            "n" if self.palette_triage.is_none() => {
                self.begin_new_lane_edit();
                KeyAction::None
            }
            "j" | "down" => {
                self.lane_picker_next();
                KeyAction::None
            }
            "k" | "up" => {
                self.lane_picker_prev();
                KeyAction::None
            }
            "enter" => {
                if !self.require_inbox_batch() {
                    self.close_lane_picker();
                    return KeyAction::None;
                }
                if self.palette_triage.is_some() {
                    // One submission per picker: a held or repeated Enter must
                    // not retire the first write with a second request.
                    if repeat {
                        return KeyAction::None;
                    }
                    let target = self.lane_picker_section().map(|section| section.id);
                    let Some(target) = target else {
                        return KeyAction::None;
                    };
                    if !self.begin_palette_triage_submit(target) {
                        return KeyAction::None;
                    }
                    return KeyAction::TriageBatch(target);
                }
                let target = self.lane_picker_section().map(|section| section.id);
                // Committing: the single row must stay in the batch for the write.
                self.lane_picker_single = None;
                self.close_lane_picker();
                target.map_or(KeyAction::None, KeyAction::TriageBatch)
            }
            "escape" | "t" => {
                self.close_lane_picker();
                KeyAction::None
            }
            _ => KeyAction::None,
        }
    }

    // The shortcut table is one flat match from key to action; splitting it by
    // screen would duplicate the fallthrough rules.
    #[allow(clippy::too_many_lines)]
    fn shortcut_key(&mut self, key: &str, repeat: bool) -> KeyAction {
        let normalized = normalized_key(key).to_ascii_lowercase();
        if repeat
            && matches!(
                normalized.as_str(),
                "x" | "s" | "enter" | " " | "space" | "t" | "f"
            )
        {
            return KeyAction::None;
        }
        // The moment's keys set the Bench's time and place; the Library has no moment.
        if self.view == View::Library
            && matches!(
                normalized.as_str(),
                "1" | "2" | "3" | "4" | "d" | "p" | "b" | "/"
            )
        {
            return KeyAction::None;
        }
        match normalized.as_str() {
            "1" => {
                self.set_minutes_manual(Some(5));
                KeyAction::RefreshMoment
            }
            "2" => {
                self.set_minutes_manual(Some(15));
                KeyAction::RefreshMoment
            }
            "3" => {
                self.set_minutes_manual(Some(30));
                KeyAction::RefreshMoment
            }
            "4" => {
                self.set_minutes_manual(None);
                KeyAction::RefreshMoment
            }
            "d" => {
                self.set_place(Place::Desk);
                KeyAction::RefreshMoment
            }
            "p" => {
                self.set_place(Place::Phone);
                KeyAction::RefreshMoment
            }
            "b" => {
                self.set_place(Place::Bed);
                KeyAction::RefreshMoment
            }
            "j" | "down" => {
                self.select_next();
                KeyAction::None
            }
            "k" | "up" => {
                self.select_prev();
                KeyAction::None
            }
            "enter" => {
                if self.view == View::Bench {
                    KeyAction::OpenSelected
                } else if self.view == View::Library {
                    KeyAction::OpenLibrarySelected
                } else {
                    KeyAction::None
                }
            }
            " " | "space" => {
                if self.view == View::Inbox {
                    self.toggle_inbox_batch();
                }
                KeyAction::None
            }
            "t" => {
                if self.view == View::Inbox {
                    self.open_lane_picker_for_key();
                }
                KeyAction::None
            }
            "f" => {
                if self.view == View::Bench {
                    KeyAction::ToggleFocus
                } else {
                    KeyAction::None
                }
            }
            "x" => {
                if matches!(self.view, View::Bench | View::Reader | View::Detail) {
                    KeyAction::CompleteSelected
                } else {
                    KeyAction::None
                }
            }
            "s" => {
                if matches!(self.view, View::Bench | View::Reader) {
                    KeyAction::SnoozeSelected
                } else {
                    KeyAction::None
                }
            }
            // ⌫ (or forward delete) deletes on the screens that name one item to
            // delete; Bench rows are deleted from the palette or the Inbox.
            "backspace" | "delete" => {
                if matches!(self.view, View::Inbox | View::Reader | View::Detail) && !repeat {
                    KeyAction::DeleteSelected
                } else {
                    KeyAction::None
                }
            }
            "-" => {
                if self.view == View::Reader {
                    self.step_reader_font(false);
                    KeyAction::ReaderFontSmaller
                } else {
                    KeyAction::None
                }
            }
            "+" | "=" => {
                if self.view == View::Reader {
                    self.step_reader_font(true);
                    KeyAction::ReaderFontLarger
                } else {
                    KeyAction::None
                }
            }
            "[" => {
                if self.view == View::Reader {
                    self.step_reader_line_width(false);
                    KeyAction::ReaderWidthNarrower
                } else {
                    KeyAction::None
                }
            }
            "]" => {
                if self.view == View::Reader {
                    self.step_reader_line_width(true);
                    KeyAction::ReaderWidthWider
                } else {
                    KeyAction::None
                }
            }
            "o" => {
                if self.view == View::Detail && self.detail_url().is_some() {
                    KeyAction::OpenDetailExternal
                } else {
                    KeyAction::None
                }
            }
            "w" => {
                if self.view != View::Detail {
                    KeyAction::None
                } else if self.can_mark_consumed() {
                    KeyAction::MarkDetailConsumed
                } else {
                    self.notice = Some(
                        "Mark read, watched or listened works on papers, videos and podcasts."
                            .to_owned(),
                    );
                    KeyAction::None
                }
            }
            "h" => {
                if self.view == View::Detail {
                    self.detail_begin_edit(DetailField::PositionHint);
                }
                KeyAction::None
            }
            "g" => {
                if self.view == View::Detail {
                    // Books edit their page; courses their percent complete.
                    if !self.detail_begin_edit(DetailField::Page) {
                        self.detail_begin_edit(DetailField::Progress);
                    }
                }
                KeyAction::None
            }
            "n" => {
                if self.view == View::Detail {
                    self.detail_begin_edit(DetailField::Notes);
                }
                KeyAction::None
            }
            "e" => {
                if self.view == View::Detail {
                    self.detail_begin_edit(DetailField::Estimate);
                }
                KeyAction::None
            }
            "/" => {
                self.cycle_section();
                KeyAction::RefreshMoment
            }
            "i" => {
                if self.view == View::Reader {
                    KeyAction::CloseReaderToInbox
                } else {
                    self.set_view(View::Inbox);
                    KeyAction::None
                }
            }
            "u" => {
                self.begin_url_edit();
                KeyAction::BeginUrlEdit
            }
            "escape" => {
                if matches!(self.view, View::Reader | View::Detail) {
                    self.back_to_list()
                } else {
                    self.set_view(View::Bench);
                    KeyAction::None
                }
            }
            _ => KeyAction::None,
        }
    }

    /// The interactive review state.
    #[must_use]
    pub const fn review(&self) -> &ReviewState {
        &self.review
    }

    /// Pending suggestions visible under the active lane filter.
    #[must_use]
    pub fn review_suggestion_count(&self) -> usize {
        self.review
            .queue
            .suggestions
            .iter()
            .filter(|row| self.review_filter_allows(row.suggestion.section_id))
            .count()
    }

    /// Pending verdicts visible under the active lane filter.
    #[must_use]
    pub fn review_verdict_count(&self) -> usize {
        self.review
            .queue
            .verdicts
            .iter()
            .filter(|row| {
                row.section_id
                    .is_none_or(|section| self.review_filter_allows(section))
            })
            .count()
    }

    /// Pending rows visible under the active lane filter.
    #[must_use]
    pub fn review_pending_count(&self) -> usize {
        self.review_suggestion_count() + self.review_verdict_count()
    }

    /// Pending rows across every lane, for the Review nav badge.
    #[must_use]
    pub const fn review_total_pending_count(&self) -> usize {
        self.review.queue.pending_count()
    }

    /// Pending suggestions after applying the section filter.
    #[must_use]
    pub fn review_suggestions(&self) -> Vec<SuggestionRow> {
        self.review
            .queue
            .suggestions
            .iter()
            .filter(|row| self.review_filter_allows(row.suggestion.section_id))
            .cloned()
            .collect()
    }

    /// Pending verdicts after applying the section filter.
    #[must_use]
    pub fn review_verdicts(&self) -> Vec<VerdictRow> {
        self.review
            .queue
            .verdicts
            .iter()
            .filter(|row| {
                row.section_id
                    .is_none_or(|section| self.review_filter_allows(section))
            })
            .cloned()
            .collect()
    }

    /// The section a Refresh/Audit button targets.
    ///
    /// The lane filter is the explicit target; with `All` selected there is no
    /// command target and the view explains how to choose one.
    #[must_use]
    pub fn review_section(&self) -> Option<Section> {
        self.review
            .section_filter
            .and_then(|id| self.sections.iter().find(|section| section.id == id))
            .cloned()
    }

    /// Restrict the queue and trigger buttons to one section.
    pub fn set_review_section(&mut self, section: Option<SectionId>) {
        self.review.section_filter = section;
        self.clear_delete_confirmation();
        self.ensure_review_filter();
        self.ensure_review_selections();
    }

    /// Show one review column.
    pub fn set_review_tab(&mut self, tab: ReviewTab) {
        self.review.tab = tab;
        self.clear_delete_confirmation();
        self.review.notice = None;
        self.ensure_review_selections();
    }

    /// Toggle between Suggestions and Verdicts.
    pub fn toggle_review_tab(&mut self) {
        self.set_review_tab(match self.review.tab {
            ReviewTab::Suggestions => ReviewTab::Verdicts,
            ReviewTab::Verdicts => ReviewTab::Suggestions,
        });
    }

    /// Adopt the hosted API's command trigger.
    pub fn set_run_trigger(&mut self, trigger: Option<RunTrigger>) {
        self.run_trigger = trigger;
    }

    /// A clone of the hosted command trigger, if the API is running.
    #[must_use]
    pub fn run_trigger(&self) -> Option<RunTrigger> {
        self.run_trigger.clone()
    }

    /// Select a suggestion by id, if it is visible.
    pub fn select_suggestion(&mut self, id: lestuds_store::SuggestionId) {
        if self.review_suggestion_ids().contains(&id) {
            self.review.selected_suggestion = Some(id);
            self.clear_delete_confirmation();
        }
    }

    /// Select a verdict by id, if it is visible.
    ///
    /// Selecting the row that is already selected is a no-op, so a row action
    /// that selects before deciding (the native Accept/Confirm button) cannot
    /// disarm the delete confirmation its earlier click armed.
    pub fn select_verdict(&mut self, id: lestuds_store::VerdictId) {
        if self.review_verdict_ids().contains(&id) && self.review.selected_verdict != Some(id) {
            self.review.selected_verdict = Some(id);
            self.clear_delete_confirmation();
        }
    }

    /// Move the selection down in the active review tab.
    pub fn select_review_next(&mut self) {
        match self.review.tab {
            ReviewTab::Suggestions => {
                let ids = self.review_suggestion_ids();
                if ids.is_empty() {
                    return;
                }
                let current = self
                    .review
                    .selected_suggestion
                    .and_then(|id| ids.iter().position(|candidate| *candidate == id));
                let next = current.map_or(0, |index| (index + 1) % ids.len());
                self.review.selected_suggestion = ids.get(next).copied();
            }
            ReviewTab::Verdicts => {
                let ids = self.review_verdict_ids();
                if ids.is_empty() {
                    return;
                }
                let current = self
                    .review
                    .selected_verdict
                    .and_then(|id| ids.iter().position(|candidate| *candidate == id));
                let next = current.map_or(0, |index| (index + 1) % ids.len());
                self.review.selected_verdict = ids.get(next).copied();
            }
        }
        self.clear_delete_confirmation();
    }

    /// Move the selection up in the active review tab.
    pub fn select_review_prev(&mut self) {
        match self.review.tab {
            ReviewTab::Suggestions => {
                let ids = self.review_suggestion_ids();
                if ids.is_empty() {
                    return;
                }
                let last = ids.len().saturating_sub(1);
                let current = self
                    .review
                    .selected_suggestion
                    .and_then(|id| ids.iter().position(|candidate| *candidate == id));
                let previous = current.map_or(0, |index| index.checked_sub(1).unwrap_or(last));
                self.review.selected_suggestion = ids.get(previous).copied();
            }
            ReviewTab::Verdicts => {
                let ids = self.review_verdict_ids();
                if ids.is_empty() {
                    return;
                }
                let last = ids.len().saturating_sub(1);
                let current = self
                    .review
                    .selected_verdict
                    .and_then(|id| ids.iter().position(|candidate| *candidate == id));
                let previous = current.map_or(0, |index| index.checked_sub(1).unwrap_or(last));
                self.review.selected_verdict = ids.get(previous).copied();
            }
        }
        self.clear_delete_confirmation();
    }

    /// Prepare the accept action for the selected row.
    ///
    /// A delete verdict is never accepted without confirmation: the first call
    /// only arms the confirmation and returns `None`; the second returns the
    /// confirmed decision. A second decision cannot start while one is in
    /// flight, so a double press is a silent no-op.
    pub fn prepare_review_accept(&mut self) -> Option<ReviewTicket> {
        if self.review_in_flight.is_some() {
            return None;
        }
        match self.review.tab {
            ReviewTab::Suggestions => {
                let decision = ReviewDecision::AcceptSuggestion(self.review.selected_suggestion?);
                Some(self.reserve_review_decision(decision))
            }
            ReviewTab::Verdicts => {
                let id = self.review.selected_verdict?;
                let row = self
                    .review
                    .queue
                    .verdicts
                    .iter()
                    .find(|row| row.verdict.id == id)?;
                let action = row.verdict.proposed_action;
                if matches!(action, VerdictAction::Delete | VerdictAction::Archive) {
                    if self.review.confirm_delete_for == Some(id) {
                        Some(self.reserve_review_decision(ReviewDecision::AcceptVerdict {
                            id,
                            confirm_delete: action == VerdictAction::Delete,
                        }))
                    } else {
                        self.arm_delete_confirmation(id, action);
                        None
                    }
                } else {
                    Some(self.reserve_review_decision(ReviewDecision::AcceptVerdict {
                        id,
                        confirm_delete: false,
                    }))
                }
            }
        }
    }

    /// Prepare the reject/dismiss action for the selected row.
    pub fn prepare_review_reject(&mut self) -> Option<ReviewTicket> {
        if self.review_in_flight.is_some() {
            return None;
        }
        self.clear_delete_confirmation();
        let decision = match self.review.tab {
            ReviewTab::Suggestions => {
                ReviewDecision::RejectSuggestion(self.review.selected_suggestion?)
            }
            ReviewTab::Verdicts => ReviewDecision::DismissVerdict(self.review.selected_verdict?),
        };
        Some(self.reserve_review_decision(decision))
    }

    /// Prepare a delete confirmation: arm on the first press, execute on the second.
    pub fn prepare_review_delete(&mut self) -> Option<ReviewTicket> {
        if self.review_in_flight.is_some() || self.review.tab != ReviewTab::Verdicts {
            return None;
        }
        let id = self.review.selected_verdict?;
        let row = self
            .review
            .queue
            .verdicts
            .iter()
            .find(|row| row.verdict.id == id)?;
        if row.verdict.proposed_action != VerdictAction::Delete {
            self.review.notice = Some("The selected verdict is not a delete.".to_owned());
            self.review.notice_confirmed = false;
            return None;
        }
        if self.review.confirm_delete_for == Some(id) {
            Some(self.reserve_review_decision(ReviewDecision::AcceptVerdict {
                id,
                confirm_delete: true,
            }))
        } else {
            self.arm_delete_confirmation(id, VerdictAction::Delete);
            None
        }
    }

    const fn reserve_review_decision(&mut self, decision: ReviewDecision) -> ReviewTicket {
        let ticket = ReviewTicket {
            decision,
            ticket: self.begin_action(),
        };
        self.review_in_flight = Some(ticket);
        self.clear_delete_confirmation();
        ticket
    }

    /// Accept the selected suggestion or verdict synchronously.
    ///
    /// Native views call [`Controller::prepare_review_accept`] and run the
    /// returned decision on their background executor instead.
    ///
    /// # Errors
    ///
    /// Returns the store error that rejected the decision.
    pub fn accept_review_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let Some(ticket) = self.prepare_review_accept() else {
            return Ok(());
        };
        let result = background::review_decision(&self.service, ticket.decision, &self.moment, now);
        self.apply_review_decision_result(ticket, result)
    }

    /// Reject the selected suggestion or dismiss the selected verdict synchronously.
    ///
    /// # Errors
    ///
    /// Returns the store error that rejected the decision.
    pub fn reject_review_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let Some(ticket) = self.prepare_review_reject() else {
            return Ok(());
        };
        let result = background::review_decision(&self.service, ticket.decision, &self.moment, now);
        self.apply_review_decision_result(ticket, result)
    }

    /// Arm or execute the delete-verdict confirmation synchronously.
    ///
    /// # Errors
    ///
    /// Returns the store error that rejected the confirmed delete.
    pub fn confirm_delete_selected(&mut self, now: OffsetDateTime) -> Result<(), DesktopError> {
        let Some(ticket) = self.prepare_review_delete() else {
            return Ok(());
        };
        let result = background::review_decision(&self.service, ticket.decision, &self.moment, now);
        self.apply_review_decision_result(ticket, result)
    }

    /// Apply a decision performed by a background task.
    ///
    /// # Errors
    ///
    /// Returns the store or read error that rejected the decision.
    pub fn apply_review_decision_result(
        &mut self,
        ticket: ReviewTicket,
        result: Result<Refresh, DesktopError>,
    ) -> Result<(), DesktopError> {
        if self.review_in_flight != Some(ticket) {
            // A duplicate result, or one retired by a newer action, is inert.
            return Ok(());
        }
        let decision = ticket.decision;
        let old_index = self.decision_index(decision);
        let outcome = match result {
            Ok(refresh) => {
                if self.apply_action_refresh(ticket.ticket, refresh) {
                    self.clear_delete_confirmation();
                    self.select_review_successor(decision.is_suggestion(), old_index);
                    self.review.notice = Some(decision.success_notice().to_owned());
                    self.review.notice_confirmed = true;
                    self.error = None;
                }
                // When a newer action retired this snapshot, keep the last good
                // queue rather than applying a stale one.
                Ok(())
            }
            Err(error) if self.action_is_current(ticket.ticket) => {
                self.report_error(&error);
                Err(error)
            }
            Err(_) => Ok(()),
        };
        if self.review_in_flight == Some(ticket) {
            self.review_in_flight = None;
        }
        outcome
    }

    /// Start a refresh/audit run for `section` synchronously.
    ///
    /// Native views clone [`Controller::run_trigger`] and call the trigger on
    /// their background executor instead.
    ///
    /// # Errors
    ///
    /// Returns [`DesktopError::RunTriggerUnavailable`] without a hosted API, or
    /// the trigger error when the section/command cannot run.
    pub fn trigger_run(&mut self, kind: RunKind, section: &Section) -> Result<(), DesktopError> {
        let Some(trigger) = self.run_trigger.clone() else {
            let error = DesktopError::RunTriggerUnavailable;
            self.review.run = Some(RunNotice::Error {
                kind,
                message: error.to_string(),
            });
            self.report_error(&error);
            return Err(error);
        };
        match trigger.trigger(kind, section.id) {
            Ok(run) => {
                self.active_run = Some(run.id);
                self.review.run = Some(RunNotice::Running {
                    kind,
                    section: section.name.clone(),
                    run_id: run.id,
                });
                self.review.notice = None;
                self.error = None;
                Ok(())
            }
            Err(error) => {
                self.review.run = Some(RunNotice::Error {
                    kind,
                    message: error.to_string(),
                });
                let error = DesktopError::RunTrigger(error);
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Apply a trigger performed by a background task.
    pub fn apply_trigger_result(
        &mut self,
        kind: RunKind,
        section: &Section,
        result: Result<Run, RunTriggerError>,
    ) {
        match result {
            Ok(run) => {
                self.active_run = Some(run.id);
                self.review.run = Some(RunNotice::Running {
                    kind,
                    section: section.name.clone(),
                    run_id: run.id,
                });
                self.review.notice = None;
                self.error = None;
            }
            Err(error) => {
                self.review.run = Some(RunNotice::Error {
                    kind,
                    message: error.to_string(),
                });
                self.report_error(&DesktopError::RunTrigger(error));
            }
        }
    }

    /// Apply the newest state of the active run.
    ///
    /// Returns [`RunUpdate::Stale`] when a newer run replaced this one, so the
    /// native poll loop can stop and refresh instead of overwriting the notice.
    pub fn apply_run_update(&mut self, run: &Run) -> RunUpdate {
        if self.active_run != Some(run.id) {
            return RunUpdate::Stale;
        }
        let section = self
            .sections
            .iter()
            .find(|candidate| candidate.id == run.section_id)
            .map_or_else(
                || "Unknown section".to_owned(),
                |section| section.name.clone(),
            );
        let log = run
            .log_excerpt
            .as_deref()
            .map(|log| self.redact_run_log(log));
        self.review.run = Some(match run.status {
            RunStatus::Running => RunNotice::Running {
                kind: run.kind,
                section,
                run_id: run.id,
            },
            RunStatus::Finished => RunNotice::Finished {
                kind: run.kind,
                section,
                run_id: run.id,
                proposals: run.proposal_count,
                log,
            },
            RunStatus::Failed => RunNotice::Failed {
                kind: run.kind,
                section,
                run_id: run.id,
                log,
            },
        });
        if run.status == RunStatus::Running {
            RunUpdate::Running
        } else {
            self.active_run = None;
            RunUpdate::Terminal
        }
    }

    /// Mark a still-running notice as failed once its poll deadline expires.
    ///
    /// Only the run whose id is still displayed is affected, so a timer that
    /// fired for an older run cannot fail a newer one's notice.
    pub fn expire_run_notice(&mut self, run_id: RunId) {
        let Some(RunNotice::Running {
            kind,
            section,
            run_id: notice_id,
        }) = self.review.run.as_ref()
        else {
            return;
        };
        if *notice_id != run_id {
            return;
        }
        let kind = *kind;
        let section = section.clone();
        self.active_run = None;
        self.review.run = Some(RunNotice::Failed {
            kind,
            section,
            run_id,
            log: Some("run status polling timed out".to_owned()),
        });
    }

    /// Clear a running notice when a poll cannot read its run.
    ///
    /// A missing row, a read failure, or a run replaced by a newer trigger must
    /// not leave a stale "running" banner forever.
    pub fn abandon_run_notice(&mut self, run_id: RunId) {
        let Some(RunNotice::Running {
            run_id: notice_id, ..
        }) = self.review.run.as_ref()
        else {
            return;
        };
        if *notice_id != run_id {
            return;
        }
        self.active_run = None;
        self.review.run = None;
    }

    /// Poll the active run once and update the notice.
    ///
    /// A poll that cannot read the run clears the running notice instead of
    /// leaving it stuck.
    ///
    /// # Errors
    ///
    /// Returns an error if the run row cannot be read.
    pub fn refresh_run_notice(&mut self) -> Result<(), DesktopError> {
        let Some(id) = self.active_run else {
            return Ok(());
        };
        match self.service.run(id) {
            Ok(Some(run)) => {
                self.apply_run_update(&run);
                Ok(())
            }
            Ok(None) => {
                self.abandon_run_notice(id);
                Ok(())
            }
            Err(error) => {
                self.abandon_run_notice(id);
                self.report_error(&error);
                Err(error)
            }
        }
    }

    /// Start a refresh run for the selected/first section.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Controller::trigger_run`].
    pub fn trigger_refresh(&mut self) -> Result<(), DesktopError> {
        self.trigger_selected_section(RunKind::Refresh)
    }

    /// Start an audit run for the selected/first section.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Controller::trigger_run`].
    pub fn trigger_audit(&mut self) -> Result<(), DesktopError> {
        self.trigger_selected_section(RunKind::Audit)
    }

    fn trigger_selected_section(&mut self, kind: RunKind) -> Result<(), DesktopError> {
        let Some(section) = self.review_section() else {
            let error = DesktopError::NoSection;
            self.review.run = Some(RunNotice::Error {
                kind,
                message: error.to_string(),
            });
            self.report_error(&error);
            return Err(error);
        };
        self.trigger_run(kind, &section)
    }

    fn review_key(&mut self, key: &str, repeat: bool) -> KeyAction {
        let normalized = normalized_key(key).to_ascii_lowercase();
        if repeat && matches!(normalized.as_str(), "a" | "r" | "d") {
            return KeyAction::None;
        }
        match normalized.as_str() {
            "j" | "down" => {
                self.select_review_next();
                KeyAction::None
            }
            "k" | "up" => {
                self.select_review_prev();
                KeyAction::None
            }
            "tab" => {
                self.toggle_review_tab();
                KeyAction::None
            }
            "1" => {
                self.set_review_tab(ReviewTab::Suggestions);
                KeyAction::None
            }
            "2" => {
                self.set_review_tab(ReviewTab::Verdicts);
                KeyAction::None
            }
            "a" => KeyAction::ReviewAccept,
            "r" => KeyAction::ReviewReject,
            "d" => KeyAction::ReviewConfirmDelete,
            "escape" => {
                if self.review.confirm_delete {
                    self.clear_delete_confirmation();
                    self.review.notice = None;
                } else {
                    self.set_view(View::Bench);
                }
                KeyAction::None
            }
            _ => KeyAction::None,
        }
    }

    fn arm_delete_confirmation(&mut self, id: lestuds_store::VerdictId, action: VerdictAction) {
        self.review.confirm_delete = true;
        self.review.confirm_delete_for = Some(id);
        self.review.notice_confirmed = false;
        self.review.notice = Some(
            if action == VerdictAction::Archive {
                "Press a or click Confirm archive again to archive."
            } else {
                "Press a or click Confirm delete again to delete."
            }
            .to_owned(),
        );
    }

    const fn clear_delete_confirmation(&mut self) {
        self.review.confirm_delete = false;
        self.review.confirm_delete_for = None;
    }

    fn clear_stale_delete_confirmation(&mut self) {
        let Some(id) = self.review.confirm_delete_for else {
            self.clear_delete_confirmation();
            return;
        };
        if self.review.selected_verdict != Some(id) || !self.review_verdict_ids().contains(&id) {
            self.clear_delete_confirmation();
        }
    }

    fn redact_run_log(&self, log: &str) -> String {
        self.run_trigger
            .as_ref()
            .map_or_else(|| log.to_owned(), |trigger| trigger.redact(log))
    }

    fn review_filter_allows(&self, section: SectionId) -> bool {
        self.review
            .section_filter
            .is_none_or(|filter| filter == section)
    }

    fn review_suggestion_ids(&self) -> Vec<lestuds_store::SuggestionId> {
        self.review
            .queue
            .suggestions
            .iter()
            .filter(|row| self.review_filter_allows(row.suggestion.section_id))
            .map(|row| row.suggestion.id)
            .collect()
    }

    fn review_verdict_ids(&self) -> Vec<lestuds_store::VerdictId> {
        self.review
            .queue
            .verdicts
            .iter()
            .filter(|row| {
                row.section_id
                    .is_none_or(|section| self.review_filter_allows(section))
            })
            .map(|row| row.verdict.id)
            .collect()
    }

    fn ensure_review_filter(&mut self) {
        if self
            .review
            .section_filter
            .is_some_and(|id| !self.sections.iter().any(|section| section.id == id))
        {
            self.review.section_filter = None;
        }
    }

    fn ensure_review_selections(&mut self) {
        match self.review.tab {
            ReviewTab::Suggestions => {
                let ids = self.review_suggestion_ids();
                if !self
                    .review
                    .selected_suggestion
                    .is_some_and(|id| ids.contains(&id))
                {
                    self.review.selected_suggestion = ids.first().copied();
                }
            }
            ReviewTab::Verdicts => {
                let ids = self.review_verdict_ids();
                if !self
                    .review
                    .selected_verdict
                    .is_some_and(|id| ids.contains(&id))
                {
                    self.review.selected_verdict = ids.first().copied();
                }
            }
        }
    }

    fn decision_index(&self, decision: ReviewDecision) -> Option<usize> {
        match decision {
            ReviewDecision::AcceptSuggestion(id) | ReviewDecision::RejectSuggestion(id) => self
                .review_suggestion_ids()
                .iter()
                .position(|candidate| *candidate == id),
            ReviewDecision::AcceptVerdict { id, .. } | ReviewDecision::DismissVerdict(id) => self
                .review_verdict_ids()
                .iter()
                .position(|candidate| *candidate == id),
        }
    }

    fn select_review_successor(&mut self, suggestions: bool, old_index: Option<usize>) {
        if suggestions {
            let ids = self.review_suggestion_ids();
            let successor = old_index
                .and_then(|index| ids.get(index).or_else(|| ids.last()))
                .copied();
            self.review.selected_suggestion = successor.or_else(|| ids.first().copied());
        } else {
            let ids = self.review_verdict_ids();
            let successor = old_index
                .and_then(|index| ids.get(index).or_else(|| ids.last()))
                .copied();
            self.review.selected_verdict = successor.or_else(|| ids.first().copied());
        }
    }

    fn active_ids(&self) -> Vec<ItemId> {
        match self.view {
            View::Bench => self
                .bench
                .bench
                .board()
                .map(|entry| entry.item_id)
                .collect(),
            View::Inbox => self.inbox.iter().map(|item| item.id).collect(),
            View::Library => self.library_rows().iter().map(|item| item.id).collect(),
            View::Reader | View::Review | View::Detail | View::Settings => Vec::new(),
        }
    }

    const fn assign_selection(&mut self, id: Option<ItemId>) {
        match self.view {
            View::Bench => self.bench_selection = id,
            View::Inbox => self.inbox_selection = id,
            View::Library => self.library_selection = id,
            View::Reader | View::Review | View::Detail | View::Settings => {}
        }
    }

    fn ensure_selections(&mut self) {
        let bench_valid = self
            .bench_selection
            .is_some_and(|id| self.bench.bench.board().any(|entry| entry.item_id == id));
        if !bench_valid {
            self.bench_selection = self.bench.bench.board().next().map(|entry| entry.item_id);
        }

        let inbox_valid = self
            .inbox_selection
            .is_some_and(|id| self.inbox.iter().any(|item| item.id == id));
        if !inbox_valid {
            self.inbox_selection = self.inbox.first().map(|item| item.id);
        }

        let rows = self.library_rows();
        let library_valid = self
            .library_selection
            .is_some_and(|id| rows.iter().any(|item| item.id == id));
        if !library_valid {
            self.library_selection = rows.first().map(|item| item.id);
        }
    }

    fn prune_inbox_batch(&mut self) {
        self.inbox_batch
            .retain(|id| self.inbox.iter().any(|item| item.id == *id));
    }

    fn clamp_lane_picker(&mut self) {
        if self.palette_triage.is_some()
            && self
                .lane_picker
                .is_none_or(|id| !self.sections.iter().any(|section| section.id == id))
        {
            self.abort_palette_triage(Some("The lane disappeared. Search restored.".to_owned()));
            return;
        }
        let Some(id) = self.lane_picker else {
            // An empty picker gains a cursor once a lane appears.
            if self.lane_picker_empty {
                self.lane_picker = self.sections.first().map(|section| section.id);
                self.lane_picker_empty = self.lane_picker.is_none();
            }
            return;
        };
        if self.sections.iter().any(|section| section.id == id) {
            return;
        }
        self.lane_picker = self.sections.first().map(|section| section.id);
        self.lane_picker_empty = self.lane_picker.is_none();
    }

    fn sync_focus_committed(&mut self) {
        self.focus_committed = self
            .sections
            .iter()
            .find(|section| section.is_focus)
            .map(|section| section.id);
    }

    fn update_extraction_flags(&mut self) {
        self.extraction_pending = self
            .inbox
            .iter()
            .any(|item| item.extraction_status == lestuds_core::ExtractionStatus::Pending);
        self.extraction_failed = self
            .inbox
            .iter()
            .any(|item| item.extraction_status == lestuds_core::ExtractionStatus::Failed);
    }

    fn bench_index(&self, id: ItemId) -> Option<usize> {
        self.bench
            .bench
            .board()
            .position(|entry| entry.item_id == id)
    }

    fn inbox_index(&self, id: ItemId) -> Option<usize> {
        self.inbox.iter().position(|item| item.id == id)
    }

    fn select_bench_successor(&mut self, old_index: Option<usize>) {
        let Some(index) = old_index else {
            self.ensure_selections();
            return;
        };
        let entries: Vec<_> = self.bench.bench.board().collect();
        self.bench_selection = entries
            .get(index)
            .or_else(|| {
                index
                    .checked_sub(1)
                    .and_then(|previous| entries.get(previous))
            })
            .map(|entry| entry.item_id);
        if self.bench_selection.is_none() {
            self.ensure_selections();
        }
    }

    fn select_inbox_successor(&mut self, old_index: Option<usize>) {
        let Some(index) = old_index else {
            self.ensure_selections();
            return;
        };
        self.inbox_selection = self
            .inbox
            .get(index)
            .or_else(|| {
                index
                    .checked_sub(1)
                    .and_then(|previous| self.inbox.get(previous))
            })
            .map(|item| item.id);
        if self.inbox_selection.is_none() {
            self.ensure_selections();
        }
    }

    /// The item state of a bench row, for display and assertions.
    #[must_use]
    pub fn bench_item_state(&self, id: ItemId) -> Option<ItemState> {
        self.bench.row(id).map(|row| row.state)
    }
}

/// The next focus value for a toggle.
///
/// Shared by the synchronous controller and the native background action so
/// both shipped and test paths make the same decision.
#[must_use]
pub fn focus_toggle_target(current: Option<SectionId>, target: SectionId) -> Option<SectionId> {
    if current == Some(target) {
        None
    } else {
        Some(target)
    }
}

/// Map the key characters GPUI reports for control keys onto action names.
/// Accept only `http` and `https` links for the system opener.
///
/// # Errors
///
/// Returns a user-facing notice for any other scheme, a missing host,
/// whitespace or control characters.
pub fn external_open_url(url: &str) -> Result<&str, &'static str> {
    const REFUSED: &str = "Only http and https links can be opened externally.";
    let url = url.trim();
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .ok_or(REFUSED)?;
    if rest.is_empty() || url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(REFUSED);
    }
    Ok(url)
}

fn refresh_has_lane(sections: &[Section], lane: SectionId) -> bool {
    sections.iter().any(|section| section.id == lane)
}

fn normalized_key(key: &str) -> &str {
    match key {
        "\n" | "\r" => "enter",
        "\u{7f}" => "backspace",
        other => other,
    }
}

fn next_progress_write(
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

fn empty_bench() -> BenchSnapshot {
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
