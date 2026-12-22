# 真机调试与排坑手册

沉淀自 iOS 27.3 适配、相机预览链路打通、安装器动态版本同步与 `IconServices` 性能优化的实战经验。开始深度排查前建议先过一遍本文档。

## 1. 原生动态 ObjC 调试器（`probe`）

零 JS、零 JIT，直接挂载到运行中的 guest 进程，适合快速验证类/方法是否存在、方法是否被实际调用以及读取实时对象状态：

```bash
# 注意参数是 --device <addr>，不是 -t
harmonios shell --device 10.0.0.140:37269 'probe ps cam'
harmonios shell --device 10.0.0.140:37269 'probe methods <pid> AVCaptureSession _handle'
harmonios shell --device 10.0.0.140:37269 'probe po <pid> "[0x<session> connections]"'
harmonios shell --device 10.0.0.140:37269 'probe po <pid> "[0x<layer> debugDescription]"'
harmonios shell --device 10.0.0.140:37269 'probe trace <pid> "-[Cls sel:]" -n 10'
harmonios shell --device 10.0.0.140:37269 'probe log -n 20'
harmonios shell --device 10.0.0.140:37269 'probe rm all'
```

- **排查顺序**：先 `methods` 确认 selector 存在 → 再 `trace` 确认是否真被调用（避免盲猜 hook 没生效）→ 再 `po` 读 `connections` / `sublayers` / `debugDescription`（如发现子层 `bounds=(0,0; 0,0)`、`contents=nil`）。
- **常见坑点**：
  - `timeout (3000ms): pid=X did not reach a guest syscall boundary` 表示目标进程空闲阻塞在 `mach_msg`/`kevent`，先在界面触发动作再重试，或改用 `sym`/`dump` 直读。
  - `probe po` 返回的对象指针若未 retain，后续可能被释放复用；**不要**把上一次 `po` 返回的临时对象指针直接传给下一次 `setContents:`。
  - 排查结束后记得 `probe rm all && probe clear`。

## 2. 构建、部署与版本校验陷阱

- **推荐部署路径**：改完 `hmruntime` / `harmonios` / `ohos-installer` 后，直接执行：
  ```bash
  ./ohos-installer/scripts/package_installer.sh --install <addr> --no-daemon
  ```
  会自动同步模板、重盖 `vCode` 并签名安装安装器。若单独推送 `templates/hmruntime-unsigned.hsp`，注意安装器**冷启动**时会跑 `ensure_templates()` 覆盖回去，必须热更新。
- **不要只靠 `bm dump | grep versionCode` 判断新 runtime 是否生效！**
  安装器会重盖 `hmruntime` 的 `versionCode` 以与 `ioscache`/`iossystm` 保持一致。**必须校验 `payloadSha256` 是否变化**：
  ```bash
  hdc -t <addr> shell "bm dump -n fun.oboard.harmonios | grep payloadSha256"
  ```
- **guest 相机插件是双份产物**：修改 `guest/camera/` 后，必须依次执行：
  ```bash
  ./scripts/build-camera.sh harmonios/src/main/resources/rawfile/ISP.mediacapture
  tools/converter/target/release/harmonios build-dylib-elf \
    harmonios/src/main/resources/rawfile/ISP.mediacapture \
    libhm_sys_isp_mediacapture.so \
    hmruntime/libs/arm64-v8a/libhm_sys_isp_mediacapture.so
  ```
  `vpm_simulator.cpp` 实际加载的是 `libhm_sys_isp_mediacapture.so`（不能用 `pack-macho`）。
- **常用 Ability 名称**：果易通主模拟器为 `fun.oboard.harmonios` / `HarmoniosAbility`；安装器为 `fun.oboard.harmonios.installer` / `InstallerAbility`。

## 3. `hilog`、`sigsetjmp` 与性能指标

- **防丢日志**：排查高频 INFO 日志（如相机/动画/kit 安装）前，先关闭按进程流控并扩大缓冲：
  ```bash
  hdc -t <addr> shell "hilog -Q pidoff; hilog -G 16M"
  ```
