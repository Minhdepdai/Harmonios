#include "motion_kit.h"

#include <dlfcn.h>
#include <mutex>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

PerGuestState<bool> gInstalled;
std::once_flag gInitOnce;
using SensorGetInfosFn = int32_t (*)(void **infos, uint32_t *count);
SensorGetInfosFn gSensorGetInfos = nullptr;
bool gSensorsProbed = false;
bool gHasAnySensor = false;

void EnsureLoaded()
{
    std::call_once(gInitOnce, []() {
        if (void *h = dlopen("libohsensor.so", RTLD_LAZY | RTLD_LOCAL)) {
            gSensorGetInfos = reinterpret_cast<SensorGetInfosFn>(dlsym(h, "OH_Sensor_GetInfos"));
        }
    });
}

bool HookMotionAvailable(void *, void *)
{
    GuestX18Guard guard;
    EnsureLoaded();
    if (!gSensorsProbed) {
        gSensorsProbed = true;
        if (gSensorGetInfos) {
            uint32_t count = 0;
            if (gSensorGetInfos(nullptr, &count) == 0 && count > 0) gHasAnySensor = true;
        }
    }
    return gHasAnySensor;
}

void HookMotionStartUpdatesToQueue(void *, void *, void *, void *) { GuestX18Guard guard; }

} // namespace

void ResetMotionKit() { gInstalled.eraseCurrent(); }

bool InstallMotionKit(GuestSceneCalls &calls)
{
    EnsureLoaded();
    if (gInstalled.current()) return false;
    void *cls = calls.getClass("CMMotionManager");
    if (!cls) return false;
    SwizzleInstanceMethod(calls, cls, "isAccelerometerAvailable", reinterpret_cast<void *>(HookMotionAvailable));
    SwizzleInstanceMethod(calls, cls, "isGyroAvailable", reinterpret_cast<void *>(HookMotionAvailable));
    SwizzleInstanceMethod(calls, cls, "isDeviceMotionAvailable", reinterpret_cast<void *>(HookMotionAvailable));
    SwizzleInstanceMethod(calls, cls, "isMagnetometerAvailable", reinterpret_cast<void *>(HookMotionAvailable));
    SwizzleInstanceMethod(calls, cls, "startAccelerometerUpdatesToQueue:withHandler:", reinterpret_cast<void *>(HookMotionStartUpdatesToQueue));
    SwizzleInstanceMethod(calls, cls, "startGyroUpdatesToQueue:withHandler:", reinterpret_cast<void *>(HookMotionStartUpdatesToQueue));
    SwizzleInstanceMethod(calls, cls, "startDeviceMotionUpdatesToQueue:withHandler:", reinterpret_cast<void *>(HookMotionStartUpdatesToQueue));
    SwizzleInstanceMethod(calls, cls, "stopAccelerometerUpdates", reinterpret_cast<void *>(HookNoopVoid));
    SwizzleInstanceMethod(calls, cls, "stopGyroUpdates", reinterpret_cast<void *>(HookNoopVoid));
    SwizzleInstanceMethod(calls, cls, "stopDeviceMotionUpdates", reinterpret_cast<void *>(HookNoopVoid));
    gInstalled.current() = true;
    return true;
}

} // namespace hm::probe::kits
#endif
