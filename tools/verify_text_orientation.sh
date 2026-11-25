#!/usr/bin/env bash
# Judge whether the settings screen's statistic labels are upside down.
#
# Takes a screenshot and checks three bands: the title, which is known to render
# upright, and two statistic lines, which this project renders mirrored. Printing
# all three together is what makes a wrong measurement obvious rather than a
# silent pass.
#
# Exits 0 when the title is upright and both statistic lines are upright too,
# which is the state after the flip is fixed. Exits 1 when the statistic lines are
# still mirrored, 2 when the screenshot could not be taken, and 3 when the bands
# do not contain enough ink, which usually means the layout moved.
set -u

HDC=${HDC:-/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc}
DEVICE=${DEVICE:-10.0.0.140:37269}
REMOTE=/data/local/tmp/harmonios-orient.jpeg
LOCAL=${1:-/tmp/harmonios-orient.jpeg}

if [ -n "${SKIP_CAPTURE:-}" ] && [ -f "$LOCAL" ]; then
    echo "using existing $LOCAL"
else
    "$HDC" -t "$DEVICE" shell snapshot_display -f "$REMOTE" >/dev/null 2>&1 || {
        echo "could not capture a screenshot"; exit 2; }
    "$HDC" -t "$DEVICE" file recv "$REMOTE" "$LOCAL" >/dev/null 2>&1 || {
        echo "could not receive the screenshot"; exit 2; }
fi

TOOL=$(dirname "$0")/check_text_orientation.py

# Bands as left top width height, measured on the DualCounterB settings screen
# at 1272x2860. The title reads "Guest B"; the two statistic lines are the ones
# that come out mirrored.
check() {
    local name=$1 x=$2 y=$3 w=$4 h=$5 expect=$6
    local verdict
    verdict=$(python3 "$TOOL" "$LOCAL" --box "$x" "$y" "$w" "$h" 2>&1 | tail -1)
    case "$verdict" in
        *upright*)      printf '%-14s %-24s (expected %s)\n' "$name" "upright" "$expect" ;;
        *"upside down"*) printf '%-14s %-24s (expected %s)\n' "$name" "UPSIDE DOWN" "$expect" ;;
        *)              printf '%-14s %-24s (expected %s)\n' "$name" "inconclusive" "$expect"
                        return 3 ;;
    esac
    return 0
}

check "title"      60 320 420 80 upright  || exit 3
check "stat line 1" 60 600 400 70 upright || exit 3
check "stat line 2" 60 684 400 70 upright || exit 3

if python3 "$TOOL" "$LOCAL" --box 60 600 400 70 >/dev/null 2>&1 &&
   python3 "$TOOL" "$LOCAL" --box 60 684 400 70 >/dev/null 2>&1; then
    echo "statistic labels read correctly"
    exit 0
fi

echo "statistic labels are still mirrored"
exit 1