- **`scene_guard.cpp` 异常隔离**：若某进程缺失 `Registered shared Vulkan MTLDevice for pid=...` 或后续的 `Installed Audio/OpenGL/Net`，立刻查该进程主线程 `tid` 是否打印了 `ProbeSignal entry: signo=... activeProbe=0x...`。外层 `sigsetjmp` 会静默跳过整块后续 kit 安装，**关键初始化（如 Metal 注册）必须用独立内层 `sigsetjmp` 隔离**。
- **`SimFps1s` 指标速查**：
  - `anim=<frames>/<fps>fps`：动画窗口真实帧率。
  - `dtUs(p50/p95/p99)`：帧间隔（120Hz 理想 `p50≈8312us`）。
  - `bbMs(e/encRust d n c s r)`：`backboardd` Metal 编码耗时（`e`=encode 总/Rust，`d`=draw，`n`=endEncoding，`c`=commit，`s`=setState，`r`=resource）。
  - `sw=fence/sched/acq`：swapchain 等待耗时（us）。
  - 测 SpringBoard 翻页 FPS 前先回到 Home 并确认后台无相机预览持续推帧，以免污染基线。
- **磁盘/内存误报排查**：出现 `Level-1 backing pwrite failed errno=28` 时先用 `hdc shell "df -h /data"` 确认真实剩余空间并清理 `/data/local/tmp/*.jpeg`；大概率是启动并发期的瞬时 memfd/pager 压力。

## 4. 跨 iOS 版本适配清单（如 27.0 → 27.3）

1. **禁止硬编码固件版本或无门控偏移**：
   - 缓存/ObjC 偏移必须校验 cache UUID（如 `kRef270CacheUuid`），不匹配时回退动态 `_dlsym` 或结构体布局自动探测（如 `IOMobileFramebuffer` `SwapEnd` 的 `0x98..0xac` vs `0xd8..0xec`）。
   - 安装器不得写死版本显示，必须动态读取 `ios-root/System/Library/Caches/harmonios/identity`（缺失时回退 `System/Library/CoreServices/SystemVersion.plist`）。
2. **重装新固件必查 4 项**：
   - `cache-info.json` 的 primary UUID 与 `libhm_iosboot.so` 内 `dyld`/`libobjc-trampolines.dylib` 的 `minos/sdk` 是否与目标固件一致。
   - 是否有关键系统 daemon（如 `liveactivitiesd`、`donotdisturbd`）被 `fg-reserved` 推迟，导致 `SpringBoard` `SimXpcWait >= 3s` 死锁。
   - `darwin_dispatch.cpp` 的 `simMetalRegisterPending` 触发条件是否覆盖 `isUserAppProc`、`isIconServicesProc` 等（遗漏会导致 `Camera.app` 跳过 `AudioKit` 绑定、`iconservicesagent` 跳过 `DisableIconServicesGlassInGuest()`/`staticIcons=1` 进而拖慢启动与翻页帧率）。
   - `AVCaptureSession.plist` 等运行期配置是否被重装重置为原始 Apple plist。

## 5. 跨进程状态、权限与提交纪律

- **跨进程共享状态**：通过 guest 文件共享的状态（如 `/tmp/hm_cam_slot`，真实路径 `ios-root/private/var/tmp/hm_cam_slot`）必须**原子写入**（写 `.tmp` 后 `rename`），并在实际产帧/生效路径上持续校准，不能只在初始化时写一次。
- **重装后权限重置**：卸载重装 `fun.oboard.harmonios` 后，鸿蒙侧相机/麦克风权限会恢复关闭，需在系统设置重新授权并确认 `Camera permission updated -> 1`。
- **操作边界**：模拟器内部 UI **只能**用 `harmonios shell`（`input tap`/`input swipe`/`open`/`input keyevent HOME`）；鸿蒙宿主机设置或安装器 UI 才允许用 `hdc shell uinput`。
- **安全与提交流程**：
  - 提交前必看 `git status`，严禁提交 `harmonios/src/main/resources/rawfile/sysroot/`、`probes/`、`target/`、`.DS_Store`、签名证书（`.p12`/`.cer`/`.p7b`）、私钥、固件镜像或第三方闭源 IPA。
  - 调试收尾推荐**两次提交**：先提交已真机验证的可回滚版本，再清理临时 swizzle、死函数与噪音日志并重编验证后提交第二次。
  - 避免在对话/日志中直接贴出大段原始反汇编或 hex dump（容易误触发安全过滤）。
