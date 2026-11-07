# SwiftUI 内容消失：A/B/C 原生对照与 Harmony guest 分歧定位

日期：2026-11-01。稳定代码基线：`cfbc12c`。本轮不把白块、`onAppear`、非零 Mach 端口或 watchdog timeout 当作 SwiftUI 内容验收。

## 方法与边界

使用三个独立的最小 App，同一份源码分别构建物理 iPhone 与 Harmony guest 所需的 arm64 iOS 27 target：

| 测试 | 内容 | 几何 |
| --- | --- | --- |
| A | UIKit scene/window 中的普通红色 `UIView` | 固定 `(0, 0, 320, 480)` point |
| B | 标准 `UIHostingController(rootView: Color.red)`，正常 `addChild` / `addSubview` / `didMove` 包含 | 固定 `(0, 0, 320, 480)` point |
| C | 原生 `@main App / WindowGroup / Color.red` | 保留真实全窗口，不强制改成 A/B 尺寸 |

源码与可复现脚本见 `probes/SwiftUIContentMatrix/`。App 诊断只使用公开 API；没有新增私有调用、swizzle、嵌套 RunLoop 或 cache patch。已有 Harmonios native 探针自身仍会驱动部分生命周期，因此 guest 的回调不能自动视为纯 UIKit 生命周期证明。

未验证的 XPC resume/cache 实验与 `cfbc12c` 隔离，先前 diff 仅保存在 `artifacts/swiftui-content-matrix/isolated-experiments/`。本轮不以其作为任何结果的前提。

主机回归通过：Runtime 189 passed / 1 ignored，Converter 35 passed，帧诊断 2 passed。日志见 `artifacts/swiftui-content-matrix/host-regression/tests.log`。

## iPhone 14 Pro 原生参考

原生参考直接运行在用户的 iPhone 14 Pro（`iPhone15,2`，UDID `00008120-000118802693C01E`，iOS 27.0.1 / 24A446），不使用 iOS Simulator。三个 App 均完成真实 scene/window、连续 24 个 display-link 回调、事务 completion、诊断 JSON、离屏渲染和真机截图。

修正后的机械汇总：`artifacts/swiftui-content-matrix/native/summary.json`，A/B/C 全部通过。原始 App 诊断 JSON 未被修改。

| 指标 | A | B | C |
| --- | ---: | ---: | ---: |
| 内容区域 | 320×480 | 320×480 | 393×852 |
| 真机内容区 red-dominant | 99.585938% | 87.708333% | 89.084507% |
| 真机内容区 pure-red | 99.543403% | 0% | 0% |
| 真机内容区黑色 | 见原始记录 | 11.939236% | 10.646406% |
| 离屏 `CALayer.render(in:)` 红色内容 | 有 | 有 | 有 |
| `swiftUIOnAppear` | 不适用 | 1 | 1 |

这里分别保留 pure red 与 red-dominant，而不是把原生 SwiftUI 颜色误判为无内容：

- A 的 `UIView` layer 为 `(red=1, green=0, blue=0, alpha=1)`。
- B/C 的真实 `_SwiftUILayerDelegate` 子层为约 `(1, 0.25882354, 0.27058825, 1)`；截图像素主色为 RGBA `(255, 66, 70, 255)`。
- B 的 SwiftUI 子层为 `320×421 @ y=59`；C 为 `393×759 @ y=59`。黑色区域主要来自保留的 safe area，未被改成红色来追求覆盖率。
- B 的 `UIHostingController` 的 `parent` 为 `ProbeViewController`，其 view 已挂到真实窗口，标准包含关系成立。

每个变体的证据位于 `artifacts/swiftui-content-matrix/native/runs/{A,B,C}/`：

- `native/diagnostics.json`：生命周期、窗口、包含关系、递归 layer/presentation layer、事务和 display-link 证据；
- `native/{window,content}-{layer,hierarchy}.png`：离屏证据；
- `device-screenshot.png`：物理屏幕证据；
- `color-observations.json` 与 `screenshot-analysis.json`：精确主色、pure-red/red-dominant/black/white/other 分离统计。

