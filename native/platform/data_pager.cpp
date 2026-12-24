#include "data_pager.h"
#include "hm_log.h"
#include <algorithm>
#include <array>
#include <atomic>
#include <cctype>
#include <cerrno>
#include <chrono>
#include <climits>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <dirent.h>
#include <fcntl.h>
#include <fstream>
#if __has_include(<malloc.h>)
#include <malloc.h>
#endif
#include <mutex>
#include <string>
#include <sys/mman.h>
#if defined(__linux__) || defined(__OHOS__)
#include <sys/prctl.h>
#endif
#include <sys/resource.h>
#include <sys/stat.h>
#if __has_include(<sys/syscall.h>)
#include <sys/syscall.h>
#endif
#include <thread>
#include <time.h>
#include <unistd.h>
#include <unordered_map>
#include <unordered_set>

#ifndef MADV_DONTNEED
#define MADV_DONTNEED 4
#endif
#ifndef MADV_COLD
#define MADV_COLD 20
#endif
#ifndef MADV_PAGEOUT
#define MADV_PAGEOUT 21
#endif

void HmFutexLock::lock() noexcept {
    static_assert(sizeof(std::atomic<uint32_t>) == 4, "futex requires 32-bit word");
    uint32_t expected = 0;
    if (state.compare_exchange_strong(expected, 1, std::memory_order_acquire, std::memory_order_relaxed)) {
        return;
    }
    for (int spin = 0; spin < 64; ++spin) {
        expected = 0;
        if (state.load(std::memory_order_relaxed) == 0 &&
            state.compare_exchange_weak(expected, 1, std::memory_order_acquire, std::memory_order_relaxed)) {
            return;
        }
#if defined(__aarch64__)
        asm volatile("yield" ::: "memory");
#endif
    }
    while (state.exchange(2, std::memory_order_acquire) != 0) {
#if defined(__linux__) && defined(SYS_futex)
        syscall(SYS_futex, &state, 128 /* FUTEX_WAIT_PRIVATE */, 2, nullptr, nullptr, 0);
#elif defined(__aarch64__)
        asm volatile("yield" ::: "memory");
#endif
    }
}

void HmFutexLock::unlock() noexcept {
    if (state.exchange(0, std::memory_order_release) == 2) {
#if defined(__linux__) && defined(SYS_futex)
        syscall(SYS_futex, &state, 129 /* FUTEX_WAKE_PRIVATE */, 1, nullptr, nullptr, 0);
#endif
    }
}

namespace {
constexpr uint32_t kRwReaderMask = 0x3FFFFFFFU;
constexpr uint32_t kRwWriterWait = 0x40000000U;
constexpr uint32_t kRwWriterLock = 0x80000000U;
} // namespace

void HmRwFutexLock::lock_shared() noexcept {
    static_assert(sizeof(std::atomic<uint32_t>) == 4, "futex requires 32-bit word");
    for (;;) {
        uint32_t s = state.load(std::memory_order_relaxed);
        if ((s & (kRwWriterLock | kRwWriterWait)) == 0 && (s & kRwReaderMask) < kRwReaderMask) {
            if (state.compare_exchange_weak(s, s + 1U,
                    std::memory_order_acquire, std::memory_order_relaxed)) {
                return;
            }
            continue;
        }
        for (int spin = 0; spin < 32; ++spin) {
            s = state.load(std::memory_order_relaxed);
            if ((s & (kRwWriterLock | kRwWriterWait)) == 0 && (s & kRwReaderMask) < kRwReaderMask) {
                if (state.compare_exchange_weak(s, s + 1U,
                        std::memory_order_acquire, std::memory_order_relaxed)) {
                    return;
                }
            }
#if defined(__aarch64__)
            asm volatile("yield" ::: "memory");
#endif
        }
        s = state.load(std::memory_order_relaxed);
        if ((s & (kRwWriterLock | kRwWriterWait)) != 0 || (s & kRwReaderMask) >= kRwReaderMask) {
#if defined(__linux__) && defined(SYS_futex)
            syscall(SYS_futex, &state, 128 /* FUTEX_WAIT_PRIVATE */, s, nullptr, nullptr, 0);
#elif defined(__aarch64__)
            asm volatile("yield" ::: "memory");
#endif
        }
    }
}

void HmRwFutexLock::unlock_shared() noexcept {
    const uint32_t prev = state.fetch_sub(1U, std::memory_order_release);
    if ((prev & kRwReaderMask) == 1U && (prev & (kRwWriterWait | kRwWriterLock)) != 0) {
#if defined(__linux__) && defined(SYS_futex)
        syscall(SYS_futex, &state, 129 /* FUTEX_WAKE_PRIVATE */, INT_MAX, nullptr, nullptr, 0);
#endif
    }
}

void HmRwFutexLock::lock() noexcept {
    for (;;) {
        uint32_t s = state.load(std::memory_order_relaxed);
        if ((s & (kRwWriterLock | kRwReaderMask)) == 0) {
            if (state.compare_exchange_weak(s, kRwWriterLock,
                    std::memory_order_acquire, std::memory_order_relaxed)) {
                return;
            }
            continue;
        }
        if ((s & kRwWriterWait) == 0) {
            if (!state.compare_exchange_weak(s, s | kRwWriterWait,
                    std::memory_order_acq_rel, std::memory_order_relaxed)) {
                continue;
            }
            s |= kRwWriterWait;
        }
#if defined(__linux__) && defined(SYS_futex)
        syscall(SYS_futex, &state, 128 /* FUTEX_WAIT_PRIVATE */, s, nullptr, nullptr, 0);
#elif defined(__aarch64__)
        asm volatile("yield" ::: "memory");
#endif
    }
}

void HmRwFutexLock::unlock() noexcept {
    state.store(0, std::memory_order_release);
#if defined(__linux__) && defined(SYS_futex)
    syscall(SYS_futex, &state, 129 /* FUTEX_WAKE_PRIVATE */, INT_MAX, nullptr, nullptr, 0);
#endif
}

namespace {
struct FutexLockGuard {
    HmFutexLock &lock;
    explicit FutexLockGuard(HmFutexLock &l) noexcept : lock(l) { lock.lock(); }
    ~FutexLockGuard() noexcept { lock.unlock(); }
    FutexLockGuard(const FutexLockGuard &) = delete;
    FutexLockGuard &operator=(const FutexLockGuard &) = delete;
};

struct RwSharedGuard {
    HmRwFutexLock &lock;
    explicit RwSharedGuard(HmRwFutexLock &l) noexcept : lock(l) { lock.lock_shared(); }
    ~RwSharedGuard() noexcept { lock.unlock_shared(); }
    RwSharedGuard(const RwSharedGuard &) = delete;
    RwSharedGuard &operator=(const RwSharedGuard &) = delete;
};

struct RwExclusiveGuard {
    HmRwFutexLock &lock;
    explicit RwExclusiveGuard(HmRwFutexLock &l) noexcept : lock(l) { lock.lock(); }
    ~RwExclusiveGuard() noexcept { lock.unlock(); }
    RwExclusiveGuard(const RwExclusiveGuard &) = delete;
    RwExclusiveGuard &operator=(const RwExclusiveGuard &) = delete;
};

void MadviseWillNeedAligned(const uint8_t *base, uint64_t off, uint64_t len, size_t maxBytes) {
    if (!base || !len || off >= maxBytes) return;
    const uint64_t clippedLen = std::min<uint64_t>(len, maxBytes - off);
    const uint64_t alignedOff = off & ~0xfffULL;
    const uint64_t alignedEnd = (off + clippedLen + 0xfffULL) & ~0xfffULL;
    if (alignedEnd > alignedOff) {
        (void)madvise(const_cast<uint8_t *>(base) + alignedOff,
            static_cast<size_t>(alignedEnd - alignedOff), MADV_WILLNEED);
    }
}

constexpr uint64_t PAGE = 0x4000;
constexpr size_t kStagingPoolSlots = 16;
constexpr size_t kStagingSlotBytes = HmDataPager::kStagingChunkPages * PAGE; // 256 KiB

std::mutex gConfigMutex;
HmPagerGlobalConfig gPagerConfig {};
std::string gBackingDir;
std::string gWorkingSetDir;
bool gWorkingSetDirExplicit = false;
std::atomic<uint64_t> gBackingFileSeq {0};
std::atomic<bool> gWsFlushPending {false};

std::atomic<HmDataPager::PressureNotifyFn> gPressureNotifier {nullptr};
static_assert(std::atomic<HmDataPager::PressureNotifyFn>::is_always_lock_free,
              "PressureNotifyFn atomic must be lock-free for SIGSEGV");
std::atomic<uint64_t> gLastNotifiedRebasedBytes {0};
std::atomic<uint64_t> gLastRssCheckTotalPages {0};
std::atomic<uint64_t> gLastRssCheckMs {0};
std::atomic<uint64_t> gLastRssNotifyMs {0};

// Lock-free pre-allocated staging buffer pool (16 * 256 KiB = 4 MiB total
// across all VPM processes, zero heap allocation inside SIGSEGV Fault()).
std::mutex gStagingPoolInitMutex;
uint8_t *gStagingPoolBase = nullptr;
std::atomic<uint32_t> gStagingPoolMask {0};

bool EnsureStagingPool() {
    if (__builtin_expect(gStagingPoolBase != nullptr, 1)) return true;
    std::lock_guard<std::mutex> lock(gStagingPoolInitMutex);
    if (gStagingPoolBase != nullptr) return true;
    const size_t totalBytes = kStagingPoolSlots * kStagingSlotBytes;
    void *mem = mmap(nullptr, totalBytes, PROT_READ | PROT_WRITE,
                     MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (mem == MAP_FAILED) return false;
    gStagingPoolBase = static_cast<uint8_t *>(mem);
    return true;
}

class StagingSlotGuard {
public:
    StagingSlotGuard() {
        if (!gStagingPoolBase) return;
        for (;;) {
            uint32_t mask = gStagingPoolMask.load(std::memory_order_acquire);
            for (uint32_t i = 0; i < kStagingPoolSlots; ++i) {
                const uint32_t bit = 1U << i;
                if ((mask & bit) == 0) {
                    if (gStagingPoolMask.compare_exchange_weak(
                            mask, mask | bit,
                            std::memory_order_acq_rel, std::memory_order_relaxed)) {
                        slot_ = static_cast<int>(i);
                        ptr_ = gStagingPoolBase + static_cast<size_t>(i) * kStagingSlotBytes;
                        return;
                    }
                    break;
                }
            }
#if defined(__aarch64__)
            asm volatile("yield" ::: "memory");
#endif
        }
    }
    ~StagingSlotGuard() {
        if (slot_ >= 0) {
            gStagingPoolMask.fetch_and(~(1U << static_cast<uint32_t>(slot_)),
                                       std::memory_order_release);
        }
    }
    uint8_t *get() const { return ptr_; }
private:
    int slot_ = -1;
    uint8_t *ptr_ = nullptr;
};

bool VerifyDataPageCrcEnabled() {
    static const bool enabled = []() {
        const char *v = std::getenv("HM_VERIFY_DATA_CRC");
        return v && v[0] == '1';
    }();
    return enabled;
}

bool LogVmaOnReserveEnabled() {
    static const bool enabled = []() {
        const char *v = std::getenv("HM_LOG_VMA");
        return v && v[0] == '1';
    }();
    return enabled;
}

size_t CountSelfVmas() {
    const int fd = open("/proc/self/maps", O_RDONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    size_t lines = 0;
    char buf[8192];
    for (;;) {
        const ssize_t n = read(fd, buf, sizeof(buf));
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) break;
        for (ssize_t i = 0; i < n; ++i) {
            if (buf[i] == '\n') ++lines;
        }
    }
    close(fd);
    return lines;
}

void LogSelfVmaBreakdown(const char *tag) {
    const int fd = open("/proc/self/maps", O_RDONLY | O_CLOEXEC);
    if (fd < 0) return;
    size_t total = 0, anonNone = 0, anonRo = 0, anonRw = 0;
    size_t ioscache = 0, overlay = 0, targetSo = 0, pagerTmp = 0, packFile = 0;
    size_t anonNamed = 0, memfdOther = 0, dmabufDev = 0, iosRootfs = 0, ohosSysSo = 0, otherFile = 0;
    std::unordered_map<std::string, size_t> topBuckets;
    auto normalizeBucket = [](const char *p) -> std::string {
        if (!p || !*p) return "<empty>";
        if (p[0] == '[') {
            std::string s(p);
            if (s.size() > 32) s.resize(32);
            return s;
        }
        if (std::strstr(p, "memfd:")) {
            const char *m = std::strstr(p, "memfd:");
            std::string s(m);
            const size_t del = s.find(" (deleted)");
            if (del != std::string::npos) s.resize(del);
            // Strip trailing numeric/hex suffixes after last '_' or '-'
            for (size_t i = s.size(); i > 6; --i) {
                if (s[i - 1] == '_' || s[i - 1] == '-') {
                    bool allHexNum = true;
                    for (size_t j = i; j < s.size(); ++j) {
                        if (!std::isxdigit(static_cast<unsigned char>(s[j]))) { allHexNum = false; break; }
                    }
                    if (allHexNum && i < s.size()) { s.resize(i - 1); break; }
                }
            }
            return s;
        }
        if (std::strstr(p, "dmabuf") || std::strstr(p, "/dev/")) {
            const char *sl = std::strrchr(p, '/');
            return sl ? std::string("/dev/") + (sl + 1) : std::string(p);
        }
        if (std::strstr(p, "libhm_target_")) return "libhm_target_*.so";
        if (std::strstr(p, "libhm_sys_")) return "libhm_sys_*.so";
        if (std::strstr(p, "libhm_ioscache")) return "libhm_ioscache.so";
        if (std::strstr(p, "cache-data.pack")) return "cache-data.pack";
        if (std::strstr(p, "/system/") || std::strstr(p, "/vendor/") || std::strstr(p, "/lib/")) {
            return "ohos:/system+vendor";
        }
        if (std::strstr(p, "/el1/bundle/libs/")) return "ohos:bundle/libs";
        const char *dot = std::strrchr(p, '.');
        if (dot && std::strlen(dot) <= 10 && std::strchr(dot, '/') == nullptr) {
            return std::string("file:*") + dot;
        }
        const char *sl = std::strrchr(p, '/');
        return sl ? std::string("file:") + (sl + 1) : std::string(p);
    };
    char buf[4096];
    char line[512];
    size_t lineLen = 0;
    auto finishLine = [&]() {
        if (!lineLen) return;
        line[lineLen] = '\0';
        ++total;
        // Find path column (first '/' or '[' after perms)
        const char *path = nullptr;
        for (const char *q = line; *q; ++q) {
            if (*q == '/' || *q == '[') { path = q; break; }
        }
        if (path) {
            if (std::strstr(path, "libhm_ioscache")) {
                ++ioscache;
            } else if (std::strstr(path, "libhm_sys_")) {
                ++overlay;
            } else if (std::strstr(path, "libhm_target_")) {
                ++targetSo;
            } else if (std::strstr(path, "hm_pager_") || std::strstr(path, "hm_cache_data")) {
                ++pagerTmp;
            } else if (std::strstr(path, "cache-data.pack")) {
                ++packFile;
            } else if (path[0] == '[') {
                ++anonNamed;
                ++topBuckets[normalizeBucket(path)];
            } else if (std::strstr(path, "memfd:")) {
                ++memfdOther;
                ++topBuckets[normalizeBucket(path)];
            } else if (std::strstr(path, "/dev/") || std::strstr(path, "dmabuf") ||
                       std::strstr(path, "ashmem") || std::strstr(path, "gralloc")) {
                ++dmabufDev;
                ++topBuckets[normalizeBucket(path)];
            } else if (std::strstr(path, "/system/") || std::strstr(path, "/vendor/") ||
                       std::strstr(path, "/lib/") || std::strstr(path, "/el1/bundle/libs/")) {
                ++ohosSysSo;
                ++topBuckets[normalizeBucket(path)];
            } else if (std::strstr(path, "ios-root") || std::strstr(path, "Containers") ||
                       std::strstr(path, "/System/Library/") || std::strstr(path, "/var/") ||
                       std::strstr(path, "/el2/")) {
                ++iosRootfs;
                ++topBuckets[normalizeBucket(path)];
            } else {
                ++otherFile;
                ++topBuckets[normalizeBucket(path)];
            }
        } else {
            const char *sp = std::strchr(line, ' ');
            if (sp && sp[1] == '-' && sp[2] == '-') ++anonNone;
            else if (sp && sp[1] == 'r' && sp[2] == 'w') ++anonRw;
            else ++anonRo;
        }
        lineLen = 0;
    };
    for (;;) {
        const ssize_t n = read(fd, buf, sizeof(buf));
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) break;
        for (ssize_t i = 0; i < n; ++i) {
            if (buf[i] == '\n') {
                finishLine();
            } else if (lineLen + 1 < sizeof(line)) {
                line[lineLen++] = buf[i];
            }
        }
    }
    finishLine();
    close(fd);
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosPager",
        "VmaBreakdown(%{public}s): total=%{public}zu anon(none=%{public}zu ro=%{public}zu rw=%{public}zu named=%{public}zu) ioscache=%{public}zu sysSo=%{public}zu targetSo=%{public}zu pager=%{public}zu pack=%{public}zu memfdOther=%{public}zu devDma=%{public}zu iosRoot=%{public}zu ohosSo=%{public}zu other=%{public}zu",
        tag, total, anonNone, anonRo, anonRw, anonNamed, ioscache, overlay, targetSo,
        pagerTmp, packFile, memfdOther, dmabufDev, iosRootfs, ohosSysSo, otherFile);
    std::vector<std::pair<size_t, std::string>> ranked;
    ranked.reserve(topBuckets.size());
    for (const auto &kv : topBuckets) ranked.emplace_back(kv.second, kv.first);
    std::sort(ranked.begin(), ranked.end(), [](const auto &a, const auto &b) { return a.first > b.first; });
    std::string topStr;
    for (size_t i = 0; i < ranked.size() && i < 12; ++i) {
        if (i) topStr += ' ';
        topStr += ranked[i].second + "=" + std::to_string(ranked[i].first);
    }
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosPager",
        "VmaTop(%{public}s): %{public}s", tag, topStr.c_str());
}

