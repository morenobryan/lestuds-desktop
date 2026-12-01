# lestuds M4 — Freshness Design

**Status:** approved by standing agreement (no wait)
**Date:** 2026-12-01
**Owner:** Bryan

---

## 1. Intent and why

M3 gave the list a contract. M4 keeps the list current without putting a model inside the
app: an external command researches a section or audits what is already there, and its
output lands in a review queue. Bryan accepts or rejects each proposal; nothing enters or
leaves a lane automatically.

## 2. Goals

1. **Runs, suggestions, verdicts.** Persist each refresh/audit invocation, its proposals
   and its judgements, with status and provenance.
2. **A real review loop.** A desktop review screen shows pending suggestions and verdicts
   with rationale; accept/reject applies one item at a time.
3. **Configured research commands.** Each section can have a refresh command and an audit
   command (argv arrays). Running one executes it out of process with the run's context and
   records status, duration and a log excerpt.
4. **Caps and dedup.** A refresh run is capped (default 10 suggestions) and duplicates are
   recorded, not inserted. An audit is capped (default 50 items) and verdicts are
   proposals only.
5. **MCP access.** A stdio MCP server exposes search/add/submit/review-queue tools for
   agents, with accept/dismiss disabled unless explicitly enabled.
6. **CLI parity.** `lestuds suggest <section>` and `lestuds audit <section>` trigger the
   configured command through the API and report the run.

## 3. Non-goals

- Embedded model calls, API keys, web search inside the app.
- Automatic acceptance, automatic deletion, scheduled background research in M4.
- Instapaper/Pocket import (excluded), phone reader, sync, accounts.
- Rich diffing of superseded articles; a replacement URL and a one-line reason suffice.

## 4. Anti-goals

- A firehose: uncapped suggestions or a review screen that cannot be emptied.
- Silent deletion: audits propose, humans dispose.
- Provider lock-in: commands are argv arrays, not app integrations.
- Shell injection: configured argv runs directly, never through a shell; run context is
  environment only.

## 5. Constraints

- Build on the M3 API/token/pairing and the existing store; new tables via migration 0002.
- Strict lints and `just gate`; no GPUI dependency in core/store/api/mcp.
- Run commands with a timeout (120 s), bounded output capture, and no inherited secrets
  beyond the documented environment.
- Review writes are narrow and transactional; accepted suggestions/verdicts use the same
  core rules as M1/M2.
- MCP is stdio-only and local.

## 6. Approaches considered

| Decision | Options | Chosen | Why |
|---|---|---|---|
| Who executes commands | App only / API trigger / external-only | API trigger used by app + CLI | One execution path, testable without GPUI, and `serve` can run it too. |
| Review surface | Inline badges / dedicated screen / modal | Dedicated Review view | Suggestions and verdicts need rationale and bulk context; a modal is too small. |
| MCP accept rights | Full access / read+propose only | Read+propose; opt-in accept | Safe default for agents; explicit config for trusted automation. |
| Audit scope | Whole section / capped batch | Capped batch (50) | Bounded work and bounded review load. |

## 7. Data (migration 0002)

`runs(id TEXT PK, kind TEXT CHECK refresh|audit, section_id TEXT, status TEXT
running|finished|failed, started_at, finished_at, log_excerpt TEXT, proposal_count INTEGER)`

`suggestions(id PK, run_id, section_id, url, url_key, title, medium, est_minutes,
rationale, source, status pending|accepted|rejected|duplicate, existing_item_id,
created_at)`

`verdicts(id PK, run_id, item_id, grade fresh|dated|superseded|broken, reason,
replacement_url, proposed_action none|archive|delete|replace, status
pending|accepted|dismissed, created_at)`

Indexes on `(status)`, `(section_id)`, `(run_id)`, and `url_key`.

## 8. API (additive to /api/v1)

```
GET  /runs?kind=&section=
POST /runs                         # {kind, section_id}; starts the configured command
GET  /runs/{id}
POST /runs/{id}/finish             # internal/command completion; 409 if not running

GET  /suggestions?status=&run=
POST /suggestions                  # {run_id?, section_id, items:[...]}; validates, caps, dedups
POST /suggestions/{id}/accept
POST /suggestions/{id}/reject

GET  /verdicts?status=&section=
POST /audits                       # {run_id, verdicts:[...]}
POST /verdicts/{id}/accept
POST /verdicts/{id}/dismiss

GET  /reviews?status=pending       # unified queue
POST /sections/{id}/refresh        # trigger run (same as POST /runs)
POST /sections/{id}/audit
```

