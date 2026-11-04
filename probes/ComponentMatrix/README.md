# UIKit / SwiftUI component rendering and input matrix

One public-API app executable, 24 isolated bundle configurations, and a serial
Harmony runner. Probes live here; generated apps, logs, images and reports live
under ignored `artifacts/component-matrix/`. No Apple private API or direct
control action invocation is used by the fixtures. The shared host currently
uses the existing ContentMatrix `containerViewDrawRect` marker to retry scene
snapshots; this probe emits it only from its genuine `UIView.draw` callback.

## Cases

| UIKit | SwiftUI | Required evidence |
| --- | --- | --- |
| `uikit.color` | `swiftui.color` | Red component ROI |
| `uikit.text` | `swiftui.text` | “Hello UIKit/SwiftUI” **and** “鸿蒙” in component ROI |
| `uikit.image` | `swiftui.image` | Bundled red/green/blue checker image |
| `uikit.shape` | `swiftui.shape` | Green rounded shape |
| `uikit.gradient` | `swiftui.gradient` | Red and blue gradient regions |
| `uikit.button` | `swiftui.button` | “Tap me”; actual `buttonAction`; state indicator changes |
| `uikit.switch` | `swiftui.toggle` | Switch/toggle appearance; actual `valueChanged` |
| `uikit.slider` | `swiftui.slider` | Slider track; drag; actual changed value |
| `uikit.textfield` | `swiftui.textfield` | Placeholder; real editing/text-change events |
| `uikit.scroll` | `swiftui.scroll` | Stripes; real scroll offset change |
| `uikit.table` | `swiftui.list` | Rows; actual row selection |
| `uikit.navigation` | `swiftui.navigation` | Link/button; actual detail-screen appearance |

Static SwiftUI cases use separate `UIHostingController` root types, including
a minimal plain `Color.red` baseline. Interactive cases have individual View
and `@State` types; a combined switch body does not contaminate their metadata.
There is no common text caption in non-text cases. Interactive fixtures have
a red state indicator which changes to blue after the real component callback.
SwiftUI scroll observes `contentOffset` rather than treating a drag recognizer
callback as proof of scrolling.

## Build on Mac

Requires Xcode with the iOS 27 SDK, Python 3 with Pillow, and `harmonios`/`hdc`
on PATH for Harmony runs. Native Vision OCR is optional evidence: unavailable
recognition remains unverified.

```sh
python3 probes/ComponentMatrix/build.py
python3 probes/ComponentMatrix/build.py --platform simulator
python3 -m unittest discover -s probes/ComponentMatrix -p 'test_*.py'
```

Device apps use `arm64-apple-ios27.0` and an ad-hoc signed executable with debug
entitlements for the Harmony loader. They are not development-signed physical
iPhone packages. Simulator builds provide compile coverage only until they are
actually installed/run on a booted simulator. This runner never boots one.

Each platform's `builds.json` records the SDK, compiler command, source hash,
executable hash, app identifiers and plist hashes. Every case uses byte-identical
executable code; only the public app bundle's `ProbeCase` metadata changes.
The compiled source is retained as `source-used.swift` alongside that manifest.

## Run on Harmony

```sh
# All 24 cases, one after another; first case builds/installs the host.
python3 probes/ComponentMatrix/run.py --device DEVICE_ID

# Focused follow-up using an already installed identical probe executable.
python3 probes/ComponentMatrix/run.py uikit.button swiftui.button \
  --device DEVICE_ID --reuse-host --output artifacts/component-matrix/buttons
```

The first normal case uses `harmonios install`, then `harmonios run --fast`.
Subsequent cases use `install --guest-only` and the identical native executable;
the runner checks its SHA-256 before reuse. A new executable requires a normal
first install. Each fixture has a distinct bundle identifier so the CLI can
select its pushed bundle explicitly and reject reports from another fixture.
The runner also checks the case identifier reported by the executable itself.

