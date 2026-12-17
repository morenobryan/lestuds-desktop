//! Key and paste routing: a port of the GPUI shell's `on_key_down` and `dispatch_key`.
//!
//! Focus calls from the GPUI version have no counterpart here; the front end derives
//! focus from the view state. Keys arrive named the way GPUI named them (`KeyInput`).

use time::OffsetDateTime;

use super::command::{Command, KeyInput, NavTarget};
use super::{AppState, Output};
use crate::controller::{KeyAction, KeyModifiers, View};

/// Route one key, first dropping any armed delete confirmation: only the delete
/// key itself (⌫, or ⌘⌫ in the palette where ⌫ edits the query) keeps it armed.
pub(super) fn route_key(state: &mut AppState, input: KeyInput, now: OffsetDateTime) -> Output {
    let is_delete_key = matches!(input.key.as_str(), "backspace" | "delete")
        && if state.controller.search_palette_open() {
            input.modifiers.command
        } else {
            !input.modifiers.command
        };
    let disarmed = !is_delete_key && state.disarm_delete();
    let mut output = route_key_inner(state, input, now);
    output.changed |= disarmed;
    output
}

/// Route one key exactly as `Shell::on_key_down` did, in the same branch order.
fn route_key_inner(state: &mut AppState, input: KeyInput, now: OffsetDateTime) -> Output {
    let KeyInput {
        key,
        modifiers,
        repeat,
    } = input;
    let modifiers = KeyModifiers::from(modifiers);
    let is_escape = key.eq_ignore_ascii_case("escape");

    // An open pairing prompt swallows every key; Escape denies it.
    if state.pairing_ui.visible().is_some() {
        if is_escape {
            state.deny_pairing(now);
        }
        return Output::changed();
    }
    // The estimate sheet owns the keyboard: Escape closes it, Return saves.
    if state.estimate.is_open() {
        if is_escape {
            state.estimate.close();
        } else if key.eq_ignore_ascii_case("enter") {
            return state.estimate_command(Command::SubmitEstimate, now);
        }
        return Output::changed();
    }
    // The Add sheet owns the keyboard: Escape closes it, ⌘Return saves, other keys do nothing
    // (text goes to its native fields).
    if state.add.is_open() {
        if is_escape {
            state.add.close();
        } else if key.eq_ignore_ascii_case("enter") && modifiers.command {
            return state.add_command(Command::SubmitAdd, now);
        }
        return Output::changed();
    }
    // The shortcut sheet owns the keyboard: `?` and Escape close it, other plain keys do nothing.
    if state.shortcuts_open {
        if !modifiers.command {
            if is_escape || key == "?" {
                state.shortcuts_open = false;
            }
            return Output::changed();
        }
        state.shortcuts_open = false;
    } else if key == "?" && !modifiers.command && state.focus().is_none() {
        state.shortcuts_open = true;
        return Output::changed();
    }
    // Add anything: `a` (or `u`, as before) on the Bench and Inbox, ⌘N from anywhere.
    let plain = !modifiers.command && !modifiers.control && !modifiers.alt;
    let adds = if modifiers.command {
        !modifiers.shift && !modifiers.control && !modifiers.alt && key.eq_ignore_ascii_case("n")
    } else {
        plain
            && matches!(key.as_str(), "a" | "u")
            && matches!(state.controller.view(), View::Bench | View::Inbox)
    };
    if adds && state.focus().is_none() && !state.controller.search_palette_open() {
        return state.open_add(None);
    }
    if modifiers.command && key == "," {
        return state.navigate(NavTarget::Settings, now);
    }
    // ⌘Z is undo for Done and Snooze, but a focused text field keeps its own undo.
    if modifiers.command && !modifiers.shift && key.eq_ignore_ascii_case("z") {
        if state.focus().is_some() {
            return Output::default();
        }
        return state.undo_last(now);
    }
    if modifiers.command && key.eq_ignore_ascii_case("k") {
        state.controller.toggle_search();
        return Output::changed();
    }
    // Paste arrives as `Command::Paste` with the text; ⌘V itself does nothing here.
    if modifiers.command && key.eq_ignore_ascii_case("v") {
        return Output::default();
    }
    if state.controller.search_palette_open() {
        let action = state.controller.handle_key(&key, false, modifiers, repeat);
        // The palette's deferred reader-progress flush (as `on_key_down` did).
        let write = state.controller.take_deferred_progress_write();
        let mut output = dispatch(state, action, now);
        if let Some(write) = write {
            output.jobs.push(state.save_progress_job(write));
        }
        return output;
    }
    if state.controller.view() == View::Settings {
        let command_active = state.settings_ui.section_commands.active().is_some();
        let editing = command_active || state.settings_ui.port_editing || state.lanes_ui.editing();
        if editing && is_escape {
            state.settings_ui.cancel_edits();
            state.lanes_ui.end_edits();
        } else if !editing && is_escape {
            state.controller.set_view(View::Bench);
        }
        // Other keys while a Settings field is editing belong to the native field
        // (`SetText`/`Submit`), so they are inert here.
        return Output::changed();
    }
    let action = state.controller.handle_key(&key, false, modifiers, repeat);
    dispatch(state, action, now)
}

