# 2026-12-05 真实 SwiftUI 应用中文输入、提交、保存与切回真机闭环

## 目标与基线

让真实 SwiftUI 应用在鸿蒙真机上稳定完成“输入中文、提交、保存、切换回来继续使用”的完整流程。

- **设备**：MRT-AL10（`10.0.0.140:37269`，系统深色模式）
- **目标应用**：`Packing List`（`probes/TaskLists/TaskLists.swift`，bundle id `org.harmonios.tasklist.swiftui`，已安装模块 `guest_packing_list_4ef9781d` / `Guest_f5628232Ability`），包含 `TextField("New item", text: $draft).focused($enteringItem).onSubmit(addItem)`、`Button("Add", action: addItem)`、`List(store.items)` 与 `Documents/task-list.json` 原子持久化。
- **对照应用**：`Controls Demo`（`guest_controls_demo_d7ab88c0`，用于同 PID 多应用切换验证）与 `KeyboardProbe`（`org.harmonios.swiftuidemo.keyboard`，用于验证 `.onSubmit` 精确单次触发与普通收起不提交）。
- **最终验收运行包**：`artifacts/chinese-submit-flow-20261205/runtime-v3/runtime-1000041.hsp`（SHA-256：`e56bb8f0ec11f5b0601dbc72c0b9e938c4d7ec9247ccc87d86d5d4de1aef8446`）。

---

## 四个根因与代码修复

### 1. 中文原生字体渲染（`PingFangUI.ttc` / `.PingFangSC-Regular`）

- **根因**：`runtime/src/darwin/files.rs` 的 `getattrlist()`（syscall 220）此前仅放行 `/HarmoniosData` 且受 `process.file_mutate?` 限制，对只读系统字体路径返回 `ENOSYS (78)`，导致 `libsystem_c.dylib` 的 `realpath("/System/Library/Fonts/Core/PingFangUI.ttc")` 失败，进而无法通过 `libFontParser` 的 `IsSystemFontPath` 校验解锁 Apple `hvgl` PingFang SC 字形；此外 `native/platform/cache_image.cpp` 的 `hm_guest_map_file()` 需要 16 KiB 对齐映射才能完整加载 61 MiB 的 `PingFangUI.ttc`。
- **修复**：
  - `runtime/src/darwin/files.rs`：移除 `getattrlist()` 中对 `process.file_mutate?` 与仅 `/HarmoniosData` 的限制，对系统只读路径的 `realpath` 属性查询返回 `ENOTSUP (45)` 触发 `libsystem_c.dylib` 回退到 `lstat()`，并补齐单测 `system_path_getattrlist_returns_enotsup_for_realpath_attrs_and_serves_full_path`。
  - `native/platform/cache_image.cpp`：`hm_guest_map_file()` 改为分配 `rounded + 0x4000` 并对齐至 16 KiB 后 `MAP_FIXED` 映射，释放前后多余页。
  - 删除真机 sysroot 遗留的临时调试字体 `/data/app/el2/100/base/fun.oboard.hamintosh/files/sysroot/System/Library/Fonts/Core/HarmoniosPingFangAudit.ttf`。

### 2. SwiftUI `.onSubmit` 单次触发与编辑/焦点生命周期

- **根因**：
  1. `SwiftUI.UIKitTextField` 注册的控制事件掩码为 `allControlEvents = 0x22000`（`EditingChanged | PrimaryActionTriggered`）；旧代码按键盘“完成”时同时发送 `(1<<13) | (1<<19)` 导致 `.onSubmit` 双次触发（`Submits: 0 -> 2`）。
  2. `SwiftUI.PlatformTextFieldCoordinator` 实现的是 `textFieldDidEndEditing:reason:`（而非无参版本），不调用它会导致 `@FocusState`（`FocusBridge`）和显示文本状态不同步。
  3. 切往桌面或其他应用时未主动结束文本编辑并解绑系统 IME。
- **修复**：
  - `native/platform/execution_probe/scene_events.cpp`：`operation == 3`（键盘完成）依次执行 `textFieldShouldReturn:`、`EditingDidEnd (1<<18)`、`textFieldDidEndEditing:reason:0`（若未响应则回退 `textFieldDidEndEditing:`），并**仅派发 `allControlEvents` 已注册的单个提交位**（优先 `PrimaryActionTriggered (1<<13)`，否则 `EditingDidEndOnExit (1<<19)`）；`operation == 2`（收起键盘）仅结束编辑，不触发提交。
  - `native/platform/execution_probe/scene_render.cpp`：点击空白区域或切换输入框的 `endTextEditing` 同样补齐 `EditingDidEnd` 与 `textFieldDidEndEditing:reason:0`（回退 `textFieldDidEndEditing:`）。
  - `templates/apphost/src/main/ets/pages/AppRunner.ets`：收到 `onKeyboardStatus(HIDE)` / `onKeyboardDone` 后立即 `updateTextFocus()`；切入后台（`!guestActive`）时派发 `operation 2` 干净结束编辑（保留当前草稿文本）并立即解绑 IME。

