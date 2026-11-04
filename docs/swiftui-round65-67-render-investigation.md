# ContentMatrix B: resource loading and real rendering closure

Date: 2026-11-04. Starting checkout: f1aaca5, clean.

## Accepted result (Rounds 85–89)

Round 89 (`artifacts/device-run-round89-clean-b/`) renders the original B IPA
without an explicit SwiftUI render call or the two temporary CoreUI branch
witnesses. The original branch instructions were restored in the cache ELF
and source pages before rebuilding/signing/installing its HSP. See
`artifacts/b-red-closure/branch-restoration.json` for exact-byte verification.

The missing semantic operation was Darwin `faccessat` (466), used by Foundation
while opening the CoreUI design palettes. The previous ENOSYS response made
`UIColor.systemRedColor` transparent. Confined file-access checks plus actual
CoreUI plist/catalog data restore that color and the real
`_SwiftUILayerDelegate` child. Metal function reflection is also implemented.
Metal commit/wait releases an already-held guest execution gate so guest
workers can finish their transactions; it reacquires only when originally held.

B's real 1272×2860 output contains 1,693,440 red pixels and 1,881,600 opaque
pixels, FNV-1a `0x0b7f57646daacf25`, signal 0. The report status remains
`dyld-diagnostic-timeout`: first-frame success does not establish a continuously
running interactive App. Its source label `guest-layer-snapshot` currently
covers this real CARenderer path; it is not proof of a native render-server
transaction. Round 88 independently produced the same red count and hash.

The texture uses actual XComponent pixel dimensions; the guest window uses
those dimensions divided by the host pixel ratio. Only the final render
target's viewport/scissor map points to pixels. The original model layer tree
and fixed 320×480-point B demo are preserved. Black outside that fixed demo is
expected. Mac checks cover 1×/2×/3.5× and four window/texture combinations;
physical freeform-window dragging remains unverified.

Resource provenance is iOS 27 Simulator build 24A434, CoreUI 1010: only eight
plist/car data files, 156,754 bytes, with original metadata and hashes. The
native iPhone reference used a different build (24A446), palette and safe area.
Literal cross-build pixel identity is **not** established. Touch, text,
subsequent state updates, Gallery and full performance remain separate work.

CLI acceptance also exercised A. Its first run stopped at the GPU completion
fence; keeping the gate released across the whole commit/wait pair restores
1,881,600 red pixels at 1272×2860 (`artifacts/cli-acceptance-a-fence/`). That
run later reports signal 5 / `dyld-needs-darwin-call`, so it establishes a red
first frame, not a stable A lifecycle. The CLI retains this distinction.

Final B recheck through the installed CLI (`artifacts/cli-debug-b/`) after the
continuous-fence change again records signal 0, 1,693,440 red pixels and hash
`0x0b7f57646daacf25`. All four final Mac size/scale cases pass. The B display
matches the original demo geometry using the host safe area and palette; the
cross-build native-reference differences described above remain explicit.

## ContentMatrix C follow-up

Using the installed app-oriented CLI:

```sh
harmonios install artifacts/swiftui-content-matrix/native/build/C/ContentMatrixC.app --device 10.0.0.140:37269
harmonios run org.harmonios.contentmatrix.c --fast --device 10.0.0.140:37269
harmonios debug org.harmonios.contentmatrix.c collect --device 10.0.0.140:37269 --output artifacts/cli-debug-c
```

The original C executable SHA-256 is
`c43c8aed4220f6d7a4310c36f17b937d296faedd3d49ed74d75751138aad9d29`.
The report identifies `org.harmonios.contentmatrix.c`; its full 1272×2860
texture is opaque (3,637,920 pixels), with 3,293,110 red pixels and FNV-1a
`0x2d0d4d5a3a7ec269`. The screenshot shows full-window red content between
host safe areas. Main signal is 0 and status is `dyld-diagnostic-timeout`.
The scene record has `faulted=false` with a recorded signal 5; it is retained
in the evidence, not discarded. C's first rendered frame is established;
continued frames, input and complete native lifecycle are not established.

The sections below retain the investigation history, including failed and
invalid staging experiments; their intermediate negative results are superseded
by the accepted evidence above.

## Resource staging correction (Round 80 audit)

Earlier raw HDC copies used the physical App-private path without `-b`.
HDC printed permission/path errors but returned exit code zero. Those
scripts checked only the exit code, so the earlier claimed device copies
and platform-metadata experiment were not valid device interventions.
The source-byte manifests remain useful local provenance, not device proof.

The first verified device staging occurs immediately before Round 81:
`stage-device-resources.py` uses `file send -b` and `shell -b`, rejects HDC
error text, requires its completion marker, and compares all eight remote
SHA-256 values with the source. See device-verification.json. The metadata
is restored to its original Simulator form; no platform rewrite is retained.
Round 81 still resolves systemRedColor to clear and lacks the SwiftUI child.

