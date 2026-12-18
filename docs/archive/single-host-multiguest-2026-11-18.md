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


## 下一轮：branch island 与完成 Block 释放的证据缺口

上一轮cf252a5属于progress，源vtable与packed指针工具改变了后续定位。
本轮main从干净状态开始，手机原地址在线，磁盘13GiB，保留8GiB。
texture-release-path/analyze_release_calls.py只读mmap实际cache HSP，
解析PT_LOAD与cache UUID定位原VM；扫描4.17MB QuartzCore __text中的
B/BL，沿实际ADRP+ADD+BR island或直接B转发解析目标。原“只找直接
objc_release BL”会漏island与寄存器专用入口，已补分析范围；扫描不是
所有间接/函数表调用的穷举。27个release导出解析成功，x16/17/18实际
无对应导出，错误保留。另查CFRelease/objc_storeStrong及邻近+64 load/add。
第一版43处/32种selector候选中未见release，只是该局部扫描结果，不能
推导没有释放。现101199条直接调用/分支与候选JSON/脚本保留同目录。

确认creator函数0x18450c9f4从owner+64载入x21，0x18450ca14经
0x18813b3f0到_objc_release_x21(0x180406384)，其前面是替换texture view
的分支；不是由此证明常规body旧纹理已释放。更完整函数尾已保存。
不改cache字节，不增加完整cache/新target，只读取小片段与mmap现有HSP。

现有handler audit只证明调用/Completed handle与嵌套selftest释放，实际
每帧wrapper未统计disposal。新有界诊断增加completed/scheduled handler
Disposals（在原_Block_release返回后计数），前4次只读原Block的size/
invoke/dispose/captures，保留原复制/调用/释放代码，不增加retain/release。
指针按既有StripData/CodePointer处理PAC；第一次构建后补descriptor数据
指针去PAC，再构建；仅第二个包冻结并安装，不将首包当设备结果。
新HSP与源码/hash在handler-dispose/，先ContentB再固定filled单A诊断。
即使Disposals为0，也需区分未进入dispose与原Block释放中途fault，不能
仅以该单一值证明从未调用；若二者都增长则继续查原始dispose代码。


## 实际 Block disposal 与 ISA：均未解释纹理增长

handler-dispose控制PID15622、37.40秒同hash通过；单A PID17387
100.70秒、64paint/0失败，texture68/buffer3。completed注册130/调用128/
wrapper disposal128，scheduled63/62/62；两个completed与一个scheduled
差额对应仍存活的当前CB，不能称全部注册项已完成。disposal计数在
原_Block_release返回后增加，证明wrapper dispose已进入且该release
返回，不等于所有原始capture对象最终析构。真实Timer63/HTTP126、
正向圆角截图通过；观察按计划停止。该结果不支持包装Block一直未释放。

原始前几份completed block size40/80、scheduled48，flags0xc0000000，
没有HAS_COPY_DISPOSE位。原invoke分别映射QuartzCore0x1844ac2e4/
0x1844ac414/0x18450b774；前两个实际代码涉及context完成序号/统计。
对应代码/地址在handler-dispose/callback-code，不能把已释放包装器当
GPU纹理回收修复。没有更改原handler派发线程/时机或手动提前触发。

进一步临时只读context-vtable：只在已验证invoke=cache+0x44ac2e4、
size40的首个completed block读其capture context首word。该回调原代码
读取context+5152，注册时对象实际存活。控制PID20377、38.32秒通过；
context=0x61d867c000，vtable0x60c14cd300，当前cache0x60584c8000，
preferred0x1e9005300。128项按真实packed slide链解出；其slot78/84函数
0x1846e721c/0x18448b044直接调用已确认creator0x18450c5dc，建立实际
context表与纹理创建路径的对应。未将邻近slot86的数据上传方法误作销毁。
该临时硬编码探针仅冻结，不进入最终常用代码，控制后明确停止宿主。

texture-isa再只读前16帧/最多4个存活texture的raw ISA与class+32 word。
控制PID23774、38.01秒同hash通过；单A PID24915最后保存68.24秒
（70秒预算最后轮询），30paint/0失败，texture34/buffer3，60完成回调/
60disposal。真实Timer30/HTTP62，正向圆角通过并计划停止。
body texture retainCount1、ISA0x01000061dac45a11，runtime class
0x61dac45a10，classData0x80000061da803924；目标retainCount3对应
ISA0x03000061dac45a11。与实际_objc_release的类掩码/default-RR位及
inline计数相符，没有看到RC编码为零的immortal对象。不能据此证明每个
旧texture实际进入过release，亦不直接改写ISA/refcount。源码/HSP/原日志
冻结texture-isa/，两个临时探针后续都撤回保留常用handler计数。

函数边界元数据也已读取并ULEB解码为12783个start，creator与回调起点
均实际在表中。texture-release-path/field-address-release-helpers.json的
owner附近候选0x1844b0d44，检查完整指令发现原ADD x0,owner,#64之后
x0已被MOV覆盖，不能当作该字段传给释放helper。这只是静态候选，非命中
最后owner的证据。分析脚本/反汇编保留，避免再次只按邻近指令判语义。

## CARenderer 生命周期回收实验（待设备结果）

保持guest/model/window、queue和目标texture，仅每16帧在GPU fence完成/
readback之后先drain当前frame pool，再release实际CARenderer；清空本地
renderer/context/root标记，让下帧走原构造与context→layer绑定流程。
不重复之前只setLayer:nil导致静态帧的候选，也不将简单资源下降当通过。
先drain是因为当前真实CB完成回调会在其析构路径执行，不能先销毁它们
capture的renderer context再让回调运行。失败仍poison target，避免盲分配。
新增rendererRetirements计数，仅作16帧诊断，不宣称这是最终缓存策略或
已修内存。先固定ContentB控制，再固定filled单A100秒观察跨多个回收边界
的真实hash/Timer/HTTP；若静态/丢帧或texture继续线性增长则撤回候选。
没有重打cache、新guest包名或新Rust target；磁盘仍高于8GiB。


## 16帧释放失败：定位到缺少 MTLResource.heap

renderer-retire控制PID30321、37.67秒同hash通过。但单A PID31809
52.9秒即finished=true：scenePaints14、layerRenderFrames16、retirements0、
targetBusy/poisoned=true，fence16创建/15释放。阶段9发生SIGSEGV后经旧
scene恢复路径返回dyld-returned-unexpectedly；terminalSignal0/PC0不能
据此称没有故障，ProbeSignal已保存真实pc0x6058900f30与栈。不重启同一
失败guest冒充持续通过；按明确stop-after-observation保存截图/日志后停止。

该旧observer记录finished却退出码0，仅表示采集结束，容易被误读。现
增加guestFinishedDuringObservation/observationEndReason；实际看到终态时
先保存证据与截图、执行明确请求的cleanup，再报非零，不自动restart。
正常观察时限届满标duration-elapsed，不将超时视作guest终止。新增三个
HDC边界重放测试：真实终态字段触发失败且不重启、请求的清理先于报错、
正常有界观察不假称终止；3/3通过，既有managed观察测试1/1通过。
测试不装包/不调用设备，不作为设备渲染验收。原失败真实记录仍保留。

