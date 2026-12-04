# SDD ledger — plan: docs/superpowers/plans/2026-12-04-lestuds-m9-swiftui.md

Branch `m9-swiftui`, cut from the spike branch (`ccb6d6c`, `af91727`, design `ead3621`) on top of `main` at `7683397` (M8 merged). Worktree: `/Users/bryan/Developer/lestuds-spike-swiftui` only; never touch `/Users/bryan/Developer/lestuds`. Opus writes the plan and does the final review; Sonnet implements and does intermediate reviews. Rulings R1–R4 come from the design; R5–R17 were added by the plan (Opus, 2026-12-04). The PR is opened at the end and left open for Bryan (R16).

Environment notes for every implementer:

- Bryan's real Lestuds app runs on port 8765. Manual runs use a throwaway `LESTUDS_HOME` with `config.json` port 8799 (`scripts/parity-home.sh`, from Task 8). Never run `just install` or `just install-dev`.
- The `lestuds-cli` integration tests fail locally while 8765 is taken. Pre-existing and environmental; do not chase. Record the failing test names here when seen; CI is the authority.

## Tasks

- [x] 1 App foundations: reducer, jobs, runtime, startup, change poll, chrome view state
- [x] 2 Key routing and item flows (Bench, Inbox, capture, detail entry)
- [x] 3 Reader, progress, typography and palette flows
- [x] 4 Review, settings, backup, calendar, pairing and link flows
- [x] 5 Render-ready ViewState for every screen
- [x] 6 lestuds-ffi replaces lestuds-swift-bridge
- [x] 7 Swift package skeleton: shell, store, decoding, generated theme, kit (adds `just swift` to `check`)
- [x] 8 Bench and capture strip (+ scripts/parity-home.sh)
- [x] 9 Inbox and lane picker
- [x] 10 Reader
- [x] 11 Detail
- [x] 12 Review
- [x] 13 Settings
- [x] 14 ⌘K palette, banners and pairing modal
- [x] 15 Packaging: bundle.sh, gate, CI (macos-26)
- [x] 16 Remove GPUI (views, gpui dep, spike, fonts, deny cleanup, AGENTS.md/README)
- [x] 17 Acceptance, parity walk, anti-goal audit, final Opus review, PR left open

## Rulings

- R1 unsafe exemption (lestuds-ffi only) · R2 threading · R3/R4 superseded (whole bar drags) · R4 macOS 26.0 minimum — from the design.
- R5 startup/channel · R6 push envelope and effects · R7 close · R8 keyboard plumbing · R9 native text fields · R10 no Appearance command · R11 links · R12 reader inline styling · R13 layout constants in Rust · R14 fonts · R15 deny cleanup timing · R16 PR left open · R17 async in workers — added by the plan; full text in the plan.

## Parity deltas

(Tasks 8–14 and 17 append one table per screen: element · GPUI · SwiftUI · verdict.)

## Notes

- Ruling (Bryan, 2026-12-04): his uncommitted GPUI `reader.rs` work in the main checkout (custom scrollbar thumb, min_h_0 scroll fix) is superseded by SwiftUI's native ScrollView and is not ported. His uncommitted `lestuds-api` changes are out of scope; M9 must not touch those files.

## Pre-flight rulings (table in preflight.md)

- F1 Ruling: Task 1's navigate{settings} test asserts only the view change; the BackupSnapshot assertion moves to Task 4 — Task 4 owns backup — cost: none.
- F2 Ruling: Task 1 defines ViewState with per-screen fields as Default/empty placeholders that Task 5 fills; FieldId derives Serialize + Deserialize — keeps every commit building — cost: Task 5 touches Task 1's struct.
- F3 Ruling: Task 2 tests that need readerScrolled/SaveProgress move to Task 3; dispatch_table asserts *no* job for `u` and `i` — matches GPUI — cost: none.
- F4 Ruling: Swift (Task 7 KeyMap) handles ⌘V outside text fields by reading NSPasteboard and sending paste{text}; inside a focused native field, native paste applies — GPUI read the clipboard in the shell — cost: low.
- F5 Ruling: spec R2 wins. After the 3 s fallback, lestuds_app_stop signals stop and returns without joining; nothing on the main thread waits on SQLite — cost: a flush could be cut off if the core hangs >3 s (already the failure case).
- F6 Ruling: Task 5 *copies* log_tail, link helpers and breakpoints into the library; the GPUI bin keeps its copies until Task 16 deletes them — GPUI reference builds must keep working — cost: temporary duplication, removed in Task 16.
- F7 Ruling: Swift model types take a `State` suffix where they would clash with Kit views (SegmentState, BannerState) — cost: none.
- F8 Ruling: Task 16 re-records native-static-libs and rebuilds the bundle as part of its acceptance — cost: none.
- F9 Ruling: the article-server fixture moves to crates/lestuds-desktop/tests/support/ and lestuds-ffi tests include it with #[path]; no third copy — cost: a cross-crate path include in tests only.
- F10 Ruling: Task 17 audit uses `rg -w "rusqlite|sqlite|Store::" apps/macos` — cost: none.
- F11 Ruling: Task 17 audit uses `rg "unsafe\s*(\{|fn|extern|impl)" crates --glob '!crates/lestuds-ffi/**'`. Spec deviation recorded: the `Appearance` command is dropped (plan R10) because no Rust code consumes it; Swift owns appearance — cost if wrong: add one command later.
- F12 Ruling: sync_pairing_for_test is replaced by an injectable fake through AppDeps — no test seams in the production API — cost: small.
- F13 Ruling: in M9 text, "R3" means the M8 artboards only; the title-bar ruling is "M8-R4 superseded". Task 6 does not edit the spike README; the spike is deleted whole in Task 16 — cost: none.
- F14 Ruling: Task 7's Package.swift declares the generated fixtures as test resources — cost: none.
- Extra Ruling: HelperCalendar::discover() file I/O on the *core* thread at startup is allowed; the spec forbids I/O on the main (render) thread only — cost: none.

