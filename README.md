
# 果易通

**Harmonios**

> 在 HarmonyOS 设备上原生执行 ARM64 iOS 应用的通用 AOT 兼容层与运行时架构。

架构见 [v1 方案](docs/v1.md)。当前已打通 ArkUI → C++ → Rust、真机 Gate 0、Mach-O 签名 ELF 打包和原版 iOS dyld 引导，并持续补齐 MIG、XPC、Swift ABI 与图形输出。

**最新进展（2026-12-06）：**
- **iOS 26/27 Liquid Glass 全链路激活（60–90 FPS）与宿主设置持久化**：动态合成 `/System/Library/FeatureFlags/*` 与 `CoreMaterial.framework` 材质配方，实现 60–90 FPS 高性能玻璃胶囊代理、`vibrantColorMatrix` 物理着色、叶子 `CAShapeLayer` 矢量符号光栅化、`SDFPortalLayer` 门户修复与 `AttributeGraph` 通用 `mach_vm_remap`；宿主 Settings 页支持跨进程磁盘持久化（`${filesDir}/harmonios-settings.json`）切换 Liquid Glass / 经典模式。
- **零拷贝 Vulkan Swapchain + 原生 Kit 桥接**：CoreAnimation `CARenderer` 直接渲染至 `VK_OHOS_surface / VK_KHR_swapchain`；新增 `HarmoniosKits` 原生 NDK 桥接层（振动、音频、通知、定位、传感器、网络状态）与安全占位兼容层（CloudKit、Photos、LocalAuthentication、StoreKit、CoreBluetooth）。
- **文字状态更新颠倒闪烁修复**：在 `scene_refresh.cpp` 中为脏层及时触发 `displayIfNeeded` 并在 `CATransaction flush` 后即时收口新生成的 `CABackingStore`/`CGImage`，彻底消除 SwiftUI `Text` 与 UIKit `UILabel` 状态刷新时的瞬间上下颠倒闪烁。
- **第三方开源 IPA 批量实机验证**：在 MRT-AL10 真机上完成 27 款开源/工具类 IPA 与源码项目的安装与运行测试，Level 1（4/4）与 Level 2（6/6）**10/10 全部完美运行**（详见下方兼容性总表与 [2026-12-06 实机实验记录](docs/ipa-suite-2026-12-06.md)）。
- **宿主与工具链**：`tools/converter`（`harmonios`）统一负责 IPA 准备、内嵌 `@rpath` 框架 AOT 打包与预签名、真机部署和报告采集；支持 Specified 独立实例启动、CgBI 图标解析、崩溃日志查看与复制弹窗。

---

## IPA 兼容性测试总表

以下为在 HarmonyOS 真机（MRT-AL10，当前验证运行时 `runtime-glass20`）上实测的开源 iOS 应用与工具兼容性状态，均基于真机截屏与运行日志核验：

> 状态说明：
> - ✅ **完美运行**：真机冷启动零崩溃，原生 UI 与核心交互正常运行。
> - 🟡 **部分运行**：完成打包安装并成功启动进入应用代码/渲染阶段，但受特定框架或子系统限制未达完整交互。
> - ❌ **暂未支持**：受本地缓存缺页或打包安全校验阻塞，尚未完成启动运行。