在下一build覆盖调试ELF之前，通过已记录deallocImp0x6055ab1008与真实
ELF符号0x771008求load bias0x6055340000。实际故障栈frame0指向
MethodSignatureForSelector:602（ELF0x7715d8），并非Dealloc；frame9/10
映射CallVoid与hm_ca_renderer_render_layer:3872，即renderer release调用，
而不是前面的pool drain。原symbolizer/nm结果与来源说明保存在
renderer-retire/native-fault-symbolization.json，后续不能拿新build符号
直接解释旧PC。frozen源码第3872行和签名HSP均保留，可交叉核对。

guest frame3对应QuartzCore0x184503ef4，之前一条BL到0x18801a6b0，
cache-selector实际解出heap；后续0x18801b170是makeAliasable，仅heap
非nil才调用。缺heap导致进入通用MethodSignatureForSelector，内部枚举
全局协议列表时fault；不能把它简化为所有协议数据都坏或盲跳过析构。
本机Xcode iPhoneOS SDK MTLResource.h:310-314明确heap为nullable，
非heap分配资源返回nil。当前Rust new_texture/new_buffer路径均直接分配，
native没有newHeap路径，所以给Texture/Buffer实现真实heap=nil是正确
API语义，不是伪造GPU能力。增加metalResourceHeapQueries计数验证命中。

先恢复已测handler-dispose常用代码/安装包；加入heap实现后的非周期清理
源码单独冻结standalone-heap-source/，再只为实验恢复16帧retire逻辑。
renderer-retire-heap/冻结新HSP/三份源码/hash，保留新native-symbols.txt。
其ContentB PID38677、37.56秒同hash通过，正进行固定filled单A100秒。
成功与否以跨多个实际回收边界的新hash/计时/HTTP及live资源判断，未提前
写成稳定内存修复。磁盘13GiB，唯一main与现有target/cache仍保留。


## heap 修正越过原 fault，但周期退役仍阻塞：撤回周期策略

renderer-retire-heap单A PID40085最后约100.2秒：paint停在14、retirements0、
heapQueries1、buffer从3降至1、texture19，root仍finished=false。真实HTTP
worker继续（保存network1160）而NSTimer停在ticks15。只能称清理未完成/
主线程业务停滞，不能称guest已终止，也不能将网络还活着当双端通过。
此观察按预先明确stop-after-observation停止，日志有force-stop成功；
不是依据时限推断进程自行死亡。未继续启用16帧策略为常用修复。

已恢复standalone-heap-source的非周期源码，只保留正确heap=nil、
handler disposal观测与observer终态非零；新常用HSP冻结standalone-heap/，
ELF确认无retire/contextVtable临时标记。ContentB PID37874、37.40秒同hash
控制通过。现正在该包上150秒双App回归（dual/，start-second，故意保留
同一host给后续display/input）；HTTP fixture预算300秒。尚未取得结果前
不记新双App通过；测试结束要明确停止宿主/fixture，保留8GiB。

## 已核对真实 command-buffer 生命周期方法，尚未接入

发现一种待验证的时序解释：已完成CB若仍被持有，当前桥只在其析构路径
执行Apple handlers，waitUntilCompleted只等待Rust而未通知Apple状态机。
这不等于回调完全不执行，也不能仅凭差额指定是“首个”还是“最后一个”CB。
需要在实际后端完成时派发，并保留每个buffer的exactly-once与所属guest。

为查方法先在Mac原生Metal只枚举_MTLCommandBuffer（无设备/GPU提交），
没有启动/安装iOS模拟器。command-buffer-completion/mac-methods.tsv仅作
候选名，不能代替目标iOS证据。随后按实际iOS cache class export，使用
cache-pointers解class+32→RO、RO+32→method list，得到106个方法。
解析依据仓库已有Apple dyld源码：common/ObjCVisitor.cpp相对method格式、
common/DyldSharedCache.h ObjCOptimizationHeader，当前flags0xe000000f，
12字节entry；selector/types均相对缓存selector buffer base，IMP相对自身
字段。不能把类型偏移错误当作普通相对entry。全106名称/类型可打印，
ios-methods.json、原字节和decode_ios_methods.py均保留。

目标实际方法：
- didScheduleWithStartTime:endTime:error:，v40@0:8Q16Q24@32，IMP1a54de5dc。
- didCompleteWithStartTime:endTime:error:，同类型，IMP1a54de154。
- didSchedule:error:，v32@0:8Q16@24，IMP1a54de7e4仅RET，不可误用。
- addScheduledHandler/addCompletedHandler及dealloc均已在同表验证。
完整反汇编显示两个WithStartTime方法设置状态3/4、调用并清空handler链；
dealloc也调用相同链处理函数。这解释了为何旧代码能在析构时看到回调。
Mac check_lifecycle.m对零初始化真实_MTLCommandBuffer注册两个handler，
用实际typed方法传0/0/nil后，释放前后scheduled/completed都恰为1；
mac-lifecycle-result.json明确hardwareSubmission=false，不能称iOS GPU通过。

下一步实现仍未进行：在backend真实Scheduled/Completed后、guest gate
已重获且对应owner线程上，调用经类型校验的Apple通知方法一次。需要
commit期间/等待完成前持有ObjC self，完成后正确归还；在frame fence后
也排空仍存活的已完成facade，不能依赖dealloc。注意回调重入、锁外Apple
调用、原helper清空链后dealloc不得重复调用，错误状态不得伪报Completed。
0时间戳只表示未提供GPU计时，不虚构测量。是否由此解决清理等待/纹理
增长，必须用同输入设备再验，当前没有提交或安装该时序修正。

## 用户询问 Harmonios-stable 的用途

实际git worktree list：main仍在Harmonios；Harmonios-stable是分支
codex/recover-multiapp-network，c79d997，工作区干净，作为旧恢复对照。
main artifacts/host-tools-target仍是到stable/artifacts/host-tools-target
的符号链接，当前工具构建复用它，所以不能直接整目录删除。未在stable
继续研发，也未因这个询问删除目录。另实际Git报告三个recovery旧条目
prunable（gitdir指向已不存在路径）；与旧文档“recovery目录仍保留”的
描述不同，不能未经检查依赖目录存在。本轮未执行删除/prune操作。


## 非周期常用包双 App 回归与测试服务超时收尾

standalone-heap HSP在同PID39493完成150秒双App观察，观察器正常
observationEndReason=duration-elapsed，不将它写为guest终止；两次前台
动作都执行。随后display/result.json=true，A三图Timer195→200→204、
B160→165→170，分别与新手机收据/新非重放帧一致。未启用周期retire。

接续操作超过HTTP fixture原300秒预算，原input/在任何点击前因缺新
收据失败，false/error原样保留。实际pidof仍39493，没有重启宿主或重新
安装以掩盖失败。memory-before-input-resume.log保存当时Total PSS862613kB、
GL463188kB，这是单点内存，不是稳定/无增长证明。后续操作应由一个
有finally cleanup的有界协调脚本执行，不将服务预算与人工接续时延分开。

resume_input_bounded.py为同一PID启动新120秒fixture，输入检查预算90秒，
finally再次核对PID后明确force-stop并SIGINT/wait自己创建的server子进程。
input-resumed/result.json实际inputBusinessAcceptance=true：五轮十次交叉
点击，每次目标+1、peer不变，两端clicks5。末条独立收据A ticks536/
seq1089、B488/999；这不是仅150秒的照片，不能混淆时间。新服务与原
服务的日志分开保留。input-resumed-cleanup.json确认观察到39493后停止
成功；不杀其他PID，不留下泄漏实验长跑。source/guest/cache未切换。

