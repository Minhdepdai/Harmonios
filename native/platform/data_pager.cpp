#include "data_pager.h"
#include "hm_log.h"
#include <algorithm>
#include <array>
#include <atomic>
#include <cerrno>
#include <cstdlib>
#include <cstring>
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#if __has_include(<sys/syscall.h>)
#include <sys/syscall.h>
#endif
#include <unistd.h>
#include <time.h>
#include <mutex>
#include <string>

#ifndef FALLOC_FL_KEEP_SIZE
#define FALLOC_FL_KEEP_SIZE 0x01
#endif
#ifndef FALLOC_FL_PUNCH_HOLE
#define FALLOC_FL_PUNCH_HOLE 0x02
#endif

namespace {
constexpr uint64_t PAGE = 0x4000;
constexpr uint64_t kDataPagerDefaultClusterPages = 16;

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
    char buf[4096];
    for (;;) {
        const ssize_t n = read(fd, buf, sizeof(buf));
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
    size_t total = 0, anonNone = 0, anonRo = 0, anonRw = 0, ioscache = 0, overlay = 0, otherFile = 0;
    char buf[4096];
    char line[512];
    size_t lineLen = 0;
    auto finishLine = [&]() {
        if (!lineLen) return;
        line[lineLen] = '\0';
        ++total;
        const bool hasPath = std::strchr(line, '/') != nullptr || std::strchr(line, '[') != nullptr;
        if (std::strstr(line, "libhm_ioscache")) {
            ++ioscache;
        } else if (std::strstr(line, "libhm_sys_")) {
            ++overlay;
        } else if (hasPath) {
            ++otherFile;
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
        "VmaBreakdown(%{public}s): total=%{public}zu anonNone=%{public}zu anonRo=%{public}zu anonRw=%{public}zu ioscache=%{public}zu sysSo=%{public}zu otherFile=%{public}zu",
        tag, total, anonNone, anonRo, anonRw, ioscache, overlay, otherFile);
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
std::mutex gPagersMutex;
std::vector<HmDataPager *> gActivePagers;

uint64_t MonotonicSec() {
    struct timespec ts {};
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return static_cast<uint64_t>(ts.tv_sec);
}

void RecordClusterStats(bool sharedClean, bool memfd, uint64_t clusterPages) {
    if (sharedClean) {
        gSharedCleanClusters.fetch_add(1, std::memory_order_relaxed);
        gSharedCleanPages.fetch_add(clusterPages, std::memory_order_relaxed);
    } else if (memfd) {
        gRebasedMemfdClusters.fetch_add(1, std::memory_order_relaxed);
        gRebasedMemfdPages.fetch_add(clusterPages, std::memory_order_relaxed);
    } else {
        gAnonFallbackClusters.fetch_add(1, std::memory_order_relaxed);
        gAnonFallbackPages.fetch_add(clusterPages, std::memory_order_relaxed);
    }
    const uint64_t sc = gSharedCleanClusters.load(std::memory_order_relaxed);
    const uint64_t rc = gRebasedMemfdClusters.load(std::memory_order_relaxed);
    const uint64_t ac = gAnonFallbackClusters.load(std::memory_order_relaxed);
    const uint64_t total = sc + rc + ac;
    if (total == 256 || total == 1024 || total == 4096 || (total > 0 && (total % 8192) == 0)) {
        const uint64_t sp = gSharedCleanPages.load(std::memory_order_relaxed);
        const uint64_t rp = gRebasedMemfdPages.load(std::memory_order_relaxed);
        const uint64_t ap = gAnonFallbackPages.load(std::memory_order_relaxed);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
            "PagerStats: sharedCleanClusters=%{public}llu(%{public}lluMB) rebasedMemfdClusters=%{public}llu(%{public}lluMB) anonFallbackClusters=%{public}llu(%{public}lluMB)",
            static_cast<unsigned long long>(sc), static_cast<unsigned long long>((sp * PAGE) >> 20),
            static_cast<unsigned long long>(rc), static_cast<unsigned long long>((rp * PAGE) >> 20),
            static_cast<unsigned long long>(ac), static_cast<unsigned long long>((ap * PAGE) >> 20));
    }
}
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
    if (registered_) {
        std::lock_guard<std::mutex> lock(gPagersMutex);
        gActivePagers.erase(std::remove(gActivePagers.begin(), gActivePagers.end(), this), gActivePagers.end());
        registered_ = false;
    }
    if (fd_ >= 0) close(fd_);
    if (memfd_ >= 0) close(memfd_);
}

uint64_t ParseProcKb(const char *path, const char *key) {
    const int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return 0;
    char buf[4096];
    const ssize_t n = read(fd, buf, sizeof(buf) - 1);
    close(fd);
    if (n <= 0) return 0;
    buf[n] = '\0';
    const char *p = std::strstr(buf, key);
    if (!p) return 0;
    p += std::strlen(key);
    while (*p == ' ' || *p == '\t') ++p;
    return std::strtoull(p, nullptr, 10);
}

uint64_t HmDataPager::CurrentVmRssMb() {
    return ParseProcKb("/proc/self/status", "VmRSS:") / 1024;
}

uint64_t HmDataPager::CurrentMemAvailMb() {
    return ParseProcKb("/proc/meminfo", "MemAvailable:") / 1024;
}

void HmDataPager::LogGlobalMemStats(int round, size_t liveProcs) {
    ReclaimGlobalIfNeeded(36000, 1800);
    const uint64_t vmRssMb = ParseProcKb("/proc/self/status", "VmRSS:") / 1024;
    const uint64_t rssAnonMb = ParseProcKb("/proc/self/status", "RssAnon:") / 1024;
    const uint64_t rssFileMb = ParseProcKb("/proc/self/status", "RssFile:") / 1024;
    const uint64_t rssShmemMb = ParseProcKb("/proc/self/status", "RssShmem:") / 1024;
    const uint64_t memAvailMb = ParseProcKb("/proc/meminfo", "MemAvailable:") / 1024;
    const size_t vmas = CountSelfVmas();
    const uint64_t cleanMb = (gSharedCleanPages.load(std::memory_order_relaxed) * PAGE) / (1024 * 1024);
    const uint64_t memfdMb = (gRebasedMemfdPages.load(std::memory_order_relaxed) * PAGE) / (1024 * 1024);
    const uint64_t anonMb = (gAnonFallbackPages.load(std::memory_order_relaxed) * PAGE) / (1024 * 1024);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
        "SimMemStats#%{public}d procs=%{public}zu VmRSS=%{public}lluMB (anon=%{public}llu file=%{public}llu shmem=%{public}llu) MemAvail=%{public}lluMB vmas=%{public}zu pager(clean=%{public}lluMB memfd=%{public}lluMB anon=%{public}lluMB)",
        round, liveProcs,
        static_cast<unsigned long long>(vmRssMb),
        static_cast<unsigned long long>(rssAnonMb),
        static_cast<unsigned long long>(rssFileMb),
        static_cast<unsigned long long>(rssShmemMb),
        static_cast<unsigned long long>(memAvailMb),
        vmas,
        static_cast<unsigned long long>(cleanMb),
        static_cast<unsigned long long>(memfdMb),
        static_cast<unsigned long long>(anonMb));
}

