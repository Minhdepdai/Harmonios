# SwiftUI content-loss native reference matrix

Three independent, minimal iOS apps isolate UIKit presentation, explicit SwiftUI hosting, and native SwiftUI scene ownership. They use only public Apple APIs. There is no private API, method swizzling, cache/runtime patching, target-app rewrite, manual appearance forwarding, or nested `RunLoop`.

| Variant | Entry point | Content and geometry |
| --- | --- | --- |
| A | `Sources/A.swift`: UIKit `AppDelegate` + `SceneDelegate` | A plain `UIView` with `backgroundColor = .red`, mounted in a normal `UIWindow`. The content frame is exactly `(0, 0, 320, 480)` points. |
| B | `Sources/B.swift`: UIKit `AppDelegate` + `SceneDelegate` | `UIHostingController(rootView: Color.red.onAppear { ... })`, using normal `addChild` / `addSubview` / `didMove` containment and the same `(0, 0, 320, 480)` content frame. |
| C | `Sources/C.swift`: native SwiftUI `@main App` / `WindowGroup` | Plain full-window `Color.red` with only `onAppear` attached. C does **not** have a forced 320×480 region; the actual full-window bounds are recorded. No safe-area, frame, window, or scene workaround is applied. |

For A/B the container is white outside the fixed red region. C intentionally retains native `WindowGroup` geometry rather than pretending it matches A/B. `Sources/README.md` documents scene delegate names and source-level contracts.

## Fixed physical-device environment

The active reference target is the physical **iPhone 14 Pro** requested for this investigation:

- UDID `00008120-000118802693C01E`
- model `iPhone15,2`
- iOS `27.0.1 (24A446)`, Developer Mode enabled
- Xcode 27 / arm64 `iphoneos27.0` SDK
- Python 3 with Pillow for PNG pixel counting

No Simulator or VM is started by the physical workflow. The scripts use direct `swiftc`, `codesign`, and `devicectl`; they do not use an Xcode project, the old Python device chain, or any Harmonios runtime/cache code.

Signing uses the existing local Apple Development identity and wildcard provisioning profile by default. The profile includes the physical device and has `get-task-allow=true`. For each app, `build.sh` converts `4BW9A5AQB5.*` to the explicit application identifier `4BW9A5AQB5.org.harmonios.contentmatrix.{a,b,c}` in the signed entitlements. Local signing material is never committed to this probe.

## Reproduce the physical-device matrix

For Harmony guest runs, package the CoreUI color resources from an installed
iOS 27 runtime before building the HAP:

```sh
python3 probes/SwiftUIContentMatrix/stage_coreui.py /path/to/RuntimeRoot
```

This copies CoreUI's metadata and iOS color catalogs into the ignored generated
sysroot resources, merges its manifest, and records source build and SHA-256
values. It copies no Apple executable. The HAP deploys these files through the
App sandbox. Simulator resources are useful for diagnosis; record their build
and do not claim an exact physical-device palette match from a different build.

The Mac renderer density/resize check is independent of iOS deployment:

```sh
bash tests/run_ca_layer_scale_mac.sh
```

It checks 1×, 2×, 3.5× and changing window dimensions without changing the
original layer tree. A/B deliberately keep their 320×480 point content view;
that view should not be stretched to fill the guest window.

From the repository root:

```sh
./probes/SwiftUIContentMatrix/run.sh all
```

The bounded script rebuilds, signs, installs, and runs A, B, then C using only `devicectl` device operations. For each variant it:

1. Builds an arm64 device `.app` and IPA, verifies the code signature, and records signed entitlements and undefined symbols.
2. Installs with `devicectl device install app` (60-second command timeout).
3. Launches with `--terminate-existing --console`, preserving the console while bounding the console command to 60 seconds.
4. Polls `Documents/diagnostics` in the app data container for up to 30 seconds with `devicectl device info files`.
5. Copies `Documents/diagnostics` using `devicectl device copy from`, and captures the physical screen using `devicectl device capture screenshot`.
6. Resolves the launched device PID, terminates the app with `devicectl device process terminate`, and reaps the console client. The exit trap applies the same cleanup to an interrupted run.

The device UDID and local signing inputs can be overridden without editing the script:

```sh
DEVICE_UDID=00008120-000118802693C01E \
CODE_SIGN_IDENTITY=F6DAB165255781A27F0377ACA75933AFAD6296F9 \
PROVISIONING_PROFILE="$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles/62c095c5-8e61-4208-a0a8-b799692976be.mobileprovision" \
  ./probes/SwiftUIContentMatrix/run.sh all
```