常用代码仅包含standalone heap API、原Block disposal观测、observer
终态非零及其3个重放测试。原有managed观察测试也通过；diff/py_compile
通过。不包含失败的周期retire、临时context/ISA读探针或尚未实施的
Metal完成状态通知。当前纹理增长与清理等待问题仍未修，最新同包10次
冷启动、原生生命周期/关闭回收重开等原goal验收仍未完成。

本轮常用heap与观察器修正已提交main，两个提交见Git log。收尾
工作区干净，测试宿主/fixture已停止；df当前19GiB可用（本轮起初13GiB），
不将这个差额归因为未执行的清理。后续仍使用8GiB保护线。


## 完成通知首轮失败与真实 IOSurface 追踪依赖

在main实施每CB commit保活、真实backend状态驱动的scheduled/completed通知，
通过目标类实际方法及精确ABI查找，在guest gate重获后、handle锁外调用，
并以通知守卫防止重入重复派发。0时间戳表示未提供GPU测量。错误通过
NSError传递，不能把backend失败伪报Completed。当前只是候选，未验收。
第一次构建因引用不存在CommandBufferError失败，改为明确的backend错误
桥后小HSP构建7.046秒成功；未新建Rust target或重打cache。Mac helper在
NSZombieEnabled=YES下仍释放前后各1次回调，无硬件提交，不作iOS证据。

冻结completion-notify/首轮HSP/source/manifest；ContentB PID49918控制失败，
不是双App验收。最终finished=true、signal11，首轮scheduled/completed
通知计数各1而实际handler invocation为0。进一步读取HarmoniosSignal
（旧控制器未收集此tag）保存signal-live.log，发现更早15:43:31.816的
stage9 SIGTRAP及16帧：实际didComplete+0x26c调用0x1a54df324追踪检查，
进入IOAccelerator dispatch_once初始化，再到IOSurface0x1c2848128，发
IOConnectMethod selector32的一标量输出请求。原Rust仅支持selector13，
因此该请求未处理；不能只按后续最终栈异常猜原因。native符号表已在
下一build前保存，ASLR bias0x6055340000与当前ELF映射一致，符号化
明确为DrainReadyCommandBuffers→CommandBufferCommit→CARenderer提交。
first-fault-frames.json中高于cache的地址包含真实映射到IOAccelerator的
0x28680c0a8，不能仅因大于常见cache范围认定是坏地址。

反汇编确认IOSurface在请求错误时返回null，IOAccelerator自身分配4字节
且写零作为追踪fallback。候选补充selector32严格无输入/一标量输出
布局校验后返回kIOReturnUnsupported，不伪造Apple内核共享页，不跳过
Apple完成handler，也不把所有未知selector改成成功。接下来定向Rust
验证和同一ContentB控制；结果尚未取得。PID49918已明确force-stop成功。
磁盘19GiB，仍守8GiB；失败包保留，不将它作为正常默认基线。


selector32请求的实际target反汇编显示一标量输出，SDK IOReturn.h:109
确认0xe00002c7=kIOReturnUnsupported。新增协议单测与既有limits测试2/2
通过，负例输出count2保持不处理。小HSP14.166秒构建完成，冻结
completion-notify-iokit/含源与SHA，未改cache/backend/guest输入。

首轮采集器增加HarmoniosSignal造成标签11个，设备hilog只允许10个，
原control-console/result因此失败，不能改写成自动通过。已保留false，
工具删去本控制未使用的HarmoniosReport标签。随后独立读取同一PID54885
的ManagedGuestState/RecoveryFrames/Signal日志，independent-control-result
依据实际相同hash0x194bab7ffe1a76a5、1272x2860、session1000与running状态
通过补充出帧/状态控制；这不是重新冷启或10/10。此PID完成通知1次，
注册/实际invoke/dispose均2，句柄有效，fence1创建/1释放且poison=false。
不能把supplemental控制写成旧采集器通过或扩大为双App验收。

run_counter_bounded.py启动独占fixture160秒与单A观察100秒，定时取同PID
内存并finally停止自己创建的进程/fixture，避免接续拖延而泄漏长跑。
当前实验尚在进行，只有实际新帧、业务收据和资源趋势才能决定是否改善。


单A PID56403最后保存98.31秒（100秒预算的最后轮询），61paint/0失败，
62次真实scheduled/completed通知，124次完成handler注册/invoke/dispose
全部匹配，124次均见有效Completed句柄。buffer2、CB1；texture65仍增长，
因此完成通知纠正时序但并未修纹理增长。最后独立手机收据ticks65/seq135；
正常duration-elapsed后按请求stop-after-observation明确停止，协调器看到
PID已空，fixture也已SIGINT/wait。不能将时间预算写为guest自行终止。
五次内存样本含启动阶段，最后PSS454258kB、GL201743kB；保留原始
counter-memory-*.log，不把末两点接近当长期稳定。

单A原始截图文字正向/圆角通过。verify_counter_button的--output实际是
目录；此次命名counter-button.json仍是目录，结果在其result.json，曾
误按文件读得到IsADirectoryError，仅修正读取路径，不改截图/判定。
IOKit完整13项通过，managed观察谓词1项通过，py_compile/diff检查通过。
当前完成通知在commit/wait/frame fence安全边界排空，尚未支持任意空闲
调用者的独立异步通知线程；未设备验证backend错误分支，不能称完整Metal
一致性。run_dual_bounded.py把150秒双App观察、显示、十次交叉点击和
finally清理连在同一有界服务内，正在进行。


## 完成通知同包双 App 设备回归完成（仍非完整goal）

completion-notify-iokit/同一HSP、固定filled A/B，单宿主PID58408，
150秒观察最后保存149.14秒，正常duration-elapsed，start-B/return-A
都执行；没有因观察时间届满重启。随后display/result.json=true，
A三个实际截图Timer120→124→129、B87→91→96，各有新的非重放native
帧与独立新手机HTTP收据。input/result.json=true，五轮十次交叉点击
全部目标+1/peer不变，两端clicks5；每步仍有两端新timer/HTTP收据。
最后收据A ticks197/seq421、B151/323；这是后续display/input的总时间，
不是仅150秒观察。两端最后显示截图文字正向/圆角独立复验均通过，
button-A/result.json、button-B/result.json保留；不代表Liquid Glass。

final-state-summary.json：A completed通知91/注册182/invoke182/dispose182，
B88/176/176/176；scheduled两端注册/invoke/dispose分别91/91/91、
88/88/88，无完成回调缺handle。每个输入步骤的已保存状态两端均
scenePaintFailures0且poison=false。收尾额外读取时B正在下一帧：busy=true，
poison=true，fence88创建/87释放、renderFrames87；源码render guard在
每帧开始预置poison，成功后清零，所以此单点不证明持久fault，也不能
声称最后那帧已完成。随后按协调脚本预定cleanup force-stop成功，没有
以重启伪装持续通过。post-input-fault-log保留，未见新的stage9渲染故障。

