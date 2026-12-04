# 2026-11-29 NavigationStack 交互延迟实验

用户要求降低原始 `org.harmonios.navigationstack.path` 首次推进和返回的
等待。设备为 `10.0.0.140:37269`，原始 guest UUID 为
`1d9e9b01c04d3e6385be60c248a85a96`。本轮从 11 月 28 日晚开始，证据
统一留在 `artifacts/navigation-latency-20261128/`。上轮保留包与恢复流程见
[NavigationStack 真机实验](navigation-push-2026-11-28.md)。

## 分段基线和 TLS 对照

`phase-timing.json` 从同 PID 的旧交互日志提取了输入、布局和呈现时间。
UIKit 输入派发日志至 post-tap layout 完成，首次推进为 9.192 秒，
左上角返回为 3.529 秒，重复推进为 6.701 秒。布局结束到第一帧日志
分别为 319、205、229 ms。这两段使用 hilog 时间，松手到首个有效提交帧
使用设备单调时钟。截图与 OCR 另计。

恢复导航输入的一秒 TLS 快路后，`bounded-interaction/` 首跳 4.726 秒，
详情正文、操作和左上角返回均可见。返回在布局后约 95 ms 请求
`FramebufferFetch` 并终止。单次冷启动从 guest start request 至首帧
10.489 秒。相同设置的图形审计包首跳 4.656 秒，返回复现同一错误。

首次调用冷启动工具误用了 `--bundle`，脚本要求 bundle 作为位置参数。
将诊断标志发送到相对文件名也被拒绝。用
`hdc file send -b fun.oboard.hamintosh <本地文件> data/storage/el2/base/files/harmonios-fast-sigtrap`
发送，再从系统实际沙箱路径读回，重启宿主才能生效。

## 转场图形

`fetch-audit-interaction/` 同 PID 重放系统返回失败的 shader，
`fetch-audit-continuous-interaction/` 同 PID 重放连续快路下首次推进
失败的 shader。两者 60 项函数常量与原始 AIR 均一致。该 shader 在多个
位置读取附件颜色，已有只允许最终 `mix` 读取的降级脚本明确拒绝它。
用本轮的 `prepare_navigation_snapshot.py` 将已专门化的单颜色附件读取
改成按片元坐标取附件副本，其余颜色运算保留在原 IR。

`snapshot-interaction/` 在旧实验宏把附件上限报告为 1 时，首次推进显示
完整内容，松手到首帧 2.354 秒，提交间隔中位 42.99 ms。返回出了首帧
和首页截图，随后因另一 shader 变体失败而退出。单次冷启动 10.799 秒。
恢复设备能力上报的单变体包在首次推进也复现同一变体差异。两种变体的
`fc_image_function0` 分别为 `0x19` 和 `0x06`，在第二组的真机失败日志
中重放了后者。

DevEco 增量构建缓存 CMake 配置。仅更换 `HM_CA_SNAPSHOT_CANDIDATE` 环境
变量生成的 `dual-snapshot-build/` 仍引用旧头文件，不能用来评估双变体。
改动 CMake 后重新生成，再从 `build.ninja` 核实实际引用的头文件。

## 三层推进与双变体复验

正确配置后的 `dual-flush-build/` 同时编入 primary、secondary 两种附件副本
shader，HSP SHA-256 为
`525366712183a1b5cbabacdfc07178e5b2463bf7b3730401ee8e3e661e930649`。
`dual-flush-three-retry/` 的 `Push 3 Pages` 正文和操作完整，但返回箭头
不可见。手工点击原箭头坐标可以进入 Detail 2，随后正文、操作和返回均消失。
日志确认 secondary 已匹配并绑定目标副本，没有 `FramebufferFetch` 错误。
`dual-flush-display-three/` 强制 `displayIfNeeded` 结果相同，已恢复跳过。

`dual-flush-continuous-three/` 使用 `1:continuous`、全量 pending group
发布、逐帧事务提交，并禁止 countdown 提前收敛。三层推进仍缺返回箭头，
自动验收在第一步失败。松手至首个提交帧 1681.87 ms，后续相邻帧间隔中位
27.78 ms。该组证明连续刷新没有修复元素消失，不能作为导航通过。

早先未启用双变体的 `model-tree-three/` 等实验在三层推进时能显示完整
Detail 3 和 `< Detail 2`，但返回 Detail 2 后同样只剩标题。这些构建都取消
了 post-input 根视图 `setNeedsDisplay`。下一轮以双变体包只取消该调用，
并启用临时模型树采样，区分 UIKit 图层移除与 CARenderer 保留旧树。
临时 `harmonios-model-tree-audit=2` 仅用于诊断，交付前移除审计源码。

双变体两次冷启动从 guest start request 至首帧分别为 10.436 和 10.432 秒，
尚无启动提速收益。交互功能未完整通过前，不将单次帧间隔或首帧改善写成
性能修复完成。