Run one variant with `./probes/SwiftUIContentMatrix/run.sh A` (or `B` / `C`). Reprocess only existing PNG/JSON evidence and regenerate the mechanical matrix, without building or launching anything:

```sh
python3 ./probes/SwiftUIContentMatrix/Tools/reprocess.py \
  ./artifacts/swiftui-content-matrix/native
python3 ./probes/SwiftUIContentMatrix/Tools/summarize.py \
  ./artifacts/swiftui-content-matrix/native
```

## Signed build/IPA only

```sh
export CODE_SIGN_IDENTITY=F6DAB165255781A27F0377ACA75933AFAD6296F9
export PROVISIONING_PROFILE="$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles/62c095c5-8e61-4208-a0a8-b799692976be.mobileprovision"
./probes/SwiftUIContentMatrix/build.sh all device
```

Signed apps are `artifacts/swiftui-content-matrix/native/build/{A,B,C}/ContentMatrix{A,B,C}.app`; signed IPAs are `artifacts/swiftui-content-matrix/native/device-ipa/ContentMatrix{A,B,C}.ipa`. Building/signing an IPA is not evidence that the Harmony guest implements every imported Swift/SwiftUI ABI symbol; see each build's `undefined-symbols.txt` for the actual imports.

Ad-hoc signing remains available for Harmony-side loader experiments by setting `CODE_SIGN_IDENTITY=-` and omitting `PROVISIONING_PROFILE`; it is not the physical-iPhone installation path.

## First physical native observations

The completed iPhone 14 Pro run produced signed builds, active foreground scenes, key visible windows, 24 display-link callbacks, one transaction completion, red layer evidence, red-dominant offscreen renders, and red-dominant physical screenshots for **all three variants**. B/C each recorded one real SwiftUI `onAppear`; B also passed the explicit hosting-containment check. No capture used the fallback. `summary.json` has `allPass: true`.

Percentages below are for the content region (full 393×852 window for C), with no black safe-area pixels removed:

| Variant | Actual content / red-layer geometry | Offscreen `CALayer.render` red-dominant | Physical-screen red-dominant | Physical-screen pure red / black |
| --- | --- | ---: | ---: | ---: |
| A | Content 320×480; plain `UIView` layer 320×480 | 100% | 99.585938% | 99.543403% / 0% |
| B | Content 320×480; SwiftUI red layer 320×421 at y=59; top safe area 59 | 87.708333% | 87.708333% | 0% / 11.939236% |
| C | Full window 393×852; SwiftUI red layer 393×759 at y=59; safe areas top 59, bottom 34 | 89.084507% | 89.084507% | 0% / 10.646406% |

A's dominant color is `(255,0,0)`. Native SwiftUI B/C use `(255,66,70)`—a pure-red-only classifier incorrectly reports zero red for them. Their red `CALayer` has delegate `_SwiftUILayerDelegate`, background RGBA approximately `(1, 0.2588235, 0.2705882, 1)`, and `contents.present == false`. Nevertheless, public `CALayer.render(in:)` generates red-dominant local offscreen images for B/C. This is direct evidence that local layer rendering can generate the content without a non-nil `layer.contents`; it is not a claim about every rendering path.

A's lightweight `devicectl info files` polls timed out even though the subsequent diagnostics copy and screenshot succeeded. The runner now treats copied diagnostics as authoritative; the initial false-negative status and recovery are preserved in A's `run-state.json`. All color metrics were reprocessed offline from the original PNGs without rerunning the apps.

These are single-capture static-content references, not second-frame, animation, touch, or Harmony guest acceptance. The physical screen compositor may still use remote services. Local `CALayer.render` success and on-screen compositing are separate observations; neither alone proves that a remote Render Server is or is not required for another local rendering path.

## Harmony guest comparison

Use the same signed IPAs sequentially, with no cache repack or force option during ordinary runs:

```sh
harmonios install artifacts/swiftui-content-matrix/native/device-ipa/ContentMatrixA.ipa \
  --device 10.0.0.140:37269 --no-launch
harmonios run-device --device 10.0.0.140:37269 --no-clean \
  --ability HarmoniosSpecifiedAbility --timeout 90 \
  --output artifacts/swiftui-content-matrix/guest/A
# Repeat with B and C only after the preceding report and hilog have been preserved.
```