Accepting a suggestion inserts `queued` at the lane tail (review doubles as triage) and
links `existing_item_id` in the suggestion. Accepting a verdict applies archive (default),
delete (confirmed), or replace; replace archives the old item and inserts the replacement
at the same priority and lane. Audit verdict acceptance never auto-applies without the
endpoint call.

Validation: suggestion URL canonicalized; section exists; medium valid; rationale
non-empty; run must be refresh for suggestions and audit for verdicts; caps enforced per
run; duplicates (canonical URL or title similarity ≥0.9) stored with status duplicate.
Verdicts must reference an existing item; `replace` requires a canonical replacement URL;
`broken` may omit it.

## 9. Command hooks

Config gains `section_commands: { "<section-id>": { "refresh": ["cmd","arg"], "audit":
[...] } }`. `POST /runs` creates a running run, resolves the argv, spawns it with
`LESTUDS_API_URL`, `LESTUDS_TOKEN`, `LESTUDS_RUN_ID`, `LESTUDS_SECTION`,
`LESTUDS_SECTION_KIND`, and a 120 s timeout. Stdout/stderr are captured to a bounded tail
for `log_excerpt`; the run finishes when the process exits, with status and proposal count.
A missing command returns 409 `no_command`. Commands run out of process, direct argv, no
shell. A run that is still running rejects a second trigger for the same section/kind.

File mode and token handling reuse M3; the environment carries the live token only to the
configured process.

## 10. Review UI

A `Review` view beside Bench/Inbox shows two columns: Suggestions and Verdicts (pending
first), each row with section, title, rationale, source/grade, and links. Accept/Reject
buttons; verdicts show the proposed action. Keyboard: `a` accept, `r` reject, `j/k`
navigate, `Esc` back. Empty state explains how to configure a command. Accepting refreshes
the bench/inbox via the normal change event.

`Settings` gains a "Section commands" list: per section, refresh argv and audit argv as
space-separated fields, saved under the config lock. A short help block documents the
environment variables and the no-shell rule.

## 11. MCP

New crate `lestuds-mcp` (stdio JSON-RPC 2.0). Tools: `list_sections`, `search_items`,
`get_item_content`, `add_item`, `submit_suggestions`, `submit_audit`,
`list_review_queue`. It proxies to the M3 API with the token. Validation mirrors the API;
accept/dismiss tools are absent unless `allow_review_actions = true` in config. Tool
results are JSON text content. The server logs to stderr only.

## 12. Testing

- Store: migration, run lifecycle, suggestion/verdict CRUD, caps, dedup, status guards.
- API: all endpoints, validation, 409s, review queue, accept creates at lane tail,
  verdict actions, run completion, command triggers.
- Hooks: fake command (Rust fixture or shell script) writes suggestions; timeout; missing
  command; env vars; run record/log.
- Desktop: review state/actions GPUI-free; accept/reject refresh; settings command save.
- CLI: suggest/audit trigger and report; HTTP error cases.
- MCP: initialize/list tools/call with a mock HTTP server; accept tools absent by default.
- E2E: refresh command files suggestions → review → accept → item; audit verdict → archive;
  MCP submit → review.

## 13. Risks

- Command execution is user-configured code; it runs with the user's privileges by design.
- Review overload is bounded by caps and the duplicate status.
- Audits can propose destructive actions; accept requires explicit confirmation for delete.
- MCP accept rights are opt-in; the default is read/propose.

## 14. Calls made on the owner's behalf

1. API-triggered command execution shared by app and CLI (`serve` included).
2. Dedicated Review view; accept/reject only.
3. MCP read/propose only unless configured otherwise.
4. 10 suggestions/run, 50 audit items/run, 120 s command timeout defaults.
5. Duplicate suggestions are recorded with `duplicate` status, never inserted.
6. Accepted suggestions are `queued` at lane tail; review doubles as triage.
7. Delete verdicts require a confirmation flag in the accept request.
8. Section commands are argv arrays in `config.json`, edited in Settings.

## 15. Left to the builder

- Exact review layout, keyboard focus scopes, and empty/error states.
- MCP JSON-RPC framing and tool schema details.
- Command log capture format and truncation.
- Fixture command used by tests.
