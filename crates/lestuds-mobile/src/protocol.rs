//! The JSON contract: [`Request`] in, [`Response`] out.
//!
//! Both are serde enums tagged `"type"` with camelCase variant and field names, so
//! Swift's `JSONDecoder` reads them directly. Ids are UUID strings. Instants are
//! RFC 3339 strings. A missing optional field is `null`.

use lestuds_core::{Medium, Place};
use lestuds_store::config::{ReaderFontSize, ReaderLineWidth};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dto::{
    BenchView, InboxView, ItemDetail, LaneInfo, LaneItemsView, LibraryView, ReaderView, SearchView,
    SettingsView, WidgetFile,
};

/// Where the person is; `phone` unless a request says otherwise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaceArg {
    /// At a desk.
    Desk,
    /// On the phone (the iPhone default).
    #[default]
    Phone,
    /// In bed.
    Bed,
}

impl From<PlaceArg> for Place {
    fn from(place: PlaceArg) -> Self {
        match place {
            PlaceArg::Desk => Self::Desk,
            PlaceArg::Phone => Self::Phone,
            PlaceArg::Bed => Self::Bed,
        }
    }
}

impl From<Place> for PlaceArg {
    fn from(place: Place) -> Self {
        match place {
            Place::Desk => Self::Desk,
            Place::Phone => Self::Phone,
            Place::Bed => Self::Bed,
        }
    }
}

/// How long a snooze lasts when no explicit instant is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SnoozePreset {
    /// Three hours from now.
    LaterToday,
    /// Twenty-four hours from now (the desktop's snooze).
    Tomorrow,
    /// Seven days from now.
    NextWeek,
}

/// Which way a lane moves in the lane order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    /// Towards the first lane.
    Up,
    /// Towards the last lane.
    Down,
}

/// The library's status filter; `all` unless a request says otherwise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatusArg {
    /// Queued and reading items.
    Active,
    /// Finished items.
    Done,
    /// Queued, reading and finished items.
    #[default]
    All,
}

