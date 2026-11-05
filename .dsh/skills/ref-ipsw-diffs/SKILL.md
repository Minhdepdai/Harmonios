---
name: ref-ipsw-diffs
description: iOS 版本间固件差异文档集。任务涉及追踪 iOS 系统框架/entitlement/符号在版本间的变化、排查"某 iOS 版本上应用行为不同"、调研私有框架演进时加载。
---
# ipsw-diffs 参考指南

## 概述

ipsw-diffs 是由 [blacktop/ipsw](https://github.com/blacktop/ipsw) 工具链（`ipsw diff`）自动生成的 iOS/iPadOS/macOS 相邻固件版本差异文档集，上游仓库为 `blacktop/ipsw-diffs`（配套站点 blacktop.github.io/ipsw-diffs），本副本为 MIT License（copyright blacktop, 2024）。Harmonios 用它追踪 iOS 18/26 系统框架的二进制层变化，以调整 runtime 兼容层与 AOT 垫片。

## 位置与规模

- 根目录：`./external_refs/ipsw-diffs/`（README.md 提供全部版本对比的 Quick Nav 索引）。
- 版本对比目录：`iOS/<ver_A>__vs_<ver_B>/`，目录名即 "版本号_Build__vs_版本号_Build"（如 `18_2_22C5125e__vs_18_2_22C5131e`）。iOS/ 下共 120+ 套对比，覆盖 iOS 12.5 → 27.0（含 beta），另有 macOS 对比。
- Harmonios 重点关注的区间：
  - iOS 18.x：`18_5_22F76__vs_26_0_23A5260n`（5791 篇）、`18_3_1_22D72__vs_18_4_22E5200s`（6240 篇）等跨大版本对比；
  - iOS 26.x：`26_3_23D127__vs_26_4_23E5207q`（7358 篇）、`26_5_23F77__vs_27_0_24A5355q`（7363 篇）、`26_0_23A5260u__vs_26_0_23A5276f`（4276 篇）等。
- 每套对比的文档量与变更量成正比：仅 README.md（1 篇，多为同 build 小修订）到 7000+ 篇不等。

## 文档格式

每套对比目录内含：

- `README.md`：汇总索引——对比的 IPSW 文件名、内核版本/build/日期表、kext 增删（Updated/Removed/Added），以及全局的 `__TEXT.__cstring` / `__os_log` 字符串级 diff（可看到新增/删除的 os_log 格式串，如 `"ANE%d: %s: Removed client %s..."`）。
- `Entitlements.md`：按二进制（.app/.xpc/.framework 主程序）列出的 entitlement plist 级 `diff` 块，显示 `com.apple.*` key 或 `MachServices` 数组项的增删。样例：`SharingUIService` 新增 `com.apple.springboard.homeScreenIconStyle`。
- `MACHOS/*.md`：每个变化的 Mach-O 一个文件（如 `MACHOS/AccessibilitySettings.md`），内容是该二进制的 **section 尺寸级 diff**：编译版本号（如 `1773.3.2.0.0 → 1773.3.3.0.0`）加各 `__TEXT.__text`、`__objc_methname`、`__objc_selrefs`、`__swift5_*` 等 section 的大小增删（`0x161834 → 0x161c50`）。注意：**不含逐符号增删列表**，只有 section 粒度；符号级变化需结合 `ref-ios26-headers` 或 `ref-dyld`/`ref-ipsw-tool` 自行解析 dyld_shared_cache。
- `DYLIBS/*.md`：与 MACHOS 同格式的 dylib 级 diff（含系统 .dylib 与 framework dylib）。

## 与 Harmonios 的关联

- 排查"某应用/垫片在 iOS 26.x 上行为不同"时，先用对比目录定位受影响框架的 section 变化（如 `__objc_selrefs` 增长提示新增 ObjC 方法引用），再决定是否需要 dyld_shared_cache 层面的符号核对。
- 追踪私有框架演进（XPC service、daemon、SpringBoard 插件）时，`Entitlements.md` 直接给出 entitlement/MachServices 增删，对应 runtime 的 XPC/launchd 兼容语义（见 `ref-libxpc`、`ref-dyld`）。
- 内核/kext 变化（README.md Kernel 段）可对照 `ref-darwin-xnu` 的 Mach/IOKit 语义调整 runtime syscall/trap 垫片。
- README.md 的 os_log 字符串 diff 可发现新 daemon/新日志路径，提示值得跟进的系统服务。

## 使用要点

1. 先用根 README.md 的 Quick Nav 找到目标版本对比目录名，再 `grep -r` 该目录（`Entitlements.md` / `MACHOS/` / `DYLIBS/`）定位具体框架或 entitlement key。
2. 目录名中的 build 号要与固件 build 精确匹配（beta build 如 `22C5125e` 与正式版 `22C150` 不在同一对比链上，需沿 beta 链逐套查）。
3. 内容粒度限于 section 尺寸与字符串级 diff；判断"某符号是否新增"需结合 `ref-ios26-headers` 头文件索引或 `ref-ipsw-tool` 自行解包固件验证。
4. 数据为上游自动生成、更新滞后于最新 release；涉及 iOS 26 最新 beta 时留意目录日期。
