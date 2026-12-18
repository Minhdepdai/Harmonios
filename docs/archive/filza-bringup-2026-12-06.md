# Filza 4.0.2（`Filza_NoURLScheme_4.0.2.ipa`）安装、启动与全链路排障研发记录（2026-12-06）

## 1. 背景与目标

在 MRT-AL10（`10.0.0.140:37269`）上安装并运行真实第三方 iOS 越狱/文件管理器应用 `artifacts/Filza_NoURLScheme_4.0.2.ipa`（`com.tigisoftware.Filza000`，安装模块 `guest_filza_d39e15cf` / `Guest_0442ebd2Ability`），完整排查并修复其在转换安装、冷启动、UI 图标渲染、模态 Sheet 安全区、文件目录浏览、工作线程稳定性、Tab 切换及内置语法高亮文本编辑器等全链路遇到的所有问题。

---

## 2. 逐项排障与根因修复

### 2.1 经典 `LC_DYLD_INFO_ONLY` / `LC_DYLD_INFO` 重定位解码（iOS 9–14 二进制支持）
- **现象**：`harmonios install` 在 `pack-macho` 阶段失败，报错 `Error: class list is not local rebase`。
- **根因**：Filza 4.0.2 为经典 ARM64 Mach-O（使用 `LC_VERSION_MIN_IPHONEOS (0x25)` 与 `LC_DYLD_INFO_ONLY (0x80000022)` 字节码而非 iOS 15+ `LC_DYLD_CHAINED_FIXUPS`），原有 `macho::fixups::parse` 仅解析 chained fixups。
- **修复**：
  - [runtime/src/macho.rs](../runtime/src/macho.rs)：解析 `LC_VERSION_MIN_IPHONEOS (0x25)` 与 `DyldInfoData`（`rebase`/`bind`/`weak_bind`/`lazy_bind`/`export`）。
  - [runtime/src/macho/fixups.rs](../runtime/src/macho/fixups.rs)：实现 `parse_legacy_dyld_info`（完整解码 rebase/bind/lazy_bind ULEB/SLEB 字节码，处理同槽位覆盖并补齐单测 `legacy_dyld_info_decodes_rebase_bind_and_lazy_bind`）。

### 2.2 Bundle 隐藏点文件过滤与 3,016 文件缓存复用
- **现象**：打包时 HarmonyOS `restool` 静默剔除 `.DS_Store`、`..fish` 等点文件导致运行时报 `Missing rawfile`；冷启动每次重复拷贝 Filza 3,016 个 bundle 文件耗时过长。
- **修复**：
  - [tools/converter/src/toolkit/fixtures.rs](../tools/converter/src/toolkit/fixtures.rs)：在 `collect_files` 中跳过 `.` 开头的隐藏文件。
  - [templates/apphost/src/main/ets/pages/AppRunner.ets](../templates/apphost/src/main/ets/pages/AppRunner.ets)：为 bundle 释放新增 `.hm-bundle-marker` 标记缓存，二次启动直接复用。

### 2.3 经典 `UIApplicationDelegate`（Pre-UIScene）启动路径
- **现象**：Filza 不使用 `UIApplicationSceneManifest` / `UISceneDelegate`，冷启动后卡在 `window=0x0`。
- **修复**：[native/platform/execution_probe/scene.cpp](../native/platform/execution_probe/scene.cpp) 在经典 App 路径下依次调用 `application:willFinishLaunchingWithOptions:`、`application:didFinishLaunchingWithOptions:`，将应用创建的 `UIWindow` 通过 `setWindowScene:` 挂载到宿主场景，调用 `applicationDidBecomeActive:`，并对 `PublishGuestVisibility` 加 `sigsetjmp` 保护。

