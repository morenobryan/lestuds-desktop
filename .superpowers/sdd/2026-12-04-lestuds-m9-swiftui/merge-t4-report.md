# Merge m9-t4 into m9-swiftui

## Conflicts (crates/lestuds-desktop/src/app)
- `mod.rs`: kept both module/re-export lines (`flow_items`, `flow_reader`, `flow_services`; `Restore`, `Opener`). `handle_tick`: Task 2/3's `reader_tick` arm plus Task 4's `RunPoll` -> `run_poll`. The fall-through stays `other => self.item_command(..)`; the chain is now item_command -> reader_command -> `handle_service_command` (the reader's old `_ => Output::default()` became `other => handle_service_command`). Task 4's own wildcard sits last.
- `runtime.rs`: kept Task 4's `if let Err = shutdown` stderr report and Task 3's `drop(closed)` after it. Other `shutdown` callers (`window_closing`, the fatal start path, view test Drop) adapted to the new `Result`; `window_closing` reports the flush error to stderr like runtime.
- New `opener` AppDeps field added to the other AppDeps literals (runtime test deps, view tests, tests/app_core.rs). tests/support/mod.rs merged automatically.

## Dedupes
- `BeginEdit{Port}`: removed Task 2's arm in `flow_items.rs`; Task 4's `begin_settings_edit` is the single handler.
- `PairingDeny`: `pairing_deny` now calls the existing `AppState::deny_pairing` (keys.rs) and returns `changed`. Duplicate `pairing_ui()` accessor removed from keys.rs.
- Detail flows: Task 2 and Task 4 both had `detail_save`, `detail_mark_consumed`, `detail_job`, `detail_open_external`. Kept Task 4's (injected `Opener`, same ticket rules), deleted Task 2's, made Task 4's `pub(super)` for the key path.
- Task 4's `Command::Paste` arm in the service handler was unreachable (mod.rs routes Paste to `keys::paste` first); replaced by `paste_settings_command`.

## Wiring
- keys.rs `dispatch`: wildcard replaced with explicit arms. `ReviewAccept/Reject/ConfirmDelete` -> `prepare_review_accept/reject/delete` + `review_decision_job` (as GPUI). `None`/`BeginUrlEdit` inert; the reader/palette actions are listed explicitly (handled earlier by `reader_action`). `#[allow(clippy::match_same_arms)]` with reason.
- `ToggleSectionFocus{section}` -> `focus_toggle_request` + `spawn_focus` (`toggle_section_focus` in flow_items).
- Settings paste: `keys::paste` in the Settings view routes to `paste_settings_command` (appends to the active command field, else inert; never leaks to the URL field).
- Port and command `SetText`/`Submit`: reachable now via the reader_command fall-through; echo covered end to end through the ViewState JSON.
- `DetailBack` was unhandled: now `controller.close_detail()`.
- Item 8: review.rs and settings.rs views read live controller/settings_ui/backup_ui state; no placeholders remain.

## Tests added (all through the public command/key path)
- app_services.rs: `review_keys_accept_reject_and_confirm_delete_through_the_key_path`, `command_v_in_settings_pastes_into_the_active_command_field_only`, `port_and_command_text_fields_echo_text_and_revision_end_to_end` (text + revision from the frame, submit jobs). Existing `section_command_save_no_change_and_clear` now navigates to Settings first (paste is Settings-only, as in GPUI).
- app_items.rs: `the_settings_lane_star_toggles_focus_through_the_focus_path`, `detail_pointer_commands_run_the_detail_flows` (back, save once, mark consumed, open external with injected opener and failure banner). These replace the four in-crate tests in `flow_services/tests.rs` (detail save/consumed/external, port revision), which are deleted along with the unused fixture parts.
- RED/GREEN: detail test failed on `detailBack` (view stayed Detail) until the arm was added; the settings paste test failed in the existing command test (paste went to the URL field) until the Settings test navigated. The other new tests were written alongside the wiring (merge made them pass at first run; the review-key and star paths were verified inert before the change by reading the `_ =>` arms).

## Gate
- `cargo fmt --all --check`: OK
- `cargo clippy --workspace --all-targets -- -D warnings`: clean (GPUI bin builds)
- `cargo test -p lestuds-desktop -p lestuds-ffi`: all binaries ok (71 lib, 18 app_services, 17 app_items, 149 desktop_loop, ...)
