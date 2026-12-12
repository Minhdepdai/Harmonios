#include "internal.h"

namespace hm::probe {

extern "C" uint64_t hm_direct_dispatch(uint32_t number, uint64_t a0, uint64_t a1, uint64_t a2, uint64_t a3, uint64_t a4, uint64_t a5, uint64_t *out_r1)
{
    directCallCount.fetch_add(1, std::memory_order_relaxed);
    if (!activeProcess) return static_cast<uint64_t>(-1);
#if defined(__aarch64__)
    DynamicGuestGateGuard dynamicGate;
#endif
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
#if defined(__aarch64__)
    DynamicGuestGateGuard dynamicGate;
#endif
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

} // namespace hm::probe
