# 单宿主多guest研发记录：2026-11-18

续接11月17日末尾按钮专题与main a632d29；旧goal active，用户要求本轮优先
修按钮标题倒置、形状与Liquid Glass核验。所有操作CLI，保留8GiB，不重打cache。

## CATintedImage识别修正

button-tinted-raster控制PID26190、38.90秒同hash通过；单A PID28135
截图Timer52/HTTP102，按钮仍上下倒置，普通正文正常。日志明确
contents类CATintedImage但CF描述CFType，故按CF名称识别不生效。
该有界95秒诊断已计划停止，false截图与原日志保留。不能把修改代码当修好。

button-tinted-class仅改为ObjC类名CATintedImage判定，其余CG真实绘制
转换不变，构建6.484秒；HSP及源码冻结同名stage（仍在11月17日实验目录
以保持同一系列，不移动/复制大产物）。开始ContentB控制后复验Counter。

原生模拟器814E98BF-99DE-4A33-B206-3808B78A7EEE原已Booted；同一
simctl install PID56120仍等待，未因观察时限重装。installd idle exit后
已无kill地kickstart，但安装请求仍卡在host_support_mig_install_app_with_info。
CLI sample确认该等待，正在采样该设备的com.apple.CoreSimulator.bridge
PID3845，以决定是否修复具体服务。第一次original.png是SpringBoard，
不是原生Counter验收；安装完成前不能引用它作为按钮形状证据。

## 标题方向实测通过，切换到配置化圆角按钮

button-tinted-class控制通过，单A PID32411的screen.jpeg显示Timer62/
HTTP124，标题Add one click已正向，95秒诊断计划停止。新方向验收工具
verify_counter_button.py只读原截图并裁取固定按钮区做OCR/四角像素分析：
修正legacy截图读出Add one click，原倒置负对照读作Waq Ou6 CICK被判false。
此工具不证明点击/玻璃，截图原件不改写。

用户继续active时墙钟已到11月18日早晨，原simctl install实际仍存活近10小时。
已结合两侧sample确认同步安装协调等待后，有意SIGTERM取消旧请求；
其父脚本实际收到SIGTERM失败，非凭观察超时当终止。重启具体CoreSimulator
bridge成功，安装协调kickstart仍timeout，残留launchctl PID40140已终止；
协调服务仍spawn scheduled/runs50，原生参考仍未完成。未重置模拟器数据。
另试直接simctl spawn UIKit离屏参考工具，编译成功但SIGTRAP退出，
无图像，不作为原生参考证据；失败源码保留于
artifacts/multiguest-20261117/button-native-reference/source/NativeReference.m。

Guest.m新增编译期BUTTON_APPEARANCE：0保留原legacy、1真实UIKit filled
配置+Large圆角、2真实UIKit glass配置；不在宿主统一强制圆角或绘制替代按钮。
build.py --button-style显式选择，旧冻结IPA/HAP不覆写。新stage_inputs.py
校验输入identity/SHA/generated marker并APFS克隆旧target/HAP备份，
只换已有A/B模块的小target/bundle，不复制sysroot/cache、不更改宿主包名。

filled输入构建button-filled-inputs/manifest.json，A exe711648ac…83305、
B410dbe18…ad927；按钮以外timer/network/click业务源码不变。
备份button-filled-original-backup/。A/B小HAP分别11.080/11.023秒成功，
冻结artifacts/multiguest-20261118/button-filled/manifest.json。
同PID25150双App观察中，首次first.jpeg与first-appearance/result.json
已通过正向标题+四角露出guest背景/中部白底的圆角验收，仍待完整输入复验。

## 圆角按钮与输入验收通过

button-filled/PID25150：display/result.json=true，A Timer145→150→154、
B112→117→121，与各自新手机HTTP收据和非重放帧匹配；背景继续推进。
appearance-result.json六张A/B原始截图均读出正向Add one click，四角
白色占比0、guest背景占比1，中部白底，圆角通过。五轮共十次交叉点击
input/result.json=true，目标恰加1、peer不变，两端最终clicks5。
after-input-appearance也通过；原始整图after-input.jpeg保留。
fixed-filled-button.png仅裁取原整图(40,1010)-(1080,1314)作展示，
没有重画/美化像素，不把裁图当另一张独立设备证据。
验收后intentional-stop.log明确force-stop成功，避免已知纹理积累继续。

方向负对照inverted-negative-control失败（标题倒置），形状负对照
sharp-negative-control失败（标题正向但尖角），upright-legacy-control
通过（已修正普通按钮标题）。因此两项条件有独立实际失败样本，不只
匹配新Demo。控制/输入/外观各自存结果，不合并成完整goal的PASS。

