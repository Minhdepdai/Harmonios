#include "haptics_kit.h"

#include <algorithm>
#include <atomic>
#include <dlfcn.h>
#include <mutex>
#include <time.h>
#if defined(__OHOS__)
#include <sensors/vibrator.h>
#endif

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

PerGuestState<uint64_t> gInstalledPid;
std::once_flag gInitOnce;
using VibratorPlayFn = int32_t (*)(int32_t duration,
#if defined(__OHOS__)
    Vibrator_Attribute attribute
#else
    uint64_t attribute
#endif
);
using VibratorCancelFn = int32_t (*)();
VibratorPlayFn gVibratorPlay = nullptr;
VibratorCancelFn gVibratorCancel = nullptr;
std::atomic<int64_t> gLastVibrateNs {0};

int64_t MonotonicNowNs()
{
    struct timespec ts {};
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return static_cast<int64_t>(ts.tv_sec) * 1000000000LL + ts.tv_nsec;
}

void EnsureLoaded()
{
    std::call_once(gInitOnce, []() {
        if (void *h = dlopen("libohvibrator.z.so", RTLD_LAZY | RTLD_LOCAL)) {
            gVibratorPlay = reinterpret_cast<VibratorPlayFn>(dlsym(h, "OH_Vibrator_PlayVibration"));
            gVibratorCancel = reinterpret_cast<VibratorCancelFn>(dlsym(h, "OH_Vibrator_Cancel"));
        } else {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosHaptics",
                "Failed to dlopen libohvibrator.z.so: %{public}s", dlerror());
        }
    });
}

#if defined(__ANDROID__)
namespace {
std::atomic<int32_t> gPendingAndroidHapticMs {0};
}
extern "C" int32_t hm_haptics_poll_duration_ms()
{
    return gPendingAndroidHapticMs.exchange(0, std::memory_order_acq_rel);
}
#endif

void Vibrate(int32_t durationMs, bool isNotification)
{
    if (durationMs <= 0) return;
    durationMs = std::clamp(durationMs, 5, 200);

    // Rate-limit back-to-back haptic bursts within 12 ms so nested UIKit
    // feedback generators don't spam miscdevice IPC on the same frame.
    const int64_t nowNs = MonotonicNowNs();
    int64_t prevNs = gLastVibrateNs.load(std::memory_order_relaxed);
    if (nowNs - prevNs < 12000000LL) return;
    if (!gLastVibrateNs.compare_exchange_strong(prevNs, nowNs, std::memory_order_acq_rel)) {
        return;
    }

#if defined(__ANDROID__)
    (void)isNotification;
    gPendingAndroidHapticMs.store(durationMs, std::memory_order_release);
    return;
#endif
    EnsureLoaded();
    if (!gVibratorPlay) return;
#if defined(__OHOS__)
    Vibrator_Attribute attr {};
    attr.vibratorId = 0;
    attr.usage = isNotification ? VIBRATOR_USAGE_NOTIFICATION : VIBRATOR_USAGE_TOUCH;
    const int32_t rc = gVibratorPlay(durationMs, attr);
    if (rc != 0) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosHaptics",
            "OH_Vibrator_PlayVibration failed dur=%{public}dms usage=%{public}d rc=%{public}d",
            durationMs, static_cast<int>(attr.usage), rc);
    }
#else
    (void)isNotification;
#endif
}

void CancelVibration()
{
    EnsureLoaded();
    if (gVibratorCancel) {
        (void)gVibratorCancel();
    }
}

int32_t IntensityToMs(double intensity)
{
    if (intensity > 0.7) return 25;
    if (intensity > 0.3) return 15;
    return 8;
}

