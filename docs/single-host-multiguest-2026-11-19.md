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
