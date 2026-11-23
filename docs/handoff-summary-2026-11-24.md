# 交接总结（2026-11-24）：SwiftUI Toggle 验收 + 渲染性能

## 1. 系统是什么

Harmonios：在 HarmonyOS 宿主 App（`fun.oboard.hamintosh`）里**原样运行
iOS 的 SwiftUI 应用**（guest）。guest 二进制来自 Apple dyld_shared_cache，
经重定位/重链接成 ELF 在宿主内执行；UIKit/SwiftUI/QuartzCore 都是真
Apple 代码。

一帧的路径（本轮优化的对象）：

```
guest 主线程: 遍历 CALayer 树 → CARenderer(beginFrame/render/endFrame)
              → metal2vulkan 把 Metal 调用翻译成 Vulkan
              → 读回目标纹理(getBytes，14.5MB @1272x2860)
              → 拷进 HarmonyOS graphic buffer → FlushBuffer
```

## 2. 目标

两次冷启动各连续切换 10 次、SwiftUI 内容随状态更新、过渡中轨道圆角/
滑块居中；同签名包复验 Navigation 与双 App（后台计时/网络/输入）。
Liquid Glass 按用户决策做成开关、默认关闭。

## 3. 功能：已全部通过

| 项 | 结果 | 证据 |
| --- | --- | --- |
| 两次冷启 × 10 切换 | **通过** | PID 19576 / 30767，`nativeToggleInputAcceptance` 与 `swiftUIBodyAcceptance` 均 true |
| Navigation push | 通过 | `navigationArrived=1` + 详情页绿色铺满 |
| 双 App 后台计时/HTTP/输入 | 通过 | 145s 双活：A ticks102/HTTP261、B 45/162、后台 31.8s 后切回；10 次交叉点击通过 |
| 轨道圆角 + 滑块渲染 | 通过 | 像素：绿轨 19201px、无蓝色块、无杂色；ON/OFF 正确互切 |
| Liquid Glass | **开关默认关** | Info.plist `UIDesignRequiresCompatibility`，层树中 `_UILiquidLensView` 计数为 0 |

## 4. 性能：做了哪些优化（均已提交）

commit：`c4460ad`（性能+开关）、`1b6e888`（walk）、`c893db7`（文档）

1. **异步 present**：present（memcpy 14.5MB + FlushBuffer）移到专用
   worker 线程，主线程只投递。
2. **异步 getBytes**：渲染与读回拆分（`render_layer_deferred` +
   `readback_texture`），纹理交给 worker 读回，**主线程 getBytes = 0ms**。
3. **空闲整帧跳过**：walk 后无脏区域且已有前帧 → 不 flush/不渲染。
4. **walk 自身跳过**：无 tap/无倒计时/无外部请求时连遍历也跳过。
5. **脏矩形**：只把变化的区域交给 `addUpdateRect`；层**首次出现/消失**
   也标脏（SwiftUI 点击会让层数 16→48）。
6. **过渡帧节奏**：tap 后按更新节奏连续出帧，并在画面稳定后立刻收敛
   （原先固定画满 60 帧）。
7. **facade INFO 日志 gate**：encode 路径上每 draw/每次绑定都写 hilog
   （数百次/帧），默认关闭。
8. **walk 的重复 objc 读取合并**、文本审计读取门控（-25%）。

效果：静止时 **0 渲染 0 遍历、CPU 90%→15%**；主线程 getBytes/present
归零；过渡期 walk 85-138ms→72-87ms。

## 5. 性能：瓶颈在哪（实测归因，单帧 170-392ms）

| 段 | 过渡期耗时 | 是否可控 |
| --- | --- | --- |
| walk（我们的代码） | 45-87ms | 部分（已降 25%，仍随层数线性） |
| CATransaction flush | 30-35ms | 否（CA 要求自己的提交时机） |
| **carender（QuartzCore 内部）** | **50-150ms** | **否** |
| fence（等 GPU） | 11-20ms | 否 |
| getBytes / present | **0 / 0** | 已优化掉 |

`carender` 的拆分实测（99–118ms 单帧）：IMP/selector 解析 **0.8–1.7ms**，
真正进入 Metal→Vulkan 后端 **3–7ms**，我们的 C++ 胶水 ~7ms，合计
**桥接只有 10–15%（约 11–15ms）**；其余 85–90% 是 Apple 代码执行。
按 hiperf 采样归因 Apple 侧：UIKitCore 37%、**QuartzCore 仅 16.5%**、
libobjc 14%、AnimationKit 10%、libswiftCore 9%、swiftObservation 5%。
即 QuartzCore 自身计算只占约 1/6（≈15–20ms/帧），大头是 UIKit 布局/
绘制准备、objc 消息抖动与动画求值。

**30fps 需要 <33ms/帧，当前差 5-12 倍。**

## 6. 已尝试并排除的方案（都有实测数据，避免重复投入）

| 方案 | 结果 |
| --- | --- |
| worker 里做 carender（持 `CATransaction lock`） | ✗ 该锁是全局的，阻塞主线程 CA 调用 → 触摸无法派发（`sceneEventPosted=0`） |
| `renderInContext` 一次光栅化整树（省 encode+readback+flush） | ✗ guest 主线程 `dyld-returned-unexpectedly`（无 CA 事务上下文的裸调用） |
| 跳过 `CATransaction flush` | ✗ 成本原样搬进 `beginFrame`（render 170→1000ms） |
| 分区/分带 getBytes 只读脏区 | ✗ 读回由 per-call 固定开销主导，比全帧单次慢 2.3-3.3 倍 |

## 7. 需要判断的问题

在当前「CARenderer + metal2vulkan + CPU 读回」架构下，`carender` 的
50-150ms 是 QuartzCore 内部成本，本仓库无调参空间；`flush`/`fence` 同理。
三条候选路线：

- **A. 换渲染路径**：自己遍历 CALayer 树，用 Metal/Vulkan 直接绘制
  （绕开 CARenderer 的全树 encode）。理论上能拿到 30fps，工程量数周，
  需要自己实现圆角/阴影/渐变/透明合成/文字位图。
- **B. 降分辨率/减层**：0.5-0.75x 渲染后让合成器拉伸。fill 与读回等比
  下降，但 encode 随层数走的成本未必同比下降，且画质受损。
- **C. 接受现状**：功能已全部验收通过，性能为静止零开销 + 过渡 1-2 帧
  （视觉上是跳变而非动画）。

想请教的点：**在 iOS-on-HarmonyOS 这类移植里，是否有比"自绘 CALayer
树"更省力的方式复用 QuartzCore 的 encode 结果**（例如让 CA 直接渲染到
可被 HarmonyOS 合成器消费的 dma_buf/GraphicBuffer，从而省掉 CPU 读回并
允许 CA 在自己的线程按 60Hz 出帧）？我们已确认 metal2vulkan 里有
`DMA_BUF_EXT` + `IMPORTABLE` 的基础设施，但还没验证过「CARenderer 的
目标纹理直接落到 HarmonyOS 可呈现的 buffer」这条路是否可行。
