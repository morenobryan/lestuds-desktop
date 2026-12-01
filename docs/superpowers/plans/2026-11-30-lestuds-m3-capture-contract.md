# lestuds M3 — Capture and Contract Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** Save pages from Chrome in one action and expose the store through a paired, token-authenticated loopback API used by the extension, the CLI, and `lestuds serve`.

**Architecture:** A new `lestuds-api` crate (axum + tokio) owns routes, auth, CORS, pairing and change events over the existing store. Shared config/token live in `lestuds-store`. The app hosts the API while open; `lestuds serve` runs it headless with a single-flight extraction loop. The CLI prefers HTTP and falls back to direct SQLite only when the server is unreachable.

**Tech Stack:** Rust 2021, axum, tokio, serde, ureq, SQLite/FTS5, GPUI (app only), Chrome MV3 JavaScript, Node's built-in test runner.

**Spec:** [M3 design](../specs/2026-11-30-lestuds-m3-capture-contract-design.md)

## Global Constraints

- The API is `127.0.0.1` only, HTTP, `/api/v1`, JSON, snake_case fields, RFC 3339 UTC timestamps.
- Bearer token in a `0600` file; constant-time comparison; never in URLs, logs or errors. Token/config are created atomically by the first entry point.
- CORS allows only paired `chrome-extension://` origins; pair routes accept only extension origins and `application/json`; web origins must never read or mutate the API.
- The token must not be trusted to a page: normal requests require `Authorization`; pair requests never carry the token.
- No state or snooze writes through `PATCH`; use the action routes so core rules stay authoritative.
- Duplicates never create a second row; `?force=true` returns the existing item and re-arms extraction.
- Port conflicts are surfaced; the app stays usable without its API, and `serve` fails with a clear error. No process attaches to another.
- Single-flight extraction is per process; cross-process safety is the existing `claim_job` lease. No OS lockfile in M3.
- `lestuds-desktop` remains the only GPUI crate. No network or SQLite work on the render/key thread.
- Run-of-record execution uses DeepSeek V4.1 Flash subagents with a fresh reviewer per task, as directed for M2; final gate is `just gate`.
- M3 scope only: no runs/suggestions/verdicts, MCP, phone reader, sync, OAuth, HTTPS, per-client tokens.

## Review Focus

1. A normal web page (`Origin: https://evil.example`) cannot read or mutate any authenticated route, and cannot use the pair route; preflight reflects only allowed origins. Tested in Task 1.
2. A CLI that reaches `/health` but gets `401` must report a mismatch and never fall back to direct SQLite. Tested in Task 6.
3. A second process (or a port squatter) must not produce two APIs/workers or a half-started app; the app stays usable, `serve` fails clearly. Tested in Task 4.
4. Pairing denied, expired, rate-limited or headless must not leak the token or leave the origin approved; removal/rotation revokes access. Tested in Task 5.
5. Concurrent extension + CLI captures of one URL yield one row and one live extraction job, with the existing id returned. Tested in Tasks 2 and 9.
6. `q` search keeps the documented hit shape and filters; pagination without `q` never duplicates or skips across pages. Tested in Task 2.

## File Structure

```
crates/lestuds-store/src/config.rs        Config, Token, atomic init, path
crates/lestuds-store/src/config tests     token permissions, defaults, round-trip
crates/lestuds-api/
  src/lib.rs                              ApiConfig, ApiHandle, start/shutdown, router
  src/state.rs                            AppState, shared config/token, events
  src/error.rs                            ApiError -> JSON payloads
  src/auth.rs                             bearer middleware, constant-time check
  src/cors.rs                             origin policy + preflight
  src/pairing.rs                          in-memory requests, approve/deny, limits
  src/routes/{health,items,sections,pair}.rs
  src/dto.rs                              request/response payloads
  src/worker.rs                           single-flight extraction loop + trigger
  src/events.rs                           ChangeEvent broadcast
  tests/api.rs                            contract/auth/CORS tests
  tests/pairing.rs                        pairing lifecycle tests
crates/lestuds-cli/src/api_client.rs      ureq client, health probe, errors
crates/lestuds-cli/src/commands/serve.rs  headless API + worker
crates/lestuds-cli/tests/http_cli.rs      CLI HTTP vs fallback
crates/lestuds-desktop/src/server.rs      start/host API, port-conflict banner
crates/lestuds-desktop/src/pairing_ui.rs  approval modal state/rendering
crates/lestuds-desktop/src/settings.rs    connection/capture settings view
extension/manifest.json                   MV3 manifest
extension/{popup.html,popup.js,popup.css}  popup UI
extension/{background.js,content.js,api.js,pairing.js}
extension/tests/*.test.mjs                node:test units with mocked chrome/fetch
extension/package.json                    test script
justfile                                  extension-test recipe
.github/workflows/ci.yml                  Node test step, m3-* push filter
```