### 3. `SwiftUI.List` 实时新增行空白（`window == nil`）

- **根因**：反汇编 iOS 27 `UIKitCore` 证实 `-[UIView _postMovedFromSuperview:]` 调用 `___windowForView` -> `__UIWindowFromRootLayer`，通过根层类是否为 `UIWindowLayer`（或 superlayer 链上存在 `UIWindowLayer`）解析 `view.window`。旧实现在 `scene_render.cpp` 与 `scene_refresh.cpp` 中将 `CAContext`/`CARenderer` 的层设为 `rootView.layer`，把 `rootView.layer` 从 `window.layer`（`UIWindowLayer`）上剥离。因此首帧之后动态插入的 `SwiftUI.ListCollectionViewCell` 全部拿到 `window == nil`，跳过 `didMoveToWindow`，未挂载 `SwiftUI.CellHostingView`，肉眼表现为只剩分隔线、内容空白（重开后因首帧前即在树中才可见）。
- **修复**：
  - `native/platform/execution_probe/scene_render.cpp` 与 `native/platform/execution_probe/scene_refresh.cpp`：`CARenderer` 与 `CAContext` 保持附着 `window.layer`（`UIWindowLayer`），同时 `RefreshOpaqueRootBackground` 与一次性 CPU `renderInContext:` 回退保持作用于 `rootView.layer`（避免对 `UIWindowLayer` 直接调用 `renderInContext:` 触发异常红帧）。

### 4. 客体主线程间歇卡死（同步 `NSXPCConnection` -> `MobileGestalt`）

- **根因**：在真机复现卡死进程（PID `4771` / tid `6462`）并用 `hiperf` 采样，对照未 strip 的 `libharmonios.so` 与 iOS 27 `dyld_shared_cache_arm64e` 符号化后，定位主线程停在 `CoreUI` (`_____getDeviceTraits_block_invoke`) -> `libMobileGestalt` -> `Foundation` (`___NSXPCCONNECTION_IS_WAITING_FOR_A_SYNCHRONOUS_REPLY__`) -> `libdispatch` (`__dispatch_mach_send_and_wait_for_reply`)，最终在 `runtime/src/darwin/xpc.rs::receive()` 中对缺失服务 `com.apple.mobilegestalt.xpc` 的单私有回复端口无超时无限等待。
- **修复**：
  - 反汇编 iOS 27 `libdispatch.dylib` `__dispatch_mach_send_and_wait_for_reply`（`0x1aeb0b8dc..0x1aeb0b9b4`）证实：返回 `MACH_RCV_PORT_DIED`（`0x1000_4006`）会安全走 `__dispatch_destruct_reply_port` 并回到 `NSXPCConnection` 的错误处理路径，而 `MACH_RCV_TIMED_OUT` / `MACH_RCV_INTERRUPTED` 会在 `.cold.6` 触发中止。
  - `runtime/src/darwin/xpc.rs`：在 `xpc::receive()` 中对无超时单私有回复端口（`!has_port_set(port) && port != scene_port`）的阻塞等待设上限 500 ms，超时后返回 `MACH_RCV_PORT_DIED`，并新增单测 `unreplied_single_reply_port_returns_port_died`。

---

## 本轮踩坑与恢复方法

1. **`sccache: error: Operation not permitted`**：本机沙盒下直接运行 `cargo test` 或 `python3 tools/run_renderer_checks.py` 会被全局 `sccache` 拦截；统一前缀 `RUSTC_WRAPPER=""` 即可正常编译测试。
2. **`.onSubmit` 双次触发（`0 -> 2`）**：切勿同时派发 `PrimaryActionTriggered` 和 `EditingDidEndOnExit`，必须按 `allControlEvents` 只发单个匹配位。
3. **一次性 CPU 回退渲染红帧（`c01_cold.jpeg`）**：改为绑定 `window.layer` 后，如果让 `renderInContext:` 也对 `UIWindowLayer` 执行会得到红色回退帧；保持回退路径在 `rootViewLayer ? rootViewLayer : layer` 即可解决。
4. **已知无害日志噪声**：`scene_render.cpp` 的 `SamplerWatchdog` 在 watchdog 自身线程读取线程局部 `CurrentSession().scenePaints == 0`，即使画面正常刷新仍会周期输出 `StallSample` 警告，本次未改动，后续可改为读取目标 session 原子计数。
5. **磁盘空间**：构建 HSP 需保持至少 9 GiB 可用空间；及时清理旧候选构建目录（`runtime-candidate` / `runtime-v1` / `runtime-v2`）后余量维持在 15 GiB。

---

## 真机与回归验证证据

### 1. `Packing List` 完整 14 步端到端验证（`runtime-v3`）

所有截图与内存快照位于 `artifacts/chinese-submit-flow-20261205/e2e-v3/`。整个 13 步前台与跨应用/桌面切换期间宿主 PID 始终保持 **`20876`**（零崩溃、零卡死），`aa force-stop` 后冷重启为新 PID **`20935`**，`Documents/task-list.json` 随每次提交原子增长 **`0 -> 85 -> 165 -> 246` bytes**：

