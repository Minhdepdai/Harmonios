#include "dns_kit.h"

#include <arpa/inet.h>
#include <atomic>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <dlfcn.h>
#include <mutex>
#include <netdb.h>
#include <netinet/in.h>
#include <poll.h>
#include <string>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <thread>
#include <unistd.h>
#include <unordered_map>
#include <unordered_set>
#include <vector>

extern "C" bool hm_graphics_wait_leave();
extern "C" void hm_graphics_wait_enter();

#if defined(__aarch64__) && defined(HM_HAS_AOT_TARGET)
namespace hm::probe::kits {
namespace {

constexpr int kDarwinAfInet = 2;
constexpr int kDarwinAfInet6 = 30;

struct DarwinAddrinfo {
    int ai_flags;
    int ai_family;
    int ai_socktype;
    int ai_protocol;
    uint32_t ai_addrlen;
    char *ai_canonname;
    void *ai_addr;
    DarwinAddrinfo *ai_next;
};

struct DarwinSockaddrIn {
    uint8_t sin_len;
    uint8_t sin_family;
    uint16_t sin_port;
    uint32_t sin_addr;
    uint8_t sin_zero[8];
};

struct DarwinSockaddrIn6 {
    uint8_t sin6_len;
    uint8_t sin6_family;
    uint16_t sin6_port;
    uint32_t sin6_flowinfo;
    uint8_t sin6_addr[16];
    uint32_t sin6_scope_id;
};

struct MachHeader64 {
    uint32_t magic;
    uint32_t cputype;
    uint32_t cpusubtype;
    uint32_t filetype;
    uint32_t ncmds;
    uint32_t sizeofcmds;
    uint32_t flags;
    uint32_t reserved;
};

struct LoadCommand {
    uint32_t cmd;
    uint32_t cmdsize;
};

struct SegmentCommand64 {
    uint32_t cmd;
    uint32_t cmdsize;
    char segname[16];
    uint64_t vmaddr;
    uint64_t vmsize;
    uint64_t fileoff;
    uint64_t filesize;
    uint32_t maxprot;
    uint32_t initprot;
    uint32_t nsects;
    uint32_t flags;
};

struct Section64 {
    char sectname[16];
    char segname[16];
    uint64_t addr;
    uint64_t size;
    uint32_t offset;
    uint32_t align;
    uint32_t reloff;
    uint32_t nreloc;
    uint32_t flags;
    uint32_t reserved1;
    uint32_t reserved2;
    uint32_t reserved3;
};

struct SymtabCommand {
    uint32_t cmd;
    uint32_t cmdsize;
    uint32_t symoff;
    uint32_t nsyms;
    uint32_t stroff;
    uint32_t strsize;
};

struct DysymtabCommand {
    uint32_t cmd;
    uint32_t cmdsize;
    uint32_t ilocalsym;
    uint32_t nlocalsym;
    uint32_t iextdefsym;
    uint32_t nextdefsym;
    uint32_t iundefsym;
    uint32_t nundefsym;
    uint32_t tocoff;
    uint32_t ntoc;
    uint32_t modtaboff;
    uint32_t nmodtab;
    uint32_t extrefsymoff;
    uint32_t nextrefsyms;
    uint32_t indirectsymoff;
    uint32_t nindirectsyms;
    uint32_t extreloff;
    uint32_t nextrel;
    uint32_t locreloff;
    uint32_t nlocrel;
};

struct Nlist64 {
    uint32_t n_strx;
    uint8_t n_type;
    uint8_t n_sect;
    uint16_t n_desc;
    uint64_t n_value;
};

struct DnsGuestState {
    bool installed = false;
    void *origFreeaddrinfo = nullptr;
    void *reachabilityClass = nullptr;
    void *nwObjectClass = nullptr;
    void (*dispatchAsyncF)(void *, void *, void (*)(void *)) = nullptr;
    void *(*dispatchDataCreate)(const void *, size_t, void *, void *) = nullptr;
    void *(*dispatchDataCreateMap)(void *, const void **, size_t *) = nullptr;
    void *(*blockCopy)(const void *) = nullptr;
    void (*blockRelease)(const void *) = nullptr;
    void *mainQueue = nullptr;
    void *nwProtocolDisableSentinel = nullptr;
    bool dispatchLookedUp = false;
};
PerGuestState<DnsGuestState> gDnsGuest;
std::mutex gAllocMutex;
std::unordered_set<void *> gOwnedHeads;
std::atomic<unsigned> gDnsLogs {0};

// ============================================================================
// SCNetworkReachability Standalone Bridge
// ============================================================================
// Without configd / SystemConfiguration daemons in 1-process standalone mode,
// SCNetworkReachability* either reports offline (flags == 0) or stalls trying
// to contact configd. Back each SCNetworkReachabilityRef with a real guest
// NSObject subclass (HMReachabilityRef) so CFRetain/CFRelease/ARC work safely.

constexpr uint32_t kSCNetworkReachabilityFlagsReachable = 0x00000002u;

using SCReachabilityCallbackFn = void (*)(void *target, uint32_t flags, void *info);

struct SCReachabilityContext {
    intptr_t version;
    void *info;
    const void *(*retain)(const void *info);
    void (*release)(const void *info);
    void *(*copyDescription)(const void *info);
};

struct ReachabilityEntry {
    SCReachabilityCallbackFn callback = nullptr;
    void *info = nullptr;
    void (*releaseInfo)(const void *) = nullptr;
    bool scheduled = false;
};

std::mutex gReachabilityMutex;
std::unordered_map<void *, ReachabilityEntry> gReachabilityEntries;

void HookReachabilityDealloc(void *self, void *)
{
    GuestX18Guard guard;
    void *info = nullptr;
    void (*releaseInfo)(const void *) = nullptr;
    {
        std::lock_guard<std::mutex> lock(gReachabilityMutex);
        auto it = gReachabilityEntries.find(self);
        if (it != gReachabilityEntries.end()) {
            info = it->second.info;
            releaseInfo = it->second.releaseInfo;
            gReachabilityEntries.erase(it);
        }
    }
    if (releaseInfo && info) {
        const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(releaseInfo));
        if (fnAddr) {
            SyncCurrentGuestX18();
            reinterpret_cast<void (*)(const void *)>(fnAddr)(info);
        }
    }
    CallNSObjectDealloc(self);
}

void *EnsureReachabilityRefClass(GuestSceneCalls &calls)
{
    auto &dg = gDnsGuest.current();
    if (dg.reachabilityClass) return dg.reachabilityClass;
    if (void *existing = calls.getClass("HMReachabilityRef")) {
        dg.reachabilityClass = existing;
        return existing;
    }
    using AllocClsFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegClsFn = void (*)(void *);
    const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    if (!allocCls || !addMethod || !regCls) return nullptr;
    void *nsObj = calls.getClass("NSObject");
    if (!nsObj) return nullptr;
    SyncCurrentGuestX18();
    void *cls = allocCls(nsObj, "HMReachabilityRef", 0);
    if (!cls) return nullptr;
    addMethod(cls, calls.selector("dealloc"), reinterpret_cast<void *>(&HookReachabilityDealloc), "v@:");
    regCls(cls);
    dg.reachabilityClass = cls;
    return cls;
}

void *CreateReachabilityRef()
{
    GuestSceneCalls calls;
    void *cls = EnsureReachabilityRefClass(calls);
    if (!cls) cls = calls.getClass("NSObject");
    if (!cls) return nullptr;
    void *allocObj = calls.callObject(cls, "alloc");
    void *obj = allocObj ? calls.callObject(allocObj, "init") : nullptr;
    if (obj) {
        std::lock_guard<std::mutex> lock(gReachabilityMutex);
        gReachabilityEntries[obj] = ReachabilityEntry {};
    }
    return obj; // +1 retained (CoreFoundation Create Rule)
}

void InvokeScheduledReachabilityCallback(void *ctx)
{
    GuestX18Guard guard;
    void *target = ctx;
    if (!target) return;
    SCReachabilityCallbackFn cb = nullptr;
    void *info = nullptr;
    bool scheduled = false;
    {
        std::lock_guard<std::mutex> lock(gReachabilityMutex);
        auto it = gReachabilityEntries.find(target);
        if (it != gReachabilityEntries.end()) {
            cb = it->second.callback;
            info = it->second.info;
            scheduled = it->second.scheduled;
        }
    }
    if (scheduled && cb) {
        const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(cb));
        if (fnAddr) {
            SyncCurrentGuestX18();
            reinterpret_cast<SCReachabilityCallbackFn>(fnAddr)(
                target, kSCNetworkReachabilityFlagsReachable, info);
        }
    }
    GuestSceneCalls calls;
    calls.callObject(target, "release");
}

