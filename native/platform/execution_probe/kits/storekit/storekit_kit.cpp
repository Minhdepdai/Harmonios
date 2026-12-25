#include "storekit_kit.h"

#include <algorithm>
#include <atomic>
#include <mutex>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

struct ProductsReqRecord {
    std::vector<std::string> productIds;
    bool cancelled = false;
};

struct StoreKitState {
    bool installed = false;
    uint64_t generation = 0;
    GuestSceneCalls calls {};

    std::mutex mu;
    std::vector<void *> observers; // weak pointers registered via addTransactionObserver:
    std::unordered_map<void *, ProductsReqRecord> productRequests;
    std::unordered_set<void *> cancelledRequests;
    std::unordered_map<void *, std::vector<std::string>> responseInvalidIds;

    void *clsHMProductsResponse = nullptr;
    void *origInitProductIds = nullptr;
    void *origProductsReqDealloc = nullptr;

    void *(*guestDlsym)(void *, const char *) = nullptr;
    uint64_t (*dispatchTime)(uint64_t, int64_t) = nullptr;
    void (*dispatchAfterF)(uint64_t, void *, void *, void (*)(void *)) = nullptr;
    void *mainQueue = nullptr;
};

PerGuestState<StoreKitState> gStoreState;
std::atomic<uint64_t> gStoreGeneration {1};

void *ResolveGuestStoreSym(StoreKitState &st, const char *name)
{
    if (!st.guestDlsym) {
        const auto addr = hm_pac_strip_instruction(GuestObjcRuntimeSymbol("_dlsym"));
        st.guestDlsym = reinterpret_cast<decltype(st.guestDlsym)>(hm_pac_sign_pointer(addr, 0, 0));
    }
    if (!st.guestDlsym) return nullptr;
    SyncCurrentGuestX18();
    return st.guestDlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name);
}

void EnsureStoreDispatchSyms(StoreKitState &st)
{
    std::lock_guard<std::mutex> lock(st.mu);
    if (st.dispatchAfterF) return;
    if (void *s = ResolveGuestStoreSym(st, "dispatch_time")) {
        const auto raw = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(s));
        st.dispatchTime = reinterpret_cast<decltype(st.dispatchTime)>(hm_pac_sign_pointer(raw, 0, 0));
    }
    if (void *s = ResolveGuestStoreSym(st, "dispatch_after_f")) {
        const auto raw = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(s));
        st.dispatchAfterF = reinterpret_cast<decltype(st.dispatchAfterF)>(hm_pac_sign_pointer(raw, 0, 0));
    }
    st.mainQueue = ResolveGuestStoreSym(st, "_dispatch_main_q");
}

void *HookReturnNil(void *, void *)
{
    GuestX18Guard guard;
    return nullptr;
}

void *HookReturnEmptyArray(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return CreateGuestEmptyArray(calls);
}

// --- HMSKProductsResponse ---

void *HookRespProducts(void *, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    return CreateGuestEmptyArray(calls);
}

void *HookRespInvalidIds(void *self, void *)
{
    GuestX18Guard guard;
    auto &st = gStoreState.current();
    std::vector<std::string> ids;
    {
        std::lock_guard<std::mutex> lock(st.mu);
        auto it = st.responseInvalidIds.find(self);
        if (it != st.responseInvalidIds.end()) ids = it->second;
    }
    GuestSceneCalls calls;
    if (ids.empty()) return CreateGuestEmptyArray(calls);
    void *mutArrCls = calls.getClass("NSMutableArray");
    if (!mutArrCls) return CreateGuestEmptyArray(calls);
    void *arr = calls.callObject(mutArrCls, "array");
    if (!arr) return CreateGuestEmptyArray(calls);
    for (const auto &s : ids) {
        if (void *ns = Utf8ToGuestString(calls, s.c_str())) {
            calls.callObjects(arr, "addObject:", ns);
        }
    }
    return arr;
}

void HookRespDealloc(void *self, void *)
{
    GuestX18Guard guard;
    auto &st = gStoreState.current();
    {
        std::lock_guard<std::mutex> lock(st.mu);
        st.responseInvalidIds.erase(self);
    }
    CallNSObjectDealloc(self);
}

