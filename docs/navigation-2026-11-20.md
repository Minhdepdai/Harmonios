# 2026-11-20 Navigation交互诊断

用户指出Push detail无反应；保留安装器/首帧验收，不能外推导航交互通过。
先读development-state与installer-2026-11-20，确认main、13GiB空间。
原host PID28135仍存在，先debug collect原会话，不冷启动。

## 原会话证据

源fixture使用NavigationStack/NavigationLink，成功条件为真实
navigationArrived回调、Detail reached内容与绿色页面，不直接调用push
或改SwiftUI绑定来凑通过。guest原始.app/IPA未重编，UUID不变。

before收据：root running、原有效帧41、scene callbacks40。手机实际
覆盖控制中心，第一次自动点击发生在系统面板上，不得计入App的失败
或成功。已保存before/after-tap截图和命令输出，未操作网络/系统开关。
普通Back收起面板、同一CLI run回前台（不重启），foreground.jpeg确认
实际Push detail页面后再点(575,975)。该点映射为guest(164.286,278.571)，
与fixture自报primary(164,278)/rect[24,168,280,220]吻合。

valid-tap内的真实Down/Up分别00:41:12.150和.367进入Navigation hosting
view，没有Touch event dispatch caught、没有未知MIG或root退出。
单独读取HarmoniosProbe标签后，原fixture事件只有launch/view/geometry/
onAppear/target/canvasDraw，尚无navigationArrived。最初CLI runtime.log
不含HarmoniosProbe标签，不能仅据那个文件中搜不到回调就下结论；本轮
probe-only.log已补正确原始证据。旧普通CLI debug仅声明首帧，不声明
页面交互通过，原false/系统面板试验目录保持原样。

## 有界诊断候选

native scene_render.cpp临时加每root线程前8个touch的before/after
recognizer state、touch数、enabled，以及applicationState/sceneState；
只读，不调用recognizer action、不改guest变量、不写固定ivar新值。
本轮不把诊断负担下的耗时当生产性能；用它确定实际停止层，再撤掉。
小包gesture-audit-build/构建成功6.659秒，SHA
8e95a9042f13b32755e2d553712899fabbc3ac81a7dcc981ce1f04e8aafbd3b7。
完整source manifest/patch保留，仍含旧未提交runtime候选，非干净发布版。

诊断已准备好才有意替换旧会话：使用Rust CLI setup runtime --force
成功，不重包cache；随后debug默认冷启动进行中，不因观察超时自动
重启。实际setup包签名可能不同于前一独立build，后续需保存真实HSP
hash。不会改原guest的NavigationLink或手动push来掩盖运行时缺口。
全部证据artifacts/navigation-20261120/；完整goal继续active。


## 手势与生命周期读数（尚未修好）

gesture-audit候选PID34031真实出帧，点击(575,975)的Down/Up均派发。
原生读数applicationState=2(background)，windowScene activationState=0。
view祖先仅观测到UIKitHoverGestureRecognizer和两Nav边缘Pan，全部
numberOfTouches0/state0；这说明可见识别器未进入识别，不能仅凭公开
recognizers列表断言SwiftUI所有内部事件路径均未收到事件。
正确Probe标签仍只有九个初始化事件，无navigationArrived。

随后lifecycle-methods只读候选构建成功6.866秒，SHA
 d6e78018ebb7e64f66a34c3c3488b8e3b7b94a743edbfdc67a5081842c9e0284。
setup runtime成功；默认debug原handle持续观察到首帧，PID36441，
没有为启动超过通常时长而重启。首触摸时复用既有DumpGuestConnectionClass
读取UIApplication真实方法：_setApplicationState:、
_sendDidBecomeActiveCallbacks、_sendDidEnterBackgroundCallbacks均不存在；
_sendWillEnterForegroundCallbacks存在，encoding v16@0:8，cache+0x49f8c60。
不存在的setter从未调用，不猜写ivar。原文application-methods.log。

使用现有Rust cache-disassemble读取同源cache的0x1849f8c60/768B，
只产生小slice/汇编，确认其有真实delegate/notification/flags工作，
不是可以假定无副作用的getter；没有复制整cache或下载固件。
will-enter-foreground/保留原始disassembly。部分rg命令使用了不存在的
shell glob而报zsh no matches found；随后改为查真实目录/--glob，不能
把这些报错当源码不存在的证据。

当前foreground-callback是明确的干预对照：仅首触摸且appState2时调用
已核对ABI的真实_sendWillEnterForegroundCallbacks，记录实际返回后的
applicationState，再正常sendEvent。不是最终“在点击时进入前台”的
架构，也不是手动push或改NavigationLink状态；如有收益，必须迁移到
真实前后台会话事件并去诊断后复验。小包SHA
7e55185f8f1456fc04c41cab4636b95841ea16b34897503336d1dccd7f49c7d7，
setup/debug进行中。若仍失败，不能把applicationState差异当已证实根因。
所有候选只替换小runtime，通过Rust CLI部署，原guest输入未重编。


## 排除单个foreground callback，定位更早HID构造错误

foreground-callback PID42754首帧通过，但两次有效点仍无
navigationArrived，回调后applicationState依旧2。该干预及全部gesture
临时日志已从scene_render.cpp撤回，保存源码到foreground-callback-
scene_render.cpp，不把未奏效的调用留在正式输入路径。当前设备替换
计划有新候选才执行，不因为timeout自动重启。

复用本机ipsw 3.1.739的dyld macho --objc/--symbols读取既有只读完整
24A437 cache（/Volumes/Rave24A437.D28SystemCryptex/System/Library/Caches/
com.apple.dyld/dyld_shared_cache_arm64e），没有解包/复制整cache。
UIKitCore ObjC与symbols输出、BackBoardServices/BackBoardHIDEventFoundation
元数据固定在本轮目录；现有Rust小范围反汇编继续使用同源cache。
ipsw disass按符号默认试图生成21051993条全局符号a2s缓存，因只读
volume退出1；日志ipsw-application-state.stderr。没有改挂载为可写，
没有用写出巨大cache绕过；用已获symbol地址配合Rust读256B小slice完成。
先前artifacts/ios27-system/cache路径实际上缺失，Rust工具自动走HSP
fallback；这次显式使用完整挂载路径，不误称原路径文件存在。

源码与真实binary定位了更早的失败链：
- 首个stage6/25 fault的函数为BKHIDEventDeliveryManager.init，preferred
  0x22abff624。原native启动代码两处都用[[... alloc] init]；该方法的
  本机实现会记录错误后brk0，无正常返回路径。正确构造入口是
  initWithObserverService:，不是跳过断言。
- 后续BKSHIDEventDeliveryManager._initWithConnectionFactory:forTesting:
  在0x18a1030d8失败，再到makeKeyWindow时，sharedInstance的dispatch
  lock报告“BUG IN CLIENT OF LIBDISPATCH: trying to lock recursively”。
  原sceneWillConnect没有完整返回；fixture未记录windowMadeKeyAndVisible。
  这比“应用state2所以强行改0”更具体，应先修最初的HID构造和服务链。
- UIApplication.applicationState实际转发到_UISceneLifecycleMultiplexer，
  单发willEnterForeground并不会将它变active，已保存getter/stub/metadata。

## designated initializer候选（待设备结果）

新增CreateAppleHidDeliveryManager复用Apple实际ObserverServer→
ObserverService(initWithServer:)→Manager(initWithObserverService:)链，
不传nil observer/domain server凑对象。ObserverServer已有真实domain
service server。增加deliveryObserverServiceForAuditToken: provider，
selector由现有cache-selector解码其实际调用stub0x23002ba10确认。
复用现有guest audit PID校验与原manager provider/rule authority；外部
client不能取得此guest的service。provider被Apple弱引用，必须由guest
owner持有，observer server/manager也按guest留存，而非全局共享指针。
没有新增Navigation专用动作、没有直接push/改binding。

scene.cpp两处旧default init改为该helper。helper先复用已创建manager
防重复构造；回收/失败中途构造对象的完整生命周期仍需后续核验，不能
称资源回收完成。编译8.353秒成功，小HSP SHA
badd28049619e118b71d040c39e910a572816aea264eb1f9d3309c151b107d5d，
manifest固定源码，CLI setup/runtime与debug正在执行。新guest仍原IPA。

另修CLI采集遗漏：DEBUG_LOG_TAGS原有10项未包含HarmoniosProbe，改用
该标签替换已另外单独采集的HarmoniosReport，仍满足hilog最多10tag；
apps针对性单元测试通过、CLI已重建。此修正只改善证据，不当作导航修复。

## ManualSession域与真实客户端连接（续接）

designated-init PID49063不再执行不可用init，但BoardServices报告找不到
BKSHIDServices域。使用既有ipsw macho dump从只读挂载backboardd的
__TEXT.__info_plist读取服务域声明，原件只保留artifact，不提交固件。
第一次动态域声明固定MachName，PID53678实际断言dynamic domains may
not specify a mach name；撤去后PID56232实际断言Start必须ManualSession。
两次失败原样保留hid-domain-*、hid-dynamic-domain-*，不当成功。

最新声明只包含两项本地HID服务，Start ManualSession，调用真实
registerDynamicDomainsFromPlist与activateManualDomain并按owner持有。
hid-manual-session-build SHA
072c1c7c968bb06faee262511e0ca1f2b434c5e88da746b8ef146849c6258b92；
Rust setup成功，原debug session80604完成首帧，PID58923。
日志确认registration/domain、provider/observerServer/observer/manager
都非nil，早期init故障消失。但是UIKit BKSHID客户端connection仍nil，
其sharedInstance故障后，makeKeyWindow仍遭dispatch递归锁断言，
没有windowMadeKeyAndVisible/navigationArrived，不能算导航修复。