void HmDataPager::SetClusterPages(uint64_t pages) {
    clusterPages_ = std::clamp<uint64_t>(pages ? pages : kDataPagerDefaultClusterPages, 1, kMaxClusterPages);
    if (stagingBuf_) {
        const uint64_t bufPages = (index_ && index_->mapped)
            ? std::min<uint64_t>(clusterPages_, kRebasedSubClusterPages)
            : clusterPages_;
        stagingBuf_ = std::make_unique<uint8_t[]>(bufPages * PAGE);
    }
}

void HmDataPager::SetForeground(bool foreground) {
    isForeground_.store(foreground, std::memory_order_relaxed);
}

size_t HmDataPager::ReclaimColdReadOnly() {
    while (lock_.test_and_set(std::memory_order_acquire)) {
#if defined(__aarch64__)
        asm volatile("yield" ::: "memory");
#endif
    }
    struct Unlock {
        std::atomic_flag &flag;
        ~Unlock() { flag.clear(std::memory_order_release); }
    } unlock {lock_};
    if (!base_ || mappings_.empty()) return 0;

    size_t reclaimedPages = 0;
    for (auto &m : mappings_) {
        bool allReadOnly = true;
        bool anyLoaded = false;
        for (size_t i = 0; i < m.loaded.size(); ++i) {
            if ((m.permissions[i] & PROT_WRITE) != 0 || m.loaded[i] == 3) {
                allReadOnly = false;
                break;
            }
            if (m.loaded[i] == 2) anyLoaded = true;
        }
        if (!allReadOnly || !anyLoaded) continue;

        auto *addr = base_ + m.start;
        if (m.slidePage == 0) {
            // Zero-rebase read-only mapping: keep its single VMA intact and
            // drop duplicate RssFile accounting back to the page cache.
            // 100% safe for concurrent kernel syscalls (never causes EFAULT).
            (void)madvise(addr, static_cast<size_t>(m.size), MADV_DONTNEED);
            ++reclaimedPages;
            continue;
        }
        // Only collapse rebased mappings to PROT_NONE under severe VMA pressure
        // (checked by caller) so active kernel syscalls never observe EFAULT.
        if (!reclaimRebased_) continue;
        if (mmap(addr, static_cast<size_t>(m.size), PROT_NONE,
                 MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED | MAP_NORESERVE, -1, 0) != MAP_FAILED) {
#ifdef __NR_fallocate
            if (memfd_ >= 0 && memfdSparse_) {
                (void)syscall(__NR_fallocate, memfd_,
                    FALLOC_FL_PUNCH_HOLE | FALLOC_FL_KEEP_SIZE,
                    static_cast<off_t>(m.start), static_cast<off_t>(m.size));
            }
#endif
            for (size_t i = 0; i < m.loaded.size(); ++i) {
                if (m.loaded[i] == 2) {
                    m.loaded[i] = 0;
                    ++reclaimedPages;
                }
            }
        }
    }
    return reclaimedPages;
}