void *EnsureHMProductsResponseClass(StoreKitState &st, GuestSceneCalls &calls)
{
    {
        std::lock_guard<std::mutex> lock(st.mu);
        if (st.clsHMProductsResponse) return st.clsHMProductsResponse;
    }
    if (void *existing = calls.getClass("HMSKProductsResponse")) {
        std::lock_guard<std::mutex> lock(st.mu);
        st.clsHMProductsResponse = existing;
        return existing;
    }
    void *superCls = calls.getClass("SKProductsResponse");
    if (!superCls) superCls = calls.getClass("NSObject");
    if (!superCls) return nullptr;

    using AllocPairFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegisterPairFn = void (*)(void *);
    const auto allocPair = reinterpret_cast<AllocPairFn>(hm_pac_sign_pointer(
        hm_pac_strip_instruction(GuestObjcRuntimeSymbol("_objc_allocateClassPair")), 0, 0));
    const auto addMethod = reinterpret_cast<AddMethodFn>(hm_pac_sign_pointer(
        hm_pac_strip_instruction(GuestObjcRuntimeSymbol("_class_addMethod")), 0, 0));
    const auto regPair = reinterpret_cast<RegisterPairFn>(hm_pac_sign_pointer(
        hm_pac_strip_instruction(GuestObjcRuntimeSymbol("_objc_registerClassPair")), 0, 0));
    if (!allocPair || !addMethod || !regPair) return nullptr;

    std::lock_guard<std::mutex> lock(st.mu);
    if (st.clsHMProductsResponse) return st.clsHMProductsResponse;
    if (void *existing = calls.getClass("HMSKProductsResponse")) {
        st.clsHMProductsResponse = existing;
        return existing;
    }
    SyncCurrentGuestX18();
    void *cls = allocPair(superCls, "HMSKProductsResponse", 0);
    if (!cls) return nullptr;
    addMethod(cls, calls.selector("products"), reinterpret_cast<void *>(&HookRespProducts), "@@:");
    addMethod(cls, calls.selector("invalidProductIdentifiers"), reinterpret_cast<void *>(&HookRespInvalidIds), "@@:");
    addMethod(cls, calls.selector("dealloc"), reinterpret_cast<void *>(&HookRespDealloc), "v@:");
    regPair(cls);
    st.clsHMProductsResponse = cls;
    return cls;
}

void *CreateProductsResponse(StoreKitState &st, GuestSceneCalls &calls, const std::vector<std::string> &invalidIds)
{
    void *cls = EnsureHMProductsResponseClass(st, calls);
    if (!cls) return nullptr;
    void *alloced = calls.callObject(cls, "alloc");
    if (!alloced) return nullptr;
    void *obj = calls.callObject(alloced, "init");
    if (!obj) return nullptr;
    {
        std::lock_guard<std::mutex> lock(st.mu);
        st.responseInvalidIds[obj] = invalidIds;
    }
    return calls.callObject(obj, "autorelease");
}

// --- SKPaymentQueue ---

void HookPaymentQueueAddObserver(void *, void *, void *observer)
{
    GuestX18Guard guard;
    if (!observer) return;
    auto &st = gStoreState.current();
    std::lock_guard<std::mutex> lock(st.mu);
    if (std::find(st.observers.begin(), st.observers.end(), observer) == st.observers.end()) {
        st.observers.push_back(observer);
    }
}

void HookPaymentQueueRemoveObserver(void *, void *, void *observer)
{
    GuestX18Guard guard;
    if (!observer) return;
    auto &st = gStoreState.current();
    std::lock_guard<std::mutex> lock(st.mu);
    st.observers.erase(std::remove(st.observers.begin(), st.observers.end(), observer), st.observers.end());
}

void *HookPaymentQueueObservers(void *, void *)
{
    GuestX18Guard guard;
    auto &st = gStoreState.current();
    std::vector<void *> obs;
    {
        std::lock_guard<std::mutex> lock(st.mu);
        obs = st.observers;
    }
    GuestSceneCalls calls;
    if (obs.empty()) return CreateGuestEmptyArray(calls);
    void *mutArrCls = calls.getClass("NSMutableArray");
    if (!mutArrCls) return CreateGuestEmptyArray(calls);
    void *arr = calls.callObject(mutArrCls, "array");
    if (!arr) return CreateGuestEmptyArray(calls);
    for (void *o : obs) {
        if (o) calls.callObjects(arr, "addObject:", o);
    }
    return arr;
}

struct DeferredRestoreCtx {
    void *queue;
    uint64_t generation;
};

