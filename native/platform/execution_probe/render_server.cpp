#include "render_server.h"
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
#include "target_image.h"
#endif

namespace hm::probe {
void LogRbsProcessIdentity();
uint64_t GuestObjcRuntimeSymbol(const char *name);
extern "C" uint32_t hm_process_bootstrap_port(HmProcess *process);
extern "C" uint32_t hm_process_port_rights(HmProcess *process, uint32_t name);
uint64_t g_rsBootstrapSlot = 0;  // *(u32*) here must be a live bootstrap port
uint64_t g_rsTaskPortSlot = 0;   // *(u32*) here must be mach_task_self (0x103)
uint64_t g_rsEarlyByte = 0;      // byte[0x1e7021000+140] gate
uint64_t g_rsEarlyGlobal = 0;    // [0x1e3fd8000+0xAF8] early-return global
uint64_t g_rs3544 = 0;           // [0x1e7024000+3544] side-path global
uint64_t g_rsBssFlag = 0;        // byte[0x1e3fdb000+2416] branch flag
uint64_t g_rsLookUpFn = 0;       // runtime addr of bootstrap_look_up wrapper
uint64_t g_libxpcPage = 0;       // runtime page of the 0x1e016b000 libxpc data region
uint64_t g_libxpcInnerSend = 0;  // runtime addr of 0x1805d4e8c inner send
// One-time: write the local CoreAnimation render-server PORT NAME into the
// QuartzCore global that CARenderServerGetServerPort reads ([x23, #0x65c]).
// Witness evidence (device hilog) proved the global holds a port NAME, not a
// special-port index: CA passes it straight to mach_port_type (trap -76,
// name=x1) and takes the error branch on KERN_INVALID_NAME (0xf). On real iOS
// the name is a live render-server port inherited into the task's IPC space;
// here hm_process_core_animation_port creates/serves the local stub instead.
uint64_t FindObjcMethodInTable(const HmCacheImage *guest, uint64_t methods,
    const char *expected, uint64_t expectedSelector)
{
    uint32_t header[2] {};
    if (hm_guest_copy_in(guest, methods, reinterpret_cast<uint8_t *>(header), sizeof(header))) return 0;
    const uint32_t count = header[1];
    const uint32_t entrySize = header[0] & 0xfffc;
    if (count > 4096 || (entrySize != 12 && entrySize != 24)) return 0;
    static uint64_t verifiedSelectorBase = 0;
    uint64_t selectorBase = verifiedSelectorBase;
    if (!selectorBase && (header[0] & 0x40000000U)) {
        uint64_t objcOptsOffset = 0;
        if (!hm_guest_copy_in(guest, reinterpret_cast<uintptr_t>(guest->base) + 0x1d0,
                reinterpret_cast<uint8_t *>(&objcOptsOffset), sizeof(objcOptsOffset)) && objcOptsOffset) {
            int64_t relativeOffset = 0;
            if (!hm_guest_copy_in(guest, reinterpret_cast<uintptr_t>(guest->base) + objcOptsOffset + 0x28,
                    reinterpret_cast<uint8_t *>(&relativeOffset), sizeof(relativeOffset))) {
                selectorBase = reinterpret_cast<uintptr_t>(guest->base) + objcOptsOffset + relativeOffset;
            }
        }
    }
    for (uint32_t i = 0; i < count; ++i) {
        const auto entry = methods + 8 + i * entrySize;
        uint64_t name = 0, implementation = 0;
        if (header[0] & 0x80000000U) {
            int32_t offsets[3] {};
            if (hm_guest_copy_in(guest, entry, reinterpret_cast<uint8_t *>(offsets), sizeof(offsets))) continue;
            name = selectorBase ? selectorBase + offsets[0] : entry + offsets[0];
            implementation = entry + 8 + offsets[2];
            if (!selectorBase && (header[0] & 0x40000000U)) {
                uint64_t indirect = 0;
                if (!hm_guest_copy_in(guest, name, reinterpret_cast<uint8_t *>(&indirect), sizeof(indirect)) && indirect)
                    name = indirect;
            }
        } else {
            uint64_t fields[3] {};
            if (hm_guest_copy_in(guest, entry, reinterpret_cast<uint8_t *>(fields), sizeof(fields))) continue;
            name = fields[0];
            implementation = fields[2];
        }
        if (name) hm_cache_data_fault(guest, name);
        char actual[128] {};
        for (size_t j = 0; j + 1 < sizeof(actual); ++j) {
            char byte = 0;
            if (!name || hm_guest_copy_in(guest, name + j, reinterpret_cast<uint8_t *>(&byte), 1)) {
                actual[0] = 0;
                break;
            }
            if (!byte) break;
            actual[j] = byte;
        }
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "FBDisplayManager method %{public}u: name=0x%{public}llx imp=0x%{public}llx text=%{public}s",
            i, (unsigned long long)name, (unsigned long long)implementation, actual);
        if (std::strcmp(actual, expected) == 0) return implementation;
    }
    if (expectedSelector && (header[0] & 0x80000000U) && count > 1 && count <= 32) {
        for (uint32_t candidate = 0; candidate < count; ++candidate) {
            int32_t selectorOffset = 0;
            const auto candidateEntry = methods + 8 + candidate * entrySize;
            if (hm_guest_copy_in(guest, candidateEntry,
                    reinterpret_cast<uint8_t *>(&selectorOffset), sizeof(selectorOffset))) continue;
            const auto base = expectedSelector - selectorOffset;
            unsigned matches = 0;
            uint64_t matchedImplementation = 0;
            for (uint32_t i = 0; i < count; ++i) {
                const auto entry = methods + 8 + i * entrySize;
                int32_t offsets[3] {};
                if (hm_guest_copy_in(guest, entry, reinterpret_cast<uint8_t *>(offsets), sizeof(offsets))) continue;
                const auto name = base + offsets[0];
                hm_cache_data_fault(guest, name);
                char actual[128] {};
                for (size_t j = 0; j + 1 < sizeof(actual); ++j) {
                    char byte = 0;
                    if (!name || hm_guest_copy_in(guest, name + j,
                            reinterpret_cast<uint8_t *>(&byte), 1)) {
                        actual[0] = 0;
                        break;
                    }
                    if (!byte) break;
                    actual[j] = byte;
                }
                if (std::strcmp(actual, expected) == 0) {
                    ++matches;
                    matchedImplementation = entry + 8 + offsets[2];
                }
            }
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "FBDisplayManager selector base candidate %{public}u: base=0x%{public}llx matches=%{public}u",
                candidate, (unsigned long long)base, matches);
            if (matches == 1) {
                verifiedSelectorBase = base;
                return matchedImplementation;
            }
        }
    }
    return 0;
}

