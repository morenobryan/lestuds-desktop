# lestuds M1 — Spine Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A headless lestuds core: domain model, ranking rules, SQLite store with full-text search, article/PDF extraction with retries, and a CLI that can add, list, search and triage items.

**Architecture:** A Cargo workspace with four crates. `lestuds-core` is pure domain logic (no IO, no UI). `lestuds-store` owns SQLite, migrations, FTS5 and the job queue. `lestuds-extract` fetches and converts pages to stored text. `lestuds-cli` is the `lestuds` binary and speaks directly to the store in this milestone; the HTTP API arrives in M3. No GPUI dependency exists yet.

**Tech Stack:** Rust 2021, `rusqlite` (bundled SQLite, WAL, FTS5), `time`, `uuid`, `serde`, `url`, `ammonia`, `readability`, `pdf-extract`, `ureq`, `clap`. Tests use `proptest`, `insta`, `assert_cmd`, `tempfile`, `tiny_http`, `printpdf` (PDF fixture generation).

**Spec:** `docs/superpowers/specs/2026-11-25-lestuds-design.md`

## Global Constraints

- Rust edition 2021, stable toolchain, `unsafe_code = "forbid"`.
- Clippy `all`, `pedantic`, `nursery` at `deny`, plus `unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `todo`, `unimplemented`, `dbg_macro`, `print_stdout`, `print_stderr` at `deny`; `RUSTFLAGS="-D warnings"` in CI. Test code may relax the panic/unwrap family via a crate-root `#![cfg_attr(test, allow(...))]`; production paths may not. `print_stdout`/`print_stderr` are allowed only in `lestuds-cli`, with a comment at the crate root.
- `cargo fmt --check` and `cargo deny check` are part of the gate.
- Tests never touch the network; extraction is tested against captured fixtures and a local test server.
- Clock and id generation are injected traits (`Clock`, `IdGen`); no test reads the wall clock for assertions.
- SQLite: WAL mode, `busy_timeout = 5000` ms, `foreign_keys = ON`.
- Data directory resolves from `LESTUDS_HOME`, default `~/Library/Application Support/lestuds/`.
- Fetch limits: 5 MB body cap, 15 s timeout. Reading speed: 230 words per minute.
- `lestuds-core` line coverage ≥ 90% at the milestone gate.
- Acceptance for this milestone (spec §15): add a URL from the terminal, text is extracted, search finds a phrase inside it, and the item lands in the inbox.

## Review Focus

1. **Unfetchable URL** (404, timeout, non-HTML): `add` must still persist the item in the inbox with `extraction_status = failed`, report it, and exit 0 — the capture succeeded even if the fetch did not.
2. **Duplicate capture** (same article with `utm_*` params or a trailing slash): one item exists and the second `add` prints `already saved: <id>`; it must not create a second row.
3. **Ordering at lane edges and exhausted gaps**: inserting at head/tail or between items whose priority gap is below the epsilon must never reorder other items, and must trigger a lane renumber instead of returning a duplicate priority.
4. **Hostile input**: non-UTF8 bytes, HTML with no article body, and bodies over 5 MB must not panic, exhaust memory, or block search by title.
5. **Time boundaries**: an item snoozed until exactly `now` is eligible, and time-fit treats an estimate equal to the available minutes as a fit. Fixed-clock tests, no sleep.

---

## File Structure

```
Cargo.toml                          workspace, members, workspace lints
rust-toolchain.toml                 stable + rustfmt, clippy, llvm-tools-preview
justfile                            check, fmt, clippy, test, deny, coverage
deny.toml                           advisories, licences, bans
.github/workflows/ci.yml            fmt + clippy + test + deny + core coverage
crates/lestuds-core/
  src/lib.rs                        re-exports, crate-level lint config
  src/id.rs                         ItemId, SectionId, JobId newtypes; IdGen
  src/clock.rs                      Clock trait, SystemClock
  src/error.rs                      CoreError
  src/item.rs                       Item, NewItem, Medium, ItemState, ExtractionStatus
  src/section.rs                    Section, SectionKind
  src/state.rs                      ItemEvent, next_state, apply
  src/priority.rs                   priority_between, rebalance
  src/url.rs                        canonicalize, title_key, titles_similar
  src/ranking.rs                    Place, Moment, eligibility, compose, Bench
  src/text.rs                       reading_minutes
  tests/entities.rs                 unit tests for task 2
  tests/state_machine.rs            unit + property tests for task 3
  tests/priority.rs                 property tests for task 4
  tests/url.rs                      property tests for task 5
  tests/ranking.rs                  golden + property tests for task 6
crates/lestuds-store/
  src/lib.rs                        Store, reader pool, pragmas, migrate
  src/migrations/0001_init.sql      sections, items, content, fts, jobs
  src/sections.rs                   section queries
  src/items.rs                      item queries, filters, keyset cursors
  src/content.rs                    content + FTS maintenance + search
  src/jobs.rs                       enqueue/claim/complete/fail
  src/error.rs                      StoreError
  tests/store.rs                    integration tests, temp databases
crates/lestuds-extract/
  src/lib.rs                        Extracted, Limits, re-exports
  src/fetch.rs                      Fetcher trait, HttpFetcher, FetchError
  src/html.rs                       extract_html, sanitize, metadata
  src/pdf.rs                        extract_pdf
  src/worker.rs                     run_worker
  tests/fixtures/article.html       readable article with nav, ads, script, unicode
  tests/fixtures/empty.html         no article body
  tests/extract_html.rs             snapshot tests
  tests/extract_pdf.rs              generated-PDF test
  tests/worker.rs                   fake fetchers, retry and dead-letter tests
crates/lestuds-cli/
  src/main.rs                       clap parsing, dispatch, LESTUDS_HOME
  src/paths.rs                      data dir, database path
  src/commands/add.rs               add, duplicate handling, worker drain
  src/commands/list.rs              list with filters
  src/commands/search.rs            search output
  src/commands/triage.rs            inbox → queued
  tests/cli.rs                      assert_cmd tests for each command
  tests/e2e.rs                      local fixture server, full add → search path
```

---

### Task 1: Workspace, strict lints, and the quality gate

**Files:**
- Create: `Cargo.toml`, `rust-toolchain.toml`, `justfile`, `deny.toml`, `.gitignore`, `.github/workflows/ci.yml`
- Create: `crates/lestuds-core/Cargo.toml`, `crates/lestuds-core/src/lib.rs`, `crates/lestuds-store/Cargo.toml`, `crates/lestuds-store/src/lib.rs`, `crates/lestuds-extract/Cargo.toml`, `crates/lestuds-extract/src/lib.rs`, `crates/lestuds-cli/Cargo.toml`, `crates/lestuds-cli/src/main.rs`
- Test: `crates/lestuds-core/tests/smoke.rs`

