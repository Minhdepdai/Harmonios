#include "drag_kit.h"

#include <cstring>
#include <ctime>
#include <vector>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

struct CAPoint3D {
    double x;
    double y;
    double z;
};

struct BlockDescriptorBasic {
    unsigned long reserved;
    unsigned long size;
};

static BlockDescriptorBasic gDragGlobalBlockDesc {0, sizeof(GuestBlockLiteral)};

void DragNoopBlockInvoke(void *) {}
void DragPreviewReplyInvoke(void *, void *, void *) {}

struct DragState {
    bool installed = false;
    uint32_t nextSessionId = 1;
    uint32_t activeSessionId = 0;
    bool pendingTouchCancel = false;
    bool enterDelivered = false;
    bool dropRequested = false;
    uint64_t beginNs = 0;
    double lastX = 0.0;
    double lastY = 0.0;
    uint64_t insideMask = 0xffffffffULL;
    uint64_t outsideMask = 0xffffffffULL;
    uint64_t potentialOperation = 0;

    void *sourceConn = nullptr;       // retained _UIDruidSourceConnection
    void *destConn = nullptr;         // retained _UIDruidDestinationConnection
    void *itemCollection = nullptr;   // retained PBItemCollection
    void *itemProviders = nullptr;    // retained NSMutableArray<NSItemProvider *>
    void *dragEvent = nullptr;        // retained UIDragEvent
    void *floatingPreview = nullptr;  // retained UIView* floating icon platter
    void *sourceWindow = nullptr;     // unretained UIWindow*
    void *origSrcInit = nullptr;
    void *origDestInit = nullptr;
    std::vector<void *> capturedPreviews; // retained _DUIPreviewAndImageComponent*
};

PerGuestState<DragState> gDrag;

void *RetainObj(void *obj)
{
    if (!obj) return nullptr;
    using RetainFn = void *(*)(void *);
    static RetainFn fn = nullptr;
    if (!fn) fn = reinterpret_cast<RetainFn>(GuestObjcRuntimeSymbol("_objc_retain"));
    if (!fn) return obj;
    SyncCurrentGuestX18();
    return fn(obj);
}

void ReleaseObj(void *&obj)
{
    if (!obj) return;
    void *tmp = obj;
    obj = nullptr;
    using ReleaseFn = void (*)(void *);
    static ReleaseFn fn = nullptr;
    if (!fn) fn = reinterpret_cast<ReleaseFn>(GuestObjcRuntimeSymbol("_objc_release"));
    if (!fn) return;
    SyncCurrentGuestX18();
    fn(tmp);
}

void *FindIvar(void *cls, const char *name)
{
    if (!cls || !name) return nullptr;
    using GetIvarFn = void *(*)(void *, const char *);
    static GetIvarFn fn = nullptr;
    if (!fn) fn = reinterpret_cast<GetIvarFn>(GuestObjcRuntimeSymbol("_class_getInstanceVariable"));
    if (!fn) return nullptr;
    SyncCurrentGuestX18();
    return fn(cls, name);
}

bool GetIvarOffset(const GuestSceneCalls &calls, void *obj, const char *name, ptrdiff_t &outOffset)
{
    if (!obj || !name) return false;
    void *cls = calls.getObjectClass(obj);
    void *ivar = FindIvar(cls, name);
    if (!ivar) return false;
    SyncCurrentGuestX18();
    outOffset = calls.ivarGetOffset(ivar);
    return true;
}

template <typename T>
bool WriteIvarPod(const GuestSceneCalls &calls, void *obj, const char *name, const T &value)
{
    ptrdiff_t off = 0;
    if (!GetIvarOffset(calls, obj, name, off)) return false;
    std::memcpy(reinterpret_cast<uint8_t *>(obj) + off, &value, sizeof(T));
    return true;
}

template <typename T>
bool ReadIvarPod(const GuestSceneCalls &calls, void *obj, const char *name, T &outValue)
{
    ptrdiff_t off = 0;
    if (!GetIvarOffset(calls, obj, name, off)) return false;
    std::memcpy(&outValue, reinterpret_cast<const uint8_t *>(obj) + off, sizeof(T));
    return true;
}

bool SetIvarObj(const GuestSceneCalls &calls, void *obj, const char *name, void *value)
{
    if (!obj || !name) return false;
    void *cls = calls.getObjectClass(obj);
    void *ivar = FindIvar(cls, name);
    if (!ivar) return false;
    using SetIvarFn = void (*)(void *, void *, void *);
    static SetIvarFn fn = nullptr;
    if (!fn) fn = reinterpret_cast<SetIvarFn>(GuestObjcRuntimeSymbol("_object_setIvar"));
    if (!fn) return false;
    SyncCurrentGuestX18();
    fn(obj, ivar, value);
    return true;
}

void *GetIvarObj(const GuestSceneCalls &calls, void *obj, const char *name)
{
    if (!obj || !name) return nullptr;
    void *cls = calls.getObjectClass(obj);
    void *ivar = FindIvar(cls, name);
    if (!ivar) return nullptr;
    using GetIvarObjFn = void *(*)(void *, void *);
    static GetIvarObjFn fn = nullptr;
    if (!fn) fn = reinterpret_cast<GetIvarObjFn>(GuestObjcRuntimeSymbol("_object_getIvar"));
    if (!fn) return nullptr;
    SyncCurrentGuestX18();
    return fn(obj, ivar);
}

void *GlobalBlockIsa()
{
    using DlsymFn = void *(*)(void *, const char *);
    static void *isa = nullptr;
    if (!isa) {
        auto dlsym = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"));
        if (dlsym) {
            SyncCurrentGuestX18();
            isa = dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "_NSConcreteGlobalBlock");
        }
    }
    return isa;
}

void InitGlobalBlock(GuestBlockLiteral &blk, void *invokeFn)
{
    blk.isa = GlobalBlockIsa();
    blk.flags = (1 << 28); // BLOCK_IS_GLOBAL
    blk.reserved = 0;
    blk.invoke = invokeFn;
    blk.descriptor = &gDragGlobalBlockDesc;
}

uint64_t MonotonicNowNs()
{
    struct timespec ts {};
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return static_cast<uint64_t>(ts.tv_sec) * 1000000000ULL + static_cast<uint64_t>(ts.tv_nsec);
}

