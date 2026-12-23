---
title: 「Swarm It」开源计划
description: 汇集开发者与 AI 算力共同建设果易通（Harmonios）：提升兼容性、性能与多设备适配。
---

# 「Swarm It」开源计划

**「Swarm It」** 是果易通（Harmonios）面向所有开发者与 AI Coding Agent 发起的开源协作计划。我们希望汇聚更多人的智慧与 AI 算力，共同把果易通建设得非常强大。

**加油华为，加油 China！**

---

## 三大核心目标

1. **提升兼容性（最重要）**
   让更多 iOS App / `.ipa` 安装包能够顺利启动、正常渲染并稳定交互。
2. **提升性能（最重要）**
   持续优化 **图形（Metal → Vulkan）**、**CPU 调度** 与 **内存占用（RSS / PSS / VMA / Swap）**，减少卡顿、掉帧与发热。
3. **适配更多设备（HarmonyOS 6.0+ 为主，同时支持 Android ARM64）**
   Harmonios 通过同一套 `runtime/` + `native/` 底层核心架构同时驱动 **HarmonyOS 6.0+** 与 **Android（ARM64）**。不同手机的 **CPU 指令集** 与 **GPU 支持的 Vulkan 特性** 差距明显：
   - **较新 GPU 机型**：可以通过探测并启用新的 Vulkan 特性进一步提升性能；
   - **老机型兼容红线**：所有新特性都必须通过能力探测与开关门控，**绝不能破坏老机型的兼容性**。

---

## 没有真机也能提 PR！现在就能认领的方向

| 难度 | 方向 | 需要真机？ | 示例 |
| --- | --- | :---: | --- |
| **新手友好** | 文档与官网 | 否 | 完善中英双语说明、FAQ、排坑记录 |
| **新手友好** | CLI 与单测 | 否 | `tools/converter` 子命令、`cargo test` 覆盖 |
| **进阶** | 工具与宿主 UI | 可选 | `tools/inspector`、`ohos-installer`、`android/` 体验优化 |
| **进阶** | App 兼容性修复 | 建议 | 排查具体 `.ipa` 的闪退、黑屏、触控或音频问题 |
| **核心攻坚** | 性能与新 GPU 适配 | 需要 | Vulkan 特性门控提速、内存/RSS/VMA 优化 |

> **贡献者回馈与署名**：无需额外签表或发邮件。你保留自己代码的版权，所有合并 PR 的作者都会自动进入 `Copyright (C) 2026 the Harmonios authors (each commit's author, in the git history).` 与 Release Notes 致谢。

---

## 复制即用的 AI 提示词（自带仓库地址，粘贴即开干）

### 场景 1：修复某个 App / IPA 卡顿、不流畅或闪退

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
1. 采集真机日志与现场证据（如崩溃栈、HiLog/logcat、Vulkan 扩展列表、FPS / PSS / VMA 数据），先定位根因再修改代码。
2. 如果问题与特定 GPU 或 Vulkan 特性有关：
   - 允许为支持新特性的较新 GPU 启用加速路径以提升性能；
   - 必须通过 Vulkan 扩展/特性能力探测进行门控，严禁破坏老机型和基线设备的兼容性。
3. 最小化修改源码并补充必要的单元测试，避免引入热路径性能回归。
4. 重新构建并运行相关测试（如 `cargo test`、`hvigorw`、`./gradlew`）以及真机验证，确保不把未验证的能力写成已完成。
5. 将根因、修复方案、验证命令和真机证据（含机型与版本号）同步更新到 `docs/development-state.md`。
6. 严格遵守 `AGENTS.md` 中的 Commit Message 格式（`<type>(<scope>): <subject>`），检查不要提交任何签名证书（`.p12` / `.cer` / `.p7b`）、密钥、Apple 专有固件或闭源 IPA 文件，最后整理清晰的 PR 说明。
```

### 场景 2：适配新机型 / 新 GPU

```text
请协助我在 Harmonios（https://github.com/oboard/Harmonios）中完成一台新机型的 GPU / Vulkan 适配，并准备 PR。

0. 若未克隆仓库，先执行：`git clone https://github.com/oboard/Harmonios.git && cd Harmonios && git submodule update --init --recursive`
1. 先阅读 `AGENTS.md`、`docs/development-state.md` 顶部最新记录，以及 `runtime/src/metal_objc.rs` 的扩展门控机制。
2. 目标机型：<机型 / SoC / GPU / 驱动版本 / 系统版本>
3. 目标：收集 Vulkan 扩展与崩溃/异常日志；对引发驱动崩溃的未验证扩展做默认屏蔽或兼容降级；若较新 GPU 支持新特性可提速，务必通过能力探测门控并确保基线老机型兼容。
4. 补充单元测试并验证构建（`cargo test --manifest-path runtime/Cargo.toml --lib`），在 `docs/development-state.md` 记录证据后整理 PR。
```

### 场景 3：性能优化 / 补单测 / 改进文档与工具

```text
请协助我在 Harmonios（https://github.com/oboard/Harmonios）中完成一项性能优化、单元测试补充或工具/文档改进，并准备 PR。

0. 若未克隆仓库，先执行：`git clone https://github.com/oboard/Harmonios.git && cd Harmonios && git submodule update --init --recursive`
1. 先阅读 `AGENTS.md` 与 `docs/development-state.md` 顶部最新记录。
2. 我想改进的目标：<例如降低 RSS/PSS、优化某条渲染/CPU 热路径、给 tools/converter 补单测、或完善 docs/ 双语文档>
3. 最小化修改代码，给出改前/改后对比数据或测试结果，确认无回归后按 `AGENTS.md` Commit 格式整理 PR。
```

---

## 推荐配合使用的调试工具

- **`tools/converter`（`harmonios` CLI）**：电脑端调试、安装 App、IPA 转换与虚拟 Shell 操控果易通。
- **`tools/inspector`（Harmonios DeviceHub）**：实时性能监控、CPU Profiler、帧率监测与**可触摸的鸿蒙屏幕镜像**。

更多规范请查看仓库根目录的 [`CONTRIBUTING.md`](https://github.com/oboard/Harmonios/blob/main/CONTRIBUTING.md)、[`CLA.md`](https://github.com/oboard/Harmonios/blob/main/CLA.md) 与 [`AGENTS.md`](https://github.com/oboard/Harmonios/blob/main/AGENTS.md)。
