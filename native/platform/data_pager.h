#pragma once
#include <array>
#include <atomic>
#include <cstdint>
#include <memory>
#include <string>
#include <thread>
#include <vector>

struct HmFutexLock {
    std::atomic<uint32_t> state {0};
    void lock() noexcept;
    void unlock() noexcept;
};

struct HmRwFutexLock {
    std::atomic<uint32_t> state {0};
    void lock_shared() noexcept;
    void unlock_shared() noexcept;
    void lock() noexcept;
    void unlock() noexcept;
};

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

enum class HmPagerBackingMode : uint8_t {
    Memfd = 0,
    TempFile = 1,
};

enum class HmPagerReclaimMode : uint8_t {
    None = 0,
    Cold = 1,
    Pageout = 2,
    Adaptive = 3,
};

struct HmPagerGlobalConfig {
    HmPagerBackingMode backingMode = HmPagerBackingMode::Memfd;
    HmPagerReclaimMode reclaimMode = HmPagerReclaimMode::Adaptive;
    uint64_t clusterPages = 8; // 8 * 16 KiB = 128 KiB (fast cold boot; bg daemons override to 16 = 256 KiB)
    uint64_t reclaimBudgetMb = 128;
    uint64_t coldIdleSec = 4;
    bool sparseMprotect = true;
};

struct HmHotCluster {
    uint32_t mappingIdx = 0;
    uint32_t clusterStartPage = 0;
};

// Only non-executable pages inside the signed ELF's cache reservation are
// admitted. Open/mark/reset run outside guest execution; fault/access/protect
// allocate no memory and take no host allocator locks.
class HmDataPager {
public:
    using Signer = uint64_t (*)(uint64_t, uint64_t, uint32_t);
    using PressureNotifyFn = void (*)();
    ~HmDataPager();
    static std::shared_ptr<const HmDataIndex> OpenIndex(const char *path, uint8_t *base,
        uint64_t span, const uint8_t *uuid, uint64_t expectedPreferred, const char *&error);
    bool Attach(std::shared_ptr<const HmDataIndex>, uint8_t *base, uint64_t span,
        Signer signer);
    HmDataPager() = default;
    HmDataPager(const HmDataPager &) = delete;
    HmDataPager &operator=(const HmDataPager &) = delete;

    static constexpr uint64_t kMaxClusterPages = 256;      // 4 MiB (256 * 16 KiB)
    static constexpr uint64_t kStagingChunkPages = 16;     // 256 KiB pooled chunk
    static constexpr size_t kClusterLockStripes = 16;
    static constexpr size_t kMaxWsEntries = 4096;
    static constexpr uint64_t kWsRecordWindowMs = 5000;

    static void ConfigureGlobal(const HmPagerGlobalConfig &cfg);
    static HmPagerGlobalConfig GetGlobalConfig();
    static void LoadExperimentConfig(const std::string &cfgPath);
    static void SetBackingDir(const std::string &dir);
    static void SetWorkingSetDir(const std::string &dir);
    static void SetPressureNotifier(PressureNotifyFn fn) noexcept;
    static void StartReclaimThread();
    static void StopReclaimThread();

    static void LogGlobalMemStats(int round, size_t liveProcs);
    static uint64_t CurrentVmRssMb();
    static uint64_t CurrentPssMb();
    static uint64_t CurrentMemAvailMb();
    static size_t CachedSelfVmaCount(bool backgroundSweep = false);
    static void NotifyUserInteraction(uint64_t quietMs = 2500);
    static bool IsInInteractionQuietWindow();
    static void ReclaimGlobalIfNeeded(size_t targetVmaLimit = 36000, uint64_t targetVmRssMb = 1800);
    static uint64_t ReclaimRssEmergency(uint64_t targetVmRssMb = 3400);

    void SetClusterPages(uint64_t pages);
    void SetEphemeralAnon(bool ephemeral);
    void SetForeground(bool foreground);
    void SetRecordHotClusters(bool record);
    void PrepareWorkingSet(const std::string &exeKey);
    bool IsAttached() const { return base_ != nullptr && index_ != nullptr; }
    static size_t RecordedHotClusterCount();
    static std::vector<HmHotCluster> SnapshotHotClusters(size_t maxCount = 512);
    static bool LoadHotClustersFromDisk(const std::string &path);
    static bool SaveHotClustersToDisk(const std::string &path);
    size_t PrewarmClusters(const std::vector<HmHotCluster> &clusters);
    bool Open(const char *path, uint8_t *base, uint64_t span, const uint8_t *uuid, Signer signer,
        uint64_t expectedPreferred = 0);
    void Reset();
    void MarkLoaded(uint64_t offset, uint64_t size, uint8_t protection);
    void RegisterExecRange(uint64_t addr, uint64_t size);
    bool ReserveUnloaded(bool legacy = true);
    bool Contains(uint64_t address, uint64_t size) const;
    bool Fault(uint64_t address);
    bool Access(uint64_t address, uint64_t size, uint8_t protection);
    uint32_t Protect(uint64_t address, uint64_t size, uint32_t protection);
    uint64_t Pages() const { return pages_.load(std::memory_order_relaxed); }
    uint64_t SharedCleanClusters() const { return sharedCleanClusters_.load(std::memory_order_relaxed); }
    uint64_t RebasedMemfdClusters() const { return rebasedMemfdClusters_.load(std::memory_order_relaxed); }
    uint64_t AnonFallbackClusters() const { return anonFallbackClusters_.load(std::memory_order_relaxed); }
    const char *Error() const { return error_.load(std::memory_order_acquire); }
private:
    struct Mapping {
        uint64_t start = 0, size = 0, dataOffset = 0, maximum = 0;
        uint64_t slidePage = 0, valueAdd = 0, startsOffset = 0, startsCount = 0, crcOffset = 0;
        size_t pageCount = 0;
        size_t residentWords = 0;
        std::unique_ptr<std::atomic<uint8_t>[]> permissions;
        std::vector<uint8_t> loaded;
        std::unique_ptr<std::atomic<uint64_t>[]> residentBits;
        HmFutexLock initLock;
        std::atomic<uint8_t> initState {0}; // 0=uninit, 1=cluster-mode, 2=whole-RO-mapped
        std::atomic<bool> allowWholeRo {false};
        bool sparseMemfdMapped = false;