void ClearActiveSession(DragState &st)
{
    st.activeSessionId = 0;
    st.pendingTouchCancel = false;
    st.enterDelivered = false;
    st.dropRequested = false;
    st.beginNs = 0;
    st.potentialOperation = 0;
    st.sourceWindow = nullptr;
    for (void *&p : st.capturedPreviews) {
        ReleaseObj(p);
    }
    st.capturedPreviews.clear();
    if (st.floatingPreview) {
        GuestSceneCalls calls;
        if (calls.lookup(st.floatingPreview, "removeFromSuperview")) {
            calls.callObject(st.floatingPreview, "removeFromSuperview");
        }
        ReleaseObj(st.floatingPreview);
    }
    ReleaseObj(st.dragEvent);
    ReleaseObj(st.destConn);
    ReleaseObj(st.sourceConn);
    ReleaseObj(st.itemCollection);
    ReleaseObj(st.itemProviders);
}

struct CGSizeLocal {
    double width;
    double height;
};
struct CGRectLocal {
    double x;
    double y;
    double width;
    double height;
};
struct CGAffineTransformLocal {
    double a, b, c, d, tx, ty;
};

void *FindIconContentLayer(GuestSceneCalls &calls, void *view, int depth, CGRectLocal &outBounds)
{
    if (!view || depth > 5) return nullptr;
    using GetRectFn = CGRectLocal (*)(void *, void *);
    if (depth == 0 && calls.lookup(view, "iconImageView")) {
        if (void *iv = calls.callObject(view, "iconImageView")) {
            if (void *layer = calls.lookup(iv, "layer") ? calls.callObject(iv, "layer") : nullptr) {
                if (calls.lookup(layer, "contents") && calls.callObject(layer, "contents")) {
                    if (auto gb = reinterpret_cast<GetRectFn>(calls.lookup(iv, "bounds"))) {
                        outBounds = gb(iv, calls.selector("bounds"));
                    }
                    return layer;
                }
            }
        }
    }
    if (void *layer = calls.lookup(view, "layer") ? calls.callObject(view, "layer") : nullptr) {
        if (calls.lookup(layer, "contents") && calls.callObject(layer, "contents")) {
            CGRectLocal b {};
            if (auto gb = reinterpret_cast<GetRectFn>(calls.lookup(view, "bounds"))) {
                b = gb(view, calls.selector("bounds"));
            }
            if (b.width >= 24.0 && b.height >= 24.0 && b.width <= 180.0 && b.height <= 180.0) {
                outBounds = b;
                return layer;
            }
        }
    }
    void *subs = calls.lookup(view, "subviews") ? calls.callObject(view, "subviews") : nullptr;
    if (!subs || !calls.lookup(subs, "count")) return nullptr;
    const uint64_t n = calls.callCount(subs, "count");
    using ObjAtIdxFn = void *(*)(void *, void *, uint64_t);
    auto objAt = reinterpret_cast<ObjAtIdxFn>(calls.lookup(subs, "objectAtIndex:"));
    if (!objAt) return nullptr;
    for (uint64_t i = 0; i < n; ++i) {
        void *sub = objAt(subs, calls.selector("objectAtIndex:"), i);
        if (void *found = FindIconContentLayer(calls, sub, depth + 1, outBounds)) {
            return found;
        }
    }
    return nullptr;
}

void CreateFloatingDragPreview(GuestSceneCalls &calls, DragState &st, void *srcView, double x, double y)
{
    if (!st.sourceWindow) return;
    using GetRectFn = CGRectLocal (*)(void *, void *);
    using HitTestFn = void *(*)(void *, void *, double, double, void *);
    void *targetView = srcView;
    if (calls.lookup(st.sourceWindow, "hitTest:withEvent:")) {
        if (void *hit = reinterpret_cast<HitTestFn>(calls.lookup(st.sourceWindow, "hitTest:withEvent:"))(
                st.sourceWindow, calls.selector("hitTest:withEvent:"), x, y, nullptr)) {
            void *cur = hit;
            void *best = hit;
            for (int depth = 0; cur && depth < 8; ++depth) {
                const char *cls = calls.getClassName(calls.getObjectClass(cur));
                if (cls && (std::strstr(cls, "SBIconView") != nullptr || std::strstr(cls, "IconView") != nullptr)) {
                    best = cur;
                    break;
                }
                if (auto gb = reinterpret_cast<GetRectFn>(calls.lookup(cur, "bounds"))) {
                    CGRectLocal b = gb(cur, calls.selector("bounds"));
                    if (b.width >= 32.0 && b.width <= 160.0 && b.height >= 32.0 && b.height <= 160.0) {
                        best = cur;
                    }
                }
                cur = calls.lookup(cur, "superview") ? calls.callObject(cur, "superview") : nullptr;
            }
            targetView = best;
        }
    }
    if (!targetView) return;

    CGRectLocal imgBounds {0, 0, 64.0, 64.0};
    void *srcLayer = FindIconContentLayer(calls, targetView, 0, imgBounds);
    if (!srcLayer) return;
    void *contents = calls.callObject(srcLayer, "contents");
    if (!contents) return;

    const double w = (imgBounds.width >= 24.0 && imgBounds.width <= 180.0) ? imgBounds.width : 64.0;
    const double h = (imgBounds.height >= 24.0 && imgBounds.height <= 180.0) ? imgBounds.height : 64.0;
    void *viewCls = calls.getClass("UIView");
    if (!viewCls) return;

    using InitFrameFn = void *(*)(void *, void *, CGRectLocal);
    using SetBoolFn = void (*)(void *, void *, bool);
    using SetDoubleFn = void (*)(void *, void *, double);
    using SetFloatFn = void (*)(void *, void *, float);
    using SetSizeFn = void (*)(void *, void *, CGSizeLocal);
    using SetTransformFn = void (*)(void *, void *, CGAffineTransformLocal);

    void *outer = calls.callObject(viewCls, "alloc");
    auto initFrame = reinterpret_cast<InitFrameFn>(calls.lookup(outer, "initWithFrame:"));
    if (!initFrame) { ReleaseObj(outer); return; }
    outer = initFrame(outer, calls.selector("initWithFrame:"), CGRectLocal{x - w * 0.5, y - h * 0.5, w, h});
    if (!outer) return;

    if (auto setUI = reinterpret_cast<SetBoolFn>(calls.lookup(outer, "setUserInteractionEnabled:"))) {
        setUI(outer, calls.selector("setUserInteractionEnabled:"), false);
    }
    if (void *outerLayer = calls.callObject(outer, "layer")) {
        if (auto setZ = reinterpret_cast<SetDoubleFn>(calls.lookup(outerLayer, "setZPosition:"))) {
            setZ(outerLayer, calls.selector("setZPosition:"), 10000.0);
        }
        if (auto setSO = reinterpret_cast<SetFloatFn>(calls.lookup(outerLayer, "setShadowOpacity:"))) {
            setSO(outerLayer, calls.selector("setShadowOpacity:"), 0.42f);
        }
        if (auto setSR = reinterpret_cast<SetDoubleFn>(calls.lookup(outerLayer, "setShadowRadius:"))) {
            setSR(outerLayer, calls.selector("setShadowRadius:"), 16.0);
        }
        if (auto setSOff = reinterpret_cast<SetSizeFn>(calls.lookup(outerLayer, "setShadowOffset:"))) {
            setSOff(outerLayer, calls.selector("setShadowOffset:"), CGSizeLocal{0.0, 10.0});
        }
    }

    void *inner = initFrame(calls.callObject(viewCls, "alloc"), calls.selector("initWithFrame:"), CGRectLocal{0.0, 0.0, w, h});
    if (inner) {
        if (auto setUI = reinterpret_cast<SetBoolFn>(calls.lookup(inner, "setUserInteractionEnabled:"))) {
            setUI(inner, calls.selector("setUserInteractionEnabled:"), false);
        }
        if (void *innerLayer = calls.callObject(inner, "layer")) {
            calls.callObjects(innerLayer, "setContents:", contents);
            if (calls.lookup(srcLayer, "contentsGravity") && calls.lookup(innerLayer, "setContentsGravity:")) {
                if (void *grav = calls.callObject(srcLayer, "contentsGravity")) {
                    calls.callObjects(innerLayer, "setContentsGravity:", grav);
                }
            }
            if (calls.lookup(srcLayer, "contentsScale") && calls.lookup(innerLayer, "setContentsScale:")) {
                using GetDoubleFn = double (*)(void *, void *);
                double sc = reinterpret_cast<GetDoubleFn>(calls.lookup(srcLayer, "contentsScale"))(
                    srcLayer, calls.selector("contentsScale"));
                if (sc >= 1.0 && sc <= 4.0) {
                    reinterpret_cast<SetDoubleFn>(calls.lookup(innerLayer, "setContentsScale:"))(
                        innerLayer, calls.selector("setContentsScale:"), sc);
                }
            }
            const double rad = (w < h ? w : h) * 0.235;
            if (auto setCR = reinterpret_cast<SetDoubleFn>(calls.lookup(innerLayer, "setCornerRadius:"))) {
                setCR(innerLayer, calls.selector("setCornerRadius:"), rad);
            }
            if (auto setMask = reinterpret_cast<SetBoolFn>(calls.lookup(innerLayer, "setMasksToBounds:"))) {
                setMask(innerLayer, calls.selector("setMasksToBounds:"), true);
            }
        }
        calls.callObjects(outer, "addSubview:", inner);
        ReleaseObj(inner);
    }

    if (auto setXf = reinterpret_cast<SetTransformFn>(calls.lookup(outer, "setTransform:"))) {
        setXf(outer, calls.selector("setTransform:"), CGAffineTransformLocal{1.14, 0.0, 0.0, 1.14, 0.0, 0.0});
    }
    calls.callObjects(st.sourceWindow, "addSubview:", outer);
    st.floatingPreview = outer; // +1 owned from alloc/init
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDrag",
        "Created floating drag preview=%{public}p size=(%{public}.1f,%{public}.1f) at (%{public}.1f,%{public}.1f)",
        outer, w, h, x, y);
}

