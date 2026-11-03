#include "execution_probe.h"
#include "entry_prologue.h"
#include "mach_receive.h"
#include "harmony_surface.h"
#include "bgra_frame.h"
#include "frame_diagnostics.h"
#include "harmonios.h"
#include "cache_image.h"
#include "code_signature.h"
#include "guest_files.h"
#include "objc_aot.h"
#include <hilog/log.h>
#include <window_manager/oh_display_manager.h>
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
// Host safe-area insets bridged via setGuestSafeArea, applied to the guest root
// view controller's additionalSafeAreaInsets by the scene probe. Defined for
// all architectures (the napi bridge calls hm_set_guest_safe_area on both).
static std::atomic<double> g_safeTop {0}, g_safeLeft {0}, g_safeBottom {0}, g_safeRight {0};
#if defined(__aarch64__)
#include <sys/auxv.h>
#include <asm/hwcap.h>
#endif
#if defined(__aarch64__)
#include "darwin_probes.h"
#include "packed_bootstrap.h"
#ifdef HM_HAS_AOT_TARGET
#include "packed_target.h"
#endif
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
static uint64_t hm_pac_sign_pointer(uint64_t pointer, uint64_t modifier, uint32_t key)
{
    return hm_guest_sign_pointer(pointer, modifier, key);
}
static uint64_t hm_pac_auth_function(uint64_t pointer)
{
    return hm_guest_pac_is_stripped() ? hm_pac_strip_instruction(pointer) : hm_hardware_pac_auth_function(pointer);
}
#endif

static_assert(sizeof(HmDynamicThreadState) == 272, "ARM_THREAD_STATE64 ABI");
static_assert(sizeof(HmDynamicThreadStart) == 288, "dynamic thread start ABI");
static_assert(offsetof(HmDynamicThreadStart, state) == 16, "dynamic thread state offset");

namespace {
void ConfigureHostDisplay(HmProcess *process)
{
    // This API is present in the SDK but not in every device system image.
    // Keep it optional so a missing display service cannot prevent the native
    // compatibility module itself from loading.
    void *library = dlopen("libnative_display_manager.so", RTLD_NOW | RTLD_LOCAL);
    if (!library) return;
    using GetInt = NativeDisplayManager_ErrorCode (*)(int32_t *);
    using GetFloat = NativeDisplayManager_ErrorCode (*)(float *);
    auto getWidth = reinterpret_cast<GetInt>(dlsym(library, "OH_NativeDisplayManager_GetDefaultDisplayWidth"));
    auto getHeight = reinterpret_cast<GetInt>(dlsym(library, "OH_NativeDisplayManager_GetDefaultDisplayHeight"));
    auto getScale = reinterpret_cast<GetFloat>(
        dlsym(library, "OH_NativeDisplayManager_GetDefaultDisplayVirtualPixelRatio"));
    int32_t width = 0, height = 0;
    float scale = 0.0f;
    if (getWidth && getHeight && getScale &&
        getWidth(&width) == DISPLAY_MANAGER_OK && getHeight(&height) == DISPLAY_MANAGER_OK &&
        getScale(&scale) == DISPLAY_MANAGER_OK && width > 0 && height > 0 && scale > 0.0f) {
        hm_process_set_display(process, static_cast<uint32_t>(width),
            static_cast<uint32_t>(height), scale, scale);
    }
    dlclose(library);
}

std::mutex probeMutex;
thread_local sigjmp_buf *activeProbe = nullptr;
thread_local volatile sig_atomic_t caughtSignal = 0;
constexpr int signals[] = {SIGSEGV, SIGBUS, SIGILL, SIGTRAP};
constexpr size_t signalCount = sizeof(signals) / sizeof(signals[0]);
struct sigaction previousActions[signalCount];
thread_local HmProcess *activeProcess = nullptr;
thread_local uintptr_t guestBegin = 0;
thread_local uintptr_t guestEnd = 0;
thread_local uintptr_t bootstrapBegin = 0, bootstrapEnd = 0;
static_assert(std::atomic<uint64_t>::is_always_lock_free, "Signal counters must be lock-free");
const HmCacheImage *g_activeGuest = nullptr;
uintptr_t g_guestBegin = 0;
uintptr_t g_guestEnd = 0;
HmProcess *g_activeProcess = nullptr;
thread_local std::atomic<uint64_t> trapCount {0};
std::atomic<uint64_t> swiftVwtAddressBridges {0};
thread_local std::atomic<uint64_t> directCallCount {0};
thread_local bool cancelledByScheduler = false;
thread_local bool sceneBootstrapAttempted = false;
thread_local uint64_t sceneRetryAfterNs = 0;
thread_local uint64_t sceneResumePc = 0;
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
// Application entry is a process-wide fact, not a property of whichever host
// thread happened to observe the original App instruction first.
std::atomic<bool> appCodeExecuted {false};
std::atomic<bool> applicationEstablished {false};
std::atomic<uint64_t> appCodeTrapCount {0};
std::atomic<uint64_t> appCodeWitnessPc {0};
std::atomic<uint64_t> entryWitnessTrapCount {0};
thread_local uint64_t sceneBlockingCandidates = 0;
thread_local uint64_t sceneStackMatched = 0;
thread_local uint64_t lastSceneCandidateLr = 0;
thread_local uint64_t lastSceneCandidateFp = 0;
thread_local bool lastSceneCandidateMatched = false;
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
thread_local ThreadCallAudit threadCalls[16] {};
thread_local size_t threadCallCount = 0;
thread_local uint8_t threadRegistration[128] {};
thread_local size_t threadRegistrationSize = 0;
struct KeventCallAudit {
    uint64_t workloop = 0;
    uint64_t syscallFlags = 0;
    uint64_t words[9] {};
    bool scene = false;
    bool delivery = false;
};
thread_local KeventCallAudit keventCalls[64] {};
thread_local size_t keventCallCount = 0;
thread_local size_t keventCallDropped = 0;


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
thread_local UiSnapshot uiSnapshot;
std::atomic<bool> caRendererProbeAttempted {false};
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
struct UnsupportedCall { int64_t number; uint64_t arguments[8]; uint64_t result; bool delivered; uint64_t count; char path[512]; };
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
// Execute holds probeMutex; guestGate serializes root and worker traps.
// Retain raw evidence independently of the console tail. These are diagnostic
// candidates, not a claim that the complete XPC envelope has been decoded.
XpcServiceNameAudit xpcServiceNames[32] {};
size_t xpcServiceNameCount = 0, xpcServiceNameDropped = 0;

void AuditXpcServiceNames(const HmDarwinTrap &frame, bool dispatched)
{
    if (frame.number != -47 || !(frame.arguments[1] & 1)) return;
    const auto *request = inspectingUiSnapshot ? uiSnapshot.machSendRequest : machSendRequest;
    const auto size = inspectingUiSnapshot ? uiSnapshot.machSendRequestSize : machSendRequestSize;
    auto word = [&](size_t offset) {
        uint32_t value = 0;
        if (offset <= size && size - offset >= sizeof(value))
            std::memcpy(&value, request + offset, sizeof(value));
        return value;
    };
    size_t payload = 24;
    for (; payload + 12 <= size; payload += 4)
        if (word(payload) == 0x40585043 && word(payload + 4) == 5 &&
                word(payload + 8) == 0xf000) break;
    if (payload + 12 > size) return;
    for (size_t offset = payload + 20; offset + 16 <= size; offset += 4) {
        if (std::memcmp(request + offset, "name\0\0\0\0", 8) || word(offset + 8) != 0x9000) continue;
        const auto length = word(offset + 12);
        if (length < 5 || length > 256 || length > size - offset - 16) continue;
        const auto *name = request + offset + 16;
        if (std::memcmp(name, "com.", 4) || name[length - 1]) continue;
        bool valid = true;
        for (size_t i = 0; i + 1 < length; ++i) {
            const auto c = name[i];
            if (!((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                    (c >= '0' && c <= '9') || c == '.' || c == '-' || c == '_')) valid = false;
        }
        if (!valid) continue;
        size_t slot = 0;
        for (; slot < xpcServiceNameCount; ++slot) {
            const auto &entry = xpcServiceNames[slot];
            if (entry.inspector == inspectingUiSnapshot && entry.destination == uint32_t(frame.arguments[3]) &&
                    entry.dispatched == dispatched && entry.result == frame.result[0] &&
                    !std::strcmp(entry.name, reinterpret_cast<const char *>(name))) break;
        }
        if (slot == xpcServiceNameCount) {
            if (slot == std::size(xpcServiceNames)) { ++xpcServiceNameDropped; continue; }
            ++xpcServiceNameCount;
            auto &entry = xpcServiceNames[slot];
            std::memcpy(entry.name, name, length);
            entry.fullSize = size;
            entry.capturedSize = size < sizeof(entry.request) ? size : sizeof(entry.request);
            std::memcpy(entry.request, request, entry.capturedSize);
            if (frame.arguments[1] & (1ULL << 32))
                hm_guest_copy_in(activeGuest, frame.arguments[0], entry.vectors, sizeof(entry.vectors));
            entry.destination = uint32_t(frame.arguments[3]);
            std::copy(std::begin(frame.arguments), std::end(frame.arguments), entry.arguments);
            entry.result = frame.result[0];
            entry.inspector = inspectingUiSnapshot;
            entry.dispatched = dispatched;
        }
        ++xpcServiceNames[slot].calls;
    }
}
thread_local char guestConsole[8192] {};
thread_local size_t guestConsoleSize = 0;

void AuditKeventChanges(const HmDarwinTrap &frame)
{
    if (!activeGuest || frame.arguments[2] > 64) return;
    for (size_t i = 0; i < frame.arguments[2]; ++i) {
        if (keventCallCount == std::size(keventCalls)) { ++keventCallDropped; continue; }
        KeventCallAudit record;
        record.workloop = frame.number == 375 ? frame.arguments[0] : 0;
        record.syscallFlags = frame.arguments[7];
        record.scene = inspectingUiSnapshot;
        if (!hm_guest_copy_in(activeGuest, frame.arguments[1] + i * 72,
                reinterpret_cast<uint8_t *>(record.words), sizeof(record.words)))
            keventCalls[keventCallCount++] = record;
    }
}

static std::atomic<bool> g_swiftUIRedLayerReady {false};

extern "C" void hm_guest_console(const void *, uint32_t fd, const uint8_t *bytes, size_t size)
{
    auto *output = inspectingUiSnapshot ? uiSnapshot.console : guestConsole;
    const size_t capacity = inspectingUiSnapshot ? sizeof(uiSnapshot.console) : sizeof(guestConsole);
    auto &used = inspectingUiSnapshot ? uiSnapshot.consoleSize : guestConsoleSize;
    if (!bytes || !size) return;
    if (memmem(bytes, size, "containerViewDrawRect", 21) != nullptr) {
        g_swiftUIRedLayerReady.store(true, std::memory_order_release);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Observed containerViewDrawRect in console! SwiftUI layout complete! Arming immediate scene snapshot!");
    }
    OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosGuest",
        "guest %{public}s: %{public}.*s", fd == 2 ? "stderr" : "stdout",
        static_cast<int>(size), reinterpret_cast<const char *>(bytes));
    const char prefix[] = "[guest stderr] ";
    const size_t prefixSize = fd == 2 ? sizeof(prefix) - 1 : 0;
    const size_t keep = std::min(size, capacity - 1 - prefixSize);
    const size_t needed = prefixSize + keep;
    // Keep the recent console tail: early logging-plist misses must not
    // crowd out a later UIKit exception or abort reason. Storage stays fixed.
    if (used + needed > capacity - 1) {
        const size_t drop = used + needed - (capacity - 1);
        std::memmove(output, output + drop, used - drop);
        used -= drop;
    }
    if (prefixSize) {
        std::memcpy(output + used, prefix, prefixSize);
        used += prefixSize;
    }
    for (size_t i = size - keep; i < size; ++i) {
        const char ch = static_cast<char>(bytes[i]);
        output[used++] = ch >= 32 || ch == '\n' || ch == '\t' ? ch : '?';
    }
    output[used] = 0;
}
constexpr size_t trapTraceCapacity = 256;
thread_local TrapRecord trapTrace[trapTraceCapacity] {};
thread_local size_t trapTraceCount = 0;
thread_local size_t trapTraceNext = 0;

void RecordTrap(uintptr_t pc, uintptr_t caller, const HmDarwinTrap &frame, bool dispatched,
    uint64_t indirect = 0)
{
    // Keep both traces independent, including the ring cursor and budget.
    auto *records = inspectingUiSnapshot ? uiSnapshot.trace : trapTrace;
    const size_t capacity = inspectingUiSnapshot ? std::size(uiSnapshot.trace) : trapTraceCapacity;
    auto &count = inspectingUiSnapshot ? uiSnapshot.traceCount : trapTraceCount;
    auto &next = inspectingUiSnapshot ? uiSnapshot.traceNext : trapTraceNext;
    const size_t slot = count < capacity ? count++ : next;
    records[slot] = {static_cast<uint64_t>(trapCount + 1), frame.number, pc, caller, {},
        indirect, {frame.result[0], frame.result[1]}, dispatched};
    std::copy(std::begin(frame.arguments), std::end(frame.arguments), std::begin(records[slot].arguments));
    if (count == capacity) next = (slot + 1) % capacity;
}

bool InAppCode(uintptr_t address)
{
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
    const auto base = reinterpret_cast<uintptr_t>(activeApp);
    if (!base || address < base) return false;
    const auto offset = address - base;
    for (const auto &segment : HM_TARGET_SEGMENTS) {
        if (segment.protection & 4 && offset >= segment.offset &&
            offset - segment.offset < segment.size) return true;
    }
#endif
    return false;
}

void MarkAppCodeExecuted(uintptr_t address)
{
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
    if (!InAppCode(address) || appCodeExecuted.exchange(true, std::memory_order_acq_rel)) return;
    appCodeWitnessPc.store(address, std::memory_order_relaxed);
    appCodeTrapCount.store(trapCount.load(std::memory_order_relaxed), std::memory_order_relaxed);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "Harmonios",
        "AppCode first executed at pc=0x%{public}llx (traps=%{public}llu)",
        (unsigned long long)address, (unsigned long long)appCodeTrapCount.load(std::memory_order_relaxed));
#endif
}

#if defined(__aarch64__)
// Guest instructions and memory-management callbacks are serialized. A real
// ulock wait releases this gate only after validating/registering its waiter.
// This avoids concurrent pager remaps while allowing another guest to wake it.
pthread_mutex_t guestGate = PTHREAD_MUTEX_INITIALIZER;
thread_local bool guestGateHeld = false;
thread_local bool guestWorker = false;
thread_local bool dynamicGuest = false;
thread_local bool dynamicNormalExit = false;
thread_local uint32_t dynamicSyscallLogCount = 0;
thread_local bool workerParked = false;
thread_local uint64_t workerWorkloop = 0;
thread_local std::atomic<bool> *guestStopping = nullptr;
extern "C" void GuestWaitLeave() {
    if (guestGateHeld) { guestGateHeld = false; pthread_mutex_unlock(&guestGate); }
}
extern "C" void GuestWaitEnter() {
    if (!guestGateHeld) { pthread_mutex_lock(&guestGate); guestGateHeld = true; }
}
struct DynamicGuestGateGuard {
    DynamicGuestGateGuard() { if (dynamicGuest) GuestWaitEnter(); }
    ~DynamicGuestGateGuard() { if (dynamicGuest) GuestWaitLeave(); }
};
#endif

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
template<typename State>
bool SceneIdleStackMatches(const State &state)
{
    auto inRunLoopIdle = [&](uint64_t signedAddress) {
        constexpr uint64_t pointerMask = 0x0000ffffffffffffULL;
        const auto address = hm_pac_strip_instruction(signedAddress) & pointerMask;
        if (address < guestBegin + 4) return false;
        const auto offset = address - guestBegin - 4;
        for (size_t index = 0; index < HM_TARGET_SCENE_IDLE_RANGE_COUNT; ++index) {
            const auto &range = HM_TARGET_SCENE_IDLE_RANGES[index];
            if (offset >= range.begin && offset < range.end) return true;
        }
        // For retries: match CoreFoundation CFRunLoop and libdispatch main-queue idle wait ranges
        if (uiSnapshot.retryCount > 0) {
            if ((offset >= 0xb7ef0000ULL && offset <= 0xb7f00000ULL) ||
                (offset >= 0x2eaf0000ULL && offset <= 0x2eb20000ULL)) {
                return true;
            }
        }
        return false;
    };
    if (inRunLoopIdle(state.regs[30])) return true;
    if (sceneBlockingCandidates <= 5) {
        const auto address = hm_pac_strip_instruction(state.regs[30]);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "RunLoop stack candidate lr=cache+0x%{public}llx",
            address >= guestBegin + 4 ? (unsigned long long)(address - guestBegin - 4) : 0ULL);
    }
    constexpr uint64_t pointerMask = 0x0000ffffffffffffULL;
    uint64_t fp = state.regs[29] & pointerMask;
    for (size_t i = 0; i < 16; ++i) {
        uint64_t record[2] {};
        if (!fp || (fp & 15) ||
            hm_guest_copy_in(activeGuest, fp, reinterpret_cast<uint8_t *>(record), sizeof(record))) break;
        const auto caller = hm_pac_strip_instruction(record[1]) & pointerMask;
        if (sceneBlockingCandidates <= 5) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "RunLoop stack candidate frame=%{public}zu cache+0x%{public}llx", i,
                caller >= guestBegin + 4 ? (unsigned long long)(caller - guestBegin - 4) : 0ULL);
        }
        // Never inject while an interrupted caller still owns os_unfair_lock.
        const auto off = caller >= guestBegin + 4 ? caller - guestBegin - 4 : 0;
        if (off >= 0xc37e3e8 && off <= 0xc37e450) return false;
        if (inRunLoopIdle(record[1])) return true;
        const auto next = hm_pac_strip_data(record[0]) & pointerMask;
        if (next <= fp) break;
        fp = next;
    }
    return false;
}
#endif

uint64_t GuestObjcRuntimeSymbol(const char *name);
extern "C" uint32_t hm_process_bootstrap_port(HmProcess *process);
extern "C" uint32_t hm_process_port_rights(HmProcess *process, uint32_t name);
static uint64_t g_rsBootstrapSlot = 0;  // *(u32*) here must be a live bootstrap port
static uint64_t g_rsEarlyByte = 0;      // byte[0x1e7021000+140] gate
static uint64_t g_rsEarlyGlobal = 0;    // [0x1e3fd8000+0xAF8] early-return global
static uint64_t g_rs3544 = 0;           // [0x1e7024000+3544] side-path global
static uint64_t g_rsBssFlag = 0;        // byte[0x1e3fdb000+2416] branch flag
static uint64_t g_rsLookUpFn = 0;       // runtime addr of bootstrap_look_up wrapper
static uint64_t g_libxpcPage = 0;       // runtime page of the 0x1e016b000 libxpc data region
static uint64_t g_libxpcInnerSend = 0;  // runtime addr of 0x1805d4e8c inner send
// One-time: write the local CoreAnimation render-server PORT NAME into the
// QuartzCore global that CARenderServerGetServerPort reads ([x23, #0x65c]).
// Witness evidence (device hilog) proved the global holds a port NAME, not a
// special-port index: CA passes it straight to mach_port_type (trap -76,
// name=x1) and takes the error branch on KERN_INVALID_NAME (0xf). On real iOS
// the name is a live render-server port inherited into the task's IPC space;
// here hm_process_core_animation_port creates/serves the local stub instead.
static void EnsureRenderServerPort(const HmCacheImage *guest, HmProcess *proc) {
    static bool attempted = false;
    {
        static unsigned ensureCalls = 0;
        if (++ensureCalls == 1 || ensureCalls == 100 || ensureCalls == 10000) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "EnsureRenderServerPort call #%u page=0x%{public}llx",
                ensureCalls, (unsigned long long)g_libxpcPage);
        }
    }
    if (attempted || !guest) return;
    attempted = true;
    // CARenderServerGetServerPort is a QuartzCore function (not in the ObjC
    // runtime symbol table), so resolve it by its cache offset from the base.
    const auto base = guestBegin ? guestBegin : g_guestBegin;
    if (!base) return;
    const uint64_t fn = base + 0x43ff1e0ULL;
    uint64_t globalAddr = 0;
    for (uint32_t off = 0; off < 0x120 && !globalAddr; off += 4) {
        uint32_t insn = 0;
        if (hm_guest_copy_in(guest, fn + off, reinterpret_cast<uint8_t *>(&insn), 4)) continue;
        if ((insn & 0x9F000000u) == 0x90000000u && (insn & 0x1Fu) == 23u) { // adrp x23
            const uint64_t adrpPc = fn + off;
            int64_t imm = static_cast<int64_t>((insn >> 5) & 0x7FFFF) << 2;
            imm |= (insn >> 29) & 0x3;
            if (imm & (1LL << 20)) imm -= (1LL << 21);
            const uint64_t page = (adrpPc & ~0xFFFULL) + (static_cast<uint64_t>(imm) << 12);
            globalAddr = page + 0x65c; // [x23, #1628]
        }
    }
    if (!globalAddr) return;
    const uint32_t port = proc ? hm_process_core_animation_port(proc) : 0;
    if (!port) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "Render-server global @0x%{public}llx NOT provisioned (no stub port)",
            (unsigned long long)globalAddr);
        return;
    }
    hm_cache_data_fault(guest, globalAddr);
    hm_guest_copy_out(guest, globalAddr, reinterpret_cast<const uint8_t *>(&port), 4);
    uint32_t readBack = 0;
    hm_guest_copy_in(guest, globalAddr, reinterpret_cast<uint8_t *>(&readBack), 4);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Render-server global @0x%{public}llx -> port 0x%{public}x (readback 0x%{public}x)",
        (unsigned long long)globalAddr, port, readBack);
    // Diagnostic: read the sibling globals CARenderServerGetServerPort consults
    // after the gate — [x24]=[0x1e016b000+128] (0 or MAX required for the
    // bootstrap_look_up("com.apple.CARenderServer") happy path; anything else
    // silently returns 0) and [x21]=[0x1e016b000+200] (task-port object).
    for (uint32_t off = 0; off < 0x120; off += 4) {
        uint32_t insn = 0;
        if (hm_guest_copy_in(guest, fn + off, reinterpret_cast<uint8_t *>(&insn), 4)) break;
        if ((insn & 0x9F000000u) == 0x90000000u && (insn & 0x1Fu) == 21u) { // adrp x21
            int64_t imm = static_cast<int64_t>((insn >> 5) & 0x7FFFF) << 2;
            imm |= (insn >> 29) & 0x3;
            if (imm & (1LL << 20)) imm -= (1LL << 21);
            const uint64_t page = ((fn + off) & ~0xFFFULL) + (static_cast<uint64_t>(imm) << 12);
            hm_cache_data_fault(guest, page + 128);
            hm_cache_data_fault(guest, page + 200);
            uint64_t p128 = 0, p200 = 0;
            hm_guest_copy_in(guest, page + 128, reinterpret_cast<uint8_t *>(&p128), 8);
            hm_guest_copy_in(guest, page + 200, reinterpret_cast<uint8_t *>(&p200), 8);
            // The func double-dereferences: w8 = *(u32*)p128, w0 = *(u32*)p200.
            uint32_t v128 = 0, v200 = 0;
            if (p128) hm_guest_copy_in(guest, p128, reinterpret_cast<uint8_t *>(&v128), 4);
            if (p200) hm_guest_copy_in(guest, p200, reinterpret_cast<uint8_t *>(&v200), 4);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "RS siblings: p128=0x%{public}llx v128=0x%{public}x p200=0x%{public}llx v200=0x%{public}x",
                (unsigned long long)p128, v128, (unsigned long long)p200, v200);
            // *(u32*)p128 must hold a LIVE bootstrap port name (it is also passed
            // as bootstrap_look_up's first arg). libxpc leaves it 0/dead here,
            // so CA silently returns 0 after the mach_port_type gate. Chase and
            // fill it idempotently (below, every trap) once discovered.
            if (p128) g_rsBootstrapSlot = p128;
            g_libxpcPage = page;  // 0x1e016b000 region: task object + connection root
            break;
        }
    }
    // Decode the remaining gate addresses for call-time witnessing:
    //   g_rsEarlyByte  = byte[0x1e7021000+140]  (1 -> return [0x1e3fd8000+0xAF8])
    //   g_rsEarlyGlobal= [0x1e3fd8000+0xAF8]    (adrp x21 inside 0x1845c4c8c)
    //   g_rs3544       = [0x1e7024000+3544]     (!= -1 -> log-and-continue side)
    //   g_rsBssFlag    = byte[0x1e3fdb000+2416] (1 -> alternate branch)
    {
        const uint64_t earlyFn = base + (0x1845c4c8cULL - 0x180000000ULL);
        g_rsLookUpFn = base + (0x1805c1458ULL - 0x180000000ULL); // bootstrap_look_up wrapper
        g_libxpcInnerSend = base + (0x1805d4e8cULL - 0x180000000ULL); // inner send
        uint32_t insn = 0;
        if (hm_guest_copy_in(guest, fn + (0x1843ff224ULL - 0x1843ff1e0ULL),
                reinterpret_cast<uint8_t *>(&insn), 4) == 0 &&
            (insn & 0x9F000000u) == 0x90000000u && (insn & 0x1Fu) == 8u) {
            int64_t imm = static_cast<int64_t>((insn >> 5) & 0x7FFFF) << 2;
            imm |= (insn >> 29) & 0x3;
            if (imm & (1LL << 20)) imm -= (1LL << 21);
            g_rsEarlyByte = ((fn + 0x44) & ~0xFFFULL) + (static_cast<uint64_t>(imm) << 12) + 140;
        }
        if (hm_guest_copy_in(guest, earlyFn + (0x1845c4cb4ULL - 0x1845c4c8cULL),
                reinterpret_cast<uint8_t *>(&insn), 4) == 0 &&
            (insn & 0x9F000000u) == 0x90000000u && (insn & 0x1Fu) == 21u) {
            int64_t imm = static_cast<int64_t>((insn >> 5) & 0x7FFFF) << 2;
            imm |= (insn >> 29) & 0x3;
            if (imm & (1LL << 20)) imm -= (1LL << 21);
            g_rsEarlyGlobal = ((earlyFn + 0x28) & ~0xFFFULL) + (static_cast<uint64_t>(imm) << 12) + 2808;
        }
        if (hm_guest_copy_in(guest, fn + (0x1843ff308ULL - 0x1843ff1e0ULL),
                reinterpret_cast<uint8_t *>(&insn), 4) == 0 &&
            (insn & 0x9F000000u) == 0x90000000u && (insn & 0x1Fu) == 8u) {
            int64_t imm = static_cast<int64_t>((insn >> 5) & 0x7FFFF) << 2;
            imm |= (insn >> 29) & 0x3;
            if (imm & (1LL << 20)) imm -= (1LL << 21);
            g_rs3544 = ((fn + 0x128) & ~0xFFFULL) + (static_cast<uint64_t>(imm) << 12) + 3544;
        }
        if (hm_guest_copy_in(guest, fn + (0x1843ff318ULL - 0x1843ff1e0ULL),
                reinterpret_cast<uint8_t *>(&insn), 4) == 0 &&
            (insn & 0x9F000000u) == 0x90000000u && (insn & 0x1Fu) == 8u) {
            int64_t imm = static_cast<int64_t>((insn >> 5) & 0x7FFFF) << 2;
            imm |= (insn >> 29) & 0x3;
            if (imm & (1LL << 20)) imm -= (1LL << 21);
            g_rsBssFlag = ((fn + 0x138) & ~0xFFFULL) + (static_cast<uint64_t>(imm) << 12) + 2416;
        }
        uint8_t b = 0; uint32_t w = 0;
        hm_guest_copy_in(guest, g_rsEarlyByte, &b, 1);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "RS gates: earlyByte@0x%{public}llx=%{public}u earlyGlobal@0x%{public}llx g3544@0x%{public}llx bssFlag@0x%{public}llx",
            (unsigned long long)g_rsEarlyByte, b,
            (unsigned long long)g_rsEarlyGlobal, (unsigned long long)g_rs3544,
            (unsigned long long)g_rsBssFlag);
        (void)w;
    }
    // Token write witness: poll the libxpc connection send field [conn+24]
    // and log the trap index whenever it changes. This locates the libxpc
    // init moment that writes the XNU-style token (low half constant 0x5260,
    // high half varies per run; not one of our 0xNN03 names, not a fileport).
    if (g_libxpcPage) {
        static uint64_t watchTraps = 0;
        static uint32_t lastToken = 0;
        static bool watchInit = false;
        watchTraps++;
        const bool dense = watchTraps < 4096;  // writes happen early; poll densely first
        if ((dense && watchTraps % 32 == 0) || watchTraps % 4096 == 0) {
            static bool watchArmed = false;
            if (!watchArmed) {
                watchArmed = true;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "token watch alive: page=0x%{public}llx trap=%{public}llu",
                    (unsigned long long)g_libxpcPage, (unsigned long long)watchTraps);
            }
            hm_cache_data_fault(guest, g_libxpcPage + 120);
            uint64_t root = 0;
            if (hm_guest_copy_in(guest, g_libxpcPage + 120,
                    reinterpret_cast<uint8_t *>(&root), 8) == 0 && root) {
                uint64_t conn = 0;
                if (hm_guest_copy_in(guest, root + 24,
                        reinterpret_cast<uint8_t *>(&conn), 8) == 0 && conn) {
                    uint32_t token = 0;
                    if (hm_guest_copy_in(guest, conn + 24,
                            reinterpret_cast<uint8_t *>(&token), 4) == 0) {
                        if (!watchInit) {
                            watchInit = true;
                            lastToken = token;
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "token watch: first token=0x%{public}x at trap %{public}llu conn=0x%{public}llx",
                                token, (unsigned long long)watchTraps, (unsigned long long)conn);
                        } else if (token != lastToken) {
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "token watch: 0x%{public}x -> 0x%{public}x at trap %{public}llu",
                                lastToken, token, (unsigned long long)watchTraps);
                            lastToken = token;
                        }
                    }
                }
            }
        }
    }
    // Every trap (idempotent): keep the libxpc bootstrap-port slot live. CA
    // reads *(u32*)g_rsBootstrapSlot and requires a non-null, non-dead port name
    // before calling bootstrap_look_up("com.apple.CARenderServer"). Only fill an
    // empty/dead slot; never clobber a live value libxpc may have stored.
    if (g_rsBootstrapSlot) {
        uint32_t current = 0;
        if (hm_guest_copy_in(guest, g_rsBootstrapSlot,
                reinterpret_cast<uint8_t *>(&current), 4) == 0 &&
            (current == 0 || current == 0xffffffffu)) {
            const uint32_t bootstrap = proc ? hm_process_bootstrap_port(proc) : 0;
            if (bootstrap) {
                hm_guest_copy_out(guest, g_rsBootstrapSlot,
                    reinterpret_cast<const uint8_t *>(&bootstrap), 4);
                static bool logged = false;
                if (!logged) {
                    logged = true;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "RS bootstrap slot 0x%{public}llx filled with port 0x%{public}x",
                        (unsigned long long)g_rsBootstrapSlot, bootstrap);
                }
            }
        }
    }
}

bool DispatchDarwinTrap(int number, void *context)
{
#if defined(__aarch64__)
    HmProcess *proc = activeProcess ? activeProcess : g_activeProcess;
    if (number != SIGTRAP || !context) return false;
    auto &state = static_cast<ucontext_t *>(context)->uc_mcontext;
    const auto pc = static_cast<uintptr_t>(state.pc);
    const auto instruction = *reinterpret_cast<const uint32_t *>(pc);
    // Provision the QuartzCore render-server port global (verified write): the
    // guest's mach_port_type gate then passes and CA connects to the local stub,
    // exposing the real render-server protocol on-device.
    if (activeGuest) EnsureRenderServerPort(activeGuest, proc);
    if (!activeProbe || !proc) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
            "DispatchDarwinTrap unhandled: activeProbe=%{public}p proc=%{public}p pc=0x%{public}llx insn=0x%{public}x",
            activeProbe, proc, (unsigned long long)pc, instruction);
        return false;
    }
    DynamicGuestGateGuard dynamicGate;
    MarkAppCodeExecuted(pc);
    const auto gBegin = guestBegin ? guestBegin : g_guestBegin;
    const auto gEnd = guestEnd ? guestEnd : g_guestEnd;
    const bool inCache = gBegin && pc >= gBegin && (gEnd ? pc <= gEnd - 4 : true);
    const bool inBootstrap = bootstrapBegin && pc >= bootstrapBegin && pc <= bootstrapEnd - 4;
    const bool inApp = InAppCode(pc);
    if (!inCache && !inBootstrap && !inApp) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
            "DispatchDarwinTrap outside cache: pc=0x%{public}llx gBegin=0x%{public}llx gEnd=0x%{public}llx bBegin=0x%{public}llx bEnd=0x%{public}llx",
            (unsigned long long)pc, (unsigned long long)gBegin, (unsigned long long)gEnd,
            (unsigned long long)bootstrapBegin, (unsigned long long)bootstrapEnd);
        return false;
    }
    if (guestStopping && guestStopping->load(std::memory_order_acquire)) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
            "DispatchDarwinTrap rejected by guestStopping pc=0x%{public}llx",
            (unsigned long long)pc);
        cancelledByScheduler = true;
        return false;
    }
