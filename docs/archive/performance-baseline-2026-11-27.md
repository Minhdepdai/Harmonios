# 2026-11-27 真机基准

## 冷启动到首帧

测试设备 `10.0.0.140:37269`，guest 为
`org.harmonios.navigationstack.path`。代码基线为 `99e6580` 及随后未
提交的触摸投递候选。三个进程均强制停止后重新创建，三次均出有效帧。

| 时间段（中位数） | 毫秒 |
| --- | ---: |
| Ability 创建到 surface 就绪 | 236.47 |
| surface 就绪到 guest 启动请求 | 15.68 |
| guest 启动请求到 dyld 入口 | 60.75 |
| dyld 入口到 App 指令入口 | 775.59 |
| App 指令入口到首个有效帧 | 54,916.83 |
| **Ability 创建到首个有效帧** | **56,002.94** |
| scene 开始到 window | 14,804.01 |
| scene 开始到 InspectWindow 返回 | 35,465.48 |

首帧不能证明 SwiftUI 已可交互。当前原始 NavigationStack path 探针
仍未通过真实 Push、Pop 和系统返回按钮验收。

复现：

```sh
python3 tools/run_guest_cold_benchmark.py org.harmonios.navigationstack.path \
  --device 10.0.0.140:37269 --output artifacts/<new-run> \
  --count 3 --timeout 115 \
  --harmonios tools/converter/target/release/harmonios
```

每次启动的 NDJSON、完整采集日志、截图及 trials.json 保存在
`artifacts/navigation-cold-baseline-20261127/`。summary.json 汇总本次
样本及范围。这些原始大文件不纳入 Git。

### 首个优化候选

`_sceneForFBSScene:create:withSession:connectionOptions:` 从
ConnectionContext 到返回空 scene 约 10.4 秒，随后仍调用
`initWithSession:connectionOptions:`。在修改前记录各分支的时间，
确认它对正常首帧无贡献后，才可移除并跑同一基准。

### 场景构造对照已否定交换假设

交换工厂与初始化器的三次启动均无有效帧，证据保存在
`artifacts/navigation-scene-initializer-20261127/`。原顺序补充分段计时
后，工厂本次返回非空 scene，耗时 10.185 秒，initializer 未执行。
因此当前没有删除工厂的依据。此前负数 scene 数据来自旧宿主日志。
新收集入口要求 `debug collect --pid <本次启动 PID>`，并匹配本次
`benchmarkRun` 与 PID。缺标记或宿主变化均失败。

当前对照限制 `InspectWindow` 的完整 Tree 打印和文字重栅格化，首次
保留，30 秒内重复检查跳过。原始结果写入
`artifacts/navigation-dedup-diagnostics-20261127-r2/`，三次结果未完成前
不能称为优化。

## 触摸到内容变化

`tools/benchmark_toggle_interaction.py` 串联冷启动 CLI 报告和原始
Toggle 的 valueChanged。每次操作都要求 SwiftUI 色块与真实呈现帧均
随状态更新，再记录：

- `releaseToCallback`：宿主松手时间到 SwiftUI 回调。
- `callbackToObservedFrame`：回调到同会话的新呈现帧。
- `releaseToObservedFrame`：用户松手到新呈现帧。

恢复测试使用 Home 后重新 `harmonios run` 同一 guest，并要求新的真实
操作通过上述检查。宿主接受触摸不等于恢复成功。

本入口仍处于真机标定。初次失败来自旧 Toggle HAP 缺 BenchmarkTrace、
hilog 长行截断及旧截图 ROI 不匹配。最新续测遇到 guest SIGSEGV，保留
于 `artifacts/toggle-interaction-baseline-20261127-r8/`，没有产生
通过的延迟数字。正式报告成功前，该入口不计为已验收能力。

## 前台恢复

历史 `touch-up-accepted` 只说明宿主转发成功，不能作为完整恢复基准。
新入口的 `foregroundToObservedFrame` 必须从恢复调用覆盖到后续真实
操作所呈现的内容变化。
