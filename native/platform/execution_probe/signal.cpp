#include "internal.h"
#if defined(__aarch64__)
#include <dlfcn.h>
#ifdef HM_HAS_AOT_TARGET
#include "target_image.h"
#include "scene.h"
#endif
#endif

namespace hm::probe {

namespace {
struct DarwinPasswd {
    const char *name;
    const char *password;
    uint32_t uid;
    uint32_t gid;
    int64_t change;
    const char *userClass;
    const char *gecos;
    const char *directory;
    const char *shell;
    int64_t expire;
};
static_assert(offsetof(DarwinPasswd, directory) == 0x30);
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
#if defined(__aarch64__)
    if (number == SIGTRAP && context && guestBegin) {
        const auto &state = static_cast<ucontext_t *>(context)->uc_mcontext;
        if (state.pc == guestBegin + 0xc76061cULL) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                "ProbeSignal cache+0xc76061c activeProbe=%{public}p guestBegin=0x%{public}llx",
                activeProbe, (unsigned long long)guestBegin);
        }
    }
#endif
#if defined(__aarch64__)
    // Worker threads that run guest code (e.g. CoreText layout) may not have set the
    // thread-local activeGuest; fall back to the global guest so fault recovery works
    // on every thread, not just the one that entered guest execution.
    if (!activeGuest && g_activeGuest) activeGuest = g_activeGuest;
#endif
    if ((number == SIGBUS || number == SIGSEGV) && activeProbe && activeGuest && info) {
        const auto savedErrno = errno;
        const bool loaded = hm_cache_data_fault(activeGuest, reinterpret_cast<uintptr_t>(info->si_addr));
        errno = savedErrno;
        if (loaded) {
            g_dataFaultPages.fetch_add(1, std::memory_order_relaxed);
            return;
        }
    }
    if (DispatchSwiftValueWitnessAddress(number, context)) return;
    if (AdaptSignedSwiftValueWitness(number, info, context)) return;
    if (AdaptUnsignedObjcPointer(number, context)) return;