uint64_t FindObjcMethod(const HmCacheImage *guest, uint64_t isa, const char *expected,
    uint64_t expectedSelector)
{
    uint64_t data = 0;
    if (hm_guest_copy_in(guest, isa + 0x20, reinterpret_cast<uint8_t *>(&data), sizeof(data))) return 0;
    data &= 0x00007ffffffffff8ULL;
    uint64_t ro = data;
    if (data) {
        uint32_t flags = 0;
        hm_guest_copy_in(guest, data, reinterpret_cast<uint8_t *>(&flags), sizeof(flags));
        if (flags & 0x80000000U)
            hm_guest_copy_in(guest, data + 8, reinterpret_cast<uint8_t *>(&ro), sizeof(ro));
    }
    uint64_t methods = 0;
    if (ro) hm_guest_copy_in(guest, ro + 0x20, reinterpret_cast<uint8_t *>(&methods), sizeof(methods));
    const bool methodListOfLists = methods & 1;
    methods &= 0x0000fffffffffff8ULL;
    if (!methods) return 0;
    if (!methodListOfLists) return FindObjcMethodInTable(guest, methods, expected, expectedSelector);
    uint32_t count = 0;
    if (hm_guest_copy_in(guest, methods + 4, reinterpret_cast<uint8_t *>(&count), sizeof(count)) ||
        !count || count > 4096) return 0;
    for (uint32_t index = 0; index < count; ++index) {
        const auto entry = methods + 8 + index * 8;
        uint64_t encoded = 0;
        if (hm_guest_copy_in(guest, entry, reinterpret_cast<uint8_t *>(&encoded), sizeof(encoded))) continue;
        const int64_t offset = static_cast<int64_t>(encoded) >> 16;
        const auto implementation = FindObjcMethodInTable(guest, entry + offset, expected, expectedSelector);
        if (implementation) return implementation;
    }
    return 0;
}

