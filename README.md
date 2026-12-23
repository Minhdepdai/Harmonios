<div align="center">

<img src="docs/branding/guoyitong-icon.png" alt="Harmonios Logo" width="120" height="120" />

# Harmonios

**A native ARM64 iOS compatibility runtime and virtual process environment for HarmonyOS & Android**

**English** | [简体中文](README_CN.md)

[![Platform](https://img.shields.io/badge/Platform-HarmonyOS%206.0%2B%20%7C%20Android%20(ARM64)-0A59F7?style=flat-square)](https://github.com/oboard/Harmonios)
[![Arch](https://img.shields.io/badge/Arch-ARM64%20%2F%20ARM64e-333333?style=flat-square)](#aot-and-pac-security-boundaries)
[![Core](https://img.shields.io/badge/Core-Rust%20%2B%20C%2B%2B20%20%2B%20ArkTS-DEA584?style=flat-square)](#architecture)
[![Graphics](https://img.shields.io/badge/Graphics-Metal%20%E2%86%92%20Vulkan-AC162C?style=flat-square)](#device-benchmarks)
[![GitHub Repo](https://img.shields.io/badge/GitHub-oboard%2FHarmonios-181717?style=flat-square&logo=github)](https://github.com/oboard/Harmonios)
[![License](https://img.shields.io/badge/License-AGPL--3.0-22C55E?style=flat-square)](LICENSE)
[![Sponsor](https://img.shields.io/badge/Sponsor-Afdian-946CE6?style=flat-square)](https://afdian.com/a/oboard)

[![Docs](https://img.shields.io/badge/docs-harmonios.oboard.fun-2A5BD7?style=flat-square&logo=readthedocs&logoColor=white)](https://harmonios.oboard.fun)
[![QQ Group](https://img.shields.io/badge/QQ%20Group-Harmonios%20CN-12B7F5?style=flat-square&logo=qq&logoColor=white)](https://qm.qq.com/q/HN3PKWF2cQ)
[![Bilibili](https://img.shields.io/badge/Bilibili-%40%E4%B8%80%E5%9D%97%E5%B0%8F%E6%9D%BF%E5%AD%90-FB7299?style=flat-square&logo=bilibili&logoColor=white)](https://space.bilibili.com/36757915)
[![X](https://img.shields.io/badge/X-%40oboardream-000000?style=flat-square&logo=x&logoColor=white)](https://x.com/oboardream)

[Features](#features) · [Benchmarks](#device-benchmarks) · [Architecture](#architecture) · [Layout](#repository-layout) · [Quick Start](#quick-start) · [iOS Shell](#ios-shell-and-automation) · [Documentation](#documentation) · [Contributing](#contributing)

</div>

---

## Overview

**Harmonios** is a **cross-platform** Darwin / iOS compatibility runtime and Virtual Process Manager (VPM) — built primarily for **HarmonyOS 6.0+**, and also supporting **Android (ARM64)** on the **exact same shared core**. By packaging user-supplied iOS system images, `dyld_shared_cache`, and ARM64 Mach-O binaries into platform-executable ELF modules, Harmonios executes iOS code **natively on ARM64 CPUs** (without dynamic binary translation or interpretation). A shared Rust Darwin/XNU kernel layer, C++20/ARM64 execution engine, and Metal-to-Vulkan graphics pipeline power both the **HarmonyOS** host (`ArkUI` / `OHAudio` / `OHNativeWindow`) and the **Android** host (`Kotlin Material You` / `AAudio` / `Vulkan & Turnip`).

<p align="center">
  <img src="docs/public/showcase-grid.png" alt="Harmonios Real HarmonyOS Device Showcase" width="100%" />
</p>

> [!NOTE]
> Harmonios is under active development. **HarmonyOS 6.0+** is the primary validated platform (all benchmark figures below are measured on `MRT-AL10`, Maleoon 920C GPU); **Android (ARM64)** shares the same runtime core, simulator bridge, `DevicePresets`, and `AAudio` output (`app-release.apk` build/install verified on `Xiaomi 12S`, Android 15 / API 35). See [docs/development-state.md](docs/development-state.md) for verification logs.

---

## Features

- **Native ARM64 / ARM64e Execution**: Runs stock iOS `dyld`, system daemons, and ARM64 Mach-O applications natively via AOT ELF packaging, instruction-page adaptation, and hardware Pointer Authentication (PAC) boundary bridging.
- **Full Multi-Process VPM Environment (iOS & watchOS)**: Boots core iOS (`launchd`, `SpringBoard`, `backboardd`, `PosterBoard`, `liveactivitiesd`, `kbd`) and **watchOS 27** (`Carousel`, `ClockFace`) system processes, supporting iOS 26/27 Liquid Glass materials, native Dynamic Island, 3D Apple Watch case with Digital Crown HID scroll, and independent HarmonyOS window projection (`HarmoniosSpecifiedAbility`).
- **Metal → Vulkan Rendering Pipeline**: Translates Metal AIR / MSL shaders to Vulkan SPIR-V via `metal2vulkan` with persistent pipeline caching (`vk_cache`), `AtCall` primary command buffer inlining, and per-texture `VkFramebuffer` caching down to **0.25 ms/pass** CPU overhead.
- **Native Hardware & System Bridges (`HarmoniosKits`)**:
  - Graphics & Media: `Metal` → `Vulkan`, `OpenGL ES` → `EGL/GLES`, `AudioUnit / AVAudioPlayer` → `OHAudio` (48 kHz stereo, 0 underruns), `AVCodec`, and `Haptics`.
  - Platform Services: Native Rust HTTP client & DNS for `URLSession`, V8 `JSVM`, `CoreLocation`, `CoreMotion`, `UserNotifications`, `IconServices`, `DocumentPicker`, `Share`, and `Security`.
- **One Core, Two Hosts (HarmonyOS & Android)**: Both **HarmonyOS 6.0+** (primary) and **Android (ARM64)** share the exact same `runtime/` + `native/` engine — with HarmonyOS hosting via ArkTS/ArkUI/`OHAudio`/`OHNativeWindow` and Android hosting via Kotlin Material You/`AAudio`/Vulkan (including Turnip) and a dedicated `:simulator` process.
- **Built-in iOS Shell**: Provides a Darwin-compatible virtual PTY (`harmonios shell`) with familiar `open`, `simctl`, `log`, `input`, `wm`, `launchctl`, and `vmmap` commands for debugging and end-to-end automation.

---

## Device Benchmarks

Measured on **`MRT-AL10`** (HarmonyOS, Maleoon 920C GPU; see [docs/development-state.md](docs/development-state.md)):

| Metric | Measured Result | Notes |
|---|---|---|
| **Cold Boot First Frame (Frame #1)** | **5.87 s** | `SpringBoard` ready in `1.02 s`, `PosterBoard` ready in `9.67 s` |
| **System App Cold Launch (Tap → `MTLDevice`)** | **0.84 s – 1.87 s** | Calendar `0.84s` · Photos `0.86s` · Clock `0.94s` · Settings `1.12s` · Safari `1.21s` · Maps `1.23s` · Notes `1.87s` |
| **App Open / Close Transitions** | **60 – 99 FPS** | Clock `66.0–99.3 FPS` (`p50 = 8.4–8.8 ms`), Settings `59.9–63.6 FPS`, Safari `60.5–65.6 FPS` |
| **Per-Pass Graphics CPU Overhead (`backboardd`)** | **0.25 ms / pass** | 99.9% passes inlined into primary CB (`1,549 passes/s`, `4,950 draws/s`) |
| **3D / Game Workload (Candy Crush Saga)** | **60.0 FPS** | 15+ Vulkan pipelines compiled + 48 kHz stereo audio over 7,500+ chunks with 0 underruns |

---

## Architecture

```mermaid
flowchart TD
    subgraph Host["Host Layers (One Shared Core)"]
        A1["HarmonyOS Host (Primary)<br/>harmonios / ohos-installer (ArkUI)"]
        A2["Android Host<br/>android/ (Kotlin · Material You · :simulator)"]
    end

    subgraph Native["Shared Execution & Bridges (C++20 / ARM64 ASM)"]
        B1["VPM Scheduler & Prewarm Pool<br/>vpm_simulator / data_pager"]
        B2["Signal Pivot & Lock-Free Syscall Dispatch<br/>execution_probe / darwin_dispatch / PAC"]
        B3["ObjC & Kit Bridges<br/>metal_objc_bridge / HarmoniosKits / JSVM"]
    end

    subgraph Kernel["Shared Darwin / XNU Kernel (Rust)"]
        C1["Mach / MIG / XPC / Launchd<br/>mach_hub / mig / services"]
        C2["BSD Syscalls & Virtual Filesystem<br/>darwin / vfs / net_http / pty"]
        C3["Graphics Translation Backend<br/>metal_objc / msl_compiler / metal2vulkan"]
    end

    subgraph Platform["Platform NDK & Hardware"]
        D1["Vulkan / Turnip · OHNativeWindow / ANativeWindow"]
        D2["OHAudio / AAudio · Location · Network · V8 JSVM"]
    end

    A1 & A2 --> B1
    B1 --> B2 & B3
    B2 --> C1 & C2
    B3 --> C3
    C3 --> D1
    B3 & C2 --> D2
```

---

## Repository Layout

```text
Harmonios/
├── AppScope/               # HarmonyOS application-level config (bundle name, version)
├── harmonios/              # Main host HAP (ArkUI VPM container, projected windows, N-API)
├── hmruntime/              # Core runtime HSP (packages libharmonios.so: Rust + C++20 + ASM)
├── ioscache/               # Independently signed iOS dyld_shared_cache HSP carrier
├── ohos-installer/         # Standalone on-device installer HAP (ArkTS UI + Rust core)
├── runtime/                # Rust Darwin/XNU kernel, MIG/XPC, VFS, and Metal→Vulkan backend
├── native/                 # C++/ARM64 ASM execution engine, graphics bridges, HarmoniosKits, headers
├── crates/                 # Shared Rust crates (harmonios-format, aea-tools, hapsigner, muka_rust_hdc)
├── tools/
│   ├── converter/          # `harmonios` CLI (IPA/IPSW processing, ELF builder, device deploy & shell)
│   ├── inspector/          # Harmonios DeviceHub (FPS, CPU profiler, telemetry & touch screen mirroring)
│   └── installer-core/     # Shared signing, Huawei OAuth, and Apple AEA decryption core
├── android/                # Android host (Kotlin Material You, :simulator, Turnip/Vulkan, AAudio)
├── external_refs/          # Git submodules (e.g. metal2vulkan)
├── patches/ & scripts/     # Upstream dependency patches and helper scripts
├── tests/                  # Native ABI, renderer, and multi-guest kernel test suites
└── docs/                   # Architecture docs, VitePress site, and archive/ historical logs
```

---

## Quick Start

### Prerequisites

- **DevEco Studio / HarmonyOS SDK** (API 20+ / HarmonyOS 6.0+, including `hvigorw`, `hdc`, and OpenHarmony NDK)
- **Rust toolchain** with the `aarch64-unknown-linux-ohos` target installed
- **Git** (for cloning submodules such as `metal2vulkan`)

> [!IMPORTANT]
> Local signing uses DevEco's `build-profile.json5`. Never commit private certificates, `.p12` / `.cer` / `.p7b` profiles, or signing keys.

### 1. Clone with Submodules

```bash
git clone https://github.com/oboard/Harmonios.git
cd Harmonios
git submodule update --init --recursive
```

### 2. Run Unit Tests

```bash
# Converter CLI tests
cargo test --manifest-path tools/converter/Cargo.toml --lib

# On-device installer Rust core tests
cargo test --manifest-path ohos-installer/rust/Cargo.toml --lib

# Runtime library tests
cargo test --manifest-path runtime/Cargo.toml --lib
```

### 3. Build HarmonyOS Packages

```bash
# Build main harmonios HAP and hmruntime HSP
hvigorw assembleHap -p product=default -p module=harmonios@default --no-daemon

# Build standalone on-device ohos-installer HAP (HarmonyOS)
./ohos-installer/scripts/package_installer.sh --no-daemon

# Build Android host APK (shared Rust + C++20 core, ARM64)
cd android && ./gradlew :app:assembleRelease
```

### 4. Convert and Deploy with `harmonios` CLI

```bash
# Install local CLI
cargo install --path tools/converter --locked

# Inspect an IPA's Mach-O slices and dependencies
harmonios inspect /path/to/App.ipa

# Prepare an IPA and deploy to a connected HarmonyOS device
harmonios prepare-ipa /path/to/App.ipa
harmonios run-device --no-clean --output artifacts/my-run
```

See [docs/quick-start.md](docs/quick-start.md) and [docs/toolchain.md](docs/toolchain.md) for detailed instructions.

---

## iOS Shell and Automation

Harmonios exposes an in-process Darwin-compatible virtual PTY and command shell on the device (`127.0.0.1:48492`), accessible via `harmonios shell` over `hdc fport`:

```bash
# Interactive shell (Tab completion, history, VT100 line editing)
harmonios shell

# Non-interactive command or pipeline
harmonios shell -c "wm size && open -b com.apple.mobiletimer"
```

<details>
<summary>Expand built-in commands and automation script example</summary>

| Category | Commands | Examples |
|---|---|---|
| **App Lifecycle** | `open`, `simctl`, `xcrun simctl` | `open -l`, `open -b com.apple.mobiletimer`, `simctl terminate booted <id>`, `simctl location set <lat> <lon>` |
| **Input & Keys** | `input` | `input tap 0.5 0.5`, `input swipe 0.5 0.8 0.5 0.2 250`, `input keyevent home` / `app_switch` / `spotlight` |
| **Unified Logging** | `log` | `log show --process MobileTimer --level error -n 20`, `log stream`, `log erase` |
| **Display & Process** | `wm`, `ps`, `pgrep`, `pkill`, `top`, `launchctl` | `wm size`, `pgrep -l MobileTimer`, `launchctl list` |
| **Memory & Health** | `free`, `vm_stat`, `vmmap`, `pmap`, `df` | `free -m`, `vm_stat` |

```bash
harmonios shell <<'EOF'
log erase
wm size
open -b com.apple.mobiletimer
sleep 2
pgrep -l MobileTimer || echo "LAUNCH_FAILED"
input tap 0.5 0.5
sleep 1
log show --process MobileTimer --level error -n 20
simctl terminate booted com.apple.mobiletimer
input keyevent home
EOF
```

</details>

---

## AOT and PAC Security Boundaries

- **Native AOT Packaging**: Original Mach-O segments and selected shared-cache pages are packaged into signed ELF modules for direct ARM64 execution. Code-page adaptation only rewrites Darwin `SVC` and thread-pointer accesses without globally stripping PAC/AUT instructions or authenticated branches.
- **ARM64 / ARM64e Interop**: Authenticated pointers in the shared cache are re-signed for the actual load address and current process keys. Signed pointers returned by ARM64e code must be authenticated before being handed to ARM64 callers—never stripped blindly to bypass failed authentication.

---

## Documentation

- [Architecture Overview (v1)](docs/v1.md)
- [Development State & Device Verification Logs](docs/development-state.md)
- [CoreAnimation & Rendering Pipeline](docs/rendering.md)
- [MIG / XPC & Scene IPC Protocol](docs/scene-ipc-protocol.md)
- [PAC Keys & ABI Boundaries](docs/pac-keys-off.md)
- [Historical Investigation Archive](docs/archive/)

---

## Contributing — "Swarm It" Initiative

Welcome to **"Swarm It"** — our open-source plan to bring more developers and AI compute together to make **Harmonios (果易通)** stronger!

Our top priorities:

1. **Compatibility (Top Priority)** — run more iOS apps and IPAs reliably on HarmonyOS.
2. **Performance (Top Priority)** — optimize graphics (Metal → Vulkan), CPU scheduling, and memory (RSS / PSS / VMA / Swap).
3. **More HarmonyOS 6.0+ Devices** — HarmonyOS phones differ in CPU instruction sets and GPU Vulkan features. Newer GPUs can opt into newer Vulkan extensions for higher performance, **while every new feature must be capability-gated so older devices stay compatible**.

> [!TIP]
> **Found an app or IPA that stutters, renders incorrectly, or crashes?**
> See [CONTRIBUTING.md](CONTRIBUTING.md) for a ready-to-copy AI Agent prompt that guides your coding agent to diagnose logs via `tools/converter` and `tools/inspector`, patch the source, rebuild, verify on device, and submit a PR!

Before opening a PR:

1. **Read the current baseline**: Review [docs/development-state.md](docs/development-state.md) to understand the latest device verification results and known pitfalls.
2. **Commit message style**: Follow `<type>(<scope>): <subject>` (`feat`, `fix`, `docs`, `style`, `refactor`, `test`, `chore`), starting the subject with an imperative verb (≤ 50 chars) and wrapping the body at 72 chars.
3. **Verify before claiming done**: Run relevant `cargo test` and `hvigorw` builds before opening a PR, and guard hot paths against performance regressions.
4. **Keep secrets and proprietary assets out**: Never commit signing certificates, debug keys, Apple firmware images, or closed-source IPA binaries.

---

## Sponsor

If Harmonios helps you or you'd like to support ongoing HarmonyOS & Android compatibility and performance work, you can sponsor the project on [Afdian](https://afdian.com/a/oboard).

---

## Acknowledgements

Harmonios builds upon the work of open-source projects including:

- [metal2vulkan](external_refs/metal2vulkan) — Metal AIR to Vulkan SPIR-V compiler and runtime
- `muka_rust_hdc`, `hapsigner`, and `aea-tools` — HarmonyOS HDC transport, HAP signing, and Apple AEA decryption libraries

---

## Legal Notice & License

- **Copyright**: `Copyright (C) 2026 the Harmonios authors (each commit's author, in the git history).`
- This repository is dual-licensed:
  - **Open-Source License**: **[GNU Affero General Public License v3.0 (`AGPL-3.0-only`)](LICENSE)** — anyone may use, modify, contribute, and fork this project, provided all derivative works and network-deployed versions keep their full corresponding source code open under `AGPL-3.0`.
  - **Section 7 Attribution & Branding Terms**: Under AGPLv3 Section 7, you must retain the original author attribution (`oboard`), project name (`Harmonios` / `果易通`), logo, and copyright notices. See [TRADEMARK.md](TRADEMARK.md).
  - **Commercial License**: If you wish to use Harmonios in a closed-source/proprietary product, remove original branding/attribution, or cannot comply with `AGPL-3.0`, please contact `oboard` via GitHub to obtain a separate **Commercial License**.
  - **Contributions**: By submitting a PR, you agree to [CLA.md](CLA.md).
- This repository contains only the compatibility runtime and toolchain source code. **It does not include any Apple proprietary system images, `dyld_shared_cache`, or third-party copyrighted applications.**
- Users are responsible for supplying legally obtained iOS firmware and applications and complying with all applicable software licenses and local laws.
- Vendored third-party crates under `crates/` and `external_refs/` retain their respective licenses.
