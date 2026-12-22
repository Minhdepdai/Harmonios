#pragma once

#include <cstdint>
#include <string>

namespace hm::probe {

// Single source of truth for structural guest process classification and
// runtime policy flags. Computed once in VPM launch (`vpm_simulator.cpp`)
// and stored in `ExecutionSession::profileFlags` so `darwin_dispatch.cpp` and
// `scene_guard.cpp` never maintain diverging copies of process-name lists.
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
    kProfUserApp               = 1u << 14, // .app/ && !.appex/ && !SpringBoard
    kProfForegroundApp         = 1u << 15, // UserApp && !PosterBoard && !Spotlight
    kProfDasd                  = 1u << 16,
    kProfChronod               = 1u << 17,
    kProfLsdCore               = 1u << 18,
    kProfRadioDaemon           = 1u << 19,
    kProfBootCoreService       = 1u << 20, // Static boot-critical foreground dependency
    kProfNeedsMetalDevice      = 1u << 21,
    kProfNeedsGlassAndCorners  = 1u << 22,
    kProfDisableIconGlass      = 1u << 23,
    kProfIdleKitTrigger        = 1u << 24, // Trigger kit/Metal install on idle mach_msg
    kProfForegroundPriority    = 1u << 25,
};

struct ProcessProfile {
    uint32_t flags = kProfNone;

    bool has(ProcessProfileFlag f) const {
        return (flags & static_cast<uint32_t>(f)) != 0;
    }
};

inline bool ContainsAny(const std::string &haystack, const char *const *needles, size_t count) {
    if (haystack.empty()) return false;
    for (size_t i = 0; i < count; ++i) {
        if (haystack.find(needles[i]) != std::string::npos) return true;
    }
    return false;
}

