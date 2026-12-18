# 2026-12-05 `Packing List` 点击输入延迟定位与优化

## 现象与基线

用户在鸿蒙真机 MRT-AL10（`10.0.0.140:37269`）反馈 `Packing List` 点击列表项要等半秒以上才有反应。在基线包 `runtime-v4`（SHA-256 `9fcd9f9c0188c86cc5e0a923834bc134e0ba511041da9320a3831593d6952b4c`）上抓取单次点击毫秒级时间轴（`artifacts/fps-direct-blit-20261205/v4/single_tap_full.txt`、`tap_touch.txt`、`tap_gesture.txt`），复现出从 **手指抬起 (`type=1`) 到新帧上屏** 耗时 **`1,152–1,303 ms`**。

## 根因分析与真机证据

1. **短点击误等 `0.5s` 长按识别器计时器（+530–564 ms，最大主因）**
   - `native/platform/execution_probe/scene_render.cpp` 在短点击（`Ended` 距 `Began <= 160ms`）期间遍历触摸绑定的所有 `UILongPressGestureRecognizer`，把 `_enoughTimeElapsed` 计时器加入隔离 RunLoop 模式 `"org.harmonios.touch-timer"` 并调用 `CFRunLoopRunInMode(mode, 0.016, false)`。
   - `Packing List` 的 `SwiftUI.List`（`UICollectionView`）行单元挂有 `UILongPressGestureRecognizer`（剩余 `~0.4s`）与 `_UIDragLiftGestureRecognizer`（剩余 `~0.2s`）。由于该隔离模式的 16 ms 超时未按期唤醒，调用实际阻塞至长按识别器的 `mk_timer` 到期（`SamplePC` 捕获主线程阻塞在 `mach_msg2_trap <- __CFRunLoopServiceMachPort <- CFRunLoopRunInMode <- scene_render.cpp:648`），不仅白等 ~500 ms，还把短点击错误推进到长按计时器到期。
   - 同处 `isKindOfClass:` 使用返回 `void*` 的 `callObjects` 而非 `bool (*)(void *, void *, void *)`。
2. **`xpc::receive` 固定 20 ms 轮询而非按最近 `mk_timer` 截止时间唤醒**
   - `runtime/src/darwin/xpc.rs` 阻塞接收循环固定 `wait_timeout(20ms)`，短延迟手势/RunLoop 计时器即使只剩 1–3 ms 也会多睡完 20 ms；`ports.rs` 在 `TimerArm` / `TimerArmLeeway` 武装新计时器时未调用 `process.xpc.notify()`。
3. **空闲态 35 FPS 持续盲绘与点击路径日志拖慢按下唤醒（+45–61 ms）**
   - `native/platform/execution_probe/scene_events.cpp` 的 `SceneEventReceived` 在无输入、无计时器推进、倒计时已归零的空闲态仍每 16 ms 无条件调用 `hm_frame_schedule_arm_settle` + `RefreshEstablishedWindow()`，导致空闲维持 35 FPS 完整图层遍历与 GPU 呈现；触摸按下到来时主线程常正忙于空闲绘制，叠加 `scene_render.cpp` 每次按下输出 12 行祖先视图日志与 `workers.cpp` 每秒 50 次 `Dispatch manager delivery` 日志。
4. **剩余耗时的硬件剖析（`hiperf --offcpu`）**
   - 在 `latency-v1` 上用 `hiperf record -t <rootTid> -d 2 --offcpu -s fp` 剖析整个 850 ms 点击窗口：
     - **77%–81%（~540–650 ms）** 消耗在 Linux/HarmonyOS 内核处理 `mrs xN, tpidrro_el0`（AOT 重写为 `brk #0x4a00|reg`）的 `SIGTRAP` + `rt_sigreturn` 往返（单次 `Packing List` 列表项点击触发约 `83,500–102,000` 次 TLS 陷入；热点集中在 `/usr/lib/dyld` `0x1804c7f20` / `0x1804ce8ec` 与 `UIKitCore` `0x18492234c`）。
     - 原 `RouteBreakpoint` 每次 `SIGTRAP` 都要二次调用 `IsGuestCacheTlsBreakpoint`、两次 `__errno_location()` 并经 `ProbeSignal` 转发，且默认依赖设备端 `harmonios-fast-sigtrap` 文件才启用。

