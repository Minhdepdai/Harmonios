# SwiftUI 文字渲染攻坚战（2026-11-08）

目标：让 `swiftui.text` 渲染出 "Hello SwiftUI 鸿蒙"，`swiftui.counter` 渲染出红色状态条、
"Count: 0" 和 "Tap to Increment +1" 按钮，与 iOS Simulator 对照一致。

## 判别基线（已确证）

- 纯色 ✓、形状 ✓（绿圆角矩形一比一）——显示列表与光栅化管线健康。
- Text ✗（白屏）——不是颜色问题（`labelColor` 解析出 0,0,0,1），是字体整条链不出字形。

## 心路历程

### 第一阶段：猜测"字形光栅化坏了"

Text 白屏的第一反应是 CoreGraphics 文字绘制坏了。探针设计：建 96×96 位图上下文，
白底 + `CTLineDraw`，统计深色像素。结果暴露的第一个真问题不是光栅化，而是
**字体对象根本不存在**：`CTFontCreateUIFontForLanguage`(kind 0–3) 与
`CTFontCreateWithName` 全部返回 nil，`CTLineCreateWithAttributedString` 随之返回 nil。
绘制阶段从未被真正执行过。

### 第二阶段：UIFont swizzle 不覆盖 SwiftUI

给 `+[UIFont systemFontOfSize:]`/`systemFontOfSize:weight:` 打 method swizzle 并加调用计数，
**一次都没被调用**。SwiftUI（以及 UIKit 标签）不走 UIFont 类方法，直接调 C 层
`CTFontCreateUIFontForLanguage`。教训：在 ObjC 层拦截系统字体请求是绕路。

### 第三阶段：字体注册探针（round 75–76）

`EnsureFontsInitialized` 已有完整注册流程：
`GSFontInitialize()` → 对 5 个字体文件 `GSFontRegisterURL` →
`CTFontManagerRegisterGraphicsFont` → `CTFontManagerRegisterFontsForURL`。