void HmDataPager::ReclaimGlobalIfNeeded(size_t targetVmaLimit, uint64_t targetVmRssMb) {
    static std::atomic<uint64_t> sLastReclaimSec {0};
    const uint64_t nowSec = MonotonicSec();
    const uint64_t prevSec = sLastReclaimSec.load(std::memory_order_relaxed);
    if (prevSec > 0 && nowSec >= prevSec && (nowSec - prevSec) < 4) return;
    const size_t startVmas = CountSelfVmas();
    const uint64_t startRss = CurrentVmRssMb();
    if (startVmas < targetVmaLimit && startRss < targetVmRssMb) return;
    if (!sLastReclaimSec.compare_exchange_strong(
            const_cast<uint64_t &>(prevSec), nowSec, std::memory_order_acq_rel)) {
        return;
    }

    // Never re-arm PROT_NONE on live processes (kernel syscalls reading
    // __DATA_CONST pointers return -EFAULT instead of delivering SIGSEGV).
    // Only use 100% kernel-safe madvise(MADV_DONTNEED) on slidePage==0 RO maps.
    const bool allowRebasedEvict = false;
    size_t reclaimedProcs = 0;
    size_t reclaimedPages = 0;
    {
        std::lock_guard<std::mutex> lock(gPagersMutex);
        for (HmDataPager *pager : gActivePagers) {
            if (!pager || pager->isForeground_.load(std::memory_order_relaxed)) continue;
            const uint64_t lastSec = pager->lastFaultSec_.load(std::memory_order_relaxed);
            const uint64_t idleSec = (lastSec > 0 && nowSec >= lastSec) ? (nowSec - lastSec) : 0;
            if (idleSec < (allowRebasedEvict ? 15 : 3)) continue;
            pager->reclaimRebased_ = allowRebasedEvict;
            const size_t pages = pager->ReclaimColdReadOnly();
            pager->reclaimRebased_ = false;
            if (pages > 0) {
                ++reclaimedProcs;
                reclaimedPages += pages;
            }
        }
    }
    if (reclaimedProcs > 0) {
        const size_t endVmas = CountSelfVmas();
        const uint64_t endRss = CurrentVmRssMb();
        const uint64_t availMb = CurrentMemAvailMb();
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
            "PagerReclaim: procs=%{public}zu pages=%{public}zu(%{public}zuMB) vmas=%{public}zu->%{public}zu VmRSS=%{public}llu->%{public}lluMB MemAvail=%{public}lluMB",
            reclaimedProcs, reclaimedPages, (reclaimedPages * PAGE) >> 20,
            startVmas, endVmas,
            static_cast<unsigned long long>(startRss),
            static_cast<unsigned long long>(endRss),
            static_cast<unsigned long long>(availMb));
    }
}