**Interfaces:**
- Produces: `lestuds_core::version() -> &'static str`; the `just check` task every later task runs.

- [ ] **Step 1: Write the failing test**

```rust
// crates/lestuds-core/tests/smoke.rs
#[test]
fn version_matches_crate_metadata() {
    assert_eq!(lestuds_core::version(), env!("CARGO_PKG_VERSION"));
}
```

- [ ] **Step 2: Run it to verify it fails**

Run: `cargo test -p lestuds-core`
Expected: error that `lestuds-core` is not a package in this workspace.

- [ ] **Step 3: Scaffold the workspace and gates**

Create the workspace with the four members above, each as an empty library (and `lestuds` binary named in `[[bin]]` for the CLI crate). Workspace lints exactly as listed in Global Constraints. `lestuds-cli/src/lib.rs` is not needed; instead add `#![allow(clippy::print_stdout, clippy::print_stderr)] // CLI output` at the top of `main.rs`.

`justfile`:

```
check: fmt clippy test deny
fmt:   cargo fmt --all --check
clippy: cargo clippy --workspace --all-targets -- -D warnings
test:  cargo test --workspace --all-features
deny:  cargo deny check
coverage: cargo llvm-cov --workspace -p lestuds-core --fail-under-lines 90
```

`deny.toml`: advisories deny, `multiple-versions = "warn"`, wildcards deny, unknown registries deny, licences allow `MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, Unicode-3.0, MPL-2.0`.

CI runs on `macos-14`: toolchain install, `cargo fmt --check`, `cargo clippy ...`, `cargo test`, `cargo deny check`, `cargo llvm-cov -p lestuds-core --fail-under-lines 90`.

Implement `version()` as `env!("CARGO_PKG_VERSION")`.

- [ ] **Step 4: Run the gate**

Run: `just check`
Expected: fmt clean, clippy clean, 1 test passing, deny clean.

- [ ] **Step 5: Commit**

```bash
git init
git add -A
git commit -m "chore: scaffold lestuds workspace with strict lints and gates"
```

---

### Task 2: Core entities and reading-time estimate

**Files:**
- Create: `crates/lestuds-core/src/{id.rs,clock.rs,error.rs,item.rs,section.rs,text.rs}`
- Modify: `crates/lestuds-core/src/lib.rs`
- Test: `crates/lestuds-core/tests/entities.rs`

**Interfaces:**
- Produces: `ItemId`, `SectionId`, `JobId` (`Copy`, `Eq`, `Hash`, `Serialize`, `Deserialize`, `Display`, `FromStr`, with `new()`), `Clock`/`SystemClock`, `IdGen`/`UuidGen`, `Section { id, name, kind, position, is_focus }`, `SectionKind`, `Item`, `NewItem`, `Medium`, `ItemState`, `ExtractionStatus`, `Item::new(...)`, `reading_minutes(words: u32) -> u32`.
- Consumes: nothing.

- [ ] **Step 1: Write the failing tests**

```rust
// tests/entities.rs
use lestuds_core::*;

#[test]
fn new_item_without_section_lands_in_inbox() {
    let item = Item::new(
        ItemId::new(),
        NewItem { url: Some("https://example.com/a".into()), title: "A".into(),
                  medium: Medium::Article, section_id: None, est_minutes: None },
        "2026-11-25T10:00:00Z".parse().expect("timestamp"),
    ).expect("valid item");
    assert_eq!(item.state, ItemState::Inbox);
    assert_eq!(item.progress, 0.0);
    assert_eq!(item.extraction_status, ExtractionStatus::Pending);
}

#[test]
fn new_item_with_section_is_queued() {
    // same as above but section_id: Some(SectionId::new())
    // expects ItemState::Queued
}

#[test]
fn url_is_required_for_consumable_media() {
    // Medium::Video with url: None must return Err(ItemError::UrlRequired)
}

#[test]
fn blank_title_is_rejected() {
    // title "   " must return Err(ItemError::EmptyTitle)
}

#[test]
fn item_round_trips_through_json() {
    // serde_json to_value + from_value; state serializes as "inbox", medium as "article"
}

#[test]
fn reading_minutes_rounds_up_at_230_wpm() {
    assert_eq!(reading_minutes(0), 1);
    assert_eq!(reading_minutes(230), 1);
    assert_eq!(reading_minutes(231), 2);
    assert_eq!(reading_minutes(2300), 10);
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-core --test entities`
Expected: FAIL, unresolved imports.

- [ ] **Step 3: Implement the types**

`Item` has exactly the fields in spec §6.2, with `added_at`/`updated_at` set to the passed timestamp, `priority` defaulting to `1.0`, `progress` `0.0`, `snoozed_until: None`, `word_count: None`, `notes: None`, `last_opened_at: None`, `started_at: None`, `finished_at: None`, `total_pages: None`, `position_hint: None`, `total_minutes: None`. `Item::new` trims the title, rejects empty, requires a URL for `Article | Paper | Video`, and derives `Inbox` when `section_id` is `None` or `Queued` when it is `Some`. All enums use `#[serde(rename_all = "snake_case")]`. Timestamps are `time::OffsetDateTime`, serialized RFC 3339.

`reading_minutes(words)` = `max(1, ceil(words / 230))` using integer math.

- [ ] **Step 4: Run and verify pass**

Run: `cargo test -p lestuds-core --test entities`
Expected: all tests pass.

- [ ] **Step 5: Commit**

```bash
git add crates/lestuds-core
git commit -m "feat(core): entities, ids, clock, reading-time estimate"
```

---

### Task 3: Item state machine

**Files:**
- Create: `crates/lestuds-core/src/state.rs`
- Modify: `crates/lestuds-core/src/lib.rs`
- Test: `crates/lestuds-core/tests/state_machine.rs`

**Interfaces:**
- Consumes: `Item`, `ItemState`, `SectionId`, `Clock`.
- Produces: `ItemEvent { Triage, Open, PutBack, Complete, Archive, Unarchive, Reopen, ToInbox }`, `next_state(current: ItemState, event: ItemEvent) -> Result<ItemState, TransitionError>`, `apply(item: &mut Item, event: ItemEvent, now: OffsetDateTime) -> Result<(), TransitionError>`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn inbox_triage_moves_to_queued() { /* next_state(Inbox, Triage) == Ok(Queued) */ }

