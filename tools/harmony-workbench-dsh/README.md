# 鸿蒙设备工作台（DSH 插件）

在 DeepSeek Harness 左侧栏添加“鸿蒙工作台”入口，打开后以**模拟器风格的可缩放浮窗**显示：

- 默认只显示手机画面和底部控制条，画面外框按设备实际尺寸比例绘制（默认 19.5:9，收到画面尺寸后自动校正）：点击/滑动、返回、主页、音量、电源、文本输入和截图保存。
- 顶部紧凑标题栏：设备选择、刷新、应用列表开关、重置位置、收起窗口。
- 应用列表收进左侧抽屉：真实应用列表、搜索、用户应用/全部应用筛选、应用详情和启动。
- Host：通过 `hdc`、`bm` 和 `aa` 读取设备及应用信息；同一个服务同时供 UI 与 `harmony_workbench` Agent 工具调用。

浮窗顶部标题栏是拖拽手柄（按住标题空白处即可移动，输入框和按钮仍可正常点击）；
窗口四边和四角都可调大小，最小 360×460。默认位置避开左上角，拖动范围保留左上角
一小块安全区，因此 DeepSeek 菜单图标始终可见；标题栏“重置位置”可恢复默认尺寸和位置，
“×”收起窗口，左侧栏入口可再次打开。

## 运行要求

1. 华为设备已开启开发者模式和 USB 调试，或已通过 `hdc tconn` 连接；`hdc list targets` 能看到设备。
2. `hdc` 在 PATH 中，或可通过 `DEVECO_SDK_HOME` / 常见 DevEco Studio 安装位置找到。也可在插件配置中设置 `hdcPath`。
3. 不需要 Java、不需要 scrcpy jar、不需要 H.264 解码器，也不需要其他插件。

**本插件不依赖 `@nszzj/dsh-scrcpy-core` 或 `@nszzj/dsh-hos-scrcpy`，也不需要 Java。**
画面来自设备 `snapshot_display` 的 JPEG 帧，经 `/harmony-workbench/rpc` 轮询渲染；
点击、滑动、按键和文本输入由 `hdc uitest uiInput` 注入。这两个插件可以停用或卸载；
停用后 `scrcpy_*` Agent 工具也会随之消失，工作台内的画面与控制不受影响。

画面刷新约 1 帧/秒（`snapshot_display` + `file recv` 各约 0.5 秒），适合查看与偶尔操作，
不是实时视频。

应用枚举和启动不依赖投屏，即使未连接画面也可使用。应用名称来自设备上的 `bm dump -n <包名> -l`，并非内置模拟数据。

## 用户应用图标缓存

用户应用图标使用设备 `bm dump` 返回的 `appIdentifier`，通过 [AppGallery](https://appgallery.huawei.com/) 公开详情接口按包名匹配真实图标。零售机上的 HAP 位于系统保护目录，插件不会要求 root，也不会把截图裁剪冒充原始图标。

- 图片由 Pillow 统一转换为最长边 144px 的 WebP。
- 缓存目录：`$DSH_HOME/cache/harmony-workbench/icons/`（未设置 `$DSH_HOME` 时为 `~/.dsh/cache/harmony-workbench/icons/`）。
- 缓存键和文件名均为 `<包名>.webp`，不包含设备序列号。
- 有效期 1 小时；过期后自动刷新，刷新失败时可继续使用旧缓存。
- 图标按需拉取，同包请求去重，最多同时刷新两个；没有可用图标时显示应用名首字母。

## 非默认 hdc 端口兼容

插件优先使用自带的 `hdc-compat.js`：它把 `8710` 映射到 `HDC_SERVER_PORT`，
再转交给真实 `hdc`。若显式配置 `hdcPath`，则以配置为准。

## 开发检查

```bash
npm test
npm run check
```