#if defined(HM_HAS_AOT_TARGET)
    if (instruction == 0xd43fffc0U && pc == guestBegin + 0x491407cULL) {
        // UIApplicationMain is observed only: sharedApplication is still nil at
        // this early point, so scene creation belongs at CFRunLoopRun below.
        state.pc = pc + 4;
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    if (instruction == 0xd43fffc0U && pc == guestBegin + 0x6d8d68ULL) {
        // UIApplication and the original App entry now exist. Start scene
        // delivery before the original continuous RunLoop begins.
        if (!sceneBootstrapAttempted && appCodeExecuted && HM_TARGET_ENTRY_OFFSET != 16384) {
            sceneBootstrapAttempted = true;
            uiSnapshot.attempted = true;
            uiSnapshot.stage = 90;
            sceneResumePc = pc + 4;
            state.pc = reinterpret_cast<uintptr_t>(&hm_scene_trampoline);
        } else {
            state.pc = pc + 4;
        }
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    if (instruction == 0xd43fffc0U && pc == guestBegin + 0x2eaff690ULL) {
        // The packer replaces dispatch_main's initial NOP. This is a stable
        // lifecycle boundary: UIApplication exists, but the main queue has not
        // started its long-running service loop yet.
        if (!sceneBootstrapAttempted && appCodeExecuted && HM_TARGET_ENTRY_OFFSET != 16384) {
            sceneBootstrapAttempted = true;
            uiSnapshot.attempted = true;
            uiSnapshot.stage = 90;
            sceneResumePc = pc + 4;
            state.pc = reinterpret_cast<uintptr_t>(&hm_scene_trampoline);
        } else {
            state.pc = pc + 4;
        }
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    if (activeApp && pc == reinterpret_cast<uintptr_t>(activeApp) + HM_TARGET_ENTRY_OFFSET) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
            "App entry trap: instruction=0x%{public}x sp=0x%{public}llx guest=%{public}p",
            instruction, (unsigned long long)state.sp, activeGuest);
    }
    if (activeApp && pc == reinterpret_cast<uintptr_t>(activeApp) + HM_TARGET_ENTRY_OFFSET &&
            instruction == HM_TARGET_ENTRY_WITNESS_INSTRUCTION && HM_TARGET_ENTRY_WITNESS_INSTALLED) {
        // Replay the exact audited LC_MAIN prologue selected by the converter.
        // This is not an inference from an arbitrary App/ABI bridge trap.
        if (!activeGuest || !HmReplayEntryPrologue(HM_TARGET_ENTRY_REPLAY_KIND,
                state.sp, state.regs, std::size(state.regs))) return false;
        entryWitnessTrapCount.fetch_add(1, std::memory_order_relaxed);
        MarkAppCodeExecuted(pc);
        state.pc += 4;
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
#endif
    if ((instruction & 0xffe0001fU) == 0xd4400000U) {
        // Audited diagnostic HLT inserted by pack_cache. Record all argument
        // registers and stop without pretending to skip the original call.
        HmDarwinTrap record {};
        record.number = -2000;
        for (size_t i = 0; i < 8; ++i) record.arguments[i] = state.regs[i];
        if (!inspectingUiSnapshot) {
            for (size_t i = 0; i < std::size(diagnosticRegisters); ++i)
                diagnosticRegisters[i] = state.regs[i];
            capturedDiagnosticRegisters = true;
        }
        RecordTrap(pc, state.regs[30], record, false);
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return false;
    }
    if ((instruction & 0xfffffc1fU) == 0xd4294000U) {
        const auto reg = (instruction >> 5) & 31;
        if (reg != 31) state.regs[reg] = hm_process_tsd_base(proc);
        HmDarwinTrap record {};
        record.number = -1000;
        record.arguments[0] = instruction;
        record.result[0] = state.regs[reg];
        RecordTrap(pc, state.regs[30], record, true);
        state.pc = state.pc + 4;
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    if (instruction == 0xd4360020) {
        // brk #0xb001: __os_unfair_lock_recursive_abort / corruption abort in libsystem_platform.
        // Recover from redundant lock aborts in interrupted guest threads by returning to caller.
        state.pc = state.regs[30];
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    if (instruction != 0xd42909a0) return false;
    HmDarwinTrap frame {};
    frame.number = static_cast<int64_t>(state.regs[16]);
    if (inspectingUiSnapshot) uiSnapshot.lastSyscall = frame.number;
    else lastSyscall = frame.number;
    for (size_t i = 0; i < 8; ++i) frame.arguments[i] = state.regs[i];
    uint64_t indirect = 0;
    if (guestWorker && !dynamicGuest && frame.number == 368 &&
        (frame.arguments[0] == 4 || frame.arguments[0] == 0x40 || frame.arguments[0] == 0x100)) {
        // Kernel return parks a worker; it must never return to libpthread.
        // Apply any real deferred changelist before retiring this upcall.
        if (frame.arguments[2]) {
            HmDarwinTrap changes {};
            const bool workloopReturn = workerWorkloop != 0;
            changes.number = workloopReturn ? 375 : 374;
            changes.arguments[0] = workloopReturn ? workerWorkloop : ~0ULL;
            changes.arguments[1] = frame.arguments[1];
            changes.arguments[2] = frame.arguments[2];
            changes.arguments[7] = workloopReturn ? 0x403 : 0x23;
            AuditKeventChanges(changes);
            const int deferredResult = hm_darwin_dispatch(proc, &changes);
            if (deferredResult != 0 || changes.result[0]) {
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                    "Deferred kevent failed: syscall=%{public}lld ident=0x%{public}llx dispatch=%{public}d result=0x%{public}llx flags=0x%{public}llx",
                    (long long)changes.number, (unsigned long long)changes.arguments[0], deferredResult,
                    (unsigned long long)changes.result[0], (unsigned long long)changes.arguments[7]);
                return false;
            }
        }
        RecordTrap(pc, state.regs[30], frame, true);
        workerParked = true;
        siglongjmp(*activeProbe, 1);
    }
    if ((frame.number == -15 || frame.number == -10) && activeGuest) {
        hm_guest_copy_in(activeGuest, frame.arguments[1],
            reinterpret_cast<uint8_t *>(&indirect), sizeof(indirect));
    }
    if (frame.number == -47 && activeGuest && (frame.arguments[1] & 1)) {
        auto *request = inspectingUiSnapshot ? uiSnapshot.machSendRequest : machSendRequest;
        auto *vectorOutput = inspectingUiSnapshot ? uiSnapshot.machSendVectors : machSendVectors;
        auto &requestSize = inspectingUiSnapshot ? uiSnapshot.machSendRequestSize : machSendRequestSize;
        auto &hasVectors = inspectingUiSnapshot ? uiSnapshot.capturedSendVectors : capturedSendVectors;
        requestSize = 0;
        hasVectors = false;
        uint64_t sendSize = frame.arguments[2] >> 32;
        uint64_t sendAddress = frame.arguments[0];
        if (frame.arguments[1] & (1ULL << 32)) {
            uint8_t vectors[48] {};
            if (sendSize == 2 && !hm_guest_copy_in(activeGuest, frame.arguments[0],
                    vectors, sizeof(vectors))) {
                std::memcpy(vectorOutput, vectors, sizeof(vectors));
                hasVectors = true;
                std::memcpy(&sendAddress, vectors, sizeof(sendAddress));
                std::memcpy(&sendSize, vectors + 16, sizeof(uint32_t));
            } else {
                sendSize = 0;
            }
        }
        if (sendSize >= 24 && sendSize <= sizeof(machSendRequest) &&
            !hm_guest_copy_in(activeGuest, sendAddress, request, sendSize))
            requestSize = sendSize;
    }
    frame.nzcv = state.pstate;
    // Rust dispatch is allocation-free; configured native callbacks perform
    // bounded host operations without replacing the host's thread state.
    dispatchingCall = frame.number;
    std::copy(std::begin(frame.arguments), std::end(frame.arguments), dispatchingArguments);
    // Read change lists before dispatch: ERROR_EVENTS may reuse the same
    // buffer for receipts and overwrite the original request.
    if (frame.number == 369 || frame.number == 374 || frame.number == 375) AuditKeventChanges(frame);
    if (frame.number == -47 && (frame.arguments[4] >> 32) == 2881) {
        const uint32_t remote = static_cast<uint32_t>(frame.arguments[3]);
        const uint64_t debug = hm_darwin_debug_port(proc, remote);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "IOServiceGetMatchingServices remote=0x%{public}x send=%{public}d receive=%{public}d ioMain=0x%{public}x",
            remote, int(debug & 1), int((debug >> 1) & 1), uint32_t(debug >> 32));
    }
    if (frame.number == -47 && (frame.arguments[4] >> 32) == 2862) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "IOServiceOpen remote=0x%{public}x a1=0x%{public}llx a5=0x%{public}llx a6=0x%{public}llx a7=0x%{public}llx",
            uint32_t(frame.arguments[3]), (unsigned long long)frame.arguments[1],
            (unsigned long long)frame.arguments[5], (unsigned long long)frame.arguments[6],
            (unsigned long long)frame.arguments[7]);
    }
#if defined(HM_HAS_AOT_TARGET)
    // A valid local port-set receive can now block indefinitely. Before the
    // first scene exists, turn only an audited RunLoop's initial blocking wait
    // into a poll. A queued real message is still consumed; only an empty poll
    // becomes the safe scene-delivery boundary below.
    if (!guestWorker && !sceneBootstrapAttempted && activeGuest &&
            frame.number == -47 && (frame.arguments[1] & 3) == 2 &&
            !(frame.arguments[1] & 0x100) &&
            !std::memcmp(activeGuest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16)) {
        ++sceneBlockingCandidates;
        lastSceneCandidateLr = state.regs[30];
        lastSceneCandidateFp = state.regs[29];
        lastSceneCandidateMatched = SceneIdleStackMatches(state);
        if (lastSceneCandidateMatched) ++sceneStackMatched;
        if (sceneBlockingCandidates <= 5) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Blocking receive candidate: matched=%{public}d lr=0x%{public}llx fp=0x%{public}llx",
                lastSceneCandidateMatched ? 1 : 0, (unsigned long long)lastSceneCandidateLr,
                (unsigned long long)lastSceneCandidateFp);
        }
        if (lastSceneCandidateMatched) {
            frame.arguments[1] |= 0x100;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Polling first blocking RunLoop wait for scene delivery");
        }
    }
#endif
    if (frame.number == 360) {
        uint32_t layout[2] {};
        if (hm_process_pthread_layout(proc, layout)) {
            uint64_t start = 0, entry = 0, tsd = 0, dq = 0;
            hm_process_get_bsdthread_registration(proc, &start, &entry, &tsd, &dq);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "BSD thread create layout size=%{public}u machSelfOffset=%{public}u tsd=%{public}llu dq=%{public}llu",
                layout[0], layout[1], (unsigned long long)tsd, (unsigned long long)dq);
        }
    }
    if (dynamicGuest && frame.number == 361) {
        // __bsdthread_terminate never returns on success. Leave through the
        // dynamic runner's guarded exit and let finish/detach reclaim it.
        dynamicNormalExit = true;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Dynamic normal bsdthread exit");
        if (activeProbe) siglongjmp(*activeProbe, 1);
        return false;
    }
    const int dispatched = hm_darwin_dispatch(proc, &frame);
    if (dynamicGuest && dynamicSyscallLogCount < 64) {
        ++dynamicSyscallLogCount;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Dynamic syscall number=%{public}lld id=0x%{public}x a0=0x%{public}llx a1=0x%{public}llx result=0x%{public}llx dispatched=%{public}d",
            (long long)frame.number, frame.number == -47 ? static_cast<uint32_t>(frame.arguments[4] >> 32) : 0,
            (unsigned long long)frame.arguments[0], (unsigned long long)frame.arguments[1],
            (unsigned long long)frame.result[0], dispatched);
    }
    if (dynamicGuest && frame.number == 4) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Dynamic write fd=%{public}d size=%{public}llu result=%{public}lld dispatched=%{public}d",
            static_cast<int>(frame.arguments[0]), (unsigned long long)frame.arguments[2],
            (long long)frame.result[0], dispatched);
    }
    if (dispatched && frame.number == -47) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
            "Unhandled MIG id=0x%{public}x size=%{public}llu options=0x%{public}llx",
            static_cast<uint32_t>(frame.arguments[4] >> 32),
            static_cast<unsigned long long>(frame.arguments[2] >> 32),
            (unsigned long long)frame.arguments[1]);
    }
    static constexpr bool kLogMachMessages = false;
    if (kLogMachMessages && inspectingUiSnapshot && frame.number != -47 && frame.number < 0) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Mach trap number=%{public}lld dispatched=%{public}d a0=0x%{public}llx a1=0x%{public}llx a2=0x%{public}llx a3=0x%{public}llx a4=0x%{public}llx result=0x%{public}llx",
            (long long)frame.number, dispatched,
            (unsigned long long)frame.arguments[0], (unsigned long long)frame.arguments[1],
            (unsigned long long)frame.arguments[2], (unsigned long long)frame.arguments[3],
            (unsigned long long)frame.arguments[4], (unsigned long long)frame.result[0]);
    }
    if (frame.number == -47 && (frame.arguments[4] >> 32) == 2862) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "IOServiceOpen dispatched=%{public}d handlerCount=%{public}u result=0x%{public}llx",
            dispatched, hm_darwin_debug_iokit_open(proc), (unsigned long long)frame.result[0]);
    }
    if (frame.number == -47 && (frame.arguments[4] >> 32) == 2865) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "IOConnectMethod dispatched=%{public}d handlerCount=%{public}u result=0x%{public}llx",
            dispatched, hm_darwin_debug_iokit_open(proc), (unsigned long long)frame.result[0]);
    }
    if (kLogMachMessages && inspectingUiSnapshot && frame.number == -47 && (frame.arguments[1] & 1)) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Mach send: options=0x%{public}llx destination=0x%{public}x reply=0x%{public}x id=0x%{public}x result=0x%{public}llx",
            (unsigned long long)frame.arguments[1], uint32_t(frame.arguments[3]),
            uint32_t(frame.arguments[3] >> 32), uint32_t(frame.arguments[4] >> 32),
            (unsigned long long)frame.result[0]);
    }
    if (kLogMachMessages && inspectingUiSnapshot && activeGuest && frame.number == -47 &&
            (frame.arguments[1] & 2) && !(frame.arguments[1] & (1ULL << 32))) {
        uint32_t header[6] {};
        const bool copied = frame.result[0] == 0 && !hm_guest_copy_in(activeGuest,
            frame.arguments[0], reinterpret_cast<uint8_t *>(header), sizeof(header));
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Mach receive: options=0x%{public}llx expected=0x%{public}x result=0x%{public}llx header=%{public}d bits=0x%{public}x remote=0x%{public}x local=0x%{public}x id=0x%{public}x",
            (unsigned long long)frame.arguments[1], uint32_t(frame.arguments[5] >> 32),
            (unsigned long long)frame.result[0], copied ? 1 : 0, header[0], header[2], header[3], header[5]);
    }
    AuditXpcServiceNames(frame, dispatched == 0);
    dispatchingCall = 0;
    // Guest workers require their own host thread, TSD and real event data.
    // Keep requests queued until that scheduler exists; never re-enter Apple
    // pthread code on the interrupted thread from this signal handler.
    if (frame.number == 360 || frame.number == 361 || frame.number == 366 ||
        frame.number == 367 || frame.number == 368) {
        const auto opcode = frame.number == 368 ? frame.arguments[0] : 0;
        size_t slot = 0;
        while (slot < threadCallCount && (threadCalls[slot].number != frame.number ||
                threadCalls[slot].opcode != opcode)) ++slot;
        if (slot == threadCallCount && threadCallCount < std::size(threadCalls)) ++threadCallCount;
        if (slot < std::size(threadCalls)) {
            auto &record = threadCalls[slot];
            record.number = frame.number; record.opcode = opcode; ++record.count;
            std::copy(std::begin(frame.arguments), std::end(frame.arguments), record.arguments);
            record.result = frame.result[0];
        }
        if (frame.number == 366 && activeGuest) {
            const size_t size = std::min<size_t>(frame.arguments[4], sizeof(threadRegistration));
            if (size && !hm_guest_copy_in(activeGuest, frame.arguments[3], threadRegistration, size))
                threadRegistrationSize = size;
        }
    }
    if (dispatched < 0) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
            "Darwin dispatch rejected: number=%{public}lld result=%{public}d pc=0x%{public}llx",
            (long long)frame.number, dispatched, (unsigned long long)pc);
        return false;
    }
    RecordTrap(pc, state.regs[30], frame, dispatched == 0, indirect);
    if (guestStopping && guestStopping->load(std::memory_order_acquire)) {
        cancelledByScheduler = true;
        return false;
    }
    if (stopUnknownSyscall && dispatched != 0) {
        if (!inspectingUiSnapshot) {
            size_t slot = 0;
            while (slot < unsupportedCount && unsupportedCalls[slot].number != frame.number) ++slot;
            if (slot == unsupportedCount) {
                slot = unsupportedCount < std::size(unsupportedCalls) ? unsupportedCount++ : unsupportedCount - 1;
                unsupportedCalls[slot] = {};
            }
            auto &call = unsupportedCalls[slot];
            call.number = frame.number;
            ++call.count;
            for (size_t i = 0; i < 8; ++i) call.arguments[i] = frame.arguments[i];
            call.result = frame.result[0];
            call.delivered = static_cast<int32_t>(frame.number) >= 0 && static_cast<int32_t>(frame.number) != 521;
            // Preserve bounded pathname evidence for missing file operations;
            // raw guest addresses are unavailable after this attempt ends.
            if (activeGuest && (frame.number == 33 || frame.number == 220 ||
                    frame.number == 340 || frame.number == 398)) {
                std::memset(call.path, 0, sizeof(call.path));
                for (size_t n = 0; n + 1 < sizeof(call.path); ++n) {
                    if (hm_guest_copy_in(activeGuest, frame.arguments[0] + n,
                            reinterpret_cast<uint8_t *>(call.path + n), 1)) {
                        call.path[n] = 0;
                        break;
                    }
                    if (!call.path[n]) break;
                }
            }
        }
        // Unsupported BSD operations return real Darwin ENOSYS/carry so Apple
        // code can take its own optional-feature fallback. Mach interfaces need
        // their individual return conventions and remain explicit stop points.
        // A requested abort is always terminal for this guest attempt.
        if (static_cast<int32_t>(frame.number) < 0 || static_cast<int32_t>(frame.number) == 521) {
            if (!inspectingUiSnapshot) unsupportedDarwinCall = true;
            return false;
        }
    }
    if (guestStopping && (frame.number == 374 || frame.number == 375 ||
        (frame.number == 368 && frame.arguments[0] == 0x20))) {
        // A syscall return is a scheduling point. Let registered asynchronous
        // work execute during normal startup, before a later blocking wait.
        GuestWaitLeave();
        const timespec timeslice {0, 1000000};
        nanosleep(&timeslice, nullptr);
        GuestWaitEnter();
    }
    state.regs[0] = frame.result[0];
    state.regs[1] = frame.result[1];
    state.pstate = frame.nzcv;
    const auto resumePc = hm_process_resume_pc(proc, state.pc + 4);
    const bool idleMachReceive = hm_is_idle_mach_receive(frame.number, frame.arguments[1],
        frame.arguments[2], frame.arguments[4], frame.arguments[5], frame.result[0]);
    if (idleMachReceive) {
        ++idleMachReceiveCount;
        lastIdleMachReceivePort = static_cast<uint32_t>(frame.number == -47 ? (frame.arguments[5] >> 32) : frame.arguments[4]);
        lastIdleTrapCount = trapCount.load(std::memory_order_relaxed);
        lastIdleGuestWorker = guestWorker;
        lastIdleAppCodeExecuted = appCodeExecuted;
        if (!guestWorker && appCodeExecuted && idleMachReceiveCount <= 5) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "RunLoop idle candidate: lr=0x%{public}llx fp=0x%{public}llx traps=%{public}llu",
                (unsigned long long)state.regs[30], (unsigned long long)state.regs[29],
                (unsigned long long)lastIdleTrapCount);
        }
    }
    bool safeSceneIdle = false;
    const bool swiftUIReady = g_swiftUIRedLayerReady.load(std::memory_order_acquire);
#if defined(HM_HAS_AOT_TARGET)
    if (!guestWorker && !inspectingUiSnapshot && appCodeExecuted && activeGuest &&
            !std::memcmp(activeGuest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16)) {
        if (!sceneBootstrapAttempted && idleMachReceive) {
            safeSceneIdle = SceneIdleStackMatches(state);
        } else if (swiftUIReady && uiSnapshot.retryCount < 5 && idleMachReceive) {
            safeSceneIdle = true;
        }
    }
#endif
#if defined(HM_HAS_AOT_TARGET)
    // dispatch_main can remain busy servicing real manager events and never
    // reach a CFRunLoop timeout. A successful main-thread workqueue return is
    // a scheduler boundary, not an arbitrary UIKit call-stack guess.
    if (!guestWorker && !inspectingUiSnapshot && !sceneBootstrapAttempted && appCodeExecuted && activeGuest &&
            frame.number == 368 && (frame.arguments[0] == 4 || frame.arguments[0] == 0x40 ||
                frame.arguments[0] == 0x100) && frame.result[0] == 0 &&
            !std::memcmp(activeGuest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16)) {
        safeSceneIdle = true;
    }
#endif
    if (safeSceneIdle) {
        timespec now {};
        if (!swiftUIReady && sceneRetryAfterNs && (!clock_gettime(CLOCK_MONOTONIC, &now)) &&
                uint64_t(now.tv_sec) * 1000000000ULL + now.tv_nsec < sceneRetryAfterNs) {
            state.pc = resumePc;
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return true;
        }
        g_swiftUIRedLayerReady.store(false, std::memory_order_release);
        // Deliver the initial scene from the same main-thread guest context that
        // is already waiting for FrontBoard. The trampoline preserves every
        // interrupted register and resumes after the completed Mach receive.
        sceneBootstrapAttempted = true;
        uiSnapshot.attempted = true;
        uiSnapshot.stage = 90;
        sceneResumePc = resumePc;
        state.pc = reinterpret_cast<uintptr_t>(&hm_scene_trampoline);
    } else {
        // An empty timed receive is currently a polling boundary, not a host
        // blocking sleep. Release the guest gate briefly so registered main /
        // workloop callbacks cannot be starved by a tight CoreFoundation loop.
        if (!guestWorker && idleMachReceive && guestStopping) {
            GuestWaitLeave();
            const timespec yield {0, 1000000};
            nanosleep(&yield, nullptr);
            GuestWaitEnter();
        }
        state.pc = resumePc;
    }
    trapCount.fetch_add(1, std::memory_order_relaxed);
    return true;
#else
    return false;
#endif
}

