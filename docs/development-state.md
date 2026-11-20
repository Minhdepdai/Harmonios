# 开发续接入口（更新至2026-11-20）

开始下一次开发时先读本文件，再读两份实验记录。用户要求当天操作、
失败与正确路径持续写入文档，不能仅保留在聊天上下文。

## 2026-11-20 当前优先：Toggle 与共用裁剪

此次验收以原版 Toggle 为端到端门槛。两次冷启动各连续短点十次，
原回调和 SwiftUI 内容必须交替，保留动画中间帧验证轨道圆角与滑块
居中，并对长按默认原生玻璃保留像素和框架证据。报告触摸到首张
新画面耗时及过渡帧间隔。图形修复用独立圆角场景对照，并复验同一
可安装产物的 Navigation push 和单宿主双 Counter 后台计时、HTTP
及交叉点击。保留原 guest、签名包、小日志与空间 guard。

用户优先修原版 SwiftUI Toggle。先读 navigation-2026-11-20.md
末尾的 Toggle 小节。冻结 rehit 包设备 PID29628 出帧，短点命中
_UILiquidLensView，但仅 Down 被分发，未收到 valueChanged。已存
hiperf 主线程 384 个样本和同 PID Want 单次采样，未用超时重启。
原 ingress 时间戳及延后 host snapshot 候选也在 Up 前停滞。
时钟诊断 PID44734 已保存。真机唤醒投递4/消费2/队列Up 1，UIKit更新序列
持续运行，调度参数三项为0，guest Mach时钟正常。真机配置
CADisplay=nil，Apple代码在无显示对象时发布零tick。详见导航专题末尾。
最新真机 PID46883 保留。无旧 state 覆写，原 Toggle 两帧通过。
通知 check-in/内屏标识 main 82a954e、aa59b44，263项Rust通过。
通知 check-in 已在真实启动通过 Mach 入口，但 pipe 仍在 index20
变为state2，早于 index3632首次显示枚举。原生 lookup 返回0x20，
无自动 CASGetDisplays，场景 CADisplay=nil。详见导航专题末尾。
下一轮记录 phase1/2 时 pipe 对象是否相同，及两个 Mach 样本之间
的其他 trap/线程。局部原生 lookup 成功的旧签名包仍可复查。
Chlorophyll scene3 对照确认
Apple Metal 三色附件，当前 CA 路径单附件。真实 Vulkan GPU
多附件桥通过，已提交 main 713b4a4；圆角仍差 1532 像素，
未验收 Toggle 动画/Glass。最新空间约7.2GiB，暂停大写入。
继续守9GiB构建起始和8GiB硬底线。
双App生命周期候选独立偏移 0xb49，IOKit 短属性名修复 f6cd08b，
Rust实测通过，带生命周期和短属性名的组合仍待真机。

## 2026-11-20 当前优先：Navigation交互

先读navigation-2026-11-20.md最新末尾。HID正确designated初始化+
ManualSession域+两个本地listener endpoint已实际连通；Machport交付
原来误把接收选项当返回码，复用Apple OSS并用Mac原生kevent64校准后
修本地FIFO direct receive。runtime260pass/2ignored，原失败证据保留。
PID65056首次windowMadeKeyAndVisible/完整willConnect，首帧通过，
但短点/长按仍不push。UIKit工厂优先PID3411也出帧但点击无回调，
connected1/appState2/sceneState-1；发现原三项settings setter都不存在。
Mach FIFO修复已独立提交main 641fbae。PID6303更新FBS设置回读前台，
但早于UIKit连接导致stage24退出工厂路径，首帧通过、点击无回调。
连接后更新与只更新可见性分别在PID34607/36677完成建窗后触发
UIKit Failed to create remote render context。已撤回设置更新实验，
保留冻结产物。恢复包PID39097的原Navigation已出首帧及连续第二帧。
恢复包双Counter PID39667同PID后台计时/HTTP、六截图、十交叉点击通过。
新 UIKit 本地 context 候选 PID43804 解决初次 foreground 更新异常，
真实 appState0/sceneState0、首帧通过；Navigation 点击仍无详情回调。
同候选双Counter PID45040约149秒、六截图及十次交叉点击通过。
上轮双Counter证据 uikit-local-context-dual/。原生命中测试找到
SwiftUI实际container并绑定两个手势。Nav PID56038/58565均真实
navigationArrived和绿色详情画面。返回未验收，点击仍延迟数秒。
输入改动提交main 5409e82。完整HSP含其他工作树候选。新双Counter
PID59111验收失败：B前台窗内A无回执，B有56。保留原现场，详见
native-touch-ingress-dual/。同PID仅重开HTTP后B有115份回执，A为0。
A主线程两次CPU采样不变，进程级signal计数仍涨。
冻结 rehit 包不仅可 push，PID64726 同宿主后台计时/网络、六截图和
十次交叉点击也通过，可作联合恢复点。原生生命周期候选正在复测，
详见 navigation-2026-11-20.md。完整goal active，约10GiB、守8GiB。

## 2026-11-20 当前优先：Rust安装器

先读installer-2026-11-20.md。用户要求install IPA/.app后用run/debug，
不要Python安装流程。已有AbilityStage占位符修正已复核并编进真实CLI；
又修runtime变化盲升版本/强制重包cache、profile丢旧guest记录。
原Navigation.app与同内容IPA均用Rust CLI安装成功；手机前后1000041、
原10模块全部保留只增Navigation，未重打cache。run成功，默认debug
出真实首帧，debug collect同PID28135成功；旧65秒报告超时原样保留。
Rust managed采集绑定bundle/module/UUID/PID/handle；65项CLI测试通过。
证据artifacts/installer-20261120/，小包/CLI已APFS冻结。Navigation点击、
布局、Glass/性能未验；手机留该会话，不为工具收尾force-stop。
空间约12GiB，继续唯一target/8GiB底线。19日完整goal仍active。

## 2026-11-19 send-once回归通过与提交（最新）

先读当日专题末尾。Apple MIG生成真实wire对照与Mac原生send-once
reference已落地，214ee88；设备抓到3215实际是MAKE_SEND_ONCE(21)，
随后44809a3增加每guest独立一次性名字、消费/失败回滚/drop通知，
trap-11真实unsupported返回保留worker。main提交范围已从旧候选分离，
index导出runtime253pass/2ignored，完整dirty候选259pass/2ignored。

