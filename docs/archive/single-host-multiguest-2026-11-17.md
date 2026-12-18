# 单宿主多guest续研 2026-11-17

## 当前边界与工作区

目标保持active：同PID两个真实UIKit guest，后台计时/网络继续，输入/状态/
生命周期隔离，保持图形基线。仅网络完成不能替代完整goal。
main工作区/Users/oboard/Development/Harmonios，开始时39d8634、工作树干净；
上轮修改已被提交，不覆盖或reset。保留8GiB，开始约12GiB可用。
上轮属实质进展：修复native语言数组Darwin变参ABI，Counter viewDidLoad
可完成，真实HTTP已收发。详见11月16日专题最后部分及language-array-fixed/。

## 双Counter结果与隔夜收据

system-font-dual-http/observation/已终态，145秒观察实际143.48秒。
同host PID59559：A handle1000/root60044，B handle1001/root60557。
start-B时A网络3；B完成出帧后return-A时A网络1560、B20；最终B1640。
两surface最后A可见/B后台，各2帧。计时均0，输入未验证，不是全验收PASS。
UIFont枚举原钩子将User=0当System；iPhoneOS27 SDK CTFont.h确认System=2，
上轮已修正。此次截图仍需目视核查，不能仅凭枚举正确就称缺字修复。
language-array-fixed旧包（枚举修改前）的ContentB控制PID56551通过，
38.996秒同hash；不冒称最新枚举/采样包已做相同控制。

11月17日设备仍是原PID59559，两原root TID还存在，保存process/root stat与
ManagedGuestState在main artifacts/multiguest-20261117/。之后有意aa force-stop
停止测试负载；不是崩溃、不是native stop/join或暂停goal。旧server PID92354
确认command为本实验脚本后SIGINT结束，避免继续积累日志和消耗手机资源。

旧HTTP收据314890723字节，gzip level1后31805598字节；压缩前SHA与解压流
SHA相等才移除重复原文件。完整原字节仍在11月16日目录的
`dualcounter-http-receipts.jsonl.gz`；哈希及摘要在11月17日
`http-archive-and-summary.json`。流式解析无全量读入。手机收据A1047327条、
B1039999条，末次ticks都0。该文件跨多次实验，不能把全部A记录归给同一run；
同PID隔夜存活由独立设备ps与原root TID补证。摘要保存前台切换后的记录。

首轮归档统计用单行json.loads失败：旧ThreadingHTTPServer print的JSON和
newline会在请求线程间交错，149284行含相邻JSON。用raw_decode连续解析，
没有malformed fragment；不改写原始收据，最初失败保留工具输出。
服务端增加emit锁，JSON/newline一起写；默认max-seconds600（可选1..3600），
启动检查8GiB余量，结束关闭server，避免无人看守的长期实验积累。新的
localhost并发/自动停止自测不当作phone证据。之后设备实验使用独立新日志。

## 定位主循环，而非以root CPU代替NSTimer

Counter已完成view-ready且HTTP继续，但NSTimer无tick。makeKeyAndVisible
路径的新trap字符串经cache-read确认：BUG IN CLIENT OF LIBDISPATCH:
trying to lock recursively。栈经BackBoardServices的dispatch_once路径；
不能仅据此认定是scene注入或线程身份冲突，尚需原root运行现场。

给managed会话补非阻塞根线程采样，复用已有samplePc/Lr/Sp/Fp计数：
信号处理器从当前线程GuestSessionScope选择session，不再用单个全局owner
归属。验证rootTid；固定16帧/1MiB SP范围，用process_vm_readv内核读取FP链，
避免调用可能拿锁的guest copy helper。采样signal只安装一次，pin模块，
拒绝其他handler替换；不随一个guest退出恢复全局handler。
原private诊断入口继续保留。状态含sequence一致性标志，异步读到半份快照
不能用来下结论。采样是诊断，不投递或伪造timer事件；设备验证尚待做。


### 采样首轮与可见文字复核

root-sampler/observation/ PID22178两guest同PID启动/出帧/切换；采样
sampleError=0、sampleConsistent=true且两边sampleCount独立递增。每次
信号只采当前GuestSessionScope，固定FP链，有sequence标记拒绝半份快照。
还没有据样本下计时根因结论。HDC读取/proc/22178/maps被系统拒绝
Operation not permitted，未尝试提权或假定映射，改为进程内dladdr输出
原PC所属native module/ELF offset；该版本已构建，尚待下一次设备运行。

已目视root-sampler/observation/screen.jpeg：Guest A标题、Timer/HTTP/Clicks
正文都可读，UIFontSystem=2修复原缺字方框；按钮Add one click字形存在
垂直方向异常，不能称整个文字渲染正确。画面HTTP0/0是最后静态label，
真实网络成功数来自guest/服务端收据；不能用静态label否定网络或冒称画面更新。

input-a/先用aa start恢复已安装A前台、CLI截图并确认Guest A屏幕，再使用
uitest uiInput help确认语法，点击像素(600,1150)，落在已观察按钮矩形内。
CLI返回No Error只是宿主注入成功，正在同PID observe-existing16秒收集
原guest click/state/screenshot；它本身不是guest action通过。期望只加1，
B保持不变。没有换包/冷启动或用宿主变量替代guest状态。


### 一次点击触发两次，以及修复验证中

input-a/这次真实Down/Up各一条，HarmoniosTouch原日志可核对，没有重复
宿主Up。独立HTTP收据A clicks由0变2，input-a/result.json明确false。
B点击前记录0，但当时没有点击后的B新收据，不能以旧B记录证明事件后
状态不变。第一轮未取得click console因为128条guest日志额度已耗尽；
以原guest发出的HTTP query作为计数证据，不把缺日志当未执行。

DispatchPendingTouches在给UIButton投递touchesEnded后又显式调用
sendActionsForControlEvents:touchUpInside，重复了正常UIControl tracking。
移除这次按钮显式action。并将phase4取消路由touchesCancelled而非
touchesEnded（含gesture observer），避免取消语义触发点击；尚未设备
验证cancel，不把代码审查当该项设备门槛通过。其他历史事件多路径/
UISwitch/slider/table手动fallback仍在，尚不能宣称通用UIKit输入完全正确。

touch-once/冻结包包含采样module/ELF offset和按钮修正，小HSP构建通过；
同Counter输入开始新冷启动，服务端换为有时限独立http-receipts-touch-once。
正在验证单次点击恰好加1，并继续检查另一个guest的新收据，旧失败保留。


### 按钮单次修正有效，但交叉隔离门槛未通过

touch-once/ PID27014，A一次click由0→1（手机HTTP seq1525），之后B
同一宿主启动、出帧。B一次click也由0→1（HTTP seq1743）。但要求B点击后
A的新收据仍为1时失败：A没有新收据。原click-B-result.json明确false，
不修改为PASS，也不以先前A=1替代新证据。

进一步读原同PID状态：A handle1000/root27338在B开始后finished=true，
status=dyld-execution-fault，stopRequested=false；并非观察超时或猜测停止。
两APP各单次click虽已验证，双APP持续运行/交叉输入隔离仍未通过。
新增RT采样会打断native syscall，原handler未保存errno且未SA_RESTART，
可能干扰真实guest，尚未证明是本次根因。旧无采样隔夜两原root stat均
存在，不能把新增诊断导致的可能回归忽略。修改为：getGuestSessionState
默认只读，无信号；显式第二参数true才请求采样。保留errno与SA_RESTART，
但显式采样的长期无扰动性尚未验证，不当作已完成。原UI一参数调用无需
升级feature即可停止采样。类型声明同步，frames API仍可一参数读取。

root终止结果原来仅序列化status，无法核对fault。新增terminalSignal/
terminalFaultPc/terminalFaultAddress，并在根结束时一次记录最多2048字节
原result.detail；避免用最后一次采样（可能已过时）当作最终故障PC。
设备/lib/ld-musl-aarch64.so.1已只读接收到证据目录（约2.2MiB）；原采样
PC offset0xb8dfc只对应syscall返回点，不能直接断言futex/事件循环或根因。
/proc maps拒绝后没有提权，补dladdr只用于native代码归属，Apple私有alias
依旧需要cache/target偏移对照。下一次以默认无采样对照双App持久性。


## 默认无采样对照与Mach timer协议缺口

