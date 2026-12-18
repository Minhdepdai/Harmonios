# 2026-11-22：Toggle 更新阶段与同包设备对照

原 guest、Apple cache、已安装 HAP 和 Metal 后端保持不变，只替换签名
`hmruntime@default` HSP。证据路径均相对于
`artifacts/navigation-20261122/fbs-mode-reverse/`。本轮延续原版 SwiftUI
Toggle 两次冷启各十次的验收，动画须保持开启，还需过渡圆角、居中滑块、
原生长按玻璃及同包 Navigation、双 App 的设备证据。

`native-tick-probe/` 的 HSP SHA-256 为
`795983507d44ac03ae6d6d46da2d906266d826a061946ed4f6ec99b8ec00d6a2`。
PID 1538 的 `clock.log` 表明回调后模型时间与 tick 都在推进，deadline
和 presentation 相邻约 16.67 ms。速度采样继续，呈现停在第 4 帧。
这推翻了当前配置下 tick 全零的旧假设，没有证明动画完成或已提交。

`native-before-sources/` 的 HSP SHA-256 为
`8bff5f974dfe24d0b6d9b7629c26e8b476e1b8f5a23fbb3bdda2f4b2fe0545f0`。
PID 4369、root TID 4660 首帧通过。隔离短点后，新增的 `BeforeSources`
触发一次，最终第 5 帧的单调时钟为 `584450323247990 ns`；
`valueChanged(true)` sequence 12 为 `584450723872677 ns`，前者早
400.6 ms（hilog 记录时刻差约 427 ms）。队列归零，scene posted/consumed
均为 3，12 秒内没有更晚的真实帧，SwiftUI 状态条 100% 红。回调后
继续取到 velocity sample，`tap-order.log` 可核对原始顺序。不要用 frame
5 或再次点十次宣称通过。直接证据是 `tap/result.json` 与超时截图。

同一 PID 的 2 秒 `hiperf` 主线程采样有 634 样本、无丢样，`profile-dump.log`
按实测 cache 基址 `0x60584e8000` 和 preferred base `0x180000000` 换算：
605 个样本含 UIKit `__UIUpdateSequenceRunNext`，630 个含 UpdateCycle
`DriverCore::continueProcessing`，也有 CoreFoundation Source0。`profile-report.log`
的 `.plt` 仍是打包 ELF 的标签，不能当成 PLT 错误。第一次 `hiperf report`
的 `-s pid,tid,dso,func` 选项不受支持；重新采样后用默认 report 与 dump。

同包 PID 5276 的 Navigation 首帧通过，点 `(575,975)` 后，`navigationArrived`
sequence 11 到 frame 4 相隔约 1.06 秒，随后有 frame 5/6；`nav-push/`
的屏幕截图有蓝色状态条及绿色 `Detail reached`。日志是 `nav-push-order.log`。
此处验证的是 push 和详情呈现，未验证返回。对照说明该 HSP 仍能完成至少一种
SwiftUI 点击回调到新画面的链路。

同签名包还完成双 Counter，沿用已安装 HAP。宿主 PID 7291 同时保有
guest 1000/1001，观察 145.9 秒均未退出。B 出帧并收到 HTTP 后，留在前台
约 33.95 秒才切回 A；该窗口内 A 的 HTTP 计数 120→188，B 2→65。切回
A 后 B 仍有独立回执。六张截图的识别计数 A 109/113/118、B 68/72/77，
随后同 PID 十次交叉点击通过，两边各五次。末尾独立回执 A/B 为 415/283 条，
计时 179/125。原始证据在 `dual/observation.json`、`dual-http.jsonl`、
`dual-display/result.json` 和 `dual-input/result.json`。测试工具结束后关闭
临时 HTTP 服务，保留证据，再切换到下一份签名 HSP。

新候选 `native-update-phases/` HSP SHA-256 为
`31868490a3f3170d7b768e4635a7ba9c6a6daa75fab49966a9c4e39adf162ecf`。
在既有首帧后的观察点注册 `UIUpdateLink`，只记录 UIKit 的事务提交前
（phase 0）、提交后（phase 1）、更新结束（phase 2），且不请求持续更新。
首版 PID 11415 出帧，但未注册探针。`GuestObjcRuntimeSymbol` 只查生成的
符号表，未收录 `objc_disposeClassPair` 或 `objc_setAssociatedObject`。切换
到 guest `dlsym` 后，`native-update-phases-dlsym/` HSP
`565799498c5c443b520328d54d0a7716afd3061a3d811c6daeabc1da50686e10`
在 PID 13404、TID 13746 注册了三个阶段，`continuous=0`。操作前三个
阶段均有样本。短点 `valueChanged(true)` 后，三个阶段均继续，至少到
128 次；宿主却仍停在第 5 帧，状态条全红。证据在 `tap-order.log` 与
`tap/result.json`。说明 UIKit 的提交阶段和完整更新确实继续；阶段回调不能
证明对应图层已改变，仍须在该边界检查真实快照。

`native-post-update-sample/` 冻结 HSP SHA-256
`eb83dcf155ffd31a4c07ed40ab756e1b973682768a83e40d562e80ee98adf296`。
隔离输入释放后在第十个 `afterUpdateComplete` 只绘制一张调试快照，
用于区分宿主错过呈现与客体层内容没更新。保留原动画。使用一次冷启最多
十次切换，验证器在首个失败处停止。

PID 15539 的第 6 帧确实在 `valueChanged(true)` 后约 957 ms 呈现，
截图状态条仍红。截图上已有尖角绿轨道，白色滑块仍在左侧；原
`--track 865 956 95 32` 采样区被滑块盖住，误报没有绿像素。用相同
阈值检查 `830 910 250 140`，初始截图无绿像素，短点后 12,494 个，
边界为 (850,924) 至 (1070,1021)。扩大采样区只能证明变绿，圆角和
滑块位置还要独立验收。日志收尾命令在 zsh 误用了只读变量 `status`，
随后从相同 PID 补取 `tap-order.log`；以后用 `verdict_rc`。

`native-post-update-layout/` SHA-256
`ec599e42ed1659d31f48907938f439aa0aaef6861c87217a4f38c0d3753fdbb7`
保留点击布局标记到 `afterUpdateComplete`。PID 17218 冷启、短点后，
`Post-tap layout` 触发，随后的第 5 帧显示 SwiftUI 状态条全蓝。轨道仍
是尖角矩形，滑块仍留在左侧。验收未通过：`canvasDraw` sequence 12
的 `callbacks=1`，但原始 hilog 缺 sequence 11 的 `valueChanged` 行，
所以不能证明完整回调记录和帧的先后顺序。证据见 `tap/result.json`、
`tap/tap-1-timeout.jpeg`、`tap-order.log` 和 `guest-callback-unfiltered.log`。
该 HSP 仍安装，保留 PID 17218。Navigation 和双 Counter 的通过只归属
`native-before-sources`，不能归到这个包。尚未执行两轮十次、过渡验收
或长按玻璃。

续查两条已经能区分的问题：一是 guest 结构化 console 镜像目前只检查
每次写入是否从 `[HarmoniosProbe]` 开始，需核实 sequence 11 的原始字节
切分后再修日志；二是在更新结束取 Toggle track/thumb 的 model 与
presentation layer 几何、mask，并与同一帧像素比较，定位圆角裁剪和滑块
偏移出现于客体生成还是 CARenderer/Metal 回读。第十轮的一次全屏快照只是
定位手段，不能作为流畅过渡实现。

## 图层、回调与重复输入

`native-switch-layer-audit/` HSP SHA-256
`1271f1f4731aee32a935eab050d1ee608b4ca70b22210b1f73f134198566412e`。
结构化 console 镜像现在逐条读同次写入中的完整 JSON 行。PID 20115
冷启后，首点同时取得 `valueChanged(true)` sequence 11、第 5 帧和全蓝
SwiftUI 状态条。验收使用 `--track 830 910 250 140`，绿占比 35.7%。
这是功能短点通过；没有证明圆角、滑块轨迹或玻璃通过，也不能仅据此断定
上一包丢行的原因。该包第二点积压两条触摸（Mach posted 5 / consumed 3）。

同一次呈现前的 `HarmoniosSwitch` 图层记录：轨道图像的容器在模型与呈现
树上均为 63×28、`cornerRadius=14`、`masksToBounds=1`，画出来仍是
尖角矩形。`_UILiquidLensView` 模型从 x=2 移到 x=24，呈现层仍在 x=2，
y 均为 2。客体已创建 CABackdropLayer、CASDFLayer、CASDFElementLayer
及 ClearGlassView；这些对象存在不证明玻璃像素正确。以后优先比较独立
圆角裁剪场景与同一路 CARenderer 像素，并继续追踪模型到呈现的动画更新。

`native-switch-input-phase/`（`314f3f7af25c915642babe7b6dfd71fdc819970aae31da0727b9b5005d3af16e`）
注册 UIKit `beforeEventDispatch`，PID 22388 出首帧，但第一点停在第 4 帧，
无回调、状态仍红。没有观察到该阶段实际投递触摸，不能归因于投递函数；已撤回该入口。
`native-switch-repeat-phase/`（`ab802f2fb101ed270bf9fd01c397f4971102297326bac36604fd784e9c0383d2`）
改为只在首点取帧之后，从 `afterUpdateComplete` 投递待处理触摸，复用原
输入函数并保留正常 Mach 入口。PID 24349 第一短点通过。第二短点按下和
抬起均命中 `_UILiquidLensView`，更新阶段两次补投递、队列归零，并有新
快照，但无 `valueChanged(false)`，状态条仍蓝。当前不满足连续两点；下次
检查原生手势结束与动画呈现状态，避免重试已证实能清空队列的逻辑。

设备保留 PID 24349 和最后一份诊断 HSP。三份候选只增量替换 HSP，未
修改 guest HAP，空余约 75 GiB。新候选未进入 Navigation、双 App 或
长按验收，旧包的同包回归结果不外推。

## 重复点击：坐标与手势更新对照

同一已安装 HSP、PID 24349 保持运行，将反向点从 `(965,973)` 改为
贴近滑块模型中心的 `(1015,973)`。`model-center-control/tap` 对应的新
取证目录 `native-switch-repeat-phase/model-center-control/` 显示队列
归零、第 7 帧真实呈现，仍无新 `valueChanged`、状态条保持全蓝。
该实验排除了单纯点错左右位置，不能断言每个识别器均接收了事件。

从现有 cache 读取小型代码窗，确认 UIKit `__UIGestureEnvironmentUpdate`
在 `0x18565ea70` 接收手势环境对象，调用 `_runTouchContinuationActions`
并检查 `_hasGesturesNeedingUpdate`。对象方法的非日志分支以同一对象尾调
该函数，见 `native-switch-repeat-phase/gesture-force-tail/`。
`native-switch-gesture-update/` HSP SHA-256
`810095ff1069d93db678decb6a00dcb48f01e72649b3cb4b8e58f97421e5a8cb`，
只在匹配 cache UUID 的 guest 更新结束时，每次抬手补一次原生更新。
PID 27404 首点通过，第二点两次补投递及原生手势更新均到达，队列归零、
第 6 帧真实呈现，但无反向回调，状态条仍全蓝。原始证据在候选目录
`tap-order.log` 与 `tap/result.json`。额外调用已从源码撤回；设备仍保留
该诊断 PID。下一步在 `sendEvent:` 边界逐个观察 pan、long press 和
tap 的状态、active touches 与命中对象，区分手势没有再次开始、没有结束，
和手势已结束但开关拒绝切换。不要用额外更新或改触点替代这项取证。

## 原生识别器时序

`native-switch-recognizer-trace-v2/` HSP SHA-256
`39ab37b5405400a29b0324c6a0da8e0310e24090d9ce3ccc89f67631e6dbda7b`。
初版构建失败：当前编译器不允许 lambda 捕获结构化绑定。v2 显式传入
源时间戳，仅记录 `sendEvent:` 前后识别器状态与触摸数。

PID 29692 第一组输入的源时间间隔约 97 ms，但从客体按下到抬手记录
相隔约 2.41 秒，抬手前长按识别器从 Possible 变为 Began，随后才有
`valueChanged(true)` 和蓝色状态条。旧工具将这一步记作通过，不能把它
当作真正短点。第二组源时间间隔约 106 ms，客体相隔约 154 ms，按下后
同一识别器有一条活动触摸，抬手前仍为 Possible，无反向回调。
随后不重启同一 PID，执行 `uitest uiInput longClick 965 973`。源时间
间隔约 1.506 秒，客体相隔约 1.332 秒，抬手前识别器仍为 Possible，
未见新增回调。该实验没有持按期间的玻璃像素验收，不能把它计入长按通过。

短点验收新增 `--require-short-recognizer-trace`：冻结包含
`HarmoniosGesture` 的诊断包后使用，两端记录缺失或抬手前识别器不为
Possible 均拒绝。用保存的 `tap-order.log` 验证拒绝第一点和残缺记录，
识别出单独的第二点仍为 Possible（仍缺回调）。实际 `long-order.log`
表明单纯增加按住时长不能恢复该路径；下一步检查连续 UIKit 更新期间
原生长按定时器是否注册并得到投递，并避免首次按下与已排队抬手之间的
全屏读取。当前设备保留 PID 29692，未做同包其他回归。

## 触摸投递与定时器

`native-touch-before-readback/` HSP SHA-256
`f9ac70ae68afe48be3d7bbbcb0e1e7b287ddc9f23b0a457ae228510eefb8eaa3`。
让已排队触摸先于全屏读回，并允许 `afterUpdateComplete` 投递已开始的触摸。
PID 44843 首点客体按下到抬手仍约 3.44 秒，其间没有新呈现帧。实际等待
跨越 UIKit 的第一次提交。旧验收器拒绝这一点，最终确有回调和蓝帧。

`native-touch-pair/` HSP SHA-256
`37a34565afe1d9302748fbc5269281675c9e370a09543836d9fbeb9772e57075`。
源时间差在 160 毫秒以内且已排队的静止按下和抬手在同一投递窗口交给
UIKit。PID 46975 的实际间隔降到约 171 毫秒，队列归零，但无回调，
状态条仍红。随后同进程用 `longClick 1015 973` 维持约 1.505 秒，
原生识别器在抬手前已进入 Began。按住期间尝试采集的 `hold.jpeg` 显示
灰轨道和白滑块，未证实玻璃像素。截图通过 HDC 取回，手机临时文件已删除。

静态代码显示原生开关设置了 0.01 秒的 `minimumPressDuration` 常量。
因此验收器不再把 Began 单独视作长按。`UIHeldAction` 由
`UIDelayedAction` 初始化，依序读取当前 RunLoop、建立 NSTimer 并调用
`addTimer:forMode:`。独立的 select 识别器还设置 `allowedPressTypes` 和
`allowedTouchTypes`，目前没有把它强行装到普通触摸路径。

