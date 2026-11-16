#pragma once
#include <cstddef>
#include <cstdint>
#include <string>
#include <vector>
struct HmSignedGuestView {
    void *base = reinterpret_cast<void *>(-1);
    size_t size = 0;
    void *entry = nullptr;
    void *originalEntry = nullptr;
    struct Range { uintptr_t start, end; uint32_t flags; };
    std::vector<Range> ranges;
    void Clear() noexcept;
    uint8_t *Alias(const void *original,size_t count=1,uint32_t flags=4) const noexcept;
    void *originalBase=nullptr;
    bool Contains(uint64_t address, size_t count, uint32_t flags) const;
    ~HmSignedGuestView();
    HmSignedGuestView() = default;
    HmSignedGuestView(const HmSignedGuestView &) = delete;
    HmSignedGuestView &operator=(const HmSignedGuestView &) = delete;
};
// Owns file-backed PT_LOAD aliases of an already-loaded, platform-signed ELF.
// Only offline-packed Apple code may execute in a view: native ELF relocations,
// constructors and TLS are not replayed. The caller pins the original library
// while borrowing its immutable descriptors. This does not validate user ELF.
struct HmSignedGuestLimits { uint64_t maxSpan=64ULL*1024*1024; uint16_t maxSegments=64; };
std::string hm_map_signed_guest_view(const void *anchor,HmSignedGuestView &,
    uint64_t anchorAddend=0,HmSignedGuestLimits limits={});