void EnsureDispatchSymbols(DnsGuestState &dg)
{
    if (dg.dispatchLookedUp) return;
    dg.dispatchLookedUp = true;
    using DlsymFn = void *(*)(void *, const char *);
    if (auto dlsymFn = reinterpret_cast<DlsymFn>(HmGuestObjcRuntimeSymbol("_dlsym"))) {
        void *global = reinterpret_cast<void *>(static_cast<intptr_t>(-2));
        auto loadFn = [&](const char *name) -> void * {
            SyncCurrentGuestX18();
            void *s = dlsymFn(global, name);
            return s ? reinterpret_cast<void *>(
                hm_pac_sign_pointer(hm_pac_strip_instruction(reinterpret_cast<uint64_t>(s)), 0, 0)) : nullptr;
        };
        dg.dispatchAsyncF = reinterpret_cast<decltype(dg.dispatchAsyncF)>(loadFn("dispatch_async_f"));
        dg.dispatchDataCreate = reinterpret_cast<decltype(dg.dispatchDataCreate)>(loadFn("dispatch_data_create"));
        dg.dispatchDataCreateMap = reinterpret_cast<decltype(dg.dispatchDataCreateMap)>(loadFn("dispatch_data_create_map"));
        dg.blockCopy = reinterpret_cast<decltype(dg.blockCopy)>(loadFn("_Block_copy"));
        dg.blockRelease = reinterpret_cast<decltype(dg.blockRelease)>(loadFn("_Block_release"));
        SyncCurrentGuestX18();
        dg.mainQueue = dlsymFn(global, "_dispatch_main_q");
        SyncCurrentGuestX18();
        dg.nwProtocolDisableSentinel = dlsymFn(global, "_nw_parameters_configure_protocol_disable");
    }
}

void ScheduleReachabilityAsyncCallback(void *target)
{
    if (!target) return;
    auto &dg = gDnsGuest.current();
    EnsureDispatchSymbols(dg);
    if (!dg.dispatchAsyncF || !dg.mainQueue) return;
    GuestSceneCalls calls;
    calls.callObject(target, "retain");
    SyncCurrentGuestX18();
    dg.dispatchAsyncF(dg.mainQueue, target, &InvokeScheduledReachabilityCallback);
}

void *HookSCReachabilityCreateWithAddress(void *, const void *)
{
    GuestX18Guard guard;
    return CreateReachabilityRef();
}

void *HookSCReachabilityCreateWithAddressPair(void *, const void *, const void *)
{
    GuestX18Guard guard;
    return CreateReachabilityRef();
}

void *HookSCReachabilityCreateWithName(void *, const char *nodename)
{
    GuestX18Guard guard;
    if (gDnsLogs.fetch_add(1, std::memory_order_relaxed) < 24) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDns",
            "SCNetworkReachabilityCreateWithName(%{public}s)", nodename ? nodename : "null");
    }
    return CreateReachabilityRef();
}

uint8_t HookSCReachabilityGetFlags(void *, uint32_t *flags)
{
    GuestX18Guard guard;
    if (!flags) return 0;
    *flags = kSCNetworkReachabilityFlagsReachable;
    return 1;
}

uint8_t HookSCReachabilitySetCallback(void *target, SCReachabilityCallbackFn callout,
    const SCReachabilityContext *context)
{
    GuestX18Guard guard;
    if (!target) return 0;
    void *oldInfo = nullptr;
    void (*oldRelease)(const void *) = nullptr;
    void *newInfo = nullptr;
    void (*newRelease)(const void *) = nullptr;
    if (context) {
        newInfo = context->info;
        newRelease = context->release;
        if (context->retain && newInfo) {
            const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(context->retain));
            if (fnAddr) {
                SyncCurrentGuestX18();
                newInfo = const_cast<void *>(reinterpret_cast<const void *(*)(const void *)>(fnAddr)(newInfo));
            }
        }
    }
    {
        std::lock_guard<std::mutex> lock(gReachabilityMutex);
        auto &entry = gReachabilityEntries[target];
        oldInfo = entry.info;
        oldRelease = entry.releaseInfo;
        entry.callback = callout;
        entry.info = newInfo;
        entry.releaseInfo = newRelease;
    }
    if (oldRelease && oldInfo) {
        const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(oldRelease));
        if (fnAddr) {
            SyncCurrentGuestX18();
            reinterpret_cast<void (*)(const void *)>(fnAddr)(oldInfo);
        }
    }
    return 1;
}

uint8_t HookSCReachabilityScheduleWithRunLoop(void *target, void *, void *)
{
    GuestX18Guard guard;
    if (!target) return 0;
    bool hasCallback = false;
    {
        std::lock_guard<std::mutex> lock(gReachabilityMutex);
        auto &entry = gReachabilityEntries[target];
        entry.scheduled = true;
        hasCallback = (entry.callback != nullptr);
    }
    if (hasCallback) {
        ScheduleReachabilityAsyncCallback(target);
    }
    return 1;
}

uint8_t HookSCReachabilityUnscheduleFromRunLoop(void *target, void *, void *)
{
    GuestX18Guard guard;
    if (!target) return 0;
    std::lock_guard<std::mutex> lock(gReachabilityMutex);
    auto it = gReachabilityEntries.find(target);
    if (it != gReachabilityEntries.end()) {
        it->second.scheduled = false;
    }
    return 1;
}

uint8_t HookSCReachabilitySetDispatchQueue(void *target, void *queue)
{
    GuestX18Guard guard;
    if (!target) return 0;
    bool hasCallback = false;
    {
        std::lock_guard<std::mutex> lock(gReachabilityMutex);
        auto &entry = gReachabilityEntries[target];
        entry.scheduled = (queue != nullptr);
        hasCallback = entry.scheduled && (entry.callback != nullptr);
    }
    if (hasCallback) {
        ScheduleReachabilityAsyncCallback(target);
    }
    return 1;
}

// ============================================================================
// Network.framework Standalone Shims: NWPathMonitor & NWConnection (TCP/TLS)
// ============================================================================

struct NwTlsLoader {
    std::once_flag initOnce;
    void *lib = nullptr;
    using MethodFn = const void *(*)();
    using CtxNewFn = void *(*)(const void *);
    using CtxFreeFn = void (*)(void *);
    using SslNewFn = void *(*)(void *);
    using SslFreeFn = void (*)(void *);
    using SslSetFdFn = int (*)(void *, int);
    using SslCtrlFn = long (*)(void *, int, long, void *);
    using SslConnectFn = int (*)(void *);
    using SslReadFn = int (*)(void *, void *, int);
    using SslWriteFn = int (*)(void *, const void *, int);
    using SslShutdownFn = int (*)(void *);

    MethodFn tlsClientMethod = nullptr;
    CtxNewFn ctxNew = nullptr;
    CtxFreeFn ctxFree = nullptr;
    SslNewFn sslNew = nullptr;
    SslFreeFn sslFree = nullptr;
    SslSetFdFn sslSetFd = nullptr;
    SslCtrlFn sslCtrl = nullptr;
    SslConnectFn sslConnect = nullptr;
    SslReadFn sslRead = nullptr;
    SslWriteFn sslWrite = nullptr;
    SslShutdownFn sslShutdown = nullptr;

    bool ready() const { return tlsClientMethod && ctxNew && sslNew && sslSetFd && sslConnect && sslRead && sslWrite; }

    void EnsureLoaded()
    {
        std::call_once(initOnce, [this]() {
            static const char *const kLibs[] = {
                "libssl.so",
                "libssl_openssl.z.so",
                "libssl.so.3",
                "libssl.so.1.1",
            };
            for (const char *name : kLibs) {
                lib = dlopen(name, RTLD_LAZY | RTLD_LOCAL);
                if (lib) break;
            }
            if (!lib) return;
            tlsClientMethod = reinterpret_cast<MethodFn>(dlsym(lib, "TLS_client_method"));
            if (!tlsClientMethod) tlsClientMethod = reinterpret_cast<MethodFn>(dlsym(lib, "SSLv23_client_method"));
            ctxNew = reinterpret_cast<CtxNewFn>(dlsym(lib, "SSL_CTX_new"));
            ctxFree = reinterpret_cast<CtxFreeFn>(dlsym(lib, "SSL_CTX_free"));
            sslNew = reinterpret_cast<SslNewFn>(dlsym(lib, "SSL_new"));
            sslFree = reinterpret_cast<SslFreeFn>(dlsym(lib, "SSL_free"));
            sslSetFd = reinterpret_cast<SslSetFdFn>(dlsym(lib, "SSL_set_fd"));
            sslCtrl = reinterpret_cast<SslCtrlFn>(dlsym(lib, "SSL_ctrl"));
            sslConnect = reinterpret_cast<SslConnectFn>(dlsym(lib, "SSL_connect"));
            sslRead = reinterpret_cast<SslReadFn>(dlsym(lib, "SSL_read"));
            sslWrite = reinterpret_cast<SslWriteFn>(dlsym(lib, "SSL_write"));
            sslShutdown = reinterpret_cast<SslShutdownFn>(dlsym(lib, "SSL_shutdown"));
        });
    }
};