uint64_t Q(const uint8_t *p) { uint64_t value; std::memcpy(&value, p, 8); return value; }
uint32_t W(const uint8_t *p) { uint32_t value; std::memcpy(&value, p, 4); return value; }

bool Read(int fd, uint64_t offset, void *out, size_t size) {
    auto *bytes = static_cast<uint8_t *>(out);
    while (size) {
        const auto n = pread(fd, bytes, size, static_cast<off_t>(offset));
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return false;
        bytes += n; offset += n; size -= n;
    }
    return true;
}

bool PwriteAll(int fd, const uint8_t *buf, size_t size, off_t offset) {
    while (size) {
        const ssize_t n = pwrite(fd, buf, size, offset);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return false;
        buf += n;
        offset += n;
        size -= static_cast<size_t>(n);
    }
    return true;
}

constexpr std::array<uint32_t, 256> CrcTable() {
    std::array<uint32_t, 256> table {};
    for (uint32_t i = 0; i < 256; ++i) {
        auto value = i;
        for (int bit = 0; bit < 8; ++bit) value = (value >> 1) ^ (0xedb88320U & (0U - (value & 1)));
        table[i] = value;
    }
    return table;
}
constexpr auto crcTable = CrcTable();

uint32_t Crc(const uint8_t *bytes, size_t size) {
    uint32_t value = ~0U;
    for (size_t i = 0; i < size; ++i) value = (value >> 8) ^ crcTable[(value ^ bytes[i]) & 255];
    return ~value;
}

int OpenFile(const char *path) { return open(path, O_RDONLY | O_CLOEXEC | O_NOFOLLOW); }

uint64_t ModifiedNs(const struct stat &info) {
#if defined(__APPLE__)
    const auto &modified = info.st_mtimespec;
#else
    const auto &modified = info.st_mtim;
#endif
    return uint64_t(modified.tv_sec) * 1000000000ULL + modified.tv_nsec;
}

std::mutex indexMutex;
struct CachedIndex {
    std::string path;
    uint64_t device = 0, inode = 0, bytes = 0, modifiedNs = 0;
    std::shared_ptr<const HmDataIndex> index;
};
std::vector<CachedIndex> indexCache;

std::atomic<uint64_t> gSharedCleanClusters {0};
std::atomic<uint64_t> gSharedCleanPages {0};
std::atomic<uint64_t> gRebasedMemfdClusters {0};
std::atomic<uint64_t> gRebasedMemfdPages {0};
std::atomic<uint64_t> gAnonFallbackClusters {0};
std::atomic<uint64_t> gAnonFallbackPages {0};
std::atomic<uint64_t> gBgReclaimedBytes {0};
std::atomic<uint64_t> gBgReclaimRounds {0};
std::atomic<uint64_t> gBgReclaimLastMs {0};
std::atomic<uint64_t> gLoadCalls {0};
std::atomic<uint64_t> gLoadTotalUs {0};
std::atomic<uint64_t> gSparseMprotMaps {0};
std::atomic<uint64_t> gSparseMprotHits {0};
std::atomic<uint64_t> gExecTrimRuns {0};
std::atomic<uint64_t> gReclaimQuietUntilMs {0};

uint64_t MonotonicMs() {
    timespec ts {};
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return static_cast<uint64_t>(ts.tv_sec) * 1000ULL +
           static_cast<uint64_t>(ts.tv_nsec) / 1000000ULL;
}

// Async-signal-safe ring buffer for recording the first hot __DATA clusters
// touched by SpringBoard so the background pre-warmer can pre-rebase idle
// foreground slots ahead of app launch.
constexpr size_t kMaxRecordedHotClusters = 1024;
HmHotCluster gHotClusterBuf[kMaxRecordedHotClusters] {};
std::atomic<uint32_t> gHotClusterCount {0};

struct WsFileHeader {
    uint32_t magic;
    uint32_t version;
    uint32_t count;
    uint32_t clusterPages;
    uint64_t preferred;
    uint64_t mappingCount;
};
constexpr uint32_t kWsFileMagic = 0x484D5753U; // 'HMWS'
constexpr uint32_t kWsFileVersion = 1U;

struct WsDiskEntry {
    uint32_t mappingIdx;
    uint32_t clusterIdx;
};

std::string HashExeKeyHex(const std::string &key) {
    uint64_t h1 = 14695981039346656037ULL;
    uint64_t h2 = 0x9e3779b97f4a7c15ULL;
    for (unsigned char c : key) {
        h1 ^= c;
        h1 *= 1099511628211ULL;
        h2 = (h2 ^ (uint64_t(c) + 0x517cc1b727220a95ULL)) * 0xbf58476d1ce4e5b9ULL;
        h2 ^= (h2 >> 29);
    }
    char hex[33] {};
    std::snprintf(hex, sizeof(hex), "%016llx%016llx",
        static_cast<unsigned long long>(h1),
        static_cast<unsigned long long>(h2));
    return std::string(hex);
}

void EnsureDirSingle(const std::string &dir) {
    if (dir.empty()) return;
    (void)mkdir(dir.c_str(), 0700);
}

std::mutex gPagersMutex;
std::vector<HmDataPager *> gActivePagers;

std::mutex gReclaimThreadMutex;
std::thread gReclaimThread;
std::atomic<bool> gReclaimStop {false};
std::atomic<bool> gReclaimRunning {false};

uint64_t MonotonicSec() {
    struct timespec ts {};
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return static_cast<uint64_t>(ts.tv_sec);
}

uint64_t ParseBufKb(const char *buf, const char *key) {
    const char *p = std::strstr(buf, key);
    if (!p) return 0;
    p += std::strlen(key);
    while (*p == ' ' || *p == '\t') ++p;
    return std::strtoull(p, nullptr, 10);
}

bool ReadProcFile(const char *path, char *buf, size_t cap) {
    const int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) {
        buf[0] = '\0';
        return false;
    }
    const ssize_t n = read(fd, buf, cap - 1);
    close(fd);
    if (n <= 0) {
        buf[0] = '\0';
        return false;
    }
    buf[n] = '\0';
    return true;
}

uint64_t ParseProcKb(const char *path, const char *key) {
    char buf[4096];
    if (!ReadProcFile(path, buf, sizeof(buf))) return 0;
    return ParseBufKb(buf, key);
}

const char *BackingModeStr(HmPagerBackingMode m) {
    return m == HmPagerBackingMode::TempFile ? "tmpfile" : "memfd";
}

const char *ReclaimModeStr(HmPagerReclaimMode m) {
    switch (m) {
        case HmPagerReclaimMode::None: return "none";
        case HmPagerReclaimMode::Cold: return "cold";
        case HmPagerReclaimMode::Pageout: return "pageout";
        case HmPagerReclaimMode::Adaptive: return "adaptive";
    }
    return "unknown";
}

void MaybeNotifyPressure(bool isPrivateRebased) noexcept {
    const HmDataPager::PressureNotifyFn fn = gPressureNotifier.load(std::memory_order_acquire);
    if (!fn) return;
    bool notify = false;
    if (isPrivateRebased) {
        const uint64_t curRebasedBytes =
            (gRebasedMemfdPages.load(std::memory_order_relaxed) +
             gAnonFallbackPages.load(std::memory_order_relaxed)) * PAGE;
        uint64_t lastRebased = gLastNotifiedRebasedBytes.load(std::memory_order_relaxed);
        if (curRebasedBytes >= lastRebased + (128ULL << 20)) {
            if (gLastNotifiedRebasedBytes.compare_exchange_strong(
                    lastRebased, curRebasedBytes, std::memory_order_relaxed)) {
                notify = true;
            }
        }
    }
    if (!notify) {
        const uint64_t totalPages =
            gSharedCleanPages.load(std::memory_order_relaxed) +
            gRebasedMemfdPages.load(std::memory_order_relaxed) +
            gAnonFallbackPages.load(std::memory_order_relaxed);
        uint64_t lastCheckPages = gLastRssCheckTotalPages.load(std::memory_order_relaxed);
        if (totalPages >= lastCheckPages + 1024ULL) {
            const uint64_t nowMs = MonotonicMs();
            uint64_t lastCheckMs = gLastRssCheckMs.load(std::memory_order_relaxed);
            if (nowMs >= lastCheckMs + 500ULL &&
                gLastRssCheckTotalPages.compare_exchange_strong(
                    lastCheckPages, totalPages, std::memory_order_relaxed) &&
                gLastRssCheckMs.compare_exchange_strong(
                    lastCheckMs, nowMs, std::memory_order_relaxed)) {
                const uint64_t rssMb = ParseProcKb("/proc/self/status", "VmRSS:") / 1024ULL;
                if (rssMb >= 2300ULL) {
                    uint64_t lastNotifyMs = gLastRssNotifyMs.load(std::memory_order_relaxed);
                    if (lastNotifyMs == 0 || (nowMs >= lastNotifyMs + 2000ULL)) {
                        if (gLastRssNotifyMs.compare_exchange_strong(
                                lastNotifyMs, nowMs, std::memory_order_relaxed)) {
                            notify = true;
                        }
                    }
                }
            }
        }
    }
    if (notify) {
        fn();
    }
}

void RecordClusterStats(bool sharedClean, bool backing, uint64_t clusterPages) {
    if (sharedClean) {
        gSharedCleanClusters.fetch_add(1, std::memory_order_relaxed);
        gSharedCleanPages.fetch_add(clusterPages, std::memory_order_relaxed);
    } else if (backing) {
        gRebasedMemfdClusters.fetch_add(1, std::memory_order_relaxed);
        gRebasedMemfdPages.fetch_add(clusterPages, std::memory_order_relaxed);
    } else {
        gAnonFallbackClusters.fetch_add(1, std::memory_order_relaxed);
        gAnonFallbackPages.fetch_add(clusterPages, std::memory_order_relaxed);
    }
    MaybeNotifyPressure(!sharedClean);
    const uint64_t sc = gSharedCleanClusters.load(std::memory_order_relaxed);
    const uint64_t rc = gRebasedMemfdClusters.load(std::memory_order_relaxed);
    const uint64_t ac = gAnonFallbackClusters.load(std::memory_order_relaxed);
    const uint64_t total = sc + rc + ac;
    if (total == 256 || total == 1024 || total == 4096 || (total > 0 && (total % 8192) == 0)) {
        const uint64_t sp = gSharedCleanPages.load(std::memory_order_relaxed);
        const uint64_t rp = gRebasedMemfdPages.load(std::memory_order_relaxed);
        const uint64_t ap = gAnonFallbackPages.load(std::memory_order_relaxed);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
            "PagerStats: sharedCleanClusters=%{public}llu(%{public}lluMB) rebasedClusters=%{public}llu(%{public}lluMB) anonFallbackClusters=%{public}llu(%{public}lluMB)",
            static_cast<unsigned long long>(sc), static_cast<unsigned long long>((sp * PAGE) >> 20),
            static_cast<unsigned long long>(rc), static_cast<unsigned long long>((rp * PAGE) >> 20),
            static_cast<unsigned long long>(ac), static_cast<unsigned long long>((ap * PAGE) >> 20));
    }
}
} // namespace

void HmDataPager::Mapping::SetResidentRange(uint64_t startPage, uint64_t endPage) noexcept {
    if (!residentBits || startPage >= endPage) return;
    if (endPage > pageCount) endPage = pageCount;
    if (startPage >= endPage) return;
    const size_t firstWord = static_cast<size_t>(startPage >> 6);
    const size_t lastWord = static_cast<size_t>((endPage - 1) >> 6);
    const unsigned firstBit = static_cast<unsigned>(startPage & 63U);
    const unsigned lastBit = static_cast<unsigned>((endPage - 1) & 63U);
    if (firstWord == lastWord) {
        const uint64_t hiMask = (lastBit == 63U) ? ~0ULL : ((1ULL << (lastBit + 1U)) - 1ULL);
        const uint64_t loMask = ~((1ULL << firstBit) - 1ULL);
        residentBits[firstWord].fetch_or(hiMask & loMask, std::memory_order_release);
        return;
    }
    residentBits[firstWord].fetch_or(~((1ULL << firstBit) - 1ULL), std::memory_order_release);
    for (size_t w = firstWord + 1; w < lastWord; ++w) {
        residentBits[w].fetch_or(~0ULL, std::memory_order_release);
    }
    const uint64_t tailMask = (lastBit == 63U) ? ~0ULL : ((1ULL << (lastBit + 1U)) - 1ULL);
    residentBits[lastWord].fetch_or(tailMask, std::memory_order_release);
}

HmDataIndex::~HmDataIndex() {
    if (mapped && mappedSize) {
        munmap(const_cast<uint8_t *>(mapped), mappedSize);
        mapped = nullptr;
        mappedSize = 0;
    }
    if (packFd >= 0) {
        close(packFd);
        packFd = -1;
    }
}

HmDataPager::~HmDataPager() {
    Reset();
}

void HmDataPager::WaitReclaimIdle() {
    while (inReclaim_.load(std::memory_order_acquire) > 0) {
        std::this_thread::sleep_for(std::chrono::milliseconds(1));
    }
}

void HmDataPager::ConfigureGlobal(const HmPagerGlobalConfig &cfg) {
    std::lock_guard<std::mutex> lock(gConfigMutex);
    gPagerConfig = cfg;
    gPagerConfig.clusterPages = std::clamp<uint64_t>(
        gPagerConfig.clusterPages ? gPagerConfig.clusterPages : 64, 1, kMaxClusterPages);
    if (gPagerConfig.reclaimBudgetMb < 8) gPagerConfig.reclaimBudgetMb = 8;
    if (gPagerConfig.reclaimBudgetMb > 512) gPagerConfig.reclaimBudgetMb = 512;
}

HmPagerGlobalConfig HmDataPager::GetGlobalConfig() {
    std::lock_guard<std::mutex> lock(gConfigMutex);
    return gPagerConfig;
}

void HmDataPager::LoadExperimentConfig(const std::string &cfgPath) {
    std::ifstream in(cfgPath);
    if (!in.is_open()) {
        const auto cfg = GetGlobalConfig();
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
            "PagerConfig(default): backing=%{public}s reclaim=%{public}s clusterPages=%{public}llu(%{public}lluKB) budget=%{public}lluMB idleSec=%{public}llu",
            BackingModeStr(cfg.backingMode), ReclaimModeStr(cfg.reclaimMode),
            static_cast<unsigned long long>(cfg.clusterPages),
            static_cast<unsigned long long>((cfg.clusterPages * PAGE) >> 10),
            static_cast<unsigned long long>(cfg.reclaimBudgetMb),
            static_cast<unsigned long long>(cfg.coldIdleSec));
        return;
    }
    HmPagerGlobalConfig cfg = GetGlobalConfig();
    std::string line;
    while (std::getline(in, line)) {
        if (line.empty() || line[0] == '#') continue;
        const auto eq = line.find('=');
        if (eq == std::string::npos) continue;
        const std::string k = line.substr(0, eq);
        std::string v = line.substr(eq + 1);
        while (!v.empty() && (v.back() == '\r' || v.back() == '\n' || v.back() == ' ')) v.pop_back();
        if (k == "backing") {
            if (v == "memfd") cfg.backingMode = HmPagerBackingMode::Memfd;
            else if (v == "tmpfile") cfg.backingMode = HmPagerBackingMode::TempFile;
        } else if (k == "reclaim") {
            if (v == "none") cfg.reclaimMode = HmPagerReclaimMode::None;
            else if (v == "cold") cfg.reclaimMode = HmPagerReclaimMode::Cold;
            else if (v == "pageout") cfg.reclaimMode = HmPagerReclaimMode::Pageout;
            else if (v == "adaptive") cfg.reclaimMode = HmPagerReclaimMode::Adaptive;
        } else if (k == "cluster_pages") {
            cfg.clusterPages = std::strtoull(v.c_str(), nullptr, 10);
        } else if (k == "budget_mb") {
            cfg.reclaimBudgetMb = std::strtoull(v.c_str(), nullptr, 10);
        } else if (k == "idle_sec") {
            cfg.coldIdleSec = std::strtoull(v.c_str(), nullptr, 10);
        } else if (k == "sparse_mprotect") {
            cfg.sparseMprotect = (v == "1" || v == "true" || v == "on");
        }
    }
    ConfigureGlobal(cfg);
    cfg = GetGlobalConfig();
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
        "PagerConfig(file=%{public}s): backing=%{public}s reclaim=%{public}s clusterPages=%{public}llu(%{public}lluKB) budget=%{public}lluMB idleSec=%{public}llu sparseMprot=%{public}d",
        cfgPath.c_str(), BackingModeStr(cfg.backingMode), ReclaimModeStr(cfg.reclaimMode),
        static_cast<unsigned long long>(cfg.clusterPages),
        static_cast<unsigned long long>((cfg.clusterPages * PAGE) >> 10),
        static_cast<unsigned long long>(cfg.reclaimBudgetMb),
        static_cast<unsigned long long>(cfg.coldIdleSec),
        int(cfg.sparseMprotect));
}