内存仍不合格：A texture95/B92、buffer各2；display后PSS648148kB、
GL266188kB，input后PSS723075kB、GL331928kB。没有因此称已修纹理增长。
双App实际计时/网络/输入/显示回归通过范围明确；原生生命周期、
关闭/join/回收重开、resize、当前完整产物10次冷启动仍未验收。
当前完成通知是正确时序子修正，不是完整异步Metal实现或总目标完成。

恢复/复验入口：本目录runtime-1000041.hsp+manifest.json；
verify_private_guest_frame.py按既有managed参数可安装小HSP和固定ContentB；
run_counter_bounded.py、run_dual_bounded.py保存实际协调命令与清理。
重跑须新建证据目录并修改脚本输出路径，不能覆盖此次false/true记录。
两个脚本都已退出，dual-cleanup.json显示原PID58408已明确停止；最终
pidof为空、TCP51098无listener，磁盘19GiB，main唯一研发目录，保留8GiB。


## 完成回调之后的一次性 CARenderer 清理诊断（进行中）

b8a5c78正常基线已提交，main开工干净、磁盘19GiB、HDC在线；前轮是
实质进展（真实完成通知+设备回归），未完成总goal。现在仅第16个完成帧
做一次renderer release，区分及时完成通知是否解除旧清理阻塞。保留
guest/model/root、输出texture/queue，真实fence完成和Apple通知后先
drain当前frame pool，再清target指针并release；记录两个phase日志与
retirement计数。新renderer必须重设bounds，所以清logicalWidth/Height；
旧失败实验缺此重建几何重置，不能直接沿用。此候选不是默认周期策略，
也不预称内存修复。源基线克隆在completed-renderer-release/baseline-*，
成功/失败都保存新HSP+源码，结束撤回临时诊断。首次diff命令在本机
报illegal option，改用Python difflib读取旧实验差异，未修改其他目录。
下一步小HSP构建、固定ContentB、单A有界业务/新hash/资源检查；未获
结果前不称释放成功。仍复用唯一target，不重打cache，不新增worktree。


## 用户要求安装既有 swiftui.toggle 并测试切换/长按

用户指定artifacts/component-matrix/device/swiftui.toggle目录；实际包含
两个不同二进制.app。选择builds清单与既有目标一致的swiftui-toggle.app，
SHA bdfa0ffae1e7e39a4f54b04c3adec94401cdc579534119d67a53a94573a237c0，
保留原SwiftUI Toggle公开API及onChange valueChanged埋点，不重编译guest。
另旧ComponentMatrix.app SHA d742…属于不同输入，不混用。
完成通知后的一次renderer释放候选ContentB PID63812、41.04秒同hash
通过，但用户转向Toggle时尚未运行跨第16帧诊断；明确停止宿主，恢复
三个native文件到b8a5c78，未将该候选用于Toggle。该诊断尚无清理结论。

既有Toggle feature目录是旧模板且未构建，先整体移动到toggle-request/
previous-generated-module保留，再按相同bundle/同moduleName重新生成
当前共享宿主模板（不是新独立包）。prepare_shared_guest只克隆审核过
的sysroot/probes，生成小IPA保存原始三文件；构建13.686秒成功，小HAP
UUID/SHA身份检查通过。版本保持1000041，不重打cache、不新建Rusttarget。
安装采用前轮验证过的completion-notify-iokit正常HSP，避免一次释放候选
干扰；安装/模块清单/launch回执保存toggle-request/，正在读取真实设备
出帧与组件日志；切换/长按/Liquid Glass尚未得出结果。


## Toggle 实机结论：显示通过，切换和长按效果未通过

原始SwiftUI fixture未重新编译；HAP验证的source UUID
f866fea868a53cf5a46d6a25e277abbe与设备loadedSource完全相同。
normal completion-notify-iokit HSP安装后，PID1019/TID1323真实SwiftUI
Toggle出帧，白底Enable和灰色关闭开关、上方红色状态标记可见，
before.jpeg保留。这比旧RESULTS表中0x40be18早期启动失败有进展，
但不能把画面显示当正常交互通过。宿主仍同包1000041，其他模块保留。

真实uitest click980,978命中组件显示区域，Harmony Down/Up坐标映射
为guest280,279.43；间隔约0.101秒，未见SwiftUI valueChanged，也未见
Delivering touch日志。之后longClick同坐标，Down16:07:51.703、
Up16:07:53.209，持续1.506秒；同时保存三张原始hold截图。首张截图
采集在longClick命令未结束时完成；CLI命令未结束本身不等于每一像素
采集时刻都处于Down，因此同时保留输入时间与截图起止。
开关和状态ROI[75,275,1080,1100]在点击/hold三图与before完全相同
（RGB绝对差0），无切换、无长按玻璃形变/模糊可见证据。白色平底
fixture本身也不足以独立验证背后模糊/折射，不把“没看到”扩大为
所有Liquid Glass都不支持。

press-settled-events：sceneEventCallbacks1、scenePaints1、validFrame3、
纹理3，running=true/finished=false/poison=false；之后触摸仍到宿主，
未见实际UIKit交付标记。先定位input delivery/guest event callback，
不能据此先归罪shader。代码另有旧UISwitch setOn/sendActions兜底与
UISlider强制0.8路径；本次未命中，后续即便命中也不能用作原生gesture
正确性的证明。未在本轮为得到PASS伪造onChange或直接改guest状态。

所有安装/身份/输入/截图和result.json在toggle-request/；原guest
二进制/Info/fixture封入小IPA，旧生成模块已完整保留，最新模块使用
当前template。临时生成的build-profile模块行已保存generated-profile-row，
构建后恢复HEAD原profile，避免把本次忽略产物路径当持久源码修改。
重建先运行prepare_shared_guest.py该IPA，会按原名重新加入profile；
既有目录复用时用--reuse-module guest_swiftui_toggle_56353a56。
手机保留当前Toggle前台供用户查看，没有遗留资源实验/HTTP服务；此
fixture当前无持续重绘，三个texture没有增加。仍要在接续时查实际状态，
不假设PID1019持续存在。原多guest目标未完成且未改变，当前先处理
用户指定Toggle交互，再续资源诊断。


## Toggle 输入回调分段诊断（进行中）

开工读取文档、main干净、df19GiB，原PID1019仍实际存在。尝试只读
dumpcatcher -p1019 -t1323，设备命令不存在，失败保留original-root-stack；
没有因此重启或把观察超时当进程终态。下一步仅首4次scene event回调
增加checkpoint，区分GuestSceneCalls初始化、UIApplication查找、HID符号
解析、UITouch初始化、取event和hitTest。临时诊断不修改guest状态/回调，
原源码已APFS克隆到toggle-input-route/baseline-*；小HSP构建后明确
重启同一输入做可控诊断（原因是加载新增检查点，不是认为旧进程死了）。


分段HSP构建8.142秒，ELF实际含checkpoint字符串；固定Toggle冷启
PID4637/TID4871可出帧。点击仍只有宿主Down/Up，首次检查与稍后读取
均sceneEventCallbacks0，没有进入新增callback日志，不能认定停在hitTest。
HIDumper -h可用（--help不支持，失败保留），线程列表与process信息
显示root有CPU活动；/proc/root wchan读为0，不等于有完整用户栈。
下一诊断只改本地忽略的Toggle AppRunner，增加显式Want参数
sampleGuestRoot=true，并仅第20/25/30个2秒poll请求原有NAPI sampler；
默认Want不启用。原生sampler保留errno/SA_RESTART，仍可能影响等待，
故只作诊断证据，不替代无采样回归。未开启所有App默认周期采样。
原page备份和新增page快照在toggle-input-route/，profile临时模块行
只为构建，结束恢复；guest Mach-O保持原hash/UUID。