#if defined(__aarch64__)
    if (number == SIGSEGV && context && activeGuest) {
        auto &state = static_cast<ucontext_t *>(context)->uc_mcontext;
        const auto gBase = guestBegin ? guestBegin : g_guestBegin;
        // libobjc class-cache loads follow PAC auths that were reduced
        // to nops. The address register holds a signed value whose low 32 bits are a
        // cache-relative offset. Resolve to guest memory, verify it is readable, then
        // execute the load (pc += 4) so control flow matches the original instruction.
        auto tryTaggedCacheLoad = [&](uint64_t taggedReg, unsigned dstReg, unsigned sizeBytes) -> bool {
            const uint64_t candidate = gBase + (taggedReg & 0xffffffffULL);
            uint32_t value = 0;
            if (hm_guest_copy_in(activeGuest, candidate, reinterpret_cast<uint8_t *>(&value), sizeBytes) != 0) {
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                    "Tagged cache load unresolved: pc=0x%{public}llx taggedReg=0x%{public}llx candidate=0x%{public}llx x0=0x%{public}llx x1=0x%{public}llx",
                    (unsigned long long)state.pc, (unsigned long long)taggedReg, (unsigned long long)candidate,
                    (unsigned long long)state.regs[0], (unsigned long long)state.regs[1]);
                return false;
            }
            state.regs[dstReg] = value;
            state.pc += 4;
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return true;
        };
        // Nil-tolerant ivar read: in the stripped-PAC environment the CoreText text
        // layout path messages nil objects and then reads an ivar from them. A load of
        // a byte/word from [x0] with x0==0 mirrors nil messaging (returns 0). Recover
        // by zeroing the destination and advancing, so text layout can continue.
        if (gBase && state.regs[0] == 0) {
            uint32_t insn = 0;
            if (hm_guest_copy_in(activeGuest, state.pc, reinterpret_cast<uint8_t *>(&insn), 4) == 0) {
                const unsigned rn = (insn >> 5) & 0x1f, rt = insn & 0x1f;
                const bool isNilLoad = rn == 0 &&
                    ((insn & 0xffc00000u) == 0x39400000u ||   // ldrb wRt,[x0,#imm]
                     (insn & 0xffc00000u) == 0xb9400000u ||   // ldr  wRt,[x0,#imm]
                     (insn & 0xffe00000u) == 0xf9400000u);    // ldr  xRt,[x0,#imm]
                if (isNilLoad) {
                    static unsigned nilLog = 0;
                    if (nilLog++ < 12) {
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                            "nil-ivar load off=0x%{public}llx insn=0x%{public}x rt=%{public}u",
                            (unsigned long long)(state.pc - gBase), insn, rt);
                    }
                    state.regs[rt] = 0;
                    state.pc += 4;
                    trapCount.fetch_add(1, std::memory_order_relaxed);
                    return;
                }
            }
        }
        if (gBase && (state.pc == gBase + 0x4082f0ULL || state.pc == gBase + 0x40830cULL)) {
            if (state.pc == gBase + 0x4082f0ULL) { if (tryTaggedCacheLoad(state.regs[9], 9, 4)) return; }
            else { if (tryTaggedCacheLoad(state.regs[8], 9, 4)) return; }
        }
        if (gBase && state.pc == gBase + 0xf8dc310ULL && state.regs[0] == 0 && info &&
            reinterpret_cast<uintptr_t>(info->si_addr) == 0x30) {
            static const DarwinPasswd mobile {
                "mobile", "*", 501, 501, 0, "", "Mobile User", "/var/mobile", "/bin/sh", 0,
            };
            state.regs[0] = reinterpret_cast<uintptr_t>(&mobile);
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return;
        }
        if (gBase && state.pc == gBase + 0x5b4584ULL && state.regs[1] == 0) {
            // libxpc reply handler block without reply dictionary (x1 == NULL).
            // Skip the invocation and jump straight to the function epilogue at 0x5b46d0.
            state.pc = gBase + 0x5b46d0ULL;
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return;
        }
        // ----------------------------------------------------------------------
        // Signal Fault Recovery Rules for ARM64e PAC / Tagged ISA
        // ----------------------------------------------------------------------
        // In PAC-stripped mode or on unhandled async callbacks, specific Darwin
        // framework epilogues / functions can fault on NULL object dereference
        // or unmapped side tables. Each pattern here recovers cleanly by jumping
        // to the documented function epilogue / return address.

        if (gBase && (state.pc == gBase + 0x41b35cULL || state.pc == gBase + 0x41b34cULL)) {
            // libobjc casal sideTable loop recovery -> jump to success path
            state.pc = gBase + 0x41b368ULL;
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return;
        }
        if (gBase && (state.pc == gBase + 0x405974ULL || state.pc == gBase + 0x4058dcULL || state.pc == gBase + 0x40527cULL || state.pc == gBase + 0x800083cULL || state.pc == gBase + 0x40f4a0ULL)) {
            // libobjc tagged isa / msgSend invalid pointer recovery -> return NULL to caller
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSignal",
                "objc retain/release/msgSend/getClass invalid pointer recovered pc=0x%{public}llx lr=0x%{public}llx",
                (unsigned long long)state.pc, (unsigned long long)state.regs[30]);
            state.regs[0] = 0;
            state.pc = state.regs[30];
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return;
        }
        if (gBase && state.regs[30] == gBase + 0x78d37c0ULL) {
            // ImageIO RawCamera plugin function pointer recovery -> return NULL
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSignal",
                "ImageIO RawCamera plugin function pointer recovered pc=0x%{public}llx lr=0x%{public}llx",
                (unsigned long long)state.pc, (unsigned long long)state.regs[30]);
            state.regs[0] = 0;
            state.pc = state.regs[30];
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return;
        }
        if (gBase && state.pc == gBase + 0x1f13cdf0ULL) {
            // UIKit view state/animation update nil object dereference -> jump to epilogue
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSignal",
                "UIKit view animation nil state recovered, jumped to epilogue pc=0x%{public}llx",
                (unsigned long long)state.pc);
            state.pc = gBase + 0x1f13d2c4ULL;
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return;
        }
        if (gBase && state.pc == gBase + 0x43ec808ULL) {
            // QuartzCore render_layer nil pointer dereference -> jump to function exit (returns 0)
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSignal",
                "QuartzCore render_layer nil dereference recovered, jumped to exit pc=0x%{public}llx",
                (unsigned long long)state.pc);
            state.pc = gBase + 0x43ec7c8ULL;
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return;
        }
    }
    if (number == SIGTRAP && context && activeGuest) {
        auto &state = static_cast<ucontext_t *>(context)->uc_mcontext;
        const auto gBase = guestBegin ? guestBegin : g_guestBegin;
        if (gBase && state.pc == gBase + 0x410328ULL) {
            if (!exceptionObservationActive) {
                exceptionObservationActive = true;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosException",
                    "_objc_exception_throw object=0x%{public}llx", (unsigned long long)state.regs[0]);
                ObserveSceneException(reinterpret_cast<void *>(state.regs[0]));
                exceptionObservationActive = false;
            }
            state.pc += 4;
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return;
        }
        const bool atAbort = gBase && state.pc == gBase + 0x7f78a08ULL;
        const char *executable = atAbort ? activeGuest->executable : nullptr;
        const char *filename = executable ? std::strrchr(executable, '/') : nullptr;
        const bool isSpringBoard = executable &&
            std::strcmp(filename ? filename + 1 : executable, "SpringBoard") == 0;
        if (atAbort && !isSpringBoard) {
            // abort() called: bypass recovers by returning to lr. A caller
            // whose lr already points at abort() re-enters the same trap
            // immediately, so a persistent assertion spins the guest main
            // thread here forever. This branch runs before the scheduler
            // stop gate below, which previously made the diagnostic timeout
            // unable to end the run: no report, permanent launch screen.
            // Honor the stop gate and cap repeated bypasses so the run ends
            // with recorded evidence instead.
            const bool stopping = guestStopping && guestStopping->load(std::memory_order_acquire);
            const unsigned bypasses = abortBypassCount.fetch_add(1, std::memory_order_relaxed) + 1;
            if (stopping || bypasses > 100) {
                cancelledByScheduler = cancelledByScheduler || stopping;
            } else {
                if (bypasses <= 3 || bypasses % 10000 == 0) {
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosSignal",
                        "abort() bypassed pc=0x%{public}llx lr=0x%{public}llx count=%{public}u",
                        (unsigned long long)state.pc, (unsigned long long)state.regs[30], bypasses);
                }
                if (bypasses <= 2) {
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                        "abort context: x0=0x%{public}llx x1=0x%{public}llx x2=0x%{public}llx x3=0x%{public}llx x4=0x%{public}llx x5=0x%{public}llx x6=0x%{public}llx x7=0x%{public}llx sp=0x%{public}llx",
                        (unsigned long long)state.regs[0], (unsigned long long)state.regs[1],
                        (unsigned long long)state.regs[2], (unsigned long long)state.regs[3],
                        (unsigned long long)state.regs[4], (unsigned long long)state.regs[5],
                        (unsigned long long)state.regs[6], (unsigned long long)state.regs[7],
                        (unsigned long long)state.sp);
                    uint64_t frame = state.regs[29];
                    const uint64_t gEnd = guestBegin ? guestEnd : g_guestEnd;
                    for (unsigned index = 0; index < 24 && frame && !(frame & 15); ++index) {
                        uint64_t record[2] {};
                        std::memcpy(record, reinterpret_cast<const void *>(frame), sizeof(record));
                        const uint64_t next = record[0];
                        const uint64_t returnAddress = record[1];
                        const bool inCache = gBase && returnAddress >= gBase && gEnd > returnAddress;
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                            "abort frame %{public}u = %{public}s+0x%{public}llx (raw 0x%{public}llx)",
                            index, inCache ? "cache" : "host",
                            (unsigned long long)(inCache ? returnAddress - gBase : returnAddress),
                            (unsigned long long)returnAddress);
                        if (next <= frame) break;
                        frame = next;
                    }
                    if (activeGuest) {
                        for (unsigned reg = 0; reg < 4; ++reg) {
                            char text[96] {};
                            bool printable = false;
                            for (size_t i = 0; i + 1 < sizeof(text); ++i) {
                                char byte = 0;
                                if (hm_guest_copy_in(activeGuest, state.regs[reg] + i,
                                        reinterpret_cast<uint8_t *>(&byte), 1) || !byte) break;
                                text[i] = byte;
                                printable = printable || (byte >= 32 && byte < 127);
                            }
                            if (printable) {
                                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                                    "abort string x%{public}u=\"%{public}s\"", reg, text);
                            }
                        }
                    }
                }
                // When lr aliases the brk site (tail-called abort or a stub
                // that never set lr), returning to lr re-executes the same
                // trap forever. Skip the brk instead so the thread advances.
                if (state.regs[30] == state.pc) state.pc += 4;
                else state.pc = state.regs[30];
                trapCount.fetch_add(1, std::memory_order_relaxed);
                return;
            }
            // Terminal: leave pc untouched and fall through to the standard
            // probe-fault handling so the run ends with recorded evidence.
        }
        if (gBase && (state.pc == gBase + 0x1a251610ULL || state.pc == gBase + 0x1a24c6ccULL)) {
            // Restore bypassed NOP at CTFontDescriptorCreateForUIType or CTFontCreateWithFontDescriptor
            state.pc += 4;
            trapCount.fetch_add(1, std::memory_order_relaxed);
            return;
        }
    }
