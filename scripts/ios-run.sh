#!/usr/bin/env bash
# Build the iPhone app for the simulator, install it fresh and leave it ready for ios-shots.sh.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
dev="${1:-iPhone 17}"
cd "$root"
xcodebuild -project apps/ios/Lestuds.xcodeproj -scheme Lestuds -destination 'generic/platform=iOS Simulator' \
    -derivedDataPath target/ios-dd CODE_SIGNING_ALLOWED=NO LESTUDS_CLOUD_CONTAINER= build -quiet
xcrun simctl boot "$dev" 2>/dev/null || true
xcrun simctl bootstatus "$dev" -b >/dev/null
xcrun simctl uninstall "$dev" dev.lestuds.ios 2>/dev/null || true
xcrun simctl install "$dev" target/ios-dd/Build/Products/Debug-iphonesimulator/Lestuds.app
