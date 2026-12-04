# SwiftUI spike: Bench in Harbor

**Throwaway.** This answers one question: can a SwiftUI front end keep the GPUI app's look and feel? It is not the start of a port. Keeping any of it is a separate decision.

## Run it

```sh
cargo build -p lestuds-swift-bridge          # from the repo root; the Swift target links it
cd apps/swiftui-spike
swift run HarborSpike                         # fixture data
swift run HarborSpike -- --home "$LESTUDS_HOME"   # live bench, composed by Rust
```

Or install it next to the real app: `apps/swiftui-spike/bundle.sh` builds `~/Applications/Lestuds SwiftUI Spike.app`. With no flags, it reads the stable library (`~/Library/Application Support/lestuds`) when one exists. Pass `--fixtures` for the sample data.

Keys: `j`/`k` move · `1`–`4` time · `d` `p` `b` place · `/` lanes · `t` light/dark · `e` cycles the shadow method.
Flags: `--light`, `--dark`, `--shadows native|spread|layer`, `--snapshot <png>` (captures the window and quits).

The bridge only reads. It opens the database and runs core `compose`, the same ranking the desktop uses.

## What's in it

| File | Mirrors |
|---|---|
| `Theme.swift` | `crates/lestuds-desktop/src/theme.rs`: palettes, shadows, radii, type |
| `Kit.swift` | `ui.rs`: surfaces, pill buttons, segments, chips, rows, bars |
| `BenchView.swift` | `bench.rs` |
| `App.swift` | window, the 52 pt title bar, traffic lights, keys |
| `crates/lestuds-swift-bridge` | C ABI: `lestuds_bench_json`, `lestuds_free_string` |

## Findings

**1. The look carries over, and the tokens are matched more exactly than in GPUI.** See `screenshots/`. The surfaces, fonts, pills, tints and spacing match the GPUI app side by side. SwiftUI also does three things GPUI can't:

- letter-spacing (`tracking`), so `UP NEXT` and the display title get the spec's ±em values;
- exact line heights (`.lineHeight(.exact(points:))`). This needs macOS 26 or later.
- a real inner shadow for the dark highlight (`inset 0 1 0`), where GPUI uses a 1 px strip.

**2. Shadow spread: solved in plain SwiftUI, without AppKit.** SwiftUI `.shadow` has no spread. The fix is to draw each token layer from a hidden caster shape inset by the spread, so only its shadow shows. Measured below the hero card at 2×, with the browser's CSS `box-shadow` as the reference (ground is about 245):

| Distance below card (px) | 1 | 9 | 17 | 33 | 49 | 61 |
|---|---|---|---|---|---|---|
| CSS reference | 225 | 235 | 239 | 242 | 244 | 245 |
| SwiftUI + inset caster | 226 | 236 | 240 | 242 | 245 | 245 |
| CALayer `shadowPath` | 226 | 236 | 239 | 242 | 245 | 245 |
| SwiftUI `.shadow`, no spread | 222 | 231 | 235 | 238 | 242 | 243 |
| GPUI today | 228 | 234 | 236 | 239 | 241 | 242 |

The inset caster and CALayer are the same within one level, and both track CSS within about 2. GPUI's shadow is itself off-spec (longer and darker).

**3. Window chrome needs a small amount of AppKit.** A transparent, full-size title bar with the traffic lights at (14, 19) works, but:

- SwiftUI's `WindowGroup` did not reopen a window after the first launch of the unbundled binary. The spike creates an `NSWindow` with an `NSHostingView` instead, which is deterministic.
- AppKit resets the traffic lights whenever it lays out the title bar again, so the position has to be reapplied on layout. This is the most fragile part of the spike.
- One gain: the whole 52 pt bar drags the window (`WindowDragGesture`). The GPUI app could only drag from the native 28 pt strip (ruling R4).

**4. The bridge works, but the GPUI-free logic is in the wrong crate.** Swift showed the same ranking and lane counts as the GPUI app on the same database. Two changes would be needed for a real port:

- **The controller has to move.** `Controller` and `DesktopService` have no GPUI dependency but live in `lestuds-desktop`, which depends on GPUI on macOS. A port would move them into their own crate, such as `lestuds-session`. The spike went around this by calling store and core directly.
- **The bridge needs an exemption from the `unsafe` ban.** `extern "C"` and `#[no_mangle]` need `unsafe_code`, which the workspace forbids. The bridge crate carries its own `[lints]`. UniFFI would need the same exemption, since its generated code is unsafe too. A real port should make this a recorded ruling, limited to that one crate.

**5. Threading stays clean.** The bridge call runs in `Task.detached`, and the decoded result comes back on `@MainActor`. That keeps the rule against database work on the render thread without any extra machinery.

## Not covered by the spike

The reader (`NSTextView`, TextKit 2), text input and IME, the ⌘K overlay, the other screens, write actions over the bridge, live updates (the `ChangeInbox` push), and packaging Swift checks into `just gate`.
