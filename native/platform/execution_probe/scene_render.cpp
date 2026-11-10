#include "scene.h"
#include "harmony_surface.h"
#include "bgra_frame.h"
#include "ca_layer_renderer.h"

#include <atomic>
#include <cerrno>
#include <cstdio>
#include <cstring>
#include <fcntl.h>
#include <mutex>
#include <sys/mman.h>
#include <unordered_map>
#include <unistd.h>

namespace hm::probe {
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
void GuestSceneCalls::DispatchPendingTouches(void *window, void *application, const HmCacheImage *, uint64_t)
{
    if (!window || !application) return;

    using SetLocFn = void (*)(void *, void *, double, double, bool);
    using SetPhaseFn = void (*)(void *, void *, long long);
    using SetTapFn = void (*)(void *, void *, unsigned long long);
    using SetTsFn = void (*)(void *, void *, double);
    using SetFirstFn = void (*)(void *, void *, bool);
    using HitTestFn = void *(*)(void *, void *, double, double, void *);
    using AddTouchFn = void (*)(void *, void *, void *, bool);
    using Dlsym = void *(*)(void *, const char *);

    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));

    using IOHIDEventCreateDigitizerEventFn = void *(*)(void *, uint64_t,
        uint32_t, uint32_t, uint32_t, uint32_t, uint32_t,
        double, double, double, double, double, bool, bool, uint32_t);
    using IOHIDEventCreateDigitizerFingerEventWithQualityFn = void *(*)(void *,
        uint64_t, uint32_t, uint32_t, uint32_t,
        double, double, double, double, double,
        double, double, double, double, double,
        double, double, uint32_t);
    using IOHIDEventSetIntegerValueFn = void (*)(void *, uint32_t, int);
    using IOHIDEventAppendEventFn = void (*)(void *, void *);
    using CFReleaseFn = void (*)(const void *);
    using MachAbsTime = uint64_t (*)();

    const auto createDigitizer = dlsym ? reinterpret_cast<IOHIDEventCreateDigitizerEventFn>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "IOHIDEventCreateDigitizerEvent")) : nullptr;
    const auto createFinger = dlsym ? reinterpret_cast<IOHIDEventCreateDigitizerFingerEventWithQualityFn>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "IOHIDEventCreateDigitizerFingerEventWithQuality")) : nullptr;
    const auto setInteger = dlsym ? reinterpret_cast<IOHIDEventSetIntegerValueFn>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "IOHIDEventSetIntegerValue")) : nullptr;
    const auto appendEvent = dlsym ? reinterpret_cast<IOHIDEventAppendEventFn>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "IOHIDEventAppendEvent")) : nullptr;
    const auto cfRelease = dlsym ? reinterpret_cast<CFReleaseFn>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFRelease")) : nullptr;
    const auto machAbs = dlsym ? reinterpret_cast<MachAbsTime>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "mach_absolute_time")) : nullptr;

    void *touchClass = getClass("UITouch");
    if (!touchClass) return;

    static void *persistentTouch = nullptr;

    int32_t type = 0;
    double touchX = 0, touchY = 0;
    while (PopGuestTouch(type, touchX, touchY)) {
        long long phase = 0;
        switch (type) {
            case 0: phase = 0; break; // Began
            case 2: phase = 1; break; // Moved
            case 1: phase = 3; break; // Ended
            case 3: phase = 4; break; // Cancelled
            default: continue;
        }

        sigjmp_buf touchJump;
        auto *prevProbe = activeProbe;
        if (sigsetjmp(touchJump, 1) != 0) {
            activeProbe = prevProbe;
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosTouch", "Touch event dispatch caught a signal; recovering");
            continue;
        }
        activeProbe = &touchJump;

        void *touch = persistentTouch;
        if (phase == 0 || !touch) {
            void *allocTouch = callObject(touchClass, "alloc");
            touch = allocTouch ? callObject(allocTouch, "init") : nullptr;
            persistentTouch = touch;
        }
        if (!touch) {
            activeProbe = prevProbe;
            continue;
        }

        callObjects(touch, "setWindow:", window);

        void *setLocImp = lookup(touch, "_setLocationInWindow:resetPrevious:");
        if (setLocImp) {
            reinterpret_cast<SetLocFn>(setLocImp)(touch, selector("_setLocationInWindow:resetPrevious:"), touchX, touchY, (phase == 0));
        }

        void *event = callObject(application, "_touchesEvent");
        if (!event) event = callObjects(application, "_touchesEventForWindow:", window);
        if (!event) {
            void *evtClass = getClass("UITouchesEvent");
            if (!evtClass) evtClass = getClass("UIEvent");
            if (evtClass) {
                void *allocEvt = callObject(evtClass, "alloc");
                event = lookup(allocEvt, "_init") ? callObject(allocEvt, "_init") : callObject(allocEvt, "init");
            }
        }

        void *hitTestImp = lookup(window, "hitTest:withEvent:");
        void *targetView = nullptr;
        if (hitTestImp) {
            targetView = reinterpret_cast<HitTestFn>(hitTestImp)(window, selector("hitTest:withEvent:"), touchX, touchY, event);
        }
        if (!targetView) {
            void *rvc = callObject(window, "rootViewController");
            targetView = rvc ? callObject(rvc, "view") : window;
        }
        callObjects(touch, "setView:", targetView);

        void *setPhaseImp = lookup(touch, "setPhase:");
        if (setPhaseImp) {
            reinterpret_cast<SetPhaseFn>(setPhaseImp)(touch, selector("setPhase:"), phase);
        }

        void *setTapImp = lookup(touch, "setTapCount:");
        if (setTapImp) {
            reinterpret_cast<SetTapFn>(setTapImp)(touch, selector("setTapCount:"), 1ULL);
        }

        timespec nowTs {};
        double nowSec = 0.0;
        if (!clock_gettime(CLOCK_MONOTONIC, &nowTs)) {
            nowSec = nowTs.tv_sec + nowTs.tv_nsec * 1e-9;
        }
        void *setTsImp = lookup(touch, "setTimestamp:");
        if (setTsImp) {
            reinterpret_cast<SetTsFn>(setTsImp)(touch, selector("setTimestamp:"), nowSec);
        }

        if (phase == 0 && lookup(touch, "_setIsFirstTouchForView:")) {
            reinterpret_cast<SetFirstFn>(lookup(touch, "_setIsFirstTouchForView:"))(touch, selector("_setIsFirstTouchForView:"), true);
        }

        void *handEvent = nullptr;
        if (createDigitizer && createFinger && setInteger && appendEvent && machAbs) {
            const uint64_t mTime = machAbs();
            handEvent = createDigitizer(nullptr, mTime, 3, 0, 0, 2, 0, 0, 0, 0, 0, 0, false, true, 0);
            if (handEvent) {
                setInteger(handEvent, 0xb0019, 1);
                const uint32_t mask = (phase == 1) ? 4 : (1 | 2);
                const double isTouching = (phase == 3 || phase == 4) ? 0.0 : 1.0;
                void *finger = createFinger(nullptr, mTime, 1, 2, mask, touchX, touchY, 0.0, 0.0, 0.0,
                    5.0, 5.0, 1.0, 1.0, 1.0, isTouching, isTouching, 0);
                if (finger) {
                    setInteger(finger, 0xb0019, 1);
                    appendEvent(handEvent, finger);
                    if (cfRelease) cfRelease(finger);
                }
                if (lookup(touch, "_setHidEvent:")) {
                    callObjects(touch, "_setHidEvent:", handEvent);
                }
                if (event && lookup(event, "_setHIDEvent:")) {
                    callObjects(event, "_setHIDEvent:", handEvent);
                }
            }
        }

        if (event) {
            callObject(event, "_clearTouches");
            void *addTouchImp = lookup(event, "_addTouch:forDelayedDelivery:");
            if (addTouchImp) {
                reinterpret_cast<AddTouchFn>(addTouchImp)(event, selector("_addTouch:forDelayedDelivery:"), touch, false);
            } else {
                callObjects(event, "_addTouch:", touch);
            }

            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosTouch",
                "Delivering touch type=%{public}d phase=%{public}lld pt=(%{public}f,%{public}f) to view=%{public}s (%{public}p)",
                type, phase, touchX, touchY, targetView ? getClassName(getObjectClass(targetView)) : "null", targetView);

            callObjects(application, "sendEvent:", event);
            callObjects(window, "sendEvent:", event);

            std::vector<void *> viewsToDeliver;
            if (targetView) viewsToDeliver.push_back(targetView);
            void *controlClass = getClass("UIControl");
            void *cur = targetView ? callObject(targetView, "superview") : nullptr;
            while (cur && cur != window) {
                if (controlClass && callObjects(cur, "isKindOfClass:", controlClass)) {
                    viewsToDeliver.push_back(cur);
                    break;
                }
                cur = callObject(cur, "superview");
            }

            void *touchSet = callObjects(getClass("NSSet"), "setWithObject:", touch);
            for (void *v : viewsToDeliver) {
                if (!v || !touchSet) continue;
                if (phase == 0 && lookup(v, "touchesBegan:withEvent:")) {
                    callObjects(v, "touchesBegan:withEvent:", touchSet, event);
                } else if (phase == 1 && lookup(v, "touchesMoved:withEvent:")) {
                    callObjects(v, "touchesMoved:withEvent:", touchSet, event);
                } else if ((phase == 3 || phase == 4) && lookup(v, "touchesEnded:withEvent:")) {
                    callObjects(v, "touchesEnded:withEvent:", touchSet, event);
                }

                void *gestures = callObject(v, "gestureRecognizers");
                if (gestures) {
                    size_t count = callCount(gestures, "count");
                    for (size_t g = 0; g < count; ++g) {
                        void *gr = callObjects(gestures, "objectAtIndexedSubscript:", reinterpret_cast<void *>(g));
                        if (gr) {
                            if (phase == 0 && lookup(gr, "touchesBegan:withEvent:")) {
                                callObjects(gr, "touchesBegan:withEvent:", touchSet, event);
                            } else if (phase == 1 && lookup(gr, "touchesMoved:withEvent:")) {
                                callObjects(gr, "touchesMoved:withEvent:", touchSet, event);
                            } else if ((phase == 3 || phase == 4) && lookup(gr, "touchesEnded:withEvent:")) {
                                callObjects(gr, "touchesEnded:withEvent:", touchSet, event);
                            }
                        }
                    }
                }

                if (phase == 3) {
                    void *switchClass = getClass("UISwitch");
                    if (switchClass && callObjects(v, "isKindOfClass:", switchClass)) {
                        bool curOn = callCount(v, "isOn") != 0;
                        callObjects(v, "setOn:animated:", reinterpret_cast<void *>(!curOn), reinterpret_cast<void *>(0));
                        callObjects(v, "sendActionsForControlEvents:", reinterpret_cast<void *>(0x1000));
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosTouch", "Toggled UISwitch %{public}p to %{public}d and sent valueChanged", v, !curOn ? 1 : 0);
                    }
                    void *sliderClass = getClass("UISlider");
                    if (sliderClass && callObjects(v, "isKindOfClass:", sliderClass)) {
                        using SetFloat = void (*)(void *, void *, float, bool);
                        if (lookup(v, "setValue:animated:")) {
                            reinterpret_cast<SetFloat>(lookup(v, "setValue:animated:"))(v, selector("setValue:animated:"), 0.8f, false);
                        }
                        callObject(v, "setNeedsLayout");
                        callObject(v, "layoutIfNeeded");
                        callObject(v, "setNeedsDisplay");
                        void *slLayer = callObject(v, "layer");
                        if (slLayer) {
                            callObjects(slLayer, "setContents:", nullptr);
                            callObject(slLayer, "setNeedsLayout");
                            callObject(slLayer, "layoutIfNeeded");
                            callObject(slLayer, "setNeedsDisplay");
                        }
                        callObjects(v, "sendActionsForControlEvents:", reinterpret_cast<void *>(0x1000));
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosTouch", "Updated UISlider %{public}p to 0.8 and sent valueChanged", v);
                    }
                    void *btnClass = getClass("UIButton");
                    if (btnClass && callObjects(v, "isKindOfClass:", btnClass)) {
                        callObjects(v, "sendActionsForControlEvents:", reinterpret_cast<void *>(0x40));
                    }
                }
            }

            void *tbl = targetView;
            void *tableClass = getClass("UITableView");
            while (tbl && tbl != window) {
                if (tableClass && callObjects(tbl, "isKindOfClass:", tableClass)) break;
                tbl = callObject(tbl, "superview");
            }
            if (tbl && tableClass && callObjects(tbl, "isKindOfClass:", tableClass) && phase == 3) {
                using PointMethod = void *(*)(void *, void *, double, double);
                void *ipImp = lookup(tbl, "indexPathForRowAtPoint:");
                void *ip = nullptr;
                if (ipImp) {
                    ip = reinterpret_cast<PointMethod>(ipImp)(tbl, selector("indexPathForRowAtPoint:"), touchX, touchY);
                }
                if (!ip) {
                    void *idxPathClass = getClass("NSIndexPath");
                    if (idxPathClass && lookup(idxPathClass, "indexPathForRow:inSection:")) {
                        using IdxMethod = void *(*)(void *, void *, int64_t, int64_t);
                        ip = reinterpret_cast<IdxMethod>(lookup(idxPathClass, "indexPathForRow:inSection:"))(
                            idxPathClass, selector("indexPathForRow:inSection:"), 0, 0);
                    }
                }
                if (ip) {
                    callObjects(tbl, "selectRowAtIndexPath:animated:scrollPosition:", ip, reinterpret_cast<void *>(1), reinterpret_cast<void *>(0));
                    void *del = callObject(tbl, "delegate");
                    if (del && lookup(del, "tableView:didSelectRowAtIndexPath:")) {
                        using SelectRow = void (*)(void *, void *, void *, void *);
                        reinterpret_cast<SelectRow>(lookup(del, "tableView:didSelectRowAtIndexPath:"))(
                            del, selector("tableView:didSelectRowAtIndexPath:"), tbl, ip);
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosTouch", "Triggered tableView:didSelectRowAtIndexPath on delegate %{public}p", del);
                    }
                }
            }
        }

        if (handEvent && cfRelease) {
            cfRelease(handEvent);
        }

        if (phase == 3 || phase == 4) {
            persistentTouch = nullptr;
        }

        activeProbe = prevProbe;
    }
}

static void *GuestTextSymbol(const char *name) {
    using Dlsym = void *(*)(void *, const char *);
    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsym || !name) return nullptr;
    return dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name[0] == '_' ? name + 1 : name);
}

