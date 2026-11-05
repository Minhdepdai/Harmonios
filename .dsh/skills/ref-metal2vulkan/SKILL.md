---
name: ref-metal2vulkan
description: metal2vulkan（Metal→Vulkan 翻译层，Rust）源码参考。任务涉及 iOS 应用 Metal 渲染兼容、metallib/AIR 格式解析、SPIR-V 生成、HarmonyOS Vulkan 图形路径设计时加载。
---
# metal2vulkan 参考指南

## 概述

metal2vulkan（github.com/steelbrain/metal2vulkan，本 checkout 为 0.2.0 beta）在 Vulkan 上运行 Metal：
读入 **Metal AIR**（metallib / AIR bitcode / LLVM text），为描述好的 Vulkan device 编译出
SPIR-V 与 pipeline layout；`metal2vulkan-runtime` 则在 Vulkan 设备上提供 Metal 形状的 API
（`Device`/`CommandQueue`/encoder/…，方法名即 Metal selector 的 snake_case），底层用 `ash`。
核心承诺：typed refusal（不生成"能跑但算错"的 SPIR-V）、精度差异记录（`PrecisionNote` +
稳定 code）、bounded work（每次翻译 ≤20 s / ≤500 MiB）。库本身不调用任何外部工具
（自带 bitcode reader 与 SPIR-V verifier）；CLI 额外用 `llvm-as`（`.ll` 输入）和 `spirv-val`。
许可：`GPL-2.0-or-later OR LGPL-3.0-or-later` 双许可（见"使用要点"）。

## 位置与规模

- 位置：`external_refs/metal2vulkan/`（Cargo workspace，虚拟 manifest）。
- Rust toolchain 固定 `1.98.1`（即 MSRV，`rust-version = "1.98"`），edition 2021；CI 在
  `ubuntu-26.04` + `macos-26` 上跑 clippy（-D warnings）/nextest/lavapipe 设备测试。
- 规模：全 workspace 约 168 万行 Rust；runtime crate 约 29 万行。三个 published crate 同版本发布，
  `metal2vulkan` 用 `=0.x.y` 精确钉死 `metal2vulkan-air`。
- 关键依赖：`ash 0.38`（runtime 用 `loaded` feature 运行时 `dlopen` Vulkan loader，构建期不链接）、
  `libc`、`sha2`、`serde/serde_json`；translator 与 air crate 除这些外无平台依赖、纯 Rust。

## 目录地图（crate → 用途）

| Crate | 用途 | 备注 |
|---|---|---|
| `crates/metal2vulkan` | translator：Metal 形状 API（device/library/pipeline descriptor/binding plan）→ SPIR-V + pipeline layout + 固定功能状态；feature `cli` 产出 `metal2vulkan` 命令 | 核心在 `src/{memory,lower,structurize,spirv,pipeline,bind}/`；`spv.rs` 由 Khronos grammar JSON 生成，勿手改 |
| `crates/metal2vulkan-air` | AIR 前端：metallib 容器、bitcode reader、typed IR、`AirAbi` metadata、intrinsics、canonicalization；可独立用于"只读 AIR"的工具 | **纯 Rust、无外部工具**，移植性最好 |
| `crates/metal2vulkan-runtime` | Metal API on Vulkan（ash）：对象、command buffer、encoders、texture/heap/pipeline/event、hazard 追踪、shader cache | 只经 translator 的 public API；需 Vulkan 1.2 + `timelineSemaphore` |
| `crates/metal2vulkan-validation` | 未发布。authored case 在 Metal 与 Vulkan 上跑并比对；corpus 索引与 audit | 含 `profiles/` 示例 JSON |
| `crates/metal2vulkan-conformance` | 未发布。Metal conformance suite 逐字段对比 | — |
| `crates/metal2vulkan-devtools` | 未发布。测试共用的外部工具 runner 与 fixture assembler | — |

