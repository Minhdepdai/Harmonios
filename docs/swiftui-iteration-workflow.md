# SwiftUI 工具链与可复现迭代流程

更新时间：2026-11-01。本文记录当前实际使用的 Rust/Native 工具链、真机迭代顺序、证据要求和清理边界。旧文档中的 Python 命令仅作历史参考；新工作不要恢复 `tools/hello-world-cache-pages.json` 或旧 Python 启动链。

## 1. 当前状态与验收边界

已完成并保留：

- scene 0–3 的真实 CoreAnimation/Metal/Vulkan 回归。
- 原 App 入口见证、scene/window 建立、保守的有效帧诊断，以及可重复的白色默认层。
- 真机日志中出现 `HarmoniosSwiftUI Color.red onAppear`。
- `mach_init` 后 `mach_task_self=0x103`。
- 本地 Mach/port-set/workloop/dispatch-manager、MIG 和 frame diagnostic 回归。

尚未完成：

- **真实 `Color.red` 首帧、红→蓝第二帧、Text/Gallery、触摸、安全区和完整性能验收。**
- 当前白块不是 SwiftUI 内容；`redPixels=0`、`bluePixels=0`。
- `remoteContextWithOptions:` 仍返回 nil，`CARenderServerGetServerPort` 返回 0；直接 bootstrap lookup 返回 `0x20`，说明 bootstrap XPC connection 尚未正确建立。
- `onAppear` 不等于渲染成功，scene 0–3 通过也不等于 SwiftUI 集成完成。

关键恢复点：`c79b68a`（白块基线）、`fe85a0c`（CARenderServer 名称与 XPC 207）、`cfbc12c`（Darwin 初始化及清理后的稳定点）。只撤销未验证实验，不要用全仓 reset 覆盖其他工作。

## 2. 工具与输入

需要 macOS/Xcode（iOS SDK）、DevEco Studio/Hvigor、Rust/Cargo，以及可通过 HDC 访问的 HarmonyOS ARM64 设备。当前设备地址是 `10.0.0.140:37269`。

签名材料只从本机读取，不进入 Git。IPA 构建使用本机证书和 provisioning profile，可用 `CODE_SIGN_IDENTITY` 与 `PROVISIONING_PROFILE` 覆盖。不要提交私钥、证书导出物或生成的 entitlements。

必须保留的本地输入/产物：

- `ioscache/build/`：当前签名 cache HSP 构建树。
- `artifacts/ios27-aot/`：package、执行页、AOT ELF 和已验证审计基线。增量指令 patch 依赖它，不能删除。
- `artifacts/ios27-data/cache-data.pack`：非执行 cache 数据。
- `harmonios/build/`：当前签名 HAP。
- `probes/SwiftUIMinimal/artifact/`：各探针 IPA。
- `artifacts/mac-swiftui-dispatch-regression.json`、scene 0–3 证据及关键 SwiftUI 真机证据。

当前完整原始 dyld cache 分卷不齐全时，只允许基于已验证 package 做**定点增量 patch**。此时 `libsystem-shim.json` 的 `fullSourceReaudit=false` 是准确状态，不能声称重新完成全量源码审计。完整派生仍需要原始 cache，不依赖 `hello-world-cache-pages.json`。

## 3. 构建最小探针

```sh
./probes/SwiftUIMinimal/build.swift red
# 后续变体：update / appear-blue / text / runloop-stop
```

`red` 用于首帧，`update` 用于主队列定时红→蓝，`text` 只在红色内容路径成立后使用。`runloop-stop` 只用于调度诊断，不能用于首帧或连续运行验收。

重建并安装当前 CLI：

```sh
CARGO_TARGET_DIR=/tmp/harmonios-converter-install \
  cargo install --path tools/converter --locked
rm -rf /tmp/harmonios-converter-install
/Users/oboard/.cargo/bin/harmonios --help
```

为明确选择某个 IPA，先执行 `harmonios install <IPA> --no-launch` 准备目标，再运行 `run-device`。不要仅凭目录中 IPA 的时间戳猜测当前目标。

## 4. 每轮的标准顺序