**原生结论：** HostingController 不经过 `App/WindowGroup` 也能生成真实 SwiftUI 红色子层；WindowGroup 也成功。原生 B/C 的 `CALayer.render(in:)` 能离屏产生红色内容，所以“必须先取得远程 CA context，SwiftUI 才会生成本地内容”不是成立的前提。该结果不反向证明原生屏幕合成不使用 Render Server，也不证明 Harmony guest 已具备相同能力。

## Harmony guest 对照

按以下顺序逐个显式选择 IPA，避免误跑旧目标：

```sh
harmonios install artifacts/swiftui-content-matrix/native/device-ipa/ContentMatrixA.ipa \
  --device 10.0.0.140:37269 --no-launch
harmonios run-device --device 10.0.0.140:37269 --no-clean \
  --ability HarmoniosSpecifiedAbility --timeout 90 \
  --output artifacts/swiftui-content-matrix/guest/A
```

B/C 同样依次执行。guest 结果与第一个分歧点以实际运行证据为准，不以构建成功代替运行成功。

### 首轮 A 的污染排除

第一次 A 运行在原 App 入口后、scene/window/frame 之前于 `cache+0x59dae8` fault。该地址与已隔离的 XPC resume 实验相同；检查证实复用的 `artifacts/ios27-aot/libhm_ioscache.so` 仍含有先前的 `NOP → BRK` 补丁，尽管工作区源码和 `tools/cache-demand-overrides.json` 已恢复。故这次运行**不是有效 A 对照**，证据单独保存在 `guest/A-contaminated-xpc-resume/`。

已通过逐项校验 ELF 映射和页内容，将 `cache+0x59dae8` 恢复为原始反汇编确认的 `NOP`（`0xd503201f`），并从本地 package/audit 元数据移除该实验记录。恢复报告在 `isolated-experiments/aot-baseline-restoration.json`。随后强制重建并安装签名 HSP，再重新执行 A；没有启用 resume handler，也没有添加新的实验性 cache patch。恢复后的设备 cache SHA-256 为 `d729ed6638bc6af76d590a1c6ce0ef7687b65f83ccb63c3d6625026bcf1d0239`，不同于污染轮的 `cf16af06…`。

### A/B 的共同最早分歧：LC_MAIN 见证未安装

干净 A/B 都执行了 `applicationDidFinishLaunching`，但没有原生随后发生的 `sceneWillConnect`，scene/window/frame 均为 0、signal=0。进一步核对转换器和真实 `_main`，把最早分歧从 scene 提前到了 **转换期入口见证**：

| App | `_main` 首条指令 | 当前转换器是否安装入口 trap | `sceneInjectionEntered` |
| --- | --- | --- | --- |
| A | `0xa9be4ff4`: `stp x20,x19,[sp,#-32]!` | 否 | false |
| B | `0xa9be4ff4`: `stp x20,x19,[sp,#-32]!` | 否 | false |
| C / 既有 SwiftUIHelloWorld | `0xa9bf7bfd`: `stp x29,x30,[sp,#-16]!` | 是 | true（C） |

`tools/converter/src/toolkit/macho.rs:650-660` 只替换 `0xa9bf7bfd`，`native/platform/execution_probe.cpp:578-596` 也只重放这一条序言。A/B 的原代码确实继续执行，但早期 `appCodeExecuted` 未置位，后续 scene 注入门始终关闭。报告末尾的 `appExecuted=true` 是 timeout 时栈回溯得到的晚期 App-frame 见证，不能证明早期入口 trap 曾执行。

因此，**scene 未交付是入口见证缺失的后续症状，不是目前已证明的服务根因**。B 的 HostingController 是在 `SceneDelegate.scene(_:willConnectTo:options:)` 中创建，本轮 guest 尚未执行到该创建点，不能声称“A 的窗口后端成功而 B 的 HostingView 失败”。

证据：`entry-prologues.txt`、`guest/A/device-compat-report.json`、`guest/B/device-compat-report.json` 及各自 `hilog-full.log`。A/B 的可执行文件 SHA-256 分别为 `5cf2574c…` 和 `6e3133ed…`。宿主截图仍显示默认 `SwiftUIHelloWorld` 文案，这是 AppRunner 标签未随 manifest 更新的独立 UI 问题，不能用于目标识别；target manifest 和 ContentMatrix 标记才证明实际目标。

