#include <setjmp.h>
#include <csetjmp>
#include "internal.h"
#include "session_state.h"
#include "../../graphics/ca_renderer_state.h"
#include "../../graphics/harmony_surface_state.h"
namespace hm::probe {
namespace {
GuestSessionState legacySession;
thread_local GuestSessionState *selectedSession=nullptr;
thread_local pthread_mutex_t *heldGate=nullptr;
}
thread_local bool guestGateHeld=false;
GuestSessionState::GuestSessionState() : renderer(std::make_unique<hm::graphics::RendererSessionState>()),surface(std::make_unique<hm::graphics::GuestSurfaceState>()) {}
GuestSessionState::~GuestSessionState() { pthread_mutex_destroy(&guestGate); }
GuestSessionState &LegacySession() noexcept { return legacySession; }
GuestSessionState &CurrentSession() noexcept { return selectedSession ? *selectedSession : legacySession; }
GuestSessionScope::GuestSessionScope(GuestSessionState &session) noexcept : previous_(selectedSession) { selectedSession=&session; }
GuestSessionScope::~GuestSessionScope() { selectedSession=previous_; }

GuestExecutionScope::GuestExecutionScope(GuestSessionState &session) noexcept
    : previousSession_(selectedSession), jump_(new sigjmp_buf),
      previousProbe_(activeProbe), previousGuest_(activeGuest),
      previousApp_(activeApp), previousProcess_(activeProcess),
      previousBegin_(guestBegin), previousEnd_(guestEnd), faulted_(false)
{
    selectedSession = &session;
    // The handlers check these to decide whether a fault is a guest fault they
    // may handle at all.
    activeGuest = session.g_activeGuest ? session.g_activeGuest : activeGuest;
    // activeApp is the app image header; the guest main thread owns it and
    // the worker does not need it for rendering, so leave it as it was.
    activeProcess = session.g_activeProcess ? session.g_activeProcess : activeProcess;
    if (activeGuest) {
        guestBegin = reinterpret_cast<uintptr_t>(activeGuest->base);
        guestEnd = guestBegin + activeGuest->span;
    }
    activeProbe = static_cast<sigjmp_buf *>(jump_);
}

GuestExecutionScope::~GuestExecutionScope()
{
    activeProbe = static_cast<sigjmp_buf *>(previousProbe_);
    activeGuest = static_cast<const HmCacheImage *>(previousGuest_);
    activeApp = static_cast<const uint8_t *>(previousApp_);
    activeProcess = static_cast<HmProcess *>(previousProcess_);
    guestBegin = previousBegin_;
    guestEnd = previousEnd_;
    selectedSession = previousSession_;
    delete static_cast<sigjmp_buf *>(jump_);
}
void SetSessionProcess(HmProcess *process) {
    auto &session=CurrentSession();
    std::lock_guard<std::mutex> lock(session.guestTouchMutex);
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
} // namespace hm::probe
