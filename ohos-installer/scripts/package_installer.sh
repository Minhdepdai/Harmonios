#!/usr/bin/env bash
# Package the standalone HarmonyOS On-Device Installer (fun.oboard.harmonios.installer).
#
# Usage:
#   ./ohos-installer/scripts/package_installer.sh                    # Build unsigned HAP -> ohos-installer/dist/
#   ./ohos-installer/scripts/package_installer.sh --sign             # Also sign via cached Huawei dev auth + hapsigner
#   ./ohos-installer/scripts/package_installer.sh --install          # Sign and install onto default hdc target
#   ./ohos-installer/scripts/package_installer.sh --install 10.0.0.140:37269
#   ./ohos-installer/scripts/package_installer.sh --rebuild-runtime  # Rebuild harmonios/hmruntime templates first
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
INST_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
ROOT_DIR="$(cd "$INST_DIR/.." && pwd)"
OHOS_SDK="${OHOS_NDK_HOME:-/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony}"
HVIGORW="${HVIGORW:-/Applications/DevEco-Studio.app/Contents/tools/hvigor/bin/hvigorw}"
OHPM="${OHPM:-/Applications/DevEco-Studio.app/Contents/tools/ohpm/bin/ohpm}"
DIST_DIR="$INST_DIR/dist"

DO_SIGN=0
DO_INSTALL=0
INSTALL_TARGET=""
REBUILD_RUNTIME=0

while [ $# -gt 0 ]; do
  case "$1" in
    --sign)
      DO_SIGN=1
      shift
      ;;
    --install)
      DO_SIGN=1
      DO_INSTALL=1
      if [ $# -ge 2 ] && [[ "$2" != --* ]]; then
        INSTALL_TARGET="$2"
        shift 2
      else
        shift
      fi
      ;;
    --rebuild-runtime)
      REBUILD_RUNTIME=1
      shift
      ;;
    -h|--help)
      sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 1
      ;;
  esac
done

if [ "$REBUILD_RUNTIME" -eq 1 ]; then
  echo "==> [0/4] Rebuilding harmonios + hmruntime unsigned templates..."
  (cd "$ROOT_DIR" && "$HVIGORW" assembleHap -p module=harmonios@default -p product=default --no-daemon)
  (cd "$ROOT_DIR" && "$HVIGORW" assembleHsp -p module=hmruntime@default -p product=default --no-daemon)
fi

echo "==> [1/4] Syncing unsigned runtime & guest templates..."
TMPL_DST="$INST_DIR/entry/src/main/resources/rawfile/templates"
mkdir -p "$TMPL_DST"

copy_first() {
  local dst_name="$1"
  shift
  for cand in "$@"; do
    if [ -f "$cand" ]; then
      cp "$cand" "$TMPL_DST/$dst_name"
      echo "    $dst_name <- $cand"
      return 0
    fi
  done
  echo "ERROR: missing required template $dst_name" >&2
  exit 1
}

copy_first "harmonios-unsigned.hap" \
  "$ROOT_DIR/harmonios/build/default/outputs/default/harmonios-default-unsigned.hap" \
  "$ROOT_DIR/tools/installer/dist/macos/Harmonios Installer.app/Contents/Resources/runtime/harmonios-unsigned.hap" \
  "$ROOT_DIR/tools/installer/.cache/runtime/harmonios-unsigned.hap"

copy_first "hmruntime-unsigned.hsp" \
  "$ROOT_DIR/hmruntime/build/default/outputs/default/hmruntime-default-unsigned.hsp" \
  "$ROOT_DIR/tools/installer/dist/macos/Harmonios Installer.app/Contents/Resources/runtime/hmruntime-unsigned.hsp" \
  "$ROOT_DIR/tools/installer/.cache/runtime/hmruntime-unsigned.hsp"

copy_first "guest-shell-unsigned.hap" \
  "$ROOT_DIR/tools/installer/.cache/templates/guest-shell-unsigned.hap" \
  "$ROOT_DIR/tools/installer/dist/macos/Harmonios Installer.app/Contents/Resources/templates/guest-shell-unsigned.hap"

