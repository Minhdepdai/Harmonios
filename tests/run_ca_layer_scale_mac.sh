#!/bin/bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BINARY="${CA_LAYER_SCALE_BINARY:-/tmp/harmonios-ca-layer-scale}"
cd "$ROOT"
cargo build --manifest-path runtime/Cargo.toml --lib
xcrun clang++ -std=c++17 -Wall -Wextra -Werror -Wno-unused-function \
  -DHM_CA_HOST_NO_MAIN native/graphics/ca_renderer_probe.cpp \
  tests/ca_renderer_mac_host.cpp tests/ca_renderer_layer_scale.mm \
  runtime/target/debug/libharmonios_runtime.a \
  -framework Foundation -framework Metal -framework QuartzCore -framework CoreGraphics \
  -ldl -lpthread -o "$BINARY"
export PATH="/opt/homebrew/opt/llvm/bin:$PATH"
export XDG_CACHE_HOME="${CA_RENDERER_CACHE:-/tmp/harmonios-mac-cache}"
export VK_ICD_FILENAMES="${MOLTENVK_ICD:-/opt/homebrew/etc/vulkan/icd.d/MoltenVK_icd.json}"
mkdir -p "$XDG_CACHE_HOME"
exec "$BINARY"
