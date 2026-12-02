# M8 Task 2 report: Harbor theme and the Reading Room interface

## Result

Complete. Every screen renders from theme tokens in light and dark and follows the system appearance (read at window open, re-rendered on change). Gate green.

- `theme.rs` (pure, no I/O): both palettes, shadow layers e1/e2/e3/ep, focus ring, state fills, radii, spacing, type scale, appearance lookup, WCAG contrast. Tests: every listed text pair >= 4.5:1, the star glyph rule (light glyph 4.31:1, text colour 5.4:1), focus ring >= 3:1, shadow and state tables, bundled fonts are TrueType.
- `bench_layout.rs` (pure, unit tested): moment sentence, hero fit ("12 of your 15 min", "3 min to spare"), row coverage bars, "Other lanes" divider index, lane counts.
- `ui.rs`: the Harbor kit (panels, hero, overlay, pills, segments, nav tabs, key chips, banners, bars, fields, focus ring as shadow). No borders anywhere except the two permitted hairlines (palette input line; "Other lanes" caption row uses a caps label, no line).
- Screens restyled: top bar, capture strip, Bench (hero, Then list, lane tabs, moment sentence, segments), Inbox (+ lane picker popover), Review, Reader, Detail, Settings (+ pairing modal), palette with scrim. Behaviour, keys and handlers unchanged.

## Fonts

Newsreader and Instrument Sans from github.com/google/fonts (`ofl/newsreader`, `ofl/instrumentsans`), licence texts copied alongside (SIL OFL 1.1, no Reserved Font Name). Upstream ships only variable fonts, so static instances were cut with fontTools `instancer` (Newsreader 400/500/600 + italic 400/500 at opsz 16; Instrument Sans 400/500/600/700 at wdth 100) because GPUI 0.2.2 does not select variable-font weights. Verified in the running app that 400/500/600/700 and italic render distinct. `cargo deny` passed (it covers crates only). README has a "Bundled fonts" note.

## Deviations from the boards

- No letter spacing (GPUI 0.2.2 has none): caps tags and display tracking omitted.
- Dark inner highlight is a clipped 1 px top strip, as the tokens doc allows.
- Backdrop blur not available: scrim only.
- Icons: no SVG assets; search/settings use text glyphs (gear glyph) and a key chip.
- Bench: capture strip (URL field, Add, Extract, Refresh) sits under the bar instead of in it so existing actions stay; extra "All" and "Next lane" controls keep the `/` cycle reachable by pointer. Calendar line shows the moment label always (amber only when the calendar chose it) with a `1-4` key chip, because the board's `t` key is not bound on Bench. Footer lists the real keys.
- Inbox: single list with per-row "Triage -> Lane" buttons and the batch picker popover, not the board's two-column triage card (controller has no Keep/Delete/Estimate/Where actions).
- Settings: single scrolling stack of cards, no left section nav (no scroll-anchor behaviour exists). Reader typography shows S/M/L and Narrow/Medium/Wide segments; no XL, line-height or typeface rows (not configurable), no preview inset.
- Reader: the app bar keeps its nav tabs above the reader's own control row, so two rows instead of the board's single bar; inline code renders with backticks (the inline model is flattened to text), no code chips; no Offline chip, no section rail contents beyond what the snapshot exposes.
- Detail: board's notes textarea/cover author lines only where the item has data; page fields show placeholders when empty.
- Review has no board; Harbor tokens applied to its existing layout.
- Pairing modal could not be triggered natively (needs a live extension pairing request), so it is not in the smoke set.

## Drag region

The 52 px bar is marked `WindowControlArea::Drag`, but on this GPUI rev that is a no-op on macOS, which only drags from the native ~28 pt strip (ruling R4, accepted until a GPUI upgrade; the fix would need `unsafe`). The nav, search pill and gear stay clickable and the flexible gap between them zooms on double-click (`titlebar_double_click`). Native check: real mouse clicks at y=26 pt (inside the ~28 px native strip) hit the Review tab, so controls in the strip work. Controls cannot be moved fully out of the strip without making the bar taller than the board's, so they were left vertically centred.

## Smoke (native, temp LESTUDS_HOME in the session scratchpad, never Bryan's)

Seeded three lanes (Study, Read, Build) with one item of each medium (article extracted from a local page, paper, video, book, project) plus two inbox items. System appearance toggled light/dark through System Events with a frontmost check before every key/click, and restored to its original (light) afterwards. Screens, each in light and dark, in `smoke/`: bench, inbox, inbox-picker, review, settings, palette, detail, reader. Compared against the R3 boards and fixed: lost card content in Settings (flex shrink), uppercase medium tags, hero layout, lane tabs, stretched Detail back button, inbox row alignment.

Not captured: pairing modal (see above), focus-lane tint with a focused lane, the Detail page-field focus ring (book had no pages entered), narrow-window layouts.

## Verification

- `just gate`: green (fmt, clippy `-D warnings`, `cargo test --workspace --all-features`: 943 passed, 0 failed; desktop lib 31 incl. 16 theme + 7 layout, bin 8, desktop_loop 149 unmodified; deny: advisories/bans/licenses/sources ok; machete clean).
- `RUSTFLAGS='-D warnings' cargo check --workspace --all-targets --all-features`: clean.
