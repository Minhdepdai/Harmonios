---
name: ref-bergamota
description: Bergamota 工程参考（iOS on Android bring-up）。任务涉及 arm64e→arm64 代码重写、PAC 规避/仿真、dyld 共享缓存重写、XNU 移植、原版 iOS 引导链排障时加载，与 Harmonios 的 AOT/PAC/dyld 路径互为对照。
---
# Bergamota 工程参考指南

## 概述（四组件架构）

Bergamota Project 在小米 Poco F1（`beryllium`，骁龙 845，ARMv8.2 无 PAuth）上引导**未修改的 iOS 18.7.8 (22H352) 用户态**到 SpringBoard。四个组件均以 bergamot 树部位命名：

| 组件 | 角色 | 位置 |
| --- | --- | --- |
| **Bergamota** | macOS SwiftUI 控制平面：构建 boot image、跑 boot/flash 队列、显示内核日志；delta 刷写 userdata | `apps/Bergamota/` |
| **Enxerto** | 裸机 bootloader（"graft"）：ABL 从 boot 分区启动，开 MMU 解压内核、传 device tree，自带 fastboot 与充电屏 | `enxerto/` |
| **Heartwood** | 内核：Apple XNU（xnu-11215.81.4，iOS 18 代）+ 骁龙 845 硬件补丁系列（~219 个 patch） | `xnu/patches-11215/` |
| **Renegade** | patcher：把全部 arm64e Mach-O 与整个 dyld shared cache 重写为无 PAC 形式，构建可刷写 root image | `tools/renegade/` |

引导链：`Qualcomm ABL → Enxerto → Heartwood（XNU + Apple Device Tree + boot-args）→ HFS+ root（userdata）→ dyld → launchd → daemons → backboardd → SpringBoard`。

## 位置与规模

- 仓库根：`external_refs/Bergamota/`（checkout 约 31 MB，不含 git-ignored 的固件/镜像/备份）。
- XNU 补丁系列约 219 个文件、约 7 万行 diff；`xnu/patches/`（旧 xnu-8796，iOS 16 代）与 `xnu/patches-12377/`（iOS 26 前瞻）并存。
- Renegade 主体为 Python（`tools/renegade/*.py` 约 6.7k 行 + shell 驱动），入口 `tools/renegade/renegade`。
- 工程日志 `NOTES.md`（786 行，handoff 格式：最新工作在最上方）、`AGENTS.md`（fork 协作规则）。

## 目录地图

| 路径 | 内容 |
| --- | --- |
| `tools/renegade/pacstrip.py` | **核心重写器**：arm64e→arm64 指令变换，见下节 |
| `tools/renegade/pacstrip_cache.py` | 对整个 dyld shared cache（main + sub-caches）做同样重写；按镜像表做地址→文件偏移翻译；就地重算 CodeDirectory page hashes |
| `tools/renegade/fips_rehmac.py` | 重写后重算 corecrypto FIPS POST HMAC |
| `tools/renegade/fixupcheck.py` | 按 xnu `vm_dyld_pager.c`（fixupPageAuth64/fixupPage64）规则校验 chained fixups 未被重写破坏（只校验，不重写 chains——4:4 重写保证 chain 不动） |
| `tools/renegade/mkroot-full.py` / `root_tweaks18.py` | root image 构建与首启 tweaks（app 注册、PosterBoard 修补、蓝牙、jailbreak 用户态） |
| `tools/renegade/hfsx.py` 等 | 免挂载就地读写 HFS+ sparse image、`hfsroot_owners.py` 离线写 catalog owner（允许非 root 构建） |
| `tools/renegade/dsctools/` | 重写后 cache 的符号化/反汇编/交叉引用工具 |
| `tools/renegade/mkboot-full.sh` | Enxerto boot image 打包（内核 + ADT + boot-args），含默认 CMDLINE |
| `xnu/patches-11215/` | Heartwood 补丁，按编号顺序应用；命名 `NNNN-[sweet|beryllium|ios18|topaz]-主题` |
| `enxerto/` | bootloader C+asm：loader/inflate/UFS/USB-DWC3/fastboot/PMIC/boot UI，含 host test |
| `tools/sweetnet/` | 设备端小工具（`sweetuicache`、`sweetfp.dylib`、`sweetreboot` 等），Xcode 交叉编译 |
| `gpu/` | Adreno 630 研究：freedreno、eagl Mesa payload、metal 实验 |
| `apps/web/` | 浏览器端 Renegade（WASM）与 web flasher |
| `docs/` | 设计笔记，见文末清单 |

## Renegade 的 Mach-O 重写（重点）

**策略：4 字节换 4 字节**——不改任何偏移，branch target、unwind table、function-starts、chained fixup chains 全部无需移动。变换表（`pacstrip.py` docstring，源自 `docs/IOS18_FEASIBILITY.md` §3.1）：

| 原指令 | 重写为 |
| --- | --- |
| `RETAA`/`RETAB` | `RET`（LR 永不被签名：`PACIBSP/PACIASP` 在无 PAuth CPU 上本就是 NOP） |
| `BRAA/BRAB/BRAAZ/BRABZ Xn[,Xm]` | `BR Xn` |
| `BLRAA/BLRAB/BLRAAZ/BLRABZ` | `BLR Xn` |
| `LDRAA/LDRAB Xt,[Xn,#imm]{!}` | `LDR Xt,[Xn,#imm]{!}`（小负偏移用 LDUR） |
| `PACIA/PACIB/PACDA/PACDB(+Z)`、`AUTIA/...(+Z)`、`XPACI/XPACD` | `NOP` |
| `PACGA Xd,Xn,Xm` | `EOR Xd,Xn,Xm,ROR #k`（确定性混合；Xm=SP 时为 `MOV Xd,Xn`） |
| HINT space（`PACIBSP/AUTIBSP/BTI` 等） | 不动（无 PAuth 上即 NOP） |
| `FJCVTZS` | **不重写**（无 1:1 形式），记录位置，由内核 patch 0141 仿真 |