采样宿主小HAP7.698秒构建，显式Want启用后PID8004取三次样本：第一次
在InspectWindow像素vector销毁，是短时取样点；后两次同一musl等待PC，
原生FP链对应Rust xpc::receive→ipc::message2→Process::dispatch，证明
能回到真正Mach等待，不能继续称root一直卡在首个回调。第三样本后
点击捕获完整callback、HID解析、touch初始化与hitTest checkpoint。
第一次复用observe脚本输出目录覆盖了launch-observation/初始截图路径；
原observe-console仍保存首次完整结果，已抽取initial-route-observation，
所有输入/采样原日志未覆盖。后续event-object/使用独立目录，避免重犯。

只凭进入event obtained而未Deliver，曾考虑event=nil；实际新日志
PID12575显示UIApplication _touchesEvent返回有效0x61d9588200，排除
这个假设。缓存UIEvent方法表也只作辅助，不据旧iOS26头文件改构造。
cache-symbol需--kind objc读取数据导出，默认code失败；UITouchesEvent
未导出并不证明类不存在。UIEvent方法列表为相对list-list，解析四个
候选头均合法，59项base方法可读，相关原字节/脚本保留。

关键实际顺序：callback→touch popped→hitTest returned，紧接同TID
Fast-path: dispatching pending touches，尚未完成前一个事件就嵌套进入
旧Probe路径。源码允许swiftUIReady在任意idleMachReceive重试，未排除
sceneEventDispatching/scenePainting；touch pending还会将已有CF事件源的
Apple接收改成空poll。候选：所有scene注入边界拒绝活动callback/绘制；
已有source时不再用pending touch强制poll；SwiftUI retry仅首个完成帧前。
同时移除UISwitch强制setOn/sendActions兜底，避免伪通过或双翻转。
此时尚未设备验证，不声称Toggle已修。保留checkpoint便于对照，最终
会撤回临时日志与显式采样page，只保留验证过的功能修正。


no-reentry候选小HSP6.271秒构建，PID14773约45.43秒首帧通过（不因
首40秒无帧而重启）。点击后Down/Up完整进入Delivering touch，不再出现
第一次事件半途Fast-path嵌套；sceneEventCallbacks2、paint2、0失败、
poison=false，sampleCount0。但仍无valueChanged，不能宣称Toggle修复。
实际图层树表明UISwitch的ModernVisualElement和leaf UIView位于中间
层级。旧补充派发只处理leaf和最近UIControl的gestureRecognizers，跳过
中间祖先。下一个候选保持原直接view/control跟踪，识别器改遍历完整
命中view→window祖先链，并按对象去重每事件只调用一次；有界日志记录
实际祖先/识别器类，仍不直接改Switch状态。是否正确需真实回调和像素
验证；不能以识别器方法调用成功替代切换/长按验收。


gesture-ancestors HSP6.165秒构建，PID16925约43秒首帧，实际日志确认
ModernVisualElement含LongPress/Pan两个识别器、UISwitch有Tap、HostingView
有SwiftUI gesture/hover；完整Down/Up均派发，但仍无valueChanged。这
只证明祖先路径存在和派发，不把它写为正常Toggle通过。

进一步发现实际ABI错误：现代码把
IOHIDEventCreateDigitizerFingerEventWithQuality末尾range/touch声明为
double，合计12个double；目标iOS实际0x18f0a15ac反汇编使用x5/x6/x7
整型参数（range/touch/options），浮点参数仅d0..d7和栈上两个double。
这意味着原调用未正确传递手指range/touch。直接按目标已验证ABI改为
10 doubles + bool/bool/u32，同时让父hand的range/touch与实际phase一致，
Up不再维持touch=true。当前尚未验收行为。旧third-party sweettouch仅
作线索，不用其不同版本AppendEvent声明覆盖本cache。Apple官方源码
浏览确认IOHID事件模型，但C用户态头路径404、GitHub API tree403均保留
为失败，不冒称已取得该声明；本次签名证据来自实际cache反汇编。
另加入有界GR state/numberOfTouches/isEnabled只读日志，检查识别器是否
真正进入识别状态，不靠主观截图判断。


HID ABI候选6.365秒构建，PID19416约42.98秒首帧。实际一手指Down后
LongPress touches1、Pan touches3、Tap state5(Failed)，Up后仍无onChange。
不能把ABI修正本身当业务通过。旧链先application sendEvent、再window
sendEvent，再直接views/control和手势touchesBegan/Ended，存在同一事件
多入口重放。下一候选仅UIApplication标准sendEvent入口，不再手动给
window/view/GR派发；移除强制Switch/Slider改值及table delegate调用
随旧重放一起消失。保留只读GR状态日志验证一手指不再变三个，必须
重新验证原双Counter点击，不能以Toggle子目标替代已有能力。

父IOHIDEventCreateDigitizerEvent实际反汇编还显示栈上连续两w参数
（touch/options）；ELF与Darwin窄参数栈布局可能不同，这是另一待处理
ABI点，当前未宣称所有HID字段已正确。AppendEvent实际目标读取x0/x1，
没有照第三方新声明贸然改参。网页IOHIDEventTypes.h路径404，不能当
已取得接口声明。


application-only候选6.224秒构建，PID21214约44.5秒首帧；单点击Down
后Pan touches从3降到1，Tap不再在Down立即Failed，但仍无valueChanged。
原长按脚本当时只收HarmoniosTouch/Probe/State，没有检查终态；稍后
完整状态发现longClick期间guest已经finished=true，不能将后续无画面
误写为仅手势未响应。真实16:41:46.181发生MIG0xaf6/2806、request60
未实现，根状态dyld-needs-darwin-call/signal5；Up16:41:47.179 handled0，
因为guest已终止，而不是触摸队列只处理Down。完整终态和额外日志保留
application-only/terminal-state.json、long-press-fault.log。没有因deadline
自动重启，同一进程证据先保存，下一版因协议修正才显式冷启。

本地Apple XNU osfmk/device/device.defs从2800编号，第6为
io_registry_create_iterator(master, c_string[*:128] plane, u32 options,
out iterator)；iokit/Kernel/IOUserClient.cpp:3264起给出服务端语义。
当前本地registry尚未实现全plane遍历，候选严格校验master port、NDR、
count/字符串终止/长度/完整包后返回真实kIOReturnUnsupported，不伪造
空硬件或成功iterator。新增wire单测覆盖正确错误reply、无假端口、
无NUL/超长/错误master负例。下一设备包另有首4次callback内请求原字节
日志，验证真实60字节布局是否与规范一致；未提前称长按修复。


registry-iterator14项IOKit单测通过，HSP12.969秒构建，但PID25121启动
约2.94秒即出现worker原生SIGSEGV，root随后dyld-execution-cancelled，
尚未进入UIKit/2806查询；这不是该协议设备验证通过。匹配当前ELF的
0x7342c0/0x7348cc符号化为hm_convert_linux_dirents:220与
hm_guest_read_directory:275；精确指令是栈局部参数store，不是目录数据
解析的边界条件。故障地址5b56074ff0，尚无该worker allocation确切
边界，不能直接断言栈溢出或扩大栈。读取/proc/25121/maps权限拒绝，
已保存。下一版仅在实际worker错误日志增加已有分配的stackLow/High，
不修改worker栈容量。旧错误完整保留，没有超时后盲重启。

