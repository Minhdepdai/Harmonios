# 多 guest 资源模型：统一存放与分层共享设计

日期：2026-11-07（2026-11-08 增补启动画像与 10s 路径）。状态：设计提案，
第 0/0.5/1 层已落地，第 2/3 层为规划。
关联：`swiftui-color-first-frame-2026-11-07.md`（首帧突破）、
`architecture-review-2026-10-30.md`（总架构）。

## 启动画像（2026-11-08，冷启动至首帧 ~28s）

对 SwiftUIColorRed 的完整带时间线启动剖析（`harmonios` 报告 + hilog 双源）：

| 阶段 | 耗时 | 内容 | 性质 |
| --- | ---: | --- | --- |
| 进程创建+探测+dyld | ~1.5s | AppRunner、原生预载、探测链、AOT 校验 | 固定开销，已薄 |
| App 引导 | ~17s | UIKit/SwiftUI 初始化，约 12 万次 trap、2-3k 数据页故障 | **guest 实算为主** |
| 场景交付等待 | 含于上 | UIApplicationMain-post 门是死陷阱，空闲匹配器在 AppCode 后 ~17s 才放行 | 受 App 引导约束 |
| 场景构建+willConnect | ~9s | 字体 0.4s、会话/HID/工作区 1.2s、**willConnect 6.9s**、窗口 1.9s | guest 实算为主 |
| 渲染呈现 | ~1s | metallib 加载、管线、draw、present | 已薄 |

Trap 普查（180s 窗口）：TSD 类 BRK 约 54.8 万次（最大信号源，~1.4s）、
mach_msg 2 万、文件 IO 1.1 万、数据页故障 3.3k。信号与故障合计仅数秒——
**~25s 的主体是 guest 代码在兼容层上的真实计算**。

### 10 秒路径

1. **PAC 原生重打包（决定性）**：设备具备 PAC 硬件且认证重链基已验证通过，
   但 cache 以剥离模式打包，每次函数调用/返回/objc 消息都付出兼容税。
   以硬件 PAC 重打包 cache 是唯一能把 guest 实算提速数倍、进抵 10s 的杠杆；
   属工具链级工程，需全量回归。
2. **信号风暴削减**（辅助，预计 -2~4s）：54.8 万次 TSD trap 每次一次完整
   信号投递；可在打包期把 TSD 访问改写为直读宿主 TSD 或内联基址。
3. **场景门重建**（辅助）：UIApplicationMain-post 与 dispatch_main 两个
   固定门在当前 SwiftUI 启动路径上不触发，场景交付完全依赖保守的空闲
   匹配器；若找到可审计的更早注入点，可与 App 引导重叠。
4. 场景探针内部的已定节流（方法转储一次性、字体幂等、位图探测一次性）
   已落地；剩余部分量级 <1s。

## 问题陈述

当前每启动一个 guest，都要在进程内重新“启动一整套 iOS”：重新暂存 sysroot、
重新映射 dyld 缓存、重建 mach 服务与 workloop、跑满 180 秒诊断窗。
两个事实加重了这个代价：

1. **同一 bundle 的全部 guest 能力共享一个进程**（appspawn 按 bundle 复用进程，
   证据：黄/红能力同驻 pid 24964 并由 `targetAppChanged` 重启切换）。
2. **每次启动都重写共享 sysroot**（含 GB 级 dyld 缓存），
   而文件是同 bundle 全部进程共用的 `filesDir`——
   一个 guest 在另一个 guest 已映射这些文件时重写它们，
   既是第二启动慢的根因，也是共存稳定性的隐患。

目标：多开时共享同一套内存资源；系统资源统一存放，单点写入、多读共享。

## 分层资源模型

| 层 | 内容 | 共享方式 | 现状 |
| --- | --- | --- | --- |
| 0 磁盘资源 | sysroot、缓存包、字体、metallib、shader cache | 统一目录、一次暂存、只读消费 | 目录已统一（应用级 `files`）；**每次启动仍全量重写，需改为一次暂存** |
| 1 只读映射 | dyld 缓存映射、`libhm_ioscache.so`、metallib | 文件-backed mmap，内核页缓存天然跨进程共享 | 已成立，无需改动 |
| 2 运行时服务 | mach 端口、服务桩（render server/xpc/fontd）、workloop、dispatch 管理器 | 同进程内可复用；跨进程需 IPC | 每 guest 独立重建，是“重启一整套 iOS”的主体 |
| 3 每 guest 私有 | 寄存器上下文、线程栈、Objective-C 堆、layer tree | 只能私有（内存即状态） | 不可避免，但体量远小于系统资源 |

关键认知：多 GB 的 dyld 缓存经文件映射后，物理页在内核页缓存中只存在一份，
跨进程是共享的；真正随 guest 数量线性增长的是第 2 层的引导开销与第 3 层的私有堆。
因此“恐怖”的部分不是缓存本体，而是**每次启动重复做第 0 层重写 + 第 2 层全量引导**。

## 第 0 层：统一存放与一次暂存（已落地）

- **写入者唯一**：安装器（Rust 工具链）是 sysroot 的唯一写入者；guest 运行时只读。
  安装器已有 `remote_file_exists` 跳过逻辑与版本化暂存目录的雏形。
