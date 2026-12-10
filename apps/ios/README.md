# Lestuds for iPhone

SwiftUI front end over the Rust mobile core (`crates/lestuds-mobile`, spec in
`docs/superpowers/specs/2026-12-09-lestuds-m10-*.md`).

## Build and run

Needs Xcode 26 and the two Rust targets: `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`.

```
just ios          # Rust library -> XCFramework, then the Xcode build for the simulator
just ios-test     # package tests on an available iPhone simulator (iPhone 17 when present)
scripts/ios-run.sh                  # build, install fresh on the booted simulator
scripts/ios-shots.sh light|dark     # screenshots of every screen into target/ios-shots/
scripts/ios-widget-shots.sh         # the widget's drawing, every family, into target/ios-shots/
swift scripts/make-ios-icon.swift   # redraw the app icon
```

`ios-shots.sh` reinstalls the app and reseeds the demo home on every pass (the seed fetches a few
real articles, so it needs the network and waits `SEED_WAIT` seconds, 15 by default). Run
`just ios` first. CI runs the same build and the package tests in the `ios` job of
`.github/workflows/ci.yml`; `scripts/ios-sim-destination.sh` picks the simulator there.

## Where the data lives

The library (`lestuds.db`, `config.json`) is in the app's private Application Support folder, never in
the App Group container: a SQLite lock held in a shared container when iOS suspends the app gets it
killed (`0xdead10cc`). The container holds only `captures/` (the share extension's drop box) and
`widget.json`. A library an earlier build left in the container moves to the private folder the first
time the app opens. A build with no App Group (unsigned) gives the share extension an error and the
widget a setup message; only the app falls back to a folder of its own, so development builds still run.

## Unsigned builds and the CloudKit container

An unsigned build (`CODE_SIGNING_ALLOWED=NO`) has no entitlements, and `CKContainer` throws without
one. Every unsigned `xcodebuild` line (`just ios`, `scripts/ios-run.sh`, CI) therefore passes
`LESTUDS_CLOUD_CONTAINER=`, which keeps CloudKit off whatever `Signing.xcconfig` says. Do the same on
any command line of yours that builds without signing once you have set a container.

`App.xcconfig` picks the entitlements file from the container: empty gives `App-Local.entitlements`
(App Group only), a name gives `App.entitlements` (adds iCloud and push). Check with
`xcodebuild -project Lestuds.xcodeproj -scheme Lestuds -showBuildSettings | grep CODE_SIGN_ENTITLEMENTS`.

Each target has a `PrivacyInfo.xcprivacy` (file timestamps, and for the app UserDefaults and system
boot time, which the Rust library's `stat` and `mach_absolute_time` use).

## iCloud sync

A build with no CloudKit container never calls CloudKit (ruling R5): Settings says "Not set up in
this build" and the library stays on the phone. To turn sync on, with a paid developer account:

1. In the developer portal, create the App IDs (`dev.lestuds.ios`, `.share`, `.widget`), the iCloud
   container `iCloud.dev.lestuds` and the App Group `group.dev.lestuds.Lestuds`. Give the app's
   App ID the iCloud (CloudKit) and Push Notifications capabilities.
2. Set `DEVELOPMENT_TEAM` and `LESTUDS_CLOUD_CONTAINER = iCloud.dev.lestuds` in
   `Config/Signing.xcconfig`. The container reaches the app's Info.plist (`LestudsCloudContainer`)
   and its entitlements.
3. Build and run on a device signed with that team (automatic signing is on). Open Settings and
   switch on "Sync with iCloud". The first run in the development environment creates the
   `Lestuds` zone and record types; deploy the schema to production from the CloudKit console
   before shipping.
4. The Mac needs the same container and a signed bundle (see the design spec). Both devices must
   use the same iCloud account.

The app registers for remote notifications only in a configured build (`LestudsAppDelegate`), the
sync engine polls for local writes every 10 seconds while the app is active, and the Settings
section (status, account, last synced, Sync now) is the shared `LestudsSync` host and copy.

`-LestudsSyncDemo` (DEBUG builds) shows that section as a signed build would, backed by an inert
engine, so the screens can be checked without an account.

## Layout

- `LestudsMobileKit/Sources/LestudsCommon`: no Rust. The generated tokens (`Theme.swift`, checked by
  `cargo test -p lestuds-themegen`), type, fonts, kind icons, the capture-file writer, the
  `widget.json` reader and the widget's drawing. The share extension and the widget link only this.
- `LestudsMobileKit/Sources/LestudsMobileKit`: the bridge (`Bridge/`), `AppModel`, the screens.
- `App/`, `ShareExtension/`, `Widget/`: the three targets of `Lestuds.xcodeproj` (hand-written; the
  source folders are synchronised, so adding a file needs no project edit).

## Debug launch arguments (DEBUG builds only)

`-LestudsSeedDemo` fills an empty home with demo lanes and items (real article links, so extraction
runs). `-LestudsAddText <text>` and `-LestudsAddSubmit` fill the Add sheet and tap Add. `-LestudsTab`, `-LestudsPresent`, `-LestudsOpen`, `-LestudsAction`, `-LestudsSearch` and
`-LestudsMinutes` put a screen on screen for screenshots; see `Model/DebugSupport.swift`.

## Fixtures

`cargo run -p lestuds-mobile --example dump_fixtures -- apps/ios/LestudsMobileKit/Tests/LestudsMobileKitTests/Fixtures`
rewrites the JSON the decoding tests read, captured from the real core.
