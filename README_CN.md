<div align="center">

<img src="docs/branding/guoyitong-icon.png" alt="Harmonios (果易通) Logo" width="120" height="120" />

# Harmonios（果易通）

**基于同一套原生 ARM64 核心架构，运行在 HarmonyOS 与 Android 上的 iOS 兼容层运行时**

[English](README.md) | **简体中文**

[![Platform](https://img.shields.io/badge/Platform-HarmonyOS%206.0%2B%20%7C%20Android%20(ARM64)-0A59F7?style=flat-square)](https://github.com/oboard/Harmonios)
[![Arch](https://img.shields.io/badge/Arch-ARM64%20%2F%20ARM64e-333333?style=flat-square)](#aot-与-pac-安全边界)
[![Core](https://img.shields.io/badge/Core-Rust%20%2B%20C%2B%2B20%20%2B%20ArkTS-DEA584?style=flat-square)](#系统架构)
[![Graphics](https://img.shields.io/badge/Graphics-Metal%20%E2%86%92%20Vulkan-AC162C?style=flat-square)](#真机性能实测)
[![GitHub Repo](https://img.shields.io/badge/GitHub-oboard%2FHarmonios-181717?style=flat-square&logo=github)](https://github.com/oboard/Harmonios)
[![License](https://img.shields.io/badge/License-AGPL--3.0-22C55E?style=flat-square)](LICENSE)
[![Sponsor](https://img.shields.io/badge/%E8%B5%9E%E5%8A%A9-%E7%88%B1%E5%8F%91%E7%94%B5-946CE6?style=flat-square)](https://afdian.com/a/oboard)

[![文档](https://img.shields.io/badge/docs-harmonios.oboard.fun-2A5BD7?style=flat-square&logo=readthedocs&logoColor=white)](https://harmonios.oboard.fun)
[![QQ 群](https://img.shields.io/badge/QQ%20%E7%BE%A4-Harmonios%20CN-12B7F5?style=flat-square&logo=qq&logoColor=white)](https://qm.qq.com/q/HN3PKWF2cQ)
[![Bilibili](https://img.shields.io/badge/Bilibili-%40%E4%B8%80%E5%9D%97%E5%B0%8F%E6%9D%BF%E5%AD%90-FB7299?style=flat-square&logo=bilibili&logoColor=white)](https://space.bilibili.com/36757915)
[![X](https://img.shields.io/badge/X-%40oboardream-000000?style=flat-square&logo=x&logoColor=white)](https://x.com/oboardream)

[核心特性](#核心特性) · [真机性能实测](#真机性能实测) · [系统架构](#系统架构) · [目录结构](#目录结构) · [快速开始](#快速开始) · [iOS Shell](#ios-shell-与自动化测试) · [文档索引](#文档索引) · [贡献指南](#贡献指南)

</div>

---

## 简介

**Harmonios（果易通）** 是一个面向 **HarmonyOS（主平台）** 并同时支持 **Android（ARM64）** 的跨平台 Darwin / iOS 原生兼容层与虚拟进程管理（VPM）运行时。两端**共享同一套底层核心架构**（Rust Darwin/XNU 内核、`native/` C++20/ARM64 执行引擎与 Metal → Vulkan 图形转译管线），上层分别对接 **HarmonyOS 宿主**（`ArkUI` / `OHAudio` / `OHNativeWindow`）与 **Android 宿主**（`Kotlin Material You` / `AAudio` / `Vulkan & Turnip`），在 ARM64 CPU 上**原生执行** iOS 应用（非指令解释器或动态二进制翻译）。

<p align="center">
  <img src="docs/public/showcase-grid.png" alt="Harmonios 果易通鸿蒙真机实拍展示" width="100%" />
</p>

> [!NOTE]
> 本项目仍处于积极研发阶段。**HarmonyOS 6.0+** 为当前主力验证平台（下方性能数据均基于真机 `MRT-AL10` / Maleoon 920C 实测）；**Android（ARM64）** 已复用同一套底层核心、完整模拟器桥接、`DevicePresets` 与 `AAudio` 音频输出（已在 `Xiaomi 12S` / Android 15 API 35 完成 `app-release.apk` 编译与安装验证）。详见 [研发状态记录](docs/development-state.md)。

---

## 核心特性

- **原生 ARM64 / ARM64e 执行引擎**：通过 AOT 封装、指令页适配与指针认证（PAC）边界桥接，在 ARM64 处理器上直接运行原版 `dyld`、iOS 系统守护进程及第三方应用。
- **完整 VPM 多进程 iOS & watchOS 环境**：支持运行 iOS（`launchd`、`SpringBoard`、`backboardd`、`PosterBoard`、`liveactivitiesd`、`kbd`）与 **watchOS 27**（`Carousel`、`ClockFace` 表盘与蜂窝应用网格）核心系统进程，支持原生 **iOS 26/27 Liquid Glass** 视觉材质、**灵动岛（Dynamic Island）**、3D Apple Watch 表壳与 Digital Crown 硬件滚轮以及独立鸿蒙窗口投影（`HarmoniosSpecifiedAbility`）。
- **高性能 Metal → Vulkan 图形管线**：基于 `metal2vulkan` 实现 AIR/MSL 到 Vulkan 的即时转译与管线磁盘缓存（`vk_cache`），结合 `AtCall` 主命令缓冲内联与纹理级 `VkFramebuffer` 缓存，单 pass CPU 开销低至 **0.25 ms**。
- **原生系统与硬件桥接（`HarmoniosKits`）**：
  - 图形与媒体：`Metal` → `Vulkan`、`OpenGL ES` → `EGL/GLES`、`AudioUnit / AVAudioPlayer` → `OHAudio`（48 kHz 立体声 0 underruns）、`AVCodec`、`Haptics`。
  - 系统能力：`URLSession` / DNS（Rust 原生 HTTP + HarmonyOS 网络栈）、V8 `JSVM`、`CoreLocation`、`CoreMotion`、`UserNotifications`、`IconServices`、`DocumentPicker`、`Share`、`Security` 等。
- **一套核心，双端宿主（HarmonyOS + Android）**：**HarmonyOS 6.0+**（主平台，配端上安装器 `ohos-installer`）与 **Android（ARM64）** 共享同一套 `runtime/` + `native/` 引擎——鸿蒙端对接 ArkUI / `OHAudio` / `OHNativeWindow`，安卓端对接 Kotlin Material You / `AAudio` / Vulkan（含 Turnip）与独立 `:simulator` 进程。
- **兼容 macOS/iOS 习惯的虚拟 Shell**：内置 `harmonios shell`（支持 `open`、`simctl`、`log`、`input`、`wm`、`launchctl`、`vmmap` 等），便于真机调试与端到端自动化测试。

---

## 真机性能实测

以下数据均在真机 **`MRT-AL10`**（HarmonyOS + Maleoon 920C GPU）上实测采集（详细过程与日志见 [docs/development-state.md](docs/development-state.md)）：

| 指标维度 | 实测结果 | 备注 |
|---|---|---|
| **冷启动首帧（Frame #1）** | **5.87 s** | `SpringBoard` 就绪 `1.02 s`，`PosterBoard` 就绪 `9.67 s` |
| **系统应用冷启动（点击 → `MTLDevice` 就绪）** | **0.84 s – 1.87 s** | Calendar `0.84s` / Photos `0.86s` / Clock `0.94s` / Settings `1.12s` / Safari `1.21s` / Maps `1.23s` / Notes `1.87s` |
| **App 开关过渡动画** | **60 – 99 FPS** | Clock 冷开 `66.0–99.3 FPS`（`p50 = 8.4–8.8 ms`）、Settings `59.9–63.6 FPS`、Safari `60.5–65.6 FPS` |
| **单 Pass 图形 CPU 开销（`backboardd`）** | **0.25 ms / pass** | 99.9% pass 走主 CB 内联快路径，支持 `1,549 passes/s` / `4,950 draws/s` |
| **3D / 游戏实测（Candy Crush Saga）** | **60.0 FPS** | 15+ Vulkan 管线编译通过 + 48 kHz 立体声音频连续 7,500+ chunk 零欠载 |

---

## 系统架构

```mermaid
flowchart TD
    subgraph Host["双端宿主层（共享同一套底层核心）"]
        A1["HarmonyOS 宿主（主平台）<br/>harmonios / ohos-installer (ArkUI)"]
        A2["Android 宿主<br/>android/ (Kotlin · Material You · :simulator)"]
    end

    subgraph Native["共享执行与桥接层 (C++20 / ARM64 ASM)"]
        B1["VPM 进程调度与预热池<br/>vpm_simulator / data_pager"]
        B2["信号枢轴与无锁 Syscall 分发<br/>execution_probe / darwin_dispatch / PAC"]
        B3["ObjC & Kit 桥接层<br/>metal_objc_bridge / HarmoniosKits / JSVM"]
    end

    subgraph Kernel["共享 Darwin / XNU 兼容内核 (Rust)"]
        C1["Mach / MIG / XPC / Launchd<br/>mach_hub / mig / services"]
        C2["BSD Syscall & 虚拟文件系统<br/>darwin / vfs / net_http / pty"]
        C3["图形转译后端<br/>metal_objc / msl_compiler / metal2vulkan"]
    end

    subgraph Platform["平台 NDK & 硬件"]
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

## 目录结构

```text
Harmonios/
├── AppScope/               # HarmonyOS 应用级配置（包名、版本号等）
├── harmonios/              # 主宿主 HAP（ArkUI 模拟器容器、独立窗口投影、N-API 入口）
├── hmruntime/              # 核心运行时 HSP（打包 libharmonios.so：Rust + C++20 + ASM）
├── ioscache/               # 独立签名的 iOS 共享缓存 HSP 载体
├── ohos-installer/         # 端上独立安装器 HAP（ArkTS UI + Rust 核心）
├── runtime/                # Rust 实现的 Darwin/XNU 内核、MIG/XPC、VFS 与 Metal→Vulkan 后端
├── native/                 # C++/ARM64 汇编执行层、图形桥接、HarmoniosKits 与公共头文件
├── crates/                 # 共享 Rust Crates（harmonios-format、aea-tools、hapsigner、muka_rust_hdc）
├── tools/
│   ├── converter/          # `harmonios` CLI 工具（IPA/IPSW 处理、ELF 打包、真机部署与 Shell）
│   ├── inspector/          # Harmonios DeviceHub（帧率、CPU Profiler、性能监控与可触摸屏幕镜像）
│   └── installer-core/     # 跨端签名、华为云 OAuth 与 AEA 解密核心库
├── android/                # Android 宿主（Kotlin Material You、:simulator、Turnip/Vulkan、AAudio）
├── external_refs/          # Git submodules（如 metal2vulkan）
├── patches/ & scripts/     # 上游依赖补丁与应用脚本
├── tests/                  # 原生 ABI、渲染器与多 Guest 内核测试
└── docs/                   # 架构设计文档、VitePress 站点与 archive/ 历史实验记录
```

---

## 快速开始

### 1. 环境准备

- **DevEco Studio / HarmonyOS SDK**（API 20+ / HarmonyOS 6.0+，包含 `hvigorw`、`hdc` 与 OpenHarmony NDK）
- **Rust 工具链**（需安装 `aarch64-unknown-linux-ohos` 目标）
- **Git**（用于拉取 `metal2vulkan` 等子模块）

> [!IMPORTANT]
> 本机签名配置沿用 DevEco 的 `build-profile.json5`，请勿将私有证书、`.p12` / `.cer` / `.p7b` 或密钥提交至仓库。

### 2. 检出源码与子模块

```bash
git clone https://github.com/oboard/Harmonios.git
cd Harmonios
git submodule update --init --recursive
```

### 3. 运行单元测试

```bash
# 运行转换器 CLI 单元测试
cargo test --manifest-path tools/converter/Cargo.toml --lib

# 运行端上安装器 Rust 核心单元测试
cargo test --manifest-path ohos-installer/rust/Cargo.toml --lib

# 运行运行时单元测试
cargo test --manifest-path runtime/Cargo.toml --lib
```

### 4. 构建 HarmonyOS 应用包

```bash
# 1. 构建主应用 harmonios HAP 与运行时 hmruntime HSP
hvigorw assembleHap -p product=default -p module=harmonios@default --no-daemon

# 2. 打包鸿蒙端上独立安装器 ohos-installer（自动交叉编译 Rust 核心并组装 HAP）
./ohos-installer/scripts/package_installer.sh --no-daemon

# 3. 构建 Android 宿主 APK（复用同一套 Rust + C++20 核心，ARM64）
cd android && ./gradlew :app:assembleRelease
```

### 5. 使用 `harmonios` CLI 转换与调试

```bash
# 安装本地 CLI 工具
cargo install --path tools/converter --locked

# 检查 IPA 依赖与 Mach-O 结构
harmonios inspect /path/to/App.ipa

# 准备 IPA 并一键部署到真机调试
harmonios prepare-ipa /path/to/App.ipa
harmonios run-device --no-clean --output artifacts/my-run
```

更多细节请参阅 [快速上手文档](docs/quick-start.md) 与 [工具链说明](docs/toolchain.md)。

---

## iOS Shell 与自动化测试

Harmonios 在真机进程内提供兼容 Darwin/iOS 的虚拟 PTY 与命令 Shell（监听设备本地 `127.0.0.1:48492`），可通过 `harmonios shell` 经 `hdc fport` 一键接入，支持标准 Unix 管道与常见移动自动化指令：

```bash
# 交互式 Shell（支持 Tab 补全、历史记录与 VT100 行编辑）
harmonios shell

# 单条命令或自动化脚本
harmonios shell -c "wm size && open -b com.apple.mobiletimer"
```

<details>
<summary>点击展开常用内置指令与端到端脚本示例</summary>

| 分类 | 指令 | 常用示例 |
|---|---|---|
| **应用生命周期** | `open`、`simctl`、`xcrun simctl` | `open -l`、`open -b com.apple.mobiletimer`、`simctl terminate booted <id>`、`simctl location set <lat> <lon>` |
| **触控与按键** | `input` | `input tap 0.5 0.5`、`input swipe 0.5 0.8 0.5 0.2 250`、`input keyevent home` / `app_switch` / `spotlight` |
| **统一日志** | `log` | `log show --process MobileTimer --level error -n 20`、`log stream`、`log erase` |
| **显示与进程** | `wm`、`ps`、`pgrep`、`pkill`、`top`、`launchctl` | `wm size`、`pgrep -l MobileTimer`、`launchctl list` |
| **内存与诊断** | `free`、`vm_stat`、`vmmap`、`pmap`、`df` | `free -m`、`vm_stat` |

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

## AOT 与 PAC 安全边界

- **AOT 封装而非二进制重编译**：当前 AOT 将原始 Mach-O 段及选定的共享缓存页封装进签名 ELF，由 ARM64 CPU 直接执行；代码页转换仅处理 Darwin `SVC` 与线程指针访问，不全局移除 PAC/AUT 或认证跳转。
- **ARM64 / ARM64e 互操作约束**：缓存中的认证指针按实际装载地址和当前进程密钥重建。ARM64e 返回的已签名指针必须先验证原有签名，再提供给 ARM64 调用方使用，不得直接剥离签名来放行认证失败的指针。

---

## 文档索引

- [架构总览（v1）](docs/v1.md)
- [实时研发状态与真机验证记录](docs/development-state.md)
- [核心渲染与 CoreAnimation 流水线](docs/rendering.md)
- [MIG / XPC 与场景 IPC 协议](docs/scene-ipc-protocol.md)
- [PAC 密钥与 ABI 边界](docs/pac-keys-off.md)
- [历史实验归档](docs/archive/)

---

## 贡献指南 — 「Swarm It」开源计划

欢迎加入 **「Swarm It」开源计划**！我们希望凝聚更多开发者与 AI 算力，共同把 **果易通（Harmonios）** 建设得更加强大。加油华为，加油 China！

三大核心目标：

1. **提升兼容性（最重要）**：让更多 iOS App / IPA 能够稳定运行在鸿蒙上。
2. **提升性能（最重要）**：持续优化图形（Metal → Vulkan）、CPU 调度与内存占用（RSS / PSS / VMA / Swap）。
3. **适配更多鸿蒙机型**：不同 HarmonyOS 6.0+ 手机的 CPU 指令集与 GPU 支持的 Vulkan 特性各不相同。较新 GPU 机型可利用新的 Vulkan 特性提升性能，**但必须通过能力探测与门控保证老机型的兼容性**。

> [!TIP]
> **想运行的 App / IPA 不够流畅、出现卡顿或闪退？**
> 我们已在 [CONTRIBUTING.md](CONTRIBUTING.md) 中准备好一段**可直接复制给 AI Agent 的提示词**：只需填入应用与机型信息，即可让 AI 借助 `tools/converter` 与 `tools/inspector` 定位原因、修改源码、重新构建验证，并向 Harmonios 提交 PR！

参与贡献前请留意以下约定：

1. **先读状态文档**：开发前请查阅 [docs/development-state.md](docs/development-state.md) 了解最新真机验证基线与已知坑点。
2. **提交信息规范**：遵循 `<type>(<scope>): <subject>`（`type` 为 `feat`、`fix`、`docs`、`style`、`refactor`、`test`、`chore`），主题行以动词开头并控制在 50 字符内，正文按 72 字符换行并说明修改动机、原理与副作用。
3. **验证优先**：不将未经过构建/测试验证的能力写成已完成；提交代码前请确保相关 `cargo test` 与 `hvigorw` 构建通过，避免引入热路径性能回归。
4. **安全与隐私**：切勿提交个人签名证书、调试密钥、苹果专有固件镜像或第三方闭源 IPA 文件。

---

## 赞助支持

如果 Harmonios（果易通）对你有帮助，或者希望支持项目持续优化 HarmonyOS 与 Android 的兼容性与性能，欢迎在 [爱发电](https://afdian.com/a/oboard) 支持作者。

---

## 致谢

本项目得益于以下优秀的开源项目与社区生态：

- [metal2vulkan](external_refs/metal2vulkan) — Metal AIR 到 Vulkan SPIR-V 编译器与运行时
- `muka_rust_hdc` / `hapsigner` / `aea-tools` — HarmonyOS 调试通信、HAP 签名与 Apple AEA 解密基础库

---

## 声明与许可

- **版权所有**：`Copyright (C) 2026 the Harmonios authors (each commit's author, in the git history).`
- 本项目采用 **双协议（Dual Licensing）** 模式：
  - **开源协议**：**[GNU Affero General Public License v3.0（`AGPL-3.0-only`）](LICENSE)** — 欢迎所有人使用、修改、贡献与 Fork，但任何衍生作品或网络服务都必须在 `AGPL-3.0` 下公开完整对应源码。
  - **署名与品牌保留（AGPLv3 第 7 条补充条款）**：开源使用时必须保留原作者署名（`oboard`）、项目名称（`Harmonios` / `果易通`）、Logo 及版权声明，不得冒用或虚假背书。详见 [TRADEMARK.md](TRADEMARK.md)。
  - **商业授权（Commercial License）**：如需**闭源使用/集成**、**去除原作者署名或 Logo**，或企业法务不允许使用 `AGPL-3.0`，请通过 GitHub 联系 `oboard` 获取单独的商业授权。
  - **贡献者协议**：提交 Pull Request 即表示同意 [CLA.md](CLA.md)。
- 本项目仅提供兼容层运行时与开发工具链源码，**不包含任何 Apple 专有系统镜像、共享缓存（`dyld_shared_cache`）或第三方受版权保护的应用程序**。
- 使用本项目时，请确保所使用的 iOS 固件与应用程序均通过合法合规途径获取，并严格遵守相关软件许可协议与当地法律法规。
- 各第三方依赖库（位于 `crates/` 与 `external_refs/`）沿用其各自目录中的开源许可证。
