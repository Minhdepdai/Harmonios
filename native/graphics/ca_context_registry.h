#pragma once
#include <cstdint>
#include <cstddef>
#include <vector>

namespace hm::graphics {

struct CaHostedSurfaceSnapshot {
    uint32_t contextId = 0;
    uint32_t ownerLogicalPid = 0;
    uint32_t width = 0;
    uint32_t height = 0;
    double scale = 1.0;
    uint64_t generation = 0;
    std::vector<uint8_t> bgraPixels;
};

/// Allocate a globally unique QuartzCore CAContext ID across all virtual
/// processes inside this host PID.
uint32_t hm_ca_context_alloc_id();

/// Publish a rendered BGRA8 premultiplied frame for `contextId` owned by
/// `ownerLogicalPid`. Host virtual processes rendering a `CALayerHost` with
/// matching `contextId` automatically sample the latest generation.
void hm_ca_context_publish(
    uint32_t contextId,
    uint32_t ownerLogicalPid,
    uint32_t width,
    uint32_t height,
    double scale,
    const uint8_t *bgraPixels,
    size_t byteSize);

/// Snapshot the latest rendered pixels for `contextId` if newer than
/// `knownGeneration`. Returns true when `out` was populated with a new frame.
bool hm_ca_context_snapshot(
    uint32_t contextId,
    uint64_t knownGeneration,
    CaHostedSurfaceSnapshot &out);

/// Returns true if `contextId` currently has a published surface.
bool hm_ca_context_exists(uint32_t contextId);

/// Remove all published contexts owned by a virtual process on exit.
void hm_ca_context_remove_owner(uint32_t ownerLogicalPid);

} // namespace hm::graphics
