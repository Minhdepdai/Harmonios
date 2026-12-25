#pragma once
#include "frame_diagnostics.h"
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <memory>
#include <mutex>
#include <vector>
namespace hm::graphics {
// Host display resources belong to one guest. Native-window deleters are
// supplied by the OHOS implementation, so portable ownership tests need no SDK.
struct MappedNativeBuffer {
    void *buffer = nullptr;
    int fd = -1;
    size_t size = 0;
    uint8_t *addr = nullptr;
    void (*unmap)(void *, size_t) = nullptr;
};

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
    std::vector<MappedNativeBuffer> mappedBuffers;

    // Zero-copy Vulkan VK_OHOS_surface swapchain state. Guarded by
    // swapchainMutex (strict lock order: mutex -> swapchainMutex).
    std::mutex swapchainMutex;
    uint64_t swapchainHandle = 0;
    void *swapchainWindow = nullptr;
    uint32_t swapchainWidth = 0;
    uint32_t swapchainHeight = 0;
    bool swapchainUsed = false;
    std::atomic<bool> swapchainFailed {false};
    std::atomic<uint64_t> surfaceGen {0};
    void (*destroySwapchain)(uint64_t) = nullptr;
    void (*releaseSwapchainWindow)(void *) = nullptr;

    // Shared single-process Vulkan device/queue handles & HWC Direct-Scanout state.
    uint64_t sharedDeviceHandle = 0;
    uint64_t sharedQueueHandle = 0;
    uint32_t overlayCount = 0;
    uint64_t directScanoutFrames = 0;
    uint64_t gpuCompositeFrames = 0;
    float renderScale = 1.0f;

    void clearMappedBuffers() {
        for (auto &entry : mappedBuffers) {
            if (entry.addr && entry.unmap) entry.unmap(entry.addr, entry.size);
        }
        mappedBuffers.clear();
    }

    void clearSwapchain() {
        std::lock_guard<std::mutex> lock(swapchainMutex);
        if (swapchainHandle && destroySwapchain) {
            destroySwapchain(swapchainHandle);
        }
        swapchainHandle = 0;
        if (swapchainWindow && releaseSwapchainWindow) {
            releaseSwapchainWindow(swapchainWindow);
        }
        swapchainWindow = nullptr;
        swapchainWidth = 0;
        swapchainHeight = 0;
    }

    ~GuestSurfaceState() {
        clearSwapchain();
        clearMappedBuffers();
    }
};
}
