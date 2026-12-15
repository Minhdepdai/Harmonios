// Clean, minimal VPM 80%-translucent glass & rounded-corner RunLoop observer (MVP).
// - Disables heavy CABackdropLayer / CASDFLayer blur filters for maximum FPS.
// - Applies a crisp 80%-opacity translucent tint (light/dark mode aware) instead of
//   multi-pass GPU blur, with zero mid-pass encoder splits or sentinel textures.
// - Propagates continuous rounded-corner clipping onto CALayerHost & WidgetWindow.
// - Never hides content-hosting layers or covers widgets / status-bar trackers.

#include "internal.h"
#include "scene.h"
#include "../../graphics/ca_layer_renderer.h"
#include "../../graphics/ca_renderer_state.h"

#include <cmath>
#include <cstring>
#include <vector>

namespace hm::probe {

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace {

using GetRectFn = hm::graphics::CGRect (*)(void *, void *);
using GetDoubleFn = double (*)(void *, void *);
using SetDoubleFn = void (*)(void *, void *, double);

void *GuestSymbol(const char *name) {
    using DlsymFn = void *(*)(void *, const char *);
    static thread_local uint64_t s_cacheBase = 0;
    static thread_local DlsymFn s_dlsym = nullptr;
    const uint64_t base = CurrentSession().g_guestBegin;
    if (s_cacheBase != base) {
        s_cacheBase = base;
        s_dlsym = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"));
    }
    if (!s_dlsym) return nullptr;
    SyncCurrentGuestX18();
    void *sym = s_dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name);
    SyncCurrentGuestX18();
    return sym;
}

struct WithoutLayerActions {
    GuestSceneCalls &calls;
    void *txCls = nullptr;
    explicit WithoutLayerActions(GuestSceneCalls &c) : calls(c), txCls(c.getClass("CATransaction")) {
        if (txCls) {
            calls.callObject(txCls, "begin");
            calls.callObjects(txCls, "setDisableActions:", reinterpret_cast<void *>(1));
        }
    }
    ~WithoutLayerActions() {
        if (txCls) calls.callObject(txCls, "commit");
    }
};

void *GetTranslucentColor(bool dark) {
    static thread_local uint64_t s_guest = 0;
    static thread_local void *s_light = nullptr;
    static thread_local void *s_dark = nullptr;
    const uint64_t base = CurrentSession().g_guestBegin;
    if (s_guest != base) {
        s_guest = base;
        s_light = nullptr;
        s_dark = nullptr;
    }
    void *&slot = dark ? s_dark : s_light;
    if (slot) return slot;

    using CreateColor = void *(*)(double, double, double, double);
    const auto createRgb = reinterpret_cast<CreateColor>(GuestSymbol("CGColorCreateGenericRGB"));
    if (!createRgb) return nullptr;
    // 80% translucent material tint (light mode soft frosted white, dark mode charcoal).
    slot = dark ? createRgb(0.16, 0.16, 0.18, 0.80) : createRgb(0.94, 0.94, 0.96, 0.80);
    return slot;
}

bool IsDarkMode(GuestSceneCalls &calls, void *layer) {
    void *cur = layer;
    for (int d = 0; cur && d < 16; ++d) {
        if (void *del = calls.callObject(cur, "delegate")) {
            if (calls.lookup(del, "traitCollection")) {
                if (void *tc = calls.callObject(del, "traitCollection")) {
                    if (calls.lookup(tc, "userInterfaceStyle")) {
                        const long style = static_cast<long>(calls.callCount(tc, "userInterfaceStyle"));
                        if (style == 2) return true;
                        if (style == 1) return false;
                    }
                }
            }
        }
        cur = calls.callObject(cur, "superlayer");
    }
    return false;
}

void ApplyContinuousCorner(GuestSceneCalls &calls, void *layer, double radius, unsigned long maskedCorners,
    void *&cachedCurve)
{
    if (!layer || radius < 1.0) return;
    const auto getCR = reinterpret_cast<GetDoubleFn>(calls.lookup(layer, "cornerRadius"));
    const double cur = getCR ? getCR(layer, calls.selector("cornerRadius")) : 0.0;
    const bool curMtb = calls.callCount(layer, "masksToBounds") != 0;
    if (std::fabs(cur - radius) < 0.5 && curMtb) return;

    WithoutLayerActions wa(calls);
    if (const auto setCR = reinterpret_cast<SetDoubleFn>(calls.lookup(layer, "setCornerRadius:")))
        setCR(layer, calls.selector("setCornerRadius:"), radius);
    if (maskedCorners != 0 && calls.lookup(layer, "setMaskedCorners:"))
        calls.callObjects(layer, "setMaskedCorners:", reinterpret_cast<void *>(maskedCorners));
    calls.callObjects(layer, "setMasksToBounds:", reinterpret_cast<void *>(1));
    if (!cachedCurve) {
        if (void *s = calls.callObjects(calls.getClass("NSString"), "stringWithUTF8String:",
                const_cast<char *>("continuous"))) {
            calls.callObject(s, "retain");
            cachedCurve = s;
        }
    }
    if (cachedCurve && calls.lookup(layer, "setCornerCurve:"))
        calls.callObjects(layer, "setCornerCurve:", cachedCurve);
}

void ClearExpensiveFilters(GuestSceneCalls &calls, void *layer) {
    const bool needDisable = calls.lookup(layer, "setEnabled:") && calls.callCount(layer, "isEnabled");
    const bool needF = calls.callObject(layer, "filters") != nullptr;
    const bool needBF = calls.callObject(layer, "backgroundFilters") != nullptr;
    const bool needCF = calls.callObject(layer, "compositingFilter") != nullptr;
    if (!needDisable && !needF && !needBF && !needCF) return;
    WithoutLayerActions wa(calls);
    if (needDisable) calls.callObjects(layer, "setEnabled:", nullptr);
    if (needF) calls.callObjects(layer, "setFilters:", nullptr);
    if (needBF) calls.callObjects(layer, "setBackgroundFilters:", nullptr);
    if (needCF) calls.callObjects(layer, "setCompositingFilter:", nullptr);
}

void ProcessLayerTree(GuestSceneCalls &calls, void *rootLayer, void *&cachedCurve) {
    struct Item { void *layer; int depth; };
    std::vector<Item> stack;
    stack.reserve(128);
    stack.push_back({rootLayer, 0});

    while (!stack.empty()) {
        const Item cur = stack.back();
        stack.pop_back();
        if (!cur.layer || cur.depth > 36) continue;
        if (calls.callCount(cur.layer, "isHidden") != 0) continue;

        void *lCls = calls.getObjectClass(cur.layer);
        const char *lName = lCls ? calls.getClassName(lCls) : nullptr;
        void *del = calls.callObject(cur.layer, "delegate");
        const char *dName = del ? calls.getClassName(calls.getObjectClass(del)) : nullptr;

        // 1. Propagate clipping ancestor's cornerRadius onto CALayerHost (widgets!).
        if (lName && std::strcmp(lName, "CALayerHost") == 0) {
            void *sup = calls.callObject(cur.layer, "superlayer");
            for (int u = 0; sup && u < 5; ++u) {
                if (calls.callCount(sup, "masksToBounds") != 0) {
                    const auto getCR = reinterpret_cast<GetDoubleFn>(calls.lookup(sup, "cornerRadius"));
                    const double scr = getCR ? getCR(sup, calls.selector("cornerRadius")) : 0.0;
                    if (scr >= 4.0) {
                        const unsigned long smc = calls.callCount(sup, "maskedCorners");
                        ApplyContinuousCorner(calls, cur.layer, scr, smc ? smc : 0xFUL, cachedCurve);
                        break;
                    }
                }
                sup = calls.callObject(sup, "superlayer");
            }
            continue;
        }

        // 2. Replace expensive CABackdropLayer blur with fast 80% translucent tint.
        if (lName && std::strcmp(lName, "CABackdropLayer") == 0) {
            ClearExpensiveFilters(calls, cur.layer);
            const bool skipTint = dName && (
                std::strcmp(dName, "_UILumaTrackingBackdropView") == 0 ||
                std::strcmp(dName, "MTLumaDodgePillView") == 0 ||
                std::strcmp(dName, "UIKit.UISDFBackdropView") == 0 ||
                std::strstr(dName, "ScrollEdge") != nullptr ||
                std::strstr(dName, "BarBackground") != nullptr ||
                std::strstr(dName, "NavigationBar") != nullptr ||
                std::strstr(dName, "Widget") != nullptr);
            if (!skipTint) {
                const auto getB = reinterpret_cast<GetRectFn>(calls.lookup(cur.layer, "bounds"));
                const auto b = getB ? getB(cur.layer, calls.selector("bounds")) : hm::graphics::CGRect{};
                // Apply 80% translucent tint only to real material pills/bars/cards (not fullscreen/widget overlays).
                if (b.size.width > 20.0 && b.size.height > 20.0 && b.size.width < 395.0 && b.size.height < 650.0) {
                    if (void *tint = GetTranslucentColor(IsDarkMode(calls, cur.layer))) {
                        if (calls.callObject(cur.layer, "backgroundColor") != tint) {
                            WithoutLayerActions wa(calls);
                            calls.callObjects(cur.layer, "setBackgroundColor:", tint);
                        }
                    }
                }
            }
        } else if (lName && std::strcmp(lName, "CASDFLayer") == 0) {
            ClearExpensiveFilters(calls, cur.layer);
            if (calls.lookup(cur.layer, "effect") && calls.callObject(cur.layer, "effect") &&
                calls.lookup(cur.layer, "setEffect:")) {
                WithoutLayerActions wa(calls);
                calls.callObjects(cur.layer, "setEffect:", nullptr);
            }
        }

        void *subs = calls.callObject(cur.layer, "sublayers");
        const unsigned long n = subs ? calls.callCount(subs, "count") : 0;
        for (unsigned long i = n; i > 0; --i) {
            if (void *ch = calls.callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i - 1)))
                stack.push_back({ch, cur.depth + 1});
        }
    }
}

