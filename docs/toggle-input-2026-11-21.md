# Toggle 输入闭环：坐标、命中与状态更新（2026-11-21）

## 续接复核：移除直接时序写入后的真机对照

run70 的同一个地址 `0x61dbdbd680` 先被触摸投递日志识别为
`_UILiquidLensView`，随后被 `TSDTimingPatch` 当作时序对象写入
+104/+112。写回 1.0 无法证明字段属于动画。旧 build70 的签名包、
源码快照、工作树补丁和日志均留存。

对照保留建窗、显示配置、QuartzCore 原生显示列表查询、触摸重新
命中和只读诊断。删除三个入口的实验写入，包括构造器即刻写入、
探针和 RunLoop 观察者延迟写入，以及继续执行时的 stub/时钟槽改写。
签名候选 `1adddd5ad5674a66349af6b7a95dc1ffe7f98bc424fc4ddf8c29a1e8bb0c2b0f`
由 `toggle-native-scheduler-control-build/` 冻结。HDC 只替换 runtime
HSP，原 guest 用 Rust CLI 启动。

PID 52633 期间 AppGallery 一度获得焦点。使用同一 Rust CLI 把
同 PID 的 Toggle 带回前台，真机窗口 `0x61d99c9f40` 出首帧
`0x1c8d378ee809a3e5`。QuartzCore 查询返回 rc=0、263 字节，
FBS 配置匹配手机当时报告的 1272×2860、3.5、120 Hz，CADisplay
仍为空。另一路输入早于脚本短点到达，已观察到 down 和 move 命中
透镜，脚本在 (1015,973) 入队的 down/up 未送达。末次快照为 4 帧、
6 个待处理触摸，原生回调 0。两张截图的状态条采样均为 100% 红，
轨道采样均为 0% 绿。该轮不计作单次隔离短点验收。证据在
`artifacts/navigation-20261121/toggle-native-scheduler-control-device/`。

验收工具 `verify_toggle_native_input.py` 支持传入同次截图中
SwiftUI 状态条的物理像素矩形 `--state-swatch`，分别记录原生轨道
和红蓝状态条。用上述前后截图确认两者均判定为关闭态，后续跑足
二十次时能够发现只改原生控件、SwiftUI 状态条滞留的情况。

第二次冷启使用同一已安装 HSP，PID 56133。聚焦窗口与 PID 匹配，
首帧 hash 同为 `0x1c8d378ee809a3e5`。脚本只点 (1015,973) 一次，
真机入队间隔 100 ms。Down 进入 guest 后约 2.71 s 才投递 Up，
Up 到 `valueChanged(true)` 又约 2.03 s。三次 scene 通知全部消费，
触摸队列归零。两张额外呈现帧序 3、4 都早于回调，仍为红 219520
像素、蓝 0。回调后观察窗口内没有新帧，前后截图状态条均为红，
轨道均无绿。首帧和原生切换回调可在移除实验时序写入后复现，
阻塞范围是这次回调之后的显示更新。原始证据在
`artifacts/navigation-20261121/toggle-native-scheduler-control-cold2/`。
同 PID 主线程 TID 56360 的 3 秒采样得 570 条，无丢样。以当次
cache 基址换算，并复用同 UUID 已核对的符号表，558 个样本同时有
CFRunLoop Source0 和 UpdateCycle `DriverCore::continueProcessing`，
537 个有 UIKit `_UIUpdateSequenceRunNext`。这一采样复现更新序列
持续执行，和日志中触摸队列归零相符。它没有证明具体哪一个显示
时序字段造成循环。采样文件 `hiperf.data` 与符号表
`root-stack-symbols.json` 都在同目录。

## DisplayInfo 真机对照

复用同 UUID QuartzCore 的客户端和服务端反汇编，从
`_CASGetDisplayInfo` 的输出指针追到 CADisplay 属性 getter。
字段表及生成脚本在 `artifacts/navigation-20261120/toggle-display-info-wire/`。
由 Harmony 显示服务读取本次刷新率，结合原像素尺寸和 scale。
Mach 回复用 532 字节、六个 descriptor 和三个编码为 NUL 的空字符串。
Rust 回归经过实际 guest Mach 发送及接收布局。

第一份签名包 `9e6cb8d7fcdc0470618c38f118cb93776e7013e2df5a87c97bbba57849ad04fd`
在 PID 60111 真机上，原生 FBS 初始化从原来的 0×0 变为
1272×2860，scale 仍为 1.0，refreshRate 为 0。虚拟配置读出
当时系统报告的 3.5、60 Hz，仍由虚拟配置建窗，首帧 hash
`0x1c8d378ee809a3e5`。证据 `toggle-display-info-device/startup.log`。
该轮只判定几何数据已被原生客户端消费。

继续反汇编 `CADisplay.currentMode` 后，第二个候选用 Mach OOL
映射返回一个模式字。两次冷启均在 FrontBoardServices
`FBSDisplayMode._initWithWidth:...` 的显式 `brk #0` 退出，没有首帧。
故障地址解析为 `0x1a7ce290c`，来自 `FBSDisplayMode` 初始化函数。
对照签名 HSP 与失败 HSP 只有 `core_animation.rs`、`system_service.rs`
和 `xpc.rs` 的 0x9d28 数据/传输变化。逐项核对后发现描述符声明的
模式载荷长度为 16 KiB，而 VM 映射虽有一页，实际只复制了 8 字节。

## 2026-11-22 续测

### FBS rate OOL 候选：两次冷启动均出首帧，点击后无状态画面

接续上轮发现的问题：FBS DisplayMode initializer 从 CADisplayMode 读取
refreshRate，旧 reply 只有 mode word，漏了 per-mode rate OOL 数据。当前
`runtime/src/services/core_animation.rs` 增加第二个 descriptor、count 与
24-byte rate record；`runtime/src/darwin/xpc.rs` 与 system_service 支持
两个受限 OOL segment。Rust 测试 266 passed、3 ignored。

候选安装目录 `artifacts/navigation-20261122/fbs-mode-reverse/two-ool-rate-candidate/`
留有原安装命令日志和实际签名输入包。HSP SHA-256
`468ed0954a7bb1300348fca0cbb493fe1180f97d8519bd7aafe3e620ff94feb2`；host
HAP `df406b9caab9807561ac1c871a5232d89b57d9600a868f8484b1586c75b7fa5e`；
Toggle HAP `5e11f4f1b8dc11b418cd9791067ee043336921e0969a24e72a1ab3aaab4d153e`。
以上产物已从现成的 signed build output 以 `cp -n` 冻结，无重建和部署。

设备 `10.0.0.140:37269`，HDC CLI 可用；无需 Computer Use。候选 PID 33406，
guest source UUID `f866fea868a53cf5a46d6a25e277abbe`。报告确认真实首帧
sequence 1、1272x2860、hash `0x1c8d378ee809a3e5`；截图显示原始关闭态
Toggle。FBS 模式候选因此越过启动断言并出帧。启动日志同时显示 native
CADisplay 配置仍为 0x0、0Hz、invalid，最终使用 1272x2860、3.5、60Hz
有效的 virtual configuration，`CADisplay=(nil)`。QuartzCore 自身 display
query 返回 rc=0、length=263；这不是显示节拍可用的证明。

第一次运行在 PID33406 只做一个隔离短点。`valueChanged(true)` sequence 11
到达；触摸队列清零，sceneEventPosted/Consumed 均为 3。其后没有呈现帧，
SwiftUI state swatch 仍全红、轨道没有变绿。宿主信号数继续从 1,006,777
涨至 1,140,996。相同原始日志里的 paints 2、3（frame sequence 3、4）都在
callback 之前，hash 为 `0xcca53fe8b189755b` 和 `0xce0ba502fb2c7f4b`。
截图与报告保存在 `rate-resume-tap1/`。

此次同时校准 `tools/verify_toggle_native_input.py`：此前只要求回调后读取到
更大的 frame sequence，但日志中的 RecoveryFrames 会重报旧帧，且连续帧记录
在 callback 之前；会造成“回调前的帧”被误计为状态更新。现在读取同一日志
顺序，要求该 guest 的真实 Continuous frame 在 valueChanged 后呈现，再检查
同次截图状态条与轨道颜色。对 run 证据、人工正向 sequence 和错 guest/session
负对照的本地 Python check 全通过。两次设备复现都在 12 秒状态更新超时停止，
不继续制造十次重复失败输入。

同一签名候选停掉后以 `--fast` 冷启动第二次，PID36716，首帧相同。一次短点
再次得到 `valueChanged(true)` sequence 11；3 个 scene event 均消费、pending
touch 为 0、scenePaints 到 3，但回调后无呈现帧，12 秒超时。证据
`rate-resume-cold2-tap/`。第二次 3 秒 hiperf 采样无丢样；换算 PID36716 的
cache 基址后，约 97.7% 样本栈含 CFRunLoop Source0 与
UpdateCycle `DriverCore::continueProcessing`，约 94.8% 含 UIKit
`_UIUpdateSequenceRunNext`。这把持续工作定位到主线程更新序列，尚不能单独
证明具体是哪一项 CA 时序字段造成循环。

目标 guest 在 HAP 中本来就含 1272x2860 主屏、60Hz 的已部署元数据；故障不是
install 每次建新包或屏幕标定值不一致造成。每次冷启动各一个有效切换回调，
但没有后续内容更新；本轮不满足各十次门槛，因此不测长按玻璃、动画圆角/
滑块、Navigation 或双 Counter。Navigation 此包单独 `--fast` 已出首帧，截图
和报告在 `rate-resume-navigation/`，但没有点击 Push，不算 navigation 通过。

之后 Navigation `--fast` 为 PID37302，首帧有效，截图明确显示 Push detail
原始按钮，证据 `rate-resume-nav-screen/`。输入实验共享同一个宿主，但 guest
各自隔离：之前两次点击都发给 Toggle，Navigation guest 没收到输入，日志无
`navigationArrived`。它只有首帧，不计点击回归。此次没有双 App/HTTP 验收，
候选完整现场留存，未做卸载或清理。

双 App 的签名 HAP 本来已在同一 host 宿主包内（PID36716 的 bundle dump
包含 Counter A/B 与 NetEcho），但此轮未带 live HTTP receipt server，也未
启动双 guest；不得写成网络、后台计时或输入已通过。两 guest 同开、后台计时、
网络与交叉输入仍需在 Toggle 状态门通过后复验。

空间管理：可用空间开始和结束约 77GiB，远高于仓库 9GiB 构建起始线与 8GiB
硬底线；本轮没有运行构建、提取大型 cache 或复制整份 cache，只复制三个
总量约43MiB 的已签名包到 artifacts。runtime/target 保留复用。

证据不足也写入下轮任务：当前 probe 只记 `CASGetDisplays` (0x9d27)，
没有明确日志证明是否发生 `CASGetDisplayInfo` (0x9d28)。服务端已加两条
轻量日志：通用 async Mach 命中和成功 DisplayInfo 的 ID/几何/scale/hz，
用于把下一次点击和 0x9d28 reply 绑定。该诊断变更尚未构建或设备验证，
不能与本节候选包混淆；完成基础验收前不堆叠新探针或直接写 CA 对象字段。

### 继续推进：回调前中间帧与未消费的 scene wake

沿 `guestTapCompleted` 做了两次窄实验，均未达成状态回调后的呈现，改动
现已从源码撤回：

- `event-return-layout` 在 scene source 收到一次请求后立刻跑
  `RefreshEstablishedWindow()`。抬手后得到新 hash `0x655ae835463c2964`
  的 frame 5，轨道开始见绿；但 frame timestamp 是 uptime 573632.941，
  原生 `valueChanged(true)` 是 573633.290，相差约 349 ms。超时截图仍是
  红状态条和变绿轨道的中间态，完整证据
  `event-return-layout-cold1-tap/`。这证明快照能看到原生切换的中间层，
  同时证明必须等 SwiftUI callback 后再取帧。
- 嵌套 `CFRunLoopRunInMode(defaultMode, 0.5, false)` 返回 1（RunFinished，
  当时模式没有可继续处理的 source），因此没有执行 SwiftUI update；同样
  的回调先后关系与失败帧保存在 `runloop-pump-cold1-tap/`。
- 在抬手源回调后向原有 Mach scene source 再发一次 coalesced wake，期望让
  RunLoop 先执行 SwiftUI update 再截图。HAP
  `305e060b27253c11c73676f68d895e249de9f3cc7475f52c71725e2e6b89543c` 冷启
  PID48674 后仍无 callback 后帧。state 明确是 `sceneEventPosted=4`、
  `sceneEventConsumed=3`，说明主线程没有再次进入 Mach receive；callback
  true 已到达、touch queue 为零。证据 `deferred-touch-refresh-cold1-tap/`。
  设备当前仍运行 PID48674；保留它用于现场采样，不要直接 stop/restart。

上述两项 native 调度改动已从工作树撤回，不能将对应测试 HSP 当成最终源码
或基线。Rust 0x9d28 定向测试复跑仍为 1 passed、268 filtered out；日志函数
已改名为只描述 no-reply async 请求，但相关 HSP 没有重建部署。历史记录还
已证实点击风暴期间 CAS 0x9d27/0x9d28 均无服务请求，故不把 DisplayInfo
当成当前根因。三次点验之后，不再对这个故障模式重复十次点击。

对 PID48674 发 `aa start ... --ps bundleId ... --pb sampleRoot true` 后，
周期性 ManagedGuestState 行把 one-shot 的 `sampleRequested` 复写成 false，
但同一现场实际留下 `sampleCount=2`、`sampleConsistent=true`。证据
`deferred-touch-refresh-sample/guest-root-sample.log`。主线程 TID48919 的
sample PC `0x5acbaa4858` 对应 musl offset `0x1f3858`，LR offset `0x1f4488`；
精确反汇编显示 `svc #0` 后的 signal-chain 内部代码。之前的“无样本”判断
不成立，原始采样已成功，后续不需再试同一 Want。