`native-touch-timestamp/` HSP SHA-256
`472e67d34ca1606ddf8dd68f846e6bd83b820e41c9d8757a3ac38e02069a0f53`。
真机 PID 51063 首点的源间隔 95.6ms，客体间隔 177.6ms，无反向事务
或状态回调，状态条仍红。新验收使用客体和宿主单调时钟，接受原生
识别器进入 Began，同时拒绝源触摸超过 200ms 或客体被额外拉长超过
150ms。这两个阈值仅用来防止误报短点，不作为帧率验收。用构造日志确认
接受及时的 Began，拒绝过慢的投递和错误 PID。设备保留 PID 51063。

`native-touch-timer-pass/` HSP SHA-256
`07377445a862db58f6de337232c70e6d00df03b65b87c591adf6c63f1fa33d28`。
在已排队的短点之间，对当前模式调用一次嵌套 `CFRunLoopRunInMode`
（请求 16ms）。PID 54929 首帧正常，短点按下已投递，但超过两分钟仍未
从嵌套调用返回，抬手留在队列里。该调用已从源码撤回。`hiperf` 两秒采样
无样本。用已安装模块实际入口 `Guest_2d2f4efdAbility` 发 `sampleRoot`，
同 PID 成功留下栈。初次误用模块后缀推导 Ability 名称，系统返回 10104001。
读取 `apps/guest_swiftui_toggle_56353a56/src/main/module.json5` 可恢复正确入口。
栈末 `0x6086ffb718` 映射到 libdispatch `__dispatch_kq_poll`。该返回地址前的
调用经跳板到 Darwin 374 (`kevent_qos`)。证据见 `sample-state.log` 与
`dispatch-kq-trap/`。还需采集此次调用的 flags、返回码与线程等待位置，
才能区分内核语义缺口和宿主 gate 等待。当前手机保留该 PID。

用对应构建的未剥离 ELF 解析，运行时基址 `0x6055340000` 下的
`0x6055a6a68c` 是 `GuestWaitEnter` 内 `pthread_mutex_lock` 的返回地址，
上一帧是 `DispatchDarwinTrap` 中 `kevent_qos` 返回后的主动让步。
`native-touch-timer-gate`（`22e956d3…1b75f9`）跳过该让步后，嵌套循环
处理一个 source 返回 4，抬手送达但无回调。`native-touch-timer-window`
（`76b88f53…8973a1`）让循环等至超时，抬手前识别器为 Began，仍无回调。
`native-touch-timer-update`（`c43eddda…166c9d`）另补手势环境更新，首点
仍无回调；同 PID 改点滑块中心后积压两条触摸。
`native-touch-timer-end-gate`（`852a581e…16d7fc2`）的栈显示另有空 Mach
receive 返回后的锁重取。两处都保护后，`native-touch-timer-idle-gate`
（`6c84e459…3fcfe57`）的首点通过，第二点在嵌套 UIKit 更新中触发
QuartzCore `CA::Transaction::finish_frame` 的 `s->_frame_depth` 断言。
见各包 `tap-order.log`、根线程采样及 idle-gate 的 `terminal/`。

## 两次冷启动的输入对照

`native-touch-timer-isolated` 签名 HSP SHA-256
`208de96233024b441d29a99b63085b455803374b7b7564261edc3be7112e1780`。
只把 UIKit 已创建的有效手势计时器临时加入隔离 RunLoop 模式，到期后
由原生路径处理，不重入整个 UIKit 更新循环。HSP 安装一次，两次冷启
PID 9415、11142 均十次通过；`tap/result.json` 与 `tap-cold2/result.json`
记录 20 次交替回调、回调后真实帧、SwiftUI 红蓝状态和触摸时序。
同包 PID 12949 Navigation 有 `navigationArrived` 和绿底详情截图，
未验证返回。过渡圆角、滑块和原生玻璃未通过：开启态截图仍是方角绿轨
与偏左滑块；第二次冷启后的 1.5 秒长按未进入 Began 或呈现可验收玻璃。

同包第一次双 Counter 观察未启动 B：日志镜像漏接 `DUAL_GUEST_JSON`，
独立服务却持续收到 A 的回执。修复镜像后的签名包
`native-touch-timer-dual-log`（`76c24b63bda05f4d0107aa53a2835417db2d7ebc3844897e7fb152dbc4515060`）
PID 18056 启动 B 并切回 A。B 就绪到切回 A 约 32.18 秒，工具中 A HTTP
计数仍为 113，B 由 2 增至 61。166.76 秒观察内两个 guest 都还在运行，
但画面验证缺新回执；重启临时 HTTP 服务而保留原进程后，只收到 B 的
新回执。未执行交叉点击，不能判双 App 回归通过。这两份不同签名包的
证据不能合并，修复日志的包尚未复跑 Toggle 两轮及 Navigation。

## 独立圆角图层对照

复用仓库的 Chlorophyll 对照工具，保留上游场景，增加场景 7/8 分别测
`cornerRadius + masksToBounds` 和显式 `CAShapeLayer` mask。场景 7
的真实像素 (50,98) 在 Apple Metal 为黑，Harmonios facade 为绿，
共 1012 像素不同。把 Apple 专门化结果交给现有后端仍为绿；Apple Metal
关闭 raster-order 通告仍能裁剪。原生走三个颜色附件与圆角 shader，
facade 走一个颜色附件。这是已复现的路径差异，还不能直接归因于特定
能力位。显式 mask 也不等价，两端相差 9484 像素，不能作为替代修复。
证据在 `artifacts/navigation-20261122/rounded-clip-compare/`、
`rounded-clip-apple-shader/`、`rounded-clip-native-fallback/` 和
`rounded-shape-mask/`。本轮仍复用原构建目录，空余约 75 GiB。

续接在 macOS 对照进程逐项改变设备通告和绑定方式，未改手机产物：

- `rounded-clip-native-profile1/`：原生 `featureProfile` 为 8，覆盖为 1
  后仍建立三附件 pass，但渲染未完成。反向对照 `rounded-clip-facade-profile8/`
  把桥接 profile 从 1 改为 8，仍单附件且角部漏色。
- `rounded-clip-native-context/` 和 `rounded-clip-facade-direct/`：交换
  `CAContext` 绑定方式，两份输出仍分别与各自原始 PPM 哈希完全一致。
- `rounded-clip-native-family1/`：限制原生 `supportsFamily:` 的 Apple
  family 上限为 1001，仍用三附件。`rounded-clip-native-no-progblend/`
  单独关闭 `supportsProgrammableBlending` 结果相同；两次输出哈希
  均与原来的原生 PPM 一致。单项通告没有定位到路径分叉。

命令 `python3 tools/run_chlorophyll_ca_compare.py --scene 7 --require-rounded-clip --output <新目录>`
要求四角和容器外为黑、轨道内部为绿，排除空图误通过。用现有后端实跑，
`rounded-clip-pixel-gate/rounded-clip-verdict.json` 显示 Apple Metal 通过，
facade 四角全为 `(0,249,0)`、失败。应沿渲染器构造时的设备上下文
继续追查实际路径选择；不要用这些单项能力覆盖作为手机修复。对照工具
改动留在工作区；本次未安装新 HSP，也未更换原 guest 或复验双 App。

后续定位到 `new_metal_context` 读取 `maxColorAttachments`，并把值截到
最多 3。原生关闭 memoryless 后走单附件及中间纹理，仍保留正确圆角；
桥接单独打开 memoryless 则未完成捕获。桥接同时实验性打开 memoryless
和上限 3 时建立多附件请求，但得到空帧。保持 memoryless 不变、单独
把桥接上限从 0 改为 3 后，场景 7 的采样门槛通过。改用实际 Vulkan
颜色附件和 fragment output 上限后，两边同样通过采样；全图仍有 1284
像素差异，不能视作逐像素对齐。证据在 `rounded-clip-facade-mrt-only/`
和 `rounded-clip-guarded-limit/`。对照只修改 macOS 测试进程。

真机无条件通告上限的包 `1932a965…1fd828`（PID 30934）和无有序读取时
通告 1 的包 `30b9caaa…79d2be`（PID 33741）都出首帧，短点回调后均
被 metal2vulkan 拒绝：`fixed_frag_lph_cpf` 的 Color(0) framebuffer fetch
需要 Vulkan 有序颜色附件访问或像素互锁。后者的 guard 已改为在两项
都缺失时保持原来返回 0 的行为。`native-zero-fetch-limit/` HSP SHA-256
`84cfe8a524d81857cf64a752faa19bd1d8faf1dea421cd3addf63be8bd5a2bcb`，
PID 35817 冷启后首点通过回调、时序和 SwiftUI 更新，未出现上述错误。
真机圆角仍未验证通过。下一步是给缺少这两项 Vulkan 能力的设备验证
可用的裁剪路径，不能再通过调高附件上限启用无法执行的 shader。
未在该签名包复跑两轮、Navigation 或双 App。磁盘仍约 75 GiB。

续接把场景 7 的门槛扩展到完整圆角区域。在理论胶囊边界两侧各留 2px
供抗锯齿差异，分别计数内部漏填与外部漏裁。用同一组已保存的 PPM 重判：
原生及原生的单附件回退均为 0/0；旧桥接矩形漏裁 584px，报告实际 Vulkan
上限后的桥接虽然角点通过，但内部漏填 796px，新门槛仍失败。以 y=98、105、
112、120 为例，桥接左侧绿色边界依次是 x=77、70、63、55，接近直线倒角；
原生对应 x=68、57、52、49。此前的角点通过只能证明方角消失。

macOS `CA_DISABLE_GENERIC_SHADERS=1` 对照仍选桥接的 `fixed_frag_lph_cpf`，
漏填仍为 796px；原生 `CA_FORCE_GENERIC_SHADERS=1` 选择 `A3Xghfc`，
像素判定仍通过。证据在 `rounded-clip-disable-generic/` 和
`rounded-clip-force-generic-native/`。这两个开关不能作为修复；下次沿圆弧
边界的覆盖计算追踪，使用全区域计数判断。对照工具开始在 manifest 记录
这两个环境变量。本轮未更换手机包，未新增设备验收。

续接用 `tools/build_runtime_candidate.py --output <新目录>` 冻结包及源清单，
HDC 明确结束旧宿主，仅安装冻结 HSP，再执行 `harmonios run <guest> --fast`
与 `harmonios debug <guest> collect`。Toggle 的坐标和案例 UUID 见
`toggle-candidate-2026-11-22.md` 的复现命令；必须重新读 PID，并用新输出目录。
设备操作均用 CLI。工作区为 main，已有暂存和未暂存实验均保留。可用空间
约 76 GiB，复用 Cargo target 和已有共享 cache，不重建大产物。Rust
`render_server_delivers_host_display_info` 定向回归通过，`git diff --check` 通过。

## 圆角裁剪：绘制输入与中间纹理

沿用上轮原始场景和后端。`rounded-clip-ordered-apple-specialization/`
把 Apple 专门化的 AIR 交给桥接执行。输出 PPM 与 `rounded-clip-guarded-limit/`
逐字节一致，SHA-256 `e924a309d986018353ef1d5aa9ad624afdc463d964657e5025c3fa3d7a3ffce2`，
仍漏填 796px、外部漏裁 0。由此排除桥接的常量专门化是唯一原因。

加入仅供 Mac 对照的 `--trace-draws` 和 `--capture-intermediate`。原生关闭
memoryless，桥接也显式关闭，分别得到三个单附件 pass。四次提交的索引
字节一致（索引数依次为 24、24、6、24）；按 slot 1 每顶点 48 字节、前
16 字节为位置核对，四次的 52 个位置一致。该结果不比较固定 shader 的额外
参数和纹理绑定。原生中间 pass 用 `TimgXhfc_Isrc`，最终角区合成用
`TbdsXhfc_Icir_Isrc`；桥接两处用 `fixed_frag_lph_cpf`。关闭 in-place shader
仍然是原生圆角通过、桥接漏填 796px。日志见 `rounded-clip-draw-trace/`、
`rounded-clip-draw-facade/`、`rounded-clip-no-inplace/`。

第一次纹理读回把全零判成未采集；随后以前置哨兵区分未写入与实际全零。
最终 `rounded-clip-intermediate-blit/` 对 128×128 中间纹理用独立 GPU blit：
桥接 CPU/GPU 两份 65,536 字节均为零，哈希相同。在场景绘制的左上
68×68 范围内，原生有 4,492 个不透明黑像素和 132 个透明像素，桥接 4,624
个全部透明。不要比较原生纹理未绘制的其余区域；pass 为 DontCare，未绘制
数据不稳定。原生与桥接最终图均和各自不读中间纹理的对照哈希相同。
这是合成前已经存在的差异；还不能断言中间纹理是全部漏填的唯一原因。
`rounded-clip-alpha-report/intermediate-alpha.json` 保存最新自动统计；
其中 `cpuMatchesBlit=true`，最终像素判定仍单独保存在同目录。

`rounded-clip-opaque-clear/` 为单变量对照：在上述命令加
`--backend facade` 并设置 `HM_CA_PROBE_OPAQUE_CLEAR=1`，只把主纹理第一个
pass 改为不透明黑清屏。第一笔的 16 个顶点在两端原本就携带相同的
不透明黑色，清屏后第二个 pass 的有效范围改为 4,624 个不透明黑像素，
却没有复现原生的 132 个透明像素。最终 RGB 图哈希完全未变。因此补初始
alpha 可改变中间纹理，但不能修复圆角。下一步追踪第二个 pass 的源采样
和最终角区 shader 的圆形覆盖输入，用同一场景分别验证两阶段。

```sh
python3 tools/run_chlorophyll_ca_compare.py --scene 7 --trace-draws \
  --capture-intermediate --disable-memoryless-targets --require-rounded-clip \
  --output artifacts/navigation-20261122/rounded-clip-intermediate-blit-repeat
```

输出目录须为新路径。预期当前两端 probe 均成功采集，脚本总退出码 1 是桥接
未过圆角像素门槛。继承 `artifacts/host-tools-target`，不创建 worktree、
不重打 cache、不装新 HSP。约 74 GiB 可用。候选设备验收仍见前文各自 HSP，
不能跨包合并，也不能把桌面读回结果当成原生 Glass 或真机通过。

## 圆角裁剪：角区混合与管线预热

`rounded-clip-skip-corners/` 用 `--scene 7 --skip-corner-draw
--disable-memoryless-targets --capture-intermediate` 在两端各跳过第三个 pass
的第二笔索引绘制。两张结果逐字节一致，均为矩形。恢复这一笔后，原生改变
1,012 个像素，含抗锯齿；桥接把 2,048 个角区像素全部写成黑色，留下直线倒角。

用 `--dump-specialized-air` 保存单场景的本机 shader。原生
`rounded-clip-native-air/native-air/008-TbdsXhfc_Icir_Isrc.air` 使用经
`air.render_target` 传入的 `dest_0`；桥接当前能力选择的 `TbdsXc_Icir_Isrc`
把它替换为 half NaN (`0x7e00`)。两者都计算圆形距离和 `fwidth`，并按结果
混合采样色与目标色；两端提交的 `texcoord0` 和 slot 3 变换参数一致。原生
关闭 memoryless 并将附件上限设 0 时，Metal 在首笔管线创建断言失败，不能作
像素对照；桥接同条件能采集但漏裁 584px。不要把上限 0 当作原生回退路径。