void *BuildVisibleDroppedItems(const GuestSceneCalls &calls, const DragState &st)
{
    void *mArrCls = calls.getClass("NSMutableArray");
    void *visCls = calls.getClass("_DUIVisibleDroppedItem");
    if (!mArrCls || !visCls) return CreateGuestEmptyArray(calls);
    void *arr = calls.callObject(mArrCls, "array");
    if (!arr) return nullptr;

    uint64_t count = 1;
    if (st.itemCollection && calls.lookup(st.itemCollection, "items")) {
        void *items = calls.callObject(st.itemCollection, "items");
        if (items && calls.lookup(items, "count")) {
            const uint64_t c = calls.callCount(items, "count");
            if (c > 0) count = c;
        }
    }
    using SetIdxFn = void (*)(void *, void *, uint64_t);
    using SetPtFn = void (*)(void *, void *, double, double);
    for (uint64_t i = 0; i < count; ++i) {
        void *item = calls.callObject(calls.callObject(visCls, "alloc"), "init");
        if (!item) continue;
        if (void *imp = calls.lookup(item, "setItemIndex:")) {
            reinterpret_cast<SetIdxFn>(imp)(item, calls.selector("setItemIndex:"), i);
        }
        if (void *imp = calls.lookup(item, "setCenter:")) {
            reinterpret_cast<SetPtFn>(imp)(item, calls.selector("setCenter:"), st.lastX, st.lastY);
        }
        if (i < st.capturedPreviews.size() && st.capturedPreviews[i]) {
            void *pair = st.capturedPreviews[i];
            void *preview = calls.lookup(pair, "preview") ? calls.callObject(pair, "preview") : nullptr;
            void *imgComp = calls.lookup(pair, "imageComponent") ? calls.callObject(pair, "imageComponent") : nullptr;
            if (preview && calls.lookup(item, "setPreview:")) {
                calls.callObjects(item, "setPreview:", preview);
            }
            if (imgComp && calls.lookup(item, "setImageComponent:")) {
                calls.callObjects(item, "setImageComponent:", imgComp);
            }
        }
        calls.callObjects(arr, "addObject:", item);
        ReleaseObj(item);
    }
    return arr;
}

