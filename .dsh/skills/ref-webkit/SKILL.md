---
name: ref-webkit
description: Apple WebKit 源码参考。任务涉及 JavaScriptCore 行为、WTF 基础库、Web 内容渲染管线、WebKit 多进程 IPC 或 iOS 应用内嵌 Web 技术栈（WKWebView/UIWebView）的底层语义时加载。
---
# WebKit 源码参考指南

## 概述

WebKit 是 Apple 开源的跨平台浏览器引擎（C++ 为主，含 C/ARM64 汇编与 Objective-C 胶水），
在 iOS/macOS 上驱动 Safari、Mail 等系统应用，也是 iOS 应用内嵌 Web 内容的唯一引擎。
上游仓库：<https://github.com/WebKit/WebKit>，问题跟踪：<https://bugs.webkit.org>。

Harmonios 项目将其作为 JavaScriptCore / WebCore 底层行为的权威参考：
内存管理（bmalloc/IsoHeap、Ref/RefPtr/WeakPtr）、WTF 基础容器、渲染管线、
以及 UIProcess/WebProcess 多进程架构与 IPC 语义——这些正是 iOS 应用内嵌
Web 内容所依赖的系统框架行为。

## 位置与规模（如实说明 checkout 完整度）

- 位置：`./external_refs/WebKit`（仓库根在 `external_refs/WebKit`，约 84 MB 磁盘）。
- **本 checkout 不完整**：`.git/info/sparse-checkout` 开启，仅检出顶层文件 +
  `Tools/` 的少量 CMake 条目；`Source/`、`LayoutTests/`、`JSTests/` 等目录
  **在工作区中不存在**（虽在 git 索引中登记，索引共约 47 万条路径）。
- 因此本目录实际只含**构建系统入口与项目文档**，不能直接查阅 JavaScriptCore、
  WebCore、WTF 等源码正文。需要源码正文时，按下面"获取完整源码"补齐检出。

### 版本线索

- git：`main` 分支，HEAD = `2c87e05`（2026-10-27 提交，iOS 全屏视频旋转修复，
  bug 329180）。属近 main 顶端版本，无显式版本号（WebKit 以提交定位）。
- `.wkdev-sdk-version`：`2.55-v3-a507ffd`（开发 SDK 版本标记）。
- `CMakePresets.json`（24 KB）与 `vcpkg.json`（声明 `icu` 及 AVIF/JPEG-XL/skia 等
  feature）表明这是 CMake + vcpkg 的现代化构建布局，最低 CMake 3.20。
- `Introduction.md`（110 KB）为官方架构导论，内容完整可用。

### 获取完整源码（Source/ 正文）

在 `external_refs/WebKit` 内执行（保留现有 git 历史，仅扩展稀疏检出）：

```sh
git sparse-checkout disable            # 或编辑 .git/info/sparse-checkout 添加 /Source/
git checkout main                      # 物化 Source/ 等目录；完整工作区约 4+ GB
```

或全新浅克隆：`git clone --depth 1 https://github.com/WebKit/WebKit.git`。
iOS 相关行为参考优先看 `Source/JavaScriptCore`、`Source/WTF`、`Source/WebCore/platform`、
`Source/WebKit/UIProcess` 与 `Source/WebKitLegacy`。

## 目录地图

当前磁盘上实际存在的条目：

| 路径 | 内容 | 对 Harmonios 的价值 |
|---|---|---|
| `Introduction.md` | 官方架构导论：各组件职责、JSC 四层级（Interpreter/Baseline/DFG/FTL JIT）、DOM/Render Tree、多进程模型 | 首选阅读，理解全貌与术语 |
| `ReadMe.md` | 构建/运行指南（Apple 平台、GTK/WPE/Windows port、`build-webkit`、`run-safari`） | 构建参考 |
| `CMakeLists.txt` / `CMakePresets.json` / `Makefile*` | 顶层构建系统入口 | 理解模块划分与编译开关 |
| `vcpkg.json` / `vcpkg-configuration.json` | 第三方依赖声明（icu、curl、sqlite3 等） | 依赖面参考 |
| `Tools/*.cmake`、`Tools/TestWebKitAPI/`（仅 CMake 清单） | 测试平台构建脚本 | 价值有限 |
| `Source/`、`LayoutTests/`、`JSTests/` | **未检出**（稀疏检出排除） | 需补齐后才有源码正文 |