### 2.4 `/var/mobile` 与 `/private/var/mobile` 可写家目录映射
- **现象**：Filza 默认打开 `/var/mobile/Documents` 返回 `ENOENT`，无法浏览用户目录。
- **修复**：[native/platform/guest_files.cpp](../native/platform/guest_files.cpp) 与 [runtime/src/darwin/files.rs](../runtime/src/darwin/files.rs) 将 `/var/mobile`、`/private/var/mobile`（及其 `Documents`/`Library`）映射至应用可写 `dataRoot`。

### 2.5 底部工具栏与全部 PNG 图标不可见（核心修复）
- **现象**：Filza 启动后文字正常，但底部 5 个工具栏图标、排序栏图标、文件夹图标、文档图标、`(i)` 信息图标与 Favorites 图标全部透明不可见。
- **根因**：
  1. `ImageIO` PNG 解码器通过 `mmap(NULL, 0x8000, PROT_READ|PROT_WRITE, MAP_SHARED|MAP_ANON|MAP_UNIX03, 0x46000002 /* VM_MEMORY_IMAGEIO | VM_FLAGS_PURGABLE */, 0)` 申请像素缓冲区，但 [runtime/src/darwin/memory.rs](../runtime/src/darwin/memory.rs) 此前将所有 `MAP_SHARED` 直接以 `ENOTSUP (45)` 拒绝，导致 `CGDataProviderCopyData` 对全部 PNG 返回 `NULL`。
  2. [native/platform/execution_probe/scene_refresh.cpp](../native/platform/execution_probe/scene_refresh.cpp) 中 `PrepareGuestImageLayer` 将 1 通道 `kCGImageAlphaOnly (7)` 模板图绘制到 `DeviceRGB` RGBA 上下文，使 RGB 填黑导致着色的模板图标变黑。
- **修复**：
  - [runtime/src/darwin/memory.rs](../runtime/src/darwin/memory.rs)：允许匿名 `MAP_SHARED | MAP_ANON` 经 `vm_map` 分配（并透传 `fd` 中的 `VM_FLAGS_PURGABLE` 标志，仍拒绝可写文件映射 `MAP_SHARED`），新增单测 `shared_anonymous_mmap_supports_imageio_purgeable_buffers`。
  - [native/platform/execution_probe/scene_refresh.cpp](../native/platform/execution_probe/scene_refresh.cpp)：对 `kCGImageAlphaOnly (7)` 保持单通道 alpha 上下文翻转行方向。

### 2.6 模态 Sheet（Settings / Favorites）越过状态栏与安全区缺失修复
- **现象**：打开 Filza `Preferences`（设置页）或 `Favorites` 弹窗时，Sheet 顶部顶到屏幕状态栏下方（`y = 0`），无顶部安全区且 `UIDimmingView` 布局错位。
- **根因**：安全区此前仅通过 `[rootViewController setAdditionalSafeAreaInsets:]` 施加，`FBSScene` 的 `UIApplicationSceneSettings`（`safeAreaInsetsPortrait`、`peripheryInsets`、`statusBarAvoidanceFrame`、`frame`）仍全为 `0`，因此 `UIWindow.safeAreaInsets == 0`，`UIPageSheetPresentationController` 按无安全区计算 Sheet 顶边。
- **修复**：
  - [native/platform/execution_probe/scene_runtime.cpp](../native/platform/execution_probe/scene_runtime.cpp)、[scene.h](../native/platform/execution_probe/scene.h)、[scene.cpp](../native/platform/execution_probe/scene.cpp)：新增 `PublishGuestSafeArea`，在连接 scene 前将 `frame`、`interfaceOrientation = 1`、`safeAreaInsetsPortrait`、`peripheryInsets`、`statusBarAvoidanceFrame` 写入 `FBSScene` settings。
  - [native/platform/execution_probe/scene_events.cpp](../native/platform/execution_probe/scene_events.cpp)、[scene_render.cpp](../native/platform/execution_probe/scene_render.cpp)：`ReapplyGuestSafeArea` 与渲染同步路径在设置 `additionalSafeAreaInsets` 前减去已生效的 `window.safeAreaInsets`，避免重复叠加。
