# lestuds M6 — Richer Desktop UI Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Complete the desktop experience: focus and reorder lanes, batch triage, a search palette, persisted reader settings, and detail screens for books, videos, papers and projects.

**Architecture:** Narrow store methods handle focus, fractional reordering, transactional batch triage and page progress. The GPUI-free controller gains focus/order/selection/palette/detail state; thin GPUI views render it. Reader typography is config-backed under the shared lock.

**Tech Stack:** Rust 2021, existing store/core, GPUI desktop, DeepSeek V4.1 Flash subagents.

**Spec:** [M6 design](../specs/2026-12-01-lestuds-m6-richer-ui-design.md)

## Global Constraints

- No GPUI dependency outside `lestuds-desktop`; controller state/actions stay GPUI-free.
- Store writes are narrow and immediate; focus/order/pages never full-row update.
- No SQLite or network on the render/key thread; every new action has a key.
- Reader settings persist in `config.json` under the shared `ConfigLock`.
- Batch triage is atomic (one invalid item → no writes).
- Strict lints, tests-first, `just gate`; AGENTS.md applies (auto-merge, no approval pauses).

## Review Focus

1. Focus can never have two sections; clearing and archived targets are handled.
2. Reordering at lane edges and exhausted gaps never reorders other items or loses selection.
3. A batch triage with one non-inbox/missing item writes nothing.
4. Search palette never blocks the UI on IO; Enter routes by medium and Esc restores the bench.
5. Reader settings apply immediately, persist, and survive item switches/restart.
6. Detail screens cannot bypass core state rules or lose notes/pages.

## File Structure

```
crates/lestuds-store/src/{sections.rs,items.rs}      focus, reorder, triage_many, set_pages
crates/lestuds-store/tests/{sections.rs,items.rs}    new store tests
crates/lestuds-desktop/src/controller.rs             focus/reorder/batch/palette/detail state
crates/lestuds-desktop/src/{bench.rs,inbox.rs}       UI controls and batch selection
crates/lestuds-desktop/src/search_palette.rs         palette view
crates/lestuds-desktop/src/detail_view.rs            non-article screens
crates/lestuds-desktop/src/reader.rs                 settings application
crates/lestuds-desktop/src/settings.rs               reader typography controls
crates/lestuds-desktop/tests/{desktop_loop.rs,...}   controller/view-state tests
```

### Task 1: Store — focus, reorder, batch triage, book pages

**Files:** Modify `crates/lestuds-store/src/sections.rs`, `items.rs`; tests in existing suites.

**Interfaces:** `Store::set_focus(Option<SectionId>)`, `MoveDirection { Up, Down }`,
`MoveOutcome { Moved, AtLaneEdge, EstimateGroupBoundary }`, `Store::move_item(ItemId,
MoveDirection)`, `Store::triage_many(&[ItemId], section_name, est_minutes, &dyn IdGen, now) ->
(usize, Section)`, `Store::set_pages(ItemId, page: u32, total_pages: u32, now)`.

- [x] Write failing tests: focus sets exactly one (clears previous, rejects archived/unknown, `None` clears); reorder up/down swaps priorities, edges no-op, estimate-group boundary reported, exhausted gap renumbers, reading items rejected, only the lane changes, `updated_at` untouched; `triage_many` files all at the end of their estimate group in order, atomic failure on a non-inbox/unknown item; `set_pages` validates page ≤ total > 0, narrow write preserving other fields.
- [x] Run tests; expect missing methods.
- [x] Implement in immediate transactions, reusing `priority_between`, renumber and lane helpers; return the lane for the caller to record last-used under the config lock.
- [x] Run focused suites and `just check`; commit `feat(store): add focus, reorder, batch triage and page progress`.

### Task 2: Desktop — focus, reorder, batch triage

**Files:** Modify `controller.rs`, `bench.rs`, `inbox.rs`, `service.rs`; tests `desktop_loop.rs`.

- [x] Write failing controller tests: set/clear focus refreshes bench and header; reorder keys (`Shift+K`/`Shift+J`) move the selected queued item and preserve selection; edge and estimate-group-boundary outcomes show a notice; Space multi-selects inbox items, `t` opens the lane picker, Enter triages all and clears selection; editable focus suppresses these keys.
- [x] Implement service/controller actions, batch selection state, lane picker, focus control in the bench/section header, and row up/down buttons; all IO off-thread. After a successful `triage_many`, record its returned section as `default_section_id` through `update_config` under the shared `ConfigLock` (the store returns the lane; it does not own the lock).
- [x] Run tests, native screenshot of focus + multi-select; commit `feat(desktop): steer and reorder the queue`.

### Task 3: Search palette

**Files:** Create `crates/lestuds-desktop/src/search_palette.rs`; modify controller/main; tests.

- [x] Write failing tests: `Cmd+K` opens with empty query; typing queries FTS and shows title/section/medium/estimate/snippet; arrows select by id; Enter opens article→reader and other→detail; `Cmd+T` triages, `Cmd+X` completes; Esc restores the previous view; no IO on the render thread.
- [x] Implement palette state/actions and a GPUI overlay; debounce in the controller; apply results as snapshots.
- [x] Run tests + screenshot; commit `feat(desktop): add the command-K search palette`.

### Task 4: Reader settings and detail screens

**Files:** Modify config (`reader_font_size`, `reader_line_width`), settings/controller/reader; create `detail_view.rs`; tests.

- [ ] Write failing tests: font/width persist under the config lock and apply immediately; defaults; reader switch keeps them. Detail: video/paper open external, mark watched/read, position hint; book page/total updates progress; project notes save via metadata; Done works; non-article bench opens detail, article opens reader; state rules preserved.
- [ ] Implement config fields + Settings controls + reader application; detail state/view and medium routing; store `set_pages`/metadata. Add the focus star per section in Settings here (S1 deferred from Task 2; the store/controller focus actions already exist).
- [ ] Run tests, screenshots (reader settings, book detail); commit `feat(desktop): add reader typography and media detail screens`.

### Task 5: Acceptance, screenshots and gate

**Files:** Modify `desktop_loop.rs` acceptance tests, README; screenshots.

- [ ] Write failing end-to-end controller flow: focus a lane, reorder, batch triage two inbox items, open search, open a book, update pages, edit project notes, complete; assert store and selection.
- [ ] Run `just gate`, `RUSTFLAGS='-D warnings' cargo check --workspace --all-targets --all-features`; record coverage; capture screenshots of focus/search/book detail/reader settings.
- [ ] Update README (keys, focus, batch triage, search, detail screens); commit `test: M6 desktop acceptance and gates`.

## Coverage and Handoff

Tasks 1–2 make the queue steerable; Task 3 makes it navigable; Task 4 covers all media and typography; Task 5 proves it. Calendar awareness is the next milestone, followed by the queued visual redesign/packaging task.
