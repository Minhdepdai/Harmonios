#pragma once
#include <cstdint>
#include <cstddef>
extern "C" uint32_t hm_guest_open(const void *context, int32_t parent, const uint8_t *path, size_t length,
    uint32_t flags, uint32_t mode, int32_t *descriptor);
extern "C" uint32_t hm_guest_close(const void *context, int32_t descriptor);
extern "C" uint32_t hm_guest_duplicate(const void *context, int32_t descriptor, int32_t *output);
extern "C" uint32_t hm_guest_file_stat(const void *context, int32_t parent,
    const uint8_t *path, size_t length, uint32_t flags, uint8_t *output, size_t outputSize);
extern "C" uint32_t hm_guest_code_signature_blob(const void *context, uint32_t type,
    uint64_t output, uint64_t outputSize);
extern "C" uint32_t hm_guest_file_read(const void *context, int32_t descriptor,
    uint8_t *output, size_t size, int64_t offset, size_t *count);
// Reads a guest file straight into guest memory. The address must be a
// writable guest range; the call returns EFAULT otherwise.
extern "C" uint32_t hm_guest_file_read_into(const void *context, int32_t descriptor,
    uint64_t address, size_t size, int64_t offset, size_t *count);
extern "C" uint32_t hm_guest_file_seek(const void *context, int32_t descriptor,
    int64_t offset, uint32_t whence, int64_t *position);
extern "C" uint32_t hm_guest_read_directory(const void *context, int32_t descriptor,
    uint8_t *output, size_t size, size_t *count, int64_t *position);
extern "C" uint32_t hm_guest_xattr(const void *context, uint32_t op, int32_t descriptor,
    const uint8_t *path, size_t pathSize, const uint8_t *name, size_t nameSize,
    uint8_t *value, size_t valueSize, uint32_t options, size_t *outSize);
extern "C" uint32_t hm_convert_linux_dirents(const uint8_t *input, size_t inputSize,
    uint8_t *output, size_t capacity, size_t *count, int64_t *cookie);
extern "C" uint32_t hm_guest_file_write(const void *, int32_t descriptor,
    const uint8_t *input, size_t size, int64_t offset, size_t *count);
extern "C" uint32_t hm_guest_file_mutate(const void *, uint32_t operation,
    const uint8_t *from, size_t fromSize, const uint8_t *to, size_t toSize, uint32_t argument);
extern "C" uint32_t hm_guest_file_readlink(const void *, const uint8_t *path, size_t pathSize,
    uint8_t *output, size_t capacity, size_t *count);
extern "C" uint32_t hm_guest_file_sync(const void *, int32_t descriptor);
extern "C" uint32_t hm_guest_file_truncate(const void *, int32_t descriptor, uint64_t length);
extern "C" void hm_guest_files_set_cc_bundles_exec(bool executable);

#ifdef __cplusplus
#include <string>
struct HmCacheImage;
int hm_sim_create_symlink(const char *linkPath, const char *target, bool hostBind = false);
bool hm_sim_resolve_host_path(const char *iosRoot, const char *guestPath, std::string &outHostPath);
#endif
