# WebKit（ArkWeb）与 JavaScriptCore（鸿蒙 JSVM V8 JIT）双桥接研发记录（2026-12-06）

## 1. 背景与架构决策

在鸿蒙（HarmonyOS / OpenHarmony）真机上运行 iOS `WebKit.framework` 与 `JavaScriptCore.framework` 面临两个根本性平台约束：
1. **鸿蒙不允许普通应用映射可写可执行（RWX / `MAP_JIT`）内存**：因此 iOS 侧的 `JavaScriptCore` JIT 与依赖 `WebContent` / `Network` / `GPU` 独立 XPC 进程的 WebKit2 多进程架构均无法在应用沙箱内原生启用 JIT 或拉起 Apple XPC 子进程。
2. **鸿蒙系统自身提供了带系统级 JIT 授权的两套原生能力**：
   - **`@kit.ArkWeb`（`Web` 组件 + `WebviewController`）**：系统级 Chromium Blink + V8 引擎，具备原生硬件加速渲染、系统级 V8 JIT、原生网络栈/HTTPS/Cookie、原生手势滚动与音视频解码。
   - **鸿蒙原生 `JSVM`（`libjsvm.so` / `<ark_runtime/jsvm.h>`）**：系统独立 V8 引擎（MRT-AL10 实测 `engine=v8 version=14.4.258.16 api=1`），具备系统级 JIT（`JSVM_JIT_MODE_EXPECTED`）、WebAssembly（`JSVM_WASM_OPT_HIGH`）与字节码缓存（`OH_JSVM_CreateCodeCache`）。

因此采用**双桥接架构**：
- **`WKWebView` ↔ 鸿蒙原生 `ArkWeb`**：在宿主 `AppRunner.ets` 的 `XComponent` 上方按 `WKWebView` 实时窗口坐标（`vp`）叠放原生 `Web` 组件，双向桥接 `loadHTMLString` / `loadRequest` / `loadFileURL` / `evaluateJavaScript` / `WKScriptMessageHandler`（`window.webkit.messageHandlers.<name>.postMessage`）/ `WKNavigationDelegate` / 导航历史与只读状态属性（`title`/`URL`/`canGoBack`/`canGoForward`/`isLoading`）。
- **独立 `JavaScriptCore`（`JSContext` / `JSVirtualMachine` / `JSValue`）↔ 鸿蒙原生 `JSVM`**：运行时动态 `dlopen("libjsvm.so")` 并接管 `JSVirtualMachine` / `JSContext` 构造与求值，直接以鸿蒙 V8 `JSVM` 承载脚本编译执行与全局变量读写，彻底绕过 Apple `JSC::VM::create()`（无 `MAP_JIT` 冲突、无 Gigacage 浪费），并通过 `JSValue` 动态子类 `HMJSVMValue` 返回 Swift/ObjC 兼容值。

---

## 2. WebKit.framework / WTF / bmalloc 启动期 4 个 Darwin/VM 阻塞点修复

搭建 SwiftUI 探针 [probes/WebKitProbe/WebKitProbe.swift](../probes/WebKitProbe/WebKitProbe.swift) 并在 MRT-AL10（`10.0.0.140:37269`）上逐步排障，修复了 `WebKit.framework` 与 `WTF`/`bmalloc` 初始化期间暴露的 4 个底层缺失：

1. **`WTF::pageSize()` `PageBlock.cpp:64` 崩溃（`brk #0xbb08`）**
   - 根因：`sysconf(_SC_PAGESIZE)` 依赖 BSD `sysctl`（`202`）查询 `CTL_HW/HW_PAGESIZE` 及 `sysctlbyname`（`274`），此前均未实现导致返回 `-1`。
   - 修复：在 [runtime/src/darwin/sysctl.rs](../runtime/src/darwin/sysctl.rs) 与 [runtime/src/darwin.rs](../runtime/src/darwin.rs) 实现 `CTL_HW`（`HW_PAGESIZE=16384`、`HW_MEMSIZE=6GiB`、`HW_NCPU`、`hw.optional.*`）、`CTL_KERN` 及 BSD syscall `274`（`sys_sysctlbyname`）。
