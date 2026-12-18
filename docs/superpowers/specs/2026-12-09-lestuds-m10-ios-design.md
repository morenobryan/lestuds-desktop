# Lestuds M10: native iPhone app with CloudKit sync (design)

## Intent

Bryan wants lestuds on his iPhone at any time, with the same library as the Mac, kept in sync both ways. The iPhone app is native SwiftUI, follows Apple's Human Interface Guidelines, ships through the App Store, and still looks like lestuds: the warm paper ground, the ink accent, the amber lamp, the lane colours, Newsreader for reading and Instrument Sans for interface text.

This milestone assumes a paid Apple Developer account. Sync uses CloudKit, so there is no server of ours to run.

## What changes in the v1 design

The v1 design (`2026-11-25-lestuds-design.md` §3) lists "a phone app" and "sync, accounts" as non-goals and says "one machine, one database". This milestone replaces that premise. Each device keeps its own SQLite database. The store records every local change in an outbox. CloudKit carries the changes between devices. Apple's iCloud account is the account, so lestuds has no account system.

## Goals

1. An iPhone app with the desktop app's core loop: pick a moment, see up to five ranked items, open one, read it, mark it done or snooze it.
2. The same library screens: lanes with their items, the inbox with triage (one at a time and in batches), search, item detail, adding a link or a manual entry, and lane management (create, rename, colour, focus, reorder, remove).
3. The reader shows stored text, remembers the position, and syncs it.
4. Two-way sync between the Mac app and the iPhone app through the private CloudKit database. Either device works offline and catches up later.
5. Capture from any iPhone app through a share extension.
6. A home screen and lock screen widget that shows what's next.

## Non-goals

- The review queue (refresh suggestions and audit verdicts). The configured commands run on the Mac only, and runs, suggestions and verdicts stay local to the Mac. Accepting a suggestion creates an item, and the item syncs.
- The local API, the browser extension pairing, MCP, command hooks, backup and export on the iPhone. They stay Mac features.
- Calendar awareness on the iPhone. This is a follow-up (EventKit is available on iOS, so it can come later).
- An iPad or Mac Catalyst layout. The iPhone layout runs on iPad as an iPhone app.
- Sharing a library with another person. CloudKit's private database is per iCloud account.

## Constraints

- The AGENTS.md rules stand: Rust 2021, `unsafe_code = "forbid"`, strict Clippy, tests first, `just gate`.
- Only FFI crates may use `unsafe`. This milestone adds one: `lestuds-mobile-ffi`. Ruling R1 from M9 applies to it word for word.
- No SQLite or network work on the main thread in Swift.
- Business rules stay in Rust: ranking, state transitions, labels, validation and merge rules. Swift owns navigation, layout, gestures and platform effects.
- The core state machine stays the authority for item state.
- iOS 26 minimum, Swift 6 language mode, warnings as errors.

## Architecture

```
            iPhone                                   Mac
 ┌─────────────────────────────┐        ┌─────────────────────────────┐
 │ SwiftUI (LestudsMobileKit)  │        │ SwiftUI (LestudsKit)        │
 │  screens, navigation        │        │  existing screens           │
 │  LestudsSync (CKSyncEngine) │        │  LestudsSync (CKSyncEngine) │
 ├─────────────────────────────┤        ├─────────────────────────────┤
 │ lestuds-mobile-ffi (C ABI)  │        │ lestuds-ffi (C ABI)         │
 │ lestuds-mobile (MobileCore) │        │ lestuds-desktop (AppCore)   │
 ├─────────────────────────────┤        ├─────────────────────────────┤
 │ lestuds-desktop::service    │        │ lestuds-desktop::service    │
 │ lestuds-store (+ sync)      │        │ lestuds-store (+ sync)      │
 │ lestuds-core, -extract      │        │ lestuds-core, -extract      │
 └──────────────┬──────────────┘        └──────────────┬──────────────┘
                │        CloudKit private database      │
                └──────────────► zone "Lestuds" ◄───────┘
```

### Sync bookkeeping in the store (`lestuds_store::sync`)

Change capture uses SQLite triggers, so every writer is covered without edits: the desktop app, the CLI, the local API, MCP and the iPhone app.

