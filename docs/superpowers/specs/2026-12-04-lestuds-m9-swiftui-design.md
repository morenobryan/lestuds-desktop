# Lestuds M9: SwiftUI front end replaces GPUI (design)

## Intent

Bryan asked to port the whole desktop interface to SwiftUI, building on the spike in PR #10, and to replace GPUI in the same PR.

The spike showed three things (`apps/swiftui-spike/README.md`):

- SwiftUI reproduces the Harbor look. It matches the tokens more closely than GPUI does: tracking, exact line heights, a real inner highlight, and shadow spread through an inset caster that is within about 2 levels of CSS.
- The Rust core can drive SwiftUI through a small C ABI.
- The whole 52 pt title bar can drag the window, which fixes ruling R4.

The PR stays open for Bryan's review and is not merged automatically. Bryan's ruling of 2026-12-04 overrides the AGENTS.md merge rule for this milestone.

## Goals

- `Lestuds.app` and `Lestuds Dev.app` become SwiftUI apps. They have feature parity with the GPUI app as of `main` at `7683397`, in light and dark.
- Every screen moves over:
  - Bench, including lanes, focus, reorder and batch triage
  - Inbox
  - Reader, including reader settings and progress persistence
  - Detail
  - Review, including tabs, suggestions, verdicts and run notices
  - Settings: port, token rotation, origins, section commands, calendar opt-in and backup
  - the ⌘K search palette
  - the pairing prompt
  - banners and notices
- The app still hosts what it hosts today:
  - the loopback API (`HostedApi`)
  - the extraction worker and gate
  - live change and pairing inboxes
  - the daily backup and backup probe
  - the calendar helper
  - debounced reader progress, with the final flush on close
- Keyboard behaviour is unchanged. Keys still route through the controller's `KeyAction`, so there is one implementation, and the existing controller and `desktop_loop` tests stay the authority.
- Text entry uses native SwiftUI text fields (IME, selection, undo, spellcheck). That replaces the controller's key-by-key buffers where the view only needs the final string.

## Non-goals

- No new features and no visual redesign. Harbor (M8) is the spec, and the R3 artboards stay the reference.
- No change to the store, core, API, extract, CLI, MCP or extension behaviour.
- No iOS target.
- No notarization. Bundles stay ad-hoc signed.

## Anti-goals

The port fails, even if the app "works", if any of these happen:

- Any SQLite or network work runs on the main thread. The main thread now hosts SwiftUI.
- Business logic forks into Swift. Ranking, state transitions, key routing, debounce rules or settings validation written in Swift instead of called from Rust count as a fork.
- The C ABI spreads. Only one crate may contain `unsafe`, and it must stay a thin shim.
- The look regresses against the M8 tokens or the spike's measured shadows.

## Constraints

- Rust 2021, strict Clippy, tests first, and `just gate` on every task. GPUI leaves the workspace, so the "GPUI stays at the edge" rule becomes "SwiftUI stays at the edge": `core`, `store`, `extract`, `api` and the desktop session crate have no UI dependency.
- `unsafe_code = "forbid"` stays the workspace rule. Ruling **R1** below exempts exactly one crate.
- The Swift side uses Swift 6 with strict concurrency, warnings as errors, and macOS 26 or later. macOS 26 is needed for `.lineHeight(.exact:)`, which the type scale requires.
- Bundle IDs, the app names, the data homes, the ports and the calendar helper do not change. Installing the new app replaces the old one in place.

## Approaches considered

1. **A Rust event loop with JSON over a C ABI (chosen).** The GPUI `Shell` orchestration in `main.rs` moves into a GPUI-free Rust `AppCore` running on its own thread:
   - It owns the `Controller` and `HostedApi`.
   - It receives `Command`s from Swift.
   - It runs blocking work on worker threads and gets the results back as events.
   - It owns the timers: debounces, the change poll and the backup schedule.
   - After each event that changes state, it builds a serialisable `ViewState` and pushes it to Swift through a callback.

   Swift decodes `ViewState` on the main actor and renders it. The C surface is four functions. It keeps every rule in Rust, where the tests already are. It makes the main-thread rule structural, since Swift never calls the store. It adds no new build tool.