NwTlsLoader &NwTls()
{
    static NwTlsLoader s;
    return s;
}

enum class NwObjKind : uint8_t {
    PathMonitor = 1,
    Path = 2,
    Endpoint = 3,
    Parameters = 4,
    Connection = 5,
};

struct NwObjectEntry {
    NwObjKind kind = NwObjKind::Path;
    // PathMonitor
    void *updateHandler = nullptr; // copied block (nw_path_t)
    void *queue = nullptr;
    bool cancelled = false;
    // Endpoint
    std::string host;
    std::string port;
    // Parameters
    bool useTls = false;
    bool isUdp = false;
    // Connection
    void *stateHandler = nullptr; // copied block (nw_connection_state_t, nw_error_t)
    int fd = -1;
    void *sslCtx = nullptr;
    void *ssl = nullptr;
    int32_t connState = 1; // nw_connection_state_preparing
};

std::mutex gNwMutex;
std::unordered_map<void *, std::shared_ptr<NwObjectEntry>> gNwObjects;

void CloseNwConnectionLocked(NwObjectEntry &e)
{
    auto &tls = NwTls();
    if (e.ssl) {
        if (tls.sslShutdown) tls.sslShutdown(e.ssl);
        if (tls.sslFree) tls.sslFree(e.ssl);
        e.ssl = nullptr;
    }
    if (e.sslCtx) {
        if (tls.ctxFree) tls.ctxFree(e.sslCtx);
        e.sslCtx = nullptr;
    }
    if (e.fd >= 0) {
        ::close(e.fd);
        e.fd = -1;
    }
}

void HookNwObjectDealloc(void *self, void *)
{
    GuestX18Guard guard;
    void *updBlock = nullptr;
    void *stBlock = nullptr;
    {
        std::lock_guard<std::mutex> lock(gNwMutex);
        auto it = gNwObjects.find(self);
        if (it != gNwObjects.end()) {
            it->second->cancelled = true;
            CloseNwConnectionLocked(*it->second);
            updBlock = it->second->updateHandler;
            stBlock = it->second->stateHandler;
            it->second->updateHandler = nullptr;
            it->second->stateHandler = nullptr;
            gNwObjects.erase(it);
        }
    }
    auto &dg = gDnsGuest.current();
    EnsureDispatchSymbols(dg);
    if (dg.blockRelease) {
        if (updBlock) { SyncCurrentGuestX18(); dg.blockRelease(updBlock); }
        if (stBlock) { SyncCurrentGuestX18(); dg.blockRelease(stBlock); }
    }
    CallNSObjectDealloc(self);
}

void *EnsureNwObjectClass(GuestSceneCalls &calls)
{
    auto &dg = gDnsGuest.current();
    if (dg.nwObjectClass) return dg.nwObjectClass;
    if (void *existing = calls.getClass("HMNWObjectRef")) {
        dg.nwObjectClass = existing;
        return existing;
    }
    using AllocClsFn = void *(*)(void *, const char *, size_t);
    using AddMethodFn = bool (*)(void *, void *, void *, const char *);
    using RegClsFn = void (*)(void *);
    const auto allocCls = reinterpret_cast<AllocClsFn>(GuestObjcRuntimeSymbol("_objc_allocateClassPair"));
    const auto addMethod = reinterpret_cast<AddMethodFn>(GuestObjcRuntimeSymbol("_class_addMethod"));
    const auto regCls = reinterpret_cast<RegClsFn>(GuestObjcRuntimeSymbol("_objc_registerClassPair"));
    if (!allocCls || !addMethod || !regCls) return nullptr;
    void *nsObj = calls.getClass("NSObject");
    if (!nsObj) return nullptr;
    SyncCurrentGuestX18();
    void *cls = allocCls(nsObj, "HMNWObjectRef", 0);
    if (!cls) return nullptr;
    addMethod(cls, calls.selector("dealloc"), reinterpret_cast<void *>(&HookNwObjectDealloc), "v@:");
    regCls(cls);
    dg.nwObjectClass = cls;
    return cls;
}

void *CreateNwObject(NwObjKind kind, std::shared_ptr<NwObjectEntry> *outEntry = nullptr)
{
    GuestSceneCalls calls;
    void *cls = EnsureNwObjectClass(calls);
    if (!cls) cls = calls.getClass("NSObject");
    if (!cls) return nullptr;
    void *allocObj = calls.callObject(cls, "alloc");
    void *obj = allocObj ? calls.callObject(allocObj, "init") : nullptr;
    if (!obj) return nullptr;
    auto entry = std::make_shared<NwObjectEntry>();
    entry->kind = kind;
    {
        std::lock_guard<std::mutex> lock(gNwMutex);
        gNwObjects[obj] = entry;
    }
    if (outEntry) *outEntry = entry;
    return obj; // +1 retained
}

std::shared_ptr<NwObjectEntry> LookupNwObject(void *obj)
{
    if (!obj) return nullptr;
    std::lock_guard<std::mutex> lock(gNwMutex);
    auto it = gNwObjects.find(obj);
    return it != gNwObjects.end() ? it->second : nullptr;
}

// ---- NWPathMonitor ----

struct NwPathDeliverCtx {
    void *monitor = nullptr;
};

void DeliverNwPathUpdate(void *rawCtx)
{
    GuestX18Guard guard;
    auto *ctx = static_cast<NwPathDeliverCtx *>(rawCtx);
    if (!ctx) return;
    void *mon = ctx->monitor;
    delete ctx;
    if (!mon) return;
    void *handler = nullptr;
    bool cancelled = true;
    if (auto entry = LookupNwObject(mon)) {
        std::lock_guard<std::mutex> lock(gNwMutex);
        handler = entry->updateHandler;
        cancelled = entry->cancelled;
    }
    if (!cancelled && handler) {
        void *pathObj = CreateNwObject(NwObjKind::Path);
        if (pathObj) {
            InvokeBlockVoidPtr(handler, pathObj);
            GuestSceneCalls calls;
            calls.callObject(pathObj, "release");
        }
    }
    GuestSceneCalls calls;
    calls.callObject(mon, "release");
}

void *HookNwPathMonitorCreate() { GuestX18Guard guard; return CreateNwObject(NwObjKind::PathMonitor); }
void *HookNwPathMonitorCreateWithType(int32_t) { GuestX18Guard guard; return CreateNwObject(NwObjKind::PathMonitor); }

void HookNwPathMonitorSetUpdateHandler(void *monitor, void *handler)
{
    GuestX18Guard guard;
    auto entry = LookupNwObject(monitor);
    if (!entry) return;
    auto &dg = gDnsGuest.current();
    EnsureDispatchSymbols(dg);
    void *copied = (handler && dg.blockCopy) ? (SyncCurrentGuestX18(), dg.blockCopy(handler)) : handler;
    void *old = nullptr;
    {
        std::lock_guard<std::mutex> lock(gNwMutex);
        old = entry->updateHandler;
        entry->updateHandler = copied;
    }
    if (old && dg.blockRelease) { SyncCurrentGuestX18(); dg.blockRelease(old); }
}

void HookNwPathMonitorSetQueue(void *monitor, void *queue)
{
    GuestX18Guard guard;
    if (auto entry = LookupNwObject(monitor)) {
        std::lock_guard<std::mutex> lock(gNwMutex);
        entry->queue = queue;
    }
}

void HookNwPathMonitorStart(void *monitor)
{
    GuestX18Guard guard;
    auto entry = LookupNwObject(monitor);
    if (!entry) return;
    auto &dg = gDnsGuest.current();
    EnsureDispatchSymbols(dg);
    void *q = nullptr;
    {
        std::lock_guard<std::mutex> lock(gNwMutex);
        entry->cancelled = false;
        q = entry->queue ? entry->queue : dg.mainQueue;
    }
    if (dg.dispatchAsyncF && q) {
        GuestSceneCalls calls;
        calls.callObject(monitor, "retain");
        auto *ctx = new NwPathDeliverCtx {monitor};
        SyncCurrentGuestX18();
        dg.dispatchAsyncF(q, ctx, &DeliverNwPathUpdate);
    }
}

