# SDD ledger for docs/superpowers/plans/2026-12-02-lestuds-m8-redesign.md

Branch `m8-redesign`, cut from `main` at `9f4b52f` (M7 merged). Opus writes plans and does the final review; Sonnet implements. The rulings are R1–R3 in the plan.

- [x] 1 Title bar + packaging
- [x] 2 Harbor theme + Interface D
- [x] 3 Final icon (Icon 13 Three-Quarter Desk, c3d8716)
- [x] 4 Acceptance + gate (just gate green: 1052 tests in 72 suites, core line coverage 93.32%; strict cargo check green; PR left to the controller)

## Rulings from the final review

- **R4, drag region.** On this GPUI rev macOS only drags the window from the native ~28 pt title strip, and `WindowControlArea::Drag` is a no-op there; the 52 px app-drawn bar therefore drags only through that strip. Accepted until a GPUI upgrade, since the fix needs `unsafe`, which is forbidden.
- **R5, pointer additions.** The pointer-only additions made in Task 2 are accepted: search pill click, lane tab click, reader S/M/L and width segments, `stop_propagation`, and the moment label moved off Inbox and Review.
- **R6, tooling.** Tooling added beyond std and shell, per the "no new build tool" rule: Xcode's `actool` (optional, compiles the Icon Composer `.icon` into `Assets.car` and `CFBundleIconName`), `fontTools` (one-off, to cut the static font instances), and `scripts/make-icon-layers.py` (Python 3, regenerates the `.icon` layers).
- Tooling ledger: actool, fontTools and the Python script are recorded as R6.
- Final review fixes applied in `fix: M8 final review fixes` (focus ring paint order, crash-safe install swap, font registration failure, docs). The smoke PNGs are no longer tracked.
