# Lestuds M9: SwiftUI front end replaces GPUI (implementation plan)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `Lestuds.app` and `Lestuds Dev.app` become SwiftUI apps with feature parity with the GPUI app at `main` `7683397`, driven by a GPUI-free Rust event loop behind a four-function C ABI.

**Architecture:** The GPUI `Shell` orchestration in `crates/lestuds-desktop/src/main.rs` moves into a new `lestuds_desktop::app` module: a deterministic reducer (`AppState::handle(Event) -> Output`) plus a runtime (`AppCore`) that owns one core thread, a small worker pool and a timer thread, and pushes a render-ready `ViewState` as JSON. A new `lestuds-ffi` staticlib (the only crate allowed `unsafe`) wraps `AppCore`. A SwiftPM package in `apps/macos` renders `ViewState` with the Harbor kit from the spike and sends `Command`s back. GPUI is deleted only after every screen has reached parity.

**Tech Stack:** Rust 2021 (serde, tokio `rt`, std threads), Swift 6.4 / SwiftPM tools 6.2, SwiftUI + AppKit (`NSWindow` + `NSHostingView`), macOS 26.

**Spec:** `docs/superpowers/specs/2026-12-04-lestuds-m9-swiftui-design.md` (read it with this plan; it wins on any conflict except where a ruling below says otherwise). Reference look: the M8 tokens `docs/superpowers/specs/2026-12-02-lestuds-m8-harbor-tokens.md` and the R3 boards on https://claude.ai/artifact/15KB5Lf4bB6tD1k7tJDRQT. Spike: `apps/swiftui-spike/` (README findings, `Theme.swift`, `Kit.swift`, `App.swift`).

## Global Constraints