no-sampling-control/ PID35712，sampleRequested=false/sampleCount=0。B真实
出帧/HTTP后再保持前台30.84秒才return-A（A1720/B740），避免只观察B启动
期间的短暂后台。180秒仍两root running。A一次点击，点击后手机新收据
A clicks1/B0，交叉检查通过；相关时间/原收据在click-A-result.json。

点击B那一步恰好在600秒测试server结束后，after为空，原click-B-result
明确false。检查server stopped timeNs1794901858904223000早于点击时间，
所以不是据空收据认定guest停止。仅重启服务端，没有重装/重启手机宿主；
reconnect日志重新取得A clicks1、B clicks1的新手机收据。补充文件
click-B-reconnection-result.json保留原false引用，不能改写首轮失败。
新的证据表明两个点击计数互不串扰；完整计时/原生lifecycle尚未通过。

### timer接收单测先红后绿（设备待验）

源码发现receive_timer_once只匹配接收名本身是timer，未检查port set成员；
vector receive还完全绕过timer。消息把timer port放remote而local=0，
未写标准trailer。原直接timer单测也照这个错误字段断言，因此旧绿不代表
CFRunLoop能用，现已按实际Mach接收协议校准。

参考本地external_refs/darwin-xnu HEAD2ff845c2e033bd0ff64b5b6aa6063a1f8f65aa32
（remote apple/darwin-xnu）：osfmk/kern/mk_timer.c 发送48字节ID0消息；
ipc/ipc_kmsg.c:4926 copyout将dest放msgh_local_port、reply放remote，bits相应
交换；mach/message.h定义kernel security token {0,1}、audit token全0。
Apple公开CF源码也通过port set等待并读local port识别timer，作为架构
参考，不冒称其版本等于iOS27：
https://github.com/apple-oss-distributions/CF/blob/main/CFRunLoop.c
https://github.com/apple/darwin-xnu/blob/2ff845c2e033bd0ff64b5b6aa6063a1f8f65aa32/osfmk/kern/mk_timer.c

新增mach_timer_port_set_delivery_preserves_members_and_overwrite_buffers：
先在未改实现时运行，None != Some(0)明确失败，mach-timer-portset-before.log。
修正后与原直接timer测试共2个通过。测试校验set只接自己到期成员、保留
成员关系、不消费其他set的timer、remote=0/local=timer、kernel trailer，
vector overwrite写正确目标，短buffer/坏地址不撤销timer，成功后仅投递一次。

实现逐个扫描4个成员位图中的实际成员，选最早到期timer，无host分配/
定时器/人工tick；按guest单调时钟到期才写消息，copyout成功才撤销timer。
复用普通与vector接收布局和trailer，新增Kernel sender来源。
主机测试复用唯一artifacts/host-tools-target（已有指向stable缓存的链接），
CARGO_PROFILE_DEV_DEBUG=0；首次runtime test补编依赖，空间仍>8GiB。
正在跑XPC/Mach/ports相关测试并构建小HSP，不重建巨大cache。真正NSTimer
是否推进仍需新包设备验收，不能只凭单测称这就是唯一根因。


### 实际NSTimer后台门槛通过，仍有显示/输入边界

XPC相关11 passed/1 ignored，Mach Space7 passed，Darwin ports10 passed；
不是完整runtime测试全绿，既有ignored保留。新小HSP构建38.757秒，Rust
archive哈希已写mach-timer-portset/inputs.json，Metal/cache未改。
同包ContentB设备控制PID44866，37.56秒原hash0x194bab7ffe1a76a5出帧。

mach-timer-portset/observation/ PID46979：A1000/root47522、B1001/root48127，
148.74秒观察均running。原Counter NSTimer真实执行，最终A111ticks/B69；
guest已校验HTTP成功数A223/B146。Mac新收据独立证明：B完成出帧/HTTP并
保持前台后，A后台30.105秒ticks46→76、seq95→159；切回A后B后台
31.149秒ticks35→66、seq76→142。background-timer-http-result.json为true，
仅指后台timer+HTTP子门槛，不是完整goal PASS。没使用host timer代替。

随后同PID延长运行并新开有时限server（不重启guest）。A单次输入后新收据
A ticks867/clicks1，B ticks829/clicks0，click-A-result.json=true；这表明原
NSTimer在约14分钟后仍继续。B切回前台再单次点击时没有取得B新收据，
只有A ticks930/clicks1；click-B-result.json=false。同PID后续state两根均
running/finished=false，不得由这个原子状态声称B实际业务仍推进。尚需定位
B卡住的是触摸路径、主循环还是worker，不能沿用旧包的单次输入通过结论。
`processdump --help`在设备Permission denied，未提权或猜栈。

画面确有另一处缺口：live-A.jpeg显示Timer77/HTTP159，而当时guest已远超
111tick；显示只在启动、切换、输入等已有snapshot触发点刷新，后台业务
计时恢复不等于前台持续画面更新。before-input-B还显示旧缓存0，不能把
截图当当前业务状态。按钮文字仍倒置。Native触摸还可在任意TSD trap重入
UIKit；这是需审计的风险点，不以源码推断当作本轮B卡住的已证实根因。

下一步应把输入、生命周期和脏帧处理放到guest自己的CFRunLoop事件源/
observer上，避免任意TSD中重入；采用真实guest timer/事件驱动的提交。
先处理renderer资源：hm_ca_renderer_render_layer仍沿用一次性ObjectCleanup
（析构不释放），每次新建texture/queue/CARenderer/fence；不能直接拿它做
每秒循环，否则会积累GPU/guest对象。需要可复用的每session render target，
并让frame history有界且保住首帧/真实更新证据，再做连续画面与生命周期
验收。上述是下一步待实现，不写成已完成。

无采样旧包双Counter的同运行PSS单点633872KiB（约619.02MiB），含host、
GPU、字体和缓存；原文memory-two-counter.log保留，没有本次单App对照，
不能据此计算增量或宣称长期上限。timer新包另保存memory-two-counter.log。


## 提交与可恢复检查点

main已提交9cc3d0b（单次按钮action）、0bdd5b5（真实Mach timer接收）、
840410d（默认只读、显式采样与终态证据）。当前检查点
artifacts/multiguest-20261117/mach-timer-portset/stage-manifest.json记录HSP、
Rust归档和source hash、验收范围；两份原entitled Counter IPA已小型APFS
clone到同目录guest-inputs，exe SHA未改，不依赖stable路径才能取得输入。
旧10/10基线另保留；当前包只有ContentB1/1控制，不能改写成新10/10。

恢复单App出帧控制（有意force-stop宿主；每次选新output，别覆盖旧证据）：
python3 tools/verify_private_guest_frame.py --device 10.0.0.140:37269 \
  --managed --output artifacts/multiguest-20261117/restore-unique \
  --runtime-hsp artifacts/multiguest-20261117/mach-timer-portset/runtime-1000041.hsp \
  --guest-hap artifacts/multiguest-20261116/two-managed-contentb-1000041.hap

双App实验先独立终端启动server.py --max-seconds 600（日志用新文件），
另一终端运行tools/observe_dualcounter.py --device 10.0.0.140:37269 \
  --seconds 150 --start-second --output <新的证据目录>。
该脚本不安装runtime，前提是核对并安装上述冻结runtime；小A/B HAP路径
由packages.json审计，固定bundle/version1000041，不重打cache。
server到时结束后没有收据时先查stopped事件；可仅重启server取原guest
新收据，不要因观察超时重启手机App。这样保留真实状态与失败证据。


## main提交核对与帧历史空间上限

用户再次要求提交重大进展并在main工作。核对pwd、git status与worktree list：
实际研发目录/Users/oboard/Development/Harmonios，分支main，HEAD d03f247，
提交前领先origin/main四个提交。stable/recovery worktree仅保留历史对照，
没有切回或删除；本次仅命令行操作，不需要computer use。已验证的按钮、
Mach timer、默认无采样、观察工具进展分别提交9cc3d0b/0bdd5b5/840410d/d03f247。