- **实测日志**：`Guest scene safeArea: requested=(48.0,0.0,28.0,0.0) size=(363.4,817.1) readback=(48.0,0.0,28.0,0.0)`、`Applied guest safe area: win=(48.0,28.0,0.0,0.0) additional=(0.0,0.0,0.0,0.0)`。

### 2.7 含普通文件目录崩溃（`NSByteCountFormatter`）与 Tabs 按钮崩溃（Mach Trap `-38`）
- **现象 1**：浏览含普通文件的目录（如 `/`）时，`+[NSByteCountFormatter stringFromByteCount:countStyle:]` 因极简 sysroot 缺少 `Foundation.framework/Formatter.loctable` 传入 `nil` 格式串抛 `NSInvalidArgumentException`。
- **修复 1**：[native/platform/execution_probe/scene_runtime.cpp](../native/platform/execution_probe/scene_runtime.cpp) 新增 `InstallGuestByteCountFormatterFallback`（仅在 `Formatter.loctable` 缺失时启用十进制/二进制字节大小格式化）。
- **现象 2**：点击右下角 Tabs 按钮触发未实现的 Mach trap `-38`（`semaphore_timedwait_trap`），以 `dyld-needs-darwin-call` 终止。
- **修复 2**：[runtime/src/darwin/semaphore.rs](../runtime/src/darwin/semaphore.rs) 实现 `-38`（`semaphore_timedwait_trap`，支持 `0,0` 立即超时返回 `KERN_OPERATION_TIMED_OUT (49)`、定时等待与非法 `nsec` 返回 `4`）及 `-34`（`semaphore_signal_all_trap`）。

### 2.8 Workqueue `pthread_t was corrupted` 与宿主 `x18` 破坏根治
- **现象**：后台工作线程偶现 `Deferred kevent failed: result=0x2`，随后在多目录切换或 `bsdthread_create` 后持续触发 `abort_with_payload: reason='pthread_t was corrupted'` 及 `BUG IN LIBDISPATCH: Lingering DISPATCH_WLH_ANON`（`brk #1`），导致主线程界面卡死。
- **根因（3 重叠加）**：
  1. [native/platform/execution_probe/workers.cpp](../native/platform/execution_probe/workers.cpp) 原将 `eventList` 放在 `self - 72`（紧贴 `struct _pthread` 之下仅 72 字节）；当 `libdispatch` 一次写回 2 个及以上延迟 `kevent_qos_s`（≥ 128 字节）时直接越界覆盖 `self->sig`（实测 `sig=0xffffffffffffff03`），永久破坏 `pthread_t` 签名。
  2. [native/platform/execution_probe/darwin_dispatch.cpp](../native/platform/execution_probe/darwin_dispatch.cpp) 在延迟 kevent 返回良性 `ENOENT (2)` / `ESTALE (70)` 时未停驻 worker；且 `workers.cpp` 仅在 `workloopUpcall` 清理 `TSD+216`（`DISPATCH_WLH_ANON = ~3`），未覆盖异常退出后的匿名/manager upcall。
  3. [native/platform/execution_probe/scene.h](../native/platform/execution_probe/scene.h) 中 `GuestSceneCalls` 在调用 `selector()` / `lookupSelector()`（内部 `std::unordered_map::emplace` 触发 musl `malloc` 破坏 `x18`）之前才调用 `SyncCurrentGuestX18()`，导致首次在 worker 线程回调客体 ObjC 时带着脏 `x18` 进入客体代码。
