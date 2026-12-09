# M10 iPhone app: progress ledger

## Rulings

- R1 to R8 as in the design spec.
- R9 (lead, 2026-12-09): XcodeGen could not be installed in this session (blocked by the permission policy), so `Lestuds.xcodeproj` is hand-written with synchronized folder groups (objectVersion 77). Sources live in folders, and the project file lists folders, not files.
- R10 (lead, 2026-12-09): implementation subagents run on Sonnet and the final review on Opus, per AGENTS.md.

## Progress

| Task | Status | Commit | Notes |
|---|---|---|---|
| 1 store sync | done, merged | c080c3f, shim wired b7b65c5 | Deviations (attempts column, sync_aliases, deferred expiry, focus re-queue, deferred progress/content) are listed in the sync section of the contract doc. |
| 2 mobile core and FFI | done, merged | 2e15505 (merge 89ac3fa) | Contract in docs/superpowers/specs/2026-12-09-lestuds-m10-mobile-contract.md. Sync stub in lestuds-desktop/src/sync.rs. `cargo deny` fails on main too (yanked serde 1.0.229, foldhash Zlib licence): pre-existing. |
| 3 LestudsSync and Mac | in progress (worktree lestuds-ios-t3) | | |
| 4 iPhone app | in progress (worktree lestuds-ios-t4) | | |
| 5 integration and review | pending | | |
