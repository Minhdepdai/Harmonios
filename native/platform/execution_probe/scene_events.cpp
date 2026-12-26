#include "scene.h"
#include "text_editing.h"
#include "webkit_bridge.h"
#include "kits/document_picker/document_picker_kit.h"
#include "kits/share/share_kit.h"
#include "kits/network/urlsession_kit.h"
#include "kits/foundation/foundation_kit.h"
#include "kits/audio/audio_kit.h"
#include "kits/opengles/opengles_kit.h"
#include "jsvm_bridge.h"
#include "ca_renderer_state.h"
#include "harmony_surface_state.h"
#include "ca_layer_renderer.h"
#include <ctime>
#include <sys/syscall.h>

extern "C" void hm_vpm_pin_perf_cores(int tid);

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
    uint64_t getPortAddr = GuestObjcRuntimeSymbol("_CARenderServerGetServerPort");
    uint64_t getDisplaysAddr = GuestObjcRuntimeSymbol("_CASGetDisplays");
    const auto base = session.g_guestBegin;
    const auto *guest = session.g_activeGuest;
    static constexpr uint8_t kRef270CacheUuid[16] = {
        0x55, 0xc7, 0x2a, 0x0a, 0x0b, 0xfa, 0x3c, 0xd1,
        0xb1, 0x8c, 0xa8, 0x3f, 0xf3, 0x41, 0x1a, 0xc3
    };
    const bool isRef270 = guest && std::memcmp(guest->base + 88, kRef270CacheUuid, 16) == 0;
    if (isRef270) {
        if (!getPortAddr && base) getPortAddr = base + 0x43ff1e0ULL;
        if (!getDisplaysAddr && base) getDisplaysAddr = base + 0x441232cULL;
    }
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

void SyncGuestFirstResponderFocus(GuestSessionState &session, GuestSceneCalls &calls, void *window)
{
    if (!window) return;
    void *winFirst = calls.callObject(window, "firstResponder");
    void *responder = nullptr;
    if (winFirst && calls.lookup(winFirst, "insertText:") && calls.lookup(winFirst, "deleteBackward")) {
        responder = winFirst;
    } else {
        unsigned remaining = 2048;
        responder = FindTextFirstResponder(calls, window, 0, remaining);
    }

    if (session.dismissedTextTarget) {
        if (!responder) {
            session.dismissedTextTarget = nullptr;
        } else if (responder != session.dismissedTextTarget) {
            session.dismissedTextTarget = nullptr;
        } else {
            responder = nullptr;
        }
    }

    if (session.guestTextTarget) {
        const bool wrongWindow = calls.callObject(session.guestTextTarget, "window") != window;
        const bool resigned = session.guestTextTargetFromFirstResponder &&
            !calls.callCount(session.guestTextTarget, "isFirstResponder");
        const bool switched = responder != nullptr && responder != session.guestTextTarget;
        if (wrongWindow || resigned || switched) {
            ClearTextEditingVisuals(session, calls);
            calls.callObject(session.guestTextTarget, "release");
            session.guestTextTarget = nullptr;
            session.guestTextTargetFromFirstResponder = false;
            if (!switched) {
                std::lock_guard<std::mutex> lock(session.guestTextMutex);
                session.guestTextEvents.clear();
            }
        }
    }

    if (!session.guestTextTarget && responder) {
        EnsureDummyInputView(session, calls, responder);
        calls.callObject(responder, "retain");
        session.guestTextTarget = responder;
        session.guestTextTargetFromFirstResponder = true;
        void *t = calls.lookup(responder, "text") ? calls.callObject(responder, "text") : nullptr;
        const uint64_t len = t ? calls.callCount(t, "length") : 0;
        session.textCursorOffset = len;
        session.textSelectStart = len;
        session.textSelectEnd = len;
    }

    const bool focused = session.guestTextTarget != nullptr;
    const bool previous = session.guestTextFocused.exchange(focused, std::memory_order_acq_rel);
    if (previous != focused) {
        void *active = session.guestTextTarget;
        const char *name = active ? calls.getClassName(calls.getObjectClass(active)) : "none";
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosInput",
            "guest=%{public}llu textFocus=%{public}d class=%{public}s fromFR=%{public}d",
            (unsigned long long)session.logicalPid, int(focused), name ? name : "unknown",
            int(session.guestTextTargetFromFirstResponder));
        PostHostKeyboardNotification(session, calls, window, focused);
    }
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
    session.dismissedTextTarget = nullptr;
    // Avoid walking the entire UIKit/SwiftUI view hierarchy on touch Down/Move:
    // text fields focus on touch completion (when persistentTouch clears).
    const bool checkFocus = session.guestTextTarget != nullptr || session.persistentTouch == nullptr;
    if (checkFocus) {
        SyncGuestFirstResponderFocus(session, calls, window);
    }
    FlushGuestX18Audit(session);
    session.sceneNeedsFrame.store(true, std::memory_order_release);
    hm_frame_schedule_request(session.frameSchedule);
    return true;
}

