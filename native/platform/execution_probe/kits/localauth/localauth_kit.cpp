#include "localauth_kit.h"
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {
PerGuestState<bool> gInstalled;
bool HookLACanEvaluatePolicy(void *, void *, int64_t, void **errorOut)
{
    GuestX18Guard guard;
    if (errorOut) {
        GuestSceneCalls calls;
        *errorOut = CreateGuestNSError(calls, "com.apple.LocalAuthentication", -6);
    }
    return false;
}
void HookLAEvaluatePolicy(void *, void *, int64_t, void *, void *reply)
{
    GuestX18Guard guard;
    if (reply) {
        GuestSceneCalls calls;
        void *err = CreateGuestNSError(calls, "com.apple.LocalAuthentication", -6);
        InvokeBlockBoolPtr(reply, false, err);
    }
}
}
void ResetLocalAuthKit() { gInstalled.eraseCurrent(); }
bool InstallLocalAuthKit(GuestSceneCalls &calls)
{
    if (gInstalled.current()) return false;
    void *cls = calls.getClass("LAContext");
    if (!cls) return false;
    SwizzleInstanceMethod(calls, cls, "canEvaluatePolicy:error:", reinterpret_cast<void *>(HookLACanEvaluatePolicy));
    SwizzleInstanceMethod(calls, cls, "evaluatePolicy:localizedReason:reply:", reinterpret_cast<void *>(HookLAEvaluatePolicy));
    gInstalled.current() = true;
    return true;
}
}
#endif
