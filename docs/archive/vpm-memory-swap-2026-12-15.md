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


## 七、GPU 渲染器 Rust-First 重写与真机能力实测（`vCode 1000374`–`1000395`）

### 7.1 Maleoon 920C（`MRT-AL10`）实时 Vulkan 1.3.309 能力画像

通过 `runtime/src/vk_probe.rs` 在应用进程内采集（完整报告见 `runtime/vk_probe_report.txt`）：
- **GPU**：`Maleoon 920C`，Vulkan `1.3.309`，Queue Family 0 支持 `GRAPHICS | COMPUTE | TRANSFER | SPARSE_BINDING | PROTECTED`（`count=2`）。
- **内存模型**：100% 统一内存（UMA），`heap[0] = 11260 MB DEVICE_LOCAL`；`type[0] = COHERENT`、`type[1] = CACHED`、`type[2] = LAZILY_ALLOCATED`（零 DRAM 带宽片上瞬态内存）。
- **关键扩展（共 98 项）**：支持 `VK_KHR_dynamic_rendering`、`VK_KHR_synchronization2`、`VK_KHR_timeline_semaphore`、`VK_EXT_descriptor_indexing`、`VK_EXT_shader_tile_image`、`VK_HUAWEI_subpass_shading`、`VK_OHOS_external_memory`、`VK_OHOS_native_buffer`。
- **缺失特性**：`VK_EXT_rasterization_order_attachment_access = false`、`VK_EXT_fragment_shader_interlock = false`、`dualSrcBlend = 0`、`logicOp = 0`；因此 Apple 原生 `[[color(0)]]` FramebufferFetch 无法使用带自依赖的 in-pass barrier（会触发 Maleoon GPU Reset），需走 Rust Dual-Kawase 模糊 + SDF 玻璃管线或探索 `VK_EXT_shader_tile_image` / `VK_HUAWEI_subpass_shading`。

### 7.2 删除旧 C++ 渲染器与 Rust-First 重写记录

- 删除 `native/graphics/ca_renderer_probe.cpp`（10,504 行）与 7 个 SPIR-V 遗留头（3,535 行）。
- 新建 `runtime/src/gpu/{mod,glass_registry,encoder_state,bridge}.rs` 与极简 `native/graphics/metal_objc_{ffi.h,bridge.cpp}`（~1,250 行）。
- 重写 `native/graphics/harmony_surface.cpp`（1,240 → 640 行）。
- 排错记录：
  1. `vCode 1000377`：`harmony_surface.cpp` 误将 `PrimarySurface()` 指向 `LegacySession()` 导致与 `Surface()` 失配，统一回 `Surface()` 后 `vCode 1000378` 立即恢复零拷贝呈现（`p50 = 0.58–0.96 ms`）。
  2. `vCode 1000379`–`1000387`：依次修正 Mach-O 符号前导下划线、Universal/Fat `MTLB` 切片解包、`featureProfile=0`、`HmMetalColorAttachmentInfo[8]` 8 槽数组、以及按 VPM PID 隔离的 `MTLFunctionConstantValues` 公开 API hook。
  3. `vCode 1000388`–`1000390`：`MPSImageGaussianBlur` 要求 `device.name = "Apple GPU"` 与 `Apple1..3` 家族，但不能声明 `Apple4+`（否则 QuartzCore 会尝试编译 tile shader 触发 abort）。
  4. `vCode 1000391`：覆写 `HMRealMetalLibrary` 的 `functionNames`/`installName`/`libraryData` 解决 `iconservicesagent` 在 `_MTLLibrary +0x48` 崩溃；实测全部 6 个 CoreImage `.metallib` 加载成功且进程存活；同时修复 `bridge.rs` 中 `hm_metal_objc_encoder_end` 后的重复 release。
- **真机实测结果（`vCode 1000395`）**：
  - 宿主机单测：**540 passed, 0 failed, 5 ignored**（0 warnings）。
  - 桌面零拷贝呈现：**`p50 = 1.05 ms`, `p95 = 3.41 ms`, `p99 = 4.55 ms`**，0 GPU Reset，0 `40601000`，0 `sceneboard` 重启。
  - 备忘录（`MobileNotes`）全彩渲染清晰；设置（`Preferences`）黑屏与 2x2 玻璃哨兵未命中及 `CALayerHost` 圆角裁剪留待下一轮专项攻关。


## 八、高帧率 MVP、`scene_refresh.cpp` 删除重写与 iDroid 对齐（`vCode 1000398`–`1000411`）