HID父参数adapter补充：目标ldp w8,w9读取incoming SP+0/+4。采用
8字节{u32 touch,u32 options}聚合作为ELF传输参数，避免窄参数按8字节
间隔存放；range单独传u32。Mac arm64裸汇编callee从incomingSP读64位
的4项transport测试通过（0/1 contact × 0/0x12345678 options）。这只是
ABI栈传输检查，不是iOS GPU/手势证明。首次Mac编译缺C++标准头失败，
改无标准库头、明确SDK后成功，原源码和结果在hid_stack_probe*。
当前磁盘16GiB（较前19GiB下降，未据此声称执行过清理），继续保留8GiB。


packed-hid候选6.509秒构建，PID31769约2.7秒同类worker故障：
实际worker stackLow5b81404000/high5b81484000，fault5b56056ff0在此
范围之外，不能增加guest512KiB栈了事。更新当前匹配ELF，原生PC
6055a742fc相对符号化仍需使用新偏移而非上一包7342c0；native-symbols
与原日志均随包冻结。为区分native宿主栈与其他匿名区域，下一诊断只
在worker线程进入guest之前通过pthread_getattr_np/attr_getstack读取
自身原生stack范围，错误时一起记录，不改变分配/权限。
当前主机时钟已到20:23，文档实验仍属11月18日；不将工具poll未出现
新日志的间隔当guest继续健康运行的证明，两个observer均实际非零退出。


host-stack包6.538秒构建，PID34071同一native栈store fault：worker
stack5b81568000..5b815e8000、native pthread栈6057315000..6057415890，
fault5b5605dff0两者都不在，不能增加native pthread容量了事。下一只读
检查继承的sigaltstack范围，确认是否另有平台信号栈；源码当前无自行
注册altstack，宿主平台可能已有，须取实际数据，不靠假设修改容量。
三个新包的早期终态均留存，当前2806长按设备验证仍未达到。


signal-stack包6.562秒构建，PID35627再次实际失败，记录signalStack
5b56079000..5b56080000（0x7000=28KiB），fault5b56078ff0恰低于
下界16字节；native/guest stack范围另在日志中。由此才确认备用
信号栈溢出，未修改平台注册的sigaltstack或加大guest/native线程栈。
目录路径Rust files::directory的4096字节缓冲和native read_directory
的4096字节缓冲同时嵌套于trap栈，候选均改堆临时存储；C++采用
nothrow并在失败时返回Darwin ENOMEM，容量/目录cookie/错误语义保持。
这还不是所有trap路径栈预算合格的证明，先定向协议测试，再设备重验。

目录堆缓冲候选：Rust files 11项通过，Mac native_file_stat通过；Mac
不执行Linux getdents分支。directory-heap HSP13.493秒构建，PID37292
约47.9秒真实Toggle首帧，启动信号栈故障恢复。并不代表所有trap栈合格。
随后点击/长按仍失败：实际2806包60字节、IODeviceTree count13/options1
与wire测试一致；20:34:48.947 root执行brk#1，MACH_SEND_INVALID_DATA
0x10000002，pc60595f92fc/cache6058e38000，非原Unhandled MIG。
终态finished=true，callbacks2/paint3；长按未验收。下一诊断只记录2806
回包与早期失败Mach结果，区分协议回包和后续24字节通知，不伪造成功。
证据toggle-input-route/directory-heap/。当前guest已终态，无HTTP服务。

mach-result包PID41467首帧46.14秒。长按重现终止：2806 dispatched0/
result0，reply id2906/status e00002c7，证明设备确收真实Unsupported。
随后opts500000011（向量MQ、send-only、send timeout）本地唤醒消息
result10000002。cache+7c12fc的brk静态字符串明确为Unable to send
message to wake up port；故障不是2806本身，也不是玻璃shader证据。
下一诊断冻结48字节向量，避免凭猜测放宽校验。2806单测正例改经真实
ipc::message2路由，既有畸形/错误端口负例仍保留。

wake-vector/PID43162冻结向量：普通消息24字节，第二向量send40/rcv128，
非空活动附带数据。现有send_vector校验后专门拒绝普通FIFO附带向量，
由此返回INVALID_DATA。Apple当前源码已小文件下载到证据目录（未拉仓库）：
https://github.com/apple-oss-distributions/xnu/blob/main/osfmk/ipc/ipc_kmsg.c
put_vector_to_user明确无接收aux空间时可丢弃，有空间无payload写EOF头。
候选为每条有界普通消息增加128字节aux存储，入队/通知仍真实、按guest
隔离；本地接收有足够aux空间时copyout，无空间依XNU处理，失败保留消息。
保留原严格aux头校验，本轮不是所有向量模式完整实现。新增40字节唤醒
重放覆盖失败copyout后重收/无重复消息/scalar兼容接收，IPC42项通过。
下一包local-aux设备重验，尚未称Toggle成功。

local-aux/PID45590首帧42.48秒；原1.5秒长按不再brk退出，后采样running/
finished=false、callbacks2/paint7/validFrames8、poison=false。无valueChanged，
不能称切换通过。ROI前两张相同、第三张开关区域改变，仅说明动态按压
画面，不是完整LiquidGlass。截图白底也无法判定背景模糊/折射。
Down命中ModernVisualElement而Up重新hitTest变UIView；UIKit同一touch
应保持初始view，候选仅Began命中/绑定，后续复用touch.view。下一包
retained-hit独立验收。运行时全测试247通过/1原有ignored，跨guest同名
端口隔离新增断言通过。磁盘15GiB，守8GiB，没有完整cache/新target。

retained-hit/PID47062真实短点击Down/Up目标相同，仍无valueChanged；随后
1.5秒长按在20:52:03.579收到原guest SwiftUI valueChanged/isOn=true。
截图after-long.jpeg开关本体绿色，状态指示区仍红（像素255,56,59），
不能把callback当SwiftUI完整刷新已通过，更不能称正常点击/Glass通过。
首次短点ingress间隔95ms，分发期间331ms，时序是否影响仍待诊断，
本轮未凭猜测新增延时或伪造timestamp。正常page源码已恢复；临时
native checkpoint/GR/wire日志撤回；保留错误时guest/native/signal栈边界。
clean-runtime冻结无临时trace小HSP，开始ContentB和同PID双Counter回归。
profile仅移除本轮临时Toggle生成行，未改其他模块/签名。未提交待回归。

clean-runtime无临时trace包ContentB/PID49756通过：38.16秒，hash
194bab7ffe1a76a5、有效frame与logical/host隔离。双Counter回归协调器
复用已有小包、HTTP服务330秒/观察150秒/显示与10次输入验证，finally
匹配PID才force-stop并终止fixture；不留下泄漏测试长跑。设备验证期间
只写文档/证据，未再修改部署的功能源码。最终Toggle脚本另存，待双App
验收结束后复装普通原始page HAP；未提前写最终通过。

