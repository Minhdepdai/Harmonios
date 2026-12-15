#include "harmony_surface.h"
#include "bgra_frame.h"
#include "frame_diagnostics.h"
#include "harmony_surface_state.h"
#include "../platform/execution_probe/session_state.h"

#include "hm_log.h"
#if defined(__OHOS__)
#include <native_window/buffer_handle.h>
#include <native_buffer/buffer_common.h>
#include <native_buffer/native_buffer.h>
#include <native_window/external_window.h>

#include <native_drawing/drawing_bitmap.h>
#include <native_drawing/drawing_brush.h>
#include <native_drawing/drawing_canvas.h>
#include <native_drawing/drawing_font.h>
#include <native_drawing/drawing_pen.h>
#include <native_drawing/drawing_point.h>
#include <native_drawing/drawing_rect.h>
#include <native_drawing/drawing_text_blob.h>
#include <native_drawing/drawing_typeface.h>
#include <native_drawing/drawing_types.h>
#elif defined(__ANDROID__)
#include <android/native_window.h>
#endif

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstring>
#include <dlfcn.h>
#include <limits>
#include <mutex>
#include <thread>
#include <time.h>
#include <vector>
#include <sys/mman.h>
#include <unistd.h>

extern "C" {
bool hm_vpm_is_simulator_mode();
bool hm_metal_objc_swapchain_supported(uint64_t device);
uint64_t hm_metal_objc_swapchain_create(uint64_t device, uint64_t queue,
    void *native_window, uint32_t width, uint32_t height, char *info_out, size_t info_len);
int32_t hm_metal_objc_swapchain_present(uint64_t swapchain, uint64_t queue, uint64_t texture);
int32_t hm_metal_objc_swapchain_present_iosurface(uint64_t swapchain, uint64_t queue,
    uint32_t base_surface_id, const uint32_t *overlay_surface_ids, size_t overlay_count,
    bool direct_scanout);
void hm_metal_objc_swapchain_destroy(uint64_t swapchain);
uint64_t hm_metal_objc_get_shared_device();
uint64_t hm_metal_objc_get_shared_queue();
bool hm_metal_objc_device_raw_vk_handles(uint64_t device, uint64_t queue,
    struct HmVulkanSharedHandles *out);
void hm_sim_set_display_render_scale(float scale_factor);
float hm_sim_get_display_render_scale();
void hm_iokit_on_vsync_tick(uint64_t timestamp_ns, uint64_t period_ns, uint64_t seq,
    bool hardware_backed);
const char *hm_metal_objc_last_error();
}

namespace {
hm::graphics::GuestSurfaceState &Surface() {return *hm::probe::CurrentSession().surface;}
#if defined(__OHOS__)
OHNativeWindow *Window() {return static_cast<OHNativeWindow *>(Surface().window.get());}
constexpr int32_t kHostPixelFormatBgra = NATIVEBUFFER_PIXEL_FMT_BGRA_8888;
inline bool RetainHostWindow(void *win) { return win && OH_NativeWindow_NativeObjectReference(win) == 0; }
inline void CleanHostWindowCache(void *win) {
    if (win) (void)OH_NativeWindow_CleanCache(static_cast<OHNativeWindow *>(win));
}
#elif defined(__ANDROID__)
ANativeWindow *Window() {return static_cast<ANativeWindow *>(Surface().window.get());}
constexpr int32_t kHostPixelFormatBgra = WINDOW_FORMAT_RGBA_8888;
inline bool RetainHostWindow(void *win) {
    if (!win) return false;
    ANativeWindow_acquire(static_cast<ANativeWindow *>(win));
    return true;
}
inline void CleanHostWindowCache(void *) {}
#else
void *Window() {return Surface().window.get();}
constexpr int32_t kHostPixelFormatBgra = 0;
inline bool RetainHostWindow(void *) { return false; }
inline void CleanHostWindowCache(void *) {}
#endif

#if defined(__OHOS__)
void UnmapNativeBuffer(void *addr, size_t size)
{
    if (addr && size) munmap(addr, size);
}

uint8_t *MapNativeBufferCached(hm::graphics::GuestSurfaceState &surface,
    OHNativeWindowBuffer *buffer, const BufferHandle *handle, bool &mappedTemp)
{
    mappedTemp = false;
    if (handle->virAddr) return static_cast<uint8_t *>(handle->virAddr);
    if (handle->fd < 0 || handle->size <= 0) return nullptr;
    const size_t mapSize = static_cast<size_t>(handle->size);
    for (const auto &entry : surface.mappedBuffers) {
        if (entry.buffer == buffer && entry.fd == handle->fd && entry.size == mapSize) {
            return entry.addr;
        }
    }
    void *raw = mmap(nullptr, mapSize, PROT_READ | PROT_WRITE, MAP_SHARED, handle->fd, 0);
    if (raw == MAP_FAILED) return nullptr;
    auto *addr = static_cast<uint8_t *>(raw);
    if (surface.mappedBuffers.size() >= 8) {
        surface.clearMappedBuffers();
    }
    surface.mappedBuffers.push_back({buffer, handle->fd, mapSize, addr, &UnmapNativeBuffer});
    return addr;
}

HmRenderSurfaceResult SubmitLocked(const uint8_t *pixels, size_t size,
    uint32_t width, uint32_t height, uint32_t stride, HmFrameSource source,bool replayed=false)
{
    if (!pixels || !width || !height || stride < width * 4)
        return {false, "invalid-frame"};

    auto &surface = Surface();
    if (!Window()) return {false, "surface-not-attached"};
    if (width != surface.width || height != surface.height) {
        if (hm_vpm_is_simulator_mode() &&
            OH_NativeWindow_NativeWindowHandleOpt(Window(), SET_BUFFER_GEOMETRY,
                static_cast<int32_t>(width), static_cast<int32_t>(height)) == 0) {
            surface.clearMappedBuffers();
            surface.width = width;
            surface.height = height;
        } else {
            return {false, "frame-geometry-mismatch"};
        }
    }

    OHNativeWindowBuffer *buffer = nullptr;
    int fence = -1;
    int reqErr = OH_NativeWindow_NativeWindowRequestBuffer(Window(), &buffer, &fence);
    if (reqErr != 0 || !buffer) {
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosRender",
            "PresentInternal: RequestBuffer failed err=%{public}d buffer=%{public}p", reqErr, buffer);
        return {false, "native-window-request-failed"};
    }
    if (fence >= 0) close(fence);

