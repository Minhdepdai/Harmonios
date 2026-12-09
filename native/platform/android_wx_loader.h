#pragma once
#include "signed_guest_view.h"
#include "target_descriptor.h"
#include <cstdint>
#include <string>

#if defined(__ANDROID__)
struct HmAndroidIosCacheSymbols {
    const uint8_t *base = nullptr;
    const uint8_t *descriptor = nullptr;
    const uint8_t *descriptorEnd = nullptr;
    const uint8_t *data = nullptr;
    const uint8_t *dataEnd = nullptr;
    uint64_t pacMode = 0;
    bool isWxLazy = false;
};

const HmTargetDescriptor *hm_android_load_wx_target_elf(const char *elfPath, std::string &errorOut);
bool hm_android_lookup_wx_target(const void *imageAnchor, HmSignedGuestView &viewOut);

bool hm_android_resolve_ios_cache(HmAndroidIosCacheSymbols &out, std::string &errorOut);
bool hm_android_populate_wx_cache_view(HmSignedGuestView &viewOut);
bool hm_android_fault_wx_cache(uint64_t address);
#endif