- **修复**：
  - [native/platform/execution_probe/workers.cpp](../native/platform/execution_probe/workers.cpp)：将 `eventList` 预留整页空间（`self - 0x1000`，`sp = eventList - 0x100`）；对所有 upcall 统一清理残留的 `DISPATCH_WLH_ANON`；仅在 `workerParked == true` 时置 `initialized = true`。
  - [native/platform/execution_probe/darwin_dispatch.cpp](../native/platform/execution_probe/darwin_dispatch.cpp)：良性 `ENOENT (2)` / `ESTALE (70)` 仍正常停驻 worker；`SyncCurrentGuestX18()` 增加 `guestTsdCache.process == activeProcess` 校验。
  - [native/platform/execution_probe/scene.h](../native/platform/execution_probe/scene.h) 与 [jsvm_bridge.cpp](../native/platform/execution_probe/jsvm_bridge.cpp)：在每次真正调用客体 ObjC 运行时函数或已解析 `IMP` **之前瞬间** 调用 `SyncCurrentGuestX18()`。

### 2.9 内置代码/JSON 查看器（`HHighlightr` + 鸿蒙 JSVM V8 扩展 + 缺失字体回退）
- **现象 1**：点击 `/cache-data.pack.json` 时，Filza 的 `HHighlightr` 在 `+[JSValue valueWithNewObjectInContext:]` 处发生 `JavaScriptCore + 0xf8d20` SIGSEGV（空 `_m_context`）。
- **修复 1**：[native/platform/execution_probe/jsvm_bridge.cpp](../native/platform/execution_probe/jsvm_bridge.cpp) 为 `HMJSVMValue` 引入 `JSVM_Ref` 活引用与生命周期回收（`HookJSContextDealloc` 在 `DestroyEnv` 前统一释放关联引用），新增桥接：
  - `JSValue` 元类工厂：`valueWithNewObjectInContext:`、`valueWithNewArrayInContext:`、`valueWithObject:inContext:`、`valueWithBool/Double/Int32/UInt32/Null/UndefinedInContext:`；
  - `JSContext`：`globalObject` 及支持解包活 `JSVM_Ref` 的 `setObject:forKeyedSubscript:`；
  - `HMJSVMValue`：`objectForKeyedSubscript:`、`setObject:forKeyedSubscript:`、`objectAtIndexedSubscript:`、`setObject:atIndexedSubscript:`、`valueForProperty:`、`setValue:forProperty:`、`hasProperty:`、`invokeMethod:withArguments:`、`callWithArguments:`，以及惰性 `toObject`/`toArray`/`toDictionary` 转换。
- **现象 2**：语法高亮文本编辑器成功打开（682,553 字节 `highlight.min.js` 经鸿蒙 V8 `JSVM 14.4.258.16` 约 61 ms 完成编译执行），但因 Filza 编辑器请求的 `Menlo-Regular` / `Menlo-Bold` 不在极简 sysroot 中，CoreText 将字符全部渲染为 `.LastResort` `[?]` 豆腐块。
- **修复 2**：[native/platform/execution_probe/session_state.h](../native/platform/execution_probe/session_state.h) 与 [scene_render.cpp](../native/platform/execution_probe/scene_render.cpp) 增补 `UIFont` `+fontWithName:size:`、`+fontWithDescriptor:size:`、`+monospacedSystemFontOfSize:weight:` 钩子，通过 `CTFontCopyGraphicsFont` + `CGFontCopyPostScriptName`（检测 `.LastResort`）及非图标/Emoji 字体的 `CTFontGetGlyphWithName(font, "A") == 0` 精确识别缺失字体文件并平滑回退至已绑定的 `SFUI` + `PingFangSC` 系统字体。

---

## 3. 真机验收与回归证据（MRT-AL10 `10.0.0.140:37269`）

- **最终构建产物**：
  - Runtime HSP：`artifacts/filza-20261206/runtime-filza22/runtime-1000041.hsp`（SHA-256 `df9e279174bdab2a58c6871e080844f6cb8a3caece3767fc242a613721df7933`）