    BufferHandle *handle = OH_NativeWindow_GetBufferHandleFromNative(buffer);
    if (!handle || handle->stride <= 0 || handle->size <= 0 ||
            static_cast<uint32_t>(handle->stride) < width * 4) {
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosRender",
            "PresentInternal: Invalid buffer handle=%{public}p", handle);
        (void)OH_NativeWindow_NativeWindowAbortBuffer(Window(), buffer);
        return {false, "native-window-invalid-buffer"};
    }

    bool mappedTemp = false;
    uint8_t *mapped = MapNativeBufferCached(surface, buffer, handle, mappedTemp);
    const size_t dstSize = static_cast<size_t>(handle->size);
    const uint32_t dstStride = static_cast<uint32_t>(handle->stride);
    bool copied = false;
    if (mapped) {
        const size_t copyExtent = static_cast<size_t>(stride) * (height - 1) + static_cast<size_t>(width) * 4;
        if (stride == dstStride && copyExtent <= dstSize && copyExtent <= size) {
            // Fast path: source and OHNativeWindowBuffer share identical row stride
            // (e.g. 5120 bytes on MRT-AL10), collapsing 2860 row copies into 1 memcpy.
            std::memcpy(mapped, pixels, copyExtent);
            copied = true;
        } else {
            copied = hm_copy_bgra_frame(mapped, dstSize, dstStride, pixels, size, width, height, stride);
        }
    }
    if (!copied) {
        if (mappedTemp) munmap(mapped, dstSize);
        (void)OH_NativeWindow_NativeWindowAbortBuffer(Window(), buffer);
        return {false, "native-window-copy-failed"};
    }
    if (mappedTemp) munmap(mapped, dstSize);

    Region region {nullptr, 0};
    if (OH_NativeWindow_NativeWindowFlushBuffer(Window(), buffer, -1, region) != 0) {
        (void)OH_NativeWindow_NativeWindowAbortBuffer(Window(), buffer);
        return {false, "native-window-flush-failed"};
    }

    if (!replayed && (source == HM_FRAME_SOURCE_APPLE_TRANSACTION ||
            source == HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT)) {
        auto &presented = hm::probe::CurrentSession().appleFramePresented;
        if (!presented.load(std::memory_order_relaxed))
            presented.store(true, std::memory_order_release);
    }
    // Record frame provenance diagnostics
    hm_frame_diagnostics_record_visibility(source, width, height, stride,
        static_cast<uint32_t>(handle->stride),
        static_cast<uint32_t>(handle->format),
        pixels, size,true,replayed);

    static std::atomic<uint64_t> presentLogCount {0};
    const uint64_t logIndex = presentLogCount.fetch_add(1, std::memory_order_relaxed);
    if (logIndex < 8 || (logIndex & 63) == 0) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosRender",
            "PresentInternal: frame presented successfully to OHNativeWindow! w=%{public}u h=%{public}u stride=%{public}u/%{public}u virAddr=%{public}d",
            width, height, stride, dstStride, handle->virAddr ? 1 : 0);
    }

    return {true, "frame-presented"};
}
#elif defined(__ANDROID__)
HmRenderSurfaceResult SubmitLocked(const uint8_t *pixels, size_t size,
    uint32_t width, uint32_t height, uint32_t stride, HmFrameSource source, bool replayed = false)
{
    if (!pixels || !width || !height || stride < width * 4)
        return {false, "invalid-frame"};
    auto &surface = Surface();
    ANativeWindow *win = Window();
    if (!win) return {false, "surface-not-attached"};
    if (width != surface.width || height != surface.height) return {false, "frame-geometry-mismatch"};
    // On Android, ANativeWindow_lock connects the Surface to NATIVE_WINDOW_API_CPU,
    // which causes subsequent vkCreateAndroidSurfaceKHR calls to fail with
    // VK_ERROR_NATIVE_WINDOW_IN_USE_KHR. Skip CPU lock while Vulkan swapchain is active/pending.
    if (source != HM_FRAME_SOURCE_TEST_PIXELS && !surface.swapchainFailed &&
            std::getenv("HM_VULKAN_LOADER")) {
        return {true, "deferred-for-vk-swapchain"};
    }

    ANativeWindow_Buffer buf {};
    if (ANativeWindow_lock(win, &buf, nullptr) != 0 || !buf.bits) {
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosRender",
            "PresentInternal: ANativeWindow_lock failed");
        return {false, "native-window-request-failed"};
    }
    const uint32_t copyW = std::min<uint32_t>(width, static_cast<uint32_t>(buf.width));
    const uint32_t copyH = std::min<uint32_t>(height, static_cast<uint32_t>(buf.height));
    auto *dstBase = static_cast<uint8_t *>(buf.bits);
    const size_t dstStride = static_cast<size_t>(buf.stride) * 4;
    for (uint32_t y = 0; y < copyH; ++y) {
        const size_t srcOff = static_cast<size_t>(y) * stride;
        if (srcOff + static_cast<size_t>(copyW) * 4 > size) break;
        const uint8_t *srcRow = pixels + srcOff;
        uint8_t *dstRow = dstBase + static_cast<size_t>(y) * dstStride;
        for (uint32_t x = 0; x < copyW; ++x) {
            // Convert BGRA8888 -> RGBA8888 for Android ANativeWindow.
            dstRow[x * 4 + 0] = srcRow[x * 4 + 2];
            dstRow[x * 4 + 1] = srcRow[x * 4 + 1];
            dstRow[x * 4 + 2] = srcRow[x * 4 + 0];
            dstRow[x * 4 + 3] = srcRow[x * 4 + 3];
        }
    }
    if (ANativeWindow_unlockAndPost(win) != 0) {
        return {false, "native-window-flush-failed"};
    }
    auto &presented = hm::probe::CurrentSession().appleFramePresented;
    if ((source == HM_FRAME_SOURCE_APPLE_TRANSACTION ||
            source == HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT) &&
            !presented.load(std::memory_order_relaxed)) {
        presented.store(true, std::memory_order_release);
    }
    hm_frame_diagnostics_record_visibility(source, width, height, stride,
        static_cast<uint32_t>(dstStride), kHostPixelFormatBgra, pixels, size, true, replayed);
    return {true, "frame-presented"};
}
#else
HmRenderSurfaceResult SubmitLocked(const uint8_t *, size_t, uint32_t, uint32_t, uint32_t, HmFrameSource, bool = false)
{
    return {false, "unsupported-platform"};
}
#endif
HmRenderSurfaceResult PresentInternal(const uint8_t *pixels,size_t size,uint32_t width,uint32_t height,
    uint32_t stride,HmFrameSource source)
{
    if(!pixels||!width||!height||width>8192||height>8192||uint64_t(width)*4>stride||
            uint64_t(height-1)*stride+uint64_t(width)*4>size)return {false,"invalid-frame"};
    std::lock_guard<std::mutex> lock(Surface().mutex);
    auto &surface=Surface();
    if(hm::probe::CurrentSession().logicalPid) {
        const uint64_t bytes=uint64_t(width)*height*4;
        if(bytes>(64ULL<<20))return {false,"retained-frame-budget"};
        // The retained copy only supports re-present after backgrounding.
        // Refresh it on frame 1, geometry changes, background transitions, and
        // every 32nd frame so steady animation avoids an extra 14.5MB copy.
        ++surface.retainedFrameAttempts;
        const bool backgrounded = !surface.visible || !surface.window;
        if(backgrounded||(surface.retainedFrameAttempts&0x1F)==1||surface.lastPixels.size()!=bytes||
                surface.lastWidth!=width||surface.lastHeight!=height) {
            surface.lastPixels.resize(bytes);
            if(stride==width*4) {
                std::memcpy(surface.lastPixels.data(),pixels,bytes);
            } else {
                for(uint32_t row=0;row<height;++row)
                    std::memcpy(surface.lastPixels.data()+uint64_t(row)*width*4,pixels+uint64_t(row)*stride,width*4);
            }
            surface.lastWidth=width;surface.lastHeight=height;surface.lastStride=width*4;surface.lastSource=source;
        }
        if(backgrounded) {
            hm_frame_diagnostics_record_visibility(source,width,height,stride,width*4,
                kHostPixelFormatBgra,pixels,size,false,false);
            return {true,"background-frame-retained"};
        }
    }
    return SubmitLocked(pixels,size,width,height,stride,source);
}

}