bool DispatchSceneText(GuestSessionState &session, GuestSceneCalls &calls)
{
    auto *window = reinterpret_cast<void *>(session.g_establishedWindow.load(std::memory_order_acquire));
    std::deque<GuestTextEvent> events;
    {
        std::lock_guard<std::mutex> lock(session.guestTextMutex);
        events.swap(session.guestTextEvents);
    }
    if (events.empty()) {
        // Periodically poll firstResponder so games that attach/detach IME
        // asynchronously inside CADisplayLink (e.g. Cocos2d-x EAGLView) open
        // and close the HarmonyOS keyboard reliably.
        static thread_local std::chrono::steady_clock::time_point lastFocusPoll {};
        const auto now = std::chrono::steady_clock::now();
        if (window && (now - lastFocusPoll) >= std::chrono::milliseconds(80)) {
            lastFocusPoll = now;
            SyncGuestFirstResponderFocus(session, calls, window);
        }
        return false;
    }
    if (window) {
        SyncGuestFirstResponderFocus(session, calls, window);
    }
    void *target = session.guestTextTarget;
    if (!target || !window || calls.callObject(target, "window") != window) return false;
    for (const auto &event : events) {
        if (event.operation == 2 || event.operation == 3) {
            void *delegate = calls.callObject(target, "delegate");
            const auto notifyDidEndEditing = [&]() {
                NotifyTextTargetDidEndEditing(session, calls, target);
            };
            if (event.operation == 3) {
                NotifySearchBarButtonIfApplicable(calls, target, /*isCancel=*/false);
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
                } else if (calls.lookup(target, "insertText:")) {
                    // Custom UIKeyInput views (e.g. Cocos2d-x EAGLView) expect "\n"
                    // via insertText: to commit and close IME.
                    void *nl = calls.callObjects(calls.getClass("NSString"), "stringWithUTF8String:",
                        const_cast<char *>("\n"));
                    if (nl) calls.callObjects(target, "insertText:", nl);
                }
            } else {
                if (event.text == "cancel") {
                    NotifySearchBarButtonIfApplicable(calls, target, /*isCancel=*/true);
                }
                notifyDidEndEditing();
            }
            if (calls.callCount(target, "isFirstResponder")) {
                calls.callObject(target, "resignFirstResponder");
            }
            if (calls.callCount(target, "isFirstResponder") && calls.lookup(window, "endEditing:")) {
                calls.callObjects(window, "endEditing:", reinterpret_cast<void *>(1));
            }
            session.dismissedTextTarget = calls.callCount(target, "isFirstResponder") ? target : nullptr;
            ClearTextEditingVisuals(session, calls);
            calls.callObject(target, "release");
            session.guestTextTarget = nullptr;
            session.guestTextTargetFromFirstResponder = false;
            {
                std::lock_guard<std::mutex> lock(session.guestTextMutex);
                session.guestTextEvents.clear();
                session.guestTextFocused.store(false, std::memory_order_release);
            }
            PostHostKeyboardNotification(session, calls, window, false);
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

void PumpStandaloneBackgroundTasks();

namespace {

bool HasPendingPhaseTransitionTouch(GuestSessionState &session)
{
    GuestTouchEvent pending {};
    return session.guestTouchQueue &&
        hm_touch_queue_front(session.guestTouchQueue, &pending) &&
        pending.type != 2;
}

void TickGuestDisplayLinks(GuestSessionState &session, GuestSceneCalls &calls);

struct PendingSceneIncomingUrl {
    uint64_t handle = 0;
    std::string url;
    uint32_t retries = 0;
};

std::mutex gPendingSceneUrlsMutex;
std::deque<PendingSceneIncomingUrl> gPendingSceneUrls;
std::atomic<uint32_t> gPendingSceneUrlCount {0};

bool IsUniversalLinkUrl(const std::string &url)
{
    if (url.size() < 8) return false;
    auto eqPrefix = [&](const char *prefix, size_t len) -> bool {
        if (url.size() < len) return false;
        for (size_t i = 0; i < len; ++i) {
            const char c = url[i];
            const char lc = (c >= 'A' && c <= 'Z') ? static_cast<char>(c - 'A' + 'a') : c;
            if (lc != prefix[i]) return false;
        }
        return true;
    };
    return eqPrefix("https://", 8) || eqPrefix("http://", 7);
}

bool SceneObjectRespondsTo(GuestSceneCalls &calls, void *obj, const char *selName)
{
    if (!obj || !selName) return false;
    void *imp = calls.lookup(obj, "respondsToSelector:");
    if (!imp) return false;
    using RespondsFn = bool (*)(void *, void *, void *);
    SyncCurrentGuestX18();
    return reinterpret_cast<RespondsFn>(imp)(obj, calls.selector("respondsToSelector:"), calls.selector(selName));
}

bool DispatchSingleIncomingUrlToScene(GuestSessionState &session, GuestSceneCalls &calls, const std::string &urlStr)
{
    if (urlStr.empty()) return true;
    void *window = reinterpret_cast<void *>(session.g_establishedWindow.load(std::memory_order_acquire));
    void *uiAppCls = calls.getClass("UIApplication");
    void *nsUrlCls = calls.getClass("NSURL");
    void *nsStrCls = calls.getClass("NSString");
    if (!window || !uiAppCls || !nsUrlCls || !nsStrCls) return false;
    void *app = calls.callObject(uiAppCls, "sharedApplication");
    if (!app) return false;

    void *nsUrl = nullptr;
    if (urlStr.rfind("file://", 0) == 0) {
        std::string path = urlStr.substr(7);
        void *nsPath = calls.callObjects(nsStrCls, "stringWithUTF8String:", const_cast<char *>(path.c_str()));
        if (nsPath) nsUrl = calls.callObjects(nsUrlCls, "fileURLWithPath:", nsPath);
    } else {
        void *nsStr = calls.callObjects(nsStrCls, "stringWithUTF8String:", const_cast<char *>(urlStr.c_str()));
        if (nsStr) nsUrl = calls.callObjects(nsUrlCls, "URLWithString:", nsStr);
    }
    if (!nsUrl) return true;

    // Collect unique UIScene instances (preferring window.windowScene, plus UIApplication.connectedScenes).
    std::vector<void *> scenes;
    if (void *winScene = calls.callObject(window, "windowScene")) {
        scenes.push_back(winScene);
    }
    if (void *connected = calls.lookup(app, "connectedScenes") ? calls.callObject(app, "connectedScenes") : nullptr) {
        if (void *arr = calls.lookup(connected, "allObjects") ? calls.callObject(connected, "allObjects") : nullptr) {
            const unsigned long count = std::min<unsigned long>(calls.callCount(arr, "count"), 16);
            for (unsigned long i = 0; i < count; ++i) {
                void *sc = calls.callObjects(arr, "objectAtIndex:", reinterpret_cast<void *>(i));
                if (sc && std::find(scenes.begin(), scenes.end(), sc) == scenes.end()) {
                    scenes.push_back(sc);
                }
            }
        }
    }

    bool delivered = false;
    const bool universalLink = IsUniversalLinkUrl(urlStr);

    // 1. Universal Links (https:// / http://): dispatch NSUserActivityTypeBrowsingWeb via
    //    UISceneDelegate scene:continueUserActivity: (and UIApplicationDelegate fallback).
    if (universalLink) {
        void *uaCls = calls.getClass("NSUserActivity");
        void *actType = calls.callObjects(nsStrCls, "stringWithUTF8String:",
            const_cast<char *>("NSUserActivityTypeBrowsingWeb"));
        void *userActivity = nullptr;
        if (uaCls && actType) {
            void *allocUa = calls.callObject(uaCls, "alloc");
            if (allocUa && calls.lookup(allocUa, "initWithActivityType:")) {
                userActivity = calls.callObjects(allocUa, "initWithActivityType:", actType);
            }
        }
        if (userActivity) {
            if (calls.lookup(userActivity, "setWebpageURL:")) {
                calls.callObjects(userActivity, "setWebpageURL:", nsUrl);
            }
            for (void *scene : scenes) {
                void *sceneDel = calls.lookup(scene, "delegate") ? calls.callObject(scene, "delegate") : nullptr;
                if (sceneDel && SceneObjectRespondsTo(calls, sceneDel, "scene:continueUserActivity:")) {
                    calls.callObjects(sceneDel, "scene:continueUserActivity:", scene, userActivity);
                    delivered = true;
                }
            }
            if (!delivered) {
                void *appDel = calls.callObject(app, "delegate");
                if (appDel && SceneObjectRespondsTo(calls, appDel, "application:continueUserActivity:restorationHandler:")) {
                    using ContinueFn = bool (*)(void *, void *, void *, void *, void *);
                    if (void *imp = calls.lookup(appDel, "application:continueUserActivity:restorationHandler:")) {
                        SyncCurrentGuestX18();
                        reinterpret_cast<ContinueFn>(imp)(
                            appDel,
                            calls.selector("application:continueUserActivity:restorationHandler:"),
                            app, userActivity, nullptr);
                        delivered = true;
                    }
                }
            }
            calls.callObject(userActivity, "release");
        }
    }

    // 2. Custom-scheme deep links (or Universal Link fallback when app only implements openURLContexts):
    //    dispatch UISceneDelegate scene:openURLContexts: with UIOpenURLContext + UISceneOpenURLOptions.
    if (!delivered) {
        void *ctxCls = calls.getClass("UIOpenURLContext");
        void *optsCls = calls.getClass("UISceneOpenURLOptions");
        void *setCls = calls.getClass("NSSet");
        if (ctxCls && setCls && !scenes.empty()) {
            void *opts = nullptr;
            if (optsCls) {
                opts = calls.callObject(optsCls, "alloc");
                if (opts) opts = calls.callObject(opts, "init");
            }
            void *ctx = calls.callObject(ctxCls, "alloc");
            if (ctx && calls.lookup(ctx, "_initWithURL:options:")) {
                ctx = calls.callObjects(ctx, "_initWithURL:options:", nsUrl, opts);
            } else if (ctx && calls.lookup(ctx, "initWithURL:options:")) {
                ctx = calls.callObjects(ctx, "initWithURL:options:", nsUrl, opts);
            } else if (ctx) {
                ctx = calls.callObject(ctx, "init");
            }
            if (opts) calls.callObject(opts, "release");
            if (ctx) {
                void *ctxSet = calls.callObjects(setCls, "setWithObject:", ctx);
                if (ctxSet) {
                    for (void *scene : scenes) {
                        void *sceneDel = calls.lookup(scene, "delegate") ? calls.callObject(scene, "delegate") : nullptr;
                        if (sceneDel && SceneObjectRespondsTo(calls, sceneDel, "scene:openURLContexts:")) {
                            calls.callObjects(sceneDel, "scene:openURLContexts:", scene, ctxSet);
                            delivered = true;
                        }
                    }
                }
                calls.callObject(ctx, "release");
            }
        }
    }

    // 3. Legacy UIApplicationDelegate openURL fallback if no UISceneDelegate handled it.
    if (!delivered) {
        void *appDel = calls.callObject(app, "delegate");
        if (appDel) {
            void *dictCls = calls.getClass("NSDictionary");
            void *emptyDict = dictCls ? calls.callObject(dictCls, "dictionary") : nullptr;
            if (SceneObjectRespondsTo(calls, appDel, "application:openURL:options:")) {
                using OpenUrlOptsFn = bool (*)(void *, void *, void *, void *, void *);
                if (void *imp = calls.lookup(appDel, "application:openURL:options:")) {
                    SyncCurrentGuestX18();
                    reinterpret_cast<OpenUrlOptsFn>(imp)(
                        appDel, calls.selector("application:openURL:options:"), app, nsUrl, emptyDict);
                    delivered = true;
                }
            } else if (SceneObjectRespondsTo(calls, appDel, "application:openURL:sourceApplication:annotation:")) {
                using OpenUrlOldFn = bool (*)(void *, void *, void *, void *, void *, void *);
                if (void *imp = calls.lookup(appDel, "application:openURL:sourceApplication:annotation:")) {
                    SyncCurrentGuestX18();
                    reinterpret_cast<OpenUrlOldFn>(imp)(
                        appDel, calls.selector("application:openURL:sourceApplication:annotation:"),
                        app, nsUrl, nullptr, nullptr);
                    delivered = true;
                }
            }
        }
    }

    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "DispatchSceneIncomingUrl universal=%{public}d scenes=%{public}zu delivered=%{public}d url=%{public}s",
        int(universalLink), scenes.size(), int(delivered), urlStr.c_str());
    return delivered;
}

bool DispatchSceneIncomingUrls(GuestSessionState &session, GuestSceneCalls &calls)
{
    if (gPendingSceneUrlCount.load(std::memory_order_acquire) == 0) return false;
    if (session.fullSimulatorProcess.load(std::memory_order_acquire)) return false;
    const uint64_t myHandle = session.logicalPid;
    std::vector<PendingSceneIncomingUrl> batch;
    {
        std::lock_guard<std::mutex> lock(gPendingSceneUrlsMutex);
        for (auto it = gPendingSceneUrls.begin(); it != gPendingSceneUrls.end(); ) {
            if (myHandle == 0 || it->handle == 0 || it->handle == myHandle) {
                batch.push_back(std::move(*it));
                it = gPendingSceneUrls.erase(it);
            } else {
                ++it;
            }
        }
        gPendingSceneUrlCount.store(static_cast<uint32_t>(gPendingSceneUrls.size()),
            std::memory_order_release);
    }
    if (batch.empty()) return false;
    bool anyDelivered = false;
    std::vector<PendingSceneIncomingUrl> retry;
    for (auto &item : batch) {
        if (DispatchSingleIncomingUrlToScene(session, calls, item.url)) {
            anyDelivered = true;
        } else if (item.retries < 60) {
            item.retries += 1;
            retry.push_back(std::move(item));
        }
    }
    if (!retry.empty()) {
        std::lock_guard<std::mutex> lock(gPendingSceneUrlsMutex);
        for (auto &item : retry) {
            gPendingSceneUrls.push_back(std::move(item));
        }
        gPendingSceneUrlCount.store(static_cast<uint32_t>(gPendingSceneUrls.size()),
            std::memory_order_release);
    }
    if (anyDelivered) {
        session.sceneNeedsFrame.store(true, std::memory_order_release);
        if (session.frameSchedule) hm_frame_schedule_arm_settle(session.frameSchedule);
    }
    return anyDelivered;
}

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
        if (inspectingUiSnapshot || session.sceneEventDispatching || session.scenePainting ||
            session.stopRequested.load(std::memory_order_acquire)) return;
        timespec phaseTs {};
        if (clock_gettime(CLOCK_MONOTONIC, &phaseTs) == 0) {
            session.lastUpdatePhase2Ns.store(
                uint64_t(phaseTs.tv_sec) * 1000000000ULL + phaseTs.tv_nsec,
                std::memory_order_relaxed);
        }
        if (session.surface) {
            bool visible = true;
            {
                std::lock_guard<std::mutex> lock(session.surface->mutex);
                visible = session.surface->visible;
            }
            if (visible != session.scenePublishedVisible) {
                kits::SetAudioOutputPaused(!visible);
                session.scenePublishedVisible = visible;
            }
        }
        {
            GuestSceneCalls calls;
            DispatchWebViewEvents(session, calls);
            kits::DispatchUrlSessionEvents(calls);
            kits::DispatchFoundationEvents(calls);
            kits::PumpAudioUnits();
            kits::DispatchDocumentPickerEvents(calls);
            kits::DispatchShareEvents(calls);
            DispatchSceneIncomingUrls(session, calls);
            PumpStandaloneBackgroundTasks();
            TickGuestDisplayLinks(session, calls);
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
        // Only defer painting when a phase-transition touch (DOWN/UP/CANCEL) is
        // queued so Phase 0 delivers it first. Continuous TouchMove events during
        // a 90-120Hz drag must NOT starve rendering.
        if (HasPendingPhaseTransitionTouch(session)) return;
        const auto remaining = hm_frame_schedule_advance_update(session.frameSchedule);
        if (remaining < 0 && !session.sceneNeedsFrame.load(std::memory_order_acquire)) return;
        if (kits::IsOpenGLESDirectPresenting() &&
            session.scenePaints.load(std::memory_order_relaxed) >= 16 &&
            !session.guestSurfaceGeometryChanged.load(std::memory_order_acquire)) {
            // OpenGL ES is presenting directly to its own hardware EGLWindowSurface;
            // do not spend 2-5ms per frame repainting CoreAnimation/Vulkan underneath.
            session.sceneNeedsFrame.store(false, std::memory_order_release);
            return;
        }
        session.sceneNeedsFrame.store(false, std::memory_order_release);
        // Paint at EVERY update while the countdown runs: the toggle
        // transition animates for ~0.3s and the user-facing frame rate is
        // the update cadence. Idle (countdown 0) paints nothing,
        // so background CPU stays near zero. Keep the two original
        // capture points as diagnostic logs.
        session.scenePainting = true;
        const bool painted = GuestSceneCalls{}.RefreshEstablishedWindow();
        session.scenePainting = false;
        if (painted && !session.fullSimulatorProcess.load(std::memory_order_acquire)) {
            timespec endTs {};
            if (clock_gettime(CLOCK_MONOTONIC, &endTs) == 0) {
                session.lastPaintEndNs.store(
                    uint64_t(endTs.tv_sec) * 1000000000ULL + endTs.tv_nsec,
                    std::memory_order_relaxed);
            }
        }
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

void RequestHoldFrame(void *self, void *selector, void *recognizer)
{
    auto &session = CurrentSession();
    auto *touch = session.persistentTouch;
    const auto phase = GuestSceneCalls{}.callCount(recognizer, "state");
    const bool began = phase == 1;
    if (touch) OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosHold",
        "hold action enter phase=%{public}lu", phase);
    if (const uint64_t origAddr = session.originalHoldActionImp.load(std::memory_order_acquire)) {
        reinterpret_cast<HoldAction>(origAddr)(self, selector, recognizer);
    }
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
    auto &session = CurrentSession();
    if (session.originalHoldActionImp.load(std::memory_order_acquire) || !hm_guest_pac_is_stripped()) return;
    using MethodOperation = void *(*)(void *, void *);
    const auto find = reinterpret_cast<MethodOperation>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto replace = reinterpret_cast<MethodOperation>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    GuestSceneCalls calls;
    auto *cls = calls.getClass("UISwitchModernVisualElement");
    auto *sel = calls.selector("_handleLongPress:");
    auto *method = cls && find ? find(cls, sel) : nullptr;
    if (!method || !replace) return;
    const uint64_t origAddr = hm_pac_strip_instruction(
        reinterpret_cast<uint64_t>(calls.getImplementation(cls, sel)));
    if (origAddr) {
        session.originalHoldActionImp.store(origAddr, std::memory_order_release);
        replace(method, reinterpret_cast<void *>(&RequestHoldFrame));
    }
}
#endif

using DisplayLinkCreateFn = void *(*)(void *, void *, void *, void *, void *, bool);
using DisplayLinkAddFn = void (*)(void *, void *, void *, void *);
using DisplayLinkSetBoolFn = void (*)(void *, void *, bool);
using DisplayLinkVoidFn = void (*)(void *, void *);
using DisplayLinkDoubleFn = double (*)(void *, void *);

double CurrentGuestMediaTime(GuestSessionState &session)
{
    if (!session.caCurrentMediaTimeFn) {
        using Dlsym = void *(*)(void *, const char *);
        const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
        if (dlsym) {
            void *sym = dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CACurrentMediaTime");
            if (sym) {
                session.caCurrentMediaTimeFn = reinterpret_cast<double (*)()>(
                    hm_pac_strip_instruction(reinterpret_cast<uint64_t>(sym)));
            }
        }
    }
    if (session.caCurrentMediaTimeFn) return session.caCurrentMediaTimeFn();
    timespec ts {};
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return static_cast<double>(ts.tv_sec) + static_cast<double>(ts.tv_nsec) * 1e-9;
}

double HookDisplayLinkTimestamp(void *self, void *selector);
double HookDisplayLinkTargetTimestamp(void *self, void *selector);
double HookDisplayLinkDuration(void *self, void *selector);

namespace {
struct HMFrameRateRange { float min, max, pref; };

void HostDLAddToRunLoop(void *self, void *, void *runLoop, void *)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (!self) return;
    GuestSceneCalls calls;
    void *nsRunLoopCls = calls.getClass("NSRunLoop");
    void *mainLoop = nsRunLoopCls ? calls.callObject(nsRunLoopCls, "mainRunLoop") : nullptr;
    if (!mainLoop || !runLoop || runLoop == mainLoop) {
        std::lock_guard<std::mutex> lock(session.displayLinksMutex);
        auto it = session.displayLinks.find(self);
        if (it != session.displayLinks.end()) it->second.addedToMainRunLoop = true;
    }
}

void HostDLRemoveFromRunLoop(void *self, void *, void *, void *)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (!self) return;
    std::lock_guard<std::mutex> lock(session.displayLinksMutex);
    auto it = session.displayLinks.find(self);
    if (it != session.displayLinks.end()) it->second.addedToMainRunLoop = false;
}

void HostDLSetPaused(void *self, void *, bool paused)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (!self) return;
    std::lock_guard<std::mutex> lock(session.displayLinksMutex);
    auto it = session.displayLinks.find(self);
    if (it != session.displayLinks.end()) it->second.paused = paused;
}