现有Rust cache-disassemble读取BKSHIDServiceConnectionFactory：它用
endpointForMachName:service:instance:请求固定backboard Mach名；动态
ManualSession没有该固定名。准备一项有界transport对照：只把该Mach名
下的两个已实现服务解析为Apple实际本地listener.endpoint，其余请求
转原实现；保留原Apple factory/initWithEndpoint:options:/编码与处理。
不构造假endpoint、不直接push、不改guest绑定。新增对象仍guest owner
持有。hid-local-endpoint-build编译进行中，尚无设备通过证据。
空间11GiB，唯一target，8GiB保护；没有整cache复制或大包重建。

## 本地endpoint连通，暴露Machport交付协议缺口

hid-local-endpoint SHA38f70b993f78fcadaaa4c5ad3207832c855763797d1e5b8af6aebb2eb3305b42，
Rust setup成功；PID61773实际listener.endpoint非nil，Apple
BKSHIDEventDeliveryManager.sharedInstance首次正常返回0x61da998640。
但willConnect期间worker65536 SIGTRAP退出，首帧未生成，原100秒debug
超时保留，不反复重启。root running=true不代表worker健康；本轮没有
导航成功证据。所有原文hid-local-endpoint-*；全tag日志较大但有限。

正确换算workerPC=0x60872033fc，cache=0x60586d8000：preferred
0x1aeb2b3fc，libdispatch BRK1。首次手算误写1aeb8b3fc，得到无关
AuthenticationServices反汇编，随后用整数运算纠正；两份输出保留，
不可沿用错误模块。真正字符串：BUG IN LIBDISPATCH: Unexpected error
from mach recv。原worker的65537后续拒绝trap是stopping的后果。

优先复用Apple OSS核对协议，下载小源码到artifact而非解包固件：
https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/ipc/ipc_pset.c
的filt_machportprocess、bsd/sys/event.h，及
https://github.com/apple-oss-distributions/libdispatch/blob/main/src/event/event_kevent.c
的_dispatch_kevent_has_machmsg_rcv_error/_dispatch_kevent_mach_msg_drain。
fflags注册时是MACH_RCV_*选项，交付时必须为真实mach_msg返回码；
原实现直接复用选项，确定会被libdispatch当非法结果。零输出缓冲区须
返回TOO_LARGE、实际大小和（LARGE_IDENTITY时）实际接收端口，消息留
队列供userspace分配后receive；不能将fflags清零伪造接收成功。

现新增本地FIFO接收实现，按真实容量复制消息、trailer及aux；不足/
copyout失败保留队列，成功才移除。没有输出data-area时零长返回真实
TOO_LARGE，不伪造消息内容。端口集合readiness返回实际member。
新增端到端测试顺序覆盖零容量→错误地址→有效copyout，保消息ID/port。
首轮24项kevent测试23过1失败：并发receive先消费消息后，旧测试仍
要求交付过期readiness；对照XNU timed-out分支应不交付，已修断言并
保留gate平衡检查。全runtime测试260pass/2原有ignored。
hid-mach-receive-build session16447正在构建，还没有设备结果。

## Mach接收候选设备复验与UIKit工厂对照

hid-mach-receive-build SHA6f10134718737e93a4d79f73286616ab2b87d7a7d884ee4b584cdb986897c279，
Rust setup成功，PID65056。真实manager singleton返回；原BRK1接收故障
未再出现，fixture首次windowMadeKeyAndVisible(sequence3)，willConnect
完整返回，_finishSceneConnection done、Requested UIKit session activation。
首帧与连续第二帧真实呈现，Rust debug正常结束。初次截图仍launch overlay，
随后ready截图已确认Push detail页面，才执行575/975短点与longClick。
Down/Up均送达hosting view，但两者仍无navigationArrived，不算导航通过。

另有dynamic worker slot0于01:41:04 SIGSEGV，libdispatch preferred
0x1aeb069c4（base60591b8000）；相同slot0故障在旧PID58923也存在。
不能把它误当新HID接收故障或无证据认定为点击根因，原诊断/frames保留。

下一项只对照scene构造顺序：现有代码优先手动initWithSession，只有nil
才走UIKit _sceneForFBSScene:create:withSession:connectionOptions:。
以现有真实UIKit工厂优先，让框架执行自己的scene关联/注册；返回nil才
保留原init fallback，并只读记录connectedScenes/applicationState/
activationState。未直接写activation或state/binding，无手动push。
uikit-factory-build session99386正在构建，设备结果尚未取得。

## 原生Machport对照与无效scene setter

编译并运行小型Mac原生kevent64对照（machport-native-reference.c/.log）：
同样24字节消息，audit trailer，零长结果10004004/size24/实际port且仍
queued；错误地址结果10004008/size0且消息已消费；有效地址结果0/
size76，id93/localport正确。此前候选保留copyout失败消息与原生不符，
已改为INVALID_DATA时消费；测试同步校准并重跑完整runtime260pass/2ignored。
零长仍保留，不能把两种失败混为一谈；旧候选哈希不改写为新源码。
编译仅两条mach_port_destroy deprecated警告，实际exit0，未下载固件。

uikit-factory PID3411首帧通过，connectedScenes=1，appState2，sceneState=-1。
正常工厂还实际连接了observer endpoint，但有效短点仍无navigationArrived。
无设备成功证据，原试验不当最终修复。小候选包/原始记录保存。

进一步用ipsw读取同源FrontBoardServices metadata/symbols与小段函数，
发现旧scene.cpp的_applySettings:/applySettings:/setSettings:在FBSScene
均不存在，故构造的generic settings从未应用。实际updateSettings:接受
block，ABI由反汇编确认：回调(block,mutableSettings,transition)，随后
由FBSScene自己的updater更新。这个入口支持既有FBSPseudoSceneUpdater。

host-scene-settings候选改用此真实block，不再盲试不存在selector。由
owner surface.visible提供foreground/occluded，前台清deactivationReasons，
复用原几何/方向，并回读settings.isForeground；UIKit原工厂仍优先。
这是宿主向guest提供真实前台状态，非改UIApplication ivar/SwiftUI binding。
新候选含刚校准的Mach接收行为，session65871构建中，尚待设备结果。

host-scene-settings首轮编译退出1：scene_runtime.cpp只见GuestSurfaceState
前向声明，不能访问mutex/visible。已补现有harmony_surface_state.h包含，
未安装失败产物；重新构建新目录host-scene-settings-build-2/session21889。
旧failed build.log/manifest保留，不覆盖成成功记录。

## 设置更新的时机对照与提交

host-scene-settings-build-2 构建成功，SHA
8452d82792964101fc8ab9f5839b80cbd479b58dd86a5afa7cda1be68332e929。
Rust setup 成功，原 debug 结果显示首帧，设备仍是 PID6303。恢复时旧
exec handle 92978 已不可用，改查已落盘 verdict 和设备 PID。
日志回读 visible=1/foreground=1，但随后 stage24 退出工厂路径，缺
windowMadeKeyAndVisible 和 finishSceneConnection 证据。确认截图上的
按钮后点 575/975，Down/Up 均到 hosting view，未捕获到详情回调。

把同一个 updateSettings block 移到 _finishSceneConnection 返回后，
测试时机差异。connected-scene-settings-build SHA
5c37d7dd1f1d89224c59edcd3332b24ce8c77bd1112b9612ddd3ce4d319d6b23，
setup 成功，debug session68381，观测 PID34607，等待同一进程验证。
现有渲染兜底还会直接写 lifecycle monitor 字段，所以晚于该兜底的
activationState=0 不能作为真实生命周期证据。

已在 main 独立提交 Mach FIFO 接收和回归测试，641fbae。完整 runtime
套件在当前工作树重跑 260 通过、2 原有忽略。提交只含 kevent.rs 和
xpc.rs。HID 和 scene 候选仍在工作树及冻结产物，未合入该提交。
使用唯一 Cargo target，未重打 cache。可用空间约 11 GiB。

PID34607 到达 windowMadeKeyAndVisible，_finishSceneConnection 返回。
随后设置更新把 1272×2860 物理像素写成 UIKit point frame，同次
stage29 触发 NSInternalInconsistencyException，原因 Failed to create
remote render context，debug 100 秒超时。使用 PID 日志和同一 cache
base 映射到 UIKitCore _UIContextBinder _contextForBindable: 与
__UIKIT_IS_REQUESTING_A_CACONTEXT_FROM_COREANIMATION，调用由
FrontBoardServices 的设置更新回调进入。完整异常在
connected-scene-settings-exception.log。

只更新可见性的构建 SHA1839999a771a5be158b318dfb94d7c0f1f841bd280cf7b58501d8bfb5c66b792。
PID36677 同样完整建窗、finish 返回后立即重现相同异常，排除物理
像素写入是异常的必要条件。未点未确认可用的按钮。撤回两个失败候选
的设置更新代码，小包和源码冻结记录保留。不要通过更改 transition
state 或异常返回值绕开这个渲染失败。后续从 UIKit context binder
要求的创建选项与 guest-local CAContext 接入查起。

恢复构建目录 rollback-visibility-build，原生 HID/Mach 与 UIKit 工厂
对照保留，去掉失败的 updateSettings。恢复只使用 CLI setup runtime
--force，不重打 cache。设备成功恢复之后按双 Counter 记录复验计时、
HTTP、显示、交叉点击，再补独立 guest 的生命周期切换、关闭重开。

撤回可见性实验后，恢复包构建 SHA
15048a84ec4a5ebee6c2668ebee9ee13d1f83d18d7f46ad04e00631f55e8c5bc。
setup 成功，PID39097，原 Navigation 首帧与连续第二帧均呈现，debug
正常退出。尚无详情页证据。这也恢复了测试前的出帧能力。

