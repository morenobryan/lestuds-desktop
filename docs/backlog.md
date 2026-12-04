# lestuds backlog

## M9 (done)

The SwiftUI front end (`apps/macos`) replaces GPUI; the Rust app core and `lestuds-ffi` carry the
behaviour. Run it with `just app`, bundle it with `just bundle`, test it with `just swift`.

## Post-v1 — design and packaging (queued 2026-12-01)

Run this after M5, the richer M2 UI, and calendar awareness are complete. This task is an
explicit exception to the standing “no approval pauses” rule: Bryan asked for proposals and
will choose before implementation.

### 1. Visual redesign

Redesign the interface with taste, inspired by Things 3 and Todoist:

- Big typography; serif titles, sans-serif body.
- Clear hierarchy through color, size, weight, and whitespace.
- Visually distinguishable states and controls; do not be afraid of color.
- Follow Apple Human Interface Guidelines.

Deliver **three distinct proposals** (text sketches and, if useful, visual mockups) for
approval before building.

### 2. Light and dark themes

Design both themes with genuinely different color schemes, not just inverted grays.
Deliver **three theme options** for approval.

### 3. Blended title bar

Remove the white system title bar; integrate the window chrome with the app surface the way
Zed does. Respect macOS conventions (traffic lights, drag regions, full-screen).

### 4. App icon

Design a custom icon (three or more proposals) with **dev and stable variants**. Confirm the
product name: the request says “Tally”, while the project is currently named lestuds — decide
whether this is a rename or a slip before drawing the mark.

### 5. Install on the machine

Produce a signed/unsigned macOS `.app` bundle installed in `/Applications` (or `~/Applications`),
launchable at any time, with the icon applied. Document how to rebuild and update it.

### Order

1. Proposals for icon, themes, and interface (parallel).
2. Bryan chooses.
3. Implement the chosen direction, title-bar integration, and packaging.
4. Verify light/dark, native launch, and installed app; screenshot both themes.

### Open questions

- Is the app being renamed to **Tally**, or is that a working name for the icon?
- Dev vs stable: separate bundle identifiers and icons, or one app with a dev badge?