尚未提交的frame_diagnostics改动本次完成主机验证后提交。原validFrameHistory
vector无界，连续帧会持续积累元数据；现改为最多4096条详细有效帧，加固定
64个session累计摘要，最近展示记录仍最多64条，不存像素副本。全程与各guest
首/第二/最新帧、hash、累计数量和内容变化独立保留，不因别的guest刷新淘汰。
非零checkpoint查询若已丢失区间，返回historyComplete=false及零计数，避免
以残缺区间作通过证据；session自己的淘汰序号独立，不被其他guest误伤。
摘要身份槽用尽时不再分配，未知身份的全程查询保守标不完整。未改变现有
replayed帧统计语义，不借此声称已有真正新绘制或连续显示。

验证命令（main目录，生成的小二进制和日志留artifacts、不提交）：
clang++ -std=c++17 -pthread -Wall -Wextra -Werror -Inative/graphics \
  tests/native_frame_diagnostics.cpp native/graphics/frame_diagnostics.cpp \
  native/platform/execution_probe/session_state.cpp -o artifacts/native-frame-diagnostics-test
artifacts/native-frame-diagnostics-test > artifacts/multiguest-20261117/frame-history-bounded-test.log

退出码0。原有像素/身份/透明度/重放/JSON测试与新增5002帧测试全部通过，
覆盖4096/64上限、A首帧被B大量刷新淘汰后仍保留完整摘要、旧区间不完整、
近期区间完整、A区间不被B淘汰误伤、reset清空。此次未重建/安装HSP，最新
设备证据仍属于mach-timer-portset冻结包，不扩大该包验收范围。
磁盘df约11GiB可用，高于8GiB保留线；没有清理基线/固件/签名证据，没有
重复构建cache或推送远程。当前完整goal仍active。


## 主RunLoop事件源首次实现（设备验收进行中）

继续main（起点e53fb83），前轮为实际代码/测试/提交进展，goal未缩小。
检查发现触摸仍在任意TSD/lock trap和系统调用出口改PC重入UIKit。新增
scene_events.cpp，用本机iPhoneOS SDK的公开CFMachPort/CFRunLoop声明：
在原guest主线程注册source，callback核对TLS session、rootTid、消息ID和stop，
仅在正常CF事件边界调用DispatchPendingTouches。managed成功安装source后
关闭三处任意trap触摸注入；legacy与source失败时的旧行为暂保留。

Rust每Process绑定一个该guest自己的receive port；固定原子generation合并
唤醒，独立于8条普通消息FIFO，不按触摸次数分配。仅匹配该端口或包含它的
portset，24字节接收header包含local port，复用scalar/vector布局和trailer；
copyout成功才确认generation，投递期间新post不会被确认旧generation抹掉。
source/port/context随目前保留的managed owner存活，关闭回收仍未验收，
没有在host析构线程强行CFRelease。callback不循环InspectWindow，避免
重复分配当前一次性GPU资源；持续显示问题本步仍未解决。

主机定向测试首次命令exit101；随后修正错误地址测试（0会被布局层先拒绝，
改为8190触发真实copyout越界）后通过。首次重定向日志被第二次命令覆盖，
这是记录缺口，不伪造原始失败日志；今后复跑使用独立文件名。
scene-event-transport-test.log覆盖10000次post合并一次、短buffer/坏地址
不消费、只收自己的portset、重复注册、拒绝换端口、transport占用时post、
两guest同名端口独立、stop后拒绝post。相关XPC12 passed/1既有ignored，
日志scene-events-xpc-tests.log，非全部runtime测试。

小HSP构建15.175秒成功（已有格式/toolchain警告未改），没有重建cache。
冻结scene-events-first/runtime-1000041.hsp和stage-manifest.json；源码含
未提交改动，不能仅凭baseCommit恢复。新ContentB控制PID4826，38.85秒
hash0x194bab7ffe1a76a5，sourceReady=true/callback0/wrongOwner0：仅注册
不是输入验收。随后有意停止该控制，安装原Counter A/B，bounded600秒
server与155秒observer开始同PID6223实验，具体结论需待观察完成。


### 首包正常事件回调输入通过，最终包复验进行中

scene-events-first/input-rounds/result.json，PID6223未重启，A→B→A→B四次
真实uitest点击(600,1150)通过。独立手机HTTP新收据最终A clicks2/B2，
每次目标恰+1、另一guest不变，两边ticks各再+2以上、seq继续，root仍running。
source callback各4次、wrongOwner均0；不是手动调用UIButton action或host
计数。新增tools/verify_dualcounter_input.py，要求同PID、两端新收据、timer
推进、source ready/归属/可见性，保存每次输入前后状态；不安装或重启。
不把这个子门槛称为连续显示或完整goal通过。

独立background-timer-http-result.json：A后台31.66秒ticks+31，B后台
61.61秒ticks+61。第一次派生分析误把输入切换后的全部收据也算B后台；
已立即拒绝并保存background-analysis-rejected.json（passed=false及原因），
纠正B窗口终点为首次A点击，此前没有B再次前台动作。不修改原手机收据。

代码审阅补上source发布与UI队列生产者共用锁，防止安装临界时选择旧wake
后被清掉的竞态。新增copyout内再次post的generation测试，以及vector
独立overwrite目的地测试。最终XPC13 passed/1既有ignored，日志
scene-events-final-xpc-tests.log。最终小HSP构建10.820秒成功；冻结到
scene-events-final/，正在安装后重新做ContentB控制及原A/B输入验收。
首包和最终包区分，不把首包设备通过直接归给最终包。

旧bounded server在最终包有意安装（已经停止旧宿主）时，通过lsof/ps确认
89258属于本实验server，SIGINT清洁结束，返回0；随后启动新的600秒server，
日志保存在final目录，避免验收中途撞上旧server期限。没有因观察超时
重启guest，没有删除或覆盖first手机证据。仍约12GiB可用。


### 发布锁版本设备通过与统一触摸入口复核

scene-events-final/小包ContentB控制PID11576，38.12秒同hash出帧，1/1。
同包双Counter PID13072，A/B root13668/14156，后台窗口A31.58秒ticks+30、
B46.46秒ticks+46，独立收据与窗口起止已保存。交叉输入5轮共10次全部通过，
最终新收据A ticks168/clicks5、B ticks120/clicks5，seq347/238；每步新收据
双端ticks再+2以上、目标click恰+1、另一端不变，同一host未重启。
输入后截图screen-after-input.jpeg仍是旧画面：B Timer119/HTTP233/Clicks4，
并非最新业务Clicks5；按钮文字仍倒置，不能把输入业务通过写成显示同步通过。
双App含GPU等PSS单点646674KiB（约631.52MiB），memory-during-input.log，
没有本次单App基准或长期斜率，不声称内存上限。

状态遥测还有缺口：输入末尾最新日志callbacks A10/B8，而B实际已5次点击。
AppRunner aboutToDisappear会清轮询，返回前台未统一恢复；日志可滞后，
只把它作为source注册/已观察回调归属证据，业务推进以新HTTP收据为准。
verifier已显式注明stateEvidenceScope，不用state.running替代实时业务证据。
模板遥测恢复待后续与显示/生命周期一起处理，本轮未改小feature输入。

构建后又加强了namespace单测：peer也具备有效copyout与直接同名接收端口，
避免因无写回函数或不同set名使隔离测试空通过。13 passed/1 ignored，
scene-events-namespace-xpc-tests.log。final包原始built-xpc.rs及已核对SHA、
post-build-tests-only.patch说明测试差异，生产Rust逻辑未改。

最后审计发现InspectWindow/Probe的bootstrap/geometry路径还可能遇到触摸。
新增DispatchPendingTouches统一守卫：sourceReady时仅sceneEventDispatching
允许drain。不能只禁三处trap而忽略这些旧调用入口；正在重新构建守卫包，
后续证据独立放scene-events-guarded/，不覆盖已通过的final包与记录。


### 统一守卫版设备实验

scene-events-build-guarded.log构建12.572秒成功。统一守卫版冻结目录
scene-events-guarded/（HSP、SHA、全部本次编译源码hash、固定Counter IPA
引用/cache UUID/Metal revision）；源码未继续改动。新ContentB控制PID17887，
38.03秒hash0x194bab7ffe1a76a5通过，仍1/1而不是新10/10。
有意替换runtime后，原final server98552经lsof/ps确认并SIGINT返回0；新的
600秒server独立日志在guarded目录，未覆盖原结果。随后启动155秒observer。

