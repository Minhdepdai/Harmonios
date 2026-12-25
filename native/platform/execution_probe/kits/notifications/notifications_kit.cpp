#include "notifications_kit.h"

#include <algorithm>
#include <atomic>
#include <cstdio>
#include <cstring>
#include <deque>
#include <dlfcn.h>
#include <mutex>
#include <string>
#include <unordered_set>
#include <vector>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

struct NotificationsGuestState {
    bool installed = false;
    void *currentCenterObj = nullptr; // retained standalone UNUserNotificationCenter
    void *settingsClass = nullptr;
    void *cachedCategories = nullptr; // retained NSSet*
    std::vector<void *> pendingRequests; // retained UNNotificationRequest*
};

struct PendingNotificationPublish {
    uint64_t requestId = 0;
    uint64_t handle = 0;
    std::string identifier;
    std::string title;
    std::string subtitle;
    std::string body;
    int64_t badge = -1;
    double delaySeconds = 0.0;
    bool repeats = false;
};

PerGuestState<NotificationsGuestState> gNotifGuest;
std::mutex gNotifMutex;
std::deque<PendingNotificationPublish> gPendingPublishRequests;
std::atomic<uint64_t> gNextNotifPublishId {1};
std::once_flag gInitOnce;
using IsNotificationEnabledFn = bool (*)();
IsNotificationEnabledFn gIsNotificationEnabled = nullptr;

std::string EscapeNotifJson(const std::string &in)
{
    std::string out;
    out.reserve(in.size() + 8);
    for (unsigned char c : in) {
        if (c == '\\') out += "\\\\";
        else if (c == '"') out += "\\\"";
        else if (c == '\n') out += "\\n";
        else if (c == '\r') out += "\\r";
        else if (c == '\t') out += "\\t";
        else if (c < 0x20) continue;
        else out.push_back(static_cast<char>(c));
    }
    return out;
}

const char kUNDelegateAssocKey = 0;

bool IsStandaloneNotificationsMode()
{
    return !CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire);
}

void EnsureLoaded()
{
    std::call_once(gInitOnce, []() {
        if (void *h = dlopen("libohnotification.so", RTLD_LAZY | RTLD_LOCAL)) {
            gIsNotificationEnabled = reinterpret_cast<IsNotificationEnabledFn>(
                dlsym(h, "OH_Notification_IsNotificationEnabled"));
        }
    });
}

void *NotifInitNSObject(GuestSceneCalls &calls, void *obj)
{
    if (!obj) return nullptr;
    if (void *nsObj = calls.getClass("NSObject")) {
        using GetMethodFn = void *(*)(void *, void *);
        using GetImpFn = void *(*)(void *);
        const auto getMethod = reinterpret_cast<GetMethodFn>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
        const auto getImp = reinterpret_cast<GetImpFn>(GuestObjcRuntimeSymbol("_method_getImplementation"));
        if (getMethod && getImp) {
            void *sel = calls.selector("init");
            if (void *m = getMethod(nsObj, sel)) {
                if (void *imp = getImp(m)) {
                    using InitFn = void *(*)(void *, void *);
                    SyncCurrentGuestX18();
                    return reinterpret_cast<InitFn>(imp)(obj, sel);
                }
            }
        }
    }
    return obj;
}

void *NotifGetAssoc(void *obj, const void *key)
{
    if (!obj) return nullptr;
    using GetFn = void *(*)(void *, const void *);
    static thread_local GetFn fn = nullptr;
    if (!fn) {
        using DlsymFn = void *(*)(void *, const char *);
        auto dlsymFn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"));
        if (dlsymFn) {
            SyncCurrentGuestX18();
            fn = reinterpret_cast<GetFn>(dlsymFn(reinterpret_cast<void *>(static_cast<intptr_t>(-2)),
                "objc_getAssociatedObject"));
        }
    }
    if (!fn) return nullptr;
    SyncCurrentGuestX18();
    return fn(obj, key);
}

