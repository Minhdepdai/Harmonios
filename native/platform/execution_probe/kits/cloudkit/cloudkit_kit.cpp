#include "cloudkit_kit.h"

#include <atomic>
#include <cstdio>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

struct CloudKitGuestState {
    bool cloudKitInstalled = false;
    bool coreDataInstalled = false;
    void *origAddPersistentStore = nullptr;
    void *origCloudKitLoadStores = nullptr;
    void *origSetCloudKitOptions = nullptr;
};
PerGuestState<CloudKitGuestState> gCloudKitGuest;


void *gStubCKContainer = nullptr;
void *gStubCKDatabase = nullptr;
uint64_t gStubCKCacheBase = 0;

void *CreateCKNotAuthError(const GuestSceneCalls &calls)
{
    // CKErrorDomain / CKErrorNotAuthenticated = 9
    return CreateGuestNSError(calls, "CKErrorDomain", 9);
}

void HookCKAccountStatus(void *, void *, void *completion)
{
    GuestX18Guard guard;
    // CKAccountStatusNoAccount = 3
    if (completion) InvokeBlockInt64Ptr(completion, 3, nullptr);
}

void HookCKPermissionStatus(void *, void *, uint64_t, void *completion)
{
    GuestX18Guard guard;
    // CKApplicationPermissionStatusDenied = 2
    if (completion) InvokeBlockInt64Ptr(completion, 2, nullptr);
}

void HookCKCompleteWithNotAuthError(void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    GuestSceneCalls calls;
    InvokeBlockTwoPtrs(completion, nullptr, CreateCKNotAuthError(calls));
}

void HookCKCompleteArgWithNotAuthError(void *, void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    GuestSceneCalls calls;
    InvokeBlockTwoPtrs(completion, nullptr, CreateCKNotAuthError(calls));
}

void HookCKCompleteEmptyArray(void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    GuestSceneCalls calls;
    InvokeBlockTwoPtrs(completion, CreateGuestEmptyArray(calls), nullptr);
}

void HookCKPerformQuery(void *, void *, void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    GuestSceneCalls calls;
    InvokeBlockTwoPtrs(completion, CreateGuestEmptyArray(calls), nullptr);
}

void HookCKAddOperation(void *, void *, void *op)
{
    GuestX18Guard guard;
    if (!op) return;
    GuestSceneCalls calls;
    void *err = CreateCKNotAuthError(calls);
    // Resume common CloudKit operation completion blocks (including Swift async
    // overlays) with CKErrorNotAuthenticated so callers never hang awaiting cloudd.
    if (calls.lookup(op, "modifyRecordZonesCompletionBlock")) {
        if (void *blk = calls.callObject(op, "modifyRecordZonesCompletionBlock")) {
            InvokeBlockThreePtrs(blk, nullptr, nullptr, err);
            return;
        }
    }
    if (calls.lookup(op, "modifyRecordsCompletionBlock")) {
        if (void *blk = calls.callObject(op, "modifyRecordsCompletionBlock")) {
            InvokeBlockThreePtrs(blk, nullptr, nullptr, err);
            return;
        }
    }
    if (calls.lookup(op, "fetchRecordZonesCompletionBlock")) {
        if (void *blk = calls.callObject(op, "fetchRecordZonesCompletionBlock")) {
            InvokeBlockTwoPtrs(blk, nullptr, err);
            return;
        }
    }
    if (calls.lookup(op, "fetchRecordsCompletionBlock")) {
        if (void *blk = calls.callObject(op, "fetchRecordsCompletionBlock")) {
            InvokeBlockTwoPtrs(blk, nullptr, err);
            return;
        }
    }
    if (calls.lookup(op, "queryCompletionBlock")) {
        if (void *blk = calls.callObject(op, "queryCompletionBlock")) {
            InvokeBlockTwoPtrs(blk, nullptr, err);
            return;
        }
    }
    if (calls.lookup(op, "fetchDatabaseChangesCompletionBlock")) {
        if (void *blk = calls.callObject(op, "fetchDatabaseChangesCompletionBlock")) {
            InvokeBlockThreePtrs(blk, nullptr, nullptr, err);
            return;
        }
    }
    if (calls.lookup(op, "fetchRecordZoneChangesCompletionBlock")) {
        if (void *blk = calls.callObject(op, "fetchRecordZoneChangesCompletionBlock")) {
            InvokeBlockVoidPtr(blk, err);
            return;
        }
    }
    if (calls.lookup(op, "modifySubscriptionsCompletionBlock")) {
        if (void *blk = calls.callObject(op, "modifySubscriptionsCompletionBlock")) {
            InvokeBlockThreePtrs(blk, nullptr, nullptr, err);
            return;
        }
    }
    if (calls.lookup(op, "fetchSubscriptionsCompletionBlock")) {
        if (void *blk = calls.callObject(op, "fetchSubscriptionsCompletionBlock")) {
            InvokeBlockTwoPtrs(blk, nullptr, err);
            return;
        }
    }
}

