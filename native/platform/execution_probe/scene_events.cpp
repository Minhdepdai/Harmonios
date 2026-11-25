#include "scene.h"
#include "ca_renderer_state.h"
#include "harmony_surface_state.h"
#include <ctime>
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
}

// Display-query probe (restored from the 2026-11-20 wire-verified build):
// with rendersLocally, CA never queries the render server for the display
// list on its own, so CA::Display timing stays empty and the animation
// progress computation divides by zero — the update-cycle pump then never
// converges after a tap. Calling QuartzCore's own CASGetDisplays makes CA
// perform the whole mach transaction internally and fill CA::Display.
void ProbeRenderServerDisplayQuery(GuestSessionState &session)
{
    if (session.displayQueryProbeAttempted || !hm_guest_pac_is_stripped()) return;
    session.displayQueryProbeAttempted = true;
    using GetPort = uint32_t (*)(uint32_t);
    using GetDisplays = int32_t (*)(uint32_t, void **, uint32_t *);
    uint64_t getPortAddr = GuestObjcRuntimeSymbol("CARenderServerGetServerPort");
    uint64_t getDisplaysAddr = GuestObjcRuntimeSymbol("CASGetDisplays");
    const auto base = session.g_guestBegin;
    if (!getPortAddr && base) getPortAddr = base + 0x43ff1e0ULL;
    if (!getDisplaysAddr && base) getDisplaysAddr = base + 0x441232cULL;
    const auto getPort = reinterpret_cast<GetPort>(getPortAddr);
    const auto getDisplays = reinterpret_cast<GetDisplays>(getDisplaysAddr);
    if (!getPort || !getDisplays) return;
    const uint32_t queriedPort = getPort(0);
    const uint32_t localPort = hm_process_core_animation_port(session.g_activeProcess);
    const uint32_t destination = queriedPort ? queriedPort : localPort;
    if (!destination) return;
    void *bytes = nullptr;
    uint32_t length = 0;
    const int32_t result = getDisplays(destination, &bytes, &length);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "QuartzCore display query guest=%{public}llu nativePort=%{public}u localPort=%{public}u rc=%{public}d length=%{public}u",
        (unsigned long long)session.logicalPid, queriedPort, localPort, result, length);
    GuestSceneCalls calls;
    using DoubleMethod = double (*)(void *, void *);
    const auto number = [&](void *object, const char *selector) {
        const auto method = calls.lookup(object, selector);
        return method ? reinterpret_cast<DoubleMethod>(method)(object, calls.selector(selector)) : 0.0;
    };
    auto *displayClass = calls.getClass("CADisplay");
    auto *displays = calls.callObject(displayClass, "displays");
    const auto displayCount = std::min<unsigned long>(calls.callCount(displays, "count"), 4);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
        "QuartzCore registry displays=%{public}lu", displayCount);
    for (unsigned long index = 0; index < displayCount; ++index) {
        auto *display = calls.callObjects(displays, "objectAtIndexedSubscript:",
            reinterpret_cast<void *>(index));
        if (index == 0 && display && calls.lookup(display, "update")) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
                "QuartzCore display update begin id=%{public}lu",
                calls.callCount(display, "displayId"));
            calls.callObject(display, "update");
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
                "QuartzCore display update end");
        }
        auto *current = calls.callObject(display, "currentMode");
        auto *preferred = calls.callObject(display, "preferredMode");
        auto *modes = calls.callObject(display, "availableModes");
        const auto modeCount = std::min<unsigned long>(calls.callCount(modes, "count"), 4);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
            "QuartzCore display id=%{public}lu current=%{public}lux%{public}lu@%{public}.3f preferred=%{public}lux%{public}lu@%{public}.3f modes=%{public}lu displayRate=%{public}.3f virtual=%{public}lu",
            calls.callCount(display, "displayId"), calls.callCount(current, "width"),
            calls.callCount(current, "height"), number(current, "refreshRate"),
            calls.callCount(preferred, "width"), calls.callCount(preferred, "height"),
            number(preferred, "refreshRate"), modeCount, number(display, "refreshRate"),
            calls.callCount(current, "isVirtual"));
        for (unsigned long modeIndex = 0; modeIndex < modeCount; ++modeIndex) {
            auto *mode = calls.callObjects(modes, "objectAtIndexedSubscript:",
                reinterpret_cast<void *>(modeIndex));
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
                "QuartzCore mode index=%{public}lu size=%{public}lux%{public}lu scale=%{public}lu rate=%{public}.3f virtual=%{public}lu word=0x%{public}llx",
                modeIndex, calls.callCount(mode, "width"), calls.callCount(mode, "height"),
                calls.callCount(mode, "preferredScale"), number(mode, "refreshRate"),
                calls.callCount(mode, "isVirtual"),
                (unsigned long long)calls.callCount(mode, "internalRepresentation"));
        }
    }
    if (bytes && length) {
        char prefix[9]{};
        const auto copied = hm_guest_copy_in(session.g_activeGuest, reinterpret_cast<uint64_t>(bytes),
            reinterpret_cast<uint8_t *>(prefix), sizeof(prefix) - 1);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "QuartzCore display OOL copy=%{public}u prefix=%{public}s", copied, prefix);
        using Dlsym = void *(*)(void *, const char *);
        using Deallocate = int32_t (*)(uint32_t, uintptr_t, uintptr_t);
        const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
        void *const scope = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
        if (dlsym) {
            const auto task = static_cast<const uint32_t *>(dlsym(scope, "mach_task_self_"));
            const auto deallocate = reinterpret_cast<Deallocate>(hm_pac_strip_instruction(
                reinterpret_cast<uint64_t>(dlsym(scope, "vm_deallocate"))));
            if (task && deallocate) deallocate(*task, reinterpret_cast<uintptr_t>(bytes), length);
        }
    }
}