## 代码修复

- **`native/platform/execution_probe/scene_render.cpp`**：
  - 修复 `isKindOfClass:` 调用签名为 `bool (*)(void *, void *, void *)`；
  - 读取每个 `UILongPressGestureRecognizer` 计时器的 `[fireDate timeIntervalSinceNow]`，跳过 `remainingSec > 0.05` 的长按/拖拽识别器，仅对短延迟/已到期按压识别器以 `returnAfterSourceHandled = true` 快速执行；
  - 将按下路径的 12 行祖先视图日志收口至 `#ifdef HM_INPUT_DIAGNOSTICS`。
- **`runtime/src/darwin/xpc.rs`、`runtime/src/darwin/ports.rs`**：
  - `xpc::receive` 根据 `ports.earliest_timer_deadline(port)` 动态计算 `wait_timeout`（钳位在 `[250µs, 20ms]`），`TimerArm` / `TimerArmLeeway` 成功后调用 `process.xpc.notify()`；
  - 补充单测 `blocking_receive_wakes_near_short_timer_deadline`。
- **`native/platform/execution_probe/scene_events.cpp`**：
  - `SceneEventReceived` 仅在 `timerAdvanced`、倒计时活跃（`remaining > 0`）、`sceneNeedsFrame`/`guestSurfaceGeometryChanged`、启动预热（`< 16` 帧）或低频异步兜底（每 20 tick 一次）时刷新；`SceneBeforeWaiting` 仅在倒计时活跃时将 `driverAdvanced` 视为活跃，消除空闲态 35 FPS 盲绘。
- **`native/platform/execution_probe/signal_router.h` / `signal_router.cpp` / `darwin_dispatch.cpp`**：
  - 新增 `TryFastGuestTlsBreakpoint` 并在 `RouteBreakpoint` 入口直接内联处理热态 TLS `brk #0x4a00`（省去二次过滤、`errno` 读写与 `ProbeSignal` 跳转）；
  - 当设备未放置 `harmonios-fast-sigtrap` 文件时默认启用 `native-input` 快速路由（显式写 `0` 仍可关闭）。
- **`native/platform/execution_probe/workers.cpp`**：
  - 对 `Dispatch manager delivery` 日志改为前 8 次与 2 的幂次采样输出，消除每秒 50 条日志风暴。

## 真机与回归验证证据

- **最终验收包**：`artifacts/input-latency-20261205/runtime-v2/runtime-1000041.hsp`（SHA-256：`5473afe9abb7506a1e085fa4376cabd93d1334859ec8c6396cd06545b6c7240e`）。
- **MRT-AL10 实测对比（松手 `type=1` -> 首帧呈现 `Continuous frame`）**：

| 场景 / 版本 | `Isolated touch timer` | `sendEvent(phase=0)` | `sendEvent(phase=3)` | `beforeSources -> Post-tap` | 松手 -> 首帧上屏 | 空闲 GPU 帧率 |
| --- | --- | --- | --- | --- | --- | --- |
| `Packing List` 基线（`runtime-v4`） | `531–564 ms` | 含于长按阻塞 | `156–210 ms` | `366–459 ms` | **`1,152–1,303 ms`** | ~35 FPS（盲绘） |
| `Packing List` `latency-v1` | `0.07 ms` | `143–182 ms` | `167–203 ms` | `280–362 ms` | **`687–709 ms`** | ~35 FPS |
| `Packing List` **`latency-v2`**（9 行热态） | **`0.06 ms`** | **`115–121 ms`** | **`103–145 ms`** | **`220–246 ms`** | **`443–499 ms`**（**-62% ~ -66%**） | **0 FPS** |
| `SwiftUI Toggle` **`latency-v2`** | 正常 | `49.2 ms` | `26.1 ms` | `6 ms` | **`113 ms`** | **0 FPS** |

