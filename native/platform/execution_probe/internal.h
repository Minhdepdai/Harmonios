#pragma once

#include "../execution_probe.h"
#include "harmonios.h"
#include "cache_image.h"
#include <hilog/log.h>
#include <dlfcn.h>
#include <sstream>
#include <cstdio>
#include <cerrno>
#include <cstring>
#include <fcntl.h>
#include <fstream>
#include <mutex>
#include <setjmp.h>
#include <signal.h>
#include <sys/mman.h>
#include <unistd.h>
#include <vector>
#include <ucontext.h>
#include <time.h>
#include <atomic>
#include <algorithm>
#include <thread>
#include <chrono>
#include <condition_variable>
#include <deque>
#include <pthread.h>
extern "C" uint32_t hm_process_core_animation_port(void *process);
extern "C" void hm_process_set_touch_pending(HmProcess *, bool);

#if defined(__aarch64__)
extern "C" int hm_enter_guest_stack(void *entry, void *stack, const void *header);
extern "C" void hm_enter_workqueue_thread(void *, void *, void *, uint64_t, void *, void *, uint64_t, uint64_t);
extern "C" void hm_enter_guest_state(const HmDynamicThreadState *state);
extern "C" int hm_enter_apple_dyld(void *entry, void *stack);
extern "C" void hm_process_set_vm_reallocate(HmProcess *, decltype(&hm_guest_vm_reallocate));
extern "C" uint64_t hm_process_next_machport_workloop(const HmProcess *);
extern "C" bool hm_process_pop_machport_event(const HmProcess *, uint64_t, uint8_t *);
extern "C" bool hm_process_next_manager_event(const HmProcess *);
extern "C" bool hm_process_pop_manager_event(const HmProcess *, uint8_t *);
extern "C" void hm_process_finish_manager(const HmProcess *);
extern "C" void hm_scene_trampoline();
extern "C" uint64_t hm_scene_probe_from_guest();
extern "C" uint64_t hm_darwin_debug_port(void *, uint32_t);
extern "C" uint32_t hm_darwin_debug_iokit_open(void *);
extern "C" int hm_boot_stack_probe_entry();
extern "C" uint64_t hm_hardware_pac_sign_pointer(uint64_t pointer, uint64_t modifier, uint32_t key) asm("hm_pac_sign_pointer");
extern "C" uint64_t hm_pac_strip_instruction(uint64_t pointer);
extern "C" uint64_t hm_pac_strip_data(uint64_t pointer);
extern "C" uint64_t hm_hardware_pac_auth_function(uint64_t pointer) asm("hm_pac_auth_function");
inline uint64_t hm_pac_sign_pointer(uint64_t pointer, uint64_t modifier, uint32_t key)
{
    return hm_guest_sign_pointer(pointer, modifier, key);
}
inline uint64_t hm_pac_auth_function(uint64_t pointer)
{
    return hm_guest_pac_is_stripped() ? hm_pac_strip_instruction(pointer) : hm_hardware_pac_auth_function(pointer);
}
#endif

static_assert(sizeof(HmDynamicThreadState) == 272, "ARM_THREAD_STATE64 ABI");
static_assert(sizeof(HmDynamicThreadStart) == 288, "dynamic thread start ABI");
static_assert(offsetof(HmDynamicThreadStart, state) == 16, "dynamic thread state offset");

// Private implementation boundary. Keep the public ABI in execution_probe.h.
namespace hm::probe {

extern "C" void hm_register_signal_stack(void *, size_t);
extern "C" void hm_unregister_signal_stack(void *);

class AlternateSignalStack {
public:
    AlternateSignalStack() : storage_(4 * 1024 * 1024 / sizeof(std::max_align_t))
    {
        stack_t stack {};
        stack.ss_sp = storage_.data();
        stack.ss_size = storage_.size() * sizeof(std::max_align_t);
        active = sigaltstack(&stack, &previous) == 0;
        if (active) hm_register_signal_stack(stack.ss_sp, stack.ss_size);
    }

