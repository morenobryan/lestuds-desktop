//! Keyboard routing.

use super::{Controller, DetailField, View};
use lestuds_core::{Place, SectionId};
use lestuds_store::MoveDirection;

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
    /// Open the article being read in the system browser.
    OpenReaderOriginal,
    /// Mark the detail item watched/read.
    MarkDetailConsumed,
    /// Persist the active detail field.
    SaveDetailField,
}

pub(super) fn normalized_key(key: &str) -> &str {
    match key {
        "\n" | "\r" => "enter",
        "\u{7f}" => "backspace",
        other => other,
    }
}

impl Controller {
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

    pub(super) fn edit_key(&mut self, key: &str) -> KeyAction {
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

    pub(super) fn palette_key(
        &mut self,
        key: &str,
        modifiers: KeyModifiers,
        repeat: bool,
    ) -> KeyAction {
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

    pub(super) fn shift_key(&self, key: &str, repeat: bool) -> Option<KeyAction> {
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

    pub(super) fn picker_key(&mut self, key: &str, repeat: bool) -> KeyAction {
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
    pub(super) fn shortcut_key(&mut self, key: &str, repeat: bool) -> KeyAction {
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
                if repeat {
                    KeyAction::None
                } else if self.view == View::Reader && self.reader_url().is_some() {
                    KeyAction::OpenReaderOriginal
                } else if self.view == View::Detail && self.detail_url().is_some() {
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
}
