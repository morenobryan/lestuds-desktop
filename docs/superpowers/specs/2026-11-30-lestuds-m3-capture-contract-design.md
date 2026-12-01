# lestuds M3 — Capture and Contract Design

**Status:** accepted and implemented (M3 final fix wave)
**Date:** 2026-11-30
**Owner:** Bryan

---

## 1. Intent and why

M1 built the store and CLI; M2 made the desktop study loop usable. Both still assume the
user is at the machine. M3 closes the capture gap: save the page you are reading from
Chrome in one action, and expose the store through a stable local API so the extension,
CLI and future agents all speak the same contract.

The API is also the foundation for M4's AI refresh and audit work. M3 does not build those
endpoints, but it fixes their shape so M4 can add them without breaking clients.

## 2. Goals

1. **One-click capture.** A Chrome extension saves the current page to the inbox (or a
   chosen lane), with a keyboard shortcut and a context-menu entry.
2. **Pairing without typing.** The extension asks; the desktop app shows a native approval
   prompt; approval delivers the token and remembers the extension origin.
3. **A real local contract.** Versioned JSON over loopback with bearer auth, consistent
   errors, keyset pagination and CORS restricted to paired extension origins.
4. **Works with the app closed.** `lestuds serve` runs the API and extraction worker
   headless; the desktop app hosts the same stack while open.
5. **CLI on the same contract.** `add`, `list`, `search` and `triage` use HTTP when the
   server is reachable and fall back to direct SQLite when it is not.
6. **Visible, limited settings.** Port, token copy/rotate, paired origins, and an optional
   auto-file default — no general preferences editor yet.

## 3. Non-goals for M3

- Run, suggestion, verdict, review, audit and refresh endpoints — M4, together with their
  tables and screens.
- MCP server (M4), phone reader (later), sync, accounts, cloud calls.
- Extension reading or extracting page text; the app fetches.
- Per-client tokens, OAuth, or pairing while only `lestuds serve` is running.
- Section edit/delete, full-text search UI in the app, batch triage, or non-article screens.
- HTTPS: loopback only, HTTP, never bound to `0.0.0.0`.

## 4. Anti-goals

- **Setup friction that kills capture.** If saving a page needs a token copied from a file,
  the extension will go unused. Pairing is one approval in each surface.
- **Secrets in the wrong places.** No token in URLs, query strings, logs, page content or
  extension sync storage.
- **Browser-origin access.** A normal web page must not be able to read or mutate the API,
  even though it can reach loopback.
- **Silent failure.** "App not running", "not paired", "token rotated", and duplicates each
  show a specific message with the next action.
- **Two sources of truth.** The CLI and app keep using the same SQLite database and the same
  core rules; HTTP is a transport, not a second implementation.

## 5. Constraints

- Existing crates stay GPUI-free except `lestuds-desktop`; API lives in a new
  `lestuds-api` crate used by both the app and `lestuds serve`.
- The API is versioned (`/api/v1`), additive where possible; M4 endpoints are reserved but
  absent (404) until implemented.
- Token file stays `0600` in the app support directory; configuration is JSON in the same
  directory.
- Strict lints, `just gate`, and contract/security tests apply. Extension code is plain
  MV3 JavaScript with tests runnable via Node's built-in test runner.
- The API server runs on a background runtime; no request handling on the GPUI thread.

## 6. Approaches considered

| Decision | Options | Chosen | Why |
|---|---|---|---|
| API breadth | Full §7.2 surface now / only endpoints the extension and CLI need | Narrow now | Runs/suggestions/verdicts need M4 tables and review screens; stubs would be churn. The versioned contract leaves room. |
| Pairing | Paste token / typed short code / app approval | App approval | Best first-run experience; the app is already required for the extension; one decision in each surface and no code to type. |
| Server process | Always-on daemon / app-hosted with `serve` | App-hosted + `serve` | Matches the spec and keeps a personal app dependency-free; `serve` covers cron/agents. |
| CLI transport | Always direct SQLite / HTTP-first with fallback | HTTP-first | One contract, exercised by the CLI, with the M1 durability fallback intact. |
| Token scope | Per-origin tokens / one bearer token | One token | Single user, loopback; revocation is by origin or rotation. Per-client tokens add state without a threat to justify it. |

## 7. Pairing