/// Pasted text outside a native field: the detail field, or the Add sheet with the link filled in.
pub(super) fn paste(state: &mut AppState, text: &str) -> Output {
    if state.pairing_ui.visible().is_some() || state.add.is_open() || state.estimate.is_open() {
        return Output::default();
    }
    if state.controller.search_palette_open() {
        return state.paste_search(text);
    }
    if state.controller.view() == View::Settings {
        // ⌘V on a section-command field (`settings_paste_command`).
        return state.paste_settings_command(text);
    }
    if state.controller.detail_active().is_some() {
        state.controller.append_detail_text(text);
    } else {
        return state.open_add(Some(text));
    }
    Output::changed()
}

/// Act on a [`KeyAction`] exactly as `Shell::dispatch_key` did.
pub(super) fn dispatch(state: &mut AppState, action: KeyAction, now: OffsetDateTime) -> Output {
    let action = match state.reader_action(action, now) {
        Some(mut output) => {
            output.changed = true;
            return output;
        }
        None => action,
    };
    // Explicit arms, so a new `KeyAction` fails to compile here instead of going inert.
    #[allow(
        clippy::match_same_arms,
        reason = "each inert action is named, with the reason it needs no work here"
    )]
    let mut output = match action {
        KeyAction::RefreshMoment => {
            let mut output = Output::default();
            output.jobs.push(state.refresh_job(now));
            output
        }
        KeyAction::OpenSelected => state.open_selected(now),
        KeyAction::CompleteSelected => state.complete(now),
        KeyAction::SnoozeSelected => state.snooze(now),
        KeyAction::DeleteSelected => state.delete_selected(now),
        KeyAction::MoveSelected(direction) => state.move_selected(direction, now),
        KeyAction::ToggleFocus => state.toggle_focus(now),
        KeyAction::TriageBatch(section) => state.triage_batch(section, false, now),
        KeyAction::OpenDetailExternal => state.detail_open_external(),
        KeyAction::OpenReaderOriginal => {
            let url = state.controller.reader_url().map(ToOwned::to_owned);
            url.map_or_else(Output::default, |url| state.open_link(&url))
        }
        KeyAction::MarkDetailConsumed => state.detail_mark_consumed(now),
        KeyAction::SaveDetailField => state.detail_save(now),
        KeyAction::ReviewAccept => {
            let ticket = state.controller.prepare_review_accept();
            state.review_decision_job(ticket, now)
        }
        KeyAction::ReviewReject => {
            let ticket = state.controller.prepare_review_reject();
            state.review_decision_job(ticket, now)
        }
        KeyAction::ReviewConfirmDelete => {
            let ticket = state.controller.prepare_review_delete();
            state.review_decision_job(ticket, now)
        }
        // The URL field is gone: the Add sheet replaced it, and `a`/`u` open the sheet before
        // the controller sees them.
        KeyAction::None
        | KeyAction::BeginUrlEdit
        | KeyAction::CancelUrlEdit
        | KeyAction::CaptureUrl => Output::default(),
        // Handled by `reader_action` above, which returns before this match.
        KeyAction::CloseReader
        | KeyAction::CloseReaderToInbox
        | KeyAction::CloseReaderToLibrary
        | KeyAction::OpenLibrarySelected
        | KeyAction::SearchPalette
        | KeyAction::SearchActivate
        | KeyAction::SearchComplete
        | KeyAction::ReaderFontSmaller
        | KeyAction::ReaderFontLarger
        | KeyAction::ReaderWidthNarrower
        | KeyAction::ReaderWidthWider => Output::default(),
    };
    // Every key may have edited controller state, as `cx.notify()` always followed.
    output.changed = true;
    output
}

impl AppState {
    /// Deny the visible pairing prompt. Synchronous, as in the GPUI shell.
    pub(super) fn deny_pairing(&mut self, now: OffsetDateTime) {
        // An expired request is already gone from the API: closing is all that is left.
        if self.pairing_ui.close_expired(now) {
            return;
        }
        let Some(prompt) = self.pairing_ui.deny() else {
            return;
        };
        let denied = self
            .hosted
            .pairing()
            .is_some_and(|pairing| pairing.deny(&prompt.id, now).is_ok());
        if denied {
            self.pairing_ui.finish();
        } else {
            self.pairing_ui.fail("could not deny pairing");
        }
    }
}
