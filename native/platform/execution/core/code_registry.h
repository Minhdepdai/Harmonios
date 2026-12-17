#pragma once

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <mutex>
#include <string>

namespace hm::exec {

struct InterpretedCodeRegion {
    uintptr_t start = 0;
    uintptr_t end = 0; // exclusive
    uint64_t fileOffset = 0;
    uint64_t epoch = 0;
    int32_t sourceFd = -1;
    uint32_t flags = 0;
};

// Lock-free reader / mutex-serialized writer registry of PROT_READ-mapped
// dynamic Mach-O code regions for a single VPM GuestSession (or standalone
// test instance).
//
// Signal handlers call `LookupLockFree()` safely without acquiring any mutex
// or allocating memory.
class InterpretedCodeRegistry {
public:
    static constexpr size_t kMaxRegions = 256;

    InterpretedCodeRegistry() noexcept;
    ~InterpretedCodeRegistry() noexcept;
    InterpretedCodeRegistry(const InterpretedCodeRegistry &) = delete;
    InterpretedCodeRegistry &operator=(const InterpretedCodeRegistry &) = delete;

    // Registers [start, end) as interpreted code. Returns false if invalid,
    // overlapping an existing region, or table full.
    bool Register(uintptr_t start, uintptr_t end, int32_t sourceFd = -1,
                  uint64_t fileOffset = 0, uint32_t flags = 0) noexcept;

    // Removes an exact [start, end) region and bumps the epoch so stale caches
    // can be invalidated safely.
    bool Unregister(uintptr_t start, uintptr_t end) noexcept;

    // Clears all regions (e.g. on GuestSession teardown).
    void Clear() noexcept;

    // Async-signal-safe, wait-free lookup using double-buffered snapshot slots.
    bool LookupLockFree(uintptr_t pc, InterpretedCodeRegion *outRegion = nullptr) const noexcept;

    bool ContainsLockFree(uintptr_t pc) const noexcept {
        return LookupLockFree(pc, nullptr);
    }

    uint64_t CurrentEpoch() const noexcept {
        return epoch_.load(std::memory_order_acquire);
    }

    size_t Count() const noexcept;

private:
    struct Snapshot {
        size_t count = 0;
        uint64_t epoch = 0;
        InterpretedCodeRegion regions[kMaxRegions] {};
    };

    mutable std::mutex writeMutex_;
    Snapshot snapshots_[2] {};
    std::atomic<uint32_t> activeIndex_ {0};
    std::atomic<uint64_t> epoch_ {1};
};

} // namespace hm::exec
