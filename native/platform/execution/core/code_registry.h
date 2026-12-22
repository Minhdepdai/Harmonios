#pragma once

#include <cstddef>
#include <cstdint>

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
// test instance). Backed by Rust `hm_rust_code_registry_*`.
class InterpretedCodeRegistry {
public:
    static constexpr size_t kMaxRegions = 256;

    InterpretedCodeRegistry() noexcept;
    ~InterpretedCodeRegistry() noexcept;
    InterpretedCodeRegistry(const InterpretedCodeRegistry &) = delete;
    InterpretedCodeRegistry &operator=(const InterpretedCodeRegistry &) = delete;

    bool Register(uintptr_t start, uintptr_t end, int32_t sourceFd = -1,
                  uint64_t fileOffset = 0, uint32_t flags = 0) noexcept;
    bool Unregister(uintptr_t start, uintptr_t end) noexcept;
    void Clear() noexcept;
    bool LookupLockFree(uintptr_t pc, InterpretedCodeRegion *outRegion = nullptr) const noexcept;
    bool ContainsLockFree(uintptr_t pc) const noexcept {
        return LookupLockFree(pc, nullptr);
    }
    uint64_t CurrentEpoch() const noexcept;
    size_t Count() const noexcept;

private:
    void *rustHandle_ = nullptr;
};

} // namespace hm::exec
