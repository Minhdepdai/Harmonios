# 同类开源项目可复用性调研（2026-11-19）

目的：回答"有没有现成开源代码能直接抄，少走弯路"。调研方式：GitHub 搜索 + 逐仓库
读 README/源码目录 + 官方文档核对；关键事实都给了链接，未核实的标注"未验证"。

## 0. 一句话结论

**没有"整包抄"的项目，但不是没有能抄的代码。** 能把完整 iOS 用户态跑在非 Apple
硬件上的项目（ios-sweet / Bergamota / HakiOS / ASoftware / vphone）全部依赖两件
Harmonios 拿不到的东西——**替换内核**或**起子进程装虚拟机**；鸿蒙官方明确禁止三方
应用 fork 进程，所以它们只能当"证据 + 零件库"，不能当底座。

真正能直接抄的是三块：**Metal/CA 图形栈（MIT）**、**Metal→Vulkan 前端（GPL/LGPL）**、
**Darling 的用户态内核服务架构（GPL-3.0，只能参照不能链接）**。

## 1. 平台硬约束（先看这条，它决定路线）

本次调研把鸿蒙手机端的限制逐条查了官方文档（详见
`artifacts/oss-survey-2026-11-19/ohos-cn-ecosystem.md` §2–§4），关键四条：

| 限制 | 官方证据 | 后果 |
| --- | --- | --- |
| **禁止三方应用 fork 进程** | 华为 FAQ（2026-10-27 更新）："当前禁止三方应用在手机设备上Fork进程" <https://developer.huawei.com/consumer/cn/doc/harmonyos-faqs/faqs-ability-29> | 所有"起子进程装 VM"的方案（ASoftware/vphone）死 |
| Native 子进程 API 仅 PC/2in1、Tablet，手机返回 `NCP_ERR_NOT_SUPPORTED`，且是 fork+dlopen 固定入口、**不是 exec** | <https://gitee.com/openharmony/docs/blob/master/zh-cn/application-dev/reference/apis-ability-kit/capi-native-child-process-h.md> | 同上 |
| **匿名可写可执行内存（JIT/TCG code cache）默认封堵**：`mmap(PROT_EXEC, MAP_ANONYMOUS)` 返回 `MAP_FAILED`、`mprotect` 返回 `EINVAL`；豁免权限 `ALLOW_WRITABLE_CODE_MEMORY` 仅 PC/2in1+Tablet、需 AGC 审核 | <https://developer.huawei.com/consumer/cn/doc/harmonyos-releases/changelogs-for-all-apps-b031>、<https://developer.huawei.com/consumer/cn/doc/harmonyos-guides/restricted-permissions> | **连"单进程 QEMU 全模拟"也死**（TCG 需要 W^X 代码缓存；TCI 解释器慢到不可用）。HiSH 的市场版就是"手机不支持 JIT，只能跑 TCI" |
| 强制代码签名；非签名域文件 `mmap(RX)` 实测 `EACCES(13)`（本仓库 bring-up 已记录） | <https://gitee.com/openharmony/docs/blob/master/zh-cn/application-dev/security/hapsigntool-overview.md> + `docs/bring-up.md` | 只能是"AOT 产物进签名 ELF"，不能运行期把 Mach-O 当代码映射 |

设备实测口径：OpenHarmony-7.0.0.105，`uname` = `HongMeng Kernel 1.13.0`（不是 Linux；
只提供 Linux ABI 兼容层，没有 binder 驱动/namespace/可加载模块）。

**推论**：
1. `ios-sweet` / `Bergamota` / `HakiOS`（换内核）—— 鸿蒙设备不可行。
2. `ASoftware iOS for Android`（fork QEMU 子进程 + 原生 EL0）—— 鸿蒙禁止 fork。
3. `vphone` / `darwin-vm` 单进程全模拟 —— TCG 需要 W^X，手机没有；TCI 太慢。
4. 只剩一条：**应用内 AOT 原生执行 iOS 用户态 + 自己实现内核语义（现在这条路）**。

所以"Harmonios 架构选错了、抄一个项目就行"不成立：**这个架构是被平台逼出来的唯一
可交付形态**，开源能给的是零件（图形、Metal 翻译、内核层设计），不是底座。
这也是本次调研最重要的结论。

## 2. 同形项目清单（谁已经把 iOS 跑在非 Apple 硬件上）

