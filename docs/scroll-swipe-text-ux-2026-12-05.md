# 2026-12-05 垂直滚动崩溃修复、右滑删除与完整输入框光标/操作菜单实现

## 一、问题复现与根因定位

用户在鸿蒙真机 MRT-AL10（`10.0.0.140:37269`）反馈：
1. 点击 `Packing List` 输入框偶发失效（`AppRunner: onTouch: ... handled=0`）；
2. 需要验证垂直上下滚动、从右向左滑动删除（`.onDelete`）；
3. 需要补齐长按输入框移动光标、点击输入框弹出 `拷贝 / 剪切 / 粘贴 / 全选` 悬浮操作栏。

通过拉取真机崩溃现场日志（`PID 3316`）与反汇编 iOS 27 共享缓存，依次定位并解决 4 个独立根因：

1. **缺失 Darwin BSD 系统调用 #499（`SYS_work_interval_ctl`）导致垂直滚动即崩**：
   - 滚动 `UIScrollView` 时 `UIKit`/`QuartzCore` 调用 `__work_interval_ctl(op=4 /*CREATE2*/, 0, params, 16)`，此前 `runtime/src/darwin.rs` 无 499 分支直接返回 `ENOSYS`，抛出 `NSInternalInconsistencyException: Failed to create work interval` 杀掉客体，进而导致后续所有输入框点击均返回 `handled=0`。
2. **滚动减速阶段 `kevent_id` 拒绝 `EVFILT_SIGNAL`（`-6`）**：
   - 修复 #499 后，真机复测滚动减速阶段在 `libdispatch`（`cache+0x2eb13830`）触发 `brk #1`（`BUG IN CLIENT OF LIBDISPATCH: Unexpected error from kevent`，`errno=45 ENOTSUP`），原因是 `runtime/src/darwin/kevent.rs` 未接收 `EVFILT_SIGNAL (-6)` 源注册。
3. **匿名 VM 区域表 64 槽位上限与零面积叶图层中断呈现**：
   - 当 `Packing List` 记录增至 13 条（`tracked=120` 层）时，客体 `mmap`/`mach_vm_allocate` 超过 `native/platform/cache_image.cpp` 中固定的 `std::array<Anonymous, 64> anonymousRegions`，导致 `QuartzCore` 申请 1.2 MB `CA::Render` 节点池返回 `KERN_NO_SPACE`，首帧在 `0x44463f4` 空指针崩溃；
   - 列表更新或滚动条淡入期间存在 `bounds.width <= 0 || bounds.height <= 0` 的零面积叶图层，`scene_refresh.cpp` 的 `RasterizeBackingStore` 将其当成失败返回 `false`，导致整帧被反复跳过（`scenePaintFailures = 479`）。
4. **输入框焦点回退缺陷与缺失光标/选区/操作菜单**：
   - `scene_events.cpp:159` 原为 `else if (!winFirst)`，当 `[window firstResponder]` 返回非空非文本对象（如 `UIWindow`）时跳过 `FindTextFirstResponder`；
   - 原 `hostText` 路径跳过 `sendEvent:` 以规避缺失的 iOS `KeyboardArbiter` XPC，但也导致无可见蓝色光标、无法长按拖移光标、无法在文本中间插入、无复制/剪切/粘贴/全选菜单。

## 二、代码修改清单

- **`runtime/src/darwin.rs`**：
  - 新增无锁固定槽位 `WorkIntervals`（64 槽位，信号路径零分配/零锁）并实现 BSD 系统调用 #499 `SYS_work_interval_ctl`（完整支持 `CREATE(1)`、`DESTROY(2)`、`NOTIFY(3)`、`CREATE2(4)`（带 `WORK_INTERVAL_FLAG_JOINABLE` 时通过 `self.ports.construct_send()` 分配真实 Mach send right）、`JOIN(5)`、`GET_FLAGS(6)`、`INSTANCE_CREATE(7)`、`INSTANCE_UPDATE(8)`、`GET_FLAGS_FROM_PORT(9)`），新增单测 `work_interval_ctl_creates_queries_and_destroys_intervals`。
- **`runtime/src/darwin/kevent.rs`**：
  - `UserNote::from_bytes` 与 `apply_event` 接入 `EVFILT_SIGNAL (-6)` 控制注册与删除回执，新增单测 `workloop_accepts_signal_source_registration_and_removal`。
- **`native/platform/cache_image.cpp`**：
  - `HmCacheMemory::anonymousRegions` 容量由 `64` 扩充至 `512` 槽位。
- **`native/platform/execution_probe/scene_refresh.cpp`**：
  - `RasterizeBackingStore` 对零面积叶图层（`bounds.size.width <= 0 || bounds.size.height <= 0`）直接返回 `true`，并为真正的失败路径增加限频诊断日志。
