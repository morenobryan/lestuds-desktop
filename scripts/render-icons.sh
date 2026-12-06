#!/usr/bin/env bash
# Render the app-icon SVGs to 1024x1024 PNGs with macOS Quick Look (qlmanage).
# Quick Look keeps the filters, gradients and clip paths and a transparent outside;
# commit the PNGs so scripts/bundle.sh never depends on this step.
set -euo pipefail
dir="$(cd "$(dirname "$0")/.." && pwd)/crates/lestuds-desktop/assets/icon"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
for svg in "$dir"/lestuds-*.svg; do
    qlmanage -t -s 1024 -o "$tmp" "$svg" >/dev/null 2>&1
    mv "$tmp/$(basename "$svg").png" "${svg%.svg}.png"
done
for png in "$dir"/lestuds-*.png; do
    [[ "$(sips -g pixelWidth -g pixelHeight "$png" | awk '/pixel/{printf $2" "}')" == "1024 1024 " ]] \
        || { echo "$png is not 1024x1024" >&2; exit 1; }
done
echo "rendered $(ls "$dir"/lestuds-*.png | wc -l | tr -d ' ') icons"

# Chrome extension toolbar icons: the dark variant, cropped to the squircle (the 1024
# canvas carries 100 px of transparent margin per side, which would shrink the glyph
# at 16 px). The dark tile keeps its shape on both light and dark toolbars.
ext="$(cd "$dir/../../../.." && pwd)/extension/icons"
mkdir -p "$ext"
sips -c 824 824 --cropOffset 100 100 "$dir/lestuds-dark.png" --out "$tmp/ext-crop.png" >/dev/null
for n in 16 32 48 128; do
    sips -z "$n" "$n" "$tmp/ext-crop.png" --out "$ext/icon-$n.png" >/dev/null
done
echo "rendered extension icons"
