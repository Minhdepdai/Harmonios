# 2026-11-22：TSD 签名候选的同包复验

在主工作区 `main` 上继续验证上一轮 `tsd-source-aligned` 候选。
保留另一位 Agent 的双 OOL DisplayInfo 回复、出帧恢复与 TSD 热路径实验；
本轮未重建运行时、未重新安装 guest，也未改写 Apple 框架对象或时钟字段。
设备为 `10.0.0.140:37269`。复用的 runtime HSP 位于 `artifacts/`
下的 `navigation-20261122/fbs-mode-reverse/tsd-source-aligned/`，文件名
`hmruntime-default-signed.hsp`，本机 SHA-256 为
`135040b8df29e955a66c4dae1bce9735e4a75f2196a97512aba94e70963a16ea`。
该哈希标识本机冻结输入，设备端未读回 HSP 字节。

以下证据目录均相对于 `artifacts/navigation-20261122/fbs-mode-reverse/`。

## Toggle

PID 16128 为上一轮冷启现场。确认它仍是前台全屏宿主，按当前 1272×2860
截图校准后，只在原始 Toggle 的物理坐标 `(1015,973)` 短点一次。原生
`valueChanged(true)` sequence 11 到达；scene event 已发布/消费 3/3，
触摸积压为 0。最后一帧 sequence 4 比回调早约 4.275s，之后 12s 无新呈现帧。
超时快照时 renderer 的 busy/poisoned 都是 false，scenePaints=3。
状态条在初始、超时截图采样均为 100% 红，轨道两次均没有绿色；
因此不把回调或 frame 3/4 算作状态更新。证据见
`tsd-source-aligned-tap/`，保留 `result.json`、原始日志和两张截图。

验收脚本现在同时比较日志顺序和帧时间戳，防止回调后日志重报旧画面；
超时 JSON 会保留轨道和 SwiftUI 状态条颜色，每次触摸都单独判断。已用
本次原日志验证拒绝重复旧帧、replay 及其他 guest 的帧，接受同 guest 且
时间戳真正更新的合成正对照。实际真机失败仍是失败。

复现命令（先确认实际 PID 与窗口坐标，再选新证据目录）：

```sh
python3 tools/verify_toggle_native_input.py \
  --device 10.0.0.140:37269 --pid 16128 \
  --image-uuid f866fea868a53cf5a46d6a25e277abbe \
  --output artifacts/navigation-20261122/fbs-mode-reverse/tsd-source-aligned-tap \
  --track 865 956 95 32 --state-swatch 180 320 360 90 \
  --off-x 1015 --on-x 965 --y 973 --initial-state off --rounds 10
```

## Navigation

保留 Toggle 现场后，通过 CLI 明确停止宿主，再用 `harmonios run … --fast`
启动原版 Navigation，用 `debug … collect` 收页和日志。PID 16465 首帧
显示 `Push detail`；短点 `(575,975)` 后有 `navigationArrived` sequence 11。
紧接着的截图仍处于过渡；后续同 PID frame 4 在回调后约 1.7s，稍后截图
显示蓝色状态条和绿色 `Detail reached`。证据在 `tsd-aligned-nav-run/`
的 `push-hilog-settled.log` 和 `push-settled/harmonios-latest.jpeg`。
通过的是 push 和详情呈现，返回未验收。

同包对照说明通用触摸、SwiftUI 回调后布局到呈现的路径仍能工作，
Toggle 的故障范围进一步收窄到切换后的更新路径。两者启动日志都回退到
CADisplay=nil 的 1272×2860、3.5、60 Hz virtual configuration，CAS 列表
查询都返回 263 字节。这个配置本身不能区分两者，也不能证明动画时钟无关。
本轮尚无证据把未出帧归因于轨道裁剪或玻璃合成。

## 双 App

同一 HSP，沿用已安装的 Counter A/B HAP，不重装。明确停止 Navigation，
启动 `probes/DualGuestAcceptance/server.py --max-seconds 350`，用 HDC 启 A，
再用 `tools/observe_dualcounter.py --observe-existing --start-second --seconds 145`
等 A 有帧和 HTTP 后启 B、B 就绪后等够后台窗口再切 A。两个 guest 始终在
宿主 PID 20022（guest handles 1000/1001），观察约 146 秒，均无终止。
B 就绪到切回 A 的 34.6 秒内，独立服务收到 A 75 条、B 69 条手机回执，
其中 A ticks 61→95、B ticks 4→37。之后 A 回前台，B 也继续发 HTTP。
`tools/verify_dualcounter_display.py` 的六张截图证实两边能呈现新计时内容，
OCR 结果 A 108/114/118、B 66/70/74。紧接着运行
`tools/verify_dualcounter_input.py --rounds 5`，同 PID 十次交叉点击通过，
A、B 各五次。工具结束时独立手机回执 A/B 共 398/280 条，ticks 184/127，
clicks 各 5。证据保留后停止测试 HTTP 服务，未停止手机宿主。
源证据在 `tsd-aligned-dual/` 下的 `dual/observation.json`、`http.jsonl`
及 `display/result.json`、`input/result.json`。后台指在同一宿主内把另一
guest 放在前台。