void HmDataPager::Reset() {
    if (registered_) {
        std::lock_guard<std::mutex> lock(gPagersMutex);
        gActivePagers.erase(std::remove(gActivePagers.begin(), gActivePagers.end(), this), gActivePagers.end());
        registered_ = false;
    }
    for (const auto &mapping : mappings_) {
        const size_t total = mapping.loaded.size();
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
    mappings_.clear();
    stagingBuf_.reset();
    if (fd_ >= 0) close(fd_);
    if (memfd_ >= 0) close(memfd_);
    fd_ = -1; memfd_ = -1; memfdSparse_ = false; memfdSize_ = 0;
    base_ = nullptr; span_ = 0; preferred_ = 0; pages_ = 0; error_ = "";
    sharedCleanClusters_ = 0; rebasedMemfdClusters_ = 0; anonFallbackClusters_ = 0;
    signer_ = nullptr;
    index_.reset();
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
            // Keep metadata (`starts[]` and `crc[]`) hot in RAM so page faults
            // never incur secondary major faults or `pread` syscalls.
            (void)madvise(mapped, static_cast<size_t>(metadataSize), MADV_WILLNEED);
        }
    }
    // Retain the verified read-only fd on `HmDataIndex` so all VPM processes can
    // map clean (unrebased) clusters directly via `MAP_PRIVATE | MAP_FIXED`,
    // sharing kernel file page-cache pages with zero private RSS.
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
    if (!index->mapped && index->packFd < 0) {
        fd_ = OpenFile(index->path.c_str());
        if (fd_ < 0) {
            error_ = errno == ENOENT ? "cache-data-not-staged" : "cache-data-open-failed";
            return false;
        }
        struct stat info {};
        if (fstat(fd_, &info) || !S_ISREG(info.st_mode) ||
                uint64_t(info.st_dev) != index->device || info.st_ino != index->inode ||
                uint64_t(info.st_size) != index->fileBytes || ModifiedNs(info) != index->modifiedNs) {
            error_ = "cache-data-file-changed";
            return false;
        }
    }
    std::vector<Mapping> mappings;
    for (const auto &source : index->mappings) {
        if (source.start >= span || source.size > span - source.start) {
            error_ = "cache-data-mapping-invalid"; return false;
        }
        Mapping mapping {source.start, source.size, source.dataOffset, source.maximum,
            source.slidePage, source.valueAdd, source.startsOffset, source.startsCount,
            source.crcOffset, {}, {}};
        mapping.permissions.assign(mapping.size / PAGE, source.initialProtection);
        mapping.loaded.assign(mapping.size / PAGE, 0);
        mappings.push_back(std::move(mapping));
    }
    base_ = base; span_ = span; preferred_ = index->preferred; signer_ = signer;
    index_ = std::move(index);
    mappings_ = std::move(mappings);
    // Pre-allocate staging buffer outside signal context so `Fault()` never
    // touches the host heap or overflows `sigaltstack`.
    const uint64_t activeCluster = std::clamp<uint64_t>(clusterPages_, 1, kMaxClusterPages);
    const uint64_t bufPages = (index_ && index_->mapped)
        ? std::min<uint64_t>(activeCluster, kRebasedSubClusterPages)
        : activeCluster;
    stagingBuf_ = std::make_unique<uint8_t[]>(bufPages * PAGE);
#ifdef __NR_memfd_create
    memfd_ = static_cast<int>(syscall(__NR_memfd_create, "hm_cache_data", 1U /* MFD_CLOEXEC */));
    if (memfd_ >= 0) {
        if (ftruncate(memfd_, static_cast<off_t>(span_)) == 0) {
            memfdSparse_ = true;
            memfdSize_ = span_;
        } else {
            memfdSparse_ = false;
            memfdSize_ = 0;
        }
        static std::atomic<uint32_t> sMemfdLogs {0};
        if (sMemfdLogs.fetch_add(1, std::memory_order_relaxed) < 2) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPager",
                "HmDataPager atomic memfd=%{public}d sparse=%{public}d span=0x%{public}llx",
                memfd_, int(memfdSparse_), static_cast<unsigned long long>(span_));
        }
    }
#endif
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
    error_ = error[0] ? error : attachError[0] ? attachError : "cache-data-open-failed";
    return false;
}

HmDataPager::Mapping *HmDataPager::Find(uint64_t address, uint64_t size) {
    if (!base_ || address < reinterpret_cast<uintptr_t>(base_)) return nullptr;
    const auto offset = address - reinterpret_cast<uintptr_t>(base_);
    auto found = std::upper_bound(mappings_.begin(), mappings_.end(), offset,
        [](uint64_t value, const Mapping &mapping) { return value < mapping.start; });
    if (found == mappings_.begin()) return nullptr;
    auto &m = *--found;
    if (size <= m.size && offset - m.start <= m.size - size) return &m;
    return nullptr;
}

bool HmDataPager::Contains(uint64_t address, uint64_t size) const {
    auto *self = const_cast<HmDataPager *>(this);
    if (!size) return self->Find(address, 0) != nullptr;
    while (size) {
        auto *m = self->Find(address, 1);
        if (!m) return false;
        const auto offset = address - reinterpret_cast<uintptr_t>(base_);
        if (m->loaded[(offset - m->start) / PAGE] == 3) return false; // Signed ELF code retains its own VM policy.
        const auto step = std::min(size, PAGE - offset % PAGE);
        address += step; size -= step;
    }
    return true;
}

void HmDataPager::MarkLoaded(uint64_t offset, uint64_t size, uint8_t protection) {
    if (offset % PAGE || size % PAGE || offset > span_ || size > span_ - offset) return;
    auto begin = std::lower_bound(mappings_.begin(), mappings_.end(), offset,
        [](const Mapping &mapping, uint64_t value) { return mapping.start + mapping.size <= value; });
    for (auto it = begin; it != mappings_.end() && it->start < offset + size; ++it) {
        auto &m = *it;
        const auto start = std::max(offset, m.start), end = std::min(offset + size, m.start + m.size);
        if (end <= start) continue;
        for (auto i = (start - m.start) / PAGE; i < (end - m.start) / PAGE; ++i) {
            m.loaded[i] = protection & 4 ? 3 : 1; m.permissions[i] = protection;
        }
    }
}

