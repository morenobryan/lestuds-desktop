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
shot() { # name, launch args...
    local name="$1"; shift
    xcrun simctl terminate "$dev" dev.lestuds.ios 2>/dev/null || true
    xcrun simctl launch "$dev" dev.lestuds.ios -LestudsSeedDemo "$@" >/dev/null
    sleep "${SHOT_WAIT:-4}"
    xcrun simctl io "$dev" screenshot "$out/$name-$mode.png" >/dev/null 2>&1
    echo "$name-$mode.png"
}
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
shot toast -LestudsAction done
shot settings -LestudsPresent settings
shot new-lane -LestudsPresent newLane
shot lane-settings -LestudsPresent laneSettings
