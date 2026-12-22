# 开发续接与研发记录

开始工作前先读 `docs/development-state.md`，再读其中指向的当日实验记录。
用户要求操作、失败、验证证据和正确恢复方法持续写入文档，防止重复踩坑。
不要把未验证的能力写成已完成。优先命令行；注意文档中的空间保护与工作区。

# 核心开发工作流与工具

1. **开发状态（`docs/development-state.md`）**
   用于持续追踪开发进度、真机验证证据（机型、版本号、FPS/PSS/VMA 数据）、根因分析与已踩坑点。完成验证或定位新问题后，应将结果与恢复方法记录到该文件顶部。

2. **真机调试与排坑手册（`docs/debugging-playbook.md`）**
   沉淀了原生 `probe` 动态 ObjC 调试用法、`payloadSha256` 部署校验、`ISP.mediacapture`/`.so` 双产物构建、`hilog -Q pidoff`、`scene_guard.cpp` 内层 `sigsetjmp` 隔离、`SimFps1s` 解读、跨 iOS 版本适配清单与提交纪律。遇到启动卡顿、图标慢、相机黑屏或跨版本回归时优先查阅。

3. **`tools/converter`（`harmonios` CLI）**
   电脑端用于果易通（Harmonios）调试、IPA/IPSW 检查与转换、应用安装、真机部署以及操控果易通的工具。常用子命令包括 `inspect`、`convert`、`prepare-ipa`、`install`、`run`、`debug`、`run-device` 与交互式虚拟 PTY `harmonios shell`（支持 `open`、`simctl`、`input`、`log`、`wm`、`launchctl`、`vmmap`、`probe` 等）。
   - **强制约束：操控 iOS 模拟器内部界面（点击、滑动、长按、打开应用等）必须使用 `harmonios shell`（如 `input tap` / `input swipe` / `open` / `simctl` / `input keyevent HOME`），禁止使用宿主侧 `hdc shell uitest uiInput` 操作模拟器画面，以免误点到鸿蒙宿主机的 UI 元素。（鸿蒙宿主机设置/安装器 UI 可使用 `hdc shell uinput`。）**
   - **`harmonios shell` 传参使用 `--device <addr>`（非 `-t`）。**

4. **`tools/inspector`（Harmonios DeviceHub）**
   用于监测果易通运行中的性能指标、CPU profiler、帧率（FPS）、内存/PSS/GPU 与控制台日志的桌面端工具。最重要的是它内置了**可触摸交互的鸿蒙屏幕镜像**（支持点击、滑动、长按、Home/App Switcher/Spotlight 快捷操作、截图与紧凑悬浮窗模式），方便开发者直接复现问题与调试。

5. **「Swarm It」开源协作、跨版本与多机型兼容约束**
   - 开源计划优先级：兼容性与性能（图形 / CPU / 内存）为首要目标，其次是适配更多 HarmonyOS 6.0+ 机型。
   - 不同鸿蒙设备的 CPU 指令集与 GPU Vulkan 特性存在差异：允许为较新 GPU 启用受支持的 Vulkan 新特性提升性能，但**必须通过能力探测与开关门控确保老机型兼容性**。
   - 严禁硬编码 iOS 版本号或无 UUID 门控的 `dyld_shared_cache` 偏移；安装器须动态读取真机 `ios-root` 元数据。
   - 判断新 `hmruntime.hsp` 是否真机生效必须比对 `bm dump` 的 `payloadSha256`（勿只看 `versionCode`）。
   - 调试收尾建议先提交已验证快照，再清理临时诊断 hook/噪音日志并重编验证后二次提交。
   - 严禁提交签名证书（`.p12` / `.cer` / `.p7b`）、私钥、Apple 专有固件镜像、原始 `sysroot/`/`probes/`/`target/` 或第三方闭源 IPA 文件。

# Commit Message

Use `<type>(<scope>): <subject>`; type is feat, fix, docs, style,
refactor, test or chore. Scope may be empty. Start the subject with a
verb and keep its line to 50 characters. Wrap the body at 72 characters;
explain why the change is needed, how it works and any side effects.
