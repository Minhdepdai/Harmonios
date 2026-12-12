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

# Build & bundle iOS Home (HarmoniosHome.app) as an uncompressed .ipa so on-device
# installer can install or update iOS Home offline in ~4s without a computer.
if [ -f "$ROOT_DIR/tools/springboard_home/build.sh" ]; then
  echo "==> [1b/4] Building and bundling HarmoniosHome.ipa (iOS Home)..."
  bash "$ROOT_DIR/tools/springboard_home/build.sh" >/dev/null
  HOME_STAGE="$(mktemp -d)"
  mkdir -p "$HOME_STAGE/Payload"
  cp -R /tmp/HarmoniosHome.app "$HOME_STAGE/Payload/HarmoniosHome.app"
  rm -f "$TMPL_DST/HarmoniosHome.ipa"
  (cd "$HOME_STAGE" && zip -0 -q -r "$TMPL_DST/HarmoniosHome.ipa" Payload)
  rm -rf "$HOME_STAGE"
  echo "    HarmoniosHome.ipa <- /tmp/HarmoniosHome.app ($(du -h "$TMPL_DST/HarmoniosHome.ipa" | awk '{print $1}'))"
fi

# Strip leaked dev target/sysroot/x86_64/sourceMaps from bundled harmonios-unsigned.hap,
# then auto-bump AppScope/app.json5 versionCode whenever runtime payload hash changes,
# and stamp the authoritative versionCode into all 4 bundled templates.
python3 - "$ROOT_DIR/AppScope/app.json5" "$INST_DIR/runtime-version.json" "$TMPL_DST" <<'PY'
import sys, zipfile, os, json, re, hashlib

app_json5_path, state_path, tmpl_dir = sys.argv[1], sys.argv[2], sys.argv[3]
harmonios_hap = os.path.join(tmpl_dir, "harmonios-unsigned.hap")
hmruntime_hsp = os.path.join(tmpl_dir, "hmruntime-unsigned.hsp")
guest_hap = os.path.join(tmpl_dir, "guest-shell-unsigned.hap")
ioscache_hsp = os.path.join(tmpl_dir, "ioscache-shell-unsigned.hsp")

# 1. Slim harmonios-unsigned.hap
drop_prefixes = (
    "resources/rawfile/target/",
    "resources/rawfile/sysroot/",
    "resources/rawfile/probes/",
    "libs/x86_64/",
)
tmp = harmonios_hap + ".slim"
before = os.path.getsize(harmonios_hap)
with zipfile.ZipFile(harmonios_hap, "r") as zin, zipfile.ZipFile(tmp, "w") as zout:
    for info in zin.infolist():
        name = info.filename
        if info.is_dir():
            continue
        if name == "ets/sourceMaps.map" or any(name.startswith(p) for p in drop_prefixes):
            continue
        raw = zin.read(name)
        method = zipfile.ZIP_STORED if (name.endswith(".so") or name.endswith(".abc") or name == "resources.index") else zipfile.ZIP_DEFLATED
        zout.writestr(name, raw, compress_type=method)
os.replace(tmp, harmonios_hap)
after = os.path.getsize(harmonios_hap)
print(f"    slimmed harmonios-unsigned.hap: {before/1048576:.2f} MB -> {after/1048576:.2f} MB")

# 2. Compute deterministic content hash of harmonios + hmruntime (ignoring versionCode fields)
def normalized_zip_hash(h, label, zpath):
    h.update(label.encode())
    with zipfile.ZipFile(zpath, "r") as z:
        for name in sorted(z.namelist()):
            if name.endswith("/"):
                continue
            raw = z.read(name)
            if name == "module.json":
                obj = json.loads(raw)
                if isinstance(obj.get("app"), dict):
                    obj["app"]["versionCode"] = 0
                raw = json.dumps(obj, sort_keys=True, separators=(",", ":")).encode()
            elif name == "pack.info":
                obj = json.loads(raw)
                if isinstance(obj.get("summary"), dict) and isinstance(obj["summary"].get("app"), dict):
                    if isinstance(obj["summary"]["app"].get("version"), dict):
                        obj["summary"]["app"]["version"]["code"] = 0
                raw = json.dumps(obj, sort_keys=True, separators=(",", ":")).encode()
            h.update(name.encode())
            h.update(hashlib.sha256(raw).digest())