bool HmDataPager::ReserveUnloaded(bool legacy) {
    if (!base_) return false;
    size_t runs = 0;
    // Map zero-rebase read-only mappings (e.g. __LINKEDIT, const metadata tables)
    // in a single contiguous MAP_PRIVATE VMA directly from `packFd`. This avoids
    // hundreds of fragmented clean VMAs and SIGSEGV faults per VPM process while
    // demand-paging only touched 4 KiB pages from the shared kernel page cache.
    const int packFd = (index_ && index_->packFd >= 0) ? index_->packFd : fd_;
    if (packFd >= 0 && !VerifyDataPageCrcEnabled()) {
        for (auto &m : mappings_) {
            if (m.slidePage != 0 || m.loaded.empty()) continue;
            bool eligible = true;
            for (size_t i = 0; i < m.loaded.size(); ++i) {
                if (m.loaded[i] != 0 || m.permissions[i] != PROT_READ) {
                    eligible = false;
                    break;
                }
            }
            if (!eligible) continue;
            void *mappedAddr = mmap(base_ + m.start, static_cast<size_t>(m.size),
                PROT_READ, MAP_PRIVATE | MAP_FIXED, packFd, static_cast<off_t>(m.dataOffset));
            if (mappedAddr != MAP_FAILED) {
                std::fill(m.loaded.begin(), m.loaded.end(), 2);
                ++sharedCleanClusters_;
            }
        }
    }
    // Private guest views (`!legacy`) already start from a single contiguous
    // `PROT_NONE | MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE` reservation in
    // `hm_map_signed_guest_view` with only executable PT_LOADs overlaid. Calling
    // `mmap(MAP_FIXED, PROT_NONE)` per unloaded run would shatter ~260 gaps into
    // 1,200+ fragmented VMAs per VPM process and exhaust `vm.max_map_count`.
    if (legacy) {
        for (const auto &m : mappings_) {
            const size_t totalPages = m.loaded.size();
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
                            err, vmas, static_cast<void *>(runAddr), runBytes, runs, mappings_.size());
                        LogSelfVmaBreakdown("reserve-fail");
                    }
                    error_ = "cache-data-reserve-failed";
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
                okIdx, int(legacy), mappings_.size(), runs);
            LogSelfVmaBreakdown(okIdx == 0 ? "reserve-first" : "reserve-16th");
        }
    }
    return true;
}

