# Merge report: m9-t7 into m9-swiftui

Status: DONE. Merge commit (no conflicts at the git level) plus one integration commit.

## Conflicts
- Git: none (`git merge --no-ff m9-t7` was clean).
- Semantic: `crates/lestuds-desktop/src/theme.rs` had two `pub mod layout` (Task 5's with breakpoints/fns/tests, Task 7's consts only). Removed Task 7's duplicate; Task 5's module has the same three consts, so `theme_swift.rs` is unchanged.
- `tests/swift_generated.rs` used placeholder `Pending` and a `CaptureStrip` without `placeholder`; its ViewState fixtures moved (below).

## Fixtures regenerated from the real ViewState
- The fixture writer is now `view_state_fixtures_are_current` in `src/app/view/tests.rs` (in-crate, so it reuses the real-builder harness and the library scenario of `every_screen_serialises_without_snake_case_keys`, refactored into a shared `scenario()`). Bless: `LESTUDS_BLESS=1 cargo test -p lestuds-desktop --lib view_state_fixtures`. The `Theme.swift` check stays in tests/swift_generated.rs.
- Fixtures: bench inbox reader detail review review-verdicts settings settings-loading palette pairing closed fatal (12).
- Determinism: random UUIDs are rewritten to counter UUIDs in first-appearance order; port -> 8765, token tail -> abcd, Priority values -> 0.00 (a global counter shared by parallel tests). Verified stable across 4 full runs.
- Not covered by a fixture: banners (no flow produces one in the scenario); a Swift inline-JSON test covers `BannerState`.

## Swift models added
`Sources/LestudsKit/Model/ScreenStates.swift` (one place to grow): Medium, SegmentState, Bench/Inbox/Reader/Detail/Review/Settings/Palette/Pairing State and all their sub-types (all `State`-suffixed, F7), flat `BlockState`/`InlineState` (`{type, children,...}`), `SettingsState` {loading, body} decoding the flattened body only when `connection` is present and encoding flat. `ViewState` now uses them; `CaptureStripState` gained `placeholder`; `Pending` removed. Segment value stays a String ("" = 60+/all lanes). Ids are Uid typealiases. `FieldId.isCommand` helper added.
Tests: DecodingTests rewritten against real shapes (bench hero openLabel, reader block shape, settings port revision, loading-only settings, flat round trip, review tabs, palette phase, pairing, every block/inline kind round trip).

## All-commands fixture
- Rust: `Command` and its payload enums (Modifiers, KeyInput, NavTarget, Direction, PlaceChoice, ReviewTarget) now derive `Serialize`. tests/swift_generated.rs `commands` module: 65 samples (every variant, option variants in both forms), an exhaustive wildcard-free `tag()` match (new variant = compile error), and a check that the sampled tags equal the variant names parsed from command.rs (a missing sample fails). Writes `Fixtures/commands.json`.
- Swift: `CommandFixtureTests` builds the same 65 in the same order, encodes, and compares tag and full shape against the Rust JSON, plus tag-set equality.
- Result: no tag or shape mismatches found; passed first run. No Swift change was needed.

## Link flags
`cargo rustc -p lestuds-ffi --crate-type staticlib -- --print native-static-libs` gives `-liconv -lSystem -lc -lm`, identical to Package.swift. Links fine. ld prints "built for newer macOS 27.2 than 26.0" warnings for ring/sqlite objects (harmless; MACOSX_DEPLOYMENT_TARGET=26.0 on cargo would silence it but would split the cargo cache, so not done).

## Quit measurement
Ran the real binary against a throwaway LESTUDS_HOME (config.json port 8799), then `NSRunningApplication.terminate()`: terminated in 0.087 s (was 3.27 s, the fallback). Rust already tests windowClosing -> `[Effect::Closed]` (tests/app_reader.rs); Swift has `closedCallsTheTerminationHookOnce`. Port 8765 untouched; temp files removed.

## Gate
- `cargo fmt --all --check`: clean
- `cargo clippy --workspace --all-targets -- -D warnings`: clean
- `cargo test -p lestuds-desktop -p lestuds-ffi`: all pass (lib 75, no failures)
- GPUI bin builds (`cargo build -p lestuds-desktop --bins`)
- `just swift`: Build complete; 54 tests in 9 suites passed (warnings as errors)
- lestuds-cli integration tests not run, as instructed.
