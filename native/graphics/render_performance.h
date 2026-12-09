#ifndef HARMONIOS_RENDER_PERFORMANCE_H
#define HARMONIOS_RENDER_PERFORMANCE_H

#include <cstdint>
#include <ctime>

#if __has_include(<hilog/log.h>) || defined(__ANDROID__)
#include "hm_log.h"
#include <sys/syscall.h>
#include <unistd.h>

namespace hm::graphics {

enum class RenderPerformanceMode { off, baseline, skipLayerLayout, skipLayerDisplay };

inline uint64_t RenderPerformanceNow()
{
    timespec stamp {};
    clock_gettime(CLOCK_MONOTONIC, &stamp);
    return static_cast<uint64_t>(stamp.tv_sec) * 1000000000 + stamp.tv_nsec;
}

struct RenderPerformanceFrame {
    uint64_t guest;
    uint64_t cacheBase;
    unsigned long long id;
    RenderPerformanceMode mode;
    uint64_t layoutCount = 0;
    uint64_t layoutNs = 0;
    uint64_t displayCount = 0;
    uint64_t displayNs = 0;
};

inline thread_local RenderPerformanceFrame *activeRenderPerformance = nullptr;

class RenderPerformancePhase {
public:
    explicit RenderPerformancePhase(const char *name)
        : frame_(activeRenderPerformance), name_(name),
          start_(frame_ ? RenderPerformanceNow() : 0) {}

    ~RenderPerformancePhase() { finish(); }

    void finish()
    {
        if (!frame_) return;
        const auto end = RenderPerformanceNow();
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosPerf",
            "phase=%{public}s pid=%{public}d tid=%{public}ld guest=%{public}llu frame_id=%{public}llu start_ns=%{public}llu end_ns=%{public}llu",
            name_, getpid(), syscall(SYS_gettid), (unsigned long long)frame_->guest,
            frame_->id, (unsigned long long)start_, (unsigned long long)end);
        frame_ = nullptr;
    }

private:
    RenderPerformanceFrame *frame_;
    const char *name_;
    uint64_t start_;
};

} // namespace hm::graphics
#endif

#endif
