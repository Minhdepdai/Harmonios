---
name: ref-ios26-headers
description: iOS 26 私有框架运行时头文件索引（RuntimeBrowser 生成）。任务涉及查找 iOS 私有/公开 API 的类、协议、方法签名、属性、ivar 布局或框架归属时加载；写 runtime 垫片、核对 ObjC 符号、查框架依赖前先用它定位，再决定是否需对照 dyld_shared_cache 实际 ABI。
---
# iOS26-Runtime-Headers 参考指南

## 概述
- 来源：基于 [nst/RuntimeBrowser](https://github.com/nst/RuntimeBrowser/)（iPhone 版）对 iOS 26 真机运行时 introspection 动态生成，收录的是**运行时实际可见的 Objective-C 元数据**（类、协议、方法、属性、ivar），不是 SDK 头文件。
- 覆盖：iOS 26（首个 iOS 26 版本周期，由真机共享缓存 introspect 而来；本地副本为单 commit `cbf1d4c41 init`）。
- 生成方式：RuntimeBrowser 枚举 dyld 镜像中的 ObjC 段并逐类 dump；文件头标注 `Image: /System/Library/...` 指明符号所属二进制。

## 位置与规模
路径：`external_refs/iOS26-Runtime-Headers/`

- `Frameworks/`：251 个公开框架
- `PrivateFrameworks/`：2401 个私有框架
- `lib/`：40+ 个 dylib（如 `libMobileGestalt.dylib/`，目录名即镜像名）
- `protocols/`：28704 个协议文件（平铺，跨框架去重，如 `AAAbsintheContextProtocol.h`）
- 头文件总数约 21.8 万个；每个框架一个目录，类一文件（如 `BackBoardServices.framework/BKSAnimationFenceHandle.h`）

## 目录地图
| 目录 | 内容 | 典型用途 |
|---|---|---|
| `Frameworks/<F>.framework/` | 公开框架的类头（Foundation 720 个、CoreFoundation 141 个等） | runtime 垫片的公开 API 对齐 |
| `PrivateFrameworks/<F>.framework/` | 私有框架类头（BackBoardServices、SpringBoardServices、RunningBoardServices 等） | 服务 IPC 端点对象、私有符号签名 |
| `protocols/` | 全部 @protocol 定义，含 required/optional 方法 | XPC/代理接口的方法清单 |
| `lib/` | 非框架 dylib 的 ObjC 类（MobileGestalt 等） | lib 级私有符号 |

## 与 Harmonios 的关联
- `runtime/src/services/`：实现 cfprefsd、notification_center、backboard_hid、runningboard、bootstrap、core_animation 垫片时，先在对应框架目录核对服务类的**方法名与参数类型**（如 `CoreFoundation.framework/_CFXPreferences.h`、`PrivateFrameworks/BackBoardServices.framework/`），确保 sel 注册与参数编码一致。
- MIG/XPC 子系统：协议文件给出跨进程接口的方法面（如 `BKSAnimationFenceHandle` 的 `BSXPCCoding` 协议方法），但 **MIG 消息结构体、C 函数原型不在本仓库**——运行时 introspection 只产出 ObjC 元数据；需 C 结构体/函数签名时对照 `ref-darwin-xnu`、dyld 符号表或 ipsw 提取的真实共享缓存。
- `tools/converter`（`analyzer.rs`/`unpacker.rs`）解析符号时：用头文件反查符号**所属框架**（文件头 `Image:` 行）与是否是 ObjC 方法（`-`/`+` 前缀），区分 C 符号与 ObjC 符号。
- 框架层次结构：按目录名判断符号落在公开还是私有框架，辅助决定垫片放在 runtime 公共层还是私有服务层。

## 使用要点
- 搜索：`grep -rn "符号名" external_refs/iOS26-Runtime-Headers/Frameworks external_refs/iOS26-Runtime-Headers/PrivateFrameworks`；找协议用 `protocols/` 目录；限定框架直接进对应目录。
- 注意 1：**与真实 ABI 可能有出入**。方法参数类型是 introspection 最佳推断（常见 `id` 占位、`arg1/arg2` 匿名参数、`unknown property attribute`）；ivar 可见但偏移未知，不要据此计算对象布局——布局以 dyld_shared_cache 的 ObjC 元数据为准。
- 注意 2：无 C 函数原型、无 C 结构体定义、无 enum 常量值；公开 SDK 头里的纯 C API（如 `CFNotificationCenterPostNotification`）需要另找 SDK 头或反汇编核对。
- 注意 3：集合了运行时实际存在的全部类（含内部实现类如 `CFPDCloudSource`、`__NSCFInputStream`），比 SDK 头覆盖广，适合发现私有入口。
