# SwiftUI 三色探针首帧突破：从永久启动页到真实 CARenderer 渲染

日期：2026-11-07。起始基线：`0816cc0`（独立 Bundle ID 与按 guest 隔离的 target 库刚落地）。
本轮提交：`f735b76` → `96db03c`（共 7 个，见文末清单）。
设备：nova 14 Ultra（MRT-AL10 7.0.0.109），`harmonios debug` 为唯一验收入口。

## 目标与边界

让 `com.example.HarmoniosColorRed` 正常显示（不再卡在 AppRunner“正在启动”页），
并顺路完成蓝、黄两色的共存验收。未承诺“极速启动”；未做同屏多实例并发。
App 源码、demo 几何与颜色全程未改。

## 症状与复现

用户侧基线：AOT 校验、dyld、AppCode 均已通过，但 Scene 首帧不出现，
OCR 持续识别到“正在启动”。本轮复现路径：

```sh
harmonios run com.example.HarmoniosColorRed --fast
```

真机现象（`artifacts/debug/color-launch/red/` 为旧证据）：

- `compat-report.json` 停留在旧时间戳，新一轮运行永不写报告；
- 某 FFRT 工作线程以数千次/秒输出 `abort() bypassed pc=0x5d99910a08 lr=0x5d99910a08`，
  其余全部线程睡眠，load average 升至 12+；
- 180 秒诊断超时到达后洪泛仍不停止。

## 突破一：abort 死循环为何杀不掉（机制层）

心路：先怀疑“渲染慢”或“scene 未注入”，但线程普查显示只有**一个**线程在跑
（`OS_FFRT_2_1`，即承载 `runDiagnostics` 的 guest 主线程），其余线程全睡——
这是“主线程被钉死”，不是“大家都在等”。

顺着 `pc=lr` 完全相等这一异常线索读 `native/platform/execution_probe/signal.cpp`：
cache `0x187f78a08`（libsystem_c `abort()`）的 bypass 分支做 `state.pc = state.regs[30]`，
而调用方是尾调用，`lr` 本身就是 abort 地址——返回即重入，两指令构成无限自旋。

更关键的位置缺陷：该分支在 `DispatchDarwinTrap` 的 `guestStopping` 检查**之前**
直接 `return`。180 秒调度器置停止位后，下一次 abort trap 仍走 bypass，
`cancelledByScheduler` 永远置不上，`Execute` 不返回，`runApp` 不结束，
报告不写、启动页不撤。这同时解释了“AppCode 已通过却永远卡住”。

修复（`f735b76`）：

- bypass 分支先查 `guestStopping`，停止位已置则落入正常收尾（可复现地结束运行）；
- 同一断点 bypass 超过 100 次即判必死循环，同样转入终止路径，保证证据落盘；
- bypass 日志限流（前 3 条 + 每万条一条），前两次 abort 记录 x0–x7、宿主帧链与
  guest 字符串候选，作为断言来源的取证通道。

验证：修复后同一场景不再空转，运行以 `dyld-execution-cancelled` 干净结束并写出
报告——被压住的第一层根因随证据浮出水面。

## 突破二：CoreEmoji 断言（第一层根因）

限流后的日志与报告 `message` 里的 guest console 给出第一条断言原文：

```
Assertion failed: (frameworkBundle && "CoreEmoji framework bundle could not be found."),
function createFrameworkBundle_block_invoke, file CEMUtilityFunctions.cpp, line 276.
```

心路：guest 以 `//System/Library/PrivateFrameworks/CoreEmoji.framework` 打开失败
（`err=2`）。先核对 `OpenConfined`：组件级遍历时跳过多余斜杠，双斜杠不是根因；
再核对本地 `artifacts/staged-sysroot`——框架完整存在，是**设备 sysroot 没暂存它**。
（对照此前 Color 探针从未走到过 emoji 解析阶段，所以历史运行无此需求。）

修复（`ebf6284`）：安装器共享暂存清单加入 CoreEmoji 的 Info.plist 与数据文件
（与精选 sysroot 同源同字节）。删除遗留的 `tools/install_guest_hap.py`，
后续一律在 Rust 工具链。

## 突破三：default.metallib 断言（第二层根因）

CoreEmoji 落盘后，运行推进到渲染阶段并暴露第二条断言：

```
Assertion failed: (metallib_url != nil), function MetalContext, file ogl-metal.mm, line 4075.
```

心路：QuartzCore 的 MetalContext 初始化要求 `default.metallib` 的 URL 非空。
AppRunner 本就有一条 `default.metallib exists=` 自检，设备上为缺。
本地两份工件中，`staged-sysroot` 的 10MB `cafebabe`  fat 容器用于 Mac 路径，
`harmonios cache-read` 确认设备 cache 里 `0x187f78a08` 指令上下文后，
选择暂存模拟器原盘 2.7MB `MTLB`（`ReadFileBytes` 对两种容器都能取出 MTLB 负载）。

修复（`ebf6284`，同一提交）：暂存清单加入
`System/Library/Frameworks/QuartzCore.framework/default.metallib`。

## 突破四：宿主侧 sysroot 路径映射（第三层坑）

metallib 上设备后，渲染在 `rendererWithMTLTexture` 内秒速报出新错误：