- **截屏与内存核对**：
  - `artifacts/input-latency-20261205/v2/before.jpeg` -> `after.jpeg`：3 行（`计算的`、`计算`、`计素`）勾选状态全部准确翻转，无误触发长按菜单或拖拽。
  - `artifacts/input-latency-20261205/v2/toggle_before.jpeg` -> `toggle_on.jpeg`：`SwiftUI Toggle` 红切蓝、开关圆润绿色，`getBytes = 0.0ms`、`present = vk_swapchain`。
  - 同 PID 同时加载 `SwiftUI Toggle` + `Packing List` 后 `hidumper --mem`：`GL = 205,999 kB`、`Graph = 57,648 kB`（有界无泄漏）。
- **本地全量回归**：
  - `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib`：**336 passed; 0 failed; 4 ignored**
  - `RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --bin harmonios`：**56 passed; 0 failed; 7 ignored**
  - `RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py`：**scene 0 / 1 / 2 全部 0 像素差异通过**

## 第二阶段突破：真实手指优化 + 零陷入 `x18` 客体 TLS（`546–621 ms` -> **`62–91 ms`**）

### 真实手指复现与剩余根因

1. **真实触屏静止 `TouchMove` 泛洪（+54 ms 且破坏短点击合并）**
   - 在 MRT-AL10 上捕获用户手指实点 `Packing List` 日志（`15:20:45.410..46.031`）：75 ms 按下期间硬件每 16 ms 上报 5 次零位移 `type=2`（`TouchMove`），破坏 `scene_render.cpp` 的 `pending.type == 1` 短点击合并，并额外触发一次 `Delivering touch type=2 phase=1`（白耗 `+54 ms`）。
   - 同时每次 `DispatchPendingTouches` 重复执行 6 次全局 `dlsym(-2, ...)`、每次 `Hooked_systemFontOfSize` 重复执行 3 次 `dlsym(-2, ...)`，且 `DispatchSceneTouches` 在手指按下/移动期每次都递归全树 `FindTextFirstResponder`。
2. **`x18` 平台寄存器零陷入客体 TLS（消除 ~80% 内核 `SIGTRAP` 开销）**
   - 核实三项硬件/ABI 事实：
     - Apple iOS 27 `libhm_ioscache.so` 遵循 Darwin ARM64 ABI 严格保留 `x18`（所有 43,464 处 `tpidrro_el0` 读指令中 `reg=18` 为 0，`dyld`/`libobjc`/`QuartzCore`/`UIKitCore`/`SwiftUICore` 零 `x18` 代码引用）；
     - OpenHarmony LLVM（`aarch64-linux-ohos`）默认保留 `x18`（`libharmonios.so`、`libc++_shared.so` 零编译器生成 `x18` 指令）；
     - MRT-AL10 真机未启用 `x18` ShadowCallStack（历史故障转储 `x18=0xd`），且在 `runtime-v3b` 上对 207 万余次真实 `brk #0x4a00` 陷入做被动一致性审计（覆盖冷启、3 次点击、45 帧 Vulkan 渲染与全部线程），**`x18` 与客体 TSD 失配数为 `0`**。

### 第二阶段代码改动

- **`native/platform/execution_probe/input.cpp`、`session_state.h`**：按会话过滤静止/亚 1pt 抖动（`dx²+dy² < 1.0`）以及拖动中的重复坐标 `type=2` 事件，恢复真实手指短点击合并且不影响滑动。
- **`native/platform/execution_probe/scene_render.cpp`**：按 `g_guestBegin` 线程缓存 `DispatchPendingTouches` 的 6 个 HID/CF `dlsym` 符号与 `Hooked_systemFontOfSize` 的 3 个 CoreText/CF 符号。
- **`native/platform/execution_probe/scene_events.cpp`**：按下/移动期跳过全树 `FindTextFirstResponder`，仅在抬手（`persistentTouch == nullptr`）或已有文本目标时检查，并优先查询 `[window firstResponder]`。
- **`native/platform/execution_probe/internal.h`、`execute.cpp`、`workers.cpp`、`darwin_dispatch.cpp`、`scene.h`、`scene_events.cpp`、`scene_render.cpp`、`scene_guard.cpp`、`scene_runtime.cpp`**：
  - 在主线程、workqueue 线程、动态线程入口与每次 Darwin syscall 返回（`state.regs[18] = GuestTsdBase(proc)`）维护 `x18 = guest_tsd`；
  - 在宿主->客体 ObjC 调用前同步 `x18`，在客体->宿主回调入口以 `GuestX18Guard` 保护 `x18`；
  - `TSDGate4016` 写入补齐至首个 Darwin syscall 路径，避免依赖首次 TLS trap；保留 `TryFastGuestTlsBreakpoint` 兼容旧 `ioscache` 与独立 `dyld`。
