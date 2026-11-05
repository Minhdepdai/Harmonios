---
name: ref-darwin-xnu
description: Apple XNU 内核源码参考。当任务涉及 Mach IPC/MIG 消息格式、Mach trap、VM/端口语义、BSD/POSIX 系统调用行为、IOKit 匹配等 Darwin 内核层语义时加载，用于对照 runtime/ 的 Rust 兼容实现。
---
# darwin-xnu (XNU 内核源码) 参考指南

## 概述
`./external_refs/darwin-xnu` 是 Apple 公开的 XNU 内核源码（git tag `xnu-7195.121.3`，对应 macOS 11 / iOS 14 时代，BSD 部分源自 FreeBSD）。XNU 是混合内核 = Mach 微内核（osfmk/）+ BSD POSIX 层（bsd/）+ IOKit C++ 驱动框架（iokit/）。
作为 Harmonios `runtime/` Rust 兼容层的**语义对照基准**：Harmonios 的 MIG 子系统、trap 分发、syscall 表、NDR 编解码均可在此找到权威实现。

## 位置与规模
- 路径：`./external_refs/darwin-xnu`（repo 根含 git 历史，HEAD 即 xnu-7195.121.3）
- 约 85 MB，~3000 个 C/H/.defs 源文件
- 许可证：APPLE_LICENSE（APSL 2.0），头文件普遍带 `@APPLE_OSREFERENCE_LICENSE_HEADER_START@`

## 目录地图
| 子目录/文件 | 用途 |
|---|---|
| `osfmk/` | Mach 内核：ipc/（ipc_kmsg.c、ipc_port.c、ipc_mqueue.c 消息核心）、kern/（trap 表、调度、host/task/thread）、vm/（Mach VM）、mach/（48 个 MIG .defs + mach_traps.h） |
| `osfmk/kern/syscall_sw.c:104` | **Mach trap 表** `mach_trap_table[MACH_TRAP_TABLE_COUNT]`（mach_reply_port=26 等，Harmonios MigRegistry 对照源） |
| `osfmk/mach/mach_traps.h` | Mach trap 编号/签名的用户态声明 |
| `osfmk/mach/*.defs` | MIG 子系统定义（task、vm_map、mach_vm、thread_act、mach_port、clock、exc、mach_host 等） |
| `osfmk/mach/ndr.h`、`osfmk/mach/{arm,i386}/ndr_def.h` | **NDR（Network Data Representation）** 编码格式定义，Harmonios NDR 编解码对照 |
| `osfmk/kern/ipc_mig.c`、`osfmk/ipc/ipc_kmsg.c` | MIG 消息路由与 kmsg 打包/解包语义 |
| `bsd/` | BSD/POSIX 层：kern/（syscalls.master、init_sysent.c、mach_loader.c Mach-O 加载）、vfs/、net/、dev/、pthread/ |
| `bsd/kern/syscalls.master` | **BSD syscall 主表**（865 行，syscall 编号 → 原型），经 `bsd/kern/makesyscalls.sh` 生成 init_sysent.c |
| `libsyscall/` | 用户态 syscall 库：mach/*.defs（task.defs 等仅 include osfmk 版本）、wrappers/、err_*.sub（Mach error code 文本表） |
| `libsyscall/mach/err_*.sub` | Mach error code 名称表（KERN_*、MACH_SEND_* 等的字符串化） |
| `iokit/` | IOKit：Kernel/（驱动匹配/家族）、IOKitUser/（用户态 IOKit 库）、DriverKit/ |
| `EXTERNAL_HEADERS/` | 跨项目头（mach-o/、architecture/、ptrauth.h） |
| `doc/` | 内核文档（allocators、atomics、startup） |
| `tools/` | lldbmacros、lockstat、trace 等调试工具（**不含 mig 生成器**） |

## 与 Harmonios 的关联
- `runtime/src/mig/`（task/vm/port/host/iokit/clock）→ 逐一对应 `osfmk/mach/{task,vm_map,mach_vm,mach_port,mach_host,clock}.defs` 中的 routine 声明与参数类型；server 侧语义对照 `osfmk/kern/ipc_{mig,tt,host,clock}.c`。
- `runtime` MigRegistry 动态路由 → Mach trap 号见 `osfmk/kern/syscall_sw.c`（表起点 :104，名称表 :236）；MIG 子系统号在各 .defs 的 `subsystem` 声明行。
- NDR 编解码 → `osfmk/mach/ndr.h`（alignment、byte order 规则）+ `osfmk/mach/machine/ndr_def.h`。
- BSD syscall 编号对照 → `bsd/kern/syscalls.master`（格式：`编号 审计事件 类型 { 原型 }`）；libSystem stub 映射看 `libsyscall/wrappers/`。
- Mach error 字符串 → `libsyscall/mach/err_kern.sub`、`err_mach_ipc.sub`。
- 通知中心 / runningboard 涉及的 Mach 通知 → `osfmk/mach/notify.defs`、`mach_notify.defs`（notify port 销毁/端口消亡语义）。
- IOKit 用户态桥 → `iokit/IOKitUser/`；driver 匹配规则 → `iokit/Kernel/`。

## 使用要点
- **搜索**：`grep -n "routine xxx" osfmk/mach/<subsys>.defs` 查 MIG 签名；`grep -n "MACH_TRAP(" syscall_sw.c` 查 trap；syscall 语义直接查 `bsd/kern/<name>.c`。
- **mig 生成器不在树内**：本源码只含 .defs，migcom 需另寻；Harmonios 的 Rust MIG 实现应以 .defs 声明 + osfmk/kern/ipc_mig.c 行为为准。
- **libsyscall/mach/*.defs 是指针文件**：内容仅 `#include <mach/task.defs>`，权威定义在 `osfmk/mach/`。
- **许可证**：APSL 2.0，禁止用于"创建或促成未授权复制 Apple 操作系统"。仅作语义参考阅读，**不要原样拷贝代码/头文件进 Harmonios**（尤其外部头不能 re-export）。
- **版本注意**：xnu-7195 为 macOS 11 时代；对照最新 iOS 行为（如更新的 entitlements、ptrauth 变更）时需留意版本差异，可结合 iOS SDK 头交叉验证。
- 行号级入口：`syscall_sw.c:104`、`syscalls.master:44`（编号 0 nosys 起始）、`osfmk/mach/ndr.h`（NDR 记录头 12 字节布局）。