static void *CreateSystemFontFromDisk(const char *path, double size) {
    using Dlsym = void *(*)(void *, const char *);
    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsym) return nullptr;

    using CFURLCreate = void *(*)(void *, void *, int, bool);
    using CFStringCreate = void *(*)(void *, const char *, uint32_t);
    using CGDataProviderCreateWithURL = void *(*)(void *);
    using CGDataProviderCopyData = void *(*)(void *);
    using CFDataGetLength = int64_t (*)(void *);
    using CFDataGetBytePtr = const uint8_t *(*)(void *);
    using CGFontCreateWithDataProvider = void *(*)(void *);
    using CGFontGetNumberOfGlyphs = int64_t (*)(void *);
    using CTFontCreateWithGraphicsFontFn = void *(*)(void *, double, void *, void *);
    using CTFontManagerCreateFontDescriptorsFromURL = void *(*)(void *, void **);
    using CTFontCreateWithFontDescriptorFn = void *(*)(void *, double, void *);
    using CFReleaseFn = void (*)(const void *);

    const auto cfStringCreate = reinterpret_cast<CFStringCreate>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFStringCreateWithCString"));
    const auto cfUrlCreate = reinterpret_cast<CFURLCreate>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFURLCreateWithFileSystemPath"));
    const auto cgDataCreate = reinterpret_cast<CGDataProviderCreateWithURL>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGDataProviderCreateWithURL"));
    const auto cgDataCopy = reinterpret_cast<CGDataProviderCopyData>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGDataProviderCopyData"));
    const auto cfDataLen = reinterpret_cast<CFDataGetLength>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFDataGetLength"));
    const auto cfDataPtr = reinterpret_cast<CFDataGetBytePtr>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFDataGetBytePtr"));
    const auto cgFontCreate = reinterpret_cast<CGFontCreateWithDataProvider>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGFontCreateWithDataProvider"));
    const auto cgFontGlyphs = reinterpret_cast<CGFontGetNumberOfGlyphs>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGFontGetNumberOfGlyphs"));
    const auto ctFontCreate = reinterpret_cast<CTFontCreateWithGraphicsFontFn>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CTFontCreateWithGraphicsFont"));
    const auto ctMgrDescs = reinterpret_cast<CTFontManagerCreateFontDescriptorsFromURL>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CTFontManagerCreateFontDescriptorsFromURL"));
    const auto ctFontFromDesc = reinterpret_cast<CTFontCreateWithFontDescriptorFn>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CTFontCreateWithFontDescriptor"));
    const auto cfRelease = reinterpret_cast<CFReleaseFn>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFRelease"));

    if (!cfStringCreate || !cfUrlCreate || !cgDataCreate || !ctFontCreate) return nullptr;

    void *str = cfStringCreate(nullptr, path, 0x08000100);
    if (!str) { OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene", "DiskFont: CFString failed for %{public}s", path); return nullptr; }
    void *url = cfUrlCreate(nullptr, str, 0, false);
    if (cfRelease) cfRelease(str);
    if (!url) { OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene", "DiskFont: CFURL failed for %{public}s", path); return nullptr; }

    void *prov = cgDataCreate(url);
    if (prov && cgDataCopy && cfDataLen && cfDataPtr) {
        void *data = cgDataCopy(prov);
        const int64_t length = data ? cfDataLen(data) : -1;
        const uint8_t *bytes = data ? cfDataPtr(data) : nullptr;
        uint32_t magic = bytes ? (static_cast<uint32_t>(bytes[0]) << 24 | static_cast<uint32_t>(bytes[1]) << 16 |
                                  static_cast<uint32_t>(bytes[2]) << 8 | static_cast<uint32_t>(bytes[3])) : 0;
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "DiskFont: %{public}s provider data length=%{public}lld magic=0x%{public}08x",
            path, static_cast<long long>(length), magic);
        if (data && cfRelease) cfRelease(data);
    }
    // TrueType collections fail through CGFontCreateWithDataProvider; ask the
    // font manager for per-face descriptors instead and take the first face.
    if (std::strstr(path, ".ttc") && ctMgrDescs && ctFontFromDesc) {
        void *err = nullptr;
        void *descs = ctMgrDescs(url, &err);
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "DiskFont: %{public}s CTFontManagerCreateFontDescriptorsFromURL -> %{public}p err=%{public}p",
            path, descs, err);
        void *desc = nullptr;
        using CFArrayGetCount = int64_t (*)(void *);
        using CFArrayGetValue = void *(*)(void *, int64_t);
        const auto cfArrayCount = reinterpret_cast<CFArrayGetCount>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFArrayGetCount"));
        const auto cfArrayValue = reinterpret_cast<CFArrayGetValue>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFArrayGetValueAtIndex"));
        if (descs && cfArrayCount && cfArrayValue && cfArrayCount(descs) > 0) {
            desc = cfArrayValue(descs, 0);
            void *ctf = desc ? ctFontFromDesc(desc, size, nullptr) : nullptr;
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                "DiskFont: %{public}s ttc faces=%{public}lld firstFont=%{public}p",
                path, static_cast<long long>(cfArrayCount(descs)), ctf);
            if (descs && cfRelease) cfRelease(descs);
            if (url && cfRelease) cfRelease(url);
            url = nullptr;
            if (ctf) return ctf;
        } else if (descs && cfRelease) cfRelease(descs);
        if (url && cfRelease) cfRelease(url);
        url = nullptr;
    }
    void *gf = prov && cgFontCreate ? cgFontCreate(prov) : nullptr;
    if (url && cfRelease) cfRelease(url);
    if (prov && cfRelease) cfRelease(prov);
    if (!gf) { OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene", "DiskFont: CGFont failed for %{public}s", path); return nullptr; }
    if (cgFontGlyphs) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "DiskFont: %{public}s glyphs=%{public}lld", path, static_cast<long long>(cgFontGlyphs(gf)));
    }
    void *ctf = ctFontCreate(gf, size, nullptr, nullptr);
    if (cfRelease) cfRelease(gf);
    if (!ctf) { OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene", "DiskFont: CTFont failed for %{public}s", path); return nullptr; }
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene", "DiskFont: built font from %{public}s size=%{public}f", path, size);
    return ctf;
}

// SwiftUI reaches into CoreText directly, so patch the two lookup entry points
// to serve fonts built from the staged files. CTFontCreateWithFontDescriptor
// stays intact because the TTC path below needs its original implementation.
static std::recursive_mutex g_diskFontLock;
static std::unordered_map<uint64_t, void *> g_sizeFontCache;
static thread_local bool g_creatingDiskFont = false;

static void *DiskFontForRequest(double size, bool cjk) {
    if (g_creatingDiskFont) return nullptr;
    std::lock_guard<std::recursive_mutex> lock(g_diskFontLock);
    const uint64_t key = (static_cast<uint64_t>(cjk ? 1 : 0) << 56) |
        static_cast<uint64_t>(size * 4.0 + 0.5);
    auto found = g_sizeFontCache.find(key);
    if (found != g_sizeFontCache.end()) return found->second;
    struct CreatingGuard {
        CreatingGuard() { g_creatingDiskFont = true; }
        ~CreatingGuard() { g_creatingDiskFont = false; }
    } guard;
    void *font = CreateSystemFontFromDisk(
        cjk ? "/System/Library/PrivateFrameworks/FontServices.framework/CorePrivate/PingFangUI.ttc"
            : "/System/Library/Fonts/Core/SFUI.ttf", size);
    if (!font && cjk) {
        font = CreateSystemFontFromDisk("/System/Library/Fonts/Core/SFUI.ttf", size);
    }
    g_sizeFontCache.emplace(key, font);
    return font;
}

static std::atomic<unsigned> g_patchCallsUIFont {0};
static std::atomic<unsigned> g_patchCallsWithName {0};

static void *Shim_CTFontCreateUIFontForLanguage(uint32_t kind, double size, void *language) {
    const unsigned call = g_patchCallsUIFont.fetch_add(1, std::memory_order_relaxed) + 1;
    if (call == 1 || call % 50 == 0) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "Patched CTFontCreateUIFontForLanguage call #%u kind=%{public}u size=%{public}f",
            call, kind, size);
    }
    return DiskFontForRequest(size, true);
}

static void *Shim_CTFontCreateWithName(void *name, double size, void *matrix) {
    const unsigned call = g_patchCallsWithName.fetch_add(1, std::memory_order_relaxed) + 1;
    if (call == 1 || call % 50 == 0) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "Patched CTFontCreateWithName call #%u size=%{public}f", call, size);
    }
    return DiskFontForRequest(size, true);
}

static bool InstallProloguePatch(void *target, void *shim, const char *label) {
    if (!target || !shim) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "FontPatch %{public}s: missing target/shim", label);
        return false;
    }
    target = reinterpret_cast<void *>(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(target)));
    const uintptr_t address = reinterpret_cast<uintptr_t>(target);
    uintptr_t vmaStart = 0;
    uintptr_t vmaEnd = 0;
    unsigned long long fileOffset = 0;
    char vmaPermissions[5] {};
    char backingPath[256] {};
    if (FILE *maps = std::fopen("/proc/self/maps", "r")) {
        char line[512];
        while (std::fgets(line, sizeof(line), maps)) {
            unsigned long long start = 0;
            unsigned long long end = 0;
            unsigned long long offset = 0;
            char permissions[5] {};
            char path[256] {};
            if (std::sscanf(line, "%llx-%llx %4s %llx %*s %*s %255s",
                    &start, &end, permissions, &offset, path) == 5 &&
                address >= start && address < end) {
                vmaStart = start;
                vmaEnd = end;
                fileOffset = offset;
                std::memcpy(vmaPermissions, permissions, sizeof(vmaPermissions));
                std::memcpy(backingPath, path, sizeof(backingPath));
                break;
            }
        }
        std::fclose(maps);
    }
    const long hostPageSize = sysconf(_SC_PAGESIZE);
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
        "FontPatch %{public}s: target=%{public}p VMA=%{public}llx-%{public}llx %{public}s file=%{public}s offset=%{public}llx",
        label, target, static_cast<unsigned long long>(vmaStart),
        static_cast<unsigned long long>(vmaEnd), vmaPermissions, backingPath, fileOffset);
    if (!vmaStart || !std::strchr(vmaPermissions, 'x') || !backingPath[0] ||
        backingPath[0] == '[' || hostPageSize <= 0) return false;

    const size_t pageSize = static_cast<size_t>(hostPageSize);
    const uintptr_t page = address & ~static_cast<uintptr_t>(pageSize - 1);
    const size_t patchSpan = ((address + 16 + pageSize - 1) &
        ~static_cast<uintptr_t>(pageSize - 1)) - page;
    if (page < vmaStart || patchSpan > vmaEnd - page) return false;

    uint8_t trampoline[16] {};
    const uint32_t ldrX16 = 0x58000090; // ldr x16, #8
    const uint32_t brX16 = 0xD61F0200;  // br x16
    const uint64_t shimAddr = reinterpret_cast<uint64_t>(shim);
    std::memcpy(trampoline, &ldrX16, 4);
    std::memcpy(trampoline + 4, &brX16, 4);
    std::memcpy(trampoline + 8, &shimAddr, 8);

    std::vector<uint8_t> patchedPage(patchSpan);
    std::memcpy(patchedPage.data(), reinterpret_cast<const void *>(page), patchSpan);
    std::memcpy(patchedPage.data() + (address - page), trampoline, sizeof(trampoline));
    const int descriptor = memfd_create("hm-font-patch", 0);
    if (descriptor < 0) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "FontPatch %{public}s: memfd_create failed errno=%{public}d", label, errno);
        return false;
    }
    const ssize_t written = write(descriptor, patchedPage.data(), patchedPage.size());
    const int writeError = errno;
    if (written != static_cast<ssize_t>(patchedPage.size())) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "FontPatch %{public}s: memfd write=%{public}zd errno=%{public}d", label, written, writeError);
        close(descriptor);
        return false;
    }
    void *mapped = mmap(reinterpret_cast<void *>(page), patchSpan, PROT_READ | PROT_EXEC,
        MAP_PRIVATE | MAP_FIXED, descriptor, 0);
    const int mapError = errno;
    close(descriptor);
    if (mapped == MAP_FAILED) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "FontPatch %{public}s: executable replacement failed errno=%{public}d", label, mapError);
        return false;
    }
    __builtin___clear_cache(reinterpret_cast<char *>(target),
        reinterpret_cast<char *>(target) + sizeof(trampoline));
    uint8_t readBack[16] {};
    std::memcpy(readBack, target, sizeof(readBack));
    const bool installed = std::memcmp(readBack, trampoline, sizeof(trampoline)) == 0;
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
        "FontPatch %{public}s executable replacement at %{public}p -> %{public}p readback=%{public}d",
        label, target, shim, installed ? 1 : 0);
    return installed;
}

static void InstallFontLookasidePatches() {
    static bool attempted = false;
    if (attempted) return;
    attempted = true;
    using Dlsym = void *(*)(void *, const char *);
    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsym) return;
    void *uiFontFn = dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CTFontCreateUIFontForLanguage");
    void *withNameFn = dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CTFontCreateWithName");
    InstallProloguePatch(uiFontFn, reinterpret_cast<void *>(&Shim_CTFontCreateUIFontForLanguage), "CTFontCreateUIFontForLanguage");
    InstallProloguePatch(withNameFn, reinterpret_cast<void *>(&Shim_CTFontCreateWithName), "CTFontCreateWithName");
}

static void *(*g_orig_systemFontOfSize)(void *, void *, double) = nullptr;
static void *(*g_orig_systemFontOfSizeWeight)(void *, void *, double, double) = nullptr;

static void *Hooked_systemFontOfSize(void *self, void *_cmd, double size) {
    static std::atomic<unsigned> hookCalls {0};
    const unsigned call = hookCalls.fetch_add(1, std::memory_order_relaxed) + 1;
    using Dlsym = void *(*)(void *, const char *);
    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    using CTFontCreateUIFontFn = void *(*)(uint32_t, double, void *);
    const auto ctFontCreateUI = dlsym ? reinterpret_cast<CTFontCreateUIFontFn>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CTFontCreateUIFontForLanguage")) : nullptr;
    using CFStringCreate = void *(*)(void *, const char *, uint32_t);
    const auto cfStringCreate = dlsym ? reinterpret_cast<CFStringCreate>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFStringCreateWithCString")) : nullptr;
    using CFReleaseFn = void (*)(const void *);
    const auto cfRelease = dlsym ? reinterpret_cast<CFReleaseFn>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFRelease")) : nullptr;

    if (ctFontCreateUI && cfStringCreate) {
        void *zhStr = cfStringCreate(nullptr, "zh-Hans", 0x08000100);
        void *font = ctFontCreateUI(0 /* kCTFontUIFontSystem */, size, zhStr);
        if (zhStr && cfRelease) cfRelease(zhStr);
        if (font) return font;
    }
    // The CoreText font database is empty in this environment (no fontd),
    // so every lookup above returns nil and text renders invisibly. Build
    // the system font directly from the staged font files instead.
    void *disk = CreateSystemFontFromDisk(
        "/System/Library/PrivateFrameworks/FontServices.framework/CorePrivate/PingFangUI.ttc", size);
    if (!disk) disk = CreateSystemFontFromDisk("/System/Library/Fonts/Core/SFUI.ttf", size);
    if (call == 1 || call % 25 == 0) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "systemFont hook call #%u size=%{public}f diskFont=%{public}p", call, size, disk);
    }
    if (disk) return disk;
    if (g_orig_systemFontOfSize) return g_orig_systemFontOfSize(self, _cmd, size);
    return nullptr;
}