bool HmDataPager::Load(Mapping &m, uint64_t index) {
    if (m.loaded[index]) return true;
    const uint64_t kClusterPages = std::clamp<uint64_t>(clusterPages_, 1, kMaxClusterPages);
    const uint64_t totalPages = m.loaded.size();
    const uint8_t targetPerm = m.permissions[index];

    // Group into an aligned cluster of contiguous unloaded pages sharing
    // `targetPerm` to cut `SIGSEGV` + `mprotect` + `mmap_lock` contention.
    const uint64_t alignedStart = index & ~(kClusterPages - 1);
    const uint64_t alignedEnd = std::min<uint64_t>(alignedStart + kClusterPages, totalPages);
    uint64_t clusterStart = index;
    while (clusterStart > alignedStart &&
           m.loaded[clusterStart - 1] == 0 &&
           m.permissions[clusterStart - 1] == targetPerm) {
        --clusterStart;
    }
    uint64_t clusterEnd = index + 1;
    while (clusterEnd < alignedEnd &&
           m.loaded[clusterEnd] == 0 &&
           m.permissions[clusterEnd] == targetPerm) {
        ++clusterEnd;
    }
    uint64_t clusterCount = clusterEnd - clusterStart;
    uint64_t clusterBytes = clusterCount * PAGE;
    auto *clusterAddr = base_ + m.start + clusterStart * PAGE;
    uint8_t *stagingBase = stagingBuf_.get();
    if (!stagingBase) {
        error_ = "cache-data-staging-missing";
        return false;
    }

    const uint8_t *mapped = index_ ? index_->mapped : nullptr;
    const int packFd = (index_ && index_->packFd >= 0) ? index_->packFd : fd_;
    const bool verifyCrc = VerifyDataPageCrcEnabled();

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
                    error_ = "cache-data-chain-read-failed";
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

    // Check whether any sub-page in this cluster has an active slide/rebase chain.
    // Clean clusters (zero rebased pointers) are byte-for-byte identical to
    // `cache-data.pack` and can be mapped directly via `MAP_PRIVATE | MAP_FIXED`
    // on `packFd`, sharing clean page-cache frames across all VPM processes with
    // zero private RSS and automatic hardware COW if later written/mprotected RW.
    // When a 16-page window contains rebased pointers, narrow to a 2-page (32 KiB)
    // sub-window around the faulting page to cut memfd write amplification by ~8x
    // and promote clean 2-page sub-windows back to Level-0 shared-clean.
    bool anyRebased = false;
    if (!rangeHasRebase(clusterStart, clusterEnd, anyRebased)) {
        return false;
    }
    if (anyRebased && clusterCount > kRebasedSubClusterPages) {
        const uint64_t subAlignedStart = index & ~(kRebasedSubClusterPages - 1);
        const uint64_t subAlignedEnd = std::min<uint64_t>(
            subAlignedStart + kRebasedSubClusterPages, clusterEnd);
        clusterStart = std::max<uint64_t>(clusterStart, subAlignedStart);
        clusterEnd = std::min<uint64_t>(clusterEnd, subAlignedEnd);
        clusterCount = clusterEnd - clusterStart;
        clusterBytes = clusterCount * PAGE;
        clusterAddr = base_ + m.start + clusterStart * PAGE;
        if (!rangeHasRebase(clusterStart, clusterEnd, anyRebased)) {
            return false;
        }
    }

    uint8_t crcBuf[4 * kMaxClusterPages];
    if (verifyCrc) {
        if (mapped) {
            std::memcpy(crcBuf, mapped + m.crcOffset + clusterStart * 4, clusterCount * 4);
        } else if (!Read(packFd, m.crcOffset + clusterStart * 4, crcBuf, clusterCount * 4)) {
            error_ = "cache-data-crc-read-failed";
            return false;
        }
    }

    // Level 0: Direct file-backed `MAP_PRIVATE | MAP_FIXED` mapping for clean
    // clusters (zero rebased pointers). Atomically replaces `PROT_NONE`, avoids
    // `memcpy` + `pwrite`, and shares physical RAM across all VPM processes.
    bool mappedSharedClean = false;
    bool stagingFilled = false;
    if (!anyRebased && packFd >= 0) {
        if (verifyCrc) {
            if (mapped) {
                for (uint64_t k = 0; k < clusterCount; ++k) {
                    const uint64_t pIdx = clusterStart + k;
                    if (Crc(mapped + m.dataOffset + pIdx * PAGE, PAGE) != W(crcBuf + k * 4)) {
                        error_ = "cache-data-page-crc-mismatch";
                        return false;
                    }
                }
            } else {
                if (!Read(packFd, m.dataOffset + clusterStart * PAGE, stagingBase, clusterBytes)) {
                    error_ = "cache-data-page-read-failed";
                    return false;
                }
                stagingFilled = true;
                for (uint64_t k = 0; k < clusterCount; ++k) {
                    if (Crc(stagingBase + k * PAGE, PAGE) != W(crcBuf + k * 4)) {
                        error_ = "cache-data-page-crc-mismatch";
                        return false;
                    }
                }
            }
        }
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
                    "Level-0 shared-clean mmap failed errno=%{public}d vmas=%{public}zu; falling back to memfd/anon",
                    err, vmas);
            }
        }
    }

    bool mappedViaMemfd = false;
    if (!mappedSharedClean) {
        if (!stagingFilled) {
            if (mapped) {
                std::memcpy(stagingBase, mapped + m.dataOffset + clusterStart * PAGE, clusterBytes);
            } else if (!Read(packFd, m.dataOffset + clusterStart * PAGE, stagingBase, clusterBytes)) {
                error_ = "cache-data-page-read-failed";
                return false;
            }
        }

        for (uint64_t k = 0; k < clusterCount; ++k) {
            const uint64_t pIdx = clusterStart + k;
            auto *staging = stagingBase + k * PAGE;
            auto *page = base_ + m.start + pIdx * PAGE;
            if (verifyCrc && Crc(staging, PAGE) != W(crcBuf + k * 4)) {
                error_ = "cache-data-page-crc-mismatch";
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
                        error_ = "cache-data-chain-read-failed";
                        return false;
                    }
                    if (start == 0xffff) continue;
                    uint64_t at = start;
                    while (true) {
                        if (at % 8 || at + 8 > m.slidePage) {
                            error_ = "cache-data-chain-outside-page";
                            return false;
                        }
                        auto *slot = staging + sub + at;
                        const auto slotFinalAddr = reinterpret_cast<uintptr_t>(page) + sub + at;
                        const auto raw = Q(slot);
                        const auto target = raw & ((1ULL << 34) - 1);
                        const bool auth = raw >> 63;
                        if ((!auth && ((raw >> 42) & 0x3ff)) || m.valueAdd > UINT64_MAX - target ||
                            m.valueAdd + target < preferred_) {
                            error_ = "cache-data-rebase-invalid";
                            return false;
                        }
                        uint64_t value = reinterpret_cast<uintptr_t>(base_) + m.valueAdd + target - preferred_;
                        if (auth) {
                            if (!signer_) {
                                error_ = "cache-data-pac-signer-missing";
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

        // Level 1: Publish all fully-rebased pages atomically via memfd + mmap(MAP_FIXED)
        // when available so sibling threads never observe kernel zero-pages between
        // mprotect and memcpy. If the host tmpfs/shmem quota fills up (ENOSPC/ENOMEM)
        // across many concurrent VPM processes, transparently demote this process to
        // Level 2 anonymous mprotect+memcpy (backed by normal swappable RAM with VMA
        // coalescing) instead of faulting.
        if (memfd_ >= 0) {
            uint64_t fileOff = 0;
            bool prepOk = true;
            if (memfdSparse_) {
                fileOff = m.start + clusterStart * PAGE;
            } else {
                fileOff = memfdSize_;
                if (ftruncate(memfd_, static_cast<off_t>(memfdSize_ + clusterBytes)) != 0) {
                    const int err = errno;
                    static std::atomic<uint32_t> sTruncErrLogs {0};
                    if (sTruncErrLogs.fetch_add(1, std::memory_order_relaxed) < 4) {
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosPager",
                            "Level-1 memfd ftruncate failed errno=%{public}d; demoting to Level-2 anon mprotect",
                            err);
                    }
                    prepOk = false;
                } else {
                    memfdSize_ += clusterBytes;
                }
            }
            if (prepOk && !PwriteAll(memfd_, stagingBase, static_cast<size_t>(clusterBytes), static_cast<off_t>(fileOff))) {
                const int err = errno;
                static std::atomic<uint32_t> sPwriteErrLogs {0};
                if (sPwriteErrLogs.fetch_add(1, std::memory_order_relaxed) < 4) {
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosPager",
                        "Level-1 memfd pwrite failed errno=%{public}d len=%{public}llu; demoting to Level-2 anon mprotect",
                        err, static_cast<unsigned long long>(clusterBytes));
                }
                prepOk = false;
            }
            if (prepOk) {
                void *mappedAddr = mmap(clusterAddr, static_cast<size_t>(clusterBytes),
                    targetPerm, MAP_SHARED | MAP_FIXED, memfd_, static_cast<off_t>(fileOff));
                if (mappedAddr != MAP_FAILED) {
                    mappedViaMemfd = true;
                } else {
                    const int err = errno;
                    static std::atomic<uint32_t> sMapErrLogs {0};
                    if (sMapErrLogs.fetch_add(1, std::memory_order_relaxed) < 4) {
                        const size_t vmas = CountSelfVmas();
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosPager",
                            "Level-1 memfd mmap failed errno=%{public}d vmas=%{public}zu; demoting to Level-2 anon mprotect",
                            err, vmas);
                    }
                }
            }
            if (!mappedViaMemfd) {
                // Stop using tmpfs memfd for future faults in this process so we
                // don't keep hitting ENOSPC/ENOMEM; existing mapped pages remain valid.
                close(memfd_);
                memfd_ = -1;
                memfdSparse_ = false;
                memfdSize_ = 0;
            }
        }
        if (!mappedViaMemfd) {
            if (mprotect(clusterAddr, clusterBytes, PROT_READ | PROT_WRITE)) {
                const int err = errno;
                static std::atomic<uint32_t> sMapErrLogs {0};
                if (sMapErrLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
                    const size_t vmas = CountSelfVmas();
                    OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosPager",
                        "Load mprotect(RW) failed errno=%{public}d vmas=%{public}zu addr=%{public}p len=%{public}llu",
                        err, vmas, static_cast<void *>(clusterAddr), static_cast<unsigned long long>(clusterBytes));
                }
                error_ = "cache-data-page-map-failed";
                return false;
            }
            std::memcpy(clusterAddr, stagingBase, clusterBytes);
            if (targetPerm != (PROT_READ | PROT_WRITE) &&
                mprotect(clusterAddr, clusterBytes, targetPerm)) {
                error_ = "cache-data-page-protection-failed";
                return false;
            }
        }
    }
    if (mappedSharedClean) {
        ++sharedCleanClusters_;
    } else if (mappedViaMemfd) {
        ++rebasedMemfdClusters_;
    } else {
        ++anonFallbackClusters_;
    }
    RecordClusterStats(mappedSharedClean, mappedViaMemfd, clusterCount);
    for (uint64_t pIdx = clusterStart; pIdx < clusterEnd; ++pIdx) {
        m.loaded[pIdx] = 2;
    }
    pages_ += clusterCount;
    return true;
}