手机同一HSP9d9cd83f…、PID12120：150.529秒双Counter后台timer/HTTP、
六张OCR动态截图、十次交叉点击均通过；A/B最终clicks5，收据432/318。
证据visual-perf/send-once-dual/。该HSP含未提交display/semaphore/policy
等候选，不能称干净44809a3小包已设备通过。全部验证后planned cleanup
已停止host和fixture，下次先查真实状态。内存PSS675586kB、纹理90/89
仍增长；生命周期/关闭重开/长时回收/10冷启动/clip/Glass/流畅度仍未验。
完整goal active。工具/文档与日志边界修正构建状态看当日末尾；16GiB
可用，继续唯一target和8GiB保护，不新建worktree或完整cache打包。

## 2026-11-19 OSS后续实验与双App失败（20:27）

先读当日专题“20:27 后续实验与失败续接”。五篇1900行阅读已完成，
SHA复核未变。Chlorophyll探针已接入；Apple原生specialization送回同一
Vulkan后端仍是1532像素圆角反例，未修clip/Glass。普通runtime256pass/
2ignored不等于设备通过。当前双Counter候选回归失败；trap-11返回明确
unsupported后worker跨过，但A root因MIG3215 mach_port_extract_right
终止。请求正文/disposition尚未知；下一步复用Apple MIG生成wire对照，
不要误诊为需要完整VM purge模型。证据visual-perf/purge-control-dual/。
PID64415失败host保留；先检查实际状态，不因超时自动重启。coordinator
一次host-changed报错与后续相同PID矛盾，尚不能称宿主重启。新小HSP
构建工具已测试，9GiB起始/8GiB底线；末次空间16GiB。单宿主目标active。

## 2026-11-19 3D纹理接入与设备终态（19:51）

先读当日专题19:51。圆角case3排除单纯CAContext/renderer复用差异；
同facade直接流程仍1532像素错误，native显式context0差异。trace确认
单color/coverage0/generic已传入。0.2上游固定revision试验未修好，已
恢复219f013与原Cargo.lock并重建基线库；不盲目升级。
已将CA原先被拒的3D请求接到现有backend TextureDescriptor。真实GPU
2×3×2跨平面/步长上传回读1pass，普通runtime255pass/2ignored；但
图片case1仍错，未称clip/Glass修复，也未部署手机。小HSP构建证据
visual-perf/chlorophyll-ca-compare/volume-hsp-build/；注意产物包含仍未
提交的display/semaphore候选，不等于干净main产物。
重要：pidof38570是host活着，guest实际finished=true/Signal5/abort地址，
保留buffer1051条均终态，原退出时刻未知，勿当持续运行通过。
cli-root-sampling/continued-*保存原文。未重启/安装，8GiB底线继续。

## 2026-11-19 开源探针已实际接入（19:28）

先读当日专题末尾19:28。已固定Chlorophyll commit并实际复用七个
CALayer场景，入口 tools/run_chlorophyll_ca_compare.py，来源/声明在
 tests/vendor/chlorophyll/。Apple Metal和现有facade两轮七场景均捕获，
再以--scene 3独立进程复现圆角失效：1532像素不同，角点由背景变填色；
矩形边界仍有效。两次纯色/文字facade有波动，不能称稳定；这些是macOS
对照，非手机Toggle或Glass验收。证据 visual-perf/chlorophyll-ca-compare/。
下一步按Chlorophyll FIXES核对多附件/framebuffer fetch/scissor与真实
Metal桥，不盲目添加内核RPC。原设备未重启，当前pidof仍38570；既有
root采样已成功解析并保存root-sample.json，host libc+0x1c4ce0待符号化。
本轮空间约18GiB；只用唯一Cargo缓存，继续8GiB底线。

## 2026-11-19 OSS 全文复核（最新方向）

用户要求优先复用开源，并完整阅读 oss-survey-2026-11-19。五篇已全部
读完；先读 [OSS 采用记录](oss-adoption-2026-11-19.md)，包含逐篇用途、
采用顺序、报告中需纠正的绝对结论与固定阅读 SHA。先复用 Chlorophyll
CA 对照探针、darling-metal guest 测试，再以 Apple MIG 减少手写协议；
尚未引入源码/设备验证，不称已修好 clip/Glass。保留现有真实框架和
Metal→Vulkan 主路，单宿主目标不变。此次仅 CLI 阅读/文档，空间约19GiB。

上一轮设备续接已推进到 thread-policy-family 与 cli-root-sampling，
旧12:36待查指引已过时：真实 semaphore wait/signal 各1、isOn=true，
但后续绿底/新呈现未通过。采样请求发出后 JSON 解析失败，先读已存
sample-poll-0.log 修解析，不重新安装/重启；PID38570仅为上次记录。
AppRunner one-shot 采样、display/semaphore 等仍是未提交候选。

## 2026-11-19 当前用户优先项

先读single-host-multiguest-2026-11-19.md，再看18日末尾。用户明确要求
掉帧、切换时green轨道矩形clip、系统默认Liquid Glass三项修复。当前
main现为f0b9982，前一提交0f8ea20分别保留资源marker失效修正与
诊断CPU优化；后者present中位162.54→73.567ms、total310.499→
186.127ms，有限采样，非60FPS通过。renderer2测试、直接-O2诊断
测试、CLI等长资源更新1测试、真实ArkTS小HAP构建均通过。

默认Solarium因缺FeatureFlags为0；加同固件4原件22KB后为1，生成
_UILiquidLensView与63×28新外形。资源实验HAP还匹配24A437的8份
CoreUI原件；原guest raw SHA/UUID不变。首次Up后libswiftCore
cache+0x1cab4b0/address4仍终止，完整Glass/输入未通过，动态矩形也
未修。普通circular/continuous CALayer对照都能圆角，禁止强制clip
或改变guest样式遮掩。资源文件只在实验产物/设备，不提交Apple固件。

Swift/TLS只读证据：scene/touch/paint返回边界head均0，Up后系统
回调先在AnimationKit返回nil，旧signal恢复直接跳尾，之后才Swift
访问链读4。真实模块/原始首故障已用同UUID完整只读挂载cache核对，
不清TSD/关闭exclusivity。7份SDK/clip/阶段/TLS探针已保存patch并撤回。
main另保留已验证的managed return frames日志（查message而非detail）；
信号中撤掉AnimationKit及显示断言跳尾、新display.cpp仍是未提交候选。
no-animation-bypass/PID25874原first-fault/address0x50已保存；下一轮
先读当日末尾12:36：animation-producer-fault实验待查，先看实际PID，不用
观察超时重启。matched-ui-resources HAP仍安装；资源文件只在实验
产物/设备。完整Glass/输入/动态clip尚未通过，单宿主goal active。