void HookImpactOccurred(void *, void *)
{
    GuestX18Guard guard;
    Vibrate(15, false);
}
void HookImpactOccurredAtLocation(void *, void *, double, double)
{
    GuestX18Guard guard;
    Vibrate(15, false);
}
void HookImpactOccurredIntensity(void *, void *, double intensity)
{
    GuestX18Guard guard;
    Vibrate(IntensityToMs(intensity), false);
}
void HookImpactOccurredIntensityAtLocation(void *, void *, double intensity, double, double)
{
    GuestX18Guard guard;
    Vibrate(IntensityToMs(intensity), false);
}
void HookNotificationOccurred(void *, void *, int64_t type)
{
    GuestX18Guard guard;
    Vibrate((type == 2) ? 40 : ((type == 1) ? 28 : 18), true);
}
void HookNotificationOccurredAtLocation(void *, void *, int64_t type, double, double)
{
    GuestX18Guard guard;
    Vibrate((type == 2) ? 40 : ((type == 1) ? 28 : 18), true);
}
void HookSelectionChanged(void *, void *)
{
    GuestX18Guard guard;
    Vibrate(10, false);
}
void HookSelectionChangedAtLocation(void *, void *, double, double)
{
    GuestX18Guard guard;
    Vibrate(10, false);
}
void HookCanvasAlignment(void *, void *, double, double)
{
    GuestX18Guard guard;
    Vibrate(12, false);
}
void HookCanvasPathCompleted(void *, void *, double, double)
{
    GuestX18Guard guard;
    Vibrate(15, false);
}
void HookPlayInternalFeedback(void *, void *, void *feedback)
{
    GuestX18Guard guard;
    if (!feedback) return;
    Vibrate(12, false);
}
void HookPlayInternalFeedbackAtLoc(void *, void *, void *feedback, double, double)
{
    GuestX18Guard guard;
    if (!feedback) return;
    Vibrate(12, false);
}
void HookPlayInternalFeedbackInterval(void *, void *, void *feedback, double, double *, bool, double, double)
{
    GuestX18Guard guard;
    if (!feedback) return;
    Vibrate(12, false);
}
bool HookHapticSupportsTrue(void *, void *)
{
    return true;
}
bool HookHapticStartAndReturnError(void *, void *, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}
void HookHapticStartCompletionSuccess(void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (completion) InvokeBlockVoidPtr(completion, nullptr);
}
void HookHapticStopCompletionSuccess(void *, void *, void *completion)
{
    GuestX18Guard guard;
    CancelVibration();
    if (completion) InvokeBlockVoidPtr(completion, nullptr);
}
bool HookHapticPlayPatternObj(void *, void *, void *, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    Vibrate(18, false);
    return true;
}
bool HookHapticPlayerStartAtTime(void *, void *, double, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    Vibrate(15, false);
    return true;
}
bool HookHapticPlayerStopAtTime(void *, void *, double, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    CancelVibration();
    return true;
}

} // namespace

void ResetHapticsKit() { gInstalledPid.eraseCurrent(); }

