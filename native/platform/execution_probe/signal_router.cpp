#include "signal_router.h"
#include <array>
#include <atomic>
#include <cerrno>
#include <mutex>
#ifdef HM_SIGNAL_ROUTER_PIN_MODULE
#include <dlfcn.h>
#endif

namespace hm::probe {
namespace {
std::once_flag initialization;
std::array<struct sigaction, signalCount> originalActions {};
std::atomic<const struct sigaction *> publishedActions {nullptr};
static_assert(decltype(publishedActions)::is_always_lock_free);
GuestSignalHandler installedHandler = nullptr;
int initializationError = 0;
#ifdef HM_SIGNAL_ROUTER_PIN_MODULE
// A process handler must not point into an unloaded feature/runtime library.
// Deliberately retain one loader reference until process exit.
void *runtimePin = nullptr;
#endif
}
const struct sigaction *PreviousGuestSignalAction(int number) noexcept {
    const auto *actions=publishedActions.load(std::memory_order_acquire);
    if (!actions) return nullptr;
    for (size_t i=0;i<signalCount;++i) if (signals[i]==number) return actions+i;
    return nullptr;
}
int EnsureGuestSignalRouter(GuestSignalHandler handler) {
    if (!handler) return EINVAL;
    std::call_once(initialization,[handler] {
        // Snapshot all actions first. The handler never reads memory being
        // rewritten by sigaction, including during partial installation/failure.
        for (size_t i=0;i<signalCount;++i) {
            if (sigaction(signals[i],nullptr,&originalActions[i])) {
                initializationError=errno;return;
            }
            if ((originalActions[i].sa_flags&SA_SIGINFO) && originalActions[i].sa_sigaction==handler) {
                initializationError=EALREADY;return;
            }
        }
#ifdef HM_SIGNAL_ROUTER_PIN_MODULE
        Dl_info origin {};
        if (!dladdr(reinterpret_cast<void *>(&EnsureGuestSignalRouter),&origin)||!origin.dli_fname||
                !(runtimePin=dlopen(origin.dli_fname,RTLD_NOW|RTLD_NOLOAD))) {
            initializationError=ENOENT;return;
        }
#endif
        publishedActions.store(originalActions.data(),std::memory_order_release);
        struct sigaction action {};
        action.sa_sigaction=handler;action.sa_flags=SA_SIGINFO;sigemptyset(&action.sa_mask);
        size_t count=0;
        for (;count<signalCount;++count) if (sigaction(signals[count],&action,nullptr)) break;
        if (count!=signalCount) {
            initializationError=errno;
            while (count) {--count;sigaction(signals[count],&originalActions[count],nullptr);}
            return; // No retries: published snapshots remain immutable.
        }
        installedHandler=handler;
    });
    if (initializationError) return initializationError;
    if (handler!=installedHandler) return EINVAL;
    for (const auto number:signals) {
        struct sigaction current {};
        if (sigaction(number,nullptr,&current)) return errno;
        if (!(current.sa_flags&SA_SIGINFO)||current.sa_sigaction!=handler) return EBUSY;
    }
    return 0;
}
} // namespace hm::probe
