#!/usr/bin/env bash
# Print an xcodebuild -destination for an available iPhone simulator.
#
#   xcodebuild ... -destination "$(scripts/ios-sim-destination.sh)" test
#
# Prefers "iPhone 17" (what the project is developed on), else the first available iPhone of the
# newest iOS runtime. Reads `xcrun simctl list devices available`, so it works on a CI image whose
# simulators differ from a laptop's. Exits non-zero when there is no iPhone simulator.
set -euo pipefail
xcrun simctl list devices available -j | python3 -I -c '
import json, sys
devices = json.load(sys.stdin)["devices"]
found = []
for runtime, items in devices.items():
    if "iOS" not in runtime:
        continue
    # "com.apple.CoreSimulator.SimRuntime.iOS-26-3" -> (26, 3)
    version = tuple(int(part) for part in runtime.rsplit("iOS-", 1)[-1].split("-") if part.isdigit())
    for item in items:
        if item.get("isAvailable", True) and item["name"].startswith("iPhone"):
            found.append((item["name"] == "iPhone 17", version, item["name"], item["udid"]))
if not found:
    sys.exit("no available iPhone simulator (xcrun simctl list devices available)")
found.sort(reverse=True)
print("platform=iOS Simulator,id=" + found[0][3])
'