void HookNwPathMonitorCancel(void *monitor)
{
    GuestX18Guard guard;
    if (auto entry = LookupNwObject(monitor)) {
        std::lock_guard<std::mutex> lock(gNwMutex);
        entry->cancelled = true;
    }
}

int32_t HookNwPathGetStatus(void *) { GuestX18Guard guard; return 1; /* nw_path_status_satisfied */ }
bool HookNwPathIsExpensive(void *) { GuestX18Guard guard; return false; }
bool HookNwPathIsConstrained(void *) { GuestX18Guard guard; return false; }
bool HookNwPathHasIpv4(void *) { GuestX18Guard guard; return true; }
bool HookNwPathHasIpv6(void *) { GuestX18Guard guard; return false; }
bool HookNwPathHasDns(void *) { GuestX18Guard guard; return true; }
bool HookNwPathUsesInterfaceType(void *, int32_t ifaceType)
{
    GuestX18Guard guard;
    // 1 = wifi, 4 = other
    return ifaceType == 1 || ifaceType == 4;
}

// ---- NWEndpoint / NWParameters / NWConnection (TCP/TLS) ----

void *HookNwEndpointCreateHost(const char *hostname, const char *port)
{
    GuestX18Guard guard;
    std::shared_ptr<NwObjectEntry> entry;
    void *obj = CreateNwObject(NwObjKind::Endpoint, &entry);
    if (entry) {
        if (hostname) entry->host = hostname;
        if (port) entry->port = port;
    }
    return obj;
}

const char *HookNwEndpointGetHostname(void *endpoint)
{
    GuestX18Guard guard;
    auto entry = LookupNwObject(endpoint);
    return entry ? entry->host.c_str() : "";
}

uint16_t HookNwEndpointGetPort(void *endpoint)
{
    GuestX18Guard guard;
    auto entry = LookupNwObject(endpoint);
    return (entry && !entry->port.empty()) ? static_cast<uint16_t>(std::atoi(entry->port.c_str())) : 0;
}

void *HookNwParametersCreateSecureTcp(void *configureTls, void *)
{
    GuestX18Guard guard;
    auto &dg = gDnsGuest.current();
    EnsureDispatchSymbols(dg);
    std::shared_ptr<NwObjectEntry> entry;
    void *obj = CreateNwObject(NwObjKind::Parameters, &entry);
    if (entry) {
        // If configureTls equals _nw_parameters_configure_protocol_disable, disable TLS
        const uint64_t tlsPtr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(configureTls));
        const uint64_t disPtr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dg.nwProtocolDisableSentinel));
        entry->useTls = (configureTls != nullptr) && (!disPtr || tlsPtr != disPtr);
        entry->isUdp = false;
    }
    return obj;
}

void *HookNwParametersCreateSecureUdp(void *configureDtls, void *)
{
    GuestX18Guard guard;
    auto &dg = gDnsGuest.current();
    EnsureDispatchSymbols(dg);
    std::shared_ptr<NwObjectEntry> entry;
    void *obj = CreateNwObject(NwObjKind::Parameters, &entry);
    if (entry) {
        const uint64_t dtlsPtr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(configureDtls));
        const uint64_t disPtr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(dg.nwProtocolDisableSentinel));
        entry->useTls = (configureDtls != nullptr) && (!disPtr || dtlsPtr != disPtr);
        entry->isUdp = true;
    }
    return obj;
}

void *HookNwConnectionCreate(void *endpoint, void *parameters)
{
    GuestX18Guard guard;
    std::shared_ptr<NwObjectEntry> connEntry;
    void *obj = CreateNwObject(NwObjKind::Connection, &connEntry);
    if (connEntry) {
        if (auto ep = LookupNwObject(endpoint)) {
            connEntry->host = ep->host;
            connEntry->port = ep->port;
        }
        if (auto pm = LookupNwObject(parameters)) {
            connEntry->useTls = pm->useTls;
            connEntry->isUdp = pm->isUdp;
        }
    }
    return obj;
}

void HookNwConnectionSetQueue(void *conn, void *queue)
{
    GuestX18Guard guard;
    if (auto entry = LookupNwObject(conn)) {
        std::lock_guard<std::mutex> lock(gNwMutex);
        entry->queue = queue;
    }
}

void HookNwConnectionSetStateChangedHandler(void *conn, void *handler)
{
    GuestX18Guard guard;
    auto entry = LookupNwObject(conn);
    if (!entry) return;
    auto &dg = gDnsGuest.current();
    EnsureDispatchSymbols(dg);
    void *copied = (handler && dg.blockCopy) ? (SyncCurrentGuestX18(), dg.blockCopy(handler)) : handler;
    void *old = nullptr;
    {
        std::lock_guard<std::mutex> lock(gNwMutex);
        old = entry->stateHandler;
        entry->stateHandler = copied;
    }
    if (old && dg.blockRelease) { SyncCurrentGuestX18(); dg.blockRelease(old); }
}

struct NwStateDeliverCtx {
    void *handler = nullptr;
    int32_t state = 0;
};

void DeliverNwConnectionState(void *rawCtx)
{
    GuestX18Guard guard;
    auto *ctx = static_cast<NwStateDeliverCtx *>(rawCtx);
    if (!ctx) return;
    void *handler = ctx->handler;
    const int32_t state = ctx->state;
    delete ctx;
    if (!handler) return;
    auto *lit = static_cast<GuestBlockLiteral *>(handler);
    const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
    if (fnAddr) {
        SyncCurrentGuestX18();
        using StateFn = void (*)(void *, int32_t, void *);
        reinterpret_cast<StateFn>(fnAddr)(handler, state, nullptr);
    }
}

void DispatchNwStateChange(DnsGuestState &dg, void *queue, void *handler, int32_t state)
{
    if (!handler || !dg.dispatchAsyncF) return;
    void *q = queue ? queue : dg.mainQueue;
    if (!q) return;
    auto *ctx = new NwStateDeliverCtx {handler, state};
    SyncCurrentGuestX18();
    dg.dispatchAsyncF(q, ctx, &DeliverNwConnectionState);
}

void HookNwConnectionStart(void *conn)
{
    GuestX18Guard guard;
    auto entry = LookupNwObject(conn);
    if (!entry) return;
    auto &dg = gDnsGuest.current();
    EnsureDispatchSymbols(dg);

    std::string host, port;
    bool useTls = false, isUdp = false;
    void *q = nullptr;
    void *handler = nullptr;
    {
        std::lock_guard<std::mutex> lock(gNwMutex);
        host = entry->host;
        port = entry->port;
        useTls = entry->useTls;
        isUdp = entry->isUdp;
        q = entry->queue ? entry->queue : dg.mainQueue;
        handler = entry->stateHandler;
        entry->cancelled = false;
        entry->connState = 2; // nw_connection_state_preparing
    }
    DispatchNwStateChange(dg, q, handler, 2 /* preparing */);

    const bool leftGate = hm_graphics_wait_leave();
    int sockFd = -1;
    struct addrinfo hints {};
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = isUdp ? SOCK_DGRAM : SOCK_STREAM;
    struct addrinfo *res = nullptr;
    if (!host.empty() && ::getaddrinfo(host.c_str(), port.empty() ? "443" : port.c_str(), &hints, &res) == 0 && res) {
        for (struct addrinfo *ai = res; ai != nullptr; ai = ai->ai_next) {
            int fd = ::socket(ai->ai_family, ai->ai_socktype, ai->ai_protocol);
            if (fd < 0) continue;
            struct timeval tv {10, 0};
            ::setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
            ::setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
            if (::connect(fd, ai->ai_addr, ai->ai_addrlen) == 0) {
                sockFd = fd;
                break;
            }
            ::close(fd);
        }
        ::freeaddrinfo(res);
    }

    void *sslCtx = nullptr;
    void *ssl = nullptr;
    bool ok = (sockFd >= 0);
    if (ok && useTls && !isUdp) {
        auto &tls = NwTls();
        tls.EnsureLoaded();
        if (tls.ready()) {
            sslCtx = tls.ctxNew(tls.tlsClientMethod());
            ssl = sslCtx ? tls.sslNew(sslCtx) : nullptr;
            if (ssl) {
                tls.sslSetFd(ssl, sockFd);
                // SSL_CTRL_SET_TLSEXT_HOSTNAME = 55, TLSEXT_NAMETYPE_host_name = 0
                if (tls.sslCtrl && !host.empty()) {
                    tls.sslCtrl(ssl, 55, 0, const_cast<char *>(host.c_str()));
                }
                if (tls.sslConnect(ssl) != 1) {
                    if (tls.sslFree) tls.sslFree(ssl);
                    if (tls.ctxFree) tls.ctxFree(sslCtx);
                    ssl = nullptr;
                    sslCtx = nullptr;
                    ::close(sockFd);
                    sockFd = -1;
                    ok = false;
                }
            }
        }
    }
    if (leftGate) hm_graphics_wait_enter();

    {
        std::lock_guard<std::mutex> lock(gNwMutex);
        entry->fd = sockFd;
        entry->sslCtx = sslCtx;
        entry->ssl = ssl;
        entry->connState = ok ? 3 /* ready */ : 4 /* failed */;
        handler = entry->stateHandler;
        q = entry->queue ? entry->queue : dg.mainQueue;
    }
    OH_LOG_Print(LOG_APP, ok ? LOG_INFO : LOG_WARN, 0x484d, "HarmoniosDns",
        "nw_connection_start(%{public}s:%{public}s tls=%{public}d) -> %{public}s",
        host.c_str(), port.c_str(), useTls ? 1 : 0, ok ? "ready" : "failed");
    DispatchNwStateChange(dg, q, handler, ok ? 3 /* ready */ : 4 /* failed */);
}

