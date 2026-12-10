#!/usr/bin/env bash
# Build a Lestuds .app bundle for a channel and optionally install it.
#
#   scripts/bundle.sh <stable|dev> [--install]
#
#   LESTUDS_CLOUD_CONTAINER=iCloud.dev.lestuds scripts/bundle.sh stable   # names the iCloud container
#
# iCloud sync is off unless the Info.plist key LestudsCloudContainer names a CloudKit container
# (R5). It is empty by default, and an empty build never touches CloudKit. Setting the variable
# only names the container. Actually syncing needs a build that is signed for it, which this
# script does not do (it signs ad hoc): an Apple Developer team, an App ID with the iCloud
# (CloudKit) and Push Notifications capabilities, the container created in the developer portal,
# and a provisioning profile for the app. Sign with that team's identity instead of `-s -`, embed
# the profile as Contents/embedded.provisionprofile, and sign with entitlements holding
#   com.apple.application-identifier, com.apple.developer.team-identifier,
#   com.apple.developer.aps-environment (macOS spells it with the com.apple.developer. prefix;
#   bare `aps-environment` is the iOS key) = development or production,
#   com.apple.developer.icloud-services = [CloudKit] and
#   com.apple.developer.icloud-container-identifiers = [<the container>].
# A Developer ID build (outside the Mac App Store) also needs
#   com.apple.developer.icloud-container-environment = Production
# or the app talks to CloudKit's development environment, not production. The app checks the
# container and CloudKit-service entitlements before it creates a CKContainer; it cannot check
# the other keys, so a missing one shows up as sync that never receives pushes or reaches the
# wrong environment.
# Without those entitlements the app shows "This build is not signed for iCloud" and stays
# offline (CKContainer(identifier:) would crash the process, so the app checks first).
#
# Uses the Rust toolchain, SwiftPM (apps/macos) and macOS built-ins (sips, iconutil, plutil,
# codesign). The bundle is ad-hoc signed, not notarized. The icon is the committed
# 1024 PNG from crates/lestuds-desktop/assets/icon (regenerate: scripts/render-icons.sh).
set -euo pipefail

channel="${1:-}"
install=0
[[ "${2:-}" == "--install" ]] && install=1
case "$channel" in
    stable) name="Lestuds"; bundle_id="dev.lestuds.Lestuds" ;;
    dev) name="Lestuds Dev"; bundle_id="dev.lestuds.Lestuds.dev" ;;
    *) echo "usage: $0 <stable|dev> [--install]" >&2; exit 2 ;;
esac

cloud_container="${LESTUDS_CLOUD_CONTAINER:-}"
[[ "$cloud_container" =~ ^[A-Za-z0-9._-]*$ ]] || { echo "LESTUDS_CLOUD_CONTAINER may hold only letters, digits, '.', '_' and '-'" >&2; exit 2; }

root="$(cd "$(dirname "$0")/.." && pwd)"
target="${CARGO_TARGET_DIR:-$root/target}"
version="$(awk '/^\[workspace.package\]/{f=1;next} /^\[/{f=0} f && /^version *=/{gsub(/"/,"",$3); print $3; exit}' "$root/Cargo.toml")"
[[ -n "$version" ]] || { echo "workspace version not found" >&2; exit 1; }

echo "==> building $name $version (channel $channel)"
# lestuds-ffi depends on lestuds-desktop, whose build script compiles the calendar helper.
# MACOSX_DEPLOYMENT_TARGET keeps the staticlib objects at the app's 26.0 minimum (no ld warnings).
(cd "$root" && LESTUDS_CHANNEL="$channel" CARGO_TARGET_DIR="$target" MACOSX_DEPLOYMENT_TARGET=26.0 \
    cargo build --release -p lestuds-ffi)
# The build script's OUT_DIR is release/build/lestuds-desktop-<hash>/out (older cargo) or
# release/build/lestuds-desktop/<hash>/out (newer cargo layout); take the newest helper.
helper="$(ls -t "$target"/release/build/lestuds-desktop*/out/lestuds-calendar-helper \
    "$target"/release/build/lestuds-desktop/*/out/lestuds-calendar-helper 2>/dev/null | head -n 1 || true)"
