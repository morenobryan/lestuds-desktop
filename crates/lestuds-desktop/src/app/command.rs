//! The intents the front end sends across the ABI.
//!
//! Every type here is a plain serde mirror so no core type has to learn about JSON.
//! A payload that does not parse is dropped by the runtime, never partially applied.

use lestuds_core::{ItemId, Medium, Place, SectionId};
use lestuds_store::config::{ReaderFontSize, ReaderLineWidth};
use lestuds_store::{MoveDirection, RunKind, SuggestionId, VerdictId};
use serde::{Deserialize, Serialize};

use crate::controller::{DetailField, KeyModifiers, ReviewTab};
use crate::library::LibraryStatus;
use crate::settings::CommandField;

/// Modifier keys held with a key press.
// Four independent flags is the wire shape and mirrors `KeyModifiers`.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Modifiers {
    /// Command (⌘).
    #[serde(default)]
    pub command: bool,
    /// Control.
    #[serde(default)]
    pub control: bool,
    /// Option.
    #[serde(default)]
    pub alt: bool,
    /// Shift.
    #[serde(default)]
    pub shift: bool,
}

impl From<Modifiers> for KeyModifiers {
    fn from(value: Modifiers) -> Self {
        Self {
            command: value.command,
            control: value.control,
            alt: value.alt,
            shift: value.shift,
        }
    }
}

/// One key press, named the way GPUI named it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyInput {
    /// `key_char`, else the key name (`escape`, `enter`, `up`, ...).
    pub key: String,
    /// Held modifiers.
    #[serde(default)]
    pub modifiers: Modifiers,
    /// Whether the system is auto-repeating the key.
    #[serde(default)]
    pub repeat: bool,
}

/// A refresh or audit command, in the wire spelling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommandKind {
    /// Find new material.
    Refresh,
    /// Check freshness.
    Audit,
}

impl From<CommandKind> for RunKind {
    fn from(value: CommandKind) -> Self {
        match value {
            CommandKind::Refresh => Self::Refresh,
            CommandKind::Audit => Self::Audit,
        }
    }
}

impl From<RunKind> for CommandKind {
    fn from(value: RunKind) -> Self {
        match value {
            RunKind::Refresh => Self::Refresh,
            RunKind::Audit => Self::Audit,
        }
    }
}

/// One editable field on a non-article detail screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DetailFieldId {
    /// A manual position hint.
    PositionHint,
    /// A book's current page.
    Page,
    /// A book's total pages.
    TotalPages,
    /// A project's notes.
    Notes,
    /// The estimate, on every kind.
    Estimate,
    /// A course's progress, in percent.
    Progress,
}

impl From<DetailFieldId> for DetailField {
    fn from(value: DetailFieldId) -> Self {
        match value {
            DetailFieldId::PositionHint => Self::PositionHint,
            DetailFieldId::Page => Self::Page,
            DetailFieldId::TotalPages => Self::TotalPages,
            DetailFieldId::Notes => Self::Notes,
            DetailFieldId::Estimate => Self::Estimate,
            DetailFieldId::Progress => Self::Progress,
        }
    }
}

impl From<DetailField> for DetailFieldId {
    fn from(value: DetailField) -> Self {
        match value {
            DetailField::PositionHint => Self::PositionHint,
            DetailField::Page => Self::Page,
            DetailField::TotalPages => Self::TotalPages,
            DetailField::Notes => Self::Notes,
            DetailField::Estimate => Self::Estimate,
            DetailField::Progress => Self::Progress,
        }
    }
}

/// One text field of the Add sheet, in focus order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AddFieldId {
    /// The link; first, and focused when the sheet opens.
    Link,
    /// The title.
    Title,
    /// The description, saved as the item's notes.
    Description,
    /// The length in minutes.
    Length,
}

/// A native text field the front end owns while it is focused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum FieldId {
    /// One field of the Add sheet.
    Add {
        /// Which field.
        field: AddFieldId,
    },
    /// The estimate sheet's single field.
    Estimate,
    /// The ⌘K palette query.
    Search,
    /// The Settings port field.
    Port,
    /// One section command editor.
    Command {
        /// The section the command belongs to.
        section: SectionId,
        /// Refresh or audit.
        kind: CommandKind,
    },
    /// One detail field.
    Detail {
        /// Which field.
        field: DetailFieldId,
    },
    /// The Inbox lane picker's new-lane name.
    NewLane,
    /// Settings: the name of a lane to create.
    NewLaneSetting,
    /// Settings: one lane's name while it is being renamed.
    LaneName {
        /// The lane being renamed.
        section: SectionId,
    },
}