## Glass显式配置与条纹对照：仍未见背景模糊

button-glass-inputs采用真正UIKit glassButtonConfiguration，不设置白底；
A/B小HAP构建9.694/9.942秒，包哈希冻结button-glass/manifest.json。
只启动A：PID30516，95秒真实timer/HTTP/新帧继续，截图为半透明圆角。
同一系列启动中仍有旧scene恢复fault，不能将running当作完整UIKit正确。
该纯色背景不能单独证明有或没有模糊，所以没有把它判为完整Glass通过。
已planned force-stop。

进一步用--glass-pattern只给诊断App增加真实UIKit黑白UIView条纹，
覆盖按钮内外；默认普通fixture关闭条纹。stage_inputs.py新增--tags A
仅替换A，B保留已验证filled且未启动。不改host runtime/SDK/cache。
新A包冻结button-glass-pattern/，PID39293有界95秒paint56、失败0，
截图显示条纹直接透过半透明背景，timer59/HTTP123，计划force-stop成功。

measure_counter_glass.py比较按钮外y285pt与内部避开文字的y350pt，
相同15条边缘：外部中位对比255，内部214.1444；10%-90%过渡宽度
外0.8000px、内0.8158px，分类sharp_background_edges_remain_visible。
该实际输入下没有可见的背景边缘扩散，表现为透明混色。不能据此直接
定位Metal shader：UIKit效果策略、可访问性/SDK/scene traits、实际layer
filter与backend仍需区分；完整LiquidGlass/refraction/native parity均未验收。
不通过伪装GPU能力、统一加白底/圆角或生成图片宣称修复Glass。

## 恢复与可重建记录

两次Glass对照后均恢复已验证filled的generated target与签名HAP；最后
恢复取button-glass-pattern-filled-backup/A-target及button-filled的A/B
冻结HAP，校验SHA后按原模块uninstall -k/install。回执在
button-filled/restore-after-pattern/，两模块成功，无新host bundle。
宿主保持已明确停止；无挂起的simctl install/launchctl kickstart/HTTP fixture
进程。需要人工查看时可正常启动原A/B Ability，已安装的是正向圆角版。

后续生成Demo默认filled，legacy/glass均显式选择，旧原始IPA/HAP保持
归档，不将新legacy外观等同字节级原始baseline。build.py自动将Guest.m
和builder快照保存到新输出目录，编译快照并记录每个compilerCommand；
source/hash/command检查通过，snapshot-builder样本保留。检查脚本初次
错误地将相对路径与命令中的绝对路径比较触发assert，改为.resolve后通过，
不是编译失败。

新增诊断后的默认filled重建exe SHA与早前冻结值不同，不能称bit-exact；
已比较A/B各21个命名Mach-O sections，全部（含__text/ObjC数据/常量）
相同，原始结果source-section-comparison.json保留；不外推未检查的
__LINKEDIT/header签名一致。早前filled原始Guest源码已按93315046…
Hash精确恢复到其input目录，验证包继续用实际设备通过的冻结HAP。

本轮HSP仍是button-tinted-class冻结版本：ContentB单次同hash控制通过，
不是新10次冷启动通过。Python工具py_compile通过，源码diff检查通过。
磁盘约14GiB，保留8GiB；仅小guest/HSP与源码快照，没有重打cache、
创建新Rust target或新增worktree。本轮按钮检查点已提交main（见Git log）。
纹理增长、原生生命周期、关闭/join/回收重开、resize与最新10次冷启动
仍未完成，原goal保持active。RR诊断冻结包可后续恢复用于追600x260
文字纹理最后ownership；不要丢失这次已验证的正常按钮能力。

## 正常按钮检查点之后恢复纹理RR诊断

上一goal轮为progress：0a92feb已提交按钮修正与多App回归证据。当前main
干净、手机原地址在线、旧宿主与fixture已停止，磁盘14GiB/保留8GiB。
恢复11月17日已冻结但未跑Counter的RR诊断：对应三个源文件在a632d29
到0a92feb之间没有变化，只重放这三文件的诊断，不覆盖新按钮两处scene
代码。输入保持已验证filled A/B原HAP与Mach-O SHA，不重新生成guest。
保留首8份/至多128条600x260文字纹理retain/release/caller日志及累计计数。
显式RR转发会改变ObjC custom-RR路径，因此仍是诊断，不能只看资源减少
就宣称生命周期已修复；先控制、再有界单A，核对真实动态帧。


## APFS 恢复时间戳导致实际编译输入陈旧