void HmDataPager::SetBackingDir(const std::string &dir) {
    std::lock_guard<std::mutex> lock(gConfigMutex);
    gBackingDir = dir;
    if (gBackingDir.empty()) return;
    (void)mkdir(gBackingDir.c_str(), 0700);
    if (!gWorkingSetDirExplicit) {
        std::string derived;
        const std::string simSuffix = "/sim-shm/pager_tmp";
        const std::string tmpSuffix = "/pager_tmp";
        if (gBackingDir.size() > simSuffix.size() &&
            gBackingDir.compare(gBackingDir.size() - simSuffix.size(), simSuffix.size(), simSuffix) == 0) {
            derived = gBackingDir.substr(0, gBackingDir.size() - simSuffix.size()) + "/pager_ws";
        } else if (gBackingDir.size() > tmpSuffix.size() &&
                   gBackingDir.compare(gBackingDir.size() - tmpSuffix.size(), tmpSuffix.size(), tmpSuffix) == 0) {
            derived = gBackingDir.substr(0, gBackingDir.size() - tmpSuffix.size()) + "/pager_ws";
        } else {
            derived = gBackingDir + "/pager_ws";
        }
        gWorkingSetDir = std::move(derived);
        EnsureDirSingle(gWorkingSetDir);
    }
    // Clean any stale hm_pager_*.bin files from a previous crashed run.
    DIR *dp = opendir(gBackingDir.c_str());
    if (dp) {
        size_t cleaned = 0;
        while (struct dirent *ent = readdir(dp)) {
            if (std::strncmp(ent->d_name, "hm_pager_", 9) == 0) {
                std::string full = gBackingDir + "/" + ent->d_name;
                if (unlink(full.c_str()) == 0) ++cleaned;
            }
        }
        closedir(dp);
        if (cleaned > 0) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
                "Cleaned %{public}zu stale pager temp files in %{public}s", cleaned, gBackingDir.c_str());
        }
    }
}

void HmDataPager::SetWorkingSetDir(const std::string &dir) {
    std::lock_guard<std::mutex> lock(gConfigMutex);
    gWorkingSetDir = dir;
    gWorkingSetDirExplicit = !dir.empty();
    if (!gWorkingSetDir.empty()) {
        EnsureDirSingle(gWorkingSetDir);
    }
}

void HmDataPager::SetPressureNotifier(PressureNotifyFn fn) noexcept {
    gPressureNotifier.store(fn, std::memory_order_release);
}

uint64_t HmDataPager::CurrentVmRssMb() {
    return ParseProcKb("/proc/self/status", "VmRSS:") / 1024;
}

uint64_t HmDataPager::CurrentPssMb() {
    const uint64_t pss = ParseProcKb("/proc/self/smaps_rollup", "Pss:") / 1024;
    return pss > 0 ? pss : CurrentVmRssMb();
}

uint64_t HmDataPager::CurrentMemAvailMb() {
    return ParseProcKb("/proc/meminfo", "MemAvailable:") / 1024;
}

void HmDataPager::LogGlobalMemStats(int round, size_t liveProcs) {
    char statusBuf[4096];
    char smapsBuf[4096];
    char meminfoBuf[4096];
    ReadProcFile("/proc/self/status", statusBuf, sizeof(statusBuf));
    ReadProcFile("/proc/self/smaps_rollup", smapsBuf, sizeof(smapsBuf));
    ReadProcFile("/proc/meminfo", meminfoBuf, sizeof(meminfoBuf));
    const uint64_t vmSizeGb = ParseBufKb(statusBuf, "VmSize:") / (1024 * 1024);
    const uint64_t vmRssMb = ParseBufKb(statusBuf, "VmRSS:") / 1024;
    const uint64_t rssAnonMb = ParseBufKb(statusBuf, "RssAnon:") / 1024;
    const uint64_t rssFileMb = ParseBufKb(statusBuf, "RssFile:") / 1024;
    const uint64_t rssShmemMb = ParseBufKb(statusBuf, "RssShmem:") / 1024;
    const uint64_t vmSwapMb = ParseBufKb(statusBuf, "VmSwap:") / 1024;
    const uint64_t threads = ParseBufKb(statusBuf, "Threads:");
    const uint64_t pssMb = ParseBufKb(smapsBuf, "Pss:") / 1024;
    const uint64_t swapPssMb = ParseBufKb(smapsBuf, "SwapPss:") / 1024;
    const uint64_t memAvailMb = ParseBufKb(meminfoBuf, "MemAvailable:") / 1024;
    const uint64_t swapFreeMb = ParseBufKb(meminfoBuf, "SwapFree:") / 1024;
    const size_t vmas = CachedSelfVmaCount(true);
    const uint64_t cleanMb = (gSharedCleanPages.load(std::memory_order_relaxed) * PAGE) / (1024 * 1024);
    const uint64_t rebasedMb = (gRebasedMemfdPages.load(std::memory_order_relaxed) * PAGE) / (1024 * 1024);
    const uint64_t anonMb = (gAnonFallbackPages.load(std::memory_order_relaxed) * PAGE) / (1024 * 1024);
    const uint64_t reclaimedMb = gBgReclaimedBytes.load(std::memory_order_relaxed) >> 20;
    const uint64_t reclaimRounds = gBgReclaimRounds.load(std::memory_order_relaxed);
    const uint64_t loadCalls = gLoadCalls.load(std::memory_order_relaxed);
    const uint64_t loadTotalUs = gLoadTotalUs.load(std::memory_order_relaxed);
    const uint64_t avgFaultUs = loadCalls > 0 ? (loadTotalUs / loadCalls) : 0;
    const uint64_t spMaps = gSparseMprotMaps.load(std::memory_order_relaxed);
    const uint64_t spHits = gSparseMprotHits.load(std::memory_order_relaxed);
    const auto cfg = GetGlobalConfig();

    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
        "SimMemStats#%{public}d procs=%{public}zu thr=%{public}llu VmSize=%{public}lluGB VmRSS=%{public}lluMB(anon=%{public}llu file=%{public}llu shmem=%{public}llu) PSS=%{public}lluMB VmSwap=%{public}lluMB(SwapPss=%{public}lluMB) MemAvail=%{public}lluMB SwapFree=%{public}lluMB vmas=%{public}zu pager(clean=%{public}lluMB rebased=%{public}lluMB anon=%{public}lluMB bgReclaimed=%{public}lluMB/%{public}llu faults=%{public}llu/%{public}lluus sp=%{public}d:%{public}llu/%{public}llu mode=%{public}s/%{public}s/%{public}lluKB)",
        round, liveProcs,
        static_cast<unsigned long long>(threads),
        static_cast<unsigned long long>(vmSizeGb),
        static_cast<unsigned long long>(vmRssMb),
        static_cast<unsigned long long>(rssAnonMb),
        static_cast<unsigned long long>(rssFileMb),
        static_cast<unsigned long long>(rssShmemMb),
        static_cast<unsigned long long>(pssMb),
        static_cast<unsigned long long>(vmSwapMb),
        static_cast<unsigned long long>(swapPssMb),
        static_cast<unsigned long long>(memAvailMb),
        static_cast<unsigned long long>(swapFreeMb),
        vmas,
        static_cast<unsigned long long>(cleanMb),
        static_cast<unsigned long long>(rebasedMb),
        static_cast<unsigned long long>(anonMb),
        static_cast<unsigned long long>(reclaimedMb),
        static_cast<unsigned long long>(reclaimRounds),
        static_cast<unsigned long long>(loadCalls),
        static_cast<unsigned long long>(avgFaultUs),
        int(cfg.sparseMprotect),
        static_cast<unsigned long long>(spMaps),
        static_cast<unsigned long long>(spHits),
        BackingModeStr(cfg.backingMode),
        ReclaimModeStr(cfg.reclaimMode),
        static_cast<unsigned long long>((cfg.clusterPages * PAGE) >> 10));
    if (round == 1 || round == 2 || round == 4) {
        LogSelfVmaBreakdown(round == 1 ? "round1" : (round == 2 ? "round2" : "round4"));
    }
    if (round == 3 || round == 6) {
        std::ifstream in("/proc/self/smaps");
        if (in.is_open()) {
            // 0:ioscache 1:cacheData 2:hmPager 3:sysSo 4:anonUnnamed 5:anonNamed
            // 6:memfdOther 7:devDma 8:targetSo 9:iosRoot 10:ohosSo 11:other
            constexpr int kN = 12;
            uint64_t pssKb[kN] {}, rssKb[kN] {}, swpKb[kN] {};
            struct BucketAgg { uint64_t pssKb = 0, rssKb = 0, swpKb = 0, vmas = 0; };
            std::unordered_map<std::string, BucketAgg> detailed;
            int cur = 11;
            std::string curKey = "other";
            std::string line;
            while (std::getline(in, line)) {
                if (!line.empty() && std::isxdigit(static_cast<unsigned char>(line[0])) &&
                    line.find('-') != std::string::npos) {
                    const size_t pathPos = line.find_first_of("/[");
                    if (pathPos == std::string::npos) {
                        cur = 4;
                        curKey = "<anon-unnamed>";
                    } else {
                        const char *p = line.c_str() + pathPos;
                        if (std::strstr(p, "libhm_ioscache")) { cur = 0; curKey = "libhm_ioscache.so"; }
                        else if (std::strstr(p, "cache-data")) { cur = 1; curKey = "cache-data.pack"; }
                        else if (std::strstr(p, "hm_pager_") || std::strstr(p, "hm_cache_data")) {
                            cur = 2;
                            curKey = std::strstr(p, "hm_cache_data") ? "hm_cache_data" : "hm_pager";
                        } else if (std::strstr(p, "libhm_sys_")) { cur = 3; curKey = "libhm_sys_*.so"; }
                        else if (std::strstr(p, "libhm_target_")) { cur = 8; curKey = "libhm_target_*.so"; }
                        else if (p[0] == '[') {
                            cur = 5;
                            curKey.assign(p);
                            if (curKey.size() > 28) curKey.resize(28);
                        } else if (std::strstr(p, "memfd:")) {
                            cur = 6;
                            const char *m = std::strstr(p, "memfd:");
                            curKey.assign(m);
                            const size_t del = curKey.find(" (deleted)");
                            if (del != std::string::npos) curKey.resize(del);
                            for (size_t i = curKey.size(); i > 6; --i) {
                                if (curKey[i - 1] == '_' || curKey[i - 1] == '-') {
                                    bool allHex = true;
                                    for (size_t j = i; j < curKey.size(); ++j) {
                                        if (!std::isxdigit(static_cast<unsigned char>(curKey[j]))) { allHex = false; break; }
                                    }
                                    if (allHex && i < curKey.size()) { curKey.resize(i - 1); break; }
                                }
                            }
                        } else if (std::strstr(p, "/dev/") || std::strstr(p, "dmabuf") ||
                                   std::strstr(p, "ashmem") || std::strstr(p, "gralloc")) {
                            cur = 7;
                            const char *sl = std::strrchr(p, '/');
                            curKey = sl ? std::string("/dev/") + (sl + 1) : std::string(p);
                        } else if (std::strstr(p, "/system/") || std::strstr(p, "/vendor/") ||
                                   std::strstr(p, "/lib/") || std::strstr(p, "/el1/bundle/libs/")) {
                            cur = 10;
                            curKey = std::strstr(p, "/el1/bundle/libs/") ? "ohos:bundle/libs" : "ohos:/system+vendor";
                        } else if (std::strstr(p, "ios-root") || std::strstr(p, "Containers") ||
                                   std::strstr(p, "/System/Library/") || std::strstr(p, "/var/") ||
                                   std::strstr(p, "/el2/")) {
                            cur = 9;
                            const char *dot = std::strrchr(p, '.');
                            if (dot && std::strlen(dot) <= 10 && std::strchr(dot, '/') == nullptr) {
                                curKey = std::string("ios:*") + dot;
                            } else {
                                const char *sl = std::strrchr(p, '/');
                                curKey = sl ? std::string("ios:") + (sl + 1) : "ios:other";
                            }
                        } else {
                            cur = 11;
                            const char *sl = std::strrchr(p, '/');
                            curKey = sl ? std::string("other:") + (sl + 1) : std::string(p);
                        }
                    }
                    ++detailed[curKey].vmas;
                } else if (line.compare(0, 4, "Pss:") == 0) {
                    const uint64_t v = std::strtoull(line.c_str() + 4, nullptr, 10);
                    pssKb[cur] += v;
                    detailed[curKey].pssKb += v;
                } else if (line.compare(0, 4, "Rss:") == 0) {
                    const uint64_t v = std::strtoull(line.c_str() + 4, nullptr, 10);
                    rssKb[cur] += v;
                    detailed[curKey].rssKb += v;
                } else if (line.compare(0, 8, "SwapPss:") == 0) {
                    const uint64_t v = std::strtoull(line.c_str() + 8, nullptr, 10);
                    swpKb[cur] += v;
                    detailed[curKey].swpKb += v;
                }
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
                "SimPssBreakdown#%{public}d ioscache=%{public}llu/%{public}lluMB cacheData=%{public}llu/%{public}lluMB hmPager=%{public}llu/%{public}lluMB sysSo=%{public}llu/%{public}lluMB targetSo=%{public}llu/%{public}lluMB anon=%{public}llu/%{public}lluMB(swp=%{public}lluMB) anonNamed=%{public}llu/%{public}lluMB(swp=%{public}lluMB) memfdOther=%{public}llu/%{public}lluMB devDma=%{public}llu/%{public}lluMB iosRoot=%{public}llu/%{public}lluMB ohosSo=%{public}llu/%{public}lluMB other=%{public}llu/%{public}lluMB",
                round,
                (unsigned long long)(pssKb[0] >> 10), (unsigned long long)(rssKb[0] >> 10),
                (unsigned long long)(pssKb[1] >> 10), (unsigned long long)(rssKb[1] >> 10),
                (unsigned long long)(pssKb[2] >> 10), (unsigned long long)(rssKb[2] >> 10),
                (unsigned long long)(pssKb[3] >> 10), (unsigned long long)(rssKb[3] >> 10),
                (unsigned long long)(pssKb[8] >> 10), (unsigned long long)(rssKb[8] >> 10),
                (unsigned long long)(pssKb[4] >> 10), (unsigned long long)(rssKb[4] >> 10), (unsigned long long)(swpKb[4] >> 10),
                (unsigned long long)(pssKb[5] >> 10), (unsigned long long)(rssKb[5] >> 10), (unsigned long long)(swpKb[5] >> 10),
                (unsigned long long)(pssKb[6] >> 10), (unsigned long long)(rssKb[6] >> 10),
                (unsigned long long)(pssKb[7] >> 10), (unsigned long long)(rssKb[7] >> 10),
                (unsigned long long)(pssKb[9] >> 10), (unsigned long long)(rssKb[9] >> 10),
                (unsigned long long)(pssKb[10] >> 10), (unsigned long long)(rssKb[10] >> 10),
                (unsigned long long)(pssKb[11] >> 10), (unsigned long long)(rssKb[11] >> 10));
            std::vector<std::pair<uint64_t, std::string>> ranked;
            ranked.reserve(detailed.size());
            for (const auto &kv : detailed) {
                if ((kv.second.pssKb >> 10) >= 4 || kv.second.vmas >= 200) {
                    ranked.emplace_back(kv.second.pssKb, kv.first);
                }
            }
            std::sort(ranked.begin(), ranked.end(), [](const auto &a, const auto &b) { return a.first > b.first; });
            std::string topStr;
            for (size_t i = 0; i < ranked.size() && i < 14; ++i) {
                const auto &agg = detailed[ranked[i].second];
                if (i) topStr += ' ';
                topStr += ranked[i].second + "=" +
                    std::to_string(agg.pssKb >> 10) + "/" +
                    std::to_string(agg.rssKb >> 10) + "MB(" +
                    std::to_string(agg.vmas) + "v)";
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
                "SimPssTop#%{public}d %{public}s", round, topStr.c_str());
        }
    }
}

void HmDataPager::SetClusterPages(uint64_t pages) {
    clusterPagesOverride_ = std::clamp<uint64_t>(pages ? pages : 32, 1, kMaxClusterPages);
    clusterPages_.store(clusterPagesOverride_, std::memory_order_release);
}

void HmDataPager::SetEphemeralAnon(bool ephemeral) {
    ephemeralAnon_.store(ephemeral, std::memory_order_release);
}

void HmDataPager::SetForeground(bool foreground) {
    isForeground_.store(foreground, std::memory_order_release);
}

void HmDataPager::SetRecordHotClusters(bool record) {
    recordHotClusters_.store(record, std::memory_order_release);
}

size_t HmDataPager::CachedSelfVmaCount(bool backgroundSweep) {
    static std::atomic<uint64_t> sLastCheckSec {0};
    static std::atomic<size_t> sCachedVmas {0};
    const uint64_t now = MonotonicSec();
    uint64_t prev = sLastCheckSec.load(std::memory_order_relaxed);
    // Only the 8 s lifecycle sweep may reuse a recent, low-pressure snapshot.
    // Refresh on the next sweep even during continuous input. Launch guards
    // retain their normal one-second cadence.
    const size_t cached = sCachedVmas.load(std::memory_order_relaxed);
    if (backgroundSweep && cached != 0 && cached < 44000 && now - prev < 16 &&
        IsInInteractionQuietWindow()) {
        return cached;
    }
    if (now != prev && sLastCheckSec.compare_exchange_strong(
            prev, now, std::memory_order_relaxed)) {
        const size_t v = CountSelfVmas();
        sCachedVmas.store(v, std::memory_order_relaxed);
        return v;
    }
    return sCachedVmas.load(std::memory_order_relaxed);
}

size_t HmDataPager::RecordedHotClusterCount() {
    return std::min<size_t>(
        gHotClusterCount.load(std::memory_order_acquire),
        kMaxRecordedHotClusters);
}

