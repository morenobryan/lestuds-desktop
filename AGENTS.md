# lestuds — working agreement

This file records the standing instructions Bryan gave for this repository. They apply to
future sessions unless he changes them.

## Delivery

- Open a pull request for each milestone branch and **merge it immediately** once checks are
  green. Do not leave PRs waiting for review.
- Do not pause for design or plan approval. Write the design and implementation plan, commit
  them, then implement. Record decisions and rulings in the plan's SDD ledger.
- Keep going until the agreed scope is complete. Report progress; stop only for the
  irreversibles: destructive data operations, security-sensitive actions, or side effects
  outside this repository that norms say to ask about first.

## Scope

Build all of v1, plus the richer M2 desktop UI and calendar awareness. Explicitly skip
Instapaper and Pocket import; backup and export remain in scope.

Milestones:

1. M1 — store and CLI (done)
2. M2 — GPUI desktop loop, then the richer UI (section focus, reordering, batch triage,
   search palette, reader settings, non-article screens)
3. M3 — local API, pairing, Chrome extension, CLI over HTTP, settings
4. M4 — AI refresh/audit contract, review queue, command hooks, MCP
5. M5 — backup/export and lifecycle polish (no import)
6. Calendar awareness — read free/busy to prefill the moment, opt-in
7. M9 — SwiftUI front end replaces GPUI

## Engineering rules

- Rust 2021, `unsafe_code = "forbid"`, strict Clippy (`all`/`pedantic`/`nursery`) with
  `-D warnings`, tests-first, and `just gate` on every merge.
- SwiftUI stays at the edge: core, store, extract, api and lestuds-desktop have no UI dependency; only `lestuds-ffi` may use `unsafe` (M9 R1).
- No network or SQLite work on the render/key thread. Loopback only; no secrets in URLs,
  logs or browser storage other than the extension's local token.
- Narrow, transactional writes; preserve concurrent edits; the core state machine is the
  authority for item state.
- Use Opus for implementation plans and final reviews; use Sonnet for implementation,
  intermediate review and other subagent work, unless Bryan asks otherwise.

## Pointers

- Design: `docs/superpowers/specs/`
- Plans and ledgers: `docs/superpowers/plans/`, `.superpowers/sdd/`
- Run the product: `just gate`; `LESTUDS_HOME=<throwaway> just app`; `cargo run -p lestuds-cli -- serve`
