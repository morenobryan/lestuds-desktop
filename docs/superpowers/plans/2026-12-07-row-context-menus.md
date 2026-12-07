# Right-click a row's lane or kind to change it

Bryan: "I'd like to be able to set the lane or the kind to something else directly through the
list, by right-clicking the particular lane or kind". Today an item's lane changes only by filing
from the Inbox, and its kind (medium) can never change after capture.

## Design

- **Bench, Lane cell:** right-click opens a context menu listing every lane (current one checked,
  with its swatch where the native menu allows). Choosing another lane moves the item there.
  The bench re-ranks; the item keeps its state (queued/reading), estimate and progress.
- **Bench and Inbox, Kind cell:** right-click opens a menu of the five kinds (Article, Paper,
  Video, Book, Project; current checked). Choosing one changes the item's medium.
- A notice confirms ("Moved to Books", "Now a Video"). Undo is not offered (Ledger: revisit).
- Keyboard users are not covered by this change (Ledger: possible follow-up via the palette).

### Decisions

- D1. New store calls, each one `BEGIN IMMEDIATE` transaction:
  - `refile_item(id, section_id, now)`: only for `queued`/`reading` items and a live
    (non-archived) lane; same lane is a no-op; keeps priority; refuses inbox/done/archived items
    with typed errors. Inbox items are filed with the existing picker, not this.
  - `set_medium(id, medium, now)`: any non-deleted item. Switching **to** article/paper when the
    item has a URL and no extracted content queues an extract job (status `pending`); switching to
    video/book/project when extraction is pending or failed settles it as `manual` and cancels a
    live extract job; otherwise extraction status and content are left alone.
- D2. Commands `SetItemLane { id, section }` and `SetItemMedium { id, medium }`; work runs as a
  background job like other writes, then refreshes; errors surface as the usual banner.
- D3. View state: bench rows gain `section: Option<SectionId>`; `BenchView` and `InboxView` gain
  `kinds: [{ medium, label }]` (labels via `medium_label`); bench menus use the existing lane list
  (`bench.lanes`). Swift only draws `.contextMenu` on the two cells and sends commands.

## Tasks (tests first)

1. Store: `refile_item`, `set_medium` + tests (`crates/lestuds-store/tests/`).
2. Desktop: service wrappers, commands, jobs, notices, view state + tests through the command path.
3. Swift: model, command encoding, `.contextMenu` on Bench Lane/Kind and Inbox Kind cells,
   fixtures re-blessed, Swift tests.
4. Gate.

## SDD ledger

- 2026-12-07: Plan written; D1–D3.
- 2026-12-07 (implementation rulings, plan silent):
  - `set_medium` refuses a URL-less item becoming article/paper/video (`StoreError::MediumNeedsUrl`,
    the core `requires_url` invariant); `refile_item` refuses non-queued/reading items with
    `RefileNotAllowed(state)`. Both map to HTTP errors in `lestuds-api` (`refile_not_allowed` 409,
    `medium_needs_url` 400). No HTTP endpoints added.
  - Extract queueing on a switch to article/paper only when the item has a URL, no `item_content`
    row, and no live extract job; a `manual`/`failed` status becomes `pending`. Settling for
    video/book/project deletes live (non-dead) extract jobs; dead rows are kept.
  - Desktop: `SetItemLane`/`SetItemMedium` accept bench rows and inbox rows (unknown ids inert);
    the store's refusal for an inbox item shows as a notice, not a banner error. The success
    notice is transient ("Moved to Books", "Now a Video"/"Now an Article"); a switch to
    article/paper also kicks an extract pass. Job label `Retag` retires a pending undo.
  - View state: bench rows gain `section` (lane id string); `BenchView.kinds` and
    `InboxView.kinds` reuse `CaptureMediumOption` (shared `kind_options()` with the capture strip).
  - Known wart: a kind change can make a row disappear from the bench when the current place
    hides that kind (for example Book at the Desk); the notice still confirms.
