#include "notifications_kit.h"

#include <dlfcn.h>
#include <mutex>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

PerGuestState<bool> gInstalled;
std::once_flag gInitOnce;
using IsNotificationEnabledFn = bool (*)();
IsNotificationEnabledFn gIsNotificationEnabled = nullptr;

void EnsureLoaded()
{
    std::call_once(gInitOnce, []() {
        if (void *h = dlopen("libohnotification.so", RTLD_LAZY | RTLD_LOCAL)) {
            gIsNotificationEnabled = reinterpret_cast<IsNotificationEnabledFn>(
                dlsym(h, "OH_Notification_IsNotificationEnabled"));
        }
    });
}

void HookUNRequestAuth(void *, void *, uint64_t, void *completion)
{
    GuestX18Guard guard;
    EnsureLoaded();
    const bool granted = gIsNotificationEnabled ? gIsNotificationEnabled() : true;
    if (completion) InvokeBlockBoolPtr(completion, granted, nullptr);
}
void HookUNAddRequest(void *, void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (completion) InvokeBlockVoidPtr(completion, nullptr);
}
void HookUNSetBadgeCount(void *, void *, int64_t, void *completion)
{
    GuestX18Guard guard;
    if (completion) InvokeBlockVoidPtr(completion, nullptr);
}
void HookUNGetEmptyList(void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    GuestSceneCalls calls;
    InvokeBlockVoidPtr(completion, CreateGuestEmptyArray(calls));
}

} // namespace

void ResetNotificationsKit() { gInstalled.eraseCurrent(); }

bool InstallNotificationsKit(GuestSceneCalls &calls)
{
    EnsureLoaded();
    if (gInstalled.current()) return false;
    void *cls = calls.getClass("UNUserNotificationCenter");
    if (!cls) return false;
    SwizzleInstanceMethod(calls, cls, "requestAuthorizationWithOptions:completionHandler:", reinterpret_cast<void *>(HookUNRequestAuth));
    SwizzleInstanceMethod(calls, cls, "addNotificationRequest:withCompletionHandler:", reinterpret_cast<void *>(HookUNAddRequest));
    SwizzleInstanceMethod(calls, cls, "setBadgeCount:withCompletionHandler:", reinterpret_cast<void *>(HookUNSetBadgeCount));
    SwizzleInstanceMethod(calls, cls, "getPendingNotificationRequestsWithCompletionHandler:", reinterpret_cast<void *>(HookUNGetEmptyList));
    SwizzleInstanceMethod(calls, cls, "getDeliveredNotificationsWithCompletionHandler:", reinterpret_cast<void *>(HookUNGetEmptyList));
    SwizzleInstanceMethod(calls, cls, "removePendingNotificationRequestsWithIdentifiers:", reinterpret_cast<void *>(HookNoopArg));
    SwizzleInstanceMethod(calls, cls, "removeAllPendingNotificationRequests", reinterpret_cast<void *>(HookNoopVoid));
    SwizzleInstanceMethod(calls, cls, "removeDeliveredNotificationsWithIdentifiers:", reinterpret_cast<void *>(HookNoopArg));
    SwizzleInstanceMethod(calls, cls, "removeAllDeliveredNotifications", reinterpret_cast<void *>(HookNoopVoid));
    gInstalled.current() = true;
    return true;
}

} // namespace hm::probe::kits
#endif
