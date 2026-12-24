# HarmoniosLite Architecture

This document describes the 3-layer architecture of **HarmoniosLite**, designed to run unmodified ARM64 iOS applications on **HarmonyOS NEXT** (`6.1.1(24)`) with minimal disk duplication, low memory overhead, and near-native performance on Kirin 9000S / Maleoon 910 hardware.

---

## Design Goals

1. **Zero Cache Duplication**: Store the ~7 GB iOS `dyld_shared_cache` and runtime libraries **once** on device, shared across every installed iOS app.
2. **Zero Background Daemon Bloat**: Eliminate the ~55 iOS background daemons normally required to boot iOS userspace by serving their IPC/XPC contracts directly in-process in Rust.
3. **1 Process per iOS App**: Isolate each running iOS app in its own HarmonyOS process and sandbox directory (`guest-data/<bundleId>`) with clean lifecycle management.
4. **Hardware-First Tuning**: Address real constraints of Kirin 9000S CPUs and Maleoon 910 GPUs (4 GB GPU VA window, ARMv8.2+LSE+DotProd+RCPC ISA, clean page reclamation, gesture-safe viewport scaling).

---

## Layer 1: Shared Base HSPs (`ohos/base-runtime` + `ohos/base-ioscache`)

### Why Same-Bundle HSP Sharing + `SpecifiedAbility`?

On HarmonyOS NEXT, there are two kinds of Harmony Shared Packages (HSPs):
- **Cross-bundle (Integrated/Shared) HSPs**: Require enterprise or AppGallery-signed cross-app distribution certificates. Standard developer sideloading certificates **cannot** share an HSP across different `bundleName`s.
- **In-bundle (Same-bundle) HSPs**: Any number of HAP modules inside the **same** `bundleName` (`fun.oboard.harmonios.lite`) can depend on and map the same HSPs directly from read-only package storage with standard developer signing.

If each iOS app were packaged under a separate `bundleName`, every app would either fail to link the shared HSP during dev sideloading or have to embed its own ~7 GB `dyld_shared_cache`, exhausting device storage immediately.

**HarmoniosLite solves this with a single host bundle + `SpecifiedAbility` multi-instance isolation:**
- All apps share the host bundle `fun.oboard.harmonios.lite`.
- **`base_ioscache` (`ohos/base-ioscache`)**: An HSP containing the ~7 GB iOS `dyld_shared_cache`, system framework stubs, timezone/ICU data, and read-only system assets. Installed once and `mmap`-shared across all guest processes.
- **`base_runtime` (`ohos/base-runtime`)**: An HSP containing the compiled `rust-core` native shared libraries, syscall/Mach-O compatibility layer, and ArkTS host bridge.
- **`SpecifiedAbility` multi-instance isolation**: Each packaged iOS app registers as a thin HAP module (or ability entry) using HarmonyOS `SpecifiedAbility` with a unique `instanceKey` (`<bundleId>`) and process isolation. Each iOS app appears as an independent task in Recents, runs in its own OS process, and stores mutable data under `guest-data/<bundleId>`.

---

## Layer 2: Rust-First Core (`rust-core/`)

Traditional iOS compatibility layers attempt to spawn a full Darwin userspace (`launchd` + ~55 system daemons), consuming hundreds of megabytes of RAM, spawning dozens of processes, and introducing fragile IPC races.

**HarmoniosLite replaces ~55 iOS background daemons with direct in-process Rust services** organized as a 5-crate Cargo workspace (`rust-core/Cargo.toml`):

| Crate | Path | Responsibility |
| :--- | :--- | :--- |
| **`lite-ipc`** | `crates/lite-ipc` | Lock-free in-process Mach port table, bootstrap service registry, and XPC dictionary/message router. Routes `bootstrap_look_up` and XPC calls directly to Rust handlers without kernel sockets or daemon processes. |
| **`lite-services`** | `crates/lite-services` | Direct in-process Rust implementations replacing ~55 iOS daemons, persisted directly to the HarmonyOS sandbox (`guest-data/<bundleId>`). |
| **`lite-gpu`** | `crates/lite-gpu` | Vulkan backend & Metal-to-Vulkan translation layer with eager `vkCreateDevice` initialization and Maleoon 910 virtual address budget management. |
| **`lite-runtime`** | `crates/lite-runtime` | ARM64 Mach-O loader, `dyld_shared_cache` slide/rebase engine, `MADV_DONTNEED` clean pager, POSIX/Darwin syscall shim, and HarmonyOS N-API / ArkTS bridge. |
| **`lite-pack`** | `crates/lite-pack` | Host-side CLI tool that inspects `.ipa`/`.app` bundles, extracts icons/metadata/entitlements, and generates thin Layer 3 HarmonyOS HAP modules from `ohos/app-template`. |

### Replaced iOS Daemons (`lite-services`)

Instead of spawning separate Darwin processes, `lite-ipc` intercepts bootstrap lookups for ~55 standard iOS system services and dispatches them in-process to `lite-services`:

