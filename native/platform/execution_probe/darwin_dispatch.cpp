#include "internal.h"
#if defined(__aarch64__)
#ifdef HM_HAS_AOT_TARGET
#include "target_image.h"
#endif
#endif
#include "entry_prologue.h"
#include "mach_receive.h"
#include "render_server.h"
#include "ca_renderer_state.h"

namespace hm::probe {
namespace {
struct GuestTsdCache {
    const HmProcess *process = nullptr;
    uint64_t base = 0;
    bool valid = false;
};
thread_local GuestTsdCache guestTsdCache;

uint64_t GuestTsdBase(HmProcess *process)
{
    if (!guestTsdCache.valid || guestTsdCache.process != process) {
        guestTsdCache.process = process;
        guestTsdCache.base = hm_process_tsd_base(process);
        guestTsdCache.valid = true;
    }
    return guestTsdCache.base;
}
}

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
    if (!InAppCode(address) || CurrentSession().appCodeExecuted.exchange(true, std::memory_order_acq_rel)) return;
    uint64_t appEntryNs = 0;
    hm_guest_clock(nullptr, 0, &appEntryNs);
    CurrentSession().appEntryNs.store(appEntryNs, std::memory_order_release);
    CurrentSession().appCodeWitnessPc.store(address, std::memory_order_relaxed);
    CurrentSession().appCodeTrapCount.store(trapCount.load(std::memory_order_relaxed), std::memory_order_relaxed);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "Harmonios",
        "AppCode first executed at pc=0x%{public}llx (traps=%{public}llu)",
        (unsigned long long)address, (unsigned long long)CurrentSession().appCodeTrapCount.load(std::memory_order_relaxed));
#endif
}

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
    HmProcess *proc = activeProcess ? activeProcess : CurrentSession().g_activeProcess;
    if (number != SIGTRAP || !context) return false;
    auto &state = static_cast<ucontext_t *>(context)->uc_mcontext;
    const auto pc = static_cast<uintptr_t>(state.pc);
    // Event delivery and frame callbacks already own the guest main RunLoop.
    // A nested Apple wait must not become another bootstrap/touch trampoline.
    const bool sceneInjectionAllowed = !inspectingUiSnapshot &&
        !CurrentSession().sceneEventDispatching && !CurrentSession().scenePainting;
    const auto instruction = *reinterpret_cast<const uint32_t *>(pc);
    if (!activeProbe || !proc) {
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
            "DispatchDarwinTrap unhandled: activeProbe=%{public}p proc=%{public}p pc=0x%{public}llx insn=0x%{public}x",
            activeProbe, proc, (unsigned long long)pc, instruction);
        return false;
    }
    const auto gBegin = guestBegin ? guestBegin : CurrentSession().g_guestBegin;
    const auto gEnd = guestEnd ? guestEnd : CurrentSession().g_guestEnd;
    const bool inCache = gBegin && pc >= gBegin && (gEnd ? pc <= gEnd - 4 : true);
    const bool inBootstrap = bootstrapBegin && pc >= bootstrapBegin && pc <= bootstrapEnd - 4;
    const bool inApp = InAppCode(pc);
    if (!inCache && !inBootstrap && !inApp) {
        // A rewritten guest instruction (svc/tpidrro/pac -> brk) that neither
        // we nor any prior handler recognises must never trap-loop: the
        // kernel replays the same instruction forever and freezes the
        // thread. Record once per PC, then skip the instruction so the guest
        // keeps running (the skipped semantic surfaces as follow-up faults
        // instead of a silent hang).
        static thread_local uintptr_t lastLoopPc = 0;
        static thread_local unsigned loopCount = 0;
        if (lastLoopPc == pc) {
            if (++loopCount >= 2) {
                OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosSignal",
                    "Trap loop breaker: skipping unhandled brk pc=0x%{public}llx insn=0x%{public}x after %{public}u replays",
                    (unsigned long long)pc, instruction, loopCount);
                state.pc = pc + 4;
                return true;
            }
        } else {
            lastLoopPc = pc;
            loopCount = 1;
        }
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
            "DispatchDarwinTrap outside cache: pc=0x%{public}llx gBegin=0x%{public}llx gEnd=0x%{public}llx bBegin=0x%{public}llx bEnd=0x%{public}llx",
            (unsigned long long)pc, (unsigned long long)gBegin, (unsigned long long)gEnd,
            (unsigned long long)bootstrapBegin, (unsigned long long)bootstrapEnd);
        return false;
    }
    if (guestStopping && guestStopping->load(std::memory_order_acquire)) {
        // Same loop hazard as the outside-cache path: a rejected trap that
        // the caller cannot progress would replay forever.
        static thread_local uintptr_t lastStoppedPc = 0;
        static thread_local unsigned stoppedCount = 0;
        if (lastStoppedPc == pc && ++stoppedCount >= 2) {
            OH_LOG_Print(LOG_APP, LOG_ERROR, 0x484d, "HarmoniosSignal",
                "Trap loop breaker (guestStopping): skipping pc=0x%{public}llx",
                (unsigned long long)pc);
            state.pc = pc + 4;
            return true;
        }
        if (lastStoppedPc != pc) { lastStoppedPc = pc; stoppedCount = 1; }
        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
            "DispatchDarwinTrap rejected by guestStopping pc=0x%{public}llx",
            (unsigned long long)pc);
        cancelledByScheduler = true;
        return false;
    }