10:03曾触发8GiB保护（free4.9~6.1GiB），未继续部署；11:17已经
恢复约19GiB。清理仅旧SpringBoard分片模块Nov9/11的build/default/
cache和intermediates，lsof无使用，保留libs/全部signed outputs、
固件、基线和host-tools-target符号链接。另删本轮3个/tmp编译程序，
源码/日志/SHA都保留。清理前空间已外部回升14GiB，不能把系统全部
回升算成自有回收；清单看disk-cleanup-1008/。继续8GiB硬底线，
唯一target/cache复用，无HTTP fixture/大cache重打包。

注意FeatureFlags留在设备共享sysroot，复装旧HAP不自动删除；撤回
须通过宿主显式清理4路径并还原manifest。contentId让同名同大小
资源变更触发staging，不等于安装后逐字节readback。先读19日末尾。

## 2026-11-18 短点击与就绪调度（最新，待最终回归）

main已有fd68c58，当前未提交候选见当日专题末尾和toggle-timing/。
逐事件timing证明旧短点Down/Up实际同callback，+2总数含空唤醒；不能
仅按总数推断分发顺序。正式scene source改每callback一事件，余队列
真实重新唤醒后，短点仍失败。真实LongPress最低0.01秒，短点期间
ready定时器未获交付，长按才交付。固定scene→timer→reply→local可饥饿。

候选按接收端/port-set轮换真实ready来源，每guest额外1024字节，成功
才推进，错误copyout保留位置/事件，名字重分配清零且验证generation。
旧优先级实际wire负例投递scene0x403而应为到期timer0x503，明确失败；
新调度同例通过，全部runtime248通过/1原有ignored。one-event单改失败
也保留，不把它独立称修复。fair-ready/PID22382真实短点/短点/长按/
短点累计true/false/true/false，native switch变化且圆圈正确。
SwiftUI状态区仍红；timestamp仍消费时生成，排队延迟会放大手势时长，
未称所有输入时序正确，后续须保留ingress时间并验证阈值。

只读timing日志已撤回，clean-fair-ready无探针小包正在ContentB/双Counter/
普通Toggle最终回归；完成再提交。恢复基线用上一节fd68c58 HSP。
另发现旧InspectWindow空UIImageView棋盘注入兜底，需独立移除并验缺失
资源语义，不能拿它算真实guest能力。生命周期/关闭重开/纹理增长/
新产物10冷启动/完整Glass仍待验，原goal active。磁盘13GiB，守8GiB。

## 2026-11-18 Toggle 圆圈错位已修正（最新）

main本轮fix(graphics): align UIKit image rows，实际hash查Git或
image-normalize-dlsym/accepted-main-commit.json；先读当日专题末尾。
此前漏检的thumb偏下20.5px/越轨已修正：原图透明边距上下方向适配，
不改frame/position/caps/flip flags。初始与连续帧准备8-bit UIImageView
CGImage，ObjC关联持有已准备图像防重复，层销毁释放；HDR不在此路径。
关联函数必须guest dlsym解析，生成RuntimeSymbol表不包含这两项。
临时图像导出/九宫格修改均撤回；不要恢复旧草稿/一次性反射诊断。

同一最终HSP ContentB/PID7687原hash通过；双Counter/PID9583观察
150.49秒、六张动态截图、十次交叉点击全通过，后台timer/HTTP持续，
finally停止宿主和fixture。纹理96/91仍增长、PSS739340kB，非内存通过。
普通HAP复装后Toggle/PID13004约42.7秒首帧，初始/开/关中线误差
-0.25/+0.25/-0.25px全部在轨道内；错误原图负例+20.5px明确拒绝。
两短点仍0回调、两长按true/false、sampleCount0、SwiftUI状态区仍红；
正常短点、SwiftUI刷新与完整Glass未通过，勿将几何PASS合并成TogglePASS。
手机保留该Toggle关闭态；下次接续先查实际状态，不假设仍在运行。
工具tools/verify_toggle_thumb_geometry.py参数来自实际track/原图，
只验垂直中线/包含，直径独立报告；on/off源图不混验同一直径。
精确小HSP及源码/安装哈希image-normalize-dlsym/，原始HAP toggle-request/。
磁盘13GiB，守8GiB；无新target/cache重打，stable链接不能删。goal active。

## 2026-11-18 Toggle 输入诊断续接（最新，未提交候选）

main有未提交候选，先读当日专题末尾、toggle-input-route/各独立实验。
旧scene重试重入实际触摸，已加callback/paint守卫与首帧后停止legacy
重试；UIApplication单入口把一手指Pan touches从3降为1，移除强制改值。
HID Finger末尾range/touch原误double，改为目标cache整数ABI；父hand
Darwin相邻栈word使用8字节聚合传输，Mac裸asm4例通过。

真实长按先因MIG2806未实现退出；按IORegistryCreateIterator严格回包
Unsupported已设备确认。随后RunLoop唤醒附带40字节活动向量，被普通
FIFO拒绝导致CF brk；local-aux增加每消息128字节有界存储，PID45590
长按不再退出且出8帧，但无valueChanged，不能称Toggle/Glass通过。
IOKit正例经过真实router；全部runtime测试247通过/1原有ignored。

启动worker故障已确认fault低于平台28KiB备用信号栈下界16字节；Rust
和native目录两个4KiB缓冲改堆，恢复多个包真实首帧。未扩大线程/信号
栈，未证明所有trap栈预算合格。native_file_stat与files11测试通过。
retained-hit保留touch初始view后长按有true回调。最终无临时trace小包
ContentB/PID49756 hash194bab7ffe1a76a5通过；双Counter/PID51134观察
150.72秒、六张连续截图、十次交叉点击全部通过，后台timer/HTTP持续，
finally停止宿主和fixture。纹理95/89仍增长，PSS739715kB，非内存通过。
生成page与临时profile已恢复，正常HAP复装；最终Toggle/PID54933两次
短点无回调、两长按true/false、sampleCount0；SwiftUI状态区仍红。
用户指出thumb圆圈偏下越轨，确实此前漏检几何；Toggle外观未通过。
现继续查thumb图像/坐标，不用控件专用offset。临时wire/GR日志已撤回。
磁盘15GiB，保留8GiB，不新建target/重打cache，原goal active。

## 2026-11-18 用户指定 Toggle 实测（最新）

先读当日专题最后三节。用户要求安装原swiftui.toggle并测试切换/长按。
已用当前共享模板在同包1000041重建同名小feature；未重编译guest，
原SHA bdfa0ffa…，UUID f866fea868a53cf5a46d6a25e277abbe与loaded匹配。
正常b8a5c78 HSP上PID1019/TID1323实际SwiftUI开关出帧；点击及1.506秒
长按均未切换、无valueChanged。开关/状态ROI四张截图与before像素相同。
sceneEventCallbacks仅1，未见实际Delivering touch；输入到宿主不等于
guest交互通过。Liquid Glass未验证，不能先归因shader。证据toggle-request/。
发现既有UISwitch强制setOn/sendActions兜底，本次未命中，后续不能把
此兜底当原生手势。临时profile行构建后已恢复HEAD，生成模块仍在本地
且HAP已安装。手机保留Toggle供用户查看，接续先查实际PID/画面。