- **`sync_outbox(kind, id, modified_at, deleted)`**, primary key `(kind, id)`. Triggers upsert a row on every insert, update or delete of a synced row and set `modified_at` to the current time in milliseconds.
- **`sync_records(kind, id, system_fields)`** keeps CloudKit's encoded system fields (the change tag) for the last server version of each record. The store treats it as opaque bytes.
- **`sync_state(key, value)`** keeps the serialized `CKSyncEngine` state and the device's "sync enabled" flag.
- **`sync_deferred(kind, id, payload, modified_at)`** holds incoming records that can't be applied yet, such as an item whose lane hasn't arrived. Every apply retries them.
- **`sync_applying`** is a one-row guard table. Applying remote records inserts the guard row at the start of the transaction and deletes it before commit. Every trigger has `WHEN NOT EXISTS (SELECT 1 FROM sync_applying)`, so remote writes never echo back into the outbox. Only the single writer connection writes, so no other connection sees the guard row.

The record kinds and what each one carries:

| Kind | Source | Fields |
|---|---|---|
| `section` | `sections` row | name, kind, position, is_focus, archived_at, colour |
| `item` | `items` row minus reading progress | url, title, byline, site, medium, section_id, est_minutes, total_minutes, state, priority, total_pages, snoozed_until, extraction_status, word_count, notes, added_at, started_at, finished_at |
| `progress` | `items` reading columns | progress, position_hint, last_opened_at |
| `content` | `item_content` row | html, text, word_count, extracted_title |

The item triggers are column-scoped. `AFTER UPDATE OF progress, position_hint, last_opened_at` enqueues `progress`. `AFTER UPDATE OF <the item columns>` enqueues `item`. Reading on the phone therefore never overwrites a triage made on the Mac. `updated_at` is in neither list because every write touches it. `url_key` and `name_key` are derived again on apply, not synced.

**Merge rules.** These are pure functions in `lestuds_store::sync::merge`, unit-tested.

1. **Last writer wins per record**, using `modified_at`. A remote record is applied when there is no pending outbox row for it or when the remote copy is newer. Otherwise the local change wins and stays in the outbox. Ties break on the larger device-independent value: the record's JSON compared byte for byte, so both devices pick the same winner.
2. **Deletes win over edits** of the same record at the same or earlier time.
3. **Duplicate URL.** Two devices can capture the same link as different items, which collides on `url_key`. The item with the smaller `(added_at, id)` wins on both devices. The loser is deleted, and the delete syncs.
4. **Duplicate lane name.** Two lanes with the same name collide on `name_key`. The lane with the smaller id wins. The loser's items move to the winner, and the loser is deleted.
5. **Focus.** Applying a lane with `is_focus = 1` clears the flag on every other lane first.
6. **Item invariants.** An incoming item must pass `lestuds-core`'s state rules (`inbox` exactly when it has no lane). An item that fails is dropped and logged, never half-applied. An item whose lane isn't known yet goes to `sync_deferred`.

Apply order inside one transaction: sections, items, progress, content, then deletes. Applying `content` also rewrites the full-text index through the store's existing content path.

Only the capturing device extracts. An incoming item with `extraction_status = pending` doesn't queue a job on the receiving device, because the result syncs from the device that captured it. A failed extraction can be retried from either device.

**The JSON contract** (`SyncRecord`), shared by both FFI crates:

```json
{ "kind": "item", "id": "uuid", "modified_at": 1765300000000, "deleted": false,
  "payload": { ... }, "system_fields": "base64 or null" }
```

Calls: `status`, `enable` (puts every existing row in the outbox), `disable`, `pending { limit }`, `pending_ids`, `sent { acks }`, `apply { records }`, `failed { kind, id }`, `load_state`, `save_state { state }`, `reset` (after an account change or a deleted zone: clears system fields and engine state and puts everything back in the outbox).

### CloudKit (`LestudsSync`, shared Swift package in `apps/shared`)

