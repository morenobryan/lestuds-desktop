---
version: 1
slug: "apps-macos"
primary_target: "apps/macos"
related_targets: []
---

# apps/macos — the whole app shell

Scope: the SwiftUI app (Bench, Inbox, Review, Reader/detail, palette). Mode: Operate.
Chosen in the redesign round of 2026-12-06 (model rethought; must keep keyboard-first flow,
the lamp-and-books icon, the moment sentence; feel: a calm study).
Approved sketch (code-led, no comp): `.impeccable/mocks/decision/model-pick.html`.

## Direction contract

THESIS: The list is a departure board. Every item is a departure that fits a moment (time, place), and the one that fits now is boarding. Refuses the category default of a card feed sorted by date saved.

OWN-WORLD: Near-black board (#111214), off-white type (#f4f4f2), a single amber lamp (#f2a900) lighting only the boarding row, signal red (#b0413e) reserved for outdated/danger. Fixed-cell ruled columns, tabular figures for time, condensed caps for column heads, status chips (Now / Fits / Later). Motion almost still: rows settle, never flap.

STORY: Bryan sees what fits this moment, trusts the board's order, and acts on the boarding row from the keyboard in one keystroke.

FIRST VIEWPORT: Top bar with Bench / Inbox / Review tabs and ⌘K. The moment sentence is the board title, large, left; time (1–4) and place (d/p/b) segments right of it. One ruled table: Fits · Title · Lane · Kind · Place · Status. Boarding row lit amber with inline ↵ open, x mark done, s snooze. Later rows dimmed. Footer key hints, keys bold.

FORM: the Departure Board, Impeccable's pick (position 1 on the list). seed:43501bc5f7d188e4

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
