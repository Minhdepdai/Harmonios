#include "internal.h"
#include "workers.h"
#if defined(__aarch64__)
#ifdef HM_HAS_AOT_TARGET
#include "target_image.h"
#endif
#endif
#include "entry_prologue.h"
#include "mach_receive.h"
#include "render_server.h"

namespace hm::probe {

bool InAppCode(uintptr_t address)
{
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
    const auto base = reinterpret_cast<uintptr_t>(activeApp);
    if (!base || address < base) return false;
    const auto offset = address - base;
    for (size_t index = 0; index < HM_TARGET_SEGMENT_COUNT; ++index) {
        const auto &segment = HM_TARGET_SEGMENTS[index];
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
extern "C" void GuestWaitLeave() {
    if (guestGateHeld) { guestGateHeld = false; pthread_mutex_unlock(&guestGate); }
}
extern "C" void GuestWaitEnter() {
    if (!guestGateHeld) { pthread_mutex_lock(&guestGate); guestGateHeld = true; }
}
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

bool DispatchDarwinTrap(int number, void *context)
{
#if defined(__aarch64__)
    HmProcess *proc = activeProcess ? activeProcess : g_activeProcess;
    if (number != SIGTRAP || !context) return false;
    auto &state = static_cast<ucontext_t *>(context)->uc_mcontext;
    const auto pc = static_cast<uintptr_t>(state.pc);
    const auto instruction = *reinterpret_cast<const uint32_t *>(pc);
    if (guestBegin && pc == guestBegin + 0xc76061cULL) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
            "cache+0xc76061c reached activeProbe=%{public}p proc=%{public}p instruction=0x%{public}x",
            activeProbe, proc, instruction);
    }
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
    const auto workersInstance = g_activeWorkers.load(std::memory_order_acquire);
    const bool globallyStopped = workersInstance && workersInstance->timedOut.load(std::memory_order_acquire);
    if ((guestStopping && guestStopping->load(std::memory_order_acquire)) || globallyStopped) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
            "DispatchDarwinTrap rejected by stop gate pc=0x%{public}llx global=%{public}d",
            (unsigned long long)pc, globallyStopped ? 1 : 0);
        cancelledByScheduler = true;
        return false;
    }
