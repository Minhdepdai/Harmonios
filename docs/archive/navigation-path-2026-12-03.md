# 2026-12-03 NavigationStackPath 真机复验

输入是原始 `org.harmonios.navigationstack.path`，Mach-O UUID
`1d9e9b01c04d3e6385be60c248a85a96`。在同一台 MRT-AL10 上用 HDC
安装小型 runtime HSP。证据位于 `artifacts/navigation-path-20261203.ZbI0ls/`。

## 首页白屏

当前包在复用宿主和独立冷开均显示白屏。报告称有效帧，截图只有系统栏。
11 月 28 日冻结的 HSP 在同机同 IPA 显示了完整首页和首次详情。
单独关闭异步 GPU 呈现、修正 shader 变体匹配、关闭直读客体缓冲区，
这些对照均仍白屏。保留原来的文件读配置。

恢复首次 snapshot 之前的根视图 `layoutIfNeeded` 与 CA 事务提交后，
`first-layout-interaction/` 验证首页、首跳和系统返回可见。首跳和
返回松手后首次提交分别约 1.481 秒和 0.553 秒。第三步再进详情时，
返回键和操作仍显示，`Detail Page 1` 正文标题消失。

同包另一进程点 `Push 3 Pages` 可完整显示 Detail 3。点击 `< Detail 2`
后在验收窗口内未显示正确的 Detail 2，证据为 `first-layout-three/`。
只布局当前 view 的候选在重复推进时缺失更多控件（只剩 Pop to Root），
故已精确撤回该候选。`visible-interaction/` 保留失败截图。

## 验收脚本

修正 Detail 3 点 Pop 后的期望应为 Detail 2。分别覆盖首页直接进入
Detail 2、一次推进三页以及逐层返回。正确页面必须同时显示详情正文、
返回键和三个操作。取当前 UUID、可见会话和本次触摸松手后的新帧，
相邻帧的间隔才进入帧率统计。首页错误也写出结果及截图。

## SwiftUI 事务对照

单独签名的 QA IPA 在 NavigationStack 上设置 `Transaction.disablesAnimations`
和空动画，使用独立 bundle ID，原始 IPA 保持不变。首跳和系统返回通过，
重复推进时只剩导航栏，仍无法验收。设备亦命中 tertiary 转场 shader，
因此这组不能证明 UIKit 转场动画被完整禁用。证据见
`no-animation-interaction/`，源码和 IPA 在 `no-animation-probe/`。

## GPU 路径对照

初次以 `harmonios-async-gpu=0` 测试时，首跳没有新的已提交帧。
同步 fence 路径执行了绘制却没有返回调用方需要的纹理，验收只能观察到
停留的首页。补齐同步路径持有快照纹理并交给 presenter 后，同设置下
首次推进和返回恢复，重复推进依然缺内容。由此确认只切换呈现方式无法
解决此复现。原帧管线默认模式已恢复。

相关目录为 `sync-transition-interaction/`、`sync-output-interaction/`。
同步对照使用了有界图层诊断。第三次触摸后的抽样仍记录旧首页的五个绘制
图层。该记录只覆盖 transition 头几帧，不能据此认定最终详情未创建。
正式包撤回了这次额外图层诊断。

## 正式包

保留了首次渲染前的布局提交、shader 各变体独立匹配、跨编译单元一致的
Metal facade 状态，以及同步 fence 路径的快照所有权修正。正式包
`final-build/runtime-1000041.hsp` 的 SHA-256 是
`a0128314ec39ce5f6101cf4cc46346a6e253e13a6497f84ce0ff6c53419c70af`。
原始 guest IPA 未修改。独立 QA guest 已卸载并保留其数据。

- 首次推进到 Detail 1，按 Home 后重新打开，详情正文和按钮恢复。
  前后宿主 PID 27652、guest handle 1000 一致，guest 状态为 running。
  截图和状态见 `foreground-return.jpeg`、`foreground-before-state.json`
  和 `foreground-after-state.json`。
- 单独冷启，从首页直接推进 Detail 2，再按正文 Pop 返回首页，
  两步均通过。见 `final-direct-interaction/result.json`。
- 正式包全流程重跑在第三步停止。首次推进和系统返回通过，重复推进时
  详情正文标题未显示。见 `final-full-interaction/result.json`。
  独立三页测试的逐层返回仍未通过，因此完整验收未完成。
