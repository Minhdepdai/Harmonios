---
name: ref-libxpc
description: PureDarwin libxpc 源码参考。任务涉及 XPC 消息序列化格式、xpc_connection/dictionary 语义、bootstrap 服务发现/注册、launchd 协议兼容时加载，用于实现 runtime/ 的 XPC 兼容层。
---
# PureDarwin-XPC (libxpc) 参考指南

## 概述
PureDarwin 项目对 Apple XPC 库与 launchd 的开源重实现，目标对齐 macOS 10.13（High Sierra）的 libxpc 行为。基线：launchd 842.91.1（Apple 开源 tarball）+ iXsystems 的 libxpc 骨架。核心结论：XPC wire 格式**不是自定义二进制协议，而是 (a) Mach 复杂消息 + (b) 载荷为 nvlist**（FreeBSD 风格 name-value list，与 Darwin xnu 的 OSUnserialize 无关）。README 明确说明实现不完整、未测试，部分函数是 no-op，引用时注意甄别。

## 位置与规模
- 路径：`external_refs/PureDarwin-XPC/`（约 35 MB，含完整 SDK 头文件树）
- `src/libxpc/`：libxpc 主体（约 2.6 万行 C）
- `src/launchd/`：launchd 主体（`core.c` 约 1 万行，`ipc.c`、`runtime.c`、`job.defs` 等）
- `headers/usr/include/xpc/xpc.h`：公共 API 声明

## 目录地图
| 路径 | 内容 | 关键点 |
|---|---|---|
| `src/libxpc/xpc_internal.h` | 内部对象结构 | `struct xpc_object`（os_object 头 + xo_xpc_type + xo_flags + `xpc_u` 联合 + audit_token 指针）；`struct xpc_connection`、`struct xpc_dict_pair`（TAILQ）；保留 key 前缀 `__xpc_internal__:`；`XPC_SEQID`/`XPC_RPORT` 两个控制 key |
| `src/libxpc/xpc_misc.c` | **wire format 核心** | `struct xpc_message`（mach_msg_header + body + OOL data 描述符 + OOL ports 描述符 + `uint64_t id` + trailer）；`xpc_pipe_send`/`xpc_pipe_receive`；接收时注入 `XPC_RPORT`(endpoint) 与 `XPC_SEQID`(uint64)，并打上 `_XPC_FROM_WIRE` 标志 |
| `src/libnv/` | nvlist 序列化引擎 | `nvlist_header`：`magic=0x6c('l')`、`version=0`、flags、type、`nvlh_descriptors`(uint64)、`nvlh_size`(uint64)，packed；`nvpair_header`：`type(u8)+namesize(u16)+datasize(u64)`，packed；类型枚举 NV_TYPE_BOOL=2 … NV_TYPE_NVLIST_DICTIONARY=15 |
| `src/libxpc/xpc_dictionary.c` | dict 内部表示 + xpc2nv/nv2xpc | xpc_object 内部用 TAILQ 有序链表（非哈希表）；类型映射：connection/endpoint/date/double/fileport 包装为子 nvlist + `NVLIST_XPC_TYPE`("connection"/"endpoint"/"date"/"double"/"fileport") + `NVLIST_PORT_INDEX`（索引进 OOL ports 数组） |
| `src/libxpc/xpc_connection.c` | 连接语义 | `xpc_connection_create_mach_service` → `bootstrap_look_up(bootstrap_port, name, &xc_remote_port)`；listener 标志 `XPC_CONNECTION_MACH_SERVICE_LISTENER`；单向/双向回复经 `XPC_SEQID` 关联 |
| `src/libxpc/libbootstrap.c` | bootstrap 客户端 API | `bootstrap_register2`/`bootstrap_look_up`/`bootstrap_check_in2`/`bootstrap_subset`，全部走 vproc MIG（`vproc_mig_register2` 等） |
| `src/libxpc/liblaunch.c`、`libvproc.c` | launch/vproc API | 服务管理、domain 迁移、`VPROC_ERR_TRY_PER_USER` per-user 上下文回退 |
| `src/launchd/core.c` | launchd 服务注册/查找 | `job_mig_register2`（含 sandbox_check "mach-register"）、`job_mig_lookup_per_user_context`、服务名到 job 的映射、domain 语义 |
| `src/launchd/*.defs` | MIG 接口定义 | `internal.defs`、`job.defs`、`job_reply.defs` — vproc 子系统 RPC 的权威协议 |
| `tests/` | 仅 2 个小测试 | entitlements 相关，无 wire format 测试 |

## 与 Harmonios 的关联
- **wire format 对齐**：`xpc_misc.c` 的 `struct xpc_message` + `nvlist_header`/`nvpair_header` 是必须逐字节兼容的两个层次。Harmonios 的 XPC 兼容层收发端应按此布局解析：Mach header → 2 个描述符（packed nvlist OOL data、port 数组 OOL ports）→ `id`；接收后需注入 `XPC_RPORT`/`XPC_SEQID` 两个保留 key 并携带 audit trailer。
- **nvlist 即词典协议**：xpc_dictionary 的 wire 表示是 nvlist_dictionary；端口类对象（connection/endpoint/fd）按 `NVLIST_PORT_INDEX` 索引 OOL ports 数组。Harmonios 序列化/反序列化应直接复用这套类型编号与包装规则（见 `xpc_dictionary.c` 的 `xpc2nv_primitive`）。
- **bootstrap 查找对照**：`libbootstrap.c`（客户端）↔ `src/launchd/core.c` 的 `job_mig_*`（服务端），协议见 `src/launchd/job.defs`。Harmonios 的 `BootstrapNamespace`（cfprefsd/notification_center/runningboard 注册）应对齐 `bootstrap_register2`→查找的命名域语义与 per-user context 回退。
- **服务总线语义**：`xpc_connection_create_mach_service` 的 listener 模式（注册即监听、对端连接产生 peer connection）与 `struct xpc_connection` 的 pending-call 回复关联（`XPC_SEQID`）是 Harmonios 服务总线事件/回复路由的直接参照。

## 使用要点
- 按主题精确跳转：序列化看 `xpc_misc.c`+`libnv/`；类型映射看 `xpc_dictionary.c`；连接生命周期看 `xpc_connection.c`；bootstrap/launchd 协议看 `libbootstrap.c`+`launchd/core.c`+`*.defs`。
- README 警告实现未测试且部分函数为 no-op；做 ABI/协议决策时优先采用其中明确的结构体/常量定义（结构体布局可信），行为逻辑需与真实 macOS 行为交叉验证。
- 该基线是 macOS 10.13 / launchd 842.91.1；若目标 iOS 版本更高，新增 XPC 类型或 key 需另行确认。
- `headers/usr/include/` 是完整 SDK 快照，含 `launch_internal.h`、`bootstrap_priv.h` 等私有头，可查私有 API 签名。
