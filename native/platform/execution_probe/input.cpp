#include "internal.h"
#include "kits/audio/audio_kit.h"
#include <cmath>
#include <ctime>

namespace hm::probe {

// Defined in scene_refresh.cpp: joins the asynchronous presenter thread.
void StopPresentWorker(GuestSessionState &session);

bool HasPendingGuestTouch()
{
    return hm_touch_queue_has_pending(CurrentSession().guestTouchQueue);
}

bool PopGuestTouch(GuestTouchEvent &event)
{
    const bool popped = hm_touch_queue_pop(CurrentSession().guestTouchQueue, &event);
    if (!HasPendingGuestTouch()) {
        if (CurrentSession().g_activeProcess) hm_process_set_touch_pending(CurrentSession().g_activeProcess, false);
    }
    return popped;
}

extern "C" void hm_set_guest_interface_style(int32_t style)
{
    CurrentSession().interfaceStyle.store(style, std::memory_order_release);
}

extern "C" void hm_set_guest_safe_area(double top, double left, double bottom, double right)
{
    auto &session = CurrentSession();
    const bool changed = (session.g_safeTop.exchange(top, std::memory_order_acq_rel) != top) |
        (session.g_safeLeft.exchange(left, std::memory_order_acq_rel) != left) |
        (session.g_safeBottom.exchange(bottom, std::memory_order_acq_rel) != bottom) |
        (session.g_safeRight.exchange(right, std::memory_order_acq_rel) != right);
    if (!changed) return;
    session.guestSafeAreaDirty.store(true, std::memory_order_release);
    std::lock_guard<std::mutex> lock(session.sceneEventMutex);
    if (session.sceneEventSourceReady.load(std::memory_order_acquire) && session.g_activeProcess)
        hm_process_post_scene_event(session.g_activeProcess);
}
extern "C" void hm_guest_surface_geometry_changed(double pixelRatio)
{
    if (std::isfinite(pixelRatio) && pixelRatio > 0)
        CurrentSession().hostSurfacePixelRatio.store(pixelRatio, std::memory_order_release);
    CurrentSession().guestSurfaceGeometryChanged.store(true, std::memory_order_release);
    CurrentSession().sceneNeedsFrame.store(true, std::memory_order_release);
    hm_frame_schedule_request(CurrentSession().frameSchedule);
    std::lock_guard<std::mutex> lock(CurrentSession().sceneEventMutex);
    if (CurrentSession().sceneEventSourceReady.load(std::memory_order_acquire) && CurrentSession().g_activeProcess)
        hm_process_post_scene_event(CurrentSession().g_activeProcess);
}
extern "C" bool hm_graphics_wait_leave()
{
#if defined(__aarch64__)
    const bool held = guestGateHeld;
    if (held) GuestWaitLeave();
    return held;
#else
    return false;
#endif
}
extern "C" void hm_graphics_wait_enter()
{
#if defined(__aarch64__)
    GuestWaitEnter();
#endif
}
extern "C" bool hm_dispatch_guest_touch_with_id(int32_t type, double x, double y, int32_t pointerId)
{
    if (type < 0 || type > 3 || !std::isfinite(x) || !std::isfinite(y)) return false;
    timespec now {};
    if (clock_gettime(CLOCK_MONOTONIC, &now)) return false;
    const GuestTouchEvent event {type, pointerId, x, y, uint64_t(now.tv_sec) * 1000000000ULL + now.tv_nsec};
    std::lock_guard<std::mutex> lock(CurrentSession().sceneEventMutex);
    auto &session = CurrentSession();
    PointerInputState *pState = nullptr;
    for (auto &slot : session.pointerStates) {
        if (slot.active && slot.pointerId == pointerId) {
            pState = &slot;
            break;
        }
    }
    if (type == 0) {
        if (!pState) {
            for (auto &slot : session.pointerStates) {
                if (!slot.active) {
                    pState = &slot;
                    break;
                }
            }
            if (!pState) pState = &session.pointerStates[0];
        }
        pState->active = true;
        pState->moved = false;
        pState->longPressSent = false;
        pState->pointerId = pointerId;
        pState->downNs = event.timestampNs;
        pState->downX = pState->lastX = x;
        pState->downY = pState->lastY = y;
        session.touchActive = true;
        session.touchMoved = false;
        session.touchLongPressSent = false;
        session.touchDownNs = event.timestampNs;
        session.touchDownX = session.touchLastX = x;
        session.touchDownY = session.touchLastY = y;
    } else if (type == 2) {
        if (pState && pState->active) {
            const double dxDown = x - pState->downX;
            const double dyDown = y - pState->downY;
            const bool textLongPressReady =
                session.guestTextFocused.load(std::memory_order_acquire) &&
                !pState->longPressSent &&
                event.timestampNs >= pState->downNs + 280000000ULL;
            if (textLongPressReady) {
                pState->longPressSent = true;
                pState->lastX = x;
                pState->lastY = y;
            } else {
                if (!pState->moved && (dxDown * dxDown + dyDown * dyDown) < 1.0) {
                    return true;
                }
                if (pState->moved &&
                        std::fabs(x - pState->lastX) < 0.01 &&
                        std::fabs(y - pState->lastY) < 0.01) {
                    return true;
                }
                pState->moved = true;
                pState->lastX = x;
                pState->lastY = y;
            }
        }
    } else {
        if (pState) {
            pState->active = false;
            pState->moved = false;
            pState->longPressSent = false;
        }
        bool anyActive = false;
        for (const auto &slot : session.pointerStates) {
            if (slot.active) { anyActive = true; break; }
        }
        if (!anyActive) {
            session.touchActive = false;
            session.touchMoved = false;
            session.touchLongPressSent = false;
        }
    }
    // First touch arms the pager-fault address table: boot already fills
    // the 16 slots with one-shot page faults, so clear them here to make
    // the table and overflow counter describe the touch-triggered phase.
    if (!CurrentSession().dataFaultTableArmed.exchange(true, std::memory_order_acq_rel)) {
        for (unsigned i = 0; i < 16; ++i) {
            CurrentSession().dataFaultAddressOffsets[i].store(0, std::memory_order_relaxed);
            CurrentSession().dataFaultAddressHits[i].store(0, std::memory_order_relaxed);
        }
        CurrentSession().dataFaultAddressCount.store(0, std::memory_order_relaxed);
        CurrentSession().dataFaultAddressOverflow.store(0, std::memory_order_relaxed);
        for (unsigned i = 0; i < 64; ++i) {
            CurrentSession().trapSiteOffsets[i].store(0, std::memory_order_relaxed);
            CurrentSession().trapSiteHits[i].store(0, std::memory_order_relaxed);
        }
        CurrentSession().trapSiteCount.store(0, std::memory_order_relaxed);
    }
    if (type != 2) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosTouch",
            "hm_dispatch_guest_touch: type=%{public}d id=%{public}d x=%{public}f y=%{public}f ns=%{public}llu process=%{public}p",
            type, pointerId, x, y, (unsigned long long)event.timestampNs, CurrentSession().g_activeProcess);
    }
    if (type == 0 || type == 1 || type == 2) hm_frame_schedule_arm_touch(CurrentSession().frameSchedule);
    hm_touch_queue_push(CurrentSession().guestTouchQueue, event);
    if (CurrentSession().g_activeProcess) {
        if (CurrentSession().sceneEventSourceReady.load(std::memory_order_acquire))
            hm_process_post_scene_event(CurrentSession().g_activeProcess);
        else
            hm_process_set_touch_pending(CurrentSession().g_activeProcess, true);
    }
    return true;
}

