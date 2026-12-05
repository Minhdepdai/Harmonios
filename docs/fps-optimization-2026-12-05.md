# 2026-12-05 真机帧率优化：零拷贝 `VK_OHOS_surface` Vulkan Swapchain 与 `walk` 减负

## 1. 目标与结论

- **测试设备**：HarmonyOS 真机 MRT-AL10（`10.0.0.140:37269`，Maleoon Vulkan，`1272×2860`）。
- **验证候选**：`runtime-v4`（`artifacts/fps-direct-blit-20261205/runtime-v4/runtime-1000041.hsp`，SHA-256 `9fcd9f9c0188c86cc5e0a923834bc134e0ba511041da9320a3831593d6952b4c`）。
- **`external_refs/metal2vulkan` 改动**：**0 行**（完全基于其现有公开 interop API：`DeviceOptions`、`Device::raw`、`Device::enables_extension`、`Device::with_loader_word`、`Texture::vk_image`、`CommandBuffer::encode_signal_vk_semaphore`、`CommandQueue::with_vk_queue`）。

### 真机前后对比（MRT-AL10）

| 应用 / 场景 | 版本 | 中位帧间隔 / FPS | 平均帧间隔 / FPS | P95 帧间隔 | `<=16.7ms` (60+ FPS) 占比 | `getBytes` 耗时 | `OHNativeWindow` CPU 拷贝 | `sync_fallback` 比例 |
|---|---|---|---|---|---|---|---|---|
| `SwiftUI Toggle`（6 次点击） | Baseline (`runtime-v3` 旧基线) | `29.03ms` (`34.4 FPS`) | `45.69ms` (`21.9 FPS`) | `134.79ms` | `0 / 64` (`0.0%`) | `21.3ms` | `7.0ms` | `36%` (`10/28`) |
| `SwiftUI Toggle`（6 次点击） | `runtime-v2b`（Vulkan Swapchain） | `14.71ms` (`68.0 FPS`) | `18.57ms` (`53.9 FPS`) | `54.56ms` | `420 / 564` (`74.5%`) | `0.0ms` | `0.0ms` (`vkCmdBlitImage ~1.6ms`) | `0%` |
| `SwiftUI Toggle`（6 次点击） | **`runtime-v4`（Swapchain + walk 优化）** | **`13.71ms` (`72.9 FPS`)** | **`17.13ms` (`58.4 FPS`)** | **`44.57ms`** | **`519 / 648` (`80.1%`)** | **`0.0ms`** | **`0.0ms` (`vkCmdBlitImage ~1.6ms`)** | **`0%`** |
| `Packing List`（热态交互） | Baseline（3 行） | `27.59ms` (`36.2 FPS`) | `42.83ms` (`23.3 FPS`) | `139.67ms` | `0 / 35` (`0.0%`) | `~21ms` | `~7ms` | 存在 |
| `Packing List`（恢复期） | `runtime-v2b`（4 行） | `18.82ms` (`53.1 FPS`) | `23.07ms` (`43.3 FPS`) | `61.13ms` | `65 / 226` (`28.8%`) | `0.0ms` | `0.0ms` (`vkCmdBlitImage ~1.4ms`) | `0%` |
| `Packing List`（热态 8 次点击） | **`runtime-v4`（7–8 行，`~75` 图层）** | **`23.99ms` (`41.7 FPS`)** | **`32.88ms` (`30.4 FPS`)** | **`82.14ms`** | `0 / 111` (`min=17.16ms`) | **`0.0ms`** | **`0.0ms` (`vkCmdBlitImage ~1.8ms`)** | **`0%`** |

> 注：`SwiftUI Toggle` 实测峰值帧间隔达 `6.11ms`（163 FPS），中位 FPS 提升 **+112%（2.12x）**，平均 FPS 提升 **+167%（2.67x）**，P95 延迟降低 **-66.9%**。`Packing List` 在持久化数据增长至 7–8 行（图层数翻倍以上）的情况下仍保持中位 `41.7 FPS`、P95 降低 **-41.2%**、`scenePaintFailures = 0`。

---

## 2. 根因分析与演进（含失败实验与踩坑记录）

### 2.1 基线瓶颈
- `hiperf` 采样确认 `<metal2vulkan_runtime::texture::Texture>::read_region` 为头号 CPU 热点（14.23% self）。
- `SwiftUI Toggle` 基线中：`async_readback getBytes` 中位 `21.3ms`，`async_present` 中位 `7.0ms`（且因 `handle->virAddr == 0` 每帧重复 `mmap`/`munmap` + 2860 次按行拷贝），`sync_fallback` 占比高达 36% 导致 `p95 = 134.8ms`。

