#!/bin/bash
# Bounded, sequential physical-iPhone reference run using only devicectl.
set -uo pipefail

SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
WORKSPACE=$(cd "$SCRIPT_DIR/../.." && pwd)
ARTIFACT_ROOT="$WORKSPACE/artifacts/swiftui-content-matrix/native"
DEVICE_UDID=${DEVICE_UDID:-00008120-000118802693C01E}
REQUEST=${1:-all}
export CODE_SIGN_IDENTITY=${CODE_SIGN_IDENTITY:-F6DAB165255781A27F0377ACA75933AFAD6296F9}
export PROVISIONING_PROFILE=${PROVISIONING_PROFILE:-$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles/62c095c5-8e61-4208-a0a8-b799692976be.mobileprovision}
ACTIVE_CONSOLE_PID=""
ACTIVE_DEVICE_PID=""

case "$REQUEST" in A|a|B|b|C|c|all) ;; *) echo "Usage: $0 [A|B|C|all]" >&2; exit 2 ;; esac
mkdir -p "$ARTIFACT_ROOT/runs"

stop_active() {
  if [[ "$ACTIVE_DEVICE_PID" =~ ^[0-9]+$ ]]; then
    xcrun devicectl --timeout 10 device process terminate --device "$DEVICE_UDID" --pid "$ACTIVE_DEVICE_PID" >/dev/null 2>&1 || true
    ACTIVE_DEVICE_PID=""
  fi
  if [[ "$ACTIVE_CONSOLE_PID" =~ ^[0-9]+$ ]]; then
    kill "$ACTIVE_CONSOLE_PID" >/dev/null 2>&1 || true
    wait "$ACTIVE_CONSOLE_PID" >/dev/null 2>&1 || true
    ACTIVE_CONSOLE_PID=""
  fi
}
cleanup() { stop_active; }
trap cleanup EXIT
trap 'exit 130' INT TERM

python3 - "$ARTIFACT_ROOT/environment.json" "$DEVICE_UDID" "$PROVISIONING_PROFILE" <<'PY'
import json, subprocess, sys
from datetime import datetime, timezone
from pathlib import Path
def output(command):
    return subprocess.check_output(command, text=True).strip()
document = {
    "capturedAtUTC": datetime.now(timezone.utc).isoformat(),
    "deviceUDID": sys.argv[2],
    "deviceName": "iPhone 14 Pro",
    "deviceModel": "iPhone15,2",
    "systemVersion": "27.0.1 (24A446)",
    "provisioningProfile": sys.argv[3],
    "xcodebuildVersion": output(["xcodebuild", "-version"]),
    "deviceSDK": output(["xcrun", "--sdk", "iphoneos", "--show-sdk-path"]),
    "swiftVersion": output(["xcrun", "swiftc", "--version"]),
    "runCommand": "./probes/SwiftUIContentMatrix/run.sh all",
    "cleanup": "Each app is terminated by device PID and its console client is reaped after capture.",
}
Path(sys.argv[1]).write_text(json.dumps(document, indent=2) + "\n")
PY

write_state() {
  local run_dir=$1 status=$2 detail=$3
  python3 - "$run_dir/run-state.json" "$status" "$detail" <<'PY'
import json, sys
from datetime import datetime, timezone
from pathlib import Path
Path(sys.argv[1]).write_text(json.dumps({"status": sys.argv[2], "detail": sys.argv[3], "updatedAtUTC": datetime.now(timezone.utc).isoformat()}, indent=2) + "\n")
PY
}

read_device_pid() {
  local run_dir=$1 bundle=$2
  python3 - "$run_dir" "$bundle" <<'PY'
import json, re, sys
from pathlib import Path
root = Path(sys.argv[1])
bundle = sys.argv[2]
console = root / "console.log"
if console.is_file():
    text = console.read_text(errors="replace")
    matches = re.findall(r"(?:process\s+identifier|process\s+id|\bpid)\D{0,50}(\d{1,7})\b", text, re.I)
    if matches:
        print(matches[-1])
        raise SystemExit(0)
def walk(value, matched=False):
    if isinstance(value, dict):
        matched = matched or any(isinstance(v, str) and bundle in v for v in value.values())
        for key, child in value.items():
            if matched and key.lower().replace("_", "") in ("pid", "processidentifier") and isinstance(child, int):
                yield child
            yield from walk(child, matched)
    elif isinstance(value, list):
        for child in value:
            yield from walk(child, matched)
for name in ("launch.json", "processes.json"):
    path = root / name
    if path.is_file():
        try:
            found = list(walk(json.loads(path.read_text())))
        except Exception:
            found = []
        if found:
            print(found[-1])
            raise SystemExit(0)
PY
}

