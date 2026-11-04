# Component matrix results

Batch updated (UTC): `2026-11-04T05:31:33.963826+00:00`. Native reference execution was not run.

Evidence: `artifacts/component-matrix/guest-v2` (local ignored artifacts).
Device executable SHA-256: `06a6332d2833aaafd6224ccb23e3560b4c0e46d7783dbbe33199d768fd12b825`.
Source SHA-256: `ada66638aed0a68ff7353a0ebdaba1b08a1a40cbb5cf08c5dd842e1536e01396`. SDK: `27.0`.

Verdicts below come from bound screenshot/ROI evidence. Raw live results are
preserved separately. Screenshots without confirmed guest launch, component
presentation, geometry and visible guest frame are excluded from analysis
and the contact sheet. Offline image pixels never override readiness.

| Case | Component pixel features | Touch | Post-touch update | Main signal |
| --- | --- | --- | --- | --- |
| `uikit.color` | feature-check-pass | not-applicable | — | 0 |
| `swiftui.color` | not-tested | not-applicable | — | 0 |
| `uikit.button` | feature-check-fail | blocked-no-component-callback | unverified | 0 |
| `swiftui.button` | not-tested | blocked | — | 11 |
| `uikit.text` | feature-check-fail | not-applicable | — | 0 |
| `swiftui.text` | feature-check-fail | not-applicable | — | 0 |
| `uikit.image` | feature-check-fail | not-applicable | — | 0 |
| `swiftui.image` | feature-check-fail | not-applicable | — | 0 |
| `uikit.shape` | feature-check-pass | not-applicable | — | 0 |
| `swiftui.shape` | not-tested | not-applicable | — | 11 |
| `uikit.gradient` | feature-check-pass | not-applicable | — | 0 |
| `swiftui.gradient` | not-tested | not-applicable | — | 11 |
| `uikit.switch` | not-tested | blocked | — | — |
| `swiftui.toggle` | not-tested | blocked | — | 11 |
| `uikit.slider` | not-tested | blocked | — | 5 |
| `swiftui.slider` | not-tested | blocked | — | 11 |
| `uikit.textfield` | feature-check-fail | blocked-no-component-callback | unverified | 0 |
| `swiftui.textfield` | not-tested | blocked | — | 11 |
| `uikit.scroll` | feature-check-pass | blocked-no-component-callback | unverified | 0 |
| `swiftui.scroll` | not-tested | blocked | — | 11 |
| `uikit.table` | feature-check-fail | blocked-no-component-callback | unverified | 0 |
| `swiftui.list` | not-tested | blocked | — | 11 |
| `uikit.navigation` | feature-check-fail | blocked-no-component-callback | unverified | 0 |
| `swiftui.navigation` | not-tested | blocked | — | 11 |

Render feature counts: feature-check-fail=8, feature-check-pass=4, not-tested=12.

Remaining/unrun cases: 0.

## Interpretation

Feature passes cover the named ROI features, not native visual identity or a
stable interactive application. A blank enabled high-contrast text interior
fails without OCR; other text requires recognition of the expected strings.
Missing/timed-out Vision OCR is unverified. Runtime signals, incomplete
captures and component features remain independent evidence.

The shared touch queue has no UIKit consumer in the current runtime. Some
probes also finish or fault before input can be exercised. Host Down/Up logs
and a successful input command are insufficient for a control pass. The
existing host onTouch log uses unsupported float formatting, so its displayed
handled field is not interpreted by the runner.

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

## Focused repeat and file transport check

A second batch at `artifacts/component-matrix/verification/` used the same
executable and the updated live collector (visibility grace/fresh-report checks):

| Case | Repeat result | Observation |
| --- | --- | --- |
| `swiftui.color` | feature-check-pass | Real red component pixels and the visibility marker agree. |
| `uikit.image` | feature-check-fail | File hash matches; expected checker pixels are still absent. |
| `uikit.button` | incomplete / no valid frame | The repeat timed out with the host process alive; the first batch's blue background is not stable-rendering acceptance. |

The local and sandbox PNG hashes agree in all three focused installations:
`1e6bede74ac64ac34f2ac46652f8ae093602a3c4585b97a98ed87183a6ec4101`.
This verifies transport, not guest ImageIO decode or image-layer compositing.
The final stalled test host was explicitly stopped after evidence collection.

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

The original batch took some screenshots before the guest presentation/display
was ready. Those images are not component evidence and are now excluded from
analysis and the contact sheet. In particular the historical first SwiftUI Color
capture lacks the visibility confirmation; its separately confirmed repeat is
retained above rather than silently promoting that historical capture.

The live probe now requires matching guest-launch and appearance events, valid
component/window geometry and the host display-ready marker before requesting a
screenshot. Failure paths save logs only; `debug collect --no-screenshot` prevents
a second capture path. A missing-ready case is `not-tested`, not a component
pixel failure. Blank content in an actually started/rendered guest remains a
valid rendering-defect screenshot.

Device verification at `artifacts/component-matrix/capture-ready/` confirms:

- UIKit Color became ready and produced exactly one `before.jpeg`; the CLI
  collector recorded screenshot suppression and produced no duplicate image.
- SwiftUI Shape did not become ready, was marked `not-tested`, and produced
  zero JPEGs, including failure and collector paths.

The original raw records remain unchanged for audit; new analysis and the
regenerated contact sheet apply the readiness filter.
