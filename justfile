# The gate every task runs: formatting, lints, tests, dependency policy.
check: fmt clippy test deny swift

fmt:
    cargo fmt --all --check

clippy:
    cargo clippy --workspace --all-targets -- -D warnings

test:
    cargo test --workspace --all-features

deny:
    cargo deny check

# SwiftUI app: build the Rust staticlib, then build and test the packages. The shared package
# (LestudsSync) needs no staticlib and no iCloud account.
swift:
    cargo build -p lestuds-ffi
    rm -f apps/macos/.build/debug/Lestuds
    cd apps/macos && swift build && swift test
    cd apps/shared && swift test
    cargo test -p lestuds-desktop --test swift_generated
    cargo test -p lestuds-themegen

# The iPhone core as target/ios/LestudsMobileFFI.xcframework (device and simulator).
ios-ffi:
    scripts/build-ios-ffi.sh

# The iPhone app for the simulator: the Rust library, then the Xcode build (no signing). The empty
# LESTUDS_CLOUD_CONTAINER keeps CloudKit off: an unsigned build has no iCloud entitlement, and
# CKContainer would throw if Signing.xcconfig named a container.
ios: ios-ffi
    xcodebuild -project apps/ios/Lestuds.xcodeproj -scheme Lestuds -destination 'generic/platform=iOS Simulator' -derivedDataPath target/ios-dd CODE_SIGNING_ALLOWED=NO LESTUDS_CLOUD_CONTAINER= build

# The iPhone package's tests on an available iPhone simulator (iPhone 17 when there is one):
# decoding against fixtures from the real core, the live core, sync wiring, the capture and
# widget files, the widget's drawing. Slow (it builds the Rust library for iOS), so it is not
# part of `check`; CI runs it in the ios job.
ios-test: ios-ffi
    cd apps/ios/LestudsMobileKit && xcodebuild -scheme LestudsMobileKit-Package -destination "$(../../../scripts/ios-sim-destination.sh)" -derivedDataPath ../../../target/ios-dd-pkg test

# Run the app from source. Needs LESTUDS_HOME set to a throwaway home (see AGENTS.md).
app:
    @test -n "$LESTUDS_HOME" || (echo "set LESTUDS_HOME to a throwaway home" >&2; exit 1)
    cargo build -p lestuds-ffi
    rm -f apps/macos/.build/debug/Lestuds
    cd apps/macos && swift run Lestuds

# Chrome extension units; pure modules with Node's built-in test runner.
extension-test:
    node --test extension/tests

# The M1 acceptance path through the real binary over a loopback server.
e2e:
    cargo test -p lestuds-cli --test e2e

# The M3 capture loop: pairing, extension contract, serve/CLI, rotation, fallback.
capture-e2e:
    cargo test -p lestuds-cli --test capture_e2e

# The M4 freshness loop: configured commands -> review decisions, failures and MCP.
freshness-e2e:
    cargo test -p lestuds-api --test freshness_e2e
    cargo test -p lestuds-mcp --test freshness_e2e

# The M5 lifecycle loop: verified backup, retention, JSON and Markdown export.
lifecycle-e2e:
    cargo test -p lestuds-cli --test lifecycle_e2e

# Unused-dependency policy; part of the milestone gate.
machete:
    cargo machete

# Milestone gate only; not part of `check`, because coverage is measured per milestone.
coverage:
    cargo llvm-cov -p lestuds-core --fail-under-lines 90

# The milestone bar: formatting, lints, tests, deny, extension units, acceptance,
# the M3 capture loop, the M4 freshness loop, the M5 lifecycle loop, coverage,
# machete.
gate: check extension-test e2e capture-e2e freshness-e2e lifecycle-e2e coverage machete

# Build the stable app bundle into target/bundle/stable.
bundle:
    scripts/bundle.sh stable

# Build the dev app bundle (own bundle ID, home and port) into target/bundle/dev.
bundle-dev:
    scripts/bundle.sh dev

# Build and install the stable app into ~/Applications, replacing any older copy.
install:
    scripts/bundle.sh stable --install

# Build and install the dev app into ~/Applications, replacing any older copy.
install-dev:
    scripts/bundle.sh dev --install