impl FieldId {
    /// The settings editor's name for a command field.
    #[must_use]
    pub fn command_field(self) -> Option<CommandField> {
        match self {
            Self::Command { section, kind } => Some(CommandField {
                section,
                kind: kind.into(),
            }),
            _ => None,
        }
    }
}

/// A screen the nav tabs and ⌘, can open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NavTarget {
    /// The bench.
    Bench,
    /// The inbox.
    Inbox,
    /// The library.
    Library,
    /// The review queue.
    Review,
    /// Settings.
    Settings,
}

/// Which way a bench row moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    /// Towards the lane head.
    Up,
    /// Towards the end of its estimate group.
    Down,
}

impl From<Direction> for MoveDirection {
    fn from(value: Direction) -> Self {
        match value {
            Direction::Up => Self::Up,
            Direction::Down => Self::Down,
        }
    }
}

/// Where the user is reading from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaceChoice {
    /// At a desk.
    Desk,
    /// On a phone.
    Phone,
    /// In bed.
    Bed,
}

impl From<PlaceChoice> for Place {
    fn from(value: PlaceChoice) -> Self {
        match value {
            PlaceChoice::Desk => Self::Desk,
            PlaceChoice::Phone => Self::Phone,
            PlaceChoice::Bed => Self::Bed,
        }
    }
}

/// A review row a decision applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ReviewTarget {
    /// A pending refresh suggestion.
    Suggestion(SuggestionId),
    /// A pending audit verdict.
    Verdict(VerdictId),
}

/// Which banner a dismiss applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BannerKind {
    /// The API status line; it cannot be dismissed.
    Api,
    /// The latest error.
    Error,
    /// The latest confirmation or hint.
    Notice,
}