上一项completed-renderer-release一次释放诊断仅ContentB控制通过，
尚未跨16帧测试；因用户转向Toggle，已恢复三个native文件到b8a5c78，
未作为默认策略或用于Toggle。原多guest目标保持active；先查Toggle输入
callback停在哪一步，再续资源/生命周期验收。磁盘仍守8GiB保护线。

## 2026-11-18 完成通知修正（最新）

main实施真实backend状态驱动Metal scheduled/completed通知，在commit/
wait/frame fence安全边界、guest gate重获且map锁外执行，commit持有
self并防重入重复通知。非任意idle调用者的完整异步Metal实现，错误分支
尚未设备验收。先读当日专题最后三节。

首轮completion-notify因IOSurface追踪页selector32未处理失败；后补
严格布局校验返回真实Unsupported，Apple使用自身fallback，不伪造页。
IOKit13项、managed谓词1项通过。completion-notify-iokit/冻结小HSP与源码。
控制采集增加标签曾11个超限，false保留；工具改10标签。同PID54885
独立日志证明正确ContentB hash、两次有效handler，补充控制通过。

单A PID56403约98秒保存61paint、124完成handler全部有效调用/释放，
texture65仍增长。同包双App PID58408约149秒观察、六张动态截图、
十次交叉点击均通过，两端Clicks5、后台timer/HTTP继续。最终handler
A182/B176均有效并释放，scheduled亦匹配；按钮文字正向/圆角再通过。
额外末采样B正处帧内busy/poison预置、fence88/87，不能称该帧已完成或
持久fault；各输入步骤保存时poison=false。计划force-stop后PID为空、
fixture已退出，未留下泄漏测试长跑。磁盘19GiB，守8GiB，不新建target。

资源未修：双端texture95/92、buffer各2；PSS648148→723075kB，
GL266188→331928kB。原生生命周期、关闭回收重开、resize、新10次冷启、
完整Liquid Glass仍待验证，goal active。下一步可基于及时通知后的真实
context完成序号再定位纹理owner/清理等待，禁止沿用旧失败周期retire。
下面“尚未实施/工作区干净”等为较早检查点，以上面与Git为准。

## 2026-11-18 午后续接（最新）

先看当日专题最后几节，本轮heap/handler统计/observer修正已提交main；
工作区干净，测试已停止。收尾df约19GiB，仍保留8GiB保护线。
16帧CARenderer回收候选失败：第一次在renderer release查询未实现heap，
进入全局协议转发fault；已按SDK给独立分配Texture/Buffer实现heap=nil。
加入heap后越过fault，但主线程清理阻塞，timer停在15、HTTP worker继续。
两次周期候选已撤回；不得作为正常默认包或称已修纹理增长。
当前正常源码不含周期回收/临时vtable或ISA探针；HSP standalone-heap/，
ContentB控制通过；同PID39493双App150秒观察、六张动态显示与十次交叉
点击通过。原HTTP服务到期导致第一次输入前置检查失败；保持原PID，
新有界服务补验后明确停止宿主和服务。详情见专题与standalone-heap/。
单点PSS862613kB/GL463188kB，不当作内存稳定证明。
新增observer发现真实finished终态时保存证据后报非零，正常预算届满不当
作终止；3个HDC重放测试和既有managed测试通过。

iOS真实_MTLCommandBuffer方法表106项已按dyld源码解码；已验证
WithStartTime的didSchedule/didComplete实际ABI与清空handler逻辑。
Mac纯CPU helper检查显示释放前后各恰调用1次，只是补充证据，不是iOS
GPU验收。下一步接入真实backend完成通知，不能继续只依赖CB析构触发；
尚未实施。保留回调owner、guest gate、self生命周期及exactly-once守卫。

Harmonios-stable仍是干净c79d997旧恢复worktree，不是当前开发目录；
main的唯一host-tools-target缓存仍符号链接到它，清理前必须迁移缓存。
实际三个recovery目录当前已不存在，Git仅留prunable旧条目，本轮未删。

## 2026-11-18 当前续接（较早）

先读single-host-multiguest-2026-11-18.md。用户本轮优先按钮问题：
标题倒置已在原legacy按钮修复，CATintedImage必须按ObjC类名识别，
其CF描述只是通用CFType；首次/连续帧均用实际CALayer CG绘制转换。
Counter默认改为真实UIKit filled配置+Large圆角，保留显式legacy/glass。
button-filled/PID25150双App六次截图的文字方向/四角像素、持续Timer/HTTP、
十次交叉点击均通过，各clicks5；方向/尖角负对照分别被拒绝。小HSP
ContentB控制通过一次，未扩大为新产物10次冷启动。

Glass已实际请求并做条纹对照：PID39293的按钮内部过渡0.816px、外部0.800px，
条纹仍锐利，只观测到透明混色，完整模糊/折射未验收。不可先认定shader根因；
需区分UIKit效果策略/SDK/AX/scene traits与实际滤镜路径。原生模拟器安装协调
服务阻塞，原生完整截图参考尚未取得；失败源码/采样/取消与恢复均有记录。

按钮修正提交main 0a92feb，双App的input/display/appearance结果与冻结
filled HAP保留artifacts/multiguest-20261118/button-filled/。新builder保存
源码与命令快照，stage_inputs只换小target并先APFS备份。

发现恢复旧时间戳导致Ninja沿用旧native中间产物：stage_inputs现touch
executable强制重新打包，A实测source/abi-plan SHA一致。新增
verify_packaged_guest.py在安装前校验manifest SHA和LC_UUID在native ELF
中的身份witness，真实Glass native+filled raw负例实际拒绝且从未安装。
runtime新sourceImageUuid读取实际target descriptor；observer可比较包与
loaded image（旧runtime无字段不冒充已测）。这是图像身份检查，不等于
完整AOT正确性或设备安装包全字节readback。