bool HmDataPager::Fault(uint64_t address) {
    struct SpinGuard {
        std::atomic_flag &flag;
        explicit SpinGuard(std::atomic_flag &f) : flag(f) {
            while (flag.test_and_set(std::memory_order_acquire)) {
#if defined(__aarch64__)
                asm volatile("yield" ::: "memory");
#endif
            }
        }
        ~SpinGuard() { flag.clear(std::memory_order_release); }
    } guard(lock_);
    auto *m = Find(address, 1);
    if (!m) return false;
    const auto index = (address - reinterpret_cast<uintptr_t>(base_) - m->start) / PAGE;
    if (!m->permissions[index]) return false;
    static thread_local uint64_t lastConcurrentRetryPage = 0;
    const uint64_t pageAddr = reinterpret_cast<uintptr_t>(base_) + m->start + index * PAGE;
    if (m->loaded[index]) {
        // Another guest thread may have faulted on and loaded this exact page
        // concurrently right before we acquired lock_. Allow one retry on the
        // newly-loaded page; a second consecutive fault on the same loaded page
        // is a genuine protection violation (e.g. write to RO page).
        if (lastConcurrentRetryPage != pageAddr) {
            lastConcurrentRetryPage = pageAddr;
            return true;
        }
        return false;
    }
    lastConcurrentRetryPage = 0;
    lastFaultSec_.store(MonotonicSec(), std::memory_order_relaxed);
    return Load(*m, index);
}