- **`native/platform/execution_probe/text_editing.h` / `text_editing.cpp`（新增）、`hmruntime/src/main/cpp/CMakeLists.txt`、`session_state.h`、`input.cpp`、`scene_render.cpp`、`scene_events.cpp`**：
  - 修复 `scene_events.cpp` `else if (!winFirst)` 焦点回退缺陷；
  - `scene_render.cpp` 在 `DispatchPendingTouches` 中合批队列中连续积压的 `TouchMove`（保留最新坐标），消除高刷拖动队列延迟；
  - 新增统一客体文本编辑控制器 `text_editing.cpp`：
    - **点击聚焦与蓝线光标**：按 `UITextInput`（回退 `textRectForBounds:` + `sizeWithAttributes:` + `rangeOfComposedCharacterSequenceAtIndex:`）精确定位点击字符偏移并渲染原生 iOS 蓝色光标与选区高亮；
    - **长按移动光标**：在 `input.cpp` 对聚焦输入框长按 `>= 280 ms` 透传唤醒事件，`text_editing.cpp` 支持长按 `>= 280 ms` 或聚焦后水平拖动进入光标拖移模式（显示加粗光标与顶部圆点把手），松手后直接在目标字符位置插入或按完整字形簇退格；
    - **点击已聚焦输入框弹出悬浮操作栏**：渲染不透明圆角深色描边卡片（按选区/文本/剪贴板状态动态展示 `全选 / 拷贝 / 剪切 / 粘贴`），在 `DispatchPendingTouches` 命中菜单时直接拦截而不失焦，并通过 `dlopen("libpasteboard.so")` + `libudmf.so`（`OH_Pasteboard_SetData` / `OH_Pasteboard_GetData` + 进程内缓存回退 + 同步客体 `UIPasteboard.generalPasteboard`）打通 HarmonyOS 系统剪贴板。
- **`probes/TaskLists/ListStore.swift`、`probes/TaskLists/TaskLists.swift`**：
  - 为 `Packing List`（SwiftUI `ForEach` + `.onDelete`）与 `Grocery List`（UIKit `tableView(_:commit:forRowAt:)`）补充行删除能力以便端到端真机验证右向左滑动删除。

## 三、真机验收证据（MRT-AL10 `10.0.0.140:37269`）

测试包：
- 运行时 HSP：`artifacts/input-latency-20261205/runtime-v7/runtime-1000041.hsp`（SHA-256 `30e59158a3eca2e5b184678024c54bab3fe426418bf26a09628392a3d6a03f88`）
- 客体模块：`guest_packing_list_1bc4f62d`（`org.harmonios.tasklist.swiftui`，含 `.onDelete`）

全部真机截图与日志确认通过（最终态 `running=true`、`scenePaints=156`、`scenePaintFailures=0`、`terminalSignal=0`）：
1. **垂直上下滚动**：13 条溢出列表向上滚动与向下回滚均流畅无崩溃，右侧出现原生 iOS 滚动条，渲染耗时 `5.2–11.2 ms`（`~60 FPS`）。
2. **从右向左滑动删除**：右向左半滑行 2（`"计算"`）滑出原生红色 `Delete` 按钮，点击 `Delete` 成功删除该行且后续列表平滑上移补位。
3. **输入框聚焦 + 蓝线光标 + 长按拖动光标中间插入**：
   - 点击 `"New item"` 正常聚焦、显示蓝色光标并弹出鸿蒙系统键盘；
   - 键入 `"hello"` 后长按拖动将光标移至 `"hell|o"`（`textCursorDrag end cursor=4`），键入 `x` 成功在中间插入成为 `"hellxo"`。
4. **点击已聚焦输入框弹出操作菜单与剪贴板闭环**：
   - 弹出不透明圆角菜单 `[ 全选 | 拷贝 | 粘贴 ]`；
   - 点击 `全选`（`textAction=SelectAll len=6`）呈现蓝色选区高亮，菜单切换为 `[ 剪切 | 拷贝 | 粘贴 ]`；
   - 点击 `剪切`（`clipboard write system pasteboard len=6 rc=0`，`textAction=Cut range=[0,6)`）清空输入框、禁用 `Add`，同时鸿蒙系统键盘剪贴板栏实时出现 `📋 hellxo`；
   - 再次点击空输入框弹出 `[ 粘贴 ]`，点击 `粘贴`（`textAction=Paste bytes=6 cursor=6`）完整恢复 `"hellxo|"` 并重新启用 `Add`。

## 四、本地全量回归结果

- `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib`：**342 passed, 0 failed, 4 ignored**
- `RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --bin harmonios`：**56 passed, 0 failed, 7 ignored**
- `RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py`：**all render checks passed**（scenes 0/1/2 均 0 像素差异）。

---