| 层级 | 应用 | 来源 | 兼容性状态 | 实测说明 |
|---|---|---|---|---|
| Level 1 | **SwiftUI Calculator** | [c12n/swiftui-calculator](https://github.com/c12n/swiftui-calculator) | ✅ 完美运行 | 暗色/亮色双模 1:1 还原 iOS 26/27 Liquid Glass 视觉，实心矢量符号清晰无闪烁，`7 + 8 = 15` 交互实测 60–90 FPS 零崩溃 |
| Level 1 | **SwiftUI 2048** | [unixzii/SwiftUI-2048](https://github.com/unixzii/SwiftUI-2048) | ✅ 完美运行 | 4x4 棋盘完整渲染，滑动手势与方块合并正常（零崩溃） |
| Level 1 | **2048** | [LeTarrask/2048](https://github.com/LeTarrask/2048) | ✅ 完美运行 | 补齐 ICU 78 数据并清理无 `shadowPath` 容器阴影通道，启动页与 4x4 棋盘像素还原且滑动零崩溃 |
| Level 1 | **ToDoList** | [rursache/ToDoList](https://github.com/rursache/ToDoList) | ✅ 完美运行 | 补齐 `_SwiftData_SwiftUI` 缓存叠加与持久化 `NSUserDefaults` 桥接后，真实打开 `ToDoList.store` 并完整渲染 5-Tab（Inbox / Today / Upcoming / Settings / Search）界面与交互（`12 frames`，零崩溃） |
| Level 2 | **LBox** | [Lolendor/LBox](https://github.com/Lolendor/LBox/releases) | ✅ 完美运行 | 完整渲染 Store / Apps / Download / Settings 4-Tab 界面与交互（`157 frames`，零崩溃） |
| Level 2 | **Aidoku** | [Aidoku/Aidoku](https://github.com/Aidoku/Aidoku/releases) | ✅ 完美运行 | SQLite WAL `-shm` 与 CoreData 完整打通，5-Tab 漫画阅读器 UI 与交互正常（`216 frames`，零崩溃） |
| Level 2 | **Feather** | [claration/feather](https://github.com/claration/feather/releases) | ✅ 完美运行 | CoreData 持久化加载正常，Sources / Library / Settings 3-Tab 原生 UI 完整渲染（`180 frames`，零崩溃） |
| Level 2 | **iTorrent** | [XITRIX/iTorrent](https://github.com/XITRIX/iTorrent/releases) | ✅ 完美运行 | 含 `LibTorrent` / `OpenSSL` 等 6 个内嵌框架，暗色 UI 渲染正常且后台引擎线程稳定运行（零崩溃） |
| Level 2 | **AppDB** | [n3d1117/appdb](https://github.com/n3d1117/appdb/releases) | ✅ 完美运行 | 37 个内嵌框架全部加载，5-Tab 界面与 Settings 交互正常（`11 frames`，零崩溃） |
| Level 2 | **SideStore** | [SideStore/SideStore](https://github.com/SideStore/SideStore/releases) | ✅ 完美运行 | 补齐 Swift Concurrency 协作线程池（`WQ_FLAG_THREAD_COOPERATIVE` / `WQOPS_QUEUE_REQTHREADS2`）、`NSFileCoordinator` 进程内桥接、合成 `embedded.mobileprovision` 与叶节点 `endAppearanceTransition` 后，真实打开 `AltStore.sqlite` 并完整进入 5-Tab（News / Sources / Browse / My Apps / Settings）主界面（`245 frames`，零崩溃） |
| Level 3 | **Pocket8** | [jevonlipsey/pico-ios](https://github.com/jevonlipsey/pico-ios/releases) | 🟡 部分运行 | 零崩溃拉起 `Capacitor` + `WKWebView -> ArkWeb` 并注册 `bridge` handler，支持基础 `WKURLSchemeHandler` 桥接，页面资源加载仍在完善 |
| Level 3 | **Mirarr** | [mirarr-app/mirarr](https://github.com/mirarr-app/mirarr/releases) | 🟡 部分运行 | 完整跑通 Flutter + Dart AOT + Storyboard + Vulkan `MTLDevice`，受上游只读依赖 `external_refs/metal2vulkan` 报 `Container(BadTag)` 阻塞 Impeller 着色器编译 |
| Level 3 | **Spotube 5 (Flutter)** | [team-spotube/spotube](https://github.com/team-spotube/spotube/releases/tag/v5.1.2) | 🟡 部分运行 | 47 个内嵌框架加载成功并跑通 Flutter 全栈，零崩溃，与 Mirarr 同阻塞于 `metal2vulkan` `Container(BadTag)` |
| Level 3 | **Spotube 6 (KMP)** | [team-spotube/spotube](https://github.com/team-spotube/spotube/releases/tag/v6.1.0) | 🟡 部分运行 | 已创建 `UIWindow` 且主线程零崩溃，受后台 `libdispatch` workqueue 线程中断阻塞初始化 |
| Level 3 | **Delta** | [rileytestut/Delta](https://github.com/rileytestut/Delta/releases) | 🟡 部分运行 | 通过海量 ObjC 类打包与 BKHID 激活进入 `AppCode`，受后台 `libdispatch` manager 锁断言阻塞场景创建 |
| Level 3 | **Yattee** | [yattee/yattee](https://github.com/yattee/yattee/releases) | 🟡 部分运行 | 28 个音视频/着色器框架加载并进入 `AppCode`，早期 `CloudKit` 路径触发 `abort()`（待补测 `HarmoniosKits` 占位层） |
| Level 4 | **iSH** | [ish-app/ish](https://github.com/ish-app/ish/releases) | 🟡 部分运行 | 通过 App Group 回退进入 `AppCode`，`-[Roots init]` 归档导入失败导致 `defaultRoot == nil` |
| Level 4 | **PPSSPP** | [hrydgard/ppsspp](https://github.com/hrydgard/ppsspp/releases) | 🟡 部分运行 | 成功加载 `libMoltenVK.dylib` 并拉起多个模拟器后台线程（零崩溃），主线程等待图形后端初始化 |
| Level 4 | **PojavLauncher** | [PojavLauncherTeam/PojavLauncher_iOS](https://github.com/PojavLauncherTeam/PojavLauncher_iOS/releases) | 🟡 部分运行 | 21 个框架（含 `MetalANGLE` / OpenJDK）加载并进入 `AppCode`（零崩溃，停留在启动期等待） |
| Level 4 | **Reynard Browser** | [minh-ton/reynard-browser](https://github.com/minh-ton/reynard-browser/releases) | 🟡 部分运行 | 支持无后缀 230 MB `Frameworks/XUL` 打包并映射 `GeckoView`，动态库初始化期触发 `SIGSEGV` |
| Level 4 | **UTM SE** | [utmapp/UTM](https://github.com/utmapp/UTM/releases) | 🟡 部分运行 | 全部 56 个 QEMU/GStreamer 框架完成打包安装与加载，框架静态 constructor 触发 `abort()` |
| Level 4 | **LiveContainer** | [LiveContainer/LiveContainer](https://github.com/LiveContainer/LiveContainer/releases) | 🟡 部分运行 | 打包安装成功，dyld 补丁/JIT 注入 constructor 触发 `abort()`（宿主崩溃日志弹窗可正常捕获并复制） |
| Level 4 | **Code App** | [thebaselab/codeapp](https://github.com/thebaselab/codeapp/releases) | ❌ 暂未支持 | IPA 内置工具链 ZIP 含 POSIX 符号链接成员，被转换器安全策略拒绝暂存 |
| 工具 / 其他 | **Filza (NoURLScheme 4.0.2)** | [TIGI Software (Filza)](https://www.tigisoftware.com/default/?p=439) | ✅ 完美运行 | 文件浏览、底部 5 项工具栏图标、设置页 SafeArea 正常渲染与交互（`11 frames`，零崩溃） |
| 工具 / 其他 | **Breeze** | [breeze-project-org/Breeze](https://github.com/breeze-project-org/Breeze/releases) | 🟡 部分运行 | 9 个 Flutter 框架跑通至 `metal2vulkan` `Container(BadTag)`，零崩溃 |
| 工具 / 其他 | **TwinDesk** | [InukaAsith/TwinDesk](https://github.com/InukaAsith/TwinDesk/releases) | 🟡 部分运行 | 打包安装并启动，`_PhotosUI_SwiftUI` 初始化抛出 ObjC 异常 |
| 工具 / 其他 | **MusicDL** | [guohuiyuan/go-music-dl](https://github.com/guohuiyuan/go-music-dl/releases) | 🟡 部分运行 | 支持 Fat/Universal Mach-O 切片签名并进入 `AppCode`，旧版 Go 1.12 runtime `tlsg` 扫描触发 `SIGSEGV` |

---

## 架构体系与核心模块

### 1. 转换与编译工具链 (`tools/converter/`)
提供现代化的 macOS / Linux CLI 工具：
- `harmonios inspect <Foo.ipa>`：深层解包分析 Mach-O 头表、段分布、ARM64/ARM64e 依赖库树、动态符号表及应用资产。
- `harmonios convert <Foo.ipa>`：自动生成针对 HarmonyOS 的统一 AOT 镜像、C ABI 包装层、规整化应用图标与 `manifest.json` 清单。
- `harmonios build` / `sign` / `install`：联动 DevEco 工具链完成 HAP 组装、证书签名与真机一键推送部署。

### 2. 运行时兼容内核 (`runtime/`)
用 Rust 实现的高性能、内存安全的 Darwin/XNU 内核兼容层：
- **模块化 MIG 子系统 (`runtime/src/mig/`)**：基于 `MigRegistry` 动态路由，解耦 `task`、`vm`、`port`、`host`、`iokit`、`clock` 等核心子系统，实现严格的 Mach 消息结构体与 NDR 编解码规范。
- **系统服务总线 (`runtime/src/services/`)**：提供即插即用的 `SystemService` 框架与 `BootstrapNamespace` 命名空间管理，内置 `cfprefsd`、`notification_center`、`runningboard` 核心服务，支撑 Foundation / UIKit 上层调用。
- **BSD & XNU Syscall 调度**：支持 TSD 基址直接分发（hot-path 规避）、POSIX 文件虚拟化、内存安全映射与原子事件驱动。

### 3. 平台胶水与执行探针 (`native/`)
- **ARM64e PAC 认证体系**：在 `native/abi/pac_sign.S` 中实现 IA/IB/DA/DB 硬件密钥指针重签名与认证。
- **直接调用桩 (`native/abi/direct_call_stub.S`)**：消除陷阱热路径，通过稳定 C ABI 提升系统调用吞吐量。
- **原生图形表面桥接 (`native/graphics/`)**：封装 `OHNativeWindow` 与 `libnative_drawing` 2D 矢量引擎，桥接 CoreAnimation / IOSurface 软件呈现流水线。

### 4. ArkUI 宿主启动器 (`harmonios/`)
- **Applications 动态应用桌面**：动态扫描沙箱与已安装 Feature，展示真实应用图标、名称与规格。
- **AppRunner 独占全屏容器**：作为 `HarmoniosSpecifiedAbility` 的承载容器，实现无外框、无干扰的沉浸式应用呈现。

---

## AOT 与 PAC 的边界

当前 AOT 指将原始 Mach-O 段及选中的共享缓存代码封装到 HAP 签名 ELF，
由 ARM64 CPU 原生执行；它尚不是把 ARM64e 全量重编译成 ARM64 的编译器。
现有代码页转换处理 Darwin SVC 和线程指针访问，不全局删除 PAC/AUT 或认证跳转。
缓存中的认证指针按实际装载地址和当前进程密钥重建。

目标 IPA 是 ARM64，而 iOS 共享缓存是 ARM64e，因此仍需在两者的 ABI 边界适配。
适配须限定到已审计的指令、字段与缓存 UUID；ARM64e 返回的已签名指针必须先验证
原有签名，再提供给 ARM64 调用方使用，不得直接剥离签名来接受认证失败的指针。

---

## 构建与真机验证

需要 DevEco Studio 的 SDK、Node、Java、hvigor/HDC、Rust；远程下载使用 curl。生产构建和真机运行不再依赖 Python。
本机签名沿用 DevEco 的 `build-profile.json5`，不要提交私有签名材料。

渲染依赖使用 Git submodule 固定版本。首次检出或更新代码后，在仓库根目录运行：

```sh
git submodule update --init --recursive
```

如果 `external_refs/metal2vulkan` 已经是本地 checkout，请先保留未提交改动，再初始化 submodule。
`runtime` 默认启用 `metal-renderer`，而桌面转换器 CLI 不链接 GPU 后端。
需要本地固件、模拟器资源或 dyld cache 的测试不在干净 checkout 中运行；准备好这些输入后，可用 `cargo test --manifest-path tools/converter/Cargo.toml -- --ignored` 运行。

```sh
# 1. 运行 Runtime 单元测试与转换器测试
cargo test --manifest-path runtime/Cargo.toml
cargo test --manifest-path tools/converter/Cargo.toml
cargo clippy --manifest-path tools/converter/Cargo.toml --all-targets -- -D warnings

# 2. 转换目标 IPA
cargo install --path tools/converter --locked
harmonios prepare-ipa /path/to/Foo.ipa

# 3. 组装与真机一键调试
harmonios run-device --no-clean --output artifacts/my-run
```

`harmonios run-device` 会在选页配置更新或缓存不存在时重打包，并在缺少数据包时生成非执行数据 pack。
可执行 cache 由独立签名的 `ioscache` HSP 提供，entry HAP 不再携带该库。
工具自动暂存预编译库、构建 HSP；首次将 HAP/HSP 一起安装，后续按 SHA-256
stamp 和已安装模块状态复用 HSP，仅上传小 HAP。

---

## 项目组织架构

- `include/harmonios/runtime.h`：统一 C ABI 接口规范，定义运行时上下文、应用描述符与系统调度入口。
- `runtime/`：Rust 编写的 Darwin/XNU 兼容内核，包含 MIG 接口、系统服务与内存虚拟化。
- `native/`：C++ / 汇编平台层，包含 PAC 签名桩、直接系统调用桩、`OHNativeWindow` 图形管线与探针。
- `harmonios/`：ArkUI 宿主工程，包含 Applications 桌面、Specified 独立实例启动器与暗黑材质组件。
- `tools/converter/`：独立 Rust CLI 转码工具，实现 IPA 解包、Mach-O 深度分析、AOT 重写与资源导出。
- `tools/`：HSP 打包缓存提取、真机自动化测试与故障分析工具链。
- `docs/`：包含 v1 架构规约、CoreAnimation 渲染流水线、MIG 通信协议与启动记录。