void NotifSetAssoc(void *obj, const void *key, void *val, uintptr_t policy)
{
    if (!obj) return;
    using SetFn = void (*)(void *, const void *, void *, uintptr_t);
    static thread_local SetFn fn = nullptr;
    if (!fn) {
        using DlsymFn = void *(*)(void *, const char *);
        auto dlsymFn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"));
        if (dlsymFn) {
            SyncCurrentGuestX18();
            fn = reinterpret_cast<SetFn>(dlsymFn(reinterpret_cast<void *>(static_cast<intptr_t>(-2)),
                "objc_setAssociatedObject"));
        }
    }
    if (!fn) return;
    SyncCurrentGuestX18();
    fn(obj, key, val, policy);
}

// ---- Standalone UNNotificationSettings subclass ----

int64_t HookUNSettingsAuthStatus(void *, void *)
{
    GuestX18Guard guard;
    EnsureLoaded();
    const bool enabled = gIsNotificationEnabled ? gIsNotificationEnabled() : true;
    return enabled ? 2 /* UNAuthorizationStatusAuthorized */ : 1 /* UNAuthorizationStatusDenied */;
}
int64_t HookUNSettingsEnabled(void *, void *) { GuestX18Guard guard; return 2; /* UNNotificationSettingEnabled */ }
int64_t HookUNSettingsDisabled(void *, void *) { GuestX18Guard guard; return 1; /* UNNotificationSettingDisabled */ }
int64_t HookUNSettingsNotSupported(void *, void *) { GuestX18Guard guard; return 0; /* UNNotificationSettingNotSupported */ }
int64_t HookUNSettingsAlertStyleBanner(void *, void *) { GuestX18Guard guard; return 1; /* UNAlertStyleBanner */ }
int64_t HookUNSettingsShowPreviewsAlways(void *, void *) { GuestX18Guard guard; return 0; /* UNShowPreviewsSettingAlways */ }
bool HookUNSettingsFalse(void *, void *) { GuestX18Guard guard; return false; }

void *EnsureNotificationSettingsClass(GuestSceneCalls &calls)
{
    auto &ng = gNotifGuest.current();
    if (ng.settingsClass) return ng.settingsClass;
    if (void *existing = calls.getClass("HMStandaloneNotificationSettings")) {
        ng.settingsClass = existing;
        return existing;
    }
    using AllocClsFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegClsFn = void (*)(void *);
    const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    if (!allocCls || !addMethod || !regCls) return nullptr;
    void *superCls = calls.getClass("UNNotificationSettings");
    if (!superCls) superCls = calls.getClass("NSObject");
    if (!superCls) return nullptr;
    SyncCurrentGuestX18();
    void *cls = allocCls(superCls, "HMStandaloneNotificationSettings", 0);
    if (!cls) return nullptr;
    addMethod(cls, calls.selector("authorizationStatus"), reinterpret_cast<void *>(&HookUNSettingsAuthStatus), "q@:");
    addMethod(cls, calls.selector("soundSetting"), reinterpret_cast<void *>(&HookUNSettingsEnabled), "q@:");
    addMethod(cls, calls.selector("badgeSetting"), reinterpret_cast<void *>(&HookUNSettingsEnabled), "q@:");
    addMethod(cls, calls.selector("alertSetting"), reinterpret_cast<void *>(&HookUNSettingsEnabled), "q@:");
    addMethod(cls, calls.selector("notificationCenterSetting"), reinterpret_cast<void *>(&HookUNSettingsEnabled), "q@:");
    addMethod(cls, calls.selector("lockScreenSetting"), reinterpret_cast<void *>(&HookUNSettingsEnabled), "q@:");
    addMethod(cls, calls.selector("carPlaySetting"), reinterpret_cast<void *>(&HookUNSettingsNotSupported), "q@:");
    addMethod(cls, calls.selector("alertStyle"), reinterpret_cast<void *>(&HookUNSettingsAlertStyleBanner), "q@:");
    addMethod(cls, calls.selector("showPreviewsSetting"), reinterpret_cast<void *>(&HookUNSettingsShowPreviewsAlways), "q@:");
    addMethod(cls, calls.selector("criticalAlertSetting"), reinterpret_cast<void *>(&HookUNSettingsNotSupported), "q@:");
    addMethod(cls, calls.selector("providesAppNotificationSettings"), reinterpret_cast<void *>(&HookUNSettingsFalse), "B@:");
    addMethod(cls, calls.selector("announcementSetting"), reinterpret_cast<void *>(&HookUNSettingsNotSupported), "q@:");
    addMethod(cls, calls.selector("timeSensitiveSetting"), reinterpret_cast<void *>(&HookUNSettingsEnabled), "q@:");
    addMethod(cls, calls.selector("scheduledDeliverySetting"), reinterpret_cast<void *>(&HookUNSettingsDisabled), "q@:");
    addMethod(cls, calls.selector("directMessagesSetting"), reinterpret_cast<void *>(&HookUNSettingsEnabled), "q@:");
    regCls(cls);
    ng.settingsClass = cls;
    return cls;
}

