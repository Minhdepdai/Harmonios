# 2026-11-28 NavigationStack 真机实验

在 `10.0.0.140:37269` 继续验证原始
`org.harmonios.navigationstack.path`。截图、日志、包的 SHA-256 和构建时源码
快照统一保存到 `artifacts/navigation-push-fix-20261128/`。

## 设备与首跳

接手时设备运行的实验包仍在触摸前执行导航栏预热。PID 54461 先出首帧，
随后在 `UINavigationBar setItems:animated:` 调用链中进入 `__abort`，
因此这一轮只能记录启动后退出。恢复时用 HDC 安装记录中的
`navigation-wrapper-responder-20261128/runtime-1000041.hsp`，安装前校验
SHA-256 为 `87da8042bd17ac37451e627209621bc13335b743788795cec9f484e01a067ef2`。
尝试在设备 shell 中重命名旧诊断标志因沙箱权限失败。保留原标志，后续包
不包含读取这些导航探针标志的代码。证据为 `baseline-cold/`、
`baseline-restore.log`、`symbolized-faults.txt` 和 `clean-cold/`。

恢复包出首帧需要 10.543 秒。真实点击送达 SwiftUI hosting view，首次详情
与 `< Home` 最终可见。`clean-live/` 保留点击后的连续截图与源事件时间戳。
普通运行时的 `mach-abi-interaction/` 也验证了首页到 Detail 1，以及点左上角
返回首页。松手到新提交帧分别是 9.861 秒、4.099 秒。返回后再点同一按钮，
日志记录 UIKit 把触摸交到 `UIViewControllerWrapperView`，画面停在首页。

`task_name_for_pid` 的 cache stub 使用 `-44`。XNU 的 trap table 将
`task_dyld_process_info_notify_get_trap` 定义在 `-13`。按这两个调用的 ABI
分离本进程 task name 查询和空 dyld 通知列表，单测覆盖 PID 匹配、失败写回、
send right 引用和 dyld 列表容量。

在 wrapper 命中后绑定实际可交互的 `NavigationStackHostingController`
hosting view，复用它的 UIKit 手势识别器。`flat-routing-input/` 中返回后
再次点击已显示 Detail 1 的导航标题、返回按钮和三项操作，页面正文
`Detail Page 1` 仍缺失。此结果只验证重复触摸到达和部分画面变化。

## 加速与图形负例

同包把 `harmonios-fast-sigtrap` 设置为 `1:continuous` 后，触摸与布局
提前，但转场时 `fixed_frag_lph_cpf` 请求 `FramebufferFetch`。设备缺少
Vulkan 有序颜色附件访问和像素互锁，QuartzCore 从 `create_pipeline_state`
进入 `_abort`，guest 以 `dyld-returned-unexpectedly` 结束。回溯进一步定位
到 `ClippedArray::next_rect` 和 `render_contents_background`。
证据为 `mach-abi-continuous-fault/`、`continuous-render-stack.txt`。

| 候选 | 真机结果 | 证据目录 |
| --- | --- | --- |
| 对兼容外观逐层清除滤镜 | 同一 fetch 管线失败 | `flat-routing-continuous/` |
| 隐藏导航遮罩、暗部和边缘阴影 | 同一管线失败 | `decoration-continuous/` |
| 关闭导航容器和 hosting view 裁剪并提交 | 同一管线失败 | `clip-continuous/` |
| 仅在 UIKit 转场期间用 Core Graphics 绘制 | 详情正文可见，左上角按钮不出像素。点击原按钮位置仍能回到首页 | `cg-transition-interaction/`、`cg-hidden-back-after.jpeg` |
| 按真实祖先链补 UIView `window` 读取 | 仍缺返回按钮像素 | `window-ancestry-interaction/` |
| 跳过空 backing store 快照 | 初版按错误字节读取 alpha，首页黑字倒置。修正为判断预乘位图全零后首页恢复，转场结束仍缺返回按钮像素 | `preserve-backing-interaction/`、`preserve-bitmap-interaction/` |
| 在普通输入模式额外显示 dirty `CGDrawingLayer` | 首次推进及返回通过，重复推进缺正文和部分操作 | `display-dirty-interaction/` |
| 对导航输入额外提交 CATransaction | 首次推进及返回通过，重复推进仍只显示导航栏与 `Pop to Root` | `nav-commit-interaction/` |

清除外观、隐藏装饰、修改裁剪、Core Graphics 转场、窗口 getter、空位图
及额外 display 和事务提交候选均已从源码撤回。不要将任何一个候选的首帧、
内部控制器变化或单张详情截图计为导航验收。

## 基准与恢复

`tools/benchmark_navigation_interaction.py` 从最新真机截图定位按钮，逐步
核对页面正文与系统返回标签。帧事件同时读取 `HarmoniosScene` 的连续呈现，
以设备松手时间和同设备呈现时间计算延迟。仅使用序号相邻的已呈现帧统计
间隔。`wallToContent` 包含截图和 OCR 耗时，单独保留。

以 `tools/build_runtime_candidate.py --output <新目录>` 冻结 HSP，
force-stop 旧宿主后 `hdc install -r <HSP>`。诊断加速放在明确的配置文件
中，用 `hdc file send -b fun.oboard.hamintosh` 写共享应用沙箱。测试完恢复
`1:input`，再从新进程运行原始应用。调试采集要求 PID、原始 guest UUID 与
同一可见会话一致。

## 保留版真机结果

设备安装 `final-build/runtime-1000041.hsp`，SHA-256
`90dce6f4d6e4ae9f227fe865cc4b8a33181b665bedcb73ec29da3f763dbf51c2`。
保留 UIKit 容器命中修正、Mach trap ABI、基准修正，以及 TLS 快路在首帧前
和无激活期限时跳过时钟查询的改动。

`final-interaction/` 的 PID 13369 通过首次 `Push Detail 1` 和左上角
`< Home` 返回。再次点击的 responder 为 SwiftUI hosting view，
截图显示 `< Home`、`Detail 1` 和 `Pop to Root`，缺失详情正文、
`Push Next` 及 `Pop`，完整验收在第三步停止。

| 步骤 | 松手到首个提交帧 | 相邻提交帧间隔中位数 |
| --- | ---: | ---: |
| 首次推进 | 10.130 秒 | 112.00 ms（15 个间隔） |
| 亮出返回按钮后返回首页 | 4.055 秒 | 101.38 ms（7 个间隔） |
| 重复推进（画面缺失） | 8.639 秒 | 100.51 ms（18 个间隔） |

同一最终包三次有效冷启动分别为 10.462、10.520、10.593 秒，中位
10.520 秒，干净对照单次为 10.543 秒。当前差值不足以证明冷启动提速。
`final-cold-recheck/trial-02/` 的 force-stop 回执成功，但宿主 PID 在
等待期间重新出现。该次不计入冷启动数据。单独重试 `final-cold-retry/`
成功，设备停在这次运行的 NavigationStack 首页。

上述帧间隔代表设备提交节奏，流畅动画和重复推进尚未通过。独立 Toggle
回归 `final-toggle/` 前台 2 次、恢复前台 2 次均通过。123 个呈现间隔中位
36.81 ms（27.17 FPS），松手到首帧中位 172.38 ms。

`runtime-tests.log` 为 Rust 317 passed、4 ignored。`converter-tests.log`
为 73 个单测和 10 个集成测试通过。基准脚本通过 Python 编译检查，并对
旧截图中的正常及 OCR 误识别的返回箭头验证了真实坐标。
