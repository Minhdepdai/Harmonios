#pragma once
#include <cstddef>
#include <cstdint>
#include <string>
#include <vector>
#include "signed_guest_view.h"
#include "target_descriptor.h"
struct HmCacheImage;
struct HmObjcAotState;
struct HmEmbeddedDylibView {
    std::string relativePath;
    uint8_t *image = nullptr;
    uint64_t span = 0;
    uint64_t fileSize = 0;
    uint64_t sliceOffset = 0;
    uint32_t signatureOffset = 0;
    uint32_t signatureSize = 0;
    uint64_t codeEnd = 0;
    std::vector<HmEmbeddedDylibSegment> segments;
};
struct HmLazyAotBundleResult {
    HmEmbeddedDylibView view;
    HmSignedGuestView alias;
};
using HmLazyAotBundleResolver = bool (*)(const char *hostPath, int fd, HmLazyAotBundleResult &out);
void hm_objc_aot_set_lazy_bundle_resolver(HmLazyAotBundleResolver resolver) noexcept;
// Borrowed regions of the owner's already-signed runtime/target ELF aliases.
// No executable bytes are allocated or copied by this runtime API.
struct HmObjcAotMapping {
    const uint8_t *image=nullptr;
    std::vector<uint8_t *> pools;
    std::vector<HmEmbeddedDylibView> embedded;
};

std::string hm_prepare_objc_aot(HmCacheImage &, const HmObjcAotMapping *, bool legacy);
void hm_objc_aot_note_mapped_fd(const void *context, int32_t descriptor);
int32_t hm_objc_aot_reserve(const void *context, uint64_t *address, uint64_t size, uint64_t mask,
    uint32_t flags, uint32_t protection);
bool hm_objc_aot_access(const void *context, uint64_t address, size_t size, uint32_t protection);
bool hm_objc_aot_contains_code(const void *context, uintptr_t address) noexcept;
// -1 means the address/file does not belong to this signed AOT image.
int32_t hm_objc_aot_protect(const void *context, uint64_t address, uint64_t size, uint32_t protection);
int32_t hm_objc_aot_deallocate(const void *context, uint64_t address, uint64_t size);
extern "C" uint32_t hm_objc_aot_fcntl(const void *context, int32_t descriptor,
    uint32_t command, uint64_t argument);
extern "C" uint32_t hm_objc_aot_map_file(const void *context, uint64_t *address,
    uint64_t size, uint32_t protection, uint32_t flags, int32_t descriptor, uint64_t offset);

extern "C" uint32_t hm_objc_aot_remap(const void *context, uint64_t *address,
    uint64_t size, uint64_t mask, uint32_t flags, uint64_t source, uint32_t copy,
    uint32_t *current, uint32_t *maximum, uint32_t inheritance);
