# lestuds — Design

**Status:** awaiting approval
**Date:** 2026-11-25
**Owner:** Bryan

---

## 1. Intent and why

The problem is dispatch, not storage. Right now the things Bryan intends to read, watch,
study or build are scattered across Pocket, Instapaper, bookmarks and notes. Those tools
store items without ordering, and Bryan's time comes in uneven slices: a long free block
fits a video or a build session, a ten-minute gap fits an article, bedtime fits a book.
What is missing is a single place that knows both the list and the shape of the moment,
and answers "what now?" in a couple of seconds.

lestuds replaces Instapaper and Pocket rather than sitting beside them. It is the source
of truth for the whole list, and it holds the reading itself — extracted text, readable
offline — not only the links.

A second, explicit purpose: the list should stay *current*. AI can research what is worth
adding to a field and can spot saved items that have gone stale or been superseded. lestuds
provides the contract for that work; it does not do the thinking itself.

## 2. Goals

1. **One list, one truth.** Every item Bryan intends to get through lives in lestuds, with
   categories ("sections"), a priority order, and a state.
2. **Fit over chronology.** The home screen ranks by the moment: time available, place
   (desk / phone / bed), section, and priority. Resuming in-progress work beats starting
   something new.
3. **Hold the reading.** Articles are fetched, extracted and stored locally so they can be
   read in-app, offline, with resume position. Search covers the stored text.
4. **Capture without friction.** A Chrome extension saves the current page in one click;
   a CLI and a local HTTP API do the same from anywhere; manual add covers books and
   projects.
5. **Keep the list fresh, with a human in the loop.** AI-driven section refreshes and
   content audits arrive as capped, justified proposals in a review queue. Nothing is
   added or deleted without Bryan's approval.
6. **Light and fast.** Native Rust + GPUI, cold start under ~300 ms to a usable bench,
   no embedded browser engine, no background network chatter except on explicit request.
7. **Extensible.** A versioned local API and configurable command hooks are the extension
   seams, so new integrations do not require touching the UI.

## 3. Non-goals for v1

- **Owning the calendar.** lestuds does not create time blocks, detect conflicts, or write
  to an external calendar. Reading a calendar to know free windows is a later, optional
  feature.
- **A phone app or mobile reader.** The stored text is available on desktop only in v1.
  Phone use means opening the original link, with the item appearing in a mobile-friendly
  list served by the app (see §12).
- **Embedded LLM calls.** No API keys, provider SDKs or web-search clients inside the app.
- **Sync, accounts, multi-user.** One machine, one user, one database.
- **Task management.** Items are things to get through or work on; lestuds is not a
  backlog tool, a notes app or an RSS reader.
- **Annotations, highlights, sharing.**
- **Windows and Linux.** v1 ships on macOS. Non-UI crates stay platform-neutral so a port
  is not a rewrite.

## 4. Anti-goals

These are failure modes even if the app technically works:

- **Becoming another inbox.** Saves accumulate with no triage, and the bench fills with
  items nobody will ever read. The inbox/triage flow (§6.4) exists to prevent this.
- **A firehose of AI suggestions.** A refresh that adds forty items is worse than no
  refresh. Batches are capped and every proposal carries a reason (§7.4).
- **Silent deletion.** An audit that removes items on its own destroys trust in the list.
  Audits propose; Bryan disposes.
- **A slow app.** If opening lestuds is slower than opening a browser tab, it has failed
  its premise regardless of features.
- **UI coupled to GPUI internals.** If a framework upgrade touches the domain logic, the
  architecture is wrong.

## 5. Constraints

- Rust, edition 2021+, GPUI pinned to a specific revision for the app crate.
- GPUI is pre-1.0, macOS-first, and moves quickly. It must stay at the edge of the system:
  the domain, storage, extraction and API crates have no GPUI dependency.
- Local-only. SQLite as the store, with FTS5 for search. No external daemon requirement;
  see §8 for the process model.
- Network access only for explicit user actions (adding an item, running a refresh) and
  never on the UI thread.
