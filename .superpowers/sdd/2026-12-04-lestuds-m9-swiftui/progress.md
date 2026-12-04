# SDD ledger for docs/superpowers/plans/2026-12-04-lestuds-m9-swiftui.md

Branch `m9-swiftui`, cut from the spike branch (`ccb6d6c`, `af91727`, design `ead3621`) on top of `main` at `7683397` (M8 merged). Worktree: `/Users/bryan/Developer/lestuds-spike-swiftui` only; never touch `/Users/bryan/Developer/lestuds`. Opus writes the plan and does the final review; Sonnet implements and does intermediate reviews. Rulings R1–R4 come from the design; R5–R17 were added by the plan (Opus, 2026-12-04). The PR is opened at the end and left open for Bryan (R16).

Environment notes for every implementer:

- Bryan's real Lestuds app runs on port 8765. Manual runs use a throwaway `LESTUDS_HOME` with `config.json` port 8799 (`scripts/parity-home.sh`, from Task 8). Never run `just install` or `just install-dev`.
- The `lestuds-cli` integration tests fail locally while 8765 is taken. Pre-existing and environmental; do not chase. Record the failing test names here when seen; CI is the authority.

## Tasks

- [ ] 1 App foundations: reducer, jobs, runtime, startup, change poll, chrome view state
- [ ] 2 Key routing and item flows (Bench, Inbox, capture, detail entry)
- [ ] 3 Reader, progress, typography and palette flows
- [ ] 4 Review, settings, backup, calendar, pairing and link flows
- [ ] 5 Render-ready ViewState for every screen
- [ ] 6 lestuds-ffi replaces lestuds-swift-bridge
- [ ] 7 Swift package skeleton: shell, store, decoding, generated theme, kit (adds `just swift` to `check`)
- [ ] 8 Bench and capture strip (+ scripts/parity-home.sh)
- [ ] 9 Inbox and lane picker
- [ ] 10 Reader
- [ ] 11 Detail
- [ ] 12 Review
- [ ] 13 Settings
- [ ] 14 ⌘K palette, banners and pairing modal
- [ ] 15 Packaging: bundle.sh, gate, CI (macos-26)
- [ ] 16 Remove GPUI (views, gpui dep, spike, fonts, deny cleanup, AGENTS.md/README)
- [ ] 17 Acceptance, parity walk, anti-goal audit, final Opus review, PR left open

## Rulings

- R1 unsafe exemption (lestuds-ffi only) · R2 threading · R3/R4 superseded (whole bar drags) · R4 macOS 26.0 minimum — from the design.
- R5 startup/channel · R6 push envelope and effects · R7 close · R8 keyboard plumbing · R9 native text fields · R10 no Appearance command · R11 links · R12 reader inline styling · R13 layout constants in Rust · R14 fonts · R15 deny cleanup timing · R16 PR left open · R17 async in workers — added by the plan; full text in the plan.

## Parity deltas

(Tasks 8–14 and 17 append one table per screen: element · GPUI · SwiftUI · verdict.)

## Notes

