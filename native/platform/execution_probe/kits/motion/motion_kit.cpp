#include "motion_kit.h"

#include <dlfcn.h>
#include <mutex>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

PerGuestState<bool> gUiMotionInstalled;
PerGuestState<bool> gCoreMotionInstalled;

bool HookMotionAvailable(void *, void *)
{
    GuestX18Guard guard;
    // Motion callbacks are not yet streamed from OH_Sensor into CoreMotion
    // structs. Report unavailable so UIKit (_UIMotionEffectEngine) and apps do
    // not enter unbridged CoreMotion paths (e.g. CLDeviceMotionDispatcher on a
    // private worker thread, which dereferences a null IOHID dispatcher while
    // holding its os_unfair_lock and deadlocks the main thread on __ulock_wait).
    return false;
}

void HookMotionStartUpdatesToQueue(void *, void *, void *, void *) { GuestX18Guard guard; }
void HookMotionStartWithRefFrame(void *, void *, uint64_t) { GuestX18Guard guard; }
void HookMotionStartWithRefFrameQueue(void *, void *, uint64_t, void *, void *) { GuestX18Guard guard; }
void HookMotionSetCallback(void *, void *, void *, void *, double, bool) { GuestX18Guard guard; }

} // namespace

void ResetMotionKit()
{
    gUiMotionInstalled.eraseCurrent();
    gCoreMotionInstalled.eraseCurrent();
}

bool InstallMotionKit(GuestSceneCalls &calls)
{
    bool installedAny = false;
    // UIKitCore lazy-dlopens CoreMotion inside _UIMotionEffectEngine before the
    // first scene paint. Disable UIKit motion effects at early-hook time (while
    // UIKitCore is already loaded) so _UIMotionEffectEngine neither spawns the
    // crashing CoreMotion sensor thread nor runs an idle 120Hz CADisplayLink.
    if (!gUiMotionInstalled.current()) {
        void *engCls = calls.getClass("_UIMotionEffectEngine");
        void *viewCls = calls.getClass("UIView");
        if (engCls || viewCls) {
            if (engCls) {
                SwizzleClassMethod(calls, engCls, "_motionEffectsSupported", reinterpret_cast<void *>(HookMotionAvailable));
                SwizzleClassMethod(calls, engCls, "_motionEffectsEnabled", reinterpret_cast<void *>(HookMotionAvailable));
                SwizzleInstanceMethod(calls, engCls, "_shouldGenerateUpdates", reinterpret_cast<void *>(HookMotionAvailable));
                SwizzleInstanceMethod(calls, engCls, "_startGeneratingUpdates", reinterpret_cast<void *>(HookNoopVoid));
            }
            if (viewCls) {
                SwizzleClassMethod(calls, viewCls, "_motionEffectsSupported", reinterpret_cast<void *>(HookMotionAvailable));
                SwizzleClassMethod(calls, viewCls, "_motionEffectsEnabled", reinterpret_cast<void *>(HookMotionAvailable));
            }
            gUiMotionInstalled.current() = true;
            installedAny = true;
        }
    }
    if (!gCoreMotionInstalled.current()) {
        if (void *cls = calls.getClass("CMMotionManager")) {
            SwizzleInstanceMethod(calls, cls, "isAccelerometerAvailable", reinterpret_cast<void *>(HookMotionAvailable));
            SwizzleInstanceMethod(calls, cls, "isGyroAvailable", reinterpret_cast<void *>(HookMotionAvailable));
            SwizzleInstanceMethod(calls, cls, "isDeviceMotionAvailable", reinterpret_cast<void *>(HookMotionAvailable));
            SwizzleInstanceMethod(calls, cls, "isDeviceMotionAvailableNoSim", reinterpret_cast<void *>(HookMotionAvailable));
            SwizzleInstanceMethod(calls, cls, "isDeviceMotionLiteAvailable", reinterpret_cast<void *>(HookMotionAvailable));
            SwizzleInstanceMethod(calls, cls, "isDisplayGravityAvailable", reinterpret_cast<void *>(HookMotionAvailable));
            SwizzleInstanceMethod(calls, cls, "isPredictedDeviceMotionAvailable", reinterpret_cast<void *>(HookMotionAvailable));
            SwizzleInstanceMethod(calls, cls, "isMagnetometerAvailable", reinterpret_cast<void *>(HookMotionAvailable));
            SwizzleInstanceMethod(calls, cls, "isAmbientPressureAvailable", reinterpret_cast<void *>(HookMotionAvailable));
            SwizzleInstanceMethod(calls, cls, "startAccelerometerUpdates", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, cls, "startAccelerometerUpdatesToQueue:withHandler:", reinterpret_cast<void *>(HookMotionStartUpdatesToQueue));
            SwizzleInstanceMethod(calls, cls, "startGyroUpdates", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, cls, "startGyroUpdatesToQueue:withHandler:", reinterpret_cast<void *>(HookMotionStartUpdatesToQueue));
            SwizzleInstanceMethod(calls, cls, "startMagnetometerUpdates", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, cls, "startMagnetometerUpdatesToQueue:withHandler:", reinterpret_cast<void *>(HookMotionStartUpdatesToQueue));
            SwizzleInstanceMethod(calls, cls, "startDeviceMotionUpdates", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, cls, "startDeviceMotionUpdatesNoSim", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, cls, "startDeviceMotionUpdatesToQueue:withHandler:", reinterpret_cast<void *>(HookMotionStartUpdatesToQueue));
            SwizzleInstanceMethod(calls, cls, "startDeviceMotionUpdatesNoSimToQueue:withHandler:", reinterpret_cast<void *>(HookMotionStartUpdatesToQueue));
            SwizzleInstanceMethod(calls, cls, "startDeviceMotionUpdatesUsingReferenceFrame:", reinterpret_cast<void *>(HookMotionStartWithRefFrame));
            SwizzleInstanceMethod(calls, cls, "startDeviceMotionUpdatesNoSimUsingReferenceFrame:", reinterpret_cast<void *>(HookMotionStartWithRefFrame));
            SwizzleInstanceMethod(calls, cls, "startDeviceMotionUpdatesUsingReferenceFrame:toQueue:withHandler:", reinterpret_cast<void *>(HookMotionStartWithRefFrameQueue));
            SwizzleInstanceMethod(calls, cls, "startDeviceMotionUpdatesNoSimUsingReferenceFrame:toQueue:withHandler:", reinterpret_cast<void *>(HookMotionStartWithRefFrameQueue));
            SwizzleInstanceMethod(calls, cls, "startDeviceMotionUpdatesPrivateUsingReferenceFrame:toQueue:withHandler:", reinterpret_cast<void *>(HookMotionStartWithRefFrameQueue));
            SwizzleInstanceMethod(calls, cls, "setDeviceMotionCallback:info:interval:fsync:", reinterpret_cast<void *>(HookMotionSetCallback));
            SwizzleInstanceMethod(calls, cls, "stopAccelerometerUpdates", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, cls, "stopGyroUpdates", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, cls, "stopMagnetometerUpdates", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, cls, "stopDeviceMotionUpdates", reinterpret_cast<void *>(HookNoopVoid));
            SwizzleInstanceMethod(calls, cls, "stopDeviceMotionUpdatesPrivate", reinterpret_cast<void *>(HookNoopVoid));
            gCoreMotionInstalled.current() = true;
            installedAny = true;
        }
    }
    return installedAny;
}

} // namespace hm::probe::kits
#endif
