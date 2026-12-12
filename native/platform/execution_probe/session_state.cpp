#include "session_state.h"
#include "../../graphics/ca_renderer_state.h"
#include "../../graphics/harmony_surface_state.h"
namespace hm::probe {
namespace {
GuestSessionState legacySession;
thread_local GuestSessionState *selectedSession=nullptr;
thread_local pthread_mutex_t *heldGate=nullptr;
thread_local uint32_t darwinWaitReleaseDepth=0;
}
thread_local bool guestGateHeld=false;
GuestSessionState::GuestSessionState()
    : renderer(std::make_unique<hm::graphics::RendererSessionState>()),
      surface(std::make_unique<hm::graphics::GuestSurfaceState>()),
      frameSchedule(hm_frame_schedule_create()), guestTouchQueue(hm_touch_queue_create()) {}
GuestSessionState::~GuestSessionState() {
    hm_touch_queue_destroy(guestTouchQueue);
    hm_frame_schedule_destroy(frameSchedule);
    pthread_mutex_destroy(&guestGate);
}
GuestSessionState &LegacySession() noexcept { return legacySession; }
GuestSessionState &CurrentSession() noexcept { return selectedSession ? *selectedSession : legacySession; }
GuestSessionScope::GuestSessionScope(GuestSessionState &session) noexcept : previous_(selectedSession) { selectedSession=&session; }
GuestSessionScope::~GuestSessionScope() { selectedSession=previous_; }
void SetSessionProcess(HmProcess *process) {
    auto &session=CurrentSession();
    std::lock_guard<std::mutex> lock(session.sceneEventMutex);
    session.g_activeProcess=process;
}
extern "C" void GuestWaitLeave() {
    if (guestGateHeld) {
        guestGateHeld=false;
        auto *gate=heldGate;heldGate=nullptr;
        pthread_mutex_unlock(gate);
    }
}
extern "C" void GuestWaitEnter() {
    if (!guestGateHeld) {
        auto *gate=&CurrentSession().guestGate;
        pthread_mutex_lock(gate);heldGate=gate;guestGateHeld=true;
    }
}
extern "C" void DarwinWaitLeave() {
    if (guestGateHeld) {
        ++darwinWaitReleaseDepth;
        GuestWaitLeave();
    }
}
extern "C" void DarwinWaitEnter() {
    if (darwinWaitReleaseDepth > 0) {
        --darwinWaitReleaseDepth;
        GuestWaitEnter();
    }
}
} // namespace hm::probe