恢复 RR 三文件后的第一次 HSP 构建虽然 2.041 秒 success，Ninja 未重编译；
解压签名 HSP 的 libharmonios.so 检查，缺 texture ownership 与新计数字符串。
未将该包安装或记为 RR 测试。旧源 mtime 1794930476 早于 object 1794931193；
显式 touch 三个恢复源码后 8.718 秒构建才包含诊断。随后增加 loaded UUID
观测字段，texture-ownership-build-identity.log 6.493 秒成功，实际 ELF 同时
包含 RR、sourceImageUuid、CATintedImage。冻结在 texture-ownership-filled/，
manifest 保存基准 commit、源码 hash、签名 HSP hash；没有重打 cache。

同类问题也发生在 guest：staging-mtime-proof/before.json 的 raw executable
已是已验证 filled SHA711648ac…83305，但 abi-plan.json 仍记 Glass-pattern
SHAf87913e9…80107，source mtime 早于 plan。此前安装的 HAP 是直接复制的
冻结 filled，不能把中间状态错误写成已经部署了错误图像。
stage_inputs.py 现于 APFS clone 后 touch executable，保持内容 hash 但使
Ninja 重新打包。重新 staging 原 filled 输入并构建 A 10.058 秒，after.json
的 source 与 abi-plan SHA 相同。B 输入也 touch；B 当前签名 HAP 仍为已验证
冻结 filled，不把未重建 B 的旧 plan 宣称通过。

新增 verify_packaged_guest.py：校验 HAP raw manifest SHA，解析真实 Mach-O
LC_UUID，要求该 UUID 出现在同包实际 native target ELF。A 重建包通过，
UUID d61d99aeb6234ada810a4753765dac21。用真实 filled raw + 真实旧 Glass
native ELF 构造未签名 negative-stale-native.zip，预检实际拒绝；该负例
从未安装。该 witness 是输入身份检查，不是所有 AOT 转换的正确性证明。
observe_dualcounter 在安装前执行预检；新 runtime 从实际 target descriptor
有界解析并缓存 UUID，通过 sourceImageUuid 导出，observer 将其与包身份
比较；旧冻结 runtime 无字段仍可观察，但不声称完成 loaded UUID 对照。
设备不能读回整个已安装 HAP，仍区分包哈希、安装回执与 loaded image。
Python 三工具 py_compile 通过。磁盘 15GiB，保留 8GiB，不新增 worktree。


## RR 有界设备结果与恢复

texture-ownership-filled/content-control：PID57087，40.19秒与基线相同
0x194bab7ffe1a76a5、1272x2860 出帧，sourceImageUuid 字段存在。
同一新 runtime 单 A PID58052 观察100.59秒，loaded UUID 与包预检匹配；
62 paint/0失败、66 texture creates/live、retain2/release0/dealloc0，buffer3。
首8份600x260诊断仅观察 create(refs1)，没有进入其审计 retain/release 方法；
不能据此排除 ObjC 优化 RR 或直接底层调用，也不能声称已找到最后释放者。
124 completed callback 全部保持有效 Completed handle，缺 handle 为0。
真实 Timer63/HTTP131，新手机HTTP收据独立保存。appearance/result.json
正向标题及圆角为true。观察按明确计划停止宿主，非崩溃或超时当终止。

该诊断未修纹理增长，不作为常用默认实现：已冻结源码/HSP后撤回这次
显式 texture RR override 与计数，只保留已测 loaded UUID 的观测功能。
下一步应追实际持有者/底层RR路径，不能再以完成回调不存在作为前提。
本轮用户要求的方向/圆角已有0a92feb与双App十次输入证据；Glass仍是
已量化缺口，不能写成完整效果已修复。


## 常用 runtime 收尾与新检查点

撤回诊断 RR 后 main 常用 HSP 构建 6.641 秒成功，签名 ELF 确认保留
CATintedImage/sourceImageUuid，且不含 texture ownership 诊断。冻结
normal-button-identity/runtime-1000041.hsp 及 manifest。该常用包重新安装后
ContentB PID61074、37.78秒实际同hash控制通过，loaded UUID
字段存在；只称单次控制，不扩大为两App/十次重启/Glass通过。随后明确
force-stop 成功，避免测试持续增长；Counter A/B 保持正常 filled 安装。
HTTP fixture 已按150秒预算自行退出，无挂起观察器。当前 main 提交输入
暂存mtime、包内native身份预检与loaded UUID观测功能；纹理RR仅留诊断
归档，不进入常用默认实现。按钮方向/圆角仍以0a92feb双App设备验收为据。


## 下一轮：不覆盖 RR 的纹理创建调用点