### C：onAppear 后的更新与红色子层未形成

C 的入口见证和 scene 注入成立，具有真实 window，并依次观察到 `UIWindowDidBecomeVisibleNotification` 与 `swiftUIOnAppear`。但最终仍是与旧基线相同的白色块，4 个 `guest-layer-snapshot` 帧均 `redPixels=0`、`bluePixels=0`。

与原生 C 对齐后，有两层直接差异：

1. 原生在 onAppear 前后继续得到 key-window/scene/application activation、`swiftUIRealWindowFoundAfterAppearance`、`diagnosticsStarted`、事务 completion 和 display-link；guest 没有这些后续标记。特别是 onAppear 后排到主队列的 continuation 未出现，说明正常激活/更新调度仍未成立。
2. 原生 `_UIHostingView` 下有一个 `_SwiftUILayerDelegate` 红色子层；guest 报告明确为 `sublayerCount=0`，并持续呈现默认白色层。红色内容不是已生成后在 PNG 提取阶段丢失，而是在更新/布局及红色子层形成之前就已缺失。

C 的目标 SHA-256 为 `c43c8aed4220f6d7a4310c36f17b937d296faedd3d49ed74d75751138aad9d29`，证据在 `guest/C/`。`onAppear` 和白色 `guest-layer-snapshot` 均不作为 SwiftUI 内容成功验收。

## 对照结论与下一步

| 测试 | iPhone 14 Pro 原生 | Harmony guest | 最早已证实分歧 |
| --- | --- | --- | --- |
| A | 完整 scene/window/layout/连续帧，红色通过 | didFinishLaunching 后无 scene，0 frame | `_main` 序言不在唯一入口 trap 白名单，早期见证缺失 |
| B | 标准 HostingController 包含、红色子层、离屏/屏幕红色通过 | 尚未创建 HostingController，0 frame | 与 A 相同的入口见证缺失；尚不能评价 HostingView 渲染 |
| C | WindowGroup、onAppear 后更新、红色子层、离屏/屏幕红色通过 | window/onAppear 和白块，红色子层为 0 | onAppear 后激活/更新与红色子层形成失败 |

**远程 Render Server 尚未被证明是当前第一必要条件。** A/B 尚未走到 CoreAnimation 内容阶段；C 缺少的是红色子层及 onAppear 后更新，而不是一个已存在红色画面的传输端口。原生 B/C 还证明了无 `contents` 的 `_SwiftUILayerDelegate` 子层可以通过公开 `CALayer.render(in:)` 在本地产生红色图像。

下一步应分开处理，不再把 bootstrap/XPC 当作唯一主线：

1. A/B：为第二种真实 `_main` 序言增加严格、可重放的转换/入口见证，并在报告中显式记录 `entryOffset`、原指令和 `entryWitnessInstalled`。先要求入口见证在时间上早于 `applicationDidFinishLaunching`，再检查 `HmProbeUiScene` / `AppStatus` 和 sceneWillConnect；未满足前不扩展 scene/CA 协议。
2. C：独立检查 onAppear 后的主队列 continuation、key/scene activation、布局更新和 `_SwiftUILayerDelegate` 子层形成。红色子层出现后再评价本地提取/Render Server。
3. 本轮交付是分歧点，不是红色首帧承诺。红→蓝、Text/Gallery、触摸和安全区仍未进入验收。

## 后续里程碑：入口、调度与生命周期（2026-11-01）

针对上述分歧完成了下一轮实现与真机验证：

- 转换器、加载 shadow-image 校验和原生重放现在共享 `ENTRY_ORIGINAL_WORD / REPLAY_KIND / WITNESS_INSTALLED / WITNESS_INSTRUCTION` 合约，支持 `0xa9bf7bfd` 与 `0xa9be4ff4` 两种精确序言。`targetImage.entryWitnessInstalled` 是静态转换事实，`dyldBootstrap.entryWitnessExecuted/TrapCount` 只记录真实执行，不再与晚期 `appExecuted` 混淆。原生测试覆盖两种序言的 SP、寄存器顺序、栈字节和未知指令拒绝。
- dispatch-manager 启动门控使用跨线程 `applicationEstablished` 见证；一次 upcall 完成并 park 后清除 pending，新消息到达时重新置位。真实本地消息 copyout/移除也会解除 pending，消除了此前 100,280 / 108,871 / 19,829 次重复投递。相关 runtime 测试同步覆盖新语义。
- scene 探针不再嵌套 `dispatch_main` / `CFRunLoopRunInMode`，不再重复调用 appearance，也不再对已经 visible 的 window 重复 `makeKeyAndVisible`。A 的 `_dispatch_once` 递归锁重入被消除。