2. **`WTF::makePagesFreezable` `WTFConfig.cpp:116` 失败**
   - 根因：`mach_vm_map`（MIG `4811`）传入 `flags = 0x4080`（`VM_FLAGS_OVERWRITE | VM_FLAGS_PERMANENT`）对 `dataPager` 内的 `&g_wtfConfig` 做固定地址覆写，被 `hm_guest_vm_map` 拒绝。
   - 修复：在 [native/platform/cache_image.cpp](../native/platform/cache_image.cpp)（`hm_guest_vm_map`）接受 `(userFlags & ~0x80U) == 0x4000` 并允许覆写 `dataPager` 页（`MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS` + `dataPager.MarkLoaded`），同时在 `VM_FLAGS_ANYWHERE` 上接受 `RANDOM_ADDR`/`PERMANENT`（`0x88`）。
3. **`bmalloc` `host_info(HOST_BASIC_INFO)` MIG `200` 失败**
   - 根因：`HostSubsystem` 仅处理了 `flavor == 5`（`HOST_PRIORITY_INFO`），且 `MigReply::Buffer` 上限为 72 字节，装不下 88 字节的 `HOST_BASIC_INFO` 应答。
   - 修复：在 [runtime/src/mig/message.rs](../runtime/src/mig/message.rs) 新增 `MigReply::LargeBuffer`、在 [runtime/src/darwin/ipc.rs](../runtime/src/darwin/ipc.rs) 支持长缓冲区回写，并在 [runtime/src/mig/interfaces/host.rs](../runtime/src/mig/interfaces/host.rs) 实现 `HOST_BASIC_INFO (1)`、`HOST_SCHED_INFO (3)` 与 `HOST_CAN_HAS_DEBUGGER (11)`。
4. **`WTF::permanentlyFreezePages` `WTFConfig.cpp:236` 失败**
   - 根因：`mach_vm_protect` 传入 `setMaximum=1` 时返回 `KERN_NOT_SUPPORTED (46)`。
   - 修复：在 [native/platform/cache_image.cpp](../native/platform/cache_image.cpp)（`hm_cache_vm_protect`）支持 `setMaximum != 0` 并同步更新页面 `mprotect` 权限。

---

## 3. 双桥接实现细节与踩坑恢复

### 3.1 `WKWebView` ↔ 鸿蒙原生 `ArkWeb`
- **Native / ObjC Swizzle 层**：[native/platform/execution_probe/webkit_bridge.h](../native/platform/execution_probe/webkit_bridge.h)、[webkit_bridge.cpp](../native/platform/execution_probe/webkit_bridge.cpp)
  - 拦截 `WKUserContentController`（`addScriptMessageHandler:name:`、`addScriptMessageHandler:contentWorld:name:`、`removeScriptMessageHandlerForName:`）与 `WKWebView`（`initWithFrame:configuration:`、`dealloc`、`loadHTMLString:baseURL:`、`loadRequest:`、`loadFileURL:allowingReadAccessToURL:`、`evaluateJavaScript:completionHandler:`、`evaluateJavaScript:inFrame:inContentWorld:completionHandler:`、`reload`/`goBack`/`goForward`/`stopLoading`/`title`/`URL`/`canGoBack`/`canGoForward`/`isLoading`）。
  - 在 [scene.cpp](../native/platform/execution_probe/scene.cpp) 中于 `scene:willConnectToSession:options:` 前安装钩子，确保 SwiftUI 首次 `makeUIView` 即被接管；在 [scene_refresh.cpp](../native/platform/execution_probe/scene_refresh.cpp) 同步窗口坐标 `SyncWebViewGeometries`；在 [scene_events.cpp](../native/platform/execution_probe/scene_events.cpp) 派发来自 ArkWeb 的 `didStart`/`didFinish`/`didFail`/`evalResult`/`scriptMessage`。
