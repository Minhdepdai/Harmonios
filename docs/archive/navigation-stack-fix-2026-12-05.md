# NavigationStack 全套渲染与交互修复记录（2026-12-05）

设备：MRT-AL10（`10.0.0.140:37269`）  
最终运行时候选：`artifacts/input-latency-20261205/runtime-v33/runtime-1000041.hsp`（SHA-256 `e8e85bc3e6a01e3d9e0f1ef567f8a8d58bd43fbce1a18f9e5adff077153609bd`）  
配合镜像：既有全量 `x18` 补丁版 `ioscache`（未重新覆盖）

## 一、问题清单与根因定位

1. **首次 Push 即触发客体 Abort（缺少不透明 `vibrant_color_matrix_sover` 过渡着色器）**
   - 根因：NavigationStack 推入过渡期间 CoreAnimation 对快照层请求 `fc_texture_function=1` 的不透明 `vibrant_color_matrix_sover` 片段着色器（`fc_image_function0=6` BGRA 与 `fc_image_function0=25` Alpha），现有着色器表未收录且 `EncoderDrawIndexed` 快照上限偏小。
   - 修复：新增 `native/graphics/navigation-vibrant-bgra-opaque.h` 与 `native/graphics/navigation-vibrant-alpha-opaque.h`，接入 `native/graphics/navigation_transition_shaders.h` 与 `native/graphics/ca_renderer_probe.cpp`，并将 `EncoderDrawIndexed` 快照上限提升至 `4096`。

2. **过渡动画期间画面缩放为 1/3 视口错乱**
   - 根因：`native/graphics/ca_renderer_probe.cpp` 的 `EncoderSetViewport` 在乘以 `geometry.scaleX / scaleY` 之前捕获 `entry.originalViewport`，导致过渡二次 pass 恢复视口时缩小为逻辑尺寸。
   - 修复：将 `entry.originalViewport` 捕获移至 `scaleX / scaleY` 缩放之后。

3. **多页导航下 `SwiftUICore` `_pthread_cond_wait` 100% CPU 挂死**
   - 根因：客体后台线程调用 Darwin BSD 系统调用 `303`（`__psynch_cvbroad`）、`304`（`__psynch_cvsignal`）、`305`（`__psynch_cvwait`）、`312`（`__psynch_cvclrprepost`）尚未实现，导致条件变量等待退化为空转死循环。
   - 修复：在 `runtime/src/darwin/psynch.rs` 与 `runtime/src/darwin.rs` 完整实现上述 4 个 BSD 系统调用并补充 6 项单元测试。

4. **动态 `CFRunLoop` 工作线程退出崩溃（`signal=5 syscall=-19`）**
   - 根因：客体退出工作线程时调用 `mach_port_mod_refs`（Mach trap `-19`）对 `MACH_PORT_RIGHT_PORT_SET (3)` 递减引用，但 `runtime/src/mach.rs` 与 `runtime/src/darwin/ports.rs` 未处理 `right == 3`。
   - 修复：在 `runtime/src/mach.rs` 新增 `Space::modify_port_set_refs` 并在 `runtime/src/darwin/ports.rs` 接入 `right == 3` 及单元测试 `mach_port_mod_refs_destroys_port_sets_on_negative_one_delta`。

5. **过渡动画提前静默移除与 Pop 后返回按钮缺失（需再次点击才出现）**
   - 根因：
     - `CARenderer` 会在到期前静默剥离 `removedOnCompletion=YES` 的过渡动画，导致 `animationDidStop:finished:YES` 丢失；
     - 在 90–110 FPS 下，点击后初始 8 帧的 `navigationLayoutFrames` 在 ~80 ms 内即耗尽，远早于 ~350 ms 的 pop 过渡结束，过渡完成后 `UINavigationBar` 未再次执行 `setNeedsLayout` / `layoutIfNeeded`。
   - 修复（`native/platform/execution_probe/scene_refresh.cpp`）：
     - 新增 `trackedRemovedAnims` 跟踪、去掉 `+0.016s` 滞后、在临近到期时将 `GuardAnimationDidStop` 的 `NO` 翻转为 `YES` 并补充 `SilentlyExpired` 兜底；
     - 在 `completedAnimations` 为真时将 `navigationLayoutFrames` 重新置为至少 `3`（`postCompletionLayoutPending = true`），在 `layoutNavigation` 中先布局 `childViewControllers` 再布局 `navigationBar`，并强制 `anyDirty = true` 与 `needsCommit |= ranPostCompletionLayout`。

