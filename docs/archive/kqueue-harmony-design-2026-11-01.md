# Darwin kqueue 在 HarmonyOS 上的实现设计

日期：2026-11-01。状态：实现提案；不是完整兼容或设备验收声明。

## 1. 决策

以 Rust 实现可独立测试的 Darwin 事件语义，以 HarmonyOS Native C/POSIX 接口提供等待、唤醒和时间源。每个 GuestSession 共享一个宿主 reactor；不为每个 kqueue 或 timer 建线程。保留原 Apple libdispatch/CFRunLoop，让它们消费正确事件，不在宿主执行它们的回调。

不把 epoll 当成 kqueue 的直接替换：Mach ports、port sets、workqueue、动态 workloop、事件合并和 guest FD 生命周期都由兼容层实现。普通 kqueue 与 workq/workloop 共享 filter 和时钟核心，但保持各自的 ABI 和交付协议。

优先交付 USER、TIMER、MACHPORT、workloop 调度和等待完整闭环，再扩展 READ/WRITE。不以返回成功代替尚未实现的事件行为。兼容性按公开语义、目标系统捕获和差分测试逐项证明，不能承诺未经验证的私有内核行为。

## 2. 宿主接口核查

### 2.1 本机 SDK 已核对的接口

SDK 根目录：`/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/native`。

| 能力 | Native 接口 | 使用方式 |
|---|---|---|
| 固定线程身份、栈、TLS | pthread_create/join、pthread_key_create/setspecific | guest main、显式 guest pthread、reactor 使用固定 Native 线程 |
| 互斥与休眠 | pthread_mutex、pthread_cond、pthread_condattr_setclock | 正常宿主执行上下文的状态锁、带 predicate 的等待 |
| 多 FD 等待 | epoll_create1/ctl/wait/pwait | reactor 统一收集 host I/O、唤醒和 timerfd |
| 跨线程唤醒 | eventfd | 通知 reactor 配置或 ready 状态变化；计数不是 guest 事件数量 |
| deadline 等待 | timerfd_create/settime/gettime | 每个已启用 clock domain 最多一个 timerfd |
| 时间读取 | clock_gettime，MONOTONIC/BOOTTIME/REALTIME | 分别映射 guest uptime/continuous/calendar，验证 suspend 和改时行为 |
| 线程服务等级 | qos/qos.h：OH_QoS_SetThreadQoS/Reset/Get | 在拥有该 host 线程的上下文设置；失败不能破坏事件正确性 |
| 系统帧节拍 | native_vsync.h：Create/RequestFrame/GetPeriod/Destroy | 独立 frame source，回调只记录时间与发布事件 |
| FFRT | task、queue、loop、同步 API | 可用于不依赖 guest TLS 的宿主工作，不承载 guest 线程入口 |

官方资料与一手源码：

