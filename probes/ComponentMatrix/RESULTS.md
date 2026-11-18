# Current device follow-up (2026-11-18)

The original `swiftui.toggle/swiftui-toggle.app` now renders in the shared
managed host. This supersedes its historical startup-fault result below for
the current runtime only. The loaded image UUID matches the packaged input.

The first install did not deliver native interaction. Follow-up diagnostics
fixed scene callback reentry, HID integer/stack argument layout, duplicate
UIKit delivery, and touch-view continuity. Long press then triggered the
original guest's `valueChanged(isOn: true)` and the native switch turned green.
The original thumb was visibly displaced downward beyond the track. A later
image-row preparation now passes off/on vertical alignment checks
(within 0.25 physical pixels); the original 20.5-pixel displaced frame is
rejected as a negative control. ContentB and dual Counter display, background timer/HTTP, and ten-click
regressions pass on the final runtime; the normal Toggle HAP cold launch
repeats the off/on/off geometry results.
Short clicks still did not change state, and the SwiftUI state-color region
remained red after the callback. Normal Toggle interaction and complete
SwiftUI state rendering therefore remain **not verified**.

Long press also exposed an unsupported IORegistry iterator request followed
by a rejected local RunLoop wakeup carrying a 40-byte activity vector.
The runtime now returns a genuine unsupported registry reply and retains
bounded auxiliary data with ordinary FIFO messages. Device evidence crossed
both prior terminal faults. This does not establish complete Liquid Glass:
the fixture has a white background and no blur/refraction acceptance exists.

Evidence: `artifacts/multiguest-20261118/toggle-request/` and
`artifacts/multiguest-20261118/toggle-input-route/`. See
`docs/single-host-multiguest-2026-11-18.md` for package identity, original
failures, screenshots, candidate/control results and recovery commands.

The remainder of this document records earlier runs with their original
runtime and gates; it is not a claim about the current runtime.

# Component matrix results

Batch updated (UTC): `2026-11-04T05:31:33.963826+00:00`. Native reference execution was not run.

Evidence: `artifacts/component-matrix/guest-v2` (local ignored artifacts).
Device executable SHA-256: `06a6332d2833aaafd6224ccb23e3560b4c0e46d7783dbbe33199d768fd12b825`.
Source SHA-256: `ada66638aed0a68ff7353a0ebdaba1b08a1a40cbb5cf08c5dd842e1536e01396`. SDK: `27.0`.

## Archived pre-gate full batch

The initial 24-case batch and the earlier focused repeat predate the strict
guest-readiness gate. Their screenshots are retained as raw audit data, but
**none are rendering evidence now**: reprocessing marks all 27 historical
captures `not-tested` because they lack a recorded successful live gate.
This deliberately withdraws the prior static-component pass/fail counts rather
than allowing a host loading surface or an old guest's frame to be misread as
the selected guest.

The raw lifecycle, signal and input observations remain useful diagnostics. In
particular, they do not establish that a component image, text, button or
SwiftUI shape was visible.

## Strict-gated device check

The first batch made after the live gate was added is
`artifacts/component-matrix/capture-ready/`:

| Case | Guest/display gate | Screenshot count | Rendering conclusion |
| --- | --- | --- | --- |
| `uikit.color` | ready | 1 (`before.jpeg`) | `feature-check-pass` |
| `swiftui.shape` | not ready | 0 | `not-tested` |

Thus the only current component-pixel conclusion is the UIKit Color fixture's
real red first frame. All other components require a fresh, bundle-scoped,
display-ready run before any pixel conclusion is made.

## Interpretation

Feature passes cover the named ROI features, not native visual identity or a
stable interactive application. A blank enabled high-contrast text interior
fails without OCR; other text requires recognition of the expected strings.
Missing/timed-out Vision OCR is unverified. Runtime signals, incomplete
captures and component features remain independent evidence.

The shared touch queue has no UIKit consumer in the current runtime. Some
probes also finish or fault before input can be exercised. Host Down/Up logs
and a successful input command are insufficient for a control pass; they only
show Harmony ingress, not UIKit/SwiftUI event delivery.

## First fault locations

| Case | Status | Cache PC |
| --- | --- | --- |
| `swiftui.button` | dyld-execution-fault | `0x40be18` |
| `swiftui.shape` | dyld-execution-fault | `0x40b688` |
| `swiftui.gradient` | dyld-execution-fault | `0x40be18` |
| `swiftui.toggle` | dyld-execution-fault | `0x40be18` |
| `uikit.slider` | dyld-execution-fault | `0x490e2bc` |
| `swiftui.slider` | dyld-execution-fault | `0x40be18` |
| `swiftui.textfield` | dyld-execution-fault | `0x40be18` |
| `swiftui.scroll` | dyld-execution-fault | `0x40be18` |
| `swiftui.list` | dyld-execution-fault | `0x40be18` |
| `swiftui.navigation` | dyld-execution-fault | `0x40be18` |

These offsets are observations tied to this cache build, not addresses to
patch or reuse in a different system image. No rendering/root-cause claim is
inferred solely from a crash being inside libobjc.

## Historical transport diagnostic

The local and sandbox PNG hashes agreed in historical focused installations:
`1e6bede74ac64ac34f2ac46652f8ae093602a3c4585b97a98ed87183a6ec4101`.
That checks file transport only; it does not prove guest ImageIO decode,
image-layer compositing, or that a display-ready guest was shown. The related
pixel screenshots are excluded under the new gate.

The cache package observed during these runs has primary UUID
`55c72a0a0bfa3cd1b18ca83ff3411ac3`, PAC mode `strip`, transform version 2.
Initial full-install HSP identity evidence is retained under the first case's
`install/` folder. Fault offsets above belong to this environment.

## Next implementation boundaries

1. Establish a sustained guest lifetime and consume/deliver queued touch events
   through the real UIKit path. Host event acceptance alone currently passes no
   control callback test.
2. Inspect the missing text/image drawing path: decoded content, layer drawing,
   `contents` and texture upload/compositing are separate checks. Empty visible
   regions alone do not establish a font-only or Render Server root cause.
3. Reduce the first SwiftUI Button/Shape/Gradient object faults using the saved
   registers and image-relative PCs, without converting observations into fixed
   addresses or silently weakening the component fixtures.

Validation: both device and Simulator targets compile; fourteen Mac evidence-tool
checks pass. Native Simulator execution and full native visual parity are not
claimed. The device batch exits nonzero because the component matrix has real
failures and blockers.

## Screenshot readiness correction

The original batch took screenshots before the guest presentation/display was
ready. Those images are not component evidence and are excluded from analysis
and the contact sheet. The earlier focused repeat also predates the strict
recorded gate and is therefore excluded; it cannot be silently promoted.

The live probe now requires matching guest-launch and appearance events, valid
component/window geometry and a display-ready marker scoped to the selected
bundle before requesting a screenshot. Failure paths save logs only; `debug
collect --no-screenshot` prevents a second capture path. A missing-ready case
is `not-tested`, not a component pixel failure. Blank content in an actually
started/rendered guest remains a valid rendering-defect screenshot.

Device verification at `artifacts/component-matrix/capture-ready/` confirms:

- UIKit Color became ready and produced exactly one `before.jpeg`; the CLI
  collector recorded screenshot suppression and produced no duplicate image.
- SwiftUI Shape did not become ready, was marked `not-tested`, and produced
  zero JPEGs, including failure and collector paths.

The original raw records remain unchanged for audit; new analysis and the
regenerated contact sheet apply the readiness filter.
