# 2026-12-20 实用工具文件夹冷态打开与背光偏好重算

设备为 MRT-AL10、Maleoon 920C、1272×2860 120 Hz，guest 为 804×1808。接手时 HEAD 为 74ca185，包含 538cfd4，工作树已有多处未提交实验。按请求复测 proc 优化、定位 CA 提交链、排查灵动岛与后台扫描并尝试修复。

## 复现与对照

1. 通过 hdc 确认型号并截屏，等图标全部加载。第 2 页静置 2 秒，点击 (1070,1060)，等待 2 秒后点击文件夹下方 (630,2270) 关闭。上述坐标仅适用于此机此布局。首开与后续孤立打开分开统计，禁止用连续开合的平均 FPS 代替首帧。
2. 原有 HookZoomAnim 会重置 gOpenStartNs。下表以 ZoomFracEnter 为 0，OpenFolderEnter 还要早数十毫秒，首开可能更早。OpenFrame 标记 OnSimulatorPresentSurfaceGpu 成功返回，不能视作屏幕扫描时间。初始 PID 9767 的三次 OPEN 为 576.6、573.2、573.1 ms。第一次日志 SbToBb#6 后跳至 #243。
3. 1001029 在 MachHub push 前记录发送，kevent 与 mach_msg 两条路径在完整 copyout 成功后用原缓冲区标识、端口和 ID 配对。只在统计窗口结束后输出分组。PID 52864，18:51:15.998 那次 OPEN 数据如下。

| ID | 接收/发送 | 发送 ms | 接收完成 ms | 最长耗时 µs |
| --- | ---: | ---: | ---: | ---: |
| 0x9d11 | 2/2 | 13.52–17.53 | 13.71–17.65 | 195 |
| 0x9c44 | 39/39 | 14.35–18.31 | 14.68–19.31 | 999 |
| 0x9c45 | 1/1 | 17.01 | 17.19 | 185 |
| 0x9c42 | 40/40 | 18.66–20.77 | 19.35–21.17 | 908 |
| 0x9c42，100–480 ms | 160/160 | 124.65–441.44 | 125.18–445.05 | 6047 |

+518.2 ms completeTransition，+555.1 ms 首次 backboardd CBCommit，+555.3 ms 首次 present。CLOSE 在开始阶段没有 0x9d11，+37.6 ms 首帧。采样栈中的 CALayer 和 completeTransition 不能证明一次提交卡住。两条路径里也有个别后期消息慢，不能外推所有 IPC 都是低延迟。1001029 第 9 轮 PSS 1452 MB、VMA 37431。

## 根因与验证

- 用 ipsw dyld macho/disass 检查本机已有的 24A437 缓存。QuartzCore 的 CARenderServices 分发表从 0x9d08 起，第 9 项指向 __XApplyFenceTransaction。CA::Render::Fence::applyTransaction 在 0x1844d3f60 设 0.5 s，_create_fence 在 0x184573278 申请 70，check_senders 在 0x18459ff48 查询接收状态。原 Mach 实现没有最后发送权释放通知，且仅查 owner 自身。直接修复普通发送权生命周期，保留 SEND_ONCE 的独立语义和 CA 同步机制。
- 1001030 仅改变上述 Mach 行为，仍使用 1001029 的采样点和灵动岛临时跳过。PID 16206，首次 OPEN 的准备耗时约 248 ms，Zoom 后 +158.9 ms 首帧，500 ms 内 18 帧。两次静置后准备耗时 46/43 ms，首帧 +40.2/+39.3 ms，500 ms 内 27/26 帧。全段 31/34 帧、56.8/59.0 FPS。CLOSE 三次 +34.0/+31.6/+38.8 ms。另做 snapshot_display 连拍确认有中间态。首次资源准备仍有代价，不能宣称稳定 120 FPS。
- 开发包用 ohos-installer/scripts/package_installer.sh --rebuild-runtime --install 指定目标，再经 InstallerAbility 的 cliAction updateRuntime 更新，确认本轮 InstallBundle finished 后启动 HarmoniosAbility。未清空全局 hilog。hvigor 若仅报 Ninja code 101，用 SDK 自带 ninja -C hmruntime/.cxx/default/default/debug/arm64-v8a harmonios_rust_build 查看真实错误。本次首次编译误用 locationd::NotifyRoutine，改为 MIG 的 NotifyRoutine 后成功。分析 hilog 时遇到非 UTF-8 必须容错读取。
- SpringBoard 的 _beginRequiringBacklightAssertionForReason:（0x224be802c）传 0x800，_endRequiringBacklightAssertionForReason:（0x224bec5a8）传 0x1000，二者调用同一 _invalidatePreferencesForReason:，按位 OR。_updatePreferencesIfNecessary 先取出并清零再应用。SBSystemApertureContainerView 自己实现三个几何 setter。仅凭位值不能归因于 clamp。

