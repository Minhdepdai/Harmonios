#include "scene.h"
#include "text_editing.h"
#include "webkit_bridge.h"
#include "jsvm_bridge.h"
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

void *FindTextFirstResponder(GuestSceneCalls &calls, void *view, unsigned depth, unsigned &remaining)
{
    if (!view || depth > 40 || remaining == 0) return nullptr;
    --remaining;
    if (calls.callCount(view, "isFirstResponder") && calls.lookup(view, "insertText:") &&
            calls.lookup(view, "deleteBackward")) return view;
    void *children = calls.callObject(view, "subviews");
    const auto count = std::min<unsigned long>(calls.callCount(children, "count"), 512);
    for (unsigned long i = 0; i < count; ++i) {
        void *child = calls.callObjects(children, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
        if (void *found = FindTextFirstResponder(calls, child, depth + 1, remaining)) return found;
    }
    return nullptr;
}

bool DispatchSceneTouches(GuestSessionState &session, GuestSceneCalls &calls)
{
    if (!HasPendingGuestTouch()) return false;
    auto *window = reinterpret_cast<void *>(session.g_establishedWindow.load(std::memory_order_acquire));
    auto *application = calls.callObject(calls.getClass("UIApplication"), "sharedApplication");
    if (!window || !application) return false;
    InstallExceptionObserver();
    const auto until = std::chrono::steady_clock::now() + std::chrono::seconds(1);
    session.inputBreakpointRouteUntilNs.store(uint64_t(
        std::chrono::duration_cast<std::chrono::nanoseconds>(until.time_since_epoch()).count()),
        std::memory_order_release);
    calls.DispatchPendingTouches(window, application, session.g_activeGuest, session.g_guestBegin);
    // Avoid walking the entire UIKit/SwiftUI view hierarchy on touch Down/Move:
    // text fields focus on touch completion (when persistentTouch clears).
    const bool checkFocus = session.guestTextTarget != nullptr || session.persistentTouch == nullptr;
    if (checkFocus) {
        unsigned remaining = 2048;
        void *responder = session.guestTextTarget;
        if (responder && calls.callObject(responder, "window") != window) {
            ClearTextEditingVisuals(session, calls);
            calls.callObject(responder, "release");
            responder = session.guestTextTarget = nullptr;
            std::lock_guard<std::mutex> lock(session.guestTextMutex);
            session.guestTextEvents.clear();
            session.guestTextFocused.store(false, std::memory_order_release);
        }
        if (!responder) {
            void *winFirst = calls.callObject(window, "firstResponder");
            if (winFirst && calls.lookup(winFirst, "insertText:") && calls.lookup(winFirst, "deleteBackward")) {
                responder = winFirst;
            } else {
                responder = FindTextFirstResponder(calls, window, 0, remaining);
            }
        }
        const bool focused = responder != nullptr;
        const bool previous = session.guestTextFocused.exchange(focused, std::memory_order_acq_rel);
        if (previous != focused) {
            const char *name = responder ? calls.getClassName(calls.getObjectClass(responder)) : "none";
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
                "guest=%{public}llu textFocus=%{public}d class=%{public}s",
                (unsigned long long)session.logicalPid, int(focused), name ? name : "unknown");
        }
    }
    FlushGuestX18Audit(session);
    session.sceneNeedsFrame.store(true, std::memory_order_release);
    hm_frame_schedule_request(session.frameSchedule);
    return true;
}

