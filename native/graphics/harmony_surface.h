#pragma once

#include <cstddef>
#include <cstdint>
#ifdef __cplusplus
#include <vector>
#endif
#ifdef __cplusplus
extern "C" {
#endif

struct HmRenderSurfaceResult {
    bool success;
    const char *status;
};

// Attaches an ArkUI XComponent surface. The surface id is the decimal string
// returned by XComponentController.getXComponentSurfaceId().
HmRenderSurfaceResult hm_harmony_surface_attach(const char *surface_id,
    uint32_t width, uint32_t height);
HmRenderSurfaceResult hm_harmony_surface_attach_native_window(void *native_window,
    uint32_t width, uint32_t height);
void hm_harmony_surface_detach();
HmRenderSurfaceResult hm_harmony_surface_set_visible(bool visible);

// Copies a tightly packed BGRA frame into the current OHNativeWindow and
// presents it. This is the M1 CoreAnimation/IOSurface software-output entry.
HmRenderSurfaceResult hm_harmony_surface_present_bgra(const uint8_t *pixels,
    size_t size, uint32_t width, uint32_t height, uint32_t stride);
HmRenderSurfaceResult hm_harmony_surface_present_layer_snapshot(const uint8_t *pixels,
    size_t size, uint32_t width, uint32_t height, uint32_t stride);


#ifdef __cplusplus
// Transfers the presenter's allocation to foreground recovery and returns the
// previous recovery allocation for reuse without another full-frame copy.
struct HmRenderSurfaceResult hm_harmony_surface_present_owned_layer_snapshot(
    std::vector<uint8_t> &pixels, uint32_t width, uint32_t height);
#endif

// Presents a synthetic/test BGRA frame to verify the host display pipeline
// independently of Apple guest rendering.
HmRenderSurfaceResult hm_harmony_surface_present_test_pattern(uint32_t pattern_id);

// Retains the underlying OHNativeWindow for a Vulkan or Metal compatibility
// swapchain. The caller must release the result with
// hm_harmony_surface_release_native_window().
void *hm_harmony_surface_retain_native_window();
void hm_harmony_surface_release_native_window(void *window);

struct HmVulkanSharedHandles {
    uint64_t vk_instance;
    uint64_t vk_physical_device;
    uint64_t vk_device;
    uint64_t vk_queue;
    uint32_t queue_family_index;
    uint32_t _pad;
    uint64_t device_handle;
    uint64_t queue_handle;
};

typedef void (*HmVsyncTickCallback)(uint64_t timestamp_ns, uint64_t period_ns,
    uint64_t seq, void *user_data);

bool hm_harmony_surface_is_attached();
bool hm_harmony_surface_is_visible();
bool hm_harmony_surface_get_geometry(uint32_t *width, uint32_t *height);
void hm_harmony_surface_destroy_swapchain();
bool hm_harmony_surface_present_vk_texture(uint64_t device, uint64_t queue,
    uint64_t texture, uint32_t width, uint32_t height);
HmRenderSurfaceResult hm_harmony_surface_present_swiftui_scene();

// Shared single-process Vulkan device/queue handles & HWC Direct-Scanout Bypass.
void hm_harmony_surface_set_shared_device(uint64_t device, uint64_t queue);
bool hm_harmony_surface_get_vulkan_handles(struct HmVulkanSharedHandles *out);
bool hm_harmony_surface_present_iosurface_gpu(uint32_t swap_id, uint32_t base_surface_id,
    const uint32_t *overlay_surface_ids, size_t overlay_count, bool direct_scanout);
void hm_harmony_surface_set_overlay_count(uint32_t count);
uint32_t hm_harmony_surface_get_overlay_count();

// Virtual display render resolution scaling (0.40..=1.00, <=0 resets to auto).
void hm_harmony_surface_set_render_scale(float scale_factor);
float hm_harmony_surface_get_render_scale();

// Real 120Hz OH_NativeVSync pacing driver (with portable monotonic fallback).
bool hm_harmony_vsync_start(uint32_t target_hz, HmVsyncTickCallback cb, void *user_data);
void hm_harmony_vsync_stop();
void hm_harmony_vsync_set_target_hz(uint32_t target_hz);
uint64_t hm_harmony_vsync_get_last_timestamp_ns();
uint64_t hm_harmony_vsync_get_period_ns();
uint64_t hm_harmony_vsync_get_tick_count();

// Persistent on-disk SPIR-V & VkPipelineCache directory configuration (Rust FFI).
void hm_vulkan_set_cache_dir(const char *path);
bool hm_vulkan_flush_pipeline_cache(uint64_t device);

// VPM Game-Mode state & background daemon throttling interface (Rust FFI).
bool hm_game_mode_is_active();
void hm_game_mode_set_foreground_pid(uint32_t pid);
uint32_t hm_game_mode_foreground_pid();
void hm_game_mode_set_overlay_count(uint32_t count);
uint32_t hm_game_mode_overlay_count();
bool hm_game_mode_should_throttle_daemon(const char *exe_name, uint32_t pid);
uint32_t hm_game_mode_daemon_throttle_delay_ms(const char *exe_name, uint32_t pid);

#ifdef __cplusplus
}
#endif
