#include "internal.h"
#include "frame_diagnostics.h"
#include "render_server.h"
#include "workers.h"
#include <cstddef>

namespace hm::probe {

bool Execute(void *entry, HmProbeResult &result, int expected,
    HmProcess *process, size_t codeSize,
    void *guestStack, const void *appHeader,
    const HmCacheImage *cache)
{
    std::lock_guard<std::mutex> lock(probeMutex);
    const auto startingFrame = hm_frame_diagnostics_total_count();
    AlternateSignalStack alternateSignalStack;
    struct sigaction action {};
    action.sa_sigaction = ProbeSignal;
    action.sa_flags = SA_SIGINFO | (alternateSignalStack.active ? SA_ONSTACK : 0);
    sigemptyset(&action.sa_mask);
    size_t installed = 0;
    for (; installed < signalCount; ++installed) {
        if (signals[installed] == SIGTRAP) action.sa_flags |= SA_NODEFER;
        if (sigaction(signals[installed], &action, &previousActions[installed]) != 0) break;
    }
    if (installed != signalCount) {
        result.error = errno;
        result.status = "signal-guard-failed";
        while (installed > 0) { --installed; sigaction(signals[installed], &previousActions[installed], nullptr); }
        return false;
    }
    sigjmp_buf jump;
    caughtSignal = 0;
    trapCount = 0;
    abortBypassCount.store(0, std::memory_order_relaxed);
    foreignFault = false;
    foreignFaultSignal = 0;
    foreignFaultPc = 0;
    foreignFaultLr = 0;
    faultPc = faultAddress = faultLr = 0;
    lastSyscall = 0;
    dispatchingCall = 0;
    dispatchFaultCall = 0;
    std::fill(std::begin(dispatchFaultArguments), std::end(dispatchFaultArguments), 0);
    std::memset(dispatchFaultPath, 0, sizeof(dispatchFaultPath));
    faultFrameCount = 0;
    capturedX17 = false;
    capturedDiagnosticRegisters = false;
    appCodeExecuted = false;
    applicationEstablished.store(false, std::memory_order_relaxed);
    appCodeTrapCount.store(0, std::memory_order_relaxed);
    appCodeWitnessPc.store(0, std::memory_order_relaxed);
    entryWitnessTrapCount.store(0, std::memory_order_relaxed);
    sceneBlockingCandidates = sceneStackMatched = 0;
    lastSceneCandidateLr = lastSceneCandidateFp = 0;
    lastSceneCandidateMatched = false;
    uiSnapshot = {};
    guestConsoleMirrors.store(0, std::memory_order_relaxed);
    probeConsoleMirrors.store(0, std::memory_order_relaxed);
    inspectingUiSnapshot = false;
    appearanceForwarded = false;
    threadCallCount = threadRegistrationSize = 0;
    keventCallCount = keventCallDropped = 0;
    std::fill(std::begin(keventCalls), std::end(keventCalls), KeventCallAudit {});
    std::fill(std::begin(threadCalls), std::end(threadCalls), ThreadCallAudit {});
    std::memset(threadRegistration, 0, sizeof(threadRegistration));
    std::memset(diagnosticRegisters, 0, sizeof(diagnosticRegisters));
    stopUnknownSyscall = cache != nullptr;
    unsupportedDarwinCall = false;
    unsupportedCount = 0;
    cancelledByScheduler = false;
    directCallCount.store(0, std::memory_order_relaxed);
    swiftVwtAddressBridges.store(0, std::memory_order_relaxed);
    g_swiftUIRedLayerReady.store(false, std::memory_order_relaxed);
    g_guestTouchPending.store(false, std::memory_order_relaxed);
    g_establishedWindow.store(0, std::memory_order_relaxed);
#if defined(__aarch64__)
    guestStopping = nullptr;
#endif
    sceneBootstrapAttempted = false;
    sceneRetryAfterNs = 0;
    sceneResumePc = 0;
    idleMachReceiveCount = 0;
    lastIdleMachReceivePort = 0;
    lastIdleTrapCount = 0;
    lastIdleGuestWorker = false;
    lastIdleAppCodeExecuted = false;
    capturedPortOptions = false;
    machRequestSize = 0;
    machSendRequestSize = 0;
    capturedSendVectors = false;
    guestConsoleSize = 0;
    xpcServiceNameCount = xpcServiceNameDropped = 0;
    std::fill(std::begin(xpcServiceNames), std::end(xpcServiceNames), XpcServiceNameAudit {});
    std::memset(guestConsole, 0, sizeof(guestConsole));
    trapTraceCount = trapTraceNext = 0;
    activeGuest = cache;
    activeApp = static_cast<const uint8_t *>(appHeader);
    std::memset(requestedPath, 0, sizeof(requestedPath));
    activeProcess = process;
    g_activeProcess = process;
    guestBegin = reinterpret_cast<uintptr_t>(entry);
    guestEnd = guestBegin + codeSize;
    bootstrapBegin = bootstrapEnd = 0;
    if (cache) {
        g_activeGuest = cache;
        g_guestBegin = reinterpret_cast<uintptr_t>(cache->base);
        g_guestEnd = g_guestBegin + cache->span;
        guestBegin = reinterpret_cast<uintptr_t>(cache->base); guestEnd = guestBegin + cache->span;
        bootstrapBegin = reinterpret_cast<uintptr_t>(cache->bootstrapBase);
        bootstrapEnd = bootstrapBegin + cache->bootstrapSpan;
        if (!InstallInitialDisplayConnectionObserver(cache)) {
            OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosScene",
                "UIScreen initial-display AOT boundary does not match the loaded cache");
        }
    }
#if defined(__aarch64__)
    GuestWorkers workers(process, cache, activeApp);
    const bool workersStarted = cache && process && workers.Start();
    if (workersStarted) g_activeWorkers.store(&workers, std::memory_order_release);
    if (cache && process && !workersStarted) {
        result.status = "worker-setup-failed";
        activeGuest = nullptr; activeApp = nullptr; activeProcess = nullptr; g_activeProcess = nullptr;
        for (size_t i = 0; i < signalCount; ++i) sigaction(signals[i], &previousActions[i], nullptr);
        return false;
    }
#endif
    if (sigsetjmp(jump, 1) == 0) {
        activeProbe = &jump;
        g_mainGuestTid = pthread_self();
        g_mainInGuest.store(true, std::memory_order_release);
        // The App's entry is never called directly: original Apple dyld owns linking.
        int value;
#if defined(__aarch64__)
        value = cache ? hm_enter_apple_dyld(entry, guestStack) :
            guestStack ? hm_enter_guest_stack(entry, guestStack, appHeader) : reinterpret_cast<int (*)()>(entry)();
#else
        value = reinterpret_cast<int (*)()>(entry)();
#endif
        g_mainInGuest.store(false, std::memory_order_release);
        activeProbe = nullptr;
        result.value = value;
        result.status = value == expected ? "passed" : "wrong-result";
    } else {
        activeProbe = nullptr;
        if (cancelledByScheduler) {
            result.status = "execution-cancelled";
            result.signal = 0;
            result.value = 0;
        } else if (foreignFault) {
            // Rescued from a fault that did not belong to this probe's code
            // (see ProbeSignal). Report it as its own incident instead of
            // blaming the fixture under test.
            result.status = "foreign-fault";
            result.signal = foreignFaultSignal;
            result.value = 0;
        } else {
            result.signal = caughtSignal;
            result.status = "execution-fault";
        }
        // Do not re-enter UIKit after cancellation/fault with stopped workers.
        // Scene delivery belongs to the live main-thread trampoline above.
    }
#if defined(__aarch64__)
    const std::string workerDiagnostics = workersStarted ? workers.Finish() : "";
    g_activeWorkers.store(nullptr, std::memory_order_release);
    const bool diagnosticTimeout = cancelledByScheduler && workersStarted &&
        workers.timedOut.load(std::memory_order_acquire);
    CollectProbeResult(result, startingFrame, diagnosticTimeout, workerDiagnostics);
#else
    CollectProbeResult(result, startingFrame, false, "");
#endif
    stopUnknownSyscall = false;
#if defined(__aarch64__)
    guestStopping = nullptr;
#endif
    activeProcess = nullptr;
    g_activeProcess = nullptr;
    guestBegin = guestEnd = 0;
    bootstrapBegin = bootstrapEnd = 0;
    for (size_t i = 0; i < signalCount; ++i) sigaction(signals[i], &previousActions[i], nullptr);
    return result.status == "passed";
}

} // namespace hm::probe