namespace {

bool DispatchSceneTouches(GuestSessionState &session, GuestSceneCalls &calls)
{
    if (!HasPendingGuestTouch()) return false;
    auto *window = reinterpret_cast<void *>(session.g_establishedWindow.load(std::memory_order_acquire));
    auto *application = calls.callObject(calls.getClass("UIApplication"), "sharedApplication");
    if (!window || !application) return false;
    InstallExceptionObserver();
    calls.DispatchPendingTouches(window, application, session.g_activeGuest, session.g_guestBegin);
    // Eight passes match the observed settle length (the early cut fires then
        // anyway); a larger value only keeps the countdown armed longer.
        // Countdown length: each decrement paints one frame. If the guest asks for
// more updates than this, the extra ones are dropped; if fewer, the counter
// simply expires. Raise it to see whether the guest is offering more frames
// than we consume.
        static const unsigned paintCountdown = [] {
            FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-countdown", "r");
            // Swept on device: 12 gives 11 frames per fifteen seconds, 200
            // gives 58, and 400 and 1000 give 53 and 57 - saturated. Two
            // hundred is past the guest's own update cadence, so raising it
            // further only wastes paints on an unchanged screen.
            if (!file) return 200u;
            unsigned value = 200; const bool parsed = std::fscanf(file, "%u", &value) == 1;
            std::fclose(file); return parsed ? value : 200u;
        }();
        if (session.guestTapCompleted.load(std::memory_order_acquire)) session.sceneUpdatePaintCountdown = paintCountdown;
    session.sceneNeedsFrame.store(true, std::memory_order_release);
    return true;
}

template <unsigned Phase>
void ObserveUpdatePhase(void *, void *, void *, void *)
{
    auto &session = CurrentSession();
    if (guestWorker || session.rootTid.load(std::memory_order_acquire) != uint64_t(syscall(SYS_gettid))) return;
    const uint64_t count = ++session.sceneUpdatePhaseHits[Phase];
    if (count <= 8 || (count & (count - 1)) == 0) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
            "UIKit update phase guest=%{public}llu phase=%{public}u count=%{public}llu snapshot=%{public}d paints=%{public}llu",
            (unsigned long long)session.logicalPid, Phase, (unsigned long long)count,
            int(inspectingUiSnapshot), (unsigned long long)session.scenePaints.load(std::memory_order_relaxed));
    }
    if constexpr (Phase == 2) {
        if (inspectingUiSnapshot || session.sceneEventDispatching || session.scenePainting ||
            session.stopRequested.load(std::memory_order_acquire)) return;
        if ((session.persistentTouch || session.sceneUpdatePaintedAfterInput) && HasPendingGuestTouch()) {
            session.sceneEventDispatching = true;
            GuestSceneCalls calls;
            const bool delivered = DispatchSceneTouches(session, calls);
            session.sceneEventDispatching = false;
            if (delivered) OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                "UIKit update dispatched pending input guest=%{public}llu", (unsigned long long)session.logicalPid);
            return;
        }
        if (!session.sceneUpdatePaintCountdown) return;
        const auto remaining = --session.sceneUpdatePaintCountdown;
        // Paint at EVERY update while the countdown runs: the toggle
        // transition animates for ~0.3s and the user-facing frame rate is
        // the update cadence (~26/s). Idle (countdown 0) paints nothing,
        // so background CPU stays near zero. Keep the two original
        // capture points as diagnostic logs.
        session.scenePainting = true;
        const bool painted = GuestSceneCalls{}.RefreshEstablishedWindow();
        session.scenePainting = false;
        session.sceneUpdatePaintedAfterInput |= painted;
        if (remaining == 32 || remaining == 0) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                "UIKit post-update sample guest=%{public}llu ok=%{public}d remaining=%{public}u",
                (unsigned long long)session.logicalPid, int(painted), unsigned(remaining));
        }
    }
}