随后有意停止 Navigation 宿主，使用当前同一个小 HSP 开始双 Counter
回归。两个本地 signed HAP SHA 与 19 日记录匹配，查了设备模块存在，
不重新安装 guest；设备模块存在不能作为安装字节回读。先确认 Mac
en0=10.0.0.2，启动 DualGuestAcceptance/server.py --max-seconds 330，
用 HDC aa start 已装 A。现有 observe_dualcounter.py 使用
--observe-existing --start-second --seconds 150，避免重新安装与清全局
hilog；接着按成功门槛运行现有画面和交叉点击验证，输入轮数 5。
证据 rollback-dual-counter/，统一执行 session96644。若日志读取超时，
先查原执行与设备 PID，保留失败结果。当前尚未验收这次双开。

## 同一恢复包的双 Counter 回归

session96644 退出 0。PID39667 保持不变，guest 1000/1001 观察约
150 秒，均 running 且未 finished，成功启动 B 和切回 A。B 就绪后
32.77 秒后台观察，A 的 HTTP 成功计数 122→185。两边各有三张
同期新帧截图，OCR 计时 A 113/118/122，B 73/78/82，画面验收通过。
十次交叉点击全部通过，A/B 各 5 次，独立电话 HTTP 回执最终
456/336 条，guest ticks 205/152。验收完成后宿主仍在；本机测试
HTTP 监听已结束。末次 PSS 672582 kB，未测长时回收或关闭重开。
证据在 artifacts/navigation-20261120/rollback-dual-counter/。
该 HSP 包含工作树候选，不能将真机结果归为单独 641fbae 构建。

另用同版本 cache-disassemble/cache-selector 确定 UIKit 的原生分支。
createContextForBindable:withSubstrate: 从 _bindingDescription 结构
读取 UIWindow 的 _shouldUseRemoteContext。该 getter 取 UIApplication
的 rendersLocally 并反转。这个 cache 的 UIApplication 默认返回 NO，
而 UIKit 自己有 localContextWithOptions: 的实际分支。相关小反汇编
在 uikit-create-bindable-context/、uikit-window-binding-description/、
uikit-should-use-remote/、uikit-renders-locally/。接续时可验证只对
宿主本地呈现的 guest 采用已有本地分支，并且先核 owner 与实际
CAContext 创建/呈现，再测生命周期和 Navigation。当前未改此策略。
空间约 10 GiB，继续 8 GiB 底线。

## UIKit 本地上下文对照

在 62c5f10 后继续。原双 Counter 宿主 PID39667 当时还在，原
150 秒回归已经正常结束。保留恢复小 HSP 和验收记录，本轮有意用
新小包做 Navigation 冷启动对照。原 guest 输入未重新安装。

以 managed guest 私有 ObjC cache 内的 UIApplication rendersLocally
方法选择 UIKit 自带的 localContextWithOptions:。只在 managed 及
已剥 PAC 路径安装，先回读 selector，再在完成 scene connection
后发布 surface.visible 对应的 foreground/occluded。沿用真实
FBSScene updateSettings:block，无尺寸写入。当前只验证初次连接，
未接入宿主后续 visibility 通知。观测须同时检查真实异常、首帧、
guest 回调、详情画面与返回，不能凭 rendersLocally 回读判定成功。

uikit-local-context-build SHA
05fa80d6dba2c25be8e71dc5ce8c04056bdfc96133cc72ba75493ab05da06f6f。
原 setup/debug 执行 session62379，产物未重打 cache，空间约 10 GiB。

setup/debug 正常退出，PID43804。实际 rendersLocally=1，原 guest
windowMadeKeyAndVisible、_finishSceneConnection 均返回，随后同一
真实 FBS 设置更新成功，回读 foreground=1、connectedScenes=1、
applicationState=0、scene activationState=0。此处在旧渲染兜底之前。
原 36677 的远程渲染异常没有重现，原 Navigation 首帧通过。
短点 575/975 的 Down/Up 到同一 hosting view，候选点击前后两张
截图仍是 Push detail，Probe 无 navigationArrived。没有执行返回，
因为未进入 Detail。初次 active 恢复属独立结果，导航仍待修。

另用同一个已安装 runtime 复验双 Counter，证据 uikit-local-context-dual/。
使用已经安装的 A、B HAP，不更新 guest。fixture 330 秒，按原命令
--observe-existing --start-second --seconds 150，随后检查实时画面和
十次交叉点击。session41137 运行中。前一恢复包的双 Counter 结果
不能用于宣称此候选通过。若要恢复前包，使用冻结 rollback-visibility-build
runtime-1000041.hsp 或按其 source manifest 重建，只装小 runtime。

session41137 正常结束。PID45040 同一宿主观察 149.2 秒，两个 guest
均完成初次前台设置更新、回读 active，并各自有新帧。B 就绪后
32.73 秒后切回 A，A 的业务网络计数 127→200。画面 OCR A 110/115/120，
B 63/68/73，十次交叉点击全通过，最终 A/B 各5次。独立 HTTP 回执
607/463，末次 ticks 284/223。测试 HTTP 服务已停，宿主仍 PID45040。
两者初始 active 不能证明后续可见性切换到 UIKit 后台。当前代码只发布
初始设置，真实前后台 lifecycle、关闭重开及资源回收仍待验证。

另存 UIApplication sendEvent: 的小片段 uikit-touch-routing/。现有
触摸日志位于 sendEvent 入口之前，不能证明 UIWindow 或手势收到。
真实实现先调用 handleEvent:withNewEvent:，再读 _dispatchWindows。
下一步只读核对本轮原始 Down/Up 的窗口分发、事件时间戳与手势状态，
保持原 SwiftUI NavigationLink。一次 zsh 命令误用特殊变量 path，
导致后续 rg/head 失去 PATH，输出文件已生成，改用原环境复核。

## UIWindow 触摸入口对照

从 74aceef 续接，使用上次通过初始 active 和双 Counter 的本地
context 源码。对 managed guest 私有 ObjC cache 的 UIWindow
_sendTouchesForEvent: 加有界旁路日志，原 IMP 原参数只调用一次。
仅记录当前合成事件，最多 12 个。记录入口前的窗口数、触摸数、
事件/触摸时间戳及 HID 指针，再记录原 UIWindow 实现进入/返回和
手势绑定数量。诊断不发送额外事件或改 recognizer/navigation state。
原样保留调试前的运行时冻结包。

读取同源 UIKit 的小段 _dispatchWindows、_addTouch、setWindow:
反汇编，_dispatchWindows 转到 _allWindows。同一 window 的
setWindow: 具有相等快速路径，因此没有证据说每次 Up 设同一 window
会重置触摸。仅用 cache-disassemble/cache-selector，未拆大 cache。
uikit-touch-audit-build SHA
94a899e8c67609e6ba2cf8d4071b57845b0949ed3c69472100f12040afb819dd，
Rust setup 成功，debug session27245，设备 PID50165。

PID50165 首帧和 active 均通过。短点 575/975 得到一组 Down/Up。
两次 `UIApplication sendEvent:` 前各有一个窗口和一个触摸，HID 非空，
事件与触摸时间戳差小于 1 ms。两次均进入并返回原 UIWindow
_sendTouchesForEvent:，同一 window，前后 UITouch.gestureRecognizers
均为 0。尚无 navigationArrived。原文 uikit-touch-audit-click.log。
这证明窗口分发正常执行，但没有证据说 SwiftUI 收到了能识别的点击。

同 cache 的 UIWindow.sendEvent: 有到 UIGestureEnvironment
_updateForEvent:window: 的直接调用。该方法消费事件原生的
_gestureRecognizersForWindow: 列表。UIKit 另提供 UITouchesEvent
_addGestureRecognizersFromContainer:toTouch:，且 UIView 实现
_parentGestureRecognizerContainer。将该绑定只加在 Down（原
hit view、原 touch）并让 Up 沿同一 touch 走原 sendEvent，保留
审计做因果对照。未声称已复原 Apple 完整硬件输入前置过程。
第一次反汇编 gesture environment 用 size1250 未对齐，改 1248 成功。
uikit-gesture-bind-build SHA
d31c8cb438098f647e692094018b15852122f4c2ddce570a866c0d2ee37e23ce。
setup/debug 同一执行 session44615，先看原会话，未重打 cache。

绑定候选 PID52727 首帧通过。确认 Push detail 区域与上一张截图一致
后，执行相同短点。两个窗口分发均正常返回，绑定列表仍是 0，
Probe 未记录 navigationArrived，点击前后截图的 App 区域逐像素一致。
故直接从 hit UIView 收集手势的实验未修复此问题。诊断 hook 与此次
绑定改动均撤回工作树，原有其他改动保留，两份小 HSP/source manifest
和截图原样冻结。设备仍运行绑定诊断包 PID52727，恢复可用上轮
uikit-local-context-build/runtime-1000041.hsp，只装小 runtime。

接下来定位 UIKit 的事件语义。UIScene、
UIApplication、UIWindow 的接收链已分别有真机证据。UIKit 存在
SwiftUIGestureRecognizerContainer，与命中 UIView 不是同一实体的
可能性必须用同源方法与实际日志验证。已确认 setView: 转发 _setResponder:，
_addTouch:forDelayedDelivery: 读 _responder，因此不应重复填一次
responder 来试运气。优先查 UIKit 在真实触摸流中如何解析初始手势
container，再对照原 NavigationLink。当前轮未复验临时诊断包的双
Counter，继续以上轮真实回归作为恢复锚点。可用空间约 10 GiB。

## 原生手势容器命中测试

在 a6f5044 后续接。读取同一 cache 范围，确认 UIView 的三参数
_hitTest 最终仍调用普通 hitTest:withEvent:。另找到 UITouch 的
objc_direct _rehitTestWithEvent:constrainingToCurrentWindow:，其
ABI 用 x0=self、x1=event、x2=bool，无 SEL。它调用 UIKit 自带
UIHitTestGestureContainer，内部 _performHitTest 还会检查 UIView
的 _hitTestWithContext:，这是上一轮直接把 UIView 当手势容器的差异。
用既有 UUID 校验的 guest 符号桥解析该方法，偏移 0x5ea7010，仅
managed/PAC-stripped guest 的 Down 调用，限制为本 guest 当前窗口。
若返回非空 responder，沿 UIKit 原生绑定方法、原 UITouch、原 sendEvent
继续。未改框架触摸状态、SwiftUI 绑定或导航动作。保留最小日志记录
命中对象与原 UIView 是否相同、容器类和手势绑定数。