void HookNwConnectionCancel(void *conn)
{
    GuestX18Guard guard;
    auto entry = LookupNwObject(conn);
    if (!entry) return;
    auto &dg = gDnsGuest.current();
    EnsureDispatchSymbols(dg);
    void *q = nullptr;
    void *handler = nullptr;
    {
        std::lock_guard<std::mutex> lock(gNwMutex);
        entry->cancelled = true;
        entry->connState = 5; // nw_connection_state_cancelled
        CloseNwConnectionLocked(*entry);
        q = entry->queue ? entry->queue : dg.mainQueue;
        handler = entry->stateHandler;
    }
    DispatchNwStateChange(dg, q, handler, 5 /* cancelled */);
}

void HookNwConnectionSend(void *conn, void *content, void *, bool, void *completion)
{
    GuestX18Guard guard;
    auto entry = LookupNwObject(conn);
    auto &dg = gDnsGuest.current();
    EnsureDispatchSymbols(dg);

    std::vector<uint8_t> bytes;
    if (content && dg.dispatchDataCreateMap) {
        const void *bufPtr = nullptr;
        size_t bufLen = 0;
        SyncCurrentGuestX18();
        void *mapped = dg.dispatchDataCreateMap(content, &bufPtr, &bufLen);
        if (bufPtr && bufLen > 0 && bufLen <= 16 * 1024 * 1024) {
            const auto *p = static_cast<const uint8_t *>(bufPtr);
            bytes.assign(p, p + bufLen);
        }
        if (mapped) {
            GuestSceneCalls calls;
            calls.callObject(mapped, "release");
        }
    }

    if (entry && !bytes.empty()) {
        int fd = -1;
        void *ssl = nullptr;
        {
            std::lock_guard<std::mutex> lock(gNwMutex);
            fd = entry->fd;
            ssl = entry->ssl;
        }
        if (fd >= 0) {
            const bool leftGate = hm_graphics_wait_leave();
            size_t sent = 0;
            auto &tls = NwTls();
            while (sent < bytes.size()) {
                ssize_t n = ssl
                    ? tls.sslWrite(ssl, bytes.data() + sent, static_cast<int>(bytes.size() - sent))
                    : ::send(fd, bytes.data() + sent, bytes.size() - sent, MSG_NOSIGNAL);
                if (n <= 0) break;
                sent += static_cast<size_t>(n);
            }
            if (leftGate) hm_graphics_wait_enter();
        }
    }

    // Completion is either a block or a sentinel (_nw_connection_send_idempotent_content).
    // Only invoke if it looks like a valid ObjC/Clang block (isa != nullptr and invoke != nullptr).
    if (completion) {
        auto *lit = static_cast<GuestBlockLiteral *>(completion);
        if (lit->isa && lit->invoke) {
            InvokeBlockVoidPtr(completion, nullptr);
        }
    }
}

void HookNwConnectionReceive(void *conn, uint32_t, uint32_t maxLen, void *completion)
{
    GuestX18Guard guard;
    if (!completion) return;
    auto entry = LookupNwObject(conn);
    auto &dg = gDnsGuest.current();
    EnsureDispatchSymbols(dg);

    const size_t cap = (maxLen > 0 && maxLen <= 65536) ? maxLen : 16384;
    std::vector<uint8_t> buf(cap);
    ssize_t nRead = -1;
    if (entry) {
        int fd = -1;
        void *ssl = nullptr;
        {
            std::lock_guard<std::mutex> lock(gNwMutex);
            fd = entry->fd;
            ssl = entry->ssl;
        }
        if (fd >= 0) {
            const bool leftGate = hm_graphics_wait_leave();
            auto &tls = NwTls();
            nRead = ssl
                ? tls.sslRead(ssl, buf.data(), static_cast<int>(cap))
                : ::recv(fd, buf.data(), cap, 0);
            if (leftGate) hm_graphics_wait_enter();
        }
    }

    void *dispData = nullptr;
    if (nRead > 0 && dg.dispatchDataCreate) {
        SyncCurrentGuestX18();
        dispData = dg.dispatchDataCreate(buf.data(), static_cast<size_t>(nRead), nullptr, nullptr);
    }
    const bool isComplete = (nRead <= 0);
    auto *lit = static_cast<GuestBlockLiteral *>(completion);
    const uint64_t fnAddr = hm_pac_strip_instruction(reinterpret_cast<uint64_t>(lit->invoke));
    if (fnAddr) {
        SyncCurrentGuestX18();
        using RecvCbFn = void (*)(void *, void *, void *, bool, void *);
        reinterpret_cast<RecvCbFn>(fnAddr)(completion, dispData, nullptr, isComplete, nullptr);
    }
    if (dispData) {
        GuestSceneCalls calls;
        calls.callObject(dispData, "release");
    }
}

void HookNwConnectionReceiveMessage(void *conn, void *completion)
{
    HookNwConnectionReceive(conn, 1, 65536, completion);
}

struct GotPatchTarget {
    const char *symName;
    uint64_t resolvedAddr;
    uint64_t replacement;
};

int DarwinFamilyToLinux(int fam)
{
    if (fam == 0) return AF_UNSPEC;
    if (fam == kDarwinAfInet) return AF_INET;
    if (fam == kDarwinAfInet6) return AF_INET6;
    return fam;
}

int LinuxFamilyToDarwin(int fam)
{
    if (fam == AF_INET) return kDarwinAfInet;
    if (fam == AF_INET6) return kDarwinAfInet6;
    return fam;
}

int DarwinFlagsToLinux(int dflags)
{
    int lflags = 0;
    if (dflags & 0x0001) lflags |= AI_PASSIVE;
    if (dflags & 0x0002) lflags |= AI_CANONNAME;
    if (dflags & 0x0004) lflags |= AI_NUMERICHOST;
    if (dflags & 0x1000) lflags |= AI_NUMERICSERV;
    if (dflags & 0x0400) lflags |= AI_ADDRCONFIG;
    return lflags;
}

int LinuxEaiToDarwin(int rc)
{
    if (rc == 0) return 0;
    switch (rc) {
        case EAI_AGAIN: return 2;
        case EAI_BADFLAGS: return 3;
        case EAI_FAIL: return 4;
        case EAI_FAMILY: return 5;
        case EAI_MEMORY: return 6;
        case EAI_NONAME: return 8;
        case EAI_SERVICE: return 9;
        case EAI_SOCKTYPE: return 10;
        case EAI_SYSTEM: return 11;
        default: return 8; // EAI_NONAME
    }
}

void FreeDarwinList(DarwinAddrinfo *head)
{
    while (head) {
        DarwinAddrinfo *next = head->ai_next;
        std::free(head->ai_addr);
        std::free(head->ai_canonname);
        std::free(head);
        head = next;
    }
}

extern "C" bool hm_graphics_wait_leave();
extern "C" void hm_graphics_wait_enter();

thread_local int gDnsGetaddrinfoDepth = 0;
thread_local int gDnsFreeaddrinfoDepth = 0;

struct DnsDepthGuard {
    int &depth;
    explicit DnsDepthGuard(int &d) : depth(d) { ++depth; }
    ~DnsDepthGuard() { --depth; }
};

