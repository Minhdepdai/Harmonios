# 2026-11-19 单宿主续接：渲染性能、裁剪与默认玻璃

先读development-state和11月18日末尾。目标仍为单宿主双真实guest、
共享可共享资源、后台timer/HTTP、独立输入/状态/生命周期，不缩范围。
上一轮属progress：公平ready调度wire负例/248项测试、真实短点与双App
回归已得到证据；尚未提交（main fd68c58之后的候选仍在工作区）。

## 接续权威状态

当前设备10.0.0.140:37269，宿主PID30401持续存在，并未因验收超时
重启。11月19日01:34实际Toggle handle1000仍running但surfaceVisible
false；用户另已在同PID打开Counter A handle1001，visible true，两者
source UUID不同。不能把原先“仅Toggle留机”当当前状态。磁盘16GiB，
保护线8GiB；未执行清理，不能将空间回升算本轮释放。

新native输入工具加新帧门槛后12秒超时，原件保存11月18日toggle-
timing/clean-fair-ready/native-input-with-frames/。失败时真实state有效
帧38→43，原guest新callback sequence19/isOn=true，但工具只读Recovery-
Frames首帧sequence1，漏收HarmoniosScene的Continuous frame。这是采集
缺口，不能判guest终止或交互回归；已保留false，补收真实native帧标签
和按session id过滤。后续用户切换到Counter导致“无可见Toggle”则是
真实前台状态，不绕过可见身份检查。一次分析脚本把*-pid.log当数字
poll序号解析失败，已用文件名尾段isdigit过滤重读；未重启应用。

## 用户新反馈与只读采集

用户明确指出肉眼掉帧、绿色轨道切换中矩形（clip失效）、Liquid Glass
没有默认启用。这三项分开验收，不再用静态圆圈中线或callback替代。
同PID调用aa start已有Toggle ability回前台，不创建新guest/新宿主；
现先采12秒连续显示截图和native帧日志，保存artifacts/multiguest-
20261119/visual-perf/。首张立即截图正处宿主窗口动画，外框圆角/缩放
不作为稳定guest几何；脚本再等1秒后两次真实短点。截图采样含HDC/
WindowManager开销，不当作无扰动FPS；native帧timestamp另算。

使用swiftui-liquid-glass技能核对新SDK标准控件采用条件；官方明确
开关/segmented控件thumb在交互时自动有Liquid Glass：
https://developer.apple.com/videos/play/wwdc2025/284/?time=533
https://developer.apple.com/documentation/technologyoverviews/adopting-liquid-glass
原Info.plist DTSDKName iphoneos27.0、MinimumOSVersion27，无
UIDesignRequiresCompatibility。不能以“fixture没手动glassEffect”解释
系统Toggle默认缺失，不改guest代码伪造效果。需查链接SDK识别、traits/
辅助功能/系统设置与真实滤镜/渲染路径。

当前源码发现DepthReadsStencil/DepthWritesStencil固定false，encoder
未列depth/stencil状态入口，带depth/stencil attachment则明确拒绝；
尚未证明本次圆角使用stencil，必须读实际调用，不凭此先改mask坐标。
先采动态clip失败证据和帧时间，再加分阶段耗时/实际管线诊断。
CLI uitest --help不支持（help为子命令）；shell无screenrecord/recorder，
用snapshot_display连续采样，未用computer use。

## 当前证据（同PID30401，不重启）

12秒采16张显示截图，frame002、010、011明确绿色矩形；绿色bbox四角
10×10占比分别约0.9~1.0，静止frame000/012四角均0。不是主观错觉。
contact sheet与原件visual-perf/transition-contact.png、green-corners.json。
原生活动相邻帧出现约0.38~1.17秒间隔；夹有长idle，不能把全部间隔
平均当FPS。保留原帧timestamp序列native-frames.json，后续分阶段计时。

补Continuous frame后，新输入工具在同PID、两guest都活着时复验2次
短点通过：每次只有1个新原guest callback、新presented非replayed帧、
validFrameCount/sequence推进、原生绿色比例随bool切换、JPEG SHA保存。
采集修正文件native-input-frame-fix/，原12秒false保留。tool的输入PASS
明确不包含transition clip、frame pacing、SwiftUI body或Glass（均null）。
初版Pillow getdata弃用提示已改tobytes，4张旧设备图离线比例完全相等。

先提交已验收的输入调度/验收工具，形成图形修复前可恢复点；随后
profile候选仅加阶段耗时与SDK/traits/clip实际状态，不伪造裁剪或玻璃。
之前无探针clean-fair-ready ContentB原hash通过、双Counter PID27171
150秒观察/六张动态截图/十次点击全通过且清理fixture，详18日末尾。
该候选还存在输入timestamp消费时生成的问题，不能称通用手势阈值正确。

已提交输入可恢复点main b278673（先前8edb957仅本地body超过72列，立即
amend重排，未推送）。工作区后续仅图形诊断变更。默认玻璃核验的SDK
函数签名从Apple官方dyld_priv.h取得并存artifact：uint32_t(void)，无猜
偏移/手动启用。profile小包加入只读UI环境（program SDK/minOS、image0、
OS、app/scene状态、traits和减少透明度）、图层model/presentation radius/
mask、布局/Metal/呈现与编码/fence/readback阶段时间。clip属性读取本身
有开销，计时结果注明诊断负担，不当最终帧率；不修改这些属性。
现在原PID30401动态失败证据已完整保存，将为安装profile HSP明确
force-stop并冷启一次，只装小HSP，不重打cache/改原guest。用户当前
Counter与Toggle的共存已保存，OS force-stop不是原生guest关闭回收验收。

## 阶段计时、环境与首个性能修正

profile HSP计划冷启PID46745，原Toggle约49.1秒首帧，原UUID不变。
原生环境实际SDK/minOS均0x1b0000、OS27.0，减少透明度/深色增强均0；
UIApplication却是background(2)，UIWindowScene是unattached(-1)，trait
scale1（宿主pixelRatio3.5）。这只是Glass路径线索，尚非根因证明。
模型/呈现层两个51×31 UIView均cornerRadius15.5、masksToBounds0、
mask=nil；因此不要强制clip或改控件frame掩盖问题。

profile九帧中去首帧，中位present162.540ms、total310.499ms。
GPU温态encode5~43ms、fence1.4~7.7ms、readback16~34ms；初次shader
编译encode1644ms不混入稳态。C++ debug的frame_diagnostics为-O0；
每帧同步遍历全屏FNV和颜色统计。仅对这个纯CPU文件追加-O2，未
优化信号/guest执行桥，Rust本来已release。现有native诊断测试在-O2
通过（记录、来源、hash、JSON、bounded history）。实际编译命令确认
-O0后-O2生效。小HSP构建6.669秒成功；冻结optimized-diagnostics/
含CMake/诊断源码补充hash，计划冷启PID50424约44.2秒首帧，20张
动态采样。去首帧九帧中位present73.567ms、total186.127ms，分别比
前样本低54.7%/40.1%；这是相同HDC采样条件下的有限样本，布局/
clip只读探针仍在，不称60FPS或全部掉帧已修。

发现FunctionNewSpecialized将未显式设置的所有声明常量补0。Apple
官方reset文档明确删除值，MSL的is_function_constant_defined应为false；
backend FunctionConstantValues::defaults也保持undefined。新候选只
传实际indexed/named值；没有人为Glass开关。待设备对照，不能先写
圆角或Glass修复。参考 https://developer.apple.com/documentation/metal/mtlfunctionconstantvalues
与 https://developer.apple.com/metal/Metal-Shading-Language-Specification.pdf
原失败/成功证据均不覆盖，候选undefined-constants/。磁盘此时12GiB，
仍守8GiB；没有新target/cache打包，没有声称清理空间。

## 排除失败候选与基础圆角对照

undefined-constants/PID52034仍首帧/切换成功，但shader显式常量数仍为
60/5；22张采样frame006/013四角全绿，矩形未修。该候选已撤回；
Mac桥接同候选反而报NeedsInput(FunctionConstant53)并abort134，表明
不能只改单边常量默认语义就交付。保留失败日志/源码。旧注释称reset
补0不符合Apple文档，是待单独校准事项，不以此掩盖本次缺陷。

