# SwiftUI 白块：主队列、定时器与事务资料核查

日期：2026-11-01。本文是研究与诊断建议，不表示运行时修复或真机复验已经完成。

## 当前结论

优先恢复正常主队列交付和真实定时器到期，再判断是否需要 Render Server 协议。普通 UIView 成功、SwiftUI onAppear 成功，都不能证明后续更新调度正常；目前也不能断言 SwiftUI 一定不需要服务端通知。

本地检查发现三个应先处理的干扰因素：

1. `native/platform/execution_probe.cpp` 的 `MainQueueDrainExit` 从 dispatch callback 中 `siglongjmp`，`DrainMainQueueOnce` 用它逃出 `dispatch_main`。这不是可恢复的有界 drain。它会跳过当前调用栈的清理；公开 libdispatch 的对应路径在回调后还要恢复 thread frame、优先级、voucher、workloop 和重入标记。具体 iOS 27 状态需用匹配二进制核实，但不能继续把这种执行后的进程作为正常调度证据。
2. `ContentDiagnostics.swift` 在 CATransaction completion 内再次 `DispatchQueue.main.async` 才记录 `caTransactionCompletion`。因此该标记缺失混合了“completion 未执行”和“后续主队列任务未执行”两种原因。应分别记录 callback-entry 和后续 async-entry。
3. `runtime/src/darwin/kevent.rs` 的 EVFILT_TIMER 分支只接受注册、删除，不生成到期事件。`mach.rs` 的 arm_timer 保存 deadline；仅保存 deadline 也不能证明 Mach timer 已有到期交付，应检查真实调用与消费链。

## 1. 主队列与 CFRunLoop

一手资料：

