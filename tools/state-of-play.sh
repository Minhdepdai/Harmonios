#!/usr/bin/env bash
# The state of play on 2026-11-26, and the two ways out of it.
#
# The device is locked and needs its passcode typed by hand; nothing over hdc
# can get past that. Everything committed after verified-jsonfit2 is unverified.
#
#   verified-jsonfit2 (2ac12df)  two cold starts of ten toggles passed, corners
#                                5/5, at 03:15. The build is in
#                                artifacts/deliver/jsonfit2.
#   HEAD                         32 commits, 287 lines, three real defects found
#                                by reading code plus two optimisations.
#
# Read this before changing anything; run the two commands at the bottom once
# the device is usable.

set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"

cat <<'NOTES'
== Where the text bug stands ==

The report was "text occasionally renders upside down". The investigation found
that the layers which come out mirrored carry a CABackingStore whose rows arrive
the opposite way round from what CARenderer reads; the reflection that would fix
them lives in the rasterising path, and that path only runs for a dirty layer.

Three things kept those layers from ever being re-rasterised:

  1. walk_facts never marked them dirty at all;
  2. the walk's needsDisplay cache threw away a dirty answer it was given;
  3. a dirty layer produced no dirty rect, so the presenter skipped the frame as
     idle - and because the skip also clears the flag the next pass consults,
     the two gates held each other shut. That is the paint starvation the goal
     describes: 3 frames in 132 seconds.

All three are fixed, and the C++ traversal now applies the same backing store
rule so the two paths cannot disagree. None of it has been run on the device.

== Defects found (all fixed, all unverified) ==

  walk.rs            cache overrode a host-supplied dirty answer
  walk.rs            a dirty layer contributed no dirty rect
  scene_refresh.cpp  dirty-rect overflow (-1) dropped every rect
  scene_refresh.cpp  the C++ traversal lacked the backing store rule
  scene_refresh.cpp  forcing dirty also forced layoutIfNeeded (about 6us/layer)
  scene_refresh.cpp  contents class looked up per layer per frame, in a
                     file-static map that would have crossed sessions

== Still open ==

  text orientation   fixed in code, unverified on the device
  countdown          a paint countdown of zero is the third condition on both
                     skip gates. It is reset by touch, not by content. If the
                     text still will not update after the dirty fix, this is the
                     next suspect - but do not force it on: a countdown of zero
                     is what keeps idle power down.
  dual-app fault     guest B dies with SIGSEGV, si_addr page aligned, offset
                     about 0x17f000000 from the guest base, dfFail 3 -> 4.
                     Diagnosed, not fixed.
  getBytes           40ms a frame: Staging::new allocates and frees a 14MB
                     Vulkan buffer every frame. Reusing it measured 22ms but
                     broke the toggle and produced an 832ms carender outlier, so
                     it is reverted. The real fix is importing the window buffer
                     as a VkImage over dma-buf, which removes both copies.

NOTES

echo
echo '== The two commands =='
echo
echo 'If the device is unlocked and the new build is installed:'
echo '    bash tools/verify-all.sh'
echo
echo 'If anything regressed, this reinstalls the last build that was seen working:'
echo "    hdc install -r artifacts/deliver/jsonfit2/runtime-1000041.hsp"
echo
echo 'and this returns the tree to the matching source:'
echo '    git checkout verified-jsonfit2 -- native/ runtime/'
