#include "scene.h"
#include "harmony_surface.h"
#include "bgra_frame.h"
#include "ca_layer_renderer.h"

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
        }

        if (handEvent) {
            void *enqueueImp = lookup(application, "_enqueueHIDEvent:");
            if (enqueueImp) {
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosTouch", "Calling [UIApplication _enqueueHIDEvent:]");
                callObjects(application, "_enqueueHIDEvent:", handEvent);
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

void GuestSceneCalls::InspectWindow(void *window, void *application, const HmCacheImage *guest, uint64_t base)
{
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
                for (void *target : {rootView, rootViewController, hostingView, hostingVC}) {
                    if (!target) continue;
                    const char *targetClass = getClassName(getObjectClass(target));
                    unsigned count = 0;
                    auto **methods = copyMethods(getObjectClass(target), &count);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "Methods for %{public}s (%{public}p) total=%{public}u:", targetClass ? targetClass : "null", target, count);
                    for (unsigned index = 0; methods && index < count && index < 2048; ++index) {
                        const auto address = hm_pac_strip_data(reinterpret_cast<uint64_t>(methodName(methods[index])));
                        char name[192] {};
                        for (size_t n = 0; n + 1 < sizeof(name); ++n) {
                            if (hm_guest_copy_in(activeGuest, address + n,
                                    reinterpret_cast<uint8_t *>(name + n), 1) || !name[n]) break;
                        }
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "  [%{public}s] #%{public}u: %{public}s", targetClass ? targetClass : "", index, name);
                    }
                    if (methods) freeMethods(methods);
                }
                using CopyIvars = void **(*)(void *, unsigned *);
                using IvarName = const char *(*)(void *);
                using IvarOffset = ptrdiff_t (*)(void *);
                auto copyIvars = reinterpret_cast<CopyIvars>(GuestObjcRuntimeSymbol("_class_copyIvarList"));
                auto ivarName = reinterpret_cast<IvarName>(GuestObjcRuntimeSymbol("_ivar_getName"));
                auto ivarOffset = reinterpret_cast<IvarOffset>(GuestObjcRuntimeSymbol("_ivar_getOffset"));
                for (void *target : {hostingView, hostingVC}) {
                    if (!target || !copyIvars || !ivarName || !ivarOffset) continue;
                    const char *targetClass = getClassName(getObjectClass(target));
                    unsigned count = 0;
                    auto **ivars = copyIvars(getObjectClass(target), &count);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "Ivars for %{public}s (%{public}p) count=%{public}u:", targetClass ? targetClass : "", target, count);
                    for (unsigned i = 0; ivars && i < count; ++i) {
                        const char *n = ivarName(ivars[i]);
                        ptrdiff_t off = ivarOffset(ivars[i]);
                        uint64_t val = 0;
                        hm_guest_copy_in(activeGuest, reinterpret_cast<uint64_t>(target) + off, reinterpret_cast<uint8_t *>(&val), 8);
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "  ivar[%{public}u]: %{public}s off=%{public}td val=0x%{public}llx", i, n ? n : "", off, (unsigned long long)val);
                    }
                    if (ivars) freeMethods(ivars);
                }
                if (hostingView) {
                    uint64_t rootVal = 0;
                    hm_guest_copy_in(activeGuest, reinterpret_cast<uint64_t>(hostingView) + 416, reinterpret_cast<uint8_t *>(&rootVal), 8);
                    void *rootObj = reinterpret_cast<void *>(rootVal);
                    if (rootObj) {
                        const char *rc = getClassName(getObjectClass(rootObj));
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "hostingView._rootView class=%{public}s (%{public}p)", rc ? rc : "", rootObj);
                    }
                    uint64_t baseVal = 0;
                    hm_guest_copy_in(activeGuest, reinterpret_cast<uint64_t>(hostingView) + 456, reinterpret_cast<uint8_t *>(&baseVal), 8);
                    void *baseObj = reinterpret_cast<void *>(baseVal);
                    if (baseObj) {
                        const char *baseClass = getClassName(getObjectClass(baseObj));
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "hostingView._base class=%{public}s (%{public}p)", baseClass ? baseClass : "", baseObj);
                        if (copyIvars && ivarName && ivarOffset) {
                            unsigned count = 0;
                            auto **baseIvars = copyIvars(getObjectClass(baseObj), &count);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Ivars for _base count=%{public}u:", count);
                            for (unsigned i = 0; baseIvars && i < count; ++i) {
                                const char *n = ivarName(baseIvars[i]);
                                ptrdiff_t off = ivarOffset(baseIvars[i]);
                                uint64_t val = 0;
                                hm_guest_copy_in(activeGuest, reinterpret_cast<uint64_t>(baseObj) + off, reinterpret_cast<uint8_t *>(&val), 8);
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "  _base ivar[%{public}u]: %{public}s off=%{public}td val=0x%{public}llx", i, n ? n : "", off, (unsigned long long)val);
                            }
                            if (baseIvars) freeMethods(baseIvars);
                        }
                        if (copyMethods && methodName) {
                            unsigned count = 0;
                            auto **baseMethods = copyMethods(getObjectClass(baseObj), &count);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Methods for _base (%{public}s) count=%{public}u:", baseClass ? baseClass : "", count);
                            for (unsigned i = 0; baseMethods && i < count; ++i) {
                                const auto address = hm_pac_strip_data(reinterpret_cast<uint64_t>(methodName(baseMethods[i])));
                                char name[128] {};
                                for (size_t n = 0; n + 1 < sizeof(name); ++n) {
                                    if (hm_guest_copy_in(activeGuest, address + n, reinterpret_cast<uint8_t *>(name + n), 1) || !name[n]) break;
                                }
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "  _base method[%{public}u]: %{public}s", i, name);
                            }
                            if (baseMethods) freeMethods(baseMethods);
                        }
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Invoking sceneWillEnterForeground and sceneDidActivate on _base");
                        callObject(baseObj, "sceneWillEnterForeground");
                        callObject(baseObj, "sceneDidActivate");
                        callObject(baseObj, "sceneDidBecomeKey");
                        if (lookup(baseObj, "windowDidMoveToSceneWithNotification:")) {
                            callObjects(baseObj, "windowDidMoveToSceneWithNotification:", nullptr);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Called windowDidMoveToSceneWithNotification on _base");
                        }
                    }
                }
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
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Tree[%{public}d] layer=%{public}p class=%{public}s del=%{public}s rgba=(%{public}.2f,%{public}.2f,%{public}.2f,%{public}.2f)",
                depth, curLayer, className ? className : "null", delName, r, g, b, a);
            void *subs = callObject(curLayer, "sublayers");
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
        if (rootView) {
            callObject(rootView, "setNeedsLayout");
            callObject(rootView, "layoutIfNeeded");
            callObject(rootView, "setNeedsDisplay");
            void *subviews = callObject(rootView, "subviews");
            if (subviews) {
                size_t subCount = callCount(subviews, "count");
                for (size_t i = 0; i < subCount; ++i) {
                    void *sv = callObjects(subviews, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                    if (sv) {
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
                        const auto setFill = reinterpret_cast<FillColor>(GuestObjcRuntimeSymbol("_CGContextSetRGBFillColor"));
                        const auto fillRect = reinterpret_cast<FillRect>(GuestObjcRuntimeSymbol("_CGContextFillRect"));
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
                                "real CARenderer result=%{public}d visible=%{public}d; trying UIKit view hierarchy",
                                realResult, visible ? 1 : 0);
                            using BeginImage = void (*)(double, double, bool, double);
                            using GetImage = void *(*)();
                            using EndImage = void (*)();
                            using DrawImage = void (*)(void *, double, double, double, double, void *);
                            const auto begin = reinterpret_cast<BeginImage>(GuestObjcRuntimeSymbol(
                                "_UIGraphicsBeginImageContextWithOptions"));
                            const auto getImage = reinterpret_cast<GetImage>(GuestObjcRuntimeSymbol(
                                "_UIGraphicsGetImageFromCurrentImageContext"));
                            const auto end = reinterpret_cast<EndImage>(GuestObjcRuntimeSymbol("_UIGraphicsEndImageContext"));
                            const auto drawImage = reinterpret_cast<DrawImage>(GuestObjcRuntimeSymbol("_CGContextDrawImage"));
                            if (begin && getImage && end && drawImage) {
                                begin(width, height, false, 0.0);
                                const auto drawSelector = selector("drawViewHierarchyInRect:afterScreenUpdates:");
                                const auto drawImplementation = lookup(rootView,
                                    "drawViewHierarchyInRect:afterScreenUpdates:");
                                using DrawHierarchy = bool (*)(void *, void *, double, double, double, double, bool);
                                if (drawImplementation) {
                                    reinterpret_cast<DrawHierarchy>(drawImplementation)(rootView, drawSelector,
                                        0, 0, width, height, true);
                                }
                                void *image = getImage();
                                void *cgImage = image ? callObject(image, "CGImage") : nullptr;
                                if (cgImage) drawImage(ctx, 0, 0, width, height, cgImage);
                                end();
                                visible = false;
                                for (size_t index = 0; index + 3 < pixels.size(); index += 4) {
                                    if (pixels[index + 3] && (pixels[index] || pixels[index + 1] || pixels[index + 2])) {
                                        visible = true;
                                        break;
                                    }
                                }
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "UIKit view hierarchy visible=%{public}d", visible ? 1 : 0);
                            }
                            if (!visible) {
                                double scaleX = 1, scaleY = 1;
                                if (hm_snapshot_scale(width, height, windowBounds.w, windowBounds.h,
                                        &scaleX, &scaleY)) {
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