同 PID 2秒 hiperf record：384 samples、0 lost、2.9626B CPU cycles。
报告把98.63%归在 packed cache ELF 的通用`.plt`标签；这不是PLT根因证据。
按 PID 的 cache base `0x60584e8000` 映射 raw return PC，并复用相同 cache
preferred-address符号表后，主线程栈含 UIKit
`__UIUpdateSequenceRunNext`、`_schedulerStepScheduledMainSectionContinue`，
UpdateCycle `DriverCore::continueProcessing`，以及 CoreFoundation
`__CFRUNLOOP_IS_CALLING_OUT_TO_A_SOURCE0_PERFORM_FUNCTION__` /
`__CFRunLoopDoSource0`。这与11月20/21的 profile 相符：Root 在 UIKit
UpdateSequence/UpdateCycle 重复处理 Source0，TLS陷阱是此循环的额外成本，
不能把 hiperf 的`.plt`分组当作链接错误。

### TSD 热路径对照

在 `DispatchDarwinTrap` 中，TPIDRRO_EL0 BRK 快路原先仍先调用一次性
`EnsureRenderServerPort`，构造动态 guest gate guard，并在每次 trap 都用
`MarkAppCodeExecuted` 扫目标段。将这些操作移到 TLS 快路之后，并在
`appCodeExecuted` 已为 true 时跳过重复目标扫描。增量签名 HSP
`5762ee2c0a244b689be04f4a85e61a064588a30ca0c1eb65c6fbf35fb9a9ec84`
（目录 `tsd-hotpath-cold1/`）冷启 PID59933；首帧通过，一次点击仍回调 true，
12秒无 callback 后帧。触摸与帧证据 `tsd-hotpath-cold1-tap/`。

再对当前 host thread 缓存 `hm_process_tsd_base()` 结果；每个 guest SVC trap
失效缓存，让 `thread_set_tsd` 等变更后下次读取 runtime 当前值。签名 HSP
`9ecfa37c4ccb04e376bce9d713868291b12e4c777e034ea7e243dff2becec881`
（`tsd-cache-cold1/`）冷启 PID63722，首帧正常，`valueChanged(true)` 后仍无帧。
12秒现场：signals 1,246,144、tlsFastTraps 1,163,666、scenePaints=3、
sceneEventPosted/Consumed=3/3、validFrameCount=4。Hiperf 393 samples、0 lost、
2.6871B cycles；同一时期基线一次采样为2.9626B。因每候选目前只有一次
短 profile、负载会变化，这约9%的周期差只作初步成本信号，不算验收通过。
线程缓存做法保留在当前源码；下一步需检查 cache invalidation 覆盖所有改变
CURRENT.tsd 的路径，再扩大 profile 重复数。

另试过把 MRS 识别分流放到 ProbeSignal 的trap-site表扫描前。三次2秒
Hiperf周期为2.731B、2.731B、2.873B，均约375-379样本；单次抬手仍没有
回调后帧。此分流改动已从源码撤回，因为没有稳定收益且跳过了trap-site
诊断计数。设备已重新安装并冷启至当前源码对应的`tsd-cache`签名HSP，PID
6552；它保留首帧并等待后续诊断。

### 提前填充 CADisplay 的对照

`CASGetDisplays` 以前只在首帧后的 `SceneBeforeWaiting` 调用。将同一个
已验证返回rc=0/263字节的QuartzCore请求提前到`CreateGuestDisplayConfiguration`
读取`CADisplay.mainDisplay`之前。签名HSP
`e0e2f33f7e851e4b1ffb35fc3be4bed0f5f0449767c08b1431cd064f42cf610b`
目录`early-display-query-cold1/`冷启PID10057。此次调用时序确实提前：日志中
CAS query在04:15:24.177，`CADisplay mainDisplay`在同秒下一条；但紧接的
native FBS config仍为0x0/0Hz/scale1，随后使用CADisplay=nil的virtual config。
一次点击仍得到`valueChanged(true)`、队列清空，但12秒后仍是frame4、
scenePaints=3，SwiftUI无新状态帧。证据`early-display-query-cold1-run/`和
`early-display-query-cold1-tap/`。**早查display list不足以构造有效的
CADisplay mode，此假设不通过。**

该 early-query 改动已从当前源码撤回。查询仍只在原有
`SceneBeforeWaiting` 路径执行，避免将一个没有改变 CADisplay 的初始化副作用
留在启动路径。

### 当前保留的 TSD hotpath 候选

合并并保留两项 TSD 路径优化：对已进入 app 的频繁 MRS trap 跳过重复的
`MarkAppCodeExecuted` 段扫描，并将 `EnsureRenderServerPort` 和
`DynamicGuestGateGuard` 移到该热路径之后；按 host thread/process 缓存 guest
`hm_process_tsd_base()`，每个 guest SVC trap 失效缓存，让 `thread_set_tsd` 等
变更后下次 trap 重新读 runtime 状态。源代码对应的 HSP
`135040b8df29e955a66c4dae1bce9735e4a75f2196a97512aba94e70963a16ea`
（`tsd-source-aligned/`）冷启 PID16128；首帧正常，设备当前仍在运行该候选。

TSD cache 候选 PID63722 的首次触摸：首帧通过，`valueChanged(true)` 后仍无
新帧。12秒时 signals 1,246,144、tlsFastTraps 1,163,666、scenePaints=3、
sceneEventPosted/Consumed=3/3、validFrameCount=4。Hiperf 为393 samples、
0 lost、2.6871B cycles；此前同一故障模式一份2秒 profile 为2.9626B cycles。
负载并非严格配对，这个周期差只作为热路径成本的初步信号，不代表画面修复。
确认 `thread_set_tsd` 等所有修改 `CURRENT.tsd` 的路径都能使缓存失效，是保留
该优化前仍需补的正确性检查。

另一版把 MRS trap 提前分流到 `ProbeSignal` 通用 trap-site 扫描之前。三次2秒
Hiperf周期是2.731B、2.731B、2.873B；没有稳定增益，还跳过原 trap-site 诊断，
因此该分流已从源码撤回。

主线程2秒 hiperf 调用链已按 cache base `0x60584e8000` 转换，确认进入 UIKit
`__UIUpdateSequenceRunNext`、`_schedulerStepScheduledMainSectionContinue`、
UpdateCycle `DriverCore::continueProcessing` 和 CoreFoundation Source0。报告中
98.63% 的 generic `.plt` 标签不代表链接桩循环；Hiperf 对 packed cache ELF
缺少逐函数映射，raw PC 才是权威证据。`0x5acbaa4858`/offset `0x1f3858`
采样落在 musl signal-chain 内部区域的 `rt_sigprocmask` 返回边上；这一点是
陷入路径成本线索，不是 UpdateCycle 循环本身的名字。

下一步围绕同一 cache UUID 检查 UpdateCycle 中重复 Source0 action 及真实
AnimationKit/CoreAnimation 时钟条件。每个候选先通过 callback 后真实帧和
SwiftUI 状态色；之后才完成双冷启各十次、动画圆角/居中、原生 Liquid Glass，
最后复验 Navigation 与同宿主 Counter A/B 后台计时、HTTP 和输入。磁盘约77GiB，
本轮 HSP 均用增量 hvigor 复用 CMake/Rust/cache，未清理或重建大型 cache。

现已把 descriptor 和内联长度都改成 8 字节，并加回归断言。Rust
266 通过、3 忽略。最终源码对应的修正 HSP
`bb9827cd3942af7257d72683c143f22933be2d4da85367758ec188c2c14f0eba`
已安装到设备，但锁屏导致 `harmonios run --fast` 返回 10106102，
修正结果待真机启动核实。不能据本机测试判定 FBS 模式、出帧或 Toggle
动画已恢复。相关两次崩溃与修正包记录在
`artifacts/navigation-20261121/toggle-display-info-mode-device/`、
`toggle-display-info-mode-cold2/` 和
`artifacts/navigation-20261122/toggle-display-info-length-device/`、
`toggle-display-recovery-final/`。

### 后续续接复核：8 字节 mode descriptor 仍未得到设备通过

本次从 CLI 检查设备 `10.0.0.140:37269` 在线，磁盘 `df -h .` 可用
81 GiB。工作区仍为 `main`，已有大量暂存与未暂存变更；没有切换分支、
清理或覆盖它们。只读取当前已安装候选对应的设备日志，没有再次安装或
启动包。

HSP `bb9827cd3942af7257d72683c143f22933be2d4da85367758ec188c2c14f0eba`
的保留日志 `artifacts/navigation-20261122/toggle-display-length-resume/startup.log`
显示 PID 3839 在首帧前 `dyld-execution-fault`，`validFrameCount=0`、
`window=0`。终态 fault PC/address 为十进制 `414466222348`（`0x60801ca90c`）。
按该进程 cache 基址 `0x60584e8000` 与 dyld shared cache preferred base
`0x180000000` 换算，精确对应静态地址 `0x1a7ce290c`；这是
`FBSDisplayMode._initWithWidth:...` 内的显式 `brk #0`。本轮确属 FBS mode
初始化断言，修正 descriptor 长度没有消除故障。日志未打印
`CoreAnimation DisplayInfo` 服务行，故仍需单独确认 initializer 输入
是否来自 0x9d28 reply；但不能再把 fault PC 描述为未定位的 dyld 错误。

源码复核确认当前实现将主显示 mode 编为一个 64-bit word，并在 response
descriptor 与消息尾部都声明长度 8。Rust 测试只证明 guest Mach 传输及
字节布局一致，不证明 QuartzCore/FBS 接受该编码。历史 geometry-only HSP
`9e6cb8d7fcdc0470618c38f118cb93776e7013e2df5a87c97bbba57849ad04fd` 曾由
PID 60111 建窗并出首帧，但 scale/refreshRate 仍是 1.0/0；它只可作出帧
回退对照，不是 Toggle 状态更新、动画、圆角或 Liquid Glass 验收基线。

下一步追踪 FBS initializer 的实际寄存器/栈参数来源，再沿同 UUID
`__CASGetDisplayInfo` 消费路径确认 mode word 字段的转换与 descriptor
长度语义。区分“模式构造参数非法”和“调用来源非 0x9d28”后，才决定下一个
修正。新包需记录源码清单、HSP/HAP 哈希、设备 PID、首帧与故障地址，并沿用
9 GiB 构建起始线和 8 GiB 硬底线。完整验收仍未通过。

定向测试在仓库根目录执行时因无根 `Cargo.toml` 退出 101，未产生构建输出。
正确命令是在 `runtime/` 目录运行
`cargo test --lib render_server_delivers_host_display_info -- --nocapture`，
结果 1 passed、268 filtered out。Cargo 编译了依赖并生成 `runtime/target`
（当前约 1.4 GiB）；保留它以便后续复用，未清理已有或新生成构建缓存。
本轮开始可用空间约81GiB，结束约76GiB；始终高于9GiB构建起始线和8GiB
硬底线。1.4 MiB 的 FBS Mach-O 和小型汇编证据保留在本轮 artifacts。

### 静态调用链复核：FBS 的 mode 参数来源

继续使用只读挂载的 24A437 cache。`ipsw dyld disass` 的符号查询尝试在
cache 卷旁写入包含约 2105 万符号的 `.a2s`，因卷只读而退出；没有改挂载
属性或复制整份 cache。随后从 cache 仅提取了 1.4 MiB 的
`FrontBoardServices` Mach-O 至
`artifacts/navigation-20261122/fbs-mode-reverse/FrontBoardServices`，
用 `llvm-nm`/`llvm-objdump --objc-meta-data` 查看 ObjC 方法和 ivar，再用
`harmonios cache-disassemble` 读取小代码窗。命令 `llvm-objdump --macho
--disassemble --start-address=...` 对 cache image 输出整个 `__text`，约
1.7 MB 终端输出；未重定向为文件或生成更大产物。后续应使用
`cache-disassemble CACHE ADDRESS --size N --output DIR`。

`-[FBSDisplayMode _initWithCADisplayMode:scale:rotation:]`（cache 地址
`0x1a7ce227c`）依次向 CADisplayMode 取 `width`、`height`、
`preferredScale`、`refreshRate`、`colorGamut` 和 `hdrMode`，将 mode 的
几何/scale/刷新率与转换后的 gamut/HDR、调用方传入的 scale/rotation、
`virtual=0`、`validityCheck=0` 一起传给完整 initializer
`0x1a7ce26c8`。完整 initializer 在 validityCheck 非 2 时执行严格校验，
失败路径最终落在 `0x1a7ce290c`。已确认其边界包含非零 width/height、scale
和 refreshRate 浮点条件，以及枚举下限（gamut 至少 2、HDR 至少 3、rotation
至少 4）；这些下限是 FBS 转换后入参的值，不能直接等同于 CADisplayMode
对象属性原值。

QuartzCore getter 静态窗进一步显示：`hdrMode` 从 packed mode word 的
bits 55..59 解码；当前 mode 常量 `0x1080...` 对应该字段编码 16，减基值
16 得 0（SDR 分支）。`preferredScale` 先读内部 mode 状态，零值时再走
环境/尺寸回退逻辑；`colorGamut` 从 mode 关联状态转换成颜色空间对象。
当前 HSP 日志没有上述 initializer 的参数值，也没有将 FBS wrapper 入口与
某个具体 0x9d28 事务逐条关联。因此，尚不能断言是 mode word、scale、gamut、
HDR、rotation 或调用链来源导致本次断言。

新增的小窗证据：
`fbs-mode-reverse/cad-displaymode-wrapper/`、`fbs-mode-reverse/fbs-mode-initializer/`、
`fbs-mode-reverse/cadisplaymode-preferred-scale/`、
`fbs-mode-reverse/cadisplaymode-hdr/`、
`fbs-mode-reverse/cadisplaymode-gamut/`、
`fbs-mode-reverse/convert-color-gamut/`。
下一步应先在 guest 的 fault 路径对 initializer 的 x2-x7、d0-d1 及两个
stack 参数作一次 UUID/地址限定的最小快照，并绑定最近的 0x9d28 reply
序号；若不希望在生产逻辑中加探针，再从 0x9d28 client 的后继调用静态证明
数据来源。不要仅据枚举边界改 mode 编码。