bool AdaptUnsignedObjcPointer(int number, void *context)
{
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
    if (number != SIGILL || !context || !activeProbe || activeApp != hm_target_image || !activeGuest) return false;
    auto &state = static_cast<ucontext_t *>(context)->uc_mcontext;
    MarkAppCodeExecuted(state.pc);
    if (state.pc < guestBegin || state.pc > guestEnd - 4) return false;
    const auto instruction = *reinterpret_cast<const uint32_t *>(state.pc);
    const auto operation = instruction & ~0x3ffU;
    constexpr uint32_t autib = 0xdac11400U;
    constexpr uint32_t autda = 0xdac11800U;
    constexpr uint32_t autia = 0xd73f0800U;
    if (operation != autib && operation != autda && (instruction & ~0x1fU) != autia) return false;
    const auto valueReg = instruction & 31;
    const auto modifierReg = (instruction >> 5) & 31;
    if (valueReg == 31) return false;
    const auto base = reinterpret_cast<uintptr_t>(activeApp);
    if ((instruction & ~0x1fU) == autia) {
        // autia xN: authenticate instruction address with key A (modifier 0)
        const auto raw = state.regs[valueReg] & 0x0000ffffffffffffULL;
        state.regs[valueReg] = hm_pac_sign_pointer(raw, 0, 0);
        state.pc += 4;
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    if (operation == autib) {
        // libunwind stores a procedure pointer and its address discriminator
        // as adjacent 64-bit values in the guest exception frame. The original
        // ARM64 App writes that pointer without a PAC; ARM64e libunwind then
        // reads it here and authenticates it with the IB key. Adapt only a
        // live guest stack slot whose stored value is the pointer being
        // authenticated, and only for an audited App/cache code address.
        const auto value = state.regs[valueReg];
        const auto modifier = state.regs[modifierReg];
        const auto stackBase = reinterpret_cast<uintptr_t>(activeGuest->stack);
        const auto stackEnd = stackBase + activeGuest->stackSize;
        const bool valueInCache = value >= guestBegin && value < guestEnd;
        const bool valueInApp = value >= base && value - base < HM_TARGET_SPAN;
        if ((modifier & 7) != 0 || !stackBase || modifier < stackBase + 8 ||
            modifier > stackEnd || (value & 3) != 0 || (!valueInCache && !valueInApp)) {
            return false;
        }
        uint64_t current = 0;
        if (hm_guest_copy_in(activeGuest, modifier - 8,
                reinterpret_cast<uint8_t *>(&current), sizeof(current)) || current != value) {
            return false;
        }
        const auto signedValue = hm_pac_sign_pointer(value, modifier, 1);
        state.regs[valueReg] = signedValue;
        HmDarwinTrap trace {};
        trace.number = -1006;
        trace.arguments[0] = modifier - 8;
        trace.arguments[1] = value;
        trace.arguments[2] = modifier;
        trace.result[0] = signedValue;
        RecordTrap(state.pc, state.regs[30], trace, true);
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    if (state.pc == guestBegin + 0x1ce6ca8 && operation == autda) {
        state.pc = guestBegin + 0x1ce6cc0;
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    if (state.pc == guestBegin + 0x1ce6cd8 && operation == autda) {
        state.pc = guestBegin + 0x1ce6cf0;
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    if (state.pc == guestBegin + 0x1cb76b0 && operation == autda) {
        state.pc = guestBegin + 0x1cb76c8;
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    // ARM64 associated-conformance tail thunks pass an unsigned opaque
    // descriptor to the ARM64e SwiftCore entry. Both the descriptor and the
    // thunk come from the immutable App bytes audited by the packager. Limit
    // conversion to the observed SwiftCore caller and its original AUTDA;
    // never authenticate an arbitrary stack/cache pointer on the App's behalf.
    if (state.pc == guestBegin + 0x1d72454 &&
        state.regs[modifierReg] == 0xbdd1 &&
        state.regs[30] == guestBegin + 0x1d3a5b0 &&
        std::memcmp(activeGuest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16) == 0) {
        for (size_t i = 0; i < HM_TARGET_SWIFT_OPAQUE_COUNT; ++i) {
            const auto &record = HM_TARGET_SWIFT_OPAQUE[i];
            if (state.regs[valueReg] != base + record.offset || state.regs[9] != base + record.accessor) continue;
            uint64_t header;
            std::memcpy(&header, reinterpret_cast<const void *>(base + record.offset), sizeof(header));
            if (header != record.header) continue;
            const auto signedValue = hm_pac_sign_pointer(base + record.offset, 0xbdd1, 2);
            state.regs[valueReg] = signedValue;
            HmDarwinTrap trace {};
            trace.number = -1004;
            trace.arguments[0] = base + record.offset;
            trace.arguments[1] = base + record.accessor;
            trace.arguments[2] = record.header;
            trace.result[0] = signedValue;
            RecordTrap(state.pc, state.regs[30], trace, true);
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return true;
        }
    }
    for (size_t i = 0; i < HM_TARGET_OBJC_POINTER_COUNT; ++i) {
        const auto &record = HM_TARGET_OBJC_POINTERS[i];
        if (record.cacheTarget && std::memcmp(activeGuest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16)) continue;
        const auto slot = base + record.slot;
        const auto expected = (record.cacheTarget ? reinterpret_cast<uintptr_t>(activeGuest->base) : base) + record.target;
        const auto modifier = (slot & 0x0000ffffffffffffULL) | (record.diversity << 48);
        uint64_t current; std::memcpy(&current, reinterpret_cast<const void *>(slot), 8);
        if (current != expected || state.regs[valueReg] != expected || state.regs[modifierReg] != modifier) continue;
        // The original ARM64 App contains an unsigned rebase or class bind.
        // Adapt exactly its audited field to the ARM64e runtime contract;
        // retain AUTDA itself and retry it with a correctly signed pointer.
        const auto signedValue = hm_pac_sign_pointer(expected, modifier, 2);
        std::memcpy(reinterpret_cast<void *>(slot), &signedValue, 8);
        state.regs[valueReg] = signedValue;
        HmDarwinTrap recordTrace {};
        recordTrace.number = -1001;
        recordTrace.arguments[0] = slot;
        recordTrace.arguments[1] = expected;
        recordTrace.result[0] = signedValue;
        RecordTrap(state.pc, state.regs[30], recordTrace, true);
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    // An ARM64 Swift app calls an ARM64e Swift runtime with unsigned
    // conformance descriptors. Apple's runtime authenticates this one
    // argument at swift_getWitnessTable. Bind the adaptation to that exact
    // cache instruction, diversity, and the audited target image bounds.
    constexpr uint64_t swiftWitnessAuthOffset = 0x1cb76b0;
    constexpr uint64_t swiftWitnessDiversity = 0xc6eb;
    const auto value = state.regs[valueReg];
    if (state.pc == guestBegin + swiftWitnessAuthOffset &&
        state.regs[modifierReg] == swiftWitnessDiversity &&
        std::memcmp(activeGuest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16) == 0) {
        for (size_t i = 0; i < HM_TARGET_SWIFT_WITNESS_COUNT; ++i) {
            const auto &record = HM_TARGET_SWIFT_WITNESSES[i];
            if (state.regs[30] != base + record.caller || value != guestBegin + record.target) continue;
            uint64_t current;
            std::memcpy(&current, reinterpret_cast<const void *>(base + record.slot), sizeof(current));
            if (current != value) continue;
            const auto signedValue = hm_pac_sign_pointer(value, swiftWitnessDiversity, 2);
            state.regs[valueReg] = signedValue;
            HmDarwinTrap trace {};
            trace.number = -1005;
            trace.arguments[0] = base + record.slot;
            trace.arguments[1] = value;
            trace.arguments[2] = base + record.caller;
            trace.result[0] = signedValue;
            RecordTrap(state.pc, state.regs[30], trace, true);
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return true;
        }
    }
    if (state.pc == guestBegin + swiftWitnessAuthOffset &&
        state.regs[modifierReg] == swiftWitnessDiversity && InAppCode(state.regs[30]) &&
        std::memcmp(activeGuest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16) == 0) {
        // __swift5_proto uses 32-bit relative references: a valid conformance
        // may be aligned to four bytes. Whitelist its immutable descriptor
        // instead of rejecting it for not being pointer-aligned.
        for (size_t i = 0; i < HM_TARGET_SWIFT_LOCAL_CONFORMANCE_COUNT; ++i) {
            const auto &record = HM_TARGET_SWIFT_LOCAL_CONFORMANCES[i];
            if (value != base + record.offset) continue;
            uint64_t header[2];
            std::memcpy(header, activeApp + record.offset, sizeof(header));
            if (header[0] != record.first || header[1] != record.second) return false;
            const auto signedValue = hm_pac_sign_pointer(value, swiftWitnessDiversity, 2);
            state.regs[valueReg] = signedValue;
            HmDarwinTrap recordTrace {};
            recordTrace.number = -1002;
            if (inspectingUiSnapshot) ++uiSnapshot.localConformanceAdaptations;
            recordTrace.arguments[0] = value;
            recordTrace.arguments[1] = signedValue;
            recordTrace.result[0] = swiftWitnessDiversity;
            RecordTrap(state.pc, state.regs[30], recordTrace, true);
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return true;
        }
    }
    // ARM64 relative-indirect protocol references resolve through unsigned
    // GOT imports. The converter records each slot and its exact cache export;
    // never infer metadata ownership from a previous App's data addresses.
    bool abiDataAuthSite = false;
    if (std::memcmp(activeGuest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16) == 0) {
        for (size_t i = 0; i < HM_TARGET_SWIFT_ABI_AUTH_SITE_COUNT; ++i) {
            const auto &site = HM_TARGET_SWIFT_ABI_AUTH_SITES[i];
            if (state.pc != guestBegin + site.pc) continue;
            uint64_t words[2] {};
            std::memcpy(words, reinterpret_cast<const void *>(state.pc - 12), sizeof(words));
            abiDataAuthSite = words[0] == site.first && words[1] == site.second;
            break;
        }
    }
    if (abiDataAuthSite) {
        if (state.regs[modifierReg] == 0xae86) {
            for (size_t i = 0; i < HM_TARGET_SWIFT_LOCAL_TYPE_COUNT; ++i) {
                const auto &record = HM_TARGET_SWIFT_LOCAL_TYPES[i];
                const auto expected = base + record.offset;
                if (state.regs[valueReg] != expected) continue;
                uint64_t header[2] {};
                std::memcpy(header, reinterpret_cast<const void *>(expected), sizeof(header));
                if (header[0] != record.first || header[1] != record.second) return false;
                const auto signedValue = hm_pac_sign_pointer(expected, 0xae86, 2);
                state.regs[valueReg] = signedValue;
                HmDarwinTrap trace {};
                trace.number = -1003;
                trace.arguments[0] = expected;
                trace.arguments[1] = expected;
                trace.arguments[2] = 0xae86;
                trace.arguments[3] = 1;
                trace.result[0] = signedValue;
                RecordTrap(state.pc, state.regs[30], trace, true);
                trapCount.fetch_add(1, std::memory_order_relaxed);
                return true;
            }
        }
        for (size_t i = 0; i < HM_TARGET_SWIFT_ABI_REFERENCE_COUNT; ++i) {
            const auto &record = HM_TARGET_SWIFT_ABI_REFERENCES[i];
            const auto slot = base + record.slot;
            const auto expected = (record.cacheTarget == 1 ? guestBegin : base) + record.target;
            const auto modifier = (slot & 0x0000ffffffffffffULL) | (record.diversity << 48);
            if (state.regs[valueReg] != expected || state.regs[modifierReg] != modifier) continue;
            uint64_t current = 0;
            std::memcpy(&current, reinterpret_cast<const void *>(slot), sizeof(current));
            if (current != expected) return false;
            if (record.cacheTarget == 0) {
                uint64_t header[2] {};
                std::memcpy(header, reinterpret_cast<const void *>(expected), sizeof(header));
                if (header[0] != record.first || header[1] != record.second) return false;
            } else if (record.cacheTarget == 2) {
                uint64_t metadata[2] {};
                std::memcpy(metadata, reinterpret_cast<const void *>(slot + 8), sizeof(metadata));
                if (metadata[0] != record.first || metadata[1] != base + record.second) return false;
            }
            const auto signedValue = hm_pac_sign_pointer(expected, modifier, 2);
            state.regs[valueReg] = signedValue;
            HmDarwinTrap trace {};
            trace.number = -1003;
            trace.arguments[0] = slot;
            trace.arguments[1] = expected;
            trace.arguments[2] = modifier;
            trace.result[0] = signedValue;
            RecordTrap(state.pc, state.regs[30], trace, true);
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return true;
        }
    }
#endif
    return false;
}

bool AdaptSignedSwiftValueWitness(int number, siginfo_t *info, void *context)
{
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
    if (number != SIGSEGV || !info || !context || !activeProbe || !activeGuest ||
        activeApp != hm_target_image) return false;
    auto &state = static_cast<ucontext_t *>(context)->uc_mcontext;
    const auto base = reinterpret_cast<uintptr_t>(activeApp);
    if (!InAppCode(state.pc) ||
        std::memcmp(activeGuest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16)) return false;
    for (size_t i = 0; i < HM_TARGET_SWIFT_VALUE_WITNESS_LOAD_COUNT; ++i) {
        const auto &record = HM_TARGET_SWIFT_VALUE_WITNESS_LOADS[i];
        if (state.pc != base + record.pc) continue;
        // The packager bounded this pair to the immutable App __text. App
        // code is outside the cache/heap address space accepted by copy_in.
        if (record.pc < 4 || record.pc > HM_TARGET_SPAN - 4) return false;
        uint32_t instructions[2];
        std::memcpy(instructions, activeApp + record.pc - 4, sizeof(instructions));
        if (instructions[0] != record.metadataLoad || instructions[1] != record.layoutLoad) return false;
        const auto tableRegister = record.metadataLoad & 31;
        const auto metadataRegister = (record.metadataLoad >> 5) & 31;
        const auto metadata = state.regs[metadataRegister];
        if ((metadata & 7) || metadata < 8) return false;
        uint64_t stored = 0;
        const auto slot = metadata - 8;
        if (hm_guest_copy_in(activeGuest, slot, reinterpret_cast<uint8_t *>(&stored), 8) ||
            stored != state.regs[tableRegister]) return false;
        const auto raw = hm_pac_strip_data(stored);
        const auto field = ((record.layoutLoad >> 10) & 0xfff) * 8;
        if (raw == stored || (raw & 7) ||
            reinterpret_cast<uintptr_t>(info->si_addr) != stored + field) return false;
        // Validate the original DA signature. Never modify Apple metadata or
        // turn an invalid pointer into an accepted one by simply stripping it.
        const auto modifier = (slot & 0x0000ffffffffffffULL) | (uint64_t(0x2e3f) << 48);
        const auto expected = hm_pac_sign_pointer(raw, modifier, 2);
        if (inspectingUiSnapshot) {
            uiSnapshot.valueWitnessStored = stored;
            uiSnapshot.valueWitnessExpected = expected;
        }
        if (expected != stored) return false;
        uint8_t layout[88];
        if (hm_guest_copy_in(activeGuest, raw, layout, sizeof(layout))) return false;
        state.regs[tableRegister] = raw;
        if (inspectingUiSnapshot) ++uiSnapshot.valueWitnessAdaptations;
        HmDarwinTrap trace {};
        trace.number = -1007;
        trace.arguments[0] = slot;
        trace.arguments[1] = stored;
        trace.arguments[2] = modifier;
        trace.result[0] = raw;
        RecordTrap(state.pc, state.regs[30], trace, true);
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
#endif
    return false;
}

bool DispatchSwiftValueWitnessAddress(int number, void *context)
{
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
    if (number != SIGTRAP || !context || !activeProbe || !activeGuest || activeApp != hm_target_image) return false;
    auto &state = static_cast<ucontext_t *>(context)->uc_mcontext;
    const auto base = reinterpret_cast<uintptr_t>(activeApp);
    if (!InAppCode(state.pc) || std::memcmp(activeGuest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16)) return false;
    if (guestStopping && guestStopping->load(std::memory_order_acquire)) {
        cancelledByScheduler = true;
        return false;
    }
    for (size_t i = 0; i < HM_TARGET_SWIFT_VWT_ADDRESS_SITE_COUNT; ++i) {
        const auto &site = HM_TARGET_SWIFT_VWT_ADDRESS_SITES[i];
        if (state.pc != base + site.pc) continue;
        uint32_t words[2] {};
        std::memcpy(words, activeApp + site.pc - 4, sizeof(words));
        if (words[0] != site.metadataLoad || words[1] != HM_TARGET_SWIFT_VWT_ADDRESS_BRK) return false;
        const auto tableRegister = site.metadataLoad & 31;
        const auto metadataRegister = (site.metadataLoad >> 5) & 31;
        const auto metadata = state.regs[metadataRegister];
        if (metadata < 8 || (metadata & 7)) return false;
        const auto slot = metadata - 8;
        uint64_t stored = 0;
        if (hm_guest_copy_in(activeGuest, slot, reinterpret_cast<uint8_t *>(&stored), sizeof(stored)) ||
            stored != state.regs[tableRegister]) return false;
        const auto raw = hm_pac_strip_data(stored);
        const auto modifier = (slot & 0x0000ffffffffffffULL) | (uint64_t(0x2e3f) << 48);
        bool valid = hm_pac_sign_pointer(raw, modifier, 2) == stored;
        if (!valid && raw == stored) {
            for (size_t j = 0; j < HM_TARGET_SWIFT_ABI_REFERENCE_COUNT; ++j) {
                const auto &reference = HM_TARGET_SWIFT_ABI_REFERENCES[j];
                const auto expected = (reference.cacheTarget == 1 ? guestBegin : base) + reference.target;
                if (reference.diversity == 0x2e3f && slot == base + reference.slot && raw == expected) {
                    valid = true; break;
                }
            }
        }
        if (!valid || (raw & 7)) return false;
        uint8_t layout[88] {};
        if (hm_guest_copy_in(activeGuest, raw, layout, sizeof(layout))) return false;
        MarkAppCodeExecuted(state.pc);
        const auto destination = site.operation & 31;
        state.regs[destination] = raw + 64;
        HmDarwinTrap trace {};
        trace.number = -1008;
        trace.arguments[0] = slot;
        trace.arguments[1] = stored;
        trace.arguments[2] = modifier;
        trace.arguments[3] = site.operation;
        trace.result[0] = raw + 64;
        RecordTrap(state.pc, state.regs[30], trace, true);
        state.pc += 4;
        swiftVwtAddressBridges.fetch_add(1, std::memory_order_relaxed);
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
#endif
    return false;
}

void ProbeSignal(int number, siginfo_t *info, void *context)
{
    if ((number == SIGBUS || number == SIGSEGV) && activeProbe && activeGuest && info) {
        const auto savedErrno = errno;
        const bool loaded = hm_cache_data_fault(activeGuest, reinterpret_cast<uintptr_t>(info->si_addr));
        errno = savedErrno;
        if (loaded) return;
    }
    if (DispatchSwiftValueWitnessAddress(number, context)) return;
    if (AdaptSignedSwiftValueWitness(number, info, context)) return;
    if (AdaptUnsignedObjcPointer(number, context)) return;
    if (DispatchDarwinTrap(number, context)) return;
    if (activeProbe) {
        if (inspectingUiSnapshot) {
            uiSnapshot.signal = number;
            uiSnapshot.faultAddress = info ? reinterpret_cast<uintptr_t>(info->si_addr) : 0;
#if defined(__aarch64__)
            if (context) {
                const auto &state = static_cast<ucontext_t *>(context)->uc_mcontext;
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                    "ProbeSignal: signo=%{public}d, pc=0x%{public}llx, lr=0x%{public}llx, insn=0x%{public}08x",
                    number, (unsigned long long)state.pc, (unsigned long long)state.regs[30],
                    *reinterpret_cast<const uint32_t *>(state.pc));
                uiSnapshot.faultPc = state.pc;
                uiSnapshot.faultLr = state.regs[30];
                std::copy(std::begin(state.regs), std::end(state.regs), uiSnapshot.faultRegisters);
                if (state.regs[29] >= sizeof(uiSnapshot.faultFrameBytes)) {
                    uiSnapshot.capturedFrameBytes = !hm_guest_copy_in(activeGuest,
                        state.regs[29] - sizeof(uiSnapshot.faultFrameBytes),
                        uiSnapshot.faultFrameBytes, sizeof(uiSnapshot.faultFrameBytes));
                }
                if (uiSnapshot.capturedFrameBytes) {
                    static constexpr char hex[] = "0123456789abcdef";
                    char encoded[sizeof(uiSnapshot.faultFrameBytes) * 2 + 1] {};
                    for (size_t i = 0; i < sizeof(uiSnapshot.faultFrameBytes); ++i) {
                        encoded[i * 2] = hex[uiSnapshot.faultFrameBytes[i] >> 4];
                        encoded[i * 2 + 1] = hex[uiSnapshot.faultFrameBytes[i] & 15];
                    }
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                        "Scene fault context: x24=0x%{public}llx x25=0x%{public}llx fp=0x%{public}llx frameBeforeFP=%{public}s",
                        (unsigned long long)state.regs[24], (unsigned long long)state.regs[25],
                        (unsigned long long)state.regs[29], encoded);
                }
                if (static_cast<int32_t>(state.regs[16]) == 521 && activeGuest) {
                    for (size_t i = 0; i + 1 < sizeof(uiSnapshot.abortReason); ++i) {
                        char byte = 0;
                        if (hm_guest_copy_in(activeGuest, state.regs[4] + i,
                                reinterpret_cast<uint8_t *>(&byte), 1) || !byte) break;
                        uiSnapshot.abortReason[i] = byte >= 32 && byte < 127 ? byte : '?';
                    }
                }
                for (size_t i = 0; i < 8; ++i) uiSnapshot.faultArguments[i] = state.regs[i];
                uint64_t frame = state.regs[29];
                while (uiSnapshot.faultFrameCount < std::size(uiSnapshot.faultFrames)) {
                    uint64_t record[2];
                    if ((frame & 15) || !activeGuest || hm_guest_copy_in(activeGuest, frame,
                            reinterpret_cast<uint8_t *>(record), sizeof(record))) break;
                    const auto next = hm_pac_strip_data(record[0]);
                    uiSnapshot.faultFrames[uiSnapshot.faultFrameCount++] =
                        hm_pac_strip_instruction(record[1]);
                    if (next <= frame) break;
                    frame = next;
                }
            }
#endif
            siglongjmp(*activeProbe, 1);
        }
        caughtSignal = number;
#if defined(__aarch64__)
        if (context) {
            const auto &state = static_cast<ucontext_t *>(context)->uc_mcontext;
            dispatchFaultCall = dispatchingCall;
            for (size_t i = 0; i < 8; ++i) dispatchFaultArguments[i] = dispatchingArguments[i];
            std::memset(dispatchFaultPath, 0, sizeof(dispatchFaultPath));
            if (dispatchFaultCall && activeGuest && dispatchingArguments[0]) {
                for (size_t i = 0; i + 1 < sizeof(dispatchFaultPath); ++i) {
                    char byte = 0;
                    if (hm_guest_copy_in(activeGuest, dispatchingArguments[0] + i,
                        reinterpret_cast<uint8_t *>(&byte), 1) || !byte) break;
                    dispatchFaultPath[i] = byte >= 32 && byte < 127 ? byte : '?';
                }
            }
            faultPc = state.pc;
            faultLr = state.regs[30];
            faultSp = state.sp;
            capturedFaultStack = activeGuest && !hm_guest_copy_in(activeGuest, faultSp,
                faultStackBytes, sizeof(faultStackBytes));
            capturedFaultPc = activeGuest && !hm_guest_copy_in(activeGuest, faultPc,
                faultPcBytes, sizeof(faultPcBytes));
            lastSyscall = static_cast<int64_t>(state.regs[16]);
            for (size_t i = 0; i < 8; ++i) faultArguments[i] = state.regs[i];
            for (size_t i = 0; i < std::size(faultRegisters); ++i) faultRegisters[i] = state.regs[19 + i];
            for (size_t i = 0; i < 11; ++i) faultVolatile[i] = state.regs[8 + i];
            capturedX17 = activeGuest && !hm_guest_copy_in(activeGuest, state.regs[17],
                faultX17Bytes, sizeof(faultX17Bytes));
            faultFrameCount = 0;
            std::memset(faultString, 0, sizeof(faultString));
            std::memset(faultFormat, 0, sizeof(faultFormat));
            if (activeGuest) {
                for (size_t i = 0; i + 1 < sizeof(faultString); ++i) {
                    char byte = 0;
                    if (hm_guest_copy_in(activeGuest, state.regs[20] + i,
                        reinterpret_cast<uint8_t *>(&byte), 1)) break;
                    if (!byte) break;
                    faultString[i] = byte >= 32 && byte < 127 ? byte : '?';
                }
                for (size_t i = 0; i + 1 < sizeof(faultFormat); ++i) {
                    char byte = 0;
                    if (hm_guest_copy_in(activeGuest, state.regs[2] + i,
                        reinterpret_cast<uint8_t *>(&byte), 1)) break;
                    if (!byte) break;
                    faultFormat[i] = byte >= 32 && byte < 127 ? byte : '?';
                }
                uint64_t frame = state.regs[29];
                for (size_t i = 0; i < sizeof(faultFrames) / sizeof(faultFrames[0]); ++i) {
                    uint64_t record[2];
                    if (frame & 15 || hm_guest_copy_in(activeGuest, frame,
                        reinterpret_cast<uint8_t *>(record), sizeof(record))) break;
                    constexpr uint64_t pointerMask = 0x0000ffffffffffffULL;
                    const uint64_t returnAddress = record[1] & pointerMask;
                    const uint64_t nextFrame = record[0] & pointerMask;
                    if (!returnAddress) break;
                    MarkAppCodeExecuted(returnAddress);
                    faultFrames[faultFrameCount++] = returnAddress;
                    if (nextFrame <= frame) break;
                    frame = nextFrame;
                }
            }
            if (activeGuest && unsupportedDarwinCall) {
                if (static_cast<int32_t>(lastSyscall) == -47) {
                    const auto size = state.regs[2] >> 32;
                    if (size >= 24 && size <= sizeof(machRequest) &&
                        !hm_guest_copy_in(activeGuest, state.regs[0], machRequest, size))
                        machRequestSize = size;
                }
                if (static_cast<int32_t>(lastSyscall) == -24)
                    capturedPortOptions = !hm_guest_copy_in(activeGuest, state.regs[1],
                        reinterpret_cast<uint8_t *>(portOptions), sizeof(portOptions));
                uint64_t path = static_cast<int32_t>(lastSyscall) == 5 ? state.regs[0] : 0;
                if (static_cast<int32_t>(lastSyscall) == 463) path = state.regs[1];
                if (static_cast<int32_t>(lastSyscall) == 521) path = state.regs[4];
                size_t limit = sizeof(requestedPath) - 1;
                uint32_t mib[2] {};
                if (static_cast<int32_t>(lastSyscall) == 202 && state.regs[1] == 2 &&
                    !hm_guest_copy_in(activeGuest, state.regs[0], reinterpret_cast<uint8_t *>(mib), sizeof(mib)) &&
                    mib[0] == 0 && mib[1] == 3) {
                    path = state.regs[4];
                    if (state.regs[5] < limit) limit = state.regs[5];
                }
                for (size_t i = 0; path && i < limit; ++i) {
                    if (hm_guest_copy_in(activeGuest, path + i,
                        reinterpret_cast<uint8_t *>(requestedPath + i), 1)) {
                        requestedPath[0] = 0; break;
                    }
                    if (!requestedPath[i]) break;
                }
            }
        }
        faultAddress = info ? reinterpret_cast<uintptr_t>(info->si_addr) : 0;
#endif
        siglongjmp(*activeProbe, 1);
    }
    for (size_t i = 0; i < signalCount; ++i) {
        if (signals[i] != number) continue;
        const auto &previous = previousActions[i];
        if (previous.sa_handler == SIG_IGN) return;
        if (previous.sa_handler == SIG_DFL) {
            sigaction(number, &previous, nullptr);
            raise(number);
        } else if (previous.sa_flags & SA_SIGINFO) {
            previous.sa_sigaction(number, info, context);
        } else {
            previous.sa_handler(number);
        }
        return;
    }
}

#if !defined(__aarch64__) || !defined(HM_HAS_AOT_TARGET)
uint64_t GuestObjcRuntimeSymbol(const char *)
{
    return 0;
}
#endif

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
// objc_setExceptionPreprocessor takes and returns IA/zero function pointers.
// The matching cache implementation authenticates the old slot and re-signs
// the replacement with its address discriminator. Preserve Foundation's own
// preprocessor and the exception it returns; observe only this diagnostic.
uint64_t previousExceptionPreprocessor = 0;
bool exceptionObserverInstalled = false;

uint64_t GuestObjcRuntimeSymbol(const char *name)
{
    const auto *guest = activeGuest ? activeGuest : g_activeGuest;
    const auto base = guestBegin ? guestBegin : g_guestBegin;
    if (!guest || !base || std::memcmp(guest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16)) return 0;
    for (size_t i = 0; i < HM_TARGET_OBJC_RUNTIME_SYMBOL_COUNT; ++i) {
        const auto &symbol = HM_TARGET_OBJC_RUNTIME_SYMBOLS[i];
        if (!std::strcmp(name, symbol.name)) return base + symbol.offset;
    }
    return 0;
}

// Minimal Objective-C call bridge used by the workspace configuration block.
// The block can be invoked after HmProbeUiScene's local lambdas have gone out
// of scope, so it must not capture those lambdas or host-side C++ objects.
void *CallGuestObject(void *receiver, const char *name, void *a0 = nullptr,
    void *a1 = nullptr, void *a2 = nullptr, void *a3 = nullptr, void *a4 = nullptr)
{
    if (!receiver) return nullptr;
    using RegisterSelector = void *(*)(const char *);
    using GetObjectClass = void *(*)(void *);
    using RespondsToSelector = bool (*)(void *, void *);
    using GetImplementation = void *(*)(void *, void *);
    const auto registerSelector = reinterpret_cast<RegisterSelector>(
        hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_sel_registerName"), 0, 0));
    const auto getObjectClass = reinterpret_cast<GetObjectClass>(
        hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_object_getClass"), 0, 0));
    const auto respondsToSelector = reinterpret_cast<RespondsToSelector>(
        hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_class_respondsToSelector"), 0, 0));
    const auto getImplementation = reinterpret_cast<GetImplementation>(
        hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_class_getMethodImplementation"), 0, 0));
    if (!registerSelector || !getObjectClass || !respondsToSelector || !getImplementation) return nullptr;
    void *methodSelector = reinterpret_cast<void *>(hm_pac_strip_data(
        reinterpret_cast<uint64_t>(registerSelector(name))));
    void *cls = getObjectClass(receiver);
    if (!cls || !respondsToSelector(cls, methodSelector)) return nullptr;
    void *implementation = getImplementation(cls, methodSelector);
    if (!implementation) return nullptr;
    implementation = reinterpret_cast<void *>(hm_pac_sign_pointer(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(implementation)), 0, 0));
    using ObjectMethod = void *(*)(void *, void *, void *, void *, void *, void *, void *);
    return reinterpret_cast<ObjectMethod>(implementation)(receiver, methodSelector, a0, a1, a2, a3, a4);
}

struct WorkspaceBlockDescriptor {
    uintptr_t reserved;
    uintptr_t size;
};

struct WorkspaceDefinitionBlock {
    void *isa;
    uint32_t flags;
    uint32_t reserved;
    void (*invoke)(WorkspaceDefinitionBlock *, void *);
    WorkspaceBlockDescriptor *descriptor;
    void *identityClass;
    void *uuid;
    void *specification;
};

void WorkspaceDefinitionInvoke(WorkspaceDefinitionBlock *block, void *definition)
{
    if (!block || !definition) return;
    void *identity = CallGuestObject(block->identityClass, "identityForIdentifier:", block->uuid);
    CallGuestObject(definition, "setIdentity:", identity);
    CallGuestObject(definition, "setSpecification:", block->specification);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Workspace definition block: definition=%{public}p identity=%{public}p specification=%{public}p",
        definition, identity, block->specification);
}

std::atomic<uint64_t> appleHidDeliveryManager {0};
bool IsLocalHidClient(void *token)
{
    if (!token) return false;
    using ObjectClass = void *(*)(void *);
    using Selector = void *(*)(const char *);
    using GetImp = void *(*)(void *, void *);
    const auto objectClass = reinterpret_cast<ObjectClass>(GuestObjcRuntimeSymbol("_object_getClass"));
    const auto selector = reinterpret_cast<Selector>(GuestObjcRuntimeSymbol("_sel_registerName"))("pid");
    const auto imp = reinterpret_cast<GetImp>(GuestObjcRuntimeSymbol("_class_getMethodImplementation"))(objectClass(token), selector);
    using Pid = int32_t (*)(void *, void *);
    return imp && reinterpret_cast<Pid>(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(imp)))(token, selector) == getpid();
}
void *AppleHidManagerForClient(void *, void *, void *token)
{
    return IsLocalHidClient(token) ? reinterpret_cast<void *>(appleHidDeliveryManager.load(std::memory_order_acquire)) : nullptr;
}
uint64_t AppleHidPermittedRules(void *, void *, void *token)
{
    // iOS 27 submitRuleChanges: consumes bits 0..8. The in-process server
    // accepts only this guest's audit identity; other clients get no rules.
    return IsLocalHidClient(token) ? 0x1ff : 0;
}

void DumpGuestConnectionClass(const char *name)
{
    using GetClass = void *(*)(const char *);
    using ObjectClass = void *(*)(void *);
    using CopyMethods = void **(*)(void *, unsigned *);
    using MethodName = void *(*)(void *);
    using MethodImp = uint64_t (*)(void *);
    using GuestFree = void (*)(void *);
    const auto getClass = reinterpret_cast<GetClass>(GuestObjcRuntimeSymbol("_objc_getClass"));
    const auto objectClass = reinterpret_cast<ObjectClass>(GuestObjcRuntimeSymbol("_object_getClass"));
    const auto copyMethods = reinterpret_cast<CopyMethods>(GuestObjcRuntimeSymbol("_class_copyMethodList"));
    const auto methodName = reinterpret_cast<MethodName>(GuestObjcRuntimeSymbol("_method_getName"));
    const auto methodImp = reinterpret_cast<MethodImp>(GuestObjcRuntimeSymbol("_method_getImplementation"));
    const auto freeMethods = reinterpret_cast<GuestFree>(GuestObjcRuntimeSymbol("_free"));
    void *cls = getClass(name);
    if (!cls) return;
    for (unsigned meta = 0; meta < 2; ++meta) {
        unsigned count = 0;
        auto **methods = copyMethods(meta ? objectClass(cls) : cls, &count);
        if (!methods) continue;
        for (unsigned i = 0; i < count && i < 2048; ++i) {
            char selector[192] {};
            const auto address = hm_pac_strip_data(reinterpret_cast<uint64_t>(methodName(methods[i])));
            for (size_t n = 0; n + 1 < sizeof(selector); ++n) {
                if (hm_guest_copy_in(activeGuest, address + n,
                        reinterpret_cast<uint8_t *>(selector + n), 1) || !selector[n]) break;
            }
            if (!std::strstr(selector, "onnect") && !std::strstr(selector, "lient") &&
                !std::strstr(selector, "ervice") && !std::strstr(selector, "ndpoint") &&
                !std::strstr(selector, "nitialize") && !std::strstr(selector, "init") &&
                !std::strstr(selector, "ontext") && !std::strstr(selector, "actory") &&
                !std::strstr(selector, "shared") && !std::strstr(selector, "ctiv") &&
                !std::strstr(selector, "oreground")) continue;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosConnection",
                "%{public}s %{public}s%{public}s cache+0x%{public}llx", name, meta ? "+" : "-", selector,
                (unsigned long long)(hm_pac_strip_instruction(methodImp(methods[i])) - guestBegin));
        }
        freeMethods(methods);
    }
}

void RestoreExceptionObserver()
{
    if (!exceptionObserverInstalled) return;
    using SetPreprocessor = uint64_t (*)(uint64_t);
    reinterpret_cast<SetPreprocessor>(GuestObjcRuntimeSymbol("_objc_setExceptionPreprocessor"))(previousExceptionPreprocessor);
    exceptionObserverInstalled = false;
}

void *ObserveSceneException(void *exception)
{
    const auto previous = previousExceptionPreprocessor;
    if (inspectingUiSnapshot) RestoreExceptionObserver();
    if (previous) {
        using Preprocessor = void *(*)(void *);
        exception = reinterpret_cast<Preprocessor>(hm_pac_auth_function(previous))(exception);
    }
    if (!inspectingUiSnapshot || !exception) return exception;
    uiSnapshot.exceptionObject = reinterpret_cast<uint64_t>(exception);
    using RegisterSelector = void *(*)(const char *);
    using GetClass = void *(*)(void *);
    using GetImp = uint64_t (*)(void *, void *);
    using Unary = void *(*)(void *, void *);
    auto call = [](void *object, const char *name) -> void * {
        if (!object) return nullptr;
        auto selector = reinterpret_cast<void *>(hm_pac_strip_data(reinterpret_cast<uint64_t>(
            reinterpret_cast<RegisterSelector>(GuestObjcRuntimeSymbol("_sel_registerName"))(name))));
        auto cls = reinterpret_cast<GetClass>(GuestObjcRuntimeSymbol("_object_getClass"))(object);
        auto imp = reinterpret_cast<GetImp>(GuestObjcRuntimeSymbol("_class_getMethodImplementation"))(cls, selector);
        return imp ? reinterpret_cast<Unary>(hm_pac_auth_function(imp))(object, selector) : nullptr;
    };
    auto copy = [&](const char *property, char *output, size_t capacity) {
        const auto text = reinterpret_cast<uint64_t>(call(call(exception, property), "UTF8String"));
        for (size_t n = 0; text && n + 1 < capacity; ++n) {
            uint8_t byte = 0;
            if (hm_guest_copy_in(activeGuest, text + n, &byte, 1) || !byte) break;
            output[n] = byte >= 32 || byte == '\n' ? static_cast<char>(byte) : '?';
        }
    };
    uint64_t frame = reinterpret_cast<uint64_t>(__builtin_frame_address(0));
    while (uiSnapshot.exceptionFrameCount < std::size(uiSnapshot.exceptionFrames)) {
        uint64_t record[2];
        if ((frame & 15) || hm_guest_copy_in(activeGuest, frame,
                reinterpret_cast<uint8_t *>(record), sizeof(record))) break;
        uiSnapshot.exceptionFrames[uiSnapshot.exceptionFrameCount++] = hm_pac_strip_instruction(record[1]);
        const auto next = hm_pac_strip_data(record[0]);
        if (next <= frame) break;
        frame = next;
    }
    copy("name", uiSnapshot.exceptionName, sizeof(uiSnapshot.exceptionName));
    copy("reason", uiSnapshot.exceptionReason, sizeof(uiSnapshot.exceptionReason));
    OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosException",
        "ObserveSceneException: name=%{public}s reason=%{public}s",
        uiSnapshot.exceptionName, uiSnapshot.exceptionReason);
    if (activeProbe && inspectingUiSnapshot) {
        RestoreExceptionObserver();
        siglongjmp(*activeProbe, 1);
    }
    return exception;
}

void InstallExceptionObserver()
{
    using SetPreprocessor = uint64_t (*)(uint64_t);
    const auto observer = hm_pac_sign_pointer(reinterpret_cast<uint64_t>(ObserveSceneException), 0, 0);
    previousExceptionPreprocessor = reinterpret_cast<SetPreprocessor>(GuestObjcRuntimeSymbol("_objc_setExceptionPreprocessor"))(observer);
    exceptionObserverInstalled = true;
}
#endif

extern "C" uint32_t hm_process_core_animation_port(void *process);
extern "C" int hm_ca_renderer_render_layer(void *rootLayer, void *sceneContext, uint32_t width, uint32_t height,
    uint8_t *output, size_t outputSize, char *error, size_t errorSize);

struct SceneDelegateCall {
    void *delegate;
    void *scene;
    void *session;
    void *options;
    std::atomic<bool> *done;
    sigjmp_buf *returnJump;
};

void SceneDelegateWillConnectOnMain(void *context)
{
#if defined(__aarch64__)
    auto *call = static_cast<SceneDelegateCall *>(context);
    using RegisterSelector = void *(*)(const char *);
    using GetObjectClass = void *(*)(void *);
    using GetMethodImplementation = void *(*)(void *, void *);
    const auto registerSelector = reinterpret_cast<RegisterSelector>(GuestObjcRuntimeSymbol("_sel_registerName"));
    const auto getObjectClass = reinterpret_cast<GetObjectClass>(GuestObjcRuntimeSymbol("_object_getClass"));
    const auto getImplementation = reinterpret_cast<GetMethodImplementation>(GuestObjcRuntimeSymbol("_class_getMethodImplementation"));
    void *selector = registerSelector("scene:willConnectToSession:options:");
    selector = reinterpret_cast<void *>(hm_pac_strip_data(reinterpret_cast<uint64_t>(selector)));
    void *implementation = getImplementation(getObjectClass(call->delegate), selector);
    if (!implementation) return;
    implementation = reinterpret_cast<void *>(hm_pac_sign_pointer(
        hm_pac_strip_instruction(reinterpret_cast<uint64_t>(implementation)), 0, 0));
    using Method = void (*)(void *, void *, void *, void *, void *);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "SceneDelegateWillConnectOnMain entry");
    reinterpret_cast<Method>(implementation)(call->delegate, selector, call->scene, call->session, call->options);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "SceneDelegateWillConnectOnMain returned");
    if (call->done) call->done->store(true, std::memory_order_release);
    if (call->returnJump) siglongjmp(*call->returnJump, 1);
#endif
}

// Experimental scene bring-up after the original App run has stopped. This
// may invoke lifecycle callbacks; it never establishes a rendered-frame claim.
extern "C" int HmProbeUiScene()
{
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
    struct GuestStoppingGuard {
        std::atomic<bool> *previous;
        ~GuestStoppingGuard() { guestStopping = previous; }
    } stoppingGuard {guestStopping};
    // This independent post-run scene probe must not inherit the original App
    // run's stop gate. Other worker threads retain their own stop state.
    guestStopping = nullptr;
    using GetClass = void *(*)(const char *);
    using RegisterSelector = void *(*)(const char *);
    using GetObjectClass = void *(*)(void *);
    using GetMethodImplementation = void *(*)(void *, void *);
    using UnaryMethod = void *(*)(void *, void *);
    using CountMethod = unsigned long (*)(void *, void *);

    const auto *guest = activeGuest ? activeGuest : g_activeGuest;
    const auto base = guestBegin ? guestBegin : g_guestBegin;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "HmProbeUiScene: guest=%{public}p base=%{public}p",
        guest, reinterpret_cast<void*>(base));
    if (!guest) return 0;
    const auto getClass = reinterpret_cast<GetClass>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_objc_getClass"), 0, 0));
    const auto getObjectClass = reinterpret_cast<GetObjectClass>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_object_getClass"), 0, 0));
    using GetClassName = const char *(*)(void *);
    const auto getClassName = reinterpret_cast<GetClassName>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_class_getName"), 0, 0));
    using CopyIvarList = void **(*)(void *, unsigned int *);
    using IvarGetName = const char *(*)(void *);
    using IvarGetOffset = ptrdiff_t (*)(void *);
    const auto copyIvarList = reinterpret_cast<CopyIvarList>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_class_copyIvarList"), 0, 0));
    const auto ivarGetName = reinterpret_cast<IvarGetName>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_ivar_getName"), 0, 0));
    const auto ivarGetOffset = reinterpret_cast<IvarGetOffset>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_ivar_getOffset"), 0, 0));
    const auto registerSelector = reinterpret_cast<RegisterSelector>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_sel_registerName"), 0, 0));
    auto selector = [&](const char *name) -> void * {
        // Clang declares SEL's cross-language ABI with the "strip" policy
        // (__ptrauth_objc_sel_abi); IMP function pointers authenticate below.
        return reinterpret_cast<void *>(hm_pac_strip_data(
            reinterpret_cast<uint64_t>(registerSelector(name))));
    };
    const auto getImplementation =
        reinterpret_cast<GetMethodImplementation>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_class_getMethodImplementation"), 0, 0));
    using RespondsToSelector = bool (*)(void *, void *);
    const auto respondsToSelector =
        reinterpret_cast<RespondsToSelector>(hm_pac_sign_pointer(GuestObjcRuntimeSymbol("_class_respondsToSelector"), 0, 0));
    auto lookup = [&](void *object, const char *name) -> void * {
        if (!object) return nullptr;
        const auto methodSelector = selector(name);
        const auto cls = getObjectClass(object);
        if (!cls || !respondsToSelector(cls, methodSelector)) return nullptr;
        const auto implementation = getImplementation(cls, methodSelector);
        if (!implementation) return nullptr;
        const auto raw = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(implementation));
        return reinterpret_cast<void *>(hm_pac_sign_pointer(raw, 0, 0));
    };
    auto callObject = [&](void *receiver, const char *name) -> void * {
        const auto methodSelector = selector(name);
        const auto implementation = lookup(receiver, name);
        if (!implementation) return nullptr;
        return reinterpret_cast<UnaryMethod>(implementation)(receiver, methodSelector);
    };
    auto callObjects = [&](void *receiver, const char *name, void *a0 = nullptr,
            void *a1 = nullptr, void *a2 = nullptr, void *a3 = nullptr, void *a4 = nullptr) -> void * {
        if (!receiver) return nullptr;
        const auto methodSelector = selector(name);
        const auto implementation = lookup(receiver, name);
        if (!implementation) return nullptr;
        using ObjectMethod = void *(*)(void *, void *, void *, void *, void *, void *, void *);
        return reinterpret_cast<ObjectMethod>(implementation)(receiver, methodSelector, a0, a1, a2, a3, a4);
    };
    auto callCount = [&](void *receiver, const char *name) -> unsigned long {
        const auto methodSelector = selector(name);
        const auto implementation = lookup(receiver, name);
        if (!implementation) return 0;
        return reinterpret_cast<CountMethod>(implementation)(receiver, methodSelector);
    };

    static constexpr bool kRunOffscreenProbeDuringWindowBringup = false;
    if (kRunOffscreenProbeDuringWindowBringup && !caRendererProbeAttempted.exchange(true, std::memory_order_acq_rel)) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
            "probe thread isMain=%{public}llu", callCount(getClass("NSThread"), "isMainThread"));
        std::vector<char> caProbeJson(16384, 0);
        hm_safe_ca_renderer_probe_scene3(caProbeJson.data(), caProbeJson.size());
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosCARenderer",
            "probe result: %{public}s", caProbeJson.data());
    }
    const bool attempted = uiSnapshot.attempted;
    const auto priorRetry = uiSnapshot.retryCount;
    const auto priorScene = uiSnapshot.uiScene;
    const auto priorSession = uiSnapshot.sceneSession;
    const auto priorConfig = uiSnapshot.sceneConfiguration;
    const auto priorFailureStage = uiSnapshot.failureStage;
    const auto priorFailurePc = uiSnapshot.faultPc;
    const auto priorWorkspaceFaultPc = uiSnapshot.workspaceFaultPc;
    uiSnapshot = {};
    uiSnapshot.failureStage = priorFailureStage;
    uiSnapshot.faultPc = priorFailurePc;
    uiSnapshot.workspaceFaultPc = priorWorkspaceFaultPc;
    uiSnapshot.attempted = attempted;
    uiSnapshot.retryCount = priorRetry;
    uiSnapshot.uiScene = priorScene;
    uiSnapshot.sceneSession = priorSession;
    uiSnapshot.sceneConfiguration = priorConfig;
    uiSnapshot.stage = 1;
    {
        using Dlsym = void *(*)(void *, const char *);
        const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
        using PthreadMain = int (*)();
        const auto pthreadMain = dlsym ? reinterpret_cast<PthreadMain>(
            dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "pthread_main_np")) : nullptr;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Scene thread identity: NSThread.main=%{public}lu pthread_main_np=%{public}d",
            callCount(getClass("NSThread"), "isMainThread"), pthreadMain ? pthreadMain() : -1);
    }
    {
        void *dlClass = getClass("CADisplayLink");
        if (dlClass) {
            void *addToRunLoop = getImplementation(dlClass, selector("addToRunLoop:forMode:"));
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "CADisplayLink addToRunLoop:forMode: impl=cache+0x%{public}llx",
                addToRunLoop ? (unsigned long long)(hm_pac_strip_instruction(
                    reinterpret_cast<uint64_t>(addToRunLoop)) - guestBegin) : 0ULL);
        }
    }
    using Dlsym = void *(*)(void *, const char *);
    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
    using MachInit = void (*)();
    const auto machInit = dlsym ? reinterpret_cast<MachInit>(
        dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "mach_init")) : nullptr;
    if (machInit) machInit();
    using RenderServerPort = uint32_t (*)(void *);
    const auto renderServerPort = reinterpret_cast<RenderServerPort>(
        GuestObjcRuntimeSymbol("_CARenderServerGetServerPort"));
    uint64_t taskSelfPointer = 0;
    uint32_t taskSelf = 0;
    if (activeGuest) {
        hm_cache_data_fault(activeGuest, 0x1e016b080ULL);
        hm_guest_copy_in(activeGuest, 0x1e016b080ULL, reinterpret_cast<uint8_t *>(&taskSelfPointer), 8);
        taskSelfPointer = hm_pac_strip_data(taskSelfPointer);
        if (taskSelfPointer) {
            hm_cache_data_fault(activeGuest, taskSelfPointer);
            hm_guest_copy_in(activeGuest, taskSelfPointer, reinterpret_cast<uint8_t *>(&taskSelf), 4);
        }
    }
    // Call-time gate witness: read every gate CARenderServerGetServerPort
    // consults, immediately around the direct call.
    uint8_t earlyB = 0xee, bssB = 0xee;
    uint32_t earlyG = 0xeeeeeeee, g3544v = 0xeeeeeeee, slotV = 0xeeeeeeee;
    if (activeGuest) {
        if (g_rsEarlyByte) hm_guest_copy_in(activeGuest, g_rsEarlyByte, &earlyB, 1);
        if (g_rsBssFlag) hm_guest_copy_in(activeGuest, g_rsBssFlag, &bssB, 1);
        if (g_rsEarlyGlobal) hm_guest_copy_in(activeGuest, g_rsEarlyGlobal,
            reinterpret_cast<uint8_t *>(&earlyG), 4);
        if (g_rs3544) hm_guest_copy_in(activeGuest, g_rs3544,
            reinterpret_cast<uint8_t *>(&g3544v), 4);
        if (g_rsBootstrapSlot) hm_guest_copy_in(activeGuest, g_rsBootstrapSlot,
            reinterpret_cast<uint8_t *>(&slotV), 4);
    }
    const uint32_t serverPort = renderServerPort ? renderServerPort(nullptr) : 0;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "CARenderServerGetServerPort=0x%{public}x taskSelfPointer=0x%{public}llx taskSelf=0x%{public}x",
        serverPort, (unsigned long long)taskSelfPointer, taskSelf);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "RS gates@call: earlyB=%{public}u earlyG=0x%{public}x g3544=0x%{public}x bssB=0x%{public}x slot=0x%{public}x",
        earlyB, earlyG, g3544v, bssB, slotV);
    // libxpc lookup-connection witness: the send path (0x18059dae8) reads
    // x25=[0x1e016b000+120], x24=[x25+24] (connection object), sends to
    // [x24+24] (full 64-bit struct pointer to xpc_pipe).
    if (activeGuest && g_libxpcPage) {
        uint64_t root = 0;
        if (hm_guest_copy_in(activeGuest, g_libxpcPage + 120,
                reinterpret_cast<uint8_t *>(&root), 8) == 0 && root) {
            uint64_t conn = 0;
            if (hm_guest_copy_in(activeGuest, root + 24,
                    reinterpret_cast<uint8_t *>(&conn), 8) == 0 && conn) {
                uint8_t c0 = 0, c4 = 0;
                uint64_t connSend = 0;
                hm_guest_copy_in(activeGuest, conn, &c0, 1);
                hm_guest_copy_in(activeGuest, conn + 4, &c4, 1);
                hm_guest_copy_in(activeGuest, conn + 24,
                    reinterpret_cast<uint8_t *>(&connSend), 8);
                const uint64_t connSendStripped = hm_pac_strip_data(connSend);

                uint32_t connWords[16] = {};
                hm_guest_copy_in(activeGuest, conn, reinterpret_cast<uint8_t *>(connWords), 64);

                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "libxpc conn: obj=0x%{public}llx c0=%{public}u c4=%{public}u connSend=0x%{public}llx stripped=0x%{public}llx",
                    (unsigned long long)conn, c0, c4,
                    (unsigned long long)connSend, (unsigned long long)connSendStripped);
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "libxpc conn words: [0..7]={0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x} [8..15]={0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x}",
                    connWords[0], connWords[1], connWords[2], connWords[3],
                    connWords[4], connWords[5], connWords[6], connWords[7],
                    connWords[8], connWords[9], connWords[10], connWords[11],
                    connWords[12], connWords[13], connWords[14], connWords[15]);

                uint32_t sendWords[16] = {};
                const bool sendOk = connSendStripped &&
                    hm_guest_copy_in(activeGuest, connSendStripped,
                        reinterpret_cast<uint8_t *>(sendWords), 64) == 0;
                if (connSendStripped) {
                    const uint32_t r32 = (sendOk && sendWords[8]) ? hm_process_port_rights(activeProcess, sendWords[8]) : 0;
                    const uint32_t r36 = (sendOk && sendWords[9]) ? hm_process_port_rights(activeProcess, sendWords[9]) : 0;
                    const uint32_t r40 = (sendOk && sendWords[10]) ? hm_process_port_rights(activeProcess, sendWords[10]) : 0;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "connSend obj 0x%{public}llx: %s w28(state)=%{public}u w32(p0)=0x%{public}x(r=%{public}u) w36(p1)=0x%{public}x(r=%{public}u) w40(p2)=0x%{public}x(r=%{public}u) w48(flags)=0x%{public}x",
                        (unsigned long long)connSendStripped, sendOk ? "mapped" : "UNMAPPED",
                        sendWords[7], sendWords[8], r32, sendWords[9], r36, sendWords[10], r40, sendWords[12]);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "connSend words: [0..7]={0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x} [8..15]={0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x,0x%{public}x}",
                        sendWords[0], sendWords[1], sendWords[2], sendWords[3],
                        sendWords[4], sendWords[5], sendWords[6], sendWords[7],
                        sendWords[8], sendWords[9], sendWords[10], sendWords[11],
                        sendWords[12], sendWords[13], sendWords[14], sendWords[15]);
                    if (sendWords[7] == 2) {
                        const uint32_t one = 1;
                        hm_guest_copy_out(activeGuest, connSendStripped + 28, reinterpret_cast<const uint8_t *>(&one), 4);
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Resetting connSend 0x%{public}llx state from 2 to 1 for bootstrap lookup test",
                            (unsigned long long)connSendStripped);
                    }
                }
            }
        }
    }
    // Diagnostic: call bootstrap_look_up("com.apple.CARenderServer") directly
    // through the same libxpc path CA uses. Distinguishes "libxpc lookup
    // mechanism broken" from "CA's call context differs".
    {
        using BootstrapLookUp = uint32_t (*)(uint32_t, const char *, uint32_t *);
        const auto lookUp = reinterpret_cast<BootstrapLookUp>(g_rsLookUpFn);
        uint32_t outPort = 0;
        const uint32_t lu = lookUp && slotV != 0xeeeeeeee && slotV != 0
            ? lookUp(slotV, "com.apple.CARenderServer", &outPort) : 0xdead;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "bootstrap_look_up(CARenderServer)=%{public}x out=0x%{public}x (fn=0x%{public}llx)",
            lu, outPort, (unsigned long long)g_rsLookUpFn);
        if (activeGuest && g_libxpcPage) {
            uint64_t root = 0;
            if (hm_guest_copy_in(activeGuest, g_libxpcPage + 120, reinterpret_cast<uint8_t *>(&root), 8) == 0 && root) {
                uint64_t conn = 0;
                if (hm_guest_copy_in(activeGuest, root + 24, reinterpret_cast<uint8_t *>(&conn), 8) == 0 && conn) {
                    uint64_t connSend = 0;
                    hm_guest_copy_in(activeGuest, conn + 24, reinterpret_cast<uint8_t *>(&connSend), 8);
                    const uint64_t stripped = hm_pac_strip_data(connSend);
                    uint32_t sendWordsAfter[16] = {};
                    if (stripped && hm_guest_copy_in(activeGuest, stripped, reinterpret_cast<uint8_t *>(sendWordsAfter), 64) == 0) {
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "connSend post-lookup: w28(state)=%{public}u w32=0x%{public}x w36=0x%{public}x w40=0x%{public}x w48=0x%{public}x",
                            sendWordsAfter[7], sendWordsAfter[8], sendWordsAfter[9], sendWordsAfter[10], sendWordsAfter[12]);
                    }
                }
            }
        }
    }
    const uint32_t initialClientPort = hm_process_core_animation_port(activeProcess);
    if (initialClientPort) {
        callObjects(getClass("CAContext"), "setClientPort:",
            reinterpret_cast<void *>(static_cast<uintptr_t>(initialClientPort)));
    }
    auto *applicationClass = getClass("UIApplication");
    if (!applicationClass) return 0;
    uiSnapshot.stage = 2;
    const auto sharedSelector = selector("sharedApplication");
    uiSnapshot.stage = 3;
    const auto sharedImplementation = getImplementation(
        getObjectClass(applicationClass), sharedSelector);
    if (!sharedImplementation) return 0;
    uiSnapshot.stage = 4;
    auto *application = reinterpret_cast<UnaryMethod>(
        hm_pac_sign_pointer(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(sharedImplementation)), 0, 0))(
        applicationClass, sharedSelector);
    uiSnapshot.application = reinterpret_cast<uint64_t>(application);
    if (!application) return 0;
    applicationEstablished.store(true, std::memory_order_release);
    const char *const applicationSelectors[] = {
        "_createSceneForSession:",
        "_createSceneForSession:withTransitionContext:",
        "_requestSceneSessionActivation:userActivity:options:errorHandler:",
        "requestSceneSessionActivation:userActivity:options:errorHandler:",
        "_sceneForSession:",
        "_supportsSceneLifecycle",
        "_isSceneLifecycleSupported",
    };
    const auto applicationClassObject = getObjectClass(application);
    for (uint32_t index = 0; index < 7; ++index) {
        if (respondsToSelector(applicationClassObject,
                selector(applicationSelectors[index]))) {
            uiSnapshot.applicationSelectorMask |= 1U << index;
        }
    }
    void *delegate = callObject(application, "delegate");
    uiSnapshot.delegate = reinterpret_cast<uint64_t>(delegate);
    if (delegate) {
        const auto delegateClass = getObjectClass(delegate);
        const char *const delegateSelectors[] = {
            "scene:willConnectToSession:options:",
            "application:configurationForConnectingSceneSession:options:",
            "_scene:willConnectToSession:options:",
        };
        for (uint32_t index = 0; index < 3; ++index) {
            if (respondsToSelector(delegateClass, selector(delegateSelectors[index]))) {
                uiSnapshot.delegateSelectorMask |= 1U << index;
            }
        }
    }
    uiSnapshot.stage = 5;
    void *windows = callObject(application, "windows");
    void *keyWindow = callObject(application, "keyWindow");
    void *connectedScenes = callObject(application, "connectedScenes");
    void *openSessions = callObject(application, "openSessions");
    const auto sceneCount = connectedScenes ? callCount(connectedScenes, "count") : 0;
    const auto sessionCount = openSessions ? callCount(openSessions, "count") : 0;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "AppStatus: keyWin=%{public}p scenes=%{public}p (cnt=%{public}lu) sessions=%{public}p (cnt=%{public}lu)",
        keyWindow, connectedScenes, sceneCount, openSessions, sessionCount);
    if ((!windows || callCount(windows, "count") == 0) && connectedScenes && sceneCount > 0) {
        void *firstScene = callObject(connectedScenes, "anyObject");
        if (firstScene) {
            uiSnapshot.uiScene = reinterpret_cast<uint64_t>(firstScene);
            windows = callObject(firstScene, "windows");
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Found scene from connectedScenes: %{public}p windows=%{public}p (count=%{public}lu)",
                firstScene, windows, windows ? callCount(windows, "count") : 0);
        }
    }
    uiSnapshot.stage = 6;
    uiSnapshot.windows = reinterpret_cast<uint64_t>(windows);
    uiSnapshot.windowCount = windows ? callCount(windows, "count") : 0;
    uiSnapshot.inspected = true;
    if (uiSnapshot.windowCount == 0 && uiSnapshot.uiScene == 0) {
        // UIKit may initialize BackBoard HID while the scene configuration is
        // updated, before the original stage-20 scene factory. Establish the
        // local HID server first so that path does not hit the bootstrap assert.
        if (hm_guest_pac_is_stripped() && !uiSnapshot.appleHidServerActivated) {
            sigjmp_buf earlyHidJump;
            auto *prevHidProbe = activeProbe;
            if (sigsetjmp(earlyHidJump, 1) == 0) {
                activeProbe = &earlyHidJump;
                uiSnapshot.appleHidServerAttempted = true;
                using Dlopen = void *(*)(const char *, int);
                auto guestDlopen = reinterpret_cast<Dlopen>(GuestObjcRuntimeSymbol("_dlopen"));
                const auto framework = "/System/Library/PrivateFrameworks/BackBoardHIDEventFoundation.framework/BackBoardHIDEventFoundation";
                void *path = callObjects(getClass("NSString"), "stringWithUTF8String:",
                    const_cast<char *>(framework));
                if (guestDlopen && path) guestDlopen(reinterpret_cast<const char *>(callObject(path, "UTF8String")), 2);
                void *manager = callObject(callObject(getClass("BKHIDEventDeliveryManager"), "alloc"), "init");
                using AllocateClass = void *(*)(void *, const char *, size_t);
                using RegisterClass = void (*)(void *);
                using AddMethod = bool (*)(void *, void *, void *, const char *);
                void *adapterClass = getClass("HarmoniosHIDLocalClientProvider");
                if (!adapterClass) {
                    adapterClass = reinterpret_cast<AllocateClass>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"))(
                        getClass("NSObject"), "HarmoniosHIDLocalClientProvider", 0);
                    const auto addMethod = reinterpret_cast<AddMethod>(GuestObjcRuntimeSymbol("_class_addMethod"));
                    if (adapterClass && addMethod(adapterClass, selector("deliveryManagerForAuditToken:"),
                            reinterpret_cast<void *>(AppleHidManagerForClient), "@24@0:8@16") &&
                        addMethod(adapterClass, selector("permittedRuleChangeMaskForAuditToken:"),
                            reinterpret_cast<void *>(AppleHidPermittedRules), "Q24@0:8@16")) {
                        reinterpret_cast<RegisterClass>(GuestObjcRuntimeSymbol("_objc_registerClassPair"))(adapterClass);
                    } else { adapterClass = nullptr; }
                }
                void *serverClass = getClass("BKHIDEventDeliveryManagerServer");
                if (serverClass && manager && adapterClass) {
                    appleHidDeliveryManager.store(reinterpret_cast<uint64_t>(manager), std::memory_order_release);
                    void *adapter = callObject(callObject(adapterClass, "alloc"), "init");
                    void *server = callObjects(callObject(serverClass, "alloc"),
                        "initWithDeliveryManagerProvider:ruleChangeAuthority:", adapter, adapter);
                    uiSnapshot.appleHidServer = reinterpret_cast<uint64_t>(server);
                    if (server && lookup(server, "activate")) {
                        callObject(server, "activate");
                        uiSnapshot.appleHidServerActivated = true;
                    }
                }
                activeProbe = prevHidProbe;
            } else {
                activeProbe = prevHidProbe;
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                    "Early Apple HID setup trap tolerated; scene configuration continues");
            }
        }
        uiSnapshot.stage = 10;
        uiSnapshot.sceneRequested = true;
        void *session = nullptr;
        void *configuration = nullptr;
        if (openSessions && sessionCount > 0) {
            session = callObject(openSessions, "anyObject");
            if (session) {
                configuration = callObject(session, "configuration");
                void *existingScene = callObject(session, "scene");
                if (existingScene) uiSnapshot.uiScene = reinterpret_cast<uint64_t>(existingScene);
            }
        }
        void *sessionClass = getClass("UISceneSession");
        void *uuidClass = getClass("NSUUID");
        void *stringClass = getClass("NSString");
        void *uuidObject = uuidClass ? callObject(uuidClass, "UUID") : nullptr;
        void *uuid = uuidObject ? callObject(uuidObject, "UUIDString") : nullptr;
        const auto stringWithUTF8 = selector("stringWithUTF8String:");
        const auto stringImplementation = stringClass ? lookup(stringClass, "stringWithUTF8String:") : nullptr;
        using StringWithUTF8 = void *(*)(void *, void *, const char *);
        void *configurationName = stringImplementation ?
            reinterpret_cast<StringWithUTF8>(stringImplementation)(
                stringClass, stringWithUTF8, "Default Configuration") : nullptr;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "SceneSession prerequisites: sessionClass=%{public}p uuid=%{public}p configurationName=%{public}p",
            sessionClass, uuid, configurationName);

        if (!session && sessionClass && uuid && configurationName) {
            void *role = callObjects(stringClass, "stringWithUTF8String:",
                const_cast<char *>("UIWindowSceneSessionRoleApplication"));
            void *sessionAllocation = callObject(sessionClass, "alloc");
            const char *initSessionName = "_initWithPersistentIdentifier:sessionRole:configurationName:";
            const auto initSessionSelector = selector(initSessionName);
            const auto initSessionImplementation = sessionAllocation ?
                lookup(sessionAllocation, initSessionName) : nullptr;
            using InitSession = void *(*)(void *, void *, void *, void *, void *);
            session = (initSessionImplementation && uuid && role && configurationName) ?
                reinterpret_cast<InitSession>(initSessionImplementation)(
                    sessionAllocation, initSessionSelector, uuid,
                    role, configurationName) : nullptr;
            uiSnapshot.sceneSession = reinterpret_cast<uint64_t>(session);
            uiSnapshot.stage = 11;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "SceneSession: role=%{public}p session=%{public}p", role, session);
            if (session) {
                void *configurationClass = getClass("UISceneConfiguration");
                configuration = configurationClass ? callObjects(configurationClass,
                    "configurationWithName:sessionRole:", configurationName, role) : nullptr;
                uiSnapshot.sceneConfiguration = reinterpret_cast<uint64_t>(configuration);
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "SceneConfiguration: session=%{public}p configuration=%{public}p", session, configuration);
                if (configuration) {
                    const char *updateName = "_updateConfiguration:";
                    const auto updateSelector = selector(updateName);
                    const auto updateImplementation = lookup(session, updateName);
                    using UpdateConfiguration = void (*)(void *, void *, void *);
                    if (updateImplementation) {
                        reinterpret_cast<UpdateConfiguration>(updateImplementation)(
                            session, updateSelector, configuration);
                    }
                }
            }
        } else if (session) {
            uiSnapshot.sceneSession = reinterpret_cast<uint64_t>(session);
            uiSnapshot.sceneConfiguration = reinterpret_cast<uint64_t>(configuration);
        }

        delegate = callObject(application, "delegate");
        if (delegate && session && uiSnapshot.sceneConfiguration) {
            if (respondsToSelector(getObjectClass(delegate), selector("application:configurationForConnectingSceneSession:options:"))) {
                void *delegateConfig = callObjects(delegate,
                    "application:configurationForConnectingSceneSession:options:",
                    application, session, reinterpret_cast<void *>(uiSnapshot.connectionOptions));
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "AppDelegate configurationForConnecting returned: %{public}p", delegateConfig);
                if (delegateConfig) {
                    // UIKit's factory reads session.configuration. Keep the
                    // session in sync with the App delegate's chosen SwiftUI
                    // configuration before creating or connecting its scene.
                    configuration = delegateConfig;
                    uiSnapshot.sceneConfiguration = reinterpret_cast<uint64_t>(delegateConfig);
                    const auto updateSelector = selector("_updateConfiguration:");
                    const auto updateImplementation = lookup(session, "_updateConfiguration:");
                    if (updateImplementation) {
                        using UpdateConfiguration = void (*)(void *, void *, void *);
                        reinterpret_cast<UpdateConfiguration>(updateImplementation)(session, updateSelector, delegateConfig);
                    }
                    void *delClass = callObject(delegateConfig, "delegateClass");
                    void *scClass = callObject(delegateConfig, "sceneClass");
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "  delegateConfig sceneClass=%{public}p delegateClass=%{public}p", scClass, delClass);
                }
            }
        }
        uiSnapshot.stage = 12;
        uiSnapshot.sceneContextRequired = true;
        if (session && uiSnapshot.sceneConfiguration) {
            uiSnapshot.stage = 20;
            sigjmp_buf fbsJump;
            auto *prevProbe = activeProbe;
            if (sigsetjmp(fbsJump, 1) == 0) {
                activeProbe = &fbsJump;
                if (hm_guest_pac_is_stripped()) {
                    uiSnapshot.stage = 25;
                    uiSnapshot.appleHidServerAttempted = true;
                    // BackBoard HID bootstrap can assert off the main queue
                    // (BRK #0). Guard it independently of scene creation and
                    // stop retrying once an attempt has faulted.
                    static bool appleHidSetupFaulted = false;
                    if (!appleHidSetupFaulted && !uiSnapshot.appleHidServerActivated) {
                        sigjmp_buf hidSetupJump;
                        auto *prevHidProbe = activeProbe;
                        if (sigsetjmp(hidSetupJump, 1) == 0) {
                            activeProbe = &hidSetupJump;
                            using Dlopen = void *(*)(const char *, int);
                            auto guestDlopen = reinterpret_cast<Dlopen>(GuestObjcRuntimeSymbol("_dlopen"));
                            const auto framework = "/System/Library/PrivateFrameworks/BackBoardHIDEventFoundation.framework/BackBoardHIDEventFoundation";
                            void *path = callObjects(getClass("NSString"), "stringWithUTF8String:",
                                const_cast<char *>(framework));
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Apple HID: dlopen framework");
                            if (guestDlopen && path) guestDlopen(reinterpret_cast<const char *>(callObject(path, "UTF8String")), 2);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Apple HID: framework dlopen returned");
                            void *serverClass = getClass("BKHIDEventDeliveryManagerServer");
                            void *manager = callObject(callObject(getClass("BKHIDEventDeliveryManager"), "alloc"), "init");
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Apple HID: manager=%{public}p serverClass=%{public}p", manager, serverClass);
                            using AllocateClass = void *(*)(void *, const char *, size_t);
                            using RegisterClass = void (*)(void *);
                            using AddMethod = bool (*)(void *, void *, void *, const char *);
                            void *adapterClass = getClass("HarmoniosHIDLocalClientProvider");
                            if (!adapterClass) {
                                adapterClass = reinterpret_cast<AllocateClass>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"))(
                                    getClass("NSObject"), "HarmoniosHIDLocalClientProvider", 0);
                                const auto addMethod = reinterpret_cast<AddMethod>(GuestObjcRuntimeSymbol("_class_addMethod"));
                                if (adapterClass && addMethod(adapterClass, selector("deliveryManagerForAuditToken:"),
                                        reinterpret_cast<void *>(AppleHidManagerForClient), "@24@0:8@16") &&
                                    addMethod(adapterClass, selector("permittedRuleChangeMaskForAuditToken:"),
                                        reinterpret_cast<void *>(AppleHidPermittedRules), "Q24@0:8@16")) {
                                    reinterpret_cast<RegisterClass>(GuestObjcRuntimeSymbol("_objc_registerClassPair"))(adapterClass);
                                } else { adapterClass = nullptr; }
                            }
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Apple HID: adapter class=%{public}p", adapterClass);
                            if (serverClass && manager && adapterClass) {
                                appleHidDeliveryManager.store(reinterpret_cast<uint64_t>(manager), std::memory_order_release);
                                void *adapter = callObject(callObject(adapterClass, "alloc"), "init");
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Apple HID: server init");
                                void *server = callObjects(callObject(serverClass, "alloc"),
                                    "initWithDeliveryManagerProvider:ruleChangeAuthority:", adapter, adapter);
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "Apple HID: server=%{public}p, activating", server);
                                uiSnapshot.appleHidServer = reinterpret_cast<uint64_t>(server);
                                if (server && lookup(server, "activate")) {
                                    callObject(server, "activate");
                                    uiSnapshot.appleHidServerActivated = true;
                                }
                            }
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Apple HID server=%{public}p activateReturned=%{public}d", reinterpret_cast<void *>(uiSnapshot.appleHidServer), uiSnapshot.appleHidServerActivated);
                            activeProbe = prevHidProbe;
                        } else {
                            activeProbe = prevHidProbe;
                            appleHidSetupFaulted = true;
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                "Apple HID setup trap tolerated; scene creation continues (server=%{public}p)",
                                reinterpret_cast<void *>(uiSnapshot.appleHidServer));
                        }
                    }
                }
                uiSnapshot.stage = 20;
                void *specification = callObject(getClass("UIApplicationSceneSpecification"), "specification");
                uiSnapshot.sceneSpecification = reinterpret_cast<uint64_t>(specification);
                uiSnapshot.stage = 21;
                void *fbsClass = getClass("FBSScene");
                void *fbsScene = nullptr;
                auto isWorkspaceScene = [&](void *object) {
                    return fbsClass && object && callObjects(object, "isKindOfClass:", fbsClass) != nullptr;
                };
                auto logWorkspaceType = [&](const char *name, void *object) {
                    const char *type = object ? getClassName(getObjectClass(object)) : nullptr;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "Workspace %{public}s=%{public}p type=%{public}s", name, object, type ? type : "null");
                };
                const bool previousFaulted = uiSnapshot.faulted;
                const int previousSignal = uiSnapshot.signal;
                const auto previousFaultPc = uiSnapshot.faultPc;
                const auto previousFaultAddress = uiSnapshot.faultAddress;
                const auto previousFaultLr = uiSnapshot.faultLr;
                sigjmp_buf workspaceJump;
                auto *previousWorkspaceProbe = activeProbe;
                if (sigsetjmp(workspaceJump, 1) == 0) {
                    activeProbe = &workspaceJump;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Workspace createScene begin");
                    using Dlsym = void *(*)(void *, const char *);
                    const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
                    void *service = callObject(getClass("FBSWorkspaceService"), "localService");
                    void *identityClass = getClass("FBSSceneIdentity");
                    void *stackBlockIsa = dlsym ? dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)),
                        "_NSConcreteStackBlock") : nullptr;
                    logWorkspaceType("service", service);
                    if (service && identityClass && stackBlockIsa && specification && uuid) {
                        WorkspaceBlockDescriptor descriptor {0, sizeof(WorkspaceDefinitionBlock)};
                        WorkspaceDefinitionBlock block {};
                        block.isa = stackBlockIsa;
                        block.flags = 0;
                        block.reserved = 0;
                        block.invoke = WorkspaceDefinitionInvoke;
                        block.descriptor = &descriptor;
                        block.identityClass = identityClass;
                        block.uuid = uuid;
                        block.specification = specification;
                        void *future = callObjects(service, "createScene:", &block);
                        uiSnapshot.workspaceFuture = reinterpret_cast<uint64_t>(future);
                        logWorkspaceType("future", future);
                        void *candidate = future;
                        const char *const resultSelectors[] = {"result", "value", "object", "scene"};
                        for (size_t depth = 0; candidate && depth < 3 && !fbsScene; ++depth) {
                            if (isWorkspaceScene(candidate)) {
                                fbsScene = candidate;
                                break;
                            }
                            const char *selected = nullptr;
                            for (const char *name : resultSelectors) {
                                if (lookup(candidate, name)) { selected = name; break; }
                            }
                            if (!selected) {
                                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                    "Workspace result has no supported result/value/object/scene path");
                                break;
                            }
                            candidate = callObject(candidate, selected);
                            uiSnapshot.workspaceResult = reinterpret_cast<uint64_t>(candidate);
                            logWorkspaceType(selected, candidate);
                        }
                        if (!fbsScene && isWorkspaceScene(candidate)) fbsScene = candidate;
                        uiSnapshot.sceneFromWorkspace = fbsScene != nullptr;
                    } else {
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "Workspace prerequisites unavailable: service=%{public}p identityClass=%{public}p stackBlock=%{public}p spec=%{public}p uuid=%{public}p",
                            service, identityClass, stackBlockIsa, specification, uuid);
                    }
                    activeProbe = previousWorkspaceProbe;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "Workspace createScene after: future=0x%{public}llx result=0x%{public}llx scene=%{public}p",
                        (unsigned long long)uiSnapshot.workspaceFuture,
                        (unsigned long long)uiSnapshot.workspaceResult, fbsScene);
                } else {
                    activeProbe = previousWorkspaceProbe;
                    if (!uiSnapshot.workspaceFaultPc) uiSnapshot.workspaceFaultPc = uiSnapshot.faultPc;
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                        "Workspace createScene fault pc=0x%{public}llx; entering pseudo fallback",
                        (unsigned long long)uiSnapshot.workspaceFaultPc);
                    fbsScene = nullptr;
                    uiSnapshot.sceneFromWorkspace = false;
                    uiSnapshot.faulted = previousFaulted;
                    uiSnapshot.signal = previousSignal;
                    uiSnapshot.faultPc = previousFaultPc;
                    uiSnapshot.faultAddress = previousFaultAddress;
                    uiSnapshot.faultLr = previousFaultLr;
                    if (cancelledByScheduler) siglongjmp(*previousWorkspaceProbe, 1);
                }
                if (!fbsScene) {
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Workspace falling back to pseudoScene");
                    // One-shot: dump the class-side method surface so a missing or
                    // renamed pseudoScene factory shows up in the device log.
                    static bool fbsMethodsDumped = false;
                    if (fbsClass && !fbsMethodsDumped) {
                        fbsMethodsDumped = true;
                        using CopyMethods = void **(*)(void *, uint32_t *);
                        using MethodSel = void *(*)(void *);
                        using SelName = const char *(*)(void *);
                        auto copyMethods = reinterpret_cast<CopyMethods>(GuestObjcRuntimeSymbol("_class_copyMethodList"));
                        auto methodSel = reinterpret_cast<MethodSel>(GuestObjcRuntimeSymbol("_method_getName"));
                        auto selName = reinterpret_cast<SelName>(GuestObjcRuntimeSymbol("_sel_getName"));
                        void *metaClass = getObjectClass(fbsClass);
                        if (copyMethods && methodSel && selName && metaClass) {
                            uint32_t count = 0;
                            void **methods = copyMethods(metaClass, &count);
                            std::string list;
                            for (uint32_t i = 0; i < count && i < 640 && list.size() < 3000; ++i) {
                                const char *name = selName(methodSel(methods[i]));
                                if (!name) continue;
                                if (std::strstr(name, "cene") || std::strstr(name, "seudo") || std::strstr(name, "eudo")) {
                                    list += name; list += ',';
                                }
                            }
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "FBSScene metaclass=%{public}p methods=%{public}u sceneSelectors: %{public}s",
                                metaClass, count, list.c_str());
                        }
                    }
                    const bool respondsPseudo = fbsClass && lookup(fbsClass, "pseudoSceneWithIdentifier:specification:") != nullptr;
                    fbsScene = (specification && uuid) ? callObjects(fbsClass,
                        "pseudoSceneWithIdentifier:specification:", uuid, specification) : nullptr;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "FBSScene class=%{public}p respondsPseudo=%{public}d pseudoResult=%{public}p spec=%{public}p uuid=%{public}p",
                        fbsClass, respondsPseudo ? 1 : 0, fbsScene, specification, uuid);
                }
                static bool sceneConnectionMethodsDumped = false;
                if (!sceneConnectionMethodsDumped) {
                    sceneConnectionMethodsDumped = true;
                    DumpGuestConnectionClass("FBSScene");
                    DumpGuestConnectionClass("UIWindowScene");
                }
                // Record the scene before any diagnostic-only probing below: a
                // fault in the BackBoard introspection must not mask an FBSScene
                // that was created successfully.
                uiSnapshot.fbsScene = reinterpret_cast<uint64_t>(fbsScene);
                void *bksDeliveryClass = getClass("BKSHIDEventDeliveryManager");
                void *bkhServerClass = getClass("BKHIDEventDeliveryManagerServer");
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "Classes: BKSHIDEventDeliveryManager=%{public}p BKHIDEventDeliveryManagerServer=%{public}p",
                    bksDeliveryClass, bkhServerClass);
                // +[BKSHIDEventDeliveryManager sharedInstance] asserts (BRK #0)
                // off the main queue on iOS 27. Probe it exactly once under its
                // own signal guard, then leave scene creation undisturbed.
                static bool bksDeliveryProbeFaulted = false;
                void *bksDelivery = nullptr;
                if (bksDeliveryClass && !bksDeliveryProbeFaulted) {
                    sigjmp_buf hidJump;
                    auto *prevHidProbe = activeProbe;
                    if (sigsetjmp(hidJump, 1) == 0) {
                        activeProbe = &hidJump;
                        bksDelivery = callObject(bksDeliveryClass, "sharedInstance");
                        activeProbe = prevHidProbe;
                    } else {
                        activeProbe = prevHidProbe;
                        bksDeliveryProbeFaulted = true;
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "BKSHIDEventDeliveryManager sharedInstance trap tolerated; scene creation continues");
                    }
                }
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "BKSHIDEventDeliveryManager sharedInstance=%{public}p", bksDelivery);
                if (fbsScene) {
                    uint32_t surfW = 390, surfH = 844;
                    hm_harmony_surface_get_geometry(&surfW, &surfH);
                    void *settingsClass = getClass("FBSMutableSceneSettings");
                    void *settings = settingsClass ? callObject(settingsClass, "settings") : nullptr;
                    if (!settings && settingsClass) settings = callObject(callObject(settingsClass, "alloc"), "init");
                    if (settings) {
                        const char *setFrameName = "setFrame:";
                        const auto setFrameSelector = selector(setFrameName);
                        const auto setFrameImpl = lookup(settings, setFrameName);
                        using SetFrame = void (*)(void *, void *, double, double, double, double);
                        if (setFrameImpl) {
                            reinterpret_cast<SetFrame>(setFrameImpl)(settings, setFrameSelector, 0.0, 0.0, static_cast<double>(surfW), static_cast<double>(surfH));
                        }
                        callObjects(settings, "setInterfaceOrientation:", reinterpret_cast<void *>(1));
                        if (respondsToSelector(getObjectClass(fbsScene), selector("_applySettings:"))) {
                            callObjects(fbsScene, "_applySettings:", settings);
                        } else if (respondsToSelector(getObjectClass(fbsScene), selector("applySettings:"))) {
                            callObjects(fbsScene, "applySettings:", settings);
                        } else if (respondsToSelector(getObjectClass(fbsScene), selector("setSettings:"))) {
                            callObjects(fbsScene, "setSettings:", settings);
                        }
                    }
                    void *checkSettings = callObject(fbsScene, "settings");
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "fbsScene settings check: %{public}p", checkSettings);
                    void *transitionClass = callObject(specification, "transitionContextClass");
                    void *transition = transitionClass ? callObject(transitionClass, "new") : nullptr;
                    void *actions = callObject(getClass("NSSet"), "set");
                    void *uiSceneClass = getClass("UIScene");
                    uiSnapshot.stage = 23;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "ConnectionContext begin: specification=%{public}p transition=%{public}p actions=%{public}p session=%{public}p",
                        specification, transition, actions, session);
                    void *context = callObjects(uiSceneClass,
                        "_connectionOptionsForScene:withSpecification:transitionContext:actions:sceneSession:",
                        fbsScene, specification, transition, actions, session);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "ConnectionContext returned: %{public}p", context);
                    uiSnapshot.connectionContext = reinterpret_cast<uint64_t>(context);
                    void *optionsAllocation = context ? callObject(getClass("UISceneConnectionOptions"), "alloc") : nullptr;
                    const char *initName = nullptr;
                    void *initImplementation = nullptr;
                    if (optionsAllocation) {
                        const char *candidates[] = {
                            "initWithContext:scene:specification:",
                            "_initWithContext:scene:specification:",
                            "initWithContext:fbsScene:specification:",
                            "_initWithContext:fbsScene:specification:",
                        };
                        for (const char *candidate : candidates) {
                            if ((initImplementation = lookup(optionsAllocation, candidate))) {
                                initName = candidate;
                                break;
                            }
                        }
                    }
                    void *options = (optionsAllocation && initName) ? callObjects(optionsAllocation,
                        initName, context, fbsScene, specification) : nullptr;
                    if (!options && optionsAllocation) {
                        options = callObject(optionsAllocation, "init");
                        if (options) {
                            void *sceneKey = callObjects(getClass("NSString"), "stringWithUTF8String:",
                                const_cast<char *>("fbsScene"));
                            void *specificationKey = callObjects(getClass("NSString"), "stringWithUTF8String:",
                                const_cast<char *>("specification"));
                            callObjects(options, "setValue:forKey:", fbsScene, sceneKey);
                            callObjects(options, "setValue:forKey:", specification, specificationKey);
                            const char *optionKeys[] = {"definitionPayloadStorage", "connectionValues", "launchOptionsDictionary"};
                            for (const char *key : optionKeys) {
                                void *keyString = callObjects(getClass("NSString"), "stringWithUTF8String:", const_cast<char *>(key));
                                void *value = callObjects(context, "valueForKey:", keyString);
                                if (value) callObjects(options, "setValue:forKey:", value, keyString);
                            }
                        }
                    }
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "ConnectionOptions: context=%{public}p init=%{public}s options=%{public}p",
                        context, initName ? initName : "unresolved", options);
                    uiSnapshot.connectionOptions = reinterpret_cast<uint64_t>(options);
                    uiSnapshot.stage = 24;
                    InstallExceptionObserver();
                    void *scene = nullptr;
                    if (uiSnapshot.sceneConfiguration) {
                        void *targetSceneClass = callObject(reinterpret_cast<void *>(uiSnapshot.sceneConfiguration), "sceneClass");
                        if (!targetSceneClass) targetSceneClass = getClass("UIWindowScene");
                        if (targetSceneClass) {
                            void *sceneAlloc = callObject(targetSceneClass, "alloc");
                            const char *initSessionName = "initWithSession:connectionOptions:";
                            const auto initSessionSelector = selector(initSessionName);
                            const auto initSessionImpl = lookup(sceneAlloc, initSessionName);
                            using InitSessionOptions = void *(*)(void *, void *, void *, void *);
                            if (initSessionImpl) {
                                scene = reinterpret_cast<InitSessionOptions>(initSessionImpl)(
                                    sceneAlloc, initSessionSelector, session, options);
                            }
                        }
                    }
                    if (!scene) {
                        using CreateScene = void *(*)(void *, void *, void *, bool, void *, void *);
                        const char *createName = "_sceneForFBSScene:create:withSession:connectionOptions:";
                        const auto createSelector = selector(createName);
                        const auto createImplementation = lookup(uiSceneClass, createName);
                        scene = createImplementation ? reinterpret_cast<CreateScene>(createImplementation)(
                            uiSceneClass, createSelector, fbsScene, true, session, options) : nullptr;
                    }
                    if (scene && fbsScene) {
                        callObjects(scene, "_setFBSScene:", fbsScene);
                    }
                    uiSnapshot.uiScene = reinterpret_cast<uint64_t>(scene);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "SceneProbe: session=%{public}p config=%{public}p scene=%{public}p",
                        session, reinterpret_cast<void *>(uiSnapshot.sceneConfiguration), scene);
                    uiSnapshot.stage = 25;
                    if (scene) {
                        uiSnapshot.sceneContextRequired = false;
                        void *sceneDelegate = callObject(scene, "delegate");
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Initial sceneDelegate: %{public}p", sceneDelegate);
                        if (!sceneDelegate && uiSnapshot.sceneConfiguration) {
                            void *delegateClass = callObject(reinterpret_cast<void *>(uiSnapshot.sceneConfiguration), "delegateClass");
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "delegateClass: %{public}p (%{public}s)", delegateClass,
                                (delegateClass && getClassName) ? getClassName(delegateClass) : "null");
                            if (delegateClass) {
                                void *delegateAlloc = callObject(delegateClass, "alloc");
                                sceneDelegate = delegateAlloc ? callObject(delegateAlloc, "init") : nullptr;
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "Created sceneDelegate: %{public}p", sceneDelegate);
                                if (sceneDelegate) {
                                    callObjects(scene, "setDelegate:", sceneDelegate);
                                }
                            }
                        }
                        uiSnapshot.sceneDelegate = reinterpret_cast<uint64_t>(callObject(scene, "delegate"));
                        void *curDelegate = reinterpret_cast<void *>(uiSnapshot.sceneDelegate);
                        void *existingWindows = callObject(scene, "windows");
                        bool hasExistingWindow = existingWindows && callCount(existingWindows, "count") > 0;
                        if (!hasExistingWindow) {
                            existingWindows = callObject(application, "windows");
                            hasExistingWindow = existingWindows && callCount(existingWindows, "count") > 0;
                        }
                        if (hasExistingWindow) {
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Existing SwiftUI window detected; skipping duplicate willConnect");
                        }
                        if (!hasExistingWindow && curDelegate && respondsToSelector(getObjectClass(curDelegate), selector("scene:willConnectToSession:options:"))) {
                            void *earlyContext = callObject(getClass("CAContext"), "localContext");
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Early local CAContext before willConnect: %{public}p", earlyContext);
                            uiSnapshot.stage = 28;
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Calling scene:willConnectToSession:options: on %{public}p", curDelegate);
                            // HmProbeUiScene already runs on the main guest thread.
                            // Do not nest dispatch_main/CFRunLoop or invoke the
                            // same lifecycle callback a second time through a
                            // fallback. A single direct callback is sufficient.
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Invoking scene delegate directly on the main guest thread");
                            callObjects(curDelegate, "scene:willConnectToSession:options:", scene, session, options);
                        }
                        if (lookup(curDelegate, "sceneWillEnterForeground:")) {
                            callObjects(curDelegate, "sceneWillEnterForeground:", scene);
                        }
                        if (lookup(curDelegate, "sceneDidBecomeActive:")) {
                            callObjects(curDelegate, "sceneDidBecomeActive:", scene);
                        }
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Calling _finishSceneConnection");
                        uiSnapshot.stage = 29;
                        callObject(scene, "_finishSceneConnection");
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "_finishSceneConnection done");
                        // iOS 27's pseudo-scene activateWithCompletion path traps
                        // before component initialization (failureStage 2901).
                        // Keep normal scene/session activation instead of aborting
                        // the remaining content setup at this optional call.
                        uiSnapshot.failureStage = 0;
                        uiSnapshot.failureStage = 2902;
                        if (lookup(scene, "_initializeSceneComponents")) callObject(scene, "_initializeSceneComponents");
                        uiSnapshot.failureStage = 0;
                        uiSnapshot.failureStage = 2903;
                        void *displayClient = callObject(scene, "_displayClientComponent");
                        uiSnapshot.failureStage = 0;
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Scene display client component: %{public}p", displayClient);
                        uiSnapshot.failureStage = 2904;
                        if (session && lookup(application, "requestSceneSessionActivation:userActivity:options:errorHandler:")) {
                            callObjects(application, "requestSceneSessionActivation:userActivity:options:errorHandler:",
                                session, nullptr, nullptr, nullptr);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Requested UIKit session activation");
                        } else if (session && lookup(application, "_requestSceneSessionActivation:userActivity:options:errorHandler:")) {
                            callObjects(application, "_requestSceneSessionActivation:userActivity:options:errorHandler:",
                                session, nullptr, nullptr, nullptr);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Requested UIKit session activation (private)");
                        }
                        uiSnapshot.failureStage = 0;
                        uiSnapshot.stage = 27;
                    }
                }
                RestoreExceptionObserver();
                activeProbe = prevProbe;
            } else {
                activeProbe = prevProbe;
                RestoreExceptionObserver();
                if (cancelledByScheduler) siglongjmp(*prevProbe, 1);
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                    "FBSScene creation faulted at stage %{public}u failureStage=%{public}u pc=0x%{public}llx, continuing without bailing out!",
                    uiSnapshot.stage, uiSnapshot.failureStage, (unsigned long long)uiSnapshot.faultPc);
                if (uiSnapshot.uiScene && uiSnapshot.stage == 28) {
                    void *scene = reinterpret_cast<void *>(uiSnapshot.uiScene);
                    sigjmp_buf finishJump;
                    auto *prevFinishProbe = activeProbe;
                    if (sigsetjmp(finishJump, 1) == 0) {
                        activeProbe = &finishJump;
                        if (lookup(scene, "_finishSceneConnection")) callObject(scene, "_finishSceneConnection");
                        if (lookup(scene, "_initializeSceneComponents")) callObject(scene, "_initializeSceneComponents");
                        void *displayClient = callObject(scene, "_displayClientComponent");
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Scene display client component: %{public}p", displayClient);
                        activeProbe = prevFinishProbe;
                    } else {
                        activeProbe = prevFinishProbe;
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "_finishSceneConnection also faulted; keeping the partial scene evidence");
                    }
                }
            }
        }
    }
    windows = callObject(application, "windows");
    if ((!windows || callCount(windows, "count") == 0) && uiSnapshot.uiScene) {
        windows = callObject(reinterpret_cast<void *>(uiSnapshot.uiScene), "windows");
    }
    uiSnapshot.windows = reinterpret_cast<uint64_t>(windows);
    uiSnapshot.windowCount = windows ? callCount(windows, "count") : 0;
    uiSnapshot.stage = 7;
    void *window = windows ? callObject(windows, "firstObject") : nullptr;
    if (!window && uiSnapshot.uiScene) {
        void *sceneWindows = callObject(reinterpret_cast<void *>(uiSnapshot.uiScene), "windows");
        window = sceneWindows ? callObject(sceneWindows, "firstObject") : nullptr;
    }
    delegate = callObject(application, "delegate");
    void *delegateWindow = delegate ? callObject(delegate, "window") : nullptr;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Delegate check: class=%{public}s window=%{public}p",
        (delegate && getClassName) ? getClassName(getObjectClass(delegate)) : "null",
        delegateWindow);
    if (delegate && copyIvarList && ivarGetName && ivarGetOffset) {
        unsigned int ivarCount = 0;
        void **ivars = copyIvarList(getObjectClass(delegate), &ivarCount);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Delegate ivars count: %{public}u", ivarCount);
        if (ivars) {
            for (unsigned int i = 0; i < ivarCount; ++i) {
                const char *name = ivarGetName(ivars[i]);
                ptrdiff_t offset = ivarGetOffset(ivars[i]);
                void *val = nullptr;
                std::memcpy(&val, reinterpret_cast<const char *>(delegate) + offset, sizeof(val));
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "  ivar[%{public}u]: %{public}s off=%{public}td val=%{public}p",
                    i, name ? name : "null", offset, val);
            }
        }
    }
    if (!window && delegateWindow) window = delegateWindow;

    if (uiSnapshot.uiScene) {
        void *sceneObj = reinterpret_cast<void *>(uiSnapshot.uiScene);
        void *sceneDel = callObject(sceneObj, "delegate");
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "uiScene %{public}p delegate=%{public}p (class=%{public}s)",
            sceneObj, sceneDel, (sceneDel && getClassName) ? getClassName(getObjectClass(sceneDel)) : "null");
        if (sceneDel && copyIvarList && ivarGetName && ivarGetOffset) {
            unsigned int delIvarCount = 0;
            void **delIvars = copyIvarList(getObjectClass(sceneDel), &delIvarCount);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "AppSceneDelegate ivars count: %{public}u", delIvarCount);
            if (delIvars) {
                for (unsigned int i = 0; i < delIvarCount; ++i) {
                    const char *name = ivarGetName(delIvars[i]);
                    ptrdiff_t offset = ivarGetOffset(delIvars[i]);
                    void *val = nullptr;
                    std::memcpy(&val, reinterpret_cast<const char *>(sceneDel) + offset, sizeof(val));
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "  sceneDel ivar[%{public}u]: %{public}s off=%{public}td val=%{public}p",
                        i, name ? name : "null", offset, val);
                }
            }
        }
    }
    uiSnapshot.window = reinterpret_cast<uint64_t>(window);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Final window: %{public}p", window);
    if (window) {
        uiSnapshot.stage = 8;
        void *windowContext = callObject(window, "_context");
        if (!windowContext) windowContext = callObject(window, "context");
        if (!windowContext) {
            void *localContext = callObject(getClass("CAContext"), "localContext");
            if (localContext && lookup(window, "_setContext:")) {
                callObjects(window, "_setContext:", localContext);
            } else if (localContext && lookup(window, "setContext:")) {
                callObjects(window, "setContext:", localContext);
            }
        }
        void *rootViewController = callObject(window, "rootViewController");
        if (uiSnapshot.uiScene) callObjects(window, "setWindowScene:", reinterpret_cast<void *>(uiSnapshot.uiScene));
        void *windowScene = callObject(window, "windowScene");
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "UIScene activationState=%{public}lu", windowScene ? callCount(windowScene, "activationState") : 0);
        if (windowScene) {
            void *sceneContext = callObject(windowScene, "_context");
            if (!sceneContext) sceneContext = callObject(windowScene, "context");
            if (!sceneContext) {
                void *localContext = callObject(getClass("CAContext"), "localContext");
                if (localContext && lookup(windowScene, "_setContext:")) {
                    callObjects(windowScene, "_setContext:", localContext);
                } else if (localContext && lookup(windowScene, "setContext:")) {
                    callObjects(windowScene, "setContext:", localContext);
                }
                sceneContext = callObject(windowScene, "_context");
                if (!sceneContext) sceneContext = callObject(windowScene, "context");
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Window scene context after local attachment: %{public}p", sceneContext);
        }
        rootViewController = callObject(window, "rootViewController");
        // Apply the host safe-area insets (bridged via setGuestSafeArea) so the
        // guest lays out within the HarmonyOS notch / navigation area. The guest
        // screen has no native notion of the host cutout, so add it here.
        if (rootViewController) {
            const double safeTop = g_safeTop.load(std::memory_order_acquire);
            const double safeLeft = g_safeLeft.load(std::memory_order_acquire);
            const double safeBottom = g_safeBottom.load(std::memory_order_acquire);
            const double safeRight = g_safeRight.load(std::memory_order_acquire);
            if (safeTop > 0 || safeBottom > 0 || safeLeft > 0 || safeRight > 0) {
                const auto setInsetsImp = lookup(rootViewController, "setAdditionalSafeAreaInsets:");
                if (setInsetsImp) {
                    using SetInsets = void (*)(void *, void *, double, double, double, double);
                    reinterpret_cast<SetInsets>(setInsetsImp)(rootViewController,
                        selector("setAdditionalSafeAreaInsets:"), safeTop, safeLeft, safeBottom, safeRight);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "Applied guest safe area: top=%{public}f bottom=%{public}f left=%{public}f right=%{public}f",
                        safeTop, safeBottom, safeLeft, safeRight);
                }
            }
        }
        void *rootView = rootViewController ? callObject(rootViewController, "view") : nullptr;
        if (rootView) {
            void *viewWindow = callObject(rootView, "window");
            void *superview = callObject(rootView, "superview");
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "HostingView attachment before add: window=%{public}p superview=%{public}p", viewWindow, superview);
            if (!viewWindow || !superview) {
                callObjects(window, "addSubview:", rootView);
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "HostingView attachment after add: window=%{public}p superview=%{public}p",
                callObject(rootView, "window"), callObject(rootView, "superview"));
        }
        void *layer = rootView ? callObject(rootView, "layer") : callObject(window, "layer");
        void *sublayers = layer ? callObject(layer, "sublayers") : nullptr;
        uiSnapshot.windowScene = reinterpret_cast<uint64_t>(windowScene);
        uiSnapshot.rootViewController = reinterpret_cast<uint64_t>(rootViewController);
        uiSnapshot.rootView = reinterpret_cast<uint64_t>(rootView);
        uiSnapshot.layer = reinterpret_cast<uint64_t>(layer);
        uiSnapshot.sublayers = reinterpret_cast<uint64_t>(sublayers);
        uiSnapshot.sublayerCount = sublayers ? callCount(sublayers, "count") : 0;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Window details: rootVC=%{public}p rootView=%{public}p layer=%{public}p sublayers=%{public}lu is_attached=%{public}d",
            rootViewController, rootView, layer, uiSnapshot.sublayerCount, hm_harmony_surface_is_attached() ? 1 : 0);
        struct SceneRect { double x, y, w, h; };
        auto readRect = [&](void *object, const char *name) {
            SceneRect result {};
            if (object) {
                void *implementation = lookup(object, name);
                if (implementation) {
                    using Method = SceneRect (*)(void *, void *);
                    result = reinterpret_cast<Method>(implementation)(object, selector(name));
                }
            }
            return result;
        };
        auto writeRect = [&](void *object, const char *name, SceneRect rect) {
            void *implementation = object ? lookup(object, name) : nullptr;
            if (implementation) {
                using Method = void (*)(void *, void *, double, double, double, double);
                reinterpret_cast<Method>(implementation)(object, selector(name), rect.x, rect.y, rect.w, rect.h);
            }
        };
        void *screen = windowScene ? callObject(windowScene, "screen") : nullptr;
        if (!screen) screen = callObject(getClass("UIScreen"), "mainScreen");
        auto assigned = readRect(screen, "bounds");
        if (assigned.w <= 0 || assigned.h <= 0) {
            uint32_t pixelWidth = 0, pixelHeight = 0;
            if (hm_harmony_surface_get_geometry(&pixelWidth, &pixelHeight) && pixelWidth && pixelHeight) {
                const float scale = hm_process_display_scale(activeProcess ? activeProcess : g_activeProcess);
                assigned = {0, 0, pixelWidth / scale, pixelHeight / scale};
            }
        }
        if (assigned.w > 0 && assigned.h > 0) {
            writeRect(window, "setFrame:", assigned);
            writeRect(window, "setBounds:", assigned);
            writeRect(rootView, "setFrame:", assigned);
            writeRect(rootView, "setBounds:", assigned);
            writeRect(layer, "setFrame:", assigned);
            writeRect(layer, "setBounds:", assigned);
        }
        const auto windowBounds = readRect(window, "bounds");
        const auto viewBounds = readRect(rootView, "bounds");
        const auto viewFrame = readRect(rootView, "frame");
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Assigned window geometry: %{public}f,%{public}f %{public}fx%{public}f",
            assigned.x, assigned.y, assigned.w, assigned.h);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Window/view geometry: window=%{public}f,%{public}f %{public}fx%{public}f viewBounds=%{public}f,%{public}f %{public}fx%{public}f viewFrame=%{public}f,%{public}f %{public}fx%{public}f",
            windowBounds.x, windowBounds.y, windowBounds.w, windowBounds.h,
            viewBounds.x, viewBounds.y, viewBounds.w, viewBounds.h,
            viewFrame.x, viewFrame.y, viewFrame.w, viewFrame.h);
        const char *rootVCName = rootViewController ? getClassName(getObjectClass(rootViewController)) : nullptr;
        const char *rootViewName = rootView ? getClassName(getObjectClass(rootView)) : nullptr;
        const char *windowSceneName = windowScene ? getClassName(getObjectClass(windowScene)) : nullptr;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "Window classes: rootVC=%{public}s rootView=%{public}s windowScene=%{public}s hidden=%{public}lu",
            rootVCName ? rootVCName : "null", rootViewName ? rootViewName : "null",
            windowSceneName ? windowSceneName : "null", window ? callCount(window, "isHidden") : 0);
        if (window && !callCount(window, "isKeyWindow") && lookup(window, "makeKeyWindow")) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Making visible window key (single attempt)");
            callObject(window, "makeKeyWindow");
        }
        {
            void *contents = layer ? callObject(layer, "contents") : nullptr;
            void *layerBackground = layer ? callObject(layer, "backgroundColor") : nullptr;
            void *viewBackground = rootView ? callObject(rootView, "backgroundColor") : nullptr;
            void *layerDelegate = layer ? callObject(layer, "delegate") : nullptr;
            void *subviews = rootView ? callObject(rootView, "subviews") : nullptr;
            using ColorComponents = const double *(*)(void *);
            using Dlsym = void *(*)(void *, const char *);
            const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
            const auto components = dlsym ? reinterpret_cast<ColorComponents>(
                dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGColorGetComponents")) : nullptr;
            auto logColor = [&](const char *name, void *color) {
                if (!color) {
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "%{public}s=(nil)", name);
                    return;
                }
                const double *rgba = components ? components(color) : nullptr;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "%{public}s=%{public}p rgba=%{public}f,%{public}f,%{public}f,%{public}f",
                    name, color, rgba ? rgba[0] : -1.0, rgba ? rgba[1] : -1.0,
                    rgba ? rgba[2] : -1.0, rgba ? rgba[3] : -1.0);
            };
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Root content: layerClass=%{public}s contents=%{public}p delegate=%{public}p subviews=%{public}lu hidden=%{public}lu",
                layer ? getClassName(getObjectClass(layer)) : "null", contents, layerDelegate,
                subviews ? callCount(subviews, "count") : 0, rootView ? callCount(rootView, "isHidden") : 0);
            logColor("Root layer background", layerBackground);
            logColor("Root view background", viewBackground);
            static bool hostingMethodsDumped = false;
            if (!hostingMethodsDumped) {
                hostingMethodsDumped = true;
                using CopyMethods = void **(*)(void *, unsigned *);
                using MethodName = void *(*)(void *);
                const auto copyMethods = reinterpret_cast<CopyMethods>(GuestObjcRuntimeSymbol("_class_copyMethodList"));
                const auto methodName = reinterpret_cast<MethodName>(GuestObjcRuntimeSymbol("_method_getName"));
                const auto freeMethods = reinterpret_cast<void (*)(void *)>(GuestObjcRuntimeSymbol("_free"));
                void *hostingView = nullptr;
                void *hostingVC = nullptr;
                if (rootView) {
                    void *subs = callObject(rootView, "subviews");
                    if (subs && callCount(subs, "count") > 0) {
                        hostingView = callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(0));
                    }
                }
                if (rootViewController) {
                    void *kids = callObject(rootViewController, "childViewControllers");
                    if (kids && callCount(kids, "count") > 0) {
                        hostingVC = callObjects(kids, "objectAtIndexedSubscript:", reinterpret_cast<void *>(0));
                    }
                }
                for (void *target : {rootView, rootViewController, hostingView, hostingVC}) {
                    if (!target) continue;
                    const char *targetClass = getClassName(getObjectClass(target));
                    unsigned count = 0;
                    auto **methods = copyMethods(getObjectClass(target), &count);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "Methods for %{public}s (%{public}p) total=%{public}u:", targetClass ? targetClass : "null", target, count);
                    for (unsigned index = 0; methods && index < count && index < 2048; ++index) {
                        const auto address = hm_pac_strip_data(reinterpret_cast<uint64_t>(methodName(methods[index])));
                        char name[192] {};
                        for (size_t n = 0; n + 1 < sizeof(name); ++n) {
                            if (hm_guest_copy_in(activeGuest, address + n,
                                    reinterpret_cast<uint8_t *>(name + n), 1) || !name[n]) break;
                        }
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "  [%{public}s] #%{public}u: %{public}s", targetClass ? targetClass : "", index, name);
                    }
                    if (methods) freeMethods(methods);
                }
                using CopyIvars = void **(*)(void *, unsigned *);
                using IvarName = const char *(*)(void *);
                using IvarOffset = ptrdiff_t (*)(void *);
                auto copyIvars = reinterpret_cast<CopyIvars>(GuestObjcRuntimeSymbol("_class_copyIvarList"));
                auto ivarName = reinterpret_cast<IvarName>(GuestObjcRuntimeSymbol("_ivar_getName"));
                auto ivarOffset = reinterpret_cast<IvarOffset>(GuestObjcRuntimeSymbol("_ivar_getOffset"));
                for (void *target : {hostingView, hostingVC}) {
                    if (!target || !copyIvars || !ivarName || !ivarOffset) continue;
                    const char *targetClass = getClassName(getObjectClass(target));
                    unsigned count = 0;
                    auto **ivars = copyIvars(getObjectClass(target), &count);
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "Ivars for %{public}s (%{public}p) count=%{public}u:", targetClass ? targetClass : "", target, count);
                    for (unsigned i = 0; ivars && i < count; ++i) {
                        const char *n = ivarName(ivars[i]);
                        ptrdiff_t off = ivarOffset(ivars[i]);
                        uint64_t val = 0;
                        hm_guest_copy_in(activeGuest, reinterpret_cast<uint64_t>(target) + off, reinterpret_cast<uint8_t *>(&val), 8);
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "  ivar[%{public}u]: %{public}s off=%{public}td val=0x%{public}llx", i, n ? n : "", off, (unsigned long long)val);
                    }
                    if (ivars) freeMethods(ivars);
                }
                if (hostingView) {
                    uint64_t rootVal = 0;
                    hm_guest_copy_in(activeGuest, reinterpret_cast<uint64_t>(hostingView) + 416, reinterpret_cast<uint8_t *>(&rootVal), 8);
                    void *rootObj = reinterpret_cast<void *>(rootVal);
                    if (rootObj) {
                        const char *rc = getClassName(getObjectClass(rootObj));
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "hostingView._rootView class=%{public}s (%{public}p)", rc ? rc : "", rootObj);
                    }
                    uint64_t baseVal = 0;
                    hm_guest_copy_in(activeGuest, reinterpret_cast<uint64_t>(hostingView) + 456, reinterpret_cast<uint8_t *>(&baseVal), 8);
                    void *baseObj = reinterpret_cast<void *>(baseVal);
                    if (baseObj) {
                        const char *baseClass = getClassName(getObjectClass(baseObj));
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "hostingView._base class=%{public}s (%{public}p)", baseClass ? baseClass : "", baseObj);
                        if (copyIvars && ivarName && ivarOffset) {
                            unsigned count = 0;
                            auto **baseIvars = copyIvars(getObjectClass(baseObj), &count);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Ivars for _base count=%{public}u:", count);
                            for (unsigned i = 0; baseIvars && i < count; ++i) {
                                const char *n = ivarName(baseIvars[i]);
                                ptrdiff_t off = ivarOffset(baseIvars[i]);
                                uint64_t val = 0;
                                hm_guest_copy_in(activeGuest, reinterpret_cast<uint64_t>(baseObj) + off, reinterpret_cast<uint8_t *>(&val), 8);
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "  _base ivar[%{public}u]: %{public}s off=%{public}td val=0x%{public}llx", i, n ? n : "", off, (unsigned long long)val);
                            }
                            if (baseIvars) freeMethods(baseIvars);
                        }
                        if (copyMethods && methodName) {
                            unsigned count = 0;
                            auto **baseMethods = copyMethods(getObjectClass(baseObj), &count);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Methods for _base (%{public}s) count=%{public}u:", baseClass ? baseClass : "", count);
                            for (unsigned i = 0; baseMethods && i < count; ++i) {
                                const auto address = hm_pac_strip_data(reinterpret_cast<uint64_t>(methodName(baseMethods[i])));
                                char name[128] {};
                                for (size_t n = 0; n + 1 < sizeof(name); ++n) {
                                    if (hm_guest_copy_in(activeGuest, address + n, reinterpret_cast<uint8_t *>(name + n), 1) || !name[n]) break;
                                }
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "  _base method[%{public}u]: %{public}s", i, name);
                            }
                            if (baseMethods) freeMethods(baseMethods);
                        }
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Invoking sceneWillEnterForeground and sceneDidActivate on _base");
                        callObject(baseObj, "sceneWillEnterForeground");
                        callObject(baseObj, "sceneDidActivate");
                        callObject(baseObj, "sceneDidBecomeKey");

                        uint64_t vgVal = 0;
                        hm_guest_copy_in(activeGuest, reinterpret_cast<uint64_t>(baseObj) + 64, reinterpret_cast<uint8_t *>(&vgVal), 8);
                        void *vgObj = reinterpret_cast<void *>(vgVal);
                        if (vgObj) {
                            const char *vgClass = getClassName(getObjectClass(vgObj));
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "viewGraph class=%{public}s (%{public}p)", vgClass ? vgClass : "", vgObj);
                            if (copyMethods && methodName) {
                                unsigned count = 0;
                                auto **vgMethods = copyMethods(getObjectClass(vgObj), &count);
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Methods for viewGraph (%{public}s) count=%{public}u:", vgClass ? vgClass : "", count);
                                for (unsigned i = 0; vgMethods && i < count; ++i) {
                                    const auto address = hm_pac_strip_data(reinterpret_cast<uint64_t>(methodName(vgMethods[i])));
                                    char name[128] {};
                                    for (size_t n = 0; n + 1 < sizeof(name); ++n) {
                                        if (hm_guest_copy_in(activeGuest, address + n, reinterpret_cast<uint8_t *>(name + n), 1) || !name[n]) break;
                                    }
                                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "  viewGraph method[%{public}u]: %{public}s", i, name);
                                }
                                if (vgMethods) freeMethods(vgMethods);
                            }
                        }
                    }
                }
                void *swiftUIDelClass = getClass("_SwiftUILayerDelegate");
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "_SwiftUILayerDelegate class=%{public}p", swiftUIDelClass);
                if (swiftUIDelClass) {
                    using SuperclassFn = void *(*)(void *);
                    auto superclassFn = reinterpret_cast<SuperclassFn>(GuestObjcRuntimeSymbol("_class_getSuperclass"));
                    void *sup = superclassFn ? superclassFn(swiftUIDelClass) : nullptr;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "_SwiftUILayerDelegate superclass=%{public}s (%{public}p)",
                        sup ? getClassName(sup) : "nil", sup);
                }
            }
        }
        for (uint32_t index = 0; sublayers && index < std::min<uint32_t>(uiSnapshot.sublayerCount, 8); ++index) {
            void *sublayer = callObjects(sublayers, "objectAtIndexedSubscript:", reinterpret_cast<void *>(index));
            if (!sublayer) continue;
            const char *name = getClassName(getObjectClass(sublayer));
            void *contents = callObject(sublayer, "contents");
            void *background = callObject(sublayer, "backgroundColor");
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Layer[%{public}u]: class=%{public}s contents=%{public}p background=%{public}p",
                index, name ? name : "null", contents, background);
            if (background) {
                using Dlsym = void *(*)(void *, const char *);
                using ColorComponents = const double *(*)(void *);
                using ColorComponentCount = size_t (*)(void *);
                const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
                const auto components = dlsym ? reinterpret_cast<ColorComponents>(
                    dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGColorGetComponents")) : nullptr;
                const auto componentCount = dlsym ? reinterpret_cast<ColorComponentCount>(
                    dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGColorGetNumberOfComponents")) : nullptr;
                const double *rgba = components ? components(background) : nullptr;
                const size_t count = componentCount ? componentCount(background) : 0;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "Layer[%{public}u] background components: count=%{public}zu rgba=%{public}f,%{public}f,%{public}f,%{public}f",
                    index, count,
                    rgba && count >= 2 ? rgba[0] : -1.0, rgba && count >= 2 ? rgba[1] : -1.0,
                    rgba && count >= 4 ? rgba[2] : -1.0, rgba && count >= 4 ? rgba[3] : -1.0);
            }
        }
        // Recursive inspection of the layer tree starting from window.layer
        std::function<void(void *, int)> dumpLayers = [&](void *curLayer, int depth) {
            if (!curLayer || depth > 6) return;
            const char *className = getClassName(getObjectClass(curLayer));
            void *delegate = callObject(curLayer, "delegate");
            const char *delName = delegate ? getClassName(getObjectClass(delegate)) : "nil";
            void *bg = callObject(curLayer, "backgroundColor");
            double r = -1, g = -1, b = -1, a = -1;
            if (bg) {
                using Dlsym = void *(*)(void *, const char *);
                using ColorComponents = const double *(*)(void *);
                using ColorComponentCount = size_t (*)(void *);
                const auto dlsym = reinterpret_cast<Dlsym>(HmGuestObjcRuntimeSymbol("_dlsym"));
                const auto components = dlsym ? reinterpret_cast<ColorComponents>(
                    dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGColorGetComponents")) : nullptr;
                const auto componentCount = dlsym ? reinterpret_cast<ColorComponentCount>(
                    dlsym(reinterpret_cast<void *>(static_cast<intptr_t>(-2)), "CGColorGetNumberOfComponents")) : nullptr;
                const double *rgba = components ? components(bg) : nullptr;
                const size_t count = componentCount ? componentCount(bg) : 0;
                if (rgba && count >= 2) { r = rgba[0]; g = rgba[1]; }
                if (rgba && count >= 4) { b = rgba[2]; a = rgba[3]; }
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Tree[%{public}d] layer=%{public}p class=%{public}s del=%{public}s rgba=(%{public}.2f,%{public}.2f,%{public}.2f,%{public}.2f)",
                depth, curLayer, className ? className : "null", delName, r, g, b, a);
            void *subs = callObject(curLayer, "sublayers");
            if (subs) {
                size_t c = callCount(subs, "count");
                for (size_t i = 0; i < c && i < 10; ++i) {
                    void *sub = callObjects(subs, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                    dumpLayers(sub, depth + 1);
                }
            }
        };
        void *winLayer = window ? callObject(window, "layer") : nullptr;
        if (winLayer) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "=== Dumping Window Layer Tree ===");
            dumpLayers(winLayer, 0);
        }
        // Probe SF symbol resolution directly: is UIImage systemImageNamed
        // functional in this guest at all?
        {
            void *symName = callObjects(getClass("NSString"), "stringWithUTF8String:",
                const_cast<char *>("globe"));
            void *uiImg = callObjects(getClass("UIImage"), "systemImageNamed:", symName);
            void *cgImg = uiImg ? callObject(uiImg, "CGImage") : nullptr;
            uiSnapshot.sfsymbolImage = reinterpret_cast<uint64_t>(uiImg);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "SFSymbol classes: SFSymbolAssets=%{public}p SFSymbolImage=%{public}p UIImage=%{public}p CUICatalog=%{public}p",
                getClass("_SFSymbolAssets"), getClass("_SFSymbolImage"), getClass("UIImage"), getClass("CUICatalog"));
            static bool symbolClassesDumped = false;
            if (!symbolClassesDumped) {
                symbolClassesDumped = true;
                using CopyClasses = void **(*)(uint32_t *);
                using ClassNameFn = const char *(*)(void *);
                auto copyClasses = reinterpret_cast<CopyClasses>(GuestObjcRuntimeSymbol("_objc_copyClassList"));
                auto className = reinterpret_cast<ClassNameFn>(GuestObjcRuntimeSymbol("_class_getName"));
                if (copyClasses && className) {
                    uint32_t count = 0;
                    void **classes = copyClasses(&count);
                    std::string names;
                    uint32_t matched = 0;
                    for (uint32_t i = 0; classes && i < count; ++i) {
                        const char *n = className(classes[i]);
                        if (!n) continue;
                        if (std::strstr(n, "Symbol")) {
                            ++matched;
                            if (names.size() < 2000) {
                                if (!names.empty()) names += ',';
                                names += n;
                            }
                        }
                    }
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "Symbol classes total=%{public}u matched=%{public}u: %{public}s",
                        count, matched, names.c_str());
                }
            }
            // The SFSymbols catalog image lives in the packed cache but is not
            // auto-loaded until somebody dlopens the framework. Force it, then
            // re-check helper classes and the resolve result.
            using SfDlopen = void *(*)(const char *, int);
            auto sfDlopen = reinterpret_cast<SfDlopen>(GuestObjcRuntimeSymbol("_dlopen"));
            const auto sfFramework = "/System/Library/PrivateFrameworks/SFSymbols.framework/SFSymbols";
            void *sfPath = callObjects(getClass("NSString"), "stringWithUTF8String:",
                const_cast<char *>(sfFramework));
            void *sfHandle = (sfDlopen && sfPath) ? sfDlopen(
                reinterpret_cast<const char *>(callObject(sfPath, "UTF8String")), 2) : nullptr;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "SFSymbols dlopen=%{public}p post: SFSymbolAssets=%{public}p SFSymbolImage=%{public}p",
                sfHandle, getClass("_SFSymbolAssets"), getClass("_SFSymbolImage"));
            void *uiImg2 = callObjects(getClass("UIImage"), "systemImageNamed:", symName);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "SFSymbol probe v2: systemImageNamed globe -> UIImage=%{public}p CGImage=%{public}p",
                uiImg2, uiImg2 ? callObject(uiImg2, "CGImage") : nullptr);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "SFSymbol probe: systemImageNamed globe -> UIImage=%{public}p CGImage=%{public}p",
                uiImg, cgImg);
        }
        uiSnapshot.stage = 9;
        if (!appearanceForwarded && rootViewController) {
            appearanceForwarded = true;
            callObjects(rootViewController, "viewWillAppear:", reinterpret_cast<void *>(0));
            callObjects(rootViewController, "viewDidAppear:", reinterpret_cast<void *>(0));
            void *children = callObject(rootViewController, "childViewControllers");
            if (children) {
                size_t childCount = callCount(children, "count");
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "Forwarding appearance to %{public}zu child view controllers", childCount);
                for (size_t i = 0; i < childCount; ++i) {
                    void *child = callObjects(children, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                    if (child) {
                        const char *childClass = getClassName(getObjectClass(child));
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Calling viewWillAppear/viewDidAppear on child[%{public}zu]: %{public}s", i, childClass ? childClass : "");
                        callObjects(child, "viewWillAppear:", reinterpret_cast<void *>(0));
                        callObjects(child, "viewDidAppear:", reinterpret_cast<void *>(0));
                    }
                }
            }
        }
        // Appearance and update delivery belong to the original scene/main
        // queue. Do not forward appearance twice or nest another RunLoop here;
        // later scene retries inspect the tree produced by normal scheduling.
        if (rootView) {
            callObject(rootView, "setNeedsLayout");
            callObject(rootView, "layoutIfNeeded");
            callObject(rootView, "setNeedsDisplay");
            void *subviews = callObject(rootView, "subviews");
            if (subviews) {
                size_t subCount = callCount(subviews, "count");
                for (size_t i = 0; i < subCount; ++i) {
                    void *sv = callObjects(subviews, "objectAtIndexedSubscript:", reinterpret_cast<void *>(i));
                    if (sv) {
                        callObject(sv, "setNeedsLayout");
                        callObject(sv, "layoutIfNeeded");
                        callObject(sv, "setNeedsDisplay");
                        void *svLayer = callObject(sv, "layer");
                        if (svLayer) {
                            callObject(svLayer, "setNeedsLayout");
                            callObject(svLayer, "layoutIfNeeded");
                            callObject(svLayer, "setNeedsDisplay");
                            callObject(svLayer, "displayIfNeeded");
                        }
                    }
                }
            }
        }
        if (layer) {
            callObject(layer, "setNeedsLayout");
            callObject(layer, "layoutIfNeeded");
            callObject(layer, "setNeedsDisplay");
            callObject(layer, "displayIfNeeded");
        }
        callObject(getClass("CATransaction"), "flush");
        if (layer) {
            uint32_t width = 0;
            uint32_t height = 0;
            bool gotGeom = hm_harmony_surface_get_geometry(&width, &height);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Surface geometry: got=%{public}d w=%{public}u h=%{public}u", gotGeom ? 1 : 0, width, height);
            if (gotGeom && width > 0 && height > 0) {
                using CreateColorSpace = void *(*)();
                using ReleaseColorSpace = void (*)(void *);
                using CreateBitmapContext = void *(*)(void *, size_t, size_t, size_t, size_t, void *, uint32_t);
                using ReleaseContext = void (*)(void *);

                const auto createColorSpace = reinterpret_cast<CreateColorSpace>(
                    hm_pac_sign_pointer(base + 0x3c434d4, 0, 0));
                const auto releaseColorSpace = reinterpret_cast<ReleaseColorSpace>(
                    hm_pac_sign_pointer(base + 0x3c31b80, 0, 0));
                const auto createBitmapCtx = reinterpret_cast<CreateBitmapContext>(
                    hm_pac_sign_pointer(base + 0x3c49148, 0, 0));
                const auto releaseCtx = reinterpret_cast<ReleaseContext>(
                    hm_pac_sign_pointer(base + 0x3fed2f8, 0, 0));

                std::vector<uint8_t> pixels(static_cast<size_t>(width) * height * 4, 0);
                void *colorSpace = createColorSpace ? createColorSpace() : nullptr;
                void *ctx = (colorSpace && createBitmapCtx) ? createBitmapCtx(
                    pixels.data(), width, height, 8, width * 4, colorSpace, 0x2001) : nullptr;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "BitmapCtx: cs=%{public}p ctx=%{public}p", colorSpace, ctx);
                if (ctx) {
                    static bool bitmapFormatProbeDone = false;
                    if (!bitmapFormatProbeDone) {
                        bitmapFormatProbeDone = true;
                        using FillColor = void (*)(void *, double, double, double, double);
                        using FillRect = void (*)(void *, double, double, double, double);
                        const auto setFill = reinterpret_cast<FillColor>(GuestObjcRuntimeSymbol("_CGContextSetRGBFillColor"));
                        const auto fillRect = reinterpret_cast<FillRect>(GuestObjcRuntimeSymbol("_CGContextFillRect"));
                        for (uint32_t info : {0x2000U, 0x2001U, 0x2002U, 0x2003U, 0x4001U, 0x4002U}) {
                            uint32_t probe[4] {};
                            void *probeCtx = createBitmapCtx(probe, 2, 2, 8, 8, colorSpace, info);
                            if (probeCtx && setFill && fillRect) {
                                setFill(probeCtx, 1, 0, 0, 1);
                                fillRect(probeCtx, 0, 0, 2, 2);
                            }
                            const auto *bytes = reinterpret_cast<const uint8_t *>(probe);
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Bitmap format probe 0x%{public}x: ctx=%{public}p BGRA=%{public}u,%{public}u,%{public}u,%{public}u",
                                info, probeCtx, bytes[0], bytes[1], bytes[2], bytes[3]);
                            if (probeCtx) releaseCtx(probeCtx);
                        }
                    }
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Calling renderInContext on layer %{public}p", layer);
                    sigjmp_buf renderJump;
                    auto *prevProbe = activeProbe;
                    if (sigsetjmp(renderJump, 1) == 0) {
                        activeProbe = &renderJump;
                        char renderError[512] {};
                        void *sceneContext = windowScene ? callObject(windowScene, "_context") : nullptr;
                        if (!sceneContext && windowScene) sceneContext = callObject(windowScene, "context");
                        void *fbsObject = reinterpret_cast<void *>(uiSnapshot.fbsScene);
                        if (!sceneContext && fbsObject) sceneContext = callObject(fbsObject, "context");
                        if (!sceneContext && fbsObject) {
                            void *contexts = callObject(fbsObject, "contexts");
                            if (contexts && callCount(contexts, "count")) {
                                sceneContext = callObject(contexts, "anyObject");
                            }
                        }
                        if (!sceneContext) {
                            void *allContexts = callObject(getClass("CAContext"), "allContexts");
                            const auto contextCount = allContexts ? callCount(allContexts, "count") : 0;
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "CAContext allContexts count=%{public}lu", contextCount);
                            for (uint32_t index = 0; index < contextCount && !sceneContext; ++index) {
                                void *candidate = callObjects(allContexts, "objectAtIndex:",
                                    reinterpret_cast<void *>(static_cast<uintptr_t>(index)));
                                if (candidate && callObject(candidate, "layer")) sceneContext = candidate;
                            }
                        }
                        if (!sceneContext) {
                            const uint32_t clientPort = hm_process_core_animation_port(activeProcess);
                            if (clientPort) {
                                callObjects(getClass("CAContext"), "setClientPort:",
                                    reinterpret_cast<void *>(static_cast<uintptr_t>(clientPort)));
                            }
                            void *remoteImplementation = lookup(getClass("CAContext"), "remoteContextWithOptions:");
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "remoteContextWithOptions implementation=cache+0x%{public}llx",
                                remoteImplementation ? (unsigned long long)(hm_pac_strip_instruction(
                                    reinterpret_cast<uint64_t>(remoteImplementation)) - guestBegin) : 0ULL);
                            void *initRemoteImplementation = getImplementation(getClass("CAContext"),
                                selector("initRemoteWithOptions:"));
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "initRemoteWithOptions implementation=cache+0x%{public}llx",
                                initRemoteImplementation ? (unsigned long long)(hm_pac_strip_instruction(
                                    reinterpret_cast<uint64_t>(initRemoteImplementation)) - guestBegin) : 0ULL);
                            void *initImplementation = getImplementation(getClass("CAContext"),
                                selector("initWithOptions:localContext:"));
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "initWithOptions:localContext implementation=cache+0x%{public}llx",
                                initImplementation ? (unsigned long long)(hm_pac_strip_instruction(
                                    reinterpret_cast<uint64_t>(initImplementation)) - guestBegin) : 0ULL);
                            void *options = callObject(getClass("NSDictionary"), "dictionary");
                            sceneContext = callObjects(getClass("CAContext"), "remoteContextWithOptions:", options);
                        }
                        if (!sceneContext) {
                            sceneContext = callObject(getClass("CAContext"), "localContext");
                            if (sceneContext) callObjects(sceneContext, "setLayer:", layer);
                        }
                        if (layer) {
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "=== RootView Layer Tree immediately before CARenderer ===");
                            dumpLayers(layer, 0);
                        }
                        InstallExceptionObserver();
                        const int realResult = hm_ca_renderer_render_layer(layer, sceneContext, width, height,
                            pixels.data(), pixels.size(), renderError, sizeof(renderError));
                        RestoreExceptionObserver();
                        const size_t centerIdx = (static_cast<size_t>(240) * width + 160) * 4;
                        if (centerIdx + 3 < pixels.size()) {
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "Center pixel (160, 240) BGRA=%{public}u,%{public}u,%{public}u,%{public}u",
                                pixels[centerIdx], pixels[centerIdx + 1], pixels[centerIdx + 2], pixels[centerIdx + 3]);
                        }
                        uint64_t redDomCount = 0;
                        for (size_t i = 0; i + 3 < pixels.size(); i += 4) {
                            if (pixels[i + 3] >= 200 && pixels[i + 2] >= 200 && pixels[i + 1] <= 120 && pixels[i] <= 120) {
                                redDomCount++;
                            }
                        }
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "CARenderer red-dominant pixels count: %{public}llu",
                            (unsigned long long)redDomCount);
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "Scene context for real render: %{public}p", sceneContext);
                        bool visible = false;
                        if (realResult == 0) {
                            for (size_t index = 0; index + 3 < pixels.size(); index += 4) {
                                if (pixels[index + 3] && (pixels[index] || pixels[index + 1] || pixels[index + 2])) {
                                    visible = true;
                                    break;
                                }
                            }
                        }
                        bool convertSnapshot = false;
                        if (realResult == 0 && visible) {
                            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                "real CARenderer/Metal layer render returned visible pixels");
                        } else {
                            convertSnapshot = true;
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                                "real CARenderer result=%{public}d visible=%{public}d; trying UIKit view hierarchy",
                                realResult, visible ? 1 : 0);
                            using BeginImage = void (*)(double, double, bool, double);
                            using GetImage = void *(*)();
                            using EndImage = void (*)();
                            using DrawImage = void (*)(void *, double, double, double, double, void *);
                            const auto begin = reinterpret_cast<BeginImage>(GuestObjcRuntimeSymbol(
                                "_UIGraphicsBeginImageContextWithOptions"));
                            const auto getImage = reinterpret_cast<GetImage>(GuestObjcRuntimeSymbol(
                                "_UIGraphicsGetImageFromCurrentImageContext"));
                            const auto end = reinterpret_cast<EndImage>(GuestObjcRuntimeSymbol("_UIGraphicsEndImageContext"));
                            const auto drawImage = reinterpret_cast<DrawImage>(GuestObjcRuntimeSymbol("_CGContextDrawImage"));
                            if (begin && getImage && end && drawImage) {
                                begin(width, height, false, 0.0);
                                const auto drawSelector = selector("drawViewHierarchyInRect:afterScreenUpdates:");
                                const auto drawImplementation = lookup(rootView,
                                    "drawViewHierarchyInRect:afterScreenUpdates:");
                                using DrawHierarchy = bool (*)(void *, void *, double, double, double, double, bool);
                                if (drawImplementation) {
                                    reinterpret_cast<DrawHierarchy>(drawImplementation)(rootView, drawSelector,
                                        0, 0, width, height, true);
                                }
                                void *image = getImage();
                                void *cgImage = image ? callObject(image, "CGImage") : nullptr;
                                if (cgImage) drawImage(ctx, 0, 0, width, height, cgImage);
                                end();
                                visible = false;
                                for (size_t index = 0; index + 3 < pixels.size(); index += 4) {
                                    if (pixels[index + 3] && (pixels[index] || pixels[index + 1] || pixels[index + 2])) {
                                        visible = true;
                                        break;
                                    }
                                }
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "UIKit view hierarchy visible=%{public}d", visible ? 1 : 0);
                            }
                            if (!visible) {
                                double scaleX = 1, scaleY = 1;
                                if (hm_snapshot_scale(width, height, windowBounds.w, windowBounds.h,
                                        &scaleX, &scaleY)) {
                                    using ScaleContext = void (*)(void *, double, double);
                                    const auto scale = reinterpret_cast<ScaleContext>(
                                        hm_pac_sign_pointer(base + 0x3d31514, 0, 0));
                                    if (scale) {
                                        scale(ctx, scaleX, scaleY);
                                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                            "Snapshot point-to-pixel scale: x=%{public}f y=%{public}f", scaleX, scaleY);
                                    }
                                }
                                callObjects(layer, "renderInContext:", ctx);
                            }
                        }
                        if (convertSnapshot) {
                            const bool converted = hm_rgba_to_bgra_bottom_up(
                                pixels.data(), pixels.size(), width, height, width * 4);
                            OH_LOG_Print(LOG_APP, converted ? LOG_INFO : LOG_WARN, 0x484d, "HarmoniosScene",
                                "Quartz RGBA to top-left BGRA conversion=%{public}d", converted ? 1 : 0);
                        }
                        activeProbe = prevProbe;
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "layer snapshot completed");
                        for (uint32_t y : {0U, height / 4, height / 2, height * 3 / 4, height - 1}) {
                            for (uint32_t x : {0U, width / 4, width / 2, width * 3 / 4}) {
                                const size_t at = (static_cast<size_t>(y) * width + x) * 4;
                                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                                    "Snapshot pixel (%{public}u,%{public}u): BGRA=%{public}u,%{public}u,%{public}u,%{public}u",
                                    x, y, pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]);
                            }
                        }
                        releaseCtx(ctx);
                        if (colorSpace && releaseColorSpace) releaseColorSpace(colorSpace);
                        auto pres = hm_harmony_surface_present_layer_snapshot(pixels.data(), pixels.size(), width, height, width * 4);
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                            "hm_harmony_surface_present_bgra returned: success=%{public}d status=%{public}s",
                            pres.success ? 1 : 0, pres.status ? pres.status : "null");
                    } else {
                        activeProbe = prevProbe;
                        releaseCtx(ctx);
                        if (colorSpace && releaseColorSpace) releaseColorSpace(colorSpace);
                        // A partial tree is diagnostic evidence of a render fault,
                        // never a valid SwiftUI frame. Keep the original fault and
                        // do not present/count the partially rasterized buffer.
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                            "Layer rendering caught a signal; partial snapshot discarded");
                    }
                } else if (colorSpace && releaseColorSpace) {
                    releaseColorSpace(colorSpace);
                }
            }
        }
    }
    uiSnapshot.inspected = true;
    return 1;