Mac独立CALayer参考最初在renderer绑定前flush，得到green0无效；补
绑定后flush原生scale1获得green1353/corners0。原生3.5并不自动缩放
几何（green仍1353），不能将它作350×280几何参考。bridge必须先
建CAContext并绑定root，否则green0无效；补context后有真实缺陷：
white7411/transparent589、green0，并收到type7(3D)纹理未实现。
这是Mac路径独立缺口，没有在手机日志中找到相同请求，不称手机
Toggle根因。所有源码/错误在rounded-reference/，复用已有101MiB
Rust archive，没有创建target。原生Metal fence使用CARenderer同一queue。

手机小HSP isolated-rounded/PID55174，首次输入前执行两个不可见的
100×80pt/350×280px纯CALayer探针，不提交宿主窗口；显式禁用隐式
动画。radius0绿色19224/corners1156；radius15.5绿色16629/corners12，
两例transparent0、result0。证明圆形cornerRadius基础路径能工作；
该一次性探针不是生产功能，已保存源码后从工作树撤走。

clip-content/PID56554增加只读bg/contents/curve/动画观察，原Toggle
首帧成功且20张切换采样。全部UIKit相关层cornerCurve=continuous；
有绿色实色UIView rgba(.204,.780,.349,1)、radius15.5，切换中
masksToBounds确实0/1变化。未改属性。现只补continuous独立对照，
不能把只测默认circular的前例扩大成全部曲线通过。每次小HSP更换
均为明确的计划冷启，未用观察超时重启。

continuous-rounded/PID58004同一不可见探针追加cornerCurve continuous：
shape0/1/2绿色19224/16629/16629、corners1156/12/12，均无透明洞。
基础continuous也能工作，不能凭UIKit用了continuous就改成circular。
探针再次保存后撤走。下一轮仅只读查询UISwitch/UIView/trait/scene/
application与Glass/Fluid/Design相关的真实selector和cache地址。编辑
脚本曾对InstallGuestSceneEventSource整行断言错误并在set-e退出，
只有scene_runtime过滤器写入，未构建/部署；核对diff后精确修正锚点。
visual-perf所有证据总计303MiB、各小HSP31MiB，磁盘约11GiB，
继续8GiB门槛，未清理target或签名/恢复包。原goal仍active。

## 默认玻璃的实际选择门槛（未验收）

glass-selectors/PID60156约43.9秒首帧；只读方法表与cache反汇编定位
UISwitch +visualElementForTraitCollection: cache+0x4bea924，真实两个
类引用分别UISwitchModernVisualElement与UISwitchDesignLibraryVisualElement。
工厂依赖UIKit默认设计gate，而非由我们的offscreen renderer挑类。
_UIKitFeatures +uncachedSolariumEnabledForCurrentDeviceIdiom 的真实
IMP cache+0x498f0a0；solarium-policy/PID61806读取Solarium0、
controlsShouldAddGlass0、glassUserInterfaceStyle0。函数继续调用真实
SwiftUICore的设计策略；没有改getter/写gate字节。SupportsAquaDuck是
另一个NSUserDefaults可选override，不据此私自设成true。反汇编、
selector解析、原始slice都在glass-selectors/与solarium-policy/。

设备日志FeatureFlags/GlobalDisclosures.plist打开err2，staged sysroot
确实无FeatureFlags。已存在的只读固件挂载/Volumes/Rave24A437.D28OS
与cache同build24A437，SwiftUI.plist Solarium为FeatureComplete且
DisclosureRequired UUID在同固件GlobalDisclosures中Disclosed=true。
未下载/挂载/复制整DMG，也未用模拟器flag冒充固件。

featureflag-resources候选仅向原同名Toggle feature sysroot添加四份
同固件原件：Global/GlobalDisclosures/Domain SwiftUI/UIKit，共22374
字节，保存SHA与原manifest。原manifest仅12文件/2459021字节，不含
多GB cache-data.pack，因此本次marker失效不会重写大cache。小guest
HAP8.510秒构建、5.5MiB，原MachO SHA/UUID/native witness均校验；
profile临时行构建后恢复原件。当前同HSP（solarium-policy）计划冷启
PID64005测试资源补齐；日志GlobalDisclosures已从err2变err0。尚未
见最终策略/画面结论，不称Glass修复。原始/候选manifest和HAP都保留。
注意这些文件被stage至共享私有sysroot后，复装原HAP不会自动删除
额外文件；若候选失败，须显式通过宿主清理这四条路径并恢复manifest，
不能只复装旧包就声称资源环境已还原。磁盘12GiB守8GiB。

## 资源补齐后的实际结果与未完成边界

featureflag-resources/PID64005约46.57秒首帧，Solarium从0变1；
UISwitch从51×31变63×28，实际生成_UILiquidLensView（类名去空格
为_UILiquidLensView，不以截图外观替代类证据）。controlsGlass/
glassStyle仍0，不能称模糊/折射完整启用。21张切换采样全停在关闭
态，随后native-input工具在初始检查明确finished/status dyld-execution-
fault，不是输入PASS。第一触摸后root在libswiftCore cache+0x1cab4b0
(函数起点0x1cab424)读0x4退出；原PID终态/寄存器/反汇编已保存。

发现原CoreUI assets来自模拟器24A434而cache/固件24A437；因此
matched-ui-resources另换同固件全部8份CoreUI原件，连4份FeatureFlags
共12文件的HAP ZIP内容SHA均已核对。原guest executable SHA/UUID
保持一致，小HAP8.249秒构建，同HSP计划冷启PID2956出帧。
第一次工具把--track错误当xyxy传参（实际x/y/width/height），未送
触摸就被边界检查拒绝；原false保存。保持同PID、改为851/925/220/98
再测，第一触摸仍在相同libswiftCore位置/地址4终止，不能把匹配
CoreUI资源算成输入修复。没有自动重启或忽略终态。

资源staging另有实质错误：marker只比文件名与设备旧文件大小，改
同名/同大小文件会继续读旧资源。SysrootManifest/StagingMarker增加
可选contentId，生产resource stager从包含资源SHA的manifest生成ID，
无需重读GB cache；有ID时变化会失效，旧无ID清单保留兼容。模板、
宿主页与本次生成页同步；设备日志确认Staging16而非复用旧marker。
CLI集成测试以green→black等长输入验证旧名/大小不变而ID变化、
实际copyout字节正确，1项通过；ArkTS真实小HAP构建通过。host CLI
经唯一cache tools/build_host_tools.sh更新，原二进制与前后SHA保留。

Swift开源Exclusivity.cpp与设备指令都表明这里涉及线程本地访问链，
但尚不能认定scene longjmp是根因。swift-access-audit/PID5266只读
检查同cache实际TSD+856：scene-entry和scene-exit都head0，足以否定
“整个scene结束时已遗留非零访问链”的简单说法。没有清零TLS/关闭
Swift exclusivity检查；新探针继续读touch/paint边界，仍未交付为修复。
参考 https://github.com/swiftlang/swift/blob/main/stdlib/public/runtime/Exclusivity.cpp

现有converter renderer测试包装仍期待早期stdout字符串，而native
测试已包含bounded history；把包装的expected同步实际检查范围。
renderer两项通过，直接-O2 native诊断测试亦通过。没有降低断言。
将纯CPU优化与资源缓存失效分别提交main，临时图形/TLS探针不提交。

main 0f8ea20提交诊断CPU优化、renderer包装校准与完整研发记录。
资源marker提交仅包含可选manifest revision的生产/消费与回归测试；
不提交Apple固件、生成HAP/HSP、密钥或一次性图形/TLS探针。该提交
解决资源更新失效，不能当作默认Glass已稳定的承诺。

## 触摸/绘制边界后的进一步排除

main资源marker提交5ed37f1。swift-access-stages/PID7521约48.23秒
首帧：scene entry/exit、首次paint entry/exit、Down/Up各touch entry/
exit、Down后两次paint entry/exit均TSD head0。Up返回后约0.21秒才
root在相同Swift位置读4退出，未进入下一次自有paint。因此不能称
自有paint/scene longjmp遗留访问链，更不能靠复位TSD交付。下一步
看真实RunLoop后续Swift调用的return frames。

