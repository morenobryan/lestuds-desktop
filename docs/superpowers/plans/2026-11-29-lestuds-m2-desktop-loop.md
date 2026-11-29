# lestuds M2 — Desktop Loop Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make one complete article study session work in the macOS app: capture → triage → choose on the bench → read offline → finish.

**Architecture:** Add a separate GPUI binary crate over the existing M1 crates and database. Keep GPUI views independent of SQLite and networking by putting actions and snapshots behind a desktop service invoked off the render thread. Make extraction writes safe before enabling the background worker.

**Tech Stack:** Rust 2021, revision-pinned GPUI, SQLite/FTS5, existing extraction pipeline, Rust fixture, property, integration and acceptance tests.

**Spec:** [lestuds design](../specs/2026-11-25-lestuds-design.md), §§6.3–6.6, 8, 15, 18.

## Global Constraints

- Start execution from the merged `origin/main` in an isolated workspace; preserve the existing local branch.
- macOS first. GPUI stays at the edge, with no GPUI dependency on core, store, or extraction. No embedded browser engine.
- Share M1's `LESTUDS_HOME` and SQLite database. The CLI remains usable; opening the desktop app never replaces user data.
- No network on the UI thread or while opening cached articles. Fetch only explicit captures and their queued retries. Remote images are represented by a placeholder unless explicitly loaded; opening an external link is opt-in.
- Keep `unsafe_code = "forbid"`, strict workspace Clippy with `-D warnings`, format/dependency checks, and the 90% core coverage floor. Run `just gate` on the final tree.
- This is the first M2 slice, not the whole milestone. Section focus controls, full lane management and reordering, batch triage, search palette, richer reader settings, and book/video/paper/project UI follow in a second slice. API, extension, and AI commands remain out of scope.

## Review Focus

1. A successful fetch must not restore a stale title, estimate, section, or item state (Task 1).
2. A concurrent CLI capture and desktop capture of the same URL must produce one item (Task 2).
3. Completing the selected row must reveal and select a valid successor without network I/O (Task 3).
4. A final scroll event must survive closing and reopening the reader even when its debounce has not fired (Task 4).
5. Typing shortcut keys in an editable field must not change the bench selection or filters (Task 5).

## File Structure

- `crates/lestuds-store/src/content.rs`: transaction that commits extraction results without a full-row update.
- `crates/lestuds-extract/src/worker.rs`: extraction worker sends result fields, never an old item snapshot, to that transaction.
- `crates/lestuds-desktop/src/main.rs`: GPUI entry, window and action wiring.
- `crates/lestuds-desktop/src/service.rs`: async boundary around capture, triage, bench, content, progress and completion.
- `crates/lestuds-desktop/src/bench.rs`, `inbox.rs`, `reader.rs`: GPUI presentation and focus handling.
- `crates/lestuds-desktop/src/reader_document.rs`: native reader's pure document conversion.
- `crates/lestuds-desktop/tests/`: service/integration, reader fixture, and full-flow acceptance tests.

## UI sketch

```text
Bench   Inbox (2)                                  [ Add URL ]
[ 5 ] [ 15 ] [ 30 ] [ 60+ ]    [ Desk | Phone | Bed ]    [ All ▾ ]
> The Shape of the Moment            Article · 8 min    [ Open ]
  A Guide to Durable Queues           Article · 10 min
                                      [ Done ] [ Snooze ▾ ]

← Bench                 The Shape of the Moment         [ Done ]
                        Saved article text…
```

### Task 1: Preserve concurrent edits during extraction

**Files:** Modify `crates/lestuds-store/src/content.rs`, `crates/lestuds-store/src/lib.rs`, `crates/lestuds-extract/src/worker.rs`; test `crates/lestuds-extract/tests/worker.rs`.

**Produces:** `Store::finish_extraction(job: JobId, item: ItemId, result: &ExtractionWrite, now: OffsetDateTime) -> Result<(), StoreError>`; `ExtractionWrite` holds `Content`, extracted title, optional byline/site, and reading estimate.

- [ ] Write `extraction_success_preserves_edits_during_fetch`: a fake fetcher edits the item via a second store handle before returning; assert the new title, triaged section, custom estimate, state, and newer timestamp survive, body search hits the item, and its job completes.
- [ ] Run `cargo test -p lestuds-extract --test worker extraction_success_preserves_edits_during_fetch`; expect the stale-write assertion to fail.
- [ ] Commit content, extraction-owned fields, current-title FTS entry, and job completion in one immediate transaction; consult the current row for placeholder title and empty estimate and preserve any newer timestamp. Apply the same field-specific write discipline to manual job completion. Do not enable a concurrent worker pool in this slice.
- [ ] Rerun the worker suite and `cargo test -p lestuds-store`; expect both green.
- [ ] Commit `fix: preserve item edits during extraction`.

### Task 2: Desktop workspace and capture/triage service

**Files:** Modify `Cargo.toml`, `Cargo.lock`, `deny.toml` only as justified, and `.github/workflows/ci.yml` if macOS build requirements need it; create `crates/lestuds-desktop/Cargo.toml`, `src/lib.rs`, `src/main.rs`, `src/service.rs`, `tests/service.rs`.

**Produces:** `DesktopService::open(home: &Path) -> Result<Self, DesktopError>`, `capture(&self, url: &str, now: OffsetDateTime) -> Result<InsertOutcome, DesktopError>`, `inbox(&self) -> Result<Vec<Item>, DesktopError>`, `triage(&self, id: ItemId, section: &str, estimate: Option<u32>, now: OffsetDateTime) -> Result<(), DesktopError>`. These are synchronous service methods; GPUI calls them off-thread.