[[ -n "$helper" && -x "$helper" ]] || { echo "calendar helper was not built (is swiftc installed?)" >&2; exit 1; }

echo "==> swift build (release)"
swift_scratch="$target/swift/$channel"
# Force a relink so the binary always carries this channel's staticlib.
rm -f "$swift_scratch/release/Lestuds"
(cd "$root" && LESTUDS_FFI_LIB_DIR="$target/release" swift build -c release \
    --package-path apps/macos --scratch-path "$swift_scratch")
binary="$swift_scratch/release/Lestuds"
resources="$swift_scratch/release/Lestuds_LestudsKit.bundle"
[[ -x "$binary" ]] || { echo "missing $binary" >&2; exit 1; }
[[ -d "$resources" ]] || { echo "missing $resources" >&2; exit 1; }

stage="$target/bundle/$channel"
app="$stage/$name.app"
rm -rf "$stage"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$binary" "$app/Contents/MacOS/Lestuds"
ditto "$resources" "$app/Contents/Resources/Lestuds_LestudsKit.bundle"
cp "$helper" "$app/Contents/MacOS/lestuds-calendar-helper"

echo "==> icon"
png="$root/crates/lestuds-desktop/assets/icon/lestuds-$channel.png"
[[ -f "$png" ]] || { echo "missing $png (run scripts/render-icons.sh)" >&2; exit 1; }
iconset="$stage/AppIcon.iconset"
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$png" --out "$iconset/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -z "$double" "$double" "$png" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/AppIcon.icns"

# Native macOS 26+ icon: compile the Icon Composer package into Assets.car so the system
# shapes it (no legacy plate) and supplies the Dark/Tinted appearances. The .icns above
# stays as the fallback for older macOS and for builds without Xcode.
icon_pkg="$root/crates/lestuds-desktop/assets/icon/Lestuds.icon"
[[ "$channel" == dev ]] && icon_pkg="$root/crates/lestuds-desktop/assets/icon/LestudsDev.icon"
icon_name=""
if xcrun --find actool >/dev/null 2>&1 && [[ -d "$icon_pkg" ]]; then
    actool_out="$stage/actool"
    mkdir -p "$actool_out"
    if xcrun actool "$icon_pkg" --compile "$actool_out" --app-icon "$(basename "$icon_pkg" .icon)" --platform macosx \
        --minimum-deployment-target 26.0 --output-partial-info-plist "$actool_out/partial.plist" \
        --include-all-app-icons >"$actool_out/log.txt" 2>&1 && [[ -f "$actool_out/Assets.car" ]]; then
        cp "$actool_out/Assets.car" "$app/Contents/Resources/Assets.car"
        icon_name="$(basename "$icon_pkg" .icon)"
    else
        echo "warning: actool failed (see $actool_out/log.txt); shipping AppIcon.icns only" >&2
    fi
else
    echo "warning: Xcode's actool not found; shipping AppIcon.icns only (legacy icon plate on macOS 26+)" >&2
fi

icon_name_key=""
[[ -z "$icon_name" ]] || icon_name_key="    <key>CFBundleIconName</key><string>$icon_name</string>"
usage="$name reads only when you are busy, never event details, to suggest how much time you have."
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleExecutable</key><string>Lestuds</string>
    <key>CFBundleIdentifier</key><string>$bundle_id</string>
    <key>CFBundleName</key><string>$name</string>
    <key>CFBundleDisplayName</key><string>$name</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>CFBundleIconFile</key><string>AppIcon</string>
$icon_name_key
    <key>LSMinimumSystemVersion</key><string>26.0</string>
    <key>LestudsChannel</key><string>$channel</string>
    <key>LestudsCloudContainer</key><string>$cloud_container</string>
    <key>LSApplicationCategoryType</key><string>public.app-category.education</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>NSPrincipalClass</key><string>NSApplication</string>
    <key>LSEnvironment</key>
    <dict>
        <!-- Return freed pages to the system instead of caching them: after browsing, the
             footprint drops from about 110 MB to about 40 MB with no measurable latency cost. -->
        <key>MallocSpaceEfficient</key><string>1</string>
    </dict>
    <key>NSCalendarsFullAccessUsageDescription</key><string>$usage</string>
    <key>NSCalendarsUsageDescription</key><string>$usage</string>
