# Contributing to Harmonios（果易通）— 「Swarm It」开源计划

**English overview follows the Chinese guide below.**

欢迎加入 **「Swarm It」计划**！我们希望汇集更多开发者与 AI 算力，一起把 **Harmonios（果易通）** 建设得更加强大。加油华为，加油 China！

---

## 一、「Swarm It」计划的三大核心目标

1. **提升兼容性（最高优先级）**
   让更多 iOS App / IPA 能够在 HarmonyOS 与 Android 上完整启动、正常渲染并稳定交互。
2. **提升性能（最高优先级）**
   持续优化 **图形（Metal → Vulkan）**、**CPU 调度** 与 **内存占用（RSS / PSS / VMA / Swap）**，减少卡顿、发热与掉帧。
3. **适配更多设备（鸿蒙为主，同步支持 Android ARM64）**
   虽然 **HarmonyOS 6.0 及以上** 是当前主力平台，但 **Android（ARM64）** 也共享同一套 `runtime/` + `native/` 底层核心架构（支持 Turnip/系统 Vulkan、`AAudio` 与独立 `:simulator` 进程）。不同手机的 **CPU 指令集**、**SoC 性能** 与 **GPU 支持的 Vulkan 特性** 存在明显差异（例如 `Maleoon 920C`、`Mali-G610` 或 Android 上的 Adreno/Turnip 等）：
   - 对较新的 GPU 机型，可以通过探测并启用新的 Vulkan 扩展/特性来进一步提升性能；
   - **同时必须保证老机型的兼容性**：任何新特性都必须通过能力探测与开关门控（参见 `runtime/src/metal_objc.rs` 中未验证扩展与特性门控机制），默认不影响基线设备启动，避免出现黑屏、驱动 `SIGSEGV` 或闪退。

---

## 二、我现在就能提什么 PR？（Good First PR）

> **没有鸿蒙真机也能提 PR！** 文档、双语同步、单元测试、`tools/converter` CLI 与部分界面改动只需本地测试 / 构建通过即可。

| 难度 | 方向 | 是否需要真机 | 示例 |
| --- | --- | :---: | --- |
| **新手友好** | 文档与官网 | 否 | 完善 `docs/` 中英双语说明、FAQ、排坑经验 |
| **新手友好** | CLI 与单测 | 否 | `tools/converter` 子命令与 Rust `cargo test` 补充 |
| **进阶** | 工具与宿主 UI | 可选 | `tools/inspector`（DeviceHub）、`ohos-installer`、`android/` 体验优化 |
| **进阶** | App 兼容性修复 | 建议 | 修复某个具体 `.ipa` 的闪退、黑屏、触控或音频问题 |
| **核心攻坚** | 性能与新机型适配 | 需要 | Metal → Vulkan 特性门控提速、内存/RSS/VMA 优化、新 GPU 驱动适配 |

---

## 三、用 AI Agent 一起改代码、提 PR（复制即用）

我们准备了 **3 个场景化提示词**，**自带仓库地址与克隆命令**，新建一个 AI Coding Agent 对话直接粘贴就能开干！

### 场景 1：修复某个 App / IPA 卡顿、画面异常或闪退

```text
请协助我参与 Harmonios（果易通）的「Swarm It」开源计划，排查并修复一个 iOS 应用在 HarmonyOS / Android 上的兼容性、闪退或性能问题，并在验证通过后准备 PR。

仓库地址：https://github.com/oboard/Harmonios

工作前请严格遵循仓库规范：
0. 如果当前目录还没有检出该仓库，请先克隆并拉取子模块：
   `git clone https://github.com/oboard/Harmonios.git && cd Harmonios && git submodule update --init --recursive`
1. 先阅读 `AGENTS.md`、`docs/development-state.md` 顶部最新记录，以及相关的架构/工具说明。
2. 优先使用仓库内已有工具链：
   - `tools/converter`（`harmonios` CLI）：用于转换、安装、真机部署与 `harmonios shell` / `harmonios debug` 调试；
   - `tools/inspector`（DeviceHub）：用于实时查看 FPS、CPU profiler、内存/PSS/GPU 指标，以及通过可触摸的鸿蒙屏幕镜像复现与验证问题。

问题信息（请按实际情况填写）：
- 目标应用 / IPA 路径：<填写应用名、Bundle ID 或 IPA 路径>
- 鸿蒙/安卓设备型号 / SoC / GPU：<例如 MRT-AL10 / BRE-AL80 / Xiaomi 12S>
- 系统版本：<例如 HarmonyOS 6.0 / Android 15>
- 现象描述：<闪退 / 黑屏 / 卡顿 / 掉帧 / 触摸错位 / 音频异常 / 画面撕裂等>
- 复现步骤：<如何触发该问题>

执行要求：
1. 采集日志与现场证据（如崩溃栈、HiLog/logcat、Vulkan 扩展列表、FPS / PSS / VMA 数据），先定位根因再修改代码。
2. 若涉及 GPU 或 Vulkan 特性：较新 GPU 可启用加速路径，但**必须**通过能力探测门控，严禁破坏老机型兼容性。
3. 最小化修改源码并补充必要的单元测试，避免热路径性能回归。
4. 重新构建并运行相关测试（`cargo test` / `hvigorw` / `./gradlew`），不把未验证的能力写成已完成。
5. 将根因、修复方案、验证命令和真机证据同步更新到 `docs/development-state.md`。
6. 遵守 `AGENTS.md` 的 Commit Message 格式（`<type>(<scope>): <subject>`），严禁提交 `.p12`/`.cer`/`.p7b`、私钥、Apple 固件或闭源 IPA，最后整理 PR 说明。
```

### 场景 2：适配新机型 / 新 GPU（Vulkan 特性门控）

```text
请协助我在 Harmonios（https://github.com/oboard/Harmonios）中完成一台新机型的 GPU / Vulkan 适配，并准备 PR。