extern "C" bool hm_dispatch_guest_touch(int32_t type, double x, double y)
{
    return hm_dispatch_guest_touch_with_id(type, x, y, 0);
}

extern "C" void hm_cancel_execution_probe()
{
    std::lock_guard<std::mutex> lock(CurrentSession().sceneEventMutex);
    if (CurrentSession().g_activeProcess) {
        hm_process_set_touch_pending(CurrentSession().g_activeProcess, false);
        hm_process_stop_threads(CurrentSession().g_activeProcess);
    }
    CurrentSession().g_establishedWindow.store(0, std::memory_order_release);
    CurrentSession().touchActive = false;
    CurrentSession().touchMoved = false;
    for (auto &slot : CurrentSession().pointerStates) slot = {};
    for (auto &slot : CurrentSession().activeTouches) slot = {};
    CurrentSession().persistentTouch = nullptr;
    hm_touch_queue_clear(CurrentSession().guestTouchQueue);
}

bool DispatchSessionTouch(GuestSessionState &session,int32_t type,double x,double y,int32_t pointerId) {
    GuestSessionScope scope(session);return hm_dispatch_guest_touch_with_id(type,x,y,pointerId);
}
void CancelGuestSession(GuestSessionState &session) {
    // Join the presenter before the surface goes away.
    StopPresentWorker(session);
    GuestSessionScope scope(session);
    kits::ResetAudioKit();
    hm_cancel_execution_probe();
}
} // namespace hm::probe