## 1001031 背光反馈与 1001032 最终回归

- 18:59:06.681 的 PrefCycle 为 `reason=1000 nested=800`，随后 .689、.697、.702、.706 均为 `reason=1800 nested=800`。应用偏好时新请求背光，返回后释放，两个失效位合并成下一轮 0x1800。该序列解释了持续重算，尚未确定最初的请求由哪个上游状态触发。未修改几何 clamp、BLSH、kevent 并行策略或像素格式。
- 删除全跳过 0x1800 的临时代码。首次成对更新照常执行，仅当同一线程同一控制器在应用中产生一次 begin、返回后一次 end、中间无其他失效，且从上次应用开始不足 50 ms，才跳过下一次纯 0x1800。单边、混合原因和超时更新保留。50 ms 为经验上限，其他实时活动尚未逐项验证。如遇回归，可仅停用 InstallAperturePreferenceGuard 做对照，保留 Mach 修复。
- 1001032 于 19:01:23 安装 runtime，PID 48941。启动阶段有 SimXpcWait 超过 3 s 的日志，之后成功进入桌面。去掉临时 OPEN、Zoom、CB、IPC 和 PrefCycle 探针后，回到第 2 页，静置后重复开合，连拍首张标题半透明且文件夹较小，随后放大、标题显现。19:02:39、:42、:45 三个 SimFps1s 窗口的 anim 为 50.2、61.4、56.5 FPS，分别覆盖打开、关闭和带连拍的打开。它们是窗口值，精确首帧取自 1001030。
- 时钟首次进入需点继续。确认秒表为零后启动，发送 guest Home，桌面灵动岛两次截图约 0:10 与 0:14，点岛返回时约 00:21。停止并复位至 00:00.00，回桌面确认岛消失并恢复第 2 页。全局 harmonios 版本没有 shell 子命令时，从仓库根目录执行 `tools/converter/target/debug/harmonios shell --device <设备地址> -c 'input keyevent home'`。空闲 top -H 的 3 s 和 5 s 两次采样 p25 分别 3.5% 和 3.3%，只代表主线程。秒表测试后 19:05:49 的 #32 为 PSS 2082 MB、VMA 41714。

## 后台扫描与测试基线

- 保留 LogGlobalMemStats 每个文件只读一次的改动。触摸按下、移动、抬起和取消都延长 2500 ms 安静期。hm:reclaim 已有低压力入口判断，hm:simmon 新增诊断采样避让，后台巡检在 RSS < 3400 MB、缓存 VMA < 44000 且非零时可复用不足 16 s 的结果。保留启动检查与紧急回收。已开始的内核读取不会被中断，未测得 mmap_lock 本身的持锁时间。
- 19:02:33.887 的 SimMemStats#8 为 PSS 1568 MB、VMA 37248，交互期间未见 #9，19:02:50.105 的 #10 为 1415 MB、37575。只改 Mach 即消除稳定半秒空档，后台扫描仍可能影响个别帧。
- `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib --locked mach_hub::tests` 共 17 项通过。新增两项覆盖多端持有、重复引用、SEND_ONCE、最后释放、一次性投递、注册时 sync、取消与客户端退出。
- 全库测试中 `darwin::xpc::tests::unreplied_single_reply_port_returns_port_died` 超过 60 s 未返回，停止该测试进程。另在临时目录构建改前源码并保留接手时的改动，单独运行同一用例也超过 12 s。两份测试程序均从 runtime 目录用 `--test-threads=1 --skip unreplied_single_reply_port_returns_port_died` 串行运行，改前 428 通过，改后 430 通过，两版各 5 忽略、1 过滤，91 项失败名称集合完全相同。全库未通过，不据此声称其他子系统均正常。
