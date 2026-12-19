# Contributing to Harmonios（果易通）— 「Swarm It」开源计划

**English summary follows the Chinese guide below.**

欢迎加入 **「Swarm It」计划**！我们希望汇集更多开发者与 AI 算力，一起把 **Harmonios（果易通）** 建设得更加强大。加油华为，加油 China！

---

## 一、「Swarm It」计划的三大核心目标

1. **提升兼容性（最高优先级）**
   让更多 iOS App / IPA 能够在 HarmonyOS 上完整启动、正常渲染并稳定交互。
2. **提升性能（最高优先级）**
   持续优化 **图形（Metal → Vulkan）**、**CPU 调度** 与 **内存占用（RSS / PSS / VMA / Swap）**，减少卡顿、发热与掉帧。
3. **适配更多设备（鸿蒙为主，同步支持 Android ARM64）**
   虽然 **HarmonyOS 6.0 及以上** 是当前主力平台，但 **Android（ARM64）** 也共享同一套 `runtime/` + `native/` 底层核心架构（支持 Turnip/系统 Vulkan、`AAudio` 与独立 `:simulator` 进程）。不同手机的 **CPU 指令集**、**SoC 性能** 与 **GPU 支持的 Vulkan 特性** 存在明显差异（例如 `Maleoon 920C`、`Mali-G610` 或 Android 上的 Adreno/Turnip 等）：
   - 对较新的 GPU 机型，可以通过探测并启用新的 Vulkan 扩展/特性来进一步提升性能；
   - **同时必须保证老机型的兼容性**：任何新特性都必须通过能力探测与开关门控（参见 `runtime/src/metal_objc.rs` 中未验证扩展与特性门控机制），默认不影响基线设备启动，避免出现黑屏、驱动 `SIGSEGV` 或闪退。

---

## 二、用 AI Agent 一起修 App、提 PR

如果你发现自己想运行的某个 iOS App（或 `.ipa` 安装包）安装后**不够流畅、出现卡顿、画面异常或闪退**，可以直接把下面这段提示词复制给你常用的 AI Coding Agent（确保已检出本仓库并连接真机），让它定位问题、修改源码、重新构建验证，然后给 Harmonios 提交 PR：

### 复制即用的 AI 提示词（简体中文）

```text
请协助我参与 Harmonios（果易通）的「Swarm It」开源计划，排查并修复一个 iOS 应用在 HarmonyOS 上的兼容性、闪退或性能问题，并在验证通过后准备 PR。

工作前请严格遵循仓库规范：
1. 先阅读 `AGENTS.md`、`docs/development-state.md` 顶部最新记录，以及相关的架构/工具说明。
2. 优先使用仓库内已有工具链：
   - `tools/converter`（`harmonios` CLI）：用于转换、安装、真机部署与 `harmonios shell` / `harmonios debug` 调试；
   - `tools/inspector`（DeviceHub）：用于实时查看 FPS、CPU profiler、内存/PSS/GPU 指标，以及通过可触摸的鸿蒙屏幕镜像复现与验证问题。

问题信息（请按实际情况填写）：
- 目标应用 / IPA 路径：<填写应用名、Bundle ID 或 IPA 路径>
- 鸿蒙设备型号 / SoC / GPU：<例如 MRT-AL10 / BRE-AL80，可从 logs 中查看>
- HarmonyOS 版本：<例如 HarmonyOS 6.0>
- 现象描述：<闪退 / 黑屏 / 卡顿 / 掉帧 / 触摸错位 / 音频异常 / 画面撕裂等>
- 复现步骤：<如何触发该问题>

执行要求：
1. 采集真机日志与现场证据（如崩溃栈、HiLog、信号信息、GPU Vulkan 扩展列表、FPS / PSS / VMA 数据），先定位根因再修改代码。
2. 如果问题与特定 GPU 或 Vulkan 特性有关：
   - 允许为支持新特性的较新 GPU 启用加速路径以提升性能；
   - 必须通过 Vulkan 扩展/特性能力探测进行门控，严禁破坏老机型和基线设备的兼容性。
3. 最小化修改源码并补充必要的单元测试，避免引入热路径性能回归。
4. 重新构建并运行相关测试（如 `cargo test`、`hvigorw` 构建）以及真机验证，确保不把未验证的能力写成已完成。
5. 将根因、修复方案、验证命令和真机证据（含机型与版本号）同步更新到 `docs/development-state.md`。
6. 严格遵守 `AGENTS.md` 中的 Commit Message 格式（`<type>(<scope>): <subject>`），检查不要提交任何签名证书（`.p12` / `.cer` / `.p7b`）、密钥、Apple 专有固件或闭源 IPA 文件，最后整理清晰的 PR 说明。
```

### Copy-Paste Prompt for AI Agents (English)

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

## 三、开发与提交流程

1. **先读状态文档**：开发前先阅读 [`docs/development-state.md`](docs/development-state.md) 的最新记录，避免重复踩坑。
2. **善用 `tools/` 中的核心工具**：
   - `tools/converter`：`harmonios` 命令行工具，负责 IPA/IPSW 处理、ELF 封装、安装部署与 `harmonios shell` 操控果易通。
   - `tools/inspector`：Harmonios DeviceHub 桌面端工具，提供性能监控、CPU Profiler、帧率曲线与**可触摸的鸿蒙屏幕镜像**。
3. **验证后再提交**：
   ```bash
   cargo test --manifest-path tools/converter/Cargo.toml --lib
   cargo test --manifest-path ohos-installer/rust/Cargo.toml --lib
   cargo test --manifest-path runtime/Cargo.toml --lib
   ```
   涉及界面或宿主改动时，同时执行对应的 `hvigorw` 构建验证。
4. **机型适配 PR 建议附带信息**：
   - 设备型号、SoC / GPU 名称与驱动版本；
   - HarmonyOS 版本号；
   - 改动前后对比数据（是否启动成功、FPS、帧耗时、VmRSS/PSS、日志片段或截图）。
5. **Commit Message 规范**：
   - 格式：`<type>(<scope>): <subject>`（`type` 取 `feat`、`fix`、`docs`、`style`、`refactor`、`test`、`chore`）；
   - `subject` 以动词开头，不超过 50 个字符；
   - 正文每行 72 字符换行，说明改动原因、实现原理与可能副作用。
6. **安全与合规红线**：
   - 严禁提交个人签名证书、`.p12` / `.cer` / `.p7b`、私钥、OAuth 令牌、Apple 专有系统镜像（IPSW / `dyld_shared_cache`）或第三方闭源 IPA。

---

## English Overview

**Swarm It** is Harmonios's open-source initiative inviting developers (and their AI coding agents) to push three goals forward:

1. **Compatibility (Top Priority)** — get more iOS apps / IPAs booting, rendering, and running reliably on HarmonyOS.
2. **Performance (Top Priority)** — optimize graphics (Metal → Vulkan), CPU scheduling, and memory (RSS / PSS / VMA / Swap).
3. **Multi-Device HarmonyOS Adaptation** — HarmonyOS 6.0+ devices vary widely in CPU instruction sets and GPU Vulkan feature support. Newer GPUs can opt into newer Vulkan extensions for higher performance, **provided every new feature is capability-gated so older devices stay compatible**.

See the copy-paste AI prompt above to diagnose issues with `tools/converter` and `tools/inspector`, verify fixes on real hardware, update `docs/development-state.md`, and open a Pull Request.
