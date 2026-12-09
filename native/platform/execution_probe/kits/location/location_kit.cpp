#include "location_kit.h"

#include <dlfcn.h>
#include <mutex>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

PerGuestState<bool> gInstalled;
std::once_flag gInitOnce;
using IsLocatingEnabledFn = int32_t (*)(bool *enabled);
IsLocatingEnabledFn gIsLocatingEnabled = nullptr;

void EnsureLoaded()
{
    std::call_once(gInitOnce, []() {
        if (void *h = dlopen("liblocation_ndk.so", RTLD_LAZY | RTLD_LOCAL)) {
            gIsLocatingEnabled = reinterpret_cast<IsLocatingEnabledFn>(
                dlsym(h, "OH_Location_IsLocatingEnabled"));
        }
    });
}

bool HookLocationServicesEnabled(void *, void *)
{
    GuestX18Guard guard;
    EnsureLoaded();
    bool enabled = false;
    if (gIsLocatingEnabled && gIsLocatingEnabled(&enabled) == 0) return enabled;
    return false;
}

int32_t HookLocationAuthStatus(void *, void *)
{
    GuestX18Guard guard;
    return 0; // kCLAuthorizationStatusNotDetermined
}

} // namespace

void ResetLocationKit() { gInstalled.eraseCurrent(); }

bool InstallLocationKit(GuestSceneCalls &calls)
{
    EnsureLoaded();
    if (gInstalled.current()) return false;
    void *cls = calls.getClass("CLLocationManager");
    if (!cls) return false;
    SwizzleClassMethod(calls, cls, "locationServicesEnabled", reinterpret_cast<void *>(HookLocationServicesEnabled));
    SwizzleClassMethod(calls, cls, "authorizationStatus", reinterpret_cast<void *>(HookLocationAuthStatus));
    SwizzleInstanceMethod(calls, cls, "authorizationStatus", reinterpret_cast<void *>(HookLocationAuthStatus));
    SwizzleInstanceMethod(calls, cls, "requestWhenInUseAuthorization", reinterpret_cast<void *>(HookNoopVoid));
    SwizzleInstanceMethod(calls, cls, "requestAlwaysAuthorization", reinterpret_cast<void *>(HookNoopVoid));
    SwizzleInstanceMethod(calls, cls, "startUpdatingLocation", reinterpret_cast<void *>(HookNoopVoid));
    SwizzleInstanceMethod(calls, cls, "stopUpdatingLocation", reinterpret_cast<void *>(HookNoopVoid));
    gInstalled.current() = true;
    return true;
}

} // namespace hm::probe::kits
#endif
