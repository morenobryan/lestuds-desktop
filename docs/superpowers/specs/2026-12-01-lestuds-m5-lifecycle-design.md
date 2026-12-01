# lestuds M5 — Lifecycle Design (backup and export; no import)

**Status:** approved by standing agreement
**Date:** 2026-12-01
**Owner:** Bryan

---

## 1. Intent and why

The list is the source of truth, so losing the database loses the work of months. M5 makes the
library recoverable and portable: automatic WAL-safe backups with retention, a manual backup,
and exports to JSON and Markdown. Instapaper/Pocket import is explicitly out of scope.

## 2. Goals

1. **Daily backups.** On app start and on a once-a-minute due probe while the app runs, write
   a consistent SQLite backup to
   `backups/lestuds-YYYY-MM-DD.db` using `VACUUM INTO` through a temp file and rename; keep
   the newest 14. A manual “Back up now” in Settings.
2. **Backup visibility.** Settings shows the last backup time and destination, retention and
   any failure, without blocking the UI.
3. **Portable export.** `lestuds export --json <file> [--include-text]` writes every section,
   item and (optionally) stored text/content metadata; `--markdown <dir>` writes one Markdown
   file per item with front-matter metadata and the body. Never includes the token.
4. **CLI backup.** `lestuds backup` runs the same backup path and reports the file.
5. **Verification.** A backup opens as a valid database with the expected schema and content;
   export round-trips counts and text; filenames are safe on macOS.

## 3. Non-goals

- Import (excluded), restore UI, cloud sync, encryption at rest.
- Backup of the token/config (secrets are reconstructible; exports never contain them).
- Incremental backups or point-in-time recovery.
- Altering the M1–M4 data model.

## 4. Anti-goals

- A backup that is a torn WAL copy or silently empty.
- An export that leaks the bearer token, config, or absolute user paths it does not need.
- An export that overwrites unrelated files or creates unsafe filenames.
- Backup failures that block the study loop.

## 5. Constraints

- Backups live under the lestuds data directory, created if missing.
- `VACUUM INTO` targets a temp file in `backups/`, then renames atomically; verify by opening
  the result and reading `PRAGMA user_version` (≥ current migration).
- Retention keeps the 14 newest by filename date; only files matching the backup pattern.
- Exports use the same store reads as the API; concurrent writes are fine (SQLite snapshot).
- Strict lints, tests-first, `just gate`; AGENTS.md applies.

## 6. Approaches considered

| Decision | Options | Chosen | Why |
|---|---|---|---|
| Backup mechanism | raw file copy / SQLite backup API / `VACUUM INTO` | `VACUUM INTO` | WAL-safe, compact, one SQL statement, no extra dependency. |
| Trigger | background timer / start-of-day check / manual only | Start-of-day + manual | A personal app is not always running; no timer thread needed. |
| Export format | one JSON / SQLite dump / Markdown/JSON | JSON + Markdown | JSON is complete and machine-readable; Markdown is human-portable. |
| Export text default | include text / metadata only | Metadata only; `--include-text` opts in | Text dominates size; the flag is explicit. |

## 7. Backup

`Store::backup_to(path) -> Result<()>` runs `VACUUM INTO ?` against the writer connection, then
the caller verifies and renames. Backup file naming is date-based; a same-day manual backup
adds `-HHMMSS` to avoid clobbering. `Store::list_backups(dir)` returns sorted entries;
`Store::prune_backups(dir, keep)` deletes only matching files beyond the newest N.

Daily check compares the newest backup's date (local date) with today; the app calls it on
start and on a cheap once-a-minute due probe while it runs, all on the background executor.
Opening Settings only reloads the listing, so the timer is the single daily path. Failures
are surfaced in Settings and never block the study loop.

## 8. Export

JSON shape (versioned):

```json
{
  "format": "lestuds-export",
  "version": 1,
  "exported_at": "…",
  "sections": [ … ],
  "items": [ { "item": { … }, "content": { "html": "…", "text": "…", "word_count": 12 }? } ]
}
```

`--include-text` includes `content`; otherwise it is omitted. No token/config. Markdown files
use `NNNN-slug.md` with YAML front matter (id, url, title, medium, section, state, est_minutes,
progress, added_at) and the stored text body (fallback to the item URL/title if no content).
Filenames strip path separators/control characters, truncate to 80 chars, and deduplicate with
a numeric suffix.

## 9. CLI and Settings

- `lestuds backup` — run the daily/manual backup, print the path.
- `lestuds export --json <file> [--include-text]` / `--markdown <dir>` — one of the two is
  required.
- Settings: Backup panel with last backup, “Back up now”, retention text, and errors; export
  stays CLI-only in M5.

## 10. Testing

- Backup: a populated DB backed up opens with schema version, same item/content counts;
  same-day manual suffix; retention keeps 14 newest and ignores unrelated files; failure
  (unwritable dir) leaves no partial file.
- Daily: first run of the day creates one; a second run the same day is a no-op; a new day
  creates another.
- Export JSON: counts/sections/items match; text included only with the flag; no token/config
  keys; parse back.
- Export Markdown: file count, front matter fields, body text, safe/unique filenames,
  overwrite error policy.
- CLI: backup and both exports through a temp home; errors exit 1.
- Gate: `just gate`.

## 11. Risks

- Backup directory on a filesystem without `VACUUM INTO` support (SQLite bundled supports it).
- Large libraries: exports can be big; streaming text and reporting counts keeps memory sane.
- Markdown filename collisions; numeric suffixes.
- Same-day backup naming; seconds suffix.

## 12. Calls made on the owner's behalf

1. `VACUUM INTO` + temp/rename, verified by opening.
2. Daily on app start/open and once a day while running; manual in Settings and CLI.
3. Retention 14, date-named files, seconds suffix for same-day manuals.
4. JSON metadata by default; `--include-text` opt-in; no token/config.
5. Markdown front matter + stored text; safe unique filenames.
6. No import; no restore UI.