#else
    return 0;
#endif
}

#if defined(__aarch64__)
struct GuestWorkers;
extern std::atomic<GuestWorkers *> g_activeWorkers;
#endif
extern "C" void hm_set_guest_safe_area(double top, double left, double bottom, double right)
{
    g_safeTop.store(top, std::memory_order_release);
    g_safeLeft.store(left, std::memory_order_release);
    g_safeBottom.store(bottom, std::memory_order_release);
    g_safeRight.store(right, std::memory_order_release);
}

struct GuestTouchEvent { int32_t type; double x, y; };
static std::mutex guestTouchMutex;
static std::deque<GuestTouchEvent> guestTouchQueue;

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

extern "C" uint64_t hm_scene_probe_from_guest()
{
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
    auto *previousProbe = activeProbe;
    const bool previousInspecting = inspectingUiSnapshot;
    const auto previousSignal = caughtSignal;
    const auto startingTraps = trapCount.load(std::memory_order_relaxed);
    sigjmp_buf sceneJump;
    if (sigsetjmp(sceneJump, 1) == 0) {
        activeProbe = &sceneJump;
        inspectingUiSnapshot = true;
        HmProbeUiScene();
    } else {
        RestoreExceptionObserver();
        uiSnapshot.faulted = !cancelledByScheduler;
        if (cancelledByScheduler) {
            uiSnapshot.signal = 0;
            uiSnapshot.faultPc = uiSnapshot.faultAddress = 0;
        }
    }
    uiSnapshot.traps = trapCount.load(std::memory_order_relaxed) - startingTraps;
    activeProbe = previousProbe;
    inspectingUiSnapshot = previousInspecting;
    caughtSignal = previousSignal;
    if (previousProbe && (uiSnapshot.faulted || cancelledByScheduler)) {
        caughtSignal = uiSnapshot.signal;
        faultPc = uiSnapshot.faultPc;
        faultAddress = uiSnapshot.faultAddress;
        faultLr = uiSnapshot.faultLr;
        std::copy(std::begin(uiSnapshot.faultArguments), std::end(uiSnapshot.faultArguments), faultArguments);
        siglongjmp(*previousProbe, 1);
    }
    const auto priorRetries = uiSnapshot.retryCount;
    if (!uiSnapshot.faulted && !cancelledByScheduler && priorRetries < 5) {
        timespec now {};
        if (!clock_gettime(CLOCK_MONOTONIC, &now)) {
            uiSnapshot.retryCount = priorRetries + 1;
            sceneRetryAfterNs = uint64_t(now.tv_sec) * 1000000000ULL + now.tv_nsec + 1000000000ULL;
            sceneBootstrapAttempted = false;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Arming scene retry %{public}u: windowCount=%{public}llu",
                uiSnapshot.retryCount, (unsigned long long)uiSnapshot.windowCount);
        }
    }
