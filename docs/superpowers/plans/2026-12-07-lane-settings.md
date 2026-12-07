# Lane settings: add, rename, colour, reorder, remove

Bryan: "I don't want the lanes to be fixed. I'd like to make them customizable and have a way to
add, rename, set color, etc. in settings". Today a lane is created only as a side effect of filing
(CLI `triage --section`, MCP `section_name`, the Inbox picker's "New lane…"), its colour is its
position mod 8 (`theme::lane_colour_index`), and its name and order cannot change.

## Design

Settings gets a **Lanes** section that replaces the "Lane focus" list (focus moves into it).
One row per lane, in lane order:

`[swatch ▾] Name ............ 12 items   ★ focus   ↑ ↓   Remove`

- **Add**: a "New lane…" field under the list; Return creates an empty evergreen lane at the end.
  Blank names are ignored; a name equal to an existing lane (case-insensitive) is refused with
  "A lane called X already exists."
- **Rename**: click the name (or Return on the selected row) to edit inline; Return saves,
  Escape cancels. Same validation as Add. Renaming to the same name with different case is allowed.
- **Colour**: the swatch opens a menu of the eight lane colours (by name: Teal, Cobalt, Plum,
  Brick, Olive, Steel, Rose, Indigo) plus "Automatic" (position colour, today's behaviour).
- **Reorder**: ↑/↓ icon buttons (with 200 ms tooltips) move a lane one place. The bench groups,
  picker and chips follow the new order.
- **Remove**: two-step like item delete ("Remove…" then "Confirm remove"). The lane is archived;
  its live items (queued/reading/snoozed) go back to the Inbox, done items keep their history,
  focus is cleared if it was the focus lane, and its name becomes free for reuse. Its lane
  commands stay in config but no longer show.
- **Focus**: the star toggle from the old "Lane focus" list, unchanged behaviour.

### Decisions

- D1. Colour is stored per lane: `sections.colour INTEGER NULL CHECK (colour BETWEEN 0 AND 7)`
  (migration `0004_lane_colour.sql`). `NULL` means Automatic, so existing lanes keep their look and
  no backfill is needed. `Section` gains `colour: Option<u8>` (`#[serde(default)]`); every
  colour lookup goes through one function: `colour.unwrap_or(lane_colour_index(position_in_order))`.
- D2. Remove archives instead of deleting: `runs` and `suggestions` reference `sections(id)`
  NOT NULL, and an archive keeps their history. On archive the row's `name_key` is rewritten to
  `"{name_key}#archived:{id}"` so `ensure_section_on` can create a fresh lane with that name
  (resolves the `DEFERRED(M4)` note in `sections.rs`).
- D3. Items moved to the Inbox on remove keep their est/priority; their `section_id` becomes NULL
  and state `inbox` (satisfies the `(state = 'inbox') = (section_id IS NULL)` check). Done items
  keep `section_id` (history), which is allowed because the check is only on `inbox`.
- D4. All writes are single `BEGIN IMMEDIATE` transactions in the store; Rust owns validation and
  copy; Swift only draws and sends commands. No SQLite on the render thread (jobs as usual).
- D5. Rename/remove/reorder/colour are also exposed on the local API? **No** for this change:
  Settings is the surface asked for. (Ledger: revisit if MCP needs it.)
- D6. Reorder rewrites `position` for all live lanes to 0..n in one transaction (positions may
  have gaps today).

## Implementation plan

Tasks, tests first in each:

1. **Store** (`lestuds-store`): migration 0004; `Section.colour` read/write in
   `section_from_row` and inserts; `create_section(name) -> Section` (refuses duplicates with a
   typed error), `rename_section(id, name)`, `set_section_colour(id, Option<u8>)`,
   `move_section(id, Up|Down)`, `archive_section(id, now) -> ArchivedSection { moved: Vec<ItemId> }`.
   Tests in `crates/lestuds-store/tests/sections.rs`: duplicate/blank names, case-only rename,
   colour range, reorder at the ends, archive moves live items to the inbox, frees the name,
   clears focus, keeps done items, and `list_sections` hides archived lanes.
2. **Core/theme**: `Section.colour` in `lestuds-core` (fix all literals with `colour: None`);
   `controller.lane_colour_of_id` and every `lane_colour_index(position)` caller use the stored
   colour first. Theme test: a stored colour wins over position.
3. **Desktop service + app core**: `DesktopService` wrappers; commands
   `CreateLane { name }`, `RenameLane { section, name }`, `SetLaneColour { section, colour: Option<u8> }`,
   `MoveLane { section, direction }`, `RemoveLane { section }` (first arms, second confirms, like
   `DeleteItem`); text fields `FieldId::NewLaneSetting` and `FieldId::LaneName { section }`; jobs
   refresh sections afterwards; errors and confirmations as banners/notices.
   Settings view state: `lanes: Vec<LaneRow { id, name, colour, colour_name, count, focus,
   can_move_up, can_move_down, remove_label, editing: Option<TextValue> }>`, `colours: [{index, name}]`,
   `new_lane: TextValue` and labels. Tests in `tests/app_services.rs` through the command path.
4. **Swift**: Settings "Lanes" section in `SettingsView.swift`: rows with swatch menu, inline
   rename field, focus star, ↑/↓ `IconButton`s, Remove/Confirm `QuietChip`, New lane field.
   Model + command encoding; fixtures re-blessed; Swift tests for decoding and encoding.
5. **Gate**: fmt, clippy, workspace tests, `swift test`, fixtures current. PR, merge, install.

## SDD ledger

- 2026-12-07: Plan written (no approval pause, per AGENTS.md). D1–D6 above.
- 2026-12-07 (implementation rulings, where the plan was silent):
  - R1. Lane item counts: `Store::live_item_counts` (queued + reading, grouped by lane) is read in
    `background::collect`, so `Refresh` carries `lane_counts` and the render path does no SQLite.
    Snoozed items stay `queued`, so they count.
  - R2. The Remove confirm uses the same 300 ms anti-double-click guard as item delete. Any other
    command (including navigating away) disarms a pending removal; arming another lane moves the arm.
  - R3. Removing the lane the bench is filtered to resets the bench filter to all lanes before the
    write, so the bench never filters to a lane that no longer exists.
  - R4. Errors and confirmations use the Settings error/notice banners (`settings_ui`), not the
    controller banner: "A lane called X already exists.", "Added the lane X.", "Renamed the lane to
    X.", "Removed the lane X. N items went back to the Inbox."
  - R5. Blank names are ignored (Add: nothing happens; rename: the edit just ends). Renaming to the
    same exact name also just ends the edit. Duplicates are checked on the core thread first (cheap,
    immediate) and again by the store (race), both giving the same sentence.
  - R6. `CreateLane { name }` exists for API symmetry and tests; the Swift field's Return and the Add
    chip send `submit(newLaneSetting)`, which creates from Rust's own buffer.
  - R7. After create/rename/move/remove, the "Lane commands" rows are rebuilt from the lane list so
    they follow name and order. Unsaved command text in those rows is dropped by that rebuild
    (colour changes do not rebuild).
  - R8. `Section` serialises a new `colour` key, so `GET /api/v1/sections` gains `"colour": null|0..7`
    (additive); the API test's key set was updated. `StoreError::InvalidColour` maps to 400
    `invalid_colour`.
  - R9. Removed lanes are archived with `archived_at` set and the `name_key` suffixed
    `#archived:{id}`; `list_sections`/`get_section` already hid archived rows, so nothing else
    changed. Only queued/reading items return to the Inbox (done/archived items keep `section_id`).
  - R10. Swift reuses `NativeField` for the rename and new-lane fields; `NativeField` now takes focus
    when it appears already active (a rename starts by replacing the name text with the field).
