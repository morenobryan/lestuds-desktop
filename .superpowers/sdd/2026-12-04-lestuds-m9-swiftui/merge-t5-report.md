# Merge m9-t5 into m9-swiftui

## Conflicts
None. `git merge --no-ff m9-t5` applied cleanly (merge 5b08226). Task 5's `view/*` and `view_state.rs` do not overlap Task 2/3's edits to mod.rs, flow_items.rs, flow_reader.rs or command.rs, so every field and use from both sides is kept.

## Wiring
- `view/reader.rs::reader_restore()` now reads Task 3's `AppState::restore()` and returns `RestoreView { token, fraction }`. It returns it only when `controller.reader_id()` equals the restore's item, so a stale restore for another item never shows. Every path that sets `restore = None` (close commit, palette detail, complete-closes-reader) drops it from the view automatically, because the view reads the field directly.
- Audit of other ViewState fields. All were already live:
  - Focus is derived from the controller and the settings UI state.
  - Text fields go through `TextEcho::value` with `record_sent` on SetText (url, detail, search).
  - Palette state is read from the controller.
  - Reader typography is read from the controller after the save chain.
- Not wired, and not mine: Settings `Port` / section-command `SetText` is not handled by the merged flows (the Settings flow is not on this branch). Not touched.

## Tests
- `reader_restore_follows_the_open_flow`:
  - RED: "restore after open" panicked, because the stub returned None.
  - GREEN after the wiring.
  - Opens through the real flow (OpenItem, then settle), so the token appears and its JSON `reader.restore.token` matches.
  - CloseReader clears it.
  - Reopening gives a different token.
  - Setting `restore = None` hides it.
- `reader_view_carries_blocks_typography_and_restore`: the `restore.is_none()` assertion now says a direct controller open records none (this is not the flow).
- `live_flows_reach_the_view_state` (passed on first run, a regression guard):
  - BeginEdit Url sets focus to Url.
  - SetText echoes without bumping the revision.
  - SetReaderFont and SetReaderWidth followed by settle reach reader font_points, column_width and the active option.

## Gate
- `cargo fmt --all --check`: ok.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean.
- `cargo test -p lestuds-desktop -p lestuds-ffi`: all green (lib 67 tests, integration suites all ok).
- `cargo build -p lestuds-desktop` (GPUI bin): builds.
- The cli integration tests were not run, per instructions.
