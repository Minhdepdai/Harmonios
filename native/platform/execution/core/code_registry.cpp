#include "code_registry.h"
#include <algorithm>
#include <cstring>

namespace hm::exec {

InterpretedCodeRegistry::InterpretedCodeRegistry() noexcept = default;
InterpretedCodeRegistry::~InterpretedCodeRegistry() noexcept = default;

bool InterpretedCodeRegistry::Register(uintptr_t start, uintptr_t end, int32_t sourceFd,
                                       uint64_t fileOffset, uint32_t flags) noexcept
{
    if (start == 0 || end <= start || (start & 3U) != 0) {
        return false;
    }
    std::lock_guard<std::mutex> lock(writeMutex_);
    const uint32_t curIdx = activeIndex_.load(std::memory_order_relaxed);
    const uint32_t nextIdx = curIdx ^ 1U;
    const Snapshot &cur = snapshots_[curIdx];
    if (cur.count >= kMaxRegions) {
        return false;
    }
    // Reject overlapping regions to keep binary search unambiguous.
    for (size_t i = 0; i < cur.count; ++i) {
        if (start < cur.regions[i].end && cur.regions[i].start < end) {
            return false;
        }
    }
    Snapshot &next = snapshots_[nextIdx];
    const uint64_t newEpoch = epoch_.fetch_add(1, std::memory_order_acq_rel) + 1;
    next.count = cur.count + 1;
    next.epoch = newEpoch;

    size_t insertAt = 0;
    while (insertAt < cur.count && cur.regions[insertAt].start < start) {
        next.regions[insertAt] = cur.regions[insertAt];
        ++insertAt;
    }
    next.regions[insertAt] = InterpretedCodeRegion {
        start, end, fileOffset, newEpoch, sourceFd, flags
    };
    for (size_t i = insertAt; i < cur.count; ++i) {
        next.regions[i + 1] = cur.regions[i];
    }
    activeIndex_.store(nextIdx, std::memory_order_release);
    return true;
}

bool InterpretedCodeRegistry::Unregister(uintptr_t start, uintptr_t end) noexcept
{
    std::lock_guard<std::mutex> lock(writeMutex_);
    const uint32_t curIdx = activeIndex_.load(std::memory_order_relaxed);
    const uint32_t nextIdx = curIdx ^ 1U;
    const Snapshot &cur = snapshots_[curIdx];
    size_t match = cur.count;
    for (size_t i = 0; i < cur.count; ++i) {
        if (cur.regions[i].start == start && cur.regions[i].end == end) {
            match = i;
            break;
        }
    }
    if (match == cur.count) {
        return false;
    }
    Snapshot &next = snapshots_[nextIdx];
    const uint64_t newEpoch = epoch_.fetch_add(1, std::memory_order_acq_rel) + 1;
    next.count = cur.count - 1;
    next.epoch = newEpoch;
    for (size_t i = 0; i < match; ++i) {
        next.regions[i] = cur.regions[i];
    }
    for (size_t i = match + 1; i < cur.count; ++i) {
        next.regions[i - 1] = cur.regions[i];
    }
    activeIndex_.store(nextIdx, std::memory_order_release);
    return true;
}

void InterpretedCodeRegistry::Clear() noexcept
{
    std::lock_guard<std::mutex> lock(writeMutex_);
    const uint32_t curIdx = activeIndex_.load(std::memory_order_relaxed);
    const uint32_t nextIdx = curIdx ^ 1U;
    Snapshot &next = snapshots_[nextIdx];
    next.count = 0;
    next.epoch = epoch_.fetch_add(1, std::memory_order_acq_rel) + 1;
    activeIndex_.store(nextIdx, std::memory_order_release);
}

bool InterpretedCodeRegistry::LookupLockFree(uintptr_t pc,
                                             InterpretedCodeRegion *outRegion) const noexcept
{
    if (pc == 0) return false;
    const uint32_t idx = activeIndex_.load(std::memory_order_acquire);
    const Snapshot &snap = snapshots_[idx];
    size_t lo = 0;
    size_t hi = snap.count;
    while (lo < hi) {
        const size_t mid = lo + ((hi - lo) >> 1);
        const InterpretedCodeRegion &r = snap.regions[mid];
        if (pc < r.start) {
            hi = mid;
        } else if (pc >= r.end) {
            lo = mid + 1;
        } else {
            if (outRegion) *outRegion = r;
            return true;
        }
    }
    return false;
}

size_t InterpretedCodeRegistry::Count() const noexcept
{
    const uint32_t idx = activeIndex_.load(std::memory_order_acquire);
    return snapshots_[idx].count;
}

} // namespace hm::exec