| iOS Daemon | Replaced Role in `lite-services` | Sandbox Persistence (`guest-data/<bundleId>`) |
| :--- | :--- | :--- |
| **`launchd`** | Bootstrap namespace (`com.apple.*` port registry) & single-process lifecycle | In-memory service registry |
| **`SpringBoard`** | App lifecycle events, orientation, status bar / safe-area insets, URL opening | Bridged to HarmonyOS WindowStage / UIAbility |
| **`backboardd`** | HID touch/pointer event delivery, display metrics, VSync / frame pacing | Bridged to HarmonyOS XComponent / ArkUI input |
| **`xpcproxy`** | On-demand XPC service spawning | Routed directly to in-process Rust XPC handlers |
| **`cfprefsd`** | `NSUserDefaults` / `CFPreferences` domain storage & synchronization | `guest-data/<bundleId>/Library/Preferences/*.plist` |
| **`securityd`** | Keychain (`SecItemAdd/CopyMatching/Update/Delete`) & crypto trust stubs | `guest-data/<bundleId>/Library/Keychains/` |
| **`lsd`** | LaunchServices app bundle / UTI / URL scheme registration & queries | `guest-data/<bundleId>/Library/LaunchServices/` |
| **`runningboardd`** | Process assertions, foreground/background state, jetsam/memory pressure | Mapped to HarmonyOS Ability foreground/background callbacks |
| **`containermanagerd`** | App data & group container path resolution (`NSHomeDirectory`, app groups) | `guest-data/<bundleId>/` & `guest-data/groups/<groupId>/` |
| *~45 additional daemons* | `CoreServices`, `notifyd`, `UserEventAgent`, `installd`, `mobileassetd`, `tccd`, `locationd`, `mediaserverd`, `audiomxd`, `biometrickitd`, etc. | Direct in-process stubs or HarmonyOS native kit bridges |

### Build Profile Optimization

`rust-core/Cargo.toml` configures `[profile.release]` with:
- `opt-level = 3` — maximum runtime throughput for hot syscall/IPC/GPU translation paths.
- `lto = "thin"` — cross-crate inlining across `lite-ipc`, `lite-services`, `lite-gpu`, and `lite-runtime` without prohibitive link times.
- `codegen-units = 2` — preserves aggressive optimization while allowing parallel LLVM codegen.

---

## Layer 3: Thin Standalone App Packaging (`ohos/app-template` + `lite-pack`)

Each iOS app is packaged by `lite-pack` from `ohos/app-template` into a thin HarmonyOS HAP module containing only:
- The guest app's `.app` bundle payload
- Generated `module.json5` referencing `base_runtime` and `base_ioscache` HSPs
- App icon, display name, and `SpecifiedAbility` instance configuration

### Process Model & Memory Management

1. **1 Process per iOS App**: Each app launches in its own dedicated OS process via `SpecifiedAbility`. Crash or OOM in one guest app never affects another guest app.
2. **Eager Vulkan `vkCreateDevice` (Maleoon 910 4G VA OOM Prevention)**:
   - On Huawei's Maleoon 910 GPU driver, the kernel GPU driver allocates internal command/page-table virtual address space within the lower 4 GB VA region.
   - If the Mach-O loader and `dyld_shared_cache` map gigabytes of address space *before* Vulkan initializes, `vkCreateDevice` fails with `VK_ERROR_OUT_OF_DEVICE_MEMORY` / VA exhaustion.
   - **Solution**: `lite-gpu` eagerly initializes the Vulkan instance and calls `vkCreateDevice` at process startup *before* mapping the 7 GB `dyld_shared_cache` or guest Mach-O segments, reserving the GPU's VA windows up front.
3. **`MADV_DONTNEED` Clean Pager**:
   - The `dyld_shared_cache` is ~7 GB on disk, of which a typical iOS app touches only a small working set.
   - `lite-runtime` maps cache regions lazily and runs a clean pager that reclaims cold, unmodified pages via `madvise(..., MADV_DONTNEED)` on memory pressure or background transitions, keeping per-app resident set size (RSS) low while allowing instant transparent re-faulting from the shared `base_ioscache` HSP.

### CPU & Display Tuning

1. **Kirin 9000S ISA Targets**:
   - Native builds target **ARMv8.2-A** with **`LSE`** (Large System Extensions for fast atomics in `lite-ipc` and ObjC/ARC retain-release), **`DotProd`** (vectorized math/image ops), and **`RCPC`** (Release-Consistent Processor-Consistent acquire-load semantics matching Apple Silicon TSO-like memory ordering expectations).
2. **Viewport Scaling & Gesture-Safe Margins**:
   - Default logical viewport scale is **`0.62x`** to match iOS point density cleanly on high-DPI HarmonyOS displays.
   - Default gesture-safe margins are **`{ left: 28, right: 28, top: 32, bottom: 44 }`** (`{28, 28, 32, 44}`), keeping iOS app chrome and interactive edges clear of HarmonyOS system navigation gestures, curved screen edges, and bottom home indicator bars.

---

## End-to-End Startup Sequence

```text
1. User launches iOS app icon (thin Layer 3 HAP -> SpecifiedAbility, unique instanceKey)
2. HarmonyOS spawns isolated OS process and loads base_runtime + base_ioscache HSPs
3. lite-gpu eagerly calls vkCreateInstance + vkCreateDevice (reserves Maleoon 910 <4G VA)
4. lite-runtime mounts guest-data/<bundleId> sandbox and initializes lite-ipc + lite-services
5. lite-runtime mmaps dyld_shared_cache from base_ioscache with MADV_DONTNEED clean pager
6. lite-runtime loads guest Mach-O binary, binds ObjC/Swift/UIKit symbols, applies 0.62x + {28,28,32,44} viewport
7. Guest UIApplicationMain runs; all XPC/Mach service calls resolve in-process via lite-services
```