## Execution

- Task 1 dispatched (Sonnet), BASE a028516.
- Task 1: implementer DONE, commit 02fca67 (a028516..02fca67).
- Ruling (Bryan, 2026-12-04): run up to 5 agents in parallel. This overrides the SDD "never parallel implementers" rule. Each parallel implementer works in its own worktree/branch cut from 02fca67 (../lestuds-m9-t2, -t4, -t6, -t7); the controller merges back into m9-swiftui in the order 6 → 7 → 2 → 4 and resolves textual conflicts in app/mod.rs. Task 3 waits for Task 2 (key routing). Cost if wrong: merge conflicts in the app module.
- Wave 1 dispatched in parallel: Tasks 2, 4, 6, 7 (Sonnet), base 02fca67; Task 1 review running.
- Task 1: complete (commits a028516..02fca67, review clean, Approved; 11 Minor).
  Routed minors: runtime.rs #1 spawn failures → fatal, #2 stop() must not block on workers (detach/bounded, per F5), #3 cap drain batch at 256, #4 don't drop effects on serialise error → Task 6. #5 Key discards KeyAction → Task 2. #6 navigate while in Reader → Task 3. #7 BackupDaily snapshot error, #8 flush_reader_on_close error, #9 backup/settings/poll test gaps → Task 4. #10 coalescing test timing → Task 6 (runtime owner).
- Wave 1 implementer agents: T6 aa3ac24d9df6a0903 (../lestuds-m9-t6), T7 a63c25cd2a64f9e11 (../lestuds-m9-t7), T2 a6808286fec01199d (../lestuds-m9-t2), T4 a16aeccd4ace2af73 (../lestuds-m9-t4). Each task still gets its own Sonnet review before merging.
- Ruling (Bryan, 2026-12-04): may exceed 5 agents when work is parallelisable. Tasks 3 and 5 start now from 02fca67 in ../lestuds-m9-t3 and ../lestuds-m9-t5. Merge order becomes 6 → 7 → 2 → 4 → 3 → 5; Task 3's key wiring is reconciled with Task 2 at merge. Cost if wrong: merge rework in app/.
- Wave 1b implementer agents: T3 a8198f7531afb01ae (../lestuds-m9-t3), T5 af9281ffc241385e5 (../lestuds-m9-t5).
- Task 6: implementer DONE_WITH_CONCERNS, commit 41e02ce on m9-t6. stop_without_window_closing_flushes is #[ignore]d until Task 3 lands; un-ignore at T3 merge. Fatal-before-handle contract sent to T7.
- Task 6 review: Approved with 2 Important → fix round 1 (resume implementer).
- Task 6: minor (deferred): job_panicked only releases Backup* labels; others keep busy state.
- Task 6: minor (deferred): header/safety docs don't say send/stop must be serialised, double-stop is UB, stop from inside callback deadlocks — Task 7 must serialise calls on the main actor and never stop from the callback.
- Task 6: minor (deferred): fatal push before start returns is not in the header; a panic in start after AppCore::start leaks a core.
- Task 6: minor (deferred): a panic on the core thread itself pushes no fatal.
- Task 6: minor (deferred): GPUI still in the ffi link until Task 16; confirm native-static-libs at Task 7 link (plan-mandated).
- Task 6: minor (deferred): no-op `effects.extend([])` in effects_survive_a_serialisation_failure.
- Task 6: minor (deferred): header test checks header text only, not #[no_mangle] names (plan-mandated).
- Task 3: implementer DONE_WITH_CONCERNS, commit 93e425a on m9-t3 (no observed RED: tests written after code).
  MERGE NOTES (T2+T3 integration): Task 2's dispatch must call `state.reader_action(action, now)` (returns Some(Output) for CloseReader, CloseReaderToInbox, SearchPalette, SearchActivate, SearchComplete, ReaderFont{Smaller,Larger}, ReaderWidth{Narrower,Wider}); in the palette branch also push save_progress_job for take_deferred_progress_write(). Paste routing calls paste_search(&text) when the palette is open. De-duplicate: Restore/set_restore block (flow_reader.rs), ToggleSearch handling, open_detail_from_palette vs T2's open_detail. Un-ignore T6's stop_without_window_closing_flushes once reader flows are merged.
