# Lestuds for iPhone

SwiftUI front end over the Rust mobile core (`crates/lestuds-mobile`, spec in
`docs/superpowers/specs/2026-12-09-lestuds-m10-*.md`).

```
just ios          # Rust library -> XCFramework, then the Xcode build for the simulator
just ios-test     # package tests on the iPhone 17 simulator
scripts/ios-run.sh                  # build, install fresh on the booted simulator
scripts/ios-shots.sh light|dark     # screenshots of every screen into target/ios-shots/
scripts/ios-widget-shots.sh         # the widget's drawing, every family, into target/ios-shots/
swift scripts/make-ios-icon.swift   # redraw the app icon
```

## Layout

- `LestudsMobileKit/Sources/LestudsCommon`: no Rust. The generated tokens (`Theme.swift`, checked by
  `cargo test -p lestuds-themegen`), type, fonts, kind icons, the capture-file writer, the
  `widget.json` reader and the widget's drawing. The share extension and the widget link only this.
- `LestudsMobileKit/Sources/LestudsMobileKit`: the bridge (`Bridge/`), `AppModel`, the screens.
- `App/`, `ShareExtension/`, `Widget/`: the three targets of `Lestuds.xcodeproj` (hand-written; the
  source folders are synchronised, so adding a file needs no project edit).

## Debug launch arguments (DEBUG builds only)

`-LestudsSeedDemo` fills an empty home with demo lanes and items (real article links, so extraction
runs). `-LestudsTab`, `-LestudsPresent`, `-LestudsOpen`, `-LestudsAction`, `-LestudsSearch` and
`-LestudsMinutes` put a screen on screen for screenshots; see `Model/DebugSupport.swift`.

## Fixtures

`cargo run -p lestuds-mobile --example dump_fixtures -- apps/ios/LestudsMobileKit/Tests/LestudsMobileKitTests/Fixtures`
rewrites the JSON the decoding tests read, captured from the real core.
