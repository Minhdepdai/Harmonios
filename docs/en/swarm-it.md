---
title: Swarm It Initiative
description: Join developers and AI coding agents to improve Harmonios compatibility, performance, and multi-device support.
---

# Swarm It Initiative

**Swarm It** is our open-source initiative inviting developers and AI coding agents to build **Harmonios (果易通)** together.

**Go Huawei, Go China!**

---

## Three Core Goals

1. **Compatibility (Top Priority)**
   Get more iOS apps and `.ipa` packages booting, rendering, and running reliably on HarmonyOS and Android.
2. **Performance (Top Priority)**
   Continuously optimize **graphics (Metal → Vulkan)**, **CPU scheduling**, and **memory usage (RSS / PSS / VMA / Swap)**.
3. **More Devices (HarmonyOS 6.0+ Primary, Android ARM64 Supported)**
   One shared `runtime/` + `native/` core powers both **HarmonyOS 6.0+** and **Android (ARM64)**. Even across supported devices, CPU instruction sets and GPU Vulkan feature support differ significantly:
   - **Newer GPUs**: may opt into supported Vulkan extensions for higher performance.
   - **Older Device Compatibility**: every new feature **must be capability-gated** so older and baseline devices remain stable.

---

## No Real Device? You Can Still Open a PR!

| Level | Area | Real Device? | Examples |
| --- | --- | :---: | --- |
| **Good First PR** | Docs & Website | No | Bilingual docs, FAQs, troubleshooting tips |
| **Good First PR** | CLI & Unit Tests | No | `tools/converter` commands and Rust `cargo test` coverage |
| **Intermediate** | Tooling & Host UI | Optional | `tools/inspector`, `ohos-installer`, `android/` polish |
| **Intermediate** | App Compatibility | Recommended | Fix launch, render, touch, or audio bugs for an `.ipa` |
| **Advanced** | Performance & New GPUs | Yes | Capability-gated Vulkan fast paths, RSS/PSS/VMA tuning |

> **Credit & CLA**: No extra signing form is required. You keep ownership of your code, and every merged commit author is automatically credited in `Copyright (C) 2026 the Harmonios authors (each commit's author, in the git history).` and release notes.

---

## Copy-Paste AI Prompts (Repo URL Included)

### 1. Fix an App Crash, Render Bug, or Lag

```text
Please help me contribute to the Harmonios "Swarm It" open-source initiative by diagnosing and fixing a compatibility, crash, or performance issue for an iOS app on HarmonyOS / Android, verifying the fix, and preparing a PR.

Repository: https://github.com/oboard/Harmonios

Before making changes, follow repository rules:
0. If the repository is not cloned in the current workspace yet, clone it with submodules first:
   `git clone https://github.com/oboard/Harmonios.git && cd Harmonios && git submodule update --init --recursive`
1. Read `AGENTS.md` and the latest entries at the top of `docs/development-state.md`.
2. Use the repository's existing toolchain:
   - `tools/converter` (`harmonios` CLI) for IPA/IPSW handling, deployment, and `harmonios shell` / `harmonios debug`;
   - `tools/inspector` (DeviceHub) for live FPS, CPU profiler, memory/PSS/GPU telemetry, and interactive touch screen mirroring.

Issue details (fill in your specifics):
- Target app / IPA: <App name, Bundle ID, or IPA path>
- Device / SoC / GPU: <e.g., MRT-AL10 / BRE-AL80 / Xiaomi 12S>
- OS version: <e.g., HarmonyOS 6.0+ / Android 15>
- Symptom: <crash / black screen / stutter / low FPS / touch offset / audio glitch / rendering artifact>
- Reproduction steps: <steps to reproduce>

Requirements:
1. Collect device evidence first (crash stack, HiLog/logcat, Vulkan extension list, FPS/PSS/VMA stats) and identify the root cause before patching.
2. If the change involves GPU / Vulkan features:
   - Newer GPUs may enable supported Vulkan extensions for better performance;
   - Every new feature MUST be capability-gated so older devices and baseline GPUs remain compatible.
3. Make minimal, focused changes with unit tests where practical, and avoid hot-path regressions.
4. Rebuild and verify with relevant tests (`cargo test`, `hvigorw`, `./gradlew`) and on-device checks. Never claim unverified behavior as done.
5. Record the root cause, fix, test commands, and device evidence in `docs/development-state.md`.
6. Follow the commit message format in `AGENTS.md` (`<type>(<scope>): <subject>`). Never commit signing certificates (`.p12`, `.cer`, `.p7b`), private keys, Apple firmware images, or copyrighted IPAs.
```

### 2. Adapt a New Device / GPU (Capability-Gated Vulkan)

```text
Please help me adapt a new device / GPU for Harmonios (https://github.com/oboard/Harmonios) and prepare a PR.

0. If not cloned yet: `git clone https://github.com/oboard/Harmonios.git && cd Harmonios && git submodule update --init --recursive`
1. Read `AGENTS.md`, the latest entries in `docs/development-state.md`, and extension gating in `runtime/src/metal_objc.rs`.
2. Target device: <Model / SoC / GPU / driver version / OS version>
3. Goal: inspect Vulkan extensions and crash logs; gate unverified extensions that cause driver crashes; opt newer GPUs into supported fast paths only behind capability checks so older devices stay compatible.
4. Add unit tests (`cargo test --manifest-path runtime/Cargo.toml --lib`), log evidence in `docs/development-state.md`, and summarize the PR.
```

### 3. Optimize Performance, Add Tests, or Improve Docs & Tools

```text
Please help me contribute a performance improvement, unit test, or tooling/docs update to Harmonios (https://github.com/oboard/Harmonios) and prepare a PR.

0. If not cloned yet: `git clone https://github.com/oboard/Harmonios.git && cd Harmonios && git submodule update --init --recursive`
1. Read `AGENTS.md` and the latest entries in `docs/development-state.md`.
2. Goal: <e.g., lower RSS/PSS, optimize a hot path, add tests in tools/converter, or polish bilingual docs/>
3. Keep changes minimal, include before/after metrics or test output, and follow the commit format in `AGENTS.md`.
```

---

## Core Tools for Contributors

- **`tools/converter` (`harmonios` CLI)**: Desktop debugging, app installation, IPA conversion, and virtual shell control.
- **`tools/inspector` (Harmonios DeviceHub)**: Live performance metrics, CPU Profiler, FPS charts, and an **interactive touch-enabled HarmonyOS screen mirror**.

See [`CONTRIBUTING.md`](https://github.com/oboard/Harmonios/blob/main/CONTRIBUTING.md), [`CLA.md`](https://github.com/oboard/Harmonios/blob/main/CLA.md), and [`AGENTS.md`](https://github.com/oboard/Harmonios/blob/main/AGENTS.md) in the repository root for full guidelines.