void InstallUpdatePhaseProbe(GuestSessionState &session)
{
    if (session.sceneUpdateProbeAttempted || !hm_guest_pac_is_stripped()) return;
    session.sceneUpdateProbeAttempted = true;
    GuestSceneCalls calls;
    auto *window = reinterpret_cast<void *>(session.g_establishedWindow.load(std::memory_order_acquire));
    auto *controller = calls.callObject(window, "rootViewController");
    auto *view = calls.callObject(controller, "view");
    auto *linkClass = calls.getClass("UIUpdateLink");
    auto *phaseClass = calls.getClass("UIUpdateActionPhase");
    using Allocate = void *(*)(void *, const char *, size_t);
    using Add = bool (*)(void *, void *, void *, const char *);
    using Register = void (*)(void *);
    using Associate = void (*)(void *, const void *, void *, uintptr_t);
    const auto allocate = reinterpret_cast<Allocate>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto add = reinterpret_cast<Add>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto reg = reinterpret_cast<Register>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    using Dlsym = void *(*)(void *, const char *);
    const auto dlsym = reinterpret_cast<Dlsym>(GuestObjcRuntimeSymbol("_dlsym"));
    auto *global = reinterpret_cast<void *>(intptr_t(-2));
    const auto dispose = dlsym ? reinterpret_cast<Register>(dlsym(global, "objc_disposeClassPair")) : nullptr;
    const auto associate = dlsym ? reinterpret_cast<Associate>(dlsym(global, "objc_setAssociatedObject")) : nullptr;
    if (!view || !linkClass || !phaseClass || !allocate || !add || !reg || !dispose || !associate) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosClock",
            "UIKit update phase unavailable: view=%{public}p linkClass=%{public}p phaseClass=%{public}p classOps=%{public}d dispose=%{public}d associate=%{public}d",
            view, linkClass, phaseClass, int(allocate && add && reg), int(bool(dispose)), int(bool(associate)));
        return;
    }
    constexpr const char *className = "HMUpdatePhaseProbe";
    constexpr const char *phaseNames[] = {"beforeCATransactionCommit", "afterCATransactionCommit", "afterUpdateComplete"};
    constexpr const char *methods[] = {"hmBeforeCommit:info:", "hmAfterCommit:info:", "hmAfterUpdate:info:"};
    const decltype(&ObserveUpdatePhase<0>) callbacks[] = {&ObserveUpdatePhase<0>, &ObserveUpdatePhase<1>, &ObserveUpdatePhase<2>};
    auto *cls = calls.getClass(className);
    if (!cls) {
        cls = allocate(calls.getClass("NSObject"), className, 0);
        if (!cls) return;
        for (unsigned i = 0; i < std::size(methods); ++i) {
            if (!add(cls, calls.selector(methods[i]), reinterpret_cast<void *>(callbacks[i]), "v@:@@")) {
                dispose(cls);
                return;
            }
        }
        reg(cls);
    }
    auto *target = calls.callObject(calls.callObject(cls, "alloc"), "init");
    auto *link = calls.callObjects(linkClass, "updateLinkForView:", view);
    const auto install = reinterpret_cast<void (*)(void *, void *, void *, void *, void *)>(
        calls.lookup(link, "addActionToPhase:target:selector:"));
    const auto enable = reinterpret_cast<void (*)(void *, void *, bool)>(calls.lookup(link, "setEnabled:"));
    if (target && install && enable) {
        unsigned attached = 0;
        for (unsigned i = 0; i < std::size(methods); ++i) {
            auto *phase = calls.callObject(phaseClass, phaseNames[i]);
            if (!phase) continue;
            install(link, calls.selector("addActionToPhase:target:selector:"), phase, target, calls.selector(methods[i]));
            ++attached;
        }
        static const char linkKey = 0, targetKey = 0;
        associate(view, &linkKey, link, 1);
        associate(view, &targetKey, target, 1);
        enable(link, calls.selector("setEnabled:"), true);
        // Pin the update link's cadence to the panel maximum: the skip-paint
        // A/B measured a 36-42ms callback interval, which is not a display
        // refresh (16.7ms at 60Hz) but a scheduling default. A higher cadence
        // directly shortens the 42ms inherent guest update in the frame
        // budget if the panel runs faster than 24Hz.
        if (const auto rate = calls.lookup(link, "setPreferredFrameRateRange:")) {
            using SetRange = void (*)(void *, void *, float, float, float);
            reinterpret_cast<SetRange>(rate)(link, calls.selector("setPreferredFrameRateRange:"),
                60.0f, 120.0f, 120.0f);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                "Update link cadence pinned to 60-120Hz guest=%{public}llu",
                (unsigned long long)session.logicalPid);
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
            "UIKit update phases installed guest=%{public}llu count=%{public}u continuous=%{public}lu",
            (unsigned long long)session.logicalPid, attached, calls.callCount(link, "requiresContinuousUpdates"));
    } else {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosClock",
            "UIKit update phase attachment rejected: target=%{public}p link=%{public}p methods=%{public}d",
            target, link, int(install && enable));
    }
    calls.callObject(target, "release");
}

