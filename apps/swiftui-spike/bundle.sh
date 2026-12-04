#!/usr/bin/env bash
# SPIKE: build "Lestuds SwiftUI Spike.app" into ~/Applications.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$here/../.."
dest="${1:-$HOME/Applications}"
app="$dest/Lestuds SwiftUI Spike.app"

(cd "$root" && cargo build --release -p lestuds-swift-bridge)
# The Swift linker flags point at target/debug; give it the release archive there.
mkdir -p "$root/target/debug"
cp "$root/target/release/liblestuds_swift_bridge.a" "$root/target/debug/liblestuds_swift_bridge.a"
(cd "$here" && swift build -c release)
bin="$(cd "$here" && swift build -c release --show-bin-path)"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin/HarborSpike" "$app/Contents/MacOS/HarborSpike"
cp -R "$bin/HarborSpike_HarborSpike.bundle" "$app/Contents/Resources/"

iconset="$(mktemp -d)/AppIcon.iconset"
mkdir -p "$iconset"
src="$root/crates/lestuds-desktop/assets/icon/lestuds-dev.png"
for size in 16 32 128 256 512; do
  sips -z $size $size "$src" --out "$iconset/icon_${size}x${size}.png" >/dev/null
  sips -z $((size * 2)) $((size * 2)) "$src" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/AppIcon.icns"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Lestuds SwiftUI Spike</string>
  <key>CFBundleDisplayName</key><string>Lestuds SwiftUI Spike</string>
  <key>CFBundleIdentifier</key><string>dev.lestuds.swiftui-spike</string>
  <key>CFBundleExecutable</key><string>HarborSpike</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.0.1-spike</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>26.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
codesign --force --deep --sign - "$app" >/dev/null 2>&1
echo "$app"