        bool IsResidentLockFree(uint64_t pageIdx) const noexcept {
            const size_t word = static_cast<size_t>(pageIdx >> 6);
            if (!residentBits || word >= residentWords) return false;
            return (residentBits[word].load(std::memory_order_acquire) & (1ULL << (pageIdx & 63U))) != 0;
        }
        void SetResidentBit(uint64_t pageIdx) noexcept {
            const size_t word = static_cast<size_t>(pageIdx >> 6);
            if (!residentBits || word >= residentWords) return;
            residentBits[word].fetch_or(1ULL << (pageIdx & 63U), std::memory_order_release);
        }
        void SetResidentRange(uint64_t startPage, uint64_t endPage) noexcept;
    };
    struct ReclaimRun {
        uint8_t *addr = nullptr;
        size_t len = 0;
        bool zeroRebaseRo = false;
    };
    Mapping *FindLocked(uint64_t address, uint64_t size, uint32_t *outIdx = nullptr) const;
    bool ContainsLocked(uint64_t address, uint64_t size) const;
    bool EnsureMappingInit(Mapping &mapping, uint32_t mappingIdx, bool &outLoadedByWholeRo);
    bool LoadClusterLocked(Mapping &mapping, uint32_t mappingIdx, uint64_t index, uint64_t kClusterPages);
    void RecordHotAndWs(uint32_t mappingIdx, uint64_t clusterIdx, uint64_t clusterStartPage) noexcept;
    void FlushWorkingSetToDisk();
    static void FlushPendingWorkingSets();
    void PrefetchWorker(std::vector<uint64_t> packedEntries, uint32_t recClusterPages);
    void StopAndJoinPrefetch();
    size_t ReclaimPagesBg(int advice, size_t maxBytes, bool allowSync, bool &completedSweep);
    static void RunReclaimTick(size_t &rrCursor, int64_t &prevMajFlt, uint64_t &prevTickSec);
    void WaitReclaimIdle();

    int fd_ = -1;
    int backingFd_ = -1;
    bool backingIsTempFile_ = false;
    bool backingSparse_ = false;
    std::atomic<bool> backingDisabled_ {false};
    HmFutexLock backingGrowLock_;
    uint64_t backingSize_ = 0;
    std::string backingPath_;

    uint8_t *base_ = nullptr;
    uint64_t span_ = 0, preferred_ = 0;
    std::atomic<uint64_t> pages_ {0};
    std::atomic<uint64_t> clusterPages_ {8};
    uint64_t clusterPagesOverride_ = 0;
    bool sparseMprotect_ = true;
    uint64_t reclaimBudgetMb_ = 128;
    std::atomic<bool> ephemeralAnon_ {false};
    std::atomic<bool> recordHotClusters_ {false};
    std::atomic<uint64_t> sharedCleanClusters_ {0};
    std::atomic<uint64_t> rebasedMemfdClusters_ {0};
    std::atomic<uint64_t> anonFallbackClusters_ {0};
    Signer signer_ = nullptr;
    std::shared_ptr<const HmDataIndex> index_;
    std::atomic<const char *> error_ {""};
    std::unique_ptr<Mapping[]> mappings_;
    size_t mappingCount_ = 0;
    mutable HmRwFutexLock mappingsTableLock_;
    std::array<HmFutexLock, kClusterLockStripes> clusterLocks_;
    HmFutexLock execRangesLock_;
    std::vector<std::pair<uint64_t, uint64_t>> execRanges_;
    std::atomic<uint64_t> lastExecTrimSec_ {0};

    std::atomic<bool> isForeground_ {false};
    std::atomic<uint64_t> lastFaultSec_ {0};
    std::atomic<uint64_t> lastReclaimedSec_ {0};
    std::atomic<bool> dirtySinceSync_ {false};
    std::atomic<bool> closing_ {false};
    std::atomic<int> inReclaim_ {0};
    HmFutexLock reclaimPlanLock_;
    size_t reclaimMappingCursor_ = 0;
    bool registered_ = false;

    std::string wsPath_;
    std::unique_ptr<std::atomic<uint64_t>[]> wsBuf_;
    std::atomic<bool> wsReady_ {false};
    std::atomic<bool> wsRecording_ {false};
    std::atomic<bool> wsSaved_ {false};
    std::atomic<uint32_t> wsCount_ {0};
    uint64_t wsRecordDeadlineMs_ = 0;
    uint64_t wsRecordClusterPages_ = 8;
    std::thread prefetchThread_;
    std::atomic<bool> prefetchRunning_ {false};
};
