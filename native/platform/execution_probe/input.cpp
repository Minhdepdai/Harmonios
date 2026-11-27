#include "internal.h"
#include <cmath>
#include <ctime>

namespace hm::probe {

// Defined in scene_refresh.cpp: joins the asynchronous presenter thread.
void StopPresentWorker(GuestSessionState &session);

bool HasPendingGuestTouch()
{
    return CurrentSession().g_guestTouchPending.load(std::memory_order_acquire);
}

bool PopGuestTouch(GuestTouchEvent &event)
{
    std::lock_guard<std::mutex> lock(CurrentSession().guestTouchMutex);
    if (CurrentSession().guestTouchQueue.empty()) {
        CurrentSession().g_guestTouchPending.store(false, std::memory_order_release);
        if (CurrentSession().g_activeProcess) hm_process_set_touch_pending(CurrentSession().g_activeProcess, false);
        return false;
    }
    event = CurrentSession().guestTouchQueue.front();
    CurrentSession().guestTouchQueue.pop_front();
    const bool hasMore = !CurrentSession().guestTouchQueue.empty();
    CurrentSession().g_guestTouchPending.store(hasMore, std::memory_order_release);
    if (!hasMore && CurrentSession().g_activeProcess) hm_process_set_touch_pending(CurrentSession().g_activeProcess, false);
    return true;
}

extern "C" void hm_set_guest_safe_area(double top, double left, double bottom, double right)
{
    CurrentSession().g_safeTop.store(top, std::memory_order_release);
    CurrentSession().g_safeLeft.store(left, std::memory_order_release);
    CurrentSession().g_safeBottom.store(bottom, std::memory_order_release);
    CurrentSession().g_safeRight.store(right, std::memory_order_release);
}
extern "C" void hm_guest_surface_geometry_changed(double pixelRatio)
{
    if (std::isfinite(pixelRatio) && pixelRatio > 0)
        CurrentSession().hostSurfacePixelRatio.store(pixelRatio, std::memory_order_release);
    CurrentSession().guestSurfaceGeometryChanged.store(true, std::memory_order_release);
    CurrentSession().sceneNeedsFrame.store(true, std::memory_order_release);
    std::lock_guard<std::mutex> lock(CurrentSession().guestTouchMutex);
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
extern "C" bool hm_dispatch_guest_touch(int32_t type, double x, double y)
{
    if (type < 0 || type > 3 || !std::isfinite(x) || !std::isfinite(y)) return false;
    timespec now {};
    if (clock_gettime(CLOCK_MONOTONIC, &now)) return false;
    const GuestTouchEvent event {type, x, y, uint64_t(now.tv_sec) * 1000000000ULL + now.tv_nsec};
    std::lock_guard<std::mutex> lock(CurrentSession().guestTouchMutex);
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
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosTouch",
        "hm_dispatch_guest_touch: type=%{public}d x=%{public}f y=%{public}f ns=%{public}llu process=%{public}p",
        type, x, y, (unsigned long long)event.timestampNs, CurrentSession().g_activeProcess);
    if (type == 2 && !CurrentSession().guestTouchQueue.empty() && CurrentSession().guestTouchQueue.back().type == 2) {
        CurrentSession().guestTouchQueue.back() = event;
    } else {
        if (CurrentSession().guestTouchQueue.size() >= 64) CurrentSession().guestTouchQueue.pop_front();
        CurrentSession().guestTouchQueue.push_back(event);
    }
    CurrentSession().g_guestTouchPending.store(true, std::memory_order_release);
    if (CurrentSession().g_activeProcess) {
        if (CurrentSession().sceneEventSourceReady.load(std::memory_order_acquire))
            hm_process_post_scene_event(CurrentSession().g_activeProcess);
        else
            hm_process_set_touch_pending(CurrentSession().g_activeProcess, true);
    }
    return true;
}

extern "C" void hm_cancel_execution_probe()
{
    std::lock_guard<std::mutex> lock(CurrentSession().guestTouchMutex);
    if (CurrentSession().g_activeProcess) {
        hm_process_set_touch_pending(CurrentSession().g_activeProcess, false);
        hm_process_stop_threads(CurrentSession().g_activeProcess);
    }
    CurrentSession().g_guestTouchPending.store(false, std::memory_order_release);
    CurrentSession().g_establishedWindow.store(0, std::memory_order_release);
    CurrentSession().guestTouchQueue.clear();
}

bool DispatchSessionTouch(GuestSessionState &session,int32_t type,double x,double y) {
    GuestSessionScope scope(session);return hm_dispatch_guest_touch(type,x,y);
}
void CancelGuestSession(GuestSessionState &session) {
    // Join the presenter before the surface goes away.
    StopPresentWorker(session);
    GuestSessionScope scope(session);hm_cancel_execution_probe();
}
} // namespace hm::probe
