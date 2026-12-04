# M9 parity pass report

Both apps driven live on a throwaway home (port 8840), dark (system) at 980x720; Swift light spot-checked. Shots in scratchpad `parity/shots/` (`gpui-*.png`, `swift-*.png`). Commits: dd78fc0, plus the port-field commit. Swift: 102 tests pass; no Rust changes.

## Fixed (real deltas)
| Screen | Element | GPUI | SwiftUI before | Fix |
|---|---|---|---|---|
| Bench | hero title-to-controls gap | 12 gap + 22 mt | 22 total | padding 22 |
| Bench | hero controls alignment | top-aligned (primary taller) | centred | HStack .top |
| Bench | selected row wrap gap | 12 | 8 | spacing 12 |
| Bench | hint line | justify_center | left | Wrap `centered` (also Inbox, Reader, Review hints) |
| Inbox | triage buttons | full labels | "Syst..." truncated | fixedSize + priority |
| Inbox, Settings | column width | 1040 border-box | 1120 | 1040 |
| Palette | list-to-footer space | 8 pt messages block always laid out | missing | always rendered |
| Detail/Bench/Inbox/Palette/Review/Reader | wrapped titles | no break after hyphen | broke "Local-/first" | word joiner after hyphen |
| Detail | field card bottom | extra 12 pt (empty Save element) | none | clear 0-height child |
| Reader | headings | bold | regular (run font overrode) | bold passed to runs + test |
| Settings | port box | text-width box | 88 pt fixed box | fits text |
| Settings | port edit caret | after text | select-all | caret to end |

Counts: Bench 4, Inbox 2, Palette 1, Detail 2 (card gap, title wrap), Reader 1, Settings 3 (width, port box, caret), Review 0 (title wrap only).

## Deliberate / spec-allowed
- Tracking, line heights, glyph baseline within the line box (headings and display titles sit 8-11 pt lower in Swift; wrap differs for display title because of tracking), caps tracking, inner highlight and shadow spread.
- "Other lanes" 1 px hairline: Swift draws it (spec allows), GPUI draws none.
- Palette caret: GPUI draws an accent block, Swift uses the native caret.
- Native traffic lights (20 pt pitch) vs GPUI custom (23 pt).
- Reader inline styling (links, emphasis, lists): R12 intends the richer rendering; GPUI flattens to text.
- Detail: GPUI highlights no nav tab on Detail; Swift likewise.

## Interactions checked live
Swift: f focus toggle, j/k, 1-4 minutes, i inbox, space select, t lane picker, Esc order (picker, batch, screen), reader open via palette, wheel and space scroll, position restored on reopen (progress 40% persisted), S/M/L persisted, palette open/type/Down/Enter/Esc, video detail, Review tab, Settings via Cmd-comma, port Edit (focus, digit filtering "ab5"->5, Esc cancels edit and stays), pairing modal (POST then Deny returns "denied"), title "Lestuds", Cmd-Q about 0.5 s. GPUI: same bench, inbox, palette, detail, review, settings flows.

## Gaps not reached
- GPUI reader does not scroll under synthetic wheel/space/page keys, so reader scroll, restore and the 35% partial were compared only in Swift; side columns (>=1000 wide) not checked.
- GPUI pairing modal did not appear (window inactive); Allow not exercised in either app.
- Settings lower cards (Reader, Focus, Backup, Commands, section command edit, token rotate), Review verdicts tab and Accept arming, book/project detail (page/total Tab, notes), banners, full-screen, resize traffic-light position, drag/zoom: not driven. Window height was clamped to 1143 pt so the tall comparison stopped at Calendar.
- Swift Detail empty-save gap and port box were verified in screenshots only for the port box.
- Deferred items not revisited: LaneTab pressed fill, Inbox row pressed fill, placeholder while focused, reader scroll reset on in-place switch.

# Pass 2

Driven live on a throwaway home (port 8840), dark, 980x720 unless noted, with the strict click helper (`scratchpad/parity/in`: window frame read per click by PID, offsets only, refuses outside the frame inset by 4 pt, frontmost check with 5 x 2 s waits). Shots: `scratchpad/parity/shots/s2-*.png` (`s2-g-*` GPUI, `s2-s-*` and `s2-*` SwiftUI). Swift: 102 tests pass; Rust tests, fmt and clippy unchanged and green.

## Fixed in pass 2
| Item | GPUI | SwiftUI before | Fix (commit) |
|---|---|---|---|
| Entering full screen | works | app crashed (SIGSEGV, stack overflow: traffic-light placement re-entered itself from the title-bar frame observer) | re-entrancy guard, skip in full screen, write only changed frames (6f2387f) |
| Settings banners (warning, error, notice) | px 12 / py 8, 14 regular | 14/10, 13 medium | `Banner(settings:)` (0fc4efb) |
| Backup "Back up now" | full-width button | auto width, left | `PillButton(fill:)` (0fc4efb) |
| Section command fields | long argv wraps | clipped on one line | vertical-axis field, wraps (0fc4efb) |
| Detail "Save pages" / "Save" | full-width | auto width, left | fill (this pass, Detail commit) |