- Work only in the worktree `/Users/bryan/Developer/lestuds-spike-swiftui`, branch `m9-swiftui`. Never touch `/Users/bryan/Developer/lestuds` (Bryan's uncommitted work lives there).
- Rust 2021, `unsafe_code = "forbid"` workspace-wide except `lestuds-ffi` (R1). Strict Clippy (`all`/`pedantic`/`nursery`, `unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `print_stdout`, `print_stderr` denied) with `-D warnings`. Tests first.
- "SwiftUI stays at the edge": `lestuds-core`, `lestuds-store`, `lestuds-extract`, `lestuds-api` and `lestuds-desktop` have no UI dependency once Task 16 lands. `lestuds-desktop` gains no Apple-framework dependency at any point.
- No SQLite, network, process spawn or file I/O on the Swift main thread, and none on the Rust core thread except: `Controller::open` + `HostedApi::start` at startup, `PairingManager::deny` (synchronous in GPUI too), and the final `flush_reader_on_close` (R7). Everything else runs as a `Job` on the worker pool.
- No business logic in Swift: ranking, state transitions, key routing, debounce rules, labels, settings validation and URL validation all stay in Rust. Swift owns layout, colour, fonts, focus plumbing, window chrome and platform effects (clipboard, `NSWorkspace.open`).
- Existing tests in `crates/lestuds-desktop/tests/*.rs` and the controller's unit tests stay green **without edits**, except imports and deliberately changed strings; add new tests in new files.
- Controller changes are additive only (new methods); no existing method changes semantics.
- Swift 6 language mode (complete strict concurrency), warnings as errors, platform `.macOS(.v26)`, swift-tools-version 6.2. `.lineHeight(.exact(points:))` needs macOS 26.
- Bundle IDs (`dev.lestuds.Lestuds`, `dev.lestuds.Lestuds.dev`), app names, data homes, ports (8765 stable, 8766 dev) and the calendar helper do not change. Ad-hoc signing, no notarization.
- **Bryan's real Lestuds app is running on port 8765 with his real library.** Every manual run (`cargo run -p lestuds-desktop`, `just app`, a bundle binary) must set `LESTUDS_HOME` to a throwaway directory whose `config.json` uses a port other than 8765/8766 (use 8799). Never run `just install` or `just install-dev`: they replace Bryan's running app. Bryan installs.
- **Known local failure:** the `lestuds-cli` integration tests (`just e2e`, `just capture-e2e`, and any CLI test that binds the default port) fail locally while the real app holds 8765. This is pre-existing and environmental; do not chase it. Locally, a task is green when every other gate step passes and the only failures are those CLI tests failing on that port; CI is the authority for the full gate. Record the observed failure list in the ledger when it happens.
- Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` (Sonnet implementers use their own model line). Do not push until Task 17.
- Screenshots and other scratch output go under `target/parity/` (gitignored). The M8 rule stands: smoke PNGs are not tracked.
- Every user-visible string in Swift comes from `ViewState` unless it is pure chrome listed in a task's parity checklist as fixed copy (and even then copy the GPUI string exactly).

## Rulings

From the design (carry verbatim into the ledger):

- **R1, unsafe exemption.** Only `lestuds-ffi` may use `unsafe`. Its `[lints]` table keeps the workspace Clippy groups but sets `unsafe_code = "allow"`. Every `unsafe` block has a `// SAFETY:` comment, and the crate holds no logic beyond (de)serialisation and handle lifetime.
- **R2, threading.** Swift never blocks on Rust: `send` only enqueues. The callback only copies the string and dispatches it to the main actor.
- **R3, R4 superseded.** The whole title bar drags the window.
- **R4, deployment target.** macOS 26.0 is the minimum. The plist's `LSMinimumSystemVersion` moves to 26.0.

Added by this plan (Opus, 2026-12-04):

- **R5, startup and channel.** `lestuds_app_start` returns immediately; the store opens on the Rust core thread, never on the main thread (the GPUI app blocked its main thread on open; that is not kept). Until the first push Swift shows the ground colour only. An open/migrate failure arrives as a `fatal` push; Swift shows an `NSAlert` with the message and exits with status 1. `home` may be NULL (resolve with `paths::resolve_home`, so `LESTUDS_HOME` still wins). The channel stays compile-time (`LESTUDS_CHANNEL`, M8 R1); the `channel` argument is the bundle's `LestudsChannel` plist value or NULL when unbundled, and a non-NULL value that differs from `Channel::current()` is a `fatal` push.
- **R6, push envelope and effects.** The callback receives `{"kind":"state","state":ViewState,"effects":[Effect]}` or `{"kind":"fatal","message":String}`. One-shot platform actions are effects, never state: `copyText{text}` (token copy), `openUrl{url}` (already validated by `external_open_url`), `closed` (final flush done). The token therefore never sits in a retained `ViewState`. Rust and Swift never log pushes or commands.
- **R7, close.** `WindowClosing` (window close button, ⌘W, ⌘Q, app termination) makes the core run `flush_reader_on_close`, shut `HostedApi` down, then push `closed`. Swift answers `applicationShouldTerminate` with `.terminateLater`, replies on `closed` or after a 3 s fallback. On `closed` it calls `lestuds_app_stop` first (which joins an already-finished thread). On the 3 s fallback it replies WITHOUT calling `lestuds_app_stop` on the main thread (amended ruling F5/R7: the process exits anyway, and `stop` would block while the core is stuck). `lestuds_app_stop` without a prior `WindowClosing` performs the same flush itself.
- **R8, keyboard plumbing.** Keys reach Rust from one `NSEvent.addLocalMonitorForEvents(matching: .keyDown)` monitor in the shell (deterministic, sees `isARepeat`), not from `.onKeyPress`. Forwarding table:
  - Always forward and swallow: ⌘K, ⌘,.
  - No text field editing (window `firstResponder` is not an `NSText`): forward and swallow every key except ⌘-combinations other than ⌘V, which pass to the system (⌘Q, ⌘W, ⌘M, ⌘H behave natively; in GPUI they were inert in `handle_key` anyway).
  - A native field is editing: forward and swallow only Escape; Up/Down when the focused field is the palette search; Tab/Shift-Tab when it is a detail page field; ⌘T and ⌘X when it is the palette search (GPUI palette triage/complete; Cut is unavailable there, matching GPUI). Return is the field's `onSubmit` (`Submit`). Everything else is the field's.
  - Key names match what GPUI delivered (`key_char`, else the key name): named keys `escape`, `enter`, `backspace`, `tab`, `up`, `down`, `left`, `right`, `delete`; space as `" "`; printable keys as `characters` (shift applied, e.g. `J`, `+`); when ⌘/⌃/⌥ is held, `charactersIgnoringModifiers` lowercased.
- **R9, native text fields.** URL, palette query, port, section commands and the detail position/page/total/notes fields are native SwiftUI `TextField`s. Each `ViewState` text value is `{text, revision}`; Swift owns the field's text while it is focused and adopts Rust's text only when `revision` increases. `revision` increases only when Rust's buffer differs from the last text Swift sent (a Rust-originated change: cleared after capture, digit-filtered port, restored on cancel). The existing key-by-key buffer methods stay and remain the path for keys Rust still receives. Focus follows `ViewState.focus`; when the user clicks a field, Swift sends `BeginEdit`.
- **R10, dropped `Appearance` command.** The design lists `Appearance`; nothing in Rust consumes appearance once GPUI is gone (Swift resolves the palette from `colorScheme`). It is not added (YAGNI). `WindowActivated` replaces GPUI's activation observer (calendar `Activation` trigger).
- **R11, links.** Reader links and Review "Open" links send `OpenLink{url}`; Rust validates with `external_open_url` and emits `openUrl`, or sets the refusal notice. Detail "Open externally" keeps GPUI's path exactly (Rust worker runs `open <url>` and reports `Could not open externally: …`). Review links gain validation they lacked in GPUI (they called `cx.open_url` unchecked); that is a deliberate tightening, recorded here.
- **R12, reader inline styling.** The reader renders the structured `Block`/`Inline` model (emphasis, strong, inline code, links) with `AttributedString`, instead of GPUI's flattened text with `(href)` suffixes. This is fidelity to the R3 reader board (an M8 recorded deviation), not a new feature. Images stay `[image: alt]` placeholders.
- **R13, layout constants have one source.** Breakpoints (`READER_SIDE_COLUMNS_MIN = 1000`, `DETAIL_SIDE_COLUMN_MIN = 900`), title-bar numbers (`BAR_HEIGHT`, `TRAFFIC_LIGHT_X/Y`, the leading insets) and the reader line-height factor `1.62` live in Rust and are emitted into the generated `Theme.swift`. `TypeStyle` gains `tracking_em` with the token values (Display −0.02, Heading −0.01, Caps +0.08, others 0).
- **R14, fonts.** The nine `.ttf` files and both OFL texts move to `apps/macos/Sources/LestudsKit/Resources/Fonts/` in Task 7 (copied) and leave `crates/lestuds-desktop/assets/fonts` in Task 16 together with `theme::FONT_FILES` (GPUI-only). The "bundled fonts are TrueType" check moves to a Swift test that registers each file and resolves the nine PostScript names.
- **R15, deny cleanup timing.** `deny.toml`'s Zed git sources and GPUI-only licence exceptions are removed in Task 16 (GPUI removal), not with packaging, because `cargo deny` fails while GPUI is still in the graph.
- **R16, PR.** Per the design (Bryan's ruling of 2026-12-04, overriding AGENTS.md for this milestone) the M9 PR is opened at the end and **not merged**.
- **R17, async in workers.** `SettingsService` and `background::triage_many` are async; each worker thread owns a tokio current-thread runtime (`tokio` gains the `rt` feature in `lestuds-desktop`) and `block_on`s the job. Pool size is fixed at `WORKERS = 4`.

## Review Focus

1. **Typing while Rust pushes.** A push that lands mid-typing (IME marked text, caret mid-string, autocorrect) must not reset the field or move the caret. Pinned by Task 1's `text_revision_only_moves_on_rust_changes` and Task 7's `TextFieldModelTests`.
2. **Quit with work in flight.** ⌘Q during a pending progress write or a slow extraction must still persist the newest reader fraction and terminate within the fallback. Pinned by Task 3's `window_closing_flushes_the_newest_fraction_with_a_write_in_flight` and Task 6's `stop_without_window_closing_flushes`.
3. **Startup failures.** An unopenable store is a fatal alert; an occupied port is only a banner and the app works. Pinned by Task 1's `occupied_port_is_a_banner_not_a_failure` and Task 6's `unopenable_home_pushes_fatal`.
4. **Double clicks and stale ids.** Two clicks on Done/Open/Triage must write once; a click on a row a concurrent API change already removed must be a no-op, not a panic. Pinned by Task 2's `double_click_done_writes_once` and `pointer_on_a_vanished_id_is_inert`.
5. **Malformed commands across the ABI.** Garbage, unknown `type`, or invalid UUIDs in command JSON are dropped without panicking or unwinding through C. Pinned by Task 1's `unknown_command_json_is_dropped` and Task 6's `garbage_json_and_null_pointers_do_not_unwind`.

---

## File map

Rust, `crates/lestuds-desktop/src/app/` (new; `pub mod app;` in `lib.rs`):

| File | Responsibility |
|---|---|
| `mod.rs` | `AppDeps`, `AppState` (owns `Controller`, `HostedApi`, inboxes, `SettingsUi`, `BackupState`, `PairingUi`, calendar flags, restore/scroll bookkeeping), `Output`, `Timer`, `open`, `handle`, `shutdown`, re-exports |
| `command.rs` | `Command`, `FieldId`, `KeyInput` (serde `Deserialize`, `tag = "type"`, camelCase) |
| `event.rs` | `Event`, `Tick`, `Done` |
| `job.rs` | `Job { label: JobLabel, run: Box<dyn FnOnce() -> Done + Send> }` |
| `keys.rs` | port of `Shell::on_key_down` + `dispatch_key` |
| `flow_items.rs` | capture, extract, open, detail, complete, snooze, move, focus, triage, batch triage, paste |
| `flow_reader.rs` | close/exit reader, progress debounce and flush chain, restore token, typography persist chain, palette search/activate/complete |
| `flow_services.rs` | settings, section commands, copy token, review decisions/trigger/run poll, backup (daily, probe, manual, refresh), calendar (prefill, toggle), pairing, change poll, links |
| `text.rs` | per-field echo bookkeeping for R9 |
| `view_state.rs` | `ViewState`, `Push`, `Effect` and their builders' entry (`AppState::view_state`) |
| `view/{chrome,bench,inbox,reader,detail,review,settings,palette}.rs` | render-ready per-screen structs and builders |
| `runtime.rs` | `AppCore`: core thread, worker pool, timer thread, coalesced/deduped push sink |

Also: `src/theme_swift.rs` (generator for `Theme.swift`), `src/theme.rs` (`tracking_em`, `layout` consts), `crates/lestuds-ffi/` (new), `apps/macos/` (new), `scripts/bundle.sh`, `scripts/parity-home.sh` (new), `justfile`, `.github/workflows/ci.yml`, `deny.toml`, `Cargo.toml`, `AGENTS.md`, `README.md`.

Swift, `apps/macos/` (SwiftPM package `Lestuds`):

| Path | Responsibility |
|---|---|
| `Package.swift` | targets `CLestuds` (header only), `LestudsKit` (library: everything below except `main`), `Lestuds` (executable), `LestudsKitTests` |
| `Sources/CLestuds/include/lestuds.h`, `shim.c` | the four C declarations |
| `Sources/LestudsKit/Theme.swift` | **generated** tokens (do not edit) |
| `Sources/LestudsKit/ThemeSupport.swift` | `Color(hex:)`, `.ty()`, palette environment, `Fonts.register() -> Int` |
| `Sources/LestudsKit/Kit.swift` | Harbor kit ported from the spike (inset-caster shadows only) |
| `Sources/LestudsKit/Model/*.swift` | `Codable` mirrors of `ViewState`, `Command`, `Push`, `Effect` |
| `Sources/LestudsKit/AppStore.swift` | `@MainActor @Observable` store, latest-wins push buffer, effect handling |
| `Sources/LestudsKit/Bridge.swift` | `CoreBridge` protocol + `RustCore` over the C ABI |
| `Sources/LestudsKit/KeyMap.swift` | R8 key naming and forwarding decision, pure functions |
| `Sources/LestudsKit/Shell/*.swift` | `AppDelegate`, `WindowConfigurator`, `TitleBar`, `Banners`, `RootView`, menu |
| `Sources/LestudsKit/Screens/{Bench,CaptureStrip,Inbox,Reader,Detail,Review,Settings,Palette,Pairing}View.swift` | one file per screen |
| `Sources/Lestuds/main.swift` | entry point only |
| `Tests/LestudsKitTests/` | decoding (fixtures), `KeyMap`, `TextFieldModel`, `AppStore` coalescing, fonts |
| `Tests/LestudsKitTests/Fixtures/*.json` | **generated** by a Rust test |

## Shared interfaces (defined in Tasks 1–5, consumed everywhere)

All serde types use `#[serde(rename_all = "camelCase")]`; enums that cross the ABI use `#[serde(tag = "type", rename_all = "camelCase")]` unless noted. Ids cross as UUID strings (core ids already derive `Serialize`/`Deserialize`).

```rust
// app/mod.rs
pub struct AppDeps { pub home: PathBuf, pub calendar: Arc<dyn CalendarProvider>, pub backup_clock: Arc<dyn BackupClock> }
impl AppDeps { pub fn production(home: PathBuf) -> Self } // HelperCalendar::discover(), SystemBackupClock
pub struct Timer { pub after: std::time::Duration, pub tick: Tick }
#[derive(Default)] pub struct Output { pub jobs: Vec<Job>, pub timers: Vec<Timer>, pub effects: Vec<Effect>, pub changed: bool }
impl AppState {
    pub fn open(deps: AppDeps, now: OffsetDateTime) -> Result<(Self, Output), DesktopError>;
    pub fn handle(&mut self, event: Event, now: OffsetDateTime) -> Output;
    pub fn view_state(&mut self) -> ViewState;      // &mut: R9 revisions
    pub fn shutdown(&mut self, now: OffsetDateTime); // idempotent: flush_reader_on_close, hosted.shutdown
    pub const fn controller(&self) -> &Controller;   // tests
    pub const fn settings_ui(&self) -> &SettingsUi;  // tests
    pub const fn backup_ui(&self) -> &BackupState;   // tests
}
// app/event.rs
pub enum Event { Command(Command), Done(Done), Tick(Tick) }
pub enum Tick { ChangePoll, BackupProbe, SearchDebounce { revision: u64 }, ScrollTick { generation: u64 }, RunPoll { run_id: RunId, started: OffsetDateTime } }
pub struct Done { pub label: JobLabel, apply: Box<dyn FnOnce(&mut AppState, OffsetDateTime) -> Output + Send> }
// The worker computes the result; `apply` is the body of the GPUI `weak.update(...)` closure, run on the core thread.
// app/job.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum JobLabel { Refresh, Capture, Extract, Triage, TriageMany, SetFocus, Move, Open, OpenDetail, DetailWrite, DetailMarkConsumed, OpenExternal, Search, SearchOpen, Complete, Snooze, CloseReader, SaveProgress, Settings, SectionCommand, ReaderPersist, CopyToken, ReviewDecision, ReviewTrigger, RunPoll, CalendarPrefill, CalendarOptIn, CalendarSave, BackupDaily, BackupDue, BackupCheck, BackupNow, BackupSnapshot, PairingApprove }
pub struct Job { pub label: JobLabel, run: Box<dyn FnOnce() -> Done + Send> }
impl Job { pub fn run(self) -> Done }
// app/runtime.rs
pub type PushSink = Box<dyn Fn(String) + Send>;
pub struct AppCore { /* sender, core thread handle */ }
impl AppCore {
    pub fn start(home: Option<PathBuf>, channel: Option<String>, sink: PushSink) -> Self; // R5
    pub fn start_with(deps_factory: impl FnOnce() -> Result<AppDeps, String> + Send + 'static, sink: PushSink) -> Self; // tests
    pub fn send_json(&self, json: String); // never blocks; parse happens on the core thread
    pub fn stop(self);                     // R7
}
pub const WORKERS: usize = 4;
pub const CHANGE_POLL: Duration = 100 ms; BACKUP_PROBE: Duration = 60 s; RUN_POLL: Duration = 200 ms; RUN_POLL_DEADLINE: time::Duration = 600 s;
```

`Command` variants (Task 1 defines the enum in full; later tasks implement their handlers — an unhandled variant returns an empty `Output` until then):

`key{key, modifiers{command,control,alt,shift}, repeat}` · `paste{text}` · `navigate{view}` (bench|inbox|review|settings) · `toggleSearch` · `beginEdit{field}` · `setText{field, text}` · `submit{field}` · `cancelEdit{field}` · `selectBench{id}` · `openItem{id}` · `completeItem{id}` · `snoozeItem{id}` · `moveItem{id, direction}` · `setMinutes{minutes?}` · `setPlace{place}` · `setLane{section?}` · `cycleLane` · `toggleFocus` · `capture` · `extract` · `refresh` · `selectInbox{id}` · `toggleBatch{id}` · `triageItem{id, section}` (section name, as GPUI) · `triageBatch{section}` · `closeLanePicker` · `closeReader` · `completeOpen` (reader/detail Done) · `setReaderFont{size}` · `setReaderWidth{width}` · `readerScrolled{fraction}` · `openLink{url}` · `detailBack` · `detailOpenExternal` · `detailMarkConsumed` · `detailSave` · `reviewTab{tab}` · `reviewSection{section?}` · `reviewTrigger{kind}` · `reviewAccept{target}` · `reviewReject{target}` (target = `{suggestion: id}` or `{verdict: id}`; selects then decides, as GPUI) · `selectReview{target}` · `searchSelect{id}` · `searchOpen` · `searchDone` · `searchClose` · `requestRotate` · `cancelRotate` · `confirmRotate` · `copyToken` · `removeOrigin{origin}` · `toggleAutoFile` · `toggleCalendar` · `toggleSectionFocus{section}` · `saveCommand{field}` · `clearCommand{field}` · `backupNow` · `pairingAllow` · `pairingDeny` · `windowActivated` · `windowClosing`.

`FieldId`: `url` · `search` · `port` · `command{section, kind}` · `detail{field}` (`positionHint|page|totalPages|notes`).

`ViewState` top level (Task 5 fills every screen struct; Task 1 ships the chrome fields):

```rust
pub struct ViewState {
    pub view: View,                 // serialised lowercase
    pub window_title: String,       // Channel::current().display_name()
    pub nav: Nav,                   // { inbox_count, review_count }
    pub banners: Vec<Banner>,       // header order: api status (info), error, notice
    pub capture: Option<CaptureStrip>, // Bench/Inbox only: { url: TextValue, editing, extracting }
    pub bench: Option<BenchView>, pub inbox: Option<InboxView>, pub reader: Option<ReaderView>,
    pub detail: Option<DetailView>, pub review: Option<ReviewView>, pub settings: Option<SettingsView>,
    pub palette: Option<PaletteView>, pub pairing: Option<PairingView>,
    pub focus: Option<FieldId>,
}
pub struct TextValue { pub text: String, pub revision: u64 }
pub struct Banner { pub tone: Tone /* info|error */, pub text: String }
pub enum Push { State { state: ViewState, effects: Vec<Effect> }, Fatal { message: String } } // tag = "kind"
pub enum Effect { CopyText { text: String }, OpenUrl { url: String }, Closed }
```

## Gate rule for every task

- Rust: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace --all-features` (subject to the known local CLI failure above), `cargo deny check` (until Task 16 the GPUI exceptions stay).
- From Task 7 on: `just swift` (added in Task 7) — `cargo build -p lestuds-ffi` then `swift build` and `swift test` in `apps/macos`, warnings as errors.
- Final: `just gate`.
- Each task appends to the ledger: task status, commit hash, test counts, deviations, rulings applied, and (UI tasks) the parity deltas table.

---

### Task 1: `app` foundations — reducer, jobs, runtime, startup, change poll, chrome view state

**Goal:** a GPUI-free `AppState`/`AppCore` that opens the controller and `HostedApi` exactly as `main.rs` does, runs startup work, polls changes and pairing, refreshes, and pushes deduped `ViewState` JSON with the chrome fields.

**Files:**
- Create: `crates/lestuds-desktop/src/app/{mod,command,event,job,text,view_state,runtime}.rs`, `src/app/view/chrome.rs`
- Modify: `crates/lestuds-desktop/src/lib.rs` (`pub mod app;`), `crates/lestuds-desktop/Cargo.toml` (add `serde = { version = "1", features = ["derive"] }`, tokio features `["sync", "rt"]`), `src/controller.rs` (derive `Serialize` on `View`, `ReviewTab` with `rename_all = "lowercase"`/camelCase as needed — derive only, additive)
- Test: `crates/lestuds-desktop/tests/support/mod.rs` (harness), `tests/app_core.rs`

**Interfaces:**
- Consumes: `Controller::open`, `HostedApi::{start, change_inbox, pairing_inbox, status_message, report_*_error, extraction_gate, settings, run_trigger, shutdown}`, `Controller::{consume_change_refresh, begin_refresh, apply_refresh_generation, clear_error, report_background_error}`, `background::collect`, `PairingUi::sync`.
- Produces: everything in "Shared interfaces" except the per-screen view structs; `tests/support::Harness` used by Tasks 2–5:
  ```rust
  pub struct Harness { pub state: AppState, pub pending: VecDeque<Job>, pub timers: Vec<Timer>, pub effects: Vec<Effect>, pub now: OffsetDateTime, _dir: TempDir }
  pub fn harness() -> Harness;                       // temp home, config.port = 0, FakeCalendar(Unavailable), fixed now
  pub fn harness_with(setup: impl FnOnce(&Path)) -> Harness;
  impl Harness {
      pub fn send(&mut self, command: Command) -> Vec<JobLabel>; // handle, collect timers/effects, return job labels WITHOUT running
      pub fn send_and_settle(&mut self, command: Command);       // handle then run jobs to quiescence
      pub fn settle(&mut self);                                  // run queued jobs FIFO, feed Done back, until none
      pub fn fire(&mut self, tick: Tick);                        // deliver a timer tick, then settle
      pub fn key(&mut self, key: &str);                          // Command::Key with no modifiers
      pub fn advance(&mut self, by: time::Duration);
  }
  ```
  Copy `start_article_server`/`stop_server` from `tests/desktop_loop.rs` into `support` (do not edit `desktop_loop.rs`). Include a `FakeCalendar` implementing `CalendarProvider` with settable access and busy blocks.

- [ ] **Step 1: Write the failing tests** in `tests/app_core.rs`:
  - `open_wires_the_controller_like_the_gpui_shell`: after `harness()`, the startup `Output` contains jobs with labels `Settings` (refresh), `BackupDaily`, and (calendar disabled) no `CalendarPrefill`; timers contain `ChangePoll` after 100 ms and `BackupProbe` after 60 s; `state.controller().run_trigger().is_some()`.
  - `occupied_port_is_a_banner_not_a_failure`: bind a `TcpListener` on a free port, write it to `config.json`, `AppState::open` succeeds and `view_state().banners` contains an `info` banner whose text contains `API unavailable (port in use)`.
  - `change_poll_refreshes_only_when_due_and_rearms`: firing `ChangePoll` with nothing pending yields `changed == false`, no jobs, one new `ChangePoll` timer; after a capture through the hosted API's store (use `Store::open` on the temp home and insert an item, or POST to the bound API) and waiting for the inbox flag, `ChangePoll` yields a `Refresh` job.
  - `refresh_applies_only_the_newest_generation`: two `refresh` commands, run the second job's `Done` first then the first; the controller keeps the second snapshot (mirror `stale_refresh_generation_is_discarded`).
  - `text_revision_only_moves_on_rust_changes`: `setText{url,"htt"}` then `view_state().capture.url == {text:"htt", revision: r}`; another `setText{url,"http"}` keeps `r`; a Rust-side clear (call the URL cancel path via `key("escape")` while editing) bumps the revision to `r+1` with empty text.
  - `unknown_command_json_is_dropped`: `Command` deserialisation of `{"type":"nope"}`, `{"type":"selectBench","id":"not-a-uuid"}` and `[]` all return `Err`; `AppCore` given them via `send_json` keeps running (a later valid `navigate` produces a push).
  - `runtime_coalesces_and_dedupes_pushes`: `AppCore::start_with` a temp home and a sink that sends into an `mpsc` channel; send 200 `setText{url, …}` commands as fast as possible; the number of pushes is < 200, the last push's `capture.url.text` is the final text, and sending `navigate{bench}` while already on Bench produces no additional push.
  - `navigate_routes_like_the_nav_tabs`: `navigate{inbox}` sets `View::Inbox`; `navigate{review}` sets `View::Review` and queues `Refresh`; `navigate{settings}` queues `Settings` and `BackupSnapshot` jobs (GPUI `open_settings`). Leaving the Reader through `navigate` (the `exit_reader_async` path) is Task 3's; here the harness never has a reader open.

- [ ] **Step 2: Run them to verify they fail**
  Run: `cargo test -p lestuds-desktop --test app_core`
  Expected: compile errors (`app` module missing).

- [ ] **Step 3: Implement** the types and signatures in "Shared interfaces".
  - `AppState::open` mirrors `main.rs` lines `Controller::open` → `HostedApi::start(&home, controller.store())` → `set_extraction_gate`/`set_settings`/`set_run_trigger` → change and pairing inbox setup with `report_*_error` → `api_unavailable = hosted.status_message()` → startup jobs: settings refresh (`refresh_settings_async`), daily backup (`start_daily_backup`, including the `apply_started` claim before the job), calendar `Startup` prefill, and timers `ChangePoll`/`BackupProbe`. The backup probe and settings/backup job bodies themselves can be stubs returning their `Done` until Task 4 wires their application; the job *labels* and the `apply_started` claim are this task's.
  - `ChangePoll` handler is `start_change_poll`'s body verbatim (consume change refresh → `Refresh` job; pairing prompt sync; status message change), always re-arms, and sets `changed` only when something changed.
  - `runtime.rs`: core thread loop = block on the inbox, then drain with `try_recv` before building one `ViewState`; serialise `Push::State` with the effects gathered in the batch; skip the sink call when the JSON equals the last pushed JSON and there are no effects. Worker pool: `WORKERS` threads sharing `Arc<Mutex<mpsc::Receiver<Job>>>`, each with its own tokio current-thread runtime (R17), sending `Event::Done` back. Timer thread: a `BinaryHeap` of `(Instant, seq, Tick)` driven by `recv_timeout`. `now` passed to `handle` is `OffsetDateTime::now_utc()`.
  - `text.rs`: `TextEcho` keyed by `FieldId` implementing R9's revision rule.
  - `view/chrome.rs`: `window_title`, `nav` (`inbox().len()`, `review_total_pending_count()`), `banners` (exactly `Shell::header`'s order), `capture` for Bench/Inbox (`url_input`, `url_editing`, `extraction_running`), `focus` (palette open → `search`; Settings and `port_editing` → `port`; active command → `command`; `detail_active` → `detail`; `url_editing` → `url`; else `None`).
  - `setText{url}` uses a new additive `Controller::set_url_input(&mut self, text: &str)` (replace, dropping control characters, like `append_url_text`); `beginEdit{url}` calls `begin_url_edit`.

- [ ] **Step 4: Run the tests**
  Run: `cargo test -p lestuds-desktop --test app_core` → PASS; then the gate rule.

- [ ] **Step 5: Commit** `feat(desktop): GPUI-free app core with runtime, startup and change poll`. Ledger: task 1 done, commit, test count, pool size and poll intervals used.

### Task 2: Key routing and item flows (Bench, Inbox, capture, detail entry)

**Goal:** `Command::Key`/`Paste` route exactly like `Shell::on_key_down` + `dispatch_key`, and every Bench/Inbox/capture pointer intent runs the same ticketed job as the GPUI handler.

**Files:**
- Create: `src/app/keys.rs`, `src/app/flow_items.rs`
- Modify: `src/app/mod.rs` (dispatch), `src/controller.rs` (additive: `set_detail_input(&mut self, field: DetailField, text: &str) -> bool` — replace the field's input dropping control characters and clearing `detail.error`, false when that field is not active)
- Test: `tests/app_keys.rs`, `tests/app_items.rs`

**Interfaces:**
- Consumes: Task 1 harness; controller `handle_key`, ticket APIs (`begin_action`, `begin_item_action`, `finish_item_action`, `apply_*_commit`, `report_*`), `background::{capture, extract_and_refresh_gated, triage, triage_many, set_focus, move_item, open, detail, complete, snooze}`.
- Produces: `fn route_key(state: &mut AppState, input: KeyInput, now) -> Output` and `fn dispatch(state: &mut AppState, action: KeyAction, now) -> Output` (crate-private, used by Task 3/4 flows); `AppState` fields `restore: Option<Restore>` (`{ item: ItemId, fraction: f64, token: u64 }`) set on open commit.

- [ ] **Step 1: Write the failing tests.**
  `tests/app_keys.rs` (each mirrors a branch of `on_key_down`, in order):
  - `pairing_prompt_swallows_every_key_but_escape_denies` (fake a pending prompt through `PairingUi` via the hosted pairing manager, or a test seam `AppState::sync_pairing_for_test(&[PairPrompt])` gated `#[doc(hidden)]`): `j` does nothing; `escape` clears the prompt.
  - `command_comma_opens_settings_and_command_k_toggles_the_palette`.
  - `palette_owns_keys_and_flushes_a_deferred_progress_write` (open a reader with progress recorded, ⌘K, type, the `SaveProgress` job appears when `take_deferred_progress_write` returns one).
  - `settings_escape_cancels_edits_then_returns_to_bench`: with `port_editing`, `escape` cancels and stays on Settings; a second `escape` goes to Bench.
  - `command_v_pastes_into_detail_or_begins_url_edit`: `paste{text}` with an active detail field appends to it; otherwise begins URL edit and appends.
  - `dispatch_table_matches_the_gpui_shell`: drive one key per `KeyAction` variant reachable from the Bench (`1`→Refresh job, `u`→focus url, `enter`→Open, `x`→Complete, `s`→Snooze, `f`→SetFocus, `J`(shift)→Move, `/`→Refresh, `i`→Inbox) and assert the job label.
  - `repeat_and_modified_destructive_keys_are_inert` (`x` with `repeat: true`, ⌘S).
  `tests/app_items.rs`:
  - `capture_then_extract_follows_the_commit` (article server fixture: `setText{url}`, `submit{url}` → `Capture` job; its `Done` applies and queues `Extract`).
  - `add_button_captures_without_editing` (`capture` with a filled URL).
  - `blank_submit_cancels_the_url_edit`.
  - `double_click_done_writes_once`: two `completeItem{id}` before settling → exactly one `Complete` job.
  - `pointer_on_a_vanished_id_is_inert`: `openItem{random id}` / `completeItem{random id}` produce no job and no error banner.
  - `open_article_sets_a_restore_token_and_non_article_opens_detail`: article → `Open` job then `restore == Some({fraction, token})`; video → `OpenDetail`.
  - `move_item_and_toggle_focus_queue_like_gpui` (focus queued press re-spawns: mirror `fast_double_f_uses_the_committed_and_pending_snapshot` at the app level).
  - `triage_item_uses_the_section_name_and_remembers_the_default` and `triage_batch_from_pointer_respects_the_submit_guard` (mirror `space_multi_selects_inbox_rows_and_the_lane_picker_triages_the_batch`; stale commit queues a `Refresh`).
  - `set_minutes_place_lane_and_cycle_refresh_the_bench`; `refresh_also_triggers_a_calendar_prefill` (the Refresh button: `refresh` → `Refresh` + `CalendarPrefill` when enabled).

- [ ] **Step 2: Run to verify failure:** `cargo test -p lestuds-desktop --test app_keys --test app_items` → FAIL.

- [ ] **Step 3: Implement.** `keys.rs` is a line-by-line port of `on_key_down` (`main.rs` ~2184–2280) and `dispatch_key` (~2281–2316); GPUI focus calls become no-ops because focus is derived in `view/chrome.rs`. `flow_items.rs` ports `capture_async`, `extract_after_capture`, `extract_async`, `apply_extraction_task`, `triage_async`, `toggle_focus_async`, `spawn_focus`, `move_selected_async`, `triage_batch_async`, `open_async`, `open_detail_async`, `complete_async`, `snooze_async`, `set_*_filter`, `cycle_section_filter`, `paste_url`, each as "prepare on core thread → `Job` → `Done` applied with the same calls". Pointer intents with an id first check the id is present (bench row / inbox item), then `select_*` and run the same path as the GPUI click handler (`bench.rs`/`inbox.rs` closures). `submit{url}` runs `handle_key("enter", true, …)` and dispatches. `beginEdit/setText/submit{detail}` call `detail_begin_edit`/`set_detail_input`/`handle_key("enter", …)`.

- [ ] **Step 4: Run tests:** both files PASS; gate rule.

- [ ] **Step 5: Commit** `feat(desktop): port key routing and item flows to the app core`. Ledger entry.

### Task 3: Reader, progress, typography and palette flows

**Goal:** reader exit/flush, the scroll debounce, the progress write chain, the typography persist chain, the final close flush and all palette flows behave exactly as in the GPUI shell.

**Files:**
- Create: `src/app/flow_reader.rs`
- Modify: `src/app/mod.rs`, `src/app/keys.rs` (dispatch arms)
- Test: `tests/app_reader.rs`

**Interfaces:**
- Consumes: Task 2 `dispatch`, `restore`; controller `record_scroll`, `take_tick_write`, `confirm_progress`, `cancel_progress`, `begin_close_reader_to`, `apply_close_reader_commit`, `close_reader_for_palette(_item)`, `request_reader_persist`, `finish_reader_persist`, `set_reader_font_size`, `set_reader_line_width`, `search_*`, `prepare_search_activation`, `flush_reader_on_close`; `SCROLL_DEBOUNCE`, `SEARCH_DEBOUNCE`, `SEARCH_LIMIT`.
- Produces: `readerScrolled`, `closeReader`, `completeOpen`, `setReaderFont`, `setReaderWidth`, palette commands, `windowClosing` handlers; `AppState.scroll_generation: u64`.

- [ ] **Step 1: Write the failing tests** in `tests/app_reader.rs`:
  - `reader_scrolled_records_now_and_ticks_after_500_ms`: `readerScrolled{0.4}` records immediately (`reader_progress() == Some(0.4)`), emits a `ScrollTick{g}` timer of `SCROLL_DEBOUNCE`; a second scroll emits `ScrollTick{g+1}`; firing the stale `ScrollTick{g}` writes nothing, firing `ScrollTick{g+1}` queues one `SaveProgress`.
  - `progress_chain_is_single_flight` (mirror `progress_writes_are_single_flight_and_close_emits_the_newest`: confirm queues the next write; a failed write calls `cancel_progress` and reports the error).
  - `every_exit_target_flushes_the_latest_fraction`: `closeReader`, `navigate{inbox}`, `navigate{settings}`, `navigate{review}`, key `i`, key `escape` each queue `CloseReader` with the newest fraction and clear `restore`.
  - `window_closing_flushes_the_newest_fraction_with_a_write_in_flight`: scroll, let the tick queue a `SaveProgress` without running it, scroll again, `windowClosing` → the store holds the newest fraction and the output effects contain `Closed`; a second `windowClosing` is a no-op.
  - `typography_persist_is_single_flight_and_ends_on_the_newest`: `setReaderFont{L}` then `setReaderWidth{narrow}` before settling → one `ReaderPersist` job, then a follow-up with both newest values; key `-`/`+`/`[`/`]` take the same path.
  - `search_debounces_by_revision`: `setText{search,"ab"}` → `SearchDebounce{r}` timer of `SEARCH_DEBOUNCE`; `setText{search,"abc"}` → `SearchDebounce{r'}`; firing `r` does nothing, firing `r'` queues `Search`; blank query queues nothing.
  - `search_activate_routes_by_medium` (article → `SearchOpen` saving progress first and dismissing on commit; non-article → close reader flush + `OpenDetail`); `search_done_removes_the_row`; `command_t_in_the_palette_triages`.

- [ ] **Step 2: Run to verify failure:** `cargo test -p lestuds-desktop --test app_reader` → FAIL.

- [ ] **Step 3: Implement** by porting `exit_reader_async`, `close_reader_async`, `flush_progress_async`, `schedule_scroll_flush` (record is immediate now: Swift delivers the fraction, so GPUI's 50 ms read delay is dropped; the 500 ms tick is kept), `schedule_progress_tick`, `persist_reader_settings`, `spawn_reader_persist`, `settings_set_reader_font/width`, `schedule_search`, `search_palette_async`, `search_activate_async`, `search_complete_async`, `paste_search`, and `Drop for Shell` (as `shutdown`). `record_scroll_now` becomes a no-op (the newest fraction is already recorded). `restore` gets a fresh `token` on every open commit and is cleared wherever GPUI set `restore_for = None`.

- [ ] **Step 4: Run tests:** PASS; gate rule.

- [ ] **Step 5: Commit** `feat(desktop): port reader, progress, typography and palette flows`. Ledger entry.

### Task 4: Review, settings, backup, calendar, pairing and link flows

**Goal:** every remaining `Shell` method has an app-core equivalent with the same ticket and ordering rules.

**Files:**
- Create: `src/app/flow_services.rs`
- Modify: `src/app/mod.rs`, `src/settings.rs` (additive: `SettingsUi::set_port_input(&mut self, text: &str)` — keep ASCII digits only, at most 5, no-op unless `port_editing`), `src/controller.rs` (additive: `open_link_target(&mut self, url: &str) -> Option<String>` — `external_open_url`, on refusal set the same notice `detail_external_target` sets)
- Test: `tests/app_services.rs`

**Interfaces:**
- Consumes: `SettingsService` async API, `SettingsUi`, `SectionCommandsState`, `BackupService`/`BackupState`, `PairingUi`, `CalendarProvider`, controller review/calendar APIs, `background::{review_decision, calendar_prefill, calendar_opt_in}`.
- Produces: handlers for review, settings, backup, calendar, pairing, `openLink`, `detailOpenExternal`, `detailMarkConsumed`, `detailSave`, `copyToken` (emits `Effect::CopyText`), `windowActivated`.

- [ ] **Step 1: Write the failing tests** in `tests/app_services.rs`:
  - `review_accept_reject_delete_use_tickets` (seed a suggestion and a delete verdict via `ReviewService`/store fixtures as `tests/review.rs` does; `reviewAccept{suggestion}`, `reviewReject{verdict}`, delete needs two `reviewAccept{verdict}` presses — mirror `prepare_review_delete`).
  - `review_trigger_polls_every_200_ms_until_terminal_or_deadline`: with a configured command that sleeps (as `tests/review.rs`), `reviewTrigger{refresh}` → `ReviewTrigger` job → `RunPoll` timer of 200 ms; a running row re-arms; a terminal row queues `Refresh` and stops; `now` past `started + 600 s` expires the notice; a failed read abandons it.
  - `review_trigger_without_a_lane_or_trigger_reports_the_error` (`DesktopError::NoSection`, `RunTriggerUnavailable`).
  - `settings_actions_apply_with_their_notices`: port (via `beginEdit{port}`, `setText{port,"8a7 99"}` → input `"8799"` with revision bump, `submit{port}` → `Settings` job; notice from `port_saved_notice`), invalid port error, rotate (request → confirm), remove origin, auto-file (both notices exact), and `settings_ui()` after each `Done`.
  - `section_command_save_no_change_and_clear`: `saveCommand` on an unchanged field sets the exact row notice `No changes to save; the stored command is unchanged.` without a job; edit + save queues `SectionCommand` and on success sets `"{Refresh|Audit} command saved for {name}."`; `clearCommand` saves an empty string.
  - `copy_token_emits_a_copy_effect_and_notice`: effect `CopyText` holds the full token, `settings_ui().notice == "Token copied to the clipboard."`, and the token string appears in no `ViewState` JSON.
  - `backup_daily_probe_manual_and_settings_refresh`: startup claims the card; `BackupProbe` with `backup_due == true` claims then runs `BackupCheck`; `backupNow` while running is ignored; opening Settings refreshes the card only when not running (fake `BackupClock` advancing past midnight).
  - `calendar_toggle_saves_then_requests_access`: `toggleCalendar` flips the controller immediately, `CalendarSave` job; on success `finish_calendar_save` → `CalendarOptIn` for enable or `CalendarPrefill` recheck; a failed save restores; a second toggle while saving is ignored; `windowActivated` queues a prefill only when allowed.
  - `pairing_allow_and_deny`: allow → `PairingApprove` job → `finish`; deny is synchronous.
  - `open_link_validates_http_only`: `openLink{"https://a.test/x"}` emits `OpenUrl`; `openLink{"file:///etc"}` emits nothing and sets the refusal notice.
  - `detail_flows`: `detailSave` with an active field → `DetailWrite`; `detailMarkConsumed` for video → `DetailMarkConsumed`, for book → nothing; `detailOpenExternal` → `OpenExternal` job whose failure banner is `Could not open externally: …` (use an invalid scheme to stay offline: assert no job and the refusal notice; and a test seam opener for the failure text).

- [ ] **Step 2: Run to verify failure:** `cargo test -p lestuds-desktop --test app_services` → FAIL.

- [ ] **Step 3: Implement** by porting `start_daily_backup`, `start_backup_probe`, `backup_now_async`, `refresh_backup_async`, `apply_settings_task`, `refresh_settings_async`, `open_settings`, `open_review`, `apply_review_decision`, `review_decide_async`, `review_*_async`, `review_trigger_async` (poll loop becomes `RunPoll` ticks), every `settings_*` method, `calendar_prefill_async`, `apply_calendar_task`, `settings_toggle_calendar` (`calendar_saving` flag), `allow_pairing_async`, `deny_pairing`, `detail_save_async`, `detail_mark_consumed_async`, `detail_open_external` (keep the `std::process::Command::new("open")` body; make the opener an `AppDeps` field `opener: Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>` defaulting to that body so tests stay offline). `settings_paste_command` becomes unnecessary (native field) but `paste{text}` while a command field is active still appends via `append_text` for parity with ⌘V routing.

- [ ] **Step 4: Run tests:** PASS; gate rule. Also grep `main.rs` for `fn ` and confirm every `Shell` method is ported or listed in the ledger as GPUI-only (render helpers, focus handles, `restore_scroll`, `titlebar_zoom`).

- [ ] **Step 5: Commit** `feat(desktop): port review, settings, backup, calendar and pairing flows`. Ledger: the method-by-method port table.

### Task 5: Render-ready `ViewState` for every screen

**Goal:** Swift does no logic: every label, count, colour role, enabled flag and hint string the GPUI views computed is precomputed in Rust.

**Files:**
- Create: `src/app/view/{bench,inbox,reader,detail,review,settings,palette}.rs`
- Modify: `src/app/view_state.rs`, `src/reader_document.rs` (derive `Serialize` on `ReaderDocument`, `Block`, `Inline` with `tag = "type"`), `src/theme.rs` (add `pub mod layout { pub const READER_SIDE_COLUMNS_MIN: f32 = 1000.0; pub const DETAIL_SIDE_COLUMN_MIN: f32 = 900.0; pub const READER_LINE_HEIGHT_FACTOR: f32 = 1.62; }` and `tracking_em` on `TypeStyle` per R13; keep `style()` call sites compiling)
- Test: `tests/app_view_state.rs`

**Interfaces:**
- Produces (field lists; types are `String`/`bool`/numbers/ids unless noted; `Medium` crosses as its serde name so Swift picks the medium colour):
  - `BenchView { sentence_lead, sentence_place, moment_label, moment_from_calendar, minutes_options: [Segment], place_options: [Segment], lanes: [LaneTab], all_lanes_chosen, focus_button_label, hero: Option<BenchHero>, rows: [BenchRowView], other_lanes_before: Option<usize> /* index into rows */, then_note, footer, hints: [String], empty_message: Option<String> }`; `Segment { label, active, value }`; `LaneTab { id, name, is_focus, count, chosen }`; `BenchHero { id, title, medium, medium_caps, section_tag, in_focus, status_line, open_label, fit_label: Option, fit_fraction: Option<f32>, spare_label: Option, can_reorder }`; `BenchRowView { id, title, medium, medium_caps, section, status, reading, estimate, coverage: Option<f32>, selected, can_reorder }`.
  - `InboxView { heading, batch_count, rows: [InboxRow], triage_lanes: [String], picker: Option<LanePicker>, hints, empty_message: Option }`; `InboxRow { id, title, medium, medium_caps, url_line, status_line, selected, in_batch }`; `LanePicker { title /* "Triage {n} to…" */, lanes: [{ id, name, highlighted }], empty: bool }`.
  - `ReaderView { id, meta_caps, side_meta, title, blocks: Vec<Block>, empty_message: Option, progress: f64, font_points: f32, line_height: f32, column_width: f32, font_options: [Segment], width_options: [Segment] /* N M W */, restore: Option<{ token, fraction }>, key_lines: [String] }`.
  - `DetailView { title, medium, caps_line, byline: Option, actions: { open_external, mark_consumed }, metadata: [{ label, value }], cover_caps, card: Option<DetailCard>, error: Option, notice: Option, global_error: Option, hint }`; `DetailCard { title, help: Option, progress: Option<{ fraction, label }>, fields: [{ field, label, value: TextValue, placeholder, active }], save_label: Option /* only while a field is active */ }`.
  - `ReviewView { suggestions_tab_label, verdicts_tab_label, tab, pending_line, filters: [Segment], trigger: Option<{ caption }> /* None → "Choose a lane…" */, error: Option, notice: Option, run: Option<{ message, tone /* running|finished|failed */, log_tail: Option }>, suggestions: [SuggestionCard], verdicts: [VerdictCard], empty_message: Option, hint }`; cards carry `{ id, title, meta, body, links: [{ label, url }], selected, accept_label, reject_label, confirm_line: Option }`.
  - `SettingsView { loading: Option<String>, warning: Option, connection: { status, running }, port: { value: TextValue, editing, note }, token_tail, rotate: { confirming, confirmation }, origins_help, origins: [{ origin, target }], auto_file: { on, label, button_label }, default_section, calendar: { status, enabled, button_label }, reader: { font_options, width_options }, focus_rows: [{ section, name, focused, button_label }], backup: { last, retention, warning, error, running, button_label }, command_rows: [{ section, name, id_text, refresh: CommandEditor, audit: CommandEditor, error, notice }], error, notice }`; `CommandEditor { field, label, value: TextValue, placeholder /* "No command" */, active, dirty, lossy }`.
  - `PaletteView { query: TextValue, count_label, phase, rows: [{ id, title, meta, snippet, selected }], message: Option, error: Option, notice: Option, hints }`.
  - `PairingView { client_line, origin, busy, notice: Option }`.
  The copy of every string is the GPUI view's string exactly (see each GPUI view module); helpers move from the GPUI views into these builders: `log_tail`, `suggestion_links`, `verdict_links` (from `review_view.rs`, with their three unit tests moved verbatim), the side-column breakpoints (tests moved, now against `theme::layout`).

- [ ] **Step 1: Write the failing tests** in `tests/app_view_state.rs`, each building a state in the harness and asserting the struct:
  - `bench_view_matches_the_gpui_labels` (hero `open_label` is `Open in Reader` for an article at index 0, otherwise `Open`; `status_line` `"queued · extracting · 0%"`; footer `"{excluded} excluded by place · {snoozed} snoozed"`; `then_note` both forms; `other_lanes_before` maps GPUI's divider index minus the hero; `focus_button_label` both forms; the twelve hints in order).
  - `inbox_view_labels_and_picker` (heading `Inbox · 2 selected`; status line `"extracting · no estimate"`; `triage_lanes == ["Study"]` with no lanes).
  - `reader_view_carries_blocks_typography_and_restore` (`line_height == points * 1.62`; empty messages both forms; `meta_caps` uppercased; restore token appears after open and disappears after close).
  - `detail_view_per_medium` (video/paper position card, book page/total card with `Save pages`, project notes card; `save_label` only while active; metadata order Kind, Lane, Status, Estimate, Priority, Progress).
  - `review_view_tabs_links_and_confirm` (moved link tests; `Confirm delete` label and confirm line after one accept on a delete verdict; empty messages exact).
  - `settings_view_cards` (port note three cases; `Unavailable` when no bind; default section three cases; backup button `Backing up…` while running; lossy and dirty flags).
  - `palette_view_phases` (six `count_label`s and messages exact).
  - `view_state_serialises_camel_case_and_never_contains_the_token`.

- [ ] **Step 2: Run to verify failure:** `cargo test -p lestuds-desktop --test app_view_state` → FAIL.

- [ ] **Step 3: Implement** the builders; `AppState::view_state` fills only the active screen's struct plus `palette`/`pairing` overlays.

- [ ] **Step 4: Run tests:** PASS; gate rule (GPUI still compiles: `tracking_em` is unused by GPUI).

- [ ] **Step 5: Commit** `feat(desktop): render-ready view state for every screen`. Ledger entry.

### Task 6: `lestuds-ffi` replaces `lestuds-swift-bridge`

**Goal:** the four-function C ABI over `AppCore`, with R1/R2/R5/R7 enforced.

**Files:**
- Create: `crates/lestuds-ffi/Cargo.toml`, `crates/lestuds-ffi/src/lib.rs`, `apps/macos/Sources/CLestuds/include/lestuds.h`, `apps/macos/Sources/CLestuds/shim.c`
- Delete: `crates/lestuds-swift-bridge/` (and its workspace member line); this breaks the spike package, which is not part of any build: add one line to `apps/swiftui-spike/README.md` ("Superseded by apps/macos; no longer builds; removed in Task 16.") and do not build it again.
- Modify: root `Cargo.toml` members.
- Test: in-crate `#[cfg(test)]` tests in `crates/lestuds-ffi/src/lib.rs`.

**Interfaces:**
- Consumes: `lestuds_desktop::app::AppCore`.
- Produces (C):
  ```c
  typedef struct LestudsApp LestudsApp;
  typedef void (*lestuds_push_fn)(void *context, char *json); // json is owned: free with lestuds_string_free
  LestudsApp *lestuds_app_start(const char *home /* nullable */, const char *channel /* nullable */, lestuds_push_fn callback, void *context);
  void lestuds_app_send(LestudsApp *app, const char *command_json);
  void lestuds_app_stop(LestudsApp *app);  // consumes app; NULL is a no-op
  void lestuds_string_free(char *s);       // NULL is a no-op
  ```
  `Cargo.toml`: `crate-type = ["staticlib", "lib"]`; `[lints.rust] unsafe_code = "allow"`, `unsafe_op_in_unsafe_fn = "deny"`; `[lints.clippy]` copies the workspace table verbatim and adds `undocumented_unsafe_blocks = "deny"`, `multiple_unsafe_ops_per_block = "deny"`.

- [ ] **Step 1: Write the failing tests:**
  - `start_push_send_stop_round_trip` (temp home with `config.port = 0`; a test callback that copies into a `Mutex<Vec<String>>` and frees; first push is `kind == "state"`; `send` `navigate{inbox}` yields a push with `"view":"inbox"`; `stop` returns).
  - `unopenable_home_pushes_fatal` (home is a regular file).
  - `mismatched_channel_pushes_fatal`.
  - `stop_without_window_closing_flushes` (open an article through commands, `readerScrolled`, `stop`, reopen the store: progress persisted).
  - `garbage_json_and_null_pointers_do_not_unwind` (`send` with invalid UTF-8 bytes, `{"type":1}`, NULL app, NULL json; `stop(NULL)`; `string_free(NULL)`).
  - `header_declares_exactly_the_exported_symbols` (read `../../apps/macos/Sources/CLestuds/include/lestuds.h` and assert the four names and the typedef appear and no other `lestuds_` symbol does).

- [ ] **Step 2: Run to verify failure:** `cargo test -p lestuds-ffi` → FAIL.

- [ ] **Step 3: Implement.** `LestudsApp` is `Box<AppCore>` behind the opaque pointer. The callback and context are wrapped in a `struct PushTarget { callback, context: *mut c_void }` with `unsafe impl Send` (SAFETY: Swift guarantees the context outlives the app and the callback is thread-safe per R2). Every `extern "C"` body is wrapped in `std::panic::catch_unwind`; a panic in `start` returns NULL, elsewhere it is swallowed. Strings to C are `CString::into_raw`; interior NULs cannot occur in JSON but map to a dropped push if they do. Record `cargo rustc -p lestuds-ffi --crate-type staticlib -- --print native-static-libs` output in the ledger; Task 7 uses it for linker settings.

- [ ] **Step 4: Run tests:** `cargo test -p lestuds-ffi` PASS; `cargo build -p lestuds-ffi` produces `target/debug/liblestuds_ffi.a`; gate rule (`cargo machete` passes: no unused deps).

- [ ] **Step 5: Commit** `feat(ffi): C ABI over the app core, replacing the spike bridge`. Ledger: R1 applied, native-static-libs list.

### Task 7: Swift package skeleton — shell, store, decoding, generated theme, kit

**Goal:** `apps/macos` builds and tests in the gate; the window opens with Harbor chrome (title bar, nav tabs with counts, search pill, gear, banners), keys and commands round-trip through Rust, every screen shows a placeholder, and quitting flushes.

**Files:**
- Create: everything in the Swift file map except `Screens/*` (create `Screens/PlaceholderView.swift`), `crates/lestuds-desktop/src/theme_swift.rs` (+ `pub mod theme_swift;`), `crates/lestuds-desktop/tests/swift_generated.rs`, `apps/macos/.gitignore` (`.build/`, `.swiftpm/`)
- Copy (R14): fonts and OFL texts into `apps/macos/Sources/LestudsKit/Resources/Fonts/`
- Modify: `justfile` (`swift` recipe; `check: fmt clippy test deny swift`; `app` recipe), `apps/swiftui-spike/` untouched.

**Interfaces:**
- Consumes: the C header (Task 6), `ViewState`/`Command`/`Push` JSON (Tasks 1–5), `theme.rs` (+ `layout`, `titlebar`).
- Produces:
  - `pub fn theme_swift::source() -> String` — the full `Theme.swift` text: both palettes (every `Palette` field, including `success_tint` and `scrim` alpha), shadow layers per elevation, highlight alphas, radii, spacing, the type scale with `tracking_em`, font family names, `Chrome` (bar height, traffic lights, both leading insets) and `Layout` (R13 constants). Header comment: `// GENERATED by crates/lestuds-desktop/src/theme_swift.rs — run LESTUDS_BLESS=1 cargo test -p lestuds-desktop --test swift_generated`.
  - `tests/swift_generated.rs`: `theme_swift_is_current` and `view_state_fixtures_are_current`. Each compares the generated text with the committed file and writes it when `LESTUDS_BLESS=1`. Fixtures are hand-constructed `ViewState` values (fixed UUIDs/strings, one per screen plus `palette`, `pairing`, `fatal`) serialised with `serde_json::to_string_pretty`, written to `apps/macos/Tests/LestudsKitTests/Fixtures/<name>.json`.
  - Swift: `protocol CoreBridge: Sendable { func send(_ json: String) }`; `final class RustCore: CoreBridge` (start/stop, C callback copies the string with `String(cString:)`, calls `lestuds_string_free`, hands it to a `PushBuffer` that keeps only the latest and schedules one `MainActor` hop if none is pending — R2); `@MainActor @Observable final class AppStore { private(set) var state: ViewState?; private(set) var fatal: String?; func send(_ command: Command); func apply(_ push: Push) }`; `enum KeyMap { static func name(keyCode: UInt16, characters: String?, ignoringModifiers: String?, flags: NSEvent.ModifierFlags) -> String?; static func forward(_ key: KeyEventInfo, editing: FieldId?) -> Bool }`; `struct TextFieldModel` implementing R9's adopt rule (`mutating func adopt(_ value: TextValue, focused: Bool)`).
  - `Package.swift`: tools 6.2, `.macOS(.v26)`; `LestudsKit` with `resources: [.copy("Resources/Fonts")]`, `swiftSettings: [.treatAllWarnings(as: .error)]` (fall back to `.unsafeFlags(["-warnings-as-errors"])` if the tools reject it; record which), linker settings `-L<dir> -llestuds_ffi` plus the native-static-libs from Task 6, where `<dir>` is `Context.environment["LESTUDS_FFI_LIB_DIR"] ?? "../../target/debug"`.
  - `justfile`:
    ```make
    # SwiftUI app: build the Rust staticlib, then build and test the package.
    swift:
        cargo build -p lestuds-ffi
        rm -f apps/macos/.build/debug/Lestuds
        cd apps/macos && swift build && swift test
    # Run the app from source. Needs LESTUDS_HOME set to a throwaway home (see AGENTS.md).
    app:
        @test -n "$LESTUDS_HOME" || (echo "set LESTUDS_HOME to a throwaway home" >&2; exit 1)
        cargo build -p lestuds-ffi
        rm -f apps/macos/.build/debug/Lestuds
        cd apps/macos && swift run Lestuds
    ```
    (The `rm` forces a relink: SwiftPM does not track the external `.a`.)

- [ ] **Step 1: Write the failing tests.**
  Rust: the two `swift_generated` tests (they fail: files missing).
  Swift (`Tests/LestudsKitTests`, swift-testing):
  - `DecodingTests`: every fixture decodes into `Push`; spot-check one field per screen (e.g. bench hero `openLabel`, reader first block type, settings `port.value.revision`).
  - `CommandEncodingTests`: `Command.key(...)`, `.setText(field: .command(section:kind:), text:)`, `.reviewAccept(target: .verdict(id))` encode to the JSON Rust's serde expects (assert exact strings matching Task 1's tag/camelCase shape).
  - `KeyMapTests`: escape/return/delete/tab/arrows map to the R8 names; `J` with shift → `"J"`; ⌘K → `"k"`; space → `" "`; forwarding table cases from R8 (⌘Q not forwarded; ⌘V forwarded only when not editing; ⌘X forwarded only when editing `search`; Tab forwarded only when editing `detail(page|totalPages)`).
  - `TextFieldModelTests`: same revision while focused → local text kept; higher revision while focused → adopted; unfocused → always adopted.
  - `AppStoreTests`: with a fake `CoreBridge`, `send` records JSON; `apply` of a `closed` effect calls the termination reply hook once; `copyText` writes `NSPasteboard.general` (use a private pasteboard name in the test).
  - `FontsTests`: `Fonts.register() == 9` and each of the nine PostScript names resolves with `NSFont(name:size:)`.

- [ ] **Step 2: Run to verify failure:** `cargo test -p lestuds-desktop --test swift_generated` and `just swift` → FAIL.

- [ ] **Step 3: Implement.**
  - Generate and commit `Theme.swift` and fixtures (`LESTUDS_BLESS=1 cargo test -p lestuds-desktop --test swift_generated`).
  - `ThemeSupport.swift` and `Kit.swift` from the spike: keep `ShadowStack` in inset-caster ("spread") mode only (delete `ShadowMode`, `LayerShadows`, the `e` toggle), keep `SurfaceBackground`, `HeroBackground`, `KeyChip`, `Caps`, `PillButton`, `SegTrack`, `Segment`, `NavTab`, `StatusChip`, `Bar`, `RowBackground`, `Wrap`; add `Overlay` (L3 + e3, radius xl), `Banner(tone:text:)`, `FieldBox` (inset fill + focus ring per `ui::field_box`/`ui::ring`), `HintLine`, and `ListRow` matching `ui.rs` one function at a time. Accessibility identifiers reuse the GPUI element ids (`nav-bench`, `open-<id>`, …).
  - Shell from the spike's `App.swift`: `AppDelegate` with an `NSWindow` 980×720, `minSize` 760×520 (spike), `isRestorable = false`, transparent full-size title bar, `WindowConfigurator` re-placing the traffic lights at (14, 19) on every title-bar layout, full-screen insets from `Chrome`, `WindowDragGesture` on the whole 52 pt bar (R3), double-click honours `AppleActionOnDoubleClick` (Maximize → `zoom`, Minimize → `miniaturize`, None → nothing). App menu: About, Settings… ⌘, (sends `key{",", command}`), Search ⌘K (sends `key{"k", command}`), Hide/Hide Others/Show All, Quit ⌘Q; Edit menu with the standard Cut/Copy/Paste/Select All so native fields get them; Window menu with Minimize/Zoom/Close ⌘W. `applicationShouldTerminate` → `.terminateLater` + `windowClosing` + 3 s fallback (R7); `windowShouldClose` → `NSApp.terminate`. `didBecomeKey` → `windowActivated`. Window title from `ViewState.windowTitle`.
  - `RootView`: ground background, `TitleBar` (nav tabs Bench/Inbox(count)/Review(count) sending `navigate`, flexible drag spacer, search pill sending `toggleSearch`, gear sending `navigate{settings}` with the active state per GPUI), `Banners` under the bar (px 20, gap 6, pb 8), the capture strip slot, the screen switch (placeholders for now), overlay slots for palette and pairing. `Fatal` → `NSAlert` then `exit(1)`.
  - `Lestuds/main.swift`: `Fonts.register()`, `--check-fonts` (exit 0 when 9 faces registered, 1 otherwise, before `NSApplication.run`), `--light`/`--dark` (sets `NSApp.appearance`), `--snapshot <png>` (spike's capture-and-quit, delay 1.5 s), then start `RustCore` with `home = nil` and `channel = Bundle.main.object(forInfoDictionaryKey: "LestudsChannel") as? String`.

- [ ] **Step 4: Verify.**
  - `just swift` PASS; `cargo test -p lestuds-desktop --test swift_generated` PASS; gate rule.
  - Manual: `mkdir -p target/parity/home && echo '{"port":8799}' > …` (or run `scripts/parity-home.sh` once Task 8 adds it; for now let `init` create config then edit `port` to 8799), `LESTUDS_HOME=$PWD/target/parity/home just app`; check the bar drags from anywhere, traffic lights sit at (14, 19) after resize/full screen/key changes, tabs switch view, the Inbox count updates after `LESTUDS_HOME=… cargo run -p lestuds-cli -- add <url>` (change poll), ⌘Q exits promptly.

- [ ] **Step 5: Commit** `feat(macos): SwiftUI shell, store, generated theme and Harbor kit`. Ledger: warning-flag choice, manual checks, any traffic-light fragility notes.

### UI tasks 8–14: shared rules

Each screen task:
- Builds its view from `ViewState` only and sends only `Command`s. Hover/pressed states come from the kit. Clickable elements use `.pointerStyle(.link)` where GPUI used `cursor_pointer`.
- Starts by capturing the GPUI reference: `LESTUDS_HOME=$PWD/target/parity/home cargo run -p lestuds-desktop` (still present until Task 16), screenshot the screen in light and dark with `screencapture -l <window id>` (find the id with a one-line `swift -e` using `CGWindowListCopyWindowInfo` filtered by owner `lestuds-desktop`; force dark with the launch argument `-AppleInterfaceStyle Dark`; if light cannot be forced while the system is dark, record which appearance was captured). Save as `target/parity/<screen>-gpui-<light|dark>.png`.
- Ends with SwiftUI screenshots via `--snapshot target/parity/<screen>-swift-<light|dark>.png --light|--dark` on the same home, compared side by side; deltas go in the ledger as a table (element, GPUI, SwiftUI, verdict: intended/fix/accepted). Intended improvements are tracking, exact line heights, inner highlight and shadow spread (spike findings) and R12.
- Adds Swift tests only where the view has a pure helper; layout is verified by screenshots.
- Runs the gate rule and commits `feat(macos): <screen>`.

### Task 8: Bench and capture strip (+ parity home script)

**Files:** Create `apps/macos/Sources/LestudsKit/Screens/BenchView.swift`, `Screens/CaptureStripView.swift`, `scripts/parity-home.sh`. Modify `RootView` switch.

`scripts/parity-home.sh <dir>`: creates a throwaway home with `config.json` port 8799, then uses `lestuds-cli` (`cargo run -q -p lestuds-cli --`) against it to seed: three lanes (one focused), ≥ 7 queued/reading items across all five media with estimates (one reading article at 35 %), ≥ 3 inbox items (one pending extraction), one article with extracted content served from a local `python3 -m http.server` on a non-8765 port, a book with total pages, a project with notes, and one pending suggestion plus one delete verdict (via the `suggest`/`audit` commands). It refuses to run if `<dir>` is Bryan's real home or a non-empty directory without its marker file. Anything the CLI cannot produce (for example a verdict, if `audit` needs a live command) is seeded as far as the CLI allows and the gap is recorded in the ledger; do not write to SQLite directly from the script.

**Parity checklist (from `bench.rs` and `Shell::capture_strip`):**
- [ ] Capture strip: 880 max width centred, px 20 pb 4; URL `TextField` 300 wide, min height 32, inset0 fill, meta type, placeholder `Add a URL`, `u` ground chip; buttons Add (`capture`), Extract (`extract`), Refresh (`refresh`); `extracting…` in star_text while extracting. Clicking the field sends `beginEdit{url}`; Return submits; Escape cancels and clears.
- [ ] Heading: display-free sentence in HEADING type with the place word italic, baseline-aligned; moment label below (META weight 600, star_text when `momentFromCalendar`, else muted) with `1–4` chip.
- [ ] Segments: minutes 5/15/30/60+ and Desk/Phone/Bed tracks; active per state; click sends `setMinutes`/`setPlace`.
- [ ] Lane tabs: `All` + one per lane (★ star glyph for focus lane, count chip 12/16 weight 500 star_text or muted), 40 high, px 16, radius lg, 15/22 label; focus fill `focusTint`, chosen raised + ep shadow, hover fill L0; click `setLane`; then `Next lane` (`cycleLane`) and the focus pill (`toggleFocus`, label from state, `f` chip).
- [ ] Hero card (HeroBackground, px 32, pt 26, pb 24, gap 12): caps `UP NEXT`, medium caps in medium colour, section tag (★ prefix and star_text when in focus), status line; fit label + 120×6 bar when present; DISPLAY title with −0.02em tracking; controls row mt 22: primary `Open in Reader`/`Open` with `↵`, `Done` `x`, `Snooze` `s`, ↑/↓ when `canReorder`; spare label at the trailing edge. Card click `selectBench`; button clicks do not also re-select via the card.
- [ ] `THEN` caps + then note (mt 22, px 14); panel list gap 4 p 8; `OTHER LANES` caps divider before `otherLanesBefore`; rows: 76-wide medium caps, TITLE title (min 180), 100-wide section muted, status chip (reading variant), estimate META + 72×4 coverage bar; selected row shows the controls; row click `selectBench`.
- [ ] Empty state copy; hint line (twelve hints); footer counts centred.
- [ ] Scroll: whole bench scrolls (pt 12, pb 8, px 24, 880 max width).

**Steps:** Step 1 GPUI reference shots → Step 2 implement → Step 3 shots + ledger table → Step 4 gate → Step 5 commit.

### Task 9: Inbox and lane picker

**Files:** `Screens/InboxView.swift`.

**Parity checklist (from `inbox.rs`):**
- [ ] Column px 40 py 12, max width 1040, gap 16, scrolls; header HEADING `Inbox` / `Inbox · N selected`; `Cancel` button while the picker is open (`closeLanePicker`).
- [ ] Rows (panel gap 2 p 6, row px 12 py 8): 32×32 batch checkbox (☑ success on success_tint / ☐ muted on inset1, `toggleBatch`); medium caps; TITLE; URL line and status line muted META; selected highlight only when not in batch; batch rows success_tint fill; row click `selectInbox`; one `Triage → <lane>` button per lane name (`Study` when no lanes) sending `triageItem`.
- [ ] Picker overlay (Overlay, top 48, right 16, width 260, p 12, gap 8): `Triage N to…`, lane rows with `▸ ` highlight prefix, click `triageBatch{section}`; `No lanes yet.` when empty.
- [ ] Empty copy; hints `j/k move`, `space select`, `t lane picker`, `↵ assign`, `esc close`. Keys `space`, `t`, `j/k`, Enter, Escape via the monitor.

### Task 10: Reader

**Files:** `Screens/ReaderView.swift`, `Screens/ReaderBlocks.swift` (block → SwiftUI, R12).

**Parity checklist (from `reader.rs`):**
- [ ] Control row (ground, px 16 py 8, wraps): `← Bench` (`closeReader`), `TEXT` caps + S/M/L small segments (`setReaderFont`), `WIDTH` caps + N/M/W (`setReaderWidth`), `Done` (`completeOpen`).
- [ ] 3 pt progress bar on inset0 under the row, fraction from state.
- [ ] Sheet: HeroBackground, max width column + 136, px 68 (side columns) or 24, py 48, gap 20; caps meta in article colour; 46/50 weight-600 serif title; body serif at `fontPoints`/`lineHeight`, max width `columnWidth`, gap 20 between blocks.
- [ ] Side columns at window width ≥ `Layout.readerSideColumnsMin` (184 wide each, gap 32): `ON THE BENCH` + meta; `KEYS` + `− / +  text size`, `[ / ]  width`, `x  mark done`. Below the breakpoint: the sheet only.
- [ ] Blocks: paragraph; heading (bold, level ≤ 1 larger); ordered/unordered lists with `1. `/`• ` prefixes; blockquote (pl 12, muted); code block (inset1, radius md, px 12 py 8, smaller, language line); `[image: alt]` italic muted; rule (4 pt inset1 bar). Inline emphasis/strong/code/link styled (R12); text selectable; link activation sends `openLink`.
- [ ] Empty copy both forms; `No article is open.` when no reader.
- [ ] Scrolling: `onScrollGeometryChange` computes `offset / (contentHeight − containerHeight)` clamped to 0…1 and sends `readerScrolled` at most once per frame, only while the scroll phase is user-driven (never for the programmatic restore); no send when not scrollable. Restore: on a new `restore.token`, scroll to `fraction` after layout (retry for up to two layout passes, then give up, as GPUI did).
- [ ] Keys `-` `+`/`=` `[` `]` `x` `s` `i` Escape through the monitor.
- [ ] Manual: open, scroll, quit (⌘Q), relaunch: restored position matches; leave via each exit path and confirm progress persisted (`lestuds-cli list` shows progress).

### Task 11: Detail

**Files:** `Screens/DetailView.swift`.

**Parity checklist (from `detail_view.rs`):**
- [ ] `← Bench` (`detailBack`); column px 40/20 (wide/narrow) py 24 max 1000, scrolls; breakpoint `Layout.detailSideColumnMin`: rail (260) left of main when wide, stacked below when narrow, gap 48/20.
- [ ] Title block: caps `MEDIUM · LANE` in medium colour, HEADING title, byline muted.
- [ ] Actions: `Open externally` when the item has a URL (`detailOpenExternal`), `Mark watched/read` for video/paper (`detailMarkConsumed`), `Done` (`completeOpen`).
- [ ] Medium card (panel p 16 gap 12, SECTION title): Position (video/paper) / Book progress (8 pt bar, `N% read · total T pages`, Page and Total pages fields, `Save pages`) / Notes (project) with help copy; fields are native `TextField`s in `FieldBox` (L1), placeholder per state, click `beginEdit{detail}`, Return `submit`, Tab switches Page/Total through the monitor, Escape cancels; Save button only while a field is active (`detailSave`).
- [ ] Rail: hero cover (caps, SECTION title, byline; 340 tall when wide), metadata lines (72-wide muted label).
- [ ] Banners in order: detail error, notice, global error. Hint line exact copy.
- [ ] `No item is open. Esc returns to the bench.` empty state.

### Task 12: Review

**Files:** `Screens/ReviewView.swift`.

**Parity checklist (from `review_view.rs`):**
- [ ] Column px 40 py 12 max 1040 gap 16, scrolls; HEADING `Review`.
- [ ] Tabs track `Suggestions (n)` / `Verdicts (n)` (`reviewTab`) + pending line; `LANE` caps + small filter segments `All` + lanes (`reviewSection`).
- [ ] Trigger row: `Commands for <lane>` + `Refresh`/`Audit` (`reviewTrigger`), or the choose-a-lane copy.
- [ ] Error banner, info notice banner, run banner (panel, message coloured star_text/success/danger, log tail box max height 128 inset1 radius sm).
- [ ] Cards (panel px 18 py 14 gap 8, selected fill `selected` else card): TITLE, meta, body, link rows (`<label>: <url>` accent + `Open` → `openLink`), confirm line in danger; actions `Accept`/`Reject` or `Accept|Confirm delete`/`Dismiss` (`reviewAccept`/`reviewReject` with target); card click `selectReview`.
- [ ] Empty states exact; hint line exact. Keys `j/k a r d Tab 1 2 Esc` via the monitor.

### Task 13: Settings (connection, token, origins, capture, calendar, reader, focus, backup, section commands)

**Files:** `Screens/SettingsView.swift`.

**Parity checklist (from `settings_view.rs`):**
- [ ] Loading/error placeholder when `loading` is set.
- [ ] Header `Settings` + `Connection and capture · Esc returns to the bench`; offline warning box (focusTint, star_text).
- [ ] Card style: panel px 24 py 22 gap 14, title 22/28 SECTION.
- [ ] Connection: `API` + status (success/danger); `Port` native field (inset1, digits filtered by Rust echo), `Save`/`Cancel` while editing else `Edit` (`beginEdit{port}`, `submit{port}`, `cancelEdit{port}`); `Loopback only (127.0.0.1).`; port note in star_text.
- [ ] Browser token: `•••• <tail>`, `Copy` (`copyToken` → clipboard effect), help copy, `Rotate token…` → confirmation box (danger copy, `Cancel`/`Rotate token`).
- [ ] Paired browsers: help copy, origin rows (inset1, star_text, `Remove` → `removeOrigin`), empty copy.
- [ ] Capture: auto-file On/Off (success/muted) + `Turn on/off`; default section; help copy.
- [ ] Calendar: label, status (success when enabled), `Turn on/off` (`toggleCalendar`), privacy copy. Manual: turning on with a throwaway home triggers the system prompt via the helper only after the save (watch, do not grant on Bryan's behalf if he is not present — record the observation).
- [ ] Reader: help copy, `Text size` and `Line width` rows (min height 44) with small on-card segments.
- [ ] Section focus: rows with `★ focus` (success), `Focus`/`Clear focus` (`toggleSectionFocus`), help copy, empty copy.
- [ ] Backup: last backup, retention `Newest N backups`, description copy, warning (star_text), error (danger), `Back up now`/`Backing up…` (`backupNow`).
- [ ] Section commands: the four help paragraphs exact; per-section box (name, id text muted); per kind: label, `unsaved` (star_text) when dirty, `Save`/`Clear`, native field (placeholder `No command`, `beginEdit{command}`/`setText`/`submit`), lossy warning; row error (danger) and notice (success).
- [ ] Global error (inset1, danger) and notice (focusTint, star_text) at the bottom.
- [ ] Escape: cancels an edit first, then returns to Bench.

### Task 14: ⌘K palette, banners and pairing modal

**Files:** `Screens/PaletteView.swift`, `Screens/PairingView.swift`; finish `Shell/Banners.swift`.

**Parity checklist (from `search_palette.rs`, `Shell::pairing_modal`, `Shell::header`):**
- [ ] Palette: scrim (`scrim` alpha) over the whole window, card 640 wide (max full) at top 96 with Overlay surface; input row 60 high px 20: native field 18/26 weight 500 (placeholder `Search titles and text…`, accent caret), count label, `esc` card chip; the one hairline under the input (mx 12); results list max height 360 with `RESULTS` caps, rows TITLE + meta + snippet (click `searchSelect`); phase messages; error/notice banners; footer inset1 with the hints string and `Open`/`Done`/`Close` (`searchOpen`/`searchDone`/`searchClose`). Scrim blocks clicks to the screen beneath. Field always focused while open; Up/Down/⌘T/⌘X/Escape via the monitor.
- [ ] Banners: info and error tones per `ui::banner`, header order api status → error → notice, px 20 gap 6 pb 8.
- [ ] Pairing modal: scrim; Overlay card 540 wide p 24 gap 12; title `Connect browser extension` 22/28 with `×` (deny) unless busy; `<client> wants to connect to Lestuds.`; muted caution copy; origin chip (inset1, radius sm, star_text); error banner when notice; busy → `Waiting for Lestuds…`, else `Deny` / primary `Allow` (`pairingDeny`/`pairingAllow`). Manual: trigger a pairing request against the throwaway home's port with the extension's pair endpoint (`curl` the loopback pairing start as `extension/` does) — if it cannot be triggered, record that, as M8 did.

### Task 15: Packaging — bundle, gate and CI

**Goal:** `scripts/bundle.sh` builds the SwiftUI app for each channel; `just gate` and CI run the Swift steps.

**Files:** Modify `scripts/bundle.sh`, `justfile`, `.github/workflows/ci.yml`, `README.md` (build/run section).

- [ ] **Step 1: Write the failing check.** Extend `bundle.sh`'s validation block first (it is the test): `expect CFBundleExecutable Lestuds`, `expect LSMinimumSystemVersion 26.0`, `expect LestudsChannel "$channel"`, require `Contents/MacOS/Lestuds`, `Contents/MacOS/lestuds-calendar-helper`, `Contents/Resources/Lestuds_LestudsKit.bundle/Fonts` (9 `.ttf`), and run `"$app/Contents/MacOS/Lestuds" --check-fonts`. Run `just bundle-dev` → FAIL (still the GPUI layout).
- [ ] **Step 2: Implement** `bundle.sh`: `LESTUDS_CHANNEL=$channel cargo build --release -p lestuds-ffi` (this also builds the calendar helper via `lestuds-desktop`'s `build.rs`; keep the helper lookup); `rm -f "$target/swift/$channel/release/Lestuds"`; `LESTUDS_FFI_LIB_DIR="$target/release" swift build -c release --package-path apps/macos --scratch-path "$target/swift/$channel"`; copy the `Lestuds` binary and the `Lestuds_LestudsKit.bundle` resources; plist adds `LestudsChannel`, sets `CFBundleExecutable` `Lestuds`, `LSMinimumSystemVersion` 26.0 (R4); `actool --minimum-deployment-target 26.0`. Icons, `Assets.car`, usage strings, ad-hoc signing and the install swap stay as they are.
- [ ] **Step 3: CI.** `runs-on: macos-26`; add `xcrun swift --version` and `just`-free steps mirroring the recipe: `cargo build -p lestuds-ffi`, `cd apps/macos && swift build && swift test`, `cargo test -p lestuds-desktop --test swift_generated`, and `scripts/bundle.sh dev`. If `macos-26` is not available to the repository, stop and record it in the ledger (do not silently fall back to `macos-15`, which lacks the macOS 26 SDK).
- [ ] **Step 4: Verify** `just bundle` and `just bundle-dev` PASS; launch `target/bundle/dev/Lestuds Dev.app/Contents/MacOS/Lestuds` with `LESTUDS_HOME=$PWD/target/parity/home` and confirm the window title `Lestuds Dev`, fonts, calendar card status (helper found), and quit. Do **not** run `just install*`.
- [ ] **Step 5: Commit** `build: bundle the SwiftUI app and run Swift checks in the gate and CI`. Ledger entry.

### Task 16: Remove GPUI

**Goal:** GPUI, the GPUI views, the spike and the old bridge leave the repository; docs and rules follow.

**Files:**
- Delete: `crates/lestuds-desktop/src/{main,bench,inbox,reader,detail_view,review_view,search_palette,settings_view,ui}.rs`, `crates/lestuds-desktop/assets/fonts/` (R14), `apps/swiftui-spike/`.
- Modify: `crates/lestuds-desktop/Cargo.toml` (drop the `gpui` target dependency; no `[[bin]]`), `src/theme.rs` (drop `FONT_FILES` and its test), `deny.toml` (R15: remove the `allow-git` Zed entries and each licence exception `cargo deny check` no longer needs; keep any still required and note it), `Cargo.lock`, `AGENTS.md`, `README.md`, `justfile` comments.
- `AGENTS.md` rule text: replace "GPUI stays at the edge: core, store, extract and API must not depend on it." with "SwiftUI stays at the edge: core, store, extract, api and lestuds-desktop have no UI dependency; only `lestuds-ffi` may use `unsafe` (M9 R1)." and the run pointer `cargo run -p lestuds-desktop` with `LESTUDS_HOME=<throwaway> just app`. Milestone list: add "7. M9 — SwiftUI front end replaces GPUI". Do not change the Delivery section (R16 is recorded in the ledger, not as a standing rule).

- [ ] **Step 1:** `rg -n "gpui|GPUI" --glob '!docs/**' --glob '!.superpowers/**'` and list every hit in the ledger.
- [ ] **Step 2:** Delete and edit as above; `cargo tree -i gpui` reports nothing.
- [ ] **Step 3: Verify** `just gate` (known local CLI failures aside), `cargo deny check` clean, `cargo machete` clean, `rg` shows only historical docs.
- [ ] **Step 4: Commit** `refactor!: remove the GPUI front end`. Ledger: removed exceptions, any kept and why.

### Task 17: Acceptance and final review

- [ ] Re-seed with `scripts/parity-home.sh target/parity/home`; capture every screen in light and dark from the bundled dev app (`--snapshot`), plus the palette, pairing modal (if triggerable), an Inbox with the picker open, a Detail for each medium, and Review with a run banner. Compare with the Task 8–14 GPUI shots and the R3 boards; finalise the ledger's delta table.
- [ ] Walk the full parity checklist of Tasks 7–14 in the bundled app and tick each item in the ledger; every key in the GPUI hint lines works.
- [ ] Anti-goal audit (design "Anti-goals"): (1) `rg -n "Store|DesktopService|reqwest|ureq|Process\(" apps/macos` finds nothing; (2) Swift contains no ranking, state, key-routing, debounce or validation logic — list every `if` on state in Swift views and confirm it only reads a `ViewState` flag; (3) `rg -n "unsafe" crates --glob '!crates/lestuds-ffi/**'` finds nothing; (4) look deltas recorded.
- [ ] `just gate` green (CI is the authority for the CLI tests); `cargo test --workspace` count and core coverage recorded.
- [ ] Final review by Opus over the whole branch (`superpowers:requesting-code-review`); apply fixes in `fix: M9 final review fixes`.
- [ ] Push `m9-swiftui`, open the PR against `main` with the parity table and screenshots described (not attached), and **leave it open for Bryan** (R16).
