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
- Automatically scans connected HarmonyOS devices via `hdc list targets` (displaying device model such as `MRT-AL10`, target address, and active `fun.oboard.hamintosh` PID).
- Supports wireless device connection (`hdc tconn host:port`) right from the picker.
- Includes **Demo Mode** for offline UI inspection, and a **Switch Device** button in the top bar to switch devices at any time.

## Architecture

- **Embedded Rust `nshm` crate**: `ext/harmonios-inspector-native/`
  - `src/lib.rs`: `#[native_module("harmonios-inspector-native")]` exporting `InspectorNative` directly to QuickJS/TSX with auto-generated `.nsh/types/harmonios-inspector-native.d.ts`.
  - `src/backend.rs`: Background Rust threads for live `hilog` streaming, 1 Hz `/proc` CPU & per-thread sampling, 2s `hidumper --mem --show-gpumem` polling, on-demand `hiperf` CPU profiling, `uinput` remote control, `bm dump`/`aa start`/`aa force-stop`, and an embedded localhost (`127.0.0.1:0`) JPEG mirror endpoint for zero-overhead native `<Image>` rendering.
  - `src/parsers.rs`: Pure, unit-tested parsers for `hidumper`, `/proc`, `hilog` render/frame/GPU stages, JPEG SOF dimensions, and `hiperf` flamegraph + `llvm-addr2line` symbolization.
- **Native UI (`nsh` Gallery Theme + `nsh/base` + `<Canvas>` 2D)**:
  - Styled after [`longbridge/nsh/examples/gallery`](https://github.com/longbridge/nsh/tree/main/examples/gallery) via `theme.json` (lime-volt primary accent `#c6ef6a`/`#c4ec6a`, graphite-neutral Light & Dark surfaces, runtime Light/Dark theme switcher with dual-theme `<Canvas>` chart palettes) and macOS hidden `TitleBar` (`nsh.json`).
  - Built with `nsh/base` primitives (`TitleBar`, `ResizablePanelGroup`/`ResizablePanel`, `Tabs`, `Toolbar`, `Table`, `Accordion`, `Switch`, `Checkbox`, `ToggleGroup`, `Progress`, `ToastStack`/`ToastManager`, `Button`, `Input`) wrapped in `src/ui.tsx`.
  - Views: `App.tsx`, `src/components/DevicePicker.tsx`, `src/components/PerformanceTab.tsx`, `src/components/CpuProfilerTab.tsx`, `src/components/MemoryGpuTab.tsx`, `src/components/MirrorPane.tsx`, `src/components/AppsLogsTabs.tsx`, `src/charts.ts`.

## Verification

```bash
nsh check tools/inspector
nsh test tools/inspector
nsh build tools/inspector
```