std::vector<HmHotCluster> HmDataPager::SnapshotHotClusters(size_t maxCount) {
    const size_t n = std::min<size_t>(
        gHotClusterCount.load(std::memory_order_acquire),
        kMaxRecordedHotClusters);
    std::vector<HmHotCluster> out;
    out.reserve(std::min(n, maxCount));
    for (size_t i = 0; i < n && out.size() < maxCount; ++i) {
        const HmHotCluster c = gHotClusterBuf[i];
        bool dup = false;
        for (const auto &prev : out) {
            if (prev.mappingIdx == c.mappingIdx &&
                prev.clusterStartPage == c.clusterStartPage) {
                dup = true;
                break;
            }
        }
        if (!dup) out.push_back(c);
    }
    return out;
}

bool HmDataPager::LoadHotClustersFromDisk(const std::string &path) {
    if (path.empty()) return false;
    const int fd = open(path.c_str(), O_RDONLY | O_CLOEXEC);
    if (fd < 0) return false;
    uint32_t hdr[3] {};
    const ssize_t nh = read(fd, hdr, sizeof(hdr));
    if (nh != static_cast<ssize_t>(sizeof(hdr)) || hdr[0] != 0x484D4843U || hdr[1] != 1U ||
        hdr[2] == 0 || hdr[2] > kMaxRecordedHotClusters) {
        close(fd);
        return false;
    }
    const uint32_t count = hdr[2];
    std::vector<HmHotCluster> tmp(count);
    const size_t bodyBytes = size_t(count) * sizeof(HmHotCluster);
    const ssize_t nb = read(fd, tmp.data(), bodyBytes);
    close(fd);
    if (nb != static_cast<ssize_t>(bodyBytes)) return false;
    if (gHotClusterCount.load(std::memory_order_acquire) == 0) {
        std::memcpy(gHotClusterBuf, tmp.data(), bodyBytes);
        gHotClusterCount.store(count, std::memory_order_release);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
            "Loaded %{public}u persisted hot clusters from %{public}s", count, path.c_str());
        return true;
    }
    return false;
}

bool HmDataPager::SaveHotClustersToDisk(const std::string &path) {
    if (path.empty()) return false;
    auto clusters = SnapshotHotClusters(kMaxRecordedHotClusters);
    if (clusters.empty()) return false;
    const std::string tmpPath = path + ".tmp";
    const int fd = open(tmpPath.c_str(), O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
    if (fd < 0) return false;
    uint32_t hdr[3] { 0x484D4843U, 1U, static_cast<uint32_t>(clusters.size()) };
    const size_t bodyBytes = clusters.size() * sizeof(HmHotCluster);
    const bool ok =
        (write(fd, hdr, sizeof(hdr)) == static_cast<ssize_t>(sizeof(hdr))) &&
        (write(fd, clusters.data(), bodyBytes) == static_cast<ssize_t>(bodyBytes));
    close(fd);
    if (!ok) {
        unlink(tmpPath.c_str());
        return false;
    }
    if (rename(tmpPath.c_str(), path.c_str()) != 0) {
        unlink(tmpPath.c_str());
        return false;
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
        "Saved %{public}zu hot clusters to %{public}s", clusters.size(), path.c_str());
    return true;
}

size_t HmDataPager::PrewarmClusters(const std::vector<HmHotCluster> &clusters) {
    if (closing_.load(std::memory_order_acquire) || clusters.empty()) return 0;
    RwSharedGuard tableGuard(mappingsTableLock_);
    if (closing_.load(std::memory_order_acquire) || !base_ || !index_ || !mappings_ || mappingCount_ == 0) return 0;
    const uint8_t *mapped = index_->mapped;
    const size_t mappedSize = index_->mappedSize;
    const uint64_t clusterSpan = std::clamp<uint64_t>(clusterPages_.load(std::memory_order_relaxed), 1, kMaxClusterPages);
    auto prefetchWindow = [&](size_t fromIdx) {
        if (!mapped || !mappedSize) return;
        const size_t endIdx = std::min(clusters.size(), fromIdx + 24);
        for (size_t i = fromIdx; i < endIdx; ++i) {
            const auto &c = clusters[i];
            if (c.mappingIdx >= mappingCount_) continue;
            const auto &m = mappings_[c.mappingIdx];
            if (c.clusterStartPage >= m.pageCount) continue;
            if (!m.permissions[c.clusterStartPage].load(std::memory_order_acquire) ||
                m.IsResidentLockFree(c.clusterStartPage)) {
                continue;
            }
            const uint64_t clusterIdx = c.clusterStartPage / clusterSpan;
            const uint64_t alignedStart = clusterIdx * clusterSpan;
            const uint64_t pages = std::min<uint64_t>(clusterSpan, m.pageCount - alignedStart);
            MadviseWillNeedAligned(mapped, m.dataOffset + alignedStart * PAGE, pages * PAGE, mappedSize);
        }
    };
    prefetchWindow(0);
    size_t warmed = 0;
    for (size_t idx = 0; idx < clusters.size(); ++idx) {
        if (closing_.load(std::memory_order_acquire)) break;
        if (idx > 0 && (idx % 24) == 0) {
            prefetchWindow(idx + 24);
        }
        const auto &c = clusters[idx];
        if (c.mappingIdx >= mappingCount_) continue;
        auto &m = mappings_[c.mappingIdx];
        if (c.clusterStartPage >= m.pageCount) continue;
        if (!m.permissions[c.clusterStartPage].load(std::memory_order_acquire)) continue;
        if (m.IsResidentLockFree(c.clusterStartPage)) continue;
        bool wholeRoDone = false;
        if (!EnsureMappingInit(m, c.mappingIdx, wholeRoDone)) continue;
        if (wholeRoDone) {
            ++warmed;
            continue;
        }
        const uint64_t clusterIdx = c.clusterStartPage / clusterSpan;
        FutexLockGuard clusterGuard(clusterLocks_[(c.mappingIdx ^ clusterIdx) & (kClusterLockStripes - 1)]);
        if (m.IsResidentLockFree(c.clusterStartPage)) continue;
        if (LoadClusterLocked(m, c.mappingIdx, c.clusterStartPage, clusterSpan)) {
            ++warmed;
        }
    }
    lastFaultSec_.store(MonotonicSec(), std::memory_order_relaxed);
    return warmed;
}

void HmDataPager::PrepareWorkingSet(const std::string &exeKey) {
    if (closing_.load(std::memory_order_acquire) || !base_ || !index_ || !mappings_ || mappingCount_ == 0) return;
    if (ephemeralAnon_.load(std::memory_order_acquire) || !isForeground_.load(std::memory_order_acquire)) return;
    if (exeKey.empty()) return;

    std::string wsDirCopy;
    {
        std::lock_guard<std::mutex> lock(gConfigMutex);
        wsDirCopy = gWorkingSetDir;
    }
    if (wsDirCopy.empty()) return;

    StopAndJoinPrefetch();
    wsPath_ = wsDirCopy + "/" + HashExeKeyHex(exeKey) + ".ws";

    // Try loading an existing working-set profile for async prefetch.
    const int fd = open(wsPath_.c_str(), O_RDONLY | O_CLOEXEC);
    if (fd >= 0) {
        WsFileHeader hdr {};
        const ssize_t nh = read(fd, &hdr, sizeof(hdr));
        if (nh == static_cast<ssize_t>(sizeof(hdr)) &&
            hdr.magic == kWsFileMagic && hdr.version == kWsFileVersion &&
            hdr.count > 0 && hdr.count <= kMaxWsEntries &&
            hdr.clusterPages >= 1 && hdr.clusterPages <= kMaxClusterPages &&
            hdr.preferred == preferred_ && hdr.mappingCount == mappingCount_) {
            std::vector<WsDiskEntry> diskEntries(hdr.count);
            const size_t bodyBytes = size_t(hdr.count) * sizeof(WsDiskEntry);
            const ssize_t nb = read(fd, diskEntries.data(), bodyBytes);
            close(fd);
            if (nb == static_cast<ssize_t>(bodyBytes)) {
                std::vector<uint64_t> packed;
                packed.reserve(diskEntries.size());
                for (const auto &e : diskEntries) {
                    packed.push_back((static_cast<uint64_t>(e.mappingIdx) << 32) |
                                     static_cast<uint64_t>(e.clusterIdx));
                }
                prefetchRunning_.store(true, std::memory_order_release);
                prefetchThread_ = std::thread(&HmDataPager::PrefetchWorker, this,
                    std::move(packed), hdr.clusterPages);
                return;
            }
        } else {
            close(fd);
        }
    }

    // First run (or stale profile): arm lock-free 5s working-set recorder.
    if (!wsBuf_) {
        wsBuf_ = std::make_unique<std::atomic<uint64_t>[]>(kMaxWsEntries);
    }
    for (size_t i = 0; i < kMaxWsEntries; ++i) {
        wsBuf_[i].store(UINT64_MAX, std::memory_order_relaxed);
    }
    wsCount_.store(0, std::memory_order_relaxed);
    wsRecordClusterPages_ = std::clamp<uint64_t>(
        clusterPages_.load(std::memory_order_relaxed), 1, kMaxClusterPages);
    wsRecordDeadlineMs_ = MonotonicMs() + kWsRecordWindowMs;
    wsSaved_.store(false, std::memory_order_relaxed);
    wsReady_.store(true, std::memory_order_release);
    wsRecording_.store(true, std::memory_order_release);
    gWsFlushPending.store(true, std::memory_order_release);
}

void HmDataPager::FlushWorkingSetToDisk() {
    if (!wsReady_.load(std::memory_order_acquire) || wsPath_.empty() || !wsBuf_) return;
    if (wsSaved_.exchange(true, std::memory_order_acq_rel)) return;
    wsRecording_.store(false, std::memory_order_release);

    const uint32_t rawCount = std::min<uint32_t>(
        wsCount_.load(std::memory_order_acquire), static_cast<uint32_t>(kMaxWsEntries));
    if (rawCount == 0) {
        wsSaved_.store(false, std::memory_order_release);
        return;
    }

    std::vector<WsDiskEntry> entries;
    entries.reserve(rawCount);
    std::unordered_set<uint64_t> seen;
    seen.reserve(rawCount);
    for (uint32_t i = 0; i < rawCount; ++i) {
        const uint64_t packed = wsBuf_[i].load(std::memory_order_acquire);
        if (packed == UINT64_MAX) continue;
        if (seen.insert(packed).second) {
            entries.push_back({
                static_cast<uint32_t>(packed >> 32),
                static_cast<uint32_t>(packed & 0xFFFFFFFFULL)
            });
        }
    }
    if (entries.empty()) {
        wsSaved_.store(false, std::memory_order_release);
        return;
    }

    const std::string tmpPath = wsPath_ + ".tmp";
    const int fd = open(tmpPath.c_str(), O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
    if (fd < 0) return;

    WsFileHeader hdr {
        kWsFileMagic,
        kWsFileVersion,
        static_cast<uint32_t>(entries.size()),
        static_cast<uint32_t>(wsRecordClusterPages_),
        preferred_,
        static_cast<uint64_t>(mappingCount_)
    };
    const size_t bodyBytes = entries.size() * sizeof(WsDiskEntry);
    auto writeAll = [](int outFd, const void *buf, size_t len) -> bool {
        const auto *p = static_cast<const uint8_t *>(buf);
        size_t off = 0;
        while (off < len) {
            const ssize_t w = write(outFd, p + off, len - off);
            if (w < 0 && errno == EINTR) continue;
            if (w <= 0) return false;
            off += static_cast<size_t>(w);
        }
        return true;
    };
    const bool ok = writeAll(fd, &hdr, sizeof(hdr)) && writeAll(fd, entries.data(), bodyBytes);
    close(fd);
    if (!ok || rename(tmpPath.c_str(), wsPath_.c_str()) != 0) {
        unlink(tmpPath.c_str());
        return;
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
        "Saved %{public}zu working-set clusters to %{public}s", entries.size(), wsPath_.c_str());
}

void HmDataPager::FlushPendingWorkingSets() {
    if (!gWsFlushPending.load(std::memory_order_acquire)) return;
    const uint64_t nowMs = MonotonicMs();
    std::vector<HmDataPager *> targets;
    bool anyStillPending = false;
    {
        std::lock_guard<std::mutex> lock(gPagersMutex);
        for (HmDataPager *p : gActivePagers) {
            if (!p || p->closing_.load(std::memory_order_acquire)) continue;
            if (!p->wsRecording_.load(std::memory_order_acquire) ||
                p->wsSaved_.load(std::memory_order_acquire)) {
                continue;
            }
            if (nowMs >= p->wsRecordDeadlineMs_ ||
                p->wsCount_.load(std::memory_order_acquire) >= kMaxWsEntries) {
                p->inReclaim_.fetch_add(1, std::memory_order_acq_rel);
                targets.push_back(p);
            } else {
                anyStillPending = true;
            }
        }
        if (targets.empty() && !anyStillPending) {
            gWsFlushPending.store(false, std::memory_order_release);
        }
    }
    for (HmDataPager *p : targets) {
        if (!p->closing_.load(std::memory_order_acquire)) {
            p->FlushWorkingSetToDisk();
        }
        p->inReclaim_.fetch_sub(1, std::memory_order_acq_rel);
    }
}

void HmDataPager::PrefetchWorker(std::vector<uint64_t> packedEntries, uint32_t recClusterPages) {
    (void)setpriority(PRIO_PROCESS, 0, 4);
#if defined(__linux__) || defined(__OHOS__)
    prctl(PR_SET_NAME, "hm:ws_prefetch", 0, 0, 0);
#endif
    struct RunningGuard {
        std::atomic<bool> &flag;
        ~RunningGuard() { flag.store(false, std::memory_order_release); }
    } runGuard {prefetchRunning_};

    if (packedEntries.empty() || closing_.load(std::memory_order_acquire) ||
        gReclaimStop.load(std::memory_order_acquire)) {
        return;
    }
    if (CurrentVmRssMb() >= 2500ULL) return;

    const uint64_t recSpan = std::max<uint64_t>(recClusterPages, 1ULL);
    const size_t budgetBytes = static_cast<size_t>(
        std::clamp<uint64_t>(reclaimBudgetMb_, 8ULL, 512ULL)) * 1024ULL * 1024ULL;
    size_t prefetchedBytes = 0;
    size_t prefetchedClusters = 0;

    auto prefetchMadviseWindow = [&](size_t fromIdx) {
        if (closing_.load(std::memory_order_acquire)) return;
        RwSharedGuard tableGuard(mappingsTableLock_);
        if (closing_.load(std::memory_order_acquire) || !base_ || !index_ || !mappings_) return;
        const uint8_t *mapped = index_->mapped;
        const size_t mappedSize = index_->mappedSize;
        if (!mapped || !mappedSize) return;
        const size_t endIdx = std::min(packedEntries.size(), fromIdx + 24);
        for (size_t i = fromIdx; i < endIdx; ++i) {
            const uint64_t packed = packedEntries[i];
            const uint32_t mIdx = static_cast<uint32_t>(packed >> 32);
            const uint64_t recC = static_cast<uint64_t>(packed & 0xFFFFFFFFULL);
            if (mIdx >= mappingCount_) continue;
            const auto &m = mappings_[mIdx];
            const uint64_t startPage = recC * recSpan;
            if (startPage >= m.pageCount) continue;
            const uint64_t pages = std::min<uint64_t>(recSpan, m.pageCount - startPage);
            if (!m.IsResidentLockFree(startPage) &&
                m.permissions[startPage].load(std::memory_order_acquire) != 0) {
                MadviseWillNeedAligned(mapped, m.dataOffset + startPage * PAGE, pages * PAGE, mappedSize);
            }
        }
    };

    size_t nextMadviseIdx = 24;
    prefetchMadviseWindow(0);

    constexpr size_t kBatchSize = 16;
    for (size_t batchStart = 0; batchStart < packedEntries.size(); batchStart += kBatchSize) {
        if (closing_.load(std::memory_order_acquire) ||
            gReclaimStop.load(std::memory_order_acquire) ||
            prefetchedBytes >= budgetBytes) {
            break;
        }
        if (batchStart + kBatchSize > nextMadviseIdx && nextMadviseIdx < packedEntries.size()) {
            prefetchMadviseWindow(nextMadviseIdx);
            nextMadviseIdx += 24;
        }
        if (prefetchedClusters > 0 && (prefetchedClusters % 16) == 0 && CurrentVmRssMb() >= 2500ULL) {
            break;
        }
        RwSharedGuard tableGuard(mappingsTableLock_);
        if (closing_.load(std::memory_order_acquire) || !base_ || !index_ || !mappings_) break;
        const uint64_t kClusterPages = std::clamp<uint64_t>(
            clusterPages_.load(std::memory_order_relaxed), 1, kMaxClusterPages);
        const size_t batchEnd = std::min(packedEntries.size(), batchStart + kBatchSize);
        for (size_t idx = batchStart; idx < batchEnd; ++idx) {
            if (closing_.load(std::memory_order_acquire) ||
                gReclaimStop.load(std::memory_order_acquire) ||
                prefetchedBytes >= budgetBytes) {
                break;
            }
            const uint64_t packed = packedEntries[idx];
            const uint32_t mIdx = static_cast<uint32_t>(packed >> 32);
            const uint64_t recC = static_cast<uint64_t>(packed & 0xFFFFFFFFULL);
            if (mIdx >= mappingCount_) continue;
            auto &m = mappings_[mIdx];
            const uint64_t startPage = recC * recSpan;
            if (startPage >= m.pageCount) continue;
            const uint64_t endPage = std::min<uint64_t>(startPage + recSpan, m.pageCount);
            for (uint64_t pIdx = startPage; pIdx < endPage; ) {
                if (closing_.load(std::memory_order_acquire) || prefetchedBytes >= budgetBytes) break;
                const uint64_t cIdx = pIdx / kClusterPages;
                const uint64_t cEnd = std::min<uint64_t>((cIdx + 1) * kClusterPages, endPage);
                if (!m.permissions[pIdx].load(std::memory_order_acquire) ||
                    m.IsResidentLockFree(pIdx)) {
                    ++pIdx;
                    continue;
                }
                bool wholeRoDone = false;
                if (!EnsureMappingInit(m, mIdx, wholeRoDone)) break;
                if (wholeRoDone) {
                    prefetchedBytes += std::min<uint64_t>(kClusterPages, endPage - startPage) * PAGE;
                    ++prefetchedClusters;
                    break;
                }
                {
                    FutexLockGuard clusterGuard(clusterLocks_[(mIdx ^ cIdx) & (kClusterLockStripes - 1)]);
                    if (!m.IsResidentLockFree(pIdx) &&
                        m.permissions[pIdx].load(std::memory_order_acquire) != 0 &&
                        LoadClusterLocked(m, mIdx, pIdx, kClusterPages)) {
                        const uint64_t cPages = std::min<uint64_t>(
                            kClusterPages, m.pageCount - cIdx * kClusterPages);
                        prefetchedBytes += cPages * PAGE;
                        ++prefetchedClusters;
                    }
                }
                pIdx = cEnd;
            }
        }
    }
    if (prefetchedClusters > 0) {
        lastFaultSec_.store(MonotonicSec(), std::memory_order_relaxed);
    }
}

void HmDataPager::StopAndJoinPrefetch() {
    if (prefetchThread_.joinable()) {
        prefetchThread_.join();
    }
}

size_t HmDataPager::ReclaimPagesBg(int advice, size_t maxBytes, bool allowSync, bool &completedSweep) {
    completedSweep = false;
    if (closing_.load(std::memory_order_acquire) || !base_ || maxBytes == 0) return 0;

    std::vector<ReclaimRun> runs;
    int backingFdLocal = -1;
    bool isTempFileLocal = false;
    {
        RwSharedGuard tableGuard(mappingsTableLock_);
        FutexLockGuard planGuard(reclaimPlanLock_);

        if (closing_.load(std::memory_order_acquire) || !base_ || !mappings_ || mappingCount_ == 0) return 0;
        backingFdLocal = backingDisabled_.load(std::memory_order_acquire) ? -1 : backingFd_;
        isTempFileLocal = backingIsTempFile_;
        size_t plannedBytes = 0;

        const size_t numMappings = mappingCount_;
        const uint64_t kClusterPages = std::clamp<uint64_t>(
            clusterPages_.load(std::memory_order_relaxed), 1, kMaxClusterPages);
        if (reclaimMappingCursor_ >= numMappings) {
            reclaimMappingCursor_ = 0;
        }
        size_t mIdx = reclaimMappingCursor_;
        for (; mIdx < numMappings; ++mIdx) {
            auto &m = mappings_[mIdx];
            const size_t total = m.pageCount;
            if (total == 0) continue;

            bool allRoZeroRebase = (m.slidePage == 0 && !m.sparseMemfdMapped);
            bool anyLoaded = false;
            std::vector<ReclaimRun> localRuns;
            for (size_t cStart = 0; cStart < total; cStart += kClusterPages) {
                const size_t cEnd = std::min<size_t>(total, cStart + kClusterPages);
                const uint64_t cIdx = cStart / kClusterPages;
                FutexLockGuard clusterGuard(clusterLocks_[(mIdx ^ cIdx) & (kClusterLockStripes - 1)]);
                size_t i = cStart;
                while (i < cEnd) {
                    const uint8_t st = m.loaded[i];
                    const uint8_t perm = m.permissions[i].load(std::memory_order_relaxed);
                    if ((perm & PROT_WRITE) != 0 || st == 3) {
                        allRoZeroRebase = false;
                    }
                    if (st == 2) {
                        anyLoaded = true;
                    }
                    if (st != 2) {
                        ++i;
                        continue;
                    }
                    const size_t runStart = i;
                    while (i < cEnd) {
                        const uint8_t st2 = m.loaded[i];
                        const uint8_t perm2 = m.permissions[i].load(std::memory_order_relaxed);
                        if ((perm2 & PROT_WRITE) != 0 || st2 == 3) allRoZeroRebase = false;
                        if (st2 != 2) break;
                        anyLoaded = true;
                        ++i;
                    }
                    uint8_t *runAddr = base_ + m.start + runStart * PAGE;
                    const size_t runBytes = (i - runStart) * PAGE;
                    if (!localRuns.empty() &&
                        localRuns.back().addr + localRuns.back().len == runAddr) {
                        localRuns.back().len += runBytes;
                    } else {
                        localRuns.push_back({runAddr, runBytes, false});
                    }
                }
            }
            if (allRoZeroRebase && anyLoaded) {
                runs.push_back({base_ + m.start, static_cast<size_t>(m.size), true});
                continue;
            }
            if (plannedBytes >= maxBytes) break;
            for (const auto &lr : localRuns) {
                if (plannedBytes >= maxBytes) break;
                runs.push_back(lr);
                plannedBytes += lr.len;
            }
            if (plannedBytes >= maxBytes) {
                ++mIdx;
                break;
            }
        }
        if (mIdx >= numMappings) {
            reclaimMappingCursor_ = 0;
            completedSweep = true;
        } else {
            reclaimMappingCursor_ = mIdx;
            completedSweep = false;
        }
    }

    if (runs.empty()) return 0;

    // For regular temporary file backing, always flush dirty pages to disk before
    // MADV_PAGEOUT: writable MAP_SHARED __DATA pages can be dirtied directly by
    // guest stores without triggering Fault(), and clean file pages evict
    // immediately without consuming Swap.
    if (allowSync && isTempFileLocal && backingFdLocal >= 0 &&
        !closing_.load(std::memory_order_acquire)) {
        dirtySinceSync_.store(false, std::memory_order_release);
#if defined(__APPLE__)
        (void)fsync(backingFdLocal);
#else
        (void)fdatasync(backingFdLocal);
#endif
    }

    size_t advisedBytes = 0;
    constexpr size_t kSliceBytes = 1024 * 1024; // 1 MiB slices
    for (const auto &run : runs) {
        if (closing_.load(std::memory_order_acquire) || advisedBytes >= maxBytes) break;
        if (run.zeroRebaseRo) {
            // Clean zero-rebase read-only file mapping: MADV_DONTNEED is 100%
            // kernel-safe (no EFAULT, no swap, drops duplicate PTE accounting).
            // Does not consume the MADV_PAGEOUT I/O budget.
            (void)madvise(run.addr, run.len, MADV_DONTNEED);
            continue;
        }
        size_t off = 0;
        while (off < run.len && advisedBytes < maxBytes &&
               !closing_.load(std::memory_order_acquire)) {
            const size_t chunk = std::min({kSliceBytes, run.len - off, maxBytes - advisedBytes});
            (void)madvise(run.addr + off, chunk, advice);
            off += chunk;
            advisedBytes += chunk;
        }
    }
#if defined(POSIX_FADV_DONTNEED)
    if (allowSync && isTempFileLocal && backingFdLocal >= 0 && advisedBytes > 0 &&
        !closing_.load(std::memory_order_acquire)) {
        (void)posix_fadvise(backingFdLocal, 0, 0, POSIX_FADV_DONTNEED);
    }
#endif
    // P1-2: For idle background processes, trim duplicate read-only file-backed
    // libhm_ioscache.so PTEs via MADV_DONTNEED (zaps only this daemon's PTEs
    // without evicting the shared kernel page cache used by foreground procs).
    if (!isForeground_.load(std::memory_order_relaxed) && advice == MADV_PAGEOUT &&
        !closing_.load(std::memory_order_acquire)) {
        const uint64_t nowSec = MonotonicSec();
        const uint64_t lastTrim = lastExecTrimSec_.load(std::memory_order_relaxed);
        if (lastTrim == 0 || (nowSec >= lastTrim && (nowSec - lastTrim) >= 15)) {
            std::vector<std::pair<uint64_t, uint64_t>> execSnapshot;
            {
                FutexLockGuard guard(execRangesLock_);
                execSnapshot = execRanges_;
            }
            if (!execSnapshot.empty()) {
                for (const auto &[addr, len] : execSnapshot) {
                    if (closing_.load(std::memory_order_acquire)) break;
                    (void)madvise(reinterpret_cast<void *>(addr), static_cast<size_t>(len), MADV_DONTNEED);
                }
                lastExecTrimSec_.store(nowSec, std::memory_order_relaxed);
                gExecTrimRuns.fetch_add(1, std::memory_order_relaxed);
            }
        }
    }
    return advisedBytes;
}

void HmDataPager::ReclaimGlobalIfNeeded(size_t /*targetVmaLimit*/, uint64_t /*targetVmRssMb*/) {
    // Reclaim is now handled asynchronously by the dedicated low-priority
    // background memory manager thread (StartReclaimThread) so SIGSEGV,
    // spawn, render, and IPC hot paths are never stalled.
}

uint64_t HmDataPager::ReclaimRssEmergency(uint64_t targetVmRssMb) {
    const uint64_t startRss = CurrentVmRssMb();
    if (startRss <= targetVmRssMb) return startRss;
    static std::atomic_flag s_emergencyInFlight = ATOMIC_FLAG_INIT;
    if (s_emergencyInFlight.test_and_set(std::memory_order_acq_rel)) {
        return startRss;
    }
    struct Guard {
        std::atomic_flag &f;
        ~Guard() { f.clear(std::memory_order_release); }
    } guard {s_emergencyInFlight};
    const auto t0 = std::chrono::steady_clock::now();
    std::vector<HmDataPager *> targets;
    {
        std::lock_guard<std::mutex> lock(gPagersMutex);
        targets.reserve(gActivePagers.size());
        for (HmDataPager *p : gActivePagers) {
            if (!p || p->closing_.load(std::memory_order_acquire)) continue;
            if (p->isForeground_.load(std::memory_order_relaxed)) continue;
            p->inReclaim_.fetch_add(1, std::memory_order_acq_rel);
            targets.push_back(p);
        }
    }
    size_t procsDone = 0;
    uint64_t curRss = startRss;
    for (HmDataPager *p : targets) {
        if (curRss > targetVmRssMb && !gReclaimStop.load(std::memory_order_acquire)) {
            bool completed = false;
            const size_t got = p->ReclaimPagesBg(MADV_PAGEOUT, 256ULL * 1024 * 1024, true, completed);
            if (got > 0) {
                ++procsDone;
                curRss = CurrentVmRssMb();
            }
        }
        p->inReclaim_.fetch_sub(1, std::memory_order_acq_rel);
    }
    const auto dtMs = static_cast<uint64_t>(
        std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - t0).count());
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
        "EmergencyReclaim: VmRSS=%{public}llu->%{public}lluMB procs=%{public}zu time=%{public}llums",
        (unsigned long long)startRss, (unsigned long long)curRss, procsDone,
        (unsigned long long)dtMs);
    return curRss;
}