void *HookUNCurrentNotificationCenter(void *cls, void *)
{
    GuestX18Guard guard;
    auto &ng = gNotifGuest.current();
    if (ng.currentCenterObj) return ng.currentCenterObj;
    GuestSceneCalls calls;
    void *obj = NotifInitNSObject(calls, calls.callObject(cls, "alloc"));
    if (obj) ng.currentCenterObj = obj; // +1 retained singleton
    return obj;
}

void *HookUNGetDelegate(void *self, void *)
{
    GuestX18Guard guard;
    return NotifGetAssoc(self, &kUNDelegateAssocKey);
}

void HookUNSetDelegate(void *self, void *, void *del)
{
    GuestX18Guard guard;
    NotifSetAssoc(self, &kUNDelegateAssocKey, del, 0 /* OBJC_ASSOCIATION_ASSIGN */);
}

bool HookUNSupportsContentExtensions(void *, void *)
{
    GuestX18Guard guard;
    return false;
}

void HookUNRequestAuth(void *, void *, uint64_t, void *completion)
{
    GuestX18Guard guard;
    EnsureLoaded();
    const bool granted = gIsNotificationEnabled ? gIsNotificationEnabled() : true;
    if (completion) InvokeBlockBoolPtr(completion, granted, nullptr);
}

void HookUNGetNotificationSettings(void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    GuestSceneCalls calls;
    void *settingsCls = EnsureNotificationSettingsClass(calls);
    void *settings = settingsCls ? NotifInitNSObject(calls, calls.callObject(settingsCls, "alloc")) : nullptr;
    if (settings) calls.callObject(settings, "autorelease");
    InvokeBlockVoidPtr(completion, settings);
}