- **`tools/converter/src/toolkit/cache_pack.rs`、`device.rs`**：将 `mrs xN, tpidrro_el0` 的 AOT 重写从 `brk #0x4a00|reg` 升级为单周期无陷入 **`mov xN, x18`（`0xaa1203e0 | reg`）**，`device.rs` 审计同时兼容新旧两种编码。
- **`ioscache` HSP 重打包签名**：按 `artifacts/ios27-aot/package.json` 精确校验并替换全部 43,464 处 `tpidrro_el0` 断点为 `mov xN, x18`（`artifacts/ios27-aot/libhm_ioscache.so` 保留未改动以便随时回滚）。

### 第二阶段 MRT-AL10 真机与回归验收证据

- **验证包**：
  - `hmruntime` HSP：`artifacts/input-latency-20261205/runtime-v3b/runtime-1000041.hsp`（SHA-256：`7d49adf19d3bdc59f1be8dc51a3067873fa1ba3a916d5d5b2a0e8d5a60581903`）
  - `ioscache` HSP：`ioscache/build/default/outputs/default/ioscache-default-signed.hsp`（SHA-256：`ba3a198a68d9ab4dfda01f35232c2d78b0c24a33147145a43f1ee898583b234b`）
- **MRT-AL10 实测总览（松手 `type=1` -> 首帧呈现 `Continuous frame`）**：

| 场景 / 版本 | `sendEvent(phase=0)` | `sendEvent(phase=3)` | `beforeSources -> Post-tap` | 松手 -> 首帧上屏 | 动画帧率 |
| --- | --- | --- | --- | --- | --- |
| `Packing List` 基线（`runtime-v4`） | 含 531–564 ms 长按阻塞 | `156–210 ms` | `366–459 ms` | **`1,152–1,303 ms`** | ~41 FPS |
| `Packing List` `latency-v2`（真实手指） | `104 ms`（+54 ms 零位移 Move） | `115 ms` | `257 ms` | **`546 ms`**（按下起 `621 ms`） | ~41 FPS |
| `Packing List` **`runtime-v3b` + `x18 ioscache`**（模拟真实手指静止/抖动点击） | **`12.7–22.5 ms`** | **`21.7–28.8 ms`** | **`19–27 ms`** | **`62–63 ms`**（首击 `91 ms`） | **`50–70 FPS`** |
| `SwiftUI Toggle` **`runtime-v3b` + `x18 ioscache`** | **`16.5 ms`** | **`7.0 ms`** | **`~10 ms`** | **`26 ms`** | **`67–115 FPS`** |

- **截屏与多应用内存验证**：
  - `artifacts/input-latency-20261205/x18/before.jpeg` -> `after.jpeg`：`Packing List` 3 行（含 70 ms 静止移动与 1 px 抖动模拟）勾选全部准确翻转。
  - `artifacts/input-latency-20261205/x18/toggle_clean0.jpeg` -> `toggle_clean1.jpeg`：`SwiftUI Toggle` 红切蓝、绿色开关正常，Vulkan `getBytes = 0.0ms`。
  - 同 PID（`45508`）共存 `SwiftUI Toggle` + `Packing List`：`GL = 209,556 kB`（204.6 MB）有界稳定，`Packing List` 列表滑动 `TouchMove` 正常连续投递（`pl_m0.jpeg` -> `pl_m1.jpeg`）。
- **本地全量回归**：
  - `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib`：**336 passed; 0 failed; 4 ignored**
  - `RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --bin harmonios`：**56 passed; 0 failed; 7 ignored**
  - `RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py`：**scene 0 / 1 / 2 全部 0 像素差异通过**
- **回滚/恢复说明**：若需回退旧 `brk #0x4a00` TLS 模式，可将未改动的 `artifacts/ios27-aot/libhm_ioscache.so` 克隆回 `ioscache/libs/arm64-v8a/libhm_ioscache.so` 重新签名安装，`hmruntime` 仍保留 `TryFastGuestTlsBreakpoint` 全兼容回退路径。