- The quality gates in §18 are part of the definition of done from M1 onward, and
  verification precedes implementation: a change starts with a failing test.

## 6. The model and the core loop

### 6.1 The loop

1. Walk up to the machine. The bench is already there.
2. Set the moment: time slice, place, optionally a section.
3. See up to five ranked items. Open the top one.
4. Read in the app; position is remembered.
5. Mark done (or snooze). The next item slides up.

Anything that interrupts that loop is a bug.

### 6.2 Entities

**Section** — a lane of the list, e.g. *AI fundamentals*, *Software Factories*, *Bedtime*.

| field | type | notes |
|---|---|---|
| id | uuid | |
| name | text | unique, case-insensitive |
| kind | enum | `evergreen` \| `fast-moving` — audit policy (§7.5) |
| position | integer | lane order in the bench |
| is_focus | bool | at most one true |
| archived_at | timestamp? | soft delete |

**Item** — one thing to get through.

| field | type | notes |
|---|---|---|
| id | uuid | |
| url | text? | canonicalized; null for books/projects added by hand |
| title | text | |
| byline | text? | |
| site | text? | e.g. `arxiv.org` |
| medium | enum | `article` \| `paper` \| `video` \| `book` \| `project` |
| section_id | uuid? | **null while untriaged** (`state = inbox`) |
| est_minutes | integer? | expected duration of one sitting; for books this is a session, not the whole book |
| total_minutes | integer? | total length when known (video duration, article read time) |
| state | enum | `inbox` \| `queued` \| `reading` \| `done` \| `archived` |
| priority | real | fractional index within the section lane; lower = sooner |
| progress | real | 0.0–1.0; for articles this is the saved scroll fraction |
| position_hint | text? | e.g. `p. 84 / 312`, `12:31` for video |
| total_pages | integer? | books only; lets progress be derived from a page number |
| snoozed_until | timestamp? | excluded from the bench until then |
| extraction_status | enum | `pending` \| `ok` \| `failed` \| `manual` |
| word_count | integer? | |
| notes | text? | free text, mainly for `project` items |
| added_at | timestamp | |
| last_opened_at | timestamp? | drives resume order; set when the reader opens |
| started_at / finished_at | timestamps? | |
| updated_at | timestamp | maintained on every mutation; basis for `?since=` |

Stored text lives in a separate content table keyed by item id, holding extracted HTML
(sanitized subset) and plain text, with an FTS5 index over title + body.

**State machine**

- `inbox → queued` on triage (section assigned, estimate confirmed).
- `queued → reading` when the reader is opened for the first time.
- `reading → queued` via "put back", for abandoning something without finishing.
- `queued|reading → done`, `→ archived`, `→ inbox` (re-triage after re-filing).
- Snoozing does not change state; it only sets `snoozed_until`.
- Reopening a `done` item puts it back in `queued`.

**Job** — background work queue: `extract` (fetch + extract text + metadata), `import` or
`fetch_meta`. Fields: id, kind, item_id, attempts, last_error, run_after.

**Run** — one invocation of a refresh or audit command (§7.4, §7.5). Fields: id, kind
(`refresh` \| `audit`), section_id, status (`running` \| `finished` \| `failed`),
started_at, finished_at, proposal_count, log_excerpt.

**Suggestion** — a proposed addition, attached to a run (or to an ad-hoc run created on
ingest). Fields: id, run_id, url, title, section_id, medium, est_minutes, rationale, source,
status (`pending` \| `accepted` \| `rejected` \| `duplicate`), item_id (after accept).

**Verdict** — a judgement about one existing item, attached to an audit run. Fields: id,
run_id, item_id, grade (`fresh` \| `dated` \| `superseded` \| `broken`), reason,
replacement_url, proposed_action (`none` \| `archive` \| `delete` \| `replace`), status
(`pending` \| `accepted` \| `dismissed`).

**Priority ordering.** `priority` is a fractional index: reordering between two items
writes the midpoint, so a drag is a single row update and never renumbers the lane. Within
a lane, `state = reading` items sort above `queued` items regardless of priority, and among
themselves by `last_opened_at` descending — the thing you touched last is the thing to
resume.