| 步骤 | 截图 | 核对结果 |
| --- | --- | --- |
| 1. 干净冷启动 | `v3_01_cold.jpeg` | 显示 `No items yet`，空列表 |
| 2. 鸿蒙中文键盘输入 | `v3_02_typed1.jpeg` | 输入框清晰渲染 PingFang SC `计算的`，`Add` 变蓝可用 |
| 3. 按键盘 `完成` 提交 | `v3_03_submit1_done.jpeg` | 第 1 行 `⭕ 计算的` 立即实时渲染（单次提交），输入框清空，键盘收起 |
| 4. 实时勾选条目 | `v3_04_toggled1.jpeg` | `⭕ 计算的` 立即切换为 `☑️ 计算的` |
| 5. 同 PID 切往 `Controls Demo` | `v3_05_controls.jpeg` | `Controls Demo` 正常显示（仍为 PID `20876`） |
| 6. 切回 `Packing List` | `v3_06_returned_controls.jpeg` | `☑️ 计算的` 状态完整保留 |
| 7. 重开键盘输入并退格修改 | `v3_07_typed2_deleted.jpeg` | 输入 `计算的` 后退格为 `计算` |
| 8. 点击 `Add` 按钮提交 | `v3_08_submit2_add.jpeg` | 第 2 行 `⭕ 计算` 立即实时渲染于 `☑️ 计算的` 下方，键盘收起 |
| 9. 输入草稿未提交 | `v3_09_draft_before_home.jpeg` | 输入框保留草稿 `计`，键盘打开 |
| 10. 切到系统桌面 | `v3_10_home.jpeg` | 返回鸿蒙桌面（后台触发 `operation 2` 解绑 IME） |
| 11. 从桌面切回 `Packing List` | `v3_11_returned_home_draft.jpeg` | 键盘已干净收起，**草稿 `计` 完整保留且未误提交**，两条已存记录完整 |
| 12. 点输入框继续输入 | `v3_12_draft_continued.jpeg` | 键盘正常重开，续输为 `计素` |
| 13. 按键盘 `完成` 提交第 3 条 | `v3_13_submit3_done.jpeg` | 第 3 行 `⭕ 计素` 立即实时渲染，列表为 `☑️ 计算的`、`⭕ 计算`、`⭕ 计素` |
| 14. `aa force-stop` 后冷重启 | `v3_14_cold_restart.jpeg` | 新 PID `20935` 冷启后完整恢复 `☑️ 计算的`、`⭕ 计算`、`⭕ 计素` |

### 2. GPU / 内存有界性（同 PID `20876`）

对比 `artifacts/chinese-submit-flow-20261205/e2e-v3/gpumem_before.txt`（仅 `Packing List` 冷启）与 `gpumem_after.txt`（完成全部中文录入、退格、切换 `Controls Demo` 与桌面切回之后）：

- `vulkan image`：**`134,217,728` B -> `134,217,728` B**（始终 2 个 64 MiB VMA 块，零图像泄漏）
- `vulkan buffer`：**`67,108,864` B -> `67,108,864` B**（始终 1 个 64 MiB VMA 块）
- `GL` PSS：`203,480 kB -> 273,032 kB`（增量对应启动第二个应用 `Controls Demo` 新增的 1 个 64 MiB `vulkan default device` 块）
- `Graph / Dma`：`42,900 kB -> 85,800 kB`（2 个客体应用各 42.9 MB）

### 3. `.onSubmit` 精确单次触发对照（`KeyboardProbe`）

在 `runtime-v2`（与 `runtime-v3` 共享完全相同的 `scene_events.cpp` / `AppRunner.ets`）的 `KeyboardProbe` 真机验证中（`artifacts/chinese-submit-flow-20261205/v2_kp2_dismiss_ok.jpeg`、`v2_kp3_submit1_ok.jpeg`、`v2_kp4_submit2_ok.jpeg`）：
- 普通收起键盘：`Submits: 0`（不误提交）；
- 连续两次按键盘 `完成`：`Submits: 0 -> 1 -> 2`（日志确认 `registered=0x22000 sent=0x2000`）。
在 `runtime-v3` 的 `Packing List` 中，两次按键盘 `完成`（`v3_03`、`v3_13`）各只新增 1 条记录，切桌面收起（`v3_10`/`v3_11`）未误提交草稿 `计`，表现一致。

### 4. 本地回归测试

- `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib`：**331 passed; 0 failed; 4 ignored**
- `RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --bin harmonios`：**63 passed; 0 failed; 0 ignored**
- `RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py`：**scene 0 / 1 / 2 全部零像素差异通过**

---

## 尚未验证 / 后续待办

- 中文输入法内联组合态（marked text 预编辑下划线）、光标移动与文本选区编辑尚未系统验收。
- `UIWindowLayer` 保持附着后，对 `NavigationStack` 重复推进与逐层返回的正文渲染改善尚未在真机复测。
- `SamplerWatchdog` 线程局部 `CurrentSession().scenePaints` 误报告警待改为跨线程共享计数。