#if defined(HM_HAS_AOT_TARGET)
    if (instruction == 0xd43fffc0U && pc == guestBegin + 0x2eb19078ULL) {
        if (static_cast<int32_t>(state.regs[0]) < 1) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                "proc_pidinfo entry pid=%{public}d flavor=0x%{public}llx lr=cache+0x%{public}llx",
                static_cast<int>(state.regs[0]), (unsigned long long)state.regs[1],
                (unsigned long long)(hm_pac_strip_instruction(state.regs[30]) - guestBegin));
            uint64_t fp = state.regs[29] & 0x0000ffffffffffffULL;
            for (unsigned index = 0; index < 12 && fp && !(fp & 15); ++index) {
                uint64_t words[2] {};
                if (hm_guest_copy_in(activeGuest, fp, reinterpret_cast<uint8_t *>(words), sizeof(words))) break;
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                    "proc_pidinfo frame %{public}u=cache+0x%{public}llx", index,
                    (unsigned long long)(hm_pac_strip_instruction(words[1]) - guestBegin));
                if (words[0] <= fp) break;
                fp = words[0] & 0x0000ffffffffffffULL;
            }
        }
        state.pc += 4;
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    if (instruction == 0xd43fffc0U && pc == guestBegin + 0xc32c780ULL) {
        auto *handle = CreateCurrentProcessHandle();
        if (!handle) return false;
        state.regs[0] = reinterpret_cast<uintptr_t>(handle);
        state.pc = state.regs[30];
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    if (instruction == 0xd43fffc0U && pc == guestBegin + 0xc32c61cULL) {
        auto *identity = CreateCurrentProcessIdentity();
        if (!identity) return false;
        state.regs[0] = reinterpret_cast<uintptr_t>(identity);
        state.pc = state.regs[30];
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    if (instruction == 0xd43fffc0U && pc == guestBegin + 0x45059d38ULL) {
        PostInitialDisplayConnections(activeGuest);
        state.regs[30] = pc + 4;
        state.pc = guestBegin + 0x48009d90ULL;
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    if (instruction == 0xd43fffc0U && pc == guestBegin + 0x491407cULL) {
        state.pc = pc + 4;
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    if (instruction == 0xd43fffc0U && pc == guestBegin + 0x6d8d68ULL) {
        // UIApplication and the original App entry now exist. Start scene
        // delivery before the original continuous RunLoop begins.
        static bool loggedPostUiApplicationTrap = false;
        if (!loggedPostUiApplicationTrap) {
            loggedPostUiApplicationTrap = true;
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Scene gate: UIApplicationMain-post trap fired attempted=%{public}d appCode=%{public}d",
                sceneBootstrapAttempted ? 1 : 0, appCodeExecuted ? 1 : 0);
        }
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
    if (pc == guestBegin + 0xf99409cULL && instruction == 0xd4200000U) {
        LogBoardServicesAssertion(state.regs);
    }
    if ((instruction & 0xffe0001fU) == 0xd4400000U ||
        ((pc == guestBegin + 0xf8a1450ULL || pc == guestBegin + 0x44f3b5f4ULL) &&
            instruction == 0xd4200000U)) {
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
        static unsigned diagnosticStacks = 0;
        if (diagnosticStacks++ < 2) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                "diagnostic BRK pc=cache+0x%{public}llx lr=cache+0x%{public}llx x19=0x%{public}llx",
                (unsigned long long)(pc - guestBegin),
                (unsigned long long)(hm_pac_strip_instruction(state.regs[30]) - guestBegin),
                (unsigned long long)state.regs[19]);
            uint64_t words[4] {};
            hm_guest_copy_in(activeGuest, state.regs[19], reinterpret_cast<uint8_t *>(words), sizeof(words));
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                "diagnostic x19 words: 0x%{public}llx 0x%{public}llx 0x%{public}llx 0x%{public}llx",
                (unsigned long long)words[0], (unsigned long long)words[1],
                (unsigned long long)words[2], (unsigned long long)words[3]);
            char text[257] {};
            for (size_t index = 0; index < 256; ++index) {
                const char byte = reinterpret_cast<const char *>(state.regs[19] + 16)[index];
                text[index] = byte >= 32 && byte < 127 ? byte : 0;
                if (!text[index]) break;
            }
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                "diagnostic text: %{public}s", text);
            using ObjectClass = void *(*)(void *);
            using ClassName = const char *(*)(void *);
            const auto objectClass = reinterpret_cast<ObjectClass>(GuestObjcRuntimeSymbol("_object_getClass"));
            const auto className = reinterpret_cast<ClassName>(GuestObjcRuntimeSymbol("_class_getName"));
            for (size_t index = 20; index <= 25; ++index) {
                const auto object = reinterpret_cast<void *>(state.regs[index]);
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                    "diagnostic x%{public}zu=0x%{public}llx class=%{public}s", index,
                    (unsigned long long)state.regs[index],
                    object && objectClass && className ? className(objectClass(object)) : "<none>");
            }
            uint64_t fp = state.regs[29] & 0x0000ffffffffffffULL;
            for (unsigned index = 0; index < 16 && fp && !(fp & 15); ++index) {
                uint64_t frame[2] {};
                std::memcpy(frame, reinterpret_cast<const void *>(fp), sizeof(frame));
                const auto caller = hm_pac_strip_instruction(frame[1]);
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                    "diagnostic frame %{public}u=cache+0x%{public}llx", index,
                    (unsigned long long)(caller - guestBegin));
                if (frame[0] <= fp) break;
                fp = frame[0] & 0x0000ffffffffffffULL;
            }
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
#if defined(HM_HAS_AOT_TARGET)
        if (!guestWorker && !inspectingUiSnapshot && appCodeExecuted &&
                g_establishedWindow.load(std::memory_order_acquire) &&
                g_guestTouchPending.load(std::memory_order_acquire)) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosTouch",
                "TSD trap: interrupting guest main thread for touch delivery pc=0x%{public}llx",
                (unsigned long long)state.pc);
            sceneResumePc = state.pc;
            state.pc = reinterpret_cast<uintptr_t>(&hm_scene_trampoline);
        }
#endif
        return true;
    }
    if (instruction == 0xd4360020) {
        // brk #0xb001: __os_unfair_lock_recursive_abort / corruption abort in libsystem_platform.
        // Recover from redundant lock aborts in interrupted guest threads by returning to caller.
        state.pc = state.regs[30];
        trapCount.fetch_add(1, std::memory_order_relaxed);
#if defined(HM_HAS_AOT_TARGET)
        if (!guestWorker && !inspectingUiSnapshot && appCodeExecuted &&
                g_establishedWindow.load(std::memory_order_acquire) &&
                g_guestTouchPending.load(std::memory_order_acquire)) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosTouch",
                "Lock trap: interrupting guest main thread for touch delivery pc=0x%{public}llx",
                (unsigned long long)state.pc);
            sceneResumePc = state.pc;
            state.pc = reinterpret_cast<uintptr_t>(&hm_scene_trampoline);
        }