Mac 探针的 `corner-blend.air` 仅替换专用片元 shader 最末的混合：原计算的
覆盖权重记为 `w`，输出 `sample.rgb × (1-w)`，以 `1-w` 作为源 alpha；
固定功能 RGB 混合为 `One / OneMinusSourceAlpha`，由硬件贡献 `dest.rgb × w`。
本探针保留目标 alpha，不能当成任意透明附件或任意 framebuffer fetch 的实现。
在冷帧试图输出权重灰度、常量洋红以及启用上述混合，三次 RGB 都不变。查证
实际绑定的是通用 `Xgc` 管线，专用 `TbdsXc_Icir_Isrc` 在绘制之后才创建，
所以这三次不能判定专用 shader 修改是否有效。

复用同一 `CARenderer` 重绘两次后，专用管线实际被绑定。未替换的热帧仍漏填
796px；替换后帧 2、3 均 0 漏填/0 漏裁，PPM 与单附件原生 Metal 完全一致，
SHA-256 `e101013d1ca287929a686ed56c6727077f2a90b2cb62389cad768bc6d9589271`。
帧 1 仍漏填 796px，逐帧验收会返回 1。复现时复用本机小型实验产物：

```sh
HM_CA_WARM_RENDER=1 \
HM_CA_CORNER_BLEND_AIR="$PWD/artifacts/navigation-20261122/rounded-clip-corner-air/corner-blend.air" \
python3 tools/run_chlorophyll_ca_compare.py --scene 7 --backend facade \
  --apple-specialization --trace-draws --disable-memoryless-targets \
  --require-rounded-clip --output artifacts/navigation-20261122/rounded-clip-warm-repeat
```

逐帧原始证据 `rounded-clip-warm-per-frame/` 中的 `rounded-clip-frame-verdicts.json`
和 `facade/warm-frame-*.ppm`。修改前后 llvm IR 与组装产物在
`rounded-clip-corner-air/` 下，仅保存在本机 artifacts，不进 Git。
下一步做通用管线和专用管线都可用的降级。在 `metal2vulkan-runtime`
中，`render/snapshot.rs` 的快速路径仍需要像素互锁；`texture/attached_reads.rs`
已有拆 pass 后复制的路径，可作无互锁方案参考，但尚未接到隐式目标读取。
本次不提高手机附件通告、不改 HSP。整轮复用现有 host Cargo 目录，约 75 GiB
可用；原生 Glass、过渡滑块居中和同包真机回归仍未验收。

### 冷帧专用管线对照

在上一节命令增加 `CA_DISABLE_GENERIC_SHADERS=1`，专用圆角管线在第 1 帧
就实际绑定。两次独立 Mac 进程的三帧均 0 漏填、0 漏裁，逐字节等于原生；
见 `rounded-clip-cold-specialized/`、`rounded-clip-cold-specialized-repeat/`。
同一命令加 `--color-attachment-limit 1` 也三帧通过，但 Mac 后端仍具有原有
设备能力，该参数只改变 QuartzCore 查询值。加 `--color-attachment-limit 0`
则三帧各漏裁 584px，日志未创建 `TbdsXc_Icir_Isrc`，替换未触发。手机当前
因无有序附件访问及像素互锁而采用 0，之前报告 1 又触发 fetch 不支持；不能
直接移植 Mac 开关或把附件上限改为 1。

手工修改 AIR 已改为可重跑的本机步骤：先用探针的 `--dump-specialized-air`
取本机圆角 shader，再用 `python3 tools/prepare_ca_corner_blend.py <原始AIR>
<新AIR>` 生成对照。脚本只接受指定的非 fetch 圆角入口和唯一的最终混合匹配；
生成结果与已验证的手工版字节一致，原生 fetch 入口被拒绝。未重新签名或安装，
HDC 能发现手机，本轮未做真机输入。下一步验证设备所用 iOS shader 组合中，
怎样在不通告完整 fetch 的情况下生成角区绘制，再接入后端。

### 使用设备 sysroot 的 metallib

Host 探针新增 `--specialization-library`，通过本机 Metal API 打开现有
`artifacts/staged-sysroot/System/Library/Frameworks/QuartzCore.framework/default.metallib`，
并在 manifest 记录实际库路径和 SHA-256。该库在 Mac 上可被加载和专门化。
`rounded-clip-ios-library/` 使用附件上限 1、关闭 memoryless 和通用 shader，
未替换的 iOS `TbdsXc_Icir_Isrc` 仍每帧漏填 796px。使用脚本从该目录的
`facade-air/007-fixed_frag_lph_cpf.air` 生成 iOS 固定混合版本，复验目录
`rounded-clip-ios-library-blend/` 的三帧均零漏填、零漏裁，与原生图逐字节一致。
仍是 Mac QuartzCore 选择的函数常量组合；不是手机实际提交的管线。

初次按纯 MTLB 读取失败：原库为 `CAFEBABE` 多架构容器。选 `0x01000017`
的 AIR slice 后，用函数表 `OFFT/MDSZ/HASH` 取 `fixed_frag_lph_cpf` 并校验
SHA-256 `1dd30c9171b09adfaf798e6f2dd4d44a8b175be1f51b5bab64ef28ad4e2c964c`。
LLVM 元数据确认历史真机错误的 arg 36 是颜色附件 0 的 `half4 dest_0`，
由派生谓词 `has_dest_0` 门控；公开常量 `fc_has_attachment_0` 为索引 12，
但不能把两者等同。历史日志只记录索引 3 (`fc_vertex_layout`) 和 53
(`fc_texcoord_count0`)，尚缺真机失败 draw 的完整常量组。下一步记录并离线
重放那组常量，验证能否只对等价混合降级。本轮复用原缓存和 iOS 库，未改设备。

### 真机失败管线的常量重放

`ios-fetch-audit/` 的签名 HSP (`650017c1f7b047d576bb10772cef1ca2f11f932e9da143833c9f993c0e4d32b1`)
临时报告附件上限至少 1，并记录 `fixed_frag_lph_cpf` 的完整常量、失败管线的
函数句柄。PID 55015 先出一帧；点击后原生 `valueChanged(true)` 到达，随后
句柄 `392683246720` 两次报 framebuffer fetch 不支持，guest 停止。短点验收
因此退出；`pid-after-tap.log` 保存失败及同 PID 的 60 项常量。关键区别为
`fc_framebuffer_fetch=1`、`fc_dest_count=1`、`fc_image_function0=11`；Mac
圆角对照的 image function 是 10。`fc_has_attachment_0=0` 仍会读取 `dest_0`。

```sh
p=artifacts/navigation-20261122/ios-fetch-audit
swift tools/replay_ca_fetch_audit.swift \
  artifacts/staged-sysroot/System/Library/Frameworks/QuartzCore.framework/default.metallib \
  "$p/pid-after-tap.log" 55015 392683246720 "$p/replayed.air"
/opt/homebrew/opt/llvm/bin/llvm-dis "$p/replayed.air" -o -
```

正确重放生成 8,496 字节。类型编号 50/52 是 uchar2/uchar4，不能当成
ushort/uint；无匹配失败的旧日志被拒绝。生成的 `failed-fragment.ll` 保留真机
专用的形状计算，最终唯一返回值来自 `mix(sample, dest_0, w)`。下一步保留
这套几何计算，处理末端混合；不可直接替换成 Mac 圆形 shader，也不可假定
保留目标 alpha 与原运算对透明附件等价。临时源码已撤回，设备已重新安装
`native-zero-fetch-limit` 并重新启动 Toggle（PID 56619）。未执行同包联合验收。

### 双源混合验证透明度

`tools/prepare_ca_fetch_dual_blend.py` 将已专门化的最后一步
`mix(sample, dest_0, w)` 改为两个输出：原采样 RGBA、四通道相同的权重 `w`。
源和目标因子分别为 `OneMinusSource1Alpha` 和 `Source1Alpha`，对 RGB 与
alpha 相同。工具拒绝目标色在其他地方被使用或权重不是同一标量的组合；
不把这种改写推广到其他 framebuffer fetch 用法。

工具能组装 `ios-fetch-audit/failed-fragment.air` 的变体，保留真机的形状计算；
实际 GPU 像素对照使用 Mac 场景对应的原生 `TbdsXhfc_Icir_Isrc` 变体。
`rounded-clip-dual-host/` 的不透明场景与原生 PPM 字节一致，圆角门槛通过。
`rounded-clip-dual-alpha-verdict/` 的半透明场景逐像素比较原始 BGRA：65536
像素的四通道最大误差均为 0；两端背景 alpha=64，轨道内部 alpha=159。
复现命令（从仓库根目录执行，选择新输出目录）：

```sh
p=artifacts/navigation-20261122/rounded-clip-native-air
python3 tools/prepare_ca_fetch_dual_blend.py \
  "$p/native-air/008-TbdsXhfc_Icir_Isrc.air" "$p/dual-replay.air"
HM_CA_TRANSPARENT_CLIP=1 CA_DISABLE_GENERIC_SHADERS=1 \
HM_CA_CORNER_BLEND_AIR="$PWD/$p/dual-replay.air" \
python3 tools/run_chlorophyll_ca_compare.py --scene 7 --apple-specialization \
  --trace-draws --disable-memoryless-targets --color-attachment-limit 1 \
  --output artifacts/navigation-20261122/rounded-clip-dual-alpha-repeat
```

仍未确认手机 Vulkan 驱动启用了 `dualSrcBlend`，也未在手机执行重写变体。
探针不改变真机运行时。下一步确认设备特性，再决定接双源路径还是实现
目标纹理快照；真机完整联合验收保持未通过状态。

### 真机双源混合能力

独立探针用 DevEco SDK 编译成约 16 KiB 的命令行程序，但手机拒绝执行
`/data/local/tmp` 内上传的程序（`Permission denied`）；已删除手机临时文件。
改在签名运行时创建 Vulkan 逻辑设备后记录已启用的能力，不覆盖任何能力位。
`vulkan-blend-runtime/runtime-1000041.hsp` SHA-256
`091c8310a8fbfa3092f2638b29d52c431a82f4c1192ca5243e3b843cbe90c4ae`。
安装后运行原版 Toggle，`pid-61972-observed.log` 在 PID 61972 记录
`Vulkan enabled dualSrcBlend=0`，随后同进程保持运行且 `validFrameCount=2`。
这里确认的是应用实际逻辑设备配置；独立探针未能证明物理设备报告值。
本轮未点击或更换 guest，也未完成同包回归；设备保留上述诊断 HSP。

当前设备配置不能接 Mac 双源混合方案。后端 `texture/attached_reads.rs`
与 `render/shadows.rs` 已支持拆分 pass 后复制附件、为只读取自身像素的
shader 缩小复制范围。优先复用该路径，为已确认的单附件 `dest_0` 提供
上一段绘制完成后的目标色，再在原 shader 中完成 RGBA 混合。不能在同一次
draw 存在同像素重叠时把任意 framebuffer fetch 等同于 draw 前快照。

### 附件副本通过 Mac 像素对照

`prepare_ca_fetch_dual_blend.py --snapshot` 把已审计的 `dest_0` 改成
texture slot 31，按片元坐标读取目标色，保留原 `mix` 和覆盖计算。
Mac 探针在该 fragment pipeline 的绘制前记录 render-target barrier，
把当前颜色附件交给 metal2vulkan 已有的附件读取路径，不使用双源混合。
初版使用错误的编码器枚举名，未成功编译；随后宏名拼错使绑定分支未编入，
半透明像素检查失败。最终日志明确记录 `DRAW bound target copy pass=3 draw=2`。

`rounded-clip-snapshot-alpha-v4/` 的 65,536 个像素 BGRA 四通道误差均为 0；
`rounded-clip-snapshot-opaque/` 漏填和漏裁均为 0，PPM 与原生字节相同。
复现时沿用上一节双源命令，将生成步骤加 `--snapshot`，并把 `HM_CA_CORNER_BLEND_AIR`
指向生成的副本读取 AIR。不透明对照去掉 `HM_CA_TRANSPARENT_CLIP` 并加
`--require-rounded-clip`。两个结果均用已有 host Cargo 缓存，未部署新 HSP。

同工具已从 `ios-fetch-audit/failed-fragment.air` 组装 `snapshot.air`，
但只验证了组装；实际像素结果来自 Mac 圆角场景。下一步封装真机候选时要
匹配已采集的完整常量组合、确认附件与绘制的适用条件，再测首点和冷启动。

### 真机附件副本候选

`prepare_ca_snapshot_candidate.py` 将同 PID、同失败句柄的 60 项常量和
本机生成的副本读取 AIR 组合为本地头文件。候选匹配全部常量，绘制前核对
单附件 BGRA8、单采样、无子资源偏移和 slot 31 未占用。该实验不证明任意
重叠几何与 draw 前快照等价。头文件和哈希留在 artifacts，不提交 Apple AIR。

首包 `ios-snapshot-runtime/` 在 PID 3661 打开首个 encoder 后停住，0 帧。
原因是持有 `handleMutex` 时通过 `GetTextureInfo` 再取同一锁。将查询移到
锁外后，`ios-snapshot-runtime-v2/` SHA-256
`e001b707e621aaff809f164897086cf51c658a2ca1db5fb39613c59ade1e67ca`
在 PID 5612 出两帧。短点后出现 `valueChanged(true)`、完整常量匹配、绑定
附件副本、`drawIndexedPrimitives` 成功记录（24 个索引）。这一步没有旧的
`FramebufferFetch` 管线拒绝，但还没呈现回调后帧：随后 guest 在 scene
stage 9、PC `0x6058920f30` 访问异常并退出。仅凭时间先后不能把此异常
归因于 shader 或 GPU。原始 `post-tap.log` 与首点验收目录保留。

恢复时 force-stop 后仅重新安装 `vulkan-blend-runtime` HSP，安装成功见
`restore-install.log`。未卸载 guest、未重建 cache。复现实验源码见 v2
的 `sources/` 与 `worktree.patch`；本轮的 CMake 临时开关已移除，避免普通
构建复用候选。要重做候选，按冻结 CMake 恢复局部开关并把
`HM_CA_SNAPSHOT_CANDIDATE` 指向 `ios-fetch-audit/snapshot-candidate.h`，
用 `build_runtime_candidate.py` 冻结新目录并确认 Ninja 编译定义实际命中。
下一步符号化异常栈，并区分图形记录、缓存数据页和 UIKit 后续事务；不要把
记录 draw 当成完成呈现。剩余约 77 GiB，完整联合验收未通过。

### 真机绘制后崩溃与协议查询