bool InstallInitialDisplayConnectionObserver(const HmCacheImage *guest)
{
#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
    if (!guest || std::memcmp(guest->base + 88, HM_TARGET_OBJC_CACHE_UUID, 16)) return true;
    constexpr uint32_t boundaries[][2] = {
        {0x45059d38, 0x94bec016},
        {0x2eb19078, 0xd503201f},
        {0xc32c61c, 0xd503201f},
        {0xc32c780, 0xd503201f},
    };
    for (const auto &[offset, expected] : boundaries) {
        auto *instruction = reinterpret_cast<uint32_t *>(guest->base + offset);
        if (*instruction == 0xd43fffc0U) continue;
        if (*instruction != expected) return false;
        const auto page = reinterpret_cast<void *>(reinterpret_cast<uintptr_t>(instruction) & ~0x3fffULL);
        std::array<uint8_t, 0x4000> original;
        std::memcpy(original.data(), page, original.size());
        if (mmap(page, original.size(), PROT_READ | PROT_WRITE,
                MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED, -1, 0) == MAP_FAILED) return false;
        std::memcpy(page, original.data(), original.size());
        *instruction = 0xd43fffc0U;
        __builtin___clear_cache(reinterpret_cast<char *>(instruction),
            reinterpret_cast<char *>(instruction + 1));
        if (mprotect(page, original.size(), PROT_READ | PROT_EXEC) != 0) return false;
    }
    return true;
#else
    return true;
#endif
}