void HookUNAddRequest(void *, void *, void *request, void *completion)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    if (request) {
        std::string reqId;
        if (calls.lookup(request, "identifier")) {
            reqId = GuestStringToUtf8(calls, calls.callObject(request, "identifier"));
        }
        std::string title;
        std::string subtitle;
        std::string body;
        int64_t badge = -1;
        double delaySeconds = 0.0;
        bool repeats = false;
        if (calls.lookup(request, "content")) {
            if (void *content = calls.callObject(request, "content")) {
                if (calls.lookup(content, "title")) {
                    title = GuestStringToUtf8(calls, calls.callObject(content, "title"));
                }
                if (calls.lookup(content, "subtitle")) {
                    subtitle = GuestStringToUtf8(calls, calls.callObject(content, "subtitle"));
                }
                if (calls.lookup(content, "body")) {
                    body = GuestStringToUtf8(calls, calls.callObject(content, "body"));
                }
                if (calls.lookup(content, "badge")) {
                    if (void *badgeObj = calls.callObject(content, "badge")) {
                        if (void *imp = calls.lookup(badgeObj, "longLongValue")) {
                            using I64Fn = int64_t (*)(void *, void *);
                            SyncCurrentGuestX18();
                            badge = reinterpret_cast<I64Fn>(imp)(badgeObj, calls.selector("longLongValue"));
                        }
                    }
                }
            }
        }
        if (calls.lookup(request, "trigger")) {
            if (void *trigger = calls.callObject(request, "trigger")) {
                if (void *imp = calls.lookup(trigger, "timeInterval")) {
                    using DblFn = double (*)(void *, void *);
                    SyncCurrentGuestX18();
                    const double iv = reinterpret_cast<DblFn>(imp)(trigger, calls.selector("timeInterval"));
                    if (iv > 0.0 && iv < 86400.0 * 365.0) delaySeconds = iv;
                }
                if (void *imp = calls.lookup(trigger, "repeats")) {
                    using BoolFn = bool (*)(void *, void *);
                    SyncCurrentGuestX18();
                    repeats = reinterpret_cast<BoolFn>(imp)(trigger, calls.selector("repeats"));
                }
            }
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosNotif",
            "UNUserNotificationCenter.addNotificationRequest id=%{public}s title=%{public}s bodyLen=%{public}zu",
            reqId.c_str(), title.c_str(), body.size());

        calls.callObject(request, "retain");
        std::lock_guard<std::mutex> lock(gNotifMutex);
        auto &pending = gNotifGuest.current().pendingRequests;
        // Replace existing request with same identifier (matching iOS semantics)
        for (auto it = pending.begin(); it != pending.end(); ) {
            bool same = false;
            if (!reqId.empty() && *it && calls.lookup(*it, "identifier")) {
                same = (GuestStringToUtf8(calls, calls.callObject(*it, "identifier")) == reqId);
            }
            if (same) {
                calls.callObject(*it, "release");
                it = pending.erase(it);
            } else {
                ++it;
            }
        }
        if (pending.size() < 128) {
            pending.push_back(request);
        } else {
            calls.callObject(request, "release");
        }
        if (IsStandaloneNotificationsMode()) {
            PendingNotificationPublish pub;
            pub.requestId = gNextNotifPublishId.fetch_add(1, std::memory_order_relaxed);
            pub.handle = CurrentSession().logicalPid;
            pub.identifier = reqId;
            pub.title = title;
            pub.subtitle = subtitle;
            pub.body = body;
            pub.badge = badge;
            pub.delaySeconds = delaySeconds;
            pub.repeats = repeats;
            if (gPendingPublishRequests.size() >= 128) {
                gPendingPublishRequests.pop_front();
            }
            gPendingPublishRequests.push_back(std::move(pub));
        }
    }
    if (completion) InvokeBlockVoidPtr(completion, nullptr);
}

void HookUNSetBadgeCount(void *, void *, int64_t, void *completion)
{
    GuestX18Guard guard;
    if (completion) InvokeBlockVoidPtr(completion, nullptr);
}

void HookUNGetPendingRequests(void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    GuestSceneCalls calls;
    void *mutArrCls = calls.getClass("NSMutableArray");
    void *arr = mutArrCls ? calls.callObject(mutArrCls, "array") : CreateGuestEmptyArray(calls);
    if (arr) {
        std::lock_guard<std::mutex> lock(gNotifMutex);
        for (void *req : gNotifGuest.current().pendingRequests) {
            if (req) calls.callObjects(arr, "addObject:", req);
        }
    }
    InvokeBlockVoidPtr(completion, arr);
}

void HookUNGetEmptyList(void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    GuestSceneCalls calls;
    InvokeBlockVoidPtr(completion, CreateGuestEmptyArray(calls));
}