细节：只碰 executable sections（`S_ATTR_PURE/SOME_INSTRUCTIONS`），跳过 `LC_DATA_IN_CODE` 范围；fat 文件每个 arm64/arm64e slice 都处理；`--sign` 用 codesign/ldid ad-hoc 重签（保留 identifier、flags、entitlements）。共享 cache 侧镜像无 `LC_DATA_IN_CODE`，内嵌 jump table 可能被误判为 LDRAA，用 `--whitelist-ldra`（libc++abi、libobjc）控制。CPU subtype 改 arm64（`--subtype`）**不推荐**：会触发 iOS 18 dyld 的 arm64 shared region 路径；改由内核 patch 0131（`sweetarm64e=1`）允许 arm64e 二进制直接执行。重写后 ad-hoc 重签并刷新 FIPS HMAC。

## 与 Harmonios 的关联

- **PAC 处理对照**：Renegade 选择**离线静态重写**（4:4 保布局）+ 内核放开 arm64e 加载；Harmonios 选择**运行时处理**（`native/abi/pac_sign.S`、`pac_probe.S` + AOT 封装）。对照点：① Harmonios AOT 封装器可实现同款 4:4 变换表作为 fallback 路径；② `PACGA→EOR ROR` 与 FJCVTZS 内核仿真（patch 0141）是 ARMv8.2 无 PAuth 平台上的通用解法；③ fixupcheck 的 chained-fixup 校验逻辑可直接移植为 Harmonios AOT 重写器的自检。
- **MIG/服务相关补丁**：`0156-ios18-service-port-no-filter`（mach_port_is_connection_for_service 返回 KERN_NOT_SUPPORTED 导致 XPC 回复"interrupted"的根因）、`0148-0153` launchd 端口/kevent/spawn 采样系列、`0058-sweet-hid-event-services`、`0116-sweet-sandbox-extensions`、`0250-sweet-sandbox-skywalk-privileges`、`0050-sweet-sandbox-policy`。对 Harmonios runtime 的 Mach IPC/XPC 兼容层是直接的问题清单。
- **引导链对照**：Harmonios 不重写 dyld shared cache，但 dyld 引导（dyld→launchd→backboardd→SpringBoard）的排障顺序与 `docs/IOS18_PORT.md` 的 boot log 分析一致；boot-args 开关模式（`sweetarm64e=1`、`launchd_unsecure_cache=1`、`unentitled_ios_sim_launch=1`）是关闭 Apple 安全模型的范本。
- **工具复用**：`fixupcheck.py`、`hfsx.py`、`dsctools/` 与 Harmonios `inspect` 的 Mach-O/dsc 解析逻辑可交叉验证；`tools/remotezip.py`、`mkadt.py` 等脚本值得借鉴。

## docs/ 文档清单

引导/移植：`IOS18_PORT.md`（iOS 18 移植主文档）、`IOS18_FEASIBILITY.md`（含重写变换表 §3.1）、`IOS18_XPCPROXY.md`、`XNU11215_MIGRATION.md`、`XNU12377_MIGRATION.md`、`IOS16_README.md`、`IOS26_FEASIBILITY.md`、`IOS26_PORT.md`、`HANDOFF-2026-10-25.md`、`QEMU_TESTING.md`、`LINUX_KCL.md`。GPU：`GPU_A630_BRINGUP.md`、`GPU_EAGL.md`、`GPU_KERNEL.md`、`GPU_PHASE0_DISCOVERY.md`、`GPU_RESEARCH.md`、`METAL_ADRENO630.md`、`DISPLAY_HW.md`。Wi-Fi/BT：`WIFI_BT_IOS18.md`、`WIFI_BT_PLAN.md`、`WIFI_IOS26.md`、`WIFI_IOS26_PHASE2.md`、`WIFI_KEXT_STUDY.md`、`BT_IOS_TRANSPORT.md`。系统排障：`FIXES_KERNEL_SYSTEM.md`、`CSOPS.md`、`EXTENSION_CACHE.md`、`EXTENSION_POINTS_2.md`、`FORKS_SURVEY.md`、`STATIC_REVIEW.md`、`TOPAZ_MERGE.md`、`TOPAZ_REVIEW.md`、`BERGAMOTA_CHARGE.md`、`BERGAMOTA_FASTBOOT.md`、`BERGAMOTA_METRICS.md`、`REBOOT_MODE.md`、`SSH_OVER_USB.md`、`CI_CACHE.md`。

## 使用要点

- 查 arm64e 重写的**确切语义**先读 `tools/renegade/pacstrip.py` docstring 与 `docs/IOS18_FEASIBILITY.md` §3.1；查内核侧配合读 patch `0131`/`0135`/`0141` 与 `docs/IOS18_PORT.md`。
- 查 XNU 子系统补丁：按编号前缀过滤 `xnu/patches-11215/`（`ios18-*` = 用户态兼容，`beryllium-*` = 硬件驱动，`sweet-*` = 通用移植，`topaz-*` = 合成 surface）。
- `NOTES.md` 顶部是当前 handoff；长篇调查细节在对应 `docs/*.md`；`tools/renegade/README.md` 是 Renegade 命令与 macOS/Linux 双平台矩阵的权威说明。
- 本仓库仅为只读参考：不在其中修改文件、不做 commit；其 AGENTS.md 的协作规则（handoff、备份）不适用于 Harmonios 工作。
