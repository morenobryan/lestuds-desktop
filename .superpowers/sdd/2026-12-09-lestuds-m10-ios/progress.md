# M10 iPhone app: progress ledger

## Rulings

- R1 to R8 as in the design spec.
- R9 (lead, 2026-12-09): XcodeGen could not be installed in this session (blocked by the permission policy), so `Lestuds.xcodeproj` is hand-written with synchronized folder groups (objectVersion 77). Sources live in folders, and the project file lists folders, not files.
- R10 (lead, 2026-12-09): implementation subagents run on Sonnet and the final review on Opus, per AGENTS.md.
- R11 (task 3): the strings of the Mac's "iCloud sync" Settings section are Swift-owned platform chrome, an exception to M9's rule that every word comes from ViewState. Sync status describes CloudKit and the iCloud account, which only Swift can see. The copy sits in one pure file (`Sync/ICloudSyncCopy.swift`, tested), outside `Screens/` and `Shell/`, so `CopyGuardTests` still holds the screens literal-free.
- R12 (task 3): a deleted or purged CloudKit zone (fetched database deletion) re-uploads the local library through `reset` and recreates the zone. It does not delete local data, which is Apple's sample behaviour. The user's library on the device is the source of truth for a zone that vanished.
- R13 (task 3): R5 is enforced twice. No container key means no backend object exists at all. On the Mac a container key is not enough: `CloudKitBackend` reads its own code signature and refuses (`notEntitled`, shown as "This build is not signed for iCloud") before `CKContainer(identifier:)` could crash.
- R14 (task 3): if the store cannot apply fetched records after retries, the engine has already moved its change token. The handler stops saving engine state, clears the saved state and asks the coordinator to restart the engine without state, so the next fetch is a full one (the merge is idempotent). Otherwise those records would be lost silently.

- R15 (task 5): `SyncHost` (was `MacSyncHost`) and `ICloudSyncCopy` live in `LestudsSync`, so both apps share one host and one set of words. Three lines name the device (`ICloudSyncCopy.Device`). The Mac keeps only `MacSyncStore`.
- R16 (task 5): the core owns "can the reader open this": `canRead` is `medium == article && state in (queued, reading)` on bench rows, list rows and search results, the same rule as the detail's `openReader`. It no longer needs `extraction == ok` (the reader shows its own empty state), so a row whose text is still being fetched opens the reader, as the bench already did.
- R17 (task 5): the widget's time budget is `widget_minutes` in `config.json` (default 15), set by `setDefaultMinutes` (1 to 1440). It is a device setting and does not sync.
- R18 (task 5): `perform` and `coreChanged` tell sync (`localChangesMayExist`) after every write, and the reader's debounced progress save does too. The 10 second poll catches anything else.

- R19 (lead, review fixes): the iPhone database lives in the app's private Application Support; the App Group holds only `captures/` and `widget.json` (avoids 0xdead10cc). The worker pauses in the background. An older group-container database moves on first open.
- R20 (lead, review fixes): unsigned builds pass `LESTUDS_CLOUD_CONTAINER=`; `App.xcconfig` picks `App-Local.entitlements` (no iCloud, no push) when no container is set.

## Progress

| Task | Status | Commit | Notes |
|---|---|---|---|
| 1 store sync | done, merged | c080c3f, shim wired b7b65c5 | Deviations (attempts column, sync_aliases, deferred expiry, focus re-queue, deferred progress/content) are listed in the sync section of the contract doc. |
| 2 mobile core and FFI | done, merged | 2e15505 (merge 89ac3fa) | Contract in docs/superpowers/specs/2026-12-09-lestuds-m10-mobile-contract.md. Sync stub in lestuds-desktop/src/sync.rs. `cargo deny` fails on main too (yanked serde 1.0.229, foldhash Zlib licence): pre-existing. |
| 3 LestudsSync and Mac | done, merged | 89d7eb2 | `apps/shared` package (79 tests, no iCloud needed), Mac integration (MacSyncStore, MacSyncHost, Settings section), bundle.sh key, just swift and CI. Untestable tonight: a real CKSyncEngine against iCloud. |
| 4 iPhone app | done, merged | a0a6069 (merge 2817e7c) | Hand-written project (R9). Inbox rows and the dark screenshots were fixed in task 5. |
| 5 integration and review | done, awaiting Bryan's review | see `git log` on m10-ios-app | iCloud wired into the iPhone app (SyncHost and ICloudSyncCopy moved into LestudsSync, shared with the Mac), contract gaps closed (`url`, `canRead`, `setDefaultMinutes`), inbox row, screenshot script, CI `ios` job, README. Final Opus review run (two reviewers, Rust and Swift). |
| 6 review fixes | done, merged | store 733c19e..a351a46, shared/Mac a2a3372..e0a6341, iPhone 72c53e0..bc9a971 | All Opus review findings fixed with regression tests. Local gate on the merged branch: Rust fmt/clippy clean; all tests pass except 27 lestuds-cli tests (cli.rs 25, e2e.rs 2) that hit Bryan's running app on 8765 (token mismatch); Mac 200, shared 105, iOS 59 Swift tests; bundle dev ok. `cargo deny` fails as on main (yanked serde 1.0.229, foldhash licence). PR left open for Bryan (R8). |