void HookUNRemovePendingWithIds(void *, void *, void *idsArr)
{
    GuestX18Guard guard;
    if (!idsArr) return;
    GuestSceneCalls calls;
    std::unordered_set<std::string> toRemove;
    const uint64_t count = calls.callCount(idsArr, "count");
    for (uint64_t i = 0; i < count; ++i) {
        void *s = calls.callObjects(idsArr, "objectAtIndex:", reinterpret_cast<void *>(i));
        std::string id = GuestStringToUtf8(calls, s);
        if (!id.empty()) toRemove.insert(std::move(id));
    }
    if (toRemove.empty()) return;
    std::lock_guard<std::mutex> lock(gNotifMutex);
    auto &pending = gNotifGuest.current().pendingRequests;
    for (auto it = pending.begin(); it != pending.end(); ) {
        bool match = false;
        if (*it && calls.lookup(*it, "identifier")) {
            match = toRemove.count(GuestStringToUtf8(calls, calls.callObject(*it, "identifier"))) > 0;
        }
        if (match) {
            calls.callObject(*it, "release");
            it = pending.erase(it);
        } else {
            ++it;
        }
    }
}

void HookUNRemoveAllPending(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    std::vector<void *> old;
    {
        std::lock_guard<std::mutex> lock(gNotifMutex);
        old.swap(gNotifGuest.current().pendingRequests);
    }
    for (void *req : old) {
        if (req) calls.callObject(req, "release");
    }
}

void HookUNSetCategories(void *, void *, void *categories)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    if (categories) calls.callObject(categories, "retain");
    void *old = nullptr;
    {
        std::lock_guard<std::mutex> lock(gNotifMutex);
        auto &ng = gNotifGuest.current();
        old = ng.cachedCategories;
        ng.cachedCategories = categories;
    }
    if (old) calls.callObject(old, "release");
}

void HookUNGetCategories(void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    GuestSceneCalls calls;
    void *cats = nullptr;
    {
        std::lock_guard<std::mutex> lock(gNotifMutex);
        cats = gNotifGuest.current().cachedCategories;
    }
    if (!cats) {
        if (void *setCls = calls.getClass("NSSet")) {
            cats = calls.callObject(setCls, "set");
        }
    }
    InvokeBlockVoidPtr(completion, cats);
}

} // namespace

void ResetNotificationsKit()
{
    const uint64_t myHandle = CurrentSession().logicalPid;
    std::lock_guard<std::mutex> lock(gNotifMutex);
    gNotifGuest.eraseCurrent();
    gPendingPublishRequests.erase(
        std::remove_if(gPendingPublishRequests.begin(), gPendingPublishRequests.end(),
            [myHandle](const PendingNotificationPublish &r) {
                return myHandle == 0 || r.handle == myHandle;
            }),
        gPendingPublishRequests.end());
}

