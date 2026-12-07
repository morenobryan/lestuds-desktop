# Colour: line colours and departure signals

Bryan: "add a bit of color to the app, it looks a bit too bland with the grey". Direction contract
(`.impeccable/surfaces/apps-macos.md`) keeps amber as the one lamp. Colour is added only where it
carries meaning, in the board's own vocabulary:

## 1. Line colours for lanes (the main move)

On a departure board every route has a line colour. Lanes are Lestuds' routes. Each lane gets a
line colour from a fixed set of eight muted hues, assigned in lane order (the controller's
`sections()` order; index mod 8), computed in Rust and sent as a token name/index in view state.
No amber/yellow (lamp), no pure red (danger), no green (signal).

Light (on #F4F4F2 and white): teal #23827D, cobalt #3A5FB0, plum #84489A, brick #A9512F,
olive #6C7A26, steel #3F6F8F, rose #A8456B, indigo #5450B0.
Dark (on #111214 / raised): teal #5FC2BB, cobalt #7F9CF0, plum #C08AD6, brick #E08A6A,
olive #B4C26A, steel #86B3D3, rose #E58AAE, indigo #9C98F0.
Check every value: ≥3:1 against ground/raised/selected/boarding as a graphic, and ≥4.5:1 if it is
ever used as text (prefer not; names stay in normal ink). Adjust values to pass; add the
contrast tests in theme.rs; regenerate Theme.swift.

Where it shows (always next to the lane's name — colour is never the only cue):
- Bench Lane column: a 10 pt square swatch (radius 2) before the lane name.
- Bench lane chips: the swatch before each name; the chosen chip keeps its outline.
- The boarding row's lamp strip stays amber. Do not tint rows.
- Review Lane column, Detail rail Lane value, Reader "On the Bench" line, search results' lane
  in the meta line, Settings lane-focus rows, Inbox lane picker rows and the "File to…" menu
  items (if a swatch can be drawn there; native menus may not allow it — skip if not).
- Focus lane star stays amber.

## 2. Departure signals

- `FITS` chip: signal green text and border (light ≈ #2E7D4A, dark ≈ #6FCF8E; ≥4.5:1 as text on
  every surface it sits on, including selected fill). Departure-board "on time".
- `NOW`: amber (unchanged). `LATER`: neutral (unchanged).
- Success notes (Review "Suggestion accepted") already use success; align success token with the
  signal green if close.

## 3. Warmer paper (small)

Light ground gets a faint warm tint so it reads as paper, not grey: ground ≈ #F5F3EE, raised
#FFFFFF, hairlines warmed to match (≈ #DEDAD1). Dark stays as is. Re-check all contrast tests.

Rules: strings from Rust, tests first (lane colour index derivation, contrast), strict clippy,
re-bless fixtures, throwaway home on 8799 only.

## SDD ledger

- Ruling C1: a lane's line colour follows its position in the controller's `sections()` order
  (index mod 8), not its id. Archiving or reordering a lane therefore recolours the lanes after
  it, and lanes 0 and 8 share a colour. Accepted: the lane name always sits beside the swatch,
  so colour is never the only cue.
- Ruling C2: wherever a section id exists (bench rows, review suggestions and verdicts, detail,
  search rows, reader, settings) the colour is looked up by id, so a stale or renamed display
  name cannot change it.
- Ruling C3: light `success` / signal green is #1F7340 (the spec's #2E7D4A is 4.02:1 on the warm
  selected fill); dark is #6FCF8E. The Fits chip uses the `success` token.
- Ruling C4: native "File to..." menu items carry a non-template swatch image; checked by hand,
  they render in colour.