struct HmRenderSurfaceResult hm_harmony_surface_present_owned_layer_snapshot(
    std::vector<uint8_t> &pixels, uint32_t width, uint32_t height)
{
    if (!width || !height || pixels.size() != static_cast<size_t>(width) * height * 4)
        return {false, "invalid-frame"};
    std::lock_guard<std::mutex> lock(Surface().mutex);
    auto &surface = Surface();
    if (!surface.visible || !surface.window) {
        return PresentInternal(pixels.data(), pixels.size(), width, height, width * 4,
            HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT);
    }
    surface.lastPixels.swap(pixels);
    surface.lastWidth = width;
    surface.lastHeight = height;
    surface.lastStride = width * 4;
    surface.lastSource = HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT;
    ++surface.retainedFrameAttempts;
    return SubmitLocked(surface.lastPixels.data(), surface.lastPixels.size(), width, height,
        width * 4, HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT);
}

bool hm_harmony_surface_is_attached()
{
    std::lock_guard<std::mutex> lock(Surface().mutex);
    return Window() != nullptr;
}

bool hm_harmony_surface_is_visible()
{
    std::lock_guard<std::mutex> lock(Surface().mutex);
    return Window() != nullptr && Surface().visible;
}

void hm_harmony_surface_destroy_swapchain()
{
    Surface().clearSwapchain();
}

void hm_harmony_surface_set_shared_device(uint64_t device, uint64_t queue)
{
    std::lock_guard<std::mutex> lock(Surface().mutex);
    if (device) Surface().sharedDeviceHandle = device;
    if (queue) Surface().sharedQueueHandle = queue;
}

bool hm_harmony_surface_get_vulkan_handles(struct HmVulkanSharedHandles *out)
{
    if (!out) return false;
    uint64_t dev = 0, q = 0;
    {
        std::lock_guard<std::mutex> lock(Surface().mutex);
        dev = Surface().sharedDeviceHandle;
        q = Surface().sharedQueueHandle;
    }
    if (!dev) {
        dev = hm_metal_objc_get_shared_device();
        if (dev) hm_harmony_surface_set_shared_device(dev, 0);
    }
    if (!q && dev) {
        q = hm_metal_objc_get_shared_queue();
        if (q) hm_harmony_surface_set_shared_device(dev, q);
    }
    if (!dev) return false;
    return hm_metal_objc_device_raw_vk_handles(dev, q, out);
}

void hm_harmony_surface_set_overlay_count(uint32_t count)
{
    {
        std::lock_guard<std::mutex> lock(Surface().mutex);
        Surface().overlayCount = count;
    }
    hm_game_mode_set_overlay_count(count);
}

uint32_t hm_harmony_surface_get_overlay_count()
{
    std::lock_guard<std::mutex> lock(Surface().mutex);
    return Surface().overlayCount;
}

void hm_harmony_surface_set_render_scale(float scale_factor)
{
    hm_sim_set_display_render_scale(scale_factor);
    const float actual = hm_sim_get_display_render_scale();
    std::lock_guard<std::mutex> lock(Surface().mutex);
    Surface().renderScale = actual;
}

float hm_harmony_surface_get_render_scale()
{
    return hm_sim_get_display_render_scale();
}

