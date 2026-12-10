# Lestuds M10: the mobile core contract

`lestuds-mobile-ffi` is the only way the iPhone app reaches its data. This file is the contract the Swift code decodes. The Rust tests in `crates/lestuds-mobile` are the authority. If this file and the tests disagree, the tests win, and this file gets fixed.

## C ABI (`crates/lestuds-mobile-ffi/include/lestuds_mobile.h`, module `LestudsMobileFFI`)

```c
LestudsMobile *lestuds_mobile_open(const char *home, const char *shared, void (*cb)(void *ctx), void *ctx);
char *lestuds_mobile_last_error(void);   // why the last open on this thread returned NULL; caller frees
char *lestuds_mobile_call(LestudsMobile *, const char *json);   // never NULL; caller frees
void  lestuds_mobile_close(LestudsMobile *);
void  lestuds_mobile_string_free(char *);
```

- **Calls block.** Make them from a background actor. `call` is safe on several threads at once. `close` must not overlap any other call.
- **`open`** takes two directories: `home`, the app's private Application Support folder, which holds the database and `config.json`, and `shared`, the App Group container, which holds only `captures/` and `widget.json`. It returns NULL when either is NULL or the database can't be opened. The callback may be NULL. If `shared` holds a `lestuds.db` (with `-wal`, `-shm` and `config.json`) from an earlier build and `home` has none, `open` moves them into `home` first (R6: only the app opens SQLite, and a lock inside the App Group container gets the app killed when iOS suspends it, 0xdead10cc).
- **`close`** waits up to 3 seconds for an extraction in flight. No callback runs after it returns.
- **The change callback** runs on a worker thread after each extraction job, and after a sync call that applies or resets. Several changes may arrive as one call. Keep it quick, and never call `close` from inside it. Calling `call` from inside it is safe.
- **Every failure** comes back as `{"type":"error","message":"…"}`, and no state changes.

Build the library with `just ios-ffi` (`scripts/build-ios-ffi.sh`). It writes `target/ios/LestudsMobileFFI.xcframework` with device and Apple-silicon simulator slices.

## JSON conventions

- Requests and responses are `{"type": …, fields…}`, with camelCase field names.
- Ids are UUID strings. Times are RFC 3339.
- Absent and null mean the same thing.
- `medium` is one of `article`, `paper`, `video`, `book`, `project`, `course`, `podcast`.
- `state` is one of `inbox`, `queued`, `reading`, `done`, `archived`.
- `place` is one of `desk`, `phone`, `bed`.
- Extraction `status` is one of `pending`, `ok`, `failed`, `manual`.

## Requests

### Queries

| Request | Notes |
|---|---|
| `{"type":"bench","minutes":15,"place":"phone","lane":null}` | `minutes` null means 60+. `place` defaults to `phone`. |
| `{"type":"lanes"}` | |
| `{"type":"laneItems","lane":id}` | |
| `{"type":"inbox"}` | |
| `{"type":"library","status":"active\|done\|all","lane":id}` | Both fields are optional. `status` defaults to `all`. |
| `{"type":"item","id":id}` | |
| `{"type":"reader","id":id}` | Opens an article: `queued` becomes `reading`. Errors for non-articles and for inbox, done or archived items. |
| `{"type":"search","query":s,"limit":n}` | `limit` defaults to 20, maximum 100. |
| `{"type":"settings"}` | |

### Item commands

- `{"type":"captureLink","url":s,"medium":m}`: a bare host gets `https://`. `medium` defaults to `article`.
- `{"type":"addEntry","title":s,"medium":m,"lane":id,"minutes":n,"url":s,"notes":s}`
- `{"type":"complete","id":id}`
- `{"type":"snooze","id":id,"until":rfc3339,"preset":"laterToday|tomorrow|nextWeek"}`: `until` wins over `preset`. The default is 24 hours.
- `{"type":"undo","token":s}`. `restore` is the same thing.
- `{"type":"triage","id":id,"lane":idOrName,"minutes":n}`: a lane name that doesn't exist yet is created.
- `{"type":"triageMany","ids":[id],"lane":idOrName,"minutes":n}`
- `{"type":"setEstimate","id":id,"minutes":n,"text":"1h30"}`: `minutes` wins over `text`. Sending neither clears the estimate.
- `{"type":"setNotes","id":id,"notes":s}`
- `{"type":"setPositionHint","id":id,"hint":s}`
- `{"type":"setPages","id":id,"page":n,"totalPages":n}`
- `{"type":"setCourseProgress","id":id,"percent":0-100}`
- `{"type":"markConsumed","id":id}`
- `{"type":"setMedium","id":id,"medium":m}`
- `{"type":"moveToLane","id":id,"lane":id}`
- `{"type":"backToInbox","id":id}`: only for done or archived items.
- `{"type":"moveItem","id":id,"before":id}` or `"after":id`: reorders queued items within one lane, one step at a time.
- `{"type":"delete","id":id}`
- `{"type":"retryExtraction","id":id}`
- `{"type":"saveProgress","id":id,"fraction":0..1}`: Swift debounces. Rust writes straight away.