- **一次暂存**：AppRunner 启动时若发现版本标记（文件清单 + 总字节数的
  `.hm-staging-marker`）匹配，跳过全部 sysroot 重写。修复前每次启动都以 TRUNC
  重写全部清单文件（含 GB 级缓存），同 bundle 其他进程正映射着这些文件——
  既是第二启动慢的根因，也是共存稳定性的隐患。
- **版本化目录**：`sysroot/<manifest-hash>/`，安装新内容不再与运行中的
  guest 竞争同一批文件路径。

## 第 0.5 层：部署与原生库抽取（2026-11-08 补强）

真机排查证实 HarmonyOS 包管理的三条行为，安装器必须显式应对：

1. **同版本替换不刷新抽取库**：`bm install -r -d` 携带不同 `.so` 的同版本
   HSP，已抽取的原生库保持原样；且抽取副本在 bundle 卸载后仍被复用。
2. **HSP 模块不可单独卸载**：`bm uninstall -m hmruntime` 报
   "uninstall missing installed module"；HAP 模块（guest、launcher）可以，
   这正是 guest 每次安装前卸载自身的理由。
3. **孤儿中间产物会投毒共享库目录**：launcher 模块历史构建残留的
   `libharmonios.so` 会被一并打包进 HAP，在共享库目录中遮蔽 hmruntime HSP
   的新副本，且同版本安装永远不会被修正。

安装器的对策：

- 构建后校验 launcher HAP 不得内嵌 `libharmonios.so`（assert_launcher_excludes_runtime）。
- 以原生 .so 的内容哈希判定 runtime 是否变化；变化则在构建前提升
  `AppScope/app.json5` 的 versionCode（计数器持久化于
  `artifacts/cli/bundle-version`），并把 ioscache 包纳入同批安装保持版本一致——
  版本升级是包管理支持的唯一可靠“强制重抽取”杠杆。
- 记录已安装 payload 的哈希戳（`artifacts/cli/runtime-module.sha256`），
  只在内容真正变化时走升级路径，日常 guest 迭代不触发 2.3GB 缓存重传。

## 第 1 层：只读映射（已成立）

文件-backed 映射的物理页由内核页缓存共享，无需工程改动。
需要保持的纪律：映射始终只读（写时拷贝页仍按进程计费），
`cache-data.pack` 这类大文件永不进入“每启动重写”路径。

## 第 2 层：运行时服务的统一（规划）

### 方案 A：单进程多 guest（短期，顺应平台进程模型）

同一 bundle 本来就一个进程。把“开多个”实现为**一个宿主进程内并存的多个
guest 会话**：

- runtime 增加 guest 会话表（`guest_session.rs` 已有生命周期雏形），
  共享同一套缓存映射、Metal device、shader cache 与服务桩；
- 每个 guest 会话持有私有上下文（CPU 上下文、栈、mach 端口命名空间、layer tree）；
- 宿主为每个会话维护独立 XComponent surface，前台切换只换呈现目标，
  不重启 guest 执行；
- `targetAppChanged` 从“重启整个 runApp”改为“挂起当前会话、激活目标会话”；
  诊断窗（180s）仅在显式验证命令下运行，交互路径直出首帧。

收益：第二及之后的 guest 边际成本 = 私有堆 + 一次会话引导，
不再有 GB 级 I/O 与全量服务重建。

### 方案 B：系统服务进程（跨进程，中期）

当需要跨 bundle 或强制多进程时，引入单一长驻 `system_server` 进程：

- 独占 dyld 缓存映射与数据页 pager、Metal device、shader cache；
- 承载全部服务桩（render server、xpc、notification center、fontd），
  客户端经 mach IPC 连接——运行时已有 mach 端口与服务目录基础设施
  （`runtime/src/services/`），迁移成本可控；
- guest 进程只读映射缓存 + 连接 system_server，
  私有部分仅剩第 3 层。

代价：服务调用从进程内跳表变为 IPC 往返，热路径（CA commit、HID）
需要批处理与异步化设计；崩溃隔离改善（服务单点可监控）。

### 推荐路径

先做方案 A（与平台进程模型一致、改动集中在运行时与会话管理），
把第 0 层一次暂存作为前置；方案 B 留待出现真正的跨进程需求
（多 bundle 或系统级资源策略）再启动。

## 验收指标

- 黄已渲染时启动红：红出现首帧的时延、红启动期间黄的帧不中断；
- 两 guest 同驻时PSS 增量（期望主要来自私有堆，而非缓存映射）；
- 第二 guest 启动的磁盘写入量（期望接近零）。

## 已知遗留（2026-11-08）

- **metal2vulkan 后台线程拆解故障**：宿主线程复用（FFRT 池）下，Metal 探测的
  device 拆解偶发在同线程的探针上下文存活期 fault（drop glue、栈损坏）。
  已隔离：`ProbeSignal` 对 pc 不在当前探针代码范围内的非 trap 故障记为独立的
  `foreign-fault` 事件（带 pc/lr 证据），不再误判给被测夹具；guest 渲染不受影响。
  根因在 metal2vulkan device 生命周期，是独立工作项。
- **版本升级会收窄模块集**：runtime 触发的版本升级安装只携带当前 guest，
  其余 guest 模块需各自重装一次（快速路径，无 2.3GB）。后续可把注册表中的
  全部 guest 纳入升级安装。
- **前台呈现**：同进程两个 AppRunner 页面同时存活时，画面归属由 WMS 决定；
  会话化切换（方案 A）落地后由前台会话独占呈现。
