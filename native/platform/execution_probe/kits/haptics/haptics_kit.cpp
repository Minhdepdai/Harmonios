#include "haptics_kit.h"

#include <atomic>
#include <dlfcn.h>
#include <mutex>
#if defined(__OHOS__)
#include <sensors/vibrator.h>
#endif

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

PerGuestState<bool> gInstalled;
std::once_flag gInitOnce;
using VibratorPlayFn = int32_t (*)(int32_t duration,
#if defined(__OHOS__)
    Vibrator_Attribute attribute
#else
    uint64_t attribute
#endif
);
VibratorPlayFn gVibratorPlay = nullptr;

void EnsureLoaded()
{
    std::call_once(gInitOnce, []() {
        if (void *h = dlopen("libohvibrator.z.so", RTLD_LAZY | RTLD_LOCAL)) {
            gVibratorPlay = reinterpret_cast<VibratorPlayFn>(dlsym(h, "OH_Vibrator_PlayVibration"));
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
#if defined(__ANDROID__)
    (void)isNotification;
    gPendingAndroidHapticMs.store(durationMs, std::memory_order_release);
    return;
#endif
    EnsureLoaded();
    if (!gVibratorPlay) return;
#if defined(__OHOS__)
    Vibrator_Attribute attr {};
    attr.usage = isNotification ? VIBRATOR_USAGE_NOTIFICATION : VIBRATOR_USAGE_TOUCH;
    gVibratorPlay(durationMs, attr);
#else
    (void)isNotification;
#endif
}

void HookImpactOccurred(void *, void *) { GuestX18Guard guard; Vibrate(15, false); }
void HookImpactOccurredIntensity(void *, void *, double intensity)
{
    GuestX18Guard guard;
    Vibrate(intensity > 0.7 ? 25 : (intensity > 0.3 ? 15 : 8), false);
}
void HookNotificationOccurred(void *, void *, int64_t type)
{
    GuestX18Guard guard;
    Vibrate((type == 2) ? 40 : ((type == 1) ? 28 : 18), true);
}
void HookSelectionChanged(void *, void *) { GuestX18Guard guard; Vibrate(10, false); }
bool HookHapticStartAndReturnError(void *, void *, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) *errorOut = nullptr;
    return true;
}
void HookHapticCompletionSuccess(void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (completion) InvokeBlockVoidPtr(completion, nullptr);
}

} // namespace

void ResetHapticsKit() { gInstalled.eraseCurrent(); }

bool InstallHapticsKit(GuestSceneCalls &calls)
{
    EnsureLoaded();
    if (gInstalled.current()) return false;
    void *cls = calls.getClass("UIImpactFeedbackGenerator");
    if (!cls) return false;
    SwizzleInstanceMethod(calls, cls, "impactOccurred", reinterpret_cast<void *>(HookImpactOccurred));
    SwizzleInstanceMethod(calls, cls, "impactOccurredWithIntensity:", reinterpret_cast<void *>(HookImpactOccurredIntensity));
    SwizzleInstanceMethod(calls, cls, "prepare", reinterpret_cast<void *>(HookNoopVoid));
    if (void *nCls = calls.getClass("UINotificationFeedbackGenerator")) {
        SwizzleInstanceMethod(calls, nCls, "notificationOccurred:", reinterpret_cast<void *>(HookNotificationOccurred));
        SwizzleInstanceMethod(calls, nCls, "prepare", reinterpret_cast<void *>(HookNoopVoid));
    }
    if (void *sCls = calls.getClass("UISelectionFeedbackGenerator")) {
        SwizzleInstanceMethod(calls, sCls, "selectionChanged", reinterpret_cast<void *>(HookSelectionChanged));
        SwizzleInstanceMethod(calls, sCls, "prepare", reinterpret_cast<void *>(HookNoopVoid));
    }
    if (void *chCls = calls.getClass("CHHapticEngine")) {
        SwizzleInstanceMethod(calls, chCls, "startAndReturnError:", reinterpret_cast<void *>(HookHapticStartAndReturnError));
        SwizzleInstanceMethod(calls, chCls, "startWithCompletionHandler:", reinterpret_cast<void *>(HookHapticCompletionSuccess));
        SwizzleInstanceMethod(calls, chCls, "stopWithCompletionHandler:", reinterpret_cast<void *>(HookHapticCompletionSuccess));
    }
    gInstalled.current() = true;
    return true;
}

} // namespace hm::probe::kits
#endif
