#include "internal.h"
#if defined(__aarch64__)
#ifdef HM_HAS_AOT_TARGET
#include "target_image.h"
#endif
#endif
#include "workers.h"

namespace hm::probe {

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
GuestWorkers::GuestWorkers(HmProcess *p, const HmCacheImage *c, const uint8_t *a) : process(p), cache(c), app(a) {}

bool GuestWorkers::Stop() {
        const bool first = !stopping.exchange(true, std::memory_order_acq_rel);
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene", "GuestWorkers::Stop() called! first=%{public}d", first ? 1 : 0);
        hm_process_stop_threads(process);
        return first;
    }

void GuestWorkers::Run(Worker &worker, uint64_t id) {
        AlternateSignalStack alternateSignalStack;
        worker.tid = pthread_self();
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
            const bool managerEvent = (applicationEstablished.load(std::memory_order_acquire)
#ifdef HM_HAS_AOT_TARGET
                || HM_TARGET_ENTRY_OFFSET == 16384
#endif
                ) &&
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
            worker.inGuest.store(true, std::memory_order_release);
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
            worker.inGuest.store(false, std::memory_order_release);
            activeProbe = nullptr;
            initialized = true;
            if (workerParked) {
                ++worker.parks;
                if (!eventUpcall) ++worker.rootParks;
                if (worker.workloop) hm_process_finish_workloop(process, worker.workloop);
                if (managerEvent) hm_process_finish_manager(process);
            } else {
                if (!g_establishedWindow.load(std::memory_order_relaxed)) {
                    uint32_t instruction = 0;
                    hm_guest_copy_in(cache, faultPc, reinterpret_cast<uint8_t *>(&instruction), sizeof(instruction));
                    char methodName[128] {};
                    const auto selectorAddress = hm_pac_strip_data(faultArguments[1]);
                    for (size_t index = 0; index + 1 < sizeof(methodName); ++index) {
                        if (hm_guest_copy_in(cache, selectorAddress + index,
                                reinterpret_cast<uint8_t *>(methodName + index), 1) || !methodName[index]) break;
                    }
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                        "Worker first stop: signal=%{public}d pc=0x%{public}llx offset=0x%{public}llx instruction=0x%{public}x activeProbe=%{public}p stopping=%{public}d selector=%{public}s",
                        caughtSignal, (unsigned long long)faultPc,
                        (unsigned long long)(faultPc - guestBegin), instruction, activeProbe,
                        stopping.load(std::memory_order_acquire) ? 1 : 0, methodName);
                    worker.primaryFault = Stop();
                }
                worker.pc = faultPc; worker.lr = faultLr; worker.address = faultAddress;
                worker.signal = caughtSignal; worker.syscall = lastSyscall;
                if (lastSyscall == 521 && activeGuest && faultArguments[4]) {
                    char abortReason[128] {};
                    for (size_t i = 0; i + 1 < sizeof(abortReason); ++i) {
                        char byte = 0;
                        if (hm_guest_copy_in(activeGuest, faultArguments[4] + i,
                                reinterpret_cast<uint8_t *>(&byte), 1) || !byte) break;
                        abortReason[i] = byte >= 32 && byte < 127 ? byte : '?';
                    }
                    OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosGuest",
                        "Workqueue abort_with_payload: reason='%{public}s' code=0x%{public}llx",
                        abortReason, (unsigned long long)faultArguments[1]);
                }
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
                OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosGuest",
                    "Workqueue exit: worker=%{public}llu first=%{public}d signal=%{public}d syscall=%{public}lld pc=0x%{public}llx lr=0x%{public}llx address=0x%{public}llx detail=%{public}s",
                    (unsigned long long)id, worker.primaryFault ? 1 : 0, worker.signal,
                    (long long)worker.syscall, (unsigned long long)worker.pc,
                    (unsigned long long)worker.lr, (unsigned long long)worker.address,
                    worker.diagnostics.c_str());
            }
            GuestWaitLeave();
        }
        if (attached) hm_process_detach_thread(process);
        guestWorker = false; guestStopping = nullptr; activeGuest = nullptr; activeProcess = nullptr;
    }