void UpdateDragPreviewWindowPositions(const GuestSceneCalls &calls, void *application, double x, double y)
{
    if (!application) return;
    void *winCls = calls.getClass("UIWindow");
    void *windows = nullptr;
    if (winCls && calls.lookup(winCls, "allWindowsIncludingInternalWindows:onlyVisibleWindows:")) {
        using AllWinsFn = void *(*)(void *, void *, bool, bool);
        windows = reinterpret_cast<AllWinsFn>(calls.lookup(winCls, "allWindowsIncludingInternalWindows:onlyVisibleWindows:"))(
            winCls, calls.selector("allWindowsIncludingInternalWindows:onlyVisibleWindows:"), true, false);
    }
    if (!windows && calls.lookup(application, "windows")) {
        windows = calls.callObject(application, "windows");
    }
    if (!windows || !calls.lookup(windows, "count")) return;
    const uint64_t wCount = calls.callCount(windows, "count");
    using ObjAtIdxFn = void *(*)(void *, void *, uint64_t);
    using SetPtFn = void (*)(void *, void *, double, double);
    using SetBoolFn = void (*)(void *, void *, bool);
    auto objAt = reinterpret_cast<ObjAtIdxFn>(calls.lookup(windows, "objectAtIndex:"));
    if (!objAt) return;
    for (uint64_t i = 0; i < wCount; ++i) {
        void *w = objAt(windows, calls.selector("objectAtIndex:"), i);
        if (!w) continue;
        const char *clsName = calls.getClassName(calls.getObjectClass(w));
        if (!clsName || std::strstr(clsName, "DragPreviewWindow") == nullptr) continue;
        if (void *setHidden = calls.lookup(w, "setHidden:")) {
            reinterpret_cast<SetBoolFn>(setHidden)(w, calls.selector("setHidden:"), false);
        }
        void *container = calls.lookup(w, "_iconDragPreviewContainerView")
            ? calls.callObject(w, "_iconDragPreviewContainerView")
            : w;
        void *subs = (container && calls.lookup(container, "subviews"))
            ? calls.callObject(container, "subviews") : nullptr;
        if (!subs || !calls.lookup(subs, "count")) continue;
        const uint64_t sCount = calls.callCount(subs, "count");
        auto subAt = reinterpret_cast<ObjAtIdxFn>(calls.lookup(subs, "objectAtIndex:"));
        if (!subAt) continue;
        for (uint64_t j = 0; j < sCount; ++j) {
            void *platter = subAt(subs, calls.selector("objectAtIndex:"), j);
            if (!platter) continue;
            if (void *setCenter = calls.lookup(platter, "setCenter:")) {
                reinterpret_cast<SetPtFn>(setCenter)(platter, calls.selector("setCenter:"), x, y);
            }
        }
    }
}

void DispatchDragSample(GuestSceneCalls &calls, DragState &st, void *window, void *application,
                        double x, double y, bool isEnter, bool isEnd)
{
    if (!st.activeSessionId || !window || !application) return;
    if (!st.dragEvent) {
        void *evCls = calls.getClass("UIDragEvent");
        if (!evCls) return;
        void *env = GetIvarObj(calls, application, "_eventEnvironment");
        void *allocEv = calls.callObject(evCls, "alloc");
        void *initImp = calls.lookup(allocEv, "initWithDragSessionID:environment:");
        if (!initImp) return;
        using InitEvFn = void *(*)(void *, void *, uint32_t, void *);
        void *ev = reinterpret_cast<InitEvFn>(initImp)(
            allocEv, calls.selector("initWithDragSessionID:environment:"), st.activeSessionId, env);
        if (!ev) return;
        st.dragEvent = ev; // already owned (+1 from alloc/init)
    }

    void *sampleCls = calls.getClass("_UIDragEventSample");
    if (!sampleCls) return;
    void *sample = calls.callObject(calls.callObject(sampleCls, "alloc"), "init");
    if (!sample) return;

    uint32_t ctxId = 1;
    if (calls.lookup(window, "_contextId")) {
        using CtxIdFn = uint32_t (*)(void *, void *);
        ctxId = reinterpret_cast<CtxIdFn>(calls.lookup(window, "_contextId"))(
            window, calls.selector("_contextId"));
    }
    const CAPoint3D pt {x, y, 0.0};
    SetIvarObj(calls, sample, "_window", window);
    WriteIvarPod(calls, sample, "_locationInWindow", pt);
    WriteIvarPod(calls, sample, "_sceneLocation", pt);
    WriteIvarPod(calls, sample, "_isApplicationEnter", isEnter);
    WriteIvarPod(calls, sample, "_isApplicationWithin", !isEnd);
    WriteIvarPod(calls, sample, "_isApplicationExit", false);
    WriteIvarPod(calls, sample, "_isDragEnd", isEnd);
    WriteIvarPod(calls, sample, "_hasBeenDelivered", false);
    WriteIvarPod(calls, sample, "_windowServerHitTestContextID", ctxId);

    SetIvarObj(calls, st.dragEvent, "_currentSample", sample);
    ReleaseObj(sample);

    // _sendIfNeeded internally calls _updateFromCurrentSample,
    // _updateGesturesFromCurrentSample, and [UIApp sendEvent:self] in exact
    // order. Calling the _update* helpers beforehand double-advances
    // _beginningGestureRecognizers before sendEvent: can deliver Began!
    if (calls.lookup(st.dragEvent, "_sendIfNeeded")) {
        calls.callObject(st.dragEvent, "_sendIfNeeded");
    } else {
        if (calls.lookup(st.dragEvent, "_updateFromCurrentSample")) {
            calls.callObject(st.dragEvent, "_updateFromCurrentSample");
        }
        if (calls.lookup(st.dragEvent, "_updateGesturesFromCurrentSample")) {
            calls.callObject(st.dragEvent, "_updateGesturesFromCurrentSample");
        }
        calls.callObjects(application, "sendEvent:", st.dragEvent);
    }
    // Ensure in-app _sessionSource/_sessionDestination have valid operation masks
    // and dataOwner=0 so actualDragOperationForProposedDragOperation: accepts Move/Copy!
    if (void *dest = calls.lookup(st.dragEvent, "_sessionDestination")
            ? calls.callObject(st.dragEvent, "_sessionDestination") : nullptr) {
        uint64_t destOut = 0;
        int64_t destOwner = 0;
        ReadIvarPod(calls, dest, "_outsideAppSourceOperationMask", destOut);
        ReadIvarPod(calls, dest, "_sourceDataOwner", destOwner);
        void *sessSrc = GetIvarObj(calls, dest, "_sessionSource");
        uint64_t srcIn = 0, srcOut = 0;
        if (sessSrc) {
            ReadIvarPod(calls, sessSrc, "_withinAppSourceOperationMask", srcIn);
            ReadIvarPod(calls, sessSrc, "_outsideAppSourceOperationMask", srcOut);
        }
        if (isEnter) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDrag",
                "masks enter: sessSrc=%{public}p srcIn=0x%{public}llx srcOut=0x%{public}llx destOut=0x%{public}llx owner=%{public}lld",
                sessSrc, (unsigned long long)srcIn, (unsigned long long)srcOut,
                (unsigned long long)destOut, (long long)destOwner);
        }
        const uint64_t validOps = 0x15ULL; // Copy(1) | Generic(4) | Move(0x10)
        if (sessSrc && srcIn == 0) {
            WriteIvarPod(calls, sessSrc, "_withinAppSourceOperationMask", validOps);
        }
        if (sessSrc && srcOut == 0) {
            WriteIvarPod(calls, sessSrc, "_outsideAppSourceOperationMask", validOps);
        }
        if (destOut == 0) {
            WriteIvarPod(calls, dest, "_outsideAppSourceOperationMask", validOps);
        }
        if (destOwner != 0) {
            const int64_t zero = 0;
            WriteIvarPod(calls, dest, "_sourceDataOwner", zero);
        }
    }
    static uint32_t sampleLogCount = 0;
    if (isEnter || isEnd || (++sampleLogCount % 20 == 1)) {
        void *hitView = calls.lookup(st.dragEvent, "_hitTestedView")
            ? calls.callObject(st.dragEvent, "_hitTestedView") : nullptr;
        const char *hitCls = hitView ? calls.getClassName(calls.getObjectClass(hitView)) : "nil";
        void *dest = calls.lookup(st.dragEvent, "_sessionDestination")
            ? calls.callObject(st.dragEvent, "_sessionDestination") : nullptr;
        const bool hasActive = calls.lookup(st.dragEvent, "hasActiveGestureRecognizers")
            ? (calls.callCount(st.dragEvent, "hasActiveGestureRecognizers") != 0) : false;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDrag",
            "sample sid=%{public}u enter=%{public}d end=%{public}d pt=(%{public}.1f,%{public}.1f) hit=%{public}s activeGR=%{public}d dest=%{public}p potOp=%{public}llu",
            st.activeSessionId, isEnter ? 1 : 0, isEnd ? 1 : 0, x, y, hitCls ? hitCls : "nil",
            hasActive ? 1 : 0, dest, (unsigned long long)st.potentialOperation);
    }
}