bool HostDLIsPaused(void *self, void *)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (!self) return true;
    std::lock_guard<std::mutex> lock(session.displayLinksMutex);
    auto it = session.displayLinks.find(self);
    return it == session.displayLinks.end() || it->second.paused;
}

void HostDLInvalidate(void *self, void *)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (!self) return;
    void *targetToRelease = nullptr;
    {
        std::lock_guard<std::mutex> lock(session.displayLinksMutex);
        auto it = session.displayLinks.find(self);
        if (it != session.displayLinks.end()) {
            if (it->second.ownsTarget) targetToRelease = it->second.target;
            session.displayLinks.erase(it);
        }
    }
    if (targetToRelease) {
        GuestSceneCalls calls;
        calls.callObject(targetToRelease, "release");
    }
}

void *HostDLInit(void *self, void *) { return self; }
void HostDLDealloc(void *self, void *sel)
{
    HostDLInvalidate(self, sel);
    using DisposeFn = void *(*)(void *);
    if (const auto dispose = reinterpret_cast<DisposeFn>(GuestObjcRuntimeSymbol("_object_dispose"))) {
        dispose(self);
    }
}
double HostDLRate(void *, void *) { return 1.0 / 120.0; }
long long HostDLOne(void *, void *) { return 1; }
long long HostDL120(void *, void *) { return 120; }
unsigned int HostDLZeroU(void *, void *) { return 0; }
void HostDLNoopPtr(void *, void *, void *) {}
void HostDLNoopInt(void *, void *, long long) {}
void HostDLNoopRange(void *, void *, HMFrameRateRange) {}
HMFrameRateRange HostDLRange(void *, void *) { return {80.0f, 120.0f, 120.0f}; }
void *HostDLNil(void *, void *) { return nullptr; }
unsigned int HostDLDisplayId(void *, void *) { return 1; }
bool HostDLYes(void *, void *) { return true; }
void *HostDLDisplayName(void *, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    return calls.callObjects(calls.getClass("NSString"), "stringWithUTF8String:", const_cast<char *>("LCD"));
}
void *HostDLDisplayUniqueId(void *, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    return calls.callObjects(calls.getClass("NSString"), "stringWithUTF8String:", const_cast<char *>("org.harmonios.host-display.0"));
}
void *EnsureHostCADisplay(GuestSceneCalls &calls)
{
    auto &session = CurrentSession();
    if (void *existing = session.hostCADisplay.load(std::memory_order_acquire)) return existing;
    void *cls = calls.getClass("HMHostCADisplay");
    if (!cls) {
        using AllocPair = void *(*)(void *, const char *, size_t);
        using AddMethod = bool (*)(void *, void *, void *, const char *);
        using RegPair = void (*)(void *);
        const auto allocPair = reinterpret_cast<AllocPair>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
        const auto addMethod = reinterpret_cast<AddMethod>(GuestObjcRuntimeSymbol("_class_addMethod"));
        const auto regPair = reinterpret_cast<RegPair>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
        void *superCls = calls.getClass("CADisplay");
        if (!superCls) superCls = calls.getClass("NSObject");
        if (!allocPair || !addMethod || !regPair || !superCls) return nullptr;
        cls = allocPair(superCls, "HMHostCADisplay", 0);
        if (!cls) return nullptr;
        auto add = [&](const char *sel, void *fn, const char *types) {
            addMethod(cls, calls.selector(sel), fn, types);
        };
        add("init", reinterpret_cast<void *>(&HostDLInit), "@@:");
        add("displayId", reinterpret_cast<void *>(&HostDLDisplayId), "I@:");
        add("seed", reinterpret_cast<void *>(&HostDLDisplayId), "I@:");
        add("tag", reinterpret_cast<void *>(&HostDLZeroU), "q@:");
        add("refreshRate", reinterpret_cast<void *>(&HostDLRate), "d@:");
        add("heartbeatRate", reinterpret_cast<void *>(&HostDLRate), "d@:");
        add("minimumRefreshDuration", reinterpret_cast<void *>(&HostDLRate), "d@:");
        add("latency", reinterpret_cast<void *>(&HostDLRate), "d@:");
        add("isSupported", reinterpret_cast<void *>(&HostDLYes), "B@:");
        add("isExternal", reinterpret_cast<void *>(&HostDLZeroU), "B@:");
        add("name", reinterpret_cast<void *>(&HostDLDisplayName), "@@:");
        add("deviceName", reinterpret_cast<void *>(&HostDLDisplayName), "@@:");
        add("uniqueId", reinterpret_cast<void *>(&HostDLDisplayUniqueId), "@@:");
        add("currentMode", reinterpret_cast<void *>(&HostDLNil), "@@:");
        add("preferredMode", reinterpret_cast<void *>(&HostDLNil), "@@:");
        add("availableModes", reinterpret_cast<void *>(&HostDLNil), "@@:");
        regPair(cls);
    }
    using CreateInstance = void *(*)(void *, size_t);
    const auto createInst = reinterpret_cast<CreateInstance>(GuestObjcRuntimeSymbol("_class_createInstance"));
    void *obj = createInst ? createInst(cls, 0) : calls.callObject(cls, "alloc");
    void *displayObj = obj ? calls.callObject(obj, "init") : nullptr;
    session.hostCADisplay.store(displayObj, std::memory_order_release);
    return displayObj;
}
void *HostDLDisplay(void *, void *)
{
    GuestX18Guard x18Guard;
    GuestSceneCalls calls;
    return EnsureHostCADisplay(calls);
}