/// One call into the core.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Request {
    // ---- queries ----
    /// The ranked bench for a moment. `minutes` null means 60+.
    Bench {
        /// Minutes available; null or absent is open-ended (60+).
        minutes: Option<u32>,
        /// Where the person is; defaults to `phone`.
        #[serde(default)]
        place: PlaceArg,
        /// Restrict to one lane.
        lane: Option<String>,
    },
    /// Every lane with its colour and counts.
    Lanes,
    /// One lane's live items in priority order.
    LaneItems {
        /// The lane id.
        lane: String,
    },
    /// The untriaged items.
    Inbox,
    /// Queued, reading and finished items, lane by lane.
    Library {
        /// Which states to list; defaults to `all`.
        #[serde(default)]
        status: StatusArg,
        /// Restrict to one lane.
        lane: Option<String>,
    },
    /// One item's detail screen data.
    Item {
        /// The item id.
        id: String,
    },
    /// Open an article for reading: moves queued to reading and returns the document.
    Reader {
        /// The item id.
        id: String,
    },
    /// Full-text search over titles and stored text.
    Search {
        /// The query; blank returns nothing.
        query: String,
        /// At most this many results (default 20).
        limit: Option<u32>,
    },
    /// Reader settings, the place policy and the option lists the screens offer.
    Settings,

    // ---- item commands ----
    /// Save a link (an article) to the inbox, or the auto-file lane.
    CaptureLink {
        /// The address; a bare host such as `example.com/a` gets `https://`.
        url: String,
        /// The kind; defaults to `article`.
        medium: Option<Medium>,
    },
    /// Create an item by hand.
    AddEntry {
        /// The title; may be blank when there is a link.
        title: String,
        /// The kind.
        medium: Medium,
        /// File into this lane (id); absent follows the capture destination.
        lane: Option<String>,
        /// The estimate in minutes.
        minutes: Option<u32>,
        /// The link, required for articles, papers and videos.
        url: Option<String>,
        /// Plain-text notes.
        notes: Option<String>,
    },
    /// Mark a queued or reading item done. Returns an undo token.
    Complete {
        /// The item id.
        id: String,
    },
    /// Hide an item until later. Returns an undo token.
    Snooze {
        /// The item id.
        id: String,
        /// An explicit RFC 3339 instant; wins over `preset`.
        until: Option<String>,
        /// A named duration; defaults to `tomorrow`.
        preset: Option<SnoozePreset>,
    },
    /// Reverse a Complete, Snooze, Delete, Triage or `TriageMany`.
    Undo {
        /// The token the command returned.
        token: String,
    },
    /// File one inbox item into a lane. Returns an undo token.
    Triage {
        /// The item id.
        id: String,
        /// A lane id, or a lane name (created when it does not exist).
        lane: String,
        /// The estimate to set while filing.
        minutes: Option<u32>,
    },
    /// File several inbox items into one lane. Returns an undo token.
    TriageMany {
        /// The item ids.
        ids: Vec<String>,
        /// A lane id, or a lane name (created when it does not exist).
        lane: String,
        /// The estimate to set on each.
        minutes: Option<u32>,
    },
    /// Set or clear the estimate. `text` (`45`, `1h30`, `1:30`) is used when `minutes` is absent.
    SetEstimate {
        /// The item id.
        id: String,
        /// The estimate in minutes; null with no `text` clears it.
        minutes: Option<u32>,
        /// The estimate as typed.
        text: Option<String>,
    },
    /// Set or clear the notes.
    SetNotes {
        /// The item id.
        id: String,
        /// The notes; blank clears them.
        notes: Option<String>,
    },
    /// Set or clear where a video, paper or podcast stopped.
    SetPositionHint {
        /// The item id.
        id: String,
        /// The hint; blank clears it.
        hint: Option<String>,
    },
    /// Set a book's page and total.
    SetPages {
        /// The item id.
        id: String,
        /// The current page.
        page: u32,
        /// The page count.
        total_pages: u32,
    },
    /// Set a course's progress as a whole percent.
    SetCourseProgress {
        /// The item id.
        id: String,
        /// 0 to 100.
        percent: u8,
    },
    /// Mark a video, paper or podcast consumed (reading at 100%).
    MarkConsumed {
        /// The item id.
        id: String,
    },
    /// Change the kind.
    SetMedium {
        /// The item id.
        id: String,
        /// The new kind.
        medium: Medium,
    },
    /// File an item into another lane.
    MoveToLane {
        /// The item id.
        id: String,
        /// The lane id.
        lane: String,
    },
    /// Bring a done or archived item back to the inbox.
    BackToInbox {
        /// The item id.
        id: String,
    },
    /// Reorder a queued item inside its lane, next to a neighbour. Give `before` or `after`.
    MoveItem {
        /// The item id.
        id: String,
        /// Put the item directly before this neighbour.
        before: Option<String>,
        /// Put the item directly after this neighbour.
        after: Option<String>,
    },
    /// Delete an item for good. Returns an undo token.
    Delete {
        /// The item id.
        id: String,
    },
    /// Put a deleted item back; the same as `undo` with a delete token.
    Restore {
        /// The token `delete` returned.
        token: String,
    },
    /// Re-arm a failed or delayed extraction of an inbox item and wake the worker.
    RetryExtraction {
        /// The item id.
        id: String,
    },
    /// Save the reading position (the scroll fraction); Swift debounces.
    SaveProgress {
        /// The item id.
        id: String,
        /// 0.0 to 1.0.
        fraction: f64,
    },

    // ---- lane commands ----
    /// Create a lane.
    CreateLane {
        /// The name.
        name: String,
    },
    /// Rename a lane.
    RenameLane {
        /// The lane id.
        id: String,
        /// The new name.
        name: String,
    },
    /// Choose a lane's colour slot (0 to 7), or null for the automatic one.
    SetLaneColour {
        /// The lane id.
        id: String,
        /// The slot.
        colour: Option<u8>,
    },
    /// Make a lane the focus lane, or clear focus with null.
    SetFocus {
        /// The lane id.
        lane: Option<String>,
    },
    /// Move a lane one place in the lane order.
    MoveLane {
        /// The lane id.
        id: String,
        /// Up or down.
        direction: Direction,
    },
    /// Remove a lane; its items go back to the inbox.
    RemoveLane {
        /// The lane id.
        id: String,
    },

    // ---- settings ----
    /// Save the reader's text size and measure.
    SetReaderSettings {
        /// `s`, `m` or `l`.
        font_size: Option<ReaderFontSize>,
        /// `narrow`, `medium` or `wide`.
        line_width: Option<ReaderLineWidth>,
    },

    /// Save the widget's default time budget (5 to 1440 minutes).
    SetDefaultMinutes {
        /// The minutes.
        minutes: u32,
    },

    // ---- files shared with the extensions ----
    /// Take in `<shared>/captures/*.json` (the share extension's files) and delete them.
    IngestCaptures,
    /// Write `<shared>/widget.json` for the widget.
    WidgetSnapshot {
        /// The widget's time budget; defaults to 15.
        minutes: Option<u32>,
    },

    // ---- lifecycle ----
    /// Tell the core whether the app is active. While it is not, the extraction worker starts
    /// no new job, so no write is in flight when iOS suspends the app.
    SetActive {
        /// True in the foreground.
        active: bool,
    },

    // ---- sync ----
    /// Forward a sync request (the JSON object the store's sync API reads) unchanged.
    Sync {
        /// The sync request.
        request: Value,
    },
}