### 6.3 The bench (home screen)

Inputs, all visible, all keyboard-accessible:

```
[ 5 ][ 15 ][ 30 ][ 60+ ]      [ desk | phone | bed ]      [ all ▾ ]
────────────────────────────────────────────────────────────────────
  1  Ch. 7 — The Art of…            book     · bed    · 12m   ~p.84
  2  Why agents fail at scale       article  · phone  · 8m
  3  Build factory #2               project  · desk   · 40m
                                            [ Open ]  [ Done ]  [ Snooze ▾ ]
────────────────────────────────────────────────────────────────────
  4 items need a desk · 2 snoozed
```

**Eligibility filters**

- `state` in (`queued`, `reading`).
- Not snoozed past now.
- Place compatibility, from a settings mapping (defaults):
  - `article` → phone, desk
  - `paper` → desk
  - `video` → desk
  - `book` → bed, phone
  - `project` → desk
- Time fit: `est_minutes <= available`, or unbounded for `60+`. Items with unknown
  estimates remain eligible, are ranked below known fits within their lane, and display
  `~`.
- Filters apply to `reading` items too: a half-finished 45-minute paper does not belong in
  a five-minute phone session.

**Composition**

- With a section filter: that lane only.
- Otherwise: top 2 from the focus lane (if one is set), then top 1 from each other lane
  in lane order, then fill to five by continuing round-robin down lane positions.
- Excluded-by-place items are counted in a footer line ("4 items need a desk") that
  switches the place with one click.

**Interaction**

- Keys: `1`–`4` time, `d`/`p`/`b` place, `j`/`k` or arrows to move, `enter` open,
  `x` done, `s` snooze, `cmd+k` search, `/` section filter.
- Marking done animates the next item into place without a re-fetch.

### 6.4 Inbox and triage

Every capture that does not name a section lands in `inbox` with `section_id` null. Triage
is one screen: assign a section (the last-used one is pre-selected), confirm medium, confirm
the estimate (pre-filled from extraction), then `queued` at the end of that lane. Batch
assignment is supported. The Chrome extension's default action goes to the inbox; picking a
section in its dropdown files directly, and a settings toggle can make the extension always
file to the last-used section for people who do not want triage.

This keeps the anti-goal in §4 enforceable: nothing enters a lane without passing a human
decision, but the decision costs one keystroke. The bench shows a quiet inbox count and
`i` opens triage.

### 6.5 Reader

- Renders a structured subset of the stored, sanitized HTML natively: paragraphs,
  headings, emphasis, lists, blockquotes, `pre`/`code` with horizontal scroll, images
  (hotlinked, width-constrained), links (open in the system browser), and rules. Tables,
  iframes, math and footnotes render as plain text or are dropped in v1; scripts, forms and
  tracking pixels are stripped at extraction time.
- Adjustable font size, line width, and light/dark/sepia themes.
- Article progress is the scroll fraction, saved on a debounce and on exit, and shown on
  the bench as the resume hint. Resume restores that fraction.
- Books track a manual page number against `total_pages`; `progress` is derived when both
  are present.
- Videos do not play in-app: Open launches the original URL in the browser and the item
  screen offers "mark watched" or set a timestamp. This is the cost of not embedding a
  browser engine.
- Papers follow the same path as videos in v1: PDF text is extracted and stored for search
  and audit, but reading happens in the system PDF viewer. In-app PDF rendering is later
  work.
- Projects open a notes pane; "done" means shipped.

### 6.6 Search

`cmd+k` opens full-text search over title and stored body (FTS5, bm25 ranking, snippet
with highlight). Results can be opened, re-filed or marked done from the palette. Paper and
video text is searchable even though it is read elsewhere.

## 7. The AI contract

lestuds is a store with a stable API. Research, judgement and browsing happen elsewhere —
an agent session, a script, whatever Bryan points at a section. The app's only opinion is
the shape of the data that comes back and the requirement that Bryan approves it.

### 7.1 Transport and auth