void VpmGlassAndCornerBeforeWaiting(void *, uint64_t, void *) {
    GuestX18Guard x18Guard;
    static thread_local uint64_t s_lastNs = 0;
    uint64_t nowNs = 0;
    hm_guest_clock(nullptr, 0, &nowNs);
    if (s_lastNs != 0 && nowNs > s_lastNs && (nowNs - s_lastNs) < 66000000ULL) return;
    s_lastNs = nowNs;

    auto *prevProbe = activeProbe;
    const bool prevInspect = inspectingUiSnapshot;
    sigjmp_buf jump;
    if (sigsetjmp(jump, 1) == 0) {
        activeProbe = &jump;
        inspectingUiSnapshot = true;

        GuestSceneCalls calls {};
        void *appCls = calls.getClass("UIApplication");
        void *app = appCls ? calls.callObject(appCls, "sharedApplication") : nullptr;
        if (app) {
            static thread_local void *s_curve = nullptr;
            static thread_local uint64_t s_guest = 0;
            if (s_guest != CurrentSession().g_guestBegin) {
                s_guest = CurrentSession().g_guestBegin;
                s_curve = nullptr;
            }
            uint32_t walked = 0;
            auto walkWins = [&](void *wins) {
                if (!wins) return;
                const unsigned long wc = calls.callCount(wins, "count");
                for (unsigned long i = 0; i < wc && i < 16; ++i) {
                    void *win = calls.callObjects(wins, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                    if (!win || calls.callCount(win, "isHidden")) continue;
                    void *root = calls.callObject(win, "layer");
                    if (!root) continue;
                    const char *wCls = calls.getClassName(calls.getObjectClass(win));
                    if (wCls && std::strstr(wCls, "WidgetWindow") != nullptr) {
                        ApplyContinuousCorner(calls, root, 28.0, 0xFUL, s_curve);
                    }
                    ++walked;
                    ProcessLayerTree(calls, root, s_curve);
                }
            };
            walkWins(calls.callObject(app, "windows"));
            if (walked == 0) {
                if (void *scenes = calls.callObject(app, "connectedScenes")) {
                    if (void *arr = calls.callObject(scenes, "allObjects")) {
                        const unsigned long sc = calls.callCount(arr, "count");
                        for (unsigned long si = 0; si < sc && si < 8; ++si) {
                            void *scene = calls.callObjects(arr, "objectAtIndexedSubscript:", reinterpret_cast<void *>(si));
                            if (scene && calls.lookup(scene, "windows")) walkWins(calls.callObject(scene, "windows"));
                        }
                    }
                }
            }
        }
    }
    activeProbe = prevProbe;
    inspectingUiSnapshot = prevInspect;
}

} // namespace