void GuestWorkers::RunDynamic() {
        AlternateSignalStack alternateSignalStack;
        dynamicTid = pthread_self();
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
            dynamicInGuest.store(true, std::memory_order_release);
            if (sigsetjmp(jump, 1) == 0) {
                activeProbe = &jump;
                // Let the creator and other native workers run while this guest
                // thread executes. Trap entry reacquires the same gate.
                GuestWaitLeave();
                hm_enter_guest_state(&start.state);
                dynamicDiagnostics = "dynamic-guest-state-entry-returned-unexpectedly";
            }
            dynamicInGuest.store(false, std::memory_order_release);
            GuestWaitEnter();
            activeProbe = nullptr;
            const bool normalExit = dynamicNormalExit;
            dynamicNormalExit = false;
            if (!normalExit && !stopping.load(std::memory_order_acquire)) {
                if (!g_establishedWindow.load(std::memory_order_relaxed)) {
                    dynamicPrimaryFault = Stop();
                }
                if (dynamicDiagnostics.empty()) {
                    std::ostringstream detail;
                    detail << "dynamic-guest-exit-fault signal=" << caughtSignal
                        << " syscall=" << lastSyscall << " pc=0x" << std::hex << faultPc;
                    dynamicDiagnostics = detail.str();
                }
                OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosGuest",
                    "Dynamic worker exit: slot=%{public}u first=%{public}d signal=%{public}d syscall=%{public}lld pc=0x%{public}llx",
                    slot, dynamicPrimaryFault ? 1 : 0, caughtSignal,
                    (long long)lastSyscall, (unsigned long long)faultPc);
            }
            hm_process_finish_dynamic_thread(process, slot);
            GuestWaitLeave();
        }
        activeProbe = nullptr;
        dynamicGuest = false; guestWorker = false; guestStopping = nullptr;
        activeGuest = nullptr; activeApp = nullptr; activeProcess = nullptr;
    }

bool GuestWorkers::Start() {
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
            if (!timerCondition.wait_for(lock, std::chrono::seconds(600),
                    [this] { return timerDone.load(std::memory_order_acquire); })) {
                timedOut.store(true, std::memory_order_release);
                Stop();
                // A guest trap storm can keep worker threads inside dispatched
                // traps forever, so Finish()'s joins never complete and the
                // diagnostic report is never written. Escalate: after a grace
                // period, deliver SIGTRAP to any worker still alive. Our signal
                // handler sees the stop gate and longjmps the worker out of its
                // guest context, letting the joins finish and the report land.
                lock.unlock();
                for (int grace = 0; grace < 100 && !timerDone.load(std::memory_order_acquire); ++grace)
                    std::this_thread::sleep_for(std::chrono::milliseconds(100));
                if (timerDone.load(std::memory_order_acquire)) return;
                bool escalated = false;
                for (auto &worker : workers) {
                    if (worker.tid && worker.host.joinable() &&
                            worker.inGuest.load(std::memory_order_acquire)) {
                        pthread_kill(worker.tid, SIGTRAP);
                        escalated = true;
                    }
                }
                if (dynamicTid && dynamicHost.joinable() &&
                        dynamicInGuest.load(std::memory_order_acquire)) {
                    pthread_kill(dynamicTid, SIGTRAP);
                    escalated = true;
                }
                if (g_mainGuestTid && g_mainInGuest.load(std::memory_order_acquire)) {
                    pthread_kill(g_mainGuestTid, SIGTRAP);
                    escalated = true;
                }
                if (escalated) {
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                        "Diagnostic watchdog escalated: delivered SIGTRAP to wedged guest workers");
                }
            }
        });
        return true;
    }

std::string GuestWorkers::Finish() {
        Stop();
        { std::lock_guard<std::mutex> lock(timerMutex); timerDone.store(true, std::memory_order_release); }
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
#endif

} // namespace hm::probe
