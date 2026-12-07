#include "localauth_kit.h"
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {
bool gInstalled = false;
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
void ResetLocalAuthKit() { gInstalled = false; }
bool InstallLocalAuthKit(GuestSceneCalls &calls)
{
    if (gInstalled) return false;
    void *cls = calls.getClass("LAContext");
    if (!cls) return false;
    SwizzleInstanceMethod(calls, cls, "canEvaluatePolicy:error:", reinterpret_cast<void *>(HookLACanEvaluatePolicy));
    SwizzleInstanceMethod(calls, cls, "evaluatePolicy:localizedReason:reply:", reinterpret_cast<void *>(HookLAEvaluatePolicy));
    gInstalled = true;
    return true;
}
}
#endif