void PostInitialDisplayConnections(const HmCacheImage *guest)
{
    static bool attempted = false;
    if (attempted) return;
    const auto base = guestBegin ? guestBegin : g_guestBegin;
    using GetClass = void *(*)(const char *);
    using RegisterSelector = void *(*)(const char *);
    using GetImplementation = uint64_t (*)(uint64_t, void *);
    const auto getClass = reinterpret_cast<GetClass>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_objc_getClass"), 0, 0));
    const auto registerSelector = reinterpret_cast<RegisterSelector>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_sel_registerName"), 0, 0));
    const auto getImplementation = reinterpret_cast<GetImplementation>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_class_getMethodImplementation"), 0, 0));
    if (!getClass || !registerSelector || !getImplementation) return;
    uint64_t manager = 0;
    hm_guest_copy_in(guest, base + 0x670eb640ULL,
        reinterpret_cast<uint8_t *>(&manager), sizeof(manager));
    if (!manager) return;
    using ClassName = const char *(*)(uint64_t);
    const auto classNameFn = reinterpret_cast<ClassName>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_class_getName"), 0, 0));
    for (uint64_t offset = 8; offset <= 0x58; offset += 8) {
        uint64_t object = 0, objectClass = 0;
        hm_guest_copy_in(guest, manager + offset, reinterpret_cast<uint8_t *>(&object), sizeof(object));
        if (object) hm_guest_copy_in(guest, object, reinterpret_cast<uint8_t *>(&objectClass), sizeof(objectClass));
        objectClass &= 0x0000fffffffffff8ULL;
        const auto *name = objectClass ? classNameFn(objectClass) : nullptr;
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "FBDisplayManager +0x%{public}llx object=0x%{public}llx class=%{public}s",
            (unsigned long long)offset, (unsigned long long)object, name ? name : "(null)");
    }
    uint64_t source = 0;
    hm_guest_copy_in(guest, manager + 24,
        reinterpret_cast<uint8_t *>(&source), sizeof(source));
    uint8_t canPost = 0;
    hm_guest_copy_in(guest, manager + 32, &canPost, 1);
    if (!source || canPost) return;
    uint64_t configuration = 0;
    hm_guest_copy_in(guest, source + 0x40,
        reinterpret_cast<uint8_t *>(&configuration), sizeof(configuration));
    const auto bookendObserver = reinterpret_cast<uint64_t>(getClass("UIScreen"));
    if (!bookendObserver) return;
    using ClassName = const char *(*)(uint64_t);
    const auto className = reinterpret_cast<ClassName>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_class_getName"), 0, 0));
    using CopyIvars = void **(*)(uint64_t, uint32_t *);
    using IvarName = const char *(*)(void *);
    using IvarOffset = int64_t (*)(void *);
    using GuestFree = void (*)(void *);
    const auto copyIvars = reinterpret_cast<CopyIvars>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_class_copyIvarList"), 0, 0));
    const auto ivarName = reinterpret_cast<IvarName>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_ivar_getName"), 0, 0));
    const auto ivarOffset = reinterpret_cast<IvarOffset>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_ivar_getOffset"), 0, 0));
    const auto guestFree = reinterpret_cast<GuestFree>(hm_pac_sign_pointer(
        GuestObjcRuntimeSymbol("_free"), 0, 0));
    uint64_t sourceClass = 0;
    hm_guest_copy_in(guest, source, reinterpret_cast<uint8_t *>(&sourceClass), sizeof(sourceClass));
    sourceClass &= 0x0000fffffffffff8ULL;
    uint32_t ivarCount = 0;
    auto **ivars = copyIvars(sourceClass, &ivarCount);
    for (uint32_t i = 0; ivars && i < ivarCount && i < 64; ++i) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "FBDisplaySource ivar %{public}s = +0x%{public}llx",
            ivarName(ivars[i]), (unsigned long long)ivarOffset(ivars[i]));
    }
    if (ivars) guestFree(ivars);
    uint64_t configurationClass = 0;
    hm_guest_copy_in(guest, configuration,
        reinterpret_cast<uint8_t *>(&configurationClass), sizeof(configurationClass));
    configurationClass &= 0x0000fffffffffff8ULL;
    const auto *configurationName = className ? className(configurationClass) : nullptr;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "Display configuration class: %{public}s", configurationName ? configurationName : "(null)");
    if (!configuration) return;
    uint64_t observerIsa = 0;
    hm_guest_copy_in(guest, bookendObserver,
        reinterpret_cast<uint8_t *>(&observerIsa), sizeof(observerIsa));
    observerIsa &= 0x0000fffffffffff8ULL;
    constexpr char method[] = "_FBSDisplayConfigurationConnected:forInitialDisplayContext:andNotify:forceMain:";
    auto *connectedSelector = reinterpret_cast<void *>(hm_pac_strip_data(
        reinterpret_cast<uint64_t>(registerSelector(method))));
    uint32_t connectedPrologue = 0;
    hm_guest_copy_in(guest, base + 0x493866cULL,
        reinterpret_cast<uint8_t *>(&connectedPrologue), sizeof(connectedPrologue));
    if (connectedPrologue != 0xd503201fU) return;
    const auto connectedImplementation = base + 0x493866cULL;
    attempted = true;
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "UIScreen raw display connection begin: configuration=0x%{public}llx observer=0x%{public}llx imp=0x%{public}llx",
        (unsigned long long)configuration, (unsigned long long)bookendObserver,
        (unsigned long long)(hm_pac_strip_instruction(connectedImplementation) - base));
    reinterpret_cast<void (*)(uint64_t, void *, uint64_t, uint64_t, bool, bool)>(hm_pac_sign_pointer(
        hm_pac_strip_instruction(connectedImplementation), 0, 0))(
            bookendObserver, connectedSelector, configuration, 0, true, true);
    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
        "UIScreen raw display connection returned");
}

