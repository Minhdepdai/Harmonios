# 鸿蒙设备工作台（DSH 插件）

在 DeepSeek Harness 左侧栏添加“鸿蒙工作台”入口，将应用管理与真机操作放到同一个双栏页面：

- 左侧：真实应用列表、应用搜索、用户应用/全部应用筛选、应用详情和启动。
- 右侧：实时 scrcpy 画面，支持鼠标点击与滑动、返回、主页、音量、电源、文本输入和截图保存。
- Host：通过 `hdc`、`bm` 和 `aa` 读取设备及应用信息；同一个服务同时供 UI 与 `harmony_workbench` Agent 工具调用。

## 运行要求

1. 华为设备已开启开发者模式和 USB 调试，或已通过 `hdc tconn` 连接；`hdc list targets` 能看到设备。
2. 已安装 `@nszzj/dsh-scrcpy-core` 和 `@nszzj/dsh-hos-scrcpy`，用于实时画面和触摸控制。
3. `hdc` 在 PATH 中，或可通过 `DEVECO_SDK_HOME` / 常见 DevEco Studio 安装位置找到。也可在插件配置中设置 `hdcPath`。
4. 投屏 Provider 所需的 Java 8+ 环境已就绪。

应用枚举和启动不依赖投屏，即使未连接画面也可使用。应用名称来自设备上的 `bm dump -n <包名> -l`，并非内置模拟数据。

## 用户应用图标缓存

用户应用图标使用设备 `bm dump` 返回的 `appIdentifier`，通过 [AppGallery](https://appgallery.huawei.com/) 公开详情接口按包名匹配真实图标。零售机上的 HAP 位于系统保护目录，插件不会要求 root，也不会把截图裁剪冒充原始图标。

- 图片由 Pillow 统一转换为最长边 144px 的 WebP。
- 缓存目录：`$DSH_HOME/cache/harmony-workbench/icons/`（未设置 `$DSH_HOME` 时为 `~/.dsh/cache/harmony-workbench/icons/`）。
- 缓存键和文件名均为 `<包名>.webp`，不包含设备序列号。
- 有效期 1 小时；过期后自动刷新，刷新失败时可继续使用旧缓存。
- 图标按需拉取，同包请求去重，最多同时刷新两个；没有可用图标时显示应用名首字母。

## 非默认 hdc 端口兼容

HOScrcpy 1.0.18 SDK 默认访问 `127.0.0.1:8710`，但 DevEco Studio 可能通过 `HDC_SERVER_PORT` 使用其他端口（例如 `7035`）。包内的 `hdc-compat.js` 只把 SDK 请求中的默认端口映射到 `HDC_SERVER_PORT`，所有设备命令仍由真实 `hdc` 执行。

在这类环境中，把鸿蒙 Provider 的“连接设置 → hdc 路径”设为本目录下的 `hdc-compat.js`。当前设备已完成这项配置，并实测收到真实视频帧。若移动了插件目录，需要同步更新该路径。

## 开发检查

```bash
npm test
npm run check
```

本包为本地 ESM bundle，无第三方 npm 运行依赖。视频解码器由已安装的 scrcpy core 提供；页面不复制或另行分发 JMuxer。
