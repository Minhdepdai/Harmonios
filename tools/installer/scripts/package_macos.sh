#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
INSTALLER_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$INSTALLER_DIR/../.." && pwd)"

OUT_DIR="$INSTALLER_DIR/dist/macos"
ARCH="${MACOS_ARCH:-arm64}"
APP_VERSION="${APP_VERSION:-0.2.0}"
SIGN_ID="${MACOS_SIGN_IDENTITY:-}"
RUNTIME_DIR="${HARMONIOS_RUNTIME_DIR:-}"
TOOLCHAIN_DIR="${HARMONIOS_TOOLCHAIN_DIR:-}"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --out) OUT_DIR="$2"; shift 2 ;;
    --arch) ARCH="$2"; shift 2 ;;
    --version) APP_VERSION="$2"; shift 2 ;;
    --runtime-dir) RUNTIME_DIR="$2"; shift 2 ;;
    --toolchain-dir) TOOLCHAIN_DIR="$2"; shift 2 ;;
    --sign) SIGN_ID="$2"; shift 2 ;;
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

echo "==> [1/4] Staging runtime HAP/HSP templates & standalone toolchains..."
STAGE_RES="$OUT_DIR/staged-resources"
rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR"
PREP_ARGS=(
  --root "$REPO_ROOT"
  --out "$STAGE_RES"
  --target-os macos
)
if [ -n "$RUNTIME_DIR" ]; then
  PREP_ARGS+=(--runtime-dir "$RUNTIME_DIR")
fi
if [ -n "$TOOLCHAIN_DIR" ]; then
  PREP_ARGS+=(--toolchain-dir "$TOOLCHAIN_DIR")
fi
python3 "$SCRIPT_DIR/prepare_bundle_resources.py" "${PREP_ARGS[@]}"

echo "==> [2/4] Packaging macOS .app via nsh package (--target macos --arch $ARCH)..."
ICON_PATH="$REPO_ROOT/docs/branding/guoyitong-icon.png"
NSH_ARGS=(
  package
  --target macos
  --arch "$ARCH"
  --name "Harmonios Installer"
  --id "org.harmonios.installer"
  --app-version "$APP_VERSION"
  -o "$OUT_DIR/nsh-out"
)
if [ -f "$ICON_PATH" ]; then
  NSH_ARGS+=(--icon "$ICON_PATH")
fi
if [ -n "$SIGN_ID" ]; then
  NSH_ARGS+=(--sign "$SIGN_ID")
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

APP_BUNDLE="$(find "$OUT_DIR/nsh-out" -maxdepth 2 -name "*.app" -type d | head -n 1)"
if [ -z "$APP_BUNDLE" ] || [ ! -d "$APP_BUNDLE" ]; then
  echo "ERROR: nsh package did not produce a .app bundle under $OUT_DIR/nsh-out" >&2
  exit 1
fi

echo "==> [3/4] Embedding runtime HAP/HSP, neutral shell templates & toolchains into $APP_BUNDLE/Contents/Resources/..."
RES_DIR="$APP_BUNDLE/Contents/Resources"
mkdir -p "$RES_DIR"
cp -R "$STAGE_RES/runtime" "$RES_DIR/runtime"
cp -R "$STAGE_RES/templates" "$RES_DIR/templates"
cp -R "$STAGE_RES/toolchains" "$RES_DIR/toolchains"
cp "$STAGE_RES/bundle-manifest.json" "$RES_DIR/bundle-manifest.json"

# Re-sign bundle (ad-hoc by default, or Developer ID when MACOS_SIGN_IDENTITY is set)
if [ -n "$SIGN_ID" ]; then
  codesign --force --deep --options runtime --sign "$SIGN_ID" "$APP_BUNDLE"
else
  codesign --force --deep --sign - "$APP_BUNDLE"
fi

FINAL_APP="$OUT_DIR/Harmonios Installer.app"
rm -rf "$FINAL_APP"
mv "$APP_BUNDLE" "$FINAL_APP"
rm -rf "$OUT_DIR/nsh-out"

echo "==> [4/4] Building compressed drag-to-Applications DMG..."
DMG_STAGE="$OUT_DIR/dmg-root"
rm -rf "$DMG_STAGE"
mkdir -p "$DMG_STAGE"
cp -R "$FINAL_APP" "$DMG_STAGE/Harmonios Installer.app"
ln -s /Applications "$DMG_STAGE/Applications"

DMG_PATH="$OUT_DIR/Harmonios-Installer-${APP_VERSION}-macos-${ARCH}.dmg"
hdiutil create \
  -volname "Harmonios Installer" \
  -srcfolder "$DMG_STAGE" \
  -ov \
  -format UDZO \
  "$DMG_PATH"

rm -rf "$DMG_STAGE" "$STAGE_RES"
shasum -a 256 "$DMG_PATH"
ls -lh "$DMG_PATH"
echo "Done: $DMG_PATH (App: $FINAL_APP)"