struct VelocityPoint { double x, y; };
using VelocitySample = void (*)(void *, void *, VelocityPoint, double);

void ObserveVelocitySample(void *receiver, void *selector, VelocityPoint point, double modelTime)
{
    auto &session = CurrentSession();
    const auto original = reinterpret_cast<VelocitySample>(session.velocitySampleOriginal);
    const auto count = session.velocitySampleCount.fetch_add(1, std::memory_order_relaxed) + 1;
    if (count <= 4 || (count & (count - 1)) == 0) {
        timespec now {};
        clock_gettime(CLOCK_MONOTONIC, &now);
        const auto hostNs = uint64_t(now.tv_sec) * 1000000000ULL + now.tv_nsec;
        uint64_t context = 0, raw[4] {};
        uint32_t phase = 0;
        const auto *guest = session.g_activeGuest;
        const bool valid = guest && !guestWorker && session.g_guestBegin &&
            !hm_guest_copy_in(guest, session.g_guestBegin + 0x66f800b8ULL,
                reinterpret_cast<uint8_t *>(&context), sizeof(context)) && context &&
            !hm_guest_copy_in(guest, context + 568, reinterpret_cast<uint8_t *>(&phase), sizeof(phase)) &&
            !hm_guest_copy_in(guest, context + 576, reinterpret_cast<uint8_t *>(raw), sizeof(raw));
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
            "Velocity clock guest=%{public}llu count=%{public}llu model=%{public}.9f hostNs=%{public}llu rawValid=%{public}d phase=%{public}u ticks=%{public}llu deadline=%{public}llu presentation=%{public}llu",
            (unsigned long long)session.logicalPid, (unsigned long long)count, modelTime,
            (unsigned long long)hostNs, int(valid), phase, (unsigned long long)raw[0],
            (unsigned long long)raw[2], (unsigned long long)raw[3]);
    }
    original(receiver, selector, point, modelTime);
}

#ifdef HM_CA_HOLD_EVENT_PROBE
using HoldAction = void (*)(void *, void *, void *);
HoldAction originalHoldAction = nullptr;

void RequestHoldFrame(void *self, void *selector, void *recognizer)
{
    auto &session = CurrentSession();
    auto *touch = session.persistentTouch;
    const auto phase = GuestSceneCalls{}.callCount(recognizer, "state");
    const bool began = phase == 1;
    if (touch) OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosHold",
        "hold action enter phase=%{public}lu", phase);
    originalHoldAction(self, selector, recognizer);
    const bool pending = HasPendingGuestTouch();
    if (touch) OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosHold",
        "hold action return phase=%{public}lu sameTouch=%{public}d pending=%{public}d",
        phase, int(session.persistentTouch == touch), int(pending));
    if (!began || !touch || session.persistentTouch != touch || guestWorker ||
            session.stopRequested.load(std::memory_order_acquire) || pending) return;
    session.sceneHoldFrameTouch = touch;
    const bool posted = hm_process_post_scene_event(session.g_activeProcess);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosHold", "hold wake posted=%{public}d", int(posted));
}

