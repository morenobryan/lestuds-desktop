# lestuds M4 — Freshness Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Keep sections current through configured research/audit commands whose output lands in a human review queue, with API, desktop review, CLI triggers and MCP access.

**Architecture:** Migration 0002 adds runs, suggestions and verdicts to the existing store. The M3 API gains the M4 endpoints and executes configured argv commands out of process. A dedicated desktop Review view and a Settings command editor consume them; a new `lestuds-mcp` crate proxies the same HTTP API over stdio.

**Tech Stack:** Rust 2021, axum/tokio, SQLite, GPUI (desktop only), serde_json, stdio JSON-RPC, Node for extension tests (unchanged), DeepSeek V4.1 Flash subagents.

**Spec:** [M4 design](../specs/2026-12-01-lestuds-m4-freshness-design.md)

## Global Constraints

- Additive `/api/v1` endpoints; no breaking M3 shapes. `/reviews` is the unified queue.
- Runs, suggestions and verdicts use `BEGIN IMMEDIATE` for writes; caps: 10 suggestions/run, 50 audit items/run; command timeout 120 s; log tail bounded (8 KB).
- No shell execution: arguments are direct argv; environment only carries the documented `LESTUDS_*` values.
- Accepting a suggestion queues at lane tail (review = triage). Delete verdicts require explicit confirmation. Audits never auto-apply.
- Dedup by canonical URL and title similarity ≥ 0.9 against items and pending suggestions; duplicates are recorded, never inserted.
- MCP is stdio-only, read/propose by default; accept/dismiss tools require `allow_review_actions = true`.
- No new GPUI dependency outside `lestuds-desktop`. Strict lints, tests-first, `just gate`.
- AGENTS.md applies: no approval pauses, auto-merge PRs, DeepSeek subagents.

## Review Focus

1. A refresh command cannot insert unbounded or duplicate items; caps and dedup hold even when the command posts twice.
2. Accepting a suggestion from review never bypasses triage rules and never creates an item for a rejected/duplicate proposal.
3. An audit verdict cannot delete an item without the explicit confirmation flag, and `replace` keeps the lane/priority while archiving the old item.
4. Command execution never goes through a shell, honors the 120 s timeout, and a second concurrent trigger for the same section/kind is rejected.
5. MCP cannot accept/dismiss unless enabled; its validation matches the HTTP API.
6. Run status/logs remain accurate after a crash or timeout (failed, not stuck running).

## File Structure

```
crates/lestuds-store/src/migrations/0002_freshness.sql
crates/lestuds-store/src/freshness/{mod,run,suggestion,verdict}.rs
crates/lestuds-store/tests/freshness.rs
crates/lestuds-api/src/routes/{runs,suggestions,verdicts,reviews}.rs
crates/lestuds-api/src/commands.rs            # argv executor, env, timeout, log
crates/lestuds-api/tests/freshness.rs
crates/lestuds-api/tests/commands.rs
crates/lestuds-desktop/src/{review.rs,review_view.rs}
crates/lestuds-desktop/tests/review.rs
crates/lestuds-desktop/src/settings*.rs       # section command editor
crates/lestuds-cli/src/commands/{suggest,audit}.rs
crates/lestuds-mcp/                            # stdio server
crates/lestuds-mcp/tests/server.rs
docs/superpowers/plans/...                     # this plan
```

### Task 1: Store — migration and freshness entities

**Files:** Create `crates/lestuds-store/src/migrations/0002_freshness.sql`, `src/freshness/{mod.rs,run.rs,suggestion.rs,verdict.rs}`; modify `src/lib.rs`; test `tests/freshness.rs`.

**Interfaces:** `RunKind { Refresh, Audit }`, `RunStatus { Running, Finished, Failed }`, `Run`, `Suggestion`, `SuggestionStatus`, `Verdict`, `VerdictGrade`, `VerdictAction`, `VerdictStatus`; `Store::{create_run, finish_run, get_run, list_runs, insert_suggestions, list_suggestions, accept_suggestion, reject_suggestion, insert_verdicts, list_verdicts, accept_verdict, dismiss_verdict, review_queue}`. IDs `RunId`, `SuggestionId`, `VerdictId`; errors in `StoreError`.

