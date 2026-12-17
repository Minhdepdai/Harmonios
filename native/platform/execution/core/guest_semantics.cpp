#include "guest_semantics.h"
#include <atomic>

namespace hm::exec {

namespace {
// Harmonios canonical 48-bit user virtual address mask (matches existing
// `hm_pac_strip_instruction` / `hm_pac_strip_data` behavior for EL0 user VA).
constexpr uint64_t kUserVaMask = 0x0000ffffffffffffULL;

std::atomic<GuestExecutionSemantics::SyscallHook> gSyscallHook {nullptr};
} // namespace

uint64_t GuestExecutionSemantics::StripInstructionPac(uint64_t signedAddr) noexcept
{
    // Strip top 16-bit TBI/PAC tag for EL0 user addresses (bit 55 == 0).
    if ((signedAddr & (1ULL << 55)) == 0) {
        return signedAddr & kUserVaMask;
    }
    return signedAddr;
}

uint64_t GuestExecutionSemantics::StripDataPac(uint64_t signedAddr) noexcept
{
    if ((signedAddr & (1ULL << 55)) == 0) {
        return signedAddr & kUserVaMask;
    }
    return signedAddr;
}

uint64_t GuestExecutionSemantics::ReadGuestTpidrroEl0(const CpuContext &ctx) noexcept
{
    // Harmonios AOT rewrites `mrs xD, tpidrro_el0` (`0xd53b_d060`) to deliver
    // the guest TSD pointer held in x18 (leaving `tpidr_el0` untouched).
    return ctx.x[18];
}

void GuestExecutionSemantics::SetSyscallHook(SyscallHook hook) noexcept
{
    gSyscallHook.store(hook, std::memory_order_release);
}

bool GuestExecutionSemantics::DispatchDarwinSyscall(CpuContext &ctx,
                                                    void *sessionContext) noexcept
{
    const auto hook = gSyscallHook.load(std::memory_order_acquire);
    if (!hook) return false;
    return hook(ctx, sessionContext);
}

} // namespace hm::exec
