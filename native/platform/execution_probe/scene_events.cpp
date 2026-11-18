#include "scene.h"
#include "ca_renderer_state.h"
#include "harmony_surface_state.h"
#include <sys/syscall.h>

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe {
namespace {
// Public CoreFoundation declarations, matching the local iPhoneOS SDK.
struct MachPortContext {
    int64_t version;
    void *info;
    const void *(*retain)(const void *);
    void (*release)(const void *);
    void *(*copyDescription)(const void *);
};

void SceneBeforeWaiting(void *, uint64_t activity, void *info)
{
    auto *session = static_cast<GuestSessionState *>(info);
    if (!session || activity != (1ULL << 5) || &CurrentSession() != session || guestWorker ||
            session->rootTid.load(std::memory_order_acquire) != uint64_t(syscall(SYS_gettid)) ||
            session->stopRequested.load(std::memory_order_acquire) || inspectingUiSnapshot ||
            session->scenePainting || !session->renderer->layerTarget.frames.load(std::memory_order_acquire)) return;
    const uint64_t deliveries = hm_process_timer_delivery_count(session->g_activeProcess);
    const bool timerAdvanced = deliveries != session->sceneLastTimerDelivery;
    session->sceneLastTimerDelivery = deliveries;
    if (!timerAdvanced && !session->sceneNeedsFrame.load(std::memory_order_acquire) &&
            !session->guestSurfaceGeometryChanged.load(std::memory_order_acquire)) return;
    {
        std::lock_guard<std::mutex> lock(session->surface->mutex);
        if (!session->surface->visible || !session->surface->window) return;
    }
    session->sceneNeedsFrame.store(false, std::memory_order_release);
    session->scenePainting = true;
    if (!GuestSceneCalls{}.RefreshEstablishedWindow())
        session->scenePaintFailures.fetch_add(1, std::memory_order_relaxed);
    session->scenePainting = false;
}

void SceneEventReceived(void *, void *message, int64_t size, void *info)
{
    auto *session = static_cast<GuestSessionState *>(info);
    if (!session) return;
    if (&CurrentSession() != session || guestWorker ||
            session->rootTid.load(std::memory_order_acquire) != uint64_t(syscall(SYS_gettid))) {
        session->sceneEventWrongOwner.fetch_add(1, std::memory_order_relaxed);
        return;
    }
    uint32_t id = 0;
    if (message && size >= 24) std::memcpy(&id, static_cast<uint8_t *>(message) + 20, sizeof(id));
    if (id != 0x484d0001 || session->stopRequested.load(std::memory_order_acquire) ||
            session->sceneEventDispatching) return;
    session->sceneEventCallbacks.fetch_add(1, std::memory_order_relaxed);
    session->sceneEventDispatching = true;
    GuestSceneCalls calls;
    void *window = reinterpret_cast<void *>(session->g_establishedWindow.load(std::memory_order_acquire));
    void *application = calls.callObject(calls.getClass("UIApplication"), "sharedApplication");
    if (window && application && HasPendingGuestTouch()) {
        calls.DispatchPendingTouches(window, application, session->g_activeGuest, session->g_guestBegin);
        session->sceneNeedsFrame.store(true, std::memory_order_release);
        // The coalesced wake may have covered several ingress events. Re-arm
        // it for the remaining queue after delivering exactly one event.
        if (HasPendingGuestTouch()) hm_process_post_scene_event(session->g_activeProcess);
    }
    // Paint only at the normal before-waiting observer, after input returns.
    session->sceneEventDispatching = false;
}
} // namespace

void InstallGuestSceneEventSource()
{
    auto &session = CurrentSession();
    if (!session.logicalPid || guestWorker || session.sceneEventInstallAttempted) return;
    session.sceneEventInstallAttempted = true;
    using Dlsym = void *(*)(void *, const char *);
    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsym) return;
    const auto symbol = [&](const char *name) {
        return dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), name);
    };
    using Callback = void (*)(void *, void *, int64_t, void *);
    using Create = void *(*)(void *, Callback, MachPortContext *, uint8_t *);
    using GetPort = uint32_t (*)(void *);
    using CreateSource = void *(*)(void *, void *, int64_t);
    using GetLoop = void *(*)();
    using AddSource = void (*)(void *, void *, void *);
    using ContainsSource = uint8_t (*)(void *, void *, void *);
    const auto create = reinterpret_cast<Create>(symbol("CFMachPortCreate"));
    const auto getPort = reinterpret_cast<GetPort>(symbol("CFMachPortGetPort"));
    const auto createSource = reinterpret_cast<CreateSource>(symbol("CFMachPortCreateRunLoopSource"));
    const auto getCurrent = reinterpret_cast<GetLoop>(symbol("CFRunLoopGetCurrent"));
    const auto getMain = reinterpret_cast<GetLoop>(symbol("CFRunLoopGetMain"));
    const auto addSource = reinterpret_cast<AddSource>(symbol("CFRunLoopAddSource"));
    const auto containsSource = reinterpret_cast<ContainsSource>(symbol("CFRunLoopContainsSource"));
    auto *commonModes = static_cast<void **>(symbol("kCFRunLoopCommonModes"));
    if (!create || !getPort || !createSource || !getCurrent || !getMain || !addSource ||
            !containsSource || !commonModes || !*commonModes || !session.g_activeProcess) return;
    void *loop = getCurrent();
    if (!loop || loop != getMain()) return;
    MachPortContext context {0, &session, nullptr, nullptr, nullptr};
    uint8_t shouldFreeInfo = 0;
    const auto callback = reinterpret_cast<Callback>(hm_pac_sign_pointer(
        reinterpret_cast<uint64_t>(&SceneEventReceived), 0, 0));
    // Objects and the callback context share the retained managed owner's
    // lifetime. Stop disables callbacks; reclamation requires the separate
    // guest stop/join/detach audit, not host-thread CFRelease.
    session.sceneEventPortObject = create(nullptr, callback, &context, &shouldFreeInfo);
    if (!session.sceneEventPortObject || shouldFreeInfo) return;
    session.sceneEventSource = createSource(nullptr, session.sceneEventPortObject, 0);
    if (!session.sceneEventSource) return;
    addSource(loop, session.sceneEventSource, *commonModes);
    if (!containsSource(loop, session.sceneEventSource, *commonModes) ||
            !hm_process_register_scene_port(session.g_activeProcess, getPort(session.sceneEventPortObject))) return;
    {
        // Publish under the producer's queue lock: a concurrent UI event must
        // choose either the old timeout wake or the new port, never neither.
        std::lock_guard<std::mutex> lock(session.guestTouchMutex);
        hm_process_set_touch_pending(session.g_activeProcess, false);
        session.sceneEventSourceReady.store(true, std::memory_order_release);
        if (HasPendingGuestTouch()) hm_process_post_scene_event(session.g_activeProcess);
    }
    using ObserverCallback = void (*)(void *, uint64_t, void *);
    using CreateObserver = void *(*)(void *, uint64_t, uint8_t, int64_t, ObserverCallback, MachPortContext *);
    using AddObserver = void (*)(void *, void *, void *);
    using ContainsObserver = uint8_t (*)(void *, void *, void *);
    const auto createObserver = reinterpret_cast<CreateObserver>(symbol("CFRunLoopObserverCreate"));
    const auto addObserver = reinterpret_cast<AddObserver>(symbol("CFRunLoopAddObserver"));
    const auto containsObserver = reinterpret_cast<ContainsObserver>(symbol("CFRunLoopContainsObserver"));
    if (createObserver && addObserver && containsObserver) {
        const auto observerCallback = reinterpret_cast<ObserverCallback>(hm_pac_sign_pointer(
            reinterpret_cast<uint64_t>(&SceneBeforeWaiting), 0, 0));
        session.sceneFrameObserver = createObserver(nullptr, 1ULL << 5, 1, 0, observerCallback, &context);
        if (session.sceneFrameObserver) {
            addObserver(loop, session.sceneFrameObserver, *commonModes);
            session.sceneFrameObserverReady.store(
                containsObserver(loop, session.sceneFrameObserver, *commonModes) != 0, std::memory_order_release);
        }
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Guest main event source ready guest=%{public}llu port=%{public}u",
        (unsigned long long)session.logicalPid, getPort(session.sceneEventPortObject));
}
} // namespace hm::probe
#endif