bool DispatchSceneText(GuestSessionState &session, GuestSceneCalls &calls)
{
    std::deque<GuestTextEvent> events;
    {
        std::lock_guard<std::mutex> lock(session.guestTextMutex);
        events.swap(session.guestTextEvents);
    }
    if (events.empty()) return false;
    auto *window = reinterpret_cast<void *>(session.g_establishedWindow.load(std::memory_order_acquire));
    void *target = session.guestTextTarget;
    if (!target || !window || calls.callObject(target, "window") != window) return false;
    for (const auto &event : events) {
        if (event.operation == 2 || event.operation == 3) {
            void *delegate = calls.callObject(target, "delegate");
            const auto notifyDidEndEditing = [&]() {
                if (calls.lookup(target, "sendActionsForControlEvents:"))
                    calls.callObjects(target, "sendActionsForControlEvents:",
                        reinterpret_cast<void *>(1ULL << 18));
                if (delegate && calls.lookup(delegate, "textFieldDidEndEditing:reason:")) {
                    using EndWithReason = void (*)(void *, void *, void *, int64_t);
                    reinterpret_cast<EndWithReason>(calls.lookup(delegate, "textFieldDidEndEditing:reason:"))(
                        delegate, calls.selector("textFieldDidEndEditing:reason:"), target, 0);
                } else if (delegate && calls.lookup(delegate, "textFieldDidEndEditing:")) {
                    calls.callObjects(delegate, "textFieldDidEndEditing:", target);
                }
            };
            if (event.operation == 3) {
                if (delegate && calls.lookup(delegate, "textFieldShouldReturn:"))
                    calls.callObjects(delegate, "textFieldShouldReturn:", target);
                // End editing before primary action so SwiftUI clears isUserEditing
                // and applies programmatic draft updates (e.g. draft = "") from onSubmit.
                notifyDidEndEditing();
                // SwiftUI wires .onSubmit to UIControlEventPrimaryActionTriggered (1<<13),
                // while UIKit apps may observe UIControlEventEditingDidEndOnExit (1<<19).
                // Send a single matching submit bit to avoid double-firing primary actions.
                if (calls.lookup(target, "sendActionsForControlEvents:")) {
                    const auto registered = calls.callCount(target, "allControlEvents");
                    const uint64_t submitEvent = (registered & (1ULL << 13))
                        ? (1ULL << 13)
                        : ((registered & (1ULL << 19)) ? (1ULL << 19) : (1ULL << 13));
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
                        "DispatchSceneText submit guest=%{public}llu registered=0x%{public}lx sent=0x%{public}llx",
                        (unsigned long long)session.logicalPid, registered, (unsigned long long)submitEvent);
                    calls.callObjects(target, "sendActionsForControlEvents:",
                        reinterpret_cast<void *>(submitEvent));
                }
            } else {
                notifyDidEndEditing();
            }
            ClearTextEditingVisuals(session, calls);
            calls.callObject(target, "release");
            session.guestTextTarget = nullptr;
            std::lock_guard<std::mutex> lock(session.guestTextMutex);
            session.guestTextEvents.clear();
            session.guestTextFocused.store(false, std::memory_order_release);
            break;
        }
        ApplyGuestTextEdit(session, calls, window, target, event);
    }
    session.sceneNeedsFrame.store(true, std::memory_order_release);
    session.guestTapCompleted.store(true, std::memory_order_release);
    hm_frame_schedule_arm_touch(session.frameSchedule);
    return true;
}

}