void InstallHoldEventProbe()
{
    if (originalHoldAction || !hm_guest_pac_is_stripped()) return;
    using MethodOperation = void *(*)(void *, void *);
    const auto find = reinterpret_cast<MethodOperation>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto replace = reinterpret_cast<MethodOperation>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    GuestSceneCalls calls;
    auto *cls = calls.getClass("UISwitchModernVisualElement");
    auto *sel = calls.selector("_handleLongPress:");
    auto *method = cls && find ? find(cls, sel) : nullptr;
    if (!method || !replace) return;
    originalHoldAction = reinterpret_cast<HoldAction>(hm_pac_strip_instruction(
        reinterpret_cast<uint64_t>(calls.getImplementation(cls, sel))));
    if (originalHoldAction) replace(method, reinterpret_cast<void *>(&RequestHoldFrame));
}
#endif

void InstallVelocityClockProbe()
{
    auto &session = CurrentSession();
    if (session.velocitySampleOriginal || !hm_guest_pac_is_stripped()) return;
    using MethodOperation = void *(*)(void *, void *);
    const auto find = reinterpret_cast<MethodOperation>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto replace = reinterpret_cast<MethodOperation>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!find || !replace) return;
    GuestSceneCalls calls;
    const auto cls = calls.getClass("_UIVelocityIntegrator");
    const auto selector = calls.selector("addSample:withTimestamp:");
    const auto method = cls ? find(cls, selector) : nullptr;
    if (!method) return;
    session.velocitySampleOriginal = hm_pac_strip_instruction(
        reinterpret_cast<uint64_t>(calls.getImplementation(cls, selector)));
    if (session.velocitySampleOriginal)
        replace(method, reinterpret_cast<void *>(&ObserveVelocitySample));
}

void SceneBeforeWaiting(void *, uint64_t activity, void *info)
{
    auto *session = static_cast<GuestSessionState *>(info);
    constexpr uint64_t beforeSources = 1ULL << 2;
    constexpr uint64_t beforeWaiting = 1ULL << 5;
#ifdef HM_CA_HOLD_EVENT_PROBE
    if (session && &CurrentSession() == session && !guestWorker && session->persistentTouch) {
        static thread_local unsigned counts[64] {};
        if (activity < std::size(counts)) {
            const auto count = ++counts[activity];
            if (count <= 8 || (count & (count - 1)) == 0)
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosHold",
                    "hold runloop activity=%{public}llu count=%{public}u painting=%{public}d dispatching=%{public}d",
                    (unsigned long long)activity, count, int(session->scenePainting), int(session->sceneEventDispatching));
        }
    }