文档索引：`docs/ARCHITECTURE.md`（翻译管线与模块归属，最该先读）、`docs/API.md`、
`docs/HOWTO.md`（集成/缓存/隔离）、`docs/RUNTIME-PORTING.md`（Metal 调用→runtime 逐项对照表）、
`docs/FAST-PATHS.md`（精度换速度账本）、`docs/METAL-COVERAGE.md`、`docs/REFUSALS.md`（均生成）、
`docs/VALIDATION.md`、`crates/metal2vulkan-runtime/README.md`。CLI 要点：
`metal2vulkan <in.metallib|air|ll> <out.spv> --profile device.json [--function … --emit-meta …]`，
成功打 `PASS`，失败打 `FALLBACK (<why>)` 退出码 2 并留 repro bundle。

## 与 Harmonios 的关联

- **Metal 渲染兼容的可行路径评估**：这是外部 refs 中最接近"iOS Metal 工作负载搬到 HarmonyOS
  Vulkan"的完整实现，分两层可分别借鉴。(1) 离线层：HarmonyOS 图形栈（ArkGraphics）底层是
  Vulkan，理论上可在构建/安装期把 guest 的 metallib 经 translator 编成 SPIR-V 缓存，运行时只做
  Vulkan 呈现；translator 无 Vulkan 上下文依赖、纯 Rust，适合交叉编译到 `aarch64-linux-ohos`。
  (2) 在线层：runtime crate 提供整套 Metal API 语义（含 Apple SPI 如 `gpuAddress`、indirect
  command buffer、argument buffer），但约 29 万行、API 尚未冻结（unstable），整体采用代价高。
- **AIR 解析对 `harmonios inspect` 的价值**：`metal2vulkan-air` 的 `container` 模块精确实现了
  metallib 容器格式——按前 4 字节区分 `MTLB`、universal metallib（`0xCBFEBABE`，AIR slice 的
  CPU type 为 `0x01000017`）、`.air` wrapper（`0x0B17C0DE`）、raw bitcode（`BC C0 DE`）；
  function table 枚举、tag 校验、逐函数 SHA-256 `HASH` 验证。可直接作为 inspect 输出
  metallib 函数清单/元数据的算法范本（或考虑引用该 crate）。
- **runtime crate 移植到 HarmonyOS 的障碍**：(a) 需要目标设备 Vulkan ≥1.2 且支持
  `timelineSemaphore`（ArkGraphics 版本需核实）；(b) `ash` 的 `loaded` 用 `libloading` 按
  Linux 惯例 `dlopen("libvulkan.so.1")`，HarmonyOS 上库名/loader 路径不同，需改走
  "consumer 提供 `vkGetInstanceProcAddr`"的 adoption 路径或 patch loader 名；(c) `host_memory`/
  `dma_buf`（`VK_EXT_external_memory_host`、dma-buf）整块是 `cfg(target_os = "linux")`，
  OHOS 上 typed refuse 或需重写；(d) shader cache 默认写平台 per-user cache 目录，需改路径策略；
  (e) 非 device 测试均假定桌面 Linux/macOS，无 OHOS CI。注意：以上移植障碍基于源码静态勘察，
  未经实际编译验证。

## 使用要点

- **许可证（三重许可，copyleft，集成前必读）**：`GPL-2.0-or-later OR LGPL-3.0-or-later` 二选一。
  选 GPL：衍生作品与整程序须同许可开源，对 Harmonios 这种 AOT 兼容层/运行时基本不可接受。
  选 LGPL-3.0：允许专有程序动态链接，但要求用户可替换该库（tivoization 条款）——在封闭式
  HarmonyOS 设备分发且链接进主二进制/进程的场景下很难满足。务实结论：**不要把它链接进
  Harmonios 运行时或随应用分发**；安全用法是仓库外独立工具（如离线 SPIR-V 编译器、inspect
  的辅助 CLI 以独立进程+管道交互），或仅作格式/算法参考自行实现（注意 clean-room 边界，
  避免逐行翻译导致的衍生作品认定）。商用需联系作者（Anees Iqbal）另谈许可。
- 勘察/引用代码时遵守其 `AGENTS.md`：不做 name-keyed 特判、claim 与 evidence 匹配
  （"verified" 只用于亲自跑过的命令）、不改生成文件（`spv.rs`、REFUSALS/METAL-COVERAGE 文档）。
- Harmonios 侧当前只需只读参考（external_refs 为只读外部资料），不要在该目录内做实验性改动；
  需要跑 CLI 时用 `cargo run -p metal2vulkan --features cli -- …`，并注意它不在 crates.io
  （按 git rev 依赖）。