- **NAPI 通道**：[native/platform/guest_registry.h](../native/platform/guest_registry.h)、[guest_registry.cpp](../native/platform/guest_registry.cpp)、[harmonios/src/main/cpp/napi_init.cpp](../harmonios/src/main/cpp/napi_init.cpp) 导出 `pollGuestSessionWebViews` 与 `postGuestSessionWebViewEvent`。
- **ArkTS 宿主层**：[templates/apphost/src/main/ets/pages/AppRunner.ets](../templates/apphost/src/main/ets/pages/AppRunner.ets) 与 `Index.d.ts`
  - 以 `@Observed class HostWebViewOverlay` + `@Component struct HostWebViewItem` 渲染 `Web` 组件，避免更新几何位置时销毁重建实例。
  - 通过 `.javaScriptProxy({ object: this.proxy, name: '__hmBridge', methodList: ['post'], controller })` + 自动注入 `window.webkit.messageHandlers.<name>.postMessage` shim（`loadHtml` 直接注入 `<head>`，`loadUrl` 在 `onPageBegin`/`onPageEnd` 注入）实现双向 JS 通信。

### 3.2 `JSContext` ↔ 鸿蒙原生 `JSVM`（V8 14.4.258.16）
- **Native 层**：[native/platform/execution_probe/jsvm_bridge.h](../native/platform/execution_probe/jsvm_bridge.h)、[jsvm_bridge.cpp](../native/platform/execution_probe/jsvm_bridge.cpp)
  - 首次加载时 `dlopen("libjsvm.so")` + `OH_JSVM_Init(nullptr)` + `OH_JSVM_GetVMInfo`。
  - 接管 `JSVirtualMachine` (`init`/`dealloc`) 与 `JSContext` (`init`/`initWithVirtualMachine:`/`evaluateScript:`/`evaluateScript:withSourceURL:`/`setObject:forKeyedSubscript:`/`objectForKeyedSubscript:`/`exception*`/`name`/`dealloc`)，动态注册 `JSValue` 子类 `HMJSVMValue`，直接以线程安全 C++ 表维护值对象与生命周期（`retain`/`release`/`autorelease`）。

### 3.3 实机联调中发现并修复的 5 个问题
1. **Apple `-[JSContext init]` 触发 `0x16fe00000` 段错误阻塞首帧**：调用 Apple 原生 `JSContext init` 会进入 `JSC::VM::create()` 访问保留地址 `0x16fe00000`。解决：直接接管 `JSVirtualMachine`/`JSContext` 的 `init`/`dealloc` 改调 `NSObject` 对应 IMP，完全由鸿蒙 `JSVM` 承载 `JSContext` 与 `HMJSVMValue`。
2. **`ArkWeb` 初始 `src: 'about:blank'` 覆盖首次 `loadData`**：`Web({ src: 'about:blank' })` 在 `onControllerAttached` 执行 `loadData` 后又导航到 `about:blank` 导致首屏白屏。解决：改为 `Web({ src: '' })` 并过滤空 URL / `about:blank` 导航回调。
3. **`jsvm_bridge.cpp` 关联对象符号缺失导致返回 `undefined`**：`GuestObjcRuntimeSymbol("_objc_setAssociatedObject")` 返回空。解决：改用线程安全的 C++ `HMValueRecord` 映射表直接存储基础值与保留的 Foundation 对象。
4. **WebKit 异步回调未触发 SwiftUI 宿主重绘**：`DispatchWebViewEvents` 仅设置 `sceneNeedsFrame` 与单帧请求，未触发 SwiftUI `UIHostingView` 布局。解决：事件送达后同步置位 `session.guestTapCompleted = true` 并调用 `hm_frame_schedule_arm_settle(session.frameSchedule)`。
5. **冷启动本地 HTML 出现 3.5x 缩放**：`WKWebView` 首次 `loadHTMLString` 发生在首次 `SyncWebViewGeometries` 之前，`ArkWeb` 以 `1vp x 1vp` 尺寸加载 HTML。解决：启用 `.metaViewport(true)` 且在 `AppRunner.ets` 中将命令队列延后至 `item.attached && item.w >= 2 && item.h >= 2` 再执行。