void CapturePreviewReply(void *, void *previews, void *)
{
    GuestX18Guard guard;
    if (!previews) return;
    auto &st = gDrag.current();
    GuestSceneCalls calls;
    if (!calls.lookup(previews, "count")) return;
    const uint64_t n = calls.callCount(previews, "count");
    using ObjAtIdxFn = void *(*)(void *, void *, uint64_t);
    auto objAt = reinterpret_cast<ObjAtIdxFn>(calls.lookup(previews, "objectAtIndex:"));
    if (!objAt) return;
    for (void *&p : st.capturedPreviews) ReleaseObj(p);
    st.capturedPreviews.clear();
    for (uint64_t i = 0; i < n; ++i) {
        void *item = objAt(previews, calls.selector("objectAtIndex:"), i);
        if (item) st.capturedPreviews.push_back(RetainObj(item));
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDrag",
        "Captured %{public}zu drag previews from source provider", st.capturedPreviews.size());
}

// ---------------- _UIDruidSourceConnection Hooks ----------------

void *HookSrcInit(void *self, void *)
{
    GuestX18Guard guard;
    // Skip creating a dead NSXPCConnection & watchdog timer; return self cleanly.
    return self;
}

bool HookSrcIsCancelled(void *, void *)
{
    GuestX18Guard guard;
    return gDrag.current().activeSessionId == 0;
}

void HookSrcTakeMasks(void *, void *, uint64_t inside, uint64_t outside, bool)
{
    GuestX18Guard guard;
    auto &st = gDrag.current();
    st.insideMask = inside ? inside : 0x15ULL;
    st.outsideMask = outside ? outside : 0x15ULL;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDrag",
        "takeSourceOperationMasks raw=(0x%{public}llx,0x%{public}llx) eff=(0x%{public}llx,0x%{public}llx)",
        (unsigned long long)inside, (unsigned long long)outside,
        (unsigned long long)st.insideMask, (unsigned long long)st.outsideMask);
}

