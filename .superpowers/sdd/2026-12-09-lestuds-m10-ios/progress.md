# M10 iPhone app: progress ledger

## Rulings

- R1 to R8 as in the design spec.
- R9 (lead, 2026-12-09): XcodeGen could not be installed in this session (blocked by the permission policy), so `Lestuds.xcodeproj` is hand-written with synchronized folder groups (objectVersion 77). Sources live in folders, and the project file lists folders, not files.
- R10 (lead, 2026-12-09): implementation subagents run on Sonnet and the final review on Opus, per AGENTS.md.
- R11 (task 3): the strings of the Mac's "iCloud sync" Settings section are Swift-owned platform chrome, an exception to M9's rule that every word comes from ViewState. Sync status describes CloudKit and the iCloud account, which only Swift can see. The copy sits in one pure file (`Sync/ICloudSyncCopy.swift`, tested), outside `Screens/` and `Shell/`, so `CopyGuardTests` still holds the screens literal-free.
- R12 (task 3): a deleted or purged CloudKit zone (fetched database deletion) re-uploads the local library through `reset` and recreates the zone. It does not delete local data, which is Apple's sample behaviour. The user's library on the device is the source of truth for a zone that vanished.
- R13 (task 3): R5 is enforced twice. No container key means no backend object exists at all. On the Mac a container key is not enough: `CloudKitBackend` reads its own code signature and refuses (`notEntitled`, shown as "This build is not signed for iCloud") before `CKContainer(identifier:)` could crash.
- R14 (task 3): if the store cannot apply fetched records after retries, the engine has already moved its change token. The handler stops saving engine state, clears the saved state and asks the coordinator to restart the engine without state, so the next fetch is a full one (the merge is idempotent). Otherwise those records would be lost silently.

## Progress

| Task | Status | Commit | Notes |
|---|---|---|---|
| 1 store sync | done, merged | c080c3f, shim wired b7b65c5 | Deviations (attempts column, sync_aliases, deferred expiry, focus re-queue, deferred progress/content) are listed in the sync section of the contract doc. |
| 2 mobile core and FFI | done, merged | 2e15505 (merge 89ac3fa) | Contract in docs/superpowers/specs/2026-12-09-lestuds-m10-mobile-contract.md. Sync stub in lestuds-desktop/src/sync.rs. `cargo deny` fails on main too (yanked serde 1.0.229, foldhash Zlib licence): pre-existing. |
| 3 LestudsSync and Mac | done, merged | 89d7eb2 | `apps/shared` package (79 tests, no iCloud needed), Mac integration (MacSyncStore, MacSyncHost, Settings section), bundle.sh key, just swift and CI. Untestable tonight: a real CKSyncEngine against iCloud. |
| 4 iPhone app | in progress (worktree lestuds-ios-t4) | | |
| 5 integration and review | pending | | |