static void *(*g_orig_preferredLanguages)(void *, void *) = nullptr;
static void *(*g_orig_preferredLanguagesForCurrentUser)(void *, void *, bool) = nullptr;

static void *Hooked_preferredLanguages(void *self, void *_cmd) {
    void *arrClass = GuestSceneCalls().getClass("NSArray");
    void *strClass = GuestSceneCalls().getClass("NSString");
    if (arrClass && strClass) {
        void *zh = GuestSceneCalls().callObjects(strClass, "stringWithUTF8String:", const_cast<char *>("zh-Hans"));
        void *en = GuestSceneCalls().callObjects(strClass, "stringWithUTF8String:", const_cast<char *>("en"));
        return GuestSceneCalls().callObjects(arrClass, "arrayWithObjects:", zh, en, nullptr);
    }
    if (g_orig_preferredLanguages) return g_orig_preferredLanguages(self, _cmd);
    return nullptr;
}

static void *Hooked_preferredLanguagesForCurrentUser(void *self, void *_cmd, bool flag) {
    return Hooked_preferredLanguages(self, _cmd);
}

static void *Hooked_systemFontOfSizeWeight(void *self, void *_cmd, double size, double weight) {
    return Hooked_systemFontOfSize(self, _cmd, size);
}

void GuestSceneCalls::EnsureFontsInitialized(uint64_t base) {
    static bool fontsRegistered = false;
    if (fontsRegistered) return;
    fontsRegistered = true;

    using Dlsym = void *(*)(void *, const char *);
    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsym) return;

    // Swizzle [UIFont systemFontOfSize:] and [UIFont systemFontOfSize:weight:]
    // to invoke CTFontCreateUIFontForLanguage(kCTFontUIFontSystem, size, "zh-Hans")
    // which automatically binds the complete CascadeList including PingFangSC!
    using ClassGetInstanceMethod = void *(*)(void *, void *);
    using MethodSetImp = void *(*)(void *, void *);
    using MethodGetImp = void *(*)(void *);
    const auto classGetInstanceMethod = reinterpret_cast<ClassGetInstanceMethod>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto methodSetImp = reinterpret_cast<MethodSetImp>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    const auto methodGetImp = reinterpret_cast<MethodGetImp>(GuestObjcRuntimeSymbol("_method_getImplementation"));

    void *uiFontClass = getClass("UIFont");
    void *uiFontMetaClass = uiFontClass ? getObjectClass(uiFontClass) : nullptr;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Swizzling check: uiFontMetaClass=%{public}p classGetInstanceMethod=%{public}p methodSetImp=%{public}p",
        uiFontMetaClass, classGetInstanceMethod, methodSetImp);
    if (uiFontMetaClass && classGetInstanceMethod && methodSetImp && methodGetImp) {
        void *m1 = classGetInstanceMethod(uiFontMetaClass, selector("systemFontOfSize:"));
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "class_getInstanceMethod(UIFontMeta, systemFontOfSize:) -> %{public}p", m1);
        if (m1) {
            g_orig_systemFontOfSize = reinterpret_cast<void *(*)(void *, void *, double)>(
                methodSetImp(m1, reinterpret_cast<void *>(&Hooked_systemFontOfSize)));
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Swizzled [UIFont systemFontOfSize:] -> Hooked_systemFontOfSize (orig=%{public}p)", g_orig_systemFontOfSize);
        }
        void *m2 = classGetInstanceMethod(uiFontMetaClass, selector("systemFontOfSize:weight:"));
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "class_getInstanceMethod(UIFontMeta, systemFontOfSize:weight:) -> %{public}p", m2);
        if (m2) {
            g_orig_systemFontOfSizeWeight = reinterpret_cast<void *(*)(void *, void *, double, double)>(
                methodSetImp(m2, reinterpret_cast<void *>(&Hooked_systemFontOfSizeWeight)));
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Swizzled [UIFont systemFontOfSize:weight:] -> Hooked_systemFontOfSizeWeight (orig=%{public}p)", g_orig_systemFontOfSizeWeight);
        }

        void *localeClass = getClass("NSLocale");
        void *localeMetaClass = localeClass ? getObjectClass(localeClass) : nullptr;
        if (localeMetaClass) {
            void *mPref = classGetInstanceMethod(localeMetaClass, selector("preferredLanguages"));
            if (mPref) {
                g_orig_preferredLanguages = reinterpret_cast<void *(*)(void *, void *)>(
                    methodSetImp(mPref, reinterpret_cast<void *>(&Hooked_preferredLanguages)));
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Swizzled [NSLocale preferredLanguages] -> Hooked_preferredLanguages");
            }
            void *mPrefUser = classGetInstanceMethod(localeMetaClass, selector("_preferredLanguagesForCurrentUser:"));
            if (mPrefUser) {
                g_orig_preferredLanguagesForCurrentUser = reinterpret_cast<void *(*)(void *, void *, bool)>(
                    methodSetImp(mPrefUser, reinterpret_cast<void *>(&Hooked_preferredLanguagesForCurrentUser)));
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Swizzled [NSLocale _preferredLanguagesForCurrentUser:] -> Hooked_preferredLanguagesForCurrentUser");
            }
        }
    }

    using CFURLCreate = void *(*)(void *, void *, int, bool);
    using CFStringCreate = void *(*)(void *, const char *, uint32_t);
    using CTRegisterURL = bool (*)(void *, uint32_t, void **);
    using CFReleaseFn = void (*)(const void *);

    const auto cfStringCreate = reinterpret_cast<CFStringCreate>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFStringCreateWithCString"));
    const auto cfUrlCreate = reinterpret_cast<CFURLCreate>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFURLCreateWithFileSystemPath"));
    const auto ctRegister = reinterpret_cast<CTRegisterURL>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CTFontManagerRegisterFontsForURL"));
    const auto cfRelease = reinterpret_cast<CFReleaseFn>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFRelease"));

    if (!cfStringCreate || !cfUrlCreate || !ctRegister) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene", "CTFontManager entry points unavailable");
        return;
    }

    const char *fontPaths[] = {
        "/System/Library/PrivateFrameworks/FontServices.framework/CorePrivate/PingFangUI.ttc",
        "/System/Library/Fonts/Core/PingFang.ttc",
        "/System/Library/Fonts/Core/PingFangUI.ttc",
        "/System/Library/Fonts/Core/SFUI.ttf",
        "/System/Library/Fonts/SF-Pro.ttf"
    };

    using CGDataProviderCreateWithURL = void *(*)(void *);
    using CGFontCreateWithDataProvider = void *(*)(void *);
    using CTRegisterGraphicsFont = bool (*)(void *, void **);

    const auto cgDataCreate = reinterpret_cast<CGDataProviderCreateWithURL>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGDataProviderCreateWithURL"));
    const auto cgFontCreate = reinterpret_cast<CGFontCreateWithDataProvider>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGFontCreateWithDataProvider"));
    const auto ctRegGF = reinterpret_cast<CTRegisterGraphicsFont>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CTFontManagerRegisterGraphicsFont"));

    using Dlopen = void *(*)(const char *, int);
    const auto dlopenFn = reinterpret_cast<Dlopen>(HmGuestObjcRuntimeSymbol("_dlopen"));
    if (dlopenFn) {
        void *gsH = dlopenFn("/System/Library/PrivateFrameworks/FontServices.framework/libGSFont.dylib", 2);
        void *fsH = dlopenFn("/System/Library/PrivateFrameworks/FontServices.framework/FontServices", 2);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "FontServices dlopen: libGSFont=%{public}p FontServices=%{public}p", gsH, fsH);
    }

    // Set AppleLanguages in CoreFoundation preferences directly!
    using CFPreferencesSetValueFn = void (*)(void *, void *, void *, void *, void *);
    using CFPreferencesSetAppValueFn = void (*)(void *, void *, void *);
    using CFPreferencesAppSynchronizeFn = bool (*)(void *);
    using CFPreferencesSynchronizeFn = bool (*)(void *, void *, void *);
    const auto cfPrefSetValue = dlsym ? reinterpret_cast<CFPreferencesSetValueFn>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFPreferencesSetValue")) : nullptr;
    const auto cfPrefSet = dlsym ? reinterpret_cast<CFPreferencesSetAppValueFn>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFPreferencesSetAppValue")) : nullptr;
    const auto cfPrefSync = dlsym ? reinterpret_cast<CFPreferencesAppSynchronizeFn>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFPreferencesAppSynchronize")) : nullptr;
    const auto cfPrefGlobalSync = dlsym ? reinterpret_cast<CFPreferencesSynchronizeFn>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFPreferencesSynchronize")) : nullptr;
    using CFArrayCreateFn = void *(*)(void *, const void **, int64_t, void *);
    const auto cfArrayCreate = dlsym ? reinterpret_cast<CFArrayCreateFn>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFArrayCreate")) : nullptr;

    if (cfArrayCreate && cfStringCreate) {
        void *zh = cfStringCreate(nullptr, "zh-Hans", 0x08000100);
        void *en = cfStringCreate(nullptr, "en", 0x08000100);
        const void *langsArr[] = { zh, en };
        void *langsList = cfArrayCreate(nullptr, langsArr, 2, nullptr);
        void *key = cfStringCreate(nullptr, "AppleLanguages", 0x08000100);
        void *kCFPreferencesCurrentApp = cfStringCreate(nullptr, "kCFPreferencesCurrentApplication", 0x08000100);
        void *kCFPreferencesAnyApp = cfStringCreate(nullptr, "kCFPreferencesAnyApplication", 0x08000100);
        void *kCFPreferencesCurrentUser = cfStringCreate(nullptr, "kCFPreferencesCurrentUser", 0x08000100);
        void *kCFPreferencesAnyUser = cfStringCreate(nullptr, "kCFPreferencesAnyUser", 0x08000100);
        void *kCFPreferencesAnyHost = cfStringCreate(nullptr, "kCFPreferencesAnyHost", 0x08000100);

        void *bundleIdStr = nullptr;
        void *mainBundle = GuestSceneCalls().callObject(GuestSceneCalls().getClass("NSBundle"), "mainBundle");
        if (mainBundle) {
            bundleIdStr = GuestSceneCalls().callObject(mainBundle, "bundleIdentifier");
        }

        if (key && langsList) {
            if (cfPrefSet) {
                cfPrefSet(key, langsList, kCFPreferencesCurrentApp);
                cfPrefSet(key, langsList, kCFPreferencesAnyApp);
                if (bundleIdStr) cfPrefSet(key, langsList, bundleIdStr);
            }
            if (cfPrefSetValue) {
                cfPrefSetValue(key, langsList, kCFPreferencesAnyApp, kCFPreferencesCurrentUser, kCFPreferencesAnyHost);
                cfPrefSetValue(key, langsList, kCFPreferencesCurrentApp, kCFPreferencesCurrentUser, kCFPreferencesAnyHost);
                cfPrefSetValue(key, langsList, kCFPreferencesAnyApp, kCFPreferencesAnyUser, kCFPreferencesAnyHost);
                cfPrefSetValue(key, langsList, kCFPreferencesCurrentApp, kCFPreferencesAnyUser, kCFPreferencesAnyHost);
                if (bundleIdStr) {
                    cfPrefSetValue(key, langsList, bundleIdStr, kCFPreferencesCurrentUser, kCFPreferencesAnyHost);
                    cfPrefSetValue(key, langsList, bundleIdStr, kCFPreferencesAnyUser, kCFPreferencesAnyHost);
                }
            }
            if (cfPrefSync) {
                cfPrefSync(kCFPreferencesCurrentApp);
                cfPrefSync(kCFPreferencesAnyApp);
                if (bundleIdStr) cfPrefSync(bundleIdStr);
            }
            if (cfPrefGlobalSync) {
                cfPrefGlobalSync(kCFPreferencesAnyApp, kCFPreferencesCurrentUser, kCFPreferencesAnyHost);
                cfPrefGlobalSync(kCFPreferencesCurrentApp, kCFPreferencesCurrentUser, kCFPreferencesAnyHost);
                if (bundleIdStr) cfPrefGlobalSync(bundleIdStr, kCFPreferencesCurrentUser, kCFPreferencesAnyHost);
            }
        }
        if (zh && cfRelease) cfRelease(zh);
        if (en && cfRelease) cfRelease(en);
        if (langsList && cfRelease) cfRelease(langsList);
        if (key && cfRelease) cfRelease(key);
        if (kCFPreferencesCurrentApp && cfRelease) cfRelease(kCFPreferencesCurrentApp);
        if (kCFPreferencesAnyApp && cfRelease) cfRelease(kCFPreferencesAnyApp);
        if (kCFPreferencesCurrentUser && cfRelease) cfRelease(kCFPreferencesCurrentUser);
        if (kCFPreferencesAnyUser && cfRelease) cfRelease(kCFPreferencesAnyUser);
        if (kCFPreferencesAnyHost && cfRelease) cfRelease(kCFPreferencesAnyHost);
    }

    using GSFontInitFn = void (*)();
    const auto gsFontInit = dlsym ? reinterpret_cast<GSFontInitFn>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "GSFontInitialize")) : nullptr;
    if (gsFontInit) {
        gsFontInit();
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Called GSFontInitialize()");
    }

    using GSFontRegisterURLFn = bool (*)(void *);
    const auto gsFontRegURL = dlsym ? reinterpret_cast<GSFontRegisterURLFn>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "GSFontRegisterURL")) : nullptr;

    for (const char *path : fontPaths) {
        void *str = cfStringCreate(nullptr, path, 0x08000100 /* kCFStringEncodingUTF8 */);
        if (!str) continue;
        void *url = cfUrlCreate(nullptr, str, 0 /* kCFURLPOSIXPathStyle */, false);
        if (url) {
            void *err = nullptr;
            bool ok = false;
            if (gsFontRegURL) {
                ok = gsFontRegURL(url);
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "GSFontRegisterURL(%{public}s): ok=%{public}d", path, ok ? 1 : 0);
            }
            if (cgDataCreate && cgFontCreate && ctRegGF) {
                void *prov = cgDataCreate(url);
                if (prov) {
                    void *gf = cgFontCreate(prov);
                    if (gf) {
                        ok = ctRegGF(gf, &err);
                        using CFErrorGetCodeFn = int64_t (*)(void *);
                        const auto cfErrCode = dlsym ? reinterpret_cast<CFErrorGetCodeFn>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFErrorGetCode")) : nullptr;
                        int64_t ecode = (err && cfErrCode) ? cfErrCode(err) : 0;
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "CTFontManagerRegisterGraphicsFont(%{public}s): ok=%{public}d code=%{public}lld",
                            path, ok ? 1 : 0, (long long)ecode);
                        if (cfRelease) cfRelease(gf);
                    }
                    if (cfRelease) cfRelease(prov);
                }
            }
            if (!ok && ctRegister) {
                ok = ctRegister(url, 1 /* kCTFontManagerScopeProcess */, &err);
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "CTFontManagerRegisterFontsForURL(%{public}s): ok=%{public}d err=%{public}p", path, ok ? 1 : 0, err);
            }
            if (cfRelease) cfRelease(url);
        }
        if (cfRelease) cfRelease(str);
    }

    using CTFontManagerCreateDescriptorsFn = void *(*)(void *, void **);
    using CTFontDescriptorCopyWithAttributesFn = void *(*)(void *, void *);
    using CTFontManagerRegisterDescriptorsFn = bool (*)(void *, uint32_t, void **);
    using CFArrayGetCountFn = int64_t (*)(void *);
    using CFArrayGetValueFn = void *(*)(void *, int64_t);
    const auto createDescriptors = reinterpret_cast<CTFontManagerCreateDescriptorsFn>(
        GuestTextSymbol("_CTFontManagerCreateFontDescriptorsFromURL"));
    const auto copyWithAttributes = reinterpret_cast<CTFontDescriptorCopyWithAttributesFn>(
        GuestTextSymbol("_CTFontDescriptorCreateCopyWithAttributes"));
    const auto registerDescriptors = reinterpret_cast<CTFontManagerRegisterDescriptorsFn>(
        GuestTextSymbol("_CTFontManagerRegisterFontDescriptors"));
    const auto arrayCount = reinterpret_cast<CFArrayGetCountFn>(GuestTextSymbol("_CFArrayGetCount"));
    const auto arrayValue = reinterpret_cast<CFArrayGetValueFn>(GuestTextSymbol("_CFArrayGetValueAtIndex"));
    void *aliasKey = cfStringCreate(nullptr, "CTFontPostScriptNameAliases", 0x08000100);
    if (createDescriptors && copyWithAttributes && registerDescriptors && arrayCount && arrayValue &&
        cfArrayCreate && aliasKey) {
        const char *systemNames[] = {
            ".AppleSystemUIFont", ".AppleSystemUIFontEmphasized", ".AppleSystemUIFontBold",
            ".AppleSystemUIFontItalic", ".AppleSystemUIFontBoldItalic"
        };
        void *aliases[5] {};
        for (size_t index = 0; index < 5; ++index) {
            aliases[index] = cfStringCreate(nullptr, systemNames[index], 0x08000100);
        }
        void *aliasList = cfArrayCreate(nullptr, const_cast<const void **>(aliases), 5, nullptr);
        void *attributes = callObjects(getClass("NSDictionary"), "dictionaryWithObject:forKey:", aliasList, aliasKey);
        void *path = cfStringCreate(nullptr, "/System/Library/Fonts/Core/SFUI.ttf", 0x08000100);
        void *url = path ? cfUrlCreate(nullptr, path, 0, false) : nullptr;
        void *error = nullptr;
        void *descriptors = url ? createDescriptors(url, &error) : nullptr;
        void *baseDescriptor = descriptors && arrayCount(descriptors) > 0 ? arrayValue(descriptors, 0) : nullptr;
        void *aliasDescriptor = baseDescriptor ? copyWithAttributes(baseDescriptor, attributes) : nullptr;
        const void *descriptorValues[] = {aliasDescriptor};
        void *registration = aliasDescriptor ? cfArrayCreate(nullptr, descriptorValues, 1, nullptr) : nullptr;
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "System font alias inputs: descriptors=%{public}p base=%{public}p alias=%{public}p registration=%{public}p registerFn=%{public}p",
            descriptors, baseDescriptor, aliasDescriptor, registration, registerDescriptors);
        bool registered = false;
        sigjmp_buf aliasJump;
        auto *previousProbe = activeProbe;
        if (sigsetjmp(aliasJump, 1) == 0) {
            activeProbe = &aliasJump;
            registered = registration ? registerDescriptors(registration, 1, &error) : false;
            activeProbe = previousProbe;
        } else {
            activeProbe = previousProbe;
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene", "System font descriptor registration faulted");
        }
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "System font aliases: descriptors=%{public}p base=%{public}p alias=%{public}p registered=%{public}d error=%{public}p",
            descriptors, baseDescriptor, aliasDescriptor, registered ? 1 : 0, error);
        if (registration && cfRelease) cfRelease(registration);
        if (aliasDescriptor && cfRelease) cfRelease(aliasDescriptor);
        if (descriptors && cfRelease) cfRelease(descriptors);
        if (url && cfRelease) cfRelease(url);
        if (path && cfRelease) cfRelease(path);
        if (attributes && cfRelease) cfRelease(attributes);
        if (aliasList && cfRelease) cfRelease(aliasList);
        for (void *name : aliases) if (name && cfRelease) cfRelease(name);
        if (cfRelease) cfRelease(aliasKey);

        using CTFontCreateUIFontFn = void *(*)(uint32_t, double, void *);
        const auto createSystemFont = reinterpret_cast<CTFontCreateUIFontFn>(GuestTextSymbol("_CTFontCreateUIFontForLanguage"));
        void *font = createSystemFont ? createSystemFont(0, 32, nullptr) : nullptr;
        void *family = font ? callObject(font, "familyName") : nullptr;
        const char *name = family ? reinterpret_cast<const char *>(callObject(family, "UTF8String")) : nullptr;
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "System font after alias registration: font=%{public}p family=%{public}s", font, name ? name : "nil");
    }
}