void *EnsureHostDisplayLinkClass(GuestSceneCalls &calls)
{
    if (void *existing = calls.getClass("HMHostDisplayLink")) return existing;
    using AllocPair = void *(*)(void *, const char *, size_t);
    using AddMethod = bool (*)(void *, void *, void *, const char *);
    using RegPair = void (*)(void *);
    const auto allocPair = reinterpret_cast<AllocPair>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethod>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regPair = reinterpret_cast<RegPair>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    void *superCls = calls.getClass("CADisplayLink");
    if (!superCls) superCls = calls.getClass("NSObject");
    if (!allocPair || !addMethod || !regPair || !superCls) return nullptr;
    void *cls = allocPair(superCls, "HMHostDisplayLink", 0);
    if (!cls) return calls.getClass("HMHostDisplayLink");
    auto add = [&](const char *sel, void *fn, const char *types) {
        addMethod(cls, calls.selector(sel), fn, types);
    };
    add("init", reinterpret_cast<void *>(&HostDLInit), "@@:");
    add("dealloc", reinterpret_cast<void *>(&HostDLDealloc), "v@:");
    add("addToRunLoop:forMode:", reinterpret_cast<void *>(&HostDLAddToRunLoop), "v@:@@");
    add("removeFromRunLoop:forMode:", reinterpret_cast<void *>(&HostDLRemoveFromRunLoop), "v@:@@");
    add("setPaused:", reinterpret_cast<void *>(&HostDLSetPaused), "v@:B");
    add("isPaused", reinterpret_cast<void *>(&HostDLIsPaused), "B@:");
    add("invalidate", reinterpret_cast<void *>(&HostDLInvalidate), "v@:");
    add("timestamp", reinterpret_cast<void *>(&HookDisplayLinkTimestamp), "d@:");
    add("targetTimestamp", reinterpret_cast<void *>(&HookDisplayLinkTargetTimestamp), "d@:");
    add("duration", reinterpret_cast<void *>(&HookDisplayLinkDuration), "d@:");
    add("maximumRefreshRate", reinterpret_cast<void *>(&HostDLRate), "d@:");
    add("heartbeatRate", reinterpret_cast<void *>(&HostDLRate), "d@:");
    add("frameInterval", reinterpret_cast<void *>(&HostDLOne), "q@:");
    add("setFrameInterval:", reinterpret_cast<void *>(&HostDLNoopInt), "v@:q");
    add("preferredFramesPerSecond", reinterpret_cast<void *>(&HostDL120), "q@:");
    add("setPreferredFramesPerSecond:", reinterpret_cast<void *>(&HostDLNoopInt), "v@:q");
    add("preferredFrameRateRange", reinterpret_cast<void *>(&HostDLRange), "{CAFrameRateRange=fff}@:");
    add("setPreferredFrameRateRange:", reinterpret_cast<void *>(&HostDLNoopRange), "v@:{CAFrameRateRange=fff}");
    add("highFrameRateReason", reinterpret_cast<void *>(&HostDLZeroU), "I@:");
    add("setHighFrameRateReason:", reinterpret_cast<void *>(&HostDLNoopInt), "v@:I");
    add("priority", reinterpret_cast<void *>(&HostDLOne), "q@:");
    add("setPriority:", reinterpret_cast<void *>(&HostDLNoopInt), "v@:q");
    add("display", reinterpret_cast<void *>(&HostDLDisplay), "@@:");
    add("setUserInfo:", reinterpret_cast<void *>(&HostDLNoopPtr), "v@:@");
    add("userInfo", reinterpret_cast<void *>(&HostDLNil), "@@:");
    regPair(cls);
    return cls;
}
} // namespace

void *GuardDisplayLinkCreate(void *self, void *selector, void *display, void *target, void *targetSel, bool skipsOverrides)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    GuestSceneCalls calls;
    if (display) {
        session.cachedCADisplay = display;
    } else {
        void *caDisplayClass = calls.getClass("CADisplay");
        display = caDisplayClass ? calls.callObject(caDisplayClass, "mainDisplay") : nullptr;
        if (!display && caDisplayClass && calls.lookup(caDisplayClass, "displays")) {
            void *displays = calls.callObject(caDisplayClass, "displays");
            if (displays && calls.callCount(displays, "count") > 0) {
                display = calls.callObjects(displays, "objectAtIndexedSubscript:", nullptr);
            }
        }
        if (!display) {
            void *uiScreenCls = calls.getClass("UIScreen");
            void *mainScreen = uiScreenCls ? calls.callObject(uiScreenCls, "mainScreen") : nullptr;
            if (mainScreen && calls.lookup(mainScreen, "_display")) {
                display = calls.callObject(mainScreen, "_display");
            }
        }
        if (!display) {
            display = session.cachedCADisplay;
        }
        if (display) {
            session.cachedCADisplay = display;
        }
        static std::atomic<unsigned> nilLogs {0};
        if (nilLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
            const char *targetCls = target ? calls.getClassName(calls.getObjectClass(target)) : "nil";
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
                "CADisplayLink nil display fallback -> resolved=%{public}p target=%{public}s",
                display, targetCls ? targetCls : "unknown");
        }
    }
    const bool isHostDisplay = (display && display == EnsureHostCADisplay(calls));
    const auto original = reinterpret_cast<DisplayLinkCreateFn>(session.displayLinkCreateOriginal);
    void *link = (original && display && !isHostDisplay)
        ? original(self, selector, display, target, targetSel, skipsOverrides) : nullptr;
    bool ownsTarget = false;
    if (!link && target && targetSel) {
        void *hostCls = EnsureHostDisplayLinkClass(calls);
        void *allocLink = hostCls ? calls.callObject(hostCls, "alloc") : nullptr;
        link = allocLink ? calls.callObject(allocLink, "init") : nullptr;
        if (link) {
            calls.callObject(link, "autorelease");
            calls.callObject(target, "retain");
            ownsTarget = true;
        }
    }
    if (link && target && targetSel) {
        const double now = CurrentGuestMediaTime(session);
        {
            std::lock_guard<std::mutex> lock(session.displayLinksMutex);
            session.displayLinks[link] = GuestSessionState::DisplayLinkEntry {
                link, target, targetSel, false, false, false, ownsTarget, now, now + (1.0 / 120.0), 1.0 / 120.0
            };
        }
        static std::atomic<unsigned> createLogs {0};
        if (createLogs.fetch_add(1, std::memory_order_relaxed) < 16) {
            const char *targetCls = calls.getClassName(calls.getObjectClass(target));
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
                "CADisplayLink created link=%{public}p hostFallback=%{public}d target=%{public}s sel=%{public}p",
                link, int(ownsTarget), targetCls ? targetCls : "unknown", targetSel);
        }
    }
    return link;
}

void HookDisplayLinkAddToRunLoop(void *self, void *selector, void *runLoop, void *mode)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (session.displayLinkAddOriginal) {
        reinterpret_cast<DisplayLinkAddFn>(session.displayLinkAddOriginal)(self, selector, runLoop, mode);
    }
    if (!self) return;
    GuestSceneCalls calls;
    void *nsRunLoopCls = calls.getClass("NSRunLoop");
    void *mainLoop = nsRunLoopCls ? calls.callObject(nsRunLoopCls, "mainRunLoop") : nullptr;
    const bool isMain = (!mainLoop || !runLoop || runLoop == mainLoop);
    if (isMain) {
        std::lock_guard<std::mutex> lock(session.displayLinksMutex);
        auto it = session.displayLinks.find(self);
        if (it != session.displayLinks.end()) {
            it->second.addedToMainRunLoop = true;
            static std::atomic<unsigned> addLogs {0};
            if (addLogs.fetch_add(1, std::memory_order_relaxed) < 16) {
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
                    "CADisplayLink armed on mainRunLoop link=%{public}p paused=%{public}d",
                    self, int(it->second.paused));
            }
        }
    }
}

void HookDisplayLinkRemoveFromRunLoop(void *self, void *selector, void *runLoop, void *mode)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (session.displayLinkRemoveOriginal) {
        reinterpret_cast<DisplayLinkAddFn>(session.displayLinkRemoveOriginal)(self, selector, runLoop, mode);
    }
    if (!self) return;
    std::lock_guard<std::mutex> lock(session.displayLinksMutex);
    auto it = session.displayLinks.find(self);
    if (it != session.displayLinks.end()) it->second.addedToMainRunLoop = false;
}

void HookDisplayLinkSetPaused(void *self, void *selector, bool paused)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (session.displayLinkSetPausedOriginal) {
        reinterpret_cast<DisplayLinkSetBoolFn>(session.displayLinkSetPausedOriginal)(self, selector, paused);
    }
    if (!self) return;
    std::lock_guard<std::mutex> lock(session.displayLinksMutex);
    auto it = session.displayLinks.find(self);
    if (it != session.displayLinks.end()) {
        const bool changed = it->second.paused != paused;
        it->second.paused = paused;
        static std::atomic<unsigned> pauseLogs {0};
        if (changed && pauseLogs.fetch_add(1, std::memory_order_relaxed) < 24) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
                "CADisplayLink setPaused:%{public}d link=%{public}p armed=%{public}d",
                int(paused), self, int(it->second.addedToMainRunLoop));
        }
    }
}

void HookDisplayLinkInvalidate(void *self, void *selector)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (self) {
        std::lock_guard<std::mutex> lock(session.displayLinksMutex);
        session.displayLinks.erase(self);
    }
    if (session.displayLinkInvalidateOriginal) {
        reinterpret_cast<DisplayLinkVoidFn>(session.displayLinkInvalidateOriginal)(self, selector);
    }
}

void HookDisplayLinkDealloc(void *self, void *selector)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (self) {
        std::lock_guard<std::mutex> lock(session.displayLinksMutex);
        session.displayLinks.erase(self);
    }
    if (session.displayLinkDeallocOriginal) {
        reinterpret_cast<DisplayLinkVoidFn>(session.displayLinkDeallocOriginal)(self, selector);
    }
}

double HookDisplayLinkTimestamp(void *self, void *selector)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (self) {
        std::lock_guard<std::mutex> lock(session.displayLinksMutex);
        auto it = session.displayLinks.find(self);
        if (it != session.displayLinks.end() && it->second.timestamp > 0.0) {
            return it->second.timestamp;
        }
    }
    if (session.displayLinkTimestampOriginal) {
        const double v = reinterpret_cast<DisplayLinkDoubleFn>(session.displayLinkTimestampOriginal)(self, selector);
        if (v > 0.0) return v;
    }
    return CurrentGuestMediaTime(session);
}

double HookDisplayLinkTargetTimestamp(void *self, void *selector)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (self) {
        std::lock_guard<std::mutex> lock(session.displayLinksMutex);
        auto it = session.displayLinks.find(self);
        if (it != session.displayLinks.end() && it->second.targetTimestamp > 0.0) {
            return it->second.targetTimestamp;
        }
    }
    if (session.displayLinkTargetTimestampOriginal) {
        const double v = reinterpret_cast<DisplayLinkDoubleFn>(session.displayLinkTargetTimestampOriginal)(self, selector);
        if (v > 0.0) return v;
    }
    return CurrentGuestMediaTime(session) + (1.0 / 120.0);
}

double HookDisplayLinkDuration(void *self, void *selector)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (self) {
        std::lock_guard<std::mutex> lock(session.displayLinksMutex);
        auto it = session.displayLinks.find(self);
        if (it != session.displayLinks.end() && it->second.duration > 0.0) {
            return it->second.duration;
        }
    }
    if (session.displayLinkDurationOriginal) {
        const double v = reinterpret_cast<DisplayLinkDoubleFn>(session.displayLinkDurationOriginal)(self, selector);
        if (v > 0.0) return v;
    }
    return 1.0 / 120.0;
}

using StateIntFn = int64_t (*)(void *, void *);

int64_t HookApplicationState(void *self, void *selector)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (session.surface && session.surface->visible) {
        return session.sceneActivatedReady.load(std::memory_order_acquire)
            ? 0  // UIApplicationStateActive
            : 1; // UIApplicationStateInactive (foreground launch, never Background)
    }
    if (session.appStateOriginal) {
        return reinterpret_cast<StateIntFn>(session.appStateOriginal)(self, selector);
    }
    return 2; // UIApplicationStateBackground
}

int64_t HookSceneActivationState(void *self, void *selector)
{
    GuestX18Guard x18Guard;
    auto &session = CurrentSession();
    if (session.surface && session.surface->visible) {
        return session.sceneActivatedReady.load(std::memory_order_acquire)
            ? 0  // UISceneActivationStateForegroundActive
            : 1; // UISceneActivationStateForegroundInactive
    }
    if (session.sceneActivationStateOriginal) {
        return reinterpret_cast<StateIntFn>(session.sceneActivationStateOriginal)(self, selector);
    }
    return -1; // UISceneActivationStateUnattached
}