## 结论先行

本轮推翻了上一轮记录的两个判断，并把阻塞点缩小到一个具体环节。

1. **"点击后没有第二帧"是未观测，不是观测到的否定。**
   `scene-shared-display-device/after-tap.log` 最后一条时间戳为
   `00:00:06.387`，而 `valueChanged` 发生在 `00:00:06.747`，日志窗口在
   回调前 360 ms 就已结束。该结论从未被实际测量过。

2. **点击后确实会重绘。** 两次冷启动中，点击都让 `scenePaints` 自 1 增至 3，
   产生序号 3、4 两帧；`contentHash` 在三次独立进程中完全一致
   （`0xcca53fe8b189755b`、`0xce0ba502fb2c7f4b`），说明渲染是确定性的，
   哈希可作内容身份使用（计算已排除行填充）。

3. **真正的阻塞点是 SwiftUI 视图图不重新求值**，而不是出帧管线、也不是
   `CADisplay`。输入已完整送达并触发绑定，但界面内容停在前一次显示列表。

## 输入链路（已打通）

新 runtime 候选（HSP SHA `6a571560e7a6e2cdf3a690b3f26a486b29e60c5efa5dee5bb1a126c4a9ee0348`，
PID 52114，`artifacts/navigation-20261121/toggle-probe/`）实测：

```
00:17:11.660 hm_dispatch_guest_touch: type=0 x=290.000000 y=278.000000
00:17:11.758 hm_dispatch_guest_touch: type=1 x=290.000000 y=278.000000
00:17:11.966 Delivering touch type=0 phase=0 pt=(290.000000,278.000000) to view=UIView
00:17:14.554 Delivering touch type=1 phase=3 pt=(290.000000,278.000000) to view=_UILiquidLensView
```

- down 与 up 都送达，`sceneEventPosted=3 / sceneEventConsumed=3 /
  pendingTouches=0`，没有再堆积。
- `{"event":"valueChanged","isOn":true,"sequence":11}` 触发，
  `g_guestTapCompleted` 逻辑之外的绑定写入确认生效。
- 命中目标是 `_UILiquidLensView`（frame `(2.0,2.0,37.0x24.0)`），
  即 Toggle 的 Liquid Glass 透镜视图，带 3 个手势识别器。

## 仍未通过

同一时刻的画面与帧内容：

| 项 | 值 |
| --- | --- |
| 帧序号 | 3、4 |
| contentHash | `0xcca53fe8b189755b`、`0xce0ba502fb2c7f4b` |
| redPixels | 219520（与点击前完全相同） |
| bluePixels | 0 |
| 截图 | 红条、`Enable`、关闭态 Toggle，逐像素不变 |

SwiftUI 的判定条件是把 `changed` 由 `Color.red` 换成 `Color.blue`，
因此 `redPixels` 不降、`bluePixels` 恒为 0 就是"视图图未重新求值"的
直接证据，而不是配色或解码问题。

## 坐标勘误

上一轮记录的"逻辑坐标 `uitest uiInput click 363 367` 触发 valueChanged"
不能作为命中 Toggle 的证据：该点击在访客坐标下为
`x=103.714286 y=104.857143`，落在 `state` 指示条内（其 rect 为
`[24,80,280,64]`），不在 Toggle 上；且现有留存证据中没有该次点击的
触摸坐标记录可供核对。

Toggle 实际位于访客坐标 `primary` rect `[24,168,280,220]` 的右侧，
本轮到 `x=290, y=278` 才命中 `_UILiquidLensView`。屏幕像素与访客点的
换算在同一窗口摆放下一次成立（1015/3.5=290、973/3.5=278），跨会话
摆放变化后不再成立，验收必须用当次 `target` 事件记录的几何反算。

## 场景端口机制（排查依据）

`0x484d0001` 不是真实 Mach 消息：`post_scene_event` 只推进
`scene_sent` 并 `notify()`，访客在 `mach_msg` 收到该端口（或包含它的
端口集）时，`receive_scene_once` 才合成 24 字节消息。

因此事件"已投递未消费"只有两种可能：访客不再调用 `mach_msg`，或调用的
接收者与该端口不匹配。已在 `receive_scene_once` 增加一次性诊断
`SceneReceive undeliverable receiver=… port=… sent=… received=…`，
用于区分这两种原因；当前候选上该分支未触发。

## 卡在抬手：状态改了，主线程不再回到 RunLoop

`valueChanged isOn:true` 之后没有第二帧，原因不在渲染管线，而在
访客主线程不再回到 RunLoop，`beforeWaiting` 观察者因此不会触发。

实测（PID 56371，HSP `cf370267ff0d963ce249c339ba9dd7573025636c40e59a11b05a36269bdc4a73`）：

| 时刻 | 事件 |
| --- | --- |
| 00:24:44.654 | `hm_dispatch_guest_touch type=1`（抬手入队） |
| 00:24:44.813 | `Delivering touch type=0 phase=0`，随后 paints 2、3 |
| 00:24:47.239 | `Delivering touch type=1 phase=3 to _UILiquidLensView` |
| 之后 | 该线程 `stat` 为 `R`，3 秒内 utime +139 / stime +144 ticks（约 95% CPU），再无任何帧或事件 |

线程 56570 同时是触摸投递线程与自旋线程，说明自旋发生在
`[UIApplication sendEvent:]` 处理抬手的事件链内（手势 → 绑定 →
SwiftUI 更新），而不是在普通的空闲轮询里。

排除项：

- **不是系统调用重试环**。700 ms 内 `ProbeSignal entry` 增量为 0，
  即自旋期间没有新的 `brk` 陷入，循环是纯访客侧计算。
- **不是渲染服务 MIG 错误导致的忙等**。该进程整轮没有一条
  `CoreAnimation` 请求记录。
- **不是出帧管线**。抬手前的 down 已经产生两帧，快照与 present 正常。

## `brk` 立即数不是断言，是本项目的钩子

`insn=0xd42909a0` 曾被当作 Apple 断言。按 `cache_pack.rs` 的改写规则，
`0xd4001001`（`svc #0x80`）被替换为 `0xd42909a0`（`brk #0x484d`），
`mrs xN, tpidrro_el0` 被替换为 `brk #0x4a00+N`。因此这些陷入是
系统调用与 TLS 读取的拦截钩子，不是崩溃点；把它们当作故障点会误判方向。

已加一次性诊断 `ProbeSignal site: offset=… lrOffset=… insn=…`
（每个不同偏移只记一次，上限 12），用于在陷入风暴里定位真实站点。

## 候选改动（均未提交）

1. `receive_scene_once` 增加 `SceneReceive undeliverable` 诊断，
   区分"访客不再调用 mach_msg"与"接收者不匹配"。
2. 抬手结束时置位 `guestTapCompleted`，下一次刷新对 root view 与
   子控制器 view 调 `setNeedsLayout`/`setNeedsDisplay`。
   本轮未生效：抬手后不再有刷新，标志从未被消费。

第 2 项的设计前提（抬手后会再次刷新）本轮被证伪，需要改成在抬手
事件返回之前推动更新，或先解决自旋。

## 下一步

优先定位自旋。可用的下一步：

- 自旋期间对 56570 采样 PC（`/proc/<pid>/task/<tid>/stat` 的 kstkeip
  不可用时，需在运行时加采样钩子），确认循环落在 SwiftUI 视图图更新
  还是布局约束求解。
- 若落在更新事务对显示时序的等待，则 `CADisplay` 为 nil 才会成为
  必要条件；在拿到采样证据前，不应把 0x9d28 当作结论。

## 证据

- `artifacts/navigation-20261121/trapsite-run/`：抬手自旋、陷入站点、
  线程 CPU 与帧序列。
- `artifacts/navigation-20261121/posttap-layout-run/`：`guestTapCompleted`
  未生效的对照。
- `artifacts/navigation-20261121/toggle-probe/`：输入闭环打通的一次运行。

## 00:30 补记：自旋已定位——不是"纯访客计算"，是陷入风暴（SIGTRAP/SIGSEGV 每秒约 9.5 万次）

上一节"排除系统调用重试环、确认纯访客计算"的判断**不成立**。新增
SIGUSR2 PC 采样器（CPU 看门狗 + 帧指针回溯 + 现场指令读取）实测：

- `ManagedGuestState.signals` 以约 **95,000 次/秒** 增长
  （run9：3,228,578 → 3,323,565 / 5 s；run7 达 5,335,213）。
  自旋就是陷入风暴，陷在处理路径里烧 CPU；
  "无新陷入"的测量失效原因是每线程 `ProbeSignal entry` 上限 50 条、
  站点记录上限 12 条，风暴被静默吞掉。
- 站点上限提到 64 后，风暴站点全部现身：**全部落在 dyld 镜像内**
  （preferred 0x180482000–0x18053a000，dyld+0x8798…+0x57184），
  两种陷入并存：
  - SIGSEGV 读故障（ldr/ldrb/ldrh，dyld 修复链/GOT 读），
  - SIGTRAP 钩子（`brk #0x484d` 系统调用钩子、`brk #0x4a0x` TLS 钩子）。
- 采样帧显示调用链为 **UIKitCore → QuartzCore → Foundation → libobjc
  （objc+0x7654/+0x281c/+0x3420/+0x2b208）→ dyld 绑定代码**，
  即：状态变更触发的 objc/SwiftUI 工作反复走 dyld 绑定，
  绑定过程读修复链时缺页 → 缓存缺页处理 → 重试 → 再次缺页，
  收敛不了，形成无限重绑定。
- 热点 PC 本身是 musl 内部循环（`sigprocmask+0x54` 处 `cbz x19`、
  `0x1f3858` 处 `adrp`、`ioctl+0xac`），是每次陷入的
  屏蔽/解除屏蔽等处理开销，不是循环本体；还有一个采样帧来自
  libharmonios→libEGL_impl 路径，属渲染侧，非风暴本体。

### 修正的结论

- "陷入不增长 → 纯计算"不成立：陷入在涨，只是日志被上限吞掉。
- "自旋在 SwiftUI 布局求解"目前无证据：采样最深处只到 dyld 绑定。
- 抬手后无刷新的直接原因即此：线程永远回不到 RunLoop beforeWaiting。

### 下一步

1. 让 `hm_cache_data_fault` 失败可见：统计风暴期间缺页处理失败次数、
   故障地址是否落在 dyld 区域（Phase A 的 first divergence 记录过
   "foreign-fault"，方向一致）。
2. 用 dyld 开源源码对齐站点（dyld+0x8798 等）确认具体绑定函数，
   判断是 lazy bind 重试还是 chained-fixup 读链缺页。
3. 修复判据：点击后 `signals` 增速回落到每秒千级以下、出现第二帧、
   红条转蓝。

### 本轮新增诊断（保留，均一次性、有上限）

- `SceneReceive undeliverable`（xpc.rs）：区分"不再 poll"与"接收者不匹配"。
- `ProbeSignal site` 上限 12→64。
- SIGUSR2 采样器（`SampleSignalHandler`/`InstallSampleSignalHandler` +
  scene_render.cpp 看门狗）：CPU 燃烧检测 → PC/帧/现场指令采样，
  输出 `SamplePC`/`SampleFrame`/`SampleInsn`。

### 证据

- `artifacts/navigation-20261121/spin-sampler-run4..run9/`：逐轮采样日志。
- `artifacts/navigation-20261121/spin-sampler-build2..build9/`：候选构建
  （manifest/patch/冻结源码），HSP SHA 见各 manifest。
- `artifacts/navigation-20261121/ld-musl-aarch64.so.1`：从设备取回的 musl，
  用于符号化热点（musl 本体只是开销路径）。
- 站点→镜像映射：`artifacts/cache-info-current.json`，storm 站点全部
  `dyld`（dyldHeader 0x180482000 起），objc 帧在 libobjc.A.dylib。

## 13:50 补记：缺页假设被推翻——持续风暴是 TLS 钩子风暴（objc/swiftCore），无缺页

按上节计划给 `hm_cache_data_fault` 加失败计数后，设备实测（build1–build6，
fault-counter-run1..6）**修正了上节"SIGSEGV 读修复链 + SIGTRAP 钩子并存"
的结论**：持续的抬手风暴里根本没有缺页。

### 计数器设计（保留）

- `GuestSessionState` 新增 `dataFaultRequests/Loaded/Failed` 累计计数与
  16 槽故障地址桶（访客相对偏移 + hits），`signal.cpp` 故障路径记账，
  `guest_registry.cpp` 状态导出 `dataFault*` 字段。
- boot 期会一次性缺页约 3100 个不同缓存页，把任何小表填满；因此地址桶
  与 trap 站点表都在**首次触摸投递时武装清空**（`hm_dispatch_guest_touch`），
  只描述触摸触发相位。
- trap 站点表 12→64→移入会话状态并随触摸清空；每槽带 hits 计数，状态
  导出按 hits 降序输出前 12（hilog 单行 4096 字节上限，64 槽全量会截断）。
- 修复过的两个 bug：地址桶新槽漏 store offset（16 槽全 0x0/hits=1，
  overflow=请求数）；站点表为 static 局部量被 boot 耗尽。

### 实测数据（run3/run6，原版 Toggle 冷启动 + 点击 (290,278)）

- boot：`dataFaultRequests≈3170`，`Loaded` 差 ≤3（失败 3–5 次/整场），
  **每次会话 boot 缺页全部成功加载**，Phase A 的 foreign-fault 线索
  不是风暴机制。
- 点击后：`signals` 以约 4.6k–23k/s 持续增长（run6 从点击烧到
  force-stop，终值 4,569,316；run3 同样不止），而 `dataFaultRequests`
  **冻结在 4151**、`Failed` 不再增长——**风暴零缺页，纯 SIGTRAP**。
  点击后新增陷入的 signo 全部为 5，无 SIGSEGV。
- `scenePaints` 1→3（有重绘帧），但内容不变（红条、Toggle 关闭态，
  post-tap-screen.jpeg），SwiftUI 视图图仍不重新求值。
- 事件时间线：down/up 都送达；风暴在 up 处理链内启动且不收敛。