- **Database.** The private database, custom zone `Lestuds`. The container comes from the Info.plist key `LestudsCloudContainer`. When the key is empty or missing, sync is off and the app works offline. Builds without a team and container (CI, the simulator, ad-hoc Mac bundles) therefore never touch CloudKit.
- **Records.** Each record has record type = kind and record name = `<kind>.<uuid>`. Fields go in `encryptedValues["payload"]` as JSON plus `modifiedAt`, so the data is end-to-end encrypted when Advanced Data Protection is on. `content` stores its HTML and text as a `CKAsset`, because records are limited to 1 MB.
- **Engine.** `CKSyncEngine` does scheduling, retries, push subscriptions and batching. The delegate:
  - `stateUpdate`: save the serialized state in the store.
  - `fetchedRecordZoneChanges`: send modifications and deletions to `apply`.
  - `sentRecordZoneChanges`: send acks to `sent`. On `serverRecordChanged`, apply the server record (the merge decides) and queue the record again if the local copy won. On `zoneNotFound`, create the zone and resend.
  - `accountChange`: call `reset`.
  - `nextRecordZoneChangeBatch`: build records from `pending`.
- **Local changes.** A `SyncCoordinator` actor polls `pending_ids` after each local command and on a 10-second timer while the app is active, and adds the ids to the engine's pending changes. It also calls `fetchChanges` and `sendChanges` when the app becomes active.

### Mobile core (`lestuds-mobile`)

The iPhone uses native navigation. A tab bar keeps each tab's stack alive, and the back swipe shows the previous screen. A single pushed `ViewState` like the desktop's can't represent several live screens at once, so the iPhone core is request and response:

- `MobileCore::open(home)` opens the store and starts one background worker for extraction jobs.
- `MobileCore::call(Request) -> Response` runs one query or command synchronously. Swift calls it from a background actor, never the main thread.
- A change callback fires when the worker or a sync apply changes data, so screens fetch again.

Requests reuse `lestuds_desktop::DesktopService` (the shared service layer: bench ranking, triage, progress, lanes, search, reader documents). Rust computes the labels Swift shows (fit, spare time, duration, status, extraction state) with the desktop's label functions, so both apps word things the same.

`lestuds-desktop` already builds for `aarch64-apple-ios` and the simulator: its build script skips the calendar helper on non-macOS targets. Renaming `DesktopService` to a platform-neutral name is a follow-up, not part of this milestone.

### iPhone app (`apps/ios`)

- **`LestudsMobileKit`** is a SwiftPM package with every screen, the bridge, the theme, fonts and icons. It's testable with `xcodebuild test` on the simulator.
- **`Lestuds.xcodeproj`** has three targets: the app, `LestudsShare` (share extension) and `LestudsWidget` (WidgetKit). It uses Xcode's synchronized folders, so the project file doesn't list each source file.
- **The Rust library** is built into `target/ios/LestudsMobileFFI.xcframework` (device and simulator) by `scripts/build-ios-ffi.sh` and linked as a binary target.
- **The data home** is the app's private Application Support folder (`Lestuds`): the database and `config.json`. Only `captures/` and `widget.json` live in the App Group container (`group.dev.lestuds.Lestuds`), so no SQLite lock is ever held in a shared container. A database left in the group container by an earlier build moves to the private home on first open. While the app is in the background, the Rust worker starts no new extraction job.
- **Share extension.** It writes one JSON file per capture into `captures/` in the App Group container and exits. The app takes them in when it becomes active. The extension never opens SQLite: holding a database lock in a shared container while iOS suspends the process gets it killed (`0xdead10cc`).
- **Widget.** After each change, the app writes `widget.json` (the top bench rows for the phone and the default minutes) into the App Group container and asks WidgetKit to reload. The widget reads only that file. Tapping a row opens `lestuds://item/<uuid>`.

#### Screens and the HIG

| Tab | Screen | Native patterns |
|---|---|---|
| Now | the bench: minutes chips (5, 15, 30, 60+), place (desk, phone, bed; phone by default on iPhone), lane filter, up to five ranked rows | `List` with swipe actions (Done on the leading edge, Snooze on the trailing edge), context menus, pull to refresh, an undo toast after Done, Snooze and Delete |
| Lanes | every lane with its colour, count and focus star; tap a lane to see its items in priority order | `NavigationStack`, drag to reorder in edit mode, swipe to delete, a "New lane" sheet, a lane settings sheet (rename, colour, focus, remove) |
| Inbox | untriaged items, with a badge for the count | multi-select in edit mode for batch triage, a triage sheet with lane and estimate pickers |
| Search | full-text search across title and stored text | `.searchable`, highlighted snippets |