#endif
    if (DispatchDarwinTrap(number, context)) {
        const uint64_t n = trapCount.load(std::memory_order_relaxed);
        if (n && n % 20000 == 0) {
            uintptr_t pc = 0, lr = 0;
            uint32_t insn = 0;
            if (context) {
                const auto &state = static_cast<ucontext_t *>(context)->uc_mcontext;
                pc = static_cast<uintptr_t>(state.pc);
                lr = state.regs[30];
                std::memcpy(&insn, reinterpret_cast<const void *>(pc), sizeof(insn));
            }
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                "trap storm marker #%llu pc=0x%{public}llx lr=0x%{public}llx insn=0x%{public}08x",
                (unsigned long long)n, (unsigned long long)pc, (unsigned long long)lr, insn);
        }
        return;
    }
    if (activeProbe) {
#if defined(__aarch64__)
        if (context && number != SIGTRAP) {
            // A non-trap fault whose pc is outside this probe's executable
            // ranges is not the probe's: workers on the same host thread
            // (e.g. metal2vulkan teardown) occasionally fault while a probe
            // context is live. Hijacking those would both kill the worker's
            // real diagnosis and misattribute the failure to the probe.
            const auto &state = static_cast<ucontext_t *>(context)->uc_mcontext;
            const auto pc = static_cast<uintptr_t>(state.pc);
            const bool inProbeCode = (guestBegin && pc >= guestBegin && pc <= guestEnd) ||
                (bootstrapBegin && pc >= bootstrapBegin && pc <= bootstrapEnd);
            if (!inProbeCode) {
                foreignFault = true;
                foreignFaultSignal = number;
                foreignFaultPc = pc;
                foreignFaultLr = state.regs[30];
                Dl_info image {};
                dladdr(reinterpret_cast<const void *>(pc), &image);
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                    "foreign fault suppressed: signo=%{public}d pc=0x%{public}llx lr=0x%{public}llx sp=0x%{public}llx fp=0x%{public}llx address=0x%{public}llx image=%{public}s symbol=%{public}s offset=0x%{public}llx",
                    number, (unsigned long long)pc, (unsigned long long)state.regs[30],
                    (unsigned long long)state.sp, (unsigned long long)state.regs[29],
                    (unsigned long long)(info ? reinterpret_cast<uintptr_t>(info->si_addr) : 0),
                    image.dli_fname ? image.dli_fname : "unknown",
                    image.dli_sname ? image.dli_sname : "unknown",
                    (unsigned long long)(pc - reinterpret_cast<uintptr_t>(image.dli_fbase)));
                pthread_attr_t threadAttributes;
                if (pthread_getattr_np(pthread_self(), &threadAttributes) == 0) {
                    void *stackAddress = nullptr;
                    size_t stackSize = 0;
                    if (pthread_attr_getstack(&threadAttributes, &stackAddress, &stackSize) == 0) {
                        OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                            "foreign fault pthread stack: address=0x%{public}llx size=0x%{public}llx",
                            (unsigned long long)stackAddress, (unsigned long long)stackSize);
                    }
                    pthread_attr_destroy(&threadAttributes);
                }
                stack_t signalStack {};
                if (sigaltstack(nullptr, &signalStack) == 0) {
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                        "foreign fault signal stack: address=0x%{public}llx size=0x%{public}llx flags=0x%{public}x",
                        (unsigned long long)signalStack.ss_sp, (unsigned long long)signalStack.ss_size,
                        signalStack.ss_flags);
                }
                siglongjmp(*activeProbe, 1);
            }
        }
