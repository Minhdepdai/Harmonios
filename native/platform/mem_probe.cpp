#include "mem_probe.h"
#include "hm_log.h"

#include <cerrno>
#include <chrono>
#include <cinttypes>
#include <cstdarg>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fcntl.h>
#include <string>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/stat.h>
#if __has_include(<sys/syscall.h>)
#include <sys/syscall.h>
#endif
#include <thread>
#include <unistd.h>
#include <vector>

#ifndef MADV_DONTNEED
#define MADV_DONTNEED 4
#endif
#ifndef MADV_COLD
#define MADV_COLD 20
#endif
#ifndef MADV_PAGEOUT
#define MADV_PAGEOUT 21
#endif
#ifndef MFD_CLOEXEC
#define MFD_CLOEXEC 0x0001U
#endif

namespace hm {
namespace {

constexpr size_t kHostPage = 4096;

struct ProcMemSnapshot {
    int64_t vmRssKb = -1;
    int64_t rssAnonKb = -1;
    int64_t rssFileKb = -1;
    int64_t rssShmemKb = -1;
    int64_t vmSwapKb = -1;
    int64_t threads = -1;

    int64_t pssKb = -1;
    int64_t swapRollupKb = -1;
    int64_t swapPssKb = -1;
    bool smapsRollupOk = false;

    int64_t memAvailKb = -1;
    int64_t swapFreeKb = -1;
    int64_t swapCachedKb = -1;

