#include "bgra_frame.h"

#include <cstring>
#include <limits>
#include <utility>
#include <cmath>

bool hm_copy_bgra_frame(uint8_t *destination, size_t destination_size,
    uint32_t destination_stride, const uint8_t *source, size_t source_size,
    uint32_t width, uint32_t height, uint32_t source_stride)
{
    if (!destination || !source || width == 0 || height == 0 || width > 8192 || height > 8192)
        return false;
    if (width > std::numeric_limits<uint32_t>::max() / 4) return false;
    const uint32_t row_size = width * 4;
    if (source_stride < row_size || destination_stride < row_size) return false;
    const uint64_t source_required = static_cast<uint64_t>(source_stride) * (height - 1) + row_size;
    const uint64_t destination_required = static_cast<uint64_t>(destination_stride) * (height - 1) + row_size;
    if (source_required > source_size || destination_required > destination_size) return false;
    for (uint32_t row = 0; row < height; ++row)
        std::memcpy(destination + static_cast<size_t>(row) * destination_stride,
            source + static_cast<size_t>(row) * source_stride, row_size);
    return true;
}

bool hm_rgba_to_bgra_bottom_up(uint8_t *pixels, size_t size,
    uint32_t width, uint32_t height, uint32_t stride)
{
    if (!pixels || width == 0 || height == 0 || width > 8192 || height > 8192)
        return false;
    if (width > std::numeric_limits<uint32_t>::max() / 4) return false;
    const uint32_t row_size = width * 4;
    if (stride < row_size) return false;
    const uint64_t required = static_cast<uint64_t>(stride) * (height - 1) + row_size;
    if (required > size) return false;
    for (uint32_t y = 0; y < height / 2; ++y) {
        auto *top = pixels + static_cast<size_t>(y) * stride;
        auto *bottom = pixels + static_cast<size_t>(height - 1 - y) * stride;
        for (uint32_t x = 0; x < width; ++x) {
            const uint32_t r = top[x * 4 + 2];
            const uint32_t g = top[x * 4 + 1];
            const uint32_t b = top[x * 4];
            const uint32_t a = top[x * 4 + 3];
            top[x * 4] = bottom[x * 4 + 2];
            top[x * 4 + 1] = bottom[x * 4 + 1];
            top[x * 4 + 2] = bottom[x * 4];
            top[x * 4 + 3] = bottom[x * 4 + 3];
            bottom[x * 4] = r;
            bottom[x * 4 + 1] = g;
            bottom[x * 4 + 2] = b;
            bottom[x * 4 + 3] = a;
        }
    }
    if (height % 2) {
        auto *middle = pixels + static_cast<size_t>(height / 2) * stride;
        for (uint32_t x = 0; x < width; ++x)
            std::swap(middle[x * 4], middle[x * 4 + 2]);
    }
    return true;
}

bool hm_snapshot_scale(uint32_t surface_width, uint32_t surface_height,
    double window_width, double window_height, double *scale_x, double *scale_y)
{
    if (!scale_x || !scale_y || !surface_width || !surface_height ||
        !std::isfinite(window_width) || !std::isfinite(window_height) ||
        window_width <= 0 || window_height <= 0) return false;
    const double x = static_cast<double>(surface_width) / window_width;
    const double y = static_cast<double>(surface_height) / window_height;
    if (!std::isfinite(x) || !std::isfinite(y) || x <= 0 || y <= 0) return false;
    *scale_x = x;
    *scale_y = y;
    return true;
}
