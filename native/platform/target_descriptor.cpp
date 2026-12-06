// Compiled only into each application HAP's libhm_target.so. The direct call
// into the shared runtime forms DT_NEEDED and avoids cross-module symbol lookup.
#include "packed_target.h"
#include "target_descriptor.h"

extern "C" int hm_runtime_bind_target_v1(const HmTargetDescriptor *descriptor);

namespace {
template <typename T, size_t N>
constexpr size_t Count(const T (&)[N]) { return N; }

const HmTargetDescriptor descriptor {
    HM_TARGET_DESCRIPTOR_ABI_VERSION,
    sizeof(HmTargetDescriptor),
    hm_target_image,
    HM_TARGET_SPAN,
    HM_TARGET_ENTRY_OFFSET,
    HM_TARGET_ENTRY_ORIGINAL_WORD,
    HM_TARGET_ENTRY_REPLAY_KIND,
    HM_TARGET_ENTRY_WITNESS_INSTALLED,
    HM_TARGET_ENTRY_WITNESS_INSTRUCTION,
    HM_TARGET_SWIFT_VWT_ADDRESS_BRK,
    HM_TARGET_SEGMENTS,
    Count(HM_TARGET_SEGMENTS),
    HM_TARGET_SWIFT_VWT_ADDRESS_SITES,
    HM_TARGET_SWIFT_VWT_ADDRESS_SITE_COUNT,
    HM_TARGET_SWIFT_LOCAL_TYPES,
    HM_TARGET_SWIFT_LOCAL_TYPE_COUNT,
    HM_TARGET_SWIFT_LOCAL_CONFORMANCES,
    HM_TARGET_SWIFT_LOCAL_CONFORMANCE_COUNT,
    HM_TARGET_SWIFT_VALUE_WITNESS_LOADS,
    HM_TARGET_SWIFT_VALUE_WITNESS_LOAD_COUNT,
    HM_TARGET_SWIFT_OPAQUE,
    HM_TARGET_SWIFT_OPAQUE_COUNT,
    HM_TARGET_SWIFT_WITNESSES,
    HM_TARGET_SWIFT_WITNESS_COUNT,
    HM_TARGET_SWIFT_ABI_REFERENCES,
    HM_TARGET_SWIFT_ABI_REFERENCE_COUNT,
    HM_TARGET_OBJC_RUNTIME_SYMBOLS,
    HM_TARGET_OBJC_RUNTIME_SYMBOL_COUNT,
    HM_TARGET_SCENE_IDLE_RANGES,
    HM_TARGET_SCENE_IDLE_RANGE_COUNT,
    HM_TARGET_SWIFT_ABI_AUTH_SITES,
    HM_TARGET_SWIFT_ABI_AUTH_SITE_COUNT,
    HM_TARGET_OBJC_CACHE_UUID,
    HM_TARGET_OBJC_POINTERS,
    HM_TARGET_OBJC_POINTER_COUNT,
#ifdef HM_TARGET_EMBEDDED_DYLIB_COUNT
    HM_TARGET_EMBEDDED_DYLIBS,
    HM_TARGET_EMBEDDED_DYLIB_COUNT,
#else
    nullptr,
    0,
#endif
};
}

extern "C" __attribute__((visibility("default")))
int hm_target_register_v1()
{
    return hm_runtime_bind_target_v1(&descriptor);
}

extern "C" __attribute__((visibility("default")))
const HmTargetDescriptor *hm_target_descriptor_v1()
{
    return &descriptor;
}
