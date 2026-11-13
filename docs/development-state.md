# 开发续接入口（2026-11-13）

开始下一次开发时先读本文件，再读两份实验记录。用户要求当天操作、
失败与正确路径持续写入文档，不能仅保留在聊天上下文。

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
| `/Users/oboard/Development/Harmonios` | 原始 main（实验起始 HEAD 5ddfbb1），历史证据主目录 |
| `/Users/oboard/Development/Harmonios-stable` | 当前唯一构建工作区，分支 codex/recover-multiapp-network，基于 ff1394a |
| `/Users/oboard/Development/Harmonios-recovery-2ed529` | 已验证的旧基线源码对照，不重建缓存 |
| `/Users/oboard/Development/Harmonios-recovery-ff1394a` | 已验证的网络恢复源码对照，不重建缓存 |
| `/Users/oboard/Development/Harmonios-recovery-head` | 失败的 HEAD 源码对照，不重建缓存 |

本轮代码仍是 stable 分支工作树修改，尚未提交；部分动态 target 修改
由 git apply --3way 引入处于暂存区，其余未暂存。不要 reset/clean。
main 中用户原有的三个未跟踪文件必须保留：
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
- 同包动态隔离在本手机不生效，实际仍同进程。独立 bundle 工程已生成，
  两个轻量探针编译成功、独立 loader SDK 编译成功；尚未签名/安装，
  因此手机真正多开尚未实现验收，也未完成后台持续执行/恢复验收。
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
