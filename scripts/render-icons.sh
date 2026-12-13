#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
dir=crates/lestuds-desktop/assets/icon
cp "$dir/Lestuds.icon/Assets/lamp.png" "$dir/LestudsDev.icon/Assets/lamp.png"
swift scripts/render-icons.swift
