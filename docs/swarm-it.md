---
title: 「Swarm It」开源计划
description: 汇集开发者与 AI 算力共同建设果易通（Harmonios）：提升兼容性、性能与多鸿蒙机型适配。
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

## 遇到 App 卡顿、不流畅或闪退？复制这段提示词给 AI！

如果你发现自己想要运行的 App 或 `.ipa` 安装包在安装后**不够流畅、出现卡顿、画面异常或闪退**，可以直接把下面这段提示词复制给你的 AI Coding Agent，让它修改源码、重新构建验证，然后给 Harmonios 提交 PR：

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

---

## 推荐配合使用的调试工具

- **`tools/converter`（`harmonios` CLI）**：电脑端调试、安装 App、IPA 转换与虚拟 Shell 操控果易通。
- **`tools/inspector`（Harmonios DeviceHub）**：实时性能监控、CPU Profiler、帧率监测与**可触摸的鸿蒙屏幕镜像**。

更多规范请查看仓库根目录的 [`CONTRIBUTING.md`](https://github.com/oboard/Harmonios/blob/main/CONTRIBUTING.md) 与 [`AGENTS.md`](https://github.com/oboard/Harmonios/blob/main/AGENTS.md)。