上一轮属于progress：0a92feb按钮及d4aa6ca暂存/包内与loaded image身份
校验已提交，常用ContentB控制通过，真实RR设备结果改变了下一步判断。
本轮main开始干净、手机原地址在线、宿主已停止、磁盘14GiB/保留8GiB。
保留全部filled输入与cache/backend；仅为DeviceNewTexture前8次创建记录
Apple实际caller、retain/release/dealloc IMP，不安装自定义RR方法、不增加
纹理retain/release、不降绘制频率。目标先定位实际创建/底层所有权路径，
不是将尚未观测到审计RR误写为没有任何底层引用计数调用。

texture-creator-build.log 6.536秒成功；实际签名ELF含creator audit、
CATintedImage、sourceImageUuid且无RR override诊断。源码/HSP/hash冻结
texture-creator/。ContentB控制PID63038、39.71秒同hash通过。
继续同一固定filled输入单A100秒诊断，独立HTTP fixture上限210秒，
observer明确stop-after-observation；未创建新包名、worktree或Rust缓存。


## 纹理创建已定位 QuartzCore，尚未修回收

texture-creator/counter-A PID64437 最后保存observedSeconds98.20（100秒
预算的最后轮询点），计划stop-after-observation成功。61paint/0失败，
texture65/buffer3，122完成回调handle有效、缺handle0；真实Timer63/
HTTP125。正向圆角appearance仍true；loaded UUID继续与filled输入相同。
实际HTTP收据与原始截图保留。不将仅此单A推为双App新一轮通过。

