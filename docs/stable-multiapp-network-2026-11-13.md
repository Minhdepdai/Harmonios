# 手机多 guest 与网络恢复（2026-11-13）

当前工作分支 `codex/recover-multiapp-network`，工作区
`/Users/oboard/Development/Harmonios-stable`，基于已出帧的 `ff1394a`。

## 已验证结果

- 选取后续动态 target、共享 hmruntime、独立 guest HAP、安装目录和
  launcher 相关修改，保留 ff1394a 的 Rust socket/readiness、scene、signal
  及 BRK Darwin fixture。没有整合当前 HEAD 的直接 BL Darwin fixture。
- 安装 ContentMatrixB 后重新冷启动，30.56 秒取得首帧；frame hash
  `0x194bab7ffe1a76a5`，1272×2860，红色像素 1693440，匹配恢复基线。
  安装 NetEcho 后再次冷启动通过（31.58 秒、相同 hash）。这两次验收
  不等于完成移植版本的 10 次冷启动门槛。
- 实际 NetEcho iOS guest 完成 socket/connect、非阻塞 EINPROGRESS=36、
  poll/select/kqueue 读写 readiness、SO_ERROR、ECONNREFUSED=61、三轮
  send/recv、sendto/recvfrom、write/read、shutdown/close。
  Mac TCP 服务端收到 93 字节，SHA-256
  `b1940ecf606ab4f3e98439fd84b241c8ca05ef42ad52078285282bbb220c7f33`，
  与 guest 的 pass 记录一致。未验证 DNS、TLS 或 HTTP 应用。
- NetEcho 不创建 UIKit scene；外层 debug 等待 compat-report 60 秒超时。
  网络结论来自 guest 事件与独立服务端证据，不使用外层超时作为网络判定。
- Rust runtime 241 passed/1 ignored；工具 62 单元测试及集成检查通过。
  普通 `run` 改为唤起已有 ability，不再先停止整个宿主。
  显式 debug 冷启动仍会停止相同宿主 bundle，应避开并发验收。

原始证据保存在主工作区 `artifacts/stable-multiapp-network/`：
`first-isolated-b/result.json`、`after-network-install/result.json`、
`network-verdict.json`、
`net-echo-hilog.txt`、`echo-server-results.json` 和安装/测试日志。

## 手机独立宿主路线：尚未完成设备验收

设备实际忽略同一应用的 UIAbility 动态隔离，两个 guest 仍落入同一进程。
`isolationProcess` / `onNewProcessRequest` 的官方适用范围是 PC/平板：
https://developer.huawei.com/consumer/en/doc/HarmonyOS-Guides/isolation-process-development-guideline/

用户选择每个 guest 使用不同 Harmony bundle。每个 bundle 拥有自己的
进程、target 注册、hmruntime、cache 映射和沙箱。严格的 target 冲突拒绝
保持启用，不通过覆盖全局 target 来冒充多开。

新增工具：

```sh
python3 tools/prepare_standalone_host.py --bundle fun.oboard.harmonios.probea
python3 tools/prepare_standalone_host.py --bundle fun.oboard.harmonios.probeb
python3 tools/prepare_standalone_host.py \
  --bundle fun.oboard.harmonios.contentmatrix \
  --guest guest_contentmatrixb_2db154a6
python3 tools/build_standalone_host.py \
  artifacts/standalone-hosts/fun.oboard.harmonios.probea
```

已有输出位于 `artifacts/standalone-hosts/`。两份轻量探针均编译打包通过，
未配置签名，不可直接安装。完整 guest 工程尚未编译/安装验证，不能据此
宣布实现手机多开。它们复用已构建的 runtime/cache ELF，loader 使用独立
bundle 的 N-API 路径，guest HAP 改为 entry，并去掉无效的 ability 隔离字段。
独立 loader 已通过 SDK 编译，并验证 ELF 中包含新 bundle 的 runtime 路径，
不包含旧宿主路径（standalone-loader-verification.json）。
生成的独立宿主不再因 onBackground 主动取消 guest；仍需验证系统后台策略、
前后台恢复、输入和超过诊断窗口后的持续运行。

