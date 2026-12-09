# Harmonios Inspector (`nsh.dev` + Embedded Rust)

Flutter-DevTools-style visual inspector and profiler for Harmonios on HarmonyOS devices, built as a self-contained [Native Shell (`nsh`)](https://nsh.dev) mixed app (TSX + Canvas 2D UI with an embedded Rust `nshm` backend crate in `ext/harmonios-inspector-native/`).

**No external Python server or launcher script is required** — just run `nsh run` or `nsh dev` directly!

## Quick Start

```bash
# Launch native macOS AppKit window directly (no external daemon needed)
nsh dev tools/inspector
# or
nsh run tools/inspector
```

On startup, Harmonios Inspector opens on the **Device Picker** screen:
- Automatically scans connected HarmonyOS devices via `hdc list targets` (displaying device model such as `MRT-AL10`, target address, and active `fun.oboard.harmonios` PID).
- Supports wireless device connection (`hdc tconn host:port`) right from the picker.
- Includes **Demo Mode** for offline UI inspection, and a **Switch Device** button in the top bar to switch devices at any time.

## Architecture

- **Embedded Rust `nshm` crate**: `ext/harmonios-inspector-native/`
  - `src/lib.rs`: `#[native_module("harmonios-inspector-native")]` exporting `InspectorNative` directly to QuickJS/TSX with auto-generated `.nsh/types/harmonios-inspector-native.d.ts`.
  - `src/backend.rs`: Background Rust threads for live `hilog` streaming, 1 Hz `/proc` CPU & per-thread sampling, 2s `hidumper --mem --show-gpumem` polling, on-demand `hiperf` CPU profiling, `uitest uiInput` touch/long-press/swipe/key/text injection (with `uinput` fallback & automatic post-input frame wake-up), `bm dump`/`aa start`/`aa force-stop`, dedicated non-blocking `hm-mirror-capture` thread (`snapshot_display -f ... -t jpeg` + `hdc file recv`), `<1ms` RAM-served localhost JPEG mirror endpoint (`nsh.json` grants `capabilities.network.hosts: ["127.0.0.1", "localhost"]`), and one-click `~/Downloads` screenshot export.
  - `src/parsers.rs`: Pure, unit-tested parsers for `hidumper`, `/proc`, `hilog` render/frame/GPU stages, JPEG SOF dimensions, and `hiperf` flamegraph + `llvm-addr2line` symbolization.
- **Native UI (`nsh` Gallery Theme + Motion + `nsh/base` + `<Canvas>` 2D)**:
  - Styled after [`longbridge/nsh/examples/gallery`](https://github.com/longbridge/nsh/tree/main/examples/gallery) via `theme.json`, `src/finishes.json`, `src/icons.tsx`, and `Scrollbar.setTheme(...)` (lime-volt primary accent `#c6ef6a`/`#c4ec6a`, graphite-neutral Light & Dark surfaces, halftone dot-matrix banner, runtime System/Light/Dark appearance switcher, and dual-theme `<Canvas>` chart palettes) with macOS hidden `TitleBar` (`nsh.json`).
  - Uses Gallery native UI-thread animations (`follow` springs for Switch/Checkbox/Tab titles, `pressSink(0.97)` tactile buttons, `GAppear` staggered card entrance, `popInStyles`/`PopIn` 150ms scale+fade+slide overlays, `AccordionPanel reveal` & `Collapsible reveal` spring height transitions, `Progress` 180ms glide & infinite alternating `keyframes` sweep, animated `handleThumbClass`, tap ripple motion, and swipeable `Toast` transitions).
  - Built with `nsh/base` primitives (`TitleBar`, `ResizablePanelGroup`/`ResizablePanel`, `Tabs`, `Toolbar`, `Table`, `Accordion`, `Collapsible`, `Switch`, `Checkbox`, `Select`, `Slider`, `Command`, `Dialog`, `AlertDialog`, `Menu`, `Popover`, `Progress`, `Scrollbar`, `ToastStack`/`ToastManager`, `Button`, `Input`) wrapped in `src/ui.tsx`.
  - Keyboard shortcuts: `⌘K` Command Palette, `⌘B` Toggle Navigation Sidebar, `⌘M` Toggle Docked Mirror.
  - Views: `App.tsx`, `src/components/DevicePicker.tsx`, `src/components/PerformanceTab.tsx`, `src/components/CpuProfilerTab.tsx`, `src/components/MemoryGpuTab.tsx`, `src/components/MirrorPane.tsx`, `src/components/AppsLogsTabs.tsx`, `src/charts.ts`.

## Verification

```bash
nsh check tools/inspector
nsh test tools/inspector
nsh build tools/inspector
```
