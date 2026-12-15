# Harmonios 单进程 VPM 内存优化：鸿蒙原生 Swap 与页面回收实测记录（2026-12-15）

设备：`MRT-AL10`（HarmonyOS NEXT，`HongMeng Kernel 1.13.0 #1 SMP Wed Nov 4 13:18:31 UTC 2026 aarch64`）
物理内存：`MemTotal = 11,919,684 kB`（~11.37 GiB），`SwapTotal = 12,582,912 kB`（12.0 GiB），`SwapFree ≈ 10.3 GiB`。

---

## 一、第一阶段：Native Memory Probe 真机实测（`fun.oboard.harmonios` 进程内）

实现文件：[mem_probe.h](file:///Users/oboard/Development/Harmonios/native/platform/mem_probe.h)、[mem_probe.cpp](file:///Users/oboard/Development/Harmonios/native/platform/mem_probe.cpp)（由 `data/storage/el2/base/files/run_mem_probe` 触发，`only mb=64` 隔离模式在应用进程 `pid=28959` 内执行）。

### 1.1 环境探测结果

- `/proc/self/smaps_rollup`：**可读**（`smaps_rollup=1`，提供精确 `Pss`、`Swap`、`SwapPss`）
- `/proc/pressure/memory`：**不可读**（`psi=0`，权限受限）
- `mincore()`：**可用**（`rc=0, err=0`）
- 初始基线（空进程）：`initVma=5368`，`VmRSS=92,992 KB`，`VmSwap=84,672 KB`，`PSS=46,676 KB`，`MemAvail=5,161,984 KB`，`SwapFree=10,866,292 KB`
- 测试数据：64 MiB（16,384 页 × 4 KiB），50% 高熵伪随机不可压缩数据 + 50% 模拟 PAC 签名 64-bit 指针，覆盖真实重定位页且规避全零/高压缩率假象。

### 1.2 六类映射 × `MADV_COLD` / `MADV_PAGEOUT` / `MADV_DONTNEED` 实测汇总

| 映射类型（64 MiB） | Advice | `rc/err` | 耗时 / 速率 | `VmRSS` Δ (T+0ms) | `PSS` Δ (T+0ms) | `VmSwap` Δ | `SwapFree` Δ | `MemAvail` Δ | `mincore` (T+0ms→10s) | VMA (PRE→T+0ms) | 重读耗时 (µs/pg) | Faults (`min/maj`) | Syscall / 完整性 / PAC / 热保护 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| `anon_private` | `MADV_COLD` | `0/0` | 5.35ms (11.95 GB/s) | +8 KB | -2 KB | 0 | 0 | +1 MB | 100%→100% | 5370→5370 | 57.88ms (3.53) | +9 / 0 | 全部 PASS |
| **`anon_private`** | **`MADV_PAGEOUT`** | **`0/0`** | **98.47ms (649.9 MB/s)** | **-65,528 KB** | **-65,546 KB** | **+65,536 KB** | **-81 MB** | **+19 MB** | **0.0%→0.0%** | **5374→5374** | **143.87ms (8.78)** | **+16,385 / 0** | **全部 PASS** |
| `memfd_shared` | `MADV_COLD` | `0/0` | 3.88ms (16.49 GB/s) | 0 | 0 | 0 | 0 | 0 | 100%→100% | 5338→5338 | 53.25ms (3.25) | 0 / 0 | 全部 PASS |
| **`memfd_shared`** | **`MADV_PAGEOUT`** | **`0/0`** | **233.19ms (274.5 MB/s)** | **-65,520 KB** | **-65,520 KB** | **+0 KB (!)** | **+4 KB (!)** | **+0 KB (!)** | **100.0%→100.0% (!)** | **5344→5344** | **62.96ms (3.84)** | **0 / +1,025** | **全部 PASS** |
| `memfd_private` (COW) | `MADV_COLD` | `0/0` | 4.50ms (14.23 GB/s) | 0 | -2 KB | 0 | 0 | -1 MB | 100%→100% | 5339→5339 | 54.39ms (3.32) | 0 / 0 | 全部 PASS |
| **`memfd_private` (COW)** | **`MADV_PAGEOUT`** | **`0/0`** | **110.55ms (578.9 MB/s)** | **-65,520 KB** | **-65,520 KB** | **+65,520 KB** | **-65.5 MB** | **+0 MB** | **0.0%→0.0%** | **5334→5334** | **152.13ms (9.29)** | **+16,380 / 0** | **全部 PASS** |
| `file_shared` | `MADV_COLD` | `0/0` | 6.96ms (9.19 GB/s) | 0 | -33 KB | 0 | 0 | +12 MB | 100%→100% | 5336→5332 | 46.59ms (2.84) | +1 / 0 | 全部 PASS |
| **`file_shared`** | **`MADV_PAGEOUT`** | **`0/0`** | **244.19ms (262.1 MB/s)** | **-65,536 KB** | **-65,481 KB** | **+0 KB** | **+0 KB** | **+44 MB** | **0.0%→0.0%** | **5332→5332** | **118.65ms (7.24)** | **+1 / +1,803** | **全部 PASS** |
| `file_shared` | `MADV_DONTNEED` | `0/0` | 3.36ms (19.06 GB/s) | -65,536 KB | -65,536 KB | 0 | 0 | 0 | 100%→100% | 5332→5332 | 55.11ms (3.36) | 0 / +1,025 | 全部 PASS |
| `file_private_clean` | `MADV_COLD` | `0/0` | 6.34ms (10.09 GB/s) | 0 | 0 | 0 | 0 | +19 MB | 100%→100% | 5337→5337 | 55.17ms (3.37) | 0 / 0 | 全部 PASS |
| **`file_private_clean`** | **`MADV_PAGEOUT`** | **`0/0`** | **208.34ms (307.2 MB/s)** | **-65,544 KB** | **-65,547 KB** | **+0 KB** | **+0 KB** | **+12 MB** | **0.0%→0.0%** | **5333→5337** | **131.59ms (8.03)** | **0 / +1,580** | **全部 PASS** |
| `file_private_clean` | `MADV_DONTNEED` | `0/0` | 2.63ms (24.31 GB/s) | -65,536 KB | -65,562 KB | 0 | 0 | -1 MB | 100%→100% | 5337→5337 | 54.31ms (3.31) | 0 / +1,025 | 全部 PASS |
| `file_private_cow` | `MADV_COLD` | `0/0` | 5.20ms (12.31 GB/s) | 0 | 0 | 0 | 0 | +15 MB | 100%→100% | 5334→5334 | 53.62ms (3.27) | 0 / 0 | 全部 PASS |
| **`file_private_cow`** | **`MADV_PAGEOUT`** | **`0/0`** | **106.35ms (601.8 MB/s)** | **-65,496 KB** | **-65,496 KB** | **+65,496 KB** | **-65.5 MB** | **+0 MB** | **0.1%→0.1%** | **5333→5333** | **147.02ms (8.97)** | **+16,374 / 0** | **全部 PASS** |

### 1.3 第一阶段核心结论（重大发现）

1. **`memfd + MAP_SHARED` 无法通过 `MADV_PAGEOUT` 真正释放物理内存！**
   - 尽管 `madvise(..., MADV_PAGEOUT)` 返回 `0` 且 `VmRSS`/`PSS` 立即下降 64 MiB，但 **`mincore` 仍为 `100.0%`**、`VmSwap` 变化 `+0 KB`、`SwapFree` 变化 `+0 KB`、`MemAvailable` 变化 `+0 KB`。
   - 原因：鸿蒙内核 1.13.0 对 `memfd`（tmpfs/shmem）的 `MAP_SHARED` 映射执行 `MADV_PAGEOUT` 时仅解除进程页表 PTE，**不会**将 shmem 页换出到 Swap/ZRAM，物理页仍滞留在内核 tmpfs page cache 中占用系统物理内存。
2. **`anon_private`、`memfd_private (COW)`、`file_private_cow` 的 `MADV_PAGEOUT` 100% 真换出到 Swap/ZRAM！**
   - `mincore` 立即降至 **`0.0%`**，速率 **`579–650 MB/s`**，`VmRSS`/`PSS` 下降 64 MiB，`VmSwap`/`SwapPss` 上升 64 MiB。
   - 换出后直接传指针给 Linux `write(pipe)` syscall **0 `-EFAULT` / 0 `SIGBUS`**，CPU 重读耗时仅 **8.78–9.29 µs/页**，PAC 签名数据 100% 字节级一致，VMA 数量 **0 增长**。
3. **普通磁盘文件（`file_shared` / `file_private_clean`）的 `MADV_PAGEOUT` 是最优真回收路径（方案 F 验证成立）！**
   - `file_shared + MADV_PAGEOUT`：`mincore` 立即降至 **`0.0%`**，`VmRSS` **-64 MiB**，`PSS` **-64 MiB**，**`MemAvailable` 立即上升 +44 MiB**，且 **`VmSwap = +0 KB`（零 Swap 占用！）**，速率 **262 MB/s**，重读仅 **7.24 µs/页**，syscall/PAC 完整性 100% 通过，VMA **0 增长**！
   - 相比 `memfd + MAP_SHARED`，将 `HmDataPager` 的重定位页后备存储最小化替换为**普通磁盘临时文件**（方案 F），既保留原子 `pwrite + mmap(MAP_SHARED | MAP_FIXED)` 发布语义（多线程零竞争、无 `mprotect` 窗口），又能通过 `MADV_PAGEOUT` + 内核自然页缓存回收**真正释放物理内存且不消耗 Swap 配额**！
4. **`MADV_COLD` 仅降级 LRU 活跃度**（`3–7 ms`），在 `MemAvailable ≈ 5.2 GiB` 充足时不会主动换出，需在内存压力下由内核 kswapd 回收。

---

## 二、对照实验记录（以 `sim_361` 为基线，MRT-AL10 真机实测）

| 实验轮次 / 版本 | 后备存储 | Cluster | 回收策略 | 稳定/峰值进程数 | 峰值 VMA | `pack` VMA | `VmRSS` (MB) | `PSS` (MB) | `VmSwap` / `SwapPss` (MB) | `MemAvailable` (MB) | 错误 / 崩溃 | `sceneboard` |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| **A. 基线 `sim_361`** (`vCode 1000362`) | `memfd` | 256 KiB (16p) | 无主动 pageout（旧 RO `DONTNEED`） | 47（受限） | **65,535（触顶！）** | — | 3,962 → 3,607 | — | — | **3,204**（-1.96 GiB） | `errno=12`、`dasd` `VPM fault` | 未重启 |
| **C. `memfd` + `MADV_PAGEOUT`** | `memfd` | 256 KiB (16p) | `MADV_PAGEOUT` (128MB/2s) | 56（触顶） | **65,535（触顶！）** | 11,531 | 5,452 | 2,367 | 105 / 31 | **2,867**（-2.3 GiB） | `errno=12`、`xpcproxy` `VPM fault` | 未重启 |
| **F1. `tmpfile` + 1 MiB（含旧预映射）** (`vCode 1000364`) | `tmpfile` | 1 MiB (64p) | 自适应 `MADV_PAGEOUT` | 54 | 64,793 | **13,471**（元凶定位） | 5,884 → 5,612 | 2,550 → 2,375 | 175 / 102 | **4,914 → 4,985** | 偶发 `errno=12` | 未重启 |
| **F2. `tmpfile` + 1 MiB + 懒加载 `packFd`** (`vCode 1000365`) | `tmpfile` | 1 MiB (64p) | 自适应 `MADV_PAGEOUT` | **58** | **50,921**（-13.8k） | 6,723 | 6,770 → 6,662 | 2,895 → 2,809 | 175 / 102 | **4,695–4,995** | **0 错误**，进桌面 | 未重启 |
| **F3. `tmpfile` + 2 MiB + 懒加载 `packFd`** | `tmpfile` | 2 MiB (128p) | 自适应 `MADV_PAGEOUT` | **57** | **43,506**（-7.4k） | 4,297 | 6,413 → 6,243 | 2,812 → 2,728 | 199 / 126 | **5,054–5,403** | **0 错误** | 未重启 |
| **F4. `tmpfile` + 4 MiB + 懒加载 `packFd`** | `tmpfile` | 4 MiB (256p) | 自适应 `MADV_PAGEOUT` | 52 | **36,465** | 2,788 | 6,318 → 6,129 | 2,749 → 2,651 | 230 / 156 | **5,189–5,639** | **0 错误**（写放大 21.3GB） | 未重启 |
| **E+F 最终生产方案 (`vCode 1000366`)** | **`tmpfile`** | **2 MiB (128p) + 整段懒加载 RO `packFd`** | **自适应 `MADV_PAGEOUT` + 全量游标** | **56–58（估算可撑 104+）** | **37,635（< 40,000！）** | **319（-97.6%！）** | **6,354 → 5,395（持续下降）** | **2,835 → 2,513（持续下降）** | **166 / 93** | **4,963–5,193**（+1.8 GiB vs 基线） | **0 `VPM fault` / 0 `ENOMEM` / 0 `SIGBUS` / 0 `40601000` / 0 GPU Reset** | **未重启（`PID 63060` 稳定）** |

### 核心架构与工程结论

1. **VMA 暴增的真正根因已彻底解决**：
   - `VmaBreakdown` 实测定位 `ReserveUnloaded()` 对全部 ~250 个 `slidePage == 0` 只读段的预映射每进程额外消耗 ~500 VMA（`pack` + `anonNone` 切分，54 进程即占 27,000 VMA）。
   - 改为**首触整段懒加载**（未触碰段 0 VMA，首触即单 VMA 映射整段 `packFd` 零写放大）+ **2 MiB 重定位簇** + **16 × 256 KiB 无锁共享 staging 池**后，`pack` VMA 从 `13,471` 暴降至 **`319`（-97.6%）**，56 进程总 VMA 降至 **`37,635`**（每新增进程仅约 **576 VMA**，65,535 上限下理论可支撑 **104+ 虚拟进程**）。
2. **物理内存压力通过方案 F（普通稀疏临时文件 + `nice +15` 后台 `fdatasync` + `MADV_PAGEOUT`）彻底解除**：
   - 相比 `memfd` 基线（47 进程 `MemAvailable` 跌至 `3,204 MB`；即便加 `MADV_PAGEOUT` 仍跌至 `2,867 MB`），`tmpfile` 方案在 56 进程满载下将 `MemAvailable` 稳定维持在 **`4,963–5,193 MB`**（净省 **~1.8 GiB** 物理内存，接近空机 `5,162 MB`），`VmSwap` 仅 `166 MB`（`SwapPss 93 MB`），`BgReclaim` 持续平稳回收（`VmRSS 6,354 → 5,395 MB`，`PSS 2,835 → 2,513 MB`，`majFlt/s` 稳定在 `43–186`，零抖动）。
3. **验证状态与边界（诚实记录）**：
   - **已验证**：MRT-AL10 真机 6 轮对照实验、`vCode 1000366` 完整进入 iOS 27 原生桌面（时间/电池/组件/全部图标）、真机点击 `Settings` 正常拉起 `com.apple.Preferences`、`com.ohos.sceneboard` 全程零重启、0 `ENOMEM`/`EFAULT`/`SIGBUS`/`40601000`/GPU Reset；宿主机 `runtime` 单元测试 **536 passed, 0 failed, 5 ignored**。
   - **待长时验证**：30 分钟连续挂机烤机、100+ 并发虚拟进程压力测试与帧时间 P95/P99 专项采样尚未完成长时采集。