候选 native-touch-rehit-build SHA
b145393ba162879f610a5d186edeb464cc31e95729cea5eec26425e8d438c48c。
Rust setup 成功，debug session95025，设备 PID56038，待首帧与点击。
设备仍使用原 Nav guest，空间约 10 GiB，未重打 cache。

PID56038 建窗和出帧通过。原 Nav 按钮短点实际命中
SwiftUIGestureRecognizerContainer（与原 hosting view 地址不同），
原生绑定数 2。第一次点击采集在 10:29:04 停在 Up，继后同一 PID
重读捕获 10:29:06.875 navigationArrived，callbacks=1。实际截图
native-touch-rehit-detail.jpeg 显示绿色 Detail reached。没有改 guest、
手动调用 push 或写 SwiftUI 状态。此轮首次真实 push 成功。
尝试从内容左边缘 (90,1120) 向右划到 (720,1120)，手势数量为 0，
页面仍停在详情，返回未通过。

同次输入的 host 入队两相距约 101ms，guest 分发相距约 2319ms。
新增在入队时用与 Darwin guest 同域的 CLOCK_MONOTONIC 记录 ns，
保存到队列和合并的 Move 记录，用于 UITouch 与 Harmony 上的 HID
时间戳。保留原 Down 的 responder，后续 view 为空也不会覆盖既有
responder。现有 session probe 已更新 API 与非零时间戳判定，
C++ syntax-only 检查通过。此时间戳改动未用于前述 PID56038。
native-touch-ingress-time-build SHA
8757e7ddd84171df579ee9b451c4e3501f4377cb8998a864c123de1d34aed0dc，
Rust setup 成功，PID58565，原 debug session14908 仍待结果。

PID58565 第二次冷启动首帧通过。部署的签名 HSP 与冻结哈希一致。
同一短点真实命中 SwiftUIGestureRecognizerContainer，两个识别器，
guest 用入队时间差 100.063437ms，分发墙钟时间差约 1 秒。UIKit
在后续日志中把 responder 改成 hosting view，未由本桥强制恢复。
10:32:57.100 原 guest 再次记录 navigationArrived。第一张截图抓
在换帧前（仍红/白），同 PID 再抓的
native-touch-ingress-time-detail-stable.jpeg 已是绿色 Detail reached。
空白导航区域 (158,549) 的对照命中外层 hosting view，未验证返回。
用户报告的 Push detail 无响应已在两次原 App 冷启动得到正向复验，
仍有约数秒的点击到画面延迟。

输入改动已拆分提交 main 5409e82，包括 UUID 限定的原生命中测试、
入队时间戳和现有测试签名。真机 HSP 还含工作树 HID/本地 scene 等
候选，因此不能将整包结果归给干净 main。最小恢复产物在
native-touch-ingress-time-build/runtime-1000041.hsp。
同包双 Counter 回归 evidence native-touch-ingress-dual/，session33087。
使用已安装模块，HDC 显式有意停止 Navigation 后启动 A，HTTP fixture
360秒，observe-existing 170秒，正常产出后复验六截图/十次交叉点击。
等待原进程，不因观察时限自动重启。

## 同包双 Counter 回归失败，保留现场

session33087 退出 1。PID59111 同宿主，观察约 170 秒，A/B 出帧、
HTTP 启动、B 前台后切回 A 两阶段均有证据，但同一设备独立 HTTP
回执显示，B 首次就绪至返回 A 的窗口内 A 新回执为 0，B 为 56，
A 的 guest network 计数保持在 126。A 最后一份 guest 计时日志
ticks=60，最终独立回执 ticks=61，B 继续增长。画面工具因缺少
双 guest 新回执而退出，未进入交叉点击。没有观察到此窗口有新触摸，
不能把停滞归因于本轮新增的手势命中或时间戳代码。也不能依据
running=true 判为持续运行通过。旧 uikit-local-context 包仍是此前
双 Counter 验收锚点，未宣称这次候选可替代该锚点。

失败宿主 PID59111 仍在，fixture 退出。保存 retained-host.log、
retained-threads-verbose.log、retained-memory.log（PSS 602111 kB）、
retained-states.log。已装 A 模块的生成代码没有 sampleRoot Want
处理，未尝试为了采样重装 A。后续优先利用现有 host 活体状态定位 A，
并核对宿主 visibility 消息与 guest 事件循环，不能凭旧回执重跑验收。
入口仍是原完整 goal，Navigation push 子项已实测，返回未通过。

## 保留同一宿主复测停滞

HDC 确认 PID59111 仍在，A 已回前台、B 在后台。只重开原
Mac LAN 地址 10.0.0.2:51098 的独立 fixture，运行 55 秒。
未重装、切换页面或重启宿主。retained-http-restart.jsonl 共
115 份手机回执，全部来自 B，B 由 tick288 持续推进。A 为 0。
同一条件下 B 在后台仍有计时和 socket 进展，A 在回前台后仍未恢复。

两次读 /proc/59111/task/{60373,60855}/stat，间隔 31 秒，
证据 retained-thread-before.log 和 retained-thread-after.log。
A root 60373 两次都是 S，utime/stime 均为 2880/2764，缺页不变。
B root 60855 utime/stime 从 7132/6822 增至 7601/7302。
A session 的 signal 数仍增长，不能将 session 合计视为 root 活动。
A 于 10:34:33.245 隐藏，计时持续到 tick61，最后 HTTP 在
10:35:30.599，接近 B 首次出帧和 socket 就绪，距离 A 隐藏近一分钟。
切回 A 后 surfaceVisible 已更新且有第六帧，但 sceneEventCallbacks
仍为 1。此时 A 的 RunLoop 停在何处仍待采样。

hilog 的 -x 与 -z 组合报 -31，改为按 PID 和 tags 取快照，再在
Mac 本地 tail -400，得到 retained-hilog-current.log。手机不暴露
task syscall，内核 stack 和 processdump 对 shell 权限拒绝，
详情 retained-root-block.log。现有产物继续保留。磁盘约 11 GiB，
本轮只增加小日志，HTTP 服务到时自动退出。

## 固定中间包复验，准备原生生命周期切换

对比三份冻结 manifest。已通过 Counter 的 uikit-local-context 包与
首次真实 Navigation push 的 native-touch-rehit 包，在已记录源文件中
只差 scene_render.cpp 和 scene_runtime.cpp。rehit 与停滞包相差
input.cpp、scene_render.cpp、internal.h、session_state.h 和 session.cpp。
这是定位范围，单次结果还不能确定是哪处修改引起停滞。

保存旧现场后有意停止 PID59111，只用 HDC install -r 安装 SHA
b145393ba162879f610a5d186edeb464cc31e95729cea5eec26425e8d438c48c
的冻结 rehit HSP。A/B 沿用原安装模块，Mac en0=10.0.0.2。
HDC aa start 启 A，fixture --max-seconds 415，观察工具参数
--observe-existing --start-second --seconds 185。证据在
native-touch-rehit-dual/，执行会话 29350。PID64726 中，B 就绪到
返回 A 的区间，A/B 分别有 70/59 份手机 HTTP 回执。A ticks60→91，
B ticks1→33，A guest network 计数 133→201。A-only 和双开 PSS
分别 405752/611421 kB；.so PSS 90893→94301 kB，属于整个进程的
库分类汇总。shell 读 /proc/64726/maps 和 smaps 被拒绝。
代码使用同一签名文件和 offset 建私有文件映射，可共享干净文件页，
各 guest 的写入页保持私有；本次内存统计不能单独归因到 Apple cache。

rehit 观察中每个 guest 初次启动报告两次 active，切换没有 background。
现有 HDC 切换会设置 surface.visible 并发 guest 自己的 scene Mach 唤醒，
但回调原先只处理输入。候选复用已用于首启动的 FBS updateSettings，
仅在该 guest root 收到唤醒时同步请求。继续使用真实 UIKit 生命周期，
删除 managed 本地渲染路径的启动手工前台和 active 回调。嵌套
RunLoop 若消费新唤醒，外层回调结束后重投递，绘制延后到 before-waiting。
两个候选均编译通过，带重投递的最终冻结 HSP SHA
77facd968586612483d5ca14c55d6285d0074f9e9f4acb87c0bf416a4835e59a，
目录 guest-scene-visibility-rearm-build/。与停滞包的 manifest 只差
这组 scene 源和 owner 状态字段，仍需设备验证。

rehit 会话 29350 退出 0。PID64726 六张带真实新帧/HTTP 的截图
OCR 计时 A 145/149/154、B 100/105/110，十次交叉点击均通过。
结束时独立回执 A/B 486/344 条，ticks 217/159，clicks 各 5。
同一冻结包兼有原 Navigation push 与双 Counter 计时、网络、输入
证据，可按上文 HDC install -r 恢复。它尚无切换原生生命周期证据。

部署生命周期候选前确认保存所有 rehit 验收证据，再有意停止 PID64726。
同样只安装冻结 31 MiB HSP，原 A/B 模块不重新安装，沿用相同观察、
截图、点击步骤。执行会话 71015，证据目录 guest-scene-visibility-dual/。
独立核对每个 guest 在切换前后发出的 active / background，不能用
surfaceVisible 或 HSP 构建成功代替。此时磁盘约 10 GiB。未复制 Apple
cache、未重建整个工具链。