#if defined(HM_HAS_AOT_TARGET)
    // Three lifecycle boundaries share one packed instruction. Testing the
    // instruction once and then the guest offsets keeps the four byte compares
    // off the two hot paths that reach them twenty thousand times a second -
    // the TLS hook below and the dispatch that follows - where none of the three
    // can match, since they only ever fire once each at startup.
    if (instruction == 0xd43fffc0U) {
    if (pc == guestBegin + 0x491407cULL) {
        // UIApplicationMain is observed only: sharedApplication is still nil at
        // this early point, so scene creation belongs at CFRunLoopRun below.
        state.pc = pc + 4;
        trapCount.fetch_add(1, std::memory_order_relaxed);
        return true;
    }
    if (pc == guestBegin + 0x6d8d68ULL) {
        // UIApplication and the original App entry now exist. Start scene
        // delivery before the original continuous RunLoop begins.
        if (sceneInjectionAllowed && !sceneBootstrapAttempted && CurrentSession().appCodeExecuted && HM_TARGET_ENTRY_OFFSET != 16384) {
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
    if (pc == guestBegin + 0x2eaff690ULL) {
        // The packer replaces dispatch_main's initial NOP. This is a stable
        // lifecycle boundary: UIApplication exists, but the main queue has not
        // started its long-running service loop yet.
        if (sceneInjectionAllowed && !sceneBootstrapAttempted && CurrentSession().appCodeExecuted && HM_TARGET_ENTRY_OFFSET != 16384) {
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
                state.sp, state.regs, std::size(state.regs), HM_TARGET_ENTRY_ORIGINAL_WORD)) return false;
        CurrentSession().entryWitnessTrapCount.fetch_add(1, std::memory_order_relaxed);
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
    // TLS hot path: the storm rides `mrs xN, tpidrro_el0` hooks at tens of
    // thousands per second. Handle them before the gate guard and trace
    // record (no guest memory is touched: only the register context and the
    // per-thread TSD base). The touch-delivery injection semantics of the
    // legacy branch are preserved.
    if ((instruction & 0xfffffc1fU) == 0xd4294000U) {
        const auto gBegin = guestBegin ? guestBegin : CurrentSession().g_guestBegin;
        const auto gEnd = guestEnd ? guestEnd : CurrentSession().g_guestEnd;
        const bool inCache = gBegin && pc >= gBegin && (gEnd ? pc <= gEnd - 4 : true);
        const bool inBootstrap = bootstrapBegin && pc >= bootstrapBegin && pc <= bootstrapEnd - 4;
        const bool stopping = guestStopping && guestStopping->load(std::memory_order_acquire);
        if ((inCache || inBootstrap || InAppCode(pc)) && !stopping) {
            const auto reg = (instruction >> 5) & 31;
            if (reg != 31) state.regs[reg] = GuestTsdBase(proc);
            if (!CurrentSession().appCodeExecuted.load(std::memory_order_relaxed))
                MarkAppCodeExecuted(pc);
            state.pc = pc + 4;
            trapCount.fetch_add(1, std::memory_order_relaxed);
            auto &tlsSession = CurrentSession();
            const auto fastTraps = tlsSession.tlsFastTraps.fetch_add(1, std::memory_order_relaxed) + 1;
#if defined(HM_HAS_AOT_TARGET)
            if (!guestWorker && sceneInjectionAllowed && !CurrentSession().sceneEventSourceReady.load(std::memory_order_acquire) && CurrentSession().appCodeExecuted &&
                    CurrentSession().g_establishedWindow.load(std::memory_order_acquire) &&
                    CurrentSession().g_guestTouchPending.load(std::memory_order_acquire)) {
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosTouch",
                    "TSD trap: interrupting guest main thread for touch delivery pc=0x%{public}llx",
                    (unsigned long long)state.pc);
                sceneResumePc = state.pc;
                state.pc = reinterpret_cast<uintptr_t>(&hm_scene_trampoline);
            }
#endif
            // CARenderServerGetServerPort gate experiment (v2): write -1 to
            // [0x1e7024000+4016] at the FIRST fast trap (dyld stage, long
            // before CA init) so CA's display query takes the bootstrap
            // path. run44's probe-time write was too late (CA had already
            // cached the empty result).
            static bool gate4016Early = false;
            if (!gate4016Early && activeGuest && fastTraps == 1) {
                gate4016Early = true;
                const uint64_t neg1 = 0xFFFFFFFFFFFFFFFFULL;
                const int werr = hm_guest_copy_out(activeGuest,
                    gBegin + 0x67024000ULL + 4016,
                    reinterpret_cast<const uint8_t *>(&neg1), sizeof(neg1));
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                    "TSDGate4016 early-write err=%{public}d", werr);
            }
            // Rate-limited drain-caller probe: the dispatch/release functions
            // carry no frame pointers, so the caller chain is invisible to
            // the sampler. Every ~1M fast traps, scan 200 stack words above
            // sp for guest-cache return addresses; read the word before each
            // candidate (the call site) to prove it is a real return
            // address. The innermost candidates show the current dispatch;
            // the outermost ones should expose the loop driver.
            // Buffers are static: signal handlers run on the platform's
            // small (~28 KiB) alternate signal stack, so kilobyte locals
            // overflow it on nested faults (build11 boot regression).
            // Probes fire once per million traps; interleaved threads may
            // garble a line, which is acceptable for diagnostics.
            if (gBegin && (fastTraps & 0xFFFFFULL) == 0) {
                static char inner[768];
                static char outer[768];
                size_t usedIn = 0, usedOut = 0;
                const auto emit = [&](char *buf, size_t &used, size_t cap,
                                      unsigned long long offset, unsigned long long insn) {
                    used += (size_t)snprintf(buf + used, cap - used,
                        " 0x%llx/0x%llx", offset, insn);
                };
                uint64_t first[8], firstInsn[8];
                static uint64_t last[12], lastInsn[12];
                unsigned seen = 0;
                int ucFrameSlot = -1;
                for (int slot = 1; slot <= 800; ++slot) {
                    uint64_t word = 0;
                    std::memcpy(&word, reinterpret_cast<const void *>(state.sp + slot * 8), sizeof(word));
                    const uint64_t stripped = word & 0x0000FFFFFFFFFFFFULL;
                    if (stripped == gBegin + 0x132ae8bc0ULL) ucFrameSlot = slot;
                    if (stripped < gBegin || (gEnd && stripped > gEnd - 4)) continue;
                    uint32_t callInsn = 0;
                    // copy_in instead of memcpy: a stale stack value can
                    // point at a page the lazy pager has not loaded; the
                    // signal handler must not fault.
                    if (activeGuest)
                        hm_guest_copy_in(activeGuest, stripped - 4,
                            reinterpret_cast<uint8_t *>(&callInsn), sizeof(callInsn));
                    if (seen < 8) { first[seen] = stripped - gBegin; firstInsn[seen] = callInsn; }
                    last[seen % 12] = stripped - gBegin; lastInsn[seen % 12] = callInsn;
                    ++seen;
                }
                for (unsigned i = 0; i < 8 && i < seen; ++i)
                    emit(inner, usedIn, sizeof(inner), first[i], firstInsn[i]);
                const unsigned outBase = seen > 12 ? seen - 12 : 0;
                for (unsigned i = outBase; i < seen; ++i)
                    emit(outer, usedOut, sizeof(outer), last[i % 12], lastInsn[i % 12]);
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                    "TSDStack count=%{public}llu sp=0x%{public}llx inner=%{public}s outer=%{public}s",
                    (unsigned long long)fastTraps, (unsigned long long)state.sp,
                    usedIn ? inner : " none", usedOut ? outer : " none");
                // The dispatch loop constructs a class instance at
                // UIKitCore+0x18ba50c via the class global at cache rel
                // 0x606d05d8. Log its live value so repeated storms can be
                // compared and the class matched offline.
                if (activeGuest) {
                    uint64_t classPtr = 0;
                    if (!hm_guest_copy_in(activeGuest, gBegin + 0x606d05d8ULL,
                            reinterpret_cast<uint8_t *>(&classPtr), sizeof(classPtr)))
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                            "TSDClass raw=0x%{public}llx stripped=0x%{public}llx",
                            (unsigned long long)classPtr,
                            (unsigned long long)(classPtr & 0x0000FFFFFFFFFFFFULL));
                    // Dump the first 64 bytes of the class object so the
                    // isa/ro/name chain can be decoded offline without
                    // assuming runtime-specific layout offsets.
                    if (classPtr) {
                        static uint8_t classBytes[64];
                        if (!hm_guest_copy_in(activeGuest, classPtr, classBytes, sizeof(classBytes))) {
                            static char hex[200];
                            size_t used = 0;
                            for (size_t i = 0; i < sizeof(classBytes) && used < sizeof(hex) - 8; ++i)
                                used += (size_t)snprintf(hex + used, sizeof(hex) - used, "%02x", classBytes[i]);
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                                "TSDClassBytes %{public}s", hex);
                        }
                    }
                }
                // UC pump frame capture: when the UpdateCycle pump's own
                // return address (+0xbc0) is on the stack, the surrounding
                // slots hold its saved x19/x20 (activity-slot base and the
                // atomic field pointer). Chase those pointers to dump the
                // live activity chain.
                if (ucFrameSlot > 0 && activeGuest) {
                    static char regs[400];
                    size_t used = 0;
                    const uint64_t *slots = reinterpret_cast<const uint64_t *>(
                        reinterpret_cast<uintptr_t>(state.sp) + ucFrameSlot * 8);
                    for (int k = -6; k <= 2 && used < sizeof(regs) - 40; ++k) {
                        const int idx = ucFrameSlot + k;
                        if (idx < 1) continue;
                        uint64_t word = 0;
                        std::memcpy(&word, reinterpret_cast<const void *>(state.sp + idx * 8), sizeof(word));
                        used += (size_t)snprintf(regs + used, sizeof(regs) - used,
                            " [%+d]=0x%llx", k, (unsigned long long)(word & 0x0000FFFFFFFFFFFFULL));
                    }
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                        "TSDUCFrame slot=%{public}d %{public}s", ucFrameSlot, regs);
                    // Chase the saved registers: candidate pointers are the
                    // slot words; dump the pump object fields [p+0..p+80]
                    // (isa, atomic field, activity pair, counters) with
                    // memcpy — heap pages are resident in the guest address
                    // space, and copy_in cannot reach outside the cache
                    // mapping (build23 lesson).
                    for (int k = -6; k <= 2; ++k) {
                        const int idx = ucFrameSlot + k;
                        if (idx < 1) continue;
                        uint64_t word = 0;
                        std::memcpy(&word, reinterpret_cast<const void *>(state.sp + idx * 8), sizeof(word));
                        const uint64_t pointer = word & 0x0000FFFFFFFFFFFFULL;
                        // Guest heap addresses live around 0x60-0x70 GB <<
                        // ... actually ~0x600_0000_0000 (cache base ~0x605_xxxx_xxxx);
                        // the earlier [0x6_00000000,0x7_00000000) window was
                        // an order of magnitude too small.
                        if (pointer < 0x6000000000ULL || pointer > 0x7000000000ULL) continue;
                        static uint8_t fields[80];
                        std::memcpy(fields, reinterpret_cast<const void *>(pointer), sizeof(fields));
                        static char hex[200];
                        size_t used = 0;
                        for (size_t b = 0; b < sizeof(fields) && used < sizeof(hex) - 8; ++b)
                            used += (size_t)snprintf(hex + used, sizeof(hex) - used, "%02x", fields[b]);
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                            "TSDUCChain slot%+d p=0x%{public}llx %{public}s",
                            k, (unsigned long long)pointer, hex);
                        // The pending activity pair lives at [p+40..p+56]
                        // (ctx, fn) per UCb's ldur q0,[x19,#40]. The fn is a
                        // heap trampoline (NOT cache code) — dump its bytes
                        // directly by absolute address.
                        uint64_t pairFn = 0;
                        std::memcpy(&pairFn, fields + 48, sizeof(pairFn));
                        pairFn &= 0x0000FFFFFFFFFFFFULL;
                        if (pairFn >= 0x6000000000ULL && pairFn <= 0x7000000000ULL) {
                            static uint8_t fnBytes[96];
                            std::memcpy(fnBytes, reinterpret_cast<const void *>(pairFn), sizeof(fnBytes));
                            static char fnHex[240];
                            size_t fused = 0;
                            for (size_t b = 0; b < sizeof(fnBytes) && fused < sizeof(fnHex) - 8; ++b)
                                fused += (size_t)snprintf(fnHex + fused, sizeof(fnHex) - fused, "%02x", fnBytes[b]);
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                                "TSDUCWork fn=0x%{public}llx %{public}s",
                                (unsigned long long)pairFn, fnHex);
                        }
                    }
                }
                // Unconditionally dump the watched code windows at probe
                // time: these are fixed preferred addresses inside the
                // cache mapping (copy_in pages them in through the data
                // pager), so no stack-frame match is needed.
                if (activeGuest) {
                    static const struct { uint64_t at; const char *tag; } windows[] = {
                        {0x60799acULL, "UK1"},    // UIKitCore+0x181f9ac (layout cluster)
                        {0x607b3ccULL, "UK2"},    // UIKitCore+0x18213cc (time calc)
                        {0x611450cULL, "UK3"},    // UIKitCore+0x18ba50c (ctor)
                        {0x132ae9b7cULL, "UCn"},  // UC+0x9b7c continuation
                        {0x1380ba130ULL, "STB"},  // UC+0x9b58 stub (runtime-filled)
                    };
                    for (const auto &window : windows) {
                        static uint8_t winBytes[160];
                        if (!hm_guest_copy_in(activeGuest, gBegin + window.at,
                                winBytes, sizeof(winBytes))) {
                            static char hex[380];
                            size_t used = 0;
                            for (size_t b = 0; b < sizeof(winBytes) && used < sizeof(hex) - 8; ++b)
                                used += (size_t)snprintf(hex + used, sizeof(hex) - used, "%02x", winBytes[b]);
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                                "TSDWin %{public}s at=0x%{public}llx %{public}s",
                                window.tag, (unsigned long long)window.at, hex);
                        }
                    }
                    // UpdateCycle pump live state: the data page around the
                    // clock slot (cache rel 0x14e526000+1224) plus the pump
                    // registers (x19=activity slot base, x20=atomic field,
                    // x25=clock page).
                    static uint8_t ucPage[256];
                    if (!hm_guest_copy_in(activeGuest, gBegin + 0x14e526000ULL + 1024,
                            ucPage, sizeof(ucPage))) {
                        static char hex[600];
                        size_t used = 0;
                        for (size_t b = 0; b < sizeof(ucPage) && used < sizeof(hex) - 8; ++b)
                            used += (size_t)snprintf(hex + used, sizeof(hex) - used, "%02x", ucPage[b]);
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                            "TSDUCData x19=%{public}llx x20=%{public}llx x25=%{public}llx %{public}s",
                            (unsigned long long)state.regs[19], (unsigned long long)state.regs[20],
                            (unsigned long long)state.regs[25], hex);
                    }
                    // Re-verify the early -1 write at each probe (in case
                    // guest init rewrote the gate slot).
                    static bool gate4016Done = false;
                    if (gate4016Early && !gate4016Done && activeGuest &&
                            (fastTraps & 0xFFFFFULL) == 0) {
                        gate4016Done = true;
                        uint64_t cur = 0;
                        const uint64_t slot = gBegin + 0x67024000ULL + 4016;
                        hm_guest_copy_in(activeGuest, slot,
                            reinterpret_cast<uint8_t *>(&cur), sizeof(cur));
                        if (cur != 0xFFFFFFFFFFFFFFFFULL) {
                            const uint64_t neg1 = 0xFFFFFFFFFFFFFFFFULL;
                            hm_guest_copy_out(activeGuest, slot,
                                reinterpret_cast<const uint8_t *>(&neg1), sizeof(neg1));
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                                "TSDGate4016 re-written (was 0x%{public}llx)", (unsigned long long)cur);
                        } else {
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                                "TSDGate4016 still -1 at probe");
                        }
                    }
                    // Absolute-address windows (sub-cache regions are
                    // mapped at their preferred addresses without the main
                    // cache slide; try raw memcpy first, then copy_in).
                    // First, read the process's own maps once: the runtime
                    // may read its own maps, which reveals where the
                    // sub-cache regions (flag at 0xFFFFFC100) actually live.
                    static bool mapsLogged = false;
                    if (!mapsLogged && activeGuest) {
                        mapsLogged = true;
                        constexpr uint64_t flagAddr = 0xFFFFFC100ULL;
                        FILE *mf = fopen("/proc/self/maps", "r");
                        if (!mf) {
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                                "TSDMaps fopen-failed errno=%{public}d", errno);
                        } else {
                            static char line[512];
                            unsigned total = 0;
                            bool hitLogged = false;
                            unsigned long long nearestLo = 0, nearestHi = 0;
                            static char nearestLine[512] {};
                            while (fgets(line, sizeof(line), mf)) {
                                unsigned long long start = 0, end = 0;
                                if (sscanf(line, "%llx-%llx", &start, &end) != 2) continue;
                                ++total;
                                if (start <= flagAddr && flagAddr < end) {
                                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                                        "TSDMaps HIT %{public}s", line);
                                    hitLogged = true;
                                } else if (start < flagAddr && start > nearestLo) {
                                    nearestLo = start; nearestHi = end;
                                    snprintf(nearestLine, sizeof(nearestLine), "%s", line);
                                }
                            }
                            fclose(mf);
                            if (!hitLogged) {
                                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                                    "TSDMaps no-hit total=%{public}u nearest-below=%{public}llu-%{public}llu %{public}s",
                                    total, nearestLo, nearestHi, nearestLine);
                            }
                        }
                    }
                    if (activeGuest) {
                        static const struct { uint64_t at; const char *tag; } absWindows[] = {
                            {0xFFFFFC100ULL, "FLAG"},  // gate_helper global flag
                                                       // (maps HIT fffffc000-1000000000 r--p)
                        };
                        for (const auto &window : absWindows) {
                            static uint8_t absBytes[64];
                            static char absHex[160];
                            // The maps dump showed 0xFFFFFC000-0x1000000000
                            // mapped r--p anon in THIS process: the flag page
                            // is directly readable via raw memcpy (no guest
                            // translation involved).
                            const auto *raw = reinterpret_cast<const uint8_t *>(window.at);
                            for (size_t b = 0; b < sizeof(absBytes); ++b) absBytes[b] = raw[b];
                            size_t used = 0;
                            for (size_t b = 0; b < 32 && used < sizeof(absHex) - 8; ++b)
                                used += (size_t)snprintf(absHex + used, sizeof(absHex) - used, "%02x", absBytes[b]);
                            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                                "TSDAbs %{public}s at=0x%{public}llx raw=%{public}s",
                                window.tag, (unsigned long long)window.at, absHex);
                        }
                    }
                }
            }
            return true;
        }
    }
    // Provision the QuartzCore render-server port global (verified write): the
    // guest's mach_port_type gate then passes and CA connects to the local stub.
    // Keep this one-time probe and the dynamic-session gate off the frequent
    // TPIDRRO_EL0 trap path above.
    if (activeGuest) EnsureRenderServerPort(activeGuest, proc);
    DynamicGuestGateGuard dynamicGate;
    MarkAppCodeExecuted(pc);
    if (instruction == 0xd4360020) {
        // brk #0xb001: __os_unfair_lock_recursive_abort / corruption abort in libsystem_platform.
        // Recover from redundant lock aborts in interrupted guest threads by returning to caller.
        state.pc = state.regs[30];
        trapCount.fetch_add(1, std::memory_order_relaxed);
#if defined(HM_HAS_AOT_TARGET)
        if (!guestWorker && sceneInjectionAllowed && !CurrentSession().sceneEventSourceReady.load(std::memory_order_acquire) && CurrentSession().appCodeExecuted &&
                CurrentSession().g_establishedWindow.load(std::memory_order_acquire) &&
                CurrentSession().g_guestTouchPending.load(std::memory_order_acquire)) {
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
    // A Darwin syscall can change the current guest thread's TSD base. Force
    // the next TPIDRRO_EL0 hook to read the authoritative runtime value.
    guestTsdCache.valid = false;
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
    const bool touchPendingWait = CurrentSession().g_guestTouchPending.load(std::memory_order_acquire);
    if (!guestWorker && sceneInjectionAllowed &&
            (!sceneBootstrapAttempted || (touchPendingWait && !CurrentSession().sceneEventSourceReady.load(std::memory_order_acquire))) && activeGuest &&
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
#ifdef HM_CA_HOLD_EVENT_PROBE
    const bool auditTimer = !guestWorker && CurrentSession().persistentTouch;
    const bool auditReceive = activeGuest && frame.number == -47 && (frame.arguments[1] & 3) == 2 &&
        CurrentSession().scenePaints.load(std::memory_order_relaxed);
    const auto timerDeliveriesBefore = auditReceive ? hm_process_timer_delivery_count(proc) : 0;
#endif
    const int dispatched = hm_darwin_dispatch(proc, &frame);
#ifdef HM_CA_HOLD_EVENT_PROBE
    if (!guestWorker && (frame.number >= -95 && frame.number <= -91) &&
            CurrentSession().scenePaints.load(std::memory_order_relaxed)) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosHold",
            "hold mach timer op=%{public}lld port=0x%{public}llx a1=%{public}llu a2=%{public}llu ret=0x%{public}llx held=%{public}d",
            (long long)frame.number, (unsigned long long)frame.arguments[0],
            (unsigned long long)frame.arguments[1], (unsigned long long)frame.arguments[2],
            (unsigned long long)frame.result[0], int(auditTimer));
    }
    const bool timerDelivered = auditReceive && frame.result[0] == 0 &&
        hm_process_timer_delivery_count(proc) != timerDeliveriesBefore;
    if (auditReceive && (auditTimer || timerDelivered)) {
        static thread_local unsigned receiveAudits = 0;
        static thread_local void *timerProcess = nullptr;
        static thread_local uint32_t timerPort = 0, timerSet = 0;
        if (timerProcess != proc) {
            timerProcess = proc;
            timerPort = timerSet = 0;
        }
        const bool success = frame.result[0] == 0;
        if (success || receiveAudits++ < 64) {
            auto address = frame.arguments[0];
            if (frame.arguments[1] & (1ULL << 32)) {
                uint64_t vector[2] {};
                address = !hm_guest_copy_in(activeGuest, address, reinterpret_cast<uint8_t *>(vector), sizeof(vector))
                    ? (vector[1] ? vector[1] : vector[0]) : 0;
            }
            uint32_t header[6] {};
            const bool copied = success && address && !hm_guest_copy_in(activeGuest, address,
                reinterpret_cast<uint8_t *>(header), sizeof(header));
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosHold",
                "hold mach recv set=0x%{public}x ret=0x%{public}llx timeout=%{public}u copied=%{public}d port=0x%{public}x size=%{public}u id=0x%{public}x delta=%{public}d held=%{public}d worker=%{public}d",
                uint32_t(frame.arguments[5] >> 32), (unsigned long long)frame.result[0],
                uint32_t(frame.arguments[7]), int(copied), header[3], header[1], header[5],
                int(timerDelivered), int(auditTimer), int(guestWorker));
            const auto receive = uint32_t(frame.arguments[5] >> 32);
            if (auditTimer && timerDelivered && copied && header[1] == 48 && !header[5] && receive != header[3]) {
                timerPort = header[3];
                timerSet = receive;
            }
            if (auditTimer && timerPort && frame.result[0] == 0x10004003 && receive != timerSet) {
                const auto deadline = hm_darwin_debug_timer_deadline(proc, timerSet, timerPort);
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosHold",
                    "hold mach pending timer=0x%{public}x ownSet=0x%{public}x deadline=%{public}llu receive=0x%{public}x receiveDeadline=%{public}llu",
                    timerPort, timerSet, (unsigned long long)deadline,
                    receive, (unsigned long long)hm_darwin_debug_timer_deadline(proc, receive, timerPort));
                static thread_local unsigned stackAudits = 0;
                if (deadline && stackAudits < 3) {
                    const auto sample = ++stackAudits;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosHold",
                        "hold wait stack sample=%{public}u pc=0x%{public}llx lr=0x%{public}llx options=0x%{public}llx",
                        sample, (unsigned long long)pc, (unsigned long long)hm_pac_strip_instruction(state.regs[30]),
                        (unsigned long long)frame.arguments[1]);
                    constexpr uint64_t mask = 0x0000ffffffffffffULL;
                    uint64_t fp = state.regs[29] & mask;
                    for (unsigned i = 0; i < 24; ++i) {
                        uint64_t record[2] {};
                        if (!fp || (fp & 15) || hm_guest_copy_in(activeGuest, fp,
                                reinterpret_cast<uint8_t *>(record), sizeof(record))) break;
                        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosHold",
                            "hold wait frame sample=%{public}u index=%{public}u lr=0x%{public}llx",
                            sample, i, (unsigned long long)(hm_pac_strip_instruction(record[1]) & mask));
                        const auto next = hm_pac_strip_data(record[0]) & mask;
                        if (next <= fp) break;
                        fp = next;
                    }
                }
            }
        }
    }
    if (frame.number == 301 || frame.number == 302) {
        static thread_local unsigned mutexAuditCount = 0;
        if (mutexAuditCount++ < 16) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosHold",
                "psynch number=%{public}lld mutex=0x%{public}llx mgen=0x%{public}llx ugen=0x%{public}llx owner=0x%{public}llx flags=0x%{public}llx result=%{public}llu dispatched=%{public}d",
                (long long)frame.number, (unsigned long long)frame.arguments[0],
                (unsigned long long)frame.arguments[1], (unsigned long long)frame.arguments[2],
                (unsigned long long)frame.arguments[3], (unsigned long long)frame.arguments[4],
                (unsigned long long)frame.result[0], dispatched);
        }
    }
