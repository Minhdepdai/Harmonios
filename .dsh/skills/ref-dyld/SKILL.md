---
name: ref-dyld
description: Apple dyld 动态链接器源码参考。任务涉及 Mach-O 加载与链接语义、dyld_shared_cache 格式、bind/rebase/chained fixups、AOT 镜像封装、原版 dyld 引导排障时加载。
---
# dyld 源码参考指南

## 概述

`external_refs/dyld` 是 Apple 开源的动态链接器 dyld 完整源码（dyld4 架构，对应开源 dyld-1200 系列 / macOS 13–14 时代；代码含 ExclaveKit 引用，属于较新快照）。它以 dyld3 的 Mach-O 解析层（`common/MachOFile` → `MachOLoaded` → `MachOAnalyzer`）为基础，运行时改为「每个镜像一个 `dyld4::Loader` 对象」的模型：缓存内镜像用 `PrebuiltLoader`（偏移量即可定位），非缓存镜像用 `JustInTimeLoader`（JIT 解析）。设计文档见 `doc/dyld4.md`。

## 位置与规模

- 根目录：`./external_refs/dyld`（Apple Public Source License 2.0）
- 关键文件行数参考：`common/MachOFile.h` 279 行；`dyld/dyldMain.cpp` 1571 行；`common/DyldSharedCache.cpp` 2858 行；`mach_o/ChainedFixups.cpp` 1340 行。
- 纯 C++17，无第三方依赖，可直接摘逻辑移植到 Rust。

## 目录地图

| 目录/文件 | 内容 | Harmonios 关注点 |
|---|---|---|
| `dyld/dyldMain.cpp` | 入口 `start()`（内核跳入）→ 配置 DyldProcessConfig → 实例化 Loader 图 → 跳转 app entry | 原版 dyld 引导排障时对照启动假设 |
| `dyld/Loader.cpp` / `Loader.h` | Loader 抽象：`applyFixups`、`bind`、`weakBind`（L2733 起）、依赖解析、符号 resolve | bind/rebase/weak-bind 语义的权威实现 |
| `dyld/JustInTimeLoader.cpp` | JIT 加载 Mach-O：映射段、跑 fixup | converter 封装 AOT 镜像时的行为对照 |
| `dyld/PrebuiltLoader*.cpp` | 缓存内预解析加载器（含 PrebuiltLoaderSet 二进制格式） | AOT 镜像格式的设计参照 |
| `dyld/SharedCacheRuntime.cpp` | 运行时挂载/解析共享缓存 | 引导 dyld 时 cache 缺失路径 |
| `common/MachOFile.h/.cpp` | Mach-O 头解析基类：段/命令遍历、平台/版本判定 | `harmonios inspect` 头表解析对照 |
| `common/MachOAnalyzer.cpp` | 依赖树、动态符号表、dsc 符号解析 | inspect 的依赖树/符号表逻辑对照 |
| `common/DyldSharedCache.h/.cpp` | dyld_shared_cache 头与映射解析（含 sub-cache、代码签名对齐） | 共享缓存格式解析对照 `doc/CacheLayout.md` |
| `mach_o/BindOpcodes.cpp` `RebaseOpcodes.cpp` | 传统 bind/rebase 指令集解释器 | converter 重定位语义 |
| `mach_o/ChainedFixups.cpp/.h` | ARM64e chained fixups（fixup-chains 各版本，含 auth/bind/rebase 解码） | **ARM64e 处理必看**，`include/mach-o/fixup-chains.h` 是格式定义 |
| `mach_o/Fixups.h` | Fixup/BindTarget 统一抽象（auth/non-auth bind、rebase） | 理解指针认证的修复语义 |
| `mach_o/ExportsTrie.cpp` | 导出 trie 遍历/查找 | 符号解析 |
| `mach_o/Image.h` | Mach-O「视图」对象：fixup 类型分发（opcode vs chained） | 判断镜像使用哪种 fixup |
| `cache_builder/` | `update_dyld_shared_cache` 等构建器：布局、优化、PatchTable | AOT 打包/布局算法参考；`doc/CacheBuilder.md` |
| `mach_o_writer/` | 各组件写回器（trie、chained fixups、bind 等） | 生成/改写 Mach-O 时参考 |
| `include/mach-o/dyld_cache_format.h` | 共享缓存磁盘格式头 | 缓存解析的字段级定义 |
| `doc/` | `dyld4.md`、`CacheLayout.md`、`CacheBuilder.md`、`PatchTable.md`、`PrebuiltLoaderSet_Policy.md` | 先读文档再读代码 |

## 与 Harmonios 的关联

- **harmonios inspect**：Mach-O 头表/段遍历对照 `common/MachOFile.h`（`forEachSegment`、`forEachDependentDylib`）；依赖树与动态符号表对照 `common/MachOAnalyzer.cpp`；`dyld_shared_cache` 解析对照 `common/DyldSharedCache.cpp` + `doc/CacheLayout.md` + `include/mach-o/dyld_cache_format.h`。
- **ARM64e / chained fixups**：`mach_o/ChainedFixups.cpp`（页起始链遍历、DYLD_CHAINED_PTR 各 arm64e 格式的解码与认证数据提取）+ `mach_o/Fixups.h`（BindTarget 的 authenticated 分支）+ `include/mach-o/fixup-chains.h`（格式规范）。`mach_o/Image.h` 决定镜像走 opcode 还是 chained 路径。
- **AOT 镜像封装 ELF**：参考 `dyld/PrebuiltLoader*` 的预解析思想（段映射 + fixup 结果可快照化）与 `dyld/JustInTimeLoader.cpp` 的加载时假设（哪些字段必须在内存中合法、ASLR slide 如何应用、`Loader::applyFixups` 的写时时机）；`Loader.cpp` 的 `bind`/`weakBind`（约 L2733）定义了导出/弱符号的解析顺序，AOT 镜像必须提前物化等价结果。
- **原版 dyld 引导**：`dyld/dyldMain.cpp` 的 `start()` 流程（KernelArgs → config → run initializers → gotoAppStart）与 `dyld/SharedCacheRuntime.cpp` 的缓存挂载逻辑；引导失败时先核对这些假设，再看 `Loader` 的 fixup 执行。

## 使用要点

1. 先读 `doc/`（尤其 `dyld4.md`、`CacheLayout.md`）建立结构，再定位到目录地图中的具体文件。
2. 解析逻辑以 `mach_o/` 的「视图层」（Image/BindOpcodes/ChainedFixups）为准，`common/` 的 MachOFile 层只做头部级解析。
3. 移植到 Rust 时优先摘 `mach_o/ChainedFixups.cpp`、`BindOpcodes.cpp`、`RebaseOpcodes.cpp`——它们自包含、无系统调用依赖。
4. 这是单一版本快照，格式字段以 `include/mach-o/*.h` 为准；遇到与旧 IPA 不兼容时核对 fixup 版本号。
