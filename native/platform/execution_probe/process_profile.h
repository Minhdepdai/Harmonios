#pragma once

#include <cstdint>
#include <string>

extern "C" {
uint32_t hm_rust_classify_process(
    const char *exe,
    const char *arg1,
    uint32_t pid,
    bool isWallpaperPosterAppex,
    bool isControlCenter);
uint32_t hm_rust_compute_worker_count(
    uint32_t flags,
    bool isHeavyDaemon,
    bool isWallpaperService);
}

namespace hm::probe {

// Single source of truth for structural guest process classification and
// runtime policy flags. Backed by Rust `runtime/src/process_profile.rs`.
enum ProcessProfileFlag : uint32_t {
    kProfNone                  = 0,
    kProfLaunchd               = 1u << 0,
    kProfXpcProxy              = 1u << 1,
    kProfSpringBoard           = 1u << 2,
    kProfBackboard             = 1u << 3,
    kProfRunningboard          = 1u << 4,
    kProfIconServices          = 1u << 5,
    kProfWebKitExt             = 1u << 6,
    kProfWebKitNetworking      = 1u << 7,
    kProfWebKitWebContent      = 1u << 8,
    kProfPosterBoard           = 1u << 9,
    kProfWallpaperPosterAppex  = 1u << 10,
    kProfControlCenter         = 1u << 11,
    kProfWeatherWidgetOrDaemon = 1u << 12,
    kProfSpotlight             = 1u << 13,
    kProfUserApp               = 1u << 14,
    kProfForegroundApp         = 1u << 15,
    kProfDasd                  = 1u << 16,
    kProfChronod               = 1u << 17,
    kProfLsdCore               = 1u << 18,
    kProfRadioDaemon           = 1u << 19,
    kProfBootCoreService       = 1u << 20,
    kProfNeedsMetalDevice      = 1u << 21,
    kProfNeedsGlassAndCorners  = 1u << 22,
    kProfDisableIconGlass      = 1u << 23,
    kProfIdleKitTrigger        = 1u << 24,
    kProfForegroundPriority    = 1u << 25,
    kProfAssistiveTouch        = 1u << 26,
};

struct ProcessProfile {
    uint32_t flags = kProfNone;

    bool has(ProcessProfileFlag f) const {
        return (flags & static_cast<uint32_t>(f)) != 0;
    }
};

inline ProcessProfile ClassifyProcess(
    const std::string &exe,
    const std::string &arg1 = std::string(),
    uint32_t pid = 0,
    bool isWallpaperPosterAppex = false,
    bool isControlCenter = false)
{
    return ProcessProfile{hm_rust_classify_process(
        exe.c_str(), arg1.c_str(), pid, isWallpaperPosterAppex, isControlCenter)};
}

// Resolves the cached profile bitmask stored by VPM; falls back to
// `ClassifyProcess(exe)` for standalone/non-VPM sessions where `profileFlags`
// was never populated.
inline ProcessProfile ResolveProcessProfile(uint32_t storedFlags, const std::string &exe) {
    if (storedFlags != kProfNone) {
        return ProcessProfile{storedFlags};
    }
    return ClassifyProcess(exe);
}

inline uint32_t ComputeWorkerCount(
    const ProcessProfile &p,
    bool isHeavyDaemon,
    bool isWallpaperService)
{
    return hm_rust_compute_worker_count(p.flags, isHeavyDaemon, isWallpaperService);
}

} // namespace hm::probe
