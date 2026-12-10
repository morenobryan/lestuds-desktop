# Task 2 notes: mobile core and FFI

Rulings made while building `lestuds-mobile`, `lestuds-mobile-ffi` and the sync handle in `lestuds-ffi`.

- **T2-1 (sync stub, one place).** `lestuds_desktop::sync` is the only module that names the store's sync API. `call(&Store, &Value)` returns `sync unavailable` until the lead wires `Store::sync_call`; `call_json` wraps it in the envelope both C ABIs return (`{"type":"sync","response":...}` or `{"type":"error","message":...}`); `changes_data` says which request kinds make the iPhone core fire its change callback (`apply`, `reset`, by the request's `type` tag; adjust to the real tag names). `lestuds-ffi` and `lestuds-mobile` both route through it.
- **T2-2 (sync request is a wrapped field).** `Request::Sync { request: Value }` is `{"type":"sync","request":{...}}`, not a flattened value, because the sync API's own JSON is also tagged `type` and would collide.
- **T2-3 (reorder).** `moveItem` reuses `Store::move_item` one place at a time (each step writes one fractional priority), so no store change was needed and the "no moving across the estimate group" rule is the store's. It stops with `estimateGroupBoundary` or `atLaneEdge` and reports how many steps it took.
- **T2-4 (home layout).** The home is the App Group container's root: `lestuds.db`, `config.json`, `captures/*.json`, `widget.json`. Capture files are written to a temporary name and renamed to `*.json`; only `*.json` is read.
- **T2-5 (callback guarantee).** `MobileCore::close` waits for a callback in flight and drops the callback before it returns, so the Swift context can be freed. A nested `fire` from inside the callback is coalesced, never deadlocks.
- **T2-6 (open on the Mac sync handle).** `lestuds_sync_open` migrates the database like any store open. Open it after the app core's first push; a first-run migration race can make it return NULL (retry).
- **T2-7 (extraction on a killed process).** Jobs are leased for an hour. If iOS kills the app mid-fetch, the item stays `extracting` until the lease ends. This is the existing job queue's behaviour and was not changed.
