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
extern "C" bool hm_ca_renderer_present_current_target_to_swapchain(
    uint32_t width, uint32_t height, HmVkSwapchainPresentFn presentFn);
extern "C" bool hm_ca_renderer_register_default_metal_device();