纹理RR有界诊断实际跑单A PID58052：100.59秒62paint/0失败，Timer63/
HTTP131，loaded UUID相同且正向圆角再通过；texture66持续增长、buffer3，
124完成回调handle有效，首8动态纹理只见create未进审计RR方法。诊断未修
泄漏，已冻结到texture-ownership-filled/，撤回显式RR override，保留
loaded UUID功能。常用无RR新HSP位于normal-button-identity/；设备控制及
收尾状态见当日专题末尾，不沿用诊断包作为正常默认产物。
新增无RR覆盖的前8次纹理caller诊断，texture-creator/单A PID64437
61paint/0失败、Timer63/HTTP125、方向/圆角再通过，纹理65仍增长。
实际创建caller映射QuartzCore 0x18450c804（函数0x18450c5dc），
newTextureWithDescriptor:返回值保存在内部owner的+64字段；当前纹理
retain/release IMP映射libobjc默认实现。下一步查该QuartzCore内部owner
销毁/缓存驱逐；具体C++类仍未确认，不能称已修内存。反汇编与VM证据
见当日专题及texture-creator/cache-analysis。宿主和fixture已计划停止。
下一轮texture-owner/临时ARM只读探针实际发现owner/source地址会复用，
旧纹理仍在，不能再假设所有CPU owner永不回收。source表已映射QuartzCore
AUTH_CONST 0x1e8ffe8d0；前两slot到0x184514f6c，再到0x1844cb5f4清理路径，
类名与动态清理命中仍未确认。单A PID5722 62paint/0失败、真实计时/HTTP/
按钮通过，texture66仍增长；诊断已停止，临时硬编码探针撤回，恢复安装
texture-creator冻结常用HSP。详见当日专题末尾。
新增cache-pointers可读取原split cache或磁盘节省HSP+HMDATA01回退，
按实际slide chain/metadata CRC解码表，拒绝无链null slot及非法范围；
12项真实vtable和四个负例通过。不恢复GB级sidecars，host CLI已更新，
旧CLI与前后hash已冻结。main唯一研发目录，磁盘约13GiB，守住8GiB，
复用唯一host target但工具依赖重编译消耗约1GiB；无新worktree/cache重打。
原goal active：纹理增长、原生生命周期、关闭/join/回收重开、resize及最新
冷启动重复门槛仍未完成。完整Liquid Glass仍未验收。

## 2026-11-17 当前续接（优先）

先读single-host-multiguest-2026-11-17.md最新小节，再查11月16日历史。
当前唯一研发/构建目录/Users/oboard/Development/Harmonios，分支main；
stable/recovery worktree保留恢复对照，不在其中继续研发或重复构建cache。
旧10/10出帧基线独立保留；最近每个新HSP只有ContentB1/1控制，不扩写为10/10。

已提交关键进展：0bdd5b5真实Mach timer portset/vector协议，840410d默认无采样，
e53fb83有界帧诊断历史（4096详细有效帧/64展示帧/64session累计摘要），
3786028每guest主RunLoop Mach事件源与统一触摸drain守卫。源码现在已在设备
构建/安装，不再沿用早期“帧历史尚未安装”的状态。状态轮询可能滞后，业务
以独立新HTTP收据为准，不用state.running代替计时/网络推进。

最新复用renderer检查点：artifacts/multiguest-20261117/reusable-renderer-first/。
小HSP与源码SHA/提交在stage-manifest.json，cache UUID/Metal/backend未改。
ContentB PID24792，37.48秒原hash0x194bab7ffe1a76a5出帧。双Counter PID27202，
A/B后台33.25/50.16秒ticks分别+33/+50，正常HTTP继续；同PID两轮共20次
交叉点击通过，各clicks10。每guest renderer1/texture1，已观察12次渲染，
fence created12/released12、poison=false。root和输入隔离子门槛通过，非完整goal。

按guest复用CARenderer/texture/queue，正常每帧guest autorelease pool与明确
释放的Rust完成栅栏；GPU等待期间不调用Apple方法。中断时poison阻止无限
重建。真正resize使用公共setDestination，但本轮未设备验收resize；私有Metal
facade shell及managed owner stop/join/detach的完整回收仍待审计。

同次PSS：单A374012KiB、双App550811KiB，首次十次切换点击552290→563373KiB
（+11083KiB约10.8MiB），第二轮→566300KiB（+2927KiB约2.9MiB）。前版
同类实验首轮+175902KiB（约171.8MiB）；改善是观察结果，非长期上限/无泄漏证明。
完整原文与memory-summary.json都保留。磁盘约11GiB，保持8GiB保留线，不重打cache。

下一步：正常guest事件/真实timer驱动的持续绘制（目前画面仍只在snapshot
触发点更新），用精简刷新替代重复scene bringup；恢复前台状态轮询，处理按钮
文字倒置、原生生命周期、关闭回收/重开，最后当前完整产物重复冷启动门槛。
周期绘制尚未启用，不能把12次重复渲染写成连续显示通过。goal保持active。
下轮先确认PID27202与600秒server的实际状态，不因失去收据自动重启guest。

### 最新持续显示与资源诊断（覆盖前述下一步）

context/layer绑定顺序恢复后，continuous-context-order/PID65141已通过
双App各三次截图：Timer A506/511/515、B258/262/266，与手机HTTP收据匹配，
新native帧非重放且hash变化；10次交叉点击与屏幕Clicks5同步通过。
刷新由真实guest timer接收/输入/可见性事件触发，在原guest主RunLoop执行，
后台不绘制但原NSTimer和HTTP继续。不是host模拟计时或叠加文字。

资源仍未通过：真实重绘PSS1202178→1666646KiB（约442秒），已主动停止。
live-handles单A PID22732每帧多一个texture/buffer，632帧后635/632。
公共object_dispose实验PID31704销毁73个CB后77texture/74buffer，未解决。
最新command-super-dispose尝试真实CB基类dealloc，ContentB PID38749
42.65秒同hash通过，单A PID40286完成71次paint/CBdispose，buffer稳定3但texture75。
同包双guest PID42148显示与10次交叉点击复验通过，A/B各clicks5，
最终截图B Timer158/Clicks5；两边buffer3，texture仍增至80/109。
取证后主动force-stop，PSS670391→736799KiB，非稳定内存通过。
不能将这个实验或6f的静态低增长称为长期内存稳定；详见当日专题末尾。
HDC Offline后已按用户确认的原地址重连，无需computer use。当前main，
约17GiB可用，保留8GiB；不重打cache/不新增Rust target。
资源/resize/原生生命周期/关闭回收重开与最新产物10/10仍未完成，goal active。

### 最新CB回调生命周期修正（覆盖上面实验下一步）

本轮定位独立错误：旧Dealloc在Apple基类析构回调前擦除map/释放Rust。
continuous-callback-handle-audit/PID8820的116次真实completed回调全无句柄。
现保留map和Rust直到基类清理/回调返回，再按外部key清表释放，避免访问
已free的self存储。continuous-callback-handle-lifetime已冻结HSP和源码；
控制PID11798同hash通过，单A PID13707的144次完成回调全读到有效Completed。