Host selection/builds are serial. A completed or interrupted batch stops its
shared test host in teardown. Guest-only transfers verify the fixture PNG
SHA-256 in the sandbox before image interpretation. The runner waits for both
component geometry and the host's **valid guest frame visible for BUNDLE_ID**
marker, or an actual final report.
A GPU fence alone is insufficient: it can complete with an empty texture while
the host still displays its loading overlay. Screenshot transport is gated on
matching guest launch/presentation events, valid component/window geometry and
the host display-ready marker. If any gate fails, only logs/status are kept;
no before/after/failure screenshot is requested. Collection always passes
`--no-screenshot` so the underlying CLI cannot capture a startup screen either. A missing visible frame blocks
touch rather than interpreting taps on that overlay as guest interaction.
Screen pixels are mapped from recorded guest window/target geometry; no phone
resolution or 3.5× constant is embedded in the runner. Current device runs assume
the host occupies the full portrait display; floating-window screen offsets are
not validated by this runner yet.

Actual input uses the device's `uitest uiInput` click/swipe/text commands. No
`sendActions`, delegate invocation, synthetic state mutation, or private UIKit
touch objects are used. Before/after screenshots and matching probe events are
kept separately. Touch requires the expected component callback; frame-update
acceptance additionally requires changed state-indicator pixels. A screenshot
change alone can be an unrelated first-frame arrival and does not pass input.
OCR runs **after input capture** and is bounded to five seconds. Missing/timed-out
Mac Vision OCR makes nonuniform text regions unverified. A uniform interior with
no visible foreground contrast fails the enabled high-contrast text fixture
without OCR; it does not diagnose whether glyph generation or compositing failed.

## Evidence and verdicts

Each case stores install/launch logs, probe events, runtime status and
`result.json`. Only ready cases store `before.jpeg` and optional `after.jpeg`;
unready/error cases keep logs and status without a screenshot. Input command
output is retained when an interaction can actually be exercised. `summary.json`
is updated after every case and explicitly lists remaining cases. Source and
build-manifest snapshots are retained with each batch.

- `feature-check-pass` means the expected feature was found in the actual
  component ROI. It does not claim native pixel identity, complete styling,
  rounded-corner accuracy, typography parity or animation correctness.
- `not-rendered` / `feature-check-fail` / `unverified` preserve different causes.
- Touch callbacks and changed pixels are independent verdicts. An input command
  returning zero and host `onTouch handled=1` do not prove UIKit delivery.
- Runtime status/signal and first-frame feature results are independent. A
  later crash must not erase a real first frame or become a whole-app pass.
- A batch exits nonzero for blocked, unverified, failed or faulted cases.

The host mirror preserves at most 128 structured `[HarmoniosProbe]` records,
each at most 2 KiB, in the `HarmoniosProbe` HiLog tag per execution. This bounded
diagnostic channel survives the ordinary startup-console cap; it does not drive
rendering or touch delivery. The host also logs when its existing frame-visible
state becomes true.

The initial source audit found that `native/platform/execution_probe/input.cpp`
only enqueues/clears `guestTouchQueue`; no consumer delivers these events to
UIKit. The diagnostic guest lifetime is also finite. Record these as common
input/lifecycle blockers when seen, rather than claiming every individual
control implementation is independently broken.

Native reference execution is reported separately. Mac compile success, host
process presence, window creation and component-tree records are not substitutes
for visible guest pixels or actual control callbacks.

Saved image evidence can be reprocessed without launching an app or changing
the raw `result.json` verdicts:

```sh
python3 probes/ComponentMatrix/Tools/reprocess.py artifacts/component-matrix/guest-v2
```

This emits separate `analysis.json` / `analysis-summary.json` files. It requires
stored launch, presentation, geometry, report and display-ready evidence before
using a historical screenshot. Image pixels cannot override missing readiness.
It never promotes a touch verdict or fabricates a callback.
The live runner now includes a bounded visibility-poll grace period and checks
report freshness in addition to bundle identity.

Create a human-readable table and contact sheet after offline reprocessing:

```sh
python3 probes/ComponentMatrix/Tools/report.py artifacts/component-matrix/guest-v2 \
  --markdown probes/ComponentMatrix/RESULTS.md
```

The contact sheet includes only confirmed display-ready guest captures. It
never falls back to startup/failure screenshots. Existing historical screenshots
remain outside the sheet if launch/display readiness was not confirmed. A
started guest with blank text/image content still retains its real screenshot
as a rendering defect; a guest that never becomes ready retains logs only. See [RESULTS.md](RESULTS.md) for the first
complete Harmony batch. Fourteen Mac-side evidence-tool regression tests and both
platform compilations pass; the device matrix itself has failures/blockers.
