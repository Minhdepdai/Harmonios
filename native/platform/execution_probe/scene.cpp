#include "scene.h"
#if defined(__linux__) || defined(__OHOS__)
#include <sys/syscall.h>
#endif
#include "webkit_bridge.h"
#include "jsvm_bridge.h"
#include "kit_bridges.h"
#include "harmony_surface.h"
#include "harmony_surface_state.h"
#include "ca_layer_renderer.h"

extern "C" unsigned hm_iokit_rejected_tokens(unsigned char *, unsigned);

namespace hm::probe {

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
void UpdateStandaloneInitContextDisplay(GuestSceneCalls &calls, void *displayConfig);
void *BuildCompleteStandaloneTraitCollection(GuestSceneCalls &calls, void *baseTraits);
#endif

// Experimental scene bring-up after the original App run has stopped. This
// may invoke lifecycle callbacks; it never establishes a rendered-frame claim.
extern "C" int HmProbeUiScene()
{
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
    struct GuestStoppingGuard {
        std::atomic<bool> *previous;
        ~GuestStoppingGuard() { guestStopping = previous; }
    } stoppingGuard {guestStopping};
    // This independent post-run scene probe must not inherit the original App
    // run's stop gate. Other worker threads retain their own stop state.
    guestStopping = nullptr;
    const auto *guest = activeGuest ? activeGuest : CurrentSession().g_activeGuest;
    const auto base = guestBegin ? guestBegin : CurrentSession().g_guestBegin;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "HmProbeUiScene: guest=%{public}p base=%{public}p",
        guest, reinterpret_cast<void*>(base));
    if (!guest) return 0;
return GuestSceneCalls{}.Probe(guest, base);
#else
    return 0;
#endif
}

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
int GuestSceneCalls::Probe(const HmCacheImage *guest, uint64_t base)
{
    const auto monotonicNow = []() {
        timespec now {};
        clock_gettime(CLOCK_MONOTONIC, &now);
        return uint64_t(now.tv_sec) * 1000000000ULL + now.tv_nsec;
    };
    const uint64_t sceneStartedNs = monotonicNow();
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosBenchmark",
        "scene.begin ns=%{public}llu guest=%{public}llu", (unsigned long long)sceneStartedNs,
        (unsigned long long)CurrentSession().logicalPid);
    static constexpr bool kRunOffscreenProbeDuringWindowBringup = false;
    if (kRunOffscreenProbeDuringWindowBringup && !CurrentSession().caRendererProbeAttempted.exchange(true, std::memory_order_acq_rel)) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
            "probe thread isMain=%{public}lu", callCount(getClass("NSThread"), "isMainThread"));
        std::vector<char> caProbeJson(16384, 0);
        hm_safe_ca_renderer_probe_scene3(caProbeJson.data(), caProbeJson.size());
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
            "probe result: %{public}s", caProbeJson.data());
    }
    const bool attempted = uiSnapshot.attempted;
    const auto priorRetry = uiSnapshot.retryCount;
    const auto priorScene = uiSnapshot.uiScene;
    const auto priorSession = uiSnapshot.sceneSession;
    const auto priorConfig = uiSnapshot.sceneConfiguration;
    const auto priorFailureStage = uiSnapshot.failureStage;
    const auto priorFailurePc = uiSnapshot.faultPc;
    const auto priorWorkspaceFaultPc = uiSnapshot.workspaceFaultPc;
    const auto priorWindow = uiSnapshot.window;
    if (uiSnapshot.inspected && priorWindow && !HasPendingGuestTouch()) {
        return 1;
    }
    const auto established = CurrentSession().g_establishedWindow.load(std::memory_order_acquire) ?
        CurrentSession().g_establishedWindow.load(std::memory_order_acquire) : priorWindow;
    if (established && HasPendingGuestTouch()) {
        void *existingWindow = reinterpret_cast<void *>(established);
        void *application = callObject(getClass("UIApplication"), "sharedApplication");
        if (existingWindow && application) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosTouch",
                "Fast-path: dispatching pending touches to established window=%{public}p", existingWindow);
            DispatchPendingTouches(existingWindow, application, guest, base);
            InspectWindow(existingWindow, application, guest, base);
            return 1;
        }
    }
    uiSnapshot = {};
    uiSnapshot.failureStage = priorFailureStage;
    uiSnapshot.faultPc = priorFailurePc;
    uiSnapshot.workspaceFaultPc = priorWorkspaceFaultPc;
    uiSnapshot.attempted = attempted;
    uiSnapshot.retryCount = priorRetry;
    uiSnapshot.uiScene = priorScene;
    uiSnapshot.sceneSession = priorSession;
    uiSnapshot.sceneConfiguration = priorConfig;
    uiSnapshot.stage = 1;
    {
        using Dlsym = void *(*)(void *, const char *);
        const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
        using PthreadMain = int (*)();
        const auto pthreadMain = dlsym ? reinterpret_cast<PthreadMain>(
            dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "pthread_main_np")) : nullptr;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Scene thread identity: NSThread.main=%{public}lu pthread_main_np=%{public}d",
            callCount(getClass("NSThread"), "isMainThread"), pthreadMain ? pthreadMain() : -1);
    }
    {
        void *dlClass = getClass("CADisplayLink");
        if (dlClass) {
            void *addToRunLoop = getImplementation(dlClass, selector("addToRunLoop:forMode:"));
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "CADisplayLink addToRunLoop:forMode: impl=cache+0x%{public}llx",
                addToRunLoop ? (unsigned long long)(hm_pac_strip_instruction(
                    reinterpret_cast<uint64_t>(addToRunLoop)) - guestBegin) : 0ULL);
        }
    }
    using Dlsym = void *(*)(void *, const char *);
    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    using MachInit = void (*)();
    const auto machInit = dlsym ? reinterpret_cast<MachInit>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "mach_init")) : nullptr;
    if (machInit) machInit();
    using RenderServerPort = uint32_t (*)(void *);
    const auto renderServerPort = reinterpret_cast<RenderServerPort>(
        GuestObjcRuntimeSymbol("_CARenderServerGetServerPort"));
    uint64_t taskSelfPointer = 0;
    uint32_t taskSelf = 0;
    if (activeGuest) {
        hm_cache_data_fault(activeGuest, 0x1e016b080ULL);
        hm_guest_copy_in(activeGuest, 0x1e016b080ULL, reinterpret_cast<uint8_t *>(&taskSelfPointer), 8);
        taskSelfPointer = hm_pac_strip_data(taskSelfPointer);
        if (taskSelfPointer) {
            hm_cache_data_fault(activeGuest, taskSelfPointer);
            hm_guest_copy_in(activeGuest, taskSelfPointer, reinterpret_cast<uint8_t *>(&taskSelf), 4);
        }
    }
    // Call-time gate witness: read every gate CARenderServerGetServerPort
    // consults, immediately around the direct call.
    uint8_t earlyB = 0xee, bssB = 0xee;
    uint32_t earlyG = 0xeeeeeeee, g3544v = 0xeeeeeeee, slotV = 0xeeeeeeee;
    if (activeGuest) {
        if (CurrentSession().g_rsEarlyByte) hm_guest_copy_in(activeGuest, CurrentSession().g_rsEarlyByte, &earlyB, 1);
        if (CurrentSession().g_rsBssFlag) hm_guest_copy_in(activeGuest, CurrentSession().g_rsBssFlag, &bssB, 1);
        if (CurrentSession().g_rsEarlyGlobal) hm_guest_copy_in(activeGuest, CurrentSession().g_rsEarlyGlobal,
            reinterpret_cast<uint8_t *>(&earlyG), 4);
        if (CurrentSession().g_rs3544) hm_guest_copy_in(activeGuest, CurrentSession().g_rs3544,
            reinterpret_cast<uint8_t *>(&g3544v), 4);
        if (CurrentSession().g_rsBootstrapSlot) hm_guest_copy_in(activeGuest, CurrentSession().g_rsBootstrapSlot,
            reinterpret_cast<uint8_t *>(&slotV), 4);
    }
    const uint32_t serverPort = renderServerPort ? renderServerPort(nullptr) : 0;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "CARenderServerGetServerPort=0x%{public}x taskSelfPointer=0x%{public}llx taskSelf=0x%{public}x",
        serverPort, (unsigned long long)taskSelfPointer, taskSelf);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "RS gates@call: earlyB=%{public}u earlyG=0x%{public}x g3544=0x%{public}x bssB=0x%{public}x slot=0x%{public}x",
        earlyB, earlyG, g3544v, bssB, slotV);
    // libxpc lookup-connection witness: the send path (0x18059dae8) reads
    // x25=[0x1e016b000+120], x24=[x25+24] (connection object), sends to
    // [x24+24] (full 64-bit struct pointer to xpc_pipe).
    if (activeGuest && CurrentSession().g_libxpcPage) {
        uint64_t root = 0;
        if (hm_guest_copy_in(activeGuest, CurrentSession().g_libxpcPage + 120,
                reinterpret_cast<uint8_t *>(&root), 8) == 0 && root) {
            uint64_t conn = 0;
            if (hm_guest_copy_in(activeGuest, root + 24,
                    reinterpret_cast<uint8_t *>(&conn), 8) == 0 && conn) {
                uint8_t c0 = 0, c4 = 0;
                uint64_t connSend = 0;
                hm_guest_copy_in(activeGuest, conn, &c0, 1);
                hm_guest_copy_in(activeGuest, conn + 4, &c4, 1);
                hm_guest_copy_in(activeGuest, conn + 24,
                    reinterpret_cast<uint8_t *>(&connSend), 8);
                const uint64_t connSendStripped = hm_pac_strip_data(connSend);

                uint32_t connWords[16] = {};
                hm_guest_copy_in(activeGuest, conn, reinterpret_cast<uint8_t *>(connWords), 64);

                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "libxpc conn: obj=0x%{public}llx c0=%{public}u c4=%{public}u connSend=0x%{public}llx stripped=0x%{public}llx",
                    (unsigned long long)conn, c0, c4,
                    (unsigned long long)connSend, (unsigned long long)connSendStripped);
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "libxpc conn words: [0..7]={0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x} [8..15]={0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x}",
                    connWords[0], connWords[1], connWords[2], connWords[3],
                    connWords[4], connWords[5], connWords[6], connWords[7],
                    connWords[8], connWords[9], connWords[10], connWords[11],
                    connWords[12], connWords[13], connWords[14], connWords[15]);

                uint32_t sendWords[16] = {};
                const bool sendOk = connSendStripped &&
                    hm_guest_copy_in(activeGuest, connSendStripped,
                        reinterpret_cast<uint8_t *>(sendWords), 64) == 0;
                if (connSendStripped) {
                    const uint32_t r32 = (sendOk && sendWords[8]) ? hm_process_port_rights(activeProcess, sendWords[8]) : 0;
                    const uint32_t r36 = (sendOk && sendWords[9]) ? hm_process_port_rights(activeProcess, sendWords[9]) : 0;
                    const uint32_t r40 = (sendOk && sendWords[10]) ? hm_process_port_rights(activeProcess, sendWords[10]) : 0;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "connSend obj 0x%{public}llx: %s w28(state)=%{public}u w32(p0)=0x%{public}x(r=%{public}u) w36(p1)=0x%{public}x(r=%{public}u) w40(p2)=0x%{public}x(r=%{public}u) w48(flags)=0x%{public}x",
                        (unsigned long long)connSendStripped, sendOk ? "mapped" : "UNMAPPED",
                        sendWords[7], sendWords[8], r32, sendWords[9], r36, sendWords[10], r40, sendWords[12]);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "connSend words: [0..7]={0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x} [8..15]={0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x}",
                        sendWords[0], sendWords[1], sendWords[2], sendWords[3],
                        sendWords[4], sendWords[5], sendWords[6], sendWords[7],
                        sendWords[8], sendWords[9], sendWords[10], sendWords[11],
                        sendWords[12], sendWords[13], sendWords[14], sendWords[15]);
                    if (sendWords[7] == 2) {
                        const uint32_t one = 1;
                        hm_guest_copy_out(activeGuest, connSendStripped + 28, reinterpret_cast<const uint8_t *>(&one), 4);
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Resetting connSend 0x%{public}llx state from 2 to 1 for bootstrap lookup test",
                            (unsigned long long)connSendStripped);
                    }
                }
            }
        }
    }
    // Diagnostic: call bootstrap_look_up("com.apple.CARenderServer") directly
    // through the same libxpc path CA uses. Distinguishes "libxpc lookup
    // mechanism broken" from "CA's call context differs".
    {
        using BootstrapLookUp = uint32_t (*)(uint32_t, const char *, uint32_t *);
        const auto lookUp = reinterpret_cast<BootstrapLookUp>(CurrentSession().g_rsLookUpFn);
        uint32_t outPort = 0;
        const uint32_t lu = lookUp && slotV != 0xeeeeeeee && slotV != 0
            ? lookUp(slotV, "com.apple.CARenderServer", &outPort) : 0xdead;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "bootstrap_look_up(CARenderServer)=%{public}x out=0x%{public}x (fn=0x%{public}llx)",
            lu, outPort, (unsigned long long)CurrentSession().g_rsLookUpFn);
        if (activeGuest && CurrentSession().g_libxpcPage) {
            uint64_t root = 0;
            if (hm_guest_copy_in(activeGuest, CurrentSession().g_libxpcPage + 120, reinterpret_cast<uint8_t *>(&root), 8) == 0 && root) {
                uint64_t conn = 0;
                if (hm_guest_copy_in(activeGuest, root + 24, reinterpret_cast<uint8_t *>(&conn), 8) == 0 && conn) {
                    uint64_t connSend = 0;
                    hm_guest_copy_in(activeGuest, conn + 24, reinterpret_cast<uint8_t *>(&connSend), 8);
                    const uint64_t stripped = hm_pac_strip_data(connSend);
                    uint32_t sendWordsAfter[16] = {};
                    if (stripped && hm_guest_copy_in(activeGuest, stripped, reinterpret_cast<uint8_t *>(sendWordsAfter), 64) == 0) {
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "connSend post-lookup: w28(state)=%{public}u w32=0x%{public}x w36=0x%{public}x w40=0x%{public}x w48=0x%{public}x",
                            sendWordsAfter[7], sendWordsAfter[8], sendWordsAfter[9], sendWordsAfter[10], sendWordsAfter[12]);
                    }
                }
            }
        }
    }
    const uint32_t initialClientPort = hm_process_core_animation_port(activeProcess);
    if (initialClientPort) {
        callObjects(getClass("CAContext"), "setClientPort:",
            reinterpret_cast<void *>(static_cast<uintptr_t>(initialClientPort)));
    }
    auto *applicationClass = getClass("UIApplication");
    if (!applicationClass) return 0;
    uiSnapshot.stage = 2;
    const auto sharedSelector = selector("sharedApplication");
    uiSnapshot.stage = 3;
    const auto sharedImplementation = getImplementation(
        getObjectClass(applicationClass), sharedSelector);
    if (!sharedImplementation) return 0;
    uiSnapshot.stage = 4;
    auto *application = reinterpret_cast<UnaryMethod>(
        hm_pac_sign_pointer(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(sharedImplementation)), 0, 0))(
        applicationClass, sharedSelector);
    uiSnapshot.application = reinterpret_cast<uint64_t>(application);
    if (!application) return 0;
    EnsureFontsInitialized(base);
    CurrentSession().applicationEstablished.store(true, std::memory_order_release);
    const char *const applicationSelectors[] = {
        "_createSceneForSession:",
        "_createSceneForSession:withTransitionContext:",
        "_requestSceneSessionActivation:userActivity:options:errorHandler:",
        "requestSceneSessionActivation:userActivity:options:errorHandler:",
        "_sceneForSession:",
        "_supportsSceneLifecycle",
        "_isSceneLifecycleSupported",
    };
    const auto applicationClassObject = getObjectClass(application);
    for (uint32_t index = 0; index < 7; ++index) {
        if (respondsToSelector(applicationClassObject,
                selector(applicationSelectors[index]))) {
            uiSnapshot.applicationSelectorMask |= 1U << index;
        }
    }
    void *delegate = callObject(application, "delegate");
    uiSnapshot.delegate = reinterpret_cast<uint64_t>(delegate);
    if (delegate) {
        const auto delegateClass = getObjectClass(delegate);
        const char *const delegateSelectors[] = {
            "scene:willConnectToSession:options:",
            "application:configurationForConnectingSceneSession:options:",
            "_scene:willConnectToSession:options:",
        };
        for (uint32_t index = 0; index < 3; ++index) {
            if (respondsToSelector(delegateClass, selector(delegateSelectors[index]))) {
                uiSnapshot.delegateSelectorMask |= 1U << index;
            }
        }
    }
    uiSnapshot.stage = 5;
    void *windows = callObject(application, "windows");
    void *keyWindow = callObject(application, "keyWindow");
    void *connectedScenes = callObject(application, "connectedScenes");
    void *openSessions = callObject(application, "openSessions");
    const auto sceneCount = connectedScenes ? callCount(connectedScenes, "count") : 0;
    const auto sessionCount = openSessions ? callCount(openSessions, "count") : 0;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "AppStatus: keyWin=%{public}p scenes=%{public}p (cnt=%{public}lu) sessions=%{public}p (cnt=%{public}lu)",
        keyWindow, connectedScenes, sceneCount, openSessions, sessionCount);
    if ((!windows || callCount(windows, "count") == 0) && connectedScenes && sceneCount > 0) {
        void *firstScene = callObject(connectedScenes, "anyObject");
        if (firstScene) {
            uiSnapshot.uiScene = reinterpret_cast<uint64_t>(firstScene);
            windows = callObject(firstScene, "windows");
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Found scene from connectedScenes: %{public}p windows=%{public}p (count=%{public}lu)",
                firstScene, windows, windows ? callCount(windows, "count") : 0);
        }
    }
    uiSnapshot.stage = 6;
    uiSnapshot.windows = reinterpret_cast<uint64_t>(windows);
    uiSnapshot.windowCount = windows ? callCount(windows, "count") : 0;
    uiSnapshot.inspected = true;
    if (uiSnapshot.windowCount == 0) {
        // UIKit may initialize BackBoard HID while the scene configuration is
        // updated, before the original stage-20 scene factory. Establish the
        // local HID server first so that path does not hit the bootstrap assert.
        if (hm_guest_pac_is_stripped() && !CurrentSession().appleHidSetupFaulted && !uiSnapshot.appleHidServerActivated &&
                CurrentSession().appleHidManagerServer.load(std::memory_order_acquire) == 0) {
            sigjmp_buf earlyHidJump;
            auto *prevHidProbe = activeProbe;
            if (sigsetjmp(earlyHidJump, 1) == 0) {
                activeProbe = &earlyHidJump;
                uiSnapshot.appleHidServerAttempted = true;
                using Dlopen = void *(*)(const char *, int);
                auto guestDlopen = reinterpret_cast<Dlopen>(GuestObjcRuntimeSymbol("_dlopen"));
                const auto framework = "/System/Library/PrivateFrameworks/BackBoardHIDEventFoundation.framework/BackBoardHIDEventFoundation";
                void *path = callObjects(getClass("NSString"), "stringWithUTF8String:",
                    const_cast<char *>(framework));
                if (guestDlopen && path) guestDlopen(reinterpret_cast<const char *>(callObject(path, "UTF8String")), 2);
                void *manager = CreateAppleHidDeliveryManager(*this);
                using AllocateClass = void *(*)(void *, const char *, size_t);
                using RegisterClass = void (*)(void *);
                using AddMethod = bool (*)(void *, void *, void *, const char *);
                void *adapterClass = getClass("HarmoniosHIDLocalClientProvider");
                if (!adapterClass) {
                    adapterClass = reinterpret_cast<AllocateClass>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"))(
                        getClass("NSObject"), "HarmoniosHIDLocalClientProvider", 0);
                    const auto addMethod = reinterpret_cast<AddMethod>(GuestObjcRuntimeSymbol("_class_addMethod"));
                    if (adapterClass && addMethod(adapterClass, selector("deliveryManagerForAuditToken:"),
                            reinterpret_cast<void *>(AppleHidManagerForClient), "@24@0:8@16") &&
                        addMethod(adapterClass, selector("permittedRuleChangeMaskForAuditToken:"),
                            reinterpret_cast<void *>(AppleHidPermittedRules), "Q24@0:8@16")) {
                        reinterpret_cast<RegisterClass>(GuestObjcRuntimeSymbol("_objc_registerClassPair"))(adapterClass);
                    } else { adapterClass = nullptr; }
                }
                void *serverClass = getClass("BKHIDEventDeliveryManagerServer");
                if (serverClass && manager && adapterClass) {
                    CurrentSession().appleHidDeliveryManager.store(reinterpret_cast<uint64_t>(manager), std::memory_order_release);
                    void *adapter = callObject(callObject(adapterClass, "alloc"), "init");
                    void *server = callObjects(callObject(serverClass, "alloc"),
                        "initWithDeliveryManagerProvider:ruleChangeAuthority:", adapter, adapter);
                    uiSnapshot.appleHidServer = reinterpret_cast<uint64_t>(server);
                    CurrentSession().appleHidManagerServer.store(reinterpret_cast<uint64_t>(server), std::memory_order_release);
                    if (server && lookup(server, "activate")) {
                        callObject(server, "activate");
                        uiSnapshot.appleHidServerActivated = true;
                    }
                }
                activeProbe = prevHidProbe;
            } else {
                activeProbe = prevHidProbe;
                CurrentSession().appleHidSetupFaulted = true;
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                    "Early Apple HID setup trap tolerated; scene configuration continues");
            }
        }
        uiSnapshot.stage = 10;
        uiSnapshot.sceneRequested = true;
        void *session = nullptr;
        void *configuration = nullptr;
        if (openSessions && sessionCount > 0) {
            session = callObject(openSessions, "anyObject");
            if (session) {
                configuration = callObject(session, "configuration");
                void *existingScene = callObject(session, "scene");
                if (existingScene) uiSnapshot.uiScene = reinterpret_cast<uint64_t>(existingScene);
            }
        }
        void *sessionClass = getClass("UISceneSession");
        void *uuidClass = getClass("NSUUID");
        void *stringClass = getClass("NSString");
        void *uuidObject = uuidClass ? callObject(uuidClass, "UUID") : nullptr;
        void *uuid = uuidObject ? callObject(uuidObject, "UUIDString") : nullptr;
        const auto stringWithUTF8 = selector("stringWithUTF8String:");
        const auto stringImplementation = stringClass ? lookup(stringClass, "stringWithUTF8String:") : nullptr;
        using StringWithUTF8 = void *(*)(void *, void *, const char *);
        void *configurationName = nullptr;
        void *storyboardNameFromPlist = nullptr;
        void *mainNibNameFromPlist = nullptr;
        void *mainBundle = nullptr;
        if (stringImplementation) {
            auto makeNS = [&](const char *s) -> void * {
                return reinterpret_cast<StringWithUTF8>(stringImplementation)(stringClass, stringWithUTF8, s);
            };
            void *bundleCls = getClass("NSBundle");
            mainBundle = bundleCls ? callObject(bundleCls, "mainBundle") : nullptr;
            void *infoDict = mainBundle ? callObject(mainBundle, "infoDictionary") : nullptr;
            if (infoDict) {
                void *manifest = callObjects(infoDict, "objectForKey:", makeNS("UIApplicationSceneManifest"));
                if (manifest) {
                    void *configs = callObjects(manifest, "objectForKey:", makeNS("UISceneConfigurations"));
                    if (configs) {
                        void *appConfigs = callObjects(configs, "objectForKey:", makeNS("UIWindowSceneSessionRoleApplication"));
                        if (appConfigs && callCount(appConfigs, "count") > 0) {
                            void *firstCfg = callObject(appConfigs, "firstObject");
                            if (firstCfg) {
                                configurationName = callObjects(firstCfg, "objectForKey:", makeNS("UISceneConfigurationName"));
                                storyboardNameFromPlist = callObjects(firstCfg, "objectForKey:", makeNS("UISceneStoryboardFile"));
                            }
                        }
                    }
                }
                if (!storyboardNameFromPlist) {
                    storyboardNameFromPlist = callObjects(infoDict, "objectForKey:", makeNS("UIMainStoryboardFile"));
                }
                if (!storyboardNameFromPlist) {
                    mainNibNameFromPlist = callObjects(infoDict, "objectForKey:", makeNS("NSMainNibFile"));
                    if (!mainNibNameFromPlist) {
                        mainNibNameFromPlist = callObjects(infoDict, "objectForKey:", makeNS("NSMainNibFile~iphone"));
                    }
                }
            }
            if (!configurationName) {
                configurationName = makeNS("Default Configuration");
            }
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "SceneSession prerequisites: sessionClass=%{public}p uuid=%{public}p configurationName=%{public}p storyboard=%{public}p mainNib=%{public}p",
            sessionClass, uuid, configurationName, storyboardNameFromPlist, mainNibNameFromPlist);

        if (!session && sessionClass && uuid && configurationName) {
            void *role = callObjects(stringClass, "stringWithUTF8String:",
                const_cast<char *>("UIWindowSceneSessionRoleApplication"));
            void *sessionAllocation = callObject(sessionClass, "alloc");
            const char *initSessionName = "_initWithPersistentIdentifier:sessionRole:configurationName:";
            const auto initSessionSelector = selector(initSessionName);
            const auto initSessionImplementation = sessionAllocation ?
                lookup(sessionAllocation, initSessionName) : nullptr;
            using InitSession = void *(*)(void *, void *, void *, void *, void *);
            session = (initSessionImplementation && uuid && role && configurationName) ?
                reinterpret_cast<InitSession>(initSessionImplementation)(
                    sessionAllocation, initSessionSelector, uuid,
                    role, configurationName) : nullptr;
            uiSnapshot.sceneSession = reinterpret_cast<uint64_t>(session);
            uiSnapshot.stage = 11;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "SceneSession: role=%{public}p session=%{public}p", role, session);
            if (session) {
                void *configurationClass = getClass("UISceneConfiguration");
                configuration = configurationClass ? callObjects(configurationClass,
                    "configurationWithName:sessionRole:", configurationName, role) : nullptr;
                uiSnapshot.sceneConfiguration = reinterpret_cast<uint64_t>(configuration);
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "SceneConfiguration: session=%{public}p configuration=%{public}p", session, configuration);
                if (configuration) {
                    const char *updateName = "_updateConfiguration:";
                    const auto updateSelector = selector(updateName);
                    const auto updateImplementation = lookup(session, updateName);
                    using UpdateConfiguration = void (*)(void *, void *, void *);
                    if (updateImplementation) {
                        reinterpret_cast<UpdateConfiguration>(updateImplementation)(
                            session, updateSelector, configuration);
                    }
                }
            }
        } else if (session) {
            uiSnapshot.sceneSession = reinterpret_cast<uint64_t>(session);
            uiSnapshot.sceneConfiguration = reinterpret_cast<uint64_t>(configuration);
        }

        delegate = callObject(application, "delegate");
        if (delegate && session && uiSnapshot.sceneConfiguration) {
            if (respondsToSelector(getObjectClass(delegate), selector("application:configurationForConnectingSceneSession:options:"))) {
                void *delegateConfig = callObjects(delegate,
                    "application:configurationForConnectingSceneSession:options:",
                    application, session, reinterpret_cast<void *>(uiSnapshot.connectionOptions));
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "AppDelegate configurationForConnecting returned: %{public}p", delegateConfig);
                if (delegateConfig) {
                    // UIKit's factory reads session.configuration. Keep the
                    // session in sync with the App delegate's chosen SwiftUI
                    // configuration before creating or connecting its scene.
                    configuration = delegateConfig;
                    uiSnapshot.sceneConfiguration = reinterpret_cast<uint64_t>(delegateConfig);
                    const auto updateSelector = selector("_updateConfiguration:");
                    const auto updateImplementation = lookup(session, "_updateConfiguration:");
                    if (updateImplementation) {
                        using UpdateConfiguration = void (*)(void *, void *, void *);
                        reinterpret_cast<UpdateConfiguration>(updateImplementation)(session, updateSelector, delegateConfig);
                    }
                    void *delClass = callObject(delegateConfig, "delegateClass");
                    void *scClass = callObject(delegateConfig, "sceneClass");
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "  delegateConfig sceneClass=%{public}p delegateClass=%{public}p", scClass, delClass);
                }
            }
        }
        uiSnapshot.stage = 12;
        uiSnapshot.sceneContextRequired = true;
        if (session && uiSnapshot.sceneConfiguration) {
            uiSnapshot.stage = 20;
            sigjmp_buf fbsJump;
            auto *prevProbe = activeProbe;
            if (sigsetjmp(fbsJump, 1) == 0) {
                activeProbe = &fbsJump;
                if (hm_guest_pac_is_stripped()) {
                    uiSnapshot.stage = 25;
                    uiSnapshot.appleHidServerAttempted = true;
                    // BackBoard HID bootstrap can assert off the main queue
                    // (BRK #0). Guard it independently of scene creation and
                    // stop retrying once an attempt has faulted.
                    auto &appleHidSetupFaulted = CurrentSession().appleHidSetupFaulted;
                    if (!appleHidSetupFaulted && !uiSnapshot.appleHidServerActivated &&
                            CurrentSession().appleHidManagerServer.load(std::memory_order_acquire) == 0) {
                        sigjmp_buf hidSetupJump;
                        auto *prevHidProbe = activeProbe;
                        if (sigsetjmp(hidSetupJump, 1) == 0) {
                            activeProbe = &hidSetupJump;
                            using Dlopen = void *(*)(const char *, int);
                            auto guestDlopen = reinterpret_cast<Dlopen>(GuestObjcRuntimeSymbol("_dlopen"));
                            const auto framework = "/System/Library/PrivateFrameworks/BackBoardHIDEventFoundation.framework/BackBoardHIDEventFoundation";
                            void *path = callObjects(getClass("NSString"), "stringWithUTF8String:",
                                const_cast<char *>(framework));
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Apple HID: dlopen framework");
                            if (guestDlopen && path) guestDlopen(reinterpret_cast<const char *>(callObject(path, "UTF8String")), 2);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Apple HID: framework dlopen returned");
                            void *serverClass = getClass("BKHIDEventDeliveryManagerServer");
                            void *manager = CreateAppleHidDeliveryManager(*this);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Apple HID: manager=%{public}p serverClass=%{public}p", manager, serverClass);
                            using AllocateClass = void *(*)(void *, const char *, size_t);
                            using RegisterClass = void (*)(void *);
                            using AddMethod = bool (*)(void *, void *, void *, const char *);
                            void *adapterClass = getClass("HarmoniosHIDLocalClientProvider");
                            if (!adapterClass) {
                                adapterClass = reinterpret_cast<AllocateClass>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"))(
                                    getClass("NSObject"), "HarmoniosHIDLocalClientProvider", 0);
                                const auto addMethod = reinterpret_cast<AddMethod>(GuestObjcRuntimeSymbol("_class_addMethod"));
                                if (adapterClass && addMethod(adapterClass, selector("deliveryManagerForAuditToken:"),
                                        reinterpret_cast<void *>(AppleHidManagerForClient), "@24@0:8@16") &&
                                    addMethod(adapterClass, selector("permittedRuleChangeMaskForAuditToken:"),
                                        reinterpret_cast<void *>(AppleHidPermittedRules), "Q24@0:8@16")) {
                                    reinterpret_cast<RegisterClass>(GuestObjcRuntimeSymbol("_objc_registerClassPair"))(adapterClass);
                                } else { adapterClass = nullptr; }
                            }
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Apple HID: adapter class=%{public}p", adapterClass);
                            if (serverClass && manager && adapterClass) {
                                CurrentSession().appleHidDeliveryManager.store(reinterpret_cast<uint64_t>(manager), std::memory_order_release);
                                void *adapter = callObject(callObject(adapterClass, "alloc"), "init");
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Apple HID: server init");
                                void *server = callObjects(callObject(serverClass, "alloc"),
                                    "initWithDeliveryManagerProvider:ruleChangeAuthority:", adapter, adapter);
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "Apple HID: server=%{public}p, activating", server);
                                uiSnapshot.appleHidServer = reinterpret_cast<uint64_t>(server);
                    CurrentSession().appleHidManagerServer.store(reinterpret_cast<uint64_t>(server), std::memory_order_release);
                                if (server && lookup(server, "activate")) {
                                    callObject(server, "activate");
                                    uiSnapshot.appleHidServerActivated = true;
                                }
                            }
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Apple HID server=%{public}p activateReturned=%{public}d", reinterpret_cast<void *>(uiSnapshot.appleHidServer), uiSnapshot.appleHidServerActivated);
                            activeProbe = prevHidProbe;
                        } else {
                            activeProbe = prevHidProbe;
                            appleHidSetupFaulted = true;
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                "Apple HID setup trap tolerated; scene creation continues (server=%{public}p)",
                                reinterpret_cast<void *>(uiSnapshot.appleHidServer));
                        }
                    }
                }
                uiSnapshot.stage = 20;
                void *specification = callObject(getClass("UIApplicationSceneSpecification"), "specification");
                uiSnapshot.sceneSpecification = reinterpret_cast<uint64_t>(specification);
                uiSnapshot.stage = 21;
                void *fbsClass = getClass("FBSScene");
                void *fbsScene = nullptr;
                auto isWorkspaceScene = [&](void *object) {
                    return fbsClass && object && callObjects(object, "isKindOfClass:", fbsClass) != nullptr;
                };
                auto logWorkspaceType = [&](const char *name, void *object) {
                    const char *type = object ? getClassName(getObjectClass(object)) : nullptr;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "Workspace %{public}s=%{public}p type=%{public}s", name, object, type ? type : "null");
                };
                const bool previousFaulted = uiSnapshot.faulted;
                const int previousSignal = uiSnapshot.signal;
                const auto previousFaultPc = uiSnapshot.faultPc;
                const auto previousFaultAddress = uiSnapshot.faultAddress;
                const auto previousFaultLr = uiSnapshot.faultLr;
                sigjmp_buf workspaceJump;
                auto *previousWorkspaceProbe = activeProbe;
                if (sigsetjmp(workspaceJump, 1) == 0) {
                    activeProbe = &workspaceJump;
                    StartSamplerWatchdog();
                    gSamplerTid.store(static_cast<pid_t>(syscall(SYS_gettid)), std::memory_order_release);
                    MarkSamplerProgress();
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Workspace createScene begin");
                    using Dlsym = void *(*)(void *, const char *);
                    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
                    void *service = callObject(getClass("FBSWorkspaceService"), "localService");
                    void *identityClass = getClass("FBSSceneIdentity");
                    void *stackBlockIsa = dlsym ? dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)),
                        "_NSConcreteStackBlock") : nullptr;
                    logWorkspaceType("service", service);
                    if (service && identityClass && stackBlockIsa && specification && uuid) {
                        WorkspaceBlockDescriptor descriptor {0, sizeof(WorkspaceDefinitionBlock)};
                        WorkspaceDefinitionBlock block {};
                        block.isa = stackBlockIsa;
                        block.flags = 0;
                        block.reserved = 0;
                        block.invoke = WorkspaceDefinitionInvoke;
                        block.descriptor = &descriptor;
                        block.identityClass = identityClass;
                        block.uuid = uuid;
                        block.specification = specification;
                        void *future = callObjects(service, "createScene:", &block);
                        uiSnapshot.workspaceFuture = reinterpret_cast<uint64_t>(future);
                        logWorkspaceType("future", future);
                        void *candidate = future;
                        const char *const resultSelectors[] = {"result", "value", "object", "scene"};
                        for (size_t depth = 0; candidate && depth < 3 && !fbsScene; ++depth) {
                            if (isWorkspaceScene(candidate)) {
                                fbsScene = candidate;
                                break;
                            }
                            const char *selected = nullptr;
                            for (const char *name : resultSelectors) {
                                if (lookup(candidate, name)) { selected = name; break; }
                            }
                            if (!selected) {
                                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                    "Workspace result has no supported result/value/object/scene path");
                                break;
                            }
                            candidate = callObject(candidate, selected);
                            uiSnapshot.workspaceResult = reinterpret_cast<uint64_t>(candidate);
                            logWorkspaceType(selected, candidate);
                        }
                        if (!fbsScene && isWorkspaceScene(candidate)) fbsScene = candidate;
                        uiSnapshot.sceneFromWorkspace = fbsScene != nullptr;
                    } else {
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "Workspace prerequisites unavailable: service=%{public}p identityClass=%{public}p stackBlock=%{public}p spec=%{public}p uuid=%{public}p",
                            service, identityClass, stackBlockIsa, specification, uuid);
                    }
                    activeProbe = previousWorkspaceProbe;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "Workspace createScene after: future=0x%{public}llx result=0x%{public}llx scene=%{public}p",
                        (unsigned long long)uiSnapshot.workspaceFuture,
                        (unsigned long long)uiSnapshot.workspaceResult, fbsScene);
                } else {
                    activeProbe = previousWorkspaceProbe;
                    if (!uiSnapshot.workspaceFaultPc) uiSnapshot.workspaceFaultPc = uiSnapshot.faultPc;
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                        "Workspace createScene fault pc=0x%{public}llx sig=%{public}d addr=0x%{public}llx lr=0x%{public}llx; entering pseudo fallback",
                        (unsigned long long)uiSnapshot.workspaceFaultPc, uiSnapshot.signal,
                        (unsigned long long)uiSnapshot.faultAddress, (unsigned long long)uiSnapshot.faultLr);
                    fbsScene = nullptr;
                    uiSnapshot.sceneFromWorkspace = false;
                    uiSnapshot.faulted = previousFaulted;
                    uiSnapshot.signal = previousSignal;
                    uiSnapshot.faultPc = previousFaultPc;
                    uiSnapshot.faultAddress = previousFaultAddress;
                    uiSnapshot.faultLr = previousFaultLr;
                    if (cancelledByScheduler) siglongjmp(*previousWorkspaceProbe, 1);
                }
                if (!fbsScene) {
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Workspace falling back to pseudoScene");
                    // One-shot: dump the class-side method surface so a missing or
                    // renamed pseudoScene factory shows up in the device log.
                    auto &fbsMethodsDumped = CurrentSession().fbsMethodsDumped;
                    if (fbsClass && !fbsMethodsDumped) {
                        fbsMethodsDumped = true;
                        using CopyMethods = void **(*)(void *, uint32_t *);
                        using MethodSel = void *(*)(void *);
                        using SelName = const char *(*)(void *);
                        auto copyMethods = reinterpret_cast<CopyMethods>(GuestObjcRuntimeSymbol("_class_copyMethodList"));
                        auto methodSel = reinterpret_cast<MethodSel>(GuestObjcRuntimeSymbol("_method_getName"));
                        auto selName = reinterpret_cast<SelName>(GuestObjcRuntimeSymbol("_sel_getName"));
                        void *metaClass = getObjectClass(fbsClass);
                        if (copyMethods && methodSel && selName && metaClass) {
                            uint32_t count = 0;
                            void **methods = copyMethods(metaClass, &count);
                            std::string list;
                            for (uint32_t i = 0; i < count && i < 640 && list.size() < 3000; ++i) {
                                const char *name = selName(methodSel(methods[i]));
                                if (!name) continue;
                                if (std::strstr(name, "cene") || std::strstr(name, "seudo") || std::strstr(name, "eudo")) {
                                    list += name; list += ',';
                                }
                            }
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "FBSScene metaclass=%{public}p methods=%{public}u sceneSelectors: %{public}s",
                                metaClass, count, list.c_str());
                        }
                    }
                    const bool respondsPseudo = fbsClass && lookup(fbsClass, "pseudoSceneWithIdentifier:specification:") != nullptr;
                    fbsScene = (specification && uuid) ? callObjects(fbsClass,
                        "pseudoSceneWithIdentifier:specification:", uuid, specification) : nullptr;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "FBSScene class=%{public}p respondsPseudo=%{public}d pseudoResult=%{public}p spec=%{public}p uuid=%{public}p",
                        fbsClass, respondsPseudo ? 1 : 0, fbsScene, specification, uuid);
                }
                auto &sceneConnectionMethodsDumped = CurrentSession().sceneConnectionMethodsDumped;
                if (!sceneConnectionMethodsDumped) {
                    sceneConnectionMethodsDumped = true;
                    DumpGuestConnectionClass("FBSScene");
                    DumpGuestConnectionClass("UIWindowScene");
                }
                // Record the scene before any diagnostic-only probing below: a
                // fault in the BackBoard introspection must not mask an FBSScene
                // that was created successfully.
                uiSnapshot.fbsScene = reinterpret_cast<uint64_t>(fbsScene);
                void *bksDeliveryClass = getClass("BKSHIDEventDeliveryManager");
                void *bkhServerClass = getClass("BKHIDEventDeliveryManagerServer");
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "Classes: BKSHIDEventDeliveryManager=%{public}p BKHIDEventDeliveryManagerServer=%{public}p",
                    bksDeliveryClass, bkhServerClass);
                // +[BKSHIDEventDeliveryManager sharedInstance] asserts (BRK #0)
                // off the main queue on iOS 27. Probe it exactly once under its
                // own signal guard, then leave scene creation undisturbed.
                auto &bksDeliveryProbeFaulted = CurrentSession().bksDeliveryProbeFaulted;
                void *bksDelivery = nullptr;
                if (bksDeliveryClass && !bksDeliveryProbeFaulted) {
                    sigjmp_buf hidJump;
                    auto *prevHidProbe = activeProbe;
                    if (sigsetjmp(hidJump, 1) == 0) {
                        activeProbe = &hidJump;
                        bksDelivery = callObject(bksDeliveryClass, "sharedInstance");
                        activeProbe = prevHidProbe;
                    } else {
                        activeProbe = prevHidProbe;
                        bksDeliveryProbeFaulted = true;
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "BKSHIDEventDeliveryManager sharedInstance trap tolerated; scene creation continues");
                    }
                }
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "BKSHIDEventDeliveryManager sharedInstance=%{public}p", bksDelivery);
                if (fbsScene) {
                    const bool rendersLocally = InstallGuestLocalRendering(*this);
                    InstallGuestByteCountFormatterFallback(*this);
                    InstallGuestDateFormatterFallback(*this);
                    InstallGuestBackgroundSessionFallback(*this);
                    InstallGuestAppGroupContainerFallback(*this);
                    CacheGuestStubSelectors(*this);
                    void *checkSettings = callObject(fbsScene, "settings");
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "fbsScene settings check: %{public}p", checkSettings);
                    // The pseudo scene starts without any display configuration, so
                    // UIKit refuses to attach a window scene. Populate the real host
                    // panel geometry, scale and refresh rate on the scene settings.
                    const bool isStandaloneScene =
                        !CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire);
                    auto readRealSettingsDisplay = [&](void *settingsObj) -> void * {
                        if (!settingsObj) return nullptr;
                        if (isStandaloneScene) {
                            const uint64_t origDispImp =
                                CurrentSession().origFbsSettingsDisplayConfig.load(std::memory_order_acquire);
                            if (origDispImp) {
                                using OrigDispFn = void *(*)(void *, void *);
                                SyncCurrentGuestX18();
                                return reinterpret_cast<OrigDispFn>(hm_pac_sign_pointer(origDispImp, 0, 0))(
                                    settingsObj, selector("displayConfiguration"));
                            }
                        }
                        return callObject(settingsObj, "displayConfiguration");
                    };
                    void *sceneDisplay = readRealSettingsDisplay(checkSettings);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "fbsScene displayConfiguration=%{public}p (standalone=%{public}d)",
                        sceneDisplay, isStandaloneScene ? 1 : 0);
                    if (!sceneDisplay && checkSettings) {
                        bool hostDisplayValid = false;
                        void *hostDisplay = CreateGuestDisplayConfiguration(*this, &hostDisplayValid);
                        const bool setter = lookup(checkSettings, "setDisplayConfiguration:") != nullptr;
                        const char *settingsType = getClassName(getObjectClass(checkSettings));
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Host scene display=%{public}p valid=%{public}d setter=%{public}d class=%{public}s",
                            hostDisplay, hostDisplayValid ? 1 : 0, setter ? 1 : 0,
                            settingsType ? settingsType : "null");
                        if (hostDisplay) {
                            if (isStandaloneScene) {
                                UpdateStandaloneInitContextDisplay(*this, hostDisplay);
                            }
                            // The live settings object is an immutable snapshot, so
                            // edit a mutable copy and hand it back through the scene
                            // host update path instead of mutating it in place.
                            // Each step is isolated so a fault names its own stage
                            // instead of hiding the next call.
                            void *mutableSettings = nullptr;
                            {
                                sigjmp_buf stepJump;
                                auto *previousStepProbe = activeProbe;
                                if (sigsetjmp(stepJump, 1) == 0) {
                                    activeProbe = &stepJump;
                                    mutableSettings = lookup(checkSettings, "mutableCopy") ?
                                        callObject(checkSettings, "mutableCopy") : nullptr;
                                    activeProbe = previousStepProbe;
                                } else {
                                    activeProbe = previousStepProbe;
                                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                        "Scene settings mutableCopy faulted pc=0x%{public}llx",
                                        (unsigned long long)uiSnapshot.faultPc);
                                }
                            }
                            if (mutableSettings) {
                                const char *mutableType = getClassName(getObjectClass(mutableSettings));
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "Scene mutable settings=%{public}p class=%{public}s",
                                    mutableSettings, mutableType ? mutableType : "null");
                                sigjmp_buf stepJump;
                                auto *previousStepProbe = activeProbe;
                                if (sigsetjmp(stepJump, 1) == 0) {
                                    activeProbe = &stepJump;
                                    callObjects(mutableSettings, "setDisplayConfiguration:", hostDisplay);
                                    activeProbe = previousStepProbe;
                                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                        "Scene mutable display set");
                                } else {
                                    activeProbe = previousStepProbe;
                                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                        "Scene mutable display set faulted pc=0x%{public}llx",
                                        (unsigned long long)uiSnapshot.faultPc);
                                }
                                // A pseudo scene has no host connection, so update
                                // APIs fault. The live settings snapshot still owns
                                // its keyed store; flip its immutability bit and let
                                // the normal setter record the host display, then
                                // read the value back through the public getter.
                                {
                                    using CopyIvars = void **(*)(void *, unsigned int *);
                                    using IvarName = const char *(*)(void *);
                                    using IvarGetOffset = long (*)(void *);
                                    using GetSuperclass = void *(*)(void *);
                                    auto copyIvars = reinterpret_cast<CopyIvars>(
                                        GuestObjcRuntimeSymbol("_class_copyIvarList"));
                                    auto ivarName = reinterpret_cast<IvarName>(
                                        GuestObjcRuntimeSymbol("_ivar_getName"));
                                    auto ivarGetOffset = reinterpret_cast<IvarGetOffset>(
                                        GuestObjcRuntimeSymbol("_ivar_getOffset"));
                                    auto getSuperclass = reinterpret_cast<GetSuperclass>(
                                        GuestObjcRuntimeSymbol("_class_getSuperclass"));
                                    void *mutableIvar = nullptr;
                                    void *searchClass = getObjectClass(checkSettings);
                                    for (int depth = 0; copyIvars && ivarName && !mutableIvar &&
                                            searchClass && depth < 6; ++depth) {
                                        unsigned int count = 0;
                                        void **ivars = copyIvars(searchClass, &count);
                                        for (unsigned int i = 0; ivars && i < count; ++i) {
                                            const char *name = ivarName(ivars[i]);
                                            if (name && std::strcmp(name, "_mutable") == 0) {
                                                mutableIvar = ivars[i];
                                                break;
                                            }
                                        }
                                        searchClass = getSuperclass ? getSuperclass(searchClass) : nullptr;
                                    }
                                    if (!ivarGetOffset) mutableIvar = nullptr;
                                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                        "Scene settings mutable ivar=%{public}p", mutableIvar);
                                    if (mutableIvar && lookup(checkSettings, "setDisplayConfiguration:")) {
                                        auto *flag = reinterpret_cast<unsigned char *>(
                                            reinterpret_cast<uintptr_t>(checkSettings) + ivarGetOffset(mutableIvar));
                                        const unsigned char previous = *flag;
                                        *flag = 1;
                                        sigjmp_buf mutableJump;
                                        auto *previousMutableProbe = activeProbe;
                                        if (sigsetjmp(mutableJump, 1) == 0) {
                                            activeProbe = &mutableJump;
                                            callObjects(checkSettings, "setDisplayConfiguration:", hostDisplay);
                                            using SetBool = void (*)(void *, void *, bool);
                                            if (auto fgImp = lookup(checkSettings, "setForeground:")) {
                                                reinterpret_cast<SetBool>(fgImp)(checkSettings, selector("setForeground:"), true);
                                            }
                                            if (auto occImp = lookup(checkSettings, "setOccluded:")) {
                                                reinterpret_cast<SetBool>(occImp)(checkSettings, selector("setOccluded:"), false);
                                            }
                                            if (isStandaloneScene) {
                                                using SetInt = void (*)(void *, void *, int64_t);
                                                using SetUInt = void (*)(void *, void *, uint64_t);
                                                const int32_t rawStyle = CurrentSession().interfaceStyle.load(std::memory_order_acquire);
                                                const int64_t effStyle = rawStyle > 0 ? static_cast<int64_t>(rawStyle) : 1;
                                                if (auto styleImp = lookup(checkSettings, "setUserInterfaceStyle:")) {
                                                    reinterpret_cast<SetInt>(styleImp)(
                                                        checkSettings, selector("setUserInterfaceStyle:"), effStyle);
                                                }
                                                if (auto ioImp = lookup(checkSettings, "setInterfaceOrientation:")) {
                                                    reinterpret_cast<SetInt>(ioImp)(
                                                        checkSettings, selector("setInterfaceOrientation:"), 1);
                                                }
                                                if (auto doImp = lookup(checkSettings, "setDeviceOrientation:")) {
                                                    reinterpret_cast<SetInt>(doImp)(
                                                        checkSettings, selector("setDeviceOrientation:"), 1);
                                                }
                                                if (auto artImp = lookup(checkSettings, "setArtworkSubtype:")) {
                                                    reinterpret_cast<SetUInt>(artImp)(
                                                        checkSettings, selector("setArtworkSubtype:"), 2622ULL);
                                                }
                                                if (lookup(checkSettings, "setCornerRadiusConfiguration:")) {
                                                    if (void *crCls = getClass("BSCornerRadiusConfiguration")) {
                                                        if (void *crAlloc = callObject(crCls, "alloc")) {
                                                            if (void *crInit = lookup(crAlloc, "initWithTopLeft:bottomLeft:bottomRight:topRight:")) {
                                                                using InitCrFn = void *(*)(void *, void *, double, double, double, double);
                                                                SyncCurrentGuestX18();
                                                                if (void *cr = reinterpret_cast<InitCrFn>(crInit)(
                                                                        crAlloc, selector("initWithTopLeft:bottomLeft:bottomRight:topRight:"),
                                                                        55.0, 55.0, 55.0, 55.0)) {
                                                                    callObjects(checkSettings, "setCornerRadiusConfiguration:", cr);
                                                                    callObject(cr, "release");
                                                                }
                                                            } else {
                                                                callObject(crAlloc, "release");
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            *flag = previous;
                                            activeProbe = previousMutableProbe;
                                            void *applied = readRealSettingsDisplay(checkSettings);
                                            OH_LOG_Print(LOG_APP, applied ? LOG_INFO : LOG_WARN, 0x484d,
                                                "HarmoniosScene",
                                                "Scene settings display applied=%{public}p previousMutable=%{public}u",
                                                applied, (unsigned)previous);
                                        } else {
                                            activeProbe = previousMutableProbe;
                                            *flag = previous;
                                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                                "Scene settings display set faulted pc=0x%{public}llx",
                                                (unsigned long long)uiSnapshot.faultPc);
                                        }
                                    }
                                }
                                // FBSMutableSceneParameters carries the display field
                                // that the scene host normally applies before the
                                // client scene is created.
                                void *parameters = lookup(getClass("FBSSceneParameters"),
                                    "parametersForSpecification:") ?
                                    callObjects(getClass("FBSSceneParameters"),
                                        "parametersForSpecification:", specification) : nullptr;
                                void *mutableParameters = parameters && lookup(parameters, "mutableCopy") ?
                                    callObject(parameters, "mutableCopy") : nullptr;
                                const bool parameterSetter = mutableParameters &&
                                    lookup(mutableParameters, "setDisplay:") != nullptr;
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "Scene parameters=%{public}p mutable=%{public}p setter=%{public}d",
                                    parameters, mutableParameters, parameterSetter ? 1 : 0);
                                if (parameterSetter) {
                                    sigjmp_buf parameterJump;
                                    auto *previousParameterProbe = activeProbe;
                                    if (sigsetjmp(parameterJump, 1) == 0) {
                                        activeProbe = &parameterJump;
                                        callObjects(mutableParameters, "setDisplay:", hostDisplay);
                                        if (lookup(fbsScene, "configureParameters:")) {
                                            callObjects(fbsScene, "configureParameters:", mutableParameters);
                                        }
                                        activeProbe = previousParameterProbe;
                                        void *applied = readRealSettingsDisplay(callObject(fbsScene, "settings"));
                                        OH_LOG_Print(LOG_APP, applied ? LOG_INFO : LOG_WARN, 0x484d,
                                            "HarmoniosScene",
                                            "Scene display configuration applied=%{public}p", applied);
                                    } else {
                                        activeProbe = previousParameterProbe;
                                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                            "Scene configureParameters faulted pc=0x%{public}llx",
                                            (unsigned long long)uiSnapshot.faultPc);
                                    }
                                }
                                if (mutableParameters) callObject(mutableParameters, "release");
                                // The screen feeds UIWindowScene its trait collection.
                                // Populate it with the same host panel before the
                                // scene is constructed.
                                void *uiScreenClass = getClass("UIScreen");
                                void *mainScreen = uiScreenClass ?
                                    callObject(uiScreenClass, "mainScreen") : nullptr;
                                if (mainScreen) {
                                    // Reuse the exact configuration object the scene
                                    // settings hold: the screen registry matches
                                    // displays by identity, not by value.
                                    void *applied = callObject(checkSettings, "displayConfiguration");
                                    if (applied && lookup(mainScreen, "setDisplayConfiguration:")) {
                                        callObjects(mainScreen, "setDisplayConfiguration:", applied);
                                    } else {
                                        EnsureGuestDisplayConfiguration(*this, mainScreen);
                                    }
                                    void *screenConfiguration =
                                        callObject(mainScreen, "displayConfiguration");
                                    if (isStandaloneScene && screenConfiguration) {
                                        UpdateStandaloneInitContextDisplay(*this, screenConfiguration);
                                    }
                                    void *screenTraits = lookup(mainScreen, "traitCollection") ?
                                        callObject(mainScreen, "traitCollection") : nullptr;
                                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                        "Screen display=%{public}p traits=%{public}p same=%{public}d",
                                        screenConfiguration, screenTraits,
                                        screenConfiguration == applied ? 1 : 0);
                                }
                                callObject(mutableSettings, "release");
                            } else if (setter) {
                                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                    "No mutable scene settings; keeping nil displayConfiguration");
                            }
                            callObject(hostDisplay, "release");
                        }
                    }
                    if (isStandaloneScene && checkSettings) {
                        void *uiScreenClass = getClass("UIScreen");
                        void *mainScreen = uiScreenClass ? callObject(uiScreenClass, "mainScreen") : nullptr;
                        if (mainScreen) {
                            void *screenConfig = callObject(mainScreen, "displayConfiguration");
                            void *screenTraits = lookup(mainScreen, "traitCollection") ?
                                callObject(mainScreen, "traitCollection") : nullptr;
                            if (!screenConfig || !screenTraits) {
                                void *applied = callObject(checkSettings, "displayConfiguration");
                                if (applied && lookup(mainScreen, "setDisplayConfiguration:")) {
                                    callObjects(mainScreen, "setDisplayConfiguration:", applied);
                                } else {
                                    EnsureGuestDisplayConfiguration(*this, mainScreen);
                                }
                                screenConfig = callObject(mainScreen, "displayConfiguration");
                                screenTraits = lookup(mainScreen, "traitCollection") ?
                                    callObject(mainScreen, "traitCollection") : nullptr;
                            }
                            if (screenConfig) {
                                UpdateStandaloneInitContextDisplay(*this, screenConfig);
                            }
                            int64_t idiom = -1, tStyle = 0;
                            double tScale = 0.0;
                            if (screenTraits) {
                                if (auto imp = lookup(screenTraits, "userInterfaceIdiom")) {
                                    SyncCurrentGuestX18();
                                    idiom = reinterpret_cast<int64_t (*)(void *, void *)>(imp)(
                                        screenTraits, selector("userInterfaceIdiom"));
                                }
                                if (auto imp = lookup(screenTraits, "userInterfaceStyle")) {
                                    SyncCurrentGuestX18();
                                    tStyle = reinterpret_cast<int64_t (*)(void *, void *)>(imp)(
                                        screenTraits, selector("userInterfaceStyle"));
                                }
                                if (auto imp = lookup(screenTraits, "displayScale")) {
                                    SyncCurrentGuestX18();
                                    tScale = reinterpret_cast<double (*)(void *, void *)>(imp)(
                                        screenTraits, selector("displayScale"));
                                }
                            }
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "[TUNE] Ensure mainScreen display=%{public}p traits=%{public}p idiom=%{public}lld style=%{public}lld scale=%{public}.2f",
                                screenConfig, screenTraits, (long long)idiom, (long long)tStyle, tScale);
                        }
                    }
                    // FrontBoard accepts the system appearance before the scene
                    // connects. Republishing it on a connected synthetic scene
                    // can reenter FrontBoard's settings coalescing.
                    const int32_t rawStyle = CurrentSession().interfaceStyle.load(std::memory_order_acquire);
                    const int32_t effectiveStyle = (isStandaloneScene && rawStyle <= 0) ? 1 : rawStyle;
                    if (effectiveStyle != 0) PublishGuestInterfaceStyle(*this, fbsScene, effectiveStyle);
                    {
                        auto &sess = CurrentSession();
                        const double safeTop = sess.g_safeTop.load(std::memory_order_acquire);
                        const double safeLeft = sess.g_safeLeft.load(std::memory_order_acquire);
                        const double safeBottom = sess.g_safeBottom.load(std::memory_order_acquire);
                        const double safeRight = sess.g_safeRight.load(std::memory_order_acquire);
                        uint32_t pw = 0, ph = 0;
                        double logicalW = 0, logicalH = 0;
                        if (hm_harmony_surface_get_geometry(&pw, &ph) && pw && ph) {
                            const double effScale = ResolveGuestDisplayScale(
                                activeProcess ? activeProcess : sess.g_activeProcess, pw, 3.0);
                            logicalW = double(pw) / effScale;
                            logicalH = double(ph) / effScale;
                        }
                        if (safeTop > 0 || safeBottom > 0 || safeLeft > 0 || safeRight > 0 || (logicalW > 0 && logicalH > 0)) {
                            PublishGuestSafeArea(*this, fbsScene, safeTop, safeLeft, safeBottom, safeRight, logicalW, logicalH);
                        }
                    }
                    void *transitionClass = callObject(specification, "transitionContextClass");
                    void *transition = transitionClass ? callObject(transitionClass, "new") : nullptr;
                    void *actions = callObject(getClass("NSSet"), "set");
                    void *uiSceneClass = getClass("UIScene");
                    uiSnapshot.stage = 23;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "ConnectionContext begin: specification=%{public}p transition=%{public}p actions=%{public}p session=%{public}p",
                        specification, transition, actions, session);
                    void *context = callObjects(uiSceneClass,
                        "_connectionOptionsForScene:withSpecification:transitionContext:actions:sceneSession:",
                        fbsScene, specification, transition, actions, session);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "ConnectionContext returned: %{public}p", context);
                    uiSnapshot.connectionContext = reinterpret_cast<uint64_t>(context);
                    void *optionsAllocation = context ? callObject(getClass("UISceneConnectionOptions"), "alloc") : nullptr;
                    const char *initName = nullptr;
                    void *initImplementation = nullptr;
                    if (optionsAllocation) {
                        const char *candidates[] = {
                            "initWithContext:scene:specification:",
                            "_initWithContext:scene:specification:",
                            "initWithContext:fbsScene:specification:",
                            "_initWithContext:fbsScene:specification:",
                        };
                        for (const char *candidate : candidates) {
                            if ((initImplementation = lookup(optionsAllocation, candidate))) {
                                initName = candidate;
                                break;
                            }
                        }
                    }
                    void *options = (optionsAllocation && initName) ? callObjects(optionsAllocation,
                        initName, context, fbsScene, specification) : nullptr;
                    if (!options && optionsAllocation) {
                        options = callObject(optionsAllocation, "init");
                        if (options) {
                            void *sceneKey = callObjects(getClass("NSString"), "stringWithUTF8String:",
                                const_cast<char *>("fbsScene"));
                            void *specificationKey = callObjects(getClass("NSString"), "stringWithUTF8String:",
                                const_cast<char *>("specification"));
                            callObjects(options, "setValue:forKey:", fbsScene, sceneKey);
                            callObjects(options, "setValue:forKey:", specification, specificationKey);
                            const char *optionKeys[] = {"definitionPayloadStorage", "connectionValues", "launchOptionsDictionary"};
                            for (const char *key : optionKeys) {
                                void *keyString = callObjects(getClass("NSString"), "stringWithUTF8String:", const_cast<char *>(key));
                                void *value = callObjects(context, "valueForKey:", keyString);
                                if (value) callObjects(options, "setValue:forKey:", value, keyString);
                            }
                        }
                    }
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "ConnectionOptions: context=%{public}p init=%{public}s options=%{public}p",
                        context, initName ? initName : "unresolved", options);
                    uiSnapshot.connectionOptions = reinterpret_cast<uint64_t>(options);
                    // Register our Vulkan-backed MTLDevice before scene/storyboard creation
                    // unless the app strongly links OpenGLES and only weakly/never links
                    // Metal (legacy dual-backend games whose optional Metal path ships
                    // pre-Metal-2.0 LLVM bitcode v1 shaders unsupported by metal2vulkan).
                    bool skipEarlyMetalForLegacyGles = false;
                    {
                        using DlsymFn = void *(*)(void *, const char *);
                        using ImgCountFn = uint32_t (*)();
                        using ImgHdrFn = const void *(*)(uint32_t);
                        using ImgNameFn = const char *(*)(uint32_t);
                        if (const auto dlsymFn = reinterpret_cast<DlsymFn>(GuestObjcRuntimeSymbol("_dlsym"))) {
                            void *const rtldDefault = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
                            const auto imgCountFn = reinterpret_cast<ImgCountFn>(
                                hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_dyld_image_count"))));
                            const auto imgHdrFn = reinterpret_cast<ImgHdrFn>(
                                hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_dyld_get_image_header"))));
                            const auto imgNameFn = reinterpret_cast<ImgNameFn>(
                                hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dlsymFn(rtldDefault, "_dyld_get_image_name"))));
                            if (imgCountFn && imgHdrFn && imgNameFn) {
                                bool strongMetal = false;
                                bool strongOpenGLES = false;
                                const uint32_t imgCount = imgCountFn();
                                for (uint32_t i = 0; i < imgCount; ++i) {
                                    const char *name = imgNameFn(i);
                                    if (!name || std::strstr(name, ".app/") == nullptr) continue;
                                    const auto *hdr = static_cast<const uint32_t *>(imgHdrFn(i));
                                    if (!hdr || hdr[0] != 0xfeedfacfU /* MH_MAGIC_64 */) continue;
                                    const uint32_t ncmds = hdr[4];
                                    const uint32_t sizeofcmds = hdr[5];
                                    const auto *cmdBytes = reinterpret_cast<const uint8_t *>(hdr) + 32;
                                    uint32_t off = 0;
                                    for (uint32_t c = 0; c < ncmds && off + 8 <= sizeofcmds; ++c) {
                                        uint32_t cmd = 0, cmdsize = 0;
                                        std::memcpy(&cmd, cmdBytes + off, 4);
                                        std::memcpy(&cmdsize, cmdBytes + off + 4, 4);
                                        if (cmdsize < 8 || off + cmdsize > sizeofcmds) break;
                                        if (cmd == 0x0cU /* LC_LOAD_DYLIB */ && cmdsize >= 24) {
                                            uint32_t nameOff = 0;
                                            std::memcpy(&nameOff, cmdBytes + off + 8, 4);
                                            if (nameOff < cmdsize) {
                                                const char *dylib = reinterpret_cast<const char *>(cmdBytes + off + nameOff);
                                                if (std::strstr(dylib, "/Metal.framework/")) strongMetal = true;
                                                if (std::strstr(dylib, "/OpenGLES.framework/")) strongOpenGLES = true;
                                            }
                                        }
                                        off += cmdsize;
                                    }
                                }
                                skipEarlyMetalForLegacyGles = strongOpenGLES && !strongMetal;
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "Graphics backend probe: strongMetal=%{public}d strongOpenGLES=%{public}d skipEarlyMetal=%{public}d",
                                    strongMetal ? 1 : 0, strongOpenGLES ? 1 : 0, skipEarlyMetalForLegacyGles ? 1 : 0);
                            }
                        }
                    }
                    if (!skipEarlyMetalForLegacyGles) {
                        sigjmp_buf mtlJump;
                        auto *prevMtlProbe = activeProbe;
                        if (sigsetjmp(mtlJump, 1) == 0) {
                            activeProbe = &mtlJump;
                            const bool mtlOk = hm_ca_renderer_register_default_metal_device();
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Early Metal device registration: ok=%{public}d", mtlOk ? 1 : 0);
                            activeProbe = prevMtlProbe;
                        } else {
                            activeProbe = prevMtlProbe;
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                "Early Metal device registration faulted; continuing");
                        }
                    }
                    InstallDisplayLinkGuard();
                    uiSnapshot.stage = 24;
                    InstallExceptionObserver();
                    void *scene = nullptr;
                    uint64_t callStartedNs = monotonicNow();
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosBenchmark",
                        "scene.factory.begin ns=%{public}llu", (unsigned long long)callStartedNs);
                    if (!scene) {
                        sigjmp_buf factoryJump;
                        auto *prevFactoryProbe = activeProbe;
                        if (sigsetjmp(factoryJump, 1) == 0) {
                            activeProbe = &factoryJump;
                            using CreateScene = void *(*)(void *, void *, void *, bool, void *, void *);
                            const char *createName = "_sceneForFBSScene:create:withSession:connectionOptions:";
                            const auto createSelector = selector(createName);
                            const auto createImplementation = lookup(uiSceneClass, createName);
                            scene = createImplementation ? reinterpret_cast<CreateScene>(createImplementation)(
                                uiSceneClass, createSelector, fbsScene, true, session, options) : nullptr;
                            activeProbe = prevFactoryProbe;
                        } else {
                            activeProbe = prevFactoryProbe;
                            scene = nullptr;
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                "scene.factory faulted pc=0x%{public}llx lr=0x%{public}llx addr=0x%{public}llx; trying initializer",
                                (unsigned long long)uiSnapshot.faultPc,
                                (unsigned long long)uiSnapshot.faultLr,
                                (unsigned long long)uiSnapshot.faultAddress);
                        }
                    }
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosBenchmark",
                        "scene.factory.return ns=%{public}llu elapsedMs=%{public}.3f result=%{public}p",
                        (unsigned long long)monotonicNow(), (monotonicNow() - callStartedNs) / 1000000.0, scene);
                    if (!scene && uiSnapshot.sceneConfiguration) {
                        callStartedNs = monotonicNow();
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosBenchmark",
                            "scene.initializer.begin ns=%{public}llu", (unsigned long long)callStartedNs);
                        void *targetSceneClass = callObject(reinterpret_cast<void *>(uiSnapshot.sceneConfiguration), "sceneClass");
                        if (!targetSceneClass) targetSceneClass = getClass("UIWindowScene");
                        if (targetSceneClass) {
                            void *sceneAlloc = callObject(targetSceneClass, "alloc");
                            const char *initSessionName = "initWithSession:connectionOptions:";
                            const auto initSessionSelector = selector(initSessionName);
                            const auto initSessionImpl = lookup(sceneAlloc, initSessionName);
                            using InitSessionOptions = void *(*)(void *, void *, void *, void *);
                            if (initSessionImpl) {
                                scene = reinterpret_cast<InitSessionOptions>(initSessionImpl)(
                                    sceneAlloc, initSessionSelector, session, options);
                            }
                        }
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosBenchmark",
                            "scene.initializer.return ns=%{public}llu elapsedMs=%{public}.3f result=%{public}p",
                            (unsigned long long)monotonicNow(), (monotonicNow() - callStartedNs) / 1000000.0, scene);
                    }
                    if (scene && fbsScene) {
                        callObjects(scene, "_setFBSScene:", fbsScene);
                    }
                    if (scene && isStandaloneScene) {
                        void *sceneScreen = lookup(scene, "screen") ? callObject(scene, "screen") : nullptr;
                        void *uiScreenCls = getClass("UIScreen");
                        void *mainScreen = uiScreenCls ? callObject(uiScreenCls, "mainScreen") : nullptr;
                        if (!sceneScreen && mainScreen) {
                            if (lookup(scene, "_setScreen:")) {
                                callObjects(scene, "_setScreen:", mainScreen);
                            } else if (lookup(scene, "setScreen:")) {
                                callObjects(scene, "setScreen:", mainScreen);
                            }
                        }
                        // Pre-initialize UIKit scene components (display/trait/Solarium/statusBar)
                        // BEFORE scene:willConnectToSession:options: so UITabBarController / UIGlassEffect
                        // never observes uninitialized nil scene component fields in standalone mode.
                        if (lookup(scene, "_initializeSceneComponents")) {
                            sigjmp_buf compJump;
                            auto *prevCompProbe = activeProbe;
                            if (sigsetjmp(compJump, 1) == 0) {
                                activeProbe = &compJump;
                                callObject(scene, "_initializeSceneComponents");
                                activeProbe = prevCompProbe;
                            } else {
                                activeProbe = prevCompProbe;
                                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                    "[TUNE] Pre-willConnect _initializeSceneComponents faulted; continuing");
                            }
                        }
                        // Seed UITraitCollection.currentTraitCollection with complete iPhone traits
                        // so controllers created before window attachment (e.g. TabBarController in
                        // scene:willConnectToSession:options:) resolve valid Solarium/CoreUI/DynamicType traits.
                        void *baseTraits = lookup(scene, "traitCollection")
                            ? callObject(scene, "traitCollection") : nullptr;
                        if (!baseTraits && mainScreen && lookup(mainScreen, "traitCollection")) {
                            baseTraits = callObject(mainScreen, "traitCollection");
                        }
                        void *completeTraits = BuildCompleteStandaloneTraitCollection(*this, baseTraits);
                        if (completeTraits) {
                            if (void *tcCls = getClass("UITraitCollection")) {
                                if (lookup(tcCls, "setCurrentTraitCollection:")) {
                                    callObjects(tcCls, "setCurrentTraitCollection:", completeTraits);
                                }
                            }
                        }
                    }
                    uiSnapshot.uiScene = reinterpret_cast<uint64_t>(scene);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "SceneProbe: session=%{public}p config=%{public}p scene=%{public}p",
                        session, reinterpret_cast<void *>(uiSnapshot.sceneConfiguration), scene);
                    uiSnapshot.stage = 25;
                    if (scene) {
                        uiSnapshot.sceneContextRequired = false;
                        void *sceneDelegate = callObject(scene, "delegate");
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Initial sceneDelegate: %{public}p", sceneDelegate);
                        if (!sceneDelegate && uiSnapshot.sceneConfiguration) {
                            void *delegateClass = callObject(reinterpret_cast<void *>(uiSnapshot.sceneConfiguration), "delegateClass");
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "delegateClass: %{public}p (%{public}s)", delegateClass,
                                delegateClass ? getClassName(delegateClass) : "null");
                            if (delegateClass) {
                                void *delegateAlloc = callObject(delegateClass, "alloc");
                                sceneDelegate = delegateAlloc ? callObject(delegateAlloc, "init") : nullptr;
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "Created sceneDelegate: %{public}p", sceneDelegate);
                                if (sceneDelegate) {
                                    callObjects(scene, "setDelegate:", sceneDelegate);
                                }
                            }
                        }
                        uiSnapshot.sceneDelegate = reinterpret_cast<uint64_t>(callObject(scene, "delegate"));
                        void *curDelegate = reinterpret_cast<void *>(uiSnapshot.sceneDelegate);
                        void *existingWindows = callObject(scene, "windows");
                        bool hasExistingWindow = existingWindows && callCount(existingWindows, "count") > 0;
                        if (hasExistingWindow) {
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Existing SwiftUI window detected on scene; skipping duplicate willConnect");
                        }
                        EnsureWebKitBridgeInstalled(*this);
                        EnsureJsvmBridgeInstalled(*this);
                        EnsureKitBridgesInstalled(*this);
                        if (!hasExistingWindow && curDelegate && respondsToSelector(getObjectClass(curDelegate), selector("scene:willConnectToSession:options:"))) {
                            void *earlyContext = callObject(getClass("CAContext"), "localContext");
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Early local CAContext before willConnect: %{public}p", earlyContext);
                            // If the scene configuration or Info.plist declares a Storyboard
                            // (e.g. Flutter's Main.storyboard -> FlutterViewController), load it
                            // and attach the window BEFORE willConnectToSession:options: just like
                            // UIKit's real scene connection flow.
                            void *sb = uiSnapshot.sceneConfiguration
                                ? callObject(reinterpret_cast<void *>(uiSnapshot.sceneConfiguration), "storyboard")
                                : nullptr;
                            if (!sb && storyboardNameFromPlist) {
                                void *sbCls = getClass("UIStoryboard");
                                if (sbCls) {
                                    sb = callObjects(sbCls, "storyboardWithName:bundle:", storyboardNameFromPlist, nullptr);
                                }
                            }
                            if (sb) {
                                void *initialVC = callObject(sb, "instantiateInitialViewController");
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "Storyboard %{public}p initialVC=%{public}p", sb, initialVC);
                                if (initialVC) {
                                    void *winCls = getClass("UIWindow");
                                    void *sbWin = winCls ? callObject(winCls, "alloc") : nullptr;
                                    if (sbWin) {
                                        sbWin = callObjects(sbWin, "initWithWindowScene:", scene);
                                        if (sbWin) {
                                            callObjects(sbWin, "setRootViewController:", initialVC);
                                            if (respondsToSelector(getObjectClass(curDelegate), selector("setWindow:"))) {
                                                callObjects(curDelegate, "setWindow:", sbWin);
                                            }
                                            callObject(sbWin, "makeKeyAndVisible");
                                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                                "Attached Storyboard window %{public}p to scene %{public}p and delegate %{public}p",
                                                sbWin, scene, curDelegate);
                                        }
                                    }
                                }
                            }
                            uiSnapshot.stage = 28;
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Calling scene:willConnectToSession:options: on %{public}p", curDelegate);
                            // HmProbeUiScene already runs on the main guest thread.
                            // Do not nest dispatch_main/CFRunLoop or invoke the
                            // same lifecycle callback a second time through a
                            // fallback. A single direct callback is sufficient.
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Invoking scene delegate directly on the main guest thread");
                            callObjects(curDelegate, "scene:willConnectToSession:options:", scene, session, options);
                        } else if (!hasExistingWindow && !curDelegate) {
                            // Classic pre-UIScene UIKit app (no UIApplicationSceneManifest / UISceneDelegate):
                            // load NSMainNibFile or UIMainStoryboardFile (if declared) and invoke UIApplicationDelegate launch callbacks.
                            void *appDel = callObject(application, "delegate");
                            if (!appDel && mainNibNameFromPlist && mainBundle) {
                                void *topLevel = callObjects(mainBundle, "loadNibNamed:owner:options:",
                                    mainNibNameFromPlist, application, nullptr);
                                if (topLevel) {
                                    // Match UIApplication._loadMainNibFileNamed:bundle: by keeping
                                    // the top-level NIB objects (app delegate, main window, root VC) alive.
                                    callObject(topLevel, "retain");
                                }
                                appDel = callObject(application, "delegate");
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "Classic NSMainNibFile loaded: topLevel=%{public}p count=%{public}zu appDel=%{public}p (%{public}s)",
                                    topLevel, topLevel ? callCount(topLevel, "count") : 0,
                                    appDel, appDel ? getClassName(getObjectClass(appDel)) : "null");
                            }
                            if (appDel) {
                                uiSnapshot.stage = 28;
                                void *appDelCls = getObjectClass(appDel);
                                if (mainNibNameFromPlist && scene) {
                                    void *nibWin = respondsToSelector(appDelCls, selector("window"))
                                        ? callObject(appDel, "window") : nullptr;
                                    if (nibWin && !callObject(nibWin, "windowScene") &&
                                        respondsToSelector(getObjectClass(nibWin), selector("setWindowScene:"))) {
                                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                            "Pre-attaching NIB UIWindow %{public}p to scene %{public}p", nibWin, scene);
                                        callObjects(nibWin, "setWindowScene:", scene);
                                    }
                                }
                                if (storyboardNameFromPlist) {
                                    void *existingAppWin = respondsToSelector(appDelCls, selector("window"))
                                        ? callObject(appDel, "window") : nullptr;
                                    if (!existingAppWin) {
                                        void *sbCls = getClass("UIStoryboard");
                                        void *sb = sbCls ? callObjects(sbCls, "storyboardWithName:bundle:", storyboardNameFromPlist, nullptr) : nullptr;
                                        void *initialVC = sb ? callObject(sb, "instantiateInitialViewController") : nullptr;
                                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                            "Classic Storyboard %{public}p initialVC=%{public}p", sb, initialVC);
                                        if (initialVC) {
                                            void *winCls = getClass("UIWindow");
                                            void *sbWin = winCls ? callObject(winCls, "alloc") : nullptr;
                                            if (sbWin) {
                                                sbWin = scene ? callObjects(sbWin, "initWithWindowScene:", scene) : callObject(sbWin, "init");
                                                if (sbWin) {
                                                    callObjects(sbWin, "setRootViewController:", initialVC);
                                                    if (respondsToSelector(appDelCls, selector("setWindow:"))) {
                                                        callObjects(appDel, "setWindow:", sbWin);
                                                    }
                                                    callObject(sbWin, "makeKeyAndVisible");
                                                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                                        "Attached classic Storyboard window %{public}p to appDelegate %{public}p",
                                                        sbWin, appDel);
                                                }
                                            }
                                        }
                                    }
                                }
                                if (!CurrentSession().syntheticDidFinishLaunchingDone.exchange(
                                        true, std::memory_order_acq_rel)) {
                                    if (respondsToSelector(appDelCls, selector("application:willFinishLaunchingWithOptions:"))) {
                                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                            "Calling application:willFinishLaunchingWithOptions: on %{public}p", appDel);
                                        callObjects(appDel, "application:willFinishLaunchingWithOptions:", application, nullptr);
                                    }
                                    if (respondsToSelector(appDelCls, selector("application:didFinishLaunchingWithOptions:"))) {
                                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                            "Calling application:didFinishLaunchingWithOptions: on %{public}p", appDel);
                                        callObjects(appDel, "application:didFinishLaunchingWithOptions:", application, nullptr);
                                    } else if (respondsToSelector(appDelCls, selector("applicationDidFinishLaunching:"))) {
                                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                            "Calling applicationDidFinishLaunching: on %{public}p", appDel);
                                        callObjects(appDel, "applicationDidFinishLaunching:", application);
                                    }
                                }
                                void *win = callObject(appDel, "window");
                                if (!win) win = callObject(application, "keyWindow");
                                if (!win) {
                                    void *appWins = callObject(application, "windows");
                                    if (appWins && callCount(appWins, "count") > 0) win = callObject(appWins, "firstObject");
                                }
                                if (win && scene && !callObject(win, "windowScene") &&
                                    respondsToSelector(getObjectClass(win), selector("setWindowScene:"))) {
                                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                        "Attaching classic UIWindow %{public}p to scene %{public}p", win, scene);
                                    callObjects(win, "setWindowScene:", scene);
                                }
                                if (respondsToSelector(appDelCls, selector("applicationDidBecomeActive:"))) {
                                    callObjects(appDel, "applicationDidBecomeActive:", application);
                                }
                            }
                        }
                        if (!rendersLocally && lookup(curDelegate, "sceneWillEnterForeground:")) {
                            callObjects(curDelegate, "sceneWillEnterForeground:", scene);
                        }
                        if (!rendersLocally && lookup(curDelegate, "sceneDidBecomeActive:")) {
                            callObjects(curDelegate, "sceneDidBecomeActive:", scene);
                        }
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Calling _finishSceneConnection");
                        uiSnapshot.stage = 29;
                        bool finishConnectionFaulted = false;
                        {
                            sigjmp_buf finishJump;
                            auto *prevFinishProbe = activeProbe;
                            if (sigsetjmp(finishJump, 1) == 0) {
                                activeProbe = &finishJump;
                                callObject(scene, "_finishSceneConnection");
                                activeProbe = prevFinishProbe;
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "_finishSceneConnection done");
                            } else {
                                activeProbe = prevFinishProbe;
                                finishConnectionFaulted = true;
                                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                    "_finishSceneConnection faulted; continuing scene activation");
                            }
                        }
                        if (finishConnectionFaulted && curDelegate) {
                            sigjmp_buf fgJump;
                            auto *prevFgProbe = activeProbe;
                            if (sigsetjmp(fgJump, 1) == 0) {
                                activeProbe = &fgJump;
                                if (lookup(curDelegate, "sceneWillEnterForeground:")) {
                                    callObjects(curDelegate, "sceneWillEnterForeground:", scene);
                                }
                                if (lookup(curDelegate, "sceneDidBecomeActive:")) {
                                    callObjects(curDelegate, "sceneDidBecomeActive:", scene);
                                }
                                activeProbe = prevFgProbe;
                            } else {
                                activeProbe = prevFgProbe;
                                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                    "Fallback sceneWillEnterForeground/sceneDidBecomeActive faulted; continuing");
                            }
                        }
                        if (rendersLocally) {
                            auto &owner = CurrentSession();
                            bool visible;
                            {
                                std::lock_guard<std::mutex> lock(owner.surface->mutex);
                                visible = owner.surface->visible;
                            }
                            sigjmp_buf visJump;
                            auto *prevVisProbe = activeProbe;
                            if (sigsetjmp(visJump, 1) == 0) {
                                activeProbe = &visJump;
                                if (PublishGuestVisibility(*this, fbsScene, visible)) {
                                    owner.sceneVisibilityTarget = fbsScene;
                                    owner.scenePublishedVisible = visible;
                                }
                                activeProbe = prevVisProbe;
                            } else {
                                activeProbe = prevVisProbe;
                                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                    "PublishGuestVisibility faulted; continuing scene setup");
                            }
                        }
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Scene lifecycle readback: connected=%{public}lu appState=%{public}lu sceneState=%{public}lu",
                            callCount(callObject(application,"connectedScenes"),"count"),callCount(application,"applicationState"),callCount(scene,"activationState"));
                        // iOS 27's pseudo-scene activateWithCompletion path traps
                        // before component initialization (failureStage 2901).
                        // Keep normal scene/session activation instead of aborting
                        // the remaining content setup at this optional call.
                        uiSnapshot.failureStage = 0;
                        uiSnapshot.failureStage = 2902;
                        if (lookup(scene, "_initializeSceneComponents")) callObject(scene, "_initializeSceneComponents");
                        uiSnapshot.failureStage = 0;
                        uiSnapshot.failureStage = 2903;
                        void *displayClient = callObject(scene, "_displayClientComponent");
                        uiSnapshot.failureStage = 0;
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Scene display client component: %{public}p", displayClient);
                        uiSnapshot.failureStage = 2904;
                        if (session && lookup(application, "requestSceneSessionActivation:userActivity:options:errorHandler:")) {
                            callObjects(application, "requestSceneSessionActivation:userActivity:options:errorHandler:",
                                session, nullptr, nullptr, nullptr);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Requested UIKit session activation");
                        } else if (session && lookup(application, "_requestSceneSessionActivation:userActivity:options:errorHandler:")) {
                            callObjects(application, "_requestSceneSessionActivation:userActivity:options:errorHandler:",
                                session, nullptr, nullptr, nullptr);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Requested UIKit session activation (private)");
                        }
                        uiSnapshot.failureStage = 0;
                        uiSnapshot.stage = 27;
                    }
                }
                RestoreExceptionObserver();
                activeProbe = prevProbe;
            } else {
                activeProbe = prevProbe;
                RestoreExceptionObserver();
                if (cancelledByScheduler) siglongjmp(*prevProbe, 1);
                {
                    extern std::atomic<void *> gStandaloneGuestDladdr;
                    auto logSym = [&](const char *tag, uint64_t addr) {
                        if (!addr) return;
                        void *dladdrPtr = gStandaloneGuestDladdr.load(std::memory_order_acquire);
                        if (!dladdrPtr) return;
                        struct GuestDlInfo { const char *fname; void *fbase; const char *sname; void *saddr; };
                        using DladdrFn = int (*)(const void *, GuestDlInfo *);
                        GuestDlInfo info {};
                        if (reinterpret_cast<DladdrFn>(dladdrPtr)(reinterpret_cast<const void *>(addr), &info)) {
                            const char *slash = info.fname ? std::strrchr(info.fname, '/') : nullptr;
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                "%{public}s sym: %{public}s`%{public}s+0x%{public}llx",
                                tag, slash ? (slash + 1) : (info.fname ? info.fname : "?"),
                                info.sname ? info.sname : "?",
                                info.saddr ? (unsigned long long)(addr - reinterpret_cast<uint64_t>(info.saddr)) : 0ULL);
                        }
                    };
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                        "FBSScene creation faulted at stage %{public}u failureStage=%{public}u pc=0x%{public}llx sig=%{public}d addr=0x%{public}llx lr=0x%{public}llx, continuing without bailing out!",
                        uiSnapshot.stage, uiSnapshot.failureStage, (unsigned long long)uiSnapshot.faultPc,
                        uiSnapshot.signal, (unsigned long long)uiSnapshot.faultAddress, (unsigned long long)uiSnapshot.faultLr);
                    logSym("workspaceFault", uiSnapshot.workspaceFaultPc);
                    logSym("stageFault", uiSnapshot.faultPc);
                    logSym("stageFaultLr", uiSnapshot.faultLr);
                }
                if (CurrentSession().headless.load(std::memory_order_acquire) &&
                    !CurrentSession().syntheticDidFinishLaunchingDone.exchange(true, std::memory_order_acq_rel)) {
                    void *appDel = callObject(application, "delegate");
                    if (appDel) {
                        void *appDelCls = getObjectClass(appDel);
                        sigjmp_buf launchJump;
                        auto *prevLaunchProbe = activeProbe;
                        if (sigsetjmp(launchJump, 1) == 0) {
                            activeProbe = &launchJump;
                            if (respondsToSelector(appDelCls, selector("application:willFinishLaunchingWithOptions:"))) {
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "Headless fallback: calling application:willFinishLaunchingWithOptions: on %{public}p", appDel);
                                callObjects(appDel, "application:willFinishLaunchingWithOptions:", application, nullptr);
                            }
                            if (respondsToSelector(appDelCls, selector("application:didFinishLaunchingWithOptions:"))) {
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "Headless fallback: calling application:didFinishLaunchingWithOptions: on %{public}p", appDel);
                                callObjects(appDel, "application:didFinishLaunchingWithOptions:", application, nullptr);
                            }
                            activeProbe = prevLaunchProbe;
                        } else {
                            activeProbe = prevLaunchProbe;
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                "Headless fallback didFinishLaunchingWithOptions: faulted; continuing");
                        }
                    }
                }
                if (uiSnapshot.uiScene && uiSnapshot.stage == 28) {
                    void *scene = reinterpret_cast<void *>(uiSnapshot.uiScene);
                    sigjmp_buf finishJump;
                    auto *prevFinishProbe = activeProbe;
                    if (sigsetjmp(finishJump, 1) == 0) {
                        activeProbe = &finishJump;
                        if (lookup(scene, "_finishSceneConnection")) callObject(scene, "_finishSceneConnection");
                        if (lookup(scene, "_initializeSceneComponents")) callObject(scene, "_initializeSceneComponents");
                        void *displayClient = callObject(scene, "_displayClientComponent");
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Scene display client component: %{public}p", displayClient);
                        activeProbe = prevFinishProbe;
                    } else {
                        activeProbe = prevFinishProbe;
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "_finishSceneConnection also faulted; keeping the partial scene evidence");
                    }
                }
            }
        }
    }
    windows = callObject(application, "windows");
    if ((!windows || callCount(windows, "count") == 0) && uiSnapshot.uiScene) {
        windows = callObject(reinterpret_cast<void *>(uiSnapshot.uiScene), "windows");
    }
    uiSnapshot.windows = reinterpret_cast<uint64_t>(windows);
    uiSnapshot.windowCount = windows ? callCount(windows, "count") : 0;
    uiSnapshot.stage = 7;
    void *window = windows ? callObject(windows, "firstObject") : nullptr;
    if (!window && uiSnapshot.uiScene) {
        void *sceneWindows = callObject(reinterpret_cast<void *>(uiSnapshot.uiScene), "windows");
        window = sceneWindows ? callObject(sceneWindows, "firstObject") : nullptr;
    }
    delegate = callObject(application, "delegate");
    void *delegateWindow = delegate ? callObject(delegate, "window") : nullptr;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Delegate check: class=%{public}s window=%{public}p",
        delegate ? getClassName(getObjectClass(delegate)) : "null",
        delegateWindow);
    if (delegate && copyIvarList && ivarGetName && ivarGetOffset) {
        unsigned int ivarCount = 0;
        void **ivars = copyIvarList(getObjectClass(delegate), &ivarCount);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Delegate ivars count: %{public}u", ivarCount);
        if (ivars) {
            for (unsigned int i = 0; i < ivarCount; ++i) {
                const char *name = ivarGetName(ivars[i]);
                ptrdiff_t offset = ivarGetOffset(ivars[i]);
                void *val = nullptr;
                std::memcpy(&val, reinterpret_cast<const char *>(delegate) + offset, sizeof(val));
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "  ivar[%{public}u]: %{public}s off=%{public}td val=%{public}p",
                    i, name ? name : "null", offset, val);
            }
        }
    }
    if (!window && delegateWindow) window = delegateWindow;

    if (uiSnapshot.uiScene) {
        void *sceneObj = reinterpret_cast<void *>(uiSnapshot.uiScene);
        void *sceneDel = callObject(sceneObj, "delegate");
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "uiScene %{public}p delegate=%{public}p (class=%{public}s)",
            sceneObj, sceneDel, sceneDel ? getClassName(getObjectClass(sceneDel)) : "null");
        if (sceneDel && copyIvarList && ivarGetName && ivarGetOffset) {
            unsigned int delIvarCount = 0;
            void **delIvars = copyIvarList(getObjectClass(sceneDel), &delIvarCount);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "AppSceneDelegate ivars count: %{public}u", delIvarCount);
            if (delIvars) {
                for (unsigned int i = 0; i < delIvarCount; ++i) {
                    const char *name = ivarGetName(delIvars[i]);
                    ptrdiff_t offset = ivarGetOffset(delIvars[i]);
                    void *val = nullptr;
                    std::memcpy(&val, reinterpret_cast<const char *>(sceneDel) + offset, sizeof(val));
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "  sceneDel ivar[%{public}u]: %{public}s off=%{public}td val=%{public}p",
                        i, name ? name : "null", offset, val);
                }
            }
        }
        if (!window && sceneDel) {
            // Some iOS system apps (e.g. VoiceMemos, Files) defer UIWindow
            // creation until sceneWillEnterForeground: / sceneDidBecomeActive:.
            sigjmp_buf fgJump;
            auto *prevFgProbe = activeProbe;
            if (sigsetjmp(fgJump, 1) == 0) {
                activeProbe = &fgJump;
                if (lookup(sceneDel, "sceneWillEnterForeground:")) {
                    callObjects(sceneDel, "sceneWillEnterForeground:", sceneObj);
                }
                if (lookup(sceneDel, "sceneDidBecomeActive:")) {
                    callObjects(sceneDel, "sceneDidBecomeActive:", sceneObj);
                }
                if (void *delWin = lookup(sceneDel, "window") ? callObject(sceneDel, "window") : nullptr) {
                    window = delWin;
                }
                if (!window) {
                    void *sw = callObject(sceneObj, "windows");
                    window = sw ? callObject(sw, "firstObject") : nullptr;
                }
                if (!window) {
                    void *aw = callObject(application, "windows");
                    window = aw ? callObject(aw, "firstObject") : nullptr;
                }
                activeProbe = prevFgProbe;
            } else {
                activeProbe = prevFgProbe;
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                    "Deferred scene foreground activation faulted; continuing without window");
            }
        }
    }
    uiSnapshot.window = reinterpret_cast<uint64_t>(window);
    if (window) CurrentSession().g_establishedWindow.store(reinterpret_cast<uint64_t>(window), std::memory_order_release);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Final window: %{public}p", window);
    if (window) OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosBenchmark",
        "scene.window ns=%{public}llu sinceBeginMs=%{public}.3f",
        (unsigned long long)monotonicNow(),
        (monotonicNow() - sceneStartedNs) / 1000000.0);
    InspectWindow(window, application, guest, base);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosBenchmark",
        "scene.inspected ns=%{public}llu sinceBeginMs=%{public}.3f",
        (unsigned long long)monotonicNow(),
        (monotonicNow() - sceneStartedNs) / 1000000.0);
    uiSnapshot.inspected = true;
    return 1;
}
#endif

} // namespace hm::probe
