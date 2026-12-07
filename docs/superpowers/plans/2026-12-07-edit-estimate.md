# Edit an item's estimate

Bryan: "I'd like to have the ability to edit an estimate". Today an estimate comes from
extraction, the Add sheet's Length, the CLI/API/MCP, and can't be changed in the app.

## Design

- **Lists:** right-click the Length cell (Bench and Inbox; wherever the row shows its length)
  for a menu: 15 min, 30 min, 45 min, 1 h, 2 h (current one checked if it matches),
  **Edit estimate…**, and **Clear estimate** (only when one is set).
- **Edit estimate…** opens a small centred sheet (Rust-owned, like the Add sheet): one field
  prefilled with the current estimate, accepting `90`, `90m`, `1h`, `1h30`, `1h 30m`, `1:30`;
  Return saves, Escape cancels; an invalid entry shows "Use minutes, like 45 or 1h30." and keeps
  the sheet open.
- **Item screen (detail, non-article kinds):** an Estimate field editable like Page/Total pages
  (`DetailFieldId::Estimate`), same parser.
- A notice confirms ("Estimate set to 1 h 30 min" / "Estimate cleared"). The bench re-ranks.

## Decisions

- D1. Writes go through `Store::update_metadata` (`est_minutes: Some(Some(n))` / `Some(None)`),
  as a background job + refresh; minutes must be 1..=10_000 (store/API already require > 0).
- D2. A user-set estimate is preserved by later re-extractions (store rule from #39: re-extraction
  only replaces `est_minutes` when it equals `total_minutes`). If the user sets the estimate to
  exactly the extracted `total_minutes`, that is indistinguishable and fine.
- D3. The duration parser is a pure function in `lestuds-core` with unit tests, shared by the
  sheet and the detail field; the label formatter reuses the existing duration label.

## Tasks (tests first)
1. Core parser + tests.
2. Desktop: commands `SetItemEstimate { id, minutes: Option<u32> }`, `OpenEstimate { id }`,
   `CloseEstimate`, `SubmitEstimate`, `FieldId::Estimate`, `DetailFieldId::Estimate`; job;
   view state (`EstimateSheet`, presets on rows/views); tests through the command path.
3. Swift: Length-cell context menus, estimate sheet overlay, detail field; fixtures; tests.
4. Gate.

## SDD ledger
- 2026-12-07: Plan written; D1–D3.
- 2026-12-07: Task 1 done: `lestuds_core::parse_duration_minutes` (`90`, `90m`, `1h`, `1h30`,
  `1h 30m`, `1:30`, `1.5h`; 1..=10_000, else `None`) plus `MAX_ESTIMATE_MINUTES`.
- Rulings where the plan was silent:
  - R1. Bench has no plain Length cell; its estimate is the first ("Fits") column, `BoardRow.fits`.
    The context menu is attached to that cell (`BoardRow.est_minutes` carries the checkmark).
    Inbox attaches it to `Text(row.length)`.
  - R2. Labels reuse `duration_label`, so presets read "15 min, 30 min, 45 min, 60 min, 2 h" and the
    notice reads "Estimate set to 90 min" (the existing formatter stays in minutes under two
    hours). This supersedes the plan's "1 h" and "1 h 30 min" examples (D3 wins).
  - R3. The sheet and detail field prefill with a compact round-trippable text (`45m`, `2h`,
    `1h 30m`), not the display label. An empty Inbox/bench estimate opens an empty field.
  - R4. In the sheet an empty or unreadable entry shows "Use minutes, like 45 or 1h30." (clearing is
    its own menu item). In the detail field an empty entry clears the estimate; unreadable shows
    the same sentence as the field error.
  - R5. Menu and sheet writes use `JobLabel::Estimate` through `DesktopService::set_estimate`
    (reads the item, skips a no-op, then `Store::update_metadata`); a no-op shows no notice.
    Preset minutes outside 1..=10_000 send nothing and show the sentence as a notice.
  - R6. The sheet owns the keys like the Add sheet (Escape closes, plain Return saves, other keys
    inert); it opens only from a bench or inbox row and not over the Add sheet.
  - R7. Detail: Estimate is the last field of every non-article card (`e` key edits it). While it is
    the active field the card's Save reads "Save" even on a Book card.
  - R8. Not exercised in a live window: right-click menus and sheet focus are SwiftUI behaviour,
    covered only by decoding and command-encoding tests.