### Task 1: Shared config, token, and the API skeleton

**Files:** Create `crates/lestuds-store/src/config.rs`, `crates/lestuds-store/tests/config.rs`, `crates/lestuds-api/` (Cargo, `src/lib.rs`, `state.rs`, `error.rs`, `auth.rs`, `cors.rs`, `routes/health.rs`); modify workspace `Cargo.toml`, `lestuds-store/src/lib.rs`, `deny.toml` only if a new dependency needs a pinned licence.

**Interfaces:** `Config { port: u16, auto_file_captures: bool, default_section_id: Option<SectionId>, paired_origins: Vec<String> }` with `load(home)`, `save(home)`, `path(home)`; `Token` with `load_or_create(home)`, `expose()`, `verify(candidate) -> bool`; `lestuds_api::{ApiConfig, ApiMode, start}`, `ApiHandle { addr, token, config, events, pairing, shutdown }`; `ApiError` with `code`/`status`/`message`/`details`.

- [x] Write failing tests: first init creates `config.json` defaults and a 32-byte base64url token with mode `0600`; second init preserves both; invalid JSON is an error; token verify accepts exact and rejects wrong/empty; `start` binds an ephemeral port and `/api/v1/health` returns 200 without auth; an authenticated route without a token is 401 and with a wrong token 403; web origin gets no ACAO and pair routes are not matched yet.
- [x] Run `cargo test -p lestuds-store --test config` and `cargo test -p lestuds-api --test api`; expect missing APIs.
- [x] Implement config/token with atomic write (`tempfile` in the same directory, `0600`, rename), and the axum skeleton with a `GET /api/v1/health` returning `{"status":"ok","version":…}`. Add bearer middleware (constant-time via `subtle`) and a custom CORS middleware reading the shared config: no `Origin` → allow (non-browser clients); paired extension origin → reflect it with `GET,POST,PATCH,OPTIONS` and `Authorization,Content-Type`; anything else → 403 for authenticated routes, no ACAO headers. Handle `OPTIONS` with 204.
- [x] Run both suites and `just check`; expect green.
- [x] Commit `feat(api): add shared config, token and loopback skeleton`.

### Task 2: Sections, items, capture, search and pagination

**Files:** Create `crates/lestuds-api/src/dto.rs`, `routes/sections.rs`, `routes/items.rs`; modify `src/lib.rs`; add tests in `crates/lestuds-api/tests/api.rs`.

**Interfaces:** `GET/POST /api/v1/sections`; `GET/POST /api/v1/items`; `GET /api/v1/items/{id}`; `GET /api/v1/items/{id}/content`. Response types: `ItemPage { items: Vec<Item>, next: Option<String> }`, `SearchPage { items: Vec<SearchHitDto>, next: Option<String> }`, `SearchHitDto { item: Item, snippet: String, score: f64 }`, `ApiError` details.

- [x] Write failing contract tests: section list/create (name, kind), duplicate name 409; item page with `state`/`section`/`since`/`limit`/`cursor` and stable ordering; `q` returns hit shape with snippet, applies `state`/`section`/`limit`, ignores cursor; missing item/content 404; capture with `{url, title, byline, site, medium: "video", total_minutes, est_minutes, section_name}` persists the fields and files at the lane tail; capture without a section lands in the inbox unless `auto_file_captures` is true and a valid `default_section_id` exists; manual `{title, medium:"book"}` works while `article` without a URL is 400; duplicate returns 409 with `details.existing_item_id`; `?force=true` returns the existing item and re-arms a dead job; two concurrent captures of the same canonical URL yield one row.
- [x] Run `cargo test -p lestuds-api --test api`; expect 404/compile failures for the missing routes.
- [x] Implement DTOs with serde, handlers delegating to `ensure_section`, `list_sections`, `insert_capture`, `list_items`, `search`, `get_item`, `get_content`, `rearm_extraction`. Use `UuidGen` and one `now` per request. Map `StoreError` variants to 400/404/409/500 with codes (`invalid_url`, `invalid_item`, `not_found`, `duplicate`, `conflict`, …). Add the event on capture (Task 4 consumes it).
- [x] Run the suite, then `just check`; expect green.
- [x] Commit `feat(api): add sections, capture, items and search`.

### Task 3: Study actions over HTTP

**Files:** Create `routes/actions.rs`; modify `src/lib.rs`, `tests/api.rs`.

**Interfaces:** `PATCH /items/{id}` (partial metadata), `POST /items/{id}/triage`, `/complete`, `/snooze`, `/progress`.