- [Huawei Native 子线程与 UI 主线程](https://developer.huawei.com/consumer/cn/doc/doccenter-capabilities/native_subthread-to-uimain)：跨线程 ArkTS 交付使用线程安全机制。
- [Huawei NativeVSync](https://developer.huawei.com/consumer/cn/doc/doccenter-references/api/capi-native-vsync-h)：回调 timestamp 为 MONOTONIC 纳秒，RequestFrame 请求下一帧；有版本和系统能力要求。
- [OpenHarmony FFRT C API](https://gitcode.com/openharmony/docs/blob/master/en/application-dev/ffrt/ffrt-api-guideline-c.md)：任务、依赖、延迟和同步模型。不能把 task QoS 视为 Darwin workloop ownership 的等价物。
- [OpenHarmony EpollIoWaiter](https://github.com/openharmony/notification_eventhandler/blob/master/frameworks/eventhandler/src/epoll_io_waiter.cpp)：宿主事件等待的参考，不是 commercial HarmonyOS 内核实现证明。

### 2.2 验证强度

设备 `uname` 为 HongMeng Kernel 1.13.0、aarch64。不要依据 OpenHarmony 的其他产品形态推断本机内核是 Linux，也不要绕过 libc 硬编码 Linux syscall 号或 futex ABI。

新增 `tests/harmony_event_host_probe.c`，用本机鸿蒙 SDK 成功编译并链接 ARM64 PIE，覆盖 pthread/TLS、eventfd/epoll、oneshot rearm、三个 timerfd clock 和单调时钟条件变量。直接从 `/data/local/tmp` 执行被设备拒绝，尚无运行通过证据；临时设备文件已清理。原始输出保存在 `artifacts/kqueue-host-capabilities/device-shell.log`。

下一步应将同一探针加入单独签名测试 HAP，在与目标应用相同的沙箱内运行。头文件和链接通过不等于 syscall/clock 语义、休眠恢复、权限和实时性均已通过。

## 3. 线程与模块边界

```mermaid
flowchart TD
    ABI[guest kevent / kevent64 / kevent_qos / kevent_id] --> Decode[Darwin ABI decoder]
    Decode --> Core[KqueueCore: knotes / ready / timer heaps]
    Ports[Mach FIFO / port sets] --> Core
    Reactor[Harmony reactor: epoll + eventfd + timerfd] --> Core
    Vsync[NativeVSync callback] --> Ingress[owned host event ingress]
    Ingress --> Core
    Core --> Wait[ordinary queue waiters]
    Core --> Schedule[workqueue / workloop scheduler]
    Wait --> Main[fixed guest main / pthread]
    Schedule --> Workers[attached guest workers]
    Main --> Apple[original Apple libdispatch / CFRunLoop]
    Workers --> Apple
```

- ArkUI/UI 线程：处理 UI、输入和安全的 NAPI 交付，不执行阻塞 kevent，不调用 guest UIKit/SwiftUI。
- guest main：固定 Native 线程，拥有 guest 主线程身份、栈、TSD 和 main dispatch queue。它不是 ArkUI 主线程。
- guest pthread：显式创建的线程保持固定 host 承载线程。workqueue worker 可以复用，但必须保留并恢复每次 upcall 对应的 guest 线程和队列身份。
- reactor：一个/session，只调用 host API、推进 deadline、发布 ready；不执行 guest 函数、不读取 guest 指针、不持有 guestGate。
- NativeVSync/其他回调线程：只发布拥有自身数据的事件，并用 eventfd 唤醒；对象释放有 generation 和回调完成屏障。

初期继续保留 guestGate 保护现有 pager；这是正确性约束，也限制 guest CPU 并行。不要把“Native 多线程存在”写成“guest 已可并行执行”。移除 gate 属于后续独立的 pager/VM 并发设计。

## 4. 信号边界是实现前置条件

当前 syscall 可能从同步信号处理器进入。新的 Mutex、堆分配、Condvar、epoll_wait 不得直接加进信号处理器。host reactor 不在信号路径运行也不能解决 ingress 的这个问题。

需要已审计的 slow-path trampoline：信号入口只捕获预分配的 trap frame 并设置返回 PC；退出信号处理器后，在专用 host 栈和正常 host TLS 环境执行复杂 dispatch。完成后精确恢复 guest 寄存器、NZCV/carry、SP、PC、signal mask 和 PAC 约定。不能让 guest TSD 覆盖 host pthread/Rust TLS。

该机制必须支持按线程的 in-flight 记录，区分 guest pager fault、host fault 与 syscall；不允许用全局单一 trap buffer。阻塞等待要离开 signal handler/altstack，不能靠长跳转从正常 dispatch callback 逃出。现有代码已存在其他锁使用不构成新增异步信号不安全操作的理由。

## 5. KqueueCore 的对象模型

建议核心类型：

```text
QueueKey = FileQueue(fd_object_id, generation)
         | ProcessWorkQueue(process_generation)
         | DynamicWorkloop(workloop_id, generation)

NoteKey = (QueueKey, filter, ident)
Knote = {
  generation, enabled, behavior_flags, udata,
  filter_state, produced_seq, acknowledged_seq,
  ready_enqueued, delivery_lease
}
DeliveryLease = {note_key, generation, observed_seq, payload_snapshot}
TimerState = {clock_domain, deadline, interval, leeway, pending_count}
Waiter = {queue_key, observed_epoch, cancellation, host_condition}
```

普通 kqueue 使用类型化 guest FD 对象，与文件/套接字共用 FD namespace；host fd 和 guest fd 不能混用。dup 持有同一 open-file object，最后一个引用关闭才释放队列；临时固定高位 fd 不作为长期方案。

动态 workloop 的 64 位 ID、workq 的特殊标识和普通 fd 不共用整数查找空间。已有 `ordinary_kqueue.rs` 正在开发，宜作为普通 ABI adapter 的起点，与现有 `kevent.rs` 共用核心；不要最终保留两个独立 timer engine。

资源容量有配置上限。上限耗尽返回符合目标 ABI 的错误并记录资源类别，不静默丢 note。内存失败、copyin/out 失败和 guest 非法参数不能 panic。

## 6. readiness、合并与交付

状态可以同时为 Registered、Enabled、Ready、Leased；不是只有一个 pending bool。

- USER：按 FFAND/FFOR/FFCOPY 合并 fflags，NOTE_TRIGGER 发布更新；EV_CLEAR 在对应交付成功后消耗已观察的状态。
- TIMER：到期次数合并到 pending_count，同一 note 同时只入 ready queue 一次。
- MACHPORT：由本地 Mach 队列和 port-set membership 产生 readiness；epoll 不理解 guest Mach port。
- READ/WRITE：host readiness 只是输入，输出 data/fflags/EOF 按 Darwin 对应对象语义形成。
- EV_ONESHOT、EV_DISPATCH、EV_CLEAR 各自实现；不能机械等同 EPOLLONESHOT/EPOLLET。

特别修正已有 manager lease 风险：完成旧 upcall 时只能 acknowledge 它实际观察的 sequence。若期间出现新的 trigger，保留 ready/redrive；不能在 finish 时无条件 pending=false，丢掉新事件。

host event token 只存稳定 ID+generation，不存可被释放的裸指针。timer 重设/删除、FD 关闭重用、session 重启后到达的旧事件必须失效。线性化点、copyout 失败后是否保留 readiness、已生效的 change 是否保留，应以 XNU 与原生差分为准；不能把整个 changelist 假定为事务性回滚。

普通队列多 waiter 通过核心锁租出事件；workloop 同时只有一个 owner/lease，新的事件先 redrive。最大批次与轮转公平性可配置，不能依赖 host eventfd 的数值确定 guest 交付数。

## 7. TIMER：三个时钟域、统一 deadline engine

Guest Clock 已声明 timebase 为 1:1 纳秒；必须在 API 边界核对 mach_timebase_info、clock callback、timer 和 VSync 一致。核心仍显式保留单位转换，避免未来改 timebase 时失效。

| guest domain | host 候选 | 语义 |
|---|---|---|
| uptime / mach_absolute_time | CLOCK_MONOTONIC | 验证系统 suspend 时是否停止计数 |
| continuous | CLOCK_BOOTTIME | 验证 suspend 后 deadline 的到期行为 |
| calendar | CLOCK_REALTIME | 处理系统改时并重算 deadline |

三个 min-heap，每个启用域一个 timerfd；不是每个 note 一个 fd。核心是唯一到期语义来源，timerfd 只唤醒核心重新读取 guest clock。其 read 返回值不能直接当某个 guest timer 的到期次数。

注册最早 deadline 变化时，通过 eventfd 通知 reactor 重编程 timerfd，使用 absolute arm 避免循环相对等待的漂移。REALTIME 改时的 CANCEL_ON_SET/ECANCELED 路径单独验证；不应静默改用 MONOTONIC 假装 calendar 语义相同。

到期时检查 generation，并按 XNU 规则累计次数。重复 timer 保持原时间相位：通常可由旧 deadline 和 elapsed/interval 计算到期数，再推导下一 deadline；零/负间隔、溢出和 disable/enable 期间累计行为必须原生差分确认。数据运算使用 checked integer，事件迟到允许被记录，但不得早于 deadline 伪造到期。

NOTE_SECONDS/USECONDS/NSECONDS/MACHTIME、NOTE_ABSOLUTE、NOTE_MACH_CONTINUOUS_TIME、NOTE_LEEWAY 分别解码；绝对 timer 的一次性删除语义不可丢失。时钟类型未知或宿主不支持必要能力时，显式报告不支持，不返回虚假的成功。

mk_timer 与 EVFILT_TIMER 共用 deadline engine，但 delivery adapter 不同：前者向对应 Mach timer receive port 交付匹配格式的消息，唤醒 port-set/CFRunLoop；后者形成 kevent 事件。Mach timer 的具体消息格式和 cancel 语义使用 XNU/目标捕获测试。

初期 leeway=0 选择精确截止时间即可覆盖允许的最早合法交付点；后续再做合并节电，不能通过无条件早触发提高流畅度。

## 8. Harmony reactor 与 HostEventBackend

建议 C ABI 只暴露 host tokens，不传 guest 内存地址：

```text
host_events_create(capability_requirements) -> handle + capabilities
host_events_watch_fd(handle, token, host_fd_lease, interests)
host_events_unwatch(handle, token)
host_events_arm_clock(handle, domain, optional_absolute_deadline)
host_events_notify(handle)
host_events_wait(handle, output[], capacity) -> normalized_host_events
host_events_shutdown(handle)
host_events_destroy(handle)
```

注册/注销命令进入有界控制队列，由 reactor 串行执行 epoll_ctl，避免 close/DEL/MOD 竞态。命令入队失败先向上层返回错误，不能已经向 guest 宣称注册成功。需要同步确认的注册使用 request/ack；等待确认时释放 guestGate。

eventfd 使用 NONBLOCK+CLOEXEC；控制队列/核心 epoch 是 predicate。先发布状态再 notify，消费方先 drain eventfd 再检查共享状态和队列；EAGAIN 饱和不表示丢事件，因为 predicate 仍保留。新 deadline 比旧 deadline 更早时必须 notify。

FD 映射先覆盖 pipe/socket。一个 host fd 可关联多个 filter、多个 guest queue；合并 epoll interest 后再 fan-out，不能一个 filter ADD 一次导致 EEXIST。必须绑定 guest open-file object 生命周期，处理 dup、关闭和 host fd 重用。regular file 的可读语义需独立 adapter，epoll EPERM 不能被忽略。

EPOLLHUP/ERR/RDHUP 不直接复制为 Darwin flags；读侧要考虑缓存数据后 EOF，写侧和 SO_ERROR 独立处理。EV_CLEAR 需要对象状态变化和 ready 重评估；host ET 不能自动提供全部 Darwin 语义。

## 9. 锁顺序与真正的阻塞等待

核心初期使用正常上下文中的单个短时 Mutex，优先可验证的线性化，暂不扩展现有多字段 atomic 快照。锁顺序：guestGate → CoreMutex；reactor 只获取 CoreMutex，永远不获取 guestGate。持有 CoreMutex、waiter mutex 或 host I/O 锁时不得重新获取 guestGate。

等待协议：

1. guest 持 gate，copyin/校验 changelist，进入核心；处理 ready 或建立 waiter，并记录 epoch。
2. 退出 CoreMutex，释放 guestGate。已注册 waiter 能保留这期间发生的通知。
3. 宿主等待 predicate：ready、epoch 更新、取消或超时。进入睡眠前再次检查，处理先 notify 后 wait；允许虚假唤醒。
4. 醒来退出全部 host mutex，再获取 guestGate；进入核心重查并租出事件，copyout 后按 ABI 完成交付。

不以 2ms sleep 扫描 worker，不以“等了足够久”生成成功事件。真正无事件、无 timeout 的等待保持阻塞，session stop 显式唤醒它。close、guest signal 和进程终止按各自 ABI 结束，不能一律返回空成功。

wait_leave/enter 当前 hooks 可以作为迁移入口，但应使用 RAII guard 保证所有错误/取消分支平衡。host Reactor 不替 guest main 执行回调，主队列继续通过原 dispatch port 和 CFRunLoop 交付。

## 10. workqueue、workloop 与 QoS

内部核心产生 ready lease，scheduler 决定 eligible worker；只有 guest worker 获取 gate、绑定对应 guest TLS/栈后才执行原 pthread/libdispatch upcall。timer 到期必须送到注册时所属的 workq/workloop，不能发送到一个全局 manager 假装所有场景等价。

workloop owner、同步 handoff、debounce 地址/MASK/VALUE 校验、park/redrive、QoS override 为独立状态。现有 sync wait 测试应保留，并接到统一取消/wakeup。不要在 guest wait 未释放 gate 时等待另一个 guest 线程产生事件。

OH_QoS_SetThreadQoS 只用于 host 调度提示，不能声称等价于 Darwin override、turnstile 或 priority inheritance。核心维护 guest 调度顺序与 owner 正确性；宿主支持程度、降级、延迟分布要可观测。FFRT 不能替代稳定的 guest pthread/TSD 或直接实现这些私有语义。

## 11. NativeVSync 是独立事件源

NativeVSync 回调只把真实 MONOTONIC timestamp、period、session/window generation 放入 ingress。RequestFrame 的重订阅、前后台状态和销毁回调竞态有独立 owner。不要假设每次重复 RequestFrame 都得到独立回调。

它可以作为宿主 frame source，但不等于 CADisplayLink 的 Darwin 协议。必须先捕获目标 QuartzCore 如何等待帧通知，再通过对应 guest event/port adapter 交付；不能直接从 NativeVSync 线程调用 CADisplayLink selector。普通 TIMER 的正确性不依赖 VSync；headless 测试使用注入 frame source。

## 12. ABI 分层与文件组织

建议新增/逐步迁移模块：

```text
runtime/src/events/{core,clock,timer,ready,waiter}.rs
runtime/src/events/filters/{user,machport,fd}.rs
runtime/src/darwin/{kevent_abi,ordinary_kqueue,kevent}.rs
native/platform/host_events.h
native/platform/host_events_harmony.cpp
native/platform/host_events_mac.cpp
```

普通 kevent ARM64 32 字节、kevent64 48 字节、kevent_qos 72 字节分别编码，禁止 host struct cast。保留 qos/xflags/ext、带符号 data、receipt、ERROR_EVENTS、IMMEDIATE、workloop 栈数据的不同规则。XNU 的 changelist 部分成功、copyout 副作用和 flags 合法组合做原生 oracle，不能依靠当前白名单自然扩展出来。

Darwin 语义参考：[XNU kqueue 手册](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/man/man2/kqueue.2)、[kern_event.c](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_event.c)、[libdispatch event_kevent.c](https://github.com/apple-oss-distributions/libdispatch/blob/main/src/event/event_kevent.c)。

## 13. Mac 优先测试与实施关口

1. **能力关口**：独立签名 HAP 运行 host probe，补测真实 foreground/background、suspend/resume、NativeVSync 和 QoS。保存 API 返回值和系统/SDK 身份；未通过前不把 kernel 特性标成已支持。
2. **正常 dispatch 上下文**：验证 slow-path trampoline 不在 signal handler 中阻塞，寄存器/TLS/PAC/gate 恢复正确。
3. **纯核心**：FakeClock/FakeBackend 在 Mac 测 timer 单位、calendar jump、cancel/rearm、积累、generation、FIFO、copyout error policy。测试调用 tick(now)，不依赖 sleep 猜时序。
4. **宿主后端**：Mac 用 pipe/EVFILT_USER 和 native kqueue multiplex host I/O/deadline；运行相同 Rust core，不能把 guest kevent 全量直接转发给 Mac 来冒充兼容层通过。原生 Darwin kevent 作为独立 oracle，比较归一化语义轨迹。
5. **普通 timer**：去掉 polling/unbounded-wait ENOTSUP 过渡行为，覆盖等待、stop、close；MACH timer 共用时钟服务并验证端口唤醒。
6. **GCD timer**：workq/workloop 交付 timer，多批 main.async_f、dispatch_after_f、CFRunLoopTimer、manager lease/redrive，禁止长期事件风暴和漏唤醒。
7. **SwiftUI**：A 回归；B/C 正常主队列→无动画事务 completion 入口→display link→红色首帧→红蓝第二帧。未知 CA RPC 继续明确失败，不把 kqueue 正确等同于 Render Server 完成。
8. **扩展兼容**：socket READ/WRITE、EOF、dup、reused fd、剩余 filter、QoS ownership。记录每项覆盖，不用统一成功掩盖未支持语义。

必须有的并发测试：生产在 waiter 注册前/后发生、到期与 delete/rearm 并发、lease 期间新增 trigger、取消与超时同刻、close 后旧 host token、session 重启、多个 queue 观察同一 fd、workloop owner 切换、copyout 失败，以及持续负载下 stop/join 不挂住。使用 barrier/latch 控制交错而非随机 sleep；资源上限和错误路径也要覆盖。

## 14. 可观测性与退出标准

每个 timer 跟踪 register、arm、expire、ready、lease、guest-callback-enter/return 的时间、clock domain、generation、queue identity、thread identity。分别统计 timer lateness、ready→lease、guestGate wait、callback dispatch latency 的 p50/p95/p99，先测量再设设备预算。

空闲不做固定周期 polling；性能验收记录 idle CPU、host wakeups、线程/fd/heap 上限和重复启动后的泄漏。日志缓冲满只允许丢诊断并计数，不能丢实际事件。session shutdown 先停止 ingress、唤醒 waits、停 reactor/worker 并 join，再释放 core/VM，确保无回调访问已销毁 Process。

阶段完成以原生差分和真实 guest 回调为准。此设计与 host probe 尚未实现上述 KqueueCore、reactor 或完整兼容层；运行时工作区内其他修改不由本次设计写入。