前8次真正DeviceNewTexture调用caller相同0x605d3b4804，actual private
cache base0x6058ea8000。通过现有CLI cache-address（--runtime-base）映射
到QuartzCore preferred0x18450c804，函数起点0x18450c5dc，偏移0x228。
cache-disassemble读取原cache对应指令，调用0x18801b6a0的下一条是
str x0,[x19,#64]；cache-selector实际解出newTextureWithDescriptor:。
因此可直接观察的是QuartzCore内部对象保存new纹理返回值，不能仅由Rust
live计数推断Rust孤立泄漏。内部对象的确切C++类、销毁与缓存驱逐尚未定位。
retainImp0x60592b9de8/releaseImp0x60592ba038对应libobjc.A.dylib的
0x180411de8/0x180412038，分别分支至0x180411d5c/0x18041237c。
这是当前无customRR实例的默认方法，不外推所有优化RR都必经ObjC消息。
反汇编、VM映射、selector结果在texture-creator/cache-analysis/；没有
解包/重打完整cache，仅读取数百字节指令。不增加引用计数，不回收仍可能
被Apple持有的纹理，不靠降低timer/绘制频率掩盖增长。

下一步针对实际QuartzCore owner及清理路径取证，不再重新猜纹理创建位置、
完成回调不存在，或将静态hash的低texture判作修复。常用诊断为每guest
至多8条creator日志，无RR override；实际构建与设备控制/动态截图都已测。
原normal-button-identity冻结HSP可直接恢复，Counter输入没有替换。
宿主已按计划停止，ps复核无该PID；HTTP fixture已按210秒上限自然退出，
收尾检查未找到可发SIGINT的进程（fixture-planned-stop.json的pids为空），
HTTP日志存在stopped。不将计划发送信号写成实际已发送。main原goal active。


## 下一轮：捕获已确认调用点的 QuartzCore owner

上一轮是progress：ae800b2与实际cache地址/指令/selector证据已提交；
本轮先读续接入口及当日末尾，main初始干净。新增临时只读ARM64入口，
尾分支传递原x19/x20/LR给C++；原三个ObjC参数、callee-saved寄存器和LR
不修改，最终仍调用原DeviceNewTexture逻辑。只有caller严格等于当前
cache base+0x450c804时读取owner前96/source前32字节；该callsite原指令
已访问owner+88与source+184，其余调用者不解引用保存寄存器。限前8条。
该偏移来自固定cache的实际证据，仅作本轮诊断，不宣称跨cache通用ABI。
不更改RR、缓存策略、texture内容或绘制频率，目标识别内部owner布局。

texture-owner-build.log 7.018秒成功。首次对签名包stripped ELF按内部符号
反汇编，objdump警告missing symbol，不能将其称入口不存在。改从对应
unstripped构建ELF读入口0x7a14c0，确认仅mov x3,x19 / mov x4,x20 /
mov x5,x30 / b forward@plt；再按签名ELF实际PT_LOAD映射读取相同地址
16字节，前三条和尾分支编码匹配。证据entry-unstripped-disassembly.txt
和packaged-entry-bytes.json均保留，无需复制大调试库或重新打cache。
源码、签名HSP、hash、临时stripped库冻结texture-owner/。正在ContentB
控制与后续固定filled Counter的同输入有界诊断。

新增小工具cache-pointers，复用已有rebased_pointer/实际slide链解码，
限制8字节对齐、1..64项、checked_add，避免把AUTH_CONST原始PAC链位
当成可执行地址。复用唯一artifacts/host-tools-target与DEBUG=0；本次cargo
仍触发metal2vulkan依赖重编译，ps确认rustc在实际高CPU工作，非凭无输出
重启构建。磁盘13GiB仍高于8GiB，继续监控。rustfmt默认递归格式化mod
子模块，已撤回本轮造成的七个无关格式差异，只保留三个目标工具文件。


## owner 记录地址复用与源图像清理路径（证据，不是修复）

texture-owner ContentB PID3769，37.94秒同hash通过；单A PID5722保存
99.99秒，62paint/0失败、texture66/buffer3，124完成回调handle有效、
缺handle0。真实Timer63/HTTP124，独立手机收据134份、末条ticks67/
seq134，二者保存时间不同，不能把轮询值视为完全同步。正向圆角通过。
observer已计划停止宿主，ps确认无host；HTTP按210秒上限自然退出。
该次仅单A诊断，不覆盖新双App/生命周期/完整goal门槛。

实际固定调用点捕获x19 owner及x20 source。owner前两个word均等于
source，+64在创建前为0、+88是descriptor；例如body owner0x61da0b8280
和source0x61d9cb80c0在不同帧重复出现，同时旧facade仍存活。只能说
地址被复用，不能区分仍存活对象重置与allocator回用，更不能继续断言
每帧所有CPU owner永不回收。source前word为0x60c14c68d0，实际private
cache base0x60584c8000，映射QuartzCore AUTH_CONST preferred
0x1e8ffe8d0。尺寸word也对应600x260，但具体C++类名仍未证实。

首版cache-pointers依赖原split-cache slide信息，实际失败no cache rebase。
原因是为磁盘保护保留的primary缺原sidecars，cache::load使用已链接HSP+
cache-data.pack回退；其synthetic mapping没有slide_info_size。不能将失败
当作vtable无效，不能直接把带PAC链位的raw数值当代码指针。
工具现支持HMDATA01里实际保存的page size/valueAdd/page starts：校验
UUID/preferredBase、metadata范围/CRC，沿该页真实v5 chain验证slot成员
再解码target；无链slot严格拒绝。保留原split-cache路径，未恢复或重打
完整cache。首次host工具构建2m27s，补packed路径后增量6.42秒。
该过程复用唯一host-tools-target，但依赖重编译消耗约1GiB，磁盘13GiB。

实际命令（固定本轮cache）：
  artifacts/bin/harmonios cache-pointers <cache> 0x1e8ffe8d0 --count 12
12项成功解码，source-vtable-decoded-packed.json保存结果。count0/65、
未对齐地址、vtable之前无链的null slot均实际拒绝，负例结果保存
pointer-negative-checks.json。旧CLI按APFS clone备份harmonios-before-pointer-tools，
artifacts/bin/harmonios已更新新CLI，前后SHA保留host-tool-identity.json。

前两slot是0x18461f318/0x18461f31c，指令分别分支/调用0x184514f6c，
第二条路径在返回前还有额外调用；仅由此不指定其完整语义。后者再到
0x1844cb5f4。基类清理指令检查
source+12的bit31后可到0x184514b64全局清理路径。创建时的字段不是
销毁时字段，没有动态命中证据，不据此认定该分支永不运行或强设标志。
目前定位到实际表与清理代码，尚未证明具体漏释放位置，不修改其缓存策略。
对应disassembly文件保留。quartzcore-scan读取4.17MB __text，扫描+64
清零/objc_release调用仅产生候选，邻近两个命中实际属于其他大小对象；
没有据此冒充owner析构定位。后续应沿上述已验证表/清理路径继续取证。

临时硬编码调用点的ARM探针已完整冻结HSP/源码后从main撤回，不作为
通用产品路径；临时31,139,344字节ELF解压副本已删，SHA/入口证据及原HSP
仍保留。已恢复ae800b2原native源码（与texture-creator源SHA一致）及
root签名HSP，按已验证冻结runtime重新安装回执成功。source写回当前mtime
确保后续Ninja重编译临时probe object，不能只依赖旧mtime。Counter A/B
filled安装未更换，手机宿主保持停止。main仅提交可复用指针工具与本轮
实测记录；纹理增长、生命周期等原goal要求仍未完成。