#endif
        if (inspectingUiSnapshot) {
            uiSnapshot.signal = number;
            uiSnapshot.faultAddress = info ? reinterpret_cast<uintptr_t>(info->si_addr) : 0;
#if defined(__aarch64__)
            if (context) {
                const auto &state = static_cast<ucontext_t *>(context)->uc_mcontext;
                uint32_t insn = 0;
                if (activeGuest) hm_guest_copy_in(activeGuest, state.pc, reinterpret_cast<uint8_t *>(&insn), sizeof(insn));
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                    "ProbeSignal: signo=%{public}d, pc=0x%{public}llx, lr=0x%{public}llx, insn=0x%{public}08x",
                    number, (unsigned long long)state.pc, (unsigned long long)state.regs[30],
                    insn);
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
#if defined(HM_HAS_AOT_TARGET)
            const auto base = guestBegin ? guestBegin : g_guestBegin;
            if (base && state.pc == base + 0x27ce290cULL && activeGuest) {
                using ClassName = const char *(*)(const void *);
                const auto className = reinterpret_cast<ClassName>(hm_pac_sign_pointer(
                    GuestObjcRuntimeSymbol("_class_getName"), 0, 0));
                char actualName[96] {};
                if (className) {
                    const auto name = className(reinterpret_cast<const void *>(state.regs[27]));
                    for (size_t i = 0; name && i + 1 < sizeof(actualName); ++i) {
                        char byte = 0;
                        if (hm_guest_copy_in(activeGuest, reinterpret_cast<uint64_t>(name) + i,
                                reinterpret_cast<uint8_t *>(&byte), 1) || !byte) break;
                        actualName[i] = byte;
                    }
                }
                uint64_t floating[2] {};
                hm_guest_copy_in(activeGuest, state.regs[19] + 32,
                    reinterpret_cast<uint8_t *>(floating), sizeof(floating));
                double scaleOverride = 0, refreshRate = 0;
                std::memcpy(&scaleOverride, &floating[0], sizeof(scaleOverride));
                std::memcpy(&refreshRate, &floating[1], sizeof(refreshRate));
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                    "FBSDisplayMode class check: self=0x%{public}llx actual=0x%{public}llx name=%{public}s scaleOverride=%{public}f refreshRate=%{public}f bits=0x%{public}llx/0x%{public}llx",
                    (unsigned long long)state.regs[19], (unsigned long long)state.regs[27], actualName,
                    scaleOverride, refreshRate,
                    (unsigned long long)floating[0], (unsigned long long)floating[1]);
                uint64_t displays = 0, current = 0, main = 0, implementation = 0;
                hm_guest_copy_in(activeGuest, base + 0x670252f8ULL,
                    reinterpret_cast<uint8_t *>(&displays), sizeof(displays));
                hm_guest_copy_in(activeGuest, base + 0x67024c10ULL,
                    reinterpret_cast<uint8_t *>(&current), sizeof(current));
                hm_guest_copy_in(activeGuest, base + 0x67025308ULL,
                    reinterpret_cast<uint8_t *>(&main), sizeof(main));
                if (main) {
                    hm_guest_copy_in(activeGuest, main + 8,
                        reinterpret_cast<uint8_t *>(&implementation), sizeof(implementation));
                }
                uint64_t mode[40] {};
                if (implementation) {
                    hm_guest_copy_in(activeGuest, implementation,
                        reinterpret_cast<uint8_t *>(mode), sizeof(mode));
                }
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                    "CADisplay state: displays=0x%{public}llx current=0x%{public}llx main=0x%{public}llx impl=0x%{public}llx hash=0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx refresh=0x%{public}llx gamut=0x%{public}llx hdr=0x%{public}llx rotation=0x%{public}llx virtual=0x%{public}llx modes=0x%{public}llx/0x%{public}llx internal=0x%{public}llx",
                    displays, current, main, implementation,
                    mode[25], mode[26], mode[27], mode[28], mode[29], mode[30], mode[31], mode[32],
                    mode[33], mode[34], mode[35], mode[36], mode[37]);
                uint64_t node[10] {};
                if (mode[27]) {
                    hm_guest_copy_in(activeGuest, mode[27], reinterpret_cast<uint8_t *>(node), sizeof(node));
                }
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                    "CADisplay per-mode node: next=0x%{public}llx key=0x%{public}llx values=0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx",
                    node[0], node[1], node[2], node[3], node[4], node[5], node[6], node[7], node[8], node[9]);
                const auto logModeCandidate = [&](const char *label, uint64_t address) {
                    uint64_t words[16] {};
                    if (!address || hm_guest_copy_in(activeGuest, address,
                            reinterpret_cast<uint8_t *>(words), sizeof(words))) return;
                    const auto isa = words[0] & 0x0000fffffffffff8ULL;
                    char name[96] {};
                    if (className && isa >= base && isa < guestEnd) {
                        const auto value = className(reinterpret_cast<const void *>(isa));
                        for (size_t i = 0; value && i + 1 < sizeof(name); ++i) {
                            char byte = 0;
                            if (hm_guest_copy_in(activeGuest, reinterpret_cast<uint64_t>(value) + i,
                                    reinterpret_cast<uint8_t *>(&byte), 1) || !byte) break;
                            name[i] = byte;
                        }
                    }
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                        "Display mode candidate %{public}s: address=0x%{public}llx isa=0x%{public}llx name=%{public}s words=0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx",
                        label, (unsigned long long)address, (unsigned long long)isa, name,
                        (unsigned long long)words[1], (unsigned long long)words[2],
                        (unsigned long long)words[3], (unsigned long long)words[4],
                        (unsigned long long)words[5], (unsigned long long)words[6],
                        (unsigned long long)words[7], (unsigned long long)words[8]);
                    OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                        "Display mode candidate %{public}s tail: 0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx",
                        label, (unsigned long long)words[9], (unsigned long long)words[10],
                        (unsigned long long)words[11], (unsigned long long)words[12],
                        (unsigned long long)words[13], (unsigned long long)words[14],
                        (unsigned long long)words[15]);
                };
                logModeCandidate("self", state.regs[19]);
                uint64_t callerMode = 0, callerDisplay = 0, callerWords[40] {};
                hm_guest_copy_in(activeGuest, state.regs[29] - 8,
                    reinterpret_cast<uint8_t *>(&callerMode), sizeof(callerMode));
                logModeCandidate("callerMode", callerMode);
                if (callerMode) {
                    hm_guest_copy_in(activeGuest, callerMode + 8,
                        reinterpret_cast<uint8_t *>(&callerDisplay), sizeof(callerDisplay));
                }
                if (callerDisplay) {
                    hm_guest_copy_in(activeGuest, callerDisplay,
                        reinterpret_cast<uint8_t *>(callerWords), sizeof(callerWords));
                }
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosScene",
                    "Display mode source: display=0x%{public}llx mainImpl=0x%{public}llx refresh=0x%{public}llx gamut=0x%{public}llx hdr=0x%{public}llx rotation=0x%{public}llx virtual=0x%{public}llx modes=0x%{public}llx/0x%{public}llx hash=0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx/0x%{public}llx",
                    (unsigned long long)callerDisplay, (unsigned long long)implementation,
                    (unsigned long long)callerWords[30], (unsigned long long)callerWords[31],
                    (unsigned long long)callerWords[32], (unsigned long long)callerWords[33],
                    (unsigned long long)callerWords[34], (unsigned long long)callerWords[35],
                    (unsigned long long)callerWords[36], (unsigned long long)callerWords[25],
                    (unsigned long long)callerWords[26], (unsigned long long)callerWords[27],
                    (unsigned long long)callerWords[28], (unsigned long long)callerWords[29]);
            }