### Lane commands

- `{"type":"createLane","name":s}`
- `{"type":"renameLane","id":id,"name":s}`
- `{"type":"setLaneColour","id":id,"colour":0..7|null}`
- `{"type":"setFocus","lane":id|null}`
- `{"type":"moveLane","id":id,"direction":"up|down"}`
- `{"type":"removeLane","id":id}`: its items go back to the inbox.

### Other

- `{"type":"setReaderSettings","fontSize":"s|m|l","lineWidth":"narrow|medium|wide"}`
- `{"type":"ingestCaptures"}`: takes in `<shared>/captures/*.json`.
- `{"type":"widgetSnapshot","minutes":15}`: `minutes` defaults to the saved widget time (15 until `setDefaultMinutes` changes it).
- `{"type":"setActive","active":bool}`: the app is in the foreground (`true`) or not. While it is not, the extraction worker starts no new job, so no write is in flight when iOS suspends the app. `true` runs due jobs at once. Answers `ok`.
- `{"type":"setDefaultMinutes","minutes":n}`: the widget's time budget, 1 to 1440, saved in `config.json` as `widget_minutes`. The choices the app offers are in `settings.defaultMinutesOptions`.
- `{"type":"sync","request":{…}}`: passed to the store's sync API. The response is `{"type":"sync","response":…}`.

## Responses

### `bench`

Top-level fields:

- `moment {minutes, place, lane}`
- `sentence` ("15 minutes on the phone"), plus `sentenceLead` and `sentencePlace`. `sentencePlace` is the word set in italic.
- `rows` (at most 5) and `later` (at most 3), both lists of `BenchRow`. `laterLabel` is the heading over `later`.
- `lanes` for the filter chips: `{id, name, colourSlot, isFocus, count, chosen}`.
- `minutesOptions {label, minutes|null, active}` and `placeOptions {label, place, active}`.
- `counts {excludedByPlace, snoozed}`, the `footer` text, and `footerAction {label, place}` or null.
- `emptyMessage` and `inboxCount`.

`BenchRow` fields:

