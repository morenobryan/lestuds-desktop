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
