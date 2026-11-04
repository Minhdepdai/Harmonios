#include "internal.h"
#include <cmath>

namespace hm::probe {
namespace {
struct GuestTouchEvent { int32_t type; double x, y; };
std::mutex guestTouchMutex;
std::deque<GuestTouchEvent> guestTouchQueue;
} // namespace

bool HasPendingGuestTouch()
{
    return g_guestTouchPending.load(std::memory_order_acquire);
}

bool PopGuestTouch(int32_t &type, double &x, double &y)
{
    std::lock_guard<std::mutex> lock(guestTouchMutex);
    if (guestTouchQueue.empty()) {
        g_guestTouchPending.store(false, std::memory_order_release);
        if (g_activeProcess) hm_process_set_touch_pending(g_activeProcess, false);
        return false;
    }
    const auto ev = guestTouchQueue.front();
    guestTouchQueue.pop_front();
    type = ev.type;
    x = ev.x;
    y = ev.y;
    const bool hasMore = !guestTouchQueue.empty();
    g_guestTouchPending.store(hasMore, std::memory_order_release);
    if (!hasMore && g_activeProcess) hm_process_set_touch_pending(g_activeProcess, false);
    return true;
}

extern "C" void hm_set_guest_safe_area(double top, double left, double bottom, double right)
{
    g_safeTop.store(top, std::memory_order_release);
    g_safeLeft.store(left, std::memory_order_release);
    g_safeBottom.store(bottom, std::memory_order_release);
    g_safeRight.store(right, std::memory_order_release);
}
extern "C" void hm_guest_surface_geometry_changed(double pixelRatio)
{
    if (std::isfinite(pixelRatio) && pixelRatio > 0)
        hostSurfacePixelRatio.store(pixelRatio, std::memory_order_release);
    guestSurfaceGeometryChanged.store(true, std::memory_order_release);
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
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosTouch",
        "hm_dispatch_guest_touch: type=%{public}d x=%{public}f y=%{public}f g_activeProcess=%{public}p",
        type, x, y, g_activeProcess);
    std::lock_guard<std::mutex> lock(guestTouchMutex);
    if (type == 2 && !guestTouchQueue.empty() && guestTouchQueue.back().type == 2) {
        guestTouchQueue.back() = {type, x, y};
    } else {
        if (guestTouchQueue.size() >= 64) guestTouchQueue.pop_front();
        guestTouchQueue.push_back({type, x, y});
    }
    g_guestTouchPending.store(true, std::memory_order_release);
    if (g_activeProcess) hm_process_set_touch_pending(g_activeProcess, true);
    return true;
}

extern "C" void hm_cancel_execution_probe()
{
    if (g_activeProcess) {
        hm_process_set_touch_pending(g_activeProcess, false);
        hm_process_stop_threads(g_activeProcess);
    }
    g_guestTouchPending.store(false, std::memory_order_release);
    g_establishedWindow.store(0, std::memory_order_release);
    std::lock_guard<std::mutex> lock(guestTouchMutex);
    guestTouchQueue.clear();
}

} // namespace hm::probe