以 PID 5612 的 cache base `0x60584e8000` 计算，fault PC
`0x6058920f30` 对应 `objc_copyProtocolList+0xa4`，回溯经 CoreFoundation
的 forwarding 到 QuartzCore `capture_backdrop+0x1a68`。用只读挂载
24A437 cache 的 `cache-address --runtime-base`、`ipsw dyld a2f` 和小范围
反汇编核对。staged sysroot 与 headers cache-view 都缺可用的 `.01`，
相关命令应指向现有挂载卷，无需再提取整个 cache。QuartzCore 虚表
`0x1e90052f0` 的地址点加 16 字节后，槽 `+0x3a8` 是
`MetalContext::update_texture_ownership`。其中调用 `setResponsibleProcess:`。

`ios-snapshot-texture-label/` 先补纹理 `label/setLabel:`。PID 11252
仍在同一相对地址崩溃，说明标签方法本身不足以恢复。随后将
`methodSignatureForSelector:` 从全进程枚举改为按具体 Metal facade
查询命名协议，保留已有方法优先，并记录找不到的选择器。
`ios-snapshot-protocol-scope/` HSP SHA-256
`cd480b27d772a48d9413e0bdd2592616a9f39019abeaa9c4ebdff74856c2e365`，
PID 13994 先出两帧，短点后绑定附件副本，`setResponsibleProcess:` 通过
协议签名进入现有的零返回转发（没有实际更改纹理归属）。原崩溃未复现，
第 3 帧真实呈现，之后 guest 仍 running。该帧约在回调后 4.18 秒出现。

原 `tap/result.json` 保留失败；补采 `settled/harmonios-latest.jpeg`
确认状态条 100% 蓝、绿轨两端呈圆角。旧 ROI `(865,956,95,32)` 在新图
落在白色滑块，不能拿该区域的绿色比例判新轨道未出现。裁剪图
`settled/track.png` 也显示滑块仍停在左侧，轨道边角有背景瑕疵。未验证
中间帧、连续切换、长按 Glass 或同包回归。设备保留 PID 13994，临时
CMake 开关已撤，冻结源码和日志仍可复现。继续以实际轨道和滑块位置
验收，不把状态条或单张圆角图当作动画通过。

### 补帧与两轮冷启动

`ios-snapshot-late-frame/` 签名 HSP SHA-256
`3c20c182b8693e0ef839ed18288f1ec949c21f92794e0b9cec7c3ee0a8ba1050`。
保留附件副本和协议查询修复，在短点后第 10、42 次 UIKit 更新各采一帧。
PID 17198 首点的第 3 帧前，`_UILiquidLensView` 模型 x=24、呈现 x=2；
第 4 帧前二者都是 x=24。两帧有独立的绘制、呈现记录和时间戳，却有相同的
像素哈希 `0x3ac26866347e3aeb`。仅增加更新周期无法让像素跟上呈现树；
下一步对同一帧追踪滑块 draw 的实际顶点，与呈现树及读回对照。

同包 PID 17198 反向短点和热进程十次通过。之后不重装 HSP，显式停止宿主两次，
PID 18008 与 20059 各从关闭态冷启并完成 10 次短点，所有回调和 SwiftUI
红蓝状态条均交替。`cold-1/result.json` 与 `cold-2/result.json` 均保留功能通过
及 `fullGoalAcceptance=false`。轨道颜色使用宽 ROI `(840,920,230,115)`，
不以受滑块遮挡的窄框判断开关状态。开启态截图中心扫描线 y=973 上，白色
滑块主要范围仍为 x=858..985（中心 921.5），不足以通过位置验收。原生 Glass、
动画过渡和帧节奏也未由此证明。上一轮轮询被中止后续接了同一会话，没有重跑或
覆盖两轮冷启动结果。

同一安装包的 Navigation PID 22190 在首轮等待窗口内未出帧；保留进程后
从 `nav/late-ready.log` 确认有效帧数变为 2。点击 `(575,975)` 后，日志有
`navigationArrived`，截图 `nav/detail/harmonios-latest.jpeg` 显示绿色
`Detail reached`。本轮通过 Push 和详情呈现，未测返回。

同一 HSP 启动双 Counter，PID 23929。B 就绪至切回 A 的 34.2 秒内，
guest 的 HTTP 成功计数 A 107→172、B 3→65；独立服务的 `dual/http.jsonl`
保留手机实际请求和 tick。两个 guest 保持运行，`dual/display/result.json`
的动态画面检查和 `dual/input/result.json` 的十次交叉点击均通过，A、B
各五次。未换包、重打缓存或覆盖旧报告。临时 CMake 嵌入开关已撤，候选
仍以冻结包和 `sources/` 为准；可用空间约 78 GiB。

### 滑块与绘制输入对照

`ios-snapshot-vertex-audit` 签名 HSP SHA-256
`5097a81ac6bf183cf21fdbbd5e9dfe4d8bda0d5b0d4ab384cfef5a098b3794fc`。
保留补帧和附件副本路径，仅在候选中记录前六帧的已知顶点布局：slot 1、
stride 48、float4 position、16 位索引，每笔最多 96 个索引。按索引顺序
对位置字段计算 FNV-1a；记录内的 frame 从零计数。普通构建未启用。

PID 29488 首次短点通过状态检查。`post-tap.log` 中，第 3 张呈现图之前
滑块呈现 x=2，第 4 张之前 x=24，两张像素哈希仍同为 `0x3ac26866347e3aeb`。
第 3 张捕获到 21 笔、随后捕获到 9 笔。按索引数和位置哈希对齐，后者
每笔都出现在前一帧，且顺序一致，含附件副本对应的 24 索引绘制。
该检查不覆盖其他布局、顶点常量矩阵、纹理内容或未记录绘制；不能声称全部
提交数据一致，也尚未单独标记滑块所属 draw。下一步按管线与渲染目标区分
滑块/轨道，记录变换矩阵，并检查 QuartzCore 的渲染树与呈现层是否同步。
诊断包仍安装，临时 CMake 开关已撤，两个冷启动和同包回归证据仍归原 HSP。

### 追踪滑块离屏纹理到屏幕

前一轮 `ios-snapshot-transform-audit/` 签名 HSP SHA-256 为
`f89c41b9210765d53a38ae8c91aae1dd8eddb31b70771cc521df1c14a3f9b972`。
PID 32074 首点状态通过；第 3、4 张呈现图哈希同为 `0x3ac26866347e3aeb`。
`post-tap.log` 对齐的 9 笔 draw 中，slot 2 的 64 字节、slot 3 的
16 字节哈希不变，多数顶点前 40 字节哈希变化。因此位置字段相同不代表
所有顶点输入相同。后帧省略多数 64×64 中间绘制。

`ios-snapshot-texture-flow/` 签名 HSP SHA-256 为
`e639bca1febf05a6e48e533cf41801b5a434d3f8649e1f07237a45fc0f3c13cd`。
用同一候选头文件与 `tools/build_runtime_candidate.py --output <新目录>`
构建。HDC `install -r` 仅覆盖 runtime HSP，通过 `aa start -b
fun.oboard.hamintosh -m guest_swiftui_toggle_56353a56 -a Guest_2d2f4efdAbility`
冷启，等待该 PID 有有效帧后运行 `verify_toggle_native_input.py`。本次未
传 `--rounds`，工具默认四次；PID 34488 四次状态均通过，结果明确保留
`fullGoalAcceptance=false`。未重装 guest 或重打 cache，磁盘余约 78 GiB。

新增已知布局的顶点 XY 范围、目标句柄和当前 fragment 绑定句柄。绑定
表示 encoder 当前状态，不保证 shader 实际读取。`draw-pair.log` 按句柄
串起 backdrop → displacement → downsample → blur → 64×64 纹理
`392689054560` → 屏幕目标末尾 6/48 索引绘制。首次切到开启，两张图均
执行了效果链，哈希不同，但最后两笔的范围始终是 `(245,266)–(282,290)`；
这与截图白块 x≈858..985 对应。其间 UIKit 滑块呈现 x 已从 2 变为 24。
反向切换，后两张屏幕合成的范围均为 `(267,266)–(304,290)`，即保持在
此前开启位置，尽管 UIKit 呈现 x 已从 24 回到 2。这里观察到坐标落后一
次切换。它在最终 GPU 合成之前就存在，单独重算离屏纹理没有纠正位置；
仍需区分 CARenderer 局部状态与上游 CAContext 已提交渲染树。

### 第四帧重建 CARenderer 的负对照

`ios-snapshot-fresh-renderer/` SHA-256
`7d9eb6e9abd7bb94c2dba694f9b8cb7e4a90a3e0eb727eb9a593a6e7374bd9d0`。
PID 36896 首点通过状态检查。释放旧 renderer 后再创建的路径停在第四帧
开头；`late-render.log` 中仍是 running、三张有效帧、无终止信号，且没有
释放后的标记。不能由此判断新 renderer 是否纠正坐标。

`ios-snapshot-fresh-retained/` SHA-256
`34deb442825f722df7adfcb6f9edc18cc1560c051d71a42e7f594a81ddbd125c`。
PID 38434 保留旧实例到进程退出，仅第四帧新建 renderer，复用队列和输出
纹理，并重绑真实 context/root。首点通过状态检查。`post-tap.log` 确认
重新创建、以新离屏纹理重跑 Glass 链并呈现第四帧，哈希为
`0x3ac26866347e3aeb`。最终 6/48 索引绘制仍是 `(245,266)–(282,290)`，
此时模型和呈现层 x 均为 24。替换 CARenderer 实例和离屏纹理仍不足以消除
滞后；续查同一次采帧中图层动画的时钟、祖先变换和 CAContext 提交给渲染树
的几何。不要把保留旧 renderer 合入产品，也不要改最终顶点来掩盖问题。

三份诊断产物用共享构建目录生成，共约 120 MiB。临时开关和重建实验代码
已撤，其他既有变更保留。重新计算并校验 `ios-snapshot-late-frame/` 的
HSP 哈希后，仅 force-stop 宿主并用 HDC `install -r` 覆盖 runtime，
回执见 `ios-snapshot-fresh-retained/restore-install.log`；未重新运行，
也没有直接读取安装后原始字节。本轮未验收过渡、长按或新包的整组回归。

### 采样时间与补帧负对照

`ios-snapshot-sample-time/` 签名 HSP SHA-256
`52f11afbc1f1e210fbb5c495e6b01420913fa8e2e8c4cc20beb3396cea5d754f`。
PID 40979 首点状态通过。通过 `convertRect:toLayer:nil` 分别读取模型和
呈现层全局矩形。第三张呈现图之前模型 x=267、呈现 x=245；第四张之前
两者均 x=267，y=266、宽 37、高 24 不变。第四张的 `beginFrameAtTime`
时间比 `CACurrentMediaTime` 大 1 秒；最终 6/48 索引范围仍从 x=245
开始，输出哈希 `0x3ac26866347e3aeb`。`nextFrameTime` 在静态首帧为
无限，首点后两次均等于输入采样时间，表示渲染器仍请求后续刷新。

`ios-snapshot-sample-burst/` 签名 HSP SHA-256
`5c21abda44f92bf106a20e64634e9901813e945318d25585e08dcd207b5b9d82`。
恢复真实媒体时间、单次输入，在原有更新倒数 32/0 之间加 24/16/8。
PID 42675 首点状态通过，五张点击后帧均出图，连续呈现序号 3–7，像素
哈希全为 `0x3ac26866347e3aeb`；第 4–7 张前的呈现层全局 x 均已为
267，记录范围内的最后屏幕绘制仍为 x=245。原始 `post-tap.log` 保留
时序。补几帧或仅调大 `beginFrameAtTime` 参数都未纠正位置，但还不能
排除渲染树中持续存在的动画或另一个本地时钟。续查位置及动画属性从
模型传入 CAContext 渲染树的提交过程；避免把固定次数补帧用作修复。

两个候选以同一附件副本头文件生成，复用已有构建缓存。从 `sources/`
和 `worktree.patch` 可恢复临时宏和采样点。已撤回源码实验；HDC 按
`restore-sha256.log` 校验后重新安装 `ios-snapshot-late-frame`，成功
回执见 `ios-snapshot-sample-burst/restore-install.log`。未重装 guest，
未在两个诊断包上跑完整联合验收。

### CAContext 身份与提交编号

`ios-snapshot-context-audit/` 签名 HSP SHA-256
`365c11bb0f0fe824e0a175ff7e4c3b34db33ab33932c867db80980935fd8fe61`。
该包仅增加 `beginFrameAtTime` 前的只读上下文记录，保留真实媒体时间和
原两帧采样。PID 45411 首点状态通过。`post-tap.log` 的四次采帧中，
绑定对象、根层 `context` 与 CARenderer `context` 始终是同一个对象，
`contextId`、`layer` 和 `renderContext` 也一致；`commitId` 依次
为 2、3、8、10。第四张图前滑块呈现 x=24，屏幕最后两笔的范围仍从
全局 x=245 开始，像素哈希 `0x3ac26866347e3aeb`。这排除了在这些帧
读错 CAContext 或提交编号停滞，但未证明第 10 次提交包含滑块的新位置。

用现有 `fbs-mode-reverse/QuartzCore` 的符号表和小范围反汇编核对：
`beginFrameAtTime:timeStamp:` 调用 `CA::Render::Update::add_context`；
`commitId` 读的是 `CA::Context` 上的计数，不能当作单层属性回执。
下一步以 `CALayerGetRenderId` 关联滑块，核对 `Render::Context` 对象
查找方法的 ABI 与对象寿命，再只读比较提交后的几何和采样属性。未调用
未核实签名的归档函数，也未重提取系统缓存。

候选源码已冻结，临时宏和日志已从工作区撤回。HDC 校验旧基线哈希后
重新安装 `ios-snapshot-late-frame`，成功回执见候选目录的
`restore-install.log`；未重装 guest，未重跑完整验收。

### 滑块已提交的渲染树矩形

`ios-snapshot-render-tree/` 签名 HSP SHA-256
`10c81f156e181e3cc105661d4f5a7daa7795abcbcb4b5c85b04832cef7669a2f`。
PID 48581 短点状态通过。以 `CALayerGetRenderId` 关联滑块和父层，在
`beginFrameAtTime` 前用与原生采帧相同的渲染上下文锁查找两个对象，读取
`CA::Render::Layer::frame(parent)`；私有调用只在冻结诊断候选中启用。
从已有 QuartzCore 反汇编确认，内部 `lookup_object` 的调用约定先传
哈希桶和掩码，再传 ID、generation、type 和 error，不能按 C++ 符号
表面签名直接调用；矩形通过四个浮点寄存器返回。

`post-tap.log` 中第一帧前尚无对象（error=1）；第二帧前矩形为
`(2,2,37,24)`，第三、四帧前同一 render ID 的矩形均为
`(24,2,37,24)`。第四帧前 UIKit 的模型、呈现层也均为 x=24，但
最终 6/48 索引屏幕绘制仍从全局 x=245 开始。新位置已经进入已提交的
渲染层。下一步在同一 render ID 上分辨渲染侧动画采样与绘制节点几何，
可从 `CA::Render::Animation::map_time` 和 `Updater::prepare_layer0`
定位；当前证据不证明具体是动画或下游几何缓存。