namespace {

void InspectNavigationTransition(GuestSceneCalls &calls, void *controller, unsigned depth = 0)
{
    static const bool enabled = [] {
        const char *flag = std::getenv("HM_NAVIGATION_AUDIT");
        return flag && flag[0] == '1';
    }();
    if (!enabled) return;
    if (!controller || depth > 3) return;
    const char *name = calls.getClassName(calls.getObjectClass(controller));
    const auto children = calls.callObject(controller, "childViewControllers");
    const auto count = std::min<size_t>(calls.callCount(children, "count"), 16);
    if (name && std::strstr(name, "Navigation")) {
        const auto top = calls.callObject(controller, "topViewController");
        const auto visible = calls.callObject(controller, "visibleViewController");
        const auto view = calls.callObject(top, "view");
        const auto stack = calls.callObject(controller, "viewControllers");
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosNavigation",
            "controller=%{public}s stack=%{public}lu top=%{public}p visible=%{public}p window=%{public}p transition=%{public}p children=%{public}lu",
            name, (unsigned long)calls.callCount(stack, "count"), top, visible,
            calls.callObject(view, "window"), calls.callObject(controller, "transitionCoordinator"),
            (unsigned long)count);
        if (top) {
            using Edges = struct { double top, left, bottom, right; };
            using ReadEdges = Edges (*)(void *, void *);
            for (const auto entry : {std::pair<void *, const char *>{controller, "navigation"},
                    {top, "top"}, {view, "topView"}, {calls.callObject(view, "superview"), "wrapper"}}) {
                const auto imp = calls.lookup(entry.first, "safeAreaInsets");
                const auto safe = imp ? reinterpret_cast<ReadEdges>(imp)(entry.first,
                    calls.selector("safeAreaInsets")) : Edges{};
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosNavigation",
                    "safeArea object=%{public}s value=%{public}f,%{public}f,%{public}f,%{public}f",
                    entry.second, safe.top, safe.left, safe.bottom, safe.right);
            }
            auto *navigation = calls.callObject(controller, "view");
            auto *subviews = calls.callObject(navigation, "subviews");
            const auto views = std::min<size_t>(calls.callCount(subviews, "count"), 8);
            for (size_t i = 0; i < views; ++i) {
                auto *child = calls.callObjects(subviews, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                const auto imp = calls.lookup(child, "frame");
                struct Rect { double x, y, width, height; };
                const auto frame = imp ? reinterpret_cast<Rect (*)(void *, void *)>(imp)(child, calls.selector("frame")) : Rect{};
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosNavigation",
                    "subview=%{public}s frame=%{public}.1f,%{public}.1f %{public}.1fx%{public}.1f window=%{public}p",
                    calls.getClassName(calls.getObjectClass(child)), frame.x, frame.y,
                    frame.width, frame.height, calls.callObject(child, "window"));
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosNavigation",
                "navigationView=%{public}p window=%{public}p topParent=%{public}p",
                navigation, calls.callObject(navigation, "window"),
                calls.callObject(calls.callObject(top, "view"), "superview"));
            auto *current = calls.callObject(calls.callObject(top, "view"), "superview");
            for (unsigned i = 0; current && i < 8; ++i) {
                auto *next = calls.callObject(current, "superview");
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosNavigation",
                    "topAncestor=%{public}d class=%{public}s window=%{public}p next=%{public}p",
                    i, calls.getClassName(calls.getObjectClass(current)), calls.callObject(current, "window"), next);
                if (!std::strcmp(calls.getClassName(calls.getObjectClass(current)),
                        "UIViewControllerWrapperView")) {
                    auto *content = calls.callObject(current, "contentView");
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosNavigation",
                        "wrapper content=%{public}p class=%{public}s parent=%{public}p nextResponder=%{public}p controller=%{public}s",
                        content, calls.getClassName(calls.getObjectClass(content)),
                        calls.callObject(content, "superview"), calls.callObject(current, "nextResponder"),
                        calls.getClassName(calls.getObjectClass(calls.callObject(content, "_viewControllerForAncestor"))));
                }
                current = next;
            }
            auto *items = calls.callObject(controller, "navigationBar");
            auto *barItems = calls.callObject(items, "items");
            const auto barCount = calls.callCount(barItems, "count");
            auto *item = barCount ? calls.callObject(barItems, "lastObject") : nullptr;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosNavigation",
                "navigationItems=%{public}lu hidesBack=%{public}lu backItem=%{public}p left=%{public}p",
                barCount, calls.callCount(item, "hidesBackButton"),
                calls.callObject(item, "backBarButtonItem"), calls.callObject(item, "leftBarButtonItem"));
            for (unsigned long index = 0; index < barCount; ++index) {
                auto *barItem = calls.callObjects(barItems, "objectAtIndexedSubscript:",
                    reinterpret_cast<void *>(index));
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosNavigation",
                    "barItem=%{public}lu title=%{public}s back=%{public}p left=%{public}p hidesBack=%{public}lu",
                    index, reinterpret_cast<const char *>(calls.callObject(calls.callObject(barItem, "title"), "UTF8String")),
                    calls.callObject(barItem, "backBarButtonItem"), calls.callObject(barItem, "leftBarButtonItem"),
                    calls.callCount(barItem, "hidesBackButton"));
            }
            auto *from = calls.callObject(controller, "viewControllers");
            const auto stackCount = calls.callCount(from, "count");
            for (unsigned long index = 0; index < stackCount && index < 8; ++index) {
                auto *child = calls.callObjects(from, "objectAtIndexedSubscript:", reinterpret_cast<void *>(index));
                auto *childView = calls.callObject(child, "view");
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosNavigation",
                    "stackController=%{public}lu object=%{public}p parent=%{public}p navigation=%{public}p view=%{public}p window=%{public}p loaded=%{public}lu appearing=%{public}lu disappearing=%{public}lu",
                    index, child, calls.callObject(child, "parentViewController"),
                    calls.callObject(child, "navigationController"), childView,
                    calls.callObject(childView, "window"), calls.callCount(child, "isViewLoaded"),
                    calls.callCount(child, "_isAppearing"), calls.callCount(child, "_isDisappearing"));
                auto *viewParent = calls.callObject(childView, "superview");
                auto *content = calls.callObject(viewParent, "contentView");
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosNavigation",
                    "stackDetail=%{public}lu viewParent=%{public}p parentWindow=%{public}p eventWindow=%{public}p content=%{public}p contentClass=%{public}s",
                    index, viewParent, calls.callObject(viewParent, "window"),
                    calls.callObject(viewParent, "_eventReceivingWindow"), content,
                    calls.getClassName(calls.getObjectClass(content)));
            }
        }
    }
    for (size_t i = 0; i < count; ++i) {
        InspectNavigationTransition(calls,
            calls.callObjects(children, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i)), depth + 1);
    }
}

} // namespace

