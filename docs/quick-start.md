---
title: 快速上手
description: 下载果易通安装器（ohos-installer），开启鸿蒙无线调试并完成华为签名，在手机上轻松体验 Harmonios。
---

# 快速上手（Getting Started）

用起来其实**非常简单**！你不需要在电脑上敲一大堆复杂命令：

> **拿到 `ohos-installer`（果易通安装器）主程序并装到手机 → 点开它 → 剩下的所有操作都可以直接在手机上完成。**

先点一点下面的交互示意图，10 秒看懂完整流程：

<InstallerMock lang="zh" />

::: tip 开始之前准备
- **HarmonyOS 6.0 及以上** ARM64 手机（主平台，下方步骤以鸿蒙 `ohos-installer` 为主）
- **使用 Android 手机？** `android/` 宿主已共享同一套底层核心（Kotlin Material You、`:simulator`、Turnip/Vulkan、`AAudio`），可从源码通过 `cd android && ./gradlew :app:assembleRelease` 构建 APK
- 一个 **华为开发者账号**（鸿蒙端本地个人调试签名用）
- 你自己合法获取的 iOS 固件或未加密 ARM64 `.ipa` 安装包（本仓库与官网不分发任何 Apple 专有文件）
:::

---

## 第一步：下载并安装果易通安装器（`ohos-installer`）

1. 前往 [下载中心](/download)，选择最适合你的下载源（国内推荐 **`ghfast.top`** 镜像加速）。
2. 下载最新的 `Installer-*-unsigned.hap`（由 GitHub Actions 自动构建）。
3. 使用个人华为签名将它安装到手机上（首次安装可用 DevEco Studio 自动签名或本地签名工具完成）。

装好后在桌面点开 **果易通安装器（`ohos-installer`）**，后面的无线调试连接、运行时部署、签名配置、IPA 导入与安装，全部都有图形界面引导，**直接在手机上操作即可**！

---

## 第二步：开启鸿蒙开发者选项与无线调试

为了让 `ohos-installer` 在本机完成应用部署与调试，需要先打开鸿蒙的**开发者选项**和**无线调试**：

1. 打开手机 **设置** → **关于手机**（或「关于本机」）。
2. 找到 **版本号**，**连续快速点击 7 次**。
   - 系统提示输入锁屏密码时，输入后即可看到「您已处于开发者模式」。
3. 返回 **设置** 主界面，进入 **系统和更新** → **开发人员选项**（也可以直接在设置顶部搜索「开发者选项」）。
4. 开启 **USB 调试**（部分鸿蒙版本首次无线连接前需要此开关配合信任授权）。
5. 开启 **无线调试**，记下页面显示的 **IP 地址和端口号**（例如 `192.168.3.24:43811`）。
6. 打开 **果易通安装器（`ohos-installer`）**，按界面提示填入 IP 与端口完成本机连接。

<InstallerMock lang="zh" :step="1" mode="single" />

::: info 小贴士：找不到「无线调试」开关怎么办？
- 请确认手机系统已升级至 **HarmonyOS 6.0+**，且已连接 **Wi-Fi 局域网**（关闭纯移动数据）。
- 部分机型在开发人员选项中可能需要先打开 **USB 调试** 后，**无线调试** 选项才会显示或可点击。
- 如使用电脑端调试，也可以连接同一 Wi-Fi 后通过 `hdc tconn <IP>:<端口>` 建立连接。
:::

---

## 第三步：关于华为 App 签名的常见问题

HarmonyOS 出于安全机制要求，所有安装到真机的 `.hap` / `.hsp` 包都必须经过**有效的华为签名**。

<InstallerMock lang="zh" :step="2" mode="single" />

### 1. 为什么 GitHub 下载的是 `unsigned.hap`？
GitHub Actions 构建出的产物是**未签名包（`unsigned`）**，这是为了避免把任何个人证书或密钥放到开源仓库中。你需要用自己的华为开发者账号签名后才能安装。

### 2. 怎么签名？有哪些注意事项？
- **个人开发者免费签名（推荐）**：登录华为开发者联盟账号，在 DevEco Studio 或 `ohos-installer` 内置的签名流程中生成调试证书与 Profile（`.p12` / `.cer` / `.p7b`），确保你的手机设备 UDID 已加入调试 Profile。
- **有效期与续签**：调试证书和 Profile 存在有效期（过期后应用可能无法启动或无法覆盖安装），届时重新申请/刷新 Profile 再次签名安装即可。
- **多模块签名一致**：果易通包含主程序（`harmonios`）、运行时（`hmruntime`）和缓存模块（`ioscache`）等包，**安装或更新时请确保它们使用同一套签名配置**，否则可能出现安装校验失败。

### 3. 常见签名报错排查
| 报错现象 | 常见原因 | 解决方法 |
| --- | --- | --- |
| 安装提示签名校验失败 / `signature verification failed` | 包未签名，或新旧版本签名不一致 | 使用同一套证书重新签名；必要时先卸载旧版本再安装 |
| 提示设备未在 Profile 中 | 当前手机 UDID 未加入调试证书 Profile | 在华为开发者后台 / DevEco 自动签名中添加当前设备并更新 Profile |
| 证书或 Profile 已过期 | 调试签名超过有效期 | 重新生成调试证书与 Profile 后重签 |

::: warning 安全提醒
**永远不要**将你自己的 `.p12`、`.cer`、`.p7b` 证书文件、密码或 OAuth 令牌上传到 GitHub、论坛或聊天群。
:::

---

## 第四步：导入固件并完成安装，在手机上搞定一切

在 `ohos-installer` 的第 3 步中选择你自己合法获取的 iOS 27 固件（`.ipsw`），安装器会一次性部署共享缓存、模拟器与系统应用：

<InstallerMock lang="zh" :step="3" mode="single" />

安装完成后会进入主界面，在这里你可以一站式完成：

- 直接点击 **打开果易通** 体验 iOS 桌面与应用；
- 点击 **+ 安装应用** 导入并安装 `.ipa` / `.tipa` / `.deb`；
- 调整 **性能与系统特性开关**（例如动态壁纸、桌面小组件、模拟设备机型等）。

<InstallerMock lang="zh" :step="4" mode="single" />

---

## 进阶：给开发者的电脑端工具

如果你想进一步调试应用、排查闪退或参与 [「Swarm It」开源计划](/swarm-it)，仓库 `tools/` 目录下提供了两个非常强大的电脑端工具：

- **`tools/converter`（`harmonios` CLI）**：在电脑上完成 IPA/IPSW 检查与转换、真机部署，以及通过 `harmonios shell` 操控果易通（`open`、`simctl`、`input`、`log`、`wm`、`launchctl`、`vmmap` 等）。
- **`tools/inspector`（Harmonios DeviceHub）**：实时监测运行中的 **性能指标、CPU Profiler、帧率（FPS）、内存/PSS/GPU**，并内置**可触摸交互的鸿蒙屏幕镜像**，方便直接复现问题与调试。

```bash
# 克隆仓库并拉取子模块
git clone https://github.com/oboard/Harmonios.git
cd Harmonios
git submodule update --init --recursive

# 安装 harmonios CLI（converter）
cargo install --path tools/converter --locked
harmonios shell
```

遇到 App 卡顿、画面异常或闪退？前往 [「Swarm It」计划](/swarm-it) 复制专属 AI 提示词，一起修好它并提交 PR！