void DeliverRestoreFinished(StoreKitState &st, void *queue)
{
    if (!queue) return;
    std::vector<void *> obs;
    {
        std::lock_guard<std::mutex> lock(st.mu);
        obs = st.observers;
    }
    GuestSceneCalls calls;
    using RespondsFn = bool (*)(void *, void *, void *);
    for (void *o : obs) {
        if (!o) continue;
        void *respondsImp = calls.lookup(o, "respondsToSelector:");
        if (!respondsImp) continue;
        SyncCurrentGuestX18();
        if (reinterpret_cast<RespondsFn>(respondsImp)(
                o, calls.selector("respondsToSelector:"),
                calls.selector("paymentQueueRestoreCompletedTransactionsFinished:"))) {
            calls.callObjects(o, "paymentQueueRestoreCompletedTransactionsFinished:", queue);
        }
    }
}

void DeferredRestoreCallback(void *rawCtx)
{
    GuestX18Guard guard;
    auto *ctx = static_cast<DeferredRestoreCtx *>(rawCtx);
    if (!ctx) return;
    void *queue = ctx->queue;
    const uint64_t gen = ctx->generation;
    delete ctx;

    auto &st = gStoreState.current();
    if (!st.installed || st.generation != gen) return;
    DeliverRestoreFinished(st, queue);
    if (queue) st.calls.callObject(queue, "release");
}

void HookPaymentQueueRestore(void *self, void *)
{
    GuestX18Guard guard;
    auto &st = gStoreState.current();
    if (!self || !st.installed) return;
    EnsureStoreDispatchSyms(st);
    if (st.dispatchAfterF && st.dispatchTime && st.mainQueue) {
        st.calls.callObject(self, "retain");
        auto *ctx = new DeferredRestoreCtx {self, st.generation};
        SyncCurrentGuestX18();
        const uint64_t when = st.dispatchTime(0ULL, 20LL * 1000LL * 1000LL);
        st.dispatchAfterF(when, st.mainQueue, ctx, DeferredRestoreCallback);
    } else {
        DeliverRestoreFinished(st, self);
    }
}

void HookPaymentQueueRestoreWithUser(void *self, void *, void *)
{
    HookPaymentQueueRestore(self, nullptr);
}

// --- SKProductsRequest / SKReceiptRefreshRequest ---

void *HookProductsReqInitWithIds(void *self, void *sel, void *productIdsSet)
{
    GuestX18Guard guard;
    auto &st = gStoreState.current();
    void *obj = self;
    if (st.origInitProductIds) {
        SyncCurrentGuestX18();
        using InitFn = void *(*)(void *, void *, void *);
        obj = reinterpret_cast<InitFn>(st.origInitProductIds)(self, sel, productIdsSet);
    }
    if (!obj) return nullptr;

    ProductsReqRecord rec;
    if (productIdsSet) {
        GuestSceneCalls calls;
        if (void *allObjs = calls.callObject(productIdsSet, "allObjects")) {
            const unsigned long cnt = calls.callCount(allObjs, "count");
            void *impAt = calls.lookup(allObjs, "objectAtIndex:");
            using AtFn = void *(*)(void *, void *, unsigned long);
            if (impAt) {
                for (unsigned long i = 0; i < cnt && i < 256; ++i) {
                    SyncCurrentGuestX18();
                    void *item = reinterpret_cast<AtFn>(impAt)(allObjs, calls.selector("objectAtIndex:"), i);
                    std::string s = GuestStringToUtf8(calls, item);
                    if (!s.empty()) rec.productIds.push_back(std::move(s));
                }
            }
        }
    }
    std::lock_guard<std::mutex> lock(st.mu);
    st.productRequests[obj] = std::move(rec);
    return obj;
}

struct DeferredReqCtx {
    void *request;
    uint64_t generation;
    bool isProductsRequest;
};

