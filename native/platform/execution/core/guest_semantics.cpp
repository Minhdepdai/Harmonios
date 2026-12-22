#include "guest_semantics.h"

extern "C" {
uint64_t hm_rust_strip_instruction_pac(uint64_t signedAddr);
uint64_t hm_rust_strip_data_pac(uint64_t signedAddr);
void hm_rust_set_syscall_hook(void (*hook)(void *, void *));
bool hm_rust_dispatch_darwin_syscall(void *ctx, void *sessionContext);
}

namespace hm::exec {

uint64_t GuestExecutionSemantics::StripInstructionPac(uint64_t signedAddr) noexcept
{
    return hm_rust_strip_instruction_pac(signedAddr);
}

uint64_t GuestExecutionSemantics::StripDataPac(uint64_t signedAddr) noexcept
{
    return hm_rust_strip_data_pac(signedAddr);
}

uint64_t GuestExecutionSemantics::ReadGuestTpidrroEl0(const CpuContext &ctx) noexcept
{
    return ctx.x[18];
}

void GuestExecutionSemantics::SetSyscallHook(SyscallHook hook) noexcept
{
    hm_rust_set_syscall_hook(reinterpret_cast<void (*)(void *, void *)>(hook));
}

bool GuestExecutionSemantics::DispatchDarwinSyscall(CpuContext &ctx,
                                                    void *sessionContext) noexcept
{
    return hm_rust_dispatch_darwin_syscall(&ctx, sessionContext);
}

} // namespace hm::exec