    ~AlternateSignalStack()
    {
        if (!active) return;
        hm_unregister_signal_stack(storage_.data());
        stack_t disabled {};
        disabled.ss_flags = SS_DISABLE;
        sigaltstack(&disabled, nullptr);
        sigaltstack(&previous, nullptr);
    }

    bool active = false;

private:
    std::vector<std::max_align_t> storage_;
    stack_t previous {};
};

// Safe-area state is also called by the NAPI bridge on non-ARM targets.
extern std::atomic<double> g_safeTop, g_safeLeft, g_safeBottom, g_safeRight;

struct TrapRecord {
    uint64_t sequence;
    int64_t number;
    uintptr_t pc;
    uintptr_t caller;
    uint64_t arguments[8];
    uint64_t indirect;
    uint64_t result[2];
    bool dispatched;
};

struct ThreadCallAudit {
    int64_t number = 0;
    uint64_t opcode = 0, count = 0, arguments[8] {}, result = 0;
};

struct KeventCallAudit {
    uint64_t workloop = 0;
    uint64_t syscallFlags = 0;
    uint64_t words[9] {};
    bool scene = false;
    bool delivery = false;
};

struct UiSnapshot {
    uint64_t valueWitnessStored = 0;
    uint64_t valueWitnessExpected = 0;
    uint32_t valueWitnessAdaptations = 0;
    uint32_t localConformanceAdaptations = 0;
    bool inspected = false;
    int signal = 0;
    uint64_t faultPc = 0;
    uint64_t faultAddress = 0;
    uint64_t faultLr = 0;
    uint64_t faultArguments[8] {};
    uint64_t faultRegisters[31] {};
    uint8_t faultFrameBytes[192] {};
    bool capturedFrameBytes = false;
    uint64_t faultFrames[16] {};
    size_t faultFrameCount = 0;
    uint64_t traps = 0;
    int64_t lastSyscall = 0;
    TrapRecord trace[32] {};
    size_t traceCount = 0, traceNext = 0;
    char console[2048] {};
    char abortReason[512] {};
    char exceptionName[128] {}, exceptionReason[768] {};
    uint8_t machSendRequest[4096] {}, machSendVectors[48] {};
    size_t machSendRequestSize = 0;
    bool capturedSendVectors = false;
    uint64_t exceptionObject = 0, exceptionFrames[16] {};
    size_t exceptionFrameCount = 0;
    size_t consoleSize = 0;
    bool faulted = false;
    uint64_t application = 0;
    uint64_t windows = 0;
    uint64_t windowCount = 0;
    uint64_t window = 0;
    uint64_t windowScene = 0;
    uint64_t rootViewController = 0;
    uint64_t rootView = 0;
    uint64_t appleHidServer = 0;
    bool appleHidServerAttempted = false;
    bool appleHidServerActivated = false;
    uint64_t layer = 0;
    uint64_t sublayers = 0;
    uint64_t sublayerCount = 0;
    uint64_t sfsymbolImage = 0;
    uint32_t stage = 0;
    uint32_t failureStage = 0;
    uint32_t applicationSelectorMask = 0;
    uint32_t delegateSelectorMask = 0;
    uint64_t delegate = 0;
    uint64_t sceneSession = 0;
    uint64_t sceneConfiguration = 0;
    uint64_t sceneSpecification = 0;
    uint64_t fbsScene = 0;
    uint64_t workspaceFuture = 0;
    uint64_t workspaceResult = 0;
    uint64_t workspaceFaultPc = 0;
    bool sceneFromWorkspace = false;
    uint64_t connectionOptions = 0;
    uint64_t connectionContext = 0;
    uint64_t uiScene = 0;
    uint64_t sceneDelegate = 0;
    bool sceneContextRequired = false;
    bool sceneRequested = false;
    bool attempted = false;
    uint32_t retryCount = 0;
};

struct UnsupportedCall { int64_t number; uint64_t arguments[8]; uint64_t result; bool delivered; uint64_t count; char path[512]; };

struct XpcServiceNameAudit {
    char name[256] {};
    uint8_t request[512] {}, vectors[48] {};
    size_t capturedSize = 0, fullSize = 0;
    uint32_t destination = 0, calls = 0;
    uint64_t arguments[8] {};
    uint64_t result = 0;
    bool inspector = false;
    bool dispatched = false;
};

extern std::mutex probeMutex;
extern thread_local sigjmp_buf * activeProbe;
extern thread_local volatile sig_atomic_t caughtSignal;
inline constexpr int signals[] = {SIGSEGV, SIGBUS, SIGILL, SIGTRAP};
inline constexpr size_t signalCount = sizeof(signals) / sizeof(signals[0]);
extern struct sigaction previousActions[4];
extern thread_local HmProcess * activeProcess;
extern thread_local uintptr_t guestBegin;
extern thread_local uintptr_t guestEnd;
extern thread_local uintptr_t bootstrapBegin;
extern thread_local uintptr_t bootstrapEnd;
extern const HmCacheImage * g_activeGuest;
extern uintptr_t g_guestBegin;
extern uintptr_t g_guestEnd;
extern HmProcess * g_activeProcess;
extern thread_local std::atomic<uint64_t> trapCount;
extern std::atomic<uint64_t> swiftVwtAddressBridges;
extern std::atomic<uint64_t> g_dataFaultPages;
extern std::atomic<uint64_t> g_trapHistogram[12];
extern const char *const g_trapHistogramNames[12];
extern std::atomic<bool> g_mainInGuest;
extern pthread_t g_mainGuestTid;
extern thread_local std::atomic<uint64_t> directCallCount;
extern thread_local std::atomic<unsigned> abortBypassCount;
extern thread_local bool foreignFault;
extern thread_local int foreignFaultSignal;
extern thread_local uintptr_t foreignFaultPc;
extern thread_local uintptr_t foreignFaultLr;
extern thread_local bool cancelledByScheduler;
extern thread_local bool sceneBootstrapAttempted;
extern thread_local uint64_t sceneRetryAfterNs;
extern thread_local uint64_t sceneResumePc;
extern thread_local uint64_t idleMachReceiveCount;
extern thread_local uint32_t lastIdleMachReceivePort;
extern thread_local uint64_t lastIdleTrapCount;
extern thread_local bool lastIdleGuestWorker;
extern thread_local bool lastIdleAppCodeExecuted;
extern thread_local bool stopUnknownSyscall;
extern thread_local bool unsupportedDarwinCall;
extern thread_local uint64_t faultPc;
extern thread_local uint64_t faultAddress;
extern thread_local uint64_t faultLr;
extern thread_local uint64_t faultSp;
extern thread_local uint8_t faultStackBytes[32];
extern thread_local bool capturedFaultStack;
extern thread_local uint8_t faultPcBytes[16];
extern thread_local bool capturedFaultPc;
extern thread_local int64_t lastSyscall;
extern thread_local int64_t dispatchingCall;
extern thread_local uint64_t dispatchingArguments[8];
extern thread_local int64_t dispatchFaultCall;
extern thread_local uint64_t dispatchFaultArguments[8];
extern thread_local char dispatchFaultPath[256];
extern thread_local uint64_t faultArguments[8];
extern thread_local uint64_t faultFrames[32];
extern thread_local size_t faultFrameCount;
extern thread_local uint64_t faultRegisters[12];
extern std::atomic<bool> appCodeExecuted;
extern std::atomic<bool> applicationEstablished;
extern std::atomic<uint64_t> appCodeTrapCount;
extern std::atomic<uint64_t> appCodeWitnessPc;
extern std::atomic<uint64_t> entryWitnessTrapCount;
extern thread_local uint64_t sceneBlockingCandidates;
extern thread_local uint64_t sceneStackMatched;
extern thread_local uint64_t lastSceneCandidateLr;
extern thread_local uint64_t lastSceneCandidateFp;
extern thread_local bool lastSceneCandidateMatched;
extern thread_local ThreadCallAudit threadCalls[16];
extern thread_local size_t threadCallCount;
extern thread_local uint8_t threadRegistration[128];
extern thread_local size_t threadRegistrationSize;
extern thread_local KeventCallAudit keventCalls[64];
extern thread_local size_t keventCallCount;
extern thread_local size_t keventCallDropped;
extern thread_local UiSnapshot uiSnapshot;
extern std::atomic<uint64_t> guestConsoleMirrors;
extern std::atomic<uint64_t> probeConsoleMirrors;
extern std::atomic<bool> guestSurfaceGeometryChanged;
extern std::atomic<double> hostSurfacePixelRatio;
extern std::atomic<bool> g_guestTouchPending;
extern std::atomic<uint64_t> g_establishedWindow;
bool HasPendingGuestTouch();
bool PopGuestTouch(int32_t &type, double &x, double &y);
extern std::atomic<bool> caRendererProbeAttempted;
extern thread_local bool inspectingUiSnapshot;
extern thread_local bool appearanceForwarded;
extern thread_local uint64_t faultVolatile[11];
extern thread_local uint8_t faultX17Bytes[32];
extern thread_local bool capturedX17;
extern thread_local bool capturedDiagnosticRegisters;
extern thread_local uint64_t diagnosticRegisters[32];
extern thread_local char faultString[192];
extern thread_local char faultFormat[192];
extern thread_local const HmCacheImage * activeGuest;
extern thread_local const uint8_t * activeApp;
extern thread_local char requestedPath[1024];
extern thread_local UnsupportedCall unsupportedCalls[16];
extern thread_local size_t unsupportedCount;
extern thread_local uint64_t portOptions[3];
extern thread_local bool capturedPortOptions;
extern thread_local uint8_t machRequest[1064];
extern thread_local size_t machRequestSize;
extern thread_local uint8_t machSendRequest[4096];
extern thread_local size_t machSendRequestSize;
extern thread_local uint8_t machSendVectors[48];
extern thread_local bool capturedSendVectors;
extern XpcServiceNameAudit xpcServiceNames[32];
extern size_t xpcServiceNameCount;
extern size_t xpcServiceNameDropped;
extern thread_local char guestConsole[8192];
extern thread_local size_t guestConsoleSize;
extern std::atomic<bool> g_swiftUIRedLayerReady;
inline constexpr size_t trapTraceCapacity = 256;
extern thread_local TrapRecord trapTrace[256];
extern thread_local size_t trapTraceCount;
extern thread_local size_t trapTraceNext;
#if defined(__aarch64__)
extern pthread_mutex_t guestGate;
extern thread_local bool guestGateHeld;
extern thread_local bool guestWorker;
extern thread_local bool dynamicGuest;
extern thread_local bool dynamicNormalExit;
extern thread_local uint32_t dynamicSyscallLogCount;
extern thread_local bool workerParked;
extern thread_local uint64_t workerWorkloop;
extern thread_local std::atomic<bool> * guestStopping;
#endif

extern "C" void hm_guest_console(const void *, uint32_t, const uint8_t *, size_t);
void ConfigureHostDisplay(HmProcess *process);
void AuditXpcServiceNames(const HmDarwinTrap &frame, bool dispatched);
void AuditKeventChanges(const HmDarwinTrap &frame);
void RecordTrap(uintptr_t pc, uintptr_t caller, const HmDarwinTrap &frame,
    bool dispatched, uint64_t indirect = 0);
bool InAppCode(uintptr_t address);
void MarkAppCodeExecuted(uintptr_t address);
bool DispatchDarwinTrap(int number, void *context);
void ProbeSignal(int number, siginfo_t *info, void *context);
uint64_t GuestObjcRuntimeSymbol(const char *name);
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
void RestoreExceptionObserver();
#endif
#if defined(__aarch64__)
extern "C" void GuestWaitLeave();
extern "C" void GuestWaitEnter();
struct DynamicGuestGateGuard {
    DynamicGuestGateGuard() { if (dynamicGuest) GuestWaitEnter(); }
    ~DynamicGuestGateGuard() { if (dynamicGuest) GuestWaitLeave(); }
};
#endif
void CollectProbeResult(HmProbeResult &result, uint64_t startingFrame,
    bool diagnosticTimeout, const std::string &workerDiagnostics);
bool Execute(void *entry, HmProbeResult &result, int expected = 42,
    HmProcess *process = nullptr, size_t codeSize = 0,
    void *guestStack = nullptr, const void *appHeader = nullptr,
    const HmCacheImage *cache = nullptr);
} // namespace hm::probe
