#include "internal.h"
#include <cmath>

namespace hm::probe {
namespace {
struct GuestTouchEvent { int32_t type; double x, y; };
std::mutex guestTouchMutex;
std::deque<GuestTouchEvent> guestTouchQueue;
} // namespace

extern "C" void hm_set_guest_safe_area(double top, double left, double bottom, double right)
{
    g_safeTop.store(top, std::memory_order_release);
    g_safeLeft.store(left, std::memory_order_release);
    g_safeBottom.store(bottom, std::memory_order_release);
    g_safeRight.store(right, std::memory_order_release);
}
extern "C" bool hm_dispatch_guest_touch(int32_t type, double x, double y)
{
    if (type < 0 || type > 3 || !std::isfinite(x) || !std::isfinite(y)) return false;
    std::lock_guard<std::mutex> lock(guestTouchMutex);
    if (type == 2 && !guestTouchQueue.empty() && guestTouchQueue.back().type == 2) {
        guestTouchQueue.back() = {type, x, y};
    } else {
        if (guestTouchQueue.size() >= 64) guestTouchQueue.pop_front();
        guestTouchQueue.push_back({type, x, y});
    }
    return true;
}

extern "C" void hm_cancel_execution_probe()
{
    if (g_activeProcess) hm_process_stop_threads(g_activeProcess);
    std::lock_guard<std::mutex> lock(guestTouchMutex);
    guestTouchQueue.clear();
}

} // namespace hm::probe
