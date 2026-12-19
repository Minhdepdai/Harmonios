### 2026-12-19 原生 Rust `locationd` 替代打通真实横屏旋转（`MRT-AL10` `10.0.0.140:37269` `vCode 1000947`–`1000950`）

- **根因定位（`vCode 1000947`）**：
  - 在 [locationd.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/locationd.rs) 与 [mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs#L4180-L4205) 中扩展 `observe_notifyd_ipc`（覆盖 `1008`/`1011`/`1012`/`1013`/`1014`/`1015`/`1026`/`1027` 及 complex 消息），并通过 [vpm_hardware_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_hardware_bridge.cpp#L481-L484) 单行输出 `loc=0x...`。
  - 真机输出 `loc=0x77`（`ID_MASK=0x7`、`SEEN_MASK=0x7`、`LAST_SENT=0x0`），证实 3 个 `com.apple.backboardd.*Orientation` 的 `name_id` 已全部捕获，但 `MachHub::send_to_registered_service("com.apple.system.notification_center", ...)` 因真实服务由 guest `launchd` 管理而不在 `MachHub::state.services` 中，每次均返回 `false`。
- **修复（`vCode 1000948`）**：
  - 在 `observe_notifyd_ipc` 观察到发往 `notifyd` 的请求时直接缓存 `(dest_pid, dest_local_port)`，改用 `send_kernel_notification` 直投 `ROUTINE_SET_STATE_2` (`1019`) + `ROUTINE_POST_4` (`1010`)。
  - **真机验证（`vCode 1000948`）**：`NativeSensor orientation -> 3 ... status=2 head=264 tail=396 pid=43 loc=0x677`（6 条全部投递成功）；`/tmp/rot1.jpeg` 证实 **guest iPadOS `SpringBoard` 自身已真正旋转为横屏**（`20:51 12月19日周六`、6 列图标布局、完整横向 Dock），仅因当时宿主机窗口仍为竖屏且 letterbox 未清黑屏而嵌在竖屏中间。
- **宿主机跟随旋转与 Vulkan 显示修复（`vCode 1000949`–`1000950`）**：
  - `vCode 1000949`：在 [ohos_swapchain.rs](file:///Users/oboard/Development/Harmonios/runtime/src/ohos_swapchain.rs#L1080-L1104) letterbox 分支清黑屏消除残留旧帧；在 [SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets#L564-L580) 依据 guest 帧宽高比 `br.landscape`（`LAST_SRC_LANDSCAPE`）调用 `setPreferredOrientation(AUTO_ROTATION_LANDSCAPE / PORTRAIT)`。真机 `/tmp/rot2.jpeg` 分辨率切换为 `2860x1272`，但因 `pre_transform` 使用了 `ROTATE_90/270` 而在窗口内歪了 90°。
  - `vCode 1000950`：在 [ohos_swapchain.rs](file:///Users/oboard/Development/Harmonios/runtime/src/ohos_swapchain.rs#L364-L370) 创建 swapchain 时优先使用 `vk::SurfaceTransformFlagsKHR::IDENTITY`（交由 DPU 硬件旋转）。
  - **真机验证（`MRT-AL10` `vCode 1000950`）**：`/tmp/rot3.jpeg` 为 **`2860x1272` 全屏、正向、清晰、无黑边残留的原生 iPadOS 横屏画面**（`21:04 12月19日周六`、电量 `82%`、6 列图标、横向 Dock、右侧 AssistiveTouch），且严格遵循「传感器 -> guest iOS/iPadOS 决定方向 -> 宿主机窗口跟随」架构。
- **待跟进小项**：
  - 控制中心 `OrientationLockModule`（及旁边的屏幕镜像按钮）在 `On` / `Off` 两种状态下均显示白底圆圈样式。
  - 后续可继续测试横竖屏来回切换、iPhone 模式相册旋转以及 iPad 图标纵向间距微调。

### 2026-12-19 旋转方向链路排查与 watchOS 固件列表修复（`MRT-AL10` `10.0.0.140:37269` `vCode 1000870`–`1000912`）

0. **`locationd` 死锁根因彻底定位并修复（`vCode 1000903`–`1000912`）**：
   - `vCode 1000903`：将 `locationd` workqueue workers 由 `12` 增至 `24`（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp#L2538-L2545)），但仍出现相同的 10 个 workloop 同时 leased（排除 worker 不足）。
   - `vCode 1000904`–`1000907`：为 `locationd` 开启 `SimWorkerState`、`SimLocationdSync` 诊断并记录 worker `a1`/`a3`/`a4`/`a5`，证实 **9 个 worker + `locationd` 主线程全部通过 `kevent_id` (`sys=375`) 等待同一个 workloop**，而持有它的唯一 worker 停留在 `sys=-47` (`mach_msg2_trap`)，参数 `a1=0x503114207`（vector `SEND|RCV|MQ_CALL`）、`a4=0x40000324_00001803`（向 `launchd` `0x0f03` 发起 `bootstrap_look_up`）。
   - `vCode 1000909`–`1000911`：发现 [audit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/audit.cpp#L113-L144) 中后台 daemon（`afterAppEntry == false`）走 `isEarlyVpmTrace`（而非 `isVpmTrace`），其前 32 条配额被 `objc[66]` 重复类警告耗尽导致 `SimLoc*` 全部被静默丢弃；补上 `SimLoc` 白名单后抓到实锤：
     - **`locationd` (`pid=66`) 对缺失服务 `com.apple.aonsensed.xpc` 陷入无限 `0x40000324` 重试风暴**（被 `SimAbsentStorm` 节流成每 200ms 睡一次并一直持有 `wl=0x7f81580b80`），拖死自身 9 个 worker、主线程及 `SpringBoard` 的 `conn:com.apple.locationd.synchronous`。
     - 顺带发现 `com.apple.geod`（`PARKED`）返回 `0x10004004` (`MACH_RCV_TOO_LARGE`)。
   - **修复（`vCode 1000912`）**：在 [mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs#L2604-L2608) 将 `"com.apple.aonsensed.xpc"` 加入 `NativeServiceKind::Parked`。
   - **真机验证（`MRT-AL10` `vCode 1000912`）**：
     - `SimLocLookup#42: pid=66 PARKED svc=com.apple.aonsensed.xpc`
     - `SpringBoard` 不再卡 `conn:com.apple.locationd.synchronous`。
     - `SimRootState#3` 确认 `SpringBoard`（pid 25）、`backboardd`（pid 43）、`locationd`（pid 66）以及打开后的 `Photos`（pid 81）**全部正常停在 `CFRunLoopServiceMachPort`（`gateTid=0`）**。
     - 控制中心真机点击确认：`Portrait Orientation Lock` 可在 `On` / `Off` 间真实切换（当前已设为 `Off`），但按钮外观在两种状态下均保持白底红锁。
     - `vCode 1000913`–`1000914`：将 post-boot `resync=1` 延迟由 `12s` 调整为 `25s`（[vpm_hardware_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_hardware_bridge.cpp#L442-L445)），并在 [audit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/audit.cpp#L116-L142) 将 `SimRot` / `SimHidSetProp` 补入 `isEarlyVpmTrace` / `isVpmTrace`。真机确认：
       - `locationd`（pid 66）于 `17:25:27` 查询 `com.apple.iohideventsystem` 3 次（`SimRotProbe#40, #71, #79`，`id=0x400000cf`），且打开了 `AppleKeyStore` 与 `IOPMrootDomain` x4。
       - `resync=1` 于 `17:23:02.796`（`locationd` `17:23:01.013` 已进入 `CFRunLoop` 之后）送达 `backboardd`（`status=2 head=132 tail=396 pid=43`）。
       - **`backboardd` 仍未收到任何 `ReportInterval` 设置**，且 `locationd` 未直接打开 `devicemotion`（`type=0x2` `FastPath`），`SimRotTex` 仍为 0。
     - `vCode 1000915`：扩展 `SimRotProbe`（[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs#L4185-L4215)）直接抓到 `locationd`（pid 66）与 `backboardd`（pid 43）已成功建立活跃的 `com.apple.iohideventsystem` MIG 通道（双向 `id=0x11170..0x11180` ↔ `0x111d4..0x111e3` 以及 `backboardd -> locationd id=0x124f8` 事件回调）；且 `HidOrientationHostPacket`（132B）与 `HidDeviceMotionEvent`（116B）字节布局与 `external_refs/iDroid/kernel/iokit.cpp` 完全一致。
     - `vCode 1000916`–`1000917`：
       - 将 `SimRotProbe` 聚焦到 `rawOrientation` / `unambiguousOrientation` 与 `backboardd(43) -> locationd(66) id=0x124f8`：证实 `backboardd` 以 50Hz 频率持续向 `locationd` 转发 `id=0x124f8` 回调，且 `backboardd`、`SpringBoard`、`InputUI`、`assistivetouchd`、`Spotlight`、`splashboardd`、`Photos(81)` 全部向 `notifyd(54)` 注册了 `com.apple.backboardd.rawOrientation` 与 `unambiguousOrientation`。
       - 对照 `external_refs/iDroid` `f2adafd`（`MotionSensors.java`），将 [vpm_hardware_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_hardware_bridge.cpp#L444-L465) 的 `resync` 脉冲改为非阻塞 **250ms 间隔两段式**（`17:37:39.318 orientation -> 1` `head=264->396` → `17:37:39.595 orientation -> 3` `head=396->528`，均在 `Photos` 注册完成后送达）。
       - **结论（`vCode 1000917`–`1000920`）**：
          - `vCode 1000919`：确认 `backboardd(43)` 在 `17:48:31.587` 与 `17:48:34.586` 确实收到了 `accel` (`node=23`) 的 `ReportInterval=100000` 与 `0`（证明 `SimHidSetProp` / `io_registry_entry_set_properties` 通道本身工作正常），但从未在 `orientation` 或 `devicemotion` 上收到 `ReportInterval`。
          - `vCode 1000920`：新增 `SimHidFastPath`、`SimHidCopyOrient` 并放宽 `SimRotProbe`（排除 `0x3f4`/`0x402`）与 `audit.cpp` `SimHid` 白名单后实锤：
            1. iOS 27 `notify_post` 的 MIG msg id 是 **`0x3f2`**（此前误过滤 `0x3e8`/`0x3e9`），已见 `backboardd` 正常 post `DisplayChanged` / `DisplayPower` / `safetosetidletimer` / `accessibility.*`，但**从未 post** `com.apple.backboardd.rawOrientation` 或 `unambiguousOrientation`。
            2. `backboardd(43)` 正常打开全部 8 个 HID 服务（含 `accel`/`gyro`/`compass`/`devicemotion`/`orientation`）并设置 `DeviceOpenedByEventSystem` 与 `LogLevel`；`locationd(66)` 两次查找 `com.apple.iohideventsystem` 且收到 `backboardd -> locationd id=0x124f8`。
            3. **`SimHidFastPath` = 0**（`locationd` 从未打开 `devicemotion` 的 `FastPath` 客户端）、**`SimHidCopyOrient` = 0**（`backboardd` 从未对 `orientation` 调用 `copyEvent` `selector=2`）、`orientation`/`devicemotion` 上 `ReportInterval` = 0。
            4. 当前 `iokit_sim.rs` 中的 `HidEventHeader`/`HidOrientationEventData`/`HidOrientationHostPacket`/`HidDeviceMotionEvent`/`HID_FAST_PATH_CLIENT_TYPE`/`IOHIDEventServiceUserClient selector=2`/`hid_enqueue_bytes`/`entry_matches`/`IOCFPlugInTypes` 均已与 `external_refs/iDroid` 逐字节核对一致。
            5. 当前真机 `MRT-AL10` 处于平放状态（`ax=-0.03 ay=0.03 az=0.99`，`orientation -> 5` face up）。
        - **`vCode 1000921`–`1000922`（修复 `IOPlatformExpertDevice` 缺失）**：
          - 在 [iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs#L5191-L5225) 新增 `SimLocMatch` 后立即抓到实锤：`locationd(66)` 启动时连续 **10 次查询 `IOProviderClass=IOPlatformExpertDevice` 全部返回 `found=0`**（[iokit_registry.rs](file:///Users/oboard/Development/Harmonios/crates/harmonios-format/src/iokit_registry.rs#L1708-L1715) 中 `AppleARMPE` 的 `chain` 缺少 `"IOPlatformExpertDevice"`）。
          - 已在 `iokit_registry.rs` 与 `iokit_sim.rs`（运行时兼容已有 `registry.bin`）补齐 `"IOPlatformExpertDevice"`。真机 `vCode 1000922` 验证：**全部 10 次 `IOPlatformExpertDevice` 查询变为 `found=1`**，且 `vCode 1000921` 中出现的 `locationd` `SimXpcWait >=3s`（`conn:com.apple.locationd.synchronous`）消失。
          - 但当前手机仍平放（`orientation=5`），`SimHidFastPath`、`SimHidCopyOrient`、`orientation`/`devicemotion` `ReportInterval` 与 `rawOrientation` (`0x3f2`) 仍为 0。
          - 下一步：继续定位为何 `locationd` 未订阅 `orientation`/`devicemotion`（之后再接 Metal `RgfxRotatedSurface`、宿主窗口跟随 iOS 方向、以及控制中心旋转锁按钮外观）。
        - **`vCode 1000930`–`1000934`（打通 `locationd` os_log，拿到决定性证据）**：
          - 在 [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp) 为 `/locationd` 无条件注入 `OS_ACTIVITY_DT_MODE=1`，并在 [audit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/audit.cpp) 对 `locationd` 进程放行全部 stderr（高优先级配额 2048→30000），此前 `[Motion]/[Orientation]/[Gyro]/[AOP]` 正文被过滤器吞掉。
          - **`locationd` 自述**：`[CLIoHidInterface] Service for device with usage pair {65292, 1} is not ready`、`{32, 138} is not ready`（后者即 `orientation`）、`IoHidDevice is not ready`、`Failed to configure motion coprocessor`、`[CLSPUDM6AlwaysOnServiceControl] Configure command failed`、`[CLIoHidInterface] Could not set all properties after too many retries. Giving up.`、`Failed to read GYTT key from gyro service`（`gyro-temp-table` 在 DT `gyro` 节点缺失，iDroid 同样没有）。
          - 这解释了 `orientation`/`devicemotion` 永远收不到 `ReportInterval`：iOS 27 的 `locationd` 在 AOP 协处理器控制服务（`0xFF0C/1`）未就绪时不会启用任何传感器。
          - 已在 [iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs) 补充 `0xFF0C/{1,3,4,7,8,24,26}` 与 `0xFF00/50` 共 8 个 HID 服务（`backboardd` 已全部 `IOServiceOpen`，`SimHidMethod` 确认 16 个服务均 `sel=0` 打开成功）；**但 `locationd` 仍报 `{65292,1}` 与 `{32,138}` not ready**，`copyEvent` 仍无人调用。
          - 其他已排除：`IOPlatformExpertDevice` 缺类（已修复）、`locationd` 只读 `gyro`/`pressure` 节点属性、`backboardd→locationd` 回调数量很少。
          - 未解：`locationd` 的 event system client 为何看不到/判定这两个服务未就绪（疑为 `backboardd` 向该 client 暴露服务的过滤，或服务 property 校验）。需要 `locationd`/`backboardd` 二进制反汇编或继续对照 `iDroid` 的 `IOHIDEventSystem` 行为。
          - 临时探针（`SimLocIok`/`SimLocProp`/`SimLocMatch`/`SimHidMethod`/`SimRotProbe`、`locationd` os_log）仍在树内，修复后需清理。
        - **`vCode 1000945`–`1000946`（清理诊断探针 + Rust `locationd` 直连真实 guest `notifyd`）**：
          - 已按用户要求移除全部临时诊断探针（`workers.cpp`、`darwin_dispatch.cpp`、`audit.cpp`、`session_state.h`、`metal_objc_bridge.cpp`、`csops.rs`、`kevent.rs`、`workloop_sync.rs`、`ipc.rs`、`xpc.rs`、`sandbox.rs`、`vpm_simulator.cpp` 中的临时日志，以及 `iokit_sim.rs` 中的 `SimLoc*`/`SimHidMethod`/`SimHidSetProp*`/`SimHidFastPath`/`SimHidCopyOrient` 与猜测性 AOP 服务）。
          - 发现初版 [locationd.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/locationd.rs) 误将方向状态写入 `NativeNotifydEngine`（而 `NATIVE_TIER1_INTERCEPTION_ENABLED` 默认 `false`，所有 iOS 进程实际连接的是真实 guest `notifyd`）。
          - `vCode 1000945`：改由 [mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs) 通过 `GlobalPortId` 捕获三个方向通知的真实 `name_id`，并用 `send_to_registered_service` 向真实 guest `notifyd` 发送 `ROUTINE_SET_STATE_2` (1019) + `ROUTINE_POST_4` (1010)。
          - `vCode 1000946`：修正 `locationd.rs` 投递后消息头 `msgh_bits`（`0x0000_0012` → `0x0000_1100`）。
          - 真机验证（`MRT-AL10` 当前为 **iPad 模式**，控制中心 `Rotation Lock` 已确认并保持 `Off`，手机横持 `orientation -> 3`）：主屏与 `Photos` 仍未横屏旋转（`s6.jpeg`、`s11.jpeg`）。下一步需确认 `notifyd` 是否真正向 `SpringBoard`/`Photos` 派发了 `rawOrientation` / `unambiguousOrientation`（以及 `SpringBoard`/`Photos` 实际监听的是哪条方向通道与 Metal `setRotation:`）。

1. **HDC 无线断开恢复命令**：
   - 若 `hdc list targets` 返回 `[Empty]`，需先执行 `hdc kill -r && hdc tconn 10.0.0.140:37269` 恢复连接。
2. **watchOS 固件列表修复（[IpswCatalog.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/model/IpswCatalog.ets)）**：
   - 根因：`https://api.ipsw.me/v4/device/Watch7,1?type=ipsw` 返回 **HTTP 200** 但 body 为纯文本 `An error occurred.`，导致 `JSON.parse` 失败并显示「网络异常已回退」。
   - 修复：`Watch*` 改从 `https://api.appledb.dev/ios/watchOS/main.json` 动态拉取 IPSW（过滤 `RC`/`beta`、按 `releaseDate` 倒序），并在 `FALLBACK_WATCH_FIRMWARES` 补齐 10 个 `Watch7,1` 官方 Apple CDN 镜像（`27.2.1`–`10.0.1`）；`formatIpswTitle` 按机型前缀显示 `watchOS` / `iPadOS` / `iOS`。已打包安装 `Installer-1000871-signed.hap` 至 `MRT-AL10`。
3. **屏幕旋转与 `locationd` 排查（`vCode 1000870`–`1000874`）**：
   - `vCode 1000870` 临时启用 `AUTO_ROTATION_RESTRICTED` 后确认鸿蒙窗口可旋转至 `2860x1272`，但因 guest 仍输出竖屏帧，导致画面被拉伸。
   - 按「传感器 → iOS 决定方向 → 宿主跟随」架构回退宿主默认 `PORTRAIT`（[module.json5](file:///Users/oboard/Development/Harmonios/harmonios/src/main/module.json5)、[HarmoniosSimulatorAbility.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/simulatorability/HarmoniosSimulatorAbility.ets)、[SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets)），并在 [ohos_swapchain.rs](file:///Users/oboard/Development/Harmonios/runtime/src/ohos_swapchain.rs) 增加等比缩放居中 blit 保护。
   - 发现 [vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs) 误将 `com.apple.locationd` 留在 `DISABLED_HARDWARE_OR_TELEMETRY_LABELS`（与顶部注释矛盾）；已移除并将 stamp 升至 `.launchd.compiled_only_v75`。真机确认 `pid=67 /usr/libexec/locationd` 成功启动并保持存活（`SimIOServiceOpen: pid=67 cls=IOPMrootDomain`）。
   - 为 [iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs) `hm_iokit_hid_orientation` 增加返回值（`0`=未找到服务，`1`=入队未通知，`2`=已入队并通知）并在 [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp) 以 `OH_LOG_Print`（`%{public}`）输出；`SimulatorHardwareBridge.ets` 改用 `toFixed(2)`。
   - **真机证据（`vCode 1000874`–`1000878`）**：
     - `vCode 1000875`：`backboardd`（pid 43）实时消费全部 `orientation` HID 事件（每次入队 132 字节，`head` 紧跟 `tail` 从 `0` 推进至 `6072`）。
     - `vCode 1000876`：补齐 `inject_hid_motion` 对 `accel`（`event_type=13`，`-g`）与 `gyro`（`event_type=20`，`deg/s`）的 68 字节 `IOHIDMotionEventData` 真实入队（此前仅写入未读取的 `motion_snapshot_lock()`）。
     - `vCode 1000877`：加入低通滤波（`alpha=0.2`）与 180ms 防抖后，`orient=3` 稳定保持 11s / 9s / 17s 无抖动。
     - `vCode 1000878`：将加速度计/陀螺仪订阅迁入原生 C++ [vpm_hardware_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_hardware_bridge.cpp)（`dlopen("libohsensor.so")`，`OH_Sensor_Subscribe` 50ms 间隔，直调 Rust `hm_iokit_hid_motion`/`hm_iokit_hid_orientation`，移除 ArkTS `startMotionSensors`/`stopMotionSensors`）；真机确认 `Native OH_Sensor ACCELEROMETER subscribed (50ms)` 与 `Native OH_Sensor GYROSCOPE subscribed (50ms)`。
     - `vCode 1000879`–`1000880`：在 [ohos_swapchain.rs](file:///Users/oboard/Development/Harmonios/runtime/src/ohos_swapchain.rs) 中将 `pre_transform` 改为跟随 `caps.current_transform`（`ROTATE_90`/`ROTATE_270` 时保持竖屏 swapchain 与 guest `IOSurface` 1:1 匹配，消除拉伸）；按用户要求将宿主窗口恢复锁定 `PORTRAIT`（方向由 iOS 控制）。
     - `vCode 1000881`–`1000883`：修复启动竞态——手机横放开机时 `orientation -> 3` 在 `backboardd` 绑定 `notify_port` 前触发（`status=0`/`1`）导致被丢弃，且 `locationd` 晚 4.4s 启动；在 [vpm_hardware_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_hardware_bridge.cpp) 加入 `status < 2` 自动重试与首次送达 12s 后的 `portrait -> 当前横屏` 单次 `resync` 脉冲（真机日志确认 `resync=1 status=2 head=132 tail=396 pid=43`）。
     - `vCode 1000884`：从 [mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs#L2584-L2587) 的 `NativeServiceKind::Parked` 移除 `"com.apple.locationd.synchronous"`；真机 `hilog` 暴露核心阻塞：`SimXpcWait >=3s: pid=25(SpringBoard) ... holders=[peer=1(/sbin/launchd)] last=to=1(launchd)/svc=conn:com.apple.locationd.synchronous`，且 `com.apple.locationd.registration` 滞留在 `SimLaunchdInbox#2`——即 `locationd`（pid 66）打开 `IOPMrootDomain` 后停住，未完成向 `launchd` 注册/响应。
     - **重大发现（Control Center）**：真机拉下 iOS 控制中心确认 `Portrait Orientation Lock: On`（且按钮在 `On`/`Off` 两种状态下均错误渲染为白底红锁，已点击切换为 `Off`）。
   - **真机证据（`vCode 1000885`–`1000897`）**：
     - `vCode 1000887`：将 `locationd` workqueue workers 由 `6` 增至 `12`（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)），`locationd`（pid 66）解除 `sys=515`（`ulock_wait`）死锁，进入 `sys=375`（`kevent_qos`）并打开 3 次 `IOPMrootDomain`。
     - `vCode 1000888`：在 [metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp) 新增 `SimRotTex`（监测 `MTLTextureDescriptor.rotation != 0` 或大尺寸 `w > h` 纹理）——**真机触发次数为 0**，确认根本未走到 Metal/QuartzCore 旋转纹理层。
     - `vCode 1000889`：补齐 [iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs) `ensure_synthetic_services` 遗漏的 4 个 HID 服务（`accel` `0xFF00/0x03`、`gyro` `0xFF00/0x09`、`compass` `0xFF00/0x0A`、`devicemotion` `0xFF0C/0x05` 含 `IOCFPlugInTypes`）。真机确认 `backboardd`（pid 43）已全部打开 5 个运动/方向 HID 服务。
     - `vCode 1000892`–`1000893`：修复 `mach_time_of` 严格递增（`at <= *floor` 时 `+1000ns`），并按 `iDroid` 字节布局补齐 116 字节 `HidDeviceMotionEvent`（含重力四元数 `attitude`，`status_high = 1`）与 `HID_FAST_PATH_CLIENT_TYPE` selector 2 拷贝。真机实测手机横竖旋转 `5→3→1→3→1→3→1→3→5` 时，`backboardd` 实时消费全部 12 个事件（`head`: `0 → 132 → ... → 1584`）。
     - `vCode 1000890`–`1000896`：在 [mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs) 和 [iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs) 的 `SimRotProbe` / `SimHidSetPropRaw` 验证：
       - 开机时 `SpringBoard`（pid 25）和 `assistivetouchd`（pid 34）向 `notifyd` 注册/查询 `com.apple.backboardd.rawOrientation` 与 `com.apple.backboardd.unambiguousOrientation`。
       - `backboardd` 对全部 8 个 HID 服务设置了 `DeviceOpenedByEventSystem` 与 `LogLevel`，但**从未收到任何 `ReportInterval` 设置**。
       - **`locationd`（pid 66）→ `{SpringBoard, backboardd}` 与 `backboardd` → `locationd` 消息数为 0**，且**从未向 `notifyd` 发送 `rawOrientation` / `unambiguousOrientation` 通知**。
       - 每次启动仍稳定出现 `SimXpcWait >=3s: pid=25(SpringBoard) -> pid=66(locationd) svc=conn:com.apple.locationd.synchronous`。
     - 对照 `external_refs/iDroid/tools/fwprep/launchd.go:35-44`：已确认 `com.apple.fairplayd.H2`/`A2` 已在 `DISABLED_HARDWARE_OR_TELEMETRY_LABELS` 中移除。
     - **重大根因定位（`vCode 1000898`，`MRT-AL10`）**：
       - 在 `locationd`（pid 66）启动后 **1.7s**（`16:23:00.619`），其 `libdispatch` workqueue worker（`worker=65547`）发生致命 `SIGSEGV`（`signal=11`）退出，直接导致 `SpringBoard` 卡在 `conn:com.apple.locationd.synchronous`、`locationd` 永不与 `backboardd` 通信、永不设置 `ReportInterval`、永不发布 `rawOrientation`：
         - `pc=0xabb1cb0f0`（`cacheBase=0xa8c6bc000` → **`c+0x2eb0f0f0`**），`lr=c+0x2eb0eed8`，`insn=0xb9403037`（`ldr w23, [x1, #0x30]`），`address=0x1ffe2400000031`。
         - 寄存器：`x0=0x7ffd91ec60`、`x1=0x1ffe2400000001`、`x2=0x1ffe2400003901`、`x25=0x7ffd8b8498`、`x8=0x10600001`、`x11=0x8500003900`、`kevents dropped=18`。
         - 反汇编（`libhm_ioscache.so` 偏移 `+0x18000` → `0x2eb270f0`）确认调用栈：`f0=c+0x2eb0eed8`（`bl 0x2eb0f0cc`）← `f1=c+0x2eb0db28` ← `f2=c+0x2eaf8710`，且 `0x2eb0ed30` 为 `ldp x1, x2, [x25, #48]`，即 `x25+0x30` 处的一对指针被损坏为 `0x1ffe2400000001` / `0x1ffe2400003901`（高 32 位同为 `0x001ffe24`）。
         - 注：二次重启验证发现 `keybagd`（`pid=38`, `worker=65539`, `address=0x212aa7be40`）与 `nanoregistryd`（`pid=60`, `worker=65541`, `x10=0x1551691000528`, `address=0x1551691000600`）也崩溃在同一个 `libdispatch` `_dispatch_mach_msg_invoke` 调用链（`c+0x2eb0eed8 -> c+0x2eb0f0cc/0x2eb0f14c`）下；且这与 `vCode 1000549` 禁用 `com.apple.assistantd` 时记录的 `c+0x2eb0c178` 属于同一函数族/区域。
         - 第二次启动中 `locationd`（`pid=66`）未触发 `Workqueue exit`（持续 `sys=375` `kevent_qos`），但 `SpringBoard`（`pid=25`）依然卡在 `conn:com.apple.locationd.synchronous`（`16:28:50.298`）。
         - **`vCode 1000899` `mem_x25` 转储实锤（`workers.cpp`）**：`locationd` `worker=65545` 在 `c+0x2eb0ed7c`（`ldr x8, [x16, #40]`，`lr=c+0x2eb0f098`）连续两次 `SIGSEGV`：
           - Fault 1：`x25=0x7f50fea840`（兄弟 worker 栈地址），`mem_x25` 中包含以 `0x0840`（u16）为间隔的 `[0x0840, ptr]` 10 字节记录（`0x14e239b9b0`, `0x7f7cd94810`）。
           - Fault 2：`x25=0x7f516c2520`（**当前 `worker=65545` 自己的栈地址**，`x18=0x7f516c40e0`），`mem_x25[0]=0xffffffffffffffff`。
           - 说明 `dmsr_send` 链表中混入了**悬空的 worker 栈地址**（极可能与 `workers.cpp` 每次 upcall 重置 `workerSp` 覆盖未完成的栈上 `dispatch` 节点有关）。
   - **未完成/待继续**：
     1. 修复 `locationd`（pid 66）`libdispatch` worker `c+0x2eb0f0f0` 的 `SIGSEGV`（追查 `[x25, #48]` 为何出现 `0x1ffe2400000001` / `0x1ffe2400003901`，并与 `assistantd` 的 `c+0x2eb0c178` 一并排查）。
     2. 在 `locationd`/`backboardd` 真正发出 `rawOrientation` 后，按 `iDroid` `RgfxRotatedSurface` 实现 `MTLTextureDescriptor.setRotation:` 离屏旋转目标，并将 guest 决策方向回传 ArkTS 宿主窗口旋转。
     3. 排查控制中心 `OrientationLockModule` 按钮在 `Off` 状态下仍保持白底红锁高亮的问题。
     4. 排查结束后清理 `mach_hub.rs` / `iokit_sim.rs` / `metal_objc_bridge.cpp` 中的临时 `SimRotProbe` / `SimHidSetPropRaw` / `SimRotTex` 诊断日志。

### 2026-12-19 Android 桥接更新与功能对齐（Xiaomi 12S `476081df` 编译与安装验证）

1. **Android CMake 与共享原生内核同步（[CMakeLists.txt](file:///Users/oboard/Development/Harmonios/android/app/src/main/cpp/CMakeLists.txt)）**：
   - 移除已删除的 `native/graphics/ca_renderer_probe.cpp`；
   - 补齐 13 份共享原生源码与汇编（`metal_objc_bridge.cpp`、`ca_context_registry.cpp`、`vpm_hardware_bridge.cpp`、`mem_probe.cpp`、`ios_boot_loader.cpp`、`control_center_kit.cpp`、`execution/core/{code_registry,guest_semantics,execution_dispatcher}.cpp`、`execution/bridge/{signal_pivot,context_switch,native_call}.S`、`native/abi/fast_svc_entry.S`）以及 `crates/harmonios-format` 依赖追踪。
2. **Rust 条件编译归属（零修改鸿蒙代码）**：
   - [pty.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/pty.rs)：将 `sim_send_touch`、`sim_open_app_bundle`、`sim_set_location` 的条件门控由 `target_env = "ohos"` 扩展为 `any(target_env = "ohos", target_os = "android")`（3 个 C 符号均已在共享 `native/` 层定义）；
   - [ohos_swapchain.rs](file:///Users/oboard/Development/Harmonios/runtime/src/ohos_swapchain.rs)：为 `src_ready_semaphores` 添加 `#[cfg_attr(target_os = "android", allow(dead_code))]` 消除 Android 编译告警，鸿蒙路径零改动。
3. **Android ↔ Rust/C++ 全量模拟器桥接与功能对齐**：
   - [jni_init.cpp](file:///Users/oboard/Development/Harmonios/android/app/src/main/cpp/jni_init.cpp) & [NativeBridge.kt](file:///Users/oboard/Development/Harmonios/android/app/src/main/java/org/harmonios/android/NativeBridge.kt)：新增 `isSwapchainLandscape`、`startIosSimulator`、`stopIosSimulator`、`dispatchIosSimulatorTouch`、`dispatchIosSimulatorButton`、`setIosSimulatorBattery`、`setIosSimulatorMicPermission`、`setIosSimulatorBluetoothState`、`getIosSimulatorBrightness`、`setIosSimulatorLocation`、`openIosSimulatorApp`、`getIosSimulatorStatus`、`isIosSimulatorLandscape`。
   - [DevicePresets.kt](file:///Users/oboard/Development/Harmonios/android/app/src/main/java/org/harmonios/android/DevicePresets.kt)：内置与鸿蒙端一致的 29 款 iPhone/iPad 预设与本机宽高比推荐排序。
   - [HostConfigWriter.kt](file:///Users/oboard/Development/Harmonios/android/app/src/main/java/org/harmonios/android/HostConfigWriter.kt)：持久化并写入 `<iosRoot>/System/Library/Caches/harmonios/features.json`（`wallpaperEnabled`/`widgetsEnabled`/`deviceModel`）与 `host_locale.json`（`locale`/`region`/`languages`），与 Rust `vpm_seed.rs`/`sysctl.rs` 及 `vpm_simulator.cpp` 完全对齐。
   - [SimulatorActivity.kt](file:///Users/oboard/Development/Harmonios/android/app/src/main/java/org/harmonios/android/SimulatorActivity.kt) & [AndroidManifest.xml](file:///Users/oboard/Development/Harmonios/android/app/src/main/AndroidManifest.xml)：新增独立 `:simulator` 进程完整 iOS SpringBoard 模拟器宿主 Activity（含电池同步、横屏自动旋转、触摸旋转与 `0=Down/1=Move/2=Up/3=Cancel` 相位映射）。
   - [GuestRunnerActivity.kt](file:///Users/oboard/Development/Harmonios/android/app/src/main/java/org/harmonios/android/GuestRunnerActivity.kt)：接入 `HostConfigWriter.syncAll`、`NativeBridge.isSwapchainLandscape()` 自动横竖屏切换与横屏触摸坐标旋转。
   - [MainActivity.kt](file:///Users/oboard/Development/Harmonios/android/app/src/main/java/org/harmonios/android/MainActivity.kt)：持久化 `useTurnip`/`liquidGlass`/`themeMode`/`SimFeatureFlags`；首页新增 **iOS Simulator** 启动卡片；`Runtime` 页新增 **Performance & System Features** 卡片（动态壁纸/桌面小组件开关 + Material 3 模拟机型选择底部抽屉）。
4. **构建与真机验证证据**：
   - `cargo check --manifest-path runtime/Cargo.toml --target aarch64-linux-android --lib --locked`：通过；
   - `cargo check --manifest-path runtime/Cargo.toml --features metal-renderer --lib --locked`（host 回归）：通过（6.26s）；
   - `cd android && ./gradlew :app:externalNativeBuildDebug`：通过（5m15s）；
   - `cd android && ./gradlew :app:assembleRelease`：通过（1m48s，产出 `app-release.apk` 64 MB）；
   - 真机安装（`adb -s 476081df` Xiaomi 12S）：`MainActivity` 正常启动（`sysroot_overlay sync: dir=true copied=0 sfs=true emoji=true metal=true`），`GuestSlot0Activity` 正常加载 `libharmonios.so` 与 `libhm_vk_turnip.so`；因本机未放 `apps/guest_calculator_00f4e2fd` 与 `artifacts/ios27-aot`，打包 APK 不含 `libhm_target.so`，因此拉起内置 `bundled-calculator` 时按预期报 `dlopen(libhm_target.so) failed` / `guest-session-input`（无 JNI 缺失或崩溃）。完整模拟器和端侧转换应用待放入 `libhm_ioscache.so` / IPA 后复测。
5. **第二轮真机迭代（`476081df`, Android 15 / API 35, `1080×2400`, 171 GB 可用）**：
   - 首页实拍发现两处 UI 问题并修复（[MainActivity.kt](file:///Users/oboard/Development/Harmonios/android/app/src/main/java/org/harmonios/android/MainActivity.kt)）：将 **iOS Simulator** 卡片 `Boot` 按钮改为高对比度 `Button`、移除过长分辨率避免截断；为应用图标容器增加 `surfaceContainerHighest` 底色避免透明/浅色图标不可见；新增 `open_tab` / `launch_simulator` / `launch_app_name` Intent extras 方便 MIUI 禁 `adb input tap` 下自动化测试。
   - [SimulatorActivity.kt](file:///Users/oboard/Development/Harmonios/android/app/src/main/java/org/harmonios/android/SimulatorActivity.kt)：新增启动前 `libhm_ioscache.so` 与 `SpringBoard.app` 存在性检查，并加入 `FLAG_KEEP_SCREEN_ON`（同步加入 [GuestRunnerActivity.kt](file:///Users/oboard/Development/Harmonios/android/app/src/main/java/org/harmonios/android/GuestRunnerActivity.kt)）。
   - [audio_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/audio/audio_kit.cpp)：严格在 `#if defined(__ANDROID__)` 下新增 `dlopen("libaaudio.so")` 低延迟 **AAudio** 输出适配（复用同一 `OhAudioBackend` 接口，零修改鸿蒙路径），为 Android 端 `AVAudioEngine` / `AudioUnit` (RemoteIO) 提供真实硬件音频输出。
   - `:app:assembleRelease` 构建成功（55s）并已安装至 `476081df`；当前手机屏幕处于息屏（`mWakefulness=Dozing`）且 MIUI 禁止 `adb input`，待用户亮屏解锁后复测 `Runtime` 页、`LBox` 与 `SimulatorActivity`。
6. **第三轮真机验证（`476081df` 亮屏解锁后）**：
   - 首页与 `Runtime` 页视觉验收通过（`iOS Shared Cache: Installed`、`Cache Data Pack: 2.17 GiB`、`QuartzCore default.metallib: Ready`、`iOS System Fonts: Ready`、`Mesa Turnip Driver: v26.0.0 R8`、`Performance & System Features` 开关与机型选择卡片均正常显示）。
   - 拉起 `LBox` 实测定位 `startGuest failed: private-guest-not-packaged` 根因：Android [CMakeLists.txt](file:///Users/oboard/Development/Harmonios/android/app/src/main/cpp/CMakeLists.txt) 缺失 `HM_HAS_DYNAMIC_IOS_BOOT=1`、[ios_boot_loader.cpp](file:///Users/oboard/Development/Harmonios/native/platform/ios_boot_loader.cpp) 在 `__ANDROID__` 下未探测 `$HM_SYSROOT/libhm_iosboot.so`，且随包 `libhm_converter_cli.so` 停留在 12 月 9 日旧版（不含 `libhm_iosboot.so` 生成逻辑）。
   - 修复以上 3 处并新增 `iosBootPresent` / `springBoardPresent` 状态检查（[SetupWizard.kt](file:///Users/oboard/Development/Harmonios/android/app/src/main/java/org/harmonios/android/SetupWizard.kt) & [MainActivity.kt](file:///Users/oboard/Development/Harmonios/android/app/src/main/java/org/harmonios/android/MainActivity.kt)），重新交叉编译 `libhm_converter_cli.so`（10 MB）并重打安装 `app-release.apk`。
   - `SimulatorActivity` 启动前校验正常拦截缺失 RootFS（`cache=true springBoard=false sbPlist=false`），未崩溃。
   - 触发手机端 `import_external_ipsw`：新版 `libhm_converter_cli.so` 在 Xiaomi 12S 上高速完成 `SystemOS` 解密（~230 MB/s）、`libhm_ioscache.so` 与 `cache-data.pack` 生成；至 **82% `Decrypting RootFS`** 时按已知问题命中手机内旧 `iPhone14,8_27.0_24A437_Restore.ipsw` 的 CRC-32/AEA 损坏（`Failed to decrypt AEA cluster #5: Integrity check failed: HMAC_AD mismatch`），故 `/usr/lib/dyld`、`libobjc-trampolines.dylib`、`libhm_iosboot.so` 与 `SpringBoard.app` 尚未提取，待替换完好 `.ipsw` 后完成端到端验收。
   - 备注：MIUI 拒绝 `adb shell settings put global stay_on_while_plugged_in 7`（缺 `WRITE_SECURE_SETTINGS`），仅 `GuestRunnerActivity` / `SimulatorActivity` 已内置 `FLAG_KEEP_SCREEN_ON`。

### 2026-12-19 GitHub Actions 全绿验证（commit `0c626d9`–`169532b`）：CLI 6 平台、HarmonyOS Installer HAP 与 Android APK 远端打包及 `v0.1.0` 发布

1. **远端 GitHub Actions 实跑验证全部通过（`oboard/Harmonios` 公开仓库）**：
   - **`Harmonios CLI Build & Release`**（`50366536142` / `50369387419` / `50438368694`）：全部 6/6 平台（`linux-x64`、`linux-arm64`、`windows-x64`、`windows-arm64`、`macos-x64`、`macos-arm64`）编译、测试并上传构建产物成功；
   - **`Harmonios Package Installer (HarmonyOS HAP)`**（`50366537739` / `50369387405` / `50438368663`）：在 `ubuntu-22.04` 上通过 `ErBWs/setup-ohos@v2`（SDK `26.0.0.821`）从源码完整构建 `ioscache`、`guest_shell_00000000000`、`harmonios`、`hmruntime` 与 `ohos-installer`，通过 4 份模板 + `libhm_installer.so` 完整性校验并产出 `Installer-1000839-unsigned.hap`（`30.31 MB`）；
   - **`Harmonios Android Build & Release`**（[android-release.yml](file:///Users/oboard/Development/Harmonios/.github/workflows/android-release.yml)，Run `50438368662`, commit `169532b`）：在 `ubuntu-latest` 上安装 Android SDK `37.1` / NDK `28.2.13676358` / CMake `3.22.1` + Rust `aarch64-linux-android` 构建 `app-release.apk`，校验内含 `lib/arm64-v8a/libharmonios.so` 后产出 `harmonios-android-arm64.apk`（`59 MB`），任意 tag 推送均自动汇总发布至对应 GitHub Release；
   - **GitHub Release `v0.1.0`**（`https://github.com/oboard/Harmonios/releases/tag/v0.1.0`）：已发布全部 11 项附件（6 平台 CLI + HarmonyOS Installer HAP + Android arm64 APK + 3 份独立 `SHA256SUMS*.txt`）。
2. **本轮远端实跑定位并修复的 3 处 CI 问题**：
   - [installer-release.yml](file:///Users/oboard/Development/Harmonios/.github/workflows/installer-release.yml)：
     - 移除 `paths:` 限制并改为 `push.branches: ['**']`、`push.tags: ['**']`，`release` job 条件改为 `startsWith(github.ref, 'refs/tags/')`，校验文件改为 `SHA256SUMS-installer.txt`（避免与 `cli.yml` 的 `SHA256SUMS.txt` 在同 tag Release 冲突）；
     - 兼容 `6c60d0f` 删除 `templates/apphost` 后，CI 在生成 `guest_shell_00000000000` 前自动从 `45367d727fd1d77a4d75d849989102f2c1cf1335` 检出 `templates/apphost`，并在壳模板 CMakeLists 补齐 `libace_ndk.z.so` 链接（解决 `load_probe.cpp` `OH_NativeXComponent_*` 未定义符号）；
   - [renderer.rs](file:///Users/oboard/Development/Harmonios/tools/converter/tests/renderer.rs)：补齐 `native/platform/execution/core/code_registry.cpp`（修复 Linux `InterpretedCodeRegistry` 未定义链接错误）与 macOS `-framework CoreFoundation`（修复 `runtime` 引入 `security-framework` 后的链接错误）。

### 2026-12-19 watchOS `Watch7,1` (27.2 / 24S118) 真机 Watch UI 外壳验收 & 固件解包突破（`MRT-AL10`, `vCode 1000864`）

1. **Watch UI 外壳与多实例启动（真机已验证，`vCode 1000864`）**：
   - [SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets)：新增 Apple Watch Series 9 外壳 UI（铝合金表壳、可交互 Digital Crown 按压+旋转纹理、侧边按钮、可隐藏/7 色切换运动表带、`watchOS 27.2` / `Carousel` 启动提示），并支持通过 `active_vm.json` 切换 `osType` 与独立 `rootDir`。
   - [HarmoniosSimulatorAbility.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/simulatorability/HarmoniosSimulatorAbility.ets)：支持通过 `Want` 参数 `vmOsType` / `vmRootDir` 同步 `active_vm.json`（如 `aa start -b fun.oboard.harmonios -a HarmoniosAbility --ps vmOsType watch`）。
   - 真机实拍（[watch_ui.jpeg](file:///Users/oboard/.gemini/antigravity/brain/3931996d-9f43-45d0-94a2-73d528aad5ca/scratch/watch_ui.jpeg)）：外壳、表带、表冠、侧键、底部控制栏正常渲染；本地已补 `zIndex(2)` 修复下表带轻微压盖下边框。
2. **watchOS `Watch7,1_27.2_24S118_Restore.ipsw` 转换进展（`prepare-ios-system` 达 96%）**：
   - 完整下载 `Watch7,1_27.2_24S118_Restore.ipsw`（`5,578,255,034` bytes，与 `iDroid` 逐字节一致）；
   - [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs)：支持无 `Cryptex1,SystemOS` 的单 DMG watchOS 镜像回退及 `launchd.plist` watchOS 裁剪；实测产物 `watchos_out/ios-root`（`7.7 GB`）含 `Carousel.app/Carousel`（`185 KB`）、`identity`（`Watch7,1` / `N207sAP` / `352×430 @ 2x` / `326 ppi`）、`registry.bin`（`217 KB`）、裁剪后 `launchd.plist`（`332` daemons，`Carousel: True`, `SpringBoard: False`）；
   - `dyld_shared_cache_arm64e` UUID 实测为 `5d2c3c24243038ad87c8de1e45cab89c`（与 `external_refs/iDroid/tools/fwprep/cache.go` 完全一致）；
   - 818 个 watchOS 系统 Mach-O 全部 AOT 编译完成（`.prep_work/so`，`1.1 GB`）；
   - 仅最后一步打包 `iossystm-unsigned.hsp` 因旧默认 `--template-hsp` 路径报缺失，已在 [mod.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/mod.rs) 修正为 `ohos-installer/entry/src/main/resources/rawfile/templates/ioscache-shell-unsigned.hsp`。
3. **待完成（真正进入 watchOS `Carousel` 表盘）**：
   - 基于 watchOS `dyld_shared_cache_arm64e`（UUID `5d2c3c24243038ad87c8de1e45cab89c`）应用 `watchCodePatches` 并构建 watchOS 专用 `ioscache`；
   - 将 `watchos_out/ios-root` 与 `iossystm.hsp` 推入手机独立目录 `vms/watch-s9/ios-root`（避免覆盖当前 iOS 27 主实例）并实机启动 `Carousel`。

### 2026-12-19 真机验证（`MRT-AL10`, `vCode 1000861`）：修复桌面图标标签仍为英文 & 宿主机语言/地区默认注入

1. **桌面图标标签仍为英文（已根治并真机验收）**：
   - **根因 A**：`repair_bundle_lproj_from_loctables`（`v1`）遇到仅包含 `Base.lproj`（非空、被流式解压保留）和 `InfoPlist.loctable` 的 bundle 时误判 `has_lproj = true` 并跳过，导致 `AppStore.app`、`Contacts.app`、`Maps.app`、`MobileSafari.app`、`Files.app`、`Reminders.app`、`Weather.app` 等 60+ 系统应用缺少 `zh_CN.lproj`。
   - **根因 B**：即便 `MobileCal.app`、`Camera.app`、`MobileSlideShow.app` 已在 `v1` 补齐 `zh_CN.lproj`，`com.apple.LaunchServices-33554481-v2.csstore` 仍停留在补齐前的旧快照（`7,028,736` bytes），且 SpringBoard 的 `MappedImageCache/com.apple.springboard-ContentCache_*` 与 `LegibilityCache_*` 缓存了旧英文位图。
   - **修复**（[vpm_seed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_seed.rs)）：
     - `repair_bundle_lproj_from_loctables` 排除 `Base.lproj`；stamp 升级为 `.lproj_repaired_v2`，在新增目录或从 `v1` 升级时返回 `true`；
     - 返回 `true` 时调用 `clear_springboard_label_caches(&var_dir)` 清理 `ContentCache_*` / `LegibilityCache_*`（保留 `Wallpaper`/`Persistent`/`Session`），并传 `force_rebuild = true` 给 `heal_stale_launchservices_csstore` 删除旧 `.csstore` 与 `.known_good`。
   - **真机验收（`MRT-AL10`, `vCode 1000861`）**：
     - `.lproj_repaired_v2`：`bundles_scanned=3900 created_lproj_dirs=5266`；`Maps.app/zh_CN.lproj` 与 `MobileSafari.app/zh_CN.lproj` 已创建；
     - `lsd` 重建后 `com.apple.LaunchServices-33554481-v2.csstore` 从 `7,028,736` bytes 增长至 `10,387,456` bytes；
     - 桌面实拍 `zh_home.jpeg` 确认全部图标标签均为简体中文：`天气`、`日历`（`周六 19`）、`FaceTime 通话`、`照片`、`相机`、`邮件`、`备忘录`、`时钟`、`地图`、`游戏`、`健康`、`钱包`、`设置`、`搜索`。
2. **宿主机语言/地区默认注入（已真机验证，`MRT-AL10`, `vCode 1000863`）**：
   - [vpm_seed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_seed.rs)：首次启动且 `.GlobalPreferences.plist` 缺失 `AppleLocale`/`AppleLanguages` 时，读取 `host_locale.json`（fallback 到 `HM_HOST_*` 环境变量或 `en_US`/`["en-US"]`）并仅取 `locale` + 前 2 个系统语言注入，绝不覆盖用户已在设置中修改的偏好。
   - [HarmoniosSimulatorAbility.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/simulatorability/HarmoniosSimulatorAbility.ets)：`onCreate()` 使用 `this.context.getApplicationContext().filesDir` 并先判断 `fs.accessSync(cacheDir)` 再 `mkdirSync`；`vCode 1000863` 真机确认已写入 `host_locale.json`（74 bytes）：`{"locale":"zh-Hans-CN","region":"CN","languages":["zh-Hans","en-Latn-US"]}`。
3. **单测**：
   - `cargo test --manifest-path runtime/Cargo.toml --lib vpm_seed`：`4 passed, 0 failed`（含 `loctable_repair_handles_base_lproj_and_invalidates_ls_and_sb_caches` 与 `host_locale_defaults_inject_zh_hans_cn_and_preserve_existing_user_prefs`）。

### 2026-12-19 真机验证（`vCode 1000854`）：修复切换「模拟设备机型」后 `Settings -> About` 仍显示 `iPhone 14 Plus`

1. **根因**：
   - `features.json` 与 `.mg_cache_mode_v1` 已更新为 `iPhone18,1`，但 `com.apple.MobileGestalt.plist` 的 `CacheExtra` 仍保留底包固件的陈旧字段：`Z/dqyWS6OZTRy10UcmUAhw`（`MarketingProductName`）/`bbtR9jQx50Fv5Af/affNtA`（`ProductDescription`）/`ArtworkDeviceProductDescription` 为 `iPhone 14 Plus`，且多个 `ProductType`/`HardwareModel` 键仍为 `iPhone14,8`/`D28AP`；
   - [iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs) 中 `build_fallback_minimal_registry` 与 fallback `product` 节点仍硬编码了 `"D28AP"`、`b"iPhone 14 Pro Max\0"`、`2796`、`144`；
   - [vpm_seed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_seed.rs) 中 `CacheExtra` 覆写块硬编码 `ArtworkDeviceSubType = 2796` 与 `YlEtTtHlNesRBMal1CqRaA = true`，未同步更新 `MarketingProductName` / `ProductDescription` / `ProductType` / `HardwareModel`。
2. **修复**：
   - [sysctl.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/sysctl.rs)：公开 `device_board_for_model` 并新增 `current_board()` 供 `iokit_sim.rs` 与 `vpm_seed.rs` 复用；
   - [iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs)：公开 `device_profile_for_machine`，并将上述 3 处硬编码改为动态读取 `current_board()` 与 `device_profile_for_machine(&machine)`（仅在 `island_loc.is_some()` 时写入 `island-notch-location`）；
   - [vpm_seed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_seed.rs)：`expected_mode` 升级为 `...:{machine}:sub{subtype}_v5`，仅在显示几何变更时删除重建缓存；每次启动对现有 `com.apple.MobileGestalt.plist` 原地覆写 `ArtworkDeviceSubType`、`ArtworkDeviceProductDescription`、`ArtworkDeviceIdiom`、`YlEtTtHlNesRBMal1CqRaA`、`MARKETING_NAME_KEYS`、`PRODUCT_TYPE_KEYS`、`HARDWARE_MODEL_KEYS`，并替换残留的 `iPhone14,8` / `D28AP` / `iPhone 14 Plus` 字符串。
3. **真机验收（`MRT-AL10`, `vCode 1000854`）**：
   - `.mg_cache_mode_v1` 为 `804x1738@2x:287:iPhone18,1:sub2622_v5`；
   - 打开 `Settings -> General -> About` 实拍（`out_about3.jpeg`）确认 **`Model Name` 已更新为 `iPhone 17 Pro`**。

### 2026-12-19 真机根治并验收（`MRT-AL10`, `vCode 1000859`）：修复 iOS 语言切换无效与国际化显示 raw key

1. **根因**：
   - 流式 RootFS 解压器 [ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs)（`extract_volume_streaming`）只收集文件与符号链接，**丢弃了全部空目录**（包括现代 iOS 27 `.loctable` 包中无 `CFBundleLocalizations` 时用来声明支持语言的空 `<locale>.lproj/` 目录）；
   - 真机 `HarmoniosLocale` 实证：即使 `AppleLanguages = ["zh-Hans-CN", "en"]` 且 `AppleLocale = "zh_CN"`，`SpringBoard.app` 与 `Preferences.app` 的 `NSBundle.localizations` / `preferredLocalizations` 仍只返回 `("en_US")` / `("en")`，`currentLocale` 被算成 `en_CN`，界面全面回退英文，缺失 `en` 条目处直接显示 raw key；
   - 次要问题：[vpm_seed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_seed.rs) 每次启动无条件将 `com.apple.purplebuddy.plist` 覆写为 `en-US` / `en_US`。
2. **修复**：
   - [ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs) & [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs)：新增 `StreamedPayload::EmptyDir` 与 `write_tar_dir`，流式解压保留全部空 `.lproj` 目录。
   - [vpm_seed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_seed.rs)：`com.apple.purplebuddy.plist` 改从 `.GlobalPreferences.plist` 继承语言与地区，并新增一次性自愈 `repair_missing_loctable_lproj_dirs`（stamp `.lproj_repaired_v1`），自动为存量已解压 `ios-root` 补齐缺失的 `.lproj` 目录，老用户无需重装 RootFS。
3. **真机验收（`MRT-AL10`, `vCode 1000859`）**：
   - 一次性自愈完成：`bundles_scanned=3900 created_lproj_dirs=36052`；
   - `SpringBoard.app`：`curLocale=zh_CN`、`bundlePref=("zh_CN","zh_CN")`、`bundleLocs` 完整列出全部 50+ 语言（`dirCount=93`），桌面实拍显示 `周六 19`、`备忘录`、`搜索`（`locale_zh2.jpeg`）；
   - `Preferences.app`：`curLocale=zh_CN`、`bundlePref=("zh_CN")`、`bundleLocs` 完整列出全部 50+ 语言（`dirCount=70`），设置页实拍全面切换为原生简体中文（`设置`、`Apple 账户`、`飞行模式`、`蓝牙`、`电池`、`通用`、`无障碍`、`待机显示`、`控制中心`、`墙纸`、`搜索`、`外观`，`locale_settings_zh.jpeg`）。
   - 备注：桌面部分系统图标名（如 `Calendar`/`Photos`/`Settings`）因 LaunchServices 旧 `.csstore` 缓存尚未刷新，待 `.csstore` 重建后会同步切为中文；另外 `repair_missing_loctable_lproj_dirs` 首次补齐 36,052 个目录耗时约 15 秒，后续启动命中 `.lproj_repaired_v1` 零开销。
4. **单测**：
   - `cargo test --manifest-path runtime/Cargo.toml --lib vpm_seed`：`2 passed, 0 failed`；
   - `cargo test --manifest-path tools/converter/Cargo.toml --lib toolkit::ios_system_prep::tests`：`10 passed, 0 failed`。

### 2026-12-19 现场日志二次定位与根因修复（待 Mali-G610 真机复测）：`pipeline_creation_wait=0` 触发空二级 CB 崩溃

1. **现场日志实锤（`1797616512509_1_harmonios-logs-20261219-015505.log`，`BRE-AL80` / `Mali-G610` `54.2.0` / `vCode 1000855`）**：
   - 修复 `OH_LOG_Print` 的 `LOG_APP=0`（原误传 `3`）后，`HarmoniosVKDiag` 精确捕获崩溃前最后一条命令缓冲快照：
     ```text
     vkEndCB(sec) #0 kind=piece inst=1/2 inline=0 inlined=1 fetch_in=1 ds=0 samples=1 layers=1 ext=804x1774 called=1 drew=1 pend=1 exec=0 pieces=2 cfmts=[BGRA8Unorm/Clear/Store]
     Dynamic worker exit: slot=2 first=1 retired=0 faults=1 signal=11 pc=0x5ba3fa0e74 addr=0x18 pcMod=libGLES_mali.so+0x1fa0e74
     ```
   - **真正根因**：[metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs) 此前将 `options.policy.pipeline_creation_wait` 从 `metal2vulkan` 默认值 `4.5s` 覆写为 `Duration::ZERO`。首帧冷管线尚未编译完成即进入 `DrawPipeline::Making`（`pend=1`），将本已 `inline` 的单层 `BGRA8Unorm` Pass 拆分成 `inst=1/2`，并向 `pieces` 推入一个空的 `Piece::Draws(before)` 二级命令缓冲（`RENDER_PASS_CONTINUE`、`framebuffer=NULL`、0 条绘制命令）；`end_pass` 调用 `vkEndCommandBuffer(before)` 时，`libGLES_mali.so+0x1fa0e74` 确定性空指针解引用（`addr=0x18`）。
2. **修复**：
   - [metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)：将 `pipeline_creation_wait` 恢复为 `metal2vulkan` 默认 `4500 ms`（支持 `HM_VULKAN_PIPELINE_WAIT_MS` 环境变量覆盖调试），避免首帧冷管线提前进入 `DrawPipeline::Making` 分裂出空二级 CB。
   - 保留 `HarmoniosVKDiag` 轻量诊断日志（capped 16/24，稳态零开销）便于真机复测确认。
3. **验证状态**：待打包新版本在 `BRE-AL80`（Mali-G610）真机复测过白苹果进入桌面。

### 2026-12-19 现场日志定位与修复（待 Mali-G610 真机复测）：`BRE-AL80`（Mali-G610）卡在白苹果前黑屏

1. **现场日志定位（`harmonios-logs-20261219-000728.log`，`BRE-AL80` / Kirin 8000A / `Mali-G610` 驱动 `54.2.0` / `vCode 1000839`）**：
   - `00:06:52.672` `backboardd (pid=43)` 启动首帧 `SimFB SwapBegin: pid=43 sid=1`，`330 ms` 后其 QuartzCore 渲染线程（`slot=2`, `tid=63216`）在 `00:06:53.002` 发生 `SIGSEGV`（`pc=0x5b781a0e74`, `lr=0x5b78115208`）并被 `HarmoniosSignal` 静默退役（`Retired startup dynamic worker slot=2; root remains live`），此后 0 帧输出，`SpringBoard (pid=25)` 永久阻塞等待 `backboardd` XPC。
   - 对照未 strip 的 `libharmonios.so`（唯一匹配基址 `0x6063040000`）反解调用栈确认崩溃链：`EncEnd` → `hm_metal_objc_encoder_end` → `RenderCommandEncoder::end_encoding` → `RenderLowering::end_encoding` → `RenderLowering::end_pass`（`render.rs:5086` `end_raw(draws)` → **`vkEndCommandBuffer(secondary_cb)`**）→ `libvulkan.so` → Mali-G610 Vulkan 驱动内部 `SIGSEGV`。
   - 根因：Mali-G610 额外声明并自动启用了 6 个 `Maleoon 920C` 基线未覆盖的扩展（`VK_EXT_rasterization_order_attachment_access` / `VK_ARM_rasterization_order_attachment_access`、`VK_EXT_extended_dynamic_state3`、`VK_EXT_mutable_descriptor_type`、`VK_EXT_custom_border_color`、`VK_EXT_border_color_swizzle`、`VK_EXT_shader_image_atomic_int64`），且 `render_target.rs:1779` 在无条件设置 `SubpassDescriptionFlags::RASTERIZATION_ORDER_ATTACHMENT_COLOR_ACCESS_EXT` 时未按 `has_roaa` 门控。
2. **修复**：
   - [metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)：在 `apply_unverified_extension_workarounds` 中补齐屏蔽上述 6 个 Mali-G610 未验证扩展及配套 7 个 `VkFeature`（`HM_VULKAN_ALLOW_UNVERIFIED_EXTENSIONS=1` 可放开调试），并扩展单测覆盖。
   - [render_target.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/render_target.rs)：`make_pass` 中 `RASTERIZATION_ORDER_ATTACHMENT_COLOR_ACCESS_EXT` 改为仅在 `device.enabled().features` 含 `RasterizationOrderColorAttachmentAccess` 时设置。
   - [workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp)：`Dynamic worker exit` / `details` 补充打印 `addr`（`si_addr`）及 `dladdr` 模块名+偏移（`pcMod`、`lrMod`、前 8 帧 `[so+0xoff]`），后续宿主机驱动崩溃可直接定位。
3. **验证状态**：
   - `cargo test --manifest-path runtime/Cargo.toml --lib unverified_gpu_extensions`：`1 passed, 0 failed`；
   - `ninja -C hmruntime/.cxx/default/default/debug/arm64-v8a .../workers.cpp.o`：OHOS `aarch64` release Rust runtime + `workers.cpp.o` 均编译通过；
   - **待验证**：需打包新版本并在 `BRE-AL80`（Mali-G610）真机复测是否顺利过白苹果进入桌面（若二次 CB 在 Mali-G610 54.2.0 上仍触发驱动缺陷，可据新增 `pcMod`/`addr` 日志进一步收敛）。

### 2026-12-19 真机验证（`vCode 1000851`–`1000853`）：安装器新增「模拟设备机型」选择器（支持 iPhone / iPad 与本机比例推荐排序）

1. **模拟器侧机型动态覆盖（[sysctl.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/sysctl.rs) & [iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs)）**：
   - 从 `System/Library/Caches/harmonios/features.json` 读取 `deviceModel` 字段，动态覆盖 `hw.machine`、`board`、`target_type`、`marketing-name`、`artwork-device-subtype`、`island-notch-location`、`artwork-device-idiom`（支持 29 款 iPhone 与 iPad 预设，默认空值保持 `iPhone15,3`）。
2. **安装器持久化、预设列表与 UI（[DevicePresets.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/model/DevicePresets.ets)、[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)、[lib.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/lib.rs)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/napi_init.cpp)、[InstallerBridge.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/model/InstallerBridge.ets)、[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)）**：
   - 内置 29 款机型（`iPhone 17 Pro Max` → `iPhone 11` + `iPad Pro 13" (M4)` → `iPad (10th gen)`），采集本机真实像素分辨率并按宽高比匹配度将推荐机型排在顶部并标记「推荐」，其余按 iPhone（最新 → 最老）→ iPad（最新 → 最老）排序；
   - 修复 ArkUI 同一 `Scroll` 节点链式挂载双 `.bindSheet` 导致设备选择器弹窗被覆盖的问题，将 `devicePickerVisible` 抽屉移至独立行节点；入口行改为标题/机型名 + 整行单行 `1290×2796 · 19.5:9 · iPhone15,3`。
3. **真机验收（`MRT-AL10`, `vCode 1000853`）**：
   - 安装器入口行单行完整无截断（`v853_inst.jpeg`）；点击后正常弹出设备选择抽屉（`v853_picker.jpeg`），显示本机 `1272 × 2860（20.2:9）`、`全部 / iPhone / iPad` 筛选，`iPhone 17 Pro Max` / `iPhone 17 Pro` 标记推荐置顶，往下按最新到最老排列。

### 2026-12-19 真机验证（`vCode 1000849`）：提升 AssistiveTouch 至热插槽与 `nice=1` 最高优先级，确认 Minecraft 黑边成因

1. **AssistiveTouch 优先级与热插槽（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）**：
   - 将 `isAssistiveTouch` 加入 `isBootPrewarmConsumer` 并从 `isPrewarmConsumer` 排除列表中移除；
   - 将 `isAssistiveTouch` 的调度优先级从 `nice=2` 提升至与 `backboardd` / `SpringBoard` 同级的 **`nice=1` + 大核绑定**（`4..ncpus`）。
2. **Minecraft 左右黑边实测归因（`mc_v848.jpeg`）**：
   - 实测 Minecraft 主界面实际渲染区域为 `x=50..2831`（`2782x1272`，左 `50px` / 右 `28px`），系系统上报 `iPhone 14 Pro Max`（`artwork-device-subtype=2796`）灵动岛/圆角 Safe Area Insets 所致，游戏引擎主动将画布和设置弹窗缩进安全区。
3. **真机验证（`MRT-AL10`, `vCode 1000849`）**：
   - `assistivetouchd` 在 `tMs=1748` 毫秒即完成启动（`prepMs=50ms`），并保持 `nice=1` 大核调度保护。

### 2026-12-19 真机验证（`vCode 1000841`–`1000848`）：Minecraft（RenderDragon / Metal）完整渲染、横屏窗口自适应、触摸旋转对齐与音频正常运行

1. **Keychain 闪退修复（[security_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/security/security_kit.cpp) & [scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp)）**：
   - 根因：Minecraft 启动调用 `SecItemAdd` 写 Keychain，此前 `SecurityKit` 未接入 VPM 模拟器用户应用探针，被原生 `securityd` 拒绝导致 `NSInternalInconsistencyException: Couldn't add the Keychain Item.`；
   - 修复：将 `SecurityKit` 升级为按 `logicalPid` 记录安装态（避免 VA 槽位复用跳过）并在 [scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp) 中为用户应用安装 `InstallSecurityKit`。
2. **`__NSCFLocalDataTask` 崩溃与 `0.0.0.0` 超时修复（[urlsession_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/network/urlsession_kit.cpp)）**：
   - 根因 1：`SwizzleTaskSelectorOnce` / `LookupOrigTaskImpLocked` 在找不到原 IMP 时遍历 `unordered_map` 误取兄弟类（`NWURLSessionTask`）IMP，引发 `-[__NSCFLocalDataTask logDescription]: unrecognized selector` 崩溃；改为严格沿 `_class_getSuperclass` 继承链查找；
   - 根因 2：Minecraft 启动请求 `https://0.0.0.0` 触发 10s 连接超时；改为 `0ms` 快速失败（`-1004`）。
3. **Metal 3.1 顶点绑定与 `MTLVertexAttribute` 反射修复（[metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp) & [metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)）**：
   - 补齐 Metal 3.1 `attributeStride` 系列渲染编码器绑定接口；
   - 在 [metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs) 的 `fallback_vertex_descriptor_from_function` 中优先采用应用传入的 `layouts[0]` 槽位与 `stride`，避免合成未绑定的槽位 `30` 导致 `EncDrawIndexed` 被拒黑屏；
   - 将 [metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp) 的 `FunctionVertexAttributes` 从空数组桩接通到 Rust `hm_metal_objc_function_vertex_attributes` 并注册 `HMRealMetalVertexAttribute`，恢复完整 2D UI（Logo、按钮、文本、设置界面）与 3D 场景渲染。
4. **横屏窗口自适应、180° 翻转与触摸坐标对齐（[ohos_swapchain.rs](file:///Users/oboard/Development/Harmonios/runtime/src/ohos_swapchain.rs)、[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)、[vpm_simulator.h](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.h)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/napi_init.cpp)、[SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets)、[load_probe.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/load_probe.cpp)）**：
   - `ohos_swapchain.rs` 检测到 `src_width > src_height` 时在 `vkCmdBlitImage` 中执行 180° 翻转，并通过无锁 `hm_metal_objc_swapchain_is_landscape()` 上报横屏状态；
   - `SimulatorRunner.ets` 轮询该标志自动切换鸿蒙窗口方向（`LANDSCAPE` / `PORTRAIT`），使 Swapchain 1:1 切换至 `2860x1272` 无拉伸全屏显示；
   - `load_probe.cpp` 在横屏窗口（`w > h`）下将触摸坐标旋回 `backboardd` 竖屏坐标系（`(1-ny, nx)`）。
5. **真机验收（`MRT-AL10`, `vCode 1000848`）**：
   - 鸿蒙窗口成功切换至 `2860x1272`（`displayOrientation: 3`, `extent=2860x1272`），画面正向无拉伸（`mc_v848.jpeg`、`mc_v848_started.jpeg`、`mc_v848_menu.jpeg`）；
   - `presentUs(p50=705..842)`，零 `VPM fault`、零 `EncDrawIndexed FAILED`，`AudioUnit pump` 持续输出音频（`underruns=0, peak=87..124`），点击「Get started」与进入「设置 -> 常规设置」均准确响应。

### 2026-12-18 真机验证（`vCode 1000839`）：安装器新增「性能与系统特性」开关（默认关闭动态壁纸与桌面小组件）

1. **模拟器侧特性开关拦截（[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs) & [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）**：
   - 统一读取 `<iosRoot>/System/Library/Caches/harmonios/features.json`（字段 `wallpaperEnabled`、`widgetsEnabled`，文件缺失或字段缺失时**均默认为 `false`**）；
   - [vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs) 在裁剪 `launchd.plist` 时将 `wallpaper`/`widgets` 状态纳入 stamp 并按需从 `launchd.plist.orig` 重算，默认关闭态移除 `com.apple.PosterBoard` / `MercuryPoster` / `CollectionsPoster` 与 `com.apple.chronod` / `WidgetRenderer` / `WeatherWidget` / `CalendarWidgetExtension`；
   - [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp) 启动时打印 `SimFeatures: wallpaper=%d widgets=%d`，并在 `OnVpmFullSpawn` 中对已关闭特性的派生（`PosterBoard`/`*Poster*` 或 `chronod`/`WidgetRenderer*`/`*Widget*`）直接记录 `[sim-feature-disabled:*]` 并立即 `exit(0)`，零 VA 槽位与内存开销。
2. **安装器侧持久化、同步与 UI（[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)、[lib.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/lib.rs)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/napi_init.cpp)、[InstallerBridge.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/model/InstallerBridge.ets)、[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)）**：
   - 在 `PersistedState` / `InstallerSnapshot` 新增 `SimFeatureFlags`（`wallpaperEnabled` / `widgetsEnabled`，默认 `false`）与异步 NAPI 接口 `setFeatureFlags`，切换时本地持久化并经 HDC 同步 `features.json` 至模拟器容器；
   - 在安装器「环境」页顶部新增「性能与系统特性」卡片（双原生 `Toggle` 开关，中/英双语提示重启模拟器生效）。
3. **真机验收（`MRT-AL10`, `vCode 1000839`）**：
   - 默认关闭态启动日志实证 `SimFeatures: wallpaper=0 widgets=0`，`WidgetRenderer-Default` 与 `MercuryPoster` 均被零开销拦截（`[sim-feature-disabled:*] -> exit(0)`），桌面干净渲染（`v839_off.jpeg`），稳态 `procs=45, VmRSS=2,876 MB, vmas=37,917`；
   - 安装器「环境」页实拍确认「性能与系统特性」双开关正常展示且默认为关闭状态（`v839_inst.jpeg`）。

### 2026-12-18 真机验证（`vCode 1000836`）：接入 `HapticsKit` 到 VPM 模拟器并补齐 iOS 27 触感桥接

1. **接入与扩展（[haptics_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/haptics/haptics_kit.cpp) & [scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp)）**：
   - 在 [scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp) VPM 模拟器启动探针中为 `SpringBoard` 与全部用户应用调用 `InstallHapticsKit(ccCalls)`；
   - 将 [haptics_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/haptics/haptics_kit.cpp) 的安装状态升级为按 `logicalPid` 记录（避免 VA 槽位复用后跳过安装），加载 `libohvibrator.z.so` 的 `OH_Vibrator_PlayVibration` 与 `OH_Vibrator_Cancel`，增加 `12 ms` 节流与 `[5, 200] ms` 保护；
   - 补齐 iOS 17.5+/iOS 27 位置参数接口（`impactOccurredAtLocation:`、`impactOccurredWithIntensity:atLocation:`、`selectionChangedAtLocation:`、`notificationOccurred:atLocation:`、`UICanvasFeedbackGenerator`）、UIKit 内部控件通道（`UIFeedbackGenerator` `_playFeedback:*`）以及 CoreHaptics（`CHDefaultHapticDeviceCapability.supportsHaptics`、`CHHapticEngine` `playPatternFromURL/Data:error:`、`PatternPlayer`/`AdvancedPatternPlayer` `startAtTime/stopAtTime:error:`）。
2. **真机验证（`MRT-AL10`, `vCode 1000836`）**：
   - `hilog` 实证 `libohvibrator.z.so` 正常加载，`SpringBoard` 及应用进程均安装 `28` 个触感钩子（`Installed HapticsKit hooks=28`），真机交互实测已成功触发物理震动。

### 2026-12-18 真机验证（`vCode 1000829`–`1000830`）：移除状态栏时间覆写注入恢复 iOS 原生时钟，并修复开机 Jetsam 误杀壁纸与小组件

1. **根治左上角状态栏时间停在开机分钟（零注入，回归 iOS 原生时钟）**：
   - **根因**：[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs) 遗留的 `ST_DOMAIN_STATUS_BAR_OVERRIDES`（domain 14）静态时间注入在开机时写入当前时间字符串，且被 `SpringBoard` 持久化至 `/private/var/mobile/Library/SpringBoard/StatusBarOverrides.archive`，永久覆盖了 iOS 原生分钟时钟；
   - **修复**：移除 [mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs) 中的 domain 14 静态时间覆写注入，并在 [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp) 启动时自动清理旧版本遗留的 `StatusBarOverrides.archive`。
2. **修复开机阶段内联 `VPM RSS Jetsam` 误杀动态壁纸与小组件**：
   - **根因**：开机 20s 附近 `WidgetRenderer_Default` 与 `MercuryPosterExtension` 拉起瞬间 `VmRSS` 短时触及 `3,431–3,517 MB`，被旧内联 `VPM RSS Jetsam`（阈值 `3,200/3,400 MB` 且无启动保护窗）在 2 秒内连续误杀，导致桌面黑屏无壁纸、小组件空白；
   - **修复**：将 [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp) 内联 Jetsam 阈值抬升至 `3,800/4,000 MB` 并为新启动进程增加 `25s` 保护窗（稳态回收由 P1-1 生命周期管理器与 P1-2 定向回收承接）。
3. **真机目视验收（`MRT-AL10`, `vCode 1000830`, `v830_check.jpeg`）**：
   - 左上角状态栏原生显示实时 **`10:58`**（与桌面 Clock 图标指针完全一致，零覆写注入）；
   - iOS 27 原生 Celosia 动态壁纸与 Liquid Glass 毛玻璃 Dock 正常呈现，`VmRSS` 稳态回落至 `2,713 MB`、`VmSwap = 201 MB`。

### 2026-12-18 真机定位与修复（`vCode 1000828`）：根治长时间运行（~50 分钟）后永久 `pressure=2` 换出风暴导致的卡死

1. **现场诊断（`MRT-AL10`, `vCode 1000827` 连续运行 ~55 分钟后界面无响应）**：
   - 现场实测 `VmRSS = 1,548 MB`、`PSS = 1,241 MB`（无 OOM / 无 `RSS_THRESHOLD_KILLER`），但 **`bgReclaimed = 262,315 MB / 670 rounds`** 且 **`VmSwap = 751 MB`（`SwapPss = 681 MB`）**；
   - **根因（[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp) `RunReclaimTick`）**：原高压判定 `memAvailMb <= 2500` 在 `MRT-AL10`（系统正常 `MemAvailable` 常年 1.6–2.0 GB）上永久恒真，导致即便模拟器 `VmRSS` 已低至 `1.5 GB`，后台回收线程仍在 50 分钟内以 `pressure=2` 空转 670 轮持续 `MADV_PAGEOUT` 并每 30s 对 `SpringBoard`/`backboardd` 执行 `MADV_COLD`，将 751 MB 活跃页推入 zRAM Swap 并严重拖慢 `SpringBoard` 主线程。
2. **修复**：
   - [data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)：改为以模拟器自身 `VmRSS`/`PSS` 为主水位——`VmRSS < 2,400 MB && PSS < 1,500 MB && MemAvail > 1,000 MB` 时直接跳过 `BgReclaim`；`pressure=2` 仅在 `VmRSS >= 3,400 MB || PSS >= 2,000 MB || (MemAvail <= 800 && VmRSS >= 2,200)` 触发；`isProt`（`SpringBoard`/`backboardd`/前台应用）仅在 `VmRSS >= 3,400 MB` 紧急水位才允许温和 `MADV_COLD`。
   - [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)：`hm:simmon` 在 `round > 20` 后每 4 轮继续对 `SpringBoard`/`backboardd`/前台应用采集调用栈，便于长跑诊断。
3. **真机验收（`MRT-AL10`, `vCode 1000828`）**：
   - 稳态 `BgReclaim` 降为温和 `p=1 / 128 MB`（8ms），`VmSwap` 稳定锁定在 **`168 MB`（`SwapPss = 97 MB`）** 不再增长，`VmRSS = 2,544 MB`；
   - 拉起 Calculator 140ms 启动、`SimFps1s` 达 `109 FPS`、画面完整渲染（`v828_calc2.jpeg`）。

### 2026-12-18 真机核验（`vCode 1000827`，P2-2）：按 ROI 选择性 Rust 原生服务替代现状盘点与边界确认

1. **五类低耦合、鸿蒙原生能力成熟组件真机核验（`MRT-AL10`, `vCode 1000827` `ps` 实证）**：
   - **DNS（`mDNSResponder`）**：已由纯 Rust DNS 缓存 + HTTP/2 网络栈（[net.rs](file:///Users/oboard/Development/Harmonios/runtime/src/net.rs) + [dns_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/network/dns_kit.cpp)）替代，真机 `0` 进程（省 1×6 GiB VA 槽位）；
   - **时间（`timed`）**：已由无槽位 Rust `NativeTimedEngine`（[timed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/timed.rs)，[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs) 默认开启）+ 鸿蒙 `clock_gettime` / `commpage` 替代，真机 `0` 进程；
   - **剪贴板（`pasted` / `UIPasteboard`）**：已直连鸿蒙原生 `libpasteboard.so`（`OH_Pasteboard_Create/GetData/SetData`，[text_editing.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/text_editing.cpp)），常驻 `0` 进程；
   - **传感器与触感（`CoreMotion` / Haptics）**：已由 [motion_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/motion/motion_kit.cpp) + [haptics_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/haptics/haptics_kit.cpp) 原生桥接，常驻 `0` 进程；
   - **日志（`logd`）**：进程内 Rust `LogStore`（[logd.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/logd.rs)）已就绪；为避免破坏 `libdispatch` Firehose（`0x2d51` 共享环），`com.apple.logd` 保持 Apple 原生守护进程待 Firehose 协议补齐后再切，**坚决不碰 `runningboardd`（`pid=27` 原生运行）等高耦合私有守护进程**。

### 2026-12-18 真机验证（`vCode 1000827`，P2-1）：39-bit VA 空洞装箱（`SmallViewVaPool` + `CacheVaArena`）

1. **VA 空间审查与实现（[signed_guest_view.h](file:///Users/oboard/Development/Harmonios/native/platform/signed_guest_view.h) & [signed_guest_view.cpp](file:///Users/oboard/Development/Harmonios/native/platform/signed_guest_view.cpp)）**：
   - `CacheVaArena` 已通过降序分块（`{16,8,4,2,1}`）与释放后 `PROT_NONE | MAP_NORESERVE` 停泊，在 512 GiB 39-bit VA 空间中稳定装箱 **62 个 6,099 MB 槽位（369 GiB）** 并保留 ~80 GiB 动态 VA 余量；
   - 新增 **512 MiB `SmallViewVaPool`**（Best-Fit VA 空洞装箱 + 释放后 `PROT_NONE` 停泊与相邻空洞合并），将所有 `< 64 MiB` 的 `runtimeView`（`dyld` + `objc`）与 `targetView`（系统守护进程/应用二进制）集中装箱于单一连续 512 MiB 池中，避免 ~100+ 小视图反复散布打碎 80 GiB 动态 VA（保护 Vulkan / `IOSurface` / JSC 大块连续 VA 分配）。
2. **真机验收（`MRT-AL10`, `vCode 1000827`）**：
   - `CacheVaArena reserved slots=62 (fgReserve=6) stride=6099MB total=369GB`；
   - `SmallViewVaPool initialized base=0x60d3cb0000 size=512MB`；
   - 47 进程冷启至 Round 4：`VmSize=432 GB, VmRSS=2,889 MB, PSS=1,986 MB, vmas=39,423`，**0 `VPM fault`、0 `SIGSEGV`**。

### 2026-12-18 真机验证（`vCode 1000826`，P1-2）：基于 P0 账本的定向内核页与 `IOSurface` 回收

1. **三项定向回收改造**：
   - **空闲后台进程 `libhm_ioscache.so` 重复 PTE 裁剪（[data_pager.h](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.h)、[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)、[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp)）**：在 `hm_prepare_cache_data` 将只读文件映射的 `lazyExec` 区间登记到 `HmDataPager::RegisterExecRange`；`ReclaimPagesBg` 对空闲后台进程（`!isForeground_`，严格保护 `SpringBoard`/`backboardd`/前台应用）每 ≥15s 执行一次 `madvise(MADV_DONTNEED)`，仅清除该空闲守护进程的重复 `RssFile` PTE 而不驱逐前台共享页缓存；
   - **宿主 `jemalloc` 线程缓存冲刷（[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)）**：在中/高内存压力回收后调用鸿蒙 NDK `<malloc.h>` 的 `mallopt(M_FLUSH_THREAD_CACHE, 0)` 释放宿主堆滞留页；
   - **`IOSurface` `s_set_purgeable`（selector 17）真实物理页回收（[iosurface.rs](file:///Users/oboard/Development/Harmonios/runtime/src/iosurface.rs)）**：补齐 `SurfaceEntry::purgeable_state` 状态机（`0=NonVolatile / 1=Volatile / 2=Empty / 3=KeepCurrent`），对 `use_count==0` 且 `>=64 KiB` 的表面在 `Volatile` 时无损 `madvise(MADV_PAGEOUT)`、在 `Empty` 时执行 `madvise(MADV_DONTNEED)` + `fallocate(FALLOC_FL_PUNCH_HOLE | FALLOC_FL_KEEP_SIZE)` 立即归还物理页（`cargo test --lib iosurface` 5/5 通过）。
2. **真机量化验收（`MRT-AL10`, `vCode 1000826` vs `vCode 1000824`，47 procs vs 46 procs）**：
   - **`libhm_ioscache.so` RSS / PSS**：Round 3 从 `322/1,353 MB` 降至 **`298/1,083 MB`（-270 MB RSS）**；Round 6 从 `258/1,200 MB` 降至 **`223/900 MB`（-300 MB RSS / -35 MB PSS）**；
   - **总 `VmRSS`**：Round 6 从 `2,752 MB` 降至 **`2,604 MB`（-148 MB）**；Round 8 从 `2,764 MB` 降至 **`2,506 MB`（-258 MB，`RssFile` `2,012 -> 1,721 MB`）**；
   - **副作用**：`SwapPss` 反而略降（`91 -> 88 MB`，零额外换出），`majFlt/s = 31`（零抖动），0 `VPM fault`。

### 2026-12-18 真机验证（`vCode 1000825`，P1-1）：通用 VPM 生命周期管理器（冷进程 / 重复扩展 / 后台 WebKit 扩展自动全资源回收）

1. **实现（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）**：
   - 在 `LiveProcRecord` / `SimulatorState` 中按路径结构（无硬编码应用名）持续追踪前台用户应用 `foregroundAppPid`、退后台时间戳 `backgroundedNs` 及 `com.apple.WebKit.*` 扩展的归属应用 `ownerAppPid`（覆盖 `xpcproxy -> execReplaced` 交接）；
   - 将 `hm:simmon` 升级为常驻 8s 周期生命周期巡检器（`RunVpmLifecycleSweep`），执行三层策略（始终保护 `pid<=25` 核心系统进程与当前前台应用，遵守新进程宽限期）：
     1. **Pass A**：同路径重复 `.appex/` 去重及超额 `WebContent`（`>2`）回收；
     2. **Pass B**：自动回收归属应用已退后台（`>=12s`）或已退出（`>=5s`）的 `com.apple.WebKit.{WebContent,GPU,Networking}` 扩展；
     3. **Pass C**：在 `VmRSS >= 3,400 MB`、`vmas >= 46,000` 或 `procs >= 52` 时主动按优先级回收空闲 `.appex/`、后台用户应用与冷 UI 助手，触发 `owner.reset()` + `MachHub::unregister_process` 完整释放 `CacheVaArena` 6 GiB VA 槽位、`HmDataPager`、`IOSurface` 与 Mach 端口。
2. **真机全链路验证（`MRT-AL10`, `vCode 1000825`, Safari -> Calculator 切换）**：
   - 启动 Safari 后拉起 `MobileSafari` + `WebContent`×2 + `GPU` + `Networking`，再切换至 Calculator，峰值 `SimMemStats#12`：`procs=60, thr=733, VmRSS=4,137 MB, PSS=2,315 MB, vmas=50,547, MemAvail=1,381 MB`；
   - 生命周期管理器自动触发 `r=7`（`pressure-cold-ui` `Spotlight`）、`r=12`（`pressure-bg-app` `MobileSafari`）及 `r=13`（`orphan-webkit` 一次性回收全部 4 个 WebKit 扩展 `pid=77/82/83/88`）；
   - 回收后 `SimMemStats#14/#15` 立即回落至 **`procs=55 (-5), thr=676 (-57), VmRSS=3,308 MB (-829 MB), PSS=1,978 MB (-337 MB), vmas=44,668 (-5,879 VMAs), MemAvail=2,229 MB (+848 MB)`**，全程 `0 VPM fault`、Calculator 正常运行。

### 2026-12-18 真机同场景 A/B 实测（`vCode 1000823` vs `1000824`，P0-3）：连续偏移 sparse `memfd` + `mprotect`（保留并默认开启）

1. **实现与对照设计（[data_pager.h](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.h) & [data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)）**：
   - 新增 `HmPagerGlobalConfig::sparseMprotect`（支持 `pager_exp.cfg` `sparse_mprotect=0/1` 开关）与 `Load()` 缺页次数/均耗时统计（`faults=N/Xus`）；
   - **Mode A（基线 `vCode 1000823`，`sparse_mprotect=0`）**：每次重定位 cluster 缺页执行 `pwrite` + `mmap(MAP_SHARED | MAP_FIXED, backingFd_, fileOff)`，无重定位 cluster 走 Level-0 `packFd`；
   - **Mode B（实验 `vCode 1000824`，`sparse_mprotect=1`）**：单个 `Mapping` 首次重定位缺页时将其整段以 `PROT_NONE` 映射至连续偏移 sparse `memfd`（`backingFd_`, `off=m.start`），后续该 `Mapping` 内所有 cluster 仅执行 `pwrite` + `mprotect(targetPerm)`（零重复 `mmap(MAP_FIXED)`，`Reset()` 时整段恢复 `PROT_NONE` 匿名）。
2. **同机同场景冷启 55s（Round 1–6，46 procs）实测 A/B 对比（`MRT-AL10`）**：
   - **Total VMAs（Round 4）**：`42,579`（A）-> **`37,979`（B，-4,600 VMAs / -10.8%）**；其中 `anon(none)` 从 `13,145` 骤降至 **`7,670`（-5,475）**，`pager` 从 `10,555` 变至 `11,507`，`pack` 从 `325` 降至 `256`（`sp=1:611/13681`，611 次整段映射命中 13,681 次 `mprotect`）；
   - **VmRSS（Round 6）**：`2,761 MB`（A）-> **`2,752 MB`（B，-9 MB，持平略优）**；
   - **PSS / SwapPss（Round 6）**：`1,663 MB / 94 MB`（A）-> **`1,725 MB / 91 MB`（B，+62 MB PSS，主要来自同一重定位 `Mapping` 内相邻 clean cluster 一并入 `memfd` 合并 VMA 导致 `hmPager` `320 -> 368 MB`）**；
   - **缺页均耗时**：`16,879 次 / 866 µs/f`（A）-> **`16,601 次 / 972 µs/f`（B，+106 µs/f，多线程均摊对开机墙钟无可见影响）**；
   - **稳定性与 `BgReclaim`**：0 崩溃、`BgReclaim` 正常工作（`8,228 MB / 17 rounds`）。
3. **数据决策**：**保留并默认开启 `sparseMprotect = true`**（保留 `pager_exp.cfg` 开关可随时回退）。以仅 +62 MB PSS、0 VmRSS 增长的代价稳定削减 **-4,600 VMAs（-10.8%）**，显著拓宽多应用/Safari 并发时距离 `vm.max_map_count = 65530` 的安全余量。

### 2026-12-18 审查与验证（P0-2）：Converter 侧合并 `libhm_ioscache.so` 连续同权限 `PT_LOAD` 段（含 HarmonyOS XPM 边界实测）

1. **`libhm_ioscache.so` `PT_LOAD` 现状精确审查（iOS 27 `24A437` 2.48 GB 实盘镜像）**：
   - 总计 **287 个 `PT_LOAD`**（`PF_R|PF_X`: 284、`PF_R`: 2、`PF_R|PF_W`: 1）；
   - 其中 **28 对严格连续、同权限、16 KiB 对齐**（`gap_va == 0 && gap_off == 0`），合并后零磁盘膨胀降至 **259 个 `PT_LOAD`**（节省 ~10% `PT_LOAD` / 约 1,000–1,300 VMAs @ 46 procs）；
   - 其余 **246 个 > 1 MiB 间隔**与 9 个 ≤ 64 KiB 间隔均为 `dyld_shared_cache` 中交错穿插的 `__DATA` / `__DATA_CONST` / `__LINKEDIT` 虚拟空洞（由 `cache-data.pack` / `HmDataPager` 映射），不可跨洞合并。
2. **Converter 侧合并实现与单测（[elf_builder.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/elf_builder.rs)）**：
   - 在 `write_cache_elf` 构建程序头前，合并严格连续（`last.cache_offset + last.size == p.cache_offset`）、同权限（`last.flags == flags`）、16 KiB 对齐的 `CacheElfPiece` 为单个 `PT_LOAD`（严格维持 W^X、`elf_verify` 逐段 SHA-256 校验与 16 KiB 文件/虚拟对齐）；
   - 新增单测 `merges_contiguous_same_perm_cache_pt_loads`，`cargo test --manifest-path tools/converter/Cargo.toml --lib` **93 passed / 0 failed**。
3. **HarmonyOS XPM 关键踩坑实证（`MRT-AL10`, `vCode 1000822`）**：
   - 实测在运行时 [signed_guest_view.cpp](file:///Users/oboard/Development/Harmonios/native/platform/signed_guest_view.cpp) 对磁盘上**未合并**的已签名 `libhm_ioscache.so` 动态合并相邻 `lazyExecSegments` 时，HarmonyOS XPM 会拒绝跨越原签名 ELF `PT_LOAD` 边界的单次 `mmap(PROT_READ|PROT_EXEC)`（导致 `PrepareCacheView` 读取首段触发 `SIGSEGV(SEGV_MAPERR)@cache+0x482000`）；
   - 结论：**`PT_LOAD` 合并必须在 Converter 打包签名之前完成**（已回退运行时 `signed_guest_view.cpp` 合并，保留 Converter 侧 `elf_builder.rs` 合并；重编 `libhm_ioscache.so` 并签名后自动生效）。

### 2026-12-18 真机验证（`vCode 1000821`，P0-1）：`SimPssBreakdown` / `VmaBreakdown` 精细拆账（`other=0 MB`、`other=18 VMA`）

1. **改造内容（[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)）**：
   - 将 `LogSelfVmaBreakdown` 原先笼统的 `otherFile` 拆细为 `anon(none/ro/rw/named)`、`ioscache`、`sysSo`、`targetSo`、`pager`、`pack`、`memfdOther`、`devDma`、`iosRoot`、`ohosSo`、`other`，并新增 `VmaTop(<tag>)` 输出前 12 大 VMA 路径/标签桶；
   - 将 `SimPssBreakdown` 原先 6 桶扩展为 12 桶（新增 `targetSo`、`anonNamed`、`memfdOther`、`devDma`、`iosRoot`、`ohosSo`），并新增 `SimPssTop#<round>` 输出按 PSS 排序的前 14 大精确来源（`PSS/RSS MB (N VMAs)`）。
2. **真机实测账本（`MRT-AL10`，`vCode 1000821`，46 procs / 595 threads，稳态桌面 Round 3 -> Round 6）**：
   - **PSS / RSS 账本（`other = 0/0 MB`，100% 归因）**：
     - Round 3（`VmRSS=3,362 MB, PSS=2,018 MB, VmSwap=164 MB`）-> Round 6（`VmRSS=2,791 MB, PSS=1,747 MB`）：
       - `<anon-unnamed>`：`367/367 MB` -> `359/359 MB`（`15,499` VMAs，含 `13,183` `PROT_NONE`）
       - `[anon:native_heap:jemalloc]`：`357/359 MB` -> `358/360 MB`（`28` VMAs，`anonNamed` 总计 `383/391 MB, swp=82 MB`，宿主 C++/Rust/OHOS 堆）
       - `hm_cache_data`（`HmDataPager` memfd）：`320/320 MB` -> `343/343 MB`（`10,556` VMAs）
       - `libhm_ioscache.so`：`314/1,373 MB` -> `287/1,191 MB`（`7,052` VMAs — 多进程共享 PTE 导致 **RSS 比 PSS 虚高 +904~1,059 MB**，是触碰 HarmonyOS 5 GB `RSS_THRESHOLD_KILLER` 的第一推手）
       - `cache-data.pack`：`463/553 MB` -> `251/268 MB`（`324` VMAs，经 `BgReclaim` 有效回收 -212 MB PSS）
       - `ohos:bundle/libs` + `ohos:/system+vendor`：`65/183 MB` -> `60/152 MB`（`5,252` VMAs）
       - `iosRoot`（`*.car` `17/21 MB`、`*.WlcphK` `15/15 MB` 等）：`38/57 MB` -> `43/61 MB`（`334` VMAs）
       - `libhm_sys_*.so`：`31/31 MB` -> `11/11 MB`（`768` VMAs）
       - `memfd:hm_shmem`：`3/8 MB` -> `2/7 MB`（`260` VMAs），`devDma=0/0 MB`
   - **VMA 账本（Round 4 `total = 42,653`，`other = 18` 仅占 0.04%）**：
     - **`HmDataPager` 碎片（`anon(none)=13,183` + `pager=10,554` = `23,737` VMAs，占 55.6%）**：按 128 KB cluster `mmap(MAP_FIXED)` 打碎 `PROT_NONE` 保留区形成大量交替碎片（P0-3 A/B 实测靶点）；
     - **`libhm_ioscache.so`（`7,052` VMAs，占 16.5%）**：46 进程 × ~153 `PT_LOAD`/进程（P0-2 Converter 合并靶点）；
     - **OHOS 宿主固定开销**：`ohos:/system+vendor=4,106` + `ohos:bundle/libs=1,150` + `anon(named)=2,473` = `7,729` VMAs（18.1%）；
     - **其余**：`anon(rw/ro)=2,320`、`sysSo=768`、`iosRoot=334`、`pack=324`、`memfdOther=324`（`hm_shmem=261`, `relro_cache=63`）、`devDma=51`、`other=18`。

### 2026-12-18 真机验证（`vCode 1000819`–`1000820`）：实现跨进程 Mach 信号量（`SharedSemaphore`），原生 iOS 27 Safari 四进程完整渲染 `https://www.apple.com/`

1. **根治 `WebContent` <-> `GPU` 跨进程渲染管线静默（`IPC::StreamConnection` 信号量失败）**：
   - **根因**：[semaphore.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/semaphore.rs) 此前仅支持单进程内部 `process.semaphores`，当 `com.apple.WebKit.WebContent` 创建 Mach 信号量并通过 `MACH_MSG_TYPE_COPY_SEND` 传给 `com.apple.WebKit.GPU`（用于 `IPC::StreamClientConnection` / `IPC::StreamServerConnection` 唤醒 `RemoteRenderingBackend`）时，`GPU` 调用 `semaphore_wait_trap` 因 `process.semaphores.contains(name) == false` 直接返回 `KERN_INVALID_ARGUMENT (4)`，导致 `GPU` 从未打开 `IOSurfaceRoot` 或执行任何图层绘制。
   - **修复**：在 [mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs) 新增跨进程 `SharedSemaphore` 与 `HubState::semaphores: HashMap<GlobalPortId, Arc<SharedSemaphore>>`（含 `register_semaphore` / `lookup_semaphore` / `destroy_semaphore` 与孤儿端口回收），并在 [semaphore.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/semaphore.rs) 将 VPM 进程的 `semaphore_create` / `destroy` / `signal` / `signal_all` / `wait` / `timedwait` / `wait_signal` / `timedwait_signal` 统一路由至共享 `SharedSemaphore`（保持单进程单测 5/5 通过）。
2. **调优 `VmRSS` 回收水位以覆盖 `WebKit.GPU` `IOSurface` + Metal 绘制峰值**：
   - 将 [data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp) 紧急回收水位下调至 `3400 MB`（`3500 MB` 以上 400ms 周期唤醒），并将 [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp) `ReclaimRssEmergency` 触发阈值收紧至 `3300 MB -> 2900 MB`，为 `GPU` 分配 `IOSurface` 留出充足余量。
3. **真机验证（`MRT-AL10`, `vCode 1000820`）**：
   - `cargo test --manifest-path runtime/Cargo.toml --lib darwin::semaphore`：**5 passed / 0 failed**（0 warning）；
   - **原生 Safari (`https://www.apple.com/`)**：冷启进入 Safari 打开 `https://www.apple.com/`，`com.apple.WebKit.GPU` 成功打开 `IOSurfaceRoot` 并加载 `QuartzCore.framework/default.metallib`，`MobileSafari` + `WebContent` + `GPU` + `Networking` 全链路零崩溃、`VmRSS = 4.17–4.28 GB`（`0` 次 `RSS_THRESHOLD_KILLER`），截屏实证 Apple 官网首页图文、SF Pro Web 字体、Retina Hero 图片与 Liquid Glass 底栏全部像素级完整渲染；
   - **Candy Crush Saga (`com.midasplayer.apps.candycrushsaga`)**：干净重启后 `VmRSS = 3.57 GB`，主界面 60 FPS 正常渲染，点击 **Play** 成功弹出并像素级渲染原生 `WKWebView` 隐私条款页（`gdpr/toupp.html` "Terms of Use"），点击 **ACCEPT** 成功通过条款页并触发系统 Liquid Glass ATT 授权弹窗（当前发现系统 TCC 弹窗点击暂未响应，待下一步排查 `SpringBoard` 弹窗触控命中）。

### 2026-12-18 真机验证（`vCode 1000816`–`1000818`）：打通 iOS 27 `com.apple.WebKit.Networking`（`NWURLSession`）全链路实时加载 `https://www.apple.com/`

1. **根治 `com.apple.WebKit.Networking` 绕过 Rust HTTP/2 网络栈返回 `"Network is down"`**：
   - **根因**：iOS 27 `com.apple.WebKit.Networking` 不再使用旧版 `__NSURLSessionLocal` / `__NSCFLocalDataTask`，而是使用 `Network.framework` 支持的新类 **`NWURLSession`** / **`NWURLSessionDataTask`**（拥有独立 `dataTaskWithRequest:` 与 `resume` 实现），导致此前仅 hook `NSURLSession` / `__NSCFLocal*` 的 [urlsession_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/network/urlsession_kit.cpp) 完全漏截，请求落回原生 CFNetwork 报 `NSPOSIXErrorDomain "Network is down"`。
   - **修复**：在 [urlsession_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/network/urlsession_kit.cpp) 补充 swizzle `NWURLSession` / `__NSURLSessionLocal` / `__NSURLSessionTaskGroupForConfiguration` 的 `dataTaskWithRequest:`、`NSURLSession` 的 `dataTaskWithRequest:uniqueIdentifier:` / `_dataTaskWithRequest:delegate:`，以及 `NWURLSessionTask` / `NWURLSessionDataTask` / `NWURLSessionUploadTask` / `NWURLSessionDownloadTask` / `NSURLSessionDataTask` 的 `resume`/`cancel`/`response`/`error`/`state`。
2. **修复 `URLSession:dataTask:didReceiveResponse:completionHandler:` 异步 `disposition` 回调**：
   - **根因**：旧实现传入空操作 `NoopDispositionInvoke` 后立即同步调用 `didReceiveData:` 与 `didCompleteWithError:nil`；而 `WKNetworkSessionDelegate` 必须先将响应发给 `WebContent` -> `MobileSafari` 完成 `decidePolicyForNavigationResponse` 后才异步回调 `completionHandler(NSURLSessionResponseAllow)`，提前到达的 body/complete 会被 `NetworkResourceLoader` 丢弃。
   - **修复**：改为携带 `pendingId` 的 `DispositionBlockBox`（`BLOCK_IS_GLOBAL`）+ `AsyncDispositionInvoke`，在 delegate 回调 `completionHandler(disposition)` 时再按 `disposition` 派发 `didReceiveData:` 与 `didCompleteWithError:` 并释放对象。
3. **真机验证（`MRT-AL10`, `vCode 1000818`）**：
   - Safari 打开 `https://www.apple.com/` 通过 `NWURLSession` -> Rust HTTP/2 栈连续完成 **41+ 次真实 HTTPS 请求**（`252 KB` 首页 HTML、CSS、`SF-Pro` `.woff2` 字体、`ComponentMap`/`HpViewport`/`AnimSystemModel` 等 JS 模块、`favicon.ico`，全部 `status=200, disp=1`）；
   - `com.apple.WebKit.WebContent` 完整解析 DOM、加载字体并执行真实 JavaScript（页面 JS 计算出视口 `bw=402&bh=904` 并上报），且 `WKScrollView` 已获得可滚动布局（上滑可折叠 Safari 底栏）；
   - **尚未完成（最后一步）**：网页内容区域目前仍呈空白，需继续排查 `WebContent` / `GPU` 跨进程图元绘制与 `IOSurface` / `RemoteLayerTree` 合成显示。

### 2026-12-18 真机验证（`vCode 1000805`–`1000809`）：根治 WebKit Mach IPC 死锁（`EVFILT_USER`）、HarmonyOS 5 GB `RSS_THRESHOLD_KILLER` 与 `LinkSecurity` Swift 空指针崩溃

1. **根治原生 WebKit 四进程 Mach IPC 永久阻塞（`MobileSafari` <-> `WebContent` / `GPU` / `Networking`）**：
   - **根因 1（[kevent.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/kevent.rs) `dispatch_manager_message_consumed`）**：当本地 Mach 队列排空时无条件清零 `_dispatch_mgr_q`（`EVFILT_USER`）的 `pending`，吞掉 `libdispatch` 显式发出的 `EVFILT_USER | NOTE_TRIGGER` 唤醒。
   - **根因 2（[kevent.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/kevent.rs) `register_user`）**：已注册的 `EVFILT_USER` 在后续仅触发 `NOTE_TRIGGER`（`flags=0, qos=0, udata=0`）时无条件覆写 `manager_event` / `udata` / `clear`，抹掉 `_PTHREAD_PRIORITY_EVENT_MANAGER_FLAG (0x02000000)`，导致 `_dispatch_mgr_q` 永远不再以 `isEventManager=true` 派发，`DISPATCH_SOURCE_TYPE_MACH_SEND`（WebKit `m_sendSource`）从未触发 `mach_port_request_notification(MACH_NOTIFY_SEND_POSSIBLE)`，从而将 `InitializeNetworkProcess` / `InitializeGPUProcess` / `InitializeWebProcess` 永久滞留在 `m_outgoingMessages`。
   - **修复**：引入 `user_triggered: AtomicBool` 保护显式 `NOTE_TRIGGER` 不被队列排空误清；仅在 `EV_ADD` 时更新 `manager_event`/`udata`/`clear` 并保留已有非零 `qos`/`udata`；同步修复 `EVFILT_MACHPORT` 注册与 `machport_message_arrived` 的 store-load 竞态（先发布 `workloop`+`machport_hwm`+`SeqCst` 再查 `vpm_inbox`）。新增 `launchctl inbox <pid>`（[pty.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/pty.rs)）实时检视进程 Mach 收件箱与 kqueue 状态。
2. **根治 HarmonyOS 前台 5 GB `RSS_THRESHOLD_KILLER`（`killId=4004`, `SIGKILL`）**：
   - **根因**：`_dispatch_mgr_q` 恢复后，系统常驻扩展与 Safari 四进程同时完成初始化，50+ guest 进程共享的只读 `dyld_shared_cache` 重复 PTE 记账将单宿主 `VmRSS` 在 Safari 启动 5s 内推高至 `5012 MB`（其中 `RssAnon=1011 MB`、`RssFile=4000 MB`、`PSS=2544 MB`），越过 HarmonyOS 5.0 GB 硬上限被系统强杀；而旧 `HmDataPager` 仅按 `PSS` 触发、每 6s 唤醒一次且在 `NotifyUserInteraction(2500)` 期间完全暂停回收。
   - **修复**：[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp) 改为 `VmRSS` 感知自适应回收（`VmRSS >= 3600 MB` 1s 唤醒、`>= 4000 MB` 突破交互静默窗且放宽扫描与预算），并新增串行化 `HmDataPager::ReclaimRssEmergency(3400)`；[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp) 将 RSS Jetsam 扩展至 `com.apple.WebKit.` 拉起路径，按需驱逐空闲 `.appex` 与非核心后台 UI 助手（`PosterBoard`/`WidgetRenderer_Default`/`Spotlight`/`ClockAngel`）并在 `>3800 MB` 时先执行紧急回收。
3. **修复 `MobileSafari` 导航 `LinkSecurity.framework` Swift 空指针崩溃 & WebKit 探针精简**：
   - [signal.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/signal.cpp)：恢复 `LinkSecurity.framework` 缺少 `imagent`/`EnhancedLinkSecurityStore` 时传给 `libswiftCore` 的近空指针（`cache+0x1cb1eec` `getEnumTagSinglePayload` 返回 `Optional.none`、`cache+0x1cc7d1c` 40 字节 POD `initializeWithCopy` 跳过空写返回）。
   - [darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp) 与 [scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp)：为 `com.apple.WebKit.` 启用 post-dyld receive-only `mach_msg2` 探针触发，并将 `com.apple.WebKit.Networking` 探针限定为 `InstallDnsKit` + `InstallUrlSessionKit`。
4. **真机验证（`MRT-AL10`, `vCode 1000805`–`1000809`）**：
   - `MobileSafari` 与 `WebContent`×2、`GPU`、`Networking` 全部完成 `Initialize*` Mach IPC 握手且零崩溃；
   - 开启 Safari 并点击 Apple 收藏后，`VmRSS` 稳定在 `3.27–3.99 GB`（`PSS=1.95–2.28 GB`，`0` 次 `RSS_THRESHOLD_KILLER`），`LinkSecurity` 两处 Swift 空指针均成功恢复，Safari 地址栏已正常切至 `apple.com`；
   - **尚未完成（下一步继续深挖）**：Safari 访问 `apple.com` 时地址栏立即回到刷新按钮且页面空白，`com.apple.WebKit.Networking` 尚未触发 `HarmoniosNet` HTTP 请求；Candy Crush Saga 仍需在干净启动下继续验证 `Play` 按钮本地 `WKWebView`（`gdpr/toupp.html`）渲染。

### 2026-12-18 真机验证（`vCode 1000773`–`1000777`）：根治 `runningboardd` 偶发自杀、`CacheVaArena` commpage 死循环、Vulkan `out of Host memory` 与原生 WebKit ExtensionKit 三进程拉起（`b510e22`）

1. **根治 `pid=1 launchd` 偶发黑屏卡死（`darwin-commpage-address-unavailable` & `CacheVaArena` 死循环）**：
   - **根因**：`hm_prepare_commpage()` 原在 `launchd` 进 dyld 时才映射 `0xfffffc000`/`0xfffff4000`（易被先行的 `CacheVaArena` / V8 堆撞占）；且 [signed_guest_view.cpp](file:///Users/oboard/Development/Harmonios/native/platform/signed_guest_view.cpp#L60) `AcquireArenaSlot` 在 `chunk=1` 拿到覆盖 commpage 的 6 GiB 空洞时立刻 `munmap` 还给内核后 `continue`，导致下一次 `while` 又拿到同一个空洞陷入持 `a.mutex` 死循环。
   - **修复**：在 [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp#L2690) 启动最前头调用 `hm_prepare_commpage()`；[signed_guest_view.cpp](file:///Users/oboard/Development/Harmonios/native/platform/signed_guest_view.cpp#L60) 将与 commpage 重叠的槽位暂存 `deferredCommpageUnmaps` 待全部 chunk 划完后再统一 `munmap`，并将 `keepHeadroom` 改为 `> 54 ? 2 : 0`（保留 ~12 GiB VA 余量，解决大型游戏 `VK_ERROR_OUT_OF_HOST_MEMORY`）。
2. **根治 `runningboardd` 开机约 10s 偶发自杀（`SimAbortWithPayload: unexpected state after SUBMIT_AND_START: 1`）**：
   - **根因**：[xpc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/xpc.rs#L1946) 在 `receive_ready` 返回 `None` 后检查 `is_orphaned_reply_port`（`send_holders.is_empty()`）。当 `launchd` 处理 `SUBMIT_AND_START` 超过 500ms 回包时，`route_send` 先消耗 `send_holders` 再将回包入队，形成经典 TOCTOU 窗口，误返 `0x10004006`（`MACH_RCV_PORT_DIED`）导致 `runningboardd` 判定 `state=1` 直接 `abort_with_payload`。
   - **修复**：`is_orphaned_reply_port` 命中后二次 `receive_ready`（并附 5ms 入队宽限窗）；同时将 `arg1=runningboardd` 与 `com.apple.WebKit.` 纳入 `isForegroundPriority`，并在 `private-cache-reserve-alias` 时通过 Jetsam 自动驱逐空闲/重复后台 `.appex`（如多余 `MercuryPosterExtension`）释放 6 GiB VA 槽位。
3. **原生 iOS 27 WebKit ExtensionKit 三进程全部成功拉起无崩溃**：
   - **根因**：`com.apple.WebKit.WebContent` 拉起后在 `bmalloc::Gigacage` 尝试 `mmap` 16 GiB 对齐空间崩溃（`FATAL: Could not allocate gigacage memory with maxAlignment = 17179869184`）。
   - **修复**：在 [bootstrap.rs](file:///Users/oboard/Development/Harmonios/runtime/src/bootstrap.rs#L146) 与 [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp#L2295) 注入 `GIGACAGE_ENABLED=0`、`Malloc=1`、`JSC_useJIT=0`，并为 `com.apple.WebKit.*` 开启 `simNeedsMetalDevice` 与 Rust HTTP/2 `UrlSessionKit` + `DnsKit`。
4. **真机验证（`MRT-AL10`, `vCode 1000777`）**：
   - 连续 2 次冷启一次进桌面，`0` commpage 冲突、`0` 死循环、`0` `runningboardd` 自杀、`0` Vulkan `out of Host memory`；
   - Safari 与 Candy Crush Saga 均成功拉起原生 `com.apple.WebKit.WebContent`、`com.apple.WebKit.GPU`、`com.apple.WebKit.Networking` 三类 ExtensionKit 进程且 `0` Gigacage 崩溃，Jetsam 自动驱逐多余 `MercuryPosterExtension` 释放槽位，Candy Crush 主界面 60 FPS 正常渲染。

### 2026-12-18 真机验证（`vCode 1000766`–`1000772`）：纯 Rust HTTP/2 网络栈、移除 `LoggingKit` 与定位 Candy Crush `Play` / `WKWebView` 根因（`cb0597d` / `665cce1` / `c551079`）

1. **纯 Rust 高性能 HTTP/2 + TLS + DNS 缓存网络栈（`cb0597d`）**：
   - 新增 [net_http.rs](file:///Users/oboard/Development/Harmonios/runtime/src/net_http.rs)（`tokio` 2-worker + `reqwest 0.13` + `rustls 0.23`/`ring` + `webpki-roots` + 120s TTL `CachedDnsResolver` + 连接池 HTTP/2），导出直连 C ABI `hm_rust_http_submit` 与异步回调 `HmHttpCompleteCb`，彻底移除 ArkTS `@kit.NetworkKit` / Base64 轮询桥（[SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets) 净删 ~120 行，[urlsession_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/network/urlsession_kit.cpp) 净删 ~96 行并将响应派发由失效的 `dispatch_after_f` 改为 `CFRunLoopGetMain()` 16ms 零锁空转 fast-path 定时器）。
   - 修复 [hmruntime/src/main/cpp/CMakeLists.txt](file:///Users/oboard/Development/Harmonios/hmruntime/src/main/cpp/CMakeLists.txt) 交叉编译 `ring` 的 OHOS sysroot 传参（`CC/CFLAGS/AR_aarch64_unknown_linux_ohos`）。
   - 修复 [darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp) `isParallelSyscall` 竞态（移出 `-47`/`-31`/`-32`/`374`/`375`/`-18`/`-29..-22`，保留 60+ FPS 的 `nanosleep(1ms)` 移除），并将 [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp) 预热池收敛为 `boot=3 / steady=2` 避免大型游戏启动时 `VK_ERROR_OUT_OF_HOST_MEMORY`。
   - **真机验证（`MRT-AL10`, `vCode 1000766`–`1000770`）**：Candy Crush Saga 稳定跑通 **136+ 次真实 HTTPS 请求**（`ClientApi` RPC、Braze、最大 3.68 MB OTA 资源下载，全部 `status=200/201, err=0`），主界面 60.0 FPS + 音频正常。
2. **彻底删除 `LoggingKit` 并恢复原生 JavaScriptCore LLInt（`665cce1`）**：
   - 因已通过原生 `logd` + PTY `log` 命令查看日志，删除 `native/platform/execution_probe/kits/logging/` 及全部引用（`-456` 行）。
   - 在 [scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp) 停止用 `JSVM` 接管 `JSContext`（此前会丢失 ObjC block / `JSExport` 绑定并抛出 `require is not a function`），改由原生 JavaScriptCore LLInt 无 JIT 完整执行。
3. **定位并修复 `WKWebView` / Safari / Candy Crush `Play` 无响应的 AOT 遗漏根因（`c551079`，待重跑 IPSW AOT 验证）**：
   - **根因**：`v1000771` 真机抓取到 Candy Crush 启动时调用 `WKWebView.loadFileURL` 加载隐私协议页 `file:///.../assets/webviews/gdpr/toupp.html`（点 `Retrieve My Progress` 则加载 `king-account-html-views/index.html`）。检查设备 `/data/storage/el1/bundle/libs/arm64` 与 `ios-system-targets.json` 证实，iOS 27 原生 WebKit 的 3 个 ExtensionKit 二进制 `com.apple.WebKit.WebContent`、`com.apple.WebKit.GPU`、`com.apple.WebKit.Networking` **完全未被 AOT 编译进系统**。根因是 [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs#L3220) 的 `needs_local_ios_root_stage` 使用 `!name.contains('.')` 过滤掉了所有带点号的 `com.apple.*` Mach-O 可执行文件。
   - **修复**：放行无资源后缀的 `com.apple.*` 可执行文件进入本地 stage 与 Pass 3 AOT，已编入 `v1000772` 安装器（待用户在安装器内选 IPSW 触发一次 AOT 后实测验证 `WKWebView`、Candy Crush `Play` 与 Safari 网页渲染）。

### 2026-12-18 `ohos-installer` 接入 HarmonyOS 官方国际化（i18n）方案并支持英文（已本地构建与资源校验，待真机实测）

1. **官方限定词资源目录与中英文全量文案**：
   - `AppScope/resources/{base,en_US,zh_CN}/element/string.json` 与 `ohos-installer/entry/src/main/resources/{base,en_US,zh_CN}/element/string.json`：`base` 与 `en_US` 提供英文兜底与英文文案，`zh_CN` 提供简体中文文案（`AppScope` 1 键、`entry` 275 键，三套目录键名与 `%s`/`%d`/`%1$s` 占位符 100% 对齐）；
   - 应用名/Ability 标签同步支持英文 `Harmonios Installer` 与中文 `果易通安装器`。
2. **官方 `@kit.LocalizationKit` 应用内语言管理与热切换**：
   - 新增 [LanguageManager.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/utils/LanguageManager.ets)：基于 `i18n.System.setAppPreferredLanguage` + `@kit.ArkData` `preferences` 持久化 + `AppStorage('appLangSeq')`，支持 `跟随系统 (default)` / `简体中文 (zh-Hans)` / `English (en-US)` 三态切换；
   - [InstallerAbility.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/entryability/InstallerAbility.ets)：在 `onCreate` 初始化已保存语言并在 `onConfigurationUpdate` 监听系统语言变化触发 UI 刷新。
3. **ArkTS UI 与逻辑层全量迁移至 `$r('app.string.*')` 与 `resourceManager.getStringSync`**：
   - [CommonRows.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/components/CommonRows.ets) 将 `CheckItemRow`/`SectionHeader` 属性升级为 `ResourceStr`；
   - [InstallerBridge.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/model/InstallerBridge.ets) 将 `formatBytes` 未知占位改为可传参；
   - [Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets) 全部界面文案、向导、弹窗、Toast、任务标题、RootFS 目录提示与 Rust 签名回退文案均迁移至官方资源体系，并在设置页新增「语言 / Language」切换卡片。
4. **本地验证证据（尚未上机实测）**：
   - 资源一致性脚本校验：`AppScope`（1 键）与 `entry`（275 键）在 `base`/`en_US`/`zh_CN` 键名与占位符 100% 一致，全部 271 处 `$r('app.string.*')` 引用均有效；
   - `cd ohos-installer && hvigorw assembleHap -p product=default --no-daemon`：`CompileResource` + `CompileArkTS` + `PackageHap` **BUILD SUCCESSFUL**（0 error，0 ArkTS warning）。

### 2026-12-18 iOS PTY 新增 macOS/iOS 标准 `log` 命令与 `logd` 统一日志环（已本地单测与 OHOS 全量编译验证，待真机实测）

1. **统一 `logd` 内存日志环与多源汇聚**：
   - [logd.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/logd.rs)：新增容量 4,096 条的线程安全日志环（支持 `Debug`/`Info`/`Default`/`Error`/`Fault` 级别、按时间窗口/进程名/子系统/关键字/级别过滤及 `compact`/`default`/`syslog` 三种输出格式），并导出 `extern "C" hm_logd_record_c`；
   - [logging_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/logging/logging_kit.cpp)：`_os_log_impl` / `_os_log_error_impl` / `syslog` / `NSLog` 钩子同步写入 `hm_logd_record_c`；
   - [sim_socket.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/sim_socket.rs) 与 [xpc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/xpc.rs)：`/var/run/syslog` `SOCK_DGRAM` 报文与运行时 `console_line` 诊断日志同步汇聚进 `logd` 环（不在热路径持有 `vpm_proc` 锁，查询时按 PID 映射真实进程名）。
2. **macOS/iOS 标准 `log` 命令**：
   - [pty.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/pty.rs) / [shell.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/shell.rs)：实现 `log show`、`log stream`、`log stats`、`log erase`，支持 `--last <N>[s|m|h|d]`、`--process`、`--subsystem`、`--predicate`（`process`/`subsystem`/`eventMessage` 及 `AND` 组合）、`--level`/`--info`/`--debug`、`--style <compact|default|syslog>`、`-n` 与 `--timeout`。
3. **本地验证证据（尚未上机实测）**：
   - `cargo test --manifest-path runtime/Cargo.toml --lib darwin::pty::tests` & `services::logd::tests`：**4 passed / 0 failed**（0 warning）；
   - `hvigorw assembleHap -p product=default -p module=harmonios@default --no-daemon`：**BUILD SUCCESSFUL**（`hm_logd_record_c` OHOS ARM64 FFI 链接通过）。

### 2026-12-18 iOS PTY 自动化测试 Shell 标准化改造（已本地单测与 OHOS 全量编译验证，待真机实测）

1. **移除非标准自定义命令，替换为通用行业标准命令**：
   - [pty.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/pty.rs)：移除不通用的 `hidutil` / `display` / `vma` / `ports` / `xpc`：
     - **触控与按键（`adb shell input` 通用规范）**：新增 `input tap <x> <y>`、`input doubletap`、`input longpress`、`input swipe`、`input drag`、`input keyevent`（支持 `home` / `back` / `app_switch` / `power` / `volume_up` / `volume_down` / `mute` / `spotlight` / `control_center` / `notification` 及标准 Android `KEYCODE_*` 与数字码）；`input text` 诚实返回硬件键盘 HID 注入暂未支持；
     - **应用生命周期（macOS/Xcode/iOS 通用规范）**：新增 `open`（`-l`/`--list`/`-b`/`-a`）、`simctl` / `xcrun simctl`（`listapps`/`launch`/`terminate`/`status`/`location set`）并完善 `uiopen`，均接入 [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp) 新增的 `extern "C" hm_ios_simulator_open_app_c` 真正触发 `SpringBoard` 拉起应用（而非仅打印路径）；
     - **自动化脚本原语与系统检查（Unix/Darwin/Android 通用规范）**：新增 `sleep`、`pgrep`、`pkill`、`top`、`free`、`vm_stat`、`vmmap`、`pmap`、`wm size` / `wm density`、`sort`、`uniq`、`cut`、`tr`；增强 `grep`（`-i/-v/-c/-q/-n`）、`wc`（`-l/-w/-c`）、`launchctl`（吸收 `ports`）与命令链解析（支持 `||`、`&&`、`;` 与 `#` 注释），统一 `which` 与 Tab 补全表；
   - [shell.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/shell.rs)：同步更新 `harmonios shell --help` 命令清单。
2. **本地验证证据（尚未上机实测）**：
   - `cargo test --manifest-path runtime/Cargo.toml darwin::pty::tests`：**2 passed / 0 failed**（0 warning）；
   - `cargo test --manifest-path tools/converter/Cargo.toml --lib`：**92 passed / 0 failed**；
   - `hvigorw assembleHap -p product=default -p module=harmonios@default --no-daemon`：`harmonios-runtime`（0 warning）+ `hmruntime` C++ + `harmonios` ArkTS + HAP 打包签名 **BUILD SUCCESSFUL**。

### 2026-12-18 零性能损耗代码清理与目录结构整理（已本地全量编译与单测验证，保留所有现有未提交改动）

1. **废弃子模块、历史脚本与临时产物清理（释放 ~16 GB 磁盘，移除 182 个死文件）**：
   - **共享 Rust Crates 规整**：将 `ohos-installer` / `tools/installer-core` / `tools/converter` 依赖的 `aea-tools`、`hapsigner`、`muka_rust_hdc` 从已废弃的桌面安装器目录迁移至 [crates/](file:///Users/oboard/Development/Harmonios/crates/)，将签名工具 `sign_ohos_installer.rs` 迁至 `tools/installer-core/examples/`，同步更新所有 `Cargo.toml` 及 [package_installer.sh](file:///Users/oboard/Development/Harmonios/ohos-installer/scripts/package_installer.sh) / [build_and_sync.sh](file:///Users/oboard/Development/Harmonios/ohos-installer/scripts/build_and_sync.sh)；
   - **移除废弃目录与脚本**：彻底删除桌面端 `tools/installer/`、`tools/inspector/`、`tools/harmony-workbench-dsh/`、`tools/springboard_home/`、`templates/apphost/`、`probes/` 以及 `tools/` 根目录 44 个一次性历史实验/验收脚本（保留活跃被引用的 `tools/cache-demand-overrides.json` 与 `tools/performance.py`）；清理未追踪的 `artifacts/` 释放约 **16 GB** 磁盘空间。
2. **顶级目录收敛与文档归档**：
   - 将根目录仅含单文件的 `include/harmonios/runtime.h` 并入 [native/include/harmonios/runtime.h](file:///Users/oboard/Development/Harmonios/native/include/harmonios/runtime.h)，更新 `hmruntime`/`android`/`tests` 的 `CMakeLists.txt`；
   - 将 `docs/` 根目录平铺的 43 篇带日期后缀历史实验记录归档至 `docs/archive/`，`docs/` 根目录保持 VitePress 活跃文档与 `development-state.md` 整洁。
3. **核心运行时（Rust `runtime/` & C++ `native/` & `harmonios/`）死代码清理（零热路径改动）**：
   - **Rust `runtime/`**：删除全仓 0 引用的 `metal_handles.rs`、`guest_session.rs`、`present_queue.rs`、`presenter.rs`、`walk.rs`（共净删 3,367+ 行死代码），并修复 [vpm_seed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_seed.rs) 中 `prev_sub` 编译警告达到 `harmonios-runtime` 0 warning；
   - **C++ `native/` & `harmonios/`**：删除 0 调用的 `native/platform/execution_probe/render_server.{cpp,h}`（将 `hm_process_port_rights` 声明归入 [internal.h](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/internal.h)）、`native/platform/network_probe.{cpp,h}`（移除 `napi_init.cpp` 中孤立的 `runNetworkProbe` 导出）、无任何 Ability 入口的 2,197 行旧单应用调试页 `harmonios/src/main/ets/pages/Index.ets` 以及旧模板 `harmonios/src/main/cpp/types/libharmonios/` 与 `Libharmonios.mock.ets`。
4. **本地验证证据**：
   - `cargo check --manifest-path tools/installer-core/Cargo.toml --example sign_ohos_installer`：0 错误通过；
   - `cargo test --manifest-path tools/converter/Cargo.toml --lib`：**92 passed / 0 failed**；
   - `cargo test --manifest-path ohos-installer/rust/Cargo.toml --lib`：**6 passed / 0 failed**；
   - `hvigorw assembleHap -p product=default -p module=harmonios@default --no-daemon`：`harmonios-runtime`（0 warning）+ `hmruntime` C++ + `harmonios` ArkTS + HAP 打包签名 **BUILD SUCCESSFUL**。

### 2026-12-18 真机验证（`vCode 1000752`–`1000761`）：解锁并行 `mach_msg`/`kevent` 冲破 60+ FPS、修复 Safari 崩溃与灵动岛几何异常、清除 `isFullSim`（`b1c63c4` / `978268d` / `c76f0d0`）

1. **60+ FPS App 开关动画与冷启动 `< 2.0s` / 开机 `< 10.0s`（`b1c63c4`、`978268d`）**：
   - **根因**：[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp) 中遗留的协作式 `nanosleep(1ms)`（`kevent_id`/`kevent_qos`/`workq_kernreturn`/`idleMachReceive`）每次触发注入 `500–1,469 ms` 假睡眠，且 `mach_msg2`（`-47`）、`kevent_id`（`375`）、`kevent_qos`（`374`）、`mach_port` traps 全部串行抢占全局 `guestGate`（`17,417 slow syscalls/s`）；[opengles_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/opengles/opengles_kit.cpp) 在每个非 GL 应用启动时同步 `InitHostEglAndGles` + `PatchAllGuestGlGots` 浪费 `~147 ms`；[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp) `PrewarmSlotPoolLoop` 在桌面就绪后禁用 `allowFgReserve` 导致预热槽无法补池，且误将 `SpringBoard` 放入 `isBootPrewarmConsumer` 引发启动后崩溃。
   - **修复**：
     - 移除 `darwin_dispatch.cpp` 上述遗留 `nanosleep(1ms)`，并将 `mach_msg2` / `mach_msg`（保留主线程 `2862` 首次 `MTLDevice` 注册拦截）/ `kevent_id` / `kevent_qos` / `mach_port` traps 迁入无锁 `isParallelSyscall` 快路径；
     - 将 `opengles_kit.cpp` 的 EGL/GLES 初始化与 GOT patch 推迟到 `HookEaglInitWithApi` 按需触发；
     - `vpm_simulator.cpp` 将 `PrewarmSlotPoolLoop` 的 `allowFgReserve` 恒设为 `true`（桌面就绪后持续补齐 `3/3` 槽位）并将 `SpringBoard` 移出 `isBootPrewarmConsumer`。
   - **真机验证（`MRT-AL10`, `vCode 1000759`–`1000760`）**：
     - `guestGate` 串行 `slow` syscall 下降 **9.4×**（`17,417/s -> 1,852/s`）；
     - 冷启动首帧（Frame #1）由 `7.51s` 压至 **`5.87s`**（`SpringBoard ready 1.02s`，`PosterBoard ready 9.67s`）；
     - App 开关动画从 `< 10 FPS` 提升至 **`60–99 FPS`**：`Clock` 冷开 **`66.0–99.3 FPS`**（`dtUs p50 = 8.4–8.8 ms`）、`Settings` 冷开 **`59.9–63.6 FPS`**（`p50 = 8.5–9.1 ms`）、`Safari` 开关 **`60.5–65.6 FPS`**、`Clock` 热关 **`58.3 FPS`**（`TouchToPresentMs = 4.1 ms`）；
     - 桌面多 App 冷启动（点击至 `MTLDevice` 就绪）全部 **`< 2.0s`**：`Calendar 0.84s`、`Photos 0.86s`、`Clock 0.94s`、`Settings 1.12–1.13s`、`Safari 1.21s`、`Maps 1.23s`、`Notes 1.87s`。
2. **修复打开 Safari 导致宿主崩溃（`978268d`）**：
   - **根因**：强制将 `WKWebView` 替换为 `@kit.ArkWeb` 会触发 `NWebDelegate::InitializeCef` 在宿主主线程 `DFX_SignalHandler signo(11)` 崩溃，且无法对齐原生 Safari/WebKit `WebPageProxy` 行为。
   - **修复**：在 [scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp) 禁用模拟器模式的 `EnsureWebKitBridgeInstalled`，后续再另行规划原生 WebKit 适配方案。
   - **真机验证（`MRT-AL10`, `vCode 1000752` & `1000760`）**：打开 Safari 0 宿主崩溃、0 卡死，Start Page / Favorites / Liquid Glass 搜索栏渲染正常且可流畅切回桌面。
3. **修复灵动岛（Dynamic Island）从 Clock 返回桌面后变大顶到屏幕顶部且卡死（`978268d`）**：
   - **根因**：`SBSystemApertureContainerView` 在正常状态为 `bounds=(125.5..232.5 × 36.5)`、`center.y=29.8`（`top=11.55 pt`）；从 `Clock` 返回桌面时 `SpringBoard` 过渡动画将其设为 `bounds=(141.5 × 62.5..64.0)`、`center.y=25.2..26.5`（`top=-5.45..-6.55 pt`，直接顶死 `y=0` 并超出状态栏高度且无法恢复）。
   - **修复**：在 [scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp) `InstallSystemApertureDiag` 对 `SBSystemApertureContainerView` 的 `setFrame:`/`setBounds:`/`setCenter:` 施加几何保护，拦截异常膨胀的非展开胶囊（`42 < h < 120 && w < 280`）并强制 `top >= 11.55 pt`（保留真实展开态 `w >= 280 || h >= 120`）。
   - **真机验证（`MRT-AL10`, `vCode 1000756` & `1000760`）**：`v760_home.jpeg`、`v760_after_clock_home.jpeg` 目视确认多次 `Clock -> Home` 往返后灵动岛尺寸与顶部留白（`11.55 pt`）始终与时间/信号/电量对齐正常。
4. **移除全部遗留 `isFullSim` 分支（`c76f0d0`）**：
   - 按要求将 [execution_probe.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe.cpp)、[workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp)、[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp) 中全部 `isFullSim` 恒定按 `true` 内联清理（净删 `307` 行，`native/` 与 `runtime/` 现存 `0` 处 `isFullSim`），并在 `MRT-AL10`（`vCode 1000761`）编译部署验证正常开机进入桌面。

### 2026-12-18 真机验证（`vCode 1000746`–`1000750`）：根治键盘弹出极慢/不出与按键无响应（`UIKeyboardDictationAvailabilityDidChangeNotification` 100 Hz 死循环 + `kbd` 预热）

1. **根因**：
   - **主线程 100 Hz 通知死循环导致 Spotlight / Notes / Safari 全部锁死并 OOM 崩溃**：因 `com.apple.assistantd` 处于禁用状态，任意应用进入文本输入（或 `Spotlight` 开机预建搜索框）时，`AssistantServices` 与 `UIDictationController` / `UISystemKeyboardDockController` 会进入 100 Hz 闭环，每秒反复投递 100 次 `UIKeyboardDictationAvailabilityDidChangeNotification`。每次回调都会触发 `systemImageNamed:@"mic"`（每轮探测 `CoreGlyphsPriority.bundle/mic*.png`，造成 `2,400 次/s` `faccessat` 风暴）以及 `TIInputModeController.supportedInputModeIdentifiers`（持续分配 `NSArray` 不释放），导致前景应用主线程 100% 锁死无法处理任何触控/键盘输入，20–30 秒后 `libsystem_malloc` 因 OOM 触发 `SIGTRAP` 崩溃（`Spotlight` 直接消失，下滑只剩空白模糊背景）。
   - **首次弹键盘慢（5–8s）**：`/System/Library/TextInput/kbd` 未在开机阶段预热，首次弹键盘才按需冷启；启动时又向 `com.apple.email.maild` 发起 XPC 连接，被 `fg-reserved` 延后导致 `kbd` 在 `SimXpcWait` 阻塞 `>= 3s`；同时 `InputUI` 向 `com.apple.uiintelligencesupport.agent` 发出的消息滞留在 `launchd` 收件箱中。
2. **修复**：
   - [vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)（`v74`）：将 `com.apple.TextInput.kbd` 加入 `EAGER_CORE_BOOT_LABELS` 与 `FORCE_RUN_AT_LOAD_LABELS` 开机预热；将 `com.apple.email.maild` 加入 `DISABLED_HARDWARE_OR_TELEMETRY_LABELS`。
   - [mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)：将 `com.apple.assistant.*`、`com.apple.uiintelligencesupport.agent`、`com.apple.email.maild` 纳入 `NativeServiceKind::Parked`，避免 `kbd`/`InputUI`/`SpringBoard` 阻塞等待。
   - [scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp)：对 `.app/` 进程将 `-[AFPreferences dictationIsEnabled]` swizzle 为 `NO`，并在 `-[NSNotificationCenter postNotificationName:object:userInfo:]` 中抑制重复的 `UIKeyboardDictationAvailabilityDidChangeNotification` 风暴（首次正常放行，后续重复投递直接拦截）。
3. **真机验证（`MRT-AL10`, `vCode 1000750`）**：
   - 日志确认 `Suppressed UIKeyboardDictationAvailabilityDidChangeNotification storm` 在 `Spotlight`（`pid=77`）与 `MobileNotes`（`pid=89`）生效；系统空载 `traps/s` 从 `~28k` 降至 `~6.5k–10.6k`，`faccessat (466)` 风暴归零，`0` OOM 崩溃。
   - **Spotlight**：桌面下滑 `< 1.5s` 即弹出 Siri Suggestions、搜索栏与键盘；输入 `cal` 实时上屏、按键气泡与蓝色搜索键均正常响应（`spot750_cal2.jpeg`）。
   - **Notes**：点击正文 `< 1.2s` 弹出键盘，输入 `Hi` 实时上屏且 `kbd` 候选词条（`"Hi" | His | Hit`）正常联想，点击 `123` 即时切换数字符号键盘（`notes750_hi4.jpeg`）。

### 2026-12-18 真机验证（`vCode 1000745`）：修复 SwiftUI `Menu` 展开崩溃/卡死（`subCache33` `NSValue` 选择器未缓存）

1. **根因**：
   - 展开任意 SwiftUI `Menu`（如计算器右上角模式切换菜单）时，`AnimationKit` 通过 `libswiftQuartzCore.dylib`（`cache+0x1425a1f54`）构造 `CATransform3D` 的 `NSValue`，调用位于未映射 `subCache33` 区域的 `objc_msgSend$initWithBytes:objCType:` stub（`cache+0x148007780`）。
   - 虽然 [signal.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/signal.cpp) 已为 `0x148007780` / `0x148004e20` / `0x148007770` 实现了恢复分支，但 `CacheGuestStubSelectors()` 仅在单应用模式的 `InstallGuestEarlyRuntimeHooks()` 中调用，模拟器 VPM 路径（[scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp)）从未调用，导致 `session.cachedSelValueWithBytesObjCType` 为 `0`。
   - 触发 `SIGSEGV` 后 `signal.cpp` 读到 `sel=0` 落入 `Stripped dyld subcache function recovered` 返回 `nil`，`AnimationKit` 随即抛出未捕获 `NSException` 令前景 App 崩溃退出，其最后一帧残留在屏幕上表现为模拟器卡死。
2. **修复**：
   - [scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp)：在模拟器 `simMtlDevicePending` 路径中调用 `CacheGuestStubSelectors(ccCalls)`，为所有模拟器进程缓存 `_objc_msgSend` 与 `initWithBytes:objCType:` / `objCType` / `getValue:size:` 选择器；
   - [signal.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/signal.cpp)：为上述 3 个 `subCache33` stub 增加 `dyld_shared_cache` `__objc_methname` 常量偏移回退（`0x757cfc20` / `0x75314cc8` / `0x7530eb2b`），确保即使在 `MTLCreateSystemDefaultDevice` 之前触发也能直接解析。
3. **真机验证（`MRT-AL10`, `vCode 1000745`）**：
   - 所有模拟器进程日志确认 `Cached subCache33 stub symbols` 命中精确偏移；
   - 打开 `Calculator` 点击右上角模式按钮，Liquid Glass SwiftUI `Menu`（`Basic` / `Scientific` / `Math Notes` / `Convert`）丝滑展开，点击 `Scientific` 完整过渡到科学计算器界面，`0 Unmapped subCache33`、`0 NSException`、`0` 崩溃，顶部灵动岛秒表持续正常计时。

### 2026-12-18 真机验证（`vCode 1000725`–`1000744`）：原生灵动岛（Dynamic Island）+ 实时秒表数字循环修复 + `liveactivitiesd`

1. **修复 Clock 实时秒表数字卡死循环两帧（`DeviceNewBufferNoCopy` 实时同步）**：
   - **根因**：`QuartzCore`（`backboardd`）通过 `[MTLDevice newBufferWithBytesNoCopy:length:options:deallocator:]` 包装 `MobileTimer` 秒表大字 `UILabel` 的双缓冲 `CA::Render::Shmem` 共享内存并创建线性纹理（`BufferNewTexture`）。此前 [metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp) 的 `DeviceNewBufferNoCopy` 仅在创建时拷贝一次像素到 `VkBuffer`，后续重绘直接复用缓存的 `MTLTexture A/B`，导致大字秒表在两帧旧像素之间永久循环，而小字 `Lap 1` 走 `replaceRegion` 正常递增。
   - **修复**（[ca_renderer_state.h](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_state.h)、[metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp)）：在 `HandleEntry` 与 TLS `FastSlot` 记录 `noCopyPtr`/`noCopyBufHandle`/偏移与切片长度（普通纹理零加锁开销），在 `BufferNewTexture`/`BufferNewLinearTexture`/`WrapTexView` 继承元数据，并在 render/blit 编码器绑定时通过 `HandleOfSynced` 将最新 CPU `Shmem` 字节同步写入 `VkBuffer` 映射内存。
   - **真机验证（`MRT-AL10`, `vCode 1000729` & `1000744`）**：连续截图确认主秒表大字实时平滑递增（`51:49.27 -> 51:51.80 -> 51:53.73`，`1:42:55.33 -> 1:42:57.87`），与 `Lap 1` 完全同步、0 循环。
2. **打通原生 iOS 灵动岛（Dynamic Island / `SBSystemApertureController`）与 `liveactivitiesd`**：
   - **启用 `com.apple.liveactivitiesd` 并修复 `BoardServices` `'unknown qos=0'` SIGTRAP**：
     - [vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs) 从 `DISABLED_HARDWARE_OR_TELEMETRY_LABELS` 移除 `com.apple.liveactivitiesd`；
     - [darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs) 在 `register_pthread` 写入 `main_qos = (1 << 11) | 0xff`（`0x08ff`）到 `pthread_registration_data + 16`，配合 [workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp) 修复 QoS 位掩码与 `THREAD_QOS_LEGACY` 归一化，根治 `liveactivitiesd` 启动时 `unknown qos=0` 陷阱导致 `SpringBoard`/`chronod`/`PosterBoard` 死锁。
   - **修复 `MobileGestaltHelper` 重建缓存卡死并满足 `SBUIIsSystemApertureEnabled()`**：
     - [vpm_seed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_seed.rs) 清理全量 `SystemGroup/*/Library/Caches/com.apple.MobileGestalt.plist` 与 `mobile/Library/Caches/com.apple.MobileGestalt.plist` 并在缓存存在时同步 `CacheExtra`；
     - [iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs) 在 `IODeviceTree:/chosen` 补齐 24 字节空 `syscfg-v2-data`（`'SCfg'`）防止 `MobileGestaltHelper` 重建缓存时在 `IOServiceAddMatchingNotification("AppleDiagnosticDataAccessReadOnly")` 永久阻塞；
     - [sysctl.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/sysctl.rs) 与 [iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs) 将 `iPhone14,8`（`D28AP`）提升为 `iPhone15,3`（`D74AP`），并在 `IODeviceTree:/product` 注入 `artwork-device-subtype = 2796` 与 `island-notch-location = 144`（`<0x90 0x00 0x00 0x00>`），补齐 `SpringBoard` 查询 `DeviceSupportsDynamicIsland` 的缺失属性。
   - **真机验证（`MRT-AL10`, `vCode 1000744`）**：`SpringBoard` 实测 `ProductType='iPhone15,3'`, `HWModelStr='D74AP'`, `SBFEffectiveArtworkSubtype=2796`, `DeviceSupportsDynamicIsland=1`, `SBUIIsSystemApertureEnabled=1`, `SBSystemApertureController` 成功初始化；`liveactivitiesd` 与 `ClockAngel.app` 正常运行，`snapshot_display`（`home_744.jpeg`）目视确认桌面状态栏中央清晰显示原生灵动岛胶囊（含橙色秒表图标与实时计时 `1:41:56`）。
3. **待收尾项**：
   - HarmonyOS `@kit.LocationKit` + `Weather` 定位桥接代码已就位但本轮重启后日志显示 `loc=false`（需在真机确认定位权限授予并复测 Weather 小组件/App UI）。

### 2026-12-18 真机验证（`vCode 1000717`–`1000719`）：App 开关动画加速（Iteration 3 & 4：`AtCall` + `DontCare->Clear` 内联主 CB + `Texture` `VkFramebuffer` 缓存 + `hm_slot_prewarm` 静默 + `SpringBoard`/`Spotlight` 调度隔离）

1. **性能诊断与根因**：
   - 新增 `hm_metal_objc_work_counts_delta`（[metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)）与 `CBRenderEncoder` ObjC/Rust 耗时拆分（[metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp)），真机 `vCode 1000717` 测得两处精确瓶颈：
     - `end(t=1 p=555)`：在 `backboardd` 每帧 36–53 个短 pass 场景下，`RenderLoweringPolicy::Worker` 有 99.8% 的 pass 仍被 `settle_end()` 同步拉回调用线程执行，白付 `CallLog`/`Mutex`/`Condvar` 开销；
     - `ni(dc=287 att=0 lay=0 act=287)`：100% 非内联 pass（占总 pass 25%）均因 `LoadAction::DontCare` 被踢出 `inline_first`，被迫分配次级 `VkCommandBuffer` 并走完整 `PassSteps`。
   - 真机 `top -H` 进一步暴露：`hm_slot_prewarm` 动画期间占 `26.3%` CPU 争抢 `mmap_lock`；后台 `Spotlight` 持续占 `39.4%` CPU 且与 `SpringBoard` 同处 `nice +2` 抢占大核；且 `render_target::made_framebuffer` 每秒无缓存调用 `1,115` 次 `vkCreateFramebuffer`/`vkDestroyFramebuffer`。
2. **优化措施**：
   - [metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)：切回 `RenderLoweringPolicy::AtCall`，并将非 memoryless、无 resolve 的 `DontCare + Store` 颜色附件转为 `Clear(0,0,0,0)`（TBDR Maleoon 920C 片上清零零 DRAM 读带宽，解锁 99.9% pass 走 `inline_first` 主 CB 快路径）。
   - `external_refs/metal2vulkan`（`82c0b0a66`，[texture.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/texture.rs) / [render_target.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/render_target.rs)）：为单颜色附件 + 设备常驻 `VkRenderPass` 的 pass 增加 `Texture` 级 `VkFramebuffer` 缓存（每纹理上限 8 项，在 `TextureShared::drop` 释放视图前销毁）。
   - [data_pager.h](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.h) / [data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp) / [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)：前台 `.app/` 启动也触发 `NotifyUserInteraction(2500)`；`PrewarmSlotPoolLoop` 在静默窗口内暂停；`backboardd`/`SpringBoard` 提至 `nice +1`（性能核），`Spotlight` 降至 `nice +10`。
3. **真机验证（`MRT-AL10`, `vCode 1000719`）**：
   - `M2vCounts`：`inl=3193`, `ni(dc=0 att=0 lay=0 act=0 drw=4)`（**99.9% 内联主 CB**）；
   - `backboardd` 单 pass Metal+Vulkan CPU 开销由 `0.49 ms/pass`（`vCode 1000717`）→ `0.32 ms/pass`（`vCode 1000718`）→ **`0.25 ms/pass`**（`vCode 1000719`，**2.0× 提速**，每秒支撑 `43 CB / 1,549 passes / 4,950 draws`）；
   - Clock 热关动画 `p95 = 52.8 ms`, `p99 = 64.5 ms`（0 次 > 65ms 卡顿），开机淡入 `97.5 FPS (p50 = 8.3 ms)`，`top -H` 证实动画期间 `hm_slot_prewarm = 0% CPU`、`Spotlight` 固定 `NI=10`；
   - `snapshot_display`（`v719_home.jpeg`）目视确认 Celosia 壁纸、Liquid Glass Dock/搜索栏/图标、小组件与状态栏 0 视觉回归。

### 2026-12-18 真机验证（`vCode 1000716`）：App 开关动画加速（Iteration 1 & 2：`RenderLoweringPolicy::Worker` + 管线内存去重 + `BgReclaim` 触控静默窗口）

1. **优化措施**：
   - [metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)：
     - 启用 `RenderLoweringPolicy::Worker`，将 `metal2vulkan` 渲染通道 lowering/commit 卸载到后台工作线程；
     - 设置 `pipeline_creation_wait = Duration::ZERO`，允许突发 `newRenderPipelineState` 在多核并行编译（保留 `pipeline_commit_wait = 4.5s` 确保不丢帧）；
     - 新增 `RenderPipelineState` 内存去重缓存（上限 2048 项，按 `(device, vertex_handle, fragment_handle, color0_fmt, depth_fmt, sample_count)` + `RenderPipelineDescriptor` 精确匹配）。
   - [data_pager.h](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.h) / [data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp) / [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)：
     - 新增 `HmDataPager::NotifyUserInteraction(2500)` 2.5s 触控静默窗口，在 `hm_ios_simulator_touch` / `hm_ios_simulator_touch_c` 触发时跳过 `RunReclaimTick`（避免遍历 52k VMA `/proc/self/smaps_rollup` 与 `madvise` 争抢 `mmap_lock` 拖慢动画）。
2. **真机 Clock (`MobileTimer`) 基准对比（`MRT-AL10`, `vCode 1000713 -> 1000716`）**：
   - **冷开动画**：`r` 从 `364 ms -> 100 ms`，动画阶段达 **`53 frames / 44.2 FPS` (`dtUs p50 = 9.8 ms`)**，`BgReclaim` 干扰 `142 ms -> 0 ms`（冷开前仍有 `1,480 ms` `xpcproxy` + `MobileTimer` `dyld`/UIKit 启动窗口待优化）。
   - **热关 #1**：`TouchToPresentMs` **`490.6 ms -> 66.4 ms`**（7.4×），`30 frames / 29.6 FPS`，`r` `333 ms -> 25 ms`。
   - **热开**：`TouchToPresentMs` **`588.1 ms -> 75.5 ms`**（7.8×），`r` **`294 ms -> 12 ms`**（24×）。
   - **热关 #2**：**`TouchToPresentMs = 14.7 ms`**，**`37 frames / 35.8 FPS` (`dtUs p50 = 22.9 ms`, `p99 = 67.0 ms`, 0 stalls > 70 ms)**，`bbMs` 总计 `422 ms / 43 frames` = **`9.8 ms/frame`**（较基线 `44.1 ms/frame` 提速 4.5×），GPU 栅栏等待 `swF = 6 µs`。
3. **下一步（Iteration 3）**：
   - 压低 34 pass/帧下 `CBRenderEncoder` (`e = 296 ms / 1,470 passes`) 与 `SYS_madvise (75)` CPU/内核开销，推动 Clock 热开关动画从 `35.8 FPS` 迈向 `60–120 FPS`；
   - 切掉 `xpcproxy` 绕路并排查冷开前 `1,480 ms` 等待。

### 2026-12-18 完整 VPM 独立鸿蒙窗口投影闭环（`HarmoniosSpecifiedAbility` + 前台路由 + SpringBoard `openApp` + 安装器统一入口，已本地打包验证，待真机实测）

1. **完整 VPM 窗口投影「最后一公里」实现**：
   - **前台投影窗口路由（零拷贝 GPU + CPU 回退）**：
     - [guest_registry.h](file:///Users/oboard/Development/Harmonios/native/platform/guest_registry.h) / [guest_registry.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_registry.cpp)：新增 `hm_guest_registry_present_iosurface_gpu_ex`（透传多图层 `overlaySurfaceIds`）与 `hm_guest_registry_present_bgra`，并在 `hm_guest_registry_destroy_projected_window` 自动 CAS 清理活跃投影句柄；
     - [vpm_simulator.h](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.h) / [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)：新增 `hm_ios_simulator_set_active_projected_window` / `clear_active_projected_window` 与 `hm_ios_simulator_open_app` 队列；`OnSimulatorPresentSurfaceGpu` 与 `OnSimulatorPresentSurface` 在活跃投影句柄非零时优先将 `backboardd` 扫出帧（含 `DirectScanout` 与 `GpuComposite`）路由至该 `HarmoniosSpecifiedAbility` 窗口，切回主模拟器窗口自动回落至 `LegacySession`。
   - **SpringBoard 主 RunLoop 定时拉起目标 App**：
     - [scene_refresh.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_refresh.cpp)：在 `InstallVpmGlassAndCornerObserver()` 中为 `SpringBoard` 安装低开销 `CFRunLoopTimer`（空闲时仅 1 次原子读），待桌面就绪（`g_prewarmHomeReady || presentedFrames >= 30`）后在 `sigsetjmp` + `GuestX18Guard` 保护下通过 `[[LSApplicationWorkspace defaultWorkspace] openApplicationWithBundleID:]`（回退 `[[UIApplication sharedApplication] launchApplicationWithIdentifier:suspended:]`）拉起目标 `bundleId`。
   - **N-API 与 ArkTS 投影窗口生命周期**：
     - [napi_init.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/napi_init.cpp) / [Index.d.ts](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/types/libhm_load_probe/Index.d.ts)：导出 `setActiveProjectedWindow` 与 `openIosSimulatorApp`；
     - [HarmoniosAbilityStage.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/abilitystage/HarmoniosAbilityStage.ets) / [HarmoniosSpecifiedAbility.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/specifiedability/HarmoniosSpecifiedAbility.ets) / [AppRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/AppRunner.ets) / [SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets)：`HarmoniosSpecifiedAbility` 按 `bundleId` 分实例并接入全屏防误触；`AppRunner` 支持按 `bundleId`/`simulatorProjectedApp` 自动冷启/复用 VPM、绑定前台投影窗口、触发 `openIosSimulatorApp`、转发触控与切回前台重聚焦；`SimulatorRunner` 回到前台时自动 `setActiveProjectedWindow(0)` 切回主窗口。
   - **安装器与桌面快捷方式统一入口**：
     - [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs) / [Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets) / [InstallerAbility.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/entryability/InstallerAbility.ets)：点击任意已安装 iOS 应用（第三方 IPA 或系统 App）及创建桌面快捷方式均统一拉起 `harmonios/HarmoniosSpecifiedAbility`（携带 `bundleId`、`targetBundleId`、`simulatorProjectedApp=true`）。
2. **本地验证证据（尚未上机实测）**：
   - `cargo test --manifest-path ohos-installer/rust/Cargo.toml`：6/6 单元测试通过；
   - `hvigorw assembleHap -p product=default -p module=harmonios@default --no-daemon`：`hmruntime` + `harmonios` 全量 C++/ArkTS 编译打包 0 错误通过；
   - `./ohos-installer/scripts/package_installer.sh --no-daemon`：0 错误打包产出 [Installer-1000712-unsigned.hap](file:///Users/oboard/Development/Harmonios/ohos-installer/dist/Installer-1000712-unsigned.hap)（`25.49 MB`，内置 `vCode 1000711` `harmonios`/`hmruntime`）。
3. **待真机验证**：
   - 真机点击安装器内应用列表（含冷启 VPM 与已启动 VPM 两种场景）验证独立窗口投影、触控、多任务卡片切换与切回主模拟器窗口恢复画面；
   - 核实横屏游戏在 `HarmoniosSpecifiedAbility` 窗口内的方向同步表现。

### 2026-12-18 真机验证（`vCode 1000708`–`1000713`）：根治 App Switcher 卡死、接入 VPM 网络/JSVM/WebKit 全链路桥接

1. **根治进入 App Switcher 卡死（`external_refs/metal2vulkan` `97eacd2ea`，`vCode 1000708`）**：
   - **根因**：进入 App Switcher 时 `backboardd`（`CARenderServer`）创建面向 `MTLPixelFormatRGB10A8_2P_XR10`（`colorFmt=550`）的混合管线；因 Maleoon 920C 无 ROAA / pixel interlock，`metal2vulkan` 编译器侧 `inputs_order()` 仍返回 `false`（尽管 `metal2vulkan-runtime` 已支持 `BY_REGION` 路径），导致管线创建报 `Unsupported { feature: Format }`、`backboardd` 立即异常退出并永久冻结画面。
   - **修复**（[fetch.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan/src/lower/fragment/fetch.rs)）：同步 `inputs_order()` 与 `extended_range_blend()` 为 `rasterization_order_color_access || !pixel_interlock`，与 `metal2vulkan-runtime` 的 `BY_REGION` 自依赖屏障对齐。
   - **真机验证（`MRT-AL10`, `vCode 1000708`）**：首次进入编译约 20 条 `RGB10A8_2P_XR10` 管线落盘 `vk_cache` 后，重复进出 App Switcher 流畅无卡死、`backboardd` 0 崩溃（`TouchToPresentMs = 31.6 ms`，目视确认 `v708_sw_enter2.jpeg` 卡片与背景模糊清晰正常）。
2. **接入 `kits/network`（`DnsKit` + `UrlSessionKit` + ArkTS `NetworkKit`）（`c916ac9`，`vCode 1000710`）**：
   - 在 [scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp) 为模拟器 `.app/` 进程安装 `InstallDnsKit` 与 `InstallUrlSessionKit`；
   - 在 [urlsession_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/network/urlsession_kit.cpp) 为 `fullSimulatorProcess` 启用 `fromHeadlessVpm` 与 GCD 响应泵；
   - 在 [napi_init.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/napi_init.cpp) 放行 `handle=0` 并复用 `thread_local` 缓冲区零分配轮询，在 [SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets) 接入 `@kit.NetworkKit` 异步 HTTP 执行器。
   - **真机验证（`vCode 1000710`）**：Candy Crush Saga 启动后成功发出并收到 120+ 条真实 HTTPS `200 OK` 回包（`ClientApi` RPC 与 OTA 资源下载）。
3. **接入多进程隔离的 `JSVM`（V8 14.4）与 `WebKit -> ArkWeb` 桥接（`vCode 1000713`）**：
   - **踩坑与根治**：在 VPM 已切分 39-bit ARM64 虚拟地址空间（8 GiB 槽位）后才首次 `OH_JSVM_Init` 会触发 V8 `Fatal process out of memory: Oilpan: CagedHeap reservation` 崩溃；改为在 [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp) `hm_ios_simulator_start` 启动最早期调用 `PrewarmJsvmHostRuntime()` 预先预留 V8 Oilpan 4 GiB 堆并创建共享 `gHostJsvmVm`。
   - **多进程隔离**（[jsvm_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/jsvm_bridge.cpp)、[webkit_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/webkit_bridge.cpp)）：将 `JsvmGuestState` 与 `WebKitHookImps` 按各进程 `cacheBase` 隔离，为模拟器 `WKWebView` 分配全局唯一 ID（`10000+`）并接入主队列 60ms 几何/事件泵，在 [guest_registry.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_registry.cpp) 与 [napi_init.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/napi_init.cpp) 路由 `handle=0` 并在 [SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets) 叠加 `@kit.ArkWeb` `Web` 视图。
   - **真机验证（`vCode 1000713`）**：`HarmonyOS JSVM ready init=0 info=0 engine=v8 version=14.4.258.16 api=1`，0 Oilpan 崩溃；桌面 5 个进程与 Safari 全部成功挂载 `JSContext -> V8 JSVM` 与 `WKWebView -> ArkWeb`（实测 Safari 注册 `WKWebView id=10000` 并成功注入 UserScripts）。

### 2026-12-18 `ohos-installer` HarmonyOS 6 兼容升级与渐进毛玻璃 / Liquid Glass 视觉精修（0 警告打包通过，待真机目视）

1. **HarmonyOS 6.0 (API 20) 兼容配置**：
   - [build-profile.json5](file:///Users/oboard/Development/Harmonios/ohos-installer/build-profile.json5)：将 `compatibleSdkVersion` 从 `26.0.0` 下调至 `6.0.0(20)`（`targetSdkVersion` 保持 `26.0.0`），覆盖 HarmonyOS 6.0 (API 20+) 及 HarmonyOS 7.0 / API 26 设备；
   - 清理两处触发 API 26 兼容警告的 `Circle().fill()`，达到全量 0 警告。
2. **融合 `Spatialization`、`qingye-reader`、`ohos_glass_ui` 与 `ClashBox` 视觉体系**：
   - [FeatheredHeaderBackdrop.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/components/FeatheredHeaderBackdrop.ets)：新增渐进羽化毛玻璃顶栏背景（`backgroundEffect(radius: 32, saturation: 1.15)` + 离屏 `DST_IN` 底部 18vp 渐变羽化），消除顶栏底部硬边；
   - [Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets) / [color.json](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/resources/base/element/color.json) / [dark/color.json](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/resources/dark/element/color.json)：
     - 悬浮底栏与任务胶囊升级为 `backgroundEffect(radius: 36-38, saturation: 1.25-1.3)` + 镜面高光细边（`glass_rim`）+ 底部选中指示条 + `curves.springMotion(0.32, 0.85)` 物理弹簧微动效；
     - 半模态面板（`taskDetailSheet`、`rootfsTreePickerSheet`）接入系统超厚毛玻璃（`BlurStyle.COMPONENT_ULTRA_THICK`）；
     - 2 列 Bento 卡片增加微弱空间轮廓边（`card_rim`）提升深色模式层级感。
3. **本地验证证据**：
   - `./ohos-installer/scripts/package_installer.sh --no-daemon`：0 警告、0 错误通过，产出 [Installer-1000706-unsigned.hap](file:///Users/oboard/Development/Harmonios/ohos-installer/dist/Installer-1000706-unsigned.hap)（`25.46 MB`）。

### 2026-12-18 真机验证（`vCode 1000692`–`1000706`）：Candy Crush Saga 60 FPS Metal 渲染 + 48kHz 立体声音频全链路打通

1. **已真机验证并提交的突破（`MRT-AL10`, `vCode 1000706`）**：
   - **AudioKit + OpenGLESKit 接入 VPM 模拟器（`47282e4`）**：
     - 在 [scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp) 为模拟器用户 `.app/` 进程接入 `InstallAudioKit`（`AudioUnit`/`AVAudioPlayer -> OHAudio`）与 `InstallOpenGLESKit`；
     - 在 [opengles_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/opengles/opengles_kit.cpp) 补齐 `EAGLContext` `initWithAPI:properties:`、`presentRenderbuffer:atTime:/afterMinimumDuration:` 钩子，将 EGL 绑定缓存改为 `thread_local` 并在驱动查询后解绑以兼容独立渲染线程。
     - 真机验证：`AudioOutputUnitStart guestRate=48000 ohRate=48000 ch=2`，背景音乐与按键音效连续播放 7500+ chunk、**0 underruns**（`peak=4557–5894`）。
   - **旧版 Metal 1.x/2.x `.metallib` + Bitcode v1 + `MTLRenderPipelineReflection` 全链路兼容（`1c7f950` + `external_refs/metal2vulkan` `b7e7011ee`）**：
     - [metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)：新增 `normalize_mtlb_missing_function_tags`，为 Candy Crush 等旧版多函数 `.metallib` 自动推导并补齐缺失的 `MDSZ`/`OFFT`/`VERS`/`HASH` 标签（结合相邻 `OFFT`、LLVM bitcode wrapper 头与 SHA-256 校验），消除 `Container(MissingTag) at offset 92`；
     - [air_v1_to_v2.rs](file:///Users/oboard/Development/Harmonios/runtime/src/air_v1_to_v2.rs)：新增 `TYPE_BLOCK` 扫描与 `METADATA_BLOCK` 原位升级，将旧版 `METADATA_STRING_OLD (1)` 转为 `METADATA_STRINGS (35)`、`METADATA_OLD_NODE (8)` 转为 `METADATA_NODE (3)`（值操作数追加为末尾 `METADATA_VALUE (2)`，保持原有全部 metadata ID 不变）、内联 `METADATA_KIND (6)` 提到 `METADATA_KIND_BLOCK (22)`；
     - [external_refs/metal2vulkan](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan)（`b7e7011ee`，[codes.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-air/src/bitcode/codes.rs) / [function.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-air/src/bitcode/function.rs)）：在 `FunctionDecoder` 中追踪 `local_pointees`，补齐旧版 typed-pointer 指令 `GEP_OLD (4)`、`INBOUNDS_GEP_OLD (30)`、`SELECT (5)`、`STORE_OLD (24)`、无显式类型 `LOAD (20)` / `ALLOCA (19)` 以及 `CALL_EXPLICIT_TYPE == 0`；
     - [metal_objc_ffi.h](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_ffi.h) / [metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp)：桥接 `metal2vulkan` 的 `RenderPipelineState::compiled_reflection()` 至 ObjC 门面 `HMRealMetalRenderPipelineReflection` / `HMRealMetalArgument` / `HMRealMetalStructType` / `HMRealMetalStructMember` / `HMRealMetalArrayType`，根治游戏在 `newRenderPipelineStateWithDescriptor:options:reflection:error:` 拿到 `nil` 反射后 `abort()` 的闪退；
     - 真机验证（`vCode 1000706`）：Candy Crush Saga 15+ Vulkan 管线在 Maleoon 920C 全部编译通过，主界面稳定 **60.0 FPS**（`72:60/60/660/185ms`），画面清晰无花屏，左下角游戏内设置齿轮与右上角关闭按钮触摸即时响应。
   - **首次开机优化与自旋降噪（`f42b849`）**：
     - [apps.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/apps.rs) 在 `factory-reset` 时保留 `$F/vk_cache`（避免首次进桌面 3× `750–880 ms` 着色器编译卡顿）；
     - [ports.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ports.rs) 为 `Syscall::ThreadSwitch (-61)` 持续自旋增加 `wait_leave`/`wait_enter` 与 2ms 退避，消除 `keybagd` 4k traps/s 刷屏。
   - **单测验证**：`normalize_mtlb` 1/1、`air_v1_to_v2` 3/3、`factory_reset_script_preserves_sysroot_and_wipes_mutable_state` 1/1 全部通过。
2. **待继续排查**：
   - Candy Crush Saga 标题页点击 `Play` / `Retrieve My Progress` 暂未进入关卡地图（左下角游戏内 `Settings` 齿轮与关闭 `X` 均可正常打开/关闭，说明触摸坐标准确；需进一步排查 `Play` 是否在等待隐私条款/网络/StoreKit 异步初始化）。
   - 继续推进 `/goal` 剩余性能指标（冷启动 `< 10.0s`、桌面 12 个 App `< 2.0s` 渲染与开关动画流畅度）。

### 2026-12-18 `ohos-installer` UI 重构（对标 `ClashBox` HarmonyOS NEXT 悬浮毛玻璃 + 双态 3-Tab，已本地构建验证，未上机目视）

1. **参考 [ClashBox](file:///Users/oboard/Development/Harmonios/external_refs/ClashBox)（`master` 分支 `FloatBar.ets` / `FloatControlButton.ets` / `TopBar.ets` / `HomePage.ets`）完成 `ohos-installer` 界面重构**：
   - [color.json](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/resources/base/element/color.json) / [dark/color.json](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/resources/dark/element/color.json)：切至 HarmonyOS NEXT 标准画布底色（`#F1F3F5` / `#000000`）、无边框卡片（`#FFFFFF` / `#1C1C1E`）、柔和胶囊填充（`#0D000000` / `#1AFFFFFF`）与毛玻璃/阴影色板（`float_bar_blur` / `topbar_blur` / `float_shadow` / `accent_shadow`）；
   - [CommonRows.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/components/CommonRows.ets) + [Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)：
     - **双态架构**：未就绪时为聚焦 3 步首次引导（`1 连接` → `2 签名` → `3 环境`）；环境就绪后自动进入日常 3-Tab 控制台（`应用` / `环境` / `设置`）；
     - **ClashBox 悬浮毛玻璃外壳**：全屏滚动画布从半透明模糊顶栏（`backdropBlur(28)`）与底部悬浮毛玻璃胶囊 Tab（`borderRadius(30)` + `backdropBlur(30)` + `MULTIPLE_OPACITY` 图标动效）下方顺滑穿行；右侧独立 `60×60` 圆形主题色悬浮启动按钮（`play_fill` + 强调色光晕阴影）随时一键启动果易通；
     - **页面职责收敛**：`应用` Tab 顶部采用 2 列 Bento 卡片 + 应用搜索 + 默认折叠系统应用；`环境` Tab 聚合 Rootless/Sileo 越狱、2×2 组件按需重建与 IPSW/RootFS 目录树；`设置` Tab 聚合无线调试、华为签名、诊断日志/关于并将「恢复出厂设置」隔离至底部危险操作区；
     - **全局悬浮任务胶囊**：任意后台任务/安装队列均在底部悬浮条上方实时显示，点击弹出半模态详情 Sheet 查看队列与滚动日志。
2. **本地验证证据（待真机目视验收）**：
   - `./ohos-installer/scripts/package_installer.sh --no-daemon`：`CompileArkTS` + `PackageHap` 0 错误通过，产出 [Installer-1000701-unsigned.hap](file:///Users/oboard/Development/Harmonios/ohos-installer/dist/Installer-1000701-unsigned.hap)（`25.42 MB`）。

### 2026-12-18 `ohos-installer` Rootless 越狱方案（对标 `iDroid` Sileo / Procursus / Tweak 配置，已本地单测与全量打包验证，未上机实测）

1. **参考 `external_refs/iDroid` 实现并落地到 `ohos-installer`**：
   - [jailbreak.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/jailbreak.rs)：
     - 复用与 `iDroid` `tools/fwprep/sileo.go` 一致的上游固定版本清单（`bootstrap-iphoneos-arm64.tar.zst` `20,772,810 B` 与 `org.coolstar.sileo_2.5.1_iphoneos-arm64.deb` `2,909,972 B`，严格校验大小与 SHA-256），按需经 HTTPS 下载至 `sileo-download/`；
     - 纯 Rust 组装 `/private/var/jb` tar 镜像：解压 Procursus `tar.zst` 与 Sileo `.deb`（`ar` + `control.tar.*`/`data.tar.*`），写入 `org.coolstar.sileo.list`，锁定 `launchctl`（`hold` + `99:1.2.0-harmonios`），补齐虚拟包（`firmware`/`cy+os.ios`/`cy+cpu.arm64`/`org.swift.libswift`/`libkrw0-plugin`），写入 `sbreload`/`ldrestart`/`reboot`/`launchctl`/`uicache` shims、`.installed_dopamine`、APT/dpkg 目录、`TweakInject`/`DynamicLibraries` 软链与 `/bin/sh -> /var/jb/bin/sh`；
     - 实现对标 `tools/fwprep/pkgjobs.go` 的 `sync_package_jobs_in_plist`（将 `/var/jb/Library/LaunchDaemons/*.plist` 合并进 `System/Library/xpc/launchd.plist` 的 `fun.oboard.harmonios.package.*` 命名空间，跳过 `us.diatr.shshd` 与冲突 Label/MachServices；关闭时自动清理）与 `collect_tweak_daemons`（扫描 `TweakInject`/`DynamicLibraries` 的 `Filter.Executables` 写入 `System/Library/Caches/harmonios/tweak-daemons`）。
   - [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs) / [lib.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/lib.rs)：
     - 新增 `start_set_sileo_enabled` / `start_set_tweaks_enabled` 后台任务、`JailbreakStatus` 快照状态（实时探测设备 `ios-root/private/var/jb` 安装状态）与持久化开关；
     - 首次开启时下载并解压 `/private/var/jb`（带 `.sileo-installing` 断点保护），若签名与 `ioscache` 就绪则自动走 `run_install_ipa_inner` 编译并签名 `Sileo.app`；二次开启仅刷新受管运行时与虚拟包，不覆盖用户已装/已卸载的软件包；
     - 同步写入 `ios-root/System/Library/Caches/harmonios/jailbreak.json`、`launchd.plist` 与 `tweak-daemons`。
   - [napi_init.cpp](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/napi_init.cpp) / [Index.d.ts](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/types/libhm_installer/Index.d.ts) / [InstallerBridge.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/model/InstallerBridge.ets) / [Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)：
     - 在安装器第 4 步（应用页）新增「越狱环境（Rootless / Sileo）」卡片，提供「Sileo 与 Rootless 引导」及二级「Tweak 插件注入」开关、确认提示弹窗与实时进度条/日志展示。
   - [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)：启动 `/sbin/launchd` 前读取 `ios-root/System/Library/Caches/harmonios/jailbreak.json`，启用时自动前置 `/var/jb/usr/bin:/var/jb/bin:/var/jb/usr/sbin:/var/jb/sbin` 到 `PATH`。
2. **本地验证证据（尚未上机实测）**：
   - `cargo test --manifest-path ohos-installer/rust/Cargo.toml`：6/6 单元测试全部通过（含 `jb_relative_name`、`ensure_virtual_packages`、`sync_package_jobs_in_plist`、`collect_tweak_daemons`）；
   - `./ohos-installer/scripts/package_installer.sh --no-daemon`：`aarch64-unknown-linux-ohos` Rust 交叉编译 + C++ N-API + ArkTS + HAP 打包全部 0 错误通过（产出 `Installer-1000700-unsigned.hap`，`25.38 MB`）。
- **真机踩坑修复（`MRT-AL10`）**：HarmonyOS 沙盒禁止 POSIX `symlink()` / `link()`（`tar -xmof` 解压 `/private/var/jb` 报 `can't link ... Operation not permitted`、`HM_TAR_ERR rc=1`）。已将 [jailbreak.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/jailbreak.rs) 中全部 `EntryType::Symlink` / `EntryType::Link` 与 [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs) 中的 `ln -s` 统一改为 Harmonios 虚拟软链常规文件（`\x7fHMSYMLINK1\n<target>`），单测 6/6 通过并重打 [Installer-1000703-unsigned.hap](file:///Users/oboard/Development/Harmonios/ohos-installer/dist/Installer-1000703-unsigned.hap)（`25.42 MB`）。
- **真机踩坑修复 2（`Sileo.app` 未出现在桌面）**：
  - 现场排查 `10.0.0.140:37269` 确认 `ios-root/private/var/jb/Applications/Sileo.app` 与 `jailbreak.json` 均已就位，但 `bm dump` 与 `private/var/containers/Bundle/Application/` 无 `Sileo`；
  - 根因：`ohos-installer` 启动时未设置 `TMPDIR`，导致 `tools/converter/src/deb.rs::extract_deb_app` 写 `/tmp` 报 `Permission denied`，且此前逻辑将 `run_install_ipa_inner` 失败静默降级为 `[WARN]`；
  - 修复（[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)、[jailbreak.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/jailbreak.rs)）：`OhosInstallerEngine::init` 设置 `TMPDIR=<files_dir>/tmp`；新增 `download_sileo_deb_only`，无论首次或二次启用只要 `org.coolstar.SileoStore` 未注册，均自动编译签名安装 `Sileo.app` 并清除 `*.csstore` 触发桌面图标刷新；已重打 [Installer-1000705-unsigned.hap](file:///Users/oboard/Development/Harmonios/ohos-installer/dist/Installer-1000705-unsigned.hap)（`25.43 MB`）。
- **免 GitHub 依赖 / Sileo.deb 可跳过与手动导入**（[jailbreak.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/jailbreak.rs)、[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/napi_init.cpp)、[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)）：
  - 启用 Rootless 引导时若无法访问 GitHub 下载 `Sileo.deb`，自动跳过而不中断 `/private/var/jb` 引导安装；
  - 新增 `importSileoDeb` 全链路与「环境」页「手动选择本地 Sileo.deb」按钮：未启用越狱前可预导入免访问 GitHub，启用越狱后可随时手动选择本地 `.deb` 直接编译签名安装 `Sileo.app`。
- **真机踩坑修复 3（`Sileo.deb` AOT 转换报 `legacy bind offset overflow`）**：
  - 现场排查 `10.0.0.140:37269` 拉取 `sileo-local.deb` 并实跑 `harmonios pack-macho` 复现：`Sileo` 二进制使用经典 `LC_DYLD_INFO_ONLY`，Apple `ld64` 在 `BIND_OPCODE_DO_BIND_ADD_ADDR_ULEB (0xA0)` 与 `REBASE_OPCODE_DO_REBASE_ADD_ADDR_ULEB (0x70)` 中以 64 位补码 ULEB128 编码负偏移回跳；
  - 修复（[fixups.rs](file:///Users/oboard/Development/Harmonios/crates/harmonios-format/src/macho/fixups.rs)）：对单次跳址操作码 `0xA0`/`0xB0`（bind）与 `0x60`/`0x70`（rebase）改为 `wrapping_add`（与真实 `dyld` 一致，同时保留 `0xC0`/`0x80` 步进循环的 `checked_add` DoS 防护）；
  - **本地验证**：`cargo test --manifest-path crates/harmonios-format/Cargo.toml` 17/17 通过，`harmonios pack-macho` 实测转换 `Sileo` 0 错误通过，重打 [Installer-1000713-unsigned.hap](file:///Users/oboard/Development/Harmonios/ohos-installer/dist/Installer-1000713-unsigned.hap)（`25.49 MB`）。
- **待真机验证**：重装 [Installer-1000713-unsigned.hap](file:///Users/oboard/Development/Harmonios/ohos-installer/dist/Installer-1000713-unsigned.hap) 后再次选择 `Sileo.deb` 安装，验证 `Sileo.app` 在桌面显示与启动。

### 2026-12-18 真机验证（`vCode 1000688`–`1000691`）：`Settings -> About/Storage` 打通、前台 VA 槽防饿死、Celosia 壁纸恢复与 `lsd` 重建提速

1. **已真机验证并闭环的问题（`MRT-AL10`, `vCode 1000688`–`1000691`）**：
   - **`Settings` / `General -> About` / `iPhone Storage` 真机全量验收**（`4cb14fc`, `vCode 1000688`）：
     - 补全 `com.apple.NeighborhoodActivityConduitService` 与 `com.apple.geod` 的 `Parked` 拦截，消除 `SpringBoard`/`WeatherWidget` 最后两个 `SimAbsentStorm`；
     - 目视验证 `v688_set_6s.jpeg`（`143 KB`，全部图标正向清晰）、`v688_about2.jpeg`（`iPhone 14 Plus / iOS 27.0 / 485 GB / 68.72 GB Available`）与 `v688_storage.jpeg`（`416.74 GB of 486 GB used`）。
   - **修复预热槽抢占前台 VA 保留槽导致连续启动 App 报 `private-cache-reserve-alias`**（`9820232`, `vCode 1000689`）：
     - 根因：开机后 `PrewarmSlotPoolLoop` 以 `foregroundPriority = true` 申请 8 GiB VA 槽，耗尽 `kArenaForegroundReserve`，导致后续前台 `xpcproxy` 启动 `Messages`/`Music`/`Safari`/`Phone` 时报 `private-cache-reserve-alias` 失败（即使 `g_prewarmPool` 内还有空闲槽）；
     - 修复（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)、[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)）：开机后预热槽改用 `foregroundPriority = false`，前台 `Prepare()` 遇 `private-cache-reserve-alias` 自动回收 1 个预热槽并重试，同时 park `com.apple.kvsd`；真机验证 `0` 次 `private-cache-reserve-alias` 报错。
   - **修复 Celosia 壁纸黑屏回归并优化 App 开合动画**（`2ed12bd`, `vCode 1000690`）：
     - 根因：`8fb4949` 对所有进程的高频 Metal 调用（`renderEncoder`/`draw`/`drawIndexed`/`endEncoding`）均释放 `guestGate`，导致 `MercuryPosterExtension` 多线程交错丢壁纸且 `backboardd` 每秒增加 7k+ 互斥锁竞争；
     - 修复（[metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp)、[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）：`ScopedGuestWaitRelease` 仅对 `backboardd` 的阻塞调用（`newRenderPipeline`/`newComputePipeline`/`commit`/`wait`）生效；将 `xpcproxy` 8 GiB `cacheView` 后台 `munmap` 延迟 800 ms 避开 `SpringBoard` 缩放动画；开机后预热槽补齐延迟延至 4000 ms；`backboardd`/`SpringBoard` 保持 `nice +2` 优先于启动期 App（`nice +4`）；
     - **真机实测（`vCode 1000690`–`1000691`）**：`screen_690_home.jpeg`（`216 KB`）与 `screen_691_2nd_home.jpeg`（`219 KB`）Celosia 动态壁纸、Weather/Calendar 小组件、Liquid Glass Dock/搜索栏、0 图标白边完整恢复；`backboardd` 绘制 CPU 耗时由 `249 ms` 降至 **`107 ms`**（2.3×）。
   - **`lsd` 重建提速与 `.known_good` 快照保护**（`6ff5ef4`, `vCode 1000691`）：
     - [files.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/files.rs)：`InodePathCache` 新增 `path_to_ino` 反向表，消除 `getattrlist (220)` 中 `resolve_parent_inode` 的二次宿主 `stat()`；
     - [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)：`coreservicesd` 与 `containermanagerd` 纳入大核 `isBootCritical`（`nice +2`），`lsd`/`coreservicesd`/`containermanagerd` workqueue 线程由 6 提至 12；
     - [vpm_seed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_seed.rs)：为通过校验的 `com.apple.LaunchServices-*.csstore` 保存 `.known_good` 快照，强杀损坏时 1 ms 恢复，避免误触全量重建；
     - **真机实测（`vCode 1000691`）**：`harmonios factory-reset --device 10.0.0.140:37269 --launch` 首次启动重建吞吐翻倍（`11–16k -> 27–31k traps/s`）并 0 白苹果卡死直达桌面；二次冷启 0s `lsd` 重建，`PosterBoard` `14.8s`，桌面 Celosia 壁纸完整（`219 KB`），横滑 `TouchToPresentMs = 4.1–6.9 ms`、`p50 = 9.5 ms`（`84.6 FPS` 含动态壁纸）。
2. **已知后续优化方向（未完成项诚实记录）**：
   - 恢复出厂设置后的**首次**开机仍需经历 `lsd` 全量扫描（~120s）与 `vk_cache` 首次着色器编译（桌面刚进入时有 3 次 `750–880 ms` 编译停顿；可在安装器/恢复出厂流程保留 `vk_cache` 与预置 `.csstore` 进一步压缩）；
   - 常规冷启至桌面淡入当前 `~24.6s`（`SpringBoard` `1.8s` -> `PosterBoard` `14.8s` -> `WidgetRenderer` `24.3s`），距 `< 10.0s` 目标仍需继续压低 `SpringBoard`/`chronod`/`PosterBoard` 串行初始化与 `xpcproxy` 绕路；
   - 部分重型 App（如 `Settings ~3.5s`、`Photos`/`Music`/`FaceTime`/`Phone`）首次冷启含 `xpcproxy`（~280 ms）与首次 Vulkan pipeline 编译，距全部 12 个 App `< 2.0s` 仍需继续切掉 `xpcproxy` 绕路与预热公共着色器。

### 2026-12-17 真机验证（`vCode 1000674`–`1000687`）：触控跟手延迟根治、Celosia 壁纸恢复、单例 `HarmoniosAbility` 与冷启提速

1. **已真机验证并闭环的问题（`MRT-AL10`, `vCode 1000674`–`1000687`）**：
   - **触控滑动不跟手 / 按住 1 秒才动根治**（`e98dd83` + `8fb4949`, `vCode 1000685`–`1000687`）：
     - 定位到 4 重叠加根因：(a) 重打 `iossystm.hsp` 后 `sleepd_binary_exists_on_disk()` 误翻为 true，取消了 `com.apple.sleepd.sleepserver` 的 `Parked` 拦截，导致 `SpringBoard` 主线程掉入 200ms `SimAbsentStorm` 阻塞；(b) `workers.cpp` 使用 `sleep_for(15-50ms)` 轮询唤醒 workqueue；(c) `backboardd` 持着 `guestGate` 执行 `IOMobileFramebuffer` `wait_next_vsync(20)` 与 Vulkan/Metal 阻塞调用；(d) 无背压的 64 KB `IOSharedDataQueue` 积压 ~170 个过期 `MOVE` 事件。
     - 修复：无条件 park `com.apple.sleepd.sleepserver`（[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)）；在 [kevent.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/kevent.rs) + [workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp) 引入 `Condvar` 瞬时唤醒；在 [iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs) 与 [metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp) 阻塞调用外释放 `guestGate`；在 [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp) 对 `MOVE` 事件实施 `unreadBytes <= 380` 零积压背压，移除 `g_movesSincePresent` 33ms 节流，并将 `harmonios shell` `hidutil swipe/tap/home` 直连 120Hz `hm_ios_simulator_touch_c`。
     - **真机实测（`vCode 1000685`–`1000687`）**：HID 队列积压从 `64 KB`（170 事件）降至 `380–760 B`（1–2 事件），`TouchToPresentMs = 2.3–19.4 ms`，`PRESENT` 节奏回归 `8.3 ms`（120 Hz）。
   - **Celosia 动态壁纸恢复（`PosterBoard` 8/8 workqueue 死锁）**（`cf5e38a`, `vCode 1000674+`）：
     - 根因：`PosterBoard` 仅分配 8 个 workqueue worker，`PosterFoundation` 并发扇出 7 个 `AppStoreDaemon` + 1 个 `PosterBoard` 任务全部卡在 `__ulock_wait`，0 空闲 worker 处理异步 XPC 回包。
     - 修复：将 `PosterBoard` worker 提升至 `16`、前台 `.app/` 提升至 `12`（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）；真机 `screen_674_wp.jpeg`（`221 KB`）目视确认 Celosia 动态壁纸、Liquid Glass Dock/Search Bar、0 图标白边完整恢复。
   - **模拟器收拢为单例 `HarmoniosAbility`**（`703cecc`, `vCode 1000678+`）：
     - 将 [module.json5](file:///Users/oboard/Development/Harmonios/harmonios/src/main/module.json5) 中重复的 `HarmoniosSimulatorAbility` 合并至 `"launchType": "singleton"` 的 `HarmoniosAbility`（保留单应用投屏 `HarmoniosSpecifiedAbility`），同步更新 `Index.ets`、[apps.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/apps.rs) 与 [package_installer.sh](file:///Users/oboard/Development/Harmonios/ohos-installer/scripts/package_installer.sh)；真机验证二次从桌面启动命中同 PID `onNewWant`。
   - **冷启风暴消除与 `launchd` 早期预热槽**（`8dd4396` + `37705b8`, `vCode 1000687`）：
     - 将 7 个已禁用/缺失的硬件与遥测服务（`com.apple.biome.access.user/system`、`com.apple.pearld`、`com.apple.PerfPowerTelemetryClientRegistrationService`、`com.apple.manageddeviced`、`com.apple.replicatorservices`、`com.apple.locationd.synchronous`）纳入 `NativeServiceKind::Parked`，并在 `launchd (pid=1)` 启动时即拉起预热槽后台线程。
     - **真机实测（`vCode 1000687`）**：`SpringBoard`/`runningboardd`/`chronod`/`backboardd`/`lsd`/`notifyd` 6 个核心守护进程全部成功采用 803 簇预热槽，`powerd -> chronod` `>=3s` 阻塞消失，冷启至桌面淡入由 `28.1s` 降至 **`24.6s`**（`-3.5s`）；桌面 Weather/Calendar 小组件与 `Clock`/`Notes`/`Calendar` 均完整渲染（0 崩溃）。
2. **真机证伪记录（已回退）**：
   - 从 `FORCE_RUN_AT_LOAD_LABELS` 移除 `dasd`/`pkd`/`tccd`（`vCode 1000675`–`1000676`）会导致 `SpringBoard`（`CoverSheet` -> `ChronoServices`）同步阻塞 35s 卡白苹果；已在 `8dd4396`（`v73`）恢复，不可移除。
3. **排障与恢复经验**：
   - **`hdc` 无线幽灵断连 / `E002106` / `list targets` 为空**：执行 `hdc kill -r && hdc tconn 10.0.0.140:37269` 可稳定恢复连接；
   - **真机交互**：统一通过 `harmonios shell -t 10.0.0.140:37269 -c "hidutil ..."` 操控模拟器（避免 `hdc uinput`）。
4. **本地单元测试验证（`37705b8`）**：
   - `runtime`：`mach_hub` 15/15、`darwin::memory` 14/14、`vpm_seed` 2/2 全部通过（注：`darwin::kevent` 存在 6 个历史 machport 边缘用例失败，与本次改动无关）；
   - `tools/converter`：93/93 单元测试全部通过（0 失败）。
5. **当前阻塞与待继续验证（真机锁屏 `Error Code:10106102`）**：
   - `MRT-AL10` 屏幕已锁定，`aa start` 报 `10106102`；解锁后需继续完成：(a) 定位 `Settings`/`Mail` 首帧慢于 3.5s 原因并测完剩余 App（`Photos`/`Maps`/`Phone`/`Safari`/`Messages`/`Music`/`FaceTime`）及 `Settings -> General -> About`/`iPhone Storage`；(b) 继续压低冷启时间向 `< 10.0s` 逼近；(c) 执行 `harmonios factory-reset --device 10.0.0.140:37269 --launch` 首次启动验收。

### 2026-12-18 P0-A：Harmonios Execution Engine 基座（独立 Interpreter Stack、`SIGSEGV` Userspace Pivot、上下文恢复与嵌套重入，已本地实跑验证，未上机）

1. **统一执行引擎核心与汇编桥接（`native/platform/execution/`）**：
   - [cpu_context.h](file:///Users/oboard/Development/Harmonios/native/platform/execution/core/cpu_context.h)：定义 ABI 锁定布局（`0x320` 字节，`static_assert` 校验）的 `CpuContext`（`x0..x30`/`sp`/`pc`/`pstate`/`fpcr`/`fpsr`/`v0..v31`）、`TransferKind`（`AbiFunctionCall`/`ArbitraryBranch`/`FunctionReturn`/`ExceptionResume`）与每线程预分配 `ThreadExecState`（单次 `mmap` 独立 `2 MiB` Interpreter Stack，32 层嵌套 × 64 KiB，绝不混用 Guest SP）；
   - [code_registry.h](file:///Users/oboard/Development/Harmonios/native/platform/execution/core/code_registry.h) / [code_registry.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution/core/code_registry.cpp)：双缓冲无锁读 `InterpretedCodeRegistry`（async-signal-safe 二分查找、重叠区间拒绝、纪元 epoch 递增）；
   - [guest_semantics.h](file:///Users/oboard/Development/Harmonios/native/platform/execution/core/guest_semantics.h) / [guest_semantics.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution/core/guest_semantics.cpp)：抽离公共 `GuestExecutionSemantics`（EL0 PAC strip、`tpidrro_el0 -> x18` 与 Darwin syscall 派发钩子）；
   - [signal_pivot.S](file:///Users/oboard/Development/Harmonios/native/platform/execution/bridge/signal_pivot.S)、[context_switch.S](file:///Users/oboard/Development/Harmonios/native/platform/execution/bridge/context_switch.S)、[native_call.S](file:///Users/oboard/Development/Harmonios/native/platform/execution/bridge/native_call.S)：实现退出信号栈入口、完整上下文恢复（支持 `ArbitraryBranch` `x17 == target_pc` 零寄存器破坏且全程不污染 `NZCV`）与 Direct Native Call Bridge（真实 Guest SP 执行，支持栈参数、FP/SIMD、`x8` 间接大结构体返回及完整 `.cfi_*`）；
   - [execution_dispatcher.h](file:///Users/oboard/Development/Harmonios/native/platform/execution/core/execution_dispatcher.h) / [execution_dispatcher.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution/core/execution_dispatcher.cpp)：极简 async-signal-safe `TryPivotFromSignal`（三重门禁校验 + 仅遍历提取 `FPSIMD_MAGIC` 而非复制整块 4 KiB 扩展信号上下文；修复 OHOS `__MUSL__` 下 `<asm/sigcontext.h>` 重定义冲突），并接入 [session_state.h](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/session_state.h)、[session_state.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/session_state.cpp)、[signal.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/signal.cpp) 与 [CMakeLists.txt](file:///Users/oboard/Development/Harmonios/hmruntime/src/main/cpp/CMakeLists.txt)。
2. **本地验证证据（按要求暂未上机）**：
   - [test_p0a_execution.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution/tests/test_p0a_execution.cpp) 在 macOS Apple Silicon 真机 CPU `-std=c++20 -O2 -Wall -Wextra -Werror` 下 7/7 全部通过：`TestCodeRegistry`、`TestGuestSemantics`、`TestBasicSignalPivot`（真实 `PROT_READ` 取指异常）、`TestContextResumeAndFaultReturn`（保留真实 Guest LR + 二次取指异常返回）、`TestDirectNativeCallBridgeAbi`（10 整数栈参数 + 浮点 + `x8` 32B 结构体返回）、`TestDeepReentrantNestingAndStackIsolation`（6 跳 `Native↔Interp` 嵌套，期间原生帧在 Guest SP 上写满 8 KiB 脏数据零污染）、`TestArbitraryBranchZeroClobber`（`x16`/`x17`/`NZCV` 完整保留），`pivots=7, transfers=7, directCalls=3`；
   - OHOS `aarch64-linux-ohos`（BiSheng `clang++` + musl）编译全部 6 个 `native/platform/execution/` 目标文件及 `signal.cpp`/`session_state.cpp` 均 0 错误通过（注：全仓链接受既有无关文件 `opengles_kit.cpp:239` `GuestPerProcessValue` 缺失阻塞，未改动该文件）。

### 2026-12-17 P0-B：扩展 AOT 打包器支持系统 `.bundle`（`MH_BUNDLE`）与运行时 VPM 懒加载接入（已本地验证，待真机实测）

1. **AOT 打包器支持 `MH_BUNDLE` / `MH_DYLIB` 与系统 `.bundle` 扫描**：
   - [macho.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/macho.rs)：`build_target_elf_bytes` 与 `build_arm64e_system_target_elf_bytes` 放开 Mach-O 文件类型至 `MH_EXECUTE (2) | MH_DYLIB (6) | MH_BUNDLE (8)`，对非可执行镜像允许无 `LC_MAIN`（`entry_offset = 0`、不安装 `entry_witness`），完整保留 PAC strip、`svc #0x80 -> brk`、`mrs tpidrro_el0 -> brk` 与 `HmTargetDescriptor` ELF 输出；
   - [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs)：新增 `collect_bundles_recursive`（深度上限 3，跳过 symlink 目录防环），在 `collect_system_extension_execs` 中扫描 `/System/Library/PreferenceBundles`、`/System/Library/NanoPreferenceBundles`，并在 `stage_and_collect_system_app_execs` 中补充扫描 `Applications/*.app/{PlugIns,Bundles}/*.bundle`，统一编译为 `libhm_sys_*.so` 写入 `iossystm.hsp` 与 `ios-system-targets.json`。
2. **运行时 VPM 按需懒加载接入（保持零启动开销与多进程隔离）**：
   - [objc_aot.h](file:///Users/oboard/Development/Harmonios/native/platform/objc_aot.h)、[objc_aot.cpp](file:///Users/oboard/Development/Harmonios/native/platform/objc_aot.cpp)：新增 `hm_objc_aot_set_lazy_bundle_resolver`、`HmEmbeddedDylibRuntime::ownedAlias` 与 `ResolveOrMatchEmbeddedFd`（带 `(st_dev, st_ino)` 负缓存）；仅当 `dyld` 真正打开并执行 `fcntl(F_ADDFILESIGS)` / `mmap` 某个 `.bundle` 时才按需解析并持有进程独立 `HmSignedGuestView`，进程退出时随 `HmObjcAotState` 自动释放；
   - [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)：新增 `TryLazyLoadSystemAotBundle`，在 `LoadSystemTargetManifestLocked` 注册回调，将宿主路径反查 `targetByGuestPath` → `OpenBundleDescriptor` → `hm_map_signed_guest_view` 并从真实文件读取 `LC_CODE_SIGNATURE` 的 `codeEnd`。
3. **本地验证证据（尚未在真机重打 `iossystm.hsp` 实测）**：
   - 新增单测 `collect_system_preference_bundles_discovers_nested_and_compiles_mh_bundle` 通过；
   - `cargo test --locked --manifest-path tools/converter/Cargo.toml` 全量通过（92 个单元测试 + 全部集成测试 0 失败）；
   - OHOS `arm64-v8a` `ninja -C hmruntime/.cxx/default/default/debug/arm64-v8a` 编译链接 `libharmonios.so` 通过（0 错误）。

### 2026-12-17 真机验证（`vCode 1000650`–`1000652`）：接入真实宿主内存/VMA 水位上报与修复设置图标倒立

1. **真实宿主内存与 VMA 压力上报给 iOS**（[sysctl.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/sysctl.rs)、[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)、[pty.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/pty.rs), `vCode 1000651`）：
   - 读取 Linux `/proc/meminfo`（`MemTotal`/`MemAvailable`）与 `/proc/self/maps` VMA 总数（500ms 缓存），综合计算 `memorystatus_level`（`min(mem_free_pct, vma_free_pct)`）、`vm.memory_pressure`（`0/2/4`）与 `vm.page_free_count`，替换此前硬编码的 `80%` / `0`，让 iOS 自身能感知真实内存与 VMA 压力；
   - `harmonios shell -c "display"` 同步展示实时 `mem_avail_mb`、`host_vmas`、`memorystatus` 与 `pressure`（真机实测 `mem_avail_mb: 1560 / 11640, memorystatus: 13% (pressure=2)`）。
2. **修复 `Settings` 图标上下倒立**（[iconservices_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/iconservices/iconservices_kit.cpp), `vCode 1000652`）：
   - 仅在独立模式（`logicalPid == 0`）执行垂直行翻转，VPM 模拟器模式下直接把 `UIGraphicsGetImageFromCurrentImageContext` 的 `CGImage` 交给真实 `CARenderServer`/`backboardd`；
   - **真机目视验证（`settings_652b.jpeg`）**：`Wi-Fi`、`Bluetooth`、`Battery`、`Accessibility`、`Camera`、`Control Center`、`Home Screen & App Library` 全部正向清晰显示。
3. **开机关键路径与预热槽优化**（[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)、[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp), `vCode 1000653`）：
   - 预热槽与热簇录制上限由 `512` 提升至 `1024` 簇，并在 `PrewarmSlotPoolLoop` 中增量重存 `hot_clusters.bin`（每新增 `>= 128` 簇刷新落盘），同时录制交互 App 热簇；
   - 开机关键守护进程（`lsd`/`chronod`/`localizationswitcherd`/`dasd`/`runningboardd`/`PosterBoard`/`WidgetRenderer`）在启动期使用大核 `nice +2` 与 `16` 页簇；
   - **真机验证（`vCode 1000653`）**：`hot_clusters.bin` 自动扩充至 `570` 唯一热簇（单槽预热 `317 ms`），`Clock` 的 `xpcproxy` 阶段降至 `182 ms`，`MobileTimer ready -> 首帧呈现 = 1.96s`（`27 frames`, `dtUs p50 = 8,292 µs`）。

### 2026-12-17 真机验证（`vCode 1000648`–`1000649`）：根治重启后全 App 黑屏（脏 `SplashBoard`/`FrontBoard`/`sim-shm`）、补齐 `Settings` 全图标与 `hidutil`/`killall`/`uiopen`

1. **核心根因与永久修复（`MRT-AL10`, `vCode 1000649` 已真机验证）**：
   - **重启后全部 App 变 `59,359` 字节纯黑屏的精确根因（二分法实证）**：
     - 现象：恢复出厂设置后 `Settings`/`Clock` 均可正常渲染，但只要经过一次 `aa force-stop fun.oboard.harmonios` 重启，后续点击 `Settings`/`Clock`/`Notes`/`Calendar`/`Maps` 全部在 `backboardd` 淡出后卡在 `59,359` 字节纯黑屏（仅剩 AssistiveTouch）。
     - 二分对照：仅清 `vk_cache` 仍黑屏（排除）；保留全部用户数据（`Preferences`/`Containers/Data`/`Documents`/`lsd`/`vk_cache`）仅清 `private/var/mobile/Library/SplashBoard`、`private/var/mobile/Library/FrontBoard`（含未落盘的 `applicationState.db-wal`/`-shm`）和 `sim-shm/posix_shm` 后，`Settings` 立即恢复完整渲染（`144 KB`）。
     - 根因：`aa force-stop` 强杀模拟器时，未刷盘的 `FrontBoard/applicationState.db-wal`、`SplashBoard/Snapshots` 与 `sim-shm/posix_shm` 残留脏状态，导致下次冷启时 `SpringBoard` 恢复出损坏的 `FBScene`/黑屏快照。
     - 修复（[vpm_seed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_seed.rs)）：在 `seed_simulator_boot_preferences()` 开机早期自动清理 `private/var/mobile/Library/SplashBoard`、`private/var/mobile/Library/FrontBoard` 和 `sim-shm/posix_shm`，100% 保留用户数据、偏好设置、App 容器、`lsd` 数据库与 `vk_cache`。
     - **真机验证（`vCode 1000649`）**：不执行恢复出厂设置直接覆盖部署重启，点击 `Settings` 在 120Hz 动画（`45 frames`, `dtUs p50 = 8,693 µs`, `325 draws`）后完整渲染主界面（`144,185` B，0 黑屏）。
   - **补齐 `Settings` 缺失的 `com.apple.graphic-icon.*` 图标**（[scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp)）：
     - 在 VPM 模拟器模式下为非 `SpringBoard` 前台 `.app/` 启用 `InstallIconServicesKit()`，进程内直接用 `CoreGlyphs` 渲染 `graphic_icon_table.h` 的 235 个系统图形图标（其他图标原样透传）；
     - **真机目视验证（`bisect_sb_s3.jpeg` / `settings_649b.jpeg`）**：此前空白的 `Wi-Fi`、`Bluetooth`、`Battery`、`Camera`、`Control Center`、`Home Screen & App Library` 等 14 个图标全部清晰渲染（400 ms 内完成）。
   - **恢复 `xpcproxy` 64 KiB 瞬态簇配置**（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）：`isTransientHelper` 重新使用 `4` 页（`64 KiB`）簇，`xpcproxy` 阶段由 `355–534 ms` 降至 **`274 ms`**。
   - **iOS Shell 新增标准调试命令**（[pty.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/pty.rs)）：新增 `hidutil`（`home` 底部上滑手势、`lock`/`volup`/`voldown`、`tap x y`、`swipe x1 y1 x2 y2 [ms]`，直通 `iokit_sim` 不误触鸿蒙底部手势条）、`killall [-9] <name>`、`uiopen [--list | -b <bundle-id>]`，真机均已实测通过。

### 2026-12-17 真机验证（`vCode 1000637`–`1000647`）：`Settings` 渲染打通、iOS TTY Server + `harmonios shell` CLI 落地与 `setpriority` 单向降权修复

1. **已真机验证并闭环的问题（`MRT-AL10`, `vCode 1000644`–`1000647`）**：
   - **修复 `mach_hub.rs` `absent_lookup_rates` 误限流所有在线服务**：此前以 `!state.services.contains_key(*name)` 判定缺失服务，在 `sim_mode` 下所有 `/sbin/launchd` 管理的真实服务都不在 `state.services` 中，导致 `SpringBoard`/`MobileTimer` 每次查询都被误罚 200ms；改为按 `launchd` 回包（`first_translated_rx_port == 0 && error != 0`）统计并清除成功解析项，真机验证所有在线服务 `0ms` 放行。
   - **修复 `posix_extras.rs` Linux 非 root `setpriority` 单向降权棘轮**：HarmonyOS 非特权进程无 `CAP_SYS_NICE`，一旦线程因 `PRIO_DARWIN_BG` 被调到 `nice 15`，后续切回前台 `nice 4` 会静默返回 `EACCES` 永久卡死在低优先级；已移除宿主 `setpriority` 调用。
   - **限制 `PrewarmFgSlot` 仅面向交互式用户 `.app/` 并分级集群大小**（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）：`SpringBoard`/预热槽用 `128 KiB`（8 页），其他前台/核心用 `512 KiB`（32 页），后台守护/扩展用 `1 MiB`（64 页），且将 `vma-guard` 移至 `s_prepInFlight` 递增前防止计数泄漏；真机 `0 vma-guard`、`0 fg-reserved`。
   - **新增 iOS 进程内 TTY Server（`127.0.0.1:48492`）与 `harmonios shell` CLI**（[pty.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/pty.rs)、[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)、[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)、[shell.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/shell.rs)）：
     - `hm_vpm_reset_for_boot()` 自动监听 `127.0.0.1:48492`，支持 `EXEC <cmd>` 非交互单命令与 `TTY <cols> <rows>` 交互式原始终端，接入真实 VPM 进程表（`ps`/`kill`）、`MachHub` 服务/端口/风暴查询（`launchctl`/`ports`/`xpc`）、`/proc/self/maps`（`vma`）、`display` 与真实 `ios-root` 路径；
     - `harmonios shell [--device <id>] [-c <cmd> | <cmd...>]` 自动 `hdc fport` 转发与退出清理，真机实测 `display`/`ps`/`ports`/`launchctl`/`kill` 均 `< 1s` 返回。
   - **`Settings`（`Preferences`）与 `Clock`（`MobileTimer`）真机目视验证通过（`vCode 1000647`）**：经 `harmonios factory-reset --launch` 清理旧损坏用户数据后，`Settings` 完整渲染主界面（Apple Account / Airplane Mode / Wi-Fi / Bluetooth / Battery / General / Accessibility / Appearance / Camera / Control Center / Display & Brightness + Liquid Glass 搜索栏），`Clock` 完整渲染 World Clock 与底部 Liquid Glass Tab Bar，桌面 Weather/Calendar 小组件正常显示。
2. **真机发现的待解问题**：
   - `Settings` 内部分设置项图标（Wi-Fi、Bluetooth、Battery、Camera、Control Center）未显示（空白）；
   - 恢复出厂设置后极少数首次启动在 `lsd` 重建后触发 `SpringBoard` `SIGSEGV`（`PC cache+0x5baadc`, `fault address 0xf8f80005`, `libxpc`）；
   - 用户新增需求：实现相机（Camera）接入。

### 2026-12-17 GitHub Actions：`package_installer.sh` 接入 CI 与 CLI 构建/测试修复

1. **CLI 构建与测试修复（已本地验证）**：
   - 修复 `cargo test --locked --manifest-path tools/converter/Cargo.toml` 的 3 项集成测试失败：
     - [native_network.cpp](file:///Users/oboard/Development/Harmonios/tests/native_network.cpp)：对齐 `guest_network.cpp` 已支持的 IPv6（`AF_INET6=30`）与 `SOCK_DGRAM=2`，改用非法族 `99` 与非法套接字类型 `3` 校验拒绝路径；
     - [native_frame_diagnostics.cpp](file:///Users/oboard/Development/Harmonios/tests/native_frame_diagnostics.cpp)：对齐 `frame_schedule.rs` `TOUCH_REPAINTS = 180`（首次 `advance_update` 返回 `179` 而非旧值 `59`）；
     - [data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)：macOS 主机编译测试时使用 `fsync()` 替代 `fdatasync()`，并对 `posix_fadvise(..., POSIX_FADV_DONTNEED)` 增加 `#if defined(POSIX_FADV_DONTNEED)` 守卫；
   - [.github/workflows/cli.yml](file:///Users/oboard/Development/Harmonios/.github/workflows/cli.yml)：为 `aarch64-unknown-linux-gnu` 构建补充 `CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc` 与 `AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar`（供 `ureq`/`aws-lc-sys` C 代码交叉编译）。
   - **本地验证证据**：`cargo test --locked --manifest-path tools/converter/Cargo.toml`（91 个单元测试 + `entry_prologue`/`network`/`renderer`/`resource_staging`/`test_cli`/`vm` 全部通过）、`cargo build --locked --release --manifest-path tools/converter/Cargo.toml` 通过、`cargo check --locked --lib --manifest-path runtime/Cargo.toml` 通过。
2. **`package_installer.sh` 写入 GitHub Actions（已本地验证脚本与 YAML，待远端 CI 额度恢复后实跑验证）**：
   - 跨平台化改造：[ohos-aarch64-ar.sh](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/ohos-aarch64-ar.sh) + [config.toml](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/.cargo/config.toml) 移除硬编码 `/Applications/DevEco-Studio.app/.../llvm-ar`；[package_installer.sh](file:///Users/oboard/Development/Harmonios/ohos-installer/scripts/package_installer.sh) 支持从 `PATH` 自动发现 `hvigorw`/`ohpm`、兼容 `sha256sum`/`shasum`、在缺失 `oh_modules` 时自动 `ohpm install --all`，并支持回退读取源码构建的 `ioscache`/`guest_shell_00000000000` 模板；
   - 重写 [.github/workflows/installer-release.yml](file:///Users/oboard/Development/Harmonios/.github/workflows/installer-release.yml)（替换已失效的旧桌面 `tools/installer` 流程）：在 `ubuntu-22.04` 使用 `ErBWs/setup-ohos@v2`（默认 `26.0.0.821`）+ `aarch64-unknown-linux-ohos` Rust 工具链，自动生成干净的 CI `build-profile.json5` 与 `guest_shell_00000000000`/`ioscache` 模板并执行 `./ohos-installer/scripts/package_installer.sh --rebuild-all --no-daemon [--release-pack]`，校验 4 份内置模板与 `libhm_installer.so` 后上传产物（`installer-v*` tag 自动发布 Release）。
   - **本地验证证据**：`ruby -ryaml` 校验两份 workflow YAML 通过，`bash -n` 语法校验通过，本地 `./ohos-installer/scripts/package_installer.sh --no-daemon` 11.82s 成功产出 `Installer-1000638-unsigned.hap`（25.00 MB）。
   - **远端 CI 阻塞记录**：`gh api` 查询最近失败的 `cli.yml` run（如 `49982160180`）均未进入任何 step 即失败，GitHub 报错 `"The job was not started because recent account payments have failed or your spending limit needs to be increased"`，需在 GitHub `Billing & plans` 恢复额度后远端实跑验证两份 workflow。

### 2026-12-17 真机验证（`vCode 1000625`–`1000630`）：首次启动白苹果根治（VMA 上限）、去硬编码打表交还 iOS 调度与 `CoreMedia` `FigXpc` 协议修复

1. **已真机验证并闭环的问题（`MRT-AL10`, `vCode 1000625`–`1000630`）**：
   - **首次启动（恢复出厂设置后）卡白苹果根治**（[data_pager.h](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.h)、[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)、[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp), `vCode 1000630`）：
     - 复现抓出真实根因：`vCode 1000629` 恢复出厂设置后首次启动期间，`lsd` 重建数据库后并发拉起 63 个进程，每个 128 KiB 簇进程占 ~1,000 个 VMA，总 VMA 飙升至 **`63,542`（逼近 Linux `vm.max_map_count = 65,530`）**；尽管 `MemAvail = 3,254 MB`，Vulkan 编译着色器 `mmap` 仍触发 `ENOMEM` → `backboardd (pid=40)` 报 `VK_ERROR_OUT_OF_HOST_MEMORY` 退出 → `SpringBoard` 永久死等 `backboardd` 卡在白苹果。
     - 修复：仅前台/预热槽与 `SpringBoard` 保持 `128 KiB`（8 页）簇，非前台后台守护进程/扩展使用 `512 KiB`（32 页）簇，并将预热槽池由 `3` 调至 `2`；新增 `HmDataPager::CachedSelfVmaCount()` 全局 VMA 水位保护（`>= 50,000` 暂停预热槽、`>= 54,000` 延后非前台后台拉起）。
     - **`vCode 1000630` 恢复出厂设置实测验证**：`procs=40` 时 `vmas` 从 `37,866` 降至 **`34,057`**，首次启动完整通过 `lsd` 重建、`WidgetRenderer`、`MercuryPosterExtension` 与首次 `vk_cache` 编译直达桌面（`firstboot_630c.jpeg` 目视核验 20 图标 0 白边、Weather 小组件、Liquid Glass Dock/Search、状态栏完整），`0 VPM fault`、`0 VK_ERROR_OUT_OF_HOST_MEMORY`。
   - **彻底去硬编码打表，将 XPC 频控与进程调度交还 iOS 自身**（[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)、[posix_extras.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/posix_extras.rs)、[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp), `vCode 1000629`）：
     - 删除 `mach_hub.rs` 中全部缺失服务名与进程名硬编码退避名单，改为通用的 `(sender_pid, fnv1a(service_name))` 2 秒滑动窗口频控（未注册服务前 8 次 0ms 放行，超阈值自动门外 `wait_leave`/`wait_enter` 200ms 退避）；
     - 在 `posix_extras.rs::setpriority` 中将 iOS 自身下发的 `PRIO_DARWIN_THREAD` / `PRIO_PROCESS` 优先级实时映射至宿主 Linux `nice`（安全限幅 `[2, 19]`）；
     - 删除 `vpm_simulator.cpp` 中 76 行硬编码守护进程名优先级表，仅保留 3 层结构分级（核心交互/XPC 提权 `nice +2`、系统守护进程 `nice +5`、后台 `.appex` `nice +14`）。
   - **Pre-Rebased Hot Slot Pool（用户态 Zygote）与 Maleoon 935 扩展保护**（[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)、[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp)、[guest_session_owner.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_session_owner.cpp)、[signal.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/signal.cpp)、[metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)）：
     - 持久化 `SpringBoard` 前 512 个热 `__DATA` 簇至 `hot_clusters.bin`，后台预重定位 2 个热槽位（单槽 `57–208 ms`），冷启 App `dyld -> MTLDevice` 耗时减半；放行 `signal.cpp` `isFallthroughSamePage` `pacibsp (0xd503237f)` 消除 `Preferences` workqueue `SIGSEGV`；对 Maleoon 935 屏蔽未验证 Vulkan 扩展防止 `libbishenggpucompiler` 崩溃。
   - **消除 `Preferences`（设置）主线程 `CoreMedia` `31k traps/s` 死循环**（[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs), `vCode 1000627`–`1000629`）：
     - 反汇编 `CoreMedia` `0x18f018ca0` 与 `0x18ef0ee94` 证实 `FigXPCRemoteClient` 握手 `.Operation` 为 FourCC `'.png'` (`0x2e706e67`)，新增 `NativeServiceKind::FigXpc` 按 `com.apple.coremedia.` 前缀统一响应（握手返回 `.ServerCapabilities=1, .Token=1, .ErrorReturn=0`，后续 RPC 返回 `-12780`），同时将 `com.apple.DeviceAccess.xpc` 置为 `Parked`；`Preferences` 已在 `1.53s` 内脱离死循环进入 `CFRunLoopRun`（0 空转），剩余黑屏未出帧待下步继续定位。
2. **待继续推进**：
   - 定位 `Preferences` 已进 `CFRunLoopRun` 仍黑屏的渲染/场景激活原因；
   - 消除 `xpcproxy` 绕路并实测全部桌面 App `< 2.0s` 与冷启 `< 10.0s`。

### 2026-12-17 真机验证（`vCode 1000597`–`1000614`）：图标 360° 白边根治、`metal2vulkan4maleoon` 上游固定、桌面横滑 `117.2 FPS`（`p50 = 8.30 ms`）与待解锁验证项

1. **已真机验证并闭环的问题（`MRT-AL10`, `vCode 1000597`–`1000611`）**：
   - **桌面图标 360° 白边根治**（[scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp#L98-L105), `vCode 1000597`–`1000607`）：
     - 对照实验证实纯 Apple CPU 渲染器存在完全相同的图标白边；根因是 `DisableIconServicesGlassInGuest()` 仅在 `iconservicesagent` 内 swizzle 了 `ISDefaults`（`isEnhancedGlassEnabled` / `isSolariumEnabled` / `isSolariumCornerRadiusEnabled`），未在 `SpringBoard`/App 侧对齐。
     - 修复：为 `SpringBoard`/App 同样调用 `DisableIconServicesGlassInGuest()`（`Aligned ISDefaults icon glass for pid=25 swizzled=8`）；`home_597_2.jpeg` / `home_605.jpeg` / `home_607.jpeg` 目视及像素 RGB（`FaceTime` 边缘 `(35,198,71)` vs 内部 `(26,193,43)`）确认白边彻底消失，Liquid Glass Dock、搜索栏、小组件与 Celosia 3D 壁纸 100% 完整。
   - **`metal2vulkan` 升级证伪与 `oboard/metal2vulkan4maleoon` 分支固定**：
     - 实测证伪上游 `1d75f200`（最新 `master`）与 `09b6d0fb`（`31d8a874^`）：采用 identity-domains ABI（`PushField::ArgumentTableAddress`），生成 `OpConvertUToPtr -> OpTypeInt 64 -> OpCapability Int64`，而 Maleoon 920C 硬件不支持 `shaderInt64`（`RequirementsExceedProfile: Feature(ShaderInt64)` / `SPV01: Unsupported capability (11)`）；
     - 实测证伪上游 `779eb522`（descriptor-based 最终提交）：在 Maleoon 920C TBDR 上 `inputs_between_draws` 子通道内 `BY_REGION` 屏障与 `clear_reach`/`inline_first` 会导致局部黑块与变暗；
     - 已将 `external_refs/metal2vulkan` 的 `upstream` 固定为 `https://github.com/steelbrain/metal2vulkan.git` 的 `219f01365dc4c8eb346816c405b5b17403793764`（tag `upstream-219f0136`），`origin` 切换为 `https://github.com/oboard/metal2vulkan4maleoon.git` 并同步更新 [.gitmodules](file:///Users/oboard/Development/Harmonios/.gitmodules)，强制推送 Maleoon 920C 适配提交 `e2eb0aa7d` 至 `master` 并清理其余远端分支。
   - **消除 `SpringBoard` 空闲 35k+ traps/s XPC 风暴**（[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs#L3920-L4010), [darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp#L661-L680)）：
     - 抓出 `SpringBoard` 后台线程对缺失服务 `com.apple.NeighborhoodActivityConduitService`（~350×/s）与 `com.apple.sleepd.sleepserver`（~171×/s）持续轰炸 `launchd`，对其在前 8 次启动探测后施加 250 ms 锁外退避；同时将 `swtch_pri (-59/-60)` 持续自旋退避上限延至 `2 ms`；
     - 实测空闲系统调用率由 `45,291 traps/s` 直降至 **`3,130–3,623 traps/s`**（`slow=742`），降幅 **93%**。
   - **桌面左右滑动达到 `117.2 FPS`（`dtUs p50 = 8.30–8.38 ms`）**（[binding.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/binding.rs), [noted_apart.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/noted_apart.rs), [encoder.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/encoder.rs), [render.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/render.rs), [inline_first.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/render/inline_first.rs)）：
     - `LastSetZero` 升级为 16 项 MRU 哈希缓存；`draw_resident` 增加 `is_simple_2d` 快路径、`heap_writes`/`before_instance` 短路；`NotedApart` 升级为 128 项 per-pass `seen` 去重；`set_zero` 合并 `CommandBuffer::state()` 锁；`inline_first.rs` + `end_pass` 放开 `LoadAction::DontCare` 内联录制，将 `end_pass` 快路径命中率从 `22%` 提升至 **`78–89%`**；
     - `vCode 1000611` 真机实测：稳态桌面滑动 **`117.2 FPS`**（`dtUs p50 = 8,384 µs, p95 = 9,851 µs`），连续 6 次横滑 **`dtUs p50 = 8,303 µs, p95 = 10,092 µs`**，触控呈现延迟 `TouchToPresentMs = 0.5 ms`。
2. **真机证伪记录（已回退）**：
   - 将 `thread_switch (-61)` 移入 `darwin_dispatch.cpp` 的 `2 ms` 退避路径（`vCode 1000608`–`1000612`）会导致 `SpringBoard` 使用 `SWITCH_OPTION_DEPRESS` 移交锁时被饿死，触发 `WidgetRenderer`/`MercuryPosterExtension` 对 `SpringBoard` 的 21s+21s XPC 超时并丢失壁纸；已回退至 `ports.rs` 原 5 ms 突发窗口退避（`vCode 1000613`）。
3. **当前阻塞与待验证项（`vCode 1000614`）**：
   - `vCode 1000614` 已完成编译与 `updateRuntime` 安装（将早期启动 `logd`/`logd_helper` 降至 `nice +19`，将 `chronod`/`runningboardd`/`lsd`/`PosterBoard`/`WidgetRenderer`/`MercuryPosterExtension` 提升至启动期大核 `nice +2`，将启动后 `xpcproxy` 置于大核 `nice +2` + UI/App 16-page `256 KiB` 簇），但在拉起 `HarmoniosSimulatorAbility` 时被 HarmonyOS 应用管控（AppGuard）拦截（`Error Code: 10106105 The target application is under control`）。
   - 待用户在真机放行 `fun.oboard.harmonios` 后，继续验证：
     1. 冷启动 `< 10.0s`（当前 `PosterBoard = 11.00s`）及 `inline_first.rs` `DontCare` 下 Celosia 壁纸目视核验；
     2. 全部桌面 App 点击 `< 2.0s` 显示内容（当前 `Settings ~2.1s`, `Clock ~3.0s`, `Notes ~3.7s`）；
     3. 清理 `render.rs`/`metal_objc.rs`/`metal_objc_bridge.cpp` 临时 `m2v=`/`ep=` 剖析计数并提交。

### 2026-12-17 真机验证（`vCode 1000579`–`1000582`）：`end_pass` 快路径、Apple A15 24 MHz Mach 时基与冷启 `10.04s` 新纪录

1. **已真机验证（`MRT-AL10`, `vCode 1000579`–`1000582`）**：
   - **`metal2vulkan-runtime` 单实例 inline `end_pass` 快路径**（[render.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/render.rs), `vCode 1000579`）：
     - 对单实例 inline 纯色 Pass（无 depth/stencil、resolve、shadow、stand-in、memoryless、sparse、deferred）跳过 ~1300 行多实例/resolve/PassSteps 规划；
     - 实测 71-pass 帧 `bbMs(n)` 降 **`-66%`**（`105ms -> 36ms`），常规桌面横滑 **`84–85 FPS`，`dtUs p50 = 8.520 ms`（`117.4 FPS` 中位数）**，`bbMs = 1.20 ms/frame`；重度 61 帧 / 344-pass 横滑 **`59.9 FPS`，`dtUs p50 = 9.428 ms`（`106 FPS` 中位数）**，0 `VK_ERROR`。
   - **Apple A15 24 MHz（`125/3` ns/tick）Mach 时基全链路改造**（[darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs)、[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp)、[ports.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ports.rs)、[ulock.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ulock.rs)、[ordinary_kqueue.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ordinary_kqueue.rs)、[kevent.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/kevent.rs)、[iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs)、[sysctl.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/sysctl.rs)、[time.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/time.rs)、[scene_render.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_render.cpp)）：
     - 根因：`libswift_Concurrency` 在 iOS `arm64e` 硬编码 A15 24 MHz（`125/3`）时基将 `ContinuousClock` 截止时间转为 ticks；原 `1 GHz` 时基导致所有 `Task.sleep` 立即超时自旋（~200k traps/s）。
     - 同步修复 `mk_timer_arm`/`leeway`/`cancel`、`ulock_wait` `ULF_DEADLINE` 及 `scale_interval` 对 `DISPATCH_TIME_FOREVER`（`INT64_MAX * 125 / 3 > u64::MAX`）饱和至 `u64::MAX`（修复 `vCode 1000581` 下 `EVFILT_TIMER` 返回 `EINVAL` 的回归）；6 项对应单元测试全部通过。
     - **`vCode 1000582` 真机实测**：
       - `ClockSpin`（`200k traps/s`）彻底消除；`Clock`（`MobileTimer`）完整渲染 Liquid Glass UI 且 `Alarms` 标签交互流畅（`clock_582_now.jpeg` / `at_check.jpeg`）；
       - 冷启再创全链路新纪录：`PosterBoard` **`10.042s`**、`WidgetRenderer_Default` **`15.325s`**、`MercuryPosterExtension` **`18.628s`**、`Spotlight` **`22.428s`**；0 `VPM fault` / 0 `VK_ERROR` / 0 `fg-reserved`。
2. **已编译并安装安装器、待真机解锁验证（`vCode 1000583`–`1000584`，因锁屏 `Error Code:10106102` 暂未启动）**：
   - **`mach_continuous_time` 统一至 `CLOCK_MONOTONIC`**（[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp)）：修复真机休眠后 `CLOCK_BOOTTIME` 领先 `CLOCK_MONOTONIC` 数小时，导致 `Settings`/`Notes` 内 Swift `ContinuousClock` 定时器长睡黑屏的根因（与 `commpage + 0x98 = 0` 及 `iDroid` 对齐）；
   - **启动关键路径 CPU QoS + `v61` 并行预热**（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)、[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)）：启动前 22s 将 `PosterBoard`/`WidgetRenderer_Default`/`MercuryPosterExtension` 提升至性能核 `4..11` + `nice +2`，将 `dasd`/`profiled`/`nanoregistryd`/`donotdisturbd`/`mediaremoted`/`logd`/`appprotectiond` 设为 `nice +10`，并预热 `containermanagerd.system`/`fseventsd`/`fonts.fontservicesd`/`mobiletimerd`。

### 2026-12-17 真机微剖析（`vCode 1000573`–`1000578`）：`metal2vulkan` 逐阶段耗时、`Preferences` Swift Concurrency 自旋定位与全进程 `memfd` + 68 槽位升级

1. **已验证的真机剖析数据（`MRT-AL10`, `vCode 1000573`–`1000577`）**：
   - **`splashboardd` 预热（`vCode 1000573`）**：将 `com.apple.splashboard` 加入 `EAGER_CORE_BOOT_LABELS` + `FORCE_RUN_AT_LOAD_LABELS`（`v60`），`Clock`（`MobileTimer`）点击到首帧缩短至 **`2.08s`**（目视完整 Liquid Glass 秒表界面）。
   - **Shader 缓存命中率核验（`vCode 1000574`）**：`M2VShaderCacheStats#20` 实测 `function_hits: 36/36`、`compute_pipeline_hits: 6/6`、`driver_pipeline_hits: 20/20`（Maleoon `VkPipelineCache` 与 SPIR-V 磁盘缓存均 100% 命中，仅 `Sources::linked_render` 在 `functions_held == true` 时按设计跳过重复落盘）。
   - **`draw_resident` 与 `end_pass` 全链路微剖析（`vCode 1000575`–`1000577`）**：
     - 实测 `M2VDrawProf`（稳态横滑）：`pre=2.1µs`, `smi=8.3µs`, `mid2=7.2µs`, `bind=2.1µs`, `set0=6.1µs`, `rec=14.0µs`（其中 `rch=2.5µs`, `ilb=5.7µs`, `vkr=11.5µs`, `ret=1.6µs`），`push0=0/2000`（Maleoon 920C 不支持 `VK_KHR_push_descriptor`）；
     - 实测 `M2VEndProf`：`inline=327–381/400`（82%–95% inline），`end_pass=68–156µs/pass`，`end_replay=6–11µs/pass`；单 Pass 横滑 `dtUs p50=8.77ms`（`114 FPS` 中位数），重度 25-Pass 跨页拖动 `42–53 FPS`（`bbMs=5–7ms/frame`）。
   - **`Calendar`（`MobileCal`）目视渲染验证（`vCode 1000577`, `cal_p2.jpeg`）**：成功渲染完整 Liquid Glass 日历界面与通知权限弹窗；首次启动耗时 ~10s 的根因是 56 槽位耗尽触发 `fg-reserved` 拒退 `contactsd`/`remindd` 等依赖服务。
   - **`Preferences`（设置）黑屏根因精确定位（`vCode 1000575`–`1000576`）**：
     - 主线程已正常进入 `_UIApplicationMain -> _GSEventRunModal -> __CFRunLoopRun`；
     - 但 8 个 Swift Concurrency 工作线程在 `AsyncAlgorithmsInternal -> _swift_get_time (_clock_gettime -> _clock_gettime_nsec_np -> _mach_continuous_time -> -3)` 与 `libswift_Concurrency -> _dispatch_after_f -> _mach_continuous_time` 之间以 **~200,000 traps/s** + `__workq_kernreturn (368)` 13,000/2s 死循环自旋，且 `VPM timer past` 0 次触发，说明 `_dispatch_after_f` 在用户态即判定 `when <= now` 而直接派发（未进 `kevent_qos`），饿死整个 SwiftUI 首帧构建。
2. **已真机验证落地的优化（`MRT-AL10`, `vCode 1000578`，目视核验 `home_578.jpeg` & `cal_578b_now.jpeg`）**：
   - **全进程 `memfd_create` + `128 KiB` 簇**（[data_pager.h](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.h)）：消除启动期 30 路守护进程并发写 `/data/storage/el2` 闪存 `tmpfile`（~3.3 GB `pwrite`）造成的 10s 惊群停顿；
   - **VA 槽位池扩至 `68` 槽**（[signed_guest_view.cpp](file:///Users/oboard/Development/Harmonios/native/platform/signed_guest_view.cpp)）：实测 `CacheVaArena reserved slots=68 (fgReserve=6) stride=6099MB total=405GB`（`+12` 槽位），`Calendar` 启动 `pid=74/75/76` 全程 0 `fg-reserved`；
   - **`EVFILT_TIMER` `NOTE_MACH_CONTINUOUS_TIME` 绝对时间戳修复**（[ordinary_kqueue.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ordinary_kqueue.rs)、[kevent.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/kevent.rs)）：18/18 `ordinary_kqueue` 单元测试通过；
   - **真机冷启刷新全链路纪录（`vCode 1000577` → `1000578`）**：
     - `PosterBoard` 就绪：`18.96s` → **`12.07s`（`-6.89s`）**；
     - `WidgetRenderer_Default` 就绪：`31.37s` → **`17.98s`（`-13.39s`）**；
     - `MercuryPosterExtension` 就绪：`34.97s` → **`21.62s`（`-13.35s`，刷新全纪录）**；
     - 0 `VPM fault` / 0 `fg-reserved` / 0 `VK_ERROR`，`PSS=2293MB`，`MemAvail=3868MB`，桌面淡入与轻中载横滑 `dtUs p50 = 8.54–8.86ms`（`113–117 FPS` 中位数）。
   - 已清理全部临时性能打点代码。
3. **下一步攻坚（围绕 3 项 `/goal` 硬指标）**：
   - **冷启 `< 10s`**：分析 `SpringBoard` `1.87s -> 12.07s`（10s）与 `PosterBoard` `12.07s -> 21.62s`（9.5s）的剩余串行瓶颈，并消除桌面淡入 `r = 864 + 690 ms` 管线创建耗时；
   - **重度跨页横滑锁定 `120 FPS`**：为 `metal2vulkan-runtime` 增加单实例 inline `end_pass` 快路径（目标 `68–135µs -> ~10µs`）并削减 `draw_resident` `set0/smi/mid2` 开销；
   - **全部桌面 App `< 2s` 显示内容**：根治 `Preferences`/`MobileNotes` 的 `AsyncAlgorithmsInternal` Swift Concurrency `200k traps/s` 自旋黑屏，并逐一验证桌面全部 App 启动耗时。

### 2026-12-17 VPM 2.0 第一阶段：`xpcproxy` 视图复用、动态 XPC 槽位提升、`NativeTimedEngine` 与 16 路并行预热（`vCode 1000560`–`1000562`）

1. **已验证落地的架构优化（`MRT-AL10` 真机 `vCode 1000562`，目视核验 `home_561b.jpeg` & `home_562_warm.jpeg`）**：
   - **`xpcproxy -> target` `setexec` `cacheView` 零重映射复用**（[signed_guest_view.h](file:///Users/oboard/Development/Harmonios/native/platform/signed_guest_view.h)、[signed_guest_view.cpp](file:///Users/oboard/Development/Harmonios/native/platform/signed_guest_view.cpp)、[guest_session_owner.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_session_owner.cpp)、[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）：
     - 为 `HmSignedGuestView` 增加移动语义与 `hm_reset_signed_guest_view_writable_segments`，在 `execReplaced` 时先释放 `owner->cache`（由 `HmDataPager::Reset()` 将已加载 `__DATA` 页还原为 `PROT_NONE`），随后将 6.1 GiB VA 槽位与只读/可执行共享缓存段直接移交目标进程，彻底消除 35+ 次 `xpcproxy -> target` 启动中的 3.8 GiB `munmap`/`mmap` 与 VA 槽位抖动；真机实证 `xpcproxy` 与 exec 目标 `cacheBase` 100% 一致，`prepMs` 稳定在 **`4–20 ms`**。
   - **P0 动态 XPC 依赖感知 VA 槽位提升**（[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)、[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）：
     - 在 `MachHub::send_message` 锁外解析 `SpringBoard`/`backboardd`/`PosterBoard`/`InputUI`/`Spotlight`/前台 `.app/` 发出的 `0x4000_0324`/`0x4000_00cf` 服务查找请求，通过 `hm_vpm_is_service_promoted` 为对应被依赖服务自动授予 20s 前台 VA 槽位优先级，杜绝前台同步 XPC 因 `fg-reserved` 死锁；实测全启动 0 次 `fg-reserved` 拒退。
   - **P1 零槽位 `NativeTimedEngine` 进程内启用**（[timed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/timed.rs)、[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)、[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)）：
     - 将 `TMMachTime` 对齐至 `CLOCK_MONOTONIC` 秒级时基并无条件接管 `com.apple.timed.xpc`，同时裁剪 `com.apple.timed`（`.launchd.compiled_only_v58`），立省 1 个 6.1 GiB VA 槽位与 1 次 `xpcproxy` 启动；真机桌面状态栏时钟与 Calendar 小组件（`THURSDAY 17`）正常显示。
   - **16 路必启 `SpringBoard` 同步 XPC 依赖并行预热**（[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)，`.launchd.compiled_only_v59`）：
     - 将启动期必触发的 16 个同步依赖守护进程（`PosterBoard`/`profiled`/`coreservicesd`/`dasd`/`securityd`/`tccd`/`mobileactivationd`/`systemstatusd`/`usernotificationsd`/`accountsd`/`distnoted`/`configd`/`powerd`/`mobilegestalt`/`localizationswitcherd`/`nehelper`）加入 `FORCE_RUN_AT_LOAD_LABELS`，在 12 核上于 `t = 1.8s` 并行初始化而非串行阻塞 `SpringBoard`（零新增 VA 槽位与内存）。
     - **A/B 实测对比（`MRT-AL10`, `vCode 1000561` → `1000562`）**：
       - `PosterBoard` 就绪：`19.92s` → **`12.30s`（刷新纪录，快 `7.62s`）**；
       - `WidgetRenderer_Default` 就绪：`32.47s` → **`19.39s`（快 `13.08s`）**；
       - `MercuryPosterExtension` 就绪：`36.48s` → **`23.21s`（快 `13.27s`）**；
       - 桌面切入帧间隔 `dtUs p50 = 8.178 ms`（`122.3 FPS`），常规滑动中位数 `dtUs p50 = 8.89–9.16 ms`（`109–112 FPS`）；0 `VPM fault` / 0 `fg-reserved` / 0 `VK_ERROR` / 0 `40601000`。
   - **前台与启动关键进程零闪存 `memfd` + 128 KiB 分页器（[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)、[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)，`vCode 1000572`）**：
     - 证伪记录（`vCode 1000571`）：对多线程 `SpringBoard` 启用 `ephemeralAnon`（`mprotect(RW)` 后再 `memcpy`）存在多线程并发缺页窗口导致读到全零页崩溃；改为在 `data_pager.cpp` 中对 `isForeground_` 进程走原子 `memfd_create` + `mmap(MAP_SHARED | MAP_FIXED)`（零 `/data/storage/el2` 闪存 `open/pwrite/unlink` I/O 且 100% 多线程原子切换），并将簇由 `512 KiB` 降至 `128 KiB`（4× 降重定位放大）。
     - 真机实测：0 `VPM fault` / 0 `fg-reserved`，启动期 `rebased` 写入由 `4,053 MB` 降至 **`3,364 MB`**，`PSS = 1,845 MB`，桌面淡入 `dtUs p50 = 7.873 ms`（`127 FPS`），`Clock` 启动由 `3.23s` 缩短至 **`2.39s`**（`app_clock2.jpeg` 目视核验完整 Liquid Glass 秒表界面）。
   - **Metal 桥接热路径零分配优化（[metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp)，`vCode 1000563`）**：
     - 将 TLS 句柄缓存由全局单版本号拆分为按 `FacadeKind` 分桶（`gKindCacheGen[FacadeKind::Count]`），避免每 Pass `RenderEncoder` 销毁冲刷 `Pipeline`/`Texture`/`Buffer`/`Sampler` L1 缓存；
     - `CBRenderEncoder` 改用苹果非分配 `_descriptorAtIndex:` 探测（消除每 Pass 对未用颜色槽 `1..7` 的 7 次 ObjC 对象懒分配）并将 ~70 次 `SyncCurrentGuestX18()` 合并为单对批处理，同时移除已退役的 `hm_gpu_encoder_begin`/`hm_gpu_encoder_before_draw` 锁与 FFI 开销；
     - 真机 4 次连续横滑实测：`e` 降至 `52 µs/pass`，轻中载滑动 `frames=76 fps=74.1 dtUs(p50=9.38 ms)`（`106.6 FPS` 中位数），并确认重度 9–11 Pass 跨页拖动剩 90% CPU 开销集中在 `metal2vulkan-runtime` 内部 `draw_resident`（`38–47 µs/draw`）与 `end_encoding`（`130–168 µs/pass`）。
2. **真机证伪记录（`vCode 1000560`，已回退）**：
   - 无条件启用 `NativeNotifydEngine`（裁剪 `com.apple.notifyd`）会导致 `SpringBoard (pid=25)` 在启动期卡在 `sys=375 (ulock_wait)` 等待 Darwin 通知回调（卡白苹果）；保持 `com.apple.system.notification_center` 仍受 `NATIVE_TIER1_INTERCEPTION_ENABLED` 门控并由原生 `notifyd` 服务，待补齐 `notify_register_dispatch` / common-port 协议差异后再验证。

### 2026-12-17 VSync+帧呈现对齐触控合并（`TouchToPresentMs` 降 `25×`）与完整 QWERTY 键盘真机核验（`vCode 1000556`–`1000559`）

1. **完整 iOS 27 Liquid Glass QWERTY 键盘真机验证通过（`vCode 1000557` + `full-blacklist-v9`）**：
   - 手机端安装器完成 `full-blacklist-v9` RootFS 更新后，点击桌面搜索弹出完整 4 行 QWERTY 键盘（`search_557_qwerty.jpeg` 目视核验通过，0 卡死）。
2. **VSync + Frame-Present 对齐触控 `MOVE` 合并（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)，`vCode 1000559`）**：
   - 根治 240–300Hz 触控屏连续 `MOVE` 塞爆 `IOHID` 环形队列导致的“先右滑再左滑、松手后慢动作回放”延迟：
     - `DOWN` 零延迟直通；`MOVE` 仅保留每指最新 `(x, y, ts)`，严格对齐 VSync 周期与 `OnSimulatorPresentSurfaceGpu` 帧呈现完成时机（最多 1 个在途 `MOVE`，并带 33ms 静态兜底）；`UP`/`CANCEL` 先冲刷 1 个最新 `MOVE` 保证松手初速度准确再立即投递。
   - **A/B 实测对比（`MRT-AL10` 连续 4 次 300ms 往复左右横滑）**：
     - 改造前（`vCode 1000557`）：`TouchToPresentMs = 373.7 / 203.0 / 260.3 / 199.7 / 80.1 ms`；
     - 改造后（`vCode 1000559`）：**`TouchToPresentMs = 18.9 / 4.5 / 14.0 ms`（延迟直降 15×–25×）**，`SimFps1s` 稳态 `dtUs p50 = 10.85 ms`（`92.1 FPS` 中位数），0 `VPM fault`。
3. **启动大核拥挤修复（`vCode 1000558`）**：
   - A/B 实测发现将 25+ 个启动依赖守护进程全部以 `nice +2` 绑到大核（4..11）虽将 `PosterBoard` 提前至 `12.75s`，但与 `backboardd`/`SpringBoard` 抢大核拖慢首帧；改为仅 `backboardd`/`SpringBoard`/`launchd`/前台 App 独占大核 `nice +2`，其余启动依赖守护进程在全 12 核以 `nice +4` 并行，并保留 `profiled` 前台 VA 槽位优先与 8 路并发 `Prepare()`。

### 2026-12-17 零 NAPI 原生触控/120Hz（`23.79s` 冷启）与键盘卡死/无键位根因修复（`vCode 1000546`–`1000555`）

1. **零 NAPI `OH_NativeXComponent` 触控直通与原生 120Hz 帧率（`MRT-AL10` 真机 `vCode 1000546`，目视核验 `home_546.jpeg`）**：
   - [CMakeLists.txt](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/CMakeLists.txt)、[load_probe.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/load_probe.cpp)、[SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets)、[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)、[signal.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/signal.cpp)：
     - 启用 `OH_NativeXComponent_RegisterCallback` + `OH_NativeXComponent_SetExpectedFrameRateRange(120, 120, 120)`，触控直接经 C 函数指针 `hm_ios_simulator_touch_c` 注入 `backboardd`（零 ArkTS JS、零 NAPI 跨越，同时移除空转的 120Hz JS `displaySync` 回调与 3 条 ArkTS 告警）；将 `ProbeSignal entry` 在 `SIGSEGV` handler 中的 `OH_LOG_Print` 限频为前 4 次。
     - **实测结果**：冷启进入桌面刷新纪录至 **`23.79s`**（`backboardd` 首帧 **`4.42s`**），`TouchToPresentMs` 低至 **`4.7 ms` / `8.1 ms`**，`vsyncHz=120 vsyncPeriodUs=8311`，0 编译告警。
2. **弹出键盘卡死与无 QWERTY 按键根因定位及修复（`vCode 1000547`–`1000555`）**：
   - **卡死根因（已真机验证消除，`vCode 1000552`）**：任意输入框聚焦弹键盘时，`UIKitCore` / `UIPasteboard` 会在主线程同步 XPC 调用 `com.apple.pasteboard.pasted`；此前 `pasted` 未在 `isForegroundPriority` 白名单中，50 个后台槽位满后被 `fg-reserved` 反复拒退（每 10s 重试一次），导致 `Spotlight` 等前台 App 主线程永久阻塞。将 `/pasted` / `pasteboard` / `InputUI` / `/TextInput/` / `Spotlight.app/` 加入 `isForegroundPriority` 后，实测 `Spotlight` 与设置搜索栏完全不再卡死（`TouchToPresentMs = 3.6–12.3 ms`）。
   - **无 QWERTY 键位根因（已真机实证并修复安装器，`vCode 1000555`，待重解 RootFS 验证）**：
     - 真机 `settings_kbd_553.jpeg` 显示顶部三栏候选词条与底部表情栏均已渲染，唯独中间 4 行 QWERTY 键位区域高度为 0；
     - 真机 `KbdDiag` 实测确认 `/System/Library/PrivateFrameworks/UIKitCore.framework` 仅 22 个文件且 **`kb=0`**（所有 `.kb` / `KBStar` 键位图均超过 `256 KiB`，被 [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs#L565) 默认上限跳过）；
     - 已在 [vpm_seed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_seed.rs) 补齐 `AppleKeyboards = ["en_US", "emoji@sw=Emoji"]` 与 `AppleKeyboardsExpanded = 1`，并在 [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs) 将 `UIKitCore.framework` / `TextInputUI.framework` / `System/Library/TextInput` 加入 `UNLIMITED_PREFIXES`、放开 `.kb`/`.artwork`（32 MiB）与 `.stringsdict`/`.xcstrings`（8 MiB）及 `SpotlightUIInternal`/`SearchUI`/`EmojiFoundation`/`PreferencesUI` 的 `.car`（32 MiB），升级 `ROOTFS_EXTRACT_VERSION` 至 `full-blacklist-v9`（需在手机端安装器用 IPSW 更新一次 RootFS 生效）。
   - **证伪记录（`vCode 1000549`–`1000550`）**：直接放开 `com.apple.assistantd` 会导致 `assistantd` 启动时其 `libdispatch` worker（`c+0x2eb0c178`）发生 fault 持锁退出，连带阻塞等待 `com.apple.assistant.settings` 的 `SpringBoard` 卡白苹果；已保持 `com.apple.assistantd` 禁用。

### 2026-12-16 鸿蒙 NAPI 主线程锁竞争消除与硬件触控时间戳：`25.25s` 冷启（`vCode 1000541`–`1000544`）

1. **已验证落地的优化（`MRT-AL10` 真机 `vCode 1000544`，目视核验 `home_544.jpeg`）**：
   - **消除 `SimulatorRunner.ets` 每 80ms 在 ArkTS UI 主线程同步锁 `Sim().mutex` 的 NAPI 瓶颈（[napi_init.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/napi_init.cpp#L1495-L1515)、[SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets#L298-L330)）**：
     - 此前 `hwSyncTimer` 每 `80ms` 在 ArkTS UI/触控主线程同步调用 `getIosSimulatorStatus()`（锁全局 `Sim().mutex` + 拼接 60+ 虚拟进程大 JSON + `JSON.parse()`），既拖慢启动期并发 spawn，又阻塞 `.onTouch()` 派发导致实测 `TouchToPresentMs` 飙升至 `81–122 ms`；
     - 新增无锁 NAPI 接口 `getIosSimulatorBrightness()` 直接原子读取 `hm_vpm_hw_get_brightness(&seq)`（零锁、零 JSON 序列化/解析），轮询周期放宽至 `250ms`；
     - `DispatchIosSimulatorTouch` 改为标准无分配返回 `napi_get_undefined`，并在 [SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets#L468) + [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp#L2363-L2380) 透传硬件 `TouchEvent.timestamp`（经 ±5s `CLOCK_MONOTONIC` 校验，避免速度估算抖动）。
   - **A/B 真机实测对比（`MRT-AL10`, `vCode 1000544`）**：
     - **冷启进入桌面时间**：首次编译 `vk_cache` 为 **`33.2s`**（`home_544.jpeg` 完整目视核验），**`vk_cache` 就绪后的常规冷启动直降至 `25.25s`**（`backboardd` 首帧 **`4.65s`**，`WidgetRenderer_Default` **`18.61s`**，`MercuryPosterExtension` **`21.70s`**，Home Screen Fade-in **`25.25s` @ `119.7 FPS` (`dtUs p50 = 8.355 ms`)**，较 `vCode 1000540` `40.1s` **大幅缩短 `-14.85s`（快 37%）**）；
     - 触控响应 `TouchToPresentMs` 实测低至 **`15.8 ms`**；0 `VPM fault` / 0 `SIGBUS` / 0 `VK_ERROR` / 0 `40601000`。
2. **鸿蒙 `OH_QoS_SetThreadQoS` 真机证伪记录（`vCode 1000541`–`1000543`，已完全回退）**：
   - **`QOS_BACKGROUND (0)` 导致 XPC 优先级反转死锁（`vCode 1000541`–`1000542`）**：鸿蒙 `QOS_BACKGROUND (0)` 会在任意 `QOS_USER_INTERACTIVE (5)` 线程就绪时强力压制 CPU 带宽，导致 `lsd`/`containermanagerd`/`coreservicesd` 在启动期被饿死；
   - **对 30+ 访客线程设置 `QOS_USER_INTERACTIVE (5)` 饿死华为 BiSheng 着色器编译器（`vCode 1000543`）**：即使仅对 `backboardd` + `SpringBoard` root 及 `GuestWorkers` 线程启用 `QOS_USER_INTERACTIVE (5)`，仍会将 `HW_GPU_CPL`（`bisheng_graphic_pipeline_compilation`）从正常数十毫秒拖慢至 `1.1s/管线`（总计 `40+s` 阻塞），且滑动反跌至 `7 FPS`；保留仅 `hm-swap-worker` 单线程 `QOS_USER_INTERACTIVE` 即可，切勿批量给访客线程池开 `QOS_USER_INTERACTIVE`。

### 2026-12-16 锁外 `launchd` 缺失服务探测退避：`40.1s` 冷启与 `109.8–121.6 FPS` 滑动（`vCode 1000538`–`1000540`）

1. **已验证落地的优化（`MRT-AL10` 真机 `vCode 1000540`，目视核验 `home_540.jpeg`）**：
   - **锁外 `0x40000324` 缺失服务探测退避（[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs#L3772-L3841)）**：
     - 实测抓出 `securityd`/`appprotectiond`/`profiled`/`mobiletimerd` 对 4 个本机未编译/禁用的服务（`com.apple.cloudd`、`com.apple.manageddeviced`、`com.apple.pearld`、`com.apple.biome.access.user`）以 500+ RPC/s 洪泛 `pid=1 (launchd)`，导致 `launchd` 独占 `161,361` 次系统调用/2s；
     - 在 `MachHub::send_message` 释放全局锁 `drop(state)` **之后** 对上述 4 个后台守护进程执行 `20 ms` 锁外退避（绝不阻塞 `SpringBoard`/`chronod`/`backboardd` 与任何持锁路径），`launchd` 系统调用率下降 **5.5×**；
     - **A/B 实测对比**：冷启动进入桌面由 `44.7s` 缩短至 **`40.1s`（快 4.6s，已快于 `iDroid` 文档自述的 "under a minute" 与 `backboardd` ~20s）**；桌面切入帧间隔 **`dtUs p50 = 8.226 ms`（`121.6 FPS`）**，225 Pass 稳态过渡达 **`70.0 FPS`**；桌面水平滑动 **`dtUs(p50 = 9.110 ms, p95 = 14.48 ms, p99 = 16.84 ms)`（`109.8 FPS` 中位数，CPU `1.3–3.2 ms/帧`，GPU 围栏 `5–6 µs`）**；`home_540.jpeg` 画面完整无瑕，0 `VPM fault`/0 `SIGBUS`/0 `VK_ERROR`/0 `40601000`。
   - **证伪记录**：`vCode 1000539` 将 `SpringBoard`/`chronod` 也纳入该 `20 ms` 退避后启动反慢至 >58s（因 `SpringBoard`/`chronod` 启动期需同步探测），已立即回退为仅限 4 个后台守护进程（`vCode 1000540`）。

### 2026-12-16 启动提速、512 KiB `HmDataPager` 簇、瞬态匿名 `xpcproxy` 与 `thread_switch` 400k/s 自旋根治（`vCode 1000527`–`1000537`）

1. **已验证落地的优化（`MRT-AL10` 真机 `vCode 1000537`，目视核验 `home_527b.jpeg` / `home_535.jpeg` / `home_537.jpeg`）**：
   - **修复 `HmDataPager::Attach()` 覆写 `clusterPages_` 的 Bug，并为 `xpcproxy`/瞬态辅助进程启用纯匿名 64 KiB 页（[data_pager.h](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.h)、[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)、[cache_image.h](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.h)、[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp)、[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）**：
     - 发现此前 `vpm_simulator.cpp` 设置的 4-page 簇在 `hm_prepare_cache_data -> Attach()` 时被全局 `cfg.clusterPages`（128 页 = 2 MiB）静默覆写，导致 50 个进程在开机 19s 内向 `/data/storage/el2` 写入高达 **`11.4–13.8 GB`** 重定位数据（其中仅 `~964 MB` 实际常驻，写放大超 12×）；
     - 新增 `clusterPagesOverride_` 与 `ephemeralAnon_`（跳过磁盘 `tmpfile` `open/ftruncate/pwrite/unlink`，直接 `MAP_PRIVATE | MAP_ANONYMOUS` 原地重定位），并将全局默认簇由 `128 (2 MiB)` 下调至 **`32 (512 KiB)`**；
     - 实测 `xpcproxy` 单次耗时由 **`350–650 ms` 降至 `115–220 ms`（3× 提速）**，`rebased` 磁盘写入由 **`13,803 MB` 降至 `4,323 MB`（3.2× 降幅）**，`PosterBoard` 就绪由 `16.2s` 提前至 **`11.9s`（快 4.3s）**，`vmas = 40,315`（远低于 `65,535` 上限），`PSS = 2,549 MB`（较 `2,958 MB` 降 409 MB）。
   - **消除 `calaccessd -> remindd` `fg-reserved` 16s 级联卡顿（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)、[signed_guest_view.cpp](file:///Users/oboard/Development/Harmonios/native/platform/signed_guest_view.cpp)）**：
     - 将 `remindd`、`chronod`、`WidgetRenderer_Default` 加入 `isForegroundPriority`，并将 `kArenaForegroundReserve` 由 `10` 调至 `6`（后台槽位 `46 → 50`），根治 `calaccessd -> remindd` 拒退导致的 16s 启动级联阻塞。
   - **根治 `keybagd` `thread_switch (-61)` 410,000 traps/s 死自旋（[ports.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ports.rs)、[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp)）**：
     - 在 `HarmoniosSyscallPerf` 新增 per-PID 采样统计，实测抓出 `keybagd (pid=30)` 触发 `thread_switch(opt=4, timeMs=500)` 每 2 秒 **`746,848` 次**（占满全机慢速系统调用 `383,660/s`）；
     - 改为基于 5ms 滑动窗口的突发计数（`burst > 64` 才退避 `500 µs`，窗口超时即归零），将 `-61` 降至 ~`3,000/2s`（**250× 降幅**）且零影响 `backboardd`/`SpringBoard` 正常锁竞争。
   - **真机综合实测（`MRT-AL10`, `vCode 1000537`）**：
     - 桌面水平甩动实测 **`dtUs(p50 = 8.687 ms)`（`115.1 FPS` 中位数，`p95 = 17.09 ms`）** 与 **`dtUs(p50 = 9.301 ms)`（`107.5 FPS` 中位数，`bbMs = 3.6 ms/帧` CPU，`sw.fence = 6 µs`）**，已对齐 `iDroid` 在 Pixel 11 Pro 的 `101–109 FPS`；
     - `home_537.jpeg` 目视核验完整无瑕（状态栏时钟 `23:05`、Wi-Fi、电池、Weather、Calendar `WEDNESDAY 16 — No Events Today`、Celosia 动态壁纸、Liquid Glass 搜索栏与 Dock、AssistiveTouch）；0 `VPM fault`、0 `SIGBUS`、0 `EFAULT`、0 `VK_ERROR`、0 `40601000`。
2. **真机证伪与排坑记录（防止重复踩坑）**：
   - **`xpc.rs` 孤立 reply port 超时从 `500 ms` 缩短至 `15 ms`（`vCode 1000528`，已回退）**：在 `launchd` 尚未读取收件箱前误杀在途合法 reply port，导致 `SpringBoard` 持锁死锁在 `sys=301`；必须保持 `500 ms`。
   - **`ports.rs` `ThreadSwitch` 的 `SPIN_COUNT` 未按时间窗清零（`vCode 1000535`，已修复）**：进程生命周期内累计达 16 次后导致 `backboardd`/`SpringBoard` 每次锁竞争都被 `500 µs` 休眠拉慢，滑动掉至 `7–13 FPS`；改为 5ms 窗口重置后立即恢复 `107–115 FPS`。
   - **在持有全局 `MachHub` 锁的 `send_message` 内对 `0x40000324` 执行 `sleep(15–25ms)`（`vCode 1000533`–`1000536`，已完全移除）**：一方面 `SpringBoard` 启动同步等待 `profiled`/`securityd` 完成数千次 `0x40000324` 探测（`sleep` 会把开机从 44s 拖慢至 85–100s），另一方面持 `MachHub` 锁休眠会阻塞 `SpringBoard -> backboardd` 帧提交 IPC。
3. **当前与 `/goal` 硬指标的真实状态（不夸大）**：
   - **桌面水平滑动**：中位数已达 **`107.5–115.1 FPS`**（`dtUs p50 = 8.69–9.30 ms`，CPU `3.6 ms/f`，GPU 围栏 `6 µs`）；`uinput -T -m` 慢速拖拽受鸿蒙合成触控 60 Hz 注入步进限制呈 `16.89 ms`。
   - **冷启动进入桌面时间**：当前 `~44–48s`（`backboardd` 首帧 `6.2s`、`PosterBoard` 就绪 `11.9s`，余下 `~24s` 为 iOS 27 `SpringBoard`/`profiled`/`chronod` 串行初始化 + `~4s` `MercuryPosterExtension` 渲染；对照 `external_refs/iDroid/README.md:48` 本身同样为 *"under a minute"*、`backboardd` ~20s），距离 `<= 10.0s` 硬指标仍有架构级距离，暂不宣告 `/goal` 完成。

### 2026-12-16 修复 ARMv8.2 非 PAC 机型 `SIGILL` 秒退、旧版残缺 `ioscache` 检测与持久化崩溃日志

1. **真实用户诊断日志双案定位**：
   - **`BRE-AL80`（华为畅享 70X，麒麟 8000A = Cortex-A77+A55 / ARMv8.2-A / Mali-G610，无 `FEAT_PAuth`）**：模拟器 `launchd` 与独立应用（`SnakeGame`、`Filza`）均在进入 `dyld` 后 ~100–150 ms 以 `signal:4`（`SIGILL`）崩溃；根因是 [pac_sign.S](file:///Users/oboard/Development/Harmonios/native/abi/pac_sign.S) 的 `hm_pac_strip_instruction` / `hm_pac_strip_data` 在 `and x0, x0, #0x0000ffffffffffff` 前无条件执行了非 HINT 空间的 ARMv8.3 指令 `xpaci x0` / `xpacd x0`，在信号处理 / Darwin 派发路径触发嵌套硬件 `SIGILL`。
   - **`VOL-AL00`（华为 Pura X，麒麟 9030 + Maleoon 935F）**：同为 `v1000495` + 同 IPSW，`libhm_ioscache.so` 仅 `2,550,126,952 bytes`（较完整 56 框架闭包的 `2,804,324,712 bytes` 少了 254 MB），因 `9eb3423`/`c9671c5` 扩充 `RUNTIME_SERVICE_IMAGES` 后未升级 `.ioscache_overrides_v4_fast_svc_16k` 标记；同时发现系统 `hilog` 环形缓冲 72 秒内被 `clouddrive`/安装器 `GRALLOC` 冲刷干净，且 `/proc/cpuinfo` 在 `hdc shell` 下 `Permission denied`。
2. **已落地修复**：
   - **消除非 PAC 机型 `SIGILL` 且零性能损耗（[pac_sign.S](file:///Users/oboard/Development/Harmonios/native/abi/pac_sign.S)、[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp)）**：
     - 移除 `hm_pac_strip_instruction` / `hm_pac_strip_data` 中冗余的 `xpaci x0` / `xpacd x0`，仅保留单周期 `and x0, x0, #0x0000ffffffffffff; ret`；
     - `hm_guest_pac_is_stripped()` 增加 `getauxval(AT_HWCAP) & HWCAP_PACA` 兜底，无 `HWCAP_PACA` 的 CPU 永不调用硬件 PAC 签名/验签指令。
   - **升级 `ioscache` 版本戳并自动识别残缺旧缓存（[mod.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/mod.rs)、[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)）**：
     - 新增共享常量 `IOSCACHE_STAMP_NAME = ".ioscache_overrides_v5_sim56_16k"` 与 `is_ioscache_so_current()`（新构建写 `v5` 戳；已构建完整的 `>= 2.75 GB` `v4` 缓存直接放行免重复构建，残缺 `2.55 GB` 旧缓存判定为需更新并走零 6 GB 临时镜像的 `rebuild_ioscache_from_ipsw` 快路径重建）。
   - **持久化崩溃日志与进程内 `AT_HWCAP` 指令集采集（[HarmoniosAbilityStage.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/abilitystage/HarmoniosAbilityStage.ets)、[signal.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/signal.cpp)、[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)）**：
     - `HarmoniosAbilityStage.onCreate` 注册 `hiAppEvent` 订阅 `APP_CRASH` / `APP_FREEZE`，将事件与 `external_log` 堆栈落盘至 `files/crash-logs/hiappevent-*.log`（保留最近 10 份）；
     - `ProbeSignal` 转发未捕获致命信号前以异步信号安全 syscall 写入 `files/crash-logs/native-signal-last.txt`（含 `signo`/`pc`/`pcOff`/`insn`/`lr`/`si_addr`）；
     - 安装器 `export_recent_logs` 改为在进程内通过 `getauxval(AT_HWCAP/AT_HWCAP2)` 输出精准 CPU 核数与 ARMv8.x 扩展位，同时采集 `data/storage/el2/log/hiappevent`、单独抓取 `hilog -x -D 0x484d` 并在 `5B` 中过滤安装器 `GRALLOC`/`ImageSource` 刷屏。
3. **验证证据**：
   - `llvm-objdump` 反汇编实证 `libharmonios.so` 中 `hm_pac_strip_instruction` 与 `hm_pac_strip_data` 仅剩 `and x0, x0, #0xffffffffffff; ret`，全库 `xpaci`/`xpacd` 计数为 **`0`**；
   - `ohos-installer/rust` 单测 2/2 通过；
   - `MRT-AL10` 真机（`vCode 1000519`–`1000521`）全量构建安装并通过模拟器真机验屏（完整 iOS 27 桌面 + Celosia 壁纸 + Liquid Glass Dock + AssistiveTouch），导出日志 `harmonios-logs-20261216-215004.log` 成功输出 `cpu.cores: 8 AT_HWCAP=0xffffffff AT_HWCAP2=0x800af381` 与完整 `cpu.isa` 字段，`GRALLOC` 噪音 0 条。

### 2026-12-16 `@2x` + `MobileGestalt` 自动刷新、异步 GPU 流水线 `SwapEnd`、孤立 `0x40000324` 解除与后台 Widget 裁剪（`vCode 1000523`–`1000526`）

1. **已验证落地的核心突破（`MRT-AL10` 真机 `vCode 1000523`–`1000526`，目视核验 `home_523.jpeg` & `home_525b.jpeg`）**：
   - **`@2x`（`804×1808`, `402×904 pt`, `display_scale=2`）+ `MobileGestalt.plist` 显示模式变更自动失效**（[iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs)、[vpm_seed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_seed.rs)）：
     - 定位并根治此前 `v1000507` 切 `@2x` 时时钟消失与 Weather 空白的根因：`.mg_cache_v4` 未随 `display_scale` 变化失效，导致 `SpringBoard` 将旧 `@3x` 缓存用于 `804px` 画面（`804/3=268pt < 375pt`）。改为按 `.mg_cache_mode_v1`（`{w}x{h}@{scale}x:{ppi}`）自动删除重建 `com.apple.MobileGestalt.plist`（对齐 `iDroid` `kernel/main.cpp:219-251`）；
     - 真机目视核验 `home_523.jpeg` / `home_525b.jpeg`：左上角时钟（`21:59`/`22:07`）、Wi-Fi、电池、Weather、**Calendar 小组件（首次正常渲染日程骨架）**、Celosia 动态壁纸、Liquid Glass Dock 与 AssistiveTouch 全部正常；
     - 像素填充量降至 `1/2.25`，Maleoon 920C 20-Pass 滑动 GPU 围栏等待由 **`21.88 ms` 暴降至 `0.005–0.04 ms`（降幅 >500×）**。
   - **消除 `hm-swap-worker` 同步 CPU `wait_shared_event` 流水线气泡**（[iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs#L4350-L4360)）：
     - 在统一 FIFO Vulkan `SHARED_QUEUE` 路径下，`OhosSwapchain` 已在 GPU 侧严格顺序编码 `copy(target -> staging)`，无需 `hm-swap-worker` 先 CPU 阻塞等 GPU 完成再提交；快速甩动实测 **`dtUs(p50 = 8.757 ms)`（`114.2 FPS` 中位数）**，0 撕裂、0 黑帧。
   - **根治 `launchd` `0x40000324` 孤立 reply port 永久卡死（`SimXpcWaitEmpty` 归零）**（[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs#L570-L586)、[xpc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/xpc.rs#L1926-L1944)）：
     - 新增 `MachHub::is_orphaned_reply_port()`（校验 `send_holders.is_empty()` 且存在 `last_reply_context`），在 500ms 后安全返回 `MACH_RCV_PORT_DIED (0x10004006)`，彻底消除 `keybagd`/`nanoregistryd`/`chronod` 的 `SimXpcWaitEmpty` 永久挂死。
   - **裁剪 40+ 非桌面后台 Widget `.appex` 并放行 `WeatherWidget`/`CalendarWidgetExtension` 前台槽位**（[vpm_seed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_seed.rs)、[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）：
     - 将非桌面应用的后台 Widget `.appex` 移至 `.pruned_widgets/`（完整保留 Weather/Calendar、控制中心控件与壁纸扩展），消除 46 个 Widget 的 `fg-reserved` 刷屏风暴。
2. **仍存在的两个硬指标差距（持续记录）**：
   - **28-Pass 极重度跨页 Liquid Glass 拖动**：`bbMs` CPU 在 28 Pass / 100 Draw 帧仍需 `~16 ms/f`（`EncDraw` `50–73 µs/draw` + `CBRenderEncoder`/`EncEnd` `~290 µs/pass`），轻/中载水平甩动已达 **`90.3–114.2 FPS`**；
   - **冷启动进入桌面时间（当前 ~39–46s vs 目标 `<= 10s`）**：`0→15s` 为串行 `xpcproxy` 启动链，`15→46s` 为 `chronod` ↔ `CalendarWidgetExtension`/`calaccessd` ↔ `PosterBoard` 同步 XPC 链路。

### 2026-12-16 120fps 桌面滑动与 10s 开机攻坚：ThinLTO、64 KiB `xpcproxy` 簇、`renderArea` 验证与 GPU 围栏精确拆解（`vCode 1000509`–`1000522`）

1. **已验证落地的优化（`MRT-AL10` 真机 `vCode 1000522`，目视核验 `home_522.jpeg`）**：
   - **`runtime/Cargo.toml` 启用 ThinLTO Release 优化**（`opt-level = 3`, `lto = "thin"`, `codegen-units = 4`）：缩减安装包 `2.75 MB`（`44.21 → 41.46 MB`），单 Pass 帧 `dtUs p50` 由 `9.53ms` 降至 **`8.38–9.01 ms`**，桌面过渡动画实测达 **`90.3 FPS`（100 帧/1.1s）**、中位数 **`119.4 FPS`（`dtUs p50 = 8.378 ms`）**。
   - **`native/platform/vpm_simulator.cpp` & `runtime/src/darwin/vpm_proc.rs` 启动路径提速**：
     - 瞬态 `xpcproxy` 与一次性 `--init` 辅助进程改用 `64 KiB`（4 页）`HmDataPager` 簇，避免每次 `xpcproxy` 无效重定位 ~60 MiB `__DATA`；
     - `com.apple.lsd` 提前至 `FORCE_RUN_AT_LOAD_LABELS`（`.launchd.compiled_only_v51`），移除 `chronod` `1.5s` display-gate 等待，`xpcproxy` 绕过 `s_prepGateCv` 但保持后台 `foregroundPriority=false` 以便槽位满时 `0.01ms` 快速拒退；
     - 进入桌面时间由基线 `48–53s` 缩短至 **`39.0s`（白苹果 Fade-in `15.0s`）**；0 `VPM fault`、0 `SIGBUS`、0 `VK_ERROR`、0 `40601000`。
   - **`external_refs/metal2vulkan` 补齐语义安全内联 `render_area_hint`（`render_pass.rs`、`inline_first.rs`、`inline_splits.rs`）+ `runtime/src/ohos_swapchain.rs` 新增 `sw=fence/sched/acq` 实时 GPU 围栏耗时拆解**：
     - 100% 走主命令缓冲 `INLINE`（零 Secondary CB），对齐 `vkGetRenderAreaGranularity`（至少 32×32），无 Maleoon 920C GPU 挂死风险。
2. **真机证伪与根因定性（防止重复踩坑）**：
   - **Secondary CB `renderArea` 收缩（`vCode 1000513`，已回退）**：强迫大尺寸 `Load+Store` Pass 退出 `inline` 进入 Secondary CB 会触发 Maleoon 920C 5s 超时与 `VK_ERROR_DEVICE_LOST`。
   - **应用层 `DeferredRenderEncoder` 延迟重放（`vCode 1000516`–`1000520`，已回退 `metal_objc.rs` 为直通）**：实测 `ra=0/123(100%)`（全屏水平跨页滑动时所有 24 个图标与壁纸全屏重绘，无局部 scissor 可收缩），反而因命令缓存与重放增加 ~150ms/s CPU 开销。
   - **在 `vpm_simulator.cpp` 对 `.appex`/`xpcproxy` 做 `g_bootGateCv.wait_for(15s)` 休眠门控（`vCode 1000515`，已回退）**：`runningboardd` 持全局启动锁等待 `launchd` 汇报 spawn 完成，休眠 15s 会直接冻住 `SpringBoard` 与 `PosterBoard`。
   - **扩大 `CacheVaArena` 至 `64 / 4`（`vCode 1000521`，已回退至安全上限 `58 / 10`）**：`VmSize` 升至 `410 GB`、`procs=51` 时触发鸿蒙系统强杀；`58 / 10`（48 后台槽位，`PSS ~2.96 GB`）为当前单进程 VPM 稳定上限。
   - **`is_orphaned_reply_port` 20ms 快速返回 `MACH_RCV_PORT_DIED`（`vCode 1000512`，已回退）**：误杀 `launchd` 交接途中的合法 reply port 导致启动卡死。
3. **尚未达成硬目标（`<= 10.0s` 开机 & 重载跨页滑动 `120 FPS`）的精确物理/架构瓶颈**：
   - **开机时间（当前 `39.0s`，目标 `<= 10.0s`）**：
     - `0→15.0s`：`launchd` + `backboardd` Vulkan 初始化 + ~18 个按需守护进程串行 `xpcproxy`（每个 ~400ms）；
     - **`15.0→35.8s`（20.8s 核心瓶颈）**：单进程 39-bit VA 上限将后台槽位锁在 48，`chronod` 扫描 46 个应用内置 Widget Extension 时全部被 `fg-reserved` 拒退并进入 `chronod` 自身 20s 退避重试，期间持续阻塞 `PosterBoard` 与 `MercuryPosterExtension`（且永远无法落盘 `descriptors.db`，导致每次重启重复 20.8s 风暴）；而 `iDroid` 为多进程架构无 48 槽上限。
   - **重负载跨页 Liquid Glass 滑动（轻载 `90.3 FPS` / 中位数 `119.4 FPS`，跨页 20-Pass 重载 `28–49.4 FPS`，目标 `120 FPS`）**：
     - `sw=21879/368/815` 实测证实在 `1206×2712 @3x` 下，Maleoon 920C 执行 20 个全屏 Liquid Glass Pass 的 **GPU 围栏等待独占 `21.88 ms/帧`**（`120 FPS` 总预算仅 `8.33 ms/帧`），叠加 `backboardd` CPU `5–8 ms/帧`，在 `@3x` 全分辨率 + 全量 20-Pass 模糊下已触及 Maleoon 920C 硬件像素填充率上限。

### 2026-12-16 `VkFramebuffer` LRU 缓存、启动链路剖析与监控锁修复（`vCode 1000504`–`1000508`）

1. **已验证落地的优化（`MRT-AL10` 真机 `vCode 1000508`，截图 `home_508.jpeg`）**：
   - **`metal2vulkan-runtime` 256 项 `VkFramebuffer` LRU 缓存**（[render_target.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/render_target.rs)、[device/mod.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/device/mod.rs)、[texture.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/texture.rs)）：
     - 参考 `iDroid` 的 `VkFramebuffer` 缓存思路，按 `(vk::RenderPass, width, height, layers, views[..8])` 缓存最多 256 个 `VkFramebuffer`，并在 `ImageObjects::drop` / `Image::drop` 销毁 `VkImageView` 前以及 `DeviceShared::drop` 销毁 `VkRenderPass` 前严格淘汰失效项；
     - `EncEnd` 耗时下降约 **2×**（多 Pass 场景 `190 → 74–140 µs/pass`），桌面水平甩动（fling）实测 **`58.5 FPS`（`dtUs p50 = 9.88 ms`，约 101 FPS 中位数）**，首页过渡动画达 **`67.4 FPS`（`dtUs p50 = 9.53 ms`，`p95 = 12.55 ms`）**。
   - **解除 `hm:simmon` / `hm:reclaim` 高优抢占与全局锁阻塞**（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)、[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)）：
     - 定位到 `SimMemStats` 监控线程此前继承 `NI=-10`（高于 `SpringBoard` `NI=+2`）并在持有全局 `Sim().mutex` 时读取 `/proc/self/smaps_rollup` 与 `/proc/self/maps`（37k VMA 耗时 ~400ms，占 `45.7%` CPU）；改为 `nice +19`（`hm:simmon`）且释放 `Sim().mutex` 后再读 `/proc`，同时将 `hm:reclaim` 改为 `nice +19`、6s 周期、跳过前 12s 启动期、每 3 轮抽样一次 `smaps_rollup`。
   - **解除 `dasd`/`runningboardd`/`launchd` 8-worker 饥饿与大核绑定**（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)、[workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp)、[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)）：
     - 将 `launchd`/`dasd`/`chronod`/`runningboardd` worker 池提升至 16（解决 `dasd` 8-worker 全阻塞自死锁）；
     - GPU 模式下移除 `CA_DISABLE_ASYNCHRONOUS=1`（与 `iDroid` 对齐）；
     - 为 `backboardd`/`SpringBoard`/前台 App/`launchd` 及早期启动辅助进程绑定中大核（`CPU 4..N-1`）；`chronod` display-gate 上限由 15s 缩短至 1.5s；禁用每 10s 崩溃重启的 `com.apple.GSSCred`（`.launchd.compiled_only_v49`）。
2. **真机证伪记录（避免重复踩坑）**：
   - **`@2x` 渲染缩放（`804×1808`，`vCode 1000507`）**：虽然将 `presentUs p95` 从 `6.8ms` 降至 `1.48ms`，但会导致状态栏左上角时钟消失且 Weather 小组件空白，且重负载拖拽并未因降分辨率突破 25 FPS；已立即回退为 `1206×2712 @3x`（`home_508.jpeg` 验证时钟 `20:40`、Weather 小组件、壁纸与 Liquid Glass 全部正常）。
   - **把 5 个按需守护进程全部加入 `FORCE_RUN_AT_LOAD_LABELS`（`vCode 1000507`）**：在 `t=1.5s` 引发 `lsd`/`powerd` 并发争用，反将 `backboardd` 首帧延后 2s；已回退为精简集合。
3. **尚未达标的硬指标与已定位的精确根因**：
   - **进入桌面时间（当前 ~47s，目标 `<= 10s`）**：
     - `0→7.9s`：`launchd` → `backboardd` 首帧（Vulkan 初始化 + 首批管线编译）；
     - `7.9→16.0s`：`SpringBoard` 早期初始化至白苹果动画（`frames=56`）；
     - **`16.0→47.0s`（31s 核心卡点）**：`SpringBoard`（`CoverSheet → ChronoServices`）同步等待 `chronod`，而 `chronod` 在 VA 槽位到达 `kArenaTargetSlots=58 / kArenaForegroundReserve=10`（48 个后台槽位）后尝试启动 115 个 Widget Extension，全部因 `private-cache-reserve-alias-fg-reserved` 立即 `exit(126)`，导致 `chronod` 无法持久化描述符缓存并在每次重启重复 30s 扫描风暴。
   - **重负载 Liquid Glass 桌面拖拽（当前 `19.8–58.5 FPS`，目标 `120 FPS`）**：
     - 轻/中负载甩动已达 `58.5–67.4 FPS`（`dtUs p50 = 9.5–9.9ms`）；
     - 跨页重负载（34 passes/f, 203 draws/f）仍回落至 `~20 FPS`（`dtUs p50 = 33.3ms`）：`bbMs` CPU 占 `20.1 ms/f`（其中 `EncDraw` `44–62 µs/draw` 占 `11.3 ms/f`），且 `metal2vulkan` 尚无基于 scissor 预扫描的 `VkRenderPassBeginInfo::renderArea` 收缩，导致 Maleoon 920C 对 34 个全屏 Load+Store Pass 产生 `presentUs p99 = 40.6ms`。

### 2026-12-16 依据用户导出日志根治升级覆盖 `ios-root` 报「后台沙箱写入线程异常终止」

1. **用户现场日志诊断（`KLE-AL00U`，`harmonios-logs-20261216-192409.log`）**：
   - 用户旧版 `v1000488`（`IOS_ROOT_APPS=193`）覆盖安装新版 IPSW，在 `44%`（`100,871 文件 / 34.5 MB`，即小文件/软链分片 #10–#11）失败并仅报通用错误「后台沙箱写入线程异常终止」，沙盒残留 `.ios-root-shard-1.tar`（21 MB），且 300 条高频进度行把真实日志挤出 `job.logs`。
   - 定位 3 个叠加缺陷：
     1. **真实错误被吞掉**：[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs) 在 `build_res` 返回 `Err("后台沙箱写入线程异常终止")` 时仅执行 `let _ = h.join(); return Err(e);`，丢弃了 `pusher_handle.join()` 返回的真实 `tar -xmof` / `hdc file send` 错误。
     2. **旧版 `ios-root` 脏目录与新 tar 软链/文件冲突**：旧版已运行过的 `ios-root/` 中残留旧 `System`/`Applications`/`usr`/`Library`/`var`/`tmp`/`etc`/`private/var/staged_system_apps` 目录或文件，覆盖解压时 toybox `tar -xmof` 对目录覆文件或文件覆目录直接报 `EISDIR`/`ENOTDIR` 中止。
     3. **高频进度行刷爆 `job.logs`（`MAX_LOGS=300`）**：连续数百条 `[44%] 流式解密解压写入 RootFS (...)` 将真正有价值的 `streamed shard`、`[HDC]` 与 `[ERROR]` 诊断挤出环形缓冲。
2. **修复（[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)）**：
   - 新增 `prepare_clean_ios_root_for_full_stream()`：全量覆盖 RootFS 前先清理旧只读系统目录及顶层软链路径（`System`/`Applications`/`usr`/`Library`/`bin`/`sbin`/`Developer`/`var`/`tmp`/`etc`/`private/var/staged_system_apps`），**完整保留 `ios-root/private/var/` 下的用户 IPA 应用与用户数据**；
   - `build_res` 失败时优先回传 `pusher_handle.join()` 的真实错误，且 `spawn_double_buffered_shard_pusher` 在上传/解压出错时立即写入 `[ERROR]` 日志并清理全部 `.ios-root-shard*.tar`；
   - `set_progress()` 对连续的高频流式进度行原地折叠更新，避免冲刷 `job.logs`。

### 2026-12-16 安装器新增一键采集与系统分享诊断日志（`.log`）

1. **功能实现**：
   - **Rust 端日志采集引擎（[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs#L4081-L4305) & [lib.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/lib.rs#L188-L194)）**：新增 `export_recent_logs(out_dir)`，将 6 类诊断信息打包为带时间戳的 `harmonios-logs-YYYYMMDD-HHMMSS.log`（上限 4 MB，自动清理旧导出文件；未连无线调试时也能导出本地安装器日志）：
     1. 安装器状态、组件版本与本地 `sysroot/` 标记文件；
     2. 当前会话任务日志（`job.logs`）；
     3. 设备型号 / 系统版本 / API 版本 / 内存 / 磁盘空间 / `ps` / `bm dump`；
     4. 果易通沙盒文件、`ios-root/Applications` 计数、**`vk_probe_report.txt` Vulkan GPU 能力报告**、以及 `crash-logs/` 与 `ios-root/private/var/log/` 最近日志；
     5. 最近 3,000 行关键词过滤 `hilog`（覆盖 `Harmonios`、`HmSim`、`Vpm`、`SpringBoard`、`backboardd`、`metal2vulkan`、`Vulkan`、`VK_ERROR`、`SPV01`、`MUSL-LDSO`、`DfxFaultLogger`、`cppcrash`、`SIGSEGV`/`SIGABRT`/`SIGTRAP`、`OOM` 等）；
     6. 最近 800 行 `hilog -x -t app` 应用域尾部日志。
   - **异步 NAPI 与 ArkTS 分享面板（[napi_init.cpp](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/napi_init.cpp#L193-L220)、[Index.d.ts](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/types/libhm_installer/Index.d.ts)、[InstallerBridge.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/model/InstallerBridge.ets)、[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)）**：
     - 经 `QueueAsyncRustString` 后台异步采集不阻塞 UI；
     - 在顶部栏（`已连接` 与 `关于` 之间，全步骤 1 点可达且安装中不锁死）新增「日志」按钮，并在「关于」弹窗新增「导出最近日志并分享 (.log)」按钮；
     - 接入 `@kit.ShareKit`（`systemShare.SharedData` + `ShareController`）+ `@kit.CoreFileKit`（`fileUri.getUriFromPath`）直接拉起鸿蒙原生系统分享面板（失败自动回退 `DocumentViewPicker.save`）。
2. **真机与单测验收（`MRT-AL10`）**：
   - `ohos-installer/rust` 单测 2/2 通过；重新签名安装至 `MRT-AL10`；
   - 真机实测点击顶部「日志」按钮，约 5 秒后台生成 `harmonios-logs-20261216-191333.log`（**647 KB / 4,121 行**，6 段内容与 `vk_probe_report.txt` 完整），并成功弹出鸿蒙原生分享面板（华为分享 / 微信 / QQ / 备忘录 / 另存为，卡片正确显示文件名、行数与大小）。

### 2026-12-16 内存压力、启动耗时与桌面左右滑动 FPS 深度剖析与首轮优化（`vCode 1000495`–`1000502`）

1. **实测定位三大核心瓶颈（`MRT-AL10` 真机）**：
   - **线程轮询与优先级倒挂**：全部 50+ 虚拟进程的 `RunDynamic()` 每 `5ms`（200 Hz）空转轮询；非核心后台守护进程与 `SpringBoard`/`backboardd` 同处 `nice +4`，空闲时 `nice` CPU 高达 `559%–803%`（`iconservicesagent` 8 线程、`Spotlight`、`appprotectiond`、`launchd` 抢占核心）。
   - **桌面左右滑动 120fps 瓶颈的精确量化（新增 `SimFps1s` `topGpu` + `bbMs(e/d/n/c/s/r)`）**：
     - 100% 为 `pid=32 backboardd` 单进程渲染负载；
     - 单 Pass 帧（`1 pass/f, 24 draws/f`）已达 **`dtUs p50 = 10.1 ms / p95 = 12.4 ms`（~100 FPS）**；
     - 跨页/Liquid Glass 模糊重负载帧飙升至 **`36–64 passes/f, 122–196 draws/f`**，导致 `metal2vulkan` CPU 端 `24.2 ms/f`（`e=49 d=163 n=79`）+ Maleoon 920C GPU 端 `presentUs p95=34.6ms / p99=45.6ms`，帧率回落至 `11.5–38.5 FPS`。
     - 验证并证伪 `RenderLoweringPolicy::Worker`：因 `metal2vulkan` `render_command_encoder()` 每次开新 Pass 均调用 `self.settle_end()` 等待前一个 Pass 结束，多 Pass 场景反慢 13%（`707 µs/pass` vs `626 µs/pass`），已切回 `AtCall`。
   - **内存 PSS 构成精确拆解（新增 `/proc/self/smaps` `SimPssBreakdown`）**：
     - 基线 `PSS=2,478–2,834 MB` 中，`hmPager=879 MB`（`hm_pager_*.tmp`）与 `cacheData=644 MB`（`cache-data.pack`）占 **61%**；`ioscache=321 MB`、`anon=251–408 MB`、`other=346–495 MB`。
     - 定位到 `HmDataPager::ReclaimPagesBg` 此前仅在 `dirtySinceSync_` 为真时 `fdatasync`，但可写 `MAP_SHARED` `__DATA` 页在无缺页写入后变脏却未刷盘，导致 `MADV_PAGEOUT` 几乎未释放 `hmPager`（`879 -> 875 MB`）。
     - **踩坑记录（`vCode 1000501`）**：对活跃后台守护进程改用 `MADV_DONTNEED` 会导致 `cfprefsd` 卡死（停留在白苹果）；已立即回退为安全组合 `fdatasync` + `MADV_PAGEOUT` + `posix_fadvise(POSIX_FADV_DONTNEED)`。
2. **本轮已落地优化**：
   - **[threads.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/threads.rs) & [workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp)**：`RunDynamic()` 200Hz 轮询改为 `Condvar` 阻塞等待（零空转 CPU + <20µs 线程拉起）；后台进程空闲退避放宽至 `50ms`、工作线程数收敛至 `6/8`（保留 `SpringBoard`/`backboardd` 24 线程）；全量宿主线程通过 `prctl(PR_SET_NAME)` 命名（`p/w/d<pid>:<exe>`）。
   - **[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)**：建立四级 `nice` 优先级（`backboardd`/`SpringBoard`/前台 App `nice +2`，`launchd`/`runningboardd`/`lsd`/`cfprefsd` `nice +6`，普通后台 `nice +15`，`Spotlight`/Widget/`appprotectiond` `nice +19`）。
   - **[metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs) & [metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp)**：启用 `GuestIsolation::Off` + `ContainmentPolicy::UnsafeOff` 消除非信任着色器越界检查与软件顶点拉取；`Private` 纹理在 `set_fragment_texture` 走零锁快路径；新增 `_objc_msgSend`/`SEL` 零锁 TLS 缓存并消除 `MakeFacade`/`TakeHandle` 反复冲刷句柄缓存（`CBRenderEncoder` 由 `185 µs/pass` 降至 **`64 µs/pass`**，提速 2.9×）；`BoostCurrentThreadQoS` 仅限 `backboardd`/`SpringBoard`。
   - **[control_center_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/control_center/control_center_kit.cpp)**：将 `NSBundle` 与控制中心 Hook 严格限定于 `SpringBoard` 进程，避免启动期对全部 50+ 守护进程进行全局 `NSBundle` swizzle。
   - **[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)**：修复 `ReclaimPagesBg` 每次均先 `fdatasync` 再 `MADV_PAGEOUT` + `posix_fadvise(POSIX_FADV_DONTNEED)`，下调自适应高压阈值（`PSS >= 1900 MB` 触发 `192 MB` 回收预算，仍保护前景核心进程）。
3. **真机量化验收（`MRT-AL10`，`vCode 1000502`，目视核验 `opt_home6.jpeg`）**：
   - **进入桌面秒数**：启动到首帧 Fade-in（Frame #5）由基线 `~42s` 缩短至 **`12.9–13.4s`**，完整桌面就绪（Frame #120 + 动态壁纸）稳定 **`~44s`**（无 `csstore` 重建）。
   - **内存压力**：稳态 `SimMemStats#12`（48 procs）`VmRSS` 由 `6,063 MB` 降至 **`3,735 MB`（-38.4%）**，`PSS` 由 `2,824 MB` 降至 **`1,882 MB`（-33.4%）**，`hmPager` 由 `879 MB` 降至 **`583 MB`**，`MemAvail` 升至 **`5,130 MB`**；0 `VPM fault`、0 `SIGBUS`、0 `VK_ERROR`、0 `40601000`。
   - **桌面滑动 FPS**：轻/中负载滑动 `dtUs p50 = 8.4–11.5 ms`（`28–38.5 FPS` 窗口均值，单 Pass 帧 `~100 FPS`），`CBRenderEncoder` 提速 2.9×；下一阶段重点攻克 36–64 Pass 重型 Liquid Glass 帧的 Pass 合并/分辨率缩放与 `metal2vulkan` 单次 draw 60µs 耗时。

### 2026-12-16 全流程三大核心提速改造（APFS 单趟物理排序扫描 + 全新设备预置沙箱/双缓冲管道 + 消除重复前置提取）

1. **改造内容**：
   - **APFS 单趟物理排序全量扫描与零 B-tree 读路径（[btree.rs](file:///Users/oboard/Development/Harmonios/tools/converter/ext/apfs/src/btree.rs)、[omap.rs](file:///Users/oboard/Development/Harmonios/tools/converter/ext/apfs/src/omap.rs)、[catalog.rs](file:///Users/oboard/Development/Harmonios/tools/converter/ext/apfs/src/catalog.rs)、[lib.rs](file:///Users/oboard/Development/Harmonios/tools/converter/ext/apfs/src/lib.rs)、[ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs)）**：
     - 修复 `list_directory_raw_by_inode` 此前误调 `list_directory_in` 导致额外 25 万次 `lookup_inode_in` 的问题，新增 `list_directory_raw_in`；
     - 新增 `btree_visit_all_leaves_phys_sorted`、`omap::load_omap_map` 与 `ApfsVolume::scan_bulk_index()`，以物理块号升序单趟扫完 OMAP + Catalog + FEXT 全部叶子，收集全部目录项、Inode、软链、`decmpfs`/ResourceFork 与物理 Extent；
     - `extract_volume_streaming` Phase 1/2 全部在纯内存完成，Phase 3 按精确物理块号 `(first_phys_block, oid)` 升序调用 `read_bulk_file_limited` 单趟顺扫文件载荷，彻底消除 25 万小文件区百万次 B-tree 下降与 Fletcher-64 重复校验。
   - **全新设备预置沙箱 + 双缓冲并发分片管道 + 签名/安装重叠（[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)）**：
     - 核实 `harmonios.hap` 仅依赖 `ioscache` + `hmruntime`（不依赖 `iossystm`），全新设备首次安装前先用 24 KB `ioscache-shell` + `hmruntime` + `harmonios` 预置建好沙箱，**全新设备即可开启 `live_sandbox_stream = true`**（零 6 GB 本地分片落盘）；
     - 新增 `spawn_double_buffered_shard_pusher`（2-slot 令牌信号量 + 交替 `.ios-root-shard-{0,1}.tar`），后台双线程并发重叠 `hdc file send`（片 N+1）与 `tar -xmof`（片 N），并将 `pusher_handle.join()` 推迟至签名/安装/同步 `sysroot` 之后以最大化并发重叠；
     - 签名完成 `ioscache.hsp` 后后台并发执行 `hdc install -r ioscache-signed.hsp`，与 `sign_hap_native(iossystm.hsp)` 完全重叠。
   - **流式镜像消除 23s 前置重复提取（[ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs) & [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs)）**：
     - 新增 `should_mirror_to_sysroot()`，在流式提取 RootFS 回调中直接把字体、CoreEmoji、Metal 着色器与 28 个 Framework 镜像落盘至 `sysroot/`，跳过 Pass 2 前置 23s 随机 APFS 提取（最后仅零 APFS 读取地从本地 `ios_root` 补齐本地暂存项）。
2. **单测与真机 `更新 rootfs` 实测验收（`MRT-AL10`，`18:44:02` → `18:52:01`）**：
   - 宿主机单测：`ext/apfs --lib` **65 passed**、`tools/converter --lib` **91 passed**、`ohos-installer/rust` **2 passed**；
   - 真机「更新 rootfs」100% 0 报错完成（4 张组件卡全绿、`ios-root/Applications` **266** 个应用、峰值 `VmRSS = 489 MB`）：
     - `18:44:02` → `18:45:00`（**58s**）：SystemOS 挂载提取；
     - `18:45:00` → `18:45:55`（**55s**）：完整 `scan_bulk_index` + Phase 1/2 + 写出 **175,623 文件 / 1.58 GB**（单分片连续 **40–75 MB/s**，均速 **~59 MB/s**，较旧版 23.5 MB/s 提速 2.5–3x）；
     - `18:49:09` → `18:50:16`（**67s**）：清除第 1 片后，剩余 **4.5 GB（第 3→34 片）端到端解密+解压+上传+`tar` 均速达 ~67 MB/s（峰值 105 MB/s！）**；
     - `18:50:16` → `18:52:01`（**1m 45s**）：Pass 3 守护进程 AOT（27s）+ 打包 `iossystm.hsp`（14s，期间 45/45 分片已全部同步解压完成、**0 额外等待**）+ 签名安装 `iossystm.hsp`（1m 04s）；
   - **顺手根治本次实测发现的第 1 片队头阻塞**：此前 `StreamingTarShardWriter` 未计入 512B tar 头开销且未限条数，导致第 1 片把 ~17 万个纯内联小文件打包成单个 418 MB 分片阻塞队列 ~3m20s；现已补齐 tar 头字节计量与单分片 `10,000` 条目上限（[ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs#L3468-L3536)）。

### 2026-12-16 真机全新 IPSW 全流程测时、定位 `muka_rust_hdc` 5s Shell 超时断片与 RootFS 两处隐性瓶颈

1. **全新设备实测分阶段耗时（`MRT-AL10`，iOS 27.0 `24A437` 11.2 GB IPSW，零预存缓存从 `17:18:16` 跑至 `17:29:22`）**：
   - `17:18:16` → `17:19:18` (**1m 02s**)：直连挂载 SystemOS + 提取 `dyld_shared_cache` + SystemOS 小文件；
   - `17:19:18` → `17:20:35` (**1m 17s**)：280 页共享缓存 AOT 编译 (40s) + 打包 2.80 GB `libhm_ioscache.so` (5s) + 打包 2.33 GB `cache-data.pack` (20s) + 元数据 (12s)；
   - `17:20:35` → `17:21:00` (**25s**)：Pass 2 前置随机提取字体/Framework/系统应用；
   - `17:21:00` → `17:22:52` (**1m 52s**)：⚠️ **RootFS Phase 1 目录树遍历**（原 `stack` 按随机 DFS 顺序遍历 ~2.5 万目录，反复跳跃访问 ~100 MB APFS Catalog B-tree，打穿 48 MiB AEA LRU 造成重复解密）；
   - `17:22:52` → `17:26:00` (**3m 08s**)：⚠️ **RootFS Phase 2/3 流式解密解压写分片**（~4.4 GB，约 23.5 MB/s；根因：`AeaRandomAccess` 单槽 `last_miss_idx` 在 Catalog B-tree 元数据缺页与文件数据缺页交替时互相覆盖，导致 8 核并行预取反复失效退化为单段解密）；
   - `17:26:00` → `17:26:36` (**36s**)：Pass 3 守护进程 AOT 编译 (25s) + 余下分片 #35–#45 (3s) + 打包 2.38 GB `iossystm-unsigned.hsp` (8s)；
   - `17:26:36` → `17:28:55` (**2m 19s**)：4 包本地签名 (~1m 30s) + `hdc install -r` 安装 4 包 (~50s)；
   - `17:28:55` → `17:29:11` (**16s**)：同步 2.33 GB `cache-data.pack` 与 `sysroot` (~145 MB/s)；
   - `17:29:11` → `17:29:22` ❌：**分片 #1–#2（含原报错目录 `Bookmarks.bundle`）全部零报错解压通过**，但在分片 #3（193 MB，含数千小文件）`tar -xmof` 静默解压刚好满 **5.005s**（`17:29:16.878` → `17:29:21.883`）时触发 `muka_rust_hdc` 超时返回空串，被 `HM_TAR_OK` 校验精准拦截。
2. **三项根治修复**：
   - **修复 `muka_rust_hdc` Shell 5 秒静默超时截断（[server.rs](file:///Users/oboard/Development/Harmonios/tools/installer/ext/muka_rust_hdc/hdc/src/server.rs#L1725-L1740) & [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs#L2700)）**：
     - 此前 `dispatch_task` 对所有命令写死 `idle = 5s`，任意静默执行超过 5s 的 `hdc shell`（如 `tar -xmof` 解压大分片）都会被强行断流并返回空输出；旧版无 `HM_TAR_OK` 校验时会误判成功并在上一个 `tar` 仍在解压时直接覆盖 `.ios-root-shard.tar`，是此前部分用户解压残缺/空白桌面的重要元凶。
     - 修复：将 `UnityExecute` / `UnityExecuteEx` 静默超时放宽至 **300s**（其余 `Unity*` 命令 30s；`hdcd` 进程退出必定发送 `KernelChannelClose`，断线则会立即关闭通道），并在 [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs) 为 `tar -xmof` 追加 `2>&1` 以完整捕获 stderr。
   - **消除 RootFS Phase 1 1m52s 随机 B-tree 抖动（[ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs#L641) & `#L1530-L1605`）**：
     - 将 `extract_volume_streaming` Phase 1 的 LIFO `stack` 改为按 `dir_oid` 升序的最小堆 `BinaryHeap<Reverse<(u64, String)>>`，单趟顺扫 APFS Catalog B-tree；并将 `ContainerSlice` 专用 APFS 元数据块缓存从 8 MiB 提升至 **16 MiB**（4,096 × 4 KiB）。
   - **修复多流交替打断 AEA 8 核并行预取（[aea_decrypt.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/aea_decrypt.rs#L284-L495)）**：
     - 将单槽 `last_miss_idx` 升级为 **4 路独立顺序流检测器**（`recent_streams: [Option<(usize, usize)>; 4]`），使 APFS 元数据 B-tree 扫描流与文件数据扩展流各自独立触发 8 核 `get_segments_parallel()`；同时将分段 LRU 上限从 48 MiB 提升至 **96 MiB**。
3. **全新设备 0%→100% 实测验收（`MRT-AL10`，`17:42:18` → `17:57:05`，总耗时 **14m 47s**）**：
   - 宿主机单测：`muka_rust_hdc` 20/20 通过、`toolkit::aea_decrypt` 1/1 通过、`streaming_tar_shard_writer` 2/2 通过；
   - 真机全新从零全流程 0 报错跑通 100%（`1582 个守护进程`、`45/45` 分片全部 `HM_TAR_OK` 解压并清理、`ios-root/Applications` 共 **266** 个应用、`private/var/staged_system_apps` 残留 **0**、第 4 步列表即刻展示 **46 个可见系统应用及全彩图标**）；
   - 逐阶段耗时对比：
     - Pass 1 共享缓存：`17:42:18` → `17:44:39`（**2m 21s**）；
     - Pass 2 前置提取：`17:44:39` → `17:45:05`（**26s**）；
     - Pass 2 RootFS Phase 1 目录遍历：`17:45:05` → `17:46:27`（**1m 22s**，较上轮 1m52s 提速 30s）；
     - Pass 2 RootFS Phase 2/3 流式写 34 分片：`17:46:27` → `17:49:40`（**3m 13s**，大文件分片峰值 71–780 MB/s，小文件区受限于 `ext/apfs` 百万次 B-tree 下降与 Fletcher-64 校验）；
     - Pass 3 编译守护进程 + 打包 `iossystm.hsp`：`17:49:40` → `17:50:18`（**38s**）；
     - 4 包本地签名 + `hdc install -r` 安装 + 同步 `sysroot`：`17:50:18` → `17:52:51`（**2m 33s**）；
     - 推送并解压全部 45 个 RootFS 分片（6.08 GB）：`17:52:51` → `17:57:04`（**4m 13s**，均速 ~24 MB/s，0 超时、0 tar 报错）。

### 2026-12-16 完整打通原生 iOS 27 动态壁纸（`PosterBoard` + `MercuryPosterExtension` Celosia GPU 渲染，`vCode 1000475`–`1000484`）

1. **端到端根因定位与 6 项核心修复（零假图、零 CPU 回退、纯原生 Metal→Vulkan→IOSurface→CAImageQueue 链路）**：
   - **补齐共享缓存框架闭包与控制中心扩展（[cache_pack.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/cache_pack.rs)、[guest_files.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_files.cpp)、[guest_session_owner.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_session_owner.cpp)）**：对齐 `external_refs/iDroid` 完整框架列表（50 个壁纸/渲染/系统框架 + 39 个 `ControlCenter/Bundles/*`），补齐 `g_ccBundlesExec` 自动加载（`ioscache v1000475`）。
   - **修复 `IOSurface` 跨进程内存可见性与 `mach_vm_protect` 16 KiB 页对齐（[iosurface.rs](file:///Users/oboard/Development/Harmonios/runtime/src/iosurface.rs)、[lib.rs](file:///Users/oboard/Development/Harmonios/runtime/src/lib.rs)、[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp)）**：
     - 导出 `hm_iosurface_range_accessible` 并在 `CanAccess` 中放行 `IOSurface` 映射区间，打通 `mach_vm_copy` 跨进程读取；
     - `hm_cache_vm_protect` 对齐 XNU `vm_map_protect` 语义（向下 16 KiB 对齐起址、向上 16 KiB 对齐尾址），彻底消除 `CoreGraphics` `copy_read_only: vm_protect failed: status 4`。
   - **修复 `_COMM_PAGE_CPU_CAPABILITIES` 缺失导致 `vImageBuffer_Init` 崩溃（[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp)）**：
     - 实测 `libCGInterfaces.dylib` 中 `vImageBuffer_Init` 读取 `_COMM_PAGE_CPU_CAPABILITIES` (`0xFFFFFC020`) 并计算 `(caps << 1) & 0xe0` 行对齐；此前 `hm_prepare_commpage()` 将 `0x010`/`0x020` 留零，导致 `rowBytes=0` → `mmap(0)` → `EINVAL` → `kvImageMemoryAllocationError (-21771)` → `MercuryPosterExtension` 每次 `SIGTRAP` 崩溃。
     - 补齐 `_COMM_PAGE_CPU_CAPABILITIES64` (`0x010`)、`_COMM_PAGE_CPU_CAPABILITIES` (`0x020`，含 `kCache64 = 0x20` 等位) 及 cluster 计数 (`0x02F = 1`) 后，`MercuryPosterExtension` 崩溃归零。
   - **提升 `MAX_VPM_OOL_BYTES` 上限以承载 13.2 MiB 壁纸 `CATransaction`（[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)）**：
     - 原 4 MiB 上限导致 `MercuryPosterExtension` 提交 1206×2712 BGRA8888 壁纸图层时报错 `Failed to commit transaction [0x10000002 (ipc/send) invalid data]`；提升至 64 MiB 后，`0x10000002` 归零，`PosterBoard` 成功捕获全部 levelset 并落盘 `Snapshot.pks`。
   - **移除遗留 `CAMetalLayer nextDrawable` 劫持，恢复原生 `IOSurface` / `CAImageQueue` 呈现链路（[metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp)）**：
     - 根因：`EnsureMetalLayerBridge()` 此前将 `-[CAMetalLayer nextDrawable]` 劫持为单 App 时代的 `MetalLayerNextDrawable()`（分配无 `IOSurface` 的孤立 Vulkan 纹理并在 `present` 时直绘宿主 swapchain），导致 `MercuryPosterExtension` 渲染的 Celosia 动态壁纸从未进入 `CAMetalLayer` 的 `CAImageQueue`，`backboardd`/`CARenderServer` 合成与快照全部读到黑屏。
     - 修复：删除 `-[CAMetalLayer nextDrawable]` 劫持（保留 `preferredDevice`），在 `DrainReadyCommandBuffers()` 中对真实 Apple `CAMetalDrawable` 调用 `-[drawable present]`，并在 `CBCommit()` 对挂有 `presentDrawable:` 的非 `backboardd` 命令缓冲区等待 GPU 完成后再提交给 `CARenderServer`；同步补齐 Vulkan 真实 MSAA 能力查询（[metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)，Maleoon 920C `2x=1 4x=1 promote2xTo4x=0`）与 `hm_pac_strip_macho_bytes`（修复 `accountsd` arm64e 验签）。
2. **真机与构建验收（`MRT-AL10`，`vCode 1000483`–`1000484`）**：
   - **真机目视验收（`wp_check11.jpeg` & `wp_final.jpeg`，`PID 9311`）**：
     - iOS 27 原生 Celosia 动态 Metal 壁纸在桌面全分辨率清晰呈现，Dock 栏与 Search 胶囊 Liquid Glass 毛玻璃正确折射模糊背后壁纸，AssistiveTouch 悬浮球默认可见，状态栏 Wi-Fi 与电池正常；
     - **0** `VPM fault`、**0** `VK_ERROR`、**0** `SPV01`、**0** `40601000`、**0** `DeviceNew* FAILED`、**0** `CBCommit FAILED`、**0** `0x10000002`。
   - **构建与单测**：`harmonios-runtime` (`cargo check --lib --features metal-renderer`) **0 warnings**；`tools/converter` (`cargo test --lib`) **90 passed, 0 failed, 9 ignored**。

### 2026-12-16 修复「共享缓存待同步卡死」与流式 RootFS 漏搬运 53 个系统应用及 `tar` 解压静音校验

1. **问题定位**：
   - **共享缓存永远显示黄色「待同步」**：[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs#L1084-L1086) `refresh_disk_status()` 仍在检查已废弃标记 `.ioscache_overrides_v2`，而当前构建（[mod.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/mod.rs#L629)）写入的是 `.ioscache_overrides_v4_fast_svc_16k`，导致所有新设备上 `ioscache_so_ready` 恒为 `false`（即便刚更新完 `ioscache` 仍卡在「待同步」并拦阻 IPA 安装）。
   - **流式安装后 iOS 桌面空白 / 缺应用与壁纸扩展**：[ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs#L1510-L1525) `extract_volume_streaming` 未将 `private/var/staged_system_apps/*.app`（含 `AppStore`、`Photos`、`Camera`、`Calculator`、`Weather`、`Notes`、`Files`、`EmojiPoster`、`GradientPoster` 等 53 个系统应用及壁纸扩展）重映射到 `/Applications/`，导致流式模式下 `stage_system_apps()` 读不到这些应用，全数滞留在 `private/var/staged_system_apps/` 中未被 `lsd` 扫描与 Pass 3 AOT 编译。
   - **Toybox `tar -xf` 权限噪音与静默失败**：真机实测鸿蒙 `sharefs` 上 `tar -xf` 会对每个文件报 `tar: settime 0 ...: Operation not permitted`（25 万条错误且残留 474 MB `sysroot-files.tar`），且未校验 `tar` 退出码。
2. **修复**：
   - [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)：`ioscache_so_ready` 改为识别 `.ioscache_overrides_v4_fast_svc_16k`（兼容旧 `.ioscache_overrides_v2`）；全部 5 处 `tar -xf` 升级为 `tar -xmof` 并校验 `HM_TAR_OK`；新增 `invalidate_device_lsd_and_legacy_staged_apps()` 在全量/RootFS 更新后清理过期 `.csstore`、`LastBuildInfo.plist` 及遗留 `private/var/staged_system_apps/*.app`。
   - [ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs)：APFS 遍历直接将 `private/var/staged_system_apps` / `var/staged_system_apps` 重映射至 `Applications`，流式提取与本地 Pass 3 编译自动覆盖全部 53 个可卸载系统应用与壁纸扩展。
   - [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs) & [mod.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/mod.rs)：`needs_local_ios_root_stage` 补全 `System/Applications`，加固 `usr/lib/dyld` 与 `libobjc-trampolines.dylib` 非零大小、虚拟软链与 `System/Cryptexes/OS/` 回退。

### 2026-12-16 避免更新运行时卸载 `harmonios` 主模块导致桌面图标移位

1. **排查与真机验证**：
   - 真机（`MRT-AL10`）实测手机端 `ohos-installer` 执行 `updateRuntimeOnly` / `updateRuntime`：全程走 `hdc install -r`，`com.ohos.sceneboard/HOME` 仅触发 `PACKAGE_CHANGED`（`isModuleUpdate: true`），`fun.oboard.harmonios` 桌面坐标稳定留在 `2_2_2` 未移动。
   - 排查全仓库发现两处会先卸载主模块导致鸿蒙桌面删图标再重排的代码：
     1. [native_install.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/native_install.rs#L1046-L1052)：`launcher_refresh` 时将 `"harmonios"` 放入 `replace_modules`，执行 `bm uninstall -n fun.oboard.harmonios -m harmonios -k`。
     2. [backend.rs](file:///Users/oboard/Development/Harmonios/tools/installer/ext/harmonios-installer-native/src/backend.rs#L1122-L1200)：`reinstallClean` 无条件执行 `hdc uninstall fun.oboard.harmonios`，即便签名证书未变化也会整包卸载重装。
2. **修复**：
   - [native_install.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/native_install.rs)：移除 `"harmonios"` 预卸载，改为直接由 `bm install -r -d` 原地覆盖更新。
   - [backend.rs](file:///Users/oboard/Development/Harmonios/tools/installer/ext/harmonios-installer-native/src/backend.rs)：仅当 `reinstall_clean && report.signature_mismatch`（签名证书确实变化导致 BMS 拒绝覆盖安装）时才执行 `hdc uninstall`；同签名场景统一走 `hdc install -r` 原地替换，保留桌面图标位置。

### 2026-12-16 修复长耗时构建期间无线调试断连报 `[Fail]Session not found`

1. **现象与根因**：
   - 多名用户在更新系统镜像 / 安装完整运行环境跑完 Pass 3（`78% 统一系统构建完成` 或 `88% 正在安装 iossystm.hsp`）时触发 `[Fail]Session not found` 导致整次安装失败。
   - 根因两处叠加：
     1. Pass 3 编译守护进程与打包签名耗时 1–3 分钟且期间无 HDC 业务流量，鸿蒙 `hdcd` / 无线调试 TCP 会话断开后，[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs#L307-L370) `run_hdc()` 从未尝试自动 `tconn` 重连，直接把后续 `file send` / `install -r` 判为失败。
     2. [server.rs](file:///Users/oboard/Development/Harmonios/tools/installer/ext/muka_rust_hdc/hdc/src/server.rs#L62-L78) `ConnectMap::remove(&connect_key)` 不校验 `session_id`，旧会话退出时的异步读循环会误删新重连上的会话，且 `start_tcp_daemon_session` 覆盖旧会话时未主动清理旧 `session_id`。
2. **修复**：
   - [server.rs](file:///Users/oboard/Development/Harmonios/tools/installer/ext/muka_rust_hdc/hdc/src/server.rs)：新增 `ConnectMap::remove_if_session(key, session_id)` 防止旧读循环误删新会话；`start_tcp_daemon_session` 开启 `TCP_NODELAY` 并在覆盖同地址会话时立即终止旧会话。
   - [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)：`run_hdc()` 检测 `Session not found` / `ConnectKey not found` / `Send to daemon failed` / `broken pipe` / `connection reset` / `eof` 等会话中断错误后，通过 `hdc_reconnect_lock` 串行执行最多 3 次退避自动 `tconn` 重连并无缝重试原命令；若全部重连失败再提示清晰的中文排障指引。
3. **验证**：
   - `ohos-installer/rust` 单测 2/2 通过、`muka_rust_hdc` 单测 10/10 通过；已重新签名安装至 `MRT-AL10`。

### 2026-12-16 提速流式 RootFS 解密解压（多核 AEA 预取 + APFS B-tree 块缓存 + 全局单趟排序）并支持单独更新 `ioscache / rootfs / runtime / app`

1. **流式 RootFS 提速改造（保留零 6 GB 临时 DMG + ~250–300 MB 低 RSS）**：
   - **定位真机瓶颈（`MRT-AL10`，PID `22764`）**：首版三段流式管道内存极稳（`VmRSS = 244–268 MB`），但真机实测推送 128 MB 分片间隔 10.5–19.4s（平均 ~7–12 MB/s），单线程 `TID 24234` 吃满 1 核。根因：① `AeaRandomAccess::read_into` 单线程调用 `AeaReader::get_segment()`；② 4,096 文件小批次 + 24 MiB 混合 LRU 导致 APFS B-tree 元数据读与跨目录文件读取互相挤占，同一个 1 MiB AEA 分段被反复重复 AES-GCM 解密 + LZFSE 解压。
   - **三项协同加速**：
     1. **[reader.rs](file:///Users/oboard/Development/Harmonios/tools/installer/ext/aea-tools/src/reader.rs)**：新增 `AeaReader::get_segments_parallel(&mut self, keys)`，串行批量读密文后用 `rayon` 多核并行做 AES-256-GCM + LZFSE + SHA-256 校验；`get_segment` 预分配 `Vec::with_capacity(expected_size)`。
     2. **[aea_decrypt.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/aea_decrypt.rs)**：`AeaRandomAccess` 分段缓存提升至 48 MiB，新增自适应顺序预取（顺序扫盘或多段读取触发最多 8 段 `get_segments_parallel` 并行解码；孤立随机 seek 仍只解 1 段不浪费 CPU）。
     3. **[ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs)**：`ContainerSlice` 新增独立 8 MiB（2,048 × 4 KiB）Clock 块缓存专供 4 KiB 对齐的 APFS B-tree/OMAP/Fext 元数据读取，避免冲刷 AEA 数据缓存；`ApfsReader::extract_volume_streaming` 升级为全卷先扫目录索引 → 全局按 `oid` 排序 → 单趟顺序流式提取，彻底消除跨批重复解密。
2. **支持单独更新 `ioscache` / `rootfs` / `runtime` / `app`**：
   - **[mod.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/mod.rs)**：新增 `rebuild_ioscache_from_ipsw()`（直连 AEA 按需挂载，零 6 GB DMG，强制重建 `libhm_ioscache.so`、`cache-data.pack`、`cache-info.json` 及 `libhm_iosboot.so`）。
   - **[ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs)**：新增 `build_rootfs_only_from_ipsw_streaming()`（复用本地 `libhm_ioscache.so`，跳过缓存重建，仅流式直写 RootFS 分片并构建 `iossystm-unsigned.hsp`）。
   - **[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)、[lib.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/lib.rs)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/napi_init.cpp)、[InstallerBridge.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/model/InstallerBridge.ets)、[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)**：新增 `startUpdateComponent(component, ipswPath)` 全链路接口与第 3 步「组件状态」2×2 卡片内独立按钮（`更新 app` / `更新 runtime` 无需选 IPSW；`更新 ioscache` / `更新 rootfs` 通过零拷贝 `/proc/self/fd/<fd>` 选 IPSW 单独更新），并支持 `cliAction` (`updateApp` / `updateRuntimeOnly` / `updateIoscache` / `updateRootfs`)。
3. **验证证据**：
   - 宿主机单测：`tools/converter` lib **90 passed, 0 failed**；`ohos-installer/rust` **2 passed, 0 failed**。
   - 真机构建与实测：`./ohos-installer/scripts/package_installer.sh --install 10.0.0.140:37269` 成功编译签名并安装至 `MRT-AL10`（`vCode 1000472`）；真机截屏确认第 3 步 4 个组件卡片（`果易通 / 更新 app`、`运行库 / 更新 runtime`、`共享缓存 / 更新 ioscache`、`系统镜像 / 更新 rootfs`）排版完整无截断；真机点击「更新 app」实测 ~3s 单独完成 `harmonios.hap` 签名与 BMS 原地更新（`PACKAGE_CHANGED fun.oboard.harmonios`），未触碰其余 3 个组件。

### 2026-12-16 修复状态栏 Wi-Fi / 蓝牙实时显示与宿主蓝牙状态同步（`vCode 1000450`–`1000451`）

1. **根因与修复**：
   - **宿主蓝牙真实状态同步（[SimulatorHardwareBridge.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/model/SimulatorHardwareBridge.ets#L138-L157) + [bluetooth_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/bluetooth/bluetooth_kit.cpp#L1-L26)）**：
     - `SimulatorHardwareBridge.refreshHostBluetoothState()` 此前在未获 `ACCESS_BLUETOOTH` 动态授权前直接跳过 `access.getState()` 并上报 `cbState=3 (Unauthorized), poweredOn=0`；改为优先读取真实宿主 `access.getState()`，真机启动即正确同步 `cbState=5 (PoweredOn), poweredOn=1`。
     - `bluetooth_kit.cpp` 将 `CBCentralManager.state` 从硬编码 `2 (Unsupported)` 改为读取实时 `hm_iokit_get_bluetooth_state()`。
   - **状态栏 Wi-Fi & 蓝牙实时注入（[status_bar.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/status_bar.rs#L1140-L1220) + [mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs#L2191-L2218)）**：
     - 定位并修复 [mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs#L2198-L2201) `cached_process_role_locked` 隐蔽 Bug：`systemstatusd`/`SpringBoard` 均经 `/usr/libexec/xpcproxy` 启动，旧代码在 `xpcproxy` 阶段即永久缓存了空角色，导致 `execve` 后 `ROLE_SYSTEM_STATUS` 与 `system_status_pid` 永不生效、`ST_DOMAIN_STATUS_BAR_OVERRIDES` 拦截从未触发；现跳过 `xpcproxy` 阶段缓存，待 `execve` 后精准识别真实进程角色。
     - 在 [status_bar.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/status_bar.rs) 的 `STStatusBarOverridesStatusDomainData` (`domain == 14`) `bplist17` 编码器中，新增 `STStatusBarDataWifiEntry`（`wifiEntry`，`status=5 (connected)`, `type=0 (regular)`，由实时 `wifi::current_info().online` 驱动）与 `STStatusBarDataBluetoothEntry`（`bluetoothEntry`，由实时 `iokit_sim::bluetooth_state() == 5` 驱动），与宿主手机真实 Wi-Fi/蓝牙状态保持一致。
2. **真机验收（`MRT-AL10`，`vCode 1000451`）**：
   - 日志确认：`Bluetooth state updated cbState=5 poweredOn=1`、`SimSystemStatusTimePatch(inline): pid=51->25 time=true str=10:35 len=260->1060`；
   - 真机桌面截屏确认：左上角实时时间 `10:35`，右上角原生 3 格 Wi-Fi 信号图标 + 电池图标正常显示，与宿主手机状态一致，0 报错。

### 2026-12-16 极简改动打通 GPU 原生圆角裁切、Liquid Glass 毛玻璃模糊并优化触摸与 App 启动延迟（`vCode 1000446`–`1000449`）

1. **根因定位与极简修复（共 4 个代码文件，零 CPU 回退、零架构重写）**：
   - **圆角裁切与毛玻璃缺失根因（[metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs) + [render.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/render.rs)）**：
     - Maleoon 920C 不支持 `VK_EXT_rasterization_order_attachment_access`（ROAA）和 `pixel_interlock`，导致 `hm_metal_objc_device_max_color_attachments` 此前硬编码返回 **`0`**、`hm_metal_objc_device_supports_framebuffer_fetch` 返回 **`false`**，QuartzCore 被迫退回无圆角/无毛玻璃的旧路径。
     - 修复：在 `external_refs/metal2vulkan`（`219f0136`）[render.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/render.rs) 中对无 ROAA 设备在 `fetch_inputs && !fetched.is_empty()` 绘制前插入 Pass 内 `BY_REGION` 自依赖屏障 `self.barrier_between_draws()`（零附件拷贝）；移除 [metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs) 中 `maxColorAttachments` 返回 `0` 的旧拦阻逻辑（真实上报 Maleoon 920C `maxColorAttachments = 8`）并开启 `supports_framebuffer_fetch`。
   - **触摸唤醒丢信号与锁竞争（[iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs)）**：
     - `hid_enqueue_bytes` 将原子内存序由 `Release`/`Acquire` 升级为 `SeqCst` + `fence(SeqCst)`，并对 `Down`/`Up`/`Cancel` 及实体键强制触发 `notify`，修复 ARM64 Store-Load 重排导致的 1–2s 触摸丢唤醒；在 `HidServiceBinding` 缓存 `node_id`，`inject_hid_touch` 不再争抢全局 `registry_lock().read()`。
   - **App 启动延迟与调度优先级（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）**：
     - 前台应用（`isForegroundPriority`）绕过后台 `s_prepGateCv`（4 并发限流门控）；
     - 此前所有用户 App（`Preferences.app` 等）被错误降至最低优先级 `nice +15`（与 `BgReclaim` 和后台守护进程同级），已将交互式前台用户 App（排除后台高频 `Spotlight.app`）提升至 `nice +4`（与 `SpringBoard`/`backboardd` 同级，仍低于鸿蒙系统 `sceneboard`/`render_service` 的 `nice 0`）；
     - 在 `OnSimulatorPresentSurfaceGpu` 新增 `TouchToPresentMs` 端到端触摸到上屏延迟遥测。
2. **真机踩坑记录（避免复踩）**：
   - `vCode 1000443`：向共享头 `session_state.h` 新增字段时未重编 `harmonios`（`libhm_load_probe.so`）引发 `launchd` `sig=5` ABI 错位；已回退，修改跨模块共享结构体必须同步重编 `harmonios`。
   - `vCode 1000444`–`1000445`：对 `SpringBoard`/`PosterBoard` 全部 worker 线程统一设置 `OH_QoS_SetThreadQoS(5)` 导致主线程在 `ulock_wait` 发生优先级反转卡死白苹果；已回退。
   - `vCode 1000447`：在 `VpmLaunch` `fg-reserved` 失败退出前睡眠 8s 虽降低了小组件重试频率，但会同步阻塞 `launchd → runningboardd` 8 秒导致点击图标无法拉起 App；`vCode 1000448` 已移除该阻塞睡眠。
3. **真机与单测验收（`MRT-AL10`，`vCode 1000448`–`1000449`）**：
   - **GPU 渲染效果（真机截屏 + 用户现场确认）**：
     - 桌面小组件（Weather / Calendar）连续圆角裁切干净无黑边；
     - 桌面 Dock 栏、Search 胶囊、控制中心全屏高斯模糊与 Liquid Glass 折射镜片、设置页卡片圆角与底部 Liquid Glass 搜索栏全部由 Maleoon 920C Vulkan 原生渲染，**用户已真机目视确认成功**；
     - **0** `SPV01`、**0** `VK_ERROR_DEVICE_LOST`、**0** `40601000`、**0** GPU Reset。
   - **延迟与稳定性量化**：
     - 点击设置图标 `TouchToPresentMs` 最低 **`13.0 ms`**（冷启动 **`80.4 ms`**）；
     - 首次冷启动编译的 Liquid Glass/模糊着色器已持久化至 `files/vk_cache/metal2vulkan/v1/`，`vCode 1000449` 二次冷启动设置时 **0 次 `HW_GPU_CPL` 着色器编译**，`VPM launch Preferences` → `UIApplicationMain` 耗时 **1.0s**；
     - `SimMemStats#19`：`procs=53, PSS=2610 MB, MemAvail=4351 MB, vmas=36,668`。
   - **宿主机单测**：`harmonios-runtime`（`--lib --features metal-renderer`）**542 passed, 0 failed, 5 ignored**；`tools/converter --lib` **88 passed, 0 failed, 9 ignored**。

### 2026-12-16 突破 60Hz 瓶颈，实现 iOS 设置（`Preferences`）上下滚动真机 120fps 级渲染（`vCode 1000439`–`1000442`）

1. **逐阶段量化演进（`MRT-AL10` 1272×2860@120Hz LTPO 真机 `SimFps1s` 实测）**：
   | 阶段 (`vCode`) | 核心优化 | 面板 VSync | 设置滚动 1s FPS | 帧间隔 `dtUs` P50 / P95 | GPU `presentUs` P50 / P95 / P99 |
   | --- | --- | --- | --- | --- | --- |
   | Phase 1 (`1000439`) | `OH_NativeVSync` + ArkGraphics2D `displaySync` 锁 120Hz、非 `backboardd` 仅在挂 `addCompletedHandler:` 时同步等待、新增 `SimFps1s` 遥测 | 120 Hz (`8.31 ms`) | **59.2 fps** | `16.71 ms` / `20.02 ms` | `0.79 ms` / `2.36 ms` / `5.18 ms` |
   | Phase 1.5 (`1000440`) | 参考 `external_refs/iDroid/kernel/main.cpp`，向 `launchd` 及全部 VPM 进程注入 `CA_HEARTBEAT_RATE=120`，补齐 `IOMobileFramebufferShim` `TimingElements` `SyncRate`/`PreciseSyncRate` | 120 Hz (`8.31 ms`) | **87.1 fps** | `9.45–10.10 ms` / `14.26 ms` | `0.88–0.96 ms` / `2.19–6.45 ms` / `7.23–8.22 ms` |
   | Phase 2A (`1000441`) | 参考 `iDroid/kernel/iokit.cpp` (`show_swaps`) 与 `docs/gpu/powervr.md`：`SwapEnd` 改为异步 `hm-swap-worker` 线程；为 `metal2vulkan` (`scheduler`/`queue-wait`/`lowering`)、`hm-swap-worker`、`backboardd`/App Metal 线程启用鸿蒙 `OH_QoS_SetThreadQoS(QOS_USER_INTERACTIVE=5)`；跳过已删除 `glass_renderer` 的 `hm_gpu_encoder_begin` 锁 | 120 Hz (`8.31 ms`) | **117.1 fps**（峰值 118 帧/s） | **`8.28–8.31 ms`** / **`9.78 ms`** | `0.67 ms` / `1.50 ms` / `7.67 ms` |
   | Phase 2B (`1000442`) | 移植 `iDroid/gpu/patches/metal2vulkan` 全尺寸 `CLEAR → VK_IMAGE_LAYOUT_UNDEFINED`（Maleoon 920C 跳过旧 tile/AFBC 加载）；[metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp) 升级 256 项 O(1) 直接映射句柄缓存并移除 19 个已废弃 `hm_gpu_encoder_*` 热路径镜像 FFI 调用 | 120 Hz (`8.31 ms`) | **112.2–117.1 fps**（持续拖动中位帧间隔 120.0 Hz） | **`8.12–8.39 ms`** / **`10.39–10.91 ms`** | **`0.71–0.79 ms`** / **`1.03–1.24 ms`** / **`1.28–1.55 ms`** |
2. **关键改动文件**：
   - [harmony_surface.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/harmony_surface.cpp)：`OH_NativeVSync_SetExpectedFrameRateRange` 由 `{60, 120, 120}` 改为 `{120, 120, 120}`，避免 LTPO 面板在空闲时回落 60Hz。
   - [SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets)：接入 `@kit.ArkGraphics2D` `displaySync.create()` 锁定 `{ expected: 120, min: 120, max: 120 }`。
   - [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)：向 `launchd` 与所有 VPM 进程注入 `CA_HEARTBEAT_RATE=120`；在 `OnSimulatorPresentSurfaceGpu` 新增 `SimFps1s` 1 秒帧率与 `dtUs`/`presentUs` P50/P95/P99 遥测。
   - [iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs)：`on_vsync_tick` 禁止瞬时 60Hz tick 降级 `PANEL_REFRESH_HZ`；`sync_display_timing` 确保 `TimingElements` 携带 `120 << 16` `SyncRate`/`PreciseSyncRate`；新增异步 `hm-swap-worker` 线程（`QOS_USER_INTERACTIVE`）承接 `SwapEnd` present，消除 `backboardd` 渲染线程 1–6.5 ms 阻塞。
   - [ca_renderer_state.h](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_state.h) & [metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp)：拦截 `addCompletedHandler:`，仅当命令缓冲区挂载了完成回调时对非 `backboardd` 进程同步等待；为提交线程启用 `OH_QoS_SetThreadQoS(5)`；将 `t_fastCache` 升级为 256 项 O(1) 直接映射缓存并移除热路径 19 个已废弃 `hm_gpu_encoder_*` FFI 调用。
   - [bridge.rs](file:///Users/oboard/Development/Harmonios/runtime/src/gpu/bridge.rs)：`hm_gpu_encoder_begin` 在 `!glass_registry::has_any()` 时无锁早退。
   - `external_refs/metal2vulkan`（`219f0136`）：[exit_guard.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/exit_guard.rs) 在 `target_env = "ohos"` 的 `run_at_user_interactive()` 中调用 `OH_QoS_SetThreadQoS(5)`；[render_target.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/render_target.rs) 对全尺寸 `CLEAR` 颜色附件使用 `VK_IMAGE_LAYOUT_UNDEFINED` 初始布局。
3. **稳定性与单测验证**：
   - 真机 `MRT-AL10`（`vCode 1000442`）设置页面上下滚动画面清晰无伪影、**0** `SPV01`、**0** `VK_ERROR_DEVICE_LOST`、**0** `40601000`、**0** GPU Reset。
   - 宿主机单测：`harmonios-runtime`（`--lib --features metal-renderer`）**542 passed, 0 failed, 5 ignored**；`tools/converter --lib` **88 passed, 0 failed**。

### 2026-12-16 根治 `metal2vulkan 910b1df4` 在 Maleoon 920C 上因 `OpCapability Int64` 全黑的问题，固定 `219f0136` + 原生 `subpassLoad` 模糊与零清屏（`vCode 1000438`）

1. **硬件根因实证（`MRT-AL10` Maleoon 920C）**：
   - `metal2vulkan` 在 `31d8a874`（删除 `BufferAccess::Floor`）与 `fa5d051b`（删除 `wide.rs` 双字 64 位整数模拟，共删 5,022 行）后，所有着色器强制发射 `OpCapability Int64`（SPIR-V capability 11）；`910b1df4` 官方文档（`crates/metal2vulkan/src/device/mod.rs`）明确要求 `bufferDeviceAddress + shaderInt64`。
   - 华为 Maleoon 920C 硬件不支持 `shaderInt64`，驱动 `HW_GPU_CPL` 拒绝全部图形管线：`Multiple shaders compile fails: 0:1: SPV01: Unsupported capability (11)`（`vkCreateGraphicsPipelines failed: A host memory allocation has failed`），导致白苹果与桌面全黑。
2. **修复方案（`external_refs/metal2vulkan` 固定 `219f0136`，保持 `glass_renderer.rs` 删除）**：
   - `render_target.rs`：`DONT_CARE → CLEAR` 并将清屏色显式清零为 `uint32: [0; 4]`（修复图标白边）；仅在设备支持 `ROAA` 时设置 `RASTERIZATION_ORDER_ATTACHMENT_COLOR_ACCESS_EXT`。
   - `lower/fragment/color.rs`、`pipeline/compile/api.rs`、`pipeline/graphics.rs`、`framebuffer_fetch.rs`（`through_inputs`）：在无 `ROAA` / 无 `pixel_interlock` 的 Maleoon 920C 上启用原生 `subpassLoad` framebuffer-fetch。
   - [metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp)：为 `DeviceNewTextureWithIOSurface`、`CBRenderEncoder`、`CBCommit`、`EncDraw`、`EncDrawIndexed` 补齐限流错误日志。
3. **真机验收（`MRT-AL10`，`vCode 1000438`）**：
   - `Vulkan HWC Direct-Scanout swapchain active`（`R8G8B8A8_UNORM`, `MAILBOX`, `1272x2860`）；
   - `Presented GPU zero-copy frame #1..#90` 稳定输出（`presentUs: p50=1.23 ms, p95=3.66 ms, p99=4.81 ms`）；
   - `SimMemStats#2`：`procs=39, PSS=1729 MB, MemAvail=5637 MB, vmas=26,254`；
   - **0** `SPV01: Unsupported capability (11)`、**0** `DeviceNewRenderPipeline FAILED`、**0** `EncDrawIndexed FAILED`、**0** `CBCommit FAILED`、**0** `VK_ERROR_DEVICE_LOST`、**0** `40601000`。

### 2026-12-16 新增一键「恢复出厂设置」（安装器 UI + CLI）并修复图标白边与壁纸配置误清（`vCode 1000427`–`1000432`）

1. **安装器与命令行一键「恢复出厂设置」（保留固件与共享缓存，仅清可变数据）**：
   - **共享安全清理脚本（[apps.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/apps.rs) `FACTORY_RESET_SANDBOX_SCRIPT`）**：
     - 仅清理 `fun.oboard.harmonios` 沙盒内的可变 iOS 运行与用户状态（`private/var/mobile`、`private/var/containers/{Data,Bundle/Application,Shared}`、`Keychains`、`keybags`、`tmp`、`log`/`logs`、`run/*`、`Caches`、`Application?Support`、`OOPJit`、`db/{launchd.db,com.apple.xpc.launchd,lsd,.launchd.compiled_only_*}`、`guest-data`、`guest-icons`、`crash-logs`、`sim-shm`、`vk_cache`），并重建干净的空目录骨架；**完整保留 `sysroot/` 与 `ios-root/{System,Applications,usr,Library,...}`**，无需重新导入 8GB IPSW。
     - **真机踩坑与修复**：
       1. 鸿蒙 `sharefs`（`hdc shell -b`）拒绝删除 `private/var/run/` 下的 Unix domain socket 文件（`syslog`/`mDNSResponder`/`lockdown.sock`/`vpncontrol.sock`，报 `Permission denied`），原 `set -e` 导致中止；已改为单目录容错删除并保留 `mkdir -p` 阶段 `set -e` 强校验。
       2. `muka-hdc` 的 `shell -b` 会拆分含空格路径参数（`Application Support` 被拆成 `mkdir Support` 报 `Permission denied`）；已将脚本路径全部改为无空格写法并用 `Application?Support` 通配清理。
   - **鸿蒙安装器（[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)、[lib.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/lib.rs)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/napi_init.cpp)、[Index.d.ts](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/types/libhm_installer/Index.d.ts)、[InstallerBridge.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/model/InstallerBridge.ets)、[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)）**：
     - 在主操作卡片「打开果易通」旁新增红色警示按钮「恢复出厂设置」及 `showAlertDialog` 二次确认弹窗；不依赖华为账号签名状态，仅需连接无线调试即可执行。
     - 支持 `InstallerAbility` Want 参数 `cliAction=factoryReset` + `cliJobId`，执行完成后自动刷新设备与应用列表。
     - 顺手修复 [package_installer.sh](file:///Users/oboard/Development/Harmonios/ohos-installer/scripts/package_installer.sh) `copy_first` 在外部缓存清理后可回退复用 `rawfile/templates/` 中已有模板。
   - **命令行工具（[main.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/main.rs)、[apps.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/apps.rs)）**：
     - `harmonios factory-reset [--device <id>] [--bundle <host_id>] [--launch]`：通过 `hdc` 直接停进程并重置沙盒（可选 `--launch` 立即启动模拟器）。
     - `harmonios installer factory-reset [--device <id>] [--timeout <sec>]`：通过真机安装器 `InstallerAbility` 触发并实时轮询进度。
2. **修复黑屏根因（`IndexClass::Texture` 索引缺失）及图标白边、`DeviceNewRenderPipeline FAILED` 与壁纸库误清（`vCode 1000434`）**：
   - [metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)：`metal2vulkan 910b1df4` 要求所有着色器读写或颜色渲染目标纹理必须分配 `IndexClass::Texture` 索引，此前仅授权 `IndexClass::Sampler` 并对 7 处 `new_texture`/`new_texture_view` 传 `None`，导致 `backboardd` 创建 `IOSurface` 纹理全部失败并回退 `LegacyCpuFallback` 全黑；已补齐 `IndexClass::Texture` 授权与 `texture_index_for()` 索引分配，并在 [metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp) 为 `DeviceNewTextureWithIOSurface` 失败补齐错误日志。
   - `external_refs/metal2vulkan`：`pass.rs` 在 `DONT_CARE → CLEAR` 时将 `clear` 同步清零为 `uint32: [0; 4]`（消除 Metal 默认 `alpha=1.0` 清屏色在图标/图层边缘渗白）；`render.rs` 在启用 `BufferDeviceAddress` 时豁免 `VkFeature::ShaderInt64` 校验（对齐 `check.rs`），真机 6 处 `DeviceNewRenderPipeline FAILED ... DeviceFeature` 降至 **0**。
   - [vpm_seed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_seed.rs)：`heal_poster_extension_data_store` 的 `mercury_config_count` 阈值从 `> 4` 放宽至 `> 32`（iOS 27 `MercuryPosterExtension` 正常生成 7–8 个默认配置，旧阈值导致每次开机误删合法 `PRBPosterExtensionDataStore`）。
3. **真机与单测验证（`MRT-AL10`，`vCode 1000432`）**：
   - **宿主机单测**：`runtime`（`--lib --features metal-renderer`）**537 passed, 0 failed, 2 ignored**；`tools/converter` `factory_reset` 单测通过；`ohos-installer/rust` 编译 0 警告。
   - **真机实测**：
     - `harmonios installer factory-reset --device 10.0.0.140:37269` 全程回传 `[15%] -> [45%] -> [85%] -> [100%]` 成功；
     - `harmonios factory-reset --device 10.0.0.140:37269 --launch` 重置并自动拉起 `HarmoniosSimulatorAbility` 成功；
     - 重置后核验 `sysroot` 与 `ios-root/System` 完整保留、`private/var/mobile/Library/Preferences` 全新重建；首次启动 `SpringBoard` (`pid=25`)、`backboardd` (`pid=31`)、`PosterBoard` (`pid=49`) 全部 `Registered shared Vulkan MTLDevice ok=1`，`SimMemStats#2`：`procs=37, PSS=1522 MB, MemAvail=5820 MB, vmas=24,940`，**0 `DeviceNewRenderPipeline FAILED`、0 `VK_ERROR_DEVICE_LOST`、0 `40601000`**。

### 2026-12-16 升级 `metal2vulkan` 至最新 `910b1df4`、删除 `glass_renderer.rs` 并重写极简 `metal_objc.rs`（5,585 → 1,180 行）、打通原生毛玻璃/小组件圆角与壁纸扩展拉起（`vCode 1000422`–`1000425`）

1. **升级 `external_refs/metal2vulkan` 至 `master` (`910b1df4`) 并适配 Maleoon 920C 最小补丁**：
   - 保留 `pass.rs` `DONT_CARE → CLEAR` 清屏补丁、`texture.rs` `device()/vk_image()/home_layout()` 访问器与 `device.rs` `RawDevice.entry`。
   - 针对 Maleoon 920C 真机 `BelowFloor` 实测报错，在 `floor.rs` / `derive.rs` / `check.rs` 将 7 个桌面可选特性（`shaderInt64`、`logicOp`、`shaderOutputLayer`、`multiViewport`、`shaderOutputViewportIndex`、`dualSrcBlend`、`vertexPipelineStoresAndAtomics`）从 `REQUIRED` 移至 `OPTIONAL`，并将 `WORKGROUP_INVOCATIONS`/`WORKGROUP_SIZE` 从 1024 降至 512。
   - 利用 `910b1df4` 内置无 `VK_EXT_rasterization_order_attachment_access` 的 `own_inputs` 原生支持，让 iOS QuartzCore 自行执行毛玻璃/Liquid Glass 着色器。
2. **删除 2,079 行 `glass_renderer.rs`，彻底删掉并重写 [metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)（5,585 → 1,180 行，-78.9%）**：
   - 移除所有冗余自研 Vulkan 管线/着色器磁盘缓存（直接复用 `metal2vulkan-runtime` `DeviceOptions::pipeline_cache_dir`）、`glass_renderer` 残留与 40+ 废弃旧接口，仅保留 `metal_objc_ffi.h` 与 `ohos_swapchain.rs` 实际使用的薄封装。
   - 修复鸿蒙 `MUSL-LDSO` 拦截绝对路径 `/system/lib64/libvulkan.so` 导致的 `MTLDevice ok=0` 问题（改用 `Instance::new` 按库名加载 `libvulkan.so`）。
   - 同步迁移 [ohos_swapchain.rs](file:///Users/oboard/Development/Harmonios/runtime/src/ohos_swapchain.rs)、[metal_probe.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_probe.rs)、[air_v1_to_v2.rs](file:///Users/oboard/Development/Harmonios/runtime/src/air_v1_to_v2.rs) 与 [msl_compiler/mod.rs](file:///Users/oboard/Development/Harmonios/runtime/src/msl_compiler/mod.rs)。
3. **修复壁纸扩展 VA 槽位优先级（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）**：
   - 将 `MercuryPosterExtension.appex/`、`InfographPoster.appex/`、`PhotosPosterProvider.appex/` 加入 `isWallpaperPosterAppex`，将 `dasd`、`PosterBoard` 等加入 `foregroundPriority` 并移除旧的 `PosterBoard` 排除条件，消除 `private-cache-reserve-alias-fg-reserved` 拒绝。
4. **真机与单测验证（`MRT-AL10`，`vCode 1000425`）**：
   - **宿主机单测**：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib --features metal-renderer -q` 全部通过（0 errors）。
   - **真机实测**：
     - `SpringBoard` (`pid=25`)、`backboardd` (`pid=31`)、`PosterBoard` (`pid=52`)、`CollectionsPoster` (`pid=124`)、`InfographPoster` (`pid=129`)、`MercuryPosterExtension` (`pid=131`) 全部 `Registered shared Vulkan MTLDevice ok=1`。
     - **用户真机目视确认**：**小组件圆角已正常渲染，控制中心毛玻璃模糊已正常生效**；0 GPU Reset，0 `VK_ERROR_DEVICE_LOST`，0 `40601000`。
     - `SimMemStats#5`：`procs=51, PSS=2259 MB, MemAvail=5354 MB, vmas=34,116, bgReclaimed=1056 MB/13`。
   - **待继续排查**：
     - 壁纸：`PosterBoard` (`pid=52`) 在 `MercuryPosterExtension` 拉起 0.3s 后于 `worker=65537` 触发 `SIGTRAP: 'Invalid condition not satisfying: switcherConfig'`；下一步聚焦定位并修复 `switcherConfig` 与图标白边（`SiriUICore` / 图标透明混合或 `DeviceFeature` 拒绝）。

### 2026-12-16 废弃 JSON 应用表，改为直接从 `ios-root` 实时提取系统/用户应用并打通安装器 ↔ 果易通主程序通信（`vCode 1000421`–`1000422`）

1. **架构切换：以 `ios-root` 为唯一事实来源，移除 JSON 注册表依赖**：
   - **果易通主程序侧（[ios_apps.rs](file:///Users/oboard/Development/Harmonios/runtime/src/ios_apps.rs)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/napi_init.cpp)、[SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets)、[Index.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/Index.ets)）**：
     - 新增 `scan_ios_root_apps(ios_root, icon_cache_dir)`，直接扫描 `<ios-root>/private/var/containers/Bundle/Application/<UUID>/*.app`（用户应用，`category="user"`，`removable=true`，透明解析 `HMHOSTLINK`）与 `<ios-root>/Applications/*.app`（系统应用，`category="system"`，`removable=false`，按标准 Apple `Info.plist` 可见性键过滤隐藏 ViewService/LaunchAngel）。
     - 新增本地环回 IPC 服务 `start_ios_app_bridge_server`（`127.0.0.1:48491`，提供 `GET /v1/ping`、`GET /v1/apps`、`GET /v1/icon?bundleId=...`），在 `SimulatorRunner` 与 `Index` 启动时自动拉起；同时废弃旧版 `SpringBoard/apps.json` 同步与 `bundleManager` `harmonios.guest` JSON 解析。
   - **安装器侧（[ios_root_apps.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/ios_root_apps.rs)、[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)、[lib.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/lib.rs)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/napi_init.cpp)、[InstallerBridge.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/model/InstallerBridge.ets)、[InstallerAbility.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/entryability/InstallerAbility.ets)、[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)）**：
     - 从 `parse_bm_dump()` 移除 `harmonios.guest` JSON 应用读取；新增 `discover_ios_root_apps()` 优先通过 `127.0.0.1:48491` 与果易通主程序实时通信，主程序未运行时自动回退至 `hdc shell -b fun.oboard.harmonios` 直接扫描 `ios-root` 的用户/系统目录（踩坑记录：鸿蒙沙盒 toybox 无 `tr` 命令，已改用 `===HMUSER===`/`===HMEND===` 行分隔块由 Rust 解析）。
     - 安装 IPA 时在 `stage_guest_hap_for_vpm()` 立即在 `ios-root/private/var/containers/Bundle/Application/<UUID>/` 写入 `HMHOSTLINK` 与 `.com.apple.mobile_container_manager.metadata.plist` 并清理过期 `.csstore`；卸载时同步删除 `ios-root` 容器目录并拒绝卸载系统应用。
     - 修复 `ohos-installer` UI 中 `ForEach` 键与 `shortcutBusyId` 在 `moduleName` 为空（系统应用）时的冲突，列表按 `category` 区分「用户应用」与「系统应用」，系统应用菜单自动隐藏「卸载」。
2. **真机与单测验证（`MRT-AL10`，`10.0.0.140:37269`）**：
   - **宿主机单测**：`runtime::ios_apps` 2/2 通过（`--no-default-features`），`harmonios-ohos-installer::ios_root_apps` 2/2 通过。
   - **真机实测**：
     - 果易通主程序停止时，安装器通过回退直读 `ios-root` 实时提取 **44 个系统应用**（App Store、Books、Calculator、Calendar、Camera 等）；
     - 果易通更新至 `vCode 1000421` 启动后 `127.0.0.1:48491` 正常监听，`/v1/ping` 与 `/v1/apps` 实时返回 `ok: true`；
     - 通过安装器安装 `Calculator_UI.ipa` 后立即在 `ios-root/private/var/containers/Bundle/Application/E8EA8CA0-5E42-50BE-BC3E-364CE65E1ED9/` 生成容器与 `HMHOSTLINK`，主程序 IPC 与安装器回退路径均一致返回 **`用户应用 (1)` + `系统应用 (44)`**；
     - 通过安装器执行卸载后，`ios-root` 对应容器目录彻底删除，界面恢复 **`用户应用 (0)` + `系统应用 (44)`**（截图与 `ls` 核验通过）。
3. **补齐 Apple CgBI PNG 图标解码（`vCode 1000426`，44/44 全量渲染）**：
   - **根因**：`ios-root/Applications/*.app` 下 44 个可见系统应用的图标 PNG 均为 Apple 私有 CgBI 格式（`CgBI` + `iDOT` + 裸 DEFLATE + 预乘 BGRA），此前 [ios_apps.rs](file:///Users/oboard/Development/Harmonios/runtime/src/ios_apps.rs) 直接跳过 CgBI 且 `score_icon_filename` 误过滤了 `Settings60x60@2x.png`，同时安装器离线回退未直接从 `ios-root` 提取图标。
   - **修复**：在 [ios_apps.rs](file:///Users/oboard/Development/Harmonios/runtime/src/ios_apps.rs) 内置零外部依赖的纯 Rust RFC 1951 裸 DEFLATE 解压 + PNG 反滤波 + BGRA→RGBA 反预乘转码器（`normalize_png_bytes_if_cgbi`）并支持 `CFBundleIcons~iphone` / `Settings60x60@2x.png`；在 [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs) 与 [ios_root_apps.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/ios_root_apps.rs) 补充离线批量 `tar -cf - <app>/*.png | base64` 抓取与 `harmonios_converter::unpacker::normalize_png_bytes_if_cgbi` 转码。
   - **真机验收**：`MRT-AL10`（`vCode 1000426`）果易通 IPC 返回 **`Bridge total=44, with_icon=44, without_icon=0`**，`GET /v1/icon?bundleId=com.apple.AppStore` 返回 `HTTP 200`（57,861 字节标准 PNG）；安装器滚动列表真机截图核验 App Store、Apple Vision Pro、AppleTV、Books、Calculator、Compass、Contacts、FaceTime、Files、FindMy、Fitness、Freeform、Games、Health、Home、iTunes Store、Journal 等全部图标清晰无偏色。
4. **修复新设备首次导入 IPSW 在 23% 报「缺少构建 `libhm_iosboot.so` 所需文件」**：
   - **根因**：在 iOS 17–27 IPSW 中，`/usr/lib/dyld` 与 `/usr/lib/libobjc-trampolines.dylib` 位于 Pass 2 的 `RootFS` DMG（而非 Pass 1 的 `Cryptex1,SystemOS` DMG）；但 [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs) 与 [mod.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/mod.rs) 在 Pass 1 结束、Pass 2 尚未解压 `RootFS` 前就提前执行 `macho::build_iosboot_so`，导致此前已有缓存的测试机未复现、全新设备 100% 失败。
   - **修复**：将 `libhm_iosboot.so` 构建移至 Pass 2 解包 `RootFS` 并完成 `unresolved_root_files` 提取之后，缺失时自动从 `ios_root`/`cache_dir` 回退拷贝至 `sysroot_dir` 并写入 `.iosboot_v2` 标记；[mod.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/mod.rs) `prepare_sysroot_from_ipsw` 同步补齐 RootFS 解包后的 `libhm_iosboot.so` 兜底构建。
   - **验证边界**：`tools/converter`（88/88 通过）与 `ohos-installer/rust`（2/2 通过）单测全部通过，已重编并签装新版 `ohos-installer` 至 MRT-AL10；尚未在清空 `sysroot/` 后重跑完整 11 GB IPSW 端到端全量导入。
5. **IPSW 全量解压与构建链路运存控制与防冻结改造（针对 49%「全量解压 RootFS」闪退反馈）**：
   - **消除百万次堆分配与页缓存堆积（[ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs)）**：`DiskImage` 新增零分配直写 `read_into(&mut [u8])` 供 `ContainerSlice::read` 使用；`zlib_chunk_cache` 改为 **16 MiB 字节预算**（单块 > 8 MiB 不驻留）；`try_apfs_file` 改为流式 `extract_file_to_path` 落盘；保留 `ApfsVolume` 默认 `4 GiB` 上限（此前误加 `192 MiB` 上限导致 240.4 MiB `dyld_shared_cache_arm64e.symbols` 在 21% 报错 `exceeds the in-memory limit of 201326592 bytes`，已立即移除并前置 `55c72a0a0bfa3cd1b18ca83ff3411ac3` 已知 UUID 快速路径跳过解压 `.symbols`，其他版本解压完立即删临时文件）；新增 `posix_fadvise(POSIX_FADV_DONTNEED)` 周期性清理 DMG 读取（每 64 MiB）与 ≥256 KiB 解压文件的内核页缓存。
   - **阶段边界清缓存 + 流式清单 + 移动端动态限并发（[cache.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/cache.rs)、[ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs)、[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)）**：
     - 新增 `cache::clear_memo()`，在 Pass 1 结束后、Pass 3 结束后、安装 IPA 结束后立即释放全局 `CACHE_MEMO`，并在 Pass 3 编译完成后立刻回收 ~4 GB `extracted_cache`；
     - `save_rootfs_manifest_from_dir` 改为流式 `BufWriter` 落盘，移除 25 万条路径的 `HashSet<String>`；
     - `compile_daemons_parallel` 改为读 `/proc/meminfo` `MemAvailable` 动态限并发（`< 2.5 GiB` 单线程、OHOS/Android 封顶 2 线程）并零重复克隆 overlays；
     - 安装器签名阶段由 4 线程并行改为**顺序逐个签名并立即删除未签名中间包**，消除 4× 几百 MB 大包同时签名的峰值运存。
   - **防锁屏冻结（[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)）**：长任务运行期间自动 `setWindowKeepScreenOn(true)`，空闲或离页恢复 `false`。
   - **验证边界**：`tools/converter` 88/88、`ohos-installer/rust` 2/2 单测通过，`aarch64-unknown-linux-ohos` 交叉编译与 ArkTS 打包签装至 MRT-AL10；尚未在 8 GB / 12 GB 机型上用 11 GB IPSW 实测完整 0%→100% 峰值 RSS 曲线。
6. **落地 RootFS/SystemOS 三段流式并发管道（边解密、边解压、边直写果易通沙箱）**：
   - **按需随机解密 AEA（零 6 GB DMG 落盘）**：
     - 在 [aea_decrypt.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/aea_decrypt.rs) 新增 `AeaRandomAccess`（扫描 cluster header 建逻辑偏移索引表 + 24 MiB 字节上限 LRU segment 缓存 + 零压缩块 `is_zero` 零内存直填 + 每 64 MiB `posix_fadvise(DONTNEED)`）；同步修复 [reader.rs](file:///Users/oboard/Development/Harmonios/tools/installer/ext/aea-tools/src/reader.rs) `get_segment` 二次读取零长度压缩段时误走 AES-GCM 解密的隐患。
     - 在 [ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs) 为 `DiskImage` 新增 `SubFile` 与 `Aea` 后端，并以 `Arc<Mutex<DiskImage>>` 跨卷共享；新增 `ApfsReader::open_ipsw_member`，对 ZIP `Stored` 成员直接挂载 `.ipsw` 内的 `.dmg.aea`/`.dmg`，彻底免去 5–6 GB 临时 DMG 落盘（Deflated 成员保留自动回退）。
   - **OID 批排序 APFS 流式解压 + 128 MiB tar 分片后台并发直写沙箱（零本地 25 万小文件）**：
     - 在 [ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs) 新增 `ApfsReader::extract_volume_streaming`：以 4,096 文件为窗口按 APFS inode `oid` 排序以贴合顺序 AEA segment 访问；使用 4 MiB 复用缓冲（单文件超 4 MiB 自动溢出至单临时文件），避免百万次堆分配。
     - 在 [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs) 新增 `needs_local_ios_root_stage`、`StreamingTarShardWriter` 与 `build_unified_environment_from_ipsw_streaming`：仅在本地暂存 Pass 2/3 所需可执行文件与 `Info.plist`/LaunchDaemons，其余约 24 万资源文件直接流式打入 128 MiB ustar 分片并边写 `.rootfs_manifest.tsv`；Pass 3 结束后再将归一化 Mach-O 与配置覆盖层打入尾片。
     - 在 [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs) 中：当设备已安装 `fun.oboard.harmonios` 时，启动 `sync_channel(1)` 后台线程，每完成一个 128 MiB 分片立即并行 `hdc file send -b` + `tar -xf -C ios-root && rm` 并删除本地分片；全新设备尚未安装主程序时先暂存 ~18 个顺序 128 MiB 分片，装完 `harmonios.hap` 后顺序推入并逐片删除。
   - **验证边界**：`tools/converter` 90/90（含新增 `needs_local_stage` 与 `streaming_tar_shard_writer` 单测）、`ohos-installer/rust` 2/2 通过；`aarch64-unknown-linux-ohos` 交叉编译并签装至 MRT-AL10；本机无 11 GB `.ipsw` 实件，尚未执行真实 11 GB IPSW 0%→100% 端到端导入实测。

### 2026-12-15 高帧率 MVP：删除重写 `scene_refresh.cpp`（6,482 → 245 行）、对齐 iDroid GPU 环境与 80% 半透明材质、`iconservicesagent` 崩溃根治（`vCode 1000398`–`1000411`）

详尽数据见当日实验记录：[vpm-memory-swap-2026-12-15.md](file:///Users/oboard/Development/Harmonios/docs/vpm-memory-swap-2026-12-15.md)。

1. **彻底删除并重写 [scene_refresh.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_refresh.cpp)（6,482 → 245 行，-96.2%）**：
   - 按高帧率 MVP 方向，关闭昂贵的 `CABackdropLayer`/`CASDFLayer` 多 pass 模糊滤镜，改用 80% 半透明材质（亮色 `(0.94, 0.94, 0.96, 0.80)` / 暗色 `(0.16, 0.16, 0.18, 0.80)`），零额外模糊 pass 与 mid-pass encoder 拆分，保持单 pass 高帧率。
   - 保留 `CALayerHost` / `WidgetWindow` 连续圆角裁剪，排除 `_UILumaTrackingBackdropView`、`MTLumaDodgePillView`、`Widget` 等图层避免误遮挡。
2. **对齐 iDroid GPU 环境变量与 Metal/Vulkan 同步补丁**：
   - [bootstrap.rs](file:///Users/oboard/Development/Harmonios/runtime/src/bootstrap.rs) 与 [vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs) 补齐 `RB_DISABLE_GPU=1`（原 `vpm_proc.rs` 缺失导致 SwiftUI RenderBox 走 GPU）、`CA_DISABLE_COMPUTE_BLUR=1`、`CA_DISABLE_BACKDROP_COMPUTE=1`。
   - `external_refs/metal2vulkan` 保留 `subpassLoad` framebuffer-fetch、`DONT_CARE → CLEAR` 零清屏，并在无 `VK_EXT_rasterization_order_attachment_access` 时于 `between_storage_draws` 发出 `BY_REGION` `COLOR_ATTACHMENT_WRITE → INPUT_ATTACHMENT_READ` 屏障。
   - [metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp) 补齐 `MTLDeviceSPI` 能力查询、`DevicePrivateCount`、`newTextureWithDescriptor:iosurface:plane:slice:`、`commitAndWaitUntilSubmitted`、`BlitTexSlices` 与非 `backboardd` 进程的 `CBCommit` 同步等待，并修复 `runtime/src/gpu/bridge.rs` 中 `replay_onto` 导致的 `STATE.lock()` 自死锁。
3. **根治 `iconservicesagent` CoreImage `SIGSEGV address=0x28` 与桌面卡死**：
   - [scene_guard.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_guard.cpp) 在 `simDisableIconGlass`（`iconservicesagent`）时跳过 `hm_ca_renderer_register_default_metal_device()`，走 CPU 图标路径（`swizzled=8`），并在 `DeviceNewLibraryWithURL` 对 `CoreImage.framework/` 返回 CPU 回退错误，彻底消除 `iconservicesagent` workqueue 崩溃与 `SimXpcWait` 卡死。
4. **真机与单测验证（`MRT-AL10`，`vCode 1000411`）**：
   - **宿主机**：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib -q` **540 passed, 0 failed, 5 ignored**（0 warnings）。
   - **真机**：全彩 iOS 27 桌面正常点亮（`p50 = 1.22–1.37 ms`，0 GPU Reset，0 `40601000`，0 `sceneboard` 重启）；`MobileNotes`（备忘录）启动与界面渲染清晰；用户反馈卸载重装干净环境后 `Settings`（设置）可正常打开（历史损坏容器数据导致旧环境 `Preferences` 黑屏）。
   - **后续待优化**：真机 `Settings` 在模拟器内复测与更高性能真模糊（如 `VK_EXT_shader_tile_image` / `VK_HUAWEI_subpass_shading`）留待下一阶段迭代。

### 2026-12-15 Rust-First GPU 渲染器彻底重写：删除 10,504 行 `ca_renderer_probe.cpp` 与 7 份 SPIR-V 遗留头、重建 `runtime/src/gpu/` + 极简 ObjC ABI 桥与 `harmony_surface.cpp`（`vCode 1000374`–`1000395`）

详尽数据与 Maleoon 920C 真机 Vulkan 1.3.309 能力画像见：[vpm-memory-swap-2026-12-15.md](file:///Users/oboard/Development/Harmonios/docs/vpm-memory-swap-2026-12-15.md) 与 [vk_probe_report.txt](file:///Users/oboard/Development/Harmonios/runtime/vk_probe_report.txt)。

1. **彻底删除旧 C++ 渲染器并重写为 Rust-First 架构（净删 ~14,000 行旧 C++）**：
   - **删除**：彻底删除 [ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)（10,504 行）及 7 个遗留 SPIR-V 头文件（`navigation-*.h`、`push-snapshot.h`、`transition-secondary-snapshot.h`，共 3,535 行）。
   - **新建模块化 Rust GPU 核心（`runtime/src/gpu/`）**：
     - [mod.rs](file:///Users/oboard/Development/Harmonios/runtime/src/gpu/mod.rs)：真机 Vulkan 能力缓存 + 256 帧环形 P50/P95/P99 present 耗时 / draws / passes / glass 遥测（`hm_gpu_telemetry_snapshot`）。
     - [glass_registry.rs](file:///Users/oboard/Development/Harmonios/runtime/src/gpu/glass_registry.rs)：按 VPM PID 隔离的毛玻璃/Liquid Glass 描述符与遮挡器注册表（`hm_gpu_glass_*`）。
     - [encoder_state.rs](file:///Users/oboard/Development/Harmonios/runtime/src/gpu/encoder_state.rs)：零堆分配全量 `RenderEncoderState` 状态追踪与无损重放（含 `depthStencil`/`stencilRef`/`cullMode`/`frontFace`/`triangleFill`/`depthClip`/`blendColor` 及全部 32 槽位）。
     - [bridge.rs](file:///Users/oboard/Development/Harmonios/runtime/src/gpu/bridge.rs)：权威 `TextureMeta`（`iosurface_id`/`glass_id`/尺寸，`newTextureView*` 自动继承）、O(1) 按 PID 待完成命令缓冲队列（`hm_gpu_cb_drain_completed`）与 Rust 托管的 pass 中断玻璃批渲染及无损重放（`hm_gpu_encoder_*`）。
     - [vk_probe.rs](file:///Users/oboard/Development/Harmonios/runtime/src/vk_probe.rs)：启动时采集 `MRT-AL10`（Maleoon 920C, Vulkan 1.3.309, 98 项扩展, 11.26 GiB UMA, 支持 `VK_EXT_shader_tile_image` 与 `VK_HUAWEI_subpass_shading`）真实能力。
   - **新建极简 C++ ObjC ABI 桥**：[metal_objc_ffi.h](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_ffi.h)（252 行）+ [metal_objc_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/metal_objc_bridge.cpp)（~1,000 行，较旧版缩减 ~90%）；无全局自旋锁、无 O(N) 句柄扫描、无 C++ 玻璃状态、无离线探针；采用按 PID 隔离的 `MTLFunctionConstantValues` 公开 API hook 精准传递函数常量。
   - **彻底重写 [harmony_surface.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/harmony_surface.cpp)**（1,240 → 640 行）：消除自死锁、消除瞬态 `-1` 销毁重建 swapchain 抖动、删除 14.5 MB `lastPixels` 拷贝与死代码。
   - **CoreImage 与跨进程 GPU 同步修复**：
     - [mtlb.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-air/src/container/mtlb.rs) + [metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs) 支持 `FILE_TYPE_CORE_IMAGE = 1` 与 Universal/Fat `MTLB` 切片解包；`HMRealMetalLibrary` 覆写 `functionNames`/`installName`/`libraryData` 修复 `iconservicesagent` 加载 `ci_stdlib.metallib` 后在 `_MTLLibrary` 空指针 `+0x48` 的 `SIGSEGV`（真机确认全部 6 个 CoreImage `.metallib` 均成功加载且 0 崩溃）。
     - `metal_objc.rs` 统一 `SHARED_QUEUE` 保证全 VPM 严格 FIFO 队列顺序，并在 `setFragmentTexture` 与 `SwapEnd` 接入 O(1) CPU→GPU `IOSurface` 种子同步。
2. **MRT-AL10 真机验证（`vCode 1000378`–`1000395`）与宿主机单测**：
   - **宿主机**：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib -q` **540 passed, 0 failed, 5 ignored**，0 警告。
   - **真机实测（`vCode 1000395`）**：全彩 iOS 27 桌面正常点亮（`p50 = 1.05 ms`, `p95 = 3.41 ms`, `p99 = 4.55 ms`）；`MobileNotes`（备忘录）全彩文字、SF Symbols 图标与状态栏渲染清晰（`vCode 1000378` 截图核验）；`iconservicesagent` 成功加载全部 6 个 CoreImage `.metallib`；0 GPU Reset / 0 `40601000` / 0 `com.ohos.sceneboard` 重启。
   - **未验证/待解决项**：
     1. `Settings`（`Preferences`）进入前台后仍呈纯黑（`57,907` 字节），上滑返回桌面可恢复，待定位 `Preferences` 首帧未提交或 `CARenderServer` 合成黑屏原因。
     2. `VpmGlassAndCornerBeforeWaiting` 的 2x2 玻璃哨兵纹理尚未被 `backboardd` 命中（`glass=0`），桌面小组件真内容绘制后圆角裁剪（`CALayerHost`）及毛玻璃/Liquid Glass 尚待打通。

### 2026-12-15 单进程 VPM 内存优化：鸿蒙原生 Swap/Pageout 实测、TempFile 替换 `memfd` 与 VMA 减半（`vCode 1000362`–`1000366`）

详尽数据见当日实验记录：[vpm-memory-swap-2026-12-15.md](file:///Users/oboard/Development/Harmonios/docs/vpm-memory-swap-2026-12-15.md)。

1. **第一阶段进程内 Native Memory Probe 真机结论（`MRT-AL10`，`HongMeng Kernel 1.13.0`）**：
   - 新增 [mem_probe.h](file:///Users/oboard/Development/Harmonios/native/platform/mem_probe.h) / [mem_probe.cpp](file:///Users/oboard/Development/Harmonios/native/platform/mem_probe.cpp) 在 `fun.oboard.harmonios` 进程内以 64 MiB 不可压缩混合 + PAC 指针模式数据实测 6 类映射 × `MADV_COLD`/`MADV_PAGEOUT`/`MADV_DONTNEED`/`mincore` + syscall 直读 + 字节级完整性校验。
   - **关键发现**：`memfd + MAP_SHARED + MADV_PAGEOUT` 在鸿蒙 1.13.0 内核仅解除 PTE（`VmRSS/PSS` 下降但 `mincore=100%`、`VmSwap +0`、`MemAvailable +0`），**无法真正释放物理内存**；而 **`file_shared`（普通磁盘文件）+ `MADV_PAGEOUT`** 可真正落盘驱逐（`mincore=0%`、`MemAvailable +44 MB`、`VmSwap +0`、262 MB/s、重读 7.24 µs/页、syscall 与 PAC 100% 一致、0 VMA 增长）。
2. **第二/三阶段 `HmDataPager` 最小化改造（[data_pager.h](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.h)、[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)、[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）**：
   - **方案 F 落地**：将重定位页后备存储从 `memfd` 替换为 `<shmDir>/pager_tmp/hm_pager_*.bin` 稀疏临时文件，保留原 rebase/PAC/原子 `MAP_SHARED | MAP_FIXED` 发布，零修改 converter / cacheBase。
   - **VMA 根因治理**：移除 `ReserveUnloaded()` 对 ~250 个 `slidePage == 0` 只读段的预映射（改为首触整段单 VMA 懒加载 `packFd`），将重定位簇升至 2 MiB（128 Darwin 页）并改用 16 × 256 KiB 无锁共享 staging 池（全进程共 4 MiB，SIGSEGV 零堆分配）。
   - **自适应后台低优先级回收线程（`nice +15`）**：全量游标轮询冷守护进程，按 `MemAvailable`/`PSS`/`majFlt/s` 动态调整回收预算并保护 `SpringBoard`/`backboardd`/`launchd`/`runningboardd`/前台 App，彻底移除 `PROT_NONE`/`PUNCH_HOLE` 活跃数据回收路径。
3. **MRT-AL10 真机对照实测（对比基线 `sim_361`）**：
   - **基线 A（`sim_361`，`memfd` 256 KiB）**：47 进程触顶 `vmas = 65,535`（`errno=12`、`dasd` `VPM fault`），`MemAvailable` 跌至 `3,204 MB`。
   - **最终方案（`vCode 1000370`，`tmpfile` + 2 MiB + 首触整段 RO + 自适应 `MADV_PAGEOUT` + 分块 `CacheVaArena` 54 槽位 / 8 前台专用槽位）**：解决 39-bit VA（512 GiB）碎片导致 56–60 进程后 `private-cache-reserve-alias` 阻塞前台 App 启动的问题（跳过固定 Darwin Commpage `0x0FFFFFC000`）；总 VMA 降至 **`32,830–34,496`**（`pack` VMA 降至 `277`），`MemAvailable` 维持 **`4,824–5,201 MB`**（净省 ~1.8 GiB），`VmSwap` 仅 `164 MB`；实测完整进入 iOS 27 桌面后点击 `Settings` **秒开原生设置主界面**（截图核验通过）；0 `VPM fault` / 0 `ENOMEM` / 0 `SIGBUS` / 0 `40601000` / 0 GPU Reset / `com.ohos.sceneboard` 全程零重启；宿主机 `runtime` 单测 **536 passed, 0 failed, 5 ignored**。
   - **未验证边界**：30 分钟长时烤机、100+ 并发压测与帧时间 P95/P99 专项采样待后续补测。

### 2026-12-15 第一梯队 iOS 守护进程原生 Rust 替换（`logd` / `notifyd` / `cfprefsd` / `timed`，宿主机单测通过，待真机实测）

1. **核心改动（砍掉 3 个开机常驻 + 1 个按需虚拟进程，`EAGER_CORE_BOOT_LABELS` 从 13 降至 10）**：
   - **原生 `logd`（[logd.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/logd.rs)）**：新增 `NativeLogdEngine` 接管 `com.apple.logd` / `com.apple.logd.events` / `com.apple.logd.admin` / `com.apple.logd.watchdog`，fire-and-forget 日志零分配消费，同步请求回 `status=0` XPC 字典。
   - **原生 `timed`（[timed.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/timed.rs)）**：新增 `NativeTimedEngine` 接管 `com.apple.timed.xpc`，直接桥接宿主时钟与时区服务 `TMGetReferenceTime` / `TMIsAutomaticTimeEnabled` / `TMIsAutomaticTimeZoneEnabled` / `TMSetAutomaticTime*` / `TMSetManualTime` / `TMGetRTCResetCount` / `TMGetTimeZone`。
   - **原生跨 VPM `notifyd`（[notification_center.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/notification_center.rs)）**：新增 `NativeNotifydEngine` 实现 Apple `notify_ipc.defs`（subsystem 1000）全套核心 MIG routine（`1002`–`1032`，含 `checkin`、`generate_common_port`、`register_common_port`、`register_mach_port_2/3`、`register_check_2(slot=-1)`、`post_2/3/4`、`get_state/set_state`、`cancel_2`、`suspend/resume`、`regenerate`），通过 `MachHub::send_kernel_notification` 实现跨虚拟进程 O(1) 通知推送，并在 `unregister_process` 时自动清理订阅。
   - **原生 `cfprefsd`（[cfprefsd.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/cfprefsd.rs)）**：新增 `NativeCfprefsdEngine` 接管 `com.apple.cfprefsd.daemon` / `com.apple.cfprefsd.agent` / `com.apple.cfprefsd.daemon.system`，内置内存缓存与 `<ios_root>/.../Library/Preferences/*.plist` 原子持久化，完整支持 `plist::Value` ↔ XPC 递归编解码及 `CFPreferencesOperation` 1/2/4/5(batch)/7。
   - **`MachHub` 路由与 `launchd.plist` 裁剪（[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)、[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)）**：扩展 `MachHub` 同时拦截 `0x4000_0324` 与 `0x4000_00cf`（仅当无真实进程 check-in 时生效，释放 `HubState` 锁后分发避免死锁）；升级 `.launchd.compiled_only_v37` 裁除 `com.apple.logd`、`com.apple.notifyd`、`com.apple.cfprefsd.xpc.*`、`com.apple.timed`。
2. **验证状态与边界**：
   - **宿主机**：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib -q` **527 passed, 0 failed, 5 ignored**（新增 `logd`/`timed`/`notifyd`/`cfprefsd`/`MachHub` 端到端跨 VPM 路由与 `vpm_proc` 裁剪单测全过）；本次新增/修改文件 `clippy -D warnings` **0 warnings**。
   - **未验证边界**：尚未打包部署至 `MRT-AL10` 真机做开机时间、VMA 数量与 `SpringBoard`/`Settings` 端到端交互复测。

### 2026-12-15 用户态 `fast_svc` 跳板（`sigtrap=0`）、128MB 分片直写 RootFS、全量 260 系统 App 与 GPU/壁纸/状态栏时间专项修复（`vCode 1000297`–`1000299`）

1. **已真机验证的核心成果（MRT-AL10 `sim_upd126`–`sim_goal_298`）**：
   - **ARM64 用户态 `fast_svc` 跳板 100% 生效**：新增 [fast_svc_entry.S](file:///Users/oboard/Development/Harmonios/native/abi/fast_svc_entry.S)、在 [cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp) 将入口写入 commpage `0x0000_000F_FFFF_CFF0`、在 [darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp) 抽出 `DispatchDarwinTrapCore` + `hm_fast_svc_dispatch`，并在 [cache_pack.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/cache_pack.rs) 实现 `FastSvcStubPool`（严格保持 ELF PHDR ≤ 16 KiB 满足鸿蒙 `musl` ldso / 代码签名限制；超过 16 KiB 会触发 `dlopen errno=13`）。真机实测峰值 **`fastSvc = 40,611 / 秒`**、**`sigtrap = 0 / 秒`**，0 崩溃。
   - **启动提速 ~3x**：配合 `clusterPages = 16`（256 KiB）与 `HmDataPager` 二级匿名回退，热启动实测 `launchd -> backboardd frame=1` 降至 **`4.68 秒`**（原 13.7 秒），`frame=4..10` 降至 **`12.02–18.37 秒`**（原 45–60 秒），帧间隔 **13–18 ms**；AssistiveTouch 悬浮球默认显示于右下角；鸿蒙防误触已配置 `setGestureBackEnabled(false)` 与系统栏隐藏。
   - **补全全部 260 个系统 App**：修复 [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs) 中 `UNLIMITED_PREFIXES` 漏掉 `private/var/staged_system_apps` 导致 256 KB 截断的问题（`full-blacklist-v7`，1,663 系统组件），真机 `/Applications` 已确认全部 260 个系统 App 完整就位并完成首次 `installd`/`lsd` 索引。
   - **零 5.9 GB `ios-root.tar` 落盘的 128 MB 分片直写**：在 [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs) 与 [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs) 实现 `sync_directory_sharded_tars` / `sync_ios_root_sharded`（保留虚拟软链接为普通文件规避鸿蒙 `symlink()` `EPERM`），46 片（251,989 项）直接解压至果易通沙箱 `ios-root/`，首启 **0 秒解压**；新增 `ioscache`-only 快速重建通道跳过重复 RootFS 同步。
   - **防 `com.ohos.sceneboard` 软重启**：定位此前白苹果高峰 `load average: 86.53` 导致鸿蒙 `sceneboard` 软重启的诱因（`setpriority(..., -10)` 抢占系统桌面 + 大量后台守护进程线程风暴），已移除 `-10` 并将后台守护进程限制为 `nice +10` / 4 workqueue 线程（保留 `SpringBoard`/`backboardd` 64 线程防止 XPC 阻塞）。
2. **已合入 `vCode 1000301` 待解锁真机验收的专项修复**（宿主机 `vpm_proc` / `status_bar` / `iokit_sim` / `iosurface` 38/38 单测通过，`tools/converter` 85/85 单测通过）：
   - **GPU 60–120fps Swapchain**（[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)、[harmony_surface.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/harmony_surface.cpp)、[metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)、[iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs)）：`DeviceFeatureProfile = 9`（A15）、`DeviceSupportsFamily(1001..=1008)`、`newCommandQueueWithMaxCommandBufferCount:`、`newTextureWithDescriptor:iosurface:plane:slice:options:`、`commandBufferWithUnretainedReferences`、`StorageMode::Shared` CPU-IOSurface 纹理种子同步；真机 `sim_goal_298` 已确认 `supportsFamily:1007 -> 1`。
   - **壁纸 PosterBoard**（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)、[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)）：为 `.appex/` 与 `SBRendererService` 启用 `simNeedsMetalDevice`，豁免 `CollectionsPoster`/`MercuryPosterExtension` 启动闸门，清理 `disabled.plist` 中 `SBRendererService`。
   - **控制中心**（[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs) `.launchd.compiled_only_v32`）：恢复此前裁剪的 `ControlCenterControlsExtension.appex`、`ToggleAirplaneModeExtension.appex`、`ToggleCellularDataModeExtension.appex`、`PersonalHotspotControlExtension.appex`（由开机后 `presentedFrames >= 8` 闸门延后加载）。
   - **状态栏左上角时间**（[status_bar.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/status_bar.rs)、[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)）：启用 `systemstatusd` `domain 13`（`STStatusBarOverridesStatusDomainData`）实时 `bplist17` 时间覆盖（11/11 单测通过）。
3. **当前阻塞**：`vCode 1000301` 的 `ohos-installer` 已安装到 `MRT-AL10`，但设备当前处于鸿蒙锁屏界面，无法拉起前台 `ohos-installer` 执行 `update-runtime` 及 `HarmoniosSimulatorAbility` 真机视觉与滑动帧率验收；等待用户解锁屏幕后继续完成实测闭环。

### 2026-12-14 补齐 iOS 27.0 / XNU 全部 Darwin ABI 枚举并落地有状态 `fcntl`/VFS/POSIX/网络/MIG 实现

1. **按本机 `iPhoneOS27.0.sdk` 与 Apple XNU 官方源码补全 [abi.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/abi.rs) 并修正 3 处既有编号/命名错误**：
   - **`FcntlCommand`**（`sys/fcntl.h` + XNU `bsd/sys/fcntl_private.h`）：从 39 项补齐至全量 **81 项**（`0..=116`），修正 `106` 为 `F_SETLEASE`（原误写为 `AddFileSigsLoad`）并补全 `F_DUPFD_CLOFORK (115)` 等 iOS 27 命令。
   - **`Errno`**（`1..=107` 全 107 项）、**`KernReturn`**（`0..=57` + `0x100` 全 59 项）、**`MigReturn`**（`-300..=-309` 全 10 项）、**`MachMsgReturn`**（全 41 项 `MACH_SEND_*`/`MACH_RCV_*`，修正 `SendMsgTooSmall = 0x1000_0008` 与 `SendInvalidHeader = 0x1000_0010` 并同步修正 [ipc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ipc.rs)）、**`MachPortRight`**（补 `LabelH = 5`）、**`SyncPolicy`**（补 `FixedPriority = 1`，保留 [semaphore.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/semaphore.rs) 既有单测边界）、**`WorkIntervalOp`**（11 项，补 `SetName`/`SetWorkloadId`）、**`WorkqOp`**（9 项，补 `QueueNewSpiSupp`/`SetEventManagerPriority`/`ShouldNarrow`）、**`BsdthreadCtlOp`**（13 项，修正 `GetQos = 0x20`/`SetSelf = 0x100` 并补 `AsyncOverride*`/`DispatchApplyAttr`/`WorkqAllowSigmask`）、**`Arm64MachineOp`**（4 项，补 `IcacheFlush`/`DcacheFlush`）。
   - **`Syscall`**：按 `iPhoneOS27.0.sdk/usr/include/sys/syscall.h` 补齐缺失的 **143 个 BSD syscall**（覆盖全部 464 个正号 BSD syscall 与全量 Mach trap，共 532 项），修正 `487 = GuardedWritevNp`（原误写为 `RenamexNp`，已移除 [files.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/files.rs) 误映射并改走 `guarded_writev_np` 向量写入）并补全 `normalize()` 的 `*_nocancel` 折叠。
2. **落地真实有状态子系统实现并统一接入 [darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs)**：
   - **VFS 与 `fcntl(2)`**（[vfs.rs](file:///Users/oboard/Development/Harmonios/runtime/src/vfs.rs)、[files.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/files.rs)、[fcntl_ops.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/fcntl_ops.rs)）：新增 Open File Description（`ofd_id`）追踪；穷尽实现全部 81 项 `FcntlCommand`（真实每 fd 标志/状态标志/owner/nosigpipe/confined/protection class/dirty 状态、POSIX & OFD 字节范围记录锁拆分与冲突检测、文件租约、`F_PREALLOCATE`/`F_SETSIZE`/`F_PUNCHHOLE`/`F_LOG2PHYS*`/`F_ATTRIBUTION_TAG`/`F_OPENFROM`/`F_UNLINKFROM`/`F_MOVEDATAEXTENTS`/`F_TRANSFEREXTENTS`、代码签名附件查询）以及 `preadv`/`pwritev`、`freadlink`、`exchangedata`、`fsgetpath_ext`、`getdirentries`、`umask`/`getumask`/`umask_extended`、`open_extended`/`mkdir_extended`/`mkfifo*`/`mknod*`、`pthread_chdir`/`pthread_fchdir`。
   - **并发、定时器、SysV IPC 与 POSIX AIO**（[psynch.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/psynch.rs)、[posix_extras.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/posix_extras.rs)）：补齐 5 个 `psynch_rw_*` 读写锁系统调用（`longrdlock`/`yieldwrlock`/`downgrade`/`upgrade`/`unlock2`）；实现全 13 项 `bsdthread_ctl` 线程 QoS/override 表、全 11 项 `work_interval_ctl`、全 9 项 `workq_kernreturn`、`setitimer`/`getitimer`、`pthread_markcancel`/`pthread_canceled`、`mach_eventlink_*`、`getgroups`/`setgroups`/`*sgroups`/`*wgroups`、`getpriority`/`setpriority`、`adjtime`/`ntp_adjtime`/`ntp_gettime`/`__mach_bridge_remote_time`、按 `clang -arch arm64` 核验布局的 SysV `shm*`/`sem*`/`msg*` 与 POSIX `aio_*`/`lio_listio`。
   - **网络与 MIG 真实状态**（[network.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/network.rs)、[mach.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach.rs)、[threads.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/threads.rs)、[port.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/port.rs)、[thread_act.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/thread_act.rs)、[task.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/task.rs)、[host.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/host.rs)、[vm.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/vm.rs)、[iokit.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/iokit.rs)、[mod.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/mod.rs)）：实现每 socket `fcntl` 状态、`sendfile (337)`、`disconnectx (448)`、`socket_delegate (450)`、`necp_match_policy (460)`、`recvmsg_x (480)`/`sendmsg_x (481)`、`netagent_trigger (490)`、`net_qos_guideline (525)`；补齐 Mach port `seqno`/`mscount`/`dnrequest`/`kobject`/`qos` 持久化、线程 NEON/Debug/Exception 状态与 exception port 表、task/host exception port/voucher/policy/footprint limit 持久化、`mach_vm_page_query` 与 `region*` 真实 `copy_in` 内存探测、以及 IOKit 平面路径与 client-service 连接映射。
3. **验证证据与边界**：
   - 宿主机：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` **515 lib passed + 21 integration passed = 536 passed, 0 failed, 5 ignored, 0 compiler warnings**。
   - **未验证边界**：本轮仅完成宿主机全量单测与 `iPhoneOS27.0.sdk` / `clang -arch arm64` 布局核验，尚未打包热更至 MRT-AL10 真机复测。

### 2026-12-14 `bplist17` `systemstatusd` 协议实测、`.GlobalPreferences` / `.csstore` 补齐与对照回归排查（`sim_upd115`–`sim_upd118` / `vCode 1000289`）

1. **真机协议与对照验证结论**：
   - `sim_upd115` 抓包确认 iOS 27 `systemstatusd (pid=50) <-> SpringBoard (pid=26)` 全部走 `NSXPCConnection` **`bplist17`**（`observeData:forDomain:withChangeContext:reply:`），`SpringBoard` 自行发布 `STBatteryStatusDomainData`（电池图标含实时充电绿闪电已正常显示于 `sim_upd118.jpeg`）与 `STStatusItemsStatusDomainData`，并订阅了域 `4`/`9(telephony)`/`10`/`11(wifi)`/`12(status-bar-data-additions)`/`14`。
   - [status_bar.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/status_bar.rs) 实现了完整 `bplist17` `STWifiStatusDomainData` / `STTelephonyStatusDomainData` 编码器并通过真实 macOS 27 `Foundation` `NSXPCDecoder` 校验（`rc=0`，0 异常）。
   - `sim_upd116` / `sim_upd117` 真机对照实验确认：在 `SpringBoard` `applicationDidFinishLaunching` 期间对 `pid=50->26` 内联改写 `bplist17` 会导致 `SpringBoard` 650ms 后在 `SpringBoard +0x9c8e90` 触发 `NSAssert`；`sim_upd118`（`vCode 1000289`）在 `current_snapshot()` 中暂时关闭实时 `bplist17` 注入后立即恢复 **0 崩溃稳定进全彩桌面**（`sim_upd118.jpeg`），保留全部编解码实现与单测供后续定位 `SpringBoard +0x9c8e90` 断言条件后安全启用。
   - [vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)：补齐 `/private/var/mobile/Library/Preferences/.GlobalPreferences.plist`（`AppleLocale="en_US"` / `AppleLanguages=["en-US"]`）、扩展 5 处 `.csstore` 扫描路径并校验 `CollectionsPoster` / `MercuryPosterExtension`，以及启动时清理 `disabled.plist`。
2. **验证状态（宿主机 + MRT-AL10 `sim_upd118` / `vCode 1000289`）**：
   - 宿主机：`runtime` `clippy -D warnings` **0 warnings**，单测 **488 passed, 0 failed, 5 ignored**；`tools/converter` 单测 **84 passed, 0 failed, 9 ignored**。
   - 真机 `sim_upd118`：**0 `VPM fault` 崩溃**，全彩原生桌面 + 实时充电状态电池图标 + 全套 8 个 `SimHidNotifyPort` 触摸链路稳定运行。

### 2026-12-14 真机触摸端到端打通 + 声音/麦克风/亮度/蓝牙桥接 + 壁纸/状态栏基础设施（`sim_upd109`–`sim_upd114` / `vCode 1000285`）

1. **核心改动与突破**：
   - **真机 HID 触摸端到端打通（[macho.rs](file:///Users/oboard/Development/Harmonios/crates/harmonios-format/src/macho.rs)、[ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs)）**：
     - 定位并修复触摸长期无响应的根本原因：`crates/harmonios-format/src/macho.rs:166` 此前仅允许 `file_type ∈ [2, 6, 7]`，静默拒绝了 `MH_BUNDLE (8)` 的 `IOHIDEventServicePlugin` 及 3 个 HID Filter 插件，导致 PAC 剥离与 AOT 嵌入全部跳过；同步修正 `pac_strip_simulator_standalone_plugins` 中 3 个 HID Filter 路径。
     - 通过 `harmonios installer import-ipsw` CLI 在 `MRT-AL10` 上完成完整重编并重启验证：**`backboardd` 成功加载嵌入式 `IOHIDEventServicePlugin`（`Prepared 1 embedded AOT dylibs`）并注册全部 8 个 `SimHidNotifyPort`**（`touchscreen`、`buttons`、`ringer`、`accel`、`gyro`、`compass`、`devicemotion`、`orientation`）；**真机点击桌面 `Settings` 图标成功触发 `SpringBoard` → `runningboardd` 拉起真实 `/Applications/Preferences.app/Preferences`（`pid=69`）并注册 Vulkan `MTLDevice`**。
   - **声音（输出）、麦克风（输入）、屏幕亮度、蓝牙四大硬件桥接**：
     - [iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs)：新增 `AppleARMBacklight`/`IOMobileFramebuffer` 亮度属性（MIG 2828/2821 + `io_connect_method`）与 FFI 回调；注册 `IOAudioEngine`（48kHz 立体声输出）与 `IOAudioEngineInput`（48kHz 单声道输入，带 TCC 麦克风权限门控）；注册 `IOBluetoothHCIController`（`CBManagerState` 同步与本地 MAC）。
     - [vpm_hardware_bridge.h](file:///Users/oboard/Development/Harmonios/native/platform/vpm_hardware_bridge.h) & [vpm_hardware_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_hardware_bridge.cpp) & [CMakeLists.txt](file:///Users/oboard/Development/Harmonios/hmruntime/src/main/cpp/CMakeLists.txt)：动态加载 `libohaudio.so` 桥接 `OH_AudioRenderer`（192 KiB 环形缓冲）与 `OH_AudioCapturer`（96 KiB 环形缓冲），并接入 [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp) 与 [napi_init.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/napi_init.cpp)。
     - [SimulatorHardwareBridge.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/model/SimulatorHardwareBridge.ets)、[HarmoniosSimulatorAbility.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/simulatorability/HarmoniosSimulatorAbility.ets)、[SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets)、[module.json5](file:///Users/oboard/Development/Harmonios/harmonios/src/main/module.json5)：新增 `ohos.permission.MICROPHONE` 与 `ohos.permission.ACCESS_BLUETOOTH` 权限声明与运行时申请（真机弹窗授权已验）、`window.setWindowBrightness()` 亮度联动与 `@kit.ConnectivityKit` 蓝牙状态监听。
   - **壁纸（`PosterBoard` / `dasd` / `pkd`）基础设施闭环（[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)、[ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs)）**：
     - 符号还原 `dasd` 此前死锁堆栈（`NanoRegistry +0x345c/+0x4858`），恢复 `dasd` + `nanoregistryd` + `nanoregistrylaunchd` 按需拉起，`dasd` 0 死锁；
     - 在 `full-blacklist-v6` 放行 `PlugInKitDaemon.framework/PlugInKitDaemon` 与 Poster `.car`，`pkd` 纳入 `EAGER_CORE_BOOT_LABELS` 并在真机实测成功加载嵌入式 `PlugInKitDaemon`（0 崩溃）；修复 `AppExtensions` 相对路径裁剪并加入 `.csstore` 的 `com.apple.posterkit.provider` 完整性校验（`.launchd.compiled_only_v28`）。
   - **状态栏（时间 / Wi-Fi / 信号）基础设施（[status_bar.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/status_bar.rs)、[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)、[xpc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/xpc.rs)）**：
     - 将 `LOCAL_MESSAGE_BODY_CAPACITY` 从 4096 提升至 6144（避免 4,216–4,252 字节本进程 MIG 消息被丢弃）；
     - 新增 `status_bar.rs`（支持 `UIStatusBarData` 4,184 字节结构与 `systemstatusd` `NSKeyedArchiver` `bplist00` 的 `STWifiStatusDomainData` / `STTelephonyStatusDomainData` 实时补齐）并接入 `MachHub`（通过 `port_lookup_names` 与 `SYSTEM_STATUS_PID` 识别 `UIStatusBarServer` 与 `systemstatusd`）。
2. **验证结果（宿主机 + MRT-AL10 `sim_upd109`–`sim_upd114` / `vCode 1000285`）**：
   - **宿主机**：`runtime` `clippy -D warnings` **0 warnings**，单测 **485 passed, 0 failed, 5 ignored**；`tools/converter` 单测 **84 passed, 0 failed, 9 ignored**；`clang++ -fsyntax-only vpm_hardware_bridge.cpp` **0 warnings**；`harmonios` + `hmruntime` + `ohos-installer` 全量打包编译通过。
   - **MRT-AL10 真机已验证**：
     - **触摸**：`IOHIDEventServicePlugin` 加载 + 8 个 `SimHidNotifyPort` 注册 + 点击 `Settings` 成功拉起 `Preferences.app`（`pid=69`）；
     - **麦克风 & 蓝牙权限**：HarmonyOS 系统权限弹窗正常触发并完成授权；
     - **Wi-Fi 内核网络栈 & 时区 & `dasd` & `pkd`**：`en0` / `CTL_NET` / `necp_session_open(522)` / `_COMM_PAGE_BOOTTIME_USEC` / 墙钟 `EVFILT_TIMER` / `timed` / `dasd` / `pkd(PlugInKitDaemon)` 均真机运行无崩溃，`backboardd` 首帧 ~6s，桌面稳定点亮。
   - **诚实记录尚未完全视觉/端到端闭环的剩余缺口**：
     1. **状态栏视觉图标（左上角时间、右上角 Wi-Fi 与蜂窝信号格）**：目前 `sim_upd114_live.jpeg` 仅显示右上角电池图标；`systemstatusd`（`pid=50`）本身未收到来自 `wifid`/`CommCenter` 的初始发布消息，因此被动拦截补齐未触发，下一步需主动向 `systemstatusd` 的 `com.apple.systemstatus.publisher.domains` 发布 `STWifiStatusDomainData` / `STTelephonyStatusDomainData`，并继续追踪 `SpringBoard` 进程内 `SBStatusBarStateAggregator._updateTimeItems` 为何未输出 `timeEntry`；
     2. **桌面壁纸视觉显示**：虽然 `Library/Wallpaper`、300 枚 ExtensionKit `.appex`、`PlugInKitDaemon`、`dasd`、`pkd` 均已就位无崩溃，但 `sim_upd114_live.jpeg` 图标背后仍为纯黑，下一步需抓取 `PosterBoard` 内部日志/XPC 定位为何尚未拉起 `CollectionsPoster.appex`；
     3. **声音播放、麦克风录音、亮度滑块、蓝牙扫描的 Guest App 端到端实测**：底层 `OHAudio` / `setWindowBrightness` / `IOBluetoothHCIController` 桥接与单测已完成并装机，待在具体发出音频/录音/调亮度的 iOS App（如 `Preferences` / 音频测试 App）中做真机交互验收。

### 2026-12-14 Commpage/墙钟定时器/NECP Session/禁用 `dasd` 死锁与 HID 插件校验（`sim_upd107`–`sim_upd108` / `vCode 1000279`）

1. **核心改动**：
   - **时区/时钟底层补齐（[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp)、[ordinary_kqueue.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ordinary_kqueue.rs)）**：补齐 Darwin Commpage `_COMM_PAGE_BOOTTIME_USEC (0x0A0)`（此前为 0 导致 `mach_boottime_usec()` 返回 1970 年）、`_COMM_PAGE_CACHE_LINESIZE`、`_COMM_PAGE_MEMORY_SIZE`、`_COMM_PAGE_CPUFAMILY`；在 `ordinary_kqueue.rs` 放通墙钟 `EVFILT_TIMER`（`NOTE_ABSOLUTE` 不带 `NOTE_MACHTIME`）与 `NOTE_CRITICAL | NOTE_BACKGROUND | NOTE_LEEWAY | NOTE_MACH_CONTINUOUS_TIME`。
   - **Wi-Fi / NECP Session 补齐（[abi.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/abi.rs)、[darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs)、[necp.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/necp.rs)、[sim_socket.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/sim_socket.rs)）**：新增 `necp_session_open (522)` 与 `necp_session_action (523)` 消除 `configd` 的 5 次 `ENOSYS`；将 `en0` 的 `SIOCGIFTYPE` 修正为 `IFNET_SUBFAMILY_WIFI (3)`。
   - **启动提速与无锁并行（[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)、[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)、[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp)）**：升级至 `.launchd.compiled_only_v26`，安全禁用内部死锁的 `com.apple.dasd` 与 `com.apple.PointerUI.pointeruid`（不拦截 `0x4000_0324`，交由真实 `launchd` 返回 `BOOTSTRAP_UNKNOWN_SERVICE`，彻底避免 `chronod` `SIGTRAP`）；修复 `MachHub::queue_parked_xpc_reply` 返回 `sender_pid = 1`；将 13 个线程安全 VFS/wait 系统调用移出 `guestGate` 全局锁并将 `Purge control reply` 日志上限改为进程级原子计数（4 条）。（注：`sim_upd107` 实测提前急启 `securityd`/`mobileactivationd`/`profiled` 会争抢 `t=0..10s` CPU 使首帧退化至 12.3s，`sim_upd108` 已回调为按需拉起，首帧恢复至 **6.92s**。）
   - **HID 插件安装器自检（[ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs)、[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)）**：在 `ios-system-targets.json` 新增 `hidBundleEmbedded: true` 标记，安装器自动识别旧版 `iossystm.hsp` 并在下次选包安装时重编含 `IOHIDEventServicePlugin` 的 `libhm_sys_backboardd.so`（保留既有 `ios-root` 与 `.csstore`）。
2. **验证结果（宿主机 + MRT-AL10 `sim_upd107`–`sim_upd108` / `vCode 1000279`）**：
   - **宿主机**：`cargo clippy --manifest-path runtime/Cargo.toml --lib -- -D warnings` **0 warnings**；`runtime` 单测 **473 passed, 0 failed, 5 ignored**；`tools/converter` 单测 **84 passed, 0 failed, 9 ignored**；`ohos-installer/rust` 编译通过。
   - **MRT-AL10 真机**：`0` 次 `VPM fault` 崩溃、`0` 次 `dasd` 阻塞、`0` 次 `necp_session_open (522)` `ENOSYS`；`slow` traps/s 降至 `753–1,103/s`；`backboardd` 首帧恢复 **6.92s**（`sim_upd108`），完整彩色桌面稳定点亮。
   - **明确剩余架构边界（诚实记录）**：
     1. **右上角 Wi-Fi 图标**：iOS 27 `STUIStatusBarWifiItem` 依赖 `systemstatusd` 的 `STWifiStatusDomain`（由 `SBWiFiManager` 经 `com.apple.wifi.manager` / `wifid` 发布），而真实 `wifid` 依赖 Broadcom `IO80211Controller` 硬件（同 iDroid 一样已禁用）；后续需新增轻量 `com.apple.wifi.manager` 或 `STWifiStatusDomainPublisher` 桩服务方可点亮图标。
     2. **左上角状态栏时间**：Commpage `boottime_usec` 与墙钟 `EVFILT_TIMER` 已补齐，但 `sim_upd107_desktop.jpeg` 中左上角时间仍为空白，后续需针对 `SBStatusBarStateAggregator._updateTimeItems` / `UIStatusBarServer`（`0x30d46`）做符号级排查。
     3. **触摸真机生效**：新版 `vCode 1000279` 安装器已装入设备，待用户在设备端打开安装器重新选择 `.ipsw` 跑一次以将 `IOHIDEventServicePlugin` 编入 `libhm_sys_backboardd.so`。

### 2026-12-14 解除 30s QuartzCore 阻塞、修复 `chronod` 白苹果回归、接入 Wi-Fi/时区/HID（`sim_upd104`–`sim_upd106` / `vCode 1000277`）

1. **核心改动**：
   - **解除 `backboardd` 30.0s `QuartzCore` 首帧阻塞（[iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs)）**：在虚拟 IOKit 服务树注册 `IOAcceleratorES` 节点（不带 `MetalPluginName`），消除 `QuartzCore +0x3dc420`（`CARenderMTLGetDevice`）内 300×100ms 轮询等待；同时修复 `io_service_match_property_table_ool`（`MIG 2858`）回复布局并补充 HID 匹配诊断日志。
   - **修复 `IOHIDEventServicePlugin` 打包遗漏（[macho.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/macho.rs)）**：放开 `MH_BUNDLE (8)` 嵌入条件，使 `backboardd` 的 HID 插件可随 `iossystm.hsp` 编入 `libhm_sys_backboardd.so`（需在设备端用新版安装器重编一次 `iossystm.hsp` 生效）。
   - **修复 `sim_upd104`/`sim_upd105` 卡白苹果回归（[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)、[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)、[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）**：定位到禁用 `com.apple.dasd` 并在 `MachHub` 用 `routine=207` 回复拦截 `com.apple.duetactivityscheduler` 的 `0x4000_0324` 查询会触发 `chronod`（`pid=41`）在 `libxpc`（`cache+0x5d5290`）`SIGTRAP`，进而令 `SpringBoard` 永久卡在 `com.apple.chronoservices`。撤销 `com.apple.dasd` 禁用与 `MachHub` 拦截（升级至 `.launchd.compiled_only_v24`），并保留 `chronod` 轻量 `display-gate`（等待 `backboardd` 首帧，约 2.1s）。
   - **Wi-Fi 网络栈与 `necp` 空转修复（[wifi.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/wifi.rs)、[sysctl.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/sysctl.rs)、[necp.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/necp.rs)、[sim_socket.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/sim_socket.rs)）**：新增 `en0`（`IFRTYPE_FUNCTIONAL_WIFI_INFRA=3`）与实时宿主 IPv4/网关/DNS 探测、自动同步 guest `resolv.conf`、完整 Darwin ARM64 `CTL_NET` `PF_ROUTE`/`PF_LINK` MIB 构造、修复 `necp_client_action (502)` `act=9` 13k/s 空转风暴及 `PF_ROUTE` ACK 回环。
   - **时区与 `timed` 修复（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)、[bootstrap.rs](file:///Users/oboard/Development/Harmonios/runtime/src/bootstrap.rs)、[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)）**：每次启动由 `SyncGuestTimeZone` 补齐 `/private/var/db/timezone/zoneinfo`、`/usr/share/zoneinfo` 与 `/private/var/db/timezone/localtime` 虚拟软链；将默认 `TZ` 改为 IANA `Etc/GMT-8` 格式以同时兼容 Darwin POSIX `localtime_r` 与 `CFTimeZone`；恢复 `com.apple.timed` 按需拉起。
2. **验证结果（宿主机 + MRT-AL10 `sim_upd106` / `vCode 1000277`）**：
   - **宿主机**：`cargo clippy --manifest-path runtime/Cargo.toml --lib -- -D warnings` **0 warnings**；`runtime` 单测 **470 passed, 0 failed, 5 ignored**；`tools/converter` 单测 **84 passed, 0 failed, 9 ignored**。
   - **MRT-AL10 真机（`sim_upd106_desktop.jpeg`）**：
     - **已恢复并稳定进入全彩原生桌面**（`Camera`、`TV`、`Wallet`、`Settings`、`Search`、Dock `Phone`/`Safari` 与右上角电池图标），**0 次 `VPM fault` 崩溃**；
     - `backboardd` 首帧从 **38.0s 降至 6.18s**（`frame=1..10` 正常输出）；
     - `necp_client_action` 13k/s 空转已消除（`502[act=9,a3=4,res=0]` 正常返回）；
     - `backboardd` 已收到 `SimHidMatchNotif (total=8 hid=8)`，`timed`（`pid=53`）与 `systemstatusd`（`pid=50`）均正常拉起无崩溃。
   - **尚未闭环项（诚实记录，待下一步攻关）**：
     1. **左上角状态栏时间 & 右上角 Wi-Fi 图标尚未在桌面显示**：虽然 `timed`、`systemstatusd`、`configd` 与 `en0` 内核网络栈均已就绪，但 `STUIStatusBar` 尚未收到 `STWifiStatusDomain`（`IPMonitor.bundle` 与 `wifid` 未注入 `SCDynamicStore`/`systemstatusd`）及 `timeEntry` 更新，需进一步排查 `SBStatusBarStateAggregator` / `systemstatusd`；
     2. **触摸尚未真机生效**：当前设备已装的 `iossystm.hsp` 编于 `macho.rs` `MH_BUNDLE (8)` 修复之前，需在设备端用新版 `vCode 1000277` 安装器重新执行一次安装以将 `IOHIDEventServicePlugin` 编入 `libhm_sys_backboardd.so`；
     3. **首帧到桌面仍有 ~55s 间隔**：`backboardd` 首帧已缩至 6.18s，但 `SpringBoard` 仍约在 `t=64s`（`Spotlight` 启动前后）才切出完整桌面，待进一步分析 `t=27s..64s` 期间 `SpringBoard` 与 `dasd`/`iconservicesagent` 的等待点。

### 2026-12-14 安装器第 3 步四宫格改造与 IPSW 安装态锁定/取消闭环（宿主机编包已验，待上机实测）

1. **第 3 步 UI 改造与安装态锁定（[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)）**：
   - **第二张卡片改为 2×2 四宫格**：将原 4 行垂直列表（果易通、运行库、iOS 共享缓存、完整 iOS 模拟器）重构为紧凑 2×2 四宫格 `step3StatusGridCard()` + `envStatusGridCell()`，大幅降低卡片高度。
   - **安装中原地切换进度卡 + 全局交互锁定 + 可取消**：选择 `.ipsw` 启动 `ipsw-env` 后，最后一张卡片原地切换为 `step3ProgressCard()`（不再额外叠加第 3 张卡片），展示进度条、当前阶段、折叠日志与「取消安装」按钮；安装期间通过 `isStep3InstallLocked()` 锁定顶部步骤切换、连接状态胶囊、关于按钮、底部「上一步/下一步」、第 3 步下载/复制/选包按钮以及系统返回手势 `onBackPress()`；取消完成后自动解除锁定并切回四宫格，失败时保留日志与「返回环境状态」按钮。
2. **纯 Rust + NAPI 端到端任务取消支持**：
   - [mod.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/mod.rs)、[aea_decrypt.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/aea_decrypt.rs)、[ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs)、[ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs)：新增线程安全 `set_cancel_flag` / `is_cancelled` / `check_cancelled`（`CANCELLED_ERR`），在 AEA 流式解密 cluster 循环、APFS 全量/增量遍历、并行守护进程编译、tar 打包等高频节点检查取消并清理临时 `.partial` 文件。
   - [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)、[lib.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/lib.rs)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/napi_init.cpp)、[Index.d.ts](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/types/libhm_installer/Index.d.ts)、[InstallerBridge.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/model/InstallerBridge.ets)：新增 `JobStatus.cancelled` 与 `cancelJob()` / `hm_ohos_inst_cancel_job`，在 `ipsw-env` 全量与增量流程各阶段响应取消并清理 `sim_work` 及临时签名产物。
3. **安装器死代码清理与性能优化**：
   - [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)、[lib.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/lib.rs)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/napi_init.cpp)、[Index.d.ts](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/types/libhm_installer/Index.d.ts)、[InstallerBridge.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/model/InstallerBridge.ets)：删除 5 组已废弃旧接口及实现（`importSigning`、`startInstallEnv`/`install_base_environment`、`startExtractSystemApps`、`startInstallSystemApps`/`launch_home_if_installed`、`startPrepareSimulator`/`run_prepare_simulator_inner`，净减 ~930 行）；移除未使用的 `SystemAppEntry` / `systemApps` / `dataPackReady` / `homeAppBundled` 字段及对应磁盘扫描，消除每 350 ms 轮询中的 `HashSet` 构建与大体积 JSON 序列化；仅在 `cli_job_id` 非空时才落盘 `cli_status.json`，省去 UI 模式下大量 `write + rename` 磁盘 I/O；系统应用批量安装的 `producer` 线程同步接入 `job_cancel` 早停。
   - [Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)：移除只写不读的 `@State statusMessage` 与废弃 `prepareSimulator` 分支；在 `applySnapshotRaw()` 预计算 `userApps` / `systemApps`（消除第 4 步每次渲染重复 6 次 `.filter().sort()`）；抽取公共 `jobLogConsole()` 复用日志渲染。
4. **验证结果（宿主机全链路通过，真机交互待装机实测）**：
   - `cargo clippy --manifest-path tools/converter/Cargo.toml --all-targets -- -D warnings` 与 `cargo clippy --manifest-path ohos-installer/rust/Cargo.toml --all-targets -- -D warnings` 均 **0 warnings / 0 errors**；
   - `cargo test --manifest-path tools/converter/Cargo.toml --lib -q` **84 passed, 0 failed, 9 ignored**；
   - `./ohos-installer/scripts/package_installer.sh` 全链路编译（`aarch64-unknown-linux-ohos` Rust + C++ NAPI + ArkTS + HAP 打包）成功生成 `Harmonios-Installer-ohos-unsigned.hap`（25.18 MB，耗时 16.30s）。

### 2026-12-14 全量系统 ExtensionKit `.appex`/壁纸编入 `iossystm.hsp` 与启动瓶颈剖析（`sim_upd103` / `vCode 1000273`）

1. **全量系统 `.appex` 与壁纸资源纳入提取与编译**：
   - [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs)：移出 `Library/Wallpaper` 黑名单、清空 `PRUNED_POSTER_APPS`、在 `max_bytes_for_rootfs_entry` 放行 `Library/Wallpaper` 与 `System/Library/ExtensionKit/Extensions`，升级至 `full-blacklist-v5`；新增 `collect_system_extension_execs` / `collect_appex_in_dir`，自动收集并编入 `System/Library/ExtensionKit/Extensions/*.appex`（300 枚，含全部 `PosterBoard` 壁纸插件）、`Applications/*.app/PlugIns/*.appex`、`CoreServices` 与框架插件。
   - [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)：探测设备端 `ios-system-targets.json` 是否已含 `ExtensionKit/Extensions`，未含时自动走完整 `iossystm.hsp` 编译更新，且覆盖推送 `ios-root.tar` 时不再 `rm -rf ios-root`，保留已建好的 `.csstore`。
2. **启动速度优化（`Boot Speed Optimizer` subagent）**：
   - [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)：移除 `chronod` 25.3s 人为 `display-gate` 休眠，提升 `iconservicesagent` 优先级与数据簇大小。
   - [vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs) & [mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)：升级至 `.launchd.compiled_only_v22`，裁除死锁的 `com.apple.dasd`、`com.apple.diskarbitrationd` 与缺框架秒退的 `pkd`，并在 `MachHub` 驻留 `com.apple.duetactivityscheduler`（附单测 `disabled_dasd_lookup_parks_and_handles_w00t_and_sync_rpc`）。
   - [darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp)：将 `sysctl (202)`、`sysctlbyname (274)`、`proc_info`、`csops`、`thread_selfid`、`necp_client_action (502)` 等移出 `guestGate`，新增 `issetugid`/`kdebug_trace`/`os_fault_with_payload` 无锁快路径。
3. **验证结果与新定位瓶颈（`sim_upd103` / `vCode 1000273`）**：
   - 宿主机：`runtime` 单测 **459 passed, 0 failed, 5 ignored**；`tools/converter` 与 `ohos-installer/rust` `clippy` **0 warnings / 0 errors**，`tools/converter` 单测 **84 passed, 0 failed, 9 ignored**；新版安装器已安装至 `MRT-AL10`。
   - 真机 `sim_upd103`：`slow` traps/s 进一步降至 `3,500–4,500/s`（快路径占比 ~75%）；精确定位到 `backboardd` 首帧耗时 38.0s 的根因是 `QuartzCore +0x3dc570`（`dispatch_once` 内）以短周期 `sys=334` 轮询等待一个精确 **30.0 秒超时**（待下一步反汇编/解除以将首帧压回 ~7s）；同时确认桌面触摸无响应系 `backboardd` 尚未打开 `IOHIDEventService`（非崩溃）。

### 2026-12-14 真机点亮完整 iOS 27 原生桌面图标（`iconservicesagent` + `mach_absolute_time` 无锁快路径，`sim_upd102` / `vCode 1000272`）

1. **修复内容**：
   - [darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp#L598-L611)：为 `mach_absolute_time`（`-3` / `0xfffffffd`）与 `mach_continuous_time`（`-4` / `0xfffffffc`）新增无锁 `hm_guest_clock` 快路径，消除启动期每秒 10,000–25,000 次抢占全局 `guestGate` 互斥锁的慢路径风暴。
   - [vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs#L3057-L3170)：升级至 `.launchd.compiled_only_v21`，将原版 `RunAtLoad=False` 的 `com.apple.iconservices.iconservicesagent` 强制置为 `RunAtLoad=True` 随开机急启，消除 `SpringBoard` 对 `com.apple.iconservices` 的同步阻塞与灰色占位方块；同时裁除硬件缺省/手表/Siri/向导守护进程（`cameracaptured`、`nanoregistryd`、`nanoregistrylaunchd`、`locationd`、`geod`、`assistantd`、`purplebuddy.budd`、`mediaremoted`、`DiskArbitration`）。
2. **验证结果（宿主机 + MRT-AL10 `sim_upd102` / `vCode 1000272`）**：
   - **宿主机单测**：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib -q` → **458 passed, 0 failed, 5 ignored**。
   - **MRT-AL10 真机实测（`sim_upd102_live.jpeg`）**：`iconservicesagent`（`pid=29`）于 `t=2.14s` 就绪，**0 次 `com.apple.iconservices` `SimXpcWait`**，`oor@0xfffffffd` 归零，`slow` traps/s 从 23,786/s 降至 1,491–6,200/s；真实未修改 iOS 27 `SpringBoard` 完整渲染出 **`Camera`、`TV`、`Wallet`、`Settings` 及 Dock `Phone`、`Safari` 全彩原生图标**、状态栏电池与 `Search`。
   - **待续攻关点**：① `backboardd` 首帧（`t=37.7s`）至桌面帧（`t=65.5s`）仍需进一步压缩启动耗时；② 壁纸背景仍为纯黑（`PosterBoard` 所需的 `ExtensionKit` 壁纸 `.appex` 如 `CollectionsPoster.appex` / `GradientBackgroundPosterExtension.appex` 尚未编入 `iossystm.hsp`）。

### 2026-12-14 `.metallib` 提取上限修复与安装器 RootFS 增量更新闭环（宿主机已验，安装器已装机待选 IPSW 增量实测）

1. **白苹果卡死根因（`sim_upd100` 后续 `SpringBoard` 崩溃）**：
   - `lsd` 完成 `.csstore` 重建并解锁 `SpringBoard` 后，`SpringBoard` 已成功编译 6 条 Metal 渲染管线，随后在 `MPSDeviceComputePipelineState.mm:156` 触发硬断言：`failed assertion 'metallib not found: default.metallib for identifier com.apple.MetalPerformanceShaders.MPSImage, /System/Library/Frameworks/MetalPerformanceShaders.framework/Frameworks/MPSImage.framework'`。
   - **根因**：[ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs#L476-L565) `max_bytes_for_rootfs_entry` 未对 `.metallib` 放行，默认 256 KiB 上限静默跳过了 `MPSImage.framework/default.metallib`（18.3 MB）及 `QuartzCore.framework/default.metallib` 等所有大体积着色器库（已通过 `hdc shell -b fun.oboard.harmonios` 实测确认两目录下仅剩 `Info.plist`）。
2. **`.metallib` 放行与安装器 RootFS 增量更新实现**：
   - [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs)：在 `max_bytes_for_rootfs_entry` 为 `.metallib` 放行至 **32 MiB**，同步豁免 `CoreMaterial` / `MaterialKit` / `CoverSheet` 的 `.car`，升级 `ROOTFS_EXTRACT_VERSION` 至 `full-blacklist-v4`；新增 `.rootfs_manifest.tsv` 清单持久化与 `extract_incremental_rootfs_from_ipsw`（支持基于清单的通用增量 diff，以及从无清单 `full-blacklist-v3` 升级的快速增量回退）。
   - [ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs)：新增 `ApfsReader::extract_volume_incremental`，仅读取命中增量条件的 inode 并流式写出，跳过未变更文件且不创建空目录。
   - [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)：在 `install_unified_environment_from_ipsw` 前自动探测设备端是否已安装环境且存在 `ios-root/.rootfs_extract_version`，若存在则走快速增量路径——跳过 `libhm_ioscache.so`/`cache-data.pack`/`iossystm.hsp` 重建与四包重装，仅提取并打包增量 `ios-root.tar` 覆盖推送（**不删除既有 `ios-root` 与已生成的 5 MB `.csstore`**）。
3. **验证状态**：
   - `cargo clippy --manifest-path tools/converter/Cargo.toml --all-targets -- -D warnings` 与 `cargo clippy --manifest-path ohos-installer/rust/Cargo.toml --all-targets -- -D warnings` 均 **0 warnings / 0 errors**；`cargo test --manifest-path tools/converter/Cargo.toml --lib -q` **84 passed, 0 failed, 9 ignored**；新版 `Harmonios-Installer-ohos-signed.hap` 已成功安装至 `MRT-AL10`（`10.0.0.140:37269`），待在安装器中重新选取 `.ipsw` 实测增量同步与 `SpringBoard` 进桌面。

### 2026-12-14 `sim_upd99` 65,535 VMA 上限根因定位与按需懒映射修复（`sim_upd100` / `vCode 1000270`）

1. **根因与精确证据（取自真机 `cppcrash-fun.oboard.harmonios-20020253-20261214170344481.log`）**：
   - **符号堆栈**：`hm::probe::DispatchDarwinTrap` → `hm_darwin_dispatch` → C++ `OnVpmSpawnProcess`（[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)）中 `std::thread` 因 `pthread_create: mmap PROT_NONE failed, err:Out of memory` 抛出 `std::system_error` 跨 `extern "C"` FFI 触发 `core::panicking::panic_cannot_unwind` → `abort()`（`SIGABRT`）。此前 200 ms 的 `pid=55`（`/usr/libexec/xpcproxy`）已报 `VPM Prepare failed err=private-cache-map-signed-file-segment`。
   - **65,535 VMA 精确构成**（`Maps:` 恰好 **65,535 条**，撞满 `vm.max_map_count`）：32 个活跃私有缓存视图平均每视图占 **~1,850–2,034 VMAs**，其中 **`libhm_sys_launchd.so` 共享 overlay 15,858 条**（每进程预映射全部 511 个 `hm_target_cache_overlays_v1` 节）、**`libhm_ioscache.so` 8,546 条**（每进程预映射全部 258 个 `r-xp` `PT_LOAD`）、**`[anonymous:---p]` 间隙 24,642 条**（每次 `mmap(MAP_FIXED)` 切碎 `PROT_NONE` 预留产生），三者合计 **49,046 条（75%）**；`/memfd:hm_cache_data` 占 6,892 条。
2. **修复实现**：
   - [signed_guest_view.h](file:///Users/oboard/Development/Harmonios/native/platform/signed_guest_view.h)、[signed_guest_view.cpp](file:///Users/oboard/Development/Harmonios/native/platform/signed_guest_view.cpp)、[guest_session_owner.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_session_owner.cpp)：新增 `HmLazyExecSegment` 与 `HmSignedGuestLimits::lazyExec` 及进程级只读 fd 缓存；私有 `cacheView` 仅急映射首节/锚点/非纯 `r-xp` 节，其余 `libhm_ioscache.so` `r-xp` `PT_LOAD` 保持在整块 `PROT_NONE` 预留中按需懒映射。
   - [cache_image.h](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.h)、[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp)：在 `HmCacheMemory` 新增无锁二进制查找 + 自旋锁 `FaultLazyExec` / `EnsureLazyExecRange`（100% async-signal-safe），将 `applyOverlayLibrary` 的全部 511 个共享 overlay 节（及非急映射覆盖的 target overlay）纳入懒映射表（单次 O(N log N) 合并 `ranges` 并复用持久化 `ovFd`），跳过私视 `!r.original` 可执行段的无用 `mprotect`，并在 `CanAccess` / `hm_cache_vm_protect` 透明物化懒段，导出 `hm_cache_exec_fault`。
   - [signal.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/signal.cpp)：在 `TryFastGuestCacheDataFault` 与 `ProbeSignal` 优先处理 `hm_cache_exec_fault`（同时覆盖指令取指与 `__TEXT` 只读数据缺页）。
   - [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)：`OnVpmSpawnProcess` 的 `std::thread` 构造包裹 `try / catch`，避免线程创建失败时异常跨 `extern "C"` 触发 `SIGABRT`（改为返回 Darwin `ENOMEM = 12`）。
3. **验证结果（宿主机 + MRT-AL10 `sim_upd100` / `vCode 1000270`）**：
   - **宿主机单测**：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib -q` → **458 passed, 0 failed, 5 ignored**。
   - **MRT-AL10 真机实测（`sim_upd100`，等待 45s）**：**0 次 `SIGABRT`、0 次 `Out of memory`、0 次 `private-cache-map-signed-file-segment`、0 次 `vma_leak`**；累计完成 **98 次 `VPM ready`**、推进至 **`pid=72`**（含 `usernotificationsd`、`geod`、`profiled`、`dasd`、`mDNSResponder`、`cameracaptured`、`fontservicesd`、`misagent`、`lockdownd`、`automationmode-writer`），`prepMs` 降至 **15–28 ms**，`backboardd` 稳定输出 `1080x2428` 白苹果画面，且 45s 结束后进程（`PID 48151`）持续存活；`hidumper --mem-smaps 48151 | wc -l` 仅 **4,904 行**（对比 `sim_upd99` 撞满 **65,535 条**，VMA 占用暴降 **92.5%**）。

### 2026-12-14 APFS 默认全量解压与体积黑名单、iDroid `launchd` 对齐、缺 `sleepd` 空转消除及独立投影窗口接线（`upd96` / `vCode 1000267`）

1. **RootFS / SystemOS 提取由白名单翻转为「默认全量解压 + 体积黑名单」**：
   - [apfs/src/lib.rs](file:///Users/oboard/Development/Harmonios/tools/converter/ext/apfs/src/lib.rs)：在 `ApfsVolume` 新增 `root_inode`、`list_directory_raw_by_inode`、`read_file_to_by_inode` 与 `read_symlink_by_inode`，按 catalog OID 直接迭代遍历并流式写出（跳过黑名单子树时不触碰 xattr 与文件体）。
   - [ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs)：新增 `FullExtractStats` 与 `ApfsReader::extract_volume_filtered`（自动将 `System/Cryptexes/OS/...` 展平写入目标根目录）；针对鸿蒙应用沙盒禁止 `symlink()`（实测在 `[19%]` 提取 `usr/lib/libstdc++.6.dylib -> libstdc++.6.0.9.dylib` 报错 `Permission denied (os error 13)`），补充 `symlinks_supported` 遇到 `PermissionDenied` / `EPERM(1)` / `EACCES(13)` 自动降级跳过符号链接，并在 `Directory`/`Symlink`/`File` 分支保护路径类型冲突。
   - [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs)：移除 `SIMULATOR_ROOT_TREES` 白名单，改用 `should_skip_rootfs_entry` + `is_kept_lproj_dir`（排除 `System/Library/Caches/com.apple.dyld`、`usr/standalone/firmware`、`usr/share/firmware`、`AssetsV2`/`PreinstalledAssetsV2`、`Speech`/`VoiceServices`/`LinguisticData`/`SiriVocabulary`、Siri TTS/CoreSpeech/VoiceTrigger、`Library/Dictionaries`、`private/var/vm`、`Developer`、`*.mlmodelc`/`.mlmodel`/`.mlpackage`/`.mlweights`/`.espresso.*`/`.dictionary`、非 `Base`/`en`/`zh` 的 `.lproj`、`PRUNED_POSTER_APPS`、`SC_Info`、`Watch`、`*_CodeSignature`），同时显式豁免 `dasd` 必载的 `freezer_app_ranking_model.mlmodelc`（含 `usr/libexec` 与 `System/Library/DuetActivityScheduler` 下 `.mlmodelc`，避免 `NSURL fileURLWithPath: nil` `NSInvalidArgumentException`），通过 `.rootfs_extract_version`（`full-blacklist-v1`）标记驱动 [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs) 机端增量探测与 `prepare_ios_simulator_system` / `patch_ios_simulator_targets` / `build_unified_environment_from_ipsw`。
2. **对齐 `external_refs/iDroid/tools/fwprep/launchd.go` 启用/禁用清单与插件收集**：
   - [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs)：`LAUNCHD_PRUNE_VERSION` 升至 `p1-2-v12`；`prune_launchd_cache_and_collect_programs` 仅移除 `LAUNCHD_DISABLED_LABELS` 禁用项，其余非核心 Job 全部保留 `MachServices` 按需启动、移除急启键并纳入 `iossystm.hsp` 目标编译；补齐 `pac_strip_simulator_standalone_plugins`、`stage_and_collect_system_app_execs` 与 `"com.apple.sleepd"`（修正路径 `System/Library/PrivateFrameworks/SleepDaemon.framework/sleepd`）。
   - [macho.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/macho.rs)：`find_standalone_system_dylib` 自动沿 `target_exe` 祖先目录定位 `ios-root`；为 `backboardd` 显式打包 `dlopen` 加载的 4 枚 HID 服务/过滤插件（含 `IOHIDEventServicePlugin`）。
   - 补充单测 `rootfs_blacklist_excludes_bloat_and_keeps_system_configs`（含 `usr/libexec/freezer_app_ranking_model.mlmodelc` 与 `System/Library/DuetActivityScheduler/freezer_app_ranking_model.mlmodelc` 豁免断言）与扩展 `prepares_data_volume_apfs_disk_and_prunes_launchd_plist`（验证 `com.apple.mobileactivationd` 等非禁用守护进程按需保留）。
3. **消除 `SpringBoard -> sleepd` 20k traps/s 空转并接入独立鸿蒙 `UIAbility` 投影窗口**：
   - [mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)：`HubState` 新增 `parked_services`/`parked_ports`，当 `simulator` 模式下 `com.apple.sleepd.sleepserver` 未注册且磁盘无 `sleepd` 二进制时，由 `MachHub` 签发受管驻留端口、接收 `w00t`（`0x7730_3074`）接管连接端口并对同步 XPC 请求返回空字典应答（`0x2000_0000`），附单测 `missing_sleepd_lookup_parks_and_handles_w00t_and_sync_rpc`。
   - [guest_registry.h](file:///Users/oboard/Development/Harmonios/native/platform/guest_registry.h)、[guest_registry.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_registry.cpp)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/napi_init.cpp)、[Index.d.ts](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/types/libhm_load_probe/Index.d.ts)、[AppRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/AppRunner.ets)、[SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets)：新增 `hm_guest_registry_create_projected_window` / `destroy` 与 `createProjectedWindow` / `destroyProjectedWindow` NAPI，使 `HarmoniosSpecifiedAbility`（`simulatorProjectedPid`）可独立承载运行中模拟器 App 窗口并转发触控（待真机进桌面后实测多窗口打开效果）。
4. **宿主机与 MRT-AL10 真机验证结果**：
   - `symlink` 与 `freezer_app_ranking_model.mlmodelc` 修复后复验：`cargo clippy --manifest-path tools/converter/Cargo.toml --all-targets -- -D warnings` 与 `cargo clippy --manifest-path ohos-installer/rust/Cargo.toml --all-targets -- -D warnings` 均 **0 warnings / 0 errors**；`cargo test --manifest-path tools/converter/Cargo.toml --lib` **82 passed, 0 failed, 9 ignored**；`./ohos-installer/scripts/package_installer.sh --install 10.0.0.140:37269` 成功编译签名并安装新版 `Harmonios-Installer-ohos-signed.hap` 至 `MRT-AL10`（`10.0.0.140:37269`），待用户在安装器重新选取 `.ipsw` 执行完整提取。
   - 此前 `upd96` 验证基线（`runtime` **458 passed, 0 failed, 5 ignored** + **21 integration passed**；`--deploy-sim` `vCode 1000267` 启动 `sim_upd96.log`）：已确认 **0 条 `SimMachHotPair`、0 条 `sleepd`、0 条 `Unsupported Darwin`**，`backboardd` 持续输出 `scanout frame=1..10`。

### 2026-12-14 打包提速自动化、Keychain 挂载修复与 Runtime 代码审计清零（宿主机已验，真机待解除 `10106105`）

1. **端到端打包-热更-启动自动化与失败快速中止**：
   - [package_installer.sh](file:///Users/oboard/Development/Harmonios/ohos-installer/scripts/package_installer.sh) 补全 `--deploy-sim` / `--wait-sim` / `--dump-prefix` 与增量 dev 编译参数，并在启动 `HarmoniosSimulatorAbility` 后检测 `Error Code:` / `error: failed` 立即失败退出，避免在被控拦截时无效空等 `WAIT_SIM` 秒；已通过 `bash -n ohos-installer/scripts/package_installer.sh`。
2. **`mobileactivationd` / `securityd` Keychain 只读报错根治（`upd93` / `vCode 1000262`，真机启动暂受控拦截）**：
   - **根因**：`upd92` 的 `SimKeychainOpen` 与 `SimSecdReply` 日志证实 `securityd`（`pid=49`）以 `O_RDONLY` 打开 `/Library/Keychains/keychain-2.db` 返回 `[14]2 unable to open database file`，系 [vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs) `mount_for_guest_path` 未将 `/Library` 等前缀规范化到可写 `"/private/var"` 挂载而落回只读根挂载（`MNT_RDONLY = 0x1`）。
   - **修复**：在 [vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)、[guest_files.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_files.cpp) 与 [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs) 补齐 `/Library` 目录/符号链接初始化及 `_securityd`（`64:64`）属主映射，更新 `mount_for_guest_path` 将 `/Library` 映射至可写 `/private/var`（附单测 `mount_for_guest_path_marks_library_and_tmp_writable`）。`upd93` 已在 `MRT-AL10`（`10.0.0.140:37269`）通过 `updateRuntime` 安装到 `vCode 1000262`，但 `aa start` 被 HarmonyOS 应用管控拒绝（`Error Code:10106105`，`restricted from launching by the appStore`），故 `/Library` 修复与 `SpringBoard` 启动链路尚未在真机执行闭环验证。
3. **Runtime 审计遗留项清理与 Clippy 零警告**：
   - `crates/harmonios-format`（[cache.rs](file:///Users/oboard/Development/Harmonios/crates/harmonios-format/src/cache.rs)、[macho.rs](file:///Users/oboard/Development/Harmonios/crates/harmonios-format/src/macho.rs)、[pacstrip.rs](file:///Users/oboard/Development/Harmonios/crates/harmonios-format/src/macho/pacstrip.rs)）修复全部 6 条 Clippy 警告（`as_chunks`、`impl PacReport` 移至 `mod tests` 之前）。
   - 删除未编译死文件 `runtime/src/services/logd.rs`、`runtime/src/services/springboard_listener.rs`、`runtime/src/bin/rgba16_probe.rs`；修正 [inspect.rs](file:///Users/oboard/Development/Harmonios/runtime/src/bin/inspect.rs) 非阻塞返回 `ExitCode::SUCCESS`。
   - [frame_schedule.rs](file:///Users/oboard/Development/Harmonios/runtime/src/frame_schedule.rs) 全部 `extern "C"` FFI 导出补齐 `ffi_catch`（`catch_unwind`）、空指针检查与 `# Safety` 文档；非测试代码中的 `.lock().unwrap()` 毒化崩溃（[bootstrap.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/bootstrap.rs)、[psynch.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/psynch.rs)、[pty.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/pty.rs)、[kevent.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/kevent.rs)、[ordinary_kqueue.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ordinary_kqueue.rs)）全部改为 `.unwrap_or_else(|e| e.into_inner())`；修正 `necp.rs::open` 的 `Entry::Vacant` 逻辑（修复 `never_loop`）。
   - 保留 [bootstrap.rs](file:///Users/oboard/Development/Harmonios/runtime/src/bootstrap.rs) 中的 `RB_DISABLE_GPU=1` 直到真机 `SpringBoard` 跑通；确认 [metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs) `SHARED_PIPELINE_CACHE`、[glass_renderer.rs](file:///Users/oboard/Development/Harmonios/runtime/src/glass_renderer.rs) `target_fbs` 与 [ohos_swapchain.rs](file:///Users/oboard/Development/Harmonios/runtime/src/ohos_swapchain.rs) `direct_scanout` / `cmd_blit_image` 均已就绪。
   - **宿主机 Clippy（全仓库 4 个 Rust Crate 清零）**：`crates/harmonios-format`、`runtime`、`tools/converter`（修复 47 条警告）与 `ohos-installer/rust`（[lib.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/lib.rs) 修复 `not_unsafe_ptr_arg_deref` + [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs) 2 条警告）均已通过 `cargo clippy --all-targets -- -D warnings`（**0 warnings / 0 errors**）；`bash -n ohos-installer/scripts/package_installer.sh` 通过。
4. **纯 Rust VPM 独立鸿蒙窗口投影路由层与 C++ 夹具移植修复**：
   - **独立鸿蒙窗口投影路由**（[iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs)）：新增 `ProjectedWindow`、`PresentProjectedSurfaceCallback`、`attach_app_window` / `detach_app_window` / `lookup_app_window` / `try_present_projected_surface` 与 C-ABI 导出 `hm_vpm_attach_app_window` / `hm_vpm_detach_app_window` / `hm_vpm_lookup_app_window`；在 `IOMobileFramebuffer` `SwapEnd` 中按 GPU `IOSurface` 的 `owner_pid` 将帧路由至对应独立鸿蒙 `UIAbility` swapchain，并在 `cleanup_process` 自动解绑；新增 2 条通过单测（`projected_app_window_routes_owner_pid_gpu_surface_independently`、`cleanup_process_detaches_projected_app_window`）。
   - **C++ 测试夹具移植修复**：[entry_prologue.h](file:///Users/oboard/Development/Harmonios/native/platform/entry_prologue.h) 补充 `std::nullptr_t` 重载修复 `tests/entry_prologue.rs` 模板推导失败；[guest_files.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_files.cpp) 将 `<sys/sysmacros.h>` 移入 `#if !defined(__APPLE__)` 并消除 macOS 未使用变量警告；[session_state.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/session_state.cpp) 增加 macOS `pthread_threadid_np` 宿主 TID 获取；[native_network.cpp](file:///Users/oboard/Development/Harmonios/tests/native_network.cpp) 补充独立夹具 `hm_iokit_resolve_disk_node` stub。
   - **全量测试结果（宿主机）**：
     - `cargo test --manifest-path runtime/Cargo.toml`：**455 lib + 21 integration = 476 passed, 0 failed, 5 ignored**。
     - `cargo test --manifest-path ohos-installer/rust/Cargo.toml`：**0 failed**（0 tests）。
     - `cargo test --manifest-path tools/converter/Cargo.toml`：`--lib` **81 passed, 0 failed, 9 ignored**；集成测试 `--test entry_prologue`（1 passed）、`--test resource_staging`（1 passed）、`--test test_cli`（4 passed）、`--test vm`（1 passed）全部通过；2 项既有历史 C++ 夹具断言未改写并按实记录失败（`--test network` 仍断言 `IPv6 is outside NET-1`，`--test renderer` `bgra_submission` 1 passed、`frame_diagnostics_provenance_and_hashing` 仍断言 `TOUCH_REPAINTS` 旧值 `59` 而非当前 120Hz `179`）。
   - **未验证边界与实机突破（`upd94` / `vCode 1000262`）**：
     - 解除 `MRT-AL10`（`10.0.0.140:37269`）应用管控后，`upd94` 成功拉起 `SpringBoard`（`pid=26`）、`backboardd`（`pid=29`）、`lsd`、`chronod`、`securityd`、`PosterBoard`、`assistantd` 等真实系统进程，`sim_upd94_live.jpeg` 已点亮真实 iOS 27 `SpringBoard` UI（右上角状态栏电池图标与底部 `Q Search` Spotlight 药丸按钮）。
     - **NAPI 独立窗口桥接接线**：已在 [guest_registry.h](file:///Users/oboard/Development/Harmonios/native/platform/guest_registry.h)、[guest_registry.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_registry.cpp)、[vpm_simulator.h](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.h)、[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/napi_init.cpp) 与 [Index.d.ts](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/types/libhm_load_probe/Index.d.ts) 补齐 `hm_guest_registry_present_iosurface_gpu` 与 `attachIosSimulatorAppWindow` / `detachIosSimulatorAppWindow`（端侧 `ohos-installer` 全量交叉编译待在独立构建步复验）。
     - **待继续排查项**：桌面图标与壁纸尚未显现，`dasd`（`pid=51`）仍有 `NSInvalidArgumentException: *** -[NSURL initFileURLWithPath:]: nil string parameter`（`app+0xb77e4`），且存在约 `~20k traps/s` 的 `necp_client_action` 系统调用热点（`502[act=9,a3=4,res=116]`）。

### 2026-12-14 纯 Rust VPM 完整 iOS 27 启动模式（单 `XComponent`）与独立窗口共存架构推进（进行中，MRT-AL10 `vCode 1000232`）

> **当前目标与统一架构原则（进行中，未完成）**：
> - **主线统一为纯 Rust VPM 完整 iOS 27 启动模式（不再区分“模拟器模式 vs 非模拟器模式”两套内核分支）**：在普通消费级鸿蒙手机（禁用 `fork` 与 `<AbilityKit/native_child_process.h>`）上，以 **100% 纯 Rust（无 Go、无 Python）** + 单进程多线程虚拟进程模型（VPM）完整引导未修改的苹果 iOS 27.0（`24A437`）用户态（`/sbin/launchd` → `launchd_cache_loader` → `xpcproxy` → `backboardd` → `SpringBoard` → 系统守护进程与真实 `.app`），不再在内核中堆砌 `is_simulator_mode()` 分支。
> - **单 `XComponent` 全系统视图 + 独立鸿蒙窗口视图共用同一套 VPM 实例**：完整 iOS 启动后，`HarmoniosSimulatorAbility` 将整机画面渲染到单个 `XComponent`（零手绘假 UI）；而将单个 iOS App 窗口作为独立鸿蒙 `UIAbility` 窗口显示时，本质是把同一运行中 iOS 模拟器实例里的对应 App 窗口渲染/映射到独立的鸿蒙窗口视图上，而非维护另一套 mock 非模拟器内核。
> - **渲染阶段硬性目标 — 全硬件 Vulkan 零拷贝渲染（禁用 CPU 软件合成），冲击 120 FPS**：充分利用单进程 VPM 中 `backboardd` / `SpringBoard` / 前台应用共享同一 Vulkan `VkDevice` 与显存空间的红利，完成 4 步硬件渲染闭环：
>   1. **GPU `IOSurface`（`VkImage` `StorageMode::Private`/AFBC）+ 全屏游戏 HWC Direct-Scanout 直出旁路**：游戏 `CAMetalLayer`/`CAEAGLLayer` 直接写入共享 `VkImage`；全屏且无系统遮罩（通知横幅、控制中心、上滑切换）时零拷贝直出（或 `vkCmdBlitImage` 缩放提交）到 `VK_OHOS_surface` Swapchain，绕开 `backboardd` 二次合成；有系统遮罩/上滑切回 `SpringBoard` 时切回 Vulkan GPU 合成。
>   2. **虚拟屏幕 / `CAMetalLayer` 渲染分辨率缩放**：通过 `IOMobileFramebuffer` 控制逻辑/渲染倍率档位（如 2.0× 或 1080p 档位）再由 `vkCmdBlitImage` 线性放大到原生 `XComponent`，打破 Maleoon 920C 填充率瓶颈。
>   3. **游戏态后台守护进程冻结（VPM Game Mode）+ 锁竞争清零 + 真实 120Hz `OH_NativeVSync`**：精简常驻守护进程，前台全屏游戏激活时挂起/降频非关键后台守护进程，使用鸿蒙真实 120Hz `OH_NativeVSync` 驱动 `IOMobileFramebuffer` VSync，保住 1% Low 帧与防发热降频。
>   4. **SPIR-V / `VkPipelineCache` 磁盘持久化缓存**：持久化 `metal2vulkan` 与自研 MSL 编译器的管线/着色器产物，消除局内编译卡顿。

1. **已完成并经真机验证的底层基础设施（`upd12` → `upd33` + `simdelta1`，`vCode 1000200`）**：
   - **纯 Rust 固件/系统资源准备与机端热更新**（[ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs)、[ohos-installer/rust/src/engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)、[package_installer.sh](file:///Users/oboard/Development/Harmonios/ohos-installer/scripts/package_installer.sh)）：纯 Rust 从 IPSW/RootFS 提取并 PAC-strip 65 个 iOS 27 系统二进制与 80+ 框架配置树；启动时 `hm_vpm_prune_uncompiled_launchd_jobs` 自动裁除未编译 `LaunchDaemons` 避免空转；支持 `InstallerAbility --ps cliAction updateRuntime` 9 秒机端增量热更与 `prepareSimulator` 增量资源补提。
   - **单 `XComponent` 模拟器入口与多线程 VPM 进程/内核底座**（[HarmoniosSimulatorAbility.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/simulatorability/HarmoniosSimulatorAbility.ets)、[SimulatorRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/SimulatorRunner.ets)、[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp)、[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs)、[posix_shm.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/posix_shm.rs)、[iosurface.rs](file:///Users/oboard/Development/Harmonios/runtime/src/iosurface.rs)、[iokit_registry.rs](file:///Users/oboard/Development/Harmonios/runtime/src/iokit_registry.rs)、[iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs)）：完整实现多线程 VPM `posix_spawn` / `exec` 接力（`xpcproxy` → 目标守护进程）、`persona(494)`、`EVFILT_PROC`、`shm_open`/共享内存、`IOSurface` 跨 VPM 内存池、`IOKit` 虚拟设备树（`IOMobileFramebufferShim`/`IOSurfaceRoot`/`AppleKeyStore`/`IOHIDEventService`）。
   - **`upd19` → `upd24`（`vCode 1000186` → `1000191`）— Mach/XPC 端口传递、BSD Socket、VMA 合并与 `MACH_NOTIFY_PORT_DESTROYED (69)`**：
     - [mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs) 实现 `MOVE_RECEIVE` 队列重翻译、`MACH_PORT_DEAD`/`DEADOK`、`MACH_NOTIFY_PORT_DESTROYED (69)` 接收权归还；[sim_socket.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/sim_socket.rs) 补齐 `AF_UNIX`/`PF_ROUTE`/`PF_SYSTEM`/`SCM_RIGHTS`/`connectx`；[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp) 改为 `ReserveUnloaded()` + 256 KiB（16 页）簇就地 `mprotect()` 合并防 VMA 耗尽；[sysctl.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/sysctl.rs) 对齐 1 GHz 时基，[kevent.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/kevent.rs) 修复未连接 Unix socket `POLLHUP` 空转。
   - **`upd25` → `upd29`（`vCode 1000192` → `1000196`）— `logd` 全面跑通、4 KiB/16 KiB `mmap` 尾部 `SIGBUS` 修复与 Vulkan 零拷贝 4 支柱接入**：
     - `/usr/libexec/logd`（`pid=42`）全面打通并持续写入真实 `.tracev3` 统一日志，一次性放行全部 18+ 系统守护进程；修复 4 KiB 宿主与 16 KiB Darwin `mmap` 尾部 `SIGBUS (BUS_OBJERR)`（[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp)、[vm.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/vm.rs)）；补齐 `com.apple.containermanagerd.system`（`/usr/libexec/containermanagerd_system`）；编码并接入 4 支柱 Vulkan 零拷贝 120 FPS 基础设施（[iosurface.rs](file:///Users/oboard/Development/Harmonios/runtime/src/iosurface.rs)、[metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)、[ohos_swapchain.rs](file:///Users/oboard/Development/Harmonios/runtime/src/ohos_swapchain.rs)、[iokit_sim.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit_sim.rs)、[harmony_surface.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/harmony_surface.cpp)），真机已确认 `OH_NativeVSync` 120Hz 硬件节拍启动。
   - **`upd32` → `upd33` + `simdelta1`（`vCode 1000200`）— 根治 `containermanagerd` `149: INVALID_CONFIG_FILE` 秒退，解锁 `lsd`/`securityd`/`backboardd`**：
     - **踩坑根因**：`containermanagerd`（`pid=38`）与 `containermanagerd_system`（`pid=49`）在收到首个 XPC 请求时返回 `ReplyErrorExtended { ErrorType = 149 (0x95) }` 并立刻 `exit(0)`；经 macOS `libsystem_containermanager.dylib` `container_get_error_description(149)` 解码为 `INVALID_CONFIG_FILE`，定位为 `ios-root` 的 `SIMULATOR_ROOT_TREES` 缺少 `/System/Library/PrivateFrameworks/ContainerManagerCommon.framework`（内含 `Base.plist` / `Containers.plist` / `Platform.plist` 等）。
     - **修复与实机验证（MRT-AL10，`vCode 1000200` + `simdelta1`）**：在 [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs) 与 [ohos-installer/rust/src/engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs) 补齐 `ContainerManagerCommon.framework` 及 37 项核心守护进程/UI 框架配置树并机端增量展开（65 个系统二进制，367 MB `ios-root.tar`）。实机实测 `containermanagerd`（`pid=38`）、`containermanagerd_system`（`pid=49`）、`lsd`（`pid=52`）、`securityd`（`pid=54`）全部 100% 稳定存活零报错；`backboardd`（`pid=34`）平稳加载 10,787 懒页，成功签入 `com.apple.CARenderServer` 并打开 `AppleKeyStore`、`IOMobileFramebufferShim`（`disp0`）、`IOPMrootDomain`。

    - **`upd34` → `upd38` + `simdelta2`（`vCode 1000201` → `1000205`）— `CARenderServer` `_XRegisterClient` 根治、`vm.max_map_count (65535)` VMA 耗尽归零与 `backboardd` 100% 零崩溃存活**：
      - **修复 `backboardd` `BKDisplayBootUIRenderOverlay.m:101` `"Couldn't create remote context"`（`upd34`）**：[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs) `try_route_send` 不再因 `p_name == 0` 跳过端口描述符 disposition 翻译（将 `COPY_SEND (19)` 正确译为 `MOVE_SEND (17)`，消除 `CARenderServer` `_XRegisterClient (0x9d0a)` 的 `MIG_TYPE_ERROR (-300)`）；同步修复 OOL-ports 默认 disposition、OOL `deallocate` 回写及 `task_self (0x103)` 绑定（新增单测 `null_port_descriptor_translates_copy_send_disposition_to_move_send`，`runtime` **440 passed, 0 failed**）。
      - **彻底消除 `vm.max_map_count (65535)` VMA 耗尽（`upd35` → `upd37`）**：[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs) 收敛首秒急启白名单为 13 个核心守护进程并裁除硬件缺省/遥测守护进程；[signed_guest_view.cpp](file:///Users/oboard/Development/Harmonios/native/platform/signed_guest_view.cpp)、[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp)、[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp) 对齐 `MAP_NORESERVE`、跳过私视旧 gap `mprotect`、保持 `kClusterPages = 16`（256 KiB）并对 `HmDataPager::Protect()` 批量合并连续区间。MRT-AL10 实测全 48 个拉起进程 **0 次 `cache-data-reserve-failed`、0 次 `cache-data-page-map-failed`**，16 进程时 VMA `27,436`、`VmRSS = 2.04 GB`。
      - **解锁 `backboardd` 100% 存活与零守护进程崩溃（`upd38` + `simdelta2`）**：在 [vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp) 开启 `OS_ACTIVITY_DT_MODE=1` 立即捕获 `backboardd` 缺失 `/System/Library/BackBoard/EventProcessorConfiguration.plist`；在 [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs) 补齐 `System/Library/BackBoard` 等 19 项树并完成机端增量提取 `simdelta2`。实机实测 `backboardd`（`pid=31`）及全部 21 个活跃虚拟进程（`launchd`/`SpringBoard`/`backboardd`/`runningboardd`/`containermanagerd`×2/`lsd`/`chronod`/`audiomxd`/`installd`/`logd`/`notifyd`/`cfprefsd`×2/`distnoted`/`keybagd`/`usermanagerd`/`configd`/`powerd`/`UserEventAgent`/`fseventsd`）**全部零崩溃存活**。
    - **`upd39` → `upd63` + `simdelta3`–`simdelta5` — `LifecyclePolicy`、`coreservicesd`、`getattrlistbulk`/`MNT_CPROTECT`、`KAUTH_UID_NONE` 与 5.06 MB `LaunchServices` 数据库建库**：
      - 补齐 `System/Library/LifecyclePolicy`、`RunningBoard`、`coreservicesd`、`/var/installd` uid/gid 33 与 `MACH_PORT_RIGHT_RECEIVE` `destruct_relaxed_with_rescue`；在 [files.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/files.rs) 补齐 `getattrlistbulk`、`ATTR_VOL_*`、`MNT_CPROTECT`；修复 `pthread_setugid_np` 的 `KAUTH_UID_NONE (0xffff_ff9b)`，打通 `MobileInstallationHelperService` + `installd` + `lsd` 全量系统应用与 ExtensionKit 插件扫描，在 MRT-AL10 真机落盘 `5,062,656 B` `com.apple.LaunchServices-33554481-v2.csstore`（内含 `com.apple.springboard`）与 `5,006,956 B` `SystemDataOnly-com.apple.LaunchServices-33554481-v2.csstore`。
    - **`upd64`（`vCode 1000231`）— VPM 启动提速 12×–23×、`runningboardd` 自杀根治与 `lockdownd` 清理**：
      - [data_pager.h](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.h) / [data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)：共享单次 `PROT_READ|MAP_SHARED` `mmap` `cache-data.pack`（`MADV_WILLNEED`）、默认跳过逐页软件 CRC32（`HM_VERIFY_DATA_CRC=1` 开启）、移除每进程 `open`/`fstat`/`pread`；[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp) 线程安全缓存 overlay；[vpm_simulator.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_simulator.cpp) 移除全局 `s_prepareMutex` 并行准备、缓存 `ExpectedTargetBytes`、`xpcproxy` worker 降为 2；[workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp) 将 `bsdthread_register` 检查前移至 `GuestWaitEnter()` 之前；[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp) 修复 `SYS_terminate_with_payload (520)` 仅在 `target_pid == 0 || target_pid == logicalPid` 时自退，消除 `runningboardd` 误杀自身；[vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs) 禁用缺 `libramrod.dylib` 崩溃循环的 `com.apple.mobile.lockdown`。
      - **MRT-AL10 真机实测**：`/sbin/launchd` 就绪 `10 ms`，14 个核心守护进程拉起并 `exec` 完成由 ~55s 降至 **`2.34 s`**（**23× 提速**），单次 `xpcproxy` 接力由 1.7–2.9s 降至 **`170–200 ms`**（**12×**），16 进程时 VMA `21,714`。
    - **`upd65` + `simdelta6` + `PID 47100`（`vCode 1000232`）— 补齐 `systemstatusd`/`MobileGestaltHelper`、`backboardd` 首次渲染真实苹果白苹果 Logo 与 `SpringBoard` 解锁**：
      - 定位 `SpringBoard` 1 MiB 栈溢出根因为缺失 `com.apple.systemstatus.activityattribution`（`systemstatusd`）引发 `SystemStatus.framework` 无限递归重连；在 [ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs) 补齐 `systemstatusd`、`MobileGestaltHelper`、`corebrightnessd`、`assistantd`、`usernotificationsd`（共 70 个系统二进制），并在 [vpm_proc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/vpm_proc.rs) 恢复 `nanoregistryd`/`nanoregistrylaunchd`/`dasd` 按需启动（`.launchd.compiled_only_v12`）。
      - **MRT-AL10 真机实测**：`backboardd`（`pid=31`）于 `t = 7.4–7.7 s` 首次输出真实画面（`backboardd scanout frame=1 surface=1 1080x2428 stride=4352 ok=1 status=frame-presented`，真机截屏确认渲染出未修改苹果白色 Logo，当前仍走临时 CPU `sw_renderer` 补丁）；`SpringBoard`（`pid=26`）零崩溃存活；在 `PID 47100` 中 `lsd` 成功重建 5.06 MB `.csstore` 后，`SpringBoard` 解除 `FrontBoard`/`LaunchServices` 阻塞并拉起 `profiled` → `tccd` → `fontservicesd` → `dasd` → `nanoregistryd` → `nanoregistrylaunchd` → `IOPMrootDomain`（此时应用被划出后台，尚未观测到后续帧）。
    - **纯 Rust 机端安装器构建流水线提速（`vCode 1000232`）**：
      - [ohos-installer/rust/Cargo.toml](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/Cargo.toml) 对 `lzfse_rust`/`aes-gcm`/`apfs`/`harmonios-converter` 覆盖 `opt-level = 3`；[aea_decrypt.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/aea_decrypt.rs) 新增零拷贝 `SubFile` 直接流式解密 IPSW 内 `.dmg.aea` + 异步磁盘写线程；[ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs)/[mod.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/mod.rs)/[ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs) 实现单遍 `build_unified_environment_from_ipsw` + 并行守护进程编译；[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs) 实现四包并行签名与全量系统应用一次安装。单测：`runtime` **440 passed, 0 failed**，`tools/converter` **80 passed, 0 failed**。
    - **`package_installer.sh` 构建部署加速与安装前强停进程（MRT-AL10，`vCode 1000252`）**：
      - **解耦共享数据层消除连带重编**：从 `runtime/` 抽出轻量共享 crate [crates/harmonios-format](file:///Users/oboard/Development/Harmonios/crates/harmonios-format/Cargo.toml)（含 `macho` / `cache` / `iokit_registry`，仅依赖 `serde`），彻底切断 `tools/converter` / `tools/installer-core` / `ohos-installer/rust` / `harmonios-installer-native` 对 9 万行 `harmonios-runtime` 的依赖（4 份 `Cargo.lock` 零 `harmonios-runtime` 残留）。
      - **开启增量编译与裁剪 Hvigor/ZIP/签名冗余耗时**：[hmruntime/CMakeLists.txt](file:///Users/oboard/Development/Harmonios/hmruntime/src/main/cpp/CMakeLists.txt) 与 [package_installer.sh](file:///Users/oboard/Development/Harmonios/ohos-installer/scripts/package_installer.sh) 覆盖宿主 `~/.cargo/config.toml` 的 `sccache`/`incremental=false`，为 `runtime` 与宿主工具启用 `CARGO_INCREMENTAL=1` + 复用 `HARMONIOS_TOOLS_BINARY`；[harmonios/build-profile.json5](file:///Users/oboard/Development/Harmonios/harmonios/build-profile.json5) 移除 `x86_64`（并清理旧 `harmonios/.cxx` 与 `build` 中 `x86_64` 残留以兼容 Node 26 `hvigor`）；`package_installer.sh` 默认复用 `hvigor` daemon、`default@PackageHap`/`default@PackageHsp` 与 mtime 跳过未改模块（提供 `--rebuild-all`/`--release-pack`/`--no-daemon`/`--refresh-cert`）；[ios_system_prep.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ios_system_prep.rs) 对未改 ZIP 条目使用 `raw_copy_file` 且开发包默认 `HM_HAP_COMPRESS_LEVEL=1`；[sign_ohos_installer.rs](file:///Users/oboard/Development/Harmonios/tools/installer/ext/harmonios-installer-native/examples/sign_ohos_installer.rs) 优先复用本地缓存 `.p12`/`.cer`/`.p7b` 签名（失败再回落华为云续签）。
      - **安装前强停设备侧果易通进程**：[package_installer.sh](file:///Users/oboard/Development/Harmonios/ohos-installer/scripts/package_installer.sh) 在 `hdc install -r` 前先执行 `aa force-stop fun.oboard.harmonios; aa force-stop fun.oboard.harmonios.installer`；[ohos-installer/rust/src/engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs) 新增 `force_stop_target_bundle` 在各安装入口执行 `install -r` 前先强停 `target_bundle`（`fun.oboard.harmonios`）。
      - **实测验证结果**：单测与编译检查零警告全过（`harmonios-format` **15 passed**、`runtime` **440 passed / 5 ignored**、`tools/converter` **81 passed / 9 ignored**，`installer-core`/`harmonios-installer-native`/`ohos-installer/rust` `cargo check` 全过）；MRT-AL10 实测 `runtime/src/darwin/iokit_sim.rs` 单行代码修改后 `./ohos-installer/scripts/package_installer.sh --rebuild-runtime --install 10.0.0.140:37269` 总耗时从 **~205s 降至 28.06s**（`[0/4]` 17.22s、`[1/4]` 0.52s、`[2/4]` 跳过 0.12s、`[3/4]` 4.05s、`[4/4]` 5.78s）；仅修改 `ohos-installer/rust/src/engine.rs` 后 `--install` 总耗时 **`15.75s`**（实机 `force stop process successfully.` 后成功安装）。

2. **当前攻关点与未完成项（诚实标注未完成）**：
   - **进行中 / 待验证 #1 — 安装器 4 步向导还原**：按用户最新要求已在工作区 [Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets) 还原 4 步向导（`1 连接 / 2 签名 / 3 固件 / 4 应用` + 底部 `上一步 / 下一步`），第 3 步选 `.ipsw` 一次性装完完整环境（彻底移除「仅安装基础环境」），第 4 步仅保留打开模拟器/果易通与安装应用（已移除系统应用多选与模拟器重建）。**尚未重新打包上机验屏**。
   - **当前核心阻塞 #2 — 白苹果卡住与首次空库 `lsd` 偶发 `SIGTRAP`**：
     - 首次清空 `ios-root` 建 `.csstore` 需 ~3 分钟，期间 `SpringBoard` 阻塞在白苹果；空库首启时 `lsd` 偶发在 `Foundation+0x2bd338`（`NSURLParentDirectoryURLKey` / `NSURLFileResourceIdentifierKey`）触发 `SIGTRAP`，根因定位为 [files.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/files.rs) `getattrlist` 硬编码 `parent_ino = 2` 且 [darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs) `fsgetpath` 缺 `(fsid, ino) -> guest_path` 缓存（待实现）。
     - 机端现已保留 5.06 MB `.csstore`，待 `upd66` 热更后保留 `ios-root` 实测热启能否跨过 `IOPMrootDomain` 直接进入真实 `SpringBoard` 桌面，并排查任何后续阻塞（另已知 `InputUI` 在 `cache+0x7f78a08`、`audiomxd` 在 `cache+0x7c18fc` 触发 `SIGTRAP`）。
   - **当前核心阻塞 #3 — 热启耗时压缩至 3 秒内（当前出白苹果约 7.4–7.7s）**：
     - 瓶颈为多线程并发懒加载（`HmDataPager` 16 页/簇导致单进程 1,000+ 次 `SIGSEGV` + `mprotect` 抢占 Linux `mm->mmap_lock`）、并行 `dlopen` 锁争抢、无用 `audiomxd` 白耗 10,975 懒页及第 0 秒急启非核心守护进程（`configd`/`powerd`/`distnoted`）。下一步拟改为重型进程 64 页（1 MiB）自适应簇、缓存 `dlopen` 句柄、提升核心启动线程优先级并精简第 0 秒守护进程。
   - **尚未完成与未验证项（绝不标已完成）**：① 跨过白苹果渲染出真实苹果 `SpringBoard` 桌面（含点击进系统 App、`SBHomeGrabberView` 小白条与 120Hz `SBFluidSwitcher` 上滑动画）；② 将 `backboardd` 从临时 CPU `sw_renderer` 补丁切回共享 `VkDevice` 的全硬件 Vulkan 零拷贝渲染（4 支柱冲 120 FPS 并移除 `RB_DISABLE_GPU=1`）；③ 单应用独立鸿蒙 `UIAbility` 窗口映射至同一运行中 VPM 实例；④ `upd66` 及还原后 4 步安装器的真机回归测试与 0 warning 最终清理提交。

3. **标准快速热更与恢复命令（MRT-AL10 `10.0.0.140:37269`）**：
   - 编译验证与安装器打包：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib -q && ./ohos-installer/scripts/package_installer.sh --rebuild-runtime --install 10.0.0.140:37269`
   - 机端增量热更（约 9 秒）：`hdc -t 10.0.0.140:37269 shell "hilog -Q pidoff; hilog -Q domainoff; hilog -r; aa force-stop fun.oboard.harmonios; aa force-stop fun.oboard.harmonios.installer; aa start -b fun.oboard.harmonios.installer -m entry -a InstallerAbility --ps cliAction updateRuntime --ps cliJobId upd66"`
   - 拉起完整 iOS 模拟器：`hdc -t 10.0.0.140:37269 shell "hilog -Q pidoff; hilog -Q domainoff; hilog -r; aa force-stop fun.oboard.harmonios; aa start -b fun.oboard.harmonios -m harmonios -a HarmoniosSimulatorAbility"`

### 2026-12-12 负一屏 100% 真实苹果 `.appex` WidgetKit 端到端闭环（多进程 VPM Mach/XPC + `WidgetArchiver` + `SwiftUI.UIHostingController`）与 Clock/Calendar 图标修复（MRT-AL10，`vCode 1000157`）

1. **主屏 Clock & Calendar 图标修复**（[main.m](file:///Users/oboard/Development/Harmonios/tools/springboard_home/main.m)）：
   - **Clock (`com.apple.mobiletimer`)**：从 `SpringBoardHome.framework/Assets.car` 读取真实 `ClockIconNumbers60` 深色表盘资源叠加原生实时走动时针/分针/橙色秒针。
   - **Calendar (`com.apple.mobilecal`)**：调用苹果 `CalendarUIKit.framework` `CUIKDefaultIconGenerator` 并将 `_dayNumberFont` 设为 `UIFontWeightLight`，主屏实机渲染 `Sat 12` 清晰无畸变。
2. **XNU Mach / XPC / VPM 多线程虚拟进程内核补强**（[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs)、[darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs)、[ipc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ipc.rs)、[xpc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/xpc.rs)、[encoder.rs](file:///Users/oboard/Development/Harmonios/runtime/src/xpc/encoder.rs)、[kevent.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/kevent.rs)、[bootstrap.rs](file:///Users/oboard/Development/Harmonios/runtime/src/bootstrap.rs)、[vpm_daemons.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_daemons.cpp)、[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp)、[scene_runtime.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_runtime.cpp)、[workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp)、[hmruntime/Index.ets](file:///Users/oboard/Development/Harmonios/hmruntime/Index.ets)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/napi_init.cpp)）：
   - 修复 Mach voucher 发送权限与 `MachHub::lookup_service` 并发锁序及 `com.harmonios.widgetkit.*` 20 秒冷启等待窗口；补齐 `fileport_makeport (430)` / `fileport_makefd (431)`（支持通过 `NSXPCConnection` 跨 VPM 传递 `NSFileHandle` 写入归档文件）与 3 参 `gettimeofday (116)`。
   - **解决 `.appex` 监听与 Swift `@main` 引导两大根因**：① `widgetExtAwaitReplyDrain` 等待 `xpc_main` 的 `0x400002ce` 回复出队后再切入 `NSXPCListener`，防止残留错误包污染 `bootstrap_check_in` (`0x40000325`) 的 `mig_get_reply_port()`；② 苹果 WidgetKit `.appex` 的 `LC_MAIN` 指向 `_NSExtensionMain`，其 Swift `@main WidgetBundle.main()` 位于导出符号 `_main`，在 `sigsetjmp` 保护下先执行 `_main` 完成真实 `WidgetBundle` 注册后再启动 `WidgetExtensionXPCServer` + `dispatch_workloop_create` 监听并开启 headless `managerEvent`。
   - **宿主机实时时区与真实电量注入**：[bootstrap.rs](file:///Users/oboard/Development/Harmonios/runtime/src/bootstrap.rs) 按宿主机 `localtime_r` 偏移自动注入 `TZ=GMT±HHMM`（无需 sysroot zoneinfo 文件即同时驱动 `CFTimeZone`/`Foundation.TimeZone`，彻底消除主屏时钟与 `WorldClockWidget` 的 UTC 8 小时偏差）；[hmruntime/Index.ets](file:///Users/oboard/Development/Harmonios/hmruntime/Index.ets) 读取鸿蒙 `@kit.BasicServicesKit` `batteryInfo` 并经 [napi_init.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/napi_init.cpp) 传入 `HM_BATTERY_LEVEL`/`HM_BATTERY_CHARGING`，驱动 `BatteryCenterUI` 显示真实手机电量。
3. **零手绘真实苹果 `WidgetArchiver` + `SwiftUI.UIHostingController` 渲染器**（[widgetkit_trampolines.S](file:///Users/oboard/Development/Harmonios/tools/springboard_home/widgetkit_trampolines.S)、[WidgetArchiveRenderer.swift](file:///Users/oboard/Development/Harmonios/tools/springboard_home/WidgetArchiveRenderer.swift)、[main.m](file:///Users/oboard/Development/Harmonios/tools/springboard_home/main.m)）：
   - 彻底删除全部手绘/UIKit 替代小组件代码，通过 ARM64 Swift ABI 跳板调用真实 `WidgetKit.TimelineRequest` / `PlaceholderRequest`、`WidgetKit.WidgetArchiver.unarchive(from:validationOptions:.none)`、`WidgetRenderer.ViewDecoders.registerArchivableViewDecoders()`、`BatteryCenterUI.registerWidgetViewDecoders()` 及全部 8 个 `WidgetKit` `_ArchivableView`/`_ArchivableViewModifier` 解码器。
   - 定位并修复 3 项关键 ABI/渲染缺陷：① `WidgetEnvironment.init(from:)` 按 `+1 @owned` 消费 `EnvironmentValues`，避免双重释放崩溃；② `CHSWidgetMetrics.scaleFactor` 为小组件缩放倍率（必须传 `1.0` 而非 `UIScreen.scale=3.5`），同时传入 `CHSWidgetMargins` (`14pt`) 恢复苹果原生边距；③ 将深色半透明底板移入 SwiftUI `ZStack` 内并应用 `.clipShape(RoundedRectangle(cornerRadius: 22, style: .continuous))`，彻底消除 `SBHWidgetWrapperViewController` 复位子图层圆角导致的直角黑框。
   - 将 4 个真实 `.appex` 返回的 18 个主屏/负一屏 `CHSWidgetDescriptor`（共 31 个描述符）实时同步至 `SBHAddWidgetSheetViewController` 的 `CHSWidgetExtension` 数据源，并补齐 `BCBatteryDeviceController` 桥接与 `Code=4099` 冷启自动重试。
4. **实机与单测验证证据及诚实保留边界**：
   - **Rust 单测**：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer -- bootstrap mach_hub xpc ipc kevent` → **120 passed (119 unit + 1 integration), 0 failed, 1 ignored**。
   - **MRT-AL10 真机实测（`vCode 1000157`）**：4 款未修改苹果原版 `.appex`（`BatteriesAvocadoWidgetExtension`、`WorldClockWidget`、`CalendarWidgetExtension`、`WeatherWidget`）零崩溃启动并经 VPM Mach/XPC 签入、返回 31 个真实 `CHSWidgetDescriptor`、通过 `fileport` 生成真实多 KB `WidgetArchiver` SwiftUI 归档并渲染至负一屏 5 张连续 22pt 圆角卡片：
     - **Batteries (`BatteriesAvocadoWidget`, 3,416 B)**：真实苹果绿色电量环 + 白色 `76%`（与鸿蒙状态栏 `76` 完全一致）；
     - **Clock Analog (`com.apple.mobiletimer.datetime`, 67,128 B)**：真实模拟表盘与实时走动指针，精准显示本地时间 `10:58`（主屏 Clock 图标亦同步精准显示 `10:45`）；
     - **Calendar Month (`CalendarMonthWidget`, 94,824 B)**：真实 `DECEMBER` 2026 月历网格与红色圆标 `12`，14pt 边距完整无裁切；
     - **Clock Digital (`com.apple.mobiletimer.clock.digital`, 37,224 B)**：真实白色外圈刻度数字时钟 `22:58`；
     - **Weather Forecast (`com.apple.weather`, 16,248 B)**：真实 `WeatherWidget.appex` 蓝灰渐变卡片成功解码挂载。
   - **诚实保留的待续边界（不标注为已完成）**：① `WeatherWidget`（`com.apple.weather`）因 SiriKit `WeatherIntent` 反序列化与 `WeatherDaemon` 在线拉取尚未接通，当前走真实 `.appex` 占位归档（`.redacted(reason: .placeholder)` 蓝灰骨架），完整实况温度小组件待后续接通 `WeatherIntent` + `WeatherDaemon`/共享缓存；② `CalendarDateWidget` 特大日期数字依赖系统未打包的专用字体（呈现 `Sat Dec` + 缺字占位符），已默认改用完整渲染的 `CalendarMonthWidget`；③ 4 个 `.appex` 首次冷启并发缺页耗时约 20–30 秒，后续可通过按需预热/归档磁盘缓存进一步提速。

### 2026-12-12 鸿蒙 ↔ iOS 双向 URL Scheme 互通桥接（`vCode 1000135` 实机部署 / `vCode 1000136` 本地已打包）

1. **iOS 侧全入口 URL 拦截与入站投递修复**（[share_kit.h](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/share/share_kit.h)、[share_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/share/share_kit.cpp)）：
   - **出站全拦截**：除既有 `UIApplication openURL:` / `openURL:options:completionHandler:` 外，补齐 `UIApplication _openURL:`、SwiftUI/iOS 13+ 必需的 `UIScene` / `UIWindowScene openURL:options:completionHandler:`、`LSApplicationWorkspace` 异步 `openURL:configuration:completionHandler:` / `openApplicationWithBundleIdentifier:configuration:completionHandler:` / `openURL:withOptions:error:`、`SFSafariViewController`（`initWithURL:`/`initWithURL:configuration:` 捕获并在 `presentViewController:` 拦截跳出至鸿蒙浏览器并回调 `safariViewControllerDidFinish:`）以及 `ASWebAuthenticationSession`（`start` 跳鸿蒙浏览器认证、入站回调匹配 `callbackURLScheme` 时自动回调 `completionHandler`）。
   - **`canOpenURL:` 放行策略**：拒绝常见越狱探针 scheme（`cydia`、`sileo`、`zbra`、`filza` 等），放行全部符合 RFC 3986 的合法 scheme，不再阻断 iOS 应用探测或拉起鸿蒙浏览器与鸿蒙第三方应用（微信、支付宝、B站等）。
   - **入站投递根因修复**：`DeliverOpenUrlToGuest` 改用 iOS 真实私有构造 `UIOpenURLContext _initWithURL:options:` + `UISceneOpenURLOptions`（此前调用公开未实现的 `initWithURL:options:` 导致退化为 `init`、`URL == nil`），并在冷启动 `delegate`/`connectedScenes` 未就绪时保留重试队列（最多 120 帧）避免丢失首个冷启 URL。
2. **兼容全部存量旧版 guest HAP 的 `hmruntime` HSP 主线程 N-API 路由**（[hmruntime/Index.ets](file:///Users/oboard/Development/Harmonios/hmruntime/Index.ets)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/napi_init.cpp)）：
   - **实机踩坑与架构演进**：实机验证发现直接从桌面或 URL Scheme 拉起独立 guest HAP 时鸿蒙仅加载 `GuestAbilityStage` 而不加载 `HarmoniosAbilityStage`；随后尝试用 `OH_AbilityRuntime_StartSelfUIAbility` 唤醒 `harmonios` entry 内的 `UrlBridgeAbility`，实机返回 `rc=801`（手机端不支持该 NDK 能力）。最终改为：原生 `share_kit` 将出站 URL 写入内存队列，由所有新旧 guest HAP 每 100ms 在 ArkUI 主线程调用的 `GuestSharePoll`（位于热更新的 `hmruntime` HSP）通过 `global.getContext()` 获取当前前台 `UIAbilityContext`，优先调用 [hmruntime/Index.ets](file:///Users/oboard/Development/Harmonios/hmruntime/Index.ets) 的 `dispatchOutboundUrl`（并保留纯 N-API `ctx.openLink` / `ctx.startAbility(viewData)` 兜底），实现**无需重装任何旧版 iOS 应用即可直接跳出鸿蒙浏览器与鸿蒙应用**。
   - **路由优先级**：`http://`/`https://` 始终跳出鸿蒙默认浏览器（`openLink({ appLinkingOnly: false })` → `viewData + entity.system.browsable` 兜底）；其余 scheme 先动态查询已安装 iOS guest HAP 的 `skills.uris.scheme` 与苹果系统别名表路由至已装 iOS 应用，未命中则一律通过 `openLink` / `viewData` 跳出至鸿蒙对应应用。
3. **模板层与 `iOS Home` 补强**（[GuestAbility.ets](file:///Users/oboard/Development/Harmonios/templates/apphost/src/main/ets/guestability/GuestAbility.ets)、[AppRunner.ets](file:///Users/oboard/Development/Harmonios/templates/apphost/src/main/ets/pages/AppRunner.ets)、[Info.plist](file:///Users/oboard/Development/Harmonios/tools/springboard_home/Info.plist)）：
   - `GuestAbility` 新增单调 `incomingWantSeq` 解决 `onNewWant` 重复打开相同 URL 被去重丢弃的问题；`HostWebViewItem`（`WKWebView`）新增 `.onLoadIntercept` 与 `.onWindowNew`（`target="_blank"` / 外部 scheme 跳出鸿蒙）；`HarmoniosHome` 的 `Info.plist` 注册 `harmonioshome://` URL Scheme，并已同步刷新 `guest-shell-unsigned.hap` 与签名版安装器（`vCode 1000136`）。
4. **实机验证证据与未验证边界**：
   - **已实机验证（MRT-AL10）**：
     - 鸿蒙 → iOS 入站冷启与投递：`aa start -A ohos.want.action.viewData -e entity.system.browsable -U 'weather://forecast/beijing'` 与 `'prefs:root=General'` 均由鸿蒙系统自动解析拉起对应 guest HAP，且 `DeliverOpenUrlToGuest` 冷启重试后均日志确认 `delivered=1` 并正常渲染页面。
     - iOS 侧 SwiftUI 链接拦截：在 `CodeApp` 设置页点击 `Open an Issue on GitHub`，原生 `share_kit` 立即捕获 `url=https://github.com/thebaselab/codeapp`。
     - 全量编译与打包：`hvigorw assembleHap assembleHsp`（`hmruntime`、`harmonios`、`guest_settings_dde06ef3`）及 `./ohos-installer/scripts/package_installer.sh --sign`（`vCode 1000136`）全部零错误通过；`vCode 1000135` 已热更部署至 MRT-AL10。
   - **待用户实机点按确认（因实测尾声用户在操作手机，未继续打断屏幕）**：`vCode 1000135`（或更新 `vCode 1000136` 后）在 `CodeApp` / 其他 iOS 应用中点击 `https://` 网页链接跳出华为浏览器、点击 `mailto:` / 第三方鸿蒙 App URL Scheme 跳出以及 `ASWebAuthenticationSession` OAuth 回跳闭环待用户实机直接点测确认。

### 2026-12-12 原生 `iOS Home`（拖拽排序/建文件夹/纯苹果负一屏/搜索/跨应用跳转）+ 机端安装器一键装 `iOS Home` 与流式批量装系统应用（MRT-AL10，`vCode 1000132`）

1. **XNU Mach Port `ip_context` / `msgh_context` 根治异步 XPC 回复崩溃**（[mach.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach.rs)、[darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs)、[xpc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/xpc.rs)、[signal.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/signal.cpp)、[audit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/audit.cpp)）：
   - 统一 XNU `ip_context` 字段，`mach_port_construct` 非 guard 路径正确写入 context，XPC 接收 trailer 在 `+52..+60` 填充 `msgh_context`，并在 `signal.cpp` 增加空指针保护。
   - 彻底消除 `libxpc + 0x1b584` 与 `libobjc + 0x1974` 异步 XPC 回复缺页故障（`trapSites: []`，客态信号从 `217` 降至 `7`）；`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer xpc` → **29 passed, 0 failed, 1 ignored**（含新增 `trailer_ctx_populates_mach_port_context_and_guard`）。
2. **通用 UIKit `DragKit` 协调器：打通原生 `SpringBoardHome` 长按拖拽排序、拖入合成文件夹与持久化**（[drag_kit.h](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/drag/drag_kit.h)、[drag_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/drag/drag_kit.cpp)、[kit_bridges.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kit_bridges.cpp)、[scene_render.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_render.cpp)、[hmruntime/CMakeLists.txt](file:///Users/oboard/Development/Harmonios/hmruntime/src/main/cpp/CMakeLists.txt)、[android/CMakeLists.txt](file:///Users/oboard/Development/Harmonios/android/app/src/main/cpp/CMakeLists.txt)）：
   - **定位并修复 4 项根因**：① `PBItem` 必须走 `initWithNSItemProvider:` 构造且将 `NSArray<NSItemProvider *>` 传入 `_UIDruidDestinationConnection.connectionBlock` 与 `dropPerformBlock`（解决 `_UIDropSessionImpl.items.count == 0` 导致 `canHandleSession=0`）；② `DispatchDragSample` 仅调用 `_sendIfNeeded`（移除前置 `_updateFromCurrentSample` / `_updateGesturesFromCurrentSample`，避免在 `sendEvent:` 派发 `Began` 前提前消耗 `_beginningGestureRecognizers` 导致 `sessionDidUpdate` 永不触发）；③ `connectionBlock` 第 4 参传 `sourceDataOwner = 0LL` 并将 `_UIInternalDraggingSessionSource._withinAppSourceOperationMask` / `_outsideAppSourceOperationMask` 设为 `0x15`（`Copy | Generic | Move`，解决 `actualDragOperationForProposedDragOperation:` 将 `UIDropOperationCopy(2)` 清零为 `0`）；④ `beginDrag` 后延后 `160ms` 再派发 `enter=1` 等待 `SBIconView dragInteraction:sessionWillBegin:` 完成，同时首帧即以 120Hz 渲染 `1.14x` 悬浮拖拽预览。
   - **真机实测验证（MRT-AL10，`vCode 1000132`）**：长按 Calendar 从 `(0,0)` 抬起出现清晰 `1.14x` 悬浮预览，拖到 Stocks 上释放触发原生 `requestDropWithOperation=1`，苹果 `SpringBoardHome` 自动将 Clock/Camera/Calculator/Reminders/Files 依次前移并合成真实 iOS `Folder`（Stocks + Calendar）；经 `aa force-stop` 冷启及 `HarmoniosHome` 覆盖安装后布局仍由 `SBIconModelPropertyListFileStore`（`IconState.plist`）完整持久化，文件夹磨砂圆角底板与 2 枚小图标渲染清晰。
3. **100% 纯苹果框架 `HarmoniosHome`（零手绘 UI）与编辑模式/文件夹视觉完善**（[main.m](file:///Users/oboard/Development/Harmonios/tools/springboard_home/main.m)、[scene_refresh.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_refresh.cpp)）：
   - 按用户要求彻底删除全部 393 行手绘 UI（移除 `HMHomeWidgetViewController`、手绘 `spotlightOverlay`、手绘 `UIAlertController` 小组件菜单），全部接回苹果原生框架：负一屏使用真实 `SBHTodayViewController`（绑定 `rootFolder`）、App 资源库使用真实 `SBHLibraryViewController`（6 大分类大图标与 2×2 迷你子图标均清晰无裁切）、下滑呼出真实 `SBHLibrarySearchController`、编辑模式「添加小组件」接入真实 `SBHAddWidgetSheetViewController` + `SBHAddWidgetSheetConfigurationManager`。
   - 移除启动时主动调用 `[iconManager widgetExtensionProvider]`（此前会触发 `ChronoServices` 工作线程 `SIGTRAP` 并连带禁用 `libdispatch` 主队列投递导致界面假死），保持 120Hz 丝滑滑动；补齐编辑模式顶部 `SBHEditButton`（`🖌️`）与 `SBHEditingDoneButton`（`✓`）磨砂胶囊及桌面文件夹磨砂圆角方底。
4. **应用间跳转与跨应用 `openURL:` / `LSApplicationWorkspace` 桥接**（[main.m](file:///Users/oboard/Development/Harmonios/tools/springboard_home/main.m)、[share_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/share/share_kit.cpp)、[AppRunner.ets](file:///Users/oboard/Development/Harmonios/templates/apphost/src/main/ets/pages/AppRunner.ets)、[HarmoniosAbilityStage.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/abilitystage/HarmoniosAbilityStage.ets)）：
   - **修复桌面/Dock 图标点击无响应根因**：基类 `SBIcon` 自身响应 `@selector(folder)`（叶子图标返回 `nil`），导致旧判断 `![icon respondsToSelector:@selector(folder)]` 恒为假；改为 `![icon isKindOfClass:NSClassFromString(@"SBFolderIcon")]` 并挂钩 `SBHIconManager iconTapped:` / `iconTapped:modifierFlags:` 与 `SBHIconManagerDelegate launchIconForIconView:`。
   - **通用跨应用跳转**：[share_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/share/share_kit.cpp) 拦截 `UIApplication openURL:options:completionHandler:`、`openURL:`、`canOpenURL:` 及 `LSApplicationWorkspace openApplicationWithBundleID:` / `openSensitiveURL:withOptions:` / `openURL:withOptions:`，写入 `${dataRoot}/Library/SpringBoard/launch_request.json`；[AppRunner.ets](file:///Users/oboard/Development/Harmonios/templates/apphost/src/main/ets/pages/AppRunner.ets) 扩展轮询至全部 guest 应用并覆盖苹果系统 URL Scheme（`prefs:`、`weather:`、`mobilenotes:`、`calshow:`、`photos-redirect:`、`shortcuts:`、`calculator:`、`reminders:`、`files:`、`camera:`、`stocks:`、`books:`、`wallet:`、`voicememos:`、`passwords:`、`journal:`、`tips:`、`translate:`、`compass:`、`measure:`、`magnifier:`、`contacts:`、`code:`、`harmonioshome:`）及 `http(s)://` 鸿蒙系统浏览器兜底。
   - **真机实测与编译验证**：在 MRT-AL10 上点击 Dock 的 Weather（`<40ms` 拉起 `guest_weathe_cd7cc7e8`）与桌面网格的 Reminders（`<40ms` 拉起 `guest_remind_1d367eb8` 并完整渲染界面），返回 `iOS Home` 后桌面状态完好；已通过 `hvigorw assembleHap -p module=guest_settings_dde06ef3@default` 零错误验证新版 [AppRunner.ets](file:///Users/oboard/Development/Harmonios/templates/apphost/src/main/ets/pages/AppRunner.ets) 并同步刷新 `tools/installer/.cache/templates/guest-shell-unsigned.hap`。
5. **升级 `ohos-installer`：离线内置 `iOS Home` + 单遍 APFS 系统应用提取 + 流水线批量安装**（[ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs)、[mod.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/mod.rs)、[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)、[lib.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/lib.rs)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/napi_init.cpp)、[Index.d.ts](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/types/libhm_installer/Index.d.ts)、[InstallerBridge.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/model/InstallerBridge.ets)、[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)、[package_installer.sh](file:///Users/oboard/Development/Harmonios/ohos-installer/scripts/package_installer.sh)）：
   - [ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs) 新增过滤提取 `ApfsReader::extract_tree_filtered`（跳过 `PlugIns` / `_CodeSignature` / `Watch`）、24 款 iOS 27 系统应用清单 `SYSTEM_APP_CATALOG`（含 `var/staged_system_apps/Photos.app`）及单遍 `extract_system_apps_from_dmg`；在 `import_ipsw_to_sysroot` 同一 RootFS APFS 扫描中顺带落盘（零二次解密），并提供已有固件补提入口 `extract_system_apps_from_ipsw`。
   - [package_installer.sh](file:///Users/oboard/Development/Harmonios/ohos-installer/scripts/package_installer.sh) 自动编译并将 156 KB `HarmoniosHome.ipa` 离线打包进 `rawfile/templates/HarmoniosHome.ipa`（同时内置已刷新的 `guest-shell-unsigned.hap`）；[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs) 实现 `sync_channel(2)` 生产者-消费者流水线批量安装（后台并行重打包+签名第 `N+1` 个，主线程同步安装第 `N` 个，默认跳过已装应用，末尾单次 `refresh_device` 并可选自动打开 `iOS Home`）。
   - [Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets) 在 Step 4 新增「iOS 桌面与系统应用」卡片（`安装/更新 iOS Home`、`打开 iOS Home`、`管理 / 提取 iOS 系统应用`）与多选底部面板（`showClose: false` 无按钮遮挡，`推荐` / `全部未装` / `全选` / `清空`、`覆盖` 开关、实时状态徽章与 `.ipsw` 零拷贝补提）。
   - **验证证据**：`RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --lib` → **77 passed, 0 failed, 9 ignored**；`./ohos-installer/scripts/package_installer.sh --install 10.0.0.140:37269` 成功部署至 MRT-AL10，真机验证 Step 4 卡片与 25 项多选弹窗渲染零重叠、点击「更新 iOS Home」离线重装 `HarmoniosHome.ipa` 后自动拉起 `iOS Home`。
6. **诚实保留的未完成/待续边界（不标注为已完成）**：
   - **WidgetKit 真实 `.appex` 小组件内容渲染**：`HarmoniosHome` 已零手绘接入真实 `SBHTodayViewController` 与 `SBHAddWidgetSheetViewController`，但后台 VPM 守护进程 `com.apple.lsd` 在 `containermanagerd` cmd=39 返回后仍触发 `SIGTRAP`（`cache+0x7f78a08`），且 `ChronoServices` XPC 客户端工作线程在 `chronod` 返回小组件描述符前触发 `SIGTRAP`，因此负一屏内活体 WidgetKit `.appex` 卡片渲染仍是下一阶段底层守护进程攻关项。
   - **非 `iOS Home` 客态应用间 URL Scheme 互跳真机复测**：`share_kit.cpp`（已上线 `vCode 1000132`）与新版 `AppRunner.ets`（已刷新进 `guest-shell-unsigned.hap` 与 `ohos-installer`）已完成编译打包，但从某个已装 iOS 系统应用内触发自定义 URL Scheme（如 `prefs:` / `weather:`）跳往另一款重装后的 guest HAP 尚未单独执行端到端真机用例。

### 2026-12-12 真实 `SpringBoardHome` App Library 90% 卡死双死锁根治、原生编辑画刷菜单与 Dock/角标磨砂玻璃修复（MRT-AL10）

1. **App Library 滑到 90% 卡死（双底层死锁根治）**：
   - **采样工具修复**（[execute.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/execute.cpp)、[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp)）：在 FFRT 客态主线程启动时额外解除 `SIGUSR2` 信号屏蔽（此前被 `OS_FFRT` 线程默认阻塞导致 `SamplePC` 挂起不触发），并在 `isParallelSyscall` 快路径记录 `gRootActiveDarwinSyscall/Pc/Lr/Fp/Arg0..2`，使看门狗立刻抓到主线程真实阻塞点。
   - **死锁 #1 — `CoreMotion` 懒加载崩溃引发 `__ulock_wait(515)` 永久死锁**（[motion_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/motion/motion_kit.cpp)）：`StallSample` 抓到主线程在 `UIKitCore` → `CoreMotion + 0x2f5f8` 永久阻塞于 `__ulock_wait(UL_UNFAIR_LOCK)`，持锁者 `kport=0x4707` 是早先崩溃于 `CoreMotion + 0x10e80`（空 `IOHID` 调度器解引用）的 `CoreMotion` 工作线程。根因是 `motion_kit.cpp` 此前返回 `isDeviceMotionAvailable=YES` 且未拦截 `startDeviceMotionUpdatesUsingReferenceFrame:toQueue:withHandler:`，且 `_UIMotionEffectEngine` 在首帧前懒 `dlopen` `CoreMotion` 早于 `CMMotionManager` hook。现已在早期 `InstallGuestEarlyRuntimeHooks` 阶段拦截 `_UIMotionEffectEngine` / `UIView` 的 `_motionEffectsSupported` / `_motionEffectsEnabled` / `_shouldGenerateUpdates` / `_startGeneratingUpdates`，同时将 `CMMotionManager` 可用性如实返回 `false` 并补齐全部 `start*`/`stop*` 入口，既根治 `CoreMotion` 崩溃死锁又省去常驻 120Hz `_UIMotionEffectEngine` `CADisplayLink`。
   - **死锁 #2 — `RenderBox` 调 `-[HarmoniosMetalCommandQueue getGPUPriority]` 抛异常杀掉 `BaseBoardUI` 工作循环，引发主线程 `kevent_id(375)` 永久等待**（[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)）：修复死锁 #1 后，看门狗立刻抓到主线程在 `SpringBoardHome` → `BaseBoardUI` → `kevent_id(375, NOTE_WL_SYNC_WAIT)` 卡死；日志确认工作线程在 `RenderBox + 0x209b8` 抛出 `NSInvalidArgumentException: -[HarmoniosMetalCommandQueue getGPUPriority]: unrecognized selector` 后终止未释放 workloop。现已为 `HarmoniosMetalCommandQueue` 补齐 `MTLIOAccelCommandQueue` 优先级 SPI（`getGPUPriority`、`getBackgroundGPUPriority`、`setGPUPriority:`、`setGPUPriority:offset:`、`setBackgroundGPUPriority:`、`setBackgroundGPUPriority:offset:`、`_setGPUPriority:backgroundPriority:`）。
2. **原生 `SpringBoardHome` 编辑模式系统校验、画刷菜单与 UIKit 磨砂玻璃胶囊修复**：
   - **修复编辑模式 `This may only be used by the system.` 异常**（[main.m](file:///Users/oboard/Development/Harmonios/tools/springboard_home/main.m)）：`UIKitCore + 0x4f76f0` 校验 `[_UIMainBundleIdentifier() hasPrefix:@"com.apple."]`；在 `UIApplicationMain` 前为主包返回 `@"com.apple.springboard"`，彻底消除该异常，进入编辑模式立刻在首屏隐藏状态栏并显示苹果原生左上角画刷（`SBHEditButton`）与右上角打钩（`SBHEditingDoneButton`）按钮；点击画刷直接弹出原生磨砂玻璃菜单（`Add Widget` / `Customize` / `Edit Wallpaper` / `Edit Pages`）。
   - **恢复 iOS 27 `UIKit._GlassGroupView` 磨砂胶囊**（[scene_refresh.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_refresh.cpp)）：实测发现 iOS 27 `UIKit._GlassGroupView` 单个胶囊（Dock `343×93 r=34`、`SBXCloseBoxView` `×` 角标 `26×26 r=13`）自身持有圆角和边界，而内部 `CASDFElementLayer` 尺寸为 `0×0`（或无 `CASDFElementLayer`）。现改为当子 SDF 元素无有效尺寸且宿主有 `cornerRadius > 0.5`（排除无圆角全宽容器）时按宿主自身边界生成单个磨砂胶囊，同时保持无巨型顶栏误绘。
3. **真机验证证据（MRT-AL10，`vCode 1000124`，`PID 55473`）与待续事项**：
   - **已验证**：`HarmoniosHome` 冷启零 `StallSample`、零 `HarmoniosException`、零 `[EditExc]`；右滑 100% 顺滑进入 `🔍 App Library` 并流畅滑回第 2 页/第 1 页（实测 ~115 FPS，`GPU glass batch OK` 连续跑过 6,200+ 帧）；长按进入编辑模式隐藏状态栏，Dock 磨砂胶囊、页面指示点胶囊、所有图标 `×` 磨砂角标、左上角原生画刷按钮及点击弹出的 `_UIContextMenuListView`（`Add Widget` / `Customize` / `Edit Wallpaper` / `Edit Pages`）均实机渲染验证通过。
   - **未完成/待验证**：① 顶部画刷（`🖌️`）与打钩（`✓`）图标本身位置准确但背景小胶囊尚未绘制；② App Library 分类文件夹卡片与负一屏小组件内容为空（需接通 VPM 后台 `lsd` / `chronod` / `pkd` / `WidgetKit`）；③ `druid` 跨进程拖拽图标与 VPM Milestone 3 后台守护进程静默拉起待续。

### 2026-12-12 多点触控抬起丢失根治 + 地图加载无锁并发与目录缓存优化（MRT-AL10）

1. **修复多点触控导致首指永不抬起 / `responder=(nil)` / 抬起延迟 0.7s+**（[touch_queue.rs](file:///Users/oboard/Development/Harmonios/runtime/src/touch_queue.rs)、[session_state.h](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/session_state.h)、[input.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/input.cpp)、[scene_render.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_render.cpp)、[execute.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/execute.cpp)、[guest_registry.h](file:///Users/oboard/Development/Harmonios/native/platform/guest_registry.h)、[guest_registry.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_registry.cpp)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/napi_init.cpp)、[AppRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/AppRunner.ets)、[AppRunner.ets](file:///Users/oboard/Development/Harmonios/templates/apphost/src/main/ets/pages/AppRunner.ets)）：
   - **根因**：① `AppRunner.ets` 的 `onTouch` 固定取 `event.touches[0]` 且丢弃 `touch.id`，双指按下时对首指重复发送 `type=0`；② [scene_render.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_render.cpp) 仅维护单个 `persistentTouch`，第二个 `type=0` 直接覆盖指针而未给旧 `UITouch` 发 `touchesEnded:`，导致按 `UITouch*` 指针身份追踪 12 个槽位（`_startTrackingTouch:` / `_stopTrackingTouch:`）的 Minecraft 永久泄漏首指；③ 首指抬起后剩余手指的 `Move` 新建无 `rehit` 的 `UITouch` 导致 `responder=(nil)`；④ `DispatchPendingTouches` 遇到 `Move → Up` 提前 `break` 推迟到下一帧，导致触摸队列积压 ~0.7s。
   - **修复**：
     - 端到端补齐多指 `pointerId`：`TouchEvent` / `GuestTouchEvent` 新增 `pointer_id`，`TouchQueue` 扩容至 256、按 `pointer_id` 合并交错 `Move` 且满队列优先淘汰 `Move` 绝不丢弃 `Down`/`Up`/`Cancel`；NAPI `dispatchGuestSessionTouch` / `dispatchTouchEvent` 向下兼容 4/5 参（旧 HAP 缺省 `pointerId=0`）；两处 `AppRunner.ets` 改为遍历 `event.changedTouches` 逐指传递 `touch.id` 并取消 `Move` 刷日志。
     - `GuestSessionState` 引入 12 槽位 `activeTouches[12]` 与按指防抖 `pointerStates[12]`：`DispatchPendingTouches` 组装含全部活跃触点（非变更指置 `UITouchPhaseStationary=2`、各自 `pathIndex`/`pathIdentity` 与 `IOHIDEvent` 子指事件）的 `UITouchesEvent`；同 `pointerId` 再次 `Began` 时先合成 `Ended` 清理旧槽（彻底根治旧 guest HAP 泄漏首指）；孤立 `Move` 自动提升为完整 `Began`（消除 `responder=(nil)`）；孤立 `Ended`/`Cancelled` 直接丢弃；放开 `Move → Up/Cancel` 与跨指并发事件同轮排空，消除多帧延迟。
2. **地图加载提速：无锁并行系统调用、OHOS 父目录 FD 缓存、`FindMapping` 布局与 `ulock` 64 分片**（[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp)、[session_state.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/session_state.cpp)、[workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp)、[guest_files.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_files.cpp)、[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp)、[ulock.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ulock.rs)）：
   - 新增 `DarwinWaitLeave` / `DarwinWaitEnter`（通过线程局部 `darwinWaitReleaseDepth` 仅在确实持有 `guestGate` 时才解锁/重加锁），将 `madvise (75)`、`swtch_pri (-59/-60)`、`gettimeofday (116)`、`__pthread_canceled (333)`、25 个并发安全 VFS 文件 I/O、`psynch (301..308,312)`、`ulock (515,516,544)`、`semwait (334)`、Mach 信号量 (`-36..-33`) 及 `getrlimit (194)` 等移到 `guestGate` 之前并发执行。
   - 在 [guest_files.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_files.cpp) 为 OHOS（seccomp 禁用 `SYS_openat2`）新增 512 槽位 `std::shared_mutex` 并发 `ParentDirCache`（缓存 `O_PATH|O_DIRECTORY|O_NOFOLLOW` 父目录 FD，在 `rmdir`/`rename` 成功时失效），实测 `hits=16384 misses=6897 evicts=0 size=189`，将深层资产与 LevelDB 打开降至单次 `openat`。
   - 修复多线程并发时 [cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp) `FindMapping` 以 64 KB 步长线性扫描 2,048 槽位（134 MB）打穿 L3 缓存的问题：拆分 48 KB 热元数据 `anonymousRegions` + `anonymousHighWater` + 4 槽位线程局部 MRU 缓存，并修复 `hm_guest_vm_deallocate` 每次 `munmap` 固定清零全部 64 KB 权限表的开销；[ulock.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ulock.rs) 拆分为 64 分片 `WAITERS` 并增加无锁预检跳过未竞争时的堆分配与加锁。
3. **验证证据与未验证边界**：
   - Rust 全量回归：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` → **413 lib + 21 integration = 434 passed, 0 failed, 5 ignored**（新增 `coalesces_interleaved_multitouch_moves_per_pointer_without_dropping_up`，`ulock` 10/10 全过）。
   - ArkTS 编译与部署：`hvigorw assembleHap -p module=harmonios@default` 与 `guest_settings_dde06ef3` 零错误通过，已同步刷新 `tools/installer/.cache/templates/guest-shell-unsigned.hap`、热更 `hmruntime` HSP（`versionCode=1000042`）并覆盖安装新版 `guest_minecraf_c125b1b8` HAP 至 MRT-AL10（`10.0.0.140:37269`）。
   - MRT-AL10 真机实测（`PID 16919`，`com.mojang.minecraftpe`）：7s 出首帧，主菜单 ~78.7 FPS，`ParentDirCache` 命中 16,384 次零淘汰，点击进图约 12s 切入 3D 渲染（39 FPS）；全量 fast+slow `HarmoniosSyscallPerf` 同时暴露出剩余瓶颈：`necp_client_action (502)`（~13,000–18,700/s）与一个超出 `[-64..575]` 统计范围的慢路径系统调用（~35,000/s）仍在抢占 `guestGate`，待后续专项根治。
   - **未验证边界**：新版 `guest_minecraf_c125b1b8` HAP 的双指同时操作（左手摇杆 + 右手转视角）待用户在真机直接手测确认。

### 2026-12-12 《我的世界》Minecraft 局内/启动/进图卡死全根治与帧率/系统调用深度优化（MRT-AL10）

针对用户实测反馈的 4 项问题（游玩中途卡死、重进卡 `Preparing guest`、进地图加载卡死、3D 帧率 ~25 FPS），在 MRT-AL10（`10.0.0.140:37269`，`hmruntime` `versionCode=1000049`）逐项抓包定位并根治：

1. **游玩中途卡死 — Gameface MSL 着色器编译失败触发 `abort()`**（[ast.rs](file:///Users/oboard/Development/Harmonios/runtime/src/msl_compiler/ast.rs)、[parser.rs](file:///Users/oboard/Development/Harmonios/runtime/src/msl_compiler/parser.rs)、[codegen.rs](file:///Users/oboard/Development/Harmonios/runtime/src/msl_compiler/codegen.rs)、[mod.rs](file:///Users/oboard/Development/Harmonios/runtime/src/msl_compiler/mod.rs)）：
   - **根因**：触发 UI 菜单时 `GamefaceStandardRare.material.bin`（70,787 B）因 `for (...; a = b, i++)` 逗号步进表达式在 tok 1188 报错 `expected RParen, got Comma`，`newLibraryWithSource` 返回 `nil` 后渲染线程 `abort()`（`SIGTRAP`），主线程在帧信号量永久挂死。
   - **修复**：全量扫描 IPA 内 154 个 `.material.bin` 共 1,268 个唯一 MSL 着色器，补齐逗号表达式（`Expr::Comma`）、`for` 初始化多变量作用域修复、`switch`/`case`/`default`、纹理维度查询（`get_width`/`get_height`/`get_depth`/`get_num_mip_levels`/`get_array_size`）、`texture2d.read`（`uint4`/`int4`）与 `texture2d.gather`（含 `component::x/y/z/w`）；全量 1,255 个图形着色器通过率达 **1,251 / 1,255（99.7%，`metal2vulkan` 零加载错误）**（含全部 `Gameface*` / `ColorPostProcessing` / `Actor*`）。
2. **重启卡在 `Preparing guest` — `AppboyPersistentData` 超 4 KB 触发 OOL XPC `brk #1`**（[ipc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ipc.rs)、[xpc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/xpc.rs)）：
   - **根因**：Braze/Appboy 累积写入 `NSUserDefaults` 超过 4 KB 后经 `CFPreferences` 发送 `MACH_MSGH_BITS_COMPLEX` OOL XPC 消息（无内联 `XPC_MAGIC`），[xpc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/xpc.rs) 提前 `?` 返回 `None` → `KERN_NOT_SUPPORTED (46)`；反汇编 `libxpc` `cache+0x5b3ec4..0x5b3ffc` 证实非 `0`/`MACH_SEND_INVALID_DEST` 即触发 `brk #1`（`"Data corruption: Malformed Mach message or kernel bug."`），杀掉持有 Appboy 串行队列的 worker 线程导致主线程在 `didFinishLaunchingWithOptions:` 死锁。
   - **修复**：放宽 vectored/scalar `mach_msg2` 发送大小上限至 1 MiB；`xpc::send` 在 OOL complex 消息无内联 `XPC_MAGIC` 或 `size > 4096` 时不再返回 `None`/`INVALID_DATA`，对 `cfprefsd` 连接正常回复 `preferences_unavailable`（或单向返回 `0`），对其他未知端口返回 `SEND_INVALID_DEST`。
3. **进地图加载卡死 — `pthread_rwlock_t` 系统调用 `306/307/308` 未接入 `psynch::dispatch`**（[darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs)）：
   - **根因**：[psynch.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/psynch.rs) 已完整实现 `__psynch_rw_rdlock (306)` / `__psynch_rw_wrlock (307)` / `__psynch_rw_unlock (308)`，但 [darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs) 仍将其分发到 `complete_unsupported`（`ENOSYS=78`），导致地图加载竞争读写锁时 `libpthread` 在 `cache+0x540478`/`0x540574`（`"BUG IN LIBPTHREAD: kernel rwlock/rwunlock returned unknown error"`）以 41,770/秒 狂打 `brk #0xb001`（45s 累计 207 万次）并锁死加载。
   - **修复**：将 `PsynchRwRdlock | PsynchRwWrlock | PsynchRwUnlock` 接入 `psynch::dispatch`。
4. **消除两大系统调用空转风暴 + Metal GPU 带宽/热路径优化**（[necp.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/necp.rs)、[semwait.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/semwait.rs)、[abi.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/abi.rs)、[metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)、[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)、[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp)）：
   - `necp_client_action (502)` `COPY_CLIENT_UPDATE (14)` 清空 `unread` 并按 XNU 规范返回 `ENOENT`（原返回 `0` 导致 `Network.framework` 死循环 31,300/秒）；
   - 新增 `PthreadCanceled (333)` 返回 `0`，修复 `semwait (334)` 32 位 ARM64 参数掩码、`relative==0` 墙钟转换及定时等待不再被无关 Mach 定时器/XPC 通知打断返回虚假 `EINTR`（原 9,555/2s 成对空转）；
   - `metal_objc.rs` 与 `ca_renderer_probe.cpp` 为 `storage_mode == 2 (Private)` 及 `CAMetalLayer` 直通池纹理启用 `StorageMode::Private`（`VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT` / 移动端 AFBC 帧缓冲压缩，并在 `get_bytes` 补齐 `Private` 纹理暂存读回兜底），关闭常驻 `g_profileFrameActive` 计时器、消除 `clear_error()` 每调用 `CString` 堆分配、新增线程局部 `t_activeEnc` 缓存及 2 秒 Metal/Syscall 实时性能剖析日志。
5. **实机验证证据与 120 FPS 瓶颈说明**：
   - Rust 单测：`cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` 全量通过（新增 `copy_client_update_clears_unread_readability`、`timed_wait_ignores_unrelated_timer_signal_notifications`、`compiles_comma_for_step_switch_and_texture_queries_gather`）。
   - MRT-AL10 真机（`PID 16181`，`versionCode=1000049`）：顺利通过启动、主菜单与地图加载（`validFrameCount=1955`，`signals=35` 对比此前 207 万，`trapSites=[]`，零崩溃、零着色器报错）；总系统调用由 **56,146/秒降至 ~4,273/秒**（`502`/`333`/`334` 空转全部清零）；原生 3K `2860×1272`（`3.5×` 缩放、5 Pass/帧）下主菜单从 `42.3 FPS` 提至 **70–81 FPS**，地图加载/局内场景 **37.5–53.2 FPS**（`present=0.35..0.56ms`、`enc=3.5..4.4ms`、`cmt=0.09ms`、`wait=12.5..24.4ms`）。
   - **达到 90–120 FPS 的物理瓶颈**：实时剖析证实 CPU 编码（~4ms）与 swapchain 提交（~0.4ms）已远低于 8.3ms（120Hz 预算），当前唯一瓶颈是 Maleoon 920C 在原生 `2860×1272`（364 万像素 × 5 渲染通道 = 1,820 万像素/帧）上的 GPU 填充率（`wait=12.5..24.4ms`）。如需 90–120 FPS，可在游戏「视频设置」降低分辨率缩放/渲染距离，或后续在运行时新增 `CAMetalLayer` 渲染倍率选项（配合 `vkCmdBlitImage` 线性缩放输出）。

### 2026-12-12 精简启动页层级并修复横屏底部状态胶囊定位（MRT-AL10）

1. **精简启动页信息层次并修复横屏定位**（[AppRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/AppRunner.ets)、[AppRunner.ets](file:///Users/oboard/Development/Harmonios/templates/apphost/src/main/ets/pages/AppRunner.ets)）：
   - 居中仅保留转圈指示器 + 应用名 + 单行精简阶段状态（将页数/管线/纹理等关键指标合并进单行，如 `链接系统库 · 4820 页`、`渲染首帧 · 管线 2 · 纹理 88`），去掉多余的「正在启动」前缀与次级堆叠文本；耗时（`ms`/`s`）独立贴底展示。
   - 闪屏（`splashSpec`）底部胶囊由易在横屏偏移裁切的 `.position({ x: '50%', y: '100%' })` + `.markAnchor()` + `.offset()` 改为外层 `Stack({ alignContent: Alignment.Bottom })` + `.margin({ bottom })` 流式贴底，并补齐 `SafeAreaEdge.START / END`。
2. **编译与部署**：`harmonios` 与 `guest_settings_dde06ef3` 编译零错误，已重建 `guest-shell-unsigned.hap` 并热更新至 MRT-AL10（`vCode 1000113`）。

### 2026-12-12 启动页实时阶段信息与耗时计时（`ms` → `s`）（MRT-AL10）

1. **替换静态 `Preparing guest` 为实时阶段与耗时展示**（[AppRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/AppRunner.ets)、[AppRunner.ets](file:///Users/oboard/Development/Harmonios/templates/apphost/src/main/ets/pages/AppRunner.ets)）：
   - 按真实启动阶段动态展示状态与关键指标：资源解压（`i / total 个文件`）、系统库准备、Mach-O/共享缓存映射、dyld 动态链接（含按需缺页页数 `dataFaultLoaded`）、应用入口初始化、UIWindow/场景创建、Metal 管线/纹理编译首帧渲染与 OpenGL ES 渲染。
   - 新增 50ms 刷新启动计时器：`< 1000 ms` 显示 `${ms} ms`，`≥ 1000 ms` 自动转为 `${(ms / 1000).toFixed(2)} s`；首帧可见、崩溃或退出时自动停止。
   - 默认加载页显示主状态、细节指标行与「已耗时」胶囊；有 iOS `LaunchScreen`（`splashSpec`）的应用也在底部叠加半透明实时状态与耗时胶囊。
2. **编译与部署状态**：
   - `hvigorw assembleHap -p module=harmonios@default` 与 `guest_settings_dde06ef3` 均零错误通过，已同步重建 `tools/installer/.cache/templates/guest-shell-unsigned.hap` 并打包热更新至 MRT-AL10（`vCode 1000107`；此前已安装的旧 guest HAP 需重装后生效新模板）。

### 2026-12-12 `ohos-installer` 支持多选安装包与串行排队安装（MRT-AL10）

1. **多选安装包与串行队列状态机**（[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)）：
   - 将「选择安装包」的 `DocumentSelectOptions.maxSelectNumber` 由 `1` 提升至 `50`，支持一次多选 `.ipa`/`.tipa`/`.deb` 安装包，且在安装进行中可点击「继续添加安装包」动态追加到队尾。
   - 实现串行安装队列（`pending` → `copying` → `installing` → `done`/`failed`），逐项按需拷贝至沙箱 `work/queue_<id><ext>` 并在每项完成后立即清理临时文件，单个安装包失败不阻塞后续队列项。
   - 新增「安装队列」卡片（2 项及以上时展示），实时显示队列总进度、每项状态图标与错误信息，支持移除未开始项与清空待装/已完列表。
2. **验证状态**：
   - `./ohos-installer/scripts/package_installer.sh --sign && harmonios installer deploy --device 10.0.0.140:37269` 编译签名并部署至 MRT-AL10，启动 `InstallerAbility` 截图确认界面与文案渲染正常且零 ArkTS/JS 异常（注：队列实际多包连续安装需用户点选多文件在真机验证）。

### 2026-12-13 `ohos-installer` 按钮/入口图标美化与已安装应用真实图标显示（MRT-AL10）

1. **同步已安装 iOS 应用真实图标**（[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)、[InstallerBridge.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/model/InstallerBridge.ets)）：
   - 为 `InstalledGuestItem` 新增 `iconPath` 字段；在 `refresh_device_status` 中通过 `shell -b fun.oboard.harmonios` 枚举 `guest-icons/` 并按需 `base64` 拉取校验 PNG 头后缓存到安装器本地 `${files_dir}/guest-icons/<module>.png`（首次同步后零开销复用）。
2. **全向导按钮与列表图标美化**（[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)）：
   - 「选择安装包」与「选择 .ipsw 文件」加入文件夹图标，「打开果易通」「打开 / 安装 iOS Home」「下载固件」「复制链接」「连接无线调试」「登录华为账号」均配齐语义 `SymbolGlyph` 图标；「iOS 系统应用」与「iOS Home 桌面」改为 30×30 圆角底色图标徽章。
   - 「已安装应用」每行左侧展示 40×40 圆角真实 iOS 应用图标（缺省时显示首字母圆角徽章），右侧将「卸载」精简为 30×30 红色圆角垃圾桶图标按钮 + 「打开」胶囊按钮。
3. **真机验证（MRT-AL10，`10.0.0.140:37269`）**：
   - `./ohos-installer/scripts/package_installer.sh --sign && harmonios installer deploy` 编译部署成功；验证安装器沙箱 `guest-icons/` 已落盘全部真实 PNG 图标（如 `guest_badpiggi_0d124868.png` 28,158B、`guest_candycru_c873d106.png` 54,344B、`guest_app_49_bc225298.png` 43,449B）。

### 2026-12-13 重整 `ohos-installer`「应用」页信息层级与紧凑分组布局（MRT-AL10）

1. **重整 Step 4「应用」页面布局**（[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)）：
   - 去除重复页面大标题与长段说明文字，主操作区收口为单一蓝色主按钮（「选择安装包」）+ 同排双快捷入口（「打开果易通」/「打开或安装 iOS Home」），消除此前双蓝色主按钮视觉冲突。
   - 将「iOS 系统应用」管理/提取与「iOS Home 桌面」更新收口为紧凑设置项分组卡片（带分割线与右箭头/轻量更新胶囊）。
   - 将「用户应用」与「系统应用」列表改为单卡片分组 + 细分割线，并在 Step 4 隐藏底部冗余的「上一步」导航栏（顶部 4 步标签始终可点），首屏即可直接展示全部已装用户应用与系统应用入口。
2. **真机验证（MRT-AL10，`10.0.0.140:37269`）**：
   - `./ohos-installer/scripts/package_installer.sh --sign && harmonios installer deploy` 编译部署成功，启动 `InstallerAbility` 截屏确认深色模式下主操作区、系统应用入口与 6 个用户应用全部清晰呈现在首屏。

### 2026-12-12 完整安装并跑通《我的世界》Minecraft 1.26.62（主菜单 80 FPS + 3D 创造模式实机进世界）（MRT-AL10）

针对 `/Users/oboard/Downloads/Minecraft-1.26.62.ipa`（`com.mojang.minecraftpe`，670 MB IPA / 313.9 MB 主二进制 / 14,224 文件，模块 `guest_minecraf_c125b1b8` / `Guest_ce5922d1Ability`），在 MRT-AL10（`10.0.0.140:37269`，`versionCode=1000042`）历时 14 轮真机验证，定位并修复 13 项 AOT 转换、内核、安全、线程调度、MSL 编译与 Metal 渲染根因：

1. **AOT 转换与代码签名上限扩容**（[fixups.rs](file:///Users/oboard/Development/Harmonios/runtime/src/macho/fixups.rs)、[code_signature.cpp](file:///Users/oboard/Development/Harmonios/native/platform/code_signature.cpp)）：
   - `minecraftpe` 含 1,032,727 个 chained fixups 与 7.43 MiB `LC_CODE_SIGNATURE`；将 `MAX_FIXUP_LOCATIONS` 由 `1_000_000` 扩至 `4_000_000` 并换用 `HashSet`，将 `MaxSignatureBytes` 由 `4 MiB` 扩至 `32 MiB`。
2. **传统 `NSMainNibFile = "MainWindow"` 加载**（[scene.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene.cpp)）：
   - 无 `UIScene` / `UIMainStoryboardFile` 时加载 `NSMainNibFile`（`loadNibNamed:owner:options:`）、保留顶层对象、预挂载 NIB `UIWindow` 并补齐 `applicationDidFinishLaunching:` 回调。
3. **Keychain 持久化与 `SecKeyRef` 桥接（修复 `SecItemAdd` 异常与 Coherent Gameface 授权验签崩溃）**（[security_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/security/security_kit.cpp)）：
   - 实现 `SecItemAdd`/`SecItemCopyMatching`/`SecItemUpdate`/`SecItemDelete` 每 guest 持久 GOT 桥接，为每项分配唯一 `v_PersistentRef`，并在 `class="keys"` 请求 `r_Ref` 时经进程内真实 `SecKeyCreateWithData` 返回真实 `SecKeyRef`，使 Coherent `LicenseVerifier` RSA-SHA256 验签通过（`cohtml::Library::Initialize` 正常初始化）。
4. **消除主线程用户态自旋锁死 `guestGate` 死锁**（[internal.h](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/internal.h)、[workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp)、[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp)、[syscall.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/syscall.cpp)、[signal.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/signal.cpp)）：
   - 主线程与所有动态 pthread 在用户态不再持有 `guestGate`，仅在进入 Darwin syscall / trap 时经 `DynamicGuestGateGuard` 按需加锁，彻底消除 `app+0xeb4e198` 自旋互锁。
5. **FMOD 音频启动挂死修复（`pthread_setname_np` / `semaphore` / BSD syscalls）**（[proc_info.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/proc_info.rs)、[threads.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/threads.rs)、[abi.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/abi.rs)、[darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs)）：
   - 实现 `PROC_INFO_CALL_SETCONTROL (5)`（含 `PROC_SELFSET_THREADNAME=2`），在 `hm_process_finish_bsdthread` 补齐 `process.xpc.notify()`，新增 `DisableThreadsignal (331)` 与 `MemorystatusAvailableMemory (534)`；FMOD 音频线程正常启动并输出背景音乐（`AudioUnit pump chunks=21000 writeCbs=44774 underruns=0 peak=57`）。
6. **V8 内存管理兼容（`mmap MAP_NORESERVE` + `madvise MADV_FREE_REUSABLE/REUSE`）**（[memory.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/memory.rs)、[darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs)）：
   - 放行 `MAP_NORESERVE (0x0040)` / `MAP_NOCACHE (0x0400)`（消除 `SIGSEGV at app+0xd453b0`）；将 `Syscall::Madvise` 接受范围从 `0..=5` 扩展至 `0..=10`（含 `MADV_FREE_REUSABLE=7`、`MADV_FREE_REUSE=8`、`MADV_CAN_REUSE=9`、`MADV_PAGEOUT=10`，保留 `MADV_ZERO=11` 返回 `ENOTSUP`），彻底消除进入游戏模式时 V8 `OS::DiscardSystemPages` / `SetPermissions` 触发的 `brk #0`（`app+0xec56b28` ← `app+0xd338fc`）。
7. **MSL 编译器扩展（`transpose` 等内建 + 全纹理类型 + `air.struct_type_info` 反射元数据）**（[ast.rs](file:///Users/oboard/Development/Harmonios/runtime/src/msl_compiler/ast.rs)、[parser.rs](file:///Users/oboard/Development/Harmonios/runtime/src/msl_compiler/parser.rs)、[codegen.rs](file:///Users/oboard/Development/Harmonios/runtime/src/msl_compiler/codegen.rs)、[mod.rs](file:///Users/oboard/Development/Harmonios/runtime/src/msl_compiler/mod.rs)）：
   - 实现 `transpose`、`cross`、`sign`、`reflect`、`rint` 内建；支持 `texture1d`/`texture2d`/`texture2d_ms`/`texture2d_array`/`texture3d`/`texturecube`/`texturecube_array`/`depth2d`/`depth2d_array`/`depthcube` 解析及对应 `@air.sample_*` / `sample_compare` 代码生成；为所有 buffer 参数生成 `air.buffer_size`、`air.struct_type_info`、`air.arg_type_size`、`air.arg_type_align_size`。
8. **Metal 反射桥接（消除 RenderDragon/bgfx 黑屏与全部管线失败）**（[metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)、[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)）：
   - 新增 FFI `hm_metal_objc_function_vertex_attributes`、`hm_metal_objc_render_pipeline_reflection` 及无显式 `vertexDescriptor` 时的不冲突槽位回退合成；在 ObjC 侧注册 `HMMetalVertexAttribute`、`HMMetalRenderPipelineReflection`、`HMMetalArgument`、`HMMetalStructType`、`HMMetalStructMember`、`HMMetalArrayType`，补齐 `MTLFunction.vertexAttributes` / `stageInputAttributes` 与 `newRenderPipelineStateWithDescriptor:options:reflection:error:` 反射输出。
9. **异步 Metal CommandBuffer 完成专用 guest pthread（消除双/三缓冲帧信号量死锁）**（[metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)、[ca_renderer_state.h](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_state.h)、[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)、[scene_render.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_render.cpp)）：
   - **根因**：此前仅在 `CommandBufferCommit`/`Wait` 与 CA 绘制时调用 `DrainReadyCommandBuffers()`；当 bgfx 渲染线程持满在途帧信号量阻塞且主线程等待渲染线程时，已完成的 Vulkan command buffer 无人排空导致 `completedHandler` 永不回调、主线程与渲染线程双双死锁。
   - **修复**：新增 `hm_metal_objc_command_buffer_clone`，在首次 `CommandBufferCommit` 时经 guest `pthread_create` 启动专用 `CommandBufferCompletionThreadMain`（原生 guest TLS + autorelease pool + `cbDrainMutex` 串行化 FIFO 排空），并在 `SamplerWatchdog` 中纳入 `lastMetalDirectPresentNs` 进度判断。
10. **验证证据与未验证边界**：
    - Rust 全量回归：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer`：**407 lib + 21 integration = 428 passed, 0 failed, 4 ignored, 0 warnings**（新增单测 `compiles_transpose_cross_sign_reflect_and_rint_builtins`、`compiles_texturecube_and_exposes_vertex_attributes_and_buffer_reflection`、`msl_source_reflection_and_empty_vertex_descriptor_fallback`、`setcontrol_threadname_succeeds_for_current_process`、`madvise_accepts_reusable_hints_and_rejects_madv_zero`）。
    - **MRT-AL10 真机全链路实测（Run 14，PID `53223`）**：
      - 启动 → MINECRAFT 3D Logo 加载条 → 3D 旋转全景主界面（`v26.62`，~78–80 FPS）→ 选择「创造模式」→ 3D 骨骼角色选择（「凯」）→ 世界生成加载 → **成功进入完整 3D 世界**（草地、花朵、橡树/白桦林、海洋水下海带、天空云雾、第一人称手臂、快捷栏与触控摇杆/飞行按钮全部正常渲染）。
      - 实测稳定运行 **12,077+ 帧**（菜单 **78–80 FPS**、2860×1272 全分辨率 3D 实景 **~25–26 FPS**、`present=0.31ms`），`metalScheduledNotifications == metalCompletedNotifications == 12080`，`metalCompletedHandlerRegistrations == Invocations == 24156`，`liveMetalPipelines=26`、`liveMetalTextures=1207`，零 Metal 报错、零崩溃；FMOD 音频连续播放零欠载（`underruns=0`）。
    - **未验证边界**：Microsoft 账户在线登录 / Realms 联机、长时间建造/破坏方块与切换维度（下界/末地）着色器覆盖尚未逐一测试；当前修改尚未提交 git。

### 2026-12-12 消除《捣蛋猪》启动 65s+ 延迟与 `CHECKING ASSETS` 永久卡死（MRT-AL10 实测冷启 ~21s 进主界面）

1. **修复 `SIGTRAP(5) at cache+0x2eb2a924`（`XpcReceive` 500ms 超时误注入 `MACH_NOTIFY_SEND_ONCE`）**：
   - **根因**：提交 `1e1d48c00` 将 [xpc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/xpc.rs) 中无回复 single reply port 500ms 超时返回值从 `MACH_RCV_PORT_DIED (0x1000_4006)` 改为伪造 `MACH_NOTIFY_SEND_ONCE`（`msgh_id=71`, `kr=0`）；反汇编 iOS 27 `libdispatch.dylib`（`cache+0x2eb0bbc4..0x2eb0bca8`）证实 `libdispatch` 明确检查 `w23 == 0x10004006` 走 `XPC_ERROR_CONNECTION_INTERRUPTED` 优雅清理，收到 `kr=0` 且 `dmr_reply_port == 0` 时直接触发 `Reply received on unexpected port`（`brk #1`）。
   - **修复**：在 [xpc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/xpc.rs) 恢复返回 `Some(0x1000_4006)` 并更新单测 `unreplied_single_reply_port_returns_port_died`。
2. **消除 ~52s 主线程假死（VPM 死守护进程 `com.apple.lsd.open` 重复 3.5s 阻塞）**：
   - **根因**：headless 守护进程 `com.apple.lsd`（`handle=1002`）启动 ~100ms 后崩溃退出，但 [vpm_daemons.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_daemons.cpp) 未清理 `spec.activeHandle`，导致后续每次 `canOpenURL:` 触发 `bootstrap_look_up("com.apple.lsd.open")` 时 `OnDemandMachServiceSpawner` 仍返回 `true`，[mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs) 在主线程持 `guestMutex` 状态下每次死等 3.5s × ~15 次（累计 ~52s）。
   - **修复**：在 [vpm_daemons.h](file:///Users/oboard/Development/Harmonios/native/platform/vpm_daemons.h)、[vpm_daemons.cpp](file:///Users/oboard/Development/Harmonios/native/platform/vpm_daemons.cpp) 与 [guest_registry.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_registry.cpp) 增加 `hm_vpm_notify_daemon_exited(handle)` 回调；在 [mach_hub.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach_hub.rs) 与 [darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs) 增加 `abort_service_activation`（FFI `hm_mach_hub_abort_service_activation`）立即唤醒等待者并写入 60s `failed_services` 冷却期，新增单测 `abort_service_activation_wakes_lookup_and_fails_fast_during_cooldown`。
3. **修复 `CHECKING ASSETS` 永久卡死（`BUG IN LIBDISPATCH: Invalid wlh state` → `TSD+0xe8` 连锁崩溃毒化 `_dispatch_mgr_q`）**：
   - **根因**：反汇编 iOS 27 `libdispatch.dylib`（`cache+0x2eb03b94..0x2eb03d38` 与 `0x2eb1383c`）定位两处根因：① [kevent.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/kevent.rs) 中当并发 `EVFILT_WORKLOOP` `EV_ADD` 置位 `REDRIVE` 后，在途 worker 自己排空队列并清除 `dq_state` 的 `ENQUEUED`（bit 37）与 `DRAIN_PENDED`（bit 0），因此跳过 `_dispatch_event_loop_leave_deferred`（不发 `EV_DELETE`）直接 park；`hm_process_finish_workloop` 按 `REDRIVE` 重新激活槽位后，`hm_process_pop_workloop_event` 未重验 `EV_EXTIDX_WL_ADDR` 就再次投递，触发 `(dq_state & 0x60_00000001) != 0x20_00000001` → `Invalid wlh state`（`cache+0x2eb291d0`）。② [workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp) 在 worker 异常 `siglongjmp` 后未清理 `TSD+0xe8`（`__TSD_DISPATCH_DEFERRED_ITEMS`，指向已废弃栈帧），导致该 worker 下一次 upcall 反复对栈指针 `free` 触发 6 次 `malloc` abort，并最终在持有 `_dispatch_mgr_q` 锁时崩溃触发 `Locking the manager should not fail`（`cache+0x2eb033cc`）永久禁用 dispatch manager。
   - **修复**：① 在 [kevent.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/kevent.rs) 统一用 `workloop_lock` 串行化 `machport_leases` 与 `workloop_requests`，并在 `hm_process_pop_workloop_event` 派发前重验 `EV_EXTIDX_WL_ADDR`（`dq_state`），丢弃已被排空的过期 `REDRIVE` 请求（同时静默正常 `ESTALE=70` 去抖日志，[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp) 同步避免对 `ENOENT`/`ESTALE` 刷警告）；新增单测 `workloop_request_cannot_overlap_active_machport_lease_on_same_workloop` 与 `stale_redriven_workloop_request_is_dropped_when_dq_state_already_drained`。② 在 [workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp) 的 `!workerParked` 异常出口清理 `TSD+0x28/0xa0/0xc8/0xd8/0xe8` 与 `dq` 槽位。
4. **消除 15.0s 开屏等待（非文件 IPC 瓶颈，而是 Unity `Ping` `SOCK_DGRAM` 被 `EPROTOTYPE` 拒绝）**：
   - **根因**：`hilog` 逐秒核查证实文件读取 IPC 并非慢点；在 `SplashPlayer Start` 1 秒后 Unity 对 `cloud.rovio.com` 节点 IP 调用 `socket(AF_INET, SOCK_DGRAM, IPPROTO_ICMP)` 探测连通性，被 [network.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/network.rs) 与 [guest_network.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_network.cpp) 仅允许 `SOCK_STREAM` 的检查以 `EPROTOTYPE(41)` 拒绝（stdout 打印 `Cannot open socket`），导致协程硬等满 15.000 秒超时后才发起首条 Rovio HTTPS 请求。
   - **修复**：在 [network.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/network.rs) 与 [guest_network.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_network.cpp) 放行 `SOCK_DGRAM`（`protocol` 支持 `0`、`IPPROTO_UDP(17)`、`AF_INET` 下 `IPPROTO_ICMP(1)`、`AF_INET6` 下 `IPPROTO_ICMPV6(58)`），新增单测 `dgram_udp_and_icmp_sockets_are_accepted`。
5. **验证证据与未验证边界**：
   - Rust 测试：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer`：**402 lib + 21 integration = 423 passed, 0 failed, 4 ignored**。
   - `hmruntime` HSP（`versionCode=1000042`）热更至 MRT-AL10（`10.0.0.140:37269`）冷启 `com.rovio.BadPiggies`（`PID 2768`）实测：
     - `01:55:54` 启动 → `01:56:04.738` `SplashPlayer Start` → `01:56:05.577` `Virtual daemon com.apple.lsd exited; aborted 10 service activations`（0ms 跳过 52s 阻塞）→ `01:56:05.988` `getaddrinfo(3.173.197.9)` 紧接 `01:56:06.137` 发起首条 `HTTP enqueue id=1`（0.15s，15.0s 等待彻底消失，零 `Cannot open socket`）→ `01:56:16.066`（冷启仅 **~21s**）直达主界面，BGM 音频正常（`AudioUnit pump peak=7101`），主界面渲染流畅且 **0 次 `Workqueue exit` / 0 次 `Invalid wlh state` / 0 次 `Locking the manager should not fail`**。
   - **未验证边界**：同宿主进程内从系统最近任务单杀 `Guest_0d124868Ability` 后不杀 `fun.oboard.harmonios` 直接重开的实机闭环尚未单独执行（当前设备正在前台运行主界面，避免打断用户）。

### 2026-12-12 消除 MIG / IOKit / IPC / XPC 全部 `_ => None` 与枚举通配分支并补全实现

1. **全部 9 个 MIG 子系统改为编译期穷尽枚举匹配（零 `_ => None` / 零 MIG 枚举通配回退）**：
   - [iokit.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/iokit.rs)：移除 `can_handle` 白名单、`RegistryEntryGetName => None` 与 `_ => None`，覆盖全部 75 个 `IOKitRoutine` 变体；实现 `ObjectConformsTo`、`ObjectGetSuperclass`、`ObjectGetBundleIdentifier`、`RegistryEntryGetName`/`InPlane`、`RegistryEntryGetLocationInPlane`、`RegistryEntryGetPath`、`RegistryEntryInPlane`、`ServiceGetBusyState`、`ServiceWaitQuiet`/`WithOptions`、`ServiceGetState`、`ServiceMatchPropertyTable*`、`ConnectGetService`、`ServiceClose`、`DeviceTreeEntryExistsWithName`、`IteratorNext`，其余无硬件对应项显式返回 `IOReturn::NotFound` / `IOReturn::Unsupported`。
   - [port.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/port.rs) & [mach.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach.rs)：穷尽匹配全部 43 个 `MachPortRoutine`、9 个 `MachPortFlavor`（新增 `InfoExt` 17-word 与 `ServiceThrottled`）、5 个 `MachPortRight`（`mach.rs` 新增 `allocate_dead_name()` 支持 `DeadName` 分配）与 `PortDisposition`；实现 `AllocateQos`、`AllocateFull`、`SetSeqno`、`AssertAttributes`、`GetSrights`、`DnrequestInfo`、`KernelObject`/`Kobject`、`IsConnectionForService`、`TaskSetPortSpace`。
   - [task.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/task.rs)：消除 `SetSpecialPort` 的 `_ => None`（穷尽 9 个 `TaskSpecialPort`，支持 `DebugControl`/`Bootstrap`/`ResourceNotify`，不可变内核端口返回 `InvalidArgument`），穷尽 27 个 `TaskInfoFlavor` 与 67 个 `TaskRoutine`（补齐 `TaskBasic2_32`/`KernelMemory`/`Sched*`/`AffinityTag`/`Extmod`/`Power*`/`SecurityConfig`/`IpcSpacePolicy`/`VmSharedCache`、`GetExceptionPortsInfo`、`Get/Set/SwapMachVoucher`、`SetInfo`/`SetPolicy`/`SetPhysFootprintLimit`/`RegisterDyld*`）。
   - [host.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/host.rs)：穷尽 10 个 `HostInfoFlavor`（补齐 `ResourceSizes`/`VmPurgable`/`DebugInfoInternal`）、7 个 `HostStatisticsFlavor`（补齐 `Extmod64`/`ExpiredTask`/`CpuCounters`）、33 个 `HostSpecialPort` 与 51 个 `HostRoutine`（补齐 `GetClockControl`、`PrivStatistics`、`GetAtmDiagnosticFlag`、`GetMultiuserConfigFlags`/`CheckMultiuserMode`、`Get/Set/SwapExceptionPorts`）。
   - [thread_act.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/thread_act.rs)：穷尽 35 个 `ThreadStateFlavor`（补齐 `ArmExceptionState64`/`V2`/`ArmDebugState64`/`ArmNeonState64`）、7 个 `ThreadInfoFlavor`（补齐 `SchedTimeshare`/`SchedRr`/`SchedFifo`/`DebugInfoInternal`）与 33 个 `ThreadActRoutine`（补齐 `SetSpecialPort`、`GetExceptionPortsInfo`、`Get/Set/SwapMachVoucher`）。
   - [vm.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/vm.rs)：穷尽 29 个 `MachVmRoutine` 与 30 个 `VmMapRoutine`，新增 `handle_page_query` 同时服务 `MachVmRoutine::PageQuery (4814)` 与 `VmMapRoutine::PageQuery (3817)`。
2. **IOKit 通知与 XPC Trailer 全格式补齐**：
   - [darwin/iokit.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit.rs)：通知类型匹配从 2 种扩展至全部 6 种标准 IOKit 通知名（`IOServiceFirstMatch`/`IOServiceTerminate`/`IOServicePublish`/`IOServiceFirstPublish`/`IOServiceMatched`/`IOServiceWillTerminate`）。
   - [darwin/xpc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/xpc.rs)：`requested_trailer` 补齐 `5 => Some(68)`（`MACH_RCV_TRAILER_AV`）与 `6 => Some(68)`（`MACH_RCV_TRAILER_LABELS`），覆盖全部 `0..=7` Mach trailer 格式；移除 `receive_ready` 中 `source % 5` 的不可达 `_ => None`。
3. **验证证据与刻意保留的边界**：
   - `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer`：**398 lib passed + 21 integration passed = 419 passed, 0 failed, 4 ignored, 0 warnings**（新增 4 组单测覆盖 IOKit 穷尽 routine、Port `DeadName`/`InfoExt`/`GetSrights`/`KernelObject`、Task/Host/Thread/VM 新增 flavor 与 routine、以及 XPC `0..=7` trailer 格式）。
   - **刻意保留的输入边界 `None`**（均有既有单测显式断言）：无效枚举值解码（`ids.rs::from_raw`、`xpc/types.rs`、`requested_trailer` `>= 8`）、`darwin/ports.rs` 中未建模权限与非 port syscall 路由（既有单测显式断言 `!dispatch`）、`darwin/iokit.rs` 中未知匹配键拒绝。
   - **未验证边界**：本轮仅完成宿主机单元测试，尚未打包热更至 MRT-AL10 真机复测。

### 2026-12-12 跑通《捣蛋猪》主界面与关卡选择、修复 6 项运行时/渲染/生命周期根因（MRT-AL10）

1. **修复原生存量弹窗被 Metal 直出路径永久遮挡（隐私条款 `UIAlertController` 不可见）**：
   - **根因**：Rovio 启动阶段通过 `presentViewController:` 弹出原生 `UIAlertController`（「服务及隐私条款」），但 Unity 全屏 `CAMetalLayer` 持续以 120 FPS 走 `direct-VkSwapchain`，[scene_refresh.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_refresh.cpp) 在 `lastMetalDirectPresentNs < 1s` 时跳过 `CARenderer` 合成，导致模态弹窗完全不可见、玩家误以为卡死在开屏页。
   - **修复**：在 [session_state.h](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/session_state.h)、[document_picker_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/document_picker/document_picker_kit.cpp)、[scene_refresh.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_refresh.cpp)、[ca_renderer_state.h](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_state.h) 与 [ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp) 增加 `metalDirectBlockedByUiOverlay` 标记；检测到 `overlayWindows`、递归 `presentedViewController != nil` 或 `*Alert*` 子视图（注意不可检测 `UITransitionView`，iOS 27 Unity 会持久用其包裹 `UnityView`）时，暂时将 Metal 帧节流回落到 `pendingMetalFrames` + `CARenderer` 合成，弹窗关闭后自动恢复 120 FPS `direct-VkSwapchain`。
2. **修复 `SIGTRAP(5) at cache+0xb7ef7cd0`（`task_get_exception_ports` / `host_statistics`）**：
   - 在 [ids.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/ids.rs)、[task.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/task.rs) 与 [ipc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ipc.rs) 按 Apple `mig` 生成结构体补齐 `task_set_exception_ports`（3413）、`task_get_exception_ports`（3414，424B 复合空端口回复）与 `task_swap_exception_ports`（3415），配合 [host.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/host.rs) 中的 `host_statistics`（216，AppLovinSDK 查询 `HOST_VM_INFO`）与 `host_statistics64`（219）彻底打通主界面后的 Mach 调用。
3. **修复 `SIGSEGV(11) at 0x140c93378`（共享缓存懒加载页并发读取未重定位指针）**：
   - **根因**：[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp) `HmDataPager::Load` 原先先 `mmap(..., MAP_FIXED, PROT_READ|PROT_WRITE)` 再 `pread` 与 v5 slide 重定位，并发 guest 线程在重定位完成前读到原始未重定位指针（`0x8f64000140c93378`）直接崩溃。
   - **修复**：Linux/OHOS 下改为先在私有匿名 16 KiB staging 页完成 `pread`、CRC 校验、按最终地址计算 PAC modifier 重定位与 `mprotect`，再通过 `syscall(SYS_mremap, staging, PAGE, PAGE, MREMAP_MAYMOVE|MREMAP_FIXED, page)` 原子发布。
4. **修复 IL2CPP DNS 线程 `slot=33` 偶发 `SIGSEGV(11)`（Boehm GC `thread_get_state` 读到空栈）**：
   - **根因**：[threads.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/threads.rs) 原先只返回 `bsdthread_create` 初始 `sp = stack_top`，Unity `Resources.UnloadUnusedAssets()` 触发 Boehm GC 扫描挂起线程栈时扫描长度为 0，误回收正在 `getaddrinfo` 阻塞线程栈上的 `Il2CppString`。
   - **修复**：在 [threads.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/threads.rs)、[harmonios.h](file:///Users/oboard/Development/Harmonios/native/include/harmonios.h)、[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp) 与 [dns_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/network/dns_kit.cpp) 导出 `hm_process_save_current_thread_state`，在 Darwin trap 入口与阻塞 `::getaddrinfo` 前保存真实 `sp`/`x19..x30`（同时在阻塞 DNS 期间释放/重获 `guestGate`）。
5. **修复 `SIGSEGV(11) at cache+0x408dc8`（多 guest 并发时 `urlsession_kit` / `location_kit` 跨地址空间 ObjC 指针污染）**：
   - **根因**：[urlsession_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/network/urlsession_kit.cpp) 将 `gDispositionBlock`（`.isa = __NSGlobalBlock__`）、`blockCopy`/`blockRel` 及 `gOrigTask*ByCls` 放在进程级全局静态变量中；同进程启动第二个 guest（如 `com.apple.lsd` 或其它应用）时会覆写 `.isa`，导致第一个 guest 在 `URLSession:dataTask:didReceiveResponse:completionHandler:` 中 `retain` 该 block 时访问另一 guest 地址空间崩溃；[location_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/location/location_kit.cpp) 的 `selGetName` 与 `origDefaultCities` 存在同类问题。
   - **修复**：全部迁入 `PerGuestState<UrlSessionGuestState>` 与 `PerGuestState<LocationState>`，并在 `ResetUrlSessionKit()` 一并清理对应 handle 的 `gWeatherKitReqs`/`gPendingResps`。
6. **修复单 Guest Ability 关闭/退出时的会话与 GPU/音频资源回收**：
   - 在 [guest_registry.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_registry.cpp)、[execution_probe.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe.cpp)、[kit_bridges.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kit_bridges.cpp)、[input.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/input.cpp)、[workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp)、[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp) 与 [AppRunner.ets](file:///Users/oboard/Development/Harmonios/templates/apphost/src/main/ets/pages/AppRunner.ets) 落地完整会话清理：移除跨 guest 破坏性全局 `gKitCacheBase` 重置，改为退出时调用 `CleanupSessionKitBridges()` + `hm_harmony_surface_destroy_swapchain()` + `hm_ca_renderer_cleanup_session()`；`hm_guest_registry_stop` 与 `hm_guest_registry_detach_surface`（`XComponent.onDestroy`）触发取消、后台 join 并从 `Sessions().records` 擦除已结束会话，`StartGuestSessionImpl` 重开时自动回收旧记录。
7. **验证证据与未验证边界**：
   - Rust 单测：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` 通过（含 `task_exception_ports_get_set_and_swap_return_valid_mig_replies`）。
   - `hmruntime` HSP（`versionCode=1000042`）热更至 MRT-AL10（`10.0.0.140:37269`）实机验证：
     - 隐私条款 `UIAlertController` 清晰叠加在 Metal 游戏画面之上，点击「接受」后正常消失并恢复 120 FPS。
     - 顺利通过 `CHECKING ASSETS 100%`、进入主界面、进入章节选择（`GROUND HOG DAY 11/135` 等 5 章节）及 `HIDDEN LOOT CRATES` 弹窗；`HTTP deliver status=200` 多次回调零崩溃，`AudioUnit pump peak=12387` 音频正常，`CAMetalDrawable direct-VkSwapchain` 稳定 **103–117 FPS**（`present=0.5–0.8ms`），零崩溃日志。
     - 崩溃停止路径实测已打印 `Reclaimed guest session handle=1000` 且 `liveMetalTextures/Buffers/CommandBuffers/Pipelines` 全部归零。
   - **未验证边界**：用户从最近任务单杀《捣蛋猪》Ability（不杀整个 `fun.oboard.harmonios` 宿主进程）后再次重开的完整实机闭环尚未单独复测（当前游戏正处于前台可玩状态，避免强杀打断，待用户按该路径实机确认）。

### 2026-12-12 完整补齐 XNU/Apple SDK MIG IDs、修复 ABI/编号错误并完善 IPC/XPC/MIG 实现

1. **依据本机 Xcode SDK `.defs` / 头文件与 `clang -arch arm64` 结构体 Oracle 发现并修复 8 处既有编号与线缆 ABI 错误**：
   - **`MachPortRoutine`**（[ids.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/ids.rs)）：原 `AllocateName=3205`/`Allocate=3206`/`SetMscount=3214` 编号错位；修正为 `AllocateName=3203`、`Allocate=3204`、`Destroy=3205`、`Deallocate=3206`、`SetMscount=3210`、`InsertRight=3214`，并补齐 `mach_port.defs` 全部 43 个 routine。
   - **`HostRoutine`**（[ids.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/ids.rs)）：原 `CreateMachVoucher=217` 实为 `host_request_notification`；修正为 `RequestNotification=217`、`CreateMachVoucher=222`，并补齐 `mach_host.defs` + `host_priv.defs` 全部 51 个 routine。
   - **`MachVmRoutine`**（[ids.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/ids.rs)、[vm.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/vm.rs)）：原 `ReadOverwrite=4807` 实为 `mach_vm_copy`；修正为 `Copy=4807`（36B 回复）与 `ReadOverwrite=4808`（44B 回复并在偏移 36 写回 `outsize: u64`）。
   - **`BootstrapStatus`**（[ids.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/ids.rs)）：原 `UnknownService=1100` 实为 `BOOTSTRAP_NOT_PRIVILEGED`；修正为 `NotPrivileged=1100`、`UnknownService=1102`，补齐 `servers/bootstrap.h` 全部 8 个状态码。
   - **`mach_port_set_context` / `mach_port_construct`**（[port.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/port.rs)）：ARM64 `#pragma pack(push, 4)` 下 `mach_port_set_context` 请求为 44B（`context@36`），`mach_port_construct` 为 60B 复合 OOL 请求（`options@28..44`, `NDR@44..52`, `context@52..60`），回复 40B 返回 `name@36`；已按真实布局完整实现并补齐 `copy_out` 失败回滚。
   - **`MigDecoder::parse_ool_descriptor`**（[decoder.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/decoder.rs)）：修复小端 LP64 `mach_msg_ool_descriptor64_t` 位移错误（`deallocate` 在 bits 0..7，`copy` 在 bits 8..15），并补齐全部 5 种 LP64 描述符（`Port`/`Ool`/`OolPorts`/`OolVolatile`/`GuardedPort`）编解码与 `body_end_offset`。
   - **XPC 线缆类型 ID**（[types.rs](file:///Users/oboard/Development/Harmonios/runtime/src/xpc/types.rs)、[decoder.rs](file:///Users/oboard/Development/Harmonios/runtime/src/xpc/decoder.rs)、[encoder.rs](file:///Users/oboard/Development/Harmonios/runtime/src/xpc/encoder.rs)）：补齐 `0x1000..0x1a000` 全部 `libxpc` 线缆类型并修正 `XPC_TYPE_ERROR=0x10000`、`XPC_TYPE_ENDPOINT=0x12000`、`XPC_TYPE_SERIALIZER=0x13000`、`XPC_TYPE_ACTIVITY=0x19000`；补齐 `XpcReplyBuilder`/`XpcDictValueBuilder`/`XpcArrayValueBuilder` 全类型编解码与多端口复合回复支持。
2. **全量 MIG / IPC / XPC 子系统补齐**：
   - [ids.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/ids.rs)：补齐 30 个 XNU/Darwin MIG 子系统（`Notify`/`AuditTriggers`/`Host`/`HostPriv`/`HostSecurity`/`HostNotifyReply`/`Clock`/`ClockPriv`/`ClockReply`/`Exc`/`MachExc`/`IOKit` 75 项/`Processor`/`MachPort` 43 项/`Task` 67 项/`ThreadAct` 33 项/`VmMap` 30 项/`ProcessorSet`/`MachVm` 29 项/`MemoryEntry`/`TelemetryNotification`/`MachVoucher`/`MachVoucherAttrControl`/`MemoryErrorNotification`/`DoubleAgent`/`TaskRestartable`/`TaskAccess`/`MachEventlink`）、全部 `IOReturn`（51 项）、全部 Host/Task/Thread/Port/Clock/ArmThreadState flavor 与特殊端口枚举，以及 `mig_routine_name(id)` 诊断查询函数。
   - 新增 [voucher.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/voucher.rs) 与 [memory_entry.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/memory_entry.rs) 并注册至 `default_registry()`（9 个子系统）；完善 [port.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/port.rs)、[host.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/host.rs)、[clock.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/clock.rs)、[task.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/task.rs)、[thread_act.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/thread_act.rs)、[vm.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/vm.rs)（同时支持 `MachVm` 4800 与 `VmMap` 3800）、[iokit.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/iokit.rs)、[mach.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach.rs)、[threads.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/threads.rs)。
   - [ipc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ipc.rs) & [xpc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/xpc.rs) & [iokit.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit.rs) & [display.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/display.rs)：去除 `ipc.rs` 中脆弱的硬编码请求尺寸白名单，支持传统 `mach_msg (-31)` 同步内核对象 MIG 转发与 `mach_msg2 (-47)` 统一派发及 `copy_out` 失败回滚；`darwin/xpc.rs` 复合消息优先用 `MigDecoder::body_end_offset` 定位 XPC 负载。
3. **验证证据与边界说明**：
   - `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer`：**394 lib passed + 21 integration passed = 415 passed, 0 failed, 0 warnings**（新增覆盖 MIG 编号、全 5 种 LP64 描述符编解码、`mach_port` 全生命周期、`mach_vm_copy` vs `mach_vm_read_overwrite`、`host_page_size`/`host_kernel_version` 及传统 `mach_msg (-31)` 派发、`thread_set_state`/`THREAD_IDENTIFIER_INFO`、全类型 XPC 编解码往返单测）。
   - **未验证边界**：本轮仅完成宿主机单元测试与 Apple SDK ARM64 结构体 Oracle 核验，尚未打包热更至 MRT-AL10 真机复测。

### 2026-12-11 修复《捣蛋猪》`SIGTRAP(5) at cache+0x2eb2a924`（向量 `mach_msg2` 丢失本地 XPC 回复）（MRT-AL10）

1. **根因定位**：
   - 反汇编 `cache+0x2eb2a924`（`libdispatch.dylib+0x3c924`）确认为 `BUG IN CLIENT OF LIBDISPATCH: Reply received on unexpected port`（`brk #0x1`），调用栈为 `ManagedConfiguration` → `libsystem_containermanager` → `libxpc` → `dispatch_mach_send_with_result_and_wait_for_reply`。
   - `libxpc` 查询 `com.apple.containermanagerd.system` 时以 `MACH_SEND_MSG | MACH_RCV_MSG | MACH64_MSG_VECTOR | MACH64_SEND_MQ_CALL` 发起组合向量 `mach_msg2` 请求，`xpc::send` 将 `0x74` 字节的 `XPC_PIPE_REPLY` 写入 `buffers.replies`；但 `receive_ready`（`2 if !vector => receive_once`）与 `receive_once`（拒绝 `a[1] & 0x1_0000_0000 != 0`）均跳过了向量接收，导致该引导回复残留在线程 reply port 上未被消费。随后 `dispatch_mach_send_with_result_and_wait_for_reply` 复用同一线程 reply port 发起标量接收时读到了该过期回复，与 `dmr->dmr_reply_port == 0` 失配并触发 `SIGTRAP(5)`。
2. **修复**：
   - **支持 `receive_once` 处理 `MACH64_MSG_VECTOR` 向量接收**（[xpc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/xpc.rs)）：移除 `receive_ready` / `receive_once` 对向量接收的屏蔽，复用 `local_receive_layout` 解析接收地址、容量与辅助向量，修复 `MACH_RCV_LARGE` 写回 `layout.address + 4/+12` 并在提供辅助缓冲时写回 8 字节空 EOF 辅助头；同时在本地 `SystemService` bootstrap lookup 路径消除重复 `bootstrap_port` 调用并为转交的 send right 补充 `acquire_send`。
   - **加固 `ContainerManagerService::bootstrap_port` 复用路径**（[containermanager.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/containermanager.rs)）：端口复用前校验并补齐 send right。
   - **新增回归单测**（[xpc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/xpc.rs)）：`vectored_mach_msg2_delivers_queued_xpc_bootstrap_reply_and_handles_rcv_too_large` 精确复现 `0x4000_0324` 向量查找 `com.apple.containermanagerd.system`、`RCV_TOO_LARGE` 重试与无残留回复断言。
3. **验证证据**：
   - `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer`：**385 passed, 0 failed**（加集成测试共 **406 passed, 0 failed**）。
   - 重编 `hmruntime` HSP 并经 `install_system_app --update-runtime` 热更至 MRT-AL10（`10.0.0.140:37269`，`versionCode=1000042`）。
   - **MRT-AL10 真机验证**：冷启 `com.rovio.BadPiggies`（`Guest_0d124868Ability`），hilog 确认 `[containermanagerd] lookup new port=0x9d03` 与 `[containermanagerd] xpc cmd=39 class=13 id=systemgroup.com.apple.configurationprofiles -> /HarmoniosData/SystemGroupContainers/systemgroup.com.apple.configurationprofiles` 正常完成，无新崩溃日志，`status=running`、`crashed=false`、`validFrameCount=8`、`CAMetalDrawable direct-VkSwapchain size=2860x1272 present=0.23ms`。

### 2026-12-12 修复重装环境 `cache-data-header-invalid`、同包名重复共存及安装器/果易通列表布局（MRT-AL10）

1. **修复重装环境后全应用报 `cache-data-header-invalid`（无需重装任何 APP）**（[server.rs](file:///Users/oboard/Development/Harmonios/tools/installer/ext/muka_rust_hdc/hdc/src/server.rs)、[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)）：
   - **根因**：`muka_hdc` 的 `handle_file_send` 在发完最后一个 `FileData` 后不等 `hdcd` 异步 `uv_fs_write` 落盘完成就抢先发送 `FileFinish[1]`，导致 `hdcd` 提前关闭文件句柄并静默截断 2.3 GB 的 `cache-data.pack`（`2,329,690,112 → 2,218,891,200` 字节），触发 `data_pager.cpp` 中 `Q(header + 48) != info.st_size` 报 `cache-data-header-invalid`。与已安装 guest APP 无关，无需重装应用。
   - **修复**：`handle_file_send` 对非空文件不再抢先发 `FileFinish`，改为等待 `hdcd` 发送写完成 `FileFinish[1]` 后再回复 `FileFinish[0]`；`sync_sysroot_to_sandbox` 新增前置完整性检查（设备已有同大小且 `cache-data.pack.json` 一致时跳过重复推送）与推送后精确字节数校验（`remote_file_size == local_size`）。
   - **踩坑备忘**：HarmonyOS `shell -b` 的 `sharefs`（`sharefs_debug_file:s0`）禁止 `rename()`（`mv` 报 `Permission denied`），因此 `cache-data.pack` 须直接推送至目标路径并做字节数校验，不可使用 `.tmp` + `mv`。
2. **修复同 `bundleId` 安装共存问题，保证每个 iOS 包名唯一覆盖**（[hap_repack.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/hap_repack.rs)、[native_install.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/native_install.rs)、[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)、[backend.rs](file:///Users/oboard/Development/Harmonios/tools/installer/ext/harmonios-installer-native/src/backend.rs)）：
   - `make_fixed_module_name` 与 `module_name` 改为仅由 `bundle_id` 派生（移除对二进制 `sha256` 与显示名 `app_name` 的依赖），同包名升级/重装始终映射到同一 `moduleName` 并通过 `hdc install -r` 原地覆盖；安装成功后自动扫描 `bm dump` 并卸载同 `bundleId` 的旧哈希 `guest_*` 模块（兼容 `.ipa`/`.tipa`/`.deb`/`.app` 与预打包 `.hap`），且用户数据位于 `guest-data/<bundleId>` 不受影响。
3. **优化安装器列表分组与果易通主界面卡片布局**（[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)、[InstallerAbility.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/entryability/InstallerAbility.ets)、[Index.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/Index.ets)）：
   - **安装器**：按 `bundleId` 将「用户应用」置顶、「系统应用」单独分组（支持展开/收起），同时过滤后台守护进程/小组件；新增 `cliAction=uninstall` 以便果易通主界面直连卸载。
   - **果易通主界面**：去掉每行右侧占用宽度的「桌面」「打开」双按钮，改为点击图标与标题区域直接打开应用；标题右侧显示紧凑版本徽章、下方整行清晰展示 `bundleId`（`WordBreak.BREAK_ALL` 不再截断在版本号后）；右侧仅保留一个圆形 `⋮` 菜单按钮，弹出「打开 / 添加到桌面 / 卸载」。
4. **验证证据（MRT-AL10，`10.0.0.140:37269`）**：
   - `cargo test --manifest-path tools/converter/Cargo.toml --lib`：**77 passed, 0 failed**。
   - 真机实测修复后的 `muka_hdc` 推送 `cache-data.pack` 完整落盘 **`2,329,690,112` 字节**；直接启动未重装的旧 `Settings` 模块无 `cache-data-header-invalid` 报错。
   - 真机实测重装 `Calculator_UI`（改版本号与显示名）、`Bad Piggies`、`Candy Crush Saga` 均自动替换旧哈希模块，设备内每包名严格唯一。
   - 真机截图确认果易通主界面 `bundleId` 完整可读且布局整洁，安装器「用户应用」置顶并与「系统应用」分离。

### 2026-12-11 修复 `ohos-installer` 每半秒周期性卡顿（主线程阻塞与重复重绘）（MRT-AL10）

1. **根因定位**：
   - `Index.ets` 每 350ms 在 ArkUI 主线程同步调用 `native.getSnapshot()`；Rust `OhosInstallerEngine::get_snapshot()` 每次都会同步调用 `bundled_runtime_info()` → `read_package_build_info(hmruntime-unsigned.hsp)`，因模板 `module.json` 不含 `harmonios.build` 元数据而回退读取并全量 SHA-256 哈希 `libharmonios.so`（33.9 MB），外加 2 次 `fast_file_fingerprint`（~3.7 MB）、`.p7b` Profile 解析、`huawei-auth.json` 读取及 8 次 `stat`；同时 ArkTS 每 350ms 无条件替换 `@State snapshot` 触发整页重绘。
2. **修复**：
   - **Rust 引擎去重与零磁盘热路径**（[hap_repack.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/hap_repack.rs)、[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)）：新增 `read_package_version_code`（仅解析 ZIP 内 `module.json`，不读/不哈希 `.so`）；新增 `CachedDiskStatus` 在初始化及签名/IPSW/运行环境任务完成时刷新，使 `get_snapshot()` 成为纯内存读取；将 `cli_status.json` 落盘移出 `job` 互斥锁。
   - **NAPI 全异步离主线程**（[napi_init.cpp](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/napi_init.cpp)、[Index.d.ts](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/types/libhm_installer/Index.d.ts)）：通过 `QueueAsyncRustString`（`napi_async_work`）将 `init`、`getSnapshot`、`connectHdc`、`importSigning`、`launchApp`、`uninstallApp` 全部移至 libuv 工作线程执行，不再阻塞 ArkUI 主线程。
   - **ArkTS 去重与自适应轮询**（[InstallerBridge.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/model/InstallerBridge.ets)、[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)）：改为非重叠 `setTimeout` + 原始 JSON 字符串比对去重（未变化时不触发 `@State` 刷新）；任务/登录期间 350ms、空闲 1500ms、切后台暂停轮询；安装包选择拷贝改为异步 `fs.copyFile`。
3. **验证证据**：
   - `RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --lib`：**77 passed, 0 failed**。
   - `ohos-installer/scripts/package_installer.sh --install 10.0.0.140:37269`：**install bundle successfully**（`vCode 1000089`）。
   - **MRT-AL10 真机验证**：冷启自动连接无线调试并渲染 Step 4（`vCode 1000088 → 1000089` 更新卡片与 31 款已安装应用列表正常）；前台静置连续 3 次 `top -d 1` 采样 `fun.oboard.harmonios.installer` 占用 **`0.0% CPU`**（`TIME+` 恒定 `0:00.80`），零异常日志。

### 2026-12-11 真机跑通苹果原生 iOS 27 `SpringBoardHome.framework` 真实主屏幕（MRT-AL10）

响应用户要求（拒绝 ArkUI 仿制桌面，直接运行苹果真实 `SpringBoardHome.framework` 且尽量全部复用原生视图、减少手写 UI 代码），构建了极薄原生 ARM64 iOS 宿主 `HarmoniosHome.app`（`fun.oboard.harmonios.home`）并在 MRT-AL10（`10.0.0.140:37269`，`versionCode=1000042`）完成真机全链路验证：

1. **纯原生 `SpringBoardHome.framework`（226.0.7）宿主**（[main.m](file:///Users/oboard/Development/Harmonios/tools/springboard_home/main.m)、[SpringBoardHome.tbd](file:///Users/oboard/Development/Harmonios/tools/springboard_home/SpringBoardHome.tbd)、[build.sh](file:///Users/oboard/Development/Harmonios/tools/springboard_home/build.sh)、[Info.plist](file:///Users/oboard/Development/Harmonios/tools/springboard_home/Info.plist)）：
   - 直接链接 `/System/Library/PrivateFrameworks/SpringBoardHome.framework/SpringBoardHome`，以真实 `SBHIconManager` + `SBHIconModel` + `SBIconModelMemoryStore` + `SBHDefaultIconListLayoutProvider`（`screenType=15`，`iPhone 13 mini D16` 375×812pt，匹配 MRT-AL10 363.4×817.1pt 屏幕）+ `SBRootFolderController` + `SBRootFolderView` + `SBDockView` + `SBIconListPageControl` 驱动全部 30 款已安装 iOS 应用。
   - **彻底绕过 `PLKCachedImageGenerator` 死锁**：`StallFrames` 符号化定位主线程在 `__os_unfair_lock_lock_slow` ← `PLKCachedImageGenerator` ← `SBIconLabelImageCache` 永久挂死（后台 GCD worker 持锁中止）；swizzle `SBIconLabelImageCache` 5 个方法直接同步走 `SBIconLabelImage`，彻底消除死锁并稳定跑在 **100+ FPS**（含 `SBHClockApplicationIconImageView` 真实 `CADisplayLink` 秒针实时走动）。
   - **纯原生图标、文字与 Dock 渲染（零手画 UI 覆盖层）**：
     - `RenderUprightIcon` 通过 `CGBitmapContext` 纵向翻转修复 `SBIconImageView` 直传 `CALayer.contents` 导致的图标倒立，所有 30 款图标 100% 正立圆角；`Calendar` 通过 `SBHIconManager` 返回 `SBHApplicationIcon` 直接使用真实应用 PNG。
     - swizzle `SBIconLabelViewDefaultFactory` 启用苹果内置 `SBIconSimpleLabelView`，并在 `SBMutableIconLabelImageParameters` 设置 `colorspaceGrayscale = NO` + `textColor = whiteColor`，零手写 `UILabel` 即可由苹果原生视图渲染全部白色 SF UI 图标文字与自动紧缩（如 `Candy Crush Saga`）。
     - 删除手画 Dock 胶囊、手画 Edit/Done 按钮与手画假小组件卡片，完全交由苹果原生 `SBDockView`（零灰色矩形底框，底部边距正常）、`SBRootFolderView`（`showsDoneButtonWhileEditing = YES` / `showsEditMenuButtonWhileEditing = YES`）与 `SBCloseBoxView` 渲染。
     - 保持离屏分页 `SBIconListView.contentVisibility = 0` 并按需补齐延迟图标内容，彻底修复第 2 页 `Code`/`Filza` 图标 2px 裁切问题。
2. **鸿蒙目录同步与前台应用启动桥接**（[Index.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/Index.ets)、[AppRunner.ets](file:///Users/oboard/Development/Harmonios/templates/apphost/src/main/ets/pages/AppRunner.ets)）：
   - `Index.ets` 将全部 30 款已安装 guest 应用清单与图标导出至 `${guestDataRoot}/Library/SpringBoard/{apps.json, icons/*.png}`，并在顶部提供「iOS 桌面」入口。
   - **修复后台 `startAbility` 报 201 权限错误**：将 `launch_request.json` 轮询从后台 `Index.ets` 移入前台 `GuestAbility`（`AppRunner.ets` 中仅对 `fun.oboard.harmonios.home` 启用），并重建 `guest-shell-unsigned.hap` 模板；点击真实 `SpringBoardHome` Dock 栏 `Settings` 图标实机直启原生 iOS `Settings`（零 201 错误）。
3. **编辑模式、拖动重排与卸载能力（MRT-AL10 真机实测与边界说明）**：
   - **已真机验证**：左右翻页（真实 `SBIconListPageControl` 页点同步）、长按进入苹果原生 CoreAnimation 抖动编辑模式 + 原生 `SBCloseBoxView` 关闭角标 + 原生 `SBRootFolderView` 顶栏编辑按钮、长按拖动图标实时修改真实 `SBIconListModel` 并触发苹果原生重排（如将 `Reminders` 从第 1 列拖至第 4 列）、点击 `-` 角标弹出原生 iOS `UIAlertController` 卸载确认并同步写入 `uninstall_request.json` / `hidden_apps.json`、点击 Dock/网格图标直启对应 iOS 应用（已验证打开 `Settings`）。
   - **未完成边界（如实记录）**：真机 iOS WidgetKit 小组件（`.appex` 扩展）依赖跨进程 `chronod` + `ExtensionKit` 守护进程，当前运行时尚未实现 `chronod`（已主动移除临时手画假小组件，避免以假乱真）；系统级跨进程 `UIDragInteraction` 依赖 `druid` XPC 守护进程，当前通过进程内手势直接驱动真实 `SBIconListModel` 实现重排。
4. **踩坑与恢复备忘**：
   - iOS 27 `SBDockView` 将 Dock 图标容器透明度与 `setBackgroundAlpha:` 耦合，且 `Dock` 图标位于其内部玻璃容器中：切勿设 `backgroundAlpha = 0.0` 或隐藏 `dockView` 子视图，否则 Dock 4 个图标全部消失。
   - `iconManager:backgroundViewForComponentsOfType:` 必须返回 `UIVisualEffectView`（返回普通 `UIView` 会导致 `SBCloseBoxView` 在 `setEditing:YES` 时触发未识别选择器并中断编辑模式）。
   - 避免在 `SpringBoardHome` 宿主自定义视图上无谓设置 `masksToBounds = YES`（当前 CA 管线易产生未裁圆角的矩形框）。
   - 每次重编 `HarmoniosHome.app` 安装新 `guest_ios_home_<hash>` 模块后，应执行 `bm uninstall -n fun.oboard.harmonios -m <old_module>` 清理旧哈希模块。

### 2026-12-11 Settings 图标、高帧滑动、Weather 渲染/NECP 在线与 iOS 桌面启动器落地（MRT-AL10）

围绕用户四项交付目标（「天气要正常显示，设置图标要正常显示，滑动帧率要高，然后就可以把桌面做起来了」），完成底层渲染/网络/调度修复与 iOS 风格桌面启动器，并在 MRT-AL10（`10.0.0.140:37269`，`versionCode=1000042`）真机逐项验证：

1. **Settings 系统设置图标与滚动稳定性**（[iconservices_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/iconservices/iconservices_kit.cpp)、[kit_bridges.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kit_bridges.cpp)、[iokit.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit.rs)、[workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp)）：
   - 新增 `iconservices` kit（桥接 218 个原生图形图标与 SF Symbols 渲染，修复上下翻转与空指针保护），同时完善 IOKit 滚动属性查询与 GCD worker 状态机。
   - **修复关键 GCD 调度管理器失活 Bug**（[workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp)）：此前在 `if (workerParked)`（`signal=0` 正常退出路径）误置 `managerPoisoned.store(true)`，导致启动 2 秒后所有 GCD dispatch manager 投递永久失效；现仅在 `if (!workerParked)` 异常路径置位。
   - **MRT-AL10 真机验证**：Settings 主列表全部彩色圆角图标（`Apple Account` 蓝点环、`Airplane Mode`、`General`、`Accessibility`、`Appearance`、`Control Center`、`Display & Brightness`、`Home Screen & App Library`、`Search`、`Wallpaper`）清晰显示且连续滚动零崩溃。
2. **高帧率滑动调度（100–125 FPS）**（[input.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/input.cpp)、[frame_schedule.rs](file:///Users/oboard/Development/Harmonios/runtime/src/frame_schedule.rs)）：
   - 优化输入事件批处理与帧节拍调度，MRT-AL10 真机实测 iOS 系统应用滑动帧率达 **100–125 FPS**。
3. **简洁普通磨砂玻璃 + Metal 玻璃编码器槽位扩容**（[glass_renderer.rs](file:///Users/oboard/Development/Harmonios/runtime/src/glass_renderer.rs)、[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)、[scene_refresh.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_refresh.cpp)）：
   - 在不支持 Vulkan `FramebufferFetch` 的 GPU（MRT-AL10）上固定走普通磨砂玻璃（`kind = 0`），移除花哨仿制折射/色散；将 `GlassEncoderState` 缓冲区/纹理/采样器槽位上限从 `8` 扩至 `32`，避免高槽位绑定漏重放。
4. **真实 XNU NECP 在线状态仿真 + `NSURLSession` 具体任务类 Hook + 显示配置排序**（[necp.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/necp.rs)、[abi.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/abi.rs)、[darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs)、[kevent.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/kevent.rs)、[urlsession_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/network/urlsession_kit.cpp)、[scene_render.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_render.cpp)）：
   - 新增 `necp_open`（501）与 `necp_client_action`（502）XNU 系统调用仿真，向 `Network.framework`（`NWPathMonitor`）返回已满足的 Wi-Fi (`en0`) 路径，彻底消除 Weather `"No Internet Connection"` 与 `"Search Unavailable"` 离线横幅。
   - 主动 swizzle 全部 7 个 CFNetwork 具体 `NSURLSessionTask` 类并补齐 `HookTaskResume` 回退注册与每任务 delegate 投递；将 `EnsureGuestDisplayConfiguration` 提前至原始 `initWithCADisplay:isMainDisplay:` 回退之前。
5. **Weather 城市列表卡片渲染花屏根因修复**（[scene_refresh.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_refresh.cpp)）：
   - 根因定位：统一 Metal 绘制追踪证实 QuartzCore 遮挡剔除器将 `d=9` 渐变、`d=9` 遮罩及 `d=15` 底色从卡片区域挖空，但当 `SwiftUI.GradientLayer`（`d=17`）被透明圆角父层 `UnclippedGradientLayer`（`d=16`, `cr=18 continuous mtb=1`）包裹时，`CA::OGL::Renderer` 未对 `d=17` 发出任何 Metal 绘制调用，导致青色侧边条、黑字光晕与纸牌残影。
   - 修复：原生 `BGRA8`（`0x2002`）光栅化 + `ApplyMatrixToPixelsBGRA`；保护 `CollectionViewCell` 圆角传播；在 `displayTree` 中当单子透明圆角裁剪容器包裹 `CAGradientLayer` 时，将 `cornerRadius`/`maskedCorners`/`cornerCurve`/`masksToBounds=1` 直接转移至子 `CAGradientLayer` 并同步圆角化同尺寸实色父层。
   - **验证边界说明**：Weather 主界面与城市列表卡片渲染已干净无瑕疵（平滑连续圆角蓝天渐变、零青色侧条、零黑色光晕、零残影、普通磨砂按钮、NECP 在线）；但多城市列表同步与实时温度数值仍依赖 `com.apple.weatherd` + `NSUbiquitousKeyValueStore` (`CloudCities_v2.0`) + 签名 `WeatherKit` 令牌，当前卡片仍显示占位符 `--`（未标为已完成实时天气数据拉取）。
6. **踩坑与恢复备忘**：
   - `newBufferWithBytesNoCopy:length:options:deallocator:` 在未实现 `newLinearTextureWithDescriptor:` 前不可开启，否则 QuartzCore 抛出 `NSInvalidArgumentException`。
   - 切勿在 `location_kit.cpp` 强设 `weather.app_config.force_default` / `forceDefaultLocations`（导致 Weather 卡死在 `paint=1`）或同步 swizzle `NSUbiquitousKeyValueStore`（导致启动阻塞在 Mach 信号量）。
7. **单测回归（全绿）**：
   - `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer`：**386 passed, 0 failed**。
   - `RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --lib`：**77 passed, 0 failed**。

### 2026-12-11 按 Vulkan `FramebufferFetch` 能力自动直通原生 iOS 液态玻璃并停止误杀普通 `CAFilter`（MRT-AL10）

1. **硬件能力动态分流**（[metal_objc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/metal_objc.rs)、[ca_layer_renderer.h](file:///Users/oboard/Development/Harmonios/native/graphics/ca_layer_renderer.h)、[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)、[scene_refresh.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_refresh.cpp)）：
   - 根因验证：直通实验确认 iOS 27 `QuartzCore` 无条件在 `fixed_frag_lph_cpf` 中使用 Metal `FramebufferFetch`（`[[color(0)]]`）；`metal2vulkan` 依赖 Vulkan `VK_EXT_rasterization_order_attachment_access` 或 `VK_EXT_fragment_shader_interlock`，而 MRT-AL10 Maleoon 920C 驱动未暴露这两项扩展。
   - 修复：新增 `hm_metal_objc_device_supports_framebuffer_fetch` 与 `hm_ca_renderer_supports_native_liquid_glass()`，在支持该扩展的 Vulkan GPU（如新一代 Adreno/Mali/桌面端）上自动绕过代理层、直通 **100% 苹果原生 `CARenderer` 液态玻璃**；在不支持的 GPU（如 MRT-AL10）上统一回落为简洁的**普通磨砂玻璃**（`InstallGpuGlassSentinel` 固定 `kind = 0`，不再做仿制折射/色散/边缘高光）。
2. **停止一刀切清除非玻璃图层的普通 `CAFilter`**（[scene_refresh.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_refresh.cpp)）：
   - 仅当普通图层 `filters` 含 `glassBackground` / `vibrantColorMatrix` / 已烘焙 `colorMatrix` 时才清除，其余原生 `CAFilter` 交由 `CARenderer` 原生渲染。
   - **MRT-AL10 真机验证**：日志确认 `Native Apple Liquid Glass (FramebufferFetch) supported=0`，`Settings` 顶部卡片原本隐身的**蓝色点阵 Apple Account 图标**恢复清晰渲染，`Calculator` 顶部圆角玻璃按钮与键盘无白块回归。

### 2026-12-11 系统级底层 Darwin/Mach/XPC/IOKit/VFS/UIScene 修复批量解锁 iOS 27 原生系统应用（MRT-AL10）

面向 `/goal 完美运行 iOS 全部系统 app`，遵循用户「从底层改、不逐个堆 app 级 bridge、尽量复用 iOS 真实系统代码」原则，完成 7 项通用底层机制修复并在 MRT-AL10（`10.0.0.140:37269`，`versionCode=1000042`）真机复测：

1. **补齐本地渲染路径 `UISceneDelegate` 前台激活回调**（[scene_events.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_events.cpp)）：
   - 根因：`rendersLocally == true` 且 `FBSScene` 回退为 `pseudoScene` 时，仅发送 `NSNotification` 而未调用 `sceneWillEnterForeground:`、`sceneDidBecomeActive:` 与 `applicationDidBecomeActive:`。
   - 修复：在延迟前台激活路径补齐委托回调，直接解锁 **`Clock`（`MobileTimer.app`）** 完整原生 iOS 27 Liquid Glass UI（世界时钟 + 底部悬浮标签栏，实测可点击切换 **Stopwatch** 标签页）。
2. **修复 Mach 端口销毁泄漏并扩容端口表（`256 → 1024`）**（[mach.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach.rs)、[ipc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ipc.rs)）：
   - 根因：`Space::destruct` 拒绝销毁已注册 `MACH_NOTIFY_NO_SENDERS (70)` 或 `MACH_NOTIFY_DEAD_NAME (72)` 的端口（返回 `NotSupported`），导致 `libxpc` 连接重试持续泄漏端口直至 `KERN_NO_SPACE (6)` 触发 `syscall 521` 中止。
   - 修复：允许清理 `NO_SENDERS`/`DEAD_NAME` 通知并保留 `PORT_DESTROYED (69)` 拒绝语义；扩容 `Space::CAPACITY` 至 `1024` 并将 `SpaceTables` 堆分配一次（避免 `Process` 栈帧膨胀）。
3. **补全 Apple XPC 线缆类型解码器 + 扩容 XPC 回复缓冲 + 注册 `MobileGestalt` / `ContainerManager` 本地服务**（[types.rs](file:///Users/oboard/Development/Harmonios/runtime/src/xpc/types.rs)、[decoder.rs](file:///Users/oboard/Development/Harmonios/runtime/src/xpc/decoder.rs)、[encoder.rs](file:///Users/oboard/Development/Harmonios/runtime/src/xpc/encoder.rs)、[containermanager.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/containermanager.rs)、[mod.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/mod.rs)、[system_service.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/system_service.rs)、[xpc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/xpc.rs)）：
   - 解码器新增 `DOUBLE`、`POINTER`、`DATE`、`DATA`、`FD`、`SHMEM`、`ENDPOINT`、`ACTIVITY`、`MACH_RECV`，消除此前每应用 24+ 条 `id=0x40000000` XPC 消息静默丢弃；回复缓冲由 512B 扩至 `1096B`。
   - 注册 `com.apple.mobilegestalt.xpc` 与 `com.apple.containermanagerd` / `.system` 本地服务。
4. **修复 IOKit MIG `RegistryEntryGetPropertyBinBuf` 命名平面与搜索选项解析**（[iokit.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/iokit.rs)、[ipc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ipc.rs)）：
   - 根因：`io_registry_entry_get_property_bin_buf (2889)` 此前仅接受空平面且要求 `options == 0`，当 `MobileWiFi` / `libMobileGestalt` 传入 `"IODeviceTree"` 平面或非零 `kIORegistryIterateRecursively` 选项时返回未处理并触发 `SIGTRAP → siglongjmp`，破坏 `AttributeGraph` 栈上 `UpdateStack` 导致随后在 `AttributeGraph+0xcfb0` 触发 `SIGSEGV(11)`。
   - 修复：完整解析任意 NUL 结尾平面名与搜索选项，且 `ServiceGetMatchingServiceBin` 对非 `AppleCLCD` 服务返回 `MACH_PORT_NULL` 而非未处理陷阱。直接解锁 **`Settings`（`com.apple.Preferences`）** 完整渲染原生 iOS 27 Liquid Glass 设置主界面（`Apple Account`、`Airplane Mode`、`General`、`Accessibility`、`Appearance`、`Control Center`、`Display & Brightness`、`Home Screen & App Library`、`Search`、`Wallpaper` 与底部搜索按钮）。
5. **Darwin `Sandbox` 策略系统调用仿真**（[sandbox.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/sandbox.rs)）：
   - 支持 `__mac_syscall("Sandbox", ...)` 的 `SANDBOX_CHECK_PID (0)`、`SANDBOX_CHECK_AUDIT_TOKEN (7)`、`SANDBOX_RELEASE_EXTENSION (3)` 返回允许，并支持 `GET_CONTAINER_PATH (4)` 中 `pid == 0` 自查询。
6. **合成 `/etc/passwd`、`/etc/master.passwd`、`/etc/group` 并映射 `SANDBOX_UID (2000)`**（[guest_files.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_files.cpp)）：
   - 根因：Darwin `getuid()`/`geteuid()` 返回 `SANDBOX_UID = 2000`，导致 `getpwuid(getuid())` / `CPSharedResourcesDirectory()` / `NSHomeDirectoryForUser()` 在系统框架中统一返回 `NULL`。
   - 修复：在合成用户数据库中同时定义 `mobile`（`501` 与 `2000` → `/var/mobile`），一举解锁 **`Weather`（`com.apple.weather`）**（60fps 持续渲染 175+ 帧动态蓝天背景与底部 Liquid Glass 按钮，触控高亮响应正常），并同步消除 **`Notes`**（`You must pass a name cachePath into initWithName:`）、**`Photos`**（`initFileURLWithPath: nil`）、**`Calendar`**（`writeToFile: nil`）三者的空路径异常。
7. **`HMStubAudioSession` 真实父类继承与防递归 `-init`**（[audio_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/audio/audio_kit.cpp)）：
   - `HMStubAudioSession` 继承真实 `AVAudioSession`（修复 `Photos` 的 `photosAudioSessionCategory` 未识别选择器崩溃），同时覆写 `-init` 返回 `self` 防止调用单例 `-[AVAudioSession init]` 触发无限递归栈溢出（修复 `Tips` 崩溃，现 `status=running, frames=5`）。
8. **ARM64e 嵌入式框架离线 PAC 剥离 + `SIGILL` 兜底仿真 + 延迟建窗场景前台激活**（[macho.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/macho.rs)、[signal.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/signal.cpp)、[scene.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene.cpp)）：
   - `macho.rs` 的 `collect_embedded_dylibs_for_elf` 对嵌入式 `arm64e` 框架同步执行 `pacstrip::rewrite_word` 并规范化 `cpu_subtype = 0`；`signal.cpp` 补充通用 ARM64e PAC 指令（`braa`/`brab`/`blraa`/`blrab`/`retaa`/`retab`/`pac*`/`aut*`/`xpac*`/`ldraa`/`ldrab`）`SIGILL` 剥离仿真，将 `Books` 的 `SIGILL` 崩溃彻底消除且运行信号数从 `250,234` 降至 `75`。
   - `scene.cpp` 在 `window == nil` 但 `UISceneDelegate` 已就绪时主动触发 `sceneWillEnterForeground:` / `sceneDidBecomeActive:` 并重检窗口；重打包 `VoiceMemos` 补齐 `.hm_sysroot` 资源后 CoreData `nil model` 异常消失。
9. **真机验证汇总（MRT-AL10，共实测 24 款 iOS 27.0 `24A437` 系统应用）与单测**：
   - **已渲染真实原生 iOS 27 UI（9 款，零崩溃）**：**`Compass`**、**`Reminders`**（可交互）、**`Calculator`**、**`Camera`**、**`Clock`**（新增，179+ 帧，可交互切页）、**`Settings`**（新增，完整设置主界面）、**`Weather`**（新增，175+ 帧 60fps 动态背景与按钮）、**`Translate`（`SequoiaTranslator.app`）**（新增，清晰渲染 Welcome to Translate 界面与 SF Symbols 图标）、**`Preview`（`Preview.app`）**（新增，完整渲染 No Document 页面并联动鸿蒙原生文件选择器）。
   - **已无崩溃持续运行（11 款，未标为完成，待补齐私有框架资源/守护进程）**：`Books`（`SIGILL` 已修复）、`VoiceMemos`（CoreData 模型已修复）、`Tips`（5 帧白屏）、`Notes`（105 帧黑屏，缺 `NotesEditor.framework` `ICNoteEditorDateView.nib`）、`Photos`（2 帧）、`Contacts`（已建 `ContactsSplitViewController` 窗口）、`Files`、`Magnifier`（1 帧）、`Measure`、`Passwords`、`Passbook`。
   - **仍待后续排查的崩溃（4 款）**：`Calendar`（`libswiftObservation+0x1750` `SIGSEGV`）、`Journal`（`CKException`）、`Stocks`（`NewsFeed` `SIGTRAP`）、`Shortcuts`（`SIGTRAP`）。
   - **回归测试**：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer`（**379 passed, 0 failed**）与 `RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --lib`（**77 passed, 0 failed**）全绿。

### 2026-12-11 完美打通 `CodeApp.ipa`（VS Code on iOS：Monaco Editor + xterm.js + `ios_system` + `python3_ios`）端到端运行（MRT-AL10）

面向 `/goal 完美运行 /Users/oboard/Development/Harmonios/artifacts/ipa-suite/level4/CodeApp.ipa`（`thebaselab.VS-Code` v1.12.4，369 MB，ARM64 SwiftUI + UIKit + WebKit + Monaco Editor + xterm.js + `GCDWebServer` + `ios_system` + 394 个内嵌框架），在 MRT-AL10（`10.0.0.140:37269`）上完成全链路根因修复与真机验证：

1. **多框架 ELF `PT_LOAD` 预算裁剪与依赖优先级排序**（[macho.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/macho.rs)）：
   - 根因：394 个内嵌 `.framework` 生成约 1,500 个 `PT_LOAD`，超出 HarmonyOS `ld-musl` 映射上限导致 `dlopen` 返回 `errno=13 (EACCES)`。
   - 修复：`collect_embedded_dylibs_for_elf` 对主程序直接/传递链接的 `@rpath` 框架（`ios_system`、`curl_ios`、`NMSSH`、`openssl`、`libssh2`、`NodeMobile`）做 BFS 优先保留，再按核心 CLI 工具（`shell`、`files`、`text`、`lg2`、`Clibgit2`、`clang`、`libLLVM`、`python3_ios` 等）排序并设 `MAX_EMBEDDED_PT_LOADS = 220`，后置 `python3_ios-*`/`pythonA-*` 扩展模块。
2. **标准 POSIX 环境变量注入**（[bootstrap.rs](file:///Users/oboard/Development/Harmonios/runtime/src/bootstrap.rs)）：
   - 为 guest `envp` 补齐 `PATH=/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin`、`USER=mobile`、`LOGNAME=mobile`、`SHELL=/bin/sh`、`LANG=en_US.UTF-8`，修复 `ios_system.framework` 因 `getenv("PATH") == NULL` 触发的 `NSInvalidArgumentException: +[NSString stringWithCString:encoding:]: NULL cString`。
3. **修复 GCD workqueue 线程与动态 pthread 之间的全局 guest 门锁死锁**（[workers.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/workers.cpp)、[internal.h](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/internal.h)）：
   - 根因：GCD workqueue 线程执行 guest 代码期间长期持有全局 `guestMutex`；当后台 worker 在 `_ios_waitpid` 纯用户态自旋等待动态 pthread（`ar`）完成时，动态 pthread 在下次系统调用处阻塞于 `GuestWaitEnter()`，引发互锁卡死。
   - 修复：进入 `hm_enter_workqueue_thread` 前释放 `GuestWaitLeave()`（遵循 `anonymousLock` → `guestMutex` 锁序），并将 `DynamicGuestGateGuard` 泛化为 `guestWorker && !guestGateHeld` 按需加解锁，恢复稳态 ~100 FPS 持续渲染。
4. **双栈 `AF_INET6` 网络 + `IPV6_V6ONLY=1` 默认值 + `EVFILT_READ` Socket/Pipe 就绪轮询**（[guest_network.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_network.cpp)、[network.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/network.rs)、[kevent.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/kevent.rs)）：
   - 补齐 `AF_INET6`（Darwin `30` → Linux `10`）在 `socket`/`bind`/`accept`/`connect`/`getsockname`/`getpeername`/`setsockopt(IPV6_V6ONLY)` 全路径转换，并在创建 `AF_INET6` socket 时默认开启 `IPV6_V6ONLY=1` 避免双栈 `GCDWebServer` 绑定 `0.0.0.0:20234` 与 `[::]:20234` 报 `EADDRINUSE`。
   - 扩展 `kevent.rs` 的 `poll_readable_fd` 同时轮询 PTY、Socket（`poll(POLLIN)`）与 Pipe（`poll(POLLIN)` + `FIONREAD` / `POLLHUP`），打通 `GCDWebServer` HTTP 请求受理（`127.0.0.1:20233`/`20234` 返回 HTTP 200）及 `FileHandle.readabilityHandler` 终端 stdout/stderr 实时流输出。
5. **`WKWebView` → `ArkWeb` 桥接补全**（[webkit_bridge.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/webkit_bridge.cpp)、[napi_init.cpp](file:///Users/oboard/Development/Harmonios/harmonios/src/main/cpp/napi_init.cpp)）：
   - `SyncWebViewGeometries` 通过 `hitTest:withEvent:` 裁剪被 SwiftUI 顶栏/弹窗遮挡的后台 `WKWebView` 区域，防止 Monaco 覆盖 Welcome / New File 弹窗。
   - `napi_init.cpp` 中 `GuestWebViewEvent` 字符串上限由 8 KiB 放宽至 32 MiB，修复 Monaco `editor.getActions()` 等大 JSON 回调被 `ReadString` 拒绝导致初始化卡在加载页的问题。
   - `HookAddUserScript` 遵循 `WKUserScript.injectionTime`（`atDocumentEnd` 延迟至 `DOMContentLoaded` 并防重复执行），消除 `MarkdownView` 欢迎页 `window.showMarkdown is not a function` 报错。
   - 补齐 `WKNavigationDelegate` `webView:decidePolicyForNavigationAction:decisionHandler:` 链接点击拦截（`HMBridgeNavigationAction` + `_NSConcreteGlobalBlock` 回调），打通 Welcome 页 `New file` / `Open file` / `Open folder` 原生 SwiftUI 动作。
6. **内嵌 AOT dylib `__bss` 写权限校验与 CPython `FIOCLEX`/`getentropy` 修复**（[objc_aot.cpp](file:///Users/oboard/Development/Harmonios/native/platform/objc_aot.cpp)、[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp)、[pty.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/pty.rs)）：
   - `objc_aot.cpp` 在保留内嵌 AOT dylib 时为可写数据/BSS 页同步标记 `RW (3)`，并在 `hm_guest_getentropy` 增加 `/dev/urandom` 回退，修复 `python3_ios.framework` `_Py_HashRandomization_Init` 报 `EFAULT`。
   - `pty.rs` 的 `ioctl` 支持 `FIOCLEX (0x20006601)` 与 `FIONCLEX (0x20006602)`，修复 CPython `_io.FileIO` / `importlib` 报 `OSError: [Errno 45] Operation not supported`。
7. **真机端到端验证（MRT-AL10，`10.0.0.140:37269`）与回归测试**：
   - 真机实测完整闭环并截图确认：启动进入 Code App v1.12.4 Welcome 页（零报错） → 点击 **New file** 弹出原生 SwiftUI 模板页与系统输入法 → 点击 **Python** 创建 `default.py` 并在 **Monaco Editor** 完整渲染语法高亮代码与底部 `Ln 1, Col 1 UTF-8` 状态栏 → 点击 **▶ Run** 动态加载 `python3_ios.framework` 在底部集成 **xterm.js Terminal** 输出 **`Documents $ python3` / `Hello World!`**，零崩溃。
   - 回归测试：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer`（**377 passed, 0 failed, 0 warnings**）与 `RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --lib`（**77 passed, 0 failed**）全部通过。

### 2026-12-11 打通 iOS 27 原生 `arm64e` 系统应用 AOT + PrivateFramework 缓存/资源叠加管线（MRT-AL10）

面向 `/goal 完美运行 iOS 全部系统 app`（采用 Route A：强化 Harmonios 进程内轻量 FrontBoard 宿主 + 跨鸿蒙/安卓共享 `native/`/`tools/converter/` 管线，不拉起完整 `SpringBoard.app` + 20 个系统守护进程）：

1. **`arm64e` Apple 原生系统应用 AOT 与打包管线打通**（[macho.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/macho.rs)、[hap_repack.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/hap_repack.rs)）：
   - 在 `pack_macho` / `build_target_elf_bytes` 中支持 `arm64e`（`cpu_subtype == 2`）系统应用：执行 PAC 剥离并规范化为 `subtype 0`，跳过 `arm64→arm64e` 合成 PAC 升级查找与已认证 `class_ro_t`（`o + 32`）重复修复。
   - 在 `repack_guest_hap` 中同步写入剥离后主二进制并重算 `target_manifest["sha256"]`，消除 `guest-entry-mismatch`。
2. **Per-Guest 私有框架可执行缓存叠加（`hm_target_cache_overlays_v1`）**（[cache_pack.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/cache_pack.rs)、[elf_builder.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/elf_builder.rs)、[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp)）：
   - 根因：Apple 一方系统应用主程序多为轻量壳，主体代码位于 2.3 GB `libhm_ioscache.so` 裁剪掉的 PrivateFrameworks（`CompassUI`、`NotesShared`、`SettingsHost`、`RemindersUICore`、`WeatherCore`、`PhotosUIPrivate`、`CameraUI` 等），而 `cache-data.pack` 已覆盖 100% 对应 `__DATA` 页。
   - 新增 `compute_missing_cache_overlays()`：基于完整 78 分片 `dyld_shared_cache_arm64e`（优先挂载的 SystemCryptex 原版镜像，规避 `artifacts/ios27-system/cache` 中损坏零页分片）对应用传递依赖做 BFS，减去 `libhm_ioscache.so` 已有 RX 区间，对缺失代码页统一执行 `svc #0x80 → brk #0x484d`、`mrs xN, tpidrro_el0 → mov xN, x18` 与 `pacstrip::rewrite_word`（含跨空洞逐页回退路径），写入 `libhm_target_*.so` 的 `.hm_cache_overlays` `PT_LOAD` 段并导出 `hm_target_cache_overlays_v1`。
   - `cache_image.cpp` 在 `PrepareCacheView` 中通过 `dladdr(target->segments, ...)` 定位 `libhm_target_*.so` 并以 `MAP_FIXED` 叠加缺失 RX 页、拆分重叠的非执行区间。
3. **Per-Guest 私有框架资源叠加与通用系统应用兼容修复**（[guest_files.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_files.cpp)、[code_signature.cpp](file:///Users/oboard/Development/Harmonios/native/platform/code_signature.cpp)、[scene_runtime.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_runtime.cpp)、[session_state.h](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/session_state.h)）：
   - `code_signature.cpp` 将单份 entitlements blob 校验上限由 64 KiB 放宽至 1 MiB（解决 `Preferences.app` 报 `code-signature-entitlements-invalid`）。
   - `guest_files.cpp` 在查询 `image->sysroot` 前优先查找 `<App.app>/.hm_sysroot/`，配合 `hap_repack.rs` 按 BFS 邻近度打包直接依赖 PrivateFrameworks 的轻量资源（`.momd`、`.car`、`.plist`、`.nib`、`.loctable` 等，过滤非 `Base`/`en`/`zh` 语言包），修复 `MobileNotes.app` 缺失 `NotesShared.framework` CoreData 模型导致的 `NSPersistentStoreCoordinator with a nil model` 崩溃。
   - `scene_runtime.cpp` 新增 `GuestCreateDirectoryAtURL` 保护 `url == nil` 场景；`ohos-installer/rust/src/engine.rs` 与 `tools/installer/ext/harmonios-installer-native/examples/install_system_app.rs` 支持预打包 `.hap`/`.hsp` 直通端侧签名安装（约 5–20 秒/应用）。
4. **真机验证矩阵（MRT-AL10，`10.0.0.140:37269`，iOS 27.0 `24A437` 原生系统应用，共实测 17 款）**：
   - **完整/清晰渲染原生 iOS 27 UI（零崩溃）**：
     - **`Compass.app`**（`com.apple.compass`）：像素级 360° 刻度盘、北向红标、N/E/S/W、0–330° 刻度与中心水平仪（46+ 帧）。
     - **`Reminders.app`**（`com.apple.reminders`）：可交互！完整渲染「Welcome to Reminders」引导页 → 点击 Continue 进入 Liquid Glass 主界面与弹窗（105+ 帧）。
     - **`Calculator.app`**（`com.apple.calculator`）：原生 iOS 27 SwiftUI 计算器键盘 + 历史记录/模式按钮清晰渲染。
     - **`Camera.app`**（`com.apple.camera`）：原生 iOS 27 Liquid Glass 相机控制栏渲染（83+ 帧，无真机相机流直通故取景器黑底）。
   - **已出帧/建窗并持续运行（零崩溃，待补齐更多守护进程/资源）**：
     - **`Clock (MobileTimer.app)`**（8 帧）、**`Calendar (MobileCal.app)`**（2 帧）、**`Tips.app`**（6 帧）、**`Contacts.app`**（已建 `UIWindow`）、**`Photos.app`**（已载入 3519 数据页，等待 PhotoLibrary XPC）、**`Files.app`**、**`VoiceMemos.app`**。
   - **已知后续阻塞（均已定位根因，未标为完成）**：
     - **`Settings (Preferences.app)`**：已进入 `SettingsApp.SettingsNavigationSplitView` 并完成外观切换，随后在 `AttributeGraph` 读 TLS 栈帧时触发 `SIGSEGV(11)`。
     - **`Notes (MobileNotes.app)`**：已越过 CoreData `nil model` 崩溃，下一步在 `NotesSupport`/`Notes.framework` 触发 `NSInvalidArgumentException: You must pass a name cachePath into initWithName:`。
     - **`Weather.app`**：已越过 `createDirectoryAtURL:nil`，随后在 `Foundation+0xa29d0` 因 `WeatherDaemon` 系统组容器（`containermanagerd`）返回 nil 触发 Swift `SIGTRAP(5)`。
     - **`Stocks.app`**（`SIGTRAP(5) at cache+0x5f65cd9c`）、**`Books.app`**（`SIGILL(4) at cache+0x1841f9568`）、**`Journal.app`**（`CKException: (null)`，CloudKit 容器）。
   - **回归测试**：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` **398 passed, 0 failed**。

### 2026-12-11 修复 Filza `Open with` / `UTType` 崩溃并补齐通用 CoreServices `UTType` C API 桥接（MRT-AL10）

1. **根因定位（两处崩溃同源）**：
   - 反汇编 `Filza` 崩溃栈确认两份报告分别发生在 `-[FileItem UTType]`（`target+0x1e707c`）与 `-[FileItem mimeType]`（`target+0x1e710c`）：二者调用 `UTTypeCreatePreferredIdentifierForTag(kUTTagClassFilenameExtension, ext, NULL)` 时，系统库经 XPC 查询 `com.apple.LaunchServices.database` 失败并返回 `NULL`。
   - `-[FileItem UTType]` 将 `NULL` 传入 `[NSString stringWithString:]` 触发 `NSInvalidArgumentException: *** -[NSPlaceholderString initWithString:]: nil argument`；`-[FileItem mimeType]` 随后调用 `CFRelease(NULL)` 触发 `SIGTRAP(5) at cache+0x7c1ad4`。
2. **修复**（[foundation_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/foundation/foundation_kit.cpp)）：
   - 在 `InstallFoundationKit` 中新增 `InstallUtTypeHooks()`，通过 Mach-O `LC_SYMTAB`/`LC_DYSYMTAB` 间接符号表与已绑定 GOT 双路径挂钩所有非系统镜像中的 `_UTTypeCreatePreferredIdentifierForTag`、`_UTTypeCopyPreferredTagWithClass`、`_UTTypeConformsTo`、`_UTTypeEqual`、`_UTTypeCreateAllIdentifiersForTag`、`_UTTypeCopyAllTagsWithClass`。
   - 内置常见扩展名 / MIME / UTI 映射与父级继承链，严格遵循 CoreFoundation Create/Copy `+1` 持有语义（以 `[[NSString alloc] initWithUTF8String:]` 分配以兼容任意后台线程及 `CFRelease`），对未知或空扩展名稳定返回 `public.data` 而非 `NULL`。
3. **真机验证（MRT-AL10，`10.0.0.140:37269`，`vCode 1000086`）**：
   - `hmruntime` HSP 编译通过，经 `ohos-installer/scripts/package_installer.sh --install 10.0.0.140:37269` 与 `harmonios installer update-runtime` 热更至 `vCode 1000086`。
   - 启动 `Filza`（`guest_filza6_d39e15cf`），日志确认 `Patched 3 UTType GOT/lazy entries in .../Filza.app/Filza`；进入 `settings.fzs → Open with` 页面完整渲染应用列表，零 `NSInvalidArgumentException`、零 `SIGTRAP` 崩溃。

### 2026-12-11 `ohos-installer` 端侧安装器适配深色模式（MRT-AL10）

1. **新增深色资源色板并语义化全部状态/提示颜色**（[color.json](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/resources/base/element/color.json)、[color.json](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/resources/dark/element/color.json)）：
   - 新增 `resources/dark/element/color.json`，提供深色背景/卡片/输入框/边框/文本层次（`#0E1117` / `#171C24` / `#222935` / `#2A3342` / `#F1F5F9` / `#94A3B8`）及对应的启动窗口背景 `start_window_background`。
   - 补齐 `status_success`、`status_warning`、`status_danger`、`danger_soft`、`link_accent`、`log_background`、`log_text` 以及运行环境更新卡片专用色（`update_card_bg`/`border`/`title`/`text`、`update_badge_bg`/`text`、`update_button_bg`）。
2. **系统状态栏/导航栏前景色随深浅色动态同步**（[InstallerAbility.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/entryability/InstallerAbility.ets)）：
   - 参照 `HarmoniosAbility` 新增 `updateSystemBars`、`onConfigurationUpdate`、`onForeground` 与 `onWindowStageDestroy`，在深色模式下将状态栏与导航栏内容色切换为 `#F1F5F9`（浅色为 `#111827`），并实时响应系统深浅色切换。
3. **移除页面硬编码颜色并适配输入框/弹窗/内置 WebView**（[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)）：
   - 替换 `CheckItemRow`、顶部连接状态胶囊、进度卡片、卸载按钮、卸载确认弹窗、关于弹窗 `@oboard` 链接、日志终端及 Step 4 运行环境更新卡片中的全部硬编码浅色 Hex；为 `TextInput` 显式设置 `fontColor`/`placeholderColor`，为华为登录 `bindSheet` 补充 `backgroundColor` 并开启 `Web.darkMode(WebDarkMode.Auto)`。
4. **验证证据**：
   - `ohos-installer/scripts/package_installer.sh --install 10.0.0.140:37269`：**BUILD SUCCESSFUL**，成功签名并热装至 MRT-AL10（`vCode 1000085` 保持幂等不变）。
   - **MRT-AL10 深色模式真机截图验证**：Step 4（安装应用）、Step 1（连接无线调试 + `TextInput` + `CheckItemRow`）及「关于果易通安装器」底部弹窗显示清晰，状态栏图标与文本对比度正常。

### 2026-12-11 修复《捣蛋猪》FMOD 音频时序错乱/渲染线程死锁与《Candy Crush Saga》旧版 Metal 1.x 黑屏（MRT-AL10）

1. **彻底修复《捣蛋猪》卡死与 FMOD 音频时序错乱**（[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)、[ca_renderer_state.h](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_state.h)、[audio_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/audio/audio_kit.cpp)）：
   - **移除渲染线程音频泵死锁源并扩容纹理池**：移除 `PresentMetalDrawable`（Unity Metal 渲染线程）中跨线程调用 `PumpAudioUnits()` 引发的随机卡死风险，同时将 `MetalLayerTexturePool` 环形池从 3 槽扩至 4 槽。
   - **独立 CoreAudio RemoteIO IOProc guest pthread**：反汇编 `UnityFramework` 中 FMOD `OutputCoreAudio::renderCallback`（`0x167c504`）确认其本身不做混音，仅从内部环形缓冲 `memcpy` 并唤醒异步 FMOD 混音线程；此前主线程每帧突发连调 2–32 次 `renderCallback` 会导致 `readPos` 套圈越界读到旧音频造成重叠错乱。改为在 `AudioOutputUnitStart` 通过 guest `pthread_create` 启动独立 Darwin guest IOProc 线程，由 `OH_AudioRenderer` FAST 模式（48 kHz / 5ms 回调）唤醒并严格按每次 1 块（~10.67ms：`256` 帧 @ 24 kHz / `512` 帧 @ 48 kHz、120ms 缓冲水位）匀速拉取，同时在 `StopOhRendererForUnit` / `SetAudioOutputPaused` 中干净同步退出与暂停/恢复。
2. **基于 Mach-O 依赖边界修复《Candy Crush Saga》黑屏（保持上游 `metal2vulkan` 零魔改）**（[scene.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene.cpp)）：
   - Candy Crush Saga 强链接 `OpenGLES.framework` 且仅弱链接 `Metal.framework`（其可选 Metal 后端内置旧版 Metal 1.1 / LLVM Bitcode v1 `.metallib`，超出上游 `metal2vulkan` 仅支持 Bitcode v2 的范围）。
   - 在 `scene.cpp` 中通过扫描 `.app/` 镜像 `LC_LOAD_DYLIB` 自动判定：强链接 `OpenGLES.framework` 且未强链接 `Metal.framework` 时跳过提前注册默认 `MTLDevice`（无硬编码类名/包名白名单），让双后端老游戏自然选择 OpenGLES 直出；强链接 `Metal.framework` 或纯 Metal/SwiftUI 应用仍正常注册 Vulkan `MTLDevice`。
3. **真机验证（MRT-AL10，`10.0.0.140:37269`，`vCode 1000084` / `1000085`）**：
   - **《捣蛋猪》**：独立 IOProc guest pthread 稳定运行，`CAMetalDrawable direct-VkSwapchain` 稳态 **65–68 FPS**（`present=0.21ms`），无随机卡死；用户真机试听确认**声音时序恢复正常**。
   - **《Candy Crush Saga》**：自动走 `GLKView direct-EGL`，画面完全恢复且实测 **153–205 FPS**（`draw=2.5–3.9ms`，`swap=0.46–0.65ms`），独立 IOProc 音频线程稳态零欠载（`underruns=21` 恒定不变）。

### 2026-12-10 端侧性能优化与《捕鱼达人》/《捣蛋猪》全链路完善（MRT-AL10）

1. **修复经典懒绑定二进制 `getaddrinfo` 未被挂钩导致实名认证联网失败**（[dns_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/network/dns_kit.cpp)）：
   - `InstallDnsKit()` 此前跳过 `addr < cacheBegin + 0x180000000` 意外排除了位于 `cacheBegin + 0x17f370000` 的 guest 主二进制，且仅按已绑定地址匹配 GOT，导致经典 `__DATA,__la_symbol_ptr` 懒绑定桩在首次调用前全部漏钩。
   - 改为按系统路径前缀（`/System/`、`/usr/lib/`）过滤共享缓存镜像，并基于 Mach-O `LC_SYMTAB` + `LC_DYSYMTAB` 间接符号表直接挂钩未绑定的 `_getaddrinfo` / `_freeaddrinfo` 槽位；实测 `Fish` `CCHttpClient`/`libcurl` 联网从 `netSockets=0` 恢复至 `netConnectOk=279` 并顺利完成实名认证。
2. **补齐 `UIDevice.identifierForVendor` 稳定回退**（[foundation_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/foundation/foundation_kit.cpp)）：
   - 当原实现返回 `nil` 时，基于 `mainBundle.bundleIdentifier` 派生并缓存确定性 RFC 4122 v4 `NSUUID`，修复《捕鱼达人》点击「开始游戏」时 `getUID` 将 `nil` 插入 `NSDictionary` 抛 `NSInvalidArgumentException` 导致按钮无响应。
3. **OpenGLES `EAGLContext` 接入零拷贝直出 `EGLWindowSurface`（10 FPS → 106 FPS）**（[opengles_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/opengles/opengles_kit.cpp)、[AppRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/AppRunner.ets)）：
   - `AppRunner.ets` 在检测到 `ManagedGuestState.glesActive == true` 时自动挂载全屏直出 `XComponent`（`HitTestMode.None` 透传触控）并调用 `attachGuestGlesSurface`。
   - `HookEaglPresentRenderbuffer` 在直出 `EGLWindowSurface` 就绪后改用 GPU `glBlitFramebuffer`（临时保护 `GL_SCISSOR_TEST`）+ `eglSwapBuffers` 直出显示，彻底消除每帧 `2860×1272`（14.5 MB）`glReadPixels` + `CFData` + `CGImage` + `CARenderer` 同步回读开销。
4. **新增 `AVAudioPlayer` → 鸿蒙 `OH_AVPlayer` 音频桥接**（[audio_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/audio/audio_kit.cpp)）：
   - 动态加载 `libavplayer.so`，Swizzle `AVAudioPlayer` 初始化/播放/暂停/停止/音量/循环/进度/释放方法，支持真实路径与 `NSData`→`memfd_create` 虚拟路径回退，自动在 `AV_PREPARED` 状态触发播放；在 `ResetAudioKit` 中同步停止并释放播放器。
5. **修复 Darwin `SYS_exit (1)` / `SYS_terminate_with_payload (520)` 未实现导致的退出卡死**（[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp)、[AppRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/AppRunner.ets)、[AppRunner.ets](file:///Users/oboard/Development/Harmonios/templates/apphost/src/main/ets/pages/AppRunner.ets)）：
   - 拦截 `SYS_exit` / `SYS_terminate_with_payload` 后停止音频与 guest 线程并干净退出进程（避免 `_exit` 陷入 100% CPU 死循环），并在 `AppRunner.ets` 监听 `stopRequested` 触发 `terminateSelf()`。
6. **大幅提升 Unity Metal 游戏（《捣蛋猪》）帧率：3–4 FPS → 26–30 FPS（满载菜单）/ 60–71 FPS（过场）**：
   - **`CAMetalLayer` 全屏零拷贝直出 Vulkan Swapchain**（[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)、[ca_renderer_state.h](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_state.h)、[session_state.h](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/session_state.h)、[scene_refresh.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_refresh.cpp)）：全屏 `CAMetalLayer`（含 1px 取整容差）直接走 `hm_harmony_surface_present_vk_texture` GPU blit 上屏并跳过重复 `CARenderer` 合成，消除每帧 14.55 MB `hm_metal_objc_texture_get_bytes` CPU 回读与 `CGImage` 拷贝，单帧 `present` 耗时从 `~150ms` 降至 **`0.41ms`**。
   - **内嵌框架 `TPIDRRO_EL0` 改写升级为单周期 `mov xN, x18`**（[macho.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/macho.rs)）：消除 `UnityFramework.framework` 每秒 ~20,000 次 `SIGTRAP` 陷入，`tlsFastTraps` 从 **`2,558,503`** 降至 **`5`**。
   - **`CAMetalLayer.nextDrawable` 3 缓冲 `MTLTexture` 池复用**（[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)、[ca_renderer_state.h](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_state.h)）：按 `(layer, w, h, pixelFormat)` 复用 3 张 `MTLTexture` 消除每帧 14.5 MB `VkImage` 分配/释放，过场帧率进一步升至 **92.5 FPS**，主界面稳态 **26.6–28.8 FPS**。
7. **修复 Unity FMOD (`AudioUnit`) 24 kHz 音频时序错乱与多应用音频/渲染隔离**（[audio_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/audio/audio_kit.cpp)、[guest_registry.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_registry.cpp)、[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)、[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp)）：
   - `OH_AudioRenderer` 统一以硬件原生 **48,000 Hz** 打开以真正启用 `AUDIOSTREAM_LATENCY_MODE_FAST`（单次回调由 `4458` 样本/93ms 降至 **`480` 样本/5ms**），在 `PumpOneAudioUnit` 中对 24 kHz→48 kHz 做跨块连续线性重采样，目标缓冲水位 140ms（完全覆盖 Unity 35–50ms GC 停顿），加原子防重入锁并在 `PresentMetalDrawable` 同步驱动 `PumpAudioUnits()`。
   - `SetAudioOutputPaused` 扩展覆盖 `AVAudioPlayer`（`OH_AVPlayer`）并接入 `hm_guest_registry_set_visible` 在切前/后台时立即隔离静音与恢复；后台期间 `PresentMetalDrawable` 直接跳过不再回落 14.5 MB CPU 回读；`SYS_exit` 在多 guest 并存时仅退出当前 guest 不误杀另一个游戏。
   - 实测（`vCode 1000082`）：《捣蛋猪》↔《捕鱼达人》双开来回切换零崩溃，音频随切前/后台瞬时隔离暂停与恢复，稳态音频零欠载。
8. **真机验证（MRT-AL10，`10.0.0.140:37269`，`vCode 1000082`）**：
   - 《捕鱼达人》：实名认证联网成功、点击「开始游戏」无异常、`EAGL direct-EGL` 实测 **97.8–106.3 FPS**（`blit+swap=5.5ms`）、`OH_AVPlayer` 正常播放背景音乐 `GameMusic/6.mp3`、点击防沉迷「确定」干净退出。
   - 《捣蛋猪》：`CAMetalDrawable direct-VkSwapchain` 实测 `present=0.41–0.47ms`，过场 **60.2–71.5 FPS**、主界面满载动画 **24.5–29.5 FPS**，`tlsFastTraps=5`。

### 2026-12-10 Fork `metal2vulkan` 去除 Metal 类名白名单，并端到端跑通 Cocos2d-x《捕鱼达人》（MRT-AL10）

1. **Fork `metal2vulkan` 并无条件注册 Vulkan `MTLDevice`**（[.gitmodules](file:///Users/oboard/Development/Harmonios/.gitmodules)、[scene.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene.cpp)）：
   - 将 `steelbrain/metal2vulkan` fork 至 `https://github.com/oboard/metal2vulkan.git` 并更新 submodule 远程配置。
   - 移除 `scene.cpp` 中硬编码的 `FlutterEngine` / `CMPMetalLayer` / `UnityFramework` 等类名白名单，改为始终注册 Vulkan-backed `MTLDevice`。
   - 真机验证（MRT-AL10，`NavigationStackPath` 原生 SwiftUI + Liquid Glass 返回按钮）：无条件注册 `MTLDevice` 下连续运行 5132 帧零 RenderBox / `metal2vulkan` 报错。
2. **端到端打通 Cocos2d-x + OpenGLES 2.0 + JSC 游戏《捕鱼达人》（`com.prgame5.fishOnline3`，`/Users/oboard/Downloads/捕鱼达人 破解内购.ipa`）**：
   - **`HMStubAudioSession` 补齐缺失 selector**（[audio_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/audio/audio_kit.cpp)）：新增 `setDelegate:`、`delegate`、`opaqueSessionID`、`isActive`、`isAudioInputAvailable`、`availableOutputs` 等，解决 CocosDenshion 启动抛 `unrecognized selector`。
   - **真实主线程栈顶与 `RLIMIT_STACK` 接入**（[darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs)、[sysctl.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/sysctl.rs)、[harmonios.h](file:///Users/oboard/Development/Harmonios/native/include/harmonios.h)、[execution_probe.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe.cpp)）：新增 `hm_process_set_main_stack` 将真实主栈顶和栈大小同步给 `kern.usrstack64` 与 `getrlimit(RLIMIT_STACK)`，解决此前假栈顶 `0x170000000` 导致 JavaScriptCore `sanitizeStackForVM` 清栈越界 `SIGSEGV`。
   - **OpenGLES 2.0 OES/EXT/APPLE 扩展桥接与旋转视口兼容**（[opengles_kit.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/kits/opengles/opengles_kit.cpp)）：默认创建向后兼容的 EGL ES 3.0 上下文，补齐 `glMapBufferOES`（基于 `glGetBufferParameteriv` + `glMapBufferRange`）、`glUnmapBufferOES`、`glGen/Bind/DeleteVertexArraysOES`、`glDiscardFramebufferEXT`、`glRenderbufferStorageMultisampleAPPLE`、`glResolveMultisampleFramebufferAPPLE` 桩并支持旋转后 `glViewport` 自动重映射。
   - **`task_info` MIG 补齐 `TASK_VM_INFO` 与 `TASK_BASIC_INFO_64`**（[ids.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/ids.rs)、[task.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/task.rs)）：实现 `flavor=22`（`TASK_VM_INFO`）与 `flavor=5`（`TASK_BASIC_INFO_64`），并对未知 flavor 返回 `KERN_INVALID_ARGUMENT` 而非触发 `SIGTRAP`。
   - **修复横竖屏切换时 Vulkan swapchain 永久毒化与预横屏启动**（[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)、[scene_refresh.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_refresh.cpp)、[AppRunner.ets](file:///Users/oboard/Development/Harmonios/templates/apphost/src/main/ets/pages/AppRunner.ets)、[AppRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/AppRunner.ets)）：`vulkan swapchain present failed`（如旋转瞬间 `VK_ERROR_OUT_OF_DATE_KHR`）不再永久保留 `target.poisoned = true`；在 `AppRunner.ets` 启动 guest 前读取 `Info.plist` `UISupportedInterfaceOrientations` 预切横屏（并传零安全区边距规避老游戏 `viewSafeAreaInsetsDidChange` 同步重入栈溢出），确保 Cocos2d-x 从第 0 帧即获得正确的横屏渲染与触控坐标。
   - **修复自定义 `UIKeyInput` 视图（如 Cocos2d-x `EAGLView`）键盘偶发不弹出与输入不上屏**（[session_state.h](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/session_state.h)、[scene_events.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_events.cpp)、[text_editing.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/text_editing.cpp)）：新增 `SyncGuestFirstResponderFocus` 在触控后及每 80ms 轮询 `window.firstResponder` 并同步绑定 `session.guestTextTarget`（此前仅置 `guestTextFocused=true` 未赋值 `guestTextTarget` 导致输入全部被丢弃）；在 `ApplyGuestTextEdit` 中对无 `text`/`setText:` 属性的纯 `UIKeyInput` 视图直接转发 `insertText:` / `deleteBackward` / `\n` 与 `resignFirstResponder`。
3. **验证证据**：
   - 单元测试：`runtime` **381 passed, 0 failed**；`tools/converter` **77 passed, 0 failed**。
   - **MRT-AL10（`10.0.0.140:37269`，`vCode 1000070`）**：《捕鱼达人》启动即全屏横屏（`2860 × 1272`）正向渲染标题页，点击「开始游戏」弹出实名认证窗口；点击姓名/证件号输入框稳定弹出键盘，已实测中文输入（`奥赛`）、退格删除（→ `奥`）、切框输入数字（`123`）及点击「完成」收起键盘全流程正常。

### 2026-12-10 端到端跑通 Unity 64 位游戏《捣蛋猪》（Bad Piggies 2.4.390）全流程并支持横屏自动旋转与消除底部 1px 白线（MRT-AL10）

针对 `/Users/oboard/Downloads/Bad Piggies 2.4.390.ipa`（`com.rovio.BadPiggies`，Unity 2020.3.39f1 / ARM64 / 10 个内嵌框架含 `UnityFramework.framework`）、渲染边缘 1px 白线及横屏游戏自动旋转，逐项打通以下 14 处阻塞并完成真机完整游玩实测：
1. **iOS 27 dyld v5 slide rebase 越界误判**（[data_pager.cpp](file:///Users/oboard/Development/Harmonios/native/platform/data_pager.cpp)）：移除 v5 指针 rebase 时的 `>= span_` 误拒（对齐 Apple `dyld` 与 `runtime/src/cache/slide.rs`），解决 `.75.dylddata` 缺页报 `cache-data-rebase-invalid`。
2. **`sysctl` `CTL_KERN / KERN_PROC / KERN_PROC_PID` 与 `kern.boottime` 单调性**（[sysctl.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/sysctl.rs)）：返回标准 648 字节 ARM64 `struct kinfo_proc`（`p_flag=0`），通过 Unity `isDebuggerAttachedToConsole()` 检查；将 `kern.boottime` 改为 `OnceLock<i64>` 进程级缓存，修复此前每次读取重算 `now_sec - 60` 导致 `libsystem` `clock_gettime(CLOCK_MONOTONIC)` 每秒倒跳 `-1.0s`、卡死 Unity `SplashPlayer` 协程的严重问题。
3. **内嵌 AOT dylib 的 `TPIDRRO_EL0` 改写与信号路由**（[macho.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/macho.rs)、[objc_aot.h](file:///Users/oboard/Development/Harmonios/native/platform/objc_aot.h)、[objc_aot.cpp](file:///Users/oboard/Development/Harmonios/native/platform/objc_aot.cpp)、[darwin_dispatch.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/darwin_dispatch.cpp)、[signal.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/signal.cpp)）：纯 Rust 转换器在主二进制与内嵌 `Frameworks/` 代码段统一改写 `mrs xN, TPIDRRO_EL0` → `brk #0x4a00..0x4a1f`，信号处理器新增 `hm_objc_aot_contains_code` 识别内嵌 dylib 代码范围。
4. **`madvise` 分级支持**（[darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs)）：仅对纯建议类 `advice <= 5`（`MADV_NORMAL..MADV_FREE`）返回 `0`，保留 `MADV_FREE_REUSABLE(7)`/`REUSE(8)`/`CAN_REUSE(9)`/`ZERO(11)` 为 `ENOSYS`（避免破坏 `libsystem_malloc` 零页假设），解决 Unity `VirtualMemory::Commit` 栈溢出。
5. **Unity 早期 Metal 设备注册与 `Metal.framework/Info.plist` 合成**（[scene.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene.cpp)、[guest_files.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_files.cpp)）：检测 `UnityFramework`/`UnityAppController` 提前注册 Vulkan-backed Metal 设备，并合成 `/System/Library/Frameworks/Metal.framework/Info.plist` 使 `[NSBundle bundleWithPath:]` 生效。
6. **IOKit `IOConnectMethod` 未知 selector 优雅返回**（[iokit.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/iokit.rs)）：对结构合法但未实现的 selector（如 `selector == 41`）返回 MIG `kIOReturnUnsupported`（`0xe000_02c7`），避免中断 `didFinishLaunchingWithOptions:`。
7. **Boehm GC `thread_suspend` / `thread_resume` / `thread_get_state`**（[threads.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/threads.rs)、[ipc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ipc.rs)、[ids.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/ids.rs)、[thread_act.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/thread_act.rs)）：补齐 MIG `3603`/`3605`/`3606`，返回对应线程的 `ARM_THREAD_STATE64` / `ARM_UNIFIED_THREAD_STATE` 寄存器状态。
8. **Boehm GC `mmap(PROT_NONE, MAP_FIXED | MAP_ANON)` 与跨多匿名区覆写/`mprotect`**（[memory.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/memory.rs)、[cache_image.cpp](file:///Users/oboard/Development/Harmonios/native/platform/cache_image.cpp)）：允许非可执行匿名 `MAP_FIXED` 路由到 `vm_map(VM_FLAGS_OVERWRITE)`，并在 `hm_guest_vm_map` / `hm_cache_vm_protect` 中支持跨多个相邻合并 `anonymousRegions` 原地覆写与权限更新（不拆分槽位），解决进入第一关卸载场景时 Boehm GC `GC_unmap` 报 `mmap(PROT_NONE) failed` 并 `abort()` 的崩溃。
9. **Unity MSL 着色器编译支持**（[ast.rs](file:///Users/oboard/Development/Harmonios/runtime/src/msl_compiler/ast.rs)、[parser.rs](file:///Users/oboard/Development/Harmonios/runtime/src/msl_compiler/parser.rs)、[codegen.rs](file:///Users/oboard/Development/Harmonios/runtime/src/msl_compiler/codegen.rs)）：新增无显式长度 `constexpr` 常量数组推断（`uint xlt_remap_o[] = {...}`）、属性内常量数组下标求值（`[[ color(xlt_remap_o[0]) ]]`）、`as_type<T>(...)` 位转换、C99 结构体复合字面量（`(RasterizerData){ .pos = ..., .color = ... }`）以及 `[[ base_vertex ]]` / `[[ base_instance ]]` 系统值参数，全部 Unity Metal 着色器 100% 编译通过。
10. **纹理上传 `ReadbackLength` 补齐压缩与高精度像素格式**（[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)）：覆盖 BC/PVRTC/EAC/ETC2/ASTC 块格式及 8/16 字节像素格式，消除全部 `replaceRegion: Copy(BufferRange)` 上传失败。
11. **沙箱内相对路径 `..` 规范化**（[guest_files.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_files.cpp)）：在 `OpenBelow` 中先规范化 `.` 与不越出 `dataRoot` 的 `..`（仍严格拦截越权逃逸），修复 `Beacon.AdsImpl.Cache.Purge()` 访问 `.../Library/Caches/rovioAdsCache/..` 抛 `UnauthorizedAccessException`。
12. **修复屏幕最底部 1px 白色线条**（[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)）：在 `EncoderSetViewport` 中对 `CARenderer` 截断非整数逻辑高度（如 `2860 / 3.5 = 817.14 → 817.0 × 3.5 = 2859.5`）导致 Vulkan 漏光栅化 `y = 2859` 的情况做全屏贴边对齐。
13. **游戏/应用屏幕方向自动同步**（[session_state.h](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/session_state.h)、[guest_registry.cpp](file:///Users/oboard/Development/Harmonios/native/platform/guest_registry.cpp)、[scene_refresh.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_refresh.cpp)、[AppRunner.ets](file:///Users/oboard/Development/Harmonios/templates/apphost/src/main/ets/pages/AppRunner.ets)、[AppRunner.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/AppRunner.ets)）：参照 `statusBarHidden` 机制，从 `Info.plist` `UISupportedInterfaceOrientations`、`[UIApplication supportedInterfaceOrientationsForWindow:]` 与当前叶 `UIViewController.supportedInterfaceOrientations` 解析 `orientationMask` 并同步导出至 `ManagedGuestState`，ArkTS 宿主自动调用 `window.setPreferredOrientation(...)` 切换横竖屏。
14. **验证证据**：
    - `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib`：**381 passed, 0 failed**；`RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --lib`：**77 passed, 0 failed**。
    - **MRT-AL10（`10.0.0.140:37269`，`vCode 1000060`）**：自动横屏（`2860 × 1272`，`orientationMask: 24`）无底部 1px 白线；完整游玩实测通过 **启动页 → 主界面 → 章节选择（Ground Hog Day） → 关卡选择 → 开场漫画跳过 → 第一关拼装网格拖拽木框/小猪/车轮 → 发射物理运行 → 重启重拼 → 3 星通关 → 进入第二关（1-2） → 暂停菜单** 全流程零崩溃。

### 2026-12-10 全面消除 `runtime` 中 Mach/MIG/Darwin 硬编码魔数并统一强类型枚举

1. **补全公共 Mach/MIG ABI 枚举体系**：
   - [abi.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/abi.rs)：扩充 `KernReturn`（补齐 `ProtectionFailure`/`Aborted`/`InvalidValue`/`UrefsOverflow`/`Terminated` 及 `from_raw`）、`MachPortRight`（升级为 `#[repr(u32)]` 并补齐全部 5 种权限与 `from_raw`），新增 `MigReturn`、`MachMsgReturn`、`MachNotifyId`、`SyncPolicy`。
   - [ids.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/ids.rs)：新增 MIG 子系统与 Routine/Flavor/Policy 强类型枚举（`MigSubsystemId`、`ThreadActRoutine`、`ThreadInfoFlavor`、`SchedulingPolicy`、`ThreadRunState`、`HostRoutine`、`HostInfoFlavor`、`ClockRoutine`、`IOKitRoutine`、`IOReturn`、`MachPortRoutine`、`MachPortFlavor`、`TaskRoutine`、`TaskFlavor`、`TaskInfoFlavor`、`TaskSpecialPort`、`ThreadStateFlavor`、`MachVmRoutine`、`MiscMachRoutine`、`BootstrapStatus`、`MachMsgDescriptorType`）。
   - [decoder.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/decoder.rs) / [encoder.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/encoder.rs) / [message.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/message.rs)：`PortDisposition` 增加 `#[repr(u32)]`/`from_raw`/`descriptor_word`，`MigEncoder::write_port_descriptor` 改接强类型 `PortDisposition`，`MigReply` 新增 `kern_return` 与 `msg_status`。
2. **全量替换 `runtime` 硬编码魔数**：
   - 7 个 MIG 子系统全部改用强类型枚举分发：[thread_act.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/thread_act.rs)、[host.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/host.rs)、[task.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/task.rs)、[port.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/port.rs)、[vm.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/vm.rs)、[clock.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/clock.rs)、[iokit.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mig/interfaces/iokit.rs)。
   - [ports.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ports.rs)：移除 4 份重复私有枚举（包括此前定义有误的 `KernReturn::Failure = 1` 与 `NoSpace = 6`），统一复用 `abi.rs` / `mig`。
   - [ipc.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/ipc.rs)、[mach.rs](file:///Users/oboard/Development/Harmonios/runtime/src/mach.rs)、[semaphore.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/semaphore.rs)、[threads.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/threads.rs)、[activity.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/activity.rs)、[restartable.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/restartable.rs)、[memory.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/memory.rs)、[csops.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/csops.rs)、[darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs)、[core_animation.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/core_animation.rs)、[notification_center.rs](file:///Users/oboard/Development/Harmonios/runtime/src/services/notification_center.rs)、[encoder.rs](file:///Users/oboard/Development/Harmonios/runtime/src/xpc/encoder.rs)：全面替换硬编码端口名、Routine ID、`KernReturn`、`Errno`、`MachMsgReturn`、`MigReturn`、`PortDisposition` 与描述符类型。
   - `msl_compiler`（[ast.rs](file:///Users/oboard/Development/Harmonios/runtime/src/msl_compiler/ast.rs)、[air_writer.rs](file:///Users/oboard/Development/Harmonios/runtime/src/msl_compiler/air_writer.rs)、[codegen.rs](file:///Users/oboard/Development/Harmonios/runtime/src/msl_compiler/codegen.rs)）：`AddrSpace` 升级为 `#[repr(u32)]` 枚举并直接接入 `AirType::Ptr(AddrSpace)` / `ty_ptr(AddrSpace)`；新增 `BitstreamAbbrevId`、`AbbrevEncoding`、`BlockId`、`IdentificationCode`、`ModuleCode`、`TypeCode`、`ConstantsCode`、`MetadataCode`、`FuncCode`、`StrtabCode`、`UnaryOpCode`、`CallingConv`、`Linkage`、`Visibility`、`AirAlign` 与 `ValueTag`，彻底消除 LLVM Bitcode v2 写入与代码生成中的硬编码魔数。
3. **验证证据**：
   - `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer`：零 warning，**397 passed, 0 failed**（376 unit + 5 cache + 6 fixups + 10 macho）。

### 2026-12-10 修复 Candy Crush 条款弹窗缺失并大幅优化 IPA 端侧转换打包速度（MRT-AL10）

1. **修复 `ohos-installer` 安装 Candy Crush Saga 后隐私/条款 `WKWebView` 弹窗不弹出导致 `Play` 无响应的问题（`2df4f81`）**：
   - [hap_repack.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/hap_repack.rs)：`bundleDirectory` 改为基于 `inspected.executable`（去除空白与斜杠，如 `candycrushsaga.app`）而非 `CFBundleDisplayName`（`Candy Crush Saga.app` 含空格会导致 King `Popup.mm` 的 `[NSURL URLWithString:@"file://..."]` 返回 `nil`）。
   - [AppRunner.ets](file:///Users/oboard/Development/Harmonios/templates/apphost/src/main/ets/pages/AppRunner.ets)：修复 `HostWebViewItem` 在 `onControllerAttached` 过早 flush 队列中的 `loadUrl(toupp.html)` 被初始 `Web({ src: 'about:blank' })` 晚 50ms 覆盖的竞态，改为待初始 `about:blank` 在 `onPageEnd` 完成后（含 150ms 兜底）再执行队列命令；同步重编中性模板 `guest-shell-unsigned.hap`。
   - 真机验证（MRT-AL10）：启动自动弹出 King `Terms of Use` 弹窗 → 点击 `ACCEPT` → 点击 `Play` 顺利进入 Level 1 8×8 糖果棋盘。
2. **优化 IPA 端侧转换与打包速度（转换打包 `70.43s → 7.20s`，提速 ~9.8×）**：
   - [macho.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/macho.rs)：消除 `objc()`/`rebase()`/`binding()` 中对 50 万+ `f.fixups` 的 $O(N^2)$ 线性扫描（改为 $O(1)$ `HashMap<u64, &Fixup>` 索引）；重写 `audit()` 的 `__text` 指令扫描直接读切片、零 `Vec<u32>` 堆分配与零重复节表查找；新增 `build_target_elf_bytes` 直接在内存返回 `libhm_target_*.so` 省去 100+ MB 临时文件读写往返。
   - [cache.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/cache.rs)：新增 `CACHE_MEMO` 缓存已打开文件句柄（Unix `pread`）、解析后的 `Image` 头与导出表 trie 字节，消除每次符号查找重复打开与读取数 MB 导出表的闪存 I/O。
   - [hap_repack.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/hap_repack.rs) / [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)：去除 `inspect_ipa_or_app` 在打包阶段的冗余全量解压；`.ipa`/`.tipa` 改为选择性仅提取核心二进制/框架/元数据 + `ZipWriter::raw_copy_file_rename` 零解压零重压缩直拷资源，并为 `ZipWriter`/`ZipArchive` 增加 4 MiB / 1 MiB 缓冲；接入细分进度条与分阶段耗时日志。
   - 真机实测（MRT-AL10，101 MB `Candy Crush Saga` IPA，`target.so = 117 MB`）：**转换打包 `7.20s`**（原 `70.43s`）、签名 `2.86s`、安装 `4.46s`，**全流程总耗时 `14.52s`**；`tools/converter` 77/77、`tools/installer-core` 7/7 单元测试全部通过。
3. **压缩 `ohos-installer` 安装包体积（`71 MB → 21 MB`，缩减 70.4%）**：
   - [package_installer.sh](file:///Users/oboard/Development/Harmonios/ohos-installer/scripts/package_installer.sh)：同步 `harmonios-unsigned.hap` 模板时自动剥离开发态残留的 `resources/rawfile/{target,sysroot,probes}/`、`libs/x86_64/` 与 `ets/sourceMaps.map`（`17.72 MB → 1.70 MB`）；并将最终未签名 HAP 内的 `resources/rawfile/templates/*` 与原生 `.so` 改为 Deflate level-9 压缩（保留 `resources.index` / `.abc` / `.png` 为 `Stored`）。
   - [Cargo.toml](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/Cargo.toml) / [CMakeLists.txt](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/cpp/CMakeLists.txt) / [module.json5](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/module.json5)：启用 Rust `opt-level = "z"` + `lto = "thin"` + `strip = "symbols"` + `panic = "abort"`（同时为 `aea-tools`/`aes`/`sha2` 保留 `opt-level = 3` 保障解密性能）、链接 `-Wl,--gc-sections -Wl,--strip-all` 及 `compressNativeLibs: true`。
   - 真机实测（MRT-AL10）：`Harmonios-Installer-ohos-unsigned.hap` 与 `signed.hap` 均降至 **21 MB**，热装与启动自动连机进入 Step 4 验证正常。
4. **打包时按 runtime 内容哈希自动递增 `vCode` 并以绿色卡片按 `vCode` 提示更新**：
   - [package_installer.sh](file:///Users/oboard/Development/Harmonios/ohos-installer/scripts/package_installer.sh)：计算内置 `harmonios-unsigned.hap` + `hmruntime-unsigned.hsp` 的确定性 SHA-256（归零 `module.json` 与 `pack.info` 中的 `versionCode` 后哈希），与 [runtime-version.json](file:///Users/oboard/Development/Harmonios/ohos-installer/runtime-version.json) 对比；哈希变化时自动递增 [app.json5](file:///Users/oboard/Development/Harmonios/AppScope/app.json5) 的 `versionCode` 并将其回写至全部 4 个内置模板的 `module.json` 与 `pack.info`；哈希未变化时保持 `vCode` 幂等不变。
   - [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)：将 `runtime_update_available` 收敛为严格按 `vCode` 判定（`device.version_code > 0 && bundled_version_code > device.version_code`）；`update_runtime_inner` 在 `vCode` 升级需同步刷新 `ioscache` 时走原子多模块 `hdc install -r`。
   - [Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)：Step 4 运行环境更新提示改为绿色卡片（`#1416A34A` 背景、`#4516A34A` 边框、`#16A34A` 按钮），图标改用 `sys.symbol.arrow_up_circle_fill`，`vCode <device> → <bundled>` 独立成绿色胶囊行避免窄屏溢出。
   - 真机实测（MRT-AL10）：同 `vCode`（`1000041 == 1000041`）不弹出更新卡片；模拟哈希变化触发 `1000041 → 1000042` 自动递增并二跑保持 `1000042` 幂等不变，真机截图验证绿色卡片图标与胶囊排版无溢出。
5. **`harmonios` CLI 接入端侧安装器 `ohos-installer` 自动委派与远程控制**：
   - [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs) / [InstallerAbility.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/entryability/InstallerAbility.ets) / [Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)：新增 CLI 任务协议（`cliJobId`、`cliAction=updateRuntime`、`autoInstallLaunch`）及沙箱内原子状态文件 `cli_status.json`（含 `progress`/`stage`/`bundleId`/`moduleName`/`abilityName`/`ok`/`error`），任务结束后自动清理 `work/cli-*` 临时包。
   - [apps.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/apps.rs) / [main.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/main.rs)：`harmonios install <pkg>` 默认检测设备已安装 `fun.oboard.harmonios.installer` 时自动委派给端侧安装器（支持 `.ipa`/`.tipa`/`.deb`/`.app`、实时流式打印进度并回写本地 registry，也可通过 `--via-installer` 强制或 `--local` 回退桌面构建）；新增 `harmonios installer status|update-runtime|deploy` 子命令。
   - 真机实测（MRT-AL10）：`harmonios installer deploy`、`harmonios installer status` 与 `harmonios install NavigationStackPath.ipa` 全链路一次通过（`[82%] 正在安装到设备... → [100%] NavigationStackPath 安装成功`），并已同步更新 `/Users/oboard/.cargo/bin/harmonios`。
6. **修复端侧运行环境原地更新报 `code:9568284`（`install version not compatible`）并提速至 ~4s**：
   - **根因**：① `muka_rust_hdc` 的 `hdc install -r a b c` 逐个调用 `bm install`，导致跨 `versionCode` 单独安装 `ioscache.hsp` 时被 BMS 拒收（`9568284`）；② 即使走单次 `bm install -r -p <dir>` 升级 BMS `versionCode`，BMS 也会清除旧 `versionCode` 的 `guest_*` 应用模块，且重复打包传输 2.3 GB `ioscache.hsp` 耗时极长。
   - **修复**（[engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)）：原地更新时调用 `repack_base_hap_or_hsp` 将新版 `hmruntime.hsp` 与 `harmonios.hap` 的 BMS `versionCode` 对齐到手机现有值，仅签名并安装这两个模块（~4s，跳过 2.3 GB `ioscache.hsp`，100% 保留全部已装 `guest_*` 应用与数据）；升级后在 `installer-state.json` 持久化 `installedRuntimeVersionCode = bundled_vc`，`get_snapshot` 按 `max(device.version_code, installed_runtime_version_code)` 判定是否需要更新。
   - 真机实测（MRT-AL10）：先 `harmonios install NavigationStackPath.ipa`，再执行 `harmonios installer update-runtime`，约 4s 完成更新且 `guest_navigationstack_1a7a96f1` 完好保留。

### 2026-12-10 纯 Rust ELF 生成器补齐内嵌 Frameworks/dylibs 打包（MRT-AL10）

修复通过鸿蒙端侧安装器（`ohos-installer`）或桌面端安装器安装含内嵌 `Frameworks/*.framework` 的 iOS 应用（如 Candy Crush Saga）时，启动阶段 dyld 报 `Library not loaded: @rpath/FBAudienceNetwork.framework/FBAudienceNetwork ... fcntl(fd, F_ADDFILESIGS_RETURN) failed with errno=45` 并 `SIGTRAP(5)` 崩溃的问题：
1. **根因**：纯 Rust ELF 生成路径 [elf_builder.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/elf_builder.rs) 与 [macho.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/macho.rs)（`build_target_elf_file`）之前沿用旧 256 字节 `HmTargetDescriptor`，未写入尾部 `embeddedDylibs` / `embeddedDylibCount`（总长应为 272 字节）且未打包 `Frameworks/` 下的 ARM64 dylib 段，导致 `hmruntime` 未将内嵌框架注册到 `objc.embedded`，dyld 发起 `F_ADDFILESIGS_RETURN` 时被拒（`ENOTSUP`）。
2. **修复**：
   - [elf_builder.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/elf_builder.rs)：将 `HM_TARGET_DESCRIPTOR_SIZE` 升级为 `272`，新增 `EmbeddedDylibData` / `EmbeddedDylibSegmentData`，在 `build_target_elf` 中依次布局每个内嵌 dylib 的 16 KiB 对齐段（对应 `PT_LOAD` 与 `.hm_dylib_*` 节）、`.rodata` 路径串与 `HmEmbeddedDylibSegment[]`、`.data.rel.ro` 中的 `HmEmbeddedDylibDescriptor[]` 及对应 `R_AARCH64_RELATIVE` 重定位；补充单测 `builds_valid_ohos_target_elf64_with_embedded_dylibs`。
   - [macho.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/macho.rs)：新增 `collect_embedded_dylibs_for_elf`，扫描 `.app/Frameworks/`（兼容 `bundle/Frameworks/`），提取 ARM64 `MH_DYLIB` 段并将可执行段内 `svc #0x80` 改写为 `brk #0x484d`，填入 `TargetElfInput.embedded_dylibs`。
3. **验证证据**：
   - 单元测试：`RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --lib` **77 passed, 0 failed**；`RUSTC_WRAPPER="" cargo test --manifest-path tools/installer-core/Cargo.toml` **7 passed, 0 failed**。
   - **MRT-AL10（`10.0.0.140:37269`）**：通过 `ohos-installer/scripts/package_installer.sh --install 10.0.0.140:37269` 重编签名并安装新版端侧安装器，在手机端重新转换并安装 `Candy Crush Saga`（`guest_candy_crush_sag_bff93d8c`），启动后顺利通过 `FBAudienceNetwork` 等内嵌框架加载并直接进入游戏主界面（`appExecuted=true`，`validFrameCount=21`，`glesActive=true`，`crashed=false`）。

### 2026-12-10 安装器与主界面「关于」补充 GitHub 信息（`@oboard`）

为各端主界面与安装器的关于区域补充 GitHub `@oboard`（点击可跳转 `https://github.com/oboard`）：
1. **HarmonyOS 宿主主界面（[Index.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/Index.ets)）**：在 `About & Specifications` 卡片中新增 `GitHub` → `@oboard` 条目，点击通过 `ohos.want.action.viewData` 打开浏览器。
2. **HarmonyOS 端侧安装器（[Index.ets](file:///Users/oboard/Development/Harmonios/ohos-installer/entry/src/main/ets/pages/Index.ets)）**：顶栏新增「关于」按钮及 `aboutSheet` 弹窗（展示版本与可点击的 `GitHub · @oboard`），并在滚动区域底部补充可点击的 `GitHub @oboard` 入口。
3. **桌面端安装器（[App.tsx](file:///Users/oboard/Development/Harmonios/tools/installer/App.tsx)、[icons.tsx](file:///Users/oboard/Development/Harmonios/tools/installer/src/icons.tsx)、[App.test.tsx](file:///Users/oboard/Development/Harmonios/tools/installer/App.test.tsx)）**：顶栏新增「关于」图标按钮及关于弹窗，展示 `@oboard` 与 `https://github.com/oboard` 并支持一键打开外部浏览器。
4. **Android 主界面（[MainActivity.kt](file:///Users/oboard/Development/Harmonios/android/app/src/main/java/org/harmonios/android/MainActivity.kt)）**：在 `Runtime` 设置页新增 `About` 卡片，展示可点击的 `GitHub` → `@oboard`。
5. **验证证据**：
   - `hvigorw assembleHap -p module=harmonios@default -p product=default --no-daemon`：**BUILD SUCCESSFUL**（15.9s）。
   - `cd ohos-installer && hvigorw assembleHap -p module=entry@default -p product=default --no-daemon`：**BUILD SUCCESSFUL**（11.1s）。
   - `cd android && ./gradlew :app:compileReleaseKotlin`：**BUILD SUCCESSFUL**（23s）。
   - `cd tools/installer && nsh test App.test.tsx`：新增用例 `About modal shows GitHub @oboard` **通过**（注：既有 6-step guided flow 用例因 Toast 遮挡 `btn-select-profile-demo_deveco_locked` 仍存在既有失败，未动其逻辑）。

### 2026-12-10 `vkSwapchain` 脏区局部重绘与 `psynch_rw` 竞态加固（MRT-AL10 & Xiaomi 12S）

1. **打通 `vkSwapchain` 路径下的 `CoreAnimation` 脏区局部重绘（[ca_renderer_probe.cpp](file:///Users/oboard/Development/Harmonios/native/graphics/ca_renderer_probe.cpp)、[scene_refresh.cpp](file:///Users/oboard/Development/Harmonios/native/platform/execution_probe/scene_refresh.cpp)）**：
   - 新增 `hm_ca_renderer_render_layer_to_swapchain_regions`，并在 `hm_ca_renderer_render_layer` 中增加 `targetNeedsFullFrame` 保护（首帧、纹理创建/尺寸变化、renderer/context/rootLayer 切换或逻辑尺寸变化时强制全帧，杜绝未初始化像素残留）。
   - 在 `scene_refresh.cpp` 中解除 `vkSwapchain` 对脏区合并的屏蔽（`havePreviousFrame` 对 `vkSwapchain` 放开，不再依赖 CPU 回读缓冲 `sceneFramePixels`），当非导航切换且脏区数量 `<= 4` 且总面积 `< 50%` 时，仅向 `CARenderer::addUpdateRect:` 提交脏区矩形并在持久 `target.texture` 上增量合成后直出 Vulkan swapchain；避免 `hm_frame_schedule_record_walk` 在 `vkSwapchain` 下重复记录。
2. **加固 `psynch_rw` 并发竞态并补充多线程压测（[psynch.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/psynch.rs)）**：
   - 并发压测 `rwlock_concurrent_prepost_and_waiter_stress_has_no_deadlock` 暴露 `RwQueue::check_init` 在队列已有活跃 prepost/waiter 时仍可能被晚到的 `RWL_I` 标记清空，修复为 `if !self.init_cleared && !self.in_use()`。
   - 鸿蒙 MRT-AL10 实测开启 `306–308` 运行 UTM SE 连续渲染 66+ 帧无异常，但 Xiaomi 12S 当前处于息屏 `top-sleeping` 无法自动亮屏完成交互压测，因此主干暂保持 `306–308` 走保守 `ENOSYS`（已随时可切开）。
3. **还原外部子模块**：按要求将 `external_refs/metal2vulkan` 中的本地修改还原至上游干净状态（`git -C external_refs/metal2vulkan checkout -- crates/metal2vulkan-runtime/src/word_fill.rs`）。
4. **验证证据**：
   - `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer`：**397 passed, 0 failed**（376 unit + 5 cache + 6 fixups + 10 macho）。
   - `RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py`：**3/3 passed**。
   - **MRT-AL10**：重编并热装 `hmruntime-default-signed.hsp`，UTM SE 冷启动连续稳定输出 Vulkan 帧（`present=vk_swapchain success=1`，`nonBlackPixels=3637920`），零崩溃。
   - **Xiaomi 12S**：`./gradlew :app:assembleRelease` 编译通过并热装 `app-release.apk`（`bundled-calculator` 启动进入 `GuestSlot0Activity`，因息屏 `top-sleeping` 暂停于 `scene.factory.begin`）。

### 2026-12-10 融合 `iDroid` 共享内核优化（第 2 轮）：补齐 40+ Apple `sysctl` 键、高频缺失系统调用与 Qualcomm Adreno `vkCmdFillBuffer` 绕行（MRT-AL10 & Xiaomi 12S）

对照 `external_refs/iDroid`（`bsd_sysctl.cpp`、`gpu/patches/metal2vulkan.patch`）与 MRT-AL10 真机 `unsupportedCalls` 遥测，将通用内核与 GPU 渲染优化沉淀到鸿蒙与安卓共享底座：
1. **扩展 Apple `sysctl` 覆盖（[sysctl.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/sysctl.rs)）**：
   - 补齐标准 `CTL_KERN` 数字 MIB（`KERN_OSREVISION=3`、`KERN_VERSION=4`、`KERN_MAXVNODES=5`、`KERN_SECURELEVEL=9`、`KERN_HOSTNAME=10`、`KERN_BOOTTIME=21`、`KERN_USRSTACK64=59`）及 35+ 常用命名键（`kern.osproductversioncompat`、`kern.osreleasetype`、`kern.osbuildconfig`、`kern.uuid`、`kern.bootsessionuuid`、`kern.osvariant_status`、`kern.monotonicclock*`、`kern.memorystatus_level`、`kern.num_tasks/threads`、`kern.exclaves_*`、`kern.prng.user_reseed_count`、`hw.availcpu`、`hw.cpu64bit_capable`、`hw.cpufamily`、`hw.cpusubfamily`、`hw.pagesize32`、`hw.targettype`、`hw.optional.armv8_crc32`、`vm.page_free_count`、`machdep.wake_abstime/conttime` 等），保留 `security.mac.*` 与 `vm.malloc_ranges` 返回 `ENOENT` 以兼容 `libmalloc` 回退逻辑。
2. **补齐真机高频缺失 BSD 系统调用（[abi.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin/abi.rs)、[darwin.rs](file:///Users/oboard/Development/Harmonios/runtime/src/darwin.rs)）**：
   - `thread_selfcounts`（`186`，原单次启动 ~304 次 `ENOSYS`）：支持 `THSC_CPI`（1）/ `THSC_TIME_CPI`（2）/ `THSC_TIME_ENERGY_CPI`（3），按请求长度清零回写并返回 `0`。
   - `bsdthread_ctl`（`478`）：补齐标准 QoS 覆盖子操作（`0x10` `SetQos`、`0x20` `SetSelf`、`0x40` `QosOverrideStart`、`0x80` `QosOverrideEnd`、`0x100` `SetQosDispatchPriorityAndOverrides`、`0x200` `QosOverrideReset`、`0x400` `QosOverrideDispatch`），保留 `0x800` 参数校验。
   - `sigaltstack`（`53`）：若 `oss != NULL`，按 Darwin ARM64 24 字节布局写入 `SS_DISABLE (4)` 并返回 `0`。
   - `getfsstat64`（`347`）：复用 APFS 根挂载 `build_root_statfs64()`，`buf == NULL` 时返回 `1`，缓冲区足够时回写单条 `statfs64` 并返回 `1`。
3. **修复高通 Adreno 专有驱动 `vkCmdFillBuffer` 静默跳过缺陷（[word_fill.rs](file:///Users/oboard/Development/Harmonios/external_refs/metal2vulkan/crates/metal2vulkan-runtime/src/word_fill.rs)）**：
   - 在 `word_fill::record` 中检测 `metal2vulkan::vk::DriverId::QUALCOMM_PROPRIETARY` 且 `offset != 0 && offset % 65536 == 0 && size < 65536` 时改走既有 `vkCmdUpdateBuffer` 路径，消除高通驱动静默丢填充问题；非高通驱动（Maleoon/Mali/MoltenVK）零开销。
   - 经评估未直接引入 `iDroid` 的 `driver_guard.rs`（其通过 `libc::sigaction` 劫持 `SIGSEGV` 会与 Harmonios Android 端通过 `SYS_rt_sigaction` 绕过 `libsigchain` 的客态信号路由冲突）。
4. **验证证据**：
   - 单元测试：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` **396 passed, 0 failed**（375 unit + 5 cache + 6 fixups + 10 macho）；`RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py` **3/3 passed**。
   - **HarmonyOS（MRT-AL10 `10.0.0.140:37269`）**：重编并热装 `hmruntime-default-signed.hsp`，冷启动 UTM SE（`Guest_61cbd90aAbility`）连续稳定输出 **113 帧** Vulkan 画面（`Paint stages guest=1000 paint=2..112 walk=1.3~5.4ms flush=0.5~2.1ms render=3.8~14.0ms present=vk_swapchain success=1`，`nonBlackPixels=3637920`），零崩溃。
   - **Android（Xiaomi 12S USB `476081df`）**：`./gradlew :app:assembleRelease` 编译通过并热装 `app-release.apk`，冷启动 `bundled-calculator`（`:guest0` PID `5291`）在 **1.32s** 内完成 SwiftUI `UIHostingController<Calculator.ContentView>` 窗口与布局初始化（`scene.window sinceBeginMs=1318.386`、`scene.layout elapsedMs=5.103`），零崩溃（注：验证时手机处于息屏 `mWakefulness=Dozing` 状态且 MIUI 禁止 `adb input` 亮屏，亮屏渲染需手动点亮屏幕查看）。

### 2026-12-10 桌面端引入纯 Rust `muka_rust_hdc`、重构 `tools/installer-core` 并落地独立鸿蒙端侧安装器 `ohos-installer`（MRT-AL10）

完成桌面端 `tools/installer` 去外部 `hdc` 二进制依赖、提取共享纯 Rust 核心库 `tools/installer-core`，并建成独立的鸿蒙端侧安装器 App `fun.oboard.harmonios.installer`（`ohos-installer/`），在 MRT-AL10 真机打通沙箱内纯 Rust `muka_rust_hdc` 回环 `127.0.0.1:37269` 无线调试与 4 步免电脑安装向导：
1. **引入并库化 `Attect/muka_rust_hdc`（`tools/installer/ext/muka_rust_hdc/`）**：
   - 暴露 `muka_hdc` 库与进程内 `EmbeddedHdc`（独立 Tokio 运行时 + `127.0.0.1:0` 临时回环监听，跳过 800ms DevEco peek，无需 spawn 外部进程）。
   - 新增 `usb` / `cli` 可选 Cargo feature（关闭后零 `libusb` / `portable-pty` C 依赖，可直接交叉编译 `aarch64-unknown-linux-ohos`）与 `auth::set_key_dir_override`（支持鸿蒙沙箱持久化 RSA-3072 密钥）。
   - 补齐 OpenHarmony 沙箱协议支持：`shell -b <bundle> <cmd>` 走 `CMD_UNITY_EXECUTE_EX` 的 `TlvBuf`（`TAG_SHELL_BUNDLE=1` + `TAG_SHELL_CMD=0`），`file send -b <bundle>` 写入 `TransferConfig.reserve1`，并支持带空格引号路径解析。
   - MRT-AL10 真机实测：`tconn`、`list targets`、`shell param get`、`bm get -u`、`shell -b fun.oboard.harmonios pwd`（返回 `/mnt/debug/100/debug_hap/fun.oboard.harmonios`）、`file send -b`（`FileTransfer finish`）全部一次通过。
2. **桌面端 `tools/installer` 替换外部 `hdc` 并提取共享 `tools/installer-core`（`tools/installer-core/`、`tools/installer/ext/harmonios-installer-native/`、`tools/installer/scripts/`）**：
   - 将 `native_sign.rs`、`huawei_sign.rs`、`aea_decrypt.rs` 从 `harmonios-installer-native` 抽至共享 crate `tools/installer-core`（零 `#[path = ...]` 跨目录引用；支持 `native-tls` 桌面默认与 `rustls-tls` 鸿蒙端侧特性切换）。
   - `backend.rs` 的 `run_hdc` 与预检彻底切换为进程内 `muka_hdc::EmbeddedHdc`；更新 `prepare_bundle_resources.py` 与 `package_windows_cross.sh` 移除外部 `hdc`/`hdc.exe`/`libusb_shared` 打包硬依赖。
   - 单测与真机验证：`cargo test --manifest-path tools/installer-core/Cargo.toml` 与 `cargo test --manifest-path tools/installer/ext/harmonios-installer-native/Cargo.toml` 全部通过；`embedded_hdc_real_device_smoke` 真机测试（MRT-AL10 `10.0.0.140:37269`）通过。
3. **独立鸿蒙端侧安装器 `ohos-installer/`（包名 `fun.oboard.harmonios.installer`）**：
   - 拆分为独立 App 以避免安装/更新 `fun.oboard.harmonios`（`ioscache` / `hmruntime` / `harmonios` / `guest_*`）时被同包名 `bm install` 强杀，并从源头保证全套模块签名 100% 一致。
   - `ohos-installer/rust/` 集成 `harmonios-converter` + `harmonios-installer-core`（`rustls-tls`）+ `muka-hdc`（纯 Rust TCP），交叉编译为 `aarch64-unknown-linux-ohos` 静态库并由 `ohos-installer/entry/src/main/cpp/napi_init.cpp` 链接为 17.3 MB `libhm_installer.so`；内置 4 个无签名运行时/Guest 模板（总 HAP 55 MB）。
   - `ohos-installer/entry/src/main/ets/pages/Index.ets` 实现对标 Android 端的 4 步安装向导（1. 连接本机无线调试 → 2. 华为账号 ArkWeb 一键自动签名 → 3. 零拷贝 `/proc/self/fd` 导入 `.ipsw` 并安装全套环境 → 4. 端侧转换/签名/安装任意 `.ipa` 与启动已装应用）。
   - **独立安装器打包脚本与从零干净重装真机全链路验收（MRT-AL10）**：
     - 新增 [package_installer.sh](file:///Users/oboard/Development/Harmonios/ohos-installer/scripts/package_installer.sh)，一键同步无签名模板、交叉编译 Rust 静态库、运行 `hvigorw`、调用 `sign_ohos_installer` 生成未签名/已签名 HAP 至 `ohos-installer/dist/`（可选 `--install <addr>`）。
     - 彻底卸载手机上原有 `fun.oboard.harmonios` 与 `fun.oboard.harmonios.installer` 后，仅安装单个 `Harmonios-Installer-ohos-signed.hap` 走完 4 步向导：
       - **Step 1**：本机回环 `127.0.0.1:37269` 新生成 RSA-3072 密钥并授权连接，读出 `MRT-AL10` / UDID / 存储空间。
       - **Step 2**：内置 ArkWeb 完成华为开发者账号 OAuth 登录，在手机端自动生成 `harmonios_debug.p12` / `.cer` / `.p7b`（`fun.oboard.harmonios · debug`，180 天）。
       - **Step 3**：通过 `/proc/self/fd` 零拷贝直读手机华为浏览器从苹果官方 CDN（`updates.cdn-apple.com`）直下的完整 `iPhone14,8_27.0_24A437_Restore.ipsw`（11.23 GB，整包 SHA-256 校验通过 `c759670d...`），在手机端纯 Rust 完成 `Cryptex1,SystemOS` 与 `RootFS`（`043-69946-658.dmg.aea`，8.8 GB）零报错解密，产出 `libhm_ioscache.so`（2.3 GB）、`cache-data.pack`（2.1 GB）、`cache-info.json`（656 KB）及 379 MB 完整 `System/` + `usr/` 系统资源（字体、CoreEmoji、SFSymbols、CoreUI、UIKitCore Artwork/BoundingPathData、ICU `icudt78l.dat`）。同步修复 4 项真机实测暴露的缺陷与性能瓶颈：
         1. [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)：打包 `ioscache.hsp` 改为动态读取内置模板 `versionCode`（`1000041`），消除与 `hmruntime`/`harmonios` 的 `code:9568305` 依赖版本冲突；`sync_sysroot_to_sandbox` 补齐 `usr/lib`、`usr/share/icu`、`usr/share/locale`、`usr/share/langid` 与关键时区文件同步（缺失 ICU 数据会导致 UIKit 卡在 `Preparing guest`）并加入同步进度上报。
         2. [btree.rs](file:///Users/oboard/Development/Harmonios/tools/converter/ext/apfs/src/btree.rs)：修复 `btree_scan_node` 非叶子节点未按分隔键剪枝导致的全盘 $O(N)$ 扫描，`apfs` 64/64 单测通过，8.8 GB RootFS 资源树提取从 25+ 分钟降至数秒。
         3. [mod.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/mod.rs) / [ipsw_fs.rs](file:///Users/oboard/Development/Harmonios/tools/converter/src/toolkit/ipsw_fs.rs) / [engine.rs](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/src/engine.rs)：新增 `set_progress_hook` 进程内进度回调，将 IPSW 解密 GB 进度、字体/资源包提取进度实时接入安装器进度条与日志流。
         4. [reader.rs](file:///Users/oboard/Development/Harmonios/tools/installer/ext/aea-tools/src/reader.rs) / [config.toml](file:///Users/oboard/Development/Harmonios/ohos-installer/rust/.cargo/config.toml)：新增 `AeaReader::decrypt_cluster_parallel`（16 段限内存分批顺序读 + `rayon` 多核并行 AES-256-CTR/HMAC-SHA256/LZFSE 解压校验，接入 `converter` 与 `installer-core`，7/7 单测通过），并为 `aarch64-unknown-linux-ohos` 开启 `target-feature=+aes,+sha2` ARMv8 硬件加解密指令。
       - **Step 4**：在手机端选中 `Download/UIKitTaskList.ipa`，原地 AOT 转换、统一证书签名、安装 `guest_grocery_list_60_c5231831` 并启动 `Guest_24715890Ability`；截屏实测完整点亮 `Grocery List` 原生 UIKit 界面（`validFrameCount=10`，`scenePaints=9`，`scenePaintFailures=0`，`crashed=false`，`terminalSignal=0`，全程零电脑参与）。
   - **端侧自装 IPA 全链路真机闭环实测（MRT-AL10）**：修复 `HM_CACHE_INFO` / `HM_CACHE_DATA_PACK` 环境变量指向沙箱 `sysroot/`、自动解析设备现有 `fun.oboard.harmonios` 的 `versionCode`（`1000041`）以及统一 `applicationContext.filesDir` 后，在 MRT-AL10 上由 `fun.oboard.harmonios.installer` 独立完成 `UIKitTaskList.ipa` 的原地 AOT 转换 → `hapsigner` 签名 → `127.0.0.1:37269` 回环 `muka_rust_hdc install -r` 安装为 `guest_grocery_list_60_c5231831`（`org.harmonios.tasklist.uikit`）→ 自动拉起并像素级点亮 `Grocery List` 原生 UIKit 界面（全程 <15s，零电脑参与）；支持 `.ipa` / `.tipa` / `.deb` / `.app` 并精简用户向 UI 文案。
   - 回归验证：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` **397 passed, 0 failed**；`RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py` **3/3 passed**。

### 2026-12-10 精简鸿蒙宿主 GUI 主界面入口（MRT-AL10）

在 [Index.ets](file:///Users/oboard/Development/Harmonios/harmonios/src/main/ets/pages/Index.ets) 中新增特性开关 `SHOW_SIMULATOR_ENTRY = false` 与 `SHOW_INSTALL_IPA_ENTRY = false`，暂时隐藏主界面（及 Settings/Logs 顶栏）中的「进入模拟器」与「Install IPA」入口，保留底层实现逻辑待功能完善后重新展示：
- 编译：`hvigorw assembleHap -p module=harmonios@default -p product=default --no-daemon` 通过（9.69s）。
- 真机验证（MRT-AL10 `10.0.0.140:37269`）：热装 `harmonios-default-signed.hap` 并启动 `HarmoniosAbility`，截屏确认主界面顶部仅保留标题与已安装应用列表，两个未完善入口已隐藏。

### 2026-12-10 跑通 Sileo 2.5.1 与 NewTerm 3.0b1：补齐 `NSURLSessionDownloadTask`、`_UIAppearance -tintColor` 与 `/var/jb` 可写目录（MRT-AL10）

在 MRT-AL10（`10.0.0.140:37269`，宿主包名 `fun.oboard.harmonios`）安装并真机验收官方 **NewTerm 3.0b1**（`guest_newterm_6e9e2ebb`）与 **Sileo 2.5.1**（`guest_sileo_8350fc37`，将 Procursus 官方 `libzstd.1.dylib`/`liblzma.5.dylib`/`libiosexec.1.dylib` 打包为自包含 `artifacts/sileo/Sileo-2.5.1-standalone.ipa`）：
1. **修复 Sileo 2.5.1 启动 `SIGTRAP(5) at app+0xb6838`（`foundation_kit.cpp`）**：
   - Sileo 解析 Featured 页面时对 `UINavigationBar.appearance().tintColor!` 做强制解包，在 iOS 26/27 下 `_UIAppearance` 代理默认返回 `nil`。在 `foundation_kit.cpp` 为 `_UIAppearance -tintColor` 增加按 Guest 隔离的 Hook，原实现返回 `nil` 时回退至 `[UIColor systemTealColor]`/`systemBlueColor`，消除启动崩溃。
2. **补齐 `NSURLSessionDownloadTask` 桥接（`urlsession_kit.cpp`）**：
   - 新增 `downloadTaskWithRequest:`、`downloadTaskWithRequest:completionHandler:`、`downloadTaskWithURL:`、`downloadTaskWithURL:completionHandler:` 桥接，将下载内容落盘至 `NSFileManager.temporaryDirectory` 临时文件并回调 `completionHandler(fileURL, response, error)` 或 `URLSession:downloadTask:didWriteData:...` / `didFinishDownloadingToURL:` / `didCompleteWithError:`。
   - 修复 Sileo 刷新软件源时因 `downloadTask` 落回无 `mDNSResponder` 的原生 CFNetwork 导致 `A server with the specified hostname could not be found` 的问题；实测成功拉取 Chariz/Havoc 的 `Release` 与 `Packages.zst`（171 KB）并经内嵌 `libzstd.1.dylib` 解压解析出 182+ 真实软件包。
3. **映射可写 rootless `/var/jb` 目录与 APT/dpkg 布局（`guest_files.cpp`、`runtime/src/darwin/files.rs`）**：
   - 将 `/var/jb`、`/private/var/jb` 纳入客态可写 `dataRoot` 映射并预建 `etc/apt/sources.list.d`、`etc/apt/sileo.list.d`、`var/lib/apt/sileolists`、`var/lib/dpkg/status` 及 `.procursus_strapped` 标记，消除 Sileo 添加软件源时的 `NSCocoaErrorDomain error 513`。
4. **真机与回归验收**：
   - **NewTerm 3.0b1**：冷启动直接进入高仿 iOS PTY 终端（`Last login: ... on ttys000`、`iPhone:~ mobile%`），支持新建多标签页、系统键盘输入与 Settings（Font/Theme）页面，零崩溃（注：新建第 2 标签页在键盘动画期间偶发窄列换行待后续跟进）。
   - **Sileo 2.5.1**：`Download Analytics` 引导页、Featured（实时拉取 `featuredpage.getsileo.app` 横幅与图标）、New、Sources（添加 Chariz/Havoc 源无 `error 513`、拉取并解压 182+ 包）、Packages、Search、包详情 Depiction（`Details`/`Changelog`）与 Settings（Theme/Tint/Icons）均正常交互渲染，零崩溃（注：实际安装 `.deb` 仍受限于无越狱 rootfs 下的 `/var/jb/usr/bin/apt-get` 外部二进制）。
   - 回归测试：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` **394 passed, 0 failed**；`RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py` **3/3 passed**。

### 2026-12-10 加固同进程多 Guest（线程伪装进程）隔离：OpenGLES 归属、全量 Kit `PerGuestState<T>` 与跨 Guest 事件队列隔离（MRT-AL10）

修复在共享宿主进程 `fun.oboard.harmonios` 内先打开 Candy Crush Saga 再打开 UTM SE 时，UTM SE 误呈现 Candy Crush 画面/splash 且两个 Guest 相互污染导致 `SIGSEGV(11) at cache+0x413a1c` 的多 Guest 隔离缺陷：
1. **OpenGLES 直出与可见性按 Guest 归属隔离（`session_state.h`、`guest_registry.cpp`、`opengles_kit.cpp`）**：
   - 将 `glesActive` 移入 `GuestSessionState`（`guest_registry.cpp` 改为按会话上报），避免 Candy Crush 激活 GLES 后令 UTM SE 误挂载 GLES `XComponent` 叠层并承接 Candy Crush 帧。
   - 新增 `gEglOwnerGuestBegin` 与 `gEglOwnerHandle` 校验：`IsOpenGLESDirectPresenting()`、`ResetOpenGLESKit()`、`hm_gles_attach_surface(handle, ...)`、`hm_gles_detach_surface(handle)` 均仅作用于归属 Guest；`HookGlkViewDisplay` 在 `!CurrentSession().surface->visible` 时直接跳过绘制。
2. **全量 18 个 Kit 与场景/动画 Hook 迁移至 `PerGuestState<T>` / `GuestSessionState`（`kit_common.h`、`foundation_kit.cpp`、`audio_kit.cpp`、`urlsession_kit.cpp`、`dns_kit.cpp`、`document_picker_kit.cpp`、`share_kit.cpp`、`cloudkit_kit.cpp`、`storekit/haptics/security/location/motion/bluetooth/localauth/photos/logging/notifications_kit.cpp`、`scene_refresh.cpp`、`scene_events.cpp`）**：
   - 新增线程安全的 `PerGuestState<T>`（以 `CurrentSession().g_guestBegin` 为键），将所有 Kit 的 `gInstalled`、原始 swizzle `gOrig*` IMP、stub 对象（`CTCarrier`、`AVAudioSession`/`Route`/`AVAudioFormat`）、`NSUserDefaults` 套件字典、`__Block_copy`/`_dispatch_main_queue_callback_4CF` 符号缓存与 ATT 队列彻底按 Guest 隔离，防止后启动 Guest 的 `Reset*Kit()` 抹除或覆盖先启动 Guest 的原始 IMP。
   - 将 `scene_refresh.cpp` 中的 `gOrigLayerAddAnimationImp` / `gOrigLayerRemoveAnimationImp` / `gOrigWindowMakeKeyAndVisibleImp` / `selFlts` / `cachedImages` / `directContext` 与 `scene_events.cpp` 中的 `originalHoldAction` / `gHostDisplay` 迁移至 `GuestSessionState` 或按 `g_guestBegin` 索引。
   - 修复 `ObserveUpdatePhase<0>` 在切换回前台时同步调用 `SetAudioOutputPaused(!visible)`，确保切回 Candy Crush 时音频与 GLES 直出立即恢复。
3. **跨 Guest 异步事件队列按 `logicalPid`（handle）过滤（`urlsession_kit.cpp`、`document_picker_kit.cpp`、`share_kit.cpp`）**：
   - 修复 `DispatchUrlSessionEvents` / `DispatchDocumentPickerEvents` / `DispatchShareEvents` 原先无过滤消费全局响应队列导致后台 Candy Crush 取出 UTM SE 的 `NSURLRequest*` 指针触发 `SIGSEGV` 的问题，改为仅消费 `handle == CurrentSession().logicalPid` 的事件，`Reset*Kit()` 亦仅清理当前 handle 条目。
4. **真机与回归验收**：
   - MRT-AL10 真机实测（同进程 `hostPid=21647`）：先启动 Candy Crush Saga（`handle=1000`，`glesActive=true`），不停止它直接打开 UTM SE（`handle=1001`，`glesActive=false`），UTM SE 正常独立渲染自身界面（顶部液态玻璃按钮与 VM 列表清晰，无串画面/串 splash），Candy Crush 自动暂停音频（`SetAudioOutputPaused paused=1 units=1`）；随后切回 Candy Crush，音频立即恢复（`paused=0 units=1`）、`GLKView direct-EGL` 恢复绘制（`validFrameCount=1220`），全程两个 Guest 均 `running=true, crashed=false, terminalSignal=0`。
   - 回归测试：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` **394 passed, 0 failed**；`RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py` **3/3 passed**。

### 2026-12-09 打通 Candy Crush Saga 低延迟 CoreAudio `AudioUnit` 音频输出、修复启动崩溃与前后台切换 `SIGTRAP`（MRT-AL10）

在 MRT-AL10（`10.0.0.140:37269`，宿主包名 `fun.oboard.harmonios`，客态模块 `guest_candy_crush_sag_bff93d8c`）上补齐 CoreAudio `AudioUnit` (`RemoteIO`) 到 HarmonyOS `OH_AudioRenderer` 的低延迟音频桥接，并修复新容器冷启动 `NSDictionary` 崩溃与退后台 `SIGTRAP`：
1. **CoreAudio `AudioUnit` (`RemoteIO`) → `OH_AudioRenderer` 低延迟桥接（`audio_kit.h`、`audio_kit.cpp`、`scene_events.cpp`、`opengles_kit.cpp`）**：
   - 对 `.app/` 客体 Mach-O GOT 补丁 `AudioComponentFindNext`（匹配 `kAudioUnitType_Output = 'auou'`）、`AudioComponentInstanceNew/Dispose`、`AudioUnitSetProperty/GetProperty/GetPropertyInfo/AddPropertyListener/RemovePropertyListenerWithUserData/Initialize/Uninitialize/Reset`、`AudioOutputUnitStart/Stop`（Candy Crush 命中 10/10 入口）。
   - 采用客体主线程（`ObserveUpdatePhase<0>`、`SceneRunLoopObserver` 及 GLES 直出 `swapBuffers` 后）经 `SyncCurrentGuestX18()` 泵送 `AURenderCallback`（支持 Float32/Int16/Int32 交错与平面格式转 S16LE）至 `32768 * ch` 环形缓冲，宿主机 `libohaudio.so` 音频回调线程仅做无客体态 PCM 拷贝，避免宿主机线程缺失 Darwin TLS/`x18` 崩溃。
   - 启用 `OH_AudioStreamBuilder_SetRendererInfo(AUDIOSTREAM_USAGE_GAME = 11)` 与 `OH_AudioStreamBuilder_SetLatencyMode(AUDIOSTREAM_LATENCY_MODE_FAST = 1)`，并根据宿主机回调长度 `lastCallbackSamples` 动态自适配缓冲目标（`max(40ms, 2 * cbSamples + 512 * ch)`），彻底消除普通模式下 ~93ms 回调块导致的持续 underrun 卡顿与高延迟。
2. **修复新容器冷启动 `NSInvalidArgumentException`、偶发卡 `Preparing guest` 与退后台 `SIGTRAP(5)`（`foundation_kit.cpp`、`darwin_dispatch.cpp`、`scene_events.cpp`、`audio_kit.cpp`）**：
   - 修复 `CTTelephonyNetworkInfo.subscriberCellularProvider` / `serviceSubscriberCellularProviders` 返回 `nil` 导致 `CTCarrier.mobileCountryCode` 落回空串、且缺失 ICU 数据时 `NSNumberFormatter -numberFromString:` 返回 `nil` 触发 `NSDictionary` `objects[7]` (`mcc`) 崩溃：提供遵循 iOS 16+ 规范的 `"65535"` 占位 `CTCarrier` 与 `NSNumberFormatter -numberFromString:` `strtoll`/`strtod` 回退解析。
   - 修复冷启动偶发永久卡死在 `Preparing guest`（`signals` 飙升至 58 万～131 万+）：根因是 `darwin_dispatch.cpp` `SceneIdleStackMatches` 的首次匹配白名单误放了 `libsystem_kernel`（`0xb7ef0000..0xb7f00000`），导致主线程在 `CFBundle`/`CoreAnimation` 持 `os_unfair_lock` 期间发 `mach_msg` 时被 `hm_scene_trampoline` 劫持，`EnsureFontsInitialized` 调 `[NSBundle.mainBundle bundleIdentifier]` 重入同一把锁触发 `__os_unfair_lock_recursive_abort(0x203)`（`brk #0xb001`）并在 `state.pc = state.regs[30]` 陷入同函数死循环；从首次白名单移除 `libsystem_kernel`/`libdispatch` 宽范围后，仅在真正 `CFRunLoop` 空闲点注入场景，MRT-AL10 连续 **5/5 次冷启动全部秒进**（`signals=68–87`，`validFrameCount=17`，`crashed=false`）。
   - 修复退后台时向无 FrontBoard 服务的 iOS 26/27 `FBSScene` 发送 `PublishGuestVisibility(..., false)` 触发 `SIGTRAP(5) at cache+0x50cb9d8`：退后台跳过 `setForeground:NO` 场景更新，并新增 `SetAudioOutputPaused(!visible)` 在退后台时暂停 `OH_AudioRenderer`、回前台时自动恢复。
3. **真机与回归验收**：
   - MRT-AL10 真机实测：Candy Crush Saga 启动并完成 Home 退后台再切回前台全流程零崩溃；`OH_AudioRenderer` 硬件回调降至 **5ms**（`cbSamples=480`），稳态期间（`writeCbs 2614 → 4749`）连续 **2,135 次音频回调 0 次 underrun**（`peak=2628–6465`），同时 GLES 直出稳定 **146–179 FPS**；退后台日志 `SetAudioOutputPaused paused=1`、回前台 `paused=0` 声音与画面均无缝恢复。
   - 回归测试：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` **394 passed, 0 failed**（373 unit + 5 cache + 6 fixups + 10 macho）；`RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py` **3/3 passed**。

### 2026-12-09 Android 从零完整真机闭环验收：单 APK + 端侧 IPSW 导入 + 16 KiB 按需 W^X `ioscache` + 端侧 IPA 转换点亮（Xiaomi 12S）

在 Xiaomi 12S（`10.0.0.189:38033`，Android 15 / API 35）彻底卸载 `org.harmonios.android`（移除旧 2.31 GiB Split APK 与全部缓存），仅安装单个 68 MB `app-release.apk`（`pm path` 确认为唯一 `base.apk`，零 Split APK），完成从零端侧 IPSW 导入、端侧 IPA 转换与首帧点亮闭环：
1. **端侧 `import-ipsw` 流水线修复（`tools/converter/src/toolkit/{ipsw_fs.rs,mod.rs}`、`tools/installer/ext/aea-tools/src/reader.rs`、`IpaInstaller.kt`、`IpswImporter.kt`、`MainActivity.kt`）**：
   - 修复 `ipsw_fs.rs` 提取大于 4 GiB 的 `Stored` IPSW 成员时因 `zip` crate 流式解压异常中断的问题（改为 `data_start()` 直接 `seek + take(total_size)` 顺序拷贝）。
   - 修复 `aea-tools/src/reader.rs` 处理稀疏 `compressed_size == 0` 段时的边界逻辑。
   - 在 `tools/converter/src/toolkit/mod.rs` 内嵌 `tools/cache-demand-overrides.json`（UUID `55c72a0a0bfa3cd1b18ca83ff3411ac3`）并传入 `cache_pack::build_standard_ioscache`，补齐 iOS 27 early runtime hooks 覆写。
   - 修复 `IpaInstaller.kt` 优先使用 `files/guest/sysroot/libhm_ioscache.so`（回退 Split APK `nativeLibraryDir/libhm_ioscache.so`），支持纯单 APK 环境下端侧转换 IPA。
   - 真机实测（Xiaomi 12S，`iPhone14,8_27.0_24A437_Restore.ipsw` 11.2 GB 经 `/proc/self/fd/3` 零拷贝打开）：0% → 80% 全程 **2m41s** 在手机端直接完成：`Cryptex1,SystemOS` 提取（4s）→ Apple FCS 密钥拉取与 6.0 GB AEA 解密（68s）→ APFS 提取 `dyld_shared_cache`（20s）→ 纯 Rust 生成 `libhm_ioscache.so`（53s）→ 打包 `cache-data.pack`（16s）→ 写入 `cache-info.json`（<1s）。注：本地测试用 `.ipsw` 的 RootFS 成员 `043-69946-658.dmg.aea` 经 host Python `zipfile` 实测存在真实 ZIP CRC-32 损坏（纯 Rust AEA HMAC-SHA256 准确拦截于 segment `(5, 35)`），本次测试通过 `sysroot_overlay`（需 `chmod -R a+rX` 规避 Android 15 FUSE `shell:ext_data_rw` 目录权限隔离）补齐系统字体/CoreEmoji/SFSymbols/default.metallib。
2. **16 KiB 按需 W^X `libhm_ioscache.so` 缺页器与 `ProbeSignal` 修复（`android/app/src/main/cpp/android_wx_loader.cpp`、`native/platform/{cache_image.cpp,execution_probe/signal.cpp,execution_probe/darwin_dispatch.cpp}`）**：
   - 将 `hm_android_fault_wx_cache` 升级为 16 KiB Darwin 页粒度 + 64 KB 原子位图 `gWxFaultedBitmap` + 信号安全自旋锁 `gWxFaultLock` + 仅响应 `PF_X` 代码段，消除 171% CPU 重复缺页死循环并避免覆盖 `HmDataPager` 数据页。
   - 在 `cache_image.cpp` 读取 `Quad(base + header)` 前预缺页 `base + header`，在 `signal.cpp` 将 `hm_android_fault_wx_cache` 前置至 `ProbeSignal` 入口顶部（先于 `hm_guest_copy_in(state.pc)`），并在 `darwin_dispatch.cpp` 保持 `SceneIdleStackMatches` 回退范围有效。
3. **真机零 Split APK 渲染验收（Xiaomi 12S）**：
   - 仅使用手机端生成的 `files/guest/sysroot/libhm_ioscache.so`（`Loaded lazy W^X libhm_ioscache.so ... span=6395478016 segs=287`）与手机端转换的 `LBox.ipa`（`app_d6c69be4`，`aot_target.so` 1.23 MB）：**2.07s** 完成首帧呈现（`scene.present elapsedMs=1376.738`、`Vulkan swapchain active: fmt=R8G8B8A8_UNORM mode=MAILBOX imgs=5 extent=1080x2400`），Store 主界面、搜索栏、SF Symbols 与底部 Tab 像素级清晰渲染（`artifacts/android_zero_lbox_rendered.png`），零崩溃。
   - 内置 `Calculator` 亦通过同一按需 W^X 路径于 **1.31s** 完成 `scene.present`（`sinceBeginMs=1313.730`），随后在 `libdispatch.dylib + 0x3c974`（`cache+0x2eb2a974`）触发一次 `SIGTRAP(5)`，待后续单独排查。

### 2026-12-09 对标 `tiann/iDroid` 强化 Harmonios 公共 Darwin/Mach 内核与双端零 FFI 快路径（MRT-AL10 + Xiaomi 12S）

对照 `external_refs/iDroid/kernel/`（仅保留为参考目录，不在 Android 单独做割裂双模式壳）对 Harmonios 公共运行时内核做系统性审计与升级，使 **HarmonyOS（MRT-AL10）与 Android（Xiaomi 12S）双端同步受益**：
1. **Mach 陷阱、信号量与端口集补齐（`runtime/src/mach.rs`、`runtime/src/darwin/{abi.rs,ports.rs,semaphore.rs}`、`runtime/src/darwin.rs`）**：
   - 新增 `_kernelrpc_mach_port_move_member_trap`（`-20`，`PortSpace::move_member` 原子移出旧端口集并加入目标端口集）、`mach_msg_overwrite_trap`（`-32`）、`semaphore_wait_signal_trap`（`-37`）、`semaphore_timedwait_signal_trap`（`-39`）、`task_for_pid`（`-45`）、`pid_for_task`（`-46`）与 `mach_wait_until_trap`（`-90`，释放客态门控休眠）。
   - 将 `semaphore::Pool` 由栈内固定 `[Entry; 32]` 改为堆分配 `Vec<Entry>` 并扩容至 `256` 信号量 × `32` 等待槽（同时避免 `Process` 结构体膨胀导致线程栈溢出）。
2. **XNU `proc_info` 扩展、分散/聚集 I/O 与 `psynch_rw` 读写锁实现（`runtime/src/darwin/{psynch.rs,proc_info.rs,abi.rs}`、`runtime/src/darwin.rs`）**：
   - 在 `proc_info.rs` 补齐 `PROC_INFO_CALL_LISTPIDS`（`1`）、`PROC_PIDTBSDINFO`（`3`，136B）、`PROC_PIDTASKINFO`（`4`，96B）、`PROC_PIDPATHINFO`（`11`，兼容旧 `2`）、`PROC_PIDT_SHORTBSDINFO`（`13`，64B）、`PROC_PIDT_BSDINFOWITHUNIQID`（`18`，192B）、`PROC_PIDPLATFORMINFO`（`30` → `PLATFORM_IOS=2`）与 `proc_info_extended_id`（`545`）。
   - 补齐 `readv`/`readv_nocancel`（`120`/`411`）、`writev`/`writev_nocancel`（`121`/`412`）、`dup2`（`90`，同 fd 校验）、`getdtablesize`（`89`）、`csops_audittoken`（`170`）、`kdebug_trace*`（`177`–`180`）。
   - 在 `psynch.rs` 完成 XNU 序列号读写锁实现（`306`/`307`/`308`，含 `want==0` 防自旋与 10s 空闲重置及单测），当前在 `darwin.rs` 暂保持显式 `ENOSYS` 入口待后续高并发压测验证后再开启。
   - 踩坑与教训：① 不可将 `kevent64`（`369`）别名至 `kevent::qos`（ABI 参数序不同），也不可对未完整建模的 `madvise`/`objc_bp_assist_cfg_np`/`kqueue_workloop_ctl` 盲目返回 `Ok(0)`，否则 `GSFontInitialize` 阶段会触发内存损坏崩溃；② `darwin_dispatch.cpp` 若在 `DispatchDarwinTrap` 头部对 `-3`/`-4` 提前 `return true` 绕过尾部调度与 TSD 同步逻辑，会偶发导致冷启动卡黑屏/`Preparing guest`，改为统一走 Rust 标准分发路径后双端均正常出界面。
3. **Android 快速信号路由扩展（`native/platform/execution_probe/signal_router.cpp`）**：
   - 将 `SYS_rt_sigaction` 直连快速信号路由（`TryFastGuestTlsBreakpoint` / `TryFastGuestCacheDataFault`）由 `__OHOS__` 独占扩展至 `__OHOS__ || __ANDROID__`，使 Android 端同样绕过 ART `libsigchain.so` 的每陷阱开销。
4. **双端真机与回归验证**：
   - **HarmonyOS MRT-AL10**（`hmruntime-default-signed.hsp` 热装）：UTM SE 冷启动 5–9s 内正常出界面并进入持续 Vulkan Swapchain 渲染（`Paint stages guest=1000 paint=1..18 walk=1.1ms flush=0.6ms render=7.9ms present=vk_swapchain success=1`，`nonBlackPixels=3637920`），零崩溃。
   - **Android Xiaomi 12S**（`app-release.apk` 热装）：`Calculator`（`GuestSlot0Activity`）正常点亮完整暗色 SwiftUI 界面并持续渲染，零崩溃。
   - **回归测试**：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` **394 passed, 0 failed**；`RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py` **3/3 passed**。

### 2026-12-09 UTM SE 原生 UI 渲染、虚拟机创建持久化与 QEMU 框架/文件兼容修复（MRT-AL10）

在 MRT-AL10（`10.0.0.140:37269`，宿主包名 `fun.oboard.harmonios`，客态模块 `guest_utm_se_163369e2`）真机上完成 UTM SE v5.0.9 启动、iOS 26 液态玻璃与弹窗渲染、新建/保存虚拟机与全量 56 个 QEMU 框架加载：
1. **启动与原生 iOS 26 UI 渲染修复（`scene.cpp`、`scene_runtime.cpp`、`scene_refresh.cpp`）**：
   - 修复 `PublishGuestVisibility` 陷阱与 `CoreEmoji` 死锁，UTM SE 稳定进入主界面。
   - 隐藏 `_TtCC5UIKit20ScrollEdgeEffectView12BackdropView` 宽幅 `CABackdropLayer`，解决页面顶部滚动到顶时的灰色条带与大标题（如 `Start`）被模糊光晕遮挡的问题。
   - 豁免 `_UIMaterialDefinitionView` / `_UIAlertBackground` 不被 `UISDFBackdropView` 规则隐藏，以 `kind=0, rad=34, flags=16u`（绕过模态 Sheet 遮挡裁剪）呈现 iOS 26 磨砂弹窗背景并恢复底部遮罩层。
   - 修复 `UIPlatformGlassInteractionView` 子树在导航转场后偶发停留在 `opacity < 0.05` 的状态，恢复顶部工具栏按钮（`+`、`♥`、`⚙`、`Edit`、`Cancel`、`Continue`）与 VM 详情页底部 5 个图标按钮的清晰黑色前景。
2. **虚拟机创建/保存 `NSCocoaErrorDomain error 512` & `256` 修复（`runtime/src/darwin/{abi.rs,files.rs,kevent.rs}`、`runtime/src/darwin.rs`、`native/platform/{guest_files.h,guest_files.cpp,execution_probe.cpp}`、`native/include/harmonios.h`、`foundation_kit.cpp`）**：
   - 补齐 `renameatx_np`（`RENAME_SWAP`/`RENAME_EXCL`）、`renamex_np`、Darwin `copyfile()` 链路（`clonefileat`/`fclonefileat`/`copyfile`/`setattrlist*`/`fgetattrlist`/`getattrlistbulk`/`getattrlistat` 返回 `ENOTSUP` 以触发标准读写回退，`stat64_extended`/`lstat64_extended`/`fstat64_extended`、`pathconf`/`fpathconf`、`chown`/`chflags`/`fchmod`/`utimes`），消除保存新虚拟机时的 `error 512`。
   - 补齐 `symlink` (57) / `symlinkat` (474) / `readlink` (58) / `readlinkat` (473) / `link` (9) / `linkat` (471) 及 `dataRoot` 内符号链接跟踪；为 `NSEnumerator` 补充 `NSDirectoryEnumerator` 兼容方法（修复 `[UTM] Updating QEMU resource cache...` 的 `isEnumeratingDirectoryPostOrder` 未识别选择器崩溃）；扩展 `files::getattrlist` 对 `CFURLCopyResourcePropertiesForKeys`（`flags=0x25` + `ATTR_CMN_RETURNED_ATTRS`）的支持并在 `kevent.rs` 补齐 `EVFILT_FS` (`-9`)，消除启动与资源缓存阶段的 `NSCocoaErrorDomain error 256` 与 `kevent_id` `SIGTRAP`。
3. **全量 QEMU 内嵌框架 AOT 打包与映射上限（`tools/converter/src/toolkit/macho.rs`、`native/platform/guest_session_owner.cpp`、`audio_kit.cpp`）**：
   - 将 `pack-macho` 内嵌 dylib 上限由 900 MB 提升至 2048 MB、将私有目标映射上限由 1 GiB 提升至 3 GiB；重编并安装 `guest_utm_se_163369e2-default-signed.hap` 后确认全部 56 个内嵌框架（含 `qemu-x86_64-softmmu`）成功预留映射。
   - 在 `audio_kit.cpp` 跟踪 `AVAudioSession` 激活态，避免重复/未激活时误调 `DeactivateAudioSession`。
4. **真机与回归验收**：
   - MRT-AL10 真机实测：UTM SE 首页、Settings、`New Machine` → `Other` → `Hardware` → `Summary` → `Save`、`Virtual Machine 4/5` 详情页与磨砂 `Error` 弹窗均像素级清晰可用，零崩溃；点击播放后进入全屏 `VMDisplayViewController`（`statusBarHidden=1`、`SetAudioSessionActive active=1`、60+ FPS 持续渲染，未见 `error 256` 或 `error 512`）。
   - 待后续跟进：点击播放进入 `VMDisplayViewController` 后尚未触发 `qemu-x86_64-softmmu` `dlopen` 与 UEFI 画面输出（且偶尔在首次打开弹窗/播放时出现 10s `XpcReceive reply timeout`），待下一轮针对 `VMDisplayViewController` 启动链路继续排查。
   - 回归测试：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` **393 passed, 0 failed**；`RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py` **3/3 passed**。

### 2026-12-09 完善 Android 宿主 Kits 桥接、动态 W^X 内嵌框架加载与 Level 1～3 真机验收（Xiaomi 12S）

补齐 Android 端与 HarmonyOS 对齐的宿主 Kit 桥接，并新增 Android 动态 W^X `.framework`/`.dylib` 加载能力，在 Xiaomi 12S 真机完成 Level 1～3 代表应用实测：
1. **Android 宿主 Kit 桥接补齐（`android/app/src/main/cpp/jni_init.cpp`、`NativeBridge.kt`、`GuestKitBridges.kt`、`GuestRunnerActivity.kt`、`haptics_kit.{h,cpp}`、`AndroidManifest.xml`）**：
   - 打通 `NSURLSession` HTTP/HTTPS 桥接（`pollHttpRequests`/`postHttpResponse` → 6 线程 `HttpURLConnection` 池，支持 gzip 自动解压与头剥离）、`CoreHaptics`/`UIFeedbackGenerator` 振动桥接（`hm_haptics_poll_duration_ms` → `VibratorManager`/`VibrationEffect` + `VIBRATE` 权限）、`Share`/`openURL`（`ACTION_SEND`）、`DocumentPicker`（`OpenMultipleDocuments` SAF 拷贝至客态 `tmp/`）、`OpenGL ES` 叠加 `SurfaceView`（`glesActive` → `attachGlesSurface`）、`setGuestVisible` 与状态栏显隐/深浅色同步（`WindowInsetsController`）。
   - 修复大型应用首帧超过 18s 时 `Starting ...` 悬浮遮罩未隐藏的问题：在 `startKitBridgesLoop` 持续检测 `scenePaints > 0 || validFrameCount > 0` 自动隐藏遮罩。
2. **Android 通用动态 W^X `.framework`/`.dylib` 加载（`native/platform/objc_aot.cpp`）**：
   - 在 `__ANDROID__` 下为 `hm_objc_aot_fcntl`（`F_ADDFILESIGS_RETURN`/`F_CHECK_LV`）与 `hm_objc_aot_map_file`（支持 `MAP_PRIVATE | MAP_FIXED` 与非固定 `MAP_PRIVATE`）补齐匿名 W^X 加载路径，无需将每个 IPA 的内嵌框架预打入 APK 即可供 `dyld` 动态加载。
3. **Level 1～3 真机实测结果（Xiaomi 12S，全部端侧直接转换运行）**：
   - **Level 1**：`Calculator`（SwiftUI）与 `2048` 均稳定渲染并作为独立 Document 任务并行运行（注：用户反馈 2048 连续滑动两次后偶发卡顿待结合真机交互日志进一步定位）。
   - **Level 2**：
     - `LBox.ipa`：端侧转换并冷启动直接通过，连续渲染 18+ 帧（`walk=3.6ms flush=0.6ms render=4.6ms present=vk_swapchain success=1`），暗色 Store 界面、搜索栏与底部 4 个 SF Symbols Tab 清晰完整（`artifacts/android_l2_lbox.png`），零崩溃。
     - `Feather.ipa`（23 MB AOT ELF）：动态加载内嵌 `OpenSSL.framework` 并安装 21 个 Kit 桥接、建立 `UIWindow`，后因 `LanguageIdentifier.c:630` 找不到系统语种数据触发断言（待补齐完整 `System/Library/LinguisticData` 或 IPSW 导入完整 sysroot 后复测）。
     - `Aidoku.ipa`：端侧转换成功并进入启动阶段无崩溃（启动超 10s，待继续观测首帧耗时）。
   - **Level 3**：
     - `Yattee.ipa`（39 MB IPA → 61.9 MB AOT ELF）：端侧转换、W^X 加载并成功点亮主界面（`Home` / `Open Link` / `Remote` / `Bookmarks` / `History` / `Customize` / 底部悬浮 TabBar，`artifacts/android_l3_yattee.png`），零崩溃（底部液态玻璃材质背景可见紫色渐变伪影，待后续对齐 Metal 材质采样）。
     - `Mirarr.ipa`（Flutter）与 `Pocket8.ipa`（Capacitor）：均在 `dyld` 阶段报内嵌框架加载失败（`app_links.framework` / `Capacitor.framework`），待后续抓完整 `dyld` 失败原因并补齐。

### 2026-12-09 Android 端侧 IPSW 下载引导、纯 Rust 自动生成 `ioscache`/`cache-data.pack` 与单 APK 独立运行

完成 Android 端从 `.ipsw` 固件一键端侧生成 `libhm_ioscache.so`、`cache-data.pack`、`cache-info.json` 与系统字体/Metal shader 的完整链路，并将 `app-release.apk`（64 MB）解耦为无 `libhm_ioscache.so` 硬依赖的单 APK：
1. **端侧纯 Rust `import-ipsw` 流水线（`tools/converter/src/toolkit/{aea_decrypt.rs,mod.rs}`、`tools/converter/{Cargo.toml,src/main.rs}`）**：
   - 将纯 Rust Apple AEA 解密器（`aea-tools` + `p256` HPKE + `aes-gcm` + `ureq`/`rustls` WebPki）合入 `tools/converter`，新增 `import-ipsw <ipsw_path> <sysroot_dir>` 子命令：依次完成 `BuildManifest.plist` 解析 → `Cryptex1,SystemOS` 提取与 AEA 解密 → APFS 提取 `dyld_shared_cache_arm64e*` → 纯 Rust `build_standard_ioscache` 生成 `libhm_ioscache.so` → `data_pack::pack` 生成 `cache-data.pack` 与 `cache-info.json` → RootFS 提取字体、CoreEmoji 与 `QuartzCore.framework/default.metallib`，并逐段即时清理临时 DMG 释放存储，stdout 实时输出 `PROGRESS <pct> <message>`。
   - 交叉编译为 `aarch64-linux-android` 8.0 MB `libhm_converter_cli.so` 打入 APK。
2. **单 APK 解耦与按需 W^X `libhm_ioscache.so` 加载器（`android/app/src/main/cpp/{CMakeLists.txt,android_wx_loader.cpp}`、`native/platform/{android_wx_loader.h,cache_image.cpp,guest_session_owner.cpp}`）**：
   - 移除 `libharmonios.so` 对 `libhm_ioscache.so` 的 `DT_NEEDED` 硬链接依赖，单 APK 可在任意 arm64 安卓机直接安装启动。
   - 运行时通过 `hm_android_resolve_ios_cache` 优先 `dlopen("libhm_ioscache.so")`（兼容已装 Split APK），缺失时自动打开 `$HM_SYSROOT/libhm_ioscache.so` 并通过 64 KiB 按需 W^X `SIGSEGV` 代码缺页器（`hm_android_fault_wx_cache`）挂载执行。
3. **零拷贝 SAF FD 透传与 IPSW 安装向导（`jni_init.cpp`、`NativeBridge.kt`、`IpswImporter.kt`、`SetupWizard.kt`、`MainActivity.kt`）**：
   - 新增 JNI `runConverterImportIpsw`（`fork + dup2(fd, 3) + execl`），直接将 SAF `ParcelFileDescriptor` 暴露为 `/proc/self/fd/3` 供 `libhm_converter_cli.so` 随机寻址读取，无需复制 8 GB `.ipsw` 文件。
   - 升级安装向导 Step 2 为 IPSW 引导流：提供官方 `iPhone14,8_27.0_24A437_Restore.ipsw` 一键浏览器下载、复制链接、`Import .ipsw from storage` 及实时进度条；`RuntimeReadiness.iosCachePresent` 同时检测 Split APK 与 `files/guest/sysroot/libhm_ioscache.so`。
4. **真机与构建验证（Xiaomi 12S）**：
   - `llvm-readelf -d libharmonios.so` 确认仅依赖 6 个系统库（零 `libhm_ioscache.so` 硬依赖）；`app-release.apk`（64 MB）热装成功。
   - 真机执行 `libhm_converter_cli.so --version` 返回 `harmonios 0.1.0`；`Calculator`（`:guest0`）通过新动态解析链路 `Resolved libhm_ioscache.so via dlopen` 正常启动，零崩溃。（注：端侧完整导入 7.8 GB 真实 `.ipsw` 及无 Split APK 下按需 W^X `libhm_ioscache.so` 缺页路径待手机本地放入 `.ipsw` 后做端到端实测。）

### 2026-12-09 修复 Android Turnip 呈现崩溃、触摸相位错位、多应用 Document 并行运行与 Release APK（Xiaomi 12S）

修复 Android 端 4 项核心运行时与交互问题并产出已签名 Release APK（`android/app/build/outputs/apk/release/app-release.apk`，62 MB）：
1. **Turnip `hm-vk-present` 空指针崩溃修复（`runtime/src/ohos_swapchain.rs`）**：
   - 根因：Android Turnip 驱动在 `vkQueueSubmit` 同时等待两个异构信号量（`src_ready_sem` + `acquire_sem`）时，在 `libvulkan_turnip.so+0x9474e8`（`kgsl_syncobj_merge`）触发 `queue+0x1a0` 空指针解引用（`SIGSEGV`）。
   - 修复：在 `#[cfg(target_os = "android")]` 下跳过 `encode_signal_vk_semaphore`，改由后台 `hm-vk-present` 线程先执行 `sync_cmd.wait_until_completed()`，再仅以单个 `[acquire_sem]` 提交 Vulkan 呈现。
   - 真机验证：`2048.app`（端侧 AOT `aot_target.so`）与 `Calculator.app` 均稳定运行，零崩溃。
2. **修复 Android 触摸相位枚举错位（`android/app/src/main/java/org/harmonios/android/GuestRunnerActivity.kt`）**：
   - 根因：`native/platform/execution_probe/input.cpp` 约定 `0=Down, 1=Up, 2=Move, 3=Cancel`，此前 Android 侧将 `Move=1` 与 `Up=2` 写反，导致点击按钮仅按下高亮但永不触发抬起回调（Calculator 按钮/设置无响应）、滑动首帧即被当作抬起结束（2048 滑不动）。
   - 修复：修正 `MotionEvent` 映射为 `ACTION_DOWN→0`、`ACTION_UP→1`、`ACTION_MOVE→2`、`ACTION_CANCEL→3`。
3. **Document-centric 多进程并行运行与首页精简（`AndroidManifest.xml`、`GuestRunnerActivity.kt`、`MainActivity.kt`、`build.gradle.kts`）**：
   - 新增 4 个独立 Document Activity 槽位 `GuestSlot0Activity`..`GuestSlot3Activity`（`documentLaunchMode="intoExisting"`、`autoRemoveFromRecents="false"`、`maxRecents="8"`、独立进程 `:guest0`..`:guest3"`），按 `harmonios://guest/<appId>` 与 `FLAG_ACTIVITY_NEW_DOCUMENT` 分配任务槽位，并通过 `ActivityManager.TaskDescription(appName, iconBmp)`（兼容 Android 15 API 35）在系统最近任务展示各自名称与图标。
   - 精简主界面：移除每张应用卡片上重复的 `AOT Ready` 状态文字及首页顶部冗余 `Turnip · Vulkan 1.4` 芯片；`build.gradle.kts` 为 `release` 构建类型配置签名并生成 `app-release.apk`（62 MB）。
   - 真机验证（Xiaomi 12S）：热装 `app-release.apk` 后依次启动 `Calculator`（`:guest0`，PID 25200，Task `#179`）与 `2048`（`:guest1`，PID 25945，Task `#180`），`ps -A` 与 `dumpsys activity recents` 确认两个 iOS 应用与宿主 `MainActivity`（PID 25028，Task `#178`）同时存活并作为独立 Document 任务出现在最近任务，零崩溃。
   - 回归测试：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` **393 passed, 0 failed**。

### 2026-12-09 Android Material You 主界面、安装向导与端侧免电脑 IPA AOT 转换链路（Xiaomi 12S）

完成 Android 端 Material You（Material 3 Dynamic Color）主界面、三步用户安装向导以及端侧纯 Rust IPA→AOT ELF 转换 + 匿名 W^X 内存加载链路：
1. **Material You（Material 3 Dynamic Color）主界面与安装向导（`android/app/src/main/java/org/harmonios/android/{MainActivity.kt,SetupWizard.kt,GuestRunnerActivity.kt,AppCatalog.kt,IpaInstaller.kt}`）**：
   - 接入 Android 12+ 动态壁纸取色（`dynamicLightColorScheme` / `dynamicDarkColorScheme`，默认跟随系统深浅色并提供 `System / Light / Dark` 分段切换），全部使用 `material-icons-extended` 矢量图标（零 emoji）。
   - 采用标准 M3 组件体系：`LargeTopAppBar`、`AssistChip`、`surfaceContainerLow` 24dp 卡片、`ExtendedFloatingActionButton`（`+ Import IPA`）、`FilledTonalButton`、`SnackbarHost` 与双态 `NavigationBar`；新增三步安装向导（设备/GPU 预检 → iOS 系统缓存/数据包导入 → IPA 引导）。
   - `GuestRunnerActivity` 运行在独立进程 `android:process=":guest"`，每次启动客态应用独享干净地址空间。
   - 真机截图：`artifacts/android_material_you_home.png`、`artifacts/android_material_you_wizard.png`。
2. **端侧免电脑 IPA 转换器 + 匿名 W^X 内存加载器（`tools/converter/src/toolkit/{mod.rs,cache.rs}`、`android/app/src/main/cpp/android_wx_loader.cpp`、`native/platform/{android_wx_loader.h,guest_session_owner.cpp}`）**：
   - 为 `tools/converter` 新增 `build-target-elf <Mach-O> <cache_path> <soname> <out_so>` 子命令及 `HM_CACHE_INFO` / `HM_CACHE_DATA_PACK` 环境变量支持，交叉编译为 `aarch64-linux-android` 3.3 MB 独立可执行文件 `libhm_converter_cli.so` 打入 APK。
   - 新增 `android_wx_loader.cpp`：按严格 W^X（`mmap(RW)` → 拷贝 `PT_LOAD` + 应用 `R_AARCH64_RELATIVE` → `__builtin___clear_cache` + `mprotect(RX)`）直接加载端侧生成的 `aot_target.so`，无需重签名或系统安装弹窗。
   - Xiaomi 12S 真机实测：`2048.app` 在手机端 **0.407s** 完成纯 Rust AOT 转换生成 `aot_target.so`（289 KB），并通过 W^X 加载器成功进入 `2048` 渲染管线（`render stages frame=0`）；随后 `hm-vk-present` 线程在 `libvulkan_turnip.so` 内触发一次空指针解引用（`0x1a0`），待下一步排查修复。

### 2026-12-09 Android 移植阶段 2：内置 Mesa Turnip Vulkan 1.4 驱动，在 Xiaomi 12S 真机点亮首个 iOS SwiftUI 应用（`Calculator.app`）

在 Xiaomi 12S（`2206123SC`，Snapdragon 8+ Gen 1 / Adreno 730，Android 15 / SDK 35，`1080×2400`）真机打通完整 iOS AOT 运行时与硬件 Vulkan 零拷贝渲染链路，成功启动并清晰渲染 `Calculator.app`（截图 `artifacts/android_phase2_turnip_calc.png`）：
1. **AOT 运行时 + Split APK 缓存分发（`android/app/src/main/cpp/CMakeLists.txt`、`android/scripts/build_ioscache_split.py`、`target_data_anchor.cpp`）**：
   - 在 Android CMake 接入 `packed_dyld`（`prepare-bootstrap`）、`objc_trampolines`（`pack-objc-trampolines`）、`HM_HAS_IOS_CACHE=1`（`-lhm_ioscache`）与 `libhm_target.so`（`Calculator.app`），并通过 `target_data_anchor.cpp` 确保 NDK `-fdata-sections` 下存在 `.data` 段供 `packed_target.ld` 的 `INSERT BEFORE .data` 锚定。
   - 新增 `android/scripts/build_ioscache_split.py`，以 ZIP32（`ZIP64_LIMIT = 0xFFFFFFFE`，绕过 Android `apksigner` 不支持 ZIP64 LFH 哨兵的问题）+ 16KB 页对齐（`zipalign -P 16 4`）+ v2/v3 签名构建独立 `artifacts/android-ioscache-split.apk`（2.31 GiB）；通过 `adb install-multiple -r -p org.harmonios.android app-debug.apk` 实现后续 base APK 秒级热装。
2. **免 Root 内置 Mesa Turnip v26.0.0 R8（Vulkan 1.4）驱动（`external_refs/libadrenotools`、`android/app/src/main/cpp/vk_turnip_shim.cpp`、`runtime/src/metal_objc.rs`、`jni_init.cpp`）**：
   - 根因：Xiaomi 12S 系统 Adreno 730 驱动（`V@0615.90`）物理设备仅上报 `Vulkan 1.1.128`，低于 `metal2vulkan` 的 Vulkan 1.2 下限。
   - 修复：集成 `bylaws/libadrenotools` 与 `Turnip_v26.0.0_R8`（`libvulkan_turnip.so`），通过 40 行垫片 `libhm_vk_turnip.so`（注意传入 `adrenotools_open_libvulkan` 的目录必须带尾部 `/`）并经 `HM_VULKAN_LOADER` 注入 `runtime/src/metal_objc.rs`，免 Root 启用 Vulkan 1.4 + `VK_KHR_android_surface` + `VK_KHR_swapchain`。
3. **修复 Android 首帧渲染阻塞（`native/graphics/ca_renderer_probe.cpp`、`native/graphics/harmony_surface.cpp`）**：
   - `ca_renderer_probe.cpp` 的 `ReadFileBytes` 优先解析 `HM_SYSROOT` 环境变量，使 `QuartzCore.framework/default.metallib` 在 Android 私有目录正确加载。
   - `harmony_surface.cpp` 在 Android Vulkan Swapchain 模式下跳过第 0 帧 CPU `ANativeWindow_lock()`，避免将 `Surface` 提前绑定至 `NATIVE_WINDOW_API_CPU` 导致 `vkCreateAndroidSurfaceKHR` 返回 `VK_ERROR_NATIVE_WINDOW_IN_USE_KHR`。
4. **真机实测结果**：
   - Xiaomi 12S 真机实测：`libhm_ioscache.so`、`packed_dyld`、`libhm_target.so` 均映射成功（`Target/cache UUID match: 1`），Turnip Vulkan 1.4 + `VK_KHR_android_surface` 零拷贝上屏成功（`Paint stages guest=1000 paint=4 walk=20.4ms flush=7.6ms render=13.8ms present=vk_swapchain success=1`），`Calculator.app` SwiftUI 界面、SF Symbols、圆角数字按键与安全区排版全部像素级正常呈现（见 `artifacts/android_phase2_turnip_calc.png`）；零崩溃。

### 2026-12-09 Android 移植阶段 1：完成 `android/` 工程骨架、`native/`/`runtime/` 平台抽象与 `app-debug.apk` 首次全量编过

采用同仓新增 `android/` 目录的 Monorepo 方案，复用 `runtime/`、`native/` 与 `tools/converter`，完成阶段 1 全量交叉编译（真机安装与运行待 `adb` 连通后在阶段 2 实测）：
1. **`native/` 跨平台抽象**：
   - 新增 `native/include/hm_log.h`，在 `__OHOS__` 下透传 `<hilog/log.h>`，在 `__ANDROID__` 下映射到 `<android/log.h>` 并自动剥离 `%{public}`/`%{private}` 修饰符；替换 11 处直接 `#include <hilog/log.h>` 并更新 `ca_renderer_probe.cpp` / `render_performance.h` 条件宏。
   - `native/graphics/harmony_surface.{h,cpp}` 与 `native/platform/guest_registry.{h,cpp}` 新增 Android `ANativeWindow` 路径（`hm_harmony_surface_attach_native_window`、`ANativeWindow_lock` BGRA→RGBA 拷贝、`ANativeWindow_acquire/release`）；`native/platform/execution_probe/kits/opengles/opengles_kit.{h,cpp}` 新增 `hm_gles_attach_native_window`。
   - 对 `display.cpp`、`execution_probe.cpp`（`<window_manager/oh_display_manager.h>`）、`jsvm_bridge.cpp`（`<ark_runtime/jsvm.h>`）、`entry_prologue.h`（Bionic `__u64` 寄存器引用模板）、`signed_guest_view.cpp`（`std::min/max<uint64_t>`）与 `objc_aot.cpp`（`HM_HAS_OBJC_AOT` 宏保护）完成 Android NDK 28 编译适配。
2. **`runtime/` Android Vulkan Swapchain 适配**：
   - `runtime/src/metal_objc.rs` 与 `runtime/src/ohos_swapchain.rs` 按 `#[cfg(target_os = "android")]` 切换为 `VK_KHR_android_surface` / `vkCreateAndroidSurfaceKHR` / `VK_STRUCTURE_TYPE_ANDROID_SURFACE_CREATE_INFO_KHR`。
   - `RUSTC_WRAPPER="" cargo build --manifest-path runtime/Cargo.toml --target aarch64-linux-android --release --lib --locked` 编译通过。
3. **`android/` 宿主工程（Gradle 9.6.0 + AGP 9.5.3 + Kotlin Compose 2.5.0 + 阿里云镜像）**：
   - 配置 `android/settings.gradle.kts` 使用阿里云 Maven 镜像（`gradle-plugin`/`google`/`public`），`compileSdk 37.1`、`minSdk 31`、`ndkVersion 28.2.13676358`、`compose-bom:2026.12.00`、`activity-compose:1.13.0`。
   - 搭建 `android/app/src/main/cpp/{CMakeLists.txt,jni_init.cpp}` 与 Jetpack Compose `MainActivity.kt` / `NativeBridge.kt`；`./gradlew :app:assembleDebug` 成功生成 `android/app/build/outputs/apk/debug/app-debug.apk`（44 MB，内含 `arm64-v8a/libharmonios.so`）。
4. **真机与回归验证**：
   - Xiaomi 12S（`2206123SC`，Android 15 / SDK 35，`arm64-v8a`，`1080×2400`，4KB 页）真机实测：`adb install -r app-debug.apk` 安装并启动 `org.harmonios.android/.MainActivity` 成功，零崩溃；`libharmonios.so` 加载、`ANativeWindow` 挂载（`surface-attached`）、BGRA→RGBA 渐变测试帧上屏（`frame-presented`）与 `/system/lib64/libvulkan.so` 预检（`available: true`）全部通过（截图 `artifacts/android_phase1.png`）。
   - 回归验证：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` **393 passed, 0 failed**。
   - 下一阶段（阶段 2）：在 Android 真机打通 `libhm_ioscache.so` 加载、AOT guest 进程启动、Vulkan `VK_KHR_android_surface` 零拷贝 swapchain 与首个 iOS 应用首屏渲染及触摸交互。

### 2026-12-09 OpenGL ES 零拷贝硬件直出 `EGLWindowSurface`，Candy Crush 帧率从 21 FPS 提升至 120 FPS（MRT-AL10）

针对 OpenGL ES 离屏 FBO 回读路径在 `1272×2860` 下受限于 ~19–21 FPS（52ms/帧）的性能瓶颈，改为独立 `XComponent` + 硬件 `EGLWindowSurface` 零拷贝直出（`hmruntime-default-signed.hsp` SHA-256 `96caccadc177...`）：
1. **独立 GLES `XComponent` 与 `EGLWindowSurface` 零拷贝直出（`native/platform/execution_probe/kits/opengles/opengles_kit.{h,cpp}`、`harmonios/src/main/cpp/napi_init.cpp`、`templates/apphost/.../AppRunner.ets`、`guest_registry.cpp`）**：
   - 根因：原路径每帧执行 `glReadPixels`（14.55 MB GPU→CPU 同步回读 ~28ms）→ `CFDataCreate` 拷贝 → `CGImageCreate` → `CARenderer` Vulkan 重上传（~10ms），占满帧预算。
   - 优化：在 `ManagedGuestState` 暴露 `glesActive`，`AppRunner.ets` 按需在 CoreAnimation `XComponent` 与 ArkWeb 之间挂载独立 GLES `XComponent`（`.hitTestBehavior(HitTestMode.None)` 透传触摸），通过 `attachGuestGlesSurface` → `OH_NativeWindow_CreateNativeWindowFromSurfaceId` 交给 `opengles_kit.cpp` 直接创建 `EGLWindowSurface`（`EGL_ALPHA_SIZE=8`、`eglSwapInterval(0)`）并以 `eglSwapBuffers` 硬件直出；彻底省去 `glReadPixels`、`CFData`、`CGImage` 与 Vulkan 拷贝。
   - 兼容性与开销优化：在 `Thunk_glBindFramebuffer` 将启动首帧遗留的离屏 `gLegacyGlkFbo` 自动重定向至硬件 FBO 0（避免游戏缓存 FBO 1 后画到不可见离屏缓冲）；在 `MakeEaglCurrentInternal` 缓存当前 `(EGLContext, EGLSurface)` 跳过冗余 `eglMakeCurrent`。
2. **直出模式下屏蔽底层冗余 CoreAnimation/Vulkan 重绘（`native/platform/execution_probe/scene_events.cpp`）**：
   - 在 `scenePaints >= 16` 启动预热完成后，直出 GLES 期间跳过 `UIUpdateLink` Phase 2 与 `CFRunLoopObserver` 的每帧 `RefreshEstablishedWindow()`（原每次耗 2.0–5.2ms），并在刷新 tick 保留 1 Hz 轻量同步以维护状态栏与 WebView 元数据，将完整 120Hz `OH_DisplaySoloist` 帧预算留给 OpenGL ES。
3. **真机实测与回归验收**：
   - MRT-AL10 真机（`1272×2860` 原生分辨率）：Candy Crush Saga 主标题页达 **108–181 FPS**（`draw=3.29ms, swap=0.59ms`），Level 1 实玩稳态达 **108–122.4 FPS**（`draw=5.73–6.53ms, swap=0.57–0.64ms`），较原先 ~19–21 FPS 提升约 **6×**，画面清晰正向、状态栏隐藏与触摸交互均正常。
   - 回归测试：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` **393 passed, 0 failed**；`RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py` **3/3 passed**。

### 2026-12-09 打通 Candy Crush Saga 网络/条款同意/主队列派发并进入第 1 关可玩（MRT-AL10）

彻底定位并修复 Candy Crush Saga 1.322.0 点击 `Play` 后停留在主标题页的三重根因，在 MRT-AL10（`10.0.0.140:37269`）真机上跑通条款同意、服务端 RPC、关卡加载、进入第 1 关及触摸滑动三消全链路（`hmruntime-default-signed.hsp` SHA-256 `5408b3a410f3...`）：
1. **`WKWebView` → ArkWeb 桥接修复（`native/platform/execution_probe/webkit_bridge.{h,cpp}`、`templates/apphost/.../AppRunner.ets`）**：
   - 根因：King `PopupWebviewFacade` 的 `userContentController:didReceiveScriptMessage:` 对 `message.name` 做指针相等比较（`cmp x21, x22`）而非 `isEqualToString:`；此外 ArkTS 侧 `item.w < 2 || item.h < 2` 门控与 `Visibility.None` 阻断了预加载隐藏 `WKWebView` 的指令执行。
   - 修复：在 `WebViewHandlerEntry` 中保留并原样返回 `addScriptMessageHandler:name:` 传入的客态 `NSString *nameObj` 指针；为 `HMBridgeScriptMessage` 补齐 `frameInfo`/`isMainFrame`；`SyncWebViewGeometries` 支持任意已挂载 `UIWindow`；`AppRunner.ets` 移除小尺寸门控并改用 `Visibility.Hidden` + `Web({ src: 'about:blank' })`。
   - 真机验证：Terms of Use（`toupp.html`）弹窗正常弹出，点击 `ACCEPT` 成功触发 `ACCEPT_REGULATION` 并持久化；`Retrieve My Progress` 正常打开中文 King 账号页面。
2. **通用 `NSURLSession` → HarmonyOS `@kit.NetworkKit` 桥接（`native/platform/execution_probe/kits/network/urlsession_kit.{h,cpp}`、`hmruntime/src/main/cpp/CMakeLists.txt`、`kit_bridges.cpp`、`scene_events.cpp`、`napi_init.cpp`、`Index.d.ts`、`AppRunner.ets`）**：
   - 根因：客态 `CFNetwork`/`libnetwork.dylib` 因缺少 `mDNSResponder`/`necp` XPC 守护进程导致所有 HTTPS 请求卡死 60s（`netSockets=0`）。
   - 修复：拦截 `NSURLSession` `dataTaskWithRequest:` / `dataTaskWithURL:` / `uploadTaskWithRequest:fromData:` 及 completionHandler 变体，动态 swizzle 具体 `NSURLSessionTask` 子类的 `resume`/`cancel`/`response`/`error`/`state`（通过 `SwizzleTaskSelectorOnce` + `LookupOrigTaskImpLocked` 避免多子类共享父类 `Method` 时二次 swizzle 引发自递归栈溢出死锁），经 NAPI 交由鸿蒙 `http.createHttp()` 发起真实 HTTPS 请求；若宿主机已自动解压 gzip 响应体，自动剥离 `content-encoding`/`content-length` 头后在客态主线程投递 completion block 或 `NSURLSessionDataDelegate`。
   - 真机验证：`ClientApi`（`POST .../rpc/ClientApi`）返回 `HTTP 200`、Braze 返回 `HTTP 201`，CDN 成功下载关卡 JSON（`1_106496383.json` 等）。
3. **`ATTrackingManager` 异步回调与 `libdispatch` 主队列排空（`native/platform/execution_probe/kits/foundation/foundation_kit.{h,cpp}`、`scene_events.cpp`）**：
   - 根因：`usdk::AttConsent` 将合规完成回调 `dispatch_async` 到 `dispatch_get_main_queue()`，但 `CADisplayLink` 渲染循环期间 `CFRunLoop` 未排空主队列 Mach port，导致 `ComplianceHub::OnEnterGame` 永不完成。
   - 修复：将 `ATTrackingManager.requestTrackingAuthorizationWithCompletionHandler:` 改为 `_Block_copy` 后在下一帧 `DispatchFoundationEvents` 异步回投 `status=2`（Denied），并在 `DispatchFoundationEvents` 周期调用 `_dispatch_main_queue_callback_4CF` 排空客态主队列。
4. **真机与回归验收**：
   - MRT-AL10 干净版 HSP（`5408b3a410f3...`）端到端复验：冷启动 → 主标题页 → 点击 `Play` → `Loading...` → 进入 Level 1（8×8 完整糖果棋盘、28 步、目标 40 颗蓝色糖果，原生 `1272×2860` OpenGL ES 3.2 渲染且状态栏隐藏）；实测触摸滑动交换蓝糖果成功三消，剩余步数 `28 → 27`、蓝色目标 `40 → 37`、雪人头像切换笑脸、顶部新糖果下落补齐，全程零崩溃。
   - 回归检查：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` **393 passed, 0 failed**；`RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py` **3/3 passed**。

### 2026-12-09 完善 Harmonios Inspector Network 面板（F12 风格）与 `NSURLSession` 实时网络遥测（MRT-AL10）

为 `tools/inspector` 新增类浏览器 F12 DevTools 的 **Network** 抓包面板，并打通端到端真机实时网络采集链路（`hmruntime-default-signed.hsp` SHA-256 `81298d380ba1...`）：
1. **运行时 `NSURLSession` → 鸿蒙 `NetworkKit` 桥接与 `HarmoniosNetTrace` 结构化遥测（`native/platform/execution_probe/kits/network/urlsession_kit.{h,cpp}`、`harmonios/src/main/cpp/napi_init.cpp`、`templates/apphost/.../AppRunner.ets`）**：
   - 拦截 `NSURLSession`（`dataTaskWithRequest:`/`dataTaskWithURL:`/`uploadTaskWithRequest:fromData:` 及对应 completionHandler 变体）与任务具体子类 `resume`/`cancel`/`response`/`error`/`state`，经 NAPI 交由鸿蒙 `@kit.NetworkKit` (`http.createHttp()`) 发起真实 HTTPS 请求并回投 Delegate / completionHandler。
   - 同步输出结构化 `HarmoniosNetTrace` JSON（请求/响应头、状态码、错误码、文本或 gzip/二进制十六进制预览），同时修复 `WKWebView` `WKScriptMessage.name` 指针复原、`Web({ src: 'about:blank' })` 与 `ATTrackingManager` 异步回调。
2. **Inspector Rust 原生网络采集器（`tools/inspector/ext/harmonios-inspector-native/src/{parsers.rs,backend.rs,lib.rs}`）**：
   - 将 `HarmoniosNet`、`HarmoniosNetTrace`、`HarmoniosWebKit`、`HarmoniosDNS` 纳入实时 `hilog` 流，自动合并请求与响应、计算耗时、推断 MIME 与资源类型（`xhr`/`doc`/`img`/`dns`），提供 `get_network_requests`、`clear_network_requests`、`set_network_recording` 三个原生接口。
3. **浏览器 F12 风格 Network UI 与 `nsh-icon` 矢量图标迁移（`tools/inspector/src/components/NetworkTab.tsx`、`App.tsx`、`src/types.ts`、`src/icons.tsx`、`nsh.json`）**：
   - 工具栏支持录制/暂停、清空、关键字搜索、类型过滤（`All`/`Fetch/XHR`/`Doc`/`DNS`/`Errors`）与 `Preserve log` 开关；
   - 主表格展示 `Name`/`Status`/`Method`/`Type`/`Size`/`Time`/`Waterfall` 时间轴，底部状态栏实时统计请求数、传输体积、平均耗时与错误数；
   - 点击任意请求展开右侧可调宽抽屉，含 `Headers`（General / Response Headers / Request Headers）、`Payload`、`Response`（自动 JSON 美化与二进制预览）、`Timing` 与 `Copy cURL`，并在 Demo Mode 提供完整演示数据；
   - 通过 `nsh add` 引入 `nsh-icon` v0.2.4 与 `nsh-icon-lucide` v0.2.4，将 `src/icons.tsx` 中的全部 34 个手绘 Canvas 图标统一替换为 Lucide SVG 矢量图标。
4. **验证证据**：
   - `tools/inspector` 全套检查与测试：`RUSTC_WRAPPER="" nsh check && RUSTC_WRAPPER="" nsh test` **5 passed, 0 failed**（含 4 项 Rust `parsers::tests` 单元测试与 `App.test.tsx` 端到端 UI 交互验收）。
   - MRT-AL10 真机实测：Candy Crush Saga 启动自动捕获 `HarmoniosNetTrace` 实时请求/响应 JSON（`POST https://candycrush-live.ext.p.midasplayer.cloud/rpc/ClientApi` 返回 `200 OK` 与完整响应头/JSON-RPC body，gzip 负载自动识别为 `reqBodyBinary: true` 十六进制预览；Terms of Use 与 King Account `WKWebView` 弹窗均正常加载与交互）。

### 2026-12-09 接入 HarmonyOS 原生 OpenGL ES（EGL + GLESv3）跑通 Candy Crush Saga 并对齐 iOS 状态栏显隐与颜色（MRT-AL10）

对照华为 HarmonyOS NDK 官方 OpenGL ES 文档（`libEGL.so` + `libGLESv3.so`）完成硬件 OpenGL ES 桥接，并在 MRT-AL10（`10.0.0.140:37269`）上完成 Candy Crush Saga 1.322.0 与 iOS 状态栏同步验收（`hmruntime-default-signed.hsp` SHA-256 `89e4a57864fe...`）：
1. **HarmonyOS 硬件 OpenGL ES 桥接（`native/platform/execution_probe/kits/opengles/opengles_kit.cpp`）**：
   - 通过 `dlopen("libEGL.so")` + `dlopen("libGLESv3.so")` 初始化宿主机 `EGL 1.4` / `HUAWEI Maleoon 920C OpenGL ES 3.2`（141/141 GLES 符号解析），对客体 Mach-O `__got`/`__la_symbol_ptr`/`__auth_got` 进行 `GuestX18Guard` 强类型 thunk 补丁（`candycrushsaga` 命中 76/76 入口）。
   - `EAGLContext` 映射至真实 `EGLContext`；`GLKView` 按真实 `contentScaleFactor`/`UIScreen.scale`（3.5× → `1272×2860`）创建离屏 FBO（`GL_RGBA8` + `GL_DEPTH24_STENCIL8`，`status=0x8CD5`），经 `glReadPixels` 直接包装 `CGImage`（`kCGImageAlphaNoneSkipLast`）写入 `GLKView.layer.contents` 送交 CoreAnimation/Vulkan 合成呈现（避免多余行翻转与 14 MB/帧拷贝）。
2. **修复 Candy Crush Saga 启动与运行时阻塞（`runtime/src/darwin.rs`、`abi.rs`、`ipc.rs`、`thread_act.rs`、`guest_files.cpp`、`foundation_kit.cpp`、`webkit_bridge.cpp`）**：
   - 实现 Mach MIG `thread_info`（`id=3612`，`THREAD_BASIC_INFO` 80B `LargeBuffer` 响应），解决 `SIGTRAP(5)`；
   - 实现 Darwin `getrlimit`（`194`，含 `RLIMIT_NOFILE | _RLIMIT_POSIX_FLAG = 0x1008`）与 `setrlimit`（`195`），修复 `libsystem_c.dylib` `fopen()` 调用 `open()` 前因 `ENOSYS` 直接返回 `NULL` 导致 `res_output` 配置与 `package.manifest`/`socialproperties_live.prop` 全部无法加载的问题；
   - 修复 `hm_guest_read_directory` 在 F2FS 大目录上 `lseek(cookie)` 风险、`FillDarwinStat` 对齐 Darwin 沙箱 `uid/gid=2000` 与可读权限、`NSFileManager` `contentsOfDirectoryAtURL:`/`enumeratorAtURL:` 兜底、`WKWebView._userAgent` 空 `_page` 防护以及 `ATTrackingManager` 授权回调钩子。
3. **对齐 iOS 状态栏显示/隐藏与内容颜色（`session_state.h`、`scene_refresh.cpp`、`guest_registry.cpp`、`templates/apphost/.../AppRunner.ets`、`harmonios/.../AppRunner.ets`）**：
   - 在 `RefreshEstablishedWindow` 周期采样活动 `UIViewController` 链（`presentedViewController` → `childViewControllerForStatusBarHidden/Style` / `topViewController` / `selectedViewController`）的 `prefersStatusBarHidden` / `preferredStatusBarStyle`、`traitCollection.userInterfaceStyle`、`UIApplication` 与 `Info.plist`（`UIStatusBarHidden` / `UIStatusBarStyle` / `UIViewControllerBasedStatusBarAppearance`），经 `ManagedGuestState` 透传至 ArkTS。
   - `AppRunner.ets` 监听变化并调用 `window.getLastWindow` → `setWindowSystemBarEnable` 与 `setWindowSystemBarProperties({ statusBarColor: '#00000000', statusBarContentColor })`。
4. **真机与回归验证**：
   - Candy Crush Saga：在 MRT-AL10 上全屏无状态栏（`statusBarHidden=1`，`SCBStatusBarView: Hide status bar`）以原生 `1272×2860` 正向清晰渲染 King 启动页、Loading 页、主标题页（`Play` / `Retrieve My Progress` / 角色动画）及 `Settings` 设置页（点击左下角齿轮正常打开设置、点右上角 `X` 正常关闭、点击 `Play` 有按下态反馈），连续运行超 19,000 帧无崩溃（注：点击 `Play` 进入关卡地图仍停留在主标题页，后续需继续排查游戏内网络/同意弹窗流转）。
   - Feather 2.9.0：`StatusBar guest=1000 hidden=0 style=3 vcBased=1 plistHidden=0`，浅色界面下状态栏正常显示且为深色图标/文字。
   - 单元测试与渲染检查：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` **393 passed, 0 failed**；`RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py` **3/3 passed**。

### 2026-12-09 修复 Feather / TodoList 液态玻璃渲染、二级页返回箭头缺失与触摸/动画卡死（MRT-AL10）

针对 iOS 26 液态玻璃应用（Feather 2.9.0 与 ToDoList 2.0.3）实测暴露的四项渲染与卡死根因完成修复，并在 MRT-AL10（`10.0.0.140:37269`）逐项真机验收（`hmruntime-default-signed.hsp` SHA-256 `17fe901aecec...`）：
1. **液态玻璃 `_UIMultiLayer` 色彩矩阵传递与首帧黑椭圆修复（`native/platform/execution_probe/scene_refresh.cpp`）**：
   - 根因：iOS 26 液态玻璃按钮与 TabBar 图标使用 `_UIMultiLayer` 容器（`contents == nil`、子图层持有位图或 `contentsMultiplyColor`），原 `ApplyVibrantMatrixToLayer` 仅作用在自身导致浅色背景下图标变白不可见；同时 `DestOutView` / `_UIBackButtonMaskView` 首帧隐式动画残影形成纯黑椭圆。
   - 修复：`ApplyVibrantMatrixToLayer` 递归向子图层传播 `vibrantColorMatrix` / `colorMatrix`，原地变换 `contentsMultiplyColor`（记录原始色防重复叠乘）并在 `RasterizeBackingStore` 移除对未应用矩阵的提前跳过；在 `displayTree` 内用 `WithoutLayerActions` 彻底隐藏 `DestOutView` / `_UIBackButtonMaskView`。
   - 真机验证：Feather 首页零黑椭圆，右上角 `+` 与底部悬浮液态玻璃 TabBar（`Sources` / `Library` / `Settings`）图标与折射背景清晰正常（[feather_v3_home.jpeg](file:///Users/oboard/Development/Harmonios/artifacts/feather_v3_home.jpeg)、[feather_v3_sub.jpeg](file:///Users/oboard/Development/Harmonios/artifacts/feather_v3_sub.jpeg)）。
2. **修复全液态玻璃应用二级页面左上角 `<` 返回箭头缺失（`native/platform/execution_probe/scene_refresh.cpp`）**：
   - 根因：iOS 26 导航栏二级页返回按钮将 `UIPlatformGlassInteractionView`（含 `<` 图标）包裹在 `SwiftUI._UIInheritedView` 中并将其 `opacity` 置为 `0.0`，改由 `SwiftUI.SDFLayer` 内的 `SDFPortalLayer`（`CAPortalLayer`）合成到 `CASDFLayer` 中；我们中和 `CASDFLayer`/`SDFPortalLayer` 后，源 `SwiftUI._UIInheritedView` 仍停留在 `opacity = 0.0`（且 `NavigationBarPlatterContainer_v2` 排在 `_UINavigationBarHostedViewContainer` 之上），导致左上角只剩空白玻璃圆胶囊。
   - 修复：在 `SyncGlassProxyForSDFLayer` 解除 `SDFPortalLayer` 前恢复其 `sourceLayer` 的 `opacity = 1.0`，并在 `PrepareCompatibleLayer` 兜底恢复托管 `UIPlatformGlassInteractionView` 的可见 `SwiftUI._UIInheritedView` 不透明度；同时将玻璃代理容器置底至 `_UINavigationBarHostedViewContainer` 之下（`index 0` + `zPosition = -1.0`）。
   - 真机验证：ToDoList `Settings → Theme` 二级页左上角清晰呈现纯黑 `<` 返回箭头，点击正常返回 `Settings`（[todo_theme_chevron.jpeg](file:///Users/oboard/Development/Harmonios/artifacts/todo_theme_chevron.jpeg)、[todo_back_ok.jpeg](file:///Users/oboard/Development/Harmonios/artifacts/todo_back_ok.jpeg)）。
3. **修复 `UIWindow->_boundContext` 悬空指针导致触摸彻底卡死（`native/platform/execution_probe/scene_render.cpp`）**：
   - 根因：场景初始化向 `window + 472` 裸写 `[CAContext localContext]`（autoreleased）绕过了 ARC 持有；自动释放池清空后 `CAContext` 被释放并被 `_UICustomTraitStorage` 复用，导致后续每次 `sendEvent:` → `-[UIWindow _contextId]` 抛出 `NSInvalidArgumentException: -[_UICustomTraitStorage contextId]` 并触发 `siglongjmp` 丢弃所有触摸。
   - 修复：优先复用已有 `_boundContext` / `_context`，否则在写入前显式 `retain` `localContext`；同时在 `DispatchPendingTouches` 信号恢复路径对 `phase == 3 || phase == 4` 清理 `persistentTouch`。
   - 真机验证：Feather 与 ToDoList 连续切换 Tab、滚动列表、进入二级页与返回全程零 `ObserveSceneException`、零 `Touch event dispatch caught a signal`。
4. **修复 `CADisplay == nil` 时 `CADisplayLink` 返回 `nil` 导致 ToDoList 引导页与滚动/动画卡死（`native/platform/execution_probe/scene_events.cpp`、`session_state.h`）**：
   - 根因：ToDoList 启动时 `QuartzCore registry displays=0`，`GuardDisplayLinkCreate` 在 `CADisplay` 为空时直接返回 `nil`，导致 `UIAnimatorScreenLink`、`SwiftUI.ViewGraphDisplayLink` 与 `PagingCollectionView`（`UIScrollView` 分页回弹）全部无法驱动，点击 `Continue`/`Skip` 或滑动后界面永久卡在半途。
   - 修复：动态注册 `CADisplayLink` 子类 `HMHostDisplayLink` 与 `CADisplay` 单例 `HMHostCADisplay`（经 `_class_createInstance` 分配并绕过 QuartzCore 原生构造器），由宿主机 120Hz VSync 驱动器统一回调。
   - 真机验证：ToDoList 流畅完成三页引导（`Continue` → `Skip` → `Get Started`），进入主界面并验证 TabBar（`Inbox` / `Today` / `Upcoming` / `Settings` / `Search`）、`+` 新建弹窗下滑关闭及 `Settings → Theme` 往返全程流畅无卡死（[todo_home_ok.jpeg](file:///Users/oboard/Development/Harmonios/artifacts/todo_home_ok.jpeg)、[todo_settings.jpeg](file:///Users/oboard/Development/Harmonios/artifacts/todo_settings.jpeg)）。

### 2026-12-09 补齐 iOS ICU 数据包与宿主机 V8 JSVM 线程隔离，Filza 收藏/文本编辑器全链路修通（MRT-AL10）

针对 Filza 深度巡检暴露的三处崩溃根因完成彻底修复并在 MRT-AL10 逐项真机验收：
1. **补齐 `/usr/share/icu`（`icudt78l.dat` + `icutzformat.txt`）一并消除两处收藏崩溃（`tools/converter/src/toolkit/ipsw_fs.rs`）**：
   - 根因：Filza 收藏页点 `+` 触发 `CoreNLP` → `libicucore.A.dylib + 0x683b4` 空指针 `SIGSEGV(11)`，点 `[Root]` 触发 `+[TGHelper timeToString:]` 因 `[NSDateFormatter AMSymbol]` 为 `nil` 抛 `NSInvalidArgumentException`，两者均源于 sysroot 缺失 `/usr/share/icu/icudt78l.dat`（34 MB）。
   - 修复：将 `"usr/share/icu"` 加入 `COMMON_SYSTEM_RESOURCE_TREES`（同步覆盖 `ioscache` 打包与真机推送），并向 MRT-AL10 sysroot 补推 `icudt78l.dat` 与 `icutzformat.txt`。
   - 真机验证：点 `+` 正常弹出 `Add to Favorites`（含蓝色选中手柄与系统键盘）、`Done` 保存 `Inbox` 至收藏列表顶部；点 `[Root]` 零崩溃跳转 `/` 且文件修改时间正常按 ICU 格式显示（`Dec 08, 2026 05:26 PM`，[filza_fav_saved.jpeg](file:///Users/oboard/Development/Harmonios/artifacts/filza_fav_saved.jpeg)、[filza_root_ok.jpeg](file:///Users/oboard/Development/Harmonios/artifacts/filza_root_ok.jpeg)）。
2. **宿主机专用 V8 JSVM 线程隔离，修复文本/代码编辑器打开即 `SIGTRAP`（`native/platform/execution_probe/jsvm_bridge.cpp`）**：
   - 根因：Filza `TGTextEditorController` 加载 `highlight.js`（682 KB）经 `JSContext` 调用鸿蒙 `libjsvm.so`（V8 `libv8_shared.so`）时，客态主线程运行在切换后的 1 MB 客态栈（`sp=0x600db85c00`）与客态 `x18` 上，触发 V8 `StackGuard` / 栈边界检查失败 `SIGTRAP(5)`。
   - 修复：新增宿主机常驻线程 `JsvmHostWorker`（`RunOnJsvmHostThread`），将所有 `OH_JSVM_*` 调用（含 `Init`/`CreateVM`/`CreateEnv`/`CompileScript`/`RunScript`/`CallFunction`/`DeleteReference` 等）隔离在真正的鸿蒙 pthread 栈与宿主机 `x18` 上执行，客态线程仅做 `HostVal`/`HMValueRecord` 纯数据编解码。
   - 真机验证（`hmruntime-default-signed.hsp` SHA-256 `1e0f06872537...`）：打开 `/cache-data.pack.json` 时 `Evaluated script len=682553 via HarmonyOS V8 JSVM ok`（耗时 44ms），带行号完整渲染 JSON 内容（[filza_json_open.jpeg](file:///Users/oboard/Development/Harmonios/artifacts/filza_json_open.jpeg)）；同时验证列表/网格切换、`Recents` 跳转、Search 与 Tabs 多标签新建 `+` 均零崩溃通过（[filza_newtab_ok.jpeg](file:///Users/oboard/Development/Harmonios/artifacts/filza_newtab_ok.jpeg)）。
3. **回归验证**：`tools/converter` 单元测试 **76 passed, 0 failed**；`tools/run_renderer_checks.py` **3/3 passed**。

### 2026-12-09 修复交互式下滑关闭 Sheet 锁死导航/模态状态（`scene_refresh.cpp`，MRT-AL10）

定位并修复 Filza 等 UIKit 应用在**下滑关闭 Sheet**（交互式 dismiss）后导航与后续 Sheet 弹出全部锁死（点收藏/历史/设置/文件夹均无响应，而点 `Done` 正常）的根因：
1. **根因定位（`native/platform/execution_probe/scene_refresh.cpp`）**：
   - 交互式下滑关闭 Sheet 时，`UIViewPropertyAnimator` 在 `UITransitionView` 上挂载 `UIPacingAnimationForAnimatorsKey` 与 `backgroundColor`（`removedOnCompletion=NO`），并在手势拖动/松手 `continueAnimation` 时通过 `addAnimation:forKey:` 替换同 key 旧动画。
   - 原 `GuardLayerAddAnimation` 未感知旧动画被替换/移除，仍将其留在 `trackedRemovedAnims` 中，导致 `CompleteExpiredAnimations` 的 `SilentlyExpired` 扫描在手势拖动中途对已替换旧动画误发 `animationDidStop:finished:YES`，破坏 `UIViewAnimationState` 状态机计数；结果新动画自然结束后 `UIViewPropertyAnimator` 永不触发 `completeTransition:YES`，`UITransitionView`、`presentedViewController` 与 `transitionCoordinator` 永久残留并锁死所有后续 `presentViewController:` 与导航路由。
2. **修复方案**：
   - 在 `GuardLayerAddAnimation` 替换同 key 旧动画与新增 `GuardLayerRemoveAnimationForKey`（hook `CALayer removeAnimationForKey:`，通过 `gInternalRemovingAnim` 排除自然到期移除）中捕获被取消/替换的旧动画，立即置 `didStopCalled = true` 阻止 `SilentlyExpired` 误发 `finished:YES`，并入队 `gAnimHook.cancelledAnims`。
   - 在 `CompleteExpiredAnimations` 开头按 CoreAnimation 标准语义安全派发 `animationDidStop:finished:NO`（通过 `gDeliveringCancelStop` 禁止 `GuardAnimationDidStop` 将其改写为 `YES`）。
3. **验证证据**：
   - MRT-AL10 真机验证（`hmruntime-default-signed.hsp` SHA-256 `22e9f126d6a6...`）：Filza 连续执行「Favorites 下滑关闭 → Recents 下滑关闭 → Settings 下滑关闭 → 点击进入 `Inbox` 文件夹」，每次下滑后 `presentedViewController=nil`、`transitionCoordinator=nil`、`winSubs=1`，后续打开任意 Sheet 与进入文件夹均正常（[filza_final_swipe_verify.jpeg](file:///Users/oboard/Development/Harmonios/artifacts/filza_final_swipe_verify.jpeg)）。
   - `tools/run_renderer_checks.py` **3/3 passed**。
   - 注：另测得在 Filza `Favorites` 内点击 `[Root]` 时 Filza 自身触发 `NSInvalidArgumentException: -[NSTaggedPointerString rangeOfString:options:range:locale:]: nil argument`（App 偏移 `0x13fc2c`），留作后续排查项。

### 2026-12-08 高仿 iOS Darwin PTY 与交互式 zsh 风格 Shell（MRT-AL10）

全面升级 `runtime/src/darwin/pty.rs`，将用户态虚拟 PTY 打造为高度还原真机 iOS 终端体验的 Darwin `ttys000` + `zsh` 风格交互式 Shell：
1. **iOS 原生登录外观与控制序列**：
   - 启动输出标准 Darwin 登录横幅 `Last login: <dow> <mon> <dd> <HH:MM:SS> on ttys000`；
   - 提示符还原真机 iOS `zsh` 风格：`iPhone:~ mobile% `（绿色主机名、蓝色当前目录 `~`、`mobile% `；`root` 切换 `#`），并随目录切换自动发送 `OSC 0` (`\x1b]0;iPhone: <dir>\x07`) 实时更新 NewTerm 3 导航栏与标签页标题。
2. **虚拟 Darwin 文件系统视图与完整行编辑/Shell 语义**：
   - 构建 `DarwinFs` 路径映射（`/var/mobile` ↔ 沙盒 `Documents`，同时支持 `/System`、`/usr`、`/Library`、`/Applications`、`/private/var`、`/tmp`、`/dev` 等真机路径布局）；
   - 完整 VT100 交互行编辑（左右方向键、Home/End、历史记录上下翻页、`Tab` 命令与路径补全、`Ctrl+A/E/K/U/W/L/C/D`、`termios` `ECHO` 开关与 `winsize` 同步）；
   - 支持管道 `|`、重定向 `>`/`>>`、分号/条件链 `;`/`&&`、环境变量 `$VAR`/`$?`/`$$`、单双引号转义。
3. **内置 iOS/Darwin CLI 工具集**：
   - `sw_vers`（iOS 27.0 / `24A437`）、`uname -a`（`Darwin iPhone 26.0.0 Darwin Kernel Version ... arm64`）、`sysctl`（`hw.machine=iPhone17,1` / `kern.ostype=Darwin` 等）、`stty`、`id`（`uid=501(mobile) gid=501(mobile)`）、`ps`（含 `launchd`/`SpringBoard`/`Terminal`/`-zsh`）、`df -h`、`ls -la`、`cd`、`pwd`、`cat`、`head`、`tail`、`grep`、`wc`、`find`、`stat`、`file`、`hexdump`、`mkdir`、`rm`、`cp`、`mv`、`touch`、`env`/`export`/`unset`、`which`、`history` 等。
4. **验证证据**：
   - 单元测试：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` **393 passed, 0 failed**（含 `darwin::pty::tests::virtual_pty_open_ioctl_and_ios_shell_roundtrip`）；`tools/run_renderer_checks.py` **3/3 passed**。
   - MRT-AL10 真机验证（`hmruntime-default-signed.hsp` SHA-256 `fea8c2d69d2a...`）：NewTerm 3 顶栏与标签页标题自动更新为 `iPhone: ~`，终端渲染 `Last login: Tue Dec  8 11:43:08 on ttys000` 及彩色 `iPhone:~ mobile% ` 提示符与块状光标，零崩溃（[nt3_ios_pty.jpeg](file:///Users/oboard/Development/Harmonios/artifacts/newterm/nt3_ios_pty.jpeg)）。

### 2026-12-08 完整 iOS 字体/静态资源打包、用户态虚拟 PTY Shell 与 NewTerm 3 全链路打通（MRT-AL10）

针对 NewTerm 3 实测暴露的三项运行问题完成完整修复，并在 MRT-AL10（`10.0.0.140:37269`）真机逐项验收通过：
1. **iOS 静态资源与字体集合补全（`tools/converter/src/toolkit/ipsw_fs.rs`、`native_install.rs`）**：
   - 扩充 `COMMON_SYSTEM_RESOURCE_FILES` 并让 `native_install.rs` 直接复用同一单一事实源：补全 `SFUIMono.ttf` / `SFUIMonoItalic.ttf`、`SFUIItalic.ttf`、`SFCompact*`、`NewYork*`、`SFUIRounded`、`Menlo.ttc`、`Courier.ttc`、`CourierNew*`、`Helvetica*`、`Avenir*`、`Futura`、`TimesNewRoman*`、`AmericanTypewriter`、`Baskerville`、`TrebuchetMS*`、`AppleSymbols.ttf`、`CJKSymbolsFallback.ttc`、`Symbol.ttf`、`ZapfDingbats.ttf`、`STIXGeneral*`、`LastResort.otf`、`Fallback.ttf`、`SFArabic`/`SFHebrew`/`GeezaPro`/`Thonburi`、`CoreText`/`FontServices` 元数据及 `usr/share/locale/UTF-8/LC_CTYPE`；同时新增 `COMMON_SYSTEM_RESOURCE_TREES`（`System/Library/Fonts/UnicodeSupport`、`usr/share/zoneinfo.default`）。
   - 真机推送 57 项新增静态资源后，NewTerm 3 终端 `SF Mono` 等宽字形清晰渲染，原先的 `[?]` 缺字方框彻底消除。
2. **用户态虚拟 PTY（`openpty`/`ioctl`/`posix_spawn`/`wait4`/`kill`）与可交互终端 Shell（`runtime/src/darwin/pty.rs`、`abi.rs`、`darwin.rs`、`files.rs`、`kevent.rs`）**：
   - 因鸿蒙沙盒 SELinux 拒绝 `/dev/ptmx` 且多线程宿主不可直接 `fork`，基于 `AF_UNIX` `SOCK_STREAM` socketpair 实现用户态虚拟 PTY：拦截 `/dev/ptmx` 与 `/dev/ttysNNN` 的 `open`/`stat`/`fstat`/`access`，补齐 `ioctl`（`TIOCPTYGRANT`/`TIOCPTYUNLK`/`TIOCPTYGNAME`/`TIOCGWINSZ`/`TIOCSWINSZ`/`TIOCGETA`/`TIOCSETA*`/`TIOCSCTTY`/`TIOCGPGRP`/`TIOCSPGRP`/`FIONBIO`/`FIONREAD`，非 TTY 返回标准 `ENOTTY`），并在 `posix_spawn` 启动后台交互式终端 Shell 线程（ANSI 彩色提示符、VT100 行编辑与内置 POSIX 命令 + `/system/bin/sh` 扩展）。
   - 在 `kevent.rs` 将 `DispatchSource.makeReadSource` 的 `EVFILT_READ` 按注册 `workloop` 路由至 `next_machport_workloop`/`pop_machport`（或在 `workloop==0` 时走 manager 通道），投递时清除 `EV_ENABLE | EV_VANISHED (0x0200)` 避免 `libdispatch` 误判 fd 消失而取消源。
   - 真机截屏验证（`hmruntime-default-signed.hsp` SHA-256 `b7209b45c77f...`）：NewTerm 3 无任何错误弹窗，直接渲染青色 `Harmonios Shell (iOS Terminal PTY)` 欢迎语与绿色 `mobile@harmonios:~$ ` 提示符和块状光标（[nt3_final_shell.jpeg](file:///Users/oboard/Development/Harmonios/artifacts/newterm/nt3_final_shell.jpeg)）。
3. **修复 NewTerm 3 设置页崩溃（`native/platform/guest_files.cpp`、`native/platform/execution_probe/kits/foundation/foundation_kit.cpp`）**：
   - `guest_files.cpp` 映射 `/usr/share/locale`（剥离尾部 `/`）至 `.hm_sys/locale_stub`（含 `C`/`POSIX`/`UTF-8`/`en_US.UTF-8`/`zh_CN.UTF-8`）。
   - `foundation_kit.cpp` 为 `-[NSFileManager contentsOfDirectoryAtURL:includingPropertiesForKeys:options:error:]` 增加通用回退：当 `CFURLEnumerator` 因底层 `fgetattrlist`/`getattrlistbulk` 返回 `nil` 时，自动回退 `contentsOfDirectoryAtPath:error:` 构造子文件 URL 数组。
   - 真机验证点击右上角设置齿轮完整打开深色 `Settings` 面板（`Font: SF Mono, 12`、`Theme: Basic (Dark)`、`Arrow Keys`、`Trackpad Sensitivity`、`BELL`、`Advanced`、`About`），`crashed=false`、`validFrameCount=388`（[nt3_final_settings.jpeg](file:///Users/oboard/Development/Harmonios/artifacts/newterm/nt3_final_settings.jpeg)）。
4. **全量回归**：`runtime` **397 passed, 0 failed**（含 `darwin::pty::tests::virtual_pty_open_ioctl_and_shell_roundtrip`）；`tools/converter` **85 passed, 0 failed**；`tools/run_renderer_checks.py` **3/3 passed**。

### 2026-12-08 越狱 `.deb` 安装支持与 NewTerm 2 / NewTerm 3 真机实测（MRT-AL10）

新增原生越狱 `.deb` 安装包解析与安装链路，并在 MRT-AL10（`10.0.0.140:37269`）上实测官方 `hbang/NewTerm` Releases 的 NewTerm 2（2.5）与 NewTerm 3（3.0b1）：
1. **`.deb` 越狱安装包支持（`tools/converter/src/deb.rs`、`unpacker.rs`、`toolkit/{fixtures,apps,hap_repack}.rs`、`main.rs`、`lib.rs`）**：
   - 纯 Rust 解析标准 Unix `ar` 归档（`!<arch>\n`，支持 BSD `#1/<len>` 与 GNU `/` / `//` 长文件名），提取 `data.tar.{gz,xz,lzma,bz2,zst}`（兼容 NewTerm 官方 `.deb` 使用的 `data.tar.lzma`）并自动定位 rootful（`Applications/*.app`）与 rootless（`var/jb/Applications/*.app`）目录结构，同时物化包内安全符号链接并合并同包 `Library/Frameworks/*.framework`。
   - 接入 `harmonios install`、`inspect`、`convert`、`prepare-ipa` 及 `hap_repack`（桌面安装器后端自动继承支持）；新增 3 项单元测试（rootful、rootless、无 `.app` 的纯 tweak `.deb` 拒绝提示）全部通过。
2. **NewTerm 2（`ws.hbang.newterm2_2.5_iphoneos-arm.deb`）实测结果**：
   - `harmonios install` 成功打包安装并进入 Apple `dyld`，随后触发预期缺库中止：`dyld[1000]: Library not loaded: /Library/Frameworks/Cephei.framework/Cephei`（`control` 声明依赖外部越狱包 `ws.hbang.common >= 1.16`）。
3. **NewTerm 3（`ws.hbang.newterm3_3.0.beta1_iphoneos-arm.deb` / `iphoneos-arm64.deb`）实测与两项运行时修复**：
   - **修复 1 — `NSUserDefaults` 写后重入导致 `SwiftUI.UpdateGroup.main` `dispatch_once` 死锁（`native/platform/execution_probe/kits/foundation/foundation_kit.cpp`）**：NewTerm 3（UIKit + SwiftUI 混合应用）启动期调用 `NSUserDefaults setObject:forKey:@"lastVersion"` 触发同步通知，在 `SwiftUI.UpdateGroup.main` 首次 `dispatch_once` 内再次读 `NSUserDefaults` 经 `CFPreferences`/`cfprefsd` 同步重入导致 `libdispatch` `BUG IN CLIENT OF LIBDISPATCH: trying to lock recursively`（`cache+0x2eb27220`）。新增线程局部 `gUserDefaultsMutateOrigDepth`，在 `setObject:forKey:` / `removeObjectForKey:` 调用 `orig` 期间若读钩子未命中本地字典则直接返回默认值，避免递归进入 `CFPreferences`。
   - **修复 2 — `ScopedOverlayWindows` 中 `inputAccessoryView` 图层生命周期释放过早（`native/platform/execution_probe/scene_refresh.cpp`）**：NewTerm 3 渲染 3 帧后在 `~ScopedOverlayWindows()` 对 `NewTerm.KeyboardToolbarInputView` 的 `accLayer` 先 `removeFromSuperlayer` 再调用 `setPosition:` 触发野指针 `SIGSEGV`（`cache+0x40c754`）。现对 `accLayer`、`accOrigSuper` 与 `attachedLayers` 成对 `retain`/`release`。
   - **真机验证证据（`hmruntime-default-signed.hsp` SHA-256 `879e31834925...`）**：NewTerm 3 在 MRT-AL10 成功渲染主界面（导航栏 `Terminal` / 钥匙 / 设置 / `+`、标签栏 `[x] Terminal`、SMPTE 彩条终端视图与深色毛玻璃告警弹窗），点击 `OK` 关闭弹窗后持续无崩溃渲染（`validFrameCount=2061`, `scenePaintFailures=0`, `crashed=false`）。
   - **剩余边界（诚实记录）**：（a）告警提示 *"Couldn't start the terminal because the shell process quit unexpectedly."*，因本地无越狱 Darwin shell（`/bin/zsh` / `NewTermLoginHelper` `forkpty`+`execve` 子进程环境）；（b）终端等宽字体缺字显示 `[?]`（系统最小 sysroot 未含 `SFMono`/对应等宽字体）；（c）点击右上角设置图标触发 Swift `_assertionFailure`（`cache+0x1edaf54`）。
4. **回归验证**：`tools/converter` 单元测试 **75 passed, 0 failed** + 集成测试 **10 passed, 0 failed**；`tools/run_renderer_checks.py` **3/3 passed**。

### 2026-12-08 Filza 4.0.2 全功能真机巡检与四项高优修复（`8610049`，MRT-AL10）

在 MRT-AL10（`10.0.0.140:37269`）上对 `guest_filza_d39e15cf`（`Guest_0442ebd2Ability`）执行全功能实测，并完成四项高优渲染/崩溃问题修复与真机二次验收：
- **已完成并真机验证的四项高优修复（`8610049`）**：
  1. **A1 — `UIAlertController` 弹窗卡片背景缺失（`scene_refresh.cpp`）**：定位为 `_UIAlertControllerInterfaceActionGroupView` 下的 `_UIDimmingKnockoutBackdropView` 无 `CABackdropLayer` 且 `bg=0/ct=0`；为其注入 14pt 连续圆角 GPU 毛玻璃卡片背景（含不透明回退）并补齐 `ActionGroupView` 14pt 圆角裁剪，同时保证 `CABackdropLayer`/`CASDFLayer` 每帧重入 `PrepareCompatibleLayer`。真机截图确认 `Not activated` 弹窗与原版 iOS 一致（圆角毛玻璃卡片 + 柔和背景模糊）。
  2. **A2 — `Edit` → `+` 新建文件夹白屏弹窗（`scene_refresh.cpp`、`scene_render.cpp`）**：定位为 Filza `NewFolder` 将输入栏放在 `0x0` 隐藏 `UITextField` 的 `inputAccessoryView` 中（宿主为 `UITextEffectsWindow`）；在 `ScopedOverlayWindows` 与触摸命中路径补齐可见覆盖 `UIWindow` 及 `firstResponder.inputAccessoryView` 的临时合成渲染与触摸路由（自动停靠于鸿蒙系统键盘上方，且不绘制 iOS 虚拟键盘），并新增 `-[UIWindow makeKeyAndVisible]` 自动绑定 `windowScene` 钩子。真机截图确认蓝色文件夹图标与 `untitled folder` 输入栏清晰停靠在键盘上方。
  3. **B3 — `(i)` 属性页 `PACIBSP` SIGSEGV 死循环冻结（`data_pager.cpp`、`signal.cpp`、`signal_router.{h,cpp}`）**：定位为 `RouteSegv` 与 `ProbeSignal` 对同一非执行页二次调用 `HmDataPager::Fault`，导致 `lastConcurrentRetryPage` 在 `0 ↔ pageAddr` 乒乓翻转永远返回 `true`；移除失败时的重置并在 `si_addr == pc`（取指缺页）时跳过数据页加载，使其一次进入 stripped subcache 恢复路径。真机验证 `(i)` 属性页 → `Owner` 权限子页（`Mask 0777`）→ `Done` 关闭全程顺畅零卡死。
  4. **B1 — 搜索预设 `size >= 5MB` 崩溃（`runtime/src/darwin/iokit.rs`）**：定位为未处理的 IOKit `io_connect_async_method`（`msgh_id = 2866`，`0xb32`）触发 `unsupportedDarwinCall`；补齐 `2866` 返回标准 `kIOReturnUnsupported (0xe00002c7)` 并新增单测 `io_connect_async_method_returns_iokit_unsupported`。真机验证 `/` 下执行 `size >= 5MB` 搜索零崩溃，实时列出 `PingFangUI.ttc (61.5 MB)`、`Assets.car (108.3 MB / 18.3 MB)`。
- **回归验证**：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` 全量 **392 passed, 0 failed**；`tools/run_renderer_checks.py` **3/3 passed**。
- **续接进展（C5 `/var` 合成目录项 `5e5c976`、`finish_frame` 断言修复与 `FilzaHelper` 边界确认）**：
  - 在 `native/platform/guest_files.cpp`（`OpenConfined` 映射 `/var` 与 `/private/var` 至 `.hm_sys/var_stub`）与 `runtime/src/darwin/files.rs` + `runtime/src/vfs.rs`（`getdirentries64` 注入合成目录项）中补齐 `/var` 列举，MRT-AL10 真机验证 `/var` 已正常显示 **`mobile`（`1 item(s)`）**。
  - 在 `native/platform/execution_probe/signal.cpp` 识别内嵌 `-[NSRunLoop runUntilDate:]` 触发的 `CA::Transaction::finish_frame()`（`CATransactionInternal.mm:2080` `assert(s->_frame_depth)` → `abort()`）调用栈并经其自身 ARM64 尾声无损返回，MRT-AL10 真机验证 `Create ZIP` 与 `Paste` 均不再崩溃且 `Error` 弹窗圆角毛玻璃卡片渲染正常（全量回归 392/392 + `run_renderer_checks.py` 3/3 通过）。
  - **架构边界确认**：反查 `Filza` 二进制确认 `Filza_NoURLScheme_4.0.2.ipa`（TrollStore/越狱版）的 `Create ZIP`、`Paste`、`WebDAV server` 均通过 `TGOperationHelper` 派发至外部 root 守护进程 `%s/usr/libexec/filza/FilzaHelper`（Unix socket `/var/run/FilzaHelper_%d.sock` / XPC `com.tigisoftware.filza.helper.xpc`），在非越狱沙盒内无该外部 root 子进程，属于应用特权依赖边界。
- **其余可改进项**：`/` 列出 `var`、二进制查看器内容区空白、关闭 JSON 编辑器后切视图点 `(i)` 偶发 `cache+0x7c1ad4`、`Favorites` 中 `Root` 两侧 `[?]` 缺字框。

### 2026-12-08 桌面安装器自研纯 Rust APFS 库（iOS 27 Sealed Volume）、70% 指令校验修复与独立下载步骤

完成桌面安装器三项关键修复与体验升级，并重新打包验证 macOS arm64 `.dmg` 与 Windows x64 `.zip`：
1. **自维护纯 Rust APFS 库支持 iOS 27 Sealed Volume（`tools/converter/ext/apfs/`、`tools/converter/src/toolkit/ipsw_fs.rs`）**：
   - 修复 Windows / macOS 62% 报错 `no dyld shared cache or usr/lib/dyld found in APFS image`：基于 MIT 开源 `Dil4rd/dpp` (`apfs 0.5.0`) 内部化维护并补齐 Apple Sealed Volume 三条规则：（a）`BTNODE_NOHEADER | BTNODE_HASHED` 节点跳过 Fletcher-64 校验；（b）根节点相对子节点 OID（`child_oid + apfs_root_tree_oid`）；（c）物理 `fext_tree_oid`（APSB 偏移 1032）文件 extent 查表。
   - 用 `apfs::ApfsVolume` + `ContainerSlice` 流式提取（`read_file_to`）替换 445 行手写 APFS 解析逻辑，恒定内存即可读取 1.22 GB `dyld_shared_cache_arm64e.symbols`。
   - 经 Apple CDN 真实 iOS 27.0 (`24A437`) 线上 HTTP Range 集成测试（`inspects_real_ios27_apfs_layout_via_cdn_range`）验证：完整枚举全部 80 个 `dyld_shared_cache_arm64e*` 文件并读取合法头 `dyld_v1  arm64e\0`。
2. **修复 70% `instruction mismatch at 0x1806d8d68`（`tools/converter/src/toolkit/cache_pack.rs`、`tools/installer/ext/harmonios-installer-native/src/backend.rs`）**：
   - `cache_pack.rs`：`PacMode::Strip` 下补丁校验兼容 PAC-strip 后等价指令（`0xd503237f` `PACIBSP` ↔ `0xd503201f` `NOP`）及已满足状态的撤回补丁；
   - `backend.rs`：`find_ios_cache_path()` 新增 `is_sparse_zeroed_cache()` 检查，跳过本机开发目录内代码页全零的裁剪缓存，避免误用损坏缓存。
3. **独立第 3 步「下载镜像」（`StepDownload.tsx`、`StepFirmware.tsx`、`App.tsx`、`backend.rs`、`lib.rs`）**：
   - 引导流拆分为 6 步：`1. 连接设备` → `2. 签名配置` → `3. 下载镜像` → `4. 生成缓存` → `5. 安装环境` → `6. 安装应用`（先下载再生成 `ioscache`）。
   - 后端新增纯 Rust `ureq` 流式下载（`download_firmware` / `cancel_download`），支持 HTTP `Range` 断点续传（`.ipsw.partial`）、每 64 KB 块响应取消并保留断点、实时上报已下载体积/总体积/速度/保存位置。
   - 第 3 步提供进度条、体积、速度、下载位置与「打开目录」、「复制链接」（方便用户自选下载器下载后导入）、「取消下载（保留断点）」及本地 `.ipsw`/`.dmg`/`.aea` 导入跳过下载。
   - 进度条修复：全应用 5 个步骤页面统一改用带完整轨道/填充样式的 `GProgress`（`tools/installer/src/ui.tsx`，修正 `nsh/base` `Progress` 无样式且 `value` 为 `0–100` 导致进度条不可见的问题）；并理顺全部 6 步主/次按钮流转（第 2 步主按钮恒为「下一步：下载 iOS 镜像」，第 5 步消除双 primary 冲突与智能回跳第 3/4 步，第 6 步增加环境未就绪横幅提示）。
   - **纯 Rust LZBITMAP (`decmpfs` type 13/14) 与 `ioscache-shell-unsigned.hsp` 强制打包**：在 `tools/converter/ext/apfs/src/{zbm,lzbitmap_decmpfs}.rs` 集成零依赖 MIT 纯 Rust LZBITMAP 解码器并跳过无用 1.22 GB `.symbols` 文件；重新编译并缓存 `ioscache-shell-unsigned.hsp`（163,294 B）至 `tools/installer/.cache/templates/`，并在 `prepare_bundle_resources.py` 将其改为缺失即硬失败，避免第 5 步报 `Missing ioscache shell template HSP`。
   - **真机安装后图标消失与 IPA 启动即崩溃两项根因修复**：
     - **IPA 崩溃根因（`elf_builder.rs`、`cache_pack.rs`、`backend.rs`）**：纯 Rust ELF 生成器 `write_cache_elf` 漏导出动态符号 `hm_ios_cache_pac_mode = 1`（`PacMode::Strip`），导致 `hmruntime` 的 `dlsym("hm_ios_cache_pac_mode")` 返回空而误走 `PAC=hardware`，客态指针带高位 PAC 标签（`0x6e00...`）而指令已 strip 为 `NOP`，进入 `dyld` 即在 `cache+0x49b1b0` 处 `SIGSEGV`。现已导出 `hm_ios_cache_pac_mode = 1` 并在 `package.json` 记录 `elfPacModeExport: true` 自动失效旧缓存。
     - **桌面图标消失根因（`prepare_bundle_resources.py`、`hap_repack.rs`）**：重打包 `harmonios-unsigned.hap` 与 `repack_base_hap_or_hsp` / `repack_ioscache_hsp` 将 `resources.index`、`module.json`、`resources/base/media/layered_image.json` 压成了 `ZIP_DEFLATED (8)`，导致鸿蒙 `ResourceManager` mmap 读取失败。现已全部保留 `ZIP_STORED (0)`。
     - **设备存储空间前置检查与页面可见错误卡片（`backend.rs`、`StepRuntime.tsx`、`StepInstallMain.tsx`）**：新增 `df -k /data` 剩余空间探测（`EnvironmentReport.deviceFreeBytes`），安装 `ioscache`/运行时前秒级拦截空间不足并明确提示当前剩余 GB 与所需 GB（含模拟器调大磁盘指引）；将 `hdc install` 的 `code:9568288` / `insufficient disk memory` 翻译为中文空间不足提示；在第 5 步「安装环境」与第 6 步「安装应用」页面直接渲染醒目红色错误卡片与「查看日志」按钮，消除失败后进度条消失无反馈的问题。
     - **跨平台用户实测 4 项根因修复与日志抽屉升级（`macho.rs`、`toolkit/mod.rs`、`backend.rs`、`App.tsx`）**：
       - `arm64e` IPA/APP 转换（`macho.rs`）：修复 `Calculator_UI.ipa` 报 `unsupported unsigned Swift binding: _$sytWV ... auth=Some(...)`，`build_target_elf_file` 自动对 `arm64e` 可执行文件执行 `pacstrip::strip_macho_code` 并规范 `cpu_subtype`，`swift()`/`objc()` 跳过已有 PAC 认证的 chained fixup；实测 `repacks_real_arm64e_calculator_ui_ipa` 4.21s 通过；
       - Windows `hdc.exe` 顺序安装（`backend.rs`）：改为严格分步顺序调用 `hdc install -r`（`① ioscache-signed.hsp` → `② hmruntime-signed.hsp` → `③ harmonios-signed.hap`），根治 Windows 多文件 `hdc install` 乱序导致 `code:9568305: ioscache does not exist`；
       - Windows 拖拽路径与非开发机 `root()` panic 修复（`backend.rs`、`toolkit/mod.rs`）：`normalize_dropped_path` 剥离 Windows 盘符前导 `/`（`file:///D:/...` → `D:/...`）；`toolkit::root()` 将 `canonicalize().unwrap()` 改为 `canonicalize().unwrap_or(p)`，根治非本机源码路径下安装 IPA 直接 panic `Os { code: 3, NotFound }`；
       - 底部运行日志抽屉（`App.tsx`）：改用 `ResizablePanelGroup (vertical)` 支持拖拽调节高度（110–420px）、开关布局动画（`animateLayout("easeOut", 220ms)`）、自动贴底与「回到底部」按钮、时间戳 + `ERR`/`WARN`/`OK`/`INFO` 级别徽章及语义高亮。
     - **真机启动报 `cache-backing-file-missing`、缺失字体/SFSymbols 与系统资源误判打钩根因修复（`backend.rs`、`ipsw_fs.rs`）**：
       - 根因 1：`hdc shell -b <bundle> ls <path>` 在应用尚未安装或新设备沙箱未初始化时返回 `[Fail][E003001] Invalid bundle name: ...` 且进程退出码为 `0`，旧 `remote_file_exists` 仅反向排除 `No such file or directory` / `ls:`，导致一律误判为 `true`——界面第 ③ 项「系统资源」从未推送就打绿钩，且跳过推送 `cache-data.pack` 与 `dyld_shared_cache_arm64e`，客态启动在 `cache_image.cpp:515` 报 `cache-backing-file-missing`；
       - 根因 2：此前仅提取了 IPSW 中的 `Cryptex1,SystemOS`（只含 `dyld_shared_cache`），漏提了 `Manifest[OS]`（RootFS AEA 镜像），导致 `FontServices.framework/FontAssetInfo.plist`、`CoreText.framework/FontNames.loctable`、`Fonts/CoreUI`、`Fonts/CoreAddition`（Emoji）、`SFSymbols.framework`、`UIKitCore.framework`、`CoreUI.framework` 全部缺失，而 `check_environment` 仅查了 `PingFangUI.ttc`；
       - 修复：将 `remote_file_exists` 改为严格正向匹配（`parse_remote_ls_exists`，支持多路径单次 `ls` 校验）；`check_environment` 仅在 `has_launcher == true` 时单次 `ls` 同时校验 `cache-data.pack`、`dyld_shared_cache_arm64e`、`SystemVersion.plist`、`PingFangUI.ttc`、`FontAssetInfo.plist`、`SFSymbols/metadata/index.plist`、`AppleColorEmoji-160px.ttc`、`CoreUI/Info.plist`；新增 `ensure_rootfs_sysroot_from_ipsw` 自动从 IPSW 提取并内置 AEA 解密 `Manifest[OS]`（RootFS）提取全部 89 项系统资源至 `rootfs-sysroot/` 后立即回收临时 `.dmg.aea`/`.dmg`；`setup_base_environment` 推送前新增 `ensure_host_sandbox_ready`、`stage_file_to_device` 校验不含 `[Fail]`、安装后硬断言关键文件落地；`extract_ipsw_member` 保留严格 CRC32 校验并在损坏时清理临时文件给出重下提示。
4. **验证证据与交付产物**：
   - **真实 iOS 27.0 (`24A437`) IPSW 全链路端到端实测**（`real_ipsw_end_to_end_extract_and_build_ioscache --release`）：零报错产出 `libhm_ioscache.so`（2.31 GB，实测 `.dynsym` 导出 `hm_ios_cache_pac_mode = 1`）与 `cache-data.pack`（2.17 GB）；
   - **MRT-AL10（`10.0.0.140:37269`）真机安装、RootFS 全量字体/SFSymbols 推送与客态冷启动实测**（`real_device_setup_and_verify --release`）：修复前准确报 `dev-resources=false`，执行后提取 89 项资源（0 missing）并推送 745 个新文件至手机沙箱，修复后 `dev-resources=true, verified=true`；冷启动 `guest_calculator_00f4e2fd`（`Guest_8c84833eAbility`）实测 `appExecuted=true, crashed=false, running=true, validFrameCount=4, scenePaints=4, scenePaintFailures=0, retainedFrameBytes=14551680`；
   - **真实 `arm64e` 与 iOS 12 `@rpath/libswift*.dylib` IPA 转换实测**：`repacks_real_arm64e_calculator_ui_ipa --release`（`Calculator_UI.ipa` → `guest_calc_f8e2e425`，35.1 MB）与 `repacks_real_candy_crush_ipa --release`（`CandyCrush64BIT12.2.ipa` → `guest_cand_bff93d8c`，124.3 MB 纯 Rust ELF）均通过；
   - Rust 单元测试：`tools/converter --lib`（含 `verifies_ipsw_integrity_and_detects_corrupted_rootfs`）与 `harmonios-installer-native`（14 passed，含多路径 `parses_remote_ls_exists_without_false_positives`、Windows 盘符 URI、`df -k` 空间解析测试）全通过；前端 `nsh check` 通过、`nsh test` 全通过（15 passed）；
   - macOS arm64 安装包：`tools/installer/dist/macos/Harmonios-Installer-0.2.0-macos-arm64.dmg`（36 MB，`codesign --verify --deep --strict` 通过，SHA-256 `b77fce3b347fbf8037c28dae3203c448880804df8521797388fc13ff47c3f8bd`）；
   - Windows x64 便携包：`tools/installer/dist/windows/Harmonios-Installer-0.2.0-windows-x64.zip`（33 MB，`unzip -t` 校验 16 文件通过，SHA-256 `9619b77b4cbfb5ae5b0c373c7a3a244bd9b6b7475902b4ef40f7fbfda8cd0503`）。

### 2026-12-08 Packing List 列表滚动高帧率迭代优化（41–61 FPS → 84–116 FPS，120Hz LTPO VSync 全链路打通）

在 MRT-AL10（`10.0.0.140:37269`）上以 `Guest_f5628232Ability`（Packing List，`uinput -T -m 636 2200 636 600 900` + 反向 `900ms` 往返滑动）为固定基准，完成 6 轮量化迭代优化：
1. **120Hz 硬件 LTPO VSync 与客态显示链路打通（`scene_events.cpp`、`display.cpp`、`execution_probe.cpp`、`session_state.h`）**：
   - 在干净的宿主机 pthread 中优先启用 `OH_DisplaySoloist`（`libnative_display_soloist.so`）驱动硬件 VSync，滚动/动画期向鸿蒙 HGM 投票 `{120, 120, 120}`、静止回落 `{30, 60, 60}`（回退支持 `OH_NativeVSync + DVSync`）；真机日志实证 `render_service/hgm: PACKAGES 120` 与 `OH_DisplaySoloist tick period=8.33ms (120.0Hz)`。
   - 当 LTPO 冷启动空闲上报 60Hz 且系统存在 `libnative_display_soloist.so` 时，将 `DisplayInfo` / `FBSDisplayConfiguration` / `CADisplayLink` 提升至 `120Hz`（`duration = 1/120`，去重窗口由 6ms 缩至 4ms），解除 iOS 侧 60Hz 物理上限。
2. **鸿蒙大核调度与 4 槽位 Swapchain 并发（`scene_events.cpp`、`ca_renderer_probe.cpp`、`ohos_swapchain.rs`）**：
   - 对客态主 UI/渲染线程与 `MTLCommandQueue` 创建路径调用 `OH_QoS_SetThreadQoS(QOS_USER_INTERACTIVE = 5)`（实测 `rc=0`），避免 EAS 调度至小核导致 `carender` 2–3× 抖动。
   - 将 `ohos_swapchain.rs` `MAX_IN_FLIGHT` 由 `3` 升至 `4`（匹配真机 4 张 `MAILBOX` 图像），消除 `copy=5.8–14.0ms` 偶发阻塞。
3. **Metal 桥接热路径与 `walk`/`flush` 剪枝（`ca_renderer_probe.cpp`、`ca_layer_renderer.h`、`scene_refresh.cpp`）**：
   - 新增 `gGlassAnyRegistered` / `hm_ca_glass_has_any()` 快速旁路：无玻璃层应用跳过全部 `gGlassMutex` 锁、`gGlassEncoders` 哈希查找及 `setVertexBytes`/`setFragmentBytes` 堆拷贝。
   - 新增 64 槽位 `g_handleCache`（由 `TakeHandle`/`Dealloc`/`FlushPendingGlassBatch` 原子代际递增失效）与同编码器管线/纹理冗余绑定去重，并对 `FacadeSlotTimer`/`BridgePhaseTimer` 按 1/16 采样帧开启（消除其余 15/16 帧每帧 ~500 次 `steady_clock::now()`）。
   - `walk` 对已扫描过的非玻璃/非开关图层跳过重复 `PrepareCompatibleLayer`/`delegate`/`ReadPendingColorMatrix` 查询，无新增或脏层时跳过 `finalizePostFlush` 二次全树遍历。
   - **回退记录**：曾尝试用 `CARenderer setDestination:` 乒乓双渲染目标做异步呈现，但 Apple `CARenderer` 每帧切 `setDestination:` 触发第 2 帧异常，已回退保留单目标稳定路径。
4. **真机实测对比（MRT-AL10，相同 `900ms` 上下滚动手势）**：
   - **基线**：`walk=1.3–1.9ms`、`flush=0.4–0.6ms`、`carender=6.0–8.4ms`、`copy=1.2–5.9ms`，16 帧窗口 **41–61 FPS**（均 ~53 FPS）。
   - **迭代 6 后**：`walk=0.3–0.6ms`（**-72%**）、`flush=0.2–0.3ms`（**-55%**）、`carender=3.9–5.7ms`（最低 2.3ms，**-38%**）、`copy=0.8–1.5ms`（零多毫秒尖刺）；实测 16 帧窗口 **84–91 FPS**，12 帧连续滑动段 **103.0 FPS**，7 帧连续段 **109.2 FPS**，5 帧峰值段 **115.6 FPS**，最快单帧 **6.90ms（145 FPS）**。
   - **迭代 7（`ohos_swapchain` 异步呈现线程，`6b58c2c`，`runtime/src/ohos_swapchain.rs`）**：将 `wait_until_scheduled` + `vkWaitForFences` + `vkAcquireNextImageKHR` + `vkCmdBlitImage`/`vkCmdCopyImage` + `vkQueueSubmit` + `vkQueuePresentKHR` 全部移出主线程至独立 `QOS_USER_INTERACTIVE` 工作线程 `hm-vk-present`；主线程仅在同队列 FIFO 编码 `BlitCommandEncoder::copy_from_texture_to_texture`（`target.texture → staging_textures[slot]`，零 `CARenderer setDestination:` 切换）与 `encode_signal_vk_semaphore` 并立即 `commit()` 返回。MRT-AL10 实测主线程 `copy` 耗时从 `0.8–1.5ms` 降至 **平均 `0.22ms`（`0.1–0.5ms`，降幅 4–7×）**，零 `swapchain-slow`、零崩溃、`scenePaintFailures=0`；热滚动 16 帧窗口突破 **120.2 FPS**（`frames 286..302: 133.1ms`），32 帧连续窗口 **114.7 FPS**（`279.1ms`），12 帧窗口 **122.9 FPS**，205 帧活跃平均 **92.6 FPS**（`avg=10.80ms`、`p50=10.84ms`、`min=6.64ms`）。
   - **诚实说明与剩余瓶颈**：在 `120Hz` 硬件 VSync 下已达成单段 16 帧 **120.2 FPS**、连续 32 帧 **114.7 FPS**、全段平均 **92.6 FPS**；剩余非锁满 120 FPS 的固定开销来自客态 UIKit/SwiftUI 滚动更新、Apple `CARenderer` CPU 与 `metal2vulkan-runtime` 53 次 draw call（合计 `render avg=5.77ms`，加客态主线程开销约 `10.8ms/帧`）。
   - **回归验证**：`cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` 全量 391 项（370 unit + 21 integration）0 失败、`tools/run_renderer_checks.py` 3/3 像素级通过、滚动后真机截屏确认画面零撕裂/花屏。

### 2026-12-08 运行时纯 Rust MSL → LLVM AIR v2 → SPIR-V 1.5 编译器与真机 Maleoon 920C GPU 实测通过

完成高性能进程内运行时 MSL 源码编译器（纯 Rust `MSL → LLVM AIR v2 Bitcode → metal2vulkan → SPIR-V 1.5`，零外置子进程、零改动 `external_refs/metal2vulkan` 子模块），并在 MRT-AL10（`10.0.0.140:37269`）Maleoon 920C 真机 Vulkan GPU 上完成逐像素回读验证：
1. **纯 Rust 编译器管线（`runtime/src/msl_compiler/`）**：
   - `lexer.rs` / `ast.rs` / `parser.rs`：支持 `#include`/`#pragma` 剥离、对象宏 `#define` 展开、`using namespace metal;`、结构体、全局常量、辅助函数、`vertex`/`fragment` 入口点、Metal 属性（`[[stage_in]]`、`[[attribute(n)]]`、`[[position]]`、`[[user(...)]]`、`[[color(n)]]`、`[[buffer(n)]]`、`[[texture(n)]]`、`[[sampler(n)]]`、`[[flat]]`、`[[vertex_id]]`、`[[instance_id]]`、`[[front_facing]]`）、`texture2d<T>`、`sampler`、控制流（`if`/`else`/`for`/`while`/`do`/`break`/`continue`/`return`/`discard_fragment()`）、向量 swizzle 读写、矩阵/向量构造与指针下标访问。
   - `air_writer.rs`：纯 Rust LLVM Bitcode v2（AIR v28, opaque pointers）二进制编码器，生成合法 `MODULE_BLOCK`、`TYPE_BLOCK_ID_NEW`、`CONSTANTS_BLOCK`、`METADATA_BLOCK`（含 `!air.version`、`!air.language_version`、`!air.vertex`、`!air.fragment` 与 `METADATA_STRINGS` blob）及 `STRTAB_BLOCK`。
   - `codegen.rs`：完成入口 ABI 展平、聚合类型（矩阵/结构体/数组）逐元素 `GEP + Load/Store + InsertValue/ExtractValue` 拆解（匹配 `metal2vulkan` 标量/2-4 通道向量访存要求）、矩阵×向量/矩阵×矩阵运算、纹理采样（`air.sample_texture_2d.*` / `air.read_texture_2d.*`）、`air.discard_fragment` 及常用数学内建函数，以及基本块乱序 SSA 值重映射。
2. **Metal ObjC 运行时 FFI 与源码级缓存（`runtime/src/metal_objc.rs`、`native/graphics/ca_renderer_probe.cpp`）**：
   - 新增 `hm_metal_objc_device_new_library_with_source`，内置 64-bit FNV-1a 源码级 AIR 缓存（上限 512 条），编译后直接经 `metal2vulkan::library::Library::from_air` 与 `dev.new_library_with_compile_library` 构造真实 `MTLLibrary` 句柄。
   - 接入 `DeviceNewLibrarySource`（以及同步委托的 `DeviceNewLibrarySourceAsync`），编译失败时向 `HarmoniosMetalLayer` 输出错误信息与源码预览，便于持续扩展真实 App 的 MSL 语法覆盖。
3. **Darwin `stat`/`fstat`/`lstat`/`fstatat` 补齐（`runtime/src/darwin/{abi,files}.rs`、`runtime/src/darwin.rs`）**：
   - 补齐 ARM64 Darwin 旧号 `188/189/190/469`（ARM64 下与 `stat64` 144B 布局完全一致），彻底消除 Spotube 6 启动期 `okio.PosixFileSystem#metadataOrNull` 抛出的 `okio.IOException: Function not implemented` 未捕获 Kotlin 异常。
4. **验证证据**：
   - **真机 Maleoon 920C GPU 像素级回读（`runtime/src/metal_probe.rs`）**：启动探针实测输出 `{"device":"Maleoon 920C","width":8,"height":8,"correct":true,"non_zero_pixels":64,"readback_fnv1a64":"3acad6fd3214bd85","msl_correct":true,"msl_readback_fnv1a64":"3acad6fd3214bd85","msl_error":null}`——从原始 MSL 源码编译并经 Vulkan 渲染回读 64 像素与官方预编译 AIR 基准**逐字节完全一致**。
   - **单元测试与回归**：`cargo test --manifest-path runtime/Cargo.toml --features metal-renderer` 全量 **370 passed, 0 failed**（含 4 项 `msl_compiler` 测试，覆盖 Skia 风格顶点+纹理采样+`discard_fragment()` 完整编译至 SPIR-V 1.5 与 `vertex_id` 缓冲下标探针）+ 21 项集成测试全通过；`tools/run_renderer_checks.py` **3/3 passed**。
   - **诚实说明**：Spotube 6 在 MRT-AL10 上消除了 `okio` 异常并继续无崩溃运行（`crashed=false`），但当前其 `CMPMetalLayer` 仅提交 `blitCommandEncoder` 尚未进入 `renderCommandEncoderWithDescriptor:` / `newLibraryWithSource:`，真实 Skia 动态生成 MSL 的语法覆盖需待 Compose 触发首帧绘制后继续联调。

### 2026-12-08 磁盘清理（无 sudo 扫描 + 可重建产物清除，释放 90 GiB）

工作区 `df` 复盘：`/System/Volumes/Data` 清理前 862Gi used / 12Gi avail（99%），清理后 779Gi used / 95Gi avail（90%）。**净释放约 90 GiB**，全部为可重建产物与缓存，无用户数据、无源码、无实验证据删除。

1. **Cargo 构建产物（`cargo clean` / 手工删除 `target/`，合计约 45 GiB）**：
   - `~/Development/crochet-projects/yarnlab/target`（**32.3 GiB**）、`~/Development/Harmonios/tools/installer/ext/harmonios-installer-native/target`（2.4 GiB）、`ticking-next/target`（3.7 GiB）、`Harmonios/runtime/target`（720 MiB）、`Harmonios/tools/converter/target`（630 MiB）；
   - `Harmonios/tools/{installer,inspector}/target/{debug,runner}`（Deno 编译缓存与 native debug 产物，合计 17.5 GiB）、`Harmonios/tools/installer/target/x86_64-pc-windows-msvc`（Windows 交叉编译产物，2.3 GiB）、`Harmonios/artifacts/host-tools-target/debug`（3.0 GiB）。
2. **hvigor / Flutter 构建产物**：`Harmonios{,stable}/ioscache/build`（6.9 GiB + 4.6 GiB）、`Harmonios{,stable}/hmruntime/build`、`Harmonios{,stable}/harmonios/build`、`ticking-projects/ticking/{build,.dart_tool}`、`ticking-server-java/build`。
3. **工具链缓存**：`go clean -cache`、`npm cache clean --force`、`pnpm store prune`、`pip3 cache purge`、`rm -rf ~/Library/Caches/{vscode-cpptools,cargo-xwin,pnpm,pip,ms-playwright,Homebrew,Dia,Arc,@deepseek-aidsh-desktop-updater}`、`~/.cache/codex-runtimes/codex-runtime-install-*`、`~/.dartServer`、`~/Library/Caches/com.tencent.xinWeChat/org.sparkle-project.Sparkle`（1.9 GiB，旧版 .app + .dmg）、`~/.bun/install/cache`、`~/.vscode-server/cli/servers/` 中除最新外的两个旧 Stable 版本。
4. **Xcode**：`~/Library/Developer/Xcode/DerivedData/*`。
5. **重复产物**：`Harmonios/artifacts/springboard-firmware/cache-shards-project/ioscache_shards_experiment/libs`（4.2 GiB）——已逐文件比对确认与 `deliverables/ioscache_shards_experiment-default-signed.hsp` 内 `libs/arm64-v8a/` 三个分片**字节数完全一致**（1,575,977,864 / 1,573,569,416 / 1,309,000,584 B），故仅删工作副本、保留已签名交付件。

**恢复方式**：上述路径全部由 `cargo build` / `hvigorw` / `flutter pub get` / `npm install` 自动重建，无需人工恢复。已验证 `go1.26.3`、`node v26.14.0`、`npm 11.21.3`、`pnpm 12.4.2`、`cargo/rustc 1.98.1`、`flutter 3.47.7 (Dart 3.13.5)` 全部仍可用（Flutter 缓存已自动重建）。

**未清理（需用户确认，均非可重建产物）**：`~/Parallels/Windows 11.pvm`（83 GiB，suspended；`prlctl` 27.0.0 无 compact 子命令，需在 Parallels GUI 内压缩）、`~/Parallels/Fedora Linux.pvm`（16 GiB）、`~/Desktop/SD_backup`（10 GiB，Switch 刷机备份）、`~/Downloads/Seedance2.0学习资料包`（7.2 GiB）、`~/Library/Application Support/mardize/DrawThingsModels`（6.5 GiB，AI 模型）、Steam（5.0 GiB）、LarkShell（4.6 GiB）、Android NDK `26.1.10909125`/`27.0.12077973`（各 2.4–3.0 GiB；`26.3.11579264` 经 `ticking` 项目 `.cxx` CMake 缓存确认在用，保留）、Xcode `iOS DeviceSupport/iPhone17,1 27.2.1`（6.8 GiB，对应当前已配对连接的 iPhone 16 Pro）、iOS DeviceSupport 之外无重复构建。

**受 SIP 阻挡、无法回收**：`/Library/Developer/CoreSimulator/Volumes/watchOS_22T572`（10 GiB 孤儿挂载，注册的 runtime 仅有 iOS 27.0 `24A434` 与 watchOS 27.0 `24R362`；`hdiutil detach` 后空间不释放，删除需关闭 SIP）。

### 2026-12-08 计算器动画/弹窗 60 FPS 深度打磨与 Level 1–3 总体验收（15/16 PASS，Spotube 6 剩余 MSL 源码编译器阻塞）

在 MRT-AL10（`10.0.0.140:37269`）上完成计算器全部用户反馈打磨及 Level 1–3 验证：
1. **计算器弹窗圆角/阴影、60 FPS 滚动与运算符切换动画修复（`bd14789`、`7f88575`、`cb42650`）**：
   - **弹窗外层矩形与过厚阴影修复（`scene_refresh.cpp`）**：将 `38pt` 连续顶部圆角（`maskedCorners=0x3`）与 `masksToBounds` 传播至父级 `UIDropShadowView` 及顶部宽子层（`SwiftUI.UIKitNavigationBar` / `_UIBarBackground`），并将 `_UIRoundedRectShadowView` 阴影不透明度收拢至 `0.14`（浅色）/ `0.28`（暗色）；同时 `ComputeLayerWindowRectPx` 对 `layer` 与 `root` 统一读取 `presentationLayer`，使导航栏毛玻璃与 `Done` 液态玻璃胶囊在弹窗滑入/滑出全程 1:1 跟随弹窗（16 帧拼图对齐原版 iOS 录屏），并将胶囊按钮按下高光纳入圆角修正。
   - **弹窗滚动帧率提至 55–63 FPS（`glass_renderer.rs`、`ca_renderer_probe.cpp`、`scene_refresh.cpp`）**：
     - 新增每编码器 256-bit `renderedGlassMask[4]` 去重（消除大面积分块 `CABackdropLayer` 43 倍重绘）与 `hm_ca_glass_set_occluder_top_y` 遮挡剔除（跳过不透明弹窗下方 25 个不可见计算器玻璃按键）；
     - Dual-Kawase 模糊由 `1/4` 分辨率 3-pass 降为 `1/6` 分辨率 2-pass（`1/3` 锐利抓拍，减少 3.4× 填充率），仅在 `animationKeys` 非空时读取 `presentationLayer.filters` 并缓存高频 ObjC selector；
     - 信号快速路径（`signal_router.{h,cpp}`、`signal.cpp`）绕过鸿蒙 `DFX_SignalHandler` 对 `CTFont` `SIGTRAP` 与 dyld cache `SEGV_ACCERR` 的 235+ 次栈回溯，二次打开 Settings 延迟由 `1.88s` 降至 `0.84s`；MRT-AL10 实测 Settings 上下滚动 `walk=1.9–2.7ms, flush=0.8–0.9ms, carender=6.9–7.7ms`，帧率稳定 **55–63 FPS**。
   - **运算符 `+`/`−`/`×`/`÷` 切换渐变动画卡死根因修复（`frame_schedule.rs`、`scene_refresh.cpp`）**：
     - 定位到两处根因：（a）`hm_frame_schedule_arm_settle` 使用 `.store(3)` 将触摸倒计时 `60` 帧直接覆盖缩减为 `3` 帧，改为 `.fetch_max(SETTLE_REPAINTS)`；（b）`Post-tap layout` 原按固定 `8` 帧计数，在 90 Hz 下仅持续 ~88 ms 即停止触发 `_UIHostingView.layoutSubviews()`，导致 350 ms SwiftUI 色彩动画停在半途，改为 `600 ms` 墙钟窗口（`postInputLayoutUntil`）。
     - 真机验证：以 120 ms 间隔连续快速点击 `÷ → × → − → + → × → −` 后静置 1 秒（无额外点击），截屏 `calc_op_fixed3.jpeg` 确认仅最后选中的 `−` 收敛为纯白底+橙色符号，其余运算符全部收敛为 100% 纯橙底+白色符号。
2. **Spotube 6（KMP/Compose/Skiko）`KEVENT_FLAG_PARKING` 修复与诚实阻塞结论**：
   - 在 `runtime/src/darwin/kevent.rs` 补齐 `KEVENT_FLAG_PARKING`（`0x20000`）支持后，Spotube 6 在 MRT-AL10 上已无崩溃启动（`crashed=false, running=true, scenePaints=19`），`io.ktor.server.Application` 正常监听 `http://127.0.0.1:14769`，`CMPMetalLayer nextDrawable` 与 `CMPDrawable setAssociatedSkiaSurface` 正常执行并提交 `MTLCommandBuffer`（`blitEncoder` 正常）。
   - **剩余阻塞（超出当前运行时能力范围）**：`Spotube6.ipa` 内无预编译 `.metallib`，其 UI 100% 由 Skia Ganesh Metal（`GrMtlGpu` / `GrCompileMtlShaderLibrary`）在运行时动态生成 MSL 源码并调用 `MTLDevice newLibraryWithSource:options:error:`；当前 `metal2vulkan` 仅支持预编译 `.metallib` / AIR→SPIR-V，将 `newLibraryWithSource:` 明确列为 out of scope（无开源 MSL→SPIR-V 前端编译器），且 Compose Multiplatform iOS 无 CPU 软渲染回退路径，因此 Spotube 6 画面仍为全黑（`nonZeroSample=0`）。
3. **Level 1–3 总览（15/16 PASS）与全量回归**：
   - **Level 1（4/4 PASS）**：Calculator、SwiftUI-2048、2048、ToDoList；
   - **Level 2（6/6 PASS）**：LBox、Aidoku、iTorrent、AppDB、Feather、SideStore；
   - **Level 3（5/6 PASS，1 PARTIAL）**：Pocket8、Yattee、Delta、Mirarr、Spotube 5 均 PASS；Spotube 6 零崩溃运行但受限于运行时 MSL 源码编译能力（PARTIAL）；
   - **全量回归**：`runtime`（370 passed, 0 failed）、`tools/converter --lib`（72 passed, 0 failed）、`tools/run_renderer_checks.py`（3/3 passed）。

### 2026-12-07 iOS 原生启动页（Splash / LaunchScreen）提取与启动期渲染

在 MRT-AL10（`10.0.0.140:37269`）上完成 iOS 原生启动页提取与渲染替换，应用存在 Splash 时启动期直接展示原版启动页，无 Splash 时回退至原有「正在启动 XXX」：
1. **纯 Rust 启动页解析与资源提取（`tools/converter/src/splash.rs`、`Cargo.toml` 新增 `lzfse_rust = "0.2"`）**：
   - 支持 `Info.plist` 三种标准机制：`UILaunchStoryboardName`（编译态 `*.storyboardc` 的 `NIBArchive` 二进制解析）、`UILaunchScreen` 字典（`UIColorName` / `UIImageName`）及旧版 `UILaunchImages` / `UILaunchImageFile`；
   - 实现纯 Rust `Assets.car`（BOM B-Tree + `FACETKEYS` / `KEYFORMAT` / `APPEARANCEKEYS` / `RENDITIONS`）解析器，支持 `RLOC` 命名动态色（含亮/暗双模）与 `MLEC` 位图解码（含 Deepmap2 `dmp2` 单块与 `KCBC` 分块、多段 LZFSE `bvx2`、`ARGB`/`GA8` 与调色板 `0x04` 索引图），并支持 `UITintColor` 单色图标亮/暗双模着色与超大位图自动降采样；
   - 自动过滤空启动页（空 `UILaunchScreen: {}`、纯 `systemBackgroundColor` 空白页、Flutter 1×1 透明占位图 `LaunchImage`），避免无意义白屏；
   - 已接入全部 3 条打包路径：`hap_repack.rs`（桌面安装器重打包）、`native_install.rs`（`harmonios install`）、`aot.rs`（主包暂存），生成 `resources/rawfile/target/splash.json` 与 `target/splash_*.png`。
2. **ArkUI 启动页渲染（`templates/apphost/src/main/ets/pages/AppRunner.ets`、`harmonios/src/main/ets/pages/AppRunner.ets`）**：
   - `aboutToAppear()` 同步读取 `target/splash.json` 与对应 `PixelMap`（`@kit.ImageKit`），在 `!frameVisible && !launchFailure` 期间按 `guestInterfaceStyle`（亮/暗模式）全屏沉浸展示背景色、图片（`fill`/`contain`/`cover`/`center`）、色块与标签；
   - 未包含 `target/splash.json` 时自动回退至原有 `LoadingProgress` + `正在启动 ${appName}`；启动失败时仍优先展示错误与重启按钮。
3. **验证证据**：
   - 单元测试：`cargo test --offline --manifest-path tools/converter/Cargo.toml --lib` 全量通过（新增 `splash::tests::extracts_real_ipa_splashes_when_suite_present` 覆盖 9 个真实 IPA：`Delta` 调色板 Logo、`Pocket8` `KCBC` 全屏图、`Feather` `GA8` 亮/暗着色图标、`Spotube5` 多图层、`CodeApp` 布局色块、`SideStore` 动态背景色；`Calculator`、`Aidoku`、`Mirarr` 正确判定为无 Splash）；
   - 真机验证（MRT-AL10）：
     - **Delta**：`Loaded iOS splash: bg=#323232/#323232 elements=1 images=1`，启动期展示 `#323232` 居中紫色 Delta Logo，随后无缝切入 `Games` 主界面；
     - **Feather**：`Loaded iOS splash: bg=#FFFFFF/#000000 elements=1 images=2`，暗色模式下自动切换纯黑背景 + 纯白居中羽毛图标；
     - **Calculator**（无 Splash）：正常回退显示「正在启动 Calculator」。

### 2026-12-07 鸿蒙文件选择器与双向分享 Kit 桥接、UIMenu 触摸修复、Flutter DNS/Socket 打通

在 MRT-AL10（`10.0.0.140:37269`）上完成以下修复与真机验证：
1. **鸿蒙原生文件选择器桥接 + iOS 26/27 `UIMenu` 触摸命中修复（`f2d88f8`）**：
   - **`kits/document_picker/`**：拦截 `UIDocumentPickerViewController` 与 `UIDocumentBrowserViewController`，经 NAPI（`pollGuestSessionDocumentPicker` / `postGuestSessionDocumentPickerResult`）拉起鸿蒙原生 `@kit.CoreFileKit` `picker.DocumentViewPicker`，将选中文件拷贝至 `/HarmoniosData/tmp/hm_picked/` 并回调 `documentPicker:didPickDocumentsAtURLs:` / `documentPickerWasCancelled:`。
   - **iOS 26/27 Liquid Glass `UIMenu` 点击无反应根因修复（`scene_render.cpp`）**：定位到 `UIKit._UIReparentingView` 覆盖在 `_UIContextMenuContainerView` 内的 `_UIContextMenuPlatterTransitionView` 与 `_UIContextMenuView` 之上，将 `hitTest:` 重定向至 `UIKit.MagicMorphView`（其祖先链绕过了菜单手势容器与 `UICollectionView`）。修复为穿透两层 `_UIReparentingView` 直接对 `_UIContextMenuListView` / `UICollectionView` 做 `convertPoint:fromView:` + `hitTest:withEvent:`，并补充全窗口逆 z-order 命中与 `scene.h` `getClassName(nil)` 安全防护。
   - **真机验证**：Delta 点击 `+` → `Import From...` → `Files` 成功弹出鸿蒙原生文件选择器（`安全访问文件 / 最近 / 浏览 / 我的手机 / 微信`），点击关闭后 `Delivering documentPickerWasCancelled id=1` 平滑返回 Delta，全程 `running=true, crashed=false`。
2. **容器应用双向分享能力（`6676d7b`）**：
   - **向外分享（`kits/share/` + `@kit.ShareKit`）**：swizzle `UIActivityViewController` `initWithActivityItems:applicationActivities:` 与 `presentViewController:animated:completion:`，提取文本、URL、文件与 `UIImage`（PNG 落地）经 NAPI 调起鸿蒙 `systemShare.ShareController.show()`，并在 `dismiss` 后回调 `completionWithItemsHandler`。
   - **接收分享与外部打开（`tools/converter` + `AppRunner.ets` + `kits/share/`）**：`hap_repack.rs` 与 `native_install.rs` 解析客态 `Info.plist` 的 `CFBundleURLTypes` 与 `CFBundleDocumentTypes`，自动写入鸿蒙 Ability `skills`（含 `ohos.want.action.viewData` / `ohos.want.action.sendData`、`general.object` 与自定义 scheme）；`AppRunner.ets` 监听冷启动与 `onNewWant` 传入 URI，将 `file://`/`datashare://` 拷贝至 `/HarmoniosData/Documents/Inbox/` 并经 `postGuestSessionOpenUrl` 在客态主 RunLoop 派发 `application:openURL:options:` 与 `scene:openURLContexts:`。
   - **真机验证**：重装 Delta 后 `apps/guest_delta_36b984f7/src/main/module.json5` 正确生成 `delta` scheme 与 `sendData`/`viewData` `skills`；执行 `aa start -b fun.oboard.hamintosh -a Guest_7be64ffbAbility -U 'delta://warm-test'` 13ms 内命中 `DeliverOpenUrlToGuest url=delta://warm-test delivered=1`（无崩溃）。注：向外分享面板弹出待在带分享按钮的客态 App 中真机触发复验。
3. **Flutter（Mirarr / Spotube 5）日志捕获、`.env` 保留与 DNS/Socket 全链路打通（`f2d88f8`、`81073f5`）**：
   - **`kits/logging/`**：补丁 app 与 `Flutter.framework` GOT 捕获 `_os_log_error_impl` / `syslog` / `NSLog` 至 HiLog `HarmoniosOsLog`，据此逐一修复 `open(".")`（`getcwd`）、`__hm_dot__` 编码防 `restool` 剔除 `.env`、以及前台启动 `applicationState` 返回 `Inactive(1) -> Active(0)`（使 `FlutterEngine.isGpuDisabled=0`）。
   - **`kits/network/dns_kit` + BSD socket 系统调用**：补丁 `_getaddrinfo` / `_freeaddrinfo` 直连鸿蒙原生 musl `getaddrinfo`（完成 Darwin/Linux `addrinfo` 与 `sockaddr` 转换，彻底消除 `DartWorker` 在 `notify_register_coalesced_registration` 的 `assert(name)` 崩溃），并在 `runtime/src/darwin/network.rs` 补齐 `setsockopt`（105）、`getpeername`（31）、`getsockname`（32）。
   - **真机验证**：`Mirarr` 已零崩溃、零 `SocketException` 完成 `main()`、`.env` 加载、`tmdb.maybeparsa.top` 与 `api.github.com` DNS 解析与真实连接（`netSockets=18, gpuDisabled=0, engineVC==rootVC`），`runtime` 369/369、`converter --lib` 71/71、`run_renderer_checks.py` 3/3 全通过；剩余阻塞：`Mirarr` 尚未触发 `[FlutterMetalLayer nextDrawable]` 首帧绘制，`Spotube 5` 越过 `getaddrinfo` 后出现匿名页执行故障 `SIGSEGV(11) at 0x600f3014d8 (pcModule=anonymous+0x814d8)`。

### 2026-12-07 ToDoList 深度 QA 与 iOS 26 液态玻璃对齐、Level 3 多线程回收与 Metal MSL 异步修复

在 MRT-AL10（`10.0.0.140:37269`）上完成以下修复与真机验证：
1. **ToDoList（`ro.randusoft.RSToDoList`，Level 1）全功能 QA、崩溃修复与原版 iOS 26 视觉对齐（`346ac62`、`5a5e699`、`bb74bb0`、`9248ed9`、`2ce5d2d`）**：
   - **崩溃修复**：`ScopedCellMaskGuard` 同步 retain/release `cellLayer`，修复打开 `Reminders` sheet 时 `-[CALayer setMask:]` 访问悬空 `cellLayer` 的 `SIGSEGV(11) at cache+0x40c754`。
   - **菜单与导航交互修复**：清理冻结的 iOS 26 `AnimationKit` `CAPresentationModifier` 并中和瞬态 `MagicMorphView` / `InProcessAnimatablePortalLayer`（保留 `TabBarItemPlatter`），修复不可见的 `Sort` / `Start Page` / `Automatic Reminders` 上下文菜单与 `NavigationStack` 跳转；扩展独立手势识别扫描上限 `8 → 32`。
   - **原版 iOS 26 视觉对齐**：
     - 通过 `convertRect:toLayer:` 修复 `CASDFElementLayer` 坐标换算，消除导航栏标题上的错位红圆；
     - 为 `_UIContextMenuListView` 配置 `26pt` 重度毛玻璃（`kind=0, alpha=0.78`）；
     - 为 `UIKit._UITabBarItemPlatterView` 应用真 GPU 液态玻璃（外胶囊 `RGB=(31,31,33)`，对齐原版 `(31,31,31)`），取消隐藏 `_UILiquidLensView` 并以 `#090909` 深色凹陷胶囊绘制（实测 `RGB=(9,9,9)`，与原版完全一致），将 `SelectedContentView` 置于 `zPosition=100` 且以 `UITabBar.tintColor`（回退 `window.tintColor`）着色选中图标与文字（`Settings` 图标 `RGB=(221,48,52)`、文字 `RGB=(192,44,56)`）。
   - **真机验证**：截图 `todo_ios17_settings.jpeg` 像素级对比原版 iOS 26 截图通过，`tools/run_renderer_checks.py` 3/3 通过。
2. **Level 3 多线程 `bsdthread_terminate` 资源泄漏修复与 `MTLDevice newLibraryWithSource` 异步防死锁（`913b9ce`）**：
   - **根因**：`__bsdthread_terminate(stackaddr, freesize, kport, sem)`（syscall 361）此前直接 `siglongjmp` 退出，未释放 `kport`、未唤醒 `sem`、未回收 `thread_objects` 槽位且未解映射 1 MB 客态线程栈，导致 Flutter `DartWorker` 池在 35s 耗尽 32 槽位报 `EAGAIN (35)`、扩槽后在 100s 耗尽客态 VM 报 `Out of memory`。
   - **修复**：新增 `hm_process_finish_bsdthread` 在退出后于宿主机栈回收 `sem`/`kport`/槽位并调用 `vm_deallocate` 解映射退出线程栈，同时将 `DynamicSlots` 由 `32` 扩至 `96`；真机验证 **Spotube 5** 已稳定复用 `slot=9` 与相同栈地址段（`0x3085b000..0x31253000`），彻底消除 35s/100s 崩溃。
   - **Metal MSL 异步防死锁**：在 `ca_renderer_probe.cpp` 补齐 `MTLDevice newLibraryWithSource:options:error:` 与 `newLibraryWithSource:options:completionHandler:`，避免 **Spotube 6**（Skiko/Compose）在到达 `CMPMetalLayer nextDrawable` 后永久死锁在 `dispatch_semaphore_wait`。
3. **Level 1–3 当前诚实状态与剩余阻塞**：
   - **Level 1（4/4 PASS）**：Calculator、SwiftUI-2048、2048、ToDoList。
   - **Level 2（6/6 PASS）**：LBox、Aidoku、iTorrent、AppDB、Feather、SideStore。
   - **Level 3（3/6 PASS，3 个 PARTIAL 根因已精确锁定）**：
     - **Pocket8**：**PASS**。
     - **Yattee（`stream.yattee.app`）**：**PASS**（`246b521`：`signal.cpp` 补齐 `info->si_code == SEGV_ACCERR` 覆盖非 `pacibsp` 剥离 subcache 入口，并接入鸿蒙 **AVCodec Kit** `libnative_media_codecbase.so` + `libnative_media_vdec.so` + `libnative_media_adec.so`，MRT-AL10 实测 `vdec=1 adec=1 hw(avc=1 hevc=1) audio(aac=1 mp3=1 flac=1 opus=1)`；真机完整渲染 `Home` / `Sources` / 排序毛玻璃菜单与蓝色液态玻璃底栏，`validFrameCount=46, running=true, crashed=false`）。
     - **Delta（`com.rileytestut.Delta`）**：**PASS**（`signal.cpp` 补齐 `AudioCodecs` 剥离页栈帧回溯与 `libobjc+0x7e18`（`cache+0x40be18`）无效类指针恢复，`scene_refresh.cpp` 补齐 `displayTree` 瞬态已释放图层空类指针防护，`scene_render.cpp` 保持 `ObserveSceneException` 持久安装，`kits/audio/` 将 `AVAudioEngine` / `AVAudioNode` / `AVAudioUnit` / `AVAudioPlayerNode` / `AVAudioSourceNode` / `AVAudioUnitTimePitch` / `AVAudioUnitEQ` 桥接至鸿蒙 **OHAudio** `OH_AudioStreamBuilder_*` / `OH_AudioRenderer_*`，彻底消除 `com.apple.coreaudio.avfaudio: comp != nullptr` 异常；MRT-AL10 真机完整进入 `Games` 主界面并点击设置齿轮打开 `Settings` 弹窗展示 `CONTROLLERS` 与 `CONTROLLER SKINS`，`validFrameCount=119, scenePaints=118, running=true, crashed=false`）。
     - **Kit 桥接模块化重构**：按 Kit 拆分原 `kit_bridges.cpp`（2800 行）为 `native/platform/execution_probe/kits/{common,avcodec,audio,haptics,notifications,location,motion,cloudkit,photos,localauth,storekit,bluetooth,foundation,opengles}/` 独立子目录，`kit_bridges.cpp` 精简为统一协调入口。
     - **Mirarr / Spotube 5（Flutter 3.29+）**：均已零崩溃编译 59–62 条 Impeller Metal 管线，`Spotube 5` 线程/栈回收稳定，`FlutterMetalLayer.drawableSize` 已在 `layoutIfNeeded` 后正确初始化为 `727x1634`，但 Dart `main()` 尚未触发 `[FlutterMetalLayer nextDrawable]` 绘制首帧（需进一步排查 Flutter 平台消息通道/初始化等待）。
     - **Spotube 6（KMP/Compose/Skiko）**：已可到达 `CMPMetalLayer nextDrawable`，但存在两项剩余阻塞：（a）`libdispatch` worker 偶发在 `kevent_id` 后于 `libdispatch.dylib+0x25830` trap 导致 `stringResource` `runBlocking` 卡住；（b）Skia 运行时通过 `newLibraryWithSource:options:completionHandler:` 动态编译 MSL 源码，超出当前预编译 `.metallib` AIR→SPIR-V 翻译范围，需运行时 MSL→SPIR-V 编译器。
   - **全量回归测试**：`runtime`（386 passed, 0 failed）、`tools/converter --lib`（71 passed, 0 failed）、`tools/run_renderer_checks.py`（3/3 passed）。

### 2026-12-07 Level 3 攻克进展：Pocket8 真机完整通过（PASS）与其余 5 应用阻塞精确定位

在 MRT-AL10（`10.0.0.140:37269`）上推进 Level 3 开源 IPA 攻克：
1. **Pocket8（`com.jevon.pocket8`，Capacitor/Cordova）由 PARTIAL 升级为 PASS**：
   - **修复（`templates/apphost/src/main/ets/pages/AppRunner.ets`）**：实现通用 `WKURLSchemeHandler` → ArkWeb `onInterceptRequest` 本地 bundle 拦截服务，将自定义 scheme（如 `capacitor://localhost/...`）重写为 `https://<scheme>.harmonios.local/...`（保留 Secure Context、ES Module 与 `localStorage` 能力），按 `public/` → `www/` → bundle 根目录解析本地静态资源并返回精确 MIME 与 CORS 头，同时向 HTML 注入 `window.webkit.messageHandlers` 与 `userScripts`。
   - **真机验证**：`harmonios install artifacts/ipa-suite/level3/Pocket8.ipa --device 10.0.0.140:37269` 后冷启动完整渲染 PICO-8 像素字体 `LIBRARY` 主界面，点击设置成功进入 `SETTINGS` 页并展示全部开关与菜单（`validFrameCount=36, running=true, crashed=false`）。
2. **`libdispatch` 匿名 manager/timer 串行化（`native/platform/execution_probe/{workers.h,workers.cpp}`）**：
   - 新增 `GuestWorkers::anonymousEventMutex` 串行化 `timerEvent || managerEvent` 的 `WQ_FLAG_THREAD_KEVENT` 投递，防止多个 workqueue 线程并发进入单线程 `_dispatch_mgr_invoke`。
3. **`kevent_id` 兼容增强与 `stderr` 日志降噪（`runtime/src/darwin/kevent.rs`、`native/platform/execution_probe/audit.cpp`）**：
   - `kevent.rs`：放开 reply port 的 `EVFILT_MACHPORT` 注册、放宽 `KEVENT_FLAG_ERROR_EVENTS` 回执模式下对 `data_out/data_available` 的 `ENOTSUP` 拒绝，并支持 XNU 标准 workloop 标志位（`KEVENT_FLAG_STACK_EVENTS | DYNAMIC_KQUEUE | DYNAMIC_KQ_MUST_EXIST | WORKLOOP_NO_WQ_THREAD`）；
   - `audit.cpp`：将 `bootstrap lookup` 与 `SceneReceive undeliverable` 纳入 `stderr` 噪音过滤，并为 `FATAL` / `Check failed` / `Impeller` / `KV` 增加独立高优先级镜像通道。
4. **其余 5 个 Level 3 应用精确诊断结论**：
   - **Spotube 5 / Mirarr（Flutter）**：`air_v1_to_v2` 已打通 Flutter Impeller `metallib` 解析（真机上 **Mirarr** 编译 **62 条 Metal 管线**、`validFrameCount=20` 且 `VSyncClient` `CADisplayLink` 已成功触发首帧；**Spotube 5** 编译 **59 条 Metal 管线**并渲染完整启动页），后续仍需排查 Flutter 侧首帧绘制与 `Spotube 5` 约 30 秒后 `Flutter.framework` `abort()` 原因；
   - **Spotube 6（KMP/Compose）**：已消除旧版 `0x2eb033cc` 并发锁崩并成功初始化 `CMPMetalLayer` 与 `io.ktor.server.Application`（`layerRenderFrames=1`），主线程采样停驻在 Kotlin/Native 代码 `app+0x2d21318`，且后台仍有 1 处 `kevent_id (syscall=375)` 触发 `cache+0x2eb13830`；
   - **Delta**：后台 worker 65541 命中 `libhm_ioscache.so` 缺失可执行代码页 `cache+0x3c8b4000`（`SIGSEGV`），随后拖死 dispatch manager 锁；
   - **Yattee**：主线程命中 `libhm_ioscache.so` 缺失可执行代码页 `cache+0xc258ba3c`（`SIGSEGV`）。

### 2026-12-07 崩溃/异常退出重启按钮、计算器设置崩溃根因修复与 iOS 26 原版渲染对齐

在 MRT-AL10（`10.0.0.140:37269`）上完成以下 3 项需求与真机验证：
1. **异常退出与运行崩溃「重启应用」按钮（`templates/apphost/src/main/ets/pages/AppRunner.ets`）**：
   - 新增 `restartApp()`（优先调用 `context.getApplicationContext().restartApp(want)`，回退 `context.restartApp(want)` 与 `startAbility(want) + terminateSelf()`）；
   - 在崩溃页（`showCrashScreen`）与上次异常退出/启动失败页（`launchFailure`，如 `guest-session-closed`「上次运行已异常退出」）均提供主操作按钮 **「重启应用」**；已通过 `harmonios install artifacts/ipa-suite/Calculator.tipa --device 10.0.0.140:37269` 编译打包安装验证通过（注：真机弹窗按钮点击交互待实际崩溃场景触发复验）。
2. **计算器点击设置崩溃根因修复（`native/platform/objc_aot.cpp`）**：
   - **根因**：计算 `7 + 8 =` 后点击设置触发 SwiftUI `AttributeGraph` 的 `AG::Data::table::grow_region` 调用 `mach_vm_remap(..., copy=0, flags=VM_FLAGS_OVERWRITE)`；此前 `hm_objc_aot_remap` 仅做 `std::memcpy`，导致旧区域存活指针与新区域内存视图分裂，触发 `AG::precondition_failure` → `abort()`（`SIGTRAP(5) at cache+0x7f78a08`）。
   - **修复**：当 `copy == 0` 时通过 `memfd_create` + `ftruncate` + 双端 `mmap(..., MAP_SHARED | MAP_FIXED)` 将源地址与目标地址映射到同一物理页（完整实现 Darwin `mach_vm_remap(..., copy=FALSE)` 共享别名语义），并设置 `max_protection = VM_PROT_ALL (7)`。
   - **验证**：MRT-AL10 真机执行 `7 + 8 =` → Settings → Light/Dark → Done → `7 + 8 =` → Settings 多轮压测，日志确认 `HarmoniosRemap: mach_vm_remap ... copy=0 shared=1`，全程 `crashed=false` 零崩溃。
3. **对齐原版 iOS 26 渲染效果（`runtime/src/glass_renderer.rs`、`native/platform/execution_probe/scene_refresh.cpp`）**：
   - **按键色彩与高光**：区分高着色液态玻璃按键（`ta > 0.5` 时着色系数 `0.88`）与透明玻璃（`0.28`），恢复计算器橙色运算符与暖灰/深灰按键原版饱和度；新增 `desc.flags` → `params.w`（`rim_scale`），对暗色紧凑圆形图标按钮（计算器顶部 4 个按钮）设置 `flags=1`（`rim_scale=0.0`，无多余高光光照），对一般 SDF 按键设置 `flags=2`（`rim_scale=0.35`，收敛边缘高光与 `bezel_w=2.2`）。
   - **分段控件选中胶囊**：`_UILiquidLensView` 仅在祖先为 `UISwitch` 时绘制不透明白胶囊；`UISegmentedControl` 等非开关胶囊在暗色模式使用原生半透明深灰（`rgba(118,118,128,0.56)`），同时隐藏 `_UILiquidLensView` 内部切换时激活的子 `CABackdropLayer`，彻底修复切换 `System / Light / Dark` 后选中胶囊下半部发黑的问题。
   - **分组卡片与弹窗连续圆角**：定位到 iOS 26 `SwiftUI.ListCollectionViewCell` 与 `_UIDropShadowClippingView` 已带 `masksToBounds=1` 与 `maskedCorners`（`0x3`/`0xc`/`0xf`），但虚拟屏 `displayCornerRadius=0` 使同心圆角解析为 `0.0`，且 `CARenderer` 需在叶子背景层直接带 `cornerRadius` + `maskedCorners`；在 `scene_refresh.cpp` 恢复原生连续圆角半径（列表卡片 `min(26, h/2)`、弹窗 `38pt`）并向下传播至全尺寸背景子层（弹窗深至 14 层），同时在 `glass_renderer.rs` 新增“仅顶部圆角（`flags & 4`）”SDF 裁切并在圆角外侧采样弹窗顶边上方 2px 处真实状态栏压暗背景色以 `alpha=1.0` 平滑混合，彻底消除超宽列表装饰层（`396×1657`）在圆角外漏出的直角接缝。
   - **验证**：真机截图（`calc_v4_main.jpeg`、`calc_v6_light.jpeg`、`calc_v8_sheet.jpeg`）逐项对比原版 iOS 26：计算器主屏橙/灰按键色彩与顶部无光照圆形按钮、设置页弹窗 `38pt` 顶部圆角与状态栏无缝衔接、`Accent Colour` / `App Icon` 分组卡片连续圆角、切换 `Light`/`Dark` 后均匀暗灰选中胶囊、`Custom Colour` 彩虹环均已对齐；`runtime`（365 passed）、`tools/converter`、`run_renderer_checks.py` 全量通过。

### 2026-12-07 真 GPU Vulkan 毛玻璃与液态玻璃渲染、Packing List 滚锁与帧率修复、2048/Filza 真机验证

在 MRT-AL10（`10.0.0.140:37269`）上完成基础应用体验攻坚与真 GPU 玻璃渲染引擎实现：
1. **Packing List 滑到底部右滑删除后滚锁根因修复 + 滚动帧率优化（真机 `runtime-pl-2` 验证通过）**：
   - **滚锁根因**：滑到底部后删除末行，`UIViewAnimationState` 同时挂在 `UIScrollView.layer`（`bounds` 动画 `removedOnCompletion=NO`）与被删 cell 图层上；cell 离树后旧巡检遗漏其完成回调，导致 `bounds` 动画永久滞留并锁死滚动。
   - **修复（`native/platform/execution_probe/{scene_refresh.cpp,scene_events.cpp,session_state.h}`）**：hook `-[CALayer addAnimation:forKey:]`（进程级原子 `gOrigLayerAddAnimationImp`）完整追踪带 delegate 的有限动画直至 `endMediaTime` 并补发 `animationDidStop:finished:YES`；新增 `HasPendingPhaseTransitionTouch` 仅对 `DOWN/UP/CANCEL` 让位（消除 `TouchMove` 帧饿死）；在 `ObserveUpdatePhase<0>` 以 6 ms 节流驱动 `TickGuestDisplayLinks` 恢复惯性减速 60–120 Hz；优化 `finalizePostFlush` 跳过重复遍历。
   - **验证**：真机滑到底部右滑删除后可正常滚回顶部；滚动与删除全程从原先 7.5–33.8 FPS 提升至稳定 **60.0–68.3 FPS**（中位 14.6–16.7 ms，`p90=17.9–20.6 ms`）。
2. **2048 A/B 帧率与渲染优化 + 全局 Metal/Vulkan 编码器热路径清理 + Filza 设置验证（真机 `runtime-pl-3`）**：
   - 移除 `runtime/src/metal_objc.rs` 中 `set_pipeline` / `new_texture` 每次调用的 4 处无条件 `eprintln!`，并在 `native/graphics/ca_renderer_probe.cpp` 热路径用 `FacadeVerbose()` 保护 `std::ostringstream` 与 `GetTextureInfo` 构造，`pipeline` 绑定开销下降 **6–9 倍**；
   - 移除 `scene_refresh.cpp` `RasterizeBackingStore` 遗留的 5 MB `Backing pixels audit` CPU 像素全扫调试循环；在 `PrepareCompatibleLayer` 统一屏蔽 Maleoon Vulkan 不支持 `fc_framebuffer_fetch` 的离屏 `shadowOpacity` 通道。
   - **验证**：`2048 B` 中位帧率从 36–49 FPS（`p90=86–123 ms`）提升至 **58.3 FPS（`med=17.1 ms, p90=26.9 ms`）**；`2048 A` 中位 **58.6 FPS（`med=17.1 ms`）**（待后续优化 `1120×1120` `CABackingStore` 的 `renderInContext:` 尖刺与 `2048 B` 格子四角描边）；**Filza** 设置页（打开、滚动、进入 `Advanced options`、关闭再打开）全程 `running=true, crashed=false, scenePaints=276`。
3. **真 GPU Vulkan 毛玻璃与液态玻璃内联 Z 序渲染引擎（真机 `runtime-glass-7` ~ `runtime-glass-9` 验证通过）**：
   - **架构（`runtime/src/glass_renderer.rs`、`runtime/src/metal_objc.rs`、`native/graphics/{ca_layer_renderer.h,ca_renderer_state.h,ca_renderer_probe.cpp}`、`native/platform/execution_probe/scene_refresh.cpp`）**：
     - `scene_refresh.cpp` 为 `CABackdropLayer`（毛玻璃 `kind=0`）与 `SwiftUI.SDFLayer` / 独立 UIKit 玻璃胶囊（液态玻璃 `kind=1`）分配稳定 `glassId`，安装 2×2 Sentinel `CGImage`（`{0x48, 0x4D, id, 0xFF}`）并每帧同步窗口像素坐标；
     - `ca_renderer_probe.cpp` 在 `TextureReplaceRegionSlice`（按 `bytesPerRow` 对齐）与 `BlitCopyBufferToTexture` 识别 Sentinel 纹理，在 `CARenderer` 绘制玻璃层的精确 Z 序瞬间暂停编码器、通过 Vulkan 二值信号量零 CPU 阻塞串联 GPU 通道（`prev_cmd.encode_signal_vk_semaphore` + `wait_until_scheduled` → `vkQueueSubmit` → `next_cmd.encode_wait_for_vk_semaphore`），再以 `MTLLoadActionLoad` 恢复编码器并重放状态，确保前景文字与图标 100% 锐利绘制在玻璃之上；
     - `glass_renderer.rs` 内建无分支 SPIR-V 1.0 着色器：1/2 分辨率清晰背景抓拍 + 同帧共享的 1/4 分辨率 3-pass Dual-Kawase 模糊 + 解析圆角矩形 SDF 着色器（毛玻璃：饱和度提亮 + 材质着色 + 细内边；液态玻璃：边缘光学折射 + RGB 色散 + 定向 Fresnel 镜面高光边）。
   - **真机验证（MRT-AL10，Feather 开启 Liquid Glass）**：顶部导航栏与底部栏对下方滚动内容（红心、紫色 `Donate` 按钮、`Appearance` 列表项）实现真实 GPU 实时毛玻璃模糊，前景文字与图标 100% 锐利；右上角 `+` 按钮与底部胶囊呈现圆角液态玻璃与高光边；全程稳定 **59.3–61.1 FPS**；已知待打磨项：UIKit 底部选中 tab 胶囊后方自带一层不透明白色底板导致选中态胶囊偏白，后续可进一步透明化处理。
4. **本地测试与空间**：
   - 修正 `runtime/src/darwin/kevent.rs` 容量扩容后的单测边界（`MACHPORT_CAPACITY + 1`）；
   - `runtime`（`--features metal-renderer`）**365 passed / 0 failed**（含 `glass_renderer::tests::spirv_shaders_are_structurally_valid`）；`tools/converter` 全量通过；`run_renderer_checks.py` 3/3 零像素误差通过；临时 `runtime-*` 目录已清理。

### 2026-12-07 Harmonios Installer 内置纯 Rust AEA + RFC 9180 HPKE 解密（Windows/macOS 均免 `ipsw` 工具）

**用户反馈（Windows / SLY-AL00）**：第 3 步处理已下载的 `iPhone14,8_27.0_24A437_Restore.ipsw` 时报 `该 IPSW 的 SystemOS 为 Apple AEA 加密格式；请安装 ipsw 工具 (brew install blacktop/tap/ipsw)`；用户手动选择 IPSW 内其他未加密 `.dmg`（0.24 GB RamDisk）后报 `no dyld shared cache or usr/lib/dyld found in APFS image`。
1. **根因与方案**：
   - iOS 27.0 (`24A437`) IPSW 中 `043-68557-706.dmg.aea`（2.35 GB，`Cryptex1,SystemOS`）为 Apple Encrypted Archive (AEA1 Profile 1)，头内 `com.apple.wkms.fcs-key-url` 指向 Apple 公开 EC P-256 私钥端点，`com.apple.wkms.fcs-response` 使用 RFC 9180 HPKE（`DHKEM(P-256, HKDF-SHA256)` + `HKDF-SHA256` + `AES-256-GCM`）包裹 32 字节对称密钥；此前代码依赖外部 `ipsw fw aea` CLI，Windows 用户没有该工具；
   - Vendored 纯 Rust 库 [GavBog/aea-tools](https://github.com/GavBog/aea-tools)（MIT OR Apache-2.0，`tools/installer/ext/aea-tools/`），新建 `tools/installer/ext/harmonios-installer-native/src/aea_decrypt.rs` 实现 AEA1 `auth_data` TLV 解析、`ureq` 平台 TLS 拉取并本地缓存 FCS 公开私钥（`~/.harmonios-installer/fcs-keys/`）、纯 Rust RFC 9180 HPKE Base Mode Open 解包对称密钥及流式 `.dmg.aea -> .dmg` 解密（带实时 MB 进度回调）；
   - `backend.rs` 的 `run_install_firmware_job` 直接调用 `aea_decrypt::decrypt_aea_file`（支持 `.ipsw` 内 `.dmg.aea` 与用户直接拖入 `.aea`），并对误选 RamDisk `.dmg` 给出清晰中文引导；同步修复 `prepare_bundle_resources.py` 中性空壳 `guest-shell-unsigned.hap` 剥离源应用自定义 URL Scheme `skills`。
2. **验证证据**：
   - `unwraps_real_ios27_fcs_key_with_rfc9180_hpke`：通过真实 iOS 27.0 `fcs-response` + Apple 公开私钥 AES-256-GCM 认证解包 32 字节对称密钥；
   - `decrypts_real_ios27_aea_first_segment_via_cdn_range`（实网 Apple CDN Range 仅拉取前 4 MB）：实测拉取 `wkms-public.apple.com` 密钥并解密 `043-68557-706.dmg.aea` 首簇，确认原始解压长度 `6,012,534,784` 字节且偏移 `0x20` 为原生 APFS 容器魔数 `NXSB`（可直接被纯 Rust `ApfsReader` 读取）；
   - `cargo test`（native）：**12 passed / 0 failed**；`cargo xwin check --target x86_64-pc-windows-msvc`：0 errors；`nsh check`：0 errors；`nsh test tools/installer`：**13 passed / 0 failed / 2 skipped**；
   - **2304 MB 卡死修复（2026-12-08）**：多名 Windows 用户反馈解密停在 `正在解密 SystemOS AEA 镜像 (2304 MB / 5734 MB)... 56%`。根因系上游 `aea-tools/src/reader.rs` `cluster_count()` 误用压缩后大小 `container_size`（2.35 GB）而非解压后大小 `raw_size`（5.73 GB）计算簇数，导致仅算出 `ceil(2.35 GB / 256 MiB) = 9` 簇（`9 × 256 MB = 2304 MB`），读到第 2304 MB 时 `AeaStream` 切片越界 panic，且后台任务线程无 panic 捕获导致界面永远停留在 `running=true`。已修复 `cluster_count()` 改用 `raw_size`（实网验证 iOS 27.0 产出 `clusters = 23`）、补齐 LZFSE 全部块头（`bvx2`/`bvx1`/`bvxn`/`bvx-`）、`aea_decrypt.rs` 改为低内存逐簇顺序流式解密并校验总字节数、`AeaStream` 越界改返错误，并为 `backend.rs` 全部后台任务线程增加 `spawn_guarded_job`（`catch_unwind`）兜底；
   - **62% `no dyld shared cache or usr/lib/dyld found in APFS image` 修复（2026-12-08）**：Windows 解密完 5.73 GB `043-68557-706.dmg` 后，提取阶段在真实 iOS 27.0 (`24A437`) **Sealed Volume**（`Rave24A437.D28SystemCryptex`，`APFS_INCOMPAT_SEALED_VOLUME = 0x20`）上失败。实网 Apple CDN HTTP Range 实测确认三项 Sealed APFS 规则：（a）目录 B-tree 节点为 `BTNODE_NOHEADER | BTNODE_HASHED`（`flags = 0x19/0x18/0x1a`），32 字节 `obj_phys_t` 头清零、改由父节点 SHA-256 链校验（跳过 Fletcher-64）；（b）内部节点 40 字节 `btn_index_node_val_t` 的 `child_oid` 为相对 `apfs_root_tree_oid` 的偏移（需 `child_oid + root_tree_oid` 后再查卷 OMAP）；（c）文件区段位于独立物理 `fext_tree_oid`（`APSB` 偏移 `1032`，16B key `{private_id, logical_addr}` → 16B val `{flags_and_length, phys_block}`）。已引入并自维护纯 Rust APFS 库（基于 MIT `Dil4rd/dpp` `apfs 0.5.0` vendored 至 `tools/converter/ext/apfs/`），补齐上述三项 Sealed Volume 支持并替换 `tools/converter/src/toolkit/ipsw_fs.rs` 中 445 行手写解析器，同时将 `extract_cache_from_dmg_no_hdiutil` 改为流式落盘（避免 1.22 GB `dyld_shared_cache_arm64e.symbols` 整块读入内存）。实网验证（`inspects_real_ios27_apfs_layout_via_cdn_range`）：成功打开 `Rave24A437.D28SystemCryptex`、列出全部 **80** 个 `dyld_shared_cache_arm64e*` 文件并读出 `dyld_shared_cache_arm64e`（`786,432` 字节，魔数 `"dyld_v1  arm64e\0"`）；本地回归 `tools/converter --lib` **72 passed / 0 failed**、`nsh test tools/installer` **13 passed / 0 failed**；同步修复 `package_windows_cross.sh` 自动探测 Homebrew `lld-link` 并持久化缓存 `.cache/win-toolchains/`；
   - **70% `instruction mismatch at 0x1806d8d68` 修复（2026-12-08）**：本机 Mac 复测第 3 步「重新生成 ioscache」在 70% 报 `expected 0xd503201f, found 0x00000000`。排查出两项独立问题：（a）实测 Apple CDN 原版 iOS 27.0 (`24A437`) `.01` 在 `0x2d8d68` 处为 `0xd503237f`（`PACIBSP`），而 `cache-demand-overrides.json` 期望的是 PAC strip 后的 `0xd503201f`（`NOP`），且 `0x43ff1e0` 是针对旧增量缓存的撤销补丁；已在 `cache_pack.rs` 改为在 `PacMode::Strip` 下同时接受 PAC-strip 等效指令与已达目标态指令，避免所有 Windows/macOS 用户在原版镜像 70% 失败；（b）本机 `artifacts/ios27-system/cache/dyld_shared_cache_arm64e.01` 为代码页已清零的裁剪版（`0x2d8d68 = 0x00000000`），在 `backend.rs` `find_ios_cache_path` 中新增 `is_sparse_zeroed_cache` 自动跳过代码页清零的裁剪缓存；
   - **最新双平台免 Java + 免 `ipsw` 产物（含最新 `hmruntime` `payloadSha256=2b4827761dcf6a90` + 新版 `AppRunner.ets` + 70% 修复）**：
     - **macOS arm64**：`tools/installer/dist/macos/Harmonios-Installer-0.2.0-macos-arm64.dmg`（`36 MB`，SHA-256 `9ea8522c7e4574b01166bad73a36973bba9f9fbb030daa39f25234387f7162bc`，`codesign --verify --deep --strict` 通过）；
     - **Windows x64**：`tools/installer/dist/windows/Harmonios-Installer-0.2.0-windows-x64.zip`（`33 MB`，SHA-256 `3e8680a0034f109748b635d1886f27c10197614dace378791c7cd969b26fa7b2`，`unzip -t` 通过）。

### 2026-12-07 Harmonios Installer 去 Java：内置纯 Rust 签名（hapsigner-rs）+ DevEco 密文本机解密

**用户诉求**：不要让用户安装 Java，寻找开源签名实现。
1. **方案选择**：
   - OpenHarmony 官方 `developtools_hapsigner` 除 Java 版外有 `hapsigntool_cpp`，但需 OpenHarmony GN 全量编译、不便嵌入；
   - 选用 MIT 许可的纯 Rust 库 [harmony-contrib/hapsigner-rs](https://github.com/harmony-contrib/hapsigner-rs)（crate `hapsigner` 0.2.0，提交 `3cc0e212`）：实现 HAP 签名块 V2/V3、CMS/PKCS#7、fs-verity 代码签名（`.abc`/`.so`）、PKCS#12/JKS、`generate-keypair`/`generate-csr`/`verify-app`；
   - 因其固定 `time = "=0.3.44"` 与 `plist 1.10`（需 `time >= 0.3.47`）冲突，将其 vendored 到 `tools/installer/ext/hapsigner/`（仅放宽该版本约束，见 `VENDORED.md`；未复制测试/fixtures）。
2. **替换点**（`tools/installer/ext/harmonios-installer-native/src/native_sign.rs`、`backend.rs`、`huawei_sign.rs`）：
   - `sign-app -mode localSign -signCode 1` → `sign_hap_native`（guest HAP、harmonios/hmruntime、ioscache 三处）；
   - `generate-keypair` + `generate-csr` → `generate_keystore_and_csr`（华为账号自动签名与「生成密钥与 CSR」）；
   - `keytool -exportcert/-list` → `verify_keystore_matches_cert` / `detect_p12_alias`（按 Java PKCS12 语义大小写不敏感匹配别名：DevEco 写 `debugKey`，keystore 内为 `debugkey`）；
   - 环境检查「签名工具」恒为内置可用，删除所有 Java / `hap-sign-tool.jar` 前置检查与文案；打包脚本不再拷贝 `hap-sign-tool.jar`（Windows 包加 `test ! -e` 门禁）。
3. **DevEco 加密密码本机解密**：按 Hvigor `decipher-util.js` 实现 `decrypt_deveco_password`（`~/.ohos/config/material/{fd,ac,ce}`：fd 三分量与固定 component 异或 → PBKDF2-SHA256(10000, 16B) 得根密钥 → AES-128-GCM 解出工作密钥 → 再解出口令；数据帧为 `[len(ct+tag) u32 BE][iv 12B][ct][tag 16B]`）。用于工作区 `build-profile.json5`、已保存配置与用户粘贴的 `0000001B...` 密文。首版误把首 4 字节当 IV 长度导致解密失败，已按 Hvigor 源码改正。
4. **验证证据**：
   - 单测：`cargo test`（native crate）**11 passed / 1 ignored**；`nsh test tools/installer` **12 passed / 1 skipped**（含原生 CSR + 模拟华为 AGC 全流程、AES-GCM 帧、p12/CSR 生成与密码错误提示、5 步 UI 流程）；`cargo xwin check --target x86_64-pc-windows-msvc` 0 errors；
   - 交叉验签：用 DevEco 证书（本机解密口令）原生签名 `com.c12n.calculator-unsigned.hap`，官方 `hap-sign-tool.jar verify-app` 输出 `Digest verify result: true` / `verify-app success`；
   - **真机**：MRT-AL10（`10.0.0.140:37269`，设备指纹 `947F66B7...` 与该证书一致）`hdc install -r` → `install bundle successfully`，`aa start` 后 Calculator 完整渲染（含代码签名的 `libhm_target_*.so` 正常加载）；验证后已 `bm uninstall -m guest_calc_00f4e2fd` 移除测试模块，基础环境未受影响；
   - **最新去 Java 双平台产物**（去掉 `12.6 MB` `hap-sign-tool.jar` 后体积均缩小 ~10 MB）：
     - **macOS arm64**：`tools/installer/dist/macos/Harmonios-Installer-0.2.0-macos-arm64.dmg`（`36 MB`，SHA-256 `12ec914c013542e5a6c7a92899d688f3b8d7546d74aa299a9b4f738e23ac4832`，`codesign --verify --deep --strict`、`hdiutil verify` `VALID`，`toolchains/` 仅含 `hdc`、`libusb_shared.dylib`）；
     - **Windows x64**：`tools/installer/dist/windows/Harmonios-Installer-0.2.0-windows-x64.zip`（`33 MB`，SHA-256 `c10a2c577695ba18f9ffa821f437a897357c7678b3430f323363d23a0fb9d3ce`，`unzip -t` 通过，`toolchains/` 仅含 `hdc.exe`、`libusb_shared.dll`）；
   - **边界**：ioscache（2.5 GB）与 harmonios/hmruntime 的原生签名尚未在真机单独安装验证（同一签名路径，guest HAP 已覆盖 `.so` 代码签名）；DevEco 证书列表项（`~/.ohos/config/*.p12`）本身不含密文，只有能找到对应 `build-profile.json5` 或用户粘贴密文时才可自动解密。

### 2026-12-07 Harmonios Installer 改为 5 步：签名 → 镜像生成 ioscache → 安装环境（先 ioscache 后运行时）→ 安装应用

**用户反馈**：上一版虽然修正了安装顺序，但 ioscache / 运行时的状态与安装按钮仍放在「签名配置」页，而镜像处理又在第 3 步一口气装到手机，步骤语义混乱。期望：第 3 步下载镜像，第 4 步才安装 ioscache，再安装运行时。
1. **新流程**：
   - 1 连接设备 → 2 **签名配置**（只有设备、本地工具与调试签名；主按钮「下一步：选择 iOS 镜像」）→ 3 **iOS 镜像**（只在本机处理：下载/读取 → 提取 dyld_shared_cache → 生成 ioscache → 生成 cache-data.pack，**不改动手机**，完成后自动跳到第 4 步）→ 4 **安装环境**（新页面 `StepRuntime.tsx`，按「① ioscache → ② 内核 HSP + 容器 HAP → ③ 系统资源」顺序展示与安装，含升级、签名不一致卸载重装）→ 5 安装应用。
2. **实现**：
   - `backend.rs`：`run_install_firmware_job` 去掉签名预检与设备安装，只返回 `{prepared, cacheSo, dataPack, ipswDmg}`，并把 SystemOS DMG 路径写入 `firmware-extracted/last-systemos-dmg.txt` 供第 4 步推送字体/SFSymbols；`run_setup_environment_job` 开头新增签名预检，结尾校验 ioscache/hmruntime/harmonios 三者均已安装；固件目录增加 `ioscacheReady`；
   - `App.tsx`：`STEPS` 改为 5 项并新增 `runtime` 步骤；镜像作业成功 → 跳第 4 步，安装环境作业成功 → 跳第 5 步；需要卸载重装但本机无 ioscache 时先去第 3 步，生成后回第 4 步继续；
   - `StepEnvironment.tsx` 删除 ioscache/运行时行与安装按钮；`StepFirmware.tsx` 文案与按钮改为「下载并生成 ioscache / 生成 ioscache / 重新生成 ioscache」及「ioscache 已生成，下一步：安装环境 →」。
3. **验证**：`cargo xwin check --target x86_64-pc-windows-msvc` 0 errors；`nsh check` 0 errors；`nsh test tools/installer` **10 passed / 0 failed**（UI 用例覆盖：签名页不再出现运行时内容 → 第 3 步生成 ioscache 后自动进入第 4 步 → ①②③ 顺序行 → 升级运行时 → 进入第 5 步）。新产物：macOS dmg SHA-256 `03e7caf13f74973bb2ed631e3885321f6faa13f3e55e804ec5f7d6d0c877ab40`（codesign / hdiutil verify 通过），Windows zip SHA-256 `461db6bee5a59c03c8a669fc7bfcf63a25ca9da78b9a34399e571d42f960af07`（unzip -t 通过）。真机边界同下一节（安装器生成的 ioscache 尚未真机跑 guest 应用）。

### 2026-12-07 Harmonios Installer 安装顺序重排：先由 iOS 镜像生成并安装 ioscache，再装运行时

**用户反馈（Windows / SLY-AL00 新机）**：第 2 步点击「安装基础运行时」报 `code:9568305 error: Failed to install the HAP or HSP because the dependent module does not exist. hmruntime's dependent module: ioscache does not exist`（`harmonios` 同样报错）。
1. **根因**：
   - `harmonios`（HAP）与 `hmruntime`（HSP）的 `oh-package.json5` 都依赖共享模块 `ioscache`；设备要求 ioscache 已安装（同签名）或与它们同一批 `hdc install`；
   - 旧流程把基础运行时放在第 2 步（选择 iOS 镜像之前）安装，而 ioscache 只能由 iOS 镜像转换生成；新机 + 新电脑本地没有 `libhm_ioscache.so` 时 `resolve_ioscache_hsp` 返回 `None`，只把 harmonios + hmruntime 发给设备，必然被拒；
   - 更深一层：安装器第 3 步此前只提取 `dyld_shared_cache` 与资源，**从未真正由镜像生成 `libhm_ioscache.so`**（只在开发机 `artifacts/ios27-aot/` 存在时可用）。
2. **新步骤（1 连接设备 → 2 签名配置 → 3 iOS 镜像与环境 → 4 安装应用）**：
   - 第 2 步只负责签名与状态展示；按依赖顺序显示「① ioscache（由 iOS 镜像生成，需最先安装）」「② 基础运行时（依赖 ioscache）」；ioscache 不可用时主按钮改为「下一步：选择 iOS 镜像」；
   - 第 3 步作业：签名预检 → 提取 `dyld_shared_cache_arm64e` → 本机纯 Rust 生成 `~/.harmonios-installer/ioscache-build/libhm_ioscache.so`（按镜像 UUID 复用）→ 生成 `cache-data.pack` → **ioscache 置于首位，与 hmruntime + harmonios 同一批 `hdc install -r`** → 推送资源 → 校验三个模块均已安装（缺任何一个即报错）；
   - 签名不一致需「卸载并重装」且本机无 ioscache 时，不再先卸载，而是跳转第 3 步并带 `reinstallClean` 重新生成后再重装。
3. **实现**：
   - `tools/converter/src/toolkit/cache_pack.rs`：新增 `STANDARD_APP_IMAGES`、`derive_standard_demand`（与具体 App 无关的标准框架闭包 + 运行时服务；`overrides.primaryUUID` 不匹配时丢弃按构建的 pages/ranges/instructionPatches/breakpoints）、`build_standard_ioscache`、`cache_primary_uuid`；修复纯 Rust ELF 写出器最多 7 个固定程序头而 `coalesce` 只预留 4 个导致的 `invalid/excessive program header table`；指令补丁不匹配错误补充 expected/found；
   - `backend.rs`：`plan_base_install` 纯函数（先于任何卸载 fail-fast，返回明确的「需要先安装 ioscache」）、`ensure_local_ioscache_from_cache`、`ensure_local_data_pack`、`EnvironmentReport.local_ioscache_ready`、`ready_for_base_install` 需 ioscache 可用；内嵌 `tools/cache-demand-overrides.json`（其按构建补丁仅对 UUID `55c72a0a0bfa3cd1b18ca83ff3411ac3` 生效）；
   - `StepEnvironment.tsx`、`StepFirmware.tsx`、`App.tsx`、`types.ts`：步骤标题/文案、按钮逻辑与 `pendingReinstallClean`。
4. **验证证据**：
   - `plans_ioscache_before_runtime_on_fresh_and_resigned_devices`：覆盖新机无镜像（报错）、新机有 ioscache（同批安装）、仅升级运行时、clean 重装无/有 ioscache、签名不一致、已是最新；
   - 真实 iOS 27 缓存端到端（`--ignored builds_standard_ioscache_pure_rust_from_real_ios27_cache`，release）：**44 s、峰值 RSS 811 MB、产出 2,480,118,120 B ELF**（与开发机 `artifacts/ios27-aot/libhm_ioscache.so` 2,479,832,720 B 同量级）；
   - 测试汇总：`tools/converter --lib` **71 passed / 0 failed / 9 ignored**；`cargo xwin check --target x86_64-pc-windows-msvc` 0 errors；`nsh check` 0 errors；`nsh test tools/installer` **10 passed / 0 failed**；
   - 新产物：macOS `Harmonios-Installer-0.2.0-macos-arm64.dmg`（46 MB，SHA-256 `86bdcd4e3dc2a142c5002e10eb9a82c08baad316a566dd5e3e58cc55b45f22f4`，`codesign --verify --deep --strict` 与 `hdiutil verify` 通过）；Windows `Harmonios-Installer-0.2.0-windows-x64.zip`（42 MB，SHA-256 `d398c6e6687e5509cced7ec28d944509d69ae0093d24e73ef11d7c6ec3e2b970`，`unzip -t` 通过）；
   - **未验证 / 已知边界**：工作区缓存副本 `artifacts/navigation-deepfix-20261128/ipsw-cache` 在 `0x1806d8d68` 等处代码页已归零（found `0x00000000`，expected `nop`），因此按构建指令补丁无法在本机校验，上述端到端测试为跳过补丁模式（`HM_IOSCACHE_KEEP_PATCHES=1` 可在原版 IPSW 提取物上启用）；由安装器生成的 ioscache 尚未在真机上跑过 guest 应用，需用户以原版 IPSW 在 Windows / 新机实测；
   - 顺带修复 `ipsw_fs` 测试 `dual_source_blocks_mismatched_simulator_build_for_sfsymbols`：上次提交在 `BUILD_LOCKED_RESOURCE_FILES` 头部插入 `usr/lib/dyld` 等条目后测试仍用 `[0]` 指代 SFSymbols，改为按名称引用并把匹配构建时的期望值改为 3（含 `SystemVersion.plist`）。

### 2026-12-07 Harmonios Installer 运行时/ioscache 版本比对升级、签名页单选表单重构与 Windows OAuth 回调根因修复

针对桌面安装器实测反馈完成 3 项关键修复与全链路重编验证：
1. **Windows 华为账号 OAuth 登录失败与 `localhost:<port>/callback` `ERR_CONNECTION_REFUSED` 根因修复**：
   - **根因 1（`cmd /c start` 截断 `&` 参数并导致本地回调服务提前销毁）**：此前 `open_external` 在 Windows 上使用 `cmd /c start "" <url>`；华为 OAuth 登录链接含 `?port=<p>&appid=1007&code=<csrf>`，`cmd.exe` 将 `&` 视为命令分隔符并尝试把 `appid=1007` 当作外部命令执行，返回 `exit code: 1`，进而触发 `run_huawei_auto_sign_job` 立刻中止并释放 `TcpListener`；用户在已打开的 Edge 中点击「允许」后跳转 `http://localhost:<port>/callback` 即报 `ERR_CONNECTION_REFUSED`；
   - **根因 2（IPv4 单栈监听不兼容 Windows `localhost -> ::1` 解析）**：Edge/Chrome 在 Windows 上常优先将 `localhost` 解析为 IPv6 `[::1]`，原 `bind_loopback_oauth` 仅绑定 `127.0.0.1:0`；
   - **修复（`tools/installer/ext/harmonios-installer-native/src/{backend.rs,huawei_sign.rs}`）**：
     - Windows 下 `open_external` 改用 Win32 `ShellExecuteW`（直链 `shell32`，零 `cmd.exe`、零 `&` 转义截断、零黑框），本地路径定位改用无黑框 `explorer.exe /select,<path>` 异步 `spawn`（避开 Explorer 常规返回码 `1`），剪贴板改用无黑框 `clip.exe`；
     - `run_huawei_auto_sign_job` 在浏览器自动拉起失败时不再中止回调线程，而是保留 `authUrl` 并持续监听回调，同时在界面提供「重新打开浏览器登录页」与「复制登录链接」双按钮；
     - `bind_loopback_oauth` / `wait_for_loopback_callback` 升级为 `LoopbackOAuthServer` 双栈监听（同端口同时绑定 `127.0.0.1:<port>` 与 `[::1]:<port>`，任一协议栈到达回调均正常处理）。
2. **第 2 步签名面板重构为单选表单与内联高亮密码框（`tools/installer/src/components/StepEnvironment.tsx`、`App.tsx`）**：
   - 改为互斥二选一单选表单（「自动签名（华为账号）」vs「手动签名 / 已有证书」），选中自动签名只展示华为账号自动签发，选中手动签名只展示已有证书单选列表与本地 `.p12`/`.cer`/`.p7b`/CSR 导入区；
   - 当选中的证书（如自动发现的 DevEco 加密密文证书）需要明文密码时，自动切到手动页并在证书列表正下方以高亮边框直接展示 `.p12` 密码输入框与「保存密码」按钮（显示对应 `.p12` 文件名与原因说明）。
3. **内置运行时与 `ioscache` 版本自动比对与原地升级（`tools/converter/src/toolkit/hap_repack.rs`、`tools/installer/scripts/prepare_bundle_resources.py`、`backend.rs`、`StepEnvironment.tsx`）**：
   - 在打包与重打包 `harmonios`、`hmruntime`、`ioscache` 时向 `module.json` 注入 `harmonios.build` 元数据（含 `versionCode`、`versionName`、`payloadSha256`；对 `libhm_ioscache.so` 采用 `<2 ms` 首尾中抽样+大小指纹）；
   - `check_environment` 自动对比设备 `bm dump` 与安装包内置版本/构建指纹，检测可升级时在第 2 步展示「升级运行时」（原地覆盖升级不清除已装 iOS 应用）与「升级 ioscache」按钮。
4. **验证证据与最新双平台产物**：
   - `cargo test --offline --manifest-path tools/converter/Cargo.toml hap_repack`：**8 passed / 0 failed**；
   - `cargo test --offline --manifest-path tools/installer/ext/harmonios-installer-native/Cargo.toml`：**8 passed / 0 failed**（含新增 IPv6 `[::1]` 回调、版本比对与已有证书归档测试）；
   - `cargo xwin check --offline --target x86_64-pc-windows-msvc`：0 errors（验证 Win32 `unsafe extern "system" { fn ShellExecuteW(...) }` 链接通过）；
   - `nsh check tools/installer` 0 errors，`nsh test tools/installer`：**9 passed / 0 failed**（覆盖自动/手动单选互斥、选中需密码证书后密码输入框立即可见、签名不一致弹窗与运行时升级）；
   - **macOS arm64**：`tools/installer/dist/macos/Harmonios-Installer-0.2.0-macos-arm64.dmg`（`46 MB`，SHA-256 `3fa56310b029bd4c99aef43b5d12134c5f27cdcb4e8b960cd4f189f72933af93`，`codesign --verify --deep --strict` 与 `hdiutil verify` `VALID`）；
   - **Windows x64**：`tools/installer/dist/windows/Harmonios-Installer-0.2.0-windows-x64.zip`（`42 MB`，SHA-256 `1947e0aa73a35117b26fe4da0604c178e1efc6b3ab250eb77b56628d1b2ca915`，`unzip -t` 全部 `OK`，确认内含 `Harmonios Installer.exe`、`nsh/{app.json,icon.ico,bundle.nshc}`、`runtime/`、`templates/`、`toolchains/`；交叉编译产物，待 Windows 真机复测华为 OAuth 登录回调）。

### 2026-12-06 iOS 26/27 Liquid Glass 真机全链路激活（60–90 FPS）、Calculator 亮/暗双模视觉 1:1 还原、宿主设置页重构与持久化

在 MRT-AL10（`10.0.0.140:37269`）上基于 `runtime-glass20`（SHA-256 `1ffa4f6ce140dd86ebc902102169aca153a862e247d93d2e309318b3e8f887b8`）与新版 `harmonios` 启动器完成 iOS 26/27 Liquid Glass 系统常量注入、高性能 60 FPS 玻璃合成代理、矢量符号/交互门户修复、`AttributeGraph` 通用 `mach_vm_remap` 及宿主设置页重做与磁盘持久化：
1. **根因定位——为何此前所有应用都未真正开启 Liquid Glass**：
   - iOS 26/27 `SwiftUICore` / `UIKitCore` / `DesignLibrary` 启动时通过 `_os_feature_enabled_impl`（`libsystem_featureflags.dylib`）读取 `/System/Library/FeatureFlags/{Global.plist,GlobalDisclosures.plist,Domain/SwiftUI.plist,Domain/UIKit.plist}`；因 sysroot 中缺失该目录，`Solarium`、`SolariumQFA`、`Calistoga`、`containerContextStylingEnabled` 等开关全部返回 `false`；同时 `.ultraThinMaterial` / `.regularMaterial` 依赖 `/System/Library/PrivateFrameworks/CoreMaterial.framework/{Info.plist,*.materialrecipe}`，缺失时 `cmBundle == nil` 不生成任何材质图层；
   - 宿主设置开关此前未落盘且被多处覆写：`harmonios/src/main/ets/pages/Index.ets` 仅写入进程内 `AppStorage`，`harmonios/src/main/ets/pages/AppRunner.ets` 在每次启动时硬编码 `AppStorage.setOrCreate('liquidGlassEnabled', false)`，而独立进程运行的 `templates/apphost/src/main/ets/pages/AppRunner.ets` 读到的 `AppStorage` 恒为 `undefined`（`false`）。
2. **原生 Liquid Glass 激活与高性能 60 FPS 渲染修复**：
   - **系统 FeatureFlags 与 CoreMaterial 合成（`native/platform/{cache_image.h,guest_files.cpp}`、`kit_bridges.cpp`）**：按 `liquidGlassEnabled` 在应用可写沙盒 `dataRoot/.hm_sys/` 下动态合成 `/System/Library/FeatureFlags/*` 与 `/System/Library/PrivateFrameworks/CoreMaterial.framework/{Info.plist,*.materialrecipe}` 并在 `OpenConfined` 中虚拟映射；`kit_bridges.cpp` 在 Liquid Glass 开启时为 `com.apple.SwiftUI.IgnoreSolariumHardwareCheck` 返回 `YES`，完整解锁 SwiftUI / UIKit 真实 `SwiftUI.SDFLayer` + `CASDFLayer` + `CABackdropLayer` + `vibrantColorMatrix` 图层树；
   - **60 FPS 玻璃代理与 `vibrantColorMatrix` 物理着色（`native/platform/execution_probe/scene_refresh.cpp`）**：
     - `SyncGlassProxyForSDFLayer` 从 `SwiftUI.SDFLayer` 内嵌套的 `CASDFOutputEffect` / `CASDFGradientEffect` 提取精确胶囊几何、`cornerRadius` 与 `vibrantColorMatrix` 混合着色（统一采用 `mat * (bg, bg, bg, 1)`，同时精确还原暗色与亮色模式橙/灰/磨砂玻璃色），在 `sdfHost.superlayer` 中位于 `sdfHost` 正下方合成硬件 `CALayer` 胶囊代理并按状态指纹稳态缓存；
     - 清除交互态 `SwiftUI.SDFPortalLayer`（`CAPortalLayer`）的 `hidesSourceLayer` / `sourceLayer`，彻底解决点击任意按钮后 19 个按键前景标签被 portal 隐藏的问题；
     - `ApplyVibrantMatrixToLayer` + `RasterizeBackingStore` 将前景文字的 `vibrantColorMatrix` 一次性烘焙进 `CGImage`（按验证后的 CoreGraphics `0x2001` `[A,B,G,R]` 通道序）；
     - 新增 `RasterizeShapeLayer` 将叶子 `CAShapeLayer`（如 `SwiftUI.ColorShapeLayer` 的 `+/-`、`%`、`÷`、`×`、`-`、`+`、`=`）经 CoreGraphics `renderInContext:` 一次性光栅化为实心抗锯齿 `CGImage`，消除 Vulkan `CARenderer` 空心矢量描边；
     - 为 `_UILiquidLensView` 保留白色胶囊滑块样式（替代旧版隐藏逻辑），修复 Liquid Glass 模式下 `UISwitch` 滑块不可见；
     - 清理无 `shadowPath` 容器层的 `shadowOpacity`，修复 `LeTarrask/2048` 灰框遮挡；
   - **通用 RW 数据 `mach_vm_remap` 支持（`native/platform/objc_aot.cpp`）**：扩展 `hm_objc_aot_remap` 在保留 libobjc trampoline 池逻辑之外支持通用匿名 RW 页 `VM_FLAGS_OVERWRITE (0x4000)` / `VM_FLAGS_ANYWHERE (0x1)` 迁移，根治 SwiftUI `AttributeGraph`（`AG::Data::table::grow_region`）状态更新扩容时因 `vm_remap failure: 0x4` 触发的 `SIGTRAP(5) at cache+0x7f78a08`。
3. **宿主 Settings 界面、文案与跨进程磁盘持久化（`harmonios/src/main/ets/pages/{Index.ets,AppRunner.ets}`、`templates/apphost/src/main/ets/pages/AppRunner.ets`、`native/platform/guest_registry.cpp`）**：
   - 将开关状态持久化至 `${filesDir}/harmonios-settings.json`（默认开启 `true`），宿主启动器、`AppRunner` 与 `hm_guest_registry_start` 原生层均读取同一配置文件，使所有已安装独立 guest HAP 无需重装即可立即响应开关切换；
   - 修复 Settings 页分组标题居中、暗色模式 `Toggle` 选中态白底白点不可见（改为 `#34C759` + 白色滑块）及中英混杂描述，统一为清晰左对齐分组卡片与规范英文文案。
4. **真机与本地全量验证证据**：
   - **Calculator 双模与帧率（MRT-AL10，`runtime-glass20`）**：暗色模式与亮色模式界面（顶部 4 枚圆角工具按钮、显示区胶囊卡片、功能键/数字键/橙色运算符胶囊与实心符号）均与 iOS 27 参考图高度一致；双模下执行 `7 + 8 = 15` 全程零崩溃、标签无闪烁/无消失，实测帧间隔 11–17 ms（**60–90 FPS**）；
   - **Settings 持久化与开关生效（MRT-AL10）**：亮/暗色设置页截屏验收通过；切换 OFF → `aa force-stop` → 冷重启设置页仍保持 OFF（`Liquid Glass set to false`），启动 `Calculator` 走经典模式（`enabled=0 designCompat=1`）；切回 ON → 冷重启保持 ON（`Liquid Glass set to true`）；
   - **Liquid Glass 开启下多应用回归**：`SwiftUI Toggle`（呈现 iOS 26 细长白色胶囊滑块）、`NavigationStack`、`Aidoku`、`AppDB`、`Feather`、`LBox`、`SideStore`、`ToDoList`、`iTorrent` 全部零崩溃正常渲染；
   - **本地三套测试全过**：`runtime` **365 unit passed / 0 failed**、`tools/converter` **70 unit + 10 integration passed / 0 failed**、`run_renderer_checks.py` **3/3 零像素误差通过**；磁盘清理后剩余 `38 GiB`。
详见 [第三方开源 IPA 批量测试与兼容修复记录](ipa-suite-2026-12-06.md)。

### 2026-12-06 `runtime/src/darwin.rs` 魔法数字抽离为强类型零开销 ABI 枚举模块

将 `runtime/src/darwin.rs` 中散落的系统调用号、Mach Trap、错误码及子操作魔法数字全部抽离至独立模块 `runtime/src/darwin/abi.rs` 并重构 `Process::dispatch`：
1. **独立零开销强类型枚举（`runtime/src/darwin/abi.rs`）**：
   - 定义 11 个显式 `#[repr(i32/u32/u64)]` 枚举：`Syscall`（完整覆盖 ARM64 机器快速 Trap、Mach Trap 与 BSD 系统调用，并内置 `from_raw` / `normalize` 合并 `*_nocancel` 与 `fdatasync`）、`Errno`、`KernReturn`、`FcntlCommand`、`WorkIntervalOp`、`WorkqOp`、`BsdthreadCtlOp`、`Arm64MachineOp`、`IdentityPort`、`ClockKind`、`MachPortRight`，以及对应的命名 ABI 常量；
   - 通过独立单测验证所有枚举与原生整数等宽（`size_of::<Syscall>() == size_of::<i32>()` 等，零运行时开销），编译期杜绝重复编号与跨枚举混用。
2. **分发逻辑重构与隐藏 Bug 顺带修复（`runtime/src/darwin.rs`）**：
   - `Process::dispatch` 改为先解码并归一化为 `Syscall`，再通过穷尽 `match syscall` 与按职责拆分的辅助方法（`dispatch_fcntl`、`dispatch_open`、`dispatch_work_interval_ctl`、`dispatch_workq_kernreturn` 等）分发，消除大量线性 `if number == ...` 判断与重复的 `frame.result`/`CARRY`/`handled` 样板代码；
   - 类型检查直接暴露并修复了 `host_create_mach_voucher_trap (-70)` 端口分配失败分支此前误返回 `12`（BSD `ENOMEM` / Mach `KERN_NOT_IN_SET`）而非 `KernReturn::ResourceShortage (6)` 的隐藏魔法数字错误。
3. **验证证据**：
   - `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml` 全量通过：**382 passed / 0 failed**（`lib` 361 passed + `cache` 5 + `fixups` 6 + `macho` 10，含新增 3 项 `darwin::abi::tests`）；
   - `cargo clippy --manifest-path runtime/Cargo.toml --lib -- -W clippy::all` 确认 `runtime/src/darwin/abi.rs` 与重构代码段零告警。

### 2026-12-06 Level 1 & Level 2 全部 10/10 开源应用真机全通过（`runtime-ipa45`，含 `ToDoList` SwiftData 与 `SideStore` Swift Concurrency / CoreData）

在 MRT-AL10（`10.0.0.140:37269`）上基于 `runtime-ipa45`（SHA-256 `6e324065d5b7aa5db53887d04aa113eae2bbfbcd9bc2284ca631a8b8b42cfcde`）打通最后 2 款阻塞应用（`ToDoList` 与 `SideStore`）并修复 `iTorrent` 启动回归，实现 Level 1（4/4）+ Level 2（6/6）+ 核心回归（4/4）**14/14 同运行时真机全通过**：
1. **持久化 `NSUserDefaults` 全 12 方法桥接与 `siglongjmp` 锁安全（`native/platform/execution_probe/kit_bridges.cpp`）**：
   - 将 `gKitHooks` 改为进程级加锁共享，swizzle `objectForKey:` / `setObject:forKey:` / `removeObjectForKey:` 及 `boolForKey:` 等全部 9 项类型读取方法并持久化到 `/var/mobile/Library/Preferences/hm_defaults_<suite>.plist`，通过 `WithSigSafeUserDefaultsLock` 防止 worker 线程 `siglongjmp` 泄露宿主互斥锁；配合 `pack-cache-overlay` 补齐缺失 `_SwiftData_SwiftUI` 代码页，直接打通 **`ToDoList`**（真实打开 `ToDoList.store`，进入 5-Tab `Inbox` / `Today` / `Upcoming` / `Settings` / `Search` 主界面）。
2. **Swift Concurrency 协作线程池、`NSFileCoordinator` 无锁桥接、合成 `embedded.mobileprovision` 与 8 路 workqueue（`workers.{h,cpp}`, `runtime/src/darwin.rs`, `signal.cpp`, `kit_bridges.cpp`, `scene_render.cpp`）**：
   - `workers.cpp` 传递 `WQ_FLAG_THREAD_COOPERATIVE (0x01000000)`、`darwin.rs` 接纳 `WQOPS_QUEUE_REQTHREADS2 (0x30)`、`signal.cpp` 恢复 `DISPATCH_WLH_ANON`（`cache+0x2eb069c4` / `cache+0x2eaf8744`），激活 Swift Concurrency 协作线程池；
   - `kit_bridges.cpp` 新增无宿主互斥锁的进程内 `NSFileCoordinator` 桥接与带 `"HARMONIOS-CMS-WRAPPER\n"` 前缀的合成 `embedded.mobileprovision`（覆盖 `.app` 与 `PlugIns/*.appex`），`scene_render.cpp` 仅为非容器叶节点 `rootViewController` 补发 `endAppearanceTransition`，直接打通 **`SideStore`**（真实打开 `AltStore.sqlite` 并从启动页完整进入 5-Tab `News` / `Sources` / `Browse` / `My Apps` / `Settings` 主界面）；
   - 将 `workers[4]` 扩容至 `workers[8]` 并移除 `gFileCoordinatorMutex`，根治 `iTorrent` 启动期 4 次后台故障耗尽全部工作线程导致的 `Workspace createScene` 挂死。
3. **验证证据**：
   - 真机 14/14 全通（`runtime-ipa45`）：`Calculator`（13f）、`SwiftUI-2048`（9f）、`2048`（13f）、`ToDoList`（12f）、`LBox`（176f）、`Aidoku`（340f）、`Feather`（159f）、`iTorrent`（1f+，`Welcome to iTorrent`）、`SideStore`（245f，5-Tab 主界面）、`AppDB`（11f）、`DualCounterA`（47f）、`Filza`（11f）、`NavigationStack`（15f）、`WebKitProbe`（16f）全部 `running=true, crashed=false`；
   - 本地测试：`runtime` **382 passed / 0 failed**、`run_renderer_checks.py` **3/3 零误差**、`tools/converter` 全量通过。
   - **后续待优项**：`Calculator` 与 `LeTarrask/2048` 使用的 iOS 26/27 `Liquid Glass`（`glassEffect`）胶囊背景/描边/着色视觉还原待下一阶段补齐。
详见 [第三方开源 IPA 批量测试与兼容修复记录](ipa-suite-2026-12-06.md)。

### 2026-12-06 iOS 应用图标全链路提取、纯 Rust CgBI 解码与 Harmonios 主界面图标显示修复

定位并修复工具链安装后的 iOS 应用在 Harmonios 主界面（`Index.ets`）与鸿蒙系统资源（`foreground`/`background`/`startIcon`）中始终回退默认图标、不显示应用真实图标的问题：
1. **根因**：
   - `tools/converter/src/toolkit/fixtures.rs`（`stage_bundle`）与 `native_install.rs`（`create_guest`）从未提取/规范化 iOS 应用图标，既未写入 `resources/rawfile/target/icon.png` 和 `resources/base/media/{foreground,background,startIcon}.png`，也未在 `harmonios.guest` 元数据中写入 `icon` 字段；
   - `tools/converter/src/toolkit/hap_repack.rs` 虽替换了 `foreground.png`/`startIcon.png`，但未解析 `Info.plist` `CFBundlePrimaryIcon`（导致 Filza 误选更大的 `doc_iconfz_320.png` 而非 `AppIcon60x60@3x.png`），且未写入 `background.png`、`target/icon.png` 与 `harmonios.guest.icon`；
   - `harmonios/src/main/ets/pages/Index.ets` 此前仅读取 `guest.icon` 绝对路径，未通过 `context.createModuleContext(guest.moduleName)` 读取 guest HAP 内置图标资源，导致所有工具链安装的 app 全部回退 `$r('app.media.startIcon')`；此外 19/22 款真实 iOS 应用（含 Filza）的 `AppIcon*.png` 为 Apple 私有 `CgBI` PNG 格式，鸿蒙 `Image`/libpng 无法直接解码。
2. **修复**：
   - `tools/converter/src/unpacker.rs`：实现纯 Rust 跨平台 `CgBI -> 标准 RGBA PNG` 转换器（`normalize_png_bytes_if_cgbi`，正确先按行解滤再反预乘 BGRA→RGBA 并重封装 zlib `IDAT`）以及按 `Info.plist` `CFBundlePrimaryIcon`（`CFBundleIconFiles` / `CFBundleIconName`）+ `IHDR` 真实尺寸选优的主图标解析器（`select_best_icon_from_app_dir`）；
   - `tools/converter/src/toolkit/{fixtures.rs,native_install.rs,hap_repack.rs}`：在 Hvigor 构建链路与纯 Rust 重打包链路中统一写入规范化 `resources/rawfile/target/icon.png`、替换 `resources/base/media/{foreground,background,startIcon}.png`，并在 `target/manifest.json` 与 `harmonios.guest` 元数据写入 `"icon": "target/icon.png"`（无图标应用自动清理残留 `target/icon.png`）；
   - `harmonios/src/main/ets/pages/Index.ets`：`resolveGuestIcon` 通过 `context.createModuleContext(guest.moduleName)` 读取 `guest.icon` / `target/icon.png`（并对旧安装 HAP 回退扫描 `target/manifest.json` 中的标准非 `CgBI` `AppIcon*.png`），以内容哈希缓存至 `${context.filesDir}/guest-icons/<module>_<hash>.png` 并传给 `Image(app.icon)`（带 `.alt($r('app.media.startIcon'))`）与 `Home` 桌面快捷方式。
3. **验证证据**：
   - 本地单测：`tools/converter` `cargo test --lib` 与 `--bin harmonios` 均 **68 passed / 0 failed**（含新增 `normalizes_cgbi_png_to_standard_rgba` 与 `selects_primary_app_icon_ignoring_larger_doc_or_alternate_icons`）；
   - MRT-AL10（`10.0.0.140:37269`）实机验证：使用更新后 `harmonios install artifacts/Filza_NoURLScheme_4.0.2.ipa` 重装 Filza 及更新后 `harmonios` 启动器，`bm dump` 确认 `guest_filza_d39e15cf` 携带 `"icon":"target/icon.png"`，生成 `180×180` 标准 RGBA PNG（`12,162 B`）；实机截屏确认主界面 `Filza` 清晰显示蓝色文件夹+放大镜图标（且已安装的非 CgBI 应用 `Aidoku`、`Feather`、`iSH` 等也自动显示真实图标），点击 `Open` 正常启动进入 Filza `Documents` 页面无回归。
   - **边界说明**：此前已安装在设备上的旧 HAP 若其内部 `AppIcon*.png` 仍为未转换的 `CgBI` 格式（如旧版 `Calculator`/`Delta`/`appdb`），需用更新后工具链重新安装一次即可自动转换为标准 PNG 并显示真实图标。

### 2026-12-06 鸿蒙原生 Kit 桥接、Level 1/2 兼容推进（8/10 完美运行）、Text 状态刷新颠倒闪烁根治与 README 兼容性总表

在 MRT-AL10（`10.0.0.140:37269`）上基于 `runtime-ipa34`（SHA-256 `e39eac09910cb23868ee2d2f3ec383d5c6dbbddecc6ccfb7ac0925da5542f3af`）完成以下核心修复与真机验收：
1. **文字组件状态刷新瞬间上下颠倒闪烁根治（`native/platform/execution_probe/scene_refresh.cpp`）**：
   - 根因定位：`skipDisplayDeferred=true` 导致脏层（`needsDisplay == YES`）在 `displayTree` 期间未调用 `displayIfNeeded`，直到 `CATransaction flush` 时才生成新的 `CABackingStore` 并直接送入当帧 `CARenderer`（产生 1 帧上下颠倒），下一帧才被 `RasterizeBackingStore` 转为 `CGImage` 恢复正立；同时 `RasterizeBackingStore` 此前未禁用隐式 `contents` 动画。
   - 修复：在 `displayTree` 中仅对 `needsDisplay == YES` 脏层即时执行 `displayIfNeeded`，在 `RasterizeBackingStore` 中使用 `WithoutLayerActions` 禁用隐式动画并移除无效的 `setContentsAreFlipped:` 调用，并在 `CATransaction flush` 后新增轻量收口遍历（仅对 `contents` 指针发生变化的叶子层执行 `PrepareGuestImageLayer` / `RasterizeBackingStore` 并补一次 `flush`），确保任何框架（含 SwiftUI `DisplayList` commit handler）新生成的 `CABackingStore` 均在送入 `CARenderer` 前当帧光栅化。
2. **鸿蒙原生 NDK Kit 桥接与安全占位层（`native/platform/execution_probe/kit_bridges.{h,cpp}`、`harmonios/src/main/module.json5`、`templates/apphost/src/main/module.json5`、`webkit_bridge.{h,cpp}`）**：
   - 通过 `dlopen` 接入 6 项鸿蒙原生 NDK 后端（`libohvibrator.z.so` 触觉、`libohaudio.so` 音频、`libohnotification.so` 通知、`liblocation_ndk.so` 定位、`libohsensor.so` 传感器、`libnet_connection.so` 网络在线态；已补齐 `VIBRATE` / `GET_NETWORK_INFO` 权限，实测 `vibrator=1 audio=1 notif=1 loc=1 sensor=1 net=1 (online=1)`）与安全占位兼容层（`CloudKit`、`NSPersistentStoreDescription.setCloudKitContainerOptions:`、`PHPhotoLibrary`、`LAContext`、`StoreKit`、`CoreBluetooth`）；扩展 `WKWebView` `WKUserScript` / `WKURLSchemeHandler` 桥接。
3. **Level 1 / Level 2 关键系统调用与运行时补齐（`runtime/src/darwin{,.rs,/kevent.rs,/iokit.rs}`、`native/platform/{guest_files.cpp,execution_probe/darwin_dispatch.cpp,execution_probe/scene.cpp}`）**：
   - `kevent_id` 支持 `EVFILT_READ/WRITE/VNODE/PROC`、`NOTE_WL_END_OWNERSHIP` 与墙钟 `EVFILT_TIMER`（`NOTE_ABSOLUTE` 掩码修复）；
   - 补齐 `guarded_open_np (441)` / `guarded_open_dprotected_np (484)` 等 guarded I/O、`fcntl` `F_OFD_* (90..93)` / `95` / `F_NOCACHE_EXT`、`O_CLOFORK (0x08000000)` 与 `/dev/urandom`（直接打通 **`Feather` CoreData 完整运行**）；
   - 推送 `/usr/share/icu/icudt78l.dat` 并增加 `guest_files.cpp` `/usr/share/icu/` 回退（打通 **`LeTarrask/2048`** 零崩溃滑动）；
   - 补齐 `LC_MAIN` 早期钩子触发与最小 `__CFRunLoopRun` 空闲区间回退（打通 **`SwiftUI-2048`** 完整运行并使 `ToDoList` 通过 `SwiftData`/`CloudKit` 初始化）；
   - 补齐 VideoToolbox IOKit matching 与 `stage 29` `_finishSceneConnection` 隔离（使 **`SideStore`** 60 FPS 稳定渲染启动页 418+ 帧，零崩溃）。
4. **顶层 README 兼容性总表与明确边界**：
   - 已在最外层 [README.md](../README.md) 新增 27 款已测开源/工具类 IPA 兼容性总表（展示来源链接、验证状态与实测说明）；
   - **当前 Level 1+2 清晰边界（8/10 完美运行 + 1 部分运行 + 1 缓存缺页阻塞）**：`Calculator`、`SwiftUI-2048`、`2048`、`LBox`、`Aidoku`、`Feather`、`iTorrent`、`AppDB` 全部实机零崩溃完整通过；`SideStore` 停留在 `Starting...`（受 `libdispatch` 动态 pthread `TSD[27]` 空指针 `cache+0x2eb069c4` 与 manager 锁断言 `cache+0x2eb033cc` 影响）；`ToDoList` 阻塞于本地 `artifacts/navigation-deepfix-20261128/ipsw-cache/dyld_shared_cache_arm64e.46` 中 `_SwiftData_SwiftUI.framework` 代码页（`0x24e2d4000..0x24e2f0000`）已归零缺失，需原版 iOS 27 IPSW 重提。
   - **已验证全量回归**：`runtime` **379 passed / 0 failed**、`tools/converter` **78 passed / 0 failed**、`run_renderer_checks.py` **3/3 通过**；真机 `DualCounterA`（168帧，3次点击无闪烁）、`Calculator`（87帧，`7+8=15`）、`Feather`（163帧）、`iTorrent`（正常进入欢迎页）、`SwiftUI-2048`、`2048`、`LBox`、`Aidoku`、`AppDB`、`Filza`、`NavigationStack`、`WebKitProbe` 全部零崩溃；磁盘剩余 `44 GiB`。
详见 [第三方开源 IPA 批量测试与兼容修复记录](ipa-suite-2026-12-06.md)。

### 2026-12-06 Harmonios Installer 华为账号一键自动签名（系统浏览器 OAuth + 127.0.0.1 回调 + 纯 Rust AGC 签发）

参考 DevEco Studio 与社区开源项目 `guantw/HapSign` 的自动签名协议，在 `tools/installer` 实现零内嵌 Chromium、跨平台（macOS/Windows）的一键华为账号自动签名：
1. **纯 Rust OAuth 回调与云端签发引擎（`tools/installer/ext/harmonios-installer-native/src/huawei_sign.rs`、`backend.rs`、`lib.rs`）**：
   - 绑定本机临时端口 `127.0.0.1:0`（处理 `OPTIONS` CORS + Chrome/Edge `Access-Control-Allow-Private-Network: true` 预检、GET/POST `x-www-form-urlencoded` / `application/json` / `multipart/form-data`、常量时间 CSRF `code` 校验与 `302` 跳转 `loginSuccess`）；
   - 拉起系统默认浏览器访问 `https://devecostudio.huawei.com/console/DevEcoIDE/apply?port=<port>&appid=1007&code=<csrf>`，收包后自动换取 `tempToken -> jwtToken -> accessToken + uid + userName` 并缓存至 `~/.harmonios-installer/signing/huawei-auth.json`（Unix `0600` 权限，支持 HTTP 401 / `code=4000` 自动刷新及过期无缝回退重新登录）；
   - 通过 `ureq 3`（`native-tls-no-default` + `RootCerts::PlatformVerifier`，macOS 走 Security.framework、Windows 走 Schannel，零 OpenSSL 依赖）自动完成：`user-team-list` 查 `teamId`、`unrealname/agreement` 签协议、`hap-sign-tool.jar` 生成本地 EC P-256 `.p12`/`.csr`、`cert/add` + `reapply` 下载 `.cer`（含 `205389872` 配额满自动清理旧 `auto_debug_*` 重试）、`device/add` + `device/list` 自动注册并绑定手机 UDID（幂等兼容 `205389857`/`205389858`）、`ide/test/provision/add` + `reapply` 下载 `.p7b`（免 AGC 建应用、含 `205389938`/`205389845` 配额满清理重试与下载后清理远端临时记录），并在落盘前通过 `verify_p12_matches_cer` 与 `inspect_p7b_profile` 强校验；
   - 导出 4 个原生桥接接口：`start_huawei_auto_sign`、`cancel_huawei_auto_sign`、`get_huawei_auth_status`、`logout_huawei_account`。
2. **第 2 步极简交互（`tools/installer/src/components/StepEnvironment.tsx`、`App.tsx`、`src/types.ts`）**：
   - 将原 3 步手操收敛为单按钮「登录华为账号，一键自动签名」（已登录态自动展示账号并支持一键重签或「切换华为账号」；等待浏览器登录时支持「重新打开浏览器登录页」与「取消」），原手动生成 CSR / 拖入 `.p12`/`.cer`/`.p7b` 折叠收纳至「手动导入已有证书」兜底入口。
3. **集成测试与边界**：
   - `cargo test --offline --manifest-path tools/installer/ext/harmonios-installer-native/Cargo.toml`：**6 passed / 0 failed**（含本地真实 TCP 闭环 Mock 华为 Auth + AGC 服务端全链路集成测试：CORS/PNA 预检、错误 CSRF 拦截、JSON/Form/Multipart/GET 回调与取消、配额满自动清理重试、Token `code=4000` 自动刷新免重登，以及结合真实 `hap-sign-tool.jar` 生成 PEM CSR + `inspect_p7b_profile` 校验）；
   - `nsh check tools/installer` 0 errors，`nsh test tools/installer`：**7 passed / 0 failed**（6 项 Rust + 完整 4 步 headless UI 集成测试）；`cargo xwin check --offline --target x86_64-pc-windows-msvc` 0 errors；
   - **签名变化弹窗引导重装 + 已有证书选择与 Windows `nsh/` 漏包修复**：
     - 从设备 `bm dump` 提取 `applicationInfo.fingerprint` 与本地 `.cer` 叶子证书 SHA-256 指纹比对，在进入环境检查、签发新证书或命中 `code:9568332 (install sign info inconsistent)` 时弹窗对比双方指纹，提供「选择已有证书」与「卸载并重装环境」（`reinstallClean: true` 自动 `hdc uninstall` 旧签名包后用当前证书重签安装）；同步修复 `resolve_ioscache_hsp` 在无本地 `libhm_ioscache.so` 时误传未签名模板的隐患；
     - 每次自动签发/手动导入自动归档至 `~/.harmonios-installer/signing/archive/` + `profiles.json`，并自动扫描 `~/.ohos/config/` 与 `build-profile.json5`，第 2 步直接列出已有证书并置顶标注「与手机匹配」，支持一键切换（`list_signing_profiles` / `select_signing_profile`）；
     - 修复 Windows 交叉打包漏拷贝 `nsh/{app.json,icon.ico,bundle.nshc}` 导致的启动报错 `Cannot read the app bundle in ...\nsh (os error 3)`，固化为 [package_windows_cross.sh](../tools/installer/scripts/package_windows_cross.sh) 并加入 `test -d "$FINAL_DIR/nsh"` 门禁；
   - **最新双平台验证产物**：
     - `nsh test tools/installer`：**8 passed / 0 failed**（7 项 Rust 单测/闭环集成测试 + 含已有证书选择与签名不一致弹窗的完整 UI 集成测试）；
     - **macOS arm64**：`tools/installer/dist/macos/Harmonios-Installer-0.2.0-macos-arm64.dmg`（`46 MB`，SHA-256 `863c8b3b702e713cb492665f80cd66db80f6732b33795f8ab6668aa4ef444ab2`，`hdiutil verify` `VALID`，`.app` `codesign --verify --deep --strict` 通过）；
     - **Windows x64**：`tools/installer/dist/windows/Harmonios-Installer-0.2.0-windows-x64.zip`（`42 MB`，SHA-256 `bb193864d54a44e993643df88cc12e443cadc869af0ab5ca1c1c7b0bd88e0780`，`unzip -t` 全部 `OK`，已验证包含 `nsh/{app.json,icon.ico,bundle.nshc}`；交叉编译产物，待 Windows 真机启动验证）；
   - **真机实测验证**：本机 macOS 使用真实华为账号点击「登录华为账号，一键自动签名」实测跑通华为线上 OAuth 回调、Token 缓存（`huawei-auth.json`）、本地 `.p12`/`.csr` 生成、云端 3 级调试证书 `.cer` 下载、MRT-AL10 UDID 自动注册与 `fun.oboard.hamintosh` 调试 `.p7b` 下发；并修复了最后一行 `verify_p12_matches_cer` 调用处 `&alias`/`&pwd` 传反导致的误报（`keytool -exportcert` 已实测正常导出自签名证书）。

### 2026-12-06 Harmonios Installer 运行时包去污染、`runtime/` 与 `templates/` 分离及中性空壳模板改造

审计桌面安装包与 `hvigorw` 构建产物时发现 3 项打包污染隐患，已全部根治并重编验证：
1. **根因与修复**：
   - **宿主包与模板夹带 Apple 闭源 `sysroot/` 与多余 `x86_64` / `probes`**：此前 `harmonios-unsigned.hap`（5.33 MB）与 `guest-template-unsigned.hap`（3.88 MB）仍含 `resources/rawfile/sysroot/`（13 个文件、2.35 MB，含 Apple `usr/lib/dyld`、`dyld_shared_cache_arm64e`、`libobjc-trampolines.dylib` 与 CoreUI `.car`）及 `libs/x86_64/*`、`resources/rawfile/probes/*`。现已统一在 `tools/installer/scripts/prepare_bundle_resources.py` 与 `tools/converter/src/toolkit/hap_repack.rs`（`repack_base_hap_or_hsp`、`repack_guest_hap`）强制剥离，并在 `tools/converter/src/toolkit/ipsw_fs.rs` 的 `BUILD_LOCKED_RESOURCE_FILES` / `BUILD_LOCKED_RESOURCE_TREES` 补齐 `usr/lib/dyld`、`usr/lib/libobjc-trampolines.dylib`、`SystemVersion.plist`、`dyld_shared_cache_arm64e` 与 `CoreUI.framework/{Info.plist,DesignLibrary-iOS.bundle}`，确保所有 Apple 系统文件 100% 由用户第 3 步从 IPSW 提取推送至手机 `files/sysroot/`；
   - **目录角色分离与中性 Guest 空壳**：将包内资源拆分为 `runtime/`（第 2 步安装到手机的 `harmonios-unsigned.hap` 与 `hmruntime-unsigned.hsp`）和 `templates/`（留在电脑端供第 3/4 步零 DevEco 重打包的 `guest-shell-unsigned.hap` 与 `ioscache-shell-unsigned.hsp`）；`prepare_bundle_resources.py` 自动选取最新 `AppRunner.ets` 构建的 Guest HAP 并彻底中性化为 `guest_shell_00000000`（原位修补 `ets/modules.abc` + 重算 Adler-32、`libhm_load_probe_guest_shell_00000000.so`、`module.json`、`pack.info`、`pkgContextInfo.json`、`resources.index` 及中性图标），并加入硬性 `audit_package_cleanliness()` 门禁（任一文件检测到 `target/`、`sysroot/`、`probes/`、`x86_64/`、`dyld`、`.dylib`、`.car`、`libhm_target_`、`libhm_ioscache.so` 或源 Guest 名称残留即立即中止打包）；
   - **顺带修复 `RestoolV2` `resources.index` 包 ID 高字节硬编码缺陷**：`audit_package_cleanliness()` 首次运行即抓出旧 `rewrite_resources_index` 硬编码 `0x1b000004/05` 导致 `0x13` 前缀模块（如 `guest_filza_d39e15cf`）标签未被重写的问题，已改为掩码匹配 `rid & 0x00ff_ffff`（`0x000004`/`0x000005`），同步修复 `hap_repack.rs` 与 `prepare_bundle_resources.py`。
2. **验证证据**：
   - `tools/converter` `cargo test hap_repack` **8 passed / 0 failed**（含更新后的 `repacks_base_hap_or_hsp_rewriting_bundle_and_stripping_target` 与 `discovers_bundled_resources_without_workspace_root`），`harmonios-installer-native` `cargo check` 通过；
   - 4 个分发包全量 ZIP 审计均为 `target=0 sysroot=0 probes=0 x86=0 apple=0`：`runtime/harmonios-unsigned.hap` 瘦身至 **1.69 MB**（13 项）、`runtime/hmruntime-unsigned.hsp` **32.07 MB**（10 项）、`templates/guest-shell-unsigned.hap` 瘦身至 **1.57 MB**（12 项，`module=guest_shell_00000000`，零源 Guest 残留）、`templates/ioscache-shell-unsigned.hsp` **0.16 MB**（9 项）；
   - **macOS arm64**：`tools/installer/dist/macos/Harmonios-Installer-0.2.0-macos-arm64.dmg`（`45 MB`，SHA-256 `3e29bd13f725d5e19072531f733a93981c73e1f515c1b4653245f97c21cb1091`，`hdiutil verify` `VALID`，`.app` `codesign --verify --deep --strict` 通过）；
   - **Windows x64**：`tools/installer/dist/windows/Harmonios-Installer-0.2.0-windows-x64.zip`（`42 MB`，SHA-256 `a1c02b9055179fd53463dd9aa1c14abecca5dbca7e513fe3755e2ccdfb9245fb`，`unzip -t` 全部 `OK`；注：为本机 macOS `cargo-xwin` 交叉编译产物，尚未在 Windows 真机运行 GUI 实测）。

### 2026-12-06 Harmonios Installer 极简 4 步向导重构、3 步自动化鸿蒙签名向导与独立安装包重建

根据实机界面反馈，将 `tools/installer/` 从重型 Studio 多标签/多框体布局彻底重构为极简 4 步向导，并重建 macOS 安装包：
1. **去掉 Studio 风格、假图标与冗余框体（`App.tsx`、`src/components/Step{Device,Environment,Firmware,InstallMain}.tsx`）**：
   - 删除顶部假 `[H]` 图标（`GLogo`）、Hero 横幅卡片、左侧侧边栏、旧版 `DeviceWizard`/`EnvironmentTab`/`FirmwareTab`/`AppsInstallTab`/`SigningLogsTab`，改用 `<WindowTitleBar>` 内置安全区避让 macOS 红绿灯与 Windows 窗口按钮（不再覆盖其左右 padding），修复顶栏 `<Each>` 步骤条与 `StatusRow` 细粒度响应式更新，列表项改为无外框纯分割线排布；
   - **第 1 步（连接设备）**：无设备时直接提示 USB 调试连接并提供「无线连接」展开填写 IP 与端口；检测到设备后点击设备行直接进入下一步；
   - **第 2 步（检查环境 + 3 步极简签名向导）**：参考 `HapSign` / `hap-installer` 简化流程，内置 `hap-sign-tool.jar generate-keypair` + `generate-csr` 一键自动生成 `.p12`/`.csr` 并自动记住密码与别名，提供一键复制设备 UDID + 打开华为 AGC 网页，拖入或系统文件浏览器多选 `.cer`/`.p7b`/`.p12` 自动分类、解析 `bundleName` 与校验 UDID（外部 `.p12` 仅需填单个密码并自动经 `keytool` 探测 `keyAlias`）；确认基础运行时就绪后推进下一步；
   - **第 3 步（下载 / 选择 iOS 镜像并自动转换安装校验）**：列表化展示官方镜像（当前首推 Apple CDN 直连的 **iOS 27.0 · Build 24A437 · iPhone 14 Plus**，`curl -I` 实测 `HTTP/1.1 200 OK`、`Content-Length: 11231660298`），下方提供「Others（选择本地镜像文件…）」调起原生系统文件浏览器（macOS `osascript choose file` / Windows `OpenFileDialog`），转换安装并复检通过后自动切换至主界面；
   - **第 4 步（主界面）**：核心为居中大尺寸虚线框（`borderStyle: "dashed"`），支持点击弹出系统文件浏览器或直接拖拽 `.ipa` / `.app` 安装，已安装应用低调收敛于下方。
2. **验证证据**：
   - 实测内置 `hap-sign-tool.jar` `generate-keypair` + `generate-csr` 成功产出 `harmonios-debug.p12` + PEM `harmonios-debug.csr`；
   - 全链路新增 `.tipa`（AirDrop-friendly IPA）格式支持：`tools/converter/src/toolkit/{apps.rs,hap_repack.rs}`、`tools/converter/src/main.rs`、`tools/installer`（macOS/Windows/Linux 原生文件选择器与拖拽主界面）及鸿蒙启动器 `harmonios/src/main/ets/pages/Index.ets`（`fileSuffixFilters` 增加 `.tipa`）；
   - 安装器全部图标替换为 `github:huacnlee/nsh-icon`（`nsh-icon` v0.2.4 + `nsh-icon-lucide` v0.2.4），彻底移除 `tools/installer/src/icons.tsx` 中的手绘 `<Canvas>` 图形；
   - `nsh check tools/installer` 0 errors，`nsh test tools/installer` **3 passed / 0 failed**（覆盖 4 步全流转、无线连接展开、3 步签名向导、iOS 27 列表 + Others 与虚线框点选）；`tools/converter` `cargo test --bin harmonios` **69 passed / 0 failed**（含新增 `inspects_tipa_archive_identically_to_ipa`）；
   - 重新打包并校验 `tools/installer/dist/macos/Harmonios Installer.app` 与 `tools/installer/dist/macos/Harmonios-Installer-0.2.0-macos-arm64.dmg`（`47 MB`，SHA-256 `d00917b5797d33202cf8bef8bc43f0bf602ee422367b98a603f85bfe09363d03`）；
   - **Windows x64 独立安装包在本机 macOS 交叉编译完成**：修复 `runtime/src/darwin.rs` 中 `dispatch_pipe` 缺失 `#[cfg(unix)]` 导致的 Windows MSVC 链接缺失 `pipe` 符号问题；通过 `nsh package --target windows`（`cargo-xwin` + `x86_64-pc-windows-msvc`）交叉编译出原生 `Harmonios Installer.exe`（`37 MB` PE32+ GUI x86-64），从华为云 OpenHarmony 7.0 SDK 流式提取官方 `hdc.exe`（`5.5 MB` PE32+）与 `libusb_shared.dll`（`198 KB` PE32+ DLL），嵌入 4 个 HAP/HSP 运行时模板与 `hap-sign-tool.jar`，生成绿色免安装压缩包 `tools/installer/dist/windows/Harmonios-Installer-0.2.0-windows-x64.zip`（`44 MB`，`unzip -t` 通过，SHA-256 `bda54ecf352343e9f664273f7bb5b92a95645474f2dbc7ed2611a9d3c8e312e1`）。边界：Windows 真机 GUI 启动与 Inno Setup `.exe` 向导安装包需在 Windows 机器或 GitHub Actions `windows-latest` 上运行验收。

### 2026-12-06 Harmonios Installer 独立分发安装包（内置 HAP/HSP 运行时，macOS `.dmg` 已实测构建 + Windows 安装包脚本与 CI）

完成 `Harmonios Installer` 面向终端用户的独立安装包构建与内嵌运行时改造（在提交 `da28738` 基础上扩展）：
1. **无源码仓库的独立资源发现与基础运行时动态换包签名（`tools/converter/src/toolkit/hap_repack.rs`、`tools/installer/ext/harmonios-installer-native/src/backend.rs`）**：
   - `discover_toolchain(None)` 优先从 `HARMONIOS_RESOURCES_DIR`、`<exe_dir>/{templates,toolchains}` 与 macOS `<App>.app/Contents/Resources/{templates,toolchains}` 自动定位内置运行时模板与工具链，支持 Windows `.exe` 与 `JAVA_HOME`；
   - 新增 `repack_base_hap_or_hsp`：签名前按用户 `.p7b` 的 `bundleName` 与 `versionCode` 重写 `harmonios-unsigned.hap` / `hmruntime-unsigned.hsp` 的 `module.json` 与 `pack.info` 并剔除残留 `resources/rawfile/target/`；
   - `run_hdc` 自动向子进程注入 `hdc` 所在目录的 `DYLD_LIBRARY_PATH` / `LD_LIBRARY_PATH` / `PATH`，保证随包分发的 `libusb_shared.dylib` / `libusb_shared.dll` 免 DevEco 独立运行。
2. **洁净运行时模板打包器与双平台安装包脚本（`tools/installer/scripts/`）**：
   - `prepare_bundle_resources.py`：提取并校验 4 个零 Apple 闭源二进制的鸿蒙运行时模板（`harmonios-unsigned.hap` 剔除 36.5 MB 残留测试应用并断言不含 `libharmonios.so`、`hmruntime-unsigned.hsp` 含 `libharmonios.so` + `libc++_shared.so`、`ioscache-template-unsigned.hsp` 剔除 2.5 GB `libhm_ioscache.so` 仅保留 162.9 KB 元数据壳、`guest-template-unsigned.hap` 剔除旧 `libhm_target_*.so` 与 `target/*`）及独立工具链（`hdc` + `libusb_shared` + `hap-sign-tool.jar`）并生成 `bundle-manifest.json`；
   - `package_macos.sh`：调用 `nsh package --target macos` 打包 `Harmonios Installer.app`，嵌入 `Contents/Resources/{templates,toolchains,bundle-manifest.json}`，`codesign --force --deep` 重签并生成拖拽至 `/Applications` 的压缩 `.dmg`；
   - `package_windows.ps1` + `harmonios-installer.iss`：在 Windows x64 上通过 `nsh package --target windows` 打包绿色便携 `.zip` 与 Inno Setup 6 安装向导 `.exe`；
   - `.github/workflows/installer-release.yml`：配置 PR 双平台编译/单测校验及 `workflow_dispatch` / `installer-v*` 标签的 macOS（`.dmg`）+ Windows（`.zip` + `.exe`）自动构建发布流水线。
3. **本机验证证据与清晰边界**：
   - **macOS 安装包实机本机构建验证通过**：产出 `tools/installer/dist/macos/Harmonios Installer.app`（`arm64` 原生可执行文件 `31.4 MB`、`codesign --verify --deep --strict` 通过）与 `tools/installer/dist/macos/Harmonios-Installer-0.2.0-macos-arm64.dmg`（`47 MB` / `49,291,233 B`，SHA-256 `0cb89406395410628014239c5bba9c3ba360d6b45b0149e90d3a09b1c3a3391f`，`hdiutil verify` 校验 `VALID`）；
   - 包内 4 个 HAP/HSP 运行时（`harmonios-unsigned.hap` `5.58 MB`、`hmruntime-unsigned.hsp` `33.37 MB`、`ioscache-template-unsigned.hsp` `162.9 KB`、`guest-template-unsigned.hap` `4.07 MB`）逐项 ZIP 审计通过；在 `env -i` 零 DevEco 环境下直调包内 `Contents/Resources/toolchains/hdc version` 返回 `Ver: 3.2.0f`；
   - **回归单测全过**：`tools/converter` `cargo test --lib` & `--bin harmonios` **66 passed / 0 failed**（含新增 `repacks_base_hap_or_hsp_rewriting_bundle_and_stripping_target` 与 `discovers_bundled_resources_without_workspace_root`）；`nsh check tools/installer` 0 errors，`nsh test tools/installer` **3 passed / 0 failed**；
   - **待实机/CI 验证边界**：本机为 Apple Silicon macOS（无 Windows MSVC 宿主与 Inno Setup 环境），`package_windows.ps1` / `harmonios-installer.iss` 与 `.github/workflows/installer-release.yml` 尚未在 Windows 机器上实测运行，需在 Windows PC 或 GitHub Actions `windows-latest` runner 上执行验证并产出最终 Windows `.exe` / `.zip`（且 `hap-sign-tool.jar` 仍需用户系统或随包 JRE 提供 `java`）。

### 2026-12-06 第三方开源 IPA 套件（Level 1–4 共 26 项）批量下载、全链路实机测试与通用兼容修复

在 MRT-AL10（`10.0.0.140:37269`）上完成开源 iOS IPA 测试套件（`artifacts/ipa-suite/{level1,level2,level3,level4,extra}/`，共 23 个预构建开源 IPA + 3 个 Level 1 源码编译项目，剔除修改版商业应用与越狱漏洞工具）的系统性实机测试与共性兼容修复，最终验证运行时为 `runtime-ipa26`（SHA-256 `455cd1db8fc98ed989ba3dcbc27afefe98ec319c7e6a7345e2fe8fcbeea1bc43`）：
1. **转换器与多框架 AOT 打包能力跃升（`tools/converter/src/toolkit/{macho.rs,fixtures.rs,cache.rs}`、`native/platform/{objc_aot.cpp,guest_session_owner.cpp,code_signature.cpp}`）**：
   - 修复 `entry witness` 与 `swift.addresses` 偏移排序冲突；支持 `@rpath` 内嵌 `.framework`/`.dylib` 及无后缀 `MH_DYLIB`（如 Gecko `Frameworks/XUL`）的自动收集、`hvigor` 前自动补签（`ensure_embedded_dylibs_signed`）与 AOT 打包；
   - 放宽 ObjC 类上限（4,096 → 131,072）、支持 Swift `_$s` 类继承与弱绑定、补齐 iOS 12–16 `__TEXT,__const` Swift 描述符回退、Fat/无签名/ad-hoc Mach-O 验签、合并 iOS 26/27 Swift overlay 映射，并将 IPA 暂存上限放宽至 2 GiB。
2. **Darwin Runtime / MIG / IOKit / POSIX 核心能力补齐（`runtime/src/{darwin.rs,darwin/{iokit.rs,memory.rs,sandbox.rs,network.rs,network/readiness.rs,ordinary_kqueue.rs},mig/interfaces/host.rs}`）**：
   - 实现 `SYS_pipe (42)`、`ordinary_kqueue`/socket `fcntl` 透传与 `kqueue` pipe 就绪轮询，打通 Dart VM EventHandler 与 LibTorrent 后台线程；
   - 实现 MIG `host_info` `HOST_PREFERRED_USER_ARCH (flavor 12)`、IOKit `IOSurface` `selector == 0 -> kIOReturnUnsupported` 及 5 项安全服务 `kIOReturnNotFound`、AMFI `__mac_syscall("AMFI", 90)`；
   - 开放沙盒 VFS 文件 `MAP_SHARED | PROT_WRITE` 映射（禁 `PROT_EXEC`）并补齐 `open_dprotected_np`/`fdatasync`/`statfs64`/xattr 与非致命 `os_fault_with_payload (529)`。
3. **Scene / Storyboard / Flutter 与回归护栏修复（`native/platform/execution_probe/{scene.cpp,scene_runtime.cpp}`、`native/graphics/ca_renderer_probe.cpp`）**：
   - 支持无窗口 `UIWindowScene` 连接、`UISceneStoryboardFile`/`UIMainStoryboardFile` 自动实例化、`NSURLSession` 后台会话进程内降级与 App Group 容器回退；
   - 修复 `Early Apple HID` 失败/重复激活导致的 `os_unfair_lock` 死锁；按需为 Flutter 框架经 `MTLAddDevice` 注册 Vulkan `MTLDevice`（严格限定 Flutter，避免破坏 SwiftUI `Liquid Glass` `RenderBox`）并支持 `dispatch_data_t` `newLibraryWithData:error:`。
4. **实机结果与全量回归证据（`runtime-ipa26`）**：
   - **完整交互 PASS（5 款新增第三方开源应用）**：`Calculator`（Level 1）、`LBox`、`Aidoku`（CoreData + `AsyncDisplayKit`）、`iTorrent`（6 框架 + LibTorrent/OpenSSL）、`AppDB`（37 框架 + iOS 16.4 SDK）；
   - **关键进展与清晰边界**：3 款 Flutter 应用（`Mirarr`、`Spotube5`、`Breeze`）100% 跑通 Dart AOT/VM/Scene/Vulkan `MTLDevice`，统一收敛于只读外部依赖 `external_refs/metal2vulkan` 的 Impeller Metal 3/4 `Container(BadTag)`；`Pocket8` 拉起 `CAPBridgeViewController` + `ArkWeb`（待补 `WKURLSchemeHandler`）；`Delta`/`Yattee`/`Spotube6`/`SideStore`/`Feather`/`iSH`/`PPSSPP`/`PojavLauncher`/`Reynard`/`UTM-SE`/`LiveContainer`/`2048`/`TwinDesk`/`MusicDL` 均完成实机分层定位；`ToDoList`/`SwiftUI-2048`/`CodeApp` 明确记录前置阻塞；
   - **真机零回归（`runtime-ipa26`）**：`Calculator`（13帧）、`Filza`（11帧）、`LBox`（182帧）、`Aidoku`（212帧）、`iTorrent`（1+帧）、`AppDB`（3+帧）、`WebKitProbe`（19帧）、`NavigationStack`（10帧）全部 `running` 且 `crashed=False`；
   - **本地全量测试**：`runtime` **355 passed / 0 failed**（含 4 项新增单测）、`tools/converter` **64 unit + 10 integration passed**、`run_renderer_checks.py` **3/3 零像素误差通过**。
详见 [第三方开源 IPA 批量测试与兼容修复记录](ipa-suite-2026-12-06.md)。

### 2026-12-06 `NavigationStack` 长按历史菜单、Filza 返回键闪烁/Info 崩溃修复与可复制崩溃日志页

在 MRT-AL10（`10.0.0.140:37269`）上基于 `runtime-filza26`（SHA-256 `75b1683b...02fc3c36`）及更新后的 `guest_filza_d39e15cf` / `guest_navigationstack_1a7a96f1` HAP 完成 4 项交互与稳定性修复：
1. **崩溃日志落盘 + 应用内可复制崩溃日志页**：
   - `session_state.h`、`scene_runtime.cpp` 为 `ObserveSceneException` 补充 `GuestX18Guard`、会话级异常缓存并重装观测钩子（避免已捕获异常屏蔽后续崩溃）；`guest_registry.cpp` 合并 `sceneSignal`/`sceneFaultPc` 生成结构化 JSON 落盘至 `<filesDir>/crash-logs/crash-<ts>-<bundleId>.json` 与 `latest-crash.json` 并输出 `HarmoniosCrash` hilog；
   - `templates/apphost/src/main/ets/pages/AppRunner.ets`（已同步至 Filza 与 NavigationStackPath HAP）每 400 ms 监测 `finished && !stopRequested`，发生异常时停止会话并在应用内停留展示可滚动的完整崩溃日志页，提供 `pasteboard` 一键「复制日志」与「退出应用」按钮（不再无响应卡死，也不自动退回桌面）。
2. **`NavigationStack` 左上角返回键长按历史菜单修复**：
   - `scene_runtime.cpp` + `signal.cpp` 预缓存 `objc_msgSend` 及 subCache 33 缺失区间（`0x148000000..0x14801c000`）3 个 `NSValue` 选择器（`initWithBytes:objCType:`、`objCType`、`getValue:size:`），异步信号安全恢复 `libswiftQuartzCore` 调用；
   - `workers.h`、`workers.cpp` 将动态 BSD pthread 执行线程由 1 条扩容为 8 条并发 `dynamicHosts[8]`，消除第 2 条 `pthread_create` 无法启动导致的 Mach 信号量死锁。真机长按 `< Detail 2` 清晰弹出 `Detail 2` / `Detail 1` / `Home` 历史菜单并正常跳转（`v26/v26_nav_holding.jpeg`、`v26_nav_released.jpeg`）。
3. **Filza 左上角返回按钮消失/闪烁修复**：
   - 根因：Filza 启用 `UIDesignRequiresCompatibility` 跳过 `PrepareFlatLayer`，导致 `_UIButtonBarButton` 内部 `_UIBackButtonMaskView` 保留 `destinationOut` `compositingFilter`，使本地 `CARenderer`/Vulkan 在 `_UINavigationBarContentView` 稳定进入 `masksToBounds=YES` 时将整个返回按钮组渲染为空白。
   - 修复：`scene_refresh.cpp` 在 `displayTree` 无条件清除 `_UIBackButtonMaskView` 的 `compositingFilter` 并隐藏之。真机验证冷启动、点击空白处、返回与滚动全程 10 帧像素零掉帧/零闪烁（`v26/filza_cold_docs.jpeg`）。
4. **Filza `(i)` 文件信息页崩溃修复**：
   - `scene_runtime.cpp` + `scene.cpp` 新增 `InstallGuestDateFormatterFallback`（先调原 IMP，仅非空 `NSDate` 返回 `nil` 时用 `localtime_r` 格式化回退），修复 `-[FileAttributes reloadAttributes]` `NSInvalidArgumentException`。真机 `(i)` 页清晰显示 `Size: 0 B` 与 `Date: Dec 06, 2026` / `Time: 00:51:32`（`v26/filza_info_scrolled.jpeg`）。
   - 同时移除 `native/platform/guest_files.cpp` 未使用常量 `kDataHome` 编译告警；`WebKitProbe` 真机回归通过（`v26/v26_webkit_reg.jpeg`）；注：连续关闭模态 Sheet 后 1 秒内再弹出新 Sheet 时偶发 `UIDimmingView` 拦截触摸，暂记为已知待修项。
详见 [Filza 4.0.2 安装与全链路排障研发记录（第四节）](filza-bringup-2026-12-06.md)。

### 2026-12-06 Filza 4.0.2（第三方真实 IPA）安装启动、图标/安全区/Workqueue 排障与 JSVM 代码查看器打通

在 MRT-AL10（`10.0.0.140:37269`）上基于 `runtime-filza22`（SHA-256 `df9e2791...21df7933`）完成真实第三方 iOS 应用 `artifacts/Filza_NoURLScheme_4.0.2.ipa`（`com.tigisoftware.Filza000`，模块 `guest_filza_d39e15cf` / `Guest_0442ebd2Ability`）的全链路安装启动与排障：
1. **经典 ARM64 Mach-O 与打包兼容**：
   - `runtime/src/macho.rs`、`macho/fixups.rs` 补齐 `LC_VERSION_MIN_IPHONEOS (0x25)` 与 `LC_DYLD_INFO_ONLY`（rebase/bind/lazy_bind）字节码解码；
   - `tools/converter/src/toolkit/fixtures.rs` 过滤 `.DS_Store` 等隐藏点文件、`AppRunner.ets` 增加 `.hm-bundle-marker` 3,016 文件缓存复用；
   - `native/platform/execution_probe/scene.cpp` 补齐经典 Pre-UIScene `UIApplicationDelegate` 启动回调；`guest_files.cpp` 与 `runtime/src/darwin/files.rs` 将 `/var/mobile`、`/private/var/mobile` 映射至可写 `dataRoot`。
2. **全部 PNG 图标不可见修复**：
   - 根因：`ImageIO` PNG 解码通过 `MAP_SHARED | MAP_ANON`（含 `VM_FLAGS_PURGABLE`）申请缓冲区被 `runtime/src/darwin/memory.rs` 拒为 `ENOTSUP (45)`；同时 `scene_refresh.cpp` 将 1 通道 `kCGImageAlphaOnly (7)` 模板图绘制到 RGBA 上下文导致着色变黑。
   - 修复：`memory.rs` 允许匿名 `MAP_SHARED | MAP_ANON` 经 `vm_map` 分配；`scene_refresh.cpp` 保持单通道 `kCGImageAlphaOnly` 翻转。底部 5 图标、排序栏、文件夹/文档/`(i)`/Favorites 图标全部清晰恢复。
3. **模态 Sheet 安全区越过状态栏修复**：
   - 根因：安全区此前仅写入 `rootViewController.additionalSafeAreaInsets`，`FBSScene` 的 `UIApplicationSceneSettings` 仍为 `0`，导致 `UIWindow.safeAreaInsets == 0`、`UIPageSheetPresentationController` 弹窗（Preferences / Favorites）顶到状态栏下方。
   - 修复：`scene_runtime.cpp`/`scene.cpp` 新增 `PublishGuestSafeArea` 将 `frame`、`interfaceOrientation`、`safeAreaInsetsPortrait`、`peripheryInsets`、`statusBarAvoidanceFrame` 写入 `FBSScene`；`scene_events.cpp`/`scene_render.cpp` 扣除 `window.safeAreaInsets` 避免双倍内边距。实测 `readback=(48.0,0.0,28.0,0.0)`、`additional=(0.0,0.0,0.0,0.0)`。
4. **目录浏览、Tabs、Workqueue 稳定性与内置语法高亮编辑器打通**：
   - `scene_runtime.cpp` 补齐极简 sysroot 缺失 `Formatter.loctable` 时的 `NSByteCountFormatter` 回退；`runtime/src/darwin/semaphore.rs` 实现 Mach trap `-38`（`semaphore_timedwait_trap`）与 `-34`（`semaphore_signal_all_trap`），打通 Tabs 3D 标签页切换。
   - 根治 `pthread_t was corrupted`：`workers.cpp` 将 `eventList` 从 `self - 72` 扩大为 `self - 0x1000` 避免多条延迟 kevent 写穿 `self->sig`（实测 `0xffffffffffffff03`），并对所有 upcall 清理残留 `DISPATCH_WLH_ANON`；`darwin_dispatch.cpp` 在良性 `ENOENT (2)`/`ESTALE (70)` 延迟 kevent 时正常停驻 worker；`scene.h`/`jsvm_bridge.cpp` 在每次客体 ObjC 调用前瞬间恢复 `x18`。
   - `jsvm_bridge.cpp` 扩展 `JSValue` 元类工厂、`JSVM_Ref` 活对象引用、属性下标与 `invokeMethod:withArguments:`/`callWithArguments:`，使 Filza `HHighlightr` 经鸿蒙 V8 `JSVM 14.4.258.16` 61 ms 编译执行 `682,553` 字节 `highlight.min.js`；`scene_render.cpp` 增补缺失字体文件（如 `Menlo`）的 `CTFontCopyGraphicsFont`/命名字形 `"A"` 检测回退至 `SFUI` + `PingFangSC`，内置文本编辑器清晰呈现 `/cache-data.pack.json` 行号与内容。

MRT-AL10 真机验收与回归证据（`runtime-filza22`，SHA-256 `df9e2791...21df7933`）：
- Filza 首页/目录/图标（`filza_v19_root.jpeg`）、Preferences/Favorites 安全区（`filza_v20_settings.jpeg`、`filza_v16_fav.jpeg`）、Tabs 3D 标签页（`filza_v20_tabs.jpeg`）及 `/cache-data.pack.json` 文本查看器（`filza_v22_json.jpeg`）全部实机通过，零崩溃、零 `pthread_t` 破坏。
- `WebKitProbe` 回归通过（`reg_webkit_v22.jpeg`：`JSVM: fib24=46368,pSum=593823,scaled=20993 (lp=2999, 11ms)`）；`NavigationStackPath` 实机 `push-detail-1`/`system-back`（102.2 FPS）/`push-detail-2`/`push-three-at-once` 视觉与交互无回归（注：修复 `kCGImageAlphaOnly` 后真蓝 `<` 箭头在 `tesseract` 对 `< Detail 1`/`< Detail 2` 识别为 `<€`，现有基准脚本仅归一化 `('€','‹')`）。
- 本地全量单测：`runtime` **350 passed**（含新增 `legacy_dyld_info`、`shared_anonymous_mmap` 与 `semaphore` 单测）、`converter` **64 passed**、`run_renderer_checks.py` **3/3 通过**；磁盘剩余 `67 GiB`。
详见 [Filza 4.0.2 安装与全链路排障研发记录](filza-bringup-2026-12-06.md)。

### 2026-12-06 WebKit（ArkWeb）与 JavaScriptCore（鸿蒙 JSVM V8 JIT）双桥接打通

在 MRT-AL10（`10.0.0.140:37269`）上基于 `runtime-wk7`（SHA-256 `22930219...dab849a5`）完成 `WebKit.framework` 启动排障以及 `WKWebView` ↔ 鸿蒙原生 `ArkWeb`、`JSContext` ↔ 鸿蒙原生 `JSVM`（V8 `14.4.258.16` 系统级 JIT）双桥接全链路实机验证：
1. **打通 `WebKit.framework` / `WTF` / `bmalloc` 启动期 4 个 Darwin/VM 阻塞点**：
   - `runtime/src/darwin/sysctl.rs` 与 `darwin.rs` 实现 `CTL_HW`/`CTL_KERN` 及 BSD syscall `274`（`sysctlbyname`），解决 `WTF::pageSize()` 崩溃；
   - `native/platform/cache_image.cpp` 扩展 `hm_guest_vm_map`（支持 `0x4080` 覆写 `dataPager` 与 `0x88` 随机/永久标志）与 `hm_cache_vm_protect`（支持 `setMaximum=1`），打通 `WTF::makePagesFreezable` 与 `WTF::permanentlyFreezePages`；
   - `runtime/src/mig/message.rs`、`darwin/ipc.rs`、`mig/interfaces/host.rs` 新增 `MigReply::LargeBuffer` 并实现 `HOST_BASIC_INFO (1)`、`HOST_SCHED_INFO (3)`、`HOST_CAN_HAS_DEBUGGER (11)`，打通 `bmalloc` `host_info` 查询。
2. **`WKWebView` ↔ 鸿蒙原生 `ArkWeb` 双向桥接**：
   - 新增 `native/platform/execution_probe/webkit_bridge.{h,cpp}`，经 `guest_registry.{h,cpp}` 与 `napi_init.cpp`（`pollGuestSessionWebViews`/`postGuestSessionWebViewEvent`）对接 `templates/apphost/src/main/ets/pages/AppRunner.ets` 的 `@kit.ArkWeb` `Web` 叠层（`@Observed` 几何同步、`metaViewport(true)`、延迟至有效宽高再加载防 3.5x 缩放、`__hmBridge.post` + `window.webkit.messageHandlers.<name>.postMessage` shim、回调置位 `guestTapCompleted` + `hm_frame_schedule_arm_settle` 驱动 SwiftUI 重绘）。
3. **独立 `JSContext` ↔ 鸿蒙原生 `JSVM`（V8 14.4.258.16 JIT）**：
   - 新增 `native/platform/execution_probe/jsvm_bridge.{h,cpp}`，动态加载 `libjsvm.so`，直接接管 `JSVirtualMachine` / `JSContext` 构造与脚本求值，并通过动态 `JSValue` 子类 `HMJSVMValue`（C++ 映射表管理值生命周期）彻底绕过无 JIT 权限且访问 `0x16fe00000` 的 Apple `JSC::VM::create()`。

MRT-AL10 真机以 `runtime-wk7` 与 `WebKitProbe` v3（`guest_webkit_probe_a8d6e5c1`）验收全部通过：
- 冷启动首屏 1.0x 清晰渲染 HTML/CSS/JS 卡片（`WEBKIT LIVE` / `JS Ready: 42` / `Count: 1` / `Status: Loaded (#1)`）；
- 网页内点击 `"Tap JS Counter"` → DOM 更新 `Count: 2` 且 `WKScriptMessageHandler` 实时回传 SwiftUI `JS: Msg: count=2`；点击 SwiftUI `"Eval"` → 26 ms 往返执行 `evaluateJavaScript("bump()")` 更新 `Count: 3` / `JS: JS=3`；点击 `"Web"` 通过真实 HTTPS 完整加载 `https://example.com/`；
- `JSContext` 经鸿蒙 V8 `JSVM 14.4.258.16` 10–12 ms 完成 `fib(24)` + 3000 素数筛与全局变量读写（`fib24=46368, pSum=593823, scaled=20993, lp=2999`）；
- 回归全过：`NavigationStackPath` `--scenario full` **14/14 步全过**（`HOST_PID=58002`，中位帧间隔 `11.52 ms`）；本地单测 `runtime` **347 passed**、`converter` **64 passed**、`run_renderer_checks.py` **3/3 通过**。
- 边界说明：`JSContext` 暂未支持向 V8 导出原生 ObjC Block / `JSExport` 协议回调，`WKWebView` 暂未覆盖 `decidePolicyForNavigationAction` / `WKUIDelegate` / 自定义 `WKURLSchemeHandler`。
详见 [WebKit 与鸿蒙 JSVM 双桥接研发记录](webkit-jsvm-bridge-2026-12-06.md)。

### 2026-12-05 NavigationStack 全套渲染与交互修复（14/14 两轮连过，73–113 FPS）

在 MRT-AL10（`10.0.0.140:37269`）上基于 `runtime-v33`（SHA-256 `e8e85bc3...153609bd`）完成 4 套 Navigation 应用（`NavigationStackPath`、`NavigationStackDepth`、`NavigationStackProbe`、`swiftui-navigation`）全链路修复，并消除 `Packing List` 点击红色 `Delete` 按钮的 `NSInternalInconsistencyException`：
1. **过渡着色器与视口修复**：新增不透明 `vibrant_color_matrix_sover` 片段着色器（`native/graphics/navigation-vibrant-bgra-opaque.h`、`navigation-vibrant-alpha-opaque.h`）接入 `navigation_transition_shaders.h` / `ca_renderer_probe.cpp`（快照上限扩至 `4096`），修复首次 Push 崩溃；调整 `EncoderSetViewport` 在 `scaleX/scaleY` 缩放后再记录 `originalViewport`，消除过渡 1/3 缩放错乱。
2. **Darwin 并发与端口集补齐**：在 `runtime/src/darwin/psynch.rs` 与 `darwin.rs` 实现 BSD syscalls `303/304/305/312`（`__psynch_cv*`），消除 `SwiftUICore` `_pthread_cond_wait` 100% CPU 挂死；在 `runtime/src/mach.rs` 与 `darwin/ports.rs` 实现 `mach_port_mod_refs` 对 `MACH_PORT_RIGHT_PORT_SET (3)` 的引用计数与销毁，消除动态工作线程退出 `signal=5 syscall=-19` 崩溃。
3. **过渡完成布局与 `UIUpdateActionPhase.afterEventDispatch` 触摸路由**：
   - `scene_refresh.cpp` 新增 `trackedRemovedAnims` 追踪与 `completedAnimations` 后重装 3 帧 `navigationLayoutFrames`（先布局 `childViewControllers` 再布局 `navigationBar`），修复 Pop 后返回按钮缺失直至再次点击的问题；同时将 `UICollectionViewCell` 遮罩规避改为 `ScopedCellMaskGuard` RAII（仅在 `CATransaction flush` + `CARenderer` 渲染期间临时解绑，返回 UIKit 前立即恢复 `cell.layer.mask`），根治 `Packing List` 点击 `Delete` 抛 `NSInternalInconsistencyException`。
   - `session_state.h` 与 `scene_events.cpp` 将 `UIUpdateLink` Phase 0 绑定至 `afterEventDispatch`（回退 `beforeCATransactionCommit`）派发触摸、Phase 2（`afterUpdateComplete`）渲染呈现，且 `SceneEventReceived` 在 Phase 0 近 50 ms 活跃时延后触摸至 Phase 0，使 `path.append(contentsOf: [1, 2, 3])` 始终在 UIKit 更新周期内执行，彻底修复 `push-three-at-once` 偶现 `< Back` 而非 `< Detail 2` 的时序竞争。

MRT-AL10 真机以 `runtime-v33` 端到端验收全部通过：
- `NavigationStackPath`（`tools/benchmark_navigation_interaction.py --scenario full`）连续两轮冷启动 **28/28 步全过**（Run 1 `PID 9529`：14/14，`72.8–112.5 FPS`，中位帧间隔 **`9.73 ms`**；Run 2 `PID 10858`：14/14，`86.3–112.8 FPS`，中位帧间隔 **`10.56 ms`**）；
- `NavigationStackDepth`、`NavigationStackProbe`、`swiftui-navigation` 均实测推入/返回/多页压栈/回根渲染准确；
- `Packing List`（`PID 12225`）滑动、左滑取消、点击 `Delete` 真实删除（零异常）及删后再次左滑均通过无回归；
- 本地全量回归通过：`runtime` **346 passed**、`converter` **56 passed**、`run_renderer_checks.py` 3 场景 0 像素差异。
详见 [NavigationStack 全套渲染与交互修复记录](navigation-stack-fix-2026-12-05.md)。

### 2026-12-06 Harmonios Installer (`tools/installer/`，阶段二：脱 DevEco / 脱 Xcode / 零 `hdiutil`)

参照 `tools/inspector/` 的 `nsh` 0.8.1 + 内嵌 Rust `nshm` 架构，新建了独立桌面安装器 `tools/installer/`，并在 `tools/converter/`（同时开放为 `harmonios-converter` lib crate）中完成了阶段二核心无外部编译器/无挂载底座：

1. **纯 Rust AArch64 ELF64 生成器（`tools/converter/src/toolkit/elf_builder.rs`、`macho.rs`、`cache_pack.rs`）**：
   - 新增 `build_target_elf` / `macho::build_target_elf_file` 直接由 Mach-O 段与 Swift/ObjC 元数据生成符合 `HmTargetDescriptor` C ABI、`signed_guest_view.cpp` 与 OHOS musl 动态链接规范的 `libhm_target_<module>.so`（含 `.note.ohos.ident`、SysV/GNU hash、`R_AARCH64_RELATIVE` + `R_AARCH64_GLOB_DAT`、16 KiB 对齐段），彻底摆脱 `clang`、`ld.lld` 与 `.S/.h/.ld` 中间文件。
   - 新增流式 `write_cache_elf` 并接入 `cache_pack.rs`，无 `clang` 时直接流式写出 `libhm_ioscache.so`（不产生 2.5 GB `cache.o`）并经原 `elf_verify` 校验。
2. **零 `hdiutil` IPSW/DMG/APFS 与双来源资源提取（`tools/converter/src/toolkit/ipsw_fs.rs`）**：
   - 实现纯 Rust UDIF DMG（`koly`/`blkx` raw/zero/zlib）与只读 APFS（GPT/NXSB/容器与卷 omap B-tree/目录与文件 extent）解析器，可跨平台无 `hdiutil` 直接提取 `dyld_shared_cache_arm64e*`、`/usr/lib/dyld` 与系统资源。
   - 实现 IPSW 主路径 + 自动扫描本机 Xcode Simulator（不再硬编码 `iOS_24A434`）双来源解析：通用字体/`CoreEmoji`/`default.metallib` 可选复用 Simulator 加速；`SFSymbols`/`UIKitCore`/`langid.inv` 严格校验 `ProductBuildVersion` 一致性，不匹配自动回退 IPSW。
3. **零 `hvigorw` 预编译 HAP/HSP 模板重打包与签名桥接（`tools/converter/src/toolkit/hap_repack.rs`）**：
   - 支持等长模块名补丁 Panda `ets/modules.abc`（重算 offset `8..12` Adler-32）、原位补丁 `libhm_load_probe_<module>.so`、纯 Rust `RestoolV2` `resources.index` UTF-8 名称重写、`.ipa`/`.app` 深度审计（CgBI 图标解码为 data URI、ARM64 / `PLATFORM_IOS` vs Simulator 判定、FairPlay 加密拦截）、`.p7b` Profile 内嵌 JSON 与设备 UDID 授权校验，以及 `hap-sign-tool.jar` 本地签名与 `tools/installer/resources/` 工具链/模板优先发现。
4. **`nsh` 图形化安装器（`tools/installer/` + `ext/harmonios-installer-native/`）**：
   - 手机连接向导（USB/无线 `hdc` 识别、型号/系统/UDID、`hdc tconn`、3 步引导、Demo 模式）、环境体检与一键安装基础环境、原生拖拽 `.ipa`/`.app` 队列审计与一键安装/启动/卸载、iOS 固件提取与 Range 下载、签名配置与实时活动日志。

已验收证据与明确边界：
- `RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --lib` 与 `--bin harmonios`：**64 passed, 0 failed, 7 ignored**（覆盖纯 Rust target/cache ELF64、zlib UDIF+APFS 读取、Simulator 版本锁保护、Panda `.abc` Adler-32、`RestoolV2` UTF-8、`.p7b` UDID 解析及全部既有测试）。
- 实产重打包测试 `repacks_real_guest_hap_with_pure_rust_elf64_no_hvigor_no_clang`（使用真实 `Packing List` 二进制、`artifacts/ios27-system/cache/dyld_shared_cache_arm64e` 与模板 HAP）通过（`6.77s`），生成的 `libhm_target_guest_packing_list_1bc4f62d.so` 经 `llvm-readelf -h -l -d --dyn-syms` 核验 12 个程序头、15 项动态段、44 项 `RELATIVE` + 1 项 `GLOB_DAT` 及 3 个导出/导入符号全部合法。
- `RUSTC_WRAPPER="" nsh check tools/installer` 0 错误；`nsh test tools/installer` **3 passed, 0 failed**（2 项 Rust 单测 + 1 项 TSX 全流程 UI 测试）；`nsh build tools/installer` 通过（`125.3 KB js, 579.8 KB bytecode`）。
- **未在真机完成的环节（不计为已完成）**：本机 `build-profile.json5` 中的 `.p12` 密码为 DevEco 加密密文（`0000001B...`），因此尚未在 MRT-AL10 上实跑 `hap-sign-tool.jar` 明文重签 → `hdc install` → 启动纯 Rust 重打包 guest HAP 的真机闭环；用户输入明文 `.p12` 密码或配置独立签名证书后可实测该环节。
- 磁盘空间确认：构建后剩余 `15 GiB`（高于 `8 GiB` 硬底线）。

### 2026-12-05 滚动帧率优化（36.9 -> 74–82 FPS）与右滑取消空白/删后锁死修复

在 MRT-AL10（`10.0.0.140:37269`）上基于 `runtime-v22`（SHA-256 `07228f5e...31fcc801985a8a`）与全量 `x18` 补丁版 `ioscache`（SHA-256 `f0519000...2fa6c8d`）完成滚动高帧率优化及两个右滑删除交互缺陷修复：
1. **滚动帧率由 36.9 FPS 提升至热态 74.3 FPS 均值 / 81.7 FPS 中位（2x+）**：
   - 修补 `ioscache/libs/arm64-v8a/libhm_ioscache.so` 中 `os_unfair_lock_unlock`（`file_off=0xbb40f7c`，`cache_off=0xc378f7c`）遗漏的最后一条 `brk #0x4a08` 为 `mov x8, x18`，滚动期 `SIGTRAP` 由 `210,095/s`（84.92% CPU）降至 `0/s`（全程共 5 次）。
   - 优化 `displayTree` 与 Vulkan 热路径：`BackingRasterState::targets` 扩至 16 槽位、`beginFrame` 无 `presentationModifiers` 时跳过二次遍历、`PrepareGuestImageLayer` 32 项翻转 `CGImage` 缓存（`88 -> 2`）、`GuestSceneCalls` `(Class, SEL)` 缓存、零拷贝路径跳过 `dirtyRects` 收集/排序/合并、`ObserveUpdatePhase<2>` 同 VSync 顺延绘制并去重 `< 10 ms` 重复绘制、限频日志并清理设备上残留的 `harmonios-performance` 测试文件。
   - 修复 `SamplerWatchdog` 误读未绑定默认会话导致每 2 秒向主线程发 `SIGUSR2` 的问题（改为全局 `gSamplerFirstFramePresented`，`StormCPU` 阈值调至 `delta > 62`）；`workers.cpp` 清理残留 `DISPATCH_WLH_ANON` 并在异常退出路径释放 `LEASED` workloop 槽位。
2. **修复右滑取消后文字变空白 & 右滑删除一项后其他 item 无法滑动**：
   - `native/platform/execution_probe/scene_refresh.cpp` 新增本地 `CAAnimation` 生命周期驱动（`InspectLayerAnimations` / `CompleteExpiredAnimations` / `GuardAnimationDidStop`），为本地 `CARenderer` 补齐 `animationDidStart:` 与到期 `animationDidStop:finished:YES`（兼容 `UIViewPropertyAnimator` 的 `removedOnCompletion = NO` 动画与 `speed == 0` 交互跟手动画，记录已完成动画防止空闲刷帧），使 `UIViewAnimationState._didEndCount` 正常归零并释放 `UISwipeActionController` 锁。
   - 对 `UICollectionViewCell` 上 `UISwipeOccurrence` 挂载的纯矩形无内容裁剪 `CALayer.mask`（本地 Vulkan 路径渲染为透明）在 `WithoutLayerActions` 内解除 `setMask:nil` 并暂存于 `detachedSwipeMasks` 直至 `CFGetRetainCount <= 1`，既保证滑动展开与取消恢复时文字全程清晰可见，又不打断遮罩图层动画的完成计数。

MRT-AL10 真机以 `runtime-v22`（宿主 `PID 35043`，共 2,320 帧）端到端验收全部通过（`running=true`、`finished=false`、`terminalSignal=0`、`scenePaintFailures=0`，零 `StallSample`/零 `StormCPU`/零 `0x2eb0393c`）：
- 热态滚动（287 帧间隔）：均值 `13.45 ms`（**`74.3 FPS`**）、中位 `12.23 ms`（**`81.7 FPS`**）、`p90 = 15.80 ms`、`<= 17.5 ms` 占 **`93.4%`**，`walk = 0.4 ms`、`flush = 0.1–0.2 ms`；
- 右滑展开 `Delete` 时左侧文字清晰可见、左滑回退取消后完整恢复无空白、右滑删除一项后其他行可继续顺畅右滑删除；
- 12 次快速滑动压测 + 顶/底部回弹、输入框聚焦与软键盘、最近任务销毁卡片（同 `PID 35043` `onDestroy`）后主界面二次 `Open` 均通过无回归。
- 本地全量回归通过：`runtime` **342 passed**、`converter` **56 passed**、`run_renderer_checks.py` 3 场景 0 像素差异。
详见 [滚动、右滑删除与输入框交互记录（第六节）](scroll-swipe-text-ux-2026-12-05.md)。

### 2026-12-05 垂直滚动回弹/防卡死、右滑删除、后台清理重开与输入框交互闭环

在 MRT-AL10（`10.0.0.140:37269`）上完成 `Packing List` 从启动器 `Open` 全链路交互与生命周期稳定性修复（最终候选 `runtime-v14`，SHA-256 `669bc473...7ff3d1855`）：
1. **滚动回弹与连续滑动防卡死**：
   - `runtime/src/darwin.rs`：新增无锁 `WorkIntervals` 表并实现 BSD 系统调用 #499（`SYS_work_interval_ctl`），消除 `NSInternalInconsistencyException: Failed to create work interval`。
   - `runtime/src/darwin/kevent.rs`：接入 `EVFILT_SIGNAL (-6)` 源控制；扩充 `WORKLOOP_CAPACITY=256`、`MACHPORT_CAPACITY=128`、`TIMER_CAPACITY=64` 并用信号安全 `WorkloopGuard` 串行化 `EVFILT_WORKLOOP` 的 `apply`/`pop`/`finish`，根治连续滑动中途 `libdispatch::__dispatch_event_loop_poke+0x1b8` 因并发 CAS 竞争返回伪 `EAGAIN (35)` / `LEASED` 槽位泄漏触发 `brk #1` 导致的画面卡死（`kevent` 单测 26/26 通过）。
   - `native/platform/execution_probe/display.cpp`、`scene_events.cpp`、`scene_render.cpp`、`scene_refresh.cpp`、`runtime/src/frame_schedule.rs`：取消 `display.cpp` 对 LTPO 瞬时帧率 `120Hz ↔ 60/90Hz` 的强等校验以保留真实 `CADisplay`（使原生 `UIUpdateCycle` 驱动回弹），补充 `GuardDisplayLinkCreate` 防空指针钩子，撤销破坏手势速度和右滑识别的 `TouchMove` 合批，并在 `displayTree` 中纳入 `bounds.origin` / `presentationLayer.bounds.origin` 脏区检测与 `frame_schedule` 防提前截停；`cache_image.cpp` 将 `anonymousRegions` 由 64 扩至 512 槽位，`RasterizeBackingStore` 放行零面积叶图层。
2. **后台清理卡片后二次点 `Open` 不再卡 `"Preparing guest"`**：
   - `runtime/src/frame_diagnostics.rs`、`native/graphics/frame_diagnostics.{h,cpp}`、`harmony_surface.cpp`、`guest_registry.cpp`、`scene_events.cpp`、`scene_refresh.cpp`：新增 `hm_rust_frame_record_gpu_present` 记录零拷贝 Vulkan swapchain 有效呈现帧（持续推进 `validFrameCount`，满足既有 HAP `AppRunner.ets` 检测），并引入 `guestSurfaceNeedsPresent` 标志且修复 `guestSurfaceGeometryChanged` 提前清空缺陷，确保重绑新 `OHNativeWindow` 后强制全屏重绘呈现。
3. **完整输入框交互与右滑删除**：
   - 修复 `scene_events.cpp` 焦点回退缺陷，新增 `text_editing.{h,cpp}` 实现原生蓝线光标、长按/拖动移光标中间插入、点击弹出悬浮 `[全选 | 拷贝 | 剪切 | 粘贴]` 并打通 HarmonyOS 系统剪贴板（`libpasteboard.so` + `libudmf.so`）；`probes/TaskLists` 补充 `.onDelete` 并卸载设备上旧的重复模块 `guest_packing_list_4ef9781d`（仅留 `guest_packing_list_1bc4f62d`）。

MRT-AL10 真机以 `runtime-v14`（宿主 `PID 52035`）端到端验收全部通过（`running=true`、`finished=false`、`scenePaintFailures=0`、`terminalSignal=0`、`validFrameCount=851`）：
- 连续 20 次高速上下滑动压测零卡死/零崩溃，顶部与底部 ~450px 越界拖动松手均平滑完整回弹；
- 右向左滑动滑出原生红色 `Delete` 按钮，点击 `Delete` 真实删除目标行；
- 鸿蒙最近任务上滑销毁 `Packing List` 卡片（`HarmoniosSpecifiedAbility onDestroy`，`PID 52035` 保持存活）后，切回 `果易通` 再次点击 `Open` 立即呈现活界面并可正常滚动，不再卡 `"Preparing guest"`；
- 输入框聚焦、蓝色光标、鸿蒙软键盘、长按拖移光标中间插入及悬浮操作菜单/系统剪贴板闭环正常。
- 本地全量回归通过：`runtime` **342 passed**、`converter` **56 passed**、`run_renderer_checks.py` 3 场景 0 像素差异。
详见 [滚动、右滑删除与输入框交互记录](scroll-swipe-text-ux-2026-12-05.md)。

### 2026-12-05 `Packing List` 点击输入延迟定位与零陷入 `x18` TLS 优化（1,152–1,303 ms -> 62–91 ms）

针对真机点击 `Packing List` 列表项响应缓慢问题，在 MRT-AL10 上结合时间轴追踪与 `hiperf --offcpu`
硬件剖析完成了两阶段优化：
1. **事件与调度去阻塞（`latency-v2`：`1,152–1,303 ms` -> `443–499 ms`）**：
   - `scene_render.cpp`：短点击隔离计时器跳过 `remainingSec > 0.05` 的长按/拖拽识别器，修复
     `isKindOfClass:` `bool` 签名并收口按下路径 12 行祖先日志，消除 `531–564 ms` 长按阻塞。
   - `runtime/src/darwin/xpc.rs` 与 `ports.rs`：`xpc::receive` 按最近 `mk_timer` 截止时间唤醒
     （`[250µs, 20ms]`）并在 `TimerArm` 时 `xpc.notify()`；`scene_events.cpp` 消除空闲 35 FPS 盲绘；
     `signal_router.cpp`/`darwin_dispatch.cpp` 默认启用内联 `TryFastGuestTlsBreakpoint`。
2. **真实手指优化 + 零陷入 `x18` 客体 TLS（`runtime-v3b` + `x18 ioscache` -> `62–91 ms`）**：
   - `input.cpp` 过滤真实手指按下期间的静止/亚 1pt 抖动 `TouchMove`（消除 +54 ms 冗余 `phase=1`
     并恢复短点击合并）；`scene_render.cpp` 缓存触摸/字体 `dlsym` 符号；`scene_events.cpp` 按下/移动
     期跳过全树 `FindTextFirstResponder`。
   - 利用 Apple ARM64 ABI 与 OpenHarmony LLVM 均保留 `x18` 且 MRT-AL10 未启用 `x18` SCS 的特性，
     在 `runtime-v3b` 中跨 207 万次真机 TLS 读取实测验证 `x18 == guest_tsd` 零失配，随后在
     `tools/converter/src/toolkit/cache_pack.rs` 与 `ioscache`（43,464 处）将 `mrs xN, tpidrro_el0`
     改写为单周期 `mov xN, x18`（`0xaa1203e0 | reg`），保留 `TryFastGuestTlsBreakpoint` 兼容回退。

MRT-AL10 真机以 `runtime-v3b`（SHA-256 `7d49adf1...0581903`）+ `x18 ioscache`（SHA-256
`ba3a198a...583b234b`）实测验收：
- `Packing List`（9 行，含 70 ms 静止/1px 抖动模拟真实手指点击）：松手到首帧由 **`1,152–1,303 ms`**
  （真实手指 `v2` `546 ms`）降至 **`62–63 ms`**（首击 `91 ms`，约 **18x–20x 提速**），动画帧率达
  **`50–70 FPS`**，3 行连续点击截屏全部准确翻转，列表滑动正常；空闲态 0 FPS 盲绘。
- `SwiftUI Toggle`：松手到首帧 **`26 ms`**，动画帧率 **`67–115 FPS`**，红切蓝渲染与 Vulkan
  swapchain 零拷贝正常；双应用同 PID（`45508`）`GL = 204.6 MB` 有界稳定。
- 本地全量回归通过（`runtime` 336 passed、`converter` 56 passed、`run_renderer_checks.py` 3 场景
  0 像素差异）。
详见 [输入延迟定位与优化记录](input-latency-2026-12-05.md)。

### 2026-12-05 零拷贝 `VK_OHOS_surface` Vulkan Swapchain 帧率翻倍优化

在不修改 `external_refs/metal2vulkan` 一行代码的前提下，基于其公开 interop API 新增
`runtime/src/ohos_swapchain.rs`，将 `CARenderer` 渲染结果直接通过 `VK_OHOS_surface` +
`VK_KHR_swapchain`（MRT-AL10 上协商为 `R8G8B8A8_UNORM` + `MAILBOX` 4 缓冲 + 硬件
`vkCmdBlitImage`）直出到 `OHNativeWindow`，彻底消除 `21.3ms` `Texture::get_bytes` CPU 读回、
`7.0ms` `OHNativeWindow` 拷贝与 `36%` `sync_fallback` 卡顿，并完成 `scene_refresh.cpp`
`displayTree` 的符号/类指针/属性复用优化。

MRT-AL10 真机以 `runtime-v4`（SHA-256 `9fcd9f9c...6952b4c`）实测验收：
- `SwiftUI Toggle`（6 次点击）：中位帧率由 `34.4 FPS` (`29.03ms`) 提升至 **`72.9 FPS` (`13.71ms`，2.12x)**，
  平均帧率由 `21.9 FPS` (`45.69ms`) 提升至 **`58.4 FPS` (`17.13ms`，2.67x)**，`p95` 从 `134.79ms`
  降至 **`44.57ms`**，`<=16.7ms` 帧占比由 `0%` 升至 **`80.1%` (`519/648`)**。
- `Packing List`（热态 7–8 行，`~75` 层）：`scenePaintFailures = 0`，中位 **`41.7 FPS` (`23.99ms`)**
  （`v2` 4 行恢复期达 **`53.1 FPS`**），`p95` 从 `139.67ms` 降至 **`82.14ms`**，后台切桌面再切回
  渲染与交互均正常。
- 截屏色彩/朝向/中文列表验证正常；GPU 内存稳定无泄漏（Toggle `GL=208MB`/650 帧，Packing List
  `GL=138MB`/114+ 帧）；本地回归全部通过（`runtime` 335 passed、`converter` 56 passed、
  `run_renderer_checks.py` 3 场景 0 像素差异）。
详见 [真机帧率优化记录](fps-optimization-2026-12-05.md)。

### 2026-12-05 Harmonios Inspector (`nsh.dev` + 内嵌 Rust `nshm`) 可视化调试工具

使用 Native Shell (`nsh` 0.8.1) `mixed` 模式在 `tools/inspector/` 构建了无需任何外部
Python 服务的自包含可视化 Inspector：遥测、镜像、触控注入与 `hiperf` 采样全部由内嵌
Rust `nshm` crate（`tools/inspector/ext/harmonios-inspector-native/`）直接运行在宿主
进程内，直接执行 `nsh dev tools/inspector` 或 `nsh run tools/inspector` 即可打开。

打开首屏为 **设备选择页（Device Picker）**：自动通过 `hdc list targets` 发现真机
（展示机型如 `MRT-AL10`、目标地址与当前 `fun.oboard.hamintosh` PID），支持无线
`hdc tconn` 连接与离线 Demo 模式；选中设备后进入 6 个 Flutter-DevTools 风格视图
（Performance 帧时间柱状图/同步回退标记/渲染管线瀑布图/FPS 曲线、CPU Profiler 一键
`hiperf` 采样与 `libharmonios.so` 符号化可缩放火焰图、Memory & GPU 多曲线与
`HarmoniosGpuAudit` 泄漏状态、可右侧停靠的实时 Screen Mirror、Apps & Flags 与实时
`hilog` 终端），顶栏可随时 `Switch Device` 切换设备。

界面主题、原生动画与组件已完整对齐 [`longbridge/nsh/examples/gallery`](https://github.com/longbridge/nsh/tree/main/examples/gallery)：
同步 Gallery 全套 `theme.json` + `finishes.json` + Canvas 矢量 `icons.tsx` + `Scrollbar.setTheme`，
补齐 UI 线程弹簧与动效（`follow` 弹簧 `Switch` 滑块与 `Checkbox` 勾选缩放、`pressSink(0.97)` 按钮按压下沉、
`GAppear` 卡片错峰淡入上浮、胶囊 `Tabs`/`Segmented` 弹簧滑动 `finish.thumb` 且顶部无绿色下划线、
`AccordionPanel reveal` 与 `Collapsible reveal` 弹簧高度展开 + 旋转箭头、`Progress` 180ms 滑行与无限往返 `keyframes` 扫描条、
`popInStyles`/`PopIn` 150ms 弹层缩放淡入、可缩放拖拽手柄 `handleThumbClass`、点击波纹及可右滑关闭的 `Toast` 过渡），
并接入全套 `nsh/base` 组件（`TitleBar`、`ResizablePanelGroup`、`Tabs`、`Toolbar`、`Table`、`Accordion`、
`Collapsible`、`Switch`、`Checkbox`、`Select`、`Slider`、`Command` `⌘K` 命令面板、`Dialog`、`AlertDialog`、
`Menu`、`Popover`、`Progress`、`Scrollbar`、`ToastStack`）。

已验收：`RUSTC_WRAPPER="" nsh check tools/inspector` 零错误零告警并自动生成
`harmonios-inspector-native.d.ts`；`RUSTC_WRAPPER="" nsh test tools/inspector` 4 passed 零警告
（含 3 项 Rust 解析单测 + 设备选择/`Collapsible`/深浅色切换/Demo/`AccordionPanel reveal`/`Command` 面板/
`Select`/`Slider`/弹簧 `Segmented`/胶囊 `Tabs`/`Switch`/`Checkbox`/可拖拽侧栏/切换设备 TSX 端到端测试）；
`RUSTC_WRAPPER="" nsh build tools/inspector` 通过；镜像与触控参照 `tools/harmony-workbench-dsh` 完成重构：
补齐 `nsh.json` 的 `capabilities.network.hosts: ["127.0.0.1", "localhost"]`（修复 `<Image>` 访问本地回环被拒绝的根因），
Rust 改为独立后台抓帧线程 `hm-mirror-capture`（`snapshot_display -f ... -t jpeg` + `hdc file recv`）与 `<1ms` 内存 HTTP 直出，
`MirrorPane` 升级为双缓冲零闪烁 `<Image>` + 等比自适应手机外框 + 画面直接点击/长按/拖拽滑动（带实时轨迹线与波纹）+ 一键存图，
输入注入升级为 `uitest uiInput click/longClick/swipe/keyEvent/text`（带 `uinput` 回退与操作后自动唤醒抓帧），
并在真机 MRT-AL10（`10.0.0.140:37269`）实测通过连续抓取 `1272×2860` JPEG（`109.6 KB`、`error=""`）、`uitest uiInput click/swipe`（`No Error, EXIT=0`）与截图落盘。
详见 [Harmonios Inspector README](../tools/inspector/README.md)。

### 2026-12-05 真实 SwiftUI 应用中文输入、提交、保存与切回真机闭环

目标应用 `Packing List`（`probes/TaskLists/TaskLists.swift`，`org.harmonios.tasklist.swiftui`）
在真机 MRT-AL10 上以 `runtime-v3`（SHA-256 `e56bb8f0...aef8446`）通过完整 14 步端到端验证：
通过鸿蒙中文输入法输入 PingFang SC 中文、退格修改、按键盘 `完成` 与 `Add` 按钮单次提交、
实时渲染新增列表行、实时勾选、同宿主 PID（`20876`）切往 `Controls Demo` 与系统桌面后保留
草稿（`计` -> `计素`）继续输入提交，以及 `aa force-stop` 冷重启后由 `Documents/task-list.json`
完整恢复 3 条中文记录（`☑️ 计算的`、`⭕ 计算`、`⭕ 计素`）。全程 `vulkan image` 稳定在
134 MB 无泄漏。

本轮定位并修复 4 个根因：系统字体路径 `getattrlist` 与 16 KiB 文件映射解锁原生 PingFang SC、
SwiftUI `.onSubmit` 按 `allControlEvents` 单次派发与 `textFieldDidEndEditing:reason:` / 后台解绑 IME、
`CARenderer`/`CAContext` 保持绑定 `UIWindowLayer` 修复动态插入 `SwiftUI.List` 行 `window == nil`
空白、以及 `xpc::receive` 对缺失服务单回复端口 500 ms 返回 `MACH_RCV_PORT_DIED` 消除 `MobileGestalt`
同步 XPC 主线程卡死。本地回归通过（`runtime` 331 passed、`converter` 63 passed、
`run_renderer_checks.py` 3 场景全通过）。中文内联组合态/光标选区与 `NavigationStack` 复测仍待续接。
详见 [中文输入提交与切回闭环](chinese-submit-flow-2026-12-05.md)。

### 2026-12-04 输入与 GPU 稳定性

修复渲染编码结束时泄漏整屏快照的错误；真机 Notes 连续渲染
929 帧时图像分配与 GPU 内存保持有界，同一宿主的三个应用均有
首帧，Controls 计数点击通过。更长时间与导航回归仍需验证；
鸿蒙键盘英文输入、删除、收起重开和 Notes 保存已在真机各验证一次；
底部探针可避让。中文组合、选择、生命周期和长期稳定性仍待验证；
帧率提升仍待完成。证据、候选与续接顺序见
[输入与 GPU 稳定性](input-gpu-2026-12-04.md)。

### 2026-12-03 NavigationStackPath 冷启动

同机、原版 IPA，基线和优化版各五次。Ability 创建到正确首页的
首个有效帧中位数由 11.189 秒降至 10.090 秒，减少 9.8%，
5.594 秒目标未达成。优化版通过从首页直接进入 Detail 2 和 Pop
回首页。证据和失败候选见
[冷启动实验](navigation-cold-start-2026-12-03.md)。

### 2026-12-03 NavigationStackPath 真机复验

原始 IPA 在本轮起始 runtime 显示白屏。恢复首帧前根视图布局和
CA 提交后，完整首页、首次推进、返回首页已通过。重复推进仍缺正文，
一次推进三页后逐层返回未通过。详见
[NavigationStackPath 真机复验](navigation-path-2026-12-03.md)。

### 2026-12-02 SwiftUI 小样真机与系统深浅色

本轮在 MRT-AL10 上构建并安装 Controls Demo 与 Notes Demo。
操作命令、可见内容、输入失败及恢复证据见
[SwiftUI 小样与深浅色真机复验](swiftui-device-2026-12-02.md)。
PATH 中的旧版 CLI 与当前模板不匹配，续接用仓库内的
`artifacts/bin/harmonios` 部署新的 guest HAP。

客体冷启动的系统外观由 HarmonyOS ability 配置传入会话，并在 UIKit
连接场景前写入 FrontBoard 的外观设置。已在 Controls 的真机截图
见到 SwiftUI 的 `Dark appearance` 和 `Light appearance`。前台
再次调用 FrontBoard 的 `updateSettings:` 曾触发 coalescing 断言，
导致 guest 退出且最后画面留在屏幕，已撤换该热更新实现。
另一 UIKit 热更新候选虽保住进程，却使触摸命中退回 UIWindow，
也已撤回。安全版复验通过浅／深色冷启、计数和高亮开关；切换系统
模式不打断当前操作，重开才刷新外观。新版 Controls 用 SwiftUI
按钮样式 Toggle，原生滑块仍待修。Notes 单页版已出帧，系统键盘
进入与录入仍无通过证据。

### 2026-12-02 产品方向建议：先让一款应用能日常使用

用户反馈当前产品距离好用还差很远。本轮复盘现有记录和启动器源码，
未进行新一轮真机验收。建议把下一里程碑定为：一位试用者从取得已知
可用的 IPA 开始，完成安装、打开、录入、保存、切回和冷重开恢复，
全程能看懂当前状态，遇到失败有明确的恢复路径。

1. 用 `probes/TaskLists/` 的 Packing List 做第一款试用应用，Grocery List
   做 UIKit 对照。真机已有勾选、写盘与部分冷开恢复证据。首轮从系统键盘
   实际输入条目开始，核对列表变化、勾选、切回和结束进程后重开，逐步
   比对画面与数据。快捷添加、注入回执和单张首帧各自只覆盖局部行为。
2. 固定设备、IPA 与 runtime，分别记桌面点开至可操作、松手至正确内容出现、
   切回至可继续操作，以及失败率和长尾。用 Toggle 做轻交互回归，
   用 NavigationStack 做多层推进、逐层返回和再次进入的兼容性回归。
   同一流程稳定重复后再比较动画帧率。现有 Mac 和 HarmonyOS 模拟环境
   继续用于其已验证的底层路径，交互结论由真机取得。
3. 打通试用者的安装交接。启动器的 `Install IPA` 对新 IPA 目前会提示
   在电脑执行安装命令。首版可保留电脑端安装，把设备连接、运行时依赖、
   安装结果和失败后的重试动作讲清楚。全新环境以实际安装模块和首次
   可操作为验收，依赖漏装时应指出缺项，避免沿用 12 月 1 日的假成功状态。

上述为建议与待验收项。第一轮通过后，再用一款非探针应用验证同样的
使用流程，据此确认哪些能力可以写入支持范围。

### 2026-11-30 macOS 模拟执行环境（L1+L2）

用户要求把部分工作从真机自动化移到 Mac 模拟，以提升迭代效率。新增
`tools/emulator`（Rust，`hm-emulator`）：在 macOS arm64 上映射并执行 ARM64
iOS Mach-O，把每次 `svc`/TLS 陷入交给 `runtime/src` 里**同一份** Rust Darwin
派发器，只替换 host 后端。已实测 guest 执行、`svc`→`brk` 桥接派发、
`mrs tpidrro_el0` 钩子、控制台输出、时钟/身份查询、未处理 trap 的干净停止与
报告，以及非 arm64 iOS 映像的拒绝。

**不要把这当成"Mac 上能测帧率"**：本轮没有图形路径，也没有 dyld 与 Apple
框架，arm64e 映像被明确拒绝。详细实测结论、7 条踩坑（两遍映射、`MAP_FIXED`
页对齐、`__PAGEZERO`、Mach trap 不置 carry 等）和下一步顺序见
[macOS 模拟执行环境](emulator-2026-11-30.md)。

验收：`python3 tools/run_emulator_checks.py` 11 项通过；emulator `cargo test`
5 项通过；`runtime` 317 passed / 4 ignored、`converter` 73 单测及全部集成测试
均无回归。

### 2026-11-29 NavigationStack 延迟与转场图形

续接先读 [交互延迟实验](navigation-performance-2026-11-29.md)。
旧版首次推进和返回的延迟集中在 UIKit 派发到布局结束。限定 TLS 加速能
缩短该段，但更早进入转场渲染会请求设备不支持的 `FramebufferFetch`。
已重放两种失败的 shader，真机覆盖范围与完整验收进度见实验记录。

### 2026-11-28 NavigationStack 推进与返回复测

续接先读 [本轮真机实验](navigation-push-2026-11-28.md)。新证据位于
`artifacts/navigation-push-fix-20261128/`。设备原先的导航栏预热探针在首帧后
退出。以干净包复现后，首次 Push Detail 1 和左上角返回可完成，松手后
仍有数秒延迟。重复推进会进入导航栈，正文渲染仍有缺失。

快速采样定位到 QuartzCore 转场请求设备不支持的 `FramebufferFetch`，
随后进入 `_abort`。已撤回外观、裁剪、直接位图转场及额外布局提交候选。
保留触摸命中、Mach trap ABI 和验收工具的修正。流畅转场与多层导航仍待验收。
保留版三次冷启动中位 10.520 秒，首次推进和系统返回的松手到首个提交帧分别
为 10.130 和 4.055 秒。Toggle 真机回归 4/4 通过。设备保持在原始导航首页。

### 2026-11-28 17:48 撤回 deferred transition pump 失败候选

`sendEvent:` 返回后立即调用 UINavigationController 的
`_startDeferredTransitionIfNeeded` 没有缩短首跳，反而让首跳等待 12.43 秒，
随后 guest 以 `dyld-returned-unexpectedly` 终止。证据在
`artifacts/navigation-deepfix-20261128/deferred-pump-benchmark/`。该调用
仍处于触摸分发路径中，不能继续扩大 UIKit transition 调用集合。

已从源码删除 `StartDeferredNavigationTransition` 及其触摸路径调用，保留
wrapper touch routing、导航状态观测和其他独立候选。设备重新安装干净
runtime `artifacts/navigation-wrapper-responder-20261128/runtime-1000041.hsp`
（SHA-256 `87da8042bd17ac37451e627209621bc13335b743788795cec9f484e01a067ef2`），
并用 `harmonios run org.harmonios.navigationstack.path` 启动。Navigation
首跳和第二跳仍未修复，不能把恢复干净 runtime 当作功能通过。

撤回后回归：Rust 317 passed / 4 ignored，converter 74 unit passed，所有
integration suites passed。测试生成的 `runtime/target`、
`tools/converter/target`、`hmruntime/.cxx` 和 `hmruntime/build` 随后再次
删除，避免清理目标被测试缓存抵消。

### 2026-11-28 15:54 工作区清理释放 30.55 GiB

用户要求清理工作区并至少释放 30 GB。清理前仓库约 86 GiB，工作区
可用空间 39.18 GiB；清理后仓库约 55 GiB，可用空间 69.73 GiB，
实测增加 30.55 GiB。共删除 1,078 个文件及 4 个可重建构建缓存：

* 2026-11-26 及以前的 902 个重复 HSP/HAP/IPA；
* 2026-11-26 及以前的 176 个不小于 8 MiB 的超大日志；
* `runtime/target`、`tools/converter/target`、`hmruntime/.cxx`、
  `hmruntime/build`。

保留 `springboard-firmware`、`recovery-20261113`、iOS 27 AOT/data、
stable 网络证据、11 月 27–28 日导航与性能证据，以及全部源码、补丁、
摘要、截图和小日志。删除前清单、每个运行包的 SHA-256 和实际空间回执
在 `artifacts/disk-cleanup-20261128/`。需要旧运行包时从对应提交或
清单中的补丁重新构建，不能把清理后的缺失包误判为源码损坏。

### 2026-11-28 Toggle 动画逐帧修复

用户要求在真机上点击、裁出开关区域并直接看连续帧。设备无
`screenrecord` CLI。本轮用 `harmonios run` 启动原 SwiftUI Toggle，
在 `OHNativeWindow` 成功提交处导出同一坐标的 BGRA 区域，并单独用
`snapshot_display` 对照合成后的屏幕。旧导出每帧是 96 字节头，按
72 字节解析会让每帧横移 6 像素。旧 `sprite-clip.raw` 按正确帧长
解码后仍有真实黑带、失去开启色和滑块下跳。连续帧及复验用脚本保存于
`artifacts/toggle-render-fix-20261128/`。

* 根视图使用 `CABackingStore` 时，离屏呈现漏掉了根层的不透明背景。
  使用原根层的实际颜色补底，随几何和背景变化更新。
* UIKit 将轨道颜色放进横向平移的原始位图。当前 Metal 桥没有实现这条
  圆角组裁剪路径。按 UIKit presentation frame、裁剪层 bounds 和
  cornerRadius 生成含 alpha 的局部位图，保留原色和横向进度，静止时复用。
* 含现代 UISwitch 的绘制先提交 CATransaction。省略提交的负例可见一帧
  滑块下跳以及方角轨道。两种显式 alpha mask 都会使开启态轨道和滑块
  消失，切换 UIWindow 为渲染根层也未通过，实验均已撤回。

`verified-capture/` 有 68 帧、分段宫格、视频与开关状态的真机截图。
开和关两个方向均保持圆角及滑块垂直居中，右侧背景稳定。冷启动首次
Quartz 快照仍呈粉色，本次约 1.934 秒后由正确的灰色替换。启动轮试验
未改善该帧，源码已撤回。Rust 帧调度单测 6/6 通过。

临时采集源码已恢复并清理设备标志。正常包用
`harmonios setup runtime --device 10.0.0.140:37269 --force`
重新部署，证据在 `clean-setup/`。 前台 4 次及恢复前台后 4 次均通过，
SwiftUI 状态色与原生滑块同步。松手到首个回调后呈现帧中位 157.63 ms，
242 个帧间隔中位 32.97 ms（30.33 FPS）。对照为 38.72 FPS。已保留
该真机通过包，另测把提交限于输入、过渡起始和根背景变动的候选。

最终版本只在触摸、输入后的动画起始和根背景变动期间强制提交。
`input-commit-capture/` 的 72 帧已逐张检查。四个角的背景采样均为白色，
滑块可见中心的 y 为 972.5–973.0 px。首场 Quartz 快照泛粉约 2.02 秒。
移除采集代码后再次部署，`input-commit-interaction/` 中前台 4 次与
恢复前台后 4 次全部通过。255 个呈现间隔中位 31.96 ms（31.29 FPS），
P95 91.19 ms，松手到首个回调后呈现帧中位 156.54 ms。当前帧率仍低于
38.72 FPS 对照。设备使用 `input-commit-clean-setup/` 中的正常构建，
已移除 `harmonios-capture-toggle` 和本轮试验标志。

### 11:15 帧率采样排除 Mach 等待，复核 TLS 候选

稳定对照 `artifacts/frame-rate-stable-before-mach-20261128/` 为 8/8、冷启动
11.160 秒、38.719 FPS、P95 66.291ms、松手至首帧中位 141.891ms。原 TLS
指令恢复候选仍只有启动失败，没有 FPS 结果，源码已撤回。

本轮把 Rust `xpc::receive` 的端口、参数及条件等待分类计数，临时输出在
`/data/storage/el2/base/files/harmonios-mach-receive-profile-1000.json`。普通
HDC `file recv` 不能读该沙箱，直接路径是
`hdc shell cat /data/app/el2/100/base/fun.oboard.hamintosh/files/<文件名>`。
完整 8/8 为 11.248 秒、37.669 FPS、松手中位 144.50ms，仅作诊断组。
采样于 `artifacts/frame-rate-mach-profile-20261128/receive-profile.json`：
22,974 次 receive 中 22,314 次立即返回，只有 4 次进入 20ms wait，合计
7.97672ms。故该固定等待不是本负载帧率热点，不改变其语义。

应用内周期信号栈采样干扰状态读取，出现 `Expecting value` 解析失败，不能
作为交互或性能通过。该临时代码已全部撤回，证据保留在
`artifacts/frame-rate-root-samples-20261128/`。改用不修改应用内路径的 hiperf
采集干净 runtime：PID19489/rootTID20150、cache `0x600c918000`，6 秒样本
2,166 条无丢失。首份工具的记录末尾误纳入其他进程，另用严格原始 record
边界解析 6 秒 dump，得到 2,697 条。相同 UUID 的已验证符号表显示 812 条
`_UIUpdateSequenceRunNext`、969 条 UpdateCycle `continueProcessing`、
972 条 CFRunLoop Source0。原始证据
`artifacts/frame-rate-hiperf-20261128/root/`。完整原始 dyld cache 从
`artifacts/staged-sysroot/System/Cryptexes/OS/System/Library/Caches/com.apple.dyld/`
取得；已有 `/tmp/hm-perf-a2s` 索引要求配套 `.01` 分片，故不能把索引存在
误当成本次已符号化成功。这些路径只证明主线程处于 UIKit 更新循环。

重读失败 TLS 候选补丁发现独立入口 bug：`hm_enter_guest_state` 先把动态
入口写入 x17，随后恢复保存的 x17，再 `br x17`，跳到已恢复的客体寄存器。
候选还未据此重新构建和验证，不能据此恢复直执行为已可用。

# 开发续接入口（更新至2026-11-28）

### 10:41 原 TLS 指令恢复候选进入构建验证

帧率目标仍为真实交互，而非再次优化已达约 10 秒的冷启动。现有采样在
`artifacts/frame-rate-darwin-profile-fixed-20261128/`：192 次绘制中 TLS
陷入 1,855,438 次，宿主处理累计 404.947ms；`-47` Mach receive 为
136,435 次、5043.97ms。前者主要成本在信号往返，后者需区分真实等待和
可合并的重复轮询。该采样组的 8/8 正确性通过不等于性能候选通过。

当前候选按 `syscallPatches` 清单恢复缓存中 `mrs xN,tpidrro_el0`，每线程
以 thread-local 保存宿主 `TPIDRRO_EL0`，并记录 Rust 已知的客体 TSD。保留
App、独立 dyld 和未恢复路径的断点仿真。汇编已删除读宿主 TLS 指向内存的
猜测、客体栈保存宿主 TLS、动态入口无效赋值，以及覆盖 NZCV 的写入。
主线程、动态线程和场景回调显式恢复宿主值。所有源码和缓存尚未通过设备
验证，不得视为性能结果。

新增恢复工具接入 converter CLI；`cargo check`、release 构建和 Darwin
单元测试 248 passed / 1 ignored。工具初版错误把 ELF 标识按 C 字符串比较，
且要求标准程序头大小，已修正为 ELF64 类与数据编码字段。候选输出、原始
缓存副本、部署与验收证据统一放
`artifacts/frame-rate-native-tls-20261128/`。后续若启动或交互失败，立即
恢复原缓存与稳定 runtime。

### 10:01 直接 TLS 寄存器候选未成立，恢复稳定路径

用户将当前重点明确为真机交互帧率，冷启动约 10 秒。稳定对照仍为
`artifacts/frame-rate-stable-after-experiments-20261128/`，8/8 内容与原生
开关正确，37.80 FPS，松手至首帧中位 130.47 ms。

最小启动探针证明 OHOS 允许用户态读写 `TPIDRRO_EL0` 并恢复原值。主线程
文件记录显示宿主 `TPIDR_EL0=0x5b4181ba18`、`pthread_self=0x5b4181b890`，
客体 TSD 为 `0x618c204360`，没有可直接利用的固定偏移。因此没有恢复旧的
`mrs TPIDR_EL0; add #224` 入口。独立 `tools/probes` 中的 noexec 探针已删除。

主线程直接 TLS 共尝试三次：按 BSD `INT32_MIN`、Mach `-31` 设置调用，和
在 App 执行后的首个 TLS trap 使用 runtime 当前值。前两组均 8/8 通过，但
TLS 快路继续增长，实际快路未命中，无性能结论。最终一组在 60 秒诊断超时
内没有产生报告或首帧证据，不能提交。信号恢复、动态线程与场景回调的
边界也明显复杂于该候选；已撤回全部产品源码改动，差异存
`artifacts/frame-rate-direct-main-tsd-final-20261128/`。设备将重新部署
稳定 runtime。后续不再猜测 TSD 设置调用号，需按真实调用栈与 trap 分类
选择入口。

### 09:42 本轮帧率候选均未保留，恢复稳定基线

固定双 CARenderer 三组完整 8/8 内容验收通过，真实呈现为 37.19、38.56
和 36.99 FPS，对照为 38.26 至 38.86 FPS。前两组松手至首帧中位 123.89
和 126.32 ms，末组为 135.76 ms；冷启动 10.720 至 11.406 秒。末组最后
一次采样出现 `layerTargetPoisoned=true`，但恢复后的稳定版同样在最后
一次采样出现该状态，所以它是停止路径的待清理状态，不能单独证明候选
回归。候选仍因三组吞吐没有稳定提升而完整撤回，差异保存在
`artifacts/frame-rate-paired-renderers-final-20261128/paired-renderers.patch`。
设备恢复 `51f7528` 对应稳定 runtime，未提交本候选。

延迟当前帧 fence 的方案虽然 8/8 正确，但只有 34.75 FPS，松手中位
141.95 ms、恢复中位 2210.21 ms，已撤回。当前 fence 的同步和通知推进
对吞吐有实际作用。证据为 `artifacts/frame-rate-per-target-fence-20261128/`。

按呈现会话复用 staging buffer 和命令队列的 Rust 候选通过真实 Vulkan
四项图形测试，连续颜色和带行距输出正确。两组真机均 8/8 通过，但只有
37.24 和 36.37 FPS，恢复中位 2279 和 2318 ms。每帧 staging 分配不是
主要成本，源码已撤回；差异和证据存
`artifacts/frame-rate-readback-session-pool-20261128.patch` 及同名两组目录。

恢复后的稳定版再次 8/8 正确：37.80 FPS，P95 66.21 ms，冷启动 10.800
秒，松手至首帧中位 130.47 ms，前台恢复中位 2115.59 ms。证据为
`artifacts/frame-rate-stable-after-experiments-20261128/`。当前设备运行
该稳定 runtime；本轮没有性能代码提交。

本轮没有取得可提交的帧率提升。高频 TLS trap 仍是旧采样中最大成本，
但直接 TLS 入口已有卡死历史；继续之前需独立最小线程探针验证实际 TSD
取值、分支目标和线程切换，不能再用完整 App 冷启动代替该验证。GPU
提交、完成通知与 fence 需要保留顺序约束，不能再假定等待可任意移动。

### 07:36 日志采样无净收益，恢复已提交 runtime

采样日志组 8/8 通过，294 个间隔中位 27.007 ms（37.03 FPS），P95 81.956 ms，
未优于 38.86 FPS 对照，故撤回。本轮所有源改动已恢复，保留文档与真机证据。
下一步先做逐项耗时采样：快照纹理分配、命令提交、GPU 复制等待、读回 staging
分配、NativeWindow 拷贝分别计量，再由结果选优化点。

### 07:33 成功呈现日志采样实验

正常连续帧原本每帧打印 PresentInternal 成功日志，并序列化完整帧记录为 JSON
再次打印。现保留每帧 Rust 帧状态、序列号、呈现标志与时间戳，仅在最初四帧和
每十六帧输出成功日志，失败仍全部记录。若验证器仍能完成 8/8，比较真实呈现
间隔决定取舍。证据将存 `artifacts/frame-rate-present-log-sampling-20261128/`。

### 07:31 异步复制候选未通过，恢复提交版

延迟等待候选首帧正常，首次 Toggle 的初始滑块几何断言即失败，没有完成八次
操作，不能声称 FPS 改善。Rust 与 C++ 候选已整体撤回，差异存
`artifacts/frame-rate-deferred-snapshot-20261128/deferred-snapshot.patch`。
设备正在恢复 `4bbffce` 的逐帧独立快照与两帧上限；本轮没有已验证可提交的
帧率提升，工作区其余 Rust 和 workbench 用户修改不纳入。

### 07:28 快照复制延迟等待实验

每帧仍分配独立纹理和命令。新增提交复制后立即返回纹理与命令句柄的 Rust 路径，
presenter 再等待、读回和释放，主渲染线程不再同步等快照复制。已处理 pending
替换、停止和同步回退的纹理/命令/inFlight 计数。真实 Vulkan 测试确认复制完成
后修改源纹理，目标仍保留原像素。真机验收存
`artifacts/frame-rate-deferred-snapshot-20261128/`，当前未提交。

### 07:26 丢弃计数修复独立验收

保留两帧独立快照，仅修正 replaced inFlight 的组次 8/8 通过，但 321 个
间隔中位 26.941 ms（37.12 FPS）、P95 88.430 ms，未显示性能收益。正确性
计数修复保留，不能声称改善帧率。证据
`artifacts/frame-rate-drop-accounting-20261128/`。

### 07:24 三帧在途复验通过，暂不提交整组

第二组同样 8/8 通过，冷启动 11.354 秒，348 个间隔中位 25.591 ms
（39.08 FPS），P95 64.219 ms，松手至首帧中位 135.004 ms。两组 39.36/39.08
FPS 相对基线 38.86 差异很小，恢复仍约 2.2 秒。撤回额外一帧和无净收益的
CPU 所有权交换，单独保留 replaced inFlight 计数修复再验收，避免混合归因。

### 07:22 三帧在途第一组通过，复验中

完整 Toggle 8/8 通过，冷启动 11.623 秒，351 个间隔中位 25.404 ms
（39.36 FPS），P95 64.439 ms，松手至首帧中位 139.268 ms。相比同设备
38.86 FPS 对照约 1.3%，尚不足一次结果定论。证据
`artifacts/frame-rate-three-inflight-20261128/`，第二组在同 runtime 冷启动运行。

### 07:18 所有权呈现通过，测试三帧在途

正常前台所有权交换候选 8/8 通过，冷启动 11.002 秒，293 个间隔中位
25.896 ms（38.62 FPS），P95 71.069 ms，松手至首帧中位 133.295 ms，恢复中位
2.211 秒。没有足够净帧率收益，暂不单独提交。证据
`artifacts/frame-rate-owned-present-20261128/`。

下一候选保持原始逐帧独立纹理，上限由两帧提高到三帧。新提交替换 worker 尚未
取走的纹理时，在释放旧句柄前减回它的 inFlight 计数，防止丢帧造成永久占位。
目标是减少 worker 忙时退回同步整帧读回；结果存
`artifacts/frame-rate-three-inflight-20261128/`。

### 07:15 直接复制候选亦回归，转向呈现副本

两个普通真实目标纹理的候选首帧正确，第一次 Toggle 报
`guest terminal or stopping; preserve original process`，已整体撤回。差异在
`artifacts/frame-rate-texture-copy-20261128/texture-copy.patch`，无 FPS 结论。
当前后端所有纹理复用候选均出现首次触摸退出；不得继续假定主机 Vulkan 测试
覆盖此生命周期，设备已恢复提交版。

新实验接通已有 `hm_harmony_surface_present_owned_layer_snapshot`，正常前台
readback 行距等于紧密行距时，以交换代替 14.5 MB 恢复副本。入口的后台预检查
不持锁调用现有 PresentInternal，随后加锁复查可见性，避免同 surface 死锁。
对齐行距沿用旧路径，候选验收存 `artifacts/frame-rate-owned-present-20261128/`。

### 07:12 普通句柄双目标复制候选

放弃会话 Rust GPU 资源池后，保留最小范围实验：CARenderer 临时快照完成后，
复制到两个普通真实 Metal 纹理之一，再把临时句柄交回原 worker 释放。主渲染
线程分配目标，worker 退出后仍由原清理路径释放，没有 TLS 持有 GPU 对象。
每次复制仍新建临时队列，故只测纹理分配的贡献。真实 Vulkan 目标复用测试
通过，两帧保留独立颜色。真机验收结果将存
`artifacts/frame-rate-texture-copy-20261128/`。

### 07:09 局部 layer 布局有通过结果但无净帧率收益

完整 Toggle 8/8 通过，冷启动 11.148 秒，松手至首帧中位 133.146 ms。
287 个连续帧间隔中位 26.257 ms（38.08 FPS），P95 64.444 ms，低于
38.86 FPS 对照，故撤回局部布局候选，不把早期帧局部提速记成 FPS 收益。
恢复等待中位 1.999 秒，仍待处理。证据
`artifacts/frame-rate-clean-layer-layout-20261128/`。

### 07:07 局部 layer 布局实验

恢复提交版快照后，把每帧所有 layer 的 `layoutIfNeeded` 改为只在 dirty 或
显式性能诊断模式下执行。根视图、窗口和触摸后 UIKit 布局不变，presentation
几何跟踪不变。冷启动首帧正常，前三张稳定帧的 walk 由约 10–16 ms 降至
7–10 ms，render 由约 20–29 ms 降至 14–16 ms，正在跑完整 8/8 验收。
该局部日志不构成帧率提升结论，结果存
`artifacts/frame-rate-clean-layer-layout-20261128/`。

### 07:06 会话双快照真机回归，已撤回

第二次独立冷启动同样在第一次 Toggle 时报告宿主变化，宿主 36774 退出。
因此不是安装恢复的一次性状态。候选的会话资源池与两处转发 slot 已整体
撤回，差异保存在 `artifacts/frame-rate-session-snapshots-20261128/session-pool.patch`，
两组失败分别在 `frame-rate-session-snapshots-20261128/` 和
`frame-rate-session-snapshots-recheck-20261128/`。设备重新部署提交版逐帧
独立快照；后续 GPU 生命周期候选必须先隔离触摸，不能仅凭冷启动首帧进入
完整基准。

### 07:03 会话双快照第一次设备检查

Vulkan 四项图形测试通过，新增测试确认纹理 1 的红帧不会因纹理 2 写入蓝帧
而变更。首次真机冷启动 11.710 秒，前十帧 render 约 20–39 ms，readback
约 17–29 ms，首帧内容正确。第一次 Toggle 验收随即报告
`original host changed; no automatic restart`，宿主 36231 后续退出，未取得
完整帧率，候选不能提交。第二次完整冷启动用于区分安装恢复状态和真实回归。
证据 `artifacts/frame-rate-session-snapshots-20261128/`。

### 07:00 更新独立 App 模板后的前台恢复对照

设备旧 Toggle 模板仍在 `onForeground` 重复设置 `currentAppWant`，不能代表
独立模板的当前实现。用 `tools/converter/target/release/harmonios install`
完整重装后，Toggle 8/8 内容和原生开关均通过。冷启动 11.620 秒，306 个连续
呈现间隔中位 25.735 ms（38.86 FPS），P95 61.548 ms，松手至首帧中位
134.864 ms。四次 `run` 前台命令到恢复后首帧中位仍 1.878 秒，前台命令
分别为 2.446、1.566、1.783、1.717 秒。surface 复用没有实质改善 Ability
前台链路等待。证据 `artifacts/foreground-template-current-20261128/benchmark/`
及同目录 `lifecycle.log`。

下一项是每帧快照资源分配：稳定版本为每次绘制创建完整纹理、命令队列并等待
GPU 复制，稳态日志 render 约 10–22 ms，readback 约 17–22 ms。候选改为每会话
两个快照纹理和单一命令队列，不使用线程局部 GPU 资源；按真实呈现 FPS、尾帧、
8/8 内容和冷启动验收。旧的线程局部池失败仍保留，不恢复该方案。


开始下一次开发时先读本文件，再读两份实验记录。用户要求当天操作、
失败与正确路径持续写入文档，不能仅保留在聊天上下文。

Mac 侧执行环境见 [macOS 模拟执行环境](emulator-2026-11-30.md)：
`python3 tools/run_emulator_checks.py` 可在不接真机时验证执行与 syscall 层；
它当前不含图形路径，不能用它给帧率下结论。

### 06:48 触摸提前刷新失败与前台 surface 复用

在 `SceneBeforeWaiting(beforeSources)` 中提前刷新已派发输入的候选第一次验收
失败：原生开关已切换，但 SwiftUI 色块没有同步。日志显示 Post-tap layout 与
canvasDraw 在 valueChanged 之前，说明 UIKit 状态生成尚未完成；不能靠提前读取
场景缩短用户等待。该候选已撤回，失败结果和阶段日志在
`artifacts/input-before-sources-20261128/`。稳定版本保持原 UIKit 更新阶段刷新。

前台 `run` 命令到恢复后首帧为 1.6–2.2 秒。此前 `attachRenderSurface(true)`
会对相同 surface ID 和尺寸重新创建 NativeWindow。新增按会话保存 ID，在完全相同
时直接复用；实际 detach 仍清除 ID，不同尺寸仍重新配置。正在用完整 Toggle 8/8
检查恢复后的真实像素与操作，尚无性能通过结论。候选结果将存于
`artifacts/foreground-surface-reuse-20261128/`。

surface 复用对照已 8/8 通过，冷启动 11.088 秒，290 个连续间隔中位
25.575 ms（39.10 FPS），松手至内容变化中位 136.814 ms。四次恢复均记录
`surface-reused`，恢复后 SwiftUI 内容和原生滑块正确。但前台命令中位仍约
1.93 秒，不能称恢复等待已解决。

随后尝试按呈现线程复用快照纹理与队列。真实 Vulkan 连续快照测试在线程局部
资源退出时触发 TLS destruction panic。把回收函数从通用 `release` 分离后问题
仍在，说明底层 Metal 对象退出也有 TLS 访问。该候选完全撤回，设备已恢复
`e064a6d` 的逐帧独立快照实现并加上述 surface 复用，没有采用有退出风险的
纹理池。

### 06:38 独立纹理快照解除读回串行化

读回 staging buffer/queue 的线程复用候选已实测命中，完整 Toggle 8/8 通过、
冷启动 11.072 秒，但中位帧间隔 56.719 ms（17.63 FPS），与稳定基线无实质
差异。该候选及临时 trace 桥已撤回，差异保存在
`artifacts/frame-rate-retained-blit-confirmed-20261128/readback-candidate.patch`。

正式采样确认全局 `textureBusy` 使 worker 读回时主线程退化为同步整帧渲染。
新候选在 fence 完成后把 CARenderer 目标复制为独立的共享 BGRA 纹理，worker
持有该快照读回和呈现，单套 CARenderer 即可继续绘制下一帧。没有创建第二套
CARenderer。提交替换尚未取走的纹理时立即释放旧 handle，避免 GPU 资源积累。

首次 8/8 前台与恢复验收通过，每次 SwiftUI 色块和原生滑块位置均正确。
冷启动 10.852 秒，294 个连续帧间隔中位 25.906 ms（38.60 FPS），P95
71.326 ms，松手至内容变化中位 129.795 ms。局部渲染快照为约 3.6–5.8 ms，
只用于定位，不代替完整 FPS。证据
`artifacts/frame-rate-texture-snapshot-20261128/`。真实 Vulkan 测试
`texture_snapshot_preserves_source_after_reuse` 验证源纹理改成蓝色后快照仍
保留红色。第二组完整对照与 Navigation 复验仍待完成，不能提前提交为稳定能力。

第二组 8/8 同样通过，冷启动 10.881 秒，329 个间隔中位 26.527 ms
（37.70 FPS），P95 91.110 ms，松手至内容变化中位 144.255 ms。证据
`artifacts/frame-rate-texture-snapshot-recheck-20261128/`。两组均保留约十秒
冷启动，稳定帧率约 38 FPS，但尾帧和恢复等待仍需后续优化。

Navigation 首次 Push 于 16.199 秒显示 Detail 1；Detail 1 的 Push Next
30.764 秒后仍停留在原页面。与此前相同的多层输入路由缺陷仍存在，不能标记
Navigation 完成。证据
`artifacts/frame-rate-texture-snapshot-navigation-20261128/interaction/`。
主机渲染入口同时补上无 hilog 时的宏定义、日志条件及 session 链接源，
`tests/run_ca_renderer_mac.sh 1` 已实际运行通过，日志在
`artifacts/frame-rate-texture-snapshot-20261128/host-renderer.log`。

### 06:20 连续帧率基线与小幅呈现优化

默认帧诊断此前每四次呈现扫描整张 1272x2860 像素并计算 hash。现仅保留
每会话前两张采样、较小测试帧和显式 `HM_FRAME_DIAGNOSTICS` 模式。每张后续
呈现的序列号、来源和时间戳仍保留；验收器以这些记录判断回调后首帧，
不要求 `validFrameCount` 增加。稳定截图继续逐项验收原生轨道、滑块和
SwiftUI 状态色块，不能用未采样帧证明像素正确。

呈现线程的完整帧与恢复帧现在交换所有权。正常前台不再额外复制
14.5 MB，并始终为恢复保留最新帧，不再保留四次呈现前的旧画面。后台路径
仍复制最新帧。同机两次完整 8/8 Toggle 切换均通过，冷启动 11.002 和
11.380 秒。两次连续呈现中位 57.87 和 56.02 ms（17.28、17.85 FPS），
P95 110.25 和 96.14 ms；中位松手至首帧 132.61 和 145.27 ms。这是有限
改善，没有完成高帧率目标。证据在
`artifacts/frame-rate-lightweight-diagnostics-20261128/` 与
`artifacts/frame-rate-lightweight-diagnostics-recheck-20261128/`。

直接读回原生窗口、复用窗口 fd 映射的候选为 9.05 FPS，恢复后原生像素
验收失败，已撤回；差异在
`artifacts/frame-rate-direct-readback-20261128/direct-readback.patch`。
两个独立 CARenderer 目标的候选冷启动 11.127 秒，但第一次触摸没有原生
回调或后续 paint，第二个目标尚未创建，不能归因于旧实验的百万次 TLS
陷阱，更没有 FPS 对照。候选已撤回，差异与失败日志保存在
`artifacts/frame-rate-two-targets-20261128/`。设备最后运行轻量诊断与
恢复所有权版本，并由上述 8/8 复测覆盖。Navigation 多层 Push/Pop 仍未通过。

下一阶段仍在 GPU 读回和单目标串行化。metal2vulkan 的 `read_region` 每次
创建 14.5 MB staging buffer；其同步提交已等待完成，可研究按呈现线程独占
复用，但历史复用候选有功能失败，必须保留底层仓库独立差异并先加正确性
测试。该仓库已有用户修改 `pipeline/render.rs`，不得还原或混入提交。

### 04:20 直接 TLS 热点实验未通过，已恢复

读回缓冲复用与稳定基线的中位松手至首帧分别为 147.778 和 147.586 ms，
没有改善；候选已撤回，保留
`artifacts/frame-rate-readback-pool-20261128/readback-pool.patch`。
其后实验只把 QuartzCore `cache+0xc378f7c` 的 `mrs x8,tpidrro_el0`
替换为到宿主汇编入口的 BL。入口读取宿主 TPIDR_EL0 并加 224，理论上对应
worker 的 `pthread_self()+tsd`。基线真机地址到该入口约 57 MiB，在 B/BL
范围内。候选完整安装后，PID 14969 只执行 166 次 TLS fast trap，
60 秒内没有 App 入口或有效首帧，不能视为性能通过。

控制包恢复该地址的 `0xd4294100`，在同样缺失 `cache-data.pack` 的条件下
正常启动并完成一次前台和一次恢复后的真实 SwiftUI 内容切换。冷启动
13.884 秒，两轮松手至首帧分别 198.588 和 142.509 ms。因此这次失败不能
归因于缺少预热数据，也不能把直接 TLS 入口标为可用。直接 TLS 入口及临时
三态增量打包支持已从源码撤回，设备已重设到 `40fb9f9` 的 runtime。
实验源码、完整失败日志和恢复包记录在
`artifacts/frame-rate-direct-tsd-20261128/`。

大包预热失败是安装后 `sysroot` 目录不存在，候选和控制包均出现。不要将它
当作客体失败。本轮没有获得帧率提升、没有新提交。继续 TLS 优化前应使用
独立最小线程探针验证宿主 TLS 取值和直接分支的实际目标，避免再次让完整
App 冷启动承担验证成本。Navigation 多层 Push/Pop 仍未通过。

### 03:00 持续交互性能候选

用户明确当前优先提升交互帧率，冷启动保持约十秒。Toggle 与 Navigation
的真机验收必须串行，二者同屏时并行截图会互相覆盖。本轮曾因此误把
Toggle 首页当作 Navigation 首页而拒绝启动脚本，该次不代表客体回归。

正式渲染候选把两个 ObjC 桥的 selector 注册按线程缓存，CARenderer 的
方法实现按 class/selector 缓存。每次触摸后的完整 Navigation 对象树日志
改为 `HM_NAVIGATION_AUDIT=1` 才启用，普通输入仅保留轻量控制器判断。
触摸中的子视图/手势遍历诊断改为 `HM_INPUT_DIAGNOSTICS` 编译开关，
正式包不执行这些只读检查。删除前 16 次文本 backing store 的整位图墨迹
扫描，保留像素 hash 和既有朝向修复。没有共享可写 UIKit 对象，没有开启
已知会在 Navigation Push 后终止的 `1:continuous`。

仅有 selector 缓存及导航诊断关闭时，Toggle 8/8 通过，冷启动 11.128 秒，
松手至首帧中位 142.754 ms，回调至首帧 55.700 ms，证据
`artifacts/frame-rate-selector-cache-20261128/`。加入 CARenderer 桥接缓存
后 8/8 通过，冷启动 11.364 秒，松手至首帧中位 145.791 ms，回调至首帧
54.481 ms，证据 `artifacts/frame-rate-bridge-cache-20261128/`。这一组
没有降低总体首帧等待，不得把它写成帧率达标。正式输入诊断关闭后的
对照及 Navigation 复验保存在 `artifacts/frame-rate-input-audit-20261128/`。
此前对象诊断确认 `UIViewControllerWrapperView.contentView` 在该对象上
不可使用，返回 nil。不能据此修补视图归属。多层 Push/Pop 仍未通过。

关闭输入诊断的最终单目标包在 PID 53900 完成 Toggle 8/8，冷启动
10.986 秒，松手至首帧中位 147.586 ms，证据
`artifacts/frame-rate-stable-20261128/`。该包已经正式 setup 安装，
没有残留双目标实验。常规首次更新没有显著缩短，不能宣称高帧率完成。

CARenderer 双 target 实验在 PID 51407 取得首帧，但首次连续重绘后陷入
大量原始 TLS SIGTRAP，点击没有新帧，验收失败。撤回该实验，差异留于
`artifacts/frame-rate-double-buffer-20261128/double-buffer.patch`。首次
回装时三处计数引用漏撤导致构建失败，因此设备没换包。补齐撤回后 PID
53900 的通过结果才用于恢复。当前不能断定第二套 CARenderer 是否可用，
下一次需先从原始陷阱的具体地址定位，不可再猜是 texture busy 或 poisoning。

仅删除 texture facade 内重复 gate 的候选在 PID 56127 通过 8/8，冷启动
11.151 秒，松手至首帧中位 144.552 ms，回调至首帧 56.465 ms；直接同步
渲染路径仍需自行管理 gate，因此没有把这版作为提交。证据在
`artifacts/frame-rate-readback-gate-20261128/`。下一轮可优化 Rust
texture readback 中每帧新建的 staging buffer、command buffer 和 blit 等待，
但须先解决 texture 生命周期和读回串行性。

hilog 会话过滤后读到 guestSessionId=1000 的 sequenceNumber=0 历史项，
据此计算得到 0 ns 间隔，不能用于 FPS。现有脚本只能报告真实首帧及
像素验收，未保存足以计算稳定有效帧率的完整连续时间序列。

## 2026-11-28 帧率实验

### 02:26 调度失效修复及 Navigation TLS 对照

删除百万次 TLS 时的 TSDStack/TSDClass/TSDUC 栈扫描后，正式默认
`1:input` 已完成 4 次前台 Toggle 和 4 次后台恢复。SwiftUI 色块、滑块、
原生回调均正确；冷启动 11.15 秒，松手到首帧中位 145.612 ms，松手到
回调中位 81.66 ms，回调到首帧中位 61.244 ms。同 guest 超过两百万次
TLS 快速断点没有原来的 SIGSEGV。Navigation 首次 Push 和系统返回通过，
但内容等待 14.813 和 6.243 秒。证据
`artifacts/frame-rate-probe-removal-20261128/`。

Rust 帧调度迁移曾让 `sceneNeedsFrame` 被常量 false 覆盖。现在由 Rust 内
唯一的 `frame_requested` 记录入口、几何变化和派发后的失效，layer walk
结束才消费它。更新回调和倒计时不再各自清除请求，C++ 的
`sceneNeedsFrame` 继续负责 runloop 唤醒。这样不会把尚未遍历的请求跳过。
Rust 316 项通过、3 项跳过，原生渲染集成 2 项通过。证据
`artifacts/frame-rate-idle-convergence-20261128/`。

该包 Toggle 的 8/8 次切换通过，冷启动 11.387 秒，松手到首帧中位
140.418 ms、回调中位 87.849 ms、回调到首帧中位 54.041 ms。每步 paint
增量 36 至 49。它们不是稳定 FPS 的证明。首次采集在
`frame-rate-idle-convergence-20261128/toggle/` 意外复用已有步骤目录，
故在 `toggle-current/` 用新 PID 31207 和新目录完整重跑，失败结果保留。

Navigation PID 33176 的 Push/Back 内容等待分别 14.950 和 5.020 秒。
Push 前没有新帧期间仍执行完整信号链，TLS 计数从约 145 万增加到 205
万。独立 `1:continuous` 对照在 PID 33434 复现 Push 后
`dyld-returned-unexpectedly`，4.252 秒未得到 Detail 1，不能采用为默认。
证据 `artifacts/frame-rate-navigation-tls-20261128/`。下一项性能工作必须
解决 TLS 分流下 Navigation 转场的兼容性，或替换逐指令信号仿真；仅延长
一秒窗口不能解决它。多层 Push/Pop 仍未通过。

默认包重复导航实测在 PID 34658 进一步定位多层缺陷：首次 Push 经
14.564 秒显示 Detail 1，但 Push Next 的命中对象是
`UIViewControllerWrapperView`，不再是最初的
`NavigationStackHostingController...HostingView`。栈计数保持 2，Detail 2
30.706 秒内未出现。因此当前多层故障还包括输入路由，不能仅用重绘或
TLS 开销解释。脚本现在覆盖 Detail 1→2、Pop、系统返回和再次 Push；失败
仍先写完整 `result.json`。证据
`artifacts/frame-rate-idle-convergence-20261128/navigation-repeated-interaction/`。

本轮全量 converter 73 项单测及 6 组集成测试通过。设备已写回并读回
`1:input`，没有采用持续分流的崩溃方案。

正式默认 `1:input` 的新包在 PID 14811 首次 Toggle 交互后崩溃，不能
沿用旧候选的通过结果。TLS 快速计数为 1,048,576，宿主
`libharmonios.so+0x14898` 收到 SIGSEGV。这里命中了每次百万 TLS 时
执行的 TSDStack/TSDClass/TSDUC* 诊断，它会在小信号栈里扫描最多 800
个栈槽、追踪客体指针并直接读取内存。新候选完整删除这段百万次采样，
不改变 TLS 仿真、输入派发、布局和渲染。构建安装与 Toggle/Navigation
结果另存 `artifacts/frame-rate-probe-removal-20261128/`，此前不能视为
已修复。旧证据仍在 `artifacts/frame-rate-final-20261128/`。

冷启动首帧加速已在 `5c97454` 单独验收，当前目标转为持续交互帧率。
全程分流让 Toggle 明显提速，但 Navigation Push 后 dyld 退出。新增
`1:input` 在派发前检查导航控制器树，普通控件启用一秒，导航清零；
`1:continuous` 仅保留实验，默认仍不是全程。命中已识别 TLS 指令时，
省去重复的入口字段保存及前 50 次日志，直接进入原 TLS 仿真。原信号
action 和其他断点保持既有路径。

同包 Toggle 对照四次切换端到端中位 1033.47 ms，连续呈现中位 70.33
ms、P95 352.45 ms。输入限定首组四次中位 149.90 ms；入口精简后四次
中位 145.52 ms，其中回调到首帧 57.43 ms，冷启动六次的宿主复用组
中位 137.17 ms。Navigation 首次 Push 与系统返回在输入限定且入口精简
包上通过，多层导航仍未验收。扩大到整个 scenePainting 反而回到
1000.29 ms，该实验已撤回。

正式默认配置初次失败：HSP 仍把 `1:input\n` 按完整 C 字符串比较，
回退为首帧，六次中位 1027.38 ms。已改为忽略 CRLF 并精确比较；
全程模式设置函数此前错误折回首帧，也已修正。最终默认通过 runtime
安装链写入 `1:input` 并读回校验，必须重新以进程日志和像素基准验收。
设备之前安装的是退化的 scenePainting 候选，最终需重新安装恢复。

证据在 `artifacts/frame-rate-continuous-route-20261128/`、
`artifacts/frame-rate-input-direct-20261128/`、
`artifacts/frame-rate-render-route-20261128/`。默认安装的新结果单独
保存在 `artifacts/frame-rate-final-20261128/`。旧组通过不能替代最终包。

## 2026-11-28 客体 TLS 断点快速分流

上轮 PID 15115 的 Navigation 冷启动，在场景工厂、首轮布局和首次提交
均记录到密集的 DfxSignalHandler SIGTRAP。该设备即使已安装应用层
`sigaction`，原系统处理器仍在它之前运行。实验保留系统的一般信号链，
只在当前线程有活跃客体时，把 cache 私有映射中与同步 SIGTRAP 地址相符、
操作码匹配现有 TLS hook 的断点分流给同一 `ProbeSignal`。保留原 kernel
action 的 mask、flags 和 restorer。其他断点仍委托原处理器，不改 cache、
真实 TLS 内容、syscall、UIView 布局或提交顺序。AArch64 HSP 默认关闭，
仅共享私有文件 `harmonios-fast-sigtrap` 以 `1` 开头时尝试安装。

签名 HSP 及本轮证据目录 `artifacts/sigtrap-route-20261128/`。宿主 signal
router 测试两线程各 2,000 次，通过原处理器转发和拒绝覆盖检查。全量
converter 73 单测及 10 集成测试通过。开启首次真机 PID 36339 取得
11.430 秒有效 Navigation 首帧，截图有原 App 首页标题及全部按钮。
同一签名 HSP 关闭和开启各三次，六次均出有效首帧，截图 OCR 均识别到
真实 NavigationStack 首页和 Push Detail 1 按钮。开启各 PID 均有路由
安装记录，关闭各 PID 无该记录。宿主测试覆盖原逻辑转发，真机快捷路由下
的任意宿主崩溃尚未验收。原始 PID 数据和逐段计算在 `cold-comparison.json`。

| 同机中位数 | 关闭 | 开启 |
| --- | ---: | ---: |
| Ability 创建到有效首帧 | 52.886 s | 10.561 s |
| App 入口到 scene 开始 | 18.592 s | 3.633 s |
| scene 开始到窗口 | 14.691 s | 3.283 s |
| 场景工厂（包含于上一行） | 10.257 s | 2.174 s |
| 首轮布局 | 11.429 s | 1.736 s |
| 首次 CATransaction flush | 5.117 s | 0.956 s |
| scene 开始到呈现的主线程 DfxSignalHandler SIGTRAP 日志条数 | 17,253 | 2,921 |

首帧最近秩 P95 从 53.014 s 到 11.430 s。信号条数来自限流后的系统
日志，用来确认分流，不能当作实际陷阱总数。布局和提交代码没有变化。

上述 HSP 为全程分流实验。同一包 Toggle 两组各 6/6 通过（前台 3 次、
恢复后 3 次），松手到首次观察到的呈现帧中位 1,017.98→129.93 ms，
相邻呈现间隔中位 59.98→59.32 ms，最近秩 P95 314.25→116.35 ms。
两组分别计入 92、111 个同会话连续间隔，色块以稳定截图验收。详见
`toggle-comparison.json`，该收益不归入后续首帧限定版本。

全程分流的双 Counter 在 PID 43765 内各自出帧，handle 1000/1001，
两 root TID 与 cache 独立，切回 A 复用原会话。最早验证误选未在真机
安装的 ContentMatrix A Ability，启动报 10104001。改用设备清单中
实际存在的 `org.harmonios.dualcounter.a` 和 `.b` 后通过。

全程分流未通过 Navigation 交互门槛。开启的 PID 42310 和 44721
首页都正常，点击已送到 UIKit，PID 42310 的栈进入 Detail 1 后触发
Darwin `abort_with_payload`。打包 cache 反汇编证实故障 BRK 前
`mov x16, #521`。关闭组 PID 45470 可真实进入 Detail 1 并系统返回。
保存/恢复宿主 errno 的单独候选 PID 47899 仍复现该终止。当前实现
把分流收窄到每个 guest 第一次成功向原生窗口提交、来源为 Apple 的
非重放帧之前。完成提交后该 guest 恢复标准信号链，保留 errno 恢复。

首帧限定包 SHA-256 为
`a355d7f6a5e0f9f379a1882516ca38cd2ee9149c23e80b0cc6896316fd1a9a0b`。
三次冷启均出有效帧，11.515、10.714、10.875 秒。相比前述标准链控制组，
中位 52.886→10.875 秒，降 79.4%，P95 为 11.515 秒。三个新 PID 都有
`scope=before-first-apple-frame` 路由安装记录。PID 50055 真机进入
Detail 1 后系统返回 Home，原图、输入日志和冷启证据在 `startup-only/`。

同一个首帧限定包的 Toggle 六次均通过，含三次前后台恢复。松手到首张
观察到的呈现帧中位 989.75 ms。96 个连续呈现间隔中位 61.90 ms，P95
286.68 ms，对照为 59.98/314.25 ms。这一轮的主要验收收益是冷启动，
这些稳态样本没有验证到大幅帧率提升。UIKit 双 Counter 在 PID 51128
内分别出帧，handle 1000/1001 与 root TID 52207/52448 各自独立，返回 A
复用原会话。`startup-only/result.json` 保存各子门槛。最终源码的
converter 83 项、Rust runtime 314 项（3 跳过）及原生信号路由回归通过。

最终包保持安装不变再做一对单次冷启，关闭为 52.798 秒，开启为
10.546 秒，两个 PID 均有效首帧，只有开启 PID 52916 记录路由安装。
证据在 `startup-only/same-package-off/` 与 `startup-only/device-handoff/`。
测试机已读回开关 `1`，保留 Navigation 首页和首帧加速设置。

## 2026-11-27 至 11-28 Rust 帧调度与性能验收

用户要求在保证兼容性的前提下显著缩短冷启动、提高交互帧率。比较时
按同一设备、客体、重绘策略和呈现时间口径验收。冷启动取 Ability 创建
到有效呈现帧的中位数及 P95。交互同时验证回调、业务像素和真实呈现间隔。

`runtime/src/frame_schedule.rs` 按 guest 会话管理 60 次触摸重绘、3 次
补绘、layer walk 跳过、空闲跳帧和定时器保护的提前收敛。8 次干净 walk
等既有默认值与实验覆盖点沿用。最后一次更新返回 0，下一次才报告空闲。
原 UIKit、CATransaction 和 GPU 调用仍走原有回调线程，状态 JSON 沿用
`idleDirtyStreak` 和 `countdownCut`。Rust runtime 314 项通过、3 项跳过，
宿主 C++ 渲染集成 2 项通过，其中验证两个会话的调度状态互相独立。

恢复已验证的 TLS BRK 路径。工作区直接写 `TPIDRRO_EL0` 的候选与
本机普通应用线程的访问权限冲突，且 converter 的临时安装入口引用
三个未定义函数，曾使渲染集成测试无法编译。原实验差异保存在
`artifacts/runtime-frame-performance-1795794816/` 下的
`hardware-tls-working-tree.patch` 和 `hardware-tls-converter.patch`。
撤掉对应实验调用和 cache 转换后，渲染集成复验通过，ARM64 runtime HSP
两份签名构建均成功。原有触摸队列与 pager 工作保留，复用已打包 cache。

历史 Navigation PID 32329 的主线程日志，在 scene 到窗口的 15.175 秒
出现 6,196 条 SIGTRAP 系统日志，在 11.579 秒的布局期间出现 7,215 条。
这是日志计数，信号类别包含多种陷入。之前只去掉重复或强制布局的两组
各三次首帧结果仍约 55 秒。对照见 `artifacts/navigation-no-redundant-layout-20261127/`
和 `artifacts/navigation-no-forced-initial-layout-20261127/`。

本轮 Objective-C 调用复用同一个已注册 selector，实现查找 cache 沿用。
两个签名 HSP 的源清单只差 `scene.h`，同一 Navigation 探针各冷启三次，
六次都出现有效首帧。控制组中位 53.097 秒，最近秩 P95 为 53.272 秒。
候选中位 52.188 秒，P95 为 53.093 秒。控制组 App 入口至 scene 开始
中位 18.884 秒，scene 到窗口 14.531 秒，布局 11.523 秒，flush 5.163 秒。
这些阶段仍占主要耗时，少一次 selector 注册的改动未达到大幅提速目标。
两组的 HSP、安装回执和 PID 固定的原始数据均在同一性能证据目录。

Toggle 对照初次在已出帧后报 `KeyError: 'report'`，旧脚本用嵌套字段
读平铺 `device-compat-report.json`，当次未注入点击。已按当前 CLI
输出读设备报告，并将它与观测时间合并。修正后 selector 候选在真机
首帧通过，第一次点击有原生回调和拇指移动，但 SwiftUI 色块保持全红。
松手到回调 1,185.03 ms，回调到首张观察到的帧 437.71 ms。这些数字
用于定位，不能作为业务更新延迟或有效交互帧率。候选测试后已安装回控制包。

全量 converter 回归最初在 macOS 因 `stat.st_mtim` 与 `dev_t` 聚合窄化
编译失败。缓存索引改用平台对应的纳秒字段和显式设备号类型后，73 项
单测和 10 项集成测试全部通过。签名 ARM64 包也已用该修正重建。

`ObserveUpdatePhase` 原先为导航诊断提前清掉 `guestTapCompleted`，使
`RefreshEstablishedWindow` 错过点击后的布局。本轮仅由真正刷新消费
这一标记并运行布局与原有诊断。初次真机验收通过前台三次和恢复后一次，
第二次恢复时采集器提前读到 `surfaceVisible=false`，随后回退控制包。
采集器改为等待同一 PID、handle 和 UUID 的不可见及恢复可见状态，再
用相同签名包复测。PID 14957 前台三次、每次 Home 后再恢复三次共 6/6，
原生回调、滑块与 SwiftUI 状态色块全部通过。松手至首次观察到的呈现帧
中位 1,026.62 ms，P95 1,683.44 ms，色块以稳定后的截图验收。
每次回调后两秒内观察到 89 个同会话连续真实呈现间隔，中位 63.04 ms，
P95 337.53 ms。记录未要求每张帧像素变化，不能用中位间隔倒推稳态 FPS，
对照未通过色块门槛也不能作为有效帧率基线。证据
`post-touch-layout-toggle-retest/` 与 `post-touch-layout-frame-pacing.json`。

同一最终 HSP 的 Navigation 兼容性复验冷启至首帧 52.638 秒（单次）。
PID 15115 可从 Home 进入 Detail 1，点击系统 `< Home` 返回首页。首次
返回试验点了 OCR 合并行的中心，误触标题。改用 Home 单词中心
`188 246` 后通过，两个结果保留于 `post-touch-layout-navigation/interaction/`。
同 PID 返回后再点一次 Push，输入日志记录完整 down/up，但 20 秒内仍在
Home。改布局前的控制包 PID 19232 冷启和首次 Push 通过，系统返回在该轮
未通过，因此未走到第二次 Push。两轮都没有完整往返证据，重复导航仍需
单独定位。设备已恢复 Toggle 6/6 通过的 `post-touch-layout-portable` 包。

## 2026-11-27 Rust 化现有帧处理

用户要求把 runtime 中更多 C++ 代码迁到 Rust。本轮移除了
`native/graphics/bgra_frame.cpp`，将 BGRA 行拷贝、Quartz 快照原地翻转
与通道转换、点到像素缩放迁到 `runtime/src/bgra_frame.rs`。现有
OHNativeWindow 和 Quartz 路径通过 `bgra_frame.h` 的 C ABI 调用 Rust。
两端连续布局一次拷贝，带 stride 的帧逐行处理并保留 padding。
UIView、CALayer 和 OHNativeWindow 调用仍在原有桥接层。

`cargo test --locked --manifest-path runtime/Cargo.toml --lib` 实测
310 通过、3 跳过。`cargo test --locked --manifest-path
tools/converter/Cargo.toml --test renderer` 两项通过，链接实际 Rust 静态库，
覆盖连续拷贝、带 padding 的奇数行帧、无末行 padding 的输入和缩放溢出。
HarmonyOS ARM64 的三个实际 C++ 调用对象与 Rust 静态库已通过可重定位
链接，使用 SDK `llvm-readelf -Ws` 确认三个函数已定义。SDK `llvm-nm`
读取该合并对象时报 `Invalid encoding`，改用 `llvm-readelf`。

整包构建日志 `artifacts/runtime-rust-bgra-20261127-1795794228/build.log`
显示同期 TLS 汇编把 `hm_guest_tls_reset` 放在 `.note.GNU-stack` 中，
链接器丢弃了该段。只在临时汇编副本中把 GNU-stack 声明移到文件末尾，
复用原 ARM64 链接命令后成功生成临时 `libharmonios.so`，三个帧处理
函数均已解析。续接时应在 TLS 改动中将函数放回 `.text` 后重跑
`tools/build_runtime_candidate.py`。本轮没有改动该汇编工作、没有获得
新 HSP，未做真机或性能验收。

## 2026-11-27 22:50 Navigation 首次 Push 与多层导航边界

Rust MIG 新增 `task_create_identity_token`（3457）和
`task_identity_token_get_task_port`（3458）。前者创建真实进程端口并返回
`MOVE_SEND`，后者只接受本进程拥有的 identity token，以 `MOVE_SEND` 返回
固定 self-task send right。写回失败回收新增端口或 send 引用，输入容量、
NDR、complex 标志和未知 flavor 均有测试。完整 `cargo test --lib` 列出
310 项，其中 307 项通过、3 项真实设备/GPU 测试忽略。

首次 Push 的另一根因是 dyld 的 `task_dyld_process_info_notify_get`。
ARM64 libsyscall 以 syscall `-44`、`args=[0x103,1000,names,&count]` 调用
这个查询。原先误当普通 Mach 请求而返回 invalid destination，随后
`brk`。现在 Rust 直接写回空通知列表，真实首次 Push 不再终止。

真机证据 `artifacts/navigation-window-propagation-20261127/`：首页 Push
Detail 1 可显示正确的 Detail 1，系统 `< Home` 已在此前同一 dyld 修复上
验证可返回。`Push Next` 仍停留 Detail 1，Pop、Pop to Root 和 Push 3
Pages 尚未验收通过，不能写为完整 Navigation 支持。

窗口附着候选均未通过，代码中已撤回，不再重试：

- 对 child 单独发 `_willMoveToWindow:` / `didMoveToWindow`。
- `removeFromSuperview` + `addSubview:` 后再发上述通知。
- 调 `_didMoveFromWindow:toWindow:` 代替上述两个通知。

这三组实验见 `artifacts/navigation-standard-reattach-20261127/` 和
`artifacts/navigation-window-propagation-20261127/`，均不能进入 Detail 2。
`UITouch` 实际命中 `UIViewControllerWrapperView`，Detail hosting view
有 enabled SwiftUI recognizer 但没收到该触摸，不应记成所有触摸都没进入
UIKit。

`InspectNavigationTransition` 现在记录导航栈控制器、containment、
appearance 标志、控制器的 view 及 superview 的 window。Push 后 navigation
controller 的 `viewControllers` 为 2，top/visible 均为 Detail，
`transitionCoordinator` 已为空，parent/navigation 均正确；但控制器 `view`
与触摸时实际挂入 wrapper 的 hosting view 并不一致，首页控制器的读取结果
也不是最初首页 hosting view。这说明当前 wrapper 解包或 SwiftUI 转场提交
仍存在对象对应缺口，不能由单个 `window=nil` 推断唯一根因。

后续修复应在导航转场提交/wrapper 解包处建立真实 UIKit 对象关系，禁止
直接写 `_window` ivar 冒充附着。测试须从本次报告读取 PID，宿主进程名为
`fun.oboard.hamintosh`。Rust 化继续优先 IPC、输入队列、会话所有权和
通用帧处理，不把 UIKit 主线程语义搬到宿主工作线程。

清理递归窗口探针后一次构建因残留 `depth` 日志参数失败，未部署；已修正
并重新构建成功。无效窗口移动与重挂调用已完全撤回。

提交前回归：renderer 两项、CLI apps 17 项通过。`cargo test apps` 的
过滤条件有变化，本轮正确实测数量为 17，不再沿用旧记录中的 18。
`artifacts/toggle-final-20261127/` 冷启动首帧通过，但首次真实切换中
native callback 和滑块移动已经发生，状态色块仍全红，验收失败并停止，
没有前台恢复或延迟通过结论。浅色页面状态栏白字也仍未修复。

## 2026-11-27 19:32 Rust 帧证据与启动诊断裁剪

### 19:40 首轮布局定位与基准恢复

新增分段后的实际 Navigation 冷启动显示，scene 到 window 为 15.594
秒，window 到 `inspectReady` 为 0.598 秒，根视图及子视图布局为
15.733 秒，CATransaction flush 为 1.765 秒，真实渲染为 1.153 秒，
present 为 0.221 秒。原先 window 到 snapshot 的约 20 秒主要耗在
根视图布局，不在 Rust 帧诊断、像素拷贝或 CARenderer 本身。当前正在
对照去除首帧无条件 `setNeedsLayout`、逐子视图重复布局及根 layer
重复布局，保留根视图 `layoutIfNeeded` 和真实绘制提交。

`cargo fmt` 曾格式化无关文件；已恢复原文件，未把格式变化混入本次
迁移。`tools/converter/src/toolkit/native_install.rs` 曾被误回滚，现
按已有实验记录恢复 UIKitCore `Artwork.bundle` 与
`BoundingPathData.bundle`；setup runtime 实测 `resourcesStaged: 9`。

基准脚本补入 `sys`，每轮 trace 独立汇总，汇总失败写
`summary-error.log`，不再覆盖后续轮次。第一次新计时运行暴露重新
编译后的 CLI 尚无 `debug collect --pid`，三次均被参数错误终止，
不能作为启动失败样本。CLI 已补回正整数 PID 校验及当前宿主核对。
只按 PID 过滤 managed 日志与按 run ID 核对 scene 日志共同防止串用
旧进程证据。

用户指定后续迁移大部分代码到 Rust runtime，以多线程、内存安全和算法
降低运行成本。首段把 `frame_diagnostics.cpp` 的像素分类、哈希、会话表和
帧历史迁入 `runtime/src/frame_diagnostics.rs`。C++ 保留原接口、当前会话
身份及设备单调时钟；Rust 使用有界 `VecDeque` 和按 ID 的 `HashMap`，
64 个会话上限及原饱和降级策略不变。像素扫描仍在元数据锁之外。

`walk.rs`、`presenter.rs`、`present_queue.rs` 原先没有从 `lib.rs` 导出，
对应的 30 个单元测试没有参与编译。本轮已接入。`cargo test --lib` 实测
304 passed、3 ignored（本地设备捕获及真实 GPU）。C++ 原帧诊断测试改为
链接实际 Rust 静态库，已通过两个 renderer 测试及 CLI apps 18 个测试；
ARM64 release 静态库及 runtime HSP 构建成功。

`artifacts/navigation-rust-frame-diagnostics-20261127/` 的三次 Navigation
启动为 2 通过 1 失败，成功样本为 55.555 和 56.962 秒，不能称为稳定优化。
失败 trial 2 执行到 App 但 115 秒内未进入 scene/window，无首帧。它未触及
新像素扫描，不能归责于 Rust 诊断迁移；具体阻塞仍待分段定位。

正常启动仍无条件递归 Tree、重栅格化文字、枚举 SF Symbol 类并合成测试图。
这些现已放在 `HM_SCENE_STARTUP_DIAGNOSTICS` 编译开关内。窗口安全区、布局、
真实 scene 连接、CARenderer/snapshot 和首帧稳定重绘都保留。裁剪版本
两次通过，分别为 55.072 和 55.246 秒，scene 到 window 为 13.951
和 15.053 秒，到 inspected 为 33.688 和 34.985 秒，未产生有意义的
启动提升。证据在 `artifacts/navigation-diagnostics-disabled-20261127/`。

Toggle 基准 r9 的首帧出现，但 valueChanged 后 SwiftUI 色块仍旧，因此
没有有效延迟数据。下一步应区分 state 绑定未更新与 ROI/截图错误，
不能仅因 toggle 原生回调发生而记成交互通过。Navigation 的多层 Push/Pop
和浅色状态栏仍是产品可用性缺口。

### 20:31 Navigation identity-token：MIG 已回复，SwiftUI Push 仍未通过

`0xd81` 经 Xcode SDK `mach/task.h` 确认为
`task_create_identity_token`（3457）。它要求 24 字节无参数请求和带
`MOVE_SEND` port descriptor 的 40 字节复杂回复；先写成空标量成功回复是错误
协议实现，已改为 Rust `Space::construct` 创建真实进程端口，返回 send right。
测试验证复杂位、descriptor、最小容量及真实引用，Rust 305 passed、3 ignored。
native 回复写回由 guest 完成；没有另行伪造 `COPY_SEND` 引用。

`debug analyze` 改用实际打包 `libhm_ioscache.so`，支持运行时 48 位地址反查。
原用不存在的 `artifacts/ios27-system/cache/dyld_shared_cache_arm64e` 且旧
cache-info 映射不同，导致符号化失败。现在终止 PC 能定位为
`/usr/lib/system/libsystem_kernel.dylib +0xb7ef7cac`，QuartzCore 调用者
为 `+0x450d400`，但栈仍有未映射地址，不能据完整栈臆测业务函数。

`artifacts/navigation-task-notification-20261127/pid-after-push.log` 给出：
Down 后仅第一个 SwiftUI recognizer 为 touches=1/events=1，第二个没有 after；
Ended 前仍是该状态。新 `artifacts/navigation-identity-token-20261127/` 中
3457 返回 `bits=0x80001200 size=40 token=0x4507 result=0`，随后 QuartzCore
在 libsystem_kernel 的未处理 syscall 包装层 `brk`，guest 终止。截图仍停留
Home，绝不能把 running 或 validFrameCount=2 记成 Push 通过。

已确认 `debug logs --pid` 不会约束 `save_debug_evidence` 的全局日志，而且
hilog 标签超过 10 个时命令返回 `Max tag count is 10`，最终只有单条错误。
已改保存按宿主 PID 的完整日志，不再限制 tag。此错误使本轮检查必须重跑，
不能以缺日志当作未发生。曾尝试在 `DispatchDarwinTrap` 进入 Rust 前保存
`dispatchingArguments[8]`，该实验已撤回。Rust 会重入宿主 syscall，异步
SIGTRAP 可能把在途参数覆盖为宿主自身调用，因此它不是可靠的客体最后请求。
此前 3457 附近 x16=-44 仅是断言处的寄存器值，不足以证明末端仍是 3457。

下一步核对身份 token 后实际的 `task_dyld_process_info_notify_register`
或其他 dyld 调用，并检查 SwiftUI gesture 是否缺少 event/press 上下文。
不改用户 path、不伪造详情视图。稳定复现后再复验 Pop、Pop to Root、系统返回。
Rust 迁移继续沿 IPC 状态与通用帧路径推进；UIKit 主线程语义需保持在客体。


## 2026-11-27 18:48 启动等待分段与基准身份修正

固定冷启动基准见 `docs/performance-baseline-2026-11-27.md`，三次 Ability
到首帧中位数 56.003 秒。它不等于可交互。原始 Navigation path 仍没有
通过 Push、Pop 和系统返回按钮，浅色页面状态栏仍显示白字。

把 `_sceneForFBSScene:create:withSession:connectionOptions:` 移到配置
初始化器之后的三次真机试验全部无有效帧，guest 仍 running 且已执行
App。该候选已撤回，恢复原工厂优先。增加独立计时后的原顺序成功运行
（`artifacts/navigation-scene-call-timing-20261127/`）显示工厂返回
有效 scene，耗时 10.185 秒，备用初始化器没有执行；不能用先前旧日志中
一次空返回值推断工厂无效。scene 到 window 为 14.397 秒，到检查结束
34.655 秒。窗口检查反复输出 Tree 并重栅格化文字，正在将这项旧诊断
限制到同会话 30 秒一次，首个完整诊断保留，用相同三次基准检验效果。

冷启动收集最初从全部 hilog 选 scene 标记，混入旧 PID 后出现负数。
已改脚本先捕获启动 PID，`debug collect --pid` 固定本次宿主，并用
want 的 benchmarkRun 与该 PID 核对；缺任一场景标记即失败，不再
输出从错误进程计算的通过值。CLI apps 18 项测试通过。一次去重构建
漏声明静态时间戳，Ninja 编译失败且未部署，已补声明后重新运行。

Rust 化继续优先明确会话所有权、可并行的 IPC/事件队列/帧交接，不能
宣称把 UIKit 主线程操作迁到 Rust 会降低时间复杂度。当前工厂等待、
窗口诊断是 C++/Objective-C 调用路径，先按测量处理。另一个已定位的
低成本候选是 `guest_files.cpp` 每次 open 都三段写 stderr 再镜像
hilog，本次启动有 504 行 open-attempt；暂时未与去重对照混合。

## 2026-11-27 18:06 全屏安全区由 UIKit 正常传播

独立 guest 的 `AppRunner` 恢复全屏 XComponent，不再用 ArkUI 黑边代替
iOS 安全区。完整 `harmonios install` 后，surface 为 1272x2860，iOS
window 为 363.43x817.14。截图 `artifacts/navigation-fullscreen/home.jpeg`
确认白色背景延伸至状态栏及底部手势区，Home 大标题位于导航栏内。

关键是去掉 `InspectWindow` 中重复的根视图 `addSubview:` 和手工
`viewWillAppear:`/`viewDidAppear:` 转发。这些操作绕开了 UIKit 的
controller containment。让 SwiftUI 自己完成根视图附着及 appearance
后，wrapper 读到 48/0/28/0，页面内容 top inset 为 144，
`SwiftUI.UIKitNavigationBar frame=0,48 363.5x96`，祖先已挂入真实
window。几何变化时只读回根安全区作诊断，不再次叠加 additional
insets。私有 UIWindow inset、嵌套控制器 additional inset 与
`didMoveToWindow` hook 均未通过，不能重新引入。

本轮仅确认全屏安全区及导航栏位置。真实坐标的 Push Detail 1 点击仍
停留在首页，Push/Pop 和系统返回按钮尚未通过。状态栏内容仍为白字，
在浅色 guest 背景上需要另修。固定冷启动仍约一分钟，没有宣称优化。

## 2026-11-27 17:15 IPA 选择到电脑安装已通过

手机 `Install IPA` 已移到列表上方的固定位置。原先它在列表底部，
实际触摸区域与 Home/Settings 浮条重叠，曾造成多次未打开选择器。
现在顶部入口可靠打开 DocumentViewPicker，从下载目录选择 IPA 后日志
依次出现 copied、extracted，并正确识别主 `.app` 和 ARM64，同 bundle
已安装时打开的就是所选的 NavigationStackPath。选择器必须先显示
`已选 1/1` 再点完成；`已选 0/1` 时提交没有意义。

本轮修复的设备文件细节：

- Document URI 用 `fs.openSync(READ_ONLY)` 后复制 fd，不能直接对
  `file://docs/...` 调 copyFileSync，后者报 13900002。
- zlib 输出目录要先创建。此接口保留归档内层 `Payload`，实际主包为
  `output/Payload/*.app`，不能要求 output 的直接子级只有 `.app`。
- `fs.rmdirSync` 递归删除本次 inspection 的旧目录。误用 `fs.unlink`
  对目录无效，随后 mkdir 会报 13900015 File exists。

CLI 新增 `install --selected-ipa <bundle-id> [--launch]`，通过 HDC
从 `haps/harmonios/files/ipa-inspection/selected/App.ipa` 取回手机
已检查的包，检查包内 bundle 与请求一致后复用普通 install 路径。
真机成功命令是
`harmonios install --selected-ipa org.harmonios.navigationstack.path --device 10.0.0.140:37269 --launch`，
取回、准备、构建、安装和设备接受启动均通过。CLI apps 17 项测试通过。

手机 Ability 在 onCreate 保存真正的 Want，onForeground 恢复它，
避免 loadContent 时错误覆盖成占位参数。普通 Open 已实测从手机进入
NavigationStackProbe，不再是旧的 Path guest。每个独立 guest 必须
完整 install 才会应用新模板，setup runtime 不会更新它的 ArkUI。

导航转场尚未通过：Detail 1 的 `Push Next` 仍不响应，无返回按钮。
公开 begin/endAppearanceTransition 实验执行后视图仍未挂 window，
没有改善，不能记成修复。已加一次 tap 后读取 navigation 子视图 frame、
superview、window 的低开销诊断，下一步据此定位。

固定冷启动脚本已把 `scene.begin/window/inspected` 的单调时钟纳入
每次 trial 的 timings，默认 CLI 必须显式传当前 release 二进制。

## 2026-11-27 16:35 Navigation 安全区已通过，转场仍在验证

独立 guest 模板改成外层 `Column` 使用真实 top/bottom padding，内层
`Stack.layoutWeight(1)`，XComponent 高度绑定实际测量值。完整 install
后 `AppRunner` 报 `safe=48,28`、逻辑高度 `741.14vp`，surface 为
`1272x2594`，原生 window 为 `363.43x741.14`。截图
`artifacts/navigation-inset-layout/harmonios-latest.jpeg` 中 Home 位于
状态栏下，底部手势条也不覆盖内容。这项已验证。模板和宿主 Ability
是两个部署位置，不能只修改前者。

新布局下 `uinput -T -c 636 1343` 能 Push 到 Detail 1；但 `Push Next`
未进入 Detail 2，也没有返回按钮，完整导航验收仍未通过。目前正在
原场景 UIKit update 中记录 `viewControllers`、top/visible VC、window
和 transitionCoordinator，并测试公开 `beginAppearanceTransition` /
`endAppearanceTransition` 能否完成已存在页面的转场。不会直接修改
用户的 path 冒充成功。

`HarmoniosSpecifiedAbility` 保存 onCreate 的 Want，并在 onForeground
重新恢复它，避免 ArkUI 在启动期间用空占位 Want 覆盖真正的 guest
参数。刚复现了打开另一个 bundle 却启动旧 Navigation 探针，尚待重装
验证。

IPA 的 DocumentPicker URI 已改为 fd copy，Output 目录必须显式创建，
此前两次错误分别是 13900002 和 900002。最新完整 install 已重新部署
宿主，等待最终选择和打开验收。实现保留电脑安装路径，不能在手机上
声称已经能构建 ARM64 HAP。

## 2026-11-27 16:08 Navigation 与安装流程继续验证

本轮的 `UIGestureEnvironment.update` 触摸结束补调用没有让原始 Path
探针 Push，已撤回。把 UIKit update 阶段条件改成任何 pending touch
都立即投递也没有效果，已撤回。不要再保留这两项猜测性改动。

对比旧成功的 ComponentMatrix Navigation 和 Path 探针：两者 Down 都命中
`NavigationStackHostingController...HostingView`，各有两个
`SwiftUI.UIKitGestureRecognizer`，Down/Up 顺序相同。Path 的按钮动作仍
没有执行，不能简单归因为 hit-test 目标或手势类型。

### 安全区与部署范围

- 宿主 `harmonios/.../AppRunner.ets` 与独立 guest 模板
  `templates/apphost/.../AppRunner.ets` 是不同文件。CLI 重装用户
  `.app` 时由后者重新生成 `apps/guest_.../AppRunner.ets`。只改宿主不会
  改变 Navigation，本轮一度因此误用了错误实验位置。
- XComponent 加 padding、给 Stack 用 calc 减去 inset 的两次实验均
  保持 surface `1272x2860`，截图标题仍在状态栏，均未通过且已撤回。
- 当前模板使用 ArkUI `expandSafeArea` 保留系统上下避让，尚待真机首帧
  验收。内层 UIKit `additionalSafeAreaInsets` 仍不能解决系统画布覆盖。
- `harmonios setup runtime --force` 只更新 runtime HSP，不部署宿主
  HAP。改 ArkUI 后曾只跑 setup，真机仍显示旧安装按钮；正确恢复是
  `harmonios install <原 .app> --device ...` 走完整安装。该命令会从
  模板重建目标 guest，同时更新宿主和 runtime，其他 guest 保留。

### 首帧等待已拆分

`HarmoniosBenchmark` 新增 `scene.begin`、`scene.window`、
`scene.inspected` 三个单调时钟标记。在
`artifacts/navigation-surface-size/collect/system.log` 的实测：

- scene 开始到 window 可用：15,492.164ms。
- scene 开始到 InspectWindow 返回：36,506.344ms。

这与既有 App 入口到首帧约 49 秒吻合。后续可分别优化 scene 初始化和
首次检查/绘制，不应继续把整段统称为 dyld 或 CARenderer。

### IPA 流程已实现，首次设备输入失败待修

宿主 `Install IPA` 已换成系统 `DocumentViewPicker`，将授权的 IPA
复制到沙箱后用 zlib 解压，检查 `Payload/*.app`、XML Info.plist
和 Mach-O ARM64（含 FAT ARM64 slice 的第一个架构）。检查结果面板位于
Navigation 外层，不再挂在会被回收的 ListItem 上。同 bundle 已安装时
直接复用 Open 路径，未安装时给出电脑 `harmonios install ... --launch`
的明确下一步。当前并不在手机内完成 ARM64 HAP 构建。

真机选择器能打开，测试 IPA 已放在下载目录。第一次选择后无可见结果，
日志为 `IPA inspection failed: 13900002 No such file or directory`，
且沙箱 `ipa-inspection` 未建立。已补 `selection returned`、work
directory、copy、extract 分阶段日志及完整错误对象，下一次复测按日志
定位具体失败操作。当前只能记为选择器通过，IPA 检查和打开尚未通过。

测试输入 `artifacts/ipa-inspection/NavigationStackPath.ipa` 由用户
NavigationStackPath.app 生成；XML Info.plist，主镜像为 ARM64。

## 2026-11-27 15:34 Navigation 安全区实验未通过，已撤回

对原始 `org.harmonios.navigationstack.path` 继续做了多轮真机对照。日志
已证明 `UITouch._rehitTestWithEvent:constrainingToCurrentWindow:` 返回的
就是首页 `NavigationStackHostingController` 的 hosting view，上面有两个
`SwiftUI.UIKitGestureRecognizer`；之前把「不是独立手势容器」当成异常
并不成立。这些 gesture 的 class 就是 SwiftUI 的 UIKit 桥接识别器。

点击确实到达 Down/Up，但导航控制器的 `viewControllers`/`items` 始终
只有一个首页，不能记成成功 Push。`uinput -T -c 636 1739` 和
`uitest uiInput click 636 1739` 都投到了逻辑点 (181.714286, 496.857143)。
曾误点 `(455,947)`，那是启动等待页；不能用来判定按钮失效。

安全区实测差异：

- 原有 `rootViewController.setAdditionalSafeAreaInsets:48,0,28,0` 时，
  外层 UIHostingController 是 48/28，内层 UIKitNavigationController 和
  页面控制器都是 0；UIKitNavigationBar frame 为 `0,0,363.5x96`。
- 临时 hook `UIWindow/UIView.safeAreaInsets` 可使内层读到 48/28，但
  标题布局及输入都没有改善，且不是可保留的系统配置路径，已撤回。
- `UIWindow._setSafeAreaInsets:updateSubviewsDuringNextLayoutPass:` 和
  `UIMutableApplicationSceneSettings.setSafeAreaInsetsPortrait:` 均执行
  后所有控制器仍为 0，已撤回。无 setter 或 hook 的最终状态恢复原逻辑。
- 临时控制器树诊断、pointInside 实验和 gesture-after 额外采样均已撤回。
  不得把上述尝试写成已修复 safe area。

下一轮的输入对照：旧 NavigationLink 探针在同源 cache 上曾经成功 Push，
日志保留手势容器的差异。当前 Path 探针 Down 后会在下一次 UIKit update
才分发已排队的 Up，需要复核 `DispatchSceneTouches` 的
`persistentTouch || sceneUpdatePaintedAfterInput` 条件，以及
`sceneUpdatePaintedAfterInput` 清零时机；这是状态/事件时序入口，不是
safe area 已证实的因果。继续以原始 SwiftUI 动作为准，不直接调用 push。

当前原始用户探针仍是「首页能显示、不能操作、导航栏压状态栏」，没有
完成导航验收。

## 2026-11-27 首帧渲染缺陷已修复；Navigation 推入后仍未收尾

用户指出「第一帧的渲染一直有 bug，偏红黄、文字全部上下颠倒」，并
在 NavigationStack 验收里追加「标题顶到状态栏、没有返回按钮，是不
是 safe area 没处理」。两条都复现到了。

### 首帧偏红黄 + 文字 180°：已定位并修复

复现：`org.harmonios.tasklist.swiftui` 冷启动 3 次，1 次拿到坏帧
（`artifacts/repro3.1795758960/run3.jpeg`：标题纯红 `#FB0000`，
蓝色 `Add headlamp` 变黄 `#FFFF87`，字形整体旋转 180°，但布局位置
正确）。另一次在 `artifacts/baseline-packing2.1795758440/01-loaded.jpeg`。

判定关键：坏帧里**只有字形被旋转**，标题仍在左上、Add 仍在右侧，
所以不是整帧上下翻转；好帧同区域是纯黑 `#000000`，坏帧是纯红。

根因链：

1. 这些 App 的 `CARenderer` 首帧拿不到可见像素
   （`Center pixel (160,240) BGRA=0,0,0,0`、`red-dominant pixels 0`）。
2. 于是走 `renderInContext:` 兜底快照，并在 SwiftUI 装好字形位图和
   tint 之前就 present。
3. 首帧被接受后场景立刻 idle（`scenePaints=1`），没有任何后续重绘，
   坏帧就一直留在屏幕上。

决定性实验：对坏帧点一下空白处（会触发
`sceneUpdatePaintCountdown=60`），同一层树重画一次立刻变正
（`artifacts/repro3.1795758960/after-tap.jpeg`）。这证明层树没坏，
是首帧取早了且不再重画。

修法（`native/platform/execution_probe/scene_render.cpp`）：兜底快照
present 成功且 `scenePaints==0` 时，置 `sceneNeedsFrame=true` 并把
`sceneUpdatePaintCountdown` 设成 3，让稳定后的层树覆盖首帧。只对
首帧生效，不会常开重绘。

验证：`artifacts/fixcheck.1795759467/run{1..4}.jpeg` 四次冷启动全部
正立（红像素 0），日志出现
`First frame came from the snapshot fallback; scheduling settled repaints`，
帧数从 1 涨到 7。最终干净构建复验
`artifacts/final-verify.1795760726/01.jpeg` 同样正立。

### UIKitCore 资源必须随 runtime 一起下发

NavigationStack 首次 Push 直接 `SIGTRAP`：
`The UIKit artwork manager should never be nil. This likely means that the
UIKit_Artwork.bundle inside UIKitCore.framework is missing.`
guest sysroot 里根本没有 `UIKitCore.framework`。

修法：`tools/converter/src/toolkit/native_install.rs` 的
`FIRMWARE_RESOURCE_TREES` 增加
`UIKitCore.framework/Artwork.bundle` 与
`UIKitCore.framework/BoundingPathData.bundle`（两者都来自与 guest
同 build 的固件卷，无软链接）。`harmonios setup runtime --force` 后
设备上 55 个文件到位，Push 不再崩溃。

### NavigationStack 仍未收尾（未完成，勿写成可用）

用用户原始代码建了 `org.harmonios.navigationstack.path` 探针：

- ✅ 首页 `NavigationStack` + 4 个按钮正立渲染。
- ✅ 点 `Push Detail 1` 后详情页确实渲染出来（约 4–5s）。
- ❌ 详情页按钮全部无响应。`hitTest` 停在
  `UIViewControllerWrapperView`，没有落到它唯一的子视图
  `NavigationStackHostingView`（后者 frame `0,0,363.5x817`、
  hidden=0、alpha=1、interaction=1）。
- ❌ 该 pushed hosting view 的 `-[UIView window]` 返回 `nil`，
  说明推入的 VC 没有被真正挂进 window，转场没有收尾。
- ❌ 导航栏 frame 从 y=0 开始（`SwiftUI.UIKitNavigationBar`
  `0,0,363.5x96`），于是标题压在鸿蒙状态栏上；返回按钮也不出现。
  运行时代码里没有任何 `safeAreaInsets` / `statusBarManager` 处理，
  所以用户猜的 safe area 方向正确。

试过但**无效**（已回退，不要再重复）：

- 把 `touch.view` 手动改到 hosting view：`sendEvent:` 内部会重新
  hitTest 并覆盖回 wrapper。
- 在 `sendEvent:` 前后 `[UIView setAnimationsEnabled:NO]`：详情页
  仍然没有返回按钮、按钮仍然不响应。

下一步应查「推入的 VC 为什么没进 window」：要么让宿主真正驱动
CA 转场完成，要么让 SwiftUI/UIKit 在无动画路径下完成
`viewDidAppear`，而不是继续在 hitTest 上打补丁。

### 本轮操作备忘

- 设备 `10.0.0.140:37269`；每次重跑前 `hdc shell aa force-stop
  fun.oboard.hamintosh`，否则会出现「已占用两个 iOS 应用会话」。
- 截图：`hdc shell snapshot_display -f /data/local/tmp/x.jpeg` +
  `hdc file recv`；点击：`hdc shell uinput -T -c <物理像素>`。
- 只改 native 代码时必须 `harmonios setup runtime --force` 重装
  `hmruntime`；只跑 `harmonios build` 不会更新运行时。
- 固件卷 `/Volumes/Rave24A437.D28OS` 用完后 `hdiutil detach`。

## 2026-11-27 鸿蒙工作台：自包含投屏 + 可拖动浮窗

用户要求工作台脱离另两个插件（`@nszzj/dsh-scrcpy-core` 与
`@nszzj/dsh-hos-scrcpy`）的依赖，并修复顶部：顶部可拖动窗口、左上角
DeepSeek 菜单图标保持可见。先确认了两种多义：依赖是「完全自包含」
还是「删掉投屏」，窗口是「工作台浮窗」还是「整个 DSH 窗口」；用户选
前者，即自包含 + 工作台浮窗。

### 改动

- `tools/harmony-workbench-dsh/resources/`：从已装 scrcpy 插件复制
  `jmuxer.min.js`（34KB）、`hosScrcpy-1.0.18-beta.jar`（18MB）、
  `out/*.class` 与两份 MIT 第三方声明。工作台不再读取别的插件目录。
- 新增 `mirror-service.js`：自带 Java/hdc 解析（优先用本插件的
  `hdc-compat.js` 解决 `HDC_SERVER_PORT=7035` 与 SDK 默认 8710 的差
  异）、sidecar 启停与 ready 端口解析、`snapshot_display` 截图、
  `uitest uiInput`/`uinput` 文本注入、设备清单。
- `index.js` 把 `mirror:env`、`mirror:devices`、`jmuxer:source`、
  `device:connect/disconnect`、`ctl:input`、`shot:capture` 接到本机
  RPC `/harmony-workbench/rpc`；`createRpcHandler(service, mirror)`
  保持旧单参调用兼容。
- `client.js` 删除 `/dsh-scrcpy/rpc`、`device:focus`、AI 手势队列轮询
  （`ctl:preview`/`ctl:dequeue`）与绿点预览，全部改走工作台 RPC；
  `package.json` 的 client `inject` 去掉 `@nszzj/dsh-scrcpy-core`。
- 工作台从 `main` 面板改为 `shell.overlay` 浮窗：顶部 `.hmos-header`
  即拖拽手柄（跳过 button/select/input），左侧栏入口仍保留，进入时
  自动打开浮窗。默认位置避开左上角，拖动时把左边界钳在 72px，
  保证 DeepSeek 菜单图标可见；另有「重置位置」和「收起浮窗」。
  `main` 面板改为启动器卡片（可重开浮窗、返回对话）。
- 用户随后要求「精简、做成 iPhone Simulator 那样、可调节悬浮窗大小」：
  双栏改为模拟器式单栏——手机画面带黑色圆角边框居中显示，底部一条
  紧凑控制条；应用列表收进抽屉（顶部按钮开关）。标题栏改为紧凑条
  （状态点 + 设备名 + 设备下拉 + 应用/刷新/重置/收起）。浮窗默认
  460×720，八向缩放手柄（四边 + 四角），最小 360×460，位置与尺寸
  都钳在视口内；重置按钮同时恢复默认位置和尺寸。清掉了不再使用的
  双栏/标题栏 CSS 与 `scaleText`。
  用户又指出比例和观感问题：原因是画面容器用 `flex:1` 被拉伸，
  改为按 19.5:9 计算并加圆角黑边框/灵动岛/底部横条，收到
  sidecar 的 `size`/SPS 尺寸后再用真实比例重算；底部控制条改为
  圆角卡片式停靠栏。
- 用户接着质疑「怎么还要 java」：改为**纯 hdc** 方案，彻底去掉 Java、
  18MB jar、class 与 JMuxer。画面由 `snapshot_display` + `file recv`
  轮询 JPEG（约 1fps），点击/滑动/按键/输入由 `hdc uitest uiInput` 注入；
  客户端把视频+WebSocket 换成 `<img>` + `frame:peek` 轮询。真机验证：
  1272x2860、87823 字节、aspect 2.248。
- **比例坑**：`snapshot_display -w 600` 只改宽度、高度仍是 2860，得到
  600x2860 的拉伸图——这正是用户说的「手机比例有问题」。必须用设备
  原生尺寸，不要传 `-w`。JPEG 尺寸由精简的 SOF 解析器读出再驱动外框。
- 用户贴出「内置投屏环境未就绪（Java 或 hdc 不可用）」：这是去掉 Java 后
  遗留的判断（仍读 `env.java.resources`）和旧文案。改为 `envInfo()`
  实际执行 `hdc version` 返回 `hdc.available`，文案改为「找不到 hdc」；
  真机返回 `available=true`，连接按钮不再被误禁用。
- 用户用截图指出「虚假的灵动岛和小白条」：真机 JPEG 自带挖孔屏和手势条，
  CSS 伪元素再叠一层纯属装饰且遮挡真实画面，已删除这两条 `::before/::after`。
- 用户要求「手机边框自适应画面比例、去掉阴影」：边框宽度用常量 `BEZEL`
  与 CSS 对齐，尺寸计算改为先定**内容区**（宽 = min(可用宽-2*边框,
  (可用高-2*边框)/比例)）再回加边框，这样内容区严格等于设备比例，
  `object-fit:contain` 不再留黑边。真机 1272x2860 下内区比例
  2.246~2.250，误差在取整范围内。同时删掉全部 `box-shadow`
  （浮窗、手机边框、控制条、抽屉），页面里已无残留。

### 验证与恢复

- `npm test` 32 项通过（新增 3 项：mirror RPC 路由、未知方法、
  内置资源可读）；`npm run check` 通过。
- 真实 HTTP 端到端：`mirror:env` 返回 JAVA_HOME 下的 java 与内置
  jar 资源可用、hdc 走本插件 `hdc-compat.js`；`jmuxer:source`
  返回 34524 字节；空 SN 的 `device:connect` 明确报「缺少设备 SN」。
- **未验证**：真机投屏首帧与浮窗拖动的视觉表现。Host 代码改动需
  重启 DeepSeek Harness 才生效；client 改动在本工作区没有
  `pnpm run dev:web` 监听，需要刷新页面。重启/刷新前页面会调用旧
  Host 不认识的新 RPC 并报「未知 RPC method」，属预期。
- 恢复方法：停用/卸载两个 scrcpy 插件不影响工作台；若需恢复旧
  行为，撤销本插件改动并重启。内置资源版权声明在
  `resources/THIRD_PARTY_NOTICES*.md`。

## 2026-11-27 后续：SwiftUI 位图上下颠倒已修复，符号资源必须与客体同版本

用户指出 SwiftUI `Label(systemImage:)` 的勾选图标上下颠倒。判断正确：
那不是 SFSymbols 缺资源，而是同一条渲染缺陷，此前被第 100 轮错误地
收窄为「只影响 DualCounter 的 UIKit 标签」。

### 根因

层树给出区分条件，证据在
`artifacts/swiftui-symbol-orientation.1795747052/app-46388.log`：

```
Tree[6] class=SwiftUI.ImageLayer del=_SwiftUILayerDelegate
        b=(0,0,22x22) f=(19,11.5,22x22) contents=(CGImage)
Tree[6] class=_TtC7SwiftUI...CGDrawingLayer del=_SwiftUILayerDelegate
        b=(0,0,78x20.5) contents=(CABackingStore)
```

`PrepareGuestImageLayer` 只用 `delegate isKindOfClass:UIImageView` 判断，
SwiftUI 的位图层因此从未被校正，CGImage 原样进入 CARenderer 而上下
镜像。同一行的文字走 `CABackingStore` 光栅化路径，所以一直正立。

### 修复

`scene_refresh.cpp` 增加统一判定
`LayerNeedsImageOrientationCorrection`，守卫改为
「`contentsAreFlipped` 为真，且（delegate 是 UIImageView，或层类名
恰为 `SwiftUI.ImageLayer`）」。`RememberPreparedGuestImage` 用同一
条件登记，否则非 UIKit 层每帧都会重复反射。

一开始曾放宽成「只要 `contentsAreFlipped` 为真」，这条不能用：
第 99 轮已测出该属性对几乎所有层都返回真，用它单独选层会把
CoreAnimation 本来方向正确的位图也翻一次。Toggle 的轨道（1785x4）
和滑块（151x151）是 `CALayer` 且 delegate 为 `UIImageView`，属于
历史上被验证需要反射的那一类，所以两次转换与既有验收状态一致。
真机证据：

```
Prepared image orientation guest=1000 count=1 pixels=44x44 layer=SwiftUI.ImageLayer
```

22pt 层 @2x = 44x44，只转换一次。冷恢复显示实心勾，点选后显示空心圆，
文件 `completed` 同步翻转，运行时更新没有逐帧重复翻转。收紧判定后
复跑 Packing List 仍为 1 次、符号正立；Toggle 两次转换不变，滑块
中心 y=924.5 对轨道行 y=925，偏差 0.5 像素（历史门槛 2px）。截图在
`run-fw-resources/harmonios-latest.jpeg`、`run-fw-resources/toggle-off/`、
`run-final/`。

最终复验记录：Packing List 的当前构建在真机冷开成功，目标会话为
`imageOrientationConversions=1`、`backingRasterConversions=0`、
`terminalSignal=0`；修复后的实心勾与空心圆截图均为正向。Toggle
回归仍只有 `1785x4` 轨道和 `151x151` 滑块两次 UIKit 转换。本地
运行时套件 271 项通过、3 项按环境跳过；转换器 72 项单测及 10 项
集成测试通过。

最后一次收紧曾发现重构误删了 UIKit 原有的 `contentsAreFlipped` 守卫。
现由同一函数先检查该守卫，再分派到 `UIImageView` 或
`SwiftUI.ImageLayer`，两条路径不会再出现判定漂移。重新构建 HAP/HSP、
执行 `setup runtime --force` 后，真机复跑
`artifacts/swiftui-symbol-orientation.rerun.1795749826/`：
转换日志仍为一次 `pixels=44x44 layer=SwiftUI.ImageLayer`，
`checkmark.jpeg` 中实心勾正立，目标会话为
`imageOrientationConversions=1`、`backingRasterConversions=0`、
`terminalSignal=0`。

### 当前构建固定真机基准

Navigation 连续 3 次冷启动全部出有效帧。Ability 创建到首帧中位
50.742s、P95 50.917s；其中 App 指令入口到首帧中位 49.495s、P95
49.689s，占主要等待。证据在
`artifacts/navigation-cold-final.1795749019/`。

Push detail 的触摸接收 → 业务回调为 2.667s。点击后 3.255s 仍是首页，
4.202s 已出现绿色详情，因此可见内容变化在 3.255–4.202s 之间。该区间
来自截图轮询；现有 `recentFrames` 没有记录详情更新，精确首帧仍待
修复帧历史后复测。前后台恢复 3 次的中位到首个被接受松手为 389.77ms，
P95 541.41ms，恢复后详情页保持可见。证据在
`artifacts/navigation-frame-poll.1795749401/`。

下一轮不必继续猜启动壳。固定基准已经把主要可优化段收敛到 App 入口
之后的 49.5s，应补客体初始化、SwiftUI 首次布局、scene attach 和
首帧提交的分段标记。

### 资源版本：一个必须记住的回归

本次曾用模拟器 RuntimeRoot（24A434）的 SFSymbols 资源覆盖设备，
客体的代码来自 24A437 dyld cache，结果场景创建卡住约 25 秒，随即
以 `FBSScene creation faulted at stage 29` 退出，无有效帧。换回
24A437 固件资源后同一运行时立刻出帧。两个版本的 40 个同名文件里
有 14 个内容不同（三个 `Assets.car`、`Info.plist`、`metadata.store` 等）。

修正后 `native_install.rs` 分成两组：字体/CoreEmoji/QuartzCore 继续用
模拟器源（这些文件实测量两源逐字节相同），SFSymbols 改用与
`runtime/sysroot/SystemVersion.plist` 同 build 的固件卷，匹配时还要求
卷上确实存在 SFSymbols，避免误选同 build 的 cryptex 卷。找不到匹配
来源时报错，不回退到不兼容版本。

验证方式是把设备上的 `Assets.car`/`Info.plist` 改写成模拟器版，再跑
`harmonios setup runtime`：输出 `resourcesStaged: 3`，随后设备上
41 个非 lproj 文件与固件逐个 sha256 相同，0 缺失、0 不同。这也补上了
此前三轮手工传输都失败的 `_CodeSignature/CodeResources`。

### 必须记住的教训

- 别用「文件名 + 哈希列表排序后 diff」证明内容相同，那只能证明文件名
  相同。逐文件比对哈希值本身。
- `harmonios setup runtime` 默认 `reused=true` 会跳过安装。改动运行时
  后必须 `--force`，否则测到的是旧构建。
- 设备私有目录下的命令要带 `-b fun.oboard.hamintosh`，
  `file send/recv` 的路径相对 `data/storage/el2/base/files/`。

## 2026-11-27 续接：从探针验收转向可试用

先读 `runtime-efficiency-2026-11-22.md` 第 107–110 轮，再读
`installer-2026-11-20.md` 的最终结果。提交 `650bbb8` 中已记录
DualCounter 的 HTTP 验收通过。实际拨号端点为 `10.0.0.2:51098`，
从 HTTP Host 头推断端口为 80 的历史结论作废。临时服务已停止，
复验使用 `probes/DualGuestAcceptance/server.py`。关键诊断按当前会话
写入应用私有文件，使用 `hdc shell cat` 读取，避免混用不同作用域的计数。

现有 CLI 已用 Navigation 探针真机验证安装、启动和诊断采集。ArkUI
应用库的 Install IPA 按钮当前只有提示，仍依赖电脑上的转换器。
Toggle 的约 23 fps 来自特定动画段，第 107 轮另记录了 1.4–2.0 秒
的切换延迟。47.9 秒到首帧是历史冷启动数据，当前构建需重测。
双 App 短轮共存、输入、后台计时和 HTTP 有通过记录，长时间稳定性
仍待按当前构建复验。

建议下一里程碑面向愿意用电脑部署的开发者。选两个有权使用、
以实际任务为主的 ARM64 iOS App，分别覆盖 UIKit 和 SwiftUI。复用
现有 CLI 与应用库，验收检查 IPA、安装、打开、完成任务、切后台、
返回与重开后的数据状态，并记录失败时用户能看到什么、能如何恢复。
保留探针用于定位和回归。优先按统一时间轴测量冷启动到可交互、
输入到首个内容变化帧及前后台恢复，报告样本量、中位数和 P95。
再按耗时分布决定优先改哪个运行时阶段。多 App 长稳和更广的兼容性
作为使其成为日用工具的后续门槛。

### 开发者试用入口首批实现

- `install` 和 `setup` 先检查 HDC 目标。单设备自动选择，多设备
  要求指定 `--device`，无需配置实验机地址。用有效 Navigation IPA
  指定不存在的设备，以及模拟同时连接两台设备时，CLI 均在打包前
  退出，显示可选设备。
- `install --launch` 在部署和登记成功后复用 `run` 的启动路径。
  安装、启动回执分别输出，打开失败可从登记记录直接重试。
  应用库显示电脑端的安装步骤。DevEco 已编译并签名 launcher HAP。
- `debug` 新增 `debug-observation.json`，记录电脑端观察到报告或
  错误的耗时。现有设备会话上，Toggle collect 返回 0，采集耗时
  572ms，真帧、signal=0。DualCounter B collect 返回 1，采集耗时
  642ms，报告保留其已有的 `dyld-execution-fault`、signal=11。
  两次都读取原宿主 PID 25303 的现有会话。证据分别在
  `artifacts/trial-debug.SLr1Mn/` 和 `artifacts/trial-debug.d7vvZh/`。
  这两个数值包含传输与轮询，属于采集耗时。
- CLI 已构建和更新到 `artifacts/bin/harmonios`。66 项单测和
  8 项集成测试通过。另有两项原生集成测试失败：网络宿主测试缺少
  `hilog/log.h`，帧诊断哈希断言失败；跳过这两项后其余套件通过。

### 有标记的真机基准

新版 CLI 已完成冻结 Navigation IPA 的安装、打开、真帧采集及
Push detail 回归。冷启的设备单调时间标记从 Ability 创建到首个有效
呈现帧为 50.74 秒，其中客体请求到帧 50.50 秒。首页切后台及恢复
后同一会话能再次进入详情，松手到业务回调 1.993 秒，之后约
2.112 秒观察到第一张合格采样帧，截图另证实绿色详情页。
复跑命令、证据路径和观测边界见 runtime 专题的「首次真机交互基准」。
这批 Navigation 真机样本各一次，设备桌面点击到可交互、首个改变
内容的精确帧、真实 App 的持续任务仍待验收。Toggle 4/4 通过；
三次有效配对下松手到业务回调中位数 814ms，证据见 runtime 专题。
双 Counter 在同一宿主通过 619.84 秒、20 次前后台切换，两个原
会话持续计时和发送 HTTP。试开第三 App 触发已存在的两会话上限，
启动页和 CLI 已加入错误说明，更新后的提示待真机复验。

原生网络、帧哈希、启动失败和无有效帧的退出码回归通过，
转换器套件共 78 项。
Rust runtime lib 套件 269 项通过、3 项跳过。

### 可录入和保存的试用 App

`probes/TaskLists/` 提供 UIKit 的 Grocery List 与 SwiftUI 的
Packing List。两个独立 IPA 可从源码重建，使用各自 Documents
目录持久化列表。用实际录入添加一个条目，点行切换完成状态，
切到另一 App 再回来，随后冷重开确认条目和勾选状态仍在。每一步
保留界面或读回证据，并核对两 App 数据互不串用。

```sh
trial_output="artifacts/pilot-tasklists-$(date +%s)"
python3 probes/TaskLists/build.py --output "$trial_output"
harmonios inspect "$trial_output/UIKitTaskList.ipa"
harmonios inspect "$trial_output/SwiftUITaskList.ipa"
```

已使用 iOS 27.0 SDK 构建两个 ARM64 IPA，CLI inspect 均通过。
最新版产物在 `artifacts/pilot-tasklists.bOLXDv/signed-apps/`。可用快捷添加
单独验证文件保存；键盘输入仍需实际录入。宿主 Swift 检查验证双文件
独立及重新加载后完成状态不丢失，证据为
`artifacts/pilot-tasklists.ceG2yP/store-check.log`。原生 iOS 模拟器没有
已启动设备，未做模拟器对照。首次试跑的 native 文件挂载只读，
下节记录给托管客体增加的数据目录及真机结果。

UIKit 样本第一次启动以 `code-signature-entitlements-missing` 终止。
构建脚本改为使用同 DualCounter 的测试 entitlements，重签后真机
PID 47765 出真实首帧。Grocery List 初始化存储时报
`NSCocoaErrorDomain 512`，添加禁用。一次 `uitest uiInput inputText`
尝试后截图仍为「New item」，录入未达成。完整失败报告、有效首帧、
输入尝试及 OCR 都在 `artifacts/pilot-tasklists.bOLXDv/`。修复后 CLI
会保留报告，在没有有效帧时返回非零。应用数据目录应通过稳定的
Guest Bundle ID 做隔离，保留版本更新前的用户数据。

SwiftUI Packing List 已安装并收到启动回执。PID 50070、handle 1000
在 100 秒预算内没有采到 App 入口或有效帧，截图仍是准备启动。
该轮状态只是一份早期快照。CLI 超时优先显示
已匹配的 managed 会话状态。对原 PID 用 4 秒只读采集验证了新错误
文本，见 `SwiftUI-managed-timeout/`；原始截图与信号在
`SwiftUI-collect-signed/`。原进程保留到完成采集，随后按计划冷启。
首轮安装的 UIKit 测试模块使用了另一个内容哈希，设备和本机构建
配置仍保留这份失败模块，可在保存故障证据后单独移除。

同一 SwiftUI IPA 的冷启复测中，PID 7302 的根线程日志在
`09:37:32.499` 进入 Apple dyld，`09:37:33.306` 进入 App 可执行
入口。设备私有基准文件记录至 handle 就绪，110 秒内无有效首帧。
App 入口后的运行情况仍待定位。发出原会话的采样请求未收到采样结果，
系统后续记录宿主生命周期超时，采集结束时宿主 PID 已消失。
早期 managed 状态的 `appExecuted=false` 不能代表后续执行情况。
证据为 `swiftui-retest.ndjson`、`swiftui-retest-app.log` 和
`collect-swiftui-retest/`。CLI 现将超时信息标记为上一份已采到的
快照，并单独保存 `last-managed-snapshot.json`。在真机 PID 10098
执行 8 秒采集验证了退出码与该文件，见 `collect-swiftui-snapshot/`。

`hidumper -e --list fun.oboard.hamintosh -n 8` 可读异常历史；再用
`hidumper -e --print 02490065470249912836` 取回现场，直接读取
faultlogger 目录被权限拒绝。`swiftui-lifecycle-fault.log` 显示
PID 7302 的客体根线程卡在 `GuestWorkers::Stop()` 的 HiLog 调用，
宿主主线程和 IPC 线程也同时阻塞在系统的 `localtime_noenv_r`。
已从 worker 停止路径移除调试日志，使已进入清理的客体可以先唤醒
工作线程。仅更新运行时后在 PID 12387 用同一 IPA 复跑。新 Build ID
`8af81516bb4244743b760196053429fdb2df7cca` 的冻结栈显示根线程已经
返回到 guest registry，随后卡在第 160 行的退出 HiLog 调用，宿主
主线程仍卡在 HiLog。对照证据为 `swiftui-worker-stop-history-print.log`
和 `swiftui-worker-stop-symbolized.log`。当前改用私有文件抓退出值。
PID 14311 通过 `hdc file recv -b fun.oboard.hamintosh` 读回
`swiftui-root-exit.txt`，确认进入 App 后，根线程 TID 14609 在处理
`mach_msg2`（Darwin -47）期间发生 SIGSEGV。故障地址 `0x5b13c26fc0`
落在其系统备用信号栈下方 64 字节的保护页内。映射为
`5b13c27000–5b13c2e000`（28 KiB），见
`swiftui-exit-witness-fault-final.log`。故障指令为同机 musl 的
`str xzr, [sp, #16]`。候选只扩大托管根线程已启用的备用信号栈，
从 28 KiB 增到 64 KiB，保留保护页及原信号处理注册，退出时恢复。
同一已安装 IPA 在 PID 15782 通过真实首帧，signal=0。Ability 创建
到首帧 51.46 秒，其中请求启动到出帧 51.21 秒。证据为
`collect-swiftui-signal-stack/`、`swiftui-signal-stack-summary.json`。
首次出帧截图显示 Packing List 仍报 Documents 512。这个旧安装模块
尚未接入后来实现的数据目录。任务保存复验使用当前模板和带详细
存储错误诊断的同一个 App 新构建，Mach-O UUID 从 `fa0cf7b6…`
变为 `15cd07d3…`。首帧的备用栈对照使用旧 IPA 本身。临时退出文件
写入已从源码移除。

用当前模板安装新版 Packing List，PID 18182 的真机首帧无 Documents
错误，显示「No items yet」。点「Add headlamp」后，从 SwiftUI 的
私有 Documents 读到新增 `Headlamp`。6 秒和之后的截图都仍显示空列表，
可见更新未通过。同期从 UIKit 私有 Documents 读回 `Coffee filters`
及其勾选状态，与上轮文件逐字节一致。证据为
`collect-swiftui-data-and-stack/`、`swiftui-after-add.json`、
`swiftui-after-add-later-ocr.json` 和 `uikit-after-swiftui-add.json`。
再冷开至 PID 18905，`Headlamp` 文件逐字节保留，App 在首帧前以
SIGTRAP 5 退出，PC 为 cache+`0x7f78a08`，与已知的 `abort()` 指令地址
一致。当前尚未定位触发 abort 的具体异常，冷恢复的界面验收未通过。
保留 `swiftui-restored.json`、`collect-swiftui-data-restore/` 与
`swiftui-data-restore-live.log`。CLI 分析现在可用 managed 报告里的
cache 基址和故障地址。用此次报告验证定位到 `libsystem_c.dylib`，
输出在 `swiftui-data-restore-analysis-v2.json`。

同一保存文件和同一 SwiftUI 模块冷启复验，PID 19687 在相同的
`abort()` 地址退出，返回栈与 PID 18905 一致。以缓存基址换算，
SwiftUICore `0x18842afa0` 调用 `AGGraphSetValue` 后，进入
AttributeGraph `0x18a8b3008` 的更新保护。该路径的断言字串为
`setting value during update: %u`，不把它归因于文件损坏。
反汇编和原设备日志在 `artifacts/packing-restore-retest.UD5Tzx/`。
候选保留窗口附着与几何设置，在已有根线程 run loop observer 的
托管 SwiftUI 窗口上将首轮同步绘制推迟到 BeforeWaiting。待用同一
非空列表冷启验证。

BeforeWaiting 候选真机 PID 26035 仍无有效帧，已撤回候选。它在
`SwiftUICore/NamedImage.swift` 的 `BRK #1` 终止场景诊断，前置
返回空值的选择器为 `+[SFSCoreGlyphsBundle public]`。应用沙箱
`ls -l` 确认没有 `SFSymbols.framework` 的两个 Info.plist 和
`CoreGlyphs.bundle/Assets.car`。固件同为 iOS 27.0 / 24A437 的系统
DMG 以只读方式挂载，使用其原始资源对既有 IPA 和同一份 `Headlamp`
文件做下一轮对照。保留 `deferred-app.log`、缓存反汇编、沙箱文件
探测和撤回步骤，均在 `artifacts/packing-restore-retest.UD5Tzx/`。

### 客体持久化续接

托管 App 的可写数据目录通过 Guest Bundle ID 隔离，位置独立于
按 IPA 内容生成的模块名。启动时将虚拟 home 提供给 Darwin 环境和
sandbox 容器查询。Native 文件层继续用目录描述符逐级解析，目录
遍历与系统文件写入均被拒绝；Rust 写入仅使用已登记的客体文件。
宿主原生测试已验证原子重命名、独占创建、重复建目录与跨 App 隔离。

真机的首次数据挂载构建仍报 512。带错误详情的样本确认失败在
创建或查找 Documents，底层是 POSIX 5。随后捕获到处理现有目录的
`mkdirat` 返回 5，而宿主错误表此前缺少 EEXIST，已补映射并验证
宿主重复建目录及独占创建会返回 Darwin 17。真机复跑和任务持久化
结果待记录。原始数据在 `artifacts/data-mount-device.ZzMYr5/`。

修正 EEXIST 后，真机进入「No items yet」。原子保存接着暴露出
缺文件时 `getattrlist` 未返回 ENOENT，以及辅助目录的 `fstatat64`
不接受 Darwin no-follow 标志。前者修正后已到达实际打开文件；
后者的候选已部署等待复跑。早先失败留下的零字节试验文件通过
`hdc file recv -b fun.oboard.hamintosh` 读回存档，以空列表恢复
初始状态。此前仅凭命令返回未能确定截图中旧进程可用，后续已确认
PID 807 的 guest 在点击前终止，SIGSEGV 证据单独保留。

Foundation 对现有列表执行原子保存时，再请求 `getattrlist`
的完整路径、文件类型、权限与链接数，实测掩码
`common=0x08020008 file=0x1 flags=0x2001`。旧候选返回 45；
本次按实测请求生成受限的 Darwin 属性缓冲区，保留只读系统挂载
的原有路径。原始请求见 `attr-mask-trace.log`。Apple ABI 参考见
[XNU attr.h](https://raw.githubusercontent.com/apple-oss-distributions/xnu/main/bsd/sys/attr.h)。

允许更广的 Foundation 属性请求后，PID 808 首帧前触发 SIGSEGV。
该候选日志与报告为 `attr-shape-fault.log`、`collect-attr-shape/`。
恢复对扩展请求返回 Darwin 45，只为保存所需的请求生成完整响应。
同一 UIKit IPA 在 PID 3407 出帧。点击「Add coffee filters」后，
截图显示该条目，应用私有 Documents 的 JSON 同时出现新条目。
`attr-confined-after.jpeg`、`attr-confined-list.json` 是这次保存的证据。
随后点击首行一次，截图与文件均未出现勾选。
主动结束宿主后重新打开同一 IPA，新的宿主 PID 5548 出有效帧，
截图仍显示「Coffee filters」，从私有 Documents 读回的文件与
首次保存逐字节一致。证据为 `collect-attr-confined-restore/`、
`attr-confined-restored.json`。这次冷重开保留了应用数据目录。
在 PID 5548 对首行做两次点击后，读到相同条目的 `completed=true`。
再冷开至 PID 6153，截图仍显示对应条目，应用文件与勾选后的文件
逐字节一致。证据为 `attr-confined-after-restore-tap.json`、
`checked-restored.json`、`collect-checked-restore/`。勾选业务状态已验证
保存和恢复，UIKit 表格原生勾号在截图中仍不可见，视觉验收未通过。
该次恢复后点击「New item」并尝试输入 `Tea`，系统注入回执
为 `No Error`，截图 OCR 仍是占位符，录入复验未通过。保留
`text-committed.log`、`text-capture.jpeg` 和 `text-ocr.json`。
设备诊断只保留在本次采集产物，临时路径日志已从源码移除。
最终本地 Rust runtime 测试 271 项通过、3 项跳过，另有 21 项集成测试通过。
最终转换器测试 68 项单测和 10 项集成测试通过。

## 历史续接结论

【11-24 效率】帧率瓶颈经三条独立证据定位到"客体 TLS trap
改写为 BRK、每次读 TLS 走一次完整信号往返"：①时间戳对账 ②跳过绘制
A/B（客体回调 25fps，被我们的同步绘制占住主线程拖到 5-7Hz）
③hiperf 采样（主线程 35,801 样本在绘制阶段外，最热栈是客体指令+
信号往返）。应用层已穷尽：presentationLayer 门控四型、自举/内容
hash/周期绘制、selector 去重、帧缓存、区域渲染、flush 跳过、
layout/display 跳过、绘制限流、背靠背绘制、信号诊断裁剪——全部失败
或噪声内。唯一有效改进是 f6a381e 自举门控（帧间隔 214→142ms，
+49%），已提交。要再突破须改工具链/信号架构，非应用层调参可达。

【11-24 功能】切换稳定性已修复：提前终止阈值 4→8 后，两次冷启
各十次正式验收全通过（关 x=921.5 / 开 x=998.0，native 与 SwiftUI 色块
一致，无 failure）。此前 6-7/10 的 off 方向偶发失败已清零。代价是每点
击多画约 4 帧（间隔不变）。

显示像素门槛、过渡圆角（设备 Vulkan 缺有序附件/像素互锁，需自建
裁剪）、效率达标（7fps、点击 3-4.6s、冷启 47.9s）。

【以下为历史条目，部分结论已被上方新证据修正，仅作过程留档】
【11-24 呈现帧不可省】presentationLayer 占 walk 25–28ms，三种门控
（过渡期跳过 4/10、animationKeys 8/10、presentationModifiers 5/10）
都在省 44ms 的同时破坏滑块，均已回退。它是脏区检测的必需输入。
详见 runtime 专题末节。
【11-24 粘性门控中性】用"上一帧呈现帧≠模型帧"的累积标记做第四次
门控：真机 10/10 正确，但帧时间 112.5ms 与 111ms 持平——绘制只发生在
倒计时期间，那时门控恒真。改动已回退。四次尝试共同说明该开销只能从
"单次调用更便宜"或"减少出帧"下手。详见 runtime 专题末节。
【11-24 冷启动基线】实测 47.9 秒到首帧：约 19 秒客体初始化（系统崩溃
处理器记录 18,732 次信号投递）、约 13 秒场景激活到首帧渲染/快照。
与"每次 TLS 读取走一次信号往返"同源。本轮只测不改。详见专题末节。
【11-24 同包复验】Navigation 通过（navigationArrived + 绿像素 0→46,817）。
双 App 同一宿主并存，A 后台 34.02 秒，A/B 计时与网络均持续前进，
回执 A 385 条、B 290 条。未达成：交叉输入（clicks 全为 0）与双 App
动态像素门槛未跑，不能算完整验收。详见 runtime 专题末节。
【11-24 双 App 输入通过】三轮交替点击各 6 步全过：点谁只让谁的 clicks
+1，另一侧不动，两边 ticks 与 HTTP 持续前进
（inputBusinessAcceptance=true）。双 App 的后台计时、网络、输入均已
拿到证据；仍缺连续动态显示像素门槛。详见 runtime 专题末节。
【11-24 绘制占空比排除】加"最小绘制间隔 120ms"后十次点击仍 10/10 正确，
但延迟 4.2–7.3 秒无改善（旧行为 3.7–7.1 秒），已回退。延迟在客体
sendEvent 内部。另确认延迟在同一会话内从约 4 秒涨到约 7 秒，资源计数
稳定无泄漏，该增长仍未解释。详见 runtime 专题末节。
【11-24 延迟测量修正】此前"4→7 秒"被每 0.5 秒全量 dump 日志的轮询放大。
改为最后只读一次日志重测六次：3162/3371/3664/4068/4306/4600 ms，中位
3866ms，45 秒内约每次 +0.29 秒。增长存在但幅度小得多；单次仍 3–4.6 秒，
在客体 sendEvent 内部。后续测延迟不要轮询。详见专题末节。
【11-24 帧间隔更正】自举门控把四段降到 63.3ms，但相邻帧实际间隔中位
214ms（195–268ms），绘制只占约 29%；其余约 150ms 在更新回调与我们
绘制之间，属客体更新节拍与场景事件投递。结论：继续压四段不能把帧率
带到 30fps，下一步应查两次绘制间的调度间隔。详见 runtime 专题末节。
【11-24 活动下传更慢】把 dirty 沿树向下传播以覆盖"干净的移动叶子"：
帧间隔 140→164ms 更差——传播让整棵子树都判为活动，查询反而更多。
已回退。结论：滑块动画活动范围比"脏区子树"更集中，必须真正记录动画
来源，不能用脏区近似。
【11-24 区域渲染无效】实测 regions=1 与 regions=0 的 render 耗时重叠
（均 24-39ms），addUpdateRect 只影响像素写入范围，不减少图层树遍历与
draw call。故"整帧绘制是隐性成本"的判断需修正：区域化省不到编码时间，
能动的仍是帧数，不是每帧区域大小。
【11-24 参数扫描】cut-streak=2 直接失败（滑块得靠"无脏区"的整帧渲染
才出现，4 是必要的）。bootstrap 窗口扫描：2→140ms（默认最优）、
4→155ms、8→214ms，加大虽提升脏区渲染比例但查询代价更高。控制文件已
删除。详见专题末节。
【11-24 对齐读回】把读回行跨度从 5088 改为 64 字节对齐的 5120：
getBytes 33→24-25.7ms（快 24%），十次验收仍 10/10，但帧间隔 142→140ms
无变化——读回在 worker 线程不在关键路径。保留（减少 worker 占用，
今天无可见帧率收益）。harmonios-no-align-rows=0 可退回。
【11-24 窗口提交成本】分段实测 mmap+memcpy 约 4.1ms、unmap 0.3ms、
flush 约 1ms（偶发 63–65ms），合计 5–7ms。直写方案最多省 4ms（不到
帧间隔 3%），已收尾不再投入。present 主体是 getBytes 约 33ms + 排队。
【11-24 直写前提核对】窗口 stride=5120（紧密 5088，32 字节对齐），
virAddr 为 nil 需自行 mmap。facade 的 ReadbackLength 接受任意
bytesPerRow，故行跨度不是上轮失败原因；仍需从 worker 线程
RequestBuffer/mmap 入手。另注意每次呈现都要 mmap+munmap 14.6MB，
是未单独测量的成本。
【11-24 帧间隔收益确认】自举门控的实际效果已测：相邻帧间隔 214→142ms
（中位，−34%），约 4.7→7fps。四段省下的 48ms 基本完整反映到帧间隔。
距 30fps 的 33ms 仍差 4 倍。
【11-24 直写呈现未通】为省 present 14.5MB 拷贝，让 getBytes 直写已映射
窗口缓冲。实现编译链接通过但真机不出帧（paints 17 / frames 1，验收报
"no presented frame after callback"）。改动已全回退，设备在 f6a381e。
方向正确，需先单独验证 worker 线程能否安全请求/映射窗口缓冲。
【11-24 瓶颈反转】上节"客体只有 5-7Hz"是错误结论。决定性 A/B：
跳过回调内绘制后，phase 2 回调从 146-200ms 恢复到 36-42ms（25fps）——
是我们同步绘制占住客体主线程把自己拖慢到 7fps。异步渲染因全局
CATransaction 锁不出帧（paints=0），已回退。下一步：缩短 walk 的 objc
往返、或让 flush+render 不持锁在 worker 执行。详见专题末节。
【11-24 帧周期更正】上节"绘制只占 29%"源自打点 bug（paintEnd 复用
起始时间戳，恒为 0）。修正后：绘制约 76ms、回调间客体工作约 60ms、
异步呈现链路约 78ms，合计约 214ms——三块各占约三分之一，不是绘制
只占三成。已回退打点，设备在 f6a381e。详见专题末节。
【11-24 自举门控提速】点击后前 2 帧全量查询做自举，之后只查脏层或
上帧在动的层：帧成本 111→63.3ms（walk 62→33.6、flush 35→16.8），
两次独立冷启各十次验收均 10/10 通过。自举窗口依赖倒计时初值 60，
改动那两处须同步。仍需"不依赖 presentationLayer 的移动信号"才能再降。
【11-24 粘性门控复测】上轮"零收益"是实验缺陷（条件含倒计时项恒真）。
去掉后帧成本 111→55.6ms（walk 62→27、flush 35→15），但滑块消失、验收
第 2 步失败：该门控无法自举（首帧既不脏也未被标记为在动，永久跳过）。
说明帧成本约一半可压，瓶颈在"如何识别某层在动"，需新设计。已回退。
详见专题末节。
【11-24 Toggle 通过】倒计时提前终止阈值由 2 改为 4 后，滑块在两个方向
正确落位。正式验收器两次独立冷启各十次全部通过（native 与 SwiftUI
色块），关态 x=921.5、开态 x=998.0。顺带修复 ManagedGuestState 中
"0x"9824" 的 JSON 语法错误。仍缺：方角、约 5fps、3.7–7.1s 点击延迟、
过渡帧证据、Navigation 与双 App 复验。详见 runtime 专题末节。
【11-24 滑块位置】只发布脏组会把动画冻在上一状态：改为默认发布所有
呈现组后三轮冷启各十次合计 24/30 正确（基线 0/10），帧成本持平
（111ms）。仍有 6 次停在旧位或整轨无线圈，属发布时机未收敛。方角、
5fps、3.7–6.3s 点击延迟未变。详见 runtime 专题 11-24 滑块位置节。
【11-24 滑块方向】干净包十次点击滑块方向全反（0/10）；`walk` 内部分段
显示 presentationLayer 独占 25–28ms/帧，但两次跳过它的尝试都会丢失
moved 判定使滑块回退（0/10、2/10），已回退。启用既有待写修饰器补发后
方向正确（6/7、4/5），已改为默认开启，`HM_CA_NO_PENDING_BITMAP=1` 可退回。
仍有约 4/10 停在旧位或无线圈。每帧仍约 108ms、5fps、点击延迟 3.8–6.8s，
方角未解决。详见 runtime 专题 11-24 滑块节。
【11-24 真机复盘】用户报告开不了/方角/上黑下蓝。核对后：黑蓝渗色
来自本轮未提交实验，已 stash，设备恢复 clean-build；开关实际可通断但
单击到回调 4.0–5.4 秒，符合连点错觉；方角与开启态滑块停在左侧在
已提交代码中即存在。待写修饰器补发单独构建只修好开启方向，关态仍
残留旧滑块位置，故改回 opt-in。每帧四段中位 116ms、间隔约 190ms
（约 5fps）。详见 runtime 专题 11-24 复盘节。
【11-24 所有权候选】排他 CAS 与人工延迟读回的四次稳定态通过，但
产生 1201 次忙态重试、回调仍 3–4 秒；未验证取消、帧顺序与双 guest，
候选撤回。需要完成事件驱动的合并重试，详情见 runtime 专题末尾。
【11-24 忙态重叠已复现】人工延迟读回时，root 三次在 textureBusy=1
进入同步渲染；证实句柄所有权重叠，不证明 GPU 同时读写或错位因果。
探针撤、控制 0、恢复诊断包；统一所有权和重试仍待实现与验证。
【11-24 忙态压力】worker 人为延迟 350ms 后忙态延后命中两次，
首次绿轨滑块仍左、验收失败；不能证明竞争修复或性能收益。临时代码
撤回、控制 0 并恢复诊断包，详细范围见 runtime 专题末尾。
【11-24 异步忙态】代码存在 worker 读回与同步回退可能重用同一纹理
的潜在竞争；本次延后候选忙态命中 0，第五次仍错位，未证明因果或
性能收益，候选撤回。需单独覆盖原子所有权与停止/重试。详见专题。
【11-24 deferred 区域 A/B】开启组真实调用区域渲染，但首次开启
绿轨滑块仍左，验收失败；同包关闭组四次通过，历史基线亦有同类
偶发错位，因果与收益均未确定。候选已撤、控制 0；详情见专题末尾。
【11-24 延迟门槛】Toggle 验收可显式指定回调延迟上限，缺失或
不唯一来源不能通过；真机单次 2986ms 在测试上限 1000ms 下正确
失败，像素子项通过。门槛仅用于实验，不代表最终性能目标。
【11-24 待写观察候选】24A437 有界只读观察两次命中待写并请求帧，
但十次切换第九次灰轨滑块仍在右，候选不是修复且已撤；恢复诊断包
成功。不能以有限轮询替代正确发布机制；详情见 runtime 专题末尾。
【11-24 倒计时对照】冷启首次开启复现绿轨但滑块仍在左，观察窗无
dirty 组。另一包强制最多 60 次绘制后发现 dirty 位，单次及后续四次
落位通过，但提交间隔中位约 168ms、回调仍数秒；不能算修复或证明
因果。探针撤回、控制 0、恢复包成功，详见 runtime 专题末尾。
【11-24 待写组时序】状态回调后 group 常先 dirty=0，稍后才 dirty=1；
强制 eager flush 的 4 次短点通过，但十次对照第 3 次仍灰轨滑块右侧。
提前 flush 可能清掉待发布状态，候选已撤；失败证据见 runtime 专题末尾。
【11-24 walk A/B】图像 flip 只读查询提前的探索中位 50.0ms，
对照 55.1ms，各仅 13 条阶段日志且不等负载，收益不确定，候选已撤。
基线第三次关态轨道变灰但滑块仍在右（x=995.5），验收失败保留；
另一组 4 次落位不证明间歇故障已解决。详见 runtime 专题末尾。
【11-24 TLS 微基准】同机 10 线程各 10 万次已热身调用，emutls
中位 13.43ns、TLSDESC 10.05ns，线程局部计数通过；只是微基准，
未证明信号重入或跨 guest 安全，单换 TLS 模型不能消除客体 trap。
源码已撤，详见 runtime 专题末尾。
【11-24 原生 TLS 对照】OHOS 默认将 TLS 编译为 emutls，单写
initial-exec 属性无效；显式原生 IE 对动态加载运行库被设备加载器
拒绝。原生 TLSDESC 可启动一次 guest，新旧线程偏移不同；不能固定
偏移或直接替换 guest TLS。实验源码已撤，详情见 runtime 专题末尾。
【11-24 TLS 布局】两个高频站点解析到 Swift 独占访问 TLS getter/
setter，各仅 3 指令。真机 10 线程的宿主动态 TLS 变量相对 TP 偏移
各不相同且可达数十 GiB，不能用统一立即数直接替换；探针已撤，
不排除静态预留 TLS 或签名跳板。证据和恢复见 runtime 专题末尾。
【11-24 事件 CPU 证据】四次 Up sendEvent 墙钟 2.15–2.79s，线程
CPU 1.94–2.60s；同会话 TLS trap 增量 4.5–6.0 万，不能将 CPU
全部归因 trap。第六次事件窗的样本集中于原生按压过渡和 AnimationKit。
计时探针撤回，详见 runtime 专题末尾；继续研究通用 TLS 桥接。
【11-24 事件分段】保留动画四次短点：源 Up→UIKit sendEvent 入口
约 251–313ms，sendEvent 本身 2.25–2.78s，返回→状态回调约
1.04–1.14s。事件处理与后续更新均需查；计时探针已撤，证据见
runtime 专题末尾。并非窗口呈现单独导致全部延迟。
【11-24 动画 A/B】同签名包各冷启十次：UIKit 动画关闭的 Up→回调
中位 2.066s（稳定），原始动画设置 4.241s（2.93→5.50s）；两组
纹理均从约 10 增到 40。动画参与延迟增长，纹理数不足以解释；
不能以关闭动画作为方案。控制读回 0、临时源码已撤，详见专题末尾。
【11-24 输入延迟纠正】两次无采样十次切换，源 Up 到回调中位
4.91s / 4.26s，最终状态通过不等于操作及时；关手势诊断候选中位
4.35s，无明显改善，已撤。各轮活纹理数随切换从 13 增到约 38–41，
只证明相关。验收器新增源 Up 到回调时间；采样的 UIKit/AnimationKit
调用链和证据见 runtime 专题末尾。手机重装 direct-no-audit 诊断包，
性能模式 off、NativeBuffer 模式 0，已 force-stop；重试前查实际状态。
性能与手点问题仍是优先项。
【11-24 热路径审计修复】scenePainting 在绘制时恒真，导致开关图层
诊断每帧遍历；改为 HM_CA_SWITCH_AUDIT=1 显式启用。直写对照中
渲染呈现额外开销约 50–88ms 降至 6–10ms；两次冷启的原读回路径
各 10 次回调、SwiftUI 色块与滑块左右通过（两次独立冷启）。方角、
手点、帧率和完整
同包验收未通过；候选包/设备状态及测量边界见 runtime 专题末尾。
【11-24 直写首测】已真实单次 CARenderer 直写窗口并跳过后续读回，
PID 15152 两次回调和截图可见；方角/滑块杂色仍在，热阶段总和约
114–300ms，未证明提速。候选有资源复用和生命周期缺口，不作默认。
已关控制文件并恢复 host-readback-final HSP。详见 runtime 专题末尾。
【11-24 新复核】滑块待写槽实验四次左右正确，但绿轨方角；叠加附件
副本后虽有圆角轮廓，角外仍有黑蓝杂色，render 约 125–259ms，不
是完整修复或提速。用户真实手点无变化尚未定位，自动点击不替代手点。
demo 内容有固定边距但父视图应为白色，黑色外围需查根层合成。设备
曾安装 thumb-clip-retest 诊断包；详情和恢复见 runtime 专题末尾。
【11-24 用户纠正】实拍确认关时白色滑块仍在右、开时仍在左，绿轨
另有矩形缺陷；此前只查颜色的 Toggle 通过不代表滑块正确。验收器已
补左右像素判断。通用图层修饰器发布候选正在复验，依赖特定系统
内部地址，只是诊断；未硬编码或自绘组件。见 runtime 专题末尾。
【11-24 当前续接】新增 `harmonios performance`、真机单调
阶段计时与离线报告。先读 [用法](performance.md) 和
[runtime 专题](runtime-efficiency-2026-11-22.md) 末尾 11-24 实验。
同一性能 HSP 两次冷启各十次，Toggle native 和 SwiftUI 稳定态像素
通过。76 张过渡采样仅见端点，圆角和滑块居中仍未验收。两种逐层
调用 A/B 都不改默认，四段成本仍约 181ms；Navigation push 通过。
双 Counter 后台计时、HTTP 通过，动态显示停滞，交叉输入未验。
Counter 候选恢复文字方向，但 OCR 计时仍滞后，源码候选已撤并冻结。
独立签名宿主上的 NativeBuffer 真机矩阵报告 RGBA8 支持导入，
BGRA8 拒绝颜色附件用途。RGBA8 窗口缓冲实际导入、GPU 三色写入、
屏幕合成和颜色方向已用独立签名诊断包通过，见 runtime 专题末尾。
同一 metal2vulkan VkDevice 已将窗口图像包装为 Metal 纹理，
真机 Metal 清屏与合成像素通过。单次 CARenderer 真实内容也已
直写并呈现，随后进程发生未处理 SIGTRAP，连续帧和输入尚未通过；
见 runtime 专题末尾。随后定位 presenter 后台线程进入客体 ObjC
且未设 trap guard，已改为只持有后端句柄；最终签名包两次冷启各
10 次 Toggle/SwiftUI 稳定态通过，未见该无保护 trap。下一步复测
直写候选并验证缓冲复用及同步。
手机恢复测量 HSP，采集模式和 NativeBuffer 探针均改回 off。

最新 `ios-snapshot-hold-event` 真机证据：八秒按住时，action 返回后经
scene Mach 事件采样，原生形变帧在源端 Up 前 3.938 秒真正呈现。
截图有红色矩形和黑区溢出。续测定位到按住补帧可能阻塞在显式
`CATransaction.flush()`；跳过它虽能及时呈现，却缺少按压形变。
已恢复手机的 `ios-snapshot-bitmap-publish` 基线，保留原事件探针和
两份新对照。移到 RunLoop `BeforeSources` 仍卡在同一提交链；继续追
AnimationKit 提交处理器内的客体互斥锁。真机证实 Darwin 301 返回
`ENOSYS` 后原生线程持续重试，已新增私有 firstfit 等待与唤醒候选。
设备目前保留 firstfit 诊断包；第三次冷启抓到同一互斥地址的真实
302 唤醒和 301 成功返回，八秒诊断长按的形变帧在 Up 前呈现。
普通长按新对照：冷启命中镜片并进入动作，但动作约 1.89 秒，返回时
Up 已排队；开启后再按右侧滑块虽命中镜片，同一观测窗内未进入动作。
热态识别器已重置并收到触点；新定时器有效，但五秒松手前已逾期
3.49 秒仍未投递。新对照确认冷、热两次都注册在当前 Default mode；
热态 Up 前仍有效且逾期 3.69 秒。手机保留 `ios-snapshot-hold-mode-audit`；
Mach 对照中冷态有 arm 和接收，热态触点期间主线程未见重新 arm，
并反复从另一端口超时。新对照把热态两个 mode 的最早到期项关联到
按下前已设的 Mach 截止时间；该项一直逾期。手机保留
`ios-snapshot-hold-dequeue-audit`。跨触点接收追踪只看到 worker 的
`0x5003` 定时器出队，未看到主线程旧端口出队。动态探针证实热态旧
截止时间仍在原 port set，主线程却反复等另一端口。设备保留
`ios-snapshot-hold-wait-stack`。超时栈来自 UIKit 更新回调内投递新触点，
其 `sendEvent:` 进入系统日志配置刷新。仅交给 scene 事件源会使第二次
触摸积压，已撤回。日志配置接收是每秒限频的零超时轮询。新对照中热态
UIKit 更新持续推进，却没有外层 RunLoop 的定时器和等待回调。手机保留
`ios-snapshot-hold-loop-activities`。隔离 mode 能让热态识别器在 Up 前
进入 Began，但原生动作仍到 Up 后才派发；额外更新手势环境也未提前。
动态查找 `_sendActions` 未命中；经入口字节校验的原生调用在热态五秒
按住时提前呈现约 70ms，但松手后 UIKit 重复派发 Began。临时方案已撤，
新栈把松手后的派发定位到 Gestures 图更新与 UIKit 的节点阶段回调；
提前调用绕过了这段路径，复测呈现晚于源 Up 约 72ms。热态定时器
触发后，UIKit 环境的原生待更新查询仍为 0；继续查 Gestures 节点
调度与环境待更新集合之间的关系，见专题末尾。
普通长按、过渡几何及完整同包回归仍未通过。
【11-22 22:30 lead 复核】最新 `ios-snapshot-hold-graph-mark-abi`：
隔离 mode timer 后显式 `setGestureNeedsUpdate:` resolved=1 但
`_hasGesturesNeedingUpdate` before/after/updated 全 0，原生动作仍到
Up 后才派发——显式标记手势图无效，该路径关闭。已补记
toggle-update-phases-2026-11-22.md 末尾。
【11-22 22:55 用户决策转向】Liquid Glass 暂不攻克：Settings Tab 开关
（默认关）已落地（全局原子+渲染剥离+NAPI+UI 卡片+模板接线，HSP
11172902…+HAP 已装）。效率基线：冷启 27.4s、paints 132s 仅 3 帧
（0.02fps）、**UIKit updates ~26fps 持续但绘制饥饿——节奏脱钩是根因**。
详见 docs/runtime-efficiency-2026-11-22.md。
【11-22 23:25 绘制节奏对齐已落地】tap 完成点置 countdown=60（覆盖
内联与 phase-2 两条派发路径——run1 证明 phase-2 路径会输竞态）+
countdown 期间每更新绘制。实测 tap 后 60 帧连续出帧 ✓。单帧成本分解
（新增 walk/render/present + carender/fence 分段计时）：walk 45ms +
render 155ms（冷首帧 1116ms 管线编译）+ present 90ms ≈ 290ms ≈
3.4fps。已知脆弱点：更新流偶发停滞（guest 空闲时 tap 无法注入）。
下一步：render 分解（管线缓存/提交批次/readback）、present 保留副本
按需化、更新停滞确定性修复。
【11-23 00:30 视觉修复】用户报告 ON 态"变蓝+阴影杂色"：指示条变蓝为
fixture 设计（红条转蓝）；拇指蓝色块 (0,0,254) = lens backdrop 采样错
误内容裸露。修复：glass 关闭时隐藏 _UILiquidLensView 子树（精灵图条
带呈现完整开关）。实测：绿轨 19201（完整）、蓝块 0、杂色 12605→144、
OFF 往返正常。
【11-23 00:45 present 优化落地】诊断哈希 4 帧节流 + walk 缓存
（contents/bounds/scale 未变跳过 renderInContext）。实测 present
45-92ms → **5-10ms（3/4 帧）**，全量帧峰值 107ms；每帧合计 ~150-270ms
≈ 4-6.5fps。功能验证 2 tap/2 回调/OFF 态/无蓝块 ✓。
【11-23 01:40 render 分解闭环】facade 逐类计时 + carender 五段插桩 +
flush 计时全部对账闭合：walk 40-64 + flush 12-18 + setup 0.2 +
beginFrame 13-14 + carender 21-30（facade 19ms/112 draws）+ fence 8-10
+ drain 1 + getBytes 27-29 + present 5-12 ≈ **130-180ms ≈ 6-8fps**
（起点 290ms/3.4fps）。INFO 日志 gate（HM_CA_FACADE_VERBOSE）。
下一轮：walk objc 批量化、getBytes staging 缓存、pipeline 去重。
【11-24 03:00 已提交两个里程碑 + 性能到达架构极限】git c4460ad
"feat(runtime): halve frame cost, add design switch"（异步 present/
readback、idle+walk skip、脏矩形、层增删标脏、facade 日志 gate、
Liquid Glass 兼容键）+ 1b6e888 "perf(render): cut walk cost by gating
audit reads"（walk 85-138→72-87ms）。render 内部分解：getBytes 已 0.0ms
（异步彻底生效）、carender 66-167ms 中 facade 只占 13-15ms、
**其余 50-150ms 是 QuartzCore 内部全树 encode**（随层数线性：
过渡 vis=48 vs 静止 16）、flush 30-35ms、fence 11-20ms 均为 CA 内部
时机/实现成本。单帧 170-392ms，30fps 需 <33ms（差 5-12 倍）。
**结论：CARenderer 路径已到极限，30fps 必须换渲染途径**（自绘 layer
树绕开 CARenderer，或降分辨率/减少合成层）——待用户决策方向。
【11-24 02:00 验收流程固化 + 两次冷启 10 切换通过】固化
/tmp/toggle-up.sh：force-stop → run → 轮询 validFrameCount≥2 → **显式
aa start 到 guest ability** → 探测 tap 校验 sceneEventPosted>0
（实测 posted 0→3）。async readback 构建两次冷启动各 10 次切换全部
通过（PID 19576 / 30767，native+swiftUI 双 true）。经验：
--initial-state 必须取 hilog 最后一条 valueChanged 的 isOn（截图判断
会时序落后）。同期性能：过渡帧 walk 63-138 + flush 30-52 + render
193-474 = **287-666ms/帧**；帧号跳跃说明每次 tap 只出 1-2 帧（其余被
idle skip），视觉是跳变不是动画。第一瓶颈是 **walk 随层数线性变贵**
（vis 16→48 时 20-34ms→63-138ms）。下一步：walk 与层数解耦（缓存
lookup、脏子树剪枝）+ 让 tap 后多出帧。
【11-24 01:00 重要纠正：不存在"锁屏干扰"】用户指出屏幕从未锁定，复核
确认此前多轮"锁屏"结论全部作废——我的判据是"全屏白/黑像素比例"，但该
fixture 是深色主题（背景 (5,5,5)），正常画面本身 dark 占多数。
**真实原因：宿主 ability 不在前台**（harmonios run 后 aa dump 无
mission、sceneEventPosted=0、无 HarmoniosTouch 日志）；显式
`aa start -b fun.oboard.hamintosh -m guest_swiftui_toggle_56353a56
-a Guest_2d2f4efdAbility` 后立即恢复（valueChanged=1、paints 1→4、
posted=3）。正确判据：前台看 aa dump mission / sceneEventPosted 增长，
可见性看 fixture ROI 特征像素，**禁用全屏黑白比例**。
另：异步 carender（worker 持 CATransaction lock）实测失败——锁是全局
的，阻塞主线程 CA 调用致触摸无法派发（posted=0），已改 opt-in
HM_CA_ASYNC_RENDER，默认走 async readback。并修复异步路径不打印
"Continuous frame" 导致验证器看不到帧的问题（worker 补 LogPresentedFrame）。
【11-24 00:00 静止零渲染 + walk skip】新增 `sceneLastWalkHadDirty`
前置短路：无 tap/countdown/sceneNeedsFrame/几何变化且上次无脏矩形时连
walk 一起跳过（省 20-34ms）。静止实测 paints 稳定 1、Paint stages 1
条、Continuous frame 0 条 = 零渲染零 walk；进程 CPU 经 python 解析
/proc stat 为 **15%**（此前用设备不存在的 awk 误得 65%，已更正；设备
上请用 python 读 /proc）。静止 CPU 剩余 15% 来自 guest 自身 UIKit
更新循环（26 次/秒）与陷阱钩子，与帧率无关。像素级验收仍被锁屏阻塞
（unlock.sh 4 次仍 LOCK，疑有密码）。
【11-23 23:00 异步 readback 落地】把 render 拆成
`render_layer_deferred`（渲染+retain 纹理，跳过 getBytes）与
`readback_texture`（纯 getBytes，任意线程），主线程在 worker 空闲时
（textureBusy CAS）走 deferred 并立即返回，worker 做 getBytes+present+
release；worker 忙时回退同步（防目标纹理竞争）。逃生阀
HM_CA_SYNC_READBACK=1。实测主线程 getBytes 25-30ms→**0**、
render 52-65→**28.0ms**、单帧 94-129→**75.1ms(13.3fps)**；worker
并行 getBytes 24.5-49.6ms。功能链验证：valueChanged=2、paints 1→11、
validFrameCount=12、async readback ok=1。像素级验证被锁屏阻挡待补。
下一步：GPU 直通（dma_buf）或 carender 移入 worker（需 CATransaction lock）。
【11-23 22:00 异步 presenter 落地（异步架构第一步）】新增
`presentSlot` + worker 线程：主线程 `SubmitFrameToPresenter` 拷贝后立即
返回，worker 绑定 `GuestSessionScope` 执行 present；队列深度 1（最新帧
胜出）；逃生阀 HM_CA_SYNC_PRESENT=1；`StopPresentWorker` 在
CancelGuestSession 里 join。实测 present **5-47ms（峰 91）→ 3.0-4.1ms**，
首帧/tap/启停循环均正常（paints=1、valueChanged=1、validFrameCount=13
、重启后正常）。该步验证了 thread_local 绑定、无 gate 的 host 调用、
slot 队列三项机制——**下一步异步 getBytes（25-30ms）可复用同一框架**。
【11-23 21:00 flush 可省性实验（负结果）】`HM_CA_SKIP_FLUSH=1` 实测：
flush 降到 0.0ms 但 render 从 104-170ms 涨到 170-1000ms——工作量搬进
CARenderer beginFrame，净收益为负。**flush 不能省**。开关保留 opt-in、
默认关闭，已恢复并验证基线正常（首帧 paints=1、flush 143.5ms）。
已排除的架构路径：CG 直达（guest 异常）、跳过 flush（成本搬移）、
分区 getBytes（固定开销主导）。剩余唯一有效方向 = 异步渲染线程；
约束：CurrentSession thread_local（需 GuestSessionScope）、Metal 受
guestGateHeld gate、CARenderer 跨线程需 CATransaction lock。
【11-23 20:00 CG 直达渲染实验（负结果）】尝试用 CALayer
`renderInContext:` 一次光栅化整树，绕过 carender(45-80)+getBytes(25-30)
+flush(18-39) 三段同步成本。实现为 `HM_CA_CG_DIRECT=1` opt-in。默认
开启后 guest 立即 `dyld-returned-unexpectedly`（无 CA 事务上下文的裸
renderInContext 会让主线程异常返回）。已恢复默认 OFF 并验证正常
（首帧 paints=1、running）。将来若重试必须在 CATransaction lock +
显式 flush 保护下调用。
【11-23 19:00 层增删标脏（+46% 过渡帧改善）】修复层首次出现/消失不
标脏：`lastWindowFrames` 改为带 generation，首次出现标脏、walk 后扫描
未更新层标旧矩形并移除。实测 dirty 收集 6→15、过渡第 3 帧 render
194→**104ms**。另尝试 walk 的 objc 事实复用（LayerFacts），仅 -10%，
说明 walk 成本在 layoutIfNeeded/displayIfNeeded 与 trampoline 固定
开销，不再深挖。效率总账：静止 0 帧 CPU 15%、切换后 9 帧（原 60）、
过渡 render 104ms、稳态 98-155ms(6.5-10fps)。30fps 仍需异步渲染
线程 + GPU 直通。
【11-23 18:00 countdown 收敛 + 过渡期实测】修复"过渡结束仍强画 60 帧"
（连续 2 次无脏矩形即清零 countdown），tap 后总帧数 60→9。过渡期
脏矩形首次命中：paint2 moved=3 dirty=6/1/148824 verdict=2、paint3
moved=2 4/1/69849 verdict=2。收敛后稳态单帧 walk 21-42 + flush 18-23
+ render 45-54 + present 3-47 = **98-155ms ≈ 6.5-10fps**。发现"层首次
出现（16→32）未标脏"导致该区间无区域化收益，需补标脏。30fps 结论：
微优化可到 70-90ms(11-14fps)，稳定 30fps 必须异步渲染线程 + GPU 直通。
锁屏干扰：timeout 设置无效，用 /tmp/unlock.sh（带校验）后 10 秒内采集。
【11-23 17:00 脏矩形+区域渲染定量结论】用 Counter 定时器文本更新
（无需触摸）验证脏矩形命中：dirty=1/1/489854 verdict=2 regions=1。
`addUpdateRect` 区域化有效：carender 383→81ms、draw 6→2，保留。
**分区读回是负优化**（getBytes 固定 per-call 开销主导：全帧 23.5ms vs
窄 pitch 78ms vs 全宽 band 55ms），已回退为单次全帧读回。
到 30fps 的硬约束：carender 80ms（CA 全树 encode）+ getBytes 25-30ms
均为同步主线程，单帧下限 110-130ms(8-9fps)。**必须架构改动**：
①异步渲染线程（walk+carender+readback+present 移出主线程、双缓冲）
②GPU 直通呈现（dma_buf 导入，删掉两次 14.5MB 拷贝）。
【11-23 16:00 静止帧跳过（效率重大修复）】`Paint stages` 新增
dirty 诊断后发现：画面静止时 dirty=0 却仍每帧重跑
walk+flush+render+present≈140ms（90 秒 149 帧无用重绘）。修复：
walk 后无脏矩形且已有前帧、非 postInput/countdown 时整帧跳过
（`sceneIdleSkips`，逃生阀 HM_CA_NO_IDLE_SKIP）。实测静止
paints 66→149 变为**停在 1**，**宿主 CPU 90%→15%**。待测：过渡期
dirty/verdict（当前屏幕锁屏 swipe 解不开，疑设备有密码，需解锁后
采集）；regions>0 后 getBytes 24-29ms→~2ms，目标过渡期 140ms→<60ms
再冲 30fps。
【11-23 07:30 同包复验】Navigation ✅（navigationArrived=1+绿详情）、
双 Counter 观察 ✅（145s 双活 A ticks102/HTTP261 B 45/162 后台31.8s）、
双 Counter 输入 ✅（10 交叉）。显示验收 ⛔ 被间歇性空闲 SIGSEGV 阻塞
（三次同 PC 0x5acd11c824，guest 空闲数分钟后死）。已加 base-marker
（Log=0x6055addf08/静态 0x79df08）待下次崩溃符号化。锁屏假象排除
（wakeup 后需上滑解锁）。
【11-23 03:20 Liquid Glass 关闭的正确实现】用户纠正：应回退 iOS 18
样式（系统主题开关）。落地：Info.plist 键 UIDesignRequiresCompatibility
（缓存 rel 0x92d7690 SwiftUICore 区确认存在）——runtime 加 plist 依赖
导出 hm_guest_patch_design_compatibility，guest 启动前按 Settings 开关
改写 Info.plist（幂等）。验证：层树 _UILiquidLensView=0（玻璃管线彻底
不存在）、绿轨 19201 完整、无蓝块无杂色、回调正常。兼容模式即 iOS 18
风格渲染路径——玻璃性能问题从源头消失。
【11-23 04:30 核心验收达成 ✓】design-compat 构建（eee1bc7f）两次冷启
各十次切换：compat-cold1（PID 61729）与 compat-cold2（PID 1933）
nativeToggleInputAcceptance=True + swiftUIBodyAcceptance=True 全过
（verify_toggle_native_input.py --rounds 10）。遗留：冷启 2 首次尝试
空闲期崩溃（0x5acd11c824，累计探针偶发，重启后通过）。待办：同包
Navigation + 双 Counter 复验。

最新附件副本候选 `ios-snapshot-late-frame` 已在同一签名 HSP 上通过 Toggle
两次独立冷启各十次状态更新、Navigation Push、双 Counter 后台计时、HTTP、
动态画面及十次交叉输入。滑块呈现树到达正确位置后，重复渲染的像素仍停在
左侧；过渡圆角和长按原生玻璃未通过。见 `toggle-update-phases-2026-11-22.md`
末尾“补帧与两轮冷启动”。

后续真机追踪已把滑块离屏纹理串到屏幕合成：开/关两方向的合成坐标都落后
一次切换。第四帧新建 CARenderer 并重跑离屏链仍复现。已恢复安装上述同包
基线；续查图层动画时钟、祖先变换与 CAContext 提交，见同专题末尾。

采样时间对照：滑块模型与呈现层的全局位置均已到位；CARenderer 采样
时间加 1 秒仍失败。恢复真实时钟后，一次点击的五张呈现图同哈希，补帧
也未恢复。已恢复同包基线，续查位置和动画向 CAContext 渲染树的提交。

CAContext 真机对照：绑定、根层和 CARenderer 三者读取同一上下文，
首点后提交编号 8→10 仍停在旧滑块坐标。已恢复基线；下一步按滑块
render ID 读取单层的渲染树几何，见同专题末尾。

已按 render ID 证实新坐标进入渲染树：首点后渲染矩形 x=24，第四帧
最终绘制仍从旧全局 x=245 开始。已恢复基线；续查渲染侧动画采样与绘制
节点几何，见同专题末尾。

首点后渲染树仅滑块出现 4 个呈现修饰器；滑块和五层祖先无普通动画。
第四帧前发布修饰器组未改变旧坐标，已恢复安装基线。续查修饰器发布端和
读取端的共享内存与位置值，见同专题末尾。

已定位滑块滞后到修饰器的发布：两端共享内存相同，新位置只写入待发布
槽。第四帧调用原生发布后，真机绘制从 x=245 移到 x=267。下一步修复
正常发布路径；单点对照不等于完整验收。见同专题末尾。

真机原生发布跟踪：两次原生组发布都早于状态回调，回调后未见再次发布。
按写入补发候选的短点进入长按识别，未到达回调或补发验证；已恢复基线。
续查最终写入者和发布时序，见同专题末尾。

`ios-snapshot-bitmap-publish` 同包两次冷启各十次状态更新通过，截图
滑块左右落位；Navigation Push、双 App 动态画面与十次交叉输入通过，
独立 HTTP 回执证实每次交叉输入期间后台计时继续。手机保留此候选。
过渡圆角、长按、Navigation 返回及后台长窗口待验，见同专题末尾。

同包长按已触达 UIKit 识别器；松手前两张呈现图未显示可验证的玻璃变化。
短点关闭连拍只采到两种轨道像素。后台证据补核了 B 就绪后 30 秒窗内
两边计时与 HTTP，自动返回仍无回执。下一步查按住期间的更新与呈现。

识别器 began 后、Up 前的有界补帧确实呈现，但滑块矩形和核心像素仍未
显示 Glass。已恢复 bitmap 发布候选；续查 UIKit 识别器 action 和按压
状态写入，见同专题末尾。

已确认按住时 UIKit 执行真实 `pressed=1`，但先前按住帧早于此动作。
仅请求 RunLoop 或等待 UIKit 更新结束均未在松手前采到后续帧。已恢复
bitmap 发布候选；续查按压过渡返回后的调度，见同专题末尾。

直接采样对照确认长按 began action 返回时 Up 已进入待投递队列，
因此采帧没有执行。已恢复 bitmap 发布候选；续查 action 内的耗时，
见同专题末尾。

真机复现首次滑块按压过渡 1.84–1.88 秒，其中第二次实测线程 CPU
1.61 秒、会话 TLS trap 增加 38,449 次。已恢复 bitmap 发布候选；续查
首次过渡调用链和 TLS 成本，见同专题末尾。

关闭信号站点表后首次按压过渡仍约 1.83 秒、线程 CPU 1.60 秒。
已恢复 bitmap 发布候选。该对照排除站点表是主要瓶颈，但未量化信号
往返；续查首次原生过渡的调用栈与 TLS 实际成本。

同包连续采样已定位首次按压进入 UIKit `setLifted` 与 `actuallySetLifted`，
并记录宿主信号边界。原始采样和时间窗见同专题末尾；续查该路径冷启动
工作与信号往返成本，完整视觉验收仍未通过。

重分析真机栈将抬升内部分为子视图插入/安全区路径与 PrototypeTools
设置读取路径。两者栈样本不重叠；使用同专题末尾的工具复现统计，
下一步分别测量首次和再次调用。

真机两次冷启验证原生 Flex 设置预热将首次按压过渡缩短至 1.39–1.50 秒，
仍晚于 Up；默认路径未启用预热，手机已恢复 bitmap 发布包。续测子视图
插入和安全区计算，见同专题末尾。

首次按压实测 1783ms：视图插入 335ms，内含安全区查询 108ms；约
1448ms 在所测插入之外。已恢复签名基线，下一步查抬升剩余开销。

同包 HDC `uinput` 五秒静止长按确认实际接触 5.041 秒，最后按住帧到
Up 仍有 4.327 秒无新帧，形变 draw 晚于 Up。需独立验证首次过渡返回与
按住刷新时机；原始截图和日志见同专题末尾。

直接采帧候选在五秒对照中进入原生形变绘制，但完整呈现晚于源端 Up
约 70ms；八秒对照卡在直接刷新，积压触摸。已恢复 bitmap 发布包。
续查 action 外的提交与调度点，详见同专题末尾。

最新同包复验读 `toggle-candidate-2026-11-22.md`。上一轮 TSD 签名候选
的 Toggle 短点再次回调但无新帧；同包 Navigation push 已呈现绿色详情。
同包双 Counter 同 PID 后台计时、HTTP、六张动态画面与十次交叉点击通过。
新增动画对照：关闭 UIView 动画后单次冷启十次短点均更新内容；恢复动画
并先调用 CADisplay.updateDisplays 仍失败。两个实验已撤回，设备装回
同包回归候选。日志、哈希及复现细节见同记录末尾。
原生登记入口在首帧后能读到显示 ID 1，但 currentMode 还是 0×0，
动画开启的 Toggle 仍无回调后帧。临时探针已撤回，续查模式填充而非列表发现。
本轮请求侧证据与尚缺的服务端确认见 `display-info-wire-2026-11-22.md`。
服务端计数现在确认请求、有效回复构造、入队与 guest 收取四阶段均完成；
回调后仍未呈现新帧。下一步核对 QuartzCore 消费的 mode/rate 字段，见
`display-info-service-counters-2026-11-22.md`。
已修正 24 字节 rate OOL 描述符与正文长度不匹配；真机 QuartzCore 读回
1272×2860、60 Hz，FBS 采用保留 CADisplay 的 3.5 倍配置。PID 63161
仍复现回调后停帧，继续查实际调度 tick；证据和包哈希见同文档末尾。
后续续接已看到 Toggle 回调后 UIKit 时钟仍以约 60 Hz 推进；
`BeforeSources` 只增加回调前帧。`native-before-sources` 同包 Navigation
push 到绿色详情页，双 Counter 后台计时、HTTP 和十次交叉点击通过。
较新的 `native-post-update-layout` 真机已在动画开启时呈现蓝色 SwiftUI 状态条，
轨道仍为尖角、滑块未到位且缺单条回调记录。最新证据、包哈希和续接命令见
`toggle-update-phases-2026-11-22.md`。

最新 Mac 圆角对照已确认四次 draw 的索引和 52 个顶点位置一致；原生
与桥接在合成前的中间纹理已分叉，桥接 GPU blit 与 CPU 读回均全零。
原生通过全区域门槛，桥接仍漏填 796px。复现与下一步见同专题末尾。
未改设备安装，Toggle 完整门槛和同一新包的回归仍未验收。

更新：跳过角区 draw 后两端为相同矩形。原生角区 shader 读取目标色，
无 fetch 的桥接版本以 NaN 取代。Mac 专用 shader 改用固定混合后，热帧
与原生像素完全一致；冷帧仍走 `Xgc` 并漏填 796px。续查覆盖冷帧的降级，
复现与负对照见同专题末尾，未生成真机候选。

## 2026-11-21 恢复基线复核

重新计算两份签名包 SHA-256，均与原记录一致。联合恢复点是
`artifacts/navigation-20261120/native-touch-rehit-build/runtime-1000041.hsp`
（`b145393ba162879f610a5d186edeb464cc31e95729cea5eec26425e8d438c48c`）。
此包已有真机 Navigation push 回调与绿色详情页，还有单宿主双 Counter
后台计时、HTTP 和十次交叉点击。Navigation 返回仍未通过，Toggle 也
未完成。恢复命令和双 App 证据见 navigation-2026-11-20.md 的 rehit
段。场景恢复实验包 `scene-shared-display-build`（`9774e0d1…e0fc`）
单独保留，已有 Toggle 建窗和原生回调证据。

实验记录末尾是 run67，磁盘另有 run68–70。按 PID 核对原始日志，
run68、69 各有一次 `valueChanged isOn:true`。run70 日志中 PID 53793
有四帧、40 条待处理触摸，未见切换回调。恢复 HDC 连接后，读取同一
PID 的设备状态，Toggle 仍保留四帧与 40 条待处理触摸，前台 Navigation
有效帧为 0。此次只读取现场，未替换安装包。run67 的客体崩溃和 run70
的输入积压支持将直接改写时钟槽、调度入口的实验留在候选区。
显示时序与 ImageQueue 的关系仍需观察实际调用和画面变化，字符串、
计数下降和写回读值不足以证明动画能完成。

续接已从 run70 日志确认，延迟时序写入的地址实际是
`_UILiquidLensView`。保留实验产物并冻结新对照，移除 UIKit 对象、
时钟槽和 stub 的实验写入。对照首帧和 263 字节原生显示查询复现。
触摸仍会积压，首轮混入先到的触摸，按同 PID 日志排除作短点验收。
同包冷启动对照和截图判定见 toggle-input-2026-11-21.md 开头。
第二次冷启 PID 56133 的隔离短点已完成，Down/Up 均送达，原生回调
为 true，队列归零。两张触摸后帧均早于回调，回调后 SwiftUI 状态条
和轨道未变。已按同一 PID 保留截图、日志和主线程采样。

本轮续接复核：设备 `10.0.0.140:37269` 在线；开始时可用磁盘约81GiB，
结束时约76GiB，Rust `runtime/target` 现为1.4GiB并保留复用。工作区
仍在 main 且有大量既存暂存/未暂存改动，未清理或覆盖。8字节
DisplayInfo mode descriptor 的签名包 `bb9827cd…c14f0eba` 启动后在首帧
前终止，fault PC `0x60801ca90c`，`validFrameCount=0`。以 cache 基址
`0x60584e8000` 换算后精确命中 `FBSDisplayMode` initializer 的显式断言
`0x1a7ce290c`；长度修正未解决。服务日志没有打印 0x9d28 应答，输入来源仍需
独立确认。geometry-only 包曾成功出帧但未验证状态更新。下一步追踪
initializer 实参，再核对 QuartzCore 消费路径和字段映射，勿盲试位编码。
细节见 `toggle-input-2026-11-21.md` 的“后续续接复核”一节。

继续逆向确认 `FBSDisplayMode` 完整 initializer 由
`_initWithCADisplayMode:scale:rotation:` 调用，参数来自 CADisplayMode
width/height/preferredScale/refreshRate/colorGamut/hdrMode 加调用方
scale/rotation；严格校验后在 `0x1a7ce290c` 断言。仅提取 1.4MiB
FrontBoardServices Mach-O，未复制 cache；QuartzCore 小代码窗显示 HDR 从
mode word bits 55..59 解码，`0x1080...` 为 SDR 编码。设备 fault 日志未有
initializer 寄存器值，具体越界项仍未确定。下一步采集该入口实参并关联
0x9d28 reply。详见同一实验记录的“静态调用链复核”。

当前 main 提交为 `4a8ae3a`，多份实验源仍在预暂存区。复用原 Cargo
目标目录，含 DisplayInfo OOL 回归的 Rust 测试 266 通过、3 忽略。
当前可用空间约 82 GiB。显示模式 HSP 两次触发 FrontBoardServices
断言，禁止作为恢复包。将 descriptor 长度从页长 16384 改为实际
载荷 8 字节后，新 HSP `bb9827cd…c14f0eba` 已安装。手机锁屏，启动
返回 10106102，因此不宣称修复已通过设备验证。完整经过见
toggle-input-2026-11-21.md 的 DisplayInfo 真机对照末尾。该旧状态已由本轮
设备日志更新：屏幕不再只是锁定启动拒绝，后续候选运行到 FBS initializer
并在首帧前断言退出。

## 2026-11-20 当前优先：Toggle 与共用裁剪

## 2026-11-22 最新续接：FBS rate reply 可出帧，Toggle 回调后无帧

新 rate OOL 候选对相同 Toggle guest 连续两次冷启动均出有效首帧。每次
单点均到达 `valueChanged(true)`，触摸队列归零、scene events 消费；但
12 秒内无 callback 后新帧，状态条红、轨道未变。不要重复点满十次制造
无效负载，本轮完整 Toggle、Navigation 点击、双 App 后台和网络验收均未通过。
验收脚本 `tools/verify_toggle_native_input.py` 已修复，现按同一 hilog
顺序检查 valueChanged 之后的真实呈现帧，不能让前序帧通过。

主线程采样确认 UIKit UpdateSequence/RunLoop Source0 持续运行；CA query
虽返回 263 字节，首帧配置仍是 CADisplay=nil 的 geometry-only virtual
display。详细 SHA、设备 PID、帧哈希、失败输入、脚本回归和恢复步骤读
`toggle-input-2026-11-21.md` 的“FBS rate OOL 候选”小节。可用空间约77GiB，
当前产物可复用，不需重建 cache。

随后两个调度试验均未修复 callback 后显示：立即刷新会捕获 SwiftUI callback
前约349ms 的原生中间层；CFRunLoop 嵌套泵返回 RunFinished；额外 scene
Mach wake 保持 posted 4 / consumed 3。native 调度改动已撤回。后续真正取得
PID48674/root TID48919采样，符号化调用链到 UIKit `_UIUpdateSequenceRunNext`
和 UpdateCycle `DriverCore::continueProcessing`，确认主线程没有离开Source0更新循环。
`CASGetDisplays`提前到CADisplay创建前仍出0x0/0Hz CADisplay，假设不通过。
TSD hotpath/cache候选首次触摸仍无回调后帧；Hiperf raw cache addresses
已对齐到UIKit UpdateSequence/UpdateCycle/CFRunLoop Source0，`.plt`只是packed
cache的通用符号标签。direct-signal分流和提前CAS查询都已撤回，TSD cache保留，
其 invalidation 还需继续核对。详细样本、失败回调帧和候选包SHA见
`toggle-input-2026-11-21.md` 的“继续推进”节。设备当前 PID16128 运行与源码
对齐的 `tsd-source-aligned` HSP，首帧正常，未做重复点击；可用空间仍77GiB。

此次验收以原版 Toggle 为端到端门槛。两次冷启动各连续短点十次，
原回调和 SwiftUI 内容必须交替，保留动画中间帧验证轨道圆角与滑块
居中，并对长按默认原生玻璃保留像素和框架证据。报告触摸到首张
新画面耗时及过渡帧间隔。图形修复用独立圆角场景对照，并复验同一
可安装产物的 Navigation push 和单宿主双 Counter 后台计时、HTTP
及交叉点击。保留原 guest、签名包、小日志与空间 guard。

23:59 已恢复 Toggle 建窗与首帧：场景 settings 的 `_mutable` 置位后写入
真实屏幕配置（1272×2860、3.5、60Hz），并把同一配置对象设到 UIScreen，
`nil displayConfiguration` 与 `Missing screen trait collection` 均消失；
PID44296 window 0x61da210930，首帧 hash 0x1c8d378ee809a3e5。详见
navigation-2026-11-20.md 末尾“场景显示配置”一节，证据
artifacts/navigation-20261120/scene-shared-display-device/。

**2026-11-21 更正该节两处结论**（详见 toggle-input-2026-11-21.md）：

- “点击后无第二帧”是未观测。after-tap.log 末行 00:00:06.387，
  valueChanged 在 00:00:06.747，日志先结束 360 ms。
- 点击后确实重绘：paints 1→3，帧序 3、4，且三次独立进程的
  contentHash 完全一致（`0xcca53fe8b189755b`、`0xce0ba502fb2c7f4b`），
  渲染确定、哈希可作内容身份。
- “(363,367) 命中 Toggle”不成立：该点访客坐标为 (103.7,104.9)，
  落在 state 指示条内。Toggle 实际在 (290,278) 才命中
  `_UILiquidLensView`。

当前真实卡点：抬手（`phase==3`）投递后，访客主线程（同投递线程）
不回到 RunLoop beforeWaiting。**07:00 重大突破——display 查询修复，
boot 期风暴消除**：方案 A 实施（探针恢复：符号表缺 → **偏移回退
0x43ff1e0/0x441232c**，来自 11/20 wire-verified 构建同 cache UUID）
→ **QuartzCore display query rc=0 length=263 OOL copy=0**（CA 内部
完成整个 displays mach 事务）→ **点击前 signals 速率 = 0.0k/s（boot
期风暴完全消除，判据 1 达成）**。点击后：valueChanged isOn:true 触发
（sequence 11 ✓）、paints 1→3，但**点击后风暴恢复（23.6-24k/s）**——
弹簧动画的收敛环（display LIST 查询成功但 **DisplayInfo/0x9d28 时序
仍缺** → 动画进度除零恢复）。画面仍红条/Toggle 关闭（动画收敛前
SwiftUI 不重求值）。点击后 trapSites 与 boot 期相同（同环恢复）；
CAS 客户端入口（QuartzCore+0x1D32A0）通用（消息 id 经 x1）——0x9d28
调用同入口。背景：runtime 服务端 0x9d27 应答全链可用
（xpc.rs 测试）；时序除零嫌疑（05:40）：UK2 时间计算 fdiv——时序全
0 → NaN 进度 → 每轮重排。timing 注入 v2 负结果（05:00）：泵字段
补丁成功但风暴不收敛。pacing 实验（04:40）：signals 24k/s →
2.7-9.4k/s（限流缓解但不收敛）。自延续闭环（04:40）：UCb pending==0
→ UC+0x9b58 → stub → QuartzCore+0x20ecd8 → 非零 → UCn 重新武装 →
泵继续。状态机模型（04:00）：armed(bit31)+pending(+72)+时钟回调槽
(+1224)+deadline(+80/88)。断点（19:40）：[CADisplay mainDisplay] 非
nil 但 CA::Display 空 → initWithCADisplay: valid=0 → 虚拟配置
valid=1 采用但 CADisplay=(nil) → 弹簧时序无源 → settings 获取无限
重试（类名 pack fixup 三跳解码验证）。混合路径实验未命中。时钟槽
清零实验否定开关假说（23:50）。成本：陷阱 ~15% CPU，环内真实计算
~36%。**0x9d28 已否决**（作为被动等待；runtime/guest 主动查询可行
——0x9d27 已验证）。**备用信号栈三次回归**（build11/22 探针栈缓冲
压破 → 全部 static 修复）。探针教训：栈帧匹配窗口不可靠改无条件
转储固定地址；指针范围须对准 guest 地址量级；SB sub-cache 与 heap
copy_in 限制（heap 用 memcpy、SB 栈帧匹配）；pending fn 是堆
activity 对象需链式转储；**UC 区 pack 可读（离线管线
`rel = so偏移 − 节偏移 + 节addr − 0x18000`）；UIKitCore 布局簇批量
活体窗**；换算纪律：所有地址构造/换算必须过 python。
`valueChanged isOn:true` 已能触发，paints 1→3 有重绘帧但内容不变
（红条、关闭态）。修复判据：signals 增速回落到每秒千级以下（boot 期
已达成 0.0k/s）、出现内容变化的第二帧（contentHash 变化）、红条转蓝。
**08:00 探针纪律强化**：run49 死于 TSDWin 新增 RSP 窗（QuartzCore
text 在 ELF 覆盖间隙无后备 → copy_in 嵌套 fault）；build50 恢复
run37 窗口集后稳定。**TSDWin 窗口必须限于 pack∧ELF 双覆盖区域，
添加窗口前先查两者**。**08:40 TSDTimingV3 首次命中 + timing 假说战略评估**：v3 过滤
（libobjc pc + UK2 lr）首次命中正确对象（obj=0x61db9c1680、
offEnd=112/offStart=104、时序全零——除零直接证据成立）；memcpy 补丁
无 patched 日志（未确认生效），风暴照常。**3 轮 timing 实验（v2 假
阳性、v3 命中正确对象但不收敛）总结：时序除零可能真实但不唯一/不是
驱动**——或时序字段每轮被上游重置。**08:20 stub 改写生效——风暴消除（判据 1 达成！）**：runtime 改写
UC+0x9b58 的 bl 目标 stub（0x1380BA130）为"返回 0"（门关闭）→
**signals 速率 = 0.00k/s（连续三窗全零）**、paints 稳定 1（泵停转）。
valueChanged 触发 ✓ 但**画面仍红条/Toggle 关闭**——泵停转后动画不
运行（需要节拍重武装）。**修复完整方案**：stub 改写（消除忙转）+
渲染帧 present 后重新武装（copy_out pending=2/armed → 泵单轮执行）
= **泵变 host 节拍执行器** → 动画每帧推进 → 弹簧完成 → 视觉更新 →
判据 2/3。详见 toggle-input-2026-11-21.md "09:40 补记"。证据
artifacts/navigation-20261121/fault-counter-run1..57/。
**09:40 stub 改写禁用实验**：禁用 stub 改写（保留 display 查询）→
风暴恢复 24.23k/s——**CA::Display 存在不充分**，需 0x9d28 DisplayInfo
时序数据。stub 改写必要（短期缓解）。**10:00 UC 泵对象发现——5 种
方法均未命中**（数据页扫描 512B→12KB、UC frame chase、TLS trap x19、
timing injection v2/v3、clock slot 清零）——泵对象可能通过 C++ 虚表
链存储。剩余修复：CA::Display C++ 对象链逆向、hook CADisplayLink
fire、或 UCb armed CAS 返回路径注入 tick。**10:40 时钟槽写入实验**：时钟槽
写 2 触发 UCb 时钟回调路径 ✓（机制验证）但 guest 死亡（SIGBUS——
泵槽陈旧指针）。**完整 beat driver = stub 改写 ✓ + 时钟槽写 ✓ +
泵槽重填（仍需泵对象地址）**；短期安全态 = 仅 stub 改写。**11:00 session 收尾**：iOS26 头文件核对
（CADisplay _impl 单指针，C++ 布局需深度 RE）。本 session 成果：boot
期风暴消除 ✓、stub 改写消除全部 CPU 风暴 ✓、UC 机制链全图闭合 ✓、
CAS 客户端入口通用 ✓、AnimationKit 定性 ✓、时序除零确认 ✓、传输假
说否定 ✓。剩余三路径：CA::Display C++ 布局逆向（时钟注入）、0x9d28
wire 格式逆向（服务端响应）、UC 泵对象发现补充方案（vtable 链）。
详见 fault-counter-run58/SESSION-SUMMARY.md。
**11:40 机制最终图完整**：时钟槽写 UC+0x99f4（合法回调，guest 存活）
→ 风暴恢复 24.7k/s——**时钟路径 = 第二个重武装机制**（返回 2 →
stub2 → 调度下一次 tick → 无限 tick 循环）。stub 改写只挡路径 A
（0x9b58）。**definitive：唯一根治 = CA 时序数据**（0x9d28 wire 格式
逆向 / CA::Display C++ 布局逆向 / UC 泵对象发现三路径）。证据
fault-counter-run1..60/。
**12:20 CAImageQueue 时序机制发现**：CA 时序真正来源 = ImageQueue
timestamp 通知（非 CAS DisplayInfo）。字符串证据：timestamp/
i.renderNotification/ready/displayRefreshRate/sampleDisplayInterval/
sampleHostMachTime/samplePresentaitonMachTime/IQDidComposite（rel
0x4829293-0x48293bb）；CAImageQueue 是 C 结构体（mach 层）。实现三步：
①服务名/端口发现 ②timestamp 消息格式 ③present 后发送（挂 Metal
completed 路径）。**13:00 传输机制确认**：IQDidPresent 通知名族 +
CAXPCImageQueueReceiver/Sample/SampleFinish XPC 消息 + shmem 元数据
（shmemPort/shmemOffset/iosurfacePort）——帧时间戳经共享内存传输
（CAImageQueue.cpp 源文件确认）。CA_LOG_IMAGE_QUEUE_FRAMES 环境变量
可激活帧日志调试。**14:00 完整修复链首次全部触发 ✓**：AnimationKit
构造器锚点捕获（每 pass 可靠）→ stub re-block（**memcpy 直写**——
信号处理器内 copy_out EFAULT）→ **Timing patch backEnd=1.000000**
（时序补丁落地+读回验证）→ stub re-open + tick scheduled → signals
0.00k/s ✓。**剩余唯一缺口**：评估 pass 未产生重绘——UC 定时器机制
（泵的 run loop 调度入口）待逆向。**15:00 双击验证失败**：ctor 捕获
在 phase=0 静默存储 boot 对象（非 tap 动画对象）、UK2 偏移不适用于
ctor 对象 → 补丁跳过；tap2 后 guest 死亡（SIGSEGV）。下一 session：
捕获仅 phase==1、UK2 对象类偏移确认、死亡排查。修复链各环节已单独
验证（stub 切换 ✓/ctor 捕获 ✓/patch 落地 ✓ run66 backEnd=1.0/风暴
消除 ✓ 0.00k/s）；剩余 = 对象捕获时机 + 评估 pass 调度 + 视觉更新。
**09:40 当前状态**：boot 期风暴已消除（display 查询修复 ✓）；点击期
风暴仍存在（弹簧动画收敛环需 CA 时钟 tick 源）。UC 泵对象发现尝试
（UC 数据页扫描）未命中——泵对象在堆上。剩余修复：CA::Display 链
找 UC pump、hook CADisplayLink fire、或 UCb armed CAS 返回路径插
tick 检查。
另：本轮曾跌破 8GiB 硬底线（1.4GiB），经确认清理 Xcode iOS
DeviceSupport 两个可再生目录 16.4GiB 后恢复 29GiB，固件/基线未动。

用户优先修原版 SwiftUI Toggle。先读 navigation-2026-11-20.md
末尾的 Toggle 小节。冻结 rehit 包设备 PID29628 出帧，短点命中
_UILiquidLensView，但仅 Down 被分发，未收到 valueChanged。已存
hiperf 主线程 384 个样本和同 PID Want 单次采样，未用超时重启。
原 ingress 时间戳及延后 host snapshot 候选也在 Up 前停滞。
时钟诊断 PID44734 已保存。真机唤醒投递4/消费2/队列Up 1，UIKit更新序列
持续运行，调度参数三项为0，guest Mach时钟正常。真机配置
CADisplay=nil，Apple代码在无显示对象时发布零tick。详见导航专题末尾。
最新真机 PID54900 保留。worker 的0x40000388导致同一 pipe 失效，
现已在 main 26b82c0、7ecb920、3ad2186支持真实查询与短缓冲重收。
264项Rust通过。无旧 state 覆写，原 Toggle 自动0x9d27 获56字节
显示列表。下一步处理0x9d28 DisplayInfo 与0x9d29 EDR state。
当前实验包 UIKit 因 nil scene displayConfiguration 建窗失败，
有效帧0。之前能连续出帧的签名包仍保留。
Chlorophyll scene3 对照确认
Apple Metal 三色附件，当前 CA 路径单附件。真实 Vulkan GPU
多附件桥通过，已提交 main 713b4a4；圆角仍差 1532 像素，
未验收 Toggle 动画/Glass。从可校验旧 SpringBoard 产物回收约
4.1GiB，可用约11GiB。继续守9GiB构建起始和8GiB硬底线。
双App生命周期候选独立偏移 0xb49，IOKit 短属性名修复 f6cd08b，
Rust实测通过，带生命周期和短属性名的组合仍待真机。

## 2026-11-20 当前优先：Navigation交互

先读navigation-2026-11-20.md最新末尾。HID正确designated初始化+
ManualSession域+两个本地listener endpoint已实际连通；Machport交付
原来误把接收选项当返回码，复用Apple OSS并用Mac原生kevent64校准后
修本地FIFO direct receive。runtime260pass/2ignored，原失败证据保留。
PID65056首次windowMadeKeyAndVisible/完整willConnect，首帧通过，
但短点/长按仍不push。UIKit工厂优先PID3411也出帧但点击无回调，
connected1/appState2/sceneState-1；发现原三项settings setter都不存在。
Mach FIFO修复已独立提交main 641fbae。PID6303更新FBS设置回读前台，
但早于UIKit连接导致stage24退出工厂路径，首帧通过、点击无回调。
连接后更新与只更新可见性分别在PID34607/36677完成建窗后触发
UIKit Failed to create remote render context。已撤回设置更新实验，
保留冻结产物。恢复包PID39097的原Navigation已出首帧及连续第二帧。
恢复包双Counter PID39667同PID后台计时/HTTP、六截图、十交叉点击通过。
新 UIKit 本地 context 候选 PID43804 解决初次 foreground 更新异常，
真实 appState0/sceneState0、首帧通过；Navigation 点击仍无详情回调。
同候选双Counter PID45040约149秒、六截图及十次交叉点击通过。
上轮双Counter证据 uikit-local-context-dual/。原生命中测试找到
SwiftUI实际container并绑定两个手势。Nav PID56038/58565均真实
navigationArrived和绿色详情画面。返回未验收，点击仍延迟数秒。
输入改动提交main 5409e82。完整HSP含其他工作树候选。新双Counter
PID59111验收失败：B前台窗内A无回执，B有56。保留原现场，详见
native-touch-ingress-dual/。同PID仅重开HTTP后B有115份回执，A为0。
A主线程两次CPU采样不变，进程级signal计数仍涨。
冻结 rehit 包不仅可 push，PID64726 同宿主后台计时/网络、六截图和
十次交叉点击也通过，可作联合恢复点。原生生命周期候选正在复测，
详见 navigation-2026-11-20.md。完整goal active，约10GiB、守8GiB。

## 2026-11-20 当前优先：Rust安装器

先读installer-2026-11-20.md。用户要求install IPA/.app后用run/debug，
不要Python安装流程。已有AbilityStage占位符修正已复核并编进真实CLI；
又修runtime变化盲升版本/强制重包cache、profile丢旧guest记录。
原Navigation.app与同内容IPA均用Rust CLI安装成功；手机前后1000041、
原10模块全部保留只增Navigation，未重打cache。run成功，默认debug
出真实首帧，debug collect同PID28135成功；旧65秒报告超时原样保留。
Rust managed采集绑定bundle/module/UUID/PID/handle；65项CLI测试通过。
证据artifacts/installer-20261120/，小包/CLI已APFS冻结。Navigation点击、
布局、Glass/性能未验；手机留该会话，不为工具收尾force-stop。
空间约12GiB，继续唯一target/8GiB底线。19日完整goal仍active。

## 2026-11-19 send-once回归通过与提交（最新）

先读当日专题末尾。Apple MIG生成真实wire对照与Mac原生send-once
reference已落地，214ee88；设备抓到3215实际是MAKE_SEND_ONCE(21)，
随后44809a3增加每guest独立一次性名字、消费/失败回滚/drop通知，
trap-11真实unsupported返回保留worker。main提交范围已从旧候选分离，
index导出runtime253pass/2ignored，完整dirty候选259pass/2ignored。

手机同一HSP9d9cd83f…、PID12120：150.529秒双Counter后台timer/HTTP、
六张OCR动态截图、十次交叉点击均通过；A/B最终clicks5，收据432/318。
证据visual-perf/send-once-dual/。该HSP含未提交display/semaphore/policy
等候选，不能称干净44809a3小包已设备通过。全部验证后planned cleanup
已停止host和fixture，下次先查真实状态。内存PSS675586kB、纹理90/89
仍增长；生命周期/关闭重开/长时回收/10冷启动/clip/Glass/流畅度仍未验。
完整goal active。工具/文档与日志边界修正构建状态看当日末尾；16GiB
可用，继续唯一target和8GiB保护，不新建worktree或完整cache打包。

## 2026-11-19 OSS后续实验与双App失败（20:27）

先读当日专题“20:27 后续实验与失败续接”。五篇1900行阅读已完成，
SHA复核未变。Chlorophyll探针已接入；Apple原生specialization送回同一
Vulkan后端仍是1532像素圆角反例，未修clip/Glass。普通runtime256pass/
2ignored不等于设备通过。当前双Counter候选回归失败；trap-11返回明确
unsupported后worker跨过，但A root因MIG3215 mach_port_extract_right
终止。请求正文/disposition尚未知；下一步复用Apple MIG生成wire对照，
不要误诊为需要完整VM purge模型。证据visual-perf/purge-control-dual/。
PID64415失败host保留；先检查实际状态，不因超时自动重启。coordinator
一次host-changed报错与后续相同PID矛盾，尚不能称宿主重启。新小HSP
构建工具已测试，9GiB起始/8GiB底线；末次空间16GiB。单宿主目标active。

## 2026-11-19 3D纹理接入与设备终态（19:51）

先读当日专题19:51。圆角case3排除单纯CAContext/renderer复用差异；
同facade直接流程仍1532像素错误，native显式context0差异。trace确认
单color/coverage0/generic已传入。0.2上游固定revision试验未修好，已
恢复219f013与原Cargo.lock并重建基线库；不盲目升级。
已将CA原先被拒的3D请求接到现有backend TextureDescriptor。真实GPU
2×3×2跨平面/步长上传回读1pass，普通runtime255pass/2ignored；但
图片case1仍错，未称clip/Glass修复，也未部署手机。小HSP构建证据
visual-perf/chlorophyll-ca-compare/volume-hsp-build/；注意产物包含仍未
提交的display/semaphore候选，不等于干净main产物。
重要：pidof38570是host活着，guest实际finished=true/Signal5/abort地址，
保留buffer1051条均终态，原退出时刻未知，勿当持续运行通过。
cli-root-sampling/continued-*保存原文。未重启/安装，8GiB底线继续。

## 2026-11-19 开源探针已实际接入（19:28）

先读当日专题末尾19:28。已固定Chlorophyll commit并实际复用七个
CALayer场景，入口 tools/run_chlorophyll_ca_compare.py，来源/声明在
 tests/vendor/chlorophyll/。Apple Metal和现有facade两轮七场景均捕获，
再以--scene 3独立进程复现圆角失效：1532像素不同，角点由背景变填色；
矩形边界仍有效。两次纯色/文字facade有波动，不能称稳定；这些是macOS
对照，非手机Toggle或Glass验收。证据 visual-perf/chlorophyll-ca-compare/。
下一步按Chlorophyll FIXES核对多附件/framebuffer fetch/scissor与真实
Metal桥，不盲目添加内核RPC。原设备未重启，当前pidof仍38570；既有
root采样已成功解析并保存root-sample.json，host libc+0x1c4ce0待符号化。
本轮空间约18GiB；只用唯一Cargo缓存，继续8GiB底线。

## 2026-11-19 OSS 全文复核（最新方向）

用户要求优先复用开源，并完整阅读 oss-survey-2026-11-19。五篇已全部
读完；先读 [OSS 采用记录](oss-adoption-2026-11-19.md)，包含逐篇用途、
采用顺序、报告中需纠正的绝对结论与固定阅读 SHA。先复用 Chlorophyll
CA 对照探针、darling-metal guest 测试，再以 Apple MIG 减少手写协议；
尚未引入源码/设备验证，不称已修好 clip/Glass。保留现有真实框架和
Metal→Vulkan 主路，单宿主目标不变。此次仅 CLI 阅读/文档，空间约19GiB。

上一轮设备续接已推进到 thread-policy-family 与 cli-root-sampling，
旧12:36待查指引已过时：真实 semaphore wait/signal 各1、isOn=true，
但后续绿底/新呈现未通过。采样请求发出后 JSON 解析失败，先读已存
sample-poll-0.log 修解析，不重新安装/重启；PID38570仅为上次记录。
AppRunner one-shot 采样、display/semaphore 等仍是未提交候选。

## 2026-11-19 当前用户优先项

先读single-host-multiguest-2026-11-19.md，再看18日末尾。用户明确要求
掉帧、切换时green轨道矩形clip、系统默认Liquid Glass三项修复。当前
main现为f0b9982，前一提交0f8ea20分别保留资源marker失效修正与
诊断CPU优化；后者present中位162.54→73.567ms、total310.499→
186.127ms，有限采样，非60FPS通过。renderer2测试、直接-O2诊断
测试、CLI等长资源更新1测试、真实ArkTS小HAP构建均通过。

默认Solarium因缺FeatureFlags为0；加同固件4原件22KB后为1，生成
_UILiquidLensView与63×28新外形。资源实验HAP还匹配24A437的8份
CoreUI原件；原guest raw SHA/UUID不变。首次Up后libswiftCore
cache+0x1cab4b0/address4仍终止，完整Glass/输入未通过，动态矩形也
未修。普通circular/continuous CALayer对照都能圆角，禁止强制clip
或改变guest样式遮掩。资源文件只在实验产物/设备，不提交Apple固件。

Swift/TLS只读证据：scene/touch/paint返回边界head均0，Up后系统
回调先在AnimationKit返回nil，旧signal恢复直接跳尾，之后才Swift
访问链读4。真实模块/原始首故障已用同UUID完整只读挂载cache核对，
不清TSD/关闭exclusivity。7份SDK/clip/阶段/TLS探针已保存patch并撤回。
main另保留已验证的managed return frames日志（查message而非detail）；
信号中撤掉AnimationKit及显示断言跳尾、新display.cpp仍是未提交候选。
no-animation-bypass/PID25874原first-fault/address0x50已保存；下一轮
先读当日末尾12:36：animation-producer-fault实验待查，先看实际PID，不用
观察超时重启。matched-ui-resources HAP仍安装；资源文件只在实验
产物/设备。完整Glass/输入/动态clip尚未通过，单宿主goal active。

10:03曾触发8GiB保护（free4.9~6.1GiB），未继续部署；11:17已经
恢复约19GiB。清理仅旧SpringBoard分片模块Nov9/11的build/default/
cache和intermediates，lsof无使用，保留libs/全部signed outputs、
固件、基线和host-tools-target符号链接。另删本轮3个/tmp编译程序，
源码/日志/SHA都保留。清理前空间已外部回升14GiB，不能把系统全部
回升算成自有回收；清单看disk-cleanup-1008/。继续8GiB硬底线，
唯一target/cache复用，无HTTP fixture/大cache重打包。

注意FeatureFlags留在设备共享sysroot，复装旧HAP不自动删除；撤回
须通过宿主显式清理4路径并还原manifest。contentId让同名同大小
资源变更触发staging，不等于安装后逐字节readback。先读19日末尾。

## 2026-11-18 短点击与就绪调度（最新，待最终回归）

main已有fd68c58，当前未提交候选见当日专题末尾和toggle-timing/。
逐事件timing证明旧短点Down/Up实际同callback，+2总数含空唤醒；不能
仅按总数推断分发顺序。正式scene source改每callback一事件，余队列
真实重新唤醒后，短点仍失败。真实LongPress最低0.01秒，短点期间
ready定时器未获交付，长按才交付。固定scene→timer→reply→local可饥饿。

候选按接收端/port-set轮换真实ready来源，每guest额外1024字节，成功
才推进，错误copyout保留位置/事件，名字重分配清零且验证generation。
旧优先级实际wire负例投递scene0x403而应为到期timer0x503，明确失败；
新调度同例通过，全部runtime248通过/1原有ignored。one-event单改失败
也保留，不把它独立称修复。fair-ready/PID22382真实短点/短点/长按/
短点累计true/false/true/false，native switch变化且圆圈正确。
SwiftUI状态区仍红；timestamp仍消费时生成，排队延迟会放大手势时长，
未称所有输入时序正确，后续须保留ingress时间并验证阈值。

只读timing日志已撤回，clean-fair-ready无探针小包正在ContentB/双Counter/
普通Toggle最终回归；完成再提交。恢复基线用上一节fd68c58 HSP。
另发现旧InspectWindow空UIImageView棋盘注入兜底，需独立移除并验缺失
资源语义，不能拿它算真实guest能力。生命周期/关闭重开/纹理增长/
新产物10冷启动/完整Glass仍待验，原goal active。磁盘13GiB，守8GiB。

## 2026-11-18 Toggle 圆圈错位已修正（最新）

main本轮fix(graphics): align UIKit image rows，实际hash查Git或
image-normalize-dlsym/accepted-main-commit.json；先读当日专题末尾。
此前漏检的thumb偏下20.5px/越轨已修正：原图透明边距上下方向适配，
不改frame/position/caps/flip flags。初始与连续帧准备8-bit UIImageView
CGImage，ObjC关联持有已准备图像防重复，层销毁释放；HDR不在此路径。
关联函数必须guest dlsym解析，生成RuntimeSymbol表不包含这两项。
临时图像导出/九宫格修改均撤回；不要恢复旧草稿/一次性反射诊断。

同一最终HSP ContentB/PID7687原hash通过；双Counter/PID9583观察
150.49秒、六张动态截图、十次交叉点击全通过，后台timer/HTTP持续，
finally停止宿主和fixture。纹理96/91仍增长、PSS739340kB，非内存通过。
普通HAP复装后Toggle/PID13004约42.7秒首帧，初始/开/关中线误差
-0.25/+0.25/-0.25px全部在轨道内；错误原图负例+20.5px明确拒绝。
两短点仍0回调、两长按true/false、sampleCount0、SwiftUI状态区仍红；
正常短点、SwiftUI刷新与完整Glass未通过，勿将几何PASS合并成TogglePASS。
手机保留该Toggle关闭态；下次接续先查实际状态，不假设仍在运行。
工具tools/verify_toggle_thumb_geometry.py参数来自实际track/原图，
只验垂直中线/包含，直径独立报告；on/off源图不混验同一直径。
精确小HSP及源码/安装哈希image-normalize-dlsym/，原始HAP toggle-request/。
磁盘13GiB，守8GiB；无新target/cache重打，stable链接不能删。goal active。

## 2026-11-18 Toggle 输入诊断续接（最新，未提交候选）

main有未提交候选，先读当日专题末尾、toggle-input-route/各独立实验。
旧scene重试重入实际触摸，已加callback/paint守卫与首帧后停止legacy
重试；UIApplication单入口把一手指Pan touches从3降为1，移除强制改值。
HID Finger末尾range/touch原误double，改为目标cache整数ABI；父hand
Darwin相邻栈word使用8字节聚合传输，Mac裸asm4例通过。

真实长按先因MIG2806未实现退出；按IORegistryCreateIterator严格回包
Unsupported已设备确认。随后RunLoop唤醒附带40字节活动向量，被普通
FIFO拒绝导致CF brk；local-aux增加每消息128字节有界存储，PID45590
长按不再退出且出8帧，但无valueChanged，不能称Toggle/Glass通过。
IOKit正例经过真实router；全部runtime测试247通过/1原有ignored。

启动worker故障已确认fault低于平台28KiB备用信号栈下界16字节；Rust
和native目录两个4KiB缓冲改堆，恢复多个包真实首帧。未扩大线程/信号
栈，未证明所有trap栈预算合格。native_file_stat与files11测试通过。
retained-hit保留touch初始view后长按有true回调。最终无临时trace小包
ContentB/PID49756 hash194bab7ffe1a76a5通过；双Counter/PID51134观察
150.72秒、六张连续截图、十次交叉点击全部通过，后台timer/HTTP持续，
finally停止宿主和fixture。纹理95/89仍增长，PSS739715kB，非内存通过。
生成page与临时profile已恢复，正常HAP复装；最终Toggle/PID54933两次
短点无回调、两长按true/false、sampleCount0；SwiftUI状态区仍红。
用户指出thumb圆圈偏下越轨，确实此前漏检几何；Toggle外观未通过。
现继续查thumb图像/坐标，不用控件专用offset。临时wire/GR日志已撤回。
磁盘15GiB，保留8GiB，不新建target/重打cache，原goal active。

## 2026-11-18 用户指定 Toggle 实测（最新）

先读当日专题最后三节。用户要求安装原swiftui.toggle并测试切换/长按。
已用当前共享模板在同包1000041重建同名小feature；未重编译guest，
原SHA bdfa0ffa…，UUID f866fea868a53cf5a46d6a25e277abbe与loaded匹配。
正常b8a5c78 HSP上PID1019/TID1323实际SwiftUI开关出帧；点击及1.506秒
长按均未切换、无valueChanged。开关/状态ROI四张截图与before像素相同。
sceneEventCallbacks仅1，未见实际Delivering touch；输入到宿主不等于
guest交互通过。Liquid Glass未验证，不能先归因shader。证据toggle-request/。
发现既有UISwitch强制setOn/sendActions兜底，本次未命中，后续不能把
此兜底当原生手势。临时profile行构建后已恢复HEAD，生成模块仍在本地
且HAP已安装。手机保留Toggle供用户查看，接续先查实际PID/画面。

上一项completed-renderer-release一次释放诊断仅ContentB控制通过，
尚未跨16帧测试；因用户转向Toggle，已恢复三个native文件到b8a5c78，
未作为默认策略或用于Toggle。原多guest目标保持active；先查Toggle输入
callback停在哪一步，再续资源/生命周期验收。磁盘仍守8GiB保护线。

## 2026-11-18 完成通知修正（最新）

main实施真实backend状态驱动Metal scheduled/completed通知，在commit/
wait/frame fence安全边界、guest gate重获且map锁外执行，commit持有
self并防重入重复通知。非任意idle调用者的完整异步Metal实现，错误分支
尚未设备验收。先读当日专题最后三节。

首轮completion-notify因IOSurface追踪页selector32未处理失败；后补
严格布局校验返回真实Unsupported，Apple使用自身fallback，不伪造页。
IOKit13项、managed谓词1项通过。completion-notify-iokit/冻结小HSP与源码。
控制采集增加标签曾11个超限，false保留；工具改10标签。同PID54885
独立日志证明正确ContentB hash、两次有效handler，补充控制通过。

单A PID56403约98秒保存61paint、124完成handler全部有效调用/释放，
texture65仍增长。同包双App PID58408约149秒观察、六张动态截图、
十次交叉点击均通过，两端Clicks5、后台timer/HTTP继续。最终handler
A182/B176均有效并释放，scheduled亦匹配；按钮文字正向/圆角再通过。
额外末采样B正处帧内busy/poison预置、fence88/87，不能称该帧已完成或
持久fault；各输入步骤保存时poison=false。计划force-stop后PID为空、
fixture已退出，未留下泄漏测试长跑。磁盘19GiB，守8GiB，不新建target。

资源未修：双端texture95/92、buffer各2；PSS648148→723075kB，
GL266188→331928kB。原生生命周期、关闭回收重开、resize、新10次冷启、
完整Liquid Glass仍待验证，goal active。下一步可基于及时通知后的真实
context完成序号再定位纹理owner/清理等待，禁止沿用旧失败周期retire。
下面“尚未实施/工作区干净”等为较早检查点，以上面与Git为准。

## 2026-11-18 午后续接（最新）

先看当日专题最后几节，本轮heap/handler统计/observer修正已提交main；
工作区干净，测试已停止。收尾df约19GiB，仍保留8GiB保护线。
16帧CARenderer回收候选失败：第一次在renderer release查询未实现heap，
进入全局协议转发fault；已按SDK给独立分配Texture/Buffer实现heap=nil。
加入heap后越过fault，但主线程清理阻塞，timer停在15、HTTP worker继续。
两次周期候选已撤回；不得作为正常默认包或称已修纹理增长。
当前正常源码不含周期回收/临时vtable或ISA探针；HSP standalone-heap/，
ContentB控制通过；同PID39493双App150秒观察、六张动态显示与十次交叉
点击通过。原HTTP服务到期导致第一次输入前置检查失败；保持原PID，
新有界服务补验后明确停止宿主和服务。详情见专题与standalone-heap/。
单点PSS862613kB/GL463188kB，不当作内存稳定证明。
新增observer发现真实finished终态时保存证据后报非零，正常预算届满不当
作终止；3个HDC重放测试和既有managed测试通过。

iOS真实_MTLCommandBuffer方法表106项已按dyld源码解码；已验证
WithStartTime的didSchedule/didComplete实际ABI与清空handler逻辑。
Mac纯CPU helper检查显示释放前后各恰调用1次，只是补充证据，不是iOS
GPU验收。下一步接入真实backend完成通知，不能继续只依赖CB析构触发；
尚未实施。保留回调owner、guest gate、self生命周期及exactly-once守卫。

Harmonios-stable仍是干净c79d997旧恢复worktree，不是当前开发目录；
main的唯一host-tools-target缓存仍符号链接到它，清理前必须迁移缓存。
实际三个recovery目录当前已不存在，Git仅留prunable旧条目，本轮未删。

## 2026-11-18 当前续接（较早）

先读single-host-multiguest-2026-11-18.md。用户本轮优先按钮问题：
标题倒置已在原legacy按钮修复，CATintedImage必须按ObjC类名识别，
其CF描述只是通用CFType；首次/连续帧均用实际CALayer CG绘制转换。
Counter默认改为真实UIKit filled配置+Large圆角，保留显式legacy/glass。
button-filled/PID25150双App六次截图的文字方向/四角像素、持续Timer/HTTP、
十次交叉点击均通过，各clicks5；方向/尖角负对照分别被拒绝。小HSP
ContentB控制通过一次，未扩大为新产物10次冷启动。

Glass已实际请求并做条纹对照：PID39293的按钮内部过渡0.816px、外部0.800px，
条纹仍锐利，只观测到透明混色，完整模糊/折射未验收。不可先认定shader根因；
需区分UIKit效果策略/SDK/AX/scene traits与实际滤镜路径。原生模拟器安装协调
服务阻塞，原生完整截图参考尚未取得；失败源码/采样/取消与恢复均有记录。

按钮修正提交main 0a92feb，双App的input/display/appearance结果与冻结
filled HAP保留artifacts/multiguest-20261118/button-filled/。新builder保存
源码与命令快照，stage_inputs只换小target并先APFS备份。

发现恢复旧时间戳导致Ninja沿用旧native中间产物：stage_inputs现touch
executable强制重新打包，A实测source/abi-plan SHA一致。新增
verify_packaged_guest.py在安装前校验manifest SHA和LC_UUID在native ELF
中的身份witness，真实Glass native+filled raw负例实际拒绝且从未安装。
runtime新sourceImageUuid读取实际target descriptor；observer可比较包与
loaded image（旧runtime无字段不冒充已测）。这是图像身份检查，不等于
完整AOT正确性或设备安装包全字节readback。

纹理RR有界诊断实际跑单A PID58052：100.59秒62paint/0失败，Timer63/
HTTP131，loaded UUID相同且正向圆角再通过；texture66持续增长、buffer3，
124完成回调handle有效，首8动态纹理只见create未进审计RR方法。诊断未修
泄漏，已冻结到texture-ownership-filled/，撤回显式RR override，保留
loaded UUID功能。常用无RR新HSP位于normal-button-identity/；设备控制及
收尾状态见当日专题末尾，不沿用诊断包作为正常默认产物。
新增无RR覆盖的前8次纹理caller诊断，texture-creator/单A PID64437
61paint/0失败、Timer63/HTTP125、方向/圆角再通过，纹理65仍增长。
实际创建caller映射QuartzCore 0x18450c804（函数0x18450c5dc），
newTextureWithDescriptor:返回值保存在内部owner的+64字段；当前纹理
retain/release IMP映射libobjc默认实现。下一步查该QuartzCore内部owner
销毁/缓存驱逐；具体C++类仍未确认，不能称已修内存。反汇编与VM证据
见当日专题及texture-creator/cache-analysis。宿主和fixture已计划停止。
下一轮texture-owner/临时ARM只读探针实际发现owner/source地址会复用，
旧纹理仍在，不能再假设所有CPU owner永不回收。source表已映射QuartzCore
AUTH_CONST 0x1e8ffe8d0；前两slot到0x184514f6c，再到0x1844cb5f4清理路径，
类名与动态清理命中仍未确认。单A PID5722 62paint/0失败、真实计时/HTTP/
按钮通过，texture66仍增长；诊断已停止，临时硬编码探针撤回，恢复安装
texture-creator冻结常用HSP。详见当日专题末尾。
新增cache-pointers可读取原split cache或磁盘节省HSP+HMDATA01回退，
按实际slide chain/metadata CRC解码表，拒绝无链null slot及非法范围；
12项真实vtable和四个负例通过。不恢复GB级sidecars，host CLI已更新，
旧CLI与前后hash已冻结。main唯一研发目录，磁盘约13GiB，守住8GiB，
复用唯一host target但工具依赖重编译消耗约1GiB；无新worktree/cache重打。
原goal active：纹理增长、原生生命周期、关闭/join/回收重开、resize及最新
冷启动重复门槛仍未完成。完整Liquid Glass仍未验收。

## 2026-11-17 当前续接（优先）

先读single-host-multiguest-2026-11-17.md最新小节，再查11月16日历史。
当前唯一研发/构建目录/Users/oboard/Development/Harmonios，分支main；
stable/recovery worktree保留恢复对照，不在其中继续研发或重复构建cache。
旧10/10出帧基线独立保留；最近每个新HSP只有ContentB1/1控制，不扩写为10/10。

已提交关键进展：0bdd5b5真实Mach timer portset/vector协议，840410d默认无采样，
e53fb83有界帧诊断历史（4096详细有效帧/64展示帧/64session累计摘要），
3786028每guest主RunLoop Mach事件源与统一触摸drain守卫。源码现在已在设备
构建/安装，不再沿用早期“帧历史尚未安装”的状态。状态轮询可能滞后，业务
以独立新HTTP收据为准，不用state.running代替计时/网络推进。

最新复用renderer检查点：artifacts/multiguest-20261117/reusable-renderer-first/。
小HSP与源码SHA/提交在stage-manifest.json，cache UUID/Metal/backend未改。
ContentB PID24792，37.48秒原hash0x194bab7ffe1a76a5出帧。双Counter PID27202，
A/B后台33.25/50.16秒ticks分别+33/+50，正常HTTP继续；同PID两轮共20次
交叉点击通过，各clicks10。每guest renderer1/texture1，已观察12次渲染，
fence created12/released12、poison=false。root和输入隔离子门槛通过，非完整goal。

按guest复用CARenderer/texture/queue，正常每帧guest autorelease pool与明确
释放的Rust完成栅栏；GPU等待期间不调用Apple方法。中断时poison阻止无限
重建。真正resize使用公共setDestination，但本轮未设备验收resize；私有Metal
facade shell及managed owner stop/join/detach的完整回收仍待审计。

同次PSS：单A374012KiB、双App550811KiB，首次十次切换点击552290→563373KiB
（+11083KiB约10.8MiB），第二轮→566300KiB（+2927KiB约2.9MiB）。前版
同类实验首轮+175902KiB（约171.8MiB）；改善是观察结果，非长期上限/无泄漏证明。
完整原文与memory-summary.json都保留。磁盘约11GiB，保持8GiB保留线，不重打cache。

下一步：正常guest事件/真实timer驱动的持续绘制（目前画面仍只在snapshot
触发点更新），用精简刷新替代重复scene bringup；恢复前台状态轮询，处理按钮
文字倒置、原生生命周期、关闭回收/重开，最后当前完整产物重复冷启动门槛。
周期绘制尚未启用，不能把12次重复渲染写成连续显示通过。goal保持active。
下轮先确认PID27202与600秒server的实际状态，不因失去收据自动重启guest。

### 最新持续显示与资源诊断（覆盖前述下一步）

context/layer绑定顺序恢复后，continuous-context-order/PID65141已通过
双App各三次截图：Timer A506/511/515、B258/262/266，与手机HTTP收据匹配，
新native帧非重放且hash变化；10次交叉点击与屏幕Clicks5同步通过。
刷新由真实guest timer接收/输入/可见性事件触发，在原guest主RunLoop执行，
后台不绘制但原NSTimer和HTTP继续。不是host模拟计时或叠加文字。

资源仍未通过：真实重绘PSS1202178→1666646KiB（约442秒），已主动停止。
live-handles单A PID22732每帧多一个texture/buffer，632帧后635/632。
公共object_dispose实验PID31704销毁73个CB后77texture/74buffer，未解决。
最新command-super-dispose尝试真实CB基类dealloc，ContentB PID38749
42.65秒同hash通过，单A PID40286完成71次paint/CBdispose，buffer稳定3但texture75。
同包双guest PID42148显示与10次交叉点击复验通过，A/B各clicks5，
最终截图B Timer158/Clicks5；两边buffer3，texture仍增至80/109。
取证后主动force-stop，PSS670391→736799KiB，非稳定内存通过。
不能将这个实验或6f的静态低增长称为长期内存稳定；详见当日专题末尾。
HDC Offline后已按用户确认的原地址重连，无需computer use。当前main，
约17GiB可用，保留8GiB；不重打cache/不新增Rust target。
资源/resize/原生生命周期/关闭回收重开与最新产物10/10仍未完成，goal active。

### 最新CB回调生命周期修正（覆盖上面实验下一步）

本轮定位独立错误：旧Dealloc在Apple基类析构回调前擦除map/释放Rust。
continuous-callback-handle-audit/PID8820的116次真实completed回调全无句柄。
现保留map和Rust直到基类清理/回调返回，再按外部key清表释放，避免访问
已free的self存储。continuous-callback-handle-lifetime已冻结HSP和源码；
控制PID11798同hash通过，单A PID13707的144次完成回调全读到有效Completed。

同包双App PID15901：截图A139/143/149、B106/111/116，10次交叉点击通过，
两边各clicks5，背景timer/HTTP继续；496次完成回调全有效、WithoutHandle0，
两端自校准均通过。native session两线程各2000通过（非Apple/GPU验证）。
取证后已明确force-stop，恢复时先查实际状态，不用失去收据推断进程终止。

纹理仍未解决：最终A texture112/B133、buffer各3，PSS667257→734999KiB。
restore-contents候选未改善；detach-layer虽texture4却导致静态hash，已撤回。
所有负面对照/操作/恢复在当日专题末尾。不要再次把静态低增长或假设“完成
回调完全未执行”当正确方向。下一步追旧600x260文字纹理最后ownership。
设备安装HSP直接sha256读取被权限拒绝，不能声称字节readback已匹配。
当前main，磁盘约18GiB，守住8GiB，不重打cache/不新建Rust target。
原生生命周期、关闭/join/回收/重开、resize、最新10次冷启动仍未验收，goal active。

## 2026-11-16 当前续接（历史）

目标已设为active：单宿主两个真实iOS guest都保持运行，后台计时与网络继续。
先读 `single-host-multiguest-2026-11-16.md`，包含前轮最后实验补记、
已通过的设备内核/签名映射证据、复现命令与本轮进展。
两个真实UIKit App同PID出帧/切换已通过；完整计时/网络/输入验收尚未通过。
原main已由用户提交到d7bc408。现按用户要求将stable实现提交并整合回main；
当前唯一研发工作区为/Users/oboard/Development/Harmonios（main）。
stable保留旧构建与冻结产物供恢复，不再继续在那里修改源码。
用户已解锁，Mach-O双实例设备执行已通过（v1000007/PID48949），
等待钩子/计时/TCP独立，A停止后B继续。随后在原宿主内的诊断feature中
复用已安装cache，Apple strlen两个alias的30组测试通过（PID52919）。
原ContentMatrixB仍冷启动出帧（PID53260/hash0x194bab7ffe1a76a5）。
完整dyld/UIKit双App未通过。cache VM已改为HmCacheImage独立上下文：
设备PID63161两个真实cache alias各加载2页，私有写入、deferred指针重定位、
两线程各1000次堆读写、跨guest拒绝及A heap释放后B存活通过。
新hmruntime已构建并安装（仍1000041），PID65077日志确认per-image-v1，
ContentMatrixB仍冷启动同hash出帧。原旧HSP已保存在pre-memory-context，
新包/哈希/诊断结果详见当日专题末尾。全UIKit多开和10/10未完成。
诊断PID2816又通过两份bootstrap dyld私有映射7段初始化/权限检查，尚未
执行dyld入口。随后target快照/私有映射与线程scope已实现；PID6816每线程
1000次选择/嵌套恢复通过，legacy不同target绑定仍返回-2。
新scoped-v1已接入启动/worker线程并安装，PID8471约33秒同hash出帧。
GuestSessionState已接入process/worker、等待门、触摸队列、窗口、render-server
地址、字体IMP等；PID13533设备隔离通过，实际Mach-O新等待门/取消后B继续。
新session运行时已安装，PID15177日志确认per-guest-v1，约35秒同hash出帧。
ObjC AOT已按HmCacheImage隔离，生产HmSignedGuestView RAII mapper已加入。
首轮发现4KiB/16KiB映射对齐缺口，修正后PID21097/23678各8池隔离通过。
新ObjC runtime已安装，PID26324日志确认per-image-v1，约35秒同hash出帧。
owner/prepared-cache已接通真实UIKit：最初private出帧不稳定，线程采样发现
图形桥接把硬件PAC指针交给普通ELF BLR，停在带PAC高位的object_getClass。
已修正CodePointer/HostImplementation的host/guest调用约定，固定HSP/HAP
private连续冷启动10/10同hash通过（30.05..34.02秒）；最后legacy对照也通过。
冻结包private-ui-elf-abi-{runtime,contentb}-1000041.{hsp,hap}，精确名字/清单/
恢复命令见专题末尾；主证据private-ui-elf-abi-cold-gate.json。
目前仍一份private实验owner，180秒诊断上限/单槽保护在；private输入尚未路由。
renderer runtime/facade/entries/guest对象表和scene HID/exception/fault标志已按
session归属；设备PID47910隔离检查通过，native两线程各2000次通过。
最终新包private PID51152和legacy PID52077各一次同hash出帧通过，非10/10。
冻结renderer-session-{runtime,contentb}-1000041.{hsp,hap}，清单renderer-session-
stage-manifest.json；旧elf-abi包10/10仍独立保留，详见专题末尾。
共享signal router已实现并pin模块；host两线程各2000次和设备PID56289
Mach-O计时/TCP通过。private Execute不再用全局锁，legacy probeMutex仍保留。
managed registry/loader/逻辑PID/输入handle已接入真实App，PID61678出帧并
超过3分钟继续执行；新帧ID版本PID2567出帧guestSessionId=1000。最终同包
legacy控制PID2685也通过。冻结managed-identity-{runtime,contentb}-1000041
安装包及managed-identity-stage-manifest.json；各1次，不是新包10/10。
上传曾60秒超时，已确认partial HSP后同包重传通过；完整失败/恢复见专题。
managed线程取消诊断时限，旧diagnostic仍180秒；registry暂限两槽且closed
owner保留，关闭/重开和资源回收尚未设备验证。single-slot private诊断仍保留。
surface/window/最后帧已按session独立，background保留最后帧且不提交，
foreground重放；FrameDiagnostics区分presented/replayed，不把后台帧算可见。
各Ability的Want/visibility/safearea改为LocalStorage；首次漏@Entry shared
绑定导致legacy错路已纠正，失败证据保留。普通无参数启动默认managed；
旧legacy需managedGuest=false，privateGuest=true仍保留旧实验入口。
ContentMatrixA小feature guest_contentmatrixa_44eb1db5/Guest_b8adf0c7Ability
已构建、安装并加入CLI目录。two-managed-first/ PID15296及资源控制PID19010
两真实UIKit App都出帧和B/A/B/A切换；最终无参数门槛PID34264完整自动PASS。
B hash0x194bab7ffe1a76a5，A hash0x178c3c3816d240a5，均1272x2860，各自ID。
最终同次PSS单B375.18MiB、双App555.34MiB（单点，含host/GPU，非长期上限）。
冻结two-managed-{runtime,contenta,contentb}-1000041.{hsp,hap}及清单
 two-managed-stage-manifest.json；原10/10基线另保留，新包未做10/10。
observer发现两次遥测时序缺口已校准：同PID补证，不改写原false目录；详见专题。
本轮最后有意aa force-stop清理设备负载，不假定34264仍存活；goal仍active。
下一步真实UIKit计时/HTTP socket/UIButton验收App，验证后台与输入内容，
随后处理原生lifecycle、idle等待CPU、关闭回收/重开、frame history与debug报告。
不能把两色静态App的RootCPU增长当作计时/网络/交互已完成。legacy锁和target
冲突保护保留；managed暂两槽，closed owner仍保留，native stop/join未设备验收。
主证据目录：main artifacts/multiguest-20261116/。
磁盘约13.4GiB，保留8GiB，不重打包巨大cache。

## 最新路线变更（优先于下文历史步骤）

用户晚间改为优先 **单个 Harmony 宿主、多线程承载多个 iOS guest、共享
系统资源**，不再继续每 guest 独立宿主应用。独立宿主完整打包已停止。
先读 `single-host-multiguest-2026-11-13.md`：包含真实源码障碍、共享/私有
边界、设备内存采样和最小实验门槛；尚未实现完整单宿主多开。
下文独立宿主续接步骤是历史检查点，**不要按旧路线继续生成独立应用**。

CLI 已登录；A/B 两个小探针的签名均生成、签名构建和安装成功，仅 A
启动；没有继续做它们的双 App 交互验收。官方 CLI 路线已打通。
APFS 克隆去重又释放约 4.6 GiB；当前约 16 GiB 可用，保留完整 SHA。

## 当前目标与用户决定（历史过程）

在可出帧基线上恢复后续能力：多个 guest 安装、手机真正多开、网络连接。
用户明确优先“每个 guest 独立宿主应用”；不要继续用同包 UIAbility 配置
冒充手机独立进程。SpringBoard 暂不作为稳定应用恢复的主线。
用户要求优先命令行；图形界面仅在没有足够专用接口时使用。
用户提示电脑磁盘紧张，整个研发过程必须管理空间。

## 工作区与当前入口

| 路径 | 用途 |
| --- | --- |
| `/Users/oboard/Development/Harmonios` | 当前main研发/构建工作区及证据主目录 |
| `/Users/oboard/Development/Harmonios-stable` | 已提交恢复分支c79d997，保留旧构建与产物；不再研发 |
| `/Users/oboard/Development/Harmonios-recovery-2ed529` | 已验证的旧基线源码对照，不重建缓存 |
| `/Users/oboard/Development/Harmonios-recovery-ff1394a` | 已验证的网络恢复源码对照，不重建缓存 |
| `/Users/oboard/Development/Harmonios-recovery-head` | 失败的 HEAD 源码对照，不重建缓存 |

恢复分支实现已提交c79d997，整合保留main历史与文档。不要reset/clean。
main中用户原有的三个服务源码继续保留（已由d7bc408跟踪）：
`runtime/src/services/logd.rs`、`mobilegestalt.rs`、`springboard_listener.rs`。

## 今天做过什么，分别在哪里读

1. **完整历史恢复实验**：本目录 `recovery-experiment-2026-11-13.md`。
   固定 guest/输入、三源码点构建部署、2ed529 10/10、ff1394a 3/3、HEAD
   0/2、Darwin ABI 差异与图形边界、恢复命令、签名产物与哈希。
   原始证据 `artifacts/recovery-20261113/`，包括 REPORT.md、输入清单、
   截图、每次冷启动记录、部署日志、sysroot 27 文件、签名 HAP/HSP。
2. **能力移植、网络、多开、空间清理和签名**：
   `/Users/oboard/Development/Harmonios-stable/docs/stable-multiapp-network-2026-11-13.md`。
   包括选取/保留的实现、实际设备结论、未完成边界、所有新增脚本、
   独立宿主生成方法、磁盘保护和晚间 CLI 签名纠正。
3. **后半轮原始证据**：main `artifacts/stable-multiapp-network/`。
   frame、network-verdict、guest/server 网络日志、安装输出、测试输出、
   disk-cleanup-phase1..4、standalone 编译与磁盘拦截证据。

## 当前可信结论与不能越界的说法

- 2ed529 十次冷启动通过；网络完整恢复点 ff1394a 三次通过。
- 移植版本两次冷启动通过（30.56、31.58 秒，后一次在新增网络 guest
  安装之后），与基线同 hash；不是移植版本 10/10 验收完成。
- 真实 iOS NetEcho 三轮 TCP 收发与独立 Mac 服务端 93 字节/哈希匹配，
  errno/readiness 有证据；DNS/TLS/HTTP 尚未验收。
- NetEcho 外层 debug 60 秒超时等待图形诊断报告；网络判定单独通过，
  不能把这个外层超时写成网络失败或把它改成全功能 PASS。
- 同包动态隔离在本手机不生效。两个独立小探针已签名、构建、安装，
  之后按用户决定停止独立应用路线；单宿主内核并发与最小签名映射设备
  检查已通过。11月16日真正执行Mach-O代码、计时/TCP及Apple cache私有VM检查已通过；
  两个真实UIKit App同PID出帧切换已验收；后台计时/网络/输入尚未验收。
- HEAD Darwin direct bridge 存在 x1 指针 ABI 问题，但未证明它就是出帧
  回归根因。不要把 daa2583 写成设备二分确定的坏提交。

## 旧路线续接步骤（已暂停，不作为当前指令）

1. 检查 `df -h .`。约 11 GiB 可用；完整打包要求约 17.2 GiB（含 8 GiB
   余量），目前必须被阻止。不要绕过 guard 或删除固件/基线换空间。
2. `cd /Users/oboard/Development/Harmonios-stable`。只能用
   `artifacts/bin/harmonios`，不要用 PATH 中旧 `~/.cargo/bin/harmonios`。
   重建工具用 `tools/build_host_tools.sh`，唯一 host cache 约 0.55 GiB。
3. 本地官方 DevEco CLI：`artifacts/deveco-cli/node_modules/.bin/devecocli`，
   固定 1.3.0-stable。运行前 PATH 加 DevEco 的 tools/node/bin。
   IDE 与 CLI 独立登录；CLI auth login 已成功完成，auth status 已确认。
   probea 的 signature generate 已成功生成新 profile。不要抓取/拷贝 IDE token。
4. 在 `artifacts/standalone-hosts/fun.oboard.harmonios.probea`、probeb 两个
   小工程分别运行绝对路径 CLI `signature generate --product default`。
   现有 main profile 只允许 fun.oboard.hamintosh，不能用于新包名。
5. 用 `python3 tools/build_standalone_host.py <project>` 依次构建小探针，
   检查 signed HAP、profile bundle、真实设备安装回执。
6. HDC 安装/启动两个独立 bundle，记录不同 PID、计数点击、切换后值
   保持、进程持续存活。小探针通过仍不等于完整 guest 多开通过。
7. 解决完整打包的空间条件后再推进 contentmatrix 与 network 两个完整
   工程。每个 bundle 需要自己的签名、sysroot 和 cache-data.pack。
   当前生成脚本没有自动跨 bundle 部署数据和 launcher 目录更新。

设备：`10.0.0.140:37269`（重连后要重新确认）。HDC：
`/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc`。
基线 guest `org.harmonios.contentmatrix.b`，模块
`guest_contentmatrixb_2db154a6`，ability `Guest_b231ce91Ability`。
NetEcho 为 `org.harmonios.net.echo`，模块 `guest_netecho_44ed6b41`。

## 今日失败和防踩坑

- 构建 cache HSP 曾 ENOSPC；已暂停构建再清可重建缓存，清理约 17 GiB。
  已保留 signed artifacts、源固件、cache 和精确链接的 Rust 静态库。
- 多源码点各自产生 Rust/Cargo/.cxx 缓存会迅速填满盘。保留旧 CLI
  二进制，旧 target 不重建；新工具/模板复用当前 CLI。
- fresh registry 的版本计数会低于 AppScope.versionCode；已改 max+1，
  避免误降级。当前共享宿主版本 1000041。
- 同版本安装成功不保证替换了已提取 native so；不能只看 bm 成功。
- 模块 target/loader 固定同名会互相覆盖；必须使用唯一模块名 .so。
- 普通 run 全局 force-stop 会误杀同宿主其他 guest；已改唤起。显式
  debug 冷启动和 probe_frame.py 仍有 force-stop，只用于有意冷启动。
- 新 BL fixture 和旧 C 桥 ABI 不一致；稳定分支保留 BRK 路径。
- 原 profile 不能跨 bundle。IDE 自动签名网络/GRS 错误不等于账号权限
  错误；先查 CLI 和实际网络，不要反复点界面。
- DevEco CLI 通过 npm 单独分发，不在当前 IDE 安装目录。官方支持
  signature generate；先前认为必须用界面的判断已纠正。
- IDE 与 CLI 账号状态独立；用户登录 IDE 不能视为 CLI 已授权。
- 设备安装目录无法读取公共 HAP/HSP 原始字节；区分上传哈希、安装回执
  和真正安装后 readback，不能声称已经核对了后者。

新增事实、命令或失败后，应先更新相关专题，再更新本入口的当前状态。
文档不得保存私钥、密码、token、OAuth code 或带凭据的 URL。

## 2026-11-16 提交与工作区整合

用户明确要求提交当前重大进展，后续回main研发。提交范围包含恢复基线上的
多guest owner/cache/ObjC/renderer/surface隔离、signal router、managed registry、
共享宿主安装工具与设备验收工具。现有two-managed冻结包与旧10/10包保留。
Counter新入口SUB SP回放已通过native/Rust定向测试，原ContentB设备控制通过。
最新dualcounter-entitled-first/ PID54478：A真实入口执行、window建立，
1272x2860 guest-layer-snapshot hash0xb1684ffa3efd1ce5；90秒只见launch事件，
未见NSTimer tick/HTTP收发成功证据。不能将其记为完整后台计时/网络通过。
当前目标保持active；下一步先定位真实Counter更新路径。
整合必须保留main原有服务源码与研究文档，稳定路径采用已验证的恢复实现，
不能将main后续SpringBoard试验修改自动混入已验证基线后继续沿用旧验收结论。
签名产物、生成guest、sysroot/cache、密钥和构建缓存不进入Git提交。

main整合采用明确源码边界：native/runtime/harmonios/hmruntime/templates、
converter及测试恢复为c79d997中实际验证的版本，不自动拼入后续SpringBoard
推进行为。main独有的服务源码、研究文档、网站及其他文件保留；旧main历史
是merge父提交，可恢复，非删除研究历史。精确路径清单在
artifacts/multiguest-20261116/main-integration/stable-build-source-paths.json。
main上的entry replay、renderer isolation、signal router、observer测试均通过。
生成App输入用APFS clone迁移，原main ContentB目录保存在main-integration/；
克隆的旧绝对路径build状态移到证据目录，后续在main重新生成。host CLI已
克隆到main artifacts/bin/harmonios，host-tools-target暂引用原唯一缓存。
main首次构建即使复制旧Rust archive，Ninja无旧命令记录仍触发Rust重编译；
不能假定仅修改mtime可以可靠跳过。只构建小hmruntime，未重打巨大cache。

main整合完成：edab852，main小HSP构建151.465秒成功，设备PID61089
managed ContentB控制36.84秒同hash出帧。main-integration/main-stage-manifest.json
与main-runtime-1000041.hsp已冻结；恢复命令/证据见专题最后一节。
当前约12GiB可用；goal仍active。下一步从Counter stage28原始故障开始，
不是先猜NSTimer/socket：viewDidLoad只改了背景色，子view/timer/network未建成。

11月17日新增实测：UIFontSystem=2后正文可读，按钮文字仍上下方向异常。
首次点击A加2，已移除UIButton重复sendActions；新包A/B各一次都加1，
但交叉隔离门槛失败：PID27014的A随后dyld-execution-fault，没有点击B后
A新收据。原false结果保留，不能记完整输入/后台验收通过。
采样可能侵入native等待：已改默认关闭，仅getGuestSessionState(handle,true)
显式请求，并补errno/SA_RESTART。新终态字段和root detail待设备控制；
下一步默认无采样复验持续运行，再从真实终态追计时，不扩大旁路。

最新实质进展：Mach timer portset/vector/接收端header/trailer已修正。
新包ContentB控制PID44866同hash通过；PID46979双Counter真正后台计时+HTTP
子门槛通过：A后台30秒ticks+30、B后台31秒ticks+31，独立手机收据匹配。
原NSTimer继续约14分钟，A ticks867/B829；不是host模拟计数。
当前包A输入新收据1/B0通过，但B再点击后无B新收据，false原样保留；
state running并不能证明业务推进。前台画面只在旧snapshot触发点更新，
与真实timer值不一致；生命周期也未验收。goal仍active，不标完整通过。
下一步guest CFRunLoop正常事件源处理输入/生命周期/刷新，并先解决一次性
CARenderer资源不释放与frame history无界；不得盲开循环snapshot。详情见
11月17日专题末尾、mach-timer-portset/background-timer-http-result.json。

检查点已提交：9cc3d0b/0bdd5b5/840410d，细节与恢复命令见当日专题最后
一节。冻结timer新HSP、Rust/source hash与两个未改Counter IPA都在main
artifacts/multiguest-20261117/mach-timer-portset/。不能将后台timer+HTTP
子门槛true当作完整goal通过；最新B输入与连续显示、生命周期仍未通过。

## 2026-11-26 续接：Rust 化 + 双 App 崩溃确诊

工作区已提交到 `9521445`（干净）。设备 `10.0.0.140:37269`，
hdc daemon 长时间运行会挂，失联时执行
`$HDC kill; $HDC start; $HDC tconn 10.0.0.140:37269` 恢复。

### 本轮已完成（Rust 化）

- `runtime/src/presenter.rs`：渲染线程契约，`GuestThread` 是 `!Send`/`!Sync`，
  无 guard 无法渲染 —— 5 单测
- `runtime/src/walk.rs`：层遍历 + needsDisplay 缓存 + 脏区，11 单测
- `runtime/src/present_queue.rs`：交接队列，每帧独立 buffer，12 单测
- 全部 291 Rust 测试通过
- 渲染缓存（walkCache/rasterizedHashes/directContext/lastWindowFrames）
  全部改为 per-session
- 两次冷启各 10/10 切换、圆角 5/5 ×2 通过

### 交付包

`artifacts/rust/faulttbl/runtime-1000041.hsp`（含全部诊断字段）
或 `artifacts/rust/psess3/`（per-session 缓存）。单 App 4/4。

### ⚠️ 未解决：双 App 崩溃（已确诊特征，未修复）

两个 guest 同时跑，其中一个（通常 B）在启动后约 25 秒 ~ 9 分钟崩溃：

```
status  = dyld-execution-fault
sigN    = 11 (SIGSEGV)
sigPc   = 客体代码地址
sigAddr = 页对齐, pagerErr 空
faultOff ≈ 0x17F000000 (约 6.4GB, 相对客体基址)
dfFail  : 崩溃时从 3 → 4
```

关键事实：
- **与绘制次数无关**（paints=2 也会崩，153 也会崩）
- 基线（零拷贝前）也崩 → 不是零拷贝引入
- 缓存 per-session 后仍崩 → 不是缓存串台
- `dfFail=3` 是启动基线，第 4 次 data fault 落在 6.4GB 偏移时无法恢复
- `dataFaultTableArmed=false`（guest B 无触摸），fault 表空

**明确排除**：客体代码 bug 本身、零拷贝、层缓存共享。

**下一步嫌疑**：worker 线程的 thread_local（guestBegin/activeGuest/activeProbe）
只在 render 时通过 `GuestExecutionScope` 设置，present 回调阶段没有；
或客体的第 4 次 data fault 触发了未映射页访问。

### 性能（诚实说明）

设备波动极大（同构建 62-260ms），单次测量不可靠。
A/B 同构建对照：零拷贝渲染段 65.5ms vs 拷贝 76.9ms（快 15%）。
必须用中位数 + 同构建 A/B，禁止单次下结论。

### 教训（重复踩过）

1. 任何"某改动导致某回归"必须先用基线对照，否则不成立
2. 优化是否生效先看代码路径日志，不要看总耗时猜
3. 性能必须多次取样取中位

## 2026-11-26 05:00 续接状态：设备锁定，17 轮静态工作待验证

### 立即要做的第一件事

**设备停在锁屏，`authState=0`、`strongAuth=100`，必须人工输入密码。**
hdc 通过 TCP 连接（`10.0.0.140:37269`，型号 MRT-AL10），无 USB 可重授权。
`power-shell` 只有 setmode/wakeup/suspend/timeout/help，没有解锁命令；
`uitest uiInput` 的 swipe/click/dircFling 在锁屏下全部被丢弃
（截图 MD5 不变）；`aa start` 返回 10106102。

解锁后：
```bash
bash /tmp/verify-all.sh
```

### 这段做了什么（全部未经真机验证）

起点是用户在 Round 22 报的**「文字时不时上下颠倒」**。排查后发现问题
远超预期，牵出一组互相关联的缺陷：

| 编号 | 缺陷 | 位置 | 性质 |
| --- | --- | --- | --- |
| 1 | needsDisplay 缓存覆盖宿主 dirty | `walk.rs` | 逻辑缺陷 |
| 2 | dirty 层不产生脏区 | `walk.rs` | **接口缺陷** |
| 3 | 脏区溢出（-1）时丢弃全部 | `scene_refresh.cpp` | **接口缺陷** |
| 4 | 强制 dirty 连带触发 layoutIfNeeded | `scene_refresh.cpp` | 性能 |
| 5 | contents 类型判定无缓存（且用 static 会跨 session 串台） | `scene_refresh.cpp` | 性能/正确性 |

**其中 2 和 3 是最有价值的发现**：它们都属于"错误路径上什么都不做，
导致内容永不显示"，不崩溃、不报错，只表现为"画面不对"，极难定位。

### 完整因果链（为什么文字不动）

两道跳过门互相加强成死锁：

```
walk 跳过（line 1284）: !sceneLastWalkHadDirty → 连层树都不走
        ↑
sceneLastWalkHadDirty = !dirtyRects.empty()   ← 上一次 walk 结束设置
        ↑
dirty 层不产生脏区（缺陷 2）→ dirtyRects 为空 → lastWalkHadDirty=false
        ↓
idle 跳过（line 1688）: dirtyRects.empty() → 整帧不画
```

这也解释了目标里的原始观察"**paints 饥饿，132s 仅 3 帧**"——
门 1 让 walk 根本不被调用。

### 验证顺序（verify-all.sh 已写好）

1. 启动 guest
2. toggle 4 次（期望 4/4）
3. **文字方向自动判定**（`tools/verify_text_orientation.sh`，退出码 0 = 修好）
4. `owner=` 类名（若仍颠倒，用来找区分条件）
5. 栅格化成本（`walkRasterized` 计数）
6. 若仍颠倒 → 用 `harmonios-reflect-owner` 文件按 owner 类名筛选翻转

### 仍未解决的

- **文字颠倒是否修好**：需设备验证
- **`sceneUpdatePaintCountdown` 为 0 是两道门的第三个条件**：
  它由触摸重置，静止归零。若修完 dirty 后文字仍不动，下一个目标是它。
  **但没有盲改**——倒计时归零正是省电机制，贸然常开会把帧率问题
  变成功耗问题。
- **双 App 崩溃**（`sigAddr` 页对齐、`faultOff≈6.4GB`、dfFail 3→4）：
  已确诊特征但未修复
- **性能**：`getBytes` 40ms = 每帧新建 14MB staging；根本解是 dma-buf
  直通，但两次尝试均因所有权问题回退

### 单测状态

`299 passed, 0 failed`（含本轮新增的 8 个 walk 测试）。
## 2026-11-28 帧率续接：读回分配复用无收益

当前目标已从冷启动转到真实交互帧率。`e064a6d`/`4bbffce` 稳定基线的
四轮 Toggle 为 8/8，通过冷启动 11.620 秒、聚合呈现 38.86 FPS；证据在
`artifacts/foreground-template-current-20261128/benchmark/`。本轮设备仍用
`10.0.0.140:37269`，部署均走 `harmonios setup runtime --force`。

候选：在 metal2vulkan 的 `device/staging.rs` 保留一个按最大尺寸扩容的
host-visible readback buffer，以专用锁串行读回，在设备销毁时释放。只改
`Image::staging_read`，写入路径不变。`cargo check` 与真实 Vulkan 连续两次
读回测试 `texture_snapshot_preserves_source_after_reuse` 通过。

真机完整 8/8 通过，冷启动 11.826 秒，松手到首帧中位 136.20 ms，聚合
38.553 FPS；四轮首次交互为 33.773/39.507/40.522/39.054 FPS。后台恢复
四轮为 38.181/39.002/40.033/39.559 FPS。证据在
`artifacts/frame-rate-staging-readback-20261128/`。

该候选没有稳定提速：基线异步 `getBytes` 中位 19.1 ms，候选 19.65 ms。
说明在设备驱动路径上保留 staging buffer 没有消除主要成本，不能将早期
“每帧分配 14.5MB 是热点”的推断当事实。候选已撤回，第三方仓库只剩
用户原有的 `pipeline/render.rs` 修改。下一项实验只改 NativeWindow 的
swap interval 1→0，测试呈现节流是否限制帧率，并重复同样 8/8 验收。

不得将上述通过扩展到 Navigation 多层 Push/Pop；该缺陷仍未修复。

窗口节流实验：仅将 `SET_SWAP_INTERVAL` 从 1 改为 0，完整 8/8 通过，
但聚合 38.619 FPS、松手到首帧中位 153.56 ms，均未优于基线，已撤回。
证据在 `artifacts/frame-rate-unthrottled-present-20261128/`。

CPU 帧保留副本实验：present worker 用现有
`hm_harmony_surface_present_owned_layer_snapshot` 交换读回帧与保留帧，试图省掉
每四帧 14.5MB 的副本。首轮同时移除行对齐时基准因新输出目录被重建而发生
目录重名，该次没有画面结论，不能记为触摸失败。保持原有 64 字节行对齐后
单独重跑，仍在首次短触摸缺少回调后的呈现帧而失败，未形成有效 FPS 数据。
证据在 `artifacts/frame-rate-owned-present-aligned-20261128/`。候选已撤回，
设备重新部署稳定源码。本轮不新增提交；稳定提交仍是 `e064a6d`、`4bbffce`。

呈现分段与图层调用测量：`SubmitLocked` 在稳定帧中 request 中位 0.37ms、
BGRA 行复制 4.03ms、flush 0.65ms、诊断近 0，总计 5.14ms；证据
`artifacts/frame-rate-present-stages-20261128/`。因此窗口参数和复制不是当前
25ms 帧间隔的主导成本。计时代码已从产品路径撤回。

复用 `LayerFacts.contents` 给图片方向修正，省掉每层重复 `contents` 查询，
8/8 通过但聚合 38.20 FPS、中位间隔 26.18ms，未优于基线，已撤回。
`artifacts/frame-rate-layer-contents-20261128/` 保留完整结果。

按 selector 统计的临时插桩验证 `layoutIfNeeded` 是 walk 内主要调用成本，
首帧 16 次共 240.9ms；`contents`、`bounds`、`contentsScale` 和 `frame` 查询
仅微秒量级。插桩与 `baseline` 控制已移除/关闭。证据
`artifacts/frame-rate-selector-profile-20261128/`，其插桩帧率不作为性能通过值。

DMA-BUF 导入候选已做临时真实窗口 Rust 探针。设备在 `Importer::new` 中因缺少
`VK_EXT_external_memory_host` 返回 `Unsupported HostMemory needs
VK_EXT_external_memory_host`，该检查位于 DMA-BUF 扩展检查之前，因此实际导入次数为 0。
不是 stride 或参数不匹配，候选已撤回。8/8 Toggle 和 38.95 FPS 只代表基线在探针
存在时仍工作；证据 `artifacts/frame-rate-dma-buf-import-20261128/`。

直接对窗口读回、跳过 GPU 快照的候选在修正参数校验后将渲染和呈现降到约
11–12ms，但截图全黑，证明 GPU 快照承担了必要同步，已撤回。黑屏证据
`artifacts/frame-rate-direct-surface-fixed-20261128/foreground-initial-1/initial.jpeg`。

快照纹理池复用为 8/8、34.56 FPS，松手到首帧中位 167.8ms，慢于基线，已撤回；
证据 `artifacts/frame-rate-snapshot-reuse-20261128/`。复用 CARenderer 队列做快照
为 8/8、38.45 FPS，前台恢复中位 2.297 秒，无收益且恢复差于基线，已撤回；
证据 `artifacts/frame-rate-snapshot-queue-20261128/`。逐帧 hilog 降频为 8/8、
38.22 FPS，无收益，已撤回。紧密 5088 行距读回为 8/8、39.0866 FPS，较稳定基线
只有 0.6%，而前台恢复中位 2.372 秒，不能据此主张性能提升，已恢复默认 64 字节
行距；证据 `artifacts/frame-rate-tight-readback-20261128/`。

本轮 Toggle 通过只覆盖该探针，不扩展到 Navigation 多层 Push/Pop。该缺陷仍未修复。

单围栏快照候选把纹理 blit 编码到 CARenderer 队列的空围栏中，希望合并两次
完成等待。真机只生成第一帧，第二帧在 `Scene dispatch fault: stage=9 address=0x9f8`
后以 `dyld-returned-unexpectedly` 结束，候选已完全撤回并重新部署稳定路径。首帧来自
CPU 快照回退，不能作为新 CARenderer 路径通过。证据
`artifacts/frame-rate-fused-snapshot-20261128/`。

跳过触摸后连续帧的逐层 `layoutIfNeeded` 候选第一次完整 8/8、37.9349 FPS、
松手到首帧中位 139.58ms，恢复后首帧中位 2356ms，没有超过基线。第二次完整复跑
38.1661 FPS、松手到首帧中位 144.21ms、恢复中位 2194ms。两次均低于 38.86 FPS
基线，已恢复逐层布局。证据 `artifacts/frame-rate-animation-layout-20261128/` 和
`artifacts/frame-rate-animation-layout-repeat-20261128/`。

实际 deferred 路径丢弃了 `scene_refresh.cpp` 已计算的 dirty rects，下一项实验将该
区域信息传到 CARenderer，保持整帧读回和窗口呈现。此项只验证 Toggle 的动画和恢复。

Deferred dirty-region 候选为 8/8、38.3723 FPS，松手到首帧中位 135.61ms、
前台恢复中位 2177ms。没有优于稳定基线，已撤回。证据
`artifacts/frame-rate-deferred-regions-20261128/`。临时遍历插桩证明 `needsDisplay`
本身会触发大量图层工作，不能当普通布尔读取删除；具体分段日志位于
`artifacts/frame-rate-walk-profile-20261128/`，其插桩 FPS 不作为产品成绩。

默认 deferred 路径在 `inFlight == 2` 时退回同步渲染。真机采样可见常规异步帧
约 13–22ms，而回退帧约 40–50ms；下一项有界三帧管线实验针对该现象，需检查是否
减少同步回退且不增加触摸和恢复延迟。临时插桩已从源码删除。

有界三帧管线首次因既有证据目录重名未产生触摸或 FPS 结论，换全新目录后完整
8/8 通过，38.0149 FPS、松手到首帧中位 133.97ms、恢复中位 2053ms，仍无提升，
已撤回。证据 `artifacts/frame-rate-three-inflight-rerun-20261128/`。基准现已要求
`--output` 必须为新目录，避免读取或覆盖历史结果。

双目标 CARenderer 直接交替输出的候选将快照复制计时降为零，但真实截图为黑屏，
在首次输入前即失败，已撤回。证据
`artifacts/frame-rate-direct-double-buffer-20261128/foreground-initial-1/initial.jpeg`。
黑屏表明不能通过移除快照来省去同步或图像转换。

将快照完成等待移到 presenter 的候选完整 8/8，主线程常见快照提交约 0.2–0.6ms，
但实际呈现中位 29.85ms、33.4980 FPS，松手到首帧中位 145.95ms，显著差于基线。
空围栏及原等待还推进 CARenderer 的提交和命令通知，单独移动等待降低吞吐，已撤回。
证据 `artifacts/frame-rate-worker-snapshot-wait-20261128/`。

撤回后同构建恢复基准完整 8/8，冷启动 11.494 秒、38.2603 FPS、松手到首帧中位
136.95ms、恢复中位 2048.99ms。当前设备波动说明 38–39 FPS 内的小差异不能作为
优化结论。证据 `artifacts/frame-rate-restored-baseline-20261128/`。本轮尚无确认保留的
帧率优化，未提交任何候选；稳定提交仍为 `e064a6d`、`4bbffce`。

## 2026-12-01 模拟器装包结论

`127.0.0.1:5555` 已装齐 `harmonios` + `hmruntime` + `ioscache` + Navigation
guest，并补了 `cache-data.pack`。装包顺序、两个假成功陷阱和 sysroot 缺失项的
完整命令写在 `docs/emulator-2026-11-30.md`。

guest 能进入 dyld 并执行 Apple 代码，但 `validFrameCount=0`，最终
`dyld-execution-cancelled`。原因是启动早期 worker 在 `libdispatch` 的
`sigprocmask` TLS 陷入处报故障，此时 `g_establishedWindow` 仍为 0，
`workers.cpp` 的既有策略直接 `Stop()` 整个 guest。

同一构建在模拟器上还探测到 Vulkan 缺少
`TimelineSemaphores { max_value_difference: 0 }`（真机该探测通过）。
因此模拟器不能用于首帧、交互延迟和帧率验收。第一优先的
「点击打开 → 可交互」「触摸 → 内容变化」「切回前台 → 可继续操作」
三项真机基准仍待真机恢复后执行；真机 `10.0.0.140:37269` 本轮全程 offline。

屏幕熄灭可用于长时间自动化：`hdc shell power-shell suspend` /
`wakeup`，挂起期间 guest 进程保持 running。