- HTTP/1.1 on `127.0.0.1:8765` (configurable), JSON bodies, snake_case, ISO-8601 UTC
  timestamps.
- `Authorization: Bearer <token>`. The token is generated at first launch and stored in the
  app support directory with `0600` permissions; regenerable in settings.
- Bound to loopback only, never `0.0.0.0` in v1.
- CORS allows the configured Chrome extension origin(s) and no other browser origin.
- Errors: `{"error": {"code": "...", "message": "..."}}` with conventional status codes.

### 7.2 Endpoints (v1)

```
GET    /api/v1/health

GET    /api/v1/sections
POST   /api/v1/sections
PATCH  /api/v1/sections/{id}
DELETE /api/v1/sections/{id}?move_to=<id>   # 409 if non-empty and no move_to

GET    /api/v1/items?state=&section=&since=&q=&limit=&cursor=
POST   /api/v1/items                  # {url} or manual {title, medium, section_id}; 409 on duplicate unless ?force=true
GET    /api/v1/items/{id}
PATCH  /api/v1/items/{id}             # metadata, section, priority, state, snooze
GET    /api/v1/items/{id}/content     # plain text + html + word_count
POST   /api/v1/items/{id}/complete
POST   /api/v1/items/{id}/progress    # {fraction} or {position_hint} or {page}

GET    /api/v1/runs?kind=&section=
POST   /api/v1/runs                   # {kind, section_id}; created by the app when it launches a command
POST   /api/v1/runs/{id}/finish       # {status, log_excerpt}

GET    /api/v1/suggestions?status=&run=
POST   /api/v1/suggestions            # batch, optional run_id; see 7.4
POST   /api/v1/suggestions/{id}/accept
POST   /api/v1/suggestions/{id}/reject

GET    /api/v1/audits?section=
POST   /api/v1/audits                 # {run_id, verdicts: [...]}; see 7.5
GET    /api/v1/verdicts?status=pending&section=
POST   /api/v1/verdicts/{id}/accept   # applies proposed_action
POST   /api/v1/verdicts/{id}/dismiss

GET    /api/v1/reviews?status=pending # unified pending suggestions + verdicts for the UI
```

Pagination is keyset-based: `limit` (default 100, max 500) plus an opaque `cursor`
returned with the page. This is what lets an audit walk a large section.

Accepting a suggestion creates the item in `queued` at the end of its lane, keeps the
suggested estimate and medium, and records the link back to the suggestion. Review doubles
as triage; accepted suggestions do not pass through the inbox.

Accepting a verdict applies `archive` (soft, default proposal), `delete` (hard delete of
item, content, FTS rows, after an in-app confirmation), or `replace` (create the replacement
in the same lane at the same priority, archive the old item).

Duplicate handling for `POST /items`: canonical URL match returns `409 duplicate` with the
existing item's id; `?force=true` overrides. Imports use the default and report skips.

### 7.3 CLI and MCP

- `lestuds` CLI is the same binary: `add <url> --section`, `bench`, `list`, `search`,
  `suggest`, `audit`, `export`, `serve`, `token`.
- The CLI prefers HTTP when the server is reachable, and otherwise opens the store directly
  (WAL, busy timeout, short transactions). Anything it queues is drained by the CLI itself
  in a bounded way, so `add` works with the app closed.
- An MCP server (stdio) exposes a deliberately narrow tool set — list sections, search
  items, read item content, add item, submit suggestions, submit audit verdicts, read the
  review queue. It cannot accept suggestions or verdicts by default; a config flag can allow
  it for trusted automations.

### 7.4 Refresh flow

1. Bryan clicks **Refresh** on a section (or runs `lestuds suggest <section>`).
2. The app creates a `run` and executes the section's configured command (§7.7), passing
   `LESTUDS_API_URL`, `LESTUDS_TOKEN`, `LESTUDS_RUN_ID`, `LESTUDS_SECTION`,
   `LESTUDS_SECTION_KIND`.
3. The command researches and POSTs suggestions tagged with that run. The app validates and
   stores them as `pending`.
