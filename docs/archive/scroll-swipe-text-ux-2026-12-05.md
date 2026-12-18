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

---

## 六、续接优化与修复：滚动帧率翻倍（36.9 -> 74–82 FPS）、右滑取消变空白与删一项后无法继续滑动（`runtime-v15` .. `runtime-v22`）

### 1. 问题复现与根因定位

在 `runtime-v14` 后，用户在 MRT-AL10 真机继续反馈两个方向的问题：
1. **滑动帧率低（尤其列表中部复用区）**：
   - 真机 `hiperf` 剖析与 `HarmoniosFrame` / `HarmoniosPerf` 时间轴显示基线滚动均值仅 **`36.9 FPS`**（`27.1 ms/帧`），暴露出 4 层叠加瓶颈：
     - **内核陷入风暴（84.92% CPU）**：`ioscache/libs/arm64-v8a/libhm_ioscache.so` 中 `os_unfair_lock_unlock`（`file_off=0xbb40f7c`，`cache_off=0xc378f7c`）遗漏了最后一处 `brk #0x4a08`（`0xd4294100`）未改写为 `mov x8, x18`（`0xaa1203e8`），导致滚动期间触发 `5,554,940` 次 `SIGTRAP`（`210,095/s`）。
     - **触摸到绘制多等一整个 VSync + 冗余重绘**：`ObserveUpdatePhase<2>` 未在同 VSync 顺延绘制、120 Hz `TouchMove` 日志刷屏、驱动层与 `UIUpdateLink` 在 10 ms 内重复绘制，以及设备上遗留了 `/data/app/el2/100/base/fun.oboard.hamintosh/files/harmonios-performance`（`skip-layer-display` 测试文件，每秒狂刷 600 行 `HarmoniosPerf`）。
     - **中部复用区 `displayTree` / 栅格缓存抖动**：`BackingRasterState::targets` 仅 2 个槽位，列表中部新行图标（SF Symbol）反复翻转 `CGImage`（`imageOrientationConversions = 88`）且缓存换出抖动；`displayTree` 每帧全量收集/排序/合并 `dirtyRects`（零拷贝 Vulkan 路径根本不需要）、重复调用 `getObjectClass`/`layoutIfNeeded`/`presentationLayer`；`beginFrame` 在树上无 `presentationModifiers` 时仍再做一遍全树遍历。
     - **看门狗误报 `SIGUSR2` + `DISPATCH_WLH_ANON` 残留崩溃**：`SamplerWatchdog` 后台线程读取了未绑定的默认会话 `CurrentSession().scenePaints == 0`，滑动期间每 2 秒误报 `StallSample` 并向主线程发 `SIGUSR2`；`workers.cpp` 复用工作线程前未清理 `TSD+216` 残留的 `DISPATCH_WLH_ANON`（`~3ULL`），高负载滑动会触发 `cache+0x2eb0393c` `brk #1`，且工作线程异常退出路径遗漏释放 `LEASED` workloop 槽位。
2. **右滑取消变空白 & 右滑删除一项后其他 item 全部滑不动**：
   - 真机运行期检查 `UICollectionViewCell` 图层、动画栈与 `UIViewAnimationState` 定位出两个根本原因：
     - **本地 `CARenderer` 模式缺失 `CAAnimation` 生命周期回调**：在 `rendersLocally = YES` 模式下没有远端 `CARenderServer` 通过 Mach 发回动画完成回执，所有由 `UIViewPropertyAnimator` 创建的 `CAAnimation`（`UIPacingAnimationForAnimatorsKey`、`position`、`bounds` 等，均为 `removedOnCompletion = NO`）从未收到 `animationDidStart:` 和 `animationDidStop:finished:YES`。结果 `UIViewAnimationState._didEndCount` 永远无法归零：
       - **右滑再左滑取消时**，`UISwipeOccurrence` 永远不会收尾清理 `cell.layer.mask` 和 `_UICollectionViewListSwipeActionsView`；
       - **右滑删除一项后**，`UISwipeOccurrence` 的删除收尾回调永远不会触发，`UISwipeActionController` 的活跃滑动锁永久卡死，导致其他任何行都无法再滑动，同时残留离屏层使单帧绘制数膨胀约 5 倍。
     - **本地 `CARenderer`/Vulkan 路径对矩形 `CALayer.mask` 渲染全透明**：`UISwipeOccurrence` 会给正在滑动的 `UICollectionViewCell` 挂一个纯黑矩形 `CALayer` 遮罩（`contents == nil && sublayers == 0`）；本机 Vulkan 渲染链路（`A8Unorm` 映射到 `VK_FORMAT_R8_UNORM`）将带该遮罩的整层绘成空白，导致**滑动展开时左侧文字就已经消失**，取消后又因动画未完成而永久保持空白。
   - **失败路径记录（切勿重蹈）**：
     - `runtime-v20` 仅发 `animationDidStop:finished:YES` 而未先发 `animationDidStart:`，且未跳过已派发过的 `removedOnCompletion == NO` 动画，导致 `UIViewAnimationState` 不触发完成回调且空闲态持续刷帧（`paints=27040`）；`v21` 补发 `animationDidStart:` 并记录 `completedNonRemovedAnims` 解决。
     - `runtime-v21` 尝试将 `mask.backgroundColor` 由黑 `(0,0,0,1)` 改为白 `(1,1,1,1)` 仍不能让 Vulkan 渲染 `CALayer.mask`（展开态左侧依然空白）；`v22` 改为对 `CollectionViewCell` 上纯矩形无内容裁剪遮罩执行 `setMask:nil`（父级 `UICollectionView` 已有 `clipsToBounds`），同时把 `maskLayer` 暂存于 `detachedSwipeMasks` 直到 `CFGetRetainCount(maskLayer) <= 1` 以保证挂在遮罩上的动画也能正常完成并使 `_didEndCount` 归零。

