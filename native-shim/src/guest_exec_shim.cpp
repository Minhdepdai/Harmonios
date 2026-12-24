#include "lite_runtime_shim.h"

#include <csignal>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <mutex>
#include <pthread.h>
#include <sys/mman.h>
#include <ucontext.h>
#include <unistd.h>

#if defined(__OHOS__) || defined(OHOS_PLATFORM)
#include <hilog/log.h>
#define HM_EXEC_LOGI(fmt, ...) \
    OH_LOG_Print(LOG_APP, LOG_INFO, 0xD004C11, "HarmoniosLiteExec", fmt, ##__VA_ARGS__)
#define HM_EXEC_LOGW(fmt, ...) \
    OH_LOG_Print(LOG_APP, LOG_WARN, 0xD004C11, "HarmoniosLiteExec", fmt, ##__VA_ARGS__)
#else
#define HM_EXEC_LOGI(fmt, ...) std::fprintf(stderr, "[HarmoniosLiteExec][I] " fmt "\n", ##__VA_ARGS__)
#define HM_EXEC_LOGW(fmt, ...) std::fprintf(stderr, "[HarmoniosLiteExec][W] " fmt "\n", ##__VA_ARGS__)
#endif

#ifndef MAP_FIXED_NOREPLACE
#define MAP_FIXED_NOREPLACE 0x100000
#endif

namespace {

struct HmLiteMachoSegment {
    uint64_t vm_address;
    uint64_t vm_size;
    uint64_t file_offset;
    uint64_t file_size;
    uint32_t protection;
    uint32_t _pad;
};

constexpr uint32_t kArm64Brk0x80 = 0xD4201000U;
constexpr uint64_t kArm64PstateCarry = (1ULL << 29);

}  // namespace

extern "C" {
__attribute__((weak)) int32_t hm_lite_handle_page_fault(uint64_t fault_addr) {
    (void)fault_addr;
    return -4;
}

__attribute__((weak)) int64_t hm_lite_dispatch_session_syscall(
    uint32_t sysno,
    const uint64_t* args,
    size_t argc) {
    (void)sysno;
    (void)args;
    (void)argc;
    return -78;  // -ENOSYS
}

__attribute__((weak)) int32_t hm_lite_prepare_macho_image(
    uint64_t handle,
    const char* binary_path,
    int64_t slide,
    void** out_prepared,
    uint64_t* out_entry_vm,
    uint64_t* out_header_vm,
    size_t* out_seg_count) {
    (void)handle;
    (void)binary_path;
    (void)slide;
    if (out_prepared) *out_prepared = nullptr;
    if (out_entry_vm) *out_entry_vm = 0;
    if (out_header_vm) *out_header_vm = 0;
    if (out_seg_count) *out_seg_count = 0;
    return -2;
}

__attribute__((weak)) int32_t hm_lite_prepared_macho_segment(
    const void* prepared,
    size_t index,
    HmLiteMachoSegment* out_seg,
    const uint8_t** out_bytes_ptr,
    size_t* out_bytes_len) {
    (void)prepared;
    (void)index;
    (void)out_seg;
    (void)out_bytes_ptr;
    (void)out_bytes_len;
    return -2;
}

__attribute__((weak)) void hm_lite_free_prepared_macho(void* prepared) {
    (void)prepared;
}

__attribute__((weak)) int32_t hm_lite_load_guest_image(
    uint64_t handle,
    const char* binary_path,
    uint64_t* out_entry_vm,
    uint64_t* out_mapped_span) {
    (void)handle;
    (void)binary_path;
    if (out_entry_vm) *out_entry_vm = 0;
    if (out_mapped_span) *out_mapped_span = 0;
    return -2;
}

#if defined(__aarch64__)
int64_t hm_lite_enter_guest(uint64_t entry, uint64_t stack, uint64_t header);
#else
int64_t hm_lite_enter_guest(uint64_t entry, uint64_t stack, uint64_t header) {
    (void)entry;
    (void)stack;
    (void)header;
    return -1;
}
#endif
}  // extern "C"

namespace {

struct sigaction g_prev_segv{};
struct sigaction g_prev_bus{};
struct sigaction g_prev_trap{};
std::once_flag g_fault_handler_once;

void forward_or_default(int sig, siginfo_t* info, void* ucontext, const struct sigaction& prev) {
    if ((prev.sa_flags & SA_SIGINFO) && prev.sa_sigaction) {
        prev.sa_sigaction(sig, info, ucontext);
        return;
    }
    if (prev.sa_handler != SIG_DFL && prev.sa_handler != SIG_IGN && prev.sa_handler != nullptr) {
        prev.sa_handler(sig);
        return;
    }
    std::signal(sig, SIG_DFL);
    std::raise(sig);
}

void guest_fault_signal_handler(int sig, siginfo_t* info, void* ucontext) {
    if (info && info->si_addr) {
        const uint64_t fault_addr = reinterpret_cast<uint64_t>(info->si_addr);
        if (hm_lite_handle_page_fault(fault_addr) == 0) {
            return;
        }
    }
    forward_or_default(sig, info, ucontext, (sig == SIGBUS) ? g_prev_bus : g_prev_segv);
}

void guest_trap_signal_handler(int sig, siginfo_t* info, void* raw_ucontext) {
#if defined(__aarch64__)
    if (raw_ucontext != nullptr) {
        auto* uc = static_cast<ucontext_t*>(raw_ucontext);
        const uint64_t pc = static_cast<uint64_t>(uc->uc_mcontext.pc);
        if (pc != 0 && (pc & 3ULL) == 0) {
            const uint32_t insn = *reinterpret_cast<const uint32_t*>(pc);
            if (insn == kArm64Brk0x80) {
                const int64_t raw_sysno = static_cast<int64_t>(uc->uc_mcontext.regs[16]);
                const uint32_t sysno = static_cast<uint32_t>(raw_sysno < 0 ? -raw_sysno : raw_sysno);
                uint64_t args[8]{};
                for (int i = 0; i < 8; ++i) {
                    args[i] = static_cast<uint64_t>(uc->uc_mcontext.regs[i]);
                }
                const int64_t ret = hm_lite_dispatch_session_syscall(sysno, args, 8);
                if (ret < 0) {
                    uc->uc_mcontext.regs[0] = static_cast<uint64_t>(-ret);
                    uc->uc_mcontext.pstate |= kArm64PstateCarry;
                } else {
                    uc->uc_mcontext.regs[0] = static_cast<uint64_t>(ret);
                    uc->uc_mcontext.pstate &= ~kArm64PstateCarry;
                }
                uc->uc_mcontext.pc = pc + 4;
                return;
            }
        }
    }
#endif
    forward_or_default(sig, info, raw_ucontext, g_prev_trap);
}

int to_posix_prot(uint32_t vm_prot) {
    int prot = 0;
    if (vm_prot & 1U) prot |= PROT_READ;
    if (vm_prot & 2U) prot |= PROT_WRITE;
    if (vm_prot & 4U) prot |= PROT_EXEC;
    return prot;
}

bool map_prepared_macho_segments(void* prepared, size_t seg_count) {
    const size_t host_page = static_cast<size_t>(sysconf(_SC_PAGESIZE));
    for (size_t i = 0; i < seg_count; ++i) {
        HmLiteMachoSegment seg{};
        const uint8_t* bytes = nullptr;
        size_t bytes_len = 0;
        if (hm_lite_prepared_macho_segment(prepared, i, &seg, &bytes, &bytes_len) != 0) {
            return false;
        }
        const uint64_t aligned_addr = seg.vm_address & ~(static_cast<uint64_t>(host_page) - 1ULL);
        const uint64_t addr_bias = seg.vm_address - aligned_addr;
        const size_t map_len = static_cast<size_t>(
            ((seg.vm_size + addr_bias + host_page - 1ULL) / host_page) * host_page);

        void* mapped = mmap(
            reinterpret_cast<void*>(aligned_addr),
            map_len,
            PROT_READ | PROT_WRITE,
            MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED_NOREPLACE,
            -1,
            0);
        if (mapped == MAP_FAILED) {
            HM_EXEC_LOGW("MAP_FIXED_NOREPLACE failed at 0x%llx (len=%zu)",
                         static_cast<unsigned long long>(aligned_addr), map_len);
            return false;
        }

        if (seg.file_size > 0 && bytes != nullptr && seg.file_offset + seg.file_size <= bytes_len) {
            std::memcpy(
                reinterpret_cast<uint8_t*>(mapped) + addr_bias,
                bytes + seg.file_offset,
                static_cast<size_t>(seg.file_size));
        }

        const int final_prot = to_posix_prot(seg.protection);
        if ((final_prot & PROT_EXEC) != 0) {
            __builtin___clear_cache(
                reinterpret_cast<char*>(mapped),
                reinterpret_cast<char*>(mapped) + map_len);
        }
        if (mprotect(mapped, map_len, final_prot) != 0) {
            HM_EXEC_LOGW("mprotect(0x%llx, prot=%d) failed",
                         static_cast<unsigned long long>(aligned_addr), final_prot);
            return false;
        }
    }
    return true;
}

struct GuestLaunchArgs {
    uint64_t handle;
    uint64_t entry_vm;
    uint64_t header_vm;
};

void* guest_thread_main(void* raw_arg) {
    auto* args = static_cast<GuestLaunchArgs*>(raw_arg);
    const uint64_t entry = args->entry_vm;
    const uint64_t header = args->header_vm;
    delete args;

    harmonios_lite::apply_thread_qos(harmonios_lite::ThreadRole::Ui);

    constexpr size_t kGuestStackBytes = 8 * 1024 * 1024;
    void* stack_mem = mmap(
        nullptr,
        kGuestStackBytes,
        PROT_READ | PROT_WRITE,
        MAP_PRIVATE | MAP_ANONYMOUS,
        -1,
        0);
    if (stack_mem == MAP_FAILED) {
        HM_EXEC_LOGW("Failed to allocate guest stack (%zu bytes)", kGuestStackBytes);
        return nullptr;
    }

    const uint64_t stack_top = (reinterpret_cast<uint64_t>(stack_mem) + kGuestStackBytes) & ~0xFULL;
    HM_EXEC_LOGI("Entering guest entry=0x%llx stack=0x%llx header=0x%llx",
                 static_cast<unsigned long long>(entry),
                 static_cast<unsigned long long>(stack_top),
                 static_cast<unsigned long long>(header));

    const int64_t exit_code = hm_lite_enter_guest(entry, stack_top, header);
    HM_EXEC_LOGI("Guest returned exit_code=%lld", static_cast<long long>(exit_code));
    munmap(stack_mem, kGuestStackBytes);
    return nullptr;
}

}  // namespace

extern "C" {

int32_t hm_lite_install_fault_handler(void) {
    int32_t rc = 0;
    std::call_once(g_fault_handler_once, [&]() {
        struct sigaction sa{};
        sigemptyset(&sa.sa_mask);
        sa.sa_sigaction = guest_fault_signal_handler;
        sa.sa_flags = SA_SIGINFO | SA_RESTART;
        if (sigaction(SIGSEGV, &sa, &g_prev_segv) != 0) {
            rc = -1;
            return;
        }
        if (sigaction(SIGBUS, &sa, &g_prev_bus) != 0) {
            rc = -1;
            return;
        }
        struct sigaction trap_sa{};
        sigemptyset(&trap_sa.sa_mask);
        trap_sa.sa_sigaction = guest_trap_signal_handler;
        trap_sa.sa_flags = SA_SIGINFO | SA_RESTART;
        if (sigaction(SIGTRAP, &trap_sa, &g_prev_trap) != 0) {
            rc = -1;
            return;
        }
        HM_EXEC_LOGI("Installed SIGSEGV/SIGBUS pager + SIGTRAP (brk #0x80) syscall handlers");
    });
    return rc;
}

int32_t hm_lite_exec_guest_thread(uint64_t handle, const char* binary_path) {
    if (handle == 0 || !binary_path || binary_path[0] == '\0') {
        return -1;
    }
    if (hm_lite_install_fault_handler() != 0) {
        return -2;
    }

    void* prepared = nullptr;
    uint64_t entry_vm = 0;
    uint64_t header_vm = 0;
    size_t seg_count = 0;
    const int64_t slide_candidates[] = {0, 0x10000000LL, 0x20000000LL, 0x40000000LL};
    bool mapped_ok = false;
    int32_t last_rc = -3;

    for (int64_t slide : slide_candidates) {
        prepared = nullptr;
        entry_vm = 0;
        header_vm = 0;
        seg_count = 0;
        const int32_t prep_rc = hm_lite_prepare_macho_image(
            handle, binary_path, slide, &prepared, &entry_vm, &header_vm, &seg_count);
        if (prep_rc != 0 || !prepared || entry_vm == 0) {
            last_rc = prep_rc != 0 ? prep_rc : -3;
            if (prepared) hm_lite_free_prepared_macho(prepared);
            break;
        }
        mapped_ok = map_prepared_macho_segments(prepared, seg_count);
        hm_lite_free_prepared_macho(prepared);
        if (mapped_ok) {
            HM_EXEC_LOGI("Mapped Mach-O binary=%s slide=0x%llx entry=0x%llx header=0x%llx segs=%zu",
                         binary_path,
                         static_cast<unsigned long long>(slide),
                         static_cast<unsigned long long>(entry_vm),
                         static_cast<unsigned long long>(header_vm),
                         seg_count);
            break;
        }
        last_rc = -5;
    }

    if (!mapped_ok) {
        HM_EXEC_LOGW("hm_lite_exec_guest_thread failed binary=%s rc=%d", binary_path, last_rc);
        return last_rc;
    }

    auto* launch = new GuestLaunchArgs{handle, entry_vm, header_vm};
    pthread_t tid{};
    if (pthread_create(&tid, nullptr, guest_thread_main, launch) != 0) {
        delete launch;
        return -4;
    }
    pthread_detach(tid);
    return 0;
}

}  // extern "C"
