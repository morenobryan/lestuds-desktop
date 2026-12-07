# Reader, Detail, Settings and overlays in the board world

Third and last part of the Departure Board redesign (after #26 Bench, #27 Inbox/Review).
Direction contract: `.impeccable/surfaces/apps-macos.md`. Reference implementation:
`apps/macos/Sources/LestudsKit/Screens/Board.swift`, `BenchView.swift`, `InboxView.swift`,
`ReviewView.swift`. Reuse Board components; extend `Board.swift` rather than duplicate.

Rules unchanged: all strings and show/hide from Rust (`CopyGuardTests`), never show an unbound
key, tests first for new Rust derivations, strict clippy, re-bless fixtures, throwaway home on
port 8799 only, never install.

## Principles for these screens

- No cards, no shadows on content. Ruled sections, column caps for section heads (`Ty.column`),
  sans `Ty.board` for screen headings, tabular figures for numbers.
- Amber only for the Bench's boarding lamp and the focus-lane star. Nowhere here.
- "A calm study": the Reader is where the study is calmest. Its reading text stays Newsreader
  at the user's size/width settings; everything around it recedes.

## Reader (`ReaderView.swift`, `ReaderBlocks.swift`, `app/view/reader.rs`)

- Drop the white sheet card: the article sits directly on the ground, same measure as today
  (reader width settings unchanged), so dark mode reads as a dark page, light mode as paper.
- Top bar: back (`← Bench`), Text S/M/L and Width N/M/W as the board's segment tracks with
  their key captions above them like the Bench's controls (`−/+ text`, `[/] width` — check the
  real keys), and Mark done / Delete… as board action chips with keys (`x mark done`,
  `⌫ delete…`, keeping the two-step confirm with words). Bottom rule under the bar.
- Article header: kind · length · read% as one muted sans line (not blue caps), title stays
  Newsreader display, byline Newsreader regular.
- Side columns (wide windows): "On the Bench" and "Keys" become ruled caps sections; the keys
  list uses the bold-key/regular-action hint style; progress shown as a thin rule-coloured
  progress line with tabular percentage. Hidden below the existing breakpoint as today.
- Pinned footer `HintLine(pinned:)` only if the side Keys column is hidden (narrow), so keys
  stay visible at every width; never both.
- End-of-article block: ruled, sans, with its action as a board chip.
- Placeholder/extracting/failed states keep their messages, restyled.

## Detail (`DetailView.swift`, `app/view/detail.rs`)

- Same top bar pattern as Reader (back, actions as keyed chips).
- Heading in `Ty.board` sans (titles of books/papers/projects), muted kind · length line.
- Fields (position hint, pages, notes, etc.) become a two-column ruled definition table:
  caps label column (fixed width) and value column; editable fields keep their native editing
  behaviour, drawn as underlined/ruled inputs, not filled boxes.
- The side rail becomes a ruled column like the Reader's side columns. Cards → ruled sections.

## Settings (`SettingsView.swift`, `app/view/settings.rs`)

- Heading in `Ty.board`; sections (cards today) become ruled sections with caps heads.
- Each setting is a ruled row: label (and muted description) left, control right. Segments use
  the board track; toggles stay native switches tinted with the text colour, not blue.
- Token display, command editors, backup card: monospace only for the token/commands
  themselves (that's data), board chips for their actions.
- Panels/tabs if present: board segment track.

## Overlays

- Search palette (`PaletteView.swift`), shortcuts sheet (`ShortcutsView.swift`), pairing
  prompt (`PairingView.swift`), lane picker: one `BoardPopover`-style surface (ruled outline,
  the existing e3 shadow, radius lg), result rows as ruled rows with the selected fill, group
  heads in column caps, key hints bold-key/regular-action. No blue accents anywhere.

## Verification

`just fmt clippy deny`, `cargo test --workspace` (only the pre-existing `lestuds-cli`
port-8765 failures allowed), `just swift`, swift_generated. Screenshots (dark ~1300 and ~900,
light ~1300) of: Reader (wide with side columns, narrow), Detail for a project or book,
Settings (top and a command editor), palette open with results, shortcuts sheet.

## SDD ledger

- 2026-12-07: Bryan approved converting the remaining screens ("yes please").