- [ ] Write a file-backed integration test that opens two service/store handles, saves the same canonical URL through both, verifies a single inbox row and extraction job, then triages it and asserts it is queued at the lane tail.
- [ ] Run `cargo test -p lestuds-desktop --test service`; expect missing crate or missing methods, not a fixture failure.
- [ ] Add the desktop crate. Pin GPUI to the source revision corresponding to the published `0.2.2` release; record the revision and verify `cargo check -p lestuds-desktop --locked` on macOS before building views. Reuse transactional capture/triage and the existing home selection rules rather than creating a second database. Seed no example data.
- [ ] Run `cargo test -p lestuds-desktop --test service` and launch an empty native window against a temporary `LESTUDS_HOME`.
- [ ] Commit `feat: add GPUI desktop shell and capture service`.

### Task 3: Bench snapshot and item actions

**Files:** Modify desktop `src/service.rs`, `tests/service.rs`; add `crates/lestuds-store/src/items.rs` methods and tests alongside existing store tests as needed.

**Produces:** `DesktopService::bench(&self, moment: &Moment, now: OffsetDateTime) -> Result<BenchSnapshot, DesktopError>`, `complete(&self, id: ItemId, now: OffsetDateTime) -> Result<(), DesktopError>`, `snooze(&self, id: ItemId, until: OffsetDateTime, now: OffsetDateTime) -> Result<(), DesktopError>`; snapshot contains the core `Bench` plus display rows keyed by `ItemId`.

- [ ] Write service tests for `5/15/30/60+` filtering, section filters, exact snooze expiry, and completion revealing the next eligible row. Include more items than one store page to catch accidental ranking of only the newest page. Use a fixed clock.
- [ ] Run `cargo test -p lestuds-desktop --test service`; expect the new API assertions to fail.
- [ ] Use core `compose` for all ordering. Use narrow store mutations and re-read the snapshot after successful writes, without invoking the fetcher. Keep selection by stable ID; after completion choose the next row at the same index, or the preceding row if the old row was last.
- [ ] Verify the service suite and store suite pass.
- [ ] Commit `feat: expose desktop bench and study actions`.

### Task 4: Offline reader and durable resume

**Files:** Modify desktop `src/service.rs`; create `src/reader_document.rs`, `tests/reader_document.rs`, and `tests/resume.rs` under `crates/lestuds-desktop`.

**Produces:** `DesktopService::open_article(&self, id: ItemId, now: OffsetDateTime) -> Result<ReaderSnapshot, DesktopError>`, `save_progress(&self, id: ItemId, fraction: f64, now: OffsetDateTime) -> Result<(), DesktopError>`; `ReaderSnapshot` carries a native document and persisted progress; `ReaderDocument::from_stored_html(html: &str, fallback_text: &str) -> Self`.

- [ ] Write fixture tests for heading, styled inline text, lists, quotes, code, links, image placeholders and plaintext fallback. Write a persistence regression that ends a reader session before its debounce fires and reopens from a new service instance at the last emitted fraction.
- [ ] Run `cargo test -p lestuds-desktop --test reader_document --test resume`; expect failure on missing behavior.
- [ ] Convert stored HTML to inert native blocks without network requests or browser execution. Reject non-HTTP(S) link actions. Open queued articles in Reading state, update last-opened time for already-reading items, and restore scroll after layout. Bound valid fractions to `[0, 1]`, reject non-finite input, and serialize flush-before-close writes so an older debounced value cannot win.
- [ ] Verify the fixture and resume suites, including an extracted article opened after stopping its fixture server.
- [ ] Commit `feat: read saved articles offline and resume progress`.

### Task 5: Wire and verify the desktop loop

**Files:** Modify desktop `src/main.rs`; create `src/bench.rs`, `src/inbox.rs`, `src/reader.rs`, `tests/desktop_loop.rs`; update `README.md`.

- [ ] Write a failing acceptance test using the same desktop actions as the views: capture a loopback fixture, extract in the background, triage, find it with the matching bench inputs, stop the server, read and save progress, then mark done and assert the next item is shown. Add an input routing check that editable focus suppresses bench shortcuts.
- [ ] Run `cargo test -p lestuds-desktop --test desktop_loop`; expect failure before the actions are wired.
- [ ] Wire controls and keyboard actions (`1`–`4`, `d/p/b`, `j/k`, arrows, Enter, `x`, `s`, `/`, `i`) with focused-text scopes. Show pending/failed extraction states and actionable errors. Run bounded extraction off-thread and refresh snapshots on completion without resetting active selection or scroll.
- [ ] Run acceptance tests and `just gate`; record exit status and coverage. On macOS, walk through the same flow in the native window using an isolated temporary database; verify keyboard focus, scroll restore, and offline opening. Record what was tested; do not substitute the service test for a native smoke check.
- [ ] Commit `feat: connect the native desktop study loop`.

## Coverage and Handoff

Tasks 1–2 protect shared data and capture, Task 3 implements §6.3 ranking/actions, Task 4 implements the article path of §6.5, and Task 5 verifies the first desktop flow in §15. Deferred work is listed in Global Constraints; do not mark M2 complete until its second slice covers that work. Use a fresh OpenAI implementer and scoped reviewer for each task if continuing the execution method used for M1.