生命周期候选会话 71015 退出 1。PID4200 的 A 初次只报告一次
active，UIKit lifecycle readback 为 connected=1 appState=0
sceneState=0，首帧和真实 HTTP 都出现。B 启动后，A 主线程
4410 在其原生 sceneDidEnterBackground: 报告 background
（10:48:49.505，tick4），随后 10:48:49.735 出现未处理 MIG
0xb49，大小 80，dyld-needs-darwin-call，A 退出。B 已启动但尚未
出帧，未继续验收。观察工具保留现场，测试 fixture 已结束。

原请求为 io_registry_entry_get_property_bin_buf，名称 ui-pip
（含 NUL 7 字节），默认 plane，调用方容量 2048。对照本地
external_refs/darwin-xnu/osfmk/device/device.defs 与
iokit/Kernel/IOUserClient.cpp，属性名是长度可变的 io_name_t，
缺失属性时 XNU 返回 kIOReturnNotFound。当前 dispatcher 已实现
缺失属性返回，但只接收至少 84 字节的同类请求。改为按名字实际
长度、NDR、对齐、末尾偏移及既有 service port 验证。测试用真实
80 字节请求，检查 reply、错误码及输出 buffer 未改写。ui-pip
能力没有用伪属性值开启。继续本次生命周期试验前，先验证 Rust
用例和冻结新签名 HSP。

IOKit 80 字节用例通过，独立提交 main f6cd08b。生命周期组合还未
重试，用户改为优先修 Toggle。保留 PID4200 的原始失败与包。

## Toggle 原版真机与共享图形路径