### 2.2 失败实验 1：`runtime-v1` 直接读取 `MTLBuffer(StorageMode::Shared)` 导致 `present` 退化至 126.6ms
- 在 `runtime-v1` 中，尝试用 `copy_from_texture_to_buffer` 直接拷贝到 `Shared` `MTLBuffer` 后由 CPU 直接 `memcpy` 进 `OHNativeWindow`：
  - `sync_fallback` 归零，但 `async_buffer present` 从 `7.0ms` 暴涨至 **`126.6ms`**（帧率掉至 `7.3 FPS`）。
  - 同包关闭开关 `harmonios-direct-buffer-blit=0` 后，`async_present` 反而从基线 `7.0ms` 降至 **`4.7ms`（-33%）**，100% 隔离出两件事：
    1. `MapNativeBufferCached`（缓存 `mmap`）+ 同 stride 单次 `memcpy` + 1/32 后台留存拷贝本身是净收益（保留作为非 Swapchain 回退路径）。
    2. 在 MRT-AL10 上，CPU 直接从该 `VkBuffer` 映射读取并写入 `OHNativeWindow` DMA-BUF 落在慢速未缓存路径（~115 MB/s）。
  - **恢复方法**：将 `DirectBufferBlitEnabled()` 默认改为 `false`，并转向零拷贝 Vulkan Swapchain。

### 2.3 突破方案：零拷贝 `VK_OHOS_surface` + `VK_KHR_swapchain` 直出
- 实测 MRT-AL10 `/system/lib64/libvulkan.so` 导出 `VK_OHOS_surface`、`VK_KHR_swapchain`、`vkCreateSurfaceOHOS`，`VkSurfaceCreateInfoOHOS` 的 `sType = 1000685000`（见 OHOS SDK `vulkan_ohos.h` / `vulkan_core.h`）。
- 新增 [runtime/src/ohos_swapchain.rs](../runtime/src/ohos_swapchain.rs) 并在 [runtime/src/metal_objc.rs](../runtime/src/metal_objc.rs) 启用 `VK_KHR_surface` + `VK_OHOS_surface` + 可选 `VK_KHR_swapchain`（不可用时自动回退）：
  - 在 MRT-AL10 上实际协商结果：
    `Vulkan swapchain active: fmt=R8G8B8A8_UNORM mode=MAILBOX imgs=4 extent=1272x2860 blit=1 modes=[MAILBOX, FIFO]`。
  - 当 swapchain 为 `B8G8R8A8_UNORM` 且尺寸一致时走 `vkCmdCopyImage`；当驱动仅暴露 `R8G8B8A8_UNORM`（如 Maleoon）时自动走 `vkCmdBlitImage` 硬件完成 `BGRA -> RGBA` 通道转换（单帧 GPU 提交与呈现仅 `~1.3–1.8ms`，彻底消除 `21.3ms` `getBytes` 与 `7.0ms` `OHNativeWindow` 拷贝）。
  - 通过 `sync_cmd.encode_signal_vk_semaphore(src_ready_sem)` + `wait_until_scheduled()` 严格保证 `CARenderer::endFrame` 的批次已提交到 `vk_queue` 并在 GPU 侧先于 `vkCmdBlitImage` 完成；3 槽 `in_flight_fences` + 按 `image_index` 索引的 `present_semaphores` 与 `images_in_flight` 避免信号量复用竞争。
  - 生命周期：在 `hm_harmony_surface_detach()`、`hm_harmony_surface_attach()` 换窗口以及 `~GuestSurfaceState()` 中，严格在 `OHNativeWindow` 销毁前释放 `VkSwapchainKHR` 和 `VkSurfaceKHR`，并通过 `OH_NativeWindow_NativeObjectReference` 持有引用；切回前台时避免 CPU `RequestBuffer` 触碰 Vulkan 占用的 `OHNativeWindow`，直接触发重绘（已实测 `Packing List` 切桌面再切回无黑屏无报错）。
  - 保留运行时 A/B 开关 `/data/storage/el2/base/files/harmonios-vk-swapchain`（默认 `1`，置 `0` 可回退到缓存 `mmap` 的异步读回路径）。