- [x] Write failing tests: migration reaches version 2 and is idempotent; create/finish/get/list runs; insertion validates kind/section/status; suggestion insert enforces the cap and marks duplicates (existing URL + similar title) without inserting; accept transitions pending→accepted in one transaction and returns the created item id; reject/duplicate guards; verdict insert validates item/grade/action and `replace` requires a URL; accept archive/delete/replace (delete without confirm errors); review queue returns pending suggestions + verdicts ordered.
- [x] Run `cargo test -p lestuds-store --test freshness`; expect missing types.
- [x] Implement the schema and typed queries with immediate transactions; reuse `canonicalize`, `titles_similar`, lane-tail allocation and core state rules. Cap constants live in the store and are public.
- [x] Run the suite and `just check`; commit `feat(store): add freshness runs, suggestions and verdicts`.

### Task 2: API — runs, suggestions, verdicts, reviews

**Files:** Create `crates/lestuds-api/src/routes/{runs,suggestions,verdicts,reviews}.rs`; modify `lib.rs`, `dto.rs`, `error.rs`; test `tests/freshness.rs`.

**Interfaces:** endpoints from design §8; DTOs `RunDto`, `SuggestionDto`, `VerdictDto`, `ReviewQueue { suggestions, verdicts }`; accept body `{ confirm?: bool }` for delete.

- [x] Write failing contract tests: run create/list/finish with 409s; suggestion batch validation (section exists, rationale, medium, URL, cap, duplicates) and status codes; accept creates a queued lane-tail item and rejects non-pending; verdict batch + accept archive/delete/replace (confirm required), dismiss; reviews shape; all endpoints inherit auth/CORS and error envelope.
- [x] Run `cargo test -p lestuds-api --test freshness`; expect 404s.
- [x] Implement handlers over Task 1, emitting change events on accept/verdict apply; map errors to 400/404/409/500 with stable codes. Do not duplicate validation in the store. Ad-hoc batches are validated before their run is created, and the store's per-section pending cap (30) bounds review load.
- [x] Run focused tests and `just check`; commit `feat(api): expose freshness review endpoints`.

### Task 3: Command hooks and triggers

**Files:** Create `crates/lestuds-api/src/commands.rs`; modify `routes/runs.rs`, config (`section_commands`), `state.rs`, `worker`/lifecycle; test `tests/commands.rs`.

**Interfaces:** `Config.section_commands: BTreeMap<String, CommandSpec { refresh: Vec<String>, audit: Vec<String> }>`; `POST /sections/{id}/refresh|audit` → `202 Run`; executor `run_command(run, spec, env, timeout) -> Outcome { status, log_excerpt }`; 409 `no_command`/`already_running`.

**Ownership:** Task 3 owns command execution *and* finishing runs. `POST /runs` remains the run-creation control path; the executor must tolerate a run that is already terminal (for example a client finished it through `POST /runs/{id}/finish` while the process was unwinding) and must not report that as a crash or overwrite the terminal state.

- [x] Write failing tests with a fixture command: trigger creates a running run, env vars include run/section/kind and API URL/token, success finishes with log excerpt/proposal count; timeout marks failed; missing command 409; concurrent trigger 409; direct argv (no shell metacharacter expansion); an already-finished run is left terminal.
- [x] Run; expect missing executor.
- [x] Implement a tokio process with piped, bounded output, 120 s timeout, and completion update. Resolve the live token under the config lock. Add `section_commands` to config with defaults and validation.
- [x] Run focused tests and `just check`; commit `feat(api): run configured section commands`.

### Task 4: Desktop review screen

**Files:** Create `crates/lestuds-desktop/src/{review.rs,review_view.rs}`; modify `main.rs`, `controller.rs`, `service.rs`; test `tests/review.rs`.