#endif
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
            if (activeGuest && state.pc == guestBegin + 0x2eb19194ULL) {
                uint64_t connection = 0, xpc = 0, handle = 0, handleConnection = 0, stateValue = 0;
                hm_guest_copy_in(activeGuest, guestBegin + 0x66f24e18ULL,
                    reinterpret_cast<uint8_t *>(&connection), sizeof(connection));
                if (connection) {
                    hm_guest_copy_in(activeGuest, connection + 0x18, reinterpret_cast<uint8_t *>(&xpc), sizeof(xpc));
                    hm_guest_copy_in(activeGuest, connection + 0x38, reinterpret_cast<uint8_t *>(&handle), sizeof(handle));
                    hm_guest_copy_in(activeGuest, connection + 0x40, reinterpret_cast<uint8_t *>(&handleConnection), sizeof(handleConnection));
                    hm_guest_copy_in(activeGuest, connection + 0x98, reinterpret_cast<uint8_t *>(&stateValue), sizeof(stateValue));
                }
                OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                    "RBS failure shared=0x%{public}llx connection=0x%{public}llx handle=0x%{public}llx handleConnection=0x%{public}llx state=0x%{public}llx",
                    (unsigned long long)connection, (unsigned long long)xpc, (unsigned long long)handle,
                    (unsigned long long)handleConnection, (unsigned long long)stateValue);
            }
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
    static thread_local bool inForwarding = false;
    if (inForwarding) return;
    inForwarding = true;
    for (size_t i = 0; i < signalCount; ++i) {
        if (signals[i] != number) continue;
        const auto &previous = previousActions[i];
#if defined(__aarch64__)
        if (context) {
            const auto &state = static_cast<ucontext_t *>(context)->uc_mcontext;
            uint32_t insn = 0;
            if (activeGuest) hm_guest_copy_in(activeGuest, state.pc, reinterpret_cast<uint8_t *>(&insn), sizeof(insn));
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosSignal",
                "ProbeSignal forwarding to previous: signo=%{public}d pc=0x%{public}llx lr=0x%{public}llx insn=0x%{public}08x activeProbe=%{public}p",
                number, (unsigned long long)state.pc, (unsigned long long)state.regs[30],
                insn, activeProbe);
        }
#endif
        if (previous.sa_handler == SIG_IGN) { inForwarding = false; return; }
        if (previous.sa_handler == SIG_DFL) {
            sigaction(number, &previous, nullptr);
            raise(number);
        } else if (previous.sa_flags & SA_SIGINFO) {
            previous.sa_sigaction(number, info, context);
        } else {
            previous.sa_handler(number);
        }
        inForwarding = false;
        return;
    }
    inForwarding = false;
}

} // namespace hm::probe