- [x] Write failing tests: PATCH updates title/priority/est/notes, `null` clears est/notes, empty title 400, non-finite priority 400, state/snooze in PATCH 400; triage by id or name files at lane tail and rejects non-inbox 409; complete sets done and rejects inbox 409; snooze applies core rules and rejects inbox/done; progress rejects non-finite/out-of-range and non-reading, accepts reading and updates the stored fraction; unknown ids 404.
- [x] Run the suite; expect failures.
- [x] Implement handlers calling narrow store methods (`update_item` metadata-only path or a new store helper, `triage_item`, `complete_item`, `snooze_item`, `set_progress`). Do not invent state writes; map transition errors to 409 with a stable code. Emit change events.
- [x] Run the suite and `just check`.
- [x] Commit `feat(api): add triage, complete, snooze and progress actions`.

### Task 4: Server lifecycle, extraction worker, change events, and app hosting

**Files:** Create `crates/lestuds-api/src/worker.rs`, `events.rs`, `crates/lestuds-cli/src/commands/serve.rs`, `crates/lestuds-desktop/src/server.rs`; modify `lestuds-cli/src/main.rs`, `lestuds-desktop/src/{main.rs,controller.rs}`, `tests/api.rs`, add `crates/lestuds-cli/tests/serve.rs`.

**Interfaces:** `ApiHandle::shutdown()`; `run_worker_loop(store, interval, shutdown, trigger) -> JoinHandle`; `ChangeEvent { kind, item_id?, section_id? }`; CLI `serve [--port]`; app `ServerState { Running(ApiHandle) | Unavailable(String) }`.

- [x] Write failing tests: `serve` starts, `/health` answers, a captured item is extracted by the loop, Ctrl-C/shutdown stops it; two servers on one port: second start errors and the first remains healthy; app server-state falls back to `Unavailable` on bind error while the controller still opens; an external capture emits one change event and the app's refresh task is scheduled; worker loop never runs two extraction passes concurrently.
- [x] Run `cargo test -p lestuds-api --test api --test worker`, `cargo test -p lestuds-cli --test serve`; expect failures.
- [x] Implement a single-flight worker (shared `Arc<Mutex<()>>`, claim one job, process, sleep/notify), broadcast events after successful API mutations, bind-error mapping, and app startup: initialize config/token, start API on the background runtime, subscribe to events and debounce a refresh, show “API unavailable (port in use)” without disabling the study loop.
- [x] Run focused tests, `cargo test --workspace`, `just check`.
- [x] Commit `feat: host the API, run extraction headless and publish change events`.

### Task 5: Pairing, approval prompt, and origin management

**Files:** Create `crates/lestuds-api/src/pairing.rs`, `routes/pair.rs`, `crates/lestuds-desktop/src/pairing_ui.rs`; modify `state.rs`, `config.rs`, `main.rs`, `tests/pairing.rs`, `tests/api.rs`.

**Interfaces:** `PairingManager::request(origin, name, now)`, `poll(id, origin, now)`, `approve(id, now)`, `deny(id, now)`, `pending()`, `subscribe()`; `POST /api/v1/pair/requests`, `GET /api/v1/pair/requests/{id}`; app modal state `PairPrompt { id, origin, client_name }` with Approve/Deny.

- [x] Write failing tests: only `chrome-extension://` origins accepted (web origin 403); rate limit (5 s cooldown, max 3 pending) returns 429; poll from another origin 404; pending/approved/denied/expired responses match the contract; approve persists the origin and returns the token once; removal revokes (403); headless mode returns 503; approval updates config atomically.
- [x] Run the pairing suite; expect failures.
- [x] Implement in-memory requests with expiry/cleanup, a watch/broadcast channel to the app, the pair routes outside bearer auth but behind the extension-origin check, and a native modal (Allow/Deny) wired through the background runtime. Deny must not add the origin. Show the exact origin in the prompt.
- [x] Run focused tests, `just check`, and a native smoke that triggers a pairing request with a fake extension origin and sees the prompt (screenshot optional).
- [x] Commit `feat: pair the browser extension through app approval`.

### Task 6: CLI over HTTP with direct fallback

**Files:** Create `crates/lestuds-cli/src/api_client.rs`, modify `commands/{add,list,search,triage}.rs`, `main.rs`, add `crates/lestuds-cli/tests/http_cli.rs`, modify `Cargo.toml` for `ureq`/`serde_json`.

**Interfaces:** `ApiClient { base, token }` with `health()`, `capture(CaptureRequest)`, `item(id)`, `items(ItemQuery)`, `search(q, limit)`, `triage(id, section, est)`, `sections()`; `CliTransport::{Http(ApiClient), Direct}`.

