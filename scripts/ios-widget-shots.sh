#!/usr/bin/env bash
# Render the widget's views (every family, light and dark) to target/ios-shots/widget-*.png.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
mkdir -p "$root/target/ios-shots"
cd "$root/apps/ios/LestudsMobileKit"
TEST_RUNNER_LESTUDS_SHOT_DIR="$root/target/ios-shots" xcodebuild -scheme LestudsMobileKit-Package \
    -destination 'platform=iOS Simulator,name=iPhone 17' -derivedDataPath ../../../target/ios-dd-pkg \
    -only-testing:LestudsMobileKitTests/WidgetRenderTests test -quiet
