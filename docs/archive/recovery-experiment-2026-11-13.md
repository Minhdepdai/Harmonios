# 2026-11-13 首帧恢复对照实验

本轮只恢复一个可重复出帧的安装产物，并记录 HEAD 相对它的最早观测分叉。
没有修改 `native/` 或 `runtime/src/`，没有继续推进 SpringBoard。

## 设备结果

固定 guest 为 `org.harmonios.contentmatrix.b`，设备为
`10.0.0.140:37269`。每次先 force-stop，确认进程退出，再启动并确认新 PID；
每个对照点内部不重建、不重装。

| 源码点 | 冷启动首帧 | 首帧观测时间 | 首帧内容哈希 |
| --- | --- | --- | --- |
| `2ed5296589cf86b2397f33132daf517783a89a77` | **10/10** | 30.3–32.9 秒 | `0x194bab7ffe1a76a5`，十次一致 |
| `ff1394a272daf4084289d448227974e88a704b19` | **3/3** | 30.5–32.3 秒 | 同上 |
| `5ddfbb1`（实验开始时 HEAD） | **0/2** | 两次各观察 90 秒 | 没有观察到有效 guest 帧 |

首帧判定同时要求新进程、指定 guest 的只读帧日志、序号从 1 开始、
`guest-layer-snapshot` 或 `apple-transaction` 来源、可见像素、目标红色内容，
以及本次截图。通过样本的首帧尺寸为 1272×2860，红色像素数 1,693,440；
截图红色覆盖约 46.6%。判定仅适用于这个固定红色 guest，不能用于文字或其他颜色。

这证明网络恢复点仍能运行同一图形 guest，不代表 socket 的所有行为均正确。
十次相同内容哈希也不代表状态更新、输入或连续运行通过。

## 最早观测分叉与渲染边界

在 Vulkan/Metal 自检和 surface 挂接之后，最早的诊断状态分叉为：

```text
2ed529 / ff1394a: Darwin probe: passed traps=4
HEAD:             Darwin probe: foreign-fault traps=0
```

HEAD 两次复现均如此。两边随后仍能执行 Apple dyld 和原 guest App 入口，
因此不能把这个诊断差异直接认定为无帧根因。
新 fixture 改为直接调用桥接，traps 从 4 变为 0 本身不是失败证据；
这里的失败判据是 `foreign-fault` 状态。

静态检查发现对应桥接存在 ABI 不一致：

- `tools/converter/src/toolkit/fixtures.rs` 生成的
  `hm_darwin_fixture_entry` 只设置 x0 后调用 C 函数，随后将 x1 当作返回的错误标志。
- `native/platform/execution_probe.cpp` 中 C 函数实际声明为
  `uint64_t hm_darwin_fixture_entry_c(uint64_t number, uint64_t *error)`，
  并立即执行 `*error = 0`；调用桩没有为该参数准备有效指针。
- `git log -S 'bl hm_darwin_fixture_entry'` 将这条生成路径定位到 `daa2583`。

这是可独立审查的 ABI 缺陷。尚未取得该次 foreign fault 的完整 PC 报告，
也没有通过替换实验证明它导致无帧；`daa2583` **不是本轮二分确定的渲染坏提交**。

后续图形路径的明确成功/失败边界为 **CARenderer 快照生成至 surface 呈现之间**：
两边均进入 scene delegate，取得 window、root view 和 layer，完成窗口挂接，
出现 `Observed containerViewDrawRect`，并产生含红色像素的 CABackingStore。
`ff1394a` 随后完成快照、`frame-presented` 和首帧日志；HEAD 两次均没有成功呈现。
第一次 HEAD 在加载 `default.metallib` 后明确记录
`Layer rendering caught a signal; partial snapshot discarded`。
第二次同样到达红色 CABackingStore，但在 90 秒内没有成功呈现。

`FBSScene creation faulted at stage 28` 在能出帧的 `ff1394a` 和失败的 HEAD
中都会出现，PC 同为 `0x5f06b3f220`。它不是本次对照的判别点。

## 冻结输入和安装产物

完整材料保存在仓库的 `artifacts/recovery-20261113/`：

- `inputs.json`、`toolchains.json`、`worktrees.json`：输入与源码来源。
- `ContentMatrixB.ipa`：固定 IPA，SHA-256 为
  `b4ffb393e13eeac6fda3a44ffc825f8fb2988c723b5906c23f363850cc384ea5`。
- `device-sysroot/` 与 `device-sysroot-manifest.json`：27 个实际运行输入，
  包括字体、CoreEmoji、CoreUI、`default.metallib` 和 cache-data；不包含可变 staging marker。