1. **删除并重写 `scene_refresh.cpp`（6,482 → 245 行）**：
   - 先验证打通了 Rust Dual-Kawase + SDF 玻璃哨兵链路（修复 `GetGlassSentinelImage` 栈 UAF、`metal_objc.rs` IOSurface `glass_id` 传播、`bridge.rs` `replay_onto` 的 `STATE.lock()` 自死锁，实测 `glass=16..20`）；随后按用户高帧率 MVP 方向切换为轻量 **80% 半透明材质**（关闭 `CABackdropLayer`/`CASDFLayer` 昂贵模糊滤镜，零额外模糊 pass 与 encoder 拆分），同时保留 `CALayerHost` / `WidgetWindow` 连续圆角裁剪。
2. **对齐 iDroid GPU 配置与 Metal/Vulkan 修复**：
   - `runtime/src/darwin/vpm_proc.rs` 与 `runtime/src/bootstrap.rs` 补齐 `RB_DISABLE_GPU=1`、`CA_DISABLE_COMPUTE_BLUR=1`、`CA_DISABLE_BACKDROP_COMPUTE=1`。
   - `external_refs/metal2vulkan` 保留 `subpassLoad` framebuffer-fetch、`DONT_CARE → CLEAR`，并在 `render.rs`/`render_target.rs` 为无 `VK_EXT_rasterization_order_attachment_access` 的设备补充 in-pass `BY_REGION` 屏障。
   - `native/platform/execution_probe/scene_guard.cpp` 保持 `iconservicesagent` 走 CPU 图标路径，消除 CoreImage `SIGSEGV address=0x28` 与 `SpringBoard` XPC 阻塞。
   - `native/graphics/metal_objc_bridge.cpp` 恢复 `MTLDeviceSPI` 能力查询、`DevicePrivateCount`、`newTextureWithDescriptor:iosurface:plane:slice:`、`commitAndWaitUntilSubmitted`、`BlitTexSlices` 等选择器，同时保持 `Apple1..3` 安全家族避免 QuartzCore `SIGTRAP`。
3. **验证证据（`MRT-AL10`，`vCode 1000411`）**：
   - 宿主机：`RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib -q` **540 passed, 0 failed, 5 ignored**（0 warnings）。
   - 真机：`MRT-AL10` 桌面零拷贝呈现 `p50 = 1.22–1.37 ms`，备忘录（`MobileNotes`）全彩渲染清晰，0 GPU Reset，0 `40601000`，0 `sceneboard` 重启；用户卸载重装干净环境后验证 `Settings` 可正常打开。

## 2026-12-16 续接：`metal2vulkan 910b1df4` + 删掉重写 `metal_objc.rs` + 原生毛玻璃/小组件圆角与壁纸扩展拉起（`vCode 1000422`–`1000425`）

- **改动**：
  - `external_refs/metal2vulkan` 升级至 `master` (`910b1df4`)，仅打最小 Maleoon 920C 补丁（`floor.rs` 7 项可选特性 + workgroup 512、`derive.rs` / `check.rs` 放宽 `ShaderInt64`、`pass.rs` `DONT_CARE → CLEAR`、`texture.rs` / `device.rs` 访问器）。
  - 删除 `runtime/src/glass_renderer.rs`（2,079 行），彻底删掉并重写 `runtime/src/metal_objc.rs`（5,585 → 1,180 行），改用 `Instance::new` 绕过鸿蒙 `MUSL-LDSO` 对绝对路径 `/system/lib64/libvulkan.so` 的命名空间拦截。
  - `native/platform/vpm_simulator.cpp` 将 `MercuryPosterExtension`/`InfographPoster`/`PhotosPoster`/`PosterBoard`/`dasd` 加入前台优先槽位。
- **真机实测（`MRT-AL10`，`vCode 1000425`）**：
  - `Registered shared Vulkan MTLDevice ok=1`：`SpringBoard`(25)、`backboardd`(31)、`PosterBoard`(52)、`CollectionsPoster`(124)、`InfographPoster`(129)、`MercuryPosterExtension`(131)。
  - `SimMemStats#5`：`procs=51, thr=568, VmRSS=5306 MB, PSS=2259 MB, MemAvail=5354 MB, vmas=34,116, bgReclaimed=1056 MB/13`。
  - 0 GPU Reset，0 `VK_ERROR_DEVICE_LOST`，0 `40601000`；用户确认小组件圆角与控制中心原生毛玻璃已生效。
- **新发现待修**：
  - `PosterBoard` (`pid=52`) 在 `MercuryPosterExtension` 启动 0.3s 后触发 `Workqueue SIGTRAP: 'Invalid condition not satisfying: switcherConfig'`；
  - 图标白边待排查（关注 `DualSrcBlend` 或图标混合/alpha 预乘）。