临时宏和地址探针已撤回；冻结源码、构建及设备日志均在候选目录。
校验原 HSP 哈希后已恢复安装 `ios-snapshot-late-frame`，回执见
`restore-install.log`。未重装 guest，未重跑完整联合验收。

### 呈现修饰器与本地发布对照

`ios-snapshot-layer-timing/` 签名 HSP SHA-256
`e525b58cb818cf5c2b8cb752cce9c6be43bf27725ae63225ccbe5bf5cdd71096`。
PID 51797 首点状态通过。QuartzCore 的 `Updater::prepare_layer0`
分别读取普通动画和 `PresentationModifier`，先调用后者的 `fetch`，
再调用 `apply` 及动画求值。按同一渲染 ID 在采帧前检查滑块和五层祖先：
第二帧可读取，均无普通动画或呈现修饰器；第三、四帧滑块有 4 个呈现
修饰器，普通动画仍为 0，五层祖先两类均为 0。第四帧屏幕最终绘制仍从
全局 x=245 开始。UIKit 的 `animationKeys=0` 不涵盖这类修饰器。

`ios-snapshot-local-modifier-flush/` SHA-256
`1f9a9219bdac5f0f5ca4737e4b8ab63053ffc8d9c66ef23bd36f68bbf37ab3a5`。
PID 53908 首点状态通过；第四帧前从滑块取 `presentationModifiers`，
去重后对一个组调用 `flushLocallyWithTargetTime:`，参数是真实采帧时间。
`post-tap.log` 确认调用返回并呈现第四帧，但最后两笔绘制范围仍是
`(245,266)–(282,290)`，哈希仍为 `0x3ac26866347e3aeb`。仅调用本地
发布不够。续查组 `shmem` 与渲染修饰器 `fetch` 的 backing 是否共享，
并对比 slot、发布序号和 position 的 payload；仍未证明共享映射失效或
就是修饰器造成坐标停滞。保留真实动画，不移除修饰器作为产品修复。

两个签名包用现有缓存构建，源码和日志均已冻结，临时改动已撤。校验原包
哈希后只覆盖安装 `ios-snapshot-late-frame`，回执见第二候选目录，未重装
guest 或重打 cache。本轮未运行完整联合验收。

### 位置写入后未发布，原生发布使滑块落位

`ios-snapshot-modifier-payload/` HSP SHA-256
`eb39b2a9a4b92c82ca4f02a248fb338ea8a38e23749a269427b0f359b03644d8`。
PID 57978 首点状态通过。`post-tap.log` 证明发布端、读取端的 Shmem
对象和数据地址均相同。第四帧前 slot 0 的位置中心在 bank 0 写入
`(42.5,14)`，但 header 低位仍选 bank 1，后者和渲染槽 bank 2 都是
`(20.5,14)`。`PresentationModifier::fetch` 按 header 低位读取，
`apply` 读取第三槽；不需要修复两端共享映射。

`ios-snapshot-modifier-publish/` HSP SHA-256
`5cc98d6ce494db37e16cca64e185bff81c488d7b65eed424532b53e23fdb647f`。
PID 60340 首点状态通过。仅第四帧前对原有组调用原生
`flushWithTargetTime:`，没有写滑块坐标。header 低位切到 bank 0，
后续形变链和最终屏幕 6/48 索引绘制从旧 x=245 移到 x=267，呈现哈希
为 `0xc4c2b7e30712256f`。这是单点落位的因果对照，未证明过渡或长按。

下一步沿 `flushWithTransactionAndTargetTime:` 查正常发布：该入口依
组 local context ID 选择路径，非零时还可加入事务命令 27。应核对真机
实际选择及上下文消费；不要把第四帧硬编码发布当作产品修复。临时探针、
源码及构建记录保存在冻结目录；两包复用现有缓存。手机校验哈希后恢复
安装 `ios-snapshot-late-frame`，回执见第二候选的 `restore-install.log`。

### 原生发布发生在状态回调之前

`ios-snapshot-native-publish-trace/` HSP SHA-256
`7bca9cf8d154f69628bd5ce7493cfee1a8f58f638857d1aab77aebbd6900e70b`。
PID 65408 两次短点均通过状态检查。每次新组先走
`flushLocallyWithTargetTime:`，槽位保持 0，再走 `flushWithTargetTime:`，
槽位 0→1。两次发布分别早于 `valueChanged` 约 796、558 毫秒；回调后
未见三个已挂接入口再发布，首点后的第四帧仍从 x=245 绘制。没有观察到
`flushWithTransactionAndTargetTime:`，不能据此认定事务命令 27 丢失。

`ios-snapshot-pending-publish/` HSP SHA-256
`a2b86da7ef6626949364d8fbf3ed839fccb36383dbc616c6fe200670613b5bdd`。
尝试用 `markWritten:` 按线程记录待发布组，下一次采帧前只处理仍在图层树
上的匹配组。PID 3174 首帧通过；短点的 Down、Up 到达，但 Up 前已见
长按识别器进入 began，随后只见原生组首次发布，未见 `valueChanged`
或新呈现帧。验收退出 1；未观察到补发分支执行。此结果未区分插桩开销
与本来就存在的输入时序波动。临时诊断已撤回，保留冻结包、源码及日志；
已校验并重新安装原基线，回执见此候选 `restore-install.log`。

下一步优先定位 UIKit 更新阶段中实际执行最终 `write` 的调用者，确认其
发布责任和写入时序。避免在 `markWritten:` 热路径做对象查找或容器分配。

### 按待写标记发布，两个方向均落位

`ios-snapshot-bitmap-publish/` 签名 HSP SHA-256
`44a09d03cdfc1d6c12dbd57356b4b27e95419b0664e4b7b452c748e7299431d3`。
不用热路径插桩；采帧前从根层去重修饰器组，仅在原生写入标记包含有效
槽时调用 `flushWithTargetTime:`。PID 8164 首次开、关均有回调和新帧。
两次首次采帧均未补发；后续帧各发布一组，最终滑块范围分别从 x=245
移到 267、从 x=267 回到 245。地址检查仅针对已核对的 24A437，代码
保留在 `HM_CA_PENDING_BITMAP_PROBE` 下；普通构建默认关闭。复现时从
候选 `sources/` 恢复临时 CMake 定义，使用原附件副本头与构建脚本。

同一安装的 HSP，PID 8301、10188 分别冷启动并各切换十次。两份
`cold-*/result.json` 均通过 SwiftUI 状态、回调和真实帧检查。在
`tap-*.jpeg` 上取 y=973 的最长白色连续区（RGB 均 ≥249），两轮开启
中心 x=998.5–1000，关闭 x=918.5–924。该检查证明落位左右交替，
未证明纵向对齐、过渡圆角或长按 Glass；`fullGoalAcceptance=false`。

同包 Navigation PID 11324 收到 `navigationArrived`。首次截图 OCR
未找到正文；稍后第三张有效帧的 `nav/late-detail.jpeg` 可直接看到绿色
`Detail reached`，返回未验收。双 Counter 同包 PID 14157，六张动态
画面与十次交叉点击均通过。独立回执表明十个点击窗口内，后台 App 每次
推进 2–3 tick，HTTP 序号每次前进 3–6。125 秒观察器仅记录启动 B，
未完成计划中的 30 秒后台窗口后自动切回 A；此缺口仍保留。

手机保留上述候选，未重装 guest 或重打 cache；有界 HTTP 服务已停止。
下一步用同包采过渡帧与长按，再校验后台长窗口和 Navigation 返回。

### 同包长按、过渡与后台窗口复核

未重装 `ios-snapshot-bitmap-publish`。冷启 PID 16067，用 HDC
`uitest uiInput longClick 920 973`，与六次 `snapshot_display` 并行，
保留 `long-press/` 中的原始日志和 JPEG。触点源时间 Down→Up 为
1.495 秒；同一 UIKit `UILongPressGestureRecognizer` 在 Up 投递前
为 began。第 3、4 张真实帧均早于 Up 的源时间，但控制中心区域与按前
一致；末四张截图仅在所测框右缘 6px 带内有差异，未证明长按原生玻璃。
按压时两帧仍为左侧 37×24pt 滑块。UIKit `afterUpdateComplete` 在
两张按压帧之间只记录一次，下一次已在松手之后。松手后收到一次开启
回调，并最终呈现落位帧。续查按住期间的 UIKit 更新和呈现时机，不能
用松手后的新帧判长按通过。

同 PID 短点关闭，`transition-off/` 八张连拍仅有两种轨道区域像素。
显示日志记录回调后先呈现第 7 帧、约 1.61 秒后呈现补发位置的第 8 帧；
连拍不能逐帧证明轨道圆角和滑块居中。这仍是帧节奏与过渡的失败证据，
不是完整视觉验收。设备截图临时文件已删除，手机保留同一 HSP。

复核原同包双 App 记录：PID 14157 的观察结束时 A 隐藏、B 可见，两个
guest 都运行。B 就绪到后续画面工具首次采 A 相隔约 34.9 秒；就绪后
30 秒窗内，独立回执 A tick 56→85 / HTTP 序号 115→178，B tick
4→33 / HTTP 序号 6→64。观察器本身仍未记录计划中的自动切回 A，
随后画面和交叉输入工具才验证了切换，不能把自动返回项改成通过。

### 识别后按住时补帧对照

`ios-snapshot-held-frame/` HSP SHA-256
`60b3fad352cd60d4c0909b13d4724deee4e59ce6fa7661973c8549c327ab938a`。
保留 bitmap 发布候选，在 UIKit 更新结束和 RunLoop 等待钩子中，若
触点仍在、队列无后续触点、原生长按识别器为 began 或 changed，则
每次接触最多额外采一帧。用 HDC 同一长按命令并行采八张 JPEG，未换 guest。

PID 22924 的额外帧序号 4，识别器为 began，呈现时刻
`621746595955021ns`，早于 Up 源时间 `621747377091740ns`。其后还有
一张正常调度的帧也早于 Up。两帧中的滑块模型和呈现矩形均为
`(2,2,37,24)`；相对按前截图，轨道框内变化只在右缘 6px 带内。
审计到的 `displacement_map_lph` 绘制出现在松手并收到开启回调之后。
这次确认识别后能按住出帧，但单次补帧没有呈现可验证的 Glass。续查
识别器 action 与 UIKit 按压状态写入，区分 began 与效果真正提交的时刻。

临时改动已撤，证据和源码冻结在候选目录；校验哈希后恢复安装
`ios-snapshot-bitmap-publish`，见 `restore-install.log`。此次未重跑
同包完整验收。

### 原生按压动作之后没有及时采帧

从现有挂载 cache 用 `ipsw dyld sym -i UIKitCore` 定位
`_handleLongPress:` 和 `_transitionKnobToPressed:on:animated:`，未提取
完整 UIKitCore。`ios-snapshot-hold-action/` 签名 HSP SHA-256
`1ed104739dd599f254f1d9189826c24ee07d63501f1b83a447881ff25dbc8845`。
PID 28705 原样调用 UIKit，仅记录入口参数。按住时第 3、4 张图分别在
16:42:36.141、36.355 呈现；真正的 action began 到 36.369，随后
36.396 调用 `pressed=1 on=0 animated=1`。此前两张按住帧均早于
按压过渡，不能用来判断该效果已经绘制。Up 在 38.454 投递，此后才
再次出图，并收到开启回调与最终落位帧。

`ios-snapshot-hold-action-frame/` SHA-256
`8bd0dd22ab74c3ddd3f767a949db9d5760efb8cb8ffdc54a35274655c8cb53a1`。
PID 30599 在按压过渡返回后只置 `sceneNeedsFrame`；`after.log` 里
按住帧仍早于 action，之后第一张形变绘制与呈现均晚于 Up，八张
并行截图不能给出 Glass 通过证据。

`ios-snapshot-hold-post-commit/` SHA-256
`37fe6471e8cd3a42b41337c7256eec9a142872073d01764bde8e290a2f98226d`。
PID 32285 改为让 `afterUpdateComplete` 消费按压采帧请求。
16:48:48.158 原生按压过渡进入，49.739 投递 Up，下一次记录到
`afterUpdateComplete` 已在 52.140，本次未触发按住采帧分支。续查
原生过渡返回后的调度与提交点；只设置等待标志或等待下一次 UIKit
更新不足以在按住时获得画面。不要把识别器状态当作效果已提交。

三个临时签名实验复用现有缓存，源码及严格时序已冻结，未重装 guest。
探针已撤并按哈希重新安装 `ios-snapshot-bitmap-publish`，回执见最后
一个候选目录。未复验完整目标。

### 长按 action 返回时 Up 已排队

`ios-snapshot-hold-direct/` HSP SHA-256
`8a2ec1160407ddaf033926b436da2af8c9cac90d8ef8f8a744a2b38860dd4c07`。
仅在原生 `_handleLongPress:` 的 began 调用返回后尝试采帧；仍按住、
非重入且无待投递触点才执行。PID 35562 未到达采帧分支；并行采集
八张截图，轨道框内仍仅右缘 6px 有变化。该包未记录跳过原因。

`ios-snapshot-hold-direct-guard/` HSP SHA-256
`cb77bd130c48c049e3a3723248368b4b4ad5934a6f6e7cdcae7b966f5c621f8c`。
PID 37695 证实探针已装，began action 返回时 held=1、painting=0、
snapshot=0、pending=1，随后 92ms 内客体投递 Up。此前第 4 张帧在
`623437963726740ns` 呈现；Up 的源时间为 `623438597891427ns`。
因此直接采样没有实际执行，不能判定按压效果是否已经提交。续查 began
action 内部的耗时，找出为什么返回时源端触点已结束；保留 Up 的输入
优先级，不能通过延迟投递把松手后画面算成长按通过。

两个实验的原始日志和源码均已冻结，临时探针已撤。重新校验哈希后只
覆盖安装 `ios-snapshot-bitmap-publish`，成功回执见第二候选目录；
未重打缓存、未换 guest、未复验完整目标。

### 首次按压过渡占用客体线程

`ios-snapshot-hold-timing/` HSP SHA-256
`2d767a2f418d40b82dcca0b7f1f05bb35a532100d0b46a835535dc7015f1780d`。
PID 40983 用原长按命令；探针只读单调时钟，不插入绘制。began action
耗时 2.001 秒，第一次原生滑块过渡占 1.880 秒，紧随的同入口调用仅
39ms。Up 源时间在 action 开始后 634ms，返回后 96ms 投递。

