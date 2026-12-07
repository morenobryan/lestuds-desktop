# Library screen

Bryan: the Bench shows at most 5 fitting items plus 3 "later" ones, filtered by place and
time, so most of his 19 live items are unreachable except through search. He chose a
separate **Library** screen as the third tab; Review becomes the fourth.

## Behaviour

- Tabs in the title bar: Bench, Inbox, **Library**, Review. Shortcuts ⌘1 Bench, ⌘2 Inbox,
  **⌘3 Library, ⌘4 Review** (was ⌘3 Review). The Shortcuts sheet's ANYWHERE row says
  "⌘1 / ⌘2 / ⌘3 / ⌘4" — "Go to Bench, Inbox, Library or Review".
- Lists every item that is queued, reading or done (never inbox or archived), ignoring the
  moment's place and time budget and the Bench's 5 + 3 limits.
- Filters (Rust-owned state, segment controls like the Bench's minutes/place):
  - Status: **Active** (queued + reading, the default), **Done**, **All**.
  - Lane: All lanes, then each lane (lane colour swatch, as the Bench's lane chips do).
- Order: lanes in display order (unfiled last), then reading before queued before done,
  then priority (as `Store::lane_items` orders), then title.
- Columns: Title (with site or byline beneath, muted), Lane (swatch + name), Kind (icon,
  `KindCellIcon`, 200 ms tooltip), Length (`duration_label`, or an em dash), Status
  ("Queued", "In progress", "Done"). Same narrowing tiers as the Bench (`BoardTier`).
- Header line: "Library" title and a count ("19 items").
- Empty states: no items at all; nothing matches the filters.
- Selection: ↑/↓ move, click selects, Enter or double-click opens. Articles open in the
  reader; every other kind opens its item screen. Esc / ⌘← / the back button return to
  the Library ("← Library"), like Bench and Inbox (`back_list`, `note_back_list`,
  `back_label`).
- Right-click Lane, Kind and Length cells: the same menus as the Bench (`SetItemLane`,
  `SetItemMedium`, the estimate menu). Those commands already take any item id.

## Data

- `Refresh` gains `library: Vec<Item>`, filled in `background::collect` from
  `DesktopService::library()` (queued, reading and done via `items_in_state`). No SQLite on
  the render thread: the controller keeps the last refresh's items and filters in memory.
- Controller: `library`, `library_selection`, `library_status`, `library_lane`.
  `selected_id`, `active_ids`, `assign_selection`, `ensure_selections` handle
  `View::Library`.

## Opening

`Command::OpenLibraryItem { id }` (and Enter on the selection): non-articles go through the
existing app-level `open_detail(id, now)`; articles through a reader-open job modelled on
`search_activate`'s `SearchActivation::Reader` branch (`background::open`,
`apply_open_commit`, `set_restore`) without the palette parts.

## Tests

Rust: library view rows, filters, ordering, empty states, open article vs detail and back
to Library, ⌘3/⌘4 navigation, fixture `library.json` blessed. Swift: decoding the fixture,
layout tiers, Command encoding.

## SDD ledger

- 2026-12-07: Library is a separate fourth view (Bryan chose it over a Bench "Show all"
  toggle or higher limits). Review moves to ⌘4.
- 2026-12-07 (implementation rulings):
  - A done article opens its item screen, not the reader: `open_article` refuses done items
    (store rule), and the item screen can show any state.
  - On the Library the Bench's moment keys (1-4, d, p, b, `/`) are inert, so they cannot
    silently change the Bench's time and place. The Inbox still passes them through.
  - The Library has no Add strip and no `a` shortcut (as before, Bench and Inbox only).
  - Row menus: `retag_item`, `set_item_estimate` and `open_estimate` now accept any id the
    session knows (`Controller::knows_item`: Bench, Inbox or Library). The store still
    refuses a lane move for a done item and Rust says why in the notice.
  - The Library has no Delete key (⌫ is inert), as on the Bench.
  - Shortcuts sheet gains a Library group; Swift layout tiers are Kind first, then Lane.
  - `Refresh.library` is read with three `items_in_state` calls (queued, reading, done);
    ordering and filtering happen in memory in `library::rows`.