clean-runtime双Counter/PID51134观察150.72秒，无guest终态；随后六张
连续显示截图、十次交叉点击全部通过。UIApplication单入口没有破坏
既有Counter输入，独立HTTP收据验证后台计时/网络和点击状态隔离。
测试终于finally匹配PID后force-stop，fixture SIGINT退出；没有留下
资源增长测试长跑。末次输入后PSS739715kB/GL331864kB，仍不能称内存
稳定。已有线性纹理增长未修，整体goal继续active，非全部目标验收。
最终普通Toggle页面复装/无探针包复验另存clean-runtime/final-toggle/。

最终普通page复装成功，clean-runtime/final-toggle/PID54933：两个不同
位置短点均0回调；两次长按收到true/false，sampleCount0。截图原生开关
确实绿/灰变化，但SwiftUI状态区始终红；完整Toggle未通过。用户指出
圆形thumb明显偏下、越出轨道；此前只核对回调/颜色漏检几何，这是本轮
验收遗漏，明确撤回任何外观正常含义。正在继续查坐标/纹理合成，不做
Switch专用硬编码offset来遮掩问题。首帧层树thumb UIImageView
bounds43x43/frame(-6,-3,43,43)，track/父51x31；需进一步检查实际CGImage
透明边界、contents配置和渲染结果，不能凭frame猜根因。CLI首次用不存在
ca_layer*通配路径在zsh失败，改rg --files定位native/graphics后读取。

已在main提交ca0e8f0，固定输入/协议/目录信号栈修正及其回归证据，明确
保留短点/SwiftUI刷新/错位/Glass未完成边界。继续本轮thumb几何诊断：
临时只读记录小CGImage层的frame/position/anchor/contentsRect/Center/
Scale/Gravity，并用Apple CGContextDrawImage导出原图像素到宿主files，
区分透明边距和合成位置。首版探针编译失败因临时Rect别名未定义，
改用现有hm::graphics::CGRect与头文件；未部署失败包。无新增target。

image-geometry/PID57376真实首帧。thumb CGImage43x43、contentsScale1、
gravity resize、position15.5,18.5、anchor0.5/0.5，contentsRect全图；
contentsCenter约(.499767,0,.000465,1)。Apple CGContextDrawImage导出
7396字节并通过hdc file recv -b取得（无CUA）；白色核心bbox(8,5)-(34,31)、
row centroid18，与43图像的中心存在阴影边界差异。不能直接把CG绘制输出
当原始provider行序：CGContext可能翻转，所以进一步导出provider以及
祖先isGeometryFlipped/contentsAreFlipped。尚未认定backend根因或修好。
HDC file recv -h不支持，失败保留；正确命令是file recv -b bundle
相对data/storage/el2/base/files路径；导出每图约7KiB，无大资源复制。

image-provider/PID59191首帧44.4秒。CGImage bpc8/bpp32/bpr192/
bitmapInfo1，原provider8256字节；实际43列白核心同样row18，排除仅
CGContext导出翻转造成的假象。图层及所有UIView祖先geometryFlipped0、
contentsAreFlipped1；不覆盖getter（Apple文档明确不应override），也不
改变view管理的geometryFlipped。官方文档：
https://developer.apple.com/documentation/quartzcore/calayer/contentsareflipped()
https://developer.apple.com/documentation/quartzcore/calayer/isgeometryflipped
当前CGImage白心原图18.5-3=15.5恰应位于track中；画面却偏下，方向处理
成为待证假设。现有Mac scene1参考还显式对CGImage层作Y反射，设备scene1
没有，不能把不同平台设置一句“same geometry”当所有UIKit图像方向证明。
下一诊断仅把小CGImage contentsCenter改全图，frame/position不改，用于
区分九宫格路径；是临时负对照，不是生产修复或验收。
磁盘13GiB（较15下降，根因未定）：hmruntime/build195MiB、诊断目录
822MiB、复用target deps1.3GiB/incremental0；仍守8GiB，不删stable链接。

image-full-center首帧通过但thumb仍偏下；将contentsCenter设全图没有
修正错位，撤回该诊断修改，九宫格伸缩不是当前已证根因。下一image-
reflect只在导出小CGImage上下反射像素行、设置等尺寸CGImage，保留
frame/position/contentsRect/contentsCenter全部原值；检验是否图像方向
造成可见偏移。此为一次性对照，不能当连续动画/所有图像兼容验收。

image-reflect首帧圆圈回到轨道中线，frame/position/contentsCenter均未改，
证明此处可见错位来自图像上下方向，不是任意坐标offset。候选把8-bit
UIImageView/CGImage、contentsAreFlipped=true在进入offscreen CARenderer
前反射像素行；保留几何/裁剪/cap参数。初始和连续帧共用，ObjC关联对象
持有该层已准备的图像，避免每帧重复翻转/复制，层销毁自动释放；原有
CABackingStore快照也标记，防止再次反射。HDR不进入此8-bit路径。

image-normalize/PID1571首帧仍错、计数0、明确Could not prepare日志。
查明GuestObjcRuntimeSymbol只查生成的有限符号表，没有associatedObject
两函数；改经guest dlsym真实导出解析，没有猜cache偏移。第一次编辑脚本
匹配两处CFGetTypeID而断言失败、文件未写；后续shell仍构建旧源码，但
该包未安装。修正匹配范围并set -e，6.456秒成功构建，独立目录image-
normalize-dlsym正在设备验证。不要把候选或一次性反射称动画已通过。

image-normalize-dlsym/PID3506首帧44.0秒，实际imageOrientationConversions2。
新增截图几何门槛tools/verify_toggle_thumb_geometry.py，track/white-radius/
thumb列由实际层树与原图给出，物理坐标作为CLI参数，不固定在工具内。
旧image-provider负例：偏下20.5px、白圆越轨，明确拒绝；新首帧白心974.5/
track中线974.75，误差-0.25px、直径误差0.5px、完全含于轨道，通过。
随后真实长按valueChanged=true、开关绿，修正后的圆圈仍居中；bitmap
准备次数5/有效frame8，没有逐帧反射回去。按住阶段原始截图显示本体
扩展，仍白底，不能由此称完整Glass已开启。接续同PID再验off与短点。

同PID3506后续长按off回调false，圆圈仍居中；两次短点仍不触发回调。
末validFrames15/准备8，未出现逐帧反转，running/finished=false。
几何off误差-0.25px、on+0.25px，均在轨道内。几何工具首版误把off
原图直径同时当作on的直径约束，on报告直径差7.5px但中线正确，false
原报告保留geometry-on.json。工具明确只验垂直对齐/包含，直径独立报告
而不将不同state的源图直径混验；geometry-on-vertical.json/geometry-
off.json通过。负例越轨/偏下仍必须被拒绝；不得称圆角/尺寸等全部匹配。
生产候选已撤回所有图像导出/临时属性修改，bitmap准备仅针对8-bit
UIImageView CGImage且contentsAreFlipped=true，真实ObjC关联标记防重复。
无控件专用偏移。开始同一小HSP ContentB/双Counter最终回归。

最终方向修复验收：同一HSP ContentB/PID7687约40.21秒通过原hash
194bab7ffe1a76a5；双Counter/PID9583观察150.49秒、六张连续显示与
十次交叉点击全通过，最后A/B clicks各5，后台timer/HTTP持续；image
准备各0，未对Counter无关层做转换。最后纹理96/91、PSS739340kB/
GL331872kB，旧资源增长仍未解决。finally停止测试宿主与330秒fixture。