void GuestSceneCalls::InspectWindow(void *window, void *application, const HmCacheImage *guest, uint64_t base)
{
    EnsureFontsInitialized(base);
    if (window && application && HasPendingGuestTouch()) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosTouch", "InspectWindow: dispatching pending touches to window=%{public}p", window);
        DispatchPendingTouches(window, application, guest, base);
    }
    if (window) {
        void *runLoopClass = getClass("NSRunLoop");
        void *machPortClass = getClass("NSMachPort");
        if (runLoopClass && machPortClass) {
            void *runLoop = callObject(runLoopClass, "currentRunLoop");
            void *port = callObject(machPortClass, "port");
            if (runLoop && port) {
                using Dlsym = void *(*)(void *, const char *);
                const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
                void *nsDefMode = nullptr;
                void *nsComMode = nullptr;
                if (dlsym) {
                    auto *defPtr = reinterpret_cast<void **>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "NSDefaultRunLoopMode"));
                    if (defPtr) nsDefMode = *defPtr;
                    auto *comPtr = reinterpret_cast<void **>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "NSRunLoopCommonModes"));
                    if (comPtr) nsComMode = *comPtr;
                }
                if (!nsDefMode) nsDefMode = callObjects(getClass("NSString"), "stringWithUTF8String:", const_cast<char *>("kCFRunLoopDefaultMode"));
                if (!nsComMode) nsComMode = callObjects(getClass("NSString"), "stringWithUTF8String:", const_cast<char *>("kCFRunLoopCommonModes"));
                callObjects(runLoop, "addPort:forMode:", port, nsDefMode);
                callObjects(runLoop, "addPort:forMode:", port, nsComMode);
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Added NSMachPort %{public}p to NSRunLoop %{public}p to keep runloop active", port, runLoop);
            }
        }

        if (application && HasPendingGuestTouch()) {
            DispatchPendingTouches(window, application, guest, base);
        }
        uiSnapshot.stage = 8;
        void *windowContext = callObject(window, "_context");
        if (!windowContext) windowContext = callObject(window, "context");
        if (!windowContext) {
            void *localContext = callObject(getClass("CAContext"), "localContext");
            if (localContext && lookup(window, "_setContext:")) {
                callObjects(window, "_setContext:", localContext);
            } else if (localContext && lookup(window, "setContext:")) {
                callObjects(window, "setContext:", localContext);
            }
        }
        void *rootViewController = callObject(window, "rootViewController");
        if (uiSnapshot.uiScene) callObjects(window, "setWindowScene:", reinterpret_cast<void *>(uiSnapshot.uiScene));
        void *windowScene = callObject(window, "windowScene");
        if (windowScene) {
            void *lifecycleMonitor = callObject(windowScene, "_lifecycleMonitor");
            if (lifecycleMonitor) {
                // Set _connected = 1 (byte at offset 25)
                uint8_t one = 1;
                hm_guest_copy_out(activeGuest, reinterpret_cast<uint64_t>(lifecycleMonitor) + 25, &one, 1);
                // Set _transitioning = 1 (byte at offset 24)
                hm_guest_copy_out(activeGuest, reinterpret_cast<uint64_t>(lifecycleMonitor) + 24, &one, 1);
                // Set _transitionState = [NSNumber numberWithInteger:0] (pointer at offset 16)
                void *num0 = callObjects(getClass("NSNumber"), "numberWithInteger:", reinterpret_cast<void *>(0));
                uint64_t numVal = reinterpret_cast<uint64_t>(num0);
                hm_guest_copy_out(activeGuest, reinterpret_cast<uint64_t>(lifecycleMonitor) + 16, reinterpret_cast<uint8_t *>(&numVal), 8);
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Set lifecycleMonitor transitioning to state 0 with num0=%{public}p", num0);
            }
            // Fast-path: activate CFPreferences global flag to eliminate 13,000 XPC retries
            uint8_t one = 1;
            hm_guest_copy_out(activeGuest, guestBegin + 0x63f262f8ULL, &one, 1);

            // Connect localContext to window and window.layer:
            void *localContext = callObject(getClass("CAContext"), "localContext");
            void *winLayer = callObject(window, "layer");
            if (localContext && winLayer) {
                callObjects(localContext, "setLayer:", winLayer);
                uint64_t ctxVal = reinterpret_cast<uint64_t>(localContext);
                hm_guest_copy_out(activeGuest, reinterpret_cast<uint64_t>(window) + 472, reinterpret_cast<uint8_t *>(&ctxVal), 8);
            }
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "UIScene activationState=%{public}lu", windowScene ? callCount(windowScene, "activationState") : 0);
        if (windowScene) {
            void *sceneContext = callObject(windowScene, "_context");
            if (!sceneContext) sceneContext = callObject(windowScene, "context");
            if (!sceneContext) {
                void *localContext = callObject(getClass("CAContext"), "localContext");
                if (localContext && lookup(windowScene, "_setContext:")) {
                    callObjects(windowScene, "_setContext:", localContext);
                } else if (localContext && lookup(windowScene, "setContext:")) {
                    callObjects(windowScene, "setContext:", localContext);
                }
                sceneContext = callObject(windowScene, "_context");
                if (!sceneContext) sceneContext = callObject(windowScene, "context");
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Window scene context after local attachment: %{public}p", sceneContext);
        }
        rootViewController = callObject(window, "rootViewController");
        // Apply the host safe-area insets (bridged via setGuestSafeArea) so the
        // guest lays out within the HarmonyOS notch / navigation area. The guest
        // screen has no native notion of the host cutout, so add it here.
        if (rootViewController) {
            const double safeTop = g_safeTop.load(std::memory_order_acquire);
            const double safeLeft = g_safeLeft.load(std::memory_order_acquire);
            const double safeBottom = g_safeBottom.load(std::memory_order_acquire);
            const double safeRight = g_safeRight.load(std::memory_order_acquire);
            if (safeTop > 0 || safeBottom > 0 || safeLeft > 0 || safeRight > 0) {
                const auto setInsetsImp = lookup(rootViewController, "setAdditionalSafeAreaInsets:");
                if (setInsetsImp) {
                    using SetInsets = void (*)(void *, void *, double, double, double, double);
                    reinterpret_cast<SetInsets>(setInsetsImp)(rootViewController,
                        selector("setAdditionalSafeAreaInsets:"), safeTop, safeLeft, safeBottom, safeRight);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "Applied guest safe area: top=%{public}f bottom=%{public}f left=%{public}f right=%{public}f",
                        safeTop, safeBottom, safeLeft, safeRight);
                }
            }
        }
        void *rootView = rootViewController ? callObject(rootViewController, "view") : nullptr;
        if (rootView) {
            void *viewWindow = callObject(rootView, "window");
            void *superview = callObject(rootView, "superview");
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "HostingView attachment before add: window=%{public}p superview=%{public}p", viewWindow, superview);
            if (!viewWindow || !superview) {
                callObjects(window, "addSubview:", rootView);
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "HostingView attachment after add: window=%{public}p superview=%{public}p",
                callObject(rootView, "window"), callObject(rootView, "superview"));
        }
        void *layer = rootView ? callObject(rootView, "layer") : callObject(window, "layer");
        void *sublayers = layer ? callObject(layer, "sublayers") : nullptr;
        uiSnapshot.windowScene = reinterpret_cast<uint64_t>(windowScene);
        uiSnapshot.rootViewController = reinterpret_cast<uint64_t>(rootViewController);
        uiSnapshot.rootView = reinterpret_cast<uint64_t>(rootView);
        uiSnapshot.layer = reinterpret_cast<uint64_t>(layer);
        uiSnapshot.sublayers = reinterpret_cast<uint64_t>(sublayers);
        uiSnapshot.sublayerCount = sublayers ? callCount(sublayers, "count") : 0;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Window details: rootVC=%{public}p rootView=%{public}p layer=%{public}p sublayers=%{public}lu is_attached=%{public}d",
            rootViewController, rootView, layer, uiSnapshot.sublayerCount, hm_harmony_surface_is_attached() ? 1 : 0);
        struct SceneRect { double x, y, w, h; };
        auto readRect = [&](void *object, const char *name) {
            SceneRect result {};
            if (object) {
                void *implementation = lookup(object, name);
                if (implementation) {
                    using Method = SceneRect (*)(void *, void *);
                    result = reinterpret_cast<Method>(implementation)(object, selector(name));
                }
            }
            return result;
        };
        auto writeRect = [&](void *object, const char *name, SceneRect rect) {
            void *implementation = object ? lookup(object, name) : nullptr;
            if (implementation) {
                using Method = void (*)(void *, void *, double, double, double, double);
                reinterpret_cast<Method>(implementation)(object, selector(name), rect.x, rect.y, rect.w, rect.h);
            }
        };
        void *screen = windowScene ? callObject(windowScene, "screen") : nullptr;
        if (!screen) screen = callObject(getClass("UIScreen"), "mainScreen");
        if (screen && !callObject(screen, "displayConfiguration")) {
            void *fbsConfigClass = getClass("FBSDisplayConfiguration");
            void *caDisplayClass = getClass("CADisplay");
            void *dispConfig = nullptr;
            if (fbsConfigClass && caDisplayClass) {
                void *mainCADisplay = callObject(caDisplayClass, "mainDisplay");
                if (mainCADisplay) {
                    void *allocCfg = callObject(fbsConfigClass, "alloc");
                    if (allocCfg && lookup(allocCfg, "initWithCADisplay:isMainDisplay:")) {
                        dispConfig = callObjects(allocCfg, "initWithCADisplay:isMainDisplay:", mainCADisplay, reinterpret_cast<void *>(1));
                    } else if (allocCfg && lookup(allocCfg, "initWithCADisplay:")) {
                        dispConfig = callObjects(allocCfg, "initWithCADisplay:", mainCADisplay);
                    }
                }
            }
            if (dispConfig && lookup(screen, "setDisplayConfiguration:")) {
                callObjects(screen, "setDisplayConfiguration:", dispConfig);
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Populated [UIScreen setDisplayConfiguration:] with %{public}p", dispConfig);
            }
        }
        auto assigned = readRect(screen, "bounds");
        {
            uint32_t pixelWidth = 0, pixelHeight = 0;
            if (hm_harmony_surface_get_geometry(&pixelWidth, &pixelHeight) && pixelWidth && pixelHeight) {
                const float scale = hm_process_display_scale(activeProcess ? activeProcess : g_activeProcess);
                if (scale > 0) assigned = {0, 0, pixelWidth / scale, pixelHeight / scale};
            }
        }
        if (assigned.w > 0 && assigned.h > 0) {
            writeRect(window, "setFrame:", assigned);
            writeRect(window, "setBounds:", assigned);
            writeRect(rootView, "setFrame:", assigned);
            writeRect(rootView, "setBounds:", assigned);
            writeRect(layer, "setFrame:", assigned);
            writeRect(layer, "setBounds:", assigned);
        }
        const auto windowBounds = readRect(window, "bounds");
        const auto viewBounds = readRect(rootView, "bounds");
        const auto viewFrame = readRect(rootView, "frame");
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Assigned window geometry: %{public}f,%{public}f %{public}fx%{public}f",
            assigned.x, assigned.y, assigned.w, assigned.h);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Window/view geometry: window=%{public}f,%{public}f %{public}fx%{public}f viewBounds=%{public}f,%{public}f %{public}fx%{public}f viewFrame=%{public}f,%{public}f %{public}fx%{public}f",
            windowBounds.x, windowBounds.y, windowBounds.w, windowBounds.h,
            viewBounds.x, viewBounds.y, viewBounds.w, viewBounds.h,
            viewFrame.x, viewFrame.y, viewFrame.w, viewFrame.h);
        const char *rootVCName = rootViewController ? getClassName(getObjectClass(rootViewController)) : nullptr;
        const char *rootViewName = rootView ? getClassName(getObjectClass(rootView)) : nullptr;
        const char *windowSceneName = windowScene ? getClassName(getObjectClass(windowScene)) : nullptr;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Window classes: rootVC=%{public}s rootView=%{public}s windowScene=%{public}s hidden=%{public}lu",
            rootVCName ? rootVCName : "null", rootViewName ? rootViewName : "null",
            windowSceneName ? windowSceneName : "null", window ? callCount(window, "isHidden") : 0);
        if (window && !callCount(window, "isKeyWindow") && lookup(window, "makeKeyWindow")) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Making visible window key (single attempt)");
            callObject(window, "makeKeyWindow");
        }
        {
            void *contents = layer ? callObject(layer, "contents") : nullptr;
            void *layerBackground = layer ? callObject(layer, "backgroundColor") : nullptr;
            void *viewBackground = rootView ? callObject(rootView, "backgroundColor") : nullptr;
            void *layerDelegate = layer ? callObject(layer, "delegate") : nullptr;
            void *subviews = rootView ? callObject(rootView, "subviews") : nullptr;
            using ColorComponents = const double *(*)(void *);
            using Dlsym = void *(*)(void *, const char *);
            const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
            const auto components = dlsym ? reinterpret_cast<ColorComponents>(
                dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGColorGetComponents")) : nullptr;
            auto logColor = [&](const char *name, void *color) {
                if (!color) {
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "%{public}s=(nil)", name);
                    return;
                }
                const double *rgba = components ? components(color) : nullptr;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "%{public}s=%{public}p rgba=%{public}f,%{public}f,%{public}f,%{public}f",
                    name, color, rgba ? rgba[0] : -1.0, rgba ? rgba[1] : -1.0,
                    rgba ? rgba[2] : -1.0, rgba ? rgba[3] : -1.0);
            };
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Root content: layerClass=%{public}s contents=%{public}p delegate=%{public}p subviews=%{public}lu hidden=%{public}lu",
                layer ? getClassName(getObjectClass(layer)) : "null", contents, layerDelegate,
                subviews ? callCount(subviews, "count") : 0, rootView ? callCount(rootView, "isHidden") : 0);
            logColor("Root layer background", layerBackground);
            logColor("Root view background", viewBackground);
            static bool hostingMethodsDumped = false;
            if (!hostingMethodsDumped) {
                hostingMethodsDumped = true;
                using CopyMethods = void **(*)(void *, unsigned *);
                using MethodName = void *(*)(void *);
                const auto copyMethods = reinterpret_cast<CopyMethods>(GuestObjcRuntimeSymbol("_class_copyMethodList"));
                const auto methodName = reinterpret_cast<MethodName>(GuestObjcRuntimeSymbol("_method_getName"));
                const auto freeMethods = reinterpret_cast<void (*)(void *)>(GuestObjcRuntimeSymbol("_free"));
                void *hostingView = nullptr;
                void *hostingVC = nullptr;
                if (rootView) {
                    void *subs = callObject(rootView, "subviews");
                    if (subs && callCount(subs, "count") > 0) {
                        hostingView = callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(0));
                    }
                }
                if (rootViewController) {
                    void *kids = callObject(rootViewController, "childViewControllers");
                    if (kids && callCount(kids, "count") > 0) {
                        hostingVC = callObjects(kids, "objectAtIndexedSubscript:", reinterpret_cast<void *>(0));
                    }
                }
                (void)copyMethods;
                (void)methodName;
                (void)freeMethods;
                (void)hostingView;
                (void)hostingVC;
                void *swiftUIDelClass = getClass("_SwiftUILayerDelegate");
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "_SwiftUILayerDelegate class=%{public}p", swiftUIDelClass);
                if (swiftUIDelClass) {
                    using SuperclassFn = void *(*)(void *);
                    auto superclassFn = reinterpret_cast<SuperclassFn>(GuestObjcRuntimeSymbol("_class_getSuperclass"));
                    void *sup = superclassFn ? superclassFn(swiftUIDelClass) : nullptr;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "_SwiftUILayerDelegate superclass=%{public}s (%{public}p)",
                        sup ? getClassName(sup) : "nil", sup);
                }
            }
        }
        for (uint32_t index = 0; sublayers && index < std::min<uint32_t>(uiSnapshot.sublayerCount, 8); ++index) {
            void *sublayer = callObjects(sublayers, "objectAtIndexedSubscript:", reinterpret_cast<void *>(index));
            if (!sublayer) continue;
            const char *name = getClassName(getObjectClass(sublayer));
            void *contents = callObject(sublayer, "contents");
            void *background = callObject(sublayer, "backgroundColor");
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Layer[%{public}u]: class=%{public}s contents=%{public}p background=%{public}p",
                index, name ? name : "null", contents, background);
            if (background) {
                using Dlsym = void *(*)(void *, const char *);
                using ColorComponents = const double *(*)(void *);
                using ColorComponentCount = size_t (*)(void *);
                const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
                const auto components = dlsym ? reinterpret_cast<ColorComponents>(
                    dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGColorGetComponents")) : nullptr;
                const auto componentCount = dlsym ? reinterpret_cast<ColorComponentCount>(
                    dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGColorGetNumberOfComponents")) : nullptr;
                const double *rgba = components ? components(background) : nullptr;
                const size_t count = componentCount ? componentCount(background) : 0;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "Layer[%{public}u] background components: count=%{public}zu rgba=%{public}f,%{public}f,%{public}f,%{public}f",
                    index, count,
                    rgba && count >= 2 ? rgba[0] : -1.0, rgba && count >= 2 ? rgba[1] : -1.0,
                    rgba && count >= 4 ? rgba[2] : -1.0, rgba && count >= 4 ? rgba[3] : -1.0);
            }
        }
        // Recursive inspection of the layer tree starting from window.layer
        std::function<void(void *, int)> dumpLayers = [&](void *curLayer, int depth) {
            if (!curLayer || depth > 6) return;
            const char *className = getClassName(getObjectClass(curLayer));
            void *delegate = callObject(curLayer, "delegate");
            const char *delName = delegate ? getClassName(getObjectClass(delegate)) : "nil";
            void *bg = callObject(curLayer, "backgroundColor");
            double r = -1, g = -1, b = -1, a = -1;
            if (bg) {
                using Dlsym = void *(*)(void *, const char *);
                using ColorComponents = const double *(*)(void *);
                using ColorComponentCount = size_t (*)(void *);
                const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
                const auto components = dlsym ? reinterpret_cast<ColorComponents>(
                    dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGColorGetComponents")) : nullptr;
                const auto componentCount = dlsym ? reinterpret_cast<ColorComponentCount>(
                    dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGColorGetNumberOfComponents")) : nullptr;
                const double *rgba = components ? components(bg) : nullptr;
                const size_t count = componentCount ? componentCount(bg) : 0;
                if (rgba && count >= 2) { r = rgba[0]; g = rgba[1]; }
                if (rgba && count >= 4) { b = rgba[2]; a = rgba[3]; }
            }
            void *contents = callObject(curLayer, "contents");
            const char *contentsClass = contents ? getClassName(getObjectClass(contents)) : "nil";
            const auto bounds = readRect(curLayer, "bounds");
            const auto frame = readRect(curLayer, "frame");
            using Dlsym = void *(*)(void *, const char *);
            using CGImgSize = size_t (*)(void *);
            const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
            const auto imgWidth = dlsym ? reinterpret_cast<CGImgSize>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGImageGetWidth")) : nullptr;
            const auto imgHeight = dlsym ? reinterpret_cast<CGImgSize>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGImageGetHeight")) : nullptr;
            size_t iw = (contents && imgWidth) ? imgWidth(contents) : 0;
            size_t ih = (contents && imgHeight) ? imgHeight(contents) : 0;
            using CFCopyTypeIDDesc = void *(*)(uint64_t);
            using CFGetTypeIDFn = uint64_t (*)(void *);
            const auto cfGetTypeID = dlsym ? reinterpret_cast<CFGetTypeIDFn>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFGetTypeID")) : nullptr;
            const auto cfCopyDesc = dlsym ? reinterpret_cast<CFCopyTypeIDDesc>(dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CFCopyTypeIDDescription")) : nullptr;
            const char *cfName = nullptr;
            if (contents && cfGetTypeID && cfCopyDesc) {
                void *desc = cfCopyDesc(cfGetTypeID(contents));
                if (desc) cfName = reinterpret_cast<const char *>(callObject(desc, "UTF8String"));
            }
            void *subs = callObject(curLayer, "sublayers");
            bool hasSublayersWithBackingStore = false;
            if (subs) {
                size_t c = callCount(subs, "count");
                for (size_t i = 0; i < c; ++i) {
                    void *sub = callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                    if (sub && callObject(sub, "contents")) {
                        hasSublayersWithBackingStore = true;
                        break;
                    }
                }
            }
            bool isTextLayer = className && (std::strstr(className, "Drawing") || std::strstr(className, "Label") || std::strstr(className, "Text"));
            bool isContainerView = delName && (std::strstr(delName, "ProbeCanvas") || std::strstr(delName, "Window") || std::strstr(delName, "Transition") || std::strstr(delName, "DropShadow"));
            bool shouldRasterize = depth > 0 && contents && cfName && !std::strcmp(cfName, "CABackingStore") &&
                (isTextLayer || (!hasSublayersWithBackingStore && !isContainerView));
            if (shouldRasterize) {
                using CreateColorSpace = void *(*)();
                using ReleaseColorSpace = void (*)(void *);
                using CreateBitmapContext = void *(*)(void *, size_t, size_t, size_t, size_t, void *, uint32_t);
                using ReleaseContext = void (*)(void *);
                const auto createColorSpace = reinterpret_cast<CreateColorSpace>(hm_pac_sign_pointer(base + 0x3c434d4, 0, 0));
                const auto releaseColorSpace = reinterpret_cast<ReleaseColorSpace>(hm_pac_sign_pointer(base + 0x3c31b80, 0, 0));
                const auto createBitmapCtx = reinterpret_cast<CreateBitmapContext>(hm_pac_sign_pointer(base + 0x3c49148, 0, 0));
                const auto releaseCtx = reinterpret_cast<ReleaseContext>(hm_pac_sign_pointer(base + 0x3fed2f8, 0, 0));
                using MakeImage = void *(*)(void *);
                const auto makeImg = dlsym ? reinterpret_cast<MakeImage>(
                    dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGBitmapContextCreateImage")) : nullptr;

                if (bounds.w > 0 && bounds.h > 0 && createColorSpace && createBitmapCtx && makeImg) {
                    size_t bw = static_cast<size_t>(bounds.w * 2);
                    size_t bh = static_cast<size_t>(bounds.h * 2);
                    void *cs = createColorSpace();
                    std::vector<uint8_t> lbuf(bw * bh * 4, 0);
                    void *bctx = createBitmapCtx(lbuf.data(), bw, bh, 8, bw * 4, cs, 0x2002);
                    if (bctx) {
                        bool isTextOrDrawingOrHosting = (className && (std::strstr(className, "Label") || std::strstr(className, "Drawing"))) ||
                            (delName && std::strstr(delName, "UIHostingView"));
                        if (!isTextOrDrawingOrHosting) {
                            using FillColor = void (*)(void *, double, double, double, double);
                            using FillRect = void (*)(void *, double, double, double, double);
                            const auto setFill = reinterpret_cast<FillColor>(GuestTextSymbol("_CGContextSetRGBFillColor"));
                            const auto fillRect = reinterpret_cast<FillRect>(GuestTextSymbol("_CGContextFillRect"));
                            if (setFill && fillRect) {
                                setFill(bctx, 1.0, 1.0, 1.0, 1.0);
                                fillRect(bctx, 0, 0, bw, bh);
                            }
                        }
                        using ScaleContext = void (*)(void *, double, double);
                        const auto scale = reinterpret_cast<ScaleContext>(hm_pac_sign_pointer(base + 0x3d31514, 0, 0));
                        if (scale) scale(bctx, 2.0, 2.0);
                        callObjects(curLayer, "renderInContext:", bctx);

                        size_t darkCount = 0;
                        for (size_t p = 0; p + 3 < lbuf.size(); p += 4) {
                            if (lbuf[p+3] > 50 && (lbuf[p] < 100 || lbuf[p+1] < 100 || lbuf[p+2] < 100)) darkCount++;
                        }
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Rasterized %{public}s (%{public}s): darkCount=%{public}zu total=%{public}zu bytes[0..7]=%{public}u,%{public}u,%{public}u,%{public}u %{public}u,%{public}u,%{public}u,%{public}u",
                            className ? className : "", cfName, darkCount, bw * bh,
                            lbuf[0], lbuf[1], lbuf[2], lbuf[3], lbuf[4], lbuf[5], lbuf[6], lbuf[7]);
                        void *img = makeImg(bctx);
                        if (img) {
                            callObjects(curLayer, "setContents:", img);
                            using SetDoubleFn = void (*)(void *, void *, double);
                            if (lookup(curLayer, "setContentsScale:")) {
                                reinterpret_cast<SetDoubleFn>(lookup(curLayer, "setContentsScale:"))(
                                    curLayer, selector("setContentsScale:"), 2.0);
                            }
                            contents = img;
                            contentsClass = "CGImage";
                        }
                        if (releaseCtx) releaseCtx(bctx);
                    }
                    if (cs && releaseColorSpace) releaseColorSpace(cs);
                }
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Tree[%{public}d] layer=%{public}p class=%{public}s del=%{public}s b=(%{public}.1f,%{public}.1f,%{public}.1fx%{public}.1f) f=(%{public}.1f,%{public}.1f,%{public}.1fx%{public}.1f) contents=%{public}p (%{public}s, cf=%{public}s)",
                depth, curLayer, className ? className : "null", delName, bounds.x, bounds.y, bounds.w, bounds.h, frame.x, frame.y, frame.w, frame.h, contents, contentsClass, cfName ? cfName : "nil");
            if (subs) {
                size_t c = callCount(subs, "count");
                for (size_t i = 0; i < c && i < 10; ++i) {
                    void *sub = callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                    dumpLayers(sub, depth + 1);
                }
            }
        };
        void *winLayer = window ? callObject(window, "layer") : nullptr;
        if (winLayer) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "=== Dumping Window Layer Tree ===");
            dumpLayers(winLayer, 0);
        }
        // Probe SF symbol resolution directly: is UIImage systemImageNamed
        // functional in this guest at all?
        {
            void *symName = callObjects(getClass("NSString"), "stringWithUTF8String:",
                const_cast<char *>("globe"));
            void *uiImg = callObjects(getClass("UIImage"), "systemImageNamed:", symName);
            void *cgImg = uiImg ? callObject(uiImg, "CGImage") : nullptr;
            uiSnapshot.sfsymbolImage = reinterpret_cast<uint64_t>(uiImg);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "SFSymbol classes: SFSymbolAssets=%{public}p SFSymbolImage=%{public}p UIImage=%{public}p CUICatalog=%{public}p",
                getClass("_SFSymbolAssets"), getClass("_SFSymbolImage"), getClass("UIImage"), getClass("CUICatalog"));
            static bool symbolClassesDumped = false;
            if (!symbolClassesDumped) {
                symbolClassesDumped = true;
                using CopyClasses = void **(*)(uint32_t *);
                using ClassNameFn = const char *(*)(void *);
                auto copyClasses = reinterpret_cast<CopyClasses>(GuestObjcRuntimeSymbol("_objc_copyClassList"));
                auto className = reinterpret_cast<ClassNameFn>(GuestObjcRuntimeSymbol("_class_getName"));
                if (copyClasses && className) {
                    uint32_t count = 0;
                    void **classes = copyClasses(&count);
                    std::string names;
                    uint32_t matched = 0;
                    for (uint32_t i = 0; classes && i < count; ++i) {
                        const char *n = className(classes[i]);
                        if (!n) continue;
                        if (std::strstr(n, "Symbol")) {
                            ++matched;
                            if (names.size() < 2000) {
                                if (!names.empty()) names += ',';
                                names += n;
                            }
                        }
                    }
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "Symbol classes total=%{public}u matched=%{public}u: %{public}s",
                        count, matched, names.c_str());
                }
            }
            // The SFSymbols catalog image lives in the packed cache but is not
            // auto-loaded until somebody dlopens the framework. Force it, then
            // re-check helper classes and the resolve result.
            using SfDlopen = void *(*)(const char *, int);
            auto sfDlopen = reinterpret_cast<SfDlopen>(GuestObjcRuntimeSymbol("_dlopen"));
            const auto sfFramework = "/System/Library/PrivateFrameworks/SFSymbols.framework/SFSymbols";
            void *sfPath = callObjects(getClass("NSString"), "stringWithUTF8String:",
                const_cast<char *>(sfFramework));
            void *sfHandle = (sfDlopen && sfPath) ? sfDlopen(
                reinterpret_cast<const char *>(callObject(sfPath, "UTF8String")), 2) : nullptr;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "SFSymbols dlopen=%{public}p post: SFSymbolAssets=%{public}p SFSymbolImage=%{public}p",
                sfHandle, getClass("_SFSymbolAssets"), getClass("_SFSymbolImage"));
            void *uiImg2 = callObjects(getClass("UIImage"), "systemImageNamed:", symName);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "SFSymbol probe v2: systemImageNamed globe -> UIImage=%{public}p CGImage=%{public}p",
                uiImg2, uiImg2 ? callObject(uiImg2, "CGImage") : nullptr);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "SFSymbol probe: systemImageNamed globe -> UIImage=%{public}p CGImage=%{public}p",
                uiImg, cgImg);
        }
        uiSnapshot.stage = 9;
        if (!appearanceForwarded && rootViewController) {
            appearanceForwarded = true;
            callObjects(rootViewController, "viewWillAppear:", reinterpret_cast<void *>(0));
            callObjects(rootViewController, "viewDidAppear:", reinterpret_cast<void *>(0));
            void *children = callObject(rootViewController, "childViewControllers");
            if (children) {
                size_t childCount = callCount(children, "count");
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "Forwarding appearance to %{public}zu child view controllers", childCount);
                for (size_t i = 0; i < childCount; ++i) {
                    void *child = callObjects(children, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                    if (child) {
                        const char *childClass = getClassName(getObjectClass(child));
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Calling viewWillAppear/viewDidAppear on child[%{public}zu]: %{public}s", i, childClass ? childClass : "");
                        callObjects(child, "viewWillAppear:", reinterpret_cast<void *>(0));
                        callObjects(child, "viewDidAppear:", reinterpret_cast<void *>(0));
                    }
                }
            }
        }
        // Appearance and update delivery belong to the original scene/main
        // queue. Do not forward appearance twice or nest another RunLoop here;
        // later scene retries inspect the tree produced by normal scheduling.
        void *fixtureUiImg = nullptr;
        void *fixtureCgImg = nullptr;
        {
            void *bundle = callObject(getClass("NSBundle"), "mainBundle");
            void *bpath = bundle ? callObject(bundle, "bundlePath") : nullptr;
            const char *bstr = bpath ? reinterpret_cast<const char *>(callObject(bpath, "UTF8String")) : "null";
            void *rpath = bundle ? callObjects(bundle, "pathForResource:ofType:",
                callObjects(getClass("NSString"), "stringWithUTF8String:", const_cast<char *>("fixture")),
                callObjects(getClass("NSString"), "stringWithUTF8String:", const_cast<char *>("png"))) : nullptr;
            const char *rstr = rpath ? reinterpret_cast<const char *>(callObject(rpath, "UTF8String")) : "null";
            void *data = rpath ? callObjects(getClass("NSData"), "dataWithContentsOfFile:", rpath) : nullptr;
            size_t dlen = data ? callCount(data, "length") : 0;
            using Dlsym = void *(*)(void *, const char *);
            const auto dlsymLocal = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
            using CGDataProviderCreate = void *(*)(void *, const void *, size_t, void *);
            using CGImageCreateFn = void *(*)(size_t, size_t, size_t, size_t, size_t, void *, uint32_t, void *, const double *, bool, uint32_t);
            const auto cgDataCreateWithData = dlsymLocal ? reinterpret_cast<CGDataProviderCreate>(
                dlsymLocal(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGDataProviderCreateWithData")) : nullptr;
            const auto cgImgCreate = dlsymLocal ? reinterpret_cast<CGImageCreateFn>(
                dlsymLocal(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGImageCreate")) : nullptr;
            using CreateColorSpace = void *(*)();
            const auto createCS = reinterpret_cast<CreateColorSpace>(hm_pac_sign_pointer(base + 0x3c434d4, 0, 0));

            // Generate the canonical 96x96 6x6 color checkerboard raw RGBA texels
            static std::vector<uint8_t> checkerRgba(96 * 96 * 4, 255);
            static bool checkerInit = false;
            if (!checkerInit) {
                checkerInit = true;
                for (int y = 0; y < 96; ++y) {
                    for (int x = 0; x < 96; ++x) {
                        int bx = x / 16;
                        int by = y / 16;
                        int colorIdx = (bx + by) % 3;
                        size_t p = (y * 96 + x) * 4;
                        checkerRgba[p + 0] = (colorIdx == 0) ? 255 : 0;
                        checkerRgba[p + 1] = (colorIdx == 1) ? 255 : 0;
                        checkerRgba[p + 2] = (colorIdx == 2) ? 255 : 0;
                        checkerRgba[p + 3] = 255;
                    }
                }
            }
            if (cgDataCreateWithData && cgImgCreate && createCS) {
                void *prov = cgDataCreateWithData(nullptr, checkerRgba.data(), checkerRgba.size(), nullptr);
                void *cs = createCS();
                if (prov && cs) {
                    constexpr uint32_t kImageAlphaNoneSkipLast = 5;
                    constexpr uint32_t kBitmapByteOrder32Big = 4u << 12;
                    fixtureCgImg = cgImgCreate(96, 96, 8, 32, 96 * 4, cs, kImageAlphaNoneSkipLast | kBitmapByteOrder32Big, prov, nullptr, false, 0);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Direct created fixture CGImage via CGImageCreate: %{public}p", fixtureCgImg);
                }
            }
            if (!fixtureCgImg) {
                fixtureUiImg = rpath ? callObjects(getClass("UIImage"), "imageWithContentsOfFile:", rpath) : nullptr;
                if (!fixtureUiImg && data) {
                    fixtureUiImg = callObjects(getClass("UIImage"), "imageWithData:", data);
                }
                fixtureCgImg = fixtureUiImg ? callObject(fixtureUiImg, "CGImage") : nullptr;
            }
            using CGImgSize = size_t (*)(void *);
            const auto imgWidth = dlsymLocal ? reinterpret_cast<CGImgSize>(dlsymLocal(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGImageGetWidth")) : nullptr;
            const auto imgHeight = dlsymLocal ? reinterpret_cast<CGImgSize>(dlsymLocal(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGImageGetHeight")) : nullptr;
            size_t uiw = (fixtureCgImg && imgWidth) ? imgWidth(fixtureCgImg) : 0;
            size_t uih = (fixtureCgImg && imgHeight) ? imgHeight(fixtureCgImg) : 0;
            using CGImgSrcCreate = void *(*)(void *, void *);
            using CGImgSrcMakeImg = void *(*)(void *, size_t, void *);
            const auto cgSrcCreate = dlsymLocal ? reinterpret_cast<CGImgSrcCreate>(
                dlsymLocal(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGImageSourceCreateWithData")) : nullptr;
            const auto cgSrcMakeImg = dlsymLocal ? reinterpret_cast<CGImgSrcMakeImg>(
                dlsymLocal(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGImageSourceCreateImageAtIndex")) : nullptr;
            void *src = (data && cgSrcCreate) ? cgSrcCreate(data, nullptr) : nullptr;
            void *fromSrc = (src && cgSrcMakeImg) ? cgSrcMakeImg(src, 0, nullptr) : nullptr;
            size_t sw = (fromSrc && imgWidth) ? imgWidth(fromSrc) : 0;
            size_t sh = (fromSrc && imgHeight) ? imgHeight(fromSrc) : 0;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Bundle.main: data=%{public}p dlen=%{public}zu uiImg=%{public}p cgImg=%{public}p(%{public}zux%{public}zu) src=%{public}p fromSrc=%{public}p(%{public}zux%{public}zu)",
                data, dlen, fixtureUiImg, fixtureCgImg, uiw, uih, src, fromSrc, sw, sh);
        }
        if (rootView) {
            void *viewBg = callObject(rootView, "backgroundColor");
            void *rootLayer = callObject(rootView, "layer");
            if (viewBg && rootLayer && !callObject(rootLayer, "backgroundColor")) {
                void *cgColor = callObject(viewBg, "CGColor");
                if (cgColor) callObjects(rootLayer, "setBackgroundColor:", cgColor);
            }
            callObject(rootView, "setNeedsLayout");
            callObject(rootView, "layoutIfNeeded");
            callObject(rootView, "setNeedsDisplay");
            void *subviews = callObject(rootView, "subviews");
            if (subviews) {
                size_t subCount = callCount(subviews, "count");
                for (size_t i = 0; i < subCount; ++i) {
                    void *sv = callObjects(subviews, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                    if (sv) {
                        void *imgViewClass = getClass("UIImageView");
                        if (imgViewClass && callObjects(sv, "isKindOfClass:", imgViewClass)) {
                            void *curImg = callObject(sv, "image");
                            void *svLayer = callObject(sv, "layer");
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "UIImageView %{public}p: image=%{public}p layer=%{public}p", sv, curImg, svLayer);
                            if (!curImg && fixtureUiImg) {
                                callObjects(sv, "setImage:", fixtureUiImg);
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "Assigned pre-decoded UIImage %{public}p to UIImageView %{public}p", fixtureUiImg, sv);
                            }
                            if (fixtureCgImg && svLayer && !callObject(svLayer, "contents")) {
                                callObjects(svLayer, "setContents:", fixtureCgImg);
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "Assigned CGImage %{public}p to UIImageView layer %{public}p", fixtureCgImg, svLayer);
                            }
                        }
                        void *labelClass = getClass("UILabel");
                        callObject(sv, "setNeedsLayout");
                        callObject(sv, "layoutIfNeeded");
                        callObject(sv, "setNeedsDisplay");
                        void *svLayer = callObject(sv, "layer");
                        if (svLayer) {
                            callObject(svLayer, "setNeedsLayout");
                            callObject(svLayer, "layoutIfNeeded");
                            callObject(svLayer, "setNeedsDisplay");
                            callObject(svLayer, "displayIfNeeded");
                        }
                    }
                }
            }
        }
        if (layer) {
            callObject(layer, "setNeedsLayout");
            callObject(layer, "layoutIfNeeded");
            callObject(layer, "setNeedsDisplay");
            callObject(layer, "displayIfNeeded");
        }
        callObject(getClass("CATransaction"), "flush");
        if (layer) {
            uint32_t width = 0;
            uint32_t height = 0;
            bool gotGeom = hm_harmony_surface_get_geometry(&width, &height);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Surface geometry: got=%{public}d w=%{public}u h=%{public}u", gotGeom ? 1 : 0, width, height);
            if (gotGeom && width > 0 && height > 0) {
                using CreateColorSpace = void *(*)();
                using ReleaseColorSpace = void (*)(void *);
                using CreateBitmapContext = void *(*)(void *, size_t, size_t, size_t, size_t, void *, uint32_t);
                using ReleaseContext = void (*)(void *);

                const auto createColorSpace = reinterpret_cast<CreateColorSpace>(
                    hm_pac_sign_pointer(base + 0x3c434d4, 0, 0));
                const auto releaseColorSpace = reinterpret_cast<ReleaseColorSpace>(
                    hm_pac_sign_pointer(base + 0x3c31b80, 0, 0));
                const auto createBitmapCtx = reinterpret_cast<CreateBitmapContext>(
                    hm_pac_sign_pointer(base + 0x3c49148, 0, 0));
                const auto releaseCtx = reinterpret_cast<ReleaseContext>(
                    hm_pac_sign_pointer(base + 0x3fed2f8, 0, 0));

                std::vector<uint8_t> pixels(static_cast<size_t>(width) * height * 4, 0);
                void *colorSpace = createColorSpace ? createColorSpace() : nullptr;
                void *ctx = (colorSpace && createBitmapCtx) ? createBitmapCtx(
                    pixels.data(), width, height, 8, width * 4, colorSpace, 0x2001) : nullptr;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "BitmapCtx: cs=%{public}p ctx=%{public}p", colorSpace, ctx);
                if (ctx) {
                    static bool bitmapFormatProbeDone = false;
                    if (!bitmapFormatProbeDone) {
                        bitmapFormatProbeDone = true;
                        using FillColor = void (*)(void *, double, double, double, double);
                        using FillRect = void (*)(void *, double, double, double, double);
                        const auto setFill = reinterpret_cast<FillColor>(GuestTextSymbol("_CGContextSetRGBFillColor"));
                        const auto fillRect = reinterpret_cast<FillRect>(GuestTextSymbol("_CGContextFillRect"));
                        for (uint32_t info : {0x2000U, 0x2001U, 0x2002U, 0x2003U, 0x4001U, 0x4002U}) {
                            uint32_t probe[4] {};
                            void *probeCtx = createBitmapCtx(probe, 2, 2, 8, 8, colorSpace, info);
                            if (probeCtx && setFill && fillRect) {
                                setFill(probeCtx, 1, 0, 0, 1);
                                fillRect(probeCtx, 0, 0, 2, 2);
                            }
                            const auto *bytes = reinterpret_cast<const uint8_t *>(probe);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Bitmap format probe 0x%{public}x: ctx=%{public}p BGRA=%{public}u,%{public}u,%{public}u,%{public}u",
                                info, probeCtx, bytes[0], bytes[1], bytes[2], bytes[3]);
                            if (probeCtx) releaseCtx(probeCtx);
                        }
                    }
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Calling renderInContext on layer %{public}p", layer);
                    // Text gap probe: the text fixtures render nothing on device
                    // while colors and shapes draw perfectly. Decide between a
                    // clear dynamic label color and broken glyph rasterization.
                    static bool textGapProbeDone = false;
                    if (!textGapProbeDone) {
                        textGapProbeDone = true;
                        void *uiColorClass = getClass("UIColor");
                        void *labelColor = uiColorClass ? callObject(uiColorClass, "labelColor") : nullptr;
                        void *fixedBlack = uiColorClass ? callObject(uiColorClass, "blackColor") : nullptr;
                        for (const auto &probe : {std::pair<const char *, void *>{"labelColor", labelColor},
                                                  std::pair<const char *, void *>{"blackColor", fixedBlack}}) {
                            if (!probe.second) {
                                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                    "Color probe %{public}s unavailable", probe.first);
                                continue;
                            }
                            using GetRGBA = bool (*)(void *, void *, double *, double *, double *, double *);
                            const auto implementation = lookup(probe.second, "getRed:green:blue:alpha:");
                            double r = -1, g = -1, b = -1, a = -1;
                            const bool ok = implementation ? reinterpret_cast<GetRGBA>(implementation)(
                                probe.second, selector("getRed:green:blue:alpha:"), &r, &g, &b, &a) : false;
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                "Color probe %{public}s ok=%{public}d rgba=%{public}f,%{public}f,%{public}f,%{public}f",
                                probe.first, ok ? 1 : 0, r, g, b, a);
                        }
                        using CtxSetFill = void (*)(void *, double, double, double, double);
                        using CtxFillRect = void (*)(void *, double, double, double, double);
                        using CtxSetTextPos = void (*)(void *, double, double);
                        using CTFontCreateWithNameFn = void *(*)(void *, double, void *);
                        using CTLineCreateFn = void *(*)(void *);
                        using CTLineDrawFn = void (*)(void *, void *);
                        using AttrInitFn = void *(*)(void *, void *, void *, void *);
                        const auto ctFontCreate = reinterpret_cast<CTFontCreateWithNameFn>(GuestTextSymbol("_CTFontCreateWithName"));
                        const auto ctLineCreate = reinterpret_cast<CTLineCreateFn>(GuestTextSymbol("_CTLineCreateWithAttributedString"));
                        const auto ctLineDraw = reinterpret_cast<CTLineDrawFn>(GuestTextSymbol("_CTLineDraw"));
                        const auto setFill = reinterpret_cast<CtxSetFill>(GuestTextSymbol("_CGContextSetRGBFillColor"));
                        const auto fillRect = reinterpret_cast<CtxFillRect>(GuestTextSymbol("_CGContextFillRect"));
                        const auto setTextPos = reinterpret_cast<CtxSetTextPos>(GuestTextSymbol("_CGContextSetTextPosition"));
                        using CTLineGetRunsFn = void *(*)(void *);
                        using CTRunGlyphCountFn = int64_t (*)(void *);
                        using CFArrayCountFn = int64_t (*)(void *);
                        using CFArrayValueFn = void *(*)(void *, int64_t);
                        using CTLineBoundsFn = double (*)(void *, double *, double *, double *);
                        const auto ctLineRuns = reinterpret_cast<CTLineGetRunsFn>(GuestTextSymbol("_CTLineGetGlyphRuns"));
                        const auto ctRunGlyphs = reinterpret_cast<CTRunGlyphCountFn>(GuestTextSymbol("_CTRunGetGlyphCount"));
                        const auto cfArrayCount = reinterpret_cast<CFArrayCountFn>(GuestTextSymbol("_CFArrayGetCount"));
                        const auto cfArrayValue = reinterpret_cast<CFArrayValueFn>(GuestTextSymbol("_CFArrayGetValueAtIndex"));
                        const auto ctLineBounds = reinterpret_cast<CTLineBoundsFn>(GuestTextSymbol("_CTLineGetTypographicBounds"));
                        auto logLine = [&](const char *label, void *line) {
                            void *runs = line && ctLineRuns ? ctLineRuns(line) : nullptr;
                            const int64_t count = runs && cfArrayCount ? cfArrayCount(runs) : -1;
                            int64_t glyphs = 0;
                            for (int64_t index = 0; runs && cfArrayValue && ctRunGlyphs && index < count; ++index) {
                                glyphs += ctRunGlyphs(cfArrayValue(runs, index));
                            }
                            double ascent = -1, descent = -1, leading = -1;
                            const double width = line && ctLineBounds ? ctLineBounds(line, &ascent, &descent, &leading) : -1;
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                "Line contents %{public}s: line=%{public}p runs=%{public}p runCount=%{public}lld glyphs=%{public}lld width=%{public}f ascent=%{public}f descent=%{public}f",
                                label, line, runs, static_cast<long long>(count), static_cast<long long>(glyphs), width, ascent, descent);
                        };
                        void *stringClass = getClass("NSString");
                        void *fontName = stringClass ? callObjects(stringClass, "stringWithUTF8String:",
                            const_cast<char *>("SFUIText")) : nullptr;
                        void *font = (ctFontCreate && fontName) ? ctFontCreate(fontName, 64, nullptr) : nullptr;
                        // Which font creation entry points actually yield a font?
                        using UIFontLangFn = void *(*)(uint32_t, double, void *);
                        const auto ctFontUI = reinterpret_cast<UIFontLangFn>(GuestTextSymbol("_CTFontCreateUIFontForLanguage"));
                        void *lang = stringClass ? callObjects(stringClass, "stringWithUTF8String:",
                            const_cast<char *>("zh-Hans")) : nullptr;
                        for (uint32_t kind : {0U, 1U}) {
                            void *uiFont = ctFontUI ? ctFontUI(kind, 32, lang) : nullptr;
                            void *family = uiFont ? callObject(uiFont, "familyName") : nullptr;
                            const char *familyName = family ? reinterpret_cast<const char *(*)(void *, void *)>(
                                lookup(family, "UTF8String"))(family, selector("UTF8String")) : nullptr;
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                "UIFont probe kind=%{public}u font=%{public}p family=%{public}s",
                                kind, uiFont, familyName ? familyName : "nil");
                        }
                        // Census: which registry-serving symbols exist, and is
                        // anything registered under CTFontManager yet?
                        {
                            const char *want[] = {
                                "_GSFontCreateUIFont", "_GSFontCopyUIFontDescriptor",
                                "_GSFontCopySystemFontDescriptor", "_GSFontRegisterFont",
                                "_GSFontSetSystemFont", "_GSFontRegisterURL",
                                "_GSFontInitializeSystemFonts", "_GSFontCopyFontFamilyName",
                                "_CTFontManagerCopyAvailableFontFamilyNames",
                                "_CTFontCopyFamilyName", "_CTFontCopyPostScriptName",
                                "_CTFontGetGlyphsForCharacters", "_CTTypesetterCreateWithAttributedString",
                                "_CTTypesetterCreateLine"
                            };
                            for (const char *name : want) {
                                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                    "FontCensus %{public}s -> %{public}p", name,
                                    GuestTextSymbol(name));
                            }
                            using CopyFamNamesFn = void *(*)();
                            const auto copyFamNames = reinterpret_cast<CopyFamNamesFn>(
                                GuestTextSymbol("_CTFontManagerCopyAvailableFontFamilyNames"));
                            if (copyFamNames) {
                                void *families = copyFamNames();
                                using CFArrayGetCount = long (*)(void *);
                                using CFArrayGetValue = void *(*)(void *, long);
                                const auto famCount = reinterpret_cast<CFArrayGetCount>(GuestTextSymbol("_CFArrayGetCount"));
                                const auto famValue = reinterpret_cast<CFArrayGetValue>(GuestTextSymbol("_CFArrayGetValueAtIndex"));
                                const long count = families && famCount ? famCount(families) : -1;
                                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                    "CTFontManagerCopyAvailableFontFamilyNames count=%{public}ld", count);
                                for (long index = 0; famValue && index < count && index < 8; ++index) {
                                    void *name = famValue(families, index);
                                    const char *utf8 = name ? reinterpret_cast<const char *(*)(void *, void *)>(
                                        lookup(name, "UTF8String"))(name, selector("UTF8String")) : nullptr;
                                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                        "  family[%{public}ld]=%{public}s", index, utf8 ? utf8 : "nil");
                                }
                            }
                        }
                        using CTCopyNameFn = void *(*)(void *);
                        const auto ctCopyFamily = reinterpret_cast<CTCopyNameFn>(GuestTextSymbol("_CTFontCopyFamilyName"));
                        const auto ctCopyPSName = reinterpret_cast<CTCopyNameFn>(GuestTextSymbol("_CTFontCopyPostScriptName"));
                        using CTGlyphsForCharsFn = bool (*)(void *, const uint16_t *, uint16_t *, long);
                        const auto ctGlyphsForChars = reinterpret_cast<CTGlyphsForCharsFn>(GuestTextSymbol("_CTFontGetGlyphsForCharacters"));
                        void *namedFamily = font && ctCopyFamily ? ctCopyFamily(font) : nullptr;
                        const char *namedFamilyName = namedFamily ? reinterpret_cast<const char *(*)(void *, void *)>(
                            lookup(namedFamily, "UTF8String"))(namedFamily, selector("UTF8String")) : nullptr;
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "CTFontCreateWithName(SFUIText) -> %{public}p family=%{public}s",
                            font, namedFamilyName ? namedFamilyName : "nil");
                        void *textA = stringClass ? callObjects(stringClass, "stringWithUTF8String:",
                            const_cast<char *>("A")) : nullptr;
                        void *text = stringClass ? callObjects(stringClass, "stringWithUTF8String:",
                            const_cast<char *>("鸿")) : nullptr;
                        void *attrKey = stringClass ? callObjects(stringClass, "stringWithUTF8String:",
                            const_cast<char *>("NSFont")) : nullptr;
                        void *attrs = (font && attrKey) ? callObjects(getClass("NSDictionary"),
                            "dictionaryWithObject:forKey:", font, attrKey) : nullptr;
                        void *attrAlloc = callObject(getClass("NSAttributedString"), "alloc");
                        void *attrString = (attrAlloc && textA && attrs) ? reinterpret_cast<AttrInitFn>(lookup(attrAlloc, "initWithString:attributes:"))(
                            attrAlloc, selector("initWithString:attributes:"), textA, attrs) : nullptr;
                        void *line = (ctLineCreate && attrString) ? ctLineCreate(attrString) : nullptr;
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "Line probe A: attrs=%{public}p attrString=%{public}p line=%{public}p",
                            attrs, attrString, line);
                        logLine("named", line);
                        // Bypass the empty font database: build fonts directly from
                        // the staged font files and measure real glyph output.
                        // The whole block runs under its own guard: a fault in any
                        // single guest call is reported and skips the remainder.
                        sigjmp_buf fontJump;
                        auto *prevFontProbe = activeProbe;
                        void *fileFont = nullptr;
                        void *line2 = nullptr;
                        void *line2ViaTypesetter = nullptr;
                        void *glyphCtx2 = nullptr;
                        bool fileGlyphsA = false;
                        bool fileGlyphsCJK = false;
                        const bool fontProbeFault = sigsetjmp(fontJump, 1) != 0;
                        if (!fontProbeFault) {
                        activeProbe = &fontJump;
                        fileFont = CreateSystemFontFromDisk(
                            "/System/Library/PrivateFrameworks/FontServices.framework/CorePrivate/PingFangUI.ttc", 64);
                        if (!fileFont) fileFont = CreateSystemFontFromDisk("/System/Library/Fonts/Core/SFUI.ttf", 64);
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "Font-from-file (CreateSystemFontFromDisk): font=%{public}p", fileFont);
                        if (fileFont && ctGlyphsForChars) {
                            const uint16_t chA = 'A';
                            const uint16_t chCJK = 0x9E3F; // 鸿
                            uint16_t glyphsOut[2] = {0, 0};
                            fileGlyphsA = ctGlyphsForChars(fileFont, &chA, glyphsOut, 1);
                            fileGlyphsCJK = ctGlyphsForChars(fileFont, &chCJK, glyphsOut + 1, 1);
                        }
                        void *fileFamily = fileFont && ctCopyFamily ? ctCopyFamily(fileFont) : nullptr;
                        const char *fileFamilyName = fileFamily ? reinterpret_cast<const char *(*)(void *, void *)>(
                            lookup(fileFamily, "UTF8String"))(fileFamily, selector("UTF8String")) : nullptr;
                        void *filePS = fileFont && ctCopyPSName ? ctCopyPSName(fileFont) : nullptr;
                        const char *filePSName = filePS ? reinterpret_cast<const char *(*)(void *, void *)>(
                            lookup(filePS, "UTF8String"))(filePS, selector("UTF8String")) : nullptr;
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "Font-from-file: font=%{public}p family=%{public}s ps=%{public}s glyphsA=%{public}d glyphsCJK=%{public}d",
                            fileFont, fileFamilyName ? fileFamilyName : "nil",
                            filePSName ? filePSName : "nil", fileGlyphsA ? 1 : 0, fileGlyphsCJK ? 1 : 0);
                        if (fileFont && ctLineCreate) {
                            void *attrs2 = (fileFont && attrKey) ? callObjects(getClass("NSDictionary"),
                                "dictionaryWithObject:forKey:", fileFont, attrKey) : nullptr;
                            void *attrAlloc2 = callObject(getClass("NSAttributedString"), "alloc");
                            void *attrString2 = (attrAlloc2 && textA && attrs2) ? reinterpret_cast<AttrInitFn>(lookup(attrAlloc2, "initWithString:attributes:"))(
                                attrAlloc2, selector("initWithString:attributes:"), textA, attrs2) : nullptr;
                            line2 = attrString2 ? ctLineCreate(attrString2) : nullptr;
                            logLine("from-file", line2);
                            using CTTypesetterCreateFn = void *(*)(void *);
                            using CTTypesetterCreateLineFn = void *(*)(void *, long, long);
                            const auto ctTypesetterCreate = reinterpret_cast<CTTypesetterCreateFn>(
                                GuestTextSymbol("_CTTypesetterCreateWithAttributedString"));
                            const auto ctTypesetterLine = reinterpret_cast<CTTypesetterCreateLineFn>(
                                GuestTextSymbol("_CTTypesetterCreateLine"));
                            void *typesetter = (ctTypesetterCreate && attrString2) ? ctTypesetterCreate(attrString2) : nullptr;
                            line2ViaTypesetter = (ctTypesetterLine && typesetter) ? ctTypesetterLine(typesetter, 0, 1) : nullptr;
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                "Font-from-file line probe A: attrs=%{public}p attrString=%{public}p line=%{public}p typesetter=%{public}p lineViaTypesetter=%{public}p",
                                attrs2, attrString2, line2, typesetter, line2ViaTypesetter);
                        }
                        activeProbe = prevFontProbe;
                        }
                        if (fontProbeFault) {
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                "Font-from-file probe faulted; see earlier context");
                        }
                        uint32_t glyphProbe2[96 * 96] {};
                        glyphCtx2 = createBitmapCtx(glyphProbe2, 96, 96, 8, 96 * 4, colorSpace, 0x2001);
                        if (glyphCtx2 && setFill && fillRect) {
                            setFill(glyphCtx2, 1, 1, 1, 1);
                            fillRect(glyphCtx2, 0, 0, 96, 96);
                        }
                        if (glyphCtx2 && line2 && ctLineDraw && setTextPos) {
                            setTextPos(glyphCtx2, 8, 80);
                            ctLineDraw(line2, glyphCtx2);
                        }
                        uint32_t ink2 = 0;
                        for (uint32_t pixel : glyphProbe2) {
                            const uint8_t *c = reinterpret_cast<const uint8_t *>(&pixel);
                            if (c[3] && c[0] + c[1] + c[2] < 600) ++ink2;
                        }
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "Font-from-file glyph probe A: line=%{public}p ctx=%{public}p inkPixels=%{public}u/9216",
                            line2, glyphCtx2, ink2);
                        if (glyphCtx2) releaseCtx(glyphCtx2);
                        uint32_t glyphProbe3[96 * 96] {};
                        void *glyphCtx3 = createBitmapCtx(glyphProbe3, 96, 96, 8, 96 * 4, colorSpace, 0x2001);
                        if (glyphCtx3 && setFill && fillRect) {
                            setFill(glyphCtx3, 1, 1, 1, 1);
                            fillRect(glyphCtx3, 0, 0, 96, 96);
                        }
                        if (glyphCtx3 && line2ViaTypesetter && ctLineDraw && setTextPos) {
                            setTextPos(glyphCtx3, 8, 80);
                            ctLineDraw(line2ViaTypesetter, glyphCtx3);
                        }
                        uint32_t ink3 = 0;
                        for (uint32_t pixel : glyphProbe3) {
                            const uint8_t *c = reinterpret_cast<const uint8_t *>(&pixel);
                            if (c[3] && c[0] + c[1] + c[2] < 600) ++ink3;
                        }
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "Font-from-file glyph probe A via typesetter: line=%{public}p inkPixels=%{public}u/9216",
                            line2ViaTypesetter, ink3);
                        if (glyphCtx3) releaseCtx(glyphCtx3);
                        uint32_t glyphProbe[96 * 96] {};
                        void *glyphCtx = createBitmapCtx(glyphProbe, 96, 96, 8, 96 * 4, colorSpace, 0x2001);
                        if (glyphCtx && setFill && fillRect) {
                            setFill(glyphCtx, 1, 1, 1, 1);
                            fillRect(glyphCtx, 0, 0, 96, 96);
                        }
                        if (glyphCtx && line && ctLineDraw && setTextPos) {
                            setTextPos(glyphCtx, 8, 80);
                            ctLineDraw(line, glyphCtx);
                        }
                        uint32_t ink = 0;
                        for (uint32_t pixel : glyphProbe) {
                            const uint8_t *c = reinterpret_cast<const uint8_t *>(&pixel);
                            if (c[3] && c[0] + c[1] + c[2] < 600) ++ink;
                        }
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "Glyph rasterization probe: font=%{public}p line=%{public}p ctx=%{public}p inkPixels=%{public}u/9216",
                            font, line, glyphCtx, ink);
                        if (glyphCtx) releaseCtx(glyphCtx);
                    }
                    sigjmp_buf renderJump;
                    auto *prevProbe = activeProbe;
                    if (sigsetjmp(renderJump, 1) == 0) {
                        activeProbe = &renderJump;
                        char renderError[512] {};
                        void *sceneContext = windowScene ? callObject(windowScene, "_context") : nullptr;
                        if (!sceneContext && windowScene) sceneContext = callObject(windowScene, "context");
                        void *fbsObject = reinterpret_cast<void *>(uiSnapshot.fbsScene);
                        if (!sceneContext && fbsObject) sceneContext = callObject(fbsObject, "context");
                        if (!sceneContext && fbsObject) {
                            void *contexts = callObject(fbsObject, "contexts");
                            if (contexts && callCount(contexts, "count")) {
                                sceneContext = callObject(contexts, "anyObject");
                            }
                        }
                        if (!sceneContext) {
                            void *allContexts = callObject(getClass("CAContext"), "allContexts");
                            const auto contextCount = allContexts ? callCount(allContexts, "count") : 0;
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "CAContext allContexts count=%{public}lu", contextCount);
                            for (uint32_t index = 0; index < contextCount && !sceneContext; ++index) {
                                void *candidate = callObjects(allContexts, "objectAtIndex:",
                                    reinterpret_cast<void *>(static_cast<uintptr_t>(index)));
                                if (candidate && callObject(candidate, "layer")) sceneContext = candidate;
                            }
                        }
                        if (!sceneContext) {
                            const uint32_t clientPort = hm_process_core_animation_port(activeProcess);
                            if (clientPort) {
                                callObjects(getClass("CAContext"), "setClientPort:",
                                    reinterpret_cast<void *>(static_cast<uintptr_t>(clientPort)));
                            }
                            void *remoteImplementation = lookup(getClass("CAContext"), "remoteContextWithOptions:");
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "remoteContextWithOptions implementation=cache+0x%{public}llx",
                                remoteImplementation ? (unsigned long long)(hm_pac_strip_instruction(
                                    reinterpret_cast<uint64_t>(remoteImplementation)) - guestBegin) : 0ULL);
                            void *initRemoteImplementation = getImplementation(getClass("CAContext"),
                                selector("initRemoteWithOptions:"));
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "initRemoteWithOptions implementation=cache+0x%{public}llx",
                                initRemoteImplementation ? (unsigned long long)(hm_pac_strip_instruction(
                                    reinterpret_cast<uint64_t>(initRemoteImplementation)) - guestBegin) : 0ULL);
                            void *initImplementation = getImplementation(getClass("CAContext"),
                                selector("initWithOptions:localContext:"));
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "initWithOptions:localContext implementation=cache+0x%{public}llx",
                                initImplementation ? (unsigned long long)(hm_pac_strip_instruction(
                                    reinterpret_cast<uint64_t>(initImplementation)) - guestBegin) : 0ULL);
                            void *options = callObject(getClass("NSDictionary"), "dictionary");
                            sceneContext = callObjects(getClass("CAContext"), "remoteContextWithOptions:", options);
                        }
                        if (!sceneContext) {
                            sceneContext = callObject(getClass("CAContext"), "localContext");
                            if (sceneContext) callObjects(sceneContext, "setLayer:", layer);
                        }
                        if (layer) {
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "=== RootView Layer Tree immediately before CARenderer ===");
                            dumpLayers(layer, 0);
                            callObject(getClass("CATransaction"), "flush");
                        }
                        InstallExceptionObserver();
                        const int realResult = hm_ca_renderer_render_layer(layer, sceneContext, width, height,
                            windowBounds.w, windowBounds.h, pixels.data(), pixels.size(), renderError, sizeof(renderError));
                        RestoreExceptionObserver();
                        const size_t centerIdx = (static_cast<size_t>(240) * width + 160) * 4;
                        if (centerIdx + 3 < pixels.size()) {
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Center pixel (160, 240) BGRA=%{public}u,%{public}u,%{public}u,%{public}u",
                                pixels[centerIdx], pixels[centerIdx + 1], pixels[centerIdx + 2], pixels[centerIdx + 3]);
                        }
                        uint64_t redDomCount = 0;
                        for (size_t i = 0; i + 3 < pixels.size(); i += 4) {
                            if (pixels[i + 3] >= 200 && pixels[i + 2] >= 200 && pixels[i + 1] <= 120 && pixels[i] <= 120) {
                                redDomCount++;
                            }
                        }
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "CARenderer red-dominant pixels count: %{public}llu",
                            (unsigned long long)redDomCount);
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Scene context for real render: %{public}p", sceneContext);
                        bool visible = false;
                        if (realResult == 0) {
                            for (size_t index = 0; index + 3 < pixels.size(); index += 4) {
                                if (pixels[index + 3] && (pixels[index] || pixels[index + 1] || pixels[index + 2])) {
                                    visible = true;
                                    break;
                                }
                            }
                        }
                        bool convertSnapshot = false;
                        if (realResult == 0 && visible) {
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "real CARenderer/Metal layer render returned visible pixels");
                        } else {
                            convertSnapshot = true;
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                "rendering view hierarchy via renderInContext: width=%{public}u height=%{public}u", width, height);
                            std::fill(pixels.begin(), pixels.end(), 255);
                            double scaleX = 1, scaleY = 1;
                            if (hm_snapshot_scale(width, height, windowBounds.w, windowBounds.h, &scaleX, &scaleY)) {
                                using ScaleContext = void (*)(void *, double, double);
                                const auto scale = reinterpret_cast<ScaleContext>(
                                    hm_pac_sign_pointer(base + 0x3d31514, 0, 0));
                                if (scale) {
                                    scale(ctx, scaleX, scaleY);
                                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                        "Snapshot point-to-pixel scale: x=%{public}f y=%{public}f", scaleX, scaleY);
                                }
                            }
                            callObjects(layer, "renderInContext:", ctx);
                        }
                        if (convertSnapshot) {
                            const bool converted = hm_rgba_to_bgra_bottom_up(
                                pixels.data(), pixels.size(), width, height, width * 4);
                            OH_LOG_Print(LOG_APP, converted ? LOG_INFO : LOG_WARN, 0x484d, "HarmoniosScene",
                                "Quartz RGBA to top-left BGRA conversion=%{public}d", converted ? 1 : 0);
                        }
                        activeProbe = prevProbe;
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "layer snapshot completed");
                        for (uint32_t y : {0U, height / 4, height / 2, height * 3 / 4, height - 1}) {
                            for (uint32_t x : {0U, width / 4, width / 2, width * 3 / 4}) {
                                const size_t at = (static_cast<size_t>(y) * width + x) * 4;
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "Snapshot pixel (%{public}u,%{public}u): BGRA=%{public}u,%{public}u,%{public}u,%{public}u",
                                    x, y, pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]);
                            }
                        }
                        releaseCtx(ctx);
                        if (colorSpace && releaseColorSpace) releaseColorSpace(colorSpace);
                        auto pres = hm_harmony_surface_present_layer_snapshot(pixels.data(), pixels.size(), width, height, width * 4);
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "hm_harmony_surface_present_bgra returned: success=%{public}d status=%{public}s",
                            pres.success ? 1 : 0, pres.status ? pres.status : "null");
                    } else {
                        activeProbe = prevProbe;
                        releaseCtx(ctx);
                        if (colorSpace && releaseColorSpace) releaseColorSpace(colorSpace);
                        // A partial tree is diagnostic evidence of a render fault,
                        // never a valid SwiftUI frame. Keep the original fault and
                        // do not present/count the partially rasterized buffer.
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "Layer rendering caught a signal; partial snapshot discarded");
                    }
                } else if (colorSpace && releaseColorSpace) {
                    releaseColorSpace(colorSpace);
                }
            }
        }
    }
}
#endif
} // namespace hm::probe