/// The undo the app can offer after a command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoInfo {
    /// Pass to `undo`. Tokens live in memory, newest 32, until the core closes.
    pub token: String,
    /// The toast text, such as `Marked done` or `Snoozed until tomorrow`.
    pub label: String,
}

/// What a command did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Done {
    /// The item or lane the command created or changed, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// For triage: the lane the items were filed into.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lane_id: Option<String>,
    /// How many items changed, for batch commands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    /// Whether anything changed (false for a no-op such as setting the same estimate).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changed: Option<bool>,
    /// A sentence the app can show, such as `Already in your library`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// How to reverse the command.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo: Option<UndoInfo>,
    /// For capture and add: the link was already saved, and `id` is the existing item.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicate: Option<bool>,
    /// For reorder: `moved`, `atLaneEdge` or `estimateGroupBoundary`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
}

/// What `ingestCaptures` did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestReport {
    /// New items created.
    pub captured: usize,
    /// Links that were already saved.
    pub duplicates: usize,
    /// Files that could not be read or held no web address. They are deleted.
    pub rejected: Vec<IngestFailure>,
    /// Files left in place because the store failed; the next call tries again.
    pub retained: usize,
    /// The items created or matched, in file order.
    pub items: Vec<IngestedItem>,
}

/// One capture file that was thrown away.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestFailure {
    /// The file name.
    pub file: String,
    /// Why.
    pub message: String,
}

/// One capture that became (or matched) an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestedItem {
    /// The item id.
    pub id: String,
    /// The link.
    pub url: String,
    /// Whether the item already existed.
    pub duplicate: bool,
}

/// The answer to one [`Request`].
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Response {
    /// A bench.
    Bench(Box<BenchView>),
    /// The lanes.
    Lanes {
        /// Every lane in display order.
        lanes: Vec<LaneInfo>,
        /// How many items wait in the inbox.
        inbox_count: usize,
    },
    /// One lane's items.
    LaneItems(Box<LaneItemsView>),
    /// The inbox.
    Inbox(Box<InboxView>),
    /// The library.
    Library(Box<LibraryView>),
    /// One item.
    Item(Box<ItemDetail>),
    /// An opened article.
    Reader(Box<ReaderView>),
    /// Search results.
    Search(Box<SearchView>),
    /// Settings.
    Settings(Box<SettingsView>),
    /// A command succeeded.
    Ok(Done),
    /// What `ingestCaptures` found.
    Ingested(IngestReport),
    /// `widget.json` was written.
    Widget {
        /// The file's path.
        path: String,
        /// What it holds.
        snapshot: Box<WidgetFile>,
    },
    /// The sync API's answer, unchanged.
    Sync {
        /// The sync response.
        response: Value,
    },
    /// The request failed. The state is unchanged.
    Error {
        /// A sentence for the person.
        message: String,
    },
}

impl Response {
    /// A failure response.
    pub fn error(message: impl Into<String>) -> Self {
        Self::Error {
            message: message.into(),
        }
    }
}