4. The review screen shows each proposal with its rationale; accept/reject individually or
   in bulk.

Validation on ingest: URL required and canonicalized, section must exist, `medium` valid,
`rationale` non-empty, batch capped (default 10 per run, configurable), duplicates rejected —
canonical URL match, or a normalized title comparison (lowercase, punctuation and stopwords
removed, token-set ratio ≥ 0.9) against existing items and pending suggestions. Duplicates
are recorded as `duplicate` with the matching item id rather than failing the batch.

A suggestion posted without a `run_id` gets an ad-hoc run so grouping and caps still apply.

Suggestion payload:

```json
{
  "run_id": "…",
  "section_id": "…",
  "items": [
    {
      "url": "https://…",
      "title": "…",
      "medium": "article",
      "est_minutes": 12,
      "rationale": "Current canonical overview of X; supersedes the 2023 post already in this lane.",
      "source": "search result / author blog",
      "discovered_at": "2026-11-25T10:00:00Z"
    }
  ]
}
```

### 7.5 Audit flow

Same shape, different output. The audit command walks the section through `GET /items`
(paged) and `GET /items/{id}/content`, judges items, and POSTs a verdict batch attached to
its run. A run is capped at a configurable number of items (default 50) so a large lane does
not turn into an unbounded request.

- A section's `kind` sets expectations: `fast-moving` audits look for outdated advice and
  superseded tools; `evergreen` audits look for correctness and link rot, not recency.
- Grades: `fresh` (no action), `dated` (advice has drifted), `superseded` (a specific
  replacement exists), `broken` (link dead or content unfetchable).
- `fresh` verdicts may be omitted by the caller.
- Every verdict carries a one-line reason; `superseded` should carry `replacement_url`.
- Verdicts are proposals. Accepting applies the proposed action; nothing is auto-applied in
  v1.

### 7.6 Why contract-first

Provider choice, model quality, browsing ability and prompting all live outside the app.
A DeepSeek script, a Claude agent, or a future hosted service are interchangeable. The app
never holds an API key, never implements web search, and its release cadence is not tied to
any model vendor.

### 7.7 Command hooks

Per-section (and optionally global) commands are configured in settings as an argv array,
run with a timeout, environment variables as in §7.4, and output captured to a log. The UI
shows running state, success/failure and the last run's proposal count. Commands run out of
process: no shell interpolation of user text beyond the configured argv.

## 8. Architecture

```
                        ┌──────────────────────────────┐
  Chrome extension ────▶│                              │
  CLI / scripts ───────▶│  lestuds-api (axum, tokio)   │
  MCP server ──────────▶│  loopback + bearer token     │
  phone page (later) ──▶│                              │
                        └──────────────┬───────────────┘
                                       │
                        ┌──────────────▼───────────────┐
                        │  lestuds-core                │
                        │  entities, ranking, rules    │
                        │  no IO, no UI, no HTTP       │
                        └──────┬────────────────┬──────┘
                               │                │
                  ┌────────────▼──────┐  ┌──────▼─────────────┐
                  │ lestuds-store     │  │ lestuds-extract    │
                  │ SQLite + FTS5     │  │ fetch, readability,│
                  │ migrations, jobs  │  │ metadata, estimates│
                  └───────────────────┘  └────────────────────┘
                               ▲
                  ┌────────────┴─────────────┐
                  │  lestuds-app (GPUI)      │
                  │  bench, reader, review   │
                  └──────────────────────────┘
```

- **lestuds-core** — domain types, validation, ranking/composition, state transitions,
  suggestion and verdict rules. Pure functions plus traits; the place where behaviour is
  tested.
- **lestuds-store** — SQLite via `rusqlite` (WAL mode), migrations in versioned SQL,
  FTS5 virtual table for content search. Owns the `jobs` table and job claiming
  (`UPDATE … RETURNING` style claim) so workers can run without coordination.