- Task 6: fix round 1 commit c250420 (41e02ce..c250420); flush test still ignored with reason, needs T3 OpenItem/ReaderScrolled handling; scoped re-review dispatched. Task 3 review dispatched.
- Task 6: fix round 1/5 (2 addressed, 0 open; commits 41e02ce..c250420). Re-review clean.
- Task 6: complete (commits 02fca67..c250420, review clean). Merged into m9-swiftui (fast-forward).
- Task 2: implementer DONE_WITH_CONCERNS, commit 0b514e6 on m9-t2.
  MERGE NOTES: keys.rs `dispatch` has explicit no-op arms for CloseReader*, Review*, Search*, ReaderFont/Width* → replace with T3's `reader_action` and T4's review handlers. T2 added `BeginEdit{Port}` (dedupe with T4). T4 should reuse `AppState::deny_pairing` for PairingDeny. Detail pointer commands (DetailBack/Save/MarkConsumed/OpenExternal) unwired → check T4 (detail writes) / T11. OpenItem/Complete/Snooze/Move accept bench rows only.
- Task 3: review Approved, 0 Critical/Important. Complete (commits 02fca67..93e425a, review clean) — merges after Task 2 via the T2+T3 integration step.
- Task 3: minor (deferred → T2+T3 integration): no test for stale palette result drop; key-driven SearchActivate/SearchComplete/Submit{Search} untested until wired; reader_scrolled passes NaN through clamp (guard with is_finite).
- Task 3: minor (deferred): search_complete clears restore even when complete fails (unrecorded deviation); test noise (`let _ = seeded.video`, weak `end == start`).
- Task 2: review Approved, 0 Critical/Important. Complete (commits 02fca67..0b514e6, review clean).
- Task 2: minor (deferred): triage_batch_from_pointer_respects_the_submit_guard doesn't test the guard (rename or add case); detail_mark_consumed / detail_open_external / PositionHint+Pages writes untested; detail_job `#[allow(unused_self)]`; submit_url one-line wrapper.
- Task 2: merge checklist: ⌘V in Settings → settings_paste_command (T4), in palette → paste_search (T3); reader complete/snooze rely on ReaderScrolled keeping record_scroll current.
- Ruling: merge order is by completion, not fixed. T2+T3 merge now via one integration agent (Sonnet) in the main worktree; T7, T4, T5 merge as they finish — cost: none.
- Task 4: implementer DONE_WITH_CONCERNS, commit 4fbbafc on m9-t4.
  MERGE NOTES (T4 into m9-swiftui after T2+T3): wire ToggleSectionFocus (Settings lane star) to T2's spawn_focus/focus_toggle_request; mod.rs fall-through `other => self.handle_service_command(other, now)`, RunPoll tick arm, AppDeps/AppState fields, tests/support deps() gains `opener`; T2's Paste arm must reach an active section-command field (settings_paste_command); replace T2's Review* no-op key arms with T4 handlers; dedupe BeginEdit{Port} and use AppState::deny_pairing for PairingDeny; detail pointer commands (DetailBack/Save/MarkConsumed/OpenExternal) — check T4 wiring vs T2 flows; move detail tests out of crate once openItem exists. rusqlite added as dev-dep.