void HmDataPager::StartReclaimThread() {
    std::lock_guard<std::mutex> lock(gReclaimThreadMutex);
    if (gReclaimRunning.load(std::memory_order_acquire)) return;
    gReclaimStop.store(false, std::memory_order_release);
    gReclaimRunning.store(true, std::memory_order_release);
    gReclaimThread = std::thread([]() {
        (void)setpriority(PRIO_PROCESS, 0, 19);
#if defined(__linux__) || defined(__OHOS__)
        prctl(PR_SET_NAME, "hm:reclaim", 0, 0, 0);
#endif
        size_t rrCursor = 0;
        int64_t prevMajFlt = 0;
        uint64_t prevTickSec = MonotonicSec();
        struct rusage ruInit {};
        if (getrusage(RUSAGE_SELF, &ruInit) == 0) {
            prevMajFlt = ruInit.ru_majflt;
        }
        // Let early boot finish without contending on mmap_lock / fdatasync,
        // unless VmRSS is already approaching HarmonyOS's ~5GB RSS_THRESHOLD_KILLER.
        for (int i = 0; i < 60 && !gReclaimStop.load(std::memory_order_acquire); ++i) {
            if ((i % 5) == 0) {
                HmDataPager::FlushPendingWorkingSets();
            }
            if (i >= 15 && (i % 5) == 0 && HmDataPager::CurrentVmRssMb() >= 3800) break;
            std::this_thread::sleep_for(std::chrono::milliseconds(200));
        }
        while (!gReclaimStop.load(std::memory_order_acquire)) {
            const uint64_t rssNow = HmDataPager::CurrentVmRssMb();
            const int sleepSteps = (rssNow >= 3500) ? 2 : (rssNow >= 3000 ? 5 : 25);
            for (int i = 0; i < sleepSteps && !gReclaimStop.load(std::memory_order_acquire); ++i) {
                std::this_thread::sleep_for(std::chrono::milliseconds(200));
            }
            if (gReclaimStop.load(std::memory_order_acquire)) break;
            HmDataPager::FlushPendingWorkingSets();
            HmDataPager::RunReclaimTick(rrCursor, prevMajFlt, prevTickSec);
        }
        gReclaimRunning.store(false, std::memory_order_release);
    });
}

void HmDataPager::StopReclaimThread() {
    std::thread toJoin;
    {
        std::lock_guard<std::mutex> lock(gReclaimThreadMutex);
        gReclaimStop.store(true, std::memory_order_release);
        if (gReclaimThread.joinable()) {
            toJoin = std::move(gReclaimThread);
        }
    }
    if (toJoin.joinable()) {
        toJoin.join();
    }
}

void HmDataPager::NotifyUserInteraction(uint64_t quietMs) {
    const uint64_t until = MonotonicMs() + quietMs;
    uint64_t cur = gReclaimQuietUntilMs.load(std::memory_order_relaxed);
    while (until > cur && !gReclaimQuietUntilMs.compare_exchange_weak(cur, until, std::memory_order_relaxed)) {
    }
}

bool HmDataPager::IsInInteractionQuietWindow() {
    return MonotonicMs() < gReclaimQuietUntilMs.load(std::memory_order_relaxed);
}