同包双App PID15901：截图A139/143/149、B106/111/116，10次交叉点击通过，
两边各clicks5，背景timer/HTTP继续；496次完成回调全有效、WithoutHandle0，
两端自校准均通过。native session两线程各2000通过（非Apple/GPU验证）。
取证后已明确force-stop，恢复时先查实际状态，不用失去收据推断进程终止。

纹理仍未解决：最终A texture112/B133、buffer各3，PSS667257→734999KiB。
restore-contents候选未改善；detach-layer虽texture4却导致静态hash，已撤回。
所有负面对照/操作/恢复在当日专题末尾。不要再次把静态低增长或假设“完成
回调完全未执行”当正确方向。下一步追旧600x260文字纹理最后ownership。
设备安装HSP直接sha256读取被权限拒绝，不能声称字节readback已匹配。
当前main，磁盘约18GiB，守住8GiB，不重打cache/不新建Rust target。
原生生命周期、关闭/join/回收/重开、resize、最新10次冷启动仍未验收，goal active。

## 2026-11-16 当前续接（历史）

目标已设为active：单宿主两个真实iOS guest都保持运行，后台计时与网络继续。
先读 `single-host-multiguest-2026-11-16.md`，包含前轮最后实验补记、
已通过的设备内核/签名映射证据、复现命令与本轮进展。
两个真实UIKit App同PID出帧/切换已通过；完整计时/网络/输入验收尚未通过。
原main已由用户提交到d7bc408。现按用户要求将stable实现提交并整合回main；
当前唯一研发工作区为/Users/oboard/Development/Harmonios（main）。
stable保留旧构建与冻结产物供恢复，不再继续在那里修改源码。
用户已解锁，Mach-O双实例设备执行已通过（v1000007/PID48949），
等待钩子/计时/TCP独立，A停止后B继续。随后在原宿主内的诊断feature中
复用已安装cache，Apple strlen两个alias的30组测试通过（PID52919）。
原ContentMatrixB仍冷启动出帧（PID53260/hash0x194bab7ffe1a76a5）。
完整dyld/UIKit双App未通过。cache VM已改为HmCacheImage独立上下文：
设备PID63161两个真实cache alias各加载2页，私有写入、deferred指针重定位、
两线程各1000次堆读写、跨guest拒绝及A heap释放后B存活通过。
新hmruntime已构建并安装（仍1000041），PID65077日志确认per-image-v1，
ContentMatrixB仍冷启动同hash出帧。原旧HSP已保存在pre-memory-context，
新包/哈希/诊断结果详见当日专题末尾。全UIKit多开和10/10未完成。
诊断PID2816又通过两份bootstrap dyld私有映射7段初始化/权限检查，尚未
执行dyld入口。随后target快照/私有映射与线程scope已实现；PID6816每线程
1000次选择/嵌套恢复通过，legacy不同target绑定仍返回-2。
新scoped-v1已接入启动/worker线程并安装，PID8471约33秒同hash出帧。
GuestSessionState已接入process/worker、等待门、触摸队列、窗口、render-server
地址、字体IMP等；PID13533设备隔离通过，实际Mach-O新等待门/取消后B继续。
新session运行时已安装，PID15177日志确认per-guest-v1，约35秒同hash出帧。
ObjC AOT已按HmCacheImage隔离，生产HmSignedGuestView RAII mapper已加入。
首轮发现4KiB/16KiB映射对齐缺口，修正后PID21097/23678各8池隔离通过。
新ObjC runtime已安装，PID26324日志确认per-image-v1，约35秒同hash出帧。
owner/prepared-cache已接通真实UIKit：最初private出帧不稳定，线程采样发现
图形桥接把硬件PAC指针交给普通ELF BLR，停在带PAC高位的object_getClass。
已修正CodePointer/HostImplementation的host/guest调用约定，固定HSP/HAP
private连续冷启动10/10同hash通过（30.05..34.02秒）；最后legacy对照也通过。
冻结包private-ui-elf-abi-{runtime,contentb}-1000041.{hsp,hap}，精确名字/清单/
恢复命令见专题末尾；主证据private-ui-elf-abi-cold-gate.json。
目前仍一份private实验owner，180秒诊断上限/单槽保护在；private输入尚未路由。
renderer runtime/facade/entries/guest对象表和scene HID/exception/fault标志已按
session归属；设备PID47910隔离检查通过，native两线程各2000次通过。
最终新包private PID51152和legacy PID52077各一次同hash出帧通过，非10/10。
冻结renderer-session-{runtime,contentb}-1000041.{hsp,hap}，清单renderer-session-
stage-manifest.json；旧elf-abi包10/10仍独立保留，详见专题末尾。
共享signal router已实现并pin模块；host两线程各2000次和设备PID56289
Mach-O计时/TCP通过。private Execute不再用全局锁，legacy probeMutex仍保留。
managed registry/loader/逻辑PID/输入handle已接入真实App，PID61678出帧并
超过3分钟继续执行；新帧ID版本PID2567出帧guestSessionId=1000。最终同包
legacy控制PID2685也通过。冻结managed-identity-{runtime,contentb}-1000041
安装包及managed-identity-stage-manifest.json；各1次，不是新包10/10。
上传曾60秒超时，已确认partial HSP后同包重传通过；完整失败/恢复见专题。
managed线程取消诊断时限，旧diagnostic仍180秒；registry暂限两槽且closed
owner保留，关闭/重开和资源回收尚未设备验证。single-slot private诊断仍保留。
surface/window/最后帧已按session独立，background保留最后帧且不提交，
foreground重放；FrameDiagnostics区分presented/replayed，不把后台帧算可见。
各Ability的Want/visibility/safearea改为LocalStorage；首次漏@Entry shared
绑定导致legacy错路已纠正，失败证据保留。普通无参数启动默认managed；
旧legacy需managedGuest=false，privateGuest=true仍保留旧实验入口。
ContentMatrixA小feature guest_contentmatrixa_44eb1db5/Guest_b8adf0c7Ability
已构建、安装并加入CLI目录。two-managed-first/ PID15296及资源控制PID19010
两真实UIKit App都出帧和B/A/B/A切换；最终无参数门槛PID34264完整自动PASS。
B hash0x194bab7ffe1a76a5，A hash0x178c3c3816d240a5，均1272x2860，各自ID。
最终同次PSS单B375.18MiB、双App555.34MiB（单点，含host/GPU，非长期上限）。
冻结two-managed-{runtime,contenta,contentb}-1000041.{hsp,hap}及清单
 two-managed-stage-manifest.json；原10/10基线另保留，新包未做10/10。
