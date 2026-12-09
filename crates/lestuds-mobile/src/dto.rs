//! The payloads of the query responses. Every label an app shows is already worded
//! here, by the same functions the Mac app uses.

use std::sync::Arc;

use lestuds_core::{ExtractionStatus, ItemState, Medium};
use lestuds_desktop::bench_layout::BoardStatus;
use lestuds_desktop::Block;
use lestuds_store::config::{ReaderFontSize, ReaderLineWidth};
use serde::Serialize;

use crate::protocol::PlaceArg;

/// A lane as the apps list it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaneInfo {
    /// The lane id.
    pub id: String,
    /// The lane name.
    pub name: String,
    /// The colour slot the person chose (0 to 7), or null for automatic.
    pub colour: Option<u8>,
    /// The colour slot to draw (0 to 7): the chosen one, else the position's.
    pub colour_slot: u8,
    /// Whether this is the focus lane.
    pub is_focus: bool,
    /// Zero-based place in the lane order.
    pub position: usize,
    /// Item counts.
    pub counts: LaneCounts,
    /// `3 items`, `1 item` or `Empty`.
    pub count_label: String,
}

/// How many items a lane holds, by state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaneCounts {
    /// Queued plus reading.
    pub live: usize,
    /// Queued.
    pub queued: usize,
    /// Reading.
    pub reading: usize,
    /// Done.
    pub done: usize,
}

/// The extraction state behind a row's badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Extraction {
    /// `pending`, `ok`, `failed` or `manual`.
    pub status: ExtractionStatus,
    /// Whether a delayed retry is waiting.
    pub retrying: bool,
}

/// One item in a list: a lane, the inbox or the library.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRow {
    /// The item id.
    pub id: String,
    /// The title.
    pub title: String,
    /// `article`, `paper`, `video`, `book`, `project`, `course` or `podcast`.
    pub medium: Medium,
    /// `Article`, `Paper` and so on.
    pub kind: String,
    /// `inbox`, `queued`, `reading`, `done` or `archived`.
    pub state: ItemState,
    /// `Queued`, `In progress`, `Done`, `Inbox` or `Archived`.
    pub state_label: String,
    /// The lane name.
    pub lane: Option<String>,
    /// The lane id.
    pub lane_id: Option<String>,
    /// The lane's colour slot (0 to 7).
    pub lane_colour: Option<u8>,
    /// The estimate in minutes.
    pub est_minutes: Option<u32>,
    /// `12 min`, `2 h 30 min` or an em dash.
    pub length: String,
    /// Reading progress, 0.0 to 1.0.
    pub progress: f64,
    /// `40%`, once progress rounds above zero.
    pub progress_label: Option<String>,
    /// Where a video or paper stopped, or `p. 12 / 300` for a book.
    pub position_hint: Option<String>,
    /// While snoozed, when it returns (RFC 3339).
    pub snoozed_until: Option<String>,
    /// The extraction state.
    pub extraction: Extraction,
    /// `Extracting`, `Couldn't fetch the page`, `Manual`, or null when nothing needs saying.
    pub extraction_line: Option<String>,
    /// Whether the item has a link.
    pub has_link: bool,
    /// Whether the reader can open it (an article that is queued or reading).
    pub can_read: bool,
    /// The link.
    pub url: Option<String>,
    /// The link, or `Manual · no link`.
    pub url_line: String,
    /// The site, else the byline.
    pub site_line: Option<String>,
}

/// One chip in a segmented control.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MinutesOption {
    /// `5`, `15`, `30` or `60+`.
    pub label: String,
    /// The minutes to send back; null is 60+.
    pub minutes: Option<u32>,
    /// Whether this is the current moment.
    pub active: bool,
}

/// One place chip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceOption {
    /// `Desk`, `Phone` or `Bed`.
    pub label: String,
    /// `desk`, `phone` or `bed`.
    pub place: PlaceArg,
    /// Whether this is the current moment.
    pub active: bool,
}

/// The lane filter chip on the bench.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaneChip {
    /// The lane id.
    pub id: String,
    /// The lane name.
    pub name: String,
    /// The colour slot.
    pub colour_slot: u8,
    /// Whether it is the focus lane.
    pub is_focus: bool,
    /// How many board rows (fitting and later) the lane has for this moment.
    pub count: usize,
    /// Whether the bench is filtered to this lane.
    pub chosen: bool,
}