void DeliverStoreRequestResult(StoreKitState &st, void *request, bool isProductsRequest)
{
    if (!request) return;
    bool cancelled = false;
    std::vector<std::string> ids;
    {
        std::lock_guard<std::mutex> lock(st.mu);
        if (st.cancelledRequests.count(request) != 0) {
            cancelled = true;
            st.cancelledRequests.erase(request);
        }
        auto it = st.productRequests.find(request);
        if (it != st.productRequests.end()) {
            if (it->second.cancelled) cancelled = true;
            ids = it->second.productIds;
        }
    }
    if (cancelled) return;

    GuestSceneCalls calls;
    void *delegate = calls.lookup(request, "delegate") ? calls.callObject(request, "delegate") : nullptr;
    if (!delegate) return;

    using RespondsFn = bool (*)(void *, void *, void *);
    void *respondsImp = calls.lookup(delegate, "respondsToSelector:");
    auto respondsTo = [&](const char *selName) -> bool {
        if (!respondsImp) return false;
        SyncCurrentGuestX18();
        return reinterpret_cast<RespondsFn>(respondsImp)(
            delegate, calls.selector("respondsToSelector:"), calls.selector(selName));
    };

    if (isProductsRequest) {
        void *resp = CreateProductsResponse(st, calls, ids);
        if (resp && respondsTo("productsRequest:didReceiveResponse:")) {
            calls.callObjects(delegate, "productsRequest:didReceiveResponse:", request, resp);
        }
        if (respondsTo("requestDidFinish:")) {
            calls.callObjects(delegate, "requestDidFinish:", request);
        }
    } else {
        if (respondsTo("request:didFailWithError:")) {
            void *err = CreateGuestNSError(calls, "SKErrorDomain", 0);
            calls.callObjects(delegate, "request:didFailWithError:", request, err);
        } else if (respondsTo("requestDidFinish:")) {
            calls.callObjects(delegate, "requestDidFinish:", request);
        }
    }
}

void DeferredStoreReqCallback(void *rawCtx)
{
    GuestX18Guard guard;
    auto *ctx = static_cast<DeferredReqCtx *>(rawCtx);
    if (!ctx) return;
    void *request = ctx->request;
    const uint64_t gen = ctx->generation;
    const bool isProducts = ctx->isProductsRequest;
    delete ctx;

    auto &st = gStoreState.current();
    if (!st.installed || st.generation != gen) return;
    DeliverStoreRequestResult(st, request, isProducts);
    if (request) st.calls.callObject(request, "release");
}

void ScheduleStoreRequest(void *self, bool isProductsRequest)
{
    auto &st = gStoreState.current();
    if (!self || !st.installed) return;
    EnsureStoreDispatchSyms(st);
    if (st.dispatchAfterF && st.dispatchTime && st.mainQueue) {
        st.calls.callObject(self, "retain");
        auto *ctx = new DeferredReqCtx {self, st.generation, isProductsRequest};
        SyncCurrentGuestX18();
        const uint64_t when = st.dispatchTime(0ULL, 20LL * 1000LL * 1000LL);
        st.dispatchAfterF(when, st.mainQueue, ctx, DeferredStoreReqCallback);
    } else {
        DeliverStoreRequestResult(st, self, isProductsRequest);
    }
}

void HookProductsReqStart(void *self, void *)
{
    GuestX18Guard guard;
    ScheduleStoreRequest(self, true);
}

void HookReceiptReqStart(void *self, void *)
{
    GuestX18Guard guard;
    ScheduleStoreRequest(self, false);
}

void HookStoreReqCancel(void *self, void *)
{
    GuestX18Guard guard;
    if (!self) return;
    auto &st = gStoreState.current();
    std::lock_guard<std::mutex> lock(st.mu);
    st.cancelledRequests.insert(self);
    auto it = st.productRequests.find(self);
    if (it != st.productRequests.end()) it->second.cancelled = true;
}

void HookProductsReqDealloc(void *self, void *sel)
{
    GuestX18Guard guard;
    auto &st = gStoreState.current();
    void *orig = st.origProductsReqDealloc;
    {
        std::lock_guard<std::mutex> lock(st.mu);
        st.productRequests.erase(self);
        st.cancelledRequests.erase(self);
    }
    if (orig) {
        SyncCurrentGuestX18();
        using DeallocFn = void (*)(void *, void *);
        reinterpret_cast<DeallocFn>(orig)(self, sel);
    } else {
        CallNSObjectDealloc(self);
    }
}

// --- SKStoreProductViewController / SKAdNetwork / SKCloudServiceController ---

void HookLoadProductWithParams(void *, void *, void *, void *completionBlock)
{
    GuestX18Guard guard;
    if (!completionBlock) return;
    GuestSceneCalls calls;
    void *err = CreateGuestNSError(calls, "SKErrorDomain", 0);
    InvokeBlockBoolPtr(completionBlock, false, err);
}

void HookAdNetworkCompletion2(void *, void *, int64_t, void *completion)
{
    GuestX18Guard guard;
    if (completion) InvokeBlockVoidPtr(completion, nullptr);
}

void HookAdNetworkCompletion3(void *, void *, int64_t, void *, void *completion)
{
    GuestX18Guard guard;
    if (completion) InvokeBlockVoidPtr(completion, nullptr);
}