- `packages/` 与 `packages.json`：三个点的签名 HAP/HSP、包哈希及包内原生库哈希。
- `2ed529/cold-starts/`、`ff1394a/cold-starts/`、`head/cold-starts/`、
  `head-repeat/cold-starts/`：逐次截图、帧记录、PID 和本次 HiLog。
- `build-adaptations-*.patch`、`head-guest-observer.patch`：构建适配及观测差异。
- `comparison.json`：逐阶段的原始日志位置与状态差异。

Apple cache UUID 固定为 `55c72a0a0bfa3cd1b18ca83ff3411ac3`；
Metal 后端固定在干净的 `219f01365dc4c8eb346816c405b5b17403793764`。
三份 cache HSP 内的 `libhm_ioscache.so` SHA-256 完全相同：
`077e95544da92a6236b67bd676e6b52614a8f41c13e3f0749bfd7e9bee8a188e`。
cache-data SHA-256 为
`25f72fcd350990fed1d224aba58c50503a4175fb9a78cc120277ef9892537149`，
已在设备共享目录和旧版私有目录分别核验。

十次通过的基线安装输入：

| 包 | SHA-256 |
| --- | --- |
| `packages/2ed529/harmonios-default-signed.hap` | `4289403bcbf6e578a63f43ac5d089c801989aaf8e733e843b936bf16306b57a0` |
| `packages/2ed529/ioscache-default-signed.hsp` | `4e6a5aa2cc8e1f0ac019f2d0b2ec7bcc6e3643c2df2fb0716654351b1c849926` |

运行时及安装包重新构建；cache 执行 ELF 和 cache-data 复用冻结的现存产物，
没有从完整原始 Apple cache 重新派生。签名沿用本机配置，没有复制本机私钥或证书原文件。

## 构建、部署与验收约束

三个独立 worktree 位于仓库同级的 `Harmonios-recovery-2ed529`、
`Harmonios-recovery-ff1394a` 和 `Harmonios-recovery-head`。
构建适配包括本地模块依赖链接、设备 ABI、版本号、生成模块登记，
以及 HEAD 对相同 Metal 依赖源码路径的固定。
每个实验宿主仅额外加入一条 `RecoveryFrames` HiLog，
读取原有轮询结果，不改变 guest、帧数据或执行路径。

旧版使用模块私有 sysroot，HEAD 使用 ApplicationContext 的共享 sysroot。
只使用本地 rawfile 清单不足以还原设备环境；本轮将共享目录的完整输入复制到旧目录，
以文件内容哈希固定两种布局。首次旧工具传输被停止后留下的半包导致了一次
`cache-data-header-invalid`，该失败不计入十次门槛；补齐并核验完整 pack 后才开始计数。

包传到设备临时目录后核对完整 SHA-256，并保存 Bundle Manager 的安装回执和模块清单。
后两个 cache HSP 以约 3.2 MB 差异块在设备重建，再核对完整签名包 SHA-256 后安装。
系统拒绝读取安装区 HAP/HSP，因此这些是**已核验的安装输入哈希**，不是安装后回读哈希。

`cold_start.py` 单独判定首帧；旧版完整诊断报告在已出帧的情况下仍可能超时。
本轮保留该失败，没有把旧报告当成本次报告，也没有用一个总 PASS 掩盖它。
同样，Raw/Mach-O fixture 的 `invalid-fixture` 和 boot-stack 的 `wrong-result`
在旧点也存在，本轮没有把它们包装为通过。

恢复相同安装输入可使用本轮的 `restore_baseline.py`；它通过设备明确支持的
`bm install -d` 安装原签名包，不卸载整个 bundle，并复制和核验旧版私有 sysroot。
该脚本依赖本轮仍保留在设备临时目录的基线 cache HSP；新设备需先完整传输该文件。
冷启动复验命令为：

```sh
python3 artifacts/recovery-20261113/cold_start.py baseline-recheck 10
```

完成 HEAD 对照后，已将设备恢复到上述相同签名基线，并追加一次冷启动确认：
30.8 秒出帧，哈希仍为 `0x194bab7ffe1a76a5`。恢复回执和截图保存在
`restored-baseline/`。

本轮不验收计数器、点击、网络请求、内容更新或持续运行，也不把历史 abort 旁路
和 scene 恢复路径视为已解决。下一次实验可从已固定的诊断 ABI 分叉或
CARenderer 至呈现的边界选择一个问题，保持该首帧基线作为回归对照。