The extension runs on `chrome-extension://<id>`; the browser supplies that `Origin` on every
request and it cannot be forged by a web page.

1. The extension popup shows **Connect to lestuds** and calls
   `POST /api/v1/pair/requests` with `{"client_name": "lestuds for Chrome"}`.
2. The server rejects anything whose `Origin` is not `chrome-extension://…`, applies a rate
   limit (one new request per origin per 5 s, at most 3 pending), and stores a request for
   120 s with status `pending`.
3. The app receives the request on an internal channel and raises a native modal:
   “lestuds for Chrome (chrome-extension://<id>) wants to connect” with Allow / Deny. The
   prompt shows the origin; approval is explicit.
4. Allow adds the origin to `paired_origins`, marks the request `approved`, and the
   extension’s poll (`GET /api/v1/pair/requests/{id}`, same Origin) returns
   `{"status":"approved","token":…,"api_url":…}`. Approved polling is idempotent: every
   poll from the same Origin inside the request’s 120-second lifetime re-delivers the token
   and `api_url`, so a lost response does not force re-pairing. The request expires after
   120 seconds. Deny and expiry return their status.
5. The extension stores the token in `chrome.storage.local` (never sync). The app’s settings
   list paired origins with a Remove action; removing an origin makes its requests 403 until
   it pairs again. Token rotation invalidates every client.

Pairing is only available while the desktop app is running; `lestuds serve` logs that pairing
is unavailable and continues to serve the existing token. Pair requests live in memory and
never touch the database.

Pairing responses are explicit so the popup can name the next action:

- `503 pairing_unavailable` — lestuds is running headless; start the app.
- `200 {"status":"pending"}` — waiting for the approval prompt.
- `200 {"status":"approved","token":…,"api_url":…}` — approved; the extension stores both.
  Repeated polls inside the 120 s window return the same values.
- `200 {"status":"denied"}` — the user declined; show Re-pair, do not retry automatically.
- `410 pair_expired` — the 120 s window elapsed; start a new request.
- `404` — unknown id or a different Origin; treat as unpaired.
- `429 rate_limited` — too many requests; back off and show a short wait.


## 8. API surface (v1, M3)

All routes are JSON over `127.0.0.1:8765` (configurable). `GET /health` is unauthenticated
and returns only `{"status":"ok","version":…}`. Everything else requires
`Authorization: Bearer <token>`.

```
GET  /api/v1/health                     # unauthenticated

POST /api/v1/pair/requests              # chrome-extension origin only, no token
GET  /api/v1/pair/requests/{id}         # same origin only

GET  /api/v1/sections
POST /api/v1/sections                   # {name, kind?}

GET  /api/v1/items?state=&section=&since=&q=&limit=&cursor=
POST /api/v1/items                      # capture or manual; see payload below
GET  /api/v1/items/{id}
PATCH /api/v1/items/{id}                # title, priority, est_minutes, notes (never state or snooze)
POST /api/v1/items/{id}/triage          # {section_id | section_name, est_minutes?}
POST /api/v1/items/{id}/complete
POST /api/v1/items/{id}/snooze          # {until}
POST /api/v1/items/{id}/progress        # {fraction}
GET  /api/v1/items/{id}/content         # {html, text, word_count}
```

Rules:

- **Capture payload**: `POST /items` accepts
  `{url, title?, byline?, site?, medium?, total_minutes?, est_minutes?, section_id?, section_name?}`.
  Missing metadata is filled by extraction. A capture that names a section is filed at the
  lane tail; otherwise it lands in the inbox unless the auto-file default applies. Manual
  items (no URL) are limited to `book` and `project`, matching the core rule.
- **Duplicates**: a canonical-URL match returns `409` with
  `{"error":{"code":"duplicate","message":…,"details":{"existing_item_id":"…"}}}`.
  `?force=true` returns the existing item (`200`) and re-arms its extraction job instead of
  inserting a second row — there is no true-duplicate mode in v1.
- **Search**: when `q` is present, the response is bm25-ordered hits shaped as
  `{"items":[{"item":…,"snippet":…,"score":…}],"next":null}`; `state`, `section` and `limit`
  apply, `since` and `cursor` are ignored. Without `q`, the response is the normal item page.
- **Triage** by `section_name` creates the section at the end of the lane, matching the CLI.
- **PATCH** is partial: absent fields are unchanged, `null` clears `est_minutes` or `notes`,
  `title` must be non-empty, `priority` must be finite. It never changes `state` or
  `snoozed_until`; those go through the actions below so the core state machine stays
  authoritative.
- `snooze` applies the core rule (only `queued`/`reading`; `409` otherwise).
- `progress` accepts only finite values in `[0,1]` and only for `reading` items (M2 rule).
- Pagination is keyset (`limit` default 100, max 500, opaque cursor).
- Errors are `{"error":{"code":"…","message":"…","details":…}}` with
  400/401/403/404/409/410/429/500/503.


CORS: preflight and responses allow only configured paired origins. Pair endpoints allow
any `chrome-extension://` origin, require `Content-Type: application/json`, and carry no
credentials. Web origins get no CORS headers and are rejected on the pair route by Origin.

Authentication compares the bearer token in constant time. The token never appears in the
URL, logs or error bodies.

## 9. Chrome extension

Manifest V3, permissions `activeTab`, `scripting`, `storage`, `contextMenus`; host permissions
`http://127.0.0.1/*` and `http://localhost/*` so the extension still works if the port changes.
The paired `api_url` carries the actual port.


- Popup states: not running (with a short “start lestuds” hint), unpaired (Connect), paired
  (Save + lane dropdown), saving, saved, duplicate (link to the existing item), unauthorized
  (Re-pair).
- The main button saves to the inbox; the dropdown saves directly to a lane. If the app’s
  auto-file setting is on, the main button uses the last-used lane instead.
- `Ctrl+Shift+L` (macOS `Cmd+Shift+L`) saves without opening the popup; the badge shows
  success/failure; a context-menu item saves a link.
- A content script reports canonical URL, title, byline/site, and video duration when
  present. The extension never extracts or stores article text.
- Settings page in the app: connection status, port, token copy/rotate, paired origins,
  auto-file toggle.

## 10. CLI and server

- `lestuds serve` runs the API plus a single-flight extraction worker (claim one job, process,
  repeat every 2 s; immediate signal on capture). The desktop app starts the same server and
  worker after opening the store and stops them on exit.
- **One worker per process.** Single-flight is a Rust guard inside each process; across
  processes safety comes from the existing `claim_job` lease. No OS lockfile is added in M3.
- **Port ownership.** A process either binds the port or reports it unavailable; it never
  attaches to another lestuds process. If the port is taken, the app shows “API unavailable
  (port in use)” and the study loop keeps working, while `serve` exits with a clear error.
  Pairing is impossible in that state because the app is not serving.
- Both surfaces share one worker guard so a manual **Extract** and the server loop cannot run
  concurrent passes inside the same process.
- **Change events.** After a successful capture, triage, complete, slow progress write, or
  section creation, the server broadcasts an in-process event. The app subscribes and
  refreshes the current view (debounced ~100 ms) so a capture from the extension or CLI
  appears without pressing Refresh. When the app is not serving (port conflict), its existing
  manual Refresh remains the fallback.
- The CLI reads `config.json` and the token file. On startup it probes `/health` with a short
  timeout; if reachable, commands use HTTP, otherwise they open SQLite directly as in M1.
- `add` over HTTP polls the new item for up to 15 s to report the extraction outcome, then
  prints the same summary; `--no-fetch` stays immediate. `list`, `search` and `triage` map to
  the endpoints above.
- Port changes require an app restart and are labelled as such in settings.

## 11. Configuration

`config.json` in the app support directory:

```json
{
  "port": 8765,
  "auto_file_captures": false,
  "default_section_id": null,
  "paired_origins": ["chrome-extension://…"]
}
```

`token` remains a separate `0600` file. Missing config means defaults; invalid config is a
reported startup error, not a silent reset.

`default_section_id` is the last-used lane. Any successful lane assignment updates it —
extension dropdown, CLI `--section`, API capture with a section, app triage. It is consulted
only when a capture omits a section and `auto_file_captures` is on; if it is missing or
archived, capture falls back to the inbox and clears the value.

The first process that opens the store ensures the data directory, a `0600` token (32 random
bytes, base64url) and default config, created atomically. This may be the app, `serve`, or any
CLI command. If `/health` answers but the token is rejected, the CLI reports a token mismatch
and does **not** fall back to direct SQLite — falling back could write to a different database
than the running server. Direct fallback happens only when the server is unreachable.

## 12. Testing

- **Rust contract tests** start the API on an ephemeral port against a temp store: auth
  401/403, CORS allow/deny and preflight, sections/items/content/search, triage rules,
  duplicate 409, progress validation, pagination, error shape.
- **Pairing tests**: extension origin accepted, web origin rejected, approve delivers the
  token, deny, 120 s expiry, rate limits, removed origin 403, rotation invalidates, headless
  pairing returns 503.
- **Contract edge tests**: capture payload metadata, manual add limited to book/project,
  `?force=true` returns and re-arms, duplicate `details.existing_item_id`, `q` hit shape with
  filters, PATCH partial/null semantics, snooze rule, unauthenticated `/api/v1/health`.
- **Lifecycle tests**: port conflict leaves the app usable and `serve` failing clearly; the
  first entry point creates token/config atomically; health-200-with-wrong-token does not
  fall back; change events refresh the app after an external capture.
- **CLI tests**: HTTP path when reachable, fallback when not, `add` polling summary.

- **Extension tests** with Node's test runner: API client, pairing state machine, popup
  state transitions, duplicate/unauthorized handling; optional live test against `lestuds
  serve` on a free port.
- **Security checks**: token never logged, loopback binding, no wildcard CORS, origin
  validation on pair routes.
- Manual: unpack the extension, pair via the app, save a page, verify inbox and inline save,
  rotate the token and see re-pair.

## 13. Risks

- **CORS/origin mistakes** could expose the API to web pages; tests cover paired-only and
  web-origin rejection, and the server binds loopback only.
- **Extension ID changes** on reinstall/path change make the paired origin stale; the popup
  shows Re-pair and settings can remove the old origin.
- **Pairing prompt spoofing** is mitigated by showing the exact origin and requiring a local
  approval; a malicious local process could still pretend to be an extension, which is
  outside the loopback threat model (no other local attacker is assumed).
- **CLI/server dual writers** are safe by SQLite immediate transactions and the existing
  narrow-write discipline; tests exercise concurrent captures.
- **Dependency weight** of axum/tokio is accepted for a stable contract; the app already
  runs background work.

## 14. Calls made on the owner's behalf

1. Narrow M3 endpoint set; M4 endpoints reserved but not stubbed.
2. App-approval pairing, unavailable in `serve`.
3. One bearer token rather than per-client tokens; revoke by origin or rotation.
4. Extension default saves to the inbox, lane dropdown files directly, auto-file is opt-in.
5. `config.json` for settings, separate `0600` token file.
6. CLI `add` polls up to 15 s over HTTP for an extraction outcome.
7. Single-flight extraction worker shared by app and server.
8. Unpacked MV3 extension; no store distribution in M3.
9. No HTTPS, no remote binding, no OAuth.
10. Capture accepts client metadata (title, byline, site, medium, total/est minutes);
    manual adds are limited to `book` and `project`.
11. `?force=true` returns the existing item and re-arms extraction; duplicates never create
    a second row, and `409` carries `details.existing_item_id`.
12. `q` switches the item list to bm25 hit shape (item/snippet/score); filters and limit
    apply, cursor/since do not.
13. `PATCH` never changes state or snooze; triage/complete/snooze/progress are explicit
    actions.
14. App and `serve` never share or attach to a port; a conflict is surfaced, and the app
    stays usable without its API.
15. Single-flight extraction is per process; cross-process safety is the `claim_job` lease,
    with no OS lockfile.
16. The app runs the worker loop and subscribes to in-process change events; external
    captures refresh the view without a manual Refresh.
17. Any first entry point initializes config/token atomically; a health response with a
    rejected token is reported as a mismatch, never a silent direct-DB fallback.
18. The extension’s host permission covers loopback ports; the paired `api_url` carries the
    actual port.
19. `default_section_id` is the last-used lane, updated by any successful lane assignment.
20. Pairing responses (503 unavailable, pending, approved, denied, expired, 404, 429) are
    part of the contract and drive the popup states.


## 15. Left to the builder

- Exact axum state layout, extractor/error types, and CORS layer construction.
- Pairing request storage and the channel into the GPUI modal.
- Worker loop scheduling and shutdown details.
- Extension file layout, popup markup/CSS, and Node test harness wiring.
- Concrete table of endpoint test fixtures.