现有 debug profile 仅绑定 `fun.oboard.hamintosh`。本机没有其他可用
profile；DevEco 显示未登录。需要用户登录，再为两个探针包名自动签名。
生成工程不复制签名密钥或原宿主 signingConfigs。完整宿主也要分别生成
匹配自身 bundle 的 profile；不能修改 profile 或复用不匹配的签名。

签名后先安装两个小探针，分别点击计数器，来回切换并记录两条不同 PID
以及计数不丢失。通过后再安装两个完整 guest，记录各自 frame/网络证据、
PID、切换前后状态和持续运行结果。独立 bundle 的 sysroot 与 cache-data.pack
必须分别部署；当前生成工具只生成工程，尚不自动安装、复制设备数据或
更新 launcher 的跨 bundle 目录。

## 磁盘策略

已清理约 17 GiB 可重建缓存，保留历史签名基线、截图/报告、原始固件、
Apple cache 输入及正在使用的 Rust 静态库；清理清单为 disk-cleanup-phase*.json。
本轮后续构建占用部分释放空间，目前约 12 GiB 可用，随系统 swap 变化。

- 只在 stable 工作区构建；旧恢复 worktree 不重新生成 target/.cxx。
- `tools/build_host_tools.sh` 使用唯一 `artifacts/host-tools-target`，禁用
  host 工具 DWARF；约 0.55 GiB。Hvigor 原生打包复用已有 CLI。
- CLI 每次构建前要求 8 GiB 余量；普通模块另预留 1 GiB；cache 模块另
  预留 4 倍 ELF 大小。构建后清理 cache 包装中间产物，保留 signed HSP。
- 独立宿主工程只复制小源文件，大型库使用链接；不要移动/删除源工作区，
  或在构建期间并发覆盖其库。完整 standalone 构建同样要求约 17.2 GiB；
  已验证空间不足会在启动 Hvigor 前拒绝。不要绕过门槛。
- 不能批量删原始固件、签名产物或设备报告以换空间。后续可对已验证相同
  内容做 APFS 克隆去重，或迁移到用户指定外盘；完成后仍需核对 SHA。

所有独立宿主均保留一个待验证边界：不同进程可以隔离 guest 全局状态，
但它本身不证明后台持续执行，也不能证明现有有限诊断生命周期已经成为
可长期运行的应用生命周期。


## 晚间续接：签名与命令行纠正

用户已经在 DevEco IDE 登录成功。检查 Project Structure → Signing Configs
时自动签名仍显示“Unable to obtain user group information”，提示检查
Network connection / HTTP Proxy。点击 Try Again 后错误未消失。IDE 日志
记录 `query grs failed, network error` 和空的 region 服务域名；未据此推断
账号权限不足。IDE proxy.settings.xml 中代理主机为空。

用户要求尽量全部使用命令行。应先检查专用 CLI，不能把尚未找到命令行
入口说成只能使用界面。查官方文档确认 DevEco CLI 1.3.0 起支持：

```sh
devecocli auth status
devecocli auth login
devecocli auth team list --json
devecocli signature generate --product default
```

官方来源：
https://developer.huawei.com/consumer/cn/doc/harmonyos-guides/ide-deveco-cli-options/
https://developer.huawei.com/consumer/cn/doc/harmonyos-guides/ide-deveco-cli-install/

本机原先未安装 devecocli；DevEco SDK 自带的 Provisionsigntool.jar 是另一
种 provision 签名工具，不能把它当作开发者账号的自动 profile 申请命令。
官方安装包为 `@deveco/deveco-cli`。本轮没有全局安装，也没有改 npm 配置：

