#pragma once

#include "target_descriptor.h"

#include <stddef.h>
#include <stdint.h>

struct HmTargetSegment { uint64_t offset, size, protection; };
struct HmTargetSwiftVwtAddressSite { uint64_t pc, fileOffset; uint32_t metadataLoad, operation; };
struct HmTargetSwiftLocalType { uint64_t offset, first, second; };
struct HmTargetSwiftLocalConformance { uint64_t offset, first, second; };
struct HmTargetSwiftValueWitnessLoad { uint64_t pc; uint32_t metadataLoad, layoutLoad; };
struct HmTargetSwiftOpaque { uint64_t offset, header, accessor; };
struct HmTargetSwiftWitness { uint64_t slot, target, caller; };
struct HmTargetSwiftAbiReference { uint64_t slot, target, cacheTarget, first, second, diversity; };
struct HmTargetObjcRuntimeSymbol { const char *name; uint64_t offset; };
struct HmTargetSceneIdleRange { uint64_t begin, end; };
struct HmTargetSwiftAbiAuthSite { uint64_t pc, first, second; };
struct HmTargetObjcPointer { uint64_t slot, target, diversity, cacheTarget; };

// A scoped descriptor is borrowed from a live guest session. Array metadata and
// signed mappings must remain alive until this scope and all its workers exit.
// This selects metadata only; it does not make global scene/ObjC state concurrent.
class HmTargetScope {
public:
    explicit HmTargetScope(const HmTargetDescriptor *descriptor) noexcept;
    ~HmTargetScope();
    HmTargetScope(const HmTargetScope &) = delete;
    HmTargetScope &operator=(const HmTargetScope &) = delete;
private:
    const HmTargetDescriptor *previous_;
};
bool hm_target_descriptor_valid(const HmTargetDescriptor *descriptor);
extern "C" int hm_runtime_bind_target_v1(const HmTargetDescriptor *descriptor);
// Scoped guest first, otherwise the strictly bound legacy target. Returns null
// in an unbound launcher; metadata access in a signal handler performs no locks.
const HmTargetDescriptor *hm_target_descriptor();

#define hm_target_image (hm_target_descriptor()->image)
#define HM_TARGET_SPAN (hm_target_descriptor()->span)
#define HM_TARGET_ENTRY_OFFSET (hm_target_descriptor()->entryOffset)
#define HM_TARGET_ENTRY_ORIGINAL_WORD (hm_target_descriptor()->entryOriginalWord)
#define HM_TARGET_ENTRY_REPLAY_KIND (hm_target_descriptor()->entryReplayKind)
#define HM_TARGET_ENTRY_WITNESS_INSTALLED (hm_target_descriptor()->entryWitnessInstalled)
#define HM_TARGET_ENTRY_WITNESS_INSTRUCTION (hm_target_descriptor()->entryWitnessInstruction)
#define HM_TARGET_SWIFT_VWT_ADDRESS_BRK (hm_target_descriptor()->swiftVwtAddressBrk)

#define HM_TARGET_ARRAY(name, field, type) \
    (static_cast<const type *>(hm_target_descriptor()->field))
#define HM_TARGET_SEGMENTS HM_TARGET_ARRAY(segments, segments, HmTargetSegment)
#define HM_TARGET_SEGMENT_COUNT (hm_target_descriptor()->segmentCount)
#define HM_TARGET_SWIFT_VWT_ADDRESS_SITES HM_TARGET_ARRAY(swiftVwtAddressSites, swiftVwtAddressSites, HmTargetSwiftVwtAddressSite)
#define HM_TARGET_SWIFT_VWT_ADDRESS_SITE_COUNT (hm_target_descriptor()->swiftVwtAddressSiteCount)
#define HM_TARGET_SWIFT_LOCAL_TYPES HM_TARGET_ARRAY(swiftLocalTypes, swiftLocalTypes, HmTargetSwiftLocalType)
#define HM_TARGET_SWIFT_LOCAL_TYPE_COUNT (hm_target_descriptor()->swiftLocalTypeCount)
#define HM_TARGET_SWIFT_LOCAL_CONFORMANCES HM_TARGET_ARRAY(swiftLocalConformances, swiftLocalConformances, HmTargetSwiftLocalConformance)
#define HM_TARGET_SWIFT_LOCAL_CONFORMANCE_COUNT (hm_target_descriptor()->swiftLocalConformanceCount)
#define HM_TARGET_SWIFT_VALUE_WITNESS_LOADS HM_TARGET_ARRAY(swiftValueWitnessLoads, swiftValueWitnessLoads, HmTargetSwiftValueWitnessLoad)
#define HM_TARGET_SWIFT_VALUE_WITNESS_LOAD_COUNT (hm_target_descriptor()->swiftValueWitnessLoadCount)
#define HM_TARGET_SWIFT_OPAQUE HM_TARGET_ARRAY(swiftOpaques, swiftOpaques, HmTargetSwiftOpaque)
#define HM_TARGET_SWIFT_OPAQUE_COUNT (hm_target_descriptor()->swiftOpaqueCount)
#define HM_TARGET_SWIFT_WITNESSES HM_TARGET_ARRAY(swiftWitnesses, swiftWitnesses, HmTargetSwiftWitness)
#define HM_TARGET_SWIFT_WITNESS_COUNT (hm_target_descriptor()->swiftWitnessCount)
#define HM_TARGET_SWIFT_ABI_REFERENCES HM_TARGET_ARRAY(swiftAbiReferences, swiftAbiReferences, HmTargetSwiftAbiReference)
#define HM_TARGET_SWIFT_ABI_REFERENCE_COUNT (hm_target_descriptor()->swiftAbiReferenceCount)
#define HM_TARGET_OBJC_RUNTIME_SYMBOLS HM_TARGET_ARRAY(objcRuntimeSymbols, objcRuntimeSymbols, HmTargetObjcRuntimeSymbol)
#define HM_TARGET_OBJC_RUNTIME_SYMBOL_COUNT (hm_target_descriptor()->objcRuntimeSymbolCount)
#define HM_TARGET_SCENE_IDLE_RANGES HM_TARGET_ARRAY(sceneIdleRanges, sceneIdleRanges, HmTargetSceneIdleRange)
#define HM_TARGET_SCENE_IDLE_RANGE_COUNT (hm_target_descriptor()->sceneIdleRangeCount)
#define HM_TARGET_SWIFT_ABI_AUTH_SITES HM_TARGET_ARRAY(swiftAbiAuthSites, swiftAbiAuthSites, HmTargetSwiftAbiAuthSite)
#define HM_TARGET_SWIFT_ABI_AUTH_SITE_COUNT (hm_target_descriptor()->swiftAbiAuthSiteCount)
#define HM_TARGET_OBJC_CACHE_UUID (hm_target_descriptor()->objcCacheUuid)
#define HM_TARGET_OBJC_POINTERS HM_TARGET_ARRAY(objcPointers, objcPointers, HmTargetObjcPointer)
#define HM_TARGET_OBJC_POINTER_COUNT (hm_target_descriptor()->objcPointerCount)
