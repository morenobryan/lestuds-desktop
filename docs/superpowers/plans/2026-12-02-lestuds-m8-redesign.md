# Lestuds M8: redesign, title bar and packaging (implementation plan)

This plan carries out the "Post-v1 — design and packaging" task in `docs/backlog.md`.

Bryan's choices (2026-12-02) are recorded on the design canvas https://claude.ai/artifact/15KB5Lf4bB6tD1k7tJDRQT:

- **Interface D, Harbor Reading Room.** It uses tonal layering and soft shadows for depth, not hard coloured borders. The page "R3 Final" holds the reference boards and the "Depth & tokens" spec.
- **Theme 1, Harbor**, in light and dark.
- **Icon: pending.** Round 3 offers proposals 8–10, based on the reading lamp concept.
- **Name:** the product name is **Lestuds**. "Tally" was a slip.
- **Two apps:** dev and stable are separate apps, each with its own bundle ID and icon.

## Global Constraints

- AGENTS.md applies:
  - strict Clippy with `-D warnings`
  - `unsafe` is forbidden
  - write tests first
  - GPUI stays in `lestuds-desktop`
  - no I/O on the render thread
- The visual work must not change behaviour. All existing controller, desktop_loop and settings tests stay green without edits, except for user-visible strings changed on purpose, such as "lestuds" becoming "Lestuds".
- Bundles are built with std and shell only. Add no new build tool unless it is unavoidable, and record any such case in the ledger.

## Rulings

- **R1, channel.** A compile-time channel, `LESTUDS_CHANNEL=dev|stable` (default `stable`), is baked in with `option_env!`. The dev channel:
  - stores its data under `~/Library/Application Support/lestuds-dev`
  - uses default API port 8766 (stable keeps 8765), so both apps run side by side
  - shows the window and app name "Lestuds Dev"
  - `LESTUDS_HOME` still overrides the data location.
- **R2, bundle IDs.** Stable is `dev.lestuds.Lestuds`; dev is `dev.lestuds.Lestuds.dev`. Each bundle contains:
  - `Contents/MacOS/lestuds-desktop`
  - `Contents/MacOS/lestuds-calendar-helper`
  - `Contents/Resources/AppIcon.icns`
  - `Info.plist`, with `NSCalendarsFullAccessUsageDescription`, `NSCalendarsUsageDescription`, `LSMinimumSystemVersion`, `CFBundleShortVersionString` from the workspace version, and `NSHighResolutionCapable`
  Bundles are ad-hoc signed (`codesign -s -`). They are not notarized.
- **R3, install location.** The apps install to `~/Applications` (`Lestuds.app` and `Lestuds Dev.app`) through `just install` and `just install-dev`, which replace the bundle atomically.
- **R4, drag region.** On this GPUI rev macOS only drags the window from the native ~28 pt title strip, and `WindowControlArea::Drag` is a no-op there; the 52 px app-drawn bar therefore drags only through that strip. Accepted until a GPUI upgrade, since the fix needs `unsafe`, which is forbidden.
- **R5, pointer additions.** The pointer-only additions made in Task 2 are accepted: search pill click, lane tab click, reader S/M/L and width segments, `stop_propagation`, and the moment label moved off Inbox and Review.
- **R6, tooling.** Tooling added beyond std and shell, per the "no new build tool" rule: Xcode's `actool` (optional, compiles the Icon Composer `.icon` into `Assets.car` and `CFBundleIconName`), `fontTools` (one-off, to cut the static font instances), and `scripts/make-icon-layers.py` (Python 3, regenerates the `.icon` layers).

## Tasks

### Task 1: Blended title bar and packaging (does not depend on the art)

- [x] **Title bar:** a transparent GPUI title bar (`appears_transparent: true`, with the traffic-light position set) and an app-drawn top bar that:
  - reserves space for the traffic lights
  - acts as a drag region (`WindowControlArea::Drag`, or the GPUI 0.2.2 equivalent; double-click zooms as on macOS)
  - stays correct in full screen, where the traffic lights hide and the reserved inset collapses
  Write tests first for any pure layout helper, such as the inset for windowed vs full screen.
- [x] **Channel (R1).** Tests cover the default home and port per channel, and confirm `LESTUDS_HOME` still wins.
- [x] **Packaging (R2, R3):**
  - `scripts/bundle.sh <stable|dev>` builds a release with that channel, assembles the `.app`, generates `AppIcon.icns` from a 1024 PNG with `sips` and `iconutil`, and ad-hoc signs it.
  - `just bundle`, `just bundle-dev`, `just install` and `just install-dev`.
  - Until the icon is chosen, use a placeholder icon: Harbor blue with an amber dot for stable, graphite with a stripe for dev.
  - Add a test or `just` check that validates the `Info.plist` keys with `plutil -lint`.
- [x] **README:** how to build, install and update both apps, plus the calendar permission note (now attributed to Lestuds rather than Terminal).
- [x] **Verification:**
  - Install both apps into `~/Applications`.
  - Launch each one and confirm it starts with its own home and port.
  - Take screenshots of the blended title bar in windowed and full-screen modes.
  - Commit: `feat(desktop): blended title bar and dev/stable app bundles`.

### Task 2: Harbor theme and the Interface D redesign

- [x] Add a `theme.rs` token module, light and dark, holding the exact values from the "Depth & tokens" board: surfaces, shadows, radii, spacing, type and states. Follow the system appearance by default. Unit-test the token lookups and the contrast ratios.
- [x] Bundle the Newsreader and Instrument Sans fonts (OFL), and check that their licences pass `cargo deny`.
- [x] Restyle every screen to match the R3 boards: Bench, Reader, Detail, Settings, Inbox, palette and Review. Rendering changes only; no behaviour changes.
- [x] Take screenshots of every board in light and dark, and compare them against the canvas. Commit: `feat(desktop): Harbor theme and the Reading Room interface`.

### Task 3: Final icon (after Bryan picks)

- [x] Export the chosen icon (Icon 13, Three-Quarter Desk; Quick Look render; commit c3d8716)'s stable and dev 1024 PNGs from the canvas SVG, replace the placeholder, rebuild and reinstall both apps, and take a screenshot of the Dock or Finder.

### Task 4: Acceptance and gate

- [x] Run `just gate` and the strict `cargo check`, and update the README. Then open the pull request and merge it.
