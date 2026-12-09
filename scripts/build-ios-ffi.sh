#!/usr/bin/env bash
# Build the iPhone core into target/ios/LestudsMobileFFI.xcframework.
#
#   scripts/build-ios-ffi.sh
#
# Builds the release staticlib of crates/lestuds-mobile-ffi for a device (aarch64-apple-ios)
# and for the Apple-silicon simulator (aarch64-apple-ios-sim), then wraps both with the C
# header and the module map (module LestudsMobileFFI) into one XCFramework. The iOS app
# links it as a binary target. Needs the two Rust targets (`rustup target add
# aarch64-apple-ios aarch64-apple-ios-sim`) and Xcode's command line tools.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
target="${CARGO_TARGET_DIR:-$root/target}"
out="$target/ios"
framework="$out/LestudsMobileFFI.xcframework"
include="$root/crates/lestuds-mobile-ffi/include"
lib="liblestuds_mobile_ffi.a"

# The iOS floor of the app (iOS 26); keeps object files at it, so the linker stays quiet.
export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-26.0}"

for triple in aarch64-apple-ios aarch64-apple-ios-sim; do
    echo "==> building lestuds-mobile-ffi for $triple"
    (cd "$root" && CARGO_TARGET_DIR="$target" cargo build --release -p lestuds-mobile-ffi --target "$triple")
    [[ -f "$target/$triple/release/$lib" ]] || { echo "missing $target/$triple/release/$lib" >&2; exit 1; }
done

# One headers folder for both slices: the header and the module map, nothing else.
headers="$out/headers"
rm -rf "$headers" "$framework"
mkdir -p "$headers"
cp "$include/lestuds_mobile.h" "$include/module.modulemap" "$headers/"

echo "==> creating $framework"
xcodebuild -create-xcframework \
    -library "$target/aarch64-apple-ios/release/$lib" -headers "$headers" \
    -library "$target/aarch64-apple-ios-sim/release/$lib" -headers "$headers" \
    -output "$framework"

echo "==> done: $framework"