</dict>
</plist>
PLIST

echo "==> validate Info.plist"
plist="$app/Contents/Info.plist"
plutil -lint "$plist"
expect() {
    local actual
    actual="$(plutil -extract "$1" raw -o - "$plist")"
    [[ "$actual" == "$2" ]] || { echo "Info.plist $1 is '$actual', expected '$2'" >&2; exit 1; }
}
expect CFBundleIdentifier "$bundle_id"
expect CFBundleShortVersionString "$version"
expect CFBundleIconFile AppIcon
[[ -z "$icon_name" ]] || expect CFBundleIconName "$icon_name"
expect CFBundleExecutable Lestuds
expect LSMinimumSystemVersion 26.0
expect LestudsChannel "$channel"
expect LestudsCloudContainer "$cloud_container"
expect LSApplicationCategoryType public.app-category.education
expect NSHighResolutionCapable true
expect LSEnvironment.MallocSpaceEfficient 1
plutil -extract NSCalendarsFullAccessUsageDescription raw -o - "$plist" >/dev/null
plutil -extract NSCalendarsUsageDescription raw -o - "$plist" >/dev/null
[[ -x "$app/Contents/MacOS/Lestuds" ]] || { echo "missing Contents/MacOS/Lestuds" >&2; exit 1; }
[[ -x "$app/Contents/MacOS/lestuds-calendar-helper" ]] || { echo "missing calendar helper" >&2; exit 1; }
# SwiftPM's resource bundle layout depends on the toolchain: newer Xcode emits a
# macOS-style Contents/Resources/Fonts, older ones a flat Fonts. Accept either;
# --check-fonts below proves the app's own accessor finds them.
kit="$app/Contents/Resources/Lestuds_LestudsKit.bundle"
fonts="$kit/Contents/Resources/Fonts"
[[ -d "$fonts" ]] || fonts="$kit/Fonts"
[[ -d "$fonts" ]] || { echo "missing Fonts in $kit (checked Contents/Resources/Fonts and Fonts)" >&2; exit 1; }
font_count="$(find "$fonts" -name '*.ttf' | wc -l | tr -d ' ')"
[[ "$font_count" == 9 ]] || { echo "expected 9 .ttf faces in $fonts, found $font_count" >&2; exit 1; }
"$app/Contents/MacOS/Lestuds" --check-fonts || { echo "Lestuds --check-fonts failed" >&2; exit 1; }

echo "==> ad-hoc sign"
[[ -z "$cloud_container" ]] || echo "warning: LESTUDS_CLOUD_CONTAINER is set but the bundle is ad-hoc signed without iCloud entitlements; sync will report 'not signed for iCloud' (see the header)" >&2
codesign --force --deep -s - "$app"
codesign --verify --deep --strict "$app"

if [[ $install -eq 1 ]]; then
    dest_dir="$HOME/Applications"
    mkdir -p "$dest_dir"
    dest="$dest_dir/$name.app"
    # Same-volume staging next to the destination, then swap by rename.
    incoming="$dest_dir/.$name.app.incoming"
    outgoing="$dest_dir/.$name.app.outgoing"
    # A previous run may have died between the two renames: put its old copy back first.
    if [[ ! -e "$dest" && -e "$outgoing" ]]; then
        mv "$outgoing" "$dest"
    fi
    rm -rf "$incoming" "$outgoing"
    # If anything fails after the old copy is moved aside, restore it.
    restore_outgoing() {
        if [[ ! -e "$dest" && -e "$outgoing" ]]; then
            mv "$outgoing" "$dest"
        fi
    }
    trap restore_outgoing EXIT
    ditto "$app" "$incoming"
    [[ -e "$dest" ]] && mv "$dest" "$outgoing"
    mv "$incoming" "$dest"
    rm -rf "$outgoing"
    trap - EXIT
    echo "==> installed $dest"
else
    echo "==> built $app"
fi