2. **UniFFI objects.** UniFFI exposes `Controller` and the services as typed Swift objects. That gives typed bindings, but it adds a bindgen step and a large generated surface, which also needs the `unsafe` exemption. It also invites Swift to orchestrate, and orchestration is where the GPUI shell's 1,900 lines of logic live. Rejected.
3. **Swift orchestration over a fine-grained API.** This ports `main.rs`'s task logic to Swift. It forks the logic, which is an anti-goal. Rejected.

## Design

### Crates

- **`lestuds-desktop`** becomes a pure library. It loses the `gpui` dependency, `main.rs` and the view modules: `bench.rs`, `inbox.rs`, `reader.rs`, `detail_view.rs`, `review_view.rs`, `search_palette.rs`, `settings_view.rs` and `ui.rs`.
  - Kept: `controller`, `service`, `background`, `server`, `calendar`, `settings`, `review`, `backup`, `pairing_ui`, `reader_document`, `bench_layout`, `titlebar`, `theme`, and `build.rs` with the calendar helper.
  - The tests in `crates/lestuds-desktop/tests` stay green without edits, except for imports and strings changed on purpose.
  - New module **`app`**: `AppCore`, `Command`, `ViewState` and `Event`. This is the GPUI shell's behaviour without GPUI. It is tested in Rust with the same fakes `desktop_loop.rs` uses.