---

## 4. 真机验收与回归证据（MRT-AL10 `10.0.0.140:37269`）

- **最终构建产物**：
  - Runtime HSP：`artifacts/webkit-20261205/runtime-wk7/runtime-1000041.hsp`（SHA-256 `22930219c5300996b5c30118f69efb87c596806bbed9d495c9e4737ddab849a5`）
  - 探针应用：`artifacts/webkit-20261205/probe-v3/WebKitProbe.ipa`（模块 `guest_webkit_probe_a8d6e5c1` / `Guest_5c1d5bbeAbility`）
- **WebKit + JSVM 端到端实测**：
  - 冷启动首屏（`artifacts/webkit-20261205/screens/wk7_cold_launch.jpeg`）：1.0x 清晰渲染 HTML/CSS 卡片（`WEBKIT LIVE` / `Harmonios WKWebView` / `JS Ready: 42` / `Tap JS Counter` / `Count: 1`），`Status: Loaded (#1)`。
  - `JSContext` → 鸿蒙 `JSVM`（`engine=v8 version=14.4.258.16 api=1`）：`fib(24)` + 3000 以内素数筛 + 全局变量 `factor=7` 读写全部精确通过，页面显示 `JSVM: fib24=46368,pSum=593823,scaled=20993 (lp=2999, 10–12ms)`。
  - 交互 DOM 点击（`artifacts/webkit-20261205/screens/wk7_v3_dom_tap.jpeg`）：直接点击网页内 `"Tap JS Counter"` → DOM 更新为 `Count: 2`，SwiftUI 实时收到 `WKScriptMessageHandler` 消息 `JS: Msg: count=2`。
  - SwiftUI 调 JS（`artifacts/webkit-20261205/screens/wk7_v3_eval_tap.jpeg`）：点击 SwiftUI `"Eval"` → 26 ms 往返执行 `evaluateJavaScript("bump()")`，DOM 更新为 `Count: 3`，SwiftUI 回调更新为 `JS: JS=3`。
  - 远程 HTTPS 加载（`artifacts/webkit-20261205/screens/wk7_example_com.jpeg`）：点击 `"Web"` 加载 `https://example.com/`，完整渲染多语文档页面（`title=Example Domain`）。
- **回归验收**：
  - `NavigationStackPath`（`tools/benchmark_navigation_interaction.py --scenario full`，`HOST_PID=58002`）：**14/14 步全过**，中位帧间隔 `11.52 ms`（62.8–90.5 FPS），零回归。
  - 本地测试全过：
    - `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib`：**347 passed, 0 failed**（4 ignored，含新增 `sysctl` 与 `HOST_BASIC_INFO` 单测）。
    - `RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --bin harmonios`：**64 passed, 0 failed**（8 ignored）。
    - `RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py`：**3/3 scenes passed**（0 像素差异）。

---

## 5. 已知边界与后续可扩展项（未计为已完成）

- **`JSContext` 原生 ObjC Block / `JSExport` 回调**：当前 `jsvm_bridge.cpp` 已覆盖 Foundation 基本类型/数组/字典全局变量读写、脚本求值与异常记录；若第三方 App 向 `JSContext` 注入原生 ObjC Block 或遵循 `JSExport` 协议的对象，后续可通过 `OH_JSVM_CreateFunction` 绑定 C trampoline 回调客体 Block/ObjC 方法。
- **`WKWebView` 细粒度策略委托与高级特性**：如 `decidePolicyForNavigationAction`、`WKUIDelegate`（`alert`/`confirm`/`prompt`）、自定义 `WKURLSchemeHandler`、以及复杂 `UIScrollView` 内嵌遮挡层级（z-order）裁剪，可按需在现有 `webkit_bridge` 命令/事件协议上增量扩展。