void HmDataPager::RunReclaimTick(size_t &rrCursor, int64_t &prevMajFlt, uint64_t &prevTickSec) {
    const HmPagerGlobalConfig cfg = HmDataPager::GetGlobalConfig();
    if (cfg.reclaimMode == HmPagerReclaimMode::None) return;
    const uint64_t vmRssMb = ParseProcKb("/proc/self/status", "VmRSS:") / 1024;
    const bool rssEmergency = (vmRssMb >= 3400);
    if (!rssEmergency && MonotonicMs() < gReclaimQuietUntilMs.load(std::memory_order_relaxed)) return;

    const uint64_t nowSec = MonotonicSec();
    const uint64_t dtSec = (nowSec > prevTickSec) ? (nowSec - prevTickSec) : 1;
    prevTickSec = nowSec;

    int64_t curMajFlt = prevMajFlt;
    struct rusage ru {};
    if (getrusage(RUSAGE_SELF, &ru) == 0) {
        curMajFlt = ru.ru_majflt;
    }
    const uint64_t majFltPerSec = (curMajFlt > prevMajFlt)
        ? static_cast<uint64_t>(curMajFlt - prevMajFlt) / dtSec
        : 0;
    prevMajFlt = curMajFlt;

    const uint64_t memAvailMb = ParseProcKb("/proc/meminfo", "MemAvailable:") / 1024;
    static std::atomic<uint64_t> s_cachedPssMb {0};
    static std::atomic<uint32_t> s_tickCount {0};
    const uint32_t tick = s_tickCount.fetch_add(1, std::memory_order_relaxed);
    uint64_t pssMb = s_cachedPssMb.load(std::memory_order_relaxed);
    if (pssMb == 0 || (tick % 3) == 0) {
        pssMb = ParseProcKb("/proc/self/smaps_rollup", "Pss:") / 1024;
        if (pssMb > 0) s_cachedPssMb.store(pssMb, std::memory_order_relaxed);
    }
    const uint64_t effectivePssMb = pssMb > 0 ? pssMb : vmRssMb;

    int pressure = 0; // 0=low, 1=medium, 2=high
    uint64_t budgetMb = cfg.reclaimBudgetMb;
    uint64_t idleThreshold = cfg.coldIdleSec;
    if (cfg.reclaimMode == HmPagerReclaimMode::Adaptive) {
        // Gate reclaim primarily on OUR process's VmRSS/PSS so normal HarmonyOS
        // MemAvailable (~1.6-2.0 GB) never traps BgReclaim in permanent p=2
        // swap thrashing when VmRSS is already healthy (< 2.4 GB).
        if (!rssEmergency && vmRssMb < 2600 && effectivePssMb < 1750 && memAvailMb > 850) {
            return;
        }
        if (rssEmergency || vmRssMb >= 3400 || effectivePssMb >= 2100 ||
            (memAvailMb <= 650 && vmRssMb >= 2200)) {
            pressure = 2;
            budgetMb = rssEmergency ? 768 : std::max<uint64_t>(cfg.reclaimBudgetMb * 2, 256);
            idleThreshold = rssEmergency ? 1 : 2;
        } else if (vmRssMb >= 2800 || effectivePssMb >= 1800 ||
                   (memAvailMb <= 950 && vmRssMb >= 2000)) {
            pressure = 1;
            budgetMb = std::max<uint64_t>(cfg.reclaimBudgetMb, 96);
            idleThreshold = std::max<uint64_t>(cfg.coldIdleSec, 10);
        } else {
            pressure = 0;
            budgetMb = std::max<uint64_t>(cfg.reclaimBudgetMb / 2, 32);
            idleThreshold = std::max<uint64_t>(cfg.coldIdleSec, 12);
        }
        if (!rssEmergency && majFltPerSec > 2000) {
            budgetMb = std::max<uint64_t>(budgetMb / 2, 16);
        }
    }

    const int bgAdvice = (cfg.reclaimMode == HmPagerReclaimMode::Cold || (pressure < 2 && !rssEmergency))
        ? MADV_COLD
        : MADV_PAGEOUT;
    const bool bgSync = (bgAdvice == MADV_PAGEOUT);
    size_t remainingBytes = static_cast<size_t>(budgetMb) * 1024ULL * 1024ULL;
    const size_t maxTargets = rssEmergency ? 32 : 12;
    const uint64_t minRecIntervalSec = rssEmergency ? 5 : 45;

    struct Target {
        HmDataPager *pager;
        int advice;
        bool sync;
    };
    std::vector<Target> targets;
    {
        std::lock_guard<std::mutex> lock(gPagersMutex);
        const size_t n = gActivePagers.size();
        if (n == 0) return;
        if (rrCursor >= n) rrCursor = 0;
        size_t scanned = 0;
        while (scanned < n && targets.size() < maxTargets) {
            HmDataPager *p = gActivePagers[rrCursor];
            rrCursor = (rrCursor + 1) % n;
            ++scanned;
            if (!p || p->closing_.load(std::memory_order_acquire)) continue;
            const bool isProt = p->isForeground_.load(std::memory_order_relaxed);
            const uint64_t lastFault = p->lastFaultSec_.load(std::memory_order_relaxed);
            const uint64_t lastRec = p->lastReclaimedSec_.load(std::memory_order_relaxed);
            const uint64_t idleSec = (lastFault > 0 && nowSec >= lastFault) ? (nowSec - lastFault) : 0;

            if (isProt) {
                // Never page out or MADV_COLD SpringBoard/backboardd/foreground
                // unless we are actually in RSS emergency (>= 3400 MB).
                if (!rssEmergency) continue;
                if (idleSec < 15) continue;
                if (lastRec > 0 && lastFault <= lastRec && (nowSec - lastRec) < 45) continue;
                p->inReclaim_.fetch_add(1, std::memory_order_acq_rel);
                targets.push_back({p, MADV_COLD, false});
            } else {
                const uint64_t minIdle = (!rssEmergency && bgAdvice == MADV_PAGEOUT)
                    ? std::max<uint64_t>(idleThreshold, 12)
                    : idleThreshold;
                if (idleSec < minIdle) continue;
                if (lastRec > 0 && lastFault <= lastRec && (nowSec - lastRec) < minRecIntervalSec) continue;
                p->inReclaim_.fetch_add(1, std::memory_order_acq_rel);
                targets.push_back({p, bgAdvice, bgSync});
            }
        }
    }

    if (targets.empty()) return;
    const auto t0 = std::chrono::steady_clock::now();
    size_t reclaimedBytes = 0;
    size_t procsDone = 0;
    for (const auto &t : targets) {
        if (remainingBytes > 0 && !gReclaimStop.load(std::memory_order_acquire) &&
            (rssEmergency || MonotonicMs() >= gReclaimQuietUntilMs.load(std::memory_order_relaxed))) {
            bool completedSweep = false;
            const size_t got = t.pager->ReclaimPagesBg(t.advice, remainingBytes, t.sync, completedSweep);
            if (completedSweep) {
                t.pager->lastReclaimedSec_.store(nowSec, std::memory_order_relaxed);
            }
            if (got > 0) {
                reclaimedBytes += got;
                ++procsDone;
                remainingBytes = (got < remainingBytes) ? (remainingBytes - got) : 0;
            }
        }
        t.pager->inReclaim_.fetch_sub(1, std::memory_order_acq_rel);
    }
    const auto dtMs = static_cast<uint64_t>(
        std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - t0).count());
    if (reclaimedBytes > 0) {
#if defined(M_FLUSH_THREAD_CACHE)
        if (pressure >= 1) {
            (void)mallopt(M_FLUSH_THREAD_CACHE, 0);
        }
#endif
        gBgReclaimedBytes.fetch_add(reclaimedBytes, std::memory_order_relaxed);
        const uint64_t rounds = gBgReclaimRounds.fetch_add(1, std::memory_order_relaxed) + 1;
        gBgReclaimLastMs.store(dtMs, std::memory_order_relaxed);
        if (rounds <= 5 || (rounds % 5) == 0) {
            const uint64_t endPss = ParseProcKb("/proc/self/smaps_rollup", "Pss:") / 1024;
            const uint64_t endAvail = ParseProcKb("/proc/meminfo", "MemAvailable:") / 1024;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
                "BgReclaim#%{public}llu procs=%{public}zu advised=%{public}zuMB time=%{public}llums p=%{public}d majFlt/s=%{public}llu PSS=%{public}llu->%{public}lluMB MemAvail=%{public}llu->%{public}lluMB",
                static_cast<unsigned long long>(rounds), procsDone, reclaimedBytes >> 20,
                static_cast<unsigned long long>(dtMs), pressure,
                static_cast<unsigned long long>(majFltPerSec),
                static_cast<unsigned long long>(effectivePssMb),
                static_cast<unsigned long long>(endPss),
                static_cast<unsigned long long>(memAvailMb),
                static_cast<unsigned long long>(endAvail));
        }
    }
}

void HmDataPager::Reset() {
    closing_.store(true, std::memory_order_release);
    if (registered_) {
        std::lock_guard<std::mutex> lock(gPagersMutex);
        gActivePagers.erase(std::remove(gActivePagers.begin(), gActivePagers.end(), this), gActivePagers.end());
        registered_ = false;
    }
    WaitReclaimIdle();
    StopAndJoinPrefetch();
    if (wsRecording_.load(std::memory_order_acquire) && !wsSaved_.load(std::memory_order_acquire)) {
        FlushWorkingSetToDisk();
    }
    {
        RwExclusiveGuard tableGuard(mappingsTableLock_);
        if (mappings_ && mappingCount_ > 0 && base_) {
            for (size_t mIdx = 0; mIdx < mappingCount_; ++mIdx) {
                const auto &mapping = mappings_[mIdx];
                if (mapping.sparseMemfdMapped) {
                    mmap(base_ + mapping.start, static_cast<size_t>(mapping.size),
                         PROT_NONE, MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
                    continue;
                }
                const size_t total = mapping.pageCount;
                size_t i = 0;
                while (i < total) {
                    while (i < total && mapping.loaded[i] != 2) ++i;
                    if (i >= total) break;
                    const size_t runStart = i;
                    while (i < total && mapping.loaded[i] == 2) ++i;
                    mmap(base_ + mapping.start + runStart * PAGE, (i - runStart) * PAGE,
                         PROT_NONE, MAP_FIXED | MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
                }
            }
        }
        mappings_.reset();
        mappingCount_ = 0;
        {
            FutexLockGuard execGuard(execRangesLock_);
            execRanges_.clear();
        }
        lastExecTrimSec_.store(0, std::memory_order_relaxed);
        if (fd_ >= 0) close(fd_);
        if (backingFd_ >= 0) close(backingFd_);
        if (!backingPath_.empty()) {
            unlink(backingPath_.c_str());
            backingPath_.clear();
        }
        fd_ = -1; backingFd_ = -1; backingIsTempFile_ = false; backingSparse_ = false;
        backingDisabled_.store(false, std::memory_order_relaxed);
        backingSize_ = 0;
        base_ = nullptr; span_ = 0; preferred_ = 0;
        pages_.store(0, std::memory_order_relaxed);
        error_.store("", std::memory_order_release);
        sharedCleanClusters_.store(0, std::memory_order_relaxed);
        rebasedMemfdClusters_.store(0, std::memory_order_relaxed);
        anonFallbackClusters_.store(0, std::memory_order_relaxed);
        signer_ = nullptr;
        index_.reset();
        lastFaultSec_.store(0, std::memory_order_relaxed);
        lastReclaimedSec_.store(0, std::memory_order_relaxed);
        reclaimMappingCursor_ = 0;
        dirtySinceSync_.store(false, std::memory_order_relaxed);
        wsRecording_.store(false, std::memory_order_release);
        wsReady_.store(false, std::memory_order_release);
        wsSaved_.store(false, std::memory_order_relaxed);
        wsCount_.store(0, std::memory_order_relaxed);
        wsRecordDeadlineMs_ = 0;
        wsBuf_.reset();
        wsPath_.clear();
    }
    closing_.store(false, std::memory_order_release);
}

std::shared_ptr<const HmDataIndex> HmDataPager::OpenIndex(const char *path, uint8_t *base,
    uint64_t span, const uint8_t *uuid, uint64_t expectedPreferred, const char *&error) {
    const int fd = OpenFile(path);
    if (fd < 0) {
        error = errno == ENOENT ? "cache-data-not-staged" : "cache-data-open-failed";
        return nullptr;
    }
    struct stat info {};
    if (fstat(fd, &info) || !S_ISREG(info.st_mode)) {
        close(fd); error = "cache-data-header-invalid"; return nullptr;
    }
    const uint64_t modifiedNs = ModifiedNs(info);
    const auto device = uint64_t(info.st_dev);
    {
        std::lock_guard<std::mutex> lock(indexMutex);
        for (auto &entry : indexCache) {
            if (entry.path == path && entry.device == device && entry.inode == info.st_ino &&
                    entry.bytes == uint64_t(info.st_size) && entry.modifiedNs == modifiedNs) {
                close(fd); return entry.index;
            }
        }
    }
    std::array<uint8_t, 64> header {};
    if (!Read(fd, 0, header.data(), header.size()) || std::memcmp(header.data(), "HMDATA01", 8) ||
            std::memcmp(header.data() + 8, uuid, 16) || Q(header.data() + 32) != span ||
            (expectedPreferred && Q(header.data() + 24) != expectedPreferred) ||
            Q(header.data() + 48) != uint64_t(info.st_size)) {
        close(fd); error = "cache-data-header-invalid"; return nullptr;
    }
    const auto count = Q(header.data() + 40), metadataSize = uint64_t(W(header.data() + 56));
    if (!count || count > 16384 || metadataSize < 64 + count * 80 || metadataSize > 16 * 1024 * 1024 ||
            metadataSize > uint64_t(info.st_size) || metadataSize % PAGE) {
        close(fd); error = "cache-data-index-invalid"; return nullptr;
    }
    std::vector<uint8_t> metadata(metadataSize - 64);
    if (!Read(fd, 64, metadata.data(), metadata.size()) ||
            Crc(metadata.data(), metadata.size()) != W(header.data() + 60)) {
        close(fd); error = "cache-data-index-crc-mismatch"; return nullptr;
    }
    auto index = std::make_shared<HmDataIndex>();
    index->path = path;
    index->device = device;
    index->inode = info.st_ino;
    index->fileBytes = info.st_size;
    index->modifiedNs = modifiedNs;
    index->preferred = Q(header.data() + 24);
    for (size_t i = 0; i < count; ++i) {
        const auto *p = metadata.data() + i * 80;
        const auto protection = Q(p + 24), initial = (protection >> 8) & 7;
        HmDataMapping mapping {Q(p), Q(p + 8), Q(p + 16), protection & 7, Q(p + 32), Q(p + 40),
            Q(p + 48), Q(p + 56), Q(p + 64), uint32_t(initial)};
        const auto tableFits = [metadataSize](uint64_t at, uint64_t entries, uint64_t width) {
            return at >= 64 && at <= metadataSize && entries <= (metadataSize - at) / width;
        };
        if (!mapping.size || mapping.start % PAGE || mapping.size % PAGE ||
            mapping.start >= span || mapping.size > span - mapping.start ||
            (i && index->mappings.back().start + index->mappings.back().size > mapping.start) ||
            protection & ~0x303ULL || initial & ~mapping.maximum ||
            mapping.dataOffset < metadataSize || mapping.dataOffset % PAGE ||
            mapping.dataOffset > index->fileBytes || mapping.size > index->fileBytes - mapping.dataOffset ||
            !tableFits(mapping.crcOffset, mapping.size / PAGE, 4) || Q(p + 72) ||
            (mapping.slidePage != 0 && mapping.slidePage != 4096 && mapping.slidePage != PAGE) ||
            (mapping.slidePage && (mapping.startsCount > mapping.size / mapping.slidePage ||
                !tableFits(mapping.startsOffset, mapping.startsCount, 2))) ||
            (!mapping.slidePage && (mapping.startsCount || mapping.startsOffset || mapping.valueAdd))) {
            close(fd); error = "cache-data-mapping-invalid"; return nullptr;
        }
        index->mappings.push_back(mapping);
    }
    if (info.st_size > 0) {
        void *mapped = mmap(nullptr, static_cast<size_t>(info.st_size), PROT_READ, MAP_SHARED, fd, 0);
        if (mapped != MAP_FAILED) {
            index->mapped = static_cast<const uint8_t *>(mapped);
            index->mappedSize = static_cast<size_t>(info.st_size);
            (void)madvise(mapped, static_cast<size_t>(metadataSize), MADV_WILLNEED);
            for (const auto &m : index->mappings) {
                if (m.slidePage && m.startsCount > 0) {
                    MadviseWillNeedAligned(index->mapped, m.startsOffset, m.startsCount * 2, index->mappedSize);
                }
            }
        }
    }
    index->packFd = fd;
    std::lock_guard<std::mutex> lock(indexMutex);
    for (auto &entry : indexCache) {
        if (entry.path == path && entry.device == device && entry.inode == info.st_ino &&
                entry.bytes == index->fileBytes && entry.modifiedNs == modifiedNs) {
            return entry.index;
        }
    }
    indexCache.erase(std::remove_if(indexCache.begin(), indexCache.end(),
        [path](const CachedIndex &entry) { return entry.path == path; }), indexCache.end());
    indexCache.push_back({path, device, index->inode, index->fileBytes, modifiedNs, index});
    return index;
}

bool HmDataPager::Attach(std::shared_ptr<const HmDataIndex> index, uint8_t *base,
    uint64_t span, Signer signer) {
    Reset();
    if (!index || index->mappings.empty() || !base) return false;
    if (!EnsureStagingPool()) {
        error_.store("cache-data-staging-pool-failed", std::memory_order_release);
        return false;
    }
    if (!index->mapped && index->packFd < 0) {
        fd_ = OpenFile(index->path.c_str());
        if (fd_ < 0) {
            error_.store(errno == ENOENT ? "cache-data-not-staged" : "cache-data-open-failed",
                         std::memory_order_release);
            return false;
        }
        struct stat info {};
        if (fstat(fd_, &info) || !S_ISREG(info.st_mode) ||
                uint64_t(info.st_dev) != index->device || info.st_ino != index->inode ||
                uint64_t(info.st_size) != index->fileBytes || ModifiedNs(info) != index->modifiedNs) {
            error_.store("cache-data-file-changed", std::memory_order_release);
            return false;
        }
    }
    const size_t count = index->mappings.size();
    auto mappings = std::make_unique<Mapping[]>(count);
    for (size_t i = 0; i < count; ++i) {
        const auto &source = index->mappings[i];
        if (source.start >= span || source.size > span - source.start) {
            error_.store("cache-data-mapping-invalid", std::memory_order_release);
            return false;
        }
        Mapping &mapping = mappings[i];
        mapping.start = source.start;
        mapping.size = source.size;
        mapping.dataOffset = source.dataOffset;
        mapping.maximum = source.maximum;
        mapping.slidePage = source.slidePage;
        mapping.valueAdd = source.valueAdd;
        mapping.startsOffset = source.startsOffset;
        mapping.startsCount = source.startsCount;
        mapping.crcOffset = source.crcOffset;
        mapping.pageCount = static_cast<size_t>(source.size / PAGE);
        mapping.residentWords = (mapping.pageCount + 63U) / 64U;
        mapping.permissions = std::make_unique<std::atomic<uint8_t>[]>(mapping.pageCount);
        for (size_t p = 0; p < mapping.pageCount; ++p) {
            mapping.permissions[p].store(static_cast<uint8_t>(source.initialProtection), std::memory_order_relaxed);
        }
        mapping.loaded.assign(mapping.pageCount, 0);
        mapping.residentBits = std::make_unique<std::atomic<uint64_t>[]>(mapping.residentWords);
        for (size_t w = 0; w < mapping.residentWords; ++w) {
            mapping.residentBits[w].store(0, std::memory_order_relaxed);
        }
        mapping.initState.store(0, std::memory_order_relaxed);
        mapping.allowWholeRo.store(source.initialProtection == PROT_READ, std::memory_order_relaxed);
        mapping.sparseMemfdMapped = false;
    }

    const HmPagerGlobalConfig cfg = GetGlobalConfig();
    std::string dirCopy;
    {
        std::lock_guard<std::mutex> lock(gConfigMutex);
        dirCopy = gBackingDir;
    }

    {
        RwExclusiveGuard tableGuard(mappingsTableLock_);
        base_ = base; span_ = span; preferred_ = index->preferred; signer_ = signer;
        index_ = std::move(index);
        mappings_ = std::move(mappings);
        mappingCount_ = count;
        sparseMprotect_ = cfg.sparseMprotect;
        reclaimBudgetMb_ = cfg.reclaimBudgetMb;
        const uint64_t effCluster = clusterPagesOverride_ ? clusterPagesOverride_ : cfg.clusterPages;
        clusterPages_.store(std::clamp<uint64_t>(effCluster ? effCluster : 8, 1, kMaxClusterPages),
                            std::memory_order_release);
        backingDisabled_.store(false, std::memory_order_relaxed);

        // Foreground & boot-critical processes use atomic in-memory `memfd_create`
        // (zero flash open/pwrite/unlink I/O, 100% atomic multi-thread PTE swap),
        // while background daemons stay on disk-backed `tmpfile` for low-RSS reclaim.
        if (!ephemeralAnon_.load(std::memory_order_relaxed) &&
            !isForeground_.load(std::memory_order_relaxed) &&
            cfg.backingMode == HmPagerBackingMode::TempFile && !dirCopy.empty()) {
            const uint64_t seq = gBackingFileSeq.fetch_add(1, std::memory_order_relaxed) + 1;
            char nameBuf[96];
            std::snprintf(nameBuf, sizeof(nameBuf), "/hm_pager_%d_%llu.bin",
                          static_cast<int>(getpid()), static_cast<unsigned long long>(seq));
            std::string path = dirCopy + nameBuf;
            int tfd = open(path.c_str(), O_RDWR | O_CREAT | O_EXCL | O_CLOEXEC, 0600);
            if (tfd >= 0) {
                if (ftruncate(tfd, static_cast<off_t>(span_)) == 0) {
                    backingFd_ = tfd;
                    backingIsTempFile_ = true;
                    backingSparse_ = true;
                    backingSize_ = span_;
                    backingPath_ = std::move(path);
                } else {
                    close(tfd);
                    unlink(path.c_str());
                }
            }
        }

#ifdef __NR_memfd_create
        if (!ephemeralAnon_.load(std::memory_order_relaxed) && backingFd_ < 0) {
            backingFd_ = static_cast<int>(syscall(__NR_memfd_create, "hm_cache_data", 1U /* MFD_CLOEXEC */));
            if (backingFd_ >= 0) {
                backingIsTempFile_ = false;
                if (ftruncate(backingFd_, static_cast<off_t>(span_)) == 0) {
                    backingSparse_ = true;
                    backingSize_ = span_;
                } else {
                    backingSparse_ = false;
                    backingSize_ = 0;
                }
            }
        }
#endif

        if (backingFd_ >= 0) {
            static std::atomic<uint32_t> sBackingLogs {0};
            if (sBackingLogs.fetch_add(1, std::memory_order_relaxed) < 2) {
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
                    "HmDataPager backing=%{public}s fd=%{public}d sparse=%{public}d span=0x%{public}llx cluster=%{public}lluKB",
                    backingIsTempFile_ ? "tmpfile" : "memfd",
                    backingFd_, int(backingSparse_),
                    static_cast<unsigned long long>(span_),
                    static_cast<unsigned long long>((clusterPages_.load(std::memory_order_relaxed) * PAGE) >> 10));
            }
        }
    }

    lastFaultSec_.store(MonotonicSec(), std::memory_order_relaxed);
    {
        std::lock_guard<std::mutex> lock(gPagersMutex);
        gActivePagers.push_back(this);
        registered_ = true;
    }
    return true;
}

bool HmDataPager::Open(const char *path, uint8_t *base, uint64_t span, const uint8_t *uuid, Signer signer,
    uint64_t expectedPreferred) {
    Reset();
    const char *error = "";
    auto index = OpenIndex(path, base, span, uuid, expectedPreferred, error);
    if (index && Attach(std::move(index), base, span, signer)) return true;
    const char *attachError = Error();
    Reset();
    error_.store(error[0] ? error : attachError[0] ? attachError : "cache-data-open-failed",
                 std::memory_order_release);
    return false;
}

HmDataPager::Mapping *HmDataPager::FindLocked(uint64_t address, uint64_t size, uint32_t *outIdx) const {
    if (!base_ || !mappings_ || mappingCount_ == 0 || address < reinterpret_cast<uintptr_t>(base_)) return nullptr;
    const auto offset = address - reinterpret_cast<uintptr_t>(base_);
    Mapping *begin = mappings_.get();
    Mapping *end = begin + mappingCount_;
    auto *found = std::upper_bound(begin, end, offset,
        [](uint64_t value, const Mapping &mapping) { return value < mapping.start; });
    if (found == begin) return nullptr;
    auto &m = *--found;
    if (size <= m.size && offset - m.start <= m.size - size) {
        if (outIdx) *outIdx = static_cast<uint32_t>(&m - begin);
        return &m;
    }
    return nullptr;
}

bool HmDataPager::ContainsLocked(uint64_t address, uint64_t size) const {
    if (!size) return FindLocked(address, 0) != nullptr;
    while (size) {
        auto *m = FindLocked(address, 1);
        if (!m) return false;
        const auto offset = address - reinterpret_cast<uintptr_t>(base_);
        if (m->loaded[(offset - m->start) / PAGE] == 3) return false;
        const auto step = std::min(size, PAGE - offset % PAGE);
        address += step; size -= step;
    }
    return true;
}

bool HmDataPager::Contains(uint64_t address, uint64_t size) const {
    if (closing_.load(std::memory_order_acquire)) return false;
    RwSharedGuard tableGuard(mappingsTableLock_);
    if (closing_.load(std::memory_order_acquire)) return false;
    return ContainsLocked(address, size);
}

void HmDataPager::RegisterExecRange(uint64_t addr, uint64_t size) {
    if (!addr || !size) return;
    FutexLockGuard guard(execRangesLock_);
    execRanges_.emplace_back(addr, size);
}

void HmDataPager::MarkLoaded(uint64_t offset, uint64_t size, uint8_t protection) {
    if (offset % PAGE || size % PAGE || offset > span_ || size > span_ - offset) return;
    RwSharedGuard tableGuard(mappingsTableLock_);
    if (!mappings_ || mappingCount_ == 0) return;
    Mapping *begin = mappings_.get();
    Mapping *endPtr = begin + mappingCount_;
    auto *it = std::lower_bound(begin, endPtr, offset,
        [](const Mapping &mapping, uint64_t value) { return mapping.start + mapping.size <= value; });
    const uint64_t kClusterPages = std::clamp<uint64_t>(
        clusterPages_.load(std::memory_order_relaxed), 1, kMaxClusterPages);
    for (; it != endPtr && it->start < offset + size; ++it) {
        auto &m = *it;
        const auto start = std::max(offset, m.start), end = std::min(offset + size, m.start + m.size);
        if (end <= start) continue;
        const uint32_t mappingIdx = static_cast<uint32_t>(&m - begin);
        if (m.initState.load(std::memory_order_acquire) == 0) {
            FutexLockGuard initGuard(m.initLock);
            m.allowWholeRo.store(false, std::memory_order_release);
            if (m.initState.load(std::memory_order_relaxed) == 0) {
                m.initState.store(1, std::memory_order_release);
            }
        }
        const uint64_t firstPage = (start - m.start) / PAGE;
        const uint64_t endPage = (end - m.start) / PAGE;
        for (uint64_t p = firstPage; p < endPage; ) {
            const uint64_t cIdx = p / kClusterPages;
            const uint64_t sliceEnd = std::min<uint64_t>((cIdx + 1) * kClusterPages, endPage);
            {
                FutexLockGuard clusterGuard(clusterLocks_[(mappingIdx ^ cIdx) & (kClusterLockStripes - 1)]);
                for (uint64_t i = p; i < sliceEnd; ++i) {
                    m.loaded[i] = (protection & 4) ? 3 : 1;
                    m.permissions[i].store(protection, std::memory_order_release);
                }
                m.SetResidentRange(p, sliceEnd);
            }
            p = sliceEnd;
        }
    }
}

bool HmDataPager::ReserveUnloaded(bool legacy) {
    RwSharedGuard tableGuard(mappingsTableLock_);
    if (!base_ || !mappings_ || mappingCount_ == 0) return false;
    size_t runs = 0;
    // Do NOT eagerly map all ~250 zero-rebase `packFd` mappings upfront:
    // on MRT-AL10 that created ~250 `pack` VMAs + ~250 `anonNone` split VMAs
    // (~500 VMAs per process = 27,000 VMAs at 54 procs) for regions that most
    // daemons never touch. Instead, let `LoadClusterLocked()` demand-map only touched
    // clean clusters from `packFd` via Level-0 `MAP_PRIVATE | MAP_FIXED`.
    if (legacy) {
        for (size_t mIdx = 0; mIdx < mappingCount_; ++mIdx) {
            const auto &m = mappings_[mIdx];
            const size_t totalPages = m.pageCount;
            size_t i = 0;
            while (i < totalPages) {
                while (i < totalPages && m.loaded[i] != 0) ++i;
                if (i >= totalPages) break;
                const size_t runStart = i;
                while (i < totalPages && m.loaded[i] == 0) ++i;
                const size_t runBytes = (i - runStart) * PAGE;
                auto *runAddr = base_ + m.start + runStart * PAGE;
                ++runs;
                if (mmap(runAddr, runBytes, PROT_NONE,
                         MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED | MAP_NORESERVE, -1, 0) == MAP_FAILED) {
                    const int err = errno;
                    static std::atomic<uint32_t> sReserveErrLogs {0};
                    if (sReserveErrLogs.fetch_add(1, std::memory_order_relaxed) < 4) {
                        const size_t vmas = CountSelfVmas();
                        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosPager",
                            "ReserveUnloaded failed errno=%{public}d vmas=%{public}zu addr=%{public}p len=%{public}zu runs=%{public}zu mappings=%{public}zu",
                            err, vmas, static_cast<void *>(runAddr), runBytes, runs, mappingCount_);
                        LogSelfVmaBreakdown("reserve-fail");
                    }
                    error_.store("cache-data-reserve-failed", std::memory_order_release);
                    return false;
                }
            }
        }
    }
    if (LogVmaOnReserveEnabled()) {
        static std::atomic<uint32_t> sReserveOkLogs {0};
        const uint32_t okIdx = sReserveOkLogs.fetch_add(1, std::memory_order_relaxed);
        if (okIdx == 0 || okIdx == 15) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
                "ReserveUnloaded ok #%{public}u legacy=%{public}d mappings=%{public}zu runs=%{public}zu",
                okIdx, int(legacy), mappingCount_, runs);
            LogSelfVmaBreakdown(okIdx == 0 ? "reserve-first" : "reserve-16th");
        }
    }
    return true;
}