void HookAdNetworkCompletion4(void *, void *, int64_t, void *, bool, void *completion)
{
    GuestX18Guard guard;
    if (completion) InvokeBlockVoidPtr(completion, nullptr);
}

void HookAdNetworkImpression(void *, void *, void *, void *completion)
{
    GuestX18Guard guard;
    if (completion) InvokeBlockVoidPtr(completion, nullptr);
}

int64_t HookCloudServiceAuthStatus(void *, void *)
{
    GuestX18Guard guard;
    return 2; // SKCloudServiceAuthorizationStatusDenied
}

void HookCloudServiceRequestAuth(void *, void *, void *handler)
{
    GuestX18Guard guard;
    if (handler) InvokeBlockInt64(handler, 2);
}

void HookCloudServiceRequestCaps(void *, void *, void *handler)
{
    GuestX18Guard guard;
    if (handler) InvokeBlockInt64Ptr(handler, 0, nullptr);
}

void HookCloudServiceStorefrontCountry(void *, void *, void *handler)
{
    GuestX18Guard guard;
    if (!handler) return;
    GuestSceneCalls calls;
    InvokeBlockTwoPtrs(handler, Utf8ToGuestString(calls, "US"), nullptr);
}

void HookCloudServiceStorefrontId(void *, void *, void *handler)
{
    GuestX18Guard guard;
    if (!handler) return;
    GuestSceneCalls calls;
    InvokeBlockTwoPtrs(handler, Utf8ToGuestString(calls, "143441"), nullptr);
}

} // namespace

void ResetStoreKit()
{
    gStoreState.eraseCurrent();
}