`ios-snapshot-hold-cpu/` HSP SHA-256
`6fdd321cde018edc47a08f46f429ebfbd6820707484e25149e8786fb88f107e6`。
PID 44002 同条件复现：began action 1.964 秒；第一次滑块过渡 1.844 秒，
线程实际 CPU 时间 1.609 秒，会话级 TLS trap 增量 38,449；第二次同入口
约 40ms、903 次。Up 源时间在 action 开始后 634ms，返回时已排队。
频繁的 libobjc、libsystem_platform 与 libsystem_pthread 站点和历史
TLS 钩子一致。这些计数支持优先分析 CPU 与信号路径，但不能直接把
1.609 秒全归到 TLS。续查首次过渡的调用链及 trap 热点，分别量化 UIKit
工作量与每次 trap 的成本。改采帧点或继续延后 Up 不能增加真实按住窗口。

两个候选的源码与 `after.log` 均已冻结。临时探针已撤，校验原哈希后
重新安装 `ios-snapshot-bitmap-publish`，回执见 CPU 候选目录。未换
guest 或重打 cache，未复验完整目标。

### 关闭信号站点统计的耗时对照

`ios-snapshot-hold-no-trap-table/` 签名 HSP SHA-256
`7b04d9774c57982ee765b94fc460c570a7416ffd4dcc6c6a9778a4fc1e93ec93`。
只关闭 `ProbeSignal` 中的站点表扫描及其首次命中日志，保留信号处理、
TLS 值、累计计数和输入顺序。PID 48864 同样冷启后执行
`uitest uiInput longClick 920 973`。首次原生按压过渡耗时 1.830 秒，
线程 CPU 1.604 秒，会话新增 38,347 次 TLS trap；第二次同入口约
39ms、903 次。对照带站点表的 1.844 秒、1.609 秒及 38,449 次，
没有可用的延迟改善。Up 源事件在首次过渡开始后 588ms 已发生，随后仍有
一次开启回调。没有在按住窗口呈现 Glass 的证据。

此实验只对照用户态站点表，不能量化信号往返或 TLS 模拟的总成本。
下一步应采首次原生按压过渡的调用栈，或用独立微基准量化每次 trap，避免
继续通过删诊断或调整补帧时刻猜测。临时源码已撤，候选目录保留源码及
`after.log`。按哈希校验并恢复 `ios-snapshot-bitmap-publish`，成功回执
见 `restore-install.log`。复用原缓存，未换 guest，未复验完整目标。

### 首次按压的连续调用栈

沿用手机上的 `ios-snapshot-bitmap-publish`，未换包。`hold-stack/`
的单次 `sampleRoot` 请求在 PID 50778 返回 `sampleError=0`，但即时
状态无已完成样本；原始信号日志有同一 root TID 的宿主信号处理现场，
没有完整的按压调用链。不要把请求返回值当成采样内容。

`hold-profile/` 冷启 PID 51967、root TID 53737，等两张真帧后运行
`hiperf record -t 53737 -d 4 -f 350 -s fp`，约 0.5 秒后输入
`uitest uiInput longClick 920 973`。记录 1714 个样本、零丢样，保留
`hiperf.data` 与 `dump.log`，删除手机临时采样文件。首个约
0.752 秒的动作窗口以单调时间 625524850000000 为分析起点、以实际
Up 源时间 625525602372365 为上界。319 条 sample 记录中，205 条
含 `_updateDisplayAnimated:`，156 条含
`actuallySetLifted:animated:alongsideAnimations:completion:`，210 条
含同一宿主信号边界地址 `0x5acbdba46c`。这些集合重叠，不能相加或
当作排他耗时。

按本进程 cache 基址 `0x60584f8000` 和 preferred base `0x180000000`
换算并用 `ipsw dyld a2f` 查证，样本链包含 `Gestures` → UIKit
`_sendActionWithGestureRecognizer:` → `_handleLongPressWithGestureLocationInBounds:gestureState:`
→ `_updateDisplayAnimated:` → `_transitionKnobToPressed:on:animated:`
→ `setLifted` → `actuallySetLifted`，内侧还能见到相邻 UIKit 函数与
`performWithoutAnimation:`。下一步应量化 `setLifted` 内侧的冷路径和
信号往返，不能根据采样占比跳过原生效果或直接归因于 TLS。此次没有
验证回调后画面或按住玻璃像素，完整验收不变。

### 抬升内部的两条路径

复用 `hold-profile/dump.log`，以原始 callchain 为准，每个位置在同一
sample 中仅计一次。156 条 `actuallySetLifted` 栈中，53 条包含
`UIView _addSubview:positioned:relativeTo:`，50 条包含 `UIWindow
safeAreaInsets`；另外 40 条包含 `+[PTDomain rootSettings]`。插入
子视图和读取设置的样本没有重叠，不能把初始化设置误判为安全区计算。
两条路径分别从 `0x1863d5570` 和 `0x1863d5590` 附近进入。设置路径
还包含 `+[PTDomain _sharedInstance]`；仅凭这次采样无法区分首次配置
初始化的成本与后续调用成本。下一步分别测这两条路径的首次、再次调用，
优先验证设置是否可在首帧后独立预热，保留原生视图插入与动画行为。

```sh
python3 tools/analyze_toggle_lift_profile.py \
  artifacts/navigation-20261122/ios-snapshot-bitmap-publish/hold-profile/dump.log \
  --cache-base 0x60584f8000 --start-ns 625524850000000 --end-ns 625525602372365
```

地址仅适用于 24A437；纯地址反汇编用 `ipsw dyld disass --quiet`，默认
符号增强模式试图在只读卷写 `.a2s` 并失败，未生成全缓存索引。本轮只
重分析已有采样，未换包或取得新的视觉通过证据。

### Flex 设置预热的真机对照

沿设置读取分支核对 `0x186112610`，其元数据对应 UIKit 的
`_TtC5UIKit32_UIFlexInteractionSettingsDomain`。`ios-snapshot-flex-warm/`
签名 HSP SHA-256 为
`887a3680f5dc5c4ae12e9d6c07553c5c9bf65b890357d05fa7d00d52ba5dae96`。
首帧后、无触摸时连续调用两次原生 `rootSettings`，并保持原生滑块
过渡和输入顺序，仅记录首个按压过渡的耗时。

同一个候选冷启 PID 64789 和 65016，设置冷读分别耗时 359ms、376ms，
热读分别耗时 0.95ms、0.90ms，两次读取在各自进程返回同一对象。
随后首次按压过渡分别耗时 1.502 秒、1.394 秒，较先前约 1.84 秒的
对照缩短约 0.34–0.45 秒。两轮 Up 源事件分别在过渡开始后约 595ms、
565ms 发生，仍早于过渡返回。证据在 `after.log`、`repeat-after.log`；
没有新增按住时 Glass 像素通过证据。

此对照把部分设置初始化移到了首帧之后，也给该空闲点增加约 0.36 秒工作。
暂不将预热接入默认路径；下一步测量原生子视图插入和安全区计算的成本。
临时源码已撤，已校验并恢复安装 `ios-snapshot-bitmap-publish`，回执见
`restore-install.log`。未换 guest 或重打 cache，未复验完整目标。

### 首次按压的视图插入耗时

`ios-snapshot-insert-timing/` 签名 HSP SHA-256
`6f0e7db3d6815dca985bec1a0c4e1d847fa8ac7a1c36755d6151d361a16c1a56`。
不加 Flex 预热；仅在原生滑块的按压过渡调用范围内，统计最外层
`UIView _addSubview:positioned:relativeTo:` 和 `UIWindow safeAreaInsets`，
保持原始方法、返回值和输入顺序。PID 6658 冷启出两帧后，在 `(920,973)`
执行 HDC `uitest uiInput longClick`。原始计时见 `after.log`。

首次过渡共 1782.9ms，其中五次最外层插入合计 335.4ms；两次窗口安全区
查询合计 107.9ms，全部包含在插入时间内。约 1447.5ms 在所测插入调用
之外。紧随的同入口过渡耗时 36.3ms，无插入或安全区查询；Up 源事件在
首次过渡开始后 581.4ms 已发生，松手后收到一次开启回调。未采视觉通过
证据。仅优化安全区不能覆盖剩余延迟，需继续查抬升在视图插入之外的工作。

临时探针已撤，冻结源码及复现参数在候选目录。校验原 HSP 哈希后已恢复
安装 `ios-snapshot-bitmap-publish`，回执见 `restore-install.log`。
未换 guest 或重打缓存，未复验完整目标。

### 五秒静止长按仍缺中段呈现

沿用 `ios-snapshot-bitmap-publish`，未换包；冷启 PID 8802、root TID
9944，等两张有效帧后，执行 `hdc shell uinput -T -d 920 973 -i 5000 -u
920 973`，并行采十张原始截图。与固定约 1.5 秒的 `uitest longClick`
分开作为延长接触的诊断对照；全部证据在 `hold-five-seconds/`。

Down/Up 源时间为 `628571665213615` / `628576706096584` ns，实际
接触 5.041 秒，无移动阶段。UIKit 抬手投递前的长按识别器为 began。
按住期间只呈现序号 3、4，分别在 Down 后 544ms、714ms；对应的滑块
模型和呈现矩形均为 `(2,2,37,24)`。最后一张按住帧到 Up 源事件之间
约 4.327 秒无新呈现。第一笔记录到的 `displacement_map_lph` 在 Up
投递后；序号 5 到 Up 源事件约 2.775 秒。截图按 `(840,920,230,115)`
裁取并比较 RGB 哈希，第 3–9 张轨道区完全一致，未见可验证的按住
玻璃状态。截屏结束后已删除手机上的本次临时文件。

延长真实接触仍不足以进入按住呈现。首次过渡 CPU 开销和按住期间的
刷新时机应分开验证；此包没有首次过渡返回时间的探针，不能从这组数据
推断其在何时返回。下一步可把标记的原生 began 返回和一次有界采帧
放入同一实验，并保留源端 Up 时间作为上界。完整目标未通过。

### 直接采帧进入形变绘制，但会阻塞输入

复用已冻结的 `ios-snapshot-hold-direct-guard`（SHA-256
`cb77bd130c48c049e3a3723248368b4b4ad5934a6f6e7cdcae7b966f5c621f8c`），
没有重建或改源码。与前节同样用 `uinput -T -d 920 973 -i <毫秒>
-u 920 973`，分别按住 5 秒、8 秒，保存 `hold-five-seconds/` 和
`hold-eight-seconds/` 的原始截图、时序与日志。

PID 12203 的 began action 返回时队列为空，直接采帧实际执行。
`displacement_map_lph` 在 18:29:20.562 记录，效果几何已扩大；
第 5 帧真实呈现于 `628879697477052ns`，比源端 Up
`628879627527365ns` 晚 69.95ms，虽早于客体投递 Up，仍不能算
按住呈现。同步采帧约耗时 2.73 秒。

PID 12788 的 8 秒对照进入直接采帧后，至收尾仍未返回；四帧不再增加，
一条触摸积压，`layerTargetBusy=false`，未进入新一帧的可观测渲染段。
`sample.log` 中 root TID 的客体栈地址 `0x18053d4c8` 对应
`__pthread_mutex_firstfit_wake+28`，不能凭单一栈边界定因。直接在手势
action 同步执行刷新不可用。续查 action 外的主线程提交/调度点，并继续
以源端 Up 和真实呈现时刻为准。未复验完整验收。

校验哈希后已恢复安装 `ios-snapshot-bitmap-publish`，回执在 8 秒
候选证据目录。两轮手机临时截图均已删除。

### 经 scene 事件在源端 Up 前呈现原生形变

`ios-snapshot-hold-event/` 签名 HSP SHA-256 为
`830ac298ccdae87acd089a9a18276cbed9883d9bbb9d7bbe656bff67804b5b08`。
began action 返回后经现有 scene Mach 端口请求补帧；事件回调先送
输入，仅在原触点仍按住且没有排队输入时进入采样。源文件和工作区补丁
随候选冻结；`HM_CA_HOLD_EVENT_PROBE` 暂不作为正式修复。

PID 16583、root TID 16843 冷启，在 `(920,973)` 执行
`uinput -T -d 920 973 -i 8000 -u 920 973`。唤醒提交于 18:37:47.195，
约 11ms 后开始采样。原生 `displacement_map_lph` 绘制已扩至
`(245,267)–(303,304)`。第 5 帧实际呈现时间 `629386999088927ns`，
哈希 `0x59d52510854bfe23`，比源端 Up `629390937202365ns` 早
3.938 秒；采样耗时约 1.79 秒。Up 投递后有一次开启回调。原始日志
为 `after.log`。`hold-comparison.png` 的下排实拍可见红色矩形和黑区
溢出；这是按住呈现的时序证据，玻璃外观仍未通过。不能把八秒诊断输入
当作普通长按，也没有在本包复验两个冷启及其他 guest。

同一帧的索引绘制记录显示先从最终目标取背景到 64×64 纹理，原生形变
用该背景和另一张 64×64 的 RGBA16Float 纹理，随后把结果合回最终目标。
最终目标为 1272×2860，桥接提交的 viewport 日志为 4452×10010；
64×64 通道的 viewport 保持 64×64。需要把原始 viewport、裁剪、
附件参数与每次绘制关联，再判断是重复缩放还是原有的点到像素映射。
未重建缓存或新建 worktree；复核所在分支为 `main`，可用空间约 76 GiB。

### 按住时的事务提交与采样对照

`ios-snapshot-backdrop-audit/`，SHA-256
`ec0ab1ed6558c0be50596378507626a4d9b8a5a1874d48ca58af50758170a60c`。
在原事件探针上加附件、原始 viewport、scissor 和三个 64×64 纹理的
读回。原始最终 viewport 为 1272×2860；轨道 scissor `(243,264,63,28)`
经过点到像素映射为 `(850,924,221,98)`。早期正常出帧也有相同
4452×10010 的桥接 viewport，不能仅凭该值归因。首轮输入早于有效帧，
不计结果。`aa start` 回执也可能早于 `pidof`；必须确认 PID 是数字，
并用该 PID 的 `presented=true` 第二帧作为进场条件。

等有效帧后，PID 19588 和冷启 PID 19682 均在 `event hold sample start`
之后卡住，未进入 CARenderer。后者 root TID 20927 的 `hiperf record -t
20927 -d 2 -f 100 -s fp -o /data/local/tmp/hm-hold-audit.data` 用
`hiperf dump -i <路径>` 展开；直接给文件名在该版本报参数错误。380 条
样本中 379 条经过 `RefreshEstablishedWindow+0x800`，匹配此次 ELF
调用点 `0x726f04` 与字符串 `flush`，即 `[CATransaction flush]`。
原始证据在 `stall-profile-dump.log`，设备临时采样文件已删除。

`ios-snapshot-backdrop-hold-no-flush/`，SHA-256
`4e6fb900764daf5194da3113011e727f53806c683f1e87f5ce5ec85dff5658e0`。
仅按住的 Mach 事件采样跳过显式 flush。PID 23489 中这次采样约
197ms，帧 5 于 `630209937212365ns` 呈现，比源端 Up 早 5.463 秒；
但无 `displacement_map_lph` 绘制。Up 后才有开启回调、原生形变 draw
以及三张 64×64 纹理读回。两张 BGRA 纹理均无红色像素，只能作为
**松手后**的对照，不能解释先前按住时的红色溢出。