#endif
    if (frame.number == -11) {
        static thread_local unsigned purgeControlNotices = 0;
        if (purgeControlNotices < 4) {
            ++purgeControlNotices;
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosGuest",
                "Purge control reply: task=0x%{public}llx address=0x%{public}llx control=%{public}llu state=0x%{public}llx result=%{public}llu dispatched=%{public}d",
                (unsigned long long)frame.arguments[0], (unsigned long long)frame.arguments[1],
                (unsigned long long)frame.arguments[2], (unsigned long long)frame.arguments[3],
                (unsigned long long)frame.result[0], dispatched);
        }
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
    const bool dispatchingSceneEvent = !guestWorker && CurrentSession().sceneEventDispatching;
    if (guestStopping && !dispatchingSceneEvent && (frame.number == 374 || frame.number == 375 ||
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
        if (!guestWorker) CurrentSession().sceneRunloopWake.store(true, std::memory_order_release);
        lastIdleMachReceivePort = static_cast<uint32_t>(frame.number == -47 ? (frame.arguments[5] >> 32) : frame.arguments[4]);
        lastIdleTrapCount = trapCount.load(std::memory_order_relaxed);
        lastIdleGuestWorker = guestWorker;
        lastIdleAppCodeExecuted = CurrentSession().appCodeExecuted;
        if (!guestWorker && CurrentSession().appCodeExecuted && idleMachReceiveCount <= 5) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "RunLoop idle candidate: lr=0x%{public}llx fp=0x%{public}llx traps=%{public}llu",
                (unsigned long long)state.regs[30], (unsigned long long)state.regs[29],
                (unsigned long long)lastIdleTrapCount);
        }
    }
    bool safeSceneIdle = false;
    if (!guestWorker && sceneInjectionAllowed && !CurrentSession().sceneFrameObserverReady.load(std::memory_order_acquire) && CurrentSession().appCodeExecuted && uiSnapshot.window &&
            CurrentSession().guestSurfaceGeometryChanged.exchange(false, std::memory_order_acq_rel)) {
        // Coalesce host resize notifications; mutate UIKit only when the
        // original guest main thread next reaches the audited scene boundary.
        sceneBootstrapAttempted = false;
        sceneRetryAfterNs = 0;
        uiSnapshot.retryCount = 0;
    }
    const bool swiftUIReady = CurrentSession().g_swiftUIRedLayerReady.load(std::memory_order_acquire);
