#!/usr/bin/env bash
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
INST_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
ROOT_DIR="$(cd "$INST_DIR/.." && pwd)"
OHOS_SDK="${OHOS_NDK_HOME:-/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony}"

echo "==> [1/3] Syncing unsigned runtime & guest templates..."
TMPL_DST="$INST_DIR/entry/src/main/resources/rawfile/templates"
mkdir -p "$TMPL_DST"
for f in \
  "$ROOT_DIR/tools/installer/dist/macos/Harmonios Installer.app/Contents/Resources/runtime/harmonios-unsigned.hap" \
  "$ROOT_DIR/tools/installer/dist/macos/Harmonios Installer.app/Contents/Resources/runtime/hmruntime-unsigned.hsp" \
  "$ROOT_DIR/tools/installer/.cache/templates/guest-shell-unsigned.hap" \
  "$ROOT_DIR/tools/installer/.cache/templates/ioscache-shell-unsigned.hsp"; do
  if [ -f "$f" ]; then
    cp "$f" "$TMPL_DST/"
  fi
done

echo "==> [2/3] Cross-compiling harmonios-ohos-installer (aarch64-unknown-linux-ohos)..."
OHOS_NDK_HOME="$OHOS_SDK" \
CC_aarch64_unknown_linux_ohos="$OHOS_SDK/native/llvm/bin/clang" \
CXX_aarch64_unknown_linux_ohos="$OHOS_SDK/native/llvm/bin/clang++" \
AR_aarch64_unknown_linux_ohos="$OHOS_SDK/native/llvm/bin/llvm-ar" \
CFLAGS_aarch64_unknown_linux_ohos="--target=aarch64-linux-ohos --sysroot=$OHOS_SDK/native/sysroot" \
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_OHOS_LINKER="$INST_DIR/rust/ohos-aarch64-clang.sh" \
RUSTC_WRAPPER="" cargo build --manifest-path "$INST_DIR/rust/Cargo.toml" \
  --target aarch64-unknown-linux-ohos --release --lib

echo "==> [3/3] Building ohos-installer HAP..."
cd "$INST_DIR"
/Applications/DevEco-Studio.app/Contents/tools/hvigor/bin/hvigorw assembleHap \
  -p module=entry@default -p product=default --no-daemon
