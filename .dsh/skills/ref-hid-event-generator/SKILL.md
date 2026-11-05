---
name: ref-hid-event-generator
description: HIDEventGenerator.mm 触摸事件注入范本。任务涉及向 iOS 应用注入触摸/手势、实现 HarmonyOS 触屏到 IOHIDEvent 的转换、调试输入路径时加载。
---
# HIDEventGenerator.mm 参考指南

## 概述
- **出处**：Apple/WebKit 官方测试框架源码（WebKit `Tools/TestRunner/HIDEventGenerator.mm`），文件头版权 "Copyright (C) 2015-2024 Apple Inc."，BSD 许可证。非社区逆向代码，可直接作为权威实现范本。
- **依赖私有 API**：
  - IOKit HID 私有 API（经 `<pal/spi/cocoa/IOKitSPI.h>` 间接引入）：`IOHIDEventSystemClientCreate`、`IOHIDEventCreateDigitizerEvent`、`IOHIDEventCreateDigitizerFingerEvent`、`IOHIDEventCreateDigitizerStylusEventWithPolarOrientation`、`IOHIDEventCreateKeyboardEvent`、`IOHIDEventCreateVendorDefinedEvent`、`IOHIDEventAppendEvent`、`IOHIDEventSetIntegerValue/SetFloatValue`、`IOHIDEventGetType/GetIntegerValue`。
  - BackBoardServices（软链接）：`BKSHIDEventSetDigitizerInfo`、`BKSHIDEventGetDigitizerAttributes`（含 `activeModifiers`，iOS 16 起需要）。
  - UIKit 私有 SPI：`UIApplication._enqueueHIDEvent:`、`UIWindow._contextId`、`UITouchPhase` 枚举。
- **能力清单**：最多 5 指触摸（`HIDMaxTouchCount`，identifier 固定序列 `{2,3,4,5,1}`）；键盘按键（含 modifier 组合、完整 HID usage 映射表，见 :911-1099）；手写笔（方位角/高度角/压力，压力域 `[0,500]`，见 :744-816）；自定义事件流（JSON 字典插值回放，见 :1134-1270）；完成回调 marker 事件机制。pinch 是空壳（:884-890）， pinch/rotate 需自行用多指 `moveToPoints` 实现。拖拽 = `touchDown` + `moveToPoints`（60Hz 插值，simpleCurve 曲线）+ `liftUp`。

## 位置与规模
- `external_refs/HIDEventGenerator.mm`，1272 行 / 约 49 KB，Objective-C++（`.mm`），含 WTF 容器（`RetainPtr`/`Vector`/`NeverDestroyed`）与 `std::numbers`/`std::lerp`（需 C++20）。

## 注入调用链
1. **公开入口**（:613-882）：`touchDown:` / `liftUp:` / `moveToPoints:duration:` / `stylusDownAtPoint:` / `keyPress:` / `sendEventStream:` 等，维护 `_activePoints[5]` 状态数组。
2. **事件构造**（:428-531 `_createIOHIDEventType:`）：顶层 `IOHIDEventCreateDigitizerEvent`（transducerType=Hand，`kIOHIDEventFieldDigitizerIsDisplayIntegrated=1`），事件 mask 由 HandEventType 决定（Touch/Position/Attribute/Identity）；每指追加子事件 `IOHIDEventCreateDigitizerFingerEvent`（或手写笔的 polar 变体），用 `IOHIDEventSetFloatValue` 设 MajorRadius/MinorRadius/QualityRadiiAccuracy，再 `IOHIDEventAppendEvent` 挂到顶层事件。键盘走 `IOHIDEventCreateKeyboardEvent`（:257-268）。注意：全部经公共构造器 API，**不手工填充 IOHIDEventData 内存布局**。
3. **投递**（:533-559 `_sendHIDEvent:`）：懒创建 `IOHIDEventSystemClientRef`（但本路径实际未直接用它投递）；`dispatch_async` 到主队列后：取 `keyWindow._contextId` → `BKSHIDEventSetDigitizerInfo(event, contextID, …)` 绑定 contextID → 设置 `activeModifiers` → **`[UIApplication _enqueueHIDEvent:event]`** 注入 UIKit。
4. **完成同步**（:561-584, :892-904）：`IOHIDEventCreateVendorDefinedEvent` marker 事件携带 callbackID，回环触发 `markerEventReceived:` 执行 block。
5. **事件流回放**（:1134-1270）：`expandEvents:` 按 timestep 展开插值 → 独立 NSThread 按 `timeOffset` 睡眠调度 → 主队列 `dispatchEventWithInfo:`。

## 与 Harmonios 的关联
- **复用分层**：Harmonios 的 Rust runtime 应复刻第 2 步——在 Rust 中构造等价的 `IOHIDEventRef`（或等价序列化结构），事件字段语义（mask 规则、transducer 类型、isDisplayIntegrated、半径/压力字段）以此文件为准；第 3 步的原生投递（contextID + `_enqueueHIDEvent:` 或 `IOHIDEventSystemClient`）由 ObjC shim 层完成。
- **HarmonOS 触屏 → iOS 映射要点**：HarmonyOS 触摸点坐标/压力/事件相位（down/move/up）映射到 `_activePoints` 状态机（`:586-611` 的 touched/moved/chordChanged/lifted 四态推导是关键范本）；move 事件 60Hz（`fingerMoveInterval=0.016`）、抬指延迟 0.05s、多击间隔 0.15s、长按 2.0s 等时序常量在 :137-146。
- **符号可用性检查**：`UIApplication._enqueueHIDEvent:` 与 `UIWindow._contextId` 是 UIKit 私有符号，Harmonios 需 dlsym 或头文件声明兜底；`BKSHIDEventSetDigitizerInfo` 需软链接（SoftLinking 模式）或运行时解析；`BKSHIDEventDigitizerAttributes.instancesRespondToSelector(@selector(setActiveModifiers:))` 的探测写法（:546-554）是符号版本检查的直接范本。`IOHIDEventSystemClientCreate` 本文件创建了 client 但测试路径未用其投递——Harmonios 若无法走 UIKit SPI，可回退用 `IOHIDEventSystemClientDispatchEvent`（见 ref-iohidfamily）。

## 使用要点
- **编译/链接**：需 WebKit 源码上下文（`config.h`、WTF、PAL 头）；移植到 Harmonios 时替换 `RetainPtr`/`Vector`/`NeverDestroyed` 为标准库等价物，WTF 的 SoftLinking 宏可用 `dlopen`/`dlsym` 替代。
- **ARC/MRC**：ARC + `adoptCF`/`leakRef` CF 桥接内存管理。
- **32/64 位**：纯 64 位代码（依赖 C++20、mach_absolute_time、dispatch block 捕获），无 32 位兼容负担。
- **与 ref-iohidfamily 的互补关系**：ref-iohidfamily 描述 IOHIDFamily 内核侧事件数据布局与系统客户端 API（`IOHIDEventSystemClientDispatchEvent` 等底层投递）；本文件是**应用侧构造与注入**范本——前者回答"事件在系统里长什么样、怎么进系统"，本文件回答"应用怎么造一个合法触摸事件并送进 UIKit 事件队列"。调试输入路径时两者配合：用 ref-iohidfamily 校验结构合法性，用本文件校验 mask/字段/时序语义。