The Add button (toolbar `+`) opens a sheet. It offers a link from the clipboard when there is one, and a manual entry with title, kind, lane and estimate. Settings opens from the Now tab's toolbar and covers iCloud sync (status, last sync, sync now), reader settings, appearance and about.

The reader is a full-screen push with a hiding toolbar. It renders the desktop's `ReaderDocument` blocks natively in Newsreader, saves the scroll fraction after a short debounce, restores it on open, and offers Done, Open original (Safari view controller) and text settings. Videos, podcasts, books and items without stored text open their link in Safari or show the detail screen.

Item detail is a grouped `Form`: estimate, lane, kind, notes, position hint, pages, plus Mark done, Snooze, Move to inbox and Delete.

#### Visual identity

The theme tokens come from the same generator as the Mac (`theme_swift.rs`). The `swift_generated` test writes `Theme.swift` to both apps, so the colours can't drift. Grounds, ink, the amber lamp and star, lane colours, Newsreader for titles and reading, Instrument Sans for controls and labels, and the Tabler kind icons stay the same. Layout, controls and navigation are iOS-native: system lists, sheets, tab bar, Dynamic Type (the custom fonts scale with `relativeTo:`), and light and dark mode.

## Rulings

- **R1.** Only `lestuds-ffi` and `lestuds-mobile-ffi` may use `unsafe`, under M9's R1 rules.
- **R2.** Change capture uses triggers, not edits to every store write path.
- **R3.** Merge rules live in Rust. Swift's CloudKit code only maps records and calls the store.
- **R4.** The iPhone core is request and response. Swift owns navigation. Rust owns data and labels.
- **R5.** Sync is off unless the Info.plist names a CloudKit container. No build without one ever calls CloudKit.
- **R6.** Only the app opens SQLite, and it keeps the database in its private home. The share extension and the widget use files in the App Group container, and neither falls back to its own sandbox when the group is missing.
- **R7.** The review queue, the local API, MCP, command hooks, backups and calendar stay Mac-only in M10.
- **R8.** This milestone opens a PR and is not merged without Bryan's review (his instruction on 2026-12-09 overrides the AGENTS.md "merge immediately" rule for this PR only).

## What Bryan must do before it runs against iCloud

1. In the Apple Developer portal: create the App IDs (`dev.lestuds.Lestuds` for the Mac app, `dev.lestuds.ios` for the iPhone app plus its `.share` and `.widget` extensions), the iCloud container `iCloud.dev.lestuds`, and the App Group `group.dev.lestuds.Lestuds`.
2. Set `DEVELOPMENT_TEAM` in `apps/ios/Config/Signing.xcconfig`.
3. Set `LestudsCloudContainer` in both apps' Info.plist (or the xcconfig), and sign the Mac bundle with a provisioning profile that has the iCloud entitlement.
4. Deploy the CloudKit schema to production from the CloudKit console after the first development run.

### Enabling iCloud sync on the Mac (differs from step 3)

`scripts/bundle.sh` writes the key from the environment (`LESTUDS_CLOUD_CONTAINER=iCloud.dev.lestuds scripts/bundle.sh stable`; it is empty by default) but still signs ad hoc. An ad-hoc bundle that names a container does not crash: the app finds no iCloud entitlement in its own signature, shows "This build is not signed for iCloud" in Settings, and stays offline. To sync, re-sign the bundle with the team's identity, embed the provisioning profile as `Contents/embedded.provisionprofile`, and sign with these entitlements: `com.apple.application-identifier`, `com.apple.developer.team-identifier`, `com.apple.developer.aps-environment` (Push Notifications; the macOS key name; `CKSyncEngine` hears about the iPhone's changes through silent pushes), `com.apple.developer.icloud-services = [CloudKit]` `com.apple.developer.icloud-container-identifiers = [iCloud.dev.lestuds]` and, for a Developer ID build, `com.apple.developer.icloud-container-environment = Production`. Then switch "Sync with iCloud" on in Settings.
