---
title: Swarm It Initiative
description: Join developers and AI coding agents to improve Harmonios compatibility, performance, and multi-device HarmonyOS support.
---

# Swarm It Initiative

**Swarm It** is our open-source initiative inviting developers and AI coding agents to build **Harmonios (果易通)** together.

**Go Huawei, Go China!**

---

## Three Core Goals

1. **Compatibility (Top Priority)**
   Get more iOS apps and `.ipa` packages booting, rendering, and running reliably on HarmonyOS.
2. **Performance (Top Priority)**
   Continuously optimize **graphics (Metal → Vulkan)**, **CPU scheduling**, and **memory usage (RSS / PSS / VMA / Swap)**.
3. **More Devices (HarmonyOS 6.0+ Primary, Android ARM64 Supported)**
   One shared `runtime/` + `native/` core powers both **HarmonyOS 6.0+** and **Android (ARM64)**. Even across supported devices, CPU instruction sets and GPU Vulkan feature support differ significantly:
   - **Newer GPUs**: may opt into supported Vulkan extensions for higher performance.
   - **Older Device Compatibility**: every new feature **must be capability-gated** so older and baseline devices remain stable.

---

## App Lagging or Crashing? Copy This Prompt to Your AI Agent

If an app or `.ipa` you want to run feels sluggish, renders incorrectly, or crashes, paste the prompt below into your AI coding agent to diagnose the issue, patch the source, rebuild, verify, and open a PR:

```text
Please help me contribute to the Harmonios "Swarm It" open-source initiative by diagnosing and fixing a compatibility, crash, or performance issue for an iOS app on HarmonyOS, verifying the fix, and preparing a PR.

Before making changes, follow repository rules:
1. Read `AGENTS.md` and the latest entries at the top of `docs/development-state.md`.
2. Use the repository's existing toolchain:
   - `tools/converter` (`harmonios` CLI) for IPA/IPSW handling, deployment, and `harmonios shell` / `harmonios debug`;
   - `tools/inspector` (DeviceHub) for live FPS, CPU profiler, memory/PSS/GPU telemetry, and interactive touch screen mirroring.

Issue details (fill in your specifics):
- Target app / IPA: <App name, Bundle ID, or IPA path>
- HarmonyOS device / SoC / GPU: <e.g., MRT-AL10 / BRE-AL80>
- HarmonyOS version: <e.g., HarmonyOS 6.0+>
- Symptom: <crash / black screen / stutter / low FPS / touch offset / audio glitch / rendering artifact>
- Reproduction steps: <steps to reproduce>

Requirements:
1. Collect device evidence first (crash stack, HiLog, Vulkan extension list, FPS/PSS/VMA stats) and identify the root cause before patching.
2. If the change involves GPU / Vulkan features:
   - Newer GPUs may enable supported Vulkan extensions for better performance;
   - Every new feature MUST be capability-gated so older devices and baseline GPUs remain compatible.
3. Make minimal, focused changes with unit tests where practical, and avoid hot-path regressions.
4. Rebuild and verify with relevant tests (`cargo test`, `hvigorw`) and on-device checks. Never claim unverified behavior as done.
5. Record the root cause, fix, test commands, and device evidence in `docs/development-state.md`.
6. Follow the commit message format in `AGENTS.md` (`<type>(<scope>): <subject>`). Never commit signing certificates (`.p12`, `.cer`, `.p7b`), private keys, Apple firmware images, or copyrighted IPAs.
```

---

## Core Tools for Contributors

- **`tools/converter` (`harmonios` CLI)**: Desktop debugging, app installation, IPA conversion, and virtual shell control.
- **`tools/inspector` (Harmonios DeviceHub)**: Live performance metrics, CPU Profiler, FPS charts, and an **interactive touch-enabled HarmonyOS screen mirror**.

See [`CONTRIBUTING.md`](https://github.com/oboard/Harmonios/blob/main/CONTRIBUTING.md) and [`AGENTS.md`](https://github.com/oboard/Harmonios/blob/main/AGENTS.md) in the repository root for full guidelines.