void ReapplyGuestSafeArea(GuestSceneCalls &calls, void *controller)
{
    if (!controller) return;
    auto &session = CurrentSession();
    const auto setter = calls.lookup(controller, "setAdditionalSafeAreaInsets:");
    if (!setter) return;
    const double safeTop = session.g_safeTop.load(std::memory_order_acquire);
    const double safeLeft = session.g_safeLeft.load(std::memory_order_acquire);
    const double safeBottom = session.g_safeBottom.load(std::memory_order_acquire);
    const double safeRight = session.g_safeRight.load(std::memory_order_acquire);
    struct Insets { double top, left, bottom, right; };
    Insets winSafe {};
    void *win = nullptr;
    if (void *view = calls.callObject(controller, "viewIfLoaded")) win = calls.callObject(view, "window");
    if (!win) win = reinterpret_cast<void *>(session.g_establishedWindow.load(std::memory_order_acquire));
    if (win && calls.lookup(win, "safeAreaInsets")) {
        using GetInsets = Insets (*)(void *, void *);
        winSafe = reinterpret_cast<GetInsets>(calls.lookup(win, "safeAreaInsets"))(win, calls.selector("safeAreaInsets"));
    }
    const double addTop = std::max(0.0, safeTop - winSafe.top);
    const double addLeft = std::max(0.0, safeLeft - winSafe.left);
    const double addBottom = std::max(0.0, safeBottom - winSafe.bottom);
    const double addRight = std::max(0.0, safeRight - winSafe.right);
    using SetInsets = void (*)(void *, void *, double, double, double, double);
    reinterpret_cast<SetInsets>(setter)(controller, calls.selector("setAdditionalSafeAreaInsets:"),
        addTop, addLeft, addBottom, addRight);
}

void PrepareNavigationObservation(GuestSceneCalls &calls, void *window)
{
    InspectNavigationTransition(calls, calls.callObject(window, "rootViewController"));
}

