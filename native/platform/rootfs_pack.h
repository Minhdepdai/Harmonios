#pragma once
#include <cstddef>
#include <cstdint>
#include <string>
#include <string_view>
#include <sys/stat.h>

// Virtual read-only file descriptor range reserved for `HMROOT1` (`rootfs.pack`).
// Well above any Linux/HarmonyOS kernel fd limit so it never collides with real fds.
inline constexpr int32_t kHmRootfsPackFdBase = 0x40000000;

inline bool hm_rootfs_pack_is_fd(int32_t fd) {
    return fd >= kHmRootfsPackFdBase;
}

// Mount or retrieve the read-only `rootfs.pack` attached to `iosRoot` (if present).
// Returns true if `<iosRoot>/rootfs.pack` is mounted and ready.
bool hm_rootfs_pack_ensure_mounted(const char *iosRoot);

// Stat a guest path inside `<iosRoot>/rootfs.pack`.
// Returns 0 on hit, or Darwin ENOENT (2) / ELOOP (62) on miss/error.
uint32_t hm_rootfs_pack_stat(
    const char *iosRoot,
    std::string_view guestPath,
    bool followFinal,
    struct stat &outStat,
    std::string &outCanonicalGuest);

// Read symlink target from `<iosRoot>/rootfs.pack`.
// Returns 0 on hit, EINVAL (22) if not a symlink, ENOENT (2) if missing.
uint32_t hm_rootfs_pack_readlink(
    const char *iosRoot,
    std::string_view guestPath,
    std::string &outTarget);

// Open a read-only file or directory from `<iosRoot>/rootfs.pack` (or merged with
// an optional `hostOverlayDir` for directories that exist on both host and pack).
// Returns 0 on success and writes a virtual fd >= kHmRootfsPackFdBase to `outFd`.
uint32_t hm_rootfs_pack_open(
    const char *iosRoot,
    std::string_view guestPath,
    uint32_t darwinFlags,
    const char *hostOverlayDir,
    int32_t *outFd);

// Copy-on-write materialize a file from `<iosRoot>/rootfs.pack` into `hostDstPath`
// when a guest process requests writable open on a packed file.
bool hm_rootfs_pack_materialize(
    const char *iosRoot,
    std::string_view guestPath,
    const std::string &hostDstPath);

// Operations on virtual pack file descriptors (`fd >= kHmRootfsPackFdBase`).
uint32_t hm_rootfs_pack_close(int32_t fd);
uint32_t hm_rootfs_pack_dup(int32_t fd, int32_t *outFd);
uint32_t hm_rootfs_pack_fstat(int32_t fd, struct stat &outStat, std::string &outCanonicalGuest);
uint32_t hm_rootfs_pack_read(int32_t fd, uint8_t *output, size_t size, int64_t offset, size_t *count);
uint32_t hm_rootfs_pack_seek(int32_t fd, int64_t offset, uint32_t whence, int64_t *position);
uint32_t hm_rootfs_pack_readdir(
    int32_t fd,
    uint8_t *output,
    size_t capacity,
    size_t *count,
    int64_t *position);

// Query backing host fd + byte extent for `hm_guest_map_file` (`mmap`).
bool hm_rootfs_pack_get_extent(
    int32_t fd,
    int *outBackingFd,
    uint64_t *outDataOff,
    uint64_t *outDataLen);