void EnsureRenderServerPort(const HmCacheImage *guest, HmProcess *proc) {
    static bool attempted = false;
    {
        static unsigned ensureCalls = 0;
        if (++ensureCalls == 1 || ensureCalls == 100 || ensureCalls == 10000) {
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "EnsureRenderServerPort call #%u page=0x%{public}llx",
                ensureCalls, (unsigned long long)g_libxpcPage);
        }
    }
    static unsigned readinessPolls = 0;
    if (attempted && ++readinessPolls % 10000 == 0) {
        const auto base = guestBegin ? guestBegin : g_guestBegin;
        uint32_t port = 0;
        uint8_t ready = 0, enumerated = 0;
        hm_guest_copy_in(guest, base + (0x1e702665cULL - 0x180000000ULL),
            reinterpret_cast<uint8_t *>(&port), 4);
        hm_guest_copy_in(guest, g_rsBssFlag, &ready, 1);
        hm_guest_copy_in(guest, base + (0x1e7026520ULL - 0x180000000ULL), &enumerated, 1);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "RS poll: port=0x%{public}x ready=%{public}u enumerated=%{public}u", port, ready, enumerated);
    }
    if (attempted || !guest) return;
    attempted = true;
    // CARenderServerGetServerPort is a QuartzCore function (not in the ObjC
    // runtime symbol table), so resolve it by its cache offset from the base.
    const auto base = guestBegin ? guestBegin : g_guestBegin;
    if (!base) return;
    uint64_t fn = base + 0x40bf1e0ULL;
    uint64_t globalAddr = 0;
    const uint64_t candidates[] = {base + 0x40bf1e0ULL, base + 0x43ff1e0ULL};
    for (const auto candidate : candidates) {
        for (uint32_t off = 0; off < 0x400 && !globalAddr; off += 4) {
            uint32_t pair[2] {};
            if (hm_guest_copy_in(guest, candidate + off, reinterpret_cast<uint8_t *>(pair), sizeof(pair))) continue;
            if ((pair[0] & 0x9F000000u) == 0x90000000u && (pair[0] & 0x1Fu) == 23u && pair[1] == 0xb9465ee1U) {
                const uint64_t adrpPc = candidate + off;
                int64_t imm = static_cast<int64_t>((pair[0] >> 5) & 0x7FFFF) << 2;
                imm |= (pair[0] >> 29) & 0x3;
                if (imm & (1LL << 20)) imm -= (1LL << 21);
                const uint64_t page = (adrpPc & ~0xFFFULL) + (static_cast<uint64_t>(imm) << 12);
                globalAddr = page + 0x65c;
                fn = candidate;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "Render-server signature: fn=0x%{public}llx adrpOffset=0x%{public}x global=0x%{public}llx",
                    (unsigned long long)fn, off, (unsigned long long)globalAddr);
            }
        }
        if (globalAddr) break;
    }
    if (!globalAddr) {
        static unsigned missingLogs = 0;
        if (missingLogs++ < 3) {
            uint32_t first = 0, sibling = 0;
            const int firstError = hm_guest_copy_in(guest, fn, reinterpret_cast<uint8_t *>(&first), 4);
            const int siblingError = hm_guest_copy_in(guest, fn + 0x64, reinterpret_cast<uint8_t *>(&sibling), 4);
            OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                "Render-server global lookup failed: base=0x%{public}llx fn=0x%{public}llx firstError=%{public}d first=0x%{public}x siblingError=%{public}d sibling=0x%{public}x",
                (unsigned long long)base, (unsigned long long)fn, firstError, first, siblingError, sibling);
        }
        attempted = false;
        return;
    }
    const uint32_t port = proc ? hm_process_core_animation_port(proc) : 0;
    if (!port) {
        attempted = false;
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
            if (p128) g_rsBootstrapSlot = p128;
            if (p200) g_rsTaskPortSlot = p200;
            g_libxpcPage = page;  // 0x1e016b000 region: task object + connection root
            break;
        }
    }
    // Decode the remaining gate addresses for call-time witnessing:
    //   g_rsEarlyByte  = byte[0x1e7021000+140]  (1 -> return [0x1e3fd8000+0xAF8])
    //   g_rsEarlyGlobal= [0x1e3fd8000+0xAF8]    (adrp x21 inside 0x1845c4c8c)
    //   g_rs3544       = [0x1e7024000+3544]     (!= -1 -> log-and-continue side)
    //   g_rsBssFlag    = byte[0x1e3fdb000+2416] (1 -> alternate branch)
    {
        const uint64_t earlyFn = base + (0x1845c4c8cULL - 0x180000000ULL);
        g_rsLookUpFn = base + (0x1805c1458ULL - 0x180000000ULL); // bootstrap_look_up wrapper
        g_libxpcInnerSend = base + (0x1805d4e8cULL - 0x180000000ULL); // inner send
        uint32_t insn = 0;
        if (hm_guest_copy_in(guest, fn + (0x1843ff224ULL - 0x1843ff1e0ULL),
                reinterpret_cast<uint8_t *>(&insn), 4) == 0 &&
            (insn & 0x9F000000u) == 0x90000000u && (insn & 0x1Fu) == 8u) {
            int64_t imm = static_cast<int64_t>((insn >> 5) & 0x7FFFF) << 2;
            imm |= (insn >> 29) & 0x3;
            if (imm & (1LL << 20)) imm -= (1LL << 21);
            g_rsEarlyByte = ((fn + 0x44) & ~0xFFFULL) + (static_cast<uint64_t>(imm) << 12) + 140;
        }
        if (hm_guest_copy_in(guest, earlyFn + (0x1845c4cb4ULL - 0x1845c4c8cULL),
                reinterpret_cast<uint8_t *>(&insn), 4) == 0 &&
            (insn & 0x9F000000u) == 0x90000000u && (insn & 0x1Fu) == 21u) {
            int64_t imm = static_cast<int64_t>((insn >> 5) & 0x7FFFF) << 2;
            imm |= (insn >> 29) & 0x3;
            if (imm & (1LL << 20)) imm -= (1LL << 21);
            g_rsEarlyGlobal = ((earlyFn + 0x28) & ~0xFFFULL) + (static_cast<uint64_t>(imm) << 12) + 2808;
        }
        if (hm_guest_copy_in(guest, fn + (0x1843ff308ULL - 0x1843ff1e0ULL),
                reinterpret_cast<uint8_t *>(&insn), 4) == 0 &&
            (insn & 0x9F000000u) == 0x90000000u && (insn & 0x1Fu) == 8u) {
            int64_t imm = static_cast<int64_t>((insn >> 5) & 0x7FFFF) << 2;
            imm |= (insn >> 29) & 0x3;
            if (imm & (1LL << 20)) imm -= (1LL << 21);
            g_rs3544 = ((fn + 0x128) & ~0xFFFULL) + (static_cast<uint64_t>(imm) << 12) + 3544;
        }
        if (hm_guest_copy_in(guest, fn + (0x1843ff318ULL - 0x1843ff1e0ULL),
                reinterpret_cast<uint8_t *>(&insn), 4) == 0 &&
            (insn & 0x9F000000u) == 0x90000000u && (insn & 0x1Fu) == 8u) {
            int64_t imm = static_cast<int64_t>((insn >> 5) & 0x7FFFF) << 2;
            imm |= (insn >> 29) & 0x3;
            if (imm & (1LL << 20)) imm -= (1LL << 21);
            g_rsBssFlag = ((fn + 0x138) & ~0xFFFULL) + (static_cast<uint64_t>(imm) << 12) + 2416;
        }
        uint8_t b = 0; uint32_t w = 0;
        hm_guest_copy_in(guest, g_rsEarlyByte, &b, 1);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "RS gates: earlyByte@0x%{public}llx=%{public}u earlyGlobal@0x%{public}llx g3544@0x%{public}llx bssFlag@0x%{public}llx",
            (unsigned long long)g_rsEarlyByte, b,
            (unsigned long long)g_rsEarlyGlobal, (unsigned long long)g_rs3544,
            (unsigned long long)g_rsBssFlag);
        if (g_rsBssFlag && g_rsEarlyByte && g_rsEarlyGlobal) {
            const uint8_t ready = 1;
            hm_guest_copy_out(guest, g_rsBssFlag, &ready, sizeof(ready));
            hm_guest_copy_out(guest, g_rsEarlyByte, &ready, sizeof(ready));
            hm_guest_copy_out(guest, g_rsEarlyGlobal, reinterpret_cast<const uint8_t *>(&port), sizeof(port));
            const uint8_t unenumerated = 0;
            hm_guest_copy_out(guest, base + (0x1e7026520ULL - 0x180000000ULL), &unenumerated, 1);
            hm_guest_copy_out(guest, base + (0x1e702525eULL - 0x180000000ULL), &unenumerated, 1);
        }
        uint32_t currentPort = 0;
        uint8_t early = 0, ready = 0, earlyDisplays = 0;
        hm_guest_copy_in(guest, globalAddr, reinterpret_cast<uint8_t *>(&currentPort), 4);
        hm_guest_copy_in(guest, g_rsEarlyByte, &early, 1);
        hm_guest_copy_in(guest, g_rsBssFlag, &ready, 1);
        hm_guest_copy_in(guest, base + (0x1e702525eULL - 0x180000000ULL), &earlyDisplays, 1);
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
            "RS readiness: port=0x%{public}x early=%{public}u ready=%{public}u earlyDisplays=%{public}u",
            currentPort, early, ready, earlyDisplays);
        (void)w;
    }
    // Token write witness: poll the libxpc connection send field [conn+24]
    // and log the trap index whenever it changes. This locates the libxpc
    // init moment that writes the XNU-style token (low half constant 0x5260,
    // high half varies per run; not one of our 0xNN03 names, not a fileport).
    if (g_libxpcPage) {
        static uint64_t watchTraps = 0;
        static uint32_t lastToken = 0;
        static bool watchInit = false;
        watchTraps++;
        const bool dense = watchTraps < 4096;  // writes happen early; poll densely first
        if ((dense && watchTraps % 32 == 0) || watchTraps % 4096 == 0) {
            static bool watchArmed = false;
            if (!watchArmed) {
                watchArmed = true;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "token watch alive: page=0x%{public}llx trap=%{public}llu",
                    (unsigned long long)g_libxpcPage, (unsigned long long)watchTraps);
            }
            hm_cache_data_fault(guest, g_libxpcPage + 120);
            uint64_t root = 0;
            if (hm_guest_copy_in(guest, g_libxpcPage + 120,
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
    // reads *(u32*)g_rsBootstrapSlot and requires a non-null, non-dead port name
    // before calling bootstrap_look_up("com.apple.CARenderServer"). Only fill an
    // empty/dead slot; never clobber a live value libxpc may have stored.
    if (g_rsBootstrapSlot) {
        uint32_t current = 0;
        if (hm_guest_copy_in(guest, g_rsBootstrapSlot,
                reinterpret_cast<uint8_t *>(&current), 4) == 0 &&
            (current == 0 || current == 0xffffffffu)) {
            const uint32_t bootstrap = proc ? hm_process_bootstrap_port(proc) : 0;
            if (bootstrap) {
                hm_guest_copy_out(guest, g_rsBootstrapSlot,
                    reinterpret_cast<const uint8_t *>(&bootstrap), 4);
                static bool logged = false;
                if (!logged) {
                    logged = true;
                    OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                        "RS bootstrap slot 0x%{public}llx filled with port 0x%{public}x",
                        (unsigned long long)g_rsBootstrapSlot, bootstrap);
                }
            }
        }
    }
    if (g_rsTaskPortSlot) {
        uint32_t current = 0;
        if (hm_guest_copy_in(guest, g_rsTaskPortSlot,
                reinterpret_cast<uint8_t *>(&current), 4) == 0 &&
            (current == 0 || current == 0xffffffffu)) {
            const uint32_t taskSelf = 0x103;
            hm_guest_copy_out(guest, g_rsTaskPortSlot,
                reinterpret_cast<const uint8_t *>(&taskSelf), 4);
            static bool loggedTask = false;
            if (!loggedTask) {
                loggedTask = true;
                OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosScene",
                    "RS task port slot 0x%{public}llx filled with mach_task_self (0x103)",
                    (unsigned long long)g_rsTaskPortSlot);
            }
        }
    }
}

} // namespace hm::probe