```sh
cd /Users/oboard/Development/Harmonios-stable
export PATH=/Applications/DevEco-Studio.app/Contents/tools/node/bin:$PATH
npm install --prefix artifacts/deveco-cli --no-audit --no-fund \
  @deveco/deveco-cli@1.3.0-stable
artifacts/deveco-cli/node_modules/.bin/devecocli signature generate --help
artifacts/deveco-cli/node_modules/.bin/devecocli auth status
```

安装完成，CLI help 明确支持自动生成签名并写入工程配置。
`auth status` 返回 `Not logged in`：**IDE 与 CLI 登录状态独立**。
已运行 `auth login`，按 Enter 后通过命令行工具打开浏览器授权；本节以下
状态需按实际授权结果更新，不能仅凭 IDE 登录成功就运行签名。

凭据、密码、token、OAuth code、完整登录 URL 不写入研发文档。
CLI 目前保留在唯一 stable 工作区 artifacts 中，勿重复安装到各宿主工程。
磁盘晚间检查约剩 11 GiB，仍不允许启动完整 cache 打包。


### CLI 授权和首个签名成功（晚间实际结果）

`devecocli auth login` 启动后提示按 Enter 打开浏览器；按 Enter 后最终
返回 Login successful。随后 `auth status` 确认已登录。
在 probea 工程运行绝对路径 CLI `signature generate --product default`：
依次生成 p12、csr、certificate、profile，写入该工程 build-profile.json5，
最终返回 Signature generation completed successfully。

因此已证实此机可以纯命令行完成新包名签名申请；IDE 的 GRS 查询错误
没有阻塞 CLI 路线。不要继续让用户在 IDE 反复登录或点 Try Again。
日志：signature-probea.log；probeb 同样的申请和 probea 签名构建继续进行。


### 签名实际完成与用户路线调整

- CLI auth login/status 确认成功；A/B 两个独立小探针均成功生成 profile。
- 两份 signed HAP 经 build_standalone_host.py 构建通过；HDC install 两份
  均成功，回执 install-probea.log、install-probeb.log。A 已启动，PID
  39764，UI dump 观察到 Counter 0 和 Increment 按钮；B 尚未启动。
- 没有因为 CLI 请求而改 IDE 网络设置；没有提取/复制 IDE token。
- 用户随后明确希望改为单宿主多线程共享资源，不再每 guest 创建独立
  Harmony 应用。已停止完整独立宿主部署，未继续双小探针切换验收。
  最新设计检查和下一实验门槛见 single-host-multiguest-2026-11-13.md。

### APFS 去重（保持所有文件字节）

新增 `tools/apfs_deduplicate.py`：以只读 reference 建 APFS clone，仅覆盖
不同的 1 MiB 块，最多允许 64 MiB 差异；校验目标和 clone 完整 SHA-256，
确认原目标未变化后原子替换。保留目标权限/时间；reference 不修改。
操作时停止相关构建，克隆不是原子并发修改保护。保留 8 GiB 空间门槛。

1. stable signed cache HSP 与历史基线 HSP 的代码 payload/偏移/CRC 相同。
   去重后 SHA 仍为
   `2e7a58006d5925c54ebac4cdf12c98c11986ce805ecc6a75b8722bcfe3003e30`。
   仅 3206212 字节块需覆盖。历史签名基线原件未修改。
2. stable stripped cache ELF 对照 immutable AOT ELF 克隆，SHA 仍为
   `077e95544da92a6236b67bd676e6b52614a8f41c13e3f0749bfd7e9bee8a188e`。
   仅 2038232 字节块需覆盖。

记录 disk-dedup-signed-cache.json、disk-dedup-stripped-cache.json。
文件系统可用空间从约 12.28 GB 增至 17.25 GB（约 16 GiB），额外释放约
4.6 GiB；波动包含系统活动，不把估算值当作精确归因。完整 cache 打包仍
未启动。**磁盘克隆去重不等于已经验证多个 guest 的运行内存共享。**

工具和资料检查：devecocli 安装约 119 MiB；官方 npm 版本固定1.3.0-stable。
APFS 去重脚本、新宿主生成与构建脚本均保留在 stable 工作树，尚未提交。