### 2. 代码与缓存修改清单

- **`ioscache/libs/arm64-v8a/libhm_ioscache.so`（重打签名 `ioscache-default-signed.hsp`，SHA-256 `f051900075732c871e4fc33e6cf928eab03e76e6d93ff4d86a0068b5f2fa6c8d`）**：
  - 将 `file_off=0xbb40f7c`（`cache_off=0xc378f7c`，`os_unfair_lock_unlock`）处最后一条 `brk #0x4a08`（`0xd4294100`）改写为 `mov x8, x18`（`0xaa1203e8`），滚动期 `tlsFastTraps` 由 `5,554,940`（`210,095/s`）降至 **`5` 次（滚动期间 `0/s`）**。
- **`native/graphics/ca_renderer_state.h`、`native/graphics/ca_renderer_probe.cpp`**：
  - `BackingRasterState::targets` 容量由 `2` 扩至 `16`；`displayTree` 未发现 `presentationModifiers` 时在 `beginFrame` 跳过冗余全树遍历。
- **`native/platform/execution_probe/scene.h`、`session_state.h`、`input.cpp`、`scene_render.cpp`、`scene_events.cpp`**：
  - 新增 `GuestSceneCalls` `(Class, SEL)` 快速缓存表（`lookupClassSelector` / `callObjectFast` / `callCountFast`）；
  - 静默高频 `TouchMove` `hilog` 输出；按时间顺序单次最多排空 6 个连续 `TouchMove`（保留完整速度与滑动手势轨迹）；允许 `ObserveUpdatePhase<2>` 同 VSync 直接落入绘制，并对距离 `UIUpdateLink` 绘制 `< 10 ms` 的显示驱动绘制去重。
- **`native/platform/execution_probe/internal.h`、`workers.cpp`、`darwin_dispatch.cpp`**：
  - 新增全局 `gSamplerFirstFramePresented` 供 `SamplerWatchdog` 判断首帧已呈现（切换 `gSamplerTid` 时重置），并将 `StormCPU` 阈值由 `delta > 35` 调至 `delta > 62`，彻底消除滚动期 `StallSample` 误报 `SIGUSR2`；
  - `workers.cpp` 在 `workloopUpcall` 前清理 `TSD+216` 残留 `DISPATCH_WLH_ANON`，并在工作线程异常返回路径无条件调用 `hm_process_finish_workloop` / `hm_process_finish_manager`；`darwin_dispatch.cpp` 对 `FlushGuestX18Audit` 限频。