15:10 查询手机在线、PID4200 已不存在，不能沿用上午状态，未尝试
在预期 PID 校验失败后 force-stop。Mac 此时只有 7.5 GiB。回收
本轮误用 runtime/target 产生的 272 个新增 Cargo 文件（排除
lsof 打开的输出，1,293,103,104 分配字节），后续统一使用
artifacts/host-tools-target 指向 stable 的缓存。回收 3 个已结束
旧 Chlorophyll probe 可执行文件（456,018,688 字节，保留 SHA、
命令和输出）。后续一次 capability 追踪得到空帧，保留失败日志
与 PPM 及重建命令后回收对应 140 MiB 量级 probe。清单在
toggle-rehit/*cleanup.json。实际空间还受外部变化影响，过程中
9 GiB 构建 guard 拦过一次，不降低 guard。未清理 Apple 固件、
签名包、用户研究目录或 stable 的唯一共享 target。

用 HDC 安装冻结 rehit HSP，运行已有 CLI
harmonios debug org.harmonios.components.swiftui.toggle --timeout 115。
原 Toggle 与原 Navigation 使用相同主可执行 UUID，验收还需要
bundle/module 和 caseId。PID29628 的 Toggle 有两张有效帧，真实
设备截图保存在 toggle-rehit/debug/harmonios-latest.jpeg。
debug 等旧 ArkTS compat-report.json 超时，native 帧和截图仍可查，
不能据 exit 1 判没有出帧。verify_toggle_native_input.py 使用截图
测到的物理坐标 (945,973)；Down 实际命中 _UILiquidLensView，
Native hit-test 绑定 3 个识别器，但 Up 未分发，无 valueChanged。
当前系统实际构造 Liquid Lens 视图，完整长按呈现、SwiftUI 内容刷新
及动态绿底裁剪均未验收。未为测试更改原 guest。

保留同 PID 的触摸现场。root TID29959，第三帧后回调计数卡在1，
真实 semaphore wait/signal 各1。HDC shell hiperf record
-t 29959 -f 99 -d 2 -m 32 -s fp 成功得384样本。report 的 -s
是 call stack flag，排序应写 --sort dso,func；Apple cache 的 .plt
报告不可信，按原始 callchain 与当前 guest cache base 复核。
部分真正的 guest 栈进入 libswiftCore 的访问登记、UIKit、
AnimationKit 与 PrototypeTools，尚不能从单点断言哪个出错。
旧 Toggle HAP 有 sampleRoot Want，按原 ability 同 PID 执行
--ps bundleId org.harmonios.components.swiftui.toggle --pb sampleRoot true，
确认 sampleCount1/consistent。取设备的 2.2 MB libc，native 样本
+0x1c4ce0 反汇编确认为 sigprocmask 的 svc 返回边界。不能用此点
认定 semaphore 死锁；原样本和符号证据均已保存。

共享圆角：复用固定 Chlorophyll scene3，原样追踪两端实际 Metal
render pass 与 pipeline。Apple Metal 是 BGRA8Unorm、RGBA16Float、
R32Float 三个 color slots，带 CA framebuffer-fetch 路径，深度和
stencil 均无。facade 只有 BGRA8Unorm slot0 和 fixed_frag_lph_cpf。
原生单独不报告 raster order groups 后仍是三附件，PPM完全相同；
因此单改这项能力不足以选择该路径。实测资料在 shared-clip-descriptors/
和 native-no-raster-order/，另一次附加 capability tracing 的
facade 给空帧，已保留失败证据。

复用原 metal2vulkan 的 pipeline/pass 颜色数组，在 C++/Rust 传递
八个 slots、各自格式/混合、load/store/clear，稀疏位置不压缩。
在 MoltenVK 真 GPU 上验证 slots 0/2 各自清红/绿并读回；全 runtime
261 pass、3 个 GPU/既有 ignored（本轮相关 GPU 项已显式运行通过）。
main 713b4a4。重跑 scene3 的 facade 仍只选择 slot0，原圆角 1532
像素差值仍在，因此颜色附件桥是图形能力进展，未交付圆角修复。
新代码尚未在手机部署。冻结 ingress HSP 已按计划替换旧测试包，
同原 Toggle 通过 Rust run --fast 启动 PID34947，待下一次输入证据。

原 ingress PID34947 同一原版 Toggle 两张原生帧，输入仍失败。
HDC 记录 Down/Up 入队相距约98ms，只有 Down 到
_UILiquidLensView，Up 未进 guest 回调。随后 snapshot 多一帧并
开始新 BSD thread。时间戳更正没有靠自己修复此问题。

为测试 host snapshot 是否在 Up 前触发阻塞，短暂让已有
before-waiting 绘制在队首已有 Up/Cancel 时延后。未改变事件内容
或 SwiftUI 控件。候选包同时含既有 lifecycle、IOKit短属性名与
多颜色附件桥，按 manifest 保存所有输入。签名 HSP SHA
045c79d8b5d29859993cb906cdc5bedbecb588f79d58a82205c738bf66c278c9，
toggle-release-first-build/ 构建通过。经 HDC 只换小 HSP，原
Toggle HAP 没换，通过 CLI run --fast 冷启 PID37016。两张首帧后，
Down/Up 仍都入队，Down 命中 3 个识别器；前台帧停在2，仍无
Up 分发和 valueChanged。延后 host snapshot 不足以修复，已撤回
这一个小改动，冻结包、真实输入日志、失败结果仍保留。

保留 PID37016、root TID37247。hiperf 捕获375样本，同 UUID
cache 符号映射见 toggle-release-first-device/root-stack-symbols.json。
其中371份含 CFRunLoop Source0 和 UpdateCycle DriverCore
continueProcessing，354份含 UIKit _UIUpdateSequenceRunNext。
在禁掉那次 host snapshot 后仍见相同 UIKit/AnimationKit/
PrototypeTools 和 Swift 访问登记栈。后续先查这条更新序列的实际
执行和 scene Mach port 是否已有消费，根据证据修复；不再重复测试
改控件外形，也不把符号采样当作单一故障函数证明。手机未重启。
空间约8.7 GiB，继续8/9 GiB guard。额外只回收旧圆角 probe、
本轮已结束测试 binary 与从未部署的第一份 visibility HSP；
输出、hash、构建命令均保留。

## Toggle 目标重设与唤醒计数定位

用户要求继续直到修复。验收目标在 development-state.md 顶部，
覆盖真实短点、SwiftUI 内容刷新、动态裁剪、滑块位置、长按玻璃、
交互时延与已有能力回归。调用 create_goal 提交此目标时，当前
对话原目标仍为 usageLimited 且属未结束，接口拒绝覆盖。没有
改旧目标为完成，继续按本节推进。

保留态查到 PID37016 在 15:33:29 仍在，主线程 TID37247 为 R，
CPU 已继续增长。把上轮栈中 10 多个地址定界到只读同 UUID cache。
UpdateCycle DriverCore::continueProcessing 的确按 UIKit 回调
返回的 continuation 继续调用。UIKit 栈出现 updateFlex、
modelTime、addSample:withTimestamp:，并在初始化路径解析出
UIViewSpringAnimationBehaviorSettings，具体字节与 selector
在 toggle-update-cycle/。这是动作，尚未证明续排条件异常。

加入每 guest 的只读 scene Mach 唤醒投递/消费 generation 与
输入队列深度。generation 按消费后投递顺序读取，新普通唤醒
无法让快照出现已消费 generation 超前。按 process 生命周期
锁读取，不安装额外 producer 或修改触摸。Rust scene_event
现有两项测试通过，包含 copyout 失败不推进消费和同时投递保留。
小包 SHA 6473b5fdc003ed15987eab1049e57a28cad3fa366930686688b4ccafc2a5bb85，
toggle-wake-counters-build/。保存 PID37016 后有意换签名 HSP，
同一原版 Toggle 用 Rust run --fast 启动 PID40342。证据
toggle-wake-counters-device/，会话48761，等待真机输入结果。

PID40342 的首帧和第二帧通过，但短点再次只分发 Down。设备快照从
posted/consumed=1/1、队列0变到4/2、队列1；消费者回调2，帧4。
这次清楚证明 Up 的 wake 仍未消费，不能称唤醒消息丢失。
计数器独立拆分提交 main f20ced2，保留其它 Mach 兼容工作树改动。

同 UUID 私有 cache 的真实 _UIVelocityIntegrator 方法代理只透传
原实参，并稀疏记录数据。签名包 379e7bc7… 在 PID42444 正常出两帧。
短点后主线程在约11秒间从采样1到256，每次记录的 modelTime=0，
但宿主 CLOCK_MONOTONIC 明确增长。证据
toggle-model-clock-device/clock-after.log。源域和事件队列数据
保持真实。源码/ABI依据与其余反汇编在 toggle-update-cycle/。

UIUpdateInfo 的 modelTime getter 只读初始化时转换过的值。已核实
initWithUpdateParameters: 是直接调用（x0=self，x1=参数，且走
objc_direct），不采用常规 selector swizzle；首个做法的 HSP
toggle-update-ticks-build/ 只构建，未部署。改为在原速度采样点用
guest vm copy-in 读 UIKit 自己的 action-list scheduler 参数槽，
同时读 guest mach_absolute_time。匹配目标 cache UUID，只读，
不会替换 tick。最终探针 HSP 73f81b74… 在装后冷启 PID44734，
原 App 不变，证据 toggle-update-context-device/，会话95141。

会话95141退出0表示成功取证。PID44734 原 Toggle 的两张首帧后，
真实 Down/Up 入队，仍只有 Down 到达。主线程速度采样1→256中
rawValid=1、phase=1，ticks、deadline、presentation 全为0，
而 mach_absolute_time 从449287388166115到449297889281272。
Mach 与宿主 monotonic 在同一1:1纳秒域，读数差约70–95微秒。
因此零值出在 UIKit 提供的 tick，早于 UCTimeToSeconds 转换。
手机保留这一进程；临时 Objective-C 速度采样代理已从工作树撤回，
精确部署包和冻结源码仍在。

同 PID 的 HarmoniosDisplay 真机日志记录虚拟配置几何1272×2860、
scale3.5、60Hz，CADisplay=nil。反汇编进一步确认 UIKit
schedulerModeScheduling 查询场景 _effectiveSettings 的
displayConfiguration 和 CADisplay；构造 tick 的 helper 若没有
显示调度对象，显式写三项零值。FrontBoardServices 的
FBSDisplayConfiguration.CADisplay 对 isVirtualized=true 明确
返回 nil，不能靠再次写已有虚拟配置解决。这条链解释为何虚拟
UIScreen 的几何 readback 正常仍缺动画时间。资料包括
no-display-ticks/、fbs-display-selectors.log、clock-after.log。

QuartzCore 的 ensure_displays -> query_displays 走现有
CARenderServerGetServerPort 与 _CASGetDisplays（0x9d27），还存在
原生服务端 _XGetDisplays。仓库已有 CoreAnimationRenderService，
目前所有同步请求都回 MIG_BAD_ID。静态入口及客户端布局已保存，
此 PID 尚未采到真实 CASGetDisplays 请求，不把它写成已复现
wire。继续沿该原生入口复用显示发现和真实时序，避免写调度器私有
字段或伪造渲染成功。未部署此项功能。末次磁盘8.4GiB，低于
9GiB构建起始线，仍高于8GiB硬底线；保留证据与最近可重建包。

## QuartzCore 原生显示查询到达路径

本轮接续初始 PID44734 在线，前轮定性属于进展。沿冻结 cache 的
客户端 _CASGetDisplays 与服务端 _XGetDisplays 对照：请求
0x9d27、36 字节；成功回复 0x9d8b、56 字节，complex 且含一个
OOL 描述，长度在 descriptor+12 和消息+52 同值。原生服务端使用
CFPropertyListCreateData(format=200)，QuartzCore 客户端使用
CFPropertyListCreateWithData；解码项校验 kCADisplayName、
kCADisplayDeviceName、kCADisplayId 及可选 systemIdentifiers。
这些是从同 UUID 指令/重定位读取的契约，尚未从手机拿到成功回复。
没有用测试 CADisplay 或替代私有调度字段。

符号探针在已有 guest 主 RunLoop 第一帧后调用一次原生查询。
a48435aa… PID50206 先后两帧；原生 server port 为0，显式使用
现有 process-local port1027 查询返回0x10000002，无数据。
fbefde19… PID51792 定向记录了真实请求：
trap -47、flags 0x400000003、发送尺寸36、bits 0x131513、
header.msgh_size=0，remote/reply/voucher=1027/2563/3843，
id 0x9d27。证据 toggle-cas-wire-device/display-query.log。
这证明原检查在服务前拒绝，不能从旧日志缺失断言未查询。

XNU 的 ipc_kmsg_get 使用实际发送尺寸填内核消息头。Rust 传输
对原始缓冲的其它 packed header 字段仍要求一致，仅在私有副本
规范化零 msgh_size，矛盾的非零长度仍拒绝。原请求形状经实际
IPC 入口得到真实 MIG_BAD_ID，说明进入现有服务处理；262项 Rust
通过、3 ignored。main edb5077。第一次 HSP 触发9GiB起始保护。
回收本轮可重建 Rust 测试程序和从未部署的错误 initializer 探针 HSP，
约158 MB，保留 SHA、原包源码和日志，不清共享缓存。
之后构建冻结 SHA 904dcf14… 并按计划换装，设备证据
toggle-cas-transport-device/，观察会话18707。此包只验证传输，
仍欠原生 render-server 端口正常发现、显示列表回复与显示时序。

会话18707结束，PID53600 原生同一查询已从0x10000002前进至
服务端真正的 MIG_BAD_ID=-304，nativePort仍0、localPort1027、
length=0。真实相同请求和结果在
toggle-cas-transport-device/display-query.log，签名产物保留。
额外捕获的 render-port-trace.log 说明旧尝试写入了 CA 缓存 port，
但 bootstrap_look_up(CARenderServer) 返回5，不能称自动发现通过。
仅撤回本轮一次性 CAS 调用与 wire log，未撤回 edb5077。
检查仍为同工具安装、Rust run --fast、原 guest 无改动，手机保留
PID53600；没有再测试 Toggle 状态。完整目标保持 active，末次
磁盘约8.8GiB。

## QuartzCore 显示列表已由 guest 收取

原生 CAS 客户端校验 complex、一个 LP64 OOL descriptor、
56 字节消息和两份相同的数据长度。服务端拒绝非零 selector，
成功时把 CF plist 作为 OOL 数据返回。复用仓库 XNU
ipc_kmsg_copyout_ool_descriptor 的 descriptor 布局。Rust 用现有
guest VM 接口在接收时映射一页。缓冲过小不分配，copyout 失败回收
并保留队列，成功后交由 guest vm_deallocate。只有设置了默认显示
面几何时才列出该面。列表当前只有兼容层分配的显示名称、设备名称
及 ID，几何、刷新率和硬件时序尚未由此列表发布。macOS plutil
实际解析本地 plist。测试经 IPC message2 入口覆盖 63 字节接收、
无效目的地址回滚、接收重试和单次消费，262 pass / 3 ignored。
主线 f3b7d8b。历史探针里的 -304 文案写成 MIG_BAD_ID 有误，
按仓库 XNU mig_errors.h 修为 -303 未知 ID、-304 参数非法，
主线 10086a9，Rust 再次 262 pass / 3 ignored。

构建首次因诊断 probe 的会话字段没有随函数插入而失败。日志保留
toggle-cas-ool-build/build.log。补齐三个文件对应的临时改动后，
第二次因小包 9GiB 起始保护提前退出。回收旧 host 静态库后通过
同一工具构建并冻结 55073264c90bc5a2b0ae749dac1afbfe7850361f210136a1b388d8564fe75c4c
（toggle-cas-ool-retry-build/）。此候选包含其他工作树变更及临时
查询探针，部署版基于 f3b7d8b。

HDC 记录 PID53600，按计划停止，仅安装签名 runtime HSP，再用 Rust
CLI run --fast 启动原 Toggle PID31892。首轮采集误用 hilog -d -P，
手机回 Too many arguments。保留失败采集，改用 hilog -x -P 并
限定 tag，在同 PID 继续，未重启。有效首帧 21:41:28.107，原生
CASGetDisplays 21:41:29.178 返回 status=0、localPort=1027、
nativePort=0、length=281，guest copy-in 成功，XML 前缀匹配。
连续第二帧 21:41:31.056。临时诊断探针已从工作树撤回，签名包、
精确源码清单和有效日志仍可复查。证据 toggle-cas-ool-device/
的 verified-display-query.log、filtered-runtime.log。

同 PID 按 (945,973) 短点。Down 到 _UILiquidLensView，第三帧
出帧，但 Up 仍在队列，posted/consumed=4/2，pendingTouches=1，
未见 valueChanged。short-tap-runtime.log 保存原证据；PID31892
现场保持运行。未验证长按、动画帧间隔、裁剪及同包联合回归。

下一处分叉仍是自动端口发现。QuartzCore 走 libxpc bootstrap
操作207，目标 cache 把操作码合入 Mach ID（带上 0x40000000
或 0x10000000），接收分支 0x1805d50e8 比对 0x20000000。
当前通用 Rust XPC builder 写 0x30000000；测试只覆盖合成的裸
207 发送。真机现存日志仅见 lookup 返回5，不能据此确定是
回复 ID 不符还是消息更早被拒。优先捕获这次原生 lookup 的
trap/选项/发收 envelope 与返回值，之后再按协议分支修正。
相关小范围反汇编在 toggle-update-cycle/bootstrap-*。
另已记录 display-state-server 的独立请求入口，列表成功不代表
共享时序页就绪。未修改 UIKit 私有时间槽。

空间记录在 toggle-cas-ool-device/reclaimed-cache.log。始终共用
已有 Cargo target，未新增 worktree 或复制完整 cache。清理名单里
一组被以为是旧 revision 的五个 Cargo 产物实际与现行 host 测试
指纹共用，下一次 Cargo 重编了这些库，抵消了部分回收。以后先用
当前目标的 Rust 编译参数/指纹确认使用的 rlib，只回收已验证的
可重建输出。末次可用空间低于8GiB；不启动下一轮构建。

## libxpc 原生 bootstrap 回复与描述符校准

工作区 main 保留，未复用旧 worktree。启动前 PID31892 仍在线，
磁盘约6.5GiB。检查现行 host CLI、签名 HSP 与实际 CMake 路径，
确认 tools/converter/target 和 runtime/target 是独立的重复 Cargo
输出。先 APFS 克隆另一个版本的 release CLI，再用带绝对 target
路径的 cargo clean 回收约2.16GiB 缓存。保留 artifacts/bin/harmonios、
host-tools-target 和手机 .cxx 现用缓存。记录
toggle-bootstrap-native/disk.log，测试仍用唯一 host target。

重新对照目标 libxpc 反汇编和 ipc.rs 已有真机通知中心请求样本。
操作207 确实是 Mach ID 0x400000cf；同 MAC 路径只接受回复
0x20000000。仅对本地 bootstrap/pipe 使用该回复 ID，存在与缺失
服务均覆盖。遗留裸207和常规 XPC 仍走原路径。第一次测试指出
通知中心真机请求测试仍期待旧 ID，改为按原生契约检查两类回复后
262 pass / 3 ignored，main d96c52b。冻结 runtime HSP SHA
28cddd887d808f41a77d22cc4a9631fedf45404741d066fef12dcb72de95cb24。
按计划换装后 PID36089 两帧通过。真机 CARenderServer 请求
204字节、flags 0x403114207、dest 0x503、rc=0、reply ID
0x20000000，原生 bootstrap_look_up 仍回5。无 CASGetDisplays。
证据 toggle-bootstrap-native/device-display-verified.log。

macOS 27.0.1 用小型原生 bootstrap_look_up 程序取通知中心服务，
CLI LLDB 在自己启动的进程中于 mach_msg2_trap 读发送和回复，
保留 native-bootstrap-wire.c 与 mac-native-bootstrap-lldb.log。
OS 原生回复为116字节、complex、一个端口描述符、XPC v5，
结尾 d000 标签后没有索引。旧 Rust 编码器多写4字节索引。
编码与解码统一读取无正文标签，测试固定116字节及空 tag body，
262 pass / 3 ignored，main cc94ec0。

同工具换装 SHA
4b27cbf437b1090735715a7d28bc3f79662578ea42d50f5fb915d36c39a263d0。
PID38454 的 CARenderServer 请求收到116字节、bits 0x80001200、
ID 0x20000000；同 TID 同时刻，原生 bootstrap_look_up 从5变到0，
返回0x403。既有调试步骤在调用前把 libxpc connection 的 state2
改到1，不能称无该步骤的自动发现通过。该 PID 的场景仍用 host
虚拟配置，CADisplay=nil，无自动 CASGetDisplays；原 Toggle
正常两帧。证据 toggle-bootstrap-port-tag-device/，签名包与
源码清单同时冻结。现有 CARenderServerGetServerPort 日志会把
符号解析失败报成0，单凭该行不能推断实际函数返回。

为区分真实函数门控与日志歧义，临时按同 cache UUID 补原生入口，
在既有直接 bootstrap 查询前后调用。没有改返回值或显示时钟。
签名包 SHA
0deed874fd16f42797ace6145e4af885d37da15fa449cc0a3cdf03b5838ebfa3
已冻结，计划取证换装至 PID39973。证据
toggle-quartz-native-port-device/，观察会话91650。

会话91650已退出0。PID39973 的 UUID 限定函数地址非空，真实
CARenderServerGetServerPort 在查找前为0。旧探针把 libxpc
state2 恢复为1后，显式 bootstrap_look_up 成功，函数随后的
真实调用也经第二次 204 字节 bootstrap RPC 返回0x403。证明
QuartzCore getter 可接受新回复。仍未观察到后续自动0x9d27，
场景实际走1272×2860、3.5倍、60Hz虚拟配置，CADisplay=nil。
有效帧1、2分别在21:56:12.667和21:56:15.314。相同 PID 短点后
phase0命中 _UILiquidLensView，计数帧3、posted/consumed=4/2、
pendingTouches=1，无 valueChanged，进程仍在。证据
toggle-quartz-native-port-device/short-tap-state.log。
本轮 probe 插入和额外日志均撤回，仅冻结签名包保留该诊断行为。
截止空间9.9GiB，仍用绝对路径限制生成目录和签名包。

下一步追启动期 libxpc pipe state2 的首次转换，关联原始 Mach
返回码及首次 CADisplay 枚举。证据显示两个独立问题仍待解。
真实 getter 的端口已可用，但晚于诊断恢复，不能推出 QuartzCore
曾在端口可用时重新枚举。先验证首次枚举到达顺序，再实现真实
时序及 scene 配置。不要用私有调度器时间槽的写入伪造验收。

## 启动期通知 check-in 与原生首次枚举

开始 PID39973 在线，main 未切工作树，可用9.9GiB。临时在 UUID
限定的主线程 Mach 回调内观察 libxpc pipe state 与 QuartzCore
首次枚举位，最多4096次，读取真实 guest 内存，不改两个标志。
基准签名 SHA
b7ba7b8b2f8cf06849ab565e29014077c389f25f19c8dc58d40f5e13cab4c199
冷启 PID42269，保留 toggle-bootstrap-startup-trace-device/bootstrap.log。

index12 的通知中心 bootstrap RPC 成功；随后向存活端口0x1003
发送0x3ff/0x404共六次，全部得到 MACH_SEND_INVALID_DEST。
index20 首次观察到 pipe state2，枚举位仍为0。index3632 才首次
观察到枚举位1，上一调用是0x3f4注册 check，仍为
MACH_SEND_INVALID_DEST。此顺序确定失败发生在首次显示枚举前，
仅有时间相邻尚不能单独证明哪条指令写了 state2。随后旧调试恢复
经 bootstrap 查到0x403，但已晚于首次枚举。该包原 Toggle 两帧
通过。手机未因观察结束而重启。

参考 Apple [Libnotify 固定源码](https://github.com/apple-oss-distributions/Libnotify/tree/715d461778f6b93c821d99390a0078bd6f6d8c04)。
下载小体积 notify_ipc.defs 与 notify_client.c，以 Xcode 自带 MIG
生成用户端和服务端文件。0x3ff=1023、0x404=1028，两种 check-in
请求都只含24字节头，成功回复48字节，依次为 NDR、RetCode、
version、server_pid、status。0x3f4=1012 是 register_check_2。
未拷贝完整上游树，未加入另一个 daemon。

主线 82a954e 提供 check-in 和明确 MIG 错误。含暂时删除旧 state
覆写的签名包 713b3380… 冷启 PID44555，主线程止于首次枚举前，
有效帧0。CLI collect 在同 PID 取证，compat-report 尚未写出，14秒
观察超时而保留 runtime.log。日志中 guest 真实终态 signal5，
libdispatch cache+0x2eb13830，错误0x2d，syscall374。反汇编及字符串
确认 Unexpected error from kevent。填 guest PID 触发 Libnotify
给独立 daemon 使用的进程退出监听，这是首版 check-in 的错误。
源码允许 server_pid=0，此处确实无独立通知 daemon。后续候选使用0，
真实注册仍返回 MIG_BAD_ID。Rust 263 pass / 3 ignored。

同 UUID QuartzCore query_displays 的主屏选择分支调用
-name 与 -hasPrefix:，从 cache 的 CFString rebase 验得允许
Internal/LCD 前缀。列表内屏改用 Internal，设备描述字符串不动。
文件 toggle-update-cycle/query-displays-selector/。
两项修正提交 main aa59b44。构建间磁盘瞬降到8GiB附近时未降低
保护阈值；仅只读扫描历史大文件，五组约60MiB重复，不值得改旧证据。
外部空间回升后按原 9GiB起始、8GiB硬底线继续小包构建。

PID46883 冷启签名包
dfeb56af2abcb23b0b1bd5369046d8a82eba566631b8f25e7e3e19cc2ac3a8c1，
冻结候选未执行旧调试 state 覆写。首帧22:08:35.463，持续第二帧
22:08:38.559。0x3ff 真实 Mach 返回0，继达0x401 common port，
目前仅有 MIG_BAD_ID。index19 仍为state1，index20 仍变为state2，
此时前一事务是0x401而且 Mach rc=0。故之前错误投递的 notify
check-in 并非 state2 的充分解释，不盲目补全部 notify 注册。
0x3f4 后续的 vector+同时发收仍另有传输缺口。首次枚举位在
index3632才变1，没有自动0x9d27。无修复探针下 bootstrap
lookup 返回十六进制0x20，FBS仍用虚拟配置且 CADisplay=nil。
见 toggle-in-process-notify-device/bootstrap.log。

在同 UUID libxpc 文本段扫描显式写2的 pipe 槽，记录四处候选，
内含 __xpc_pipe_routine、__xpc_pipe_simpleroutine、
_xpc_pipe_routine_forward。另一处属于 listener 类型。尚未证明
执行的是这些指令中的哪一条，也未排除 pipe 指针被替换。下一次
冷启追踪原指针/新指针及 index19→20 间其他 syscall 和 worker，
不要把这一顺序当作因果链。相关原始切片、状态赋值点反汇编与符号
在 toggle-in-process-notify-device/。临时 trace 已撤回；工作树
恢复预先存在的调试语句，冻结包仍包含不写 state 的对照版本。

同 PID 的短点(945,973)送达 _UILiquidLensView 的 Down，帧3，
posted/consumed=4/2，pendingTouches=1，无值回调，guest 仍活。
保存 short-tap-state.log，手机留 PID46883。联合验收仍未通过。
终态磁盘约7.6GiB，低于8GiB保护线，保留当前 HSP 和原始日志。

## 启动期 pipe 身份取证与磁盘回收

开始时 PID46883 在线，main 无换 worktree。系统可用空间最低约6.2GiB。
确认现行和恢复目录的 cache-data.pack 均为2329690112字节，SHA-256
完全一致；通过 clonefile(2) 复核后原子替换恢复目录的文件句柄，
路径、权限、mtime 和内容均保留，实际可用空间基本未增加。两个
同大小 signed HSP 的 SHA 不同，均原样保留。

只回收旧 SpringBoard 实验的三份生成 shard ELF。当前签名 HSP、
源码和映射清单原样保留。逐段读签名包内对应的三个 ZIP 条目，
确认 shard2 完全相同，shard0 和 shard1 分别仅差104和4字节。
保留精确差异后，独立流式重建三份输出并校验原 SHA-256，
成功后才退役本地重复生成物。磁盘约从6.4GiB升到10.6GiB。
证据及恢复工具在 toggle-bootstrap-pipe-identity/，文件名
springboard-shard-delta.json、springboard-shard-restore-verification.log
和 springboard-shard-delta.py。恢复流程见 SpringBoard 专题。

在原启动探针上扩展观测，读取 libxpc pipe 指针和状态，记录首次
进入 state2 之前最后12条真实 trap，含非 Mach 与 worker；缓存
UUID 保护并限制单线程的开机窗口。候选仍撤掉旧状态覆写，功能源码
沿用 main。签名 SHA
9cd6bf733ad42eda76cfc7d5d0d495b1c570795bec00ffa6720a7f03448cac4d，
构建、安装路径及源码清单保留。命令行正常启动原 Toggle，观察会话
22121，证据 toggle-bootstrap-pipe-identity/pipe-startup.log。

会话22121退出0。PID50195 的主线程和 worker 读取到同一个 pipe
0x61d8995340，前后指针不变。worker TID50485 的第497条 trap 送
44字节 RPC 0x40000388 到0x503，回 MACH_SEND_INVALID_DEST。
下一条 trap 已读到 state2，主线程稍后才观察到变化。这解释了
上一轮主线程跟踪为何把最近一次 notify 事务误当作相邻原因。
冷启两帧通过，无旧 state 覆写。

实用 cache 的 libxpc 反汇编将904定位到
_xpc_user_sessions_info_routine，回复读取 enabled、foreground_uid、
session_uid。macOS 27.0.1 上尝试调用同导出符号，Apple 实现在发
Mach 消息之前进入 _xpc_api_misuse，不能用作该 iOS 操作的成功
参考。保留 mac-native-user-sessions.log；回复按目标 cache 消费
契约只报告 enabled=false。当前 compat guest 无 launchd 管理的
多用户会话，不填没有来源的 UID。只接受本地 bootstrap 端口上的
已见空字典请求，返回原生 pipe reply ID，保持接收端健康。Rust
264 pass / 3 ignored，main 26b82c0。样本 SDK、cache、原 guest
与安装入口不变，冻结候选
3d06c956a8db4e2b661cc2333d3f1bbb3e1f0c999a00a943567d61ac5299518e，
观察会话16737，证据 toggle-bootstrap-user-sessions-device/。

会话16737观察超时，有同 PID51976 的明确阶段证据，未把超时当
成崩溃。原生0x40000388不再得到 INVALID_DEST，先返回
MACH_RCV_TOO_LARGE，随后重试超时。shared pipe 保持 state1 至
首次枚举。首次自动0x9d27使用 nativePort0x403 并获56字节回复
0x9d8b，之前必须显式走本地端口。UIKit 集成继续发0x9d28和0x9d29，
仍收36字节 MIG错误；异常为原生 UIWindowScene 不接受 nil
displayConfiguration。真实句柄仍 running，window=0，validFrame=0，
故这份自动发现候选是出帧回归，不能用作已恢复基线。保留
toggle-bootstrap-user-sessions-device/retained-state.log。

对照仓库 XNU osfmk/ipc/mach_msg.c，MACH_RCV_LARGE 必须保持
消息在队列并在接收缓冲头回写不含 trailer 的 msgh_size。为已排队
的标量服务回复补该契约，同时遵循 identity/stack 选项。实际
IPC单测覆盖44字节接收、报告60字节、以112字节重收及合法XPC
布尔正文字段。264 pass / 3 ignored，main 7ecb920。固化带精确
重收选项日志的签名包
f8adf87b13d5ecd6083d2501a1197117fc9ad72343c2fff561c61143dba57d55，
观察会话10690，证据 toggle-bootstrap-large-reply-device/。

0x9d28 已对齐 QuartzCore __CASGetDisplayInfo 和 __XGetDisplayInfo。
原 request 36字节，成功 client 期待复杂 reply、6 descriptors、
消息本体在520至1096字节范围。现有固定512字节队列也不足以承载
其成功 reply。将回复正文和每个描述符与实际 host 几何/时序对齐
后再接入；当前只获得静态契约，不能说显示详情或动画已恢复。
相关反汇编见 toggle-bootstrap-user-sessions-device/。

会话10690退出0，表示捕获失败证据。PID53721 原生短接收44字节后
确实读到60并按112（含52字节 audit trailer）重收，重收选项
0x403110202、a2=0x3c00131513。即使只收，libxpc 仍保留原发送
header 的 bits 和新 msgh_size。旧 Rust 过早要求 a2=0，误报
MACH_RCV_TIMED_OUT。改为仅用 scalar 的接收标志判定，vector
仍校验数量；同一回归单测用精确选项和参数，264 pass / 3 ignored。
main 3ad2186。独立签名 SHA
a82ac60d622a8fee12924ae75e3eee1b767b431374694904829a2f434d473b04
在 PID54900 的真实112字节重收返回0，再次自动查询0x9d27
并收到56字节成功回复。证据 toggle-bootstrap-receive-retry-device/
display-startup.log。probe 只在合并 send/receive 时打印回复头，
所以重收成功行的 reply=0/size=0 是日志未读取，并非回复为空。

0x9d29 已由 client 的40333回复检查、函数符号
edr_state_for_display 和 _XGetDisplayEDRState 服务端布局交叉
确认。成功 client 期待56字节 complex、一个发送权和共享状态
映射；不可用时目前返回 MIG 错误。反汇编保留
toggle-bootstrap-large-reply-device/cas-display-edr-*/。
PID54900 仍重复发两种属性请求，UIKit 同样报告 nil
displayConfiguration，window=0、validFrameCount=0。手机现场
保持运行，无触摸验收。实验日志和冻结源码保留，临时 native probe
和对旧覆写的实验性禁用均从工作树撤回。目标继续，待完成真实
DisplayInfo、EDR/时序及有效 FBS scene 配置。当前空间约11GiB。