void InstallVpmGlassAndCornerObserver() {
    using GetMainLoop = void *(*)();
    using CreateObs = void *(*)(void *, uint64_t, uint8_t, int64_t, uint64_t, void *);
    using AddObs = void (*)(void *, void *, void *);
    const auto getMain = reinterpret_cast<GetMainLoop>(GuestSymbol("CFRunLoopGetMain"));
    const auto createObs = reinterpret_cast<CreateObs>(GuestSymbol("CFRunLoopObserverCreate"));
    const auto addObs = reinterpret_cast<AddObs>(GuestSymbol("CFRunLoopAddObserver"));
    void *const *commonModes = reinterpret_cast<void *const *>(GuestSymbol("kCFRunLoopCommonModes"));
    if (!getMain || !createObs || !addObs || !commonModes || !*commonModes) return;

    void *rl = getMain();
    if (!rl) return;
    const uint64_t cb = hm_pac_sign_pointer(
        reinterpret_cast<uint64_t>(&VpmGlassAndCornerBeforeWaiting), 0, 0);
    void *obs = createObs(nullptr, 0x20 /* kCFRunLoopBeforeWaiting */, 1, 1000, cb, nullptr);
    if (!obs) return;
    addObs(rl, obs, *commonModes);
}
#endif

void StopPresentWorker(GuestSessionState &) {}
bool GuestSceneCalls::RefreshEstablishedWindow() { return false; }
bool PrepareGuestImageLayer(GuestSceneCalls &, void *) { return false; }
bool RememberPreparedGuestImage(GuestSceneCalls &, void *, void *) { return false; }

} // namespace hm::probe