#endif
    if (!session || (activity != beforeWaiting && activity != beforeSources) ||
            &CurrentSession() != session || guestWorker ||
            session->rootTid.load(std::memory_order_acquire) != uint64_t(syscall(SYS_gettid)) ||
            session->stopRequested.load(std::memory_order_acquire) || inspectingUiSnapshot ||
            session->sceneEventDispatching || session->scenePainting ||
            !session->renderer->layerTarget.frames.load(std::memory_order_acquire)) return;
    if (activity == beforeSources && !session->guestTapCompleted.load(std::memory_order_acquire)) return;
    if (activity == beforeSources) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
            "Post-input beforeSources guest=%{public}llu", (unsigned long long)session->logicalPid);
    }
    // Display-query probe: with rendersLocally, CA never queries the render
    // server for the display list on its own, so CA::Display timing stays
    // empty and the animation-progress computation divides by zero — the
    // update-cycle pump then never converges after a tap. Call QuartzCore's
    // own CASGetDisplays once (the 2026-11-20 wire-verified path): CA
    // performs the whole mach transaction internally and fills CA::Display.
    if (activity == beforeWaiting) {
        ProbeRenderServerDisplayQuery(*session);
        InstallUpdatePhaseProbe(*session);
    }
    // Preserve the one-shot post-input layout until the native update phase.
    if (activity == beforeSources && session->sceneUpdatePaintCountdown) return;
    // A queued release must reach UIKit before synchronous GPU readback.
    // Leave the frame request armed for the next pass.
    if (HasPendingGuestTouch()) return;
    const uint64_t deliveries = hm_process_timer_delivery_count(session->g_activeProcess);
    const bool timerAdvanced = deliveries != session->sceneLastTimerDelivery;
    session->sceneLastTimerDelivery = deliveries;
    // NSTimer callbacks become due on a runloop timeout wake, which the trap
    // handler flags. Consume the flag and arm a three-frame countdown so
    // timer-driven labels repaint without repainting every idle wake.
    bool runloopWake = false;
    if (session->sceneRunloopWake.exchange(false, std::memory_order_acq_rel)) {
        runloopWake = true;
        session->sceneRunloopWakeCountdown = 3;
    }
    if (session->sceneRunloopWakeCountdown) --session->sceneRunloopWakeCountdown;
    const bool activityAdvanced = timerAdvanced || (runloopWake &&
        session->sceneRunloopWakeCountdown > 0);
    if (!activityAdvanced && !session->sceneNeedsFrame.load(std::memory_order_acquire) &&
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
    if (id != 0x484d0001 || session->stopRequested.load(std::memory_order_acquire)) return;
    if (session->sceneEventDispatching) {
        session->sceneEventDeferred = true;
        return;
    }
    session->sceneEventCallbacks.fetch_add(1, std::memory_order_relaxed);
    session->sceneEventDispatching = true;
    GuestSceneCalls calls;
    if (session->sceneVisibilityTarget) {
        bool visible;
        {
            std::lock_guard<std::mutex> lock(session->surface->mutex);
            visible = session->surface->visible;
        }
        if (visible != session->scenePublishedVisible &&
                PublishGuestVisibility(calls, session->sceneVisibilityTarget, visible)) {
            session->scenePublishedVisible = visible;
        }
    }
    const bool delivered = DispatchSceneTouches(*session, calls);
    // A display-driver wake with no touch pending is a refresh tick: let the
    // timer callbacks that just became due (and any label invalidation they
    // caused) reach the screen. Same guarded path a touch uses.
    if (!delivered && !guestWorker && !session->scenePainting && !session->stopRequested.load(std::memory_order_acquire)) {
        bool visible = false;
        {
            std::lock_guard<std::mutex> lock(session->surface->mutex);
            visible = session->surface->visible && session->surface->window;
        }
        {
            static std::atomic<unsigned> refreshLogs {0};
            if (refreshLogs.fetch_add(1, std::memory_order_relaxed) < 5)
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosRefresh",
                    "refresh tick visible=%{public}d frames=%{public}llu painting=%{public}d",
                    int(visible),
                    (unsigned long long)session->renderer->layerTarget.frames.load(std::memory_order_acquire),
                    int(session->scenePainting));
        }
        if (visible && session->renderer->layerTarget.frames.load(std::memory_order_acquire)) {
            // The walk skips when nothing asked for a frame; a refresh tick is
            // exactly that ask, otherwise the paint short-circuits and the
            // label never updates.
            // The walk skip keys off the countdown as well as needsFrame, and
            // needsFrame is consumed earlier in this callback. Arm a short
            // countdown so the refresh actually paints (and keeps painting
            // for the next few ticks, covering a label that lands mid-burst).
            session->sceneNeedsFrame.store(true, std::memory_order_release);
            session->sceneUpdatePaintCountdown = 3;
            session->scenePainting = true;
            if (!calls.RefreshEstablishedWindow()) session->scenePaintFailures.fetch_add(1, std::memory_order_relaxed);
            session->scenePainting = false;
        }
    }
    session->sceneEventDispatching = false;
#ifdef HM_CA_HOLD_EVENT_PROBE
    if (auto *touch = session->sceneHoldFrameTouch;
            touch && !session->scenePainting && !inspectingUiSnapshot) {
        session->sceneHoldFrameTouch = nullptr;
        if (!delivered && session->persistentTouch == touch && !HasPendingGuestTouch()) {
            session->scenePainting = true;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosHold", "event hold sample start");
            const bool painted = calls.RefreshEstablishedWindow();
            session->scenePainting = false;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosHold", "event hold sample end ok=%{public}d", int(painted));
        }
    }
