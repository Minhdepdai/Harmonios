#include "bgra_frame.h"

#include <cassert>
#include <cstdint>
#include <cstring>
#include <iostream>
#include <vector>

int main()
{
    constexpr uint32_t width = 2, height = 2, sourceStride = 8, destinationStride = 12;
    const std::vector<uint8_t> source {
        1, 2, 3, 4, 5, 6, 7, 8,
        9, 10, 11, 12, 13, 14, 15, 16,
    };
    std::vector<uint8_t> destination(destinationStride * height, 0xaa);
    assert(hm_copy_bgra_frame(destination.data(), destination.size(), destinationStride,
        source.data(), source.size(), width, height, sourceStride));
    const uint8_t expected[] {
        1, 2, 3, 4, 5, 6, 7, 8, 0xaa, 0xaa, 0xaa, 0xaa,
        9, 10, 11, 12, 13, 14, 15, 16, 0xaa, 0xaa, 0xaa, 0xaa,
    };
    assert(std::memcmp(destination.data(), expected, sizeof(expected)) == 0);
    assert(!hm_copy_bgra_frame(destination.data(), destination.size(), width * 4 - 1,
        source.data(), source.size(), width, height, sourceStride));
    assert(!hm_copy_bgra_frame(destination.data(), 19, destinationStride,
        source.data(), source.size(), width, height, sourceStride));
    assert(!hm_copy_bgra_frame(destination.data(), destination.size(), destinationStride,
        source.data(), source.size() - 1, width, height, sourceStride));
    assert(!hm_copy_bgra_frame(destination.data(), destination.size(), destinationStride,
        source.data(), source.size(), width, height, width * 4 - 1));

    uint8_t rgba[] {
        255, 0, 0, 255, // top: RGBA red
        0, 0, 255, 255, // bottom: RGBA blue
    };
    const uint8_t expectedBgra[] {
        255, 0, 0, 255, // bottom first after flip: BGRA blue
        0, 0, 255, 255, // top last after flip: BGRA red
    };
    assert(hm_rgba_to_bgra_bottom_up(rgba, sizeof(rgba), 1, 2, 4));
    assert(std::memcmp(rgba, expectedBgra, sizeof(expectedBgra)) == 0);
    uint8_t odd[] {255, 0, 0, 255};
    const uint8_t expectedOdd[] {0, 0, 255, 255};
    assert(hm_rgba_to_bgra_bottom_up(odd, sizeof(odd), 1, 1, 4));
    assert(std::memcmp(odd, expectedOdd, sizeof(expectedOdd)) == 0);
    assert(!hm_rgba_to_bgra_bottom_up(nullptr, 0, 1, 1, 4));
    assert(!hm_rgba_to_bgra_bottom_up(odd, sizeof(odd) - 1, 1, 1, 4));
    double scaleX = 0, scaleY = 0;
    assert(hm_snapshot_scale(1272, 2860, 363.428558, 817.142883, &scaleX, &scaleY));
    assert(scaleX > 3.499999 && scaleX < 3.500001);
    assert(scaleY > 3.499999 && scaleY < 3.500001);
    assert(!hm_snapshot_scale(1272, 2860, 0, 817.142883, &scaleX, &scaleY));
    assert(!hm_snapshot_scale(1272, 2860, 363.428558, 817.142883, nullptr, &scaleY));
    std::cout << "BGRA frame: stride, bounds and row copies passed\n";
}