inline ProcessProfile ClassifyProcess(
    const std::string &exe,
    const std::string &arg1 = std::string(),
    uint32_t pid = 0,
    bool isWallpaperPosterAppex = false,
    bool isControlCenter = false)
{
    static constexpr const char *kBootCoreExeSubstrs[] = {
        "/launchd",
        "SpringBoard",
        "backboardd",
        "runningboardd",
        "splashboard",
        "fontservicesd",
        "iconservicesagent",
        "calaccessd",
        "remindd",
        "/chronod",
        "WidgetRenderer_Default",
        "liveactivitiesd",
        "donotdisturbd",
        "coreauthd",
        "AppSSODaemon",
        "/profiled",
        "/dasd",
        "InputUI",
        "/TextInput/",
        "/pasted",
        "Spotlight.app/",
        "/assistantd",
        "com.apple.WebKit.",
        "WeatherWidget.appex/",
        "CalendarWidgetExtension.appex/",
    };
    static constexpr const char *kBootCoreArg1Substrs[] = {
        "runningboardd",
        "UIKitApplication:",
        "profiled",
        "InputUI",
        "TextInput",
        "pasteboard",
        "Spotlight",
        "assistantd",
        "splashboard",
        "fontservicesd",
        "iconservices",
        "calaccessd",
        "remindd",
        "com.apple.chronod",
        "WidgetRenderer",
        "liveactivitiesd",
        "donotdisturbd",
        "CoreAuthentication",
        "AppSSO",
        "com.apple.dasd",
        "assistivetouchd",
        "PosterBoard",
        "CollectionsPoster",
        "MercuryPoster",
        "InfographPoster",
        "PhotosPoster",
        "LoadingPoster",
        "NullPoster",
        "weather.widget",
        "WeatherWidget",
        "com.apple.WebKit.",
        "CalendarWidgetExtension",
    };

    uint32_t f = kProfNone;
    const bool hasAppBundle =
        exe.find(".app/") != std::string::npos &&
        exe.find(".appex/") == std::string::npos;

    if (pid == 1 || exe.find("/launchd") != std::string::npos) f |= kProfLaunchd;
    if (exe.find("xpcproxy") != std::string::npos) f |= kProfXpcProxy;
    if (exe.find("SpringBoard") != std::string::npos) f |= kProfSpringBoard;
    if (exe.find("backboardd") != std::string::npos) f |= kProfBackboard;
    if (exe.find("runningboardd") != std::string::npos) f |= kProfRunningboard;
    if (exe.find("iconservicesagent") != std::string::npos) f |= kProfIconServices;
    if (exe.find("com.apple.WebKit.") != std::string::npos) f |= kProfWebKitExt;
    if (exe.find("com.apple.WebKit.Networking") != std::string::npos) f |= kProfWebKitNetworking;
    if (exe.find("com.apple.WebKit.WebContent") != std::string::npos) f |= kProfWebKitWebContent;
    if (exe.find("PosterBoard") != std::string::npos) f |= kProfPosterBoard;
    if (isWallpaperPosterAppex) f |= kProfWallpaperPosterAppex;
    if (isControlCenter) f |= kProfControlCenter;
    if (exe.find("Spotlight.app/") != std::string::npos) f |= kProfSpotlight;
    if (exe.find("/dasd") != std::string::npos) f |= kProfDasd;
    if (exe.find("/chronod") != std::string::npos) f |= kProfChronod;

    if (exe.find("/lsd") != std::string::npos ||
        exe.find("coreservicesd") != std::string::npos ||
        exe.find("containermanagerd") != std::string::npos) {
        f |= kProfLsdCore;
    }
    if (exe == "/usr/sbin/wifid" ||
        exe == "/usr/sbin/bluetoothd" ||
        exe == "/usr/libexec/securityd") {
        f |= kProfRadioDaemon;
    }
    if (exe.find("WeatherWidget.appex/") != std::string::npos ||
        exe.find("/weatherd") != std::string::npos ||
        (f & kProfWebKitWebContent) != 0) {
        f |= kProfWeatherWidgetOrDaemon;
    }

    if (hasAppBundle && (f & kProfSpringBoard) == 0) {
        f |= kProfUserApp;
        if ((f & (kProfPosterBoard | kProfSpotlight)) == 0) {
            f |= kProfForegroundApp;
        }
    }

    const bool isBootCore =
        (pid == 1) ||
        isWallpaperPosterAppex ||
        hasAppBundle ||
        ContainsAny(exe, kBootCoreExeSubstrs, sizeof(kBootCoreExeSubstrs) / sizeof(kBootCoreExeSubstrs[0])) ||
        ContainsAny(arg1, kBootCoreArg1Substrs, sizeof(kBootCoreArg1Substrs) / sizeof(kBootCoreArg1Substrs[0]));
    if (isBootCore) {
        f |= kProfBootCoreService | kProfForegroundPriority;
    }

    if ((f & kProfIconServices) != 0) {
        f |= kProfDisableIconGlass;
    }
    if ((f & (kProfBackboard | kProfSpringBoard | kProfIconServices |
              kProfWallpaperPosterAppex | kProfControlCenter | kProfWebKitExt)) != 0 ||
        exe.find(".app/") != std::string::npos ||
        exe.find("SBRendererService") != std::string::npos ||
        exe.find("/weatherd") != std::string::npos) {
        f |= kProfNeedsMetalDevice;
    }
    if ((f & (kProfSpringBoard | kProfControlCenter)) != 0 ||
        exe.find(".app/") != std::string::npos) {
        f |= kProfNeedsGlassAndCorners;
    }
    if ((f & (kProfWebKitExt | kProfUserApp | kProfIconServices)) != 0) {
        f |= kProfIdleKitTrigger;
    }

    return ProcessProfile{f};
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
    if (p.has(kProfXpcProxy)) return 1;
    if (p.has(kProfSpringBoard) || p.has(kProfBackboard)) return 24;
    if (p.has(kProfLaunchd) || p.has(kProfChronod) || p.has(kProfDasd) ||
        p.has(kProfRunningboard) || p.has(kProfPosterBoard) || p.has(kProfRadioDaemon)) {
        return 16;
    }
    if (p.has(kProfForegroundApp) || p.has(kProfLsdCore) || p.has(kProfIconServices)) {
        return 12;
    }
    if (isHeavyDaemon || isWallpaperService) return 8;
    return 6;
}

} // namespace hm::probe
