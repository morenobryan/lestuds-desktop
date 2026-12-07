# Critique round 10 fixes (first critique of the Departure Board)

Snapshot: `.impeccable/critique/2026-12-07T10-22-30Z__apps-macos.md` (37/40). Bryan chose: fix all 10;
capture moves to the title bar; remove the Place column; merge on local results.

1. **F1 Capture in the title bar.** Remove the capture strip row from Bench and Inbox. The title bar gets
   a compact "Add a URL" field beside Search (same behaviour: `u` focuses it, ↵ adds, Esc leaves;
   import and refresh become small icon buttons next to it, with their existing labels/tooltips). It
   shows on the screens where capture showed (Bench, Inbox) — Rust already gates this. At narrow widths
   it collapses before the nav tabs truncate (like search collapses to a magnifier). Nothing sits
   above the Bench headline.
2. **F2 Kind in secondary ink.** Kind column (Bench, Inbox, Review) uses the secondary ink like Lane;
   no medium hue anywhere in tables. Remove medium colour tokens only if nothing else uses them.
3. **F3 Remove Place.** Drop the Place column from the Bench (Rust field/column header and Swift);
   titles wrap to 2 lines before truncating; recompute the width tiers (Kind then Lane drop).
4. **F4 Finished items.** When a board row's progress ≥ 0.95, its sub-line (boarding row) says
   "Finished? Press x to mark it done" instead of "reading", and ranking puts such items after
   unfinished ones that fit (core ranking, tested; keep focus quota semantics).
5. **F5** Hide reorder arrows/⇧J⇧K affordance when the row has nothing to swap with (can_reorder false
   when it's the only reorderable row).
6. **F6** Lane chips with a zero count are dimmed (muted ink, count hidden) but stay clickable.
7. **F7** Search panel footer hints use the shared HintLine spacing style, not the dotted list.
8. **F8** Settings: one rule above each section head; no rule between head and its description.
9. **F9** Inbox manual rows: one muted line ("Manual · no link"), from Rust.
10. **F10** Shortcuts sheet: Review lists `a` for accept / confirm delete; drop the `d` row (keep the
    binding working).

Rules: strings from Rust, tests first, strict clippy, re-bless fixtures, throwaway home on 8799 only.
