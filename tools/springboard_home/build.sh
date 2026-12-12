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
  -c "$DIR/widgetkit_trampolines.S" \
  -o "$OUT/widgetkit_trampolines.o"

xcrun --sdk iphoneos swiftc \
  -target arm64-apple-ios17.0 \
  -sdk "$SDK" \
  -O \
  -parse-as-library \
  -c "$DIR/WidgetArchiveRenderer.swift" \
  -o "$OUT/WidgetArchiveRenderer.o"

xcrun --sdk iphoneos clang \
  -arch arm64 \
  -miphoneos-version-min=17.0 \
  -isysroot "$SDK" \
  -fobjc-arc \
  -O2 \
  "$DIR/main.m" \
  "$OUT/WidgetArchiveRenderer.o" \
  "$OUT/widgetkit_trampolines.o" \
  -Wl,-needed_library,"$DIR/SpringBoardHome.tbd" \
  -framework UIKit \
  -framework Foundation \
  -framework CoreGraphics \
  -framework QuartzCore \
  -framework SwiftUI \
  -framework WidgetKit \
  -L"$(dirname "$(xcrun --sdk iphoneos --find swiftc)")/../lib/swift/iphoneos" \
  -L"$SDK/usr/lib/swift" \
  -o "$OUT/HarmoniosHome"

rm -f "$OUT/WidgetArchiveRenderer.o" "$OUT/widgetkit_trampolines.o"

codesign --force --sign - "$OUT/HarmoniosHome"
echo "Built $OUT:"
otool -L "$OUT/HarmoniosHome"
