# SwiftUI 排查纠偏：先恢复基线，再追原始失败

日期：2026-11-03。只读审查与下一步建议；没有修改运行时或重新安装应用。

## 已核实的误判

当前实验把 VM 地址 `0x18e898278` 解释为 CoreAnimation 连接校验，并试图修改其内部数据，让它返回 1。包内 Mach-O 元数据给出了相反证据：

| 对象 | 包内归属 |
|---|---|
| image base `0x18e894000` | `/usr/lib/system/libsystem_trace.dylib` |
| `__TEXT` | `0x18e894000` 起，大小 `0x1f558` |
| 所谓校验函数 `0x18e898278` | 位于上述 libsystem_trace 文本段内 |
| `__DATA` | `0x1e44fc960` 起，大小 `0x470` |
| 所谓 CA 链全局 `0x1e44fc000 + 3072` | 位于上述 libsystem_trace 数据段内 |
| `__DATA_DIRTY` | `0x1e6ebc690` 起，大小 `0x748` |
| 所谓 CA flags `0x1e6ebc000 + 2080/2112/...` | 位于上述 libsystem_trace 数据段内 |

核实方式：读取 `artifacts/ios27-aot/package.json` 的 image inventory，再读取同一 `libhm_ioscache.so` 中保留的 Apple Mach-O header/load commands；将 ELF load segment 地址转换回 cache VM 地址。未把旧系统符号地址套到新系统。

另外，本地 XNU `osfmk/arm/cpu_capabilities.h` 定义 commpage `+0x104` 为 `_COMM_PAGE_ATM_DIAGNOSTIC_CONFIG`，类型 uint32_t，是日志诊断配置，不是连接对象指针。`libkern/os/log.h` 定义 `OS_LOG_TYPE_ERROR = 0x10`。

现存反汇编中，`CARenderServerGetServerPort` 的错误分支保存返回值，然后把一个全局对象和 `w1=16` 传给 thunk `0x18813b6b0`；相关记录将其解析到 `0x18e898278`。这些事实高度符合 `os_log_type_enabled(log, OS_LOG_TYPE_ERROR)` 的日志开关检查。精确导出符号尚未恢复，因此不把该名称写成已经完成的符号化结论。

结论：原先的“连接 PASS/FAIL 状态链”解释不成立。返回 1 很可能只是允许输出错误日志，不能证明连接成功，也不能据此继续填充私有状态。

## 当前实验污染

`EnsureRenderServerPort` 当前包含强制返回 1、修改 commpage/日志数据链，以及把 workqueue failover BRK 替换为原地分支的实验。后者会把失败改成不推进的执行，前者改变日志控制行为。它们都不能进入稳定验收结果，也不应继续为它们寻找更多所需字段。

用户提供记录中 A 曾在正确的 HarmoniosSpecifiedAbility 下渲染红色，因此“A/B/C 全白”不能直接等同于三条路径全都尚未实现。需要先区分启动错误、基线回退和 SwiftUI 内容失败。

## 下一轮只做三件事

1. 隔离当前未提交实验，恢复不强改日志状态、不跳过断言的基线。保留已验证的阻塞 Mach receive、入口见证、格式转换及实际 syscall 修复。新进程确认 A 的真实红色像素，保存 APK/HAP/HSP、IPA 和 cache 身份；A 未通过先不推进 B/C。
2. 正确符号化客户端 GOT/thunk。每个调用记录归属 image、符号或明确的未知身份、入参、返回值和第一条错误分支。重点捕获进入 `0x1843ff41c` 之前的失败返回值；不从最后一次 task_info 或最后一个日志调用倒推根因。
3. 只修复第一个实际违反原生语义的返回/状态。若它来自现有 Mach handler，检查 reply 内容和端口权利；若来自 worker park，恢复正确的不返回/休眠语义，而非忙循环；若实际出现 CA 注册请求，才开始处理其具体协议。

两个阶段的验收分别是 A 红色基线，以及 B 的原始调用链/第一个明确失败。红色首帧和红蓝第二帧仍是产品里程碑。独立 CA scene 0–3 已验证，不在本轮重新实现图形后端。

如果完整符号化后证明目标 SwiftUI 内容确实要求尚未实现的私有服务，则先列出最小协议与资源需求再评估；目前不能把“DisplayList 必须由远端服务生成”当作已证实前提。
