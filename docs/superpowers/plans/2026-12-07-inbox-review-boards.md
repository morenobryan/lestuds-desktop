# Inbox and Review as boards — follow-up to the Departure Board

Follows `2026-12-06-departure-board.md` (merged in #26). Direction contract:
`.impeccable/surfaces/apps-macos.md`. The Bench (`apps/macos/Sources/LestudsKit/Screens/BenchView.swift`,
`crates/lestuds-desktop/src/app/view/bench.rs`) is the reference implementation: reuse its
board pieces (column heads, ruled rows, chips, key-only action chips at narrow widths, pinned
footer `HintLine(pinned:)`, column tiers) rather than inventing new ones. Extract shared Swift
board components into `Kit.swift` (or a new `Board.swift`) where the Bench and these screens
would otherwise duplicate code, and move the Bench onto them.

Rules unchanged: every string and show/hide decision from Rust, keys shown only if they exist,
tests first, strict clippy, re-bless fixtures, throwaway home on port 8799 only.

## Shared

- Headings "Inbox" and "Review" use the Bench's board type (`Ty.board`, sans 600 32/38), left,
  with a muted count line beside or under them from Rust ("3 to file", "2 to review").
- No panels or cards: full-width ruled tables like the Bench, header row in column caps.
- Selected row: the selected fill (no amber; the lamp belongs to the Bench's boarding row).
- Footer: the pinned HintLine (top rule, bold keys, "? All shortcuts" trailing), as on the Bench.
- Amber stays off these screens except the focus-lane star.

## Inbox ("arrivals")

Columns: checkbox · Title (URL as muted sub-line, middle-truncated; status line under it, in
danger text when extraction failed) · Kind · Length (estimate, tabular, "—" when unknown) ·
Action (trailing). Drop Kind, then Length, at narrow widths as on the Bench.
- Checkbox: square 18 pt, 1.5 pt outline in muted ink; checked = filled text-colour square with
  a ground-colour check. Not accent blue.
- Action cell: on the selected row, inline chips with keys — `t file to lane` (opens the same
  lane menu the "File to…" control opens today), and for failed rows `retry`/`open link` if
  those have keys (check KeyMap; if they have no key, show them as plain quiet chips without a
  key). Delete keeps its two-step confirm control (`DeleteControlView`) in the action cell of
  the selected row, `⌫ delete`. Hovered unselected rows show only the File chip. Key-only chips
  below the widest tier.
- Batch bar (when items are checked): a ruled strip above the table: "3 selected" + `↵ file`
  + `clear` chips, from Rust.
- Lane picker overlay: restyle with board tokens only.
- Empty: one muted line in the board area.

Rust: `InboxRow` gains `kind: String` ("Article") and `length: String` ("12 min"/"—"),
`failed: bool`; `InboxView` gains `columns` and `count_line`. Drop fields nothing draws.

## Review ("proposals")

Top: heading + count line; tabs (Suggestions / Verdicts) as the Bench's segment track; lane
filter as the Bench's quiet lane-chip line; trigger row (caption + Find new items / Check for
outdated as quiet chips) and its explanation line; banners and the run banner keep their
behaviour, restyled flat (ruled box, no shadow).
Columns: Title (body as a muted sub-line, wrapping to 2 lines max; links as `open` chips on the
sub-line) · Lane · Kind · Length · From (source command/lane name) · Decision (trailing).
- Split the current combined `meta` string ("Systems · Article · 18 min · from parity-home")
  into separate Rust fields `lane`, `kind`, `length`, `from`.
- Decision cell: unselected rows show quiet `Reject` / `Accept` text chips; the selected row shows
  `r reject` (quiet) and `a accept` (filled in text colour on ground — the one filled chip),
  key-only below the widest tier. The confirm line (danger text) shows under the title on
  the selected row when present.
- Verdict rows use the same table; their accept/reject labels already come from Rust.
- Empty: one muted line.

## Verification

`just fmt clippy`, crate tests (lestuds-cli's port-8765 failures are pre-existing), `just swift`,
swift_generated. Screenshots on the throwaway home (dark + light via
`-NSRequiresAquaSystemAppearance YES`) of Inbox (selected, batch, failed row) and Review
(suggestions + verdicts), at ~1300 and ~900 pt widths.

## SDD ledger

- 2026-12-07: Bryan approved the follow-up ("yes go ahead").
