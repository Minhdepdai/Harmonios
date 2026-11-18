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
无图像，不作为原生参考证据，源码保留probes/ButtonAppearance。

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