observer额外在A已真实出帧/HTTP、尚未启动B前保存memory-A-only.log，
B已出帧/HTTP且前台保持30秒后保存memory-two-counter.log，均hidumper
--mem同一PID。这样可记录真实Counter同次运行增量；单点仍含GPU/host/字体，
不能据此给出长期上限或将增量全归某一cache。仅增加观察，没有重启/模拟。


### 守卫版最终结果与恢复入口

当前main源码各编译文件SHA已逐一与scene-events-guarded/stage-manifest.json
核对一致。PID19044，A/B各5次共10次交叉点击全部通过；最新手机收据
A ticks174/clicks5/seq370，B ticks126/clicks5/seq251。同PID保留，没有观察
超时后重启。统一入口守卫有效，因此不会靠bootstrap/geometry路径偷偷
drain触摸；root主CFMachPort callback负责已启用source的输入。
后台timer+HTTP子门槛A32.97秒ticks+32、B53.42秒ticks+52，独立原始收据
与明确窗口在background-timer-http-result.json。fullGoalAcceptance仍false。

资源结果必须完整报告：同次PSS单A396815KiB、双App556972KiB，第二guest
增160157KiB（约156.4MiB）；十次切换/点击前561433KiB、后737335KiB，
增175902KiB（约171.8MiB）。memory-summary.json引用四份hidumper原文。
这表明本轮资源尚未稳住，但不能仅凭两点把增量全部认定为泄漏或某个对象。
源码中一次性CARenderer target/queue/renderer未释放、geometry attach仍可
重复InspectWindow，是下一步需复用并设备对照的已知分配路径；本轮没有
盲开连续snapshot来冒充持续显示。主机磁盘约11GiB，仍保留8GiB底线。

复验守卫包ContentB：使用本专题既有verify_private_guest_frame.py命令，
--runtime-hsp改为artifacts/multiguest-20261117/scene-events-guarded/runtime-1000041.hsp，
--output必须新目录。原10/10基线保留，守卫版仅ContentB1/1控制。
双Counter：先启动600秒server（新日志），安装/核对守卫HSP后运行：
python3 tools/observe_dualcounter.py --device 10.0.0.140:37269 --seconds 155 \
  --start-second --output <新目录>
observer结束后，保持同PID和server，再运行：
python3 tools/verify_dualcounter_input.py --device 10.0.0.140:37269 \
  --receipts <该server原始jsonl> --rounds 5 --output <新的输入证据目录>
输入工具不安装、不重启、不停止guest；输入结果与连续显示/lifecycle分开。
当前设备最后确认PID19044存活，server为独立600秒有时限任务；下轮先查
实际存活状态和server停止时间，不把失去收据自动判成guest死锁/退出。

下一步仍为renderer资源复用、前台真实持续绘制、原生生命周期、状态轮询
恢复、关闭join/回收及重开，再做当前完整产物重复冷启动门槛。输入UIKit
分发仍有历史sendEvent/direct touches等兼容路径，本次只证明固定UIButton
输入与guest隔离，不泛称所有UIKit控件兼容。goal保持active。


## 每guest复用CARenderer/纹理/队列（进行中）

本轮从main 3786028继续，前轮为实际代码/设备/提交进展。先核对main干净、
磁盘约11GiB、设备原PID19044存活。原guarded server有stopped收据，失去
HTTP收据不能推断guest退出。本轮有意安装新runtime控制才停止旧宿主。

新增RendererSessionState.layerTarget，root/renderer/texture/queue/context/
逻辑与像素bounds按guest保留；相同geometry渲染不重新分配target。公共
CARenderer setDestination:用于真正resize，前帧fence完成后切换并release
旧texture。接口依据本机Apple SDK QuartzCore/CARenderer.h（包含iOS可用
声明），没有猜私有resize方法。原一次性offscreen probes仍保留原路径。

每帧使用guest NSAutoreleasePool，CARenderer/root属性拥有对象，renderer/
queue/texture各自保留一次；原额外root retain与每帧ObjC fence retain移除。
fence直接使用同一Rust command queue创建/commit/wait/release，RAII保证
正常返回/错误路径释放；GPU等待释放guest gate期间不调用Apple方法。
目标进入调用时设poison，成功清除；guest signal longjmp中断后拒绝反复
新建目标，保留错误而非无限分配旁路。busy防重复渲染。新增只读原子计数
rendererCreates/textureCreates/frames/fencesCreated/fencesReleased/poison。

不能据此声称完整资源回收：facade Dealloc仍刻意不调用不兼容的Apple
私有Metal superclass析构，也未证明ObjC shell全部释放；managed owner
stop/join/detach回收仍待审计。resize/长时间连续绘制仍需设备证据。当前
尚未启用周期渲染，避免把一次初始化通过扩大为持续绘制通过。

小HSP首次构建6.558秒成功，reusable-renderer-build-first.log。既有native
renderer ownership两线程各2000次测试通过，reusable-renderer-native-isolation.log；
它不执行Apple/GPU，不能替代设备。冻结reusable-renderer-first/输入SHA。
设备ContentB PID24792，37.48秒同hash0x194bab7ffe1a76a5出帧，renderer1/
texture1/frame1，fence created1/released1、poison=false；新包仅1/1控制。
随后启动600秒独立server与155秒双Counter observer，正在做相同十次输入/
前后PSS对照；原scene-events-guarded证据不覆盖、不改写。


### 复用版两轮输入/后台/资源对照通过（非完整goal）

reusable-renderer-first/ PID27202：A后台33.247841秒ticks+33，B后台
50.15616秒ticks+50，原收据/窗口在background-timer-http-result.json。
input-rounds/与input-rounds-second/保持同一host与原Counter，每轮5次A/B
交叉、共20次点击全部通过；最终新收据A ticks282/clicks10/seq598，
B ticks234/clicks10/seq484。每步双端timer继续、目标click恰+1、另一端不变。
最新已观察每guest rendererCreates1/textureCreates1、renderFrames12、
fencesCreated12/fencesReleased12，poison=false。计数来自各自session，不
按全局hash或颜色推断归属。遥测可滞后，最新HTTP业务证据与状态快照分列。

同次PSS单A374012KiB、双App550811KiB；第一轮输入前552290KiB、后563373KiB，
增11083KiB（约10.8MiB）；第二轮后566300KiB，再增2927KiB（约2.9MiB）。
旧统一守卫版同类首轮增175902KiB（约171.8MiB）。保留所有五份hidumper
原文与memory-summary.json；这里只比较实际观察，不声称统计结论、增长
已完全消除或长期内存上限。未做resize、stop/join资源回收门槛。

冻结runtime-1000041.hsp及stage-manifest.json，源码哈希与当前提交逐项
核对。恢复命令仍用verify_private_guest_frame.py，runtime改为
artifacts/multiguest-20261117/reusable-renderer-first/runtime-1000041.hsp；
ContentB HAP仍two-managed-contentb-1000041.hap。双Counter与输入验证沿用
上节observer/input工具，server/输出用新路径，固定guest IPA未改。输入
第二轮命令只换新output，不安装/重启host。所有恢复源码与旧10/10产物保留。

下一步应在正常CFRunLoop事件/真实guest timer后调用精简绘制，复用本次
目标与输出缓冲，不反复跑InspectWindow/scene bringup（会分配context与
诊断资源）。连续帧需区分replayed和真实新画面，并与截图文字/guest业务
值对应；前台JS轮询aboutToDisappear清理后恢复也需补。上述仍未实现，
不把本次重复snapshot通过写成前台持续更新通过。goal仍active。


## 正常RunLoop阶段持续绘制首版（设备待验）

复用检查点已提交6f15244。继续在同一main接入scene_refresh.cpp，基于已建立
window/root layer作精简layout/display/transaction flush与真实CARenderer绘制，
不重跑scene bringup、不创建新的CAContext或诊断fixture。每session复用一个
最多64MiB输出缓冲，画面仍是guest真实UIView/CALayer树，不用host替代计数。

CFRunLoopObserver kCFRunLoopBeforeWaiting在原root线程注册common modes；
核对owner/rootTid/stop与重入保护。只有成功的guest Mach timer接收generation
变化，或真实input/visibility/geometry请求，才绘制；没有host周期帧ticker、
没有人为调用NSTimer回调。后台surface只保留原帧、不在observer中做GPU提交，
前台变化通过现有scene Mach source唤醒，随后更新当前内容。几何变化改走
observer，source+observer就绪时不再因它重新进入legacy scene trampoline。
普通legacy/source失败时仍保留原恢复路径，不宣称所有UIKit动画/异步UI均覆盖。