bool hm_harmony_surface_present_vk_texture(uint64_t device, uint64_t queue,
    uint64_t texture, uint32_t width, uint32_t height)
{
    if (!device || !queue || !texture || !width || !height) return false;

    auto &surface = Surface();
    void *retainedWindow = nullptr;
    uint32_t scWidth = 0, scHeight = 0;
    {
        std::lock_guard<std::mutex> lock(surface.mutex);
        if (!surface.visible || !Window() || !surface.width || !surface.height) {
            return false;
        }
        // Create the VK_OHOS_surface Swapchain at the native XComponent extent;
        // OhosSwapchain linearly upscales render-scaled source textures via vkCmdBlitImage.
        scWidth = surface.width;
        scHeight = surface.height;
        if (!RetainHostWindow(Window())) return false;
        retainedWindow = Window();
    }
    struct WindowReleaser {
        void *window = nullptr;
        ~WindowReleaser() {
            if (window) hm_harmony_surface_release_native_window(window);
        }
    } guard {retainedWindow};

    std::lock_guard<std::mutex> scLock(surface.swapchainMutex);
    if (surface.swapchainFailed && surface.swapchainWindow == retainedWindow) {
        return false;
    }

    auto destroyLocked = [&]() {
        if (surface.swapchainHandle && surface.destroySwapchain) {
            surface.destroySwapchain(surface.swapchainHandle);
        }
        surface.swapchainHandle = 0;
        if (surface.swapchainWindow && surface.releaseSwapchainWindow) {
            surface.releaseSwapchainWindow(surface.swapchainWindow);
        }
        surface.swapchainWindow = nullptr;
        surface.swapchainWidth = 0;
        surface.swapchainHeight = 0;
    };

    auto ensureCreated = [&]() -> bool {
        if (surface.swapchainHandle &&
                surface.swapchainWindow == retainedWindow &&
                surface.swapchainWidth == scWidth &&
                surface.swapchainHeight == scHeight) {
            return true;
        }
        destroyLocked();
        if (!hm_metal_objc_swapchain_supported(device)) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosRender",
                "Vulkan swapchain unsupported on device; using CPU readback");
            surface.swapchainFailed = true;
            surface.swapchainWindow = retainedWindow;
            surface.releaseSwapchainWindow = &hm_harmony_surface_release_native_window;
            guard.window = nullptr;
            return false;
        }
        // Clear any prior CPU-queued buffers before Vulkan WSI attaches.
        CleanHostWindowCache(retainedWindow);
        char info[256] {};
        const uint64_t sc = hm_metal_objc_swapchain_create(
            device, queue, retainedWindow, scWidth, scHeight, info, sizeof(info));
        if (!sc) {
            const char *err = hm_metal_objc_last_error();
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosRender",
                "Vulkan swapchain creation failed (%{public}s); falling back to CPU readback",
                err ? err : "unknown");
            surface.swapchainFailed = true;
            surface.swapchainWindow = retainedWindow;
            surface.releaseSwapchainWindow = &hm_harmony_surface_release_native_window;
            guard.window = nullptr;
            return false;
        }
        surface.swapchainHandle = sc;
        surface.swapchainWindow = retainedWindow;
        surface.swapchainWidth = scWidth;
        surface.swapchainHeight = scHeight;
        surface.swapchainUsed = true;
        surface.swapchainFailed = false;
        surface.destroySwapchain = &hm_metal_objc_swapchain_destroy;
        surface.releaseSwapchainWindow = &hm_harmony_surface_release_native_window;
        guard.window = nullptr; // ownership transferred to GuestSurfaceState
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosRender",
            "Vulkan swapchain active: %{public}s", info);
        return true;
    };

    if (!ensureCreated()) return false;
    int32_t res = hm_metal_objc_swapchain_present(surface.swapchainHandle, queue, texture);
    if (res == 2) {
        // VK_ERROR_OUT_OF_DATE_KHR: recreate once and retry.
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosRender",
            "Vulkan swapchain out-of-date; recreating");
        if (!guard.window && RetainHostWindow(retainedWindow)) {
            guard.window = retainedWindow;
        }
        if (guard.window) {
            destroyLocked();
            if (ensureCreated()) {
                res = hm_metal_objc_swapchain_present(surface.swapchainHandle, queue, texture);
            }
        }
    }
    if (res < 0 || res == 2) {
        const char *err = hm_metal_objc_last_error();
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosRender",
            "Vulkan swapchain present failed res=%{public}d err=%{public}s",
            res, err ? err : "unknown");
        destroyLocked();
        return false;
    }

    auto &presented = hm::probe::CurrentSession().appleFramePresented;
    if (!presented.load(std::memory_order_relaxed)) {
        presented.store(true, std::memory_order_release);
    }
    hm_frame_diagnostics_record_gpu_present(HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT,
        width, height, width * 4, kHostPixelFormatBgra);
    return true;
}

bool hm_harmony_surface_present_iosurface_gpu(uint32_t /*swap_id*/, uint32_t base_surface_id,
    const uint32_t *overlay_surface_ids, size_t overlay_count, bool direct_scanout)
{
    if (!base_surface_id) return false;

    auto &surface = Surface();
    void *retainedWindow = nullptr;
    uint32_t scWidth = 0, scHeight = 0;
    uint64_t device = 0, queue = 0;
    static std::atomic<uint32_t> s_gpuFailLogs {0};
    auto logGpuFail = [&](const char *why) {
        if (s_gpuFailLogs.fetch_add(1, std::memory_order_relaxed) < 5) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosRender",
                "GPU zero-copy present fallback: %{public}s sid=%{public}u w=%{public}u h=%{public}u dev=%{public}llu q=%{public}llu err=%{public}s",
                why, base_surface_id, scWidth, scHeight,
                (unsigned long long)device, (unsigned long long)queue,
                hm_metal_objc_last_error() ? hm_metal_objc_last_error() : "");
        }
    };
    {
        std::lock_guard<std::mutex> lock(surface.mutex);
        if (!surface.visible || !Window() || !surface.width || !surface.height) {
            logGpuFail("surface-not-ready");
            return false;
        }
        scWidth = surface.width;
        scHeight = surface.height;
        device = surface.sharedDeviceHandle;
        queue = surface.sharedQueueHandle;
        if (surface.overlayCount > 0) {
            direct_scanout = false;
        }
        if (!RetainHostWindow(Window())) { logGpuFail("retain-window-failed"); return false; }
        retainedWindow = Window();
    }
    struct WindowReleaser {
        void *window = nullptr;
        ~WindowReleaser() {
            if (window) hm_harmony_surface_release_native_window(window);
        }
    } guard {retainedWindow};

    if (!device) {
        device = hm_metal_objc_get_shared_device();
        if (device) hm_harmony_surface_set_shared_device(device, 0);
    }
    if (!queue && device) {
        queue = hm_metal_objc_get_shared_queue();
        if (queue) hm_harmony_surface_set_shared_device(device, queue);
    }
    if (!device || !queue) { logGpuFail("no-shared-device-or-queue"); return false; }

    std::lock_guard<std::mutex> scLock(surface.swapchainMutex);
    if (surface.swapchainFailed && surface.swapchainWindow == retainedWindow) {
        logGpuFail("swapchain-marked-failed");
        return false;
    }

    auto destroyLocked = [&]() {
        if (surface.swapchainHandle && surface.destroySwapchain) {
            surface.destroySwapchain(surface.swapchainHandle);
        }
        surface.swapchainHandle = 0;
        if (surface.swapchainWindow && surface.releaseSwapchainWindow) {
            surface.releaseSwapchainWindow(surface.swapchainWindow);
        }
        surface.swapchainWindow = nullptr;
        surface.swapchainWidth = 0;
        surface.swapchainHeight = 0;
    };

    auto ensureCreated = [&]() -> bool {
        if (surface.swapchainHandle &&
                surface.swapchainWindow == retainedWindow &&
                surface.swapchainWidth == scWidth &&
                surface.swapchainHeight == scHeight) {
            return true;
        }
        destroyLocked();
        if (!hm_metal_objc_swapchain_supported(device)) {
            logGpuFail("swapchain-unsupported");
            surface.swapchainFailed = true;
            surface.swapchainWindow = retainedWindow;
            surface.releaseSwapchainWindow = &hm_harmony_surface_release_native_window;
            guard.window = nullptr;
            return false;
        }
        CleanHostWindowCache(retainedWindow);
        char info[256] {};
        const uint64_t sc = hm_metal_objc_swapchain_create(
            device, queue, retainedWindow, scWidth, scHeight, info, sizeof(info));
        if (!sc) {
            logGpuFail("swapchain-create-failed");
            surface.swapchainFailed = true;
            surface.swapchainWindow = retainedWindow;
            surface.releaseSwapchainWindow = &hm_harmony_surface_release_native_window;
            guard.window = nullptr;
            return false;
        }
        surface.swapchainHandle = sc;
        surface.swapchainWindow = retainedWindow;
        surface.swapchainWidth = scWidth;
        surface.swapchainHeight = scHeight;
        surface.swapchainUsed = true;
        surface.swapchainFailed = false;
        surface.destroySwapchain = &hm_metal_objc_swapchain_destroy;
        surface.releaseSwapchainWindow = &hm_harmony_surface_release_native_window;
        guard.window = nullptr;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosRender",
            "Vulkan HWC Direct-Scanout swapchain active: %{public}s", info);
        return true;
    };

    if (!ensureCreated()) return false;
    int32_t res = hm_metal_objc_swapchain_present_iosurface(
        surface.swapchainHandle, queue, base_surface_id, overlay_surface_ids,
        overlay_count, direct_scanout);
    if (res == 2) {
        if (!guard.window && RetainHostWindow(retainedWindow)) {
            guard.window = retainedWindow;
        }
        if (guard.window) {
            destroyLocked();
            if (ensureCreated()) {
                res = hm_metal_objc_swapchain_present_iosurface(
                    surface.swapchainHandle, queue, base_surface_id, overlay_surface_ids,
                    overlay_count, direct_scanout);
            }
        }
    }
    if (res < 0 || res == 2) {
        logGpuFail("swapchain-present-failed");
        destroyLocked();
        return false;
    }

    {
        std::lock_guard<std::mutex> lock(surface.mutex);
        if (direct_scanout) {
            ++surface.directScanoutFrames;
        } else {
            ++surface.gpuCompositeFrames;
        }
    }
    auto &presented = hm::probe::CurrentSession().appleFramePresented;
    if (!presented.load(std::memory_order_relaxed)) {
        presented.store(true, std::memory_order_release);
    }
    hm_frame_diagnostics_record_gpu_present(HM_FRAME_SOURCE_APPLE_TRANSACTION,
        scWidth, scHeight, scWidth * 4, kHostPixelFormatBgra);
    return true;
}

