---
title: Quick Start
description: 安装 Harmonios CLI，检查第一个 IPA，并按需部署到 HarmonyOS 真机。
---

# Quick Start

从源码安装 `harmonios` CLI，先完成一次不需要真机的 IPA 检查，再按需进入设备部署与运行诊断。

::: warning 实验性项目
Harmonios 仍在积极研发中，并不意味着任意 iOS 应用都能完整运行。当前 AOT 也不是 ARM64e 到 ARM64 的全量重编译；应用兼容性取决于具体指令、框架与运行时路径。
:::

## 1. 准备环境

仅安装 CLI 和检查 IPA，需要：

- macOS 或 Linux，以及 Rust 1.98 或更新版本的工具链（`rustup`、Cargo）。
- 完整的本地源码依赖。当前 `runtime` 直接引用 `external_refs/metal2vulkan`，该目录未包含在 Git 仓库中，也不会由安装命令自动下载。
- 一个你有权使用、未加密且包含普通 ARM64 可执行文件的 `.ipa` 包；加密 App Store 包与 ARM64e 目标不属于当前输入范围。

继续构建并部署到真机，还需要：

- macOS，以及默认安装路径下的 DevEco Studio、HarmonyOS SDK、BiSheng 编译器，和配置好的 Node.js、Java、hvigor、HDC。
- 一台已开启调试、可通过 HDC 连接的 ARM64 HarmonyOS 设备。
- 在 DevEco Studio 中配置本机签名；不要将证书、私钥或签名密码提交到仓库。
- 与当前实现匹配的 iOS 27 ARM64e 共享缓存、sysroot、系统资源及缓存 HSP。这些 Apple 输入和本地产物不随 Git 仓库分发。

::: tip 当前工具链边界
完整真机链路依赖 `artifacts/` 下的本地资源，并强绑定当前验证过的系统版本。IPA 能解析、能转换与能在真机运行是三个不同阶段，请按后面的验证方式逐项确认。
:::

## 2. 安装 Harmonios CLI

克隆仓库并进入项目根目录：

```sh
git clone https://github.com/oboard/Harmonios.git
cd Harmonios
```

先确认 `external_refs/metal2vulkan/Cargo.toml` 存在。如果你的源码快照缺少该目录，需要先取得与项目匹配的依赖快照，否则下一步会因路径依赖缺失而失败。确认依赖完整后安装统一 Rust 工具链：

```sh
cargo install --path tools/converter --locked
```

确认命令可用：

```sh
harmonios --version
harmonios --help
```

请保留这份源码目录：CLI 的构建与设备命令会定位仓库内的模块、配置和运行时产物。

## 3. 检查第一个 IPA

将路径替换为你的 IPA 实际路径：

```sh
harmonios inspect /absolute/path/to/App.ipa
```

命令会解包应用并输出 JSON，包括 Bundle ID、可执行文件、Mach-O 架构与依赖信息。能看到这份报告，就说明 CLI 安装和基础分析链路已经正常工作。

也可以生成转换产物，便于进一步检查：

```sh
harmonios convert /absolute/path/to/App.ipa --out ./artifacts/quick-start
```

`convert` 的完成只代表转换产物已生成；这些源码仍需编译和签名，不代表应用已经成功运行。

## 4. 部署到 HarmonyOS 设备

连接设备并确认 HDC 能识别它：

```sh
hdc list targets
```

在仓库根目录执行应用安装：

```sh
harmonios install /absolute/path/to/App.ipa --device <device-id>
```

只有一台已连接设备时可省略 `--device`。连接多台时请指定目标设备。
`install` 默认在签名、安装并登记应用后返回。加上 `--launch` 会继续请求设备打开该应用。
如果打开失败，可按终端提示使用 `harmonios run` 重试。安装和启动日志保存在终端显示的目录。

查看已登记的应用及其 Guest Bundle ID：

```sh
harmonios apps
```

这里展示的是本机工作区登记记录，不是设备应用清单。

## 5. 启动与采集诊断

启动已安装的应用：

```sh
harmonios run com.example.App --device <device-id>
```

`run` 启动后会立即返回。需要等待报告并收集诊断证据时，使用：

```sh
harmonios debug com.example.App --device <device-id> --output artifacts/quick-start-debug
```

`install --launch` 打开应用后，可用 `harmonios debug com.example.App collect --device <device-id>`
采集当前会话。诊断目录中的 `debug-observation.json` 记录电脑端从请求启动或开始采集到
收到报告或错误的耗时，包含 HDC 传输和轮询开销。实际交互延迟需通过设备上的输入和画面测量。

`debug` 默认会重新启动应用、等待运行报告，并在确认 Guest 已执行且产生有效帧后保存截图。后续使用 `--fast` 可复用当前已安装的宿主，但更换设备、修改原生代码或替换宿主后不要跳过重新部署。

::: important 如何判断“跑起来了”
命令退出、宿主白块或固定 `test-pixels` 画面都不能作为 iOS 应用首帧证据。请检查输出目录中的报告、运行阶段、信号和真实帧记录；发生 Guest 信号或场景故障时，`debug` 会保留证据并返回非零状态。
:::

## 常用命令

| 命令 | 用途 |
| --- | --- |
| `harmonios inspect App.ipa` | 解包并分析 IPA / Mach-O |
| `harmonios convert App.ipa` | 生成 AOT 转换产物 |
| `harmonios install App.ipa` | 构建、签名并安装，不默认启动 |
| `harmonios apps` | 查看本机登记的应用 |
| `harmonios run <bundle-id>` | 启动应用并立即返回 |
| `harmonios debug <bundle-id>` | 启动应用并采集报告与帧证据 |
| `harmonios debug <bundle-id> logs` | 查看运行时 HiLog 快照 |
| `harmonios debug <bundle-id> report` | 读取最近一次本地报告 |

项目源码与问题反馈请访问 [GitHub 仓库](https://github.com/oboard/Harmonios)。