## 离屏目标副本

复查 `CommandBufferRenderEncoder` 发现 `hm_metal_objc_texture_clone` 只 retain
同一纹理。`probe_bind_target_copy` 因而仍让快照 shader 读取当前写入目标。
先直接在 encoder 打开后以 `hm_metal_objc_texture_snapshot` 创建独立 blit
副本，构建 `real-target-snapshot-build/`（HSP SHA-256
`0a262446525feff9bd4e250fc658763efaae70b36af032c40e71b4583e0a9495`）。
该包可启动且 shader 能绑定副本，但 `real-target-snapshot-three/` 的
`Push 3 Pages` 只出现一次目标副本绑定，页面返回按钮和正文仍未通过，
帧间隔中位为 34.43 ms。不能把独立纹理创建成功视为正确转场。

下一候选把 blit 移到打开 render pass 之前，保持原 command buffer 的编码
顺序。继续以三层推进、逐层返回与操作齐全为准。同步 blit 仅作功能对照，
通过后还需改成有顺序约束且减少等待的提交方式。

## 布局、转场和实验标志复核

`pre-pass-snapshot-three/` 已验证上述 pass 前 blit，推进后仍退出，不能保留
为修复。`layout-real-snapshot-three/` 再次组合输入后布局时首帧 1791.77 ms，
亦未通过。两轮源码已撤回真实 blit，继续使用原有转场 shader 路径。

`layout-only-verified-three/` 在 Detail 3 的首个 post-input 图层采样中，
`_UIButtonBarStackView` 位于 `x=347.5`、宽 8，presentation opacity 0.481。
此时页面正文仍存在，返回箭头未出现。仅恢复根视图 `setNeedsLayout` 不够，
下一候选也对 child view controller 的布局和导航事务做同步更新，并在
post-input 时重绑根图层。采样必须覆盖到后续返回，单帧停滞不能证明
整个动画没有推进。

设备的 `harmonios-countdown=12` 和 TLS scope `1:continuous` 会产生空闲
持续帧。该组帧间隔不能作为最终帧率。`harmonios-skip-display` 默认读取失败
已改为执行 `displayIfNeeded`，输入后的布局和首次 post-input 转场使用整帧
更新。`navigation-full-refresh-build/` 是这些变化的真机候选，尚未验收。

## 三层返回与完成态内容复核

`ordered-clean-three/` 使用低日志包，三层推进仍完整，松手到首帧 1666.78 ms。
第一次返回后宿主未退出，但 Detail 2 仅剩标题，OCR 最终回到桌面。
`return-tree-three/` 的模型树证明返回后的 Detail 2 hosting view 已接入，
旧的四个 CGDrawingLayer 已被 UIKit 移除；导航按钮 stack 在动画中及结束后
仍为 `x=347.5`，不是仅有 GPU 旧帧。`0x18` shader 的重放只读取普通纹理，
无附件读取，因此未加入附件副本变体表。另重放的无纹理变体只返回顶点
颜色，不能单凭其存在断言页面被清空。

诊断改为明确设备文件 `harmonios-navigation-audit` 和
`harmonios-model-tree-audit` 开启，仅采样固定几个布局阶段。下一候选补齐
导航控制器容器布局，并在返回后的可见 hosting view 上执行 display，促使
SwiftUI 重建文本层。该候选尚未验收，不能写成修复完成。

`navigation-content-refresh-three/` 复验失败。Detail 3 完整，松手到首帧
1878.28 ms；返回后 Detail 2 仍缺正文、操作和返回按钮。完成态
`setNeedsDisplay/displayIfNeeded` 没有重新生成四个 CGDrawingLayer，因此
撤回这条修复方向。日志还显示可见 HostingView 在返回时更换，后续诊断
记录实际 UIView 父子链和该对象支持的更新入口，避免继续只刷新旧控制器。

`view-tree-audit-three/` 找到更具体的失效状态：转场完成后，Detail 2
HostingView 的父视图和祖先均已在窗口内，但它自己的 `window=nil`，正文
CGDrawingLayer 为 0。`window-lifecycle-build/` 在该状态补发标准
`willMoveToWindow:/didMoveToWindow`。验收工具新增第十一个 hilog tag 后
触发 `Max tag count is 10`，首轮没有取得交互结论，已改为单独的 tag 查询
后重测；这不是功能通过证据。

## 06:50 三层返回的正文初始化排查

撤回选中页完成态 display、window 生命周期补发、根视图重设、
`_updateWithFrameSpecifier:`、按 hosting layer 缓存 drawing layer 和未验证的
`setView:` 重绑。一次三层推进时 Detail 1/2 没有实际显示，窗口树里不存在
可缓存的旧正文，不能继续按“旧图层被移除”处理。

