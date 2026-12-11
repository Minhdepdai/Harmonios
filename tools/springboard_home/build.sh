#!/usr/bin/env bash
set -euo pipefail
DIR="$(cd "$(dirname "$0")" && pwd)"
OUT="${1:-/tmp/HarmoniosHome.app}"
SDK="$(xcrun --sdk iphoneos --show-sdk-path)"

rm -rf "$OUT"
mkdir -p "$OUT"
cp "$DIR/Info.plist" "$OUT/Info.plist"

xcrun --sdk iphoneos clang \
  -arch arm64 \
  -miphoneos-version-min=17.0 \
  -isysroot "$SDK" \
  -fobjc-arc \
  -O2 \
  "$DIR/main.m" \
  -Wl,-needed_library,"$DIR/SpringBoardHome.tbd" \
  -framework UIKit \
  -framework Foundation \
  -framework CoreGraphics \
  -framework QuartzCore \
  -o "$OUT/HarmoniosHome"

codesign --force --sign - "$OUT/HarmoniosHome"
echo "Built $OUT:"
otool -L "$OUT/HarmoniosHome"
