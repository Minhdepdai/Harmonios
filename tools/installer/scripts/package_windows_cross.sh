#!/usr/bin/env bash
set -euo pipefail

# Cross-compile Windows x64 portable Harmonios Installer ZIP from macOS/Linux
# using `nsh package --target windows` (cargo-xwin) and OpenHarmony Windows toolchains.

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
INSTALLER_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$INSTALLER_DIR/../.." && pwd)"

OUT_DIR="$INSTALLER_DIR/dist/windows"
APP_VERSION="${APP_VERSION:-0.2.0}"
RUNTIME_DIR="${HARMONIOS_RUNTIME_DIR:-}"
TOOLCHAIN_DIR="${HARMONIOS_TOOLCHAIN_DIR:-}"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --out) OUT_DIR="$2"; shift 2 ;;
    --version) APP_VERSION="$2"; shift 2 ;;
    --runtime-dir) RUNTIME_DIR="$2"; shift 2 ;;
    --toolchain-dir) TOOLCHAIN_DIR="$2"; shift 2 ;;
    -*)
      echo "Unknown option: $1" >&2
      exit 2
      ;;
    *)
      OUT_DIR="$1"
      shift
      ;;
  esac
done

# Auto-locate lld-link on macOS Homebrew if not already on PATH
if ! command -v lld-link >/dev/null 2>&1; then
  for cand in /opt/homebrew/opt/lld@20/bin /opt/homebrew/opt/lld/bin /opt/homebrew/opt/llvm/bin /usr/local/opt/llvm/bin; do
    if [ -x "$cand/lld-link" ]; then
      export PATH="$cand:$PATH"
      break
    fi
  done
fi

TMP_TC=""
CACHE_TC="$INSTALLER_DIR/.cache/win-toolchains"
if [ -z "$TOOLCHAIN_DIR" ]; then
  EXISTING_ZIP="$OUT_DIR/Harmonios-Installer-${APP_VERSION}-windows-x64.zip"
  if [ -f "$CACHE_TC/hdc.exe" ] && [ -f "$CACHE_TC/libusb_shared.dll" ]; then
    TOOLCHAIN_DIR="$CACHE_TC"
  elif [ -f "$EXISTING_ZIP" ]; then
    TMP_TC="$(mktemp -d /tmp/hm-win-tc.XXXXXX)"
    unzip -q -j "$EXISTING_ZIP" \
      "Harmonios Installer/toolchains/hdc.exe" \
      "Harmonios Installer/toolchains/libusb_shared.dll" \
      -d "$TMP_TC"
    mkdir -p "$CACHE_TC"
    cp "$TMP_TC/hdc.exe" "$TMP_TC/libusb_shared.dll" "$CACHE_TC/"
    TOOLCHAIN_DIR="$TMP_TC"
  else
    echo "ERROR: pass --toolchain-dir containing hdc.exe, libusb_shared.dll" >&2
    exit 1
  fi
fi

STAGE_RES="$(mktemp -d /tmp/hm-win-stage.XXXXXX)"
cleanup() {
  rm -rf "$STAGE_RES"
  if [ -n "$TMP_TC" ]; then rm -rf "$TMP_TC"; fi
}
trap cleanup EXIT

if [ -z "$RUNTIME_DIR" ] && [ "${SKIP_HVIGOR_BUILD:-0}" != "1" ]; then
  HVIGORW="${HVIGORW:-$(command -v hvigorw 2>/dev/null || echo /Applications/DevEco-Studio.app/Contents/tools/hvigor/bin/hvigorw)}"
  if [ -x "$HVIGORW" ]; then
    echo "==> [0/4] Building latest harmonios HAP & hmruntime HSP via hvigorw..."
    (cd "$REPO_ROOT" && "$HVIGORW" assembleHap -p module=harmonios@default -p product=default --no-daemon)
    (cd "$REPO_ROOT" && "$HVIGORW" assembleHsp -p module=hmruntime@default -p product=default --no-daemon)
    if [ ! -f "$REPO_ROOT/ioscache/build/default/outputs/default/ioscache-default-unsigned.hsp" ] && \
       [ ! -f "$INSTALLER_DIR/.cache/templates/ioscache-shell-unsigned.hsp" ]; then
      (cd "$REPO_ROOT" && "$HVIGORW" assembleHsp -p module=ioscache@default -p product=default --no-daemon)
    fi
  fi
fi

echo "==> [1/4] Staging clean Windows runtime HAP/HSP, neutral shell templates & toolchains..."
PREP_ARGS=(
  --root "$REPO_ROOT"
  --out "$STAGE_RES"
  --target-os windows
  --toolchain-dir "$TOOLCHAIN_DIR"
)
if [ -n "$RUNTIME_DIR" ]; then
  PREP_ARGS+=(--runtime-dir "$RUNTIME_DIR")