- [Apple dispatchMain](https://developer.apple.com/documentation/Dispatch/dispatchMain%28%29)
- [Apple libdispatch queue.c](https://github.com/apple-oss-distributions/libdispatch/blob/main/src/queue.c)
- [Apple libdispatch queue.h](https://github.com/apple-oss-distributions/libdispatch/blob/main/dispatch/queue.h)
- [Apple CFRunLoop.c](https://github.com/apple-oss-distributions/CF/blob/main/CFRunLoop.c)
- [Swift CoreFoundation CFRunLoop.c](https://github.com/swiftlang/swift-corelibs-foundation/blob/main/Sources/CoreFoundation/CFRunLoop.c)
- [Apple Run Loops](https://developer.apple.com/library/archive/documentation/Cocoa/Conceptual/Multithreading/RunLoopManagement/RunLoopManagement.html)

Apple 文档明确：dispatch_main 不返回；已使用 UIApplicationMain、NSApplicationMain 或主线程 CFRunLoopRun 的应用不应再调用它。

源码检索入口：`_dispatch_get_main_queue_port_4CF`、`_dispatch_main_queue_callback_4CF`、`_dispatch_main_queue_drain`、`libdispatchQSafe`、`__CFTSDKeyIsInGCDMainQ`。

CF 的桥接会检查主线程、主 RunLoop、当前 mode 是否属于 common modes，以及是否处于已有主队列调用/嵌套条件。运行任意一次 CFRunLoop 不等于一定服务主队列。在主队列任务内部嵌套 RunLoop，不应期待它重入执行下一项主队列工作。CFRunLoopWakeUp 也只是唤醒，不能代替接收 dispatch port 并进入交付路径。

公开 CF 源码与目标 iOS 27 不是同版本实现；用来确定追踪点和机制，不照搬结构偏移。主线程身份与主队列执行上下文也不能混为一谈。

没有公开的“让当前 UIKit 回调同步 drain 主队列 N 毫秒再返回”接口。诊断应让当前回调正常返回，由外层事件循环继续运行。独立命令行探针可在真正主线程上运行有时限的 CFRunLoop，但不得从已有主队列任务中嵌套它来验收主队列交付。主队列同步等待自己会死锁。

## 2. CATransaction 与 CADisplayLink

一手资料：

- [Apple CATransaction](https://developer.apple.com/documentation/quartzcore/catransaction)
- [Apple setCompletionBlock](https://developer.apple.com/documentation/quartzcore/catransaction/setcompletionblock%28_%3A%29?changes=_11&language=objc)
- [Apple CADisplayLink](https://developer.apple.com/documentation/QuartzCore/CADisplayLink?changes=_9)
- [Apple add(to:forMode:)](https://developer.apple.com/documentation/quartzcore/cadisplaylink/add%28to%3Aformode%3A%29)
- [Apple Explore UI animation hitches and the render loop](https://developer.apple.com/videos/play/tech-talks/10855/)
- [Apple Find and fix hitches in the commit phase](https://developer.apple.com/videos/play/tech-talks/10856/)

隐式事务随 RunLoop 迭代提交；显式 begin/commit 是另一条需要分别验证的路径。completion 的文档约定是主线程，在事务组后续添加的动画完成或移除后执行；没有添加动画的情况有立即调用语义。不能把所有 completion 都解释为“等待下次 display-link”，也不能认为回调一定属于一个新的 main.async 任务。

独立测试应使用无动画显式事务，直接在 completion 入口记录证据；再另测包含已知时长动画的 completion。显式 commit、隐式提交、layout/display、动画完成和屏幕呈现是不同检查点。

CADisplayLink 必须注册到实际运行的 RunLoop mode；暂停、失效与应用激活状态也需记录。没有首帧回调，并不能单独定位到 EVFILT_TIMER。公开 API 定义了刷新同步行为，没有承诺 iOS 各版本用某一种 kqueue timer 或某个固定 Mach 消息实现。

Apple 的渲染流程将应用内布局/绘制/提交与服务端合成分开。这支持先检查应用内提交，但不能证明目标 SwiftUI 所有更新都不依赖系统帧通知。

## 3. EVFILT_TIMER 和 Mach timer

一手资料：

- [XNU kqueue 手册](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/man/man2/kqueue.2)
- [XNU kern_event.c](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_event.c)：`filt_timervalidate`、`filt_timerprocess`
- [libdispatch event_kevent.c](https://github.com/apple-oss-distributions/libdispatch/blob/main/src/event/event_kevent.c)：`_dispatch_event_loop_timer_program`、`_dispatch_event_loop_timer_arm`
- [libdispatch source.c](https://github.com/apple-oss-distributions/libdispatch/blob/main/src/source.c)：`_dispatch_after`

EVFILT_TIMER 默认毫秒；其他单位由 NOTE_SECONDS/USECONDS/NSECONDS/MACHTIME 决定。NOTE_MACHTIME 使用 Mach tick，必须与 guest timebase 一致；不是天然等于纳秒。绝对时间、相对间隔、calendar、uptime、continuous 时钟必须区分。

NOTE_ABSOLUTE 强制一次性；普通间隔可重复，返回 data 是累计到期次数，udata 和队列归属须保留。NOTE_LEEWAY 读取 ext[1]，并遵循相同单位转换。实现应包括删除、禁用、重设、过期 deadline 以及阻塞等待的正确唤醒，而非每次查询返回一个事件。

libdispatch 的公开实现将多个逻辑 timer 聚合后，通过 EVFILT_TIMER 一次性编程下一 deadline，并在唤醒后重算 timer heap。因此只测一个裸 kqueue 事件还不够，要测 dispatch_after_f 的完整“注册→到期→manager/workloop→目标队列→callback”链路。

CF 的公开 Darwin 实现同时出现 dispatch timer 和 mk_timer 路径。不能假设补齐 EVFILT_TIMER 就覆盖全部 CFRunLoop 定时唤醒；以目标运行时真实 trap 记录为准。

## 4. Blocks ABI 与 C callback

一手资料：

- [Clang Apple Blocks ABI](https://clang.llvm.org/docs/Block-ABI-Apple.html)
- [Clang ARC：Blocks](https://clang.llvm.org/docs/AutomaticReferenceCounting.html)
- [Apple dispatch_after_f](https://developer.apple.com/documentation/dispatch/dispatch_after_f)

block 是带 isa、flags、invoke、descriptor 和捕获数据的对象，不是 C 函数地址。invoke 的调用还带隐藏 block 对象参数。手写对象还可能涉及复制/销毁、byref forwarding、对象持有以及目标 arm64e 认证，优先让编译器生成 guest block。

MRC 下，逃逸的 stack block 要使用 Block_copy 返回的对象；Block_release 释放自己持有的引用。ARC 使用相应强引用/copy 语义，不手工混用 MRC 释放。dispatch block API 负责自己的异步持有；调用者仍需保证捕获的裸指针指向有效存储。

C callback 可使用 dispatch_async_f / dispatch_after_f，其回调原型为 void (*)(void *)，context 生命周期由调用方保证。换成 _f 不会修复 timer 或主队列交付。

dispatch_main 没有“停止后正常返回”的公开操作。独立子进程探针可以让延迟 C callback 写完报告后 exit；外部 watchdog 负责超时。UIKit 进程中不能用 exit 或 longjmp 实现可恢复 drain。CFRunLoopStop 可以停止自己拥有的 RunLoop 调用，不能让 dispatch_main 返回。

## 5. SwiftUI 图层与 CAContext 的证据边界

一手资料：

- [Apple Demystify SwiftUI performance](https://developer.apple.com/videos/play/wwdc2023/10160/)
- [WebKit QuartzCoreSPI.h](https://github.com/WebKit/WebKit/blob/main/Source/WebCore/PAL/pal/spi/cocoa/QuartzCoreSPI.h)

没有找到 Apple 公开文档保证 `_SwiftUILayerDelegate` 的创建时点、Color.red 对应图层的固定形态，或 iOS 27 本地 CAContext 足以满足 SwiftUI 的全部更新。私有类缺席只能与匹配版本、同一测试的原生记录比较，不能单独作为通用失败条件。

WebKit 的 SPI 声明可确认 local/remote context、layer、contextId、fence 和事务阶段接口存在；它不是这些接口的实现或 iOS 27 ABI 证明。localContext 不等于完全没有系统服务依赖；remote context 为空也不自动证明颜色内容必须在服务端生成。

## 执行顺序与判断标准

1. 新进程启动，去掉正常回调中的非局部跳转和嵌套 dispatch_main 依赖。不得只手动清零一个 libdispatch 私有标记，其他状态也可能未恢复。
2. P1：立即 main.async_f。记录 enqueue、实际 wake port、receive、CF dispatch bridge、callback-entry/return。连续多批 FIFO，含 worker→main；验证正确 guest 主线程和不重入。
3. P2：无动画显式 CATransaction。分别记录 commit-before、completion-entry、commit-after、completion 内投递的新 async-entry。completion 缺席与 async 缺席不再混淆。
4. P3：裸 EVFILT_TIMER、dispatch_after_f、CFRunLoopTimer 分开测试。覆盖一次性、重复、重设和取消，并使用独立 host watchdog。对 EVFILT_TIMER 使用注入时钟做 Mac 单元测试，以 native Darwin 事件序列为对照。
5. P4：单独启动 CADisplayLink，记录注册 mode、timestamp/targetTimestamp、接收端口与 timer 事件。确认它究竟等待 timer、帧通知还是其他输入；未捕获前不虚构具体消息。
6. P5：回到原 B/C：更新调度→布局/绘图→事务→真实像素，检测红色及红→蓝第二帧。已有 A 和 scene 0–3 用作控制组。

每次只改变一类机制。P1 失败先查交付；P1 成功/P2 失败先查事务；P1–P3 成功/P4 失败再查帧通知；P1–P4 成功而内容仍空，才重点追 SwiftUI 私有更新边界和实际服务依赖。没有失败 RPC ID 不能彻底排除缺失异步通知或早期初始化失败，但目前也不支持优先实现完整 Render Server。

此轮只新增研究文档，未修改上述运行时代码或执行新的设备验收。