- **Filza 4.0.2 全流程实机验收**：
  - 底部 5 图标、排序栏、蓝色文件夹、文档图标、`(i)` 图标与文件大小（`1 KB`、`2.33 GB`、`285 bytes`）清晰渲染：`artifacts/filza-20261206/screens/filza_v19_root.jpeg`
  - `Preferences` 设置页与 `Favorites` 收藏夹模态 Sheet 均准确停留在状态栏底部安全区以下，点击 `Done` 正常关闭：`artifacts/filza-20261206/screens/filza_v20_settings.jpeg`、`filza_v16_fav.jpeg`
  - 右下角 Tabs 按钮 3D 透视多标签页与倒计时弹框正常渲染，零崩溃：`artifacts/filza-20261206/screens/filza_v20_tabs.jpeg`
  - 点击 `/cache-data.pack.json` 触发 `HHighlightr` 经鸿蒙 V8 `JSVM 14.4.258.16` 61 ms 编译执行 `682,553` 字节 `highlight.min.js`，内置文本编辑器清晰展示行号 1–10 与完整 JSON 内容，零 `pthread_t was corrupted` / 零崩溃：`artifacts/filza-20261206/screens/filza_v22_json.jpeg`
- **跨应用真机回归与本地单测**：
  - `WebKitProbe`（`guest_webkit_probe_a8d6e5c1`，`runtime-filza22`）：冷启动首屏 1.0x 清晰渲染 HTML/CSS 卡片、`WKScriptMessageHandler` 与 `evaluateJavaScript` 均正常，`JSVM` 输出 `fib24=46368,pSum=593823,scaled=20993 (lp=2999, 11ms)`（`artifacts/filza-20261206/screens/reg_webkit_v22.jpeg`）。
  - `NavigationStackPath`（`guest_navigationstack_1a7a96f1`，`runtime-filza22`）：实测 `push-detail-1`、`system-back`（`102.2 FPS`）、`push-detail-1-again`、`push-detail-2` 与 `push-three-at-once` 页面渲染、导航栏安全区及真蓝色 `<` 返回箭头全部正确（截图 `artifacts/filza-20261206/nav-regression-v22/push-detail-2.jpeg`、`nav-regression-v22-3pages/push-three-at-once.jpeg`）；注：修复 `kCGImageAlphaOnly` 后真蓝 `<` 返回箭头使 `tesseract` 在 `< Detail 1`/`< Detail 2` 行首偶发识别为 `<€`（现有 `tools/benchmark_navigation_interaction.py:49` 仅归一化 `('€', '‹')`，未包含 `'<€'`），故自动化脚本在 OCR 校验处中止，页面本身无视觉或交互回归。
  - 本地单测：
    - `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib`：**350 passed, 0 failed**（4 ignored，含新增 `legacy_dyld_info_decodes_rebase_bind_and_lazy_bind`、`shared_anonymous_mmap_supports_imageio_purgeable_buffers` 与 `semaphore` 单测）。
    - `RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --bin harmonios`：**64 passed, 0 failed**（8 ignored）。
    - `RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py`：**3/3 scenes passed**（0 像素差异）。
  - 磁盘空间检查：构建清理后剩余 `67 GiB`（远高于 `8 GiB` 底线）。

---

## 4. 续接修复：`NavigationStack` 长按返回历史菜单、Filza 返回键消失/闪烁、Info 崩溃与崩溃日志页（`runtime-filza26`）

