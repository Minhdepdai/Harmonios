#pragma once
#include "frame_diagnostics.h"
#include <cstdint>
#include <memory>
#include <mutex>
#include <vector>
namespace hm::graphics {
// Host display resources belong to one guest. Native-window deleters are
// supplied by the OHOS implementation, so portable ownership tests need no SDK.
struct GuestSurfaceState {
    std::mutex mutex;
    std::shared_ptr<void> window;
    uint64_t id=0;
    uint32_t width=0,height=0;
    bool visible=true;
    uint64_t retainedFrameAttempts=0;
    std::vector<uint8_t> lastPixels;
    uint32_t lastWidth=0,lastHeight=0,lastStride=0;
    HmFrameSource lastSource=HM_FRAME_SOURCE_UNKNOWN;
};
}