6. **`push-three-at-once`（`path.append(contentsOf: [1, 2, 3])`）返回按钮偶现 `< Back` 而非 `< Detail 2`**
   - 排查过程（含失败尝试记录）：
     - 曾尝试对无标题的 offscreen 子控制器调用 `[childView sizeThatFits:]`（`v29`）与 `viewWillLayoutSubviews`/`layoutSubviews`/`viewDidLayoutSubviews`（`v30`），均无法触发 `preferencesDidChange()`；`setNeedsUpdate` 亦不存在于 `NavigationStackHostingController`。
     - 通过临时 `UINavigationItem setTitle:` + `dladdr` 调用栈钩子定位到本质差异：成功路径下 `Detail 1`/`Detail 2` 的标题是在 UIKit 更新周期内触发推栈后，由 UIKit 调度 `_dispatch_main_queue_callback_4CF -> UIKitCore+0x106640 -> ViewGraphRootValueUpdater.render -> _UIHostingView.preferencesDidChange()` 写入的；而失败路径下触摸释放由 `SceneEventReceived` 或 `UIUpdateActionPhase.afterUpdateComplete`（Phase 2，更新周期结束后）派发并紧接手动 `RefreshEstablishedWindow()`，导致 `SwiftUICore` 在 `CFRunLoop beforeWaiting`（更新周期外）提前 flush，UIKit 从未为 offscreen 子页面调度延迟偏好更新。
   - 最终修复（`native/platform/execution_probe/session_state.h`、`scene_events.cpp`）：
     - 将 `UIUpdateLink` Phase 0 绑定至 `UIUpdateActionPhase.afterEventDispatch`（若不可用回退 `beforeCATransactionCommit`），并在 Phase 0 记录 `lastUpdatePhase2Ns` 且派发待处理触摸；
     - 在 `SceneEventReceived` 中若 Phase 0 在近 50 ms 内活跃且存在待处理触摸，则延后至 Phase 0 派发（否则立即回退原路径），并守卫空转刷新避免在待派发触摸前多绘一帧；
     - Phase 2（`afterUpdateComplete`）仅在无排队阶段切换触摸时渲染呈现，使触摸派发 → `CADisplayLink` → `SwiftUI ViewGraph` → `CATransaction commit` → 渲染呈现在同一 VSync 内严格对齐原生 iOS 生命周期。

7. **`Packing List` 回归中发现并修复：点击左滑红色 `Delete` 按钮抛出 `NSInternalInconsistencyException`**
   - 根因：此前为绕过本地 Vulkan `A8Unorm` 遮罩变白而永久对 `UICollectionViewCell` 调用 `setMask:nil`（`detachedSwipeMasks`），导致 `-[UIView maskView]` 为 `nil`，点击 `Delete` 时 `UICollectionView` 报错 `did not receive a swiped view or mask as expected`。
   - 修复（`native/platform/execution_probe/scene_refresh.cpp`）：移除永久 `detachedSwipeMasks`，改为 `ScopedCellMaskGuard` RAII 仅在 `CATransaction flush` + `CARenderer` 渲染窗口期临时置 `setMask:nil`，渲染结束返回 UIKit 前立即恢复 `setMask:maskLayer`。

## 二、MRT-AL10 真机验收证据（`runtime-v33`）

### 1. `NavigationStackPath`（`guest_navigationstack_1a7a96f1` / `Guest_752d6703Ability`）
使用 `tools/benchmark_navigation_interaction.py --scenario full` 连续两轮冷启动验证，**28 / 28 步全部通过**（`passed: true`）：

- **Run 1**（`PID 9529`，`artifacts/input-latency-20261205/nav-v33-full-run1/result.json`）：
  - **14/14 PASSED**，中位呈现间隔 **`9.73 ms`**（约 103 FPS），14 步过渡帧率 **`72.8 – 112.5 FPS`**；
  - Step 11 `push-three-at-once`：`88.0 FPS`，识别为 `< Detail 2 Detail 3`；Step 12–14 依次 `< Detail 1` → `< Home` → `Home` 全部清晰准确。
- **Run 2**（`PID 10858`，`artifacts/input-latency-20261205/nav-v33-full-run2/result.json`）：
  - **14/14 PASSED**，中位呈现间隔 **`10.56 ms`**（约 95 FPS），14 步过渡帧率 **`86.3 – 112.8 FPS`**；
  - Step 11 `push-three-at-once`：`95.6 FPS`，同样准确显示 `< Detail 2` 并完整逐级返回。
- 日志确认每步输入均经 `UIKit update phase0 dispatched pending input` 进入 UIKit 更新周期，无 `syscall=-19` 工作线程退出崩溃，无 `scenePaintFailures`。

### 2. 其余 3 套 Navigation 应用
- `NavigationStackDepth`（`guest_navigationstack_4558abf7` / `Guest_a1291c31Ability`）：`DEPTH 0 -> 1 -> 2 -> 1 -> 0`，`< Home` / `< Detail 1` / `Detail Page 1/2` 渲染清晰无残留。
- `NavigationStackProbe`（`guest_navigationstack_bd7f6e83` / `Guest_906edfc0Ability`）：`Push 3 Pages` 显示 `< Detail 2 Detail 3` + `DEPTH 3`，点击 `< Detail 2`（含黑色状态栏偏移 `y=405`）依次返回 `DEPTH 2`（`< Detail 1`）、`DEPTH 1`（`< Home`）及 `Pop to Root`（`DEPTH 0`）。
- `swiftui-navigation`（`guest_swiftui_navigat_2db22c1e` / `Guest_bfab56fcAbility`）：根页红条 `Push detail` → 详情页蓝条 + `< Back` + 绿底 `Detail reached` → 点击 `< Back` 返回根页蓝条 `Push detail`。

### 3. `Packing List` 回归验收（`guest_packing_list_1bc4f62d` / `Guest_f5628232Ability`，`PID 12225`）
- 列表滚动、左滑展开 `Delete`、右滑取消（文字完整保留无空白）、左滑点击红色 `Delete` 真实删除（零 `HarmoniosException`、零信号捕获）、删除后下一行继续流畅左滑与取消均通过（截图见 `artifacts/input-latency-20261205/packing-v33-reg/`）。

## 三、本地测试结果

- `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib`：**346 passed; 0 failed; 4 ignored**
- `RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --bin harmonios`：**56 passed; 0 failed; 7 ignored**
- `RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py`：**3/3 scenes passed**（与 Apple 原生参考 0 像素差异）
