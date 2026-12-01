# lestuds M7 — calendar awareness (implementation plan)

Design: `docs/superpowers/specs/2026-12-01-lestuds-m7-calendar-awareness-design.md`.
Branch: `m7-calendar` from `main` after M6 merged. Ledger: `.superpowers/sdd/2026-12-01-lestuds-m7-calendar/progress.md`.

## Global Constraints

- AGENTS.md applies:
  - `unsafe_code = "forbid"`, strict Clippy with `-D warnings`, tests-first, `just gate`.
  - GPUI only in `lestuds-desktop`.
  - No SQLite, process spawning or network on the render/key thread.
  - Config writes under the shared `ConfigLock`.
- EventKit only in the Swift helper. Rust never links EventKit.
- No calendar data outside process memory. Never log, store, export or display titles,
  attendees or any field other than start/end.
- Every helper failure is silent apart from the Settings status. The build never fails
  because `swiftc` is missing.
- New crates or dependencies must pass `cargo deny` and `cargo machete`. Prefer std, `time`
  and the existing `serde_json`; take no new dependency unless needed.

## Review Focus

- Does anything spawn the helper on the GPUI thread?
- Can a late prefill override a manual choice, or an opt-out?
- Does the helper's output ever carry titles?
- Is the timeout really enforced (the child is killed and reaped)?
- Do `build.rs` failures degrade to `Unavailable`?

### Task 1: Prefill rule and config flag

**Files:**
- create `crates/lestuds-desktop/src/calendar.rs` (types, `prefill_minutes`, the `CalendarProvider` trait, no process code yet)
- modify `crates/lestuds-store/src/config.rs` (`calendar_awareness: bool`, serde default false)
- modify `crates/lestuds-desktop/src/settings.rs` (a `set_calendar_awareness` service under the ConfigLock)
- tests

- [ ] Write failing tests:
  - the full prefill table from the design: bucket edges 4/5/14/15/29/30/59/60, inside busy, unbounded, merge/clip, malformed intervals, the 2 h horizon
  - config default, round trip, and a legacy config without the key
  - the settings service persists under the lock
- [ ] Implement until green. Commit `feat(desktop): calendar prefill rule and opt-in flag`.

### Task 2: Swift helper and process provider

**Files:**
- create `crates/lestuds-desktop/helper/lestuds-calendar-helper.swift`
- create `crates/lestuds-desktop/helper/Info.plist`
- create or modify `crates/lestuds-desktop/build.rs`
- add `HelperCalendar` in `calendar.rs`
- tests

- [ ] Write failing tests for `HelperCalendar`, using fake helper shell scripts written into a tempdir and passed as the path:
  - status values, request, and busy parsing into `BusyInterval`
  - non-granted `busy` → access result, no intervals
  - non-zero exit, garbage, and >64 KiB output → error
  - a sleep past the timeout → returns within timeout plus slack, and the child is killed and reaped
  - a missing path → `Unavailable`
  - discovery order: the env var, then the `current_exe` sibling, then the baked path
- [ ] Write the Swift helper exactly per the design protocol:
  - excludes events whose availability is `.free`, all-day events, and events the current user declined
  - outputs unix seconds only
  - `request` uses `requestFullAccessToEvents` when available, otherwise `requestAccess(to:.event)`
  - uses a semaphore for async completion, with a 30 s cap on `request`
- [ ] Write `build.rs`:
  - on `target_os = "macos"` with `swiftc` found, compile with `-O`, the `-sectcreate` Info.plist, and output into `OUT_DIR`
  - emit `cargo:rustc-env=LESTUDS_CALENDAR_HELPER_BUILT=<path>` and `rerun-if-changed` for the Swift and plist files
  - on any failure, emit a `cargo:warning` and no env var; the code uses `option_env!`
- [ ] Add a macOS-only test that runs the real built helper's `status` and accepts any valid value. Never call `request` or `busy` in tests.
- [ ] Commit `feat(desktop): EventKit free/busy helper behind a provider trait`.

### Task 3: Controller and desktop wiring

**Files:** `controller.rs`, `background.rs`, `main.rs`, `settings_view.rs`, `bench.rs`, tests in `desktop_loop.rs` / `settings.rs` with a `FakeCalendar`.

- [ ] Write failing controller tests with a fake provider (call counter + scripted answers):
  - Opt-in off at startup: the provider is never called.
  - Opt-in on: `request_access` runs exactly once, off-thread via the background helper fn. The status is stored.
  - Granted with free time: the moment is prefilled, `moment_source == Calendar`, and the bench refresh is requested.
  - Denied, unavailable or error: no prefill, no banner or notice, and the status is shown.
  - A manual 5/15/30/60 choice sets the override. A prefill result arriving after it is dropped. Toggling off then on clears the override.
  - Opt-out while a prefill is in flight: the result is dropped.
  - A newer request makes an older result stale.
  - Activation throttle: two activations within 60 s produce one request. An explicit refresh bypasses the throttle but not the override.
  - `Prefill::Busy` / `TooShort` leave the moment unchanged.
- [ ] Implement:
  - controller state (`calendar_access`, `calendar_generation`, `moment_overridden`, `moment_source`, `last_calendar_request`)
  - background functions
  - main.rs spawning of the provider on the background executor, at startup, on window activation (GPUI `observe_window_activation` or the equivalent) and on bench refresh
  - the Settings "Calendar" card with the toggle and status line
  - the bench header suffix "· from calendar"
- [ ] Commit `feat(desktop): prefill the moment from calendar free/busy`.

### Task 4: Acceptance, docs and gate

- [ ] Add an acceptance test in `desktop_loop.rs`:
  1. Opt in → the fake grants access.
  2. Startup prefill to 30.
  3. Manual 15 → the override holds, and a later result is dropped.
  4. Opt out → no calls.
- [ ] Update the README: the Calendar section, privacy (free/busy only, local, opt-in), and the TCC note (Terminal during `cargo run`).
- [ ] Native smoke with `LESTUDS_CALENDAR_HELPER` pointing to a fake script that reports granted and a busy block 20 min ahead:
  - the bench shows `15 min · from calendar`
  - Settings shows the Calendar card set to Allowed
  - capture `smoke/calendar-settings.png` and `smoke/calendar-bench.png`
  - do NOT trigger the real TCC prompt in automation
- [ ] Run `just gate` and `RUSTFLAGS='-D warnings' cargo check --workspace --all-targets --all-features`, and record coverage. Commit `test: M7 calendar acceptance and gates`.

## Coverage and Handoff

M7 completes the agreed v1 scope. The final queued task is the design/packaging work in `docs/backlog.md`, which pauses for Bryan's choices. Its `.app` bundle must ship `lestuds-calendar-helper` in `Contents/MacOS` and carry `NSCalendarsFullAccessUsageDescription`.