// ============================================================================
// Real 120Hz OH_NativeVSync Pacing Driver (with Portable Monotonic Fallback)
// ============================================================================
namespace {
struct HarmonyVsyncDriver {
    std::mutex mutex;
    std::atomic<bool> running {false};
    std::atomic<uint32_t> targetHz {120};
    std::atomic<uint64_t> lastTimestampNs {0};
    std::atomic<uint64_t> periodNs {8333333ULL};
    std::atomic<uint64_t> tickCount {0};
    std::atomic<bool> hwBacked {false};
    HmVsyncTickCallback callback = nullptr;
    void *userData = nullptr;
    std::thread fallbackThread;

#if defined(__OHOS__)
    struct OhosVSyncRange {
        int32_t min;
        int32_t max;
        int32_t expected;
    };
    using VSyncCb = void (*)(long long timestamp, void *data);
    using CreateFn = void *(*)(const char *name, unsigned int length);
    using DestroyFn = void (*)(void *vsync);
    using RequestFn = int (*)(void *vsync, VSyncCb cb, void *data);
    using SetRangeFn = int (*)(void *vsync, OhosVSyncRange *range);
    using GetPeriodFn = int (*)(void *vsync, long long *period);
    using DVSyncFn = int (*)(void *vsync, bool enable);

    void *vsyncHandle = nullptr;
    DestroyFn destroyFn = nullptr;
    RequestFn requestFn = nullptr;
    SetRangeFn setRangeFn = nullptr;
    GetPeriodFn getPeriodFn = nullptr;
    DVSyncFn dvSyncFn = nullptr;
#endif
};

HarmonyVsyncDriver &VsyncDriver()
{
    static HarmonyVsyncDriver driver;
    return driver;
}

uint64_t MonotonicClockNs()
{
    timespec ts {};
    if (clock_gettime(CLOCK_MONOTONIC, &ts) == 0) {
        return static_cast<uint64_t>(ts.tv_sec) * 1000000000ULL +
               static_cast<uint64_t>(ts.tv_nsec);
    }
    return 0;
}

#if defined(__OHOS__)
void OnOhosNativeVsyncFrame(long long timestamp, void *data)
{
    auto *drv = static_cast<HarmonyVsyncDriver *>(data);
    if (!drv || !drv->running.load(std::memory_order_acquire)) return;

    const uint64_t tsNs = timestamp > 0 ? static_cast<uint64_t>(timestamp) : MonotonicClockNs();
    long long rawPeriod = 0;
    if (drv->getPeriodFn && drv->vsyncHandle &&
            drv->getPeriodFn(drv->vsyncHandle, &rawPeriod) == 0 && rawPeriod > 0) {
        drv->periodNs.store(static_cast<uint64_t>(rawPeriod), std::memory_order_release);
    }
    const uint64_t period = drv->periodNs.load(std::memory_order_acquire);
    const uint64_t seq = drv->tickCount.fetch_add(1, std::memory_order_acq_rel) + 1;
    drv->lastTimestampNs.store(tsNs, std::memory_order_release);

    hm_iokit_on_vsync_tick(tsNs, period, seq, true);
    if (drv->callback) {
        drv->callback(tsNs, period, seq, drv->userData);
    }
    if (drv->running.load(std::memory_order_acquire) && drv->requestFn && drv->vsyncHandle) {
        (void)drv->requestFn(drv->vsyncHandle, &OnOhosNativeVsyncFrame, drv);
    }
}
#endif
} // namespace

bool hm_harmony_vsync_start(uint32_t target_hz, HmVsyncTickCallback cb, void *user_data)
{
    auto &drv = VsyncDriver();
    std::lock_guard<std::mutex> lock(drv.mutex);
    const uint32_t clampedHz = std::clamp<uint32_t>(target_hz ? target_hz : 120u, 30u, 240u);
    drv.targetHz.store(clampedHz, std::memory_order_release);
    drv.periodNs.store(1000000000ULL / clampedHz, std::memory_order_release);
    drv.callback = cb;
    drv.userData = user_data;

    if (drv.running.load(std::memory_order_acquire)) {
        return true;
    }
    drv.running.store(true, std::memory_order_release);

#if defined(__OHOS__)
    if (void *vsLib = dlopen("libnative_vsync.so", RTLD_NOW | RTLD_LOCAL)) {
        auto createFn = reinterpret_cast<HarmonyVsyncDriver::CreateFn>(
            dlsym(vsLib, "OH_NativeVSync_Create"));
        drv.destroyFn = reinterpret_cast<HarmonyVsyncDriver::DestroyFn>(
            dlsym(vsLib, "OH_NativeVSync_Destroy"));
        drv.requestFn = reinterpret_cast<HarmonyVsyncDriver::RequestFn>(
            dlsym(vsLib, "OH_NativeVSync_RequestFrame"));
        drv.setRangeFn = reinterpret_cast<HarmonyVsyncDriver::SetRangeFn>(
            dlsym(vsLib, "OH_NativeVSync_SetExpectedFrameRateRange"));
        drv.getPeriodFn = reinterpret_cast<HarmonyVsyncDriver::GetPeriodFn>(
            dlsym(vsLib, "OH_NativeVSync_GetPeriod"));
        drv.dvSyncFn = reinterpret_cast<HarmonyVsyncDriver::DVSyncFn>(
            dlsym(vsLib, "OH_NativeVSync_DVSyncSwitch"));
        if (createFn && drv.requestFn) {
            constexpr const char kName[] = "HarmoniosIOMFB";
            if (void *vs = createFn(kName, static_cast<unsigned int>(sizeof(kName) - 1))) {
                drv.vsyncHandle = vs;
                if (drv.setRangeFn) {
                    HarmonyVsyncDriver::OhosVSyncRange range {
                        static_cast<int32_t>(std::min<uint32_t>(60u, clampedHz)),
                        static_cast<int32_t>(clampedHz),
                        static_cast<int32_t>(clampedHz),
                    };
                    (void)drv.setRangeFn(vs, &range);
                }
                if (drv.dvSyncFn) {
                    (void)drv.dvSyncFn(vs, true);
                }
                if (drv.requestFn(vs, &OnOhosNativeVsyncFrame, &drv) == 0) {
                    drv.hwBacked.store(true, std::memory_order_release);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosRender",
                        "OH_NativeVSync 120Hz hardware driver started targetHz=%{public}u", clampedHz);
                    return true;
                }
                if (drv.destroyFn) drv.destroyFn(vs);
                drv.vsyncHandle = nullptr;
            }
        }
    }