## 尚未满足的门槛

Toggle 尚未进入 2×10、动画轨道圆角和滑块对齐、原生长按 Liquid Glass
验收。下一步优先定位同一候选的 Toggle 为何在回调后不进入下一次
before-waiting，而 Navigation 能再次进入并呈现。不要重复尝试已经
被否决的提前 `CASGetDisplays` 或直接时钟槽写入。上轮 TSD cache 仍是
候选：`thread_set_tsd` 经 Darwin trap 会清缓存，但 worker attach/detach
也改变 Rust TLS，未证明该优化覆盖跨 attachment 或进程生命周期的失效。

全程使用命令行。起始可用空间约 76 GiB，未新建 worktree、Cargo target，
未复制共享 cache 或清理用户产物；后续仍守 9 GiB 构建起始线与 8 GiB
硬底线。现有未提交实验留在工作区，不与验收工具提交混合。

## 动画开关对照

只构建 `hmruntime@default` 的小签名 HSP，未换原 Toggle HAP 或重建
cache。以下目录仍相对于 `artifacts/navigation-20261122/fbs-mode-reverse/`。

- `uiview-animation-control/`：在第一次正常 before-waiting 中调用
  `UIView.setAnimationsEnabled(false)`。签名 HSP SHA-256
  `d35005b4364003bb6ab9ef73cd3f045a3b86da95f1331d95e60941282c5bd0ea`。
  冷启 PID 24494，原 Toggle 首帧正常，真机 `areAnimationsEnabled=0`。
  `tap/result.json` 与 `tap-repeat/result.json` 合计连续十次真实短点，
  回调、回调后新呈现帧、绿轨道和 SwiftUI 红蓝状态条均交替。只跑了
  一次冷启动，这是诊断对照，没有动画圆角、滑块轨迹或玻璃验收价值。
- `cadisplay-refresh-control/`：撤回关闭动画，在读取 `CADisplay.mainDisplay`
  前调用其自身的 `updateDisplays`。签名 HSP SHA-256
  `882f8938b33de393e87dcd11c92ddd1fc6562107f14a1ff8cdd5da3bb9bce6f5`。
  PID 26852 日志确认调用返回，但未记录有效 DisplayInfo 回复；原生
  configuration 仍 0×0/0 Hz，并回退到 `CADisplay=nil` 的虚拟配置。
  首帧通过，隔离短点触发 `valueChanged(true)`，队列为零；12 秒内无
  回调后新帧，截图状态条仍 100% 红。详见 `display.log` 和 `tap/result.json`。

对照把阻塞收窄至启用 UIKit 动画后才走的更新路径，尚不能证明具体哪个
时钟或对象失效。结合既有三项 UIKit tick 持续为零的证据，下一步追踪
实际 scheduler 选择显示时钟的分支及其生产者，并用动画保持开启的包验证。
不再把单独调用 `updateDisplays` 或关闭动画作为修复。两个临时源改动均已
撤回；HDC 已重新安装原 `tsd-source-aligned` HSP，恢复回执在
`cadisplay-refresh-control/restore-install.log`，恢复后未再次启动 guest。

## QuartzCore 原生显示登记对照

同 cache 的 `query_displays()` 在 `0x1844ea824` 调用 Mach 客户端后自行解析
plist，区别于仅收取字节的 `CASGetDisplays`。候选以原初始化函数使用的
锁包裹这次调用，限定到匹配 cache UUID；两个候选都保留了动画。

- `cadisplay-registry-query/`：窗口配置前调用，PID 30337。HSP SHA-256
  `bf56c716055692a8ca2f06460c45ae2c05619ca6dc812cfaeeafbfd309ebfe21`。
  调用返回，首帧通过；原生配置仍 0×0、0 Hz，回退虚拟配置。未点验。
- `cadisplay-late-registry/`：首帧后的正常 before-waiting 中，确认原生端口
  1027 后调用，PID 32148。HSP SHA-256
  `b3152c3003740fd82d09bc299d7fa71776558a950bd29db553ba2aed41bb0078`。
  `registry.log` 显示列表数 1，main display ID 1，`currentMode` 读回
  0×0；原生 Mach 客户端仍返回 263 字节。没有有效 DisplayInfo 回复
  的日志。独立短点有 `valueChanged(true)`，12 秒内无回调后帧，状态条
  仍为全红，见 `tap/result.json`。

这把差异收窄到已能识别 ID 后的模式填充；需要区分详情请求是否发送、
是否到达服务，以及 QuartzCore 是否消费回复。不要再用列表长度或显示 ID
推断时序就绪。两项临时改动均撤回，手机再次装回 `tsd-source-aligned`，
同包恢复安装回执见 `cadisplay-late-registry/restore-install.log`。本轮只
增量构建 `hmruntime@default`，固定 guest/cache，未重启恢复包。
