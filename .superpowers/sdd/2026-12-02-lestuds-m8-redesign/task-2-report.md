# M8 Task 2 — native shell slice, incomplete

## Reader and Detail source checkpoint

- Reader now uses the Harbor appearance, a raised reader sheet, live title,
  metadata and progress bar, and Newsreader body typography. Detail now uses
  Harbor panels, medium-colored metadata, progress bar, notices and focused
  field styling. The existing controls, field handlers, scroll tracking and
  keyboard/controller paths remain in place; no Bench primitives were changed.
- This is a **partial R3 restyle**, not board fidelity: Reader lacks the board's
  sidebars and segmented controls; Detail lacks the cover/sidebar and two-column
  arrangement. The existing supported medium-specific fields remain rather than
  introducing illustrative board data or unsupported notes/actions. No new
  test-first cycle or GPUI interaction test was performed.
- `cargo test -p lestuds-desktop` and
  `cargo clippy -p lestuds-desktop --all-targets -- -D warnings` passed.
  Existing `block` and `proc-macro-error2` future-incompatibility warnings remain.
- Native screenshots, narrow layout, appearance switching, pointer interactions,
  and scroll/focus restoration were not verified in a live window; computer-use
  tooling is unavailable. These remain gaps, as do the other Task 2 screens,
  full board comparison and `just gate`.

## Bench checkpoint after 271ba23

- The first ranked row is now a Harbor hero, followed by a Then panel in
  unchanged rank order. Moment text, fit bars, the focus-run divider and
  selectable lane controls use the existing controller snapshot and layout
  helpers. Existing item actions and the cycle/focus controls remain present.
- This is **not an R3 fidelity acceptance**: lane counts and focus tint, the
  board's compact columns and primary hero button styling, calendar attribution,
  and the exact footer/spacing remain unfinished. The new lane pointer path
  uses the existing section filter and refresh, but has no native interaction
  test. No new test-first cycle was performed; existing layout and controller
  tests exercise the underlying derivations and filtering.
- Native screenshots and narrow/regular, light/dark interaction checks were not
  possible: computer-use tooling is unavailable in this session. In particular,
  scrolling, wrapping and nested pointer event behavior require live testing.
- `cargo test --workspace` passed before the final presentation-only selection
  marker; `cargo test -p lestuds-desktop` and
  `cargo clippy -p lestuds-desktop --all-targets -- -D warnings` passed after it.
  The existing `block` and `proc-macro-error2` future-incompatibility warnings
  remain. No icon files, install, push, or merge were touched.

## Native slice after checkpoint

- The binary now compiles the Harbor GPUI kit and registers all nine bundled font
  files with GPUI before opening the window. Registration errors abort startup.
- The window's initial appearance selects the Harbor palette; a window appearance
  observer updates it and invalidates the shell on subsequent system changes.
- The root, 52 px title bar, navigation, URL field and status banners use Harbor
  tokens. Capture, extraction, refresh and existing navigation controls remain.
- Bench uses Harbor list panels, selected-row tint, typography, action pills and
  segmented time/place controls. Existing row actions, focus and filtering remain.
  This is a partial restyle, not the board's hero/then/lane composition.
- The kit's currently unused controls are retained for subsequent screen slices
  with a temporary module-level dead-code allowance. GPUI 0.2.2 cannot apply the
  board's letter spacing. Its dark card highlight is approximated by a clipped
  one-pixel strip.

Verification for this slice:

- `cargo test --workspace`: passed; includes the newly compiled GPUI kit tests.
- `cargo clippy -p lestuds-desktop --all-targets -- -D warnings`: passed.
- `cargo fmt --all`: passed.
- The 52 px titlebar test was observed failing before the layout change and
  passing in the workspace suite. Kit tests were inherited, not written in this
  slice. The observer and font registration have not been tested in a live window.
- Dependency future-incompatibility warnings remain for `block` and
  `proc-macro-error2`.

No native screenshots or live appearance switching checks were performed. The
other screens retain their old styling; their interaction with the new shell
colors must be checked, especially in light appearance. Header controls are
retained rather than matching the board's simplified header, and the Bench
layout still requires the hero, lane and list composition. Font provenance and
license audit, screenshots and `just gate` remain outstanding. Task 2 is not
complete.

## Earlier checkpoint

The inherited uncommitted work included a Harbor token module with contrast and
token tests, Bench layout helpers, an unconnected GPUI kit, and Newsreader and
Instrument Sans font files with OFL texts. This checkpoint preserves that work.
Clippy issues in the token and layout modules were corrected without changing
the requested application behavior.

## Verification

- `cargo check -p lestuds-desktop`: passed.
- `cargo test --workspace`: passed, including desktop controller, desktop loop,
  settings and token tests.
- `cargo clippy -p lestuds-desktop --all-targets -- -D warnings`: passed after
  correcting the inherited lint failures.
- `cargo deny check licenses`: passed for Cargo dependencies; this does not
  independently audit the bundled font files or their provenance.
- Dependency future-incompatibility warnings were emitted for `block` and
  `proc-macro-error2`.

## Remaining work at the earlier checkpoint

- The GPUI kit in `src/ui.rs` is not declared by the binary and therefore is
  neither compiled nor used. Its own tests have not run. No existing screens
  have been restyled, and system appearance changes are not wired up.
- Register and load the bundled fonts, verify their upstream provenance and
  licensing, and integrate the exact board designs across Bench, Reader,
  Detail, Settings, Inbox, palette and Review without changing bindings or
  behavior. Review has no reference board; use Harbor tokens on its existing
  layout.
- Verify visible contrast and the dark inner-highlight approximation in the
  actual UI. Confirm the UI kit builds under strict checks once integrated.
- No native screenshots or board comparisons were performed. Capture each
  screen in both appearances and compare to the local R3 references.
- `just gate` was not run. Task 2 is not complete and this checkpoint is not
  acceptance or a final review. No icon selection, install, push, or merge was
  performed.
- Tests in the inherited foundation were already present when this session
  began; their original red phase was not observed here.