void HookSrcBeginDrag(void *self, void *, void *config, void *completion)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    auto &st = gDrag.current();
    if (st.activeSessionId != 0) {
        ClearActiveSession(st);
    }

    const uint32_t sid = st.nextSessionId++;
    st.activeSessionId = sid;
    st.pendingTouchCancel = true;
    st.enterDelivered = false;
    st.dropRequested = false;
    st.beginNs = MonotonicNowNs();
    st.potentialOperation = 0;
    st.insideMask = 0xffffffffULL;
    st.outsideMask = 0xffffffffULL;
    st.sourceConn = RetainObj(self);

    void *mArrCls = calls.getClass("NSMutableArray");
    void *providers = mArrCls ? RetainObj(calls.callObject(mArrCls, "array")) : nullptr;
    void *nsItemProviderCls = calls.getClass("NSItemProvider");
    void *cfgItems = (config && calls.lookup(config, "items"))
        ? calls.callObject(config, "items") : nullptr;
    const uint64_t nCfg = (cfgItems && calls.lookup(cfgItems, "count"))
        ? calls.callCount(cfgItems, "count") : 0;
    using ObjAtIdxFn = void *(*)(void *, void *, uint64_t);
    auto objAt = (cfgItems && calls.lookup(cfgItems, "objectAtIndex:"))
        ? reinterpret_cast<ObjAtIdxFn>(calls.lookup(cfgItems, "objectAtIndex:")) : nullptr;

    void *itemCol = (config && calls.lookup(config, "itemCollection"))
        ? calls.callObject(config, "itemCollection") : nullptr;
    uint64_t existingCount = 0;
    if (itemCol && calls.lookup(itemCol, "items")) {
        if (void *arr = calls.callObject(itemCol, "items")) {
            existingCount = calls.lookup(arr, "count") ? calls.callCount(arr, "count") : 0;
        }
    }

    const uint64_t countToBuild = nCfg > 0 ? nCfg : (existingCount > 0 ? existingCount : 1);
    void *pbColCls = calls.getClass("PBItemCollection");
    void *pbItemCls = calls.getClass("PBItem");
    void *pbItems = mArrCls ? calls.callObject(mArrCls, "array") : nullptr;
    const char *firstCfgCls = "none";

    for (uint64_t i = 0; i < countToBuild; ++i) {
        void *dragItem = (objAt && i < nCfg)
            ? objAt(cfgItems, calls.selector("objectAtIndex:"), i) : nullptr;
        if (i == 0 && dragItem) {
            firstCfgCls = calls.getClassName(calls.getObjectClass(dragItem));
        }
        void *provider = (dragItem && calls.lookup(dragItem, "itemProvider"))
            ? calls.callObject(dragItem, "itemProvider") : nullptr;
        bool ownFallbackProvider = false;
        if (!provider && nsItemProviderCls) {
            provider = calls.callObject(calls.callObject(nsItemProviderCls, "alloc"), "init");
            ownFallbackProvider = (provider != nullptr);
        }
        if (providers && provider) {
            calls.callObjects(providers, "addObject:", provider);
        }

        if (!(itemCol && existingCount > 0) && pbItemCls && pbItems) {
            void *pbItem = nullptr;
            if (provider) {
                void *allocItem = calls.callObject(pbItemCls, "alloc");
                if (allocItem && calls.lookup(allocItem, "initWithNSItemProvider:")) {
                    pbItem = calls.callObjects(allocItem, "initWithNSItemProvider:", provider);
                } else if (allocItem) {
                    ReleaseObj(allocItem);
                }
            }
            if (!pbItem) {
                pbItem = calls.callObject(calls.callObject(pbItemCls, "alloc"), "init");
            }
            if (pbItem) {
                if (dragItem && calls.lookup(dragItem, "localObject") && calls.lookup(pbItem, "setLocalObject:")) {
                    if (void *lo = calls.callObject(dragItem, "localObject")) {
                        calls.callObjects(pbItem, "setLocalObject:", lo);
                    }
                }
                calls.callObjects(pbItems, "addObject:", pbItem);
                ReleaseObj(pbItem);
            }
        }
        if (ownFallbackProvider) {
            ReleaseObj(provider);
        }
    }
    st.itemProviders = providers;

    if (itemCol && existingCount > 0) {
        st.itemCollection = RetainObj(itemCol);
    } else if (pbColCls) {
        void *allocCol = calls.callObject(pbColCls, "alloc");
        if (allocCol && pbItems && calls.lookup(allocCol, "initWithItems:")) {
            st.itemCollection = calls.callObjects(allocCol, "initWithItems:", pbItems); // +1 owned
        } else if (allocCol) {
            st.itemCollection = calls.callObject(allocCol, "init"); // +1 owned
        }
        existingCount = (st.itemCollection && calls.lookup(st.itemCollection, "items"))
            ? calls.callCount(calls.callObject(st.itemCollection, "items"), "count") : 0;
    }

    void *srcView = (config && calls.lookup(config, "sourceView"))
        ? calls.callObject(config, "sourceView") : nullptr;
    st.sourceWindow = (srcView && calls.lookup(srcView, "window"))
        ? calls.callObject(srcView, "window") : nullptr;

    // Capture a crisp floating drag preview BEFORE completion hides the original icon!
    CreateFloatingDragPreview(calls, st, srcView, st.lastX, st.lastY);

    const uint64_t provCount = (st.itemProviders && calls.lookup(st.itemProviders, "count"))
        ? calls.callCount(st.itemProviders, "count") : 0;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDrag",
        "beginDrag sessionId=%{public}u itemCol=%{public}p pbItems=%{public}llu cfgItems=%{public}llu(%{public}s) providers=%{public}llu srcWin=%{public}p pt=(%{public}.1f,%{public}.1f)",
        sid, st.itemCollection, (unsigned long long)existingCount, (unsigned long long)nCfg,
        firstCfgCls ? firstCfgCls : "nil", (unsigned long long)provCount, st.sourceWindow, st.lastX, st.lastY);

    // 1. Invoke source completion(sessionId, itemCollection) FIRST so UIKit
    //    finishes _didBeginDrag / sessionWillBegin / takeInsideAppSourceOperationMask:.
    if (completion) {
        auto *lit = static_cast<GuestBlockLiteral *>(completion);
        const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
        if (fnAddr) {
            SyncCurrentGuestX18();
            using CompFn = void (*)(void *, uint32_t, void *);
            reinterpret_cast<CompFn>(fnAddr)(completion, sid, st.itemCollection);
        }
    }

    // 2. Request initial drag previews so SBIconDragManager prepares its platter view
    void *previewBlk = calls.lookup(self, "dragPreviewProviderBlock")
        ? calls.callObject(self, "dragPreviewProviderBlock") : nullptr;
    if (previewBlk) {
        void *idxCls = calls.getClass("NSIndexSet");
        void *idxSet = nullptr;
        if (idxCls && calls.lookup(idxCls, "indexSetWithIndex:")) {
            using IdxFn = void *(*)(void *, void *, uint64_t);
            idxSet = reinterpret_cast<IdxFn>(calls.lookup(idxCls, "indexSetWithIndex:"))(
                idxCls, calls.selector("indexSetWithIndex:"), 0ULL);
        }
        static GuestBlockLiteral replyBlk {};
        InitGlobalBlock(replyBlk, reinterpret_cast<void *>(CapturePreviewReply));
        if (idxSet && replyBlk.isa) {
            InvokeBlockTwoPtrs(previewBlk, idxSet, &replyBlk);
        }
    }
    // Defer the initial enter UIDragEvent to the first Move in DeliverDragTouch
    // so UIKit's _UIInternalDraggingSessionSource has finished _didBeginDrag,
    // registered itself with _UIDragManager, and sent its real operation masks.
}

void FinishSessionCancelled(GuestSceneCalls &calls, DragState &st)
{
    void *src = RetainObj(st.sourceConn);
    void *dst = RetainObj(st.destConn);
    void *visItems = BuildVisibleDroppedItems(calls, st);
    ClearActiveSession(st);

    static GuestBlockLiteral noopBlk {};
    InitGlobalBlock(noopBlk, reinterpret_cast<void *>(DragNoopBlockInvoke));

    if (src) {
        void *handOff = calls.lookup(src, "handOffCancelledItemsBlock")
            ? calls.callObject(src, "handOffCancelledItemsBlock") : nullptr;
        if (handOff && visItems && noopBlk.isa) {
            InvokeBlockThreePtrs(handOff, visItems, nullptr, &noopBlk);
        }
        void *comp = calls.lookup(src, "dragCompletionBlock")
            ? calls.callObject(src, "dragCompletionBlock") : nullptr;
        if (comp) {
            auto *lit = static_cast<GuestBlockLiteral *>(comp);
            const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
            if (fnAddr) {
                SyncCurrentGuestX18();
                using DoneFn = void (*)(void *, int64_t, uint64_t);
                reinterpret_cast<DoneFn>(fnAddr)(comp, 1LL, 0ULL);
            }
        }
        ReleaseObj(src);
    }
    if (dst) {
        void *endBlk = calls.lookup(dst, "dragEndBlock")
            ? calls.callObject(dst, "dragEndBlock") : nullptr;
        if (endBlk) {
            auto *lit = static_cast<GuestBlockLiteral *>(endBlk);
            const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
            if (fnAddr) {
                SyncCurrentGuestX18();
                using EndFn = void (*)(void *, bool);
                reinterpret_cast<EndFn>(fnAddr)(endBlk, false);
            }
        }
        ReleaseObj(dst);
    }
}