全套临时SDK/clip/阶段计时/TLS只读探针已以Git diff冻结在
swift-access-stages/temporary-native-diagnostics.patch，并把7个native
文件精确restore到main；无生产旁路新增。Managed root原日志
只输出detail前2048字节；原先推测frames被长串挤掉，但后续核对
结构体确认return frames实际在独立message字段，原来根本没有输出。
首个root-return-frames候选误查detail，PID20987约50.7秒首帧后第一
触摸同位置终止，未输出frames不代表链为空。该错误已修正为只查
已有message并保留最多1024字节，不在故障后额外读guest内存；
root-message-frames新清爽HSP待复现。旧PID7521已
确定guest finished（宿主PID仍存活），新部署是保存终态后的计划
冷启，不是观察超时重启。磁盘约12GiB，原goal active。

09:52接续权威状态：main5ed37f1，工作树仅guest_registry日志候选与
当日日志；旧7份探针已保存并撤回。设备原宿主20987仍存在但guest
finished，已保留终态，后续是计划换候选而非等待超时重启。CLI优先，
磁盘再查12GiB，无HTTP fixture、无新target/大cache打包。

## 返回栈定位到更早的AnimationKit失败

root-message-frames/PID22775约47.39秒首帧后第一触摸失败；正确读取
message得到返回栈，UIKit _UIAfterCACommitQueue flush在后续commit
处理时遇Swift访问链。该日志补全已设备验证，不再把缺栈当链为空。
故障前0.116秒确实命中旧signal.cpp的0x1f13cdf0→0x1f13d2c4
“UIKit animation nil”跳尾恢复。原来的模块注释不准确：使用已经
挂载的完整固件cache（不复制），核对主UUID同55c72a0a0bfa3cd1b18ca83ff3411ac3，
实际属于AnimationKit，函数起点preferred0x19f13ccb8。

slim cache的cache-address遇缺页元数据失败、cache-info直接找缺失
.01失败，不能因此恢复GB侧文件。改用/Volumes/Rave24A437.D28SystemCryptex/
System/Library/Caches/com.apple.dyld/完整只读挂载读取，同UUID已冻结
cache-source-identity.json。mounted .symbols仅mmap读取本地符号，
无导出/复制全cache；确认UIKit后续栈含_UIAfterCACommitBlock run、
_UIAfterCACommitQueue flush、CA::Transaction::run_commit_handlers。

撤掉该跳尾恢复后no-animation-bypass/PID25874仍正常首帧，但第一
触摸现在明确停在原AnimationKit cache+0x1f13cdf0/address0x50，
x22=0；代码在闭包返回x0后赋给x22，先对x22+80做swift_beginAccess
再LDR[x22+80]。跳尾恰跳过随后swift_endAccess，能解释之后残留
栈访问记录；不通过清TSD/关闭检查修复。现在只读捕获数组里的
回调函数/context，定位为何返回nil。删除恢复分支不是完整功能修复，
仍须解决原始回调。原first-fault终态/返回栈都保留，没有隐式重启。

## 10:03磁盘保护触发与安全回收

animation-null-callback在8GiB guard处停止，尚未克隆HSP/安装/启动；
空目录保留并补disk-guard-rejection.json，重试用新slug，不覆盖失败。
实际df6.1→4.9GiB，swap已用12.5→13.6GiB；同时观察到nsh-base的
Rust编译，父进程sccache，未结束任何外部进程，不能将系统增长全
归因本轮。只读盘点本轮证据656MiB。随后df在本轮清理前已经回升
约14GiB，这部分不能算本轮释放。

精确检查11月9/11日旧SpringBoard分片实验，lsof +D无打开文件，
libs输入和signed输出均还在。仅删除该模块build/default/cache和
intermediates（各约4.2GiB账面量，APFS共享不等于实际释放量），
保留build/default/outputs全部签名/unsigned/HAR、libs和唯一host
缓存。另保存SHA后删除本轮/tmp两个60MB Mac探针程序及80KB native
测试程序，源码/失败日志/设备产物均保留。inventory/result在
visual-perf/disk-cleanup-1008/。11:17再查free20081131520字节（约19GiB）；
系统空间同时变化，不声称从4.9到19全是本轮回收。恢复命令是进旧
实验工程按原构建脚本重建，原源码/签名产物未删；当前main继续只
构建小HSP，8GiB底线不变。

## 显示配置成为原始nil的直接上游

animation-null-callback-resumed/PID52644约45.85秒首帧，Up后只读
捕获实际闭包getter preferred0x19f13d2f4；这是AnimationKit显示管理器
查找，而非普通按钮target。animation-manager-lookup/PID55073的正常
root栈事后读取确认generic metadata/witness与weak/default字段偏移，
协议lookup/fallback指向UIKit preferred0x18490e060/0x18490e414。
原UIKit显示配置断言跳尾在真正nil前连触发5次；反汇编与selector
解析确认UIScreen.displayConfiguration为nil，随后访问CADisplay。
因此先补真实显示模型，不能把任意非nil AnimationManager塞给控件。