### 4.1 崩溃日志采集 + 应用内可复制崩溃日志页（不再无响应或直接退回桌面）
- **现象**：Guest 进程异常退出后 `AppRunner.ets` 从未检查 `state.finished`，导致 `XComponent` 永久停帧假死；`ObserveSceneException` 在捕获首个已处理 ObjC 异常（如 Filza 授权检查异常 `name=Filza`）后解除钩子且不再重装，后续真实未捕获异常无法采集。
- **修复**：
  - `native/platform/execution_probe/session_state.h` 与 `scene_runtime.cpp`：在 `GuestSessionState` 增设线程安全的 `lastExceptionName`/`lastExceptionReason`/`lastExceptionFrames` 缓冲；`ObserveSceneException` 补齐 `GuestX18Guard` + `SyncCurrentGuestX18()`，每次记录后重新安装 `InstallExceptionObserver()`，避免已捕获异常屏蔽后续真实崩溃。
  - `native/platform/guest_registry.cpp`：Guest 根线程非正常结束时（合并 `signal`/`sceneSignal` 与 `faultPc`/`sceneFaultPc`），生成结构化 JSON 崩溃报告写入 `<filesDir>/crash-logs/crash-<ts>-<bundleId>.json` 与 `latest-crash.json`，输出 `HarmoniosCrash` hilog，并在 `hm_guest_registry_state` 暴露 `crashed`/`crashSummary`/`crashLogPath`/`crashExceptionName`/`crashExceptionReason`。
  - `templates/apphost/src/main/ets/pages/AppRunner.ets`（同步重打包 `guest_filza_d39e15cf` 与 `guest_navigationstack_1a7a96f1`）：将状态轮询调整为 400 ms（hilog 仍 2000 ms 节流），检测到 `finished && !stopRequested` 后立即停止定时器与渲染会话，**留在应用内展示可滚动的崩溃日志页**（含格式化完整 JSON、Toast 提示、支持 `@kit.BasicServicesKit` `pasteboard` 一键「复制日志」与主动「退出应用」按钮，不再自动返回桌面）。

### 4.2 `NavigationStack` 左上角返回键长按历史菜单修复
- **现象**：在 `NavigationStackPath` 压入 3 页后长按 `< Detail 2` 立即触发 `SIGSEGV`（`cache + 0x148007780`），修复桩后继续卡死在 Mach 信号量等待（`machSemaphoreQueued=1`）。
- **双根因与修复**：
  1. `libhm_ioscache.so` 省略了 subCache 33 `objc_msgSend$` 桩区间（`0x148000000..0x14801c000`），`libswiftQuartzCore` 的 `NSValue.init(caTransform3D:)` 恰好调用 `cache + 0x148007780`（实测验证为实例方法 `-[NSPlaceholderValue initWithBytes:objCType:]`，及同库 `0x148004e20` `objCType`、`0x148007770` `getValue:size:`）。在 `scene_runtime.cpp` `CacheGuestStubSelectors` 经 `_dlsym(RTLD_DEFAULT, "objc_msgSend")` 预缓存 `objc_msgSend` 与 3 个 selector，`signal.cpp` 异步信号安全改写 `x1` 与 `pc` 直接恢复执行。
  2. `workers.h` / `workers.cpp` 虽声明 `DynamicSlots = 32`，但仅启动了 **1 条** `dynamicHost` 线程；UIKit 启动期常驻动态 pthread 占满该线程后，长按菜单触发的第二条 `bsdthread_create` 永远无法启动，导致主线程永久死等 Mach 信号量。扩容为 8 条并发 `dynamicHosts[8]`（加 `dynamicMutex` 保护共享诊断状态）。
- **真机验收**：`NavigationStackPath` 长按 `< Detail 2` 清晰弹出原生 iOS 历史菜单（`Detail 2` / `Detail 1` / `Home`，见 `artifacts/filza-20261206/screens/v26/v26_nav_holding.jpeg`），松手立即跳转 `Detail 2`（`v26_nav_released.jpeg`），零卡死、零崩溃。