void TickGuestDisplayLinks(GuestSessionState &session, GuestSceneCalls &calls)
{
    timespec tickTs {};
    uint64_t tickNs = 0;
    if (clock_gettime(CLOCK_MONOTONIC, &tickTs) == 0) {
        tickNs = uint64_t(tickTs.tv_sec) * 1000000000ULL + tickTs.tv_nsec;
        // Both the UIUpdateLink phase 0 and the scene event callback tick links;
        // never fire twice within one 120Hz frame.
        if (session.lastDisplayLinkTickNs != 0 && tickNs > session.lastDisplayLinkTickNs &&
            (tickNs - session.lastDisplayLinkTickNs) < 4000000ULL) {
            return;
        }
    }
    struct ActiveLink { void *link; void *target; void *selector; };
    static thread_local std::vector<ActiveLink> active;
    active.clear();
    const double now = CurrentGuestMediaTime(session);
    {
        std::lock_guard<std::mutex> lock(session.displayLinksMutex);
        if (session.displayLinks.empty()) return;
        for (auto &kv : session.displayLinks) {
            auto &e = kv.second;
            if (!e.addedToMainRunLoop || e.paused || e.invalidated || !e.link || !e.target || !e.selector) continue;
            e.timestamp = now;
            e.targetTimestamp = now + e.duration;
            calls.callObject(e.link, "retain");
            active.push_back({e.link, e.target, e.selector});
        }
    }
    if (active.empty()) return;
    static std::atomic<bool> sLoggedSingleLock {false};
    if (!sLoggedSingleLock.exchange(true, std::memory_order_relaxed)) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay", "[TUNE] displaylink_single_lock");
    }
    if (tickNs != 0) session.lastDisplayLinkTickNs = tickNs;
    if (session.frameSchedule) {
        hm_frame_schedule_arm_settle(session.frameSchedule);
    }
    static std::atomic<unsigned> tickLogs {0};
    for (const auto &item : active) {
        if (item.target && item.selector) {
            void *cls = calls.getObjectClass(item.target);
            void *imp = cls ? calls.getImplementation(cls, item.selector) : nullptr;
            if (imp) {
                if (tickLogs.fetch_add(1, std::memory_order_relaxed) < 12) {
                    const char *tName = calls.getClassName(cls);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
                        "CADisplayLink tick link=%{public}p target=%{public}s now=%{public}.4f",
                        item.link, tName ? tName : "unknown", now);
                }
                using CallbackFn = void (*)(void *, void *, void *);
                reinterpret_cast<CallbackFn>(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(imp)))(
                    item.target, item.selector, item.link);
            }
        }
        calls.callObject(item.link, "release");
    }
}