#endif
    return sceneResumePc;
}

extern "C" int hm_safe_probe_ui_scene()
{
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
    sigjmp_buf probeJump;
    if (sigsetjmp(probeJump, 1) == 0) {
        auto *prev = activeProbe;
        activeProbe = &probeJump;
        int res = HmProbeUiScene();
        activeProbe = prev;
        return res;
    }
    return 0;
#else
    return 0;
#endif
}

extern "C" int hm_ca_renderer_probe(char *json, size_t len);
extern "C" int hm_ca_renderer_probe_scene1(char *json, size_t len);
extern "C" int hm_ca_renderer_probe_scene2(char *json, size_t len);
extern "C" int hm_ca_renderer_probe_scene3(char *json, size_t len);

std::mutex caRendererReportMutex;
std::string caRendererLastReport;

extern "C" int hm_ca_renderer_last_report(char *json, size_t len)
{
    if (!json || len < 2) return 1;
    std::lock_guard<std::mutex> lock(caRendererReportMutex);
    if (caRendererLastReport.size() >= len) return 1;
    std::memcpy(json, caRendererLastReport.c_str(), caRendererLastReport.size() + 1);
    return 0;
}

extern "C" void hm_clear_ca_renderer_last_report()
{
    std::lock_guard<std::mutex> lock(caRendererReportMutex);
    caRendererLastReport.clear();
    caRendererProbeAttempted.store(false, std::memory_order_release);
}