#endif
    // A nested RunLoop may already have consumed a new wake. Re-arm it
    // after the outer callback, or when another input remains in the queue.
    if (session->sceneEventDeferred || (delivered && HasPendingGuestTouch())) {
        session->sceneEventDeferred = false;
        hm_process_post_scene_event(session->g_activeProcess);
    }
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
        if (HasPendingGuestTouch() || session.sceneVisibilityTarget)
            hm_process_post_scene_event(session.g_activeProcess);
    }
    // Display refresh driver: nothing else wakes the guest runloop once its
    // timers are armed, so NSTimer callbacks (whose wait runs inside guest
    // AOT code) and CADisplayLink callbacks (which need a host-driven
    // refresh) never fire and timer-driven UI stays frozen at its first
    // frame. Post one coalesced scene event at the panel cadence while a
    // window is visible and no touch is pending; the event callback paints.
    // The driver posts about 60 times a second, and every post wakes the guest
    // main thread for a full trap storm even when it paints nothing: measured
    // 621 posts and 0 paints over ten idle seconds, which is where the idle
    // CPU burn comes from. It is opt-in while its value is unproven.
    // On by default: switching it off makes the guest die with a
    // dyld-execution-fault within about ninety seconds, so the posts keep its
    // run loop turning. The switch remains to re-measure.
    static const bool displayDriverEnabled = [] {
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-no-display-driver", "r");
        if (!file) return true;
        int value = 1; const bool parsed = std::fscanf(file, "%d", &value) == 1;
        std::fclose(file); return !(parsed ? value == 1 : true);
    }();
    if (displayDriverEnabled) {
        // Each session owns its own context and thread. A single static
        // context was shared between sessions, so starting a second guest
        // overwrote the first one's pointer and its driver began driving the
        // wrong session; the thread also never exited, so they accumulated.
        struct DriverContext {
            GuestSessionState *session;
            DriverContext *self;  // freed by the thread on exit
        };
        auto *driverContext = new DriverContext {&session, nullptr};
        driverContext->self = driverContext;
        pthread_t driver {};
        if (pthread_create(&driver, nullptr, [](void *raw) -> void * {
                auto *context = static_cast<DriverContext *>(raw);
                auto &session = *context->session;
                DriverContext *owned = context->self;
                uint64_t lastPost = 0;
                while (!session.stopRequested.load(std::memory_order_acquire)) {
                    struct timespec pause {};
                    pause.tv_sec = 0;
                    pause.tv_nsec = 16'000'000;  // ~60Hz ceiling
                    nanosleep(&pause, nullptr);
                    auto *process = session.g_activeProcess;
                    const bool ready = session.sceneEventSourceReady.load(std::memory_order_acquire);
                    const bool visible = session.surface && session.surface->visible;
                    if (!process || !ready || !visible) continue;
                    if (HasPendingGuestTouch()) continue;
                    // One post per refresh: never queue a burst behind a paint.
                    if (session.sceneDisplayDriverPosts.load(std::memory_order_relaxed) - lastPost > 2) continue;
                    if (hm_process_post_scene_event(process)) {
                        lastPost = session.sceneDisplayDriverPosts.fetch_add(1, std::memory_order_relaxed) + 1;
                    }
                }
                delete owned;
                return nullptr;
            }, driverContext) == 0) {
            pthread_detach(driver);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Display refresh driver started guest=%{public}llu",
                (unsigned long long)session.logicalPid);
        }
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
        uint64_t activities = (1ULL << 5) | (1ULL << 2);
#ifdef HM_CA_HOLD_EVENT_PROBE
        activities |= (1ULL << 1) | (1ULL << 6);
#endif
        session.sceneFrameObserver = createObserver(nullptr, activities, 1, 0, observerCallback, &context);
        if (session.sceneFrameObserver) {
            addObserver(loop, session.sceneFrameObserver, *commonModes);
            session.sceneFrameObserverReady.store(
                containsObserver(loop, session.sceneFrameObserver, *commonModes) != 0, std::memory_order_release);
        }
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Guest main event source ready guest=%{public}llu port=%{public}u",
        (unsigned long long)session.logicalPid, getPort(session.sceneEventPortObject));
    InstallVelocityClockProbe();
#ifdef HM_CA_HOLD_EVENT_PROBE
    InstallHoldEventProbe();
#endif
}
} // namespace hm::probe
#endif
