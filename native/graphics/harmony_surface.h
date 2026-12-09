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

bool hm_harmony_surface_is_attached();
bool hm_harmony_surface_is_visible();
bool hm_harmony_surface_get_geometry(uint32_t *width, uint32_t *height);
void hm_harmony_surface_destroy_swapchain();
bool hm_harmony_surface_present_vk_texture(uint64_t device, uint64_t queue,
    uint64_t texture, uint32_t width, uint32_t height);
HmRenderSurfaceResult hm_harmony_surface_present_swiftui_scene();

#ifdef __cplusplus
}
#endif