#if defined(HM_HAS_AOT_TARGET)
    if (!guestWorker && sceneInjectionAllowed && CurrentSession().appCodeExecuted && activeGuest &&
            !std::memcmp(activeGuest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16)) {
        if (!sceneBootstrapAttempted && idleMachReceive) {
            safeSceneIdle = SceneIdleStackMatches(state);
        } else if (swiftUIReady && uiSnapshot.retryCount < 5 && idleMachReceive &&
                !CurrentSession().renderer->layerTarget.frames.load(std::memory_order_acquire)) {
            safeSceneIdle = true;
        } else if (!CurrentSession().sceneEventSourceReady.load(std::memory_order_acquire) && CurrentSession().g_establishedWindow.load(std::memory_order_acquire) && CurrentSession().g_guestTouchPending.load(std::memory_order_acquire)) {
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
    if (!guestWorker && sceneInjectionAllowed && !sceneBootstrapAttempted && CurrentSession().appCodeExecuted && activeGuest &&
            frame.number == 368 && (frame.arguments[0] == 4 || frame.arguments[0] == 0x40 ||
                frame.arguments[0] == 0x100) && frame.result[0] == 0 &&
            !std::memcmp(activeGuest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16)) {
        safeSceneIdle = true;
    }
#endif
    if (safeSceneIdle) {
        const bool touchPending = CurrentSession().g_guestTouchPending.load(std::memory_order_acquire);
        timespec now {};
        if (!touchPending && !swiftUIReady && sceneRetryAfterNs && (!clock_gettime(CLOCK_MONOTONIC, &now)) &&
                uint64_t(now.tv_sec) * 1000000000ULL + now.tv_nsec < sceneRetryAfterNs) {
            state.pc = resumePc;
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return true;
        }
        CurrentSession().g_swiftUIRedLayerReady.store(false, std::memory_order_release);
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
        if (!guestWorker && !dispatchingSceneEvent && idleMachReceive && guestStopping) {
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