void HookSrcCancelDrag(void *, void *)
{
    GuestX18Guard guard;
    auto &st = gDrag.current();
    if (st.activeSessionId == 0) return;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDrag",
        "cancelDrag sessionId=%{public}u", st.activeSessionId);
    GuestSceneCalls calls;
    FinishSessionCancelled(calls, st);
}

// ---------------- _UIDruidDestinationConnection Hooks ----------------

void *HookDestInit(void *self, void *, uint32_t sessionId, bool systemPolicy)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    WriteIvarPod(calls, self, "_sessionIdentifier", sessionId);
    WriteIvarPod(calls, self, "_systemPolicy", systemPolicy);
    int64_t state = 1;
    WriteIvarPod(calls, self, "_state", state);
    return self;
}

void HookDestConnect(void *self, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    auto &st = gDrag.current();
    uint32_t sid = 0;
    ReadIvarPod(calls, self, "_sessionIdentifier", sid);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDrag",
        "dest connect sid=%{public}u active=%{public}u itemCol=%{public}p",
        sid, st.activeSessionId, st.itemCollection);
    if (st.activeSessionId == 0 || (sid != 0 && sid != st.activeSessionId)) return;

    ReleaseObj(st.destConn);
    st.destConn = RetainObj(self);
    int64_t state = 2;
    WriteIvarPod(calls, self, "_state", state);

    void *connBlk = calls.lookup(self, "connectionBlock")
        ? calls.callObject(self, "connectionBlock") : nullptr;
    if (connBlk) {
        auto *lit = static_cast<GuestBlockLiteral *>(connBlk);
        const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
        if (fnAddr) {
            SyncCurrentGuestX18();
            using ConnFn = void (*)(void *, void *, void *, uint64_t, int64_t);
            reinterpret_cast<ConnFn>(fnAddr)(connBlk, st.itemCollection, st.itemProviders, st.outsideMask, 0LL);
        }
    }
}

void HookDestTakePotentialDrop(void *, void *, void *potentialDrop)
{
    GuestX18Guard guard;
    if (!potentialDrop) return;
    GuestSceneCalls calls;
    auto &st = gDrag.current();
    bool forbidden = false;
    uint64_t op = 0;
    if (calls.lookup(potentialDrop, "forbidden")) {
        using BoolFn = bool (*)(void *, void *);
        forbidden = reinterpret_cast<BoolFn>(calls.lookup(potentialDrop, "forbidden"))(
            potentialDrop, calls.selector("forbidden"));
    }
    if (calls.lookup(potentialDrop, "operation")) {
        op = calls.callCount(potentialDrop, "operation");
    }
    st.potentialOperation = forbidden ? 0ULL : op;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDrag",
        "dest takePotentialDrop op=%{public}llu forbidden=%{public}d",
        (unsigned long long)op, forbidden ? 1 : 0);
}

void HookDestRequestVisibleItems(void *, void *, void *replyBlock)
{
    GuestX18Guard guard;
    if (!replyBlock) return;
    GuestSceneCalls calls;
    auto &st = gDrag.current();
    void *items = BuildVisibleDroppedItems(calls, st);
    InvokeBlockVoidPtr(replyBlock, items);
}

void HookDestRequestDrop(void *self, void *, uint64_t operation, void *)
{
    GuestX18Guard guard;
    GuestSceneCalls calls;
    auto &st = gDrag.current();
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDrag",
        "dest requestDropWithOperation=%{public}llu active=%{public}u",
        (unsigned long long)operation, st.activeSessionId);
    st.dropRequested = true;

    void *src = RetainObj(st.sourceConn);
    void *dst = RetainObj(self);
    void *itemCol = RetainObj(st.itemCollection);
    void *providers = RetainObj(st.itemProviders);
    void *visItems = BuildVisibleDroppedItems(calls, st);
    ClearActiveSession(st);

    static GuestBlockLiteral noopBlk {};
    InitGlobalBlock(noopBlk, reinterpret_cast<void *>(DragNoopBlockInvoke));

    // 1. Perform drop on destination
    void *dropBlk = calls.lookup(dst, "dropPerformBlock")
        ? calls.callObject(dst, "dropPerformBlock") : nullptr;
    if (dropBlk) {
        auto *lit = static_cast<GuestBlockLiteral *>(dropBlk);
        const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
        if (fnAddr) {
            void *outLayerCtx = nullptr;
            SyncCurrentGuestX18();
            using DropFn = void (*)(void *, void *, void *, void *, void **);
            reinterpret_cast<DropFn>(fnAddr)(dropBlk, itemCol, providers, visItems, &outLayerCtx);
        }
    }

    // 2. Hand off dropped items for set-down animation
    void *handOff = calls.lookup(dst, "handOffDroppedItemsBlock")
        ? calls.callObject(dst, "handOffDroppedItemsBlock") : nullptr;
    if (handOff && visItems && noopBlk.isa) {
        InvokeBlockThreePtrs(handOff, visItems, nullptr, &noopBlk);
    }

    // 3. Complete source & destination sessions
    if (src) {
        void *comp = calls.lookup(src, "dragCompletionBlock")
            ? calls.callObject(src, "dragCompletionBlock") : nullptr;
        if (comp) {
            auto *lit = static_cast<GuestBlockLiteral *>(comp);
            const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
            if (fnAddr) {
                SyncCurrentGuestX18();
                using DoneFn = void (*)(void *, int64_t, uint64_t);
                reinterpret_cast<DoneFn>(fnAddr)(comp, 0LL, operation);
            }
        }
        void *xfer = calls.lookup(src, "dataTransferFinishedBlock")
            ? calls.callObject(src, "dataTransferFinishedBlock") : nullptr;
        if (xfer) InvokeVoidBlock(xfer);
        ReleaseObj(src);
    }
    void *endBlk = calls.lookup(dst, "dragEndBlock")
        ? calls.callObject(dst, "dragEndBlock") : nullptr;
    if (endBlk) {
        auto *lit = static_cast<GuestBlockLiteral *>(endBlk);
        const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
        if (fnAddr) {
            SyncCurrentGuestX18();
            using EndFn = void (*)(void *, bool);
            reinterpret_cast<EndFn>(fnAddr)(endBlk, true);
        }
    }
    ReleaseObj(dst);
    ReleaseObj(itemCol);
    ReleaseObj(providers);
}

