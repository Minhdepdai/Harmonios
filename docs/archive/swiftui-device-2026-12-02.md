# 2026-12-02 SwiftUI 小样与深浅色真机复验

设备为 HDC 上的 MRT-AL10。用户已解锁，复用设备上已装的 iOS
共享缓存。证据在 `artifacts/swiftui-device-20261202.g6Chni/`，所有截图均由真机
`snapshot_display` 获取。

## 构建和安装

```sh
out=$(mktemp -d artifacts/swiftui-device-20261202.XXXXXX)
python3 probes/SwiftUIDailyUse/build.py --output "$out/ipa"
artifacts/bin/harmonios install "$out/ipa/SwiftUIControlsDemo.ipa" \
  --device 10.0.0.140:37269 --output "$out/controls" --launch
artifacts/bin/harmonios install "$out/ipa/SwiftUINotesDemo.ipa" \
  --device 10.0.0.140:37269 --output "$out/notes" --launch
```

首次从 PATH 调用 `harmonios` 命中旧版 CLI，报
`missing template placeholder __HM_MODULE_NAME__`。仓库内的
`artifacts/bin/harmonios` 与当前模板匹配，重试取得签名和安装回执。
工具分开记录安装、Ability 启动回执和 guest 首帧，三项需分别核验。

## 基线

- Controls Demo 安装及首帧通过，收集报告为 `running`、signal 0。
  真机按钮点击后由 `Count: 0` 变为 `Count: 1`。
  一次点击开关收到 HDC `No Error`，两次截图仍为 `Highlight off`。
- Notes Demo 安装及打开回执通过。初次运行未取得 Notes 可见页面，
  之后另一部署占用 CLI 锁，未取得基线 guest 终态报告。
- 真机控制中心的深色模式开启，基线 Controls 用户界面仍为浅色。
  增加 `@Environment(\.colorScheme)` 文案用于复验，因为宿主状态栏和
  iOS 窗口像素属于两条不同路径。

## 外观候选

第一轮把 HarmonyOS 当前 `colorMode` 和后续配置变更通过会话转给
客体主线程，调用 UIWindow 的外观 setter。真机日志记录收到枚举 2，
但样例仍显示 `Light appearance`。
第二轮改为在场景连接前写 UIWindowScene 的 trait override。冷启动与
同 PID 的深 → 浅 → 深设置变化都进入 setter（2 → 1 → 2），SwiftUI
仍显示浅色。两轮日志分别在 `appearance-runtime.log` 与
`appearance-scene-live.log`。试验控制中心悬在全屏 guest 上时，深色
模式图块的位置较桌面上方移，坐标需按当前面板截图复核。

第三轮在场景连接前写 FrontBoard scene settings，Controls 冷启动
真机看到黑底与 `Dark appearance`。前台切换时复用
`FBSScene.updateSettings:` 会触发 `!_callout_coalesceUpdates`
断言。将调用从绘制观察器移到 scene event source 仍复现。
两轮证据分别是 `appearance-live-state.json` 和
`appearance-event-live-state.json`，故障地址映射至
`-[FBSScene _callOutQueue_maybeCoalesceClientSettingsUpdates:].cold.1`。
该失效保留最后一帧，之后点按钮和开关均无效。恢复使用冷启动
FrontBoard settings；运行中使用 UIKit 的应用与显示器外观路径，
并在 guest 事件线程中刷新窗口 traits。

采用应用与显示器更新的第一版，真机冷开浅色显示正常，
随后切到深色时 UIKit 应用与显示器读回均为 2，guest 仍为
`running`、signal 0，画面仍显示浅色。该组证据为
`controls-screen-to-dark.jpeg` 与 `screen-hot-state.json`。
后续再单独核对 UIWindow 与根视图 traits。

## 输入与启动迭代

- Controls 恢复后的原生滑块版本，`controls-screen-count.jpeg`
  显示按钮将计数从 0 增至 1；点滑块、拖滑块、点标签均未改变
  `Highlight off`。HDC 和宿主都确认动作已经送入输入路径，
  UIKit 命中诊断显示根 `_UIHostingView`。本样例改为 SwiftUI
  的按钮样式 Toggle，原生滑块继续保留为兼容性缺口。
- NavigationStack 版本的 Notes 已进应用入口，25 秒内零有效帧，
  采样时主线程在 `CFRunLoopServiceMachPort`，不能仅凭该栈
  确定卡住原因。去掉 NavigationStack 后，同一输入与存储逻辑真机
  约 7.4 秒出首帧，截图显示 `Dark appearance`。点击文本框及
  注入 `TrailNote` 后仍为占位符，键盘画面和文字写入均未通过。
  由于没有录入成功，本轮没有宣称保存或冷重开恢复通过。

## 12 月 3 日收尾

另一次热更新补齐 UIKit traits 更新调用，运行中收到浅色时
UIScreen 与 UIWindow 都读回 1，根视图仍是 2。之后点击计数
仍由宿主收件，UIKit 却把触摸落到了 UIWindow；计数没有增加。
故撤掉运行中的 UIKit 外观修改。当前支持的是冷启动读取系统
设置，正在运行的客体继续使用当前外观。相关证据见
`final-appearance-live.log` 和 `live-traits-hit-test.log`。

最终只保留新版 Controls 与简化后的 Notes 模块，移除了本轮
生成的四个过期 demo 模块，卸载时保留数据。其他既有客体模块
仍在同一容器内。已安装的旧 guest HAP 若尚未使用当前模板，
需重新安装以传入启动时的系统外观。

安全版重装 runtime 后，Controls 浅色冷启显示 `Light appearance`。
点击 `Add one` 后计数为 1；同一次运行打开系统深色模式后，
客体仍保持浅色，计数可增加到 2，高亮可开启。结束进程后重开，
SwiftUI 显示 `Dark appearance`，复验计数 0 → 1、高亮 off → on → off
均通过。证据为 `verify-safe-controls.log`、`safe-light-start.jpeg`、
`safe-after-system-switch-count.jpeg`、`safe-dark-count.jpeg`、
`safe-dark-on.jpeg` 和 `safe-dark-off.jpeg`。

同一安全版中切到 Notes 后，真机确认深色首帧。切回 Controls
仍显示计数 1，再点击可增加到 2，设备最终停在深色 Controls。
证据为 `safe-notes-collect/`、`safe-controls-return.jpeg`、
`safe-controls-return-count.jpeg`。已恢复操作前的系统熄屏超时。

待补能力按本轮复现结果排序：

1. 原生 iOS 滑块的命中与状态更新。先复现视图层级和命中差异，再修
   容器；按钮样式 Toggle 仅用于保持小样可操作。
2. 文本框焦点、系统输入法和提交，再验证保存及冷重开恢复。
3. 热切换外观，要求同一运行中的客体内容变色，且切换后仍可点击。
4. NavigationStack 出帧与逐层返回，恢复独立导航样例验收。