namespace {

template <unsigned Phase>
void ObserveUpdatePhase(void *, void *, void *, void *)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (guestWorker || session.rootTid.load(std::memory_order_acquire) != uint64_t(syscall(SYS_gettid))) return;
    const uint64_t count = ++session.sceneUpdatePhaseHits[Phase];
    if (count <= 8 || (count & (count - 1)) == 0 || session.guestTapCompleted.load(std::memory_order_acquire)) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
            "UIKit update phase guest=%{public}llu phase=%{public}u count=%{public}llu snapshot=%{public}d paints=%{public}llu",
            (unsigned long long)session.logicalPid, Phase, (unsigned long long)count,
            int(inspectingUiSnapshot), (unsigned long long)session.scenePaints.load(std::memory_order_relaxed));
    }
    if constexpr (Phase == 0) {
        timespec phaseTs {};
        if (clock_gettime(CLOCK_MONOTONIC, &phaseTs) == 0) {
            session.lastUpdatePhase2Ns.store(
                uint64_t(phaseTs.tv_sec) * 1000000000ULL + phaseTs.tv_nsec,
                std::memory_order_relaxed);
        }
        if (inspectingUiSnapshot || session.sceneEventDispatching || session.scenePainting ||
            session.stopRequested.load(std::memory_order_acquire)) return;
        {
            GuestSceneCalls calls;
            DispatchWebViewEvents(session, calls);
        }
        if (HasPendingGuestTouch()) {
            session.sceneEventDispatching = true;
            GuestSceneCalls calls;
            const bool delivered = DispatchSceneTouches(session, calls);
            session.sceneEventDispatching = false;
            static std::atomic<unsigned> dispatchLogs {0};
            if (delivered && dispatchLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosClock",
                    "UIKit update phase0 dispatched pending input guest=%{public}llu",
                    (unsigned long long)session.logicalPid);
            }
        }
        return;
    }
    if constexpr (Phase == 2) {
        if (inspectingUiSnapshot || session.sceneEventDispatching || session.scenePainting ||
            session.stopRequested.load(std::memory_order_acquire)) return;
        // If another phase-transition touch is queued (e.g. a tap UP after DOWN),
        // defer painting to the next VSync so Phase 0 delivers it inside UIKit's
        // update cycle before we render.
        if (HasPendingGuestTouch()) return;
        const auto remaining = hm_frame_schedule_advance_update(session.frameSchedule);
        if (remaining < 0 && !session.sceneNeedsFrame.load(std::memory_order_acquire)) return;
        session.sceneNeedsFrame.store(false, std::memory_order_release);
        // Paint at EVERY update while the countdown runs: the toggle
        // transition animates for ~0.3s and the user-facing frame rate is
        // the update cadence. Idle (countdown 0) paints nothing,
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
    constexpr const char *phaseNames[] = {"afterEventDispatch", "afterCATransactionCommit", "afterUpdateComplete"};
    constexpr const char *methods[] = {"hmAfterEventDispatch:info:", "hmAfterCommit:info:", "hmAfterUpdate:info:"};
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
            if (!phase && i == 0) {
                phase = calls.callObject(phaseClass, "beforeCATransactionCommit");
            }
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
    GuestX18Guard x18Guard;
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

using DisplayLinkCreateFn = void *(*)(void *, void *, void *, void *, void *, bool);

void *GuardDisplayLinkCreate(void *self, void *selector, void *display, void *target, void *targetSel, bool skipsOverrides)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (!display) {
        GuestSceneCalls calls;
        void *caDisplayClass = calls.getClass("CADisplay");
        display = caDisplayClass ? calls.callObject(caDisplayClass, "mainDisplay") : nullptr;
        static std::atomic<unsigned> nilLogs {0};
        if (nilLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
            const char *targetCls = target ? calls.getClassName(calls.getObjectClass(target)) : "nil";
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
                "CADisplayLink nil display fallback -> mainDisplay=%{public}p target=%{public}s",
                display, targetCls ? targetCls : "unknown");
        }
    }
    const auto original = reinterpret_cast<DisplayLinkCreateFn>(session.displayLinkCreateOriginal);
    if (!original || !display) return nullptr;
    return original(self, selector, display, target, targetSel, skipsOverrides);
}