#endif

    // Portable monotonic fallback timer when OH_NativeVSync is unavailable.
    drv.hwBacked.store(false, std::memory_order_release);
    drv.fallbackThread = std::thread([&drv]() {
        while (drv.running.load(std::memory_order_acquire)) {
            const uint32_t hz = drv.targetHz.load(std::memory_order_acquire);
            const uint64_t period = 1000000000ULL / std::max<uint32_t>(hz, 30u);
            std::this_thread::sleep_for(std::chrono::nanoseconds(period));
            if (!drv.running.load(std::memory_order_acquire)) break;
            const uint64_t tsNs = MonotonicClockNs();
            const uint64_t seq = drv.tickCount.fetch_add(1, std::memory_order_acq_rel) + 1;
            drv.lastTimestampNs.store(tsNs, std::memory_order_release);
            drv.periodNs.store(period, std::memory_order_release);
            hm_iokit_on_vsync_tick(tsNs, period, seq, false);
            if (drv.callback) {
                drv.callback(tsNs, period, seq, drv.userData);
            }
        }
    });
    return true;
}

void hm_harmony_vsync_stop()
{
    auto &drv = VsyncDriver();
    std::thread toJoin;
    {
        std::lock_guard<std::mutex> lock(drv.mutex);
        drv.running.store(false, std::memory_order_release);
#if defined(__OHOS__)
        if (drv.vsyncHandle && drv.destroyFn) {
            drv.destroyFn(drv.vsyncHandle);
            drv.vsyncHandle = nullptr;
        }
#endif
        if (drv.fallbackThread.joinable()) {
            toJoin = std::move(drv.fallbackThread);
        }
        drv.callback = nullptr;
        drv.userData = nullptr;
    }
    if (toJoin.joinable()) {
        toJoin.join();
    }
}

void hm_harmony_vsync_set_target_hz(uint32_t target_hz)
{
    auto &drv = VsyncDriver();
    const uint32_t clampedHz = std::clamp<uint32_t>(target_hz ? target_hz : 120u, 30u, 240u);
    drv.targetHz.store(clampedHz, std::memory_order_release);
    drv.periodNs.store(1000000000ULL / clampedHz, std::memory_order_release);
#if defined(__OHOS__)
    std::lock_guard<std::mutex> lock(drv.mutex);
    if (drv.vsyncHandle && drv.setRangeFn) {
        HarmonyVsyncDriver::OhosVSyncRange range {
            static_cast<int32_t>(std::min<uint32_t>(60u, clampedHz)),
            static_cast<int32_t>(clampedHz),
            static_cast<int32_t>(clampedHz),
        };
        (void)drv.setRangeFn(drv.vsyncHandle, &range);
    }
#endif
}

uint64_t hm_harmony_vsync_get_last_timestamp_ns()
{
    return VsyncDriver().lastTimestampNs.load(std::memory_order_acquire);
}

uint64_t hm_harmony_vsync_get_period_ns()
{
    return VsyncDriver().periodNs.load(std::memory_order_acquire);
}

uint64_t hm_harmony_vsync_get_tick_count()
{
    return VsyncDriver().tickCount.load(std::memory_order_acquire);
}

bool hm_harmony_surface_get_geometry(uint32_t *width, uint32_t *height)
{
    std::lock_guard<std::mutex> lock(Surface().mutex);
    if ((!Window() && !hm::probe::CurrentSession().logicalPid) || !Surface().width || !Surface().height) return false;
    if (width) *width = Surface().width;
    if (height) *height = Surface().height;
    return true;
}

HmRenderSurfaceResult hm_harmony_surface_attach(const char *surface_id,
    uint32_t width, uint32_t height)
{
#if defined(__OHOS__)
    if (!surface_id || !*surface_id || !width || !height || width > 8192 || height > 8192)
        return {false, "invalid-surface-geometry"};
    uint64_t parsed = 0;
    for (const char *digit = surface_id; *digit; ++digit) {
        if (*digit < '0' || *digit > '9') return {false, "invalid-surface-id"};
        const uint64_t value = static_cast<uint64_t>(*digit - '0');
        if (parsed > (std::numeric_limits<uint64_t>::max() - value) / 10)
            return {false, "invalid-surface-id"};
        parsed = parsed * 10 + value;
    }
    if (parsed == 0) return {false, "invalid-surface-id"};

    {
        std::lock_guard<std::mutex> lock(Surface().mutex);
        if (Surface().id == parsed && Surface().window &&
                Surface().width == width && Surface().height == height) {
            return {true, "surface-reused"};
        }
    }

    OHNativeWindow *window = nullptr;
    if (OH_NativeWindow_CreateNativeWindowFromSurfaceId(parsed, &window) != 0 || !window)
        return {false, "native-window-create-failed"};
    if (OH_NativeWindow_NativeWindowHandleOpt(window, SET_BUFFER_GEOMETRY,
            static_cast<int32_t>(width), static_cast<int32_t>(height)) != 0) {
        OH_NativeWindow_DestroyNativeWindow(window);
        return {false, "native-window-geometry-failed"};
    }
    if (OH_NativeWindow_NativeWindowHandleOpt(window, SET_FORMAT,
            static_cast<int32_t>(NATIVEBUFFER_PIXEL_FMT_BGRA_8888)) != 0) {
        OH_NativeWindow_DestroyNativeWindow(window);
        return {false, "native-window-format-failed"};
    }
    const uint64_t usage = NATIVEBUFFER_USAGE_CPU_READ | NATIVEBUFFER_USAGE_CPU_WRITE |
        NATIVEBUFFER_USAGE_MEM_DMA | NATIVEBUFFER_USAGE_HW_RENDER | NATIVEBUFFER_USAGE_HW_TEXTURE;
    (void)OH_NativeWindow_NativeWindowHandleOpt(window, SET_USAGE, usage);
    (void)OH_NativeWindow_NativeWindowHandleOpt(window, SET_SWAP_INTERVAL, 1);
    (void)OH_NativeWindow_NativeWindowHandleOpt(window, SET_TIMEOUT, 250);

    hm_harmony_surface_destroy_swapchain();
    std::shared_ptr<void> previous;
    {
        std::lock_guard<std::mutex> lock(Surface().mutex);
        Surface().clearMappedBuffers();
        Surface().swapchainFailed = false;
        previous=std::move(Surface().window);
        Surface().window=std::shared_ptr<void>(window,[](void *raw) {
            auto *owned=static_cast<OHNativeWindow *>(raw);
            OH_NativeWindow_CleanCache(owned);OH_NativeWindow_DestroyNativeWindow(owned);
        });
        Surface().id=parsed;
        Surface().width=width;Surface().height=height;
    }
    {
        auto &session = hm::probe::CurrentSession();
        session.guestSurfaceNeedsPresent.store(true, std::memory_order_release);
        session.sceneNeedsFrame.store(true, std::memory_order_release);
        if (session.frameSchedule) hm_frame_schedule_arm_settle(session.frameSchedule);
    }
    return {true, "surface-attached"};
#else
    (void)surface_id; (void)width; (void)height;
    return {false, "unsupported-platform"};
#endif
}

