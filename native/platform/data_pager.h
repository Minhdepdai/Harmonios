#pragma once
#include <atomic>
#include <cstdint>
#include <memory>
#include <string>
#include <vector>

struct HmDataMapping {
    uint64_t start, size, dataOffset, maximum, slidePage, valueAdd;
    uint64_t startsOffset, startsCount, crcOffset;
    uint32_t initialProtection;
};

// Every session retains private permissions, loaded-page state and mappings.
struct HmDataIndex {
    std::string path;
    std::vector<HmDataMapping> mappings;
    uint64_t device = 0, inode = 0, fileBytes = 0, modifiedNs = 0;
    uint64_t preferred = 0;
    const uint8_t *mapped = nullptr;
    size_t mappedSize = 0;
    int packFd = -1;
    ~HmDataIndex();
};

// Only non-executable pages inside the signed ELF's cache reservation are
// admitted. Open/mark/reset run outside guest execution; fault/access/protect
// allocate no memory and take no host allocator locks.
class HmDataPager {
public:
    using Signer = uint64_t (*)(uint64_t, uint64_t, uint32_t);
    ~HmDataPager();
    static std::shared_ptr<const HmDataIndex> OpenIndex(const char *path, uint8_t *base,
        uint64_t span, const uint8_t *uuid, uint64_t expectedPreferred, const char *&error);
    bool Attach(std::shared_ptr<const HmDataIndex>, uint8_t *base, uint64_t span,
        Signer signer);
    HmDataPager() = default;
    HmDataPager(const HmDataPager &) = delete;
    HmDataPager &operator=(const HmDataPager &) = delete;
    static constexpr uint64_t kMaxClusterPages = 64;
    static constexpr uint64_t kRebasedSubClusterPages = 16;
    static void LogGlobalMemStats(int round, size_t liveProcs);
    static uint64_t CurrentVmRssMb();
    static uint64_t CurrentMemAvailMb();
    static void ReclaimGlobalIfNeeded(size_t targetVmaLimit = 36000, uint64_t targetVmRssMb = 1800);
    void SetClusterPages(uint64_t pages);
    void SetForeground(bool foreground);
    size_t ReclaimColdReadOnly();
    bool Open(const char *path, uint8_t *base, uint64_t span, const uint8_t *uuid, Signer signer,
        uint64_t expectedPreferred = 0);
    void Reset();
    void MarkLoaded(uint64_t offset, uint64_t size, uint8_t protection);
    bool ReserveUnloaded(bool legacy = true);
    bool Contains(uint64_t address, uint64_t size) const;
    bool Fault(uint64_t address);
    bool Access(uint64_t address, uint64_t size, uint8_t protection);
    uint32_t Protect(uint64_t address, uint64_t size, uint32_t protection);
    uint64_t Pages() const { return pages_; }
    uint64_t SharedCleanClusters() const { return sharedCleanClusters_; }
    uint64_t RebasedMemfdClusters() const { return rebasedMemfdClusters_; }
    uint64_t AnonFallbackClusters() const { return anonFallbackClusters_; }
    const char *Error() const { return error_; }
private:
    struct Mapping {
        uint64_t start, size, dataOffset, maximum, slidePage, valueAdd, startsOffset, startsCount, crcOffset;
        std::vector<uint8_t> permissions, loaded;
    };
    Mapping *Find(uint64_t address, uint64_t size);
    bool Load(Mapping &mapping, uint64_t index);
    int fd_ = -1;
    int memfd_ = -1;
    bool memfdSparse_ = false;
    uint64_t memfdSize_ = 0;
    uint8_t *base_ = nullptr;
    uint64_t span_ = 0, preferred_ = 0, pages_ = 0, clusterPages_ = 16;
    uint64_t sharedCleanClusters_ = 0, rebasedMemfdClusters_ = 0, anonFallbackClusters_ = 0;
    Signer signer_ = nullptr;
    std::shared_ptr<const HmDataIndex> index_;
    const char *error_ = "";
    std::vector<Mapping> mappings_;
    std::unique_ptr<uint8_t[]> stagingBuf_;
    std::atomic<bool> isForeground_ {false};
    std::atomic<uint64_t> lastFaultSec_ {0};
    bool registered_ = false;
    bool reclaimRebased_ = false;
    std::atomic_flag lock_ = ATOMIC_FLAG_INIT;
};