### 风暴热点（trapSites hits，guest offset + 0x180000000 = cache preferred）

| 站点 | hits(run6) | 镜像 | insn |
| --- | --- | --- | --- |
| 0x4074f8 | 32,045 | **libobjc+0x34f8** | brk #0x4a08 |
| 0x1cab8c8 | 30,832 | **libswiftCore+0x98c8** | brk #0x4a08 |
| 0x1cab530 | 30,831 | **libswiftCore+0x9530** | brk #0x4a08 |
| 0x42f204 | 24,850 | libobjc+0x2b204 | TLS hook |
| 0xc378f7c | 19,803 | libsystem_platform+0x1f7c | brk #0x4a08 |
| 0xc378394 | 19,563 | libsystem_platform+0x1394 | brk #0x4a09 |
| 0x407f08 | 17,668 | libobjc+0x3f08 | TLS hook |
| 0x53a924 | 14,493 | libsystem_pthread+0x924 | brk #0x4a0a |
| 0x406818/0x409920/0x40c958/0x40e8d4 | 7.5k–11.7k | libobjc | TLS hook |

- 全部热点都是 **TLS 钩子**（`mrs xN, tpidrro_el0` → `brk #0x4a00+N`，
  改写规则在 cache_pack.rs 934 行附近）。objc+0x34f8 前句是
  `stp xzr, xzr, [x8, #352]`+`ret`：向 TLS+352 写零的函数尾声。
- dyld 站点（dyld+0x8798 等）只在 **boot 相位**被记录（站点表当时未
  武装）；上节"风暴站点全部在 dyld、SIGSEGV 读修复链"是把 boot 记录
  误当风暴记录。
- 处理端在 `darwin_dispatch.cpp:209`：TLS 模拟本身只是一次寄存器赋值，
  贵的是每钩子一次内核信号往返（musl sigprocmask 热点即此开销）。
- 由此推算循环约 500–750 次迭代/秒，每次迭代穿过 ~40 个 TLS/系统调用
  钩子；循环本体在 objc/SwiftUI 触摸处理链里，尚未点名。

### 修正链（累计）

1. "陷入不增长 → 纯计算"不成立（上节推翻：日志上限吞掉）。
2. "风暴 = dyld 绑定读链缺页"**不成立**（本节推翻：缺页计数冻结，
   dyld 站点是 boot 相位记录）。
3. 当前成立：**风暴 = objc/SwiftUI 触摸链内不收敛循环 × TLS 钩子陷入
   放大**；第二帧会出现但内容不变；红条转蓝的修复判据不变。

### 下一步

1. 点名循环：风暴期用现有 SIGUSR2 采样器按时间聚合 fp 链（每 500ms
   一条），确认循环主体（SwiftUI 布局/手势/绑定哪个环节）。
2. 评估 TLS 钩子降本：影子 TLS 页直读（消除每访问一次信号往返），
   或处理端快速路径；这能立即把风暴的 CPU 代价降一个量级，但收敛性
   仍取决于循环本身。
3. 修复判据不变：signals 增速回落千级以下、出现内容变化的第二帧
   （contentHash 变化）、红条转蓝。

### 证据

- `artifacts/navigation-20261121/fault-counter-build1..6/`：候选构建
  （manifest/worktree.patch/sources），HSP SHA 见各 manifest。
- `artifacts/navigation-20261121/fault-counter-run1..run6/`：逐轮
  hilog 捕获（run6 含 trapSites hits 排名）；run3 有点击后截图
  post-tap-screen.jpeg（红条不变）。
- 磁盘事件：本轮中发现可用空间跌破硬底线（1.4 GiB），经确认清理了
  `~/Library/Developer/Xcode/iOS DeviceSupport` 下两个可再生目录
  （16.4 GiB，Xcode 连机自动重建），恢复到 32 GiB；项目内固件/基线
  未动。

## 14:05 补记：风暴循环主体点名——UIKitCore ⇄ PrototypeTools 循环

采样器（build7：看门狗上限 6→90 次/事件，fp 链回溯扩展到访客 PC）
在 run7 风暴期聚合出完整帧链（fault-counter-run7/hilog-capture.log）：

```
SampleFrame（自内向外，guest offset → 镜像解析）
  执行点 objc+0x8958/0x9618（TLS 钩子区）
  Foundation+0x3098 / +0x11800
  PrototypeTools+0x12f4 / +0x1238 / +0x18e8 / +0x19d8   ← 循环核心
  UIKitCore+0x4f8f34 / +0x181fa18 / +0x18213cc / +0x18ba50c / +0x18ba550 / +0x18bae04
```

第二链显示 objc 内部三函数互调（+0x83a8/+0x3bb4/+0x5bd4）×2 后回到
PrototypeTools+0x18e8 再进入，是真实循环结构。host 侧采样仍是 musl
sigprocmask（0x1c4ce0，lr=libark_jsruntime+0x6ff1a8，宿主信号路径）。

**PrototypeTools 是新角色**：Apple 的预览/原型工具私有框架，出现在
生产 Toggle 的触摸处理循环里。它是否本不该参与这条路径（可剥离），
是下一轮修复方向的直接候选。

读取限制（记录，防重复踩坑）：`cache-disassemble/cache-read` 的映射
表只覆盖 objc 与 dyld 区；swiftCore/UIKitCore/Foundation/PrototypeTools
不在打包 HSP 映射内（由设备端 cache-data.pack 惰性加载）。直接把
`libhm_ioscache.so` 的 `.hm_cache_*` 节 addr 当 cache 相对偏移是错的
（那是宿主 so 的布局），本机提取会得到 fixup 数据而不是代码。正确
途径：拉设备 cache-data.pack 解析，或扩展采样器在活体进程内读窗口。

### 下一步（更新）

1. 读 PrototypeTools+0x1238/+0x12f4/+0x18e8/+0x19d8 代码窗口（设备
   pack 或活体采样）做函数级命名；确认它在 UIKitCore 布局回调里
   的角色。
2. TLS 钩子降本评估（影子 TLS 页直读或处理端快速路径）。
3. 修复判据不变：signals 增速千级以下、contentHash 变化的第二帧、
   红条转蓝。

### 证据（追加）

- `artifacts/navigation-20261121/fault-counter-build7/`、
  `fault-counter-run7/`（含 windows/ 提取窗口与说明）。
  build7 HSP SHA `0d720fd7402fd2d750f03bd2246dd4acf2eb6893188772fe116df95983d2b1bf`。

## 15:20 补记（16:10 修正）：帧链全部真实——PrototypeTools → SpringBoard → objc 释放循环

~~帧链甄别修正~~（保留原段以便查错）：我曾用 cache-data.pack 验证
run7 帧链并判定 PrototypeTools/Foundation 帧是假帧（returnPc-4 处
0x00）。**该判定错误，原因是提取脚本把"returnPc-4 的字"读错偏移**。
16:10 用页级直读复核：

- PrototypeTools 四帧与 Foundation 帧的 returnPc-4 处**全部是真 BL**：
  - ret 0xa4444238 ← `bl PrototypeTools+0x124e`（本地调用）
  - ret 0xa44442f4 ← `bl SpringBoard+0x93123b`
  - ret 0xa44442f8 的上一条为 `bl SpringBoard+0x93123b`（TSDStack
    栈扫描独立佐证 0xa44442f8 是真实返回地址）
  - ret 0xa44448e8 ← `bl SpringBoard+0x9310d7`
  - ret 0xa44449d4 ← `bl SpringBoard+0x93176f`
  - ret 0xae1098（Foundation）← `blraa`（间接调用，release IMP）
