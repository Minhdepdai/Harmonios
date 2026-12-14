#pragma once
#include <cstddef>
#include <cstdint>

#define HM_IOS_BOOT_DESCRIPTOR_MAGIC 0x0031544F4F424D48ULL // "HMBOOT1\0"
#define HM_IOS_BOOT_DESCRIPTOR_ABI_VERSION 1u

struct HmIosBootSegment {
    uint64_t offset;     // relative to dyldImage
    uint64_t size;       // VM size (16 KiB aligned)
    uint64_t protection; // Darwin prot: 1=R, 2=W, 4=X
};
static_assert(sizeof(HmIosBootSegment) == 24, "HmIosBootSegment ABI mismatch");

// All *Offset fields are byte offsets from `hm_ios_boot_base` (ELF vaddr 0 of libhm_iosboot.so).
struct HmIosBootDescriptorV1 {
    uint64_t magic;
    uint32_t abiVersion;
    uint32_t structSize;

    // Apple /usr/lib/dyld (bridged + PAC-stripped)
    uint64_t dyldImageOffset;
    uint64_t dyldSpan;
    uint64_t dyldEntryOffset;
    uint64_t dyldOriginalOffset;
    uint64_t dyldOriginalSize;
    uint64_t dyldWitnessLocation;
    uint64_t dyldWitnessTarget;
    uint64_t dyldSegmentsOffset;
    uint64_t dyldSegmentCount;

    // Apple /usr/lib/libobjc-trampolines.dylib (PAC-stripped + pools + original source)
    uint64_t objcImageOffset;
    uint64_t objcSourceOffset;
    uint64_t objcFileSize;
    uint64_t objcTextSize;
    uint64_t objcSpan;
    uint64_t objcSignatureOffset;
    uint64_t objcSignatureSize;
    uint64_t objcCodeEnd;
    uint64_t objcPoolCount;
    uint64_t objcPoolOffsetsOffset; // array of uint64_t offsets (each from hm_ios_boot_base)
};
static_assert(sizeof(HmIosBootDescriptorV1) == 168, "HmIosBootDescriptorV1 ABI mismatch");