## 场景显示配置：窗口与首帧恢复（23:59）

目标：UIKit 报 `Providing a UIWindowScene with a nil displayConfiguration`
导致 Toggle 无法建窗。本轮尝试把真实屏幕参数送进场景，而不是先补
0x9d28 的 MIG 回复。

失败路径（均在同一伪场景上实测，脚本各自单独捕获信号）：

- 直接对 `[FBSScene settings]` 调 `setDisplayConfiguration:`：故障，
  快照不可变。
- `mutableCopy` 后 `[FBSScene updateSettings:]`：`UIMutableApplicationSceneSettings`
  设置成功，但 updateSettings 故障（伪场景无 host 连接）。
- `FBSMutableSceneParameters` + `setDisplay:` + `[FBSScene configureParameters:]`：
  setter 存在，configureParameters 仍故障。

可行路径：`FBSSettings` 的 `_mutable` 实例变量存在（`class_copyIvarList`
按名查找，`_ivar_getOffset` 取偏移）。把该字节置 1 后，对**当前** settings
快照调用 `setDisplayConfiguration:` 成功，随后 `displayConfiguration`
读回 0x61dadb8200。生成的配置来自
`_virtualDisplayConfigurationWithIdentifier:` +
`_copyWithOverrideSize:scale:refreshRate:`，像素 1272×2860、scale 3.5、
60Hz、`CADisplay=nil`。