#endif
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
    // first scene exists (or when a guest touch is pending), turn only an audited RunLoop's initial blocking wait
    // into a poll. A queued real message is still consumed; only an empty poll
    // becomes the safe scene-delivery boundary below.
    const bool touchPendingWait = g_guestTouchPending.load(std::memory_order_acquire);
    if (!guestWorker && (!sceneBootstrapAttempted || touchPendingWait) && activeGuest &&
            frame.number == -47 && (frame.arguments[1] & 3) == 2 &&
            !(frame.arguments[1] & 0x100) &&
            !std::memcmp(activeGuest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16)) {
        if (touchPendingWait) {
            frame.arguments[1] |= 0x100;
        } else {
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
    if (frame.number == 336 && static_cast<int32_t>(frame.arguments[1]) < 1) {
        static unsigned pathEntryLogs = 0;
        if (pathEntryLogs++ < 2) {
            uint64_t token[4] {};
            hm_guest_copy_in(activeGuest, state.sp, reinterpret_cast<uint8_t *>(token), sizeof(token));
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                "proc path entry pc=cache+0x%{public}llx lr=cache+0x%{public}llx words=0x%{public}llx 0x%{public}llx 0x%{public}llx 0x%{public}llx",
                (unsigned long long)(pc - guestBegin),
                (unsigned long long)(hm_pac_strip_instruction(state.regs[30]) - guestBegin),
                (unsigned long long)token[0], (unsigned long long)token[1],
                (unsigned long long)token[2], (unsigned long long)token[3]);
            uint64_t fp = state.regs[29] & 0x0000ffffffffffffULL;
            for (unsigned index = 0; index < 12 && fp && !(fp & 15); ++index) {
                uint64_t frameWords[2] {};
                if (hm_guest_copy_in(activeGuest, fp, reinterpret_cast<uint8_t *>(frameWords), sizeof(frameWords))) break;
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                    "proc path entry frame %{public}u=cache+0x%{public}llx", index,
                    (unsigned long long)(hm_pac_strip_instruction(frameWords[1]) - guestBegin));
                if (frameWords[0] <= fp) break;
                fp = frameWords[0] & 0x0000ffffffffffffULL;
            }
        }
    }
    const int dispatched = hm_darwin_dispatch(proc, &frame);
    {
        const int64_t n = frame.number;
        size_t bucket = 11;
        if (n == -47) bucket = 0;
        else if (n == 369 || n == 374 || n == 375) bucket = 1;
        else if (n == 368) bucket = 2;
        else if (n == -24 || n == -25 || n == -26 || n == -27) bucket = 3;
        else if (n == 360 || n == 361 || n == 366 || n == 367) bucket = 4;
        else if (n == 5 || n == 6 || n == 48 || n == 327 || n == 398) bucket = 5;
        else if (n == 202 || n == 651) bucket = 6;
        else if (n < -20 && n > -48) bucket = 7;
        else if (n == 197 || n == 340 || n == 80) bucket = 8;
        else if (n == 20 || n == 184 || n == 187 || n == 116) bucket = 9;
        else if (n == 63 || n == 464 || n == 466 || n == 78) bucket = 10;
        g_trapHistogram[bucket].fetch_add(1, std::memory_order_relaxed);
    }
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
    if (frame.number == -47 && (frame.arguments[4] >> 32) == 3405) {
        uint32_t auditReply[18] {};
        hm_guest_copy_in(activeGuest, frame.arguments[0], reinterpret_cast<uint8_t *>(auditReply), sizeof(auditReply));
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
            "task audit reply mach=0x%{public}llx bits=0x%{public}x ret=0x%{public}x count=0x%{public}x token=0x%{public}x 0x%{public}x 0x%{public}x 0x%{public}x 0x%{public}x 0x%{public}x 0x%{public}x 0x%{public}x",
            (unsigned long long)frame.result[0], auditReply[0], auditReply[8], auditReply[9],
            auditReply[10], auditReply[11], auditReply[12], auditReply[13], auditReply[14],
            auditReply[15], auditReply[16], auditReply[17]);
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
    if (frame.number == 336 && static_cast<int32_t>(frame.arguments[1]) < 1) {
        static unsigned pathTokenLogs = 0;
        if (pathTokenLogs++ < 2) {
            uint64_t token[4] {};
            hm_guest_copy_in(activeGuest, state.sp, reinterpret_cast<uint8_t *>(token), sizeof(token));
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                "proc path token lr=cache+0x%{public}llx words=0x%{public}llx 0x%{public}llx 0x%{public}llx 0x%{public}llx",
                (unsigned long long)(hm_pac_strip_instruction(state.regs[30]) - guestBegin),
                (unsigned long long)token[0], (unsigned long long)token[1],
                (unsigned long long)token[2], (unsigned long long)token[3]);
            uint64_t fp = state.regs[29] & 0x0000ffffffffffffULL;
            for (unsigned index = 0; index < 12 && fp && !(fp & 15); ++index) {
                uint64_t frameWords[2] {};
                if (hm_guest_copy_in(activeGuest, fp, reinterpret_cast<uint8_t *>(frameWords), sizeof(frameWords))) break;
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                    "proc path frame %{public}u=cache+0x%{public}llx", index,
                    (unsigned long long)(hm_pac_strip_instruction(frameWords[1]) - guestBegin));
                if (frameWords[0] <= fp) break;
                fp = frameWords[0] & 0x0000ffffffffffffULL;
            }
        }
    }
    if (frame.number == 478) {
        static unsigned pipeRoutineLogs = 0;
        if (pipeRoutineLogs++ < 4) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                "xpc_pipe_routine pc=cache+0x%{public}llx lr=cache+0x%{public}llx args=0x%{public}llx 0x%{public}llx 0x%{public}llx 0x%{public}llx result=0x%{public}llx",
                (unsigned long long)(pc - guestBegin),
                (unsigned long long)(hm_pac_strip_instruction(state.regs[30]) - guestBegin),
                (unsigned long long)frame.arguments[0], (unsigned long long)frame.arguments[1],
                (unsigned long long)frame.arguments[2], (unsigned long long)frame.arguments[3],
                (unsigned long long)frame.result[0]);
            uint64_t fp = state.regs[29] & 0x0000ffffffffffffULL;
            for (unsigned index = 0; index < 8 && fp && !(fp & 15); ++index) {
                uint64_t frameWords[2] {};
                if (hm_guest_copy_in(activeGuest, fp, reinterpret_cast<uint8_t *>(frameWords), sizeof(frameWords))) break;
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                    "xpc_pipe_routine frame %{public}u=cache+0x%{public}llx", index,
                    (unsigned long long)(hm_pac_strip_instruction(frameWords[1]) - guestBegin));
                if (frameWords[0] <= fp) break;
                fp = frameWords[0] & 0x0000ffffffffffffULL;
            }
        }
    }
    RecordTrap(pc, state.regs[30], frame, dispatched == 0, indirect);
    if (guestStopping && guestStopping->load(std::memory_order_acquire)) {
        cancelledByScheduler = true;
        return false;
    }
    if (stopUnknownSyscall && dispatched != 0 &&
        !(frame.number == 375 && frame.result[0] == 3)) {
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
    if (!guestWorker && !inspectingUiSnapshot && appCodeExecuted && uiSnapshot.window &&
            guestSurfaceGeometryChanged.exchange(false, std::memory_order_acq_rel)) {
        // Coalesce host resize notifications; mutate UIKit only when the
        // original guest main thread next reaches the audited scene boundary.
        sceneBootstrapAttempted = false;
        sceneRetryAfterNs = 0;
        uiSnapshot.retryCount = 0;
    }
    const bool swiftUIReady = g_swiftUIRedLayerReady.load(std::memory_order_acquire);
#if defined(HM_HAS_AOT_TARGET)
    if (!guestWorker && !inspectingUiSnapshot && appCodeExecuted && activeGuest &&
            !std::memcmp(activeGuest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16)) {
        if (!sceneBootstrapAttempted && idleMachReceive) {
            safeSceneIdle = SceneIdleStackMatches(state);
        } else if (swiftUIReady && uiSnapshot.retryCount < 5 && idleMachReceive) {
            safeSceneIdle = true;
        } else if (g_establishedWindow.load(std::memory_order_acquire) && g_guestTouchPending.load(std::memory_order_acquire)) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosTouch",
                "Syscall trap: interrupting guest main thread for touch delivery pc=0x%{public}llx",
                (unsigned long long)state.pc);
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
        const bool touchPending = g_guestTouchPending.load(std::memory_order_acquire);
        timespec now {};
        if (!touchPending && !swiftUIReady && sceneRetryAfterNs && (!clock_gettime(CLOCK_MONOTONIC, &now)) &&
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

} // namespace hm::probe