完整仓库的组件布局（依据 `Introduction.md`，供补齐后导航）：

| 组件 | 职责 | Harmonios 关注点 |
|---|---|---|
| `Source/bmalloc` | bump-pointer 分配器 + IsoHeap（按类型隔离页，防 UAF 类型混淆） | Rust 侧内存/堆设计参考 |
| `Source/WTF` | 模板基础库：Vector/HashMap/HashSet、Ref/RefPtr/WeakPtr 智能指针 | 引用计数语义参考 |
| `Source/JavaScriptCore` | JS 引擎：字节码 + 四级执行层级；导出 iOS/macOS 的 JavaScriptCore API | JSC API 与运行时行为 |
| `Source/WebCore` | 最大组件：HTML/XML/CSS 解析、DOM、Render Tree、CSS JIT | 渲染管线与 Web API 行为 |
| `Source/WebCore/PAL`、`platform` | 平台抽象层 | 跨平台语义边界 |
| `Source/WebKitLegacy` | WebKit1：单进程 WebView (macOS) / UIWebView (iOS) | 旧版 iOS 内嵌 Web 行为 |
| `Source/WebKit` | WebKit2：多进程架构（UIProcess/WebProcess/NetworkProcess）+ WKWebView | iOS 现代内嵌 Web 与 IPC 语义 |

## 与 Harmonios 的关联

- **WKWebView/UIWebView**：HarmonyOS 上运行的 iOS 应用若内嵌 Web 内容，
  其行为契约（进程模型、JS 执行、scroll/手势语义）以 WebKit 源码为准；
  兼容层需复现 `WebKit`/`WebKitLegacy` 暴露的 Cocoa API 语义。
- **JSC API**：`JavaScriptCore` 框架的 C/Objective-C API（JSContext、JSValue、
  JSManagedValue）是 iOS 应用脚本化的基础，Harmonios 的 runtime 需对齐其
  内存管理与异常传播语义。
- **ARM64 汇编**：JSC 的 LLInt/Baseline 含大量 ARM64 汇编（`llint`、`jit`），
  可作为 native/ 目录 C/ASM 胶水与指令级行为（如 `native/` 调用约定）的参照。
- **IPC**：WebKit2 的 `IPC::Connection`、XPC 封装是 iOS 系统 IPC 风格的范例，
  对应 Harmonios 对 Darwin 框架行为的模拟需求。

## 使用要点

1. **先读 `Introduction.md`**（本 checkout 中最有价值的文件），建立组件与进程模型
   的术语表，再决定深入方向。
2. **查源码前确认目录存在**：本 checkout 无 `Source/`；用 `ls external_refs/WebKit/Source`
   验证，缺失则按上文 `git sparse-checkout disable` 补齐（注意磁盘与下载量）。
3. **定位版本**：引用具体行为时记录 HEAD 提交 `2c87e05`（2026-10-27）；与上游 main
   比对可用 `git log --oneline HEAD..origin/main`（若已 fetch）。
4. **搜索习惯**：WebKit 代码风格为 `Foo.cpp`/`Foo.h` 成对、`驼峰命名`；用
   `grep -rn "class WKWebView" Source/WebKit` 这类全词搜索；测试预期看
   `LayoutTests`（补齐后）。
5. **横向对照**：涉及渲染/布局语义时，可同时参考 Chromium（`external_refs` 若有）；
   但 iOS 特有行为（UIKit 集成、XPC、进程优先级）以本仓库为唯一权威。
6. **不要从本 checkout 直接构建**：缺少 `Source/` 与 `Tools/Scripts/build-webkit`，
   需补齐检出并安装 Xcode + Metal Toolchain 后方可构建。
