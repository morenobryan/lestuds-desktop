# lestuds M5 — Lifecycle Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Guarantee the library is recoverable and portable with daily/manual WAL-safe backups, retention, and JSON/Markdown exports — no import.

**Architecture:** A store backup module uses `VACUUM INTO` through a temp file plus verification and prune. The desktop runs the daily check off-thread and exposes a Backup panel; the CLI adds `backup` and `export`. Exports read the existing store and write a versioned JSON or Markdown set with no token/config.

**Tech Stack:** Rust 2021, SQLite (`VACUUM INTO`), serde_json, existing store/CLI/GPUI, DeepSeek V4.1 Flash subagents.

**Spec:** [M5 design](../specs/2026-12-01-lestuds-m5-lifecycle-design.md)

## Global Constraints

- Backups under `<home>/backups/`, matching `lestuds-YYYY-MM-DD.db` (manual same-day adds `-HHMMSS`).
- `VACUUM INTO` a temp file in the same directory, verify by opening and reading `user_version`, then rename; never leave partial files.
- Retention keeps the 14 newest matching files; unrelated files are untouched.
- Exports never include the token or config. JSON text is opt-in via `--include-text`.
- Markdown filenames are sanitized, unique, ≤80 chars, and written atomically.
- Daily backup runs on app start and once a day while running, off the render thread; Settings open only reloads the list, and failures are shown, never block.
- `lestuds backup` and `lestuds export` refuse a missing database instead of creating an empty one.
- Strict lints, tests-first, `just gate`; AGENTS.md applies (auto-merge, no approval pauses).

## Review Focus

1. A backup taken while WAL is active opens and contains the same items/content; no torn copy.
2. Retention only deletes matching backup files and keeps exactly the newest 14.
3. Exports never contain the bearer token or config, and `--include-text` is the only way text appears.
4. Markdown filenames cannot escape the target directory or collide silently.
5. A failed backup/export leaves no partial destination and reports an actionable error.
6. The daily check is idempotent per local day and does not block the UI.

## File Structure

```
crates/lestuds-store/src/backup.rs
crates/lestuds-store/tests/backup.rs
crates/lestuds-store/src/export.rs
crates/lestuds-store/tests/export.rs
crates/lestuds-cli/src/commands/{backup,export}.rs
crates/lestuds-cli/tests/backup_export.rs
crates/lestuds-desktop/src/backup.rs          # state/panel + daily check
crates/lestuds-desktop/tests/backup.rs
README.md, justfile
```

### Task 1: Store backup and retention

**Files:** Create `crates/lestuds-store/src/backup.rs`, `tests/backup.rs`; modify `lib.rs`.

**Interfaces:** `BackupInfo { path, created_at, size_bytes }`; `Store::{backup_now(dir, now) -> BackupInfo, list_backups(dir) -> Vec<BackupInfo>, prune_backups(dir, keep) -> usize, backup_due(dir, now) -> bool}`.

- [ ] Write failing tests: populated DB backups to a valid DB with same schema version/item/content counts; WAL-mode writes before backup are included; second backup same day gets an `-HHMMSS` suffix; prune keeps the newest 14 and ignores unrelated files; unwritable dir leaves no destination; `backup_due` true when no backup today and false after one.
- [ ] Run `cargo test -p lestuds-store --test backup`; expect missing APIs.
- [ ] Implement `VACUUM INTO` on the writer connection to a temp file, open and verify `user_version`, rename, collection of metadata; prune by filename date; no partial on error.
- [ ] Run focused tests and `just check`; commit `feat(store): add verified backups and retention`.

### Task 2: Daily check, Settings panel, CLI backup

**Files:** Create `crates/lestuds-desktop/src/backup.rs`, `tests/backup.rs`, `crates/lestuds-cli/src/commands/backup.rs`; modify desktop main/controller/settings, CLI main, README.

- [ ] Write failing tests: GPUI-free backup state loads last backup/retention/error; daily check runs once per local day (injected clock) and is a no-op the same day; manual backup updates state; failures set an error without blocking; CLI `backup` prints the path and exits 1 on failure.
- [ ] Implement a GPUI-free state/service, background daily check after store open, Settings Backup panel (last backup, retention, Back up now, error), and the CLI command.
- [ ] Run tests, native screenshot `.superpowers/sdd/2026-12-01-lestuds-m5-lifecycle/smoke/backup-settings.png`; commit `feat: run daily backups and show them in Settings`.

### Task 3: JSON and Markdown export

**Files:** Create `crates/lestuds-store/src/export.rs`, `tests/export.rs`, `crates/lestuds-cli/src/commands/export.rs`, `tests/backup_export.rs`; modify CLI, README.

**Interfaces:** `ExportOptions { include_text: bool }`; `Store::export_json(path, opts)`, `Store::export_markdown(dir, opts)`; `ExportSummary { sections, items, files }`.

- [ ] Write failing tests: JSON includes format/version/timestamp, all sections/items; content present only with the flag; no token/config keys; parse-back counts; Markdown creates one file per item with front matter and body/fallback, sanitized unique filenames, refuses path escape, atomic writes; CLI requires exactly one of `--json`/`--markdown`, exits 1 on bad paths.
- [ ] Implement streaming JSON with serde, atomic file writes, Markdown front matter and slug/suffix naming, and CLI wiring.
- [ ] Run tests and `just check`; commit `feat(store,cli): export JSON and Markdown`.

### Task 4: End-to-end, gate and docs

**Files:** Create `crates/lestuds-cli/tests/lifecycle_e2e.rs`; modify README/justfile.

- [ ] Write failing acceptance: seed a temp home; `lestuds backup` creates a verified backup; `export --json` and `--markdown` produce the expected counts/text; a second same-day backup suffixes; retention prune leaves 14; daily UI state reflects the backup; failed destination leaves nothing.
- [ ] Run `cargo test -p lestuds-cli --test lifecycle_e2e`, `just gate`, `RUSTFLAGS='-D warnings' cargo check --workspace --all-targets --all-features`; record coverage.
- [ ] Update README (backup/export commands, retention, limits); commit `test: M5 lifecycle end-to-end and gates`.

## Coverage and Handoff

Tasks 1–2 secure the data; Task 3 makes it portable; Task 4 proves it. Richer M2 UI and calendar awareness follow; import is excluded by standing instruction.