copy_first "ioscache-shell-unsigned.hsp" \
  "$ROOT_DIR/tools/installer/.cache/templates/ioscache-shell-unsigned.hsp" \
  "$ROOT_DIR/tools/installer/dist/macos/Harmonios Installer.app/Contents/Resources/templates/ioscache-shell-unsigned.hsp"

# Clean up legacy HarmoniosHome.ipa template if left over from old builds (real Simulator Mode uses SpringBoard via iossystm.hsp)
rm -f "$TMPL_DST/HarmoniosHome.ipa"

# Strip leaked dev target/sysroot/x86_64/sourceMaps from bundled harmonios-unsigned.hap,
# then auto-bump AppScope/app.json5 versionCode whenever runtime payload hash changes,
# and stamp the authoritative versionCode into all 4 bundled templates (100% pure Rust).
RUSTC_WRAPPER="" cargo run --quiet --manifest-path "$ROOT_DIR/tools/converter/Cargo.toml" -- \
  slim-installer-templates "$ROOT_DIR/AppScope/app.json5" "$INST_DIR/runtime-version.json" "$TMPL_DST"

echo "==> [2/4] Cross-compiling harmonios-ohos-installer (aarch64-unknown-linux-ohos)..."
OHOS_NDK_HOME="$OHOS_SDK" \
CC_aarch64_unknown_linux_ohos="$OHOS_SDK/native/llvm/bin/clang" \
CXX_aarch64_unknown_linux_ohos="$OHOS_SDK/native/llvm/bin/clang++" \
AR_aarch64_unknown_linux_ohos="$OHOS_SDK/native/llvm/bin/llvm-ar" \
CFLAGS_aarch64_unknown_linux_ohos="--target=aarch64-linux-ohos --sysroot=$OHOS_SDK/native/sysroot" \
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_OHOS_LINKER="$INST_DIR/rust/ohos-aarch64-clang.sh" \
RUSTC_WRAPPER="" cargo build \
  --manifest-path "$INST_DIR/rust/Cargo.toml" \
  --target aarch64-unknown-linux-ohos \
  --release --lib

echo "==> [3/4] Assembling HarmonyOS Installer HAP..."
if [ ! -d "$INST_DIR/entry/oh_modules" ]; then
  (cd "$INST_DIR" && "$OHPM" install --all)
fi
(cd "$INST_DIR" && "$HVIGORW" assembleHap -p module=entry@default -p product=default --no-daemon)

UNSIGNED_HAP="$INST_DIR/entry/build/default/outputs/default/entry-default-unsigned.hap"

# Recompress large rawfile templates & native libs inside the unsigned HAP (100% pure Rust)
RUSTC_WRAPPER="" cargo run --quiet --manifest-path "$ROOT_DIR/tools/converter/Cargo.toml" -- \
  optimize-installer-hap "$UNSIGNED_HAP"

mkdir -p "$DIST_DIR"
OUT_UNSIGNED="$DIST_DIR/Harmonios-Installer-ohos-unsigned.hap"
cp "$UNSIGNED_HAP" "$OUT_UNSIGNED"

if [ "$DO_SIGN" -eq 1 ]; then
  echo "==> [4/4] Signing HAP via pure-Rust huawei_sign + hapsigner..."
  (cd "$ROOT_DIR" && RUSTC_WRAPPER="" cargo run \
    --manifest-path tools/installer/ext/harmonios-installer-native/Cargo.toml \
    --example sign_ohos_installer)
  SIGNED_HAP="$INST_DIR/entry/build/default/outputs/default/entry-default-signed.hap"
  OUT_SIGNED="$DIST_DIR/Harmonios-Installer-ohos-signed.hap"
  cp "$SIGNED_HAP" "$OUT_SIGNED"
  echo "Signed HAP: $OUT_SIGNED"
  shasum -a 256 "$OUT_SIGNED"

  if [ "$DO_INSTALL" -eq 1 ]; then
    echo "==> Installing onto device..."
    if [ -n "$INSTALL_TARGET" ]; then
      hdc -t "$INSTALL_TARGET" install -r "$OUT_SIGNED"
    else
      hdc install -r "$OUT_SIGNED"
    fi
  fi
else
  echo "==> [4/4] Done (unsigned)."
fi

echo "Unsigned HAP: $OUT_UNSIGNED"
shasum -a 256 "$OUT_UNSIGNED"
