#include "photos_kit.h"
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {
PerGuestState<bool> gInstalled;
int64_t HookPHAuthStatus(void *, void *) { GuestX18Guard guard; return 2; }
int64_t HookPHAuthStatusForLevel(void *, void *, int64_t) { GuestX18Guard guard; return 2; }
void HookPHRequestAuth(void *, void *, void *handler) { GuestX18Guard guard; if (handler) InvokeBlockInt64(handler, 2); }
void HookPHRequestAuthForLevel(void *, void *, int64_t, void *handler) { GuestX18Guard guard; if (handler) InvokeBlockInt64(handler, 2); }
}
void ResetPhotosKit() { gInstalled.eraseCurrent(); }
bool InstallPhotosKit(GuestSceneCalls &calls)
{
    if (gInstalled.current()) return false;
    void *cls = calls.getClass("PHPhotoLibrary");
    if (!cls) return false;
    SwizzleClassMethod(calls, cls, "authorizationStatus", reinterpret_cast<void *>(HookPHAuthStatus));
    SwizzleClassMethod(calls, cls, "authorizationStatusForAccessLevel:", reinterpret_cast<void *>(HookPHAuthStatusForLevel));
    SwizzleClassMethod(calls, cls, "requestAuthorization:", reinterpret_cast<void *>(HookPHRequestAuth));
    SwizzleClassMethod(calls, cls, "requestAuthorizationForAccessLevel:handler:", reinterpret_cast<void *>(HookPHRequestAuthForLevel));
    gInstalled.current() = true;
    return true;
}
}
#endif
