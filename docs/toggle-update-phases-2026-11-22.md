# 2026-11-22：Toggle 更新阶段与同包设备对照

原 guest、Apple cache、已安装 HAP 和 Metal 后端保持不变，只替换签名
`hmruntime@default` HSP。证据路径均相对于
`artifacts/navigation-20261122/fbs-mode-reverse/`。本轮延续原版 SwiftUI
Toggle 两次冷启各十次的验收，动画须保持开启，还需过渡圆角、居中滑块、
原生长按玻璃及同包 Navigation、双 App 的设备证据。

`native-tick-probe/` 的 HSP SHA-256 为
`795983507d44ac03ae6d6d46da2d906266d826a061946ed4f6ec99b8ec00d6a2`。
PID 1538 的 `clock.log` 表明回调后模型时间与 tick 都在推进，deadline
和 presentation 相邻约 16.67 ms。速度采样继续，呈现停在第 4 帧。
这推翻了当前配置下 tick 全零的旧假设，没有证明动画完成或已提交。

`native-before-sources/` 的 HSP SHA-256 为
`8bff5f974dfe24d0b6d9b7629c26e8b476e1b8f5a23fbb3bdda2f4b2fe0545f0`。
PID 4369、root TID 4660 首帧通过。隔离短点后，新增的 `BeforeSources`
触发一次，最终第 5 帧的单调时钟为 `584450323247990 ns`；
`valueChanged(true)` sequence 12 为 `584450723872677 ns`，前者早
400.6 ms（hilog 记录时刻差约 427 ms）。队列归零，scene posted/consumed
均为 3，12 秒内没有更晚的真实帧，SwiftUI 状态条 100% 红。回调后
继续取到 velocity sample，`tap-order.log` 可核对原始顺序。不要用 frame
5 或再次点十次宣称通过。直接证据是 `tap/result.json` 与超时截图。

同一 PID 的 2 秒 `hiperf` 主线程采样有 634 样本、无丢样，`profile-dump.log`
按实测 cache 基址 `0x60584e8000` 和 preferred base `0x180000000` 换算：
605 个样本含 UIKit `__UIUpdateSequenceRunNext`，630 个含 UpdateCycle
`DriverCore::continueProcessing`，也有 CoreFoundation Source0。`profile-report.log`
的 `.plt` 仍是打包 ELF 的标签，不能当成 PLT 错误。第一次 `hiperf report`
的 `-s pid,tid,dso,func` 选项不受支持；重新采样后用默认 report 与 dump。

同包 PID 5276 的 Navigation 首帧通过，点 `(575,975)` 后，`navigationArrived`
sequence 11 到 frame 4 相隔约 1.06 秒，随后有 frame 5/6；`nav-push/`
的屏幕截图有蓝色状态条及绿色 `Detail reached`。日志是 `nav-push-order.log`。
此处验证的是 push 和详情呈现，未验证返回。对照说明该 HSP 仍能完成至少一种
SwiftUI 点击回调到新画面的链路。

同签名包还完成双 Counter，沿用已安装 HAP。宿主 PID 7291 同时保有
guest 1000/1001，观察 145.9 秒均未退出。B 出帧并收到 HTTP 后，留在前台
约 33.95 秒才切回 A；该窗口内 A 的 HTTP 计数 120→188，B 2→65。切回
A 后 B 仍有独立回执。六张截图的识别计数 A 109/113/118、B 68/72/77，
随后同 PID 十次交叉点击通过，两边各五次。末尾独立回执 A/B 为 415/283 条，
计时 179/125。原始证据在 `dual/observation.json`、`dual-http.jsonl`、
`dual-display/result.json` 和 `dual-input/result.json`。测试工具结束后关闭
临时 HTTP 服务，保留证据，再切换到下一份签名 HSP。