Round 77's persisted report proves CoreUI was loaded and its class non-nil.
Round 78 proves both class_getImageName and dladdr correctly identify CoreUI.
Before explicit resource-bundle creation, NSBundle instead returned the main
App bundle for this non-nil class. Round 80's explicit bundleWithPath creates
a framework bundle but its identifier is nil because the Info.plist was
still absent then. Round 82 tests the catalog API after verified staging.

The Round 63 proposal is a hypothesis, not an accepted completion claim.
The window dimensions differ from the native reference, and matching the
first five layer classes does not establish identical lifecycle or state.
No B red-frame success was established at that earlier point.

## Round 65: fix the experimental Swift call ABI

The existing direct call to UIKit.UIHostingViewBase.renderForPreferences used
`void (*)(bool, void *)`. Disassembly at cache VM 0x184bfed70 copies x20 to
x23 (self) and x0 to x19 (updateDisplayList). A C call puts self in x1.
The prior Round 64 report records signal 11, fault address 64, zero frames.

Use Clang swiftcall with a swift_context parameter. Assembly produced on Mac
confirms self moves into x20 and true into w0. The Harmony build accepts the
same declaration. On the phone the function now returns without its prior
execution fault. It does not create a SwiftUI sublayer.

Evidence: artifacts/device-run-round65-swift-context/analysis, plus its
runtime report. Runtime signal=0 but diagnostic timeout, validFrameCount=0.
A separate guarded layer-rendering signal is logged after tree inspection;
it must not be confused with success of this direct method call.

## Round 66: observe visibility and pending state

Read viewGraph and pendingPreferencesUpdate via runtime-discovered ivar
names/offsets. Call the visibility getter with Swift context ABI. Phone log:

- visible=1, pending=1;
- graph=0x5f14974000, memory read status=0;
- graph+16=0x5f13d45fd0, graph+24=0x5df8885fd8;
- renderForPreferences returns; swiftUIOnAppear executes during the call;
- _sceneActivationState=0 after lifecycle forwarding;
- the HostingView still has no _SwiftUILayerDelegate child.

The two graph words are observations only; they do not by themselves prove
weak-reference liveness or the meaning of the associated witness table.
Neither a visibility rejection nor 'one explicit render fixes it' is
supported by this run. A missing display-link tick remains unproven as the
cause. Evidence: artifacts/device-run-round66-render-gates/analysis/scene.log.

## Remaining acceptance

A real SwiftUI-created child, visible red-dominant pixels in exported frames,
and a phone screenshot are required together. App source remains unchanged.
A must then be rerun to verify its red baseline. No synthetic red layer,
forced display-list contents, or white frame satisfies B.

## Round 67: reject repeated layout/render as a fix

A bounded second pass performed setNeedsLayout, layoutIfNeeded, then another
correct-ABI renderForPreferences(true). The phone observed first pass
pending=1, children=0; second pass children=0. The failed second-pass mutation
was removed. Its exact experiment patch and scene log are saved under
artifacts/device-run-round67-second-render/analysis.

The guarded exporter failure includes `failed assertion fragmentFunc`, with
scene.signal=5 at preferred VM 0x187f78a08 (libsystem_c). This is independent
of the missing SwiftUI child; do not paper over it with a successful-call
marker or treat the white/absent frame as acceptable.

Next discriminating witnesses belong inside SwiftUICore 0x18842b224:
0x18842b328 calls the renderer provider witness; 0x18842b330 branches if the
returned object is nil. At 0x18842b390 a separate early-exit result may skip
actual rendering; otherwise 0x1884174c4 is called. Capture those branch inputs
and compare native execution before changing more lifecycle flags or adding
render retries. These are pinned-image diagnostic locations, not portable
runtime API addresses.

## Follow-up: Metal function introspection and color warning

The exporter console gives the full assertion:
`fragmentFunction functionType is not a MTLFunctionTypeFragment`.
The facade had no functionType selector and inherited a private Metal
implementation. Implemented functionType from the actual Rust Function's
fallible reflection API (Vertex=1, Fragment=2), without fabricating a stage
from a function name. cargo check passes. Mac scenes 0, 1, 2 all pass with
exact prior reference hashes; logs: artifacts/round68-function-type-mac.
Scene 3 cannot reach rendering in this checkout because its hardcoded bundled
PingFangSC.ttf fixture is absent; it is not a passed regression.

The phone also reports that a CoreUI color was not found and clear was
returned. This is a separate hypothesis for the missing visible display
list, not a proven cause. Artwork.bundle/Assets.car and CoreGlyphs.bundle/
Assets.car both exist in the phone's private sysroot. A systemRedColor
resolution probe is prepared to distinguish file presence from usable
resource/color resolution. The native demo source has not been changed.