void HookDestSawDragEnd(void *self, void *)
{
    GuestX18Guard guard;
    auto &st = gDrag.current();
    if (st.activeSessionId == 0 || st.dropRequested) return;
    if (st.potentialOperation != 0) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDrag",
            "dest sawDragEndEvent promoting potentialOp=%{public}llu to drop sessionId=%{public}u",
            (unsigned long long)st.potentialOperation, st.activeSessionId);
        HookDestRequestDrop(self, nullptr, st.potentialOperation, nullptr);
        return;
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDrag",
        "dest sawDragEndEvent (no drop requested) sessionId=%{public}u", st.activeSessionId);
    GuestSceneCalls calls;
    FinishSessionCancelled(calls, st);
}

} // namespace

void ResetDragKit()
{
    auto &st = gDrag.current();
    ClearActiveSession(st);
    gDrag.eraseCurrent();
}

bool InstallDragKit(GuestSceneCalls &calls)
{
    auto &st = gDrag.current();
    if (st.installed) return false;
    void *srcCls = calls.getClass("_UIDruidSourceConnection");
    void *dstCls = calls.getClass("_UIDruidDestinationConnection");
    if (!srcCls || !dstCls) return false;

    st.origSrcInit = SwizzleInstanceMethod(calls, srcCls, "init", reinterpret_cast<void *>(HookSrcInit));
    SwizzleInstanceMethod(calls, srcCls, "isCancelled", reinterpret_cast<void *>(HookSrcIsCancelled));
    SwizzleInstanceMethod(calls, srcCls, "beginDragWithConfiguration:completion:", reinterpret_cast<void *>(HookSrcBeginDrag));
    SwizzleInstanceMethod(calls, srcCls, "takeInsideAppSourceOperationMask:outsideAppSourceOperationMask:prefersFullSizePreview:", reinterpret_cast<void *>(HookSrcTakeMasks));
    SwizzleInstanceMethod(calls, srcCls, "cancelDrag", reinterpret_cast<void *>(HookSrcCancelDrag));
    SwizzleInstanceMethod(calls, srcCls, "dirtyItems:", reinterpret_cast<void *>(HookNoopArg));
    SwizzleInstanceMethod(calls, srcCls, "dragDidExitApp", reinterpret_cast<void *>(HookNoopVoid));

    st.origDestInit = SwizzleInstanceMethod(calls, dstCls, "initWithSessionIdentifier:systemPolicy:", reinterpret_cast<void *>(HookDestInit));
    SwizzleInstanceMethod(calls, dstCls, "connect", reinterpret_cast<void *>(HookDestConnect));
    SwizzleInstanceMethod(calls, dstCls, "takePotentialDrop:", reinterpret_cast<void *>(HookDestTakePotentialDrop));
    SwizzleInstanceMethod(calls, dstCls, "requestVisibleItems:", reinterpret_cast<void *>(HookDestRequestVisibleItems));
    SwizzleInstanceMethod(calls, dstCls, "requestDropWithOperation:layerContext:", reinterpret_cast<void *>(HookDestRequestDrop));
    SwizzleInstanceMethod(calls, dstCls, "sawDragEndEvent", reinterpret_cast<void *>(HookDestSawDragEnd));
    SwizzleInstanceMethod(calls, dstCls, "dirtyItems:", reinterpret_cast<void *>(HookNoopArg));
    SwizzleInstanceMethod(calls, dstCls, "enableKeyboardIfNeeded", reinterpret_cast<void *>(HookNoopVoid));

    st.installed = true;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDrag",
        "Installed universal UIKit DragKit coordinator (_UIDruidSourceConnection <-> _UIDruidDestinationConnection)");
    return true;
}

void NoteDragTouchLocation(double x, double y)
{
    auto &st = gDrag.current();
    st.lastX = x;
    st.lastY = y;
}

bool IsDragSessionActive()
{
    return gDrag.current().activeSessionId != 0;
}

bool ConsumePendingDragTouchCancel()
{
    auto &st = gDrag.current();
    if (!st.pendingTouchCancel) return false;
    st.pendingTouchCancel = false;
    return true;
}

bool DeliverDragTouch(GuestSceneCalls &calls, void *window, void *application,
                      uint32_t touchType, double x, double y)
{
    auto &st = gDrag.current();
    if (st.activeSessionId == 0) return false;
    st.lastX = x;
    st.lastY = y;

    void *targetWin = st.sourceWindow ? st.sourceWindow : window;
    if (touchType == 2) {
        // Move floating drag preview immediately on every frame so it glides at 120Hz under finger.
        if (st.floatingPreview && calls.lookup(st.floatingPreview, "setCenter:")) {
            using SetPtFn = void (*)(void *, void *, double, double);
            reinterpret_cast<SetPtFn>(calls.lookup(st.floatingPreview, "setCenter:"))(
                st.floatingPreview, calls.selector("setCenter:"), x, y);
        }
        // Wait 160ms after beginDrag so UIKit's async _didBeginDrag /
        // SBIconDragManager sessionWillBegin: (~90ms) finishes registering the
        // session BEFORE the first enter=1 UIDragEvent enters SBIconListView.
        if (!st.enterDelivered && st.beginNs != 0 &&
            MonotonicNowNs() < st.beginNs + 160000000ULL) {
            return true;
        }
        // Move
        const bool isEnter = !st.enterDelivered;
        st.enterDelivered = true;
        DispatchDragSample(calls, st, targetWin, application, x, y, isEnter, false);
        UpdateDragPreviewWindowPositions(calls, application, x, y);
        return true;
    }
    if (touchType == 1 || touchType == 3) {
        // Up or Cancel -> deliver drag end sample
        DispatchDragSample(calls, st, targetWin, application, x, y, false, true);
        if (st.activeSessionId != 0) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDrag",
                "Ending drag session %{public}u after drag-end sample (potentialOp=%{public}llu)",
                st.activeSessionId, (unsigned long long)st.potentialOperation);
            if (st.potentialOperation != 0 && st.destConn) {
                HookDestRequestDrop(st.destConn, nullptr, st.potentialOperation, nullptr);
            } else {
                FinishSessionCancelled(calls, st);
            }
        }
        return true;
    }
    return false;
}

} // namespace hm::probe::kits
#else
namespace hm::probe::kits {
bool InstallDragKit(GuestSceneCalls &) { return false; }
void ResetDragKit() {}
void NoteDragTouchLocation(double, double) {}
bool IsDragSessionActive() { return false; }
bool DeliverDragTouch(GuestSceneCalls &, void *, void *, uint32_t, double, double) { return false; }
bool ConsumePendingDragTouchCancel() { return false; }
} // namespace hm::probe::kits
#endif