void InstallDisplayLinkHooks()
{
    auto &session = CurrentSession();
    if (session.displayLinkCreateOriginal || !hm_guest_pac_is_stripped()) return;
    using MethodOperation = void *(*)(void *, void *);
    using SuperFn = void *(*)(void *);
    const auto find = reinterpret_cast<MethodOperation>(GuestObjcRuntimeSymbol("_class_getInstanceMethod"));
    const auto replace = reinterpret_cast<MethodOperation>(GuestObjcRuntimeSymbol("_method_setImplementation"));
    const auto getSuper = reinterpret_cast<SuperFn>(GuestObjcRuntimeSymbol("_class_getSuperclass"));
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
        void *superCls = getSuper ? getSuper(cls) : nullptr;
        auto hookInst = [&](const char *name, void *fn, uint64_t &origOut) {
            void *s = calls.selector(name);
            void *m = s ? find(cls, s) : nullptr;
            if (!m) return;
            if (superCls && find(superCls, s) == m) return;
            origOut = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(calls.getImplementation(cls, s)));
            if (origOut) replace(m, fn);
        };
        hookInst("addToRunLoop:forMode:", reinterpret_cast<void *>(&HookDisplayLinkAddToRunLoop), session.displayLinkAddOriginal);
        hookInst("removeFromRunLoop:forMode:", reinterpret_cast<void *>(&HookDisplayLinkRemoveFromRunLoop), session.displayLinkRemoveOriginal);
        hookInst("setPaused:", reinterpret_cast<void *>(&HookDisplayLinkSetPaused), session.displayLinkSetPausedOriginal);
        hookInst("invalidate", reinterpret_cast<void *>(&HookDisplayLinkInvalidate), session.displayLinkInvalidateOriginal);
        hookInst("dealloc", reinterpret_cast<void *>(&HookDisplayLinkDealloc), session.displayLinkDeallocOriginal);
        hookInst("timestamp", reinterpret_cast<void *>(&HookDisplayLinkTimestamp), session.displayLinkTimestampOriginal);
        hookInst("targetTimestamp", reinterpret_cast<void *>(&HookDisplayLinkTargetTimestamp), session.displayLinkTargetTimestampOriginal);
        hookInst("duration", reinterpret_cast<void *>(&HookDisplayLinkDuration), session.displayLinkDurationOriginal);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDisplay",
            "Installed CADisplayLink host-driven VSync driver orig=0x%{public}llx add=0x%{public}llx ts=0x%{public}llx",
            (unsigned long long)session.displayLinkCreateOriginal,
            (unsigned long long)session.displayLinkAddOriginal,
            (unsigned long long)session.displayLinkTimestampOriginal);
    }
    if (!session.appStateOriginal) {
        if (void *appCls = calls.getClass("UIApplication")) {
            void *s = calls.selector("applicationState");
            void *m = s ? find(appCls, s) : nullptr;
            if (m) {
                session.appStateOriginal = hm_pac_strip_instruction(
                    reinterpret_cast<uint64_t>(calls.getImplementation(appCls, s)));
                if (session.appStateOriginal) replace(m, reinterpret_cast<void *>(&HookApplicationState));
            }
        }
        if (void *sceneCls = calls.getClass("UIScene")) {
            void *s = calls.selector("activationState");
            void *m = s ? find(sceneCls, s) : nullptr;
            if (m) {
                session.sceneActivationStateOriginal = hm_pac_strip_instruction(
                    reinterpret_cast<uint64_t>(calls.getImplementation(sceneCls, s)));
                if (session.sceneActivationStateOriginal) replace(m, reinterpret_cast<void *>(&HookSceneActivationState));
            }
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Installed foreground state hooks appState=0x%{public}llx sceneState=0x%{public}llx",
            (unsigned long long)session.appStateOriginal,
            (unsigned long long)session.sceneActivationStateOriginal);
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
            session->sceneEventDispatching || session->scenePainting) return;
    const bool hasFrameOutput =
        session->renderer->layerTarget.frames.load(std::memory_order_acquire) > 0 ||
        session->scenePaints.load(std::memory_order_relaxed) > 0;
    if (!hasFrameOutput) return;
    if (activity == beforeSources) {
        const bool isStandalone = !session->fullSimulatorProcess.load(std::memory_order_acquire);
        const bool tapReady = isStandalone
            ? session->guestTapCompleted.exchange(false, std::memory_order_acq_rel)
            : session->guestTapCompleted.load(std::memory_order_acquire);
        if (!tapReady) return;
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
    // A queued phase-transition release must reach UIKit before synchronous
    // GPU readback. Continuous TouchMove events must not starve rendering.
    if (HasPendingPhaseTransitionTouch(*session)) return;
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
    const bool standalone = !session->fullSimulatorProcess.load(std::memory_order_acquire);
    bool timerDue = timerAdvanced;
    if (standalone && timerAdvanced && !scheduleActive) {
        timespec nowTs {};
        if (clock_gettime(CLOCK_MONOTONIC, &nowTs) == 0) {
            const uint64_t nowNs = uint64_t(nowTs.tv_sec) * 1000000000ULL + nowTs.tv_nsec;
            const uint64_t lastNs = session->lastPaintEndNs.load(std::memory_order_relaxed);
            timerDue = (lastNs == 0) || (nowNs > lastNs && (nowNs - lastNs) >= 33000000ULL);
        }
    }
    const bool activityAdvanced = timerDue || (driverAdvanced && scheduleActive) || (runloopWake &&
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
    if (kits::IsOpenGLESDirectPresenting() &&
            session->scenePaints.load(std::memory_order_relaxed) >= 16 &&
            !session->guestSurfaceGeometryChanged.load(std::memory_order_acquire)) {
        session->sceneNeedsFrame.store(false, std::memory_order_release);
        return;
    }
    if (!session->fullSimulatorProcess.load(std::memory_order_acquire) &&
            !session->sceneNeedsFrame.load(std::memory_order_acquire)) {
        timespec nowTs {};
        if (clock_gettime(CLOCK_MONOTONIC, &nowTs) == 0) {
            const uint64_t nowNs = uint64_t(nowTs.tv_sec) * 1000000000ULL + nowTs.tv_nsec;
            const uint64_t lastNs = session->lastPaintEndNs.load(std::memory_order_relaxed);
            const bool cpuFallback = hm_ca_renderer_is_poisoned();
            const uint64_t minIntervalNs = cpuFallback
                ? (scheduleActive ? 33000000ULL : 66000000ULL)
                : (scheduleActive ? 8000000ULL : 16000000ULL);
            if (lastNs != 0 && nowNs > lastNs && (nowNs - lastNs) < minIntervalNs) {
                return;
            }
        }
    }
    if (scheduleActive && session->sceneUpdatePhaseHits[2] == 0) {
        (void)hm_frame_schedule_advance_update(session->frameSchedule);
    }
    session->sceneNeedsFrame.store(false, std::memory_order_release);
    session->scenePainting = true;
    if (!GuestSceneCalls{}.RefreshEstablishedWindow())
        session->scenePaintFailures.fetch_add(1, std::memory_order_relaxed);
    session->scenePainting = false;
    if (!session->fullSimulatorProcess.load(std::memory_order_acquire)) {
        timespec endTs {};
        if (clock_gettime(CLOCK_MONOTONIC, &endTs) == 0) {
            session->lastPaintEndNs.store(
                uint64_t(endTs.tv_sec) * 1000000000ULL + endTs.tv_nsec,
                std::memory_order_relaxed);
        }
    }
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
    struct DispatchingGuard {
        bool &flag;
        explicit DispatchingGuard(bool &f) : flag(f) { flag = true; }
        ~DispatchingGuard() { flag = false; }
    } dispatchingGuard {session->sceneEventDispatching};
    GuestSceneCalls calls;
    if (session->guestSafeAreaDirty.exchange(false, std::memory_order_acq_rel)) {
        auto *window = reinterpret_cast<void *>(session->g_establishedWindow.load(std::memory_order_acquire));
        if (window) {
            ReapplyGuestSafeArea(calls, calls.callObject(window, "rootViewController"));
            if (session->guestTextFocused.load(std::memory_order_acquire)) {
                PostHostKeyboardNotification(*session, calls, window, true);
            }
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
        if (visible != session->scenePublishedVisible) {
            kits::SetAudioOutputPaused(!visible);
            // Only publish foreground=true to iOS 26/27 FBSScene: publishing
            // foreground=false without a live FrontBoard server hits a UIKit
            // snapshot/deactivation SIGTRAP (brk #0) and leaves scene locks held.
            if (visible) {
                PublishGuestVisibility(calls, session->sceneVisibilityTarget, true);
            }
            session->scenePublishedVisible = visible;
        }
    }
    // Prefer delivering touches inside UIKit's update cycle (ObserveUpdatePhase<2>)
    // whenever UIUpdateLink is actively ticking. Dispatching a touch release outside
    // UIUpdateLink causes SwiftUI to flush UpdateGroup.end() in CFRunLoop beforeWaiting
    // without scheduling UIKit's deferred preference/title update pass for offscreen
    // NavigationStack children (e.g. multi-push path.append(contentsOf: [1, 2, 3])).
    bool deferTouchToUpdateLink = false;
    if (HasPendingGuestTouch() && hm_touch_queue_len(session->guestTouchQueue) < 4) {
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
    const bool deliveredHttp = kits::DispatchUrlSessionEvents(calls);
    const bool deliveredFoundation = kits::DispatchFoundationEvents(calls);
    kits::PumpAudioUnits();
    kits::DispatchDocumentPickerEvents(calls);
    kits::DispatchShareEvents(calls);
    const bool deliveredIncomingUrl = DispatchSceneIncomingUrls(*session, calls);
    PumpStandaloneBackgroundTasks();
    const bool delivered = DispatchSceneText(*session, calls) || deliveredWeb || deliveredHttp || deliveredFoundation || deliveredIncomingUrl || deliveredTouch;
    if (!guestWorker && !session->scenePainting && !session->stopRequested.load(std::memory_order_acquire)) {
        if (!session->sceneActivatedPosted &&
            session->surface && session->surface->visible &&
            (session->renderer->layerTarget.frames.load(std::memory_order_acquire) > 0 ||
             session->scenePaints.load(std::memory_order_relaxed) > 0)) {
            auto *window = reinterpret_cast<void *>(session->g_establishedWindow.load(std::memory_order_acquire));
            if (window) {
                session->sceneActivatedPosted = true;
                session->sceneActivatedReady.store(true, std::memory_order_release);
                void *appObj = calls.callObject(calls.getClass("UIApplication"), "sharedApplication");
                void *windowScene = calls.callObject(window, "windowScene");
                void *ncCls = calls.getClass("NSNotificationCenter");
                void *nc = ncCls ? calls.callObject(ncCls, "defaultCenter") : nullptr;
                void *nsStrCls = calls.getClass("NSString");
                if (nc && nsStrCls) {
                    sigjmp_buf actJump {};
                    auto *savedProbe = activeProbe;
                    activeProbe = &actJump;
                    if (sigsetjmp(actJump, 1) == 0) {
                        if (appObj) {
                            void *appFgName = calls.callObjects(nsStrCls, "stringWithUTF8String:",
                                const_cast<char *>("UIApplicationWillEnterForegroundNotification"));
                            if (appFgName) calls.callObjects(nc, "postNotificationName:object:", appFgName, appObj);
                        }
                        if (windowScene) {
                            void *sceneDelegate = calls.callObject(windowScene, "delegate");
                            if (sceneDelegate && calls.lookup(sceneDelegate, "sceneWillEnterForeground:")) {
                                calls.callObjects(sceneDelegate, "sceneWillEnterForeground:", windowScene);
                            }
                            void *sceneFgName = calls.callObjects(nsStrCls, "stringWithUTF8String:",
                                const_cast<char *>("UISceneWillEnterForegroundNotification"));
                            if (sceneFgName) calls.callObjects(nc, "postNotificationName:object:", sceneFgName, windowScene);
                        }
                        if (appObj) {
                            void *appDel = calls.callObject(appObj, "delegate");
                            if (appDel && calls.lookup(appDel, "applicationDidBecomeActive:")) {
                                calls.callObjects(appDel, "applicationDidBecomeActive:", appObj);
                            }
                            void *appActName = calls.callObjects(nsStrCls, "stringWithUTF8String:",
                                const_cast<char *>("UIApplicationDidBecomeActiveNotification"));
                            if (appActName) calls.callObjects(nc, "postNotificationName:object:", appActName, appObj);
                        }
                        if (windowScene) {
                            void *sceneDelegate = calls.callObject(windowScene, "delegate");
                            if (sceneDelegate && calls.lookup(sceneDelegate, "sceneDidBecomeActive:")) {
                                calls.callObjects(sceneDelegate, "sceneDidBecomeActive:", windowScene);
                            }
                            void *sceneActName = calls.callObjects(nsStrCls, "stringWithUTF8String:",
                                const_cast<char *>("UISceneDidActivateNotification"));
                            if (sceneActName) calls.callObjects(nc, "postNotificationName:object:", sceneActName, windowScene);
                        }
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Posted deferred foreground activation notifications (WillEnterForeground+DidBecomeActive): appState=%{public}lu sceneState=%{public}lu",
                            appObj ? calls.callCount(appObj, "applicationState") : 99UL,
                            windowScene ? calls.callCount(windowScene, "activationState") : 99UL);
                        void *rootVC = calls.callObject(window, "rootViewController");
                        if (rootVC && calls.lookup(rootVC, "surfaceUpdated:")) {
                            using SetBoolFn = void (*)(void *, void *, bool);
                            using GetRectFn = hm::graphics::CGRect (*)(void *, void *);
                            using GetSizeFn = hm::graphics::CGSize (*)(void *, void *);
                            using GetDoubleFn = double (*)(void *, void *);
                            if (void *suImp = calls.lookup(rootVC, "surfaceUpdated:")) {
                                reinterpret_cast<SetBoolFn>(suImp)(rootVC, calls.selector("surfaceUpdated:"), true);
                            }
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Triggering FlutterViewController viewDidLayoutSubviews after foreground activation");
                            calls.callObject(rootVC, "viewDidLayoutSubviews");
                            void *fView = calls.callObject(rootVC, "view");
                            if (fView) {
                                void *tmpLayer = calls.callObject(fView, "layer");
                                double sc = 0.0;
                                if (tmpLayer) {
                                    if (auto f = reinterpret_cast<GetDoubleFn>(calls.lookup(tmpLayer, "contentsScale")))
                                        sc = f(tmpLayer, calls.selector("contentsScale"));
                                }
                                if (sc > 0.0) {
                                    if (auto f = reinterpret_cast<GetRectFn>(calls.lookup(fView, "bounds"))) {
                                        hm::graphics::CGRect cur = f(fView, calls.selector("bounds"));
                                        const double pw = cur.size.width * sc;
                                        const double ph = cur.size.height * sc;
                                        if (std::abs(pw - std::round(pw)) > 1e-3 || std::abs(ph - std::round(ph)) > 1e-3) {
                                            // Ensure physical_width / physical_height are exact integers so
                                            // Flutter's Shell::ShouldDiscardLayerTree never rejects frames due to
                                            // float truncation vs rounding mismatch (e.g. 726.857 -> 726 vs 727).
                                            using SetRectFn = void (*)(void *, void *, hm::graphics::CGRect);
                                            const double snappedW = std::floor(pw) / sc;
                                            const double snappedH = std::floor(ph) / sc;
                                            hm::graphics::CGRect snappedFrame {{0.0, 0.0}, {snappedW, snappedH}};
                                            if (auto setFr = reinterpret_cast<SetRectFn>(calls.lookup(fView, "setFrame:"))) {
                                                setFr(fView, calls.selector("setFrame:"), snappedFrame);
                                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                                    "Snapped FlutterView frame from %{public}.3fx%{public}.3f (phys %{public}.3fx%{public}.3f) to %{public}.3fx%{public}.3f (phys %{public}.1fx%{public}.1f) scale=%{public}.2f",
                                                    cur.size.width, cur.size.height, pw, ph,
                                                    snappedW, snappedH, snappedW * sc, snappedH * sc, sc);
                                            }
                                        }
                                    }
                                }
                                if (calls.lookup(fView, "setNeedsLayout"))
                                    calls.callObject(fView, "setNeedsLayout");
                                if (calls.lookup(fView, "layoutIfNeeded"))
                                    calls.callObject(fView, "layoutIfNeeded");
                                calls.callObject(rootVC, "viewDidLayoutSubviews");
                            }
                            void *fLayer = fView ? calls.callObject(fView, "layer") : nullptr;
                            const char *fLayerCls = fLayer ? calls.getClassName(calls.getObjectClass(fLayer)) : nullptr;
                            hm::graphics::CGRect vb {}, lb {};
                            hm::graphics::CGSize ds {};
                            double lScale = 0.0;
                            void *lDev = nullptr;
                            if (fView) {
                                if (auto f = reinterpret_cast<GetRectFn>(calls.lookup(fView, "bounds")))
                                    vb = f(fView, calls.selector("bounds"));
                            }
                            if (fLayer) {
                                if (auto f = reinterpret_cast<GetRectFn>(calls.lookup(fLayer, "bounds")))
                                    lb = f(fLayer, calls.selector("bounds"));
                                if (auto f = reinterpret_cast<GetSizeFn>(calls.lookup(fLayer, "drawableSize")))
                                    ds = f(fLayer, calls.selector("drawableSize"));
                                if (auto f = reinterpret_cast<GetDoubleFn>(calls.lookup(fLayer, "contentsScale")))
                                    lScale = f(fLayer, calls.selector("contentsScale"));
                                if (calls.lookup(fLayer, "device"))
                                    lDev = calls.callObject(fLayer, "device");
                                if ((ds.width < 1.0 || ds.height < 1.0) && lb.size.width > 1.0 && lb.size.height > 1.0) {
                                    using SetSizeFn = void (*)(void *, void *, hm::graphics::CGSize);
                                    const double sc = lScale > 0.0 ? lScale : 2.0;
                                    const hm::graphics::CGSize targetDs {
                                        std::round(lb.size.width * sc),
                                        std::round(lb.size.height * sc),
                                    };
                                    if (auto setDs = reinterpret_cast<SetSizeFn>(calls.lookup(fLayer, "setDrawableSize:"))) {
                                        setDs(fLayer, calls.selector("setDrawableSize:"), targetDs);
                                        if (auto f = reinterpret_cast<GetSizeFn>(calls.lookup(fLayer, "drawableSize")))
                                            ds = f(fLayer, calls.selector("drawableSize"));
                                    }
                                }
                            }
                            if (calls.lookup(rootVC, "updateViewportMetricsIfNeeded")) {
                                calls.callObject(rootVC, "updateViewportMetricsIfNeeded");
                            }
                            void *engine = calls.lookup(rootVC, "engine")
                                ? calls.callObject(rootVC, "engine") : nullptr;
                            void *engineVC = (engine && calls.lookup(engine, "viewController"))
                                ? calls.callObject(engine, "viewController") : nullptr;
                            const bool gpuDisabled = (engine && calls.lookup(engine, "isGpuDisabled"))
                                ? (calls.callCount(engine, "isGpuDisabled") != 0) : false;
                            void *fWin = fView && calls.lookup(fView, "window")
                                ? calls.callObject(fView, "window") : nullptr;
                            void *fScreen = fWin && calls.lookup(fWin, "screen")
                                ? calls.callObject(fWin, "screen") : nullptr;
                            void *splash = calls.lookup(rootVC, "splashScreenView")
                                ? calls.callObject(rootVC, "splashScreenView") : nullptr;
                            const bool dispUI = calls.lookup(rootVC, "isDisplayingFlutterUI")
                                ? (calls.callCount(rootVC, "isDisplayingFlutterUI") != 0) : false;
                            const bool fvcActive = calls.lookup(rootVC, "stateIsActive")
                                ? (calls.callCount(rootVC, "stateIsActive") != 0) : false;
                            const bool fvcBg = calls.lookup(rootVC, "stateIsBackground")
                                ? (calls.callCount(rootVC, "stateIsBackground") != 0) : false;
                            if (!fvcActive && calls.lookup(rootVC, "appOrSceneBecameActive")) {
                                calls.callObject(rootVC, "appOrSceneBecameActive");
                            }
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "FlutterViewController state: view=%{public}.1fx%{public}.1f layer=%{public}s(%{public}.1fx%{public}.1f) drawable=%{public}.1fx%{public}.1f scale=%{public}.2f dev=%{public}p splash=%{public}p dispUI=%{public}d active=%{public}d bg=%{public}d engine=%{public}p engineVC=%{public}p rootVC=%{public}p gpuDisabled=%{public}d fWin=%{public}p fScr=%{public}p",
                                vb.size.width, vb.size.height,
                                fLayerCls ? fLayerCls : "nil",
                                lb.size.width, lb.size.height,
                                ds.width, ds.height, lScale, lDev, splash, int(dispUI),
                                int(fvcActive), int(fvcBg),
                                engine, engineVC, rootVC, int(gpuDisabled), fWin, fScreen);
                        }
                    } else {
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "Posting deferred foreground activation notifications faulted; continuing");
                    }
                    activeProbe = savedProbe;
                }
                session->sceneNeedsFrame.store(true, std::memory_order_release);
            }
        }
        TickGuestDisplayLinks(*session, calls);
        if (hm_ca_renderer_flush_metal_layers()) {
            session->sceneNeedsFrame.store(true, std::memory_order_release);
        }
    }
    // A display-driver wake with no touch pending is a refresh tick: let the
    // timer callbacks that just became due (and any label invalidation they
    // caused) reach the screen. Same guarded path a touch uses.
    const bool standalonePaintAfterTouch =
        !session->fullSimulatorProcess.load(std::memory_order_acquire) && delivered;
    if ((!delivered || standalonePaintAfterTouch) && !HasPendingGuestTouch() && !guestWorker &&
        !session->scenePainting && !session->stopRequested.load(std::memory_order_acquire)) {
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
        const bool hasFrameOutput =
            session->renderer->layerTarget.frames.load(std::memory_order_acquire) > 0 ||
            session->scenePaints.load(std::memory_order_relaxed) > 0;
        if (visible && hasFrameOutput) {
            const uint64_t deliveries = hm_process_timer_delivery_count(session->g_activeProcess);
            const bool timerAdvanced = deliveries != session->sceneLastTimerDelivery;
            const bool standalone = !session->fullSimulatorProcess.load(std::memory_order_acquire);
            bool timerShouldPaint = timerAdvanced;
            if (timerAdvanced) {
                session->sceneLastTimerDelivery = deliveries;
                if (!standalone) {
                    session->sceneNeedsFrame.store(true, std::memory_order_release);
                    hm_frame_schedule_arm_settle(session->frameSchedule);
                } else {
                    timespec nowTs {};
                    if (clock_gettime(CLOCK_MONOTONIC, &nowTs) == 0) {
                        const uint64_t nowNs = uint64_t(nowTs.tv_sec) * 1000000000ULL + nowTs.tv_nsec;
                        const uint64_t lastNs = session->lastPaintEndNs.load(std::memory_order_relaxed);
                        const uint64_t timerMinNs = hm_ca_renderer_is_poisoned() ? 66000000ULL : 33000000ULL;
                        timerShouldPaint = (lastNs == 0) || (nowNs > lastNs && (nowNs - lastNs) >= timerMinNs);
                    }
                    if (timerShouldPaint) {
                        hm_frame_schedule_arm_settle(session->frameSchedule);
                        session->sceneNeedsFrame.store(true, std::memory_order_release);
                    }
                }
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
            } else if (scheduleActive || needsFrame || timerShouldPaint) {
                idleTicks = 0;
            }
            if (timerShouldPaint || scheduleActive || needsFrame || bootWarmup || periodicAsyncCheck) {
                bool recentlyPaintedByUpdateLink = false;
                const bool isStandaloneMode = !session->fullSimulatorProcess.load(std::memory_order_acquire);
                const bool cpuFallback = isStandaloneMode && hm_ca_renderer_is_poisoned();
                if (!needsFrame && !bootWarmup && (isStandaloneMode || session->sceneUpdatePhaseHits[2] > 0)) {
                    timespec nowTs {};
                    if (clock_gettime(CLOCK_MONOTONIC, &nowTs) == 0) {
                        const uint64_t nowNs = uint64_t(nowTs.tv_sec) * 1000000000ULL + nowTs.tv_nsec;
                        const uint64_t lastNs = session->lastPaintEndNs.load(std::memory_order_relaxed);
                        const uint64_t minIntervalNs = cpuFallback
                            ? (scheduleActive ? 33000000ULL : 66000000ULL)
                            : (isStandaloneMode
                                ? (scheduleActive ? 8000000ULL : 16000000ULL)
                                : 10000000ULL);
                        recentlyPaintedByUpdateLink = lastNs != 0 && nowNs > lastNs && (nowNs - lastNs) < minIntervalNs;
                    }
                }
                if (!recentlyPaintedByUpdateLink) {
                    // When OpenGL ES is presenting directly to its own hardware EGLWindowSurface,
                    // skip per-tick CoreAnimation/Vulkan repaints so the full 120Hz budget goes to
                    // GLES. Still run an occasional lightweight refresh (~every 30 ticks) or on
                    // explicit geometry change to keep WebView/statusBar metadata in sync.
                    static thread_local uint32_t glesCaThrottle = 0;
                    const bool glesDirect = hm::probe::kits::IsOpenGLESDirectPresenting();
                    const bool allowCaPaint = !glesDirect ||
                        session->guestSurfaceGeometryChanged.load(std::memory_order_acquire) ||
                        (++glesCaThrottle >= 120);
                    if (allowCaPaint) {
                        glesCaThrottle = 0;
                        // Advance frameSchedule here whenever UIUpdateLink Phase 2 is not
                        // actively ticking so the settle/touch countdown converges to 0
                        // instead of keeping 120Hz repaints armed indefinitely.
                        if (scheduleActive) {
                            bool updateLinkTicking = false;
                            if (session->sceneUpdatePhaseHits[2] > 0) {
                                const uint64_t lastP2 = session->lastUpdatePhase2Ns.load(std::memory_order_relaxed);
                                if (lastP2 != 0) {
                                    timespec p2Ts {};
                                    if (clock_gettime(CLOCK_MONOTONIC, &p2Ts) == 0) {
                                        const uint64_t p2Now = uint64_t(p2Ts.tv_sec) * 1000000000ULL + p2Ts.tv_nsec;
                                        updateLinkTicking = p2Now >= lastP2 && (p2Now - lastP2) < 100000000ULL;
                                    }
                                }
                            }
                            if (!updateLinkTicking) {
                                (void)hm_frame_schedule_advance_update(session->frameSchedule);
                            }
                        }
                        session->sceneNeedsFrame.store(false, std::memory_order_release);
                        session->scenePainting = true;
                        if (!calls.RefreshEstablishedWindow()) session->scenePaintFailures.fetch_add(1, std::memory_order_relaxed);
                        session->scenePainting = false;
                        if (isStandaloneMode) {
                            timespec endTs {};
                            if (clock_gettime(CLOCK_MONOTONIC, &endTs) == 0) {
                                session->lastPaintEndNs.store(
                                    uint64_t(endTs.tv_sec) * 1000000000ULL + endTs.tv_nsec,
                                    std::memory_order_relaxed);
                            }
                        }
                    }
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

void InstallDisplayLinkGuard()
{
    InstallDisplayLinkHooks();
}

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
    // Elevate the guest main UI/render thread to QOS_USER_INTERACTIVE (5) on
    // HarmonyOS so EAS keeps it on the big performance cores during 120Hz scroll.
    auto setUserInteractiveQoS = []() -> int {
        using SetQosFn = int (*)(int);
        static SetQosFn s_setQos = []() -> SetQosFn {
            if (void *qLib = dlopen("libqos.so", RTLD_NOW | RTLD_LOCAL)) {
                return reinterpret_cast<SetQosFn>(::dlsym(qLib, "OH_QoS_SetThreadQoS"));
            }
            return nullptr;
        }();
        return s_setQos ? s_setQos(5) : -1;
    };
    {
        const int rc = setUserInteractiveQoS();
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Guest main thread QoS set to USER_INTERACTIVE rc=%{public}d", rc);
        hm_vpm_pin_perf_cores(0);
    }
    // Display refresh driver: nothing else wakes the guest runloop once its
    // timers are armed, so NSTimer callbacks (whose wait runs inside guest
    // AOT code) and CADisplayLink callbacks (which need a host-driven
    // refresh) never fire and timer-driven UI stays frozen at its first
    // frame. Post one coalesced scene event at the panel cadence while a
    // window is visible and no touch is pending; the event callback paints.
    {
        struct VSyncRange {
            int32_t min;
            int32_t max;
            int32_t expected;
        };
        using VSyncCallback = void (*)(long long timestamp, void *data);
        using VSyncCreateFn = void *(*)(const char *name, unsigned int length);
        using VSyncDestroyFn = void (*)(void *vsync);
        using VSyncRequestFn = int (*)(void *vsync, VSyncCallback cb, void *data);
        using VSyncSetRangeFn = int (*)(void *vsync, VSyncRange *range);
        using VSyncGetPeriodFn = int (*)(void *vsync, long long *period);
        using VSyncDVSyncFn = int (*)(void *vsync, bool enable);
        using SoloistCallback = void (*)(long long timestamp, long long targetTimestamp, void *data);
        using SoloistCreateFn = void *(*)(bool useExclusiveThread);
        using SoloistStartFn = int32_t (*)(void *soloist, SoloistCallback cb, void *data);
        using SoloistStopFn = int32_t (*)(void *soloist);
        using SoloistSetRangeFn = int32_t (*)(void *soloist, VSyncRange *range);

        struct DriverContext {
            GuestSessionState *session = nullptr;
            void *vsync = nullptr;
            void *soloist = nullptr;
            VSyncRequestFn requestFrame = nullptr;
            VSyncSetRangeFn setRange = nullptr;
            VSyncGetPeriodFn getPeriod = nullptr;
            VSyncDVSyncFn dvSync = nullptr;
            VSyncDestroyFn destroy = nullptr;
            SoloistSetRangeFn soloSetRange = nullptr;
            SoloistStopFn soloStop = nullptr;
            std::atomic<bool> highRate {false};
            std::atomic<unsigned> periodLogs {0};
        };
        static DriverContext driverContext {};
        driverContext.session = &session;
        driverContext.highRate.store(false, std::memory_order_relaxed);
        driverContext.periodLogs.store(0, std::memory_order_relaxed);

        pthread_t driver {};
        if (pthread_create(&driver, nullptr, [](void *raw) -> void * {
                auto *ctx = static_cast<DriverContext *>(raw);
                auto &s = *ctx->session;
                {
                    using SetQosFn = int (*)(int);
                    static SetQosFn s_setQos = []() -> SetQosFn {
                        if (void *qLib = dlopen("libqos.so", RTLD_NOW | RTLD_LOCAL)) {
                            return reinterpret_cast<SetQosFn>(::dlsym(qLib, "OH_QoS_SetThreadQoS"));
                        }
                        return nullptr;
                    }();
                    if (s_setQos) {
                        (void)s_setQos(5);
                    }
                    hm_vpm_pin_perf_cores(0);
                }

                // Try OH_DisplaySoloist first on this clean host pthread:
                // HarmonyOS HGM honors OH_DisplaySoloist_SetExpectedFrameRateRange
                // for 120Hz LTPO frame-rate voting.
                if (void *soloLib = dlopen("libnative_display_soloist.so", RTLD_NOW | RTLD_LOCAL)) {
                    auto createFn = reinterpret_cast<SoloistCreateFn>(::dlsym(soloLib, "OH_DisplaySoloist_Create"));
                    auto startFn = reinterpret_cast<SoloistStartFn>(::dlsym(soloLib, "OH_DisplaySoloist_Start"));
                    auto stopFn = reinterpret_cast<SoloistStopFn>(::dlsym(soloLib, "OH_DisplaySoloist_Stop"));
                    auto setRangeFn = reinterpret_cast<SoloistSetRangeFn>(
                        ::dlsym(soloLib, "OH_DisplaySoloist_SetExpectedFrameRateRange"));
                    if (createFn && startFn && setRangeFn) {
                        if (void *soloist = createFn(true)) {
                            ctx->soloist = soloist;
                            ctx->soloSetRange = setRangeFn;
                            ctx->soloStop = stopFn;
                            VSyncRange initR {120, 120, 120};
                            const int rRc = setRangeFn(soloist, &initR);
                            ctx->highRate.store(true, std::memory_order_relaxed);
                            static SoloistCallback onSolo = [](long long ts, long long targetTs, void *ud) {
                                auto *c = static_cast<DriverContext *>(ud);
                                auto &sess = *c->session;
                                if (sess.stopRequested.load(std::memory_order_acquire)) {
                                    if (c->soloStop && c->soloist) c->soloStop(c->soloist);
                                    return;
                                }
                                if (c->periodLogs.fetch_add(1, std::memory_order_relaxed) < 8 && targetTs > ts) {
                                    const double ms = double(targetTs - ts) / 1e6;
                                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                        "OH_DisplaySoloist tick period=%{public}.2fms (%{public}.1fHz)",
                                        ms, ms > 0.1 ? 1000.0 / ms : 0.0);
                                }
                                const bool activeAnim = (sess.frameSchedule &&
                                    hm_frame_schedule_remaining(sess.frameSchedule) > 0) ||
                                    HasPendingGuestTouch();
                                const bool prevHigh = c->highRate.load(std::memory_order_relaxed);
                                if (activeAnim != prevHigh && c->soloSetRange && c->soloist) {
                                    VSyncRange range = activeAnim
                                        ? VSyncRange{120, 120, 120}
                                        : VSyncRange{30, 60, 60};
                                    c->soloSetRange(c->soloist, &range);
                                    c->highRate.store(activeAnim, std::memory_order_relaxed);
                                }
                                auto *process = sess.g_activeProcess;
                                const bool ready = sess.sceneEventSourceReady.load(std::memory_order_acquire);
                                const bool visible = sess.surface && sess.surface->visible;
                                if (process && ready && visible) {
                                    if (hm_process_post_scene_event(process)) {
                                        sess.sceneDisplayDriverPosts.fetch_add(1, std::memory_order_relaxed);
                                    }
                                }
                            };
                            const int sRc = startFn(soloist, onSolo, ctx);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "OH_DisplaySoloist 120Hz driver init guest=%{public}llu rangeRc=%{public}d startRc=%{public}d",
                                (unsigned long long)s.logicalPid, rRc, sRc);
                            if (sRc == 0) return nullptr;
                        }
                    }
                }

                // Second: OH_NativeVSync with DVSync + ExpectedFrameRateRange.
                if (void *vsLib = dlopen("libnative_vsync.so", RTLD_NOW | RTLD_LOCAL)) {
                    auto createFn = reinterpret_cast<VSyncCreateFn>(::dlsym(vsLib, "OH_NativeVSync_Create"));
                    auto reqFn = reinterpret_cast<VSyncRequestFn>(::dlsym(vsLib, "OH_NativeVSync_RequestFrame"));
                    auto destroyFn = reinterpret_cast<VSyncDestroyFn>(::dlsym(vsLib, "OH_NativeVSync_Destroy"));
                    auto setRangeFn = reinterpret_cast<VSyncSetRangeFn>(
                        ::dlsym(vsLib, "OH_NativeVSync_SetExpectedFrameRateRange"));
                    auto getPeriodFn = reinterpret_cast<VSyncGetPeriodFn>(
                        ::dlsym(vsLib, "OH_NativeVSync_GetPeriod"));
                    auto dvSyncFn = reinterpret_cast<VSyncDVSyncFn>(
                        ::dlsym(vsLib, "OH_NativeVSync_DVSyncSwitch"));
                    if (createFn && reqFn) {
                        if (void *vsync = createFn("HarmoniosVSync", 14)) {
                            ctx->vsync = vsync;
                            ctx->requestFrame = reqFn;
                            ctx->setRange = setRangeFn;
                            ctx->getPeriod = getPeriodFn;
                            ctx->dvSync = dvSyncFn;
                            ctx->destroy = destroyFn;
                            int rangeRc = -1;
                            if (setRangeFn) {
                                VSyncRange r {60, 120, 120};
                                rangeRc = setRangeFn(vsync, &r);
                                ctx->highRate.store(true, std::memory_order_relaxed);
                            }
                            if (dvSyncFn) dvSyncFn(vsync, true);
                            static VSyncCallback onVsync = [](long long /*ts*/, void *ud) {
                                auto *c = static_cast<DriverContext *>(ud);
                                auto &sess = *c->session;
                                if (sess.stopRequested.load(std::memory_order_acquire)) {
                                    return;
                                }
                                if (c->getPeriod && c->periodLogs.fetch_add(1, std::memory_order_relaxed) < 8) {
                                    long long periodNs = 0;
                                    if (c->getPeriod(c->vsync, &periodNs) == 0 && periodNs > 0) {
                                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                            "OH_NativeVSync tick period=%{public}.2fms (%{public}.1fHz)",
                                            double(periodNs) / 1e6, 1e9 / double(periodNs));
                                    }
                                }
                                const bool activeAnim = (sess.frameSchedule &&
                                    hm_frame_schedule_remaining(sess.frameSchedule) > 0) ||
                                    HasPendingGuestTouch();
                                const bool prevHigh = c->highRate.load(std::memory_order_relaxed);
                                if (activeAnim != prevHigh && c->setRange && c->vsync) {
                                    VSyncRange range = activeAnim
                                        ? VSyncRange{60, 120, 120}
                                        : VSyncRange{30, 60, 60};
                                    c->setRange(c->vsync, &range);
                                    c->highRate.store(activeAnim, std::memory_order_relaxed);
                                }
                                auto *process = sess.g_activeProcess;
                                const bool ready = sess.sceneEventSourceReady.load(std::memory_order_acquire);
                                const bool visible = sess.surface && sess.surface->visible;
                                if (process && ready && visible) {
                                    if (hm_process_post_scene_event(process)) {
                                        sess.sceneDisplayDriverPosts.fetch_add(1, std::memory_order_relaxed);
                                    }
                                }
                                // Immediately arm the next hardware VSync callback.
                                c->requestFrame(c->vsync, onVsync, c);
                            };
                            const int reqRc = reqFn(vsync, onVsync, ctx);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "OH_NativeVSync 120Hz driver started guest=%{public}llu rangeRc=%{public}d reqRc=%{public}d setRange=%{public}p",
                                (unsigned long long)s.logicalPid, rangeRc, reqRc, (void *)setRangeFn);
                            if (reqRc == 0) {
                                // Keep thread exiting cleanly; callbacks run on OH_NativeVSync's own thread.
                                return nullptr;
                            }
                            if (destroyFn) destroyFn(vsync);
                            ctx->vsync = nullptr;
                        }
                    }
                }

                // Fallback: nanosleep pacing if OH_NativeVSync is unavailable.
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "Display refresh driver (fallback) started guest=%{public}llu",
                    (unsigned long long)s.logicalPid);
                uint64_t lastPost = 0;
                while (!s.stopRequested.load(std::memory_order_acquire)) {
                    struct timespec pause {};
                    pause.tv_sec = 0;
                    const bool activeAnimation = s.frameSchedule &&
                        hm_frame_schedule_remaining(s.frameSchedule) > 0;
                    pause.tv_nsec = activeAnimation ? 7'500'000 : 16'000'000;
                    nanosleep(&pause, nullptr);
                    auto *process = s.g_activeProcess;
                    const bool ready = s.sceneEventSourceReady.load(std::memory_order_acquire);
                    const bool visible = s.surface && s.surface->visible;
                    if (!process || !ready || !visible) continue;
                    if (HasPendingGuestTouch()) continue;
                    if (s.sceneDisplayDriverPosts.load(std::memory_order_relaxed) - lastPost > 2) continue;
                    if (hm_process_post_scene_event(process)) {
                        lastPost = s.sceneDisplayDriverPosts.fetch_add(1, std::memory_order_relaxed) + 1;
                    }
                }
                return nullptr;
            }, &driverContext) == 0) {
            pthread_detach(driver);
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

extern "C" bool hm_scene_post_incoming_url(uint64_t handle, const char *url)
{
    if (!url || !url[0]) return false;
    {
        std::lock_guard<std::mutex> lock(hm::probe::gPendingSceneUrlsMutex);
        if (hm::probe::gPendingSceneUrls.size() >= 32) {
            hm::probe::gPendingSceneUrls.pop_front();
        }
        hm::probe::PendingSceneIncomingUrl item;
        item.handle = handle;
        item.url = url;
        hm::probe::gPendingSceneUrls.push_back(std::move(item));
        hm::probe::gPendingSceneUrlCount.store(
            static_cast<uint32_t>(hm::probe::gPendingSceneUrls.size()),
            std::memory_order_release);
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "hm_scene_post_incoming_url queued handle=%{public}llu url=%{public}s",
        static_cast<unsigned long long>(handle), url);
    return true;
}
#else
extern "C" bool hm_scene_post_incoming_url(uint64_t, const char *) { return false; }
#endif
