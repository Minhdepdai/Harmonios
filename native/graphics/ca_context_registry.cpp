#include "ca_context_registry.h"
#include <atomic>
#include <cstring>
#include <mutex>
#include <unordered_map>

extern "C" uint32_t hm_rust_ca_context_alloc_id();

namespace hm::graphics {
namespace {

struct Registry {
    std::mutex mutex;
    std::unordered_map<uint32_t, CaHostedSurfaceSnapshot> contexts;
};

Registry &GlobalRegistry() {
    static auto *instance = new Registry();
    return *instance;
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
    if (!contextId || !width || !height || !bgraPixels) return;
    const size_t expected = static_cast<size_t>(width) * static_cast<size_t>(height) * 4u;
    if (byteSize < expected) return;

    auto &reg = GlobalRegistry();
    std::lock_guard<std::mutex> lock(reg.mutex);
    auto &entry = reg.contexts[contextId];
    entry.contextId = contextId;
    entry.ownerLogicalPid = ownerLogicalPid;
    entry.width = width;
    entry.height = height;
    entry.scale = scale > 0.0 ? scale : 1.0;
    entry.bgraPixels.resize(expected);
    std::memcpy(entry.bgraPixels.data(), bgraPixels, expected);
    entry.generation++;
}

bool hm_ca_context_snapshot(
    uint32_t contextId,
    uint64_t knownGeneration,
    CaHostedSurfaceSnapshot &out) {
    if (!contextId) return false;
    auto &reg = GlobalRegistry();
    std::lock_guard<std::mutex> lock(reg.mutex);
    auto it = reg.contexts.find(contextId);
    if (it == reg.contexts.end() || it->second.generation == 0) return false;
    if (knownGeneration != 0 && it->second.generation == knownGeneration) return false;
    out = it->second;
    return true;
}

bool hm_ca_context_exists(uint32_t contextId) {
    if (!contextId) return false;
    auto &reg = GlobalRegistry();
    std::lock_guard<std::mutex> lock(reg.mutex);
    return reg.contexts.find(contextId) != reg.contexts.end();
}

void hm_ca_context_remove_owner(uint32_t ownerLogicalPid) {
    if (!ownerLogicalPid) return;
    auto &reg = GlobalRegistry();
    std::lock_guard<std::mutex> lock(reg.mutex);
    for (auto it = reg.contexts.begin(); it != reg.contexts.end();) {
        if (it->second.ownerLogicalPid == ownerLogicalPid) {
            it = reg.contexts.erase(it);
        } else {
            ++it;
        }
    }
}

} // namespace hm::graphics