- **lestuds-extract** — fetches a URL, runs readability-style extraction, produces title,
  byline, sanitized HTML, plain text, word count and read-time estimate; also extracts PDF
  text for search. Video metadata (title, duration) comes from the Chrome extension when
  available, else page metadata, else unknown. Runs on a worker pool of 3, with per-item
  retry/backoff and a permanent `failed` state that is visible in the UI.
- **lestuds-api** — axum on a tokio runtime in a background thread, request validation
  delegated to core, store access through a pooled connection. Emits change events on a
  channel so the UI can refresh without polling.
- **lestuds-cli** — argument parsing; HTTP client when the server is up, direct store
  access when it is not.
- **lestuds-mcp** — stdio MCP server proxying to the API.
- **lestuds-app** — GPUI. Holds view state, subscribes to change events, renders. All
  decisions live in core; the app calls core and store through a small bridge and never
  blocks the render loop on IO.

**Process model.** One binary, `lestuds`:

- no arguments → the GPUI app, which also hosts the API server and the extraction workers
  for as long as it is open;
- `lestuds serve` → the same API and workers with no UI, for cron jobs, agents and captures
  while the app is closed;
- subcommands (`add`, `list`, …) → the CLI.

The Chrome extension needs either the app or `lestuds serve` running; it says so plainly
when neither responds. SQLite runs in WAL mode with a busy timeout and short transactions,
and each process serializes its own writes through a single writer mutex, so a CLI add
while the app is open is safe.

**Threading model.** GPUI main thread renders and dispatches; tokio owns HTTP and
extraction; SQLite access is serialized through a single writer connection plus pooled
readers. UI-originated mutations are submitted to the writer and reflected optimistically,
reconciled on the change event.

**Data location.** `~/Library/Application Support/lestuds/` containing `lestuds.db`,
`token`, `logs/`, `backups/`. Overridable via `LESTUDS_HOME` for development and tests.

**Startup budget.** Open the store, run pending migrations, render the bench from local
data. No network, no extension handshake, no model calls. Target: under 300 ms to a usable
bench, under 200 ms for a bench re-rank at 5,000 items.

## 9. Chrome extension

- Manifest V3, minimal permissions: `activeTab`, `scripting`, `storage`,
  host permission for `http://127.0.0.1:8765/*`.
- One action: save the current page to the **inbox**. A section dropdown in the popup files
  directly to that lane; a settings toggle makes the last-used section the default.
- A keyboard shortcut saves without opening the popup; the badge confirms.
- A context-menu entry saves a link.
- The content script reports page metadata for the save payload: canonical URL, title,
  byline/site, and for video pages the duration.
- Options page: port and token. Errors (app not running, bad token, duplicate) surface in
  the popup with the exact reason; a duplicate links to the existing item.
- The extension never extracts or stores article text itself; the app fetches it. This keeps
  the extension small and the extraction logic in one place.

## 10. Migration, backup, export

- **Import** from Instapaper CSV and Pocket HTML export. Folders map to sections
  (created on demand, placed at the end), items land in the inbox with
  `extraction_status = pending`, and a background backfill fetches text. Duplicate URLs
  against the existing library are skipped and counted; unfetchable links are reported in a
  summary and left in the inbox with `failed` status.
- **Backup**: daily on launch, `VACUUM INTO backups/lestuds-YYYY-MM-DD.db`, keep 14;
  shown in settings with a manual "back up now".
- **Export**: JSON of all metadata (optionally including text) and a Markdown folder
  (one file per item). Export exists because the list is the source of truth and must not
  be hostage to the app.

## 11. Settings

Places→mediums mapping; per-section audit kind and command hooks; API port; token
regeneration; suggestion batch cap; audit item cap; backup retention; theme and reader
typography; default capture file-to-section toggle.

## 12. Later, explicitly out of v1

- **L3 phone reader**: the same loopback API serves a read-only page with stored text for a
  phone on the same network; no app install needed.
- **Calendar awareness**: read free/busy to pre-set the time slice.
- **Inference**: time of day suggests place, calendar gap suggests duration.
- **Notifications**: "you have 20 minutes" and a bedtime nudge — only after the loop has
  proven itself.
- **In-app PDF rendering** for papers.
- **Highlights and annotations**.
- **Windows/Linux** app builds.