下一步把事务提交与取样分开，追踪原生 flush 的阻塞栈与首次成功样本
之间的分叉；仅跳过 flush 会取到旧内容。两份候选、源码和日志均已
冻结，新增临时探针已撤，保留此前事件探针。通过 HDC `install -r`
恢复 `ios-snapshot-bitmap-publish`，SHA-256 校验和安装回执见后一
候选的 `restore-sha.log`、`restore-install.log`。未另建 worktree、
未重打缓存、未改 guest；两份签名 HSP 各约 32 MiB。

### 移出 Mach 回调仍卡在同一事务提交链

以 PID 19682 的 cache 基址 `0x60584f8000` 和 24A437 的首选基址
`0x180000000` 解析原始栈。QuartzCore 的 `Transaction::flush` 进入
`Transaction::commit`、`Context::commit_transaction` 和提交处理器；
其内可见 AnimationKit 的 `InProcessAnimationManager.startAdvancing`、
libdispatch 同步 barrier、Foundation `NSRunLoop.performBlock:`，
再到 CoreFoundation `_CFRunLoopPerformBlock` 的 pthread firstfit
互斥锁等待。未确定这把锁的持有者或阻塞原因。原始符号输出见
`ios-snapshot-backdrop-audit/stall-symbols-{writable,nested}.log`。
`ipsw dyld a2f` 的批量地址模式默认在只读 cache 旁写索引而失败；
指定 `-c <可写路径>` 后完成，保留小日志并删除约 1.5 GiB 的可重建索引。

`ios-snapshot-hold-observer/`，SHA-256
`ac8f34529e262392a0717a394f225d8a2a8fc56763916fc8f7283bc33f3ccbd1`。
保留 action 返回后的 Mach 唤醒，但 Mach 回调只处理输入；由下一次
`BeforeSources` 或 `BeforeWaiting` 消费原触点的采帧请求，仍执行
显式 flush。PID 27523 有效帧 2 后执行八秒静止长按。18:59:41.111
唤醒提交，10ms 后 `BeforeSources`（activity 4）进入采样；宿主在
18:59:46.250 收到 Up，但窗口中没有客体 Up 投递或新帧。root TID
27821 的两秒 `hiperf` 有 378 条样本，375 条经过
`RefreshEstablishedWindow+0x800`，并复现上面的提交与互斥锁栈。
因此 Mach port 回调不是这个 stall 的必要条件。继续查锁的持有者、
以及原生提交处理器的执行上下文，避免反复移动同步 flush。

已撤回观察器对照，保留原事件探针。已核验并重新安装
`ios-snapshot-bitmap-publish`，回执在观察器候选目录；已清理设备
临时截图和采样文件。未改 guest 或重打 cache，也未取得新包视觉通过。

### 真机确认 firstfit 等待被 ENOSYS 卡住

`ios-snapshot-hold-psynch-audit/`，SHA-256
`f18d48337362e81c3287ee78be5202f7d7adb7dfcc2022f220c34b766a090a54`。
原 Mach 事件探针上只加每线程至多 16 条的 301/302 结果日志。两轮
八秒长按在源 Up 前分别约 2.847、3.468 秒重现形变帧，哈希均为
`0x59d52510854bfe23`，没有 301/302。第三轮 PID 31635、root TID
32503 卡在补帧，对同一互斥地址 `0x61db4a4c10`、`mgen=0x102`、
`ugen=0` 连续返回 78（`ENOSYS`）。初始 owner `0x7ef9` 对应当轮
新建动态 pthread 的线程 ID（记录的宿主 TID 32508 属于承载线程）；
随后 owner 字段变为 0，等待仍重试，未观测到 302。原始证据在
`cold-3-after.log`。不能由 owner 字段变化推断发生了唤醒。

参考 Apple libpthread `42d026df5b07825070f60134b980a1ec2552dfee`
的 `kern/kern_synch.c` 和 `src/pthread_mutex.c`，目前候选为进程私有
firstfit 加入独立队列、单个唤醒、预发唤醒及阻塞期间 guest gate 让出。
共享与其他策略保留 `ENOSYS`；不宣称覆盖 XNU 所有代际和重初始化语义。
`cargo test --manifest-path runtime/Cargo.toml --lib psynch` 三项通过。
首版跨线程测试直接共享 `Process`，编译器拒绝其裸指针字段；最终测试
共享实际等待用到的同步状态和钩子，验证阻塞到唤醒的时序。

真机签名候选 `ios-snapshot-hold-psynch-firstfit/` SHA-256
`465ed6e39eda37df511a6f4f9a640da6b87eb427a123f0651dfce9f6cbb8e0f8`。
PID 34656 和 34987 各冷启到有效帧 2，再执行八秒静止长按。两轮补帧
分别用时约 2.544、2.059 秒，呈现分别早于源端 Up 2.458、3.048 秒，
松手后各一次开启回调。两次帧哈希仍为 `0x59d52510854bfe23`。
均未触发 301/302，不能验收竞争修复，也未取得按住视觉通过。
手机保留该包；此包冻结于补第三项主机测试及对应等待函数参数整理之前。
本轮复用 cache，未改 guest；继续用同类冷启验证真实 301/302 唤醒，
同时保留逐帧几何、普通长按及最终同包回归的完整验收门槛。

### 真机 firstfit 唤醒后恢复按住呈现

复用已安装的 `ios-snapshot-hold-psynch-firstfit`，不换包或重打缓存。
第三次冷启 PID 36629、root TID 37445，等第二张有效帧后执行八秒
静止长按。首次采样期间，动态线程 TID 37452（guest ID `0x9247`）
对互斥地址 `0x61da814c10` 的 302 返回 0；主线程对同地址、记录
owner `0x9247` 的 301 紧接着返回 `0x103`，两笔均由运行时处理。
日志在调用返回后记录，证明这次争用越过了原先反复返回 `ENOSYS`
的点；不以日志顺序区分直接唤醒与已预发的唤醒。

形变帧 5 于 `631876050929865ns` 实际呈现，早于源端 Up
`631879349023459ns` 约 3.298 秒；哈希仍为 `0x59d52510854bfe23`，
此前同哈希画面有红色及黑区溢出。松手后恰有一次开启回调。
证据见 `cold-3-after.log`。同 PID 接着用 `uitest uiInput longClick
920 973`，源 Down/Up 相差约 1.505 秒，有 Up 投递，但这次未见
新的按住唤醒、采样或状态回调；见 `warm-ordinary-after.log`。
争用路径本次真机通过，普通长按、切换过渡的画面及同包回归仍须验证。

### 普通长按的左右滑块与动作时限

上一轮开启后仍按 `(920,973)` 的输入命中 `UIView`，不能代表右侧
滑块手势。`warm-target.jpeg` 确认开启后的实际滑块位置；同一 PID
改按 `(1000,973)`，命中 `_UILiquidLensView`，约 1.503 秒后 Up
已投递，但无按住补帧或状态回调。见 firstfit 候选的
`warm-thumb-ordinary-after.log`。

新签名包 `ios-snapshot-hold-action-deadline/` SHA-256
`372c6e721a00855e0c595d0f66db6708ff4d335ae6543f3ae6739bb947782ee2`。
在原生动作前后记录阶段、是否同一触点、待送达输入；保持原动作和
输入优先级。PID 39706 冷启到第二张有效帧，`uitest uiInput longClick
920 973` 命中 `_UILiquidLensView`。
源 Down/Up 相差 1.498 秒。19:24:20.538 进入 began，22.432
返回（1.894 秒），同一触点且 Up 已等待；未发按住采样请求。Up
随后正常投递，并有一次开启回调。见 `after.log`。

同 PID 开启后按右侧 `(1000,973)`，命中同一 `_UILiquidLensView`，
源接触约 1.505 秒；有 Down/Up，没有新的动作入口记录、按住采样或
状态回调。见 `warm-after.log`。下一步分别查首次动作冷路径和开启
后识别器是否重置，不能延迟 Up 来满足普通长按的呈现时限。设备保留
此候选；仅重建小 HSP，未重打 cache 或换 guest，未通过视觉或同包回归。

### 热态长按定时器已设定但未投递

动作候选 PID 39706 的 `recognizer.log` 和 `warm-five-after.log`
显示，同一个 `UILongPressGestureRecognizer` 在后两次 Down 前回到
`Possible`、零触点；Down 后有一个触点和事件。把开启后右侧接触延长
到 5.044 秒，Up 前仍为 `Possible`。识别器既已重置也已接收输入。

`ios-snapshot-hold-timer-audit/` SHA-256
`a22d9448ea02a80aeed01843909f26d46015fdfb512d6e5e075fc4396b7ee1bc`。
只读 UIKit `_enoughTimeElapsed` 延时动作的 `m_timer`、有效位和
`fireDate.timeIntervalSinceNow`；未改 timer 或投递顺序。PID 42848
冷启后左侧普通长按，Down 投递完成时 timer 有效且已逾期约 44ms；
随后触发原生 began，动作耗时 1.820 秒，Up 待投递，松手后开启。
同 PID 右侧五秒长按，Down 后创建了不同的有效 timer（约逾期
46ms），到 Up 前同一 timer 仍有效，已逾期 3.490 秒，无 began。
原始记录见 `cold-after.log` 和 `warm-after.log`。续查定时器注册
的 RunLoop mode、实际等待的 mode 和内核唤醒；仅凭 fireDate
尚不能区分 mode 不匹配与同 mode 的唤醒缺失。保留诊断包并复用现有
cache，普通长按及完整验收仍未通过。

### 冷热长按定时器均注册在当前 mode

`ios-snapshot-hold-mode-audit/` SHA-256
`268f9e750822cbb637f1f0396d12e1e2123b12d0c5699dc7b1b75f4671e4199b`。
探针用 `CFRunLoopCopyCurrentMode`、`CFRunLoopCopyAllModes` 和
`CFRunLoopContainsTimer` 读取注册关系，不修改 timer 或 RunLoop。
PID 45076 第二张有效帧后左侧普通长按，随后等开启回调，再在右侧
`(1000,973)` 用五秒静止长按。冷、热 Down 后均在当前
`kCFRunLoopDefaultMode` 和非当前 `UITrackingRunLoopMode` 找到该
次的有效定时器。冷态触发 began；热态 Up 前两个 mode 中仍有同一个
有效定时器，已逾期 3.687 秒，未触发 began。见 `warm-after.log`。

`scene-after.log` 显示热态 Down/Up 之间有实际呈现（帧 6），累计
Mach 计时器投递从 3 到 4；该计数不是目标定时器的身份，不能据此
认定它已经唤醒。当前证据排除所测时点的 mode 注册不匹配；下一步
比较冷、热 arm/cancel 的端口和单调时钟截止时间、port set 实际接收
和 CFRunLoop 消费。记录需可区分主线程和 worker。手机保留此候选，
未重打 cache，未通过按住视觉或完整验收。

### 热态触点期间未观测到主线程重设 Mach 定时器

`ios-snapshot-hold-mach-timer/` SHA-256
`0b9d5b34e4ab5f544f9c8ac8b1a1125c146fe4c6035b009cb30e2bf51327d6c4`。
原候选加主线程触点窗口内的 Mach timer trap 和标量、向量接收审计，
不改等待。PID 47898、TID 48162。冷态第一次按下成功 arm `0x2103`
和 `0x1c03`，截止 `633161914942747ns`；主线程从 set `0x1a03`
收到 `0x1c03` 的 48 字节 timer 消息，而后 UIKit 进入 began。
同 PID 右侧五秒长按，Foundation timer 仍有效，Up 前逾期 4.258 秒；
触点窗口未记到主线程 timer arm，反复从 `0xd03` 收到
`MACH_RCV_TIMED_OUT`。证据见 `warm-after.log`。探针不覆盖按下前或
worker 的 arm，不能据此断言没有既存截止时间。`0xd03` 在冷态也有
超时，单独出现不能解释热态失败。

仍在相同 PID 再按五秒，在接触期间用 `hiperf record -t 48162 -d 2
-f 100 -s fp` 采样，375 条、零丢失；又复现 `0xd03` 超时而没有
began。326 条栈含 UIKit `updateFlex` 返回点，354 条含
`_schedulerStepScheduledMainSectionContinue`，373 条含 CoreFoundation
Source0 回调边界。这说明主线程大量时间在 UIKit 更新路径内；采样
尚不能把某个 `0xd03` 超时绑定到 `updateFlex`。下一步比较触点前后的
主线程 arm/cancel、CF 的下一次到期时间，以及 UIKit 更新返回到
CF timer 消费的顺序。保留 `warm-profile-{dump,symbols,after}.log`；
已删除设备临时采样和 Mac 可重建符号索引。设备保留候选，未重打
cache、未换 guest，完整验收仍未通过。

### 热态最早到期项对上按下前的 Mach 截止时间

`ios-snapshot-hold-next-deadline/` SHA-256
`59492f18e98c314f536bc94cc44b1601042c7eba05a083ce8b88e5be48d26e3c`。
从首次呈现后便记录主线程 Mach timer 操作；在现有触点诊断中读取
`CFRunLoopGetNextTimerFireDate`。不改等待或定时器。PID 51085、
TID 51261 冷启后首次普通长按仍能进入原生动作，但返回时 Up 已排队。

首次开启后、右侧第二次按下前，`0x2103` 与 `0x1c03` 均成功设置
截止 `633596744013720ns`。第二次 Down 处理完成后，Default mode
报告最早项已逾期 1.687 秒，新长按 timer 仅逾期约 0.140 秒；到
Up 前两者分别逾期约 5.450、3.904 秒。以各触点日志附近的
`dispatchNs` 加 `nextDelta` 估算，最早项约为 `633596740ms`
（单调时钟），两次都与先前 Mach 截止时间相差约 4ms，误差含
取样间隔。主线程在热态触点窗口无新 arm，仍反复从 `0xd03` 超时。

证据在 `warm-after.log`。热态已存在更早的到期项，解释了为什么
不能单凭没有新 arm 就判定新定时器注册失败。当前还未观测到旧项在
第二次 Down 前是否已出队；下一步把成功接收的定时器端口也纳入触点
前窗口，区分旧消息未送达和已送达但 CF 未推进。手机保留该包；仅重建
小 HSP，未换 guest 或重打 cache，完整验收未通过。

### 热态计时器出队来自另一条线程

`ios-snapshot-hold-dequeue-audit/` SHA-256
`309b9f5e3c2d9c3d5a85bdbdfa3873a61efff595aaf7aef9dedbbf19e3da71bb`。
首次呈现后，在有投递计数变化的成功 `mach_msg2` receive-only 调用
记录消息头，即使当时没有触点；不改等待或投递。PID 53656、主线程
TID 53850 的冷态长按从 set `0x1a03` 收到 `0x1c03` 的定时器消息，
随后原生动作进入 began。首次开启后主线程又成功设置 `0x1c03` 和
`0x2103`，最后一次截止 `633873505601574ns`。