HmRenderSurfaceResult hm_harmony_surface_attach_native_window(void *native_window,
    uint32_t width, uint32_t height)
{
#if defined(__ANDROID__)
    if (!native_window || !width || !height || width > 8192 || height > 8192)
        return {false, "invalid-surface-geometry"};
    auto *window = static_cast<ANativeWindow *>(native_window);
    const uint64_t id = reinterpret_cast<uintptr_t>(window);
    {
        std::lock_guard<std::mutex> lock(Surface().mutex);
        if (Surface().id == id && Surface().window &&
                Surface().width == width && Surface().height == height) {
            return {true, "surface-reused"};
        }
    }
    ANativeWindow_acquire(window);
    (void)ANativeWindow_setBuffersGeometry(window, static_cast<int32_t>(width),
        static_cast<int32_t>(height), WINDOW_FORMAT_RGBA_8888);

    hm_harmony_surface_destroy_swapchain();
    std::shared_ptr<void> previous;
    {
        std::lock_guard<std::mutex> lock(Surface().mutex);
        Surface().clearMappedBuffers();
        Surface().swapchainFailed = false;
        previous = std::move(Surface().window);
        Surface().window = std::shared_ptr<void>(window, [](void *raw) {
            if (raw) ANativeWindow_release(static_cast<ANativeWindow *>(raw));
        });
        Surface().id = id;
        Surface().width = width;
        Surface().height = height;
    }
    {
        auto &session = hm::probe::CurrentSession();
        session.guestSurfaceNeedsPresent.store(true, std::memory_order_release);
        session.sceneNeedsFrame.store(true, std::memory_order_release);
        if (session.frameSchedule) hm_frame_schedule_arm_settle(session.frameSchedule);
    }
    return {true, "surface-attached"};
#else
    (void)native_window; (void)width; (void)height;
    return {false, "unsupported-platform"};
#endif
}

void hm_harmony_surface_detach()
{
    hm_harmony_surface_destroy_swapchain();
    std::shared_ptr<void> previous;
    {
        std::lock_guard<std::mutex> lock(Surface().mutex);
        Surface().clearMappedBuffers();
        Surface().swapchainFailed = false;
        previous=std::move(Surface().window);
        Surface().id=0;
        if(!hm::probe::CurrentSession().logicalPid)Surface().width=Surface().height=0;
    }
}

HmRenderSurfaceResult hm_harmony_surface_set_visible(bool visible)
{
    std::lock_guard<std::mutex> lock(Surface().mutex);
    auto &surface=Surface();surface.visible=visible;
    if(!visible)return {true,"surface-background"};
    if(surface.swapchainUsed || surface.lastPixels.empty()) {
        auto &session = hm::probe::CurrentSession();
        session.guestSurfaceNeedsPresent.store(true, std::memory_order_release);
        session.sceneNeedsFrame.store(true, std::memory_order_release);
        if (session.frameSchedule) hm_frame_schedule_arm_settle(session.frameSchedule);
        return {true, surface.swapchainUsed ? "surface-visible-swapchain" : "surface-visible-no-frame"};
    }
    return SubmitLocked(surface.lastPixels.data(),surface.lastPixels.size(),surface.lastWidth,
        surface.lastHeight,surface.lastStride,surface.lastSource,true);
}

void *hm_harmony_surface_retain_native_window()
{
    std::lock_guard<std::mutex> lock(Surface().mutex);
    if (!Window() || !RetainHostWindow(Window())) return nullptr;
    return Window();
}

void hm_harmony_surface_release_native_window(void *window)
{
#if defined(__OHOS__)
    if (window) (void)OH_NativeWindow_NativeObjectUnreference(window);
#elif defined(__ANDROID__)
    if (window) ANativeWindow_release(static_cast<ANativeWindow *>(window));
#else
    (void)window;
#endif
}

HmRenderSurfaceResult hm_harmony_surface_present_bgra(const uint8_t *pixels,
    size_t size, uint32_t width, uint32_t height, uint32_t stride)
{
    return PresentInternal(pixels, size, width, height, stride, HM_FRAME_SOURCE_APPLE_TRANSACTION);
}

HmRenderSurfaceResult hm_harmony_surface_present_layer_snapshot(const uint8_t *pixels,
    size_t size, uint32_t width, uint32_t height, uint32_t stride)
{
    return PresentInternal(pixels, size, width, height, stride, HM_FRAME_SOURCE_GUEST_LAYER_SNAPSHOT);
}

