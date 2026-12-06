# The Departure Board — redesign plan

Chosen 2026-12-06 from the Impeccable redesign round (`.impeccable/mocks/decision/model-pick.html`).
Direction contract: `.impeccable/surfaces/apps-macos.md`. Product truth: `PRODUCT.md`.

## Goal

Replace the Harbor look and the hero-plus-list Bench with a departure board: one ruled table
of items for the current moment, the one that fits now "boarding" under a single amber lamp.
Calm, not rush-hour: motion is almost still, rows settle and never flap.

Keep (brand commitments): keyboard-first with visible hints (keys bold, actions regular), the
lamp-and-books icon, the moment sentence as the Bench headline. Every string and every
show/hide decision still comes from Rust (`CopyGuardTests`).

## Scope of this PR

1. **World (tokens).** `crates/lestuds-desktop/src/theme.rs` gets the Departure Board palette
   for both appearances; regenerate `apps/macos/Sources/LestudsKit/Theme.swift`
   (`LESTUDS_BLESS=1 cargo test -p lestuds-desktop --test swift_generated`). All screens pick
   the new world up through the palette; only the Bench and chrome change layout here.
2. **Bench model.** Hero + "Then" list become one board of rows (Rust `BenchView`).
3. **Bench view.** SwiftUI board table matching the sketch.
4. **Chrome.** Title bar tabs/search and the pinned footer in the board's language.

Inbox, Review, Detail, Reader and Settings keep their layouts (re-skinned by tokens only).
Turning Inbox and Review into boards is the follow-up PR.

## 1. Tokens

Dark (the board, from the sketch):
- ground `#111214`; card/l1 `#17181B`; raised `#1D1E22` (the boarding row's fill `--raise`
  `#191a1d` may sit here); overlay `#232529`; inset0 `#0C0D0E`; inset1 `#232529` (segment
  tracks); hairline/rule `#2A2C30`; hairlineGround `#2A2C30`.
- text `#F4F4F2`; muted ≥4.5:1 on every surface it sits on (sketch `#8b8d90` is the floor;
  the sketch's `#6d6f73` dim rows FAIL contrast and must not ship); secondary column ink
  `#C9CACC`.
- lamp/star `#F2A900` (amber, used only for the boarding row's lamp, the Now chip fill, the
  focus-lane star); starText `#F2A900`; text on amber `#111214`.
- danger/signal red `#B0413E` as a fill with `#F4F4F2` text; as text on the ground it must
  pass 4.5:1, so add a lighter danger text value if needed (e.g. `#E07A76`).
- accent: no blue world any more. Accent becomes the off-white/neutral for links and quiet
  buttons, or a restrained amber-text; decide by contrast and keep amber scarce: the lamp
  must stay the only warm light on the board. Medium colours become a quiet desaturated set
  (they now appear only in the Kind column as text, never as large fills).
- selected `#232529`; focusTint (focus lane tab) a faint amber `#2A2416`.
Light (the printed timetable): ground `#F4F4F2`, card `#FFFFFF`, rule `#D9D9D4`, text
`#111214`, muted ≥4.5:1 (≈`#5E6064`), lamp `#C98A00` for the bar and chip fill with
`#111214` text on it, starText ≥4.5:1 on ground (≈`#8A5A00`), boarding row fill `#FFF7E0`.
Shadows: much flatter than Harbor (the board is ruled, not floating): e1 near none, keep e2/e3
for overlays (palette, sheets). Radii: xs 4, sm 6, md 7, lg 8, xl 8, xl2 12.
Type: keep the bundled faces (no new font downloads): Instrument Sans for the whole board,
Newsreader only for Reader body and article titles in Reader/Detail. Column heads: Instrument
Sans 700, 12 pt, caps, tracking 0.14 em. All times/estimates use tabular figures
(`.monospacedDigit()` on the SwiftUI text). Translation named: the sketch's Barlow Condensed
heads and Public Sans become Instrument Sans caps and Instrument Sans.

Update `theme.rs` tests: `the_board_figures_reproduce` gets the new figures; every contrast
rule (text ≥4.5 on each surface, focus ring ≥3, star glyph rule) must still pass; adjust a
rule only where the new world removes the concept (say why in the test).

## 2. Bench model (Rust, `app/view/bench.rs`)

Replace `hero: Option<BenchHero>` + `rows` + `then_label` + `up_next_label` with:

```rust
pub struct BoardColumns { fits, title, lane, kind, place, status: String } // "Fits", "Title", ...
pub enum BoardStatus { Now, Fits, Later }               // serde camelCase
pub struct BoardRow {
    id, title: String,
    sub: Option<String>,        // boarding row only: "Fits your 15 min exactly" / "3 min to spare"
                                // / "12 of 25 min fit"; plus extraction ("extracting · 35%")
    fits: String,               // "15 min", "10 h", "—" (duration_label)
    lane: String,               // lane name or "—"; focus lane gets a separate flag
    in_focus: bool,
    kind: String,               // "Article", "Paper", ...
    medium: Medium,
    place: String,              // the places the medium fits per PlacePolicy: "Desk · Phone · Bed"
    status: BoardStatus,        // row 0 = Now; else Fits when est <= budget or budget open; else Later
    status_label: String,       // "Now" / "Fits" / "Later"
    progress_label: Option<String>, // "40%" when reading/progress > 0
    boarding: bool,             // row 0
    selected: bool,
    open_label: String,         // "Open in Reader" for articles on the boarding row, else "Open"
    can_reorder: bool,
}
```

`BenchView` keeps: sentence lead/place, moment label/source/key, minutes/place segments, the
lane filter data (lanes, all, next lane, focus), guide, footer + footer action, done/snooze
labels, move labels, hints, empty message, other-lanes label + `other_lanes_before` (now an
index into `board`). Add `columns: BoardColumns`, `board: Vec<BoardRow>`, and key captions for
the two control groups: `minutes_key: "1–4"`, `minutes_caption: "time"`, `place_keys:
["d","p","b"]` (check the real keys in `keys.rs`/KeyMap and use those), `place_caption:
"place"`. Remove fields nothing draws any more (hero fit bar, coverage bar & help, `reading`,
medium caps) and any helpers left unused (clippy will tell you).

Footer hints: add `⌫ delete`, `1–4 time`, place keys, `i Inbox` only if those keys really
exist; the sketch shows them. Never invent a key.

Re-bless the ViewState fixtures (`LESTUDS_BLESS=1 cargo test -p lestuds-desktop`) and update
Swift decoding fixtures/tests to the new shape. Tests first for: status derivation (Now/Fits/
Later at budget 15 with estimates 12, 15, 25, unknown, and budget open), place column text per
medium, the boarding sub-line cases, `other_lanes_before` index.

## 3. Bench view (SwiftUI, `Screens/BenchView.swift`)

Match the sketch's arrangement (1440×900 thumbnail; the app is usually ~980–1280 wide):
- Head row: moment sentence (Instrument Sans 600, 32/38, tracking −0.015 em; at narrow/short
  widths 26/32), place word no longer italic serif; moment caption below it (calendar tint
  stays). Right side: two labelled control groups, caption above each track: **1–4** time,
  **d**/**p**/**b** place (keys bold, words regular). Lane filter: a quiet third group or a
  single line under the head — compact, never a row of big tabs. Next lane / focus lane keep
  their buttons and keys.
- Guide note: plain muted line with "Got it", no tinted box.
- Board: full-width ruled table, rule above the header and under every row; header 36 pt in
  caps; rows 64 pt, boarding row 76 pt. Fixed columns: Fits 110, Title flexible (truncate
  tail, sub-line under it), Lane 140, Kind 130, Place 130, Status 340 trailing. Below ~1100 pt
  width drop Place, then Kind (ViewThatFits or width thresholds; never clip a column).
- Boarding row: raised fill, 6 pt amber lamp strip at the row's leading edge (square, full row
  height — it is a lamp, not a rounded-box side bar), Now chip (amber fill, dark text, caps),
  then inline quiet action chips `↵ open` `x mark done` `s snooze` (key bold, action regular,
  28 pt tall, 1 pt border). Fits column 18 pt 600 tabular; title 16 pt 500.