/// Everything the front end can ask for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Command {
    /// A key the controller routes.
    Key(KeyInput),
    /// Pasted text outside a native field.
    Paste { text: String },
    /// Open a nav tab or Settings.
    Navigate { view: NavTarget },
    /// Toggle the ⌘K palette.
    ToggleSearch,
    /// Open or close the keyboard shortcut sheet.
    ToggleShortcuts,
    /// Hide the Bench's one-time explainer and remember that it was read.
    DismissBenchGuide,
    /// Show the Bench explainer again (the Help menu), on the Bench.
    ShowBenchGuide,
    /// A native field gained focus.
    BeginEdit { field: FieldId },
    /// A native field lost focus.
    EndEdit { field: FieldId },
    /// A native field's text changed.
    SetText { field: FieldId, text: String },
    /// Return in a native field.
    Submit { field: FieldId },
    /// Escape in a native field.
    CancelEdit { field: FieldId },
    /// Select a bench row.
    SelectBench { id: ItemId },
    /// Open a bench or inbox item.
    OpenItem { id: ItemId },
    /// Complete an item.
    CompleteItem { id: ItemId },
    /// Snooze an item.
    SnoozeItem { id: ItemId },
    /// Reorder an item within its group.
    MoveItem { id: ItemId, direction: Direction },
    /// Move a queued or reading item to another lane (right-click on its lane).
    SetItemLane { id: ItemId, section: SectionId },
    /// Change an item's kind (right-click on its kind).
    SetItemMedium { id: ItemId, medium: Medium },
    /// Set an item's estimate to a preset, or clear it (right-click on its length).
    SetItemEstimate { id: ItemId, minutes: Option<u32> },
    /// Open the estimate sheet for an item (right-click, Edit estimate…).
    OpenEstimate { id: ItemId },
    /// Close the estimate sheet without saving.
    CloseEstimate,
    /// Save the estimate sheet.
    SubmitEstimate,
    /// Set the moment's minutes; `None` means 60+.
    SetMinutes { minutes: Option<u32> },
    /// Set the moment's place.
    SetPlace { place: PlaceChoice },
    /// Filter to one lane or all.
    SetLane { section: Option<SectionId> },
    /// Step the lane filter.
    CycleLane,
    /// Toggle the selected item's lane focus.
    ToggleFocus,
    /// Open the Add sheet (the Add button, `a`, ⌘N).
    OpenAdd,
    /// Close the Add sheet without saving.
    CloseAdd,
    /// Choose the Add sheet's kind.
    SetAddKind { medium: Medium },
    /// Choose the Add sheet's lane; `None` is the Inbox.
    SetAddLane { section: Option<SectionId> },
    /// Save the Add sheet.
    SubmitAdd,
    /// Run an extraction pass.
    Extract,
    /// Refresh the bench.
    Refresh,
    /// Select an inbox row.
    SelectInbox { id: ItemId },
    /// Select a library row.
    SelectLibrary { id: ItemId },
    /// Open a library item: an article in the reader, anything else on its item screen.
    OpenLibraryItem { id: ItemId },
    /// Choose which states the library lists.
    SetLibraryStatus { status: LibraryStatus },
    /// Filter the library to one lane, or `None` for all.
    SetLibraryLane { section: Option<SectionId> },
    /// Toggle an inbox row in the batch.
    ToggleBatch { id: ItemId },
    /// Triage one item into a named lane.
    TriageItem { id: ItemId, section: String },
    /// Triage the batch into a named lane.
    TriageBatch { section: String },
    /// Open the lane picker for the batch (the `t` key).
    OpenLanePicker,
    /// Empty the triage batch.
    ClearBatch,
    /// Dismiss the lane picker.
    CloseLanePicker,
    /// Leave the reader.
    CloseReader,
    /// Complete the open reader or detail item.
    CompleteOpen,
    /// Delete an item: the first request arms the confirmation, a second for the
    /// same item deletes it.
    DeleteItem { id: ItemId },
    /// Close a banner.
    DismissBanner { kind: BannerKind },
    /// Revert the most recent Done or Snooze.
    Undo,
    /// Retry extraction for one inbox row.
    RetryExtraction { id: ItemId },
    /// Open one inbox row's link in the default browser.
    OpenInboxLink { id: ItemId },
    /// Pick a reader font size.
    SetReaderFont { size: ReaderFontSize },
    /// Pick a reader line width.
    SetReaderWidth { width: ReaderLineWidth },
    /// The reader scrolled.
    ReaderScrolled { fraction: f64 },
    /// A link was clicked.
    OpenLink { url: String },
    /// Leave the detail screen.
    DetailBack,
    /// Open the detail item's URL externally.
    DetailOpenExternal,
    /// Mark the detail item consumed.
    DetailMarkConsumed,
    /// Save the active detail field.
    DetailSave,
    /// Switch review tab.
    ReviewTab { tab: ReviewTab },
    /// Filter the review queue by lane.
    ReviewSection { section: Option<SectionId> },
    /// Start a refresh or audit run.
    ReviewTrigger { kind: CommandKind },
    /// Accept a review row.
    ReviewAccept { target: ReviewTarget },
    /// Reject a review row.
    ReviewReject { target: ReviewTarget },
    /// Select a review row.
    SelectReview { target: ReviewTarget },
    /// Select a palette result.
    SearchSelect { id: ItemId },
    /// Open the selected palette result.
    SearchOpen,
    /// Complete the selected palette result.
    SearchDone,
    /// Close the palette.
    SearchClose,
    /// Ask to rotate the token.
    RequestRotate,
    /// Back out of rotating.
    CancelRotate,
    /// Confirm rotating.
    ConfirmRotate,
    /// Copy the token.
    CopyToken,
    /// Remove a paired origin.
    RemoveOrigin { origin: String },
    /// Toggle auto-file.
    ToggleAutoFile,
    /// Toggle calendar awareness.
    ToggleCalendar,
    /// Toggle a lane's focus flag.
    ToggleSectionFocus { section: SectionId },
    /// Settings: create an empty lane at the end.
    CreateLane { name: String },
    /// Settings: rename a lane.
    RenameLane { section: SectionId, name: String },
    /// Settings: choose a lane's colour (an index into the eight), or `None` for automatic.
    SetLaneColour {
        section: SectionId,
        colour: Option<u8>,
    },
    /// Settings: move a lane one place up or down.
    MoveLane {
        section: SectionId,
        direction: Direction,
    },
    /// Settings: remove a lane. The first request arms the confirmation, a second
    /// for the same lane removes it.
    RemoveLane { section: SectionId },
    /// Save a section command.
    SaveCommand { field: FieldId },
    /// Clear a section command.
    ClearCommand { field: FieldId },
    /// Take a backup now.
    BackupNow,
    /// Approve the pairing prompt.
    PairingAllow,
    /// Deny the pairing prompt.
    PairingDeny,
    /// The window became active.
    WindowActivated,
    /// The window or app is closing.
    WindowClosing,
}