公共接口签名读本机iPhoneOS SDK CoreFoundation/CFRunLoop.h；阶段设计参考
Apple公开CFRunLoop.c：
https://github.com/apple-oss-distributions/CF/blob/main/CFRunLoop.c
这是2015公开实现，仅作架构参考，不能当成iOS27精确源码匹配。
Native每次实际present后只记录本session最近1帧，保留frame sequence/hash/
presented/replayed，避免32帧JSON超出hilog行长。每guest计数observer ready/
paints/failures；JS轮询恢复仍待补，不能只依赖旧的state日志。

Rust timer_deliveries只在timer成功copyout并cancel后增加，新增C ABI只读；
原portset/vector测试断言短buffer与错误地址不增加、两次成功接收计数为2。
连续版相关XPC13 passed/1既有ignored，continuous-first-xpc-tests.log；
不是NSTimer callback数量的主机单测证明，真正显示仍要截图/业务验收。
小HSP构建14.394秒成功，continuous-build-first.log；冻结continuous-first/，
正进行ContentB控制。新画面能力尚未设备通过，不标完整goal通过。


### 持续首版未通过截图验收，不能用新帧序号代替新内容

continuous-first/ContentB控制PID35356，37.95秒原hash通过，observerReady=true。
双Counter PID37015的正常beforeWaiting确有新提交，但连续native frame hash
保持不变。current.jpeg/ocr显示Guest A Timer0、HTTP0/1、Clicks0，独立手机
收据timer已大幅推进。display/result.json明确false，原截图/OCR/日志保留。
首轮OCR把数字0识别为O，工具数字字段首先解析失败；独立恒定hash与截图
同样表明旧内容，没有把这个false说成显示通过。后续工具仅在已知数字字段
将O/o标准化为0，保留raw OCR，仍要求timer逐次增加、落后收据<=3tick、
clicks匹配、不同原生非replayed帧hash；不会因此把静态Timer0验成持续更新。

初步代码发现精简刷新只对根layer调用displayIfNeeded。已增加遍历实际
sublayers调用各自layoutIfNeeded/displayIfNeeded（不合成host文字或计数），
构建continuous-build-display-tree.log 6.230秒成功。新包与源码SHA独立冻结
continuous-display-tree/，正安装后做ContentB及双Counter截图复验。还不能
假定它已解决所有backing-store兼容，必要时继续对真实CALayer内容调查。
continuous-first的built-scene-refresh.cpp已按原SHA核对封存，保留失败输入。

续接确认PID37015仍活着；原server600秒到期后最后B ticks518收据及stopped
保留，exec句柄也确认终止，不能把收据停止说成guest退出。新包验收的
force-stop是有意替换runtime，不是因观察/server超时重启。goal仍active。


### 子树刷新仍旧图；正常文字/脏标记审计定位

continuous-display-tree/控制PID35648，37.80秒同hash通过。首observer在aa
异步启动尚无PID的一瞬间报host not present；重新pidof确认原启动PID37617
实际存活，没有重启。修正observer只在从未观察到PID时给15秒启动等待；
同PID --observe-existing --start-second续接，结果在observation-resumed/。
两App正常提交增加，但hash不变。display/result.json新的数字字段标准化后
仍明确false：截图A Timer0，对应新手机HTTP ticks239，非OCR歧义造成的通过。

新增有上限的layer audit（每session最多16条文本记录），仅在正常root
RunLoop回调读取实际UILabel文字/needsDisplay/contents CF type，不用RT信号
采样。小HSP continuous-build-layer-audit.log 18.341秒成功；冻结
continuous-layer-audit/。控制PID41711，36.79秒同hash。仅启动CounterA作
70秒诊断，PID44642，实际观察末样68.05秒。审计明确：status UILabel.text
随Timer1→5更新，dirtyBefore=1/dirtyAfter=0，contents=CABackingStore；标题
contents=CGImage不变，按钮CATintedImage为CFType。这不是timer/model没推进，
而是backing-store到显示的环节仍停留旧内容。原日志与收据保留，不标显示通过。
同时host的geometry/visibility post读取Process指针已改用guestTouchMutex，
与SetSessionProcess(nullptr)同步，防止新增host唤醒路径与销毁交叉。

### backing-store真实CGImage转换实验，仍未通过

加入仅对叶子CABackingStore的CoreGraphics转换：实际CALayer renderInContext，
不读取文字来合成host像素。每guest两个LRU bitmap context槽，用公共CGAPI
保存/恢复CTM、清理/按实际contentsScale和bounds绘制、生成CGImage交给原
CARenderer合成。CoreGraphics自己拥有bitmap存储，避免CGImage引用临时host
vector；CALayer保留image后CFRelease本地image；槽淘汰时CFRelease context。
colorSpace/contexts仍随当前保留owner存活，完整stop回收尚未实现。单张位图
限制64MiB；非叶子backing store、CATintedImage等未因此泛化支持。

首构建11.597秒，再补未知typeID=0不能误判CABackingStore的守卫，第二构建
continuous-build-backing-raster-type-guard.log 12.591秒。冻结
continuous-backing-raster/；控制PID48722，38.83秒同hash。双Counter PID50799
observer155秒，source/observer真实执行，已见每guest转换数增加且context仅1，
但最终帧hash仍相同，不能声称图已更新。display门槛正在保留新的false记录。

下一步加有限像素/时间审计，分开核对真实CGBitmapContext字节hash和
CARenderer beginFrame mediaTime。构建continuous-build-pixel-time-audit.log
9.519秒成功，尚未安装/验证。不得从“转换次数”或“帧序号”推断显示通过，
也不能先认定private context、GPU readback或backing-store任一环节为根因。


### 位图像素与帧时间审计给出明确分叉

pixel/time审计包continuous-pixel-time-audit/：ContentB控制PID57196，
38.44秒原hash通过。仅CounterA诊断PID58890，正常status backing raster
像素hash逐秒不同（600x260，db329515da8dd52d、a58c765d1bc0bdf5、
b27cb6ea7492e6d5等），而最终画面hash仍af66fa403d52ca41。
CARenderer mediaTime219307.230394→219320.403200持续前进，不能归为
计时值固定。已见的GPU texture bind/draw日志仅在首帧秒出现，后续无新
同类日志；Log函数没有对它们设配额。这进一步把分叉缩到位图更新之后、
实际合成/提交之前；不直接断言Vulkan readback或private context根因。

复核6f15244复用改动发现初始化顺序变化：原一次性函数先setContext再
setLayer，重构后变成先layer再context。已恢复原顺序，并在context变化
时即使root地址相同也重新setLayer。小包continuous-build-context-order.log
9.724秒成功，冻结continuous-context-order/，正做设备控制。该顺序差异
是代码事实，是否解释动态旧图仍待设备验证，不提前写成根因已解决。

也查本地冻结Metal backend readback/host-shadow路径：程序commit会提升
shared gpu_work、使旧shadow失效；没有仅凭getBytes结果认定backend出错，
本轮未改Metal backend revision。公共CARenderer API参考Apple文档：
https://developer.apple.com/documentation/quartzcore/carenderer
https://developer.apple.com/documentation/quartzcore/carenderer/endframe()
文档只说明endFrame释放本帧数据，不能由此直接证明目标纹理是否需每帧重绑，
后续若实验会单独记录证据。


### context绑定顺序修正后，真实持续显示子门槛通过

continuous-context-order/控制PID63174，37.59秒原hash通过。CounterA诊断
PID65141的连续hash开始变化；保持同PID --observe-existing --start-second
启动B，dual-observation/115秒完成B前台保持30秒后返回A，没有重启原A。
observer现将guest自身GUEST_JSON中的logical PID/guest身份与连续native帧
关联，避免首帧RecoveryFrames从hilog淘汰后误认为尚未出帧；不按颜色猜身份。