使用ipsw class-dump同UUID完整只读固件，限定FBSDisplayConfiguration/
Identity/Mode/PixelDensity/MutableSceneSettings与CADisplay类；首轮
--re缺-V被CLI拒绝，补-V成功，Go内存软限512MiB、并行2，未复制
cache侧文件。ABI接口和地址在animation-manager-lookup/*interfaces.txt。
确认FBS有官方virtual配置工厂、Mode的尺寸/scale/Hz复制方法，以及
完整配置初始化器；CADisplay仍为真实OS显示实例，不能用伪造getter
替代。

当前新display.cpp候选在Probe早期仅当UIScreen缺配置时创建来宾虚拟
显示：surface实际像素尺寸、process实际scale、OH原生display ID/Hz
查询（不可用则失败），其余虚拟属性来自Apple原虚拟配置原型。
多参数/HFA/混合栈初始化器通过Apple NSInvocation与运行时真实签名
传参，逐参数NSGetSizeAndAlignment核对大小；避免重犯Darwin栈参数
打包错误。构造后读回pixelSize、bounds、pointScale、refreshRate，
与实际宿主值相等才附到UIScreen。不调用控件样式/强改框架getter。

两个危险跳尾（AnimationKit nil和UIScreen displayConfiguration断言）
均撤掉；旧abort/ObjC等其他历史旁路未宣称已清除。前述只读callback/
metadata探针保存patch后撤回，当前只剩显示候选与这两处删除。
首次C++小HSP6.234秒成功，第二轮撤显示断言分支后的最终小HSP
完成再部署；构建成功不代表显示/Glass/clip已通过。nativeBounds的
虚拟坐标与构造的实际效果也须在设备检查，不能靠初始化器不报错
推断正确。磁盘约20GiB，仍仅main小HSP，无新target/巨大包重打。

## 11:49显示配置构造实际失败，继续查校验

host-virtual-display/PID62062约45.197秒首帧，真实native-input首点后
明确finished，首故障现在为UIKit cache+0x490e2bc/SIGTRAP；移除
两个跳尾后保留了真正的缺displayConfiguration断言，没有再用后续
Swift读4掩盖它。native-input/result.json为false，不能称Glass通过。

第一轮未看见HarmoniosDisplay日志并不等于helper未执行。补阶段日志
后host-display-stages/PID64962约46.39秒出帧；OH实际查询1272×2860、
scale3.5、displayId0、60Hz成功，FBS官方virtual原型与mode复制成功。
完整initializer的NSInvocation却返回nil。host-display-signatures/
PID1331进一步核对signature实为23参数（含self/selector）、返回8字节，
21个显式参数的大小检查全过，最终仍nil，不是selector拼错或签名缺失。
初次hilog命令误用-d/-t，help确认正确只读命令hilog -x -T TAG；失败
命令输出保留，后续使用正确参数。查询过早会没有新PID记录，须按
日志PID/时间核对，不从空日志推断无调用。

完整固件cache只读反汇编initializer，发现它验证identity类型及必需
的tags。首候选自行写tags0不可靠；下一轮改为保留官方virtual原型
真实tags/overscanCompensation，同时读description，仍保留validityCheck
验证模式1，不能切到跳过校验模式2。host-display-tags是实验候选，
构建/设备结果待查；源码尚未交付为显示修复。旧PID未作输入通过声明。
磁盘仍20GiB，只有小HSP增量构建，无新target/固件复制。

## 11:53虚拟配置已构造，早期绑定和输入仍失败

host-display-tags/PID3307读取官方prototype.tags=65536；保留它后
initializer返回真实对象，pixelSize1272×2860、bounds363.429×817.143、
pointScale3.5、refreshRate60校验通过，CADisplay=nil（官方虚拟类型）。
但Probe早期绑定改变scene初始化，后续只到stage24、delegate.window=nil，
98.2秒无帧；保留失败，不能当显示初始化通过。不因观察预算到期
自动重启。随后为新候选作明确计划停止/部署，将绑定移到InspectWindow
已建立实际windowScene.screen后，原CADisplay可用路径优先。

window-display-config/PID4902恢复真实首帧（before.jpeg），相同原guest。
真实点击Down/Up有2callbacks、4有效帧，但没有valueChanged；随后
abort BRK cache+0x7f78a08，LR恰等于PC。旧signal旁路把PC设为LR，
于是无穷自循环，每秒数万重复日志。native输入工具因日志环被刷掉
原帧报no real frame，false与11.8MB原log保留，不能当图形PASS。
取证后计划force-stop停止CPU/log风暴，不让手机长跑；不是修复或
自动重试。下一候选仅拒绝abort的self-return（PAC strip后比较），
保留其他旧abort旁路行为，令正常故障报告返回真正栈，禁止再次
以running代替guest有进展。display-abort-origin待查。

同轮rg读取不存在的entry目录和zsh tools/debug*、entryability/*.ets
glob失败，未发生构建或状态更改；正确源目录为harmonios/templates/
apphost。后续文件搜索用rg --files再定位，不依赖未知glob。

## 11:55 abort自循环保护设备验证

display-abort-origin/PID6436约46.15秒首帧，原guest真实点击再次失败，
这次正确进入finished/dyld-execution-fault SIGTRAP cache+0x7f78a08，
保存全部return frames，未再刷abort旁路日志。self-return保护已设备
验证，独立提交；它是失败诊断/资源保护，不是Toggle或Glass修复。
完整cache逐帧符号定位为libc++abi终止链、ObjC throw、QuartzCore
preferred0x1844d7d3c与AnimationKit0x19f154318。CA在addObject:处
抛异常；尚未获exception.name/reason，不推测必为nil或CADisplay。
新的display-exception-reason仅扩展既有单次exception observer到
真实运行期（返回原exception，未处理/跳过它），在已绑定显示后安装，
取真实reason后撤回临时探针。cache-disassemble初次size850未按4对齐
被拒，改864成功；原失败log保留，未复制固件。磁盘20GiB。

## 11:57异常观察器自身的重入陷阱

display-exception-reason/PID8701约43.19秒首帧，点击后没有取得reason，
反而在native ObserveSceneException调用previous处递归到guest栈下界。
32个重复return PC0x6055a5212c，与冻结native符号ObserveSceneException
0x7120d4+0x58相符（ELF base0x6055340000）；这次栈溢出是观察器
引入/暴露的问题，不能当原AnimationKit故障。旧InstallExceptionObserver
无已安装保护，scene重试能把自己保存为previous。新诊断补幂等安装
与previous!=observer检查，仍透传真实exception，不吞错；验证候选
为display-exception-chain。/proc/8701/maps只读查询已在计划换候选后，
旧进程不存在，未得maps，不能声称读取了它。原失败产物/日志保留。

## 11:59观察器生命周期校准

display-exception-chain/PID10913恢复首帧和正常abort终态，已无重复
native递归；但没有reason。核对renderer在首次绘制后明确RestoreException-
Observer，因此“显示绑定后装一次”并未覆盖真实Up后的commit。
下一次input-exception-origin在实际SceneEventReceived交付前安装幂等
观察器，按现有行为透传exception；连续绘制路径本身不卸载它。
不是通过预期推断没有异常，更不假设CADisplay=nil就是新throw原因。

## 12:01真实presentation modifier异常已获证

input-exception-origin/PID12304约45.97秒首帧，真实点击再次终态，
但这次观察器输出NSInvalidArgumentException，reason为
*** -[__NSArrayM insertObject:atIndex:]: object cannot be nil。
前述同UUIDselector解析确认AnimationKit末调用addPresentationModifier:，
QuartzCore实现向数组addObject:；nil是实际证据，不能将其改成忽略。
下一只读探针对匹配return PC cache+0x1f154600的CA函数栈帧读取
保存x22及owner+56 factory函数槽，用于定位真实创建失败原因。
探针只在异常时读取，未改变guest参数/返回值，不提交为功能修复。
原PID终态/输入false都保留，新modifier-factory-lookup为计划换候选。

## 12:05从CALayer getter校正到modifier存储分配

modifier-factory-lookup/PID13700首帧后首点仍NSInvalidArgumentException；
读取owner+56函数slot得UIKit preferred0x1848aab74。进一步反汇编证明
该slot是弱持有目标的CALayer getter，不能把它误称modifier创建函数。
真实CAPresentationModifier来自前面的initWithKeyPath:initialValue:
initialVelocity:additive:preferredFrameRateRangeMaximum:group:；同cache
class/selector/IMP已解码（initializer preferred0x1844d7964）。

initializer会调用CA存储分配0x1844d2b6c，后者mach_vm_allocate参数
flags0x33000003，低位ANYWHERE|PURGABLE，tag0x33。生产callback
cache_image.cpp只允许低位1，低位3直接46，因此该存储路径不受支持。
这是基于同UUID指令与实际生产分支的定位；旧设备并未直接记录这次
vm返回值，不能把推断写成采到syscall witness。
参考Apple官方XNU vm_statistics.h和vm_purgable.h，PURGABLE0x2与
NONVOLATILE初态0；不是把flags任意丢弃。新候选接受严格1或3，真
实mmap零页、16KiB粒度、guest所有权和deallocate均沿用，记录eligible
属性并在分割保留/回收清零；尚未实现/声称主动purge/volatile状态转换。
遇控制请求仍须明确unsupported，不能回假成功。候选名purgeable-
initial-allocation，设备结果待查，尚未交付为Glass修复。
https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/mach/vm_statistics.h
https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/mach/vm_purgable.h

## 12:11分配越过nil，线程策略查询分支待复验

purgeable-initial-allocation/PID15680约46秒首帧后第一次点击不再抛
nil modifier异常，生成内容不同有效帧；随后真实停在mach_msg2_trap，
id0xe22=3618、sendSize44、remote0x203/local0xa03。不能称Toggle通过。
官方thread_act.defs按subsystem3600枚举确认thread_policy_get，属于
AnimationKit调度查询，而非purgeable控制；此前只是排查选项，未实现
或返回假的purgeable控制成功。

首版thread-policy-unsupported/PID17860首帧46.03秒，仍同RPC退出，
因为我将remote/local读反，目的线程是当前绑定主线程0x203而不是
thread_objects集合的新建线程。首版测试只有对象集合不足以覆盖设备。
新版本仅对此RPC允许真实Current TLS且owner为本process的thread port，
不扩大terminate权限、不接受任意带send权限的普通port；MIG必须44字节/
NDR正确/count<=1024/get_default<=1，reply至少36；不查询到真实策略
就明确KERN_NOT_SUPPORTED46，不编造实时调度值。测试现在使用真实
attach_thread与detach，校验36字节3718/46回复、过小reply、非法NDR/
超大count/其他process/脱离后拒绝。runtime全249pass/1原有ignored。
thread-policy-attached为新设备候选，仍待查。

独立Mac native测试直接编译production cache_image.cpp，只stub未使用
签名AOT reservation/deallocation（返回不属于AOT），不加载Apple固件。
验证PURGABLE分配3页zero-fill/16KiB对齐、跨guest不能释放、释放中页
保留两端内容与eligible、全部释放清metadata、普通slot复用不继承标志、
未知flags拒绝、可执行保护拒绝。初次缺include/harmonios/runtime.h，
误试runtime/include仍失败；核对CMake真实include目录后又缺getentropy
声明，Mac加sys/random.h成功。三次失败编译log保留，最终程序通过。
测试源码保存tests/native_vm_initial_allocation.cpp与converter tests/vm.rs，
正式Cargo包装正在运行。只复用唯一host-tools-target，df约19GiB。
https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/mach/thread_act.defs

## 12:14原生分配测试通过与主线程身份补充

正式converter vm集成测试1pass。负例仅把production的flags检查恢复
只接受1，其他实现/测试不变，编译成功后在首次PURGABLE分配断言以
SIGABRT=-6明确拒绝；RLIMIT_CORE=0，无core磁盘产物，原源码/log/
结果JSON在vm-old-flags-negative*。分配支持单独提交为初始非易失
映射能力，不承诺volatile控制/压力回收/Glass功能通过。

thread-policy-attached/PID19618真实首点仍同3618退出。再次核对
Process.identity_ports证明主线程还可走固定mach_thread_self=0x203、
没有CURRENT TLS；之前“覆盖全部真实主线程”判断不成立。补已存在
的process-owned identity（同样须有实际send right），而不是放宽任意
port。测试用真实Process.dispatch(-27)取得并建立该identity，再跑同
MIG请求成功得到46；attached/detach/foreign拒绝仍保留，249pass/1ignore。
新thread-policy-root部署待查，未按任何超时自动重启。只改格式不算
新能力；输入仍尚未通过，不能把内容变帧合并成完整Toggle PASS。

## 12:17线程查询已越过，contextId异常不能算通过

thread-policy-root/PID21123首帧45.79秒，实际首点击越过3618，出现
新的NSInvalidArgumentException：SwiftUIGestureRecognizerContainer不识别
contextId。12秒无fresh valueChanged/呈现，native-input明确false。
最后状态running=true/finished=false，但paint0/validFrameCount1、
layerTargetPoisoned=true；没有前进，不能因为进程活着就称稳定。
只读分析脚本又误把*-pid.log当数字排序，失败后按isdigit过滤重读，
未影响guest。这是重复过的工具陷阱，后续应直接复用既有解析器。

该异常是临时observer在RefreshEstablishedWindow的inspection scope里
按旧scene行为longjmp，使后续无法从root得到完整throw栈。新临时
采集仅首触摸后透传exception，不作scene longjmp；同时最多32return
frames单条日志。旧owner+56 CALayer getter探针撤回并保存在前个
候选。contextid-exception-frames为新HSP，只读回栈仍需实际验证；
已保留PID21123的poison/无进展，随后计划换候选，非观察超时重启。

MIG3618修正独立提交：明确不支持的真实失败响应、线程身份约束，
249pass/1ignore并在设备越过同请求。它不是contextId/SwiftUI body/
clip/Glass通过。主线已877856e，显示构造和临时异常探针仍未提交。
vm测试wrapper1pass，负例SIGABRT证据保留；磁盘约19GiB守8GiB。

## 12:23另一路到semaphore_wait：不能继续沿contextId猜测

contextid-exception-frames/PID22789约45.11秒首帧，真实首点这次没有
contextId异常，而在semaphore_wait_trap(-36) port0xc03退出。说明
contextId并非所有运行的唯一下一故障，不能以一份栈当确定全局次序。
原guest仍有内容变化新帧，但输入false/终态保留，没有伪造成功。
MIG3418已经返回semaphore端口，但既有semaphore_service只存一个
AtomicU32单例，不读policy/count，没有Mach -33/-36的真实实现。
这是真实同步缺口，不能用return0“恢复”。

新owned-semaphore候选替换单例为每process 32个独立端口/计数的固定
池，每对象16个等待记录；支持FIFO0/LIFO2授予，其他策略/负count
明确invalid，满池/队列resource shortage；只实现观察到的wait(-36)/
signal(-33)，其他Mach semaphore操作仍未支持。等待令牌仅由初值或
真实signal消耗，单独记录已授予等待者，取消会退还已授予令牌，不让
未来等待偷走FIFO授予。无gate hooks时不能阻塞，明确unsupported。
无限等待经既有epoch条件变量，释放guest gate后等待，spurious/
无关notify只重查；进程stop额外发notify，返回KERN_ABORTED14而非
成功。没有等待周期里假计时/自动signal。任务MIG创建检查真实NDR/
policy/count，reply空间先查，copyout失败abandon已创建对象/端口。

253pass/1原有ignored：真实wire创建两对象验证不同端口及初始count，
未signal的对象不能成功；独立计数/外guest拒绝/FIFO和LIFO/取消授予
退还/无关notify不唤醒/真实signal唤醒/gate平衡/stop取消均覆盖。
还未验semaphore_destroy或timedwait/signal_all，不能称完整Mach同步。
owned-semaphore小HSP构建/部署中，结果待查；main仍f0b9982，候选未
提交。完整Glass/clip/性能均尚未通过，用户原goal保持active。
https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/mach/semaphore.defs
https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/mach/sync_policy.h

## 12:36 semaphore真实等待已证，生产者退出才是下一界限

owned-semaphore/PID25666首帧46.32秒，真实点击后12秒没有valueChanged/
fresh呈现，false保留；非终态，但paint3/valid4、poison=false，无进一步
进展。为区分等不到signal与丢wake，加入每process固定8word同锁快照：
live/queued/granted/tokens/wait calls/signal calls/last wait/last signal。
Rust不调用guest；native getter持guestTouchMutex保护g_activeProcess，
SetSessionProcess(nullptr)先于destroy，避免状态查询UAF。process缺失
时Available=false，不能把全0误解为无等待。输出容量<8不写数组测试
已覆盖，同一快照含真实5次wait/1次signal和端口，253pass/1ignore。

semaphore-observed/PID29660首帧44.85秒，真实首点仍12秒失败，但
同锁快照available=true/live3/queued1/granted0/tokens0/waits1/signals0，
lastWait16643(0x4103)，lastSignal0。因此本次还没有真实signal；不按
丢wake或mutex忙猜测。原生worker日志显示slot0先SIGSEGV，随后用户
Up附近slot1在-47 Mach RPC退出；主线程等待libdispatch semaphore，
同UUID调用链为libdispatch preferred0x1aeaf1850/0x1aeaf1eb4与
AnimationKit0x19f168940（直接读cache无固件复制）。不声称它必为
RenderServer同步；该猜测未采用。新animation-producer-fault只增加
动态worker异常退出后的既有LR/8args/最多16returnframes，-47请求最多
96字节只读，发生在正常host栈、guest gate已重获且线程栈未释放时。
每次dynamic entry清旧args/frameCount防串证据；没有在signal handler
新增读取/内存分配，没有自动signal/绕过等待。待看实际PID/首点证据。

还发现RunDynamic当前是一个native线程逐个执行guest动态线程，未
证明多个永久运行的guest pthread能并发；不能把普通workqueue4workers
当作完整pthread模型。此项仅记录后续架构边界，尚未盲目加线程池。
当前新增semaphore/快照与display/两处跳尾删除/临时observer仍未提交；
main f0b9982。仅小HSP、唯一Cargo缓存，df约19GiB守8GiB，无HTTP fixture。

## OSS 优先与五篇全文阅读续接

用户要求优先缝合开源，并阅读整个 artifacts/oss-survey-2026-11-19。
五篇1900行已全部逐段读完，逐篇用途、采用次序、证据边界和报告需
纠正的判断见 docs/oss-adoption-2026-11-19.md。本轮只 CLI 阅读/写文档，
无新 clone/构建/部署/手机重启；df可用约19GiB，8GiB底线继续。
当前候选未撤销或合并为已验收；下一步先取 Chlorophyll 的真实 CA
探针源码与来源声明，以既有渲染路径做对照，减少自定义实现扩张。

此前 thread-policy-family 已使生产者越过3616/3617：同端口16643的
真实wait/signal各1，native isOn=true，但绿像素比例仍0，paint3/valid4
没有首个callback之后的新帧，不能称Toggle通过。动态worker0故障
仍在。cli-root-sampling小HAP SHA为
d8a945cb36f959613522a3d6f47dae005582c4642153c25593879ac7dfd0d755，
保留原guest/resources，加入same-bundle Want一次性root采样；此前
PID38570首帧47.743秒。sample-request返回成功，随后日志解析器误把
含ManagedGuestState的非JSON行当JSON导致JSONDecodeError，未证明
采样失败。续接先读 visual-perf/cli-root-sampling/sample-poll-0.log，
修payload筛选并核对实际PID；本轮未查询当前设备，不假定仍为38570。
详细安装/资源比对/失败结果均在该artifact目录，不因读日志失败重启。

## 19:28 首次实际复用 Chlorophyll：独立圆角反例已保存

前一轮属于 progress：完成用户要求的五篇全文阅读并改变采用顺序。
本轮继续原完整 goal，不以图形探针代替双真实 App 的验收。
全程 CLI，main=f0b9982，未安装、停止或重启设备。
hdc 当前仍连接10.0.0.140:37269，前后两次 pidof=38570。
原 sample-poll-0.log 实有51份无前缀 JSON，另有 hilog `[hex hex hex]`
trace 前缀；按标签后首个 `{` 解析成功，保存 root-sample.json。
sampleCount=1/consistent=true，rootTid38795，PC在host libc+0x1c4ce0；
这只确认实际采样完成，不将libc栈直接定性为死锁，下一步仍需符号化。

固定 upstream Chlorophyll commit
787338fc7c297f54e2000bca02f4fa36f1154c5a，raw取回7个目标文件约44KB，
随后另取src/bgmtl.m 109147B供具体依赖核对；没有clone整个驱动或固件。
源URL/每文件SHA在 artifacts/oss-survey-2026-11-19/chlorophyll-source/
source-manifest.json。核对文件SPDX MIT与LICENSE.hackios-userland、NOTICE。
实际引入 tests/vendor/chlorophyll/ 中原始CARenderer探针及声明；
只给upstream main加SCENES_ONLY条件，七个场景和PPM writer保持原样。
新增 tests/chlorophyll_ca_compare.mm 适配Apple Metal与生产
hm_ca_renderer_render_layer，不移植freedreno或替换既有后端。
新增 tools/run_chlorophyll_ca_compare.py 固定来源/源hash/命令/退出码/
backend revision/二进制hash，复用唯一host-tools-target，开始要求9GiB
含8GiB底线。--scene可独立运行某个场景。脚本只记录捕获和原始像素差异，
`captured`/exit0不是pixel/Glass/App验收，不设置容差放行。

失败与正确恢复：
- 初版原生adapter误release工厂返回的autoreleased CARenderer，scene0后
  exit139；lldb保存objc_release fault。删除该多余release后七场景正常
  跑完。首份native-lldb.log保留；不修改原场景或吞异常。
- 初次facade链接缺CurrentSession，因为旧mac脚本未带session_state.cpp。
  显式链接该生产文件后成功，不新建fallback session或自定义假状态。
- facade首次冷编译/运行耗时约几十秒。首次执行仍活跃时ps=98.8%CPU；
  sample命令执行时程序已经正常完成，返回“no longer running”，随后
  原exec句柄exit0确认终态。未因观测超时杀进程或启动替代实例。
- host Rust库在唯一既有target增量build成功4.55秒；没有新target。

证据目录 artifacts/multiguest-20261119/visual-perf/chlorophyll-ca-compare/：
第一组apple-metal与harmonios-metal2vulkan各七场景，第二组
reproducible-pair/由正式脚本完整重跑，第三组isolated-rounded-clip/
由正式脚本在新进程单跑scene3。完整stdout、JSON和原始PPM均保留。
第三组两侧capture exit0，但原生圆角与facade矩形相差1532像素，
max RGB差201，mean2.539754。点(41,41)原生RGB34/35/66背景，
facade235/190/31黄色；点(210,210)原生背景，facade216/54/146子层。
(230,180)两侧均背景，说明本例矩形边界裁剪有效，圆角覆盖不同。
clip-witness.json和rounded-clip-comparison.png记录实证。问题在独立
scene3也出现，不依赖先前图片/文字场景；仍不能将macOS结果直接认定
为手机Toggle的同一根因。scene4 mask及5/6 blur/backdrop也有大偏差。

两次facade的scene0/2存在波动：第一组接近CPU，第二组scene0 max128、
scene2 max221；不能再称纯色/文字对照稳定。原始CATextLayer上下方向
也保留，Apple Metal同样倒置，不把这个探针的原始坐标当产品修复。
CPU renderInContext不支持全部私有filter，不能拿它给blur判PASS。

上游FIXES明确记录圆角黑楔涉及framebuffer fetch、多颜色附件、scissor
和DontCare附件初始化，提供比“没开源裁剪可用”更具体的检查路径。
本地DeviceNewRenderPipeline目前只读colorAttachment0、DeviceNewTexture
只接受单层2D，且首组图片实际请求type7被拒；可作为后续与上游代码
逐项对照的输入，尚未宣称根因或改完。暂不为了匹配截图强制圆角。

当前磁盘约18GiB，新增主要占用是本轮host probe二进制；保留源/manifest/
日志/截图后可回收本轮重复probe，不能删除基线HAP/HSP/Apple cache或
host-tools-target链接。本轮仅源码测试复用，无设备新包验收；完整
Toggle刷新/clip/Glass/性能、goal生命周期/内存等仍未完成。

19:30 空间整理：仅本轮已结束的第一组/reproducible-pair两个native与
两个facade探针，共281015744B；lsof逐一确认无使用后删除，SHA/大小/
清单在redundant-probe-cleanup.json。保留最新isolated-rounded-clip
二进制、全部PPM/日志/manifest和重建命令，没有动HAP/HSP/固件/缓存。
验证guard-only适配反向去掉条件后与upstream原文完全相同，结果存
upstream-adaptation-check.json。正式脚本全对照/独立scene3运行均exit0
（捕获成功，像素错误如上）；py_compile与git diff --check通过。

## 19:51 圆角归因对照、上游试验与真实3D纹理接入

前轮为progress：实际复用了固定upstream七场景，独立确认圆角反例。
本轮仍推进完整原goal，未把这项host诊断当作双App/网络/生命周期验收。

### 排除的路径与不能扩大解释的证据

正式探针增加可选descriptor trace，只在测试进程中拦截后原样转发
facade的pipeline/pass/function创建，读取真实descriptor与named/indexed
常量；没有修改guest样式。生产CPP的常量映射日志仅在显式编译
HM_CA_CONSTANT_AUDIT时存在，普通HSP不编入。首个constant hook只拦截
Function specialization没有捕捉到所有调用，后核对Library路径直接调用
C++函数，补Library入口后才取得named常量，不以空日志推断没有常量。
实际单独圆角case3只用colorAttachment0，coverage=0/alphaOne=0/
raster=1/samples1；generic函数确有fc_generic=true，framebuffer_fetch=false，
常量名字/index映射有真实named命中。因此不以MRT、coverage开关或
“generic没打开”当作这份反例的根因。更复杂手机Glass未被这些排除。

新增--direct-render：相同facade设备按upstream单次CARenderer流程，
不经可复用layer renderer；输出与旧生产路径完全相同的PPM SHA
 d06a72db34a3f12dea4137d339a1d564169950c96264708035f8e3a1f6df1f34，
仍1532错误像素。新增--explicit-context给Apple Metal对照绑定CAContext，
与无显式context原生图逐像素相同（0差异）。因此本例不是仅由可复用
renderer或显式context引入。仍不能把macOS例直接称手机同根因。
rounded-constant-trace一轮发生205504非零字节/严重颜色差异，其他多轮
为262144非零字节/矩形，说明仍有运行波动；不要挑一张图作稳定证据。
全部原图、日志与setup-and-version-comparison.json保留在
visual-perf/chlorophyll-ca-compare/。

### 设备终态与采集失败的正确解释

前后pidof仍38570，但按本机hilog帮助重查ManagedGuestState后，保存的
19:03:34到19:38:34共1051条全部running=false/finished=true；guest已
终止，host存在不等于guest活跃。terminalSignal5，cache+0x7f78a08为
此前确认的abort地址，validFrameCount4/scenePaints3，原goal未通过。
实际退出时刻不在保留buffer内，不把最早保留终态当真实退出时刻。
semaphoreSnapshotAvailable=false表示process已不存在，不能把wait/
signal归零当作同步从未发生。未自动重启、安装或调用guest状态修改。

采集错误：HDC shell cat /proc/38570/maps实际Operation not permitted；
root wchan路径不存在，不能读出阻塞点。首次hilog命令误加-d，实际
“option requires an argument: d”，尽管HDC退出0，不能当成功空日志。
按帮助用hilog -x -P 38570 -T ManagedGuestState取得2.49MB日志，再
按tag后首个{解析。结果与原始报错均在cli-root-sampling/continued-*。
尚未符号化原采样，不把host libc+0x1c4ce0直接判为死锁。

### 不盲目升级：metal2vulkan 0.2单场景试验

先读nested AGENTS，确认external_refs/metal2vulkan无工作区修改；
仅fetch64条metadata/所需blob，未增加worktree或target。临时detached
checkout d9236a8a11d3b90a1aa27b54e2d74d3891c4d2e5，parent仍main，
保存runtime/Cargo.lock原字节后在唯一host target构建0.2（1m35s）并
运行同一case3。捕获退出0不代表正确：相对Apple图24669像素不同，
max235，mean53.239；旧版某轮也有严重变色，故不将一次差异扩大为
确定新版本回归。没有修好圆角，不接受整套升级。
finally恢复219f01365dc4c8eb346816c405b5b17403793764、Cargo.lock完全
原字节，并重新build基线库exit0；trial.json记restored=true及两次退出码。
所有记录upstream-02-trial/，没有改手机安装物。上游源码工作区保持干净。

### 复用现有后端的真实3D能力，避免另写纹理实现

CA真实请求过textureType7/depth1，旧ObjC桥在调用backend之前拒绝。
现有metal2vulkan TextureDescriptor/Texture已经支持3D创建与分平面
上传/读取；本轮仅接通形状参数，不新写GPU分配/拷贝/shader代码。
新增C ABI hm_metal_objc_device_new_shaped_texture，真实保存type与depth；
原2D ABI保留，仍走depth1/type2。只开放单mip/单slice的2D/3D，拒绝
零维和2D多depth；array/MSAA等仍不支持，未冒称完整Metal纹理。
CPP仍按实际descriptor初始化ObjC资源，使用原后端分配；不把3D平铺
成2D，也没有返回假texture。

真实GPU测试volume_texture_roundtrips_separate_depth_planes：Apple M1
Pro/MoltenVK，2×3×2 RGBA8，row stride12/image stride48，各z/y/x写入
不同值后经公开C ABI上传/回读，12texel全部相同；query确为type7/depth2，
非法2D-depth2与3D-depth0明确返回0，RAII释放资源。该测试默认显式
ignored（需要ICD），本轮--ignored实跑1pass；普通runtime255pass/
2ignored，其中另1个为原已有ignored。日志volume-gpu-test-corrected.log、
volume-runtime-tests.log。初次命令覆盖PATH漏~/.cargo/bin，exit127，
错误日志volume-gpu-test.log保留；补PATH后运行，未把未运行当通过。

volume-texture-image-candidate真实ObjC type7已进入backend，旧缺失
selector不再出现；同进程的严格scene0初始化成功。但case1图像依然
错误：nonzero114688、CPU max255/mean89.825，不能称图片/clip/Glass
修复，也不能凭3D roundtrip推出渲染采样或手机正确。此处是明确的
纹理创建/上传能力接入；完整像素错误继续作为失败证据保存。

正式工具成功后默认保存binary hash并删除本轮host可执行文件；
--keep-binaries保留调试，失败不删除。清除继承的HM_CA_*诊断环境，
manifest记录选项；final-native-context-control已验证成功删除流程。
本轮五份已完成诊断probe lsof确认无使用后回收702145376B，清单
 descriptor-probe-cleanup.json；保留主要对照/候选程序及全部PPM日志。
空间约18GiB，继续9GiB起始保护（含8GiB底线），没有新Cargo target。
小HSP仅构建检查，源码全量hash与未提交候选标记在volume-hsp-build/，
不安装手机；结果完成后补记。单宿主goal依然active。

19:56 小HSP实际build成功2m39.559s，arm64 native库确认新C ABI export存在，
module.json仍hmruntime/version1000041。HSP SHA256为
c4a33f9916a7febe31f35186b6b58b4139cff1fa4e2d5f11e326e6accd23f576，
APFS clone保存在volume-hsp-build/runtime-1000041.hsp；installed=false。
这份工作区包含旧display/semaphore候选，manifest逐文件hash和sources/
保存，不能称干净main发布版。代码提交只收本轮纹理/探针/记录，旧候选
仍单列未提交。没有任何手机安装/重启，设备持续运行仍未通过。
本轮新/tmp no-checkout clone仅.git元数据152KB；首次按clean worktree
检查遇到预期tracked删除而中止清理，随后确认目录确实只有.git，再保存
pin/tree并移除自己的临时clone，raw原文件与来源保留。其他研究checkout
和stable/target链接均未动；当前约18GiB，保留8GiB底线。


## 20:27 后续实验与失败续接（OSS 优先）

五篇 OSS 报告共1900行已全文阅读，当前重新核对SHA与
oss-adoption-2026-11-19.md表一致；报告本身未变化。以下是阅读后
实际实验，不能和报告中的上游能力混为设备验收。

### 复用 Apple specialization 的对照结果

按 Chlorophyll bgmtl 的路径，macOS 测试专用 provider 使用 Apple
Metal 加载 QuartzCore metallib、specialize function，再把产生的 AIR
送回同一个 metal2vulkan 后端。OHOS 不编入此 provider；没有改用
Apple GPU 绘制来充当 facade 成功。探针由 --apple-specialization 开启。
首次将 raw AIR 送入 metallib API 报 BadMagic；改用已有 Library::from_air
后，原函数名又因 specialized entry 改名而 EntryNotFound。正确恢复
是要求唯一 AIR entry 并按实际名字加载，不能猜原名字或忽略失败。
早期失败轮构建期间改过声明，早期manifest不能充当最终源码冻结证据。

最终 apple-specialized-rounded-entry/ 成功捕获，specialized functions
remainingConstants=0，但圆角case3仍1532像素不同，PPM SHA仍为
 d06a72db34a3f12dea4137d339a1d564169950c96264708035f8e3a1f6df1f34。
因此“单独换成原生 specialization 即修复本例”已被反例否定；不扩大
成所有 function constants 语义都正确。此前3D真实GPU roundtrip也
不能推出裁剪/图片采样/Glass通过。原始日志、失败程序均保留在
visual-perf/chlorophyll-ca-compare/ 对应子目录。

### 当前候选未保住双 App 业务推进

明确替换已保存终态的旧host后，current-dual-regression/ 对同两份
冻结Counter小HAP运行150秒。PID58301虽有两guest/两窗口/两帧，
独立HTTP收据A仅21条、last ticks6；B80条、last ticks38，持续推进
门槛失败，不能按running字段判通过。两guest workqueue均有未知
Mach trap -11退出，XNU定义确认它是purgable_control。

增加窄的实验分支：仅当前task0x103返回KERN_NOT_SUPPORTED(46)，
不读写state、不模拟回收成功，外部task保持未处理。新测试验证全部
control的状态不被改写、carry清除、后续getpid仍可用；runtime普通
测试256pass/2ignored。native日志仅有界记录参数/返回，无guest内存读取。
这仍是候选，不能称恢复后台推进。

新 tools/build_runtime_candidate.py 在9GiB起始/8GiB运行底线下构建
唯一小HSP，记录源码hash/dirty patch/PID/退出码，完成后复核源码
未变，保存版本/module/hash与APFS clone；它不安装或停止应用。
purge-control-reply/ 本次13.13秒构建成功，HSP SHA为
bcfc88917f4f7bcafa4ed405d9a7131ffc7cb8823eaf6c8b97e01998dd3b2767。
包含旧display/semaphore候选，不能称干净main产物。

purge-control-dual/ 真实安装并启动PID64415；20:27:16 trap -11日志
确为result46/dispatched0，worker跨过此处，但A根线程紧接着因未知
MIG0xc8f(3215)、size40终止，status=dyld-needs-darwin-call/signal5。
A仅23条收据、ticks7，B尚无收据，未进入显示/交叉输入验收。
根据SDK官方mach_port表，3215是mach_port_extract_right；不能误判
成purge state拒绝导致root退出，更不应据此立即扩展完整VM回收模型。
尚未取得name/disposition的请求正文，不猜COPY_SEND/MAKE_SEND。
下一步优先从现有 /tmp/amig 固定来源生成官方wire对照，再接现有
port所有权与copyout回滚，不继续猜MIG布局。此步骤尚未实现。

coordinator曾报采样时“host changed”，但后续pid-after-failure.log
仍为64415；原始异常不能当作确定重启。需保存原始PID输出并复查
瞬态读取。当前失败host保留，未因观察超时自动重启。fixture结束后
才停止自建HTTP服务，不能把之后网络停止算作guest自身证据。复验
先检查真实设备状态；新的候选准备妥当后方有意替换失败host。
所有设备原始日志/收据/manifest/cleanup位于上述两个独立目录，
不得覆盖成PASS。单宿主多guest目标仍未完成。

本轮继续CLI、main、唯一host-tools-target；没有新增完整固件/target。
末次df约16GiB可用，继续保留8GiB。未清理用户原有研究文档、基线、
安装包或失败证据；所有未提交候选保持分离，不为提交而一并收录。


## 20:42 MIG生成对照、真实请求与send-once候选

上一轮完成阅读与文档属于有产出进展；本轮继续完整单宿主目标。
先复核入口/当日记录、main脏工作区与17GiB空间；get_goal仍active。
实际pidof64415确认旧失败host尚在。没有因超时自行重启。

### 实际复用Apple MIG

复用现有hermeticbuild/apple_mig checkout，固定commit
ace2b84201d22a6a6f7bfeced344078ff8a13f04。新增CLI
`python3 tools/run_apple_mig_oracle.py --mig-root /tmp/amig --output <新目录>`，
从固定源码/已提交parser与lexer编译小migcom，再从本机MacOSX27 SDK
mach_port.defs截取完整extract_right声明，保留原文件声明，生成真实
server/user/header，编译tests/mig_extract_right_oracle.c并执行server。
不发送内核Mach消息、不安装设备；生成源码只留artifacts，manifest
记录pin/SDK defs SHA/工具源SHA/命令/退出码/生成文件SHA。成功后仅删
本次两个已记录hash的可执行程序；无新Cargo target/网络clone。
首次手动截取错误用参数首个分号作结尾，MIG syntax error；保留日志，
正确方式是完整routine结束的');'。重复工具用正确边界，实际成功。

结果不是猜测：request40、name offset32/disposition36；成功reply40，
一个port descriptor offset28，没有普通NDR/RetCode正文；失败reply36。
对24种错误size、complex request、未知ID均实跑拒绝，callback未被调用。
证据visual-perf/mig-extract-oracle/及mig-extract-reproducible/。
生成器只验证wire；固定callback不是Mach权利实现，不以此冒称服务通过。

### 先抓设备正文，避免猜COPY_SEND

仅新增root终态已捕获Mach request的有界日志，不读失效guest指针。
小诊断HSP SHA cd7bb049766c5f61552ccc852de7b5e17a0245a81b9967d9fb27e04791b8bb43，
构建成功后有意替换已保存MIG3215失败的PID64415；两Counter HAP/UUID
未重建。mig-request-dual/ PID7495约49.29秒又真实终止A，原状态保留。
request原文：
`131500002800000003010000030a0000000000008f0c00000000000001000000130e000015000000`
据生成layout，name=0xe13，disposition=21 MAKE_SEND_ONCE，之前COPY_SEND/
MAKE_SEND仅猜测，现已排除。-11仍result46，全部worker摘要normal park。
coordinator改用精确ps行并保存每次raw poll，不能把单次pidof空值写成重启。
本轮observer按真实finished退出；finally只停自建fixture、保留失败host。

### 复用本地队列，补真实一次性权利候选

原生Mac Mach小reference实跑allocate/extract/send/receive：alias与receive
名字不同，type18、rights1<<18；一次发送成功、第二次INVALID_DEST，
接收header bits18<<8。源码tests/mach_send_once_reference.c，原结果在
mig-extract-oracle/native-reference.json；未把原生Mac结果当手机结果。

候选在每guest Space内增加固定send-once目标表，目标含generation；
独立名字不合并到receive，不能acquire普通send ref。MIG3215仅支持
实际观察到的MAKE_SEND_ONCE，其他disposition明确unsupported；失败
不造权利，reply copyout失败撤回未发布名字。inline send-only消费一次
后进入已有local FIFO；copyin失败、队列满、busy均不消费，旧receive
销毁/重用不能把alias重定向到新对象。释放live send-once生成真实
MACH_NOTIFY_SEND_ONCE(71)/24字节kernel sender消息，dead target只释放。
复杂descriptor/reply/voucher transfer明确拒绝，尚不是完整Mach transport。

runtime新增设备fixture端到端、原生header对照、guest namespace隔离、
失败copyout后容量、满队列重试、drop通知/失效目标测试。
首轮257pass/1fail/2ignored：测试用了local FIFO拒绝的address0，测试
改成非零64后258pass；新增满队列/坏copyin后259pass/2ignored，原失败
日志保留。py_compile两工具、git diff --check通过。send-once-candidate/
小HSP已启动构建，构建时不再编辑源文件；尚未部署这份候选，不宣称
手机恢复。旧display/semaphore/policy候选仍混于本地构建并明确标记。


原生reference现已纳入MIG工具：实际执行自建端口的drop notification/
dead target检查，结果71/24字节与dead name(1<<20)，全部断言通过。
codec callback本身不发送内核消息；native reference会向自己的新端口
发真实消息，不能把“codec不发送”扩大成整个工具不发送。结果
mig-extract-native-reference/，新编译程序成功后已按SHA记录并删除。
当前send-once候选HSP已构建/安装，SHA
9d9cd83f589aabc2c613b91bf5ac7a99eb01d33253b4d512728cd2985294578e，
PID12120观察中。根终态日志有界截取的prefix边界在构建后发现少1，
已将硬编码15改为sizeof(prefix)-1；此日志修正尚不在手机候选中，
不影响权利实现，但若候选再终止日志可能只有prefix，须如实区分。
无需为此在观察过程中重启手机；原始诊断包的完整请求已保存。


## send-once设备回归通过与main提交（最新）

同一候选、同一原始PID12120，观察150.529秒，两次前后台阶段完成，
A/B均running且未finished。独立手机HTTP收据A432条/ticks0→195，
B318条/ticks0→147；跨阶段后台仍持续，不能只看running。显示工具
各三张真实截图，A OCR timer119/124/129、B85/89/93，与新native帧/
同期收据对应，liveDisplayAcceptance=true。十次交叉点击A/B各五次，
各自最终clicks5，另一guest不被加值且两端有新收据，
inputBusinessAcceptance=true。证据send-once-dual/summary.json、
display/result.json、input/result.json，原false目录保持不变。

最终sample A/B liveMetalTextures90/89，validFrameCount94/93；
末次hidumper Total PSS675586kB。纹理仍增长，不能称内存/泄漏验收通过。
cleanup先核对ownedPid=observedPid=12120且全部子门槛true，再有意
force-stop和SIGINT自建fixture；回执记录planned coordinator cleanup。
下次不能假定12120仍在。fullGoalAcceptance保留false，关闭重开、
生命周期、长时资源回收、当前产物10次冷启动与完整Glass/性能尚未验。

main已提交214ee88（可重复Apple MIG/原生Mach对照），44809a3（owned
send-once、unsupported purge-control错误回复、终态已捕获请求日志）。
为避免把旧候选自动混入提交，使用index只暂存本次范围，并将index
中的82个runtime跟踪输入导出到send-once-staged-check/，复用唯一Cargo
缓存、现有backend symlink和原测试fixture，实际253pass/2ignored。
完整dirty候选是259pass/2ignored，差异来自仍未提交的semaphore/policy
等测试。不能把手机dirty候选验收说成干净44809a3 HSP已验证；小包
source manifest记录了这一区别，旧候选工作区均保留未撤销。

正确重跑：先确认设备地址/空闲空间，在main比较两Counter小HAP的
SHA/UUID与send-once-dual/dual/packages.json一致；有意安装冻结
send-once-candidate/runtime-1000041.hsp（上述9d9cd83f…），不要重编guest
或重包cache。创建全新证据目录并复制send-once-dual/run_dual_bounded.py
到其中，在仓库根运行副本；脚本按自身目录写结果，不覆盖本轮。
它仍会有意冷启动同bundle并复装原两个模块，不能对正在验收的原host
重复运行。失败保留原host与false证据，瞬态PID查询先看保存raw poll。
FeatureFlags/CoreUI共享sysroot依然是之前安装的版本；复装旧HAP不会
自动清除这些路径，不能据此把环境差异误判为源码二分结果。

构建工具另补全CMake/Cargo/C/ObjC输入类型，并对所列源码类型的所有跟踪输入哈希，
只复制dirty输入；以前仅hash修改文件的方式不能发现构建期间修改
原先干净源码。仍只用唯一缓存和9GiB起始/8GiB保护；日志prefix修正
的本地小HSP构建检查进行中（send-once-log-build-check/），不安装，
不把它沿用9d9…设备验收。工具/文档稍后独立提交，原goal继续active。


补记：send-once-log-build-check实际成功，HSP SHA
0df4ce6be508ebb13e08bf6572a443e9a78e9ff5d31529bed26ae44b1eb221d0，
仅本地构建，未部署/未沿用9d9…设备结论。用户随后优先修Rust安装器，
新进展从docs/installer-2026-11-20.md续接；未暂停或缩小原goal。