到第二次五秒长按松手为止，未观测到这两个端口的成功 receive-only
出队。记录中的两条 48 字节定时器消息均由 worker TID 53873 从
set `0x4a03` 接收，实际端口 `0x5003`；它们不代表主线程长按推进。
第二次按下后 Default mode 的最早项仍逾期 1.850 秒，Up 前逾期
5.414 秒；新长按定时器仍有效且逾期 3.710 秒，无 began。热态主线程
触点期间的接收日志再次只见 `0xd03` 超时，没有回到 `0x1a03`。

证据见 `warm-after.log`。接收探针未覆盖其他 Mach ABI 或发送与接收
合并调用，因此结论限于所观测的接收路径。下一步在同一时序核对主
RunLoop 的等待边界及其 port set 成员和旧截止状态，区分主线程未回到
接收点与成员或截止状态丢失。设备保留候选，未修改 guest 或重打 cache；
按住视觉和完整同包验收未通过。

### 热态主线程等待期间旧截止时间仍在原端口集

固定编号探针 `ios-snapshot-hold-pending-audit/`（SHA-256
`9fa79b4e789a9767f9eb07b002d2a7935c2fa0fbcdf4b0f92b00a60ae4ed195b`）
冷启 PID 56108 实际 set 和 timer 为 `0x1c03`、`0x1e03`，与前次不同；
固定编号得到的零值无效，不能据此判断截止丢失。

`ios-snapshot-hold-dynamic-pending/`（SHA-256
`8c6b64df1728def938c18d6a58b7a7516ad00a65a2c1c7dc4ed15626b98bf7ea`）
从同进程首次按住时收到的 48 字节定时器消息识别 set 和 timer，再只读
查询原 set 的成员和已设截止。PID 57758、TID 57977 的实际端口为
`0x1a03`、`0x1c03`。首次开启后又设置截止 `634307413817926ns`；
第二次五秒按住中，主线程五次从 `0xd03` 超时，每次查询旧 timer 都
仍属于 `0x1a03`，截止值不变；在 `0xd03` 查不到该定时器截止。
Default mode 最早项在 Up 前已逾期约 9.531 秒。见 `warm-after.log`。

本次排除旧定时器截止丢失及其脱离原端口集。下一步采 `0xd03` 超时
的调用栈，确认何处反复等待，以及何时才能回到 Default mode 的接收。
两次均只重建小 HSP，未换 guest 或重打 cache；设备保留后一个包。
普通长按视觉和完整同包验收仍未通过。

### 热态超时绑定到 sendEvent 内的日志配置刷新

`ios-snapshot-hold-wait-stack/` SHA-256
`2f331558b96feb6544ece5caba972097872db74a11d9da286683571452c3fb2a`。
仅对旧截止仍有效的跨端口超时取前三条客体栈。PID 60410、TID 60727
的 `0xd03` 超时发生于 `ObserveUpdatePhase<2>` → `DispatchPendingTouches`
→ `[UIApplication sendEvent:]` → `_os_log_type_enabled` →
`_os_trace_prefs_and_mode_refresh_slow` → Mach receive。客体解析见
`wait-symbols.log`，宿主按该构建的 ELF 解析；可重建符号索引已移除。
该栈证明这些超时的调用来源，但不证明日志刷新是全部热态延迟。

`ios-snapshot-hold-scene-down/` SHA-256
`74d856446b74a909c51652e96b046840a10f6a9bdd00b039d2ca9ab7690141be`。
对照仅在 scene 事件源就绪时，把 `afterUpdateComplete` 内新的 Down
留给 scene 事件源，保留进行中触点的投递。PID 62389 首次普通长按
仍回调；第二次五秒输入宿主记录了 Down 与 Up，期间 UIKit 更新继续，
但两次都未进入客体触摸投递，见 `warm-after.log`。已撤回这项调度
改动并校验恢复前一个包，见 `restore-sha.log` 和 `restore-install.log`。
下一步核对日志配置服务的请求与回复，以及更新期间 scene 源的调度；
不能把新 Down 移出更新回调作为已通过的修复。未换 guest 或重打 cache，
完整验收未通过。

### 区分日志轮询与 UIKit 更新期间的 RunLoop 饥饿

对 24A437 `__os_trace_prefs_and_mode_refresh_slow`（`0x18e89c1e0`）
用 `ipsw dyld disass --quiet` 核实：该函数从单调时间设置约一秒的
下次轮询门槛，接收位置 `0x18e89c294` 的 options 为 `0x04000102`，
timeout 参数为 0。`0xd03` 每秒一次是非阻塞探测频率，不能据此推断
主线程在日志配置服务里阻塞一秒。未改日志服务或 Mach 超时语义。

`ios-snapshot-hold-loop-activities/` SHA-256
`beed3b49ba7ca10ac4531358bca4da07677583e6a1f9f09006f8c9a1baf26027`。
在现有观察器加入 `BeforeTimers` 和 `AfterWaiting`，同时记录已有的
`BeforeSources` 与 `BeforeWaiting`。PID 1165、TID 1536 冷启到有效
帧 2 后，左侧普通长按记录到 BeforeTimers/BeforeSources/BeforeWaiting，
随后进入原生 began；动作返回时 Up 已积压，松手后开启。

同 PID 开启后右侧五秒长按，Down `20:13:56.346`、Up `20:14:00.775`
均投递。期间 UIKit 三段更新回调的计数经过 16、32、64，但四类
RunLoop 观察点无记录；其冷态计数低于采样限额，不是抽样漏掉第一笔。
Default mode 最早项到 Up 前逾期 5.888 秒，识别器仍为 Possible。
见 `warm-after.log`。下一步查 UpdateCycle 维持 Source0 更新的条件，
验证它能让主 RunLoop 按时服务 timer，同时保住后续触摸和呈现。
设备保留诊断包，仅重建小 HSP；普通长按及完整同包验收仍未通过。

### 隔离投递让热态识别器进入 Began，动作仍晚于松手

`ios-snapshot-hold-overdue-mode/` SHA-256
`90964eea6df47d25b49db5fa90bed1c107a5a2a191c668b524a900da5743dd1f`。
同一进程首次普通长按开启，再右侧 `(1000,973)` 按住五秒。仅在
UIKit 更新完成、原触点仍在且无待投递输入时，把已到期的原生 timer
加入隔离 mode，一次运行请求 1ms，然后移除。不改 UIKit 手势阈值。
PID 4204 于 20:19:12.016 进入，约 7ms 后识别器已为 Began；原生
长按动作直到 Up 投递后才进入，松手后有一次关闭回调。

`ios-snapshot-hold-overdue-action/` SHA-256
`4bc3e26cbe953f5964933e1e35436a834e8f24e8c3dea2d36513febfcb0a7dcd`。
同样运行定时器，再对仍按住且无待处理输入的 Began 调用既有手势环境
更新入口。PID 6101 再现约 7ms 进入 Began；源 Up 为
`635608419406115ns`，Up 投递后才进入原生 began 动作。两包都在
按住时呈现帧 6，但哈希都是 `0xc4c2b7e30712256f`，缺少原生按压动作
已在该帧生效的证据，不能将形变 draw 计为按住玻璃通过。

两组完整日志见各自 `warm-after.log`。本次确认能单独恢复定时器到
识别器的状态转换；下一步查 UIKit 待派发动作如何从 UpdateCycle
返回到正常手势派发。临时代码已撤，三个源码文件与实验前冻结副本
一致，手机已校验并恢复 `ios-snapshot-hold-loop-activities`，回执见
后一候选的 `restore-install.log`。未更换 guest 或重打 cache；完整验收未通过。

### 原生派发入口对照未证实实际调用

在 24A437 的 UIKitCore 符号中核对 `_sendActions`（`0x184e41e9c`）
和 `__UIGestureEnvironmentUpdate`（`0x18565ea70`）为不同入口，
小范围反汇编保存在 `ios-snapshot-hold-overdue-action/`。`_sendActions`
有状态分支，最终可调用 `__UIGestureRecognizerSendActions`。

`ios-snapshot-hold-send-actions/` SHA-256
`3e67b4f399ddd9cd59d96310dc66e3231249f16342fa41299bd1e8337ffef330`。
用原生 `_sendActions` 的动态查找替换上一对照的手势环境更新。PID
9692、TID 9928 第二次右侧五秒按住时，原生定时器约 8ms 推进到
Began，但无 `sendActions enter`，不能判定 lookup 未命中还是输入
守卫跳过，也不能据此否定该入口。源 Up `635988640217990ns` 投递后
才进入 began 动作，随后收到一次关闭回调。下次若复测，须分别记录
方法解析结果和输入守卫，确认确实调用后再比较是否重复派发。
临时源码已撤，手机校验恢复 `ios-snapshot-hold-loop-activities`；
证据见 `warm-after.log` 和 `restore-install.log`，完整验收未通过。

### 原生派发对照提前呈现，但留下重复动作

`ios-snapshot-hold-send-guard/` SHA-256
`889578324bec782bcf0e51c78e1e73d255d6b73aebfcc5238522e81cb5de652a`。
PID 12699 第二次右侧五秒长按，隔离 timer 返回后记录 `state=1`
`resolved=0 pending=0`。跳过调用是动态方法查找未命中，非输入守卫。

`ios-snapshot-hold-send-entry/` SHA-256
`3753e35910d770621eef0a3ada01d02237b96fa562e779831bac6bcfb1036242`。
仅对精确的 `UILongPressGestureRecognizer` 类在 PAC stripped 模式下
核对已审计的 24A437 函数入口四条指令，再调用原生 `_sendActions`。
PID 14592 热态五秒长按，20:36:07.510 进入 Began 动作，耗时约
1.136 秒。形变几何扩至 `(267,266)–(325,304)`，第 6 帧实际呈现于
`636489071129084ns`，比源 Up `636489141524865ns` 早约 70.4ms，
哈希 `0x100d46b09214c2fa`。未采到该帧截图，不能通过玻璃外观验收。
Up 投递后 UIKit 再次派发 Began，随后派发 Ended 并收到一次关闭回调；
一次状态回调并不代表没有重复动作。见 `warm-after.log`。

该对照证明热态按住时可以触发并呈现原生形变，但没有消费 UIKit
原有的待派发动作，不能作为修复。已撤回临时改动，手机校验并恢复
`ios-snapshot-hold-loop-activities`，见后一候选的 `restore-install.log`。
仅重建小 HSP，未重打 cache 或更换 guest。普通长按和完整同包验收未通过。

### 区分提前派发与手势图的正常派发

`ios-snapshot-hold-action-stack/` SHA-256
`93c4bf0f3fca699a508e68d68658a1aaaf04cb7c9837ac217343f08146f572dc`。
在提前派发对照上，只在 Began 入口读取客体调用栈。PID 18516、
TID 18772 热态右侧五秒长按，`warm-after.log` 样本 2 来自提前
调用，样本 3 来自 Up 之后的正常派发。两者都经过
`__UIGestureRecognizerSendActions`、`__UIGestureRecognizerSendTargetActions`
和 `-[UIGestureRecognizerTarget _sendActionWithGestureRecognizer:]`。
样本 3 的上游另有 `UIApplication/ UIWindow sendEvent:`、
`UIGestureEnvironment _updateForEvent:window:`、Gestures 的
`updateWithNodes:reason:updateHandler:`、`gestureNode:didUpdatePhase:`
和 `_updateGestureForActiveEvents`。已符号化至 `action-symbols.log`。

复测的形变帧 6 实际呈现于 `636990465405646ns`，比源端 Up
`636990392969709ns` 晚约 72.4ms；与上轮提前约 70.4ms 的结果分处
截止线两侧，不能视为稳定按住呈现。Up 后仍有重复 Began 和一次关闭
回调。下一步沿手势图的阶段更新追踪原生唤醒，避免补调用目标方法。
已撤回临时代码、删除可重建符号索引，并校验恢复
`ios-snapshot-hold-loop-activities`，见 `restore-install.log`。
未换 guest 或重打 cache，普通长按和同包完整验收未通过。

### Began 后 UIKit 环境未报告待更新手势

`ios-snapshot-hold-graph-needs/` SHA-256
`311ee8688ca208f5210bb323ce2276260e9e567c1429733af9eb9efe7c41a5e5`。
PID 23402 在隔离 mode 投递热态长按 timer 后进入 Began，但环境的
`_hasGesturesNeedingUpdate` 动态查找未命中，三次读数均为哨兵 `-1`。

`ios-snapshot-hold-graph-entry/` SHA-256
`a09cf3ada1bd2df07f1d4ffde90fec0c099729b38be3bd893130553621aca811`。
仅在匹配的环境类与 PAC 模式下核验 24A437 查询入口指令，再调用
原生只读查询。PID 25426、TID 25637 首次普通长按后，在右侧静止
按住五秒。隔离 timer 约 6ms 返回，识别器为 Began；同一环境在
timer 前、后和调用环境更新后都返回 `0`。原生 Began 动作仍到
Up 投递后才执行，随后收到一次关闭回调。见两包 `warm-after.log`。

这解释了为什么简单调用环境更新没有消费该动作，但查询只反映
UIKit 环境所见，不能推断 Gestures 图中没有待办。续查节点调度
与 `setGestureNeedsUpdate:` 的关系。临时探针已撤，手机校验恢复
`ios-snapshot-hold-loop-activities`，见后一包的 `restore-install.log`。
未修改 guest 或重打 cache；完整验收仍未通过。

### 手势图显式标记对照（另一会话补充记录）

`ios-snapshot-hold-graph-mark/` 与 `ios-snapshot-hold-graph-mark-abi/`
（HSP 见各自 manifest；abi 版本对 mark 入口补 ABI 校验）在隔离 mode
timer 进入 Began 后调用 `setGestureNeedsUpdate:` 显式标记识别器：

- PID 31907、TID 32085，21:08:50.460 逾期 timer 进入，return=3
  state=1（Began）。
- `overdue graph mark resolved=1 needs=0`：标记调用解析成功，但
  `_hasGesturesNeedingUpdate` before=0、after=0、updated=0。
- 原生 Began 动作仍在 Up 投递后（21:08:54.620 phase=3 → 54.671
  hold action enter phase=1）才执行；valueChanged(false) 正常到达。

结论：显式标记手势图不改变环境对待更新的判断——待派发动作只由
事件驱动路径（Up → `_updateForEvent:` → gestureNode didUpdatePhase）
消费。该路径已关闭；持有期间提前派发只剩两条已验证可行但有副作用的
方案（原生 `_sendActions` 提前呈现约 70ms 但留重复动作；firstfit
唤醒候选在诊断长按已实现 Up 前呈现）。

临时探针已撤（worktree.patch 冻结在两目录）；手机按 restore 日志
恢复基线 HSP。未换 guest、未重打 cache；完整验收未通过。