fi
python3 "$SCRIPT_DIR/prepare_bundle_resources.py" "${PREP_ARGS[@]}"

echo "==> [2/4] Cross-compiling Windows x64 bundle via nsh package (--target windows)..."
mkdir -p "$OUT_DIR"
rm -rf "$OUT_DIR/nsh-out"
ICON_PATH="$REPO_ROOT/docs/branding/guoyitong-icon.png"
NSH_ARGS=(
  package
  --target windows
  --name "Harmonios Installer"
  --id "org.harmonios.installer"
  --app-version "$APP_VERSION"
  -o "$OUT_DIR/nsh-out"
)
if [ -f "$ICON_PATH" ]; then
  NSH_ARGS+=(--icon "$ICON_PATH")
fi
if [ -z "${RUSTC_WRAPPER:-}" ] && command -v sccache >/dev/null 2>&1; then
  export RUSTC_WRAPPER="$(command -v sccache)"
fi
if [ -n "${RUSTC_WRAPPER:-}" ]; then
  export CARGO_INCREMENTAL=0
else
  export CARGO_INCREMENTAL="${CARGO_INCREMENTAL:-1}"
fi
if [ "${FAST_RELEASE:-0}" = "1" ]; then
  export CARGO_PROFILE_RELEASE_LTO="${CARGO_PROFILE_RELEASE_LTO:-off}"
  export CARGO_PROFILE_RELEASE_OPT_LEVEL="${CARGO_PROFILE_RELEASE_OPT_LEVEL:-2}"
else
  export CARGO_PROFILE_RELEASE_LTO="${CARGO_PROFILE_RELEASE_LTO:-thin}"
fi
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS="${CARGO_PROFILE_RELEASE_CODEGEN_UNITS:-16}"

nsh "${NSH_ARGS[@]}" "$INSTALLER_DIR"

EXE_PATH="$(find "$OUT_DIR/nsh-out" -maxdepth 3 -name '*.exe' -type f | head -n 1)"
if [ -z "$EXE_PATH" ] || [ ! -f "$EXE_PATH" ]; then
  echo "ERROR: nsh package --target windows did not produce an .exe under $OUT_DIR/nsh-out" >&2
  exit 1
fi
APP_DIR="$(dirname "$EXE_PATH")"

echo "==> [3/4] Assembling full Windows portable directory (preserving nsh/ app bundle!)..."
FINAL_DIR="$OUT_DIR/Harmonios Installer"
rm -rf "$FINAL_DIR"
mkdir -p "$FINAL_DIR"
# CRITICAL: copy the ENTIRE nsh output directory (including .exe AND sibling nsh/ bundle folder!)
cp -R "$APP_DIR/." "$FINAL_DIR/"
cp -R "$STAGE_RES/runtime" "$FINAL_DIR/runtime"
cp -R "$STAGE_RES/templates" "$FINAL_DIR/templates"
cp -R "$STAGE_RES/toolchains" "$FINAL_DIR/toolchains"
cp "$STAGE_RES/bundle-manifest.json" "$FINAL_DIR/bundle-manifest.json"

# Hard guard so Windows never fails with "Cannot read the app bundle in ...\nsh"
if [ ! -d "$FINAL_DIR/nsh" ]; then
  echo "ERROR: missing required nsh/ app bundle directory in $FINAL_DIR!" >&2
  ls -la "$FINAL_DIR" >&2
  exit 1
fi
test -f "$FINAL_DIR/runtime/harmonios-unsigned.hap"
test -f "$FINAL_DIR/runtime/hmruntime-unsigned.hsp"
test -f "$FINAL_DIR/templates/guest-shell-unsigned.hap"
test -f "$FINAL_DIR/toolchains/hdc.exe"
test -f "$FINAL_DIR/toolchains/libusb_shared.dll"
test ! -e "$FINAL_DIR/toolchains/hap-sign-tool.jar"  # signing is built in, no Java

echo "==> [4/4] Creating verified portable Windows ZIP..."
ZIP_PATH="$OUT_DIR/Harmonios-Installer-${APP_VERSION}-windows-x64.zip"
(cd "$OUT_DIR" && zip -q -r -6 "$(basename "$ZIP_PATH")" "Harmonios Installer")
rm -rf "$OUT_DIR/nsh-out"

shasum -a 256 "$ZIP_PATH"
ls -lh "$ZIP_PATH"
unzip -l "$ZIP_PATH" | head -n 30
unzip -t "$ZIP_PATH" | tail -n 5
echo "Done: $ZIP_PATH"