The completed guest matrix and first-divergence analysis are documented in `docs/swiftui-content-matrix.md`; the machine-readable result is `artifacts/swiftui-content-matrix/comparison.json`. A/B stop at a missing LC_MAIN entry witness because their real `0xa9be4ff4` prologue is not the converter's sole supported `0xa9bf7bfd` form. C reaches window/onAppear but has no red SwiftUI sublayer and no post-onAppear continuation. Native A/B/C success must not be represented as guest success.

## Artifact map

For each variant `V` in `A`, `B`, `C`, paths below are under `artifacts/swiftui-content-matrix/native/`:

| Path | Evidence |
| --- | --- |
| `runs/V/build.log` | Compiler, profile, signing, and packaging result. |
| `runs/V/install.log`, `runs/V/install.json` | Physical-device installation result. |
| `runs/V/console.log`, `runs/V/launch.json` | Launch and distinctive early lifecycle/capture markers. |
| `runs/V/files-poll.log`, `runs/V/copy.log` | Bounded app-container polling and diagnostics transfer. |
| `runs/V/screenshot.log`, `runs/V/screenshot.json` | Physical screenshot command result. |
| `runs/V/terminate.log` | Device-PID termination result. |
| `runs/V/native/diagnostics.json` | In-app public-API scene/window geometry, events, containment, layer trees, transaction/display-link evidence, render metadata, and errors. If the device copy adds a directory level, the runner/summarizer also recognizes `native/diagnostics/diagnostics.json`. |
| `runs/V/native/window-layer.png` | Full-window `CALayer.render(in:)` offscreen render. |
| `runs/V/native/window-hierarchy.png` | Full-window `UIView.drawHierarchy(..., afterScreenUpdates: true)` render. |
| `runs/V/native/content-layer.png` | Content-region `CALayer.render(in:)` render; full window for C. |
| `runs/V/native/content-hierarchy.png` | Content-region `drawHierarchy` render; full window for C. |
| `runs/V/device-screenshot.png` | Actual physical-iPhone screen captured by `devicectl`. |
| `runs/V/screenshot-analysis.json` | Full-screen and content-crop pure-red/red-dominant/blue/black/white/other counts for the physical screenshot. |
| `runs/V/color-observations.json` | Offline reprocessing of original native renders and physical screenshot, including exact top RGBA colors, counts, fractions, dimensions, and hashes. |
| `summary.json` | Mechanical pass/fail matrix generated from the raw evidence. |
| `environment.json` | Exact physical device, SDK, compiler, and cleanup environment. |

## What the diagnostics mean

- A/B start after real `ProbeViewController.viewDidAppear`; C starts on the main queue after real `Color.red.onAppear` finds the existing key window.
- A `CADisplayLink` records actual frame timestamps. Capture normally occurs after 24 frames and a `CATransaction` completion block. A bounded three-second main-queue fallback preserves evidence if frame delivery stops; `capture.reason`, `displayLink.frameCount`, and fallback flags distinguish the paths.
- A/B record explicit view-controller appearance/layout callbacks and container `layoutSubviews` / `draw(_:)`. The plain red A view itself is not subclassed. C's internal SwiftUI/UIKit layout and draw callbacks are deliberately not intercepted.
- Both model and presentation `CALayer` trees are recursive and include class, geometry, background RGBA, contents presence/type/CGImage size, opacity/opaque/hidden state, masks, delegate class, and sublayers. B also has explicit public parent/children/view/window/subview containment evidence.
- Pixel classes use RGBA8 thresholds. `pureRed` requires alpha ≥ 240, red ≥ 240, green/blue ≤ 15. `redDominant` separately allows green/blue ≤ 100 and includes native SwiftUI's measured `(255,66,70)`. Blue, black, white, other, and all fractions are recorded independently. The summary's high-coverage red-dominant threshold is 85%; pure red is informational and is not required for SwiftUI success.

**Evidence boundaries:** a red layer or offscreen image is distinct from on-screen pixels. Render Server usage in an Apple environment, if observed separately, would not by itself prove that Render Server is required for local content generation. Physical-iPhone success is a native reference result, not proof of Harmony guest rendering or lifecycle equivalence.

Earlier Simulator infrastructure attempts failed before any A/B/C app build or launch and produced no pixel evidence. Their errors are preserved only as historical non-results in `artifacts/swiftui-content-matrix/native/historical/simulator-infrastructure-failures.md`; they are not part of the physical-device pass/fail matrix.