真机 A 现已取得 `entryWitnessTrapCount=1`、`sceneWillConnect`、真实 window 和 5 个连续 `guest-layer-snapshot` 帧。其子层颜色分量明确为 `(1,0,0,1)`，因此 UIKit 红色对象已经存在；但当前输出为白色容器加青色内容块，**A 仍未通过颜色或几何验收**。下一步是渲染接入，而不是继续调整 App 的颜色。

C 的 manager 投递已降为 2 次，但 onAppear 后 continuation 和红色子层仍未形成；B 尚待本轮入口修复后的运行。A/B/C 完整验收与红→蓝、Text/Gallery、触摸和安全区目标继续保持 active。

验证：Runtime 189 passed / 1 ignored；Converter 33 + 入口重放 1 + 原生渲染 2 + CLI 3 passed；`git diff --check` 通过。证据位于 `artifacts/swiftui-content-matrix/guest-entry/`、`guest-lifecycle/`、`guest-color/` 和 `guest-manager-*/`。

## 渲染格式里程碑：A 的真实红色 UIView（2026-11-01）

A 的红色子层分量已证明为 `(1,0,0,1)`，但 Quartz 回退快照最初被误当作 top-left BGRA，产生底部青色/蓝色块。新增 `hm_rgba_to_bgra_bottom_up` 在该回退路径上执行严格边界检查、R/B 通道交换和垂直翻转；真实 CARenderer/Metal 路径不做重复转换。原生测试覆盖红色、蓝色、奇数行和非法尺寸。

`guest-convert/A` 真机结果：

- 连续 5 个 `guest-layer-snapshot` 帧均为 `redPixels=153600`、`bluePixels=0`；
- 真机截图显示顶部左侧 320×480 纯红 UIView，下方为白色容器；独立截图分析确认红色边界 `(0,0)–(319,479)`；
- App 自身 `plainRedViewAdded`、scene/window 和子层 `(1,0,0,1)` 与最终 BGRA 像素形成闭环。

这是 A 的真实首帧与连续帧里程碑，不是用测试像素或修改 App 颜色获得的成功。B/C 的 HostingView、红→蓝、Text/Gallery、触摸和安全区仍需继续验收。

## 几何缩放里程碑：point 到 surface pixel（2026-11-01）

A 随后暴露出快照只按 1× 输出、红色区域只有 320×480 pixel 的问题；Demo 源码未改。实际 window 为 `363.428558×817.142883` point，surface 为 `1272×2860` pixel，两个方向均为 3.5×。回退快照现在用 `hm_snapshot_scale` 校验几何，并通过公开 `CGContextScaleCTM` 导出将 point 正确映射到 surface pixel；真实 CARenderer/Metal 路径不做重复缩放。

`guest-scale-export/A` 已取得 1 个有效帧，`redPixels=1881600`（1120×1680），真机截图显示正确的大尺寸红色区域和下方白色容器。连续帧与 B/C 仍需后续运行验证，不能把本轮单帧当作完整 A/B/C 验收。

## 后续里程碑：三色探针首帧与真实 CARenderer 链路（2026-11-07）

红/蓝/黄三个 SwiftUI 纯色 App 以独立 guest HAP 形态完成首帧验收，真实 CARenderer/Metal 渲染全链路（metallib 加载、函数特化、Vulkan 管线、绘制、fence、present）在独立 guest 下打通，红像素计数 `3293110` 与本文 iPhone 原生参照精确一致。阻断链为三层断言（CoreEmoji、default.metallib、宿主 sysroot 路径）加一个不可终止的 abort 自旋；`harmonios debug` 现在直接输出首帧判定。详见 `swiftui-color-first-frame-2026-11-07.md`。
