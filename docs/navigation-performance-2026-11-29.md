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
