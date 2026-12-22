#include "ca_context_registry.h"

struct RustCaHostedSurfaceHeader {
    uint32_t contextId;
    uint32_t ownerLogicalPid;
    uint32_t width;
    uint32_t height;
    double scale;
    uint64_t generation;
    size_t pixelLen;
};

using RustBufferAllocFn = uint8_t *(*)(void *ctx, size_t len);

extern "C" {
uint32_t hm_rust_ca_context_alloc_id();
void hm_rust_ca_context_publish(
    uint32_t contextId,
    uint32_t ownerLogicalPid,
    uint32_t width,
    uint32_t height,
    double scale,
    const uint8_t *bgraPixels,
    size_t byteSize);
bool hm_rust_ca_context_snapshot(
    uint32_t contextId,
    uint64_t knownGeneration,
    RustCaHostedSurfaceHeader *outHeader,
    RustBufferAllocFn allocFn,
    void *allocCtx);
bool hm_rust_ca_context_exists(uint32_t contextId);
void hm_rust_ca_context_remove_owner(uint32_t ownerLogicalPid);
}

namespace hm::graphics {
namespace {

uint8_t *ResizeVectorBuffer(void *ctx, size_t len) {
    auto *vec = static_cast<std::vector<uint8_t> *>(ctx);
    vec->resize(len);
    return vec->empty() ? nullptr : vec->data();
}

} // namespace

uint32_t hm_ca_context_alloc_id() {
    return hm_rust_ca_context_alloc_id();
}

void hm_ca_context_publish(
    uint32_t contextId,
    uint32_t ownerLogicalPid,
    uint32_t width,
    uint32_t height,
    double scale,
    const uint8_t *bgraPixels,
    size_t byteSize) {
    hm_rust_ca_context_publish(
        contextId, ownerLogicalPid, width, height, scale, bgraPixels, byteSize);
}

bool hm_ca_context_snapshot(
    uint32_t contextId,
    uint64_t knownGeneration,
    CaHostedSurfaceSnapshot &out) {
    RustCaHostedSurfaceHeader header {};
    if (!hm_rust_ca_context_snapshot(
            contextId, knownGeneration, &header, &ResizeVectorBuffer, &out.bgraPixels)) {
        return false;
    }
    out.contextId = header.contextId;
    out.ownerLogicalPid = header.ownerLogicalPid;
    out.width = header.width;
    out.height = header.height;
    out.scale = header.scale;
    out.generation = header.generation;
    return true;
}

bool hm_ca_context_exists(uint32_t contextId) {
    return hm_rust_ca_context_exists(contextId);
}

void hm_ca_context_remove_owner(uint32_t ownerLogicalPid) {
    hm_rust_ca_context_remove_owner(ownerLogicalPid);
}

} // namespace hm::graphics