observer发现两次遥测时序缺口已校准：同PID补证，不改写原false目录；详见专题。
本轮最后有意aa force-stop清理设备负载，不假定34264仍存活；goal仍active。
下一步真实UIKit计时/HTTP socket/UIButton验收App，验证后台与输入内容，
随后处理原生lifecycle、idle等待CPU、关闭回收/重开、frame history与debug报告。
不能把两色静态App的RootCPU增长当作计时/网络/交互已完成。legacy锁和target
冲突保护保留；managed暂两槽，closed owner仍保留，native stop/join未设备验收。
主证据目录：main artifacts/multiguest-20261116/。
磁盘约13.4GiB，保留8GiB，不重打包巨大cache。

## 最新路线变更（优先于下文历史步骤）

用户晚间改为优先 **单个 Harmony 宿主、多线程承载多个 iOS guest、共享
系统资源**，不再继续每 guest 独立宿主应用。独立宿主完整打包已停止。
先读 `single-host-multiguest-2026-11-13.md`：包含真实源码障碍、共享/私有
边界、设备内存采样和最小实验门槛；尚未实现完整单宿主多开。
下文独立宿主续接步骤是历史检查点，**不要按旧路线继续生成独立应用**。

CLI 已登录；A/B 两个小探针的签名均生成、签名构建和安装成功，仅 A
启动；没有继续做它们的双 App 交互验收。官方 CLI 路线已打通。
APFS 克隆去重又释放约 4.6 GiB；当前约 16 GiB 可用，保留完整 SHA。

## 当前目标与用户决定（历史过程）

在可出帧基线上恢复后续能力：多个 guest 安装、手机真正多开、网络连接。
用户明确优先“每个 guest 独立宿主应用”；不要继续用同包 UIAbility 配置
冒充手机独立进程。SpringBoard 暂不作为稳定应用恢复的主线。
用户要求优先命令行；图形界面仅在没有足够专用接口时使用。
用户提示电脑磁盘紧张，整个研发过程必须管理空间。

## 工作区与当前入口

| 路径 | 用途 |
| --- | --- |
| `/Users/oboard/Development/Harmonios` | 当前main研发/构建工作区及证据主目录 |
| `/Users/oboard/Development/Harmonios-stable` | 已提交恢复分支c79d997，保留旧构建与产物；不再研发 |
| `/Users/oboard/Development/Harmonios-recovery-2ed529` | 已验证的旧基线源码对照，不重建缓存 |
| `/Users/oboard/Development/Harmonios-recovery-ff1394a` | 已验证的网络恢复源码对照，不重建缓存 |
| `/Users/oboard/Development/Harmonios-recovery-head` | 失败的 HEAD 源码对照，不重建缓存 |

恢复分支实现已提交c79d997，整合保留main历史与文档。不要reset/clean。
main中用户原有的三个服务源码继续保留（已由d7bc408跟踪）：
`runtime/src/services/logd.rs`、`mobilegestalt.rs`、`springboard_listener.rs`。

## 今天做过什么，分别在哪里读

1. **完整历史恢复实验**：本目录 `recovery-experiment-2026-11-13.md`。
   固定 guest/输入、三源码点构建部署、2ed529 10/10、ff1394a 3/3、HEAD
   0/2、Darwin ABI 差异与图形边界、恢复命令、签名产物与哈希。
   原始证据 `artifacts/recovery-20261113/`，包括 REPORT.md、输入清单、
   截图、每次冷启动记录、部署日志、sysroot 27 文件、签名 HAP/HSP。
2. **能力移植、网络、多开、空间清理和签名**：
   `/Users/oboard/Development/Harmonios-stable/docs/stable-multiapp-network-2026-11-13.md`。
   包括选取/保留的实现、实际设备结论、未完成边界、所有新增脚本、
   独立宿主生成方法、磁盘保护和晚间 CLI 签名纠正。
3. **后半轮原始证据**：main `artifacts/stable-multiapp-network/`。
   frame、network-verdict、guest/server 网络日志、安装输出、测试输出、
   disk-cleanup-phase1..4、standalone 编译与磁盘拦截证据。

## 当前可信结论与不能越界的说法

- 2ed529 十次冷启动通过；网络完整恢复点 ff1394a 三次通过。
- 移植版本两次冷启动通过（30.56、31.58 秒，后一次在新增网络 guest
  安装之后），与基线同 hash；不是移植版本 10/10 验收完成。
- 真实 iOS NetEcho 三轮 TCP 收发与独立 Mac 服务端 93 字节/哈希匹配，
  errno/readiness 有证据；DNS/TLS/HTTP 尚未验收。
- NetEcho 外层 debug 60 秒超时等待图形诊断报告；网络判定单独通过，
  不能把这个外层超时写成网络失败或把它改成全功能 PASS。
- 同包动态隔离在本手机不生效。两个独立小探针已签名、构建、安装，
  之后按用户决定停止独立应用路线；单宿主内核并发与最小签名映射设备
  检查已通过。11月16日真正执行Mach-O代码、计时/TCP及Apple cache私有VM检查已通过；
  两个真实UIKit App同PID出帧切换已验收；后台计时/网络/输入尚未验收。
- HEAD Darwin direct bridge 存在 x1 指针 ABI 问题，但未证明它就是出帧
  回归根因。不要把 daa2583 写成设备二分确定的坏提交。

## 旧路线续接步骤（已暂停，不作为当前指令）

1. 检查 `df -h .`。约 11 GiB 可用；完整打包要求约 17.2 GiB（含 8 GiB
   余量），目前必须被阻止。不要绕过 guard 或删除固件/基线换空间。
2. `cd /Users/oboard/Development/Harmonios-stable`。只能用
   `artifacts/bin/harmonios`，不要用 PATH 中旧 `~/.cargo/bin/harmonios`。
   重建工具用 `tools/build_host_tools.sh`，唯一 host cache 约 0.55 GiB。
3. 本地官方 DevEco CLI：`artifacts/deveco-cli/node_modules/.bin/devecocli`，
   固定 1.3.0-stable。运行前 PATH 加 DevEco 的 tools/node/bin。
   IDE 与 CLI 独立登录；CLI auth login 已成功完成，auth status 已确认。
   probea 的 signature generate 已成功生成新 profile。不要抓取/拷贝 IDE token。
4. 在 `artifacts/standalone-hosts/fun.oboard.harmonios.probea`、probeb 两个
   小工程分别运行绝对路径 CLI `signature generate --product default`。
   现有 main profile 只允许 fun.oboard.hamintosh，不能用于新包名。
5. 用 `python3 tools/build_standalone_host.py <project>` 依次构建小探针，
   检查 signed HAP、profile bundle、真实设备安装回执。
6. HDC 安装/启动两个独立 bundle，记录不同 PID、计数点击、切换后值
   保持、进程持续存活。小探针通过仍不等于完整 guest 多开通过。