bool InstallNotificationsKit(GuestSceneCalls &calls)
{
    EnsureLoaded();
    auto &ng = gNotifGuest.current();
    if (ng.installed) return false;
    void *cls = calls.getClass("UNUserNotificationCenter");
    if (!cls) return false;
    if (IsStandaloneNotificationsMode()) {
        SwizzleClassMethod(calls, cls, "currentNotificationCenter", reinterpret_cast<void *>(&HookUNCurrentNotificationCenter));
        SwizzleInstanceMethod(calls, cls, "delegate", reinterpret_cast<void *>(&HookUNGetDelegate));
        SwizzleInstanceMethod(calls, cls, "setDelegate:", reinterpret_cast<void *>(&HookUNSetDelegate));
        SwizzleInstanceMethod(calls, cls, "supportsContentExtensions", reinterpret_cast<void *>(&HookUNSupportsContentExtensions));
    }
    SwizzleInstanceMethod(calls, cls, "requestAuthorizationWithOptions:completionHandler:", reinterpret_cast<void *>(&HookUNRequestAuth));
    SwizzleInstanceMethod(calls, cls, "getNotificationSettingsWithCompletionHandler:", reinterpret_cast<void *>(&HookUNGetNotificationSettings));
    SwizzleInstanceMethod(calls, cls, "addNotificationRequest:withCompletionHandler:", reinterpret_cast<void *>(&HookUNAddRequest));
    SwizzleInstanceMethod(calls, cls, "setBadgeCount:withCompletionHandler:", reinterpret_cast<void *>(&HookUNSetBadgeCount));
    SwizzleInstanceMethod(calls, cls, "getPendingNotificationRequestsWithCompletionHandler:", reinterpret_cast<void *>(&HookUNGetPendingRequests));
    SwizzleInstanceMethod(calls, cls, "getDeliveredNotificationsWithCompletionHandler:", reinterpret_cast<void *>(&HookUNGetEmptyList));
    SwizzleInstanceMethod(calls, cls, "removePendingNotificationRequestsWithIdentifiers:", reinterpret_cast<void *>(&HookUNRemovePendingWithIds));
    SwizzleInstanceMethod(calls, cls, "removeAllPendingNotificationRequests", reinterpret_cast<void *>(&HookUNRemoveAllPending));
    SwizzleInstanceMethod(calls, cls, "removeDeliveredNotificationsWithIdentifiers:", reinterpret_cast<void *>(&HookNoopArg));
    SwizzleInstanceMethod(calls, cls, "removeAllDeliveredNotifications", reinterpret_cast<void *>(&HookNoopVoid));
    SwizzleInstanceMethod(calls, cls, "setNotificationCategories:", reinterpret_cast<void *>(&HookUNSetCategories));
    SwizzleInstanceMethod(calls, cls, "getNotificationCategoriesWithCompletionHandler:", reinterpret_cast<void *>(&HookUNGetCategories));
    ng.installed = true;
    return true;
}

} // namespace hm::probe::kits

extern "C" __attribute__((visibility("default")))
size_t hm_notifications_poll_request(uint64_t handle, char *outJson, size_t capacity)
{
    if (!outJson || capacity < 2) return 0;
    outJson[0] = '\0';
    std::lock_guard<std::mutex> lock(hm::probe::kits::gNotifMutex);
    for (auto it = hm::probe::kits::gPendingPublishRequests.begin();
         it != hm::probe::kits::gPendingPublishRequests.end(); ++it) {
        if (handle != 0 && it->handle != 0 && it->handle != handle) continue;
        hm::probe::kits::PendingNotificationPublish req = std::move(*it);
        hm::probe::kits::gPendingPublishRequests.erase(it);
        char delayBuf[32] {};
        std::snprintf(delayBuf, sizeof(delayBuf), "%.3f", req.delaySeconds);
        const std::string json = std::string("{\"id\":") + std::to_string(req.requestId) +
            ",\"identifier\":\"" + hm::probe::kits::EscapeNotifJson(req.identifier) + "\"" +
            ",\"title\":\"" + hm::probe::kits::EscapeNotifJson(req.title) + "\"" +
            ",\"subtitle\":\"" + hm::probe::kits::EscapeNotifJson(req.subtitle) + "\"" +
            ",\"body\":\"" + hm::probe::kits::EscapeNotifJson(req.body) + "\"" +
            ",\"badge\":" + std::to_string(req.badge) +
            ",\"delaySeconds\":" + delayBuf +
            ",\"repeats\":" + (req.repeats ? "true" : "false") + "}";
        const size_t n = json.size() < capacity - 1 ? json.size() : capacity - 1;
        std::memcpy(outJson, json.data(), n);
        outJson[n] = '\0';
        return n;
    }
    return 0;
}
#else
extern "C" __attribute__((visibility("default")))
size_t hm_notifications_poll_request(uint64_t, char *outJson, size_t)
{
    if (outJson) outJson[0] = '\0';
    return 0;
}
#endif
