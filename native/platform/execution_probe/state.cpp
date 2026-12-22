#include "internal.h"

namespace hm::probe {

std::mutex probeMutex;
thread_local sigjmp_buf *activeProbe = nullptr;
thread_local volatile sig_atomic_t caughtSignal = 0;

thread_local HmProcess *activeProcess = nullptr;
thread_local uintptr_t guestBegin = 0;
thread_local uintptr_t guestEnd = 0;
thread_local uintptr_t bootstrapBegin = 0, bootstrapEnd = 0;
static_assert(std::atomic<uint64_t>::is_always_lock_free, "Signal counters must be lock-free");
thread_local std::atomic<uint64_t> trapCount {0};
thread_local std::atomic<uint64_t> directCallCount {0};
thread_local bool cancelledByScheduler = false;
thread_local bool sceneBootstrapAttempted = false;
thread_local uint64_t sceneRetryAfterNs = 0;
thread_local uint64_t sceneResumePc = 0;
thread_local bool earlyHooksPending = false;
thread_local bool simMetalRegisterPending = false;
thread_local bool simExceptionObserverPending = false;
thread_local bool probeDrainPending = false;
thread_local uint64_t idleMachReceiveCount = 0;
thread_local uint32_t lastIdleMachReceivePort = 0;
thread_local uint64_t lastIdleTrapCount = 0;
thread_local bool lastIdleGuestWorker = false;
thread_local bool lastIdleAppCodeExecuted = false;
thread_local bool stopUnknownSyscall = false;
thread_local bool unsupportedDarwinCall = false;
thread_local uint64_t faultPc = 0, faultAddress = 0, faultLr = 0;
thread_local uint64_t faultSp = 0;
thread_local uint8_t faultStackBytes[32] = {};
thread_local bool capturedFaultStack = false;
thread_local uint8_t faultPcBytes[16] = {};
thread_local bool capturedFaultPc = false;
thread_local int64_t lastSyscall = 0;
thread_local int64_t dispatchingCall = 0;
thread_local uint64_t dispatchingArguments[8] = {};
thread_local int64_t dispatchFaultCall = 0;
thread_local uint64_t dispatchFaultArguments[8] = {};
thread_local char dispatchFaultPath[256] = {};
thread_local uint64_t faultArguments[8] = {};
thread_local uint64_t faultFrames[32] = {};
thread_local size_t faultFrameCount = 0;
thread_local uint64_t faultRegisters[12] = {};
// Shared guest facts live in GuestSessionState; trap evidence remains per thread.
thread_local uint64_t sceneBlockingCandidates = 0;
thread_local uint64_t sceneStackMatched = 0;
thread_local uint64_t lastSceneCandidateLr = 0;
thread_local uint64_t lastSceneCandidateFp = 0;
thread_local bool lastSceneCandidateMatched = false;

thread_local ThreadCallAudit threadCalls[16] {};
thread_local size_t threadCallCount = 0;
thread_local uint8_t threadRegistration[128] {};
thread_local size_t threadRegistrationSize = 0;

thread_local KeventCallAudit keventCalls[64] {};
thread_local size_t keventCallCount = 0;
thread_local size_t keventCallDropped = 0;

thread_local UiSnapshot uiSnapshot;
thread_local bool inspectingUiSnapshot = false;
thread_local bool appearanceForwarded = false;
thread_local uint64_t faultVolatile[11] = {};
thread_local uint8_t faultX17Bytes[32] = {};
thread_local bool capturedX17 = false;
thread_local bool capturedDiagnosticRegisters = false;
thread_local uint64_t diagnosticRegisters[32] {};
thread_local char faultString[192] = {};
thread_local char faultFormat[192] = {};
thread_local const HmCacheImage *activeGuest = nullptr;
thread_local const uint8_t *activeApp = nullptr;
thread_local char requestedPath[1024] = {};

thread_local UnsupportedCall unsupportedCalls[16] {};
thread_local size_t unsupportedCount = 0;
thread_local uint64_t portOptions[3] {};
thread_local bool capturedPortOptions = false;
thread_local uint8_t machRequest[1064] {};
thread_local size_t machRequestSize = 0;
// Keep the payload off the signal stack. CoreFoundation's current XPC request
// is 1960 bytes; retain one bounded complete message rather than a stale header
// from an earlier small check-in.
thread_local uint8_t machSendRequest[4096] {};
thread_local size_t machSendRequestSize = 0;
thread_local uint8_t machSendVectors[48] {};
thread_local bool capturedSendVectors = false;

// Retain raw evidence independently of the console tail. These are diagnostic
// candidates, not a claim that the complete XPC envelope has been decoded.

thread_local char guestConsole[8192] {};
thread_local size_t guestConsoleSize = 0;


thread_local TrapRecord trapTrace[trapTraceCapacity] {};
thread_local size_t trapTraceCount = 0;
thread_local size_t trapTraceNext = 0;

#if defined(__aarch64__)
thread_local bool guestWorker = false;
thread_local uint32_t guestWorkerSlot = 0xffffffffU;
thread_local uint32_t guestDynamicSlot = 0xffffffffU;
thread_local bool dynamicGuest = false;
thread_local bool dynamicNormalExit = false;
thread_local uint64_t dynamicExitStackAddr = 0;
thread_local uint64_t dynamicExitFreeSize = 0;
thread_local uint32_t dynamicExitKport = 0;
thread_local uint32_t dynamicExitSem = 0;
thread_local uint32_t dynamicSyscallLogCount = 0;
thread_local bool workerParked = false;
thread_local uint64_t workerWorkloop = 0;
thread_local std::atomic<bool> *guestStopping = nullptr;
#endif

} // namespace hm::probe