- Task 4 review: Needs fixes — 2 Important (shutdown flush error still swallowed; BackupDaily snapshot-error branch untested). Fix round 1 dispatched (resume implementer), plus redacting Debug for Effect::CopyText.
- Task 4: minor (deferred): /bin/sleep-based poll test may flake on slow machines; chmod tests assume non-root without skip; ChangePoll/settings failure wording differs from GPUI; check rusqlite dev-dep version matches store's (no duplicate bundled sqlite).
- Task 5: implementer DONE_WITH_CONCERNS, commit e72531f on m9-t5 (no clean RED). MERGE NOTES: view/reader.rs reader_restore() returns None until wired to T3's restore bookkeeping (add open/close assertion at merge). Wire shapes sent to T7.
- Task 5 review: Needs fixes — 1 Important (DetailCard save_label not camelCase; camelCase test too narrow). Ruling: the `#[doc(hidden)] pub *_for_test` hooks violate F12 → included in fix round 1. Fix round 1 dispatched (resume implementer).
- Task 5: minor (deferred → T8 Bench): BenchView lacks "Next lane" label and the "1–4" chip next to the moment label (GPUI bench.rs:417/444) — add label fields so Swift hardcodes no copy.
- Task 5: minor (deferred): tokenDisplay duplicates tokenTail; ReviewView.choose_lane_caption always populated; reader_view/detail_view clone whole documents on every view_state() (perf); reader restore test only asserts is_none until merge wires T3.
- Task 7: implementer DONE_WITH_CONCERNS, commit 447c811 on m9-t7. MERGE NOTES: run `just swift` after ffi is present; quit waits 3 s fallback until windowClosing pushes closed (T3 R7) — recheck after merge; re-bless fixtures + model per-screen ViewState after T5 merges (screen tasks); tracking_em is a table in theme_swift.rs not a TypeStyle field.
- Integration T2+T3: merged into m9-swiftui (c9d035b merge t2, 129efa3 merge t3 with conflicts, 2ae1061 wiring + tests + ffi flush test un-ignored). Palette complete is ⌘/Ctrl-X per controller (not ⌘D). Integration review dispatched.
- Task 5: fix round 1 commit 0af30f8 (e72531f..0af30f8); re-review dispatched.
- Integration T2+T3: review Approved (0 Critical/Important). Tasks 2 and 3 now complete on m9-swiftui (HEAD 2ae1061).
- Integration T2+T3: minor (deferred → T4 merge): keys.rs dispatch uses a `_ =>` wildcard; restore explicit KeyAction arms (exhaustiveness) when wiring Review keys.
- Integration T2+T3: minor (deferred): a_stale_palette_result_is_dropped could pass vacuously; strengthen by asserting a fresh search populates rows.
- Task 5: fix round 1/5 (2 addressed, 0 open; commits e72531f..0af30f8). Re-review clean.
- Task 5: complete (commits 02fca67..0af30f8, review clean). Integration into m9-swiftui dispatched (wire reader_restore to T3's restore/restore_token).
- Task 5: minor (deferred): the all-screens serialisation test checks populated content only for detail; it could assert is_object/is_array on the other frames. Harness duplicated in view/tests.rs vs tests/support (acceptable).
- Task 4: fix round 1 commit aafd242 (4fbbafc..aafd242); re-review dispatched. The implementer also fixed a flaky pairing_allow_and_deny (clock mismatch).
- Note: helper_calendar::a_timeout_kills_the_whole_process_group failed 2x under heavy parallel load (pre-existing test, untouched by M9); watch in final gate.
- Task 4: fix round 1/5 (3 addressed, 0 open; commits 4fbbafc..aafd242). Re-review clean.
- Task 4: complete (commits 02fca67..aafd242, review clean). Integration into m9-swiftui queued behind the T5 integration (same files, same worktree).
- Task 4: minor (deferred): pairing_allow_and_deny port-retry banner check may race an async bind (residual flake risk); unnecessary #[allow(clippy::print_stderr)] in runtime.rs.
- Task 7 review: Needs fixes, 2 Important (full-screen inset dead code; push decode failures swallowed). Ruling: R13 tracking kept as a name-keyed table in theme_swift.rs; add a completeness test plus heading/caps assertions. Fix round 1 dispatched (resumed the implementer).
- Task 7: minor (deferred → T15/T17): add a Rust-generated all-commands fixture to catch Swift↔Rust tag drift (only 3 of ~60 tags tested; Rust ignores mismatches); PushBuffer coalescing depends on compact serde with effects last (test against real output after ffi merge); 3 s fallback path can block the main thread up to ~6 s (R7-literal); Snapshot debug flag spawns a process on the main thread; Probe observers never removed; Pressable sets an empty accessibilityIdentifier; AppleActionOnDoubleClick "Fill" is ignored.
- Integration T5: merged (5b08226 no conflicts, 39b5e4d restore wiring + tests, 4a3127a report). Review folded into the T4 integration review. Open: Settings Port and section-command SetText unhandled until T4 merges.
- Integration T4 dispatched (base 4a3127a).
- Task 7: fix round 1 commits bb857b4, 4b752b1 (447c811..4b752b1); re-review dispatched.
- Task 7: fix round 1/5 (3 addressed, 0 open; commits 447c811..4b752b1). Re-review clean.
- Task 7: complete (commits 02fca67..4b752b1, review clean). Merge into m9-swiftui after the T4 integration finishes (same worktree); then re-bless fixtures and model per-screen ViewState in Swift.
- Task 7: minor (deferred): Command.json compiled into the library (move to the test target or #if DEBUG); fullscreen state written from viewDidMoveToWindow could warn "modifying state during view update"; use willEnter/willExit full screen for a smoother inset.
- Integration T4: merged (408e4fe merge+wiring, 6ec6d73 report). Combined T4+T5 integration review dispatched; T7 merge dispatched in parallel.
- Ruling (screen wave): scripts/parity-home.sh is pulled out of Task 8 into a pre-step (run right after the T7 merge) and takes a port argument (default 8799), so Tasks 8–14 can run in parallel. Each screen task uses its own throwaway home and port: T8 8801, T9 8802, T10 8803, T11 8804, T12 8805, T13 8806, T14 8807. All of them edit RootView's switch; the controller reconciles that at merge. Cost if wrong: merge rework in RootView.
- Integration T4+T5: review Approved (0 Critical/Important). Tasks 4 and 5 complete on m9-swiftui (HEAD 6ec6d73).
- Integration T4+T5: minor (deferred → T16 cleanup): a stale doc line "deny_pairing: synchronous" sits on paste_settings_command in flow_services.rs (move it to pairing_deny); the Paste arm in reader_command is unreachable (keys::paste runs first); the restore token is constant while the reader is open, so Swift must dedupe by token (T10).
- Integration T7: merged (3a18f9a, ce53bec). Quit 0.087 s (was 3.27). 65-command fixture, no tag drift. Review dispatched; parity-home pre-step dispatched.
- Integration T7: review Approved (0 Critical/Important). Task 7 complete on m9-swiftui (HEAD ce53bec + pending parity-home commit).
- Ruling: closed Swift enums throw on an unknown Rust variant. This is kept strict: same-repo builds ship together, and a loud decode failure (now counted and logged) beats a silent fallback. Cost if wrong: a dropped push if versions ever skew.
- Integration T7: minor (deferred): no banner fixture (→ T14 should add a real banner frame); fixture port/Priority rewrites are position-based.
- Screen wave dispatched from a1792b8: T8..T14 in ../lestuds-m9-t8..t14 (ports 8801..8807). Common instructions: screen-common.md.
- Screen agents: T8 a34e209c51ad73913, T9 a208dd530aa8d4e23, T10 ae1d8a15d8e97b81f, T11 a1166c1166b82d7fa, T12 aabc657edb7c97f48, T13 ac2bed17ce633cead, T14 a77c174aeb4f2dead. parity-home gaps: no focused lane, no reading item, no book total pages, no project notes (created through the app UI by the screen tasks).
- Screen wave implementers done: T8 d7f6d38, T9 f9c9abd, T10 4a5793f+a72de08, T11 adc27c0+549585d, T12 1777b8f, T13 467ca77+4e83dbd, T14 8b4178c. Live GPUI parity was mostly impossible (no Accessibility permission for synthetic input).
- Ruling (Bryan, 2026-12-04): Bryan is granting Accessibility. Parity is re-done as ONE sequential parity pass after all screens merge (both apps, every screen, light and dark), not per screen, to avoid window and focus contention. Per-screen code reviews run now in parallel.
- Screen reviewers (session restarted mid-review; resumed): T8 a0db9849847bd18cd, T9 a194f797ec8598e79, T10 ade541312cd821e6a, T11 a359a8474def225f7, T12 a9a53886dfb4f115f, T13 a83af3ef45a728c64, T14 a647e45ca3ea11d20.
- Task 9 review: Needs fixes, 2 Important (Swift literals "No lanes yet." and "Triage → lane" must come from Rust). Fix round 1 dispatched (resumed the implementer), with stronger mapping tests.
- Task 9: minor (deferred → parity pass): column maxWidth 1040+80 vs GPUI's border-box 1040, so it renders 80 px wider. Rows are onTapGesture (no button trait or pressed fill). ForEach keyed by lane name could collide.
- Task 14 review: Needs fixes, 2 Important (palette and pairing copy hard-coded in Swift; select-all on refocus). Ruling: fix the closed.json fixture leak from pairing-error in this round (it would make every screen's bless diff conflict). Fix round 1 dispatched.
- Task 14: minor (deferred → parity pass): the palette list can flash collapsed for one frame (contentHeight starts at 0); tests don't cover .search key routing, scrim click swallowing, or × hidden while busy. The esc chip and × glyph stay in Swift as legend and icon glyphs (ruling).
- Task 10 review: Needs fixes, 3 Important (keyboard scroll not reported; restore give-up counts transitional callbacks; the last throttled value is lost on exit). Ruling (R11): forward all hrefs to Rust instead of Swift's safeURL. Fix round 1 dispatched.
- Task 10: minor (deferred → parity pass): scroll position not reset when the reader switches articles in place; heading 20/18 and code 14 pt in Swift (brief-assigned); the fixture test only checks counts; check textSelection vs link clicks live; ScrollGeometry insets may be subtracted twice (zero today).
- Ruling (copy, all screens): every user-visible string comes from Rust ViewState, including brief-listed labels ("UP NEXT", button labels, card titles, help, empty copy). Only key-legend chips (↵ x s f u esc 1–4) and icon glyphs (× ★ ← ↑ ↓) may stay in Swift. Applied to T8, T9, T11, T12, T13 and T14 fix rounds. Why: one source of copy, and the spec says Swift does no logic. Cost: more Rust label fields and fixture churn.
- Ruling (Kit): T12 adds an additive `small` variant to Kit SegTrack/Segment; T13 adds an additive `compact` variant to FieldBox. No other shared-Kit edits in this round. T13's Reader size/width segments switch to `small` after merge (parity pass).
- Task 8 review: Needs fixes, 1 Important (URL field focus sync steals focus and desyncs editing) + copy ruling. Minor (deferred → parity pass): the focus ring is drawn as padded rects, not a shadow, and Kit has no FocusRing helper; selected-row controls sit on a second line instead of inline-wrapping; heading and rows don't wrap; LaneTabFace has no pressed fill; lane ids use the name; PlaceChoice failure is dropped; the placeholder shows while focused.
- Task 11 review: Needs fixes, 1 Important (adopt-on-blur 549585d overrides R9; gate on revision or revert) + copy ruling. Minor (deferred): accessibility id naming; ForEach by offset; thin tests; Tab within one push of click-focus.
- Task 12 review: Needs fixes, 1 Important (lane filter must use the small segment variant) + copy ruling. Minor (deferred): empty-state padding p_6 and default size; link text composed in Swift; thin tests. Cards without hover match GPUI (no finding).
- Task 13 review: Needs fixes, 1 Important (≈40 Settings strings as Swift literals) + compact FieldBox per the Kit ruling. Minor (deferred → parity pass): banner type and padding; focus on re-entry when editing is already true; frame width 1120 vs 1040 border-box (same as T9).
- Task 10: fix round 1 commit a2b46cb (a72de08..a2b46cb); re-review dispatched.
- Task 10: fix round 1/5 (4 addressed, 1 new Important: give-up then late layout reports 0 and overwrites progress; plus a Minor transient 0 from restoredOffset being consumed by an unrelated callback). Fix round 2 dispatched (resumed the implementer).
- Task 14: fix round 1 commit d0052c1 (8b4178c..d0052c1); caret placement needs a live check in the parity pass; re-review dispatched.
- Task 14: fix round 1/5 (2 addressed, 1 open: caretToEnd on every query echo breaks editing mid-query). Fix round 2 dispatched.
- Task 9: fix round 1 commit 4608e24 (f9c9abd..4608e24); re-review dispatched.
- Task 10: fix round 2 commit db14b31 (a2b46cb..db14b31); re-review dispatched.
- Task 9: fix round 1/5 (3 addressed, 0 open; commits f9c9abd..4608e24). Re-review clean.
- Task 9: complete (commits a1792b8..4608e24, review clean). Ready to merge in the screen merge.
- Task 9: minor (deferred): no Swift decode test for LanePickerState.emptyMessage (fixture picker is null); pre-existing "Study" fallback in triage_lanes with zero lanes sends a triage to a lane that may not exist.
- 2026-12-04: Bryan resolved input-automation permission on macOS 27.2.1; verified System Events access works (frontmost query returns Rex, was error -25211). Parity pass can drive both apps.
- Task 10: fix round 2/5 (2 addressed, 0 open; commits a2b46cb..db14b31). Re-review clean.
- Task 10: complete (commits a1792b8..db14b31, review clean). Ready for the screen merge.
- Task 10: minor (deferred → parity pass): the 0.5 pt threshold compares against the previous callback, so the deceleration tail never accumulates (error of 1–2 pt); offset changes that coincide with a size change are dropped; the restore isn't re-corrected if content grows after it lands (images/fonts); no threshold-boundary test.
- Task 14: fix round 2 commit 79888bc (d0052c1..79888bc); shared TextFieldModel.adopt now returns Bool, so check @discardableResult for the T8/T11 merge; re-review dispatched.
- Task 12: fix round 1 commit f44a84e (1777b8f..f44a84e); Kit SegSize added; re-review dispatched.
- Task 14: fix round 2/5 (1 addressed, 0 open; commits d0052c1..79888bc). Re-review clean. adopt is @discardableResult.
- Task 14: complete (commits a1792b8..79888bc, review clean). Caret behaviour → live check in the parity pass.
- Task 8: fix round 1 commit 823738c (d7f6d38..823738c); re-review dispatched.
- Task 11: fix round 1 commit 82ba501 (549585d..82ba501); adds TextFieldModel.adoptOnBlur (merge with T14's adopt→Bool) and a top-level ViewState.detailEmpty (every fixture gains detailEmpty: null). Re-review dispatched.
- Ruling (merge): generated fixtures are never hand-merged. On conflict, take either side and re-bless from the merged Rust code; Theme.swift likewise. Cost: none.
- Task 12: fix round 1/5 (3 addressed, 0 open; commits 1777b8f..f44a84e). Re-review clean.
- Task 12: complete (commits a1792b8..f44a84e, review clean). Kit SegSize (regular/small) added, with defaults unchanged.
- Task 8: fix round 1/5 (2 addressed, 0 open; commits d7f6d38..823738c). Re-review clean.
- Task 8: complete (commits a1792b8..823738c, review clean). CaptureStripState gains 4 required label fields, so the merge must re-bless.
- Task 8: minor (deferred → parity pass): field padding is no longer a click target, only the text area; no blur→Rust command (a pre-existing GPUI parity gap: a blurred field leaves Rust editing=true).
- Task 11: fix round 1/5 (2 addressed, 0 open; commits 549585d..82ba501). Re-review clean.
- Task 11: complete (commits a1792b8..82ba501, review clean).
- Ruling (merge): adoptOnBlur is identical to adopt(value, focused: true). At the screen merge, delete adoptOnBlur, call adopt(…, focused: true) in DetailView, keep T14's @discardableResult Bool return, and point the blur test at adopt. Removes the duplicate and the conflict.
- Task 11: minor (deferred): blur can adopt an echo of an earlier keystroke with a higher revision (same exposure as focused adopt; the pending setText corrects it); the Bench nav tab isn't highlighted on Detail (shell; parity pass).
- Task 13: fix round 1 commit 3d857ba (4e83dbd..3d857ba); re-review dispatched.
- Ruling: the compact FieldBox horizontal padding should be 8 (GPUI px_2), not 12 → fix in the parity pass (one constant). Cost: none.
- Task 13: fix round 1/5 (3 addressed, 0 open; commits 4e83dbd..3d857ba). Re-review clean.
- Task 13: complete (commits a1792b8..3d857ba, review clean).
- Task 13: minor (deferred): the substring label test is weak for short labels; some doc comments are truncated; interactive paths → parity pass.
- All screen tasks 8–14 complete. Screen merge dispatched: T8 823738c, T9 4608e24, T10 db14b31, T11 82ba501, T12 f44a84e, T13 3d857ba, T14 79888bc → m9-swiftui (base a1792b8).
- Task 15 dispatched in ../lestuds-m9-t15 from a1792b8, in parallel with the screen merge (build files only).
- Screen merge: done (7702e5b..a08dcc7 + reconcile 2a75134). 99 Swift tests pass, gate green, smoke OK. KitSmallSegment.swift duplicate removed (Reader uses SegTrack .small).
- Copy and warning sweep dispatched before the parity pass: remaining Swift literals (ReaderView, ReaderBlocks "[image: …]", Inbox "Cancel", TitleBar nav labels); main-actor isolation warnings in Swift tests; delete the unused PlaceholderView.swift.
- Task 15: implementer DONE_WITH_CONCERNS, commit 478e198 on m9-t15. Fonts are at Lestuds_LestudsKit.bundle/Contents/Resources/Fonts (macOS bundle layout). Added MACOSX_DEPLOYMENT_TARGET=26.0 to the cargo build. CI macos-26 is unverified until the PR runs. Window title and calendar status → acceptance (T17). Review dispatched.
- Task 15: review Approved (0 Critical/Important). Complete (commits a1792b8..478e198, review clean). Merge into m9-swiftui after the sweep finishes (same worktree).
- Task 15: minor (deferred): redundant swift_generated step; CI push branches lack m9-* (PR covers it); helper lookup depends on lestuds-ffi pulling lestuds-desktop's build.rs (Task 16 must keep the calendar helper build when GPUI goes).
- Sweep: da11c1d (remaining literals moved to Rust, nonisolated warning fixes, PlaceholderView deleted, CopyGuardTests). Its review is folded into the final whole-branch review.
- Ruling: Menu.swift and AppDelegate.swift text (menu items, the startup alert, "The core did not start.") stays in Swift: it is OS shell text shown before or without a Rust core. Exception: the window title must follow the channel (Lestuds vs Lestuds Dev); the parity pass verifies it.
- Task 15 merged into m9-swiftui.
- Parity pass dispatched from eaa8859 (single agent, sequential, port 8840). Checklist: parity-pass.md.
- Parity agent: ac4998537e29ca0bb.
- Parity pass: PARTIAL (the agent was stopped). Commits dd78fc0 plus a Settings port-field commit. Fixed: Bench 4, Inbox 2, Palette 1, Detail 2, Reader 1, Settings 3, plus no hyphen breaks in titles. 102 Swift tests pass. Gaps: lower Settings cards, command edit, token rotate, Review verdicts, book/project Detail, banners, full screen, resize, drag/zoom, pairing Allow, GPUI reader scroll comparison, side columns ≥1000. Quit ~0.5 s. Incident: one stray click at screen (300,300) outside the app window. Paused, asking Bryan before any further live input automation.
- Ruling (Bryan): resume the live parity pass with strict input rules (pass 2 section in parity-pass.md). A fresh agent covers the remaining gaps.
- Parity pass 2: done (6f2387f full-screen crash fix, 0fc4efb Settings, 984908d Detail). Fixed 5. Quit ~0.1 s. 51 clicks, 0 refused; 2 keystroke steps skipped (not frontmost). Gaps for the PR: GPUI pairing modal unreachable (Allow verified in Swift only); Esc with the rotate confirm open not driven; wrapped command lines sit 18 vs 22 pt apart (native field ignores lineSpacing); drag distance not measurable.
- Parity complete. Task 16 (remove GPUI) dispatched.
- Task 16: done, 08f5259 "refactor!: remove the GPUI front end". Full gate green (lestuds-cli tests passed too: port 8765 happened to be free). deny.toml: all 7 licence exceptions and the Zed git sources removed. 14 fixtures re-blessed (serde_json lost preserve_order; key order only). pin-project-lite bumped (0.2.18 yanked). settings_labels_match_the_gpui_text → settings_labels_are_all_present (labels stay pinned by fixtures). 90 provenance-only "gpui" mentions in comments and tests remain. Review folded into the final whole-branch review.
- Cleanup (Bryan asked): removed worktrees t2–t15 and their branches, the opencode m6/m7/m8 worktrees (m8 leftovers saved to ~/Developer/lestuds-m8-leftovers), main checkout target/, 5 orphaned lestuds serve. Relaunched Bryan's Lestuds.app (it had stopped at some point; cause unknown).
- Task 17: acceptance (Sonnet) and the final whole-branch review (Opus) dispatched in parallel. Base 76833974ab69b87267da6ebd5bf19eedf60d94c8.
- Task 17 acceptance: anti-goals (1)–(4) PASS (CaptureFocus flagged as borderline for the reviewer). cargo test --workspace: 1047 passed, 27 failed (lestuds-cli, token mismatch because Bryan's app is on 8765; CI is the authority). Core coverage 93.32% lines. Snapshots: Bench light/dark only (no launch flag opens other screens). DEFECT D1: dev bundle window title is "Lestuds", not "Lestuds Dev" (likely the AppDelegate literal, or windowTitle not applied) → fix wave.
- Final review (Opus): Ready to open the PR; 0 Critical, 0 Important, 8 Minor; triage table says none of the deferred minors is must-fix.
- Fix wave dispatched (one agent): D1 window title; M1 progress bar lag (push when the rounded % changes); M2 `.id(reader.id)` on ReaderContent; M3 track lastSent for the setText echo (Capture/Palette/Detail); M4 catch_unwind around state.handle → fatal push; M5 amended ruling: on the 3 s fallback path, Swift replies without calling stop (F5 amended so R2 holds); M7 Inbox ForEach by id; M8 drop effects.extend([]).
- Ruling: M6 (job_panicked only releases backup state) → follow-up; GPUI had no recovery either. Cost: a panicking job can leave a busy flag set until restart.
- Fix wave: c0e972a "fix: M9 final review fixes" (D1, M1, M2, M3, M4, M5, M8). D1 cause: AppDelegate hard-coded "Lestuds" and the menu used the process name. 108 Swift tests pass.
- Ruling: M7 not applied. TriageLaneState has no id; lane names are unique in the store (name_key UNIQUE) and triageItem sends the name. Cost if wrong: a SwiftUI identity glitch if two lanes ever shared a name (the store forbids it).
- Note: helper_calendar::a_timeout_kills_the_whole_process_group flaked about 1 in 9 locally (pre-existing, untouched by M9). Mention in the PR.
- Fix-wave scoped re-review dispatched (08f5259..c0e972a).
- Fix wave re-review: clean (all 7 addressed; 0 Critical/Important). Task 17 complete.
- Final-wave minor (follow-up): the pre-first-push window title comes from the bundle name, not Channel::display_name (two sources); a panic inside the shutdown flush is swallowed without a log.
- [x] All tasks 1–17 complete. PR opened against main, left open for Bryan (R16).
