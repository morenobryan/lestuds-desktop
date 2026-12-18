# Lestuds M10: native iPhone app with CloudKit sync (implementation plan)

**Goal:** a native SwiftUI iPhone app with the desktop app's loop and library screens, a share extension and a widget, kept in two-way sync with the Mac app through CloudKit.

**Spec:** `docs/superpowers/specs/2026-12-09-lestuds-m10-ios-design.md`. The spec wins on any conflict unless the ledger records a ruling.

**Ledger:** `.superpowers/sdd/2026-12-09-lestuds-m10-ios/progress.md`.

## Global constraints

- Work only in the worktree `/Users/bryan/Developer/lestuds-ios`, branch `m10-ios-app`. Never touch `/Users/bryan/Developer/lestuds`.
- Bryan's real app is running and holds port 8765 with his real library. Never run `just install`, `just install-dev`, or anything that replaces or launches over his app. Manual runs set `LESTUDS_HOME` to a throwaway directory under `target/`.
- Known local failure: CLI integration tests that bind 8765 fail while his app runs. That's environmental. CI is the authority.
- AGENTS.md engineering rules apply (Rust 2021, strict Clippy with `-D warnings`, tests first, no `unsafe` outside FFI crates).
- Swift: Swift 6 language mode, warnings as errors, iOS 26 and macOS 26 minimum.
- Commit messages end with the model's `Co-Authored-By` line. Commit after each green unit.
- Do not push and do not merge. The lead opens the PR, and it stays open for Bryan's review (R8).

## Tasks

### Task 1: store sync bookkeeping (Rust)

Files: `crates/lestuds-store/src/migrations/0009_sync.sql`, `crates/lestuds-store/src/sync/` (`mod.rs`, `merge.rs`, `record.rs`, tests), `crates/lestuds-store/src/lib.rs`.

- Migration 0009: `sync_outbox`, `sync_records`, `sync_state`, `sync_deferred`, `sync_applying`, and the triggers from the spec (column-scoped on `items`, plus `sections` and `item_content`; deletes write `deleted = 1`).
- `SyncRecord`, `SyncKind`, the payload structs (serde, unknown fields ignored), and a `Store::sync_*` API covering every call in the spec's JSON contract.
- Merge rules 1 to 6 as pure functions, then apply in one write transaction behind the guard.
- Tests first: every trigger enqueues the right kind. Applying remote records doesn't echo. Last writer wins both ways. Deletes. Duplicate URL and duplicate lane name converge to the same winner on two stores. Deferred items apply once their lane arrives. The full-text index has the content after a content apply. Two in-memory stores sync to the same state through a fake relay (property-style round trips over random edit sequences).

### Task 2: mobile core and FFI (Rust)

Files: new crates `crates/lestuds-mobile` and `crates/lestuds-mobile-ffi`, plus sync calls added to `crates/lestuds-ffi`.

- `lestuds-mobile`: `MobileCore` with `Request` and `Response` enums (serde, tagged), built on `DesktopService` and the desktop label functions. Queries: bench (minutes, place, lane), lanes, lane items, inbox, item detail, reader document with restore fraction, search, settings. Commands: capture link, manual entry, complete, snooze, undo, triage (one and many), estimate, notes, position hint, pages, medium, lane move and refile, item reorder, delete and restore, lane create, rename, colour, focus, reorder and remove, reader progress, ingest share captures, widget snapshot. Sync requests forward to the store's sync API. A worker thread runs extraction jobs and calls the change callback.
- `lestuds-mobile-ffi`: `lestuds_mobile_open(home, callback, context)`, `lestuds_mobile_call(handle, json) -> char*`, `lestuds_mobile_close`, `lestuds_mobile_string_free`. No logic (R1).
- `lestuds-ffi`: `lestuds_sync_open(home)`, `lestuds_sync_call(handle, json) -> char*`, `lestuds_sync_close` for the Mac's sync coordinator. It's a separate store handle, so the app core thread isn't involved.
- `scripts/build-ios-ffi.sh`: builds the release staticlib for `aarch64-apple-ios` and `aarch64-apple-ios-sim` and makes `target/ios/LestudsMobileFFI.xcframework` with the header and module map.
- Tests: every request round-trips through JSON against a temp home. The FFI smoke test follows `lestuds-ffi`'s tests.

### Task 3: the shared `LestudsSync` package and the Mac integration (Swift)

Files: `apps/shared/Package.swift`, `apps/shared/Sources/LestudsSync/`, `apps/shared/Tests/LestudsSyncTests/`, `apps/macos` (sync coordinator start, Settings section, Info.plist key).

- A `SyncStore` protocol (async calls matching the JSON contract) that each app implements over its FFI.
- `RecordMapper` (SyncRecord to and from CKRecord, encrypted payload, content asset), `SyncCoordinator` actor, `CKSyncEngine` delegate, and a status model for Settings.
- R5: everything is gated on `LestudsCloudContainer`.
- Tests: mapper round trips, delegate behaviour against a fake store with constructed engine events where the API allows, gating.

### Task 4: the iPhone app (Swift)

Files: `apps/ios/` (`LestudsMobileKit` package, `Lestuds.xcodeproj`, `App/`, `ShareExtension/`, `Widget/`, `Config/`), `crates/lestuds-themegen` or the `swift_generated` test (second output path).

- Bridge over `lestuds-mobile-ffi`, an `@Observable` app model, the screens and patterns from the spec's table, the reader, detail, add sheet, lane management, settings, undo toast, deep links, theme, fonts and icons.
- The share extension writes capture files. The widget reads `widget.json`.
- Builds with `xcodebuild -project apps/ios/Lestuds.xcodeproj -scheme Lestuds -destination 'generic/platform=iOS Simulator' CODE_SIGNING_ALLOWED=NO build`. Package tests run on a simulator.

### Task 5: integration, gate and review

- Wire `LestudsSync` into the iPhone app. Add `just ios` and `just ios-test` and a CI job.
- Screenshots of every screen in light and dark mode on the simulator, under `target/ios-shots/` (not tracked).
- An Opus final review of the whole branch, fixes, `just check` green apart from the known port failures, PR opened and left open.