int HookDarwinGetaddrinfo(const char *node, const char *service,
    const DarwinAddrinfo *hints, DarwinAddrinfo **res)
{
    GuestX18Guard guard;
    if (!res) return 4; // EAI_FAIL
    *res = nullptr;
    if (gDnsGetaddrinfoDepth > 0) return 4; // EAI_FAIL (prevent self-recursion)
    DnsDepthGuard depthGuard(gDnsGetaddrinfoDepth);

    struct addrinfo linuxHints {};
    linuxHints.ai_family = AF_INET;
    if (hints) {
        linuxHints.ai_flags = DarwinFlagsToLinux(hints->ai_flags);
        linuxHints.ai_family = (hints->ai_family == 0) ? AF_INET : DarwinFamilyToLinux(hints->ai_family);
        linuxHints.ai_socktype = hints->ai_socktype;
        linuxHints.ai_protocol = hints->ai_protocol;
    }

    struct addrinfo *linuxRes = nullptr;
    {
        // Save live guest SP and callee-saved registers before releasing the
        // execution gate across blocking ::getaddrinfo so Boehm/IL2CPP GC
        // scans this thread's live stack if GC runs concurrently.
        HmProcess *proc = CurrentSession().g_activeProcess;
        if (proc) {
            HmDynamicThreadState saved {};
            uint64_t curSp = 0, curFp = 0, curLr = 0;
            uint64_t r19 = 0, r20 = 0, r21 = 0, r22 = 0, r23 = 0;
            uint64_t r24 = 0, r25 = 0, r26 = 0, r27 = 0, r28 = 0;
            asm volatile(
                "mov %0, sp\n"
                "mov %1, x29\n"
                "mov %2, x30\n"
                "mov %3, x19\n"
                "mov %4, x20\n"
                "mov %5, x21\n"
                "mov %6, x22\n"
                "mov %7, x23\n"
                "mov %8, x24\n"
                "mov %9, x25\n"
                "mov %10, x26\n"
                "mov %11, x27\n"
                "mov %12, x28\n"
                : "=r"(curSp), "=r"(curFp), "=r"(curLr),
                  "=r"(r19), "=r"(r20), "=r"(r21), "=r"(r22), "=r"(r23),
                  "=r"(r24), "=r"(r25), "=r"(r26), "=r"(r27), "=r"(r28));
            saved.sp = curSp;
            saved.fp = curFp;
            saved.lr = curLr;
            saved.pc = curLr;
            saved.x[19] = r19; saved.x[20] = r20; saved.x[21] = r21; saved.x[22] = r22;
            saved.x[23] = r23; saved.x[24] = r24; saved.x[25] = r25; saved.x[26] = r26;
            saved.x[27] = r27; saved.x[28] = r28;
            hm_process_save_current_thread_state(proc, &saved);
        }
    }
    const bool leftGate = hm_graphics_wait_leave();
    const int rc = ::getaddrinfo(node, service, &linuxHints, &linuxRes);
    if (leftGate) hm_graphics_wait_enter();
    if (rc != 0 || !linuxRes) {
        if (gDnsLogs.fetch_add(1, std::memory_order_relaxed) < 24) {
            OH_LOG_Print(LOG_APP, LOG_WARN, 0x484d, "HarmoniosDns",
                "getaddrinfo(%{public}s, %{public}s) failed linuxRc=%{public}d",
                node ? node : "null", service ? service : "null", rc);
        }
        if (linuxRes) ::freeaddrinfo(linuxRes);
        return LinuxEaiToDarwin(rc);
    }

    DarwinAddrinfo *head = nullptr;
    DarwinAddrinfo *tail = nullptr;
    int count = 0;
    for (struct addrinfo *cur = linuxRes; cur != nullptr; cur = cur->ai_next) {
        if (!cur->ai_addr) continue;
        if (cur->ai_family != AF_INET && cur->ai_family != AF_INET6) continue;

        auto *d = static_cast<DarwinAddrinfo *>(std::calloc(1, sizeof(DarwinAddrinfo)));
        if (!d) {
            FreeDarwinList(head);
            ::freeaddrinfo(linuxRes);
            return 6; // EAI_MEMORY
        }
        d->ai_flags = 0;
        d->ai_family = LinuxFamilyToDarwin(cur->ai_family);
        d->ai_socktype = cur->ai_socktype;
        d->ai_protocol = cur->ai_protocol;

        if (cur->ai_family == AF_INET && cur->ai_addrlen >= sizeof(struct sockaddr_in)) {
            const auto *in = reinterpret_cast<const struct sockaddr_in *>(cur->ai_addr);
            auto *din = static_cast<DarwinSockaddrIn *>(std::calloc(1, sizeof(DarwinSockaddrIn)));
            din->sin_len = sizeof(DarwinSockaddrIn);
            din->sin_family = kDarwinAfInet;
            din->sin_port = in->sin_port;
            din->sin_addr = in->sin_addr.s_addr;
            d->ai_addr = din;
            d->ai_addrlen = sizeof(DarwinSockaddrIn);
        } else if (cur->ai_family == AF_INET6 && cur->ai_addrlen >= sizeof(struct sockaddr_in6)) {
            const auto *in6 = reinterpret_cast<const struct sockaddr_in6 *>(cur->ai_addr);
            auto *din6 = static_cast<DarwinSockaddrIn6 *>(std::calloc(1, sizeof(DarwinSockaddrIn6)));
            din6->sin6_len = sizeof(DarwinSockaddrIn6);
            din6->sin6_family = kDarwinAfInet6;
            din6->sin6_port = in6->sin6_port;
            din6->sin6_flowinfo = in6->sin6_flowinfo;
            std::memcpy(din6->sin6_addr, &in6->sin6_addr, 16);
            din6->sin6_scope_id = in6->sin6_scope_id;
            d->ai_addr = din6;
            d->ai_addrlen = sizeof(DarwinSockaddrIn6);
        } else {
            std::free(d);
            continue;
        }

        if (cur->ai_canonname) {
            d->ai_canonname = strdup(cur->ai_canonname);
        }
        if (!head) head = tail = d;
        else { tail->ai_next = d; tail = d; }
        ++count;
    }
    ::freeaddrinfo(linuxRes);

    if (!head) return 8; // EAI_NONAME
    {
        std::lock_guard<std::mutex> lock(gAllocMutex);
        gOwnedHeads.insert(head);
    }
    *res = head;
    if (gDnsLogs.fetch_add(1, std::memory_order_relaxed) < 24) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDns",
            "getaddrinfo(%{public}s, %{public}s) -> ok count=%{public}d",
            node ? node : "null", service ? service : "null", count);
    }
    return 0;
}

void HookDarwinFreeaddrinfo(DarwinAddrinfo *res)
{
    GuestX18Guard guard;
    if (!res || gDnsFreeaddrinfoDepth > 0) return;
    DnsDepthGuard depthGuard(gDnsFreeaddrinfoDepth);
    bool owned = false;
    {
        std::lock_guard<std::mutex> lock(gAllocMutex);
        auto it = gOwnedHeads.find(res);
        if (it != gOwnedHeads.end()) {
            gOwnedHeads.erase(it);
            owned = true;
        }
    }
    if (owned) {
        FreeDarwinList(res);
        return;
    }
    if (void *origFree = gDnsGuest.current().origFreeaddrinfo) {
        using OrigFreeFn = void (*)(DarwinAddrinfo *);
        SyncCurrentGuestX18();
        reinterpret_cast<OrigFreeFn>(origFree)(res);
    }
}