复装普通Toggle HAP（同bundle/module/version1000041，无采样page），
最终PID13004约42.7秒首帧；真实两短点无回调、两长按true/false，
sampleCount0。初始/开/关三张截图的中线/包含门槛均通过：误差分别
-0.25/+0.25/-0.25px；原错位负例+20.5px仍拒绝。状态区仍红，完整
Toggle短点/SwiftUI刷新/Glass未通过，不能以几何PASS合并这些维度。
手机明确保留此PID的Toggle关闭态供用户看，不留Counter或HTTP长跑。

恢复入口：当前main的fix(graphics): align UIKit image rows提交（Git
中查实际hash），精确安装HSP/源码哈希见image-normalize-dlsym/manifest。
可直接复装其中runtime-1000041.hsp与toggle-request/toggle-1000041.hap，
force-stop fun.oboard.hamintosh后启动guest_swiftui_toggle_56353a56 /
Guest_2d2f4efdAbility；不要使用image-helper-candidate.cpp旧草稿或一次性
image-reflect对照作默认源码。重建只assembleHsp，不重打cache/建target。
最终同源提交映射另存accepted-main-commit.json。所有临时图像导出、
contentsCenter诊断和手工反射修改已从源码撤回；方向修正只准备8-bit
UIImageView CGImage，保留view管理的几何/翻转标志，关联标记由ObjC管理。

新增工具复验示例（本机此guest/此屏幕，参数来自层树和原图，不通用
硬编码）：python3 tools/verify_toggle_thumb_geometry.py --image <截图>
--track 892.5 920.5 178.5 108.5 --thumb-x 947 --radius 47.25 --output <JSON>。
开启态thumb列1017；工具仅判垂直中线/包含，直径独立显示，不代表真机
全像素/形状/Glass。失败原件、负例与本次正例三项结果见geometry-test-
summary.json。磁盘仍13GiB，保留8GiB，未删除stable缓存链接。

自动续接goal：上一轮归类为progress（两次main提交、设备回归和错位负例
已改变权威状态）。开始先读入口/当日末尾，main干净、磁盘13GiB、手机
实际PID13004仍在。继续普通App输入/状态刷新缺口，不缩小单宿主双guest
目标。原final-toggle记录两短点分别令callback0→2→4，故“Down/Up必在
同一callback被批量吃掉”的猜测不成立，未据此改队列。新toggle-timing/
只读记录前8个callback的touch/event timestamp、类型、触摸数、祖先
手势minimumPressDuration/delays/state，先取真实值再改；无人为延时、
强制改值或直接调用手势方法。只构建小HSP，保留8GiB空间线。

read-only/PID15870首帧45.2秒，三短点仍0改变、长按1次true。逐事件
日志给出新证据：短点Down/Up实际同callback1、3、7，长按5/6分开。
前面对“callback总数每次+2”作出的分开判断过强，第二次可以是空唤醒；
已纠正，不把计数当实际分发序列。touch/event timestamp相差约1ms，
event/type=0、touch/type=0、allTouches1。真实LongPress最低时长0.01秒，
Down处理330ms期间Up已入队；无RunLoop边界就发送Ended会取消待识别。
候选one-event只在正式scene source每callback派发1个队列事件，若队列
剩余则通过真实coalesced Mach端口重新唤醒，交回原RunLoop处理timer/
observer；legacy初始无source路径不改，不加延时/嵌套runloop/强制手势。
先检验这一项，尚未修改timer/scene readiness优先级。

one-event/PID17769首帧43秒；短点Down/Up已真实分成callback1/2、3/4，
间隔约0.6/0.4秒，仍无回调。短点之间timerReceives保持1；长按才增到3
并收到true，证明只拆回调不够。当前receive_ready固定scene→timer→
reply→local，真实到期timer或主队列普通消息可以被持续ready的前项饿死。

候选fair-ready为每个Mach接收端/port-set保存独立游标（每guest额外
256×4=1024字节），成功交付后轮换四类真实ready来源；只尝试原有
接收器，未到期timer不生成消息，copyout失败不推进游标或消费事件。
新名字分配重置游标，旧generation不能改新对象。各来源内部FIFO不改。
新增实际wire重放让scene持续重发、timer一直到期、普通消息持续排队；
旧固定优先级负例失败：实际投递scene0x403而期望已到期timer0x503，
不是仅检查实现变量。新调度通过同一重放、错误copyout保留、跨接收端/
名字复用隔离。全runtime248通过/1原有ignored。未改任何时钟或人为延时。
下一设备包仍带只读timing日志，先验证真实短点与SwiftUI显示结果。
另发现InspectWindow旧fixture图像兜底会给空UIImageView注入棋盘图，
该历史行为不等于真实guest能力；本轮先固定输入链单变量，后续必须
单独移除并验资源缺失语义，不能用它支撑普通App图像验收。

fair-ready/PID22382首帧45.1秒；真实短点left/right、长按、短点on四项
分别累计1/2/3/4次原guest valueChanged，值true/false/true/false。Native
switch正确交替绿/灰，圆圈仍对齐；首次短点Down→Up之间timerReceives
从1增2，不再被scene先吃Up取消。SwiftUI色块依然红，明确未修状态区。
此前总builds.json已被后续单case构建覆盖（只列swiftui.text），不能用
它推断原bdfa…Toggle精确源码；运行guest仍原hash/UUID，不重编替换。
当前源码各保存版InteractionFrame确为changed条件蓝/红，但此处仍需
区分真实guest源码/图层更新/生命周期，不能只凭回调称全SwiftUI通过。

还保留边界：touch/HID timestamp仍在分发时生成，排队可放大guest看到
的短点时长（首次约1.4秒）；本轮只证实真实短点能驱动开关，未验一般
长按阈值/输入延迟正确。后续需保留ingress单调时间并核验手势时序。
已撤回只读timing日志，构建clean-fair-ready正式候选；下步用无探针
小包复验原Toggle、ContentB与双Counter，完成后提交，不混写Glass/
SwiftUI状态色/资源稳定性。磁盘13GiB，仍未新建target或重打cache。

clean-fair-ready无探针HSP ContentB/PID25632通过：40.14秒，原hash
194bab7ffe1a76a5。双Counter当前PID27171在同宿主启动B后再回A，双方
timer/HTTP继续；观察与后续连续画面/交叉点击尚在跑，不提前记PASS。
本轮未把调度公平当精确跨port-set消息到达顺序证明，也未声称输入延迟
或所有长按阈值正确；剩余ingress时间、SwiftUI图层/生命周期、停止重开
回收仍在原目标内。仅已就绪事件轮换，无主机sleep/强制UIKit动作。

跨日续接已转single-host-multiguest-2026-11-19.md：无探针公平调度包
双Counter/PID27171全部显示/后台timer/HTTP/十次输入通过，最终各click5，
PSS738866kB/GL331941kB；清理后普通Toggle/PID30401首帧41.6秒，
短点callback累计1/2、两长按累计3/4且true/false交替。新工具4次短点
回调与原生绿/灰通过；加帧门槛首次失败因漏采Continuous frame，原件
保留，补标签后19日同PID双guest环境复验2次通过。不是因超时重启。
资源增长/色块红/Glass/动态clip/帧率均不因输入PASS而变成通过。