#[test]
fn triage_without_section_is_rejected() { /* apply on an item with section None => Err(MissingSection) */ }

#[test]
fn opening_sets_reading_and_last_opened() { /* apply(Open) sets state Reading and last_opened_at == now */ }

#[test]
fn put_back_returns_to_queued() { /* Reading --PutBack--> Queued */ }

#[test]
fn done_reopens_to_queued() { /* Done --Reopen--> Queued, finished_at cleared */ }

#[test]
fn illegal_transitions_are_errors() { /* Inbox --Complete--> Err(Illegal), Archived --Open--> Err(Illegal) */ }

proptest! {
    #[test]
    fn every_state_and_event_is_total(s in arb_state(), e in arb_event()) {
        // next_state never panics; Ok implies the state is one of the five
    }

    #[test]
    fn apply_is_only_reachable_from_matching_state(s in arb_state(), e in arb_event()) {
        // apply on a fresh item in state s either errors or leaves a legal state
    }
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-core --test state_machine`
Expected: FAIL, `next_state` not found.

- [ ] **Step 3: Implement transitions**

Table from spec §6.2. `apply` updates `updated_at` always, sets `last_opened_at` on `Open`, sets `started_at` on first `Open`, sets `finished_at` on `Complete`, clears it on `Reopen`, and clears `snoozed_until` on `Triage` and `Reopen`. A `Triage` from `Inbox` requires `section_id.is_some()`, else `MissingSection`. `ToInbox` sets `state = Inbox` and `section_id = None`.

- [ ] **Step 4: Run and verify pass**

Run: `cargo test -p lestuds-core --test state_machine`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add crates/lestuds-core
git commit -m "feat(core): item state machine with property tests"
```

---

### Task 4: Fractional priority

**Files:**
- Create: `crates/lestuds-core/src/priority.rs`
- Modify: `crates/lestuds-core/src/lib.rs`
- Test: `crates/lestuds-core/tests/priority.rs`

**Interfaces:**
- Produces: `pub const TAIL_STEP: f64 = 1024.0;`, `PriorityError { Exhausted, InvalidOrder, NonFinite }`, `priority_between(prev: Option<f64>, next: Option<f64>) -> Result<f64, PriorityError>`, `rebalance(count: usize) -> Vec<f64>`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn first_item_gets_unit_priority() {
    assert_eq!(priority_between(None, None), Ok(1.0));
}

#[test]
fn tail_and_head_appends() {
    assert_eq!(priority_between(Some(1.0), None), Ok(1.0 + TAIL_STEP));
    assert_eq!(priority_between(None, Some(1.0)), Ok(1.0 - TAIL_STEP));
}

#[test]
fn midpoint_between_two() {
    assert_eq!(priority_between(Some(1.0), Some(2.0)), Ok(1.5));
}

#[test]
fn exhausted_gap_is_reported() {
    let a = 1.0;
    let b = f64::from_bits(a.to_bits() + 1);
    assert_eq!(priority_between(Some(a), Some(b)), Err(PriorityError::Exhausted));
}

#[test]
fn inverted_bounds_are_rejected() {
    assert_eq!(priority_between(Some(2.0), Some(1.0)), Err(PriorityError::InvalidOrder));
}

proptest! {
    #[test]
    fn result_is_strictly_between(prev in any::<f64>(), gap in 1e-6f64..1e6) {
        // skip non-finite; Ok(p) must satisfy prev < p < prev + gap
    }

    #[test]
    fn rebalance_is_strictly_increasing(n in 1usize..200) {
        let v = rebalance(n);
        prop_assert!(v.windows(2).all(|w| w[0] < w[1]));
        prop_assert_eq!(v.len(), n);
    }
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-core --test priority`
Expected: FAIL, unresolved import.

- [ ] **Step 3: Implement**

`priority_between` returns `1.0` for `(None, None)`; `prev + TAIL_STEP` for `(Some, None)`; `next - TAIL_STEP` for `(None, Some)`; otherwise validates `prev < next` and finite inputs, computes the midpoint, and returns `Exhausted` when the midpoint equals either bound. `rebalance(n)` returns `1.0, 2.0, … n as f64`.

- [ ] **Step 4: Run and verify pass**

Run: `cargo test -p lestuds-core --test priority`
Expected: all pass, including the property tests with shrinking.

- [ ] **Step 5: Commit**

```bash
git add crates/lestuds-core
git commit -m "feat(core): fractional priority with exhaustion detection"
```

---

### Task 5: URL canonicalization and duplicate detection

**Files:**
- Create: `crates/lestuds-core/src/url.rs`
- Modify: `crates/lestuds-core/src/lib.rs`
- Test: `crates/lestuds-core/tests/url.rs`

**Interfaces:**
- Produces: `CanonicalUrl { url: String, key: String, host: String }`, `UrlError`, `canonicalize(raw: &str) -> Result<CanonicalUrl, UrlError>`, `title_key(title: &str) -> Vec<String>`, `titles_similar(a: &str, b: &str) -> bool`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn tracking_params_are_stripped() {
    let a = canonicalize("https://Example.com/Post/?utm_source=x&utm_medium=y#top").expect("url");
    let b = canonicalize("https://example.com/Post").expect("url");
    assert_eq!(a.key, b.key);
    assert_eq!(a.url, "https://example.com/Post");
    assert_eq!(a.host, "example.com");
}

#[test]
fn meaningful_query_params_are_kept_and_sorted() {
    let c = canonicalize("https://x.dev/a?b=2&a=1").expect("url");
    assert_eq!(c.url, "https://x.dev/a?a=1&b=2");
}

#[test]
fn fragments_and_default_ports_are_dropped() {
    assert_eq!(canonicalize("http://x.dev:80/a#frag").expect("url").url, "http://x.dev/a");
}

#[test]
fn non_http_schemes_are_rejected() {
    assert!(canonicalize("javascript:alert(1)").is_err());
    assert!(canonicalize("file:///etc/passwd").is_err());
    assert!(canonicalize("not a url").is_err());
}

#[test]
fn similar_titles_collide_despite_punctuation() {
    assert!(titles_similar("Why Agents Fail: At Scale!", "why agents fail at scale"));
    assert!(!titles_similar("Why agents fail at scale", "A short history of SQLite"));
}

proptest! {
    #[test]
    fn canonicalization_is_idempotent(raw in "https?://[a-z]{3,10}\\.dev(/[a-z0-9-]{1,12}){0,3}") {
        // canonicalize(raw) then canonicalize(result.url) yields the same key
    }

    #[test]
    fn title_key_is_order_independent(a in "[A-Za-z ]{5,40}", b in "[A-Za-z ]{5,40}") {
        // title_key(format!("{a} {b}")) == title_key(format!("{b} {a}")) as a set
    }
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-core --test url`
Expected: FAIL, unresolved import.

- [ ] **Step 3: Implement**

Use the `url` crate. Lowercase scheme and host; drop default ports, fragments, credentials and trailing slash on non-root paths; remove a fixed tracking list (`utm_*`, `fbclid`, `gclid`, `mc_cid`, `mc_eid`, `ref`, `source`); sort remaining query pairs; percent-encode consistently. `key` is the canonical string. `title_key` lowercases, maps non-alphanumerics to spaces, drops stopwords (`a an the of to and or in on for with at by from is are was were be been`), sorts and dedupes tokens. `titles_similar` is `|A ∩ B| / |A ∪ B| >= 0.9` over title keys, false when either set is empty.

- [ ] **Step 4: Run and verify pass**

Run: `cargo test -p lestuds-core --test url`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add crates/lestuds-core
git commit -m "feat(core): URL canonicalization and title similarity"
```

---

### Task 6: Bench eligibility and composition

**Files:**
- Create: `crates/lestuds-core/src/ranking.rs`
- Modify: `crates/lestuds-core/src/lib.rs`
- Test: `crates/lestuds-core/tests/ranking.rs`

**Interfaces:**
- Consumes: `Item`, `ItemState`, `Medium`, `Section`, `SectionId`.
- Produces: `Place { Desk, Phone, Bed }`, `Moment { minutes: Option<u32>, place: Place, section: Option<SectionId> }`, `PlacePolicy` (+ `Default`), `medium_fits_place`, `is_eligible(item: &Item, moment: &Moment, now: OffsetDateTime, policy: &PlacePolicy) -> bool`, `compose(items: &[Item], sections: &[Section], moment: &Moment, now: OffsetDateTime, policy: &PlacePolicy) -> Bench`, `Bench { entries: Vec<BenchEntry>, excluded_by_place: usize, snoozed: usize }`, `BenchEntry { item_id: ItemId, section_id: SectionId, reason: RankReason }`, `RankReason { Reading, KnownFit, UnknownEstimate }`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn focus_lane_leases_two_slots_then_one_per_lane() {
    // sections: focus "ai" (pos 0), "sf" (pos 1), "bed" (pos 2)
    // 4 eligible items per lane, all known fits, 30 min, desk
    // expect ids: ai[0], ai[1], sf[0], bed[0], then ai[2]
    // exactly 5 entries
}

#[test]
fn reading_items_precede_queued_in_their_lane() {
    // one reading item opened most recently + three queued higher priority
    // expect the reading item first in that lane
}

#[test]
fn reading_items_are_ordered_by_most_recently_opened() {
    // two reading items, last_opened_at 10:00 and 11:00 => 11:00 first
}

#[test]
fn section_filter_returns_only_that_lane() {
    // moment.section = Some(sf) => every entry.section_id == sf
}

#[test]
fn place_filter_counts_excluded_items() {
    // Moment { place: Phone }, a 45-minute paper (desk only)
    // => not in entries, excluded_by_place == 1
}

#[test]
fn time_fit_is_inclusive_at_the_boundary() {
    // est_minutes == 30, Moment { minutes: Some(30) } => eligible
}

#[test]
fn snooze_boundary_is_eligible_at_exactly_now() {
    // snoozed_until == now => eligible; now + 1ns => excluded and counted
}

#[test]
fn unknown_estimates_rank_below_known_fits_within_a_lane() {
    // lane has unknown-est first by priority, known-est second
    // expect known-est first, unknown second with RankReason::UnknownEstimate
}

proptest! {
    #[test]
    fn composition_is_bounded_and_unique(
        items in prop::collection::vec(arb_item(), 0..40),
        focus in prop::option::of(0usize..3),
        minutes in prop::option::of(0u32..120),
    ) {
        // len <= 5; no duplicate item ids; every entry eligible
    }

    #[test]
    fn temporary_eligibility_is_monotonic(
        item in arb_item(), m1 in 0u32..120, m2 in 0u32..120,
    ) {
        // if eligibile at m1 and m2 > m1 then eligible at m2 (minutes = Some)
    }
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-core --test ranking`
Expected: FAIL, unresolved import.

- [ ] **Step 3: Implement**

Eligibility exactly as spec §6.3: state in `{Queued, Reading}`, not snoozed (`snoozed_until > now` excludes; equal is eligible), place policy allows the medium, and `minutes` is `None` or `est_minutes` is `None` or `est_minutes <= minutes`. Ineligible-by-place items increment `excluded_by_place`; snoozed items increment `snoozed` and are not otherwise reported.

Lane order inside a lane: `Reading` first ordered by `last_opened_at` descending (ties by id), then `Queued` split into known and unknown estimates, each ordered by `priority` ascending (ties by id).

Composition: filter by section when set; else take 2 from the focus lane (if any) in lane order, then 1 from each other lane in `Section.position` order, then round-robin one more per lane repeatedly until 5 or exhausted. Never duplicate an item.

- [ ] **Step 4: Run and verify pass**

Run: `cargo test -p lestuds-core --test ranking`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add crates/lestuds-core
git commit -m "feat(core): bench eligibility, lane ordering and composition"
```

---

### Task 7: Store foundation — pragmas, migrations, reader pool

**Files:**
- Create: `crates/lestuds-store/src/{lib.rs,error.rs}`, `crates/lestuds-store/src/migrations/0001_init.sql`
- Test: `crates/lestuds-store/tests/store.rs`

**Interfaces:**
- Produces: `Store`, `Store::open(path: &Path) -> Result<Store, StoreError>`, `Store::open_in_memory() -> Result<Store, StoreError>` (tests only), `Store::migrate(&mut self) -> Result<(), StoreError>`, `Store::schema_version(&self) -> Result<i64, StoreError>`, `StoreError`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn fresh_database_migrates_to_version_one() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = Store::open(&dir.path().join("t.db")).expect("open");
    assert_eq!(store.schema_version().expect("version"), 0);
    store.migrate().expect("migrate");
    assert_eq!(store.schema_version().expect("version"), 1);
}

#[test]
fn migration_is_idempotent() {
    // migrate twice, schema_version stays 1, no error
}

#[test]
fn wal_and_busy_timeout_are_enabled() {
    // PRAGMA journal_mode == "wal"; PRAGMA busy_timeout == 5000; PRAGMA foreign_keys == 1
}

#[test]
fn fts5_is_available() {
    // CREATE VIRTUAL TABLE probe USING fts5(x) succeeds
}

#[test]
fn concurrent_readers_work_while_writer_is_active() {
    // open file-backed store, hold a write transaction, run a read on another thread
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-store --test store`
Expected: FAIL, no `Store`.

- [ ] **Step 3: Implement**

`Store` holds `writer: Mutex<Connection>` and `readers: Vec<Mutex<Connection>>` (4 connections, round-robin via `AtomicUsize`). `open` sets `journal_mode=WAL`, `busy_timeout=5000`, `foreign_keys=ON` on every connection. Migrations are embedded with `include_str!`, applied in order inside a transaction, tracked with `PRAGMA user_version`.

`0001_init.sql` creates `sections`, `items` (all fields from spec §6.2 with `CHECK ((state = 'inbox') OR (section_id IS NOT NULL))`), `item_content`, `item_fts` (`fts5(item_id UNINDEXED, title, body)`), `jobs`, the indexes from the spec, and `UNIQUE` on `sections.name_key` and `items.url_key`. Partial unique index `one_focus` on `sections(is_focus) WHERE is_focus = 1`.

- [ ] **Step 4: Run and verify pass**

Run: `cargo test -p lestuds-store --test store`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add crates/lestuds-store
git commit -m "feat(store): SQLite foundation, WAL, reader pool, migrations"
```

---

### Task 8: Store — sections

**Files:**
- Create: `crates/lestuds-store/src/sections.rs`
- Modify: `crates/lestuds-store/src/lib.rs`
- Test: `crates/lestuds-store/tests/store.rs` (add module)

**Interfaces:**
- Consumes: `Section`, `SectionId`, `IdGen`, `Clock`.
- Produces: `insert_section(&self, section: &Section) -> Result<(), StoreError>`, `list_sections(&self) -> Result<Vec<Section>, StoreError>`, `ensure_section(&self, name: &str, ids: &mut dyn IdGen, now: OffsetDateTime) -> Result<Section, StoreError>`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn sections_list_in_position_order() { /* positions 2,0,1 => listed 0,1,2 */ }

#[test]
fn duplicate_section_names_are_rejected_case_insensitively() {
    // "AI" then "ai" => Err(StoreError::DuplicateSection)
}

#[test]
fn only_one_focus_section_can_exist() {
    // inserting a second is_focus = true => Err(StoreError::DuplicateFocus)
}

#[test]
fn ensure_section_returns_existing_case_insensitively() {
    // ensure("AI"), ensure("ai") => same id, one row
}

#[test]
fn ensure_section_appends_at_the_end() {
    // existing positions 0,1 => new section position 2
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-store --test store sections`
Expected: FAIL, methods missing.

- [ ] **Step 3: Implement**

Map SQLite unique-constraint violations to `DuplicateSection`/`DuplicateFocus`. `name_key` is the trimmed, lowercased name. `ensure_section` is a read-then-insert inside one write transaction.

- [ ] **Step 4: Run and verify pass**

Run: `cargo test -p lestuds-store --test store`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add crates/lestuds-store
git commit -m "feat(store): section persistence and ensure-by-name"
```

---

### Task 9: Store — items, filters, keyset pagination

**Files:**
- Create: `crates/lestuds-store/src/items.rs`
- Modify: `crates/lestuds-store/src/lib.rs`
- Test: `crates/lestuds-store/tests/store.rs`

**Interfaces:**
- Produces: `ItemFilter { state: Option<ItemState>, section: Option<SectionId>, since: Option<OffsetDateTime>, limit: u32, cursor: Option<Cursor> }`, `Cursor(String)`, `Page { items: Vec<Item>, next: Option<Cursor> }`, `insert_item`, `get_item`, `find_by_url_key`, `list_items(&ItemFilter) -> Result<Page, StoreError>`, `update_item(&Item)`, `lane_items(SectionId) -> Result<Vec<Item>, StoreError>`, `InsertOutcome { Created, Duplicate(ItemId) }`, `renumber_lane(SectionId) -> Result<(), StoreError>`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn duplicate_url_key_returns_existing_id() {
    // insert once => Created; insert again with same url_key => Duplicate(first_id), one row
}

#[test]
fn list_orders_by_updated_at_desc_and_pages_with_cursor() {
    // 5 items, limit 2 => 2 + cursor; second page continues without overlap
}

#[test]
fn list_filters_by_state_and_section() { /* ... */ }

#[test]
fn since_returns_only_newer_items() { /* ... */ }

#[test]
fn lane_items_orders_reading_first_then_priority() {
    // queued p=2, reading last_opened=10:00, queued p=1, reading last_opened=11:00
    // expect reading(11:00), reading(10:00), queued(1), queued(2)
}

#[test]
fn renumber_lane_rewrites_priorities_in_lane_order() {
    // three items with 1.0, 1.0+ulp, 1.0+2ulp => renumber => 1,2,3
}

#[test]
fn inbox_items_have_null_sections() {
    // inserting an inbox item with a section violates the CHECK => error
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-store --test store items`
Expected: FAIL, methods missing.

- [ ] **Step 3: Implement**

Store `priority`/`progress` as REAL, timestamps as RFC 3339 TEXT. `Cursor` is the base64 of `updated_at|id`; the page query is `WHERE (updated_at, id) < (?, ?)` with `updated_at DESC, id DESC`, fetching `limit + 1` to decide `next`. `lane_items` uses the spec's ordering: `state = 'reading'` first by `last_opened_at DESC`, then known estimates by `priority`, then unknown estimates by `priority`.

- [ ] **Step 4: Run and verify pass**

Run: `cargo test -p lestuds-store --test store`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add crates/lestuds-store
git commit -m "feat(store): item persistence, filters and keyset pagination"
```

---

### Task 10: Store — content and full-text search

**Files:**
- Create: `crates/lestuds-store/src/content.rs`
- Modify: `crates/lestuds-store/src/lib.rs`
- Test: `crates/lestuds-store/tests/store.rs`

**Interfaces:**
- Produces: `Content { html: String, text: String, word_count: u32 }`, `put_content(item_id: ItemId, content: &Content)`, `get_content(ItemId) -> Result<Option<Content>, StoreError>`, `SearchHit { item_id: ItemId, title: String, snippet: String, score: f64 }`, `search(&self, query: &str, limit: u32) -> Result<Vec<SearchHit>, StoreError>`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn search_finds_a_phrase_in_the_body() {
    // content text "the bench ranks by the shape of the moment"
    // search("shape of the moment") => hit for that item, snippet contains "shape"
}

#[test]
fn search_finds_title_matches_without_content() {
    // item with no content row, title "Attention Is All You Need"
    // search("attention") => hit
}

#[test]
fn updating_content_replaces_search_body() {
    // put text A, then text B; search("A-token") empty, search("B-token") hits
}

#[test]
fn deleting_an_item_removes_its_fts_rows() {
    // delete via SQL cascade path used by the store; search no longer hits
}

#[test]
fn search_escapes_fts_syntax() {
    // search("AND OR (") returns Ok, no SQL error
}

#[test]
fn put_content_requires_finite_word_count() { /* ... */ }
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-store --test store content`
Expected: FAIL, methods missing.

- [ ] **Step 3: Implement**

`put_content` runs in one transaction: upsert `item_content`, update `items.word_count`, delete the old `item_fts` row (if any) and insert `(item_id, title, body)` with the item's current title. `search` quotes/escapes the user query as an FTS5 phrase per token, joins `item_fts` to `items` for the title, and uses `bm25(item_fts)` with `snippet(item_fts, 2, '[', ']', '…', 12)`.

- [ ] **Step 4: Run and verify pass**

Run: `cargo test -p lestuds-store --test store`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add crates/lestuds-store
git commit -m "feat(store): content storage and FTS5 search"
```

---

### Task 11: Store — job queue

**Files:**
- Create: `crates/lestuds-store/src/jobs.rs`
- Modify: `crates/lestuds-store/src/lib.rs`
- Test: `crates/lestuds-store/tests/store.rs`

**Interfaces:**
- Produces: `JobKind { Extract, FetchMeta }`, `Job { id: JobId, kind: JobKind, item_id: Option<ItemId>, attempts: u32, last_error: Option<String>, run_after: OffsetDateTime }`, `enqueue_job(JobKind, ItemId, now) -> Result<JobId, StoreError>`, `claim_job(now) -> Result<Option<Job>, StoreError>`, `complete_job(JobId)`, `fail_job(JobId, error: &str, now, max_attempts: u32) -> Result<JobOutcome, StoreError>`, `JobOutcome { Retried { run_after }, Dead }`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn claim_returns_a_due_job_and_hides_it_from_the_next_claim() {
    // enqueue at 10:00, claim at 10:00 => Some(job); claim again => None
}

#[test]
fn future_jobs_are_not_claimable() {
    // fail once at 10:00 => run_after 10:00:30; claim at 10:00:10 => None; at 10:00:30 => Some
}

#[test]
fn failure_backs_off_then_dies_at_max_attempts() {
    // attempts 1 => Retried(30s); 2 => Retried(60s); 3 at max => Dead
}

#[test]
fn death_marks_the_item_failed() {
    // after Dead, items.extraction_status == "failed" and last_error is stored
}

#[test]
fn two_threads_claim_disjoint_jobs() {
    // 20 due jobs, two threads on the same file-backed store => no id claimed twice
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-store --test store jobs`
Expected: FAIL, methods missing.

- [ ] **Step 3: Implement**

`claim_job` selects `id FROM jobs WHERE run_after <= ? ORDER BY run_after LIMIT 1`, then updates that row to `run_after = now + 1 hour` (lease) and returns it, all in one write transaction with `UPDATE … RETURNING` if the bundled SQLite supports it, else select-then-update in the transaction. Backoff is `30s * 2^(attempts-1)`. `Dead` sets `items.extraction_status = 'failed'`.

- [ ] **Step 4: Run and verify pass**

Run: `cargo test -p lestuds-store --test store`
Expected: all pass, including the threaded claim test.

- [ ] **Step 5: Commit**

```bash
git add crates/lestuds-store
git commit -m "feat(store): job queue with leases, backoff and dead-lettering"
```

---

### Task 12: HTML extraction and sanitization

**Files:**
- Create: `crates/lestuds-extract/src/{lib.rs,html.rs}`, `crates/lestuds-extract/tests/fixtures/article.html`, `crates/lestuds-extract/tests/fixtures/empty.html`
- Test: `crates/lestuds-extract/tests/extract_html.rs`

**Interfaces:**
- Consumes: `lestuds_core::reading_minutes`.
- Produces: `Extracted { title: String, byline: Option<String>, site: Option<String>, html: String, text: String, word_count: u32, est_minutes: u32 }`, `ExtractError`, `extract_html(body: &[u8], base_url: &str) -> Result<Extracted, ExtractError>`.

- [ ] **Step 1: Write the failing tests**

`article.html` contains a `<nav>` of links, an ad `<aside>`, a `<script>` that would alter the DOM, a tracking `<img>` with a 1×1 gif, an `<article>` with an h1, two paragraphs, a code block, a relative image, an absolute link, and a unicode em-dash.

```rust
#[test]
fn extracts_title_byline_and_site() {
    let html = include_bytes!("fixtures/article.html");
    let e = extract_html(html, "https://example.com/post").expect("extract");
    assert_eq!(e.title, "The Shape of the Moment");
    assert_eq!(e.site.as_deref(), Some("example.com"));
}

#[test]
fn drops_navigation_ads_and_scripts() {
    // e.text does not contain "Sign up for our newsletter" or "Sponsored"
    // e.html contains no "<script" and no "<nav"
}

#[test]
fn keeps_code_blocks_and_links() {
    // e.html contains "<pre" and "https://example.com/other" (absolutized)
}

#[test]
fn absolutizes_relative_images() {
    // e.html contains src="https://example.com/img/diagram.png"
}

#[test]
fn counts_words_and_estimates_minutes() {
    // word_count > 0; est_minutes == reading_minutes(word_count)
}

#[test]
fn empty_article_yields_ok_with_empty_text() {
    // empty.html => Ok, text is empty, est_minutes == 1
}

#[test]
fn invalid_utf8_does_not_panic() {
    // &[0xff, 0xfe, 0x00] => Ok or Err(ExtractError::NoContent), never panic
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-extract --test extract_html`
Expected: FAIL, unresolved import.

- [ ] **Step 3: Implement**

Parse lossily, run `readability` to find the main article, fall back to `<body>` when it finds nothing, then sanitize with `ammonia` using an allowlist of structural tags plus `pre`, `code`, `img`, `a`, `blockquote`, `h1..h6`, `p`, `ul/ol/li`, `em/strong`, `hr`; strip `style`, `class`, `id`, event handlers and forms; absolutize `href`/`src` against `base_url`; drop images with 1×1 or `tracking` in the path; convert to text with single-space-normalised whitespace. `word_count` is the count of whitespace-separated tokens in the text.

- [ ] **Step 4: Run and verify pass**

Run: `cargo test -p lestuds-extract --test extract_html`
Expected: all pass. Add `insta` snapshots for `e.html` and `e.text` once the assertions pass.

- [ ] **Step 5: Commit**

```bash
git add crates/lestuds-extract
git commit -m "feat(extract): readability HTML extraction with sanitization"
```

---

### Task 13: PDF extraction, fetch limits and the HTTP fetcher

**Files:**
- Create: `crates/lestuds-extract/src/{fetch.rs,pdf.rs}`
- Modify: `crates/lestuds-extract/src/lib.rs`
- Test: `crates/lestuds-extract/tests/extract_pdf.rs`

**Interfaces:**
- Produces: `Limits { max_bytes: usize, timeout: Duration }` (+ `Default` 5 MB / 15 s), `Fetcher` trait, `HttpFetcher`, `Fetched { final_url: String, content_type: String, body: Vec<u8> }`, `FetchError { TooLarge, Timeout, Status(u16), Network(String), UnsupportedScheme }`, `extract_pdf(body: &[u8]) -> Result<Extracted, ExtractError>`, `extract(body: &[u8], content_type: &str, base_url: &str) -> Result<Extracted, ExtractError>`.

- [ ] **Step 1: Write the failing tests**

```rust
fn one_page_pdf(phrase: &str) -> Vec<u8> {
    // build a single-page PDF with printpdf containing `phrase`
}

#[test]
fn pdf_text_is_extracted_for_search() {
    let bytes = one_page_pdf("lestuds fixture phrase");
    let e = extract_pdf(&bytes).expect("pdf");
    assert!(e.text.contains("lestuds fixture phrase"));
    assert_eq!(e.est_minutes, reading_minutes(e.word_count));
    assert!(e.html.starts_with("<pre>"));
}

#[test]
fn extract_dispatches_on_content_type() {
    // text/html => html path; application/pdf => pdf path; text/plain => NoContent
}

#[test]
fn oversized_bodies_are_rejected_before_reading() {
    // fake fetcher returning body larger than Limits.max_bytes => FetchError::TooLarge
}

#[test]
fn http_fetcher_rejects_non_http_schemes() {
    // fetch("file:///etc/passwd") => Err(UnsupportedScheme), no IO
}

#[test]
fn http_fetcher_reports_404() {
    // local tiny_http server returning 404 => Err(Status(404))
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-extract --test extract_pdf`
Expected: FAIL, unresolved imports.

- [ ] **Step 3: Implement**

`HttpFetcher` uses `ureq` with the limit's timeout, follows redirects, rejects non-http(s) schemes before any IO, reads at most `max_bytes + 1` and returns `TooLarge` past the cap. `extract_pdf` uses `pdf-extract`, normalizes whitespace, and wraps the text in `<pre>`. `extract` dispatches on the media type prefix.

- [ ] **Step 4: Run and verify pass**

Run: `cargo test -p lestuds-extract --test extract_pdf`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add crates/lestuds-extract
git commit -m "feat(extract): PDF text, byte limits and HTTP fetcher"
```

---

### Task 14: Extraction worker

**Files:**
- Create: `crates/lestuds-extract/src/worker.rs`
- Modify: `crates/lestuds-extract/src/lib.rs`
- Test: `crates/lestuds-extract/tests/worker.rs`

**Interfaces:**
- Consumes: `Store` job API, `Fetcher`, `extract`.
- Produces: `WorkerReport { processed: usize, succeeded: usize, retried: usize, dead: usize }`, `run_worker(store: &Store, fetcher: &dyn Fetcher, clock: &dyn Clock, max_jobs: usize) -> Result<WorkerReport, WorkerError>`.

- [ ] **Step 1: Write the failing tests**

```rust
struct FakeFetcher { response: Result<Fetched, FetchError> }

#[test]
fn successful_extraction_stores_content_and_marks_ok() {
    // item with url; fake returns fixture HTML
    // after run_worker: get_content is Some, item.extraction_status == Ok,
    // est_minutes == reading_minutes(word_count), total_minutes == est_minutes
}

#[test]
fn article_estimate_is_not_overwritten_when_present() {
    // item.est_minutes = Some(7), extraction says 12 => stays 7
}

#[test]
fn failure_retries_then_dead_letters() {
    // fake always 500; max_attempts 2
    // run 1 => retried; clock advance 30s; run 2 => dead; item status Failed
}

#[test]
fn pdf_items_use_the_pdf_path() {
    // content_type application/pdf => text from PDF
}

#[test]
fn video_and_book_items_are_not_fetched() {
    // worker processes zero jobs for them; extraction_status stays manual
}

#[test]
fn worker_stops_after_max_jobs() {
    // 5 queued, max_jobs 2 => processed == 2, 3 left claimable
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-extract --test worker`
Expected: FAIL, `run_worker` not found.

- [ ] **Step 3: Implement**

Loop up to `max_jobs`: claim a job; load the item; skip (complete) if the medium is `Video | Book | Project` and mark `extraction_status = Manual` if it was `Pending`; otherwise fetch, dispatch on content type, `put_content`, set `extraction_status = Ok`, fill `est_minutes` only when absent, set `total_minutes` from the estimate, `updated_at = clock.now()`, complete the job. On failure call `fail_job` with the error's `Display`; on `Dead`, set `extraction_status = Failed` and store the message in `notes` only if notes is empty.

- [ ] **Step 4: Run and verify pass**

Run: `cargo test -p lestuds-extract --test worker`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add crates/lestuds-extract
git commit -m "feat(extract): worker with retries and dead-lettering"
```

---

### Task 15: CLI — `add`

**Files:**
- Create: `crates/lestuds-cli/src/{main.rs,paths.rs}`, `crates/lestuds-cli/src/commands/add.rs`
- Test: `crates/lestuds-cli/tests/cli.rs`

**Interfaces:**
- Consumes: `Store`, `canonicalize`, `Item::new`, `enqueue_job`, `run_worker`.
- Produces: the `lestuds` binary; `add` subcommand; `resolve_home() -> PathBuf` honoring `LESTUDS_HOME`; exit codes 0 success, 1 runtime error, 2 usage.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn add_prints_the_new_item_id() {
    // assert_cmd: LESTUDS_HOME=temp, add https://127.0.0.1:PORT/a
    // stdout contains "added" and a uuid; exit 0
}

#[test]
fn add_is_idempotent_for_canonical_duplicates() {
    // add "…/a?utm_source=x" then "…/a" => second prints "already saved: <same id>", exit 0
}

#[test]
fn add_with_section_queues_directly() {
    // add --section "AI" => list --state queued --section AI contains it
}

#[test]
fn add_stores_the_item_even_when_the_fetch_fails() {
    // server returns 500 => exit 0, stdout mentions the failure, item exists in inbox with failed status
}

#[test]
fn add_rejects_a_non_http_url() {
    // add "javascript:alert(1)" => exit 1, stderr explains
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-cli --test cli`
Expected: FAIL, binary does not build.

- [ ] **Step 3: Implement**

`main` parses with `clap` derive, resolves the home, opens `lestuds.db`, runs migrations, dispatches. `add` canonicalizes, looks up `url_key`, prints `already saved: {id}` on duplicate and returns 0; otherwise builds an `Item` (title = `--title` or the URL, medium default `article`, `est_minutes` from `--est`), inserts, enqueues an extract job, then calls `run_worker(..., max_jobs = 4)` before printing `added {id}` plus a one-line extraction summary. `--no-fetch` skips the worker and leaves the job pending. Books, projects and videos are still added with `--medium`, and the worker marks them manual.

- [ ] **Step 4: Run and verify pass**

Run: `cargo test -p lestuds-cli --test cli`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add crates/lestuds-cli
git commit -m "feat(cli): add with duplicate handling and extraction drain"
```

---

### Task 16: CLI — `list`, `search`, `triage`

**Files:**
- Create: `crates/lestuds-cli/src/commands/{list.rs,search.rs,triage.rs}`
- Modify: `crates/lestuds-cli/src/main.rs`
- Test: `crates/lestuds-cli/tests/cli.rs`

**Interfaces:**
- Consumes: `Store::list_items`, `Store::search`, `Item::new`, `apply`, `ensure_section`, `lane_items`.
- Produces: `list [--state] [--section] [--limit]`, `search <query> [--limit]`, `triage <id> --section <name> [--est <minutes>]`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn list_shows_state_section_and_estimate() {
    // one queued item, 12m, section "AI" => stdout contains "queued", "AI", "12m"
}

#[test]
fn list_filters_by_state_and_section() { /* ... */ }

#[test]
fn search_prints_snippet_with_brackets() {
    // body "shape of the moment" => stdout contains "[shape]"
}

#[test]
fn triage_moves_an_inbox_item_into_a_lane() {
    // triage <id> --section "AI" --est 9 =>
    // list --state queued --section AI shows it with 9m
}

#[test]
fn triage_creates_the_section_when_missing() { /* ... */ }

#[test]
fn triage_rejects_a_done_item() { /* exit 1 */ }

#[test]
fn unknown_id_reports_not_found() { /* exit 1, stderr contains the id */ }
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-cli --test cli`
Expected: FAIL, unknown subcommands.

- [ ] **Step 3: Implement**

`list` prints one line per item: `{id:.8}  {state:<8}  {section:<16}  {est}m  {title}` (section `—` when absent, `?m` when unknown), honoring `--limit` (default 20) and the filter set. `search` prints `{id:.8}  {title}` and an indented snippet. `triage` loads the item, ensures the section, sets `section_id`, optionally sets `est_minutes`, applies `ItemEvent::Triage`, and updates; it rejects items not in `Inbox` with a clear message.

- [ ] **Step 4: Run and verify pass**

Run: `cargo test -p lestuds-cli --test cli`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add crates/lestuds-cli
git commit -m "feat(cli): list, search and triage commands"
```

---

### Task 17: End-to-end acceptance and milestone gate

**Files:**
- Create: `crates/lestuds-cli/tests/e2e.rs`, `README.md`
- Modify: `justfile` (add `e2e` and `gate` recipes referencing the same commands)

**Interfaces:**
- Consumes: the whole M1 surface.
- Produces: the milestone acceptance evidence.

- [ ] **Step 1: Write the failing end-to-end test**

```rust
#[test]
fn add_extract_search_triage_round_trip() {
    // 1. tiny_http server on an ephemeral port serving tests/fixtures-style HTML
    //    containing "the bench ranks by the shape of the moment"
    // 2. LESTUDS_HOME=temp; run `lestuds add http://127.0.0.1:{port}/article`
    // 3. assert exit 0 and an id on stdout
    // 4. `lestuds search "shape of the moment"` => exit 0, stdout contains the title
    // 5. `lestuds list --state inbox` => contains the id
    // 6. `lestuds triage <id> --section "AI fundamentals" --est 9`
    // 7. `lestuds list --state queued --section "AI fundamentals"` => contains the id and "9m"
}

#[test]
fn second_run_of_the_binary_is_fast_and_stable() {
    // run `lestuds list` twice; both exit 0, identical output, no migration errors
}
```

- [ ] **Step 2: Run and verify failure**

Run: `cargo test -p lestuds-cli --test e2e`
Expected: FAIL for a missing test server helper or fixture path.

- [ ] **Step 3: Implement the fixtures and README**

Add a test helper that starts `tiny_http` on port 0, serves the article fixture with `Content-Type: text/html`, and stops on drop. Write `README.md` covering install, `LESTUDS_HOME`, the four commands, and the data location. Add `just gate` = `check` + `coverage` + `e2e`.

- [ ] **Step 4: Run the full gate**

Run: `just gate`
Expected: fmt, clippy, all tests, deny, core coverage ≥ 90%, e2e all green.

- [ ] **Step 5: Commit**

```bash
git add -A
git commit -m "test: M1 end-to-end acceptance, docs and milestone gate"
```

---

## Self-Review

- **Spec coverage (M1):** entities/state machine/priority/ranking → tasks 2–6; store with migrations, FTS and jobs → tasks 7–11; extraction of HTML and PDF with caps → tasks 12–13; worker with retry/dead-letter → task 14; CLI add/list/search/triage → tasks 15–16; acceptance → task 17. Spec §18 lints, test layers and coverage gate → task 1 plus each task's TDD cycle. Deferred by design to later milestones: HTTP API, extension, GPUI, runs/suggestions/verdicts, import/backup/export.
- **Step scan:** every step has a command and an expected result; no "handle edge cases" lines.
- **Type consistency:** `ItemId`/`SectionId`/`JobId` newtypes are used throughout; `Store` method names and signatures match between tasks 7–11 and their consumers in 14–16; `run_worker` takes `&dyn Clock` exactly as produced in task 14.
- **Review Focus:** unfetchable URL → task 15; duplicate capture → tasks 5 and 15; ordering edges/exhaustion → tasks 4 and 9; hostile input → tasks 12 and 13; time boundaries → task 6.
- **Proportion:** the plan names decisions and tests; bodies appear only where the signature and tests do not determine them (sanitizer allowlist, backoff, composition).