bool InstallStoreKit(GuestSceneCalls &calls)
{
    auto &st = gStoreState.current();
    if (st.installed) return false;
    void *cls = calls.getClass("SKPaymentQueue");
    if (!cls) return false;

    st.calls = calls;
    st.generation = gStoreGeneration.fetch_add(1, std::memory_order_relaxed);

    // SKPaymentQueue
    SwizzleClassMethod(calls, cls, "canMakePayments", reinterpret_cast<void *>(HookReturnFalse));
    SwizzleInstanceMethod(calls, cls, "addTransactionObserver:", reinterpret_cast<void *>(HookPaymentQueueAddObserver));
    SwizzleInstanceMethod(calls, cls, "removeTransactionObserver:", reinterpret_cast<void *>(HookPaymentQueueRemoveObserver));
    SwizzleInstanceMethod(calls, cls, "transactions", reinterpret_cast<void *>(HookReturnEmptyArray));
    SwizzleInstanceMethod(calls, cls, "transactionObservers", reinterpret_cast<void *>(HookPaymentQueueObservers));
    SwizzleInstanceMethod(calls, cls, "addPayment:", reinterpret_cast<void *>(HookNoopArg));
    SwizzleInstanceMethod(calls, cls, "finishTransaction:", reinterpret_cast<void *>(HookNoopArg));
    SwizzleInstanceMethod(calls, cls, "restoreCompletedTransactions", reinterpret_cast<void *>(HookPaymentQueueRestore));
    SwizzleInstanceMethod(calls, cls, "restoreCompletedTransactionsWithApplicationUsername:", reinterpret_cast<void *>(HookPaymentQueueRestoreWithUser));
    SwizzleInstanceMethod(calls, cls, "storefront", reinterpret_cast<void *>(HookReturnNil));
    SwizzleInstanceMethod(calls, cls, "showPriceConsentIfNeeded", reinterpret_cast<void *>(HookNoopVoid));
    SwizzleInstanceMethod(calls, cls, "presentCodeRedemptionSheet", reinterpret_cast<void *>(HookNoopVoid));
    SwizzleInstanceMethod(calls, cls, "startDownloads:", reinterpret_cast<void *>(HookNoopArg));
    SwizzleInstanceMethod(calls, cls, "pauseDownloads:", reinterpret_cast<void *>(HookNoopArg));
    SwizzleInstanceMethod(calls, cls, "resumeDownloads:", reinterpret_cast<void *>(HookNoopArg));
    SwizzleInstanceMethod(calls, cls, "cancelDownloads:", reinterpret_cast<void *>(HookNoopArg));

    // SKProductsRequest
    if (void *prCls = calls.getClass("SKProductsRequest")) {
        st.origInitProductIds = SwizzleInstanceMethod(calls, prCls, "initWithProductIdentifiers:",
            reinterpret_cast<void *>(HookProductsReqInitWithIds));
        SwizzleInstanceMethod(calls, prCls, "start", reinterpret_cast<void *>(HookProductsReqStart));
        SwizzleInstanceMethod(calls, prCls, "cancel", reinterpret_cast<void *>(HookStoreReqCancel));
        st.origProductsReqDealloc = SwizzleInstanceMethod(calls, prCls, "dealloc",
            reinterpret_cast<void *>(HookProductsReqDealloc));
    }

    // SKReceiptRefreshRequest
    if (void *rrCls = calls.getClass("SKReceiptRefreshRequest")) {
        SwizzleInstanceMethod(calls, rrCls, "start", reinterpret_cast<void *>(HookReceiptReqStart));
        SwizzleInstanceMethod(calls, rrCls, "cancel", reinterpret_cast<void *>(HookStoreReqCancel));
    }

    // SKStoreReviewController
    if (void *revCls = calls.getClass("SKStoreReviewController")) {
        SwizzleClassMethod(calls, revCls, "requestReview", reinterpret_cast<void *>(HookNoopVoid));
        SwizzleClassMethod(calls, revCls, "requestReviewInScene:", reinterpret_cast<void *>(HookNoopArg));
    }

    // SKStoreProductViewController
    if (void *spCls = calls.getClass("SKStoreProductViewController")) {
        SwizzleInstanceMethod(calls, spCls, "loadProductWithParameters:completionBlock:",
            reinterpret_cast<void *>(HookLoadProductWithParams));
    }

    // SKAdNetwork
    if (void *adCls = calls.getClass("SKAdNetwork")) {
        SwizzleClassMethod(calls, adCls, "registerAppForAdNetworkAttribution", reinterpret_cast<void *>(HookNoopVoid));
        SwizzleClassMethod(calls, adCls, "updateConversionValue:", reinterpret_cast<void *>(HookNoopArg));
        SwizzleClassMethod(calls, adCls, "updatePostbackConversionValue:completionHandler:",
            reinterpret_cast<void *>(HookAdNetworkCompletion2));
        SwizzleClassMethod(calls, adCls, "updatePostbackConversionValue:coarseValue:completionHandler:",
            reinterpret_cast<void *>(HookAdNetworkCompletion3));
        SwizzleClassMethod(calls, adCls, "updatePostbackConversionValue:coarseValue:lockWindow:completionHandler:",
            reinterpret_cast<void *>(HookAdNetworkCompletion4));
        SwizzleClassMethod(calls, adCls, "startImpression:completionHandler:",
            reinterpret_cast<void *>(HookAdNetworkImpression));
        SwizzleClassMethod(calls, adCls, "endImpression:completionHandler:",
            reinterpret_cast<void *>(HookAdNetworkImpression));
    }

    // SKOverlay
    if (void *ovCls = calls.getClass("SKOverlay")) {
        SwizzleInstanceMethod(calls, ovCls, "presentInScene:", reinterpret_cast<void *>(HookNoopArg));
        SwizzleClassMethod(calls, ovCls, "dismissOverlayInScene:", reinterpret_cast<void *>(HookNoopArg));
    }

    // SKCloudServiceController
    if (void *csCls = calls.getClass("SKCloudServiceController")) {
        SwizzleClassMethod(calls, csCls, "authorizationStatus", reinterpret_cast<void *>(HookCloudServiceAuthStatus));
        SwizzleClassMethod(calls, csCls, "requestAuthorization:", reinterpret_cast<void *>(HookCloudServiceRequestAuth));
        SwizzleInstanceMethod(calls, csCls, "requestCapabilitiesWithCompletionHandler:",
            reinterpret_cast<void *>(HookCloudServiceRequestCaps));
        SwizzleInstanceMethod(calls, csCls, "requestStorefrontCountryCodeWithCompletionHandler:",
            reinterpret_cast<void *>(HookCloudServiceStorefrontCountry));
        SwizzleInstanceMethod(calls, csCls, "requestStorefrontIdentifierWithCompletionHandler:",
            reinterpret_cast<void *>(HookCloudServiceStorefrontId));
    }

    st.installed = true;
    return true;
}

} // namespace hm::probe::kits
#else
namespace hm::probe::kits {
void ResetStoreKit() {}
bool InstallStoreKit(GuestSceneCalls &) { return false; }
} // namespace hm::probe::kits
#endif
