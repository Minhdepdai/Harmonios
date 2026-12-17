#pragma once

#include "cpu_context.h"
#include <cstdint>

namespace hm::exec {

// Unified guest execution semantics shared between Harmonios AOT trap handlers
// and the ARM64 execution engine so PAC pointer stripping, guest TLS reads,
// and Darwin syscalls stay 100% consistent across mixed execution boundaries.
struct GuestExecutionSemantics {
    // Masks off ARM64e instruction/data PAC signature bits identically to
    // Harmonios's existing AOT runtime (hm_pac_strip_instruction / hm_pac_strip_data).
    static uint64_t StripInstructionPac(uint64_t signedAddr) noexcept;
    static uint64_t StripDataPac(uint64_t signedAddr) noexcept;

    // Reads Darwin guest TLS (`mrs xD, tpidrro_el0`) matching Harmonios's AOT
    // rewrite (`0xd53bd060` -> guest `x18` TSD pointer). Note: `tpidr_el0` is
    // intentionally NOT aliased here.
    static uint64_t ReadGuestTpidrroEl0(const CpuContext &ctx) noexcept;

    // Optional hook for dispatching Darwin `svc #0x80` directly from the
    // interpreter into Harmonios's existing Darwin syscall dispatcher.
    using SyscallHook = bool (*)(CpuContext &ctx, void *sessionContext);
    static void SetSyscallHook(SyscallHook hook) noexcept;
    static bool DispatchDarwinSyscall(CpuContext &ctx, void *sessionContext) noexcept;
};

} // namespace hm::exec