void StoreCaRendererReport(const char *json)
{
    std::lock_guard<std::mutex> lock(caRendererReportMutex);
    caRendererLastReport = json ? json : "";
}

int SafeCaRendererProbe(char *json, size_t len, int scene)
{
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
    sigjmp_buf probeJump;
    auto *prev = activeProbe;
    auto *previousStopping = guestStopping;
    if (sigsetjmp(probeJump, 1) == 0) {
        activeProbe = &probeJump;
        // The independent offscreen CA probe runs after the original App run
        // has stopped. Its own Darwin/TSD traps must not inherit that stop gate.
        guestStopping = nullptr;
        if (scene == 3) {
            setenv("HM_CA_PROBE_DUMP_PATH", "/data/storage/el2/base/haps/harmonios/files/ca-scene3.bgra", 1);
        }
        const int result = scene == 3 ? hm_ca_renderer_probe_scene3(json, len) :
            scene == 2 ? hm_ca_renderer_probe_scene2(json, len) :
            scene == 1 ? hm_ca_renderer_probe_scene1(json, len) : hm_ca_renderer_probe(json, len);
        guestStopping = previousStopping;
        activeProbe = prev;
        StoreCaRendererReport(json);
        return result;
    }
    guestStopping = previousStopping;
    activeProbe = prev;
    if (uiSnapshot.machSendRequestSize) {
        std::ostringstream dump;
        dump << std::hex;
        const size_t bytes = std::min<size_t>(uiSnapshot.machSendRequestSize, 128);
        for (size_t index = 0; index < bytes; ++index) {
            dump << "0123456789abcdef"[uiSnapshot.machSendRequest[index] >> 4]
                 << "0123456789abcdef"[uiSnapshot.machSendRequest[index] & 15];
        }
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
            "unhandled Mach request size=%{public}u bytes=%{public}s",
            uiSnapshot.machSendRequestSize, dump.str().c_str());
    }
    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
        "exception name=%{public}s reason=%{public}s abort=%{public}s",
        uiSnapshot.exceptionName, uiSnapshot.exceptionReason, uiSnapshot.abortReason);
    for (size_t index = 0; index < uiSnapshot.faultFrameCount; ++index) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosCARenderer",
            "abort frame %{public}u = 0x%{public}llx", (unsigned)index,
            (unsigned long long)uiSnapshot.faultFrames[index]);
    }
    if (json && len > 1) {
        uint32_t machMessageId = 0;
        if (uiSnapshot.machSendRequestSize >= 24) {
            std::memcpy(&machMessageId, uiSnapshot.machSendRequest + 20, sizeof(machMessageId));
        }
        std::snprintf(json, len,
            "{\"success\":false,\"scene\":%d,\"stage\":\"guest-signal\","
            "\"error\":\"CARenderer probe caught a guest signal\",\"signal\":%d,"
            "\"faultPc\":\"%llu\",\"machMessageId\":%u}",
            scene, uiSnapshot.signal, static_cast<unsigned long long>(uiSnapshot.faultPc), machMessageId);
    }
    StoreCaRendererReport(json);
    return 1;