    size_t vmaCount = 0;
    int64_t minflt = 0;
    int64_t majflt = 0;
};

int64_t ParseKeyKb(const char *buf, const char *key) {
    const char *p = std::strstr(buf, key);
    if (!p) return -1;
    p += std::strlen(key);
    while (*p == ' ' || *p == '\t') ++p;
    char *end = nullptr;
    const unsigned long long val = std::strtoull(p, &end, 10);
    if (end == p) return -1;
    return static_cast<int64_t>(val);
}

bool ReadFileSmall(const char *path, std::string &out) {
    out.clear();
    const int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return false;
    char buf[4096];
    for (;;) {
        const ssize_t n = read(fd, buf, sizeof(buf));
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) break;
        out.append(buf, static_cast<size_t>(n));
        if (out.size() > 256 * 1024) break;
    }
    close(fd);
    return !out.empty();
}

size_t CountVmas() {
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

ProcMemSnapshot CaptureSnapshot() {
    ProcMemSnapshot s {};
    std::string text;
    if (ReadFileSmall("/proc/self/status", text)) {
        s.vmRssKb = ParseKeyKb(text.c_str(), "VmRSS:");
        s.rssAnonKb = ParseKeyKb(text.c_str(), "RssAnon:");
        s.rssFileKb = ParseKeyKb(text.c_str(), "RssFile:");
        s.rssShmemKb = ParseKeyKb(text.c_str(), "RssShmem:");
        s.vmSwapKb = ParseKeyKb(text.c_str(), "VmSwap:");
        s.threads = ParseKeyKb(text.c_str(), "Threads:");
    }
    if (ReadFileSmall("/proc/self/smaps_rollup", text)) {
        s.smapsRollupOk = true;
        s.pssKb = ParseKeyKb(text.c_str(), "Pss:");
        s.swapRollupKb = ParseKeyKb(text.c_str(), "Swap:");
        s.swapPssKb = ParseKeyKb(text.c_str(), "SwapPss:");
    }
    if (ReadFileSmall("/proc/meminfo", text)) {
        s.memAvailKb = ParseKeyKb(text.c_str(), "MemAvailable:");
        s.swapFreeKb = ParseKeyKb(text.c_str(), "SwapFree:");
        s.swapCachedKb = ParseKeyKb(text.c_str(), "SwapCached:");
    }
    s.vmaCount = CountVmas();
    struct rusage ru {};
    if (getrusage(RUSAGE_SELF, &ru) == 0) {
        s.minflt = ru.ru_minflt;
        s.majflt = ru.ru_majflt;
    }
    return s;
}

// Deterministic per-page generator mixing incompressible PRNG data with
// realistic PAC-signed pointer patterns (64-bit slots).
uint64_t ExpectedWord(uint64_t seed, size_t pageIdx, size_t wordIdx) {
    // Alternate between high-entropy incompressible data and PAC-relocated
    // pointer-like values to simulate rebased dyld_shared_cache pages without
    // trivial zero/RLE compression.
    uint64_t x = seed ^ (static_cast<uint64_t>(pageIdx) * 0x9e3779b97f4a7c15ULL) ^
                 (static_cast<uint64_t>(wordIdx) * 0xbf58476d1ce4e5b9ULL);
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    x *= 0x2545f4914f6cdd1dULL;
    if ((wordIdx & 1U) == 0) {
        return x;
    }
    // Simulated PAC-signed pointer: 16-bit PAC signature in top bits + 48-bit VA
    const uint64_t pac = (x & 0xffffULL) << 48;
    const uint64_t va = 0x0000002000000000ULL + ((x >> 16) & 0x0fffffff8ULL);
    return pac | va;
}

void FillPage(uint8_t *page, uint64_t seed, size_t pageIdx) {
    auto *words = reinterpret_cast<uint64_t *>(page);
    constexpr size_t kWords = kHostPage / sizeof(uint64_t);
    for (size_t w = 0; w < kWords; ++w) {
        words[w] = ExpectedWord(seed, pageIdx, w);
    }
}

bool VerifyPage(const uint8_t *page, uint64_t seed, size_t pageIdx, size_t &mismatchWord) {
    const auto *words = reinterpret_cast<const uint64_t *>(page);
    constexpr size_t kWords = kHostPage / sizeof(uint64_t);
    for (size_t w = 0; w < kWords; ++w) {
        if (words[w] != ExpectedWord(seed, pageIdx, w)) {
            mismatchWord = w;
            return false;
        }
    }
    return true;
}

uint64_t HashRegion(const uint8_t *base, size_t bytes) {
    // Fast 64-bit FNV-1a over 64-bit words
    uint64_t h = 14695981039346656037ULL;
    const auto *words = reinterpret_cast<const uint64_t *>(base);
    const size_t count = bytes / sizeof(uint64_t);
    for (size_t i = 0; i < count; ++i) {
        h ^= words[i];
        h *= 1099511628211ULL;
    }
    return h;
}

bool PwriteAll(int fd, const uint8_t *buf, size_t size, off_t offset) {
    while (size > 0) {
        const ssize_t n = pwrite(fd, buf, size, offset);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) return false;
        buf += n;
        offset += n;
        size -= static_cast<size_t>(n);
    }
    return true;
}

struct MincoreStats {
    int rc = 0;
    int err = 0;
    size_t totalPages = 0;
    size_t residentPages = 0;
    double residentPct = -1.0;
};

MincoreStats CheckMincore(void *addr, size_t bytes) {
    MincoreStats st {};
    st.totalPages = (bytes + kHostPage - 1) / kHostPage;
    std::vector<unsigned char> vec(st.totalPages, 0);
    errno = 0;
    st.rc = mincore(addr, bytes, vec.data());
    st.err = errno;
    if (st.rc == 0) {
        size_t res = 0;
        for (unsigned char v : vec) {
            if (v & 1U) ++res;
        }
        st.residentPages = res;
        st.residentPct = st.totalPages ? (100.0 * static_cast<double>(res) / static_cast<double>(st.totalPages)) : 0.0;
    }
    return st;
}

struct SyscallVerifyResult {
    bool ok = false;
    int lastErrno = 0;
    size_t pagesTested = 0;
    size_t bytesMatched = 0;
};

// Verify that passing pointers inside paged-out memory directly into a Linux
// kernel syscall (`write` into a pipe) faults the pages in transparently
// without -EFAULT or SIGBUS, and returns byte-for-byte identical data.
SyscallVerifyResult VerifyKernelSyscallAccess(const uint8_t *base, size_t bytes, uint64_t seed) {
    SyscallVerifyResult res {};
    int fds[2] {-1, -1};
    if (pipe(fds) != 0) {
        res.lastErrno = errno;
        return res;
    }
    const size_t totalPages = bytes / kHostPage;
    const size_t sampleIndices[] = {
        0,
        1,
        totalPages / 4,
        totalPages / 2,
        (totalPages * 3) / 4,
        totalPages - 2,
        totalPages - 1,
    };
    std::vector<uint8_t> readBuf(kHostPage);
    std::vector<uint8_t> expectedBuf(kHostPage);
    res.ok = true;
    for (size_t idx : sampleIndices) {
        if (idx >= totalPages) continue;
        const uint8_t *pagePtr = base + idx * kHostPage;
        errno = 0;
        const ssize_t wn = write(fds[1], pagePtr, kHostPage);
        if (wn != static_cast<ssize_t>(kHostPage)) {
            res.ok = false;
            res.lastErrno = errno;
            break;
        }
        size_t got = 0;
        while (got < kHostPage) {
            const ssize_t rn = read(fds[0], readBuf.data() + got, kHostPage - got);
            if (rn < 0 && errno == EINTR) continue;
            if (rn <= 0) {
                res.ok = false;
                res.lastErrno = errno;
                break;
            }
            got += static_cast<size_t>(rn);
        }
        if (!res.ok) break;
        FillPage(expectedBuf.data(), seed, idx);
        if (std::memcmp(readBuf.data(), expectedBuf.data(), kHostPage) != 0) {
            res.ok = false;
            res.lastErrno = EILSEQ;
            break;
        }
        ++res.pagesTested;
        res.bytesMatched += kHostPage;
    }
    close(fds[0]);
    close(fds[1]);
    return res;
}

class ProbeLogger {
public:
    explicit ProbeLogger(const std::string &path) {
        fp_ = std::fopen(path.c_str(), "wb");
    }
    ~ProbeLogger() {
        if (fp_) std::fclose(fp_);
    }
    void Line(const char *fmt, ...) {
        char buf[1024];
        va_list ap;
        va_start(ap, fmt);
        std::vsnprintf(buf, sizeof(buf), fmt, ap);
        va_end(ap);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosMemProbe", "%{public}s", buf);
        if (fp_) {
            std::fputs(buf, fp_);
            std::fputc('\n', fp_);
            std::fflush(fp_);
        }
    }
private:
    FILE *fp_ = nullptr;
};

enum class MapKind {
    AnonPrivate,
    MemfdShared,
    MemfdPrivate,
    FileShared,
    FilePrivateClean,
    FilePrivateCow,
};

const char *MapKindName(MapKind k) {
    switch (k) {
        case MapKind::AnonPrivate: return "anon_private";
        case MapKind::MemfdShared: return "memfd_shared";
        case MapKind::MemfdPrivate: return "memfd_private";
        case MapKind::FileShared: return "file_shared";
        case MapKind::FilePrivateClean: return "file_private_clean";
        case MapKind::FilePrivateCow: return "file_private_cow";
    }
    return "unknown";
}

const char *AdviceName(int advice) {
    switch (advice) {
        case MADV_COLD: return "MADV_COLD";
        case MADV_PAGEOUT: return "MADV_PAGEOUT";
        case MADV_DONTNEED: return "MADV_DONTNEED";
    }
    return "MADV_OTHER";
}

double MsSince(std::chrono::steady_clock::time_point t0) {
    const auto dt = std::chrono::steady_clock::now() - t0;
    return std::chrono::duration<double, std::milli>(dt).count();
}

bool RunSingleCase(ProbeLogger &log,
                   const std::string &workDir,
                   MapKind kind,
                   int advice,
                   size_t bytes,
                   uint64_t seed,
                   const uint8_t *hotGuardBase,
                   size_t hotGuardBytes,
                   uint64_t hotGuardHash) {
    const char *kName = MapKindName(kind);
    const char *aName = AdviceName(advice);
    const ProcMemSnapshot snapPreAlloc = CaptureSnapshot();

    int fd = -1;
    std::string tempPath;
    void *addr = MAP_FAILED;
    const size_t totalPages = bytes / kHostPage;

    auto cleanup = [&]() {
        if (addr != MAP_FAILED) {
            munmap(addr, bytes);
            addr = MAP_FAILED;
        }
        if (fd >= 0) {
            close(fd);
            fd = -1;
        }
        if (!tempPath.empty()) {
            unlink(tempPath.c_str());
            tempPath.clear();
        }
    };

    if (kind == MapKind::AnonPrivate) {
        addr = mmap(nullptr, bytes, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        if (addr == MAP_FAILED) {
            log.Line("[CASE %s + %s] FAIL mmap errno=%d", kName, aName, errno);
            return false;
        }
        auto *p = static_cast<uint8_t *>(addr);
        for (size_t i = 0; i < totalPages; ++i) {
            FillPage(p + i * kHostPage, seed, i);
        }
    } else if (kind == MapKind::MemfdShared || kind == MapKind::MemfdPrivate) {
#ifdef __NR_memfd_create
        fd = static_cast<int>(syscall(__NR_memfd_create, "hm_mem_probe", MFD_CLOEXEC));
#else
        errno = ENOSYS;
#endif
        if (fd < 0) {
            log.Line("[CASE %s + %s] FAIL memfd_create errno=%d", kName, aName, errno);
            return false;
        }
        if (ftruncate(fd, static_cast<off_t>(bytes)) != 0) {
            log.Line("[CASE %s + %s] FAIL ftruncate errno=%d", kName, aName, errno);
            cleanup();
            return false;
        }
        std::vector<uint8_t> chunk(1024 * 1024); // 1 MiB write chunks
        for (size_t off = 0; off < bytes; off += chunk.size()) {
            const size_t cur = std::min(chunk.size(), bytes - off);
            const size_t pages = cur / kHostPage;
            const size_t basePage = off / kHostPage;
            for (size_t p = 0; p < pages; ++p) {
                FillPage(chunk.data() + p * kHostPage, seed, basePage + p);
            }
            if (!PwriteAll(fd, chunk.data(), cur, static_cast<off_t>(off))) {
                log.Line("[CASE %s + %s] FAIL pwrite errno=%d", kName, aName, errno);
                cleanup();
                return false;
            }
        }
        const int flags = (kind == MapKind::MemfdShared) ? MAP_SHARED : MAP_PRIVATE;
        addr = mmap(nullptr, bytes, PROT_READ | PROT_WRITE, flags, fd, 0);
        if (addr == MAP_FAILED) {
            log.Line("[CASE %s + %s] FAIL mmap errno=%d", kName, aName, errno);
            cleanup();
            return false;
        }
        // Fault all pages into PTEs (read for shared, write COW for private to
        // test private dirty memfd pages as well, or read-only for shared).
        auto *p = static_cast<uint8_t *>(addr);
        if (kind == MapKind::MemfdPrivate) {
            // Trigger COW on every page with deterministic seed+1
            seed ^= 0x55aa55aaULL;
            for (size_t i = 0; i < totalPages; ++i) {
                FillPage(p + i * kHostPage, seed, i);
            }
        } else {
            volatile uint64_t sink = 0;
            for (size_t i = 0; i < totalPages; ++i) {
                sink ^= *reinterpret_cast<const uint64_t *>(p + i * kHostPage);
            }
            (void)sink;
        }
    } else {
        // Regular file backed
        tempPath = workDir + "/hm_probe_" + kName + "_" + aName + ".bin";
        fd = open(tempPath.c_str(), O_RDWR | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
        if (fd < 0) {
            log.Line("[CASE %s + %s] FAIL open(%s) errno=%d", kName, aName, tempPath.c_str(), errno);
            return false;
        }
        std::vector<uint8_t> chunk(1024 * 1024);
        for (size_t off = 0; off < bytes; off += chunk.size()) {
            const size_t cur = std::min(chunk.size(), bytes - off);
            const size_t pages = cur / kHostPage;
            const size_t basePage = off / kHostPage;
            for (size_t p = 0; p < pages; ++p) {
                FillPage(chunk.data() + p * kHostPage, seed, basePage + p);
            }
            if (!PwriteAll(fd, chunk.data(), cur, static_cast<off_t>(off))) {
                log.Line("[CASE %s + %s] FAIL pwrite errno=%d", kName, aName, errno);
                cleanup();
                return false;
            }
        }
        // Flush file to storage so page cache is clean for FilePrivateClean/FileShared
        (void)fsync(fd);
        const int flags = (kind == MapKind::FileShared) ? MAP_SHARED : MAP_PRIVATE;
        const int prot = (kind == MapKind::FilePrivateClean) ? PROT_READ : (PROT_READ | PROT_WRITE);
        addr = mmap(nullptr, bytes, prot, flags, fd, 0);
        if (addr == MAP_FAILED) {
            log.Line("[CASE %s + %s] FAIL mmap errno=%d", kName, aName, errno);
            cleanup();
            return false;
        }
        auto *p = static_cast<uint8_t *>(addr);
        if (kind == MapKind::FilePrivateCow) {
            seed ^= 0xa5a5a5a5ULL;
            for (size_t i = 0; i < totalPages; ++i) {
                FillPage(p + i * kHostPage, seed, i);
            }
        } else {
            volatile uint64_t sink = 0;
            for (size_t i = 0; i < totalPages; ++i) {
                sink ^= *reinterpret_cast<const uint64_t *>(p + i * kHostPage);
            }
            (void)sink;
        }
    }

    const uint64_t expectedHash = HashRegion(static_cast<const uint8_t *>(addr), bytes);
    const ProcMemSnapshot snapBefore = CaptureSnapshot();
    const MincoreStats mcBefore = CheckMincore(addr, bytes);

    log.Line("[CASE %s + %s] PRE  size=%zuMB vma=%zu->%zu VmRSS=%lldKB(anon=%lld file=%lld shmem=%lld swap=%lld) PSS=%lldKB SwapPss=%lldKB MemAvail=%lldKB SwapFree=%lldKB mincore=%.1f%%(rc=%d,err=%d)",
             kName, aName, bytes >> 20, snapPreAlloc.vmaCount, snapBefore.vmaCount,
             (long long)snapBefore.vmRssKb, (long long)snapBefore.rssAnonKb,
             (long long)snapBefore.rssFileKb, (long long)snapBefore.rssShmemKb,
             (long long)snapBefore.vmSwapKb, (long long)snapBefore.pssKb,
             (long long)snapBefore.swapPssKb, (long long)snapBefore.memAvailKb,
             (long long)snapBefore.swapFreeKb, mcBefore.residentPct, mcBefore.rc, mcBefore.err);

    const auto t0 = std::chrono::steady_clock::now();
    errno = 0;
    const int madvRc = madvise(addr, bytes, advice);
    const int madvErr = errno;
    const double madvMs = MsSince(t0);
    const double throughputMbS = madvMs > 0.001 ? ((static_cast<double>(bytes) / (1024.0 * 1024.0)) / (madvMs / 1000.0)) : 0.0;

    auto logSample = [&](const char *tag) {
        const ProcMemSnapshot s = CaptureSnapshot();
        const MincoreStats mc = CheckMincore(addr, bytes);
        const int64_t dRss = s.vmRssKb - snapBefore.vmRssKb;
        const int64_t dSwap = (s.vmSwapKb >= 0 && snapBefore.vmSwapKb >= 0) ? (s.vmSwapKb - snapBefore.vmSwapKb) : 0;
        const int64_t dPss = (s.pssKb >= 0 && snapBefore.pssKb >= 0) ? (s.pssKb - snapBefore.pssKb) : 0;
        const int64_t dSwapFree = (s.swapFreeKb >= 0 && snapBefore.swapFreeKb >= 0) ? (s.swapFreeKb - snapBefore.swapFreeKb) : 0;
        const int64_t dMemAvail = (s.memAvailKb >= 0 && snapBefore.memAvailKb >= 0) ? (s.memAvailKb - snapBefore.memAvailKb) : 0;
        log.Line("[CASE %s + %s] %s vma=%zu VmRSS=%lldKB(d=%+lld) anon=%lld file=%lld shmem=%lld VmSwap=%lldKB(d=%+lld) PSS=%lldKB(d=%+lld) SwapPss=%lldKB MemAvail=%lldKB(d=%+lld) SwapFree=%lldKB(d=%+lld) mincore=%.1f%%",
                 kName, aName, tag, s.vmaCount,
                 (long long)s.vmRssKb, (long long)dRss,
                 (long long)s.rssAnonKb, (long long)s.rssFileKb, (long long)s.rssShmemKb,
                 (long long)s.vmSwapKb, (long long)dSwap,
                 (long long)s.pssKb, (long long)dPss,
                 (long long)s.swapPssKb,
                 (long long)s.memAvailKb, (long long)dMemAvail,
                 (long long)s.swapFreeKb, (long long)dSwapFree,
                 mc.residentPct);
    };

    log.Line("[CASE %s + %s] MADVISE rc=%d errno=%d time=%.2fms speed=%.1fMB/s",
             kName, aName, madvRc, madvErr, madvMs, throughputMbS);
    const ProcMemSnapshot snapT0 = CaptureSnapshot();
    logSample("T+0ms  ");
    std::this_thread::sleep_for(std::chrono::milliseconds(100));
    logSample("T+100ms");
    std::this_thread::sleep_for(std::chrono::milliseconds(900));
    logSample("T+1s   ");
    std::this_thread::sleep_for(std::chrono::seconds(4));
    logSample("T+5s   ");
    std::this_thread::sleep_for(std::chrono::seconds(5));
    logSample("T+10s  ");

    const ProcMemSnapshot snapPreVerify = CaptureSnapshot();
    // 1. Syscall direct access test on still-paged-out pages
    const SyscallVerifyResult sysRes = VerifyKernelSyscallAccess(
        static_cast<const uint8_t *>(addr), bytes, seed);

    // 2. Full CPU re-access + PAC/word integrity + hash verification
    const auto tRead0 = std::chrono::steady_clock::now();
    size_t corruptedPages = 0;
    size_t firstBadPage = 0;
    size_t firstBadWord = 0;
    const auto *baseBytes = static_cast<const uint8_t *>(addr);
    for (size_t i = 0; i < totalPages; ++i) {
        size_t badW = 0;
        if (!VerifyPage(baseBytes + i * kHostPage, seed, i, badW)) {
            if (corruptedPages == 0) {
                firstBadPage = i;
                firstBadWord = badW;
            }
            ++corruptedPages;
        }
    }
    const uint64_t actualHash = HashRegion(baseBytes, bytes);
    const double readMs = MsSince(tRead0);
    const ProcMemSnapshot snapAfterVerify = CaptureSnapshot();
    const MincoreStats mcAfter = CheckMincore(addr, bytes);

    // 3. Hot guard active data check
    const bool hotOk = (hotGuardBase == nullptr) ||
                       (HashRegion(hotGuardBase, hotGuardBytes) == hotGuardHash);

    const bool vmaOk = (snapT0.vmaCount <= snapBefore.vmaCount + 2);
    const bool integrityOk = (corruptedPages == 0) && (actualHash == expectedHash);
    const bool allOk = sysRes.ok && integrityOk && hotOk && vmaOk;

    log.Line("[CASE %s + %s] VERIFY ok=%d syscall_ok=%d(pages=%zu,err=%d) integrity_ok=%d(badPages=%zu,first=%zu:%zu,hash=%d) hot_ok=%d vma=%zu->%zu->%zu read=%.2fms(%.2fus/pg) dMinflt=%+lld dMajflt=%+lld mincore_after=%.1f%%",
             kName, aName, int(allOk),
             int(sysRes.ok), sysRes.pagesTested, sysRes.lastErrno,
             int(integrityOk), corruptedPages, firstBadPage, firstBadWord,
             int(actualHash == expectedHash),
             int(hotOk),
             snapBefore.vmaCount, snapPreVerify.vmaCount, snapAfterVerify.vmaCount,
             readMs, (readMs * 1000.0) / static_cast<double>(totalPages),
             (long long)(snapAfterVerify.minflt - snapPreVerify.minflt),
             (long long)(snapAfterVerify.majflt - snapPreVerify.majflt),
             mcAfter.residentPct);

    cleanup();
    return allOk;
}

} // namespace

bool RunNativeMemoryProbe(const std::string &workDir,
                          const std::string &reportPath,
                          size_t regionMb) {
    if (regionMb < 16) regionMb = 16;
    if (regionMb > 128) regionMb = 128;
    const size_t bytes = regionMb * 1024 * 1024;

    ProbeLogger log(reportPath);
    log.Line("=== Harmonios Native Memory Probe START pid=%d region=%zuMB ===",
             static_cast<int>(getpid()), regionMb);

    // Check readable procfs interfaces
    std::string psiText;
    const bool psiOk = ReadFileSmall("/proc/pressure/memory", psiText);
    const ProcMemSnapshot initSnap = CaptureSnapshot();
    log.Line("ENV smaps_rollup=%d psi=%d initVma=%zu VmRSS=%lldKB VmSwap=%lldKB PSS=%lldKB MemAvail=%lldKB SwapFree=%lldKB SwapCached=%lldKB",
             int(initSnap.smapsRollupOk), int(psiOk), initSnap.vmaCount,
             (long long)initSnap.vmRssKb, (long long)initSnap.vmSwapKb,
             (long long)initSnap.pssKb, (long long)initSnap.memAvailKb,
             (long long)initSnap.swapFreeKb, (long long)initSnap.swapCachedKb);
    if (psiOk) {
        // Log first line of PSI
        const auto nl = psiText.find('\n');
        log.Line("PSI: %s", psiText.substr(0, nl).c_str());
    }

    // Create an 8 MiB active hot memfd guard region that is never advised
    const size_t hotBytes = 8 * 1024 * 1024;
    int hotFd = -1;
    uint8_t *hotBase = nullptr;
    uint64_t hotHash = 0;
#ifdef __NR_memfd_create
    hotFd = static_cast<int>(syscall(__NR_memfd_create, "hm_hot_guard", MFD_CLOEXEC));
    if (hotFd >= 0 && ftruncate(hotFd, static_cast<off_t>(hotBytes)) == 0) {
        void *m = mmap(nullptr, hotBytes, PROT_READ | PROT_WRITE, MAP_SHARED, hotFd, 0);
        if (m != MAP_FAILED) {
            hotBase = static_cast<uint8_t *>(m);
            const size_t hotPages = hotBytes / kHostPage;
            for (size_t i = 0; i < hotPages; ++i) {
                FillPage(hotBase + i * kHostPage, 0xCAFEBABE12345678ULL, i);
            }
            hotHash = HashRegion(hotBase, hotBytes);
        }
    }
#endif

    struct TestPlan {
        MapKind kind;
        int advice;
    };
    const TestPlan plans[] = {
        {MapKind::AnonPrivate, MADV_COLD},
        {MapKind::AnonPrivate, MADV_PAGEOUT},
        {MapKind::MemfdShared, MADV_COLD},
        {MapKind::MemfdShared, MADV_PAGEOUT},
        {MapKind::MemfdPrivate, MADV_COLD},
        {MapKind::MemfdPrivate, MADV_PAGEOUT},
        {MapKind::FileShared, MADV_COLD},
        {MapKind::FileShared, MADV_PAGEOUT},
        {MapKind::FileShared, MADV_DONTNEED},
        {MapKind::FilePrivateClean, MADV_COLD},
        {MapKind::FilePrivateClean, MADV_PAGEOUT},
        {MapKind::FilePrivateClean, MADV_DONTNEED},
        {MapKind::FilePrivateCow, MADV_COLD},
        {MapKind::FilePrivateCow, MADV_PAGEOUT},
    };

    bool allPassed = true;
    uint64_t seed = 0x13579BDF2468ACE0ULL;
    for (const auto &plan : plans) {
        seed += 0x10001ULL;
        const bool ok = RunSingleCase(log, workDir, plan.kind, plan.advice, bytes, seed,
                                      hotBase, hotBytes, hotHash);
        if (!ok) allPassed = false;
    }

    if (hotBase) munmap(hotBase, hotBytes);
    if (hotFd >= 0) close(hotFd);

    log.Line("=== Harmonios Native Memory Probe DONE allPassed=%d ===", int(allPassed));
    return allPassed;
}

} // namespace hm
