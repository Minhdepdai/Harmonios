#include "data_pager.h"
#include <algorithm>
#include <array>
#include <cerrno>
#include <cstring>
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>
#include <mutex>
#include <string>

namespace {
constexpr uint64_t PAGE = 0x4000;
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
}

HmDataPager::~HmDataPager() { if (fd_ >= 0) close(fd_); }

void HmDataPager::Reset() {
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
    fd_ = -1; base_ = nullptr; span_ = 0; preferred_ = 0; pages_ = 0; error_ = "";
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
    close(fd);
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
    // Pre-allocate a 64 KiB (4-page) staging buffer outside signal context so
    // `Fault()` never touches the host heap or overflows `sigaltstack`.
    stagingBuf_ = std::make_unique<uint8_t[]>(4 * PAGE);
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

bool HmDataPager::ReserveUnloaded() {
    if (!base_) return false;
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
            // Establish one contiguous anonymous PROT_NONE VMA per unloaded run so
            // subsequent `mprotect()` page-cluster loads merge back together in the
            // kernel VMA tree instead of exhausting `vm.max_map_count` across 30+ VPMs.
            if (mmap(runAddr, runBytes, PROT_NONE,
                     MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0) == MAP_FAILED) {
                error_ = "cache-data-reserve-failed";
                return false;
            }
        }
    }
    return true;
}

bool HmDataPager::Load(Mapping &m, uint64_t index) {
    if (m.loaded[index]) return true;
    constexpr uint64_t kClusterPages = 4;
    const uint64_t totalPages = m.loaded.size();
    const uint8_t targetPerm = m.permissions[index];

    // Group into an aligned 64 KiB (4-page) cluster of contiguous unloaded pages
    // sharing `targetPerm` to cut both VMA splits and SIGSEGV fault roundtrips ~4x.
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
    const uint64_t clusterCount = clusterEnd - clusterStart;
    const uint64_t clusterBytes = clusterCount * PAGE;
    auto *clusterAddr = base_ + m.start + clusterStart * PAGE;
    uint8_t *stagingBase = stagingBuf_.get();
    if (!stagingBase) {
        error_ = "cache-data-staging-missing";
        return false;
    }

    uint8_t crcBuf[4 * kClusterPages];
    if (!Read(fd_, m.crcOffset + clusterStart * 4, crcBuf, clusterCount * 4)) {
        error_ = "cache-data-crc-read-failed";
        return false;
    }
    if (!Read(fd_, m.dataOffset + clusterStart * PAGE, stagingBase, clusterBytes)) {
        error_ = "cache-data-page-read-failed";
        return false;
    }

    for (uint64_t k = 0; k < clusterCount; ++k) {
        const uint64_t pIdx = clusterStart + k;
        auto *staging = stagingBase + k * PAGE;
        auto *page = base_ + m.start + pIdx * PAGE;
        if (Crc(staging, PAGE) != W(crcBuf + k * 4)) {
            error_ = "cache-data-page-crc-mismatch";
            return false;
        }
        if (m.slidePage) {
            for (uint64_t sub = 0; sub < PAGE; sub += m.slidePage) {
                const auto slideIndex = (pIdx * PAGE + sub) / m.slidePage;
                if (slideIndex >= m.startsCount) continue;
                uint16_t start;
                if (!Read(fd_, m.startsOffset + slideIndex * 2, &start, 2)) {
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

    // Publish all fully-rebased pages in-place using `mprotect` on the existing
    // anonymous VMA so adjacent clusters merge automatically in the kernel VMA tree.
    if (mprotect(clusterAddr, clusterBytes, PROT_READ | PROT_WRITE)) {
        error_ = "cache-data-page-map-failed";
        return false;
    }
    std::memcpy(clusterAddr, stagingBase, clusterBytes);
    if (targetPerm != (PROT_READ | PROT_WRITE) &&
        mprotect(clusterAddr, clusterBytes, targetPerm)) {
        error_ = "cache-data-page-protection-failed";
        return false;
    }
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
    for (auto at = address; at < address + size; at += PAGE) {
        auto *m = Find(at, 1);
        const auto index = (at - reinterpret_cast<uintptr_t>(base_) - m->start) / PAGE;
        if (m->loaded[index] && mprotect(reinterpret_cast<void *>(at), PAGE, protection)) return 2;
        m->permissions[index] = protection;
    }
    return 0;
}
