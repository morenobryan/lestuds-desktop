# lestuds M7 — calendar awareness (design)

Status: approved under the standing AGENTS.md rule (no approval pause). Decisions are final
unless the SDD ledger records a ruling that changes them.

## Goal

When Bryan opts in, the desktop app reads his macOS calendars' **free/busy only** and
prefills the bench's moment ("how many minutes do I have?") with the time until his next
busy block. It never stores, displays or logs event titles, attendee data, locations or notes,
never touches the network, and silently falls back to the normal default when access is
off, denied, unavailable or slow.

## Non-goals

- No event creation, editing, reminders, or per-event display.
- No Google/Outlook API calls (macOS EventKit already aggregates synced accounts locally).
- No calendar data in the store, API, MCP, CLI, backups or exports.
- No change to ranking; calendar awareness only chooses the initial `Moment.minutes`.

## Why a helper process

The workspace sets `unsafe_code = "forbid"`, and every EventKit binding in
`objc2-event-kit` 0.3 is `unsafe fn`. So EventKit lives in a tiny Swift command-line helper,
`lestuds-calendar-helper`, which `lestuds-desktop`'s `build.rs` compiles with `swiftc` on
macOS. The Rust side speaks a line-oriented JSON protocol over `std::process::Command`, with
a hard timeout. The helper is the **only** code that links EventKit. GPUI and EventKit both
stay at the desktop edge, and core, store, API and MCP gain no dependency.

### Helper protocol (stdout: one JSON object; exit 0 on protocol success)

| Invocation | Output |
|---|---|
| `status` | `{"access":"not_determined"|"denied"|"restricted"|"granted"}` |
| `request` | Prompts once via `requestFullAccessToEvents` (macOS 14+; older systems use `requestAccess(to:.event)`), then the same shape as `status`; if the user has not answered after 30 s it reports the current access and exits 0 |
| `busy <from_unix> <to_unix>` | `{"busy":[{"start":<unix>,"end":<unix>},...]}`; or `{"access":"denied"}` (or another non-granted status) when not granted |

`busy` returns only events whose `availability` is not `.free`, that are not all-day, and
that are not declined by the user. Titles, locations and notes are never read. Attendee status is checked in memory only to skip events the user declined; nothing from attendees is ever output, logged or stored.
The helper never prompts except under `request`. It embeds an `Info.plist` section
(`-Xlinker -sectcreate __TEXT __info_plist`) with `NSCalendarsFullAccessUsageDescription`
and `NSCalendarsUsageDescription`. The future `.app` bundle carries the same keys.

Helper discovery order:

1. The `LESTUDS_CALENDAR_HELPER` env var, used by tests and the smoke run.
2. A sibling of `current_exe()`, which covers the future `.app` `Contents/MacOS`.
3. The path `build.rs` baked in at compile time.

When `swiftc` is unavailable or the target isn't macOS, `build.rs` emits no path, and the
provider reports `Unavailable`. The build never fails because of the helper.

## Architecture

```
lestuds-store::Config.calendar_awareness: bool (serde default false; under ConfigLock)

lestuds-desktop (GPUI-free modules, unit-testable)
  calendar.rs
    enum CalendarAccess { NotDetermined, Denied, Restricted, Granted, Unavailable }
    struct BusyInterval { start: OffsetDateTime, end: OffsetDateTime }
    trait CalendarProvider: Send + Sync {
        fn access(&self) -> CalendarAccess;
        fn request_access(&self) -> CalendarAccess;
        fn busy(&self, from, to) -> Result<Vec<BusyInterval>, CalendarError>;
    }
    struct HelperCalendar { path: Option<PathBuf>, timeout: Duration }  // Command impl
    fn prefill_minutes(now, busy: &[BusyInterval]) -> Prefill   // pure
  controller.rs  calendar prefill state, override flag, tickets
  background.rs  calendar_prefill(provider, now) -> Prefill  (off-thread)
  settings_view.rs  "Calendar" card
  main.rs          spawns provider work on the background executor only
helper/lestuds-calendar-helper.swift  + build.rs
```