## 13. Approaches considered

| Decision | Options | Chosen | Why |
|---|---|---|---|
| Calendar | lestuds owns the schedule / lestuds filters the moment | Filter (bench) | Owning a calendar duplicates a calendar app; ordering is the value. Revisit after the loop works. |
| Content | links only / stored text / stored text + phone reader | Stored text (L2) | Links-only is a nicer Pocket; the text is what makes it a replacement and what the audit needs. Phone reader deferred to L3. |
| Ordering | one global queue / section lanes / global + focus flag | Section lanes + focus flag | Matches how the content is organised and allows "this month is X" without mass reordering. |
| AI | embedded model calls / external agent / contract first | Contract first | Keeps the app light, avoids provider lock-in and key handling, and the API is needed for the extension anyway. |
| UI | GPUI throughout / GPUI at the edge | Edge | Framework churn is contained; domain logic stays testable and portable. |

## 14. Risks and mitigations

- **GPUI churn** — pinned revision, thin rendering layer, no domain logic in views; upgrade
  work isolated to one crate.
- **Extraction fragility** (paywalls, JS-heavy sites, anti-bot) — store what succeeded,
  surface `failed` clearly, allow manual paste-as-text, keep the original link always
  available.
- **Dead links over time** — the audit's `broken` grade catches them; nothing depends on
  the live URL once text is stored.
- **Storage growth** — text-only storage, images hotlinked, FTS5 overhead accepted; a
  content-size report in settings, export available.
- **AI noise** — capped batches, mandatory rationale, dedup, review queue, per-section
  policy.
- **Extension distribution** — unpacked install is acceptable for personal use; no store
  review dependency for v1.
- **Video duration scraping** — prefer extension-provided metadata; treat duration as
  unknown rather than guess.
- **Papers outside the reader** — in-app PDF rendering is deferred, so papers are readable
  only externally in v1; text is still stored for search and audit.

## 15. Milestones

1. **M1 — Spine.** Core entities, state machine and ranking rules with tests; store with
   migrations and FTS; extraction worker for HTML and PDF text; CLI `add`/`list`/`search`
   speaking directly to the store (no API yet). Acceptance: add a URL from the terminal,
   text is extracted, search finds a phrase inside it, and the item lands in the inbox.
2. **M2 — Loop.** GPUI bench with knobs, lanes and focus; reader with the HTML subset and
   resume; inbox and triage; done/snooze. Acceptance: an item can be captured, triaged,
   read and completed without leaving the app, and the next item takes its place.
3. **M3 — Capture and contract.** HTTP API with token auth; `lestuds serve`; Chrome
   extension; settings; CLI switches to HTTP when available. Acceptance: saving from
   Chrome lands in the inbox in under a second.
4. **M4 — Freshness.** Runs, suggestions and verdicts; review screens; command hooks; MCP
   server. Acceptance: a configured command can file a suggestion batch that appears for
   review and becomes an item only on accept.
5. **M5 — Lifecycle.** Instapaper/Pocket import with backfill, backups, export, search
   polish. Acceptance: a full Instapaper export imports, backfills, and the list is usable
   without the old app.

## 16. Calls made on the owner's behalf

These were settled during the conversation by the builder and can be overturned:

1. Phone + a long item hides it, with a "needs a desk" count and one-click place switch.
2. Place→medium mapping is settings-driven, with the defaults in §6.3.
3. Captures land in the inbox unless a section is named; triage pre-selects the last-used
   section, and a setting can auto-file instead.
4. Books store a per-sitting estimate, not the whole book's length.
5. Videos open in the browser; progress is manual.
6. MCP cannot accept suggestions or verdicts unless a config flag enables it.
7. `state = reading` pins an item above `queued` items in its lane, ordered by most recently
   opened.
8. Daily automatic SQLite backups, 14 kept.
9. macOS-only for v1, with platform-neutral non-UI crates.
10. The reader renders a structured HTML subset (text, headings, lists, code, quotes, links,
    images) rather than a full browser or plain text; tables and math degrade to text.