int64_t HookCKDatabaseScope(void *, void *)
{
    return 2; // CKDatabaseScopePrivate
}

void *HookCKContainerIdentifier(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return Utf8ToGuestString(calls, "iCloud.harmonios.local");
}

bool HookCKContainerIsKindOfClass(void *self, void *, void *cls)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    if (!cls) return false;
    void *ckCls = calls.getClass("CKContainer");
    void *nsCls = calls.getClass("NSObject");
    if (cls == ckCls || cls == nsCls) return true;
    using GetClsFn = void *(*)(void *);
    const auto getCls = reinterpret_cast<GetClsFn>(GuestObjcRuntimeSymbol("_object_getClass"));
    return getCls && getCls(self) == cls;
}

bool HookCKDatabaseIsKindOfClass(void *self, void *, void *cls)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    if (!cls) return false;
    void *dbCls = calls.getClass("CKDatabase");
    void *nsCls = calls.getClass("NSObject");
    if (cls == dbCls || cls == nsCls) return true;
    using GetClsFn = void *(*)(void *);
    const auto getCls = reinterpret_cast<GetClsFn>(GuestObjcRuntimeSymbol("_object_getClass"));
    return getCls && getCls(self) == cls;
}

void *EnsureStubCKDatabase(GuestSceneCalls &calls)
{
    const uint64_t base = CurrentSession().g_guestBegin;
    if (gStubCKCacheBase == base && gStubCKDatabase) return gStubCKDatabase;
    void *cls = calls.getClass("HMStubCKDatabase");
    if (!cls) {
        using AllocClsFn = void *(*)(void *, const char *, size_t);
        using AddMethodFn = bool (*)(void *, void *, void *, const char *);
        using RegClsFn = void (*)(void *);
        const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
        const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
        const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
        if (!allocCls || !addMethod || !regCls) return nullptr;
        cls = allocCls(calls.getClass("NSObject"), "HMStubCKDatabase", 0);
        if (!cls) return nullptr;
        addMethod(cls, calls.selector("isKindOfClass:"), reinterpret_cast<void *>(&HookCKDatabaseIsKindOfClass), "B@:#");
        addMethod(cls, calls.selector("databaseScope"), reinterpret_cast<void *>(&HookCKDatabaseScope), "q@:");
        addMethod(cls, calls.selector("addOperation:"), reinterpret_cast<void *>(&HookCKAddOperation), "v@:@");
        addMethod(cls, calls.selector("fetchAllRecordZonesWithCompletionHandler:"), reinterpret_cast<void *>(&HookCKCompleteEmptyArray), "v@:@?");
        addMethod(cls, calls.selector("fetchAllSubscriptionsWithCompletionHandler:"), reinterpret_cast<void *>(&HookCKCompleteEmptyArray), "v@:@?");
        addMethod(cls, calls.selector("performQuery:inZoneWithID:completionHandler:"), reinterpret_cast<void *>(&HookCKPerformQuery), "v@:@@@?");
        addMethod(cls, calls.selector("fetchRecordWithID:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        addMethod(cls, calls.selector("saveRecord:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        addMethod(cls, calls.selector("deleteRecordWithID:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        addMethod(cls, calls.selector("fetchRecordZoneWithID:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        addMethod(cls, calls.selector("saveRecordZone:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        addMethod(cls, calls.selector("deleteRecordZoneWithID:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        addMethod(cls, calls.selector("saveSubscription:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        addMethod(cls, calls.selector("deleteSubscriptionWithID:completionHandler:"), reinterpret_cast<void *>(&HookCKCompleteArgWithNotAuthError), "v@:@@?");
        regCls(cls);
    }
    void *inst = calls.callObject(calls.callObject(cls, "alloc"), "init");
    gStubCKCacheBase = base;
    gStubCKDatabase = inst;
    return inst;
}

void *HookCKGetDatabase(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return EnsureStubCKDatabase(calls);
}

void *HookCKGetDatabaseForScope(void *, void *, int64_t)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return EnsureStubCKDatabase(calls);
}

void *EnsureStubCKContainer(GuestSceneCalls &calls)
{
    const uint64_t base = CurrentSession().g_guestBegin;
    if (gStubCKCacheBase == base && gStubCKContainer) return gStubCKContainer;
    if (gStubCKCacheBase != base) {
        gStubCKContainer = nullptr;
        gStubCKDatabase = nullptr;
    }
    EnsureStubCKDatabase(calls);
    void *cls = calls.getClass("HMStubCKContainer");
    if (!cls) {
        using AllocClsFn = void *(*)(void *, const char *, size_t);
        using AddMethodFn = bool (*)(void *, void *, void *, const char *);
        using RegClsFn = void (*)(void *);
        const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
        const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
        const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
        if (!allocCls || !addMethod || !regCls) return nullptr;
        cls = allocCls(calls.getClass("NSObject"), "HMStubCKContainer", 0);
        if (!cls) return nullptr;
        addMethod(cls, calls.selector("isKindOfClass:"), reinterpret_cast<void *>(&HookCKContainerIsKindOfClass), "B@:#");
        addMethod(cls, calls.selector("containerIdentifier"), reinterpret_cast<void *>(&HookCKContainerIdentifier), "@@:");
        addMethod(cls, calls.selector("privateCloudDatabase"), reinterpret_cast<void *>(&HookCKGetDatabase), "@@:");
        addMethod(cls, calls.selector("publicCloudDatabase"), reinterpret_cast<void *>(&HookCKGetDatabase), "@@:");
        addMethod(cls, calls.selector("sharedCloudDatabase"), reinterpret_cast<void *>(&HookCKGetDatabase), "@@:");
        addMethod(cls, calls.selector("databaseWithDatabaseScope:"), reinterpret_cast<void *>(&HookCKGetDatabaseForScope), "@@:q");
        addMethod(cls, calls.selector("accountStatusWithCompletionHandler:"), reinterpret_cast<void *>(&HookCKAccountStatus), "v@:@?");
        addMethod(cls, calls.selector("accountInfoWithCompletionHandler:"), reinterpret_cast<void *>(&HookCKCompleteWithNotAuthError), "v@:@?");
        addMethod(cls, calls.selector("fetchUserRecordIDWithCompletionHandler:"), reinterpret_cast<void *>(&HookCKCompleteWithNotAuthError), "v@:@?");
        addMethod(cls, calls.selector("statusForApplicationPermission:completionHandler:"), reinterpret_cast<void *>(&HookCKPermissionStatus), "v@:Q@?");
        addMethod(cls, calls.selector("requestApplicationPermission:completionHandler:"), reinterpret_cast<void *>(&HookCKPermissionStatus), "v@:Q@?");
        addMethod(cls, calls.selector("addOperation:"), reinterpret_cast<void *>(&HookCKAddOperation), "v@:@");
        regCls(cls);
    }
    void *inst = calls.callObject(calls.callObject(cls, "alloc"), "init");
    gStubCKCacheBase = base;
    gStubCKContainer = inst;
    return inst;
}

void *HookCKDefaultContainer(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKit", "CloudKit defaultContainer -> local stub");
    return EnsureStubCKContainer(calls);
}

void *HookCKContainerWithIdentifier(void *, void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosKit", "CloudKit containerWithIdentifier -> local stub");
    return EnsureStubCKContainer(calls);
}

void HookSetCloudKitContainerOptions(void *self, void *cmd, void *options)
{
    GuestX18Guard guard;
    // Strip CloudKit container options (CoreData + SwiftData ModelConfiguration)
    // so persistent stores always open locally instead of aborting on missing cloudd.
    (void)options;
    if (void *orig = gCloudKitGuest.current().origSetCloudKitOptions) {
        SyncCurrentGuestX18();
        using OrigFn = void (*)(void *, void *, void *);
        reinterpret_cast<OrigFn>(orig)(self, cmd, nullptr);
    }
}

void HookCloudKitContainerLoadStores(void *self, void *cmd, void *completion)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    // Strip cloudKitContainerOptions from every NSPersistentStoreDescription so
    // CoreData/SwiftData opens its real local SQLite database instead of failing
    // on the absent cloudd daemon.
    if (void *descs = calls.callObject(self, "persistentStoreDescriptions")) {
        const unsigned long count = calls.callCount(descs, "count");
        for (unsigned long i = 0; i < count; ++i) {
            using AtIdxFn = void *(*)(void *, void *, unsigned long);
            void *atImp = calls.lookup(descs, "objectAtIndex:");
            if (!atImp) break;
            void *desc = reinterpret_cast<AtIdxFn>(atImp)(descs, calls.selector("objectAtIndex:"), i);
            if (desc && calls.lookup(desc, "setCloudKitContainerOptions:")) {
                calls.callObjects(desc, "setCloudKitContainerOptions:", nullptr);
            }
        }
    }
    if (void *orig = gCloudKitGuest.current().origCloudKitLoadStores) {
        SyncCurrentGuestX18();
        using OrigFn = void (*)(void *, void *, void *);
        reinterpret_cast<OrigFn>(orig)(self, cmd, completion);
    }
}

void *HookAddPersistentStore(void *self, void *cmd, void *storeType, void *config, void *url, void *options, void **errorOut)
{
    GuestX18Guard guard;
    void *localErr = nullptr;
    void **errPtr = errorOut ? errorOut : &localErr;
    void *store = nullptr;
    if (void *orig = gCloudKitGuest.current().origAddPersistentStore) {
        SyncCurrentGuestX18();
        using OrigFn = void *(*)(void *, void *, void *, void *, void *, void *, void **);
        store = reinterpret_cast<OrigFn>(orig)(
            self, cmd, storeType, config, url, options, errPtr);
    }
    if (store) {
        static std::atomic<int> okLogs {0};
        if (okLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
            GuestSceneCalls calls;
            std::string urlStr = url ? GuestStringToUtf8(calls, calls.callObject(url, "absoluteString")) : "";
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCoreData",
                "addPersistentStore OK url=%{public}s store=%{public}p", urlStr.c_str(), store);
        }
    } else if (*errPtr) {
        GuestSceneCalls calls;
        std::string urlStr = url ? GuestStringToUtf8(calls, calls.callObject(url, "absoluteString")) : "";
        std::string domainStr = GuestStringToUtf8(calls, calls.callObject(*errPtr, "domain"));
        long code = static_cast<long>(calls.callCount(*errPtr, "code"));
        std::string descStr = GuestStringToUtf8(calls, calls.callObject(*errPtr, "localizedDescription"));
        OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosCoreData",
            "addPersistentStore FAILED url=%{public}s domain=%{public}s code=%{public}ld desc=%{public}s",
            urlStr.c_str(), domainStr.c_str(), code, descStr.c_str());
    }
    return store;
}



} // namespace

void ResetCloudKitAndCoreData()
{
    gCloudKitGuest.eraseCurrent();
}

int InstallCloudKitAndCoreData(GuestSceneCalls &calls)
{
    auto &gs = gCloudKitGuest.current();
    int installed = 0;
    if (!gs.cloudKitInstalled) {
        if (void *cls = calls.getClass("CKContainer")) {
            SwizzleClassMethod(calls, cls, "defaultContainer", reinterpret_cast<void *>(HookCKDefaultContainer));
            SwizzleClassMethod(calls, cls, "containerWithIdentifier:", reinterpret_cast<void *>(HookCKContainerWithIdentifier));
            SwizzleInstanceMethod(calls, cls, "initWithContainerID:", reinterpret_cast<void *>(HookCKContainerWithIdentifier));
            SwizzleInstanceMethod(calls, cls, "accountStatusWithCompletionHandler:", reinterpret_cast<void *>(HookCKAccountStatus));
            SwizzleInstanceMethod(calls, cls, "fetchUserRecordIDWithCompletionHandler:", reinterpret_cast<void *>(HookCKCompleteWithNotAuthError));
            if (void *dbCls = calls.getClass("CKDatabase")) {
                SwizzleInstanceMethod(calls, dbCls, "addOperation:", reinterpret_cast<void *>(HookCKAddOperation));
            }
            gs.cloudKitInstalled = true;
            ++installed;
        }
    }
    if (!gs.coreDataInstalled) {
        if (void *pscCls = calls.getClass("NSPersistentStoreCoordinator")) {
            gs.origAddPersistentStore = SwizzleInstanceMethod(
                calls, pscCls, "addPersistentStoreWithType:configuration:URL:options:error:",
                reinterpret_cast<void *>(HookAddPersistentStore));
            if (void *ckcCls = calls.getClass("NSPersistentCloudKitContainer")) {
                gs.origCloudKitLoadStores = SwizzleInstanceMethod(
                    calls, ckcCls, "loadPersistentStoresWithCompletionHandler:",
                    reinterpret_cast<void *>(HookCloudKitContainerLoadStores));
            }
            if (void *psdCls = calls.getClass("NSPersistentStoreDescription")) {
                gs.origSetCloudKitOptions = SwizzleInstanceMethod(
                    calls, psdCls, "setCloudKitContainerOptions:",
                    reinterpret_cast<void *>(HookSetCloudKitContainerOptions));
            }
            gs.coreDataInstalled = true;
            ++installed;
        }
    }
    return installed;
}

} // namespace hm::probe::kits
#endif