新增tools/verify_dualcounter_display.py：每App前台3次原始截图，期间不点击/
不切换；OCR读Timer/Clicks，要求Timer逐次增加、与该guest最新手机HTTP收据
差<=3tick、Clicks相等，并有新presented/nonreplayed native sequence与不同
hash，另一guest同时timer/HTTP继续。截图与raw OCR均保留，数值字段O/o→0
标准化也保留原文本。PID65141 display/result.json=true：A506→511→515，
B258→262→266；这是设备真实文字更新，不是host overlay或人为timer callback。
同代码输入10次也通过，两端各clicks5；after-input.jpeg/ocr显示B Timer1004、
Clicks5，说明点击后画面也实际同步。按钮文字倒置仍在，不扩大为全UIKit兼容。

顺序修正是本轮真实有效改动：原one-shot先context再layer；6f15244复用代码
颠倒了顺序，还在context换了/root地址未换时跳过root重绑。新代码恢复顺序、
重绑条件，其他像素/时间诊断相同，已从静态最终hash变为动态文字/像素通过。
必须纠正资源结论：6f15244的低增长来自未验证动态重绘的实验，不可作为真实
持续绘制下资源已稳的证明。旧3786028 snapshot/出帧基线、6f静态/业务检查点
都保留，新完整产物还需资源与生命周期验收。

### 真正重绘后仍有线性GPU资源增长，主动清理实验

PID65141 PSS两点1202178→1666646KiB（约1.15→1.59GiB），GL
791536→1251276KiB；采样相隔约442秒，包含持续重绘和输入，不是只统计
脚本10次点击的50秒。memory-summary.json保存原值/文件时间与范围。
server600秒结束后仅重启独立300秒server取得同PID新收据，输入验收未重启
guest；两个server各stopped事件保留。大幅增长后有意aa force-stop，回执
force stop process successfully，保留截图/内存/业务结果。不是观察超时后
推断guest终止，也未把低频/停止绘制冒充资源修复。

增加只读liveMetalTextures/Buffers/CommandBuffers/Encoders/Pipelines与
layerTargetBusy计数（poison在渲染中临时为true，应结合busy，不单看它判故障）。
continuous-build-live-handles.log 19.186秒成功。首次设备清单读取时HDC Offline，
content-control/bundle-before.log是E001005；尚未安装新包，却因旧工具直接
index('{')给ValueError。已加HDC显式[Fail]检测/无JSON错误说明，避免把传输
错误变成设备判定。用户确认原地址未变，旧tconn完成后新查询Connected，
没有重启手机App来解决传输状态。旧失败保留，新输出content-control-reconnected/。
该控制PID19795，41.52秒原hash通过。

仅CounterA live-handles诊断PID22732：约42次渲染，textures45/buffers42/
commandBuffers1/encoders0；延长后632次渲染，textures635/buffers632/
commandBuffers1/encoders0/pipelines4，非渲染中。PSS1117684KiB、GL858367KiB，
再次有意force-stop防止继续积累。具体指向每帧保留一个纹理和buffer，不能
只从总PSS猜Vulkan驱动。新observer可显式--stop-after-observation作预先声明
的有界诊断清理，默认仍保持原guest运行，避免分析期间让已知泄漏负载长跑。

### command-buffer对象销毁实验（待验）

现有Dealloc只释放Rust handle/外部label-parent，不销毁继承的Objective-C/
C++存储。私有Metal基类可能保留帧资源；新增公共object_dispose仅用于
CommandBuffer facade，在释放Rust ownership后清理实例，不直接调用私有
Metal GPU-specific dealloc。参考本机objc/runtime.h与Apple公开objc4：
https://github.com/apple-oss-distributions/objc4/blob/main/runtime/objc-runtime-new.mm
object_dispose会执行C++/ARC ivar/弱引用清理并释放存储，但这不证明本机
iOS27私有Metal析构一定安全，必须设备验证。其他facade完整销毁尚未改。

构建continuous-build-command-dispose.log 7.777秒成功，冻结
continuous-command-dispose/。控制PID29696，38.01秒原hash通过；尚未发生
实际旧CB销毁（counter0），所以不能据此称清理正确。正在运行单CounterA
110秒、有计划结束清理的诊断，记录disposals/live对象数量与动态帧，goal仍active。

### object_dispose结果与基类析构对照

continuous-command-dispose单A PID31704完成110秒有界观察并主动清理，
73次scenePaints/73次commandBufferDisposals后仍有textures77/buffers74、
commandBuffers1/encoders0/pipelines4。因此公共object_dispose并未解决逐帧
资源保留；不能把实例存储释放次数当成GPU资源释放成功。

下一对照continuous-command-super-dispose仅对CommandBuffer尝试调用实际
Metal基类dealloc，释放Rust外部handle后调用super实现，不能再二次
object_dispose。该私有析构可能依赖未初始化硬件状态，属于待验实验。
构建continuous-build-command-super-dispose.log 7.674秒成功；HSP与源码
SHA冻结在同名stage，先ContentB控制再110秒单A诊断，不让已知泄漏负载
无人值守长跑。当前main，磁盘17GiB，保留8GiB，不重打cache或另建target。

### CommandBuffer基类析构：buffer改善、texture仍未解决

continuous-command-super-dispose控制PID38749，42.65秒同原hash通过。
单A PID40286：约45秒9次paint时13texture/3buffer，约72秒35次时
39/3，最后71次paint/71次CBdispose时75texture/3buffer、CB1、
scenePaintFailures0。110秒观察后planned-diagnostic-cleanup.log明确
force stop成功。该路径在此设备上实际执行71次无已见终态，但不是完整
Metal析构兼容性或无泄漏证明。对比object_dispose的73次paint/77texture/
74buffer，基类析构确实消除了本实验的buffer线性积累；texture仍各帧+1。

准备同包双App复验时误启动新360秒HTTP fixture，旧180秒fixture仍监听，
得到Address already in use，原server-dual.log保留。lsof+ps确认仅本轮
fixture PID42810后kill -INT正常结束，旧stopped事件保留，再启动
server-dual-restarted，输出http-dual-restarted.jsonl；未改guest/网络端口。
这不是guest网络失败。双App本轮有界155秒观察后立即截图/OCR和输入，再
主动停止已知纹理积累负载；不将该包作为长期稳定性已完成版本。

本轮Rust XPC定向测试13通过/1既有ignored，native renderer session
两线程各2000次通过（不含Apple/GPU执行），Python工具py_compile通过。

### 最新同包双guest显示复验

continuous-command-super-dispose/dual-observation PID42148完成155秒，
A启动B、B前台至少30秒后返回A，后台原计时/HTTP都继续。返回A动作完成
后开始display脚本，observer只剩读取日志/最终截图，未再切换或重启；
observer最终screen.jpeg不约定前台身份，以display分App截图为准。
display/result.json liveDisplayAcceptance=true：A112→116→121，
B77→81→85，手机新收据差<=3tick，新native序号/hash推进，非重放帧。
fullGoalAcceptance仍false。input前PSS670391KiB/GL266188KiB仅为该时点，
不是稳定内存上限。随后同PID五轮共十次点击全部通过，A/B各clicks5。

复验命令（stage=artifacts/multiguest-20261117/continuous-command-super-dispose）：
python3 tools/observe_dualcounter.py --device 10.0.0.140:37269 --seconds 155 --start-second --output "$stage/dual-observation"
python3 tools/verify_dualcounter_display.py --device 10.0.0.140:37269 --receipts "$stage/http-dual-restarted.jsonl" --output "$stage/display"
python3 tools/verify_dualcounter_input.py --device 10.0.0.140:37269 --receipts "$stage/http-dual-restarted.jsonl" --output "$stage/input" --rounds 5
输出目录必须新建，勿覆盖证据；server有界360秒，脚本结束后不能把fixture
到时停止导致的无收据误认为guest网络坏了。

最终同PID input/result.json inputBusinessAcceptance=true、10/10步骤true，
双方持续计时与新手机HTTP收据，未重启。after-input-ocr.txt：Guest B、
Timer158、HTTP331/331、Clicks5；原JPEG保留。最终只读日志A paints82/
CBdispose82/textures80/buffers3，B paints110/CBdispose110/textures109/
buffers3；两者scenePaintFailures0、running且未finished。日志状态可能
滞后，业务验收仍取新收据，不用state.running当进度。