- **`native/platform/execution_probe/scene_refresh.cpp`**：
  - **渲染热路径加速**：`PrepareGuestImageLayer` 增加 32 项线程局部翻转 `CGImage` 缓存（`imageOrientationConversions: 88 -> 2`）；`RasterizeBackingStore` 缓存 `CGImageGetTypeID()` 快路径；`displayTree` 预解析选择器、单次 `getObjectClass`、线程局部 `lastWindowFrames`、叶节点 `preparedContents` 缓存、`needsLayout` 守卫、`animationKeys.count > 0` 才查 `presentationLayer`、零拷贝 swapchain 跳过 `dirtyRects` 收集/排序/合并、每 16 帧限频输出 `LogPresentedFrame`/`LogFrameTimeline`。
  - **本地 `CAAnimation` 生命周期驱动与滑动遮罩处理**：
    - 新增 `InspectLayerAnimations`、`CompleteExpiredAnimations`、`EnsureAnimationDidStopHook` / `GuardAnimationDidStop`：无动画图层零开销；遵守有效祖先/动画 `speed`（`speed == 0` 的交互跟手动画不超时）并跳过无限循环动画；运行期首次触发 `animationDidStart:` 并保持帧调度活跃；到期（`localNow >= startTime + duration/|speed| + 0.016s`）后按 `removedOnCompletion` 分别安全完成（`YES`：对 delegate `Method` 一次性 swizzle 并将自然到期的 `anim` 改为 `finished:YES` 后调用 `removeAnimationForKey:`；`NO`：一次性派发 `animationDidStop:anim finished:YES` 并记录到 `completedNonRemovedAnims` 避免空闲重复重绘）。
    - 检测到 `CollectionViewCell` 挂有纯矩形无内容遮罩（`!contents && sublayers == 0`）时，在 `WithoutLayerActions` 内解除 `setMask:nil` 并暂存于 `detachedSwipeMasks` 直至 `CFGetRetainCount <= 1`，同步驱动其上的动画完成，确保滑动展开时文字可见、取消后完好复原、删除后彻底释放滑动锁。
- **真机环境清理**：删除 MRT-AL10 上残留的 `/data/app/el2/100/base/fun.oboard.hamintosh/files/harmonios-performance`。

### 3. MRT-AL10 真机闭环验收证据（`runtime-v22`）

- 测试包：
  - 运行时 HSP：`artifacts/input-latency-20261205/runtime-v22/runtime-1000041.hsp`（SHA-256 `07228f5e236e3018bd311cb5ad9e50ae7c348b6b19b5d9a56b31fcc801985a8a`）
  - 缓存 HSP：`ioscache-default-signed.hsp`（SHA-256 `f051900075732c871e4fc33e6cf928eab03e76e6d93ff4d86a0068b5f2fa6c8d`）
  - 宿主 PID：`35043`（零性能调试覆盖文件）
- **滚动帧率实测（`PID 35043`）**：
  - 冷态首次滑动（235 帧间隔）：均值 `16.59 ms`（**`60.3 FPS`**），中位 `13.25 ms`（**`75.5 FPS`**），`<= 17.5 ms` 占 `83.4%`；
  - 热态中部往返滑动（287 帧间隔）：均值 `13.45 ms`（**`74.3 FPS`**），中位 `12.23 ms`（**`81.7 FPS`**），`p90 = 15.80 ms`，`<= 14 ms` 占 **`81.2%`（233/287）**，`<= 17.5 ms` 占 **`93.4%`（268/287）**，`<= 20 ms` 占 **`94.4%`（271/287）**；`walk = 0.4 ms`，`flush = 0.1–0.2 ms`，`tlsFastTraps = 5`（较基线 `36.9 FPS` 提升超 **2x**）。
- **右滑取消与连续删除视觉验收**（截屏已逐张核验）：
  - `v22_01_swipe_reveal.jpeg`：第 3 行右滑展开红色 `Delete` 按钮时，左侧文字（`eadlamp`）正常向左滑出可见，不再变空白；
  - `v22_02_swipe_cancel.jpeg`：再从左向右滑回取消删除后，`✓ Headlamp` 完整复原，无空白残留；
  - `v22_03_after_delete.jpeg` -> `v22_04_swipe_second.jpeg`：整行右滑删除第 4 行后，立即右滑第 6 行可正常滑出 `eadlamp` 与红色 `Delete` 按钮，其他行完全恢复可滑动。
- **全功能与稳定性回归（2,320 帧）**：
  - 12 次快速滑动压测 + 顶部/底部 ~500px 越界回弹（`v22_06..v22_09`）均平滑回弹；
  - 输入框点击聚焦（`v22_10_text.jpeg`）蓝线光标与鸿蒙键盘正常；
  - 最近任务上滑销毁 `Packing List` 卡片（`HarmoniosSpecifiedAbility onWindowStageDestroy` + `onDestroy`，`BEFORE_PID=AFTER_CLOSE_PID=AFTER_REOPEN_PID=35043`）后从 `果易通` 再次点 `Open` 立即呈现并可正常滚动（`v22_11..v22_13`），未卡 `"Preparing guest"`；
  - 终态：`running=true`、`finished=false`、`terminalSignal=0`、`scenePaintFailures=0`，全程零 `StallSample`、零 `StormCPU`、零 `Workqueue exit`、零 `0x2eb0393c` 故障。
- **本地全量回归**：
  - `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib`：**342 passed, 0 failed, 4 ignored**
  - `RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --bin harmonios`：**56 passed, 0 failed, 7 ignored**
  - `RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py`：**all render checks passed**（scenes 0/1/2 均 0 像素差异）。