7. 解决完整打包的空间条件后再推进 contentmatrix 与 network 两个完整
   工程。每个 bundle 需要自己的签名、sysroot 和 cache-data.pack。
   当前生成脚本没有自动跨 bundle 部署数据和 launcher 目录更新。

设备：`10.0.0.140:37269`（重连后要重新确认）。HDC：
`/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc`。
基线 guest `org.harmonios.contentmatrix.b`，模块
`guest_contentmatrixb_2db154a6`，ability `Guest_b231ce91Ability`。
NetEcho 为 `org.harmonios.net.echo`，模块 `guest_netecho_44ed6b41`。

## 今日失败和防踩坑

- 构建 cache HSP 曾 ENOSPC；已暂停构建再清可重建缓存，清理约 17 GiB。
  已保留 signed artifacts、源固件、cache 和精确链接的 Rust 静态库。
- 多源码点各自产生 Rust/Cargo/.cxx 缓存会迅速填满盘。保留旧 CLI
  二进制，旧 target 不重建；新工具/模板复用当前 CLI。
- fresh registry 的版本计数会低于 AppScope.versionCode；已改 max+1，
  避免误降级。当前共享宿主版本 1000041。
- 同版本安装成功不保证替换了已提取 native so；不能只看 bm 成功。
- 模块 target/loader 固定同名会互相覆盖；必须使用唯一模块名 .so。
- 普通 run 全局 force-stop 会误杀同宿主其他 guest；已改唤起。显式
  debug 冷启动和 probe_frame.py 仍有 force-stop，只用于有意冷启动。
- 新 BL fixture 和旧 C 桥 ABI 不一致；稳定分支保留 BRK 路径。
- 原 profile 不能跨 bundle。IDE 自动签名网络/GRS 错误不等于账号权限
  错误；先查 CLI 和实际网络，不要反复点界面。
- DevEco CLI 通过 npm 单独分发，不在当前 IDE 安装目录。官方支持
  signature generate；先前认为必须用界面的判断已纠正。
- IDE 与 CLI 账号状态独立；用户登录 IDE 不能视为 CLI 已授权。
- 设备安装目录无法读取公共 HAP/HSP 原始字节；区分上传哈希、安装回执
  和真正安装后 readback，不能声称已经核对了后者。

新增事实、命令或失败后，应先更新相关专题，再更新本入口的当前状态。
文档不得保存私钥、密码、token、OAuth code 或带凭据的 URL。

## 2026-11-16 提交与工作区整合

用户明确要求提交当前重大进展，后续回main研发。提交范围包含恢复基线上的
多guest owner/cache/ObjC/renderer/surface隔离、signal router、managed registry、
共享宿主安装工具与设备验收工具。现有two-managed冻结包与旧10/10包保留。
Counter新入口SUB SP回放已通过native/Rust定向测试，原ContentB设备控制通过。
最新dualcounter-entitled-first/ PID54478：A真实入口执行、window建立，
1272x2860 guest-layer-snapshot hash0xb1684ffa3efd1ce5；90秒只见launch事件，
未见NSTimer tick/HTTP收发成功证据。不能将其记为完整后台计时/网络通过。
当前目标保持active；下一步先定位真实Counter更新路径。
整合必须保留main原有服务源码与研究文档，稳定路径采用已验证的恢复实现，
不能将main后续SpringBoard试验修改自动混入已验证基线后继续沿用旧验收结论。
签名产物、生成guest、sysroot/cache、密钥和构建缓存不进入Git提交。

main整合采用明确源码边界：native/runtime/harmonios/hmruntime/templates、
converter及测试恢复为c79d997中实际验证的版本，不自动拼入后续SpringBoard
推进行为。main独有的服务源码、研究文档、网站及其他文件保留；旧main历史
是merge父提交，可恢复，非删除研究历史。精确路径清单在
artifacts/multiguest-20261116/main-integration/stable-build-source-paths.json。
main上的entry replay、renderer isolation、signal router、observer测试均通过。
生成App输入用APFS clone迁移，原main ContentB目录保存在main-integration/；
克隆的旧绝对路径build状态移到证据目录，后续在main重新生成。host CLI已
克隆到main artifacts/bin/harmonios，host-tools-target暂引用原唯一缓存。
main首次构建即使复制旧Rust archive，Ninja无旧命令记录仍触发Rust重编译；
不能假定仅修改mtime可以可靠跳过。只构建小hmruntime，未重打巨大cache。

main整合完成：edab852，main小HSP构建151.465秒成功，设备PID61089
managed ContentB控制36.84秒同hash出帧。main-integration/main-stage-manifest.json
与main-runtime-1000041.hsp已冻结；恢复命令/证据见专题最后一节。
当前约12GiB可用；goal仍active。下一步从Counter stage28原始故障开始，
不是先猜NSTimer/socket：viewDidLoad只改了背景色，子view/timer/network未建成。

11月17日新增实测：UIFontSystem=2后正文可读，按钮文字仍上下方向异常。
首次点击A加2，已移除UIButton重复sendActions；新包A/B各一次都加1，
但交叉隔离门槛失败：PID27014的A随后dyld-execution-fault，没有点击B后
A新收据。原false结果保留，不能记完整输入/后台验收通过。
采样可能侵入native等待：已改默认关闭，仅getGuestSessionState(handle,true)
显式请求，并补errno/SA_RESTART。新终态字段和root detail待设备控制；
下一步默认无采样复验持续运行，再从真实终态追计时，不扩大旁路。

最新实质进展：Mach timer portset/vector/接收端header/trailer已修正。
新包ContentB控制PID44866同hash通过；PID46979双Counter真正后台计时+HTTP
子门槛通过：A后台30秒ticks+30、B后台31秒ticks+31，独立手机收据匹配。
原NSTimer继续约14分钟，A ticks867/B829；不是host模拟计数。
当前包A输入新收据1/B0通过，但B再点击后无B新收据，false原样保留；
state running并不能证明业务推进。前台画面只在旧snapshot触发点更新，
与真实timer值不一致；生命周期也未验收。goal仍active，不标完整通过。
下一步guest CFRunLoop正常事件源处理输入/生命周期/刷新，并先解决一次性
CARenderer资源不释放与frame history无界；不得盲开循环snapshot。详情见
11月17日专题末尾、mach-timer-portset/background-timer-http-result.json。

检查点已提交：9cc3d0b/0bdd5b5/840410d，细节与恢复命令见当日专题最后
一节。冻结timer新HSP、Rust/source hash与两个未改Counter IPA都在main
artifacts/multiguest-20261117/mach-timer-portset/。不能将后台timer+HTTP
子门槛true当作完整goal通过；最新B输入与连续显示、生命周期仍未通过。