void HmDataPager::RecordHotAndWs(uint32_t mappingIdx, uint64_t clusterIdx, uint64_t clusterStartPage) noexcept {
    if (recordHotClusters_.load(std::memory_order_relaxed)) {
        const uint32_t cur = gHotClusterCount.load(std::memory_order_relaxed);
        if (cur < kMaxRecordedHotClusters) {
            const uint32_t slot = gHotClusterCount.fetch_add(1, std::memory_order_relaxed);
            if (slot < kMaxRecordedHotClusters) {
                gHotClusterBuf[slot] = {mappingIdx, static_cast<uint32_t>(clusterStartPage)};
            }
        }
    }
    if (wsRecording_.load(std::memory_order_acquire) && wsReady_.load(std::memory_order_acquire)) {
        const uint64_t nowMs = MonotonicMs();
        if (nowMs <= wsRecordDeadlineMs_) {
            if (wsCount_.load(std::memory_order_relaxed) < kMaxWsEntries) {
                const uint32_t slot = wsCount_.fetch_add(1, std::memory_order_relaxed);
                if (slot < kMaxWsEntries && wsBuf_) {
                    const uint64_t packed = (static_cast<uint64_t>(mappingIdx) << 32) |
                                            static_cast<uint64_t>(clusterIdx);
                    wsBuf_[slot].store(packed, std::memory_order_release);
                    if (slot + 1 == kMaxWsEntries) {
                        gWsFlushPending.store(true, std::memory_order_release);
                    }
                }
            }
        } else {
            gWsFlushPending.store(true, std::memory_order_release);
        }
    }
}

bool HmDataPager::EnsureMappingInit(Mapping &m, uint32_t mappingIdx, bool &outLoadedByWholeRo) {
    outLoadedByWholeRo = false;
    if (m.initState.load(std::memory_order_acquire) != 0) return true;
    FutexLockGuard initGuard(m.initLock);
    if (m.initState.load(std::memory_order_acquire) != 0) return true;

    const uint64_t totalPages = m.pageCount;
    const int packFd = (index_ && index_->packFd >= 0) ? index_->packFd : fd_;
    const bool verifyCrc = VerifyDataPageCrcEnabled();

    // Whole-mapping lazy load for zero-rebase pure read-only mappings:
    // Untouched mappings consume 0 VMAs; once touched, map the whole mapping in
    // ONE single `packFd` VMA with 0 disk writes and 4 KiB hardware demand paging.
    if (m.slidePage == 0 && packFd >= 0 && !verifyCrc && m.allowWholeRo.load(std::memory_order_acquire)) {
        bool allUnloadedRo = true;
        for (size_t i = 0; i < totalPages; ++i) {
            if (m.loaded[i] != 0 || m.permissions[i].load(std::memory_order_relaxed) != PROT_READ) {
                allUnloadedRo = false;
                break;
            }
        }
        if (allUnloadedRo) {
            void *mappedAddr = mmap(base_ + m.start, static_cast<size_t>(m.size),
                PROT_READ, MAP_PRIVATE | MAP_FIXED, packFd, static_cast<off_t>(m.dataOffset));
            if (mappedAddr != MAP_FAILED) {
                std::fill(m.loaded.begin(), m.loaded.end(), 2);
                m.SetResidentRange(0, totalPages);
                m.initState.store(2, std::memory_order_release);
                sharedCleanClusters_.fetch_add(1, std::memory_order_relaxed);
                pages_.fetch_add(totalPages, std::memory_order_relaxed);
                RecordClusterStats(true, false, totalPages);
                RecordHotAndWs(mappingIdx, 0ULL, 0ULL);
                outLoadedByWholeRo = true;
                return true;
            }
        }
    }

    const bool useSparseMprot = (backingFd_ >= 0) && backingSparse_ && !backingIsTempFile_ &&
        !backingDisabled_.load(std::memory_order_acquire) && sparseMprotect_;
    if (useSparseMprot && !m.sparseMemfdMapped) {
        bool anyLoaded = false;
        for (size_t w = 0; w < m.residentWords; ++w) {
            if (m.residentBits[w].load(std::memory_order_relaxed) != 0) {
                anyLoaded = true;
                break;
            }
        }
        if (!anyLoaded) {
            void *whole = mmap(base_ + m.start, static_cast<size_t>(m.size),
                PROT_NONE, MAP_SHARED | MAP_FIXED, backingFd_, static_cast<off_t>(m.start));
            if (whole != MAP_FAILED) {
                m.sparseMemfdMapped = true;
                gSparseMprotMaps.fetch_add(1, std::memory_order_relaxed);
            }
        }
    }
    m.initState.store(1, std::memory_order_release);
    return true;
}