h = hashlib.sha256()
normalized_zip_hash(h, "harmonios", harmonios_hap)
normalized_zip_hash(h, "hmruntime", hmruntime_hsp)
runtime_hash = h.hexdigest()

# 3. Read current versionCode from AppScope/app.json5 and compare with saved runtimeHash
app_text = open(app_json5_path, "r", encoding="utf-8").read()
m = re.search(r'("versionCode"\s*:\s*)(\d+)', app_text)
if not m:
    raise SystemExit(f"ERROR: versionCode not found in {app_json5_path}")
vcode = int(m.group(2))

prev_hash = ""
if os.path.isfile(state_path):
    try:
        prev_hash = json.load(open(state_path, "r", encoding="utf-8")).get("runtimeHash", "")
    except Exception:
        prev_hash = ""

if prev_hash and prev_hash != runtime_hash:
    vcode += 1
    new_text = app_text[:m.start(2)] + str(vcode) + app_text[m.end(2):]
    open(app_json5_path, "w", encoding="utf-8").write(new_text)
    print(f"    runtime hash changed ({prev_hash[:12]} -> {runtime_hash[:12]}), bumped vCode -> {vcode}")
elif not prev_hash:
    # First time recording state: bump +1 if device/previous build already used this vCode?
    # Keep current vCode on initial baseline capture unless hash changes subsequently.
    print(f"    recorded initial runtime hash {runtime_hash[:12]} at vCode {vcode}")
else:
    print(f"    runtime hash unchanged ({runtime_hash[:12]}), keeping vCode {vcode}")

with open(state_path, "w", encoding="utf-8") as sf:
    json.dump({"runtimeHash": runtime_hash, "versionCode": vcode}, sf, indent=2)
    sf.write("\n")

# 4. Stamp authoritative versionCode into module.json & pack.info of all 4 templates
def stamp_vcode(zpath, vc):
    if not os.path.isfile(zpath):
        return
    with zipfile.ZipFile(zpath, "r") as zin:
        need_patch = False
        if "module.json" in zin.namelist():
            mj = json.loads(zin.read("module.json"))
            if mj.get("app", {}).get("versionCode") != vc:
                need_patch = True
        if not need_patch:
            return
        tmp_z = zpath + ".vc"
        with zipfile.ZipFile(tmp_z, "w") as zout:
            for info in zin.infolist():
                if info.is_dir():
                    continue
                name = info.filename
                raw = zin.read(name)
                if name == "module.json":
                    obj = json.loads(raw)
                    if isinstance(obj.get("app"), dict):
                        obj["app"]["versionCode"] = vc
                    raw = json.dumps(obj, separators=(",", ":")).encode()
                elif name == "pack.info":
                    obj = json.loads(raw)
                    if isinstance(obj.get("summary"), dict) and isinstance(obj["summary"].get("app"), dict):
                        if isinstance(obj["summary"]["app"].get("version"), dict):
                            obj["summary"]["app"]["version"]["code"] = vc
                    raw = json.dumps(obj, separators=(",", ":")).encode()
                zout.writestr(name, raw, compress_type=info.compress_type)
    os.replace(tmp_z, zpath)
    print(f"    stamped vCode {vc} -> {os.path.basename(zpath)}")

for zp in (harmonios_hap, hmruntime_hsp, guest_hap, ioscache_hsp):
    stamp_vcode(zp, vcode)
PY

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

# Recompress large rawfile templates & native libs inside the unsigned HAP
python3 - "$UNSIGNED_HAP" <<'PY'
import sys, zipfile, os
path = sys.argv[1]
tmp = path + ".opt"
before = os.path.getsize(path)
with zipfile.ZipFile(path, "r") as zin, zipfile.ZipFile(tmp, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zout:
    for info in zin.infolist():
        name = info.filename
        if info.is_dir() or name == "ets/sourceMaps.map":
            continue
        raw = zin.read(name)
        # Keep HarmonyOS-required Stored entries uncompressed; deflate rawfile templates & native libs
        if name == "resources.index" or name.endswith(".abc") or name.endswith(".png"):
            zout.writestr(name, raw, compress_type=zipfile.ZIP_STORED)
        else:
            zout.writestr(name, raw, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
os.replace(tmp, path)
after = os.path.getsize(path)
print(f"    compressed installer HAP: {before/1048576:.2f} MB -> {after/1048576:.2f} MB")
PY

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