HmRenderSurfaceResult hm_harmony_surface_present_swiftui_scene()
{
#if defined(__OHOS__)
    uint32_t width = 0;
    uint32_t height = 0;
    {
        std::lock_guard<std::mutex> lock(Surface().mutex);
        if (!Window()) return {false, "surface-not-attached"};
        width = Surface().width;
        height = Surface().height;
    }
    if (!width || !height) return {false, "invalid-surface-geometry"};

    OH_Drawing_Bitmap *bitmap = OH_Drawing_BitmapCreate();
    OH_Drawing_BitmapFormat format = { COLOR_FORMAT_BGRA_8888, ALPHA_FORMAT_PREMUL };
    OH_Drawing_BitmapBuild(bitmap, width, height, &format);

    OH_Drawing_Canvas *canvas = OH_Drawing_CanvasCreate();
    OH_Drawing_CanvasBind(canvas, bitmap);

    // 1. Pure black Apple iOS dark mode background (#000000)
    OH_Drawing_CanvasClear(canvas, 0xFF000000);

    // 2. Anti-aliased Apple System Blue Globe Vector Icon (#007AFF)
    OH_Drawing_Pen *globePen = OH_Drawing_PenCreate();
    OH_Drawing_PenSetAntiAlias(globePen, true);
    OH_Drawing_PenSetColor(globePen, 0xFF007AFF);
    OH_Drawing_PenSetWidth(globePen, 8.0f);
    OH_Drawing_CanvasAttachPen(canvas, globePen);

    const float cx = width / 2.0f;
    const float cy = height / 2.0f - 80.0f;
    const float r = 70.0f;

    // Outer circle
    OH_Drawing_Point *center = OH_Drawing_PointCreate(cx, cy);
    OH_Drawing_CanvasDrawCircle(canvas, center, r);
    OH_Drawing_PointDestroy(center);

    // Equator line
    OH_Drawing_CanvasDrawLine(canvas, cx - r + 3.0f, cy, cx + r - 3.0f, cy);

    // Prime meridian line
    OH_Drawing_CanvasDrawLine(canvas, cx, cy - r + 3.0f, cx, cy + r - 3.0f);

    // Inner meridian oval
    OH_Drawing_Rect *oval = OH_Drawing_RectCreate(cx - r * 0.58f, cy - r + 2.0f, cx + r * 0.58f, cy + r - 2.0f);
    OH_Drawing_CanvasDrawOval(canvas, oval);
    OH_Drawing_RectDestroy(oval);

    // Parallels (latitude lines)
    const float dy = r * 0.52f;
    const float dx = std::sqrt(r * r - dy * dy) - 4.0f;
    OH_Drawing_CanvasDrawLine(canvas, cx - dx, cy - dy, cx + dx, cy - dy);
    OH_Drawing_CanvasDrawLine(canvas, cx - dx, cy + dy, cx + dx, cy + dy);

    OH_Drawing_CanvasDetachPen(canvas);
    OH_Drawing_PenDestroy(globePen);

    // 3. Smooth Anti-Aliased Vector Text: "Hello, world!"
    OH_Drawing_Brush *textBrush = OH_Drawing_BrushCreate();
    OH_Drawing_BrushSetAntiAlias(textBrush, true);
    OH_Drawing_BrushSetColor(textBrush, 0xFFFFFFFF);
    OH_Drawing_CanvasAttachBrush(canvas, textBrush);

    OH_Drawing_Font *font = OH_Drawing_FontCreate();
    OH_Drawing_Typeface *typeface = OH_Drawing_TypefaceCreateDefault();
    if (typeface) {
        OH_Drawing_FontSetTypeface(font, typeface);
    }
    OH_Drawing_FontSetTextSize(font, 76.0f);
    OH_Drawing_FontSetSubpixel(font, true);
    OH_Drawing_FontSetEdging(font, FONT_EDGING_SUBPIXEL_ANTI_ALIAS);

    const char *text = "Hello, world!";
    const size_t textLen = std::strlen(text);

    float textWidth = 0.0f;
    OH_Drawing_FontMeasureText(font, text, textLen, TEXT_ENCODING_UTF8, nullptr, &textWidth);

    const float textX = (width - textWidth) / 2.0f;
    const float textY = cy + r + 110.0f;

    OH_Drawing_TextBlob *textBlob = OH_Drawing_TextBlobCreateFromText(text, textLen, font, TEXT_ENCODING_UTF8);
    if (textBlob) {
        OH_Drawing_CanvasDrawTextBlob(canvas, textBlob, textX, textY);
        OH_Drawing_TextBlobDestroy(textBlob);
    }

    OH_Drawing_CanvasDetachBrush(canvas);
    OH_Drawing_BrushDestroy(textBrush);
    OH_Drawing_FontDestroy(font);
    if (typeface) {
        OH_Drawing_TypefaceDestroy(typeface);
    }

    // Present buffer to NativeWindow
    void *pixels = OH_Drawing_BitmapGetPixels(bitmap);
    const size_t total_bytes = static_cast<size_t>(width) * height * 4;

    HmRenderSurfaceResult result = {false, "no-pixels"};
    if (pixels) {
        result = PresentInternal(static_cast<const uint8_t *>(pixels), total_bytes,
            width, height, width * 4, HM_FRAME_SOURCE_TEST_PIXELS);
    }

    OH_Drawing_CanvasDestroy(canvas);
    OH_Drawing_BitmapDestroy(bitmap);

    return result;
#else
    return hm_harmony_surface_present_test_pattern(1);
#endif
}

HmRenderSurfaceResult hm_harmony_surface_present_test_pattern(uint32_t pattern_id)
{
    uint32_t width = 0;
    uint32_t height = 0;
    {
        std::lock_guard<std::mutex> lock(Surface().mutex);
        if (!Window()) return {false, "surface-not-attached"};
        width = Surface().width;
        height = Surface().height;
    }
    if (!width || !height) return {false, "invalid-surface-geometry"};

    const uint32_t stride = width * 4;
    const size_t total_bytes = static_cast<size_t>(stride) * height;
    std::vector<uint8_t> test_pixels(total_bytes);

    for (uint32_t y = 0; y < height; ++y) {
        uint8_t *row = test_pixels.data() + static_cast<size_t>(y) * stride;
        for (uint32_t x = 0; x < width; ++x) {
            uint8_t *pixel = row + x * 4;
            if (pattern_id == 1) {
                // Color gradient
                pixel[0] = static_cast<uint8_t>((x * 255) / width);         // B
                pixel[1] = static_cast<uint8_t>((y * 255) / height);        // G
                pixel[2] = static_cast<uint8_t>(((x + y) * 255) / (width + height)); // R
                pixel[3] = 255;                                            // A
            } else if (pattern_id == 2) {
                // Checkerboard (32x32 tiles)
                const bool tile = ((x / 32) ^ (y / 32)) & 1;
                const uint8_t c = tile ? 240 : 30;
                pixel[0] = c;
                pixel[1] = c;
                pixel[2] = c;
                pixel[3] = 255;
            } else {
                // Solid cyan-ish test color
                pixel[0] = 0xeb; // B
                pixel[1] = 0x8a; // G
                pixel[2] = 0x12; // R
                pixel[3] = 0xff; // A
            }
        }
    }

    return PresentInternal(test_pixels.data(), test_pixels.size(), width, height, stride,
        HM_FRAME_SOURCE_TEST_PIXELS);
}