**Interfaces:** `ReviewState { suggestions, verdicts, selected, tab }`, `Refresh`, `Accept(kind,id,confirm)`, `Reject/Dismiss`; service methods `reviews()`, `accept_suggestion()`, `reject_suggestion()`, `accept_verdict(confirm)`, `dismiss_verdict()`, `trigger_run(section, kind)`.

- [x] Write failing GPUI-free tests: review load, selection, accept/reject refresh, delete confirmation required, trigger run shows running then finished, empty/error states.
- [x] Run; expect missing.
- [x] Implement service calls, controller state/key routing (`a`/`r`/`j`/`k`/Esc, confirm `d` for delete), a `Review` nav view rendering rationale/source/grade and actions, and Refresh/Audit buttons on sections in Settings or Bench. All I/O off-thread; change events refresh.
- [x] Run tests and native smoke screenshot of review with seeded pending rows; commit `feat(desktop): add freshness review screen`.

### Task 5: Settings — section commands

**Files:** Modify `crates/lestuds-desktop/src/settings.rs`, `settings_view.rs`, `main.rs`; test `tests/settings.rs`.

- [x] Write failing tests: per-section refresh/audit argv parse/save round-trip; invalid/empty clears; config lock respected; settings snapshot includes commands; UI state edits one section without touching others.
- [x] Implement a list of sections with two text fields each, a help block for env vars, save under `ConfigLock`, and no shell parsing beyond whitespace splitting (document quoting limits).
- [x] Run tests and screenshot; commit `feat(desktop): configure section commands`.

### Task 6: CLI suggest/audit

**Files:** Create `crates/lestuds-cli/src/commands/{suggest,audit}.rs`; modify `main.rs`, `api_client.rs`; test `tests/http_cli.rs`.

- [x] Write failing tests: `suggest <section>`/`audit <section>` resolve a section, trigger the run, poll status, print counts; missing command 409 message; unreachable server errors (no direct command execution); token mismatch.
- [x] Implement API client methods and polling with a bounded deadline; print `run <id>: finished|failed <n> proposals` and the log tail on failure.
- [x] Run tests and `just check`; commit `feat(cli): trigger refresh and audit runs`.

### Task 7: MCP server

**Files:** Create `crates/lestuds-mcp` (Cargo, `src/main.rs`, `src/{jsonrpc,tools,client}.rs`, `tests/server.rs`); modify workspace, CI, README.

**Interfaces:** stdio JSON-RPC; tools `list_sections`, `search_items`, `get_item_content`, `add_item`, `submit_suggestions`, `submit_audit`, `list_review_queue`; optional accept only with config flag; HTTP client reused from CLI patterns.

- [x] Write failing tests: initialize handshake, tools/list exact set, tools/call add/search with a mock API, submit suggestions/audit, review queue, no accept tools by default, config flag adds them, malformed JSON-RPC error.
- [x] Implement a line-delimited JSON-RPC server on stdin/stdout, stderr logs only, token/config from the lestuds home, and tool schemas.
- [x] Run tests and `just check`; document the MCP config in README; commit `feat(mcp): expose the freshness contract over stdio`.

### Task 8: E2E, gate and docs

**Files:** Create `crates/lestuds-api/tests/freshness_e2e.rs` (or CLI test); modify README, justfile; test extension unchanged.

- [x] Write failing acceptance: fixture refresh command posts suggestions through the API; review lists them; accept creates a queued lane-tail item; duplicate posting is counted; audit publish verdicts then archive/replace; MCP submit → review; run timeout marks failed.
- [x] Implement fixtures/docs; ensure `just gate` runs M4 suites and MCP tests (workspace) and extension tests.
- [x] Run `just gate`, `RUSTFLAGS='-D warnings' cargo check --workspace --all-targets --all-features`; record results.
- [x] Commit `test: M4 freshness end-to-end and gates`.

## Coverage and Handoff

Tasks 1–3 build the data/API/execution spine; Task 4 makes it reviewable; Task 5 configures it; Task 6 adds CLI; Task 7 opens the agent contract; Task 8 proves the loop. M5 (backup/export, no import), richer M2 UI and calendar awareness remain after M4.
