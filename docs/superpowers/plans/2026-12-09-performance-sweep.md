# Performance and efficiency sweep

Bryan asked for a full sweep for efficiency, architecture and performance improvements
(2026-12-09), then said "Go ahead" on the proposed batches. Four read-only audits (store;
desktop; api/cli/mcp/extract; Swift/FFI/extension) produced the findings below; each one
was checked against the source before it went into this plan. Nothing here changes
user-visible behaviour except that things get faster and the app idles quietly.

## Batches (one PR each)

Waves: A, B and C are independent and run in parallel. D needs A. E needs D.

### A — `perf/store` (lestuds-store, workspace Cargo.toml)

1. `configure`: `PRAGMA synchronous = NORMAL` (safe under WAL: never corrupts, only the
   last commits can be lost on power loss) and `temp_store = MEMORY`.
2. Migration `0007`: `CREATE INDEX items_state_updated ON items (state, updated_at DESC,
   id DESC)`. `EXPLAIN QUERY PLAN` for the state-filtered list must lose `SCAN items` and
   `USE TEMP B-TREE FOR ORDER BY` (assert it in a test).
3. `Store::list_all_in_state(state) -> Vec<Item>`: one ordered query, no paging.
4. `Store::extraction_states(&[ItemId])` (or one set-returning query) so callers stop
   calling `extraction_state` per row.
5. `claim_job`: peek for a due job on a reader first; take the writer and `BEGIN
   IMMEDIATE` only when one exists. The in-transaction re-check stays, so it is race-safe.
6. Backup: run `VACUUM INTO` (and the `user_version` read) on a reader snapshot, not
   under the writer mutex.
7. Reader pool: `try_lock` the readers starting at the round-robin index; block on the
   start index only when all are busy.
8. `update_item`: `TransactionBehavior::Immediate`, like every other write.
9. `Store::rearm_failed_extractions(now)`: one statement over inbox items instead of the
   desktop's per-item loop (desktop switches to it in D).
10. `prepare_cached` on the hot reads/writes (`get_item_on`, `list_items_on`,
    `append_priority`, lane queries, progress write).
11. Workspace `[profile.release]`: `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`.

### B — `perf/api-worker` (lestuds-api, lestuds-extract)

1. Store calls in axum handlers go through one `spawn_blocking` helper so a busy SQLite
   write cannot stall the current-thread runtime (every connection, SSE, auth).
2. Extraction worker: when a pass processed a job, loop again immediately; wait on the
   notify/interval only when the queue is empty.
3. `config_store::update_config` and token rotation: disk writes off the runtime thread.
4. `HttpFetcher` holds one `ureq::Agent` (connection/TLS reuse); avoid the extra
   `from_utf8_lossy(..).into_owned()` copy when the bytes are valid UTF-8.
5. Extraction parses less: tracking pixels are dropped inside the ammonia pass instead of
   a separate parse+serialize; text is built once from the cleaned output; the ammonia
   `Builder` setup that doesn't depend on `base` is built once; `is_whole_document` stops
   lowercasing the whole article. Output must stay byte-identical on the existing
   fixtures.

### C — `perf/swift-lists` (apps/macos only)

1. `LazyVStack` for the Inbox, Library, Review and Palette row lists (stable `id: \.id`
   already).
2. Reader: keep the eager `VStack` (scroll restore and progress depend on full content
   height) but make each block an `Equatable` view and memoise its `AttributedString`.
3. Cache `NSImage.laneSwatch` by colour (and size).
4. One shared `JSONEncoder` for `Command.encoded()`.

### D — `perf/desktop-refresh` (lestuds-desktop; needs A)

1. Jobs reuse the controller's `DesktopService`/`Arc<Store>` instead of
   `DesktopService::open(&home)` (five SQLite opens + migrate check per job).
2. Refresh: load queued/reading/done once via `list_all_in_state`, derive bench, library
   and inbox from it; bulk extraction states instead of per-row queries.
3. Startup: `rearm_failed_extractions` uses the store's single statement and runs as a job
   after the first frame, not inside `Controller::open` on the core thread.
4. Idle wakeups: the `ChangeInbox` and `PairingInbox` threads block on their receivers and
   send to the core channel; drop the 100 ms `ChangePoll` timer (keep a 1 s timer only
   while a pairing countdown is visible).