1. **先跑 Mac/主机回归**，避免把已有图形或 Darwin 能力改坏。
2. **只改一个可验证问题**，保留上一稳定点。
3. 构建 HAP/HSP 并在指定设备运行：

   ```sh
   /Users/oboard/.cargo/bin/harmonios run-device \
     --device 10.0.0.140:37269 \
     --no-clean \
     --ability HarmoniosSpecifiedAbility \
     --timeout 90 \
     --output artifacts/<run-name>
   ```

4. 检查 `device-compat-report.json`、必要的 hilog 和截图。报告中的 watchdog timeout 与 fault、scene、frame 状态分开判断。
5. 只有形成可复现结果才提交；未验证 resume、内存写入、伪 scene、伪像素不进入稳定提交。

仅当 `tools/cache-demand-overrides.json` 的执行指令 patch 改变时使用 `--force-cache-hsp`。该选项现在会触发实际 AOT 更新，而不只是重新安装。普通 native/runtime 修改不要重传整个 HSP。

HDC 离线时先恢复连接：

```sh
hdc start -r
hdc tconn 10.0.0.140:37269
hdc -t 10.0.0.140:37269 shell echo connected
```

## 5. 回归测试

提交前至少运行：

```sh
cargo test --manifest-path runtime/Cargo.toml --lib
cargo test --manifest-path tools/converter/Cargo.toml
cargo test --manifest-path tools/converter/Cargo.toml --test renderer
git diff --check
```

图形 scene 回归使用同一个 CLI：

```sh
cargo run --manifest-path tools/converter/Cargo.toml -- render-probe
cargo run --manifest-path tools/converter/Cargo.toml -- render-probe 1
cargo run --manifest-path tools/converter/Cargo.toml -- render-probe 2
cargo run --manifest-path tools/converter/Cargo.toml -- render-probe 3
```

scene 0 不传参数；scene 1–3 分别传 1/2/3。scene 3 的字体必须实际存在。保留输出到 `artifacts/mac-swiftui-dispatch-regression.json`，但不得用它替代 SwiftUI 验收。

符号化必须使用该轮 cache 和实际 runtime base：

```sh
/Users/oboard/.cargo/bin/harmonios cache-address \
  ioscache/build/default/intermediates/stripped_native_libs/default/arm64-v8a/libhm_ioscache.so \
  <address> --runtime-base <base>
```

## 6. SwiftUI 验收层级

按顺序验收，不能跳级：

1. dyld 与原 App 入口确实执行。
2. scene/window 和主队列生命周期成立。
3. 产生真实、非透明、非黑的首帧，并确认其内容属于 SwiftUI。
4. 不重启进程，产生内容不同的第二帧。
5. 通过真实主队列更新完成高覆盖率红→蓝。
6. 加入 `Text("鸿蒙")`，再恢复 Gallery。
7. 最后验证真实触摸、safe area、连续运行和性能。

每帧记录保留 provenance、尺寸、stride、hash、非黑/非透明像素、红蓝像素。排除测试像素、透明帧、局部光栅化、默认白层、padding-only hash 变化及稀疏噪声。`secondFrameVerified` 只表示第二个有效帧，**不自动等于内容更新**。

当前停在第 3 层：白块与 `onAppear` 可复现，但真实红色内容未进入 layer。下一项是 bootstrap XPC connection 初始化，不再增加颜色或窗口层面的猜测。

## 7. 清理规则

只清理明确可再生的缓存，且先核对路径：

```sh
rm -rf runtime/target tools/converter/target harmonios/.cxx
```

这些目录会在下次 Cargo/CMake 构建时重建。不要用 `git clean -fdx`，不要删除 `ioscache/build`、`artifacts/ios27-aot`、`artifacts/ios27-data`、IPA、签名 HAP/HSP 或关键证据。失败的实验 run 可按需删除，但白块、Mac 回归和当前故障定位证据应保留。

工作区中的未验证源码实验应使用定点恢复，例如：

```sh
git restore --source=cfbc12c -- native/platform/execution_probe.cpp \
  tools/cache-demand-overrides.json
```

最后确认 `git status --short --branch`，确保只有预期的新文档或当前任务修改。每个有效里程碑单独提交，便于恢复和二分定位。