- Other rows: Fits chip (outlined, light text) or Later chip (outlined, muted) — Later rows dim
  to muted ink (still ≥4.5:1). Progress percentage before the chip when present.
- Selection (↑/↓): the selected row gets the selected fill and its own inline actions in the
  Status cell (replacing the chip), plus move up/down when reorderable. The lamp never moves
  off the boarding row. Click selects; double-click or ↵ opens.
- "Other lanes" divider: a caps caption row inside the table, ruled.
- Empty moment: one muted line inside the board area, no panel.
- Footer pinned: top rule, hints (bold keys), "? all shortcuts" trailing; the counts line and
  "Show on …" action stay.
- Motion: when the moment changes, rows cross-fade/settle (opacity + 4 pt offset, ease-out
  ~180 ms); respect Reduce Motion (no offset). No flip-flap.
- Accessibility identifiers: keep `screen-bench`, `bench-row`, `open`, `done`, `snooze`,
  `move-up`, `move-down`, `minutes-*`, `place-*`, `lane-*`, `bench-guide*`; rename
  `bench-hero` → the boarding row is `bench-row` with identifier `bench-boarding`.
- Delete the now-dead Swift helpers (`HeroBackground`, `LaneTabFace` if unused, `BenchEntry`
  if replaced) only if nothing else uses them.

## 4. Chrome

Title bar: tabs as 30 pt rounded-7 pills, selected fill `overlay`, counts muted regular; search
field 280×30 with 1 pt border and `⌘K` bold on the right; bottom rule. Shared footer HintLine
(Kit.swift) gets the top rule and 13 pt muted with bold off-white keys (already bold).
Shortcut sheet, palette and pairing overlays only re-skin through tokens.

## Verification

- `just check` green (fmt, clippy -D warnings, tests, deny, swift build+test, swift_generated).
- Visual: throwaway home `scripts/parity-home.sh <dir> 8799` (NEVER the real home/port 8765),
  `scripts/bundle.sh dev --install` or `LESTUDS_HOME=<dir> just app`; screenshots of the Bench
  in dark and light at 980×720 and ~1440×900, boarding + selected + Later + empty + guide
  states, compared with the sketch.
- Opus final review before merge (AGENTS.md).

## SDD ledger

- 2026-12-06: Direction picked by Bryan on the decision page (model-pick).
- 2026-12-06: No new fonts; Instrument Sans replaces Public Sans/Barlow Condensed (bundled,
  avoids downloads). Moment sentence moves to sans per the sketch.
- 2026-12-06: Sketch's dim-row grey `#6d6f73` fails 4.5:1; muted floor applies instead.
- 2026-12-06: Inbox/Review board layouts deferred to the follow-up PR.
