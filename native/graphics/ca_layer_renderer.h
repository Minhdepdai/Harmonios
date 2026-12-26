#pragma once
#include <cstddef>
#include <cstdint>

// Pixel dimensions describe the output texture; logical dimensions describe
// the guest window in points. The original model layer tree is never scaled.
extern "C" int hm_ca_renderer_render_layer(void *rootLayer, void *sceneContext,
    uint32_t pixelWidth, uint32_t pixelHeight, double logicalWidth, double logicalHeight,
    uint8_t *output, size_t outputSize, char *error, size_t errorSize);

using HmVkSwapchainPresentFn = bool (*)(uint64_t device, uint64_t queue,
    uint64_t texture, uint32_t width, uint32_t height);
extern "C" int hm_ca_renderer_render_layer_to_swapchain(void *rootLayer, void *sceneContext,
    uint32_t pixelWidth, uint32_t pixelHeight, double logicalWidth, double logicalHeight,
    HmVkSwapchainPresentFn presentFn, char *error, size_t errorSize);
extern "C" bool hm_ca_renderer_present_current_target_to_swapchain(
    uint32_t width, uint32_t height, HmVkSwapchainPresentFn presentFn);
extern "C" bool hm_ca_renderer_register_default_metal_device();
extern "C" bool hm_ca_renderer_flush_metal_layers();
extern "C" void hm_ca_renderer_cleanup_session();
extern "C" void hm_ca_renderer_abort_current_frame();
extern "C" bool hm_ca_renderer_is_poisoned();
extern "C" size_t hm_ca_renderer_restore_standalone_orientation(void *rootLayer);
extern "C" bool hm_ca_renderer_supports_native_liquid_glass();

struct HmGlassDescriptor {
    float x, y, width, height;
    float corner_radius;
    uint32_t kind;      // 0 = Frosted Glass (CABackdropLayer), 1 = Liquid Glass (SDFLayer)
    uint32_t dark_mode; // 1 = Dark Mode, 0 = Light Mode
    uint32_t flags;
    float tint_r, tint_g, tint_b, tint_a;
};
extern "C" uint8_t hm_ca_glass_alloc_or_update(uint8_t existingId, const HmGlassDescriptor *desc);
extern "C" bool hm_ca_glass_has_any(void);
extern "C" void hm_ca_glass_set_occluder_top_y(float topY);
extern "C" bool hm_ca_glass_take_dirty();
extern "C" void hm_ca_glass_get_target_size(uint32_t *outW, uint32_t *outH);