void PatchGotInImage(uint64_t imageBase, const char *imageName,
    const GotPatchTarget *targets, size_t targetCount,
    bool allowIndirectSymtab = true)
{
    if (!imageBase) return;
    sigjmp_buf patchJump {};
    auto *savedProbe = activeProbe;
    if (!allowIndirectSymtab) {
        if (sigsetjmp(patchJump, 1) != 0) {
            activeProbe = savedProbe;
            return;
        }
        activeProbe = &patchJump;
    }
    const auto *hdr = reinterpret_cast<const MachHeader64 *>(imageBase);
    if (hdr->magic != 0xfeedfacfU) {
        if (!allowIndirectSymtab) activeProbe = savedProbe;
        return;
    }
    const uint8_t *cursor = reinterpret_cast<const uint8_t *>(hdr + 1);
    int64_t slide = 0;
    const SegmentCommand64 *linkeditSeg = nullptr;
    const SymtabCommand *symtabCmd = nullptr;
    const DysymtabCommand *dysymtabCmd = nullptr;
    for (uint32_t i = 0; i < hdr->ncmds; ++i) {
        const auto *lc = reinterpret_cast<const LoadCommand *>(cursor);
        if (lc->cmd == 0x19U) {
            const auto *seg = reinterpret_cast<const SegmentCommand64 *>(cursor);
            if (std::strncmp(seg->segname, "__TEXT", 6) == 0) {
                slide = static_cast<int64_t>(imageBase) - static_cast<int64_t>(seg->vmaddr);
            } else if (std::strncmp(seg->segname, "__LINKEDIT", 10) == 0) {
                linkeditSeg = seg;
            }
        } else if (lc->cmd == 0x2U) {
            symtabCmd = reinterpret_cast<const SymtabCommand *>(cursor);
        } else if (lc->cmd == 0xbU) {
            dysymtabCmd = reinterpret_cast<const DysymtabCommand *>(cursor);
        }
        cursor += lc->cmdsize;
    }

    const Nlist64 *symtab = nullptr;
    const char *strtab = nullptr;
    const uint32_t *indirectSyms = nullptr;
    uint32_t nsyms = 0;
    uint32_t strsize = 0;
    uint32_t nindirectsyms = 0;
    if (allowIndirectSymtab && linkeditSeg && symtabCmd && dysymtabCmd &&
        linkeditSeg->vmsize > 0 && linkeditSeg->filesize > 0 &&
        symtabCmd->symoff >= linkeditSeg->fileoff &&
        symtabCmd->stroff >= linkeditSeg->fileoff &&
        dysymtabCmd->indirectsymoff >= linkeditSeg->fileoff) {
        const uint64_t linkeditEnd = linkeditSeg->fileoff + linkeditSeg->filesize;
        const uint64_t symEnd = static_cast<uint64_t>(symtabCmd->symoff) +
            static_cast<uint64_t>(symtabCmd->nsyms) * sizeof(Nlist64);
        const uint64_t strEnd = static_cast<uint64_t>(symtabCmd->stroff) +
            static_cast<uint64_t>(symtabCmd->strsize);
        const uint64_t indEnd = static_cast<uint64_t>(dysymtabCmd->indirectsymoff) +
            static_cast<uint64_t>(dysymtabCmd->nindirectsyms) * sizeof(uint32_t);
        if (symEnd <= linkeditEnd && strEnd <= linkeditEnd && indEnd <= linkeditEnd) {
            const uint64_t linkeditBase =
                static_cast<uint64_t>(static_cast<int64_t>(linkeditSeg->vmaddr) + slide) -
                linkeditSeg->fileoff;
            symtab = reinterpret_cast<const Nlist64 *>(linkeditBase + symtabCmd->symoff);
            strtab = reinterpret_cast<const char *>(linkeditBase + symtabCmd->stroff);
            indirectSyms = reinterpret_cast<const uint32_t *>(linkeditBase + dysymtabCmd->indirectsymoff);
            nsyms = symtabCmd->nsyms;
            strsize = symtabCmd->strsize;
            nindirectsyms = dysymtabCmd->nindirectsyms;
        }
    }

    cursor = reinterpret_cast<const uint8_t *>(hdr + 1);
    const size_t pageSize = static_cast<size_t>(sysconf(_SC_PAGESIZE));
    int patched = 0;
    for (uint32_t i = 0; i < hdr->ncmds; ++i) {
        const auto *lc = reinterpret_cast<const LoadCommand *>(cursor);
        if (lc->cmd == 0x19U) {
            const auto *seg = reinterpret_cast<const SegmentCommand64 *>(cursor);
            const auto *sects = reinterpret_cast<const Section64 *>(seg + 1);
            for (uint32_t s = 0; s < seg->nsects; ++s) {
                const uint32_t sectType = sects[s].flags & 0xffU;
                const bool isIndirectSymSect = (sectType == 6U || sectType == 7U);
                const bool isPtrSect = isIndirectSymSect ||
                    std::strncmp(sects[s].sectname, "__got", 5) == 0 ||
                    std::strncmp(sects[s].sectname, "__la_symbol_ptr", 15) == 0 ||
                    std::strncmp(sects[s].sectname, "__auth_got", 10) == 0;
                if (!isPtrSect || sects[s].size < 8) continue;
                const uint64_t sectAddr = static_cast<uint64_t>(static_cast<int64_t>(sects[s].addr) + slide);
                const size_t count = sects[s].size / sizeof(uint64_t);
                auto *slots = reinterpret_cast<uint64_t *>(sectAddr);
                for (size_t k = 0; k < count; ++k) {
                    uint64_t replacement = 0;
                    // First match via Mach-O indirect symbol table so unbound
                    // __la_symbol_ptr (lazy stubs) are also hooked before first call.
                    if (isIndirectSymSect && symtab && strtab && indirectSyms) {
                        const uint64_t indIdx = static_cast<uint64_t>(sects[s].reserved1) + k;
                        if (indIdx < nindirectsyms) {
                            const uint32_t symIdx = indirectSyms[indIdx];
                            if ((symIdx & 0xc0000000U) == 0 && symIdx < nsyms) {
                                const uint32_t strx = symtab[symIdx].n_strx;
                                if (strx < strsize) {
                                    const char *symName = strtab + strx;
                                    for (size_t t = 0; t < targetCount; ++t) {
                                        if (std::strcmp(symName, targets[t].symName) == 0) {
                                            replacement = targets[t].replacement;
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if (!replacement) {
                        const uint64_t stripped = hm_pac_strip_instruction(slots[k]);
                        for (size_t t = 0; t < targetCount; ++t) {
                            if (targets[t].resolvedAddr && stripped == targets[t].resolvedAddr) {
                                replacement = targets[t].replacement;
                                break;
                            }
                        }
                    }
                    if (!replacement) continue;
                    if (slots[k] == replacement) continue;
                    const uintptr_t page = reinterpret_cast<uintptr_t>(&slots[k]) & ~(pageSize - 1);
                    if (mprotect(reinterpret_cast<void *>(page), pageSize, PROT_READ | PROT_WRITE) != 0) continue;
                    slots[k] = replacement;
                    ++patched;
                }
            }
        }
        cursor += lc->cmdsize;
    }
    if (!allowIndirectSymtab) activeProbe = savedProbe;
    if (patched > 0) {
        OH_LOG_Print(LOG_APP, LOG_INFO, 0x484d, "HarmoniosDns",
            "Patched %{public}d DNS/Reachability GOT entries in %{public}s",
            patched, imageName ? imageName : "unknown");
    }
}

bool IsStandaloneDnsSystemTarget(const char *name)
{
    if (!name) return false;
    // Never patch libc/libsystem_info (which implements getaddrinfo/freeaddrinfo).
    if (std::strncmp(name, "/usr/lib/system/", 16) == 0) return false;
    return std::strstr(name, "/CFNetwork") != nullptr ||
           std::strstr(name, "libnetwork") != nullptr ||
           std::strstr(name, "/Network.framework/") != nullptr ||
           std::strstr(name, "/Security.framework/") != nullptr ||
           std::strstr(name, "libboringssl") != nullptr ||
           std::strstr(name, "libcurl") != nullptr;
}

} // namespace

void ResetDnsKit()
{
    gDnsGuest.eraseCurrent();
}

bool InstallDnsKit(GuestSceneCalls &)
{
    auto &dg = gDnsGuest.current();
    if (dg.installed) return false;
    using DlsymFn = void *(*)(void *, const char *);
    using ImageCountFn = uint32_t (*)();
    using ImageHeaderFn = const void *(*)(uint32_t);
    using ImageNameFn = const char *(*)(uint32_t);

    const auto dlsym = reinterpret_cast<DlsymFn>(HmGuestObjcRuntimeSymbol("_dlsym"));
    if (!dlsym) return false;
    auto *global = reinterpret_cast<void *>(static_cast<intptr_t>(-2));

    auto resolve = [&](const char *sym) -> uint64_t {
        SyncCurrentGuestX18();
        void *p = dlsym(global, sym);
        return p ? hm_pac_strip_instruction(reinterpret_cast<uint64_t>(p)) : 0;
    };

    const uint64_t targetGet = resolve("getaddrinfo");
    const uint64_t targetFree = resolve("freeaddrinfo");
    if (!targetGet) return false;
    if (targetFree) dg.origFreeaddrinfo = reinterpret_cast<void *>(hm_pac_sign_pointer(targetFree, 0, 0));

    const auto imageCount = reinterpret_cast<ImageCountFn>(
        hm_pac_sign_pointer(resolve("_dyld_image_count"), 0, 0));
    const auto imageHeader = reinterpret_cast<ImageHeaderFn>(
        hm_pac_sign_pointer(resolve("_dyld_get_image_header"), 0, 0));
    const auto imageName = reinterpret_cast<ImageNameFn>(
        hm_pac_sign_pointer(resolve("_dyld_get_image_name"), 0, 0));
    if (!imageCount || !imageHeader || !imageName) return false;

    SyncCurrentGuestX18();
    const bool isStandalone = !CurrentSession().fullSimulatorProcess.load(std::memory_order_acquire);
    GotPatchTarget targets[36] {};
    size_t targetCount = 0;
    targets[targetCount++] = {"_getaddrinfo", targetGet, reinterpret_cast<uint64_t>(&HookDarwinGetaddrinfo)};
    targets[targetCount++] = {"_freeaddrinfo", targetFree, reinterpret_cast<uint64_t>(&HookDarwinFreeaddrinfo)};
    if (isStandalone) {
        targets[targetCount++] = {"_SCNetworkReachabilityCreateWithAddress",
            resolve("SCNetworkReachabilityCreateWithAddress"),
            reinterpret_cast<uint64_t>(&HookSCReachabilityCreateWithAddress)};
        targets[targetCount++] = {"_SCNetworkReachabilityCreateWithAddressPair",
            resolve("SCNetworkReachabilityCreateWithAddressPair"),
            reinterpret_cast<uint64_t>(&HookSCReachabilityCreateWithAddressPair)};
        targets[targetCount++] = {"_SCNetworkReachabilityCreateWithName",
            resolve("SCNetworkReachabilityCreateWithName"),
            reinterpret_cast<uint64_t>(&HookSCReachabilityCreateWithName)};
        targets[targetCount++] = {"_SCNetworkReachabilityGetFlags",
            resolve("SCNetworkReachabilityGetFlags"),
            reinterpret_cast<uint64_t>(&HookSCReachabilityGetFlags)};
        targets[targetCount++] = {"_SCNetworkReachabilitySetCallback",
            resolve("SCNetworkReachabilitySetCallback"),
            reinterpret_cast<uint64_t>(&HookSCReachabilitySetCallback)};
        targets[targetCount++] = {"_SCNetworkReachabilityScheduleWithRunLoop",
            resolve("SCNetworkReachabilityScheduleWithRunLoop"),
            reinterpret_cast<uint64_t>(&HookSCReachabilityScheduleWithRunLoop)};
        targets[targetCount++] = {"_SCNetworkReachabilityUnscheduleFromRunLoop",
            resolve("SCNetworkReachabilityUnscheduleFromRunLoop"),
            reinterpret_cast<uint64_t>(&HookSCReachabilityUnscheduleFromRunLoop)};
        targets[targetCount++] = {"_SCNetworkReachabilitySetDispatchQueue",
            resolve("SCNetworkReachabilitySetDispatchQueue"),
            reinterpret_cast<uint64_t>(&HookSCReachabilitySetDispatchQueue)};
        // NWPathMonitor & NWPath
        targets[targetCount++] = {"_nw_path_monitor_create",
            resolve("nw_path_monitor_create"),
            reinterpret_cast<uint64_t>(&HookNwPathMonitorCreate)};
        targets[targetCount++] = {"_nw_path_monitor_create_with_type",
            resolve("nw_path_monitor_create_with_type"),
            reinterpret_cast<uint64_t>(&HookNwPathMonitorCreateWithType)};
        targets[targetCount++] = {"_nw_path_monitor_set_update_handler",
            resolve("nw_path_monitor_set_update_handler"),
            reinterpret_cast<uint64_t>(&HookNwPathMonitorSetUpdateHandler)};
        targets[targetCount++] = {"_nw_path_monitor_set_queue",
            resolve("nw_path_monitor_set_queue"),
            reinterpret_cast<uint64_t>(&HookNwPathMonitorSetQueue)};
        targets[targetCount++] = {"_nw_path_monitor_start",
            resolve("nw_path_monitor_start"),
            reinterpret_cast<uint64_t>(&HookNwPathMonitorStart)};
        targets[targetCount++] = {"_nw_path_monitor_cancel",
            resolve("nw_path_monitor_cancel"),
            reinterpret_cast<uint64_t>(&HookNwPathMonitorCancel)};
        targets[targetCount++] = {"_nw_path_get_status",
            resolve("nw_path_get_status"),
            reinterpret_cast<uint64_t>(&HookNwPathGetStatus)};
        targets[targetCount++] = {"_nw_path_is_expensive",
            resolve("nw_path_is_expensive"),
            reinterpret_cast<uint64_t>(&HookNwPathIsExpensive)};
        targets[targetCount++] = {"_nw_path_is_constrained",
            resolve("nw_path_is_constrained"),
            reinterpret_cast<uint64_t>(&HookNwPathIsConstrained)};
        targets[targetCount++] = {"_nw_path_has_ipv4",
            resolve("nw_path_has_ipv4"),
            reinterpret_cast<uint64_t>(&HookNwPathHasIpv4)};
        targets[targetCount++] = {"_nw_path_has_ipv6",
            resolve("nw_path_has_ipv6"),
            reinterpret_cast<uint64_t>(&HookNwPathHasIpv6)};
        targets[targetCount++] = {"_nw_path_has_dns",
            resolve("nw_path_has_dns"),
            reinterpret_cast<uint64_t>(&HookNwPathHasDns)};
        targets[targetCount++] = {"_nw_path_uses_interface_type",
            resolve("nw_path_uses_interface_type"),
            reinterpret_cast<uint64_t>(&HookNwPathUsesInterfaceType)};
        // NWConnection (TCP/TLS)
        targets[targetCount++] = {"_nw_endpoint_create_host",
            resolve("nw_endpoint_create_host"),
            reinterpret_cast<uint64_t>(&HookNwEndpointCreateHost)};
        targets[targetCount++] = {"_nw_endpoint_get_hostname",
            resolve("nw_endpoint_get_hostname"),
            reinterpret_cast<uint64_t>(&HookNwEndpointGetHostname)};
        targets[targetCount++] = {"_nw_endpoint_get_port",
            resolve("nw_endpoint_get_port"),
            reinterpret_cast<uint64_t>(&HookNwEndpointGetPort)};
        targets[targetCount++] = {"_nw_parameters_create_secure_tcp",
            resolve("nw_parameters_create_secure_tcp"),
            reinterpret_cast<uint64_t>(&HookNwParametersCreateSecureTcp)};
        targets[targetCount++] = {"_nw_parameters_create_secure_udp",
            resolve("nw_parameters_create_secure_udp"),
            reinterpret_cast<uint64_t>(&HookNwParametersCreateSecureUdp)};
        targets[targetCount++] = {"_nw_connection_create",
            resolve("nw_connection_create"),
            reinterpret_cast<uint64_t>(&HookNwConnectionCreate)};
        targets[targetCount++] = {"_nw_connection_set_queue",
            resolve("nw_connection_set_queue"),
            reinterpret_cast<uint64_t>(&HookNwConnectionSetQueue)};
        targets[targetCount++] = {"_nw_connection_set_state_changed_handler",
            resolve("nw_connection_set_state_changed_handler"),
            reinterpret_cast<uint64_t>(&HookNwConnectionSetStateChangedHandler)};
        targets[targetCount++] = {"_nw_connection_start",
            resolve("nw_connection_start"),
            reinterpret_cast<uint64_t>(&HookNwConnectionStart)};
        targets[targetCount++] = {"_nw_connection_cancel",
            resolve("nw_connection_cancel"),
            reinterpret_cast<uint64_t>(&HookNwConnectionCancel)};
        targets[targetCount++] = {"_nw_connection_send",
            resolve("nw_connection_send"),
            reinterpret_cast<uint64_t>(&HookNwConnectionSend)};
        targets[targetCount++] = {"_nw_connection_receive",
            resolve("nw_connection_receive"),
            reinterpret_cast<uint64_t>(&HookNwConnectionReceive)};
        targets[targetCount++] = {"_nw_connection_receive_message",
            resolve("nw_connection_receive_message"),
            reinterpret_cast<uint64_t>(&HookNwConnectionReceiveMessage)};
    }
    const uint32_t count = imageCount();
    for (uint32_t i = 0; i < count; ++i) {
        SyncCurrentGuestX18();
        const void *hdr = imageHeader(i);
        const char *name = imageName(i);
        if (!hdr || !name) continue;
        // Skip Apple system frameworks/dylibs in the dyld shared cache; patch the
        // guest app executable and any bundled frameworks/dylibs. In standalone
        // mode, also patch key networking system callers safely via pointer match.
        const bool isSystemImage =
            std::strncmp(name, "/System/", 8) == 0 ||
            std::strncmp(name, "/usr/lib/", 9) == 0;
        if (isSystemImage && (!isStandalone || !IsStandaloneDnsSystemTarget(name))) {
            continue;
        }
        const uint64_t addr = reinterpret_cast<uint64_t>(hdr);
        PatchGotInImage(addr, name, targets, targetCount, !isSystemImage);
    }
    dg.installed = true;
    return true;
}

} // namespace hm::probe::kits
#else
namespace hm::probe::kits {
void ResetDnsKit() {}
bool InstallDnsKit(GuestSceneCalls &) { return false; }
} // namespace hm::probe::kits
#endif