### 2.4 失败实验 2：`runtime-v3` `IsImageViewDelegate` ARM64 `BOOL` ABI 坑（已修复于 `runtime-v4`）
- 在 `runtime-v3` 中对 `scene_refresh.cpp` 的 `displayTree` 做减负优化后，`SwiftUI Toggle` 中位 FPS 进一步从 `68.0 -> 72.9 FPS`，但 `Packing List` 出现 `scenePaintFailures = 29760`。
- **根因**：
  1. `IsImageViewDelegate` 用返回 `void*` 的 `calls.callObjects(delegate, "isKindOfClass:", imageViewClass)` 检查结果是否为非空；ARM64 Objective-C `BOOL` 仅写低 8 位 `w0`，高 56 位残留非零值导致普通视图被误判为 `UIImageView` 并写入 `kindCache`，使 `PrepareGuestImageLayer` 异常失败。
  2. `needsDisplay` 被误移入 `if (auditThisLayer)` 导致首帧后 `queryPresentation` 丢失 `dirty` 信号。
- **修复（`runtime-v4`）**：改为严格的 `using IsKindOfClass = bool (*)(void *, void *, void *);` 调用签名，恢复 `needsDisplay` 查询，同时保留 `SceneGraphicsSymbol` 缓存、`UIImageView` / `CATintedImage` 类指针缓存、`PrepareGuestImageLayer` 与 `RasterizeBackingStore` 的 `delegate`/`layerClass`/`contents` 复用，以及 `CGDrawingLayer` 日志前置门控。修复后 `Packing List` `scenePaintFailures` 归零。

---

## 3. 关键变更文件

- [runtime/Cargo.toml](../runtime/Cargo.toml)、[runtime/src/lib.rs](../runtime/src/lib.rs)
- [runtime/src/ohos_swapchain.rs](../runtime/src/ohos_swapchain.rs)（新增，含 4 项单测）
- [runtime/src/metal_objc.rs](../runtime/src/metal_objc.rs)
- [native/graphics/ca_layer_renderer.h](../native/graphics/ca_layer_renderer.h)、[native/graphics/ca_renderer_probe.cpp](../native/graphics/ca_renderer_probe.cpp)
- [native/graphics/harmony_surface_state.h](../native/graphics/harmony_surface_state.h)、[native/graphics/harmony_surface.h](../native/graphics/harmony_surface.h)、[native/graphics/harmony_surface.cpp](../native/graphics/harmony_surface.cpp)
- [native/platform/execution_probe/session_state.h](../native/platform/execution_probe/session_state.h)、[native/platform/execution_probe/scene_refresh.cpp](../native/platform/execution_probe/scene_refresh.cpp)、[native/platform/execution_probe/scene_render.cpp](../native/platform/execution_probe/scene_render.cpp)、[native/platform/execution_probe/scene_events.cpp](../native/platform/execution_probe/scene_events.cpp)

---

## 4. 验证证据

1. **视觉与切回验证**（MRT-AL10 截屏逐张检查，色彩/文字/开关/列表/中文项均准确无倒置与红蓝反色）：
   - `artifacts/fps-direct-blit-20261205/v4/toggle.jpeg`
   - `artifacts/fps-direct-blit-20261205/v4/packing.jpeg`
   - `artifacts/fps-direct-blit-20261205/v4/packing_resumed.jpeg`（切至桌面后返回并继续交互）
2. **GPU 内存有界无泄漏**（`hidumper --mem <PID> --show-gpumem`）：
   - `SwiftUI Toggle` 连续 650 帧后：`GL = 208,179 kB`（`Total U(device) = 203 MB`，`DMA = 57,648 kB`）。
   - `Packing List` 连续 114+ 帧后：`GL = 138,220 kB`（`Total U(device) = 135 MB`，`DMA = 57,648 kB`）。
3. **本地全套回归测试全部通过**：
   - `RUSTC_WRAPPER="" cargo test --manifest-path runtime/Cargo.toml --lib`：**335 passed; 0 failed; 4 ignored**
   - `RUSTC_WRAPPER="" cargo test --manifest-path tools/converter/Cargo.toml --bin harmonios`：**56 passed; 0 failed; 7 ignored**
   - `RUSTC_WRAPPER="" python3 tools/run_renderer_checks.py`：**scenes 0, 1, 2 全部通过，0 mismatched pixels**

## 5. 后续可继续优化方向

- `Packing List` 7–8 行（~75 层）时 `walk` 占 `~8ms`（含 `PrepareFlatLayer` 每层 3 次 filter 查询与每层 `layoutIfNeeded`），后续若要将多行列表继续推至 60+ FPS，可按层缓存或仅在 dirty 子树上执行 `PrepareFlatLayer` / `layoutIfNeeded`。
- 留意真机 `/data/app/el2/100/base/fun.oboard.hamintosh/files/` 中历史上遗留的 `harmonios-driver-ms`（16ms）与 `harmonios-performance`（`skip-layer-display`，每帧打印 5 行 `HarmoniosPerf`）控制文件；生产或进一步冲刺 120Hz 时建议清理评估。
