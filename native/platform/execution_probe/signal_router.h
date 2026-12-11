#pragma once
#include <cstddef>
#include <signal.h>

namespace hm::probe {
inline constexpr int signals[] = {SIGSEGV, SIGBUS, SIGILL, SIGTRAP};
inline constexpr size_t signalCount = sizeof(signals) / sizeof(signals[0]);
using GuestSignalHandler = void (*)(int, siginfo_t *, void *);
using GuestBreakpointFilter = bool (*)(const siginfo_t *, const void *) noexcept;
void ConfigureGuestBreakpointScope(int scope) noexcept;
// The scope the host selected for the breakpoint route. The route itself is
// unconditional; the value is kept for diagnostics.
int GuestBreakpointScope() noexcept;
bool TryFastGuestTlsBreakpoint(const siginfo_t *info, void *context) noexcept;
bool TryFastGuestCacheDataFault(const siginfo_t *info, const void *context) noexcept;
bool IsGuestProbeActive() noexcept;
// Install once for the lifetime of this loaded runtime, before any guest runs.
// The calling module must remain loaded. A different/replaced handler is an
// error; never overwrite a handler owned by another component on a later call.
int EnsureGuestSignalRouter(GuestSignalHandler handler, GuestBreakpointFilter filter = nullptr);
// Signal-safe: immutable snapshot, published before any router is installed.
const struct sigaction *PreviousGuestSignalAction(int number) noexcept;
} // namespace hm::probe