## 五、续接修复：末端回弹、右滑删除恢复、后台清理重开卡 `"Preparing guest"` 与连续滑动中途卡死（`runtime-v8` .. `runtime-v14`）

### 1. 复现与根因定位

在 `runtime-v7` 后，用户在 MRT-AL10 真机从主界面点 `Open` 陆续反馈 3 个问题：
1. **滑动无法末端回弹且从右向左滑动无法删除**：
   - `runtime-v7` 在 `scene_render.cpp` 中加入的 `while (hm_touch_queue_front == 2) PopGuestTouch` 连续 `TouchMove` 合批破坏了 UIKit 手势速度采样与 `UISwipeActionController` 识别；同时设备上残留了一份不含 `.onDelete` 的旧模块 `guest_packing_list_4ef9781d`（已通过 `bm uninstall` 移除，仅保留 `guest_packing_list_1bc4f62d`）。
   - **关键根因（仅在从启动器点 `Open` 时复现）**：点击启动器 `Open` 瞬间鸿蒙 LTPO 将刷新率拉升至 `120 Hz` 并写入 `CARenderServer`；数秒后客体启动到 `display.cpp` 时 LTPO 已回落到 `60 Hz` / `90 Hz`。`native/platform/execution_probe/display.cpp` 原校验 `&& equal(actualRate, double(hz))` 拒绝了真实的 `CADisplay` 并退化为虚拟配置（`CADisplay == nil`），导致 `UIUpdateCycle` 失效、`UIScrollView` 无法回弹，且连续滚动 5 次后在 `+[CADisplayLink _displayLinkWithDisplay:nil...]`（`0x460ecdc`）触发 `SIGSEGV` -> 泄漏 `-[UIApplication sendEvent:]` 4-bit 重入计数 -> `0x4e3fa3c` 处 `brk #0` 崩溃。
   - **渲染脏区漏判**：`scene_refresh.cpp` 的 `displayTree` `FrameRecord` 未追踪 `bounds.origin` / `presentationLayer.bounds.origin`，滚动/回弹仅修改 `UIScrollView.bounds.origin` 时 `dirtyRects` 判空并被 `frame_schedule.rs` 的 `countdownCut` 提前截停。
   - **失败路径记录（切勿重蹈）**：`runtime-v10..v12` 曾尝试宿主侧自驱动 `TickActiveDisplayLinks` 轮询；iOS 26/27 的 `-[UIScrollView _smoothScrollDisplayLink:]` 实际读取 `__UIUpdateSetCurrentTiming` 写入的 `_UIUpdateCurrentModelTime`，宿主手动回调无效且引起空闲重绘，已在 `runtime-v13` 移除，改由保留真实 `CADisplay` 后 UIKit 原生 `UIUpdateCycle` 驱动。
2. **从后台（最近任务）清理客体卡片后，二次在主界面点 `Open` 卡在 `"Preparing guest"`**：
   - 已安装客体 HAP 的 `AppRunner.ets:207-209` 通过 `recentFrames.some(f => f.presented !== false && f.nonBlackPixels > 0 && f.nonTransparentPixels > 0)` 判定首帧就绪；零拷贝 Vulkan swapchain 路径未调用诊断计数，64 帧后首帧被 `MAX_RECENT = 64` 淘汰，二次打开后所有新帧均为 `nonBlackPixels=0` 导致永远卡在 `"Preparing guest"`。
   - 同时 `scene_refresh.cpp` 中 `geometryChanged = guestSurfaceGeometryChanged.exchange(false)` 过早消费标志，且重绑新 `OHNativeWindow` 时缺少显式强制重绘标记 `guestSurfaceNeedsPresent`。
3. **连续滑动中途突然卡死（`runtime-v13` 复现）**：
   - 真机 `hilog`（`PID 28143`）捕获客体主线程异常退出：`status=dyld-execution-fault, signal=5, pc=cache+0x2eb12b48`（反汇编定位为 `libdispatch.dylib::__dispatch_event_loop_poke+0x1b8`，`x16=375 SYS_kevent_id`，`x8=0x23` 即 `errno=35 EAGAIN` 后直接 `brk #0x1`）。
   - 根因在 `runtime/src/darwin/kevent.rs`：`workloop_requests` 仅 32 槽位，且 `apply_event` 中的无锁 CAS（`compare_exchange(previous, u64::MAX).map_err(|_| 35u32)?`）在工作线程并发 `pop`/`finish` 时直接返回伪 `EAGAIN (35)`；同时 `hm_process_finish_workloop` 忽略 CAS 失败（`let _ = slot.compare_exchange(...)`）导致 `LEASED` 槽位永久泄漏直至占满 32 槽位。

### 2. 代码修改清单