关键补充：把**同一个** FBSDisplayConfiguration 对象同时设到
`UIScreen.mainScreen`，`traitCollection` 非空且 `same=1`。
`Missing screen trait collection for window scene` 消失。

实测结果（PID 44296，签名 HSP SHA
`9774e0d19651468f169bdf2df8595a921aafa02ed8d36274f0fe29e54798e0fc`）：

- `Final window: 0x61da210930`，HostingView 挂接成功，
  rootVC=`ComponentMatrix.FixtureController`，windowScene 为
  `NSKVONotifying_UIWindowScene`，几何 363.428558×817.142883。
- 首帧：序号 1、`guest-layer-snapshot`、1272×2860、
  hash `0x1c8d378ee809a3e5`、presented=true。
- 截图可见红色顶栏、Enable 文本、关闭态 Toggle。
- `uitest uiInput click 363 367`（逻辑坐标，非物理 945,973）
  触发 `valueChanged isOn:true`，sequence 11。

未通过：点击后**没有第二帧**，截图与点击前逐像素相同，说明状态变了但
SwiftUI 内容未重绘；`CADisplay` 仍为 nil，因为 `__XGetDisplayInfo`
(0x9d28) 仍返回 36 字节 MIG 错误，CADisplay 由 0x9d27 建立但几何为
0×0（`initWithCADisplay:` 得到 pixels=0.0×0.0、rate=0.0，未采用）。
因此过渡动画、圆角、滑块居中、Liquid Glass、两次冷启动各十次切换均
未验收。EDR 0x9d29 同样未实现。

下一步：按 `__CASGetDisplayInfo` 客户端反汇编（回复必须 complex、
6 个 descriptor、body 520–1096 字节、body 尺寸随 OOL 长度变化）补
0x9d28，让 CADisplay 带真实几何与刷新率，再验证第二帧与动画。

证据：`artifacts/navigation-20261120/scene-shared-display-device/`，
含 install/launch、`scene.log`、`scene2.log`、`app.log`、
`frames-on.log`、`after-tap.log`、`frame1.jpeg`、`on.jpeg`。
临时探针与 `_mutable` 写入均为实验候选，未提交。
