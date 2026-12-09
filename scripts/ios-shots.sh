#!/usr/bin/env bash
# Screenshots of the iPhone app on the booted simulator, in light or dark, into target/ios-shots/.
#
#   scripts/ios-shots.sh [light|dark] [device]
#
# Needs a debug build installed (`just ios`), and uses the DEBUG launch arguments of
# DebugLaunch (see Model/DebugSupport.swift). The home is seeded on the first launch only.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
mode="${1:-light}"
dev="${2:-iPhone 17}"
out="$root/target/ios-shots"
mkdir -p "$out"
xcrun simctl boot "$dev" 2>/dev/null || true
xcrun simctl bootstatus "$dev" -b >/dev/null
xcrun simctl ui "$dev" appearance "$mode"

# Every pass starts from a fresh install, so the demo home is seeded the same way each time.
# Without this the second pass inherits the first one's changes (the toast shot marks the top
# row done, the reader shot starts an article), and reader/detail find nothing to open.
app="$root/target/ios-dd/Build/Products/Debug-iphonesimulator/Lestuds.app"
[[ -d "$app" ]] || { echo "build the app first: just ios" >&2; exit 1; }
xcrun simctl terminate "$dev" dev.lestuds.ios 2>/dev/null || true
xcrun simctl uninstall "$dev" dev.lestuds.ios 2>/dev/null || true
xcrun simctl install "$dev" "$app"

shot() { # name, launch args...
    local name="$1"; shift
    xcrun simctl terminate "$dev" dev.lestuds.ios 2>/dev/null || true
    xcrun simctl launch "$dev" dev.lestuds.ios -LestudsSeedDemo "$@" >/dev/null
    sleep "${SHOT_WAIT:-4}"
    xcrun simctl io "$dev" screenshot "$out/$name-$mode.png" >/dev/null 2>&1
    echo "$name-$mode.png"
}

# Seed the home and give extraction time to fetch the demo articles (needs the network).
xcrun simctl launch "$dev" dev.lestuds.ios -LestudsSeedDemo >/dev/null
sleep "${SEED_WAIT:-15}"

shot now
shot now-open -LestudsMinutes 0
shot lanes -LestudsTab lanes
shot lane-detail -LestudsOpen lane
shot inbox -LestudsTab inbox
shot triage -LestudsTab inbox -LestudsPresent triage
shot search -LestudsSearch "rule"
shot reader -LestudsOpen reader
shot detail -LestudsOpen detail
shot add -LestudsPresent add
shot add-manual -LestudsPresent add -LestudsAddMode manual
shot settings -LestudsPresent settings
SHOT_WAIT=8 shot settings-sync -LestudsPresent settings -LestudsSyncDemo
shot new-lane -LestudsPresent newLane
shot lane-settings -LestudsPresent laneSettings
# Last, because it changes the library: marks the top row done.
shot toast -LestudsAction done