#else
    if (json && len > 1) std::snprintf(json, len, "{\"success\":false,\"error\":\"unsupported host\"}");
    StoreCaRendererReport(json);
    return 1;
#endif
}

extern "C" int hm_safe_ca_renderer_probe(char *json, size_t len)
{
    return SafeCaRendererProbe(json, len, 0);
}

extern "C" int hm_safe_ca_renderer_probe_scene1(char *json, size_t len)
{
    return SafeCaRendererProbe(json, len, 1);
}

extern "C" int hm_safe_ca_renderer_probe_scene2(char *json, size_t len)
{
    return SafeCaRendererProbe(json, len, 2);
}

extern "C" int hm_safe_ca_renderer_probe_scene3(char *json, size_t len)
{
    return SafeCaRendererProbe(json, len, 3);
}

extern "C" uint64_t hm_direct_dispatch(uint32_t number, uint64_t a0, uint64_t a1, uint64_t a2, uint64_t a3, uint64_t a4, uint64_t a5, uint64_t *out_r1)
{
    directCallCount.fetch_add(1, std::memory_order_relaxed);
    if (!activeProcess) return static_cast<uint64_t>(-1);
    HmDarwinTrap frame {};
    frame.number = static_cast<int64_t>(static_cast<int32_t>(number));
    frame.arguments[0] = a0;
    frame.arguments[1] = a1;
    frame.arguments[2] = a2;
    frame.arguments[3] = a3;
    frame.arguments[4] = a4;
    frame.arguments[5] = a5;
    const int dispatched = hm_darwin_dispatch(activeProcess, &frame);
    if (dispatched == 0) {
        if (out_r1) *out_r1 = frame.result[1];
        return frame.result[0];
    }
    return static_cast<uint64_t>(-1);
}

extern "C" int64_t hm_syscall_dispatch(HMRuntimeContext *ctx, uint32_t number, const uint64_t *args)
{
    directCallCount.fetch_add(1, std::memory_order_relaxed);
    HmProcess *p = ctx ? ctx->process : activeProcess;
    if (!p) return -1;
    HmDarwinTrap frame {};
    frame.number = static_cast<int64_t>(static_cast<int32_t>(number));
    if (args) {
        for (size_t i = 0; i < 8; ++i) frame.arguments[i] = args[i];
    }
    const int dispatched = hm_darwin_dispatch(p, &frame);
    return dispatched == 0 ? static_cast<int64_t>(frame.result[0]) : -1;
}

extern "C" int64_t hm_bsd_open(HMRuntimeContext *ctx, const char *path, int32_t flags, int32_t mode)
{
    uint64_t args[8] = {reinterpret_cast<uint64_t>(path), static_cast<uint64_t>(flags), static_cast<uint64_t>(mode)};
    return hm_syscall_dispatch(ctx, 5, args);
}

extern "C" int64_t hm_bsd_read(HMRuntimeContext *ctx, int32_t fd, void *buf, size_t count)
{
    uint64_t args[8] = {static_cast<uint64_t>(fd), reinterpret_cast<uint64_t>(buf), static_cast<uint64_t>(count)};
    return hm_syscall_dispatch(ctx, 3, args);
}

extern "C" int64_t hm_bsd_close(HMRuntimeContext *ctx, int32_t fd)
{
    uint64_t args[8] = {static_cast<uint64_t>(fd)};
    return hm_syscall_dispatch(ctx, 6, args);
}

extern "C" int64_t hm_bsd_mmap(HMRuntimeContext *ctx, void *addr, size_t len, int32_t prot, int32_t flags, int32_t fd, int64_t offset)
{
    uint64_t args[8] = {reinterpret_cast<uint64_t>(addr), static_cast<uint64_t>(len), static_cast<uint64_t>(prot), static_cast<uint64_t>(flags), static_cast<uint64_t>(fd), static_cast<uint64_t>(offset)};
    return hm_syscall_dispatch(ctx, 197, args);
}

extern "C" int64_t hm_bsd_munmap(HMRuntimeContext *ctx, void *addr, size_t len)
{
    uint64_t args[8] = {reinterpret_cast<uint64_t>(addr), static_cast<uint64_t>(len)};
    return hm_syscall_dispatch(ctx, 73, args);
}

extern "C" uint32_t hm_mach_msg(
    HMRuntimeContext *ctx,
    void *msg,
    uint32_t option,
    uint32_t send_size,
    uint32_t rcv_size,
    uint32_t rcv_name,
    uint32_t timeout,
    uint32_t notify)
{
    uint64_t args[8] = {
        reinterpret_cast<uint64_t>(msg),
        static_cast<uint64_t>(option),
        static_cast<uint64_t>(send_size),
        static_cast<uint64_t>(rcv_size),
        static_cast<uint64_t>(rcv_name),
        static_cast<uint64_t>(timeout),
        static_cast<uint64_t>(notify)
    };
    return static_cast<uint32_t>(hm_syscall_dispatch(ctx, static_cast<uint32_t>(-31), args));
}

extern "C" uint32_t hm_mach_port_allocate(HMRuntimeContext *ctx, uint32_t target_task, uint32_t right, uint32_t *name)
{
    uint64_t args[8] = {static_cast<uint64_t>(target_task), static_cast<uint64_t>(right), reinterpret_cast<uint64_t>(name)};
    return static_cast<uint32_t>(hm_syscall_dispatch(ctx, static_cast<uint32_t>(-16), args));
}

extern "C" uint32_t hm_mach_port_deallocate(HMRuntimeContext *ctx, uint32_t target_task, uint32_t name)
{
    uint64_t args[8] = {static_cast<uint64_t>(target_task), static_cast<uint64_t>(name)};
    return static_cast<uint32_t>(hm_syscall_dispatch(ctx, static_cast<uint32_t>(-18), args));
}

#if defined(__aarch64__)
uint32_t ValidateDynamicThreadState(const void *context, uint64_t pc, uint64_t sp, uint32_t flags)
{
    constexpr uint32_t NoPtrauth = 1, IbSignedLr = 2;
    constexpr uint32_t NotSupported = 46, InvalidArgument = 4;
    const auto *cache = static_cast<const HmCacheImage *>(context);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Dynamic state candidate pc=0x%{public}llx sp=0x%{public}llx flags=0x%{public}x cache=%{public}p app=%{public}d",
        (unsigned long long)pc, (unsigned long long)sp, flags, cache, cache && InAppCode(pc) ? 1 : 0);
    if (!cache) return InvalidArgument;
    // Signed thread-state and IB-signed-LR conversion is a separate boundary.
    // Raw pointers are also valid in the cache's globally stripped PAC mode.
    if ((flags & ~(NoPtrauth | IbSignedLr)) || (flags & IbSignedLr) ||
        (!(flags & NoPtrauth) && !hm_guest_pac_is_stripped())) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene", "Dynamic state rejected: PAC form");
        return NotSupported;
    }
    if ((pc & 3) || (sp & 15) || sp < 16 || (pc >> 48) || (sp >> 48)) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene", "Dynamic state rejected: alignment/address");
        return InvalidArgument;
    }
    const auto inRange = [](const uint8_t *base, size_t span, uint64_t address) {
        const auto start = reinterpret_cast<uintptr_t>(base);
        return start && address >= start && address - start <= span && span - (address - start) >= 4;
    };
    // These are the same cache/bootstrap execution envelopes admitted by the
    // trap handler. AOT code has a narrower executable-segment check.
    const bool appCode = InAppCode(pc);
    if (!inRange(cache->base, cache->span, pc) &&
        !inRange(cache->bootstrapBase, cache->bootstrapSpan, pc) && !appCode) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene", "Dynamic state rejected: PC outside executable envelopes");
        return InvalidArgument;
    }
    // AOT executable segments are validated by InAppCode's own metadata. The
    // cache/bootstrap envelopes additionally prove their bytes are readable.
    if (!appCode) {
        uint8_t instruction[4] {};
        if (hm_guest_copy_in(cache, pc, instruction, sizeof(instruction))) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene", "Dynamic state rejected: PC unreadable");
            return InvalidArgument;
        }
    }
    // The gate serializes guest memory access. A same-byte round trip verifies
    // writable stack metadata without changing the guest's initial stack.
    uint8_t stack[16] {};
    if (hm_guest_copy_in(cache, sp - sizeof(stack), stack, sizeof(stack)) ||
        hm_guest_copy_out(cache, sp - sizeof(stack), stack, sizeof(stack))) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene", "Dynamic state rejected: SP not writable");
        return InvalidArgument;
    }
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene", "Dynamic state accepted");
    return 0;
}

std::atomic<GuestWorkers *> g_activeWorkers {nullptr};
struct GuestWorkers {
    struct Worker {
        uint64_t allocation = 0, workloop = 0;
        uint64_t calls = 0, parks = 0, rootCalls = 0, rootParks = 0, pc = 0, lr = 0, address = 0;
        int signal = 0;
        int64_t syscall = 0;
        bool primaryFault = false;
        std::string diagnostics;
        std::thread host;
    } workers[4];
    static constexpr uint32_t DynamicSlots = 32;
    std::thread dynamicHost;
    uint64_t dynamicCalls = 0;
    bool dynamicPrimaryFault = false;
    std::string dynamicDiagnostics;
    HmProcess *process;
    const HmCacheImage *cache;
    const uint8_t *app;
    std::atomic<bool> stopping {false};
    std::atomic<bool> timedOut {false};
    std::mutex timerMutex;
    std::condition_variable timerCondition;
    bool timerDone = false;
    std::thread timer;
    static constexpr size_t Guard = 0x4000, Stack = 512 * 1024, Pthread = 0x8000;
    static constexpr size_t Allocation = 2 * Guard + Stack + Pthread;

    GuestWorkers(HmProcess *p, const HmCacheImage *c, const uint8_t *a) : process(p), cache(c), app(a) {}
    bool Stop() {
        const bool first = !stopping.exchange(true, std::memory_order_acq_rel);
        hm_process_stop_threads(process);
        return first;
    }
    void Run(Worker &worker, uint64_t id) {
        bool initialized = false, attached = false;
        const auto self = worker.allocation + Guard + Stack;
        activeProcess = process; activeGuest = cache; activeApp = app;
        guestBegin = reinterpret_cast<uintptr_t>(cache->base); guestEnd = guestBegin + cache->span;
        bootstrapBegin = reinterpret_cast<uintptr_t>(cache->bootstrapBase);
        bootstrapEnd = bootstrapBegin + cache->bootstrapSpan;
        guestStopping = &stopping; guestWorker = true; stopUnknownSyscall = true;
        while (!stopping.load(std::memory_order_acquire)) {
            GuestWaitEnter();
            if (stopping.load(std::memory_order_acquire)) { GuestWaitLeave(); break; }
            uint64_t start = 0, entry = 0, tsd = 0, dq = 0;
            uint32_t layout[2] {};
            alignas(8) uint8_t event[72] {};
            if (!hm_process_get_bsdthread_registration(process, &start, &entry, &tsd, &dq) ||
                !hm_process_pthread_layout(process, layout) || !tsd || layout[0] > Pthread) {
                GuestWaitLeave();
                std::this_thread::sleep_for(std::chrono::milliseconds(2));
                continue;
            }
            uint32_t priority = 0;
            uint64_t workloop = 0;
            const bool poppedEvent = hm_process_pop_workloop_event(process, event);
            int16_t eventFilter = 0;
            if (poppedEvent) std::memcpy(&eventFilter, event + 8, 2);
            const bool timerEvent = poppedEvent && eventFilter == -7;
            const bool workloopEvent = poppedEvent && !timerEvent;
            if (poppedEvent && workloopEvent) std::memcpy(&workloop, event, 8);
            bool machportEvent = false;
            if (!poppedEvent) {
                if (const uint64_t ready = hm_process_next_machport_workloop(process)) {
                    // The dynamic workloop ID and the event's port/port-set ident
                    // are distinct. Never derive one from the other.
                    machportEvent = hm_process_pop_machport_event(process, ready, event);
                    if (machportEvent) workloop = ready;
                }
            }
            const bool workloopUpcall = workloopEvent || machportEvent;
            // Do not let a level-triggered manager event starve early dyld /
            // UIApplication startup. Once the application exists and ordinary
            // workloop/Machport delivery fails, service the real registered
            // manager event before root queues; complete its lease after park.
            const bool managerEvent = (applicationEstablished.load(std::memory_order_acquire) || HM_TARGET_ENTRY_OFFSET == 16384) &&
                !workloopUpcall && !timerEvent && hm_process_next_manager_event(process) &&
                hm_process_pop_manager_event(process, event);
            const bool anonymousEvent = timerEvent || managerEvent;
            if (managerEvent) {
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "Dispatch manager delivery: worker=%{public}llu call=%{public}llu",
                    (unsigned long long)id, (unsigned long long)(worker.calls + 1));
            }
            const bool eventUpcall = workloopUpcall || anonymousEvent;
            if (!eventUpcall && !hm_process_pop_root_thread(process, &priority)) {
                GuestWaitLeave();
                std::this_thread::sleep_for(std::chrono::milliseconds(2));
                continue;
            }
            if (eventUpcall) std::memcpy(&priority, event + 12, 4);
            worker.workloop = workerWorkloop = workloop;
            if (dq) {
                // bsdthread_register's dispatchqueue_offset identifies the TSD
                // slot used by libdispatch for current-queue identity.
                std::memcpy(reinterpret_cast<void *>(self + tsd + dq), &workloop, sizeof(workloop));
            }
            if (eventUpcall && keventCallCount < std::size(keventCalls)) {
                auto &record = keventCalls[keventCallCount++];
                record = {};
                record.workloop = workloop;
                record.delivery = true;
                std::memcpy(record.words, event, sizeof(event));
            }
            const uint32_t qosBits = (priority >> 8) & 0x3f;
            const auto qos = anonymousEvent ? 0 : qosBits ? __builtin_ffs(qosBits) : 0;
            if (!anonymousEvent && !qos) { worker.diagnostics = "invalid-workloop-priority"; Stop(); GuestWaitLeave(); break; }
            uint32_t port = 0;
            if (!attached) {
                port = hm_process_attach_thread(process, id, self + tsd);
                if (!port) { worker.diagnostics = "thread-attachment-failed"; Stop(); GuestWaitLeave(); break; }
                attached = true;
                const uint64_t machPort = port;
                std::memcpy(reinterpret_cast<void *>(self + tsd + layout[1]), &machPort, 8);
            } else {
                HmDarwinTrap identity {}; identity.number = -27;
                hm_darwin_dispatch(process, &identity); port = identity.result[0];
            }
            // The ABI places the workloop ID immediately before its event list.
            auto *eventList = reinterpret_cast<uint8_t *>(self - 72);
            std::memcpy(eventList - 8, &workloop, 8);
            std::memcpy(eventList, event, sizeof(event));
            sigjmp_buf jump;
            workerParked = false; caughtSignal = 0; trapCount = 0; cancelledByScheduler = false;
            faultPc = faultLr = 0; lastSyscall = 0; unsupportedDarwinCall = false;
            trapTraceCount = trapTraceNext = 0; guestConsoleSize = 0;
            machSendRequestSize = machRequestSize = 0; capturedSendVectors = false;
            const uint64_t flags = (workloopUpcall ? (0x00400000 | 0x00080000) :
                anonymousEvent ? (0x00100000 | 0x00080000) : 0) | 0x00200000 | 0x00040000 |
                0x00004000 | qos | (initialized ? 0x00020000 : 0) |
                ((priority & 0x80000000U) ? 0x00010000 : 0);
            ++worker.calls;
            if (!eventUpcall) ++worker.rootCalls;
            if (sigsetjmp(jump, 1) == 0) {
                activeProbe = &jump;
                // Registered ARM64e C function pointers use IA/zero. Failed
                // authentication stays invalid and is caught by this guard.
                const auto authenticated = hm_pac_auth_function(entry);
                hm_enter_workqueue_thread(reinterpret_cast<void *>(authenticated), eventList - 0x1008,
                    reinterpret_cast<void *>(self), port,
                    reinterpret_cast<void *>(worker.allocation + Guard), eventUpcall ? eventList : nullptr,
                    flags, eventUpcall ? 1 : 0);
                worker.diagnostics = "pthread-entry-returned-unexpectedly";
            }
            activeProbe = nullptr;
            initialized = true;
            if (workerParked) {
                ++worker.parks;
                if (!eventUpcall) ++worker.rootParks;
                if (worker.workloop) hm_process_finish_workloop(process, worker.workloop);
                if (managerEvent) hm_process_finish_manager(process);
            } else {
                worker.primaryFault = Stop();
                worker.pc = faultPc; worker.lr = faultLr; worker.address = faultAddress;
                worker.signal = caughtSignal; worker.syscall = lastSyscall;
                std::ostringstream detail;
                detail << "args" << std::hex;
                for (auto value : faultArguments) detail << " 0x" << value;
                detail << " x8..x18";
                for (auto value : faultVolatile) detail << " 0x" << value;
                detail << " x19..x30";
                for (auto value : faultRegisters) detail << " 0x" << value;
                detail << " targetForSymbolication=0x" << hm_pac_strip_instruction(faultVolatile[0]);
                detail << " frames";
                for (size_t n = 0; n < faultFrameCount; ++n) detail << " 0x" << faultFrames[n];
                detail << " kevents dropped=" << std::dec << keventCallDropped << std::hex;
                for (size_t n = 0; n < keventCallCount; ++n) {
                    const auto &event = keventCalls[n];
                    detail << " [delivery=" << event.delivery << " wl=0x" << event.workloop
                        << " flags=0x" << event.syscallFlags << " words";
                    for (auto word : event.words) detail << " 0x" << word;
                    detail << ']';
                }
                detail << " console=";
                detail.write(guestConsole, guestConsoleSize);
                if (machSendRequestSize) {
                    detail << " machSendRequest=";
                    constexpr char hex[] = "0123456789abcdef";
                    for (size_t n = 0; n < machSendRequestSize; ++n)
                        detail << hex[machSendRequest[n] >> 4] << hex[machSendRequest[n] & 15];
                }
                if (capturedSendVectors) {
                    detail << " sendVectors=";
                    constexpr char hex[] = "0123456789abcdef";
                    for (auto byte : machSendVectors) detail << hex[byte >> 4] << hex[byte & 15];
                }
                detail << " traps";
                const auto first = trapTraceCount < trapTraceCapacity ? 0 : trapTraceNext;
                for (size_t n = 0; n < trapTraceCount; ++n) {
                    const auto &record = trapTrace[(first + n) % trapTraceCapacity];
                    if (record.number == -1000) continue;
                    detail << " [" << std::dec << record.number << " pc=0x" << std::hex << record.pc
                        << " r0=0x" << record.result[0];
                    for (size_t n = 0; n < std::size(record.arguments); ++n) detail << " a" << n << "=0x" << record.arguments[n];
                    detail << ']';
                }
                worker.diagnostics += detail.str();
            }
            GuestWaitLeave();
        }
        if (attached) hm_process_detach_thread(process);
        guestWorker = false; guestStopping = nullptr; activeGuest = nullptr; activeProcess = nullptr;
    }
    void RunDynamic() {
        activeProcess = process; activeGuest = cache; activeApp = app;
        guestBegin = reinterpret_cast<uintptr_t>(cache->base); guestEnd = guestBegin + cache->span;
        bootstrapBegin = reinterpret_cast<uintptr_t>(cache->bootstrapBase);
        bootstrapEnd = bootstrapBegin + cache->bootstrapSpan;
        guestStopping = &stopping; guestWorker = true; dynamicGuest = true; stopUnknownSyscall = true;
        while (!stopping.load(std::memory_order_acquire)) {
            GuestWaitEnter();
            if (stopping.load(std::memory_order_acquire)) { GuestWaitLeave(); break; }
            HmDynamicThreadStart start {};
            uint32_t slot = 0;
            for (; slot < DynamicSlots; ++slot) {
                if (hm_process_pop_dynamic_thread(process, slot, &start)) break;
            }
            if (slot == DynamicSlots) {
                GuestWaitLeave();
                std::this_thread::sleep_for(std::chrono::milliseconds(2));
                continue;
            }
            ++dynamicCalls;
            uint64_t ignoredStart = 0, ignoredEntry = 0, tsdOffset = 224, ignoredDispatchQueue = 0;
            hm_process_get_bsdthread_registration(process, &ignoredStart, &ignoredEntry, &tsdOffset, &ignoredDispatchQueue);
            const uint64_t initialTsd = start.slot & 0x80000000U ? start.state.x[0] + tsdOffset : 0;
            const uint32_t port = (start.slot & 0x7fffffffU) == slot ?
                hm_process_attach_dynamic_thread(process, slot, initialTsd) : 0;
            if (!port || port != start.port) {
                std::ostringstream detail;
                detail << "dynamic-thread-attachment-failed id=0x" << std::hex << start.id
                    << " slot=" << std::dec << slot << " expectedPort=0x" << std::hex << start.port
                    << " attachedPort=" << port;
                dynamicDiagnostics = detail.str();
                dynamicPrimaryFault = Stop();
                // Finish owns object-aware detach/TLS cleanup even when attach
                // failed, and consumes the runner's reference exactly once.
                hm_process_finish_dynamic_thread(process, slot);
                GuestWaitLeave();
                continue;
            }

            workerParked = false; caughtSignal = 0; trapCount = 0; cancelledByScheduler = false;
            dynamicNormalExit = false;
            dynamicSyscallLogCount = 0;
            faultPc = faultAddress = faultLr = 0; lastSyscall = 0; unsupportedDarwinCall = false;
            trapTraceCount = trapTraceNext = 0; guestConsoleSize = 0;
            machSendRequestSize = machRequestSize = 0; capturedSendVectors = false;
            uint32_t kport = 0;
            const int kportRead = start.slot & 0x80000000U ?
                hm_guest_copy_in(cache, start.state.x[0] + 248, reinterpret_cast<uint8_t *>(&kport), sizeof(kport)) : 0;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Dynamic entry slot=%{public}u pc=0x%{public}llx sp=0x%{public}llx kport=0x%{public}x read=%{public}d",
                slot, (unsigned long long)start.state.pc, (unsigned long long)start.state.sp, kport, kportRead);
            sigjmp_buf jump;
            if (sigsetjmp(jump, 1) == 0) {
                activeProbe = &jump;
                // Let the creator and other native workers run while this guest
                // thread executes. Trap entry reacquires the same gate.
                GuestWaitLeave();
                hm_enter_guest_state(&start.state);
                dynamicDiagnostics = "dynamic-guest-state-entry-returned-unexpectedly";
            }
            GuestWaitEnter();
            activeProbe = nullptr;
            const bool normalExit = dynamicNormalExit;
            dynamicNormalExit = false;
            if (!normalExit && !stopping.load(std::memory_order_acquire)) {
                dynamicPrimaryFault = Stop();
                if (dynamicDiagnostics.empty()) {
                    std::ostringstream detail;
                    detail << "dynamic-guest-exit-fault signal=" << caughtSignal
                        << " syscall=" << lastSyscall << " pc=0x" << std::hex << faultPc;
                    dynamicDiagnostics = detail.str();
                }
            }
            hm_process_finish_dynamic_thread(process, slot);
            GuestWaitLeave();
        }
        activeProbe = nullptr;
        dynamicGuest = false; guestWorker = false; guestStopping = nullptr;
        activeGuest = nullptr; activeApp = nullptr; activeProcess = nullptr;
    }
    bool Start() {
        hm_process_set_wait_hooks(process, GuestWaitLeave, GuestWaitEnter);
        // All mappings are registered before concurrent host threads exist.
        for (auto &worker : workers) {
            if (hm_guest_vm_map(cache, &worker.allocation, Allocation, Guard - 1, 1, 3) ||
                hm_cache_vm_protect(cache, worker.allocation, Guard, 0, 0) ||
                hm_cache_vm_protect(cache, worker.allocation + Allocation - Guard, Guard, 0, 0)) {
                hm_process_set_wait_hooks(process, nullptr, nullptr);
                return false;
            }
        }
        hm_process_set_dynamic_thread_validator(process, ValidateDynamicThreadState);
        GuestWaitEnter(); // Main guest owns the initial execution timeslice.
        guestStopping = &stopping;
        for (size_t i = 0; i < std::size(workers); ++i)
            workers[i].host = std::thread([this, i] { Run(workers[i], 0x10000 + i); });
        dynamicHost = std::thread([this] { RunDynamic(); });
        timer = std::thread([this] {
            std::unique_lock<std::mutex> lock(timerMutex);
            if (!timerCondition.wait_for(lock, std::chrono::seconds(30), [this] { return timerDone; })) {
                timedOut.store(true, std::memory_order_release);
                Stop();
            }
        });
        return true;
    }
    std::string Finish() {
        Stop();
        { std::lock_guard<std::mutex> lock(timerMutex); timerDone = true; }
        timerCondition.notify_all();
        GuestWaitLeave();
        for (auto &worker : workers) if (worker.host.joinable()) worker.host.join();
        if (dynamicHost.joinable()) dynamicHost.join();
        hm_process_set_dynamic_thread_validator(process, nullptr);
        if (timer.joinable()) timer.join();
        guestStopping = nullptr;
        std::ostringstream out;
        out << " guest workers";
        for (auto &worker : workers) {
            out << " [calls=" << worker.calls << " parks=" << worker.parks << " workloop=0x" << std::hex
                << worker.workloop << " pc=0x" << worker.pc << " lr=0x" << worker.lr << std::dec
                << " signal=" << worker.signal << " syscall=" << worker.syscall << " rootCalls=" << worker.rootCalls
                << " rootParks=" << worker.rootParks << " address=0x" << std::hex << worker.address
                << std::dec << " primaryFault=" << worker.primaryFault << ' ' << worker.diagnostics << ']';
        }
        out << " dynamic [calls=" << dynamicCalls << " primaryFault=" << dynamicPrimaryFault
            << ' ' << dynamicDiagnostics << ']';
        return out.str();
    }
};
#endif

