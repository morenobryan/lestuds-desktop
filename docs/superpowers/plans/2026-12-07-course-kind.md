# A sixth kind: Course

Bryan: "please add another kind to the app: Course". Today's kinds are Article, Paper, Video,
Book and Project; a course (Coursera, Udemy, a workshop series) was filed as Project.

## Design

- `Medium::Course` (serialised `course`, label "Course", SF Symbol `graduationcap`).
- Behaves like **Project**: multi-part, never fetched (manual extraction), a link is optional,
  same place weights/rules as Project in ranking (`ranking.rs` per-medium tables: give Course the
  Project values unless a table clearly needs otherwise), same detail screen actions as Project.
- Shown everywhere kinds are listed: the Add sheet's Kind segments, the right-click Kind menu,
  detail screen, search meta, Review, API/MCP/CLI enums (`--medium course`, MCP `add_item` enum,
  suggestion validation), and the Chrome extension's medium list (`extension/capture.js`).
- `guess_medium`: coursera.org, udemy.com, edx.org, skillshare.com, pluralsight.com, egghead.io,
  frontendmasters.com, linkedin.com/learning, khanacademy.org, masterclass.com,
  domestika.org, educative.io, datacamp.com, codecademy.com → Course.

## Decisions

- D1. **Schema:** `items.medium` and `suggestions.medium` have `CHECK (medium IN (...))`, which
  SQLite cannot alter. Migration `0005_course_kind.sql` rebuilds both tables with `'course'`
  added, using SQLite's documented 12-step procedure (https://sqlite.org/lang_altertable.html,
  "Making Other Kinds Of Table Schema Changes"): **foreign keys OFF outside the transaction**,
  create `items_new`, copy every column, drop, rename, recreate every index (and any trigger/view)
  that referenced the old table, `PRAGMA foreign_key_check` must return no rows, commit, foreign
  keys back ON. Same for `suggestions`.
  - **Never** drop `items` with foreign keys ON: `item_content`, `jobs`, `restored_items` are
    `ON DELETE CASCADE` and `suggestions.existing_item_id` is `ON DELETE SET NULL`; dropping the
    parent would silently delete or null them.
  - The migration runner (`Store::migrate`) gains support for this: a migration marked as a
    rebuild runs with `PRAGMA foreign_keys = OFF` set before `BEGIN IMMEDIATE`, runs
    `foreign_key_check` before commit (error and rollback on any row), and restores
    `foreign_keys = ON` afterwards on every path (including errors).
- D2. Required **upgrade test**: build a v4 database (run migrations 1–4 only), populate every
  table that references `items`/`suggestions` (item_content with text, jobs, restored_items,
  suggestions with `existing_item_id`, verdicts, runs, item_fts), migrate to v5, and assert every
  row and column survived unchanged, indexes exist (compare `sqlite_schema` index names before
  and after), `foreign_key_check` and `integrity_check` are clean, and a `course` item can be
  inserted while an unknown medium is still rejected.
- D3. Before installing, Claude backs up the user's live database (the app's backup command or a
  file copy while the app is closed).

## Tasks (tests first)
1. Store: runner rebuild support + migration 0005 + upgrade test (D1, D2).
2. Core: `Medium::Course`, `requires_url` false, ranking tables, `guess_medium` hosts; tests.
3. Desktop/API/MCP/CLI/extension: labels, symbols, enums, kind lists, fixtures.
4. Swift: `Medium.course`, symbol, Add sheet segments, menus; tests.
5. Gate.

## SDD ledger
- 2026-12-07: Plan written; D1–D3.