0. 若未克隆仓库，先执行：`git clone https://github.com/oboard/Harmonios.git && cd Harmonios && git submodule update --init --recursive`
1. 先阅读 `AGENTS.md`、`docs/development-state.md` 顶部最新记录，以及 `runtime/src/metal_objc.rs` 的扩展门控机制。
2. 目标机型：<机型 / SoC / GPU / 驱动版本 / 系统版本>
3. 目标：收集 Vulkan 扩展与崩溃/异常日志；对引发驱动崩溃的未验证扩展做默认屏蔽或兼容降级；若较新 GPU 支持新特性可提速，务必通过能力探测门控并确保基线老机型兼容。
4. 补充单元测试并验证构建（`cargo test --manifest-path runtime/Cargo.toml --lib`），在 `docs/development-state.md` 记录证据后整理 PR。
```

### 场景 3：性能优化 / 补单元测试 / 改进文档与工具

```text
请协助我在 Harmonios（https://github.com/oboard/Harmonios）中完成一项性能优化、单元测试补充或工具/文档改进，并准备 PR。

0. 若未克隆仓库，先执行：`git clone https://github.com/oboard/Harmonios.git && cd Harmonios && git submodule update --init --recursive`
1. 先阅读 `AGENTS.md` 与 `docs/development-state.md` 顶部最新记录。
2. 我想改进的目标：<例如降低 RSS/PSS、优化某条渲染/CPU 热路径、给 tools/converter 补单测、或完善 docs/ 双语文档>
3. 最小化修改代码，给出改前/改后对比数据或测试结果，确认无回归后按 `AGENTS.md` Commit 格式整理 PR。
```

---

## 四、最小 4 步提交流程（Fork → PR）

```bash
# 1. 在 GitHub 点击 Fork 后克隆你自己的仓库
git clone https://github.com/<你的用户名>/Harmonios.git
cd Harmonios && git submodule update --init --recursive

# 2. 创建分支并完成修改
git checkout -b fix/my-improvement

# 3. 按需运行本地验证（文档改动运行 pnpm docs:build）
cargo test --manifest-path tools/converter/Cargo.toml --lib
cargo test --manifest-path runtime/Cargo.toml --lib

# 4. 提交并推送，然后到 GitHub 发起 Pull Request
git push -u origin fix/my-improvement
```

CI 自动化工作流位于 `.github/workflows/`（`cli.yml`、`installer-release.yml`、`android-release.yml`）。

### 轻量说明（不用担心）

- **关于 `CLA.md`**：**提交 PR 无需额外签表或发邮件**。你依然保留自己代码的版权，只是同意项目在 `AGPL-3.0` 与授权协议下继续分发你的贡献。
- **关于署名与致谢**：所有合并的 PR 作者都会自动进入仓库版权声明（`Copyright (C) 2026 the Harmonios authors (each commit's author, in the git history).`）与 GitHub Release Notes 贡献者列表。
- **Commit Message 规范**：`<type>(<scope>): <subject>`（`type` 取 `feat` / `fix` / `docs` / `style` / `refactor` / `test` / `chore`），主题行以动词开头、≤ 50 字符，正文每行 72 字符换行。
- **安全红线**：严禁提交签名证书（`.p12` / `.cer` / `.p7b`）、私钥、OAuth 令牌、Apple 专有固件镜像或第三方闭源 IPA。

---

## English Overview

**Swarm It** is Harmonios's open-source initiative inviting developers and AI coding agents to improve:

1. **Compatibility (Top Priority)** — more iOS apps / IPAs running reliably on HarmonyOS and Android.
2. **Performance (Top Priority)** — graphics (Metal → Vulkan), CPU scheduling, and memory (RSS / PSS / VMA / Swap).
3. **More Devices** — one shared `runtime/` + `native/` core powers both HarmonyOS 6.0+ (primary) and Android (ARM64). Newer GPUs may opt into newer Vulkan extensions **only when capability-gated** so older devices stay compatible.

**No phone required for docs, unit tests, or CLI PRs.** Pick an item from the Good First PR table above, fork and open a PR using `.github/PULL_REQUEST_TEMPLATE.md`, or paste one of the copy-paste prompts into your AI coding agent.

No extra signing form is needed for [`CLA.md`](CLA.md) — you keep ownership of your code, and every merged commit author is automatically credited in git history and release notes.

### Copy-Paste AI Prompt (English — App Crash / Lag)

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
1. Collect evidence first (crash stack, HiLog/logcat, Vulkan extension list, FPS/PSS/VMA stats) and identify the root cause before patching.
2. If the change involves GPU / Vulkan features: newer GPUs may enable supported extensions for better performance, but every new feature MUST be capability-gated so older devices remain compatible.
3. Make minimal, focused changes with unit tests where practical, and avoid hot-path regressions.
4. Rebuild and verify with relevant tests (`cargo test`, `hvigorw`, `./gradlew`). Never claim unverified behavior as done.
5. Record the root cause, fix, test commands, and device evidence in `docs/development-state.md`.
6. Follow the commit message format in `AGENTS.md` (`<type>(<scope>): <subject>`). Never commit signing certificates (`.p12`, `.cer`, `.p7b`), private keys, Apple firmware images, or copyrighted IPAs.
```