Counts: Settings 3, Detail 1, Window 1 (crash).

## Settings lower cards, commands, token, port
| Element | GPUI | SwiftUI | Verdict |
|---|---|---|---|
| Reader card (S/M/L, Narrow/Medium/Wide) | s2-g-set-b | s2-set-a | match |
| Section focus rows | rows with Focus | same | match |
| Backup card | full-width button | was auto width | fixed |
| Section commands: edit and save (Design Audit "echo") | saves, green "Audit command saved for Design." | same text and colour, config.json updated | match |
| Long command display | wraps, 22 pt line pitch, breaks at "/a4c9..." | wraps, 18 pt pitch (native field ignores lineSpacing), breaks after "a4c9b3d1-" | deliberate (native text field) |
| Rotate token: request then Cancel; request then confirm (throwaway home) | confirm bar; token changed | confirm bar; token plAU to 2pSA | match |
| Rotate confirm copy when API not serving | "Rotate this process's token? ..." (from Rust view state) | same (Rust state) | match (GPUI only checked) |
| Port Edit then Esc | first Esc cancels the edit and stays, second returns to Bench | same | match |
| Esc with rotate confirm open | leaves Settings, confirm stays armed | not driven (same Rust key routing) | gap, low risk |

## Review verdicts
| Element | GPUI | SwiftUI | Verdict |
|---|---|---|---|
| Verdicts tab | tab (1), card with Accept / Dismiss | same | match |
| Accept arms delete | banner "Press d or click Confirm delete again to confirm.", red line, "Confirm delete" | same | match |
| Confirm | "Verdict applied" banner, "Verdicts (0)" empty state | same | match |

## Detail: book and project
| Element | GPUI | SwiftUI | Verdict |
|---|---|---|---|
| Book: Page then Tab to Total pages | Tab moves focus, "200" with block caret | Tab moves, native caret | match (caret deliberate) |
| Save pages after typing | appears only when dirty, full width | appears only when dirty, was auto width | fixed |
| Saved | not clicked in GPUI | 25% read, total 200 pages, left column Progress 25% | Swift verified |
| Project notes | "Notes" card, typed text, full-width Save | same, Save was auto width | fixed |

## Banners
| Element | GPUI | SwiftUI | Verdict |
|---|---|---|---|
| Global "API unavailable (port in use)" (port held by a python listener) | 40..1920 x 104..180 box | same box, text 1 px higher | match |
| Settings "This app is not serving the API..." | 120 px tall, wraps after "separately" | was 112 px, bold, wrapped after "running"; now matches | fixed |
| Review "Verdict applied" / "Press d..." | in column, 80..1880 | same | match |

## Pairing
| Element | GPUI | SwiftUI | Verdict |
|---|---|---|---|
| Allow | not reachable: modal did not appear (window key but GPUI polls pairing only when the API serves; in the Allow attempt GPUI was started with the port free but the modal never rendered in the captures) | POST then click Allow: poll returns "approved" with a token; config.json paired_origins gains the origin | Swift verified, GPUI gap |

## Window
| Element | GPUI | SwiftUI | Verdict |
|---|---|---|---|
| Title | "Lestuds" | "Lestuds" | match |
| Traffic lights after resize | custom, first light centre (21,26) | native, centre (21,25.5), unchanged at 980x1400 | match (pitch 20 vs 23 deliberate) |
| Full screen | works, inset ~16 | crashed, now works, same inset | fixed |
| Double-click bar | zooms to 3008x1144 | same | match |
| Drag on the bar | synthetic drag ends with the window at 2003x1142 (macOS snap) | identical result | match (move distance not measurable) |
| Quit via Cmd-Q | not measured (GPUI ignored Cmd-Q posted to its PID; stopped with SIGTERM) | 0.33 to 0.36 s including a 0.25 s helper pad, so about 0.1 s, 6 runs | OK, no cause to chase |

## Reader side columns (1180x760)
| Element | GPUI | SwiftUI | Verdict |
|---|---|---|---|
| Left "ON THE BENCH", right "KEYS" columns | present, same x | same x and y within 2 px | match (caps tracking and title wrap deliberate) |

## Click log summary
51 mouse actions (clicks, double-clicks, one drag, moves for wheel targeting) logged to `scratchpad/parity/click.log`, each with window id, frame and point; 0 refused, 2 keystroke steps skipped because the target was not frontmost (Cmd-comma at 18:48:15 and Cmd-Q at 18:54:49; input went to nobody). Scroll wheel events post at the cursor, so each was preceded by a logged move inside the window.

## Gaps still left
- GPUI pairing modal / Allow: not reproduced (no modal in either attempt); Swift Allow verified end to end.
- Esc with the rotate confirm open in Swift: not driven.
- Long command lines: native field pitch 18 pt vs GPUI 22 pt (SwiftUI TextField ignores lineSpacing).
- Window drag distance and GPUI Cmd-Q time: synthetic events only produce the macOS snap; GPUI ignores Cmd-Q posted by PID.
- Deferred items from pass 1 not revisited (LaneTab / Inbox row pressed fills, placeholder while focused, reader scroll reset).