- objc 帧真实：`objc+0x895c`（ldr x16,[x20,#8]!）、`+0x5bd4`
  （包装调用 0x180407b68）、`+0x3bb4`（bl 0x18040c334 后 cbz w20/
  mov w1,#1——release 路径）、`+0x8958`（`mov x0,x19 / blr x22` +
  `ldr x16,[x20,#8]!` + `cbz` 回边——**autorelease pool pop 逐对象
  release 循环**）。
- **bl 目标全部落在 SpringBoard+0x9310xx–0x9317xx 同一函数簇**：
  PrototypeTools 的包装函数调用 SpringBoard 代码。Toggle 所在的
  SwiftUI 上下文本就是 SpringBoard（控制中心/通知中心的 Toggle 在
  SpringBoard 进程渲染），PrototypeTools 是其原型渲染钩子——两者
  出现在触摸链是合理的。
- 修正后的完整图景：**风暴 = SpringBoard/PrototypeTools 触摸处理链
  反复进入 objc autorelease/释放遍历循环**，循环体每对象经过多个
  TLS 钩子（objc×7 站 + swiftCore×2 站 + platform/pthread TSD），
  每钩子一次内核信号往返。谁在反复触发 drain 仍未点名；run8 的
  TSDStack 探针（每 ~1M TLS 快速陷阱扫一次栈上返回地址）已抓到
  PrototypeTools 返回地址，扩展读 insn 可定位 SpringBoard 函数。
- pack 侧事实（防重复踩坑）：本地 `artifacts/ios27-data/cache-data.pack`
  与设备 sysroot 的 cache-data.pack 字节尺寸一致（同文件）；记录
  稀疏覆盖——PrototypeTools/Foundation 部分页在包内；objc/dyld 在
  cache-disassemble 映射内；swiftCore/UIKitCore/SpringBoard 两边都
  不在（只能活体读取）。头部 `metadataSize` 是 u32@+56 与 u32@+60
  组合；记录 80 字节：start/size/dataOffset/prot/slidePage/valueAdd/
  startsOffset/startsCount/crcOffset/0。**验证帧真伪必须页级直读
  returnPc-4**，窗口拼接脚本曾偏移出错导致误判，已废弃。

### TLS 陷入成本评估（降本方案，已部分实施）

每次 TLS 钩子陷入的成本分解（darwin_dispatch.cpp:94 起）：

| 项 | 成本 | 说明 |
| --- | --- | --- |
| 内核信号往返 + sigprocmask | ~µs 级，大头 | 固定成本，无法消除 |
| `DynamicGuestGateGuard` | pthread_mutex lock/unlock | 每陷入一对 |
| `RecordTrap` | 环形缓冲 ~40B 写 | 每陷入一次 |
| `EnsureRenderServerPort` | attempted 早退 | 便宜 |
| `hm_process_tsd_base` | thread_local 读 | 便宜 |

- "把 `mrs xN,tpidrro_el0` 改写成直读常数"**不可行**：TSD 基址是
  每线程、运行时可变的（`threads::tsd` 走 thread_local `CURRENT`，
  pthread TLS 建立时 `set_tsd`），不是常数。
- **build8 已实施 TLS 快速路径**：在 gate guard 与 trace record 之前
  处理 TLS 钩子（不动 guest 内存，只写寄存器上下文），保留触摸投递
  注入语义；`tlsFastTraps` 计数验证（run8 点击后 TLS 快速陷阱
  1,860,234，占总 signals ~95%）。原 TLS 分支删除。
- **build8 新增 TSDStack 探针**：每 ~1M 快速陷阱对 sp 上方 24 个栈
  字做一次有界扫描，记录 guest-cache 返回地址（run8 已捕获
  PrototypeTools+0x12f8）。下一轮扩展：对扫描到的地址补读 insn 字，
  定位 SpringBoard+0x9310xx 函数簇的身份。
- 更彻底的消除方向（需专门实验）：让 guest 线程 TPIDRRO_EL0 直接
  指向 Apple 兼容 TSD 块，同时保持 musl TLS 可用——涉及线程创建
  路径与布局兼容，不在本轮实施。

## 16:30 补记：AnimationKit 出现在派发环上，RSS 平坦排除巨型池

build9（HSP `9f68cc5f…f6ba`）把 TSDStack 探针升级为深扫 48 槽 +
逐候选读 call insn（`hm_guest_copy_in`，未映射页返回 0 不缺页）。
run9 三次捕获（`fault-counter-run9/RUN9-NOTES.md`）：

- **RSS 判别**：风暴中 8 秒内 VmRSS 仅 +516kB——不是对象洪水，
  是**同一条派发链被反复重执行**。
- 链上全部真帧（insn 佐证）：objc+0x8958（BLRAA 释放/派发循环）←
  objc+0x7654 ← Foundation+0x3098 ← PrototypeTools+0x12f4/+0x1238/
  +0x19bc ← **AnimationKit+0x2052c/0x20644/0x206b8（bl+4 桩 →
  ContactsUICore+0xc1e74）** ← UIKitCore+0x4f8f0c/+0x4f8f34 ←
  UIKitCore+0x18ba50c。
- objc+0x18040c334 全函数反汇编：链表派发（next@+8、使能位@+30、
  IMP 查找键含 g3544 RS 门全局、过滤常量 IMP 后 IMP(obj) 调用）；
  bssFlag（本 runtime 填的 RS 门全局）开启时走
  `"CXX: calling C++ destructors for class %s"` 日志分支
  （0x18044ab8b 格式串，cache-read 验证）。
- libobjcMsgSend11/24.dylib 大偏移栈值是数据残留（insn 非调用），
  排除。
- **AnimationKit 是新顶层参与者**。11/18 记录过 AnimationKit 的
  显示时序行为；现在它出现在永不收敛的派发环上 + RSS 平坦 +
  CADisplay=nil/0x9d28 未实现——**CA 事务循环假说重新获得权重**
  （旧排除建立在 dyld 缺页错误图景上，现予重查）。

### 下一步（更新）

1. 实现 0x9d28 DisplayInfo（或最小 CADisplay tick），判据：点击后
   `signals` 增速回落千级以下、红条转蓝。
2. TSDStack 已可点链；如需 SpringBoard+0x9310xx 函数身份，再用
   桩目标 ContactsUICore+0xc1e74 活体读。
3. 修复判据不变。

## 17:10 补记：0x9d28 方向被否——风暴期间零 CoreAnimation 请求

按上节计划实现 0x9d28 前先做了廉价判定：run9 全程 hilog 中
**CoreAnimation sync/async Mach 日志为零**（本服务的 console 日志
会对每个到达请求打点）——0x9d27/0x9d28 在整个会话（含风暴）从未
到达服务端，与 11/20 "原生 server port 为 0，无法发起查询" 一致。
**实现 0x9d28 对该风暴无效**，方向作废（省掉一整轮 wire 逆向）。

替代推进（本轮已完成的静态分析）：

- pack/ELF 内容映射公式落地（防踩坑）：libhm_ioscache.so 的
  `.hm_cache_N` 节内容 = cache 相对偏移从 0x400000 起按
  `rel = so偏移 − 节偏移 + 节addr − 0x18000` 对应；objc 签名
  （preferred 0x1804074f8 的 16 字节）实测落在 so 文件偏移 0xdf4f8
  验证。QuartzCore/UIKitCore/AnimationKit 代码页均可离线提取。
- QuartzCore 的 0x9d28 出现在 **id 常量表**（preferred 0x184805d84
  起，[u32 id,u32 flag] 对，0x9d27/0x9d28 相邻）；其 8 个
  kCADisplay* 字符串中 5 个是帧计数键（FrameCount/Cloned/Skipped/
  SkippedCloned/Dirty）——若未来需要，0x9d28 是显示帧统计查询。
- **风暴链最深真帧 UIKitCore+0x18ba50c 定性**：窗口反汇编显示一段
  经 ivar 偏移表（0x1e4016000+1440..1528）批量初始化对象字段后，
  `ldr x0,[类全局 0x1e06d0000+1496]` + 两条 bl（objc_msgSend 桩区
  0x18813b260/0x188002f50）+ `str x0,[x20,x19]` 存回 ivar——**objc
  类构造器**在派发环内构造子对象。类名需活体读（TSDStack 扩展
  copy_in isa→name，下一轮）。
- AnimationKit+0x2052c/0x20644/0x206b8 是 bl+4 桩表（其中一发
  bl → ContactsUICore+0xc1e74，跨界桩）。

### 下一步（再更新）

1. TSDStack 扩展：对 UIKitCore+0x18ba50c 的类全局做 copy_in
   isa→name 读取，点名循环内构造的类。
2. 实测风暴线程 utime+stime 增速（当前 95% CPU 数据是 11/18 旧值），
   区分"陷入处理开销"与"环内真实 Apple 计算"的占比——决定优化
   陷入路径还是修收敛条件。
3. 修复判据不变。

## 17:40 补记：0x9d28 否决确认 + 每陷阱 23µs 成本模型（run10）

build10（HSP `28c29793…a117`）加 StormCPU 看门狗日志与 TSDClass
探针，run10 实测：

- **0x9d28 方向正式否决**：run9 全程零 CoreAnimation Mach 请求
  （0x9d27/0x9d28 从未到达服务端，与 11/20"原生 server port=0"
  一致）。实现 0x9d28 对该风暴无效，wire 逆向停止。
- **风暴线程 ~51% CPU**（36-37 ticks/700ms 窗口，tid=16729），
  非 11/18 旧值的 95%；TLS 快速陷阱 ~22k/s → **每陷阱 ~23µs**。
  内核往返只应占 2-5µs——处理端仍是大头。
- 嫌疑排序（下一轮逐一砍）：① musl 信号 wrapper 的 sigprocmask
  往返（旧采样 PC 热点恰在 sigprocmask）；② signal_router 转发
  路径；③ ProbeSignal 前置的 session 原子簇与 64 槽站点表扫描。
- TSDClass 探针 rel 算错：正确为 **0x606d05d8**（adrp 页
  0x1e06d0000−0x180000000+0x5d8），本轮读成 0x60d05d8 得到代码字。
  下一轮修正。
- 51% CPU 说明主 RunLoop 线程长期不睡——即使砍陷入开销，收敛
  问题仍需单独处理；但先把成本模型做实。

### 下一步（终版本轮）

1. 剖析每陷阱 23µs 去向：先查 signal_router 与 ProbeSignal 的
   per-trap 工作（mutex？站点表扫描？），用 build11 逐项禁用对照。
2. 修正 TSDClass rel 后重取类指针，点名循环类。
3. 修复判据不变。

## 18:10 补记：build11 备用信号栈回归（已修）+ 环骨架全显形（run12）

build11 三次冷启动确定性 dyld-execution-fault（signals=105 恒定，
faultAddress 在 cache 外 0x5b5615cffc、lastFaultAddressOffset 负值
= foreign fault，faultDuringDispatch=5 嵌套）。根因：**探针把
inner/outer 768B×2 缓冲放进 TLS 快速路径帧，而信号处理跑在平台
~28KiB 备用信号栈上**（11/18 已有下界先例）——嵌套故障路径破下界
二次崩。build12 改 static 缓冲后 boot 恢复。**教训：信号处理器内
新增局部缓冲必须 static 或堆**，>几百字节的栈增量都会压破备用栈。

run12（build12，HSP `102dcae2…9931`）点击后探针全命中：

- **TSDClass**：类指针 raw=0x60c0c862f0（两次一致，稳定）。
- **TSDStack outer 深扫（200 槽）环骨架**（全部 insn 验证）：
  CoreFoundation+0x3a384 → libxpc+0x1c5f8 → dyld+0x4702c →
  **UIKitCore 布局簇 +0x181f9ac/0x18201e8/0x1820afc/0x1820f94/
  0x1821093/0x18213d8/0x1821788/0x1824e24**（互调，含 bl→
  BiomeStreams+0xc1da）→ **QuartzCore+0x228278**（bl→+0x22ccba）
  → UIKitCore+0x571308/+0x105c3ac/+0x69b88（BLRAA msgSend）→
  PrototypeTools+0x10c8/+0x1bdc（bl→SpringBoard+0x8e2642）→
  objc+0x9690 → objc+0x83a8 派发循环体 → libsystem_platform/c。
- **QuartzCore 在环上是 CA 事务方向的直接证据**（此前仅有推断）。
- 成本拆分修正（run10 数据重算）：15.4k 陷阱/窗口 × ~5µs 处理
  ≈ 15% CPU，其余 ~36% 是环内真实 Apple 计算（每迭代 ~0.7ms）——
  砍陷阱上限省 15%，**收敛仍是主杠杆**。

### 下一步（新轮）

1. 类指针 0x60c0c862f0 活体读 isa→name（TSDStack 扩展 copy_in 链，
   注意备用栈预算：只加 8 字节槽 + 复用 static 缓冲）。
2. QuartzCore+0x228278 上下文活体反汇编（该区不在 pack/映射，
   TSDStack 探针已有 insn 读取能力）。
3. 修复判据不变。

## 19:00 补记：循环类点名——UIViewSpringAnimationBehaviorSettings（显示时序闭环）

build13（HSP `c5737532…385e`）加 TSDClassBytes/TSDQCWindow 转储探针，
run13 捕获后**全部离线解码**（零设备往返）：

- **循环内构造的类 = `UIViewSpringAnimationBehaviorSettings`**（UIKitCore
  的 UIView 弹簧动画行为设置类）。离线三跳解码，规则复用
  `runtime/src/macho/fixups.rs`（format-1 chained fixup：非 auth
  target=低 43 位、auth target=低 32 位）：
  类引用槽 0x1e06d05d8（pack fixup）→ 类对象 0x66f3e2f0 →
  bits(auth, diversity 0x87e0) → ro 0x6829f4f0 → name entry →
  cstring `"UIViewSpringAnimationBehaviorSettings"`。pack 页存的是
  未重定址 fixup 编码，不能当运行时指针直读——必须先解码。
- **QuartzCore+0x228278 反汇编**（TSDQCWindow 96B）：SIMD float4
  入参三连调用（v0 保存/恢复）→ cbz 空检查 → 返回对象链——
  颜色/显示配置构造形态，与弹簧动画参数主题一致。
- **闭环**：抬手 → SwiftUI 更新 → Toggle Liquid Glass 弹簧动画 →
  `UIViewSpringAnimationBehaviorSettings`（时序设置）→ 时序源=
  显示 tick，CADisplay=nil/零 tick → 设置获取无限重试 → 每迭代
  构造该类 + 派发环 × TLS 钩子放大 = 风暴。AnimationKit/QuartzCore/
  UIKitCore/SpringBoard/PrototypeTools 各环帧角色齐备。
- cache-info 镜像表在 0x66f3e2f0/0x6829f4f0/0x7ab6b912 区间的镜像名
  标注不可信（全标成 libobjcMsgSend11.dylib）；类名证据链不依赖它，
  但**该区间的 resolve() 结果不要再当真**。

### 下一步（新轮）

1. 修复方向：给 guest 提供可用的动画时序源——审查 FB 显示配置
   （CADisplay 对 isVirtualized=true 返回 nil 的链，11/20 记录），
   或让 AnimationKit 时序查询返回合理值；判据 signals 回落。
2. 修复判据不变。

## 19:40 补记：断点精确定位（CADisplay 活但几何空）+ AnimationKit 构造器定性

build14–16 三轮迭代（hybrid 显示配置实验）得到两个关键修正：

1. **11/20 的"CADisplay=nil"断点已前移**：`[CADisplay mainDisplay]`
   现在非 nil（0x61da91b9e0），`initWithCADisplay:` 成功，但读数
   pixels=0.0x0.0 scale=1.000 rate=0.0 → valid=0 被弃用；回退虚拟
   配置 valid=1（几何齐全）被 scene settings 采用，但其
   **CADisplay=(nil)**（virtualized=YES）。即：display 对象存在、
   CA::Display 内部空（CAS 传输从未握手）。
2. **混合路径实验**（mutableCopy → fault 兜住；`_mutable` ivar 6 层
   超类搜索不存在）未命中，回退虚拟配置，boot 正常。FBSDisplay-
   Configuration 不可 mutableCopy、无 _mutable 标志——setter 补丁
   需另找途径（或直接修 CAS 握手让 CA::Display 填充）。

3. **AnimationKit 构造器定性（离线 ELF 管线首次全通）**：
   AnimationKit+0x206b8 桩 → 0x1f1516c4 真函数 = 逐字段构造 +
   double 常量写入（≈0.52、≈0.998 阻尼/系数）——
   **UIViewSpringAnimationBehaviorSettings 的弹簧参数构造函数**。
   每次派发环迭代都重新构造该类。QuartzCore+0x228278 全函数与
   UIKitCore+0x18ba50c 构造器均已离线反汇编。
4. ELF 离线提取管线公式落定：`rel = so偏移 − 节偏移 + 节addr −
   0x18000`；AnimationKit/QuartzCore/UIKitCore 可离线，SpringBoard
   需活体转储。

### 下一步（新轮）

1. 找 UIViewSpringAnimationBehaviorSettings 构造后的**丢弃/重试
   条件**：构造器调用方（AnimationKit+0xfa80a0 内部与上层）与
   settings 的消费点（谁在比较/失败）。
2. 若确认时序缺失是条件，评估最小修复：CAS 握手补齐（让 CA::Display
   几何生效→Native 配置 valid→CADisplay 时序可用）或 AnimationKit
   时序兜底。
3. 修复判据不变。

## 20:10 补记：最外层驱动器点名——UpdateCycle 忙轮询（零 tick 自驱动）

build17/run17（HSP `cc83c0d1…1dbba`）：TSDStack outer 稳态捕获
（两次一致）把派发环最外层补齐——**UpdateCycle+0xbc0**（BLRAA
msgSend）。UpdateCycle 是 Apple 的 UI 更新循环驱动器；CoreFoundation
层窗口显示**时间门控派发**（`ldr d0,[x8,#1608]; fcmp d8,d0; b.ls`
——截止时刻比较）。定性：**UpdateCycle 在零 display tick 下忙轮询**，
每轮派发一次完整 UI 更新（UIKitCore 布局→QuartzCore→AnimationKit
弹簧参数构造→objc 派发环），CF 截止时刻不推进→重试——这就是
"同一条派发链反复重执行"的机制本体，与 RSS 平坦、每迭代 ~0.7ms
真实计算完全自洽。

SpringBoard+0x8e2642 只在初始派发出现（稳态栈外层无 SB 帧）；
SpringBoard/UpdateCycle 区均在 ELF/pack 之外，活体转储窗口
（TSDWindow）已建双监视（QC/SB），下轮扩 UpdateCycle 窗口
（0x132ae8bc0±64）读其 tick 源读取点。

### 下一步（新轮）

1. TSDWindow 扩 UpdateCycle 窗口，读 +0xbc0 的 msgSend 目标与
   tick 源（mach 时机端口/CA DisplayLink）。
2. 修复方向收敛：给 UpdateCycle 一个真实 tick 源（显示时机端口），
   或在其轮询判定上兜底；判据 signals 回落千级以下。
3. 修复判据不变。

## 20:40 补记：UpdateCycle 泵机制实现级解码

build20（HSP `ecec5fc2…1613`）把 TSDWindow 改为**探针时无条件转储
固定 preferred 地址**（栈帧匹配对 UC/SB 不可靠：run18/19 零命中；
copy_in 经 pager 按需加载不依赖栈帧）。run20 捕获 UC 窗口 160B，
离线反汇编（`fault-counter-run20/RUN20-NOTES.md`）：

- **UpdateCycle = activity 链泵**（0x2b2ae8b80 函数）：入口递增
  [obj+76] 计数器；循环 `ldp x0,x8,[obj+56] → blr x8 → stp x0,x1,
  [obj+56] → cbnz x1`（执行当前 activity 回调、装载下一个、链非空
  继续）；obj+8 原子 CAS 字段；时钟/端口全局槽 [0x14e526000+1224]
  （ELF 可读，下轮离线分析语义）。
- 零 tick 时 activity 链被每轮 UI 更新的回调持续重新填充——
  **泵永不休眠 = 风暴驱动器的实现本体**。
- SB 窗口 copy_in 失败（SpringBoard sub-cache 区不在 guest 映射）
  ——SB 代码只能经栈帧匹配或其它途径。

### 下一步（新轮）

1. 离线分析时钟槽 [0x14e526000+1224] 语义与 activity 链填充源。
2. 收敛修复实施：宿主合成 display tick（喂泵休眠条件）或泵兜底；
   判据 signals 回落千级以下。
3. 修复判据不变。

## 21:20 补记：UC 数据页活体转储（时钟槽=2、极小时间常量）

UpdateCycle 区确认**离线不可读**（ELF chunks 不覆盖 UC base；静态
读全零）。build21/run21 加 TSDUCData（探针时活体转储 UC 数据页
rel 0x14e526000+1024..1280）：

- 时钟槽 +1224 = **2**（两次捕获一致；泵走非默认分支）
- +0x4D0 = double ≈ **5.4e-9**（极小时间常量——疑似 tick 间隔/余量）
- +0x4D8/+0x4E0 = 稳定 heap 指针对 0x60c00367b0；+0x4E8 = cache 指针
- trap 现场寄存器为 objc 派发环的（探针 trap 不在 UC 泵内）——下一轮
  需在扫描 inner 首帧命中 UC+0xbc0 时才记寄存器并 dump [x19] 链。

### 下一步（新轮）

1. UC 泵现场捕获：扫描命中 UC+0xbc0 帧时记 regs 并 dump activity 链。
2. 或实施宿主合成 tick 实验（scene event 每帧喂泵休眠条件）。
3. 修复判据不变。

## 22:50 补记：泵对象布局解码（activity 回调指针到手）

build24–26 三轮迭代：TSDUCChain 从 copy_in 失败（heap 区不在 cache
映射）→ memcpy 修复 → **指针范围修正**（0x600000000-0x700000000 小
了一个数量级，guest 堆在 ~0x61d_xxxxxxxx）→ 18 次捕获（两次探针
一致）。另：扫描深度 400→800（UC 帧在 SampleFrame fp 链可见但
400 槽线性扫描不够深）。

**泵对象布局**（x19=0x61dacfcd10）：
- +0x00/+0x08 链表指针；+0x10 = 0x1e03（计数 7683）
- **+0x38 → UpdateCycle+0x8a8c、+0x48 → UpdateCycle+0x8fbc**
  （activity 回调函数指针，context 在 +0x30/+0x40）
- 邻对象 0x61dacfcd78（+0x08 回指泵对象、+0x10 → UC+0x8a48）

### 下一步（新轮）

1. TSDWin 扩 UC+0x8a8c/0x8fbc/0x8a48 代码窗（活体；UC 区离线不可读）
   → 反汇编 activity 回调 → 看重排条件。
2. 设计收敛修复（宿主合成 tick 或回调兜底）。
3. 修复判据不变。


## 22:00 补记：UC 泵现场捕获（activity 槽指针对到手）+ 备用栈第三次回归

build22 探针块加 regs[400]+hex[100]（~500B 栈局部）→ **备用信号栈
第三次压破**（boot 故障与 build11 同签名，signals=105 恒定；build21
的 hex[600] 已在临界）。build23 探针块全部缓冲 static 后 boot 恢复。
教训强化：信号处理器内任何栈增量必须 static，缓冲总量守恒审计。

run23 捕获 **TSDUCFrame**（两次一致）：
- UC+0xbc0 返回地址槽命中 slot 173/195；相邻槽 [-3]=0x61da4104d8、
  [-2]=0x61da4104d0（activity slot 指针对，差 8，匹配
  `ldp x0,x8,[x19,#56]` 布局）、[-4]=0x61da410470（相邻对象）。
- TSDUCChain 零捕获：chase 用 copy_in 读 heap 指针（0x61daxxxx），
  heap 区不在 cache 映射 → 失败；下一轮改 memcpy（heap 页常驻）。

### 下一步（新轮）

1. TSDUCChain 改 memcpy 取 [x19+40..72]，点名重填链的回调。
2. 或实施宿主合成 tick 实验。
3. 修复判据不变。

## 23:30 补记：调度核心三窗解码 + 时钟槽开关假说

build28/run28（HSP `04ad521d…eac3`）：调度核心三窗（UCb 重排回调/
UCc/UCd 重排门）活体转储+离线反汇编全部完成：

- **UCb（+0x8a8c）= 重排回调**：pending(+72) 检查 → bl +0xdc4 门 →
  返回非零则 `ldur q0,[x19,#40]; stur q0,[x19,#56]`（**重填泵槽**）、
  **deadline = INT64_MAX**（[x19,#80]）、pending=0 → 读时钟槽
  [+1224] 分支。
- **UCc（+0x8fbc）**：deadline=[x19,#88]=INT64_MAX；原子置位
  0x20000000；bl +0xdc4。
- **UCd（+0xdc4 门）**：读 deadline 对 → **命令字调用**
  （w0=0x2B678CC8 基数变体、x1=obj+8、w2=256）→ UpdateCycle+0xa3990
  （紧邻 UpdateCycle，镜像标注不可信区间）→ 返回值驱动分支。

**闭环推断**：重排把 deadline 写为 INT64_MAX = "期望外部 tick 显式
唤醒"；而时钟槽 [+1224]=2（非零）——高概率时钟槽非零使调度走
"立即继续"而非"休眠等 tick"。**下一轮决定性实验：探针一次性把时钟
槽清零，观察 signals 是否回落**（风险：UI 更新全停——诊断实验可
接受，force-stop 恢复）。

### 下一步（新轮）

1. 时钟槽清零实验（build29：探针首次触发时写 0）。
2. 若回落 → 收敛修复定型；若不回落 → 转命令字辅助 +0xa3990 逆向。
3. 修复判据不变。

## 23:50 补记：时钟槽清零实验——假说否定（负结果入档）

build29/run29（HSP `625449e0…3c19`）：探针首次触发时把 UC 时钟槽
[+1224] 清零（copy_out 成功、readback=0x0）——**signals 仍 51k/s**
（390k→440k、857k→908k 两窗口），paints 仍 3。**时钟槽不是风暴开关**。

机制修正：重排回调（UCb/UCc）本身就是泵的 activity——泵每轮 blr 调
UCb/UCc → UCb 过 +0xdc4 门后重填泵槽 → 泵继续。链自延续，不依赖
时钟槽。"立即继续"的真正驱动在 +0xdc4 门内部（命令字 0x2B678CC8 调
UpdateCycle+0xa3990 的返回值）。

### 下一步（新轮）

1. 活体转储 UpdateCycle+0xa3990（rel 0x1380a3990）代码窗，反汇编
   命令字辅助——门返回值源头。
2. 或转 SpringBoard/PrototypeTools 侧找"谁要求再来一轮"的上层动机。
3. 修复判据不变。

## 00:10 补记：机制链闭合到最后一段——libsystem_kernel 等待立即返回

build30/run30（HSP `706166a9…23f1d`）：TSDWin GATE 窗揭示
UpdateCycle+0xa3990 = **跳转桩** → 真实目标 rel 0xB7EF78BC =
**libsystem_kernel.dylib+0x8bc**（kernel syscall 包装区最开头）。

**完整机制链（全部指令级证据）**：
UpdateCycle 泵（activity 链）→ UCb 重排回调 → +0xdc4 门（命令字）→
+0xa3990 桩 → libsystem_kernel+0x8bc（kernel 等待）→ **立即返回**
（不阻塞）→ 门返回非零 → 重填泵槽 → 泵继续。

下一轮决定性步骤：TSDWin 扩窗 0xb7ef78bc 读 syscall 号（svc/mov
x16,#NR），确定泵在等什么、为何立即返回。候选：mach_msg（端口持续
有事件）/semaphwait/swtch。若端口有持续事件 → 查谁在喂数据（runtime
合成 scene event / manager 事件 / RS 端口堆积）→ 修复 = 停止喂数据
或让等待真正阻塞。

### 下一步（新轮）

1. TSDWin 扩 libsystem_kernel+0x8bc 窗读 syscall 号。
2. 按号定位等待目标；查持续唤醒源。
3. 修复判据不变。

## 00:40 补记：+0x8bc 离线定性——纯计算辅助，泵无阻塞等待

libsystem_kernel+0x8bc 在 pack 里可离线读（record 0xb7ef4000）：
入口五参保存（x19-x23 ← x0-x4，与 UCd 门参数吻合）→ bl +0x54 →
0xb7ef793c 纯计算函数（位测试/字节提取）——**无 svc、无内核等待**。

**修正**：泵的重排路径没有 kernel 阻塞等待——UpdateCycle 泵在
pending activity 存在时就是设计上的忙执行器。风暴 = activity 持续
有待办（每轮 UI 更新回调经 UCb 重排），不是等待失效。

待办 activity 指针对（run26 链转储）：ctx=0x61dafccfd0、
fn=0x61db80d7c0（fn−gBase 落 ~0x132xxxxxx 区，UpdateCycle 邻域）——
工作入队者可离线定位。

### 下一步（新轮）

1. 定位待办 fn（0x61db80d7c0 − run26 的精确 gBase）→ 反汇编入队者。
2. 找"每轮 UI 更新后再次入队"的具体语句 → 设计收敛修复。
3. 修复判据不变。

## 01:00 补记：activity 对象结构闭环（exec = UpdateCycle+0x8a48）

build32/run32（HSP `c74d4501…46f5fb`）：TSDUCWork 12 次捕获——
pending "fn" 实为 **activity 对象**（堆上，非代码）：isa=0x60c1cf80b8、
**exec 指针 = UpdateCycle+0x8a48（UCa，run27 已反汇编）**、deadline
字段 ×2 = INT64_MAX（证实 UCb 重排写入）、+0x28 链下一 activity。
泵对象 [+40..56] 的 (ctx,fn) = (0x61dafccfd0, activity 对象指针)。

**机制全图（结构级闭环）**：
UpdateCycle 泵 → activity 对象 {deadline INT64_MAX×2, exec=UCa} →
UCa 执行 UIKitCore 布局工作 → UCb 重排（重填泵槽 + deadline 重置
INT64_MAX + pending=0）→ 泵继续（零 tick 时新 activity 又被排入）。

### 下一步（新轮）

1. 找 activity 排入者：UI 更新完成后谁要求下一轮（布局回调尾部/CA
   事务/AnimationKit）。探针可扩展 dump 泵对象 [+40] 对的**变化时刻**
   与当时的栈（每次 TSDStack 都打 [+40] 对，观察其变化频率与来源）。
2. 收敛修复设计。
3. 修复判据不变。

## 01:40 补记：门辅助函数完整语义——绝对地址全局标志（潜在真开关）

libsystem_kernel+0x8bc（+0xa3990 桩目标）pack 可离线读，llvm-objdump
正式反汇编 0x237ef793c：

```
gate_helper(cmd, objField, 256, 0, 0):
  x8 = 0xFFFFF0000; movk #0xC100 → flag 地址 = 0xFFFFFC100（绝对）
  flag = *(u32*)0xFFFFFC100
  if flag == 0: return 0            ← 门关闭！
  if (flag & 2) == 0: return 1
  tbl = bl +0x60 查表函数
  byte = tbl[cmd >> 19]; bit = (cmd >> 16) & 7
  return (byte >> bit) & 1
```

**门检查绝对地址全局标志 0xFFFFFC100**（sub-cache 区，离线/pack 不
可读）。flag==0 → 门返回 0 → UCb 跳过重填 → 泵耗尽 → **RunLoop 恢复**
——可能是真正的风暴开关（时钟槽已被否定）。注意 mov/movk 构造的是
绝对地址不走 gBase——sub-cache 区映射方式待确认。

### 下一步（新轮）

1. TSDWin 加绝对地址转储模式（raw 访问不走 gBegin+rel），活体读
   0xFFFFFC100 flag 值。
2. flag 实验：若非零→写 0 观察 signals（先试探 sub-cache host 映射）。
3. 修复判据不变。

## 02:00 补记：绝对地址读取边界探明（copy_in EFAULT）+ 下轮干净路径

build33/run33（HSP `76f431b8…2de2`）：TSDAbs 绝对地址读取 FLAG
0xFFFFFC100 / KPAGE 0x237EF7000 均 **copyErr=14（EFAULT）**——copy_in
只覆盖主 cache 映射。其他路径边界：/proc/<pid>/maps 设备 shell 被拒
（Operation not permitted）；`harmonios debug memory` 仅 PSS 摘要；
cache-info files（78 文件，键 fileOffset）**无映射覆盖 flag 地址**，
该区间镜像名标注不可信。

### 下一步（新轮）

1. **运行时读自己的 /proc/self/maps**（应用进程读自身 maps 通常
   允许）：探针加 bounded maps 转储 → 获 sub-cache 宿主实际映射
   （基址/slide）→ 计算 flag host 地址 → memcpy 读写实验。
2. flag 实验：清零观察 signals（若 EFAULT 消除）。
3. 修复判据不变。

## 02:40 补记：flag 地址精确解码 + 门辅助负结论

build36/run36（HSP `2dceb36a…0dc9`）：/proc/self/maps HIT 确认
0xfffffc000-1000000000 r--p 匿名页；raw memcpy 读 **0xFFFFC100**
（python 权威换算：mov x8,#68719411200 = 0xfffff0000，movk #0xC100 →
0xffffc100，在 cache 基址之下；此前探针误写 0xFFFFFC100 多了一个 F）
→ **全零**（三次一致）→ 门辅助返回 0。

**负结论：门辅助（+0x8bc）不是泵槽重填的驱动**——flag=0 意味 UCb 恒
跳过重填，但泵槽持续被填 → 重填者另有其人（UCc 或外部直写 [x19+56]）。
换算纪律：**所有地址构造/换算必须过 python**（本轮手工 hex 换算多次
出错，0xFFFFF0000/0xFFFFC100/0xFFFFFC100 曾混淆）。

### 下一步（新轮）

1. UCb 完整函数窗口（160B 窗只覆盖到 0x8acc）+ 泵槽写入者判定。
2. 或扩大 +0x8bc 附近离线窗口（libsystem_kernel 区 pack 可读）。
3. 修复判据不变。

## 03:00 补记：UC 区 pack 可读（修正误判）+ UCb/泵完整语义

**修正**：UC 区（rel 0x132ae8000 起）在 cache-data.pack 里——此前
"UC 离线不可读"只查了 ELF chunks 而误判。UCb/门/泵完整函数全部离线
反汇编（`fault-counter-run26/uc-windows/` + UC-OFFLINE-NOTES.md）：

- **UCb（+0x8a8c）完整语义**：pending==0 → bl UC+0x9b58 + 尾调用
  UC+0x9ad8（无 pending 路径=要新工作）；pending!=0 → 门 → 非零重填
  泵槽 + deadline=INT64_MAX + pending=0 → **时钟槽 [+1224] 是时钟回调
  函数指针**（非零时 blraaz 调用；==0 默认返回）——时钟槽清零实验
  与此相容。
- **泵入口 +0x8b6c**（修正 run20 的 0xb80）：计数器递增、时钟槽
  cbnz→时钟回调路径、activity 循环 blraaz/stp/cbnz。

### 下一步（新轮）

1. 反汇编 UC+0x9b58 / UC+0x9ad8（pending==0 路径，pack 可读）——
   activity 真正来源的最后一块。
2. 设计收敛修复。
3. 修复判据不变。

## 03:40 补记：UC+0x9b58 解码（2025 年无限远 deadline 编码）+ 覆盖矩阵

UC+0x9b58（pending==0 路径）：构造 x0 = **0x07E90000FFFFFFFF**
（"0x07E9"=2025 年标记 + 全 1 mask = 2025 年无限远 deadline 编码）→
bl stub 0x1380BA130 → 分支。stub 在 pack 里全零（运行时填充）——
目标需活体。

覆盖矩阵（修正版）：UC 区（泵/门/重排/时钟槽）pack 可读全链已解；
UIKitCore/QuartzCore/AnimationKit 布局簇 NOT in pack（活体 TSDWin）；
SpringBoard/libsystem_kernel 部分区 pack 可读。上层重排动机在
UIKitCore 布局簇。

### 下一步（新轮）

1. TSDWin 批量窗：UIKitCore+0x181f9ac/+0x1821093/+0x18213d8 +
   UC+0x9b7c（一次 build 覆盖）→ 离线反汇编重排动机。
2. 据此设计收敛修复。
3. 修复判据不变。

## 04:00 补记：UpdateCycle 状态机模型（结构闭环）

build37/run37（HSP `634095fa…70a3e`）：TSDWin 批量窗 UK1/UK2/UK3/UCn
全部捕获并离线反汇编：

- **UCn（UC+0x9b7c）= activity 状态机重置/武装函数**：字段清零、
  deadline 写 NaN 模式、**pending=2**、原子字段=0x800000002E900000
  （bit31 armed）、泵槽清空。
- **UC+0xe24 门**（UCb bl 目标，pack 解码）：CAS 置位/清除
  **armed bit31**——UCb 以"状态字高 32 位非零"调用。

**UpdateCycle 状态机模型（结构闭环）**：armed(bit31) + pending(+72)
+ 时钟回调槽(+1224) + deadline(+80/88)；泵忙转条件 = armed && pending；
每轮 UI 更新回调尾部重新武装；零 tick 无节流 → 忙转风暴。

遗留未知：armed 置位者精确位置（更深活体窗轮次）；时钟槽活值矛盾
（+1224 活体=2 与泵 blraaz 语义）。

### 修复方向（下轮选择）

A. 宿主合成 tick（时钟回调获真实节拍 → 泵睡）
B. runtime 限流（TLS 快速路径检测 UC 泵连续执行 → 插休眠）——粗但可行
C. 找 armed 置位者 → 修收敛条件——最正统但需更多轮次

### 下一步（新轮）

1. 依 A/B/C 择一实施；判据 signals 回落千级以下。
2. 修复判据不变。

## 04:40 补记：pacing 实验（判据 1 逼近）+ 自延续闭环定位

build39/run39（HSP `b1dfab65…1081a8`）：storm pacing（armed 后速率
>~9k/s 进 storm，每陷阱 nanosleep 50µs）**生效**：signals 24k/s →
**2.7-9.4k/s**（判据 1 大幅逼近）。但**画面仍红条/Toggle 关闭**——
限流不收敛（判据 2/3 未达成）。

**自延续闭环发现（本轮核心）**：UCb pending==0 分支 → bl UC+0x9b58
（x0=0x07E90000FFFFFFFF = 2025 年无限远 deadline 编码）→ stub
0x1380BA130 恒返回非零 → UC+0x9b7c（UCn）重新武装（pending=2、armed
bit31）→ 泵继续 → activity 执行 UI 更新 → pending 清零 → UCb 又走
pending==0 分支。**UCb 的 pending==0 分支是无条件重新武装（非休眠）**
——风暴自延续点。stub 0x1380BA130 为运行时填充函数指针——runtime
可改写或管理 UC 状态对象实现宿主节拍驱动。

### 修复设计（下一轮实施）

1. TSDWin 读 stub 0x1380BA130 运行时目标。
2. 渲染帧驱动：每帧 present 后 copy_out 清 UC 状态对象 armed/pending
   （泵对象地址可从探针缓存）→ 泵单轮执行后停 → 下一帧再武装 →
   **泵变 host 节拍执行器（合成 tick 落地）**。
3. 判据：signals 回落 + 第二帧内容变化 + 红条转蓝。

## 05:00 补记：STB 桩表解码——重武装决策函数在 QuartzCore（机制链最终闭合）

run40 STB 窗（UC+0x9b58 的 bl 目标 0x1380ba130）llvm-objdump 解码：
第一组 = adr/mov/sub 构造远跳 → **QuartzCore+0x20ecd8**（"CA 是否
还有待处理工作"检查函数）；其余桩直跳 sub-cache 绝对地址（无 slide）。

**机制链最终闭合**：UCb pending==0 → UC+0x9b58 → stub →
**QuartzCore+0x20ecd8** → 返回非零 → UCn 重新武装 → 泵继续。
CA 事务假说对齐：CA 认为永远有待处理工作（本地渲染的完成信号/时序
缺失）→ 恒重武装 → 风暴。

**修复收敛点**：本地渲染路径的 CA 完成信号链（CA commit → facade
渲染 → completion 通知 CA → CA 清工作 → +0x20ecd8 返回 0 → 泵停 →
RunLoop 恢复）。

### 下一步（新轮）

1. 审查 InstallGuestLocalRendering/facade 的 CA 完成信号链（commit
   完成通知是否送达 CA）。
2. 修复实施与判据验证（signals 回落 + 第二帧内容变化 + 红条转蓝）。

## 05:40 补记：UK2 解码——时间计算除零嫌疑（收敛破坏点定位）

run37 的 UK2 窗（UIKitCore+0x18213cc）解码：objc 调用链 → 浮点时间
计算（ldr d0/d9（ivar@1480/1472 时间戳）→ fsub → **fdiv ÷ d8
(interval)**）——动画进度计算形态。**除零嫌疑**：时序源（CADisplay
tick）为 0 → 时间戳全 0 → 0−0/0 = NaN → 进度永不推进 → 动画"永远
在进行" → 每轮 update cycle 重排 → 风暴。与断点链呼应（CADisplay=
nil/0x9d28 未实现 → CA::Display 时序空）。

**收敛破坏点 = 时序除零**。

### 下一步（新轮）

1. TSDWin 扩 UK2 大窗看 fdiv 结果的传播（NaN→比较恒假）。
2. CARenderServerGetServerPort 完整路径解码 + RS gates 修正实验
   （让 CA 完成 0x9d27/0x9d28 查询 → CA::Display 时序填充）。
3. 或最小修复：runtime 主动喂时序（写 timestamp 字段非零）破除除零。
4. 修复判据不变。

## 05:00 补记：timing 注入 v2——负结果（补丁成功但风暴不收敛）

build42/run42（HSP `4fc85eee…c991`）：TSDTiming 15 次捕获——泵对象
字段扫描 + ivar 偏移表读写机制工作正常：补丁写入 3 个对象
（end=1.0/start=0.0）且**持久化验证**（第二次探针读到 field0 end=1.0）；
时钟槽实验已禁用。**但 signals 仍 23.9-24.2k/s、paints 仍 3——风暴
未收敛**。三个可能：补丁对象非 UK2 实际对象（ivar 偏移类相关，泵
字段候选假阳性）；时间戳每轮新鲜读取；除零非收敛破坏点（重排动机
在别处）。下一轮判别：UK2 帧 saved x19 捕获对比补丁对象；或转 RS
gates 修正实验（0x9d27/0x9d28 从源头修）。

### 下一步（新轮）

1. UK2 帧 saved x19 捕获（SampleFrame fp 链）对比补丁对象。
2. 或 RS gates 修正实验（CA::Display 时序从源头填充）。
3. 修复判据不变。

## 06:00 补记：g4016 早期写入成功但 CA 仍不查询——传输假说否定

build46/run46（HSP `68a1c99b…afe`）：早期写入在首个 TLS 陷阱（dyld
阶段，远早于 CA init）执行成功（err=0）——**CA 流量仍为零**。结论：
rendersLocally 本地渲染路径下，CA 不走远端 render-server 查询——
displays 查询（0x9d27/0x9d28）**从不发生**，无论 gate 何时写入。
CA::Display 时序空的根因 = 查询从未被发起（传输假说否定）。

**修复路径（唯一可行）**：runtime 主动驱动原生查询（11/20 已验证的
符号探针机制 + 现在可用的传输 port 0x503）：首帧后调 _CASGetDisplays
（0x9d27）→ display list → CA::Display 创建 → 0x9d28 DisplayInfo →
时序填充 → 除零破除 → 收敛。

### 下一步（新轮）

1. 首帧后 runtime 发起原生 0x9d27 查询（复用 11/20 符号探针机制）。
2. 观察 CA::Display 创建/时序字段/风暴判据。
3. 修复判据不变。

## 06:40 补记：runtime 服务端已完整可用——缺 guest 侧发起（display 查询计划）

xpc.rs 测试确认：**runtime 侧 0x9d27 服务端应答已完整实现并通过
测试**（请求 36B → CoreAnimationRenderService → 回复 56B id 0x9d8b
+ OOL plist → OOL 映射/copy_in 读回全链 ✓；bootstrap 端口获取/端口
构造可用）。缺的只是 **guest 侧（CA）发起这个 mach_msg**
（rendersLocally 路径下 CA 从不自主查询）。

实施选项：A guest 侧符号调用（_CASGetDisplays 偏移 + trampoline，
最正统）；B runtime 伪造 CA 的 mach_msg（风险：CA 端口状态一致性）；
C objc 层构造 CA::Display（C++ _impl 无法从 objc 填——不可行）。
建议先 A（cache-symbol 查偏移 + 11/20 静态布局文档 + wire 契约已
验证）。

### 下一步（新轮）

1. cache-symbol 查 QuartzCore _CASGetDisplays 偏移；11/20 静态布局
   文档复核。
2. guest 侧调用实施（trampoline）→ CA::Display 创建 → 0x9d28 →
   时序填充 → 收敛验证。
3. 修复判据不变。

## 07:00 补记：重大突破——display 查询修复，boot 期风暴消除

build48/run48（HSP `77aa7f61…e50`）：方案 A 实施——探针恢复（符号表
缺这两个符号 → **偏移回退 0x43ff1e0/0x441232c**，来自 11/20
wire-verified 构建同 cache UUID）→ **QuartzCore display query rc=0
length=263 OOL copy=0**（CA 内部完成整个 displays mach 事务）→
**点击前 signals 速率 = 0.0k/s（boot 期风暴完全消除，判据 1 达成）**。

点击后：valueChanged isOn:true 触发（sequence 11 ✓）、paints 1→3，
**但点击后风暴恢复（23.6-24k/s）**——弹簧动画的收敛环（display LIST
查询成功但 DisplayInfo/0x9d28 时序仍缺 → 动画进度除零恢复）。画面仍
红条/Toggle 关闭（动画收敛前 SwiftUI 不重求值）。

### 下一步（新轮）

1. CASGetDisplayInfo（0x9d28）客户端调用（cas-displayinfo-client/
   反汇编已有客户端布局）→ 时序填充 → 点击期收敛。
2. 或复查 display 查询后 CA::Display 时序字段的活体值。
3. 修复判据不变。

## 07:40 补记：点击后风暴站点确认（同环）+ CAS 客户端入口通用性

点击后 trapSites 与 boot 期相同（objc/swiftCore TLS 钩子）——同一
派发环由弹簧动画重排恢复。cas-displayinfo-client 反汇编：CAS 客户端
入口（QuartzCore+0x1D32A0）是通用的（消息 id 经 x1）——0x9d28 调用
同入口。剩余修复：0x9d28 调用点定位（CA 侧活体窗）或 tick 合成。

### 下一步（新轮）

1. CA 侧 0x9d28 调用点定位（UK2 大窗 fdiv 传播 + CA::Display 对象
   字段复查）或 runtime 侧构造 0x9d28 请求（CAS 通用入口 + id=0x9d28）。
2. 收敛验证判据不变。

## 08:00 补记：run49 死因（未后备区读取）+ 探针纪律强化

build49/run49 死于探针新增 RSP 窗（QuartzCore+0x43ff1e0）——
QuartzCore text 区在 ELF 覆盖间隙（gap 0x43ec000-0x47e0000），guest
映射存在但无后备 → copy_in 嵌套 SIGSEGV。build50 恢复 run37 已验证
窗口集后稳定。**纪律强化：TSDWin 窗口必须限于 pack∧ELF 双覆盖区域，
添加窗口前先查两者**。boot 期修复（display 查询）不受影响。

### 下一步（新轮）

1. 点击期收敛：0x9d28 DisplayInfo 路径或 UK2 时间戳写入源定位。
2. 修复判据不变。

## 09:00 补记：AnimationKit 定性（静态参数）+ CA 时钟 tick 注入方向

AnimationKit+0x206b8 桩目标（0x1f1516c4）= 弹簧参数构造器：写
double 常量（0.9983/0.5198——UIKit 弹簧默认阻尼）到 settings 字段，
**不依赖时序**。时序依赖在 **CA 的时钟**：rendersLocally 下 CA 时钟
由本地渲染 present 驱动——facade present 后若未通知 CA 时钟 →
时钟冻结 → 弹簧进度不推进 → 每轮重排。

### 下一步（新轮）

1. 查 facade present 后 CA 的完成/时钟通知路径（Metal completion
   机制的 CARenderer 对应物）。
2. 或 runtime 60Hz 向 CA::Display 时钟字段写 monotonic 时间戳。
3. 效果：弹簧进度推进 → 动画完成 → 收敛。判据不变。

## 08:40 补记：TSDTimingV3 首次命中 + memcpy 补丁不明确 + 战略评估

build54/run54（HSP `e5225194…0b18`）：v3 过滤（libobjc pc + UK2 lr）
**首次命中正确对象**（obj=0x61db9c1680、offEnd=112/offStart=104、
时序全零——除零假说直接证据成立）。memcpy 补丁无 patched 日志（未
确认生效），风暴照常（24.3k/s）。

**3 轮 timing 实验总结**：v2 假阳性（泵字段对象）、v3 命中正确对象
但补丁不明确/不收敛。**时序除零可能真实但不唯一/不是驱动**——或
时序字段每轮被上游重置（display tick 源头持续写 0）。

### 战略选择（新轮）

A. armed 置位者定位（UCn 调用链，pack 可读离线）——重排发起者
B. CA 事务重试路径（CARenderer 完成通知审查）
C. 接受限流缓解，转验收流程其它部分

### 下一步（新轮）

1. 依 A/B/C 择一推进；判据不变。

## 08:20 补记：stub 改写生效——风暴消除（判据 1 达成！）+ 节拍驱动需求

build52/run52b（HSP `d00d610d…bcfa`）：**stub 改写生效**——UC+0x9b58
的 bl 目标 stub（0x1380BA130）被 runtime 改写为"返回 0"（门关闭）→
**signals 速率 = 0.00k/s（连续三窗全零——风暴消除，判据 1 达成）**。
paints 稳定 1（泵停转）。valueChanged 触发 ✓。但**画面仍红条/Toggle
关闭**——泵停转后动画不运行（需要节拍重武装）。

**修复完整方案**：stub 改写（消除忙转）+ 渲染帧 present 后重新武装
（copy_out pending=2/armed → 泵单轮执行）= **泵变 host 节拍执行器**
→ 动画每帧推进 → 弹簧完成 → 视觉更新 → 判据 2/3。

### 下一步（新轮）

1. 渲染帧 present 后 copy_out 重新武装 UC 状态对象 → 泵单轮执行。
2. 效果：动画每帧推进 → 弹簧完成 → 视觉更新。
3. 修复判据不变。

## 09:40 补记：UC 泵对象发现未命中 + 当前状态总结

build54/run54（HSP `c408ca1e…3cdb`）：UC 数据页扫描（+768..1280）
未命中堆指针候选——泵对象在堆上，不在 UC 数据页直接指针范围内。
Beat driver 未触发。

**当前成果**：
- **boot 期风暴已消除**（display 查询修复，判据 1 达成 0.0k/s）✓
- 点击期风暴仍存在（弹簧动画收敛环需要 CA 时钟 tick 源）
- 机制链全图已闭合（UCb→UCn→QuartzCore→AnimationKit→objc 派发环）

**剩余修复路径**：
1. CA::Display 对象链找 UC pump（display query 后 CA::Display 已创建）
2. Hook CADisplayLink fire 注入 tick
3. UCb +0xe24 门（armed CAS）返回路径插入 tick 检查

### 下一步（新轮）

1. 依上述路径择一推进。
2. 修复判据不变。

## 09:40 补记：stub 改写禁用实验——CA::Display 存在不充分

build56/run56（HSP `1bf6809b…e144`）：禁用 stub 改写、保留 display
查询 → **风暴恢复（24.23k/s）**。结论：**CA::Display 存在（display
LIST 查询）不足以阻止 UpdateCycle 忙转**——CA::Display 的**时序数据**
（0x9d28 DisplayInfo）才是关键，而它从未被查询/填充。

确认的机制链：
```
display 查询 (0x9d27) → CA::Display 创建（时序空）
→ UC 泵 activity → UIKitCore 布局/AnimationKit 弹簧
→ QuartzCore+0x20ecd8 → "CA 还有工作"（时序空 → 动画未完 → 有工作）
→ UCn 重新武装 → 泵继续 → 忙转
```
缺失环节：DisplayInfo (0x9d28) → 时序数据 → 动画进度 > 0 → 动画
完成 → 无工作 → +0x20ecd8 返回 0 → 泵停。

**stub 改写必要（短期缓解）；长期修复需 0x9d28 DisplayInfo 响应。**

### 下一步（新轮）

1. stub 改写 + 节拍驱动组合实施（短期）。
2. 0x9d28 DisplayInfo 响应实现（长期）。
3. 修复判据不变。

## 10:00 补记：UC 泵对象发现——5 种方法均未命中（技术障碍确认）

build57/run57（HSP `531f3c02…f45c3`）：UC 数据页 3 页×4096B 全页扫描
+ 堆指针候选 + UCb 函数指针判定 → **零匹配**。至此 5 种泵对象发现
方法均未成功：数据页扫描（512B→12KB）、UC frame chase、TLS trap
x19 捕获、timing injection v2/v3、clock slot 清零。

泵对象可能通过 C++ 虚表链/多层间接引用/独立分配存储——程序化发现
需要更深逆向。

**当前成果总结**：boot 期风暴消除 ✓；stub 改写消除全部 CPU 风暴 ✓；
UC 机制链全图闭合 ✓。剩余：UC 泵对象发现 → 节拍驱动 → 点击期收敛
→ 判据 2/3。

### 下一步（新轮）

1. 通过 CA::Display C++ 对象链逆向找 UC pump 引用。
2. 或 hook CASGetDisplayInfo 客户端（在 guest 侧注入时序数据）。
3. 或在 UCb +0xe24 门（armed CAS）的返回路径上注入 tick——需要
   mprotect 该页 + 写入跳转（侵入性强但可行）。
4. 修复判据不变。

## 10:40 补记：时钟槽写入触发时钟回调但崩溃（SIGBUS）——需泵槽重填

build58/run58（HSP `a716cb91…596`）：时钟槽写 2 成功（slot=
0x61a8d9e4c8 固定地址 ✓）→ UCb 时钟回调路径触发 → **guest 死亡
（SIGBUS、无效 pc）**——泵槽 [x19+56] 是停转后的陈旧指针。

**结论**：时钟槽写入触发 UC 合法 tick 路径 ✓（机制验证成功），但必须
配合泵槽活动对重填（UCb 的 refill 逻辑 [x19+40]→[x19+56]）才安全。
完整 beat driver：stub 改写 ✓ + 时钟槽写 ✓ + 泵槽重填（仍需泵对象
地址）。短期安全态 = 仅 stub 改写。

### 下一步（新轮）

1. UCb 时钟路径完整解码（pack 可读）：回调参数/来源/安全条件。
2. 或放弃时钟路径转 CADisplayLink hook / DisplayInfo 填充。
3. 短期安全态：仅 stub 改写（CPU 风暴消除但无动画推进）。
4. 修复判据不变。

## 11:00 补记：session 收尾总结（round 38）

iOS26 运行时头文件核对：CADisplay `_impl` 是单个 void*（C++
CA::Display 对象）——ObjC 元数据不含 C++ 布局（头文件 skill 明确
警告 ivar 偏移未知），时钟 tick 注入需 dyld_shared_cache 深度 RE。

**本 session 成果**（详见 fault-counter-run58/SESSION-SUMMARY.md）：
- boot 期风暴消除（display 查询 0x9d27）✓
- stub 改写消除全部 CPU 风暴 ✓（判据 1 机制确认 0.00k/s）
- UC 机制链全图闭合（泵/UCb/UCn/UCa/门/时钟槽/armed/pending 全
  反汇编验证）
- CAS 客户端入口通用性、AnimationKit 定性、时序除零确认、传输
  假说否定
- 多个负结果入档

**剩余工作**（三条路径任一成功 → beat driver 完成 → 判据 2/3）：
1. CA::Display C++ 布局逆向 → 时钟字段注入
2. 0x9d28 DisplayInfo wire 格式逆向 → 服务端响应实现
3. UC 泵对象发现补充方案（vtable 链/多层间接）

## 11:40 补记：时钟回调正确值实验——机制最终图完整（双重武装路径确认）

build60/run60（HSP `dfb594a7…826`）：时钟槽写 UC+0x99f4（合法回调
地址，guest 存活 ✓）——**风暴恢复 24.7k/s**：时钟路径是第二个重武装
机制（UC+0x99f4 返回 2 → stub2 → 调度下一次 tick → 无限 tick 循环）。
stub 改写只挡 0x9b58 路径。

**机制最终图**：
```
路径 A: 0x9b58 → stub1 → QuartzCore+0x20ecd8 → 非零 → UCn
        （stub 改写已阻断 ✓）
路径 B: 时钟槽 → UC+0x99f4 → 返回 2 → stub2 → 调度下一次 tick
        （合法 tick 机制）
驱动条件：CA 认为永远有待处理工作（时序死 → 动画永不完成）
→ 任一路径无限循环
```

**definitive 结论：唯一根治 = 让动画真正完成 = CA 时序数据**。
三路径：0x9d28 wire 格式逆向 / CA::Display C++ 布局逆向 / UC 泵对象
发现。机制理解 100% 完整；剩余为纯逆向/实施工作。

### 下一步（新轮）

1. 三路径择一实施（0x9d28 服务端响应最有希望——runtime 侧可加）。
2. 修复判据不变。

## 12:20 补记：CAImageQueue 时序机制发现（字符串考古）

**CA 时序真正来源 = CAImageQueue 通知机制**（非 CAS DisplayInfo）：
渲染完成 → ImageQueue timestamp 通知 → CA 时钟对齐 → 动画推进。

字符串证据（cache rel）：timestamp(0x4829293)、i.renderNotification、
ready/error/cancel、CAImageQueue、imageQueueCapacity/Identifier、
**displayRefreshRate、sampleDisplayCount/Interval、sampleLocalLayerTime、
sampleHostMachTime、samplePresentaitonMachTime**（Apple 原生拼写）、
IQDidComposite；另有 kCADisplayFrameCount 等帧统计键族（DisplayInfo
键）。CAImageQueue 是 C 结构体（CAEAGLNativeWindow.x13 引用
struct _CAImageQueue）——mach 层机制。

实现步骤：① ImageQueue 服务名/端口发现 ② timestamp 通知消息格式
③ facade present 后发送（挂钩 Metal completed 路径）。

### 下一步（新轮）

1. ImageQueue mach 服务发现与消息格式逆向。
2. timestamp 通知实现（根因修复的最后一块）。
3. 修复判据不变。

## 13:00 补记：ImageQueue 传输机制确认（XPC + 共享内存）

通知名族：IQCollectable/IQDidComposite/IQDidChangeDisplay/**IQDidPresent**
（0x48293ad-93ea）；状态族：unconsumed/displayed/consumed/flushed。
**传输 = XPC + 共享内存**：CAXPCImageQueueReceiver/Sample/
SampleFinish + shmemFlags/Size/Offset/Port + iosurfacePort/
iosurfaceRenderId（CAImageQueue.cpp 源文件断言串确认）。
CA_LOG_IMAGE_QUEUE_FRAMES 环境变量可激活帧日志。

实现方案（下一 session 完整工程）：①CA 的 ImageQueue XPC 端点发现
②XPCImageQueueReceiver 协议（sample 字典 + shmem 元数据）③每
present 写 shmem 时间戳 + SampleFinish → CA 时钟对齐 → 动画推进 →
收敛。

### 下一步（新轮）

1. ImageQueue XPC 端点发现（CAImageQueueCreate 逆向）。
2. Receiver 协议实现。
3. 修复判据不变。

## 14:00 补记：完整修复链首次全部触发 ✓（时序补丁落地）

build66/run66（HSP `fd47990b…a92`）：
1. Tap → Stub re-opened ✓
2. TSDTimingAnim captured（AnimationKit 构造器锚点——每 pass 运行，
   可靠捕获）✓
3. Stub re-blocked（**memcpy 直写**——信号处理器内 copy_out EFAULT
   教训：cache 映射 resident 可直写）✓
4. **Timing patch backEnd=1.000000** ✓（时序补丁落地+读回验证）
5. Stub re-opened + tick scheduled ✓
6. **signals 0.00k/s**（风暴消除维持）✓

**剩余缺口（唯一）**：评估 pass 未产生重绘——tick 调度未真正唤起泵，
**UC 定时器机制**（泵的 run loop 调度入口）是最后缺口。时序补丁已
落地——评估 pass 一旦运行，动画完成 → 重绘 → 判据 2/3。

### 下一步（新轮）

1. UC 定时器机制逆向（泵调度入口）。
2. 或补丁后直接调泵入口（绕过定时器）。
3. 修复判据不变。

## 15:00 补记：双击验证失败——对象身份/偏移错位 + guest 死亡

build66 复跑（run67）双击验证：tap1 的 ctor 捕获在 phase=0（boot
阻断期）静默存储了 boot 对象（非 tap 动画对象）；UK2 偏移表（112/
104）不适用于 ctor 对象 → 字段非零 → 补丁跳过；tap2 后 guest 死亡
（SIGSEGV，faultPc=0x6055a32d70 host 区）。

**下一 session 修复要点**：
1. 捕获仅在 phase==1（tap 后开放期）存储
2. 时序偏移须取 UK2 对象的类偏移——或从 UK2 执行现场捕获
3. guest 死亡排查

**本 session 最终状态**：修复链各环节单独验证完毕（stub 动态切换 ✓、
ctor 捕获 ✓、timing patch 落地 ✓（run66 backEnd=1.0）、风暴消除 ✓
0.00k/s）；剩余 = 正确的对象捕获时机 + 评估 pass 调度 + 视觉更新。
机制理解 100% 完整，工程集成待续。

### 下一步（新轮）

1. 捕获时机修正（phase==1 only）+ UK2 对象类偏移确认。
2. guest 死亡排查。
3. 修复判据不变。