/// One ranked item on the bench.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)] // Independent flags the screen draws as-is.
pub struct BenchRow {
    /// The item id.
    pub id: String,
    /// The title.
    pub title: String,
    /// The kind.
    pub medium: Medium,
    /// `Article`, `Paper` and so on.
    pub kind: String,
    /// `queued` or `reading`.
    pub state: ItemState,
    /// `Queued` or `In progress`.
    pub state_label: String,
    /// The lane name.
    pub lane: Option<String>,
    /// The lane id.
    pub lane_id: Option<String>,
    /// The lane's colour slot.
    pub lane_colour: Option<u8>,
    /// Whether the item is in the focus lane.
    pub in_focus: bool,
    /// The estimate in minutes.
    pub est_minutes: Option<u32>,
    /// `15 min` or an em dash.
    pub length: String,
    /// Reading progress, 0.0 to 1.0.
    pub progress: f64,
    /// `40%`, once progress rounds above zero.
    pub progress_label: Option<String>,
    /// Where a video or paper stopped.
    pub position_hint: Option<String>,
    /// The extraction state.
    pub extraction: Extraction,
    /// `extracting`, `retrying` or `failed`, for an item with a link; else null.
    pub extraction_word: Option<String>,
    /// Whether the item has a link.
    pub has_link: bool,
    /// The link, when there is one.
    pub url: Option<String>,
    /// `now`, `fits` or `later`.
    pub status: BoardStatus,
    /// `Now`, `Fits` or `Later`.
    pub status_label: String,
    /// `Fits your 15 min exactly` or `3 min to spare`; null when the budget is open, the
    /// estimate is unknown or the item is longer than the budget.
    pub fit: Option<String>,
    /// The words under the title: the fit, then `reading` and the extraction word.
    pub sub: Option<String>,
    /// Whether this is the first ranked item.
    pub boarding: bool,
    /// A reading item that is nearly finished: offer Done.
    pub almost_done: bool,
    /// Whether the reader can open it (an article that is queued or reading).
    pub can_read: bool,
}

/// The `Show on Desk` link under the bench.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FooterAction {
    /// The link text.
    pub label: String,
    /// The place to switch to.
    pub place: PlaceArg,
}

/// The bench's counts footer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchCounts {
    /// Items hidden because the place does not suit them.
    pub excluded_by_place: usize,
    /// Items hidden because they are snoozed.
    pub snoozed: usize,
}

/// The current moment as sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MomentView {
    /// Minutes available; null is 60+.
    pub minutes: Option<u32>,
    /// The place.
    pub place: PlaceArg,
    /// The lane filter.
    pub lane: Option<String>,
}

/// Everything the Now tab draws.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchView {
    /// The moment this bench was composed for.
    pub moment: MomentView,
    /// `15 minutes on the phone`.
    pub sentence: String,
    /// `15 minutes on the `.
    pub sentence_lead: String,
    /// `phone`, the word the design sets in italics.
    pub sentence_place: String,
    /// Up to five ranked rows that fit; the first is the boarding row.
    pub rows: Vec<BenchRow>,
    /// Up to three items that match everything but the time budget.
    pub later: Vec<BenchRow>,
    /// The caption above the later rows, such as `LONGER THAN 15 MIN`.
    pub later_label: String,
    /// One chip per lane for the filter.
    pub lanes: Vec<LaneChip>,
    /// 5, 15, 30 and 60+.
    pub minutes_options: Vec<MinutesOption>,
    /// Desk, Phone, Bed.
    pub place_options: Vec<PlaceOption>,
    /// What the moment hides.
    pub counts: BenchCounts,
    /// `7 not suited to phone · 2 snoozed`; empty when both are zero.
    pub footer: String,
    /// Switches to the place that hides the fewest items.
    pub footer_action: Option<FooterAction>,
    /// Shown when nothing is ranked, or above the later rows when only they remain.
    pub empty_message: Option<String>,
    /// How many items wait in the inbox (the tab badge).
    pub inbox_count: usize,
}

/// One lane and its items.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaneItemsView {
    /// The lane.
    pub lane: LaneInfo,
    /// Reading items first, then queued by priority.
    pub items: Vec<ItemRow>,
}

/// The inbox.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxView {
    /// The untriaged items, newest first.
    pub items: Vec<ItemRow>,
    /// How many.
    pub count: usize,
    /// `3 to file`, or null while empty.
    pub count_line: Option<String>,
    /// The lanes to file into.
    pub lanes: Vec<LaneInfo>,
    /// The estimate presets for the triage sheet.
    pub estimate_presets: Vec<EstimatePreset>,
    /// Shown when the inbox is empty.
    pub empty_message: Option<String>,
}

