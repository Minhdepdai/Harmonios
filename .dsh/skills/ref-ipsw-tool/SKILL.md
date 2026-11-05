---
name: ref-ipsw-tool
description: ipsw（Go）固件分析工具源码参考。任务涉及解包 iPSW/IMG4、解析 dyld_shared_cache、提取 Mach-O 或 entitlements、对照 harmonios inspect 的解析逻辑、研究 iOS 固件格式时加载。
---
# ipsw 工具源码参考指南

## 概述

ipsw（github.com/blacktop/ipsw，MIT 协议）是 Apple 固件逆向的事实标准 CLI 工具集：下载/解包 IPSW 与 OTA，解析 Mach-O 与 dyld 共享缓存，分析 kernelcache，操作 iOS 设备。Harmonios 的 tools/converter（Rust）在 Mach-O、dyld_shared_cache、Img4/固件解包、签名/entitlements 等方面的解析逻辑，应以此仓库 pkg/ 及 blacktop/go-macho 模块为对照实现。

版本：本地检出 commit `2d8cbc0e`（2026-10-27，master，grafted clone）。module `github.com/blacktop/ipsw`，go 1.27。关键依赖：Mach-O 解析在**独立模块** `github.com/blacktop/go-macho v1.1.295`（本仓库未 vendor，需到 GOPATH 或 GitHub 读其源码），另有 go-apfs、go-dwarf、lzfse-cgo、lzss。

## 位置与规模

- 路径：`./external_refs/ipsw/`
- 规模：cmd/ + pkg/ + internal/ 非测试 Go 源码约 21.8 万行
- `cmd/ipsw/cmd/`：cobra CLI 命令定义（每个子命令一个文件）
- `internal/commands/`：各命令的核心实现逻辑（与 cmd 层分离）
- `pkg/`：可复用的解析库（下表）

## 目录地图

| 关注点 | 路径 | 说明 |
|---|---|---|
| dyld_shared_cache 解析 | `pkg/dyld/`（file.go、image.go、types.go、format.go、extract.go、objc.go、swift.go、closure.go、prebuilt.go） | `dyld.Open()` 打开缓存（含 subcache 拆分，openSubCaches），支持 slide、符号、ObjC/Swift 元数据 |
| DSC 提取 Mach-O | `pkg/dyld/extract.go`、`cmd/ipsw/cmd/dyld/dyld_extract.go` | 从缓存按 dylib 名提取独立 Mach-O（含重定基地址） |
| Img4/固件格式 | `pkg/img4/`（img4.go `Parse()`、payload.go、manifest.go、payload_keybags.go、recovery.go、cert.go） | IM4P/IM4M/IM4R 解析、校验、个性化（Personalize） |
| AEA 解密（新版加密 IPSW） | `pkg/aea/`（decrypt.go、aea.go `DecryptFCS()`） | Apple Encrypted Archive：元数据 + FCS 解密，私钥从 PEM DB 查 |
| IPA/.app bundle 与 entitlements | `internal/commands/ent/`、`pkg/bundle/` | entitlements 抽取与交叉引用；bundle 内签名信息 |
| 代码签名类型 | `go-macho/pkg/codesign/types`（外部模块） | entitlements 的 CS blob 解析实际在 go-macho |
| OTA/pbzx/yaa 解包 | `pkg/ota/`（pbzx、yaa、bxdiff50、ridiff、lzraven） | OTA zip 内 payload 解包 |
| Img3（旧固件） | `pkg/img3/` | 旧版固件镜像格式 |
| kernelcache | `pkg/kernelcache/`、`pkg/kernel/` | 解压（含 LZFSE/LZSS）与 KEXT 解析 |
| 符号化 | `pkg/symbols/`、`pkg/signature/` | DSYM/崩溃日志符号化 |
| Mach-O CLI 入口 | `cmd/ipsw/cmd/macho/`（info、dump、disass、decrypt、sign、patch、a2o/o2a） | 底层 `macho.Open()` 在 go-macho |

## 与 Harmonios 的关联

- **harmonios inspect 解析 Mach-O**：不要在本仓库找 Mach-O 解析器——头文件/加载命令/代码签名均在 `github.com/blacktop/go-macho` 模块（ipsw 仅作 CLI 包装）。移植 Rust 时以 go-macho 的 `types`（load commands、LC_*）、`pkg/codesign` 为主；ipsw 侧看 `cmd/ipsw/cmd/macho/macho_info.go`、`internal/commands/macho/` 了解字段取舍。
- **dyld_shared_cache**：`pkg/dyld/file.go` 的 header/mapping 解析、`types.go` 的 dyld_cache_header 布局、`split.go` 的 subcache 处理是 converter 直接对照点；`extract.go` 的提取逻辑对应"从共享缓存拆出 dylib"。
- **Img4/固件流程入口**：CLI `cmd/ipsw/cmd/extract.go` + `internal/commands/extract/` 是解包全流程编排（DMG→APFS→kernelcache/dyld/Img4）；`pkg/img4/img4.go:Parse()` 与 `ValidateImg4Structure()` 是格式校验参照；`pkg/aea` 处理 2023+ 加密固件。
- **entitlements**：`internal/commands/ent/slices.go` 用 go-macho codesign types 从 Mach-O 的 LC_CODE_SIGNATURE 提取 entitlements，是 converter 签名解析的对照。
- 对照建议：同一输入（固件/缓存/Mach-O）同时跑 `ipsw <cmd>` 与 harmonios inspect，diff 输出以定位解析偏差。

## 使用要点

- 可直接 `brew install blacktop/tap/ipsw` 或 `go install github.com/blacktop/ipsw/cmd/ipsw@latest` 安装 CLI，用它生成 ground-truth 输出（如 `ipsw dyld info`、`ipsw macho info`、`ipsw img4 info`）。
- 移植算法到 Rust 时优先读 `pkg/` 下文件：纯 Go、无 cgo 依赖的解析逻辑（dyld、img4、ota）可读性高；涉及 LZFSE/lzss 解压的部分有 cgo 依赖，需找纯 Rust 等价实现。
- Mach-O 级细节必须去 `github.com/blacktop/go-macho`（版本 v1.1.295）源码读取，本仓库只引用不复制。
- 仓库含 `AI_POLICY.md`：允许 AI 辅助，但对外贡献需披露并保持证据可验证——本项目仅作内部参考，不涉及贡献。
