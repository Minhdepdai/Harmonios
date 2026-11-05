---
name: ref-iohidfamily
description: Apple IOHIDFamily 源码参考。任务涉及 iOS HID 事件（IOHIDEvent）格式与语义、触摸/键盘/加速度等输入事件注入、backboardd/hidd 事件分发时加载，用于把 HarmonyOS 输入转换为 iOS 事件。
---
# IOHIDFamily 源码参考指南

## 概述
`./external_refs/IOHIDFamily` 是 Apple 开源的 IOHIDFamily 完整快照：内核态 HID 事件族 + 用户态 hidd 守护进程 + 测试工具。它定义了 iOS 触摸/键盘/传感器事件的核心二进制格式 `IOHIDEventData` 及其变体结构——这正是 Harmonios 需要伪造/注入的事件语义。注意配套参考 `external_refs/HIDEventGenerator.mm`（WebKit 事件注入器，走 BKS/backboardd 路径），两者互补：前者定义格式，后者示范应用层注入。

## 位置与规模
- 版本线索：`IOHIDFamily/IOHIDFamily-Version.xcconfig` → `IOHIDFAMILY_VERSION = 2.0.0`，copyright 2000–2012，APSL 协议。这是 Apple 最后公开的源码快照（约 10.8/iOS 6 时代）；现代 iOS 字段（如 DigitizerAttribute 扩展）未包含，需与 `external_refs/iOS26-Runtime-Headers` 交叉核对。
- 核心事件文件规模：`IOHIDEventData.h` 1603 行（全部二进制结构 + 字段 get/set 宏），`IOHIDEventTypes.h` 751 行（类型/字段/枚举常量），`IOHIDEvent.h/.cpp` 各约 330/1290 行（事件对象模型与序列化）。

## 目录地图
| 目录 | 内容 | Harmonios 关注度 |
|---|---|---|
| `IOHIDFamily/` | 内核事件族：`IOHIDEvent`、`IOHIDEventSystem`、`IOHIDEventDriver`（HID 报告→事件）、`IOHIDEventService`（`dispatchEvent` 入口）、键盘/指向数字化仪处理 | 最高 |
| `IOHIDSystem/` | 传统 IOKit HIDSystem：键盘映射、IOHIDUserClient、NXEvent 兼容 | 低（旧桌面路径） |
| `hidd/` | hidd 守护进程源码（仅 hidd.c ~50 行：`IOHIDEventSystemCreate` + `IOHIDEventSystemOpen` + CFRunLoop） | 中 |
| `IOHIDEventSystemPlugIns/` | 事件统计插件示例 | 低 |
| `IOHIDLib/` | 用户态 IOKit HID 类（IOHIDDeviceClass 等） | 低 |
| `tools/` | `IOHIDUserDeviceTest.c`（**关键**：用户态构造 HID 设备/事件示例）、`IOHIDEventSystemMonitor.c`（事件监听） | 高 |
| `IOHIDFamily.xcodeproj` | 构建工程 | — |

## 与 Harmonios 的关联
- **事件二进制格式**：`IOHIDFamily/IOHIDEventData.h` 定义所有事件结构。公共头宏 `IOHIDEVENT_BASE`（size/type/options/depth+3 保留字节）；键盘 `IOHIDKeyboardEventData`（usagePage, usage, down）；触摸 `IOHIDDigitizerEventData`（IOHIDAXISEVENT_BASE 的 x/y/z IOFixed，transducerIndex/Type、identity、eventMask、buttonMask、pressure/twist/orientation union）；多指聚合用 children 事件拼成 collection 事件。`IOHIDEvent::appendBytes`（IOHIDEvent.cpp:1160）是序列化实现，children 递归追加；`IOHIDSystemQueueElement`（IOHIDEventData.h:290）是带时间戳/ senderID 的队列元素信封。
- **类型与字段常量**：`IOHIDEventTypes.h`——`IOHIDEventType` 枚举（NULL=0, VendorDefined=1, Button=2, Keyboard=3, …, Digitizer=11, Accelerometer=13 等）；`IOHIDEventFieldBase(type) = type<<16` 编码字段 ID（如 `kIOHIDEventFieldDigitizerX` 起始于 Digitizer 基址）；`kIOHIDDigitizerEventRange/Touch/Position` eventMask 位；`kIOHIDDigitizerTransducerTypeFinger`；`IOHIDEventFieldIsCenterOrigin/IsBuiltIn` 等 options 位。构造触摸序列（down→move→up + collection）应对照 `IOHIDDigitizerEventData` + 这些掩码；坐标是 IOFixed（16.16 定点）。
- **hidd 分发链路**：内核驱动 `IOHIDEventDriver.cpp` 解析 HID 报告→`IOHIDEventService::dispatchEvent`（IOHIDEventService.cpp:2382，所有子路径：键盘 1546、数字化仪 2054/2067/2192、指针 2328 等统一入口）→ 推入 `IOHIDEventSystemQueue` → 用户态 hidd 经 `IOHIDEventSystem`（见 hidd/hidd.c）接收，再经 backboardd 派发给 SpringBoard/前台应用（现代 iOS 部分不在此快照内，见 iOS26-Runtime-Headers 的 BackBoardServices/IOHIDEventSystemPrivate）。Harmonios 注入点选择：要么仿真 `IOHIDUserDeviceTest.c` 的用户态设备路径，要么在 runtime 直接构造 `IOHIDEventData` 二进制。

## 使用要点
- 本快照偏旧：新增字段以 `external_refs/iOS26-Runtime-Headers` 中的 IOKit `IOHIDEventTypes.h` 为准，本目录用于结构布局与语义权威解释。
- 触摸事件三要素缺一不可：`kIOHIDDigitizerEventTouch|Range|Position` eventMask、稳定的 `identity`（finger id）、`kIOHIDTransducerTouch` option；多指必须包一层 Digitizer collection 子事件。
- 键盘事件极简：usagePage 7/8、usage、down 布尔即可；`kIOHIDEventOptionIsRepeat` 放 options。
- `tools/IOHIDUserDeviceTest.c` 和 `tools/IOHIDEventSystemMonitor.c` 是可直接编译验证行为的最小范例，注入代码对照它们调试。
- 坐标单位与方向（IOFixed、center-origin、像素单位 `kIOHIDEventOptionPixelUnits`）必须与目标应用期望一致，错位是注入最常见 bug。