memory-final-dual.log PSS736799KiB、GL331856KiB；相较input前
670391/266188都增长，不能宣称资源稳定。intentional-stop-final-dual.log
明确force stop成功，防止提交和分析时让已知纹理积累继续。冻结HSP未变，
完整goal仍false：纹理回收、原生生命周期、关闭/join/回收/重开、resize、
按钮文字倒置与最新完整产物10次冷启动仍待处理。最新资源修复只证明CB
基类清理后buffer不再各帧积累；不外推任意guest或私有Metal版本兼容。

本轮提交持续显示检查点：由真实timer接收代数和输入/可见性触发主RunLoop
刷新；CABackingStore叶子用真实CGImage内容转换，复用两个bitmap context；
恢复context先于layer绑定，增加新帧/截图/业务联合验收与只读资源计数。
保留旧6f15244和3786028冻结基线供回退，不以新纹理泄漏实验覆盖旧验收结论。

### bb8fe01后的纹理保留诊断

上一goal轮为progress：main提交bb8fe01，双App实际持续显示与10次点击
通过，纹理积累仍未解决。本轮开始工作区干净，HDC原地址在线、宿主已按
上轮计划停止，磁盘18GiB。继续在main，不创建新worktree/target/cache。

continuous-handler-audit为保持原行为的诊断：拦截addCompletedHandler:/
addScheduledHandler:计数后调用实际基类原IMP，不自行回调、不改变block
所有权。原源码未重写这些方法，不等于Apple基类未实现；先验证真实调用。
另在前16帧、最多各4个存活纹理记录尺寸/retainCount，执行于原guest
root持有执行门时，先解开handleMutex再调用Apple，GPU等待中不做此事。
这些计数不能单独证明回调是否被执行，也不是纹理所有权修复。
构建continuous-build-handler-audit.log 6.608秒成功，新小HSP与源码SHA
冻结continuous-handler-audit/，下一步ContentB控制+有界单A诊断。

continuous-handler-audit控制PID47729，39.36秒原hash通过；单A PID49096
110秒诊断paint73，completed注册148/scheduled71，texture77/buffer3。
旧600x260文字纹理retainCount1，主目标1272x2860引用3、标题600x90引用1；
注册回调在真实绘制使用，不能把未实现selector当结论。已按计划force-stop。

下一有界对照continuous-handler-invoke-audit：遵循Clang公开Block ABI的
stack literal/copy-dispose helpers，用guest _Block_copy/_Block_release
保留原block，基类仍决定调用时机和线程，wrapper仅计数再调用原invoke。
不修改原guest block内存、不主动执行其回调。原IMP由class_getInstanceMethod
先确认存在，再解析，避免把forwarder误认真实实现。需设备验证wrapper本身，
不能将零调用直接归因为桥接缺陷。构建7.135秒，新小HSP及源码已冻结。
参考：
https://clang.llvm.org/docs/Block-ABI-Apple.html
https://developer.apple.com/documentation/metal/mtlcommandbuffer/addcompletedhandler(_:)
Apple文档说明完成后派发所注册handler；该规范不证明本项目实际调用路径。

invoke-audit控制PID52359，37.05秒同hash通过；未继续旧包单A，因为增加
必要的诊断自校准：使用guest Block runtime复制嵌套native无副作用block，
手动只调用该probe，必须原调用/外包装调用/包装dispose各恰好1，且heap
存储不同于原stack；通过后才包装真实Apple回调，否则保留原block直传。
这不手动调用真实guest业务回调，也不构成GPU完成证据。
continuous-handler-selftest构建7.295秒，源码/HSP冻结同名目录。

### 已注册的Metal回调确实执行，先不重写派发

continuous-handler-selftest控制PID54218，39.34秒原hash通过，嵌套
block复制/调用/dispose自校准通过。单A PID55646最终paint71，completed
注册144/实际调用142，scheduled69/68，selfTest1，texture75/buffer3。
差额接近仍活着的当前CB，不能声称回调完全未执行；旧文字纹理仍保留。
已planned force-stop成功。基于这个新证据，放弃无根据改写回调派发的
方向，先查缓存记账/资源大小接口，不能仅因native commit没直接调用
handler就推出Apple继承路径不派发。具体在哪个Apple方法派发仍未定位。

下一诊断continuous-resource-size-audit只包装SDK声明的NSUInteger只读
allocatedSize/currentAllocatedSize，仍返回实际基类结果并计数。仅在
基类class_getInstanceMethod确认存在时安装诊断override，否则不添加
selector，避免改变respondsToSelector导致调用方走新路径。回调诊断亦
加同样守卫。最初未加守卫的构建5.949秒未部署；guarded构建5.967秒
成功，已冻结同名stage。下一步先控制再110秒单A，按调用次数判断这些
属性是否参与当前真实绘制，不先把返回0或缓存策略当已证实根因。
签名核对本机iPhoneOS SDK Metal.framework/Headers/MTLResource.h:327、
MTLDevice.h:553。当前仅新增小HSP/源码克隆，没有重打cache或新增target。

### 临时内容恢复候选（待验）

resource-size-audit控制PID58446，40.78秒同hash通过；运行时确认
_MTLDevice无currentAllocatedSize、_MTLResource无allocatedSize方法，
守卫跳过override，不改变respondsToSelector。当前重绘未出现这两个
unimplemented-selector日志，诊断计数0不能单独证明调用方从未检查接口
存在性，更不能据此确定缓存记账为根因。100秒单A原计划结束清理后再换包。

下一候选continuous-restore-contents：原代码每帧把真实CABackingStore
永久换为转换的CGImage；改为只在绘制期间转换，持有原contents与layer，
readback/present后（包括普通错误返回）RAII倒序恢复原contents、释放
持有并flush。最多1024个临时转换；不修改CGImage不可变像素，不靠降低
真实timer/绘制频率绕过增长。原bitmap context仍两槽复用。
这个改动可以保留guest原model内容，但是否改善资源仍需同输入设备对照，
不能写成已解决泄漏。构建6.174秒，HSP和完整涉及源码冻结同名stage。

continuous-restore-contents控制PID62115，38.35秒同hash通过；单A
PID63453完成110秒paint72、texture76/buffer3，scenePaintFailures0，
非重放帧hash持续变化。planned cleanup成功。恢复原contents不消除积累，
故撤回该候选源码，完整HSP/涉及源码保存在同名stage，不提交为资源修复。

下一对照只在GPU完成/readback后setLayer:nil，target.root置空确保下帧
按原context→layer流程重绑，仍复用renderer/queue/texture。不销毁渲染器、
不改timer频率、不改guest输入。依据本机CARenderer.h公开nullable strong
layer属性与endFrame释放帧数据注释；解除关联是否释放旧image仍是待验假设，
不是从API文档推导已有设备结论。

### 解除layer后出现静态帧，不能当内存修复

continuous-detach-layer构建6.100秒，控制PID1333，39.16秒原hash通过。
单A PID3732约12次paint时texture4/buffer1、completed注册只有2，
连续输出hash仍af66fa403d52ca41未变；显然不能将低资源当成功。
观察中只失去绘制更新，原业务timer/HTTP仍前进，保留原110秒有界诊断。
下一候选在解除layer之后同时清空本地target.context标记，强制下帧重新
选择实际context并先setContext再setLayer。只清本地缓存标记，不主动释放
Apple context对象；真实setter仍负责其所有权。待新包出帧控制和动态哈希
同时验证，不能沿用前一候选静态低增长结论。

continuous-detach-layer最终PID3732 paint72、texture4/buffer1，业务继续，
输出静态hash不变；计划force-stop成功。低资源完全不足以判通过，撤回
setLayer:nil候选。detach-rebind构建6.755秒成功但未部署，源已进一步
转向回调句柄审计；不能把这次未部署构建写为设备结果。

### 完成回调期间的command buffer有效性（待验）

更直接的所有权疑点：Dealloc先擦map/释放Rust，再调用Apple基类析构，
而已证实基类路径会触发回调。新增包装只读检查：真实completed block
调用时commandBuffer参数非空，是否仍能从其所属renderer map找到句柄，
以及真实Rust状态是否Completed；不借用当前线程的默认session表。
没有有效句柄不直接等于纹理根因，先设备取证，不主动改写回调派发。
恢复bb8fe01持续绘制行为，移除解除layer，不混入静态画面候选。
continuous-build-callback-handle-audit.log 6.431秒成功，源码/HSP冻结
continuous-callback-handle-audit/，下轮控制再有界单A。

