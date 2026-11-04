# Component matrix results

Batch updated (UTC): `2026-11-04T05:31:33.963826+00:00`. Native reference execution was not run.

Evidence: `artifacts/component-matrix/guest-v2` (local ignored artifacts).
Device executable SHA-256: `06a6332d2833aaafd6224ccb23e3560b4c0e46d7783dbbe33199d768fd12b825`.
Source SHA-256: `ada66638aed0a68ff7353a0ebdaba1b08a1a40cbb5cf08c5dd842e1536e01396`. SDK: `27.0`.

Verdicts below come from bound screenshot/ROI evidence. Raw live results are
preserved separately; the visibility-log polling race does not erase red pixels
that are actually present in the saved screenshot. Offline analysis never
promotes a touch or post-touch-update verdict.

| Case | Component pixel features | Touch | Post-touch update | Main signal |
| --- | --- | --- | --- | --- |
| `uikit.color` | feature-check-pass | not-applicable | — | 0 |
| `swiftui.color` | feature-check-pass | not-applicable | — | 0 |
| `uikit.button` | feature-check-fail | blocked-no-component-callback | unverified | 0 |
| `swiftui.button` | not-rendered | blocked | — | 11 |
| `uikit.text` | feature-check-fail | not-applicable | — | 0 |
| `swiftui.text` | feature-check-fail | not-applicable | — | 0 |
| `uikit.image` | feature-check-fail | not-applicable | — | 0 |
| `swiftui.image` | feature-check-fail | not-applicable | — | 0 |
| `uikit.shape` | feature-check-pass | not-applicable | — | 0 |
| `swiftui.shape` | not-rendered | not-applicable | — | 11 |
| `uikit.gradient` | feature-check-pass | not-applicable | — | 0 |
| `swiftui.gradient` | not-rendered | not-applicable | — | 11 |
| `uikit.switch` | unverified | blocked | — | — |
| `swiftui.toggle` | not-rendered | blocked | — | 11 |
| `uikit.slider` | not-rendered | blocked | — | 5 |
| `swiftui.slider` | not-rendered | blocked | — | 11 |
| `uikit.textfield` | feature-check-fail | blocked-no-component-callback | unverified | 0 |
| `swiftui.textfield` | not-rendered | blocked | — | 11 |
| `uikit.scroll` | feature-check-pass | blocked-no-component-callback | unverified | 0 |
| `swiftui.scroll` | not-rendered | blocked | — | 11 |
| `uikit.table` | feature-check-fail | blocked-no-component-callback | unverified | 0 |
| `swiftui.list` | not-rendered | blocked | — | 11 |
| `uikit.navigation` | feature-check-fail | blocked-no-component-callback | unverified | 0 |
| `swiftui.navigation` | not-rendered | blocked | — | 11 |

Render feature counts: feature-check-fail=8, feature-check-pass=5, not-rendered=10, unverified=1.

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

Validation: both device and Simulator targets compile; nine Mac evidence-tool
checks pass. Native Simulator execution and full native visual parity are not
claimed. The device batch exits nonzero because the component matrix has real
failures and blockers.