void InstallDisplayLinkGuard()
{
    auto &session = CurrentSession();
    if (session.displayLinkCreateOriginal || !hm_guest_pac_is_stripped()) return;
    using MethodOperation = void *(*)(void *, void *);
    const auto find = reinterpret_cast<MethodOperation>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto replace = reinterpret_cast<MethodOperation>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    if (!find || !replace) return;
    GuestSceneCalls calls;
    void *cls = calls.getClass("CADisplayLink");
    void *meta = cls ? calls.getObjectClass(cls) : nullptr;
    void *selector = calls.selector("_displayLinkWithDisplay:target:selector:skipsOverrides:");
    void *method = meta && selector ? find(meta, selector) : nullptr;
    if (!method) return;
    session.displayLinkCreateOriginal = hm_pac_strip_instruction(
        reinterpret_cast<uint64_t>(calls.getImplementation(meta, selector)));
    if (session.displayLinkCreateOriginal) {
        replace(method, reinterpret_cast<void *>(&GuardDisplayLinkCreate));
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
            "Installed CADisplayLink nil-display guard orig=0x%{public}llx",
            (unsigned long long)session.displayLinkCreateOriginal);
    }
}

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
    GuestX18Guard x18Guard;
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
    if (activity == beforeSources && hm_frame_schedule_remaining(session->frameSchedule)) return;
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
    // The display driver wakes the guest on a fixed tick precisely so a frame
    // can be drawn; without counting its post as activity, ninety-seven percent
    // of those wakes were dropped by the check below (three paints per hundred
    // and twenty-three posts) and a tap took seconds to animate. Comparing the
    // counter rather than setting a flag keeps a redundant wake from painting
    // the same picture twice.
    const uint64_t driverPosts = session->sceneDisplayDriverPosts.load(std::memory_order_relaxed);
    const bool driverAdvanced = driverPosts != session->sceneLastDriverPost;
    session->sceneLastDriverPost = driverPosts;
    const bool scheduleActive = hm_frame_schedule_remaining(session->frameSchedule) > 0;
    const bool activityAdvanced = timerAdvanced || (driverAdvanced && scheduleActive) || (runloopWake &&
        session->sceneRunloopWakeCountdown > 0);
    // Experiment: the gate admits about one callback in ten. Removing it answers
    // whether the remaining callbacks are being refused while the guest actually
    // wants a frame, or whether they genuinely have nothing to draw.
    static const bool gateBypass = [] {
        FILE *file = std::fopen("/data/storage/el2/base/files/harmonios-gate-bypass", "r");
        if (!file) return false;
        int value = 0; const bool parsed = std::fscanf(file, "%d", &value) == 1;
        std::fclose(file); return parsed && value == 1;
    }();
    if (!gateBypass && !activityAdvanced && !session->sceneNeedsFrame.load(std::memory_order_acquire) &&
            !session->guestSurfaceGeometryChanged.load(std::memory_order_acquire) &&
            !session->guestSurfaceNeedsPresent.load(std::memory_order_acquire)) return;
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
    GuestX18Guard x18Guard;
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
    if (session->guestSafeAreaDirty.exchange(false, std::memory_order_acq_rel)) {
        auto *window = reinterpret_cast<void *>(session->g_establishedWindow.load(std::memory_order_acquire));
        if (window) {
            ReapplyGuestSafeArea(calls, calls.callObject(window, "rootViewController"));
            session->sceneNeedsFrame.store(true, std::memory_order_release);
            hm_frame_schedule_request(session->frameSchedule);
        } else {
            session->guestSafeAreaDirty.store(true, std::memory_order_release);
        }
    }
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
    // Prefer delivering touches inside UIKit's update cycle (ObserveUpdatePhase<2>)
    // whenever UIUpdateLink is actively ticking. Dispatching a touch release outside
    // UIUpdateLink causes SwiftUI to flush UpdateGroup.end() in CFRunLoop beforeWaiting
    // without scheduling UIKit's deferred preference/title update pass for offscreen
    // NavigationStack children (e.g. multi-push path.append(contentsOf: [1, 2, 3])).
    bool deferTouchToUpdateLink = false;
    if (HasPendingGuestTouch()) {
        const uint64_t lastPhase2Ns = session->lastUpdatePhase2Ns.load(std::memory_order_relaxed);
        if (lastPhase2Ns != 0) {
            timespec nowTs {};
            if (clock_gettime(CLOCK_MONOTONIC, &nowTs) == 0) {
                const uint64_t nowNs = uint64_t(nowTs.tv_sec) * 1000000000ULL + nowTs.tv_nsec;
                deferTouchToUpdateLink = nowNs >= lastPhase2Ns && (nowNs - lastPhase2Ns) < 50000000ULL;
            }
        }
    }
    const bool deliveredTouch = deferTouchToUpdateLink ? false : DispatchSceneTouches(*session, calls);
    const bool deliveredWeb = DispatchWebViewEvents(*session, calls);
    const bool delivered = DispatchSceneText(*session, calls) || deliveredWeb || deliveredTouch;
    // A display-driver wake with no touch pending is a refresh tick: let the
    // timer callbacks that just became due (and any label invalidation they
    // caused) reach the screen. Same guarded path a touch uses.
    if (!delivered && !HasPendingGuestTouch() && !guestWorker && !session->scenePainting && !session->stopRequested.load(std::memory_order_acquire)) {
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
            const uint64_t deliveries = hm_process_timer_delivery_count(session->g_activeProcess);
            const bool timerAdvanced = deliveries != session->sceneLastTimerDelivery;
            if (timerAdvanced) {
                session->sceneLastTimerDelivery = deliveries;
                session->sceneNeedsFrame.store(true, std::memory_order_release);
                hm_frame_schedule_arm_settle(session->frameSchedule);
            }
            static thread_local uint32_t idleTicks = 0;
            const bool scheduleActive = hm_frame_schedule_remaining(session->frameSchedule) > 0;
            const bool needsFrame = session->sceneNeedsFrame.load(std::memory_order_acquire) ||
                session->guestSurfaceGeometryChanged.load(std::memory_order_acquire) ||
                session->guestSurfaceNeedsPresent.load(std::memory_order_acquire);
            const bool bootWarmup = session->scenePaints.load(std::memory_order_relaxed) < 16;
            const bool periodicAsyncCheck = (!scheduleActive && !needsFrame && (++idleTicks >= 20));
            if (periodicAsyncCheck) {
                idleTicks = 0;
                hm_frame_schedule_request(session->frameSchedule);
            } else if (scheduleActive || needsFrame || timerAdvanced) {
                idleTicks = 0;
            }
            if (timerAdvanced || scheduleActive || needsFrame || bootWarmup || periodicAsyncCheck) {
                bool recentlyPaintedByUpdateLink = false;
                if (!needsFrame && !bootWarmup && session->sceneUpdatePhaseHits[2] > 0) {
                    timespec nowTs {};
                    if (clock_gettime(CLOCK_MONOTONIC, &nowTs) == 0) {
                        const uint64_t nowNs = uint64_t(nowTs.tv_sec) * 1000000000ULL + nowTs.tv_nsec;
                        const uint64_t lastNs = session->lastPaintEndNs.load(std::memory_order_relaxed);
                        recentlyPaintedByUpdateLink = lastNs != 0 && nowNs > lastNs && (nowNs - lastNs) < 10000000ULL;
                    }
                }
                if (!recentlyPaintedByUpdateLink) {
                    session->sceneNeedsFrame.store(false, std::memory_order_release);
                    session->scenePainting = true;
                    if (!calls.RefreshEstablishedWindow()) session->scenePaintFailures.fetch_add(1, std::memory_order_relaxed);
                    session->scenePainting = false;
                }
            }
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
    StartSamplerWatchdog();
    const pid_t selfTid = static_cast<pid_t>(syscall(SYS_gettid));
    if (gSamplerTid.exchange(selfTid, std::memory_order_acq_rel) != selfTid) {
        gSamplerFirstFramePresented.store(false, std::memory_order_release);
        MarkSamplerProgress();
    }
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
        std::lock_guard<std::mutex> lock(session.sceneEventMutex);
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
    {
        struct DriverContext {
            GuestSessionState *session;
        };
        static DriverContext driverContext {};
        driverContext.session = &session;
        pthread_t driver {};
        if (pthread_create(&driver, nullptr, [](void *raw) -> void * {
                auto *context = static_cast<DriverContext *>(raw);
                auto &session = *context->session;
                uint64_t lastPost = 0;
                bool armed = false;
                while (!session.stopRequested.load(std::memory_order_acquire)) {
                    struct timespec pause {};
                    pause.tv_sec = 0;
                    // Run up to ~120Hz while a touch/animation countdown is active,
                    // and relax to ~60Hz while idle to preserve battery.
                    const bool activeAnimation = session.frameSchedule &&
                        hm_frame_schedule_remaining(session.frameSchedule) > 0;
                    pause.tv_nsec = activeAnimation ? 8'000'000 : 16'000'000;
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
                        if (!armed) {
                            armed = true;
                        }
                    }
                }
                return nullptr;
            }, &driverContext) == 0) {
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
    InstallDisplayLinkGuard();
#ifdef HM_CA_HOLD_EVENT_PROBE
    InstallHoldEventProbe();
#endif
}
} // namespace hm::probe
#endif