callback-handle-audit控制PID7048通过；单A PID8820约39.8秒时paint2、
completed实际调用4，四次均在owner map找不到句柄，Completed有效句柄0。
这证明回调期间对象已被桥接提前失效，不等于已证明纹理根因。保持原95秒
有界诊断收尾，不因一次观察结束重启同产物。

下一候选将CommandBuffer外部map/Rust ownership保留到Apple基类dealloc
返回，期间不持有handleMutex；回调可正常查询status/device/protection等。
返回后self可能已释放，只按pointer值查外部map并比对原handle后删除，再
释放Rust handle/外部label-parent。其他facade析构顺序不变。
构建后先控制/单A，必须确认WithoutHandle归零且Completed有效计数推进；
是否修复纹理增长另看真实重绘/live资源，不从修正所有权直接推导。

旧顺序审计最终PID8820，95秒paint58、真实completed调用116次，
WithoutHandle116/WithCompletedHandle0，texture62/buffer3；计划force-stop
成功。完整同输入负面对照保留continuous-callback-handle-audit/。
新顺序构建7.260秒，源码/HSP冻结continuous-callback-handle-lifetime/。

### 回调句柄生命周期修正子门槛通过，纹理仍增长

continuous-callback-handle-lifetime控制PID11798，40.38秒原hash通过。
单A PID13707完成110秒paint72，completed真实调用144次，全都找到
Completed句柄（WithCompletedHandle144/WithoutHandle0），texture76/
buffer3、scenePaintFailures0；计划force-stop成功。与旧顺序116次全
失效直接对照，确认修复回调对象的可查询生命周期，但未消除纹理积累。
本轮native session两线程各2000次再通过，明确不包含Apple/GPU执行。

在同包开始双App复验之前，用lsof+ps核对本轮180秒fixture PID23892后
SIGINT正常结束（原stopped保留），再启动新360秒fixture，输出http-dual.jsonl。
没有遇到端口冲突，不重启新fixture来冒充guest网络恢复。

尝试进一步核对真正安装HSP：bundle-after.log明确hapPath为
/data/app/el1/bundle/public/fun.oboard.hamintosh/hmruntime.hsp；
hdc shell sha256sum该文件返回Permission denied（shell exit仍0），保留
installed-runtime-sha256.log。因此本轮只能声称本地冻结HSP/native ELF
SHA+成功安装记录+新PID执行新审计字段，不能写成设备HSP字节readback已匹配。
可后续在宿主自身UID下核对loaded ELF build-id/文件hash；不为此请求root或
绕过系统权限。共享GPU源码亦已读：Device::system_default_with按相同options
复用现存device，device_options固定同一loader/default配置；这是源码证据，
尚未额外增加设备内部Arc身份验收。

### 同包双App回归与本轮收尾

continuous-callback-handle-lifetime/dual-observation PID15901完成155秒，
B前台保持至少30秒后返回A，两个真实NSTimer/HTTP持续推进。同PID
display/result.json=true：A139→143→149、B106→111→116，每张对应
新手机收据/非重放native帧。input/result.json=true，五轮十次交叉点击
全通过、A/B各5，after-input.jpeg/OCR显示B Timer216、HTTP433/433、Clicks5。

final-dual-state.log：A paints113/texture112/buffer3、B135/133/3，
scenePaintFailures均0。两边自校准均1，completed真实调用分别226/270，
WithCompletedHandle也分别226/270，WithoutHandle均0；独立派生
callback-validity-result.json observedCallbackOwnershipAcceptance=true，
明确只覆盖已观察回调对象有效性，不覆盖全部Metal兼容/内存稳定。

memory-before-input.log PSS667257KiB、GL266248；final为734999、
331856，仍增长。已intentional-stop-final-dual.log force-stop成功，
不让已知纹理积累在写文档/提交时继续。360秒独立fixture有界自动结束，
即便fixture到期也不是guest网络失败的证明。所有脚本/构建都走CLI。

本轮各对照均使用同一固定Counter IPA/cache UUID/backend revision：

| 单A实验 | paints | live texture/buffer | completed回调证据 | 动态显示 |
| --- | ---: | --- | --- | --- |
| handler-selftest PID55646 | 71 | 75/3 | 实际执行142，句柄尚未审计 | hash更新 |
| resource-size PID60337 | 62 | 66/3 | 实际执行124 | hash更新 |
| restore-contents PID63453 | 72 | 76/3 | 未改善积累 | hash更新 |
| detach-layer PID3732 | 72 | 4/1 | 后续未实际提交新工作 | hash静止，失败 |
| old lifetime PID8820 | 58 | 62/3 | 116次全遇无句柄 | hash更新 |
| fixed lifetime PID13707 | 72 | 76/3 | 144次全为有效Completed | hash更新 |

不能重复走的弯路：低texture数若伴随静态hash不是资源修复；看到注册
handler但native commit没显式派发，不等于Apple基类不执行；object_dispose
不替代基类MRC析构；完成回调期间必须保留可查询的Rust对象。

当前提交仅修正已证实的CB生命周期，并保留有界自校准诊断，未提交失败的
restore-contents/detach-layer候选。下一步沿600x260旧文字纹理的retain/
release和缓存清理路径追实际最后一份ownership；不要再次假设回调完全
缺失。后续完整关闭/join/释放owner之前需重新审计回调诊断owner指针生命周期，
当前registry closed owner仍保留，不能外推已支持完整销毁。
原生生命周期/关闭回收重开/resize/最新10次冷启动尚未验收，goal保持active。

### a632d29后：纹理retain/release有界追踪

上一goal轮为progress：main a632d29修正回调生命周期并复验双App动态
显示、HTTP/计时、10次输入。当前main干净，设备同地址在线，旧宿主已明确
停止；独立fixture已结束，端口空闲，磁盘18GiB，保留8GiB。

新诊断continuous-texture-ownership为texture facade加retain/release
转发，调用原基类IMP，不手动增减额外引用。创建时分配guest内serial，
前8个对象记录尺寸/初始refs/class，只跟踪其中600x260文字纹理的调用
和caller PC；最多128条详细ownership日志，另有创建/retain/release/
dealloc累计只读计数。先解handleMutex再调用Apple，release后不读可能已
销毁的self。注意添加显式RR方法会改变ObjC runtime的custom-RR路径，
这是诊断介入，不得自动将行为变化归为资源修复。
构建continuous-build-texture-ownership.log 6.439秒成功，源码/HSP冻结
continuous-texture-ownership/，准备原ContentB控制及有界单A诊断。

### 用户优先修按钮：标题方向、圆角与Liquid Glass

用户明确要求本轮修复按钮，原goal保持，先处理该界面正确性。
RR ownership诊断只完成ContentB PID21858/42.92秒同hash控制，未运行
Counter追踪；包/源码已冻结continuous-texture-ownership。已将RR临时
代码恢复到a632d29，避免与按钮修复混合。

现有截图after-input.jpeg按钮标题垂直倒置，正文正常；既有层诊断按钮
标题是CATintedImage，正文CABackingStore走CGImage兼容转换。候选扩展
同一真实CALayer renderInContext路径处理叶子CATintedImage，覆盖首次
snapshot与后续刷新。初始snapshot同时改为CoreGraphics管理bitmap存储
并平衡CGImage Create引用，避免图像依赖离开函数的临时vector。
构建button-build-tinted-raster.log 7.180秒，源码/HSP冻结button-tinted-raster。

原Counter源码仅buttonWithType:System+backgroundColor:white，未设置
配置/cornerRadius，未请求glass；不能直接说所有系统UIButton都应玻璃。
已查Apple UIButtonConfiguration glass/prominentGlass与cornerStyle文档，
将对照原生真实效果。使用ios-debugger-agent技能，但按用户CLI偏好，
对已Booted的HarmoniosCounter模拟器直接clang/simctl，不下载或创建runtime。
原生原Guest源码已编译，安装进程simctl PID56120仍在等待；原生截图命令
提前执行，得到SpringBoard而非App，不能作为按钮参考。尝试停止截图时
进程已自然结束（kill no such process），未杀安装进程、未因等待重装。
参考程序/日志在button-native-reference/，继续检查同一安装请求。
https://developer.apple.com/documentation/uikit/uibutton/configuration-swift.struct
https://developer.apple.com/videos/play/wwdc2025/284/
