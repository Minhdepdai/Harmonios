#pragma once

#include <cstddef>
#include <cstdint>

// Copies one tightly packed BGRA frame into an OHOS buffer that may have a
// larger stride. This function has no platform dependency so its bounds and
// row-copy behavior can be tested on the build host.
bool hm_copy_bgra_frame(uint8_t *destination, size_t destination_size,
    uint32_t destination_stride, const uint8_t *source, size_t source_size,
    uint32_t width, uint32_t height, uint32_t source_stride);

// Converts a Quartz bottom-up RGBA snapshot to the top-left BGRA contract used
// by OHNativeWindow. Channel swizzling and row order are changed, never content.
bool hm_rgba_to_bgra_bottom_up(uint8_t *pixels, size_t size,
    uint32_t width, uint32_t height, uint32_t stride);

// Computes point-to-pixel scale for a Quartz snapshot. Invalid or degenerate
// geometry is rejected rather than silently falling back to a 1x image.
bool hm_snapshot_scale(uint32_t surface_width, uint32_t surface_height,
    double window_width, double window_height, double *scale_x, double *scale_y);