新候选 `native-update-phases/` HSP SHA-256 为
`31868490a3f3170d7b768e4635a7ba9c6a6daa75fab49966a9c4e39adf162ecf`。
在既有首帧后的观察点注册 `UIUpdateLink`，只记录 UIKit 的事务提交前
（phase 0）、提交后（phase 1）、更新结束（phase 2），且不请求持续更新。
首版 PID 11415 出帧，但未注册探针。`GuestObjcRuntimeSymbol` 只查生成的
符号表，未收录 `objc_disposeClassPair` 或 `objc_setAssociatedObject`。切换
到 guest `dlsym` 后，`native-update-phases-dlsym/` HSP
`565799498c5c443b520328d54d0a7716afd3061a3d811c6daeabc1da50686e10`
在 PID 13404、TID 13746 注册了三个阶段，`continuous=0`。操作前三个
阶段均有样本。短点 `valueChanged(true)` 后，三个阶段均继续，至少到
128 次；宿主却仍停在第 5 帧，状态条全红。证据在 `tap-order.log` 与
`tap/result.json`。说明 UIKit 的提交阶段和完整更新确实继续；阶段回调不能
证明对应图层已改变，仍须在该边界检查真实快照。

`native-post-update-sample/` 冻结 HSP SHA-256
`eb83dcf155ffd31a4c07ed40ab756e1b973682768a83e40d562e80ee98adf296`。
隔离输入释放后在第十个 `afterUpdateComplete` 只绘制一张调试快照，
用于区分宿主错过呈现与客体层内容没更新。保留原动画。使用一次冷启最多
十次切换，验证器在首个失败处停止。

PID 15539 的第 6 帧确实在 `valueChanged(true)` 后约 957 ms 呈现，
截图状态条仍红。截图上已有尖角绿轨道，白色滑块仍在左侧；原
`--track 865 956 95 32` 采样区被滑块盖住，误报没有绿像素。用相同
阈值检查 `830 910 250 140`，初始截图无绿像素，短点后 12,494 个，
边界为 (850,924) 至 (1070,1021)。扩大采样区只能证明变绿，圆角和
滑块位置还要独立验收。日志收尾命令在 zsh 误用了只读变量 `status`，
随后从相同 PID 补取 `tap-order.log`；以后用 `verdict_rc`。

`native-post-update-layout/` SHA-256
`ec599e42ed1659d31f48907938f439aa0aaef6861c87217a4f38c0d3753fdbb7`
保留点击布局标记到 `afterUpdateComplete`。PID 17218 冷启、短点后，
`Post-tap layout` 触发，随后的第 5 帧显示 SwiftUI 状态条全蓝。轨道仍
是尖角矩形，滑块仍留在左侧。验收未通过：`canvasDraw` sequence 12
的 `callbacks=1`，但原始 hilog 缺 sequence 11 的 `valueChanged` 行，
所以不能证明完整回调记录和帧的先后顺序。证据见 `tap/result.json`、
`tap/tap-1-timeout.jpeg`、`tap-order.log` 和 `guest-callback-unfiltered.log`。
该 HSP 仍安装，保留 PID 17218。Navigation 和双 Counter 的通过只归属
`native-before-sources`，不能归到这个包。尚未执行两轮十次、过渡验收
或长按玻璃。

续查两条已经能区分的问题：一是 guest 结构化 console 镜像目前只检查
每次写入是否从 `[HarmoniosProbe]` 开始，需核实 sequence 11 的原始字节
切分后再修日志；二是在更新结束取 Toggle track/thumb 的 model 与
presentation layer 几何、mask，并与同一帧像素比较，定位圆角裁剪和滑块
偏移出现于客体生成还是 CARenderer/Metal 回读。第十轮的一次全屏快照只是
定位手段，不能作为流畅过渡实现。

续接用 `tools/build_runtime_candidate.py --output <新目录>` 冻结包及源清单，
HDC 明确结束旧宿主，仅安装冻结 HSP，再执行 `harmonios run <guest> --fast`
与 `harmonios debug <guest> collect`。Toggle 的坐标和案例 UUID 见
`toggle-candidate-2026-11-22.md` 的复现命令；必须重新读 PID，并用新输出目录。
设备操作均用 CLI。工作区为 main，已有暂存和未暂存实验均保留。可用空间
约 76 GiB，复用 Cargo target 和已有共享 cache，不重建大产物。Rust
`render_server_delivers_host_display_info` 定向回归通过，`git diff --check` 通过。
