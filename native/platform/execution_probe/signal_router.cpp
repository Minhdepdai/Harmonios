#include "signal_router.h"
#include <array>
#include <atomic>
#include <cerrno>
#include <cstring>
#include <mutex>
#include <string_view>
#ifdef HM_SIGNAL_ROUTER_PIN_MODULE
#include <dlfcn.h>
#endif
#if (defined(__OHOS__) || defined(__ANDROID__)) && defined(__aarch64__) && defined(HM_SIGNAL_ROUTER_PIN_MODULE)
#include <cstdint>
#include <fcntl.h>
#include "hm_log.h"
#include <sys/syscall.h>
#include <unistd.h>
#endif

namespace hm::probe {
namespace {
std::once_flag initialization;
std::array<struct sigaction, signalCount> originalActions {};
std::atomic<const struct sigaction *> publishedActions {nullptr};
static_assert(decltype(publishedActions)::is_always_lock_free);
GuestSignalHandler installedHandler = nullptr;
GuestBreakpointFilter installedFilter = nullptr;
int initializationError = 0;
#ifdef HM_SIGNAL_ROUTER_PIN_MODULE
// A process handler must not point into an unloaded feature/runtime library.
// Deliberately retain one loader reference until process exit.
void *runtimePin = nullptr;
#endif

#if (defined(__OHOS__) || defined(__ANDROID__)) && defined(__aarch64__) && defined(HM_SIGNAL_ROUTER_PIN_MODULE)
// AArch64 OHOS rt_sigaction uses the kernel mask and an explicit restorer.
// Preserve the action's mask, flags and restorer when changing its entry.
struct KernelSignalAction {
    GuestSignalHandler handler;
    unsigned long flags;
    void (*restorer)();
    uint64_t mask;
};
static_assert(sizeof(KernelSignalAction) == 32 && offsetof(KernelSignalAction, mask) == 24);

struct BreakpointRoute {
    GuestSignalHandler systemHandler;
    GuestSignalHandler guestHandler;
    GuestBreakpointFilter filter;
};
BreakpointRoute breakpointRoute {};
std::atomic<const BreakpointRoute *> publishedBreakpointRoute {nullptr};
static_assert(decltype(publishedBreakpointRoute)::is_always_lock_free);

struct DirectFaultRoute {
    GuestSignalHandler systemHandler = nullptr;
    GuestSignalHandler guestHandler = nullptr;
};
DirectFaultRoute segvRoute {};
std::atomic<const DirectFaultRoute *> publishedSegvRoute {nullptr};
static_assert(decltype(publishedSegvRoute)::is_always_lock_free);

DirectFaultRoute busRoute {};
std::atomic<const DirectFaultRoute *> publishedBusRoute {nullptr};
DirectFaultRoute illRoute {};
std::atomic<const DirectFaultRoute *> publishedIllRoute {nullptr};

void RouteSegv(int number, siginfo_t *info, void *context)
{
    if (TryFastGuestCacheDataFault(info, context)) return;
    const auto &route = *publishedSegvRoute.load(std::memory_order_acquire);
    if (IsGuestProbeActive()) {
        const int savedErrno = errno;
        route.guestHandler(number, info, context);
        errno = savedErrno;
        return;
    }
    route.systemHandler(number, info, context);
}

void RouteBus(int number, siginfo_t *info, void *context)
{
    const auto &route = *publishedBusRoute.load(std::memory_order_acquire);
    if (IsGuestProbeActive()) {
        const int savedErrno = errno;
        route.guestHandler(number, info, context);
        errno = savedErrno;
        return;
    }
    route.systemHandler(number, info, context);
}

void RouteIll(int number, siginfo_t *info, void *context)
{
    const auto &route = *publishedIllRoute.load(std::memory_order_acquire);
    if (IsGuestProbeActive()) {
        const int savedErrno = errno;
        route.guestHandler(number, info, context);
        errno = savedErrno;
        return;
    }
    route.systemHandler(number, info, context);
}

void InstallDirectFaultRoute(
    int signo,
    GuestSignalHandler guestHandler,
    GuestSignalHandler wrapper,
    DirectFaultRoute &slot,
    std::atomic<const DirectFaultRoute *> &published,
    const char *label)
{
    KernelSignalAction action {};
    if (syscall(SYS_rt_sigaction, signo, nullptr, &action, sizeof(action.mask)) != 0 ||
            !(action.flags & SA_SIGINFO) || (action.flags & SA_RESETHAND) ||
            reinterpret_cast<uintptr_t>(action.handler) <= 1 || action.handler == guestHandler) {
        return;
    }
    slot = {action.handler, guestHandler};
    published.store(&slot, std::memory_order_release);
    action.handler = wrapper;
    const auto result = syscall(SYS_rt_sigaction, signo, &action, nullptr, sizeof(action.mask));
    OH_LOG_Print(LOG_APP, result == 0 ? LOG_INFO : LOG_WARN, 0x484d, "HarmoniosSignal",
        "Guest %{public}s direct route installed=%{public}d", label, int(result == 0));
}

void InstallSegvDataFaultRoute(GuestSignalHandler handler)
{
    InstallDirectFaultRoute(SIGSEGV, handler, RouteSegv, segvRoute, publishedSegvRoute, "SIGSEGV");
    InstallDirectFaultRoute(SIGBUS, handler, RouteBus, busRoute, publishedBusRoute, "SIGBUS");
    InstallDirectFaultRoute(SIGILL, handler, RouteIll, illRoute, publishedIllRoute, "SIGILL");
}

void RouteBreakpoint(int number, siginfo_t *info, void *context)
{
    if (TryFastGuestTlsBreakpoint(info, context)) return;
    // Published before the kernel can call this wrapper. Immutable after that.
    const auto &route = *publishedBreakpointRoute.load(std::memory_order_acquire);
    const bool matched = route.filter(info, context);
    if (!matched) {
        if (IsGuestProbeActive()) {
            const auto pc = context ? static_cast<const ucontext_t *>(context)->uc_mcontext.pc : 0;
            const auto siAddr = info ? reinterpret_cast<uintptr_t>(info->si_addr) : 0;
            const int siCode = info ? info->si_code : -1;
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                "RouteBreakpoint fallback via IsGuestProbeActive: pc=0x%{public}llx si_addr=0x%{public}llx si_code=%{public}d",
                (unsigned long long)pc, (unsigned long long)siAddr, siCode);
            const int savedErrno = errno;
            route.guestHandler(number, info, context);
            errno = savedErrno;
            return;
        }
        route.systemHandler(number, info, context);
        return;
    }
    // ProbeSignal may use host calls for diagnostics during the first traps.
    const int savedErrno = errno;
    route.guestHandler(number, info, context);
    errno = savedErrno;
}

void InstallBreakpointRoute(GuestSignalHandler handler, GuestBreakpointFilter filter)
{
    if (!filter) return;
    const auto scope = [] {
        const int fd = open("/data/storage/el2/base/files/harmonios-fast-sigtrap",
            O_RDONLY | O_CLOEXEC);
        // Enable fast SIGTRAP routing by default (native-input scope) so fresh
        // installs avoid HarmonyOS sigchain overhead on every guest TLS read.
        if (fd < 0) return 2;
        char value[16] {};
        const auto count = read(fd, value, sizeof(value) - 1);
        close(fd);
        if (count < 1 || value[0] != '1') return 0;
        size_t length = static_cast<size_t>(count);
        while (length > 0 && (value[length - 1] == '\n' || value[length - 1] == '\r')) --length;
        const std::string_view mode {value, length};
        if (mode == "1:continuous") return 3;
        if (mode == "1:input") return 2;
        if (mode != "1") return 0;
        return 1;
    }();
    if (!scope) return;
    ConfigureGuestBreakpointScope(scope);

    KernelSignalAction action {};
    if (syscall(SYS_rt_sigaction, SIGTRAP, nullptr, &action, sizeof(action.mask)) != 0 ||
            !(action.flags & SA_SIGINFO) || (action.flags & SA_RESETHAND) ||
            reinterpret_cast<uintptr_t>(action.handler) <= 1 || action.handler == handler) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
            "Guest TLS breakpoint route unavailable; using signal chain");
        return;
    }
    breakpointRoute = {action.handler, handler, filter};
    publishedBreakpointRoute.store(&breakpointRoute, std::memory_order_release);
    action.handler = RouteBreakpoint;
    const auto result = syscall(SYS_rt_sigaction, SIGTRAP, &action, nullptr, sizeof(action.mask));
    OH_LOG_Print(LOG_APP, result == 0 ? LOG_INFO : LOG_WARN, 0x484d, "HarmoniosSignal",
        "Guest TLS breakpoint route installed=%{public}d scope=%{public}s", int(result == 0),
        GuestBreakpointScope() == 3 ? "continuous-updates" :
        GuestBreakpointScope() == 2 ? "native-input" : "before-first-apple-frame");
}
#endif
}
const struct sigaction *PreviousGuestSignalAction(int number) noexcept {
    const auto *actions=publishedActions.load(std::memory_order_acquire);
    if (!actions) return nullptr;
    for (size_t i=0;i<signalCount;++i) if (signals[i]==number) return actions+i;
    return nullptr;
}
int EnsureGuestSignalRouter(GuestSignalHandler handler, GuestBreakpointFilter filter) {
    if (!handler) return EINVAL;
    std::call_once(initialization,[handler,filter] {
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
        installedFilter=filter;
#if (defined(__OHOS__) || defined(__ANDROID__)) && defined(__aarch64__) && defined(HM_SIGNAL_ROUTER_PIN_MODULE)
        InstallBreakpointRoute(handler, filter);
        InstallSegvDataFaultRoute(handler);
#endif
    });
    if (initializationError) return initializationError;
    if (handler!=installedHandler || filter!=installedFilter) return EINVAL;
    for (const auto number:signals) {
        struct sigaction current {};
        if (sigaction(number,nullptr,&current)) return errno;
        if (!(current.sa_flags&SA_SIGINFO)||current.sa_sigaction!=handler) return EBUSY;
    }
#if (defined(__OHOS__) || defined(__ANDROID__)) && defined(__aarch64__) && defined(HM_SIGNAL_ROUTER_PIN_MODULE)
    {
        // Re-verify kernel rt_sigaction routes in case a dynamically loaded host
        // library (e.g. V8 JSVM or system middleware) replaced SIGTRAP/SIGSEGV.
        auto ensureRoute = [&](int signo, GuestSignalHandler wrapper, const char *label) {
            KernelSignalAction cur {};
            if (syscall(SYS_rt_sigaction, signo, nullptr, &cur, sizeof(cur.mask)) == 0 &&
                cur.handler != wrapper) {
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                    "Kernel %{public}s handler was replaced (%p != %p); restoring direct route",
                    label, reinterpret_cast<void *>(cur.handler), reinterpret_cast<void *>(wrapper));
                cur.handler = wrapper;
                (void)syscall(SYS_rt_sigaction, signo, &cur, nullptr, sizeof(cur.mask));
            }
        };
        if (publishedBreakpointRoute.load(std::memory_order_acquire)) {
            ensureRoute(SIGTRAP, RouteBreakpoint, "SIGTRAP");
        }
        if (publishedSegvRoute.load(std::memory_order_acquire)) {
            ensureRoute(SIGSEGV, RouteSegv, "SIGSEGV");
        }
        if (publishedBusRoute.load(std::memory_order_acquire)) {
            ensureRoute(SIGBUS, RouteBus, "SIGBUS");
        }
        if (publishedIllRoute.load(std::memory_order_acquire)) {
            ensureRoute(SIGILL, RouteIll, "SIGILL");
        }
    }
#endif
    return 0;
}
} // namespace hm::probe
