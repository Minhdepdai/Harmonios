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