| 项目 | 形态 | 现在做到什么 | 许可 | 对 Harmonios 的意义 |
| --- | --- | --- | --- | --- |
| [dipa-studio/ios-sweet](https://github.com/dipa-studio/ios-sweet) ★1.4k | 真 XNU 刷进 Redmi Note 10 Pro | iOS 16.7.16 原版用户态 → SpringBoard/设置/控制中心，CPU 渲染 20–30fps | MIT | 证明"原版 daemon 全跑"是可行终点；它的 XNU 补丁/驱动可读，但换内核的路我们走不了 |
| [ry-diffusion/Bergamota](https://github.com/ry-diffusion/Bergamota) | ios-sweet 的 iOS 18 后继（Poco F1） | iOS 18.7.8 → 桌面；Renegade 把 arm64e 全量改写成 arm64（含 dyld shared cache） | **仓库无 LICENSE 文件** | `tools/renegade/pacstrip.py`、`renegade-rs` 已被我们移植（见 docs/pac-keys-off.md）。**无许可证是法务风险**，见 §6 |
| [darlinghq/darling-metal](https://github.com/darlinghq/darling-metal) + [indium](https://github.com/darlinghq/indium) + [mslc](https://github.com/darlinghq/mslc) | Metal 兼容栈三层 | ObjC `MTL*` ABI 外壳 / Metal C++→Vulkan + AIR→SPIR-V / MSL→SPIR-V 编译器 | **MPL-2.0 / 0BSD / MIT** | 许可最友好的一套；indium 要 Vulkan 1.3，是我们设备最大风险点 |
| [UniXNU/UniXNU](https://github.com/UniXNU/UniXNU) ★3.0k | XNU on 平板/手机（SM8550） | iOS 27/iPadOS 27 移植；文档写明 **arm64e 必须有硬件 PAC**（APA/API、EL1 可写 5 个 key），无 PAC 设备只能退回 arm64 | BSD-2-Patent | 我们若走"真 arm64e + 硬件 PAC"可对照它的 key 管理；否则只能静态剥离 |
| [oosexgang/hakios-xnu-kernel](https://github.com/oosexgang/hakios-xnu-kernel) ★2.8k | XNU 移植 + 完整文档站 + QEMU 目标 | POCO X5 Pro：窗口服务器经 Metal 出图；有 `docs/reference/metal.md` 讲清"怎么让原版 QuartzCore 用你的 Metal 插件" | MIT + APSL 2.0 | **文档价值最高**：CA/Metal 接缝的具体工程细节（见 §3.1） |
| [alpersamur3/asoft-ios](https://github.com/alpersamur3/asoft-ios) + [asoft-ios-android](https://github.com/alpersamur3/asoft-ios-android) | QEMU 里跑**未修改**的 iOS 16/26 用户态；Android 版把 QEMU 当子进程、用户态用"原生 EL0 引擎"在手机 CPU 上跑 | 锁 BL 的零售 Android 手机上，iOS 16 全屏可用（Safari/键盘/装 ipa），iOS 26 走 Turnip+metal2vulkan 出图 | App 代码 MIT；QEMU 分支 GPLv2；XNU 补丁 APSL | 架构上最接近"完美运行 IPA"的现成答案；**但依赖 fork/exec，鸿蒙上要改造成单进程** |
| [jprx/darwin-vm](https://github.com/jprx/darwin-vm) + [qemu-sptm](https://github.com/jprx/qemu-sptm) ★68 | 研究用 QEMU：SPTM/TXM/MIE、Apple 研究 VM 机型 | iOS 27 / macOS 27 启动到 root shell；"只打 1 个内核补丁、0 个用户态补丁"，PAC 关闭 | 见上游（QEMU GPLv2） | 若走"单进程全模拟"fallback，这是内核侧最省事的起点 |
| [vphone-linux](https://github.com/YahiaDev/vphone-linux)（本地已有） | Linux x86 上跑 vphone 虚拟 iPhone | iOS 26/27 完整 GUI（桌面/App/触摸），reims-vgpu + metal2vulkan | MIT | GPU 协议序列化与 metal2vulkan 集成参考 |
| [UniXNU/AdrenoMetal](https://github.com/UniXNU/AdrenoMetal) + [steelbrain/metal2vulkan](https://github.com/steelbrain/metal2vulkan) | iOS Metal → Vulkan | HakiOS 实测：CoreAnimation 全量走通，滑动 50–57fps | GPL-2.0+/LGPL-3.0+ | **我们图形路线最现实的桥**（本地已有 metal2vulkan） |
| [ry-diffusion/Chlorophyll](https://github.com/ry-diffusion/Chlorophyll) | iOS Metal 驱动（AIR→NIR→ir3） | backboardd 合成器 + SpringBoard 全走 Metal，含 IOSurface、CARenderer 探针 | README/NOTICE 声明 MIT（无顶层 LICENSE 文件） | **最值得抄的一块代码**，见 §3.1 |

补充 1：同类还有 `hackios-shiba-lab`（Pixel 8）、`ios-topaz` 等 fork 家族，均为"换内核"
路线，参考价值递减。

补充 2：**中文/英文社区都没有"鸿蒙上跑 iOS"的前作**（GitHub search `darling+harmonyos`=0、
`openharmony+lxc`=0；Gitee/AtomGit/GitCode 未见）。Harmonios 在公开信息里是独一份，
这意味着没有"照抄一张完整图纸"的可能，只能按零件拼。

## 3. 能直接抄的三块（文件级）

### 3.1 图形：Metal / CoreAnimation（最高优先，MIT）

**问题定位（HakiOS 文档给的，比我们自己摸快得多）**：iOS 16+ 的窗口服务器
（backboardd 里的 CoreAnimation 合成器）只认 Metal；没有 Metal 设备时它会**静默退回
OpenGL ES**。而 QuartzCore 里**没有 `default.metallib`**，uber shader 只有 451 个
特化 variant 存在 `default.pipelinelib` 里。HakiOS 的做法（`tools/ca-metallib.py`）：
用 QuartzCore 自己的 variant + 一份更高版本 CoreAnimation 的库合成出
`default.metallib`，启动时用 `ca_metallib=` 传给插件；插件再按 pipeline label 挑
variant，并给设备补 `targetDeviceInfo` 和 pipeline library 的打开方式，否则画面是
灰块。细节见
<https://github.com/oosexgang/hakios-xnu-kernel/blob/main/docs/reference/metal.md>。

**Chlorophyll 的代码构成**（`main` 分支；下表 `air/*.c` + `bgmtl.m` 合计约 2.1 万行）：

| 文件 | 行数 | 作用 |
| --- | --- | --- |
| `air/air_bitcode.c` | 421 | AIR（LLVM bitcode）读取 |
| `air/air_metallib.c` | 132 | `.metallib` 容器解析 |
| `air/air_to_nir.c` | 5201 | AIR → Mesa NIR 翻译 |
| `air/air_intrinsics.c` | 2061 | AIR intrinsic 映射 |
| `air/air_metal.c` | 7826 | **Metal API 实现**（device/queue/encoder/texture/IOSurface，基于 Gallium） |
| `src/bgmtl.m` | 2045 | ObjC 侧 `MTLDevice` 等类（注入进 App/backboardd） |
| `inject/bgmtl_inject.m` | — | 注入与看门狗 |
| `test/bgmtl_carenderer_probe.m`、`test/bgmtl_layer_probe.m` | — | **CARenderer / 图层树逐像素对照**，可直接当验收工具 |

**边界**：它的后端是 Mesa freedreno/ir3（Adreno）。鸿蒙设备是 Mali，接不上 ir3；
但 `air/`（AIR 解析 + Metal API 语义）是后端无关的，MIT 许可。实测数据（iOS 18.7.8
全系统 metallib）：`functions=20508, reader_ok=20485`（读 99.89%），到 ir3 只有 40.8%
—— 说明"能读 AIR"不等于"能出正确 shader"，覆盖率要按真实 app 统计。

**重要修正：不需要逆向 `CARenderServer`**。`CARenderer`
（`rendererWithMTLTexture:options:`）能在**进程内**把真实 CALayer 树编码成 Metal 命令；
Chlorophyll 的 `test/bgmtl_carenderer_probe.m` 在 iOS 18.7.8 真机跑通，我们自己的
`docs/graphics-feasibility-2026-10-30.md` 也已在 Maleoon 920C 上跑通 scene 0–3。
公开资料只有 theapplewiki 的 MIG 表（`CASCARenderServices_subsystem`，routine
40200–40215）。**结论：图形链路应砍掉 render server 这一段，而不是去逆向它。**

### 3.2 Metal→Vulkan：两套可选栈（按许可和 Vulkan 版本选）

**栈 A：Darling 三件套（许可最友好）**

| 仓库 | 许可 | 内容 | 关键文件 |
| --- | --- | --- | --- |
| [darlinghq/darling-metal](https://github.com/darlinghq/darling-metal) | MPL-2.0（文件级 copyleft，可链接） | 整套 ObjC `MTL*` ABI 外壳（223 文件）+ 40 个按 selector 的 guest 测试 | `src/Metal/MTLDevice.mm`(41KB)、`MTLRenderCommandEncoder.mm`、`MTLIOSurfaceCopy.mm`、`test/guest/*.m` |
| [darlinghq/indium](https://github.com/darlinghq/indium) | **0BSD** | Metal C++ API→Vulkan（device/texture/encoder/command buffer/hazard tracker/pipeline cache）+ **AIR→SPIR-V（`src/iridium/air.cpp`）**；含 `mtl2spv` CLI 与 **VkSurface 注入点**（已有 Xlib/Wayland） | `src/indium/*.cpp`、`src/iridium/{air.cpp,spirv.cpp}`、`src/indium-kit/layer.cpp` |
| [darlinghq/mslc](https://github.com/darlinghq/mslc) | MIT | **MSL 子集→SPIR-V 编译器**（`newLibraryWithSource:` 的前端），C ABI 可嵌入 | `include/mslc/mslc.h`、`known-issues.md` |

注意：`darling` **主仓没有** `src/frameworks/Metal`（只有 SDK 头和 stub），所以"抄
Darling 的 Metal"要抄这三个仓。风险：indium 要求 **Vulkan 1.3**（或
`VK_EXT_extended_dynamic_state*`，但用扩展替代 1.3 未实现）。

**栈 B：metal2vulkan（本地已有，要求更低）**

- [steelbrain/metal2vulkan](https://github.com/steelbrain/metal2vulkan)：translator 30.4 万行
  + air 5.6 万行 + runtime 26.1 万行；AIR→SPIR-V + "Metal API on Vulkan"；只要
  **Vulkan 1.2 + timelineSemaphore**；唯一独有能力是零拷贝外部内存导入
  （`dma_buf.rs`/`host_memory.rs`）；**没有 ObjC ABI、没有 MSL 编译器**，
  IOSurface/drawable 明确 out of scope。GPL-2.0+/LGPL-3.0+（LGPL 选项可用于闭源）。
- [UniXNU/AdrenoMetal](https://github.com/UniXNU/AdrenoMetal)：社区把"ObjC Metal 前端"
  补在 metal2vulkan 前面的做法，HakiOS 用 30 个补丁接到 iOS 16 QuartzCore 并跑通
  （`tools/m2v/adrenometal-ios16.patch`）—— 说明"ObjC 前端 + metal2vulkan"是走过一遍
  的组合。
- 一个 vulkaninfo 探针就能决定选 A 还是 B（看 device apiVersion 是否 ≥1.3、fd 导入
  扩展、OHOS vsync）。

**IOSurface 这一段没有任何现成代码**：Darling 主仓 `src/frameworks/IOSurface`
（GPL-3.0，memfd+udmabuf 导出 dma-buf，含 Vulkan/GL 互操作测试）可抄结构；reims-vgpu
的 `crates/reims-vgpu-core/src/iosurface/*`（约 4.5k 行）是 IOSurface 设备模型语义；
但 OHOS 侧对应物不是 dma-buf 而是 `OH_NativeBuffer` +
`VK_OHOS_external_memory`（`vkGetMemoryNativeBufferOHOS`，要求
`VK_EXT_queue_family_foreign`）—— **"IOSurface ↔ OH_NativeBuffer ↔ VkImage"必须自研**。

### 3.3 内核 / 系统服务层：Darling（GPL-3.0，只能参照）

[darlinghq/darling](https://github.com/darlinghq/darling) 的 `darlingserver` 是
"用户态内核服务器"，做的正是我们 Rust 层在做的事：Mach IPC、POSIX、Darwin syscall，
架构上**直接复用 XNU 源码片段**来实现 Mach 语义，而不是自己重写。关键设计（值得照搬
思路，不适合直接链接）：微线程（fiber）而非一 guest 线程一 Linux 线程、S2C RPC、
kqueue channel、事件循环、中断/信号处理。文档：
<https://docs.darlinghq.org/internals/darlingserver/index.html>。
注意两点：(a) 它的现状是 **GUI 应用仍不支持**（README 原话：GUI support in active
development）——说明"重写内核层"本身有多重；(b) 它依赖 mount/PID namespace + overlayfs +
fork/exec 起 launchd 当 PID 1（见
<https://docs.darlinghq.org/internals/basics/containerization.html>），这几样鸿蒙手机全没有，
所以 Darling **只能读代码、不能移植**。

**更值钱的是三件"许可干净的零件"**（细节见
`artifacts/oss-survey-2026-11-19/darwin-userspace.md`）：

| 零件 | 许可 | 能省什么 | 证据/边界 |
| --- | --- | --- | --- |
| [hermeticbuild/apple_mig](https://github.com/hermeticbuild/apple_mig) | **APSL-2.0** | **手写 MIG 编解码**：本机已 `autoreconf && make` 构建成功，用 SDK 的 `mach/task.defs` 生成 **arm64-apple-ios** 服务端 stub（130 个例程，含 `_kernelrpc_mach_ports_register3` 这类特例），214KB | 生成 C stub，Rust 侧走 FFI 或自写后端；`migcom.tproj/` + `compat/non_apple/mach/*` 是要点 |
| [apple-oss-distributions/launchd](https://github.com/apple-oss-distributions/launchd) 的 `liblaunch/` | 文件头 **Apache-2.0**（可闭源） | bootstrap 协议服务端+客户端、`*.defs`（`job.defs`/`helper.defs`/`notify.defs`/`mach_exc.defs`） | 依赖 Mach port/`vproc`，`libbootstrap.c` 底层 syscall 要替换 |
| PureDarwin `src/Libraries/XPC/libxpc`（本地已有） | **BSD-2-Clause** | 唯一把 `libbootstrap + libvproc + libxpc + mig(helper.defs)` 凑齐的样本，subsystem id `launchd_helper 4241011` 与 Apple 一致 | **序列化格式是否等于 Apple 线上格式未验证**；ravynOS 那支用 MessagePack，**明确不兼容**，只能抄对象模型/连接/传输 |

XNU 自身（APSL-2.0）是最好的语义规格：`osfmk/ipc/*`（39 文件，其中 20 个 .c 被
darlingserver 真的编进用户态）、`osfmk/kern/syscall_sw.c`（mach trap 表）、
`libsyscall/mach/*`（86 文件）—— 逐条译成 Rust 比猜语义快。

**最值得逐行读的两个设计（都在 `darling-xnu` fork 里）**

1. **`elfcalls` 机制**（`src/libsystem_kernel/emulation/linux_premigration/`）：
   Mach-O 侧**不直接发 Linux syscall**，而是回调加载器注入的 `struct elf_calls *`
   函数表。这正是"把 syscall 分发做成 vtable"的现成形态，可以直接映射成 Rust trait
   对象 / 函数指针表——比每条 syscall 一个 BRK 的热路径更省。旁边
   `xnu_syscall/bsd_syscall_table.c`（**293 条表项**）与 `bsd/impl/`（**233 个实现文件**）
   是我们 Rust 版 syscall 表的现成对照清单，`conversion/`（32 个头）是逐 syscall
   常量转换表。
2. **`darlinghq/darling-iokitd`**（89 文件，2026-11-17 仍活跃）是**完整可用的用户态
   IOKit 服务**，不是壳：`bootstrap_check_in("org.darlinghq.iokitd")` + 
   `mig(iokitmig.defs)`，内含 `IOService`/`IORegistryEntry`/`IOPlatformExpertDevice`/
   `IOPMrootDomain`、**`IOSurfaceRoot.mm`**、`HostInput.c` + `IOHIDInputDevice.mm` +
   `HostGamepad.c`、`IODisplayConnectDRM/X11`，还有 `tests/surface-selector-gaps.c`
   把 selector 缺口写成规格。对我们 IOKit / IOSurface / HID 三个卡点，这是最值得读的
   样本（GPL，只能读 → 重写）。

**XPC 线上格式（本轮最关键的更正）**：**只有 Darling 的 `darling-libxpc` 是 Apple 格式**，
另外两支都不是——

| 实现 | 序列化 | 能否与**原版** iOS 守护进程通话 |
| --- | --- | --- |
| `darlinghq/darling-libxpc` | **Apple XPC**：magic `0x40585043`（"@XPC"）、version 5、正文 bplist v0（`plist_binary_v0_deserializer.h` 含 `offset_size`/`reference_size`/`object_count` 全套字段，注释自陈"not present in official libxpc"）、`OOL_PORT_THRESHOLD` | **能**（GPL-3.0，读懂→重写） |
| ravynOS libxpc | MessagePack | 不能（只能自建服务互连） |
| PureDarwin libxpc | nvlist（`xpc2nv()`/`nv2xpc()` + 自带 `libnv/`） | 不能 |

⇒ 要和原版 `backboardd`/`SpringBoard`/`cfprefsd` 的 XPC 服务通话，`darling-libxpc` 的
`serialization.m` 是唯一正确的对照物（含 `type_to_class`/`descriptor_size`/OOL 阈值），
这直接决定 XPC 层怎么排期：**不是"我们自创格式"，而是"按它对齐 Apple 格式"**。

**apple_mig 的 Linux 可用性**：上游 CI（`.github/workflows/ci.yml`）跑在 `ubuntu-24.04`，
矩阵含 Linux amd64 / arm64，`configure.ac` 对非 `*-apple-darwin*` 主机自动加
`COMPAT_CPPFLAGS=-I compat/non_apple` —— Linux 宿主可用是 CI 背书的（本机只实测了 macOS）。
另有第二重佐证：Debian 把 MIG 作为独立源包 `mig` 发布，`gnumach` 的 Build-Depends 写着
`mig-for-host`。

**GNU Mach 的 MIG stub 不能拿来兼容 Apple**：GNU Mach 确有 `ipc/`（40+ 文件、
`Makerules.mig.am`）和 `aarch64/` 移植，但 64 位 inline port ABI 被 GNU 改过、还多一个自有
的 `ipc/copy_user.c`，与 Darwin 不兼容。

**可借的调试手法**：`alephsecurity/xnu-qemu-arm64` 的
`function-hooks/{ipc_kmsg_send,ipc_mqueue_send}/`（链接脚本 + `getsymbols.py` 给运行中内核的
Mach IPC 发送路径插桩）可以直接借来"抓 Mach 消息流与我们的实现逐条对拍"。

**架构警示**：darlingserver 是"独立 server 进程 + RPC"，鸿蒙禁 fork，这套形态不能照搬；
能搬的是它的 duct-tape 配方（把 `osfmk/ipc` 编进你自己的进程/线程）和
`duct-tape/include/darlingserver/duct-tape/hooks.h` 那 20 多个钩子的清单。

### 3.4 PAC：把"按装载地址重建签名"换成"静态剥离"（已部分在做）

Bergamota 的 Renegade 给了一张完整的 4 字节换 4 字节重写表：`RETAA→RET`、`BRAA→BR`、
`LDRAA→LDR`、`PAC*/AUT*/XPAC*→NOP`、`PACGA→EOR ROR #13`；对整份 arm64e dyld shared
cache（3861 个镜像、约 2220 万条指令）就地重写，**不改偏移/fixup chain/函数表**，然后
重算被改页的 CodeDirectory 哈希。关键结论来自 `docs/IOS18_FEASIBILITY.md` §4：
**dsc 里的认证指针是内核 map 时签的，Mach-O 的 chained fixups 是用户态 dyld 应用、
签名指令 NOP 后存的就是干净目标** —— 所以 4:4 重写不需要重建签名。

- 我们的设备管线**已经默认 `--pac strip`**（`docs/pac-keys-off.md`），方向是对的；
  剩下的是许可问题（见 §6）和把 `FJCVTZS` 这类无 1:1 重写的指令走 fallback（Bergamota
  是在内核 undef handler 里仿真；我们的做法要对应到自己的 trap 层）。
- [renegade-rs](https://github.com/ry-diffusion/Bergamota/tree/develop/tools/renegade-rs)
  是 Rust、`ReadAt`/`Write` 无文件系统依赖、与 Python 逐字节对拍的实现，架构上最适合
  嵌入我们的 converter —— 但同样无许可证。

## 4. 没有开源实现、必须自研的部分

以下没有任何开源**实现**，所有"跑起来了"的项目都是**跑真的 Apple 守护进程**：

- `FrontBoard` / `BackBoard` 的 scene 交付、`RunningBoard` 的进程管理
- `backboardd` 里的 CoreAnimation render server（`CARenderServer` 的 Mach 服务端）
- 反证据：Darling 的 `BackBoardServices` 是**零符号 load-only stub**（源码注释原话），
  它的 `runningboardd` 只应答两个 XPC selector（实测协议，`RBSServiceErrorDomain 501`）
  —— 连最强的那条开源路线在这块也只是壳子，不要指望它
- 原版 SpringBoard / 系统 App 的宿主环境

唯一能省时间的是**协议契约**，不是实现：

- [khanhduytran0/FrontBoardAppLauncher](https://github.com/khanhduytran0/FrontBoardAppLauncher)
  （Apache-2.0，191★，34 文件）是"使用者"而不是实现者，但它的
  `UIKitPrivate+MultitaskSupport.h`（288 行）与 `Hooks.m` 给出了这条链的真实形状：
  `FBSceneManager -createSceneWithDefinition:initialParameters:` → `FBScene
  -updateSettings:withTransitionContext:completion:` → `UIScenePresentationManager
  createPresenterWithIdentifier:`，以及原版 UIKit 会向系统索取的私有方法
  （`-_usesWindowServerHitTesting`、`-_allowsOcclusionDetectionOverride`、
  `-_extendsScreenSceneLifetime` 等）。配合 `external_refs/iOS26-Runtime-Headers`
  推 `FBSSceneSettings` 字段，比裸读反汇编省时间。
- **合成器语义**只能抄骨架：[GNUstep libs-quartzcore](https://github.com/gnustep/libs-quartzcore)
  （LGPL-2.1）`Source/CARenderer.m`（30KB，离屏光栅缓存 + blur）与
  [Cocotron](https://github.com/cjwl/cocotron) `QuartzCore/CARenderer.m`（371 行 GL1）；
  两者都**没有 IPC / CAContext / IOSurface / fence**。WinObjC 的 `CARenderer.m` 全是
  `@Status Stub` —— 这就是"这条路没有捷径"的直接证据。
- **`masksToBounds` 的视觉裁剪，开源世界里没人做对过**：touchHLE
  `composition.rs:638` 明写 `TODO: clipping/masksToBounds support`；libs-quartzcore
  `CALayer.m:1559` 只有 hitTest 语义、渲染无 scissor/stencil；Cocotron 无此概念。
  我们现在卡的"绿色轨道矩形 clip"没有可抄对象，必须自己按 CALayer 语义实现。

这就是为什么"抄一个项目"不能解决问题：它们都绕过了这块，而不是实现了这块。
我们能做的是把这块的**接口形状**从 Darling 的架构里借，实现仍要自己写。

## 5. 建议路线（含时间盒）

**A. 主线不变，图形立刻接开源（1–2 周）**
1. 先跑一次 `vulkaninfo` 探针（device apiVersion、fd 导入扩展、OHOS vsync）——它决定
   选 Darling 三件套（要 1.3、0BSD/MPL/MIT）还是 metal2vulkan（1.2、GPL/LGPL）。
2. 砍掉 render server 目标：用进程内 `CARenderer`（参考
   `Chlorophyll/test/bgmtl_carenderer_probe.m`），先把真实 CALayer 树编码成 Metal 命令。
3. 用 `darling-metal/test/guest/*.m` 的 40 个 selector 级测试当"Metal ABI 行为规格"，
   用 Chlorophyll `test/bgmtl_layer_probe.m` 的逐像素对照当验收；不要再用"宿主画一个
   画面"当证据。
4. 先跑通"最小 Apple layer/text/gradient → 真实 CA 事务 → 我们的后端 → 正确像素"，
   再谈 SwiftUI/Liquid Glass（与 docs/architecture-review-2026-10-30.md 的结论一致）。

**B. 放弃"VM 兜底"，把预算投到 AOT 路线**
- 原以为"单进程 QEMU 全模拟"可以当兜底，但官方已封匿名 W^X：QEMU TCG 的代码缓存
  无法分配（PC/2in1 才有豁免权限）。TCI 解释器在手机上慢一个数量级，不能当产品。
- 结论：**没有第二条路**。鸿蒙侧的"跑异种二进制"项目（Termony/Harmonix/HiSH/
  qemu-ohos）全部集中在 PC/2in1，或（HiSH）在手机上退化成 TCI；没有 Darwin 方向的
  前作。可借的只有思路：HNP 提供的原生辅助进程、elf-loader/qemu-vroot 绕执行位、
  qemu-ohos 的用户态装载器 —— 这些在手机上都用不了，PC 版才有意义。

**C. 不要走的路线**
- TouchHLE / WinObjC / Chameleon：32 位早期 iOS 或非原版框架，和"跑原版 IPA"目标冲突，
  只值得抄机制（ObjC 类替换、事件注入、图层光栅化）。
- 移植 Waydroid/LXC/proot/Darling 到手机：缺的是内核权限（exec/ptrace/namespace/
  W^X），不是缺代码；搬过来只是空壳。卓易通能跑 Android 是因为"系统级 iSulad 容器 +
  hmfs + 无内核 Android 镜像"，三方 HAP 拿不到同样的权。
- 自己实现 JIT/trampoline 引擎（V8/LuaJIT/自定义）：手机端匿名可执行内存直接失败；
  需要脚本能力就用系统 JSVM。

## 6. 许可证风险（必须先处理）

| 项目 | 许可 | 风险 |
| --- | --- | --- |
| Chlorophyll | README/NOTICE 声明 MIT，仓库**无顶层 LICENSE 文件** | 低，但建议向上游确认后再大规模抄 |
| ios-sweet / asoft / vphone-linux / hakios 非 XNU 部分 | MIT | 可自由用，保留版权声明 |
| Bergamota（含 renegade/pacstrip、renegade-rs） | **无 LICENSE 文件 = 保留所有权利**（`main`/`develop` 的 LICENSE 均 404，API `license=null`；只有第三方 LICENSES 目录） | 我们已移植 `pacstrip.rs`（docs/pac-keys-off.md）。建议：**按 ARM ARM 的编码规则重写**（表本身很小、属事实性内容）并删除对上游代码的逐行依赖，或联系作者要授权；这是本轮唯一"已经在用但许可不清"的地方 |
| Darling 主仓 | **GPL-3.0** | 不能链接进 HAP；只能读代码/当独立进程 |
| darling-metal / indium / mslc | **MPL-2.0 / 0BSD / MIT** | 可链接、可闭源（MPL 是文件级 copyleft，改动那些文件要开源）——**图形栈优先走这套** |
| metal2vulkan、AdrenoMetal | GPL-2.0+/LGPL-3.0+ | 动态链接 + 源码提供，或独立进程；需法务确认分发方式 |
| Apple XNU / dyld / mig | APSL 2.0 | 修改后分发有源码义务；只在本机跑问题不大 |

## 7. 证据与后续

- 并行深挖的原始调研写在 `artifacts/oss-survey-2026-11-19/`，本文件是汇总：
  - `ohos-cn-ecosystem.md`（338 行）：鸿蒙硬限制逐条官方证据、容器/虚拟机方案全灭
  - `ios-foreign-hw.md`（约 400 行）：ios-sweet/Bergamota/HakiOS/UniXNU/vphone 逐个核实，
    Renegade 重写表、许可核实、三路线对比
  - `graphics-metal.md`（407 行）：metal2vulkan/Darling 三件套/Chlorophyll/reims-vgpu/
    IOSurface/OHOS Vulkan 规范，含链路图与 MVP 工期
  - `uikit-layers.md`（492 行）：TouchHLE/WinObjC/Chameleon/GNUstep/OpenSwiftUI 逐个核实，
    FrontBoard 契约参考、masksToBounds 缺口、三档建议
  - `darwin-userspace.md`（423 行，22 个项目）：Darling/darlingserver 的 duct-tape 清单、apple_mig、
    Apple 官方组件许可（objc4/CF/Libc/libplatform/libdispatch）、Apple launchd、
    PureDarwin libxpc、XNU ipc 语义规格（全部路径经 `git ls-tree` 核实）。
    许可口径：`darling-xnu` 根目录只有 `APPLE_LICENSE`（APSL-2.0，对应上游
    `xnu-7195.141.2`），`darling/` 新增目录无 LICENSE（抽样 20 文件仅 2 个带 GPL 字样）
    ⇒ 按 Darling 项目 GPL-3.0 **保守处理**，只读不链。
    位置说明：`src/libsystem_kernel/` 存在，但在
    **`darlinghq/darling-xnu` fork 里**（676 文件，CMake 目标 `system_kernel` → 
    `/usr/lib/system/libsystem_kernel.dylib`），不在 `darling` 主仓；主仓的
    `src/external/{xnu,libsystem,dyld,objc4,libxpc,IOKitUser}` 都是子模块

五份调研已全部完成，原 5 条"未验证"已全部做实（结论见上）。另更正一处：
ravynOS 的 `Kernel/xnu` 是从 `distribution-macOS` rel/macOS-12 **导入**的，不是 Mach 移植
范例，降级为"仅语义参考"。
- 待验证项：鸿蒙上匿名 exec mmap 与线程/信号可用性（决定 §5B 是否成立）；Chlorophyll
  上游许可确认；Mali Vulkan 对 metal2vulkan 所需特性的支持度。