- [x] Write failing tests: with a server running, `add`/`list`/`search`/`triage` hit HTTP (verify with a request log) and not SQLite; `add` polls the new item up to 15 s and prints the extraction summary; `--no-fetch` returns immediately; with no server the commands still work directly; with a health-200 server whose token is wrong, commands exit 1 with a token-mismatch message and do not write the DB; `serve` is available.
- [x] Run `cargo test -p lestuds-cli --test http_cli`; expect failures.
- [x] Implement the blocking client with a 250 ms health probe, typed errors (`Unreachable`, `Unauthorized`, `Api{code}`), and a transport selector. Keep the direct path unchanged for fallback. `add` over HTTP polls with a bounded deadline (no unbounded sleep); 401/403 never fall back. Wire `serve`.
- [x] Run focused tests and `just check`.
- [x] Commit `feat(cli): use the local API with a direct fallback`.

### Task 7: Settings — connection, tokens, origins, auto-file

**Files:** Create `crates/lestuds-desktop/src/settings.rs`; modify `main.rs`, `controller.rs`, `settings` safety tests, `crates/lestuds-api/src/auth.rs` for rotation.

**Interfaces:** `SettingsState { port, token_tail, paired_origins, auto_file, default_section }`; actions `rotate_token()`, `remove_origin(origin)`, `set_auto_file(bool)`; API `TokenStore::rotate()` swapping the live token and writing `0600`.

- [x] Write failing tests: rotation replaces the token, old bearer 403, new 200, extension next request gets unauthorized until re-pair; removing an origin revokes it and persists; auto-file toggle changes capture routing; invalid config edits do not write; settings snapshot redacts the token (only a tail).
- [x] Run the suite; expect failures.
- [x] Implement the settings view (native GPUI) with connection status, port (edit + “restart to apply” note), copy token, rotate with confirmation, paired-origin list with Remove, auto-file toggle, and default-section display. Keep storage writes off the render thread. Reuse the existing text-input pattern.
- [x] Run focused tests, `just check`, and a native screenshot of the settings view.
- [x] Commit `feat(desktop): add connection and capture settings`.

### Task 8: Chrome extension

**Files:** Create `extension/manifest.json`, `popup.html`, `popup.css`, `popup.js`, `background.js`, `content.js`, `api.js`, `pairing.js`, `tests/*.test.mjs`, `package.json`; modify `justfile`, `.github/workflows/ci.yml`.

**Interfaces:** `api.js` exports `createClient({baseUrl, token, fetchImpl})` with `health`, `pair`, `sections`, `save`; `pairing.js` exports the pairing state machine (`idle|requesting|pending|approved|denied|expired|unavailable|rate_limited|error`); popup/background use them. No chrome API inside pure modules.

- [x] Write failing Node tests (`node --test extension/tests`): pairing state transitions for each response, 401 clears the stored token and shows Re-pair, save payload includes URL/title/byline/site/duration, duplicate shows the existing id, section dropdown saves directly, auto-file main button, unavailable/rate-limited copy.
- [x] Run `node --test extension/tests`; expect failures.
- [x] Implement MV3: popup states and pairing poll, save button/shortcut/context menu, content-script metadata, badge, `chrome.storage.local` token/api_url, host permissions for loopback ports, no page-text extraction.
- [x] Add `just extension-test` and a CI Node step, and add `m3-*` (or all branches) to the CI push filter; run it plus `just check`.
- [x] Commit `feat(extension): add one-click Chrome capture`.

### Task 9: End-to-end capture and milestone gate

**Files:** Create `crates/lestuds-cli/tests/capture_e2e.rs`; modify `README.md`, `justfile` (`gate` includes `extension-test`).

- [x] Write failing acceptance tests: start `lestuds serve` with a temp home and a loopback fixture; simulate pairing approval through the API in desktop mode; POST a capture as the extension would; the item appears in inbox; CLI `list` over HTTP sees it; triage; server extracts; content readable; a second capture of the same URL returns the existing id; web-origin requests are rejected; token rotation invalidates; stop the server and confirm CLI fallback still works.
- [x] Run `cargo test -p lestuds-cli --test capture_e2e` and `just extension-test`; expect failures.
- [x] Implement the fixtures/helper and documentation: install the unpacked extension, pair in the app, save a page, rotate/revoke, run `lestuds serve`, and the M3 limits. Update `just gate` to include extension tests. Record what was exercised natively (pairing prompt, extension save) versus simulated.
- [x] Run `just gate` and `RUSTFLAGS='-D warnings' cargo check --workspace --all-targets --all-features`; record coverage and results.
- [x] Commit `test: M3 capture end-to-end, docs and gate`.

## Coverage and Handoff

Tasks 1–3 build the contract; Task 4 makes it live in both processes; Task 5 adds pairing; Task 6 moves the CLI onto it; Task 7 exposes only the settings M3 needs; Task 8 delivers the browser capture; Task 9 proves the loop. Endpoints and screens for M4 (runs, suggestions, verdicts, reviews, MCP) remain intentionally absent and must not be stubbed.