bool HmDataPager::Access(uint64_t address, uint64_t size, uint8_t protection) {
    while (lock_.test_and_set(std::memory_order_acquire)) {
#if defined(__aarch64__)
        asm volatile("yield" ::: "memory");
#endif
    }
    struct Unlock {
        std::atomic_flag &flag;
        ~Unlock() { flag.clear(std::memory_order_release); }
    } unlock {lock_};
    if (!Contains(address, size)) return false;
    while (size) {
        auto *m = Find(address, 1);
        const auto index = (address - reinterpret_cast<uintptr_t>(base_) - m->start) / PAGE;
        if ((m->permissions[index] & protection) != protection || !Load(*m, index)) return false;
        const auto step = std::min(size, PAGE - (address - reinterpret_cast<uintptr_t>(base_)) % PAGE);
        address += step; size -= step;
    }
    return true;
}

uint32_t HmDataPager::Protect(uint64_t address, uint64_t size, uint32_t protection) {
    while (lock_.test_and_set(std::memory_order_acquire)) {
#if defined(__aarch64__)
        asm volatile("yield" ::: "memory");
#endif
    }
    struct Unlock {
        std::atomic_flag &flag;
        ~Unlock() { flag.clear(std::memory_order_release); }
    } unlock {lock_};
    if (!Contains(address, size) || address % PAGE || size % PAGE) return 1;
    for (auto at = address; at < address + size; at += PAGE) if (protection & ~Find(at, 1)->maximum) return 2;
    for (auto at = address; at < address + size; ) {
        auto *m = Find(at, 1);
        const auto index = (at - reinterpret_cast<uintptr_t>(base_) - m->start) / PAGE;
        if (!m->loaded[index]) {
            m->permissions[index] = protection;
            at += PAGE;
            continue;
        }
        // Batch contiguous loaded pages into one `mprotect()` call to avoid VMA splitting.
        uint64_t runEnd = at + PAGE;
        while (runEnd < address + size) {
            auto *nm = Find(runEnd, 1);
            const auto nidx = (runEnd - reinterpret_cast<uintptr_t>(base_) - nm->start) / PAGE;
            if (!nm->loaded[nidx]) break;
            runEnd += PAGE;
        }
        if (mprotect(reinterpret_cast<void *>(at), static_cast<size_t>(runEnd - at), protection)) {
            const int err = errno;
            static std::atomic<uint32_t> sProtErrLogs {0};
            if (sProtErrLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
                const size_t vmas = CountSelfVmas();
                OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosPager",
                    "Protect mprotect failed errno=%{public}d vmas=%{public}zu addr=0x%{public}llx len=0x%{public}llx prot=%{public}u",
                    err, vmas, static_cast<unsigned long long>(at),
                    static_cast<unsigned long long>(runEnd - at), protection);
            }
            return 2;
        }
        for (auto p = at; p < runEnd; p += PAGE) {
            auto *pm = Find(p, 1);
            const auto pidx = (p - reinterpret_cast<uintptr_t>(base_) - pm->start) / PAGE;
            pm->permissions[pidx] = protection;
        }
        at = runEnd;
    }
    return 0;
}