bool Execute(void *entry, HmProbeResult &result, int expected = 42,
    HmProcess *process = nullptr, size_t codeSize = 0,
    void *guestStack = nullptr, const void *appHeader = nullptr,
    const HmCacheImage *cache = nullptr)
{
    std::lock_guard<std::mutex> lock(probeMutex);
    const auto startingFrame = hm_frame_diagnostics_total_count();
    struct sigaction action {};
    action.sa_sigaction = ProbeSignal;
    action.sa_flags = SA_SIGINFO;
    sigemptyset(&action.sa_mask);
    size_t installed = 0;
    for (; installed < signalCount; ++installed) {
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
    }
#if defined(__aarch64__)
    GuestWorkers workers(process, cache, activeApp);
    const bool workersStarted = cache && process && workers.Start();
    if (workersStarted) g_activeWorkers.store(&workers, std::memory_order_release);
    if (cache && process && !workersStarted) {
        result.status = "worker-setup-failed";
        activeGuest = nullptr; activeApp = nullptr; activeProcess = nullptr;
        for (size_t i = 0; i < signalCount; ++i) sigaction(signals[i], &previousActions[i], nullptr);
        return false;
    }
#endif
    if (sigsetjmp(jump, 1) == 0) {
        activeProbe = &jump;
        // The App's entry is never called directly: original Apple dyld owns linking.
        int value;
#if defined(__aarch64__)
        value = cache ? hm_enter_apple_dyld(entry, guestStack) :
            guestStack ? hm_enter_guest_stack(entry, guestStack, appHeader) : reinterpret_cast<int (*)()>(entry)();
#else
        value = reinterpret_cast<int (*)()>(entry)();
#endif
        activeProbe = nullptr;
        result.value = value;
        result.status = value == expected ? "passed" : "wrong-result";
    } else {
        activeProbe = nullptr;
        if (cancelledByScheduler) {
            result.status = "execution-cancelled";
            result.signal = 0;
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
#endif
    result.traps = trapCount.load(std::memory_order_relaxed);
    result.trapFallbackCount = result.traps;
    result.directCallCount = directCallCount.load(std::memory_order_relaxed);
    result.swiftVwtAddressBridges = swiftVwtAddressBridges.load(std::memory_order_relaxed);
    result.cacheBase = guestBegin;
    result.sceneFaultPc = uiSnapshot.faultPc;
    result.sceneWindow = uiSnapshot.window;
    result.sceneRootController = uiSnapshot.rootViewController;
    result.sceneRootView = uiSnapshot.rootView;
    result.sceneStage = uiSnapshot.failureStage ? uiSnapshot.failureStage : uiSnapshot.stage;
    result.sceneSignal = uiSnapshot.signal;
    result.sceneFaulted = uiSnapshot.faulted;
    result.sceneInjectionEntered = uiSnapshot.attempted;
    result.sceneCreated = uiSnapshot.uiScene != 0 || uiSnapshot.windowScene != 0;
    result.windowCreated = uiSnapshot.window != 0;
    const auto frameProgress = hm_frame_diagnostics_progress_since(startingFrame);
    result.validFrameCount = frameProgress.validCount;
    result.validFrameGenerated = frameProgress.validCount != 0;
    result.secondFrameVerified = frameProgress.secondSequence != 0;
    result.contentUpdateVerified = frameProgress.contentUpdated;
    result.redToBlueVerified = frameProgress.redToBlue;
    result.firstValidFrameSequence = frameProgress.firstSequence;
    result.secondValidFrameSequence = frameProgress.secondSequence;
    result.latestValidFrameSequence = frameProgress.latestSequence;
    result.firstValidFrameHash = frameProgress.firstHash;
    result.secondValidFrameHash = frameProgress.secondHash;
    result.latestValidFrameHash = frameProgress.latestHash;
    result.faultPc = faultPc;
    result.faultAddress = faultAddress;
    result.syscall = lastSyscall;
    result.appExecuted = appCodeExecuted;
#if defined(HM_HAS_AOT_TARGET)
    result.entryWitnessTrapCount = entryWitnessTrapCount.load(std::memory_order_relaxed);
    result.entryWitnessExecuted = result.entryWitnessTrapCount != 0;
#endif
#if defined(__aarch64__)
    const bool diagnosticTimeout = cancelledByScheduler && workersStarted &&
        workers.timedOut.load(std::memory_order_acquire);
    result.diagnosticTimedOut = diagnosticTimeout;
    if (diagnosticTimeout) {
        // Terminal state and rendering milestones are independent facts.
        result.status = "diagnostic-timeout";
        result.signal = 0;
        result.faultPc = result.faultAddress = 0;
    }
#endif
    result.requestPath = requestedPath;
    if (static_cast<int32_t>(lastSyscall) == 521) { result.message = requestedPath; result.requestPath.clear(); }
    if (capturedPortOptions) {
        std::ostringstream options;
        options << "mach_port_construct options: flags=0x" << std::hex << uint32_t(portOptions[0])
            << ", qlimit=" << std::dec << (portOptions[0] >> 32)
            << ", reserved=0x" << std::hex << portOptions[1] << ",0x" << portOptions[2];
        result.message = options.str();
    }
    if (machSendRequestSize) {
        static constexpr char hex[] = "0123456789abcdef";
        result.message = "mach_msg2 send: ";
        for (size_t i = 0; i < machSendRequestSize; ++i) {
            result.message += hex[machSendRequest[i] >> 4];
            result.message += hex[machSendRequest[i] & 15];
        }
    }
    if (capturedSendVectors) {
        static constexpr char hex[] = "0123456789abcdef";
        if (!result.message.empty()) result.message += " ";
        result.message += "mach_msg2 vectors: ";
        for (auto byte : machSendVectors) {
            result.message += hex[byte >> 4];
            result.message += hex[byte & 15];
        }
    }
    if (machRequestSize) {
        static constexpr char hex[] = "0123456789abcdef";
        if (!result.message.empty()) result.message += " ";
        result.message += "mach_msg2 request: ";
        for (size_t i = 0; i < machRequestSize; ++i) {
            result.message += hex[machRequest[i] >> 4];
            result.message += hex[machRequest[i] & 15];
        }
    }
    if (guestConsoleSize) {
        result.message += result.message.empty() ? "" : " ";
        result.message += "guest console: ";
        result.message.append(guestConsole, guestConsoleSize);
    }
    if (trapTraceCount) {
        std::ostringstream trace;
        trace << (result.message.empty() ? "" : " ") << "recent traps:";
        const size_t first = trapTraceCount < trapTraceCapacity ? 0 : trapTraceNext;
        for (size_t i = 0; i < trapTraceCount; ++i) {
            const auto &record = trapTrace[(first + i) % trapTraceCapacity];
            trace << " [" << record.sequence << ':' << record.number << " pc=0x" << std::hex << record.pc
                << " lr=0x" << record.caller;
            for (size_t argument = 0; argument < std::size(record.arguments); ++argument)
                trace << " a" << std::dec << argument << "=0x" << std::hex << record.arguments[argument];
            if (record.indirect) trace << " indirect=0x" << std::hex << record.indirect;
            trace << " r0=0x" << record.result[0]
                << " r1=0x" << record.result[1] << std::dec << " dispatched="
                << (record.dispatched ? 1 : 0) << ']';
        }
        result.message += trace.str();
    }
    if (uiSnapshot.attempted || uiSnapshot.inspected || uiSnapshot.faulted) {
        std::ostringstream ui;
        ui << (result.message.empty() ? "" : " ")
            << "ui snapshot: inspected=" << (uiSnapshot.inspected ? 1 : 0)
            << " app=0x" << std::hex << uiSnapshot.application
            << " windows=0x" << uiSnapshot.windows << " count=" << std::dec << uiSnapshot.windowCount
            << " window=0x" << std::hex << uiSnapshot.window
            << " scene=0x" << uiSnapshot.windowScene
            << " rootVC=0x" << uiSnapshot.rootViewController
            << " rootView=0x" << uiSnapshot.rootView
            << " layer=0x" << uiSnapshot.layer
            << " sublayers=0x" << uiSnapshot.sublayers
            << " sublayerCount=" << std::dec << uiSnapshot.sublayerCount
            << " sfsymbolImage=0x" << std::hex << uiSnapshot.sfsymbolImage
            << " delegate=0x" << std::hex << uiSnapshot.delegate
            << " appSelectors=0x" << uiSnapshot.applicationSelectorMask
            << " delegateSelectors=0x" << uiSnapshot.delegateSelectorMask
            << " sceneRequested=" << (uiSnapshot.sceneRequested ? 1 : 0)
            << " session=0x" << std::hex << uiSnapshot.sceneSession
            << " configuration=0x" << std::hex << uiSnapshot.sceneConfiguration
            << " sceneContextRequired=" << uiSnapshot.sceneContextRequired
            << " specification=0x" << std::hex << uiSnapshot.sceneSpecification
            << " fbsScene=0x" << uiSnapshot.fbsScene
            << " workspaceScene=" << (uiSnapshot.sceneFromWorkspace ? 1 : 0)
            << " workspaceFuture=0x" << uiSnapshot.workspaceFuture
            << " workspaceResult=0x" << uiSnapshot.workspaceResult
            << " workspaceFaultPc=0x" << uiSnapshot.workspaceFaultPc
            << " options=0x" << uiSnapshot.connectionOptions
            << " optionsContext=0x" << uiSnapshot.connectionContext
            << " uiScene=0x" << uiSnapshot.uiScene
            << " sceneDelegate=0x" << uiSnapshot.sceneDelegate
            << " stage=" << std::dec << uiSnapshot.stage
            << " attempted=" << (uiSnapshot.attempted ? 1 : 0)
            << " faulted=" << (uiSnapshot.faulted ? 1 : 0)
            << " inspectionTraps=" << uiSnapshot.traps
            << " inspectionSyscall=" << uiSnapshot.lastSyscall
            << " inspectionSignal=" << uiSnapshot.signal
            << " inspectionPC=0x" << std::hex << uiSnapshot.faultPc
            << " inspectionAddress=0x" << uiSnapshot.faultAddress
            << " inspectionLR=0x" << uiSnapshot.faultLr
            << " valueWitnessStored=0x" << uiSnapshot.valueWitnessStored
            << " valueWitnessExpected=0x" << uiSnapshot.valueWitnessExpected
            << " valueWitnessAdaptations=" << std::dec << uiSnapshot.valueWitnessAdaptations
            << " localConformanceAdaptations=" << uiSnapshot.localConformanceAdaptations << std::hex;
        if (uiSnapshot.faulted) {
            ui << " inspectionArgs";
            for (auto argument : uiSnapshot.faultArguments) ui << " 0x" << argument;
            ui << " inspectionRegisters";
            for (size_t i = 8; i < 31; ++i) ui << " 0x" << uiSnapshot.faultRegisters[i];
            if (uiSnapshot.capturedFrameBytes) {
                static constexpr char hex[] = "0123456789abcdef";
                ui << " inspectionFrameBytes=";
                for (auto byte : uiSnapshot.faultFrameBytes) ui << hex[byte >> 4] << hex[byte & 15];
            }
            ui << " inspectionFrames";
            for (size_t i = 0; i < uiSnapshot.faultFrameCount; ++i)
                ui << " 0x" << uiSnapshot.faultFrames[i];
        }
        if (uiSnapshot.abortReason[0]) ui << " inspectionAbortReason " << uiSnapshot.abortReason;
        if (uiSnapshot.machSendRequestSize) {
            ui << " inspectionMachSend=";
            constexpr char hex[] = "0123456789abcdef";
            for (size_t i = 0; i < uiSnapshot.machSendRequestSize; ++i)
                ui << hex[uiSnapshot.machSendRequest[i] >> 4] << hex[uiSnapshot.machSendRequest[i] & 15];
        }
        if (uiSnapshot.exceptionObject) {
            ui << " inspectionException object=0x" << std::hex << uiSnapshot.exceptionObject
                << " name=" << uiSnapshot.exceptionName << " reason=" << uiSnapshot.exceptionReason
                << " throwFrames";
            for (size_t i = 0; i < uiSnapshot.exceptionFrameCount; ++i)
                ui << " 0x" << uiSnapshot.exceptionFrames[i];
        }
        if (uiSnapshot.consoleSize) {
            ui << " inspectionConsole ";
            ui.write(uiSnapshot.console, uiSnapshot.consoleSize);
        }
        if (uiSnapshot.traceCount) {
            ui << " inspectionRecentTraps";
            const auto capacity = std::size(uiSnapshot.trace);
            const auto first = uiSnapshot.traceCount < capacity ? 0 : uiSnapshot.traceNext;
            for (size_t i = 0; i < uiSnapshot.traceCount; ++i) {
                const auto &record = uiSnapshot.trace[(first + i) % capacity];
                ui << " [" << std::dec << record.sequence << ':' << record.number
                    << " pc=0x" << std::hex << record.pc << " lr=0x" << record.caller;
                for (size_t n = 0; n < std::size(record.arguments); ++n)
                    ui << " a" << std::dec << n << "=0x" << std::hex << record.arguments[n];
                ui << " r0=0x" << record.result[0] << " dispatched=" << record.dispatched << ']';
            }
        }
        result.message += ui.str();
    }
    if (keventCallCount || keventCallDropped) {
        std::ostringstream events;
        events << " guest kevent changes dropped=" << keventCallDropped;
        for (size_t i = 0; i < keventCallCount; ++i) {
            const auto &call = keventCalls[i];
            events << " [scene=" << call.scene << " wl=0x" << std::hex << call.workloop
                << " flags=0x" << call.syscallFlags << " words=";
            for (auto word : call.words) events << " 0x" << word;
            events << ']';
        }
        result.message += events.str();
    }
    if (xpcServiceNameCount || xpcServiceNameDropped) {
        std::ostringstream names;
        names << " XPC service name candidates dropped=" << xpcServiceNameDropped;
        constexpr char hex[] = "0123456789abcdef";
        for (size_t i = 0; i < xpcServiceNameCount; ++i) {
            const auto &entry = xpcServiceNames[i];
            names << " [name=" << entry.name << " inspector=" << entry.inspector
                << " dispatched=" << entry.dispatched
                << " destination=0x" << std::hex << entry.destination << " result=0x" << entry.result
                << " calls=" << std::dec << entry.calls << " size=" << entry.fullSize << " request=";
            for (size_t n = 0; n < entry.capturedSize; ++n)
                names << hex[entry.request[n] >> 4] << hex[entry.request[n] & 15];
            names << " args=";
            for (size_t n = 0; n < std::size(entry.arguments); ++n)
                names << ' ' << entry.arguments[n];
            names << " vectors=";
            for (auto byte : entry.vectors)
                names << hex[byte >> 4] << hex[byte & 15];
            names << ']';
        }
        result.message += names.str();
    }
    if (threadCallCount) {
        std::ostringstream threads;
        threads << " guest thread calls";
        for (size_t i = 0; i < threadCallCount; ++i) {
            const auto &call = threadCalls[i];
            threads << " [" << std::dec << call.number << " count=" << call.count;
            for (auto argument : call.arguments) threads << " 0x" << std::hex << argument;
            threads << " result=0x" << call.result << ']';
        }
        threads << " registrationBytes=";
        constexpr char hex[] = "0123456789abcdef";
        for (size_t i = 0; i < threadRegistrationSize; ++i)
            threads << hex[threadRegistration[i] >> 4] << hex[threadRegistration[i] & 15];
        result.message += threads.str();
    }
    if (faultFrameCount) {
        std::ostringstream frames;
        frames << (result.message.empty() ? "" : " ") << "return frames:";
        for (size_t i = 0; i < faultFrameCount; ++i)
            frames << " [0x" << std::hex << faultFrames[i] << ']';
        result.message += frames.str();
    }
    activeGuest = nullptr;
    activeApp = nullptr;
#if defined(__aarch64__)
    if (diagnosticTimeout) {
        std::ostringstream stop;
        stop << " diagnostic wall-clock timeout; stoppedPC=0x" << std::hex << faultPc
            << " stoppedLR=0x" << faultLr << " idleReceives=" << std::dec << idleMachReceiveCount
            << " lastIdlePort=0x" << std::hex << lastIdleMachReceivePort
            << " lastIdleTraps=" << std::dec << lastIdleTrapCount
            << " lastIdleWorker=" << (lastIdleGuestWorker ? 1 : 0)
            << " lastIdleAppCode=" << (lastIdleAppCodeExecuted ? 1 : 0)
            << " sceneAttempted=" << (sceneBootstrapAttempted ? 1 : 0)
            << " appWitnessTraps=" << appCodeTrapCount.load(std::memory_order_relaxed)
            << " appWitnessPC=0x" << std::hex << appCodeWitnessPc.load(std::memory_order_relaxed) << std::dec
            << " sceneBlockingCandidates=" << sceneBlockingCandidates
            << " sceneStackMatched=" << sceneStackMatched
            << " lastSceneCandidateMatched=" << (lastSceneCandidateMatched ? 1 : 0)
            << " lastSceneCandidateLR=0x" << std::hex << lastSceneCandidateLr
            << " lastSceneCandidateFP=0x" << lastSceneCandidateFp;
        result.message += stop.str();
    }
#endif
    if (unsupportedCount) {
        std::ostringstream trace;
        trace << '[';
        for (size_t i = 0; i < unsupportedCount; ++i) {
            if (i) trace << ',';
            const auto &call = unsupportedCalls[i];
            trace << "{\"number\":" << call.number << ",\"result\":" << call.result
                << ",\"count\":" << call.count
                << ",\"delivered\":" << (call.delivered ? "true" : "false") << ",\"arguments\":[";
            for (size_t n = 0; n < 8; ++n) { if (n) trace << ','; trace << call.arguments[n]; }
            trace << ']';
            if (call.path[0]) {
                trace << ",\"path\":\"";
                for (const char *p = call.path; *p; ++p) {
                    if (*p == '"' || *p == '\\') trace << '\\';
                    trace << (static_cast<unsigned char>(*p) < 32 ? '?' : *p);
                }
                trace << '"';
            }
            trace << '}';
        }
        trace << ']';
        result.unsupportedCalls = trace.str();
    }
#if defined(__aarch64__)
    result.message += workerDiagnostics;
#endif
    stopUnknownSyscall = false;
    activeProcess = nullptr;
    guestBegin = guestEnd = 0;
    bootstrapBegin = bootstrapEnd = 0;
    for (size_t i = 0; i < signalCount; ++i) sigaction(signals[i], &previousActions[i], nullptr);
    return result.status == "passed";
}
}

HmProbeResult hm_start_cached_dyld(const void *appHeader, const std::string &executable, const std::string &sysroot)
{
    HmProbeResult result;
    result.mode = "apple-dyld-bootstrap";
#if defined(__aarch64__)
    static std::mutex cacheMutex;
    std::lock_guard<std::mutex> lock(cacheMutex);
    auto cache = hm_prepare_cache_image();
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "Harmonios", "Cached dyld image prepared");
    if (!cache.error.empty()) { result.status = cache.error; return result; }
    if (!cache.bootstrapBase) { result.status = "requires-standalone-dyld"; return result; }
    cache.sysroot = sysroot.c_str();
    const auto cacheData = hm_prepare_cache_data(cache);
    if (!cacheData.empty()) { result.status = cacheData; return result; }
    const auto dynamicData = hm_prepare_cache_dynamic_data(cache);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "Harmonios", "Cached dyld dynamic data prepared");
    if (!dynamicData.empty()) { result.status = dynamicData; return result; }
    const auto commpage = hm_prepare_commpage();
    if (!commpage.empty()) { result.status = commpage; return result; }
    constexpr size_t stackSize = 1024 * 1024, guardSize = 0x4000;
    auto *allocation = static_cast<uint8_t *>(mmap(nullptr, stackSize + 2 * guardSize, PROT_NONE,
        MAP_PRIVATE | MAP_ANONYMOUS, -1, 0));
    if (allocation == MAP_FAILED) { result.status = "dyld-stack-allocation-failed"; result.error = errno; return result; }
    auto *stack = allocation + guardSize;
    cache.stack = stack;
    cache.stackSize = stackSize;
    cache.executable = executable.c_str();
    cache.sysroot = sysroot.c_str();
    const auto signature = hm_prepare_code_signature(cache);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "Harmonios", "Cached dyld code signature prepared");
    if (!signature.empty()) { munmap(allocation, stackSize + 2 * guardSize); result.status = signature; return result; }
    uint64_t sp = 0;
    if (mprotect(stack, stackSize, PROT_READ | PROT_WRITE) ||
        hm_build_boot_stack(stack, stackSize, reinterpret_cast<uintptr_t>(appHeader), executable.c_str(), &sp)) {
        result.status = "dyld-stack-setup-failed";
        result.error = errno;
    } else {
        auto *process = hm_process_create(getpid(), getppid(), gettid());
        if (!process) result.status = "process-create-failed";
        else {
            hm_process_set_executable(process, executable.c_str(), executable.size());
            ConfigureHostDisplay(process);
            hm_process_set_vm_protect(process, hm_cache_vm_protect, &cache);
            hm_process_set_getentropy(process, hm_guest_getentropy);
            hm_process_set_memory(process, hm_guest_copy_in, hm_guest_copy_out, reinterpret_cast<uintptr_t>(cache.base));
            hm_process_set_clock(process, hm_guest_clock);
            hm_process_set_console(process, hm_guest_console);
            hm_process_set_vm_map(process, hm_guest_vm_map);
            hm_process_set_vm_reallocate(process, hm_guest_vm_reallocate);
            hm_process_set_vm_remap(process, hm_objc_aot_remap);
            hm_process_set_map_file(process, hm_guest_map_file);
            hm_process_set_aot_map_file(process, hm_objc_aot_map_file);
            hm_process_set_fcntl(process, hm_objc_aot_fcntl);
            hm_process_set_vm_deallocate(process, hm_guest_vm_deallocate);
            hm_process_set_files(process, hm_guest_open, hm_guest_close, hm_guest_duplicate);
            hm_process_set_file_stat(process, hm_guest_file_stat);
            hm_process_set_file_io(process, hm_guest_file_read, hm_guest_file_seek);
            hm_process_set_directory_reader(process, hm_guest_read_directory);
            hm_process_set_code_signature(process, hm_guest_code_signature_blob);
            hm_process_set_resolve_file_id(process, hm_guest_resolve_file_id);
            // Native evidence: control actually reached Apple dyld's entry.
            // App handoff remains a separate fact and must set appExecuted
            // at the real App entry call.
            result.dyldEntered = true;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "Harmonios", "Entering Apple dyld entry=0x%{public}llx", (unsigned long long)cache.entry);
            Execute(cache.entry, result, 0, process, 0, reinterpret_cast<void *>(sp), appHeader, &cache);
            result.selfRebaseWitness = hm_bootstrap_rebase_witness(cache);
            hm_process_destroy(process);
            result.status = result.status == "diagnostic-timeout" ? "dyld-diagnostic-timeout" :
                result.status == "execution-cancelled" ? "dyld-execution-cancelled" :
                result.signal == SIGTRAP && static_cast<int32_t>(result.syscall) == 521 ? "dyld-aborted" :
                result.signal == SIGTRAP && unsupportedDarwinCall ? "dyld-needs-darwin-call" :
                result.signal ? "dyld-execution-fault" : "dyld-returned-unexpectedly";
        }
    }
    std::ostringstream detail;
    const bool inBootstrap = cache.bootstrapBase && result.faultPc >= reinterpret_cast<uintptr_t>(cache.bootstrapBase) &&
        result.faultPc - reinterpret_cast<uintptr_t>(cache.bootstrapBase) < cache.bootstrapSpan;
    detail << "iOS 27 " << (cache.bootstrapBase ? "standalone" : "cached") << " dyld; " << cache.rebases
        << " cache rebases; PAC=" << (hm_guest_pac_is_stripped() ? "strip" : "hardware")
        << ". PC " << (inBootstrap ? "bootstrap" : "cache") << "+0x"
        << std::hex << (result.faultPc ? result.faultPc - reinterpret_cast<uintptr_t>(inBootstrap ? cache.bootstrapBase : cache.base) : 0)
        << ", fault address 0x" << result.faultAddress << ", lr=0x" << faultLr << std::dec << ", x16=" << result.syscall
        << ". Args" << std::hex;
    for (auto argument : faultArguments) detail << " 0x" << argument;
    detail << ". x19..x30";
    for (auto value : faultRegisters) detail << " 0x" << value;
    if (dispatchFaultCall) {
        detail << ". faultDuringDispatch=" << dispatchFaultCall << " args";
        for (auto value : dispatchFaultArguments) detail << " 0x" << std::hex << value;
        if (dispatchFaultPath[0]) detail << ", dispatchPath=\"" << dispatchFaultPath << '"';
        detail << std::dec;
    }
    detail << ". x8..x18";
    for (auto value : faultVolatile) detail << " 0x" << value;
    detail << ". sp=0x" << faultSp;
    if (capturedFaultStack) {
        static constexpr char stackHex[] = "0123456789abcdef";
        detail << " stack@sp=";
        for (auto byte : faultStackBytes) {
            detail << stackHex[byte >> 4] << stackHex[byte & 15];
        }
    }
    if (capturedFaultPc) {
        static constexpr char pcHex[] = "0123456789abcdef";
        detail << " bytes@pc=";
        for (auto byte : faultPcBytes) {
            detail << pcHex[byte >> 4] << pcHex[byte & 15];
        }
    }
    detail << ". app header=0x" << reinterpret_cast<uintptr_t>(appHeader)
        << ", guest stack=0x" << reinterpret_cast<uintptr_t>(cache.stack) << "+0x" << cache.stackSize;
    if (capturedX17) {
        constexpr char hex[] = "0123456789abcdef";
        detail << ". bytes@x17=";
        for (auto byte : faultX17Bytes) detail << hex[byte >> 4] << hex[byte & 15];
    }
    if (faultString[0]) detail << ", x20 string \"" << faultString << '\"';
    if (faultFormat[0]) detail << ", x2 string \"" << faultFormat << '\"';
    if (capturedDiagnosticRegisters) {
        detail << ". diagnostic registers";
        for (size_t i = 0; i < std::size(diagnosticRegisters); ++i)
            detail << " x" << std::dec << i << "=0x" << std::hex << diagnosticRegisters[i];
    }
    detail << ". lazyDataPages=" << std::dec << hm_cache_data_pages();
    if (hm_cache_data_error()[0]) detail << ", dataPager=" << hm_cache_data_error();
    if (result.redToBlueVerified) {
        detail << ". Valid guest pixels verify a red-to-blue content update.";
    } else if (result.contentUpdateVerified) {
        detail << ". Distinct valid guest frames verify a content update.";
    } else if (result.validFrameGenerated) {
        detail << ". A valid guest frame was generated; a changed second frame is not verified.";
    } else if (result.sceneCreated) {
        detail << ". A guest scene exists; no valid guest frame was generated.";
    } else if (result.appExecuted) {
        detail << ". Original App code executed; scene creation is incomplete.";
    } else if (result.dyldEntered) {
        detail << ". Apple dyld was entered; original App code did not execute.";
    } else {
        detail << ". Apple dyld was not entered.";
    }
    result.detail = detail.str();
    munmap(allocation, stackSize + 2 * guardSize);
#else
    result.status = "unsupported-architecture";
#endif
    return result;
}

HmProbeResult hm_darwin_execution_probe()
{
    HmProbeResult result;
    result.mode = "darwin-arm64-syscall-bridge";
#if defined(__aarch64__)
    HmProcess *process = hm_process_create(getpid(), getppid(), gettid());
    if (!process) { result.status = "process-create-failed"; return result; }
    struct Fixture { const uint8_t *image; size_t codeSize; int expected; };
    const Fixture fixtures[] = {
        {hm_darwin_getpid_image, HM_DARWIN_GETPID_CODE_SIZE, getpid()},
        {hm_darwin_unix_error_image, HM_DARWIN_UNIX_ERROR_CODE_SIZE, 78},
        {hm_darwin_mach_self_image, HM_DARWIN_MACH_SELF_CODE_SIZE, 0x103},
        {hm_darwin_mach_error_image, HM_DARWIN_MACH_ERROR_CODE_SIZE, 46},
    };
    uint64_t traps = 0;
    for (const auto &fixture : fixtures) {
        const bool passed = Execute(const_cast<uint8_t *>(fixture.image) + 0x1000,
            result, fixture.expected, process, fixture.codeSize);
        traps += result.traps;
        if (!passed) break;
    }
    result.traps = traps;
    if (result.status == "passed" && traps != 4) result.status = "trap-count-mismatch";
    hm_process_destroy(process);
    result.detail = "Darwin getpid, BSD ENOSYS/carry, Mach task identity and unsupported Mach return crossed the signed AOT trap boundary. This is not App startup.";
#else
    result.status = "unsupported-architecture";
#endif
    return result;
}

#if defined(__aarch64__)
extern "C" const uint8_t hm_packaged_probe_image[4104];
extern "C" int hm_pac_probe_entry();
#endif

HmProbeResult hm_pac_execution_probe()
{
    HmProbeResult result;
    result.mode = "arm64e-hardware-pac";
#if defined(__aarch64__)
    Execute(reinterpret_cast<void *>(hm_pac_probe_entry), result);
    const unsigned long hwcap = getauxval(AT_HWCAP);
    std::ostringstream hardware;
    hardware << "AT_HWCAP=0x" << std::hex << hwcap;
#ifdef HWCAP_PACA
    hardware << "; PACA: " << ((hwcap & HWCAP_PACA) ? "yes" : "no");
#endif
#ifdef HWCAP_PACG
    hardware << "; PACG: " << ((hwcap & HWCAP_PACG) ? "yes" : "no");
#endif
    hardware << ". PACIBSP/AUTIBSP and PACIA/BLRAA used this HAP process's keys. Apple cache pointers still require rebasing and signing with these keys.";
    result.detail = hardware.str();
#else
    result.status = "unsupported-architecture";
#endif
    return result;
}

#if defined(__aarch64__)
static uint64_t SignChainedPointer(uint64_t value, uint64_t storage,
    uint16_t diversity, uint8_t key, uint8_t addressDiversity)
{
    const uint64_t modifier = addressDiversity ?
        ((storage & 0x0000ffffffffffffULL) | (static_cast<uint64_t>(diversity) << 48)) : diversity;
    return hm_hardware_pac_sign_pointer(value, modifier, key);
}
#endif

HmProbeResult hm_authenticated_rebase_probe()
{
    HmProbeResult result;
    result.mode = "arm64e-bootstrap-chained-rebase";
#if defined(__aarch64__)
    // This image is isolated test state; serialize the whole mutation/call/reset cycle.
    static std::mutex rebaseMutex;
    std::lock_guard<std::mutex> lock(rebaseMutex);
    auto *mapped = const_cast<uint8_t *>(hm_bootstrap_image);
    uint64_t rebased = 0;
    int status = hm_reset_bootstrap_data(hm_bootstrap_original, HM_BOOTSTRAP_ORIGINAL_SIZE,
        mapped, HM_BOOTSTRAP_SPAN);
    if (status == 0) status = hm_apply_bootstrap_rebases(hm_bootstrap_original,
        HM_BOOTSTRAP_ORIGINAL_SIZE, mapped, HM_BOOTSTRAP_SPAN, SignChainedPointer, &rebased);
    if (status == 0 && rebased == 1) {
        Execute(mapped + HM_BOOTSTRAP_ENTRY_OFFSET, result);
    } else {
        result.status = "bootstrap-relocation-failed"; result.error = status;
    }
    hm_reset_bootstrap_data(hm_bootstrap_original, HM_BOOTSTRAP_ORIGINAL_SIZE, mapped, HM_BOOTSTRAP_SPAN);
    result.detail = "A self-contained MH_DYLINKER rebase was relocated and signed using its actual slot address/key/diversity, then called through BLRAA. No Apple dyld or App entry was called.";
#else
    result.status = "unsupported-architecture";
#endif
    return result;
}

HmProbeResult hm_boot_stack_execution_probe(const void *appHeader)
{
    HmProbeResult result;
    result.mode = "darwin-initial-stack";
#if defined(__aarch64__)
    const size_t page = static_cast<size_t>(sysconf(_SC_PAGESIZE));
    const size_t stackSize = 1024 * 1024;
    void *mapping = mmap(nullptr, stackSize + 2 * page, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (mapping == MAP_FAILED) { result.status = "stack-allocation-failed"; result.error = errno; return result; }
    auto *stack = static_cast<uint8_t *>(mapping) + page;
    if (mprotect(stack, stackSize, PROT_READ | PROT_WRITE) != 0) {
        result.status = "stack-protection-failed"; result.error = errno;
    } else {
        uint64_t pointer = 0;
        const int status = hm_build_boot_stack(stack, stackSize, reinterpret_cast<uint64_t>(appHeader),
            "/apps/SwiftUIHelloWorld.app/SwiftUIHelloWorld", &pointer);
        if (status == 0) {
            Execute(reinterpret_cast<void *>(hm_boot_stack_probe_entry), result, 42, nullptr, 0,
                reinterpret_cast<void *>(pointer), appHeader);
        } else { result.status = "stack-build-failed"; result.error = status; }
    }
    munmap(mapping, stackSize + 2 * page);
    result.detail = "Entered an isolated RW guest stack with the target Mach-O header, argc/argv, envp and Apple executable_path arguments. Apple dyld has not been called.";
#else
    result.status = "unsupported-architecture";
#endif
    return result;
}

HmProbeResult hm_packaged_execution_probe()
{
    HmProbeResult result;
    result.mode = "mach-o-aot-elf";
#if defined(__aarch64__)
    HmProbePlan plan {};
    if (hm_probe_plan(hm_packaged_probe_image, sizeof(hm_packaged_probe_image), &plan) != 0) {
        result.status = "invalid-fixture";
        return result;
    }
    Execute(const_cast<uint8_t *>(hm_packaged_probe_image) + plan.entry_offset, result);
    result.detail = "Executed original Mach-O __TEXT bytes embedded unchanged in a HAP-signed ELF. This is the standalone probe, not SwiftUI.";
#else
    result.status = "unsupported-architecture";
    result.detail = "An ARM64 physical device is required.";
#endif
    return result;
}

HmProbeResult hm_run_probe(const std::string &path, bool macho)
{
    HmProbeResult result;
    result.mode = macho ? "mach-o-file-rx" : "raw-file-rx";
#if !defined(__aarch64__)
    result.status = "unsupported-architecture";
    result.detail = "An ARM64 physical device is required.";
    return result;
#else
    std::ifstream input(path, std::ios::binary | std::ios::ate);
    if (!input || input.tellg() < 0 || input.tellg() > 1024 * 1024) {
        result.status = "invalid-fixture";
        result.detail = "Missing or oversized probe fixture.";
        return result;
    }
    std::vector<uint8_t> bytes(static_cast<size_t>(input.tellg()));
    input.seekg(0);
    if (!input.read(reinterpret_cast<char *>(bytes.data()), bytes.size())) {
        result.status = "invalid-fixture";
        return result;
    }
    HmProbePlan plan {};
    if (macho) {
        const int status = hm_probe_plan(bytes.data(), bytes.size(), &plan);
        if (status != 0) {
            result.status = "invalid-fixture";
            result.detail = "Rust rejected the Mach-O probe: " + std::to_string(status);
            return result;
        }
    } else {
        const std::vector<uint8_t> expected {0x40, 0x05, 0x80, 0x52, 0xc0, 0x03, 0x5f, 0xd6};
        if (bytes != expected) { result.status = "invalid-fixture"; return result; }
    }
    const int fd = open(path.c_str(), O_RDONLY | O_CLOEXEC);
    if (fd < 0) {
        result.status = "open-failed"; result.error = errno; result.detail = strerror(errno);
        return result;
    }
    void *mapping = mmap(nullptr, bytes.size(), PROT_READ | PROT_EXEC, MAP_PRIVATE, fd, 0);
    result.error = mapping == MAP_FAILED ? errno : 0;
    close(fd);
    if (mapping == MAP_FAILED) {
        result.status = "mapping-denied";
        result.detail = strerror(result.error);
        return result;
    }
    auto *entry = static_cast<char *>(mapping) + plan.slice_offset + plan.entry_offset;
    __builtin___clear_cache(entry, entry + 8);
    Execute(entry, result);
    munmap(mapping, bytes.size());
    result.detail = result.status == "passed" ? "Executed mov w0,#42; ret from a file-backed RX mapping." :
        "RX mapping succeeded but entering the audited ARM64 fixture failed.";
    return result;
#endif
}

uint64_t HmGuestObjcRuntimeSymbol(const char *name)
{
    return GuestObjcRuntimeSymbol(name);
}