### Prefill rule (pure, exhaustively unit tested)

Horizon: 2 hours from `now`. Intervals are clipped to the horizon and merged.

- If `now` falls inside a busy interval, the result is `Prefill::Busy`. The moment stays as
  it is, so the user decides; Settings shows "In a busy block".
- Otherwise `free = minutes until the next busy start`, or unbounded when there is none
  within the horizon. Map `free` to the largest bench option that fits:
  - 60 or more, or unbounded → `None` (shown as "60+")
  - 30–59 → `Some(30)`
  - 15–29 → `Some(15)`
  - 5–14 → `Some(5)`
  - under 5 → `Prefill::TooShort`, and the moment stays as it is.
- Malformed intervals (`end <= start`) are ignored.

### When prefill runs

- On startup, and when the window becomes active, if `calendar_awareness` is on, access is
  `Granted`, and the user has not set the moment by hand in this app session.
- On an explicit bench refresh, under the same conditions.
- At most once per 60 s from activation events (a throttle), so a flurry of focus changes
  doesn't spawn a helper each time.
- A manual time choice (5/15/30/60+ keys or buttons) sets `moment_overridden = true` for the
  rest of the session. Turning calendar awareness off and on clears it.
- Results carry a `calendar_generation` ticket. A result is dropped if the generation moved
  on (opt-out, override, newer request) or the result arrived after a manual choice.
  Applying a prefill goes through the existing `set_minutes` path with a flag, so the bench
  refreshes in the background as usual, and the controller records
  `moment_source = Calendar`. The bench header then shows "15 min · from calendar".

### Opt-in and degradation

- Settings → "Calendar" card: "Use calendar free/busy to suggest the moment", off by
  default.
- Turning it on persists the flag under the ConfigLock, then runs `request_access` off the
  render thread. That is the only path that may show the macOS prompt.
- Status lines: Off · Allowed · Denied ("Allow lestuds in System Settings › Privacy &
  Security › Calendars") · Restricted · Unavailable ("Calendar helper not available on this
  build").
- Denied, restricted, unavailable, helper timeout (2 s, then the process is killed), non-zero
  exit, unparsable output, and oversized output (cap 64 KiB) are all handled the same way:
  no prefill, no banner, no log line containing calendar data. Only the Settings status
  reflects access state. Errors may log a short category at debug level, never payloads.

### Threading

Every provider call runs inside `cx.background_executor().spawn`. The controller sees only
`CalendarAccess` and `Prefill` values. A test-only `CalendarProvider` fake counts calls and
records the thread name, so a test can assert that render/key paths never call it.

## Testing

- Pure: the prefill table (inside busy, gaps at each bucket edge 4/5/14/15/29/30/59/60,
  unbounded, overlapping and adjacent merges, clipping, malformed intervals, horizon edge).
- `HelperCalendar` against fake helper shell scripts in a tempdir:
  - success: status and busy JSON
  - denied
  - non-zero exit
  - garbage
  - oversized output
  - a sleep past the timeout (the child is killed and the call returns within the bound)
  - no helper path → `Unavailable`
- Config: default false; round trip; old config files without the key load as false.
- Controller with a fake provider:
  - opt-in requests access once
  - granted plus free time prefills; denied prefills nothing, with no banner
  - a manual override wins, and a late result is dropped
  - opt-out drops results in flight
  - throttling of activation events
  - `moment_source` label
  - startup with opt-in off never calls the provider
- Swift helper: compiled by `build.rs` in CI (macos-15). A `#[cfg(target_os = "macos")]`
  test runs `status` against the real helper and accepts any valid access value. It never
  calls `request` or `busy`, so CI never prompts.

## Risks

- TCC attributes the prompt to the "responsible" app: Terminal during `cargo run`, lestuds
  once bundled. Acceptable; documented in the README.
- `swiftc` is missing on Linux and when only some toolchains are installed. Handled: the
  provider reports `Unavailable`.