`normal-display-three/` 恢复输入后的 `setNeedsDisplay` 后，三层推进退回桌面，
首帧仍 1686.16ms，因此该候选已撤回。`hosting-layout-three/` 将导航递归布局
缩至 12 帧，并在空 hosting view 上调用 `loadViewIfNeeded/updateViewConstraints`，
三层推进和返回箭头出现，松手到首帧 6050.42ms；返回 Detail 2 仍只有标题。
该组先将 TLS 改为 `1:input`，不能把这一 6 秒结果当作完成性能。

`appearance-layout-three/` 只对选中空页面补 `viewWillAppear/viewDidAppear`，
Detail 2 依旧 0 子层，已撤回。`hosting-methods-three/` 尝试枚举空页面的
update/render 方法，未输出方法日志，因此没有 ABI 结论，也没有调用
SwiftUI 的 `updateRootView` 实现。

前一轮 frame-specifier 按 `CGRect` 调用失败是确定的 ABI 错误。从挂载的完整
`/Volumes/Rave24A437.D28SystemCryptex` 重新提取 UIKitCore 后，
`UIViewController _updateWithFrameSpecifier:completion:` 的 x2 是对象，
用于 `_BLSFrameSpecifierModel`，不是 CGRect。`artifacts/navigation-deepfix-20261128/ipsw-cache`
只有主文件和奇数/偶数基础分片，缺少更多代码分片，提取的 UIKitCore/SwiftUI
目标地址均为零，不能用该目录做代码反汇编。完整工具输入应为
`/Volumes/Rave24A437.D28SystemCryptex/System/Library/Caches/com.apple.dyld/dyld_shared_cache_arm64e`，
同目录有 `.01` 至 `.77` 分片与 `.symbols`。有效输出在
`artifacts/navigation-latency-20261128/uikit-full/`。

正在验证 `empty-host-window-build/`。它只对空 hosting view 传入真实
`UIWindow` 执行标准 `willMoveToWindow:/didMoveToWindow`，仍未取得通过证据。
验收统一用 `1:input`，移除 continuous 空闲帧。恢复稳定包时用
`ordered-clean-three/` 对应源码构建或最后的已验证构建，并清除本轮诊断标志。

`empty-host-window-three/` 对空 hosting view 补真实 window 回调后，Detail 3
完整但返回回到 Home，未通过。`empty-host-delegate-three/` 再补 controller
`viewDidLoad` 后，返回 Detail 2 仍只有标题，空 hosting view 全程 0 子层。
这两条路径已撤回。hosting view 的普通 `delegate` 在正常 Detail 3 与失效
Detail 2 都返回 nil，不能用于判断内部 SwiftUI delegate 是否绑定。

`scheduled-tls-three/` 将 `1:input` 的快速 TLS 保留到帧调度过渡周期，
不再固定一秒截止。该组消除了只有三四个过渡帧的现象，但三层返回
仍未通过，尚不能将调度改动作为完整修复。保留原始 result.json 供后续
比较帧数与延迟。

## 复用页面的根内容更新

`restored-ordered-full/` 的首跳和系统返回分别通过，但第二次 Push Detail 1
只剩导航标题和 Pop to Root。首跳为 4883.83ms，返回为 476.47ms，不能
以首跳通过代替完整导航验收。

`no-layout-flush-full/` 仅删除导航布局结束处的额外 `CATransaction flush`，
保留渲染阶段的提交。第二次 Push Detail 1 已出现 Push Next、Pop 和
Pop to Root，但仍缺 Detail Page 1 正文标题，因此验收仍失败。首跳
4957.61ms，返回 429.59ms，尚无可保留的延迟收益。额外 flush 的移除说明
提交时序会改变复用内容，继续保留该候选并检查 SwiftUI 根内容更新。

从完整 dyld cache 的有效 SwiftUI 文件确认
`NavigationStackHostingController.replaceRootViewWhenSafe(view:transaction:)`
在复用时替换根值或 `_UIHostingView` 的更新入口。下一候选在导航控制器
子树调用公开的 `setNeedsUpdate`，驱动 SwiftUI 视图图更新，不再重复尝试
只重绘 UIKit backing store 的路径。固定递归布局先由 32 帧降为 8 帧，
功能通过后按实际完成态收敛并重新测帧率。

`root-update-full/` 在每帧调用 `setNeedsUpdate`，第二次推进仍缺
Detail Page 1，且产生大量低速重复更新。`pre-layout-update-full/` 改为只在
输入后前置失效，结果退回只剩标题和 Pop to Root，首跳仍为 4059.03ms。
两组均未通过，前置递归失效已撤回。刷新阶段进入嵌套 UIKit 更新循环的
时间证据不能单独证明 `setNeedsUpdate` 是正确修复入口，后续须直接观测
根值更新调用。