当时的困惑：`CTFontManagerRegisterGraphicsFont` 报 **code=305**。查
[iOS SDK CTFontManagerErrors.h](https://github.com/xybp888/iOS-SDKs/blob/master/iPhoneOS13.0.sdk/System/Library/Frameworks/CoreText.framework/Headers/CTFontManagerErrors.h)
得知 305 = `kCTFontManagerErrorDuplicatedName`——**注册表里已经有同名字体**。
这反向证明注册机制本身是通的（失败原因是重复，不是格式/权限）。

### 第四阶段：本轮突破（2026-11-08 晚）

设备日志给出四个硬事实：

1. **`GSFontRegisterURL` 对全部 5 个字体文件返回 ok=1**（含 61MB 的 PingFangUI.ttc）。
   GSFont 注册表写入成功。
2. **`GSFontInitialize()` 正常执行**，FontServices 框架 dlopen 成功。
3. **注册之后 `CTFontCreateUIFontForLanguage` 依然返回 nil**——注册不等于
   "系统字体候选"，UIFont 类查询走的候选清单不 Consulting 进程内注册表。
4. **磁盘字体直建可行**：`CreateSystemFontFromDisk` 用 guest 路径
   （`/System/Library/Fonts/Core/SFUI.ttf`）走 CFString→CFURL→CGDataProvider→
   CGFont→CTFont 全链路成功（PingFangUI.ttc 在 `CGFontCreateWithDataProvider`
   失败——TTC 集合需要走 `CTFontManagerCreateFontDescriptorsFromURL`）。

结论：**字体数据、VFS 读取、CGFont 解析都健康；坏的是"系统字体查询"这一层**。
且 SwiftUI 字体请求发生在 Apple 镜像内部，ObjC swizzle 够不着——

### 第五阶段：改打函数序言补丁（进行中）

在 C 层把三个查询函数的序言改成跳桩（`ldr x16,#8; br x16; .quad shim`），
shim 按 size 缓存直接喂磁盘字体：

- `CTFontCreateUIFontForLanguage` —— 系统字体唯一咽喉，UIFont 所有类方法内部都汇到这里
- `CTFontCreateWithName` —— 具名字体查询
- `CTFontCreateWithFontDescriptor` —— 描述符实例化

每个 shim 带调用计数日志：若 SwiftUI 调用它们，文字立刻出现；若计数为 0，
说明请求发生在别处，日志直接告诉我们补丁是冷的。

配套探针（同一次构建下发，避免多一轮 12 分钟部署）：

- `CGDataProviderCopyData` 长度 + magic（验证 provider 读到真字节）
- `CGFontGetNumberOfGlyphs` / `CTFontCopyPostScriptName` / `CTFontGetGlyphsForCharacters`（'A' 与 鸿）
- CTLine 创建分解：attrs/attrString/line 逐级打日志 + CTTypesetter 旁路
- `CTFontManagerCopyAvailableFontFamilyNames` 数量（注册表到底有没有货）
- GSFont 相关符号普查（`_GSFontCreateUIFont`、`_GSFontCopySystemFontDescriptor`…）
- 墨迹指标修正：白底统计"非白像素"（空白=0，有字>0），替换原先有歧义的 darkPixels

### 第六阶段：先排除探针假信号，再验证序言补丁（进行中）

22:28 的运行暴露了一个比字体更基础的观测问题：探针用 `GuestObjcRuntimeSymbol` 解析
CoreText/CoreFoundation 符号，而这个函数只查询 Objective-C 运行时静态表。于是
`family=nil`、`glyphsA=0`、`line=nil` 以及整段 FontCensus 全零都不能解释成字体故障；
同一轮里真正走 guest `dlsym(-2)` 的代码已经读到 SFUI.ttf 的 7,872,452 字节、
PingFangUI.ttc 的 61,473,880 字节和 `ttcf` 文件头，并得到 2954 个 CGFont 字形。
修正方式是把 CT/CF/GSFont 探针全部改成 `dlsym(-2)`，具名查询也从注册表中不存在的
`PingFangSC-Medium` 改为 `SFUIText`。先保证观测可信，再谈修复是否有效。

序言补丁最初全部报 `mprotect EINVAL`，所以此前“已经拦截 C 层”的说法并不成立。
后续逐项实测：16KB/4KB 的 `RWX` 都被拒绝；`RX→RW` 可以写，但 `RW→RX` 返回
`EACCES`；bundle 文件 `O_RDWR`、`/proc/self/mem` 和 memfd 可执行替换也都被拒绝。
这些结果说明设备禁止用上述方式修改已签名代码页，不能继续把序言补丁当主路线。

复查时还排除了一个伪“原函数”方案：在覆盖序言前保存函数地址，并不会保存原始指令；
通过这个地址回调仍会进入 shim，TTC 描述符实例化会递归。最终撤掉序言补丁入口。

部署侧也遇到一次明确的中断：HDC 在 1,117,790,008 字节后不再增长，设备网络仍通，
但 shell 同时失去响应。第一次续传只校验长度，仍因旧会话污染而以 `no signature file`
失败。最后改成全新路径、gzip -1、32MB 分块、逐块长度校验和最终 SHA-256：缓存从
2,499,865,667 字节降到 1,082,174,383 字节，完整安装成功。后续只替换 32MB 运行时，
每轮部署回到几十秒。

### 第七阶段：字体与 CTLine 被证实可用，断点转向 SwiftUI 显示列表（已确证）

撤掉补丁并跳过会触发 trap 风暴的 `CTFontCreateUIFontForLanguage(kind=2/3)` 后，
首帧完成、启动页退出。00:05 的真实探针给出完整证据链：

- `CTFontManagerCopyAvailableFontFamilyNames` 返回 **87** 个字体族，不是空数据库。
- `CTFontCreateUIFontForLanguage` 的 kind 0/1 分别返回 Helvetica/Menlo。
- 具名 CTLine 有 **1 个 run、1 个字形**，宽度 73.4375；从 SFUI.ttf 直建的 CTLine
  也有 1 个 run、1 个字形，宽度 40.875。
- CoreGraphics 探针原先同样误用静态符号表；改走 `dlsym` 后红色 FillRect 真正写入
  BGRA=255,0,0,255。CTLineDraw 分别产生 **122/46 个不透明墨迹像素**。
- 原 `inkPixels=9216/9216` 是把全 0 透明缓冲区误算为深色；现在只统计 `alpha>0`
  且颜色足够深的像素，Typesetter 失败旁路则正确显示 0。

因此“字体查询失败”和“CTLine 无法光栅化”均被排除，当前故障是 **SwiftUI hosting
layer 不产出文字 backing store/显示列表**。恢复注册后的 `setNeedsDisplay` 与
`displayIfNeeded` 能让 hosting layer 生成 CGImage，但目前该图像仍是全白；系统字体
请求仍走 Helvetica，且 UIFont hook 为冷调用。把字体初始化提前到 `UIApplicationMain`
则会打断启动并退回桌面，已撤回，不能作为解决方案。

历史提交 `3718e1b` 曾标记 text PASS，但它同时修改 probe，显式传入磁盘 CTFont；
本次约束不允许改 probe，所以不能直接照搬。下一步必须在运行时解决 SwiftUI 系统字体
到显示列表的转换，或修复其文本 backing store 的生成，而不是继续修字体。

## 环境备忘

- ioscache HSP ≈ 2.5GB，HDC 传输可能超过十分钟；应检查进程网络字节是否持续增长，
  不要把正常慢传输与停滞混为一谈。
- 设备上字体齐全：`/data/app/el2/100/base/fun.oboard.hamintosh/files/sysroot/System/Library/...`
  与 iOS Simulator RuntimeRoot 源文件字节数一致（PingFangUI.ttc 61,473,880；SFUI.ttf 7,872,452）。
- 模拟器对照截图：`artifacts/debug/sim-counter-ref.png`（1206×2622，粉状态条 +
  灰字 "Count: 0" + 蓝按钮）。