11. Papers open in the system PDF viewer in v1; their text is still extracted for search and
    audit.
12. One binary with three modes (GUI, `serve`, CLI); the CLI falls back to direct database
    access when the server is not running.
13. A duplicate URL on add returns `409` with the existing item's id; `?force=true` overrides.
14. Verdict `delete` hard-deletes after an in-app confirmation; `archive` is the default
    proposed action.
15. Accepted suggestions land `queued` at the end of their lane — review doubles as triage.

## 17. Left to the builder

- Exact GPUI widget composition and visual design of the bench, reader, and review screens.
- Concrete SQLite schema details beyond the entities in §6.2 (indexes, FTS triggers).
- Extraction library choices and fallback order; the precise HTML subset whitelist.
- Job scheduling/backoff parameters.
- Test strategy and fixtures (including a set of representative URLs).
- Packaging and update path for a personal macOS build.

## 18. Quality gates and verification

Verification comes first: every feature starts with a failing test that describes the
behaviour, and no milestone is complete until its tests, lints and gates pass. The
acceptance criteria in §15 are behavioural; this section is the bar that applies to all of
them.

### 18.1 Lints

Strictest practical settings, enforced in CI and by a single `just check` task:

- `rustfmt` with `--check`, no exceptions.
- Clippy with `-D warnings` across `clippy::all`, `clippy::pedantic` and
  `clippy::nursery`, plus the restriction lints that catch real bugs here:
  `unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `todo`, `unimplemented`,
  `dbg_macro`, `print_stdout`, `print_stderr`.
- Targeted `#[allow]` is permitted only with a comment explaining why, and never in
  `lestuds-core`.
- `unsafe_code = "forbid"` in the workspace.
- `cargo deny` for advisories, duplicate versions, licences and banned crates.
- `cargo machete` for unused dependencies; `RUSTFLAGS="-D warnings"` in CI.
- Tests may relax `unwrap_used`/`panic` via a test-only lint module; production paths may
  not.

### 18.2 Test layers

| Layer | Scope | Tooling |
|---|---|---|
| Unit | Pure core logic: ranking, composition, state transitions, priority math, dedup normalisation | `#[test]`, no IO |
| Property-based | Invariants over generated data: composition never exceeds five, eligibility is monotonic in time, transitions are total and legal-only, fractional priority never reorders, dedup is symmetric | `proptest` with shrinking |
| Integration | Store + migrations + FTS + job claiming against a temp database; multi-process access by spawning the binary | `tempfile`, `rusqlite`, `assert_cmd` |
| Contract | Every API endpoint's request/response shapes; shared JSON fixtures reused by the extension and MCP client | `insta` snapshots + schema checks |
| End-to-end | Spawn `lestuds serve` with a temp `LESTUDS_HOME`, drive it through the CLI and HTTP: add → extract → search → complete; suggestion → review → accept; audit → verdict → archive | `assert_cmd`, `reqwest` |
| Golden/snapshot | Extraction output on saved HTML/PDF fixtures; the HTML-subset rendering tree; bench output for fixed inputs | `insta` |
| Fuzz (periodic) | HTML extraction and URL canonicalisation must not panic on arbitrary input | `cargo fuzz` |
| Mutation (periodic) | Core logic's tests must actually catch mutations | `cargo-mutants` |

Determinism rules that make the above possible: no test touches the network (extraction is
tested against captured fixtures; HTTP is tested against a local server), and clock and id
generation are injected traits so snooze, ordering and timestamps are reproducible.

### 18.3 Gates per milestone

- `just check` green: fmt, clippy, tests, `cargo deny`.
- New core behaviour covered by unit and, where it has invariants, property tests.
- Each new API endpoint covered by a contract test and at least one end-to-end path.
- Coverage reported with `cargo-llvm-cov`; a milestone does not close with
  `lestuds-core` below 90% line coverage.
- No test may be skipped, ignored or quarantined without a linked reason in the plan.
- Manual acceptance from §15 is demonstrated once, on a clean database, before the
  milestone is called done.