- **`lestuds-ffi`** (new, `staticlib`; it replaces the spike's `lestuds-swift-bridge`). It wraps `AppCore` in a C ABI:
  - `lestuds_app_start(home, channel, callback, context) -> *mut LestudsApp`
  - `lestuds_app_send(app, command_json)`
  - `lestuds_app_stop(app)`, which flushes reader progress and shuts the API down
  - `lestuds_string_free`
  - The callback receives `ViewState` JSON and must not block. Swift hops it to the main actor. The crate contains no logic.
- **The workspace** drops `gpui`. It also removes from `deny.toml` the Zed git sources and the licence exceptions that only GPUI's graph needed.

### `AppCore`

- **One thread owns all state.** A dedicated thread owns `Controller` and `HostedApi`. Its inbox carries:
  - `Command` from Swift
  - `TaskDone` from worker threads
  - `Tick` from timers
- **Blocking work** (store, extraction, calendar helper, backup, settings save) runs on short-lived worker threads or a small pool. It reuses `background.rs` and reports through the existing tickets (`ActionTicket`, `ExtractionTicket`, `ReviewTicket`, `CalendarTicket`, `Refresh`). Stale results are therefore dropped by the same rules GPUI used.
- **Timers** replace GPUI's spawned loops:
  - the change and pairing poll
  - the search debounce (`SEARCH_DEBOUNCE`)
  - the reader progress debounce (`SCROLL_DEBOUNCE`)
  - the daily backup and the backup probe
  - calendar prefill triggers
- **`ViewState`** is a render-ready snapshot, so Swift does no logic. It contains:
  - the view
  - title-bar counts
  - banners
  - Bench rows with their precomputed labels: fit, spare, coverage, status, extraction and the divider index
  - lanes
  - the moment sentence and label
  - Inbox rows and batch selection
  - the Reader document blocks, settings and restore fraction
  - Detail fields
  - Review tabs and rows
  - Settings state
  - the palette state
  - the pairing prompt
  - focus targets, such as which field is being edited

  It derives `Serialize`. Pushes are coalesced, so at most one push is pending at a time.
  The reader body is the exception to "the whole frame every time": `reader.blocks` is sent once per opened document, under a `reader.documentKey`, and is `null` in later frames with the same key; Swift keeps the last body and fills it in. The runtime (`Delivery`) tracks the delivered document, so a fresh open, or a changed document, resends it. The push envelope opens with `"coalesce"`: true only for a frame with no effects and no body, and Swift coalesces only those.
- **`Command`** derives `Deserialize`:
  - `Key { key, modifiers }`, routed through the controller's `KeyAction` exactly as `Shell::on_key_down` does
  - pointer intents that mirror the GPUI click handlers (`SelectBench`, `Open`, `Complete`, `Snooze`, `Move`, `SetMinutes`, `SetPlace`, `SetLane`, `ToggleFocus`, `Navigate`, the Settings actions, the Review decisions, the pairing allow or deny, and so on)
  - `SetText { field, text }` and `Submit { field }` for the native text fields
  - `ReaderScrolled { fraction }`
  - `Appearance`, `WindowClosing`
- Key routing, the debounces, the ticket checks and the R5 pointer additions behave exactly as in GPUI.

### Swift app (`apps/macos`, SwiftPM package `Lestuds`)

- **Shell.** An AppKit `NSApplication` with an `NSWindow`, hosting a SwiftUI root.
  - The window is set up as in the spike: a transparent full-size title bar, traffic lights at (14, 19) and re-placed on every title-bar layout, and a drag gesture on the whole 52 pt bar.
  - The window is 980×720 with a minimum size, and follows the system appearance.
  - App menu: the standard items plus ⌘, (Settings) and ⌘K. ⌘Q and window close send `WindowClosing` and wait for the final flush.
- **Store.** `AppStore` is an `@MainActor @Observable` class that holds the decoded `ViewState` and sends `Command`s.
- **Views.** One SwiftUI file per screen, mirroring the old GPUI view modules, built from the Harbor kit taken from the spike (`Theme.swift`, `Kit.swift`).
  - `Theme.swift` is generated from `lestuds-desktop/src/theme.rs` by a Rust test that writes the expected file and fails when the committed copy differs. The tokens therefore have a single source.
  - Keys go to Rust as `Command::Key` from one key handler at the root. Native text fields own their keys while focused, matching GPUI's field-editing routing.
  - The Reader is SwiftUI `Text` blocks rendered from `ReaderDocument`. Scrolling reports its fraction, and the restore fraction scrolls into place on open. Selectable text is allowed. Links open only absolute HTTP(S) targets, through `NSWorkspace`, as `external_open_url` does today.
- **Bundle and packaging.** `scripts/bundle.sh` builds:
  1. the `lestuds-ffi` staticlib in release mode for the channel
  2. the Swift package in release mode, linking that library
  3. the calendar helper, as today

  It then assembles the same bundle layout, with `CFBundleExecutable` set to `Lestuds`. Icons, `Assets.car`, the plist keys, ad-hoc signing and `just install` / `install-dev` stay the same. The fonts move into the Swift package's resources.
- **Gate and CI.** `just gate` adds `swift build` and `swift test` for `apps/macos` (warnings as errors). CI moves to a runner whose Xcode ships the macOS 26 SDK (`macos-26`) and adds the same steps.

### Rulings (to carry into the plan's ledger)

- **R1, unsafe exemption.** Only `lestuds-ffi` may use `unsafe`. Its `[lints]` table keeps the workspace Clippy groups but sets `unsafe_code = "allow"`. Every `unsafe` block has a `// SAFETY:` comment, and the crate holds no logic beyond (de)serialisation and handle lifetime.
- **R2, threading.** Swift never blocks on Rust: `send` only enqueues. The callback only copies the string and dispatches it to the main actor.
- **R3, R4 superseded.** The whole title bar drags the window.
- **R4, deployment target.** macOS 26.0 is the minimum. The plist's `LSMinimumSystemVersion` moves to 26.0.

## Left to the builder

- The exact `ViewState` and `Command` shapes, the worker pool size and the poll intervals, as long as they match today's timings.
- How to split `main.rs`'s orchestration into `app` submodules.
- Swift file layout within `apps/macos`.
- Which controller text buffers to replace with `SetText`, and which to keep with key routing. Prefer native fields, and do not change controller semantics that existing tests pin.
- Visual verification: screenshots of each screen in light and dark, compared against the GPUI build from `main` and the R3 artboards. Record the deltas in the ledger.