## Round 68: actual render path reached

Two instruction-checked BRK witnesses replayed the original conditional
branches without changing register values or NZCV. Guest cache VM offset
0x842b330 (CBZ x22) observed calls=1, x22=0x5f148f0000. Offset 0x842b390
(TBNZ w20,#0) observed calls=1, x20=0. Neither early-return branch is taken.
Thus this run reaches the path calling 0x1884174c4. Yet pending remains 1,
children=0. This rules out the two hypothesized early exits for the measured
explicit call; it does not prove downstream display-list evaluation succeeds.

Evidence: artifacts/device-run-round68-render-branches/analysis/scene.log.
The Metal functionType fix was deliberately excluded from this build and is
being tested separately in Round 69, with the system color resolution probe.

## Round 69: exporter unblocked, system color resolves clear

With functionType implemented, the measured run no longer emits the fragment
function-type assertion and exports one valid guest-layer-snapshot frame.
Its redPixels=0, bluePixels=0 and content hash is 0xac96b0693d991525, so it
fails B's content acceptance. The SwiftUI child is still absent. The branch
witnesses again show a non-nil render object and early-exit operand=0.

The direct UIColor.systemRedColor getRed:green:blue:alpha: call returns true,
but RGBA=(0,0,0,0). This is a new observed divergence, not proof of its cause.
Round 70 adds fixed red/white control reads and asset-open flags/error codes
to validate the getter ABI and distinguish absent resources from VFS errors.

## Round 70-72: validate clear system color and stage resources

Fixed UIColor.redColor resolves to (1,0,0,1), whiteColor to (1,1,1,1), while
systemRedColor resolves to (0,0,0,0). This validates the getter's basic ABI
with controls and isolates a real system-color divergence. It still does
not prove that fixing systemRed alone is sufficient for B.

CoreUI's own cstrings name DesignLibrary-iOS.bundle and report missing
catalogs. The phone lacked the entire CoreUI.framework resource directory.
The connected iPhone baseline device is currently unavailable. Copied only
two Info.plist files and six iOSRepositories .car data files (156754 bytes)
from the installed iOS 27.0 Simulator / 24A434. No executable was copied.
Full hashes and source path: artifacts/coreui-design-resources/manifest.json.
These are a diagnostic fallback, not verified matching 24A446 phone data.

The Round 71 build containing exploratory private catalog queries faulted
before producing a useful catalog result. The queries were removed; their
causal responsibility for that fault is not established. Round 72, with those calls
removed and the data staged, still resolves systemRed to clear and produces
one white frame (redPixels=0, same 0xac96b0693d991525 hash). Therefore resource
presence alone does not fix color resolution. Round 73 adds bundleForClass
paths and relevant stat failure codes to locate why the catalog is unused.

The independently verified functionType fix is committed as 69c4725.

Round 73's extra stat-error formatting/logging caused a host-side fault while
handling syscall 152 on /System/Library/PrivateFrameworks/CoreUI.framework.
No useful bundle-path result was produced, and this must not be called an
original CoreUI crash. Removed all newly added file-callback formatting and
logging; guest_files.cpp is restored to its starting contents. Round 74
retains only normal scene-phase bundle queries. Future file witnesses should
use preallocated records and format them outside the callback/signal path.

## Round 74-76: distinguish unloaded class from incorrect bundle mapping

Round 74 returns the correct UIKitCore bundle for UIColor. The query made
with getClass("CUIDesignLibrary") returned the main App bundle, but the class
argument was not yet recorded. bundleForClass:nil may return the main bundle,
so this is not evidence of an incorrect CoreUI-to-App bundle mapping.
Offline decoding of CoreUI's 161 class-list entries confirms CUIDesignLibrary,
CUIDesignLibraryCatalog and CUICatalog exist in this exact cache. Their names
have not simply disappeared in this OS version. Reproducible reader and class
list are under artifacts/coreui-design-resources/analysis.

Round 75/75b explicitly dlopen CoreUI before color inspection. Both reports
still have one white frame. HiLog is dropping tens of thousands of lines per
second, so the absent load/bundle log is not an absent-call witness. Round 76
adds a bounded normal-scene-phase colorProbe buffer to the final report's
message, cleared on every Execute; no formatting was added to trap callbacks.

At the end of this turn Round 76 is not a completed test. Its specific HDC
HAP file-send process remains live but has not reported completion. The HDC
hilog read and project-App force-stop command also await device responses.
Do not restart this deployment based only on an observation timeout. Check
those handles/processes first; the pending force-stop must finish before any
new run is accepted as clean. Current HAP contains `load=%p class=%p` rather
than the later `loadFn` diagnostic label (confirmed in its native library).
No B red frame or A regression success is claimed for these experiments.
