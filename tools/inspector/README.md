# Harmonios DeviceHub (`tools/inspector`)

A native macOS / desktop **DeviceHub + Mirroring** workbench for HarmonyOS devices running Harmonios, built with `nsh` and an embedded Rust HDC backend (`harmonios-inspector-native`).

## Highlights

- **Xcode DeviceHub Mode**: Unified macOS hidden title bar (`desktop={{ windowDrag: true }}`), persistent left **Devices** sidebar (live USB / wireless `hdc tconn` list, one-click device switching, copyable device identifier, Host PID & live FPS/CPU/PSS/GPU summary), full telemetry tabs (Performance, CPU Profiler, Memory & GPU, Network, Apps & Flags, Console Logs), and collapsible docked Mirror pane.
- **Compact Mirroring Mode (`⌘M`)**: Smoothly shrinks and locks the window to the device's native aspect ratio inside a dark titanium phone bezel, with optional **Always-on-Top (`floating`)** pinning.
  - **Auto-Hiding Top Hover Bar**: Move the pointer to the top edge to reveal window drag area, **Home (`⌘1`)**, **App Switcher (`⌘2`)**, **Spotlight (`⌘3`)**, floating **Keyboard** text injector, **Screenshot (`⌘S`)**, **Pin on Top**, and **Expand to DeviceHub (`⌘M`)**.
  - **Direct Touch & Gestures**: Double-buffered JPEG mirroring (`snapshot_display` + local HTTP server) with tap, long-press, drag-to-swipe trajectory overlay, clickable bottom Home Indicator, and `uitest uiInput` / `uinput` fallback injection.

## Run & Verify

```bash
cd tools/inspector

# Type-check Rust & TypeScript
nsh check

# Run Rust unit tests & headless UI tests
nsh test

# Launch native desktop app with hot reload
nsh dev
```