bool HmDataPager::LoadClusterLocked(Mapping &m, uint32_t mappingIdx, uint64_t index, uint64_t kClusterPages) {
    if (m.loaded[index]) return true;
    const auto loadT0 = std::chrono::steady_clock::now();
    struct LoadTimerGuard {
        std::chrono::steady_clock::time_point t0;
        ~LoadTimerGuard() {
            const auto us = static_cast<uint64_t>(
                std::chrono::duration_cast<std::chrono::microseconds>(
                    std::chrono::steady_clock::now() - t0).count());
            gLoadCalls.fetch_add(1, std::memory_order_relaxed);
            gLoadTotalUs.fetch_add(us, std::memory_order_relaxed);
        }
    } loadTimer {loadT0};
    const uint64_t totalPages = m.pageCount;
    const uint8_t targetPerm = m.permissions[index].load(std::memory_order_acquire);
    if (!targetPerm) return false;
    const int packFd = (index_ && index_->packFd >= 0) ? index_->packFd : fd_;
    const bool verifyCrc = VerifyDataPageCrcEnabled();

    const uint64_t clusterIdx = index / kClusterPages;
    const uint64_t alignedStart = clusterIdx * kClusterPages;
    const uint64_t alignedEnd = std::min<uint64_t>(alignedStart + kClusterPages, totalPages);
    uint64_t clusterStart = index;
    while (clusterStart > alignedStart &&
           m.loaded[clusterStart - 1] == 0 &&
           m.permissions[clusterStart - 1].load(std::memory_order_relaxed) == targetPerm) {
        --clusterStart;
    }
    uint64_t clusterEnd = index + 1;
    while (clusterEnd < alignedEnd &&
           m.loaded[clusterEnd] == 0 &&
           m.permissions[clusterEnd].load(std::memory_order_relaxed) == targetPerm) {
        ++clusterEnd;
    }
    const uint64_t clusterCount = clusterEnd - clusterStart;
    const uint64_t clusterBytes = clusterCount * PAGE;
    auto *clusterAddr = base_ + m.start + clusterStart * PAGE;

    const uint8_t *mapped = index_ ? index_->mapped : nullptr;

    auto rangeHasRebase = [&](uint64_t startIdx, uint64_t endIdx, bool &outRebased) -> bool {
        outRebased = false;
        if (!m.slidePage) return true;
        for (uint64_t pIdx = startIdx; pIdx < endIdx && !outRebased; ++pIdx) {
            for (uint64_t sub = 0; sub < PAGE; sub += m.slidePage) {
                const auto slideIndex = (pIdx * PAGE + sub) / m.slidePage;
                if (slideIndex >= m.startsCount) continue;
                uint16_t start = 0xffff;
                if (mapped) {
                    std::memcpy(&start, mapped + m.startsOffset + slideIndex * 2, 2);
                } else if (!Read(packFd, m.startsOffset + slideIndex * 2, &start, 2)) {
                    error_.store("cache-data-chain-read-failed", std::memory_order_release);
                    return false;
                }
                if (start != 0xffff) {
                    outRebased = true;
                    break;
                }
            }
        }
        return true;
    };

    bool anyRebased = false;
    if (!rangeHasRebase(clusterStart, clusterEnd, anyRebased)) {
        return false;
    }

    // Level 0: Direct file-backed MAP_PRIVATE | MAP_FIXED mapping for clean clusters.
    bool mappedSharedClean = false;
    if (!anyRebased && !m.sparseMemfdMapped && packFd >= 0 && !verifyCrc) {
        const off_t packOff = static_cast<off_t>(m.dataOffset + clusterStart * PAGE);
        void *mappedAddr = mmap(clusterAddr, static_cast<size_t>(clusterBytes),
            targetPerm, MAP_PRIVATE | MAP_FIXED, packFd, packOff);
        if (mappedAddr != MAP_FAILED) {
            mappedSharedClean = true;
        } else {
            const int err = errno;
            static std::atomic<uint32_t> sCleanMapErrLogs {0};
            if (sCleanMapErrLogs.fetch_add(1, std::memory_order_relaxed) < 4) {
                const size_t vmas = CountSelfVmas();
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosPager",
                    "Level-0 shared-clean mmap failed errno=%{public}d vmas=%{public}zu; falling back",
                    err, vmas);
            }
        }
    }

    bool mappedViaBacking = false;
    if (!mappedSharedClean) {
        StagingSlotGuard stagingGuard;
        uint8_t *stagingBase = stagingGuard.get();
        if (!stagingBase) {
            error_.store("cache-data-staging-missing", std::memory_order_release);
            return false;
        }

        auto prepareChunk = [&](uint64_t chunkStartPage, uint64_t chunkPages) -> bool {
            const uint64_t chunkBytes = chunkPages * PAGE;
            uint8_t crcBuf[4 * kStagingChunkPages];
            if (verifyCrc) {
                if (mapped) {
                    std::memcpy(crcBuf, mapped + m.crcOffset + chunkStartPage * 4, chunkPages * 4);
                } else if (!Read(packFd, m.crcOffset + chunkStartPage * 4, crcBuf, chunkPages * 4)) {
                    error_.store("cache-data-crc-read-failed", std::memory_order_release);
                    return false;
                }
            }
            if (mapped) {
                std::memcpy(stagingBase, mapped + m.dataOffset + chunkStartPage * PAGE, chunkBytes);
            } else if (!Read(packFd, m.dataOffset + chunkStartPage * PAGE, stagingBase, chunkBytes)) {
                error_.store("cache-data-page-read-failed", std::memory_order_release);
                return false;
            }
            for (uint64_t k = 0; k < chunkPages; ++k) {
                const uint64_t pIdx = chunkStartPage + k;
                auto *staging = stagingBase + k * PAGE;
                auto *page = base_ + m.start + pIdx * PAGE;
                if (verifyCrc && Crc(staging, PAGE) != W(crcBuf + k * 4)) {
                    error_.store("cache-data-page-crc-mismatch", std::memory_order_release);
                    return false;
                }
                if (anyRebased && m.slidePage) {
                    for (uint64_t sub = 0; sub < PAGE; sub += m.slidePage) {
                        const auto slideIndex = (pIdx * PAGE + sub) / m.slidePage;
                        if (slideIndex >= m.startsCount) continue;
                        uint16_t start = 0xffff;
                        if (mapped) {
                            std::memcpy(&start, mapped + m.startsOffset + slideIndex * 2, 2);
                        } else if (!Read(packFd, m.startsOffset + slideIndex * 2, &start, 2)) {
                            error_.store("cache-data-chain-read-failed", std::memory_order_release);
                            return false;
                        }
                        if (start == 0xffff) continue;
                        uint64_t at = start;
                        while (true) {
                            if (at % 8 || at + 8 > m.slidePage) {
                                error_.store("cache-data-chain-outside-page", std::memory_order_release);
                                return false;
                            }
                            auto *slot = staging + sub + at;
                            const auto slotFinalAddr = reinterpret_cast<uintptr_t>(page) + sub + at;
                            const auto raw = Q(slot);
                            const auto target = raw & ((1ULL << 34) - 1);
                            const bool auth = raw >> 63;
                            if ((!auth && ((raw >> 42) & 0x3ff)) || m.valueAdd > UINT64_MAX - target ||
                                m.valueAdd + target < preferred_) {
                                error_.store("cache-data-rebase-invalid", std::memory_order_release);
                                return false;
                            }
                            uint64_t value = reinterpret_cast<uintptr_t>(base_) + m.valueAdd + target - preferred_;
                            if (auth) {
                                if (!signer_) {
                                    error_.store("cache-data-pac-signer-missing", std::memory_order_release);
                                    return false;
                                }
                                const auto diversity = (raw >> 34) & 0xffff;
                                const auto modifier = raw & (1ULL << 50) ?
                                    ((slotFinalAddr & 0x0000ffffffffffffULL) | (diversity << 48)) : diversity;
                                value = signer_(value, modifier, raw & (1ULL << 51) ? 2 : 0);
                            } else {
                                value |= ((raw >> 34) & 255) << 56;
                            }
                            std::memcpy(slot, &value, 8);
                            const auto next = ((raw >> 52) & 0x7ff) * 8;
                            if (!next) break;
                            at += next;
                        }
                    }
                }
            }
            return true;
        };

        // Level 1: Publish entire cluster atomically via sparse TempFile (or memfd)
        // + single mmap(MAP_SHARED | MAP_FIXED). Chunked pwrite keeps staging RAM
        // bounded at 256 KiB even for 1–4 MiB clusters.
        if (backingFd_ >= 0 && !backingDisabled_.load(std::memory_order_acquire)) {
            uint64_t fileOff = 0;
            bool prepOk = true;
            if (backingSparse_) {
                fileOff = m.start + clusterStart * PAGE;
            } else {
                FutexLockGuard growGuard(backingGrowLock_);
                fileOff = backingSize_;
                if (ftruncate(backingFd_, static_cast<off_t>(backingSize_ + clusterBytes)) != 0) {
                    prepOk = false;
                } else {
                    backingSize_ += clusterBytes;
                }
            }
            if (prepOk) {
                for (uint64_t offPages = 0; offPages < clusterCount; offPages += kStagingChunkPages) {
                    const uint64_t chunkPages = std::min<uint64_t>(kStagingChunkPages, clusterCount - offPages);
                    if (!prepareChunk(clusterStart + offPages, chunkPages)) {
                        return false;
                    }
                    if (!PwriteAll(backingFd_, stagingBase, static_cast<size_t>(chunkPages * PAGE),
                                   static_cast<off_t>(fileOff + offPages * PAGE))) {
                        const int err = errno;
                        static std::atomic<uint32_t> sPwriteErrLogs {0};
                        if (sPwriteErrLogs.fetch_add(1, std::memory_order_relaxed) < 4) {
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosPager",
                                "Level-1 backing pwrite failed errno=%{public}d len=%{public}llu; demoting to anon",
                                err, static_cast<unsigned long long>(chunkPages * PAGE));
                        }
                        prepOk = false;
                        break;
                    }
                }
            }
            if (prepOk) {
                if (m.sparseMemfdMapped) {
                    if (mprotect(clusterAddr, static_cast<size_t>(clusterBytes), targetPerm) == 0) {
                        mappedViaBacking = true;
                        dirtySinceSync_.store(true, std::memory_order_release);
                        gSparseMprotHits.fetch_add(1, std::memory_order_relaxed);
                    }
                } else {
                    void *mappedAddr = mmap(clusterAddr, static_cast<size_t>(clusterBytes),
                        targetPerm, MAP_SHARED | MAP_FIXED, backingFd_, static_cast<off_t>(fileOff));
                    if (mappedAddr != MAP_FAILED) {
                        mappedViaBacking = true;
                        dirtySinceSync_.store(true, std::memory_order_release);
                    } else {
                        const int err = errno;
                        static std::atomic<uint32_t> sMapErrLogs {0};
                        if (sMapErrLogs.fetch_add(1, std::memory_order_relaxed) < 4) {
                            const size_t vmas = CountSelfVmas();
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosPager",
                                "Level-1 backing mmap failed errno=%{public}d vmas=%{public}zu; demoting to anon",
                                err, vmas);
                        }
                    }
                }
            }
            if (!mappedViaBacking) {
                // Keep backingFd_ open until Reset() and keep m.sparseMemfdMapped unchanged
                // so sibling clusters safely map MAP_PRIVATE|MAP_ANONYMOUS instead of
                // mprotect-ing an unwritten MAP_SHARED memfd VMA.
                backingDisabled_.store(true, std::memory_order_release);
            }
        }
        if (!mappedViaBacking) {
            if (m.sparseMemfdMapped) {
                if (mmap(clusterAddr, clusterBytes, PROT_READ | PROT_WRITE,
                         MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0) == MAP_FAILED) {
                    const int err = errno;
                    static std::atomic<uint32_t> sMapErrLogs {0};
                    if (sMapErrLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
                        const size_t vmas = CountSelfVmas();
                        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosPager",
                            "Load anon mmap(RW) failed errno=%{public}d vmas=%{public}zu addr=%{public}p len=%{public}llu",
                            err, vmas, static_cast<void *>(clusterAddr), static_cast<unsigned long long>(clusterBytes));
                    }
                    error_.store("cache-data-page-map-failed", std::memory_order_release);
                    return false;
                }
            } else if (mprotect(clusterAddr, clusterBytes, PROT_READ | PROT_WRITE)) {
                const int err = errno;
                static std::atomic<uint32_t> sMapErrLogs {0};
                if (sMapErrLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
                    const size_t vmas = CountSelfVmas();
                    OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosPager",
                        "Load mprotect(RW) failed errno=%{public}d vmas=%{public}zu addr=%{public}p len=%{public}llu",
                        err, vmas, static_cast<void *>(clusterAddr), static_cast<unsigned long long>(clusterBytes));
                }
                error_.store("cache-data-page-map-failed", std::memory_order_release);
                return false;
            }
            for (uint64_t offPages = 0; offPages < clusterCount; offPages += kStagingChunkPages) {
                const uint64_t chunkPages = std::min<uint64_t>(kStagingChunkPages, clusterCount - offPages);
                if (!prepareChunk(clusterStart + offPages, chunkPages)) {
                    return false;
                }
                std::memcpy(clusterAddr + offPages * PAGE, stagingBase, chunkPages * PAGE);
            }
            if (targetPerm != (PROT_READ | PROT_WRITE) &&
                mprotect(clusterAddr, clusterBytes, targetPerm)) {
                error_.store("cache-data-page-protection-failed", std::memory_order_release);
                return false;
            }
        }
    }

    if (mappedSharedClean) {
        sharedCleanClusters_.fetch_add(1, std::memory_order_relaxed);
    } else if (mappedViaBacking) {
        rebasedMemfdClusters_.fetch_add(1, std::memory_order_relaxed);
    } else {
        anonFallbackClusters_.fetch_add(1, std::memory_order_relaxed);
    }
    for (uint64_t pIdx = clusterStart; pIdx < clusterEnd; ++pIdx) {
        m.loaded[pIdx] = 2;
    }
    m.SetResidentRange(clusterStart, clusterEnd);
    pages_.fetch_add(clusterCount, std::memory_order_relaxed);
    RecordClusterStats(mappedSharedClean, mappedViaBacking, clusterCount);
    RecordHotAndWs(mappingIdx, clusterIdx, clusterStart);
    return true;
}

bool HmDataPager::Fault(uint64_t address) {
    if (closing_.load(std::memory_order_acquire)) return false;
    RwSharedGuard tableGuard(mappingsTableLock_);
    if (closing_.load(std::memory_order_acquire) || !base_ || !index_ || !mappings_) return false;
    uint32_t mappingIdx = 0;
    auto *m = FindLocked(address, 1, &mappingIdx);
    if (!m) return false;
    const uint64_t index = (address - reinterpret_cast<uintptr_t>(base_) - m->start) / PAGE;
    if (!m->permissions[index].load(std::memory_order_acquire)) return false;

    static thread_local uint64_t lastConcurrentRetryPage = 0;
    const uint64_t pageAddr = reinterpret_cast<uintptr_t>(base_) + m->start + index * PAGE;
    // Lock-free fast path: check 16 KiB resident bitmap BEFORE any per-mapping/cluster lock.
    if (m->IsResidentLockFree(index)) {
        if (lastConcurrentRetryPage != pageAddr) {
            lastConcurrentRetryPage = pageAddr;
            return true;
        }
        return false;
    }

    const uint64_t kClusterPages = std::clamp<uint64_t>(
        clusterPages_.load(std::memory_order_relaxed), 1, kMaxClusterPages);
    bool wholeRoDone = false;
    if (!EnsureMappingInit(*m, mappingIdx, wholeRoDone)) return false;
    if (wholeRoDone) {
        lastConcurrentRetryPage = 0;
        lastFaultSec_.store(MonotonicSec(), std::memory_order_relaxed);
        return true;
    }
    if (m->IsResidentLockFree(index)) {
        if (lastConcurrentRetryPage != pageAddr) {
            lastConcurrentRetryPage = pageAddr;
            return true;
        }
        return false;
    }

    const uint64_t clusterIdx = index / kClusterPages;
    FutexLockGuard clusterGuard(clusterLocks_[(mappingIdx ^ clusterIdx) & (kClusterLockStripes - 1)]);
    if (m->IsResidentLockFree(index)) {
        if (lastConcurrentRetryPage != pageAddr) {
            lastConcurrentRetryPage = pageAddr;
            return true;
        }
        return false;
    }
    lastConcurrentRetryPage = 0;
    lastFaultSec_.store(MonotonicSec(), std::memory_order_relaxed);
    return LoadClusterLocked(*m, mappingIdx, index, kClusterPages);
}

bool HmDataPager::Access(uint64_t address, uint64_t size, uint8_t protection) {
    if (closing_.load(std::memory_order_acquire)) return false;
    RwSharedGuard tableGuard(mappingsTableLock_);
    if (closing_.load(std::memory_order_acquire) || !base_ || !mappings_) return false;
    if (!ContainsLocked(address, size)) return false;
    const uint64_t kClusterPages = std::clamp<uint64_t>(
        clusterPages_.load(std::memory_order_relaxed), 1, kMaxClusterPages);
    while (size) {
        uint32_t mappingIdx = 0;
        auto *m = FindLocked(address, 1, &mappingIdx);
        if (!m) return false;
        const uint64_t index = (address - reinterpret_cast<uintptr_t>(base_) - m->start) / PAGE;
        if (!m->IsResidentLockFree(index)) {
            bool wholeRoDone = false;
            if (!EnsureMappingInit(*m, mappingIdx, wholeRoDone)) return false;
            if (!wholeRoDone && !m->IsResidentLockFree(index)) {
                const uint64_t clusterIdx = index / kClusterPages;
                FutexLockGuard clusterGuard(clusterLocks_[(mappingIdx ^ clusterIdx) & (kClusterLockStripes - 1)]);
                if ((m->permissions[index].load(std::memory_order_acquire) & protection) != protection) {
                    return false;
                }
                if (!m->IsResidentLockFree(index) &&
                    !LoadClusterLocked(*m, mappingIdx, index, kClusterPages)) {
                    return false;
                }
            } else {
                if ((m->permissions[index].load(std::memory_order_acquire) & protection) != protection) {
                    return false;
                }
            }
        } else {
            if ((m->permissions[index].load(std::memory_order_acquire) & protection) != protection) {
                return false;
            }
        }
        const auto step = std::min(size, PAGE - (address - reinterpret_cast<uintptr_t>(base_)) % PAGE);
        address += step; size -= step;
    }
    return true;
}

uint32_t HmDataPager::Protect(uint64_t address, uint64_t size, uint32_t protection) {
    if (closing_.load(std::memory_order_acquire)) return 1;
    RwSharedGuard tableGuard(mappingsTableLock_);
    if (closing_.load(std::memory_order_acquire) || !base_ || !mappings_) return 1;
    if (!ContainsLocked(address, size) || address % PAGE || size % PAGE) return 1;
    for (auto at = address; at < address + size; at += PAGE) {
        auto *m = FindLocked(at, 1);
        if (!m || (protection & ~m->maximum)) return 2;
    }
    const uint64_t kClusterPages = std::clamp<uint64_t>(
        clusterPages_.load(std::memory_order_relaxed), 1, kMaxClusterPages);
    const uint64_t baseAddr = reinterpret_cast<uintptr_t>(base_);
    for (auto at = address; at < address + size; ) {
        uint32_t mappingIdx = 0;
        auto *m = FindLocked(at, 1, &mappingIdx);
        if (!m) return 1;
        if (m->initState.load(std::memory_order_acquire) == 0) {
            FutexLockGuard initGuard(m->initLock);
            m->allowWholeRo.store(false, std::memory_order_release);
        }
        const uint64_t mStartPage = (at - baseAddr - m->start) / PAGE;
        const uint64_t remainingPages = (address + size - at) / PAGE;
        const uint64_t mEndPage = std::min<uint64_t>(m->pageCount, mStartPage + remainingPages);
        for (uint64_t p = mStartPage; p < mEndPage; ) {
            const uint64_t cIdx = p / kClusterPages;
            const uint64_t sliceEnd = std::min<uint64_t>((cIdx + 1) * kClusterPages, mEndPage);
            FutexLockGuard clusterGuard(clusterLocks_[(mappingIdx ^ cIdx) & (kClusterLockStripes - 1)]);
            uint64_t cur = p;
            while (cur < sliceEnd) {
                if (!m->loaded[cur]) {
                    m->permissions[cur].store(static_cast<uint8_t>(protection), std::memory_order_release);
                    ++cur;
                    continue;
                }
                const uint64_t runStart = cur;
                while (cur < sliceEnd && m->loaded[cur]) ++cur;
                uint8_t *runAddr = base_ + m->start + runStart * PAGE;
                const size_t runBytes = static_cast<size_t>((cur - runStart) * PAGE);
                if (mprotect(runAddr, runBytes, protection)) {
                    const int err = errno;
                    static std::atomic<uint32_t> sProtErrLogs {0};
                    if (sProtErrLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
                        const size_t vmas = CountSelfVmas();
                        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosPager",
                            "Protect mprotect failed errno=%{public}d vmas=%{public}zu addr=0x%{public}llx len=0x%{public}llx prot=%{public}u",
                            err, vmas, static_cast<unsigned long long>(reinterpret_cast<uintptr_t>(runAddr)),
                            static_cast<unsigned long long>(runBytes), protection);
                    }
                    return 2;
                }
                for (uint64_t q = runStart; q < cur; ++q) {
                    m->permissions[q].store(static_cast<uint8_t>(protection), std::memory_order_release);
                }
            }
            p = sliceEnd;
        }
        at = baseAddr + m->start + mEndPage * PAGE;
    }
    return 0;
}