/// One estimate preset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EstimatePreset {
    /// The minutes to send.
    pub minutes: u32,
    /// `15 min`, `1 h`.
    pub label: String,
}

/// The library.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryView {
    /// The items, lane by lane.
    pub items: Vec<ItemRow>,
    /// `12 items`, or null while empty.
    pub count_line: Option<String>,
    /// Shown when nothing matches.
    pub empty_message: Option<String>,
}

/// One label and value on an item's detail form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MetadataLine {
    /// The label.
    pub label: String,
    /// The value.
    pub value: String,
    /// A lane value's colour slot.
    pub colour: Option<u8>,
}

/// What the detail screen may offer for this item right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)] // Independent switches the screen draws as-is.
pub struct DetailActions {
    /// Open the stored text in the reader (an article that is queued or reading).
    pub open_reader: bool,
    /// Open the link in the browser.
    pub open_original: bool,
    /// Mark done.
    pub complete: bool,
    /// Snooze.
    pub snooze: bool,
    /// File from the inbox.
    pub triage: bool,
    /// Bring back to the inbox.
    pub back_to_inbox: bool,
    /// Move to another lane.
    pub move_to_lane: bool,
    /// Edit the notes.
    pub edit_notes: bool,
    /// Edit where it stopped (video, paper, podcast).
    pub edit_position: bool,
    /// Edit the page count (book).
    pub edit_pages: bool,
    /// Edit the progress percent (course).
    pub edit_course_progress: bool,
    /// Mark watched, read or listened (video, paper, podcast).
    pub mark_consumed: bool,
    /// `Mark watched`, `Mark listened` or `Mark read`.
    pub mark_consumed_label: String,
    /// Retry the extraction (an inbox item that failed or is retrying).
    pub retry_extraction: bool,
}

/// Everything the item detail form draws.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemDetail {
    /// The item as a row.
    #[serde(flatten)]
    pub row: ItemRow,
    /// `Video · 20 min`.
    pub meta_line: String,
    /// The byline.
    pub byline: Option<String>,
    /// The site.
    pub site: Option<String>,
    /// The notes.
    pub notes: Option<String>,
    /// A book's page count.
    pub total_pages: Option<u32>,
    /// A book's current page.
    pub page: Option<u32>,
    /// When it was added (RFC 3339).
    pub added_at: String,
    /// Lane, status, estimate and progress, worded for the form.
    pub metadata: Vec<MetadataLine>,
    /// What the screen may offer.
    pub actions: DetailActions,
    /// `42% read · total 300 pages` for a book, `40% complete` for a course.
    pub progress_caption: Option<String>,
}

/// The reader's text settings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderSettings {
    /// `s`, `m` or `l`.
    pub font_size: ReaderFontSize,
    /// The body size in points the Mac uses for this step.
    pub font_points: f32,
    /// `narrow`, `medium` or `wide`.
    pub line_width: ReaderLineWidth,
    /// The column width in points the Mac uses for this step.
    pub column_points: f32,
    /// The line height as a multiple of the body size.
    pub line_height_factor: f32,
}

/// An opened article.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderView {
    /// The item id.
    pub id: String,
    /// The title.
    pub title: String,
    /// `Article · 12 min · 40% read`.
    pub meta_line: String,
    /// The lane name.
    pub lane: Option<String>,
    /// The lane's colour slot.
    pub lane_colour: Option<u8>,
    /// The link, for Open original.
    pub url: Option<String>,
    /// The item's state after opening: `reading`.
    pub state: ItemState,
    /// The saved position, 0.0 to 1.0, to scroll back to.
    pub restore_fraction: f64,
    /// Whether the store had text for the article.
    pub has_content: bool,
    /// The document: blocks as `{"type": "paragraph", "children": [...]}` and so on.
    pub blocks: Arc<[Block]>,
    /// `Extracting…`-style words when there is no text yet; null when there is.
    pub empty_message: Option<String>,
    /// `End of article`, after the last block; null without text.
    pub end_line: Option<String>,
    /// The reader's text settings.
    pub settings: ReaderSettings,
}

/// A piece of a search snippet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetPart {
    /// The text.
    pub text: String,
    /// Whether it matched the query.
    pub hit: bool,
}