- Identity: `id`, `title`, `medium`, `kind`, `state`, `stateLabel`.
- Lane: `lane`, `laneId`, `laneColour`, `inFocus`.
- Length and progress: `estMinutes`, `length`, `progress`, `progressLabel`, `positionHint`.
- Extraction: `extraction {status, retrying}` and `extractionWord`.
- Link: `hasLink` and `url` (null when there is none).
- Status: `status` (`now`, `fits` or `later`), `statusLabel`, `fit` (the line that says how the item fits your time), and `sub`.
- Flags: `boarding`, `almostDone`, and `canRead` (the reader can open it: an article that is queued or reading, the same rule as the detail's `actions.openReader`).

### Lanes and lists

- **`lanes`:** `{lanes:[LaneInfo], inboxCount}`.
- **`LaneInfo`:** `{id, name, colour, colourSlot (resolved 0 to 7), isFocus, position, counts {live, queued, reading, done}, countLabel}`.
- **`laneItems`:** `{lane: LaneInfo, items:[ItemRow]}`.
- **`inbox`:** `{items:[ItemRow], count, countLine, lanes:[LaneInfo], estimatePresets:[{minutes,label}], emptyMessage}`.
- **`library`:** `{items:[ItemRow], countLine, emptyMessage}`.

`ItemRow` fields:

- Identity: `id`, `title`, `medium`, `kind`, `state`, `stateLabel`.
- Lane: `lane`, `laneId`, `laneColour`.
- Length and progress: `estMinutes`, `length`, `progress`, `progressLabel`, `positionHint`, `snoozedUntil`.
- Extraction: `extraction {status, retrying}` and `extractionLine`.
- Link: `hasLink`, `url`, `urlLine`, `siteLine`.
- `canRead`: the reader can open the item (an article that is queued or reading). Rows, search results and the detail's `actions.openReader` all use this one rule, so Swift never guesses.

### `item`

`item` has every `ItemRow` field at the top level, plus:

- `metaLine`, `byline`, `site`, `notes`, `totalPages`, `page`, `addedAt`.
- `metadata:[{label, value, colour}]`.
- `progressCaption`.
- `actions {openReader, openOriginal, complete, snooze, triage, backToInbox, moveToLane, editNotes, editPosition, editPages, editCourseProgress, markConsumed, markConsumedLabel, retryExtraction}`. These are the actions to offer for this item right now.

### `reader`

- `{id, title, metaLine, lane, laneColour, url, state, restoreFraction, hasContent, blocks, emptyMessage, endLine}`
- `settings {fontSize, fontPoints, lineWidth, columnPoints, lineHeightFactor}`

Block types:

- `paragraph {children:[inline]}`
- `heading {level, children}`
- `list {ordered, items:[[block]]}`
- `blockquote {children:[block]}`
- `codeBlock {language, text}`
- `image {src, alt}`
- `rule`

Inline types:

- `text {value}`
- `emphasis {children}`
- `strong {children}`
- `code {value}`
- `link {children, href}`
- `image {src, alt}`

### Search, settings and command results

- **`search`:** `{query, results:[{id, title, medium, kind, state, stateLabel, lane, laneId, laneColour, estMinutes, length, canRead, snippet:[{text, hit}], snippetPlain, score}]}`.
- **`settings`:** `{places:[{place, label, kinds}], kinds:[{medium, label, needsLink}], reader, fontOptions, widthOptions, estimatePresets, snoozeOptions:[{preset, label}], laneColourSlots, defaultMinutes, defaultMinutesOptions:[{minutes,label}], autoFileCaptures}`.
- **`ok`:** `{id?, laneId?, count?, changed?, message?, duplicate?, outcome?, undo?: {token, label}}`. Undo tokens are kept in memory, the newest 32 stay valid, and each works once.
- **`ingested`:** `{captured, duplicates, rejected:[{file, message}], retained, items:[{id, url, duplicate}]}`.
- **`widget`:** `{path, snapshot}`.
- **`error`:** `{message}`, a plain sentence ready to show the user.

## Files

```
<home>/lestuds.db   <home>/config.json        app-private (Application Support)
<shared>/captures/*.json   <shared>/widget.json   App Group container, shared with the extensions
```

**Capture file.** The share extension writes it under a temporary name, then renames it to `*.json`.

```json
{ "url": "https://example.com/post", "title": "A page title", "capturedAt": "2026-12-09T08:30:00Z" }
```

**`widget.json`.** It's written atomically.

```json
{"version":1,"updatedAt":"…","place":"phone","minutes":15,"sentence":"15 minutes on the phone",
 "rows":[{"id":"…","title":"…","kind":"Article","medium":"article","lane":"Rust","laneColour":0,
          "length":"7 min","estMinutes":7,"progressLabel":null,"statusLabel":"Now",
          "deepLink":"lestuds://item/<uuid>"}],
 "inboxCount":3,"emptyMessage":"Nothing fits right now."}
```

## Sync API (`lestuds_store::sync`)

Both apps reach it in the same way. The iPhone sends `{"type":"sync","request":…}` through `lestuds_mobile_call`. The Mac sends the bare request through `lestuds_sync_call` on its own handle. Both answer `{"type":"sync","response":…}` or `{"type":"error","message":…}`. Requests are tagged by `call`, and responses by `result`. Field names are snake_case here, as the store defines them.

| Request | Response |
|---|---|
| `{"call":"status"}` | `{"result":"status","enabled","pending","failed","deferred","has_state","last_sent_at","last_applied_at"}` |
| `{"call":"enable"}`, `disable`, `reset` | `{"result":"ok"}`. `reset` keeps queued deletions, so deletes made before it still reach the server. |
| `{"call":"pending","limit":50}` | `{"result":"pending","records":[SyncRecord]}`. The default limit is 100 and the maximum is 500. A live record whose row is gone is dropped from the outbox, and a row that cannot be read is parked like a refused record (it counts in `failed`), so one bad row never fails the call. |
| `{"call":"pending_ids"}` | `{"result":"pending_ids","ids":[{kind,id,modified_at,deleted}]}` |
| `{"call":"sent","acks":[{kind,id,modified_at,system_fields}]}` | `{"result":"ok"}` |
| `{"call":"apply","records":[SyncRecord]}` | `{"result":"applied","applied","deferred","dropped","local_won":[{kind,id}],"dropped_records":[{kind,id,reason}]}` |
| `{"call":"failed","kind","id"}` | `{"result":"ok"}`. After 5 failures, the record is left out of `pending` until it is edited locally again or reset. |
| `{"call":"load_state"}` | `{"result":"state","state":"base64 or null"}` |
| `{"call":"save_state","state":"base64 or null"}` | `{"result":"ok"}` |

`SyncRecord` is `{kind: section|item|progress|content, id, modified_at (Unix ms), deleted, payload, system_fields (base64 or null)}`. A tombstone has `deleted: true` and no payload. CloudKit deletions have no time, so apply them with `modified_at: 0`, which beats any pending local edit. Records in `local_won` stay in the outbox, so the next `pending_ids` poll picks them up again.

Payload fields:

- `section`: name, kind, position, is_focus, archived_at, colour.
- `item`: url, title, byline, site, medium, section_id, est_minutes, total_minutes, state, priority, total_pages, snoozed_until, extraction_status, word_count, notes, added_at, started_at, finished_at.
- `progress`: progress, position_hint, last_opened_at.
- `content`: html, text, word_count, extracted_title.

The triggers capture changes whether or not sync is on. `enable` backfills every existing row into the outbox, and `disable` clears every sync table.