bool InstallHapticsKit(GuestSceneCalls &calls)
{
    EnsureLoaded();
    const uint64_t logicalPid = CurrentSession().logicalPid ? CurrentSession().logicalPid : 1;
    uint64_t &installedPid = gInstalledPid.current();
    if (installedPid == logicalPid) return false;

    int hooked = 0;
    auto swizzle = [&](void *cls, const char *sel, void *imp) {
        if (SwizzleInstanceMethod(calls, cls, sel, imp) != nullptr) {
            ++hooked;
        }
    };

    if (void *cls = calls.getClass("UIImpactFeedbackGenerator")) {
        swizzle(cls, "impactOccurred", reinterpret_cast<void *>(HookImpactOccurred));
        swizzle(cls, "impactOccurredAtLocation:", reinterpret_cast<void *>(HookImpactOccurredAtLocation));
        swizzle(cls, "impactOccurredWithIntensity:", reinterpret_cast<void *>(HookImpactOccurredIntensity));
        swizzle(cls, "impactOccurredWithIntensity:atLocation:", reinterpret_cast<void *>(HookImpactOccurredIntensityAtLocation));
        swizzle(cls, "_impactOccurredWithIntensity:", reinterpret_cast<void *>(HookImpactOccurredIntensity));
        swizzle(cls, "_impactOccurredWithIntensity:atLocation:", reinterpret_cast<void *>(HookImpactOccurredIntensityAtLocation));
        swizzle(cls, "prepare", reinterpret_cast<void *>(HookNoopVoid));
    }
    if (void *nCls = calls.getClass("UINotificationFeedbackGenerator")) {
        swizzle(nCls, "notificationOccurred:", reinterpret_cast<void *>(HookNotificationOccurred));
        swizzle(nCls, "notificationOccurred:atLocation:", reinterpret_cast<void *>(HookNotificationOccurredAtLocation));
        swizzle(nCls, "prepare", reinterpret_cast<void *>(HookNoopVoid));
    }
    if (void *sCls = calls.getClass("UISelectionFeedbackGenerator")) {
        swizzle(sCls, "selectionChanged", reinterpret_cast<void *>(HookSelectionChanged));
        swizzle(sCls, "selectionChangedAtLocation:", reinterpret_cast<void *>(HookSelectionChangedAtLocation));
        swizzle(sCls, "prepare", reinterpret_cast<void *>(HookNoopVoid));
    }
    if (void *cCls = calls.getClass("UICanvasFeedbackGenerator")) {
        swizzle(cCls, "alignmentOccurredAtLocation:", reinterpret_cast<void *>(HookCanvasAlignment));
        swizzle(cCls, "pathCompletedAtLocation:", reinterpret_cast<void *>(HookCanvasPathCompleted));
    }
    if (void *fgCls = calls.getClass("UIFeedbackGenerator")) {
        // Covers internal UIKit controls (UISwitch, UIPickerView, UIContextMenuInteraction,
        // SpringBoard long-press / Control Center _UIStatesFeedbackGenerator) that bypass
        // public UIImpactFeedbackGenerator.impactOccurred.
        swizzle(fgCls, "_playFeedback:", reinterpret_cast<void *>(HookPlayInternalFeedback));
        swizzle(fgCls, "_playFeedback:atLocation:", reinterpret_cast<void *>(HookPlayInternalFeedbackAtLoc));
        swizzle(fgCls, "_playFeedback:withMinimumIntervalPassed:since:prefersRegularPace:atLocation:",
            reinterpret_cast<void *>(HookPlayInternalFeedbackInterval));
    }
    if (void *chCls = calls.getClass("CHHapticEngine")) {
        swizzle(chCls, "startAndReturnError:", reinterpret_cast<void *>(HookHapticStartAndReturnError));
        swizzle(chCls, "startWithCompletionHandler:", reinterpret_cast<void *>(HookHapticStartCompletionSuccess));
        swizzle(chCls, "stopWithCompletionHandler:", reinterpret_cast<void *>(HookHapticStopCompletionSuccess));
        swizzle(chCls, "playPatternFromURL:error:", reinterpret_cast<void *>(HookHapticPlayPatternObj));
        swizzle(chCls, "playPatternFromData:error:", reinterpret_cast<void *>(HookHapticPlayPatternObj));
    }
    if (void *capCls = calls.getClass("CHDefaultHapticDeviceCapability")) {
        swizzle(capCls, "supportsHaptics", reinterpret_cast<void *>(HookHapticSupportsTrue));
    }
    for (const char *playerClsName : {"PatternPlayer", "AdvancedPatternPlayer"}) {
        if (void *pCls = calls.getClass(playerClsName)) {
            swizzle(pCls, "startAtTime:error:", reinterpret_cast<void *>(HookHapticPlayerStartAtTime));
            swizzle(pCls, "stopAtTime:error:", reinterpret_cast<void *>(HookHapticPlayerStopAtTime));
        }
    }

    if (hooked == 0) return false;
    installedPid = logicalPid;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosHaptics",
        "Installed HapticsKit hooks=%{public}d for pid=%{public}llu",
        hooked, static_cast<unsigned long long>(logicalPid));
    return true;
}

} // namespace hm::probe::kits
#endif