/// One search result.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    /// The item id.
    pub id: String,
    /// The title.
    pub title: String,
    /// The kind.
    pub medium: Medium,
    /// `Article`, `Paper` and so on.
    pub kind: String,
    /// The item's state.
    pub state: ItemState,
    /// `Queued`, `In progress`, `Done`, `Inbox` or `Archived`.
    pub state_label: String,
    /// The lane name.
    pub lane: Option<String>,
    /// The lane id.
    pub lane_id: Option<String>,
    /// The lane's colour slot.
    pub lane_colour: Option<u8>,
    /// The estimate in minutes.
    pub est_minutes: Option<u32>,
    /// `15 min` or an em dash.
    pub length: String,
    /// Whether the reader can open it (an article that is queued or reading).
    pub can_read: bool,
    /// The text around the match, split so matches can be highlighted.
    pub snippet: Vec<SnippetPart>,
    /// The same text with `[` and `]` around matches.
    pub snippet_plain: String,
    /// Relevance; higher is better.
    pub score: f64,
}

/// Search results.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchView {
    /// The query that ran.
    pub query: String,
    /// Live items first, then finished ones, each by relevance.
    pub results: Vec<SearchResult>,
}

/// A kind the Add sheet offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KindOption {
    /// The medium to send.
    pub medium: Medium,
    /// `Article`, `Paper` and so on.
    pub label: String,
    /// Whether a link is required.
    pub needs_link: bool,
}

/// One place and the kinds that suit it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlacePolicyView {
    /// The place.
    pub place: PlaceArg,
    /// `Desk`, `Phone` or `Bed`.
    pub label: String,
    /// The kinds the bench ranks at this place.
    pub kinds: Vec<Medium>,
}

/// One reader option.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReaderOption {
    /// The value to send: `s`/`m`/`l` or `narrow`/`medium`/`wide`.
    pub value: String,
    /// The control label: `S`, `Narrow` and so on.
    pub label: String,
}

/// One named snooze.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SnoozeOption {
    /// The preset to send.
    pub preset: crate::protocol::SnoozePreset,
    /// `Later today`, `Tomorrow`, `Next week`.
    pub label: String,
}

/// Settings and the option lists the screens offer.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    /// Which kinds each place suits.
    pub places: Vec<PlacePolicyView>,
    /// The kinds, in menu order.
    pub kinds: Vec<KindOption>,
    /// The reader's text settings.
    pub reader: ReaderSettings,
    /// The text size steps.
    pub font_options: Vec<ReaderOption>,
    /// The column width steps.
    pub width_options: Vec<ReaderOption>,
    /// The estimate presets.
    pub estimate_presets: Vec<EstimatePreset>,
    /// The snooze presets.
    pub snooze_options: Vec<SnoozeOption>,
    /// The lane colour slots, 0 to 7.
    pub lane_colour_slots: Vec<u8>,
    /// The widget's default time budget.
    pub default_minutes: u32,
    /// The choices for it: 5, 15, 30 and 60 minutes.
    pub default_minutes_options: Vec<EstimatePreset>,
    /// Whether captures file themselves into the last used lane.
    pub auto_file_captures: bool,
}

/// One row on the widget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetRow {
    /// The item id.
    pub id: String,
    /// The title.
    pub title: String,
    /// `Article`, `Paper` and so on.
    pub kind: String,
    /// The kind.
    pub medium: Medium,
    /// The lane name.
    pub lane: Option<String>,
    /// The lane's colour slot.
    pub lane_colour: Option<u8>,
    /// `15 min` or an em dash.
    pub length: String,
    /// The estimate in minutes.
    pub est_minutes: Option<u32>,
    /// `40%`, once progress rounds above zero.
    pub progress_label: Option<String>,
    /// `Now`, `Fits` or `Later`.
    pub status_label: String,
    /// `lestuds://item/<id>`.
    pub deep_link: String,
}

/// The contents of `widget.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetFile {
    /// Always 1.
    pub version: u32,
    /// When the file was written (RFC 3339).
    pub updated_at: String,
    /// The place the rows were ranked for: always `phone`.
    pub place: PlaceArg,
    /// The time budget the rows were ranked for.
    pub minutes: u32,
    /// `15 minutes on the phone`.
    pub sentence: String,
    /// Up to five ranked rows; the first is what is next.
    pub rows: Vec<WidgetRow>,
    /// How many items wait in the inbox.
    pub inbox_count: usize,
    /// Shown when `rows` is empty.
    pub empty_message: String,
}