```
HarmoniosCARenderer: ERROR: library file is empty or missing:
  /System/Library/Frameworks/QuartzCore.framework/default.metallib
```

心路：`DeviceNewDefaultLibrary` 是**宿主直读**，不走 guest VFS；其重映射硬编码到
旧的 launcher 模块暂存目录（`haps/harmonios/files/sysroot`）。独立 guest HAP 的
AppRunner 自 `0816cc0` 时代起把共享 sysroot 暂存到**应用级**目录
（`getApplicationContext().filesDir + /sysroot`），guest 渲染因此在旧路径下读不到。

修复（`c67b193`）：`ReadFileBytes` 先试应用级 sysroot，旧模块路径留作回退。
此坑解释了为何历史上 launcher 内嵌 guest 可渲染、独立 guest 永远无真实 CARenderer 帧。

## 突破五：真实 CARenderer/Metal 渲染全链路打通

路径修复后，同一日志窗内看到完整闭环（`artifacts/debug/red-metallib-run/runtime.log`）：

```
library loaded: ... default.metallib bytes=2710220
real layer rendererWithMTLTexture returned
real specialized function created with 60 constant values
DeviceNewRenderPipeline: vertex attributes=4 layouts=1
real drawIndexedPrimitives primitive=3 indices=18
real layer frame rendered
real layer fence completed
CARenderer red-dominant pixels count: 3293110
PresentInternal: frame presented successfully to OHNativeWindow! w=1272 h=2860
AppRunner: First valid guest frame visible
```

数字与原生参考精确对齐：`3293110` 红像素即 ContentMatrix C 的 iPhone 14 Pro
实测值；SwiftUI 红层分量 `(1, 0.2196, 0.2353)` 与原生 `_SwiftUILayerDelegate` 一致。
中间曾出现一次 150 秒静默，定位为首次 shader 编译冷缓存所致；缓存随运行落盘后，
后续运行编译毫秒级完成，未再复现。

## 突破六：把“卡住没有”变成工具链输出

心路：此前每次判断“还在不在启动页”都靠人肉截图 + OCR，用户明确指出这应是
工具链的职责。三处增强（`a7ff848`、`96db03c`）：

- `debug` 采集后输出 `verdict.json` 与一行结论：`firstFrame`、
  `launchOverlayDismissed`、`lifecycleStage`、红/蓝像素计数等。
  判定依据是 AppRunner 撤遮罩的真实条件（guest 有效帧），不再需要截图 OCR。
- 默认轮询 180s → 240s：guest 自身诊断窗就是 180s，旧默认值与报告落盘时刻赛跑，
  每次 debug 都以“报告过期”误报超时。
- 首帧判定改为颜色无关：SwiftUI `Color.blue` 的 G 分量（122）超过帧诊断里
  蓝像素统计阈值（≤63），蓝色 guest 曾被误判 `firstFrame=false`。

## 三色验收结果

| Guest | firstFrame | launchOverlayDismissed | 有效帧 | 证据目录 |
| --- | --- | --- | --- | --- |
| com.example.HarmoniosColorRed | true | true | 2 帧 × 3,293,110 红像素 | `artifacts/debug/red-final-acceptance/` |
| com.example.HarmoniosColorBlue | true | true | 2 帧全屏内容 | `artifacts/debug/blue-final-acceptance/` |
| com.example.HarmoniosColorYellow | true | true | 2 帧全屏内容 | `artifacts/debug/yellow-final-acceptance/` |

`bm dump -n fun.oboard.hamintosh` 同时列出三个 guest 模块，
独立 Bundle ID 共存（`effd40a` 的目标）成立。验收截图均为全窗口纯色 +
宿主安全区，与原生参照形态一致。

## 提交清单

| 提交 | 内容 |
| --- | --- |
| `f735b76` | fix(runtime): abort 循环遵守调度器停止门 + 100 次预算 + 首次取证 |
| `ebf6284` | fix(installer): 暂存 CoreEmoji 与 QuartzCore default.metallib |
| `c67b193` | fix(renderer): 宿主框架读取优先应用级 sysroot |
| `a7ff848` | feat(toolchain): verdict.json 首帧判定 + 默认轮询 240s |
| `7bfe8a9` | chore(runtime): 开启 METAL2VULKAN_LOG_PIPELINES 诊断（稳定后可摘除） |
| `0a9bce4` | chore(toolchain): 删除遗留 install_guest_hap.py |
| `96db03c` | fix(toolchain): 首帧判定颜色无关 |

## 边界与未验证

- 首帧时延约启动后 25–30 秒（guest 诊断窗自身为 180s 设计），**未达极速启动**；
  冷机 shader 编译曾造成 150 秒级阻塞，缓存落盘后才消失，该时延的结构性优化未做。
- 三色为逐一验收，未做同屏多实例并发。
- `METAL2VULKAN_LOG_PIPELINES` 诊断仍开启，帧日志偏多，稳定后应摘除。
- 本次干预过一台传输僵死的 hdc（26 分钟零进度的 31MB HSP 发送），终止发送并
  重启 hdc 守护进程后重试成功；设备侧无其余改动。
- 触摸、持续内容更新（红→蓝）、文字与后续 SwiftUI 组件仍为独立工作项。