- **`native/platform/execution_probe/display.cpp`**：取消 `equal(actualRate, double(hz))` 强匹配，保留 `CADisplay` 实际协商刷新率（`rate = actualRate > 0 ? actualRate : hz`）且仅要求 `copyRate > 0`，确保 LTPO 切频下始终命中真实 `CADisplay`。
- **`native/platform/execution_probe/scene_events.cpp`、`session_state.h`**：新增防御性 `GuardDisplayLinkCreate` 钩子（`+[CADisplayLink _displayLinkWithDisplay:target:selector:skipsOverrides:]` 在 `display == nil` 时自动回退 `[CADisplay mainDisplay]`）；移除 `TickActiveDisplayLinks` 轮询；可见性/新 `OHNativeWindow` 附着时置位 `guestSurfaceNeedsPresent`。
- **`native/platform/execution_probe/scene_render.cpp`**：撤销 `TouchMove` 合批循环，恢复完整手势速度与右滑删除轨迹。
- **`native/platform/execution_probe/scene_refresh.cpp`、`runtime/src/frame_schedule.rs`**：`FrameRecord` 纳入 `bounds.origin` / `presentationLayer.bounds.origin` 脏区检测与子层坐标换算；触摸与 `settle` 期间重置 `idle_dirty_streak` 并保持 `remaining >= SETTLE_REPAINTS`；修复 `guestSurfaceGeometryChanged` 提前清空并结合 `guestSurfaceNeedsPresent` 强制向新 `OHNativeWindow` 全屏重绘呈现（`frame_*` 单测 13/13 通过）。
- **`runtime/src/frame_diagnostics.rs`、`native/graphics/frame_diagnostics.h/.cpp`、`native/graphics/harmony_surface.cpp`、`native/platform/guest_registry.cpp`**：新增 `hm_rust_frame_record_gpu_present` / `hm_frame_diagnostics_record_gpu_present`，在 `hm_harmony_surface_present_vk_texture` 成功呈现后记录有效像素帧，使零拷贝 Vulkan 帧持续推进 `validFrameCount` 并让既有 HAP 的 `AppRunner.ets` 立即退出 `"Preparing guest"`。
- **`runtime/src/darwin/kevent.rs`**：
  - 将 `WORKLOOP_CAPACITY` 扩至 `256`（原 32）、`MACHPORT_CAPACITY` 扩至 `128`（原 32）、`TIMER_CAPACITY` 扩至 `64`（原 16）；
  - 新增纯内存、信号安全自旋锁 `WorkloopGuard`（`workloop_lock: AtomicBool`）串行化 `apply_event`（`EVFILT_WORKLOOP`）、`hm_process_pop_workloop_event` 与 `hm_process_finish_workloop`，彻底消除并发 `EAGAIN (35)` 与 `LEASED` 槽位泄漏；
  - 更新 `workloop_requests_preserve_manager_and_each_other` 并新增并发压测单测 `concurrent_workloop_pokes_never_race_into_eagain_or_leak_slots`（`kevent` 单测 26/26 通过）。

### 3. MRT-AL10 真机闭环验收证据（`runtime-v14`）

- 测试包：`artifacts/input-latency-20261205/runtime-v14/runtime-1000041.hsp`（SHA-256 `669bc4733456710fa72f1b49e00f7a0b8da6204e187078ba53046967ff3d1855`），宿主 PID `52035`，单模块 `guest_packing_list_1bc4f62d`。
- **连续滚动压测 + 顶/底部回弹**：从启动器点 `Open` 进入 `Packing List`，连续执行 20 次高速上下滑动/甩动，再分别在顶部和底部拉出 ~450px 越界并松手：全程零卡死、零崩溃（`running=true`、`finished=false`、`terminalSignal=0`、`scenePaintFailures=0`、`validFrameCount: 399 -> 851`），截屏 `v14_03_top_mid` -> `v14_04_top_bounced` 与 `v14_05_bot_mid` -> `v14_06_bot_bounced` 均平滑完整回弹。
- **右向左滑动删除**：截屏 `v14_10_swipe_reveal` 完整滑出原生红色 `Delete` 按钮，点击后截屏 `v14_11_after_delete` 确认目标行（`✓ Headlamp`）已真实移除。
- **后台清理卡片 + 二次主界面点 `Open`**：上滑停顿打开鸿蒙最近任务（`v14_12_recents`），上滑销毁 `Packing List` 卡片（`v14_13_after_dismiss_card`，`hilog` 记录 `HarmoniosSpecifiedAbility onDestroy`，宿主 `PID 52035` 保持存活），切回 `果易通` 再次点击 `Packing List` 的 `Open`：秒级渲染出真实列表（`v14_14_reopened_from_launcher`，未卡 `"Preparing guest"`），且重开后立即滚动到底部正常响应（`v14_15_reopened_scrolled`）。
- **输入框焦点回归**：点击 `"New item"` 正常聚焦、呈现蓝色光标并弹出鸿蒙软键盘（`v14_07_textfield_focused`）。
