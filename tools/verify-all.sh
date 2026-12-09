#!/usr/bin/env bash
# Everything that needs the device, in the order that finds a problem fastest.
set -u
HDC=${HDC:-/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc}
DEVICE=${DEVICE:-10.0.0.140:37269}
ROOT=/Users/oboard/Development/Harmonios
FILES=/data/storage/el2/base/files

say() { printf '\n== %s ==\n' "$1"; }

say '1. boot a guest'
bash /tmp/toggle-up.sh 2>&1 | tail -2
PID=$("$HDC" -t "$DEVICE" shell pidof fun.oboard.harmonios 2>/dev/null | tr -d '\r')
echo "pid=$PID"
[ -z "$PID" ] && { echo 'guest did not start'; exit 1; }

say '2. toggle functionality (4 round trips)'
python3 /tmp/toggle-rate.py "$PID" 4 2>&1 | tail -5

say '3. is the text upside down?'
bash "$ROOT/tools/verify_text_orientation.sh"
ORIENT=$?
echo "orientation exit=$ORIENT"

say '4. which class owns each text layer'
"$HDC" -t "$DEVICE" shell "hilog -x -T HarmoniosLayerAudit | tail -14" 2>/dev/null

say '5. rasterisation cost'
"$HDC" -t "$DEVICE" shell 'hilog -x -T ManagedGuestState | tail -1' 2>/dev/null | python3 -c '
import sys, json
line = sys.stdin.read(); i = line.find("{\"found\"")
if i < 0: print("  no state"); raise SystemExit
r = json.loads(line[i:].strip())
for k in ("status", "scenePaints", "walkRasterized", "walkN", "walkUs", "rSegUs", "segN"):
    print(f"  {k}: {r.get(k)}")
'

if [ "$ORIENT" -eq 0 ]; then
    say 'text renders correctly - nothing more to try here'
    exit 0
fi

say '6. the text is still mirrored: try reflecting only one owner class'
echo '   From step 4, pick the owner= of a mirrored line (e.g. the SwiftUI one), then:'
echo "     printf 'SwiftUI' > /tmp/o"
echo "     \"$HDC\" -t \"$DEVICE\" file send -b fun.oboard.harmonios /tmp/o $FILES/harmonios-reflect-owner"
echo '     # restart the guest and rerun step 3'
echo '   Values: all | none | <substring of the delegate class name>'
exit 1
