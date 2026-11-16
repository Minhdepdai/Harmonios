#include "render_server.h"

namespace hm::probe {
uint64_t GuestObjcRuntimeSymbol(const char *name);
extern "C" uint32_t hm_process_bootstrap_port(HmProcess *process);
extern "C" uint32_t hm_process_port_rights(HmProcess *process, uint32_t name);
// One-time: write the local CoreAnimation render-server PORT NAME into the
// QuartzCore global that CARenderServerGetServerPort reads ([x23, #0x65c]).
// Witness evidence (device hilog) proved the global holds a port NAME, not a
// special-port index: CA passes it straight to mach_port_type (trap -76,
// name=x1) and takes the error branch on KERN_INVALID_NAME (0xf). On real iOS
// the name is a live render-server port inherited into the task's IPC space;
// here hm_process_core_animation_port creates/serves the local stub instead.
void EnsureRenderServerPort(const HmCacheImage *guest, HmProcess *proc) {
    auto &attempted=CurrentSession().renderServerAttempted;
    {
    auto &ensureCalls=CurrentSession().renderServerEnsureCalls;
        if (++ensureCalls == 1 || ensureCalls == 100 || ensureCalls == 10000) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "EnsureRenderServerPort call #%u page=0x%{public}llx",
                ensureCalls, (unsigned long long)CurrentSession().g_libxpcPage);
        }
    }
    if (attempted || !guest) return;
    attempted = true;
    // CARenderServerGetServerPort is a QuartzCore function (not in the ObjC
    // runtime symbol table), so resolve it by its cache offset from the base.
    const auto base = guestBegin ? guestBegin : CurrentSession().g_guestBegin;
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
            if (p128) CurrentSession().g_rsBootstrapSlot = p128;
            if (p200) CurrentSession().g_rsTaskPortSlot = p200;
            CurrentSession().g_libxpcPage = page;  // 0x1e016b000 region: task object + connection root
            break;
        }
    }
    // Decode the remaining gate addresses for call-time witnessing:
    //   CurrentSession().g_rsEarlyByte  = byte[0x1e7021000+140]  (1 -> return [0x1e3fd8000+0xAF8])
    //   CurrentSession().g_rsEarlyGlobal= [0x1e3fd8000+0xAF8]    (adrp x21 inside 0x1845c4c8c)
    //   CurrentSession().g_rs3544       = [0x1e7024000+3544]     (!= -1 -> log-and-continue side)
    //   CurrentSession().g_rsBssFlag    = byte[0x1e3fdb000+2416] (1 -> alternate branch)
    {
        const uint64_t earlyFn = base + (0x1845c4c8cULL - 0x180000000ULL);
        CurrentSession().g_rsLookUpFn = base + (0x1805c1458ULL - 0x180000000ULL); // bootstrap_look_up wrapper
        CurrentSession().g_libxpcInnerSend = base + (0x1805d4e8cULL - 0x180000000ULL); // inner send
        uint32_t insn = 0;
        if (hm_guest_copy_in(guest, fn + (0x1843ff224ULL - 0x1843ff1e0ULL),
                reinterpret_cast<uint8_t *>(&insn), 4) == 0 &&
            (insn & 0x9F000000u) == 0x90000000u && (insn & 0x1Fu) == 8u) {
            int64_t imm = static_cast<int64_t>((insn >> 5) & 0x7FFFF) << 2;
            imm |= (insn >> 29) & 0x3;
            if (imm & (1LL << 20)) imm -= (1LL << 21);
            CurrentSession().g_rsEarlyByte = ((fn + 0x44) & ~0xFFFULL) + (static_cast<uint64_t>(imm) << 12) + 140;
        }
        if (hm_guest_copy_in(guest, earlyFn + (0x1845c4cb4ULL - 0x1845c4c8cULL),
                reinterpret_cast<uint8_t *>(&insn), 4) == 0 &&
            (insn & 0x9F000000u) == 0x90000000u && (insn & 0x1Fu) == 21u) {
            int64_t imm = static_cast<int64_t>((insn >> 5) & 0x7FFFF) << 2;
            imm |= (insn >> 29) & 0x3;
            if (imm & (1LL << 20)) imm -= (1LL << 21);
            CurrentSession().g_rsEarlyGlobal = ((earlyFn + 0x28) & ~0xFFFULL) + (static_cast<uint64_t>(imm) << 12) + 2808;
        }
        if (hm_guest_copy_in(guest, fn + (0x1843ff308ULL - 0x1843ff1e0ULL),
                reinterpret_cast<uint8_t *>(&insn), 4) == 0 &&
            (insn & 0x9F000000u) == 0x90000000u && (insn & 0x1Fu) == 8u) {
            int64_t imm = static_cast<int64_t>((insn >> 5) & 0x7FFFF) << 2;
            imm |= (insn >> 29) & 0x3;
            if (imm & (1LL << 20)) imm -= (1LL << 21);
            CurrentSession().g_rs3544 = ((fn + 0x128) & ~0xFFFULL) + (static_cast<uint64_t>(imm) << 12) + 3544;
        }
        if (hm_guest_copy_in(guest, fn + (0x1843ff318ULL - 0x1843ff1e0ULL),
                reinterpret_cast<uint8_t *>(&insn), 4) == 0 &&
            (insn & 0x9F000000u) == 0x90000000u && (insn & 0x1Fu) == 8u) {
            int64_t imm = static_cast<int64_t>((insn >> 5) & 0x7FFFF) << 2;
            imm |= (insn >> 29) & 0x3;
            if (imm & (1LL << 20)) imm -= (1LL << 21);
            CurrentSession().g_rsBssFlag = ((fn + 0x138) & ~0xFFFULL) + (static_cast<uint64_t>(imm) << 12) + 2416;
        }
        uint8_t b = 0; uint32_t w = 0;
        hm_guest_copy_in(guest, CurrentSession().g_rsEarlyByte, &b, 1);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "RS gates: earlyByte@0x%{public}llx=%{public}u earlyGlobal@0x%{public}llx g3544@0x%{public}llx bssFlag@0x%{public}llx",
            (unsigned long long)CurrentSession().g_rsEarlyByte, b,
            (unsigned long long)CurrentSession().g_rsEarlyGlobal, (unsigned long long)CurrentSession().g_rs3544,
            (unsigned long long)CurrentSession().g_rsBssFlag);
        (void)w;
    }
    // Token write witness: poll the libxpc connection send field [conn+24]
    // and log the trap index whenever it changes. This locates the libxpc
    // init moment that writes the XNU-style token (low half constant 0x5260,
    // high half varies per run; not one of our 0xNN03 names, not a fileport).
    if (CurrentSession().g_libxpcPage) {
    auto &watchTraps=CurrentSession().renderWatchTraps;
    auto &lastToken=CurrentSession().renderLastToken;
    auto &watchInit=CurrentSession().renderWatchInit;
        watchTraps++;
        const bool dense = watchTraps < 4096;  // writes happen early; poll densely first
        if ((dense && watchTraps % 32 == 0) || watchTraps % 4096 == 0) {
    auto &watchArmed=CurrentSession().renderWatchArmed;
            if (!watchArmed) {
                watchArmed = true;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "token watch alive: page=0x%{public}llx trap=%{public}llu",
                    (unsigned long long)CurrentSession().g_libxpcPage, (unsigned long long)watchTraps);
            }
            hm_cache_data_fault(guest, CurrentSession().g_libxpcPage + 120);
            uint64_t root = 0;
            if (hm_guest_copy_in(guest, CurrentSession().g_libxpcPage + 120,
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
    // reads *(u32*)CurrentSession().g_rsBootstrapSlot and requires a non-null, non-dead port name
    // before calling bootstrap_look_up("com.apple.CARenderServer"). Only fill an
    // empty/dead slot; never clobber a live value libxpc may have stored.
    if (CurrentSession().g_rsBootstrapSlot) {
        uint32_t current = 0;
        if (hm_guest_copy_in(guest, CurrentSession().g_rsBootstrapSlot,
                reinterpret_cast<uint8_t *>(&current), 4) == 0 &&
            (current == 0 || current == 0xffffffffu)) {
            const uint32_t bootstrap = proc ? hm_process_bootstrap_port(proc) : 0;
            if (bootstrap) {
                hm_guest_copy_out(guest, CurrentSession().g_rsBootstrapSlot,
                    reinterpret_cast<const uint8_t *>(&bootstrap), 4);
    auto &logged=CurrentSession().renderLoggedBootstrap;
                if (!logged) {
                    logged = true;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "RS bootstrap slot 0x%{public}llx filled with port 0x%{public}x",
                        (unsigned long long)CurrentSession().g_rsBootstrapSlot, bootstrap);
                }
            }
        }
    }
    if (CurrentSession().g_rsTaskPortSlot) {
        uint32_t current = 0;
        if (hm_guest_copy_in(guest, CurrentSession().g_rsTaskPortSlot,
                reinterpret_cast<uint8_t *>(&current), 4) == 0 &&
            (current == 0 || current == 0xffffffffu)) {
            const uint32_t taskSelf = 0x103;
            hm_guest_copy_out(guest, CurrentSession().g_rsTaskPortSlot,
                reinterpret_cast<const uint8_t *>(&taskSelf), 4);
    auto &loggedTask=CurrentSession().renderLoggedTask;
            if (!loggedTask) {
                loggedTask = true;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "RS task port slot 0x%{public}llx filled with mach_task_self (0x103)",
                    (unsigned long long)CurrentSession().g_rsTaskPortSlot);
            }
        }
    }
}

} // namespace hm::probe