5. `search_text`: a pure text echo that Swift already holds does not set `changed`; only
   derived changes (debounced results, validation) push.

### E — `perf/reader-push` (lestuds-desktop app/runtime + view, lestuds-ffi, Swift; needs D)

1. The reader's article blocks cross the FFI once per opened document, not on every push:
   blocks are shared (`Arc`) and sent only when the document id/revision changes; later
   pushes carry progress and chrome. Swift keeps the last blocks for that id.
2. `deliver` compares `ViewState` values (`PartialEq`) instead of serialised strings.

## Verification

Each PR: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -D warnings`,
workspace tests (the CLI integration tests fail while the installed app holds port 8765 —
pre-existing), and for C/E `cd apps/macos && swift build && swift test` plus
`cargo test -p lestuds-desktop --test swift_generated`. Merge, then `just install` and
relaunch the stable app.

## Deferred (not in these batches)

- Split `controller.rs` (6.2k lines) by screen; move `DesktopService` out of `Controller`;
  `pub(crate)` most of `lestuds-desktop`'s surface.
- `lestuds-wire` crate shared by api/cli/mcp.
- Replace `readability` 0.3 (second html5ever stack) with a scraper-based extractor.
- One extraction path: desktop triggers the API worker instead of its own pass.
- FTS maintenance by `rowid` / external-content FTS (body stored three times).
- Theme codegen (`theme.rs`, `theme_swift.rs`, `titlebar.rs`) behind a feature/xtask.

## Follow-ups (Bryan: "go ahead with the follow ups then", 2026-12-09)

Wave 1 (parallel, disjoint crates): F, G, H, J. Wave 2: I and K (both touch
lestuds-desktop after F lands).

### F — `refactor/controller-split` (lestuds-desktop)

Split `controller.rs` into `controller/` submodules along its real seams (refresh and
tickets, inbox, bench, library, reader, detail, review, search palette, calendar bridge,
keys), as sibling `impl Controller` blocks with the types moving beside their screen.
`Controller` stops owning `DesktopService`: `AppState` holds the shared service handle and
passes it to jobs, so the controller is pure state. No behaviour change; public paths that
tests import keep working through re-exports.

### G — `refactor/wire-crate` (new lestuds-wire; api, cli, mcp)

A `lestuds-wire` crate holds the HTTP request/response DTOs, the error envelope and a thin
`ureq` client (bearer, timeouts, error mapping). `lestuds-api` serializes the same types;
the CLI and MCP drop their copies. Wire JSON stays byte-compatible (existing API tests and
the extension contract tests are the guard).

### H — `refactor/extract-readability` (lestuds-extract)

Replace `readability` 0.3 (the only user of the old html5ever 0.26 stack) with an extractor
on the existing scraper/html5ever 0.40 tree, either a maintained crate that shares that
stack or a small in-house scorer. Extraction quality on the fixtures must be equal or
better; the characterization golden is re-blessed with every diff explained in the PR.
`cargo tree -d` must no longer show html5ever 0.26.

### J — `perf/fts-rowid` (lestuds-store)

FTS rows keyed by integer rowid (the item's rowid) so delete/update/snapshot are point
lookups instead of index scans. Migration rebuilds `item_fts` from current data. Drop the
third copy of body text if snippets still work (contentless-delete or external content);
otherwise keep content and record why.

### I — `refactor/one-extraction-path` (lestuds-desktop, lestuds-api; after F)

The desktop's manual Extract/Retry trigger the hosted API's `ExtractionWorker` (same gate)
and wait for its result instead of running their own `run_worker` pass, so there is one
extraction loop.

### K — `refactor/theme-codegen` (lestuds-desktop; after F)

`theme.rs`/`theme_swift.rs`/`titlebar.rs` generator code moves out of the shipped library
(feature-gated or an xtask-style crate); only `lane_colour` and the reader line-height
constant stay in the app path. `swift_generated` keeps checking `Theme.swift`. Stale
"GPUI" comments go.

## SDD ledger

- 2026-12-09: Scope is the four batches Bryan approved (store, desktop refresh+push,
  API+worker, Swift laziness); the push split is its own batch E because it spans Rust and
  Swift. Tier-3 refactors are deferred and reported, not done.
- 2026-12-09: Reader stays an eager `VStack`; laziness there would break fraction-based
  scroll restore. Equatable blocks give most of the win.
- 2026-12-09: `synchronous = NORMAL` accepted: WAL makes it corruption-safe; the local
  read-later data can lose at most the last commits on power loss.
- 2026-12-09 (implementation rulings, PRs #56–#60):
  - C: the palette list stays an eager `VStack` (bounded by the search limit, and its height
    is measured from content); Inbox, Library and Review boards are lazy.
  - A: `rearm_failed_extractions` is one `UPDATE … RETURNING` plus job inserts in a single
    IMMEDIATE transaction. Backup checks `user_version` before and after `VACUUM INTO` on the
    reader (VACUUM cannot run inside an explicit transaction). `prepare_cached` needs
    rusqlite's `cache` feature.
  - B: tracking pixels whose `src` mentions "tracking" still need the raw-`src` pre-pass
    (ammonia rewrites or strips `src` before any filter sees it), so it runs only when the
    fragment contains "tracking"; 1×1 pixels are dropped in the single post-clean parse.
    The sanitizer is built per call with `RewriteWithBase` (no thread-local base). A
    characterization golden pins extraction output byte for byte.
  - D: forwarding threads (changes, pairing, worker status) block on their sources and wake
    the core; the 100 ms `ChangePoll` timer and 25 ms sleep loops are gone (measured: 0 idle
    wakeups). The pairing countdown is a 1 s sleep inside the pairing thread while a prompt
    shows. Add-sheet, estimate, lane and settings text fields keep pushing per keystroke:
    they drive validation and enabled state.
  - E: the push envelope opens `{"kind":"state","coalesce":<bool>,…}`; `coalesce` is false
    for frames with effects or a reader body. `ReaderView` carries `documentKey` and
    `blocks` only when the document changed (`Delivery` in `app/runtime.rs`); Swift keeps the
    body per key.
  - `freshness_e2e::timed_out_command_fails_with_a_redacted_tail_and_allows_a_retry` is a
    pre-existing timing flake under heavy load (2 s fixture deadline) on main as well.
- 2026-12-09 (follow-ups): `lestuds-desktop`'s `pub` surface stays: the integration tests
  under `crates/lestuds-desktop/tests/` import it, so `pub(crate)` narrowing would mean
  moving those tests; not worth it. K removes the generator code instead.
- 2026-12-09 (I): one extraction path. `WorkerTrigger::run_until_idle` (lestuds-api) wakes the loop and blocks until a pass that began after the request finds the queue empty, returning the accumulated `WorkerReport`; with no loop attached it drains inline via `run_worker_gated`. Desktop Extract/Retry call it; `extract_worker*` and the duplicate gated orchestration are gone, as is `MAX_EXTRACTION_JOBS` (the queue is drained, not capped at 4).
- 2026-12-09 (M1, `perf/swift-render`): the reader is virtualised after all, which supersedes
  the earlier "stays an eager `VStack`" ruling. Top-level blocks render in a `LazyVStack` with
  index ids and `scrollTargetLayout`; the lazy stack's content height is an estimate, so
  progress and restore are block-anchored instead of height-fraction: `ReaderBlockMap` weights
  each block by text length (+60 floor; headings x2), progress = weighted fraction above the
  top visible block's top edge (each block reports, via `onGeometryChange`, only while it
  straddles the viewport top), restore = `scrollTo(id:anchor:.top)` for the block holding the
  stored fraction. Position inside a block is not restored (block granularity, 0.2% of a
  500-block article). Offset 0 reports 0 and the true bottom reports 1 (read off the offset).
  Rust is unchanged (fraction in, fraction out). `ReaderScroll` keeps the offset-based path for
  articles without blocks (placeholder, error page) so the old restore/fit tests hold. Scroll
  bookkeeping moved into a reference `ReaderScrollBox` so a tick no longer invalidates the
  reader body. Nested blocks (list items, quotes) stay eager.
- 2026-12-09 (M1): `TooltipKey` is published only while a tooltip shows, from a conditional
  `.background` child (the control's identity does not change). One `JSONDecoder` per store.
  Settings content is a `LazyVStack`.
- 2026-12-09 (M1, malloc): `MallocSpaceEfficient=1` via `LSEnvironment` in the bundle's
  Info.plist (takes effect when launched through LaunchServices, not a bare exec). Measured in
  the real app over a driven session: footprint after browsing 77-79 MB -> 34/34/51 MB, idle
  59 -> 37, latency neutral over three runs each (no 196 ms outlier). `malloc_zone_pressure_relief`
  (off-main, 2 s after the last push and on resign-active) was tried and gave no footprint gain
  (81 vs 79 MB without), so it was removed.
- 2026-12-09 (M2, `perf/list-deltas`): list rows travel once.
  - `Delivery` (via `app/rows.rs`, `HeldRows`) names the rows of Library, Inbox, Bench and
    Review with `rowsKey` (a 64-bit digest of the rows with cursor state removed) and leaves
    `rows`/`board`/`suggestions`+`verdicts` empty while the front end holds that key. Empty
    list = empty key = Swift clears what it holds. A frame that carries rows has
    `coalesce:false`; a failed encode marks nothing delivered; `last` no longer holds rows
    (saves memory), the key and cursor fields stand in for them in the repeat-frame check.
  - Ruling: held keys persist while a list is off screen (both sides), so a tab visit costs
    nothing if the rows did not change; the spec's "anything that clears the list clears the
    held key" is applied to the empty list only. A changed list gets a new key, so a stale
    hold cannot be shown.
  - Ruling: the cursor travels beside the rows, not in them: `selectedId` (Library, Bench),
    `cursorId` + `cursorDelete` + `cursorDeleteHint` (Inbox), `selectedSuggestionId` +
    `selectedVerdictId` (Review). Swift (`HeldRows.swift`) lays them over the held rows.
    Review's armed-confirm state stays in the cards (content): arming resends the cards once.
    Inbox `inBatch` is content: batch toggles resend the inbox rows.
  - Ruling: a cursor frame is about 2.4 KB on the seeded home (8 lanes), not under 2 KB: the
    rest is chrome, the lane chips with their ids, the kind and estimate menus and the hints.
    Shrinking that means splitting static menus out of every frame; not done here.
  - Triage: the first push (about 2.4 KB, coalescable) clears the previous Undo banner as the
    command starts; the second carries the result. Only the second changes the list, so
    the 96 KB crosses once instead of twice. Not collapsed to one push: the first is cheap
    and is what dismisses the old banner immediately.
  - Worker pools: `JobLabel::is_slow` (Extract, AddPreview, SectionCommand, ReviewTrigger,
    CalendarPrefill, CalendarOptIn, Backup*) runs on `SLOW_WORKERS = 2` threads; everything
    else on the existing 4. If the slow pool cannot start its jobs share the quick one.
    Per-worker tokio runtimes are built on the first async job.
  - SQLite: `cache_size = -128` KiB per connection and 2 readers instead of 4. Measured with
    the perf harness at cache 2000 KiB vs 128 KiB (same code otherwise): no latency
    difference beyond run-to-run noise on any interaction, so 128 KiB won over 256/512
    (footprint: idle core 13 MB default, 8.7 at 512, 8.1 at 256, 7.4 at 128, 7.3 at 64). The
    >= 8 MB idle target is not reached by SQLite alone: idle falls 13 -> 7.3 MB (-5.7);
    the floor is the bare process (2 MB) plus infrastructure (3 MB) plus the controller's
    in-memory lists.
- 2026-12-09 (final measurement, installed release build after #71/#72, seeded 3,000-item
  home, `LESTUDS_PERF_DRIVE`, send to main-loop idle): slowest interaction is a first tab
  visit carrying the Library rows, 53 ms p50 / 104 ms max; close reader 68/79; search
  toggle 88; j/k 7/30; reader scroll tick 4.7/18.6; library filter 26/30. Nothing over
  200 ms (budget) or 150 ms (headroom). First frame after launch 244 ms. Footprint after
  the drive 54 MB (was 112 MB, peak 282 MB); Bryan's real home idle 36 MB (was 39–43).
