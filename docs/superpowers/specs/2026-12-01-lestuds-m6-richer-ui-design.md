# lestuds M6 — Richer Desktop UI Design

**Status:** approved by standing agreement
**Date:** 2026-12-01
**Owner:** Bryan

---

## 1. Intent and why

The first desktop slice proved the loop but stopped at the article path: one lane order, one
item at a time in the inbox, no search shortcut, minimal reader controls, and a bench that
opens only articles. M6 makes the desktop feel like the whole product: steer the queue,
reorder it, triage in batches, jump anywhere with search, tune the reader, and handle books,
videos, papers and projects without leaving the app.

## 2. Goals

1. **Focus a lane.** Exactly one section can be the focus; the bench already favours it. Set
   or clear it from the bench/section UI.
2. **Reorder within a lane.** Move a queued item up or down within its estimate group; the
   store writes one fractional priority, renumbers only on exhaustion, and reports when a move
   would cross into the other estimate group.
3. **Batch triage.** Multi-select inbox items and file them into one lane at the end of their
   estimate group in one action.
4. **Search palette.** `Cmd+K` searches stored text and titles, opens results in the reader or
   detail screen, and can triage or complete from the keyboard.
5. **Reader settings.** Font size and line width, persisted, applied without a restart.
6. **Non-article detail screens.** Video and paper open externally with manual progress;
   books track pages; projects show editable notes; all can be completed.
7. **No regressions.** The article loop, keyboard focus rules, offline reading, and review
   flows keep working.

## 3. Non-goals

- Global light/dark theme redesign, custom icon, title-bar chrome, packaging — the queued
  post-v1 design task.
- Calendar awareness (next milestone).
- Import, sync, phone reader.
- Drag-and-drop reordering; keyboard/button reordering is enough.
- Rich text notes; project notes stay plain text.

## 4. Anti-goals

- A hidden mode switch that makes the bench unpredictable. Focus is visible and one at a time.
- Reordering that rewrites a whole lane on every move.
- A search palette that blocks on the network or requires the API.
- Reader settings that reset when switching items.
- Detail screens that duplicate the review queue or bypass core state rules.

## 5. Constraints

- GPUI at the edge; controller state/actions stay GPUI-free and tested.
- All store writes are narrow and immediate; no full-row updates for focus/order/pages.
- No SQLite or network on the render/key thread.
- Keyboard-first: every new action has a key, with editable fields taking precedence.
- Strict lints, tests-first, `just gate`; no new heavy dependencies.

## 6. Approaches considered

| Decision | Options | Chosen | Why |
|---|---|---|---|
| Focus storage | settings-only / store column (exists) | store `is_focus` + transaction | Already in the model and used by composition; one writer keeps it consistent. |
| Reorder | drag-and-drop / keyboard midpoint | keyboard midpoint via `priority_between` | Fits the fast keyboard loop and the existing fractional index; no UI drag work. |
| Batch triage | per-item loop / store transaction | one store transaction | Avoids partial batches and repeated config writes. |
| Search | filter the bench / palette | palette | Fast jump anywhere without changing the bench moment. |
| Non-article UI | inline rows / detail screen | detail screen | Media-specific actions need room; keeps bench rows scannable. |

## 7. Focus

`Store::set_focus(Option<SectionId>)` in one immediate transaction: clear every `is_focus`,
then set the target (must exist and not be archived). UI: a Focus control in the bench lane
filter and a star per section in Settings; clearing focus is explicit. Composition already
reads `is_focus`.

## 8. Reordering

`Store::move_item(ItemId, MoveDirection::{Up,Down})`: only `queued` items in a lane; find the
neighbour in lane order, compute `priority_between`, and on `Exhausted` renumber the lane then
retry. Reading items are pinned by `last_opened_at` and cannot be reordered. Queued display
groups known estimates before unknown ones, so a neighbour in the other group cannot be reached
by a priority change: the move returns `MoveOutcome::EstimateGroupBoundary` without writing so
the UI can show a notice, and the lane end returns `MoveOutcome::AtLaneEdge`. UI keys
`Shift+K`/`Shift+J` and row buttons; the controller keeps selection by id.

## 9. Batch triage

`Store::triage_many(&[ItemId], section_name, est_minutes: Option<u32>, ids, now)` runs in one
immediate transaction: ensure the section, require every item is inbox, append each item at the
end of its own estimate group (known estimates lead the lane) in input order, and return the
section so the caller records the last-used lane under the config lock. UI: Space toggles
selection in the inbox, `t` opens the lane picker, Enter confirms; selected count shown.

## 10. Search palette

`Cmd+K` opens an overlay backed by the existing FTS search (local store, no API). Results show
title, section, medium, estimate and snippet. `Enter` opens (article → reader, other →
detail); `Cmd/Ctrl+T` triages the selected result; `Cmd/Ctrl+X` completes; `Esc` closes. Plain letters
type into the query. Query debounce is local and synchronous; result selection by `ItemId`.

## 11. Reader settings

Config gains `reader_font_size` (S/M/L) and `reader_line_width` (narrow/medium/wide) with
defaults, persisted under the config lock. The reader applies them immediately; Settings and
the reader expose `-`/`+` controls. No theme change in M6.

## 12. Non-article detail

A `Detail` view for `video`, `paper`, `book`, `project`:

- video/paper: Open external (system browser/PDF viewer), mark watched/read, set a position
  hint; no embedded playback.
- book: page input and total pages; progress derived; complete when finished.
- project: editable plain-text notes saved through metadata; complete means shipped.
- All: section, estimate, state, priority, and a Done action.

Store additions: `set_pages(ItemId, page, total_pages)` narrow write; notes use the existing
metadata update. The controller owns a `DetailState` and routes keys; the bench/inbox choose
the view by medium when not an article.

## 13. Testing

- Store: focus exclusivity/clear/archived; reorder up/down/edges/estimate-group boundary/
  exhaustion/reading rejection; batch triage atomicity (one invalid → none), group-aware order,
  last-used lane; set_pages bounds.
- Controller: selection, focus action, reorder keys, batch selection/triage, search palette
  open/query/open/triage/complete/escape, detail actions per medium, reader settings.
- Native: screenshots of bench with focus, search palette, book detail, reader settings; state
  what was exercised.
- `just gate`.

## 14. Risks

- Focus changes could surprise the bench; the active focus is shown in the header.
- Batch triage partial failure; transactional store prevents it.
- Search palette on a large library; FTS limit 20 and local query are fine.
- Detail screens could drift from core rules; all writes go through store methods.

## 15. Calls made on the owner's behalf

1. Focus is store-backed and single; UI shows it.
2. Reordering is keyboard/button, queued-only, fractional.
3. Batch triage is one transaction and updates the last-used lane.
4. Search palette uses local FTS; no API dependency.
5. Reader settings are font size and line width only (themes are post-v1).
6. Non-article media open externally; books track pages; projects edit notes.