### 4.3 Filza 左上角返回按钮消失/闪烁修复
- **现象**：Filza 冷启动（`Documents`）左上角 `< mobile` 不可见（点击仍可响应返回），滚动列表时 `< /` 闪烁消失，点击列表空白区后 `< var` 彻底消失。
- **根因**：`HarmoniosNavBar` 子层树对比证实，`_UIButtonBarButton` 内部子视图 `_UIBackButtonMaskView` 挂载了 `compositingFilter = 0x6077e3e320`（`destinationOut`）。Filza 启用 `UIDesignRequiresCompatibility` 后 `UsesFlatAppearance` 为 `false`，跳过 `PrepareFlatLayer`，导致该 `compositingFilter` 保留；当 `_UINavigationBarContentView` 稳定进入 `masksToBounds = YES` 时，本地 `CARenderer`/Vulkan 路径将整个返回按钮离屏组合层丢弃为空白，而在过渡动画期临时显现，表现为「一闪一闪」。
- **修复**：`scene_refresh.cpp` 在 `displayTree` 中无条件中和 `_UIBackButtonMaskView`（清除 `compositingFilter` 并设为 `hidden = YES`），同时将导航栏子层上的 `layer.mask` 纳入 `ScopedCellMaskGuard` 渲染期临时解绑保护。
- **真机验收**：对 Filza 执行冷启动（`cold_docs`）、点击空白处、返回 `mobile`、滚动 6 帧与再次点击空白处共 10 帧像素抽检，左上角返回按钮蓝色像素 `2370`/`1331` 全程 **100% 恒定零掉帧**（`v26/filza_cold_docs.jpeg`）。

### 4.4 Filza `(i)` 文件信息页崩溃修复与其余功能验证
- **现象**：点击 `(i)` 在 `-[FileAttributes reloadAttributes]` 抛 `NSInvalidArgumentException`（`objects[1]` 为 `nil`），反汇编确认为极简 sysroot 缺失 ICU/locale 数据导致 `-[NSDateFormatter stringFromDate:]` 返回 `nil`。
- **修复**：`scene_runtime.cpp` 与 `scene.cpp` 新增 `InstallGuestDateFormatterFallback`，swizzle `-[NSDateFormatter stringFromDate:]` 与 `+[NSDateFormatter localizedStringFromDate:dateStyle:timeStyle:]`，先调用 Apple 原实现，仅在非空 `NSDate *` 返回 `nil` 时用 `timeIntervalSince1970` + `localtime_r` 按 `dateStyle`/`timeStyle` 格式化回退。
- **真机验收**：
  - 点击 `Documents` 的 `(i)` 清晰打开 `FileAttributes` 页，完整显示 `Size: 0 B` 及 `LAST MODIFICATION`（`Date: Dec 06, 2026`、`Time: 00:51:32`，见 `v26/filza_info_scrolled.jpeg`）。
  - `Favorites -> Music library` 打开 `Name / Artist / Album` 界面且后台 worker 异常不影响主线程存活（`v26/filza_crash_ui.jpeg`）。
  - 崩溃日志页真机实测（`v24/v24_nav_longpress.jpeg`）：展示异常名称与原因、日志文件路径、可滚动完整 JSON 及「复制日志」「退出应用」按钮，未自动退回桌面。
  - **已知待续观察点**：连续关闭一个模态 Sheet（如 `FileAttributes` 点 `Done`）后 1 秒内立即弹出另一个模态 Sheet（`Favorites`）时，偶发旧 `UIDimmingView` 拦截触摸，留待后续单列排查（不计为已修复）。
- **最终产物与回归证据（`runtime-filza26`，SHA-256 `75b1683b12444d2ff6145474edba6b9b7dd884bc70bc1dc10e58795f02fc3c36`）**：
  - `WebKitProbe` 真机回归通过（`v26/v26_webkit_reg.jpeg`：`Status: Loaded (#1)`、`JS: JS=1`、`JSVM: fib24=46368,pSum=593823,scaled=20993 (lp=2999, 16ms)`）。
  - 修复 `native/platform/guest_files.cpp` 未使用常量 `kDataHome` 编译告警（`-Werror,-Wunused-const-variable`）。
  - 清理中间构建目录 `runtime-filza22..25` 后磁盘剩余 `62 GiB`。
