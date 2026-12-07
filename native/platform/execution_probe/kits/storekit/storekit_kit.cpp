#include "storekit_kit.h"
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {
bool gInstalled = false;
}
void ResetStoreKit() { gInstalled = false; }
bool InstallStoreKit(GuestSceneCalls &calls)
{
    if (gInstalled) return false;
    void *cls = calls.getClass("SKPaymentQueue");
    if (!cls) return false;
    SwizzleClassMethod(calls, cls, "canMakePayments", reinterpret_cast<void *>(HookReturnFalse));
    if (void *revCls = calls.getClass("SKStoreReviewController")) {
        SwizzleClassMethod(calls, revCls, "requestReview", reinterpret_cast<void *>(HookNoopVoid));
        SwizzleClassMethod(calls, revCls, "requestReviewInScene:", reinterpret_cast<void *>(HookNoopArg));
    }
    gInstalled = true;
    return true;
}
}
#endif