run_one() {
  local variant=$1 lower bundle executable run_dir app found files_output deadline captured diag_file
  lower=$(printf '%s' "$variant" | tr 'A-Z' 'a-z')
  bundle="org.harmonios.contentmatrix.$lower"
  executable="ContentMatrix$variant"
  run_dir="$ARTIFACT_ROOT/runs/$variant"
  app="$ARTIFACT_ROOT/build/$variant/$executable.app"
  case "$run_dir" in "$ARTIFACT_ROOT"/runs/[ABC]) ;; *) echo "Unsafe run path" >&2; return 1 ;; esac
  rm -rf "$run_dir"
  mkdir -p "$run_dir"
  write_state "$run_dir" building "build.sh $variant device"
  echo "===== $variant: signed device build ====="
  if ! "$SCRIPT_DIR/build.sh" "$variant" device > "$run_dir/build.log" 2>&1; then
    write_state "$run_dir" failed "device build/signing failed; see build.log"
    echo "$variant build failed; see $run_dir/build.log" >&2
    return 1
  fi

  echo "===== $variant: install on $DEVICE_UDID ====="
  if ! xcrun devicectl --timeout 60 --json-output "$run_dir/install.json" device install app --device "$DEVICE_UDID" "$app" > "$run_dir/install.log" 2>&1; then
    write_state "$run_dir" failed "devicectl install failed"
    return 1
  fi

  echo "===== $variant: launch $bundle ====="
  xcrun devicectl --timeout 60 --json-output "$run_dir/launch.json" device process launch \
    --device "$DEVICE_UDID" --terminate-existing --console "$bundle" \
    > "$run_dir/console.log" 2>&1 &
  ACTIVE_CONSOLE_PID=$!

  found=0
  deadline=$((SECONDS + 30))
  while (( SECONDS < deadline )); do
    files_output=$(xcrun devicectl --timeout 5 device info files --device "$DEVICE_UDID" \
      --domain-type appDataContainer --domain-identifier "$bundle" \
      --subdirectory Documents/diagnostics --no-recurse 2>&1)
    printf '%s\n' "$files_output" >> "$run_dir/files-poll.log"
    if [[ "$files_output" == *diagnostics.json* ]]; then found=1; break; fi
    if ! kill -0 "$ACTIVE_CONSOLE_PID" 2>/dev/null; then break; fi
    sleep 1
  done

  xcrun devicectl --timeout 30 device copy from --device "$DEVICE_UDID" \
    --domain-type appDataContainer --domain-identifier "$bundle" \
    --source Documents/diagnostics --destination "$run_dir/native" \
    > "$run_dir/copy.log" 2>&1 || true
  xcrun devicectl --timeout 20 --json-output "$run_dir/screenshot.json" device capture screenshot \
    --device "$DEVICE_UDID" --destination "$run_dir/device-screenshot.png" \
    > "$run_dir/screenshot.log" 2>&1 || true

  ACTIVE_DEVICE_PID=$(read_device_pid "$run_dir" "$bundle")
  if [[ ! "$ACTIVE_DEVICE_PID" =~ ^[0-9]+$ ]]; then
    xcrun devicectl --timeout 10 --json-output "$run_dir/processes.json" device info processes \
      --device "$DEVICE_UDID" > "$run_dir/processes.log" 2>&1 || true
    ACTIVE_DEVICE_PID=$(read_device_pid "$run_dir" "$bundle")
  fi
  if [[ "$ACTIVE_DEVICE_PID" =~ ^[0-9]+$ ]]; then
    xcrun devicectl --timeout 10 device process terminate --device "$DEVICE_UDID" \
      --pid "$ACTIVE_DEVICE_PID" > "$run_dir/terminate.log" 2>&1 || true
  else
    echo "Could not determine device PID for $bundle" > "$run_dir/terminate.log"
  fi
  sleep 1
  stop_active

  captured=0
  diag_file=""
  for candidate in "$run_dir/native/diagnostics.json" "$run_dir/native/diagnostics/diagnostics.json" "$run_dir/native/Documents/diagnostics/diagnostics.json"; do
    if [[ -f "$candidate" ]]; then diag_file=$candidate; break; fi
  done
  # A successful copy is authoritative evidence even if every lightweight
  # directory-poll request timed out before the file became visible.
  if [[ -n "$diag_file" && -f "$run_dir/device-screenshot.png" ]]; then
    if python3 "$SCRIPT_DIR/Tools/analyze_screenshot.py" "$diag_file" "$run_dir/device-screenshot.png" "$run_dir/screenshot-analysis.json" > "$run_dir/screenshot-analysis.log" 2>&1; then
      write_state "$run_dir" captured "physical-device diagnostics copied and screenshot captured (pollFound=$found)"
      captured=1
    else
      write_state "$run_dir" failed "screenshot analysis failed"
    fi
  else
    write_state "$run_dir" failed "diagnostics or physical screenshot missing; see console/copy/screenshot logs"
    echo "$variant did not collect complete evidence" >&2
  fi
  [[ "$captured" == 1 ]]
}

status=0
case "$REQUEST" in
  all) for variant in A B C; do run_one "$variant" || status=1; done ;;
  A|a) run_one A || status=1 ;;
  B|b) run_one B || status=1 ;;
  C|c) run_one C || status=1 ;;
esac
python3 "$SCRIPT_DIR/Tools/summarize.py" "$ARTIFACT_ROOT" || status=1
echo "Artifacts: $ARTIFACT_ROOT"
exit "$status"
