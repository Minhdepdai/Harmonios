#pragma once

#include <stddef.h>
#include <stdint.h>

// Stable C ABI between the shared runtime HSP and the small per-HAP target
// library. Array pointers intentionally use void* so the generated
// packed_target.h and the runtime can declare their record types independently.
struct HmTargetDescriptor {
    uint32_t abiVersion;
    uint32_t structSize;
    const uint8_t *image;
    uint64_t span;
    uint64_t entryOffset;
    uint32_t entryOriginalWord;
    uint32_t entryReplayKind;
    uint32_t entryWitnessInstalled;
    uint32_t entryWitnessInstruction;
    uint32_t swiftVwtAddressBrk;

    const void *segments;
    size_t segmentCount;
    const void *swiftVwtAddressSites;
    size_t swiftVwtAddressSiteCount;
    const void *swiftLocalTypes;
    size_t swiftLocalTypeCount;
    const void *swiftLocalConformances;
    size_t swiftLocalConformanceCount;
    const void *swiftValueWitnessLoads;
    size_t swiftValueWitnessLoadCount;
    const void *swiftOpaques;
    size_t swiftOpaqueCount;
    const void *swiftWitnesses;
    size_t swiftWitnessCount;
    const void *swiftAbiReferences;
    size_t swiftAbiReferenceCount;
    const void *objcRuntimeSymbols;
    size_t objcRuntimeSymbolCount;
    const void *sceneIdleRanges;
    size_t sceneIdleRangeCount;
    const void *swiftAbiAuthSites;
    size_t swiftAbiAuthSiteCount;
    const uint8_t *objcCacheUuid;
    const void *objcPointers;
    size_t objcPointerCount;
};

#define HM_TARGET_DESCRIPTOR_ABI_VERSION 1U
